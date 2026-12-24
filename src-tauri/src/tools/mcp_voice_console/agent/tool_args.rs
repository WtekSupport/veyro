use std::collections::{HashMap, HashSet};

use rmcp::model::Tool;
use serde_json::{Map, Value};

/// Parsed MCP tool input schema for validation and argument normalization.
#[derive(Debug, Clone)]
pub struct ToolInputProfile {
    pub read_only: bool,
    pub required: Vec<String>,
    pub property_names: HashSet<String>,
    pub payload_fields: Vec<String>,
}

impl ToolInputProfile {
    pub fn from_tool(tool: &Tool) -> Self {
        let read_only = tool
            .annotations
            .as_ref()
            .and_then(|annotations| annotations.read_only_hint)
            .unwrap_or(false);

        let schema = serde_json::to_value(tool.input_schema.as_ref()).unwrap_or(Value::Null);
        let properties = schema
            .get("properties")
            .and_then(|value| value.as_object())
            .cloned()
            .unwrap_or_default();

        let property_names: HashSet<String> = properties.keys().cloned().collect();
        let mut string_properties = HashSet::new();
        for (name, prop) in &properties {
            if property_is_string(prop) {
                string_properties.insert(name.clone());
            }
        }

        let required: Vec<String> = schema
            .get("required")
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        let mut payload_fields: Vec<String> = required
            .iter()
            .filter(|name| {
                (string_properties.contains(*name) || property_names.contains(*name))
                    && is_payload_field_name(name.as_str())
            })
            .cloned()
            .collect();

        payload_fields.sort();
        payload_fields.dedup();

        Self {
            read_only,
            required,
            property_names,
            payload_fields,
        }
    }

    pub fn has_property(&self, name: &str) -> bool {
        self.property_names.contains(name)
    }
}

pub struct ToolRegistry {
    profiles: HashMap<(String, String), ToolInputProfile>,
}

impl ToolRegistry {
    pub fn from_aggregated(tools: &[(String, String, Tool)]) -> Self {
        let mut profiles = HashMap::new();
        for (server_id, _prefixed, tool) in tools {
            let raw = tool.name.to_string();
            profiles.insert(
                (server_id.clone(), raw),
                ToolInputProfile::from_tool(tool),
            );
        }
        Self { profiles }
    }

    pub fn profile(&self, server_id: &str, tool_name: &str) -> Option<&ToolInputProfile> {
        self.profiles
            .get(&(server_id.to_string(), tool_name.to_string()))
    }
}

/// Normalize LLM tool JSON before sending to MCP (fixes empty `{}` from string payloads / aliases).
pub fn normalize_tool_arguments(
    arguments: Value,
    profile: Option<&ToolInputProfile>,
) -> Map<String, Value> {
    let mut current = arguments;
    if let Value::String(raw) = &current {
        if let Ok(parsed) = serde_json::from_str(raw) {
            current = parsed;
        }
    }
    let mut map = current.as_object().cloned().unwrap_or_default();

    for nested_key in ["arguments", "input", "params", "parameters"] {
        if let Some(inner) = map.get(nested_key) {
            if let Some(inner_map) = inner.as_object() {
                map = inner_map.clone();
                break;
            }
        }
    }

    map.remove("tool");
    map.remove("name");

    if let Some(profile) = profile {
        apply_schema_aliases(&mut map, profile);
        salvage_required_from_common_keys(&mut map, profile);
        strip_llm_noise_fields(&mut map, Some(profile));
        retain_schema_properties(&mut map, profile);
    } else {
        strip_llm_noise_fields(&mut map, None);
    }

    map
}

fn retain_schema_properties(map: &mut Map<String, Value>, profile: &ToolInputProfile) {
    if profile.property_names.is_empty() {
        return;
    }
    map.retain(|key, _| profile.property_names.contains(key));
}

