//! Model cookbook shared by the desktop app and the CLI: hardware reading, the bundled
//! model catalog with a machine-fit estimate, and Ollama download/load/unload/delete.
//! Moved from `src-tauri/src/cookbook.rs`; the fit estimate mirrors `src/model-catalog.ts`.

use futures_util::StreamExt;
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const HOST_RAM_RESERVE: f64 = 2.0 * GIB;

/// Accepts an Ollama tag (`qwen3:4b`, `namespace/name:tag`) or a Hugging Face GGUF repo
/// (`hf.co/user/repo:Q4_K_M`). URLs and private registries are refused.
pub fn valid_model(model: &str) -> Result<(), String> {
    let valid_segment = |segment: &str| {
        !segment.is_empty()
            && segment.len() <= 80
            && (segment.as_bytes()[0].is_ascii_alphanumeric() || segment.as_bytes()[0] == b'_')
            && segment.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    let mut parts = model.split(':');
    let name = parts.next().unwrap_or_default();
    let tag = parts.next();
    let hugging_face = name.strip_prefix("hf.co/");
    let segments: Vec<&str> = hugging_face.unwrap_or(name).split('/').collect();
    if model.len() > 200
        || parts.next().is_some()
        || segments.len() > 2
        || (hugging_face.is_some() && segments.len() != 2)
        || !segments.iter().all(|segment| valid_segment(segment))
        || (hugging_face.is_none() && segments.len() == 2 && segments[0].contains('.'))
        || tag.is_some_and(|tag| !valid_segment(tag))
    {
        return Err("Nhập tag Ollama (qwen3:4b, namespace/tên:tag) hoặc repo GGUF Hugging Face dạng hf.co/user/repo:Q4_K_M, tối đa 200 ký tự. Không nhập URL hoặc registry riêng.".into());
    }
    Ok(())
}

pub fn same_model(entry: &Value, model: &str) -> bool {
    entry["name"].as_str().is_some_and(|name| name.eq_ignore_ascii_case(model))
}

pub async fn checked(response: reqwest::Response) -> Result<reqwest::Response, String> {
    if response.status().is_success() {
        return Ok(response);
    }
    Err(format!("Ollama trả HTTP {}. Kiểm tra dịch vụ, model và dung lượng trống.", response.status()))
}

/// `/api/tags` (installed) or `/api/ps` (loaded) entries.
pub async fn models(client: &Client, base: &str, path: &str) -> Result<Vec<Value>, String> {
    let response = client
        .get(format!("{base}{path}"))
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|_| "Không kết nối được Ollama tại 127.0.0.1:11434".to_string())?;
    let value: Value = checked(response).await?.json().await.map_err(|_| "Ollama trả dữ liệu JSON không hợp lệ")?;
    value["models"].as_array().cloned().ok_or_else(|| "Ollama không trả danh sách models".into())
}

pub async fn version(client: &Client, base: &str) -> Result<String, String> {
    let response = client
        .get(format!("{base}/api/version"))
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|_| "Không đọc được phiên bản Ollama".to_string())?;
    let data: Value = checked(response).await?.json().await.map_err(|_| "Phản hồi phiên bản Ollama không hợp lệ")?;
    data["version"]
        .as_str()
        .filter(|value| !value.is_empty() && value.len() <= 100)
        .map(str::to_string)
        .ok_or_else(|| "Ollama không trả phiên bản hợp lệ".into())
}

