use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env, fs,
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub type AgentStore = Arc<Mutex<HashMap<String, Agent>>>;

#[cfg(test)]
thread_local! {
    static TEST_DATABASE_PATH: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn set_test_database_path(path: PathBuf) {
    TEST_DATABASE_PATH.with(|current| *current.borrow_mut() = Some(path));
}

pub struct Agent {
    id: String,
    name: String,
    executable: PathBuf,
    workspace: PathBuf,
    child: Option<Child>,
    pid: u32,
    stdout_path: PathBuf,
    stderr_path: PathBuf,
    state: String,
    started_at: u64,
    exit_code: Option<i32>,
}

fn database_path() -> PathBuf {
    #[cfg(test)]
    if let Some(path) = TEST_DATABASE_PATH.with(|current| current.borrow().clone()) {
        return path;
    }
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("nexus").join("memory.db")
}

fn open_database() -> Result<Connection, String> {
    let path = database_path();
    let parent = path.parent().ok_or("Invalid agent database path")?;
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
    let db = Connection::open(&path).map_err(|error| error.to_string())?;
    let _ = db.execute_batch(
        "PRAGMA busy_timeout=5000; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
    );
    Ok(db)
}

fn audit(action: &str, agent_id: Option<&str>, details: &Value) {
    if let Ok(db) = open_database() {
        let _ = db.execute_batch("CREATE TABLE IF NOT EXISTS audit_log (id INTEGER PRIMARY KEY AUTOINCREMENT, occurred_at INTEGER NOT NULL, actor TEXT NOT NULL, action TEXT NOT NULL, resource_id TEXT, details TEXT NOT NULL); CREATE INDEX IF NOT EXISTS idx_audit_time ON audit_log(occurred_at DESC); CREATE TABLE IF NOT EXISTS agent_sessions (id TEXT PRIMARY KEY, name TEXT NOT NULL, executable TEXT NOT NULL, workspace TEXT NOT NULL, pid INTEGER NOT NULL, stdout_path TEXT NOT NULL, stderr_path TEXT NOT NULL, state TEXT NOT NULL, started_at INTEGER NOT NULL, exit_code INTEGER);");
        let _ = db.execute("INSERT INTO audit_log(occurred_at,actor,action,resource_id,details) VALUES(?1,'local-user',?2,?3,?4)", params![now() as i64, action, agent_id, details.to_string()]);
    }
}

fn persist_agent(agent: &Agent) {
    if let Ok(db) = open_database() {
        let _ = db.execute_batch("CREATE TABLE IF NOT EXISTS agent_sessions (id TEXT PRIMARY KEY, name TEXT NOT NULL, executable TEXT NOT NULL, workspace TEXT NOT NULL, pid INTEGER NOT NULL, stdout_path TEXT NOT NULL, stderr_path TEXT NOT NULL, state TEXT NOT NULL, started_at INTEGER NOT NULL, exit_code INTEGER);");
        let _ = db.execute("INSERT INTO agent_sessions(id,name,executable,workspace,pid,stdout_path,stderr_path,state,started_at,exit_code) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) ON CONFLICT(id) DO UPDATE SET state=excluded.state,exit_code=excluded.exit_code", params![agent.id,agent.name,agent.executable.to_string_lossy(),agent.workspace.to_string_lossy(),agent.pid as i64,agent.stdout_path.to_string_lossy(),agent.stderr_path.to_string_lossy(),agent.state,agent.started_at as i64,agent.exit_code]);
    }
}

pub fn audit_action(action: &str, resource_id: Option<&str>, details: &Value) {
    audit(action, resource_id, details);
}

#[cfg(test)]
fn empty_store() -> AgentStore {
    Arc::new(Mutex::new(HashMap::new()))
}

pub fn new_store() -> AgentStore {
    let mut store = HashMap::new();
    if let Ok(db) = open_database() {
        let mut stmt = match db.prepare("SELECT id,name,executable,workspace,pid,stdout_path,stderr_path,state,started_at,exit_code FROM agent_sessions WHERE state IN ('running','orphaned')") {
            Ok(stmt) => stmt, Err(_) => return Arc::new(Mutex::new(store))
        };
        let rows = stmt.query_map([], |row| {
            Ok(Agent {
                id: row.get(0)?,
                name: row.get(1)?,
                executable: PathBuf::from(row.get::<_, String>(2)?),
                workspace: PathBuf::from(row.get::<_, String>(3)?),
                pid: row.get::<_, i64>(4)? as u32,
                stdout_path: PathBuf::from(row.get::<_, String>(5)?),
                stderr_path: PathBuf::from(row.get::<_, String>(6)?),
                state: row.get(7)?,
                started_at: row.get::<_, i64>(8)? as u64,
                exit_code: row.get(9)?,
                child: None,
            })
        });
        if let Ok(rows) = rows {
            for row in rows.flatten() {
                store.insert(row.id.clone(), row);
            }
        }
    }
    Arc::new(Mutex::new(store))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
    {
        return Err("Agent name must be 1-64 ASCII letters, digits, '-' or '_'".into());
    }
    Ok(())
}

fn validate_workspace(value: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err("Agent workspace must be an absolute path".into());
    }
    let canonical = fs::canonicalize(&path)
        .map_err(|error| format!("Cannot resolve agent workspace: {error}"))?;
    if !canonical.is_dir() {
        return Err("Agent workspace must be an existing directory".into());
    }
    if canonical == Path::new("/") {
        return Err("The filesystem root cannot be an agent workspace".into());
    }
    Ok(canonical)
}

