// Structured detectors adapted from Lim Harness commit d0970c8 (moved from src-tauri/src/privacy.rs).
use regex::Regex;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

/// Ordered by priority: when spans overlap, the merged span keeps the earliest kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Secret,
    Password,
    Email,
    Card,
    Cccd,
    Phone,
    Bank,
    Plate,
    Dob,
    Url,
    Id,
    Network,
    Username,
    Person,
    Address,
    Location,
    Organization,
}
impl Kind {
    pub const ALL: [Kind; 17] = [
        Kind::Secret,
        Kind::Password,
        Kind::Email,
        Kind::Card,
        Kind::Cccd,
        Kind::Phone,
        Kind::Bank,
        Kind::Plate,
        Kind::Dob,
        Kind::Url,
        Kind::Id,
        Kind::Network,
        Kind::Username,
        Kind::Person,
        Kind::Address,
        Kind::Location,
        Kind::Organization,
    ];
    /// Values that must never leave the machine, not even masked inside the user's own message.
    pub fn is_secret(self) -> bool {
        matches!(self, Kind::Secret | Kind::Password)
    }
    pub fn from_label(label: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.label() == label)
    }
    pub fn label(self) -> &'static str {
        match self {
            Kind::Secret => "SECRET",
            Kind::Password => "PASSWORD",
            Kind::Email => "EMAIL",
            Kind::Card => "CARD",
            Kind::Cccd => "CCCD",
            Kind::Phone => "PHONE",
            Kind::Bank => "BANK",
            Kind::Plate => "PLATE",
            Kind::Dob => "DOB",
            Kind::Url => "URL",
            Kind::Id => "ID",
            Kind::Network => "NETWORK",
            Kind::Username => "USERNAME",
            Kind::Person => "PERSON",
            Kind::Address => "ADDRESS",
            Kind::Location => "LOCATION",
            Kind::Organization => "ORGANIZATION",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}
/// One source of findings. Byte offsets refer to the NFC text passed in.
pub trait Detector: Send + Sync {
    fn detect(&self, text: &str) -> Vec<Span>;
}

