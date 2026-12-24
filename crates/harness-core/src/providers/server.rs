//! A server the user runs or was given, by address: vLLM, LM Studio, llama.cpp, or anything else
//! that speaks OpenAI Chat Completions.
//!
//! Whether its requests are masked is read from the model's name alone, like every other model
//! (`harness_privacy::is_online`). So there are two entries: `local-server:` only accepts an
//! address of this machine, checked again on every turn, and is not masked; `remote-server:`
//! accepts any address and always is. An address changed in the middle of a turn, or by the CLI
//! while the app runs, can then never send unmasked text to another machine.
use super::{stream::Api, Provider, RemoteModel, Route};
use harness_privacy::network;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

pub const LOCAL: &str = "local-server";
pub const REMOTE: &str = "remote-server";

/// What is kept for a server, as one entry of the system's credential store: the address and the
/// key are replaced together, so a key never goes to an address it was not typed with.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Server {
    pub base: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// Whether `model` runs on a server the user entered, here or elsewhere.
pub fn own(model: &str) -> bool {
    super::split(model).is_some_and(|(p, _)| p.id == LOCAL || p.id == REMOTE)
}

fn this_machine(base: &Url) -> bool {
    // `*.localhost` is left out: Windows asks the DNS server for it.
    let host = base.host_str().unwrap_or_default();
    harness_privacy::is_loopback(base.as_str()) && !host.ends_with(".localhost")
}

/// An address that cannot be reached from the internet: plain HTTP to it stays on the network
/// the user is on. Everything else needs HTTPS, for the key and the (masked) text.
fn private(host: &str) -> bool {
    use std::net::{Ipv4Addr, Ipv6Addr};
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        // 100.64.0.0/10: Tailscale and other private overlays.
        return ip.is_private() || ip.is_loopback() || ip.is_link_local() || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]));
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<Ipv6Addr>() {
        return ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00 || (ip.segments()[0] & 0xffc0) == 0xfe80;
    }
    !host.contains('.') || [".local", ".lan", ".internal", ".home.arpa", ".localhost"].iter().any(|end| host.ends_with(end))
}

/// The base URL behind what was typed: `127.0.0.1:8000`, `http://localhost:1234/v1`, or a whole
/// `…/v1/chat/completions`.
pub fn address(id: &str, typed: &str) -> Result<String, String> {
    const BAD: &str = "Địa chỉ máy chủ không hợp lệ. Ví dụ: http://127.0.0.1:8000/v1";
    let typed = typed.trim();
    if typed.is_empty() || typed.len() > 300 || typed.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return Err(BAD.into());
    }
    let mut url = if typed.contains("://") {
        Url::parse(typed).map_err(|_| BAD)?
    } else {
        let plain = Url::parse(&format!("http://{typed}")).map_err(|_| BAD)?;
        if private(plain.host_str().unwrap_or_default()) { plain } else { Url::parse(&format!("https://{typed}")).map_err(|_| BAD)? }
    };
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return Err(BAD.into());
    }
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err("Địa chỉ máy chủ không được kèm tài khoản, tham số hay dấu #. API key nhập ở ô riêng.".into());
    }
    // vLLM and llama.cpp print the address they listen on; it is not one to connect to.
    if url.host_str() == Some("0.0.0.0") {
        url.set_host(Some("127.0.0.1")).map_err(|_| BAD)?;
    }
    if id == LOCAL && !this_machine(&url) {
        return Err("Địa chỉ này không ở trên máy này. Nhập nó ở mục \"Máy chủ khác\": nội dung sẽ được che trước khi gửi.".into());
    }
    if url.scheme() == "http" && !private(url.host_str().unwrap_or_default()) {
        return Err("Máy chủ ngoài mạng nội bộ cần địa chỉ https://.".into());
    }
    let path = url.path().trim_end_matches('/');
    let path = path.strip_suffix("/chat/completions").or_else(|| path.strip_suffix("/models")).unwrap_or(path).to_string();
    url.set_path(if path.is_empty() { "/v1" } else { &path });
    Ok(url.as_str().trim_end_matches('/').to_string())
}

/// Where a turn goes. The address is checked again: it came from a store another program can write.
pub fn route(provider: &Provider, server: &Server, model: &str) -> Result<Route, String> {
    Ok(Route { base: address(provider.id, &server.base)?, api: Api::ChatCompletions, model: model.into() })
}