fn validate_executable(value: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err("Agent executable must be an absolute path; PATH lookup is disabled".into());
    }
    let canonical = fs::canonicalize(&path)
        .map_err(|error| format!("Cannot resolve agent executable: {error}"))?;
    let metadata = fs::metadata(&canonical)
        .map_err(|error| format!("Cannot inspect agent executable: {error}"))?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return Err("Agent executable must be a regular executable file".into());
    }
    Ok(canonical)
}

fn sandbox_process_matches(agent: &Agent) -> bool {
    let Ok(command_line) = fs::read(format!("/proc/{}/cmdline", agent.pid)) else {
        return false;
    };
    let args = command_line
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    let is_bwrap = args
        .iter()
        .any(|arg| *arg == b"bwrap" || arg.ends_with(b"/bwrap"));
    let workspace = agent.workspace.to_string_lossy();
    let has_workspace_bind = args.windows(3).any(|window| {
        window[0] == b"--bind"
            && window[1] == workspace.as_bytes()
            && window[2] == workspace.as_bytes()
    });
    is_bwrap && has_workspace_bind && killpg(Pid::from_raw(agent.pid as i32), None).is_ok()
}

fn agent_json(agent: &mut Agent) -> Result<Value, String> {
    let previous_state = agent.state.clone();
    if agent.state == "running" {
        if let Some(child) = agent.child.as_mut() {
            if let Some(status) = child
                .try_wait()
                .map_err(|error| format!("Cannot inspect agent process: {error}"))?
            {
                agent.exit_code = status.code();
                agent.state = if status.success() {
                    "succeeded"
                } else {
                    "failed"
                }
                .into();
            }
        } else if sandbox_process_matches(agent) {
            agent.state = "orphaned".into();
        } else {
            agent.state = "interrupted".into();
        }
    }
    if agent.state != previous_state {
        persist_agent(agent);
        audit(
            "agent.state_changed",
            Some(&agent.id),
            &json!({"from":previous_state,"to":agent.state,"pid":agent.pid,"exit_code":agent.exit_code}),
        );
    }
    Ok(json!({
        "id": agent.id, "name": agent.name, "executable": agent.executable,
        "workspace": agent.workspace, "pid": agent.pid, "state": agent.state,
        "started_at": agent.started_at, "exit_code": agent.exit_code,
        "stdout": agent.stdout_path, "stderr": agent.stderr_path
    }))
}