/// Streams `/api/pull`, handing each progress frame (`status`, `digest`, `completed`, `total`)
/// to `progress`. Returns once Ollama reports `success`.
pub async fn pull(
    client: &Client,
    base: &str,
    model: &str,
    mut progress: impl FnMut(Value) -> Result<(), String>,
) -> Result<(), String> {
    let response = client
        .post(format!("{base}/api/pull"))
        .json(&json!({"model": model, "stream": true}))
        .send()
        .await
        .map_err(|_| "Không bắt đầu tải được model từ Ollama")?;
    let mut stream = checked(response).await?.bytes_stream();
    let mut pending = Vec::new();
    loop {
        let next = tokio::time::timeout(Duration::from_secs(120), stream.next())
            .await
            .map_err(|_| "Ollama không gửi tiến độ trong 2 phút; đã ngắt chờ. Kiểm tra lại trạng thái.".to_string())?;
        match next {
            Some(Ok(bytes)) => {
                pending.extend_from_slice(&bytes);
                if pending.len() > 1_000_000 {
                    return Err("Khung tiến độ Ollama quá lớn".into());
                }
                while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = pending.drain(..=end).collect();
                    if pull_frame(&line, &mut progress)? {
                        return Ok(());
                    }
                }
            }
            Some(Err(_)) => return Err("Kết nối tải model bị gián đoạn. Có thể thử lại để tiếp tục phần đã tải.".into()),
            None => {
                if !pending.is_empty() && pull_frame(&pending, &mut progress)? {
                    return Ok(());
                }
                return Err("Stream tải kết thúc trước trạng thái success".into());
            }
        }
    }
}
fn pull_frame(line: &[u8], progress: &mut impl FnMut(Value) -> Result<(), String>) -> Result<bool, String> {
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(false);
    }
    let frame: Value = serde_json::from_slice(line).map_err(|_| "Tiến độ Ollama không phải JSON hợp lệ")?;
    if let Some(error) = frame.get("error").and_then(Value::as_str) {
        return Err(format!("Ollama: {}", error.chars().take(300).collect::<String>()));
    }
    let status = frame.get("status").and_then(Value::as_str).ok_or("Tiến độ Ollama thiếu status")?;
    let mut event = json!({"type": "progress", "status": status});
    for key in ["digest", "completed", "total"] {
        if let Some(value) = frame.get(key) {
            event[key] = value.clone();
        }
    }
    progress(event)?;
    Ok(status == "success")
}

/// Loads an installed model with `context_size` and checks `/api/ps`. Returns the name Ollama
/// reports for the loaded model.
pub async fn load(client: &Client, base: &str, model: &str, context_size: usize) -> Result<String, String> {
    let response = client
        .post(format!("{base}/api/chat"))
        .timeout(Duration::from_secs(180))
        .json(&json!({"model": model, "messages": [], "stream": false, "keep_alive": "5m", "options": {"num_ctx": context_size}}))
        .send()
        .await
        .map_err(|_| "Không nạp được model trong 3 phút. Ollama có thể vẫn nạp; kiểm tra lại trạng thái.".to_string())?;
    let value: Value = checked(response).await?.json().await.map_err(|_| "Phản hồi nạp model không hợp lệ")?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(format!("Ollama: {}", error.chars().take(300).collect::<String>()));
    }
    if value["done"].as_bool() != Some(true) {
        return Err("Ollama chưa báo hoàn tất nạp model".into());
    }
    let running = models(client, base, "/api/ps").await?;
    let loaded = running
        .iter()
        .find(|m| same_model(m, model))
        .ok_or("Model chưa xuất hiện trong danh sách đang chạy của Ollama")?;
    if loaded["context_length"].as_u64().is_some_and(|actual| actual != context_size as u64) {
        return Err("Ollama đang nạp model với context khác yêu cầu. Giải phóng model rồi thử lại.".into());
    }
    Ok(loaded["name"].as_str().unwrap_or(model).to_string())
}

