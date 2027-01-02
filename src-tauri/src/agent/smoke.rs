//! Debug smoke test of whole agent turns (moved from runtime.rs).
use crate::runtime::{continue_code, generate, Runtime};
use crate::storage::InferenceSettings;
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tauri::ipc::Channel;
use uuid::Uuid;

/// Debug smoke test of whole agent turns in the running app (real browser, real model):
/// `LIM_AGENT_SMOKE=<output file>`, `LIM_AGENT_SMOKE_PROMPTS="first|second|…"` (one session, so later
/// prompts see the earlier turns), `LIM_AGENT_MODEL` (default qwen3.5:2b), `LIM_DECISION_MODEL`
/// (stored as the decision_model setting of the test data), LIM_AGENT_SMOKE_AGENT=<agent id>
/// (`code`, or a plugin's agent; default `agent`) and LIM_AGENT_SMOKE_WORKSPACE (the project
/// folder), LIM_AGENT_SMOKE_APPROVE=1 (allow instead of deny).
#[cfg(debug_assertions)]
pub fn agent_smoke(runtime: Arc<Runtime>, output: std::path::PathBuf) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(6)).await;
        let prompts = std::env::var("LIM_AGENT_SMOKE_PROMPTS").unwrap_or_default();
        let model = std::env::var("LIM_AGENT_MODEL").unwrap_or_else(|_| "qwen3.5:2b".into());
        // LIM_AGENT_SMOKE_AGENT=<id> with LIM_AGENT_SMOKE_WORKSPACE=<folder>: that agent's turns there.
        let picked = std::env::var("LIM_AGENT_SMOKE_AGENT").unwrap_or_else(|_| "agent".into());
        let base = crate::agent::agents::by_id(&picked).base;
        let code = base == "code";
        let settings = InferenceSettings {
            agent: picked.clone(),
            agent_mode: base == "agent",
            code_mode: code,
            web_search: !code,
            agent_workspace: std::env::var("LIM_AGENT_SMOKE_WORKSPACE").unwrap_or_default(),
            // LIM_AGENT_SMOKE_NUM_PREDICT: the output limit of each run (default 2048).
            num_predict: std::env::var("LIM_AGENT_SMOKE_NUM_PREDICT").ok().and_then(|n| n.parse().ok()).unwrap_or(2048),
            ..Default::default()
        };
        // LIM_AGENT_SMOKE_CTX: the context window (default 16384), fitted to the agent as run_turn does.
        let context: usize = std::env::var("LIM_AGENT_SMOKE_CTX").ok().and_then(|n| n.parse().ok()).unwrap_or(16384);
        let (context, settings) = crate::agent::agents::select(&settings).fit(context, settings);
        // LIM_AGENT_SMOKE_APPROVE=1 allows every step that asks; otherwise they are denied.
        let approve = std::env::var("LIM_AGENT_SMOKE_APPROVE").is_ok_and(|a| a == "1");
        let mut log = format!("model {model}\nagent {}\n", crate::agent::agents::select(&settings).id);
        if let Ok(decider) = std::env::var("LIM_DECISION_MODEL") {
            let _ = runtime.store.set_setting("decision_model", &decider);
            log.push_str(&format!("decision model {decider}
"));
        }
        let Ok(session) = runtime.store.create_session() else { return };
        for prompt in prompts.split('|').map(str::trim).filter(|p| !p.is_empty()) {
            let run = Uuid::new_v4().to_string();
            let Ok((_, mut assistant)) = runtime.store.begin_with_memory_target(&session.id, &run, &model, prompt, None) else { break };
            let channel: Channel<Value> = Channel::new(|_| Ok(()));
            let (mut sequence, mut content, mut thinking, mut metrics) = (0, String::new(), String::new(), None);
            let deny = async {
                loop {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    let pending: Vec<String> = runtime.approvals.lock().map(|a| a.keys().cloned().collect()).unwrap_or_default();
                    // Nobody is there to answer a question.
                    if let Ok(mut questions) = runtime.questions.lock() {
                        for (_, sender) in questions.drain() {
                            let _ = sender.send(None);
                        }
                    }
                    for id in pending {
                        if let Some(sender) = runtime.approvals.lock().ok().and_then(|mut a| a.remove(&id)) {
                            let _ = sender.send(approve);
                        }
                    }
                }
            };
            let started = std::time::Instant::now();
            // LIM_AGENT_SMOKE_CONTINUE=n: a run stopped at the output limit is continued up to n
            // times, as "Tiếp tục" does.
            let continues: usize = std::env::var("LIM_AGENT_SMOKE_CONTINUE").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
            let result = tokio::select! {
                result = async {
                    let mut result = generate(&runtime, &session.id, &run, &model, prompt, context, &settings, &mut assistant, &channel, &mut sequence, &mut content, &mut thinking, &mut metrics).await;
                    for _ in 0..continues {
                        if !matches!(result, Ok(true)) || !code {
                            break;
                        }
                        log.push_str(&format!("  (Tiếp tục; {} ký tự đã viết)
", content.chars().count()));
                        result = continue_code(&runtime, &session.id, &run, &model, context, &settings, &mut assistant, &channel, &mut sequence, &mut content, &mut thinking, &mut metrics).await;
                    }
                    result
                } => result,
                _ = deny => unreachable!(),
            };
            assistant.text = content.clone();
            let status = match result { Ok(true) => "truncated", Ok(false) => "completed", Err(_) => "failed" };
            let _ = runtime.store.finish(&session.id, &assistant, status, result.as_ref().err().map(String::as_str));
            log.push_str(&format!("\n===== {prompt} ({} s, {status})\n", started.elapsed().as_secs()));
            if let Err(error) = &result {
                log.push_str(&format!("  error: {error}\n"));
            }
            for step in assistant.steps.iter().flatten() {
                let text = step["output"].as_str().unwrap_or_default();
                let output = if step["tool"] == "recent_context" { text.lines().filter(|l| l.contains("Hiểu yêu cầu")).collect::<Vec<_>>().join(" ") } else { text.lines().take(2).collect::<Vec<_>>().join(" | ") };
                log.push_str(&format!("  - [{}] {} -> {}\n", step["status"].as_str().unwrap_or_default(), step["title"].as_str().unwrap_or_default(), output.chars().take(200).collect::<String>()));
            }
            log.push_str(&format!("  answer: {}\n", content.replace('\n', " ").chars().take(300).collect::<String>()));
            let _ = std::fs::write(&output, &log);
        }
        log.push_str("\n===== done\n");
        let _ = std::fs::write(&output, &log);
    });
}
