//! In its own process: the local-only switch would stop the other tests' servers too.
use harness_plugins::{mcp::ServerSpec, secrets::MemorySecrets, Context, PluginHost, Services};
use serde_json::json;
use std::sync::Arc;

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
fn no_server_runs_while_nothing_may_leave() {
    let dir = std::env::temp_dir().join(format!("oh-mcp-local-{}", std::process::id()));
    std::env::set_var("OPEN_HARNESS_NETWORK_DIR", dir.join("network"));
    // A server already added; its program does not exist, so starting it would say so.
    let program = dir.join("nothing.exe").display().to_string();
    let plugin = dir.join("plugins").join("mcpdemo");
    std::fs::create_dir_all(&plugin).unwrap();
    let tool = json!({"remote": "read", "name": "mcpdemo_read", "description": "Read", "parameters": {"type": "object"}, "on": true});
    let manifest = json!({"id": "mcpdemo", "name": "Demo", "version": "1", "api": 1, "actions": [{"id": "refresh", "label": "x"}], "mcp": {"program": program, "tools": [tool]}});
    std::fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
    let host = PluginHost::with_secrets(dir.clone(), Arc::new(NoServices), Arc::new(MemorySecrets::default()));
    let ctx = Context::default();
    let spec = || ServerSpec { name: "New".into(), program: program.clone(), args: Vec::new(), env: Vec::new() };

    harness_privacy::network::set_local_only(true).unwrap();
    for refused in [host.call_tool("mcpdemo_read", &json!({}), &ctx, true), host.action("mcpdemo", "refresh", &ctx), host.mcp_probe(spec()).map(|v| v.to_string())] {
        assert!(refused.unwrap_err().contains("chỉ chạy trên máy"));
    }
    harness_privacy::network::set_local_only(false).unwrap();
    assert!(host.call_tool("mcpdemo_read", &json!({}), &ctx, true).unwrap_err().contains("Không chạy được"));
    std::fs::remove_dir_all(dir).unwrap();
}
