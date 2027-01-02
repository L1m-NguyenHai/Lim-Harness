//! Commands left running beside the chat: a dev server, a long test run. `run_command` with
//! `background` starts one (asked for like any command); `background_job` reads or stops it. The
//! person sees them all and can stop each; they end with the app.
use super::shell::{plain_stderr, text, Processes};
use super::*;
use crate::agent::arg;
use serde::Serialize;
use serde_json::Value;
use std::{path::{Path, PathBuf}, sync::{Arc, Mutex, MutexGuard, OnceLock}, time::{Duration, Instant}};
use tokio::io::{AsyncRead, AsyncReadExt};

const MOST_RUNNING: usize = 4;
const KEPT: usize = 12;
/// Output kept for each stream of a job.
const KEEP_BYTES: usize = 64 * 1024;

#[derive(Default)]
struct Output {
    bytes: Vec<u8>,
    cut: bool,
}

struct Job {
    id: String,
    command: String,
    root: PathBuf,
    started: Instant,
    out: Mutex<Output>,
    err: Mutex<Output>,
    /// Taken when the command ends or is stopped; dropping it ends the process tree.
    processes: Mutex<Option<Processes>>,
    ended: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn jobs() -> &'static Mutex<(usize, Vec<Arc<Job>>)> {
    static JOBS: OnceLock<Mutex<(usize, Vec<Arc<Job>>)>> = OnceLock::new();
    JOBS.get_or_init(Default::default)
}

impl Job {
    fn running(&self) -> bool {
        lock(&self.ended).is_none()
    }

    /// Ends the whole process tree (waits for taskkill).
    fn stop(&self) {
        let mut ended = lock(&self.ended);
        if ended.is_none() {
            *ended = Some("đã bị dừng".into());
        }
        drop(ended);
        drop(lock(&self.processes).take());
    }

    fn report(&self, cap: usize) -> String {
        let seconds = self.started.elapsed().as_secs();
        let state = lock(&self.ended).clone().unwrap_or_else(|| format!("đang chạy, {seconds} giây"));
        let tail = |output: &Mutex<Output>, cap: usize| {
            let output = lock(output);
            let from = output.bytes.len().saturating_sub(cap);
            text(&output.bytes[from..], output.cut || from > 0)
        };
        let (out, err) = (tail(&self.out, cap / 2), plain_stderr(&tail(&self.err, cap / 2)));
        let mut body = format!("{} ({state}): {}", self.id, self.command);
        if !out.is_empty() {
            body.push_str(&format!("\n{out}"));
        }
        if !err.is_empty() {
            body.push_str(&format!("\n--- stderr ---\n{err}"));
        }
        if out.is_empty() && err.is_empty() {
            body.push_str("\n(chưa in gì)");
        }
        body
    }
}

async fn follow(reader: Option<impl AsyncRead + Unpin>, job: Arc<Job>, stream: fn(&Job) -> &Mutex<Output>) {
    let Some(mut reader) = reader else { return };
    let mut chunk = [0u8; 8192];
    while let Ok(read) = reader.read(&mut chunk).await {
        if read == 0 {
            break;
        }
        let mut output = lock(stream(&job));
        output.bytes.extend_from_slice(&chunk[..read]);
        if output.bytes.len() > KEEP_BYTES * 2 {
            let extra = output.bytes.len() - KEEP_BYTES;
            output.bytes.drain(..extra);
            output.cut = true;
        }
    }
}

