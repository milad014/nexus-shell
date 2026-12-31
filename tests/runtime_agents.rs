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
        .env_remove("XDG_DATA_HOME")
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

    let daemon_stop = data(&run_mx(&home, &["daemon", "stop", "--json"]));
    assert_eq!(daemon_stop["state"], "stopping");
    fs::remove_dir_all(home).unwrap();
}
