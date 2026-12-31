use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn temp_home() -> std::path::PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let home = std::env::temp_dir().join(format!("mili-acp-{nonce}"));
    fs::create_dir_all(&home).unwrap();
    home
}

fn start_acp(
    home: &std::path::Path,
    extra_env: &[(&str, &str)],
) -> (Child, ChildStdin, BufReader<ChildStdout>) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mx"));
    command
        .arg("acp")
        .arg("serve")
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in extra_env {
        command.env(key, value);
    }
    let mut child = command.spawn().unwrap();
    let stdin = child.stdin.take().unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    (child, stdin, stdout)
}

fn send(stdin: &mut ChildStdin, request: &Value) {
    writeln!(stdin, "{request}").unwrap();
    stdin.flush().unwrap();
}

fn receive(stdout: &mut BufReader<ChildStdout>) -> Value {
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    assert!(!line.is_empty(), "ACP process closed stdout unexpectedly");
    serde_json::from_str(&line).unwrap()
}

#[test]
fn acp_v1_negotiates_creates_and_replays_persistent_sessions() {
    let home = temp_home();
    let (mut child, mut stdin, mut stdout) = start_acp(&home, &[]);
    send(
        &mut stdin,
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":2,"capabilities":{},"clientInfo":{"name":"test-client","version":"1"}}}),
    );
    assert_eq!(receive(&mut stdout)["result"]["protocolVersion"], 1);

    let cwd = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .to_string();
    send(
        &mut stdin,
        &json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":cwd,"mcpServers":[]}}),
    );
    let created = receive(&mut stdout);
    let session_id = created["result"]["sessionId"].as_str().unwrap();

    let db = Connection::open(home.join("data/nexus/memory.db")).unwrap();
    db.execute(
        "UPDATE acp_sessions SET history_json=?1 WHERE id=?2",
        rusqlite::params![
            json!([
                {"role":"user","content":"hello"},
                {"role":"assistant","content":"hello back"}
            ])
            .to_string(),
            session_id
        ],
    )
    .unwrap();

    send(
        &mut stdin,
        &json!({"jsonrpc":"2.0","id":3,"method":"session/load","params":{"sessionId":session_id,"cwd":cwd,"mcpServers":[]}}),
    );
    let user_update = receive(&mut stdout);
    let assistant_update = receive(&mut stdout);
    let loaded = receive(&mut stdout);
    assert_eq!(
        user_update["params"]["update"]["sessionUpdate"],
        "user_message_chunk"
    );
    assert_eq!(
        assistant_update["params"]["update"]["sessionUpdate"],
        "agent_message_chunk"
    );
    assert_eq!(loaded["id"], 3);
    assert_eq!(loaded["result"], json!({}));

    drop(stdin);
    assert!(child.wait().unwrap().success());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn acp_session_cancel_interrupts_an_inflight_provider_request() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (accepted_tx, accepted_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        accepted_tx.send(()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut buffer = [0u8; 2048];
        loop {
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
    });

    let home = temp_home();
    let base_url = format!("http://{address}/v1");
    let (mut child, mut stdin, mut stdout) = start_acp(
        &home,
        &[
            ("MILI_ACP_PROVIDER", "openai"),
            ("MILI_ACP_MODEL", "mock-model"),
            ("MILI_OPENAI_BASE_URL", &base_url),
            ("MILI_OPENAI_API_KEY", "test-key"),
        ],
    );
    send(
        &mut stdin,
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
    );
    receive(&mut stdout);
    let cwd = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .to_string();
    send(
        &mut stdin,
        &json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":cwd,"mcpServers":[]}}),
    );
    let session_id = receive(&mut stdout)["result"]["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();

    send(
        &mut stdin,
        &json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"sessionId":session_id,"prompt":[{"type":"text","text":"please wait"}]}}),
    );
    accepted_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("provider request should start");
    send(
        &mut stdin,
        &json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session_id}}),
    );
    let cancelled = receive(&mut stdout);
    assert_eq!(cancelled["id"], 3);
    assert_eq!(cancelled["result"]["stopReason"], "cancelled");

    drop(stdin);
    assert!(child.wait().unwrap().success());
    server.join().unwrap();
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn acp_prompt_uses_the_configured_provider_and_persists_the_reply() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut request = Vec::new();
        let mut buffer = [0u8; 4096];
        let header_end;
        loop {
            let count = stream.read(&mut buffer).unwrap();
            request.extend_from_slice(&buffer[..count]);
            if let Some(position) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                header_end = position + 4;
                break;
            }
        }
        let headers = String::from_utf8_lossy(&request[..header_end]).to_ascii_lowercase();
        assert!(headers.contains("authorization: bearer test-key"));
        let content_length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .unwrap()
            .trim()
            .parse::<usize>()
            .unwrap();
        while request.len() < header_end + content_length {
            let count = stream.read(&mut buffer).unwrap();
            request.extend_from_slice(&buffer[..count]);
        }
        let body = json!({
            "choices":[{"message":{"role":"assistant","content":"ACP_PROVIDER_OK"},"finish_reason":"stop"}]
        }).to_string();
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
    });

    let home = temp_home();
    let base_url = format!("http://{address}/v1");
    let (mut child, mut stdin, mut stdout) = start_acp(
        &home,
        &[
            ("MILI_ACP_PROVIDER", "openai"),
            ("MILI_ACP_MODEL", "mock-model"),
            ("MILI_OPENAI_BASE_URL", &base_url),
            ("MILI_OPENAI_API_KEY", "test-key"),
        ],
    );
    send(
        &mut stdin,
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
    );
    receive(&mut stdout);
    let cwd = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .to_string();
    send(
        &mut stdin,
        &json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":cwd,"mcpServers":[]}}),
    );
    let session_id = receive(&mut stdout)["result"]["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();

    send(
        &mut stdin,
        &json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"sessionId":session_id,"prompt":[{"type":"text","text":"Say hello"}]}}),
    );
    let update = receive(&mut stdout);
    let completed = receive(&mut stdout);
    assert_eq!(
        update["params"]["update"]["sessionUpdate"],
        "agent_message_chunk"
    );
    assert_eq!(
        update["params"]["update"]["content"]["text"],
        "ACP_PROVIDER_OK"
    );
    assert_eq!(completed["result"]["stopReason"], "end_turn");

    let db = Connection::open(home.join("data/nexus/memory.db")).unwrap();
    let history: String = db
        .query_row(
            "SELECT history_json FROM acp_sessions WHERE id=?1",
            [&session_id],
            |row| row.get(0),
        )
        .unwrap();
    let history: Value = serde_json::from_str(&history).unwrap();
    assert_eq!(history.as_array().unwrap().len(), 2);
    drop(stdin);
    assert!(child.wait().unwrap().success());
    server.join().unwrap();
    fs::remove_dir_all(home).unwrap();
}
