use std::{
    collections::{BTreeMap, HashSet},
    io::{self, BufRead, Write},
    path::PathBuf,
    process::Command,
};

use crossterm::{
    event::{self, Event, KeyCode, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Terminal,
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
};
use serde::Deserialize;

fn config_root() -> PathBuf {
    std::env::var_os("MILI_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("mili")
}

fn run_output(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("cannot run {program}: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn context() -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    println!("MILI · Project Context");
    println!("Directory: {}", cwd.display());
    let markers = [
        ("package.json", "Node.js / JavaScript / TypeScript"),
        ("pnpm-lock.yaml", "pnpm workspace"),
        ("yarn.lock", "Yarn project"),
        ("bun.lockb", "Bun project"),
        ("Cargo.toml", "Rust"),
        ("pyproject.toml", "Python"),
        ("requirements.txt", "Python"),
        ("go.mod", "Go"),
        ("pom.xml", "Java / Maven"),
        ("build.gradle", "Java / Gradle"),
        ("composer.json", "PHP"),
        ("Gemfile", "Ruby"),
        ("Dockerfile", "Containerized application"),
        ("docker-compose.yml", "Docker Compose"),
        (".git", "Git repository"),
    ];
    let mut found = Vec::new();
    for (file, label) in markers {
        if cwd.join(file).exists() {
            found.push(label);
        }
    }
    if cwd.join("package.json").is_file()
        && let Ok(package) = std::fs::read_to_string(cwd.join("package.json"))
    {
        let package_lower = package.to_lowercase();
        for (dependency, label) in [
            ("next", "Next.js"),
            ("react", "React"),
            ("vue", "Vue"),
            ("vite", "Vite"),
            ("nuxt", "Nuxt"),
            ("@angular/core", "Angular"),
        ] {
            if package_lower.contains(dependency) {
                found.push(label);
            }
        }
        if package.contains("scripts") {
            println!("Package scripts: inspect package.json (scripts section)");
        }
    }
    if found.is_empty() {
        println!("Project type: not detected");
    } else {
        found.sort();
        found.dedup();
        println!("Detected: {}", found.join(", "));
    }
    if let Ok(branch) = run_output("git", &["branch", "--show-current"]) {
        println!("Git branch: {}", branch.trim());
        if let Ok(status) = run_output("git", &["status", "--short"]) {
            let count = status.lines().count();
            println!("Working tree: {count} changed path(s)");
        }
    }
    println!("Suggestions:");
    if cwd.join("package.json").exists() {
        println!("  · npm/pnpm/yarn scripts, lint, test, and build workflows");
    }
    if cwd.join("Cargo.toml").exists() {
        println!("  · cargo fmt, cargo test, cargo clippy, cargo build");
    }
    if cwd.join("Dockerfile").exists() || cwd.join("docker-compose.yml").exists() {
        println!("  · inspect containers, image builds, and exposed ports");
    }
    Ok(())
}

pub fn processes(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None | Some("list") => {
            let output = run_output(
                "ps",
                &["-eo", "pid,ppid,stat,%cpu,%mem,comm,args", "--sort=-%cpu"],
            )?;
            println!("{output}");
            Ok(())
        }
        Some("search") => {
            let query = args.get(1..).unwrap_or_default().join(" ").to_lowercase();
            if query.is_empty() {
                return Err("usage: mx process search <QUERY>".into());
            }
            let output = run_output(
                "ps",
                &["-eo", "pid,ppid,stat,%cpu,%mem,comm,args", "--sort=-%cpu"],
            )?;
            let mut lines = output.lines();
            if let Some(header) = lines.next() {
                println!("{header}");
            }
            let mut count = 0;
            for line in lines.filter(|line| line.to_lowercase().contains(&query)) {
                println!("{line}");
                count += 1;
            }
            println!("{count} matching process(es)");
            Ok(())
        }
        Some("show") => {
            let pid = args.get(1).ok_or("usage: mx process show <PID>")?;
            println!(
                "{}",
                run_output(
                    "ps",
                    &["-p", pid, "-o", "pid,ppid,stat,%cpu,%mem,etime,comm,args"]
                )?
            );
            Ok(())
        }
        Some("kill") => {
            let pid = args.get(1).ok_or("usage: mx process kill <PID>")?;
            let pid_num: u32 = pid.parse().map_err(|_| "PID must be a positive integer")?;
            if pid_num <= 1 || pid_num == std::process::id() {
                return Err("refusing to terminate PID 1 or the current MILI process".into());
            }
            println!("Target process:");
            println!(
                "{}",
                run_output("ps", &["-p", pid, "-o", "pid,ppid,stat,comm,args"])?
            );
            print!("Send SIGTERM to PID {pid_num}? [y/N] ");
            io::stdout().flush().map_err(|e| e.to_string())?;
            let mut answer = String::new();
            io::stdin()
                .read_line(&mut answer)
                .map_err(|e| e.to_string())?;
            if answer.trim().eq_ignore_ascii_case("y") {
                let status = Command::new("kill")
                    .args(["-TERM", pid])
                    .status()
                    .map_err(|e| e.to_string())?;
                if status.success() {
                    println!("SIGTERM sent to PID {pid_num}.");
                } else {
                    return Err(format!("could not signal PID {pid_num}"));
                }
            } else {
                println!("Cancelled.");
            }
            Ok(())
        }
        Some(_) => Err("usage: mx process [list|search QUERY|show PID|kill PID]".into()),
    }
}

pub fn ports(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None | Some("list") => {
            let output = run_output("ss", &["-ltnup"])?;
            println!("MILI · Listening Ports\n{output}");
            Ok(())
        }
        Some("release") => {
            let port = args.get(1).ok_or("usage: mx ports release <PORT>")?;
            let port_num: u16 = port
                .parse()
                .map_err(|_| "port must be between 1 and 65535")?;
            if port_num == 0 {
                return Err("port 0 is not valid".into());
            }
            let output = run_output("ss", &["-ltnup"])?;
            let matches = output
                .lines()
                .filter(|line| {
                    line.split_whitespace()
                        .any(|field| field.ends_with(&format!(":{port_num}")))
                })
                .collect::<Vec<_>>();
            if matches.is_empty() {
                println!("No listening socket found on port {port_num}.");
                return Ok(());
            }
            println!("Matching socket(s):");
            for line in &matches {
                println!("{line}");
            }
            println!(
                "Only processes owned by your user can normally be terminated without elevated privileges."
            );
            print!(
                "Attempt to release port {port_num} by sending SIGTERM to its owning process? [y/N] "
            );
            io::stdout().flush().map_err(|e| e.to_string())?;
            let mut answer = String::new();
            io::stdin()
                .read_line(&mut answer)
                .map_err(|e| e.to_string())?;
            if !answer.trim().eq_ignore_ascii_case("y") {
                println!("Cancelled.");
                return Ok(());
            }
            let mut owners = HashSet::new();
            for line in &matches {
                let port_filter = if line.trim_start().starts_with("tcp") {
                    format!("-iTCP:{port_num}")
                } else if line.trim_start().starts_with("udp") {
                    format!("-iUDP:{port_num}")
                } else {
                    continue;
                };
                let mut query = vec!["-t", port_filter.as_str()];
                if line.trim_start().starts_with("tcp") {
                    query.push("-sTCP:LISTEN");
                }
                if let Ok(pids) = run_output("lsof", &query) {
                    owners.extend(
                        pids.lines()
                            .map(str::trim)
                            .filter(|pid| !pid.is_empty())
                            .map(str::to_owned),
                    );
                }
            }
            let mut signalled = 0;
            for pid in owners {
                if pid.parse::<u32>().is_ok() && pid != "1" && pid != std::process::id().to_string()
                {
                    let status = Command::new("kill")
                        .args(["-TERM", &pid])
                        .status()
                        .map_err(|e| e.to_string())?;
                    if status.success() {
                        signalled += 1;
                    }
                }
            }
            println!("SIGTERM sent to {signalled} process(es). Recheck with: mx ports list");
            Ok(())
        }
        Some(_) => Err("usage: mx ports [list|release PORT]".into()),
    }
}

struct HttpApp {
    methods: [&'static str; 6],
    method: usize,
    url: String,
    headers: String,
    body: String,
    focus: usize,
    response: String,
    status: String,
    scroll: u16,
}

impl HttpApp {
    fn new() -> Self {
        Self {
            methods: ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"],
            method: 0,
            url: String::new(),
            headers: String::new(),
            body: String::new(),
            focus: 1,
            response: String::from(
                "No response yet. Fill in the request and press Ctrl+Enter to send.",
            ),
            status:
                "Tab: next field · F5 / Ctrl+Enter: send · Ctrl+Q / Esc: close · PgUp/PgDn: response"
                    .into(),
            scroll: 0,
        }
    }

    fn send(&mut self) {
        if !(self.url.starts_with("http://") || self.url.starts_with("https://")) {
            self.status = "Enter a valid http:// or https:// URL.".into();
            return;
        }
        let mut command = Command::new("curl");
        command.args([
            "--silent",
            "--show-error",
            "--include",
            "--max-time",
            "45",
            "--request",
            self.methods[self.method],
        ]);
        for header in self
            .headers
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            if !header.contains(':') || header.contains('\r') {
                self.status = "Invalid header. Use one Name: Value per line.".into();
                return;
            }
            command.arg("--header").arg(header);
        }
        if !self.body.is_empty() {
            command.arg("--data-binary").arg(&self.body);
        }
        command
            .arg("--write-out")
            .arg("\n\n[MILI] HTTP %{http_code} · %{time_total}s · %{size_download} bytes\n")
            .arg("--url")
            .arg(&self.url);
        self.status = "Sending request…".into();
        match command.output() {
            Ok(output) => {
                let combined = String::from_utf8_lossy(&output.stdout).into_owned();
                if let Some(marker) = combined.rfind("[MILI] HTTP ") {
                    self.status = combined[marker..].trim().to_owned();
                    self.response = combined[..marker].trim_end().to_owned();
                } else {
                    self.response = combined;
                    self.status = "Response received; status metadata unavailable.".into();
                }
                if !output.status.success() {
                    let error = String::from_utf8_lossy(&output.stderr);
                    if !error.trim().is_empty() {
                        self.response.push('\n');
                        self.response.push_str(&error);
                    }
                    self.status = format!("Request failed ({})", output.status);
                }
                self.scroll = 0;
            }
            Err(error) => self.status = format!("Could not start curl: {error}"),
        }
    }
}

fn http_draw(frame: &mut ratatui::Frame<'_>, app: &HttpApp) {
    let area = frame.area();
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(2),
        ])
        .split(area);
    let title = Paragraph::new(Line::from(vec![
        Span::styled(
            " MILI ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "  HTTP WORKBENCH ",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("  Local request builder", Style::default().fg(Color::Gray)),
    ]))
    .block(Block::default().borders(Borders::BOTTOM));
    frame.render_widget(title, outer[0]);

    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
        .split(outer[1]);
    let form = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(5),
            Constraint::Min(3),
        ])
        .split(columns[0]);

    let method = Paragraph::new(format!("‹  {}  ›   (← / →)", app.methods[app.method])).block(
        Block::default()
            .title(" 1 · Method ")
            .borders(Borders::ALL)
            .border_style(if app.focus == 0 {
                Style::default().fg(Color::Cyan)
            } else {
                Style::default().fg(Color::DarkGray)
            }),
    );
    frame.render_widget(method, form[0]);

    let url = Paragraph::new(app.url.as_str()).block(
        Block::default()
            .title(" 2 · Request URL ")
            .borders(Borders::ALL)
            .border_style(if app.focus == 1 {
                Style::default().fg(Color::Cyan)
            } else {
                Style::default().fg(Color::DarkGray)
            }),
    );
    frame.render_widget(url, form[1]);

    let headers = Paragraph::new(app.headers.as_str())
        .wrap(Wrap { trim: false })
        .block(
            Block::default()
                .title(" 3 · Headers (Name: Value) ")
                .borders(Borders::ALL)
                .border_style(if app.focus == 2 {
                    Style::default().fg(Color::Cyan)
                } else {
                    Style::default().fg(Color::DarkGray)
                }),
        );
    frame.render_widget(headers, form[2]);

    let body = Paragraph::new(app.body.as_str())
        .wrap(Wrap { trim: false })
        .block(
            Block::default()
                .title(" 4 · Request Body ")
                .borders(Borders::ALL)
                .border_style(if app.focus == 3 {
                    Style::default().fg(Color::Cyan)
                } else {
                    Style::default().fg(Color::DarkGray)
                }),
        );
    frame.render_widget(body, form[3]);

    let response = Paragraph::new(app.response.as_str())
        .wrap(Wrap { trim: false })
        .scroll((app.scroll, 0))
        .block(
            Block::default()
                .title(" Response ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Green)),
        );
    frame.render_widget(response, columns[1]);

    frame.render_widget(
        Paragraph::new(app.status.as_str()).style(Style::default().fg(Color::Yellow)),
        outer[2],
    );

    if app.focus == 1 {
        frame.set_cursor_position((
            form[1]
                .x
                .saturating_add(1)
                .saturating_add(app.url.len() as u16),
            form[1].y.saturating_add(1),
        ));
    } else if app.focus == 2 {
        let lines = app.headers.lines().count().saturating_sub(1) as u16;
        let col = app.headers.lines().last().map_or(0, str::len) as u16;
        frame.set_cursor_position((
            form[2].x.saturating_add(1).saturating_add(col),
            form[2].y.saturating_add(1).saturating_add(lines),
        ));
    } else if app.focus == 3 {
        let lines = app.body.lines().count().saturating_sub(1) as u16;
        let col = app.body.lines().last().map_or(0, str::len) as u16;
        frame.set_cursor_position((
            form[3].x.saturating_add(1).saturating_add(col),
            form[3].y.saturating_add(1).saturating_add(lines),
        ));
    }
}

