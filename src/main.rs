mod acp;
mod agent_manager;
mod devtools;
mod llm;
mod mcp;
mod mcp_client;
mod memory;
mod orchestrator;
mod plugins;
mod runtime;
mod shell;
mod speech;
mod workspace;

use std::env;
use std::io::IsTerminal;
use std::process::{Command, ExitCode};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn json_escape(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '"' => "\\\"".to_string(),
            '\\' => "\\\\".to_string(),
            '\n' => "\\n".to_string(),
            '\r' => "\\r".to_string(),
            '\t' => "\\t".to_string(),
            c if c.is_control() => format!("\\u{:04x}", c as u32),
            c => c.to_string(),
        })
        .collect()
}

fn emit_json(success: bool, data: &str, error: Option<&str>) {
    let error = error
        .map(|e| format!("\"{}\"", json_escape(e)))
        .unwrap_or_else(|| "null".into());
    println!(
        "{{\"success\":{},\"data\":{},\"error\":{},\"metadata\":{{\"version\":\"{}\",\"runtime\":\"mili-cli\"}}}}",
        success, data, error, VERSION
    );
}

fn command_exists(name: &str) -> bool {
    Command::new("sh")
        .args(["-lc", &format!("command -v {} >/dev/null 2>&1", name)])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn help() {
    println!("MILI {VERSION} - Agent-native developer environment");
    println!();
    println!("USAGE: mx <command> [options]");
    println!();
    println!("CORE:");
    println!("  mx help                       Show this help");
    println!("  mx version                    Print version");
    println!("  mx doctor [--json]            Check the local environment");
    println!("  mx system inspect [--json]    Inspect host and runtime");
    println!("  mx project analyze [--json]   Identify the current project");
    println!();
    println!("AGENTS:");
    println!("  mx daemon start|status|stop   Manage the persistent Agent Runtime");
    println!("  mx agent list [--json]        List registered agents");
    println!("  mx agent status [--json]      Show Agent Runtime status");
    println!("  mx agent spawn --name NAME --workspace DIR --exec ABS_PATH [--arg ARG...]");
    println!("  mx agent stop ID | stop-all   Stop one or all managed agents");
    println!("  mx agent logs ID [stdout|stderr] [--follow]  Read/follow agent output");
    println!("  mx agent sessions             List persisted Agent sessions");
    println!("  mx agent run --goal TEXT [--workspace DIR] [--provider ollama] [--model MODEL]");
    println!("  mx agent runs                  List saved Orchestration sessions");
    println!("  mx agent resume RUN_ID [--max-steps N]  Resume a persisted orchestration");
    println!(
        "  mx mcp tools                   Discover tools from configured external MCP servers"
    );
    println!("  mx audit [--limit N]          Show the durable activity audit log");
    println!("  mx mcp serve                  Run the local MCP stdio server");
    println!("  mx acp serve                  Run the Agent Client Protocol adapter");
    println!("  mx llm models [--provider ollama|openai]");
    println!("  mx llm chat --model MODEL --prompt TEXT [--provider NAME]");
    println!();
    println!("MEMORY & INTELLIGENCE:");
    println!("  mx memory status              Show local memory status");
    println!("  mx memory pause|resume        Pause or resume capture");
    println!("  mx memory stats               Show memory statistics");
    println!("  mx memory add                 Save a manual memory");
    println!("  mx memory semantic QUERY      Search memories using Ollama embeddings");
    println!("  mx recall <query>             Search local history and memories");
    println!("  mx why last                   Analyze the latest failed command");
    println!("  mx insights                   Analyze usage patterns");
    println!("  mx feedback last --correct|--wrong [--note TEXT]");
    println!();
    println!("SHELL PREVIEW:");
    println!("  mx                            Start the interactive MILI shell");
    println!("  mx --login                    Start MILI in explicit login mode");
    println!("  mx shell                      Start the interactive MILI shell");
    println!("  mx ui                         Start the split-pane terminal workspace");
    println!("  mx parse <command>            Print the parsed shell AST");
    println!("  mx plugin marketplace|search <query> Browse plugin catalogs");
    println!("  mx plugin install <name|github:OWNER/REPO[@REF]|PATH>");
    println!("  mx plugin registry [list|add|remove] Manage local plugin sources");
    println!("  mx plugin info|permissions <id> Inspect external plugin metadata");
    println!("  mx plugin grant|revoke <id> <permission> Manage plugin capabilities");
    println!("  mx plugin run <id> [args...]  Run an external plugin in its sandbox");
    println!("  mx plugin sandbox-check      Check sandbox and resource-limit support");
    println!("  mx context                     Inspect project context and suggestions");
    println!("  mx http                        Build and send an interactive HTTP request");
    println!("  mx process [list|search|show|kill] Inspect and manage processes");
    println!("  mx ports [list|release PORT]   Inspect and release listening ports");
    println!("  mx workflow [list|init|record|show|run] Manage parameterized command workflows");
    println!("  mx -c \"COMMAND\"              Execute commands in MILI shell mode");
    println!("  mx run <script>                Run a MILI shell script");
    println!();
    println!("SPEECH:");
    println!("  mx speech status              Check local TinyASR model installation");
    println!("  mx speech install --pack fa   Install the Persian TinyASR model");
    println!("  mx listen [--duration 8]      Record from the microphone and transcribe");
    println!("  mx transcribe <audio-file>    Transcribe an audio file offline");
    println!("  Use --language fa and --json where supported.");
    println!();
    println!("Machine-readable commands use a stable JSON envelope.");
}

fn doctor(json: bool) -> ExitCode {
    let checks = [
        ("POSIX sh", command_exists("sh")),
        ("git", command_exists("git")),
        ("cargo", command_exists("cargo")),
        ("curl", command_exists("curl")),
        ("bubblewrap", command_exists("bwrap")),
        ("prlimit", command_exists("prlimit")),
    ];
    let passed = checks.iter().filter(|(_, ok)| *ok).count();
    if json {
        let items = checks
            .iter()
            .map(|(name, ok)| format!("{{\"name\":\"{}\",\"available\":{}}}", name, ok))
            .collect::<Vec<_>>()
            .join(",");
        emit_json(
            true,
            &format!(
                "{{\"checks\":[{}],\"passed\":{},\"total\":{}}}",
                items,
                passed,
                checks.len()
            ),
            None,
        );
    } else {
        println!("MILI environment check");
        for (name, ok) in checks {
            println!("  {}  {}", if ok { "✓" } else { "✗" }, name);
        }
        println!("\n{passed}/{} checks passed", checks.len());
    }
    if passed == checks.len() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn system_inspect(json: bool) -> ExitCode {
    let os = env::consts::OS;
    let arch = env::consts::ARCH;
    let shell = env::var("SHELL").unwrap_or_default();
    let term = env::var("TERM").unwrap_or_default();
    let cwd = env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    if json {
        emit_json(
            true,
            &format!(
                "{{\"os\":\"{}\",\"arch\":\"{}\",\"shell\":\"{}\",\"term\":\"{}\",\"cwd\":\"{}\"}}",
                json_escape(os),
                json_escape(arch),
                json_escape(&shell),
                json_escape(&term),
                json_escape(&cwd)
            ),
            None,
        );
    } else {
        println!("MILI system profile");
        println!("  OS       {os}");
        println!("  Arch     {arch}");
        println!(
            "  Shell    {}",
            if shell.is_empty() { "unknown" } else { &shell }
        );
        println!(
            "  Terminal {}",
            if term.is_empty() { "unknown" } else { &term }
        );
        println!("  CWD      {cwd}");
    }
    ExitCode::SUCCESS
}

fn project_analyze(json: bool) -> ExitCode {
    let cwd = env::current_dir().unwrap_or_default();
    let markers = [
        ("package.json", "node"),
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("package-lock.json", "npm"),
        ("Cargo.toml", "rust"),
        ("pyproject.toml", "python"),
        ("requirements.txt", "python"),
        ("go.mod", "go"),
        ("pom.xml", "java"),
        ("composer.json", "php"),
    ];
    let detected = markers
        .iter()
        .filter(|(file, _)| cwd.join(file).is_file())
        .map(|(_, kind)| *kind)
        .collect::<Vec<_>>();
    if json {
        let list = detected
            .iter()
            .map(|s| format!("\"{}\"", s))
            .collect::<Vec<_>>()
            .join(",");
        emit_json(
            true,
            &format!(
                "{{\"path\":\"{}\",\"types\":[{}],\"is_project\":{}}}",
                json_escape(&cwd.display().to_string()),
                list,
                !detected.is_empty()
            ),
            None,
        );
    } else if detected.is_empty() {
        println!("No supported project markers found in {}", cwd.display());
    } else {
        println!("Project detected: {}", detected.join(" + "));
        println!("Path: {}", cwd.display());
    }
    ExitCode::SUCCESS
}

fn agent_logs_command(args: &[String], json_output: bool) -> ExitCode {
    let Some(id) = args.first() else {
        eprintln!("Usage: mx agent logs <id> [stdout|stderr] [--follow]");
        return ExitCode::from(2);
    };
    let stream = args
        .get(1)
        .map(String::as_str)
        .filter(|v| *v != "--follow")
        .unwrap_or("stdout");
    let follow = args.iter().any(|arg| arg == "--follow");
    if follow && json_output {
        emit_json(
            false,
            "null",
            Some("--follow is available in human-readable mode only"),
        );
        return ExitCode::from(2);
    }
    let mut offset = 0usize;
    loop {
        match runtime::agent_logs(id, stream) {
            Ok(value) => {
                let content = value.get("content").and_then(|v| v.as_str()).unwrap_or("");
                if follow {
                    if content.len() >= offset && content.is_char_boundary(offset) {
                        print!("{}", &content[offset..]);
                        let _ = std::io::Write::flush(&mut std::io::stdout());
                        offset = content.len();
                    } else {
                        print!("{content}");
                        let _ = std::io::Write::flush(&mut std::io::stdout());
                        offset = content.len();
                    }
                    let state = value
                        .get("state")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown");
                    if !matches!(state, "running" | "orphaned") {
                        return ExitCode::SUCCESS;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                } else {
                    if json_output {
                        emit_json(true, &value.to_string(), None);
                    } else {
                        print!("{content}");
                    }
                    return ExitCode::SUCCESS;
                }
            }
            Err(error) => {
                if json_output {
                    emit_json(false, "null", Some(&error));
                } else {
                    eprintln!("MILI Agent logs: {error}");
                }
                return ExitCode::from(1);
            }
        }
    }
}

fn agent_run_command(args: &[String], json_output: bool) -> ExitCode {
    let goal = option_value(args, "--goal").unwrap_or_default();
    let provider = option_value(args, "--provider").unwrap_or_else(|| "ollama".into());
    let model = option_value(args, "--model")
        .or_else(|| env::var("MILI_AGENT_MODEL").ok())
        .unwrap_or_default();
    let max_steps = option_value(args, "--max-steps")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(6);
    let workspace = option_value(args, "--workspace").unwrap_or_else(|| ".".into());
    match orchestrator::run_in_workspace(
        &provider,
        &model,
        &goal,
        std::path::Path::new(&workspace),
        max_steps,
    ) {
        Ok(value) => {
            if json_output {
                emit_json(true, &value.to_string(), None);
            } else {
                println!("{}", value["content"].as_str().unwrap_or(""));
                println!(
                    "\nAgent status: {} | steps: {} | tool calls: {}",
                    value["status"].as_str().unwrap_or("unknown"),
                    value["steps"],
                    value["tool_calls"].as_array().map(Vec::len).unwrap_or(0)
                );
            }
            if value["status"] == "completed" {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(3)
            }
        }
        Err(error) => {
            if json_output {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Agent Orchestrator: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn agent_resume_command(args: &[String], json_output: bool) -> ExitCode {
    let Some(id) = args.first() else {
        eprintln!("Usage: mx agent resume RUN_ID [--max-steps N]");
        return ExitCode::from(2);
    };
    let max_steps = option_value(args, "--max-steps")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(6);
    match orchestrator::resume(id, max_steps) {
        Ok(value) => {
            if json_output {
                emit_json(true, &value.to_string(), None);
            } else {
                println!(
                    "{}\nRun: {} | status: {} | steps: {}",
                    value["content"].as_str().unwrap_or(""),
                    id,
                    value["status"].as_str().unwrap_or("unknown"),
                    value["steps"]
                );
            }
            if value["status"] == "completed" {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(3)
            }
        }
        Err(error) => {
            if json_output {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Agent Resume: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn mcp_command(args: &[String], json_output: bool) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("serve") => match mcp::serve() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("MILI MCP: {error}");
                ExitCode::from(1)
            }
        },
        Some("tools") => match mcp_client::discover_tools() {
            Ok(tools) => {
                if json_output {
                    emit_json(true, &serde_json::Value::Array(tools).to_string(), None);
                } else if tools.is_empty() {
                    println!(
                        "No external MCP tools configured. Add servers to ~/.config/mili/mcp-servers.toml"
                    );
                } else {
                    for tool in tools {
                        println!(
                            "{} - {}",
                            tool["name"].as_str().unwrap_or("?"),
                            tool["description"].as_str().unwrap_or("")
                        );
                    }
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                if json_output {
                    emit_json(false, "null", Some(&error));
                } else {
                    eprintln!("MILI MCP Client: {error}");
                }
                ExitCode::from(1)
            }
        },
        _ => {
            eprintln!("Usage: mx mcp <serve|tools>");
            ExitCode::from(2)
        }
    }
}

fn agent_command(args: &[String], json: bool) -> ExitCode {
    let result = match args.first().map(String::as_str) {
        Some("list") => runtime::agents(),
        Some("status") => runtime::status(),
        Some("spawn") => {
            let name = option_value(args, "--name").unwrap_or_default();
            let workspace = option_value(args, "--workspace").unwrap_or_default();
            let executable = option_value(args, "--exec").unwrap_or_default();
            let command_args = option_values(args, "--arg");
            runtime::spawn_agent(&name, &workspace, &executable, &command_args)
        }
        Some("stop") => match args.get(1) {
            Some(id) => runtime::stop_agent(id),
            None => Err("Usage: mx agent stop <id>".into()),
        },
        Some("stop-all") => runtime::stop_all_agents(),
        Some("sessions") => runtime::agent_sessions(),
        Some("logs") => return agent_logs_command(&args[1..], json),
        Some("run") => return agent_run_command(&args[1..], json),
        Some("resume") => return agent_resume_command(&args[1..], json),
        Some("runs") => {
            return match orchestrator::list_runs() {
                Ok(value) => {
                    if json {
                        emit_json(true, &value.to_string(), None);
                    } else {
                        for run in value["runs"].as_array().into_iter().flatten() {
                            println!(
                                "{} | {} | steps={} | {}",
                                run["id"].as_str().unwrap_or(""),
                                run["status"].as_str().unwrap_or(""),
                                run["steps"],
                                run["goal"].as_str().unwrap_or("")
                            );
                        }
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("MILI Agent Runs: {error}");
                    ExitCode::from(1)
                }
            };
        }
        _ => {
            if json {
                emit_json(
                    false,
                    "null",
                    Some(
                        "Supported agent commands: list, status, spawn, stop, stop-all, sessions, logs, run, resume",
                    ),
                );
            } else {
                eprintln!(
                    "Usage: mx agent <list|status|spawn|stop|stop-all|sessions|logs|run|runs|resume>"
                );
            }
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(data) => {
            if json {
                emit_json(true, &data.to_string(), None);
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&data).unwrap_or_default()
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Agent: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn audit_command(args: &[String], json_output: bool) -> ExitCode {
    let limit = option_value(args, "--limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(50);
    match runtime::audit_events(limit) {
        Ok(value) => {
            if json_output {
                emit_json(true, &value.to_string(), None);
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value).unwrap_or_default()
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json_output {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Audit: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn llm_command(args: &[String], json_output: bool) -> ExitCode {
    let provider = option_value(args, "--provider").unwrap_or_else(|| "ollama".into());
    let result = match args.first().map(String::as_str) {
        Some("models") => llm::models(&provider),
        Some("chat") => {
            let model = option_value(args, "--model").unwrap_or_default();
            let prompt = option_value(args, "--prompt").unwrap_or_default();
            let system = option_value(args, "--system");
            llm::chat(&provider, &model, &prompt, system.as_deref())
        }
        _ => {
            eprintln!("Usage: mx llm <models|chat> [--provider ollama|openai]");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(value) => {
            if json_output {
                emit_json(true, &value.to_string(), None);
            } else if let Some(content) = value.get("content").and_then(|v| v.as_str()) {
                println!("{content}");
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value).unwrap_or_default()
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json_output {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI LLM: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn daemon_command(args: &[String], json: bool) -> ExitCode {
    let result = match args.first().map(String::as_str) {
        Some("start") => runtime::start(),
        Some("status") => runtime::status()
            .or_else(|_| Ok(serde_json::json!({"state": "stopped", "protocol": "json-rpc-2.0"}))),
        Some("stop") => runtime::stop()
            .or_else(|_| Ok(serde_json::json!({"state": "stopped", "already_stopped": true}))),
        Some("run") => {
            return match runtime::run() {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("MILI Agent Runtime: {error}");
                    ExitCode::from(1)
                }
            };
        }
        _ => {
            eprintln!("Usage: mx daemon <start|status|stop>");
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(data) => {
            if json {
                emit_json(true, &data.to_string(), None);
            } else {
                println!(
                    "MILI Agent Runtime: {}",
                    data.get("state")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown")
                );
                if let Some(socket) = data.get("socket") {
                    println!("Socket: {socket}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Agent Runtime: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn option_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

fn option_values(args: &[String], name: &str) -> Vec<String> {
    args.windows(2)
        .filter(|pair| pair[0] == name)
        .map(|pair| pair[1].clone())
        .collect()
}

fn memory_command(args: &[String], json_output: bool) -> ExitCode {
    let result = match args.first().map(String::as_str) {
        Some("status") | Some("stats") => memory::stats(),
        Some("pause") => memory::set_enabled(false),
        Some("resume") => memory::set_enabled(true),
        Some("record") => {
            let command = option_value(args, "--command").unwrap_or_default();
            let cwd = option_value(args, "--cwd").unwrap_or_default();
            let exit_code = option_value(args, "--exit")
                .and_then(|value| value.parse::<i32>().ok())
                .unwrap_or(0);
            memory::record(&command, &cwd, exit_code)
        }
        Some("add") => {
            let kind = option_value(args, "--kind").unwrap_or_else(|| "note".into());
            let title = option_value(args, "--title").unwrap_or_default();
            let content = option_value(args, "--content").unwrap_or_default();
            memory::remember(&kind, &title, &content)
        }
        Some("semantic") => {
            let query = args
                .get(1..)
                .unwrap_or_default()
                .iter()
                .filter(|v| *v != "--json")
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            memory::semantic_recall(&query)
        }
        _ => {
            eprintln!("Usage: mx memory <status|stats|pause|resume|add|record>");
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(data) => {
            if json_output {
                emit_json(true, &data.to_string(), None);
            } else if args.first().map(String::as_str) == Some("record") {
                if let Some(suggestion) = data.get("suggestion").filter(|value| !value.is_null()) {
                    println!();
                    println!("MILI Adaptive Suggestion");
                    println!(
                        "{}",
                        suggestion
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or("New suggestion")
                    );
                    println!(
                        "{}",
                        suggestion
                            .get("content")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                    );
                    println!(
                        "Rate it with: mx feedback last --correct  |  mx feedback last --wrong"
                    );
                }
            } else {
                println!("MILI Memory");
                println!(
                    "{}",
                    serde_json::to_string_pretty(&data).unwrap_or_default()
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json_output {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Memory: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn recall_command(args: &[String], json_output: bool) -> ExitCode {
    let query = args
        .iter()
        .filter(|arg| arg.as_str() != "--json")
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    if query.trim().is_empty() {
        eprintln!("Usage: mx recall <search terms>");
        return ExitCode::from(2);
    }
    match memory::recall(&query) {
        Ok(data) => {
            if json_output {
                emit_json(true, &data.to_string(), None);
            } else {
                println!("MILI Recall · {}", query);
                println!(
                    "{}",
                    serde_json::to_string_pretty(&data).unwrap_or_default()
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json_output {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Recall: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn why_command(args: &[String], json_output: bool) -> ExitCode {
    if args.first().map(String::as_str) != Some("last") {
        eprintln!("Usage: mx why last");
        return ExitCode::from(2);
    }
    match memory::diagnose_last() {
        Ok(data) => {
            if json_output {
                emit_json(true, &data.to_string(), None);
            } else {
                println!("MILI Error Intelligence");
                println!(
                    "{}",
                    serde_json::to_string_pretty(&data).unwrap_or_default()
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json_output {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Diagnosis: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn insights_command(json_output: bool) -> ExitCode {
    match memory::insights() {
        Ok(data) => {
            if json_output {
                emit_json(true, &data.to_string(), None);
            } else {
                println!("MILI Adaptive Insights");
                println!(
                    "{}",
                    serde_json::to_string_pretty(&data).unwrap_or_default()
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json_output {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Insights: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn feedback_command(args: &[String], json_output: bool) -> ExitCode {
    if args.first().map(String::as_str) != Some("last") {
        eprintln!("Usage: mx feedback last --correct|--wrong [--note TEXT]");
        return ExitCode::from(2);
    }
    let outcome = if args.iter().any(|arg| arg == "--correct") {
        "correct"
    } else if args.iter().any(|arg| arg == "--wrong") {
        "wrong"
    } else {
        eprintln!("Choose --correct or --wrong");
        return ExitCode::from(2);
    };
    let note = option_value(args, "--note").unwrap_or_default();
    match memory::feedback_last(outcome, &note) {
        Ok(data) => {
            if json_output {
                emit_json(true, &data.to_string(), None);
            } else {
                println!("Feedback saved: {outcome}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json_output {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Feedback: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn speech_command(args: &[String], json_output: bool) -> ExitCode {
    let result = match args.first().map(String::as_str) {
        Some("status") => speech::status(),
        Some("install") => {
            let pack = option_value(args, "--pack").unwrap_or_else(|| "fa".into());
            speech::install(&pack)
        }
        _ => {
            eprintln!("Usage: mx speech <status|install --pack fa>");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(data) => {
            if json_output {
                emit_json(true, &data.to_string(), None);
            } else {
                println!("MILI Speech");
                println!(
                    "{}",
                    serde_json::to_string_pretty(&data).unwrap_or_default()
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json_output {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Speech: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn speech_result(result: Result<speech::SpeechResult, String>, json_output: bool) -> ExitCode {
    match result {
        Ok(result) => {
            if json_output {
                emit_json(true, &speech::result_json(&result).to_string(), None);
            } else if result.text.is_empty() {
                println!("(No speech detected)");
            } else {
                println!("{}", result.text);
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            if json_output {
                emit_json(false, "null", Some(&error));
            } else {
                eprintln!("MILI Speech: {error}");
            }
            ExitCode::from(1)
        }
    }
}

fn listen_command(args: &[String], json_output: bool) -> ExitCode {
    let language = option_value(args, "--language").unwrap_or_else(|| "fa".into());
    let duration = option_value(args, "--duration")
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(8);
    speech_result(speech::listen(duration, &language), json_output)
}

fn transcribe_command(args: &[String], json_output: bool) -> ExitCode {
    let Some(path) = args
        .iter()
        .find(|arg| !arg.starts_with("--") && *arg != "transcribe")
    else {
        eprintln!("Usage: mx transcribe <audio-file> [--language fa] [--json]");
        return ExitCode::from(2);
    };
    let language = option_value(args, "--language").unwrap_or_else(|| "fa".into());
    speech_result(
        speech::transcribe_file(std::path::Path::new(path), &language),
        json_output,
    )
}

fn should_start_interactive_shell(args: &[String], stdin_is_terminal: bool) -> bool {
    stdin_is_terminal && (args.is_empty() || (args.len() == 1 && args[0] == "--login"))
}

fn is_login_invocation(argv0: &std::ffi::OsStr) -> bool {
    std::path::Path::new(argv0)
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with('-'))
}

fn main() -> ExitCode {
    let argv0 = env::args_os().next().unwrap_or_default();
    let login_mode = is_login_invocation(&argv0);
    let args = env::args().skip(1).collect::<Vec<_>>();
    let explicit_login = args.first().is_some_and(|arg| arg == "--login");
    let command_args = if explicit_login {
        &args[1..]
    } else {
        &args[..]
    };
    let login_mode = login_mode || explicit_login;
    let stdin_is_terminal = std::io::stdin().is_terminal();
    if should_start_interactive_shell(&args, stdin_is_terminal) {
        return shell::run_interactive(login_mode);
    }
    if explicit_login && command_args.is_empty() && !stdin_is_terminal {
        eprintln!("mx: --login requires an interactive terminal (or a command via -c)");
        return ExitCode::from(2);
    }
    let json = command_args.iter().any(|arg| arg == "--json");
    if command_args.first().map(String::as_str) == Some("-c") {
        let Some(command_line) = command_args.get(1) else {
            eprintln!("Usage: mx -c \"COMMAND\"");
            return ExitCode::from(2);
        };
        return if login_mode {
            shell::run_login_command(command_line)
        } else {
            shell::run_command(command_line)
        };
    }
    if login_mode && command_args.is_empty() && !stdin_is_terminal {
        return shell::run_login_stdin();
    }
    let command = command_args.first().map(String::as_str).unwrap_or("help");
    let args = command_args;
    match command {
        "help" | "--help" | "-h" => {
            help();
            ExitCode::SUCCESS
        }
        "version" | "--version" | "-V" => {
            println!("mx {VERSION}");
            ExitCode::SUCCESS
        }
        "doctor" => doctor(json),
        "shell" => shell::run_interactive(false),
        "ui" | "workspace" => match workspace::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("mx: workspace: {error}");
                ExitCode::from(1)
            }
        },
        "plugin" => ExitCode::from(plugins::run_cli(&args[1..]).clamp(0, 255) as u8),
        "context" => ExitCode::from(devtools::run_cli("context", &args[1..]) as u8),
        "http" => ExitCode::from(devtools::run_cli("http", &args[1..]) as u8),
        "process" | "ps" => ExitCode::from(devtools::run_cli("process", &args[1..]) as u8),
        "ports" => ExitCode::from(devtools::run_cli("ports", &args[1..]) as u8),
        "workflow" => ExitCode::from(devtools::run_cli("workflow", &args[1..]) as u8),
        "run" => {
            let Some(path) = args.get(1) else {
                eprintln!("Usage: mx run <script>");
                return ExitCode::from(2);
            };
            shell::run_script_file(std::path::Path::new(path))
        }
        "parse" => {
            let command_line = args[1..].join(" ");
            if command_line.is_empty() {
                eprintln!("Usage: mx parse <command>");
                ExitCode::from(2)
            } else {
                match shell::inspect_ast(&command_line) {
                    Ok(ast) => {
                        println!("{ast}");
                        ExitCode::SUCCESS
                    }
                    Err(error) => {
                        eprintln!("mx: syntax error: {error}");
                        ExitCode::from(2)
                    }
                }
            }
        }
        "system" if args.get(1).map(String::as_str) == Some("inspect") => system_inspect(json),
        "project" if args.get(1).map(String::as_str) == Some("analyze") => project_analyze(json),
        "agent" => agent_command(&args[1..], json),
        "llm" => llm_command(&args[1..], json),
        "audit" => audit_command(&args[1..], json),
        "acp" if args.get(1).map(String::as_str) == Some("serve") => match acp::serve() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("MILI ACP: {error}");
                ExitCode::from(1)
            }
        },
        "mcp" => mcp_command(&args[1..], json),
        "daemon" => daemon_command(&args[1..], json),
        "memory" => memory_command(&args[1..], json),
        "recall" => recall_command(&args[1..], json),
        "why" => why_command(&args[1..], json),
        "insights" => insights_command(json),
        "feedback" => feedback_command(&args[1..], json),
        "speech" => speech_command(&args[1..], json),
        "listen" => listen_command(&args[1..], json),
        "transcribe" => transcribe_command(&args[1..], json),
        _ => {
            if json {
                emit_json(false, "null", Some("Unknown command. Run mx help."));
            } else {
                eprintln!("Unknown command: {command}\nRun mx help.");
            }
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_login_invocation, json_escape, should_start_interactive_shell};

    #[test]
    fn interactive_tty_without_arguments_starts_mili_shell() {
        assert!(should_start_interactive_shell(&[], true));
    }

    #[test]
    fn leading_dash_argv0_is_detected_as_login_invocation() {
        use std::ffi::OsStr;
        assert!(is_login_invocation(OsStr::new("-mx")));
        assert!(!is_login_invocation(OsStr::new("mx")));
        assert!(!is_login_invocation(OsStr::new("/usr/bin/mx")));
    }

    #[test]
    fn explicit_login_mode_requires_tty() {
        assert!(should_start_interactive_shell(&["--login".into()], true));
        assert!(!should_start_interactive_shell(&["--login".into()], false));
    }

    #[test]
    fn non_interactive_invocation_does_not_enter_readline() {
        assert!(!should_start_interactive_shell(&[], false));
        assert!(!should_start_interactive_shell(&["version".into()], true));
    }

    #[test]
    fn json_escape_handles_quotes_slashes_and_control_characters() {
        assert_eq!(json_escape("a\"b\\c\n\t"), "a\\\"b\\\\c\\n\\t");
    }

    #[test]
    fn json_escape_preserves_unicode() {
        assert_eq!(json_escape("سلام 🚀"), "سلام 🚀");
    }
}
