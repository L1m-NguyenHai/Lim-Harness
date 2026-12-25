//! web_search and fetch_url: `harness_core::web` finds results and reads public pages; here the
//! local SearXNG is started and results are reranked (embed.rs).
use super::*;
use crate::agent::arg;
use harness_core::web::{fetch_url, healthy, searxng_url, youtube_query};
use serde_json::Value;
use std::time::Duration;

pub(crate) struct Web(pub &'static str);

impl Tool for Web {
    fn name(&self) -> &'static str { self.0 }
    fn spec(&self) -> Value {
        match self.0 {
            "web_search" => function("web_search", "Tìm kiếm trên web, trả về danh sách tiêu đề, URL và đoạn trích.", json!({"query":{"type":"string","description":"Từ khóa tìm kiếm"}}), &["query"]),
            _ => function("fetch_url", "Tải một trang web (http/https) và trả về nội dung dạng văn bản.", json!({"url":{"type":"string","description":"Địa chỉ trang"}}), &["url"]),
        }
    }
    fn title(&self, args: &Value) -> String {
        match self.0 {
            "web_search" => format!("Tìm web: {}", arg(args, "query")),
            _ => format!("Đọc trang: {}", arg(args, "url")),
        }
    }
    fn permission(&self, _args: &Value) -> &'static str { "web" }
    fn resource(&self, args: &Value) -> String {
        if self.0 == "fetch_url" { arg(args, "url").to_string() } else { "*".into() }
    }
    fn offered(&self, _agent: &str, web: bool, _workspace: bool) -> bool {
        web
    }
    fn run<'a>(&'a self, args: &'a Value, ctx: &'a ToolContext<'a>) -> ToolFuture<'a> {
        Box::pin(async move {
            let text = match self.0 {
                "web_search" => web_search(ctx.client, arg(args, "query")).await?,
                _ => fetch_url(arg(args, "url")).await?,
            };
            Ok(crate::agent::truncate(&text, ctx.cap))
        })
    }
}

#[cfg(test)]
pub(crate) use harness_core::web::{public_ip, relevant};

/// `harness_core::web::find`, then a rerank. With no results the model is told plainly not to
/// invent sources.
pub(crate) async fn web_search(client: &reqwest::Client, query: &str) -> Result<String, String> {
    if query.is_empty() {
        return Err("Thiếu từ khóa tìm kiếm".into());
    }
    ensure_local_searxng(client, &searxng_url()).await;
    let (engine, hits) = harness_core::web::find(client, query).await;
    if hits.is_empty() {
        // An error (not "done"), so the UI shows the search failed and flags the answer.
        return Err(format!("Không tra cứu được kết quả nào cho \"{query}\" (máy tìm kiếm không trả kết quả hoặc đang chặn truy vấn tự động). Hãy mở đầu câu trả lời bằng: \"Mình chưa tra cứu được nguồn web lúc này.\" Sau đó chỉ nêu điều bạn chắc chắn và nói rõ có thể đã cũ. Không được tự tạo URL, nguồn, ngày tháng hay sự kiện."));
    }
    // Best match first (meaning + words, see embed.rs): the app and weak models open the top link.
    let hits = crate::embed::rerank(client, &youtube_query(query).unwrap_or_else(|| query.to_string()), hits, |(title, _, snippet)| format!("{title} — {snippet}")).await;
    let lines: Vec<String> = hits.iter().take(6).enumerate().map(|(i, (title, url, snippet))| format!("{}. {title}\n   {url}\n   {snippet}", i + 1)).collect();
    Ok(format!("Kết quả tìm kiếm ({engine}) cho \"{query}\":\n{}", lines.join("\n")))
}

/// The app starts the local SearXNG at launch (searxng.rs); if it is still coming up or was
/// stopped, start it again and wait briefly for it to answer.
pub(crate) async fn ensure_local_searxng(client: &reqwest::Client, base: &str) {
    if base != "http://127.0.0.1:8888" || healthy(client, base).await || !crate::searxng::installed() {
        return;
    }
    let _ = tokio::task::spawn_blocking(crate::searxng::start).await;
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if healthy(client, base).await {
            return;
        }
    }
}