pub fn http() -> Result<(), String> {
    enable_raw_mode().map_err(|e| e.to_string())?;
    let mut stdout = io::stdout();
    if let Err(error) = execute!(stdout, EnterAlternateScreen) {
        let _ = disable_raw_mode();
        return Err(error.to_string());
    }
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).map_err(|e| e.to_string())?;
    let mut app = HttpApp::new();
    let result = (|| -> Result<(), String> {
        loop {
            terminal
                .draw(|frame| http_draw(frame, &app))
                .map_err(|e| e.to_string())?;
            if !event::poll(std::time::Duration::from_millis(100)).map_err(|e| e.to_string())? {
                continue;
            }
            let Event::Key(key) = event::read().map_err(|e| e.to_string())? else {
                continue;
            };
            if key.code == KeyCode::Esc
                || (key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('q'))
            {
                break;
            }
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Enter {
                app.send();
                continue;
            }
            if key.code == KeyCode::Tab {
                app.focus = (app.focus + 1) % 4;
                continue;
            }
            if key.code == KeyCode::BackTab {
                app.focus = (app.focus + 3) % 4;
                continue;
            }
            if key.code == KeyCode::F(5) {
                app.send();
                continue;
            }
            if key.code == KeyCode::PageUp {
                app.scroll = app.scroll.saturating_sub(5);
                continue;
            }
            if key.code == KeyCode::PageDown {
                app.scroll = app.scroll.saturating_add(5);
                continue;
            }
            if app.focus == 0 {
                match key.code {
                    KeyCode::Left => {
                        app.method = (app.method + app.methods.len() - 1) % app.methods.len()
                    }
                    KeyCode::Right => app.method = (app.method + 1) % app.methods.len(),
                    KeyCode::Enter => app.focus = 1,
                    _ => {}
                }
                continue;
            }
            let field = match app.focus {
                1 => &mut app.url,
                2 => &mut app.headers,
                _ => &mut app.body,
            };
            match key.code {
                KeyCode::Backspace => {
                    field.pop();
                }
                KeyCode::Enter if app.focus == 1 => app.focus = 2,
                KeyCode::Enter => field.push('\n'),
                KeyCode::Char(ch)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    field.push(ch)
                }
                _ => {}
            }
        }
        Ok(())
    })();
    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();
    result
}

