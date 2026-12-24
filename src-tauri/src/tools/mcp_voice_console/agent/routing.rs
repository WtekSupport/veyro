use std::collections::HashMap;

use rmcp::model::Tool;

use crate::tools::mcp_voice_console::mcp::manager::McpManager;

#[derive(Clone, Default)]
pub struct ToolRouting {
    /// Lookup key (prefixed name, bare name when unique) -> (server_id, mcp_tool_name)
    routes: HashMap<String, (String, String)>,
    prefixed_names: Vec<String>,
}

impl ToolRouting {
    pub fn from_aggregated(tools: &[(String, String, Tool)]) -> Self {
        let mut routes = HashMap::new();
        let mut bare_to_servers: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let mut prefixed_names = Vec::new();

        for (server_id, prefixed, tool) in tools {
            let raw = tool.name.to_string();
            prefixed_names.push(prefixed.clone());
            insert_route(&mut routes, prefixed, (server_id.clone(), raw.clone()));
            insert_route(&mut routes, &prefixed.replace("__", "."), (server_id.clone(), raw.clone()));
            insert_route(&mut routes, &prefixed.replace("__", "-"), (server_id.clone(), raw.clone()));
            bare_to_servers
                .entry(raw.clone())
                .or_default()
                .push((server_id.clone(), raw));
        }

        for (bare, hits) in bare_to_servers {
            if hits.len() == 1 {
                let (server_id, raw) = hits[0].clone();
                insert_route(&mut routes, &bare, (server_id, raw));
            }
        }

        prefixed_names.sort();
        prefixed_names.dedup();

        Self {
            routes,
            prefixed_names,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.routes.is_empty()
    }

    pub fn prefixed_tool_names(&self) -> &[String] {
        &self.prefixed_names
    }

    pub fn prefixed_for_server_tool(&self, server_id: &str, raw_tool: &str) -> Option<String> {
        for prefixed in &self.prefixed_names {
            if self
                .routes
                .get(prefixed)
                .is_some_and(|(sid, raw)| sid == server_id && raw == raw_tool)
            {
                return Some(prefixed.clone());
            }
        }
        None
    }

    pub async fn resolve(
        &self,
        llm_name: &str,
        manager: &McpManager,
    ) -> Result<(String, String), String> {
        let trimmed = llm_name.trim();
        if trimmed.is_empty() {
            return Err("tools.mcpVoiceConsole.unknownTool|".to_string());
        }

        for candidate in name_candidates(trimmed) {
            if let Some(hit) = self.routes.get(&candidate) {
                return Ok(hit.clone());
            }
            let folded = fold_tool_key(&candidate);
            for (key, value) in &self.routes {
                if fold_tool_key(key) == folded {
                    return Ok(value.clone());
                }
            }
        }

        if let Some(hit) = self.match_by_raw_tool_name(trimmed) {
            return Ok(hit);
        }

        resolve_via_server_prefix(trimmed, manager).await
    }

    fn match_by_raw_tool_name(&self, llm_name: &str) -> Option<(String, String)> {
        let folded = fold_tool_key(llm_name);
        let mut hits = Vec::new();
        for value in self.routes.values() {
            let raw = &value.1;
            if raw == llm_name
                || raw.eq_ignore_ascii_case(llm_name)
                || fold_tool_key(raw) == folded
                || llm_name.ends_with(raw.as_str())
                || llm_name.ends_with(&format!("__{raw}"))
            {
                hits.push(value.clone());
            }
        }
        hits.sort_by(|a, b| a.0.cmp(&b.0));
        hits.dedup();
        if hits.len() == 1 {
            return Some(hits[0].clone());
        }
        None
    }
}

fn insert_route(routes: &mut HashMap<String, (String, String)>, key: &str, value: (String, String)) {
    if !key.trim().is_empty() {
        routes.insert(key.trim().to_string(), value);
    }
}

fn name_candidates(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |value: &str| {
        let trimmed = value.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    };
    push(name);
    push(&name.replace('.', "__"));
    push(&name.replace('-', "__"));
    push(&name.replace(':', "__"));
    if let Some((_head, tail)) = name.rsplit_once('.') {
        push(tail);
    }
    if let Some((_head, tail)) = name.rsplit_once('/') {
        push(tail);
    }
    out
}

fn fold_tool_key(name: &str) -> String {
    name.trim()
        .to_lowercase()
        .replace(['.', '-', ':'], "_")
        .replace("__", "_")
}

async fn resolve_via_server_prefix(
    name: &str,
    manager: &McpManager,
) -> Result<(String, String), String> {
    let items = manager.list_items().await;
    for item in &items {
        if !item.config.enabled {
            continue;
        }
        let prefix = format!("{}__", item.config.name);
        if let Some(raw) = name.strip_prefix(&prefix) {
            return Ok((item.config.id.clone(), raw.to_string()));
        }
        let prefix_len = item.config.name.len() + 2;
        if name.len() >= prefix_len && name[..prefix_len].eq_ignore_ascii_case(&prefix) {
            return Ok((item.config.id.clone(), name[prefix_len..].to_string()));
        }
        let dot_prefix = format!("{}.", item.config.name);
        if let Some(raw) = name.strip_prefix(&dot_prefix) {
            return Ok((item.config.id.clone(), raw.to_string()));
        }
    }

    if !name.contains("__") && !name.contains('.') {
        let enabled: Vec<_> = items.iter().filter(|item| item.config.enabled).collect();
        if enabled.len() == 1 {
            return Ok((enabled[0].config.id.clone(), name.to_string()));
        }

        let mut server_ids = Vec::new();
        for item in &items {
            if !item.config.enabled {
                continue;
            }
            let Ok(tools) = manager.list_tools(&item.config.id).await else {
                continue;
            };
            if tools
                .iter()
                .any(|tool| tool.name == name || tool.name.eq_ignore_ascii_case(name))
            {
                server_ids.push(item.config.id.clone());
            }
        }
        if server_ids.len() == 1 {
            return Ok((server_ids[0].clone(), name.to_string()));
        }
    }

    Err(format!(
        "tools.mcpVoiceConsole.unknownTool|{name}"
    ))
}
