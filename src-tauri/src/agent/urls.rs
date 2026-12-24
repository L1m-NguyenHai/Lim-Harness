//! URL checks (section 5).
use super::*;

// ───────────────────────────── 5. URL checks ─────────────────────────────

pub(crate) fn url_pattern() -> Regex {
    Regex::new(r#"https?://[^\s<>()\[\]"'`*|]+"#).expect("valid URL pattern")
}

/// The items once each, in their first order.
pub(crate) fn unique(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

pub(crate) fn is_bare_url(text: &str) -> bool {
    url_pattern().find(text).is_some_and(|m| m.start() == 0 && m.end() == text.len())
}

/// "https://www.youtube.com/x" → "youtube.com" (lower case).
pub(crate) fn host_of(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok()?.host_str().map(|h| h.trim_start_matches("www.").to_lowercase())
}

pub(crate) fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%' && i + 2 < bytes.len()).then(|| std::str::from_utf8(&bytes[i + 1..i + 3]).ok()).flatten();
        if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(byte);
            i += 3;
        } else {
            out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).to_lowercase()
}

/// Small models invent plausible URLs (a YouTube video id, a channel path, a dated query) instead
/// of copying one, and the page then 404s. A URL is accepted when it is a real domain's home page,
/// a site's own search page, or its host+path and every id-like query value appear in `seen`
/// (what the user wrote and what tools returned this turn).
pub fn grounded_url(raw: &str, seen: &str) -> bool {
    let Ok(url) = crate::browser::normalize_url(raw) else { return true }; // invalid: the tool reports it
    let host = url.host_str().unwrap_or_default().trim_start_matches("www.");
    let path = url.path().trim_end_matches('/');
    if path.is_empty() && url.query().is_none() {
        return host.contains('.'); // "https://www.manchester" is no domain
    }
    let search_page = matches!(path.rsplit('/').next(), Some("search" | "results")) && url.query_pairs().any(|(key, _)| matches!(key.as_ref(), "q" | "query" | "search_query" | "k" | "keyword"));
    if search_page {
        return true;
    }
    let host_path = format!("{host}{path}").to_lowercase();
    if !seen.to_lowercase().contains(&host_path) && !percent_decoded(seen).contains(&percent_decoded(&host_path)) {
        return false;
    }
    url.query_pairs().all(|(_, value)| {
        let id_like = (6..=64).contains(&value.len())
            && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && value.chars().any(|c| c.is_ascii_alphabetic())
            && value.chars().any(|c| c.is_ascii_digit());
        !id_like || seen.contains(value.as_ref())
    })
}

/// Error text for a URL the model made up (browser_open / fetch_url), or None when it may run.
/// Small models repeat a refused URL, so the real links of the same site are offered (not those
/// of open tabs: offering the song already playing made the model reopen it).
pub fn ungrounded(tool: &str, args: &Value, seen: &str) -> Option<String> {
    let url = arg(args, "url");
    if !matches!(tool, "browser_open" | "fetch_url" | "tab_open") || url.is_empty() || grounded_url(url, seen) {
        return None;
    }
    let wanted = host_of(url);
    let tab_line = Regex::new(r"^\*?\s*tab \d+:").expect("valid tab pattern");
    let mut real: Vec<String> = Vec::new();
    for found in seen.lines().filter(|l| !tab_line.is_match(l.trim_start())).flat_map(|l| url_pattern().find_iter(l).map(|m| m.as_str().to_string()).collect::<Vec<_>>()) {
        let candidate = found.trim_end_matches(['.', ',', ';', ':', '…']).to_string();
        let skip = candidate.contains("google.com/search") || found.ends_with('…') || candidate == url || real.contains(&candidate);
        if !skip && wanted.is_some() && host_of(&candidate) == wanted {
            real.push(candidate);
        }
        if real.len() >= 5 {
            break;
        }
    }
    let suggestion = if real.is_empty() {
        "Hãy tìm lại bằng web_search / browser_search, hoặc mở link trên trang bằng browser_open với index [i].".to_string()
    } else {
        format!("Các URL thật của trang này có trong kết quả (chọn một, chép nguyên văn):\n{}", real.iter().map(|r| format!("- {r}")).collect::<Vec<_>>().join("\n"))
    };
    Some(format!("URL {url} không có trong kết quả tra cứu hay lời người dùng (có vẻ là URL tự đoán hoặc lấy từ câu trả lời cũ) nên không mở. Đừng thử lại URL này. {suggestion}"))
}

