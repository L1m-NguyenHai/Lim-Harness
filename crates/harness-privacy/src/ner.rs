//! Named-entity detection, shared by the desktop app and the CLI (one install, one config).
//!
//! Two engines:
//! - `onnx` (default): the PII model of the NCKH paper (XLM-R, 10 labels: names, phones, emails,
//!   addresses, dates of birth, identifiers, usernames, network identifiers, secrets, private
//!   URLs) run in-process with ONNX Runtime from `<root>/onnx` (see `crate::onnx`).
//! - `python`: a token classifier from Hugging Face in a local Python worker (PyTorch). The
//!   default model, `NlpHUST/ner-vietnamese-electra-base` (people, places, organisations), is
//!   the earlier placeholder; any PERSON/LOCATION/ORGANIZATION model can be set in `config.json`.
use crate::detect::{Kind, Span};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
    time::timeout,
};

const RUNNER: &str = include_str!("../../../scripts/privacy_ner.py");
pub const DEFAULT_MODEL: &str = "NlpHUST/ner-vietnamese-electra-base";
pub const DEFAULT_REVISION: &str = "0292941f879af923edf4acf5b082b41f7492b352";
const MAX_LINE: u64 = 256 * 1024;
/// The worker refuses more than 12 000 bytes; longer text is sent in pieces.
const CHUNK: usize = 10_000;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A source of entity spans. The Python worker is one; tests use a fake.
pub trait Entities: Send + Sync {
    /// Whether the user turned entity detection on. When on, a failure blocks sending.
    fn enabled(&self) -> bool;
    /// What the findings depend on besides the text (engine, model, threshold).
    fn settings(&self) -> String {
        String::new()
    }
    fn find<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<Vec<Span>, String>>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Onnx,
    Python,
}

impl Engine {
    pub fn name(self) -> &'static str {
        match self {
            Engine::Onnx => "onnx",
            Engine::Python => "python",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub engine: Engine,
    pub model: String,
    pub revision: String,
    /// Entities below this confidence (0–1) are ignored.
    pub threshold: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self { enabled: false, engine: Engine::default(), model: DEFAULT_MODEL.into(), revision: DEFAULT_REVISION.into(), threshold: 0.0 }
    }
}

/// `%LOCALAPPDATA%\OpenHarness\privacy-ner`, shared by the desktop app and the CLI.
pub fn default_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("OpenHarness")
        .join("privacy-ner")
}

pub struct Ner {
    root: PathBuf,
    worker: Mutex<Option<Process>>,
    #[cfg(feature = "onnx")]
    onnx: std::sync::Mutex<Option<std::sync::Arc<crate::onnx::Model>>>,
}

