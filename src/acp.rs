use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn db_path() -> PathBuf {
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("nexus").join("memory.db")
}

fn open() -> Result<Connection, String> {
    let path = db_path();
    let parent = path.parent().ok_or("Invalid ACP database path")?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    let _ = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .map_err(|error| error.to_string())?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
        .map_err(|error| error.to_string())?;
    let db = Connection::open(path).map_err(|error| error.to_string())?;
    let _ = db.execute_batch(
        "PRAGMA busy_timeout=5000; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
    );
    db.execute_batch("CREATE TABLE IF NOT EXISTS acp_sessions (id TEXT PRIMARY KEY, cwd TEXT NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL, history_json TEXT NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);")
        .map_err(|error| error.to_string())?;
    Ok(db)
}

fn response(id: Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message.into()}})
}

fn text_from_prompt(prompt: &Value) -> Result<String, String> {
    let blocks = prompt
        .as_array()
        .ok_or("session/prompt requires a prompt array")?;
    let mut parts = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    parts.push(text.to_owned());
                }
            }
            Some(other) => {
                return Err(format!(
                    "Unsupported ACP content block: {other}; this adapter currently accepts text blocks only"
                ));
            }
            None => return Err("ACP content block is missing its type".into()),
        }
    }
    let text = parts.join("\n");
    if text.trim().is_empty() {
        return Err("Prompt text cannot be empty".into());
    }
    Ok(text)
}

fn history_updates(session_id: &str, history: &[Value]) -> Vec<Value> {
    history
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let role = item.get("role").and_then(Value::as_str).unwrap_or("");
            let text = item.get("content").and_then(Value::as_str).unwrap_or("");
            let update_type = match role {
                "user" => "user_message_chunk",
                "assistant" => "agent_message_chunk",
                _ => return None,
            };
            Some(json!({
                "jsonrpc":"2.0","method":"session/update",
                "params":{"sessionId":session_id,"update":{
                    "sessionUpdate":update_type,
                    "messageId":format!("{session_id}-{index}"),
                    "content":{"type":"text","text":text}
                }}
            }))
        })
        .collect()
}

#[cfg(test)]
fn dispatch(request: Value) -> Option<Vec<Value>> {
    dispatch_with_cancellations(
        request,
        &Arc::new(Mutex::new(std::collections::HashMap::new())),
    )
}