/// The address the user gave in their message: a full URL first, else a bare domain.
pub fn supplied_url(text: &str) -> Option<String> {
    url_pattern()
        .find(text)
        .map(|m| m.as_str().trim_end_matches(['.', ',', ';', '!', '?']).to_string())
        .or_else(|| bare_addresses(text).into_iter().next().map(String::from))
}

/// Endings that make "name.ending" a domain when typed without https://. Endings that are more
/// often a file, a field or a version of something (rs, py, sh, md, pl, id, in, info, name) are
/// left out: those addresses need "www." or "https://".
const DOMAIN_ENDINGS: &[&str] = &[
    "com", "net", "org", "edu", "gov", "mil", "int", "biz", "io", "ai", "dev", "app", "co", "me", "tv", "gg", "xyz", "site", "online", "store", "shop", "blog", "news", "cloud", "tech", "wiki",
    "vn", "us", "uk", "eu", "de", "fr", "es", "it", "nl", "be", "ch", "at", "se", "no", "dk", "fi", "pt", "ie", "cz", "gr", "ru", "ua", "tr", "il", "jp", "kr", "cn", "tw", "hk", "sg", "th", "my", "ph", "au", "nz", "ca", "br", "mx",
];

/// Technologies written like a domain.
const NOT_DOMAINS: &[&str] = &["asp.net", "ado.net", "vb.net", "ml.net", "socket.io"];

