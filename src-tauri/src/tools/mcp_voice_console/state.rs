use std::sync::Arc;

use tokio::sync::Mutex;

use tauri::AppHandle;

use crate::tools::mcp_voice_console::agent::r#loop::ActiveRun;
use crate::tools::mcp_voice_console::mcp::manager::McpManager;
use crate::tools::mcp_voice_console::store::McpStore;

pub struct McpVoiceConsoleState {
    pub store: Arc<McpStore>,
    pub manager: Arc<McpManager>,
    pub active_run: Mutex<Option<Arc<ActiveRun>>>,
}

impl McpVoiceConsoleState {
    pub fn new() -> Result<Self, String> {
        let store = Arc::new(McpStore::open().map_err(|error| error.to_string())?);
        let connect_timeout_sec = store.connect_timeout_sec()?;
        let manager = Arc::new(McpManager::new(connect_timeout_sec));
        Ok(Self {
            store,
            manager,
            active_run: Mutex::new(None),
        })
    }

    pub async fn bootstrap(&self, app: &AppHandle) -> Result<(), String> {
        let configs = self.store.list_servers()?;
        self.manager.reload_configs(configs).await;
        self.manager.connect_all_enabled(app).await;
        Ok(())
    }
}
