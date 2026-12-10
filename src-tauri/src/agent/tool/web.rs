//! web_search and fetch_url: SearXNG (YouTube engine for videos), DuckDuckGo and Bing fallbacks,
//! reranking (embed.rs); fetch_url reads public pages only.
use super::*;
use crate::agent::{arg, decode_entities, html_to_text, overlap, strip_tags, host_of};
use regex::Regex;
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
    fn offered(&self, _agent: bool, web: bool, _workspace: bool) -> bool {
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

/// (title, url, snippet)
pub(crate) type Hit = (String, String, String);
pub(crate) const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";

/// Local SearXNG (scripts/setup-searxng.ps1) first; LIM_SEARXNG_URL overrides the address.
/// Without it: DuckDuckGo, then Bing. With no results the model is told plainly not to invent
/// sources.
pub(crate) async fn web_search(client: &reqwest::Client, query: &str) -> Result<String, String> {
    if query.is_empty() {
        return Err("Thiếu từ khóa tìm kiếm".into());
    }
    // Videos and music ("… youtube"): SearXNG's YouTube engine returns the videos themselves with
    // their titles; the general search found channels and playlists ("gội đầu thắng ngọt" opened
    // the singer's channel). Falls back to the general search when it has nothing.
    let mut hits = Vec::new();
    let mut engine = "SearXNG";
    if let Some(videos) = youtube_query(query) {
        hits = relevant(&videos, searxng(client, &videos, Some("youtube")).await.unwrap_or_default());
        engine = "SearXNG YouTube";
    }
    if hits.is_empty() {
        hits = relevant(query, searxng(client, query, None).await.unwrap_or_default());
        engine = "SearXNG";
    }
    if hits.is_empty() {
        hits = relevant(query, duckduckgo(client, query).await.unwrap_or_default());
        engine = "DuckDuckGo";
    }
    if hits.is_empty() {
        hits = relevant(query, bing(client, query).await.unwrap_or_default());
        engine = "Bing";
    }
    if hits.is_empty() {
        // An error (not "done"), so the UI shows the search failed and flags the answer.
        return Err(format!("Không tra cứu được kết quả nào cho \"{query}\" (máy tìm kiếm không trả kết quả hoặc đang chặn truy vấn tự động). Hãy mở đầu câu trả lời bằng: \"Mình chưa tra cứu được nguồn web lúc này.\" Sau đó chỉ nêu điều bạn chắc chắn và nói rõ có thể đã cũ. Không được tự tạo URL, nguồn, ngày tháng hay sự kiện."));
    }
    // Best match first (meaning + words, see embed.rs): the app and weak models open the top link.
    let hits = crate::embed::rerank(client, &youtube_query(query).unwrap_or_else(|| query.to_string()), hits, |(title, _, snippet)| format!("{title} — {snippet}")).await;
    let lines: Vec<String> = hits.iter().take(6).enumerate().map(|(i, (title, url, snippet))| format!("{}. {title}\n   {url}\n   {snippet}", i + 1)).collect();
    Ok(format!("Kết quả tìm kiếm ({engine}) cho \"{query}\":\n{}", lines.join("\n")))
}

pub(crate) fn searxng_url() -> String {
    std::env::var("LIM_SEARXNG_URL").ok().filter(|u| u.starts_with("http")).unwrap_or_else(|| "http://127.0.0.1:8888".into()).trim_end_matches('/').to_string()
}

/// A search for videos on YouTube: the query without the word "youtube", else None.
pub(crate) fn youtube_query(query: &str) -> Option<String> {
    let kept: Vec<&str> = query.split_whitespace().filter(|w| !w.eq_ignore_ascii_case("youtube") && !w.eq_ignore_ascii_case("youtube.com")).collect();
    (kept.len() < query.split_whitespace().count() && !kept.is_empty()).then(|| kept.join(" "))
}

/// SearXNG's JSON API (results from Google, Brave… aggregated locally, no API key); `engines`
/// limits it to some engines ("youtube").
pub(crate) async fn searxng(client: &reqwest::Client, query: &str, engines: Option<&str>) -> Result<Vec<Hit>, String> {
    let base = searxng_url();
    ensure_local_searxng(client, &base).await;
    let mut params = vec![("q", query), ("format", "json"), ("language", "vi")];
    if let Some(engines) = engines {
        params.push(("engines", engines));
    }
    let url = reqwest::Url::parse_with_params(&format!("{base}/search"), &params).map_err(|e| e.to_string())?;
    // SearXNG's bot detection expects a client address header even on a private instance.
    let body: Value = client.get(url).header("X-Real-IP", "127.0.0.1").timeout(Duration::from_secs(25)).send().await.map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
    Ok(body["results"]
        .as_array()
        .map(|results| {
            results
                .iter()
                .filter_map(|r| {
                    let url = r["url"].as_str()?.to_string();
                    // Brave gives some results as host-less "/go/v1/…" links: nothing to open.
                    if host_of(&url).is_none_or(|h| h.is_empty()) {
                        return None;
                    }
                    let mut snippet = r["content"].as_str().unwrap_or_default().trim().to_string();
                    // Publication dates help the model judge what is current.
                    if let Some(date) = r["publishedDate"].as_str().filter(|d| !d.is_empty()) {
                        snippet = format!("[{}] {snippet}", date.chars().take(10).collect::<String>());
                    }
                    Some((r["title"].as_str().unwrap_or_default().trim().to_string(), url, snippet))
                })
                .collect()
        })
        .unwrap_or_default())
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

pub(crate) async fn healthy(client: &reqwest::Client, base: &str) -> bool {
    client.get(format!("{base}/healthz")).timeout(Duration::from_secs(2)).send().await.is_ok_and(|r| r.status().is_success())
}

/// Drops results that share too few words with the query (a third). Throttled search engines
/// answer automated traffic with unrelated pages (TikTok, YouTube help…); passing those on made
/// the model guess sources.
pub(crate) fn relevant(query: &str, hits: Vec<Hit>) -> Vec<Hit> {
    hits.into_iter()
        .filter(|(title, url, snippet)| {
            let (found, total) = overlap(query, &format!("{title} {url} {snippet}"), &[]);
            total == 0 || found * 3 >= total
        })
        .collect()
}

pub(crate) async fn duckduckgo(client: &reqwest::Client, query: &str) -> Result<Vec<Hit>, String> {
    let url = reqwest::Url::parse_with_params("https://html.duckduckgo.com/html/", &[("q", query)]).map_err(|e| e.to_string())?;
    let response = client.get(url).header("User-Agent", BROWSER_UA).send().await.map_err(|e| e.to_string())?;
    if response.status().as_u16() == 202 {
        return Ok(Vec::new()); // bot challenge page
    }
    let html = response.text().await.map_err(|e| e.to_string())?;
    let links = Regex::new(r#"(?s)class="result__a" href="([^"]+)"[^>]*>(.*?)</a>"#).unwrap();
    let snippets: Vec<String> = Regex::new(r#"(?s)class="result__snippet"[^>]*>(.*?)</a>"#).unwrap().captures_iter(&html).map(|c| strip_tags(&c[1])).collect();
    let mut hits = Vec::new();
    for (index, caps) in links.captures_iter(&html).enumerate() {
        let href = decode_entities(&caps[1]);
        let target = reqwest::Url::parse(&format!("https:{href}")).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "uddg").map(|(_, v)| v.to_string())).unwrap_or(href);
        // Sponsored results go through DuckDuckGo's ad redirect; skip them.
        if target.contains("duckduckgo.com/y.js") || !target.starts_with("http") {
            continue;
        }
        hits.push((strip_tags(&caps[2]), target, snippets.get(index).cloned().unwrap_or_default()));
    }
    Ok(hits)
}

/// Bing's RSS results: direct links and far steadier for automated queries than its HTML page.
pub(crate) async fn bing(client: &reqwest::Client, query: &str) -> Result<Vec<Hit>, String> {
    let url = reqwest::Url::parse_with_params("https://www.bing.com/search", &[("format", "rss"), ("q", query)]).map_err(|e| e.to_string())?;
    let xml = client.get(url).header("User-Agent", BROWSER_UA).header("Accept-Language", "vi,en;q=0.8").send().await.map_err(|e| e.to_string())?.text().await.map_err(|e| e.to_string())?;
    let item = Regex::new(r"(?s)<item>(.*?)</item>").unwrap();
    let field = |block: &str, tag: &str| Regex::new(&format!(r"(?s)<{tag}>(.*?)</{tag}>")).unwrap().captures(block).map(|c| strip_tags(&decode_entities(&c[1]))).unwrap_or_default();
    Ok(item
        .captures_iter(&xml)
        .map(|c| (field(&c[1], "title"), field(&c[1], "link"), field(&c[1], "description")))
        .filter(|(_, link, _)| link.starts_with("http"))
        .collect())
}

pub(crate) fn public_ip(address: std::net::IpAddr) -> bool {
    match address {
        std::net::IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !matches!((a, b, c), (0 | 10 | 127 | 224..=255, _, _) | (100, 64..=127, _)
                | (169, 254, _) | (172, 16..=31, _) | (192, 0, 0 | 2)
                | (192, 168, _) | (198, 18 | 19, _) | (198, 51, 100) | (203, 0, 113))
        }
        std::net::IpAddr::V6(ip) => {
            let [a,b,_,_,_,_,_,_] = ip.segments();
            (0x2000..=0x3fff).contains(&a) && !matches!((a,b),
                (0x2001, 0..=0x1ff | 0xdb8) | (0x2002 | 0x3fff, _))
        }
    }
}

pub(crate) async fn public_page(url: &reqwest::Url) -> Result<reqwest::Response, String> {
    use std::net::{SocketAddr, ToSocketAddrs};
    let port = url.port_or_known_default().ok_or("Chỉ hỗ trợ HTTP và HTTPS.")?;
    if !matches!(url.scheme(), "http" | "https") || !matches!(port, 80 | 443)
        || !url.username().is_empty() || url.password().is_some() {
        return Err("Chỉ đọc trang web công khai qua HTTP và HTTPS.".into());
    }
    let host = url.host_str().ok_or("URL không có máy chủ.")?;
    let mut builder = reqwest::Client::builder().no_proxy()
        .redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(12))
        .connect_timeout(Duration::from_secs(5)).user_agent(BROWSER_UA);
    if let Ok(ip) = host.trim_matches(['[', ']']).parse() {
        if !public_ip(ip) {
            return Err("Địa chỉ máy chủ không thuộc web công khai.".into());
        }
    } else {
        let host = host.to_string();
        let resolved_host = host.clone();
        let addresses = tokio::time::timeout(Duration::from_secs(5),
            tauri::async_runtime::spawn_blocking(move || {
                (resolved_host.as_str(), port).to_socket_addrs().map(|ips| ips.collect::<Vec<SocketAddr>>())
            })
        ).await.map_err(|_| "Tra địa chỉ máy chủ quá lâu.")?
            .map_err(|_| "Không tra được địa chỉ máy chủ.")?
            .map_err(|_| "Không tra được địa chỉ máy chủ.")?;
        if addresses.is_empty() || !addresses.iter().all(|a| public_ip(a.ip())) {
            return Err("Địa chỉ máy chủ không thuộc web công khai.".into());
        }
        builder = builder.resolve_to_addrs(&host, &addresses);
    }
    let client = builder.build().map_err(|e| e.to_string())?;
    client.get(url.clone()).send().await.map_err(|_| "Không tải được trang.".into())
}

pub(crate) async fn fetch_url(url: &str) -> Result<String, String> {
    let mut target = reqwest::Url::parse(url).map_err(|_| "URL không hợp lệ.")?;
    for _ in 0..=4 {
        let mut response = public_page(&target).await?;
        let status = response.status();
        if status.is_redirection() {
            let location = response.headers().get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok()).ok_or("Trang chuyển hướng thiếu địa chỉ.")?;
            target = target.join(location).map_err(|_| "Địa chỉ chuyển hướng không hợp lệ.")?;
            continue;
        }
        if !status.is_success() {
            return Err(format!("Trang trả về HTTP {}.", status.as_u16()));
        }
        let html = response.headers().get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("html"));
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "Không đọc được nội dung trang.")? {
            if bytes.len() + chunk.len() > 3_000_000 {
                return Err("Trang quá lớn (trên 3 MB).".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&bytes);
        let text = if html || text.trim_start().starts_with('<') { html_to_text(&text) } else { text.into_owned() };
        return Ok(format!("Nội dung trang {target} (HTTP {}):\n{text}", status.as_u16()));
    }
    Err("Trang chuyển hướng quá nhiều lần.".into())
}
