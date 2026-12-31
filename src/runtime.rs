use crate::agent_manager::{self, AgentStore};
use serde_json::{Value, json};
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

fn socket_path() -> PathBuf {
    let home = env::var_os("HOME").map(PathBuf::from);
    let home_uid = home
        .as_ref()
        .and_then(|path| fs::metadata(path).ok())
        .map(|meta| meta.uid());
    let owned_runtime_dir = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| {
            fs::metadata(path)
                .map(|meta| Some(meta.uid()) == home_uid)
                .unwrap_or(false)
        });

    if let Some(runtime_dir) = owned_runtime_dir {
        runtime_dir.join("nexus").join("nexus.sock")
    } else if let Some(home) = home {
        home.join(".cache/nexus/run/nexus.sock")
    } else {
        PathBuf::from("/tmp/nexus-runtime/nexus.sock")
    }
}

fn rpc(method: &str, params: Value) -> Result<Value, String> {
    let mut stream = UnixStream::connect(socket_path())
        .map_err(|e| format!("Agent Runtime is unavailable: {e}"))?;
    let request = json!({
        "jsonrpc": "2.0",
        "id": "mx-cli",
        "method": method,
        "params": params
    });
    writeln!(stream, "{request}").map_err(|e| format!("Could not send request: {e}"))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|e| format!("Could not read response: {e}"))?;
    if line.is_empty() {
        return Err("Agent Runtime closed the connection without a response".into());
    }
    let response: Value =
        serde_json::from_str(&line).map_err(|e| format!("Invalid Agent Runtime response: {e}"))?;
    if let Some(error) = response.get("error") {
        return Err(error.to_string());
    }
    Ok(response.get("result").cloned().unwrap_or(Value::Null))
}

pub fn status() -> Result<Value, String> {
    rpc("system.ping", json!({}))
}

pub fn agents() -> Result<Value, String> {
    rpc("agent.list", json!({}))
}

pub fn start() -> Result<Value, String> {
    if status().is_ok() {
        return Ok(json!({"state": "running", "already_running": true, "socket": socket_path()}));
    }

    let executable = env::current_exe().map_err(|e| format!("Cannot locate mx executable: {e}"))?;
    let runtime_process = Command::new(executable)
        .args(["daemon", "run"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start Agent Runtime: {e}"))?;
    let runtime_pid = runtime_process.id();

    for _ in 0..30 {
        thread::sleep(Duration::from_millis(100));
        if status().is_ok() {
            return Ok(
                json!({"state": "running", "already_running": false, "pid":runtime_pid, "socket": socket_path()}),
            );
        }
    }
    Err("Agent Runtime did not become ready within 3 seconds".into())
}

pub fn stop() -> Result<Value, String> {
    rpc("system.shutdown", json!({}))
}

pub fn spawn_agent(
    name: &str,
    workspace: &str,
    executable: &str,
    args: &[String],
) -> Result<Value, String> {
    rpc(
        "agent.spawn",
        json!({
            "name": name,
            "workspace": workspace,
            "executable": executable,
            "args": args
        }),
    )
}

pub fn stop_agent(id: &str) -> Result<Value, String> {
    rpc("agent.stop", json!({"id": id}))
}

pub fn agent_logs(id: &str, stream: &str) -> Result<Value, String> {
    rpc("agent.logs", json!({"id": id, "stream": stream}))
}

pub fn stop_all_agents() -> Result<Value, String> {
    rpc("agent.stopAll", json!({}))
}

pub fn agent_sessions() -> Result<Value, String> {
    rpc("agent.sessions", json!({}))
}

pub fn audit_events(limit: usize) -> Result<Value, String> {
    rpc("audit.list", json!({"limit":limit}))
}

pub fn run() -> Result<(), String> {
    let path = socket_path();
    let parent = path.parent().ok_or("Invalid runtime socket path")?;
    fs::create_dir_all(parent).map_err(|e| format!("Cannot create runtime directory: {e}"))?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("Cannot secure runtime directory: {e}"))?;

    if path.exists() {
        if status().is_ok() {
            return Err("Agent Runtime is already running".into());
        }
        fs::remove_file(&path).map_err(|e| format!("Cannot remove stale socket: {e}"))?;
    }

    let listener =
        UnixListener::bind(&path).map_err(|e| format!("Cannot bind runtime socket: {e}"))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("Cannot secure runtime socket: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Cannot configure runtime socket: {e}"))?;

    let running = Arc::new(AtomicBool::new(true));
    let agents = agent_manager::new_store();
    while running.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let running = Arc::clone(&running);
                let agents = Arc::clone(&agents);
                thread::spawn(move || handle_client(stream, running, agents));
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) => {
                let _ = fs::remove_file(&path);
                return Err(format!("Runtime socket failed: {error}"));
            }
        }
    }

    let _ = fs::remove_file(&path);
    Ok(())
}

