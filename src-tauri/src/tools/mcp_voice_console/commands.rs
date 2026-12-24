use std::sync::Arc;

use tauri::{AppHandle, State};
use tokio_util::sync::CancellationToken;

use crate::app::context::AppContext;
use crate::tools::mcp_voice_console::agent::events::RunEvent;
use crate::tools::mcp_voice_console::agent::provider::list_llm_options;
use crate::tools::mcp_voice_console::agent::r#loop::{run_agent, ActiveRun};
use crate::tools::mcp_voice_console::import_export::import_mcp_servers;
use crate::tools::mcp_voice_console::mcp::manager::emit_status;
use crate::tools::mcp_voice_console::secrets::{delete_server_secrets, save_secret};
use crate::tools::mcp_voice_console::state::McpVoiceConsoleState;
use crate::tools::mcp_voice_console::store::McpStore;
use crate::tools::mcp_voice_console::setup_guides::resolve_setup_guide;
use crate::tools::mcp_voice_console::types::{
    McpAgentLlmOption, McpChatDetail, McpChatSummary, McpConsoleSettings,
    McpConsoleSettingsResponse, McpServerListItem, McpServerSetupGuide, McpToolInfo, RunSummary,
    SecretPairInput, ServerConfig, ServerConfigInput,
};

fn mcp_state(ctx: &State<'_, Arc<AppContext>>) -> Result<Arc<McpVoiceConsoleState>, String> {
    Ok(Arc::clone(&ctx.mcp_voice_console))
}

