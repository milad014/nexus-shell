use serde_json::Value;
use std::{
    fs,
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

fn temp_root() -> std::path::PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("mili-runtime-agent-{nonce}"));
    fs::create_dir_all(path.join("runtime")).unwrap();
    fs::create_dir_all(path.join("workspace")).unwrap();
    path
}

fn run_mx(home: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mx"))
        .args(args)
        .env("HOME", home)
        .env("XDG_RUNTIME_DIR", home.join("runtime"))
        .env("XDG_DATA_HOME", home.join("data"))
        .output()
        .unwrap()
}

fn data(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["data"].clone()
}

#[test]
fn runtime_manages_agent_process_lifecycle_over_local_rpc() {
    let home = temp_root();
    data(&run_mx(&home, &["daemon", "start", "--json"]));

    let spawned = data(&run_mx(
        &home,
        &[
            "agent",
            "spawn",
            "--name",
            "integration-worker",
            "--workspace",
            home.join("workspace").to_str().unwrap(),
            "--exec",
            "/usr/bin/sleep",
            "--arg",
            "30",
            "--json",
        ],
    ));
    assert_eq!(spawned["state"], "running");
    let id = spawned["id"].as_str().unwrap();

    let listed = data(&run_mx(&home, &["agent", "list", "--json"]));
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["agents"][0]["id"], id);

    let stopped = data(&run_mx(&home, &["agent", "stop", id, "--json"]));
    assert_eq!(stopped["state"], "cancelled");

    let output_worker = data(&run_mx(
        &home,
        &[
            "agent",
            "spawn",
            "--name",
            "io-worker",
            "--workspace",
            home.join("workspace").to_str().unwrap(),
            "--exec",
            "/usr/bin/sh",
            "--arg",
            "-c",
            "--arg",
            "printf 'live-out-start'; printf 'live-err-start' >&2; sleep 0.2; printf 'live-out-done\n'",
            "--json",
        ],
    ));
    let output_id = output_worker["id"].as_str().unwrap();
    let live_stdout = run_mx(&home, &["agent", "logs", output_id, "stdout", "--follow"]);
    assert!(live_stdout.status.success());
    assert!(
        String::from_utf8_lossy(&live_stdout.stdout).contains("live-out-startlive-out-done"),
        "stdout was: {:?}",
        String::from_utf8_lossy(&live_stdout.stdout)
    );
    let stderr = data(&run_mx(
        &home,
        &["agent", "logs", output_id, "stderr", "--json"],
    ));
    assert!(
        stderr["content"]
            .as_str()
            .unwrap()
            .contains("live-err-start")
    );

    let spawned_again = data(&run_mx(
        &home,
        &[
            "agent",
            "spawn",
            "--name",
            "stop-all-worker",
            "--workspace",
            home.join("workspace").to_str().unwrap(),
            "--exec",
            "/usr/bin/sleep",
            "--arg",
            "30",
            "--json",
        ],
    ));
    assert_eq!(spawned_again["state"], "running");

    let stop_all = data(&run_mx(&home, &["agent", "stop-all", "--json"]));
    assert_eq!(stop_all["stopped"], 1);

    let sessions = data(&run_mx(&home, &["agent", "sessions", "--json"]));
    assert!(sessions["count"].as_u64().unwrap() >= 2);
    let audit = data(&run_mx(&home, &["audit", "--limit", "100", "--json"]));
    let actions = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|event| event["action"].as_str())
        .collect::<Vec<_>>();
    assert!(actions.contains(&"agent.spawn"));
    assert!(actions.contains(&"agent.stop"));
    assert!(actions.contains(&"agent.stop_all"));

    let daemon_stop = data(&run_mx(&home, &["daemon", "stop", "--json"]));
    assert_eq!(daemon_stop["state"], "stopping");
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn agent_sessions_survive_an_unexpected_runtime_restart() {
    let home = temp_root();
    let started = data(&run_mx(&home, &["daemon", "start", "--json"]));
    let runtime_pid = started["pid"].as_u64().expect("runtime pid");

    let spawned = data(&run_mx(
        &home,
        &[
            "agent",
            "spawn",
            "--name",
            "restart-worker",
            "--workspace",
            home.join("workspace").to_str().unwrap(),
            "--exec",
            "/usr/bin/sleep",
            "--arg",
            "30",
            "--json",
        ],
    ));
    let agent_id = spawned["id"].as_str().unwrap().to_owned();

    let killed = Command::new("/bin/kill")
        .args(["-9", &runtime_pid.to_string()])
        .status()
        .unwrap();
    assert!(killed.success());

    std::thread::sleep(std::time::Duration::from_millis(150));
    data(&run_mx(&home, &["daemon", "start", "--json"]));

    let restored = data(&run_mx(&home, &["agent", "list", "--json"]));
    let agent = restored["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["id"] == agent_id)
        .expect("persisted agent session restored");
    assert_eq!(agent["state"], "orphaned");

    let stopped = data(&run_mx(&home, &["agent", "stop", &agent_id, "--json"]));
    assert_eq!(stopped["state"], "cancelled");
    data(&run_mx(&home, &["daemon", "stop", "--json"]));
    fs::remove_dir_all(home).unwrap();
}
