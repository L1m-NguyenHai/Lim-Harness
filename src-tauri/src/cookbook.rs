use crate::runtime::Runtime;
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{ipc::Channel, State};
use tokio::sync::{watch, OwnedRwLockWriteGuard};
use uuid::Uuid;

const OLLAMA: &str = "http://127.0.0.1:11434";
const CANCELLED: &str = "__cancelled__";
struct Operation {
    id: String,
    cancel: watch::Sender<bool>,
}
pub struct Cookbook {
    active: Mutex<Option<Operation>>,
}
impl Cookbook {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(None),
        }
    }
}
struct OperationGuard {
    cookbook: Arc<Cookbook>,
    id: String,
}
impl Drop for OperationGuard {
    fn drop(&mut self) {
        if let Ok(mut active) = self.cookbook.active.lock() {
            if active.as_ref().is_some_and(|op| op.id == self.id) {
                *active = None;
            }
        }
    }
}

fn send(
    channel: &Channel<Value>,
    id: &str,
    model: &str,
    sequence: &mut u64,
    mut event: Value,
) -> Result<(), String> {
    event["operationId"] = json!(id);
    event["model"] = json!(model);
    event["sequence"] = json!(*sequence);
    *sequence += 1;
    channel
        .send(event)
        .map_err(|_| "Kênh Cookbook đã đóng".into())
}
use harness_core::cookbook::{checked, same_model, valid_model};
async fn get_models(client: &reqwest::Client, path: &str) -> Result<Vec<Value>, String> {
    harness_core::cookbook::models(client, OLLAMA, path).await
}
async fn get_version(client: &reqwest::Client) -> Result<String, String> {
    harness_core::cookbook::version(client, OLLAMA).await
}