async fn persist_secrets(server_id: &str, env: &[SecretPairInput], headers: &[SecretPairInput]) {
    for pair in env.iter().chain(headers.iter()) {
        if let Some(value) = pair.value.as_ref().map(|value| value.trim()).filter(|value| !value.is_empty()) {
            let _ = save_secret(server_id, &pair.key, value);
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn resolve_mcp_server_setup_guide(
    input: ServerConfigInput,
) -> Result<McpServerSetupGuide, String> {
    let guide_id = resolve_setup_guide(&input).as_str().to_string();
    Ok(McpServerSetupGuide { guide_id })
}

#[tauri::command]
#[specta::specta]
pub async fn list_mcp_servers(
    ctx: State<'_, Arc<AppContext>>,
) -> Result<Vec<McpServerListItem>, String> {
    let state = mcp_state(&ctx)?;
    state.manager.refresh_live_health().await;
    Ok(state.manager.list_items().await)
}

#[tauri::command]
#[specta::specta]
pub async fn reconnect_mcp_servers(
    app: AppHandle,
    ctx: State<'_, Arc<AppContext>>,
) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    state.manager.connect_missing_enabled(&app).await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn add_mcp_server(
    app: AppHandle,
    ctx: State<'_, Arc<AppContext>>,
    input: ServerConfigInput,
) -> Result<ServerConfig, String> {
    let state = mcp_state(&ctx)?;
    let id = uuid::Uuid::new_v4().to_string();
    persist_secrets(&id, &input.env, &input.headers).await;
    let config = McpStore::input_to_config(id.clone(), input);
    state.store.upsert_server(&config)?;
    state.manager.reload_configs(state.store.list_servers()?).await;
    if config.enabled {
        state.manager.connect_with_retry(&id).await?;
    }
    emit_status(&app, &id);
    Ok(config)
}

#[tauri::command]
#[specta::specta]
pub async fn update_mcp_server(
    app: AppHandle,
    ctx: State<'_, Arc<AppContext>>,
    id: String,
    input: ServerConfigInput,
) -> Result<ServerConfig, String> {
    let state = mcp_state(&ctx)?;
    persist_secrets(&id, &input.env, &input.headers).await;
    let config = ServerConfig {
        id: id.clone(),
        ..McpStore::input_to_config(id.clone(), input)
    };
    state.store.upsert_server(&config)?;
    state.manager.reload_configs(state.store.list_servers()?).await;
    if config.enabled {
        state.manager.connect_with_retry(&id).await?;
    } else {
        state.manager.disconnect(&id).await;
    }
    emit_status(&app, &id);
    Ok(config)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_mcp_server(
    app: AppHandle,
    ctx: State<'_, Arc<AppContext>>,
    id: String,
) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    if let Some(config) = state.store.get_server(&id)? {
        delete_server_secrets(&id, &config.env_keys, &config.header_keys);
    }
    state.manager.disconnect(&id).await;
    state.store.delete_server(&id)?;
    state.manager.reload_configs(state.store.list_servers()?).await;
    emit_status(&app, &id);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn set_mcp_server_enabled(
    app: AppHandle,
    ctx: State<'_, Arc<AppContext>>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    let mut config = state
        .store
        .get_server(&id)?
        .ok_or_else(|| "tools.mcpVoiceConsole.serverNotFound".to_string())?;
    config.enabled = enabled;
    state.store.upsert_server(&config)?;
    state.manager.reload_configs(state.store.list_servers()?).await;
    state.manager.set_enabled(&app, &id, enabled).await?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn list_mcp_server_tools(
    ctx: State<'_, Arc<AppContext>>,
    server_id: String,
) -> Result<Vec<McpToolInfo>, String> {
    let state = mcp_state(&ctx)?;
    state.manager.list_tools(&server_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn set_mcp_tools_enabled(
    ctx: State<'_, Arc<AppContext>>,
    server_id: String,
    disabled_tools: Vec<String>,
) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    state
        .manager
        .set_disabled_tools(&server_id, disabled_tools.clone())
        .await?;
    if let Some(mut config) = state.store.get_server(&server_id)? {
        config.disabled_tools = disabled_tools;
        state.store.upsert_server(&config)?;
        state.manager.reload_configs(state.store.list_servers()?).await;
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn import_mcp_servers_command(
    app: AppHandle,
    ctx: State<'_, Arc<AppContext>>,
    json: String,
) -> Result<Vec<ServerConfig>, String> {
    let state = mcp_state(&ctx)?;
    let inputs = import_mcp_servers(&json)?;
    let mut created = Vec::new();
    for input in inputs {
        let id = uuid::Uuid::new_v4().to_string();
        persist_secrets(&id, &input.env, &input.headers).await;
        let config = McpStore::input_to_config(id.clone(), input);
        state.store.upsert_server(&config)?;
        created.push(config);
    }
    state.manager.reload_configs(state.store.list_servers()?).await;
    for config in &created {
        if config.enabled {
            let _ = state.manager.connect_with_retry(&config.id).await;
            emit_status(&app, &config.id);
        }
    }
    emit_status(&app, "import");
    Ok(created)
}

#[tauri::command]
#[specta::specta]
pub async fn list_mcp_agent_llm_options(
    ctx: State<'_, Arc<AppContext>>,
) -> Result<Vec<McpAgentLlmOption>, String> {
    let settings = ctx
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();
    list_llm_options(&settings)
}

#[tauri::command]
#[specta::specta]
pub async fn get_mcp_console_settings(
    ctx: State<'_, Arc<AppContext>>,
    llm_option_id: String,
) -> Result<McpConsoleSettingsResponse, String> {
    let state = mcp_state(&ctx)?;
    state.store.get_settings_for_llm(&llm_option_id)
}

#[tauri::command]
#[specta::specta]
pub async fn save_mcp_console_settings(
    ctx: State<'_, Arc<AppContext>>,
    llm_option_id: String,
    settings: McpConsoleSettings,
) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    state.store.save_settings_for_llm(&llm_option_id, &settings)
}

#[tauri::command]
#[specta::specta]
pub async fn list_mcp_runs(
    ctx: State<'_, Arc<AppContext>>,
    limit: Option<u32>,
) -> Result<Vec<RunSummary>, String> {
    let state = mcp_state(&ctx)?;
    state.store.list_runs(limit.unwrap_or(50))
}

#[tauri::command]
#[specta::specta]
pub async fn get_mcp_run_events(
    ctx: State<'_, Arc<AppContext>>,
    run_id: String,
) -> Result<Vec<RunEvent>, String> {
    let state = mcp_state(&ctx)?;
    state.store.get_run_events(&run_id)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_mcp_run(
    ctx: State<'_, Arc<AppContext>>,
    run_id: String,
) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    state.store.delete_run(&run_id)
}

#[tauri::command]
#[specta::specta]
pub async fn clear_mcp_runs(ctx: State<'_, Arc<AppContext>>) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    state.store.clear_runs()
}

#[tauri::command]
#[specta::specta]
pub async fn create_mcp_chat(
    ctx: State<'_, Arc<AppContext>>,
    title: String,
    llm_option_id: String,
) -> Result<McpChatSummary, String> {
    let state = mcp_state(&ctx)?;
    state.store.create_chat(&title, &llm_option_id)
}

#[tauri::command]
#[specta::specta]
pub async fn list_mcp_chats(ctx: State<'_, Arc<AppContext>>) -> Result<Vec<McpChatSummary>, String> {
    let state = mcp_state(&ctx)?;
    state.store.list_chats()
}

#[tauri::command]
#[specta::specta]
pub async fn get_mcp_chat(
    ctx: State<'_, Arc<AppContext>>,
    chat_id: String,
) -> Result<McpChatDetail, String> {
    let state = mcp_state(&ctx)?;
    state
        .store
        .get_chat(&chat_id)?
        .ok_or_else(|| "tools.mcpVoiceConsole.chatNotFound".to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn delete_mcp_chat(
    ctx: State<'_, Arc<AppContext>>,
    chat_id: String,
) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    state.store.delete_chat(&chat_id)
}

#[tauri::command]
#[specta::specta]
pub async fn save_mcp_chat_feed(
    ctx: State<'_, Arc<AppContext>>,
    chat_id: String,
    feed: serde_json::Value,
) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    state.store.save_chat_feed(&chat_id, &feed)
}

#[tauri::command]
#[specta::specta]
pub async fn start_mcp_run(
    app: AppHandle,
    ctx: State<'_, Arc<AppContext>>,
    chat_id: String,
    prompt: String,
    llm_option_id: String,
    on_event: tauri::ipc::Channel<RunEvent>,
) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    if state.active_run.lock().await.is_some() {
        return Err("tools.mcpVoiceConsole.runBusy".to_string());
    }
    if state.store.get_chat(&chat_id)?.is_none() {
        return Err("tools.mcpVoiceConsole.chatNotFound".to_string());
    }

    let settings = state.store.effective_settings_for_run(&llm_option_id)?;
    let app_settings = ctx
        .controller
        .lock()
        .map_err(|_| "application controller lock poisoned".to_string())?
        .settings()
        .clone();

    #[cfg(feature = "local-llm")]
    if let Ok(kind) =
        crate::tools::mcp_voice_console::agent::provider::resolve_local_model(&app_settings, &llm_option_id)
    {
        if let Err(message) =
            crate::llm::engine::ensure_llama_cpu_only_env(kind, app_settings.ui_locale)
        {
            *state.active_run.lock().await = None;
            return Err(message);
        }
    }

    let active = Arc::new(ActiveRun {
        chat_id: chat_id.clone(),
        cancel: CancellationToken::new(),
        confirm_waiters: tokio::sync::Mutex::new(std::collections::HashMap::new()),
        tool_consent_session: std::sync::atomic::AtomicBool::new(false),
    });
    *state.active_run.lock().await = Some(Arc::clone(&active));

    let run_ctx = Arc::clone(&*ctx);
    let manager = Arc::clone(&state.manager);
    let store = Arc::clone(&state.store);
    let chat_id_spawn = chat_id.clone();
    let mcp_state = Arc::clone(&ctx.mcp_voice_console);

    tauri::async_runtime::spawn(async move {
        let result = run_agent(
            run_ctx,
            manager,
            store,
            settings,
            app_settings,
            llm_option_id,
            chat_id_spawn,
            prompt,
            on_event,
            active,
        )
        .await;
        *mcp_state.active_run.lock().await = None;
        if let Err(error) = result {
            tracing::warn!("mcp run failed: {error}");
        }
        let _ = app;
    });

    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn is_mcp_run_active(ctx: State<'_, Arc<AppContext>>) -> Result<bool, String> {
    let state = mcp_state(&ctx)?;
    let active = state.active_run.lock().await.is_some();
    Ok(active)
}

#[tauri::command]
#[specta::specta]
pub async fn abort_mcp_run(ctx: State<'_, Arc<AppContext>>) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    if let Some(active) = state.active_run.lock().await.clone() {
        active.cancel.cancel();
    }
    crate::llm::engine::request_generation_abort();
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn confirm_mcp_tool_call(
    ctx: State<'_, Arc<AppContext>>,
    call_id: String,
    allow: bool,
) -> Result<(), String> {
    let state = mcp_state(&ctx)?;
    let active = state
        .active_run
        .lock()
        .await
        .clone()
        .ok_or_else(|| "tools.mcpVoiceConsole.runNotActive".to_string())?;
    if let Some(tx) = active.confirm_waiters.lock().await.remove(&call_id) {
        let _ = tx.send(allow);
    }
    if allow {
        active
            .tool_consent_session
            .store(true, std::sync::atomic::Ordering::Relaxed);
        state.store.set_tool_consent_granted(true)?;
    }
    Ok(())
}
