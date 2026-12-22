//! Reversible masking. Values become `[KIND_n]` before text leaves the machine, and the
//! answer is restored here. The table lives only in memory, per session.
use crate::detect::{merged, Kind, Span};
use regex::Regex;
use std::{collections::HashMap, sync::OnceLock};

#[derive(Clone, Default)]
pub struct Masker {
    forward: HashMap<(Kind, String), String>,
    back: HashMap<String, String>,
    next: HashMap<Kind, usize>,
}

impl Masker {
    /// Replaces each span with its placeholder. The same value always gets the same
    /// placeholder in this session, so the online model can still tell people apart.
    pub fn mask(&mut self, text: &str, spans: Vec<Span>) -> String {
        let mut output = String::with_capacity(text.len());
        let mut cursor = 0;
        for span in merged(spans) {
            if span.start < cursor || span.end > text.len() || !text.is_char_boundary(span.start) || !text.is_char_boundary(span.end) {
                continue;
            }
            output.push_str(&text[cursor..span.start]);
            output.push_str(&self.placeholder(span.kind, &text[span.start..span.end]));
            cursor = span.end;
        }
        output.push_str(&text[cursor..]);
        output
    }

    fn placeholder(&mut self, kind: Kind, value: &str) -> String {
        if let Some(found) = self.forward.get(&(kind, value.to_string())) {
            return found.clone();
        }
        let next = self.next.entry(kind).or_insert(0);
        *next += 1;
        let label = format!("[{}_{next}]", kind.label());
        self.forward.insert((kind, value.to_string()), label.clone());
        self.back.insert(label.clone(), value.to_string());
        label
    }

    /// Puts the real values back. Unknown placeholders stay as they are.
    pub fn unmask(&self, text: &str) -> String {
        if self.back.is_empty() || !text.contains('[') {
            return text.to_string();
        }
        placeholder_pattern()
            .replace_all(text, |captures: &regex::Captures| {
                self.back.get(&captures[0]).cloned().unwrap_or_else(|| captures[0].to_string())
            })
            .into_owned()
    }

    /// The placeholders in `text` with the values they stand for. A key or password is left
    /// empty: the caller may store this.
    pub fn values_in(&self, text: &str) -> Vec<(String, String)> {
        placeholder_pattern()
            .find_iter(text)
            .filter_map(|found| {
                let value = self.back.get(found.as_str())?;
                let kind = found.as_str()[1..].rsplit_once('_').and_then(|(label, _)| Kind::from_label(label));
                let secret = kind.map_or(true, Kind::is_secret);
                Some((found.as_str().to_string(), if secret { String::new() } else { value.clone() }))
            })
            .collect()
    }

    /// Kinds of the values masked in this session that `text` contains (case and accents as
    /// written after NFC; values shorter than 3 characters are ignored).
    pub fn found_in(&self, text: &str) -> Vec<Kind> {
        let text = text.to_lowercase();
        let mut kinds: Vec<Kind> = self
            .forward
            .keys()
            .filter(|(_, value)| value.chars().count() >= 3 && text.contains(&value.to_lowercase()))
            .map(|(kind, _)| *kind)
            .collect();
        kinds.sort();
        kinds.dedup();
        kinds
    }

    /// Number of distinct values masked so far in this session.
    pub fn len(&self) -> usize {
        self.back.len()
    }

    pub fn is_empty(&self) -> bool {
        self.back.is_empty()
    }
}

fn placeholder_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"\[[A-Z]+_\d+\]").unwrap())
}

/// Restores a streamed answer. A placeholder can be split across chunks (`[PER` + `SON_1]`),
/// so a tail that could still become one is held until the next chunk.
#[derive(Default)]
pub struct Restorer {
    pending: String,
}

impl Restorer {
    pub fn push(&mut self, masker: &Masker, chunk: &str) -> String {
        self.pending.push_str(chunk);
        let hold = self
            .pending
            .rfind('[')
            .filter(|&at| {
                let tail = &self.pending[at + 1..];
                tail.len() < 24 && tail.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            })
            .unwrap_or(self.pending.len());
        let ready: String = self.pending.drain(..hold).collect();
        masker.unmask(&ready)
    }

    /// The held tail, at the end of the answer.
    pub fn finish(&mut self, masker: &Masker) -> String {
        masker.unmask(&std::mem::take(&mut self.pending))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::structured;

    fn span(kind: Kind, text: &str, value: &str) -> Span {
        let start = text.find(value).unwrap();
        Span { kind, start, end: start + value.len() }
    }

    #[test]
    fn same_value_keeps_its_placeholder_across_turns_and_is_restored() {
        let mut masker = Masker::default();
        let first = "Ở Hội An, mail bình@example.test";
        let mut spans = structured(first);
        spans.push(span(Kind::Location, first, "Hội An"));
        assert_eq!(masker.mask(first, spans), "Ở [LOCATION_1], mail [EMAIL_1]");
        let second = "Nhắc bình@example.test về Đà Nẵng";
        let mut spans = structured(second);
        spans.push(span(Kind::Location, second, "Đà Nẵng"));
        assert_eq!(masker.mask(second, spans), "Nhắc [EMAIL_1] về [LOCATION_2]");
        assert_eq!(masker.unmask("Đã gửi [EMAIL_1] lịch ở [LOCATION_2], [PERSON_9] chưa rõ."), "Đã gửi bình@example.test lịch ở Đà Nẵng, [PERSON_9] chưa rõ.");
        assert_eq!(masker.len(), 3);
    }

    #[test]
    fn streamed_placeholders_split_across_chunks_are_restored() {
        let mut masker = Masker::default();
        let text = "Liên hệ an@example.test";
        masker.mask(text, structured(text));
        let mut restorer = Restorer::default();
        let mut out = String::new();
        for chunk in ["Đã gửi tới [EM", "AIL", "_1] và [", "ghi chú] xong [EMA"] {
            out.push_str(&restorer.push(&masker, chunk));
        }
        out.push_str(&restorer.finish(&masker));
        assert_eq!(out, "Đã gửi tới an@example.test và [ghi chú] xong [EMA");
    }
}