/// Returns `None` if arguments are OK; otherwise a tool-result-shaped error for the LLM (no MCP call).
pub fn preflight_tool_arguments(
    profile: &ToolInputProfile,
    map: &Map<String, Value>,
) -> Option<Value> {
    if let Some(err) = preflight_prompt_or_image_exclusive(profile, map) {
        return Some(err);
    }

    if profile.read_only && !map.is_empty() {
        for (key, value) in map.iter() {
            let Some(text) = value.as_str() else {
                continue;
            };
            if !looks_like_structured_payload(text.trim()) {
                return Some(preflight_error(format!(
                    "Parameter `{key}` looks like a task description. This tool is read-only per MCP annotation—choose a write-capable tool whose schema matches the action."
                )));
            }
        }
    }

    for key in &profile.required {
        let Some(value) = map.get(key) else {
            let mut message = format!(
                "Missing required parameter `{key}`. Provide a JSON arguments object that includes `{key}` per the tool schema."
            );
            if map.keys().any(|k| LLM_NOISE_KEYS.contains(&k.as_str())) {
                message.push_str(
                    " Do not use `user_prompt` / `prompt` for structured parameters—use the schema field names.",
                );
            }
            if map.is_empty() {
                message.push_str(" Tool call arguments were empty or failed to parse; include valid JSON.");
            }
            return Some(preflight_error(message));
        };
        if string_value_empty(value) {
            return Some(preflight_error(format!(
                "Required parameter `{key}` must not be empty."
            )));
        }
    }

    for key in &profile.payload_fields {
        let Some(value) = map.get(key) else {
            continue;
        };
        let Some(text) = value.as_str() else {
            continue;
        };
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !looks_like_structured_payload(trimmed) {
            return Some(preflight_error(format!(
                "Parameter `{key}` must be complete structured or executable content per the tool schema, \
not the user's spoken task wording."
            )));
        }
    }

    None
}

fn property_is_string(prop: &Value) -> bool {
    match prop.get("type") {
        Some(Value::String(kind)) => kind == "string",
        Some(Value::Array(kinds)) => kinds
            .iter()
            .any(|item| item.as_str() == Some("string")),
        None => !prop
            .as_object()
            .is_some_and(|obj| obj.contains_key("properties") || obj.contains_key("$ref")),
        _ => false,
    }
}

fn is_payload_field_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(
        lower.as_str(),
        "code" | "script" | "command" | "query" | "sql" | "program" | "expression" | "body"
            | "source"
    ) || lower.contains("command")
        || lower.ends_with("_code")
        || lower.ends_with("_query")
}

const SCHEMA_ALIASES: &[(&str, &str)] = &[
    ("script", "code"),
    ("source", "code"),
    ("python", "code"),
    ("body", "code"),
    ("text", "code"),
    ("content", "code"),
    ("input", "code"),
    ("program", "code"),
    ("python_code", "code"),
    ("blender_code", "code"),
    ("cmd", "command"),
    ("q", "query"),
    ("description", "prompt"),
    ("task", "prompt"),
    ("user_request", "prompt"),
    ("request", "prompt"),
];

const LLM_NOISE_KEYS: &[&str] = &["user_prompt", "prompt", "userPrompt"];

/// When the model uses a generic key but schema expects e.g. `code`, move a string payload once.
const SALVAGE_SOURCES: &[(&str, &[&str])] = &[(
    "code",
    &[
        "text",
        "content",
        "input",
        "program",
        "python_code",
        "blender_code",
    ],
), (
    "prompt",
    &[
        "description",
        "task",
        "text",
        "content",
        "input",
        "user_request",
        "request",
    ],
)];

fn apply_schema_aliases(map: &mut Map<String, Value>, profile: &ToolInputProfile) {
    for (alias, canonical) in SCHEMA_ALIASES {
        if !profile.has_property(canonical) {
            continue;
        }
        if map.contains_key(*canonical) {
            continue;
        }
        if let Some(Value::String(value)) = map.remove(*alias) {
            map.insert(canonical.to_string(), Value::String(value));
        }
    }
}

fn salvage_required_from_common_keys(map: &mut Map<String, Value>, profile: &ToolInputProfile) {
    for (required, sources) in SALVAGE_SOURCES {
        if !profile.has_property(required) || map.contains_key(*required) {
            continue;
        }
        for source in *sources {
            if !profile.has_property(source) {
                if let Some(Value::String(text)) = map.remove(*source) {
                    map.insert(required.to_string(), Value::String(text));
                    break;
                }
            }
        }
    }
}

