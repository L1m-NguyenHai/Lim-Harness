//! Where a model runs. Only models on this machine see raw text.

/// Model prefixes of remote providers (`harness_core::providers::PROVIDERS`): always online.
/// `local-server:` is not one: only an address of this machine is accepted under that name
/// (`harness_core::providers::server`).
pub const REMOTE_PREFIXES: &[&str] = &["chatgpt:", "opencode:", "openai:", "openrouter:", "remote-server:"];

/// A model is online when it is reached through a non-loopback endpoint, is an Ollama cloud
/// model (`name:tag-cloud`, `name:cloud`), or is a hosted provider (`chatgpt:`).
pub fn is_online(model: &str, endpoint: &str) -> bool {
    let model = model.trim().to_ascii_lowercase();
    REMOTE_PREFIXES.iter().any(|prefix| model.starts_with(prefix)) || model.ends_with("-cloud") || model.ends_with(":cloud") || !is_loopback(endpoint)
}

/// `http://127.0.0.1:11434`, `localhost`, `*.localhost`, `[::1]` are this machine.
pub fn is_loopback(endpoint: &str) -> bool {
    let rest = endpoint.split_once("://").map_or(endpoint, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = if let Some(inner) = host.strip_prefix('[') {
        inner.split(']').next().unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or_default()
    }
    .to_ascii_lowercase();
    host == "localhost" || host.ends_with(".localhost") || host == "::1" || host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_and_online_models_are_told_apart() {
        let local = "http://127.0.0.1:11434";
        assert!(!is_online("qwen3:8b", local));
        assert!(!is_online("hf.co/Qwen/Qwen3-8B-GGUF:Q4_K_M", "http://localhost:11434"));
        assert!(!is_online("llama3.1:8b", "http://[::1]:11434/api"));
        assert!(is_online("gpt-oss:120b-cloud", local));
        assert!(is_online("Kimi-K2:Cloud", local));
        assert!(is_online("chatgpt:gpt-5", local));
        assert!(is_online("remote-server:qwen3", local));
        assert!(!is_online("local-server:Qwen/Qwen3-8B", local));
        assert!(is_online("local-server:gpt-oss:120b-cloud", local), "Ollama's own /v1 passes cloud models on");
        assert!(is_online("qwen3:8b", "https://ollama.example.com"));
        assert!(is_online("qwen3:8b", "http://127.0.0.1.example.com"));
        assert!(is_online("qwen3:8b", "http://user@10.0.0.5:11434"));
    }
}