/// The HTTP client for a server. One on this machine is reached directly, never through a proxy,
/// and works in local-only mode; another one is a provider like the rest.
pub fn client(provider: &Provider) -> Result<Client, String> {
    if provider.id != LOCAL {
        return super::client();
    }
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "Không khởi tạo được kết nối tới máy chủ.".into())
}

/// The chat models in a `/v1/models` reply.
pub fn listed(provider: &Provider, base: &str, reply: &Value) -> Vec<RemoteModel> {
    reply["data"].as_array().into_iter().flatten().filter_map(|m| {
        let id = m["id"].as_str().filter(|id| !id.is_empty() && id.len() <= 180 && !id.chars().any(char::is_control))?;
        if id.to_ascii_lowercase().contains("embed") {
            return None;
        }
        Some(RemoteModel {
            id: format!("{}:{id}", provider.id),
            // llama.cpp names a model by its file.
            name: id.rsplit(['/', '\\']).next().filter(|n| n.ends_with(".gguf")).unwrap_or(id).to_string(),
            provider: provider.id,
            api: Some(Api::ChatCompletions),
            base: base.to_string(),
            // Not in the list; `supports_tools` asks when it matters.
            tools: true,
            free: false,
            // vLLM says how much it was started with; longer requests are refused.
            context: m["max_model_len"].as_u64(),
        })
    }).collect()
}

/// The models the server answers with now.
pub async fn list(client: &Client, provider: &Provider, server: &Server) -> Result<Vec<RemoteModel>, String> {
    let base = address(provider.id, &server.base)?;
    let mut request = client.get(format!("{base}/models")).timeout(Duration::from_secs(20));
    if let Some(key) = &server.key {
        request = request.bearer_auth(key);
    }
    let host = network::host(&base);
    let response = request.send().await.map_err(|_| format!("Không kết nối được {host}. Kiểm tra máy chủ đã bật và địa chỉ đúng."))?;
    match response.status().as_u16() {
        200..=299 => {}
        401 | 403 => return Err(format!("{host} từ chối: cần API key đúng.")),
        code => return Err(format!("{host} trả HTTP {code} khi hỏi danh sách model. Địa chỉ thường kết thúc bằng /v1.")),
    }
    let reply: Value = response.json().await.map_err(|_| format!("{host} không trả danh sách model kiểu OpenAI."))?;
    if !reply["data"].is_array() {
        return Err(format!("{host} không trả danh sách model kiểu OpenAI."));
    }
    Ok(listed(provider, &base, &reply))
}

/// Checks what was typed and returns what to keep: the server must list at least one model.
pub async fn connect(provider: &Provider, typed: &str, key: &str) -> Result<Server, String> {
    let key = key.trim();
    if key.len() > 400 || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("API key không hợp lệ.".into());
    }
    let server = Server { base: address(provider.id, typed)?, key: (!key.is_empty()).then(|| key.to_string()) };
    if list(&client(provider)?, provider, &server).await?.is_empty() {
        return Err("Máy chủ chưa có model chat nào.".into());
    }
    Ok(server)
}

/// Whether the model takes tools. vLLM without `--enable-auto-tool-choice`, llama.cpp without
/// `--jinja` and models without a tool template refuse the whole request, so one token is asked
/// for with a tool that does nothing. None when the answer says nothing about tools.
pub async fn supports_tools(client: &Client, route: &Route, key: Option<&str>) -> Option<bool> {
    let body = json!({"model": route.model, "max_tokens": 1, "stream": false,
        "messages": [{"role": "user", "content": "ping"}],
        "tools": [{"type": "function", "function": {"name": "noop", "description": "Does nothing.", "parameters": {"type": "object", "properties": {}}}}]});
    let mut request = client.post(format!("{}/chat/completions", route.base)).json(&body).timeout(Duration::from_secs(90));
    if let Some(key) = key {
        request = request.bearer_auth(key);
    }
    let response = request.send().await.ok()?;
    if response.status().is_success() {
        return Some(true);
    }
    response.text().await.ok()?.to_ascii_lowercase().contains("tool").then_some(false)
}

/// A plain 64x64 PNG: smaller ones are below the patch size of some models.
const PICTURE: &str = "iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAIAAAAlC+aJAAAAT0lEQVR42u3PQQkAAAgEsItjRCMaywi+hcEKLNP1WgQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQELgsA5oFL7wUmagAAAABJRU5ErkJggg==";

