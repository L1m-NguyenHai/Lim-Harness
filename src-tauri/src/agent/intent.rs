//! Decision: reading the request (section 2).
use super::*;

// ───────────────────────────── 2. Decision: reading the request ─────────────────────────────
//
// Every decision about a request is made by a small local "decision model" in one call with a
// JSON schema (Ollama `format`): does it continue the earlier turns, what to do, what is wanted
// (names resolved: "ông ấy" → "Donald Trump"), on which site, what kind of thing, what to
// search, does it need current information. No keyword lists or rules in code; the app only
// checks what the model returned (sections 4–5) and applies it.
//
// Measured on 32 requests (12 sites, follow-ups, switches between songs), 2026-11-13:
//   model           action  follow-up  subject/search  old name mixed in  time
//   granite4:3b     30–31   24–27      31              0                  ~1 s GPU, ~3.8 s CPU
//   qwen3:4b        26      28         31              0                  ~1.2 s GPU
//   llama3.2:3b     29      26         31              0                  ~0.9 s GPU
//   qwen3.5:2b      25      26         29              0                  ~1.2 s GPU
// granite4:3b (IBM, Apache 2.0, ~2 GB) runs on the CPU: on a 6 GB GPU, keeping it beside the
// chat model made Ollama swap models every turn (~7 s); on the CPU both stay loaded at any
// context size. Seeing the earlier turns, it names the right thing even when it marks the
// follow-up wrong. Without it installed, the chat model makes the decision with the same prompt.
// Prompt examples use made-up names: with real ones ("Hello của Adele") a model put "Adele"
// into the search for another song.

/// The decision model; the `decision_model` setting overrides it.
pub const DECISION_MODEL: &str = "granite4:3b";

/// Whether the message names a paper by DOI (10.1038/…) or arXiv id (arXiv:1706.03762).
pub(crate) fn names_paper(question: &str) -> bool {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let doi = question.match_indices("10.").any(|(at, _)| {
        let rest = &question[at + 3..];
        let registrant = digits(rest);
        (4..=9).contains(&registrant) && rest[registrant..].starts_with('/')
    });
    let lower = question.to_lowercase();
    doi || lower.contains("arxiv") && lower.match_indices('.').any(|(at, _)| {
        let before = lower[..at].bytes().rev().take_while(u8::is_ascii_digit).count();
        before == 4 && (4..=5).contains(&digits(&lower[at + 1..]))
    })
}

/// Whether the message itself asks to open or play something. Open issues and pull requests
/// ("PR đang mở", "open issues") are a state, not a request.
pub(crate) fn says_open(question: &str) -> bool {
    let text = question.to_lowercase();
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric() && c != '/').filter(|w| !w.is_empty()).collect();
    words.iter().enumerate().any(|(i, word)| {
        let (before, after) = (i.checked_sub(1).map_or("", |i| words[i]), words.get(i + 1).copied().unwrap_or(""));
        match *word {
            "mở" => !matches!(before, "đang" | "còn" | "issue" | "issues" | "pr" | "nguồn" | "mã") && !matches!(after, "rộng" | "issue" | "pr"),
            "open" => !matches!(before, "is" | "are" | "still" | "đang" | "còn") && !matches!(after, "issue" | "issues" | "pr" | "prs" | "pull" | "source"),
            "bật" | "phát" | "nghe" | "play" | "launch" => !matches!(after, "triển" | "hiện"),
            "truy" => after == "cập",
            _ => false,
        }
    })
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct Intent {
    pub action: String,
    /// Whether the message continues the earlier turns (it was rewritten to stand alone). Set by
    /// the app, not by the model.
    #[serde(default)]
    pub refers_to_previous: bool,
    #[serde(default)]
    pub needs_current_info: bool,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub search_query: String,
    /// What kind of thing is wanted; picks the default site when the user names none.
    #[serde(default)]
    pub kind: String,
    /// The earlier turns the decision model was shown. Set by the app, not by the model; the
    /// safety checks below use it.
    #[serde(skip)]
    pub earlier: String,
}

