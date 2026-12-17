//! `open-harness cookbook`: built-in model setup, sharing `harness_core::cookbook` with the
//! desktop Cookbook window (hardware, catalog fit, Ollama pull/load/unload/delete).

use crate::{safe_terminal, store::Store};
use harness_core::{
    cookbook::{self as core, FitStatus},
    ollama::{Ollama, BASE},
};
use serde_json::Value;
use std::{
    io::{self, BufRead, IsTerminal, Write},
    path::Path,
};

/// The CLI chats with `num_ctx` 8192 (see engine.rs), so models are loaded and judged at it.
pub const CONTEXT: usize = 8192;

pub const HELP: &str = "  open-harness cookbook                            Xem máy, Ollama và model đã tải
  open-harness cookbook list [--all]               Gợi ý model vừa máy từ danh mục
  open-harness cookbook pull <MODEL>               Tải model qua Ollama
  open-harness cookbook load <MODEL>               Tải nếu thiếu, nạp và dùng cho workspace
  open-harness cookbook unload <MODEL>             Giải phóng bộ nhớ, giữ tệp đã tải
  open-harness cookbook remove <MODEL> [--yes]     Xoá model đã tải khỏi Ollama
";

const GB: f64 = 1e9;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

fn decimal(value: f64) -> String {
    format!("{value:.1}").replace('.', ",")
}
fn bytes(value: &Value, unit: f64, label: &str) -> String {
    value.as_f64().map_or("chưa rõ".into(), |n| format!("{} {label}", decimal(n / unit)))
}

pub async fn command(args: &[&str], root: &Path, ollama: &Ollama) -> Result<u8, String> {
    let client = ollama.client();
    match args {
        [] | ["status"] => status(client, root).await,
        ["list"] => list(client, false).await,
        ["list", "--all"] => list(client, true).await,
        ["pull", model] => {
            core::valid_model(model)?;
            pull(client, model).await?;
            println!("Đã tải {}. Dùng: open-harness cookbook load {}", safe_terminal(model), safe_terminal(model));
            Ok(0)
        }
        ["load", model] => {
            core::valid_model(model)?;
            let installed = core::models(client, BASE, "/api/tags").await?;
            if !installed.iter().any(|m| core::same_model(m, model)) {
                pull(client, model).await?;
            }
            println!("Đang nạp {} (context {CONTEXT})…", safe_terminal(model));
            let name = core::load(client, BASE, model, CONTEXT).await?;
            Store::open(root)?.set_model(&name)?;
            println!("Đã nạp {} và chọn làm model của workspace này.", safe_terminal(&name));
            Ok(0)
        }
        ["unload", model] => {
            core::valid_model(model)?;
            if core::unload(client, BASE, model).await? {
                println!("Đã giải phóng {} khỏi bộ nhớ; tệp đã tải vẫn được giữ.", safe_terminal(model));
            } else {
                println!("{} không ở trong bộ nhớ.", safe_terminal(model));
            }
            Ok(0)
        }
        ["remove", model] | ["remove", model, "--yes"] | ["remove", "--yes", model] => {
            core::valid_model(model)?;
            if !args.contains(&"--yes") && !confirm(&format!("Xoá {} khỏi Ollama? Thao tác không hoàn tác được. [y/N] ", safe_terminal(model)))? {
                println!("Đã huỷ.");
                return Ok(1);
            }
            core::delete(client, BASE, model).await?;
            let store = Store::open(root)?;
            if store.model()?.is_some_and(|current| current.eq_ignore_ascii_case(model)) {
                store.set_model("")?;
            }
            println!("Đã xoá {}.", safe_terminal(model));
            Ok(0)
        }
        _ => Err(format!("Lệnh cookbook không hợp lệ.\n{HELP}")),
    }
}

fn confirm(question: &str) -> Result<bool, String> {
    if !io::stdin().is_terminal() {
        return Err("Thêm --yes để xoá khi không chạy trong terminal.".into());
    }
    print!("{question}");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut answer = String::new();
    io::stdin().lock().read_line(&mut answer).map_err(|e| e.to_string())?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes" | "có"))
}

async fn hardware() -> Value {
    tokio::task::spawn_blocking(core::hardware_snapshot)
        .await
        .unwrap_or_else(|_| core::unknown_hardware("Không đọc được thông tin phần cứng"))
}

