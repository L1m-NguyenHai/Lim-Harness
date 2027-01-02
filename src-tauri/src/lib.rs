mod agent;
mod airllm;
mod browser;
mod catalog;
mod characters;
mod chatgpt;
mod cookbook;
mod documents;
mod embed;
mod image_text;
mod images;
mod memory;
mod memory_runtime;
mod decision;
mod memory_gate;
mod ner;
mod panels;
mod plugins;
mod privacy;
mod providers;
mod report;
mod runtime;
mod searxng;
mod storage;
mod vault;
mod vault_setup;
mod webext;
pub use webext::native_host;
use std::sync::Arc;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// Every command goes through here: a call from a plugin panel (or any page with an opaque origin)
/// is refused before the command runs. See `panels::foreign_caller`.
fn guarded<R: tauri::Runtime>(
    handler: impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        let origin = invoke.message.headers().get("origin").and_then(|v| v.to_str().ok());
        if panels::foreign_caller(origin) {
            invoke.resolver.reject("Lệnh này chỉ dùng được từ cửa sổ chính của app.");
            return true;
        }
        handler(invoke)
    }
}

pub fn run() {
    tauri::Builder::default()
        // Plugin panels' own files, sandboxed (panels.rs).
        .register_uri_scheme_protocol("plugin", |_ctx, request| panels::protocol(&request))
        .setup(|app| {
            harness_privacy::network::set_surface("desktop");
            browser::init(app.handle().clone());
            #[cfg(debug_assertions)]
            if let Some(path) = std::env::var_os("LIM_BROWSER_SMOKE") {
                browser::smoke(path.into());
            }
            let directory = app.path().app_data_dir()?;
            // Debug smoke tests use a separate database without changing the user's app data.
            #[cfg(debug_assertions)]
            let directory = match std::env::var_os("LIM_HARNESS_TEST_DATA") {
                Some(path) => {
                    let path = std::path::PathBuf::from(path);
                    if !path.is_absolute() {
                        return Err(std::io::Error::other(
                            "LIM_HARNESS_TEST_DATA must be absolute",
                        )
                        .into());
                    }
                    path
                }
                None => directory,
            };
            std::fs::create_dir_all(&directory)?;
            webext::start(app.handle().clone(), &directory);
            characters::init(&directory);
            let store = storage::Store::open(&directory.join("harness.sqlite3"))
                .map_err(std::io::Error::other)?;
            app.manage(chatgpt::ChatGpt::new(&store));
            let runtime = runtime::Runtime::new(store).map_err(std::io::Error::other)?;
            let runtime = Arc::new(runtime);
            memory_runtime::start_worker(Arc::clone(&runtime));
            #[cfg(debug_assertions)]
            if let Some(path) = std::env::var_os("LIM_AGENT_SMOKE") {
                agent::smoke::agent_smoke(Arc::clone(&runtime), path.into());
            }
            plugins::init(Arc::clone(&runtime));
            app.manage(runtime);
            app.manage(report::Reports::default());
            app.manage(ner::Ner::default());
            app.manage(Arc::new(cookbook::Cookbook::new()));
            // Local SearXNG for agent web search lives as long as the app (see searxng.rs).
            std::thread::spawn(searxng::start);
            Ok(())
        })
        .invoke_handler(guarded(tauri::generate_handler![
            airllm::airllm_status,
            airllm::airllm_task,
            airllm::airllm_stop,
            chatgpt::chatgpt_status,
            chatgpt::chatgpt_models,
            chatgpt::chatgpt_preview,
            chatgpt::chatgpt_sign_in,
            chatgpt::chatgpt_sign_out,
            chatgpt::chatgpt_test,
            plugins::plugin_list,
            plugins::plugin_install,
            plugins::plugin_install_bundled,
            plugins::plugin_remove,
            plugins::plugin_set_enabled,
            plugins::plugin_configure,
            plugins::plugin_action,
            plugins::plugin_audit,
            plugins::plugin_egress,
            plugins::mcp_preview,
            plugins::mcp_probe,
            plugins::mcp_cancel,
            plugins::mcp_add,
            plugins::mcp_set_tools,
            providers::provider_list,
            providers::provider_connect,
            providers::provider_logout,
            providers::provider_models,
            providers::provider_test,
            ner::network_state,
            ner::set_local_only,
            plugins::plugin_listen_start,
            plugins::plugin_listen_stop,
            plugins::plugin_listen_status,
            characters::character_list,
            characters::character_save,
            characters::character_remove,
            characters::character_select,
            panels::plugin_panels,
            panels::plugin_panel_open,
            panels::plugin_panel_pick,
            panels::plugin_panel_file,
            panels::plugin_panel_save,
            plugins::plugin_install_base,
            report::report_search,
            report::report_draft,
            report::report_preview,
            report::report_resolve,
            report::report_audit,
            image_text::read_images,
            image_text::online_preview,
            ner::ner_status,
            ner::ner_install,
            ner::ner_install_onnx,
            ner::ner_set_engine,
            ner::ner_set_enabled,
            ner::ner_benchmark,
            documents::extract_document,
            images::message_image,
            ner::ner_configure,
            ner::privacy_log,
            ner::sent_request,
            agent::agents::agent_list,
            runtime::get_snapshot,
            runtime::get_changed_snapshot,
            runtime::create_session,
            runtime::delete_session,
            runtime::reset_database,
            runtime::set_session_config,
            runtime::import_sessions,
            runtime::set_model,
            runtime::set_inference_settings,
            runtime::set_context_size,
            runtime::message_limit,
            runtime::project_rules_state,
            runtime::project_rules_decide,
            runtime::project_extras_state,
            runtime::project_extras_decide,
            runtime::set_vault,
            vault_setup::initialize_memory_vault,
            vault_setup::open_memory_obsidian,
            vault_setup::obsidian_status,
            vault_setup::install_obsidian,
            vault_setup::launch_obsidian,
            runtime::search_memory,
            memory_runtime::get_memory_snapshot,
            memory_runtime::memory_store_status,
            memory_runtime::set_memory_store,
            memory_runtime::copy_memories,
            memory_runtime::database_schema,
            memory_runtime::configure_memory,
            memory_runtime::create_memory,
            memory_runtime::update_memory,
            memory_runtime::read_memory,
            memory_runtime::retry_memory_job,
            runtime::list_models,
            runtime::list_running_models,
            runtime::agent_setup_status,
            decision::decision_models,
            decision::decision_select,
            decision::decision_cases,
            decision::decision_try,
            decision::decision_send,
            runtime::install_ollama,
            searxng::install_searxng,
            searxng::start_searxng,
            runtime::start_turn,
            runtime::continue_turn,
            runtime::resolve_approval,
            runtime::answer_question,
            agent::tool::jobs::background_jobs,
            agent::tool::jobs::background_stop,
            runtime::compact_session,
            runtime::model_context,
            runtime::cancel_turn,
            cookbook::cookbook_snapshot,
            cookbook::start_model_setup,
            cookbook::cancel_model_setup,
            cookbook::unload_model,
            cookbook::delete_model,
            catalog::get_model_catalog,
            catalog::get_model_variants,
            catalog::search_model_catalog,
            browser::browser_state,
            browser::browser_set_bounds,
            browser::browser_open,
            browser::browser_nav,
            browser::browser_select,
            browser::browser_close,
            browser::browser_focus_main,
            webext::setup::webext_state,
            webext::setup::webext_install,
            webext::setup::webext_remove,
            webext::setup::webext_unshare,
            webext::tabs::webext_always,
            webext::tabs::webext_forget
        ]))
        .build(tauri::generate_context!())
        .expect("failed to build Lim Harness")
        .run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                airllm::airllm_stop();
                searxng::stop();
                agent::tool::jobs::stop_all();
                plugins::stop_listeners();
                plugins::stop_servers();
            }
        });
}
