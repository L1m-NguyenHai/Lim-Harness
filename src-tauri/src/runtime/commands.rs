//! Tauri commands for sessions, settings, models, the vault and agent setup.
use super::*;

#[tauri::command]
pub async fn model_context(runtime: State<'_, Arc<Runtime>>, model: String) -> Result<Option<usize>, String> {
    Ok(model_show(&runtime, model.trim()).await.as_ref().and_then(context_limit))
}

#[tauri::command]
pub fn get_snapshot(state: State<'_, Arc<Runtime>>) -> Result<Snapshot, String> {
    state.store.snapshot()
}

/// For the CLI's chats: the snapshot when something outside the app changed the database, else null.
#[tauri::command]
pub async fn get_changed_snapshot(state: State<'_, Arc<Runtime>>) -> Result<Option<Snapshot>, String> {
    state.store.changed_snapshot()
}

#[tauri::command]
pub fn create_session(state: State<'_, Arc<Runtime>>) -> Result<Session, String> {
    state.store.create_session()
}

#[tauri::command]
pub fn set_session_config(
    state: State<'_, Arc<Runtime>>,
    session_id: String,
    config: crate::storage::SessionConfig,
) -> Result<(), String> {
    state.store.set_session_config(&session_id, &config)
}

#[tauri::command]
pub fn delete_session(state: State<'_, Arc<Runtime>>, session_id: String) -> Result<Option<Session>, String> {
    // Holding the active-run lock keeps a new turn from starting while the rows are removed.
    let active = state.active.lock().map_err(|_| "Runtime không khả dụng")?;
    if active.contains_key(&session_id) {
        return Err("Phiên đang có lượt chạy; dừng trả lời trước khi xoá.".into());
    }
    let _control = state
        .memory_control
        .lock()
        .map_err(|_| "Memory không khả dụng")?;
    state
        .memory_cancel
        .send_modify(|value| *value = value.wrapping_add(1));
    state.store.delete_session(&session_id)
}

/// Settings → Reset dữ liệu DB (see Store::reset_data). Refused while a turn runs; pending
/// memory work is cancelled first. The Obsidian vault is not touched.
#[tauri::command]
pub fn reset_database(state: State<'_, Arc<Runtime>>, keep_backup: bool) -> Result<Option<String>, String> {
    let active = state.active.lock().map_err(|_| "Runtime không khả dụng")?;
    if !active.is_empty() {
        return Err("Đang có lượt chạy; dừng trả lời trước khi reset.".into());
    }
    let _control = state.memory_control.lock().map_err(|_| "Memory không khả dụng")?;
    crate::memory_runtime::invalidate(&state)?;
    state.store.reset_data(keep_backup)
}

#[tauri::command]
pub fn import_sessions(
    state: State<'_, Arc<Runtime>>,
    sessions: Vec<Session>,
) -> Result<(), String> {
    state.store.import_sessions(sessions)
}

#[tauri::command]
pub fn set_model(state: State<'_, Arc<Runtime>>, model: String) -> Result<(), String> {
    if model.len() > 200 || model.contains(['\r', '\n']) {
        return Err("Tên model không hợp lệ".into());
    }
    state.store.set_setting("model", model.trim())
}

#[tauri::command]
pub fn set_inference_settings(
    state: State<'_, Arc<Runtime>>,
    settings: InferenceSettings,
    context_size: usize,
) -> Result<(), String> {
    state.store.set_inference_config(&settings, context_size)
}

/// What the composer may send with these settings: text bytes (runtime::message_limit_bytes) and
/// the tokens a message with images may take (runtime::message_room).
#[tauri::command]
pub fn message_limit(settings: InferenceSettings, context_size: usize) -> Value {
    json!({"bytes": message_limit_bytes(context_size, &settings), "room": message_room(context_size, &settings)})
}

