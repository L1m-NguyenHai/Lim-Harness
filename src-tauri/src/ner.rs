use crate::{
    chatgpt,
    privacy::{self, Kind, Span},
    runtime::Runtime,
    storage::Store,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use tauri::{State, Webview};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
    time::{timeout, Instant},
};

const RUNNER: &str = include_str!("../../scripts/privacy_ner.py");
const REVISION: &str = "0292941f879af923edf4acf5b082b41f7492b352";
const SETTING: &str = "privacy_ner";
const MAX_LINE: u64 = 256 * 1024;

struct Job(#[allow(dead_code)] isize);

impl Drop for Job {
    fn drop(&mut self) {
        #[cfg(windows)]
        crate::searxng::job::close(self.0);
    }
}

struct Process {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    _job: Job,
}

impl Process {
    async fn input(&mut self, value: Value) -> Result<(), String> {
        let line = format!("{value}\n");
        self.input
            .write_all(line.as_bytes())
            .await
            .map_err(|_| "Runtime NER đã ngắt. Hãy thử lại.".into())
    }

    async fn output(&mut self) -> Result<Value, String> {
        let mut bytes = Vec::new();
        (&mut self.output)
            .take(MAX_LINE)
            .read_until(b'\n', &mut bytes)
            .await
            .map_err(|_| "Không đọc được kết quả NER.")?;
        if bytes.last() != Some(&b'\n') {
            return Err("Runtime NER đã dừng hoặc trả dữ liệu không hợp lệ.".into());
        }
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| "Runtime NER trả dữ liệu không hợp lệ.")?;
        if value.get("error").is_some() {
            return Err("Runtime NER gặp lỗi. Kiểm tra hoặc cài lại trong Cài đặt.".into());
        }
        Ok(value)
    }
}

pub struct Ner {
    root: PathBuf,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    worker: Option<Process>,
    approvals: HashMap<String, Pending>,
}