struct Rule {
    kind: Kind,
    pattern: Regex,
    /// A match counts only when this accepts the value.
    check: fn(&str) -> bool,
}
/// Structured values. A rule's capture group 1, when present, is the value after a cue word.
pub struct RegexDetector {
    rules: Vec<Rule>,
}
impl Default for RegexDetector {
    fn default() -> Self {
        Self::new()
    }
}
impl RegexDetector {
    pub fn new() -> Self {
        let table: [(Kind, &str, fn(&str) -> bool); 16] = [
            (
                Kind::Secret,
                r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z)",
                any,
            ),
            (
                Kind::Secret,
                r"\b(?:sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|hf_[A-Za-z0-9]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|AIza[0-9A-Za-z_-]{30,}|eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,})",
                any,
            ),
            (
                Kind::Password,
                // The name may be part of a longer one (`DB_PASSWORD=`) or quoted (`"password": "…"`).
                r#"(?i)(?:password|passwd|pwd|mật khẩu|mat khau|api[_ -]?key|access[_ -]?(?:token|key)|bot[_ -]?token|client[_ -]?secret|secret[_ -]?key)["'`]?\s*(?:(?:là|la|is)\s*[:=]?|[:=])\s*["'`]?([^\s"'`]{4,})"#,
                any,
            ),
            // "mật khẩu wifi nhà tôi là …": words in between, so the value must look like a password.
            (
                Kind::Password,
                r#"(?i)(?:password|passwd|mật khẩu|mat khau|api[_ -]?key)[ \t][^\n.,;:=?!"'`]{1,40}?(?:[ \t](?:là|la|is)[ \t]*[:=]?|[:=])[ \t]*["'`]?([^\s"'`]{6,})"#,
                passwordlike,
            ),
            (
                Kind::Email,
                r"[\p{L}\p{N}._%+-]+@[\p{L}\p{N}-]+(?:\.[\p{L}\p{N}-]+)+",
                any,
            ),
            (Kind::Card, r"\d(?:[ -]?\d){12,18}", luhn),
            (Kind::Cccd, r"0\d{11}", any),
            (
                Kind::Cccd,
                r"(?i)\b(?:cccd|cmnd|căn cước|can cuoc|chứng minh(?: nhân dân| thư)?)\D{0,20}(\d{12}|\d{9})",
                any,
            ),
            (
                Kind::Phone,
                r"(?:\+84|84|0)[ .-]?(?:[35789](?:[ .-]?\d){8}|2(?:[ .-]?\d){9})",
                any,
            ),
            (
                Kind::Bank,
                r"(?i)\b(?:stk|số tk|so tk|số tài khoản|so tai khoan|tài khoản(?: số)?|tai khoan(?: so)?|account(?: number| no\.?)?)\D{0,12}(\d(?:[ .-]?\d){5,22})",
                any,
            ),
            (
                Kind::Plate,
                r"\b\d{2}[A-Z]\d?(?:[- ]?\d{3}\.\d{2}|-\d{4,5})\b",
                any,
            ),
            (
                Kind::Dob,
                r"(?i)\b(?:ngày sinh|sinh ngày|ngay sinh|sinh ngay|dob|date of birth)\b\D{0,8}(\d{1,2}[/.-]\d{1,2}[/.-]\d{4})",
                any,
            ),
            // Vietnamese street addresses: the house number with its alley ("số 12 ngõ 34", "45/6
            // hẻm 7", then the street when named), or "số 5 đường Lê Lợi". NER finds the street
            // name but missed the numbers (canary evaluation, docs/leak-eval.md).
            (
                Kind::Address,
                r"(?:\b(?i:số nhà|so nha|số|so)\s+)?(?:\d+[A-Za-z]?(?:/\d+[A-Za-z]?)*\s*,?\s*)?\b(?i:ngõ|ngách|hẻm|kiệt|ngo|ngach|hem|kiet)\s+\d+[A-Za-z]?(?:/\d+[A-Za-z]?)*(?:\s*,?\s*(?i:phố|đường|pho|duong)\s+\p{Lu}\p{Ll}*(?:\s\p{Lu}\p{Ll}*){0,3})?",
                any,
            ),
            (
                Kind::Address,
                r"\b(?i:số nhà|so nha|số|so)\s+\d+[A-Za-z]?(?:/\d+[A-Za-z]?)*\s*,?\s*(?i:phố|đường|pho|duong)\s+\p{Lu}\p{Ll}*(?:\s\p{Lu}\p{Ll}*){0,3}",
                any,
            ),
            // IPv4: internal addresses always; any other only after a cue word ("IP nhà tôi là …"),
            // so "8.8.8.8 là gì" stays a question about a public server.
            (Kind::Network, r"\b(\d{1,3}(?:\.\d{1,3}){3})\b", internal_ip),
            (Kind::Network, r"(?i)\b(?:ip|ipv4|địa chỉ ip|dia chi ip)\b\D{0,20}(\d{1,3}(?:\.\d{1,3}){3})\b", public_ip),
        ];
        Self {
            rules: table
                .into_iter()
                .map(|(kind, pattern, check)| Rule {
                    kind,
                    pattern: Regex::new(pattern).expect("valid privacy pattern"),
                    check,
                })
                .collect(),
        }
    }
}
impl Detector for RegexDetector {
    fn detect(&self, text: &str) -> Vec<Span> {
        let mut spans = Vec::new();
        let ids = identifiers(text);
        for rule in &self.rules {
            for captures in rule.pattern.captures_iter(text) {
                let found = captures.get(1).or_else(|| captures.get(0)).unwrap();
                if digit_bounded(text, found.start(), found.end())
                    && (rule.kind.is_secret() || !ids.iter().any(|id| found.start() < id.end && id.start < found.end()))
                    && (rule.check)(found.as_str())
                {
                    spans.push(Span {
                        kind: rule.kind,
                        start: found.start(),
                        end: found.end(),
                    });
                }
            }
        }
        spans
    }
}
/// The regex crate has no lookaround, so a number must not continue past either end here: not
/// into another digit, and not into an ASCII letter, as in a hex hash (`a827-4387-9728-73e9`).
fn digit_bounded(text: &str, start: usize, end: usize) -> bool {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let glued = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    let value = &text[start..end];
    !(digit(value.chars().next()) && glued(text[..start].chars().next_back())
        || digit(value.chars().next_back()) && glued(text[end..].chars().next()))
}

