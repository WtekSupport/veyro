use crate::tools::mcp_voice_console::types::{McpLlmAgentProfile, DEFAULT_SYSTEM_PROMPT};

pub fn default_llm_agent_profile(llm_option_id: &str) -> McpLlmAgentProfile {
    let max_steps = match llm_option_id {
        "openai" => 20,
        "local:qwen36_35b_a3b" => 28,
        "local:gpt_oss_20b" => 24,
        "local:gemma4_12b" => 22,
        id if id.starts_with("local:") => 20,
        _ => 20,
    };

    let openai_model = if llm_option_id == "openai" {
        "gpt-4.1-mini".to_string()
    } else {
        String::new()
    };

    let mut system_prompt = DEFAULT_SYSTEM_PROMPT.to_string();
    if llm_option_id == "openai" {
        system_prompt.push_str(
            "\n\nОблако: используй function calling MCP. \
            При ошибке generate_3d или отказе подтверждения переходи на execute_blender_code и пошаговое моделирование. \
            look только для проверки сцены, не вместо создания геометрии.",
        );
    } else if llm_option_id.starts_with("local:") {
        system_prompt.push_str(
            "\n\nЛокальный режим: на каждом шаге один JSON без markdown — \
            {\"tool\":\"serverName__toolName\",\"arguments\":{...}} для вызова инструмента \
            или {\"answer\":\"...\"} для финального ответа. Имена tools — только из каталога. \
            Финальный answer — только краткий итог по-русски для пользователя, без JSON и без повторения ошибок tools. \
            Если generate_3d недоступен, моделируй через execute_blender_code. \
            look только смотрит сцену — не считается созданием модели.",
        );
    }

    McpLlmAgentProfile {
        max_steps,
        openai_model,
        system_prompt,
    }
}