fn strip_llm_noise_fields(map: &mut Map<String, Value>, profile: Option<&ToolInputProfile>) {
    for key in LLM_NOISE_KEYS {
        if profile.is_some_and(|p| p.has_property(key)) {
            continue;
        }
        map.remove(*key);
    }
}

fn preflight_prompt_or_image_exclusive(
    profile: &ToolInputProfile,
    map: &Map<String, Value>,
) -> Option<Value> {
    if !profile.has_property("prompt") || !profile.has_property("image") {
        return None;
    }
    let has_prompt = map
        .get("prompt")
        .is_some_and(|value| !string_value_empty(value));
    let has_image = map
        .get("image")
        .is_some_and(|value| !string_value_empty(value));
    if has_prompt == has_image {
        return Some(preflight_error(
            "Provide exactly one of `prompt` or `image` (non-empty) per the tool schema.".to_string(),
        ));
    }
    None
}

pub fn salvage_generate_3d_prompt(map: &mut Map<String, Value>, user_task: &str) {
    let has_image = map
        .get("image")
        .is_some_and(|value| !string_value_empty(value));
    let mut has_prompt = map
        .get("prompt")
        .is_some_and(|value| !string_value_empty(value));
    if !has_prompt && !has_image {
        if let Some(text) = map
            .get("user_prompt")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            map.insert("prompt".to_string(), Value::String(text.to_string()));
            has_prompt = true;
        }
    }
    if !has_prompt && !has_image {
        let task = user_task.trim();
        if !task.is_empty() {
            map.insert("prompt".to_string(), Value::String(task.to_string()));
        }
    }
}

fn string_value_empty(value: &Value) -> bool {
    match value {
        Value::String(text) => text.trim().is_empty(),
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        Value::Object(obj) => obj.is_empty(),
        _ => false,
    }
}

fn looks_like_structured_payload(text: &str) -> bool {
    if text.contains('{')
        || text.contains('}')
        || text.contains(';')
        || text.contains('=')
        || text.contains('(')
        || text.contains(')')
    {
        return true;
    }
    if text.contains('\n')
        && text
            .lines()
            .any(|line| line.starts_with(' ') || line.starts_with('\t'))
    {
        return true;
    }
    let lower = text.to_lowercase();
    const TOKENS: &[&str] = &[
        "import ",
        "def ",
        "function ",
        "var ",
        "let ",
        "const ",
        "class ",
        "select ",
        "#!/",
        "<?",
        "return ",
        "public ",
        "private ",
    ];
    TOKENS.iter().any(|token| lower.contains(token))
}