fn workflow_dir() -> PathBuf {
    config_root().join("workflows")
}

fn workflow_path(name: &str) -> Result<PathBuf, String> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("workflow name may contain only letters, numbers, '-' and '_'".into());
    }
    Ok(workflow_dir().join(format!("{name}.mx")))
}

fn workflow_toml_path(name: &str) -> Result<PathBuf, String> {
    let mut path = workflow_path(name)?;
    path.set_extension("toml");
    Ok(path)
}

#[derive(Debug, Deserialize)]
struct WorkflowDocument {
    version: u32,
    #[serde(default)]
    params: BTreeMap<String, String>,
    #[serde(default)]
    settings: WorkflowSettings,
    steps: Vec<WorkflowStep>,
}

#[derive(Debug, Deserialize)]
struct WorkflowSettings {
    #[serde(default = "default_failure_policy")]
    on_failure: String,
}

impl Default for WorkflowSettings {
    fn default() -> Self {
        Self {
            on_failure: default_failure_policy(),
        }
    }
}

fn default_failure_policy() -> String {
    "stop".into()
}

#[derive(Debug, Deserialize)]
struct WorkflowStep {
    name: String,
    run: String,
    #[serde(default = "default_step_condition")]
    when: String,
}

fn default_step_condition() -> String {
    "always".into()
}