/// Addresses written without a scheme ("vnexpress.net", "github.com/a/b"), as https:// URLs. Only
/// for the user's own words: a domain that merely occurs in a tool result is no link to open.
fn bare_addresses(text: &str) -> Vec<reqwest::Url> {
    let pattern = Regex::new(r#"([A-Za-z0-9][A-Za-z0-9-]*(?:\.[A-Za-z0-9-]+)+)(?::\d{1,5})?(?:[/?#][^\s<>()\[\]"'`*|]*)?"#).expect("valid domain pattern");
    let text = url_pattern().replace_all(text, " ");
    pattern
        .captures_iter(&text)
        .filter_map(|found| {
            let (whole, host) = (found.get(0)?, found[1].to_lowercase());
            // Part of an e-mail address, a file path, a call or a longer word.
            let before = text[..whole.start()].chars().next_back();
            let after = text[whole.end()..].chars().next();
            if before.is_some_and(|c| c.is_alphanumeric() || "@._-+/\\=&%$#~".contains(c)) || after.is_some_and(|c| c.is_alphanumeric() || "@_-+(\\=".contains(c)) {
                return None;
            }
            let ending = host.rsplit('.').next()?;
            let explicit = host.strip_prefix("www.").is_some_and(|rest| rest.contains('.')) && ending.len() >= 2 && ending.chars().all(|c| c.is_ascii_alphabetic());
            if NOT_DOMAINS.contains(&host.as_str()) || !(explicit || DOMAIN_ENDINGS.contains(&ending)) {
                return None;
            }
            reqwest::Url::parse(&format!("https://{}", whole.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?', '…']))).ok()
        })
        .collect()
}

/// The user typed this address without https:// in their message.
pub fn typed_by_user(raw: &str, question: &str) -> bool {
    crate::browser::normalize_url(raw).is_ok_and(|wanted| bare_addresses(question).contains(&wanted))
}

/// A page of a site open in the in-app browser, so about "the page" the user means ("có thông
/// tin gì trong trang này" with fcbayern.com/en open read https://fcbayern.com/ and was refused):
/// that site's home page or search page, or a path that appeared in the results. Invented deep
/// paths and other sites still fail.
pub fn related_to_open_page(url: &str, open: &[String], seen: &str) -> bool {
    let Some(host) = host_of(url) else { return false };
    open.iter().any(|page| host_of(page).as_deref() == Some(host.as_str()))
        && grounded_url(url, &format!("{seen}
{}", open.join("
")))
}

pub fn exact_url_seen(raw: &str, seen: &str) -> bool {
    let Ok(wanted) = reqwest::Url::parse(raw) else { return false };
    url_pattern().find_iter(seen).any(|found| {
        reqwest::Url::parse(found.as_str().trim_end_matches(['.', ',', ';', '!', '?']))
            .is_ok_and(|candidate| candidate == wanted)
    })
}

/// Links in the answer that no tool returned and the user did not write: the model made them up,
/// so the app flags them instead of letting a fake address look verified.
pub fn unverified_links(answer: &str, seen: &str) -> Vec<String> {
    let pattern = url_pattern();
    let urls = pattern.find_iter(answer).map(|m| m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?', '…']).to_string());
    unique(urls.filter(|url| !grounded_url(url, seen)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_domains_in_the_message_are_addresses() {
        for (message, url) in [
            ("mở trang vnexpress.net", "https://vnexpress.net/"),
            ("Mở VnExpress.net.", "https://vnexpress.net/"),
            ("vào www.vnexpress.net, đọc tin", "https://www.vnexpress.net/"),
            ("mở (vnexpress.net) nhé", "https://vnexpress.net/"),
            ("trang:tuoitre.com.vn?", "https://tuoitre.com.vn/"),
            ("xem github.com/a/b!", "https://github.com/a/b"),
            ("xem github.com/a/b/main.rs", "https://github.com/a/b/main.rs"),
            ("mở www.rust.rs", "https://www.rust.rs/"),
            ("gửi a@gmail.com rồi mở vnexpress.net", "https://vnexpress.net/"),
        ] {
            assert_eq!(supplied_url(message).as_deref(), Some(url), "{message}");
            assert!(typed_by_user(url, message), "{message}");
        }
        assert!(typed_by_user("vnexpress.net", "mở trang vnexpress.net"));
        // A full URL is kept as written.
        assert_eq!(supplied_url("vnexpress.net hay https://example.com").as_deref(), Some("https://example.com"));
    }

    #[test]
    fn files_versions_and_emails_are_not_addresses() {
        for message in [
            "sửa main.rs và app.py", "mở README.md", "chạy build.sh", "src/site.com", r"C:\web\site.com", "bản 1.2.3", "bản v2.0", "Node.js 20.1",
            "ASP.NET là gì", "gửi mail cho an@gmail.com", "gửi an.me+tin@mail.example.com", "gửi ten.co@gmail.com", "user.id", "gọi express.app()", "xong.Mở đi", "cửahàng.com",
        ] {
            assert_eq!(supplied_url(message), None, "{message}");
        }
    }

    #[test]
    fn only_the_typed_address_is_given() {
        let message = "mở trang vnexpress.net";
        for url in ["https://vnexpress.net/tin-bia-dat", "https://vnexpress.net/?id=1", "https://tuoitre.vn/", "https://vnexpress.net.example.com/", "https://m.vnexpress.net/", "http://vnexpress.net/", "https://vnexpress.net:8443/"] {
            assert!(!typed_by_user(url, message), "{url}");
        }
        assert!(!typed_by_user("https://github.com/a/c", "xem github.com/a/b"));
        assert!(!typed_by_user("https://b.com/", "xem https://a.com/x?u=b.com"));
    }
}
