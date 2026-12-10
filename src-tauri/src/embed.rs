//! Meaning-based checks with a local embedding model (Ollama `/api/embed`, `bge-m3`, on the CPU so
//! the chat model keeps the GPU). Two uses:
//!
//! - Routing: a request is compared with a few example requests per route and goes to the route
//!   whose examples it is closest to. The examples show the meaning; they are not a keyword list,
//!   so "trong đó viết gì" or "what's on this page" match without being written down. The idea
//!   comes from aurelio-labs/semantic-router (MIT); no code of it is used.
//! - Reranking: search results are ordered by how close their title and snippet are to the query
//!   (as Perplexica does with SearXNG results), so the best match comes first.
//!
//! Every function returns None when the model is missing or Ollama fails; callers then keep their
//! older behaviour.
use harness_core::ollama::BASE as OLLAMA;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Mutex, sync::OnceLock, time::Duration};

pub const MODEL: &str = "bge-m3";

/// The embedding model: LIM_EMBED_MODEL, else bge-m3. Installed from Settings → Thiết lập.
pub fn model() -> String {
    std::env::var("LIM_EMBED_MODEL").ok().filter(|m| !m.trim().is_empty()).unwrap_or_else(|| MODEL.to_string())
}

/// Example embeddings, computed once per run.
fn cache() -> &'static Mutex<HashMap<String, Vec<f32>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Vec<f32>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Embeddings for `texts`, in order.
pub async fn embed(client: &reqwest::Client, texts: &[String]) -> Option<Vec<Vec<f32>>> {
    if texts.is_empty() {
        return Some(Vec::new());
    }
    let body = json!({"model": model(), "input": texts, "keep_alive": "30m", "options": {"num_gpu": 0}});
    let reply: Value = client.post(format!("{OLLAMA}/api/embed")).timeout(Duration::from_secs(60)).json(&body).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
    let vectors: Vec<Vec<f32>> = reply["embeddings"].as_array()?.iter().map(|v| v.as_array().map(|n| n.iter().filter_map(Value::as_f64).map(|x| x as f32).collect()).unwrap_or_default()).collect();
    (vectors.len() == texts.len() && vectors.iter().all(|v| !v.is_empty())).then_some(vectors)
}