fn dispatch_with_cancellations(
    request: Value,
    cancellations: &Arc<Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>>,
) -> Option<Vec<Value>> {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let notification = request
        .as_object()
        .is_some_and(|object| !object.contains_key("id"));
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    if notification {
        // ACP notifications such as session/cancel are accepted; prompt cancellation is not advertised.
        return None;
    }

    let result = match method {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(Value::as_u64);
            match requested {
                None => vec![error(
                    id,
                    -32602,
                    "initialize requires an integer protocolVersion",
                )],
                Some(version) if version < 1 => vec![
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32022,"message":"Unsupported protocol version","data":{"requested":version,"supported":[1]}}}),
                ],
                Some(_) => vec![response(
                    id,
                    json!({
                        "protocolVersion":1,
                        "agentInfo":{"name":"mili-acp","title":"MILI Agent Platform","version":env!("CARGO_PKG_VERSION")},
                        "agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":false,"audio":false,"embeddedContext":false}}
                    }),
                )],
            }
        }
        "session/new" => {
            let cwd = params.get("cwd").and_then(Value::as_str).unwrap_or("");
            let path = PathBuf::from(cwd);
            if !path.is_absolute() || !path.is_dir() {
                vec![error(
                    id,
                    -32602,
                    "session/new requires an existing absolute cwd",
                )]
            } else {
                let provider = env::var("MILI_ACP_PROVIDER").unwrap_or_else(|_| "ollama".into());
                let model =
                    env::var("MILI_ACP_MODEL").unwrap_or_else(|_| "qwen2.5-coder:1.5b-base".into());
                let session_id = format!(
                    "mili-session-{}-{}",
                    now(),
                    NEXT_SESSION.fetch_add(1, Ordering::Relaxed)
                );
                match open().and_then(|db| db.execute(
                    "INSERT INTO acp_sessions(id,cwd,provider,model,history_json,created_at,updated_at) VALUES(?1,?2,?3,?4,'[]',?5,?5)",
                    params![session_id,cwd,provider,model,now()]
                ).map_err(|error| error.to_string())) {
                    Ok(_) => {
                        crate::agent_manager::audit_action("acp.session.new",Some(&session_id),&json!({"provider":provider,"model":model,"cwd":cwd}));
                        vec![response(id, json!({"sessionId":session_id}))]
                    },
                    Err(error_message) => vec![error(id, -32000, error_message)],
                }
            }
        }
        "session/load" => {
            let session_id = params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or("");
            let requested_cwd = params.get("cwd").and_then(Value::as_str).unwrap_or("");
            match open().and_then(|db| {
                db.query_row(
                    "SELECT cwd,history_json FROM acp_sessions WHERE id=?1",
                    params![session_id],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()
                .map_err(|error| error.to_string())
            }) {
                Ok(Some((cwd, history_json))) if requested_cwd == cwd => {
                    let history: Vec<Value> =
                        serde_json::from_str(&history_json).unwrap_or_default();
                    let mut updates = history_updates(session_id, &history);
                    updates.push(response(id, json!({})));
                    updates
                }
                Ok(Some((cwd, _))) => vec![error(
                    id,
                    -32602,
                    format!("session/load cwd mismatch; expected {cwd}"),
                )],
                Ok(None) => vec![error(id, -32004, "Unknown ACP session")],
                Err(error_message) => vec![error(id, -32000, error_message)],
            }
        }
        "session/prompt" => {
            let session_id = params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or("");
            let user_text = match text_from_prompt(&params["prompt"]) {
                Ok(text) => text,
                Err(message) => return Some(vec![error(id, -32602, message)]),
            };
            let session = open().and_then(|db| {
                db.query_row(
                    "SELECT cwd,provider,model,history_json FROM acp_sessions WHERE id=?1",
                    params![session_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                        ))
                    },
                )
                .optional()
                .map_err(|error| error.to_string())
            });
            match session {
                Ok(Some((cwd, provider, model, history_json))) => {
                    let mut history: Vec<Value> =
                        serde_json::from_str(&history_json).unwrap_or_default();
                    let transcript = history
                        .iter()
                        .filter_map(|item| {
                            Some(format!(
                                "{}: {}",
                                item.get("role")?.as_str()?,
                                item.get("content")?.as_str()?
                            ))
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    let full_prompt = if transcript.is_empty() {
                        user_text.clone()
                    } else {
                        format!("Conversation so far:\n{transcript}\nuser: {user_text}")
                    };
                    let cancellation = Arc::new(AtomicBool::new(false));
                    if let Ok(mut active) = cancellations.lock() {
                        active.insert(session_id.to_owned(), Arc::clone(&cancellation));
                    }
                    let answer = crate::llm::chat_cancellable(
                        &provider,
                        &model,
                        &full_prompt,
                        Some(&format!(
                            "You are MILI, a coding assistant. Work within this project directory: {cwd}. Be precise. Do not claim to have executed tools or changed files."
                        )),
                        Some(&cancellation),
                    );
                    if let Ok(mut active) = cancellations.lock() {
                        active.remove(session_id);
                    }
                    match answer {
                        Ok(answer) => {
                            let content = answer["content"].as_str().unwrap_or("").to_owned();
                            history.push(json!({"role":"user","content":user_text}));
                            history.push(json!({"role":"assistant","content":content}));
                            let history_json =
                                serde_json::to_string(&history).unwrap_or_else(|_| "[]".into());
                            let save = open().and_then(|db| db.execute("UPDATE acp_sessions SET history_json=?1,updated_at=?2 WHERE id=?3", params![history_json,now(),session_id]).map_err(|error| error.to_string()));
                            match save {
                                Ok(_) => {
                                    crate::agent_manager::audit_action(
                                        "acp.session.prompt",
                                        Some(session_id),
                                        &json!({"provider":provider,"model":model,"prompt_chars":user_text.len()}),
                                    );
                                    let notification = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session_id,"update":{"sessionUpdate":"agent_message_chunk","messageId":format!("{session_id}-{}",history.len()-1),"content":{"type":"text","text":content}}}});
                                    vec![
                                        notification,
                                        response(id, json!({"stopReason":"end_turn"})),
                                    ]
                                }
                                Err(message) => vec![error(id, -32000, message)],
                            }
                        }
                        Err(_message) if cancellation.load(Ordering::SeqCst) => {
                            history.push(json!({"role":"user","content":user_text}));
                            let history_json =
                                serde_json::to_string(&history).unwrap_or_else(|_| "[]".into());
                            let _ = open().and_then(|db| {
                                db.execute(
                                "UPDATE acp_sessions SET history_json=?1,updated_at=?2 WHERE id=?3",
                                params![history_json,now(),session_id]
                            ).map_err(|error|error.to_string())
                            });
                            crate::agent_manager::audit_action(
                                "acp.session.cancel",
                                Some(session_id),
                                &json!({"provider":provider,"model":model}),
                            );
                            vec![response(id, json!({"stopReason":"cancelled"}))]
                        }
                        Err(message) => vec![error(id, -32020, message)],
                    }
                }
                Ok(None) => vec![error(id, -32004, "Unknown ACP session")],
                Err(message) => vec![error(id, -32000, message)],
            }
        }
        "session/cancel" => vec![response(id, json!({}))],
        "ping" => vec![response(id, json!({}))],
        _ => vec![error(id, -32601, format!("Method not found: {method}"))],
    };
    Some(result)
}