fn parse_parameter_overrides(args: &[String]) -> Result<BTreeMap<String, String>, String> {
    let mut values = BTreeMap::new();
    for arg in args {
        let Some(pair) = arg.strip_prefix("--set=") else {
            continue;
        };
        let (key, value) = pair
            .split_once('=')
            .ok_or("parameter override must use --set=NAME=VALUE")?;
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("invalid parameter name '{key}'"));
        }
        values.insert(key.to_owned(), value.to_owned());
    }
    Ok(values)
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace("'", "'\\''"))
}

fn interpolate_workflow_command(
    command: &str,
    params: &BTreeMap<String, String>,
    last_exit: i32,
) -> Result<String, String> {
    let mut rendered = String::new();
    let mut remaining = command;
    while let Some(start) = remaining.find("{{") {
        rendered.push_str(&remaining[..start]);
        let after_open = &remaining[start + 2..];
        let end = after_open
            .find("}}")
            .ok_or("unclosed workflow placeholder; expected {{NAME}}")?;
        let key = after_open[..end].trim();
        let value = if key == "last_exit" {
            last_exit.to_string()
        } else {
            let value = params
                .get(key)
                .ok_or_else(|| format!("missing workflow parameter '{key}'"))?;
            shell_quote(value)
        };
        rendered.push_str(&value);
        remaining = &after_open[end + 2..];
    }
    rendered.push_str(remaining);
    Ok(rendered)
}

