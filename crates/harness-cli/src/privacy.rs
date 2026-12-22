//! `open-harness privacy`: the filter in front of online models (`crates/harness-privacy`),
//! shared with the desktop app (same NER install and settings).
use crate::store::Store;
use crate::tui::{Row, Tone};
use harness_privacy::{
    ner::{default_root, Config, Engine, Entities, Ner},
    Report, Shield,
};
use std::{
    io::{self, IsTerminal, Write},
    path::Path,
    sync::Arc,
};

pub const ONLINE_NOTICE: &str =
    "Model này chạy online. Mọi nội dung gửi đi được che dữ liệu nhạy cảm trước, câu trả lời được đổi lại trên máy. Xem: open-harness privacy status";

pub const HELP: &str = "\
Bộ lọc cho model online (Ollama -cloud, ChatGPT…)
  open-harness privacy status                Trạng thái bộ lọc và model NER
  open-harness privacy test \"văn bản\"        Xem bản đã che, không gửi gì
  open-harness privacy log [N]               Các lượt gửi gần đây (chỉ loại và số lượng)
  open-harness privacy engine onnx|python     Chọn engine NER (mặc định onnx)
  open-harness privacy install --from DIR     Cài model ONNX từ thư mục (model.int8.onnx,
                                              tokenizer.json, config.json, onnxruntime.dll)
  open-harness privacy install [--yes]        Engine python: cài Python venv, PyTorch và model
  open-harness privacy enable | disable      Bật/tắt NER (regex luôn bật)
  open-harness privacy model REPO [REV]      Engine python: đổi model Hugging Face (cần cài lại)
  open-harness privacy threshold 0..1        Bỏ thực thể có độ tin cậy thấp hơn
  open-harness privacy local-only [on|off]   Chỉ chạy trên máy: không kết nối ra ngoài
                                              (dùng chung với app desktop)
  open-harness privacy outbound [N]          Các kết nối ra ngoài gần đây (app và CLI)
";

pub fn online(model: &str) -> bool {
    harness_privacy::is_online(model, harness_core::ollama::BASE)
}

/// `/privacy`: the local-only switch and the latest connections out of this machine.
pub fn panel() -> Vec<Row> {
    let on = harness_privacy::network::local_only();
    let mut rows = vec![
        vec![
            (Tone::Plain, "Chỉ chạy trên máy: ".into()),
            if on { (Tone::Green, "bật (không kết nối ra ngoài)".into()) } else { (Tone::Bold, "tắt".into()) },
        ],
        Vec::new(),
    ];
    let recent = harness_privacy::network::recent(12);
    if recent.is_empty() {
        rows.push(vec![(Tone::Muted, "Chưa có kết nối ra ngoài nào.".into())]);
    }
    for entry in recent {
        let blocked = entry.outcome == "blocked";
        let kinds = if entry.kinds.is_empty() { String::new() } else { format!(" · {}", entry.kinds.join(", ")) };
        rows.push(vec![
            (Tone::Muted, format!("{:<15}{:<9}", when(entry.at as i64), if entry.surface == "desktop" { "app" } else { entry.surface.as_str() })),
            if blocked { (Tone::Red, "đã chặn  ".into()) } else { (Tone::Green, "đã gửi   ".into()) },
            (Tone::Plain, format!("{} · {}{kinds}", entry.purpose.map_or("?", |p| p.label()), entry.target)),
        ]);
    }
    rows.push(Vec::new());
    rows.push(vec![(Tone::Muted, format!("/privacy local-only {} để {}, áp dụng cho cả app", if on { "off" } else { "on" }, if on { "tắt" } else { "bật" }))]);
    rows
}

fn ner() -> Arc<Ner> {
    Arc::new(Ner::new(default_root()))
}

/// The CLI's checkpoint: regex always, NER when the user turned it on.
pub fn shield() -> Shield {
    Shield::new(Some(ner() as Arc<dyn Entities>))
}

