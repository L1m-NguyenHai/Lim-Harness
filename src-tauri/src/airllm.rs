//! Windows-only worker for Cookbook experiments. Ollama does not share its cache or process.
use serde_json::{json, Value};
use tauri::ipc::Channel;
#[cfg(windows)]
use tauri::Manager;

#[cfg(windows)]
mod windows {
    use super::*;
    use crate::searxng::job;
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        os::windows::{ffi::OsStrExt, process::CommandExt},
        path::{Component, Path, PathBuf},
        process::{Command, Stdio},
        sync::Mutex,
    };

    const RUNNER: &str = include_str!("../../scripts/airllm_runner.py");
    const MODELS: [(&str, u64); 2] = [("qwen-05b", 1_000_000_000), ("qwen-7b", 15_200_000_000)];
    // Only one install/check/experiment may own resources at a time.
    static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

    struct Active {
        job: isize,
        cancelled: bool,
    }

    pub(super) fn root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
        let path = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("airllm");
        fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        Ok(path)
    }

    fn python(root: &Path) -> PathBuf {
        root.join("venv/Scripts/python.exe")
    }

    fn free_bytes(path: &Path) -> Option<u64> {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0;
        // The NUL-terminated path and the output pointer live for this call.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                path.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(free)
    }

    fn prepared(root: &Path) -> bool {
        let Ok(marker) = fs::read(root.join("ready.json")) else {
            return false;
        };
        let Ok(files) = serde_json::from_slice::<std::collections::BTreeMap<String, u64>>(&marker)
        else {
            return false;
        };
        !files.is_empty()
            && root.join("weights/config.json").is_file()
            && files.iter().all(|(name, size)| {
                let path = Path::new(name);
                (path.starts_with("layers") || path.starts_with("weights"))
                    && path
                        .components()
                        .all(|part| matches!(part, Component::Normal(_)))
                    && *size > 0
                    && fs::metadata(root.join(path))
                        .is_ok_and(|metadata| metadata.is_file() && metadata.len() == *size)
            })
    }

    pub(super) fn status(root: &Path) -> Value {
        json!({
            "supported": true,
            "hasEnvironment": python(root).is_file(),
            "diskAvailableBytes": free_bytes(root),
            "busy": ACTIVE.lock().is_ok_and(|active| active.is_some()),
            "models": MODELS.map(|(id, download)| json!({"id":id,"downloadBytes":download,"splitBytes":download,"prepared":prepared(&root.join(id))})),
        })
    }

    pub(super) fn stop() -> bool {
        let Ok(mut active) = ACTIVE.lock() else {
            return false;
        };
        let Some(active) = active.as_mut() else {
            return false;
        };
        active.cancelled = true;
        job::terminate_members(active.job);
        true
    }

    pub(super) fn task(
        root: PathBuf,
        action: &str,
        model: Option<String>,
        prompt: Option<String>,
        events: Channel<Value>,
    ) -> Result<(), String> {
        let mut request = json!({"action":action,"root":root});
        match action {
            "install" | "check" => (),
            "prepare" | "run" => {
                let id = model.as_deref().ok_or("Chọn model AirLLM.")?;
                let (_, download) = MODELS
                    .iter()
                    .find(|(key, _)| *key == id)
                    .ok_or("Model AirLLM không hợp lệ.")?;
                request["model"] = json!(id);
                request["downloadBytes"] = json!(download);
                if action == "run" {
                    if !prepared(&root.join(id)) {
                        return Err("Hãy tải và chuẩn bị model trước.".into());
                    }
                    let prompt = prompt.as_deref().unwrap_or_default().trim();
                    if prompt.is_empty() || prompt.len() > 4096 {
                        return Err("Nhập prompt từ 1 đến 4.096 byte UTF-8.".into());
                    }
                    request["prompt"] = json!(prompt);
                }
            }
            _ => return Err("Tác vụ AirLLM không hợp lệ.".into()),
        }

        let mut cmd = if action == "install" {
            let mut command = Command::new("py.exe");
            command.arg("-3.11");
            command
        } else {
            if !python(&root).is_file() {
                return Err("Hãy cài AirLLM trong Cài đặt → Thiết lập.".into());
            }
            Command::new(python(&root))
        };
        cmd.args(["-I", "-u", "-c", RUNNER])
            .current_dir(&root)
            .env_remove("HF_TOKEN")
            .env_remove("HUGGING_FACE_HUB_TOKEN")
            .env("HF_HOME", root.join("hf"))
            .env("HF_HUB_CACHE", root.join("hf/hub"))
            .env("HF_ENDPOINT", "https://huggingface.co")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(0x0800_0000);

        let mut active = ACTIVE.lock().map_err(|_| "AirLLM không khả dụng.")?;
        if active.is_some() {
            return Err("AirLLM đang có tác vụ khác.".into());
        }
        let job_handle = job::create().ok_or("Không tạo được nhóm tiến trình AirLLM.")?;
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(error) => {
                job::close(job_handle);
                return Err(if action == "install" {
                    "Không tìm thấy Python Launcher. Cài Python 3.11 x64 từ python.org và thử lại."
                        .into()
                } else {
                    format!("Không mở được runtime AirLLM: {error}")
                });
            }
        };
        // The worker waits on stdin before starting dependencies or downloads.
        if !job::assign(job_handle, child.id()) {
            let _ = child.kill();
            let _ = child.wait();
            job::close(job_handle);
            return Err("Không quản lý được vòng đời tiến trình AirLLM.".into());
        }
        // The Windows launcher may already have created its Python child while waiting on stdin.
        job::adopt_tree(job_handle, vec![child.id()]);
        *active = Some(Active {
            job: job_handle,
            cancelled: false,
        });
        drop(active);
        let _ = events.send(json!({"type":"started"}));

        let stderr = child.stderr.take().unwrap();
        let errors = std::thread::spawn(move || {
            let mut tail = String::new();
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if !line.trim().is_empty() {
                    tail = line.chars().take(800).collect();
                }
            }
            tail
        });
        let stdin = child.stdin.take().unwrap();
        let sent = writeln!(&stdin, "{request}");
        drop(stdin);

        let mut worker_error = None;
        for line in BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok)
        {
            let Ok(event) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if event["type"] == "error" {
                worker_error = event["text"].as_str().map(str::to_string);
            } else {
                let _ = events.send(event);
            }
        }
        let result = child.wait();
        let mut active = ACTIVE.lock().map_err(|_| "AirLLM không khả dụng.")?;
        let cancelled = active.take().is_some_and(|state| state.cancelled);
        job::close(job_handle);
        drop(active);
        let tail = errors.join().unwrap_or_default();
        if cancelled {
            let _ = events.send(json!({"type":"cancelled"}));
            return Ok(());
        }
        sent.map_err(|e| format!("Không gửi được tác vụ AirLLM: {e}"))?;
        let result = result.map_err(|e| e.to_string())?;
        if !result.success() {
            if action == "install" && worker_error.is_none() {
                return Err("Cần Python 3.11 x64 đã đăng ký với Python Launcher.".into());
            }
            return Err(
                worker_error.unwrap_or_else(|| format!("AirLLM dừng với mã {result}. {tail}"))
            );
        }
        let _ = events.send(json!({"type":"done"}));
        Ok(())
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::Arc;

        #[test]
        #[ignore = "Requires the installed AirLLM environment, CUDA and public Qwen 0.5B weights"]
        fn airllm_live_qwen_05b() {
            let root = PathBuf::from(
                std::env::var_os("LIM_AIRLLM_SMOKE_ROOT").expect("set the AirLLM cache path"),
            );
            let model = Some("qwen-05b".to_string());
            let prompt = Some("Name the capital of France in one short sentence.".to_string());
            let recorded = Arc::new(Mutex::new(Vec::new()));
            let sink = Arc::clone(&recorded);
            let channel = Channel::new(move |body| {
                if let tauri::ipc::InvokeResponseBody::Json(json) = body {
                    if let Ok(event) = serde_json::from_str::<Value>(&json) {
                        sink.lock().unwrap().push(event);
                    }
                }
                Ok(())
            });
            task(root.clone(), "check", None, None, channel.clone()).unwrap();
            assert!(recorded
                .lock()
                .unwrap()
                .iter()
                .any(|event| event["type"] == "device"));
            if !prepared(&root.join("qwen-05b")) {
                task(
                    root.clone(),
                    "prepare",
                    model.clone(),
                    None,
                    channel.clone(),
                )
                .unwrap();
            }
            assert!(prepared(&root.join("qwen-05b")));
            task(
                root.clone(),
                "run",
                model.clone(),
                prompt.clone(),
                channel.clone(),
            )
            .unwrap();
            {
                let recorded = recorded.lock().unwrap();
                assert!(recorded.iter().any(|event| event["type"] == "delta"));
                let metrics = recorded
                    .iter()
                    .find(|event| event["type"] == "metrics")
                    .expect("generated metrics");
                assert!(metrics["tokens"].as_u64().unwrap() > 0);
                println!("AirLLM 0.5B metrics: {metrics}");
            }
            let stopped = Arc::new(Mutex::new(false));
            let stopped_sink = Arc::clone(&stopped);
            let channel = Channel::new(move |body| {
                if let tauri::ipc::InvokeResponseBody::Json(json) = body {
                    let event: Value = serde_json::from_str(&json).unwrap();
                    if event["type"] == "progress" && event["text"] == "Đang sinh câu trả lời…"
                    {
                        assert!(stop());
                    }
                    if event["type"] == "cancelled" {
                        *stopped_sink.lock().unwrap() = true;
                    }
                }
                Ok(())
            });
            task(root.clone(), "run", model, prompt, channel).unwrap();
            assert!(*stopped.lock().unwrap());
            assert!(prepared(&root.join("qwen-05b")));
        }
    }
}

#[tauri::command]
pub async fn airllm_status(app: tauri::AppHandle) -> Result<Value, String> {
    #[cfg(windows)]
    return Ok(windows::status(&windows::root(&app)?));
    #[cfg(not(windows))]
    Ok(json!({"supported":false,"models":[]}))
}

#[tauri::command]
pub async fn airllm_task(
    app: tauri::AppHandle,
    action: String,
    model: Option<String>,
    prompt: Option<String>,
    on_event: Channel<Value>,
) -> Result<(), String> {
    // AirLLM installs packages and downloads models from Hugging Face.
    harness_privacy::network::connect(harness_privacy::network::Purpose::Download, "https://huggingface.co", &format!("airllm {action}"))?;
    #[cfg(windows)]
    {
        let root = windows::root(&app)?;
        return tauri::async_runtime::spawn_blocking(move || {
            windows::task(root, &action, model, prompt, on_event)
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    Err("AirLLM thử nghiệm hiện yêu cầu Windows và GPU NVIDIA.".into())
}

#[tauri::command]
pub fn airllm_stop() -> bool {
    #[cfg(windows)]
    return windows::stop();
    #[cfg(not(windows))]
    false
}