async fn status(client: &reqwest::Client, root: &Path) -> Result<u8, String> {
    let (hardware, version, installed, running) = tokio::join!(
        hardware(),
        core::version(client, BASE),
        core::models(client, BASE, "/api/tags"),
        core::models(client, BASE, "/api/ps"),
    );
    let text = |key: &str| hardware[key].as_str().map(|v| safe_terminal(v.trim())).unwrap_or_else(|| "chưa rõ".into());
    println!("Máy");
    println!("  CPU   {}", text("cpu"));
    println!("  RAM   {} trống / {}", bytes(&hardware["ramAvailableBytes"], GIB, "GiB"), bytes(&hardware["ramTotalBytes"], GIB, "GiB"));
    println!("  GPU   {} · VRAM {} trống / {}", text("gpuName"), bytes(&hardware["gpuFreeBytes"], GIB, "GiB"), bytes(&hardware["gpuTotalBytes"], GIB, "GiB"));
    println!("  Đĩa   {} trống tại {}", bytes(&hardware["diskAvailableBytes"], GB, "GB"), text("modelDirectory"));
    for note in hardware["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        println!("  · {}", safe_terminal(note));
    }
    println!();
    match version {
        Ok(version) => println!("Ollama {} tại {BASE}", safe_terminal(&version)),
        Err(error) => {
            println!("Ollama: {}", safe_terminal(&error));
            return Ok(1);
        }
    }
    let current = Store::open(root).ok().and_then(|store| store.model().ok().flatten()).unwrap_or_default();
    let running = running.unwrap_or_default();
    let installed = installed?;
    if installed.is_empty() {
        println!("Chưa có model nào. Xem gợi ý: open-harness cookbook list");
        return Ok(0);
    }
    println!("Model đã tải ({}):", installed.len());
    for model in &installed {
        let name = model["name"].as_str().unwrap_or_default();
        let loaded = running.iter().find(|m| core::same_model(m, name)).map(|m| {
            format!("  · đang nạp, VRAM {}, context {}", bytes(&m["size_vram"], GIB, "GiB"), m["context_length"].as_u64().map_or("?".into(), |n| n.to_string()))
        });
        println!(
            "  {} {:<44} {:>9}{}",
            if name.eq_ignore_ascii_case(&current) { "*" } else { " " },
            safe_terminal(name),
            bytes(&model["size"], GB, "GB"),
            loaded.unwrap_or_default()
        );
    }
    if !current.is_empty() {
        println!("  * model của workspace này");
    }
    Ok(0)
}

fn label(status: FitStatus) -> &'static str {
    match status {
        FitStatus::Recommended => "nên dùng",
        FitStatus::Caution => "cân nhắc",
        FitStatus::Limited => "không vừa",
        FitStatus::Unknown => "chưa rõ",
    }
}

async fn list(client: &reqwest::Client, all: bool) -> Result<u8, String> {
    let (catalog, updated) = core::bundled_catalog()?;
    let (hardware, installed, running) = tokio::join!(hardware(), core::models(client, BASE, "/api/tags"), core::models(client, BASE, "/api/ps"));
    let installed = installed.unwrap_or_default();
    let (hardware, reclaimable) = core::with_reclaimable(&hardware, &running.unwrap_or_default());
    let mut rows: Vec<_> = catalog.iter().map(|model| (core::fit(model, &hardware, CONTEXT), model)).collect();
    let rank = |status: FitStatus| match status {
        FitStatus::Recommended => 0,
        FitStatus::Caution => 1,
        FitStatus::Unknown => 2,
        FitStatus::Limited => 3,
    };
    let has = |model: &core::CatalogModel, capability: &str| model.capabilities.iter().any(|c| c.eq_ignore_ascii_case(capability));
    // Embedding models cannot chat; Build mode needs tool calling, so those come first.
    rows.retain(|(_, model)| all || chat_model(model));
    rows.sort_by(|(a, am), (b, bm)| {
        rank(a.status)
            .cmp(&rank(b.status))
            .then(has(bm, "tools").cmp(&has(am, "tools")))
            .then(bm.parameter_count.unwrap_or(0.0).total_cmp(&am.parameter_count.unwrap_or(0.0)))
            .then(am.id.cmp(&bm.id))
    });
    let hidden = rows.iter().filter(|(fit, _)| fit.status == FitStatus::Limited).count();
    println!("Danh mục {} model (cập nhật {}), đánh giá ở context {CONTEXT}:", catalog.len(), safe_terminal(&updated));
    println!("  {:<10} {:<36} {:>8} {:>9} {:>5}  {}", "Mức", "Model", "Tải", "Cần ~", "Điểm", "Khả năng");
    for (fit, model) in rows.iter().filter(|(fit, _)| all || fit.status != FitStatus::Limited) {
        let have = installed.iter().any(|m| core::same_model(m, &model.id));
        println!(
            "  {:<10} {:<36} {:>8} {:>9} {:>5}  {}{}",
            label(fit.status),
            safe_terminal(&model.id),
            format!("{} GB", decimal(model.download_bytes as f64 / GB)),
            format!("{} GiB", decimal(fit.estimated_gib)),
            fit.score.map_or("—".into(), |s| s.to_string()),
            safe_terminal(&model.capabilities.join(", ")),
            if have { " · đã tải" } else { "" }
        );
    }
    if !all {
        println!("  … ẩn {hidden} model không vừa máy, model embedding và bản -text (không chat được); xem hết: open-harness cookbook list --all");
    }
    if reclaimable > 0 {
        println!("Đã tính cả {} GiB của model đang nạp, vì Ollama giải phóng chúng khi cần chỗ cho model khác.", decimal(reclaimable as f64 / GIB));
    }
    println!("Ước lượng = trọng số × 1,1 + 0,75 GiB + bộ nhớ context; chừa dự phòng RAM/VRAM. Ollama mới xác nhận được khi nạp.");
    println!("Tải và dùng: open-harness cookbook load <MODEL>");
    Ok(0)
}