pub const INTENT_ACTIONS: [&str; 4] = ["open_page", "find_info", "use_computer", "chat"];
pub const INTENT_KINDS: [&str; 7] = ["video_or_music", "product", "news", "map", "homepage", "document", "other"];

pub fn decision_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {"type": "string", "enum": INTENT_ACTIONS},
            "needs_current_info": {"type": "boolean"},
            "subject": {"type": "string"},
            "site": {"type": "string"},
            "kind": {"type": "string", "enum": INTENT_KINDS},
            "search_query": {"type": "string"}
        },
        "required": ["action", "needs_current_info", "subject", "site", "kind", "search_query"]
    })
}

pub fn decision_system() -> &'static str {
    "Bạn là bộ phận ra quyết định của một trợ lý có trình duyệt riêng và có thể thao tác trên máy tính. Đọc tin nhắn của người dùng rồi chỉ trả JSON.\n\
     action: \"open_page\" nếu người dùng muốn NHÌN THẤY hoặc NGHE một thứ trong trình duyệt (mở, xem, nghe, phát, bật, chuyển/đổi sang bài khác, vào, truy cập, đọc trên, tìm trên một trang web); \"find_info\" nếu chỉ cần câu trả lời bằng chữ (câu hỏi ai, gì, bao nhiêu, khi nào, ở đâu…); \"use_computer\" nếu thao tác tệp, thư mục, lệnh trên máy; \"chat\" nếu chào hỏi, trò chuyện, dịch, viết, giải thích không cần tra cứu.\n\
     needs_current_info: true nếu câu trả lời phụ thuộc thời điểm hiện tại (người đương nhiệm, giá cả, thời tiết, tin mới…).\n\
     subject: thứ người dùng cần, ghi đủ tên, chỉ dùng chữ trong tin nhắn, không thêm tên hay chi tiết nào khác.\n\
     site: trang web người dùng nêu ra; \"\" nếu không nêu. Không đoán tên miền.\n\
     kind: \"video_or_music\" (bài hát, video, nhạc, phim; \"mở/nghe/phát bài X của <nghệ sĩ>\" là bài hát), \"product\", \"news\", \"map\", \"homepage\" (trang chủ, trang chính thức), \"document\", \"other\".\n\
     search_query: câu tìm kiếm ngắn cho máy tìm kiếm, theo cùng quy tắc với subject.\n\
     Ví dụ (tên trong ví dụ là tên bịa, không được chép vào kết quả):\n\
     \"thôi đổi sang bài Gió Bấc đi\" → action open_page, kind video_or_music, subject \"bài Gió Bấc\"\n\
     \"pin máy ảnh Zorvex K7 dùng được bao lâu\" → action find_info, kind product\n\
     \"giá vé tàu đi Mây Lam hôm nay bao nhiêu\" → action find_info, needs_current_info true\n\
     \"mở trang chủ của Zorvex\" → action open_page, kind homepage"
}

/// First step when there are earlier turns: the decision model rewrites the latest message so it
/// stands alone ("vợ của ông ấy mất năm nào" → "vợ của Donald Trump mất năm nào"); the decision
/// itself is then made on that message without the earlier turns. Shown the earlier turns
/// directly, granite4:3b turned plain questions ("giá vàng hôm nay bao nhiêu") into "open a page"
/// and kept old names in new requests.
pub fn rewrite_schema() -> Value {
    json!({"type": "object", "properties": {"message": {"type": "string"}}, "required": ["message"]})
}