#[tauri::command]
pub async fn cookbook_snapshot(runtime: State<'_, Arc<Runtime>>) -> Result<Value, String> {
    let client = runtime.client.clone();
    let hardware = tauri::async_runtime::spawn_blocking(hardware_snapshot);
    let (tags, ps, version, hardware) = tokio::join!(
        get_models(&client, "/api/tags"),
        get_models(&client, "/api/ps"),
        get_version(&client),
        hardware
    );
    let mut errors = Vec::new();
    let available = tags.is_ok();
    let version = version.ok();
    let models=match tags{Ok(models)=>models.into_iter().filter(|m|!m["name"].as_str().is_some_and(|n|n.starts_with(harness_core::ollama::DERIVED))).map(|m|json!({"name":m["name"],"sizeBytes":m["size"],"parameterSize":m["details"]["parameter_size"],"quantizationLevel":m["details"]["quantization_level"],"modifiedAt":m["modified_at"],"decision":m["capabilities"]==json!(["decision"])})).collect::<Vec<_>>(),Err(e)=>{errors.push(e);vec![]}};
    let running=match ps{Ok(models)=>models.into_iter().map(|m|json!({"name":m["name"],"sizeBytes":m["size"],"sizeVramBytes":m["size_vram"],"contextLength":m["context_length"],"expiresAt":m["expires_at"]})).collect::<Vec<_>>(),Err(e)=>{if !errors.contains(&e){errors.push(e)}vec![]}};
    let hardware =
        hardware.unwrap_or_else(|_| unknown_hardware("Không đọc được thông tin phần cứng"));
    let observations = runtime.store.setting("model_observations")?;
    let observations = serde_json::from_str::<Value>(&observations).unwrap_or(Value::Null);
    let measurements = observations
        .as_object()
        .map(|observations| observations.values().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    Ok(
        json!({"ollamaAvailable":available,"version":version,"measurements":measurements,"error":if errors.is_empty(){None}else{Some(errors.join("; "))},"hardware":hardware,"models":models,"running":running}),
    )
}

#[tauri::command]
pub async fn start_model_setup(
    runtime: State<'_, Arc<Runtime>>,
    cookbook: State<'_, Arc<Cookbook>>,
    model: String,
    context_size: usize,
    download_only: Option<bool>,
    on_event: Channel<Value>,
) -> Result<String, String> {
    let model = model.trim();
    harness_privacy::network::connect(harness_privacy::network::Purpose::Download, "https://registry.ollama.ai", model)?;
    let model = if model
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("library/"))
    {
        &model[8..]
    } else {
        model
    };
    let model = model.to_string();
    valid_model(&model)?;
    let model = if model.contains(':') {
        model
    } else {
        format!("{model}:latest")
    };
    valid_model(&model)?;
    let download_only = download_only.unwrap_or(false);
    if !crate::storage::CONTEXT_SIZES.contains(&context_size) {
        return Err("Context phải là 4K, 8K, 16K, 32K, 64K hoặc 128K token".into());
    }
    let model_guard = runtime.foreground_write().await?;
    let id = Uuid::new_v4().to_string();
    let (cancel, receiver) = watch::channel(false);
    {
        let mut active = cookbook
            .active
            .lock()
            .map_err(|_| "Cookbook không khả dụng")?;
        if active.is_some() {
            return Err("Cookbook đang có một thao tác chuẩn bị model".into());
        }
        *active = Some(Operation {
            id: id.clone(),
            cancel,
        });
    }
    let operation_guard = OperationGuard {
        cookbook: Arc::clone(cookbook.inner()),
        id: id.clone(),
    };
    let mut sequence = 0;
    send(
        &on_event,
        &id,
        &model,
        &mut sequence,
        json!({"type":"started","contextSize":context_size,"downloadOnly":download_only,"status":"Đang kiểm tra model trên máy"}),
    )?;
    let runtime = Arc::clone(runtime.inner());
    let returned = id.clone();
    tauri::async_runtime::spawn(async move {
        setup_operation(
            runtime,
            id,
            model,
            context_size,
            download_only,
            on_event,
            sequence,
            receiver,
            operation_guard,
            model_guard,
        )
        .await;
    });
    Ok(returned)
}
#[tauri::command]
pub fn cancel_model_setup(
    cookbook: State<'_, Arc<Cookbook>>,
    operation_id: String,
) -> Result<bool, String> {
    let active = cookbook
        .active
        .lock()
        .map_err(|_| "Cookbook không khả dụng")?;
    Ok(active
        .as_ref()
        .filter(|op| op.id == operation_id)
        .is_some_and(|op| op.cancel.send(true).is_ok()))
}
async fn setup_operation(
    runtime: Arc<Runtime>,
    id: String,
    model: String,
    context_size: usize,
    download_only: bool,
    channel: Channel<Value>,
    mut sequence: u64,
    mut cancelled: watch::Receiver<bool>,
    operation_guard: OperationGuard,
    model_guard: OwnedRwLockWriteGuard<()>,
) {
    let result = if *cancelled.borrow() {
        Err(CANCELLED.into())
    } else {
        tokio::select! {biased;
            _=cancelled.changed()=>Err(CANCELLED.into()),
            result=tokio::time::timeout(Duration::from_secs(7200),prepare_model(&runtime,&id,&model,context_size,download_only,&channel,&mut sequence))=>result.unwrap_or_else(|_|Err("Chuẩn bị model vượt quá 2 giờ; đã ngắt chờ tại Lim. Ollama có thể vẫn xử lý; kiểm tra lại trạng thái.".into())),
        }
    };
    let event = match result {
        Ok(()) if download_only => {
            json!({"type":"downloaded","status":"Model đã được xác nhận trong danh sách đã cài; chưa nạp và chưa đổi cấu hình hội thoại"})
        }
        Ok(()) => {
            json!({"type":"ready","contextSize":context_size,"status":"Model đã có trên máy, đã nạp và cấu hình hội thoại đã lưu"})
        }
        Err(e) if e == CANCELLED => {
            json!({"type":"cancelled","status":"Đã ngắt thao tác tại Lim. Ollama có thể vẫn tải hoặc nạp; dữ liệu tải dở được giữ để tiếp tục."})
        }
        Err(e) => {
            json!({"type":"failed","error":e,"status":"Chưa xác nhận model sẵn sàng. Dữ liệu tải dở được giữ lại."})
        }
    };
    drop(model_guard);
    drop(operation_guard);
    let _ = send(&channel, &id, &model, &mut sequence, event);
}
async fn prepare_model(
    runtime: &Runtime,
    id: &str,
    model: &str,
    context_size: usize,
    download_only: bool,
    channel: &Channel<Value>,
    sequence: &mut u64,
) -> Result<(), String> {
    let installed = get_models(&runtime.client, "/api/tags").await?;
    if !installed.iter().any(|m| same_model(m, model)) {
        pull(&runtime.client, id, model, channel, sequence).await?;
    }
    let installed = get_models(&runtime.client, "/api/tags").await?;
    if !installed.iter().any(|m| same_model(m, model)) {
        return Err("Ollama chưa xác nhận model trong danh sách đã cài".into());
    }
    if download_only {
        return Ok(());
    }
    send(
        channel,
        id,
        model,
        sequence,
        json!({"type":"loading","status":"Đang nạp model vào bộ nhớ","contextSize":context_size}),
    )?;
    let response=runtime.client.post(format!("{OLLAMA}/api/chat")).timeout(Duration::from_secs(180)).json(&json!({"model":model,"messages":[],"stream":false,"keep_alive":"5m","options":{"num_ctx":context_size}})).send().await.map_err(|_|"Không nạp được model trong 3 phút. Ollama có thể vẫn nạp; làm mới để kiểm tra.".to_string())?;
    let value: Value = checked(response)
        .await?
        .json()
        .await
        .map_err(|_| "Phản hồi nạp model không hợp lệ")?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(format!(
            "Ollama: {}",
            error.chars().take(300).collect::<String>()
        ));
    }
    if value["done"].as_bool() != Some(true) {
        return Err("Ollama chưa báo hoàn tất nạp model".into());
    }
    let running = get_models(&runtime.client, "/api/ps").await?;
    let loaded = running
        .iter()
        .find(|m| same_model(m, model))
        .ok_or("Model chưa xuất hiện trong danh sách đang chạy của Ollama")?;
    if loaded["context_length"]
        .as_u64()
        .is_some_and(|actual| actual != context_size as u64)
    {
        return Err("Ollama đang nạp model với context khác yêu cầu. Làm mới và thử lại.".into());
    }
    runtime
        .store
        .set_model_config(loaded["name"].as_str().unwrap_or(model), context_size)
}
async fn pull(
    client: &reqwest::Client,
    id: &str,
    model: &str,
    channel: &Channel<Value>,
    sequence: &mut u64,
) -> Result<(), String> {
    harness_core::cookbook::pull(client, OLLAMA, model, |event| send(channel, id, model, sequence, event)).await
}