async fn pull(client: &reqwest::Client, model: &str) -> Result<(), String> {
    harness_privacy::network::connect(harness_privacy::network::Purpose::Download, "https://registry.ollama.ai", model)?;
    let tty = io::stdout().is_terminal();
    let mut last = String::new();
    let result = core::pull(client, BASE, model, |event| {
        let status = event["status"].as_str().unwrap_or_default();
        let line = match (event["completed"].as_f64(), event["total"].as_f64()) {
            (Some(done), Some(total)) if total > 0.0 => {
                format!("{} {}/{} GB ({:.0}%)", safe_terminal(status), decimal(done / GB), decimal(total / GB), 100.0 * done / total)
            }
            _ => safe_terminal(status),
        };
        if tty {
            // One updating line per layer; Ollama reports progress per layer, not for the job.
            print!("\r\x1b[2K  {line}");
            let _ = io::stdout().flush();
        } else if status != last {
            println!("  {line}");
        }
        last = status.to_string();
        Ok(())
    })
    .await;
    if tty {
        println!();
    }
    result
}

/// Models the chat can use: not embedding models, not base "-text" variants.
fn chat_model(model: &core::CatalogModel) -> bool {
    !model.capabilities.iter().any(|c| c.eq_ignore_ascii_case("embedding")) && !model.id.contains("-text")
}

/// Rows for the Ctrl+P Cookbook menu: models that fit (or might), tool-capable first,
/// with size, memory estimate and whether they are already downloaded.
pub async fn menu_rows(client: &reqwest::Client) -> Result<Vec<(String, String)>, String> {
    let (catalog, _) = core::bundled_catalog()?;
    let (hardware, installed, running) = tokio::join!(hardware(), core::models(client, BASE, "/api/tags"), core::models(client, BASE, "/api/ps"));
    let installed = installed?;
    let (hardware, _) = core::with_reclaimable(&hardware, &running.unwrap_or_default());
    let has = |model: &core::CatalogModel, capability: &str| model.capabilities.iter().any(|c| c.eq_ignore_ascii_case(capability));
    let mut rows: Vec<_> = catalog
        .iter()
        .filter(|model| chat_model(model))
        .map(|model| (core::fit(model, &hardware, CONTEXT), model))
        .filter(|(fit, _)| matches!(fit.status, FitStatus::Recommended | FitStatus::Caution))
        .collect();
    rows.sort_by(|(a, am), (b, bm)| {
        (a.status != FitStatus::Recommended)
            .cmp(&(b.status != FitStatus::Recommended))
            .then(has(bm, "tools").cmp(&has(am, "tools")))
            .then(bm.parameter_count.unwrap_or(0.0).total_cmp(&am.parameter_count.unwrap_or(0.0)))
            .then(am.id.cmp(&bm.id))
    });
    Ok(rows
        .into_iter()
        .map(|(fit, model)| {
            let have = installed.iter().any(|m| core::same_model(m, &model.id));
            let label = format!(
                "{:<9} {:<32} {:>7} · cần {:>4} GiB{}{}",
                label(fit.status),
                model.id,
                format!("{} GB", decimal(model.download_bytes as f64 / GB)),
                decimal(fit.estimated_gib),
                if has(model, "tools") { " · tools" } else { "" },
                if have { " · đã tải" } else { "" }
            );
            (model.id.clone(), label)
        })
        .collect())
}