pub fn rewrite_system() -> &'static str {
    "Bạn viết lại tin nhắn mới nhất của người dùng thành một câu tự đủ nghĩa, đọc riêng vẫn hiểu, không cần các lượt trước. Chỉ trả JSON.\n\
     - Thay \"nó\", \"ông ấy\", \"cô ấy\", \"người đó\", \"bài đó\", \"bài khác của cô ấy\" bằng tên thật lấy từ các lượt trước.\n\
     - Nếu tin nhắn chỉ nói \"mở đi\", \"tiếp\", \"còn … thì sao\", ghép thứ đang nói ở lượt trước vào.\n\
     - Nếu tin nhắn đã tự nêu đủ thứ cần làm (kể cả khi đổi sang thứ khác), giữ nguyên tin nhắn, không thêm tên từ lượt trước.\n\
     - Giữ ý định của người dùng (hỏi thì vẫn là câu hỏi, mở thì vẫn là mở), giữ ngôn ngữ của người dùng.\n\
     Ví dụ (tên bịa, không được chép vào kết quả):\n\
     Lượt trước: máy ảnh Zorvex K7. \"pin của nó dùng được bao lâu\" → \"pin máy ảnh Zorvex K7 dùng được bao lâu\"\n\
     Lượt trước: đã mở bài Mây Lam của nhóm Tứ Quý. \"mở bài khác của họ\" → \"mở bài khác của nhóm Tứ Quý\"\n\
     Lượt trước: đã mở bài Mây Lam của nhóm Tứ Quý. \"thôi đổi sang bài Gió Bấc đi\" → \"thôi đổi sang bài Gió Bấc đi\"\n\
     Lượt trước: thời tiết Hà Nội. \"thủ đô của nước Zorvex là gì\" → \"thủ đô của nước Zorvex là gì\""
}

/// The rewritten message when it continues the earlier turns, else None. Safety check: it must
/// bring in at least one word from the earlier turns and stay mostly made of words from the
/// message and those turns; a rewrite that only rephrases ("thủ đô của Úc là nào") is dropped.
pub fn standalone(question: &str, rewritten: &str, earlier: &str) -> Option<String> {
    let rewritten = rewritten.trim();
    let asked = words(question);
    // What a follow-up borrows is a name or a number from the earlier turns ("Donald Trump",
    // "iPhone 16", "DJ Snake"): words written with a capital or a digit there. Plain words such as
    // "trang" or "mở" do not count: with them "vào shopee tìm tai nghe" after a Bayern turn was
    // taken as a follow-up and got the Bayern tab's link.
    let names: Vec<String> = earlier
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().next().is_some_and(char::is_uppercase) || w.chars().any(|c| c.is_ascii_digit()))
        .map(str::to_lowercase)
        .collect();
    let brought = words(rewritten).into_iter().any(|w| !asked.contains(&w) && names.contains(&w));
    (brought && mostly_from(rewritten, &format!("{question}\n{earlier}"), "")).then(|| rewritten.to_string())
}

/// The message for the decision call: the earlier turns, then the latest message.
pub fn decision_user(question: &str, history: &[(String, String)]) -> String {
    let turns: String = history.iter().map(|(user, answer)| format!("Người dùng: {user}\nTrợ lý: {}\n", truncate(answer, 400))).collect();
    if turns.is_empty() {
        format!("Tin nhắn mới nhất: {question}")
    } else {
        format!("Các lượt trước:\n{turns}\nTin nhắn mới nhất: {question}")
    }
}

/// Parses the decision; None for anything outside the schema.
pub fn parse_decision(text: &str) -> Option<Intent> {
    let intent: Intent = serde_json::from_str(text.trim()).ok()?;
    INTENT_ACTIONS.contains(&intent.action.as_str()).then_some(intent)
}

impl Intent {
    /// No decision could be made (no model answered): the turn runs as a plain agent turn, with
    /// the history kept and no automatic searching or opening.
    pub fn none() -> Intent {
        Intent { refers_to_previous: true, ..Default::default() }
    }

    pub fn opens(&self) -> bool {
        self.action == "open_page"
    }

    pub fn looks_up(&self) -> bool {
        matches!(self.action.as_str(), "open_page" | "find_info")
    }