#[tauri::command]
pub async fn unload_model(
    runtime: State<'_, Arc<Runtime>>,
    cookbook: State<'_, Arc<Cookbook>>,
    model: String,
) -> Result<Value, String> {
    valid_model(&model)?;
    let _model_guard = runtime.foreground_write().await?;
    if cookbook
        .active
        .lock()
        .map_err(|_| "Cookbook không khả dụng")?
        .is_some()
    {
        return Err("Cookbook đang chuẩn bị model".into());
    }
    let running = get_models(&runtime.client, "/api/ps").await?;
    if !running
        .iter()
        .any(|m| m["name"].as_str() == Some(model.as_str()))
    {
        return Ok(
            json!({"unloaded":true,"model":model,"status":"Model không ở trong bộ nhớ; tệp đã cài vẫn được giữ"}),
        );
    }
    let response = runtime
        .client
        .post(format!("{OLLAMA}/api/chat"))
        .timeout(Duration::from_secs(60))
        .json(&json!({"model":model,"messages":[],"stream":false,"keep_alive":0}))
        .send()
        .await
        .map_err(|_| "Không giải phóng được model. Làm mới để kiểm tra trạng thái thực tế.")?;
    let value: Value = checked(response)
        .await?
        .json()
        .await
        .map_err(|_| "Ollama trả phản hồi giải phóng không hợp lệ")?;
    if value["done"].as_bool() != Some(true) {
        return Err("Ollama chưa xác nhận giải phóng model".into());
    }
    let running = get_models(&runtime.client, "/api/ps").await?;
    if running
        .iter()
        .any(|m| m["name"].as_str() == Some(model.as_str()))
    {
        return Err(
            "Model vẫn còn trong bộ nhớ Ollama. Có thể ứng dụng khác đang dùng model.".into(),
        );
    }
    Ok(
        json!({"unloaded":true,"model":model,"status":"Đã giải phóng model khỏi bộ nhớ; tệp đã cài vẫn được giữ"}),
    )
}