/// UUIDs in the text (record ids, session ids). Their digit runs can look like a phone, card or
/// CCCD number; masking them breaks the id (`memory_read` over MCP got `…-[CARD_1]e99…`).
fn identifiers(text: &str) -> Vec<std::ops::Range<usize>> {
    static UUID: OnceLock<Regex> = OnceLock::new();
    UUID.get_or_init(|| {
        Regex::new(r"\b[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}\b").expect("valid uuid pattern")
    })
    .find_iter(text)
    .map(|m| m.range())
    .collect()
}
fn any(_: &str) -> bool {
    true
}
/// Letters mixed with digits, and not the name of an algorithm ("… hashing is argon2id").
fn passwordlike(value: &str) -> bool {
    let lower = value.to_lowercase();
    value.chars().any(char::is_alphabetic)
        && value.chars().any(|c| c.is_ascii_digit())
        && !["sha", "argon", "md5", "base64", "bcrypt", "scrypt", "pbkdf2", "aes", "http"].iter().any(|name| lower.starts_with(name))
}

fn octets(value: &str) -> Option<[u8; 4]> {
    let parts: Vec<u8> = value.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// Private, shared (CGNAT) and link-local IPv4: an address inside someone's network.
pub(crate) fn internal_ip(value: &str) -> bool {
    matches!(octets(value), Some([10, ..] | [192, 168, ..] | [169, 254, ..]))
        || matches!(octets(value), Some([172, b, ..]) if (16..32).contains(&b))
        || matches!(octets(value), Some([100, b, ..]) if (64..128).contains(&b))
}

/// Any IPv4 a person could be reached at: not loopback, unspecified or broadcast.
fn public_ip(value: &str) -> bool {
    matches!(octets(value), Some(o) if o[0] != 127 && o != [0; 4] && o != [255; 4])
}

fn luhn(value: &str) -> bool {
    let mut sum = 0;
    for (index, digit) in value
        .chars()
        .rev()
        .filter_map(|c| c.to_digit(10))
        .enumerate()
    {
        sum += match (index % 2 == 1, digit * 2) {
            (true, doubled) if doubled > 9 => doubled - 9,
            (true, doubled) => doubled,
            (false, _) => digit,
        };
    }
    sum % 10 == 0
}
/// The structured (regex) findings in `text`; always on.
pub fn structured(text: &str) -> Vec<Span> {
    static DETECTOR: OnceLock<RegexDetector> = OnceLock::new();
    DETECTOR.get_or_init(RegexDetector::new).detect(text)
}
/// NFC, so byte offsets from every detector refer to the same text.
pub fn normalize(text: &str) -> String {
    text.nfc().collect()
}
/// Overlapping spans become one; the merged span keeps the higher-priority kind.
pub fn merged(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_by_key(|s| (s.start, s.end));
    let mut result: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        match result.last_mut() {
            Some(last) if span.start < last.end => {
                last.end = last.end.max(span.end);
                last.kind = last.kind.min(span.kind);
            }
            _ => result.push(span),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(Kind, String)> {
        merged(structured(text)).into_iter().map(|s| (s.kind, text[s.start..s.end].to_string())).collect()
    }

    #[test]
    fn finds_structured_values_and_respects_digit_bounds() {
        assert_eq!(kinds("Gọi 0912 345 678"), [(Kind::Phone, "0912 345 678".into())]);
        assert_eq!(kinds("mail an@example.test"), [(Kind::Email, "an@example.test".into())]);
        assert_eq!(kinds("mật khẩu: fictional-pass"), [(Kind::Password, "fictional-pass".into())]);
        for (text, value) in [
            ("mật khẩu là: abc12345", "abc12345"),
            ("mật khẩu facebook của tôi là Abc@12345", "Abc@12345"),
            ("mat khau wifi nha minh: hoa2024xyz", "hoa2024xyz"),
            (r#"{"password": "hunter22"}"#, "hunter22"),
            ("DB_PASSWORD=s3cretvalue", "s3cretvalue"),
            ("export MY_API_KEY=abcd-efgh", "abcd-efgh"),
            ("AWS_SECRET_ACCESS_KEY = wJalrXUtnFEMI", "wJalrXUtnFEMI"),
        ] {
            assert_eq!(kinds(text), [(Kind::Password, value.into())], "{text}");
        }
        for text in ["mật khẩu của trang này là gì vậy", "mật khẩu nên dài tối thiểu là 12 ký tự", "password hashing here is argon2id", "đổi mật khẩu facebook như thế nào"] {
            assert!(kinds(text).is_empty(), "{text}");
        }
        assert_eq!(kinds("key sk-ant-abcdefghijklmnopqrstuvwxyz")[0].0, Kind::Secret);
        assert_eq!(kinds("CCCD 012345678901")[0].0, Kind::Cccd);
        assert!(kinds("mã đơn 10123456789012345").is_empty(), "long numbers are not phones");
        assert_eq!(Kind::from_label("PERSON"), Some(Kind::Person));
    }

    #[test]
    fn ids_and_hashes_are_not_numbers() {
        // Real cases from 20 000 random record ids, each once masked as card, phone or CCCD.
        for id in ["6fe83a43-a827-4387-9728-73e99349cb18", "58c5c9cd-ace9-4946-9941-0920b21cb4fc",
            "242ec8bf-24da-4640-b4e6-097831335975", "b5299dd0-7923-4862-9bd7-f957595a91a8",
            "07381976-14f3-4810-9f51-645c693ee3c0"] {
            assert!(kinds(&format!("(id: {id})")).is_empty(), "{id}");
        }
        assert!(kinds("commit a0912345678f").is_empty(), "hex hash");
        // A real number next to an id is still found.
        assert_eq!(kinds("id 07381976-14f3-4810-9f51-645c693ee3c0, gọi 0912 345 678"), [(Kind::Phone, "0912 345 678".into())]);
        for _ in 0..20_000 {
            let id = uuid_like();
            assert!(kinds(&id).is_empty(), "{id}");
        }
    }

    /// A random v4-shaped UUID without a uuid dependency.
    fn uuid_like() -> String {
        use std::hash::{BuildHasher, RandomState};
        let hex: String = (0..4).map(|i| format!("{:016x}", RandomState::new().hash_one(i))).collect();
        format!("{}-{}-4{}-a{}-{}", &hex[0..8], &hex[8..12], &hex[13..16], &hex[17..20], &hex[20..32])
    }

    #[test]
    fn finds_house_numbers_and_alleys() {
        assert_eq!(kinds("Tôi ở số 12 ngõ 34 phố Kim Mã, Ba Đình."), [(Kind::Address, "số 12 ngõ 34 phố Kim Mã".into())]);
        assert_eq!(kinds("nhà 45/6 hẻm 7 Lê Lợi"), [(Kind::Address, "45/6 hẻm 7".into())]);
        assert_eq!(kinds("Số 5 đường Lê Lợi, quận 1"), [(Kind::Address, "Số 5 đường Lê Lợi".into())]);
        assert_eq!(kinds("ngách 2/14 ngõ Thái Hà")[0], (Kind::Address, "ngách 2/14".into()));
        assert!(kinds("Phố cổ có 36 phố phường").is_empty());
        assert!(kinds("Đọc số 5 trong sách").is_empty());
    }

    #[test]
    fn internal_ips_always_public_ones_after_a_cue() {
        assert_eq!(kinds("máy chủ 10.13.37.42 không vào được"), [(Kind::Network, "10.13.37.42".into())]);
        assert_eq!(kinds("router 192.168.1.1")[0].0, Kind::Network);
        assert_eq!(kinds("IP nhà tôi là 113.161.4.20"), [(Kind::Network, "113.161.4.20".into())]);
        assert!(kinds("8.8.8.8 là gì").is_empty());
        assert!(kinds("chạy ở 127.0.0.1:11434").is_empty());
        assert!(kinds("phiên bản 1.2.3.4").is_empty());
        assert!(kinds("10.300.1.1").is_empty(), "not an address");
    }
}