/// Starts `command` and returns what it printed in its first seconds.
pub(crate) async fn start(root: &Path, command: &str, cap: usize) -> Result<String, String> {
    let (mut child, processes) = {
        // Held while starting, so two calls cannot both take the last place.
        let jobs = lock(jobs());
        if jobs.1.iter().filter(|job| job.running()).count() >= MOST_RUNNING {
            return Err(format!("Đang có {MOST_RUNNING} lệnh chạy nền. Dừng bớt một lệnh bằng background_job trước."));
        }
        super::shell::spawn(root, command)?
    };
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let job = {
        let mut jobs = lock(jobs());
        jobs.0 += 1;
        let job = Arc::new(Job {
            id: format!("job-{}", jobs.0), command: command.to_string(), root: root.to_path_buf(), started: Instant::now(),
            out: Default::default(), err: Default::default(), processes: Mutex::new(Some(processes)), ended: Mutex::new(None),
        });
        jobs.1.push(job.clone());
        while jobs.1.len() > KEPT {
            let Some(old) = jobs.1.iter().position(|job| !job.running()) else { break };
            jobs.1.remove(old);
        }
        job
    };
    let readers = [tokio::spawn(follow(out, job.clone(), |j| &j.out)), tokio::spawn(follow(err, job.clone(), |j| &j.err))];
    let watched = job.clone();
    tokio::spawn(async move {
        let status = child.wait().await;
        // What it printed last is read before it counts as ended.
        for reader in readers {
            let _ = tokio::time::timeout(Duration::from_secs(1), reader).await;
        }
        let code = status.ok().and_then(|s| s.code()).map_or("?".to_string(), |c| c.to_string());
        let mut ended = lock(&watched.ended);
        if ended.is_none() {
            *ended = Some(format!("đã xong, mã thoát {code}"));
        }
        drop(ended);
        if let Some(mut processes) = lock(&watched.processes).take() {
            processes.ended = true;
        }
    });
    let started = Instant::now();
    let printed = |job: &Job| !lock(&job.out).bytes.is_empty() || !lock(&job.err).bytes.is_empty();
    while job.running() && started.elapsed() < Duration::from_secs(if printed(&job) { 3 } else { 8 }) {
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    let hint = if job.running() { format!("\n\nLệnh vẫn chạy nền. Xem tiếp hoặc dừng bằng background_job với id=\"{}\".", job.id) } else { String::new() };
    Ok(format!("{}{hint}", job.report(cap.saturating_sub(300))))
}

fn find(root: &Path, id: &str) -> Result<Arc<Job>, String> {
    let jobs = lock(jobs());
    let mine: Vec<&Arc<Job>> = jobs.1.iter().filter(|job| job.root == root).collect();
    if let Some(job) = mine.iter().find(|job| job.id == id || job.id.trim_start_matches("job-") == id) {
        return Ok(Arc::clone(job));
    }
    Err(if mine.is_empty() {
        "Chưa có lệnh chạy nền nào trong dự án này.".into()
    } else {
        format!("Không có {id:?}. Các lệnh: {}", mine.iter().map(|job| format!("{} ({})", job.id, job.command)).collect::<Vec<_>>().join("; "))
    })
}

pub(crate) struct BackgroundJob;

impl Tool for BackgroundJob {
    fn name(&self) -> &'static str { "background_job" }
    fn spec(&self) -> Value {
        function("background_job", "Xem kết quả mới nhất của một lệnh chạy nền, hoặc dừng nó.",
            json!({"id":{"type":"string","description":"Mã lệnh do run_command trả về, ví dụ job-1"},
                "action":{"type":"string","enum":["read","stop"],"description":"read: xem kết quả (mặc định), stop: dừng lệnh"}}),
            &["id"])
    }
    fn title(&self, args: &Value) -> String {
        format!("{} lệnh chạy nền {}", if arg(args, "action") == "stop" { "Dừng" } else { "Xem" }, arg(args, "id"))
    }
    /// Only commands the person allowed, in this project: nothing more to ask.
    fn permission(&self, _args: &Value) -> &'static str { "job" }
    fn resource(&self, args: &Value) -> String { arg(args, "id").to_string() }
    fn offered(&self, agent: &str, _web: bool, workspace: bool) -> bool { agent == "code" && workspace }
    fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        Box::pin(async move {
            let job = find(ctx.workspace.ok_or("Chọn thư mục làm việc trong Cài đặt.")?, arg(args, "id"))?;
            if arg(args, "action") == "stop" {
                let stopping = job.clone();
                tokio::task::spawn_blocking(move || stopping.stop()).await.map_err(|e| e.to_string())?;
            }
            Ok(job.report(ctx.cap))
        })
    }
}