    /// The site to prefer, as a host label ("youtube", "shopee"). Safety check: a site the decision
    /// names counts only if it was named in what the model was shown (models invent domains:
    /// "thangngoc.vn" for a song);
    /// otherwise the kind picks: videos and music → youtube, maps → google. "" when nothing applies.
    pub fn site_label(&self, question: &str) -> String {
        let site = self.site.trim().to_lowercase();
        let host = site.split("://").last().unwrap_or_default().trim_start_matches("www.").split(['/', '?']).next().unwrap_or_default().to_string();
        let named = host.split('.').next().unwrap_or_default().trim().to_string();
        // Only a host label counts ("shopee", "fcbayern"): granite also wrote club or brand names
        // ("bayern munich"), which no host contains, so the opened page never counted as done.
        let host_like = named.chars().all(|c| c.is_alphanumeric() || c == '-');
        // A home page is looked for by the name, which need not be in its address: "trang chủ MU"
        // is manutd.com, and with "mu" as the site the app went on to open MU Online.
        let only_a_name = self.kind == "homepage" && !site.contains('.');
        if host_like && !only_a_name && !matches!(named.as_str(), "" | "none" | "null") && self.source(question).to_lowercase().contains(&named) {
            return named;
        }
        match self.kind.as_str() {
            "video_or_music" => "youtube".into(),
            "map" => "google".into(),
            _ => String::new(),
        }
    }

    /// The search to run: the decision's query, else its subject, else the request's own words;
    /// the site is added when missing, and "official website" for a home page. Safety check: a
    /// query not built from words the decision model may use (the message, plus the earlier turns
    /// for a follow-up) is garbled ("tờnƹm ęi trên youtube") or off topic, so the request's own
    /// words win.
    pub fn query(&self, question: &str) -> String {
        let label = self.site_label(question);
        let source = self.source(question);
        let candidates = [self.own_words(&self.search_query, question), self.own_words(&self.subject, question)];
        let usable = |q: &&String| !q.is_empty() && mostly_from(q, &source, &label);
        let mut query = candidates.iter().find(usable).cloned().unwrap_or_else(|| plain_query(question));
        let lower = query.to_lowercase();
        if !label.is_empty() && !lower.contains(&label) {
            query.push_str(&format!(" {label}"));
        }
        if self.kind == "homepage" && self.opens() && label.is_empty() && !lower.contains("official") {
            query.push_str(" official website");
        }
        query
    }

    /// What the decision may draw words from: the message, plus the earlier turns for a follow-up.
    fn source(&self, question: &str) -> String {
        if self.refers_to_previous { format!("{question}\n{}", self.earlier) } else { question.to_string() }
    }

    /// Safety check that holds the model to its own decision: for a new request, words that only
    /// the earlier turns have are dropped. With two Adele songs before, granite4:3b marked "thôi đổi
    /// sang bài 2002 đi" as new and still wrote "bài 2002 của Adele".
    fn own_words(&self, text: &str, question: &str) -> String {
        if self.refers_to_previous || self.earlier.is_empty() {
            return text.trim().to_string();
        }
        let (asked, before) = (words(question), words(&self.earlier));
        let kept: Vec<&str> = text.split_whitespace().filter(|token| words(token).iter().all(|w| asked.contains(w) || !before.contains(w))).collect();
        let kept = kept.join(" ");
        kept.trim_end_matches(|c: char| !c.is_alphanumeric()).trim_end_matches(" của").trim().to_string()
    }

    /// Search the app runs before the model: anything about the present (dated with the current
    /// year, since models answer from stale training data), and for a weak model (no reasoning)
    /// every look-up except reopening what was found before.
    pub fn pre_search(&self, question: &str, thinks: bool) -> Option<String> {
        if !self.looks_up() {
            return None;
        }
        if self.needs_current_info && !self.opens() {
            return Some(dated(&self.query(question)));
        }
        let reopens = self.refers_to_previous && self.opens();
        (!thinks && !reopens).then(|| self.query(question))
    }

