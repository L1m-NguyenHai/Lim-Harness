//! `host.chat`: a plugin asks the person's model on behalf of someone else (a Discord
//! user, say). Chat only: no tools, no files. The host keeps a short history per
//! conversation in memory so follow-ups, "answer again" and "reset" work.

use crate::Services;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    sync::Mutex,
};

const MAX_MESSAGES: usize = 20;
const MAX_CHARS: usize = 24_000;
const MAX_TEXT: usize = 8_000;
const MAX_CONVERSATIONS: usize = 200;

pub const SYSTEM: &str = "Bạn là Open Harness, trợ lý AI đang trả lời qua một ứng dụng chat (ví dụ Discord). \
Trả lời ngắn gọn, đúng trọng tâm, bằng ngôn ngữ người hỏi dùng. Dùng Markdown đơn giản. \
Bạn không có quyền đọc tệp hay chạy công cụ trên máy người dùng; nếu được nhờ, hãy nói rõ điều đó.";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub conversation: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub regenerate: bool,
    #[serde(default)]
    pub reset: bool,
    #[serde(default)]
    pub model: Option<String>,
    /// Extra instructions from the plugin, appended to the host's system prompt.
    #[serde(default)]
    pub system: Option<String>,
}

#[derive(Default)]
pub struct Chats {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    history: HashMap<String, Vec<(String, String)>>,
    order: VecDeque<String>,
}

impl Inner {
    /// Marks `key` as the newest conversation; returns the ones dropped to stay in bounds.
    fn touch(&mut self, key: &str) -> Vec<String> {
        self.order.retain(|item| item != key);
        self.order.push_back(key.to_string());
        let mut dropped = Vec::new();
        while self.order.len() > MAX_CONVERSATIONS {
            if let Some(old) = self.order.pop_front() {
                self.history.remove(&old);
                dropped.push(old);
            }
        }
        dropped
    }
}

fn trim(history: &mut Vec<(String, String)>) {
    while history.len() > MAX_MESSAGES || (history.len() > 1 && history.iter().map(|(_, text)| text.chars().count()).sum::<usize>() > MAX_CHARS) {
        history.remove(0);
        // Never start on an answer without its question.
        while history.first().is_some_and(|(role, _)| role == "assistant") {
            history.remove(0);
        }
    }
}

