//! Answers being written. An answer belongs to the server: its events are kept in order, so a
//! phone that comes back reads on where it left off.
use crate::{
    accounts::{Accounts, Via},
    error::{ApiError, ApiResult},
};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::sync::watch;

/// Why work is ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The person pressed stop, or deleted the chat.
    Person,
    /// The person was disabled or reset, or the access key deleted.
    Revoked,
    Shutdown,
}

/// A stop signal; the first reason counts.
#[derive(Clone)]
pub struct Stop(Arc<watch::Sender<Option<Reason>>>);

impl Default for Stop {
    fn default() -> Self {
        Self(Arc::new(watch::channel(None).0))
    }
}

impl Stop {
    pub fn now(&self, reason: Reason) {
        self.0.send_if_modified(|held| held.is_none() && held.replace(reason).is_none());
    }
    pub async fn wait(&self) -> Reason {
        let mut seen = self.0.subscribe();
        let reason = seen.wait_for(Option::is_some).await.ok().and_then(|r| *r);
        reason.unwrap_or(Reason::Shutdown)
    }
}

pub struct Run {
    pub id: String,
    person: String,
    chat: String,
    pub stop: Stop,
    events: Mutex<Vec<String>>,
    /// Set together with the last event, under the lock of `events`.
    ended: Mutex<Option<Instant>>,
    changed: watch::Sender<()>,
}

impl Run {
    fn events(&self) -> MutexGuard<'_, Vec<String>> {
        self.events.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn push(&self, event: Value) {
        self.events().push(event.to_string());
        self.changed.send_replace(());
    }

    /// The last event. The chat is free again before anyone can read it.
    pub fn end(&self, event: Value) {
        let mut events = self.events();
        *self.ended.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        events.push(event.to_string());
        drop(events);
        self.changed.send_replace(());
    }

    fn ended(&self) -> Option<Instant> {
        *self.ended.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn watch(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    /// Events from number `from` on, and whether nothing comes after them.
    pub fn since(&self, from: usize) -> (Vec<String>, bool) {
        let events = self.events();
        (events.get(from..).unwrap_or_default().to_vec(), self.ended().is_some())
    }
}

pub struct Runs {
    all: Mutex<HashMap<String, Arc<Run>>>,
    /// How long the events of a finished answer can still be read.
    keep: Duration,
}

impl Runs {
    pub fn new(keep: Duration) -> Self {
        Self { all: Mutex::default(), keep }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Arc<Run>>> {
        self.all.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Takes a chat for one answer.
    pub fn claim(&self, person: &str, chat: &str) -> ApiResult<Arc<Run>> {
        let mut all = self.lock();
        if all.values().any(|r| r.person == person && r.chat == chat && r.ended().is_none()) {
            return Err(ApiError::busy());
        }
        let run = Arc::new(Run {
            id: uuid::Uuid::new_v4().to_string(),
            person: person.into(),
            chat: chat.into(),
            stop: Stop::default(),
            events: Mutex::default(),
            ended: Mutex::default(),
            changed: watch::channel(()).0,
        });
        all.insert(run.id.clone(), run.clone());
        Ok(run)
    }

    /// A run of this person; someone else's does not exist for them.
    pub fn get(&self, person: &str, id: &str) -> ApiResult<Arc<Run>> {
        self.lock().get(id).filter(|r| r.person == person).cloned().ok_or_else(ApiError::not_found)
    }

    /// The unfinished answer of each of this person's chats: chat id to run id.
    pub fn active(&self, person: &str) -> HashMap<String, String> {
        self.lock().values().filter(|r| r.person == person && r.ended().is_none()).map(|r| (r.chat.clone(), r.id.clone())).collect()
    }

    pub fn forget(&self, id: &str) {
        self.lock().remove(id);
    }

    /// Stops and forgets the answers of a chat (None: of all this person's chats), with the text
    /// their events hold.
    pub fn drop_chats(&self, person: &str, chat: Option<&str>) {
        self.lock().retain(|_, run| {
            let gone = run.person == person && chat.is_none_or(|chat| run.chat == chat);
            if gone {
                run.stop.now(Reason::Person);
            }
            !gone
        });
    }

    pub fn tidy(&self) {
        self.lock().retain(|_, run| run.ended().is_none_or(|at| at.elapsed() < self.keep));
    }
}

/// Everything that is waiting or running, in chats and through `/v1`, so it can be ended when
/// its person loses access.
#[derive(Clone, Default)]
pub struct Jobs(Arc<Mutex<(u64, HashMap<u64, Job>)>>);

#[derive(Clone)]
pub struct Job {
    pub person: String,
    pub epoch: i64,
    /// The access key a `/v1` request came with. An answer in a chat outlives its session.
    pub via: Option<Via>,
    pub stop: Stop,
}

pub struct JobGuard(Jobs, u64);

impl Drop for JobGuard {
    fn drop(&mut self) {
        self.0.lock().1.remove(&self.1);
    }
}

impl Jobs {
    fn lock(&self) -> MutexGuard<'_, (u64, HashMap<u64, Job>)> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn add(&self, job: Job) -> JobGuard {
        let mut jobs = self.lock();
        jobs.0 += 1;
        let id = jobs.0;
        jobs.1.insert(id, job);
        JobGuard(self.clone(), id)
    }

    pub fn is_empty(&self) -> bool {
        self.lock().1.is_empty()
    }

    pub fn stop_all(&self, reason: Reason) {
        for job in self.lock().1.values() {
            job.stop.now(reason);
        }
    }

    /// Ends work whose person was disabled or reset, possibly by another process.
    pub fn enforce(&self, accounts: &Accounts) {
        let jobs: Vec<Job> = self.lock().1.values().cloned().collect();
        for job in jobs {
            if let Ok(false) = accounts.still_allowed(&job.person, job.epoch, job.via.as_ref()) {
                job.stop.now(Reason::Revoked);
            }
        }
    }
}