    /// One line for the agent: how the request was understood (the model reads it as a hint).
    pub fn note(&self, question: &str) -> String {
        let action = match self.action.as_str() {
            "open_page" => "mở trang trong trình duyệt (gọi browser_open với link thật)",
            "find_info" => "tra cứu rồi trả lời bằng chữ",
            "use_computer" => "thao tác trên máy",
            // The classifier has no plugin category: "gửi tin Discord" lands here, so the hint must
            // not rule tools out.
            _ => "trò chuyện hoặc việc khác; tự gọi công cụ nếu yêu cầu cần",
        };
        let mut note = format!("Hiểu yêu cầu (tự động, có thể sai): {action}");
        let subject = self.own_words(&self.subject, question);
        if !subject.is_empty() {
            note.push_str(&format!("; cần: {subject}"));
        }
        let label = self.site_label(question);
        if self.looks_up() && !label.is_empty() {
            note.push_str(&format!("; trang web: {label} (ưu tiên link của trang này)"));
        }
        if self.looks_up() {
            note.push_str(&format!("; gợi ý tìm: \"{}\"", self.query(question)));
        }
        note.push('.');
        note
    }
}

/// Lower case, punctuation removed, single spaces, at most 200 characters.
pub fn plain_query(text: &str) -> String {
    text.to_lowercase().replace(|c: char| !c.is_alphanumeric() && !c.is_whitespace() && c != '-', " ").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

/// The query with the current year, for questions about the present.
pub fn dated(query: &str) -> String {
    use chrono::Datelike;
    let year = chrono::Local::now().year().to_string();
    if query.contains(&year) { query.to_string() } else { format!("{query} {year}") }
}

pub(crate) fn words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// How many of `text`'s words appear in `source` (or in `extra`), and how many there are.
pub(crate) fn overlap(text: &str, source: &str, extra: &[&str]) -> (usize, usize) {
    let known = words(source);
    let mine = words(text);
    let found = mine.iter().filter(|w| known.contains(w) || extra.contains(&w.as_str())).count();
    (found, mine.len())
}

/// Whether most words of `query` (60%) come from `question` or are the site / "official website":
/// the model may reorder and trim the request, not rewrite it.
pub(crate) fn mostly_from(query: &str, question: &str, site: &str) -> bool {
    let (found, total) = overlap(query, question, &[site, "official", "website"]);
    total > 0 && found * 5 >= total * 3
}

/// The decision for this turn (see "Decision" above): the decision model, on the CPU so it
/// stays loaded beside the chat model; if it is not installed or fails, the chat model itself
/// with the same prompt. None when neither answers.
///
/// With a plugin's model in the decision slot (crate::decision), that model picks the action and
/// the kind, and the models here (the chat model first) only write what it cannot: the stand-alone
/// message of a follow-up, and the subject and query of a look-up.
pub(crate) async fn decide(runtime: &crate::runtime::Runtime, session: &str, model: &str, thinks: bool, context_size: usize, question: &str, history: &[(String, String)]) -> Option<Intent> {
    let mut slot: Option<Intent> = None;
    let shown = history.iter().map(|(u, a)| format!("{u}\n{a}")).collect::<Vec<_>>().join("\n");
    let chosen = own_decision_model(runtime);
    if history.is_empty() {
        // Nothing to write for a request that looks nothing up: the 3B model is not asked at all.
        if let Some(choice) = crate::decision::read(runtime, session, question).await {
            let intent = Intent { action: choice.action, kind: choice.kind, needs_current_info: choice.current, ..Default::default() };
            if !intent.looks_up() {
                return Some(intent);
            }
            slot = Some(intent);
        }
    }
    let decider_thinks = crate::runtime::model_show(runtime, &chosen).await.is_some_and(|i| i["capabilities"].as_array().is_some_and(|c| c.iter().any(|v| v == "thinking")));
    let mut candidates = Vec::new();
    if crate::privacy::on_ollama(&chosen) {
        candidates.push((chosen, decider_thinks, json!({"temperature": 0, "num_ctx": 2048, "num_predict": 300, "num_gpu": 0})));
    }
    // Same context size as the turn: a different num_ctx would make Ollama reload the chat model.
    // An online chat model is not asked: the decision call is not masked.
    if crate::privacy::on_ollama(model) {
        candidates.push((model.to_string(), thinks, json!({"temperature": 0, "num_ctx": context_size, "num_predict": 300})));
    }
    // With the slot in use the chat model writes, and the 3B one stays out: Ollama keeps three
    // models, and the chat, the slot's and the embedding one are three. A fourth pushed the chat
    // model out in the middle of a turn (measured 2026-12-23: over a minute to load it back).
    // A chat model of 7B or more reads requests better than granite4:3b and is on the GPU already
    // (84 requests, 2026-12-24: granite4:3b 67, qwen3-vl:8b 77, qwen3.5:9b 82), so it goes first,
    // unless the person picked a decision model.
    let picked = runtime.store.setting("decision_model").is_ok_and(|m| !m.trim().is_empty());
    let capable = !picked && crate::privacy::on_ollama(model) && crate::runtime::model_show(runtime, model).await.is_some_and(|i| billions(&i) >= 7.0);
    if capable || crate::decision::in_use(runtime) {
        candidates.reverse();
    }
    for (decider, decider_thinks, options) in candidates {
        // A follow-up is first rewritten to stand alone; the decision never sees the earlier turns.
        let rewritten = if history.is_empty() {
            None
        } else {
            let reply = structured(runtime, &decider, decider_thinks, options.clone(), crate::agent::rewrite_system(), crate::agent::rewrite_schema(), &crate::agent::decision_user(question, history)).await;
            reply.and_then(|r| r["message"].as_str().and_then(|m| crate::agent::standalone(question, m, &shown)))
        };
        let standalone = rewritten.as_deref().unwrap_or(question);
        if !history.is_empty() && slot.is_none() {
            slot = crate::decision::read(runtime, session, standalone).await.map(|c| Intent { action: c.action, kind: c.kind, needs_current_info: c.current, ..Default::default() });
            if let Some(intent) = slot.clone().filter(|i| !i.looks_up()) {
                return Some(Intent { refers_to_previous: rewritten.is_some(), earlier: shown, ..intent });
            }
        }
        let asked = crate::agent::decision_user(standalone, &[]);
        let reply = structured(runtime, &decider, decider_thinks, options, crate::agent::decision_system(), crate::agent::decision_schema(), &asked).await;
        if let Some(mut intent) = reply.and_then(|m| crate::agent::parse_decision(&m.to_string())) {
            if let Some(read) = &slot {
                (intent.action, intent.kind, intent.needs_current_info) = (read.action.clone(), read.kind.clone(), read.needs_current_info);
            }
            intent.refers_to_previous = rewritten.is_some();
            intent.earlier = shown;
            return Some(intent);
        }
    }
    // Read by the slot, but no local model to write the query: the person's own words are searched.
    slot.map(|intent| Intent { refers_to_previous: !history.is_empty(), earlier: shown, ..intent })
}

/// A model's size in billions of parameters, from Ollama's "9.0B" or "675.24M"; 0 when unknown.
fn billions(info: &Value) -> f64 {
    let size = info["details"]["parameter_size"].as_str().unwrap_or_default().trim();
    let number = |unit: char| size.strip_suffix(unit).and_then(|n| n.trim().parse::<f64>().ok());
    number('B').or_else(|| number('M').map(|n| n / 1000.0)).unwrap_or(0.0)
}

/// The model that decides when no plugin does.
pub(crate) fn own_decision_model(runtime: &crate::runtime::Runtime) -> String {
    runtime.store.setting("decision_model").ok().filter(|m| !m.trim().is_empty()).unwrap_or_else(|| DECISION_MODEL.to_string())
}

/// One message read by the app's own decision model, as a turn would (for the test room).
pub(crate) async fn own_reading(runtime: &crate::runtime::Runtime, question: &str) -> Result<crate::decision::Choice, String> {
    let model = own_decision_model(runtime);
    if !crate::privacy::on_ollama(&model) {
        return Err("Model quyết định của app phải chạy trên máy.".into());
    }
    let thinks = crate::runtime::model_show(runtime, &model).await.is_some_and(|i| i["capabilities"].as_array().is_some_and(|c| c.iter().any(|v| v == "thinking")));
    let options = json!({"temperature": 0, "num_ctx": 2048, "num_predict": 300, "num_gpu": 0});
    let reply = structured(runtime, &model, thinks, options, decision_system(), decision_schema(), &decision_user(question, &[])).await;
    let intent = reply.and_then(|r| parse_decision(&r.to_string())).ok_or_else(|| format!("{model} không trả lời. Kiểm tra Ollama và model này."))?;
    Ok(crate::decision::Choice { action: intent.action, kind: intent.kind, current: intent.needs_current_info, probability: None })
}

/// The web search of a Chat follow-up: the chat model reads the earlier turns and decides whether
/// the message needs their subject ("chủ đề trong ảnh" → the cat it described) or is searched in
/// the user's own words. The search itself still runs first, by the app.
pub fn query_system() -> &'static str {
    "Bạn viết từ khoá tìm web cho tin nhắn mới nhất của người dùng. Chỉ trả JSON.\n\
     - Nếu tin nhắn nhắc tới thứ ở lượt trước mà không gọi tên (\"nó\", \"cái đó\", \"ở trên\", \"trong ảnh\", \"chủ đề này\", \"còn … thì sao\"), thay bằng tên hoặc chủ đề cụ thể lấy từ lượt trước.\n\
     - Nếu tin nhắn đã tự nêu đủ thứ cần tìm, hoặc chuyển sang chủ đề khác, dùng đúng từ của người dùng, không thêm gì từ lượt trước.\n\
     - Giữ ngôn ngữ của người dùng, bỏ lời thừa như \"giúp tôi\", tối đa khoảng 12 từ.\n\
     Ví dụ (tên bịa, không được chép vào kết quả):\n\
     Lượt trước: máy ảnh Zorvex K7. \"pin của nó dùng được bao lâu\" → \"pin máy ảnh Zorvex K7 dùng được bao lâu\"\n\
     Lượt trước: trong ảnh có một con chim sẻ đồng. \"tìm thông tin về con vật trong ảnh\" → \"chim sẻ đồng\"\n\
     Lượt trước: máy ảnh Zorvex K7. \"giá xăng hôm nay\" → \"giá xăng hôm nay\""
}

