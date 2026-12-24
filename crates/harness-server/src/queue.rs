//! Who answers next. `parallel` answers run at once; the others wait and people take turns: the
//! next turn goes to the waiting person who was served longest ago, whatever number of requests
//! each has waiting.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

/// Waiting requests one person may have.
pub const MAX_WAITING: usize = 4;

pub struct Queue(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    parallel: usize,
    running: usize,
    next: u64,
    turn: u64,
    /// The turn at which each person was last served.
    served: HashMap<String, u64>,
    waiting: Vec<Waiter>,
}

struct Waiter {
    id: u64,
    person: String,
    /// 0: it is this request's turn; otherwise its place in the queue, from 1.
    place: watch::Sender<usize>,
}

impl Inner {
    /// Index into `waiting` of the next request, given when everyone was last served.
    fn pick(waiting: &[(u64, &str)], served: &HashMap<&str, u64>) -> Option<usize> {
        (0..waiting.len()).min_by_key(|&i| (served.get(waiting[i].1).copied().unwrap_or(0), waiting[i].0))
    }

    /// Request ids in the order they will be served.
    fn order(&self) -> Vec<u64> {
        let mut left: Vec<(u64, &str)> = self.waiting.iter().map(|w| (w.id, w.person.as_str())).collect();
        let mut served: HashMap<&str, u64> = self.served.iter().map(|(p, t)| (p.as_str(), *t)).collect();
        let mut turn = self.turn;
        let mut out = Vec::with_capacity(left.len());
        while let Some(i) = Self::pick(&left, &served) {
            let (id, person) = left.remove(i);
            turn += 1;
            served.insert(person, turn);
            out.push(id);
        }
        out
    }

    /// Hands out free turns, then tells the others their place.
    fn advance(&mut self) {
        let order = self.order();
        let free = self.parallel.saturating_sub(self.running).min(order.len());
        for id in &order[..free] {
            let i = self.waiting.iter().position(|w| w.id == *id).expect("from the same list");
            let waiter = self.waiting.remove(i);
            self.turn += 1;
            self.running += 1;
            self.served.insert(waiter.person, self.turn);
            waiter.place.send_replace(0);
        }
        for (i, id) in order[free..].iter().enumerate() {
            if let Some(waiter) = self.waiting.iter().find(|w| w.id == *id) {
                waiter.place.send_if_modified(|place| std::mem::replace(place, i + 1) != i + 1);
            }
        }
    }
}

impl Queue {
    pub fn new(parallel: usize) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Inner { parallel: parallel.max(1), ..Default::default() })))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Joins the queue; None when this person already has `MAX_WAITING` requests waiting.
    /// `parallel` is given each time: it depends on the model server, first seen at a request.
    pub fn enter(self: &Arc<Self>, person: &str, parallel: usize) -> Option<Ticket> {
        let mut inner = self.lock();
        inner.parallel = parallel.max(1);
        let free = inner.running < inner.parallel;
        if !free && inner.waiting.iter().filter(|w| w.person == person).count() >= MAX_WAITING {
            return None;
        }
        inner.next += 1;
        let id = inner.next;
        // Never seen by the holder: `advance` sets the real place before the lock is released.
        let (place, seen) = watch::channel(usize::MAX);
        inner.waiting.push(Waiter { id, person: person.to_string(), place });
        inner.advance();
        Some(Ticket { id, place: seen, queue: self.clone() })
    }
}

/// A place in the queue, then a turn. Dropping it gives either back.
pub struct Ticket {
    id: u64,
    place: watch::Receiver<usize>,
    queue: Arc<Queue>,
}

impl Ticket {
    /// Waits for the turn; `moved` is told the place at first and whenever it changes.
    pub async fn turn(&mut self, mut moved: impl FnMut(usize)) {
        loop {
            let place = *self.place.borrow_and_update();
            if place == 0 {
                return;
            }
            moved(place);
            // The sender is only dropped after it sent 0.
            if self.place.changed().await.is_err() {
                return;
            }
        }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut inner = self.queue.lock();
        match inner.waiting.iter().position(|w| w.id == self.id) {
            Some(i) => {
                inner.waiting.remove(i);
            }
            None => inner.running -= 1,
        }
        inner.advance();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(ticket: &Ticket) -> usize {
        *ticket.place.borrow()
    }

    #[test]
    fn people_take_turns() {
        let queue = Queue::new(1);
        let running = queue.enter("an", 1).unwrap();
        assert_eq!(place(&running), 0);
        let an: Vec<Ticket> = (0..4).map(|_| queue.enter("an", 1).unwrap()).collect();
        assert!(queue.enter("an", 1).is_none(), "five waiting");
        assert_eq!(an.iter().map(place).collect::<Vec<_>>(), [1, 2, 3, 4]);
        let binh = queue.enter("binh", 1).unwrap();
        let chi = queue.enter("chi", 1).unwrap();
        // Bình and Chi go before An's second answer.
        assert_eq!((place(&binh), place(&chi)), (1, 2));
        assert_eq!(an.iter().map(place).collect::<Vec<_>>(), [3, 4, 5, 6]);
        drop(running);
        assert_eq!((place(&binh), place(&chi), place(&an[0])), (0, 1, 2));
        drop(chi);
        assert_eq!(place(&an[0]), 1, "a cancelled place is given up");
        let again = queue.enter("binh", 1).unwrap();
        drop(binh);
        assert_eq!((place(&an[0]), place(&again), place(&an[1])), (0, 1, 2));
        drop((an, again));
        let inner = queue.lock();
        assert_eq!((inner.running, inner.waiting.len()), (0, 0));
    }

    #[test]
    fn several_run_at_once() {
        let queue = Queue::new(2);
        let (a, b, c) = (queue.enter("an", 2).unwrap(), queue.enter("an", 2).unwrap(), queue.enter("an", 2).unwrap());
        assert_eq!((place(&a), place(&b), place(&c)), (0, 0, 1));
        drop(a);
        assert_eq!(place(&c), 0);
    }
}