impl Chats {
    pub fn ask(&self, plugin: &str, ask: Ask, services: &dyn Services) -> Result<Value, String> {
        let conversation = ask.conversation.trim();
        if conversation.is_empty() || conversation.len() > 100 {
            return Err("host.chat cần conversation từ 1 đến 100 ký tự.".into());
        }
        if ask.system.as_ref().is_some_and(|s| s.chars().count() > 2_000) {
            return Err("system của host.chat tối đa 2.000 ký tự.".into());
        }
        let model = ask.model.as_deref().map(str::trim).filter(|m| !m.is_empty() && m.len() <= 200);
        let key = format!("{plugin}\u{1f}{conversation}");
        let (messages, dropped) = {
            let mut inner = self.inner.lock().map_err(|_| "Bộ nhớ hội thoại không khả dụng.")?;
            if ask.reset {
                inner.history.remove(&key);
                inner.order.retain(|item| item != &key);
                drop(inner);
                services.forget(&key);
                inner = self.inner.lock().map_err(|_| "Bộ nhớ hội thoại không khả dụng.")?;
                if ask.text.trim().is_empty() {
                    return Ok(json!({"text": "", "reset": true}));
                }
            }
            let dropped = inner.touch(&key);
            let history = inner.history.entry(key.clone()).or_default();
            if ask.regenerate {
                if history.last().is_some_and(|(role, _)| role == "assistant") {
                    history.pop();
                }
                if history.last().is_none_or(|(role, _)| role != "user") {
                    return Err("Chưa có câu hỏi nào để trả lời lại.".into());
                }
            } else {
                let text = ask.text.trim();
                if text.is_empty() || text.chars().count() > MAX_TEXT {
                    return Err(format!("Câu hỏi cần từ 1 đến {MAX_TEXT} ký tự."));
                }
                history.push(("user".into(), text.to_string()));
                trim(history);
            }
            let mut system = SYSTEM.to_string();
            if let Some(extra) = ask.system.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                system.push_str("\n\n");
                system.push_str(extra);
            }
            let mut messages = vec![json!({"role": "system", "content": system})];
            messages.extend(history.iter().map(|(role, content)| json!({"role": role, "content": content})));
            (messages, dropped)
        };
        for old in &dropped {
            services.forget(old);
        }
        let result = services.complete(&key, model, &messages);
        let mut inner = self.inner.lock().map_err(|_| "Bộ nhớ hội thoại không khả dụng.")?;
        let history = inner.history.entry(key).or_default();
        match result {
            Ok((text, model)) => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    return Err("Model không trả nội dung.".into());
                }
                history.push(("assistant".into(), text.clone()));
                trim(history);
                Ok(json!({"text": text, "model": model}))
            }
            Err(error) => {
                // A failed question is dropped so asking again starts clean.
                if !ask.regenerate && history.last().is_some_and(|(role, _)| role == "user") {
                    history.pop();
                }
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    #[derive(Default)]
    struct Echo {
        seen: StdMutex<Vec<Vec<Value>>>,
        fail: StdMutex<bool>,
        conversations: StdMutex<Vec<String>>,
        forgotten: StdMutex<Vec<String>>,
    }

    impl Services for Echo {
        fn draft(&self, _: &str, _: &str) -> Result<String, String> {
            unreachable!()
        }
        fn open_url(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn surface(&self) -> &'static str {
            "cli"
        }
        fn complete(&self, conversation: &str, model: Option<&str>, messages: &[Value]) -> Result<(String, String), String> {
            self.conversations.lock().unwrap().push(conversation.to_string());
            if *self.fail.lock().unwrap() {
                return Err("Ollama tắt.".into());
            }
            self.seen.lock().unwrap().push(messages.to_vec());
            let last = messages.last().unwrap()["content"].as_str().unwrap().to_string();
            Ok((format!("đáp: {last} #{}", messages.len()), model.unwrap_or("mặc định").into()))
        }
        fn forget(&self, conversation: &str) {
            self.forgotten.lock().unwrap().push(conversation.to_string());
        }
    }

    fn ask(conversation: &str, text: &str) -> Ask {
        Ask { conversation: conversation.into(), text: text.into(), regenerate: false, reset: false, model: None, system: None }
    }

    #[test]
    fn keeps_history_per_conversation_regenerates_and_resets() {
        let chats = Chats::default();
        let echo = Echo::default();
        let first = chats.ask("discord", ask("c1", "chào"), &echo).unwrap();
        assert_eq!(first, json!({"text": "đáp: chào #2", "model": "mặc định"}));
        let second = chats.ask("discord", ask("c1", "tiếp"), &echo).unwrap();
        assert_eq!(second["text"], "đáp: tiếp #4");
        // Another conversation starts empty.
        assert_eq!(chats.ask("discord", ask("c2", "khác"), &echo).unwrap()["text"], "đáp: khác #2");
        // Answer again: the last answer is replaced, the question asked again.
        let again = chats.ask("discord", Ask { regenerate: true, ..ask("c1", "") }, &echo).unwrap();
        assert_eq!(again["text"], "đáp: tiếp #4");
        let seen = echo.seen.lock().unwrap().last().unwrap().clone();
        assert_eq!(seen[0]["role"], "system");
        assert_eq!(seen.iter().filter(|m| m["role"] == "assistant").count(), 1);
        // Reset.
        assert_eq!(chats.ask("discord", Ask { reset: true, ..ask("c1", "") }, &echo).unwrap()["reset"], true);
        assert!(chats.ask("discord", Ask { regenerate: true, ..ask("c1", "") }, &echo).is_err());
    }

    #[test]
    fn a_failed_question_is_dropped_and_history_is_capped() {
        let chats = Chats::default();
        let echo = Echo::default();
        *echo.fail.lock().unwrap() = true;
        assert!(chats.ask("discord", ask("c", "mất"), &echo).is_err());
        *echo.fail.lock().unwrap() = false;
        assert_eq!(chats.ask("discord", ask("c", "lại"), &echo).unwrap()["text"], "đáp: lại #2");
        for i in 0..30 {
            chats.ask("discord", ask("c", &format!("q{i}")), &echo).unwrap();
        }
        let seen = echo.seen.lock().unwrap().last().unwrap().clone();
        assert!(seen.len() <= MAX_MESSAGES + 1);
        assert_eq!(seen[1]["role"], "user");
        assert!(chats.ask("discord", ask("", "x"), &echo).is_err());
        assert!(chats.ask("discord", ask("c", &"x".repeat(MAX_TEXT + 1)), &echo).is_err());
    }

    #[test]
    fn each_conversation_has_its_own_privacy_session_and_it_is_forgotten() {
        let chats = Chats::default();
        let echo = Echo::default();
        chats.ask("discord", ask("thread-a", "email tôi là a@example.com"), &echo).unwrap();
        chats.ask("discord", ask("thread-b", "chào"), &echo).unwrap();
        chats.ask("slack", ask("thread-a", "chào"), &echo).unwrap();
        let seen = echo.conversations.lock().unwrap().clone();
        assert_eq!(seen.len(), 3);
        assert!(seen[0] != seen[1] && seen[0] != seen[2], "{seen:?}");
        assert!(echo.forgotten.lock().unwrap().is_empty());
        // Reset forgets the session of that conversation only.
        chats.ask("discord", Ask { reset: true, ..ask("thread-a", "") }, &echo).unwrap();
        assert_eq!(*echo.forgotten.lock().unwrap(), [seen[0].clone()]);
        // Conversations dropped to stay in bounds are forgotten too.
        for i in 0..MAX_CONVERSATIONS {
            chats.ask("discord", ask(&format!("c{i}"), "x"), &echo).unwrap();
        }
        assert!(echo.forgotten.lock().unwrap().contains(&seen[1]));
    }
}
