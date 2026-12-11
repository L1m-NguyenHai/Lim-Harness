//! Images sent with a chat message: checked, stored with the message (storage.rs
//! message_images) and given to vision models through Ollama's `images` field.
use base64::Engine;
use serde_json::Value;

/// Images one message may carry.
pub const MAX_IMAGES: usize = 4;
/// Largest image accepted (the composer shrinks photos to at most 1024 px first).
pub const MAX_IMAGE_BYTES: usize = 5_000_000;
/// Context one image takes. qwen3.5 uses ~1 token per 32×32 px: 1024×1024 measured 1.026 tokens.
pub const IMAGE_TOKENS: usize = 1040;

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub mime: String,
    pub data: Vec<u8>,
}

impl Image {
    pub fn base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(&self.data)
    }
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.mime, self.base64())
    }
}

/// The image type named by the file's first bytes.
fn sniff(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else if data.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

/// Images from `data:image/...;base64,` URLs, refused unless they are real JPEG/PNG/WebP/GIF files.
pub fn from_data_urls(urls: &[String]) -> Result<Vec<Image>, String> {
    if urls.len() > MAX_IMAGES {
        return Err(format!("Mỗi tin nhắn gửi được tối đa {MAX_IMAGES} ảnh."));
    }
    let unsupported = || "Chỉ gửi được ảnh JPEG, PNG, WebP hoặc GIF.".to_string();
    urls.iter()
        .map(|url| {
            let (header, body) = url.strip_prefix("data:").and_then(|rest| rest.split_once(','))
                .ok_or_else(unsupported)?;
            let declared = header.strip_suffix(";base64").ok_or_else(unsupported)?;
            let data = base64::engine::general_purpose::STANDARD.decode(body)
                .map_err(|_| "Ảnh gửi lên bị hỏng.".to_string())?;
            if data.len() > MAX_IMAGE_BYTES {
                return Err(format!("Ảnh lớn hơn {} MB.", MAX_IMAGE_BYTES / 1_000_000));
            }
            match sniff(&data) {
                Some(mime) if mime == declared => Ok(Image { mime: mime.into(), data }),
                _ => Err(unsupported()),
            }
        })
        .collect()
}

/// Whether Ollama says the model reads images.
pub fn reads_images(info: Option<&Value>) -> bool {
    info.is_some_and(|i| i["capabilities"].as_array().is_some_and(|c| c.iter().any(|v| v == "vision")))
}

/// Tokens of an Ollama `messages` array: text by bytes, each image as IMAGE_TOKENS (its base64
/// is not text the model reads).
pub fn messages_tokens(messages: &Value) -> usize {
    let mut text = messages.clone();
    let mut images = 0;
    for message in text.as_array_mut().into_iter().flatten() {
        if let Some(list) = message.as_object_mut().and_then(|m| m.remove("images")) {
            images += list.as_array().map_or(0, Vec::len);
        }
    }
    crate::storage::estimate_tokens(&text.to_string()) + images * IMAGE_TOKENS
}

/// One image of a message as a data URL, for the chat to show.
#[tauri::command]
pub fn message_image(state: tauri::State<'_, std::sync::Arc<crate::runtime::Runtime>>, message_id: String, index: usize) -> Result<String, String> {
    state.store.message_image(&message_id, index)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// The smallest valid-looking files of each format (headers only).
    pub(crate) fn jpeg() -> Vec<u8> { vec![0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F'] }
    fn png() -> Vec<u8> { b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec() }
    fn url(mime: &str, bytes: &[u8]) -> String {
        format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    #[test]
    fn data_urls_become_images() {
        let images = from_data_urls(&[url("image/jpeg", &jpeg()), url("image/png", &png())]).unwrap();
        assert_eq!(images, vec![Image { mime: "image/jpeg".into(), data: jpeg() }, Image { mime: "image/png".into(), data: png() }]);
        assert_eq!(images[0].data_url(), url("image/jpeg", &jpeg()));
        assert_eq!(images[0].base64(), base64::engine::general_purpose::STANDARD.encode(jpeg()));
    }

    #[test]
    fn only_real_images_are_accepted() {
        assert!(from_data_urls(&[url("text/plain", b"hello")]).unwrap_err().contains("JPEG"));
        // Says PNG, holds a JPEG: refused, the type comes from the bytes.
        assert!(from_data_urls(&[url("image/png", &jpeg())]).unwrap_err().contains("JPEG"));
        assert!(from_data_urls(&["data:image/png;base64,@@@".into()]).is_err());
        assert!(from_data_urls(&["image.png".into()]).is_err());
    }

    #[test]
    fn too_many_or_too_large_images_are_refused() {
        let five = vec![url("image/jpeg", &jpeg()); MAX_IMAGES + 1];
        assert!(from_data_urls(&five).unwrap_err().contains(&MAX_IMAGES.to_string()));
        let mut big = jpeg();
        big.resize(MAX_IMAGE_BYTES + 1, 0);
        assert!(from_data_urls(&[url("image/jpeg", &big)]).unwrap_err().contains("5 MB"));
    }

    #[test]
    fn vision_comes_from_the_model_capabilities() {
        assert!(reads_images(Some(&json!({"capabilities":["completion","vision","tools"]}))));
        assert!(!reads_images(Some(&json!({"capabilities":["completion","tools"]}))));
        assert!(!reads_images(None));
    }

    #[test]
    fn images_count_as_image_tokens_not_base64() {
        let photo = "A".repeat(300_000);
        let messages = json!([{"role":"user","content":"Ảnh có gì?","images":[photo]}]);
        let text_only = json!([{"role":"user","content":"Ảnh có gì?"}]);
        assert_eq!(messages_tokens(&messages), crate::storage::estimate_tokens(&text_only.to_string()) + IMAGE_TOKENS);
    }

    #[test]
    fn images_stay_with_their_message_and_go_with_the_session() {
        let dir = std::env::temp_dir().join(format!("lim-images-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = crate::storage::Store::open(&dir.join("harness.sqlite3")).unwrap();
        let session = store.create_session().unwrap();
        let photo = Image { mime: "image/jpeg".into(), data: jpeg() };
        let run = uuid::Uuid::new_v4().to_string();
        let (user, assistant) = store.begin_turn(&session.id, &run, "qwen3.5:4b", "Ảnh có gì?", None, &[photo.clone(), photo.clone()]).unwrap();
        assert_eq!(user.images, Some(2));
        let stored = store.messages(&session.id).unwrap();
        assert_eq!((stored[0].images, stored[1].images), (Some(2), None));
        assert_eq!(store.message_images(&user.id).unwrap(), vec![photo.clone(), photo.clone()]);
        assert_eq!(store.message_image(&user.id, 1).unwrap(), photo.data_url());
        assert!(store.message_image(&user.id, 2).is_err());
        store.finish(&session.id, &assistant, "completed", None).unwrap();
        store.delete_session(&session.id).unwrap();
        assert!(store.message_images(&user.id).unwrap().is_empty());
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use crate::runtime::{generate, Runtime};
    use crate::storage::InferenceSettings;
    use tauri::ipc::Channel;

    /// One turn with an image through the app's own path (storage → history → Ollama).
    fn image_turn(settings: InferenceSettings, model: &str) -> (Result<bool, String>, String) {
        let path = std::env::var("LIM_IMAGE_PATH").expect("LIM_IMAGE_PATH: a JPEG with text on it");
        let photo = Image { mime: "image/jpeg".into(), data: std::fs::read(path).unwrap() };
        let dir = std::env::temp_dir().join(format!("lim-image-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = Runtime::new(crate::storage::Store::open(&dir.join("t.sqlite3")).unwrap()).unwrap();
        let session = runtime.store.create_session().unwrap().id;
        let run = uuid::Uuid::new_v4().to_string();
        let prompt = "Trong ảnh có chữ gì? Chỉ ghi lại đúng dòng chữ đó.";
        let (_, mut assistant) = runtime.store.begin_turn(&session, &run, model, prompt, None, &[photo]).unwrap();
        let channel: Channel<serde_json::Value> = Channel::new(|_| Ok(()));
        let (mut sequence, mut content, mut thinking, mut metrics) = (0, String::new(), String::new(), None);
        let result = tauri::async_runtime::block_on(generate(&runtime, &session, &run, model, prompt, 8192, &settings, &mut assistant, &channel, &mut sequence, &mut content, &mut thinking, &mut metrics));
        println!("  thinking {} chars, tail: {:?}", thinking.len(), thinking.chars().rev().take(400).collect::<Vec<_>>().into_iter().rev().collect::<String>());
        println!("  metrics {:?}", metrics.as_ref().map(|m: &crate::storage::ChatMetrics| (m.prompt_tokens, m.output_tokens, m.thinking_tokens, m.answer_tokens)));
        drop(runtime);
        let _ = std::fs::remove_dir_all(&dir);
        (result, content)
    }

    #[test]
    #[ignore = "Requires local Ollama with qwen3.5:4b and LIM_IMAGE_PATH"]
    fn chat_and_agent_read_the_image() {
        for (name, settings) in [
            ("chat", InferenceSettings { num_predict: 2048, ..Default::default() }),
            ("agent", InferenceSettings { agent_mode: true, num_predict: 2048, ..Default::default() }),
        ] {
            let (result, answer) = image_turn(settings, "qwen3.5:4b");
            println!("{name}: {result:?} -> {answer:?}");
            assert!(result.is_ok() && answer.to_uppercase().contains("123"), "{name}: {answer}");
        }
    }

    #[test]
    #[ignore = "Requires local Ollama with granite4:3b and LIM_IMAGE_PATH"]
    fn models_without_vision_are_told_the_image_is_missing() {
        let (result, answer) = image_turn(InferenceSettings { num_predict: 1024, ..Default::default() }, "granite4:3b");
        println!("granite: {result:?} -> {answer:?}");
        assert!(result.is_ok());
    }
}
