use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env, fs,
    os::unix::{fs::PermissionsExt, process::CommandExt},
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

pub struct Agent {
    id: String,
    name: String,
    executable: PathBuf,
    workspace: PathBuf,
    child: Child,
    state: String,
    started_at: u64,
    exit_code: Option<i32>,
}

pub fn new_store() -> AgentStore {
    Arc::new(Mutex::new(HashMap::new()))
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

fn agent_json(agent: &mut Agent) -> Result<Value, String> {
    if agent.state == "running"
        && let Some(status) = agent
            .child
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
    Ok(json!({
        "id": agent.id,
        "name": agent.name,
        "executable": agent.executable,
        "workspace": agent.workspace,
        "pid": agent.child.id(),
        "state": agent.state,
        "started_at": agent.started_at,
        "exit_code": agent.exit_code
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
        .filter(|agent| agent.state == "running")
        .count();
    if active_count >= 32 {
        return Err((
            -32010,
            "The Agent Runtime limit is 32 concurrent agents".into(),
        ));
    }

    let mut command = Command::new(&executable);
    command
        .args(&command_args)
        .current_dir(&workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_clear()
        .process_group(0);

    // Keep only non-secret runtime variables. Credentials require a future explicit grant.
    for key in ["PATH", "HOME", "LANG", "LC_ALL", "TERM", "TMPDIR"] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }

    let child = command
        .spawn()
        .map_err(|error| (-32010, format!("Could not start agent process: {error}")))?;
    let pid = child.id();
    let id = format!(
        "agent-{pid}-{}-{}",
        now(),
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    );
    let agent = Agent {
        id: id.clone(),
        name: name.into(),
        executable,
        workspace,
        child,
        state: "running".into(),
        started_at: now(),
        exit_code: None,
    };
    agents.insert(id.clone(), agent);
    Ok(json!({"id":id,"pid":pid,"name":name,"state":"running"}))
}

fn terminate(agent: &mut Agent) -> Result<(), String> {
    if agent.state != "running" {
        return Ok(());
    }
    let pid = Pid::from_raw(agent.child.id() as i32);
    let _ = killpg(pid, Signal::SIGTERM);
    for _ in 0..20 {
        if let Some(status) = agent
            .child
            .try_wait()
            .map_err(|error| format!("Cannot inspect agent process: {error}"))?
        {
            agent.exit_code = status.code();
            agent.state = "cancelled".into();
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = killpg(pid, Signal::SIGKILL);
    let status = agent
        .child
        .wait()
        .map_err(|error| format!("Cannot reap agent process: {error}"))?;
    agent.exit_code = status.code();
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
    Ok(json!({"id":id,"state":agent.state}))
}

pub fn stop_all(store: &AgentStore) -> Result<Value, String> {
    let mut agents = store
        .lock()
        .map_err(|_| "Agent registry lock is poisoned")?;
    let mut stopped = 0usize;
    for agent in agents.values_mut() {
        if agent.state == "running" {
            terminate(agent)?;
            stopped += 1;
        }
    }
    Ok(json!({"stopped":stopped,"count":agents.len()}))
}

#[cfg(test)]
mod tests {
    use super::{get, list, new_store, spawn, stop, stop_all};
    use serde_json::json;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn workspace() -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("mili-agent-{nonce}"));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn rejects_relative_executables_and_invalid_workspaces() {
        let store = new_store();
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
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn spawns_lists_and_stops_an_agent_without_a_shell() {
        let store = new_store();
        let dir = workspace();
        let request = json!({"name":"test-worker","workspace":dir,"executable":"/usr/bin/sleep","args":["30"]});
        let created = spawn(&store, &request).unwrap();
        let id = created["id"].as_str().unwrap();
        assert_eq!(created["state"], "running");
        assert_eq!(list(&store).unwrap()["count"], 1);
        assert_eq!(get(&store, id).unwrap()["name"], "test-worker");
        assert_eq!(stop(&store, id).unwrap()["state"], "cancelled");
        assert_eq!(stop_all(&store).unwrap()["stopped"], 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn naturally_exited_agents_are_reported_as_succeeded() {
        let store = new_store();
        let dir = workspace();
        let request =
            json!({"name":"short-task","workspace":dir,"executable":"/usr/bin/true","args":[]});
        let created = spawn(&store, &request).unwrap();
        let id = created["id"].as_str().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(get(&store, id).unwrap()["state"], "succeeded");
        fs::remove_dir_all(dir).unwrap();
    }
}