impl Ner {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            worker: Mutex::new(None),
            #[cfg(feature = "onnx")]
            onnx: std::sync::Mutex::new(None),
        }
    }

    /// Where the ONNX engine's files live: model, tokenizer, config and the runtime library.
    pub fn onnx_dir(&self) -> PathBuf {
        self.root.join("onnx")
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A setting that exists but cannot be read counts as on: a send then stops with an error, or
    /// is checked, instead of leaving unchecked.
    pub fn config(&self) -> Config {
        match std::fs::read(self.root.join("config.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).ok(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Config::default()),
            Err(_) => None,
        }
        .unwrap_or(Config { enabled: true, ..Config::default() })
    }

    pub async fn set_config(&self, config: &Config) -> Result<(), String> {
        if config.model.is_empty() || config.model.len() > 120 || config.model.contains("..") || !config.model.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c)) {
            return Err("Tên model NER không hợp lệ (dạng tổ-chức/tên trên Hugging Face).".into());
        }
        if config.revision.is_empty() || config.revision.len() > 64 || !config.revision.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
            return Err("Revision NER không hợp lệ.".into());
        }
        if !(0.0..=1.0).contains(&config.threshold) {
            return Err("Ngưỡng NER phải từ 0 đến 1.".into());
        }
        if config.enabled && !self.ready_for(config) {
            return Err("Cài model NER này trước khi bật.".into());
        }
        let previous = self.config();
        std::fs::create_dir_all(&self.root).map_err(|_| "Không tạo được thư mục NER.")?;
        let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
        // Replaced in one step: the CLI or the app may be reading it.
        let temp = self.root.join("config.json.tmp");
        std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, self.root.join("config.json"))).map_err(|_| "Không lưu được cấu hình NER.")?;
        if previous.model != config.model || previous.revision != config.revision || previous.engine != config.engine || !config.enabled {
            *self.worker.lock().await = None;
            #[cfg(feature = "onnx")]
            {
                *self.onnx.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        }
        Ok(())
    }

    fn python(&self) -> PathBuf {
        if cfg!(windows) {
            self.root.join("venv/Scripts/python.exe")
        } else {
            self.root.join("venv/bin/python")
        }
    }

    /// The configured model is downloaded and its runtime works offline.
    pub fn ready(&self) -> bool {
        self.ready_for(&self.config())
    }

    fn ready_for(&self, config: &Config) -> bool {
        if config.engine == Engine::Onnx {
            #[cfg(feature = "onnx")]
            return crate::onnx::installed(&self.onnx_dir());
            #[cfg(not(feature = "onnx"))]
            return false;
        }
        let marker = std::fs::read_to_string(self.root.join("ready")).unwrap_or_default();
        // Installs made before the model became configurable wrote only the revision.
        let current = marker == format!("{}@{}", config.model, config.revision)
            || (marker == DEFAULT_REVISION && config.model == DEFAULT_MODEL && config.revision == DEFAULT_REVISION);
        self.python().is_file()
            && current
            && ["config.json", "tokenizer.json", "model.safetensors"].iter().all(|name| self.root.join("model").join(name).is_file())
    }

    fn process(&self, mut command: Command, mode: &str, config: &Config) -> Result<Process, String> {
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        command
            .args(["-I", "-u", "-c", RUNNER, mode])
            .arg(&self.root)
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env_remove("HF_TOKEN")
            .env_remove("HUGGING_FACE_HUB_TOKEN")
            .env_remove("HF_TOKEN_PATH")
            .env_remove("HF_HUB_OFFLINE")
            .env_remove("TRANSFORMERS_OFFLINE")
            .env("LIM_NER_MODEL", &config.model)
            .env("LIM_NER_REVISION", &config.revision)
            .env("HF_HOME", self.root.join("hf"))
            .env("HF_HUB_CACHE", self.root.join("hf/hub"))
            .env("HF_HUB_DISABLE_IMPLICIT_TOKEN", "1")
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .env("HF_HUB_DISABLE_XET", "1")
            .env("HF_ENDPOINT", "https://huggingface.co")
            .kill_on_drop(true);
        if mode != "setup" {
            command.env("HF_HUB_OFFLINE", "1").env("TRANSFORMERS_OFFLINE", "1");
        }
        let job = job::Job::new().ok_or("Không tạo được nhóm tiến trình NER.")?;
        let mut child = command.spawn().map_err(|_| "Không mở được Python cho NER.")?;
        if let Some(id) = child.id() {
            if !job.assign(id) {
                return Err("Không quản lý được vòng đời tiến trình NER.".into());
            }
        }
        let input = child.stdin.take().ok_or("Không mở được đầu vào NER.")?;
        let output = child.stdout.take().ok_or("Không mở được đầu ra NER.")?;
        Ok(Process { child, input, output: BufReader::new(output), _job: job })
    }

    /// Entity spans (byte offsets into `text`) at or above the configured confidence.
    pub async fn detect(&self, text: &str) -> Result<Vec<Span>, String> {
        let config = self.config();
        if !self.ready_for(&config) {
            return Err("NER đang bật nhưng chưa cài xong. Cài lại, hoặc tắt NER để chỉ dùng bộ lọc regex.".into());
        }
        if config.engine == Engine::Onnx {
            return self.detect_onnx(text, config.threshold).await;
        }
        let mut worker = self.worker.lock().await;
        let result = timeout(Duration::from_secs(45), async {
            if worker.is_none() {
                let mut process = self.process(Command::new(self.python()), "serve", &config)?;
                if process.output().await?["ready"] != true {
                    return Err("Runtime NER chưa sẵn sàng.".to_string());
                }
                *worker = Some(process);
            }
            let process = worker.as_mut().ok_or("Runtime NER chưa sẵn sàng.")?;
            let mut spans = Vec::new();
            for (offset, piece) in chunks(text, CHUNK) {
                process.input(json!({"text": piece})).await?;
                let found: Vec<RawSpan> = serde_json::from_value(process.output().await?["spans"].clone()).map_err(|_| "Thiếu kết quả NER.")?;
                for span in byte_spans(piece, found, config.threshold)? {
                    spans.push(Span { kind: span.kind, start: span.start + offset, end: span.end + offset });
                }
            }
            Ok(spans)
        })
        .await
        .unwrap_or_else(|_| Err("NER hết thời gian xử lý. Hãy thử lại.".into()));
        if result.is_err() {
            *worker = None;
        }
        result
    }

    #[cfg(feature = "onnx")]
    async fn detect_onnx(&self, text: &str, threshold: f32) -> Result<Vec<Span>, String> {
        let loaded = self.onnx.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let dir = self.onnx_dir();
        let text = text.to_string();
        let job = tokio::task::spawn_blocking(move || {
            let model = match loaded {
                Some(model) => model,
                None => std::sync::Arc::new(crate::onnx::Model::load(&dir)?),
            };
            let spans = model.detect(&text, threshold)?;
            Ok::<_, String>((model, spans))
        });
        let (model, spans) = timeout(Duration::from_secs(45), job)
            .await
            .map_err(|_| "NER hết thời gian xử lý. Hãy thử lại.".to_string())?
            .map_err(|_| "NER dừng bất thường.".to_string())??;
        *self.onnx.lock().unwrap_or_else(|e| e.into_inner()) = Some(model);
        Ok(spans)
    }

    #[cfg(not(feature = "onnx"))]
    async fn detect_onnx(&self, _text: &str, _threshold: f32) -> Result<Vec<Span>, String> {
        Err("Bản build này không có engine ONNX.".into())
    }

    /// Installs the ONNX engine from a folder holding the model files and the runtime library
    /// (`model.int8.onnx`, `tokenizer.json`, `config.json`, `onnxruntime.dll`), then loads it once
    /// to check that the runtime can run the model.
    #[cfg(feature = "onnx")]
    pub async fn install_onnx(&self, from: &Path) -> Result<(), String> {
        let dir = self.onnx_dir();
        if from.canonicalize().ok() != dir.canonicalize().ok() {
            for name in crate::onnx::FILES {
                if !from.join(name).is_file() {
                    return Err(format!("Thư mục {} thiếu {name}.", from.display()));
                }
            }
            if crate::onnx::runtime_path(from).is_none() {
                return Err(format!("Thư mục {} thiếu {}.", from.display(), crate::onnx::RUNTIME_FILE));
            }
            *self.onnx.lock().unwrap_or_else(|e| e.into_inner()) = None;
            std::fs::create_dir_all(&dir).map_err(|_| "Không tạo được thư mục model ONNX.")?;
            let mut names: Vec<String> = crate::onnx::FILES.iter().map(|n| n.to_string()).collect();
            if from.join(crate::onnx::RUNTIME_FILE).is_file() {
                names.push(crate::onnx::RUNTIME_FILE.into());
            }
            for optional in ["onnxruntime_providers_shared.dll", "SOURCE.md"] {
                if from.join(optional).is_file() {
                    names.push(optional.into());
                }
            }
            for name in names {
                std::fs::copy(from.join(&name), dir.join(&name)).map_err(|e| format!("Không chép được {name}: {e}"))?;
            }
        }
        let check = dir.clone();
        let model = tokio::task::spawn_blocking(move || {
            let model = crate::onnx::Model::load(&check)?;
            model.detect("Nguyễn Văn An gọi 0912 345 678.", 0.0)?;
            Ok::<_, String>(model)
        })
        .await
        .map_err(|_| "Kiểm tra model ONNX dừng bất thường.".to_string())??;
        *self.onnx.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::sync::Arc::new(model));
        Ok(())
    }

    /// Creates the venv and downloads the configured model (Windows, Python 3.11 x64).
    pub async fn install(&self) -> Result<(), String> {
        if !cfg!(windows) {
            return Err("Bộ cài NER hiện chỉ hỗ trợ Windows.".into());
        }
        let config = self.config();
        *self.worker.lock().await = None;
        std::fs::create_dir_all(&self.root).map_err(|_| "Không tạo được thư mục runtime NER.")?;
        let bootstrap = if preflight("py.exe", &["-3.11"]).await {
            let mut command = Command::new("py.exe");
            command.arg("-3.11");
            command
        } else if preflight("python.exe", &[]).await {
            Command::new("python.exe")
        } else {
            return Err("Không thấy Python 3.11. Cài Python 3.11 x64 rồi thử lại.".into());
        };
        let mut process = self.process(bootstrap, "setup", &config)?;
        timeout(Duration::from_secs(1800), async {
            process.input(json!({"runner": RUNNER})).await?;
            if process.output().await?["ready"] != true {
                return Err("Cài NER chưa hoàn thành.".to_string());
            }
            let status = process.child.wait().await.map_err(|_| "Không xác nhận được trình cài NER.")?;
            if status.success() && self.ready_for(&config) {
                Ok(())
            } else {
                Err("Cài NER chưa hoàn thành.".into())
            }
        })
        .await
        .unwrap_or_else(|_| Err("Cài NER hết thời gian. Kiểm tra mạng và dung lượng ổ đĩa.".into()))
    }

    /// Precision/recall on the worker's built-in Vietnamese sample.
    pub async fn benchmark(&self) -> Result<Value, String> {
        let config = self.config();
        if config.engine == Engine::Onnx {
            return Err("Phép đo trên mẫu chỉ có cho engine Python. Model ONNX đã được đo trên test_fresh/test_ood của bài báo.".into());
        }
        if !self.ready_for(&config) {
            return Err("Cài runtime NER trước khi đo.".into());
        }
        *self.worker.lock().await = None;
        let mut process = self.process(Command::new(self.python()), "benchmark", &config)?;
        timeout(Duration::from_secs(90), process.output()).await.map_err(|_| "Phép đo NER hết thời gian.")?
    }

    pub async fn stop(&self) {
        *self.worker.lock().await = None;
        #[cfg(feature = "onnx")]
        {
            *self.onnx.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
}

impl Entities for Ner {
    fn enabled(&self) -> bool {
        self.config().enabled
    }
    fn settings(&self) -> String {
        format!("{:?}", self.config())
    }
    fn find<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<Vec<Span>, String>> {
        Box::pin(self.detect(text))
    }
}

async fn preflight(program: &str, args: &[&str]) -> bool {
    let mut command = Command::new(program);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
        .args(args)
        .args(["-I", "-c", "import sys; sys.exit(sys.version_info[:2] != (3, 11))"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    matches!(timeout(Duration::from_secs(10), command.status()).await, Ok(Ok(status)) if status.success())
}

/// Pieces of at most `limit` bytes, cut after a newline or space when possible.
fn chunks(text: &str, limit: usize) -> Vec<(usize, &str)> {
    let mut pieces = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + limit).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if end < text.len() {
            if let Some(cut) = text[start..end].rfind(['\n', ' ']).filter(|&cut| cut > limit / 2) {
                end = start + cut + 1;
            }
        }
        pieces.push((start, &text[start..end]));
        start = end;
    }
    pieces
}

struct Process {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    _job: job::Job,
}

impl Process {
    async fn input(&mut self, value: Value) -> Result<(), String> {
        let line = format!("{value}\n");
        self.input.write_all(line.as_bytes()).await.map_err(|_| "Runtime NER đã ngắt. Hãy thử lại.".into())
    }

    async fn output(&mut self) -> Result<Value, String> {
        let mut bytes = Vec::new();
        (&mut self.output).take(MAX_LINE).read_until(b'\n', &mut bytes).await.map_err(|_| "Không đọc được kết quả NER.")?;
        if bytes.last() != Some(&b'\n') {
            return Err("Runtime NER đã dừng hoặc trả dữ liệu không hợp lệ.".into());
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Runtime NER trả dữ liệu không hợp lệ.")?;
        if value.get("error").is_some() {
            return Err("Runtime NER gặp lỗi. Kiểm tra hoặc cài lại NER.".into());
        }
        Ok(value)
    }
}

#[derive(Deserialize)]
pub(crate) struct RawSpan {
    label: String,
    start: usize,
    end: usize,
    #[serde(default = "full")]
    score: f32,
}

fn full() -> f32 {
    1.0
}

/// The worker counts characters; Rust needs byte offsets.
pub(crate) fn byte_spans(input: &str, spans: Vec<RawSpan>, threshold: f32) -> Result<Vec<Span>, String> {
    let offsets: Vec<_> = input.char_indices().map(|(byte, _)| byte).chain([input.len()]).collect();
    let mut result = Vec::new();
    for span in spans {
        let kind = match span.label.as_str() {
            "PERSON" | "PER" => Kind::Person,
            "LOCATION" | "LOC" => Kind::Location,
            "ORGANIZATION" | "ORG" => Kind::Organization,
            _ => continue,
        };
        if span.start >= span.end || span.end >= offsets.len() {
            return Err("Runtime NER trả vị trí ký tự không hợp lệ.".into());
        }
        if span.score >= threshold {
            result.push(Span { kind, start: offsets[span.start], end: offsets[span.end] });
        }
    }
    Ok(result)
}

/// A Windows Job Object ends the worker and everything it started with this handle.
/// Also used for MCP servers (`harness-plugins`).
pub mod job {
    pub struct Job(#[allow(dead_code)] isize);

    #[cfg(windows)]
    impl Job {
        pub fn new() -> Option<Self> {
            use windows_sys::Win32::System::JobObjects::*;
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const std::ffi::c_void, std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
                let job = Job(job as isize);
                (ok != 0).then_some(job)
            }
        }
        pub fn assign(&self, pid: u32) -> bool {
            use windows_sys::Win32::{Foundation::CloseHandle, System::JobObjects::AssignProcessToJobObject, System::Threading::*};
            unsafe {
                let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
                if process.is_null() {
                    return false;
                }
                let ok = AssignProcessToJobObject(self.0 as _, process) != 0;
                CloseHandle(process);
                ok
            }
        }
        /// Ends every process of the job and waits (at most `wait`) until they are gone: Windows
        /// ends them in the background, and until then their folder cannot be deleted.
        pub fn end(&self, wait: std::time::Duration) {
            use windows_sys::Win32::System::JobObjects::*;
            let until = std::time::Instant::now() + wait;
            unsafe {
                TerminateJobObject(self.0 as _, 1);
                loop {
                    let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
                    let ok = QueryInformationJobObject(self.0 as _, JobObjectBasicAccountingInformation, &mut info as *mut _ as *mut std::ffi::c_void, std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32, std::ptr::null_mut());
                    if ok == 0 || info.ActiveProcesses == 0 || std::time::Instant::now() >= until {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
        }
    }
    #[cfg(windows)]
    impl Drop for Job {
        fn drop(&mut self) {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0 as _) };
        }
    }
    #[cfg(not(windows))]
    impl Job {
        pub fn new() -> Option<Self> {
            Some(Job(0))
        }
        pub fn assign(&self, _pid: u32) -> bool {
            true
        }
        pub fn end(&self, _wait: std::time::Duration) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(label: &str, start: usize, end: usize, score: f32) -> RawSpan {
        RawSpan { label: label.into(), start, end, score }
    }

    #[test]
    fn character_offsets_become_byte_offsets_with_aliases_and_threshold() {
        let text = "Ở Hội An, Lê Bình";
        let spans = byte_spans(text, vec![raw("LOC", 2, 8, 0.9), raw("PER", 10, 17, 0.4), raw("MISC", 0, 1, 1.0)], 0.5).unwrap();
        assert_eq!(spans.len(), 1);
        assert_eq!(&text[spans[0].start..spans[0].end], "Hội An");
        assert!(byte_spans("É", vec![raw("PERSON", 0, 2, 1.0)], 0.0).is_err());
    }

    #[test]
    fn long_text_is_cut_at_char_boundaries_near_spaces() {
        let text = "ấ ".repeat(4000);
        let pieces = chunks(&text, 1000);
        assert!(pieces.iter().all(|(_, p)| p.len() <= 1000));
        assert_eq!(pieces.iter().map(|(_, p)| *p).collect::<String>(), text);
        assert!(pieces.windows(2).all(|w| w[0].0 + w[0].1.len() == w[1].0));
    }

    #[tokio::test]
    async fn config_round_trips_and_enabling_needs_an_install() {
        let root = std::env::temp_dir().join(format!("lim-ner-test-{}", std::process::id()));
        let ner = Ner::new(root.clone());
        assert_eq!(ner.config(), Config::default());
        let mut config = Config { threshold: 0.6, ..Config::default() };
        ner.set_config(&config).await.unwrap();
        assert_eq!(ner.config().threshold, 0.6);
        // Cut short or damaged: not silently off.
        std::fs::write(root.join("config.json"), r#"{"enabled": tr"#).unwrap();
        assert!(ner.config().enabled);
        config.enabled = true;
        assert!(ner.set_config(&config).await.is_err());
        config.enabled = false;
        config.model = "../evil".into();
        assert!(ner.set_config(&config).await.is_err());
        let _ = std::fs::remove_dir_all(root);
    }
}