pub fn list(store: &AgentStore) -> Result<Value, String> {
    let mut agents = store
        .lock()
        .map_err(|_| "Agent registry lock is poisoned")?;
    let mut values = Vec::with_capacity(agents.len());
    for agent in agents.values_mut() {
        values.push(agent_json(agent)?);
    }
    values.sort_by(|a, b| {
        a.get("started_at")
            .and_then(Value::as_u64)
            .cmp(&b.get("started_at").and_then(Value::as_u64))
    });
    Ok(json!({"agents":values,"count":values.len()}))
}

pub fn get(store: &AgentStore, id: &str) -> Result<Value, String> {
    let mut agents = store
        .lock()
        .map_err(|_| "Agent registry lock is poisoned")?;
    let agent = agents
        .get_mut(id)
        .ok_or_else(|| format!("Unknown agent: {id}"))?;
    agent_json(agent)
}

pub fn spawn(store: &AgentStore, params: &Value) -> Result<Value, (i64, String)> {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    validate_name(name).map_err(|error| (-32602, error))?;
    let workspace_value = params
        .get("workspace")
        .and_then(Value::as_str)
        .unwrap_or("");
    let workspace = validate_workspace(workspace_value).map_err(|error| (-32602, error))?;
    let executable_value = params
        .get("executable")
        .and_then(Value::as_str)
        .unwrap_or("");
    let executable = validate_executable(executable_value).map_err(|error| (-32602, error))?;
    let args = match params.get("args") {
        None => Vec::new(),
        Some(value) => value
            .as_array()
            .cloned()
            .ok_or((-32602, "Agent args must be an array of strings".to_string()))?,
    };
    if args.len() > 128 {
        return Err((-32602, "Agent argument list cannot exceed 128 items".into()));
    }
    let mut command_args = Vec::with_capacity(args.len());
    let mut total_bytes = 0usize;
    for arg in args {
        let value = arg
            .as_str()
            .ok_or((-32602, "Every agent argument must be a string".to_string()))?;
        total_bytes += value.len();
        if value.len() > 4096 || total_bytes > 32768 {
            return Err((-32602, "Agent arguments exceed the 32 KiB limit".into()));
        }
        command_args.push(value.to_owned());
    }

    let mut agents = store
        .lock()
        .map_err(|_| (-32000, "Agent registry lock is poisoned".into()))?;
    let active_count = agents
        .values()
        .filter(|agent| matches!(agent.state.as_str(), "running" | "orphaned"))
        .count();
    if active_count >= 32 {
        return Err((
            -32010,
            "The Agent Runtime limit is 32 concurrent agents".into(),
        ));
    }

    let logs_dir = database_path()
        .parent()
        .unwrap_or_else(|| std::path::Path::new("/tmp"))
        .join("agents");
    fs::create_dir_all(&logs_dir).map_err(|error| {
        (
            -32010,
            format!("Cannot create agent log directory: {error}"),
        )
    })?;
    fs::set_permissions(&logs_dir, fs::Permissions::from_mode(0o700)).map_err(|error| {
        (
            -32010,
            format!("Cannot secure agent log directory: {error}"),
        )
    })?;
    let id = format!(
        "agent-{}-{}",
        now(),
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    );
    let stdout_path = logs_dir.join(format!("{id}.stdout.log"));
    let stderr_path = logs_dir.join(format!("{id}.stderr.log"));
    let stdout_file = fs::File::create(&stdout_path)
        .map_err(|error| (-32010, format!("Cannot create stdout log: {error}")))?;
    let stderr_file = fs::File::create(&stderr_path)
        .map_err(|error| (-32010, format!("Cannot create stderr log: {error}")))?;

    let mut command = Command::new("/usr/bin/prlimit");
    command.args([
        "--as=4294967296",
        "--cpu=600",
        "--nofile=256",
        "--fsize=268435456",
        "--core=0",
        "--",
        "bwrap",
    ]);
    command.args([
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
        "--cap-drop",
        "ALL",
        "--ro-bind",
        "/",
        "/",
        "--tmpfs",
        "/home",
        "--tmpfs",
        "/tmp",
        "--tmpfs",
        "/root",
        "--tmpfs",
        "/mnt",
        "--tmpfs",
        "/media",
        "--tmpfs",
        "/run",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
    ]);
    let mut parent = PathBuf::from("/");
    if let Some(workspace_parent) = workspace.parent() {
        for component in workspace_parent
            .strip_prefix("/")
            .unwrap_or(workspace_parent)
            .components()
        {
            parent.push(component);
            command.arg("--dir").arg(&parent);
        }
    }
    command
        .arg("--dir")
        .arg(&workspace)
        .arg("--bind")
        .arg(&workspace)
        .arg(&workspace)
        .arg("--chdir")
        .arg(&workspace)
        .arg("--")
        .arg(&executable)
        .args(&command_args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file))
        .env_clear()
        .process_group(0);
    command
        .env(
            "PATH",
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        )
        .env("HOME", "/tmp")
        .env("TMPDIR", "/tmp")
        .env("LANG", "C.UTF-8");

    let child = command.spawn().map_err(|error| {
        (
            -32010,
            format!("Could not start sandboxed agent (bubblewrap required): {error}"),
        )
    })?;
    let pid = child.id();
    let agent = Agent {
        id: id.clone(),
        name: name.into(),
        executable: executable.clone(),
        workspace: workspace.clone(),
        child: Some(child),
        pid,
        stdout_path,
        stderr_path,
        state: "running".into(),
        started_at: now(),
        exit_code: None,
    };
    persist_agent(&agent);
    audit(
        "agent.spawn",
        Some(&id),
        &json!({"name":name,"pid":pid,"workspace":workspace,"executable":executable,"sandbox":"bubblewrap","network":false}),
    );
    agents.insert(id.clone(), agent);
    Ok(
        json!({"id":id,"pid":pid,"name":name,"state":"running","sandbox":"bubblewrap","network":false}),
    )
}

