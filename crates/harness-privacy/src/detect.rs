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
    luhn: bool,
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
        let table: [(Kind, &str, bool); 11] = [
            (
                Kind::Secret,
                r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z)",
                false,
            ),
            (
                Kind::Secret,
                r"\b(?:sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|hf_[A-Za-z0-9]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|AIza[0-9A-Za-z_-]{30,}|eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,})",
                false,
            ),
            (
                Kind::Password,
                r#"(?i)\b(?:password|passwd|pwd|mật khẩu|mat khau|api[_ -]?key|access[_ -]?token|(?:discord\s+)?bot[_ -]?token|client[_ -]?secret)\s*(?:là|la|is|:|=)\s*["'`]?([^\s"'`]{4,})"#,
                false,
            ),
            (
                Kind::Email,
                r"[\p{L}\p{N}._%+-]+@[\p{L}\p{N}-]+(?:\.[\p{L}\p{N}-]+)+",
                false,
            ),
            (Kind::Card, r"\d(?:[ -]?\d){12,18}", true),
            (Kind::Cccd, r"0\d{11}", false),
            (
                Kind::Cccd,
                r"(?i)\b(?:cccd|cmnd|căn cước|can cuoc|chứng minh(?: nhân dân| thư)?)\D{0,20}(\d{12}|\d{9})",
                false,
            ),
            (
                Kind::Phone,
                r"(?:\+84|84|0)[ .-]?(?:[35789](?:[ .-]?\d){8}|2(?:[ .-]?\d){9})",
                false,
            ),
            (
                Kind::Bank,
                r"(?i)\b(?:stk|số tk|so tk|số tài khoản|so tai khoan|tài khoản(?: số)?|tai khoan(?: so)?|account(?: number| no\.?)?)\D{0,12}(\d(?:[ .-]?\d){5,22})",
                false,
            ),
            (
                Kind::Plate,
                r"\b\d{2}[A-Z]\d?(?:[- ]?\d{3}\.\d{2}|-\d{4,5})\b",
                false,
            ),
            (
                Kind::Dob,
                r"(?i)\b(?:ngày sinh|sinh ngày|ngay sinh|sinh ngay|dob|date of birth)\b\D{0,8}(\d{1,2}[/.-]\d{1,2}[/.-]\d{4})",
                false,
            ),
        ];
        Self {
            rules: table
                .into_iter()
                .map(|(kind, pattern, luhn)| Rule {
                    kind,
                    pattern: Regex::new(pattern).expect("valid privacy pattern"),
                    luhn,
                })
                .collect(),
        }
    }
}
impl Detector for RegexDetector {
    fn detect(&self, text: &str) -> Vec<Span> {
        let mut spans = Vec::new();
        for rule in &self.rules {
            for captures in rule.pattern.captures_iter(text) {
                let found = captures.get(1).or_else(|| captures.get(0)).unwrap();
                if digit_bounded(text, found.start(), found.end())
                    && (!rule.luhn || luhn(found.as_str()))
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
/// The regex crate has no lookaround, so a number must not continue past either end here.
fn digit_bounded(text: &str, start: usize, end: usize) -> bool {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let value = &text[start..end];
    !(digit(value.chars().next()) && digit(text[..start].chars().next_back())
        || digit(value.chars().next_back()) && digit(text[end..].chars().next()))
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
        assert_eq!(kinds("key sk-ant-abcdefghijklmnopqrstuvwxyz")[0].0, Kind::Secret);
        assert_eq!(kinds("CCCD 012345678901")[0].0, Kind::Cccd);
        assert!(kinds("mã đơn 10123456789012345").is_empty(), "long numbers are not phones");
        assert_eq!(Kind::from_label("PERSON"), Some(Kind::Person));
    }
}
