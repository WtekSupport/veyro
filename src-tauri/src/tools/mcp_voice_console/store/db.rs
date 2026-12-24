use std::path::PathBuf;
use std::sync::Mutex;

use rusqlite::{params, Connection};
use serde_json;

use crate::error::ConfigError;
use crate::settings::default_data_storage_root;
use crate::tools::mcp_voice_console::agent::events::RunEvent;
use crate::tools::mcp_voice_console::agent::profile_defaults::default_llm_agent_profile;
use crate::tools::mcp_voice_console::types::{
    McpChatDetail, McpChatSummary, McpConsoleSettings, McpConsoleSettingsResponse,
    McpConsoleSettingsStore, RunStatus, RunSummary, ServerConfig, ServerConfigInput,
};

const SUBDIR: &str = "mcp_voice_console";

pub struct McpStore {
    conn: Mutex<Connection>,
}

impl McpStore {
    pub fn open() -> Result<Self, ConfigError> {
        let dir = default_data_storage_root()?.join(SUBDIR);
        std::fs::create_dir_all(&dir).map_err(|error| ConfigError::Write(error.to_string()))?;
        let path = dir.join("db.sqlite");
        let conn = Connection::open(&path).map_err(|error| ConfigError::Write(error.to_string()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|error| ConfigError::Write(error.to_string()))?;
        let store = Self {
            conn: Mutex::new(conn),
        };
        store.migrate()?;
        Ok(store)
    }

    pub fn db_path(&self) -> PathBuf {
        default_data_storage_root()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(SUBDIR)
            .join("db.sqlite")
    }

    fn migrate(&self) -> Result<(), ConfigError> {
        {
            let conn = self
                .conn
                .lock()
                .map_err(|_| ConfigError::Write("mcp store lock poisoned".to_string()))?;
            conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS servers (
                id TEXT PRIMARY KEY,
                json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS runs (
                id TEXT PRIMARY KEY,
                prompt TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                status TEXT NOT NULL,
                server_ids_json TEXT NOT NULL,
                llm_option_id TEXT NOT NULL,
                final_text TEXT
            );
            CREATE TABLE IF NOT EXISTS run_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                run_id TEXT NOT NULL,
                seq INTEGER NOT NULL,
                json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS chats (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                updated_at_ms INTEGER NOT NULL,
                llm_option_id TEXT NOT NULL,
                openai_messages_json TEXT NOT NULL,
                local_transcript_json TEXT NOT NULL,
                feed_json TEXT NOT NULL
            );
            ",
            )
            .map_err(|error| ConfigError::Write(error.to_string()))?;
        }
        self.seed_default_servers()?;
        self.migrate_blender_server_launch()?;
        Ok(())
    }

    fn migrate_blender_server_launch(&self) -> Result<(), ConfigError> {
        let servers = self
            .list_servers()
            .map_err(|error| ConfigError::Write(error))?;
        for mut config in servers {
            let before = config.args.clone();
            crate::tools::mcp_voice_console::store::default_servers::normalize_blender_server_config(
                &mut config,
            );
            if config.args != before {
                self.upsert_server(&config)
                    .map_err(|error| ConfigError::Write(error))?;
            }
        }
        Ok(())
    }

    fn seed_default_servers(&self) -> Result<(), ConfigError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| ConfigError::Write("mcp store lock poisoned".to_string()))?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM servers", [], |row| row.get(0))
            .map_err(|error| ConfigError::Write(error.to_string()))?;
        drop(conn);
        if count > 0 {
            return Ok(());
        }
        let config = crate::tools::mcp_voice_console::store::default_servers::blender_mcp_server();
        self.upsert_server(&config)
            .map_err(|error| ConfigError::Write(error))?;
        Ok(())
    }

    pub fn list_servers(&self) -> Result<Vec<ServerConfig>, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        let mut stmt = conn
            .prepare("SELECT json FROM servers ORDER BY rowid")
            .map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|error| error.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            let json: String = row.map_err(|error| error.to_string())?;
            let config: ServerConfig =
                serde_json::from_str(&json).map_err(|error| error.to_string())?;
            out.push(config);
        }
        Ok(out)
    }

    pub fn get_server(&self, id: &str) -> Result<Option<ServerConfig>, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        let mut stmt = conn
            .prepare("SELECT json FROM servers WHERE id = ?1")
            .map_err(|error| error.to_string())?;
        let mut rows = stmt
            .query(params![id])
            .map_err(|error| error.to_string())?;
        if let Some(row) = rows.next().map_err(|error| error.to_string())? {
            let json: String = row.get(0).map_err(|error| error.to_string())?;
            return serde_json::from_str(&json).map_err(|error| error.to_string());
        }
        Ok(None)
    }

    pub fn upsert_server(&self, config: &ServerConfig) -> Result<(), String> {
        let json = serde_json::to_string(config).map_err(|error| error.to_string())?;
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        conn.execute(
            "INSERT INTO servers (id, json) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET json = excluded.json",
            params![config.id, json],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn delete_server(&self, id: &str) -> Result<(), String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        conn.execute("DELETE FROM servers WHERE id = ?1", params![id])
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn input_to_config(id: String, input: ServerConfigInput) -> ServerConfig {
        ServerConfig {
            id,
            name: input.name,
            transport: input.transport,
            command: input.command,
            args: input.args,
            env_keys: input.env.iter().map(|pair| pair.key.clone()).collect(),
            cwd: input.cwd,
            url: input.url,
            header_keys: input.headers.iter().map(|pair| pair.key.clone()).collect(),
            enabled: input.enabled,
            confirm_mode: input.confirm_mode,
            disabled_tools: input.disabled_tools,
        }
    }

    fn load_settings_store(&self) -> Result<McpConsoleSettingsStore, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        let mut stmt = conn
            .prepare("SELECT value FROM settings WHERE key = 'console'")
            .map_err(|error| error.to_string())?;
        let mut rows = stmt.query([]).map_err(|error| error.to_string())?;
        if let Some(row) = rows.next().map_err(|error| error.to_string())? {
            let value: String = row.get(0).map_err(|error| error.to_string())?;
            return parse_settings_store(&value);
        }
        Ok(McpConsoleSettingsStore::default())
    }

    fn save_settings_store(&self, store: &McpConsoleSettingsStore) -> Result<(), String> {
        let json = serde_json::to_string(store).map_err(|error| error.to_string())?;
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('console', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn get_settings_for_llm(
        &self,
        llm_option_id: &str,
    ) -> Result<McpConsoleSettingsResponse, String> {
        let store = self.load_settings_store()?;
        let recommended = default_llm_agent_profile(llm_option_id);
        let using_model_defaults = !store.llm_profiles_saved.contains(llm_option_id);
        let profile = if using_model_defaults {
            recommended.clone()
        } else {
            store
                .llm_profiles
                .get(llm_option_id)
                .cloned()
                .unwrap_or_else(|| recommended.clone())
        };
        Ok(McpConsoleSettingsResponse {
            settings: McpConsoleSettings::from_profile_and_shared(profile, store.shared.clone()),
            using_model_defaults,
            recommended,
        })
    }

    pub fn save_settings_for_llm(
        &self,
        llm_option_id: &str,
        settings: &McpConsoleSettings,
    ) -> Result<(), String> {
        let mut store = self.load_settings_store()?;
        store.shared = settings.shared_settings();
        store
            .llm_profiles
            .insert(llm_option_id.to_string(), settings.llm_profile());
        store.llm_profiles_saved.insert(llm_option_id.to_string());
        self.save_settings_store(&store)
    }

    pub fn effective_settings_for_run(
        &self,
        llm_option_id: &str,
    ) -> Result<McpConsoleSettings, String> {
        Ok(self.get_settings_for_llm(llm_option_id)?.settings)
    }

    /// Legacy helper (OpenAI profile). Prefer `get_settings_for_llm`.
    pub fn get_settings(&self) -> Result<McpConsoleSettings, String> {
        self.effective_settings_for_run("openai")
    }

    /// Legacy helper (saves OpenAI profile). Prefer `save_settings_for_llm`.
    pub fn save_settings(&self, settings: &McpConsoleSettings) -> Result<(), String> {
        self.save_settings_for_llm("openai", settings)
    }

    pub fn connect_timeout_sec(&self) -> Result<u32, String> {
        Ok(self
            .load_settings_store()?
            .shared
            .connect_timeout_sec
            .max(1))
    }

    pub fn set_tool_consent_granted(&self, granted: bool) -> Result<(), String> {
        let mut store = self.load_settings_store()?;
        if store.shared.tool_consent_granted == granted {
            return Ok(());
        }
        store.shared.tool_consent_granted = granted;
        self.save_settings_store(&store)
    }

    pub fn insert_run(&self, summary: &RunSummary) -> Result<(), String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        let servers = serde_json::to_string(&summary.server_ids).map_err(|error| error.to_string())?;
        conn.execute(
            "INSERT INTO runs (id, prompt, created_at_ms, status, server_ids_json, llm_option_id, final_text)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                summary.id,
                summary.prompt,
                summary.created_at_ms,
                status_str(summary.status),
                servers,
                summary.llm_option_id,
                summary.final_text,
            ],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn update_run_status(
        &self,
        id: &str,
        status: RunStatus,
        final_text: Option<&str>,
    ) -> Result<(), String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        conn.execute(
            "UPDATE runs SET status = ?2, final_text = COALESCE(?3, final_text) WHERE id = ?1",
            params![id, status_str(status), final_text],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn append_run_event(&self, run_id: &str, seq: u32, event: &RunEvent) -> Result<(), String> {
        let json = serde_json::to_string(event).map_err(|error| error.to_string())?;
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        conn.execute(
            "INSERT INTO run_events (run_id, seq, json) VALUES (?1, ?2, ?3)",
            params![run_id, seq, json],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn list_runs(&self, limit: u32) -> Result<Vec<RunSummary>, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, prompt, created_at_ms, status, server_ids_json, llm_option_id, final_text
                 FROM runs ORDER BY created_at_ms DESC LIMIT ?1",
            )
            .map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map(params![limit], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            })
            .map_err(|error| error.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            let (id, prompt, created_at_ms, status, servers_json, llm_option_id, final_text) =
                row.map_err(|error| error.to_string())?;
            let server_ids: Vec<String> =
                serde_json::from_str(&servers_json).unwrap_or_default();
            out.push(RunSummary {
                id,
                prompt,
                created_at_ms,
                status: parse_status(&status),
                server_ids,
                llm_option_id,
                final_text,
            });
        }
        Ok(out)
    }

    pub fn get_run_events(&self, run_id: &str) -> Result<Vec<RunEvent>, String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        let mut stmt = conn
            .prepare("SELECT json FROM run_events WHERE run_id = ?1 ORDER BY seq")
            .map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map(params![run_id], |row| row.get::<_, String>(0))
            .map_err(|error| error.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            let json: String = row.map_err(|error| error.to_string())?;
            let event: RunEvent = serde_json::from_str(&json).map_err(|error| error.to_string())?;
            out.push(event);
        }
        Ok(out)
    }

    pub fn delete_run(&self, id: &str) -> Result<(), String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        conn.execute("DELETE FROM run_events WHERE run_id = ?1", params![id])
            .map_err(|error| error.to_string())?;
        conn.execute("DELETE FROM runs WHERE id = ?1", params![id])
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn clear_runs(&self) -> Result<(), String> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| store_lock_err())?;
        conn.execute("DELETE FROM run_events", [])
            .map_err(|error| error.to_string())?;
        conn.execute("DELETE FROM runs", [])
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn create_chat(&self, title: &str, llm_option_id: &str) -> Result<McpChatSummary, String> {
        let id = uuid::Uuid::new_v4().to_string();
        let now = chat_time_ms();
        let conn = self.conn.lock().map_err(|_| store_lock_err())?;
        conn.execute(
            "INSERT INTO chats (id, title, created_at_ms, updated_at_ms, llm_option_id, openai_messages_json, local_transcript_json, feed_json)
             VALUES (?1, ?2, ?3, ?3, ?4, '[]', '', '[]')",
            params![id, title, now, llm_option_id],
        )
        .map_err(|error| error.to_string())?;
        Ok(McpChatSummary {
            id,
            title: title.to_string(),
            created_at_ms: now,
            updated_at_ms: now,
            llm_option_id: llm_option_id.to_string(),
        })
    }

    pub fn list_chats(&self) -> Result<Vec<McpChatSummary>, String> {
        let conn = self.conn.lock().map_err(|_| store_lock_err())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, title, created_at_ms, updated_at_ms, llm_option_id
                 FROM chats ORDER BY updated_at_ms DESC",
            )
            .map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok(McpChatSummary {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    created_at_ms: row.get(2)?,
                    updated_at_ms: row.get(3)?,
                    llm_option_id: row.get(4)?,
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())
    }

    pub fn get_chat(&self, id: &str) -> Result<Option<McpChatDetail>, String> {
        let conn = self.conn.lock().map_err(|_| store_lock_err())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, title, created_at_ms, updated_at_ms, llm_option_id, feed_json
                 FROM chats WHERE id = ?1",
            )
            .map_err(|error| error.to_string())?;
        let mut rows = stmt
            .query(params![id])
            .map_err(|error| error.to_string())?;
        let Some(row) = rows.next().map_err(|error| error.to_string())? else {
            return Ok(None);
        };
        let feed_raw: String = row.get(5).map_err(|error| error.to_string())?;
        let feed: serde_json::Value =
            serde_json::from_str(&feed_raw).unwrap_or(serde_json::json!([]));
        Ok(Some(McpChatDetail {
            summary: McpChatSummary {
                id: row.get(0).map_err(|error| error.to_string())?,
                title: row.get(1).map_err(|error| error.to_string())?,
                created_at_ms: row.get(2).map_err(|error| error.to_string())?,
                updated_at_ms: row.get(3).map_err(|error| error.to_string())?,
                llm_option_id: row.get(4).map_err(|error| error.to_string())?,
            },
            feed,
        }))
    }

    pub fn delete_chat(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| store_lock_err())?;
        conn.execute("DELETE FROM chats WHERE id = ?1", params![id])
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn save_chat_feed(&self, id: &str, feed: &serde_json::Value) -> Result<(), String> {
        let json = serde_json::to_string(feed).map_err(|error| error.to_string())?;
        let now = chat_time_ms();
        let conn = self.conn.lock().map_err(|_| store_lock_err())?;
        conn.execute(
            "UPDATE chats SET feed_json = ?2, updated_at_ms = ?3 WHERE id = ?1",
            params![id, json, now],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn update_chat_llm(&self, id: &str, llm_option_id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| store_lock_err())?;
        conn.execute(
            "UPDATE chats SET llm_option_id = ?2 WHERE id = ?1",
            params![id, llm_option_id],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn load_chat_agent_context(
        &self,
        id: &str,
    ) -> Result<Option<(Vec<serde_json::Value>, String)>, String> {
        let conn = self.conn.lock().map_err(|_| store_lock_err())?;
        let mut stmt = conn
            .prepare(
                "SELECT openai_messages_json, local_transcript_json FROM chats WHERE id = ?1",
            )
            .map_err(|error| error.to_string())?;
        let mut rows = stmt
            .query(params![id])
            .map_err(|error| error.to_string())?;
        let Some(row) = rows.next().map_err(|error| error.to_string())? else {
            return Ok(None);
        };
        let openai_raw: String = row.get(0).map_err(|error| error.to_string())?;
        let local: String = row.get(1).map_err(|error| error.to_string())?;
        let openai: Vec<serde_json::Value> =
            serde_json::from_str(&openai_raw).unwrap_or_default();
        Ok(Some((openai, local)))
    }

    pub fn save_chat_agent_context(
        &self,
        id: &str,
        openai_messages: &[serde_json::Value],
        local_transcript: &str,
        title_hint: Option<&str>,
    ) -> Result<(), String> {
        let openai_json =
            serde_json::to_string(openai_messages).map_err(|error| error.to_string())?;
        let now = chat_time_ms();
        let conn = self.conn.lock().map_err(|_| store_lock_err())?;
        if let Some(hint) = title_hint.filter(|text| !text.trim().is_empty()) {
            let title: String = conn
                .query_row(
                    "SELECT title FROM chats WHERE id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .map_err(|error| error.to_string())?;
            if title.trim().eq_ignore_ascii_case("new chat") || title.trim() == "Новый чат" {
                let short: String = hint.trim().chars().take(80).collect();
                conn.execute(
                    "UPDATE chats SET openai_messages_json = ?2, local_transcript_json = ?3, updated_at_ms = ?4, title = ?5 WHERE id = ?1",
                    params![id, openai_json, local_transcript, now, short],
                )
                .map_err(|error| error.to_string())?;
                return Ok(());
            }
        }
        conn.execute(
            "UPDATE chats SET openai_messages_json = ?2, local_transcript_json = ?3, updated_at_ms = ?4 WHERE id = ?1",
            params![id, openai_json, local_transcript, now],
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    }
}

fn store_lock_err() -> String {
    "mcp store lock poisoned".to_string()
}

fn parse_settings_store(raw: &str) -> Result<McpConsoleSettingsStore, String> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|error| error.to_string())?;
    if value.get("llmProfiles").is_some() || value.get("llm_profiles").is_some() {
        return serde_json::from_value(value).map_err(|error| error.to_string());
    }
    let legacy: McpConsoleSettings =
        serde_json::from_value(value).map_err(|error| error.to_string())?;
    Ok(migrate_legacy_console_settings(legacy))
}

fn migrate_legacy_console_settings(legacy: McpConsoleSettings) -> McpConsoleSettingsStore {
    let mut store = McpConsoleSettingsStore {
        shared: legacy.shared_settings(),
        ..McpConsoleSettingsStore::default()
    };
    store
        .llm_profiles
        .insert("openai".to_string(), legacy.llm_profile());
    store.llm_profiles_saved.insert("openai".to_string());
    store
}

fn chat_time_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn status_str(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Running => "running",
        RunStatus::Done => "done",
        RunStatus::Error => "error",
        RunStatus::Aborted => "aborted",
    }
}

fn parse_status(raw: &str) -> RunStatus {
    match raw {
        "done" => RunStatus::Done,
        "error" => RunStatus::Error,
        "aborted" => RunStatus::Aborted,
        _ => RunStatus::Running,
    }
}
