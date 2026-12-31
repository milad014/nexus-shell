use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

const PROTOCOL_VERSION: &str = "2025-06-18";

fn tool_definitions() -> Value {
    json!([
        {
            "name": "memory_status",
            "description": "Get MILI local memory status and event counters.",
            "inputSchema": {"type":"object","properties":{},"additionalProperties":false}
        },
        {
            "name": "memory_recall",
            "description": "Search locally stored command events and explicit memories.",
            "inputSchema": {"type":"object","properties":{"query":{"type":"string","minLength":1}},"required":["query"],"additionalProperties":false}
        },
        {
            "name": "memory_insights",
            "description": "Analyze repeated command patterns and pending suggestions.",
            "inputSchema": {"type":"object","properties":{},"additionalProperties":false}
        },
        {
            "name": "memory_add",
            "description": "Save an explicit note to the local MILI memory database.",
            "inputSchema": {"type":"object","properties":{"kind":{"type":"string"},"title":{"type":"string","minLength":1},"content":{"type":"string","minLength":1}},"required":["title","content"],"additionalProperties":false}
        }
    ])
}

fn rpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message.into()}})
}

fn result(id: Value, value: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":value})
}

fn tool_result(value: Result<Value, String>) -> Value {
    match value {
        Ok(data) => json!({
            "content":[{"type":"text","text":data.to_string()}],
            "isError":false
        }),
        Err(error) => json!({
            "content":[{"type":"text","text":error}],
            "isError":true
        }),
    }
}

fn call_tool(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "memory_status" => crate::memory::stats(),
        "memory_recall" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .filter(|query| !query.trim().is_empty())
                .ok_or("memory_recall requires a non-empty query")?;
            crate::memory::recall(query)
        }
        "memory_insights" => crate::memory::insights(),
        "memory_add" => {
            let title = args.get("title").and_then(Value::as_str).unwrap_or("");
            let content = args.get("content").and_then(Value::as_str).unwrap_or("");
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("agent_note");
            crate::memory::remember(kind, title, content)
        }
        _ => Err(format!("Unknown tool: {name}")),
    }
}

fn dispatch(request: Value) -> Option<Value> {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let is_notification = !request
        .as_object()
        .is_some_and(|object| object.contains_key("id"));
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));

    if is_notification {
        return None;
    }

    let response = match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL_VERSION);
            let version = if requested == PROTOCOL_VERSION {
                requested
            } else {
                PROTOCOL_VERSION
            };
            result(
                id,
                json!({
                    "protocolVersion":version,
                    "capabilities":{"tools":{"listChanged":false}},
                    "serverInfo":{"name":"mili-shell","version":env!("CARGO_PKG_VERSION")},
                    "instructions":"MILI exposes local memory tools only. It does not expose arbitrary shell execution."
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => result(id, json!({"tools":tool_definitions()})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            result(id, tool_result(call_tool(name, &args)))
        }
        _ => rpc_error(id, -32601, format!("Method not found: {method}")),
    };
    Some(response)
}

pub fn serve() -> Result<(), String> {
    let stdin = io::stdin();
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    for line in stdin.lock().lines() {
        let line = line.map_err(|error| format!("MCP stdin error: {error}"))?;
        if line.trim().is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(error) => {
                let response = rpc_error(Value::Null, -32700, format!("Parse error: {error}"));
                writeln!(stdout, "{response}").map_err(|e| e.to_string())?;
                stdout.flush().map_err(|e| e.to_string())?;
                continue;
            }
        };
        if let Some(response) = dispatch(request) {
            writeln!(stdout, "{response}").map_err(|error| format!("MCP stdout error: {error}"))?;
            stdout
                .flush()
                .map_err(|error| format!("MCP flush error: {error}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{dispatch, tool_definitions};
    use serde_json::json;

    #[test]
    fn tools_list_exposes_only_local_memory_tools() {
        let tools = tool_definitions();
        assert_eq!(tools.as_array().unwrap().len(), 4);
        assert!(tools.as_array().unwrap().iter().all(|tool| {
            tool.get("name")
                .and_then(|name| name.as_str())
                .unwrap()
                .starts_with("memory_")
        }));
    }

    #[test]
    fn initialize_returns_tools_capability() {
        let response = dispatch(json!({
            "jsonrpc":"2.0","id":1,"method":"initialize",
            "params":{"protocolVersion":"2025-06-18"}
        }))
        .unwrap();
        assert_eq!(response["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(
            response["result"]["capabilities"]["tools"]["listChanged"],
            false
        );
    }

    #[test]
    fn notifications_do_not_produce_responses() {
        assert!(
            dispatch(json!({
                "jsonrpc":"2.0","method":"notifications/initialized"
            }))
            .is_none()
        );
    }

    #[test]
    fn unknown_methods_return_json_rpc_error() {
        let response = dispatch(json!({"jsonrpc":"2.0","id":"x","method":"unknown"})).unwrap();
        assert_eq!(response["error"]["code"], -32601);
    }
}