fn run_workflow_document(
    name: &str,
    document: &WorkflowDocument,
    overrides: &BTreeMap<String, String>,
    dry_run: bool,
) -> Result<(), String> {
    if document.version != 1 {
        return Err(format!("unsupported workflow version {}", document.version));
    }
    if document.steps.is_empty() {
        return Err("workflow contains no steps".into());
    }
    if !matches!(document.settings.on_failure.as_str(), "stop" | "continue") {
        return Err("settings.on_failure must be 'stop' or 'continue'".into());
    }
    for key in overrides.keys() {
        if !document.params.contains_key(key) {
            return Err(format!("unknown workflow parameter '{key}'"));
        }
    }
    let mut params = document.params.clone();
    params.extend(overrides.clone());
    for key in params.keys() {
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("invalid workflow parameter name '{key}'"));
        }
    }

    println!("MILI Workflow · {name}");
    println!(
        "{} step(s) · failure policy: {}",
        document.steps.len(),
        document.settings.on_failure
    );
    let mut last_exit = 0;
    for (index, step) in document.steps.iter().enumerate() {
        if !matches!(step.when.as_str(), "always" | "success" | "failure") {
            return Err(format!(
                "step '{}' has invalid condition '{}'",
                step.name, step.when
            ));
        }
        let should_run = dry_run
            || match step.when.as_str() {
                "always" => true,
                "success" => last_exit == 0,
                "failure" => last_exit != 0,
                _ => unreachable!(),
            };
        if !should_run {
            println!(
                "\x1b[90m[SKIP {}/{}]\x1b[0m {}",
                index + 1,
                document.steps.len(),
                step.name
            );
            continue;
        }
        let command = interpolate_workflow_command(&step.run, &params, last_exit)
            .map_err(|error| format!("step '{}': {error}", step.name))?;
        println!(
            "\x1b[36m[{} {}/{}]\x1b[0m {}",
            if dry_run { "DRY" } else { "RUN" },
            index + 1,
            document.steps.len(),
            step.name
        );
        println!("  $ {command}");
        if dry_run {
            continue;
        }
        last_exit = crate::shell::run_command_code(&command);
        if last_exit != 0 {
            eprintln!("  step failed with exit code {last_exit}");
            if document.settings.on_failure == "stop" {
                return Err(format!(
                    "workflow stopped at step {} ({})",
                    index + 1,
                    step.name
                ));
            }
        }
    }
    if dry_run {
        println!(
            "Dry run complete; no commands were executed. Conditions are displayed, not evaluated."
        );
    } else {
        println!("Workflow completed (last exit: {last_exit}).");
    }
    Ok(())
}