pub fn query_schema() -> Value {
    json!({"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]})
}

/// The model's query, or the user's own words when it gave none.
pub fn follow_up_query(question: &str, reply: Option<&Value>) -> String {
    reply
        .and_then(|r| r["query"].as_str())
        .map(plain_query)
        .filter(|q| !q.is_empty())
        .unwrap_or_else(|| plain_query(question))
}

/// The query of a Chat turn's first search. Without earlier turns, or for an online model (the
/// call is not masked), it is the user's words.
pub(crate) async fn search_query(runtime: &crate::runtime::Runtime, model: &str, thinks: bool, context_size: usize, question: &str, history: &[(String, String)]) -> String {
    if history.is_empty() || !crate::privacy::on_ollama(model) {
        return plain_query(question);
    }
    // Same context size as the turn: a different num_ctx would make Ollama reload the chat model.
    let options = json!({"temperature": 0, "num_ctx": context_size, "num_predict": 100});
    let reply = structured(runtime, model, thinks, options, query_system(), query_schema(), &decision_user(question, history)).await;
    follow_up_query(question, reply.as_ref())
}

/// One decision call whose answer must match `schema` (Ollama `format`); the parsed JSON, or None.
async fn structured(runtime: &crate::runtime::Runtime, model: &str, thinks: bool, options: Value, system: &str, schema: Value, user: &str) -> Option<Value> {
    let mut body = json!({
        "model": model, "stream": false, "format": schema,
        "messages": [{"role":"system","content":system},{"role":"user","content":user}],
        "options": options
    });
    if thinks {
        body["think"] = json!(false);
    }
    let reply = runtime.ollama.chat(&body, Duration::from_secs(90)).await.ok()?;
    serde_json::from_str(reply["message"]["content"].as_str()?).ok()
}

#[cfg(test)]
mod search_query_tests {
    use super::*;

    #[test]
    fn the_models_query_is_used_and_the_users_words_otherwise() {
        assert_eq!(follow_up_query("tìm thông tin về chủ đề trong ảnh", Some(&json!({"query": "Mèo tabby: đặc điểm"}))), "mèo tabby đặc điểm");
        assert_eq!(follow_up_query("giá vàng hôm nay?", Some(&json!({"query": "  "}))), "giá vàng hôm nay");
        assert_eq!(follow_up_query("giá vàng hôm nay?", None), "giá vàng hôm nay");
    }
}

#[cfg(test)]
mod search_query_live {
    use super::*;

    fn query(question: &str, earlier: (&str, &str)) -> String {
        let dir = std::env::temp_dir().join(format!("lim-query-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = crate::runtime::Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
        let history = vec![(earlier.0.to_string(), earlier.1.to_string())];
        let found = tauri::async_runtime::block_on(search_query(&runtime, &std::env::var("LIM_QUERY_MODEL").unwrap_or_else(|_| "qwen3.5:4b".into()), true, 8192, question, &history));
        drop(runtime);
        let _ = std::fs::remove_dir_all(&dir);
        println!("{question:?} -> {found:?}");
        found
    }

    const CAT: (&str, &str) = ("bức ảnh này chứa gì", "Bức ảnh này chứa một chú mèo có lông màu nâu đen sọc (gọi là tabby). Mèo đang nhìn thẳng về phía ống kính.");

    #[test]
    #[ignore = "Requires local Ollama; LIM_QUERY_MODEL (default qwen3.5:4b)"]
    fn a_follow_up_gets_the_subject_of_the_earlier_turn() {
        assert!(query("tìm thông tin liên quan về chủ đề trong ảnh", CAT).contains("mèo"));
    }

    #[test]
    #[ignore = "Requires local Ollama; LIM_QUERY_MODEL (default qwen3.5:4b)"]
    fn a_new_subject_keeps_the_users_words() {
        let found = query("giá vàng sjc hôm nay", CAT);
        assert!(found.contains("giá vàng") && !found.contains("mèo"), "{found}");
    }

    /// The 84 requests of the test room, read by each model in LIM_DECIDERS (comma separated) on
    /// the GPU, as the chat model reads them when it decides itself.
    #[test]
    #[ignore = "Requires local Ollama; LIM_DECIDERS"]
    fn cases_live() {
        let dir = std::env::temp_dir().join(format!("lim-cases-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = crate::runtime::Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
        let cases: Vec<Value> = serde_json::from_str(include_str!("../decision/cases.json")).unwrap();
        for model in std::env::var("LIM_DECIDERS").unwrap().split(',') {
            tauri::async_runtime::block_on(async {
                let thinks = crate::runtime::model_show(&runtime, model).await.is_some_and(|i| i["capabilities"].as_array().is_some_and(|c| c.iter().any(|v| v == "thinking")));
                let options = json!({"temperature": 0, "num_ctx": 8192, "num_predict": 300});
                let (mut right, mut wrong, mut times) = (0, Vec::new(), Vec::new());
                for case in &cases {
                    let text = case["text"].as_str().unwrap();
                    let started = std::time::Instant::now();
                    let reply = structured(&runtime, model, thinks, options.clone(), decision_system(), decision_schema(), &decision_user(text, &[])).await;
                    times.push(started.elapsed().as_millis());
                    let action = reply.and_then(|r| parse_decision(&r.to_string())).map(|i| i.action).unwrap_or_default();
                    if case["action"] == action.as_str() { right += 1 } else { wrong.push(format!("{text} -> {action}")) }
                }
                times.sort_unstable();
                println!("## {model}: {right}/{}, median {} ms\n{}", cases.len(), times[times.len() / 2], wrong.join("\n"));
            });
        }
    }
}