/// Whether the model reads pictures: one is sent and one token asked for. A server could also
/// drop the picture silently, so it only counts as read when the prompt is longer than the same
/// one without it. None when the answers do not say.
pub async fn supports_images(client: &Client, route: &Route, key: Option<&str>) -> Option<bool> {
    let ask = |content: Value| {
        let body = json!({"model": route.model, "max_tokens": 1, "stream": false, "messages": [{"role": "user", "content": content}]});
        let request = client.post(format!("{}/chat/completions", route.base)).json(&body).timeout(Duration::from_secs(30));
        match key {
            Some(key) => request.bearer_auth(key),
            None => request,
        }.send()
    };
    let text = json!({"type": "text", "text": "ping"});
    let seen = ask(json!([{"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{PICTURE}")}}, text])).await.ok()?;
    match seen.status().as_u16() {
        200..=299 => {}
        // vLLM: "… is not a multimodal model" or "At most 0 image(s) may be provided".
        400 | 415 | 422 => return Some(false),
        // llama.cpp and others say it with a 5xx.
        500..=599 => {
            let reason = seen.text().await.ok()?.to_ascii_lowercase();
            return ["image", "multimodal", "vision"].iter().any(|word| reason.contains(word)).then_some(false);
        }
        _ => return None,
    }
    let prompt = |reply: Value| reply["usage"]["prompt_tokens"].as_u64();
    let with = prompt(seen.json().await.ok()?)?;
    let without = prompt(ask(json!([text])).await.ok()?.error_for_status().ok()?.json().await.ok()?)?;
    Some(with > without)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::provider;

    #[test]
    fn typed_addresses_become_base_urls() {
        for (typed, base) in [
            ("127.0.0.1:8000", "http://127.0.0.1:8000/v1"),
            ("http://localhost:1234/v1/", "http://localhost:1234/v1"),
            ("http://127.0.0.1:8080/v1/chat/completions", "http://127.0.0.1:8080/v1"),
            ("http://0.0.0.0:8000", "http://127.0.0.1:8000/v1"),
            ("http://[::1]:8000", "http://[::1]:8000/v1"),
            ("http://127.1:8000", "http://127.0.0.1:8000/v1"),
        ] {
            assert_eq!(address(LOCAL, typed).as_deref(), Ok(base), "{typed}");
        }
        assert_eq!(address(REMOTE, "gpu.example.com").as_deref(), Ok("https://gpu.example.com/v1"));
        assert_eq!(address(REMOTE, "192.168.1.20:8000").as_deref(), Ok("http://192.168.1.20:8000/v1"));
        assert_eq!(address(REMOTE, "http://gpu-box:8000/api/v1").as_deref(), Ok("http://gpu-box:8000/api/v1"));
    }

    #[test]
    fn only_this_machine_is_accepted_as_local() {
        for typed in ["http://192.168.1.20:8000", "https://127.0.0.1.example.com", "http://gpu-box:8000", "http://me@127.0.0.1:8000", "http://127.0.0.1@evil.example:80",
            "http://evil.example\\@127.0.0.1", "http://a.localhost:8000", "http://127.0.0.1:8000/v1?x=1", "file:///c:/x", "ftp://127.0.0.1", "", "http://"] {
            assert!(address(LOCAL, typed).is_err(), "{typed}");
        }
        assert!(address(REMOTE, "http://gpu.example.com").unwrap_err().contains("https"));
        // A store changed by hand does not turn an unmasked model into an online one.
        let moved = Server { base: "https://gpu.example.com/v1".into(), key: None };
        assert!(route(provider(LOCAL).unwrap(), &moved, "m").is_err());
        assert!(route(provider(REMOTE).unwrap(), &moved, "m").is_ok());
    }

    #[test]
    fn lists_keep_chat_models_and_the_window() {
        let reply = json!({"data": [{"id": "Qwen/Qwen3-8B", "max_model_len": 16384}, {"id": "text-embedding-bge"}, {"id": "C:\\models\\qwen3.gguf"}, {"object": "model"}]});
        let models = listed(provider(LOCAL).unwrap(), "http://127.0.0.1:8000/v1", &reply);
        assert_eq!(models.iter().map(|m| (m.id.as_str(), m.name.as_str(), m.context)).collect::<Vec<_>>(),
            [("local-server:Qwen/Qwen3-8B", "Qwen/Qwen3-8B", Some(16384)), ("local-server:C:\\models\\qwen3.gguf", "qwen3.gguf", None)]);
        assert!(own("local-server:x") && own("remote-server:x") && !own("openai:x") && !own("qwen3:8b"));
    }
}