/// Download if missing, then load at the chat context. `progress` gets short status lines,
/// at most one per whole percent. Returns the name Ollama reports for the loaded model.
pub async fn prepare(client: &reqwest::Client, model: &str, progress: impl FnMut(String)) -> Result<String, String> {
    prepare_at(client, BASE, model, progress).await
}
async fn prepare_at(client: &reqwest::Client, base: &str, model: &str, mut progress: impl FnMut(String)) -> Result<String, String> {
    core::valid_model(model)?;
    let installed = core::models(client, base, "/api/tags").await?;
    if !installed.iter().any(|m| core::same_model(m, model)) {
        harness_privacy::network::connect(harness_privacy::network::Purpose::Download, "https://registry.ollama.ai", model)?;
        let mut last = String::new();
        core::pull(client, base, model, |event| {
            let status = event["status"].as_str().unwrap_or_default();
            let line = match (event["completed"].as_f64(), event["total"].as_f64()) {
                (Some(done), Some(total)) if total > 0.0 => {
                    format!("Tải {model} · {:.0}% ({}/{} GB)", 100.0 * done / total, decimal(done / GB), decimal(total / GB))
                }
                _ => format!("Tải {model} · {status}"),
            };
            if line != last {
                progress(line.clone());
                last = line;
            }
            Ok(())
        })
        .await?;
    }
    progress(format!("Nạp {model} vào bộ nhớ (context {CONTEXT})"));
    core::load(client, base, model, CONTEXT).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decimals_use_vietnamese_comma_and_unknown_stays_unknown() {
        assert_eq!(bytes(&serde_json::json!(5_200_000_000u64), GB, "GB"), "5,2 GB");
        assert_eq!(bytes(&Value::Null, GB, "GB"), "chưa rõ");
    }
    /// Fake Ollama: answers each request in order and records "METHOD path".
    fn ollama(replies: Vec<&'static str>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for body in replies {
                let (mut socket, _) = listener.accept().unwrap();
                let mut data = Vec::new();
                let mut chunk = [0; 4096];
                loop {
                    let n = socket.read(&mut chunk).unwrap();
                    data.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&data).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                        if data.len() >= end + 4 + len {
                            seen.push(text.split(' ').take(2).collect::<Vec<_>>().join(" "));
                            break;
                        }
                    }
                }
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            }
            seen
        });
        (base, handle)
    }

    /// A missing model is pulled with progress, then loaded at the chat context.
    #[tokio::test]
    async fn prepare_pulls_missing_model_then_loads_it() {
        let (base, server) = ollama(vec![
            r#"{"models":[]}"#,
            "{\"status\":\"pulling abc\",\"completed\":500000000,\"total\":1000000000}\n{\"status\":\"success\"}\n",
            r#"{"done":true}"#,
            r#"{"models":[{"name":"qwen3:4b","context_length":8192}]}"#,
        ]);
        let mut seen = Vec::new();
        let name = prepare_at(&reqwest::Client::new(), &base, "qwen3:4b", |line| seen.push(line)).await.unwrap();
        assert_eq!(name, "qwen3:4b");
        assert_eq!(seen, ["Tải qwen3:4b · 50% (0,5/1,0 GB)", "Tải qwen3:4b · success", "Nạp qwen3:4b vào bộ nhớ (context 8192)"]);
        assert_eq!(server.join().unwrap(), ["GET /api/tags", "POST /api/pull", "POST /api/chat", "GET /api/ps"]);
        assert!(prepare_at(&reqwest::Client::new(), &base, "https://x/y", |_| {}).await.is_err(), "names are checked first");
    }

    #[test]
    fn help_lines_keep_their_indent() {
        for line in HELP.lines().chain(crate::plugins::HELP.lines()) {
            assert!(line.starts_with("  open-harness "), "{line:?}");
        }
    }
}
