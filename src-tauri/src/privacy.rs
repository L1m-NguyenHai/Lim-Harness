// Structured detectors adapted from Lim Harness commit d0970c8.
use regex::Regex;
use std::{collections::BTreeMap, sync::OnceLock};
use unicode_normalization::UnicodeNormalization;

/// Ordered by priority: when spans overlap, the merged span keeps the earliest kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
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
    Person,
    Location,
    Organization,
}
impl Kind {
    fn label(self) -> &'static str {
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
            Kind::Person => "PERSON",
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
impl RegexDetector {
    fn new() -> Self {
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
fn detectors() -> &'static [Box<dyn Detector>] {
    static DETECTORS: OnceLock<Vec<Box<dyn Detector>>> = OnceLock::new();
    DETECTORS.get_or_init(|| vec![Box::new(RegexDetector::new())])
}
fn merged(mut spans: Vec<Span>) -> Vec<Span> {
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

/// Produces the exact outgoing text for one approved cloud turn.
pub(crate) fn prepare(text: &str) -> Result<(String, Vec<Span>), String> {
    let text = text.trim();
    if text.is_empty() || text.len() > 8000 {
        return Err("Tin nhắn ChatGPT cần từ 1 đến 8.000 byte UTF-8.".into());
    }
    let text: String = text.nfc().collect();
    let spans: Vec<Span> = detectors().iter().flat_map(|detector| detector.detect(&text)).collect();
    if spans
        .iter()
        .any(|span| matches!(span.kind, Kind::Secret | Kind::Password))
    {
        return Err(
            "Phát hiện khóa hoặc mật khẩu. Hãy xóa thông tin này trước khi gửi tới ChatGPT.".into(),
        );
    }
    Ok((text, spans))
}

pub(crate) fn redact(text: &str, spans: Vec<Span>) -> String {
    let mut labels = BTreeMap::new();
    let mut output = String::new();
    let mut cursor = 0;
    for span in merged(spans) {
        output.push_str(&text[cursor..span.start]);
        let next = labels.len() + 1;
        let index = labels
            .entry((span.kind, &text[span.start..span.end]))
            .or_insert(next);
        output.push_str(&format!("[{}_{index}]", span.kind.label()));
        cursor = span.end;
    }
    output.push_str(&text[cursor..]);
    output
}

#[cfg(test)]
pub(crate) fn cloud_preview(text: &str) -> Result<String, String> {
    let (text, spans) = prepare(text)?;
    Ok(redact(&text, spans))
}

#[cfg(test)]
pub(crate) fn approved_payload(text: &str, approved: &str) -> Result<String, String> {
    let preview = cloud_preview(text)?;
    if preview != approved {
        return Err("Nội dung đã thay đổi. Hãy xem lại trước khi gửi tới ChatGPT.".into());
    }
    Ok(preview)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_requires_the_exact_redacted_preview() {
        let raw = "Gửi cho person@example.com, sau đó nhắc lại person@example.com.";
        let preview = "Gửi cho [EMAIL_1], sau đó nhắc lại [EMAIL_1].";
        assert_eq!(approved_payload(raw, preview).unwrap(), preview);
        assert!(approved_payload(raw, raw).is_err());
        assert!(approved_payload("Tin khác", preview).is_err());
        assert!(cloud_preview("mật khẩu: fictional-pass").is_err());
        assert!(cloud_preview("sk-ant-abcdefghijklmnopqrstuvwxyz").is_err());
        assert_eq!(cloud_preview("Gọi 0912 345 678").unwrap(), "Gọi [PHONE_1]");
    }
}