/// The AGENTS.md of the working folder, for the person to read: null when there is none.
/// `used` is how much of `text` fits these settings.
#[tauri::command]
pub fn project_rules_state(settings: InferenceSettings, context_size: usize) -> Result<Value, String> {
    if settings.agent_workspace.is_empty() {
        return Ok(Value::Null);
    }
    let root = crate::agent::workspace_root(&settings.agent_workspace)?;
    Ok(match harness_core::rules::read(&root)? {
        Some(rules) => {
            let used = harness_core::rules::fitting(&rules.text, rules_limit(context_size, &settings));
            json!({"state": rules.state, "digest": rules.digest, "used": used * 100 / rules.text.len().max(1), "text": rules.text})
        }
        None => Value::Null,
    })
}

/// Keeps whether the AGENTS.md the person was shown (`digest`) is used for this folder.
#[tauri::command]
pub fn project_rules_decide(folder: String, digest: String, allowed: bool) -> Result<(), String> {
    harness_core::rules::decide(&crate::agent::workspace_root(&folder)?, &digest, allowed)
}

/// The skills and agents of the working folder, for the person to read. `listed` is how many
/// skills fit in the model's instructions with these settings.
#[tauri::command]
pub fn project_extras_state(settings: InferenceSettings, context_size: usize) -> Result<Value, String> {
    // A folder that cannot be opened is already told by project_rules_state.
    let Ok(root) = crate::agent::workspace_root(&settings.agent_workspace) else { return Ok(Value::Null) };
    let found = harness_plugins::project::read(&root);
    if found.is_empty() && found.problems.is_empty() {
        return Ok(Value::Null);
    }
    let (_, listed) = harness_plugins::project::skills_prompt(&found.skills, skills_limit(context_size, &settings));
    let mut view = serde_json::to_value(found).map_err(|e| e.to_string())?;
    view["listed"] = json!(listed);
    Ok(view)
}

/// Keeps whether the skills and agents the person was shown (`digest`) are used for this folder.
#[tauri::command]
pub fn project_extras_decide(folder: String, digest: String, allowed: bool) -> Result<(), String> {
    harness_plugins::project::decide(&crate::agent::workspace_root(&folder)?, &digest, allowed)
}

#[tauri::command]
pub fn set_context_size(state: State<'_, Arc<Runtime>>, context_size: usize) -> Result<(), String> {
    if !crate::storage::CONTEXT_SIZES.contains(&context_size) {
        return Err("Context phải là 4K, 8K, 16K, 32K, 64K hoặc 128K token".into());
    }
    state
        .store
        .set_setting("context_size", &context_size.to_string())
}

#[tauri::command]
pub fn set_vault(state: State<'_, Arc<Runtime>>, path: String) -> Result<String, String> {
    let path = if path.trim().is_empty() {
        String::new()
    } else {
        vault::validate_vault_path(&path)?
    };
    let _control = state
        .memory_control
        .lock()
        .map_err(|_| "Memory không khả dụng")?;
    crate::memory_runtime::invalidate(&state)?;
    state.store.set_setting("vault", &path)?;
    Ok(path)
}

#[tauri::command]
pub async fn search_memory(
    state: State<'_, Arc<Runtime>>,
    query: String,
) -> Result<vault::VaultSearchResult, String> {
    let path = state.store.setting("vault")?;
    if path.is_empty() {
        return Err("Chưa chọn vault Obsidian".into());
    }
    tauri::async_runtime::spawn_blocking(move || vault::search_vault(&path, &query, 10))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(windows)]
pub(crate) fn ollama_installer() -> Option<std::path::PathBuf> {
    let path = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("Microsoft/WindowsApps/winget.exe");
    path.exists().then_some(path)
}

