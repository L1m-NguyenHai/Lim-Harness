//! Word matching shared by recall, vault search and the check that an update is about its note.
//! Parts of words used to count, so "tớ" found "tóm" and almost any question found any note.
use crate::memory::normalize;
use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;

/// Words that say nothing about the subject. A word typed without accents is compared with the
/// list without accents: "toi" is "tôi".
const COMMON: &str = "tôi tớ mình tao em anh chị bạn cậu ta chúng nó họ ai gì nào sao đâu mấy bao nhiêu là có không chưa đã đang sẽ rồi \
được bị cho của và với thì mà nhưng hay hoặc nếu khi này kia đó đây ấy một các những mọi mỗi cái để ở về từ đến trong trên dưới ra vào \
lên xuống đi lại nữa cũng vẫn chỉ rất quá lắm hơn nhất như thế vậy nhé nha ạ à ơi dạ giúp hãy xin hộ giùm dùm nhỉ hả bằng theo tại vì \
nên phải cần muốn do \
the an and or for with this that these those is are am was were be been to of in on at by from it its my me you your we our he she they \
what who how when where which why do does did can could will would should please not no have has had as if so";

#[derive(PartialEq, Eq, Hash)]
struct Word {
    folded: String,
    /// The letters and accents in a fixed order ("hoà" is "hòa"); empty for a word without accents.
    accents: String,
}

fn split(text: &str) -> impl Iterator<Item = Word> {
    text.nfkc()
        .collect::<String>()
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|word| {
            let folded = normalize(word);
            let mut accents: Vec<char> = if folded == word { vec![] } else { word.nfd().collect() };
            accents.sort_unstable();
            Word { folded, accents: accents.into_iter().collect() }
        })
        .collect::<Vec<_>>()
        .into_iter()
}

impl Word {
    /// Accents tell words apart ("trà", "trả") unless one side was typed without them.
    fn same(&self, other: &Word) -> bool {
        self.folded == other.folded && (self.accents.is_empty() || other.accents.is_empty() || self.accents == other.accents)
    }
    fn found_in(&self, other: &Word) -> bool {
        self.same(other)
            // Chinese or Japanese text has no spaces between words.
            || (!self.folded.is_ascii() && other.folded.contains(&self.folded))
            // "model" finds "models", "postgres" finds "postgresql".
            || (self.folded.len() >= 4 && self.accents.is_empty() && other.accents.is_empty() && other.folded.starts_with(&self.folded))
    }
}

/// The words of a question that can name a subject, at most 32.
pub struct Query(Vec<Word>);
impl Query {
    pub fn new(text: &str) -> Self {
        thread_local!(static STOP: Vec<Word> = split(COMMON).collect());
        STOP.with(|stop| {
            let mut words: Vec<Word> = Vec::new();
            for word in split(text) {
                if word.folded.len() >= 2 && !stop.iter().any(|s| word.same(s)) && !words.contains(&word) {
                    words.push(word);
                }
                if words.len() == 32 {
                    break;
                }
            }
            Self(words)
        })
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// For each word of the question, whether `text` has it.
    pub fn matches(&self, text: &str) -> Vec<bool> {
        let words: HashSet<Word> = split(text).collect();
        self.0.iter().map(|w| words.iter().any(|other| w.found_in(other))).collect()
    }
    pub fn count(&self, text: &str) -> usize {
        self.matches(text).into_iter().filter(|found| *found).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_words_match_with_or_without_accents() {
        for (query, text, expected) in [
            ("tra xanh", "Trà xanh", 2),
            ("trà", "Tôi thích uống tra xanh", 1),
            ("trà", "Cách trả lời", 0),
            ("hoà bình", "Hòa Bình", 2),
            ("an", "số dư tài khoản", 0),
            ("tớ tên gì", "đọc tab số dư tài khoản giúp tớ", 0),
            ("toi co khong", "Tôi có một con mèo, không có chó", 0),
            ("tô phở", "giúp tớ", 0),
            ("model", "Các models đã tải", 1),
            ("設定", "モデルの設定を変更", 1),
        ] {
            assert_eq!(Query::new(query).count(text), expected, "{query} / {text}");
        }
        assert!(Query::new("tôi là ai?").is_empty());
        // Text saved with separate accent marks is the same text.
        assert_eq!(Query::new("trà").count(&"trà".nfd().collect::<String>()), 1);
    }
}