struct Pending {
    session: String,
    model: String,
    effort: Option<String>,
    raw: [u8; 32],
    text: String,
    expires: Instant,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudReview {
    approval_id: String,
    text: String,
}

#[derive(Deserialize)]
struct PythonSpan {
    label: String,
    start: usize,
    end: usize,
}

fn byte_spans(input: &str, spans: Vec<PythonSpan>) -> Result<Vec<Span>, String> {
    let offsets: Vec<_> = input
        .char_indices()
        .map(|(byte, _)| byte)
        .chain([input.len()])
        .collect();
    spans
        .into_iter()
        .map(|span| {
            let kind = match span.label.as_str() {
                "PERSON" => Kind::Person,
                "LOCATION" => Kind::Location,
                "ORGANIZATION" => Kind::Organization,
                _ => return Err("Runtime NER trả loại thực thể chưa được hỗ trợ.".into()),
            };
            if span.start >= span.end || span.end >= offsets.len() {
                return Err("Runtime NER trả vị trí ký tự không hợp lệ.".into());
            }
            Ok(Span {
                kind,
                start: offsets[span.start],
                end: offsets[span.end],
            })
        })
        .collect()
}

impl Ner {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            inner: Mutex::new(Inner::default()),
        }
    }

    fn python(&self) -> PathBuf {
        self.root.join("venv/Scripts/python.exe")
    }

    fn ready(&self) -> bool {
        self.python().is_file()
            && std::fs::read_to_string(self.root.join("ready")).is_ok_and(|s| s == REVISION)
            && ["config.json", "tokenizer.json", "model.safetensors"]
                .iter()
                .all(|name| self.root.join("model").join(name).is_file())
    }

    fn process(&self, mut command: Command, mode: &str) -> Result<Process, String> {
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
            .env("HF_HOME", self.root.join("hf"))
            .env("HF_HUB_CACHE", self.root.join("hf/hub"))
            .env("HF_HUB_DISABLE_IMPLICIT_TOKEN", "1")
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .env("HF_HUB_DISABLE_XET", "1")
            .env("HF_ENDPOINT", "https://huggingface.co")
            .kill_on_drop(true);
        if mode != "setup" {
            command
                .env("HF_HUB_OFFLINE", "1")
                .env("TRANSFORMERS_OFFLINE", "1");
        }
        #[cfg(windows)]
        let job = Job(crate::searxng::job::create().ok_or("Không tạo được nhóm tiến trình NER.")?);
        #[cfg(not(windows))]
        let job = Job(0);

        let mut child = command
            .spawn()
            .map_err(|_| "Không mở được Python cho NER.")?;
        #[cfg(windows)]
        {
            let id = child.id().ok_or("Không có tiến trình NER.")?;
            if !crate::searxng::job::assign(job.0, id) {
                return Err("Không quản lý được vòng đời tiến trình NER.".into());
            }
            crate::searxng::job::adopt_tree(job.0, vec![id]);
        }
        let input = child.stdin.take().ok_or("Không mở được đầu vào NER.")?;
        let output = child.stdout.take().ok_or("Không mở được đầu ra NER.")?;
        Ok(Process {
            child,
            input,
            output: BufReader::new(output),
            _job: job,
        })
    }

    async fn detect(&self, inner: &mut Inner, text: &str) -> Result<Vec<Span>, String> {
        if !self.ready() {
            return Err("NER đang bật nhưng runtime chưa sẵn sàng. Cài lại hoặc chuyển về regex trong Cài đặt.".into());
        }
        let result = timeout(Duration::from_secs(45), async {
            if inner.worker.is_none() {
                let mut worker = self.process(Command::new(self.python()), "serve")?;
                if worker.output().await?["ready"] != true {
                    return Err("Runtime NER chưa sẵn sàng.".into());
                }
                inner.worker = Some(worker);
            }
            let worker = inner.worker.as_mut().ok_or("Runtime NER chưa sẵn sàng.")?;
            worker.input(json!({"text": text})).await?;
            let spans = serde_json::from_value(worker.output().await?["spans"].clone())
                .map_err(|_| "Thiếu kết quả NER.")?;
            byte_spans(text, spans)
        })
        .await
        .unwrap_or_else(|_| Err("NER hết thời gian xử lý. Hãy thử lại.".into()));
        if result.is_err() {
            inner.worker = None;
        }
        result
    }

    pub async fn preview(
        &self,
        store: &Store,
        session: String,
        model: String,
        effort: Option<String>,
        raw: &str,
    ) -> Result<CloudReview, String> {
        if !model.starts_with(chatgpt::MODEL_PREFIX)
            || model.len() > 200
            || !store.session_exists(&session)?
        {
            return Err("Chọn phiên và model ChatGPT trước khi xem trước.".into());
        }
        chatgpt::validate_effort(effort.as_deref())?;
        let mut inner = self
            .inner
            .try_lock()
            .map_err(|_| "NER đang xử lý. Hãy thử lại khi tác vụ hiện tại xong.")?;
        let (normalized, mut spans) = privacy::prepare(raw)?;
        if store.setting(SETTING)? == "1" {
            spans.extend(self.detect(&mut inner, &normalized).await?);
        }
        let text = privacy::redact(&normalized, spans);
        let approval_id = uuid::Uuid::new_v4().to_string();
        inner
            .approvals
            .retain(|_, item| item.session != session && item.expires > Instant::now());
        if inner.approvals.len() >= 24 {
            return Err("Có quá nhiều lượt đang chờ duyệt.".into());
        }
        inner.approvals.insert(
            approval_id.clone(),
            Pending {
                session,
                model,
                effort,
                raw: Sha256::digest(raw.trim().as_bytes()).into(),
                text: text.clone(),
                expires: Instant::now() + Duration::from_secs(300),
            },
        );
        Ok(CloudReview { approval_id, text })
    }

    pub async fn approved(
        &self,
        id: &str,
        session: &str,
        model: &str,
        effort: Option<&str>,
        raw: &str,
    ) -> Result<String, String> {
        let mut inner = self
            .inner
            .try_lock()
            .map_err(|_| "Bộ lọc đang xử lý. Hãy thử lại.")?;
        let digest: [u8; 32] = Sha256::digest(raw.trim().as_bytes()).into();
        if !inner.approvals.get(id).is_some_and(|pending| {
            pending.session == session
                && pending.model == model
                && pending.effort.as_deref() == effort
                && pending.raw == digest
                && pending.expires > Instant::now()
        }) {
            return Err(
                "Bản duyệt đã thay đổi, hết hạn hoặc đã được dùng. Hãy xem trước lại.".into(),
            );
        }
        inner
            .approvals
            .remove(id)
            .map(|pending| pending.text)
            .ok_or("Không tìm thấy bản duyệt.".into())
    }
}

#[tauri::command]
pub fn ner_status(
    view: Webview,
    runtime: State<'_, Arc<Runtime>>,
    ner: State<'_, Ner>,
) -> Result<Value, String> {
    chatgpt::main_view(&view)?;
    Ok(
        json!({"enabled": runtime.store.setting(SETTING)? == "1", "installed": ner.ready(), "supported": cfg!(windows)}),
    )
}

#[tauri::command]
pub async fn ner_set_enabled(
    view: Webview,
    runtime: State<'_, Arc<Runtime>>,
    ner: State<'_, Ner>,
    enabled: bool,
) -> Result<(), String> {
    chatgpt::main_view(&view)?;
    let mut inner = ner.inner.try_lock().map_err(|_| "NER đang xử lý.")?;
    if enabled && !ner.ready() {
        return Err("Cài runtime NER trước khi bật.".into());
    }
    runtime
        .store
        .set_setting(SETTING, if enabled { "1" } else { "0" })?;
    inner.approvals.clear();
    if !enabled {
        inner.worker = None;
    }
    Ok(())
}

