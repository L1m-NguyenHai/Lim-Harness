use futures_util::{stream, Stream, TryStreamExt};
use reqwest::Client;
use serde_json::{json, Value};
use std::{io, time::Duration};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};
use tokio_util::io::StreamReader;

pub const BASE: &str = "http://127.0.0.1:11434";
const MAX_FRAME_BYTES: u64 = 1_000_000;

#[derive(Clone)]
pub struct Ollama {
    client: Client,
    base: String,
}

impl Ollama {
    pub fn new() -> Result<Self, String> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self { client, base: BASE.into() })
    }

    /// Another Ollama on this machine (e.g. a test server on `http://127.0.0.1:PORT`).
    pub fn with_base(base: &str) -> Result<Self, String> {
        if !base.starts_with("http://127.0.0.1:") {
            return Err("Ollama phải chạy trên máy này (http://127.0.0.1:PORT).".into());
        }
        Ok(Self { base: base.trim_end_matches('/').into(), ..Self::new()? })
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    pub async fn model_names(&self) -> Result<Vec<String>, String> {
        self.names("/api/tags").await
    }

    pub async fn running_model_names(&self) -> Result<Vec<String>, String> {
        self.names("/api/ps").await
    }

    async fn names(&self, path: &str) -> Result<Vec<String>, String> {
        let response = self
            .client
            .get(format!("{}{path}", self.base))
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .map_err(|_| "Không kết nối được Ollama tại 127.0.0.1:11434. Hãy mở Ollama.")?;
        if !response.status().is_success() {
            return Err(format!("Ollama trả HTTP {}", response.status()));
        }
        let data: Value = response
            .json()
            .await
            .map_err(|_| "Danh sách model từ Ollama không hợp lệ")?;
        let models = data["models"]
            .as_array()
            .ok_or("Ollama không trả danh sách models")?;
        Ok(models
            .iter()
            .filter_map(|model| model["name"].as_str().map(str::to_owned))
            .collect())
    }

    pub async fn model_info(&self, model: &str) -> Result<Value, String> {
        self.client
            .post(format!("{}/api/show", self.base))
            .json(&json!({"model": model}))
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .map_err(|_| "Không kết nối được Ollama để đọc thông tin model.")?
            .error_for_status()
            .map_err(|error| error.to_string())?
            .json()
            .await
            .map_err(|_| "Thông tin model từ Ollama không hợp lệ.".into())
    }

    pub async fn stream(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<impl Stream<Item = Result<Value, String>> + Send, String> {
        if !matches!(path, "/api/chat" | "/api/generate") {
            return Err("Endpoint stream Ollama không hợp lệ.".into());
        }
        let response = tokio::time::timeout(
            Duration::from_secs(120),
            self.client.post(format!("{}{path}", self.base)).json(body).send(),
        )
        .await
        .map_err(|_| "Ollama không gửi dữ liệu trong 2 phút; lượt đã dừng.")?
        .map_err(|_| "Không kết nối được Ollama. Kiểm tra Ollama đang mở và model đã tải.")?;
        if !response.status().is_success() {
            return Err(format!(
                "Ollama trả HTTP {}. Kiểm tra model đã tải và đang khả dụng.",
                response.status()
            ));
        }
        Ok(frames(StreamReader::new(
            response.bytes_stream().map_err(io::Error::other),
        )))
    }
}

fn frames<R: AsyncBufRead + Unpin>(reader: R) -> impl Stream<Item = Result<Value, String>> {
    stream::unfold(Some((reader, Vec::new())), |state| async move {
        let (mut reader, mut frame) = state?;
        let value = tokio::time::timeout(
            Duration::from_secs(120),
            next_frame(&mut reader, &mut frame),
        )
        .await
        .unwrap_or_else(|_| Err("Ollama không gửi dữ liệu trong 2 phút; lượt đã dừng.".into()));
        let done = value.as_ref().map_or(true, |frame| frame["done"] == true);
        let state = if done { None } else { Some((reader, frame)) };
        Some((value, state))
    })
}

async fn next_frame<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    frame: &mut Vec<u8>,
) -> Result<Value, String> {
    loop {
        frame.clear();
        let read = (&mut *reader)
            .take(MAX_FRAME_BYTES + 1)
            .read_until(b'\n', frame)
            .await
            .map_err(|_| "Kết nối Ollama bị gián đoạn; phần đã nhận được giữ lại.")?;
        if read == 0 {
            return Err("Ollama đóng stream trước tín hiệu hoàn tất.".into());
        }
        if read as u64 > MAX_FRAME_BYTES {
            return Err("Khung stream từ Ollama quá lớn".into());
        }
        if frame.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let value: Value = serde_json::from_slice(frame)
            .ok()
            .filter(Value::is_object)
            .ok_or("Ollama trả khung JSON không hợp lệ")?;
        if let Some(error) = value["error"].as_str() {
            return Err(format!(
                "Ollama: {}",
                error.chars().take(300).collect::<String>()
            ));
        }
        return Ok(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{pin_mut, StreamExt};

    #[test]
    fn streams_complete_frames_and_reports_interrupted_or_invalid_response() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let stream = frames(
                "\n{\"message\":{\"content\":\"Đã xong\"},\"done\":false}\r\n{\"done\":true}"
                    .as_bytes(),
            );
            pin_mut!(stream);
            assert_eq!(
                stream.next().await.unwrap().unwrap()["message"]["content"],
                "Đã xong"
            );
            assert_eq!(stream.next().await.unwrap().unwrap()["done"], true);
            assert!(stream.next().await.is_none());

            for (input, reason) in [
                ("{\"done\":false}\n", "trước tín hiệu"),
                ("not-json\n", "JSON không hợp lệ"),
                ("{\"error\":\"model unavailable\"}\n", "model unavailable"),
            ] {
                let output: Vec<_> = frames(input.as_bytes()).collect().await;
                assert!(output
                    .last()
                    .unwrap()
                    .as_ref()
                    .unwrap_err()
                    .contains(reason));
            }
        });
    }
}
