//! Pages opened this turn: done / blocked / best link (from section 4).
use super::*;

/// Answer for a turn whose tools ran but the model wrote nothing: name the page that is open.
/// A page that is a bot check rather than what was asked for (captcha, "verify", Google's
/// /sorry/, Cloudflare challenge). Shopee sent the agent to /verify/traffic/error. The app never
/// tries to get past these; the user verifies in the browser panel.
pub fn blocked_page(url: &str, title: &str) -> bool {
    let url = url.to_lowercase();
    let title = title.to_lowercase();
    ["/verify/", "captcha", "/sorry/", "challenge", "cf_chl", "/checkpoint"].iter().any(|p| url.contains(p))
        || ["captcha", "verify you are human", "just a moment", "xác minh", "access denied"].iter().any(|p| title.contains(p))
}

pub(crate) fn page_fields(step: &Value) -> (String, String) {
    let output = step["output"].as_str().unwrap_or_default();
    let field = |prefix: &str| output.lines().find_map(|l| l.strip_prefix(prefix)).map(str::trim).unwrap_or_default().to_string();
    (field("Trang:"), field("URL:"))
}

/// The last page opened this turn, when it is a bot check (see blocked_page).
pub fn blocked_open(steps: &[Value]) -> Option<(String, String)> {
    let step = steps.iter().rev().find(|s| s["status"] == "done" && matches!(s["tool"].as_str(), Some("browser_open" | "browser_click" | "browser_search")))?;
    let (title, url) = page_fields(step);
    blocked_page(&url, &title).then_some((title, url))
}

/// What to tell the user when the page asked for is behind a bot check.
pub fn blocked_answer(url: &str) -> String {
    let site = host_of(url).unwrap_or_else(|| url.to_string());
    format!("Trang **{site}** đang yêu cầu xác minh chống bot (captcha) nên mình chưa mở được nội dung. Bạn hãy tự xác minh trong trình duyệt bên cạnh, rồi nhờ mình làm tiếp.")
}

pub fn fallback_answer(steps: &[Value]) -> String {
    if let Some((_, url)) = blocked_open(steps) {
        return blocked_answer(&url);
    }
    let opened = steps.iter().rev().find(|s| s["status"] == "done" && matches!(s["tool"].as_str(), Some("browser_open" | "browser_search" | "browser_click" | "browser_back")));
    if let Some(step) = opened {
        let output = step["output"].as_str().unwrap_or_default();
        let field = |prefix: &str| output.lines().find_map(|l| l.strip_prefix(prefix)).map(str::trim).unwrap_or_default().to_string();
        let (title, url) = (field("Trang:"), field("URL:"));
        if !url.is_empty() {
            return format!("Đã mở **{}** trong trình duyệt bên cạnh: {url}", if title.is_empty() { &url } else { &title });
        }
    }
    // Only the automatic steps ran (clock, recent context): the model did nothing itself.
    if steps.iter().any(|s| !matches!(s["tool"].as_str(), Some("current_time" | "recent_context"))) {
        "Mình đã chạy các bước ở trên nhưng model không viết được câu trả lời. Bạn xem kết quả từng bước, hoặc hỏi lại ngắn gọn hơn nhé.".to_string()
    } else {
        "Model chưa làm được việc này (không gọi công cụ nào). Bạn thử nói rõ hơn, ví dụ: \"mở bài Call Me Maybe trên YouTube\".".to_string()
    }
}

/// The page an open request asked for, once it is open: the last page opened this turn that is not a
/// search page and, when a site is wanted (`site_label`), is on that site. Its (title, url).
pub fn opened_page(steps: &[Value], site_label: &str) -> Option<(String, String)> {
    steps.iter().rev().filter(|s| s["status"] == "done" && matches!(s["tool"].as_str(), Some("browser_open" | "browser_click"))).find_map(|step| {
        let output = step["output"].as_str().unwrap_or_default();
        let field = |prefix: &str| output.lines().find_map(|l| l.strip_prefix(prefix)).map(|v| v.trim().to_string());
        let url = field("URL:")?;
        if blocked_page(&url, &field("Trang:").unwrap_or_default()) {
            return None;
        }
        let search = url.contains("google.com/search") || url.contains("/search?") || url.contains("/results?");
        let on_site = site_label.is_empty() || host_of(&url).is_some_and(|h| h.contains(site_label));
        (!search && on_site).then(|| (field("Trang:").unwrap_or_default(), url))
    })
}

/// opened_page, not counting a page that was already open before this turn: "mở bài khác của
/// cô ấy" reopened the Hello video that was playing, and that counted as done.
/// Fallback for embed::answers_from_page when the embedding model is not installed: only the
/// plainest words for "read it back to me".
pub fn asks_for_info(question: &str) -> bool {
    let q = question.to_lowercase();
    ["thống kê", "tóm tắt", "liệt kê", "summarize"].iter().any(|w| q.contains(w))
}

pub const ANSWER_FROM_PAGE: &str = "(Nhắc từ Lim Harness) Trang đã mở. Trả lời người dùng ngay bằng nội dung trang ở trên (số liệu, thống kê, tóm tắt theo yêu cầu) và ghi nguồn là trang đó. Không mở hay tìm trang khác.";

pub fn opened_new_page(steps: &[Value], site_label: &str, open_before: &[String]) -> Option<(String, String)> {
    let fresh: Vec<Value> = steps.iter().filter(|s| !open_before.contains(&page_fields(s).1)).cloned().collect();
    opened_page(&fresh, site_label)
}

/// For a weak model that was asked to open something and did not: the best real link from this
/// turn's search results (or earlier turns' for "mở đi"). Links of the site the request is about
/// (`site_label`, e.g. "youtube", "shopee") come first; otherwise the top result.
pub fn first_result_url(steps: &[Value], site_label: &str) -> Option<String> {
    let lines = |tool: &'static str| steps.iter().filter(move |s| s["tool"] == tool && s["status"] == "done").flat_map(|s| s["output"].as_str().unwrap_or_default().lines().map(str::trim).map(String::from).collect::<Vec<_>>());
    let mut urls: Vec<String> = lines("web_search").filter(|l| is_bare_url(l)).collect();
    if urls.is_empty() {
        // "mở đi": nothing searched this turn, so use the real links from earlier turns.
        urls = lines("recent_context").filter_map(|l| l.strip_prefix("- ").and_then(|l| l.rsplit(" — ").next()).map(|u| u.trim().to_string())).filter(|u| is_bare_url(u)).collect();
    }
    let urls = unique(urls);
    if site_label.is_empty() {
        return urls.into_iter().next();
    }
    // A request for one site never gets another site's page; the caller searches again instead.
    urls.into_iter().find(|u| host_of(u).is_some_and(|h| h.contains(site_label)))
}