pub fn serve() -> Result<(), String> {
    let (sender, receiver) = mpsc::channel::<String>();
    let cancellations: Arc<Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>> =
        Arc::new(Mutex::new(std::collections::HashMap::new()));
    let reader_cancellations = Arc::clone(&cancellations);
    thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else {
                break;
            };
            if let Ok(request) = serde_json::from_str::<Value>(&line)
                && request.get("method").and_then(Value::as_str) == Some("session/cancel")
                && let Some(session_id) =
                    request.pointer("/params/sessionId").and_then(Value::as_str)
                && let Ok(active) = reader_cancellations.lock()
                && let Some(token) = active.get(session_id)
            {
                token.store(true, Ordering::SeqCst);
            }
            if sender.send(line).is_err() {
                break;
            }
        }
    });

    let stdout = io::stdout();
    let mut writer = io::BufWriter::new(stdout.lock());
    for line in receiver {
        if line.trim().is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(error) => {
                writeln!(writer, "{}", json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("Parse error: {error}")}})).map_err(|e|e.to_string())?;
                writer.flush().map_err(|e| e.to_string())?;
                continue;
            }
        };
        if let Some(responses) = dispatch_with_cancellations(request, &cancellations) {
            for response in responses {
                writeln!(writer, "{response}").map_err(|error| error.to_string())?;
            }
            writer.flush().map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{dispatch, text_from_prompt};
    use serde_json::json;

    #[test]
    fn initialize_advertises_acp_session_capabilities() {
        let result =
            dispatch(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":2,"capabilities":{},"clientInfo":{"name":"test","version":"1"}}})).unwrap();
        assert_eq!(result[0]["result"]["protocolVersion"], 1);
        assert_eq!(
            result[0]["result"]["agentCapabilities"]["loadSession"],
            true
        );
    }

    #[test]
    fn initialize_rejects_unsupported_protocol_versions() {
        let result = dispatch(json!({
            "jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":0}
        }))
        .unwrap();
        assert_eq!(result[0]["error"]["code"], -32022);
    }

    #[test]
    fn session_history_replay_uses_acp_update_notifications() {
        let history = vec![
            json!({"role":"user","content":"hello"}),
            json!({"role":"assistant","content":"hi"}),
        ];
        let updates = super::history_updates("session-1", &history);
        assert_eq!(updates.len(), 2);
        assert_eq!(
            updates[0]["params"]["update"]["sessionUpdate"],
            "user_message_chunk"
        );
        assert_eq!(
            updates[1]["params"]["update"]["sessionUpdate"],
            "agent_message_chunk"
        );
    }

    #[test]
    fn prompt_accepts_text_and_rejects_unsupported_content() {
        assert_eq!(
            text_from_prompt(&json!([{"type":"text","text":"hello"}])).unwrap(),
            "hello"
        );
        assert!(text_from_prompt(&json!([{"type":"image"}])).is_err());
    }

    #[test]
    fn notifications_do_not_emit_responses() {
        assert!(
            dispatch(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"x"}}))
                .is_none()
        );
    }
}