fn preflight_error(message: String) -> Value {
    serde_json::json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use rmcp::model::Tool;
    use serde_json::json;

    fn tool_with_schema(name: &str, schema: Value) -> Tool {
        let mut tool = Tool::default();
        tool.name = name.to_owned().into();
        tool.input_schema = Arc::new(schema.as_object().cloned().unwrap_or_default());
        tool
    }

    #[test]
    fn parses_string_arguments() {
        let profile = ToolInputProfile::from_tool(&tool_with_schema(
            "run",
            json!({
                "type": "object",
                "properties": { "code": { "type": "string" } },
                "required": ["code"]
            }),
        ));
        let map = normalize_tool_arguments(json!("{\"code\":\"import foo\"}"), Some(&profile));
        assert_eq!(
            map.get("code").and_then(|v| v.as_str()),
            Some("import foo")
        );
    }

    #[test]
    fn maps_script_alias_to_code_only_when_schema_has_code() {
        let profile = ToolInputProfile::from_tool(&tool_with_schema(
            "run",
            json!({
                "type": "object",
                "properties": { "code": { "type": "string" } },
                "required": ["code"]
            }),
        ));
        let map = normalize_tool_arguments(json!({ "script": "print(1)" }), Some(&profile));
        assert_eq!(
            map.get("code").and_then(|v| v.as_str()),
            Some("print(1)")
        );

        let no_code = ToolInputProfile::from_tool(&tool_with_schema(
            "run",
            json!({
                "type": "object",
                "properties": { "script": { "type": "string" } },
                "required": ["script"]
            }),
        ));
        let map = normalize_tool_arguments(json!({ "script": "print(1)" }), Some(&no_code));
        assert_eq!(
            map.get("script").and_then(|v| v.as_str()),
            Some("print(1)")
        );
        assert!(map.get("code").is_none());
    }

    #[test]
    fn preflight_rejects_nl_payload() {
        let profile = ToolInputProfile::from_tool(&tool_with_schema(
            "run",
            json!({
                "type": "object",
                "properties": { "code": { "type": "string" } },
                "required": ["code"]
            }),
        ));
        let map = normalize_tool_arguments(json!({ "code": "Build a pyramid model" }), Some(&profile));
        assert!(preflight_tool_arguments(&profile, &map).is_some());
    }

    #[test]
    fn preflight_accepts_structured_payload() {
        let profile = ToolInputProfile::from_tool(&tool_with_schema(
            "run",
            json!({
                "type": "object",
                "properties": { "code": { "type": "string" } },
                "required": ["code"]
            }),
        ));
        let map = normalize_tool_arguments(json!({ "code": "import foo\nfoo.bar()" }), Some(&profile));
        assert!(preflight_tool_arguments(&profile, &map).is_none());
    }

    #[test]
    fn salvages_text_to_code_when_schema_requires_code() {
        let profile = ToolInputProfile::from_tool(&tool_with_schema(
            "execute_blender_code",
            json!({
                "type": "object",
                "properties": { "code": { "type": "string" } },
                "required": ["code"]
            }),
        ));
        let map = normalize_tool_arguments(
            json!({ "text": "import bpy\nprint(1)" }),
            Some(&profile),
        );
        assert_eq!(
            map.get("code").and_then(|v| v.as_str()),
            Some("import bpy\nprint(1)")
        );
    }

    #[test]
    fn salvage_generate_3d_fills_prompt_from_user_task() {
        let mut map = Map::new();
        salvage_generate_3d_prompt(&mut map, "Create a boat in Blender");
        assert_eq!(
            map.get("prompt").and_then(|v| v.as_str()),
            Some("Create a boat in Blender")
        );
    }

    #[test]
    fn salvage_generate_3d_uses_user_prompt_field() {
        let mut map = Map::new();
        map.insert(
            "user_prompt".to_string(),
            Value::String("wooden sailboat".to_string()),
        );
        salvage_generate_3d_prompt(&mut map, "fallback task");
        assert_eq!(
            map.get("prompt").and_then(|v| v.as_str()),
            Some("wooden sailboat")
        );
    }

    #[test]
    fn keeps_prompt_when_schema_requires_prompt() {
        let profile = ToolInputProfile::from_tool(&tool_with_schema(
            "generate_3d",
            json!({
                "type": "object",
                "properties": {
                    "prompt": { "type": "string" },
                    "image": { "type": "string" }
                }
            }),
        ));
        let map = normalize_tool_arguments(
            json!({ "prompt": "low poly boat" }),
            Some(&profile),
        );
        assert_eq!(
            map.get("prompt").and_then(|v| v.as_str()),
            Some("low poly boat")
        );
    }

    #[test]
    fn maps_description_to_prompt_for_generate_3d() {
        let profile = ToolInputProfile::from_tool(&tool_with_schema(
            "generate_3d",
            json!({
                "type": "object",
                "properties": {
                    "prompt": { "type": "string" },
                    "image": { "type": "string" }
                }
            }),
        ));
        let map = normalize_tool_arguments(
            json!({ "description": "wooden sailboat" }),
            Some(&profile),
        );
        assert_eq!(
            map.get("prompt").and_then(|v| v.as_str()),
            Some("wooden sailboat")
        );
    }

    #[test]
    fn preflight_requires_present_required_fields() {
        let profile = ToolInputProfile::from_tool(&tool_with_schema(
            "run",
            json!({
                "type": "object",
                "properties": { "code": { "type": "string" } },
                "required": ["code"]
            }),
        ));
        let map = normalize_tool_arguments(json!({}), Some(&profile));
        assert!(preflight_tool_arguments(&profile, &map).is_some());
    }

    #[test]
    fn read_only_tool_does_not_flag_optional_strings() {
        let profile = ToolInputProfile::from_tool(&tool_with_schema(
            "read",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" }
                },
                "required": ["path"]
            }),
        ));
        let map = normalize_tool_arguments(json!({ "path": "notes.txt" }), Some(&profile));
        assert!(preflight_tool_arguments(&profile, &map).is_none());
    }
}