#[tauri::command]
pub async fn install_ollama() -> Result<(), String> {
    harness_privacy::network::connect(harness_privacy::network::Purpose::Download, "https://ollama.com", "ollama")?;
    #[cfg(windows)]
    {
        static INSTALL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _guard = INSTALL.try_lock().map_err(|_| "Ollama đang được cài.")?;
        let installer = ollama_installer().ok_or("Không tìm thấy WinGet. Dùng bộ cài Ollama chính thức.")?;
        let mut command = tokio::process::Command::new(installer);
        command.args(["install", "--id", "Ollama.Ollama", "--exact", "--source", "winget",
            "--scope", "user", "--silent", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"])
            .creation_flags(0x0800_0000).kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(600), command.output()).await
            .map_err(|_| "WinGet chưa hoàn tất trong 10 phút. Kiểm tra Ollama hoặc dùng bộ cài chính thức.")?
            .map_err(|e| format!("Không mở được WinGet: {e}"))?;
        if !output.status.success() {
            return Err(format!("WinGet kết thúc với mã {}. Thử bộ cài Ollama chính thức.", output.status));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    Err("Dùng bộ cài Ollama chính thức cho hệ điều hành của bạn.".into())
}

#[tauri::command]
pub async fn agent_setup_status(state: State<'_, Arc<Runtime>>) -> Result<Value, String> {
    let decision = state.store.setting("decision_model").ok().filter(|m| !m.trim().is_empty()).unwrap_or_else(|| crate::agent::DECISION_MODEL.to_string());
    let models = list_models(state).await;
    let has = |model: &str| models.as_ref().ok().map(|names| names.iter().any(|n| n == model || n.strip_suffix(":latest") == Some(model)));
    let installed = has(&decision);
    let embed = crate::embed::model();
    let embed_installed = has(&embed);
    #[cfg(windows)]
    let ollama_installer = ollama_installer().is_some();
    #[cfg(not(windows))]
    let ollama_installer = false;
    Ok(json!({
        "ollamaInstaller": ollama_installer,
        "decisionModel": decision,
        "decisionInstalled": installed,
        "embedModel": embed,
        "embedInstalled": embed_installed,
        "ollama": models.is_ok(),
        "searxng": crate::searxng::status(),
    }))
}

#[tauri::command]
pub async fn list_models(state: State<'_, Arc<Runtime>>) -> Result<Vec<String>, String> {
    state.ollama.answering_model_names().await
}

#[tauri::command]
pub async fn list_running_models(state: State<'_, Arc<Runtime>>) -> Result<Vec<String>, String> {
    state.ollama.running_model_names().await
}

/// Answer from the user's Allow/Deny on an agent step.
#[tauri::command]
pub fn resolve_approval(state: State<'_, Arc<Runtime>>, approval_id: String, allow: bool) -> Result<bool, String> {
    let sender = state.approvals.lock().map_err(|_| "Runtime không khả dụng")?.remove(&approval_id);
    Ok(sender.is_some_and(|sender| sender.send(allow).is_ok()))
}

/// The person's words for a question of the model; none: skipped.
#[tauri::command]
pub fn answer_question(state: State<'_, Arc<Runtime>>, question_id: String, answer: Option<String>) -> Result<bool, String> {
    let sender = state.questions.lock().map_err(|_| "Runtime không khả dụng")?.remove(&question_id);
    let answer = answer.map(|text| text.chars().take(2_000).collect());
    Ok(sender.is_some_and(|sender| sender.send(answer).is_ok()))
}

/// Manual "Thu gọn ngay": summarize older turns of an idle session now.
#[tauri::command]
pub async fn compact_session(state: State<'_, Arc<Runtime>>, session_id: String, model: String) -> Result<usize, String> {
    let _guard = Arc::clone(&state.model_gate).try_read_owned().map_err(|_| "Cookbook đang chuẩn bị model; thử lại sau.")?;
    if state.active.lock().map_err(|_| "Runtime không khả dụng")?.contains_key(&session_id) {
        return Err("Phiên đang chạy; đợi xong rồi thu gọn.".into());
    }
    let model = model.trim().to_string();
    if model.is_empty() {
        return Err("Chọn model Ollama để thu gọn.".into());
    }
    let (context_size, settings) = state.store.session_config(&session_id)?;
    let info = model_show(&state, &model).await;
    let context_size = info.as_ref().and_then(context_limit).map_or(context_size, |limit| context_size.min(limit));
    compact(&state, &session_id, &model, context_size, &settings, info.as_ref(), true).await.map(|count| count.unwrap_or(0))
}
