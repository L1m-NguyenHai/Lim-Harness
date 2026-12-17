//! Shared helpers for tools: HTTP client, truncation, HTML to text; `run` goes through the registry.
use super::*;

// ───────────────────────────── 6. Tool implementations ─────────────────────────────

pub fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::limited(5))
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(5))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) LimHarness/0.1")
        .build()
        .map_err(|e| e.to_string())
}

/// Runs one tool through the registry. `cap` bounds the text returned to the model (in bytes).
/// Every path to a tool comes here (the model's calls, and the searches the app makes for it), so
/// a search or address carrying a private value stops here at the latest.
pub async fn run(client: &reqwest::Client, tool: &str, args: &Value, cap: usize, workspace: Option<&Path>, agent: &str) -> Result<String, String> {
    crate::privacy::outbound(tool, args, |_| Vec::new())?;
    // Search and pages reach other machines: refused in local-only mode, logged otherwise.
    match tool {
        "web_search" => harness_privacy::network::connect(harness_privacy::network::Purpose::Search, "web search", tool)?,
        "fetch_url" | "browser_open" | "browser_search" | "browser_click" | "browser_type" | "browser_back" => {
            let target = args["url"].as_str().filter(|u| !u.is_empty()).unwrap_or("trang đang mở");
            harness_privacy::network::connect(harness_privacy::network::Purpose::Page, target, tool)?
        }
        _ => {}
    }
    tool::Registry::builtin().run(tool, args, &tool::ToolContext { client, cap, workspace, agent }).await
}

pub fn truncate(text: &str, cap: usize) -> String {
    if text.len() <= cap {
        return text.to_string();
    }
    let mut end = cap;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…[đã cắt bớt {} byte]", &text[..end], text.len() - end)
}

pub(crate) fn decode_entities(text: &str) -> String {
    text.replace("&nbsp;", " ").replace("&quot;", "\"").replace("&#39;", "'").replace("&#x27;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

pub(crate) fn strip_tags(html: &str) -> String {
    decode_entities(&Regex::new(r"<[^>]+>").unwrap().replace_all(html, "")).trim().to_string()
}

/// Readable text from an HTML page: drops scripts/styles, keeps block breaks.
pub fn html_to_text(html: &str) -> String {
    let without = Regex::new(r"(?is)<(script|style|noscript|svg|head)\b.*?</(script|style|noscript|svg|head)>").unwrap().replace_all(html, " ");
    let breaks = Regex::new(r"(?i)<(br|/p|/div|/li|/h[1-6]|/tr|/section|/article)[^>]*>").unwrap().replace_all(&without, "\n");
    let text = decode_entities(&Regex::new(r"<[^>]+>").unwrap().replace_all(&breaks, " "));
    let spaces = Regex::new(r"[ \t\r\f\v]+").unwrap();
    let mut lines = Vec::new();
    for line in text.lines() {
        let line = spaces.replace_all(line, " ").trim().to_string();
        if !line.is_empty() && lines.last() != Some(&line) {
            lines.push(line);
        }
    }
    lines.join("\n")
}

/// `text` with paths inside `root` shown relative to it, with `/` (code steps; the resolved
/// `\?\C:\…` paths were long and the model copied them back).
pub fn relative_display(root: &Path, text: &str) -> String {
    let full = root.display().to_string();
    let plain = full.trim_start_matches(r"\\?\").to_string();
    let mut out = text.to_string();
    for prefix in [full, plain] {
        // The folder itself, as "." (not a sibling such as "dự án2").
        let mut from = 0;
        while let Some(found) = out[from..].find(&prefix) {
            let start = from + found;
            let end = start + prefix.len();
            if out[end..].chars().next().is_none_or(|c| c.is_whitespace() || matches!(c, ':' | ')' | ',' | ';')) {
                out.replace_range(start..end, ".");
                from = start + 1;
            } else {
                from = end;
            }
        }
        for separator in ['\\', '/'] {
            let needle = format!("{prefix}{separator}");
            while let Some(start) = out.find(&needle) {
                let rest = &out[start + needle.len()..];
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                let path = rest[..end].replace('\\', "/");
                out = format!("{}{path}{}", &out[..start], &rest[end..]);
            }
        }
    }
    out
}

/// `text` with only its first line passed through `relative_display`: the rest of a tool result
/// (file contents, command output) reaches the model as it is.
pub fn relative_header(root: &Path, text: &str) -> String {
    match text.split_once('\n') {
        Some((head, rest)) => format!("{}\n{rest}", relative_display(root, head)),
        None => relative_display(root, text),
    }
}