/// Ends every job; the app is closing.
pub fn stop_all() {
    let all = lock(jobs()).1.clone();
    for job in all.iter().filter(|job| job.running()) {
        job.stop();
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    id: String,
    command: String,
    folder: String,
    seconds: u64,
    output: String,
}

/// The commands still running, for the strip above the message box.
#[tauri::command]
pub fn background_jobs() -> Vec<Shown> {
    lock(jobs()).1.iter().filter(|job| job.running()).map(|job| Shown {
        id: job.id.clone(),
        command: job.command.clone(),
        folder: job.root.display().to_string().trim_start_matches(r"\\?\").to_string(),
        seconds: job.started.elapsed().as_secs(),
        output: job.report(4000).split_once('\n').map_or(String::new(), |(_, rest)| rest.to_string()),
    }).collect()
}

#[tauri::command]
pub async fn background_stop(id: String) -> Result<(), String> {
    let job = lock(jobs()).1.iter().find(|job| job.id == id).cloned().ok_or("Lệnh này không còn chạy.")?;
    tokio::task::spawn_blocking(move || job.stop()).await.map_err(|e| e.to_string())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lim-jobs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::agent::workspace_root(dir.to_str().unwrap()).unwrap()
    }

    fn alive(pid: &str) -> bool {
        let out = std::process::Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).contains(pid)
    }

    /// The real Python process, also when it comes from the Microsoft Store, ends with the job.
    #[test]
    fn a_job_runs_on_is_read_and_is_stopped() {
        let root = folder();
        let client = reqwest::Client::new();
        let ctx = ToolContext { client: &client, cap: 4000, workspace: Some(&root), agent: "code" };
        tauri::async_runtime::block_on(async {
            let first = start(&root, "python -c \"import os,time; open('pid.txt','w').write(str(os.getpid())); print('sẵn sàng'); time.sleep(120)\"", 4000).await.unwrap();
            let id = first.split(' ').next().unwrap().to_string();
            // A cold PowerShell may take longer than the first look.
            let mut read = first;
            for _ in 0..60 {
                if read.contains("sẵn sàng") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
                read = BackgroundJob.run(&json!({"id": id}), &ctx).await.unwrap();
            }
            assert!(read.contains("sẵn sàng") && read.contains("đang chạy"), "{read}");
            assert!(background_jobs().iter().any(|job| job.id == id && job.output.contains("sẵn sàng")));
            let pid = std::fs::read_to_string(root.join("pid.txt")).unwrap();
            assert!(alive(&pid));
            // Another project does not reach it.
            let other = folder();
            let elsewhere = ToolContext { client: &client, cap: 4000, workspace: Some(&other), agent: "code" };
            assert!(BackgroundJob.run(&json!({"id": id, "action": "stop"}), &elsewhere).await.is_err());
            let stopped = BackgroundJob.run(&json!({"id": id.trim_start_matches("job-"), "action": "stop"}), &ctx).await.unwrap();
            assert!(stopped.contains("đã bị dừng"), "{stopped}");
            tokio::time::sleep(Duration::from_millis(700)).await;
            assert!(!alive(&pid), "python still runs after the stop");
            assert!(!background_jobs().iter().any(|job| job.id == id));
            let _ = std::fs::remove_dir_all(other);
        });
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_short_command_reports_how_it_ended() {
        let root = folder();
        let out = tauri::async_runtime::block_on(async {
            let mut out = start(&root, "Write-Output 'xong việc'; exit 3", 4000).await.unwrap();
            let id = out.split(' ').next().unwrap().to_string();
            for _ in 0..60 {
                if out.contains("mã thoát") {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
                out = find(&root, &id).unwrap().report(4000);
            }
            out
        });
        assert!(out.contains("đã xong, mã thoát 3") && out.contains("xong việc"), "{out}");
        assert!(find(&root, "job-999999").err().unwrap().contains("Các lệnh"));
        let _ = std::fs::remove_dir_all(root);
    }
}
