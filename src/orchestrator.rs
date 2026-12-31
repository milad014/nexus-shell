use serde_json::{Value, json};

const MAX_STEPS: usize = 8;
const MAX_GOAL_BYTES: usize = 8 * 1024;
const MAX_TOOL_OUTPUT_BYTES: usize = 16 * 1024;

const SYSTEM_PROMPT: &str = r#"You are the MILI Agent Orchestrator. Work on the user's goal using only the registered tools below.
You MUST respond with exactly one JSON object and no markdown or surrounding text.
To call a tool: {"type":"tool_call","name":"memory_recall","arguments":{"query":"..."}}
To save a durable memory: {"type":"tool_call","name":"memory_save","arguments":{"kind":"agent_note","title":"...","content":"..."}}
To finish: {"type":"final","content":"..."}
Available tools:
- memory_recall(query): search local memories and command history. Prefer it before assuming user preferences or prior project facts.
- memory_save(kind,title,content): save an explicitly useful durable fact or decision. Do not save secrets.
Never invent tool results. Never request or execute shell commands, filesystem writes, network requests, or arbitrary code. If the goal requires those capabilities, explain that they are not yet enabled and finish safely. Use one tool call per step. Keep arguments concise."#;

fn parse_action(content: &str) -> Result<Value, String> {
    let trimmed = content.trim();
    let candidate = trimmed
        .strip_prefix("```json")
        .and_then(|value| value.strip_suffix("```"))
        .or_else(|| {
            trimmed
                .strip_prefix("```")
                .and_then(|value| value.strip_suffix("```"))
        })
        .unwrap_or(trimmed)
        .trim();
    let action: Value = serde_json::from_str(candidate).map_err(|error| {
        format!(
            "Agent returned invalid action JSON: {error}. Response: {}",
            candidate.chars().take(500).collect::<String>()
        )
    })?;
    if !action.is_object() {
        return Err("Agent action must be a JSON object".into());
    }
    Ok(action)
}

fn execute_tool(name: &str, arguments: &Value) -> Result<Value, String> {
    match name {
        "memory_recall" => {
            let query = arguments
                .get("query")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or("memory_recall requires a non-empty query")?;
            crate::memory::semantic_recall(query).or_else(|_| crate::memory::recall(query))
        }
        "memory_save" => {
            let title = arguments.get("title").and_then(Value::as_str).unwrap_or("");
            let content = arguments
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("");
            let kind = arguments
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("agent_note");
            if title.len() > 256 || content.len() > 8 * 1024 || kind.len() > 64 {
                return Err("memory_save arguments exceed supported limits".into());
            }
            crate::memory::remember(kind, title, content)
        }
        _ => Err(format!(
            "Tool '{name}' is not registered. Available tools: memory_recall, memory_save"
        )),
    }
}

pub fn run(provider: &str, model: &str, goal: &str, max_steps: usize) -> Result<Value, String> {
    if goal.trim().is_empty() || goal.len() > MAX_GOAL_BYTES {
        return Err("Goal must be non-empty and no larger than 8 KiB".into());
    }
    if model.trim().is_empty() || model.len() > 256 {
        return Err("A valid model name is required".into());
    }
    if !(1..=MAX_STEPS).contains(&max_steps) {
        return Err(format!("max_steps must be between 1 and {MAX_STEPS}"));
    }

    let mut transcript = format!("USER GOAL:\n{goal}\n\nRespond with one JSON action now.");
    let mut trace = Vec::new();
    for step in 1..=max_steps {
        let response = crate::llm::chat(provider, model, &transcript, Some(SYSTEM_PROMPT))?;
        let content = response
            .get("content")
            .and_then(Value::as_str)
            .ok_or("LLM response did not include content")?;
        let action = parse_action(content)?;
        match action.get("type").and_then(Value::as_str) {
            Some("final") => {
                let final_text = action
                    .get("content")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .ok_or("Final action requires non-empty content")?;
                crate::agent_manager::audit_action(
                    "orchestrator.completed",
                    None,
                    &json!({"provider":provider,"model":model,"steps":step,"tool_calls":trace.len()}),
                );
                return Ok(
                    json!({"status":"completed","provider":provider,"model":model,
                    "steps":step,"tool_calls":trace,"content":final_text}),
                );
            }
            Some("tool_call") => {
                let name = action.get("name").and_then(Value::as_str).unwrap_or("");
                let arguments = action
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let result = execute_tool(name, &arguments);
                let (status, output) = match result {
                    Ok(value) => ("success", value),
                    Err(error) => ("error", json!({"error":error})),
                };
                let serialized = output.to_string();
                let bounded = serialized
                    .chars()
                    .take(MAX_TOOL_OUTPUT_BYTES)
                    .collect::<String>();
                trace.push(json!({"step":step,"tool":name,"status":status}));
                crate::agent_manager::audit_action(
                    "orchestrator.tool",
                    None,
                    &json!({"provider":provider,"model":model,"tool":name,"status":status,"step":step}),
                );
                transcript.push_str(&format!("\n\nASSISTANT ACTION:\n{action}\n\nTOOL RESULT ({status}):\n{bounded}\n\nChoose the next action. Return JSON only."));
            }
            Some(other) => return Err(format!("Unsupported agent action type: {other}")),
            None => return Err("Agent action is missing its type".into()),
        }
    }
    crate::agent_manager::audit_action(
        "orchestrator.step_limit",
        None,
        &json!({"provider":provider,"model":model,"max_steps":max_steps,"tool_calls":trace.len()}),
    );
    Ok(
        json!({"status":"step_limit","provider":provider,"model":model,
        "steps":max_steps,"tool_calls":trace,
        "content":"The agent reached its step limit before producing a final answer."}),
    )
}

#[cfg(test)]
mod tests {
    use super::{execute_tool, parse_action};
    use serde_json::json;

    #[test]
    fn parses_plain_and_fenced_json_actions() {
        assert_eq!(
            parse_action(r#"{"type":"final","content":"ok"}"#).unwrap()["type"],
            "final"
        );
        assert_eq!(
            parse_action("```json\n{\"type\":\"final\",\"content\":\"ok\"}\n```").unwrap()["content"],
            "ok"
        );
    }

    #[test]
    fn rejects_non_json_and_non_object_actions() {
        assert!(parse_action("not json").is_err());
        assert!(parse_action("[1,2]").is_err());
    }

    #[test]
    fn tool_registry_denies_arbitrary_execution() {
        assert!(
            execute_tool("shell_exec", &json!({"command":"id"}))
                .unwrap_err()
                .contains("not registered")
        );
    }

    #[test]
    fn memory_tool_arguments_are_validated() {
        assert!(execute_tool("memory_recall", &json!({"query":" "})).is_err());
        assert!(execute_tool("memory_save", &json!({"title":"","content":"x"})).is_err());
    }
}
