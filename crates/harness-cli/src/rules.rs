//! `open-harness rules` and `/rules`: the project's AGENTS.md (`harness_core::rules`), read by
//! the person before any model gets it. The choice is shared with the desktop app.
use crate::tui::{Row, Tone};
use harness_core::rules::{self, State, FILE};
use std::path::Path;

/// Shown as a step of the turns that get the rules.
pub const USED: &str = "Theo quy tắc trong AGENTS.md";

/// Bytes of the rules for a model here (8K window) and for an online one.
fn limit(online: bool) -> usize {
    if online { 16_000 } else { 4_000 }
}

/// The rules for a turn's system prompt; empty unless allowed.
pub fn for_turn(root: &Path, online: bool) -> String {
    rules::prompt_for(root, limit(online))
}

/// What to tell once at start: rules waiting for a decision, or a file that cannot be used.
pub fn notice(root: &Path) -> Option<String> {
    match rules::read(root) {
        Ok(Some(found)) => match found.state {
            State::New => Some(format!("Dự án có {FILE}, chưa được dùng.")),
            State::Changed => Some(format!("{FILE} đã thay đổi nên tạm không được dùng.")),
            State::Allowed | State::Refused => None,
        },
        Ok(None) => None,
        Err(error) => Some(error),
    }
}

fn status(state: State) -> &'static str {
    match state {
        State::New => "chưa quyết định, chưa được dùng",
        State::Changed => "đã thay đổi từ lần cho dùng, tạm không được dùng",
        State::Allowed => "đang dùng",
        State::Refused => "không dùng",
    }
}

fn cut_note(text: &str) -> Option<String> {
    let used = rules::fitting(text, limit(false));
    (used < text.len()).then(|| format!("Dài {} KB: model trên máy chỉ nhận khoảng {}% đầu.", text.len().div_ceil(1024), used * 100 / text.len()))
}

/// The `/rules` panel, after `allowed` is applied. Allowing needs the same text to have been
/// printed before (`shown`).
pub fn panel(root: &Path, allowed: Option<bool>, shown: &mut Option<String>) -> Result<Vec<Row>, String> {
    let Some(mut found) = rules::read(root)? else {
        return Ok(vec![vec![(Tone::Muted, format!("Workspace này không có {FILE}."))]]);
    };
    let unread = allowed == Some(true) && shown.as_ref() != Some(&found.digest);
    if let Some(allowed) = allowed.filter(|_| !unread) {
        rules::decide(root, &found.digest, allowed)?;
        found.state = if allowed { State::Allowed } else { State::Refused };
    }
    let mut rows: Vec<Row> = vec![vec![
        (Tone::Plain, format!("{FILE}: ")),
        (if found.state == State::Allowed { Tone::Green } else { Tone::Bold }, status(found.state).into()),
    ]];
    if allowed.is_none() || unread {
        rows.push(Vec::new());
        rows.extend(found.text.lines().map(|line| vec![(Tone::Plain, line.replace('\t', "    "))]));
        rows.push(Vec::new());
        *shown = Some(found.digest.clone());
    }
    if let Some(note) = cut_note(&found.text) {
        rows.push(vec![(Tone::Muted, note)]);
    }
    let hint = match (unread, found.state) {
        (true, _) => "Đọc nội dung trên rồi gõ /rules on lần nữa để dùng.",
        (_, State::Allowed) => "/rules off để bỏ, áp dụng cho cả app",
        _ => "/rules on để dùng, /rules off để bỏ, áp dụng cho cả app",
    };
    rows.push(vec![(Tone::Muted, hint.into())]);
    Ok(rows)
}

pub fn command(args: &[&str], root: &Path) -> Result<u8, String> {
    let allowed = match args {
        [] => None,
        ["on"] => Some(true),
        ["off"] => Some(false),
        _ => return Err("Dùng open-harness rules [on|off].".into()),
    };
    let Some(found) = rules::read(root)? else {
        println!("Workspace này không có {FILE}.");
        return Ok(0);
    };
    if let Some(allowed) = allowed {
        rules::decide(root, &found.digest, allowed)?;
        println!("{FILE}: {}", status(if allowed { State::Allowed } else { State::Refused }));
    } else {
        println!("{}\n\n{FILE}: {}", found.text, status(found.state));
    }
    if let Some(note) = cut_note(&found.text) {
        println!("{note}");
    }
    if allowed.is_none() {
        println!("open-harness rules on để dùng, off để bỏ (áp dụng cho cả app).");
    }
    Ok(0)
}
