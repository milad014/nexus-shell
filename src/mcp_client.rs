use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn config_path() -> PathBuf {
    let base = env::var_os("MILI_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("XDG_CONFIG_HOME").map(|p| PathBuf::from(p).join("mili")))
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config/mili")))
        .unwrap_or_else(|| PathBuf::from("/tmp/mili-config"));
    base.join("mcp-servers.toml")
}

fn servers() -> Result<Vec<(String, String, Vec<String>)>, String> {
    let path = config_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    let source = fs::read_to_string(&path)
        .map_err(|e| format!("Cannot read MCP config {}: {e}", path.display()))?;
    let parsed: toml::Value =
        toml::from_str(&source).map_err(|e| format!("Invalid MCP config: {e}"))?;
    let mut result = Vec::new();
    let Some(entries) = parsed.get("servers").and_then(toml::Value::as_table) else {
        return Ok(result);
    };
    for (name, entry) in entries {
        if entry.get("enabled").and_then(toml::Value::as_bool) == Some(false) {
            continue;
        }
        if name.is_empty()
            || name.len() > 48
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(format!("Invalid MCP server name: {name}"));
        }
        let command = entry
            .get("command")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| format!("MCP server {name} requires command"))?
            .to_owned();
        if !PathBuf::from(&command).is_absolute() {
            return Err(format!(
                "MCP server {name}: command must be an absolute executable path"
            ));
        }
        let args = entry
            .get("args")
            .and_then(toml::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| format!("MCP server {name}: args must be strings"))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        if args.len() > 64 || args.iter().any(|a| a.len() > 4096) {
            return Err(format!("MCP server {name}: arguments exceed limits"));
        }
        result.push((name.clone(), command, args));
    }
    Ok(result)
}

fn rpc(
    command: &str,
    args: &[String],
    request: Value,
    include_initialize: bool,
) -> Result<Vec<Value>, String> {
    let mut child = Command::new(command)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("NO_COLOR", "1")
        .spawn()
        .map_err(|e| format!("Cannot start MCP server: {e}"))?;
    let mut input = child.stdin.take().ok_or("MCP stdin unavailable")?;
    if include_initialize {
        writeln!(input, "{}", json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"mili-shell","version":env!("CARGO_PKG_VERSION")}}})).map_err(|e| e.to_string())?;
        writeln!(
            input,
            "{}",
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .map_err(|e| e.to_string())?;
    }
    writeln!(input, "{request}").map_err(|e| e.to_string())?;
    drop(input);
    let stdout = child.stdout.take().ok_or("MCP stdout unavailable")?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut limited = stdout.take(1024 * 1024);
        let _ = limited.read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("MCP server timed out after 20 seconds".into());
        }
        thread::sleep(Duration::from_millis(20));
    }
    let bytes = reader.join().map_err(|_| "MCP output reader panicked")?;
    let output = String::from_utf8_lossy(&bytes);
    let mut responses = Vec::new();
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let value: Value = serde_json::from_str(line)
            .map_err(|e| format!("MCP server returned invalid JSON: {e}"))?;
        if value.get("error").is_some() {
            return Err(value["error"]["message"]
                .as_str()
                .unwrap_or("MCP JSON-RPC error")
                .to_owned());
        }
        responses.push(value);
    }
    Ok(responses)
}

pub fn discover_tools() -> Result<Vec<Value>, String> {
    let mut tools = Vec::new();
    for (server, command, args) in servers()? {
        let response = rpc(
            &command,
            &args,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
            true,
        )?;
        let listing = response
            .iter()
            .find(|v| v.get("id") == Some(&json!(2)))
            .ok_or_else(|| format!("MCP server {server} did not answer tools/list"))?;
        for tool in listing
            .pointer("/result/tools")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = tool
                .get("name")
                .and_then(Value::as_str)
                .ok_or("MCP tool missing name")?;
            if name.len() > 96
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                continue;
            }
            tools.push(json!({"name":format!("mcp.{server}.{name}"),"description":tool.get("description").and_then(Value::as_str).unwrap_or("External MCP tool"),"inputSchema":tool.get("inputSchema").cloned().unwrap_or(json!({"type":"object"}))}));
        }
    }
    Ok(tools)
}

pub fn call_tool(full_name: &str, arguments: &Value) -> Result<Value, String> {
    let mut parts = full_name.splitn(3, '.');
    if parts.next() != Some("mcp") {
        return Err("Invalid MCP tool name".into());
    }
    let server_name = parts.next().ok_or("Missing MCP server name")?;
    let tool_name = parts.next().ok_or("Missing MCP tool name")?;
    let (server, command, args) = servers()?
        .into_iter()
        .find(|(name, _, _)| name == server_name)
        .ok_or_else(|| format!("MCP server '{server_name}' is not configured"))?;
    let _ = server;
    let responses = rpc(
        &command,
        &args,
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":tool_name,"arguments":arguments}}),
        true,
    )?;
    let response = responses
        .iter()
        .find(|v| v.get("id") == Some(&json!(2)))
        .ok_or("MCP server did not answer tools/call")?;
    let result = response.get("result").cloned().unwrap_or(Value::Null);
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        return Err(result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("MCP tool failed")
            .to_owned());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    #[test]
    fn namespaced_tool_names_are_stable() {
        assert_eq!("mcp.local.read_file".split('.').count(), 3);
    }

    #[test]
    fn stdio_rpc_client_sends_jsonrpc_and_reads_response() {
        let responses = super::rpc(
            "/usr/bin/cat",
            &[],
            serde_json::json!({"jsonrpc":"2.0","id":9,"method":"ping"}),
            false,
        )
        .unwrap();
        assert_eq!(responses[0]["id"], 9);
        assert_eq!(responses[0]["method"], "ping");
    }
}
