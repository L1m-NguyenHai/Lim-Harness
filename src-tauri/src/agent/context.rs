//! Turn context (section 3).
use super::*;

// ───────────────────────────── 3. Turn context ─────────────────────────────

/// Messages for an agent turn. A new request keeps only the system prompt and the current
/// message: with the previous song still in view, qwen3.5:2b searched "call me maybe 2002" or
/// reopened the old link in 2 of 4 tries. A follow-up keeps the history.
pub fn focus_messages(messages: Vec<Value>, refers_to_previous: bool) -> Vec<Value> {
    if refers_to_previous {
        return messages;
    }
    let last_user = messages.iter().rposition(|m| m["role"] == "user");
    messages.into_iter().enumerate().filter(|(i, m)| m["role"] == "system" || Some(*i) >= last_user).map(|(_, m)| m).collect()
}

/// What a turn needs to know about earlier ones, built from tool output only (never the model's
/// own answers, which may hold made-up links): the open tabs and, for a follow-up, the real links
/// found in the last two turns. Ends by restating the request, since small models drift toward
/// what they saw last.
pub fn recent_context(previous: &[crate::storage::Message], tabs: &str, question: &str, refers_to_previous: bool) -> String {
    let links = if refers_to_previous { earlier_links(previous) } else { Vec::new() };
    let mut out = String::new();
    let tab_count = tabs.lines().filter(|l| !l.trim().is_empty()).count();
    if tab_count > 0 && !refers_to_previous {
        // Sites only, no titles: "youtube.com" keeps the medium, the old song's name would leak.
        let mut sites: Vec<String> = Vec::new();
        for host in url_pattern().find_iter(tabs).filter_map(|m| host_of(m.as_str())) {
            if !sites.contains(&host) {
                sites.push(host);
            }
        }
        out.push_str(&format!("Trình duyệt trong app đang mở {tab_count} tab ({}).\n\n", sites.join(", ")));
    } else if tab_count > 0 {
        out.push_str(&format!("Trình duyệt trong app đang mở (* là tab đang xem; chỉ để biết, không phải yêu cầu của người dùng):\n{}\n\n", tabs.trim()));
    }
    if !links.is_empty() {
        out.push_str("Liên kết thật từ kết quả công cụ ở các lượt trước (mới nhất trước). Chỉ dùng khi người dùng nhắc lại thứ đã tìm; yêu cầu bài/trang mới thì tìm mới:\n");
        for (label, url) in &links {
            out.push_str(&format!("- {label} — {url}\n"));
        }
    }
    let focus = if refers_to_previous {
        "Người dùng đang nhắc lại thứ đã tìm ở lượt trước."
    } else {
        "Đây là yêu cầu mới: chỉ tìm đúng tên người dùng vừa nói, không ghép với bài/trang trước."
    };
    out.push_str(&format!("\nYêu cầu hiện tại của người dùng: \"{}\". {focus}", question.chars().take(300).collect::<String>()));
    truncate(out.trim(), 2_000)
}

/// Up to 8 (title, url) pairs from the last two answers' successful tool steps. A page counts by
/// its own address only (not the menu links listed on it); search pages and shortened links are
/// skipped. Result lines are "N. Title" then the bare URL; pages are "Trang: …" then "URL: …".
pub(crate) fn earlier_links(previous: &[crate::storage::Message]) -> Vec<(String, String)> {
    const SOURCES: [&str; 8] = ["web_search", "fetch_url", "browser_open", "browser_read", "browser_click", "browser_back", "browser_scroll", "browser_type"];
    let mut links: Vec<(String, String)> = Vec::new();
    let steps = previous.iter().rev().filter(|m| m.role == "assistant" && m.steps.is_some()).take(2).flat_map(|m| m.steps.iter().flatten().rev());
    for step in steps.filter(|s| s["status"] == "done" && SOURCES.contains(&s["tool"].as_str().unwrap_or_default())) {
        let output = step["output"].as_str().unwrap_or_default();
        let mut label = "";
        for line in output.split("--- Nội dung").next().unwrap_or(output).lines().map(str::trim) {
            let url = line.strip_prefix("URL:").map(str::trim).unwrap_or(line);
            if !is_bare_url(url) {
                if !line.is_empty() {
                    label = line;
                }
                continue;
            }
            let title = label.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ').trim_start_matches("Trang:").trim();
            let useless = url.ends_with('…') || url.contains("google.com/search") || url.contains("/search?");
            if !useless && !links.iter().any(|(_, known)| known == url) {
                links.push((title.chars().take(90).collect(), url.to_string()));
                if links.len() >= 8 {
                    return links;
                }
            }
        }
    }
    links
}