fn handle_client(stream: UnixStream, running: Arc<AtomicBool>, agents: AgentStore) {
    let Ok(reader_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader_stream);
    let mut writer = stream;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }

        let request: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(_) => {
                let response = json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}});
                let _ = writeln!(writer, "{response}");
                continue;
            }
        };

        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request.get("method").and_then(Value::as_str).unwrap_or("");
        let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
        let result: Result<Value, (i64, String)> = match method {
            "system.ping" => Ok(json!({"state":"running","protocol":"json-rpc-2.0"})),
            "agent.list" => agent_manager::list(&agents).map_err(|e| (-32000, e)),
            "agent.sessions" => match agent_manager::list(&agents) {
                Ok(_) => agent_manager::sessions().map_err(|e| (-32000, e)),
                Err(error) => Err((-32000, error)),
            },
            "audit.list" => {
                let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
                agent_manager::audit_events(limit).map_err(|e| (-32000, e))
            }
            "agent.spawn" => agent_manager::spawn(&agents, &params),
            "agent.get" => match params.get("id").and_then(Value::as_str) {
                Some(id) if !id.trim().is_empty() => {
                    agent_manager::get(&agents, id).map_err(|e| (-32004, e))
                }
                _ => Err((-32602, "agent.get requires params.id".into())),
            },
            "agent.stop" => match params.get("id").and_then(Value::as_str) {
                Some(id) if !id.trim().is_empty() => {
                    agent_manager::stop(&agents, id).map_err(|e| (-32004, e))
                }
                _ => Err((-32602, "agent.stop requires params.id".into())),
            },
            "agent.stopAll" => agent_manager::stop_all(&agents).map_err(|e| (-32000, e)),
            "agent.logs" => match (
                params.get("id").and_then(Value::as_str),
                params.get("stream").and_then(Value::as_str),
            ) {
                (Some(id), Some(stream)) => {
                    agent_manager::logs(&agents, id, stream).map_err(|e| (-32004, e))
                }
                _ => Err((
                    -32602,
                    "agent.logs requires params.id and params.stream".into(),
                )),
            },
            "memory.stats" => crate::memory::stats().map_err(|e| (-32000, e)),
            "memory.recall" => match params.get("query").and_then(Value::as_str) {
                Some(query) if !query.trim().is_empty() => {
                    crate::memory::recall(query).map_err(|e| (-32000, e))
                }
                _ => Err((
                    -32602,
                    "memory.recall requires a non-empty params.query".into(),
                )),
            },
            "memory.insights" => crate::memory::insights().map_err(|e| (-32000, e)),
            "memory.add" => {
                let kind = params
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("agent_note");
                let title = params.get("title").and_then(Value::as_str).unwrap_or("");
                let content = params.get("content").and_then(Value::as_str).unwrap_or("");
                crate::memory::remember(kind, title, content).map_err(|e| (-32602, e))
            }
            "system.shutdown" => agent_manager::stop_all(&agents)
                .map(|stopped| json!({"state":"stopping","agents":stopped}))
                .map_err(|e| (-32000, e)),
            _ => Err((-32601, "Method not found".into())),
        };

        let response = match result {
            Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
            Err((code, message)) => {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
            }
        };
        if writeln!(writer, "{response}").is_err() {
            break;
        }
        if method == "system.shutdown" {
            running.store(false, Ordering::SeqCst);
            break;
        }
    }
}