pub fn workflow(args: &[String]) -> Result<(), String> {
    let name = args.get(1).map(String::as_str);
    match args.first().map(String::as_str) {
        Some("record") => {
            let name = name.ok_or("usage: mx workflow record <NAME>")?;
            let path = workflow_path(name)?;
            std::fs::create_dir_all(workflow_dir()).map_err(|e| e.to_string())?;
            println!("Recording workflow '{name}'. Enter one command per line.");
            println!("Commands: :save to finish · :cancel to discard");
            let stdin = io::stdin();
            let mut lines = Vec::new();
            for line in stdin.lock().lines() {
                let line = line.map_err(|e| e.to_string())?;
                if line.trim() == ":save" { break; }
                if line.trim() == ":cancel" { println!("Recording cancelled."); return Ok(()); }
                if !line.trim().is_empty() { lines.push(line); }
            }
            if lines.is_empty() { return Err("empty workflow was not saved".into()); }
            std::fs::write(&path, format!("{}\n", lines.join("\n"))).map_err(|e| e.to_string())?;
            println!("Saved {} legacy step(s) to {}", lines.len(), path.display());
            Ok(())
        }
        Some("init") => {
            let name = name.ok_or("usage: mx workflow init <NAME>")?;
            let path = workflow_toml_path(name)?;
            if path.exists() { return Err(format!("workflow already exists: {}", path.display())); }
            std::fs::create_dir_all(workflow_dir()).map_err(|e| e.to_string())?;
            let template = r#"version = 1

[params]
package_manager = "pnpm"

[settings]
on_failure = "stop" # stop | continue

[[steps]]
name = "Install dependencies"
run = "{{package_manager}} install"
when = "always" # always | success | failure

[[steps]]
name = "Run tests"
run = "{{package_manager}} test"
when = "success"

[[steps]]
name = "Report previous exit code"
run = "printf 'Last exit: {{last_exit}}\\n'"
when = "always"
"#;
            std::fs::write(&path, template).map_err(|e| e.to_string())?;
            println!("Created workflow template: {}", path.display());
            println!("Edit it, then run: mx workflow run {name} --dry-run");
            Ok(())
        }
        Some("run") => {
            let name = name.ok_or("usage: mx workflow run <NAME> [--dry-run] [--set=KEY=VALUE]")?;
            let toml_path = workflow_toml_path(name)?;
            let overrides = parse_parameter_overrides(args)?;
            let dry_run = args.iter().any(|arg| arg == "--dry-run");
            if toml_path.is_file() {
                let raw = std::fs::read_to_string(&toml_path).map_err(|e| e.to_string())?;
                let document: WorkflowDocument = toml::from_str(&raw).map_err(|e| format!("invalid workflow TOML: {e}"))?;
                run_workflow_document(name, &document, &overrides, dry_run)
            } else {
                if !overrides.is_empty() { return Err("--set parameters require a TOML workflow; create one with workflow init".into()); }
                let path = workflow_path(name)?;
                let contents = std::fs::read_to_string(&path).map_err(|e| format!("cannot read workflow: {e}"))?;
                println!("Running legacy workflow '{name}'...");
                let commands = contents.lines().filter(|line| !line.trim().is_empty()).collect::<Vec<_>>();
                for (index, line) in commands.iter().enumerate() {
                    println!("\x1b[36m[{}/{}]\x1b[0m {line}", index + 1, commands.len());
                    if dry_run { continue; }
                    let status = crate::shell::run_command(line);
                    if status != std::process::ExitCode::SUCCESS {
                        return Err(format!("workflow stopped at step {} (status {:?})", index + 1, status));
                    }
                }
                if dry_run { println!("Dry run complete; no commands were executed."); }
                else { println!("Workflow completed."); }
                Ok(())
            }
        }
        Some("list") | None => {
            let dir = workflow_dir();
            if !dir.exists() { println!("No workflows recorded yet."); return Ok(()); }
            let mut files = std::fs::read_dir(&dir).map_err(|e| e.to_string())?
                .filter_map(Result::ok).map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "mx" || e == "toml"))
                .collect::<Vec<_>>();
            files.sort();
            for file in files {
                let count = std::fs::read_to_string(&file).map(|s| {
                    if file.extension().is_some_and(|ext| ext == "toml") {
                        toml::from_str::<WorkflowDocument>(&s).map(|doc| doc.steps.len()).unwrap_or(0)
                    } else { s.lines().filter(|line| !line.trim().is_empty()).count() }
                }).unwrap_or(0);
                println!("  {:<24} {count} step(s) [{}]", file.file_stem().unwrap_or_default().to_string_lossy(),
                    if file.extension().is_some_and(|ext| ext == "toml") { "v1" } else { "legacy" });
            }
            Ok(())
        }
        Some("show") => {
            let name = name.ok_or("usage: mx workflow show <NAME>")?;
            let toml_path = workflow_toml_path(name)?;
            let path = if toml_path.is_file() { toml_path } else { workflow_path(name)? };
            println!("{}", std::fs::read_to_string(path).map_err(|e| e.to_string())?);
            Ok(())
        }
        _ => Err("usage: mx workflow [list|init NAME|record NAME|show NAME|run NAME [--dry-run] [--set=KEY=VALUE]]".into()),
    }
}