#[tauri::command]
pub async fn delete_model(runtime: State<'_, Arc<Runtime>>, model: String) -> Result<(), String> {
    valid_model(&model)?;
    let _model_guard = runtime.foreground_write().await?;
    delete_model_at(&runtime.client, OLLAMA, &model).await?;
    if runtime.store.setting("model")?.eq_ignore_ascii_case(&model) {
        runtime.store.set_setting("model", "")?;
    }
    Ok(())
}

async fn delete_model_at(client: &reqwest::Client, base: &str, model: &str) -> Result<(), String> {
    harness_core::cookbook::delete(client, base, model).await
}

fn unknown_hardware(note: &str) -> Value {
    harness_core::cookbook::unknown_hardware(note)
}
fn hardware_snapshot() -> Value {
    harness_core::cookbook::hardware_snapshot()
}

#[cfg(test)]
mod deletion_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::{thread, time::Instant};

    async fn scenario(replies: Vec<(&str, &str, &str)>) -> Result<(), String> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let replies: Vec<_> = replies
            .into_iter()
            .map(|(path, status, body)| (path.to_owned(), status.to_owned(), body.to_owned()))
            .collect();
        let server = thread::spawn(move || {
            for (path, status, body) in replies {
                let deadline = Instant::now() + Duration::from_secs(10);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < deadline, "missing request {path}");
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(error) => panic!("{error}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = Vec::new();
                loop {
                    let mut bytes = [0; 1024];
                    let n = socket.read(&mut bytes).unwrap();
                    assert!(n > 0);
                    request.extend_from_slice(&bytes[..n]);
                    if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&request[..end]);
                        let length = headers
                            .lines()
                            .find_map(|line| {
                                line.to_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|value| value.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if request.len() < end + 4 + length {
                            continue;
                        }
                        assert!(headers.starts_with(&path), "{headers}");
                        if path.starts_with("DELETE") {
                            let value: Value = serde_json::from_slice(&request[end + 4..]).unwrap();
                            assert_eq!(value, json!({"model":"test:1b"}));
                        }
                        break;
                    }
                }
                write!(socket, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let result = delete_model_at(&reqwest::Client::new(), &base, "test:1b").await;
        server.join().unwrap();
        result
    }

    const TAGS: &str = r#"{"models":[{"name":"test:1b"}]}"#;
    const EMPTY: &str = r#"{"models":[]}"#;

    #[tokio::test]
    async fn deletes_exact_tag_and_verifies_absence() {
        assert!(scenario(vec![
            ("GET /api/tags", "200 OK", TAGS),
            ("GET /api/ps", "200 OK", EMPTY),
            ("DELETE /api/delete", "200 OK", ""),
            ("GET /api/tags", "200 OK", EMPTY)
        ])
        .await
        .is_ok());
    }

    #[tokio::test]
    async fn refuses_loaded_or_missing_model_without_deleting() {
        assert!(scenario(vec![
            ("GET /api/tags", "200 OK", TAGS),
            ("GET /api/ps", "200 OK", TAGS)
        ])
        .await
        .unwrap_err()
        .contains("Unload"));
        assert!(scenario(vec![("GET /api/tags", "200 OK", EMPTY)])
            .await
            .is_err());
    }

    #[tokio::test]
    async fn does_not_report_success_on_server_failure_or_remaining_tag() {
        assert!(scenario(vec![
            ("GET /api/tags", "200 OK", TAGS),
            ("GET /api/ps", "200 OK", EMPTY),
            ("DELETE /api/delete", "500 Internal Server Error", "{}")
        ])
        .await
        .is_err());
        assert!(scenario(vec![
            ("GET /api/tags", "200 OK", TAGS),
            ("GET /api/ps", "200 OK", EMPTY),
            ("DELETE /api/delete", "200 OK", ""),
            ("GET /api/tags", "200 OK", TAGS)
        ])
        .await
        .is_err());
    }
}