#[tauri::command]
pub async fn ner_install(view: Webview, ner: State<'_, Ner>) -> Result<(), String> {
    chatgpt::main_view(&view)?;
    if !cfg!(windows) {
        return Err("Bộ cài NER hiện hỗ trợ Windows.".into());
    }
    let mut inner = ner.inner.try_lock().map_err(|_| "NER đang xử lý.")?;
    inner.worker = None;
    inner.approvals.clear();
    std::fs::create_dir_all(&ner.root).map_err(|_| "Không tạo được thư mục runtime NER.")?;
    async fn preflight(program: &str, args: &[&str]) -> bool {
        let mut command = Command::new(program);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        command
            .args(args)
            .args([
                "-I",
                "-c",
                "import sys; sys.exit(sys.version_info[:2] != (3, 11))",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        matches!(timeout(Duration::from_secs(10), command.status()).await, Ok(Ok(status)) if status.success())
    }
    let bootstrap = if preflight("py.exe", &["-3.11"]).await {
        let mut command = Command::new("py.exe");
        command.arg("-3.11");
        command
    } else if preflight("python.exe", &[]).await {
        Command::new("python.exe")
    } else {
        return Err("Không thấy Python 3.11. Cài Python 3.11 x64 rồi thử lại.".into());
    };
    let mut process = ner.process(bootstrap, "setup")?;
    timeout(Duration::from_secs(1800), async {
        process.input(json!({"runner": RUNNER})).await?;
        if process.output().await?["ready"] != true {
            return Err("Cài NER chưa hoàn thành.".into());
        }
        let status = process
            .child
            .wait()
            .await
            .map_err(|_| "Không xác nhận được trình cài NER.")?;
        if status.success() && ner.ready() {
            Ok(())
        } else {
            Err("Cài NER chưa hoàn thành.".into())
        }
    })
    .await
    .unwrap_or_else(|_| Err("Cài NER hết thời gian. Kiểm tra mạng và dung lượng ổ đĩa.".into()))
}

#[tauri::command]
pub async fn ner_benchmark(view: Webview, ner: State<'_, Ner>) -> Result<Value, String> {
    chatgpt::main_view(&view)?;
    let mut inner = ner.inner.try_lock().map_err(|_| "NER đang xử lý.")?;
    if !ner.ready() {
        return Err("Cài runtime NER trước khi đo.".into());
    }
    inner.worker = None;
    let mut process = ner.process(Command::new(ner.python()), "benchmark")?;
    timeout(Duration::from_secs(90), process.output())
        .await
        .map_err(|_| "Phép đo NER hết thời gian.")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn exact_cloud_approval_cannot_be_replayed_or_used_for_another_model() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let session = store.create_session().unwrap().id;
        let ner = Ner::new(PathBuf::new());
        let input = "Gửi tới an@example.test";
        let preview = ner
            .preview(
                &store,
                session.clone(),
                "chatgpt:model-a".into(),
                None,
                input,
            )
            .await
            .unwrap();
        assert_eq!(preview.text, "Gửi tới [EMAIL_1]");
        assert!(ner
            .approved(
                &preview.approval_id,
                &session,
                "chatgpt:model-b",
                None,
                input
            )
            .await
            .is_err());
        assert!(ner
            .approved(
                &preview.approval_id,
                &session,
                "chatgpt:model-a",
                None,
                "Tin đã đổi"
            )
            .await
            .is_err());
        assert_eq!(
            ner.approved(
                &preview.approval_id,
                &session,
                "chatgpt:model-a",
                None,
                input
            )
            .await
            .unwrap(),
            preview.text
        );
        assert!(ner
            .approved(
                &preview.approval_id,
                &session,
                "chatgpt:model-a",
                None,
                input
            )
            .await
            .is_err());
        store.set_setting(SETTING, "1").unwrap();
        assert!(ner
            .preview(&store, session, "chatgpt:model-a".into(), None, input)
            .await
            .is_err());
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "Requires the installed NER runtime under LIM_NER_SMOKE_ROOT"]
    async fn live_worker_redacts_through_native_preview() {
        let root = std::env::var_os("LIM_NER_SMOKE_ROOT").expect("LIM_NER_SMOKE_ROOT");
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let session = store.create_session().unwrap().id;
        store.set_setting(SETTING, "1").unwrap();
        let runtime = Ner::new(root.into());
        let input = "Nguyễn Văn An làm việc tại Hà Nội. Mail an@example.test";
        let review = runtime
            .preview(&store, session, "chatgpt:fixture".into(), None, input)
            .await
            .unwrap();
        assert!(
            review.text.contains("[PERSON_")
                && review.text.contains("[LOCATION_")
                && review.text.contains("[EMAIL_"),
            "{}",
            review.text
        );
    }

    #[test]
    fn preserves_utf8_offsets_and_structured_mask_priority() {
        let (text, mut spans) = privacy::prepare("Ở Hội An, mail bình@example.test").unwrap();
        let entities = vec![
            PythonSpan {
                label: "LOCATION".into(),
                start: 2,
                end: 8,
            },
            PythonSpan {
                label: "PERSON".into(),
                start: 15,
                end: 19,
            },
        ];
        spans.extend(byte_spans(&text, entities).unwrap());
        assert_eq!(
            privacy::redact(&text, spans),
            "Ở [LOCATION_1], mail [EMAIL_2]"
        );
        assert!(byte_spans(
            "É",
            vec![PythonSpan {
                label: "PERSON".into(),
                start: 0,
                end: 2
            }]
        )
        .is_err());
    }
}