/// Embeddings for fixed example texts, from the cache when already computed.
async fn embed_cached(client: &reqwest::Client, texts: &[&str]) -> Option<Vec<Vec<f32>>> {
    let missing: Vec<String> = {
        let cache = cache().lock().ok()?;
        texts.iter().filter(|t| !cache.contains_key(**t)).map(|t| t.to_string()).collect()
    };
    if !missing.is_empty() {
        let vectors = embed(client, &missing).await?;
        let mut cache = cache().lock().ok()?;
        for (text, vector) in missing.into_iter().zip(vectors) {
            cache.insert(text, vector);
        }
    }
    let cache = cache().lock().ok()?;
    texts.iter().map(|t| cache.get(*t).cloned()).collect()
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let (mut dot, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 { 0.0 } else { dot / (na.sqrt() * nb.sqrt()) }
}

/// How close `query` is to a route: the mean of its two closest examples (one stray example does
/// not decide alone).
fn route_score(query: &[f32], examples: &[Vec<f32>]) -> f32 {
    let mut scores: Vec<f32> = examples.iter().map(|e| cosine(query, e)).collect();
    scores.sort_by(|a, b| b.total_cmp(a));
    let top = &scores[..scores.len().min(2)];
    if top.is_empty() { 0.0 } else { top.iter().sum::<f32>() / top.len() as f32 }
}

/// Whether `text` is closer to the `yes` examples than to the `no` examples.
async fn closer_to(client: &reqwest::Client, text: &str, yes: &[&str], no: &[&str]) -> Option<bool> {
    let query = embed(client, &[text.to_string()]).await?.pop()?;
    let yes = embed_cached(client, yes).await?;
    let no = embed_cached(client, no).await?;
    Some(route_score(&query, &yes) > route_score(&query, &no))
}

// Example requests. Names in them are made up; what matters is the kind of request.

/// The user wants something read off a page: figures, a summary, what it says.
const ANSWER_FROM_PAGE: &[&str] = &[
    "mở trang thời tiết Hà Nội và thống kê nhiệt độ cho tôi",
    "vào trang tin tức rồi tóm tắt các tin chính",
    "trang này nói về cái gì",
    "có những gì trong này",
    "trong đó viết gì vậy",
    "đọc giúp tôi bài báo này",
    "vào trang shop xem cái áo đó giá bao nhiêu",
    "mở bảng xếp hạng rồi cho tôi biết đội nào đứng đầu",
    "liệt kê các sản phẩm trên trang",
    "xem lịch thi đấu trên trang rồi nói cho tôi",
    "summarize this page",
    "what does the article say",
];

/// The user wants a page, song or video open, nothing read back.
const JUST_OPEN: &[&str] = &[
    "mở bài Gió Bấc trên youtube",
    "mở trang chủ của Zorvex",
    "vào facebook",
    "phát nhạc của nhóm Tứ Quý",
    "mở google maps",
    "truy cập trang shopee",
    "bật video hướng dẫn nấu phở",
    "đổi sang bài khác của họ",
    "mở lại trang lúc nãy",
    "cho tôi xem trailer phim Mây Lam",
    "open youtube",
    "go to the official site of Zorvex",
];

/// The page wanted is the home page of an organisation, club, brand or person.
const HOMEPAGE: &[&str] = &[
    "mở trang chủ của Zorvex",
    "vào website chính thức của câu lạc bộ Mây Lam",
    "truy cập trang web của trường đại học Tứ Quý",
    "mở trang của hãng Zorvex",
    "trang chủ ngân hàng Gió Bấc",
    "open the official site of Zorvex",
];

/// Any other page: a topic, a figure, a song, news, a place.
const OTHER_PAGE: &[&str] = &[
    "mở trang thời tiết Đà Nẵng",
    "mở bài hát Gió Bấc",
    "mở tin tức hôm nay",
    "mở bản đồ đường đến chợ Mây Lam",
    "mở trang giá vàng hôm nay",
    "xem kết quả bóng đá tối qua",
    "mở bài viết về lịch sử Tứ Quý",
    "mở video review điện thoại Zorvex K7",
];

/// A song, music video, film or clip to play.
const MEDIA: &[&str] = &[
    "mở bài Gió Bấc",
    "mở Mây Lam của Tứ Quý",
    "nghe nhạc của nhóm Tứ Quý",
    "phát Gió Bấc đi",
    "bật bài Mây Lam lên",
    "mở mv mới nhất của Zorvex",
    "xem trailer phim Gió Bấc",
    "mở video hướng dẫn nấu phở",
    "cho tôi nghe một bài nhạc buồn",
    "play Zorvex's new song",
];

/// Pages that are not something to play (the HOMEPAGE examples count as well).
const NOT_MEDIA: &[&str] = &[
    "mở trang thời tiết Đà Nẵng",
    "mở tin tức hôm nay",
    "mở bản đồ đường đến chợ Mây Lam",
    "mở trang giá vàng hôm nay",
    "mở bảng xếp hạng bóng đá",
    "mở bài viết về lịch sử Tứ Quý",
    "mở trang mua điện thoại Zorvex K7",
    "vào trang Mây Lam tìm mua giày chạy bộ",
    "tìm áo khoác trên sàn Zorvex",
    "mở trang chủ của Zorvex",
    "vào website chính thức của câu lạc bộ Mây Lam",
    "mở facebook của Zorvex",
];

/// Whether an open request is for something to play (the decision model missed "mở gội đầu của
/// thằng ngọt đê": no "bài", a filler word, and searched the web instead of YouTube).
pub async fn wants_media(client: &reqwest::Client, request: &str) -> Option<bool> {
    closer_to(client, request, MEDIA, NOT_MEDIA).await
}

/// "mở trang … và thống kê", "có những gì trong này": the page is a source for an answer.
pub async fn answers_from_page(client: &reqwest::Client, request: &str) -> Option<bool> {
    closer_to(client, request, ANSWER_FROM_PAGE, JUST_OPEN).await
}

/// Whether an open request is for a home page (the decision model also marked a weather page as
/// one, and "official website" in the query then found a stale weather page).
pub async fn wants_homepage(client: &reqwest::Client, request: &str) -> Option<bool> {
    closer_to(client, request, HOMEPAGE, OTHER_PAGE).await
}

/// The items ordered by how close `text_of(item)` is to `query`, closest first; the same order
/// when embeddings are unavailable.
pub async fn rerank<T>(client: &reqwest::Client, query: &str, items: Vec<T>, text_of: impl Fn(&T) -> String) -> Vec<T> {
    if items.len() < 2 {
        return items;
    }
    let mut texts = vec![query.to_string()];
    texts.extend(items.iter().map(&text_of));
    // Meaning alone puts "cách gội đầu sạch gàu" above the song "Gội Đầu - Thắng Ngọt": names
    // need their words. Score = meaning + share of the query's words found (hybrid search).
    let meaning = embed(client, &texts).await.map(|mut vectors| {
        let query = vectors.remove(0);
        vectors.iter().map(|v| cosine(&query, v)).collect::<Vec<f32>>()
    });
    let mut scored: Vec<(f32, usize, T)> = items
        .into_iter()
        .enumerate()
        .map(|(i, item)| (meaning.as_ref().map_or(0.0, |m| m[i]) + word_share(query, &texts[i + 1]), i, item))
        .collect();
    // Stable on ties: the engine's own order.
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

/// Lower case without Vietnamese tone marks, so "thằng" and "thắng" compare equal (users often
/// type the wrong mark).
fn folded_words(text: &str) -> Vec<String> {
    use unicode_normalization::UnicodeNormalization;
    let plain: String = text.to_lowercase().nfd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).map(|c| if c == 'đ' { 'd' } else { c }).collect();
    plain.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// Share of the query's words that appear in `text` (0 to 1).
fn word_share(query: &str, text: &str) -> f32 {
    let asked = folded_words(query);
    if asked.is_empty() {
        return 0.0;
    }
    let found = folded_words(text);
    asked.iter().filter(|w| found.contains(w)).count() as f32 / asked.len() as f32
}

#[test]
fn word_share_ignores_tone_marks() {
    assert_eq!(word_share("gội đầu thằng ngọt", "Gội Đầu - Thắng Ngọt (Official Music Video)"), 1.0);
    assert_eq!(word_share("gội đầu thằng ngọt", "Cách gội đầu sạch gàu"), 0.5);
    assert_eq!(word_share("", "x"), 0.0);
}

#[test]
fn cosine_and_route_score() {
    assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
    assert_eq!(cosine(&[1.0, 0.0], &[0.0, 1.0]), 0.0);
    assert_eq!(cosine(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
    // Mean of the two closest: 1.0 and 0.0 → 0.5, the far example does not count.
    let examples = vec![vec![1.0, 0.0], vec![0.0, 1.0], vec![-1.0, 0.0]];
    assert!((route_score(&[1.0, 0.0], &examples) - 0.5).abs() < 1e-6);
}

/// Live: needs Ollama with bge-m3. LIM_EMBED_LIVE=1 cargo test --lib embed_routes_live
#[test]
fn embed_routes_live() {
    if std::env::var("LIM_EMBED_LIVE").is_err() {
        return;
    }
    let client = reqwest::Client::new();
    let run = |answer: Option<bool>| answer.expect("embedding model unavailable");
    let mut failures = Vec::new();
    for (request, expected) in [
        ("mở trang thời tiết đà nẵng và thống kê cho tôi", true),
        ("có những gì trong này", true),
        ("mở vnexpress rồi tóm tắt tin chính", true),
        ("trên trang đó có bao nhiêu bàn thắng", true),
        ("xem hộ trang này có tin gì mới", true),
        ("mở bài gội đầu của thắng ngọt", false),
        ("mở gội đầu của thằng ngọt đê", false),
        ("truy cập trang chủ MU", false),
        ("mở bài period của iri trên youtube", false),
        ("vào shopee", false),
    ] {
        if run(tauri::async_runtime::block_on(answers_from_page(&client, request))) != expected {
            failures.push(format!("answers_from_page({request}) != {expected}"));
        }
    }
    for (request, expected) in [
        ("truy cập trang chủ MU", true),
        ("truy cập trang chủ của bayern muchen", true),
        ("vào website của đại học bách khoa", true),
        ("mở trang thời tiết đà nẵng và thống kê cho tôi", false),
        ("mở trang giá xăng hôm nay", false),
        ("mở bài gội đầu của thắng ngọt", false),
    ] {
        if run(tauri::async_runtime::block_on(wants_homepage(&client, request))) != expected {
            failures.push(format!("wants_homepage({request}) != {expected}"));
        }
    }
    for (request, expected) in [
        ("mở gội đầu của thằng ngọt đê", true),
        ("mở bài period của iri trên youtube", true),
        ("đổi sang bải 2002 của anna", true),
        ("bật nơi này có anh của sơn tùng", true),
        ("truy cập trang chủ MU", false),
        ("mở trang thời tiết đà nẵng và thống kê cho tôi", false),
        ("vào shopee tìm tai nghe", false),
        ("mở vnexpress", false),
    ] {
        if run(tauri::async_runtime::block_on(wants_media(&client, request))) != expected {
            failures.push(format!("wants_media({request}) != {expected}"));
        }
    }
    let ranked = tauri::async_runtime::block_on(rerank(&client, "gội đầu thắng ngọt", vec!["Thắng Ngọt - Kênh chính thức", "Cách gội đầu sạch gàu tại nhà", "Gội Đầu - Thắng Ngọt (Official Music Video)"], |t| t.to_string()));
    if ranked[0] != "Gội Đầu - Thắng Ngọt (Official Music Video)" {
        failures.push(format!("rerank: {ranked:?}"));
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
