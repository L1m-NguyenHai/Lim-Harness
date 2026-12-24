//! The plugin system's MCP client against a real server: this repository's `open-harness mcp`.
//! Data and settings live in a temporary folder.
use harness_memory::{memory, vault::validate_vault_path};
use harness_plugins::{mcp::ServerSpec, secrets::MemorySecrets, Context, PluginHost, Services};
use serde_json::json;
use std::{process::Command, sync::Arc};

struct NoServices;

impl Services for NoServices {
    fn draft(&self, _: &str, _: &str) -> Result<String, String> {
        Err("không dùng".into())
    }
    fn open_url(&self, _: &str) -> Result<(), String> {
        Err("không dùng".into())
    }
    fn surface(&self) -> &'static str {
        "cli"
    }
}

#[test]
#[ignore = "Runs the real CLI, which reads (or creates) the database key in Credential Manager"]
fn the_memory_server_works_as_a_plugin() {
    let dir = std::env::temp_dir().join(format!("oh-mcp-real-{}", uuid::Uuid::new_v4().simple()));
    let vault = dir.join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    let vault = validate_vault_path(vault.to_str().unwrap()).unwrap();
    memory::initialize(&vault).unwrap();
    let source = memory::MemorySource { session_id: "s".into(), message_id: "m".into(), quote: "q".into() };
    let record = memory::create(&vault, "Liên hệ", "personal", "Email của tôi là an.nguyen@example.com, tôi thích trà xanh.", &[source], "op-1").unwrap().record;

    let place = |name: &str| dir.join(name).display().to_string();
    let env = [("OPEN_HARNESS_DATA_DIR", place("data")), ("OPEN_HARNESS_NETWORK_DIR", place("network")), ("OPEN_HARNESS_HOME", place("home"))];
    let program = env!("CARGO_BIN_EXE_open-harness");
    let chosen = Command::new(program).args(["memory", "use", &vault]).envs(env.clone()).current_dir(&dir).output().unwrap();
    assert!(chosen.status.success(), "{}", String::from_utf8_lossy(&chosen.stderr));

    harness_privacy::network::isolate_for_tests();
    let host = PluginHost::with_secrets(dir.join("home"), Arc::new(NoServices), Arc::new(MemorySecrets::default()));
    let preview = host.mcp_preview(&format!("\"{program}\" mcp")).unwrap();
    assert_eq!(preview["args"], json!(["mcp"]));
    let shown = host
        .mcp_probe(ServerSpec {
            name: "Memory".into(),
            program: preview["program"].as_str().unwrap().into(),
            args: vec!["mcp".into()],
            env: env.iter().map(|(key, value)| (key.to_string(), value.clone())).collect(),
        })
        .unwrap();
    let names: Vec<&str> = shown["manifest"]["mcp"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["mcpmemory_memory_search", "mcpmemory_memory_read", "mcpmemory_cookbook_status"]);

    host.mcp_add(&["mcpmemory_memory_read".to_string()]).unwrap();
    let ctx = Context::default();
    let text = host.call_tool("mcpmemory_memory_read", &json!({"id": &record.id[..8]}), &ctx, true).unwrap();
    assert!(text.contains("trà xanh") && text.contains("[EMAIL_1]"), "{text}");
    assert!(host.call_tool("mcpmemory_memory_read", &json!({"id": "khong-co"}), &ctx, true).is_err());
    host.remove("mcpmemory").unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
