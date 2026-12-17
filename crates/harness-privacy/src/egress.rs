//! What leaves the machine outside a model request: a search query, an address to open, a
//! plugin's HTTP request. A model request is masked (shield.rs) and its answer restored; a search
//! engine or a website needs the real text, so here a finding stops the request instead.
//!
//! Only structured values (detect.rs) count, plus the values masked earlier in the same chat
//! (`Shield::known`): names in a query are usually what the person is looking for, so NER is
//! not run here.
use crate::detect::{normalize, structured, Kind};
use std::collections::BTreeSet;

/// Kinds of structured values in `text`. An internal IP on its own does not count: people look
/// up their router's page ("192.168.1.1"), and it says little outside that network.
pub fn kinds(text: &str) -> BTreeSet<Kind> {
    let text = normalize(text);
    structured(&text)
        .into_iter()
        .filter(|span| !(span.kind == Kind::Network && crate::detect::internal_ip(&text[span.start..span.end])))
        .map(|span| span.kind)
        .collect()
}

/// Kinds of structured values in a URL, as the server reads it: user info, query and fragment
/// decoded and checked in full. In the path, long digit runs are mostly ids (posts, videos), so
/// numbers that only look like a card, CCCD or plate are not counted there.
pub fn url_kinds(url: &str) -> BTreeSet<Kind> {
    let (user, path, rest) = url_parts(url);
    let mut found = kinds(&decode(&user));
    found.extend(kinds(&decode(&rest)));
    found.extend(kinds(&decode(&path)).into_iter().filter(|kind| !matches!(kind, Kind::Card | Kind::Cccd | Kind::Plate)));
    found
}

/// The URL text a server sees, decoded: for checking known values.
pub fn url_text(url: &str) -> String {
    let (user, path, rest) = url_parts(url);
    decode(&format!("{user} {path} {rest}"))
}

/// "EMAIL, PHONE".
pub fn describe(kinds: &BTreeSet<Kind>) -> String {
    kinds.iter().map(|kind| kind.label()).collect::<Vec<_>>().join(", ")
}

/// (user info, path, query and fragment) of an absolute URL; a bare text is all "rest".
fn url_parts(url: &str) -> (String, String, String) {
    let Some((_, after)) = url.split_once("://") else {
        return (String::new(), String::new(), url.to_string());
    };
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let (authority, tail) = after.split_at(end);
    let user = authority.rsplit_once('@').map(|(user, _)| user.to_string()).unwrap_or_default();
    let split = tail.find(['?', '#']).unwrap_or(tail.len());
    let (path, rest) = tail.split_at(split);
    (user, path.to_string(), rest.to_string())
}

/// Percent-decoding, twice (values are often encoded again inside a redirect parameter), with
/// `+` as a space; query separators become spaces so values do not run together. `/` stays:
/// it is part of dates ("ngày sinh 12/03/1990"), and no other kind is matched across it.
fn decode(text: &str) -> String {
    let once = |text: &str| {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(high), Some(low)) => {
                        out.push(high << 4 | low);
                        i += 3;
                        continue;
                    }
                    _ => out.push(b'%'),
                },
                b'+' => out.push(b' '),
                byte => out.push(byte),
            }
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    fn hex(byte: u8) -> Option<u8> {
        (byte as char).to_digit(16).map(|d| d as u8)
    }
    let decoded = once(&once(text));
    decoded.chars().map(|c| if matches!(c, '&' | '=' | '?' | '#' | ';') { ' ' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(found: BTreeSet<Kind>) -> String {
        describe(&found)
    }

    #[test]
    fn finds_values_in_a_query() {
        assert_eq!(labels(kinds("số 0912 345 678 của ai")), "PHONE");
        assert_eq!(labels(kinds("lan.nguyen@example.test có bị lộ không")), "EMAIL");
        assert_eq!(labels(kinds("giá vàng hôm nay")), "");
        assert_eq!(labels(kinds("Sơn Tùng M-TP ra bài mới")), "", "names are what people search for");
        assert_eq!(labels(kinds("192.168.1.1 đăng nhập router")), "");
        assert_eq!(labels(kinds("IP nhà tôi là 113.161.4.20 có bị lộ không")), "NETWORK");
        assert_eq!(labels(kinds("ship tới số 12 ngõ 34 phố Kim Mã")), "ADDRESS");
    }

    #[test]
    fn decodes_urls_before_looking() {
        assert_eq!(labels(url_kinds("https://x.test/search?q=lan.nguyen%40example.test")), "EMAIL");
        assert_eq!(labels(url_kinds("https://x.test/?u=https%3A%2F%2Fy.test%2F%3Fp%3D0912345678")), "PHONE");
        assert_eq!(labels(url_kinds("https://x.test/a?phone=0912+345+678")), "PHONE");
        assert_eq!(labels(url_kinds("https://user%40mail.test@x.test/")), "EMAIL");
        assert_eq!(labels(url_kinds("https://x.test/users/lan%40example.test")), "EMAIL");
        // Found by the canary evaluation: a date of birth typed into a search box.
        assert_eq!(labels(url_kinds("https://x.test/?q=ng%C3%A0y%20sinh%3A%2012%2F03%2F1990")), "DOB");
    }

    #[test]
    fn ids_in_a_path_are_not_cards() {
        // A tweet id that passes the Luhn check, and a CCCD-shaped id in a path.
        let id = "1234567812345670";
        assert_eq!(labels(kinds(id)), "CARD");
        assert_eq!(labels(url_kinds(&format!("https://x.test/status/{id}"))), "");
        assert_eq!(labels(url_kinds("https://x.test/p/012345678901")), "");
        assert_eq!(labels(url_kinds(&format!("https://x.test/pay?card={id}"))), "CARD");
        assert_eq!(labels(url_kinds("https://vnexpress.net/gia-vang-4812345.html")), "");
    }

    #[test]
    fn broken_escapes_stay_text() {
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz%4"), "%zz%4");
        assert_eq!(decode("%E1%BA%A1%"), "ạ%");
        assert_eq!(decode("%é1"), "%é1");
        assert!(url_text("https://x.test/a?q=L%C3%AA%20V%C4%83n").contains("Lê Văn"));
    }
}