/// Frees a loaded model's memory; the downloaded files stay. `Ok(false)` if it was not loaded.
pub async fn unload(client: &Client, base: &str, model: &str) -> Result<bool, String> {
    let running = models(client, base, "/api/ps").await?;
    if !running.iter().any(|m| same_model(m, model)) {
        return Ok(false);
    }
    let response = client
        .post(format!("{base}/api/chat"))
        .timeout(Duration::from_secs(60))
        .json(&json!({"model": model, "messages": [], "stream": false, "keep_alive": 0}))
        .send()
        .await
        .map_err(|_| "Không giải phóng được model. Kiểm tra lại trạng thái thực tế.")?;
    let value: Value = checked(response).await?.json().await.map_err(|_| "Ollama trả phản hồi giải phóng không hợp lệ")?;
    if value["done"].as_bool() != Some(true) {
        return Err("Ollama chưa xác nhận giải phóng model".into());
    }
    if models(client, base, "/api/ps").await?.iter().any(|m| same_model(m, model)) {
        return Err("Model vẫn còn trong bộ nhớ Ollama. Có thể ứng dụng khác đang dùng model.".into());
    }
    Ok(true)
}

/// Deletes an installed, unloaded model through Ollama and checks that the tag is gone.
pub async fn delete(client: &Client, base: &str, model: &str) -> Result<(), String> {
    let installed = models(client, base, "/api/tags").await?;
    if !installed.iter().any(|entry| entry["name"].as_str() == Some(model)) {
        return Err("Model không còn trong danh sách đã tải. Hãy kiểm tra lại danh sách.".into());
    }
    if models(client, base, "/api/ps").await?.iter().any(|entry| same_model(entry, model)) {
        return Err("Model đang được nạp. Giải phóng model (Unload) trước khi xoá.".into());
    }
    let response = client
        .delete(format!("{base}/api/delete"))
        .timeout(Duration::from_secs(60))
        .json(&json!({"model": model}))
        .send()
        .await
        .map_err(|_| "Không xác nhận được việc xoá model. Hãy kiểm tra lại danh sách.")?;
    checked(response).await?;
    if models(client, base, "/api/tags").await?.iter().any(|entry| same_model(entry, model)) {
        return Err("Ollama vẫn liệt kê model sau yêu cầu xoá. Hãy kiểm tra lại danh sách.".into());
    }
    Ok(())
}

// ---------- Hardware ----------

