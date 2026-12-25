//! The command line. `user` commands open the same database as a running `serve`, which notices
//! the change by itself.
use crate::{
    accounts::{Accounts, CODE_LIFE},
    check, net, App, Config,
};
use chrono::TimeZone;
use std::path::{Path, PathBuf};

pub const HELP: &str = "\
Open Harness Server
  open-harness-server serve [TUỲ CHỌN]              Chạy máy chủ
    --data DIR                 Thư mục dữ liệu (tài khoản, chat đã mã hoá)
    --listen ĐỊA_CHỈ:CỔNG      Mặc định 127.0.0.1:8740
    --upstream URL             Ollama hoặc máy chủ kiểu OpenAI, mặc định http://127.0.0.1:11434
    --web DIR                  Thư mục ứng dụng web cho điện thoại, mặc định `web` cạnh chương trình
    --parallel N               Số câu trả lời chạy cùng lúc (Ollama: 1, máy chủ khác: 8)
    --context N                Cửa sổ ngữ cảnh của chat trên điện thoại, mặc định 8192 token
    --model TÊN                Model chọn sẵn cho người dùng
    --think                    Cho model suy nghĩ trước khi trả lời chat trên điện thoại (chậm hơn nhiều; chỉ với Ollama)
    --cert FILE --key FILE     Chứng chỉ HTTPS (PEM)
    --behind-proxy             Đứng sau proxy HTTPS (proxy phải ghi X-Forwarded-For)
  open-harness-server check [--upstream URL] [--model TÊN]
                                                    Thử máy chủ model: kết nối, model, công cụ, ảnh, trả lời
  open-harness-server user add TÊN                  Thêm người, in mã tham gia dùng một lần
  open-harness-server user list                     Xem mọi người
  open-harness-server user disable TÊN              Khoá: ngắt ngay mọi phiên, khoá API và câu trả lời
  open-harness-server user enable TÊN               Mở lại
  open-harness-server user reset TÊN                Cấp mã mới; mật khẩu, phiên và khoá API cũ hết hiệu lực
  open-harness-server activity [N]                  N dòng hoạt động gần nhất (không có nội dung)

Lệnh check, user và activity cũng nhận --data DIR. Khoá của máy chủ model, nếu cần, đặt trong biến môi trường
OPEN_HARNESS_UPSTREAM_KEY.
";

#[derive(Debug)]
pub enum Command {
    Help,
    Serve(Box<Config>),
    Check { upstream: String, model: Option<String> },
    User { data: PathBuf, action: String, name: String },
    Activity { data: PathBuf, lines: i64 },
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut words = Vec::new();
    let mut data = None;
    let mut config = Config::new(PathBuf::new());
    let (mut cert, mut key) = (None, None);
    let mut serve_only = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if !arg.starts_with("--") {
            words.push(arg);
            continue;
        }
        if arg == "--help" {
            return Ok(Command::Help);
        }
        if arg != "--data" {
            serve_only.push(arg.clone());
        }
        if arg == "--behind-proxy" {
            config.behind_proxy = true;
            continue;
        }
        if arg == "--think" {
            config.think = true;
            continue;
        }
        if !["--data", "--listen", "--upstream", "--web", "--parallel", "--context", "--model", "--cert", "--key"].contains(&arg.as_str()) {
            return Err(format!("Không có tuỳ chọn {arg}. Xem --help."));
        }
        let value = args.next().filter(|v| !v.is_empty() && !v.starts_with("--")).ok_or_else(|| format!("{arg} thiếu giá trị."))?;
        let number = |least: u64, most: u64| value.parse::<u64>().ok().filter(|n| (least..=most).contains(n)).ok_or_else(|| format!("{arg} cần một số từ {least} đến {most}."));
        match arg.as_str() {
            "--data" => data = Some(PathBuf::from(value)),
            "--listen" => {
                let address = value.strip_prefix("localhost:").map_or(value.clone(), |port| format!("127.0.0.1:{port}"));
                config.listen = address.parse().map_err(|_| "--listen cần dạng 127.0.0.1:8740.".to_string())?;
            }
            "--upstream" => config.upstream = value,
            "--web" => config.web = value.into(),
            "--parallel" => config.parallel = Some(number(1, 256)? as usize),
            "--context" => config.context = number(2048, 1_000_000)?,
            "--model" => config.model = Some(value),
            "--cert" => cert = Some(PathBuf::from(value)),
            _ => key = Some(PathBuf::from(value)),
        }
    }
    config.tls = match (cert, key) {
        (None, None) => None,
        (Some(cert), Some(key)) => Some((cert, key)),
        _ => return Err("--cert và --key đi cùng nhau.".into()),
    };
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    if matches!(words.as_slice(), [] | ["help"]) {
        return Ok(Command::Help);
    }
    if words[0] == "check" {
        serve_only.retain(|arg| !["--upstream", "--model"].contains(&arg.as_str()));
    }
    if words[0] != "serve" && !serve_only.is_empty() {
        return Err(format!("{} chỉ dùng với serve.", serve_only.join(", ")));
    }
    let data = match data {
        Some(data) => data,
        None => harness_store::user_dir()?.join("server"),
    };
    match words.as_slice() {
        ["serve"] => {
            config.data = data;
            config.check()?;
            Ok(Command::Serve(Box::new(config)))
        }
        ["check"] => Ok(Command::Check { upstream: config.upstream, model: config.model }),
        ["user", "list"] => Ok(Command::User { data, action: "list".into(), name: String::new() }),
        ["user", action @ ("add" | "disable" | "enable" | "reset"), name @ ..] if !name.is_empty() => Ok(Command::User { data, action: action.to_string(), name: name.join(" ") }),
        ["activity"] => Ok(Command::Activity { data, lines: 50 }),
        ["activity", lines] => Ok(Command::Activity { data, lines: lines.parse().ok().filter(|n| *n > 0).ok_or("activity cần một số dòng.")? }),
        _ => Err("Lệnh không hợp lệ. Xem --help.".into()),
    }
}

