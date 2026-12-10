//! `open-harness privacy`: the filter in front of online models (`crates/harness-privacy`),
//! shared with the desktop app (same NER install and settings).
use crate::store::Store;
use harness_privacy::{
    ner::{default_root, Config, Entities, Ner},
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
  open-harness privacy install [--yes]       Cài NER (Python 3.11, tải PyTorch và model)
  open-harness privacy enable | disable      Bật/tắt NER (regex luôn bật)
  open-harness privacy model REPO [REV]      Đổi model NER (cần cài lại)
  open-harness privacy threshold 0..1        Bỏ thực thể có độ tin cậy thấp hơn
";

pub fn online(model: &str) -> bool {
    harness_privacy::is_online(model, harness_core::ollama::BASE)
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
            println!("Regex: luôn bật (email, điện thoại, CCCD, thẻ, tài khoản, biển số, ngày sinh, khoá)");
            println!(
                "NER:   {} · {}",
                if config.enabled { "bật" } else { "tắt" },
                if ner.ready() { "đã cài" } else { "chưa cài" }
            );
            let placeholder = if config.model == harness_privacy::ner::DEFAULT_MODEL { " (model giữ chỗ)" } else { "" };
            println!("Model: {}@{}{placeholder}", config.model, short(&config.revision));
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
        ["install"] | ["install", "--yes"] => {
            let config = ner.config();
            println!("Cài NER {} vào {}.", config.model, ner.root().display());
            println!("Cần Python 3.11 x64. Bộ cài tải PyTorch CPU, transformers và trọng số model (khoảng 1–2 GB).");
            if args.len() == 1 && !confirm("Tiếp tục?")? {
                return Ok(1);
            }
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

fn when(unix: i64) -> String {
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