fn terminate(agent: &mut Agent) -> Result<(), String> {
    if !matches!(agent.state.as_str(), "running" | "orphaned") {
        return Ok(());
    }
    if agent.child.is_none() && !sandbox_process_matches(agent) {
        agent.state = "interrupted".into();
        return Ok(());
    }
    let pid = Pid::from_raw(agent.pid as i32);
    let _ = killpg(pid, Signal::SIGTERM);
    for _ in 0..20 {
        if let Some(child) = agent.child.as_mut() {
            if let Some(status) = child
                .try_wait()
                .map_err(|error| format!("Cannot inspect agent process: {error}"))?
            {
                agent.exit_code = status.code();
                agent.state = "cancelled".into();
                return Ok(());
            }
        } else if killpg(pid, None).is_err() {
            agent.state = "cancelled".into();
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = killpg(pid, Signal::SIGKILL);
    if let Some(child) = agent.child.as_mut() {
        let status = child
            .wait()
            .map_err(|error| format!("Cannot reap agent process: {error}"))?;
        agent.exit_code = status.code();
    }
    agent.state = "cancelled".into();
    Ok(())
}

pub fn stop(store: &AgentStore, id: &str) -> Result<Value, String> {
    let mut agents = store
        .lock()
        .map_err(|_| "Agent registry lock is poisoned")?;
    let agent = agents
        .get_mut(id)
        .ok_or_else(|| format!("Unknown agent: {id}"))?;
    terminate(agent)?;
    persist_agent(agent);
    audit(
        "agent.stop",
        Some(id),
        &json!({"state":agent.state,"pid":agent.pid}),
    );
    Ok(json!({"id":id,"state":agent.state}))
}

pub fn logs(store: &AgentStore, id: &str, stream: &str) -> Result<Value, String> {
    let mut agents = store
        .lock()
        .map_err(|_| "Agent registry lock is poisoned")?;
    let agent = agents
        .get_mut(id)
        .ok_or_else(|| format!("Unknown agent: {id}"))?;
    let _ = agent_json(agent)?;
    let path = match stream {
        "stdout" => &agent.stdout_path,
        "stderr" => &agent.stderr_path,
        _ => return Err("stream must be stdout or stderr".into()),
    };
    let content =
        fs::read_to_string(path).map_err(|error| format!("Cannot read agent log: {error}"))?;
    let tail = content
        .chars()
        .rev()
        .take(16_384)
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    Ok(
        json!({"id":id,"stream":stream,"state":agent.state,"content":tail,"truncated":content.len() > 16_384}),
    )
}

pub fn stop_all(store: &AgentStore) -> Result<Value, String> {
    let mut agents = store
        .lock()
        .map_err(|_| "Agent registry lock is poisoned")?;
    let mut stopped = 0usize;
    for agent in agents.values_mut() {
        if matches!(agent.state.as_str(), "running" | "orphaned") {
            terminate(agent)?;
            stopped += 1;
        }
    }
    audit(
        "agent.stop_all",
        None,
        &json!({"stopped":stopped,"count":agents.len()}),
    );
    for agent in agents.values() {
        persist_agent(agent);
    }
    Ok(json!({"stopped":stopped,"count":agents.len()}))
}

pub fn sessions() -> Result<Value, String> {
    let db = open_database()?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS agent_sessions (id TEXT PRIMARY KEY, name TEXT NOT NULL, executable TEXT NOT NULL, workspace TEXT NOT NULL, pid INTEGER NOT NULL, stdout_path TEXT NOT NULL, stderr_path TEXT NOT NULL, state TEXT NOT NULL, started_at INTEGER NOT NULL, exit_code INTEGER);").map_err(|error|error.to_string())?;
    let mut statement = db.prepare("SELECT id,name,pid,state,started_at,workspace,stdout_path,stderr_path FROM agent_sessions ORDER BY started_at DESC LIMIT 100").map_err(|error|error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok(
                json!({"id":row.get::<_,String>(0)?,"name":row.get::<_,String>(1)?,
        "pid":row.get::<_,i64>(2)?,"state":row.get::<_,String>(3)?,
        "started_at":row.get::<_,i64>(4)?,"workspace":row.get::<_,String>(5)?,
        "stdout":row.get::<_,String>(6)?,"stderr":row.get::<_,String>(7)?}),
            )
        })
        .map_err(|error| error.to_string())?;
    let mut sessions = Vec::new();
    for row in rows {
        sessions.push(row.map_err(|error| error.to_string())?);
    }
    Ok(json!({"sessions":sessions,"count":sessions.len()}))
}

pub fn audit_events(limit: usize) -> Result<Value, String> {
    let db = open_database()?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS audit_log (id INTEGER PRIMARY KEY AUTOINCREMENT, occurred_at INTEGER NOT NULL, actor TEXT NOT NULL, action TEXT NOT NULL, resource_id TEXT, details TEXT NOT NULL);").map_err(|error|error.to_string())?;
    let limit = limit.clamp(1, 500) as i64;
    let mut statement = db.prepare("SELECT id,occurred_at,actor,action,resource_id,details FROM audit_log ORDER BY id DESC LIMIT ?1").map_err(|error|error.to_string())?;
    let rows = statement
        .query_map(params![limit], |row| {
            let details: String = row.get(5)?;
            Ok(
                json!({"id":row.get::<_,i64>(0)?,"timestamp":row.get::<_,i64>(1)?,
            "actor":row.get::<_,String>(2)?,"action":row.get::<_,String>(3)?,
            "resource_id":row.get::<_,Option<String>>(4)?,
            "details":serde_json::from_str::<Value>(&details).unwrap_or(Value::Null)}),
            )
        })
        .map_err(|error| error.to_string())?;
    let mut events = Vec::new();
    for row in rows {
        events.push(row.map_err(|error| error.to_string())?);
    }
    Ok(json!({"events":events,"count":events.len()}))
}

#[cfg(test)]
mod tests {
    use super::{
        TEST_DATABASE_PATH, empty_store, get, list, logs, set_test_database_path, spawn, stop,
        stop_all,
    };
    use serde_json::json;
    use std::{
        fs,
        net::TcpListener,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn workspace() -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("mili-agent-{nonce}"));
        fs::create_dir_all(&path).unwrap();
        set_test_database_path(path.with_extension("data").join("nexus/memory.db"));
        path
    }

    fn cleanup(path: std::path::PathBuf) {
        let data = path.with_extension("data");
        let _ = fs::remove_dir_all(&path);
        let _ = fs::remove_dir_all(data);
        TEST_DATABASE_PATH.with(|current| *current.borrow_mut() = None);
    }

    #[test]
    fn rejects_relative_executables_and_invalid_workspaces() {
        let store = empty_store();
        let dir = workspace();
        let relative = json!({"name":"test","workspace":dir,"executable":"sleep","args":["1"]});
        assert!(
            spawn(&store, &relative)
                .unwrap_err()
                .1
                .contains("absolute path")
        );
        let missing = json!({"name":"test","workspace":"/does/not/exist","executable":"/usr/bin/sleep","args":["1"]});
        assert!(spawn(&store, &missing).unwrap_err().1.contains("workspace"));
        cleanup(dir);
    }

    #[test]
    fn spawns_lists_and_stops_an_agent_without_a_shell() {
        let store = empty_store();
        let dir = workspace();
        let request = json!({"name":"test-worker","workspace":dir,"executable":"/usr/bin/sleep","args":["30"]});
        let created = spawn(&store, &request).unwrap();
        let id = created["id"].as_str().unwrap();
        assert_eq!(created["state"], "running");
        let listed = list(&store).unwrap();
        assert!(
            listed["agents"]
                .as_array()
                .unwrap()
                .iter()
                .any(|agent| agent["id"] == id)
        );
        assert_eq!(get(&store, id).unwrap()["name"], "test-worker");
        assert_eq!(stop(&store, id).unwrap()["state"], "cancelled");
        let stopped = stop_all(&store).unwrap();
        assert_eq!(stopped["count"], 1);
        cleanup(dir);
    }

    #[test]
    fn naturally_exited_agents_are_reported_as_succeeded() {
        let store = empty_store();
        let dir = workspace();
        let request =
            json!({"name":"short-task","workspace":dir,"executable":"/usr/bin/true","args":[]});
        let created = spawn(&store, &request).unwrap();
        let id = created["id"].as_str().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(get(&store, id).unwrap()["state"], "succeeded");
        cleanup(dir);
    }

    #[test]
    fn sandbox_captures_output_and_blocks_writes_outside_workspace() {
        let store = empty_store();
        let dir = workspace();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let script = format!(
            "printf 'sandbox-output-ok\\n'; touch inside.txt; if touch /etc/mili-sandbox-escape 2>/dev/null; then echo outside-write-allowed; else echo outside-write-blocked; fi; if /usr/bin/curl --connect-timeout 1 --max-time 2 http://127.0.0.1:{port} >/dev/null 2>&1; then echo network-allowed; else echo network-blocked; fi"
        );
        let request = json!({"name":"sandbox-check","workspace":dir,"executable":"/usr/bin/sh","args":["-c",script]});
        let created = spawn(&store, &request).unwrap();
        let id = created["id"].as_str().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(150));
        let output = logs(&store, id, "stdout").unwrap();
        assert!(
            output["content"]
                .as_str()
                .unwrap()
                .contains("sandbox-output-ok")
        );
        assert!(
            output["content"]
                .as_str()
                .unwrap()
                .contains("outside-write-blocked")
        );
        assert!(dir.join("inside.txt").exists());
        assert!(
            output["content"]
                .as_str()
                .unwrap()
                .contains("network-blocked")
        );
        assert!(!std::path::Path::new("/etc/mili-sandbox-escape").exists());
        drop(listener);
        cleanup(dir);
    }
}