pub fn unknown_hardware(note: &str) -> Value {
    json!({"cpu":null,"ramTotalBytes":null,"ramAvailableBytes":null,"gpuName":null,"gpuTotalBytes":null,"gpuFreeBytes":null,"diskAvailableBytes":null,"modelDirectory":null,"modelDirectorySource":null,"notes":[note]})
}
fn command_output(program: &str, args: &[&str], timeout: Duration) -> Result<Vec<u8>, String> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command.spawn().map_err(|_| format!("Không chạy được {program}"))?;
    let started = Instant::now();
    loop {
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            let output = child.wait_with_output().map_err(|e| e.to_string())?;
            if !output.status.success() {
                return Err(format!("{program} không trả dữ liệu phần cứng"));
            }
            if output.stdout.len() > 64_000 {
                return Err("Phản hồi phần cứng quá lớn".into());
            }
            return Ok(output.stdout);
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{program} vượt thời gian đọc phần cứng"));
        }
        thread::sleep(Duration::from_millis(50));
    }
}
/// CPU, RAM, NVIDIA VRAM and free disk at the Ollama model folder. Blocking (runs
/// PowerShell and `nvidia-smi` with time limits); unknown values stay null, never 0.
pub fn hardware_snapshot() -> Value {
    #[cfg(not(windows))]
    {
        return unknown_hardware("Tự đọc phần cứng hiện hỗ trợ Windows; các giá trị khác chưa xác định");
    }
    #[cfg(windows)]
    {
        // Fixed read-only script. No user input or model names are inserted into shell code.
        let script = r#"$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false); $os=Get-CimInstance Win32_OperatingSystem; $cpu=(Get-CimInstance Win32_Processor | Select-Object -ExpandProperty Name) -join ', '; $modelDir=$env:OLLAMA_MODELS; $source='configured'; if([string]::IsNullOrWhiteSpace($modelDir)){$modelDir=Join-Path $env:USERPROFILE '.ollama\models';$source='default-estimate'}; $disk=$null; try{$full=[System.IO.Path]::GetFullPath($modelDir);$drive=[System.IO.DriveInfo]::new([System.IO.Path]::GetPathRoot($full));$disk=$drive.AvailableFreeSpace}catch{}; $gpu=$null;try{$gpu=(Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name) -join ', '}catch{}; [ordered]@{cpu=$cpu;ramTotalBytes=[uint64]$os.TotalVisibleMemorySize*1024;ramAvailableBytes=[uint64]$os.FreePhysicalMemory*1024;gpuName=$gpu;diskAvailableBytes=$disk;modelDirectory=$modelDir;modelDirectorySource=$source}|ConvertTo-Json -Compress"#;
        let output = command_output(
            "powershell.exe",
            &["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script],
            Duration::from_secs(10),
        );
        let mut hardware = match output {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(value) if value.is_object() => value,
                _ => unknown_hardware("Windows không trả JSON phần cứng hợp lệ"),
            },
            Err(error) => unknown_hardware(&error),
        };
        hardware["gpuTotalBytes"] = Value::Null;
        hardware["gpuFreeBytes"] = Value::Null;
        let mut notes: Vec<String> = hardware["notes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect();
        if hardware["modelDirectorySource"] == "default-estimate" {
            notes.push("Đường dẫn model và dung lượng đĩa theo mặc định của người dùng hiện tại; Ollama chạy bằng tài khoản/cấu hình khác có thể dùng thư mục khác.".into());
        }
        let gpu = command_output(
            "nvidia-smi",
            &["--query-gpu=name,memory.total,memory.free", "--format=csv,noheader,nounits"],
            Duration::from_secs(5),
        );
        if let Ok(bytes) = gpu {
            if let Some(line) = String::from_utf8_lossy(&bytes).lines().next() {
                let parts: Vec<&str> = line.split(',').map(str::trim).collect();
                if parts.len() == 3 {
                    let mib = |value: &str| value.parse::<u64>().ok().and_then(|n| n.checked_mul(1024 * 1024)).map_or(Value::Null, |n| json!(n));
                    hardware["gpuName"] = json!(parts[0]);
                    hardware["gpuTotalBytes"] = mib(parts[1]);
                    hardware["gpuFreeBytes"] = mib(parts[2]);
                }
            }
        }
        if hardware["gpuTotalBytes"].is_null() || hardware["gpuFreeBytes"].is_null() {
            notes.push("Chưa đọc được tổng VRAM/VRAM trống từ NVIDIA; không dùng AdapterRAM của Windows để suy đoán VRAM.".into());
        }
        hardware["notes"] = json!(notes);
        hardware
    }
}

// ---------- Catalog and fit ----------

/// Free memory if the models Ollama has loaded were unloaded: their VRAM goes back to the
/// GPU pool and the rest of their size to RAM. Ollama frees them itself when another model
/// needs the room, so the fit of a new model should not be judged as if they stay.
pub fn with_reclaimable(hardware: &Value, running: &[Value]) -> (Value, u64) {
    let mut hardware = hardware.clone();
    let (mut vram, mut ram) = (0u64, 0u64);
    for model in running {
        let size = model["size"].as_u64().unwrap_or(0);
        let on_gpu = model["size_vram"].as_u64().unwrap_or(0).min(size);
        vram += on_gpu;
        ram += size - on_gpu;
    }
    for (key, extra) in [("gpuFreeBytes", vram), ("ramAvailableBytes", ram)] {
        if let Some(free) = hardware[key].as_u64() {
            hardware[key] = json!(free + extra);
        }
    }
    (hardware, vram + ram)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    pub download_bytes: u64,
    #[serde(default)]
    pub weight_bytes: Option<u64>,
    #[serde(default)]
    pub quantization: String,
    #[serde(default)]
    pub parameter_size: Option<String>,
    #[serde(default)]
    pub parameter_count: Option<f64>,
    #[serde(default)]
    pub max_context: Option<u64>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub metadata_status: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    models: Vec<CatalogModel>,
    updated_at: String,
}
/// The catalog snapshot shipped with the app (same file the desktop UI bundles).
pub fn bundled_catalog() -> Result<(Vec<CatalogModel>, String), String> {
    let snapshot: Snapshot = serde_json::from_str(include_str!("../../../src/data/model-catalog.json"))
        .map_err(|_| "Danh mục model đi kèm không hợp lệ")?;
    Ok((snapshot.models, snapshot.updated_at))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitStatus {
    Recommended,
    Caution,
    Limited,
    Unknown,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub status: FitStatus,
    /// "gpu", "ram" or "unknown".
    pub mode: &'static str,
    pub estimated_gib: f64,
    /// 50 at the memory limit, 100 with at least 2x headroom; None when memory is unknown.
    pub score: Option<u8>,
    pub context_tokens: usize,
    pub reason: String,
}

/// Weights x 1.10 + 0.75 GiB runtime + a KV-cache guess from parameter count and context.
pub fn estimate_memory_bytes(model: &CatalogModel, context: usize) -> f64 {
    let parameters_b = model.parameter_count.map(|count| count / 1e9);
    let embedding = model.capabilities.iter().any(|c| c.eq_ignore_ascii_case("embedding"));
    let per_4k = parameters_b.map_or(2.0, |b| (b * 0.15).clamp(0.25, 8.0));
    let cache = if embedding { 0.25 * (context as f64 / 4096.0).max(1.0) } else { per_4k * context as f64 / 4096.0 };
    model.weight_bytes.unwrap_or(model.download_bytes) as f64 * 1.1 + GIB * (0.75 + cache)
}

fn known(value: &Value) -> Option<f64> {
    value.as_f64().filter(|v| v.is_finite() && *v >= 0.0)
}

/// Same rules as `getModelFit` in `src/model-catalog.ts` (auto mode): VRAM and RAM are judged
/// separately with reserves, never added together.
pub fn fit(model: &CatalogModel, hardware: &Value, context: usize) -> Fit {
    let context = context.max(1);
    let estimated = estimate_memory_bytes(model, context);
    let gpu_free = known(&hardware["gpuFreeBytes"]);
    let ram_free = known(&hardware["ramAvailableBytes"]);
    let gpu_budget = gpu_free.map(|free| (free - GIB.max(free * 0.2)).max(0.0));
    let ram_budget = ram_free.map(|free| (free - HOST_RAM_RESERVE.max(free * 0.2)).max(0.0));
    let gpu_fits = gpu_budget.is_some_and(|budget| estimated <= budget);
    let ram_fits = ram_budget.is_some_and(|budget| estimated <= budget);
    let suggested = if gpu_fits { gpu_budget } else if ram_fits { ram_budget } else { None };
    let context_tokens = match suggested {
        Some(budget) if model.max_context.is_none_or(|max| max >= 8192) && estimate_memory_bytes(model, 8192) <= budget => 8192,
        _ => 4096,
    };
    let budget = if gpu_fits {
        gpu_budget
    } else if ram_fits {
        ram_budget
    } else {
        Some(gpu_budget.unwrap_or(0.0).max(ram_budget.unwrap_or(0.0))).filter(|b| *b > 0.0)
    };
    let score = budget.map(|budget| (50.0 * budget / estimated).clamp(0.0, 100.0).round() as u8);
    let estimated_gib = (estimated / GIB * 10.0).ceil() / 10.0;
    let base = |status, mode, score, reason: String| Fit { status, mode, estimated_gib, score, context_tokens, reason };
    if model.max_context.is_some_and(|max| context as u64 > max) {
        return base(FitStatus::Limited, "unknown", Some(0), format!("Context {context} vượt mức {} được công bố cho tag này.", model.max_context.unwrap_or_default()));
    }
    let partial = model.metadata_status.as_deref() == Some("partial");
    if gpu_fits {
        let mut caveats = Vec::new();
        match ram_free {
            None => caveats.push("chưa đo được RAM hệ thống"),
            Some(free) if free <= HOST_RAM_RESERVE => caveats.push("RAM hệ thống trống từ 2 GiB trở xuống, có thể thiếu khi nạp"),
            _ => {}
        }
        if partial {
            caveats.push("metadata model còn thiếu");
        }
        let status = if caveats.is_empty() { FitStatus::Recommended } else { FitStatus::Caution };
        let note = if caveats.is_empty() { String::new() } else { format!(" Cân nhắc vì {}.", caveats.join(" và ")) };
        return base(status, "gpu", score, format!("Ước lượng vừa VRAM ở context {context} sau khi chừa dự phòng.{note} Khả năng nạp thực tế do Ollama xác nhận."));
    }
    if ram_fits {
        let vram = if gpu_budget.is_none() { "chưa biết VRAM trống" } else { "VRAM trống chưa đủ cho toàn bộ model" };
        return base(FitStatus::Caution, "ram", score, format!("Có thể dùng RAM ở context {context} theo ước lượng; {vram}. Chưa xác nhận CPU/offload, tốc độ hoặc hỗ trợ GPU."));
    }
    if gpu_budget.is_none() || ram_budget.is_none() {
        return base(FitStatus::Unknown, "unknown", None, "Thiếu số đo RAM hoặc VRAM trống để kết luận.".into());
    }
    base(FitStatus::Limited, "unknown", score, format!("RAM và VRAM trống thấp hơn ước lượng ở context {context} sau khi chừa dự phòng. Thử context 4096 hoặc model nhỏ hơn."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_ollama_and_hugging_face_names() {
        for ok in ["qwen3:4b", "library/qwen3", "user/model:tag", "hf.co/unsloth/Qwen3-4B-GGUF:Q4_K_M", "bge-m3"] {
            assert!(valid_model(ok).is_ok(), "{ok}");
        }
        for bad in ["", "https://x/y", "a:b:c", "hf.co/onlyone", "registry.io/a/b", "a b", "../x"] {
            assert!(valid_model(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn catalog_loads_and_fit_follows_free_memory() {
        let (models, updated) = bundled_catalog().unwrap();
        assert!(models.len() >= 12 && !updated.is_empty());
        let small = models.iter().find(|m| m.id == "qwen3:0.6b").unwrap();
        let gib = |n: f64| json!((n * GIB) as u64);
        let roomy = json!({"gpuFreeBytes": gib(12.0), "ramAvailableBytes": gib(16.0)});
        let fit_gpu = fit(small, &roomy, 4096);
        assert_eq!((fit_gpu.status, fit_gpu.mode, fit_gpu.context_tokens), (FitStatus::Recommended, "gpu", 8192));
        assert_eq!(fit_gpu.score, Some(100));
        let ram_only = json!({"gpuFreeBytes": gib(0.5), "ramAvailableBytes": gib(16.0)});
        assert_eq!(fit(small, &ram_only, 4096).mode, "ram");
        let unknown = json!({"gpuFreeBytes": null, "ramAvailableBytes": null});
        assert_eq!(fit(small, &unknown, 4096).status, FitStatus::Unknown);
        let tiny = json!({"gpuFreeBytes": gib(0.5), "ramAvailableBytes": gib(1.0)});
        assert_eq!(fit(small, &tiny, 4096).status, FitStatus::Limited);
        // 0.75 GiB runtime + 0.25 GiB KV floor on top of ~0.5 GB weights.
        assert!((1.4..=1.6).contains(&fit_gpu.estimated_gib), "{}", fit_gpu.estimated_gib);
        // A loaded 6 GiB model's memory counts as available; unknown pools stay unknown.
        let busy = json!({"gpuFreeBytes": gib(3.0), "ramAvailableBytes": null});
        let (freed, total) = with_reclaimable(&busy, &[json!({"size": (7.0 * GIB) as u64, "size_vram": (6.0 * GIB) as u64})]);
        assert_eq!((freed["gpuFreeBytes"].clone(), freed["ramAvailableBytes"].clone(), total), (gib(9.0), Value::Null, (7.0 * GIB) as u64));
    }
}