pub fn run_cli(group: &str, args: &[String]) -> i32 {
    let plugin = match group {
        "context" => Some("context-awareness"),
        "http" => Some("http-client"),
        "process" => Some("process-manager"),
        "ports" => Some("port-manager"),
        "workflow" => Some("workflow-recorder"),
        _ => None,
    };
    if let Some(plugin) = plugin
        && !crate::plugins::is_installed(plugin)
    {
        eprintln!("MILI plugin '{plugin}' is not installed. Run: mx plugin install {plugin}");
        return 2;
    }
    let result = match group {
        "context" => context(),
        "process" => processes(args),
        "ports" => ports(args),
        "http" => http(),
        "workflow" => workflow(args),
        _ => Err("unknown developer tool".into()),
    };
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("mx: {group}: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{interpolate_workflow_command, workflow_path};
    use std::collections::BTreeMap;

    #[test]
    fn workflow_names_cannot_escape_the_workflow_directory() {
        assert!(workflow_path("release-check").is_ok());
        assert!(workflow_path("../outside").is_err());
        assert!(workflow_path("with spaces").is_err());
    }

    #[test]
    fn structured_workflows_default_to_fail_fast() {
        let document: super::WorkflowDocument = toml::from_str(
            r#"version = 1
[[steps]]
name = "Build"
run = "cargo build"
"#,
        )
        .unwrap();
        assert_eq!(document.settings.on_failure, "stop");
    }

    #[test]
    fn workflow_parameters_are_interpolated_without_evaluating_them() {
        let params = BTreeMap::from([("manager".to_owned(), "pnpm".to_owned())]);
        assert_eq!(
            interpolate_workflow_command("{{manager}} install && echo {{last_exit}}", &params, 7)
                .unwrap(),
            "'pnpm' install && echo 7"
        );
        assert!(interpolate_workflow_command("echo {{missing}}", &params, 0).is_err());
        let hostile = BTreeMap::from([("value".to_owned(), "ok; touch /tmp/pwned".to_owned())]);
        assert_eq!(
            interpolate_workflow_command("echo {{value}}", &hostile, 0).unwrap(),
            "echo 'ok; touch /tmp/pwned'"
        );
        let quote = BTreeMap::from([("value".to_owned(), "it's safe".to_owned())]);
        assert_eq!(
            interpolate_workflow_command("echo {{value}}", &quote, 0).unwrap(),
            "echo 'it'\\''s safe'"
        );
        assert!(interpolate_workflow_command("echo {{manager", &params, 0).is_err());
    }
}
