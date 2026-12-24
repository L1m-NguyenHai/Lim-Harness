use futures_util::{stream, Stream, TryStreamExt};
use reqwest::Client;
use serde_json::{json, Value};
use std::{io, time::Duration};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};
use tokio_util::io::StreamReader;

/// Models the app derives from an installed one, to change its defaults; not listed.
pub const DERIVED: &str = "openharness-";
pub const BASE: &str = "http://127.0.0.1:11434";
const MAX_FRAME_BYTES: u64 = 1_000_000;
/// Largest whole (non-streamed) answer read.
const MAX_REPLY_BYTES: usize = 4_000_000;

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

    /// The Ollama of this machine through a client the caller already has.
    pub fn with_client(client: &Client) -> Self {
        Self { client: client.clone(), base: BASE.into() }
    }

    /// An Ollama at any address, for the server whose upstream is on the same network.
    pub fn at(client: &Client, base: &str) -> Self {
        Self { client: client.clone(), base: base.trim_end_matches('/').into() }
    }

    /// The Ollama address this client talks to.
    pub fn base(&self) -> &str {
        &self.base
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
        self.names("/api/tags", true).await
    }

    /// Models that can answer: decision models only pick from given answers.
    pub async fn answering_model_names(&self) -> Result<Vec<String>, String> {
        self.names("/api/tags", false).await
    }

    pub async fn running_model_names(&self) -> Result<Vec<String>, String> {
        self.names("/api/ps", true).await
    }

    async fn names(&self, path: &str, all: bool) -> Result<Vec<String>, String> {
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
            .filter(|model| all || model["capabilities"] != json!(["decision"]))
            .filter_map(|model| model["name"].as_str().map(str::to_owned))
            .filter(|name| !name.starts_with(DERIVED))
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

    /// One whole `/api/chat` answer: `body` is the request with `"stream": false`. The caller
    /// decides whether the model may see the text (the app's `privacy::post_chat`, `local_only`).
    pub async fn chat(&self, body: &Value, wait: Duration) -> Result<Value, String> {
        self.chat_within(body, wait, MAX_REPLY_BYTES).await
    }

    /// `chat` that refuses an answer over `limit` bytes.
    pub async fn chat_within(&self, body: &Value, wait: Duration, limit: usize) -> Result<Value, String> {
        self.post("/api/chat", body, wait, limit).await
    }

    /// Embeddings of `body["input"]`, one per text and in order (`/api/embed`).
    pub async fn embed(&self, body: &Value, wait: Duration) -> Result<Vec<Vec<f32>>, String> {
        let texts = body["input"].as_array().map_or(1, Vec::len);
        let mut reply = self.post("/api/embed", body, wait, usize::MAX).await?;
        let vectors: Vec<Vec<f32>> = serde_json::from_value(reply["embeddings"].take()).map_err(|_| "phản hồi không hợp lệ")?;
        if vectors.len() != texts || vectors.iter().any(Vec::is_empty) {
            return Err("phản hồi không hợp lệ".into());
        }
        Ok(vectors)
    }

    /// Derives a model from an installed one (`/api/create`), e.g. with a smaller window.
    pub async fn create(&self, body: &Value, wait: Duration) -> Result<(), String> {
        self.post("/api/create", body, wait, MAX_REPLY_BYTES).await.map(|_| ())
    }

    async fn post(&self, path: &str, body: &Value, wait: Duration, limit: usize) -> Result<Value, String> {
        let response = self
            .client
            .post(format!("{}{path}", self.base))
            .timeout(wait)
            .json(body)
            .send()
            .await
            .map_err(|_| "không kết nối được Ollama")?;
        if !response.status().is_success() {
            return Err(format!("Ollama trả HTTP {}", response.status()));
        }
        let mut chunks = response.bytes_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = chunks.try_next().await.map_err(|_| "phản hồi không hợp lệ")? {
            if bytes.len() + chunk.len() > limit {
                return Err("phản hồi quá lớn".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| "phản hồi không hợp lệ".into())
    }

    pub async fn stream(
        &self,
        path: &str,
        body: &Value,
    ) -> Result<impl Stream<Item = Result<Value, String>> + Send, String> {
        self.stream_idle(path, body, Duration::from_secs(120)).await
    }

    /// `stream` allowing Ollama to stay silent for `idle` (it sends nothing while a model writes
    /// a tool call, so a long file needs longer than the 2 minutes of `stream`).
    pub async fn stream_idle(
        &self,
        path: &str,
        body: &Value,
        idle: Duration,
    ) -> Result<impl Stream<Item = Result<Value, String>> + Send, String> {
        if !matches!(path, "/api/chat" | "/api/generate") {
            return Err("Endpoint stream Ollama không hợp lệ.".into());
        }
        let response = tokio::time::timeout(
            idle,
            self.client.post(format!("{}{path}", self.base)).json(body).send(),
        )
        .await
        .map_err(|_| format!("Ollama không gửi dữ liệu trong {}; lượt đã dừng.", silence(idle)))?
        .map_err(|_| "Không kết nối được Ollama. Kiểm tra Ollama đang mở và model đã tải.")?;
        if !response.status().is_success() {
            let status = response.status().to_string();
            return Err(http_error(&status, &response.text().await.unwrap_or_default()));
        }
        Ok(frames(
            StreamReader::new(response.bytes_stream().map_err(io::Error::other)),
            idle,
        ))
    }
}

/// An HTTP error with Ollama's own reason when it sent one ("Ollama: XML syntax error …"), so a
/// broken tool call is recognised and retried like one reported inside the stream.
fn http_error(status: &str, body: &str) -> String {
    match serde_json::from_str::<Value>(body).ok().and_then(|v| v["error"].as_str().map(str::to_string)) {
        Some(error) => format!("Ollama: {}", error.chars().take(300).collect::<String>()),
        None => format!("Ollama trả HTTP {status}. Kiểm tra model đã tải và đang khả dụng."),
    }
}

/// "2 phút", "90 giây": how long Ollama stayed silent, for the error.
fn silence(idle: Duration) -> String {
    let seconds = idle.as_secs();
    if seconds >= 60 && seconds % 60 == 0 { format!("{} phút", seconds / 60) } else { format!("{seconds} giây") }
}

/// Frames of a stream; an error when Ollama sends nothing for `idle`.
fn frames<R: AsyncBufRead + Unpin>(reader: R, idle: Duration) -> impl Stream<Item = Result<Value, String>> {
    stream::unfold(Some((reader, Vec::new())), move |state| async move {
        let (mut reader, mut frame) = state?;
        let value = tokio::time::timeout(idle, next_frame(&mut reader, &mut frame))
            .await
            .unwrap_or_else(|_| Err(format!("Ollama không gửi dữ liệu trong {}; lượt đã dừng.", silence(idle))));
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
                Duration::from_secs(120),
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
                let output: Vec<_> = frames(input.as_bytes(), Duration::from_secs(120)).collect().await;
                assert!(output
                    .last()
                    .unwrap()
                    .as_ref()
                    .unwrap_err()
                    .contains(reason));
            }
        });
    }

    /// One answer per connection on a free port of this machine.
    async fn server(replies: Vec<(&'static str, String)>) -> Ollama {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ollama = Ollama::with_base(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        tokio::spawn(async move {
            for (status, body) in replies {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = socket.read(&mut [0; 8192]).await;
                let _ = socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        ollama
    }

    #[tokio::test]
    async fn whole_answers_and_embeddings_are_checked() {
        let wait = Duration::from_secs(5);
        let chat = json!({"model": "m", "stream": false, "messages": []});
        let two = json!({"model": "m", "input": ["a", "b"]});
        let answer = r#"{"message":{"content":"xin chào"},"done":true}"#.to_string();
        let ollama = server(vec![
            ("200 OK", answer.clone()),
            ("200 OK", answer),
            ("404 Not Found", "{}".into()),
            ("200 OK", "oops".into()),
            ("200 OK", r#"{"embeddings":[[1.0,0.5],[0.0,2.0]]}"#.into()),
            ("200 OK", r#"{"embeddings":[[1.0,0.5]]}"#.into()),
            ("200 OK", r#"{"embeddings":[[1.0],[]]}"#.into()),
        ]).await;
        assert_eq!(ollama.chat(&chat, wait).await.unwrap()["message"]["content"], "xin chào");
        assert_eq!(ollama.chat_within(&chat, wait, 10).await.unwrap_err(), "phản hồi quá lớn");
        assert!(ollama.chat(&chat, wait).await.unwrap_err().contains("404"));
        assert_eq!(ollama.chat(&chat, wait).await.unwrap_err(), "phản hồi không hợp lệ");
        assert_eq!(ollama.embed(&two, wait).await.unwrap(), [[1.0, 0.5], [0.0, 2.0]]);
        assert!(ollama.embed(&two, wait).await.is_err(), "one vector for two texts");
        assert!(ollama.embed(&two, wait).await.is_err(), "an empty vector");
    }

    /// Ollama sends nothing while a model writes a tool call (a 1500-token write_file: one frame
    /// after 48 s, 10/12), so the silence allowed is set by the caller.
    #[test]
    fn http_errors_keep_ollamas_reason() {
        let body = r#"{"error":"XML syntax error on line 3: element <function> closed by </parameter>"}"#;
        assert_eq!(http_error("500 Internal Server Error", body), "Ollama: XML syntax error on line 3: element <function> closed by </parameter>");
        assert_eq!(http_error("500 Internal Server Error", "oops"), "Ollama trả HTTP 500 Internal Server Error. Kiểm tra model đã tải và đang khả dụng.");
    }

    #[test]
    fn silence_limit_is_the_callers() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        runtime.block_on(async {
            let (mut writer, reader) = tokio::io::duplex(1024);
            use tokio::io::AsyncWriteExt;
            writer.write_all(b"{\"done\":false}
").await.unwrap();
            let stream = frames(tokio::io::BufReader::new(reader), Duration::from_millis(200));
            pin_mut!(stream);
            assert!(stream.next().await.unwrap().is_ok());
            let started = std::time::Instant::now();
            let error = stream.next().await.unwrap().unwrap_err();
            assert!(started.elapsed() < Duration::from_secs(2) && error.contains("không gửi dữ liệu"), "{error}");
            assert_eq!(silence(Duration::from_secs(600)), "10 phút");
            assert_eq!(silence(Duration::from_secs(90)), "90 giây");
            drop(writer);
        });
    }
}