fn time(at: i64) -> String {
    chrono::Local.timestamp_millis_opt(at).single().map(|t| t.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

fn invitation(name: &str, code: &str) -> String {
    format!("Mã tham gia của {}: {code}\nDùng một lần, trong {} giờ. Người đó mở địa chỉ máy chủ, nhập mã và tự đặt mật khẩu.", name.trim(), CODE_LIFE / 3_600_000)
}

/// A `user` command; returns what to print.
pub fn user(data: &Path, action: &str, name: &str) -> Result<String, String> {
    let accounts = Accounts::open(data)?;
    match action {
        "add" => accounts.add(name).map(|code| invitation(name, &code)),
        "reset" => accounts.reset(name).map(|code| format!("{}\nMật khẩu, phiên và khoá API cũ đã hết hiệu lực.", invitation(name, &code))),
        "disable" => accounts.set_disabled(name, true).map(|()| format!("Đã khoá {}.", name.trim())),
        "enable" => accounts.set_disabled(name, false).map(|()| format!("Đã mở lại {}.", name.trim())),
        _ => {
            let people = accounts.list()?;
            if people.is_empty() {
                return Ok("Chưa có ai. Thêm bằng: open-harness-server user add TÊN".into());
            }
            Ok(people.into_iter().map(|(name, state, last)| format!("{name}\t{state}\t{}", last.map(time).unwrap_or_else(|| "-".into()))).collect::<Vec<_>>().join("\n"))
        }
    }
}

pub fn activity(data: &Path, lines: i64) -> Result<String, String> {
    let count = |n: Option<i64>| n.map_or("-".into(), |n| n.to_string());
    let rows = Accounts::open(data)?.activity(lines)?;
    Ok(rows.into_iter().map(|(at, name, kind, model, prompt, answer, outcome)| {
        format!("{}\t{name}\t{kind}\t{}\t{}/{}\t{outcome}", time(at), model.unwrap_or_else(|| "-".into()), count(prompt), count(answer))
    }).collect::<Vec<_>>().join("\n"))
}

/// Ctrl+C, or what a service manager sends.
async fn asked_to_stop() {
    #[cfg(unix)]
    if let Ok(mut terminate) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = terminate.recv() => {} }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

fn upstream_key() -> Option<String> {
    std::env::var("OPEN_HARNESS_UPSTREAM_KEY").ok().filter(|k| !k.is_empty())
}

pub async fn check(upstream: &str, model: Option<&str>) -> Result<(), String> {
    match check::run(upstream, upstream_key().as_deref(), model, &mut |line| println!("{line}")).await {
        true => Ok(()),
        false => Err("Chat chưa dùng được.".into()),
    }
}

pub async fn serve(mut config: Config) -> Result<(), String> {
    config.upstream_key = upstream_key();
    let tls = config.tls.as_ref().map(|(cert, key)| net::tls(cert, key)).transpose()?;
    let listener = tokio::net::TcpListener::bind(config.listen).await.map_err(|e| format!("Không nghe được {}: {e}", config.listen))?;
    let scheme = if tls.is_some() { "https" } else { "http" };
    let (address, web) = (config.listen, config.web.clone());
    let app = App::start(config)?;
    println!("Open Harness Server: {scheme}://{address}");
    if !app.has_client() {
        println!("Chưa có ứng dụng web ở {}; /api và /v1 vẫn chạy.", web.display());
    }
    // Asked now, so the first phone does not wait for it.
    let early = app.clone();
    tokio::spawn(async move {
        for model in early.upstream.models().await.iter().flat_map(|models| models.iter()) {
            early.upstream.sees(model).await;
        }
    });
    tokio::select! {
        _ = net::accept(app.clone(), listener, tls) => {}
        _ = asked_to_stop() => app.shut_down().await,
    }
    Ok(())
}