pub async fn command(args: &[&str], root: &Path) -> Result<u8, String> {
    let ner = ner();
    match args {
        [] | ["status"] => {
            let config = ner.config();
            println!("Regex: luôn bật (email, điện thoại, CCCD, thẻ, tài khoản, biển số, ngày sinh, khoá, số nhà, IP)");
            println!(
                "NER:   {} · {}",
                if config.enabled { "bật" } else { "tắt" },
                if ner.ready() { "đã cài" } else { "chưa cài" }
            );
            println!("Engine: {}", config.engine.name());
            if let Ok(dir) = crate::store::data_dir() {
                let file = dir.join("harness.sqlite3");
                if file.exists() {
                    println!(
                        "DB:    {} ({})",
                        if harness_store::is_encrypted(&file) { "mã hoá SQLCipher, khoá trong Windows Credential Manager" } else { "chưa mã hoá" },
                        file.display()
                    );
                }
            }
            if config.engine == Engine::Onnx {
                println!("Model: XLM-R PII (bài báo NCKH), ONNX tại {}", ner.onnx_dir().display());
            } else {
                let placeholder = if config.model == harness_privacy::ner::DEFAULT_MODEL { " (model giữ chỗ)" } else { "" };
                println!("Model: {}@{}{placeholder}", config.model, short(&config.revision));
            }
            println!("Ngưỡng tin cậy: {}", config.threshold);
            println!("Thư mục: {}", ner.root().display());
            Ok(0)
        }
        ["--help" | "-h" | "help"] => {
            print!("{HELP}");
            Ok(0)
        }
        ["test", text @ ..] if !text.is_empty() => {
            let shield = Shield::new(Some(ner as Arc<dyn Entities>));
            let mut report = Report::default();
            let masked = shield.protect_text("test", &text.join(" "), true, &mut report).await?;
            println!("{masked}");
            eprintln!("Đã che: {}{}", report.summary(), if report.ner { " · có NER" } else { " · chỉ regex" });
            Ok(0)
        }
        ["local-only"] => {
            let on = harness_privacy::network::local_only();
            println!("Chỉ chạy trên máy: {}", if on { "bật (không kết nối ra ngoài)" } else { "tắt" });
            Ok(0)
        }
        ["local-only", value @ ("on" | "off")] => {
            harness_privacy::network::set_local_only(*value == "on")?;
            println!("{}", if *value == "on" {
                "Đã bật chỉ chạy trên máy: model online, tìm web, tải model, đăng nhập và plugin không kết nối ra ngoài. Áp dụng cho cả app desktop."
            } else {
                "Đã tắt chỉ chạy trên máy."
            });
            Ok(0)
        }
        ["outbound"] | ["outbound", _] => {
            let limit = args.get(1).map(|n| n.parse::<usize>().map_err(|_| "Số dòng không hợp lệ.")).transpose()?.unwrap_or(30);
            let rows = harness_privacy::network::recent(limit.min(1000));
            if harness_privacy::network::local_only() {
                println!("Đang bật chỉ chạy trên máy.");
            }
            if rows.is_empty() {
                println!("Chưa có kết nối ra ngoài nào.");
            }
            for entry in rows {
                let purpose = entry.purpose.map_or("?", |p| p.label());
                let kinds = if entry.kinds.is_empty() { String::new() } else { format!(" · {}", entry.kinds.join(", ")) };
                let size = if entry.bytes > 0 { format!(" · {} byte", entry.bytes) } else { String::new() };
                println!(
                    "{}  {:<7} {:<8} {} · {}{size}{kinds} · {}",
                    when(entry.at as i64),
                    entry.surface,
                    if entry.outcome == "blocked" { "đã chặn" } else { "đã gửi" },
                    purpose,
                    crate::safe_terminal(&entry.target),
                    crate::safe_terminal(&entry.via),
                );
            }
            Ok(0)
        }
        ["log"] | ["log", _] => {
            let limit = args.get(1).map(|n| n.parse::<usize>().map_err(|_| "Số dòng không hợp lệ.")).transpose()?.unwrap_or(20);
            let rows = Store::open(root)?.privacy_log(limit.min(500))?;
            if rows.is_empty() {
                println!("Chưa có lượt nào gửi tới model online.");
            }
            for (at, model, counts, used_ner) in rows {
                let report = Report { counts, ner: used_ner };
                println!("{}  {model}  {}{}", when(at), report.summary(), if used_ner { " · NER" } else { "" });
            }
            Ok(0)
        }
        ["install", "--from", folder] => {
            let config = ner.config();
            if config.engine != Engine::Onnx {
                return Err("Đang dùng engine python. Chọn engine ONNX trước: open-harness privacy engine onnx".into());
            }
            let folder = Path::new(folder);
            println!("Chép model ONNX từ {} vào {} và chạy thử…", folder.display(), ner.onnx_dir().display());
            ner.install_onnx(folder).await?;
            println!("Đã cài. Bật bằng: open-harness privacy enable");
            Ok(0)
        }
        ["engine", name] => {
            let engine = match *name {
                "onnx" => Engine::Onnx,
                "python" => Engine::Python,
                _ => return Err("Engine là onnx hoặc python.".into()),
            };
            let current = ner.config();
            if current.engine != engine {
                ner.set_config(&Config { engine, enabled: false, ..current }).await?;
            }
            let state = if ner.ready() { "đã cài; bật bằng: open-harness privacy enable" } else { "chưa cài; xem: open-harness privacy help" };
            println!("Engine NER: {name} ({state}).");
            Ok(0)
        }
        ["install"] | ["install", "--yes"] => {
            let config = ner.config();
            if config.engine == Engine::Onnx {
                return Err("Engine ONNX cài từ thư mục model: open-harness privacy install --from DIR".into());
            }
            println!("Cài NER {} vào {}.", config.model, ner.root().display());
            println!("Cần Python 3.11 x64. Bộ cài tải PyTorch CPU, transformers và trọng số model (khoảng 1–2 GB).");
            if args.len() == 1 && !confirm("Tiếp tục?")? {
                return Ok(1);
            }
            harness_privacy::network::connect(harness_privacy::network::Purpose::Download, "https://huggingface.co", "ner")?;
            println!("Đang cài, có thể mất vài phút…");
            ner.install().await?;
            println!("Đã cài. Bật bằng: open-harness privacy enable");
            Ok(0)
        }
        ["enable"] | ["disable"] => {
            let config = Config { enabled: args[0] == "enable", ..ner.config() };
            ner.set_config(&config).await?;
            println!("NER đã {}.", if config.enabled { "bật cho mọi model online" } else { "tắt; vẫn che bằng regex" });
            Ok(0)
        }
        ["model", repo] | ["model", repo, _] => {
            let current = ner.config();
            let revision = args.get(2).map_or("main", |r| r);
            let config = Config { model: repo.to_string(), revision: revision.to_string(), enabled: false, ..current };
            ner.set_config(&config).await?;
            println!("Đã chọn {repo}@{}. NER tắt cho tới khi cài: open-harness privacy install", short(revision));
            Ok(0)
        }
        ["threshold", value] => {
            let threshold = value.replace(',', ".").parse::<f32>().map_err(|_| "Ngưỡng là số từ 0 đến 1.")?;
            ner.set_config(&Config { threshold, ..ner.config() }).await?;
            println!("Ngưỡng tin cậy: {threshold}");
            Ok(0)
        }
        _ => Err(format!("Lệnh privacy không hợp lệ.\n{HELP}")),
    }
}

fn short(revision: &str) -> &str {
    &revision[..revision.len().min(12)]
}

pub(crate) fn when(unix: i64) -> String {
    let age = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) - unix;
    match age {
        ..=59 => "vừa xong".into(),
        60..=3599 => format!("{} phút trước", age / 60),
        3600..=86_399 => format!("{} giờ trước", age / 3600),
        _ => format!("{} ngày trước", age / 86_400),
    }
}

pub(crate) fn confirm(question: &str) -> Result<bool, String> {
    if !io::stdin().is_terminal() {
        return Err("Thêm --yes để cài khi không có terminal.".into());
    }
    print!("{question} [y/N] ");
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer).map_err(|e| e.to_string())?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes" | "có" | "co"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_models_count_as_online() {
        assert!(online("gpt-oss:120b-cloud"));
        assert!(!online("qwen3:8b"));
    }
}
