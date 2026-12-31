use crate::plugins;
use nix::sys::signal::{self, Signal, kill as send_signal};
use nix::sys::stat::{Mode, umask};
use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
use nix::unistd::{ForkResult, Pid, fork, getpgrp, setpgid, tcgetpgrp, tcsetpgrp};
use rustyline::completion::{Completer, Pair};
use rustyline::error::ReadlineError;
use rustyline::highlight::Highlighter;
use rustyline::hint::{Hinter, HistoryHinter};
use rustyline::history::DefaultHistory;
use rustyline::validate::Validator;
use rustyline::{Context, Editor, Helper};
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::env;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

pub(crate) mod language;

pub fn inspect_ast(input: &str) -> Result<String, String> {
    language::parse(input)
        .map(|ast| format!("{ast:#?}"))
        .map_err(|error| error.to_string())
}

struct MiliHelper {
    hinter: HistoryHinter,
}

impl MiliHelper {
    fn new() -> Self {
        Self {
            hinter: HistoryHinter::new(),
        }
    }
}

impl Completer for MiliHelper {
    type Candidate = Pair;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _ctx: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        if !plugins::is_installed("autocomplete") {
            return Ok((pos, Vec::new()));
        }
        let before_cursor = &line[..pos];
        let start = before_cursor
            .rfind(char::is_whitespace)
            .map(|index| index + before_cursor[index..].chars().next().unwrap().len_utf8())
            .unwrap_or(0);
        let fragment = &before_cursor[start..];
        let command_position = start == 0;
        let mut candidates = Vec::new();
        if command_position && !fragment.contains('/') {
            if let Some(path) = env::var_os("PATH") {
                for directory in env::split_paths(&path) {
                    if let Ok(entries) = std::fs::read_dir(directory) {
                        for entry in entries.filter_map(Result::ok) {
                            let name = entry.file_name().to_string_lossy().to_string();
                            #[cfg(unix)]
                            let executable = {
                                use std::os::unix::fs::PermissionsExt;
                                std::fs::metadata(entry.path()).is_ok_and(|metadata| {
                                    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
                                })
                            };
                            #[cfg(not(unix))]
                            let executable = entry.path().is_file();
                            if executable && name.starts_with(fragment) {
                                candidates.push(Pair {
                                    display: name.clone(),
                                    replacement: name,
                                });
                            }
                        }
                    }
                }
            }
        } else {
            let path = PathBuf::from(fragment);
            let directory = if fragment.contains('/') {
                path.parent()
                    .unwrap_or_else(|| std::path::Path::new("."))
                    .to_path_buf()
            } else {
                PathBuf::from(".")
            };
            let stem = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            if let Ok(entries) = std::fs::read_dir(directory) {
                for entry in entries.filter_map(Result::ok) {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with(&stem) {
                        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
                        let path_prefix = fragment
                            .rsplit_once('/')
                            .map(|(directory, _)| format!("{directory}/"))
                            .unwrap_or_default();
                        let replacement = if is_dir {
                            format!("{path_prefix}{name}/")
                        } else {
                            format!("{path_prefix}{name}")
                        };
                        candidates.push(Pair {
                            display: replacement.clone(),
                            replacement,
                        });
                    }
                }
            }
        }
        candidates.sort_by(|a, b| a.display.cmp(&b.display));
        candidates.dedup_by(|a, b| a.replacement == b.replacement);
        Ok((start, candidates))
    }
}

impl Hinter for MiliHelper {
    type Hint = String;

    fn hint(&self, line: &str, pos: usize, ctx: &Context<'_>) -> Option<Self::Hint> {
        plugins::is_installed("autosuggestions")
            .then(|| self.hinter.hint(line, pos, ctx))
            .flatten()
    }
}

impl Highlighter for MiliHelper {
    fn highlight<'l>(&self, line: &'l str, _pos: usize) -> Cow<'l, str> {
        if !plugins::is_installed("syntax-highlighting") || line.is_empty() {
            return Cow::Borrowed(line);
        }
        let color = if language::parse(line).is_ok() {
            "36"
        } else {
            "31"
        };
        Cow::Owned(format!("\x1b[{color}m{line}\x1b[0m"))
    }

    fn highlight_char(
        &self,
        _line: &str,
        _pos: usize,
        _kind: rustyline::highlight::CmdKind,
    ) -> bool {
        plugins::is_installed("syntax-highlighting")
    }
}

impl Validator for MiliHelper {}
impl Helper for MiliHelper {}

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BREAK_STATUS: i32 = -1;
const CONTINUE_STATUS: i32 = -2;
const RETURN_STATUS: i32 = -3;

thread_local! {
    static LOOP_DEPTH: Cell<usize> = const { Cell::new(0) };
    static LOOP_CONTROL_REMAINING: Cell<usize> = const { Cell::new(0) };
    static POSITIONAL_ARGS: std::cell::RefCell<Vec<Vec<String>>> = const { std::cell::RefCell::new(Vec::new()) };
    static FUNCTION_DEPTH: Cell<usize> = const { Cell::new(0) };
    static FUNCTION_RETURN_CODE: Cell<i32> = const { Cell::new(0) };
}

static FUNCTIONS: OnceLock<Mutex<HashMap<String, language::Script>>> = OnceLock::new();
#[cfg(test)]
static SHELL_EXECUTION_TEST_LOCK: Mutex<()> = Mutex::new(());

fn functions() -> &'static Mutex<HashMap<String, language::Script>> {
    FUNCTIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn execute_function(name: &str, args: &[String]) -> Option<i32> {
    let body = functions()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(name)
        .cloned()?;
    POSITIONAL_ARGS.with(|stack| stack.borrow_mut().push(args.to_vec()));
    FUNCTION_DEPTH.with(|depth| depth.set(depth.get() + 1));
    let status = execute_script(&body);
    FUNCTION_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    POSITIONAL_ARGS.with(|stack| {
        stack.borrow_mut().pop();
    });
    Some(if status == RETURN_STATUS {
        FUNCTION_RETURN_CODE.with(Cell::get)
    } else {
        status
    })
}

fn loop_depth() -> usize {
    LOOP_DEPTH.with(Cell::get)
}

fn in_loop() -> bool {
    loop_depth() > 0
}

fn execute_loop_body(script: &language::Script) -> i32 {
    LOOP_DEPTH.with(|depth| depth.set(depth.get() + 1));
    let status = execute_script(script);
    LOOP_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    status
}

fn prompt() -> String {
    let user = env::var("USER").unwrap_or_else(|_| "user".into());
    let host = Command::new("hostname")
        .arg("-s")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|| "localhost".into());
    let cwd = env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("?"))
        .display()
        .to_string();
    format!("\x1b[36m{user}@{host}\x1b[0m:\x1b[34m{cwd}\x1b[0m ❯ ")
}

fn is_builtin_name(name: &str) -> bool {
    matches!(
        name,
        "cd" | "pwd"
            | "export"
            | "unset"
            | "read"
            | "clear"
            | "history"
            | "source"
            | "."
            | "jobs"
            | "fg"
            | "bg"
            | "wait"
            | "break"
            | "continue"
            | "return"
            | "shift"
            | "set"
            | "type"
            | "kill"
            | "command"
            | "builtin"
            | "umask"
            | "true"
            | "false"
            | ":"
            | "help"
            | "exit"
            | "quit"
    )
}

fn parse_signal(value: &str) -> Option<Signal> {
    let normalized = value.trim_start_matches("SIG").to_ascii_uppercase();
    let number = normalized.parse::<i32>().ok();
    if let Some(number) = number {
        return Signal::try_from(number).ok();
    }
    let number = match normalized.as_str() {
        "HUP" => 1,
        "INT" => 2,
        "QUIT" => 3,
        "ILL" => 4,
        "TRAP" => 5,
        "ABRT" => 6,
        "BUS" => 7,
        "FPE" => 8,
        "KILL" => 9,
        "USR1" => 10,
        "SEGV" => 11,
        "USR2" => 12,
        "PIPE" => 13,
        "ALRM" => 14,
        "TERM" => 15,
        "CHLD" => 17,
        "CONT" => 18,
        "STOP" => 19,
        "TSTP" => 20,
        "TTIN" => 21,
        "TTOU" => 22,
        "URG" => 23,
        "XCPU" => 24,
        "XFSZ" => 25,
        "VTALRM" => 26,
        "PROF" => 27,
        "WINCH" => 28,
        "SYS" => 31,
        _ => return None,
    };
    Signal::try_from(number).ok()
}

fn builtin(args: &[String]) -> Option<i32> {
    let command = args.first()?.as_str();
    match command {
        "exit" | "quit" => Some(0),
        "set" => match args.get(1..).unwrap_or_default() {
            [option, value] if option == "-o" && value == "pipefail" => {
                PIPEFAIL.store(true, Ordering::Relaxed);
                Some(0)
            }
            [option, value] if option == "+o" && value == "pipefail" => {
                PIPEFAIL.store(false, Ordering::Relaxed);
                Some(0)
            }
            [option] if option == "-o" => {
                println!(
                    "pipefail {}",
                    if PIPEFAIL.load(Ordering::Relaxed) {
                        "on"
                    } else {
                        "off"
                    }
                );
                Some(0)
            }
            [option] if option == "+o" => {
                println!("set +o pipefail");
                Some(0)
            }
            _ => {
                eprintln!("mx: set: supported options: -o pipefail, +o pipefail");
                Some(2)
            }
        },
        "break" | "continue" => {
            let is_break = args[0] == "break";
            if args.len() > 2 || !in_loop() {
                eprintln!(
                    "mx: {}: only valid inside a loop (optional positive level)",
                    args[0]
                );
                Some(2)
            } else {
                let levels = args
                    .get(1)
                    .map_or(Ok(1usize), |value| value.parse::<usize>());
                match levels {
                    Ok(levels) if levels > 0 && levels <= loop_depth() => {
                        LOOP_CONTROL_REMAINING.with(|remaining| remaining.set(levels));
                        Some(if is_break {
                            BREAK_STATUS
                        } else {
                            CONTINUE_STATUS
                        })
                    }
                    _ => {
                        eprintln!(
                            "mx: {}: level must be between 1 and {}",
                            args[0],
                            loop_depth()
                        );
                        Some(2)
                    }
                }
            }
        }
        "return" => {
            if FUNCTION_DEPTH.with(|depth| depth.get()) == 0 || args.len() > 2 {
                eprintln!("mx: return: only valid inside a function (optional status 0-255)");
                Some(2)
            } else {
                let code = args.get(1).map_or(Ok(0), |value| value.parse::<i32>());
                match code {
                    Ok(code) if (0..=255).contains(&code) => {
                        FUNCTION_RETURN_CODE.with(|result| result.set(code));
                        Some(RETURN_STATUS)
                    }
                    _ => {
                        eprintln!("mx: return: status must be an integer from 0 to 255");
                        Some(2)
                    }
                }
            }
        }
        "shift" => {
            if args.len() > 2 {
                eprintln!("mx: shift: expected at most one count");
                Some(2)
            } else {
                let count = args
                    .get(1)
                    .map_or(Ok(1usize), |value| value.parse::<usize>());
                match count {
                    Ok(count) => POSITIONAL_ARGS.with(|stack| {
                        let mut stack = stack.borrow_mut();
                        let Some(values) = stack.last_mut() else {
                            eprintln!("mx: shift: only valid inside a function");
                            return Some(2);
                        };
                        if count > values.len() {
                            eprintln!("mx: shift: count exceeds positional parameter count");
                            Some(1)
                        } else {
                            values.drain(..count);
                            Some(0)
                        }
                    }),
                    Err(_) => {
                        eprintln!("mx: shift: count must be a non-negative integer");
                        Some(2)
                    }
                }
            }
        }
        "kill" => {
            if args.len() == 2 && args[1] == "-l" {
                println!(
                    "HUP INT QUIT ILL TRAP ABRT BUS FPE KILL USR1 SEGV USR2 PIPE ALRM TERM CHLD CONT STOP TSTP TTIN TTOU URG XCPU XFSZ VTALRM PROF WINCH SYS"
                );
                return Some(0);
            }
            let mut signal = Signal::SIGTERM;
            let mut index = 1;
            if let Some(option) = args.get(index)
                && let Some(name) = option.strip_prefix('-')
            {
                signal = match parse_signal(name) {
                    Some(signal) => signal,
                    None => {
                        eprintln!("mx: kill: invalid signal: {name}");
                        return Some(2);
                    }
                };
                index += 1;
            }
            if index == args.len() {
                eprintln!("mx: kill: expected a PID or job specification");
                return Some(2);
            }
            let mut result = 0;
            for target in &args[index..] {
                let pid = if let Some(job_id) = target
                    .strip_prefix('%')
                    .and_then(|value| value.parse::<u32>().ok())
                {
                    jobs()
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .iter()
                        .find(|job| job.id == job_id)
                        .map(|job| Pid::from_raw(-job.pgid.as_raw()))
                } else {
                    target
                        .parse::<i32>()
                        .ok()
                        .filter(|pid| *pid > 0)
                        .map(Pid::from_raw)
                };
                let Some(pid) = pid else {
                    eprintln!("mx: kill: {target}: invalid or unknown process/job");
                    result = 1;
                    continue;
                };
                if let Err(error) = send_signal(pid, signal) {
                    eprintln!("mx: kill: {target}: {error}");
                    result = 1;
                }
            }
            Some(result)
        }
        "type" => {
            let mut all = false;
            let mut kind_only = false;
            let mut names = Vec::new();
            for argument in &args[1..] {
                match argument.as_str() {
                    "-a" => all = true,
                    "-t" => kind_only = true,
                    _ if argument.starts_with('-') => {
                        eprintln!("mx: type: unsupported option: {argument}");
                        return Some(2);
                    }
                    _ => names.push(argument.as_str()),
                }
            }
            if names.is_empty() {
                eprintln!("mx: type: expected at least one name");
                return Some(2);
            }
            let mut result = 0;
            for name in names {
                let is_function = functions()
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .contains_key(name);
                let mut found = false;
                if is_function {
                    if kind_only {
                        println!("function");
                    } else {
                        println!("{name} is a shell function");
                    }
                    found = true;
                }
                if (all || !found) && is_builtin_name(name) {
                    if kind_only {
                        println!("builtin");
                    } else {
                        println!("{name} is a shell builtin");
                    }
                    found = true;
                }
                if (all || !found)
                    && let Some(path) = env::var_os("PATH")
                {
                    for directory in env::split_paths(&path) {
                        let candidate = directory.join(name);
                        #[cfg(unix)]
                        let executable = {
                            use std::os::unix::fs::PermissionsExt;
                            std::fs::metadata(&candidate).is_ok_and(|metadata| {
                                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
                            })
                        };
                        #[cfg(not(unix))]
                        let executable = candidate.is_file();
                        if executable {
                            if kind_only {
                                println!("file");
                            } else {
                                println!("{} is {}", name, candidate.display());
                            }
                            found = true;
                            if !all {
                                break;
                            }
                        }
                    }
                }
                if !found {
                    eprintln!("mx: type: {name}: not found");
                    result = 1;
                }
            }
            Some(result)
        }
        "true" | ":" => Some(0),
        "false" => Some(1),
        "help" => {
            println!("MILI Shell {VERSION} — experimental preview");
            println!(
                "Builtins: cd, pwd, export, unset, read, clear, history, source, jobs, fg, bg, wait, set, type, kill, command, builtin, umask, true, false, :, break, continue, return, shift, help, exit"
            );
            println!("Operators: |, &&, ||, ;, &, <, >, >>, 2>");
            println!("Options: set -o pipefail (or set +o pipefail)");
            println!("Expansion: $NAME, ${{NAME}}, $?, $$, and leading ~.");
            Some(0)
        }
        "umask" => {
            let mut symbolic = false;
            let mut portable = false;
            let mut mode = None;
            for argument in &args[1..] {
                match argument.as_str() {
                    "-S" => symbolic = true,
                    "-p" => portable = true,
                    _ if argument.starts_with('-') || mode.is_some() => {
                        eprintln!("mx: umask: invalid option or too many arguments: {argument}");
                        return Some(2);
                    }
                    _ => mode = Some(argument.as_str()),
                }
            }
            if let Some(value) = mode {
                if value.is_empty()
                    || value.len() > 4
                    || !value.bytes().all(|byte| (b'0'..=b'7').contains(&byte))
                {
                    eprintln!("mx: umask: invalid octal mode");
                    return Some(2);
                }
                let Ok(bits) = u32::from_str_radix(value, 8) else {
                    eprintln!("mx: umask: invalid octal mode");
                    return Some(2);
                };
                if bits > 0o777 {
                    eprintln!("mx: umask: mode must be between 000 and 777");
                    return Some(2);
                }
                umask(Mode::from_bits_truncate(bits));
                return Some(0);
            }
            let current = umask(Mode::empty());
            let _ = umask(current);
            let mask = current.bits() & 0o777;
            if symbolic {
                let allowed = (!mask) & 0o777;
                let permission = |shift: u32| {
                    let bits = (allowed >> shift) & 0o7;
                    format!(
                        "{}{}{}",
                        if bits & 4 != 0 { "r" } else { "" },
                        if bits & 2 != 0 { "w" } else { "" },
                        if bits & 1 != 0 { "x" } else { "" }
                    )
                };
                println!(
                    "u={},g={},o={}",
                    permission(6),
                    permission(3),
                    permission(0)
                );
            } else if portable {
                println!("umask {mask:04o}");
            } else {
                println!("{mask:04o}");
            }
            Some(0)
        }
        "pwd" => {
            match env::current_dir() {
                Ok(path) => println!("{}", path.display()),
                Err(error) => eprintln!("mx: pwd: {error}"),
            }
            Some(0)
        }
        "cd" => {
            let target = args.get(1).map(String::as_str).unwrap_or("~");
            let old = env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
            let path = if target == "-" {
                env::var_os("OLDPWD")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| old.clone())
            } else if target == "~" {
                env::var_os("HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("/"))
            } else if let Some(rest) = target.strip_prefix("~/") {
                env::var_os("HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("/"))
                    .join(rest)
            } else {
                PathBuf::from(target)
            };
            match env::set_current_dir(&path) {
                Ok(()) => {
                    let current = env::current_dir().unwrap_or(path);
                    // SAFETY: MILI mutates its own shell environment from its
                    // single-threaded command executor.
                    unsafe {
                        env::set_var("OLDPWD", old);
                        env::set_var("PWD", &current);
                    }
                    if target == "-" {
                        println!("{}", current.display());
                    }
                    Some(0)
                }
                Err(error) => {
                    eprintln!("mx: cd: {}: {error}", path.display());
                    Some(1)
                }
            }
        }
        "export" => {
            if args.len() == 1 {
                for (key, value) in env::vars() {
                    println!("{key}={value}");
                }
                return Some(0);
            }
            for assignment in &args[1..] {
                if let Some((key, value)) = assignment.split_once('=') {
                    if key.is_empty()
                        || !key.chars().enumerate().all(|(i, c)| {
                            c == '_' || c.is_ascii_alphanumeric() && (i > 0 || !c.is_ascii_digit())
                        })
                    {
                        eprintln!("mx: export: invalid variable name: {key}");
                        return Some(2);
                    }
                    // SAFETY: the shell is single-threaded and updates its own process environment.
                    unsafe {
                        env::set_var(key, value);
                    }
                } else if env::var_os(assignment).is_none() {
                    eprintln!("mx: export: {assignment}: not set");
                    return Some(1);
                }
            }
            Some(0)
        }
        "read" => {
            let mut raw = false;
            let mut names = args[1..]
                .iter()
                .filter_map(|arg| {
                    if arg == "-r" {
                        raw = true;
                        None
                    } else {
                        Some(arg.as_str())
                    }
                })
                .collect::<Vec<_>>();
            if names.is_empty() {
                names.push("REPLY");
            }
            let mut line = String::new();
            match io::stdin().read_line(&mut line) {
                Ok(0) => Some(1),
                Ok(_) => {
                    while line.ends_with(['\n', '\r']) {
                        line.pop();
                    }
                    if !raw {
                        let mut unescaped = String::with_capacity(line.len());
                        let mut chars = line.chars();
                        while let Some(ch) = chars.next() {
                            if ch == '\\' {
                                if let Some(next) = chars.next() {
                                    unescaped.push(next);
                                }
                            } else {
                                unescaped.push(ch);
                            }
                        }
                        line = unescaped;
                    }
                    let trimmed = line.trim();
                    let mut fields = trimmed.split_whitespace().peekable();
                    for (index, name) in names.iter().enumerate() {
                        let value = if index + 1 == names.len() {
                            fields.by_ref().collect::<Vec<_>>().join(" ")
                        } else {
                            fields.next().unwrap_or_default().to_owned()
                        };
                        // SAFETY: the shell executor mutates its own environment on one thread.
                        unsafe {
                            env::set_var(name, value);
                        }
                    }
                    Some(0)
                }
                Err(error) => {
                    eprintln!("mx: read: {error}");
                    Some(1)
                }
            }
        }
        "unset" => {
            if args.len() == 1 {
                eprintln!("Usage: unset NAME [NAME ...]");
                return Some(2);
            }
            // SAFETY: the shell is single-threaded and updates its own process environment.
            for key in &args[1..] {
                unsafe {
                    env::remove_var(key);
                }
            }
            Some(0)
        }
        "source" | "." => {
            let Some(path) = args.get(1) else {
                eprintln!("Usage: source FILE");
                return Some(2);
            };
            match std::fs::read_to_string(path) {
                Ok(contents) => match language::parse(&contents) {
                    Ok(script) => Some(execute_script(&script)),
                    Err(error) => {
                        eprintln!("mx: source: {path}: {error}");
                        Some(2)
                    }
                },
                Err(error) => {
                    eprintln!("mx: source: {path}: {error}");
                    Some(1)
                }
            }
        }
        "history" => {
            let path = history_path();
            match std::fs::read_to_string(path) {
                Ok(content) => print!("{content}"),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => eprintln!("mx: history: {error}"),
            }
            Some(0)
        }
        "clear" => {
            print!("\x1b[2J\x1b[H");
            let _ = io::stdout().flush();
            Some(0)
        }
        "jobs" => {
            let mut long = false;
            let mut pids_only = false;
            let mut running_only = false;
            let mut stopped_only = false;
            for option in &args[1..] {
                match option.as_str() {
                    "-l" => long = true,
                    "-p" => pids_only = true,
                    "-r" => running_only = true,
                    "-s" => stopped_only = true,
                    _ => {
                        eprintln!("mx: jobs: unsupported option: {option}");
                        return Some(2);
                    }
                }
            }
            if running_only && stopped_only {
                eprintln!("mx: jobs: -r and -s are mutually exclusive");
                return Some(2);
            }
            let mut jobs = jobs().lock().unwrap_or_else(|e| e.into_inner());
            for job in jobs.iter_mut() {
                refresh_job(job);
                let state = if job.stopped {
                    "stopped"
                } else if job.pids.is_empty() {
                    "done"
                } else {
                    "running"
                };
                if running_only && state != "running" || stopped_only && state != "stopped" {
                    continue;
                }
                if pids_only {
                    println!("{}", job.pgid.as_raw());
                } else if long {
                    let children = job
                        .pids
                        .iter()
                        .map(|pid| pid.as_raw().to_string())
                        .collect::<Vec<_>>()
                        .join(" ");
                    println!(
                        "[{}] {} pgid={} pids=[{}]",
                        job.id, state, job.pgid, children
                    );
                } else {
                    println!("[{}] {state}", job.id);
                }
            }
            Some(0)
        }
        "wait" => Some(wait_jobs(&args[1..])),
        "fg" => Some(foreground_job(parse_job_id(args.get(1)))),
        "bg" => Some(background_job(parse_job_id(args.get(1)))),
        _ => None,
    }
}

static LAST_STATUS: OnceLock<Mutex<i32>> = OnceLock::new();
static JOBS: OnceLock<Mutex<Vec<Job>>> = OnceLock::new();
static NEXT_JOB_ID: AtomicU32 = AtomicU32::new(1);
static PIPEFAIL: AtomicBool = AtomicBool::new(false);

struct Job {
    id: u32,
    pgid: Pid,
    pids: Vec<Pid>,
    stopped: bool,
    status: i32,
}

fn last_status() -> i32 {
    *LAST_STATUS
        .get_or_init(|| Mutex::new(0))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn set_last_status(status: i32) {
    *LAST_STATUS
        .get_or_init(|| Mutex::new(0))
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = status;
}

fn next_job_id() -> u32 {
    NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed)
}

fn jobs() -> &'static Mutex<Vec<Job>> {
    JOBS.get_or_init(|| Mutex::new(Vec::new()))
}

fn parse_job_id(value: Option<&String>) -> Option<u32> {
    value.and_then(|value| value.trim_start_matches('%').parse::<u32>().ok())
}

fn reset_child_signal_dispositions() -> io::Result<()> {
    let default = signal::SigAction::new(
        signal::SigHandler::SigDfl,
        signal::SaFlags::empty(),
        signal::SigSet::empty(),
    );
    for signal in [
        Signal::SIGINT,
        Signal::SIGQUIT,
        Signal::SIGTSTP,
        Signal::SIGTTIN,
        Signal::SIGTTOU,
    ] {
        // SAFETY: installing the default disposition is async-signal-safe.
        unsafe { signal::sigaction(signal, &default) }.map_err(io::Error::from)?;
    }
    Ok(())
}

fn with_tty_foreground<T>(pgid: Pid, action: impl FnOnce() -> T) -> T {
    let stdin = io::stdin();
    let original = tcgetpgrp(&stdin).ok();
    let ignore = signal::SigAction::new(
        signal::SigHandler::SigIgn,
        signal::SaFlags::empty(),
        signal::SigSet::empty(),
    );
    let old_action = unsafe { signal::sigaction(Signal::SIGTTOU, &ignore).ok() };
    if original.is_some()
        && let Err(error) = tcsetpgrp(&stdin, pgid)
    {
        eprintln!("mx: tcsetpgrp({pgid}) failed: {error}");
    }
    let result = action();
    if let Some(original) = original
        && let Err(error) = tcsetpgrp(&stdin, original)
    {
        eprintln!("mx: tcsetpgrp({original}) restore failed: {error}");
    }
    if let Some(old_action) = old_action {
        let _ = unsafe { signal::sigaction(Signal::SIGTTOU, &old_action) };
    }
    result
}

fn wait_foreground(pgid: Pid, pids: &mut Vec<Pid>) -> (i32, bool) {
    let last_pid = pids.last().copied();
    let ordered_pids = pids.clone();
    let mut statuses = HashMap::new();
    let mut status = 0;
    loop {
        if pids.is_empty() {
            if PIPEFAIL.load(Ordering::Relaxed) {
                status = ordered_pids
                    .iter()
                    .rev()
                    .filter_map(|pid| statuses.get(pid))
                    .copied()
                    .find(|code| *code != 0)
                    .unwrap_or(status);
            }
            return (status, false);
        }
        match waitpid(Pid::from_raw(-pgid.as_raw()), Some(WaitPidFlag::WUNTRACED)) {
            Ok(WaitStatus::Exited(pid, code)) => {
                statuses.insert(pid, code);
                if Some(pid) == last_pid {
                    status = code;
                }
                pids.retain(|item| *item != pid);
            }
            Ok(WaitStatus::Signaled(pid, signal, _)) => {
                let code = 128 + signal as i32;
                statuses.insert(pid, code);
                if Some(pid) == last_pid {
                    status = code;
                }
                pids.retain(|item| *item != pid);
            }
            Ok(WaitStatus::Stopped(_, signal)) => return (128 + signal as i32, true),
            Ok(WaitStatus::Continued(_)) => {}
            Ok(_) => {}
            Err(nix::errno::Errno::EINTR) => continue,
            Err(nix::errno::Errno::ECHILD) => {
                if PIPEFAIL.load(Ordering::Relaxed) {
                    status = ordered_pids
                        .iter()
                        .rev()
                        .filter_map(|pid| statuses.get(pid))
                        .copied()
                        .find(|code| *code != 0)
                        .unwrap_or(status);
                }
                return (status, false);
            }
            Err(error) => {
                eprintln!("mx: wait: {error}");
                return (1, false);
            }
        }
    }
}

fn refresh_job(job: &mut Job) {
    let last_pid = job.pids.last().copied();
    let mut completed = Vec::new();
    for pid in &job.pids {
        match waitpid(
            *pid,
            Some(WaitPidFlag::WNOHANG | WaitPidFlag::WUNTRACED | WaitPidFlag::WCONTINUED),
        ) {
            Ok(WaitStatus::Exited(pid, code)) => {
                if Some(pid) == last_pid {
                    job.status = code;
                }
                completed.push(pid)
            }
            Ok(WaitStatus::Signaled(pid, signal, _)) => {
                if Some(pid) == last_pid {
                    job.status = 128 + signal as i32;
                }
                completed.push(pid)
            }
            Ok(WaitStatus::Stopped(_, _)) => job.stopped = true,
            Ok(WaitStatus::Continued(_)) => job.stopped = false,
            Ok(_) => {}
            Err(nix::errno::Errno::EINTR) => {}
            Err(nix::errno::Errno::ECHILD) => completed.push(*pid),
            Err(error) => eprintln!("mx: jobs: {error}"),
        }
    }
    job.pids.retain(|pid| !completed.contains(pid));
}

fn wait_all_jobs() -> i32 {
    let mut running = jobs().lock().unwrap_or_else(|e| e.into_inner());
    let mut stopped_jobs = Vec::new();
    for mut job in running.drain(..) {
        let (status, stopped) = wait_foreground(job.pgid, &mut job.pids);
        if stopped {
            job.stopped = true;
            eprintln!("[{}] stopped ({status})", job.id);
            stopped_jobs.push(job);
        }
    }
    running.extend(stopped_jobs);
    // Waiting for all known children succeeds even when a child exits nonzero.
    0
}

fn wait_jobs(operands: &[String]) -> i32 {
    if operands.is_empty() {
        return wait_all_jobs();
    }
    let mut status = 0;
    for operand in operands {
        let mut running = jobs().lock().unwrap_or_else(|e| e.into_inner());
        let Some(index) = running.iter().position(|job| {
            if operand.starts_with('%') {
                parse_job_id(Some(operand)) == Some(job.id)
            } else {
                operand
                    .parse::<i32>()
                    .ok()
                    .is_some_and(|pid| job.pids.iter().any(|item| item.as_raw() == pid))
            }
        }) else {
            eprintln!("mx: wait: {operand}: no such child");
            status = 127;
            continue;
        };
        let mut job = running.remove(index);
        if job.pids.is_empty() {
            status = job.status;
        } else if operand.starts_with('%') {
            let (result, stopped) = wait_foreground(job.pgid, &mut job.pids);
            job.status = result;
            job.status = result;
            status = result;
            if stopped {
                job.stopped = true;
                running.push(job);
            }
        } else {
            let pid = Pid::from_raw(operand.parse().unwrap());
            let (result, stopped) = loop {
                match waitpid(pid, Some(WaitPidFlag::WUNTRACED)) {
                    Ok(WaitStatus::Exited(_, code)) => break (code, false),
                    Ok(WaitStatus::Signaled(_, signal, _)) => break (128 + signal as i32, false),
                    Ok(WaitStatus::Stopped(_, signal)) => break (128 + signal as i32, true),
                    Ok(_) | Err(nix::errno::Errno::EINTR) => continue,
                    Err(_) => break (127, false),
                }
            };
            job.status = result;
            status = result;
            if stopped {
                job.stopped = true;
            } else {
                job.pids.retain(|item| *item != pid);
            }
            if !job.pids.is_empty() {
                running.push(job);
            }
        }
    }
    status
}

fn foreground_job(job_id: Option<u32>) -> i32 {
    let mut running = jobs().lock().unwrap_or_else(|e| e.into_inner());
    let Some(index) = running
        .iter()
        .rposition(|job| job_id.is_none_or(|id| id == job.id))
    else {
        eprintln!("mx: fg: no such job");
        return 1;
    };
    let mut job = running.remove(index);
    let _ = signal::killpg(job.pgid, Signal::SIGCONT);
    job.stopped = false;
    let (status, stopped) =
        with_tty_foreground(job.pgid, || wait_foreground(job.pgid, &mut job.pids));
    if stopped {
        job.stopped = true;
        running.push(job);
    }
    status
}

fn background_job(job_id: Option<u32>) -> i32 {
    let mut running = jobs().lock().unwrap_or_else(|e| e.into_inner());
    let Some(job) = running
        .iter_mut()
        .rev()
        .find(|job| job_id.is_none_or(|id| id == job.id))
    else {
        eprintln!("mx: bg: no such job");
        return 1;
    };
    match signal::killpg(job.pgid, Signal::SIGCONT) {
        Ok(()) => {
            job.stopped = false;
            println!("[{}] continued", job.id);
            0
        }
        Err(error) => {
            eprintln!("mx: bg: {error}");
            1
        }
    }
}

fn command_substitution(command_line: &str) -> String {
    let Ok(executable) = env::current_exe() else {
        return String::new();
    };
    Command::new(executable)
        .arg("-c")
        .arg(command_line)
        .env("MILI_SUBSHELL", "1")
        .output()
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .trim_end_matches('\n')
                .to_owned()
        })
        .unwrap_or_default()
}

fn matching_command_substitution(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut quote = None;
    let mut escaped = false;
    let mut index = start + 2;
    while index < chars.len() {
        let current = chars[index];
        if escaped {
            escaped = false;
            index += 1;
            continue;
        }
        if current == '\\' && quote != Some('\'') {
            escaped = true;
            index += 1;
            continue;
        }
        if let Some(active_quote) = quote {
            if current == active_quote {
                quote = None;
            }
            index += 1;
            continue;
        }
        match current {
            '\'' | '"' => quote = Some(current),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

struct ArithmeticParser<'a> {
    chars: Vec<char>,
    cursor: usize,
    _source: std::marker::PhantomData<&'a str>,
}

impl ArithmeticParser<'_> {
    fn new(source: &str) -> ArithmeticParser<'_> {
        ArithmeticParser {
            chars: source.chars().collect(),
            cursor: 0,
            _source: std::marker::PhantomData,
        }
    }

    fn whitespace(&mut self) {
        while self
            .chars
            .get(self.cursor)
            .is_some_and(|ch| ch.is_whitespace())
        {
            self.cursor += 1;
        }
    }

    fn consume(&mut self, expected: char) -> bool {
        self.whitespace();
        if self.chars.get(self.cursor) == Some(&expected) {
            self.cursor += 1;
            true
        } else {
            false
        }
    }

    fn expression(&mut self) -> Option<i64> {
        self.additive()
    }

    fn additive(&mut self) -> Option<i64> {
        let mut value = self.multiplicative()?;
        loop {
            if self.consume('+') {
                value = value.checked_add(self.multiplicative()?)?;
            } else if self.consume('-') {
                value = value.checked_sub(self.multiplicative()?)?;
            } else {
                return Some(value);
            }
        }
    }

    fn multiplicative(&mut self) -> Option<i64> {
        let mut value = self.unary()?;
        loop {
            if self.consume('*') {
                value = value.checked_mul(self.unary()?)?;
            } else if self.consume('/') {
                value = value.checked_div(self.unary()?)?;
            } else if self.consume('%') {
                value = value.checked_rem(self.unary()?)?;
            } else {
                return Some(value);
            }
        }
    }

    fn unary(&mut self) -> Option<i64> {
        if self.consume('+') {
            self.unary()
        } else if self.consume('-') {
            self.unary()?.checked_neg()
        } else {
            self.primary()
        }
    }

    fn primary(&mut self) -> Option<i64> {
        self.whitespace();
        if self.consume('(') {
            let value = self.expression()?;
            if !self.consume(')') {
                return None;
            }
            return Some(value);
        }
        let start = self.cursor;
        while self
            .chars
            .get(self.cursor)
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
        {
            self.cursor += 1;
        }
        if start == self.cursor {
            return None;
        }
        let name: String = self.chars[start..self.cursor].iter().collect();
        if name.chars().all(|ch| ch.is_ascii_digit()) {
            return name.parse().ok();
        }
        if !name.chars().enumerate().all(|(index, ch)| {
            ch == '_' || ch.is_ascii_alphanumeric() && (index > 0 || !ch.is_ascii_digit())
        }) {
            return None;
        }
        env::var(&name).ok()?.parse().ok()
    }
}

fn matching_arithmetic_expansion(chars: &[char], start: usize) -> Option<(usize, i64)> {
    let mut depth = 0usize;
    let mut index = start + 3;
    while index + 1 < chars.len() {
        match chars[index] {
            '(' => depth += 1,
            ')' if depth == 0 && chars[index + 1] == ')' => {
                let expression: String = chars[start + 3..index].iter().collect();
                let mut parser = ArithmeticParser::new(&expression);
                let value = parser.expression()?;
                parser.whitespace();
                if parser.cursor != parser.chars.len() {
                    return None;
                }
                return Some((index + 2, value));
            }
            ')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        index += 1;
    }
    None
}

fn remove_parameter_pattern(value: &str, pattern: &str, operator: &str) -> String {
    let Ok(pattern) = glob::Pattern::new(pattern) else {
        return value.to_owned();
    };
    let mut boundaries = value
        .char_indices()
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    boundaries.push(value.len());
    let candidate = match operator {
        "#" => boundaries
            .into_iter()
            .find(|end| pattern.matches(&value[..*end])),
        "##" => boundaries
            .into_iter()
            .rev()
            .find(|end| pattern.matches(&value[..*end])),
        "%" => boundaries
            .into_iter()
            .rev()
            .find(|start| pattern.matches(&value[*start..])),
        "%%" => boundaries
            .into_iter()
            .find(|start| pattern.matches(&value[*start..])),
        _ => None,
    };
    match (operator, candidate) {
        ("#" | "##", Some(end)) => value[end..].to_owned(),
        ("%" | "%%", Some(start)) => value[..start].to_owned(),
        _ => value.to_owned(),
    }
}

fn expand_parameter_expression(expression: &str) -> String {
    if let Some(name) = expression.strip_prefix('#')
        && !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return env::var(name)
            .map(|value| value.chars().count().to_string())
            .unwrap_or_else(|_| "0".into());
    }

    let operators = [
        ":-", ":=", ":+", ":?", "##", "%%", "#", "%", "-", "=", "+", "?",
    ];
    let Some((name, operator, word)) = operators.iter().find_map(|operator| {
        expression.find(operator).map(|position| {
            (
                &expression[..position],
                *operator,
                &expression[position + operator.len()..],
            )
        })
    }) else {
        return env::var(expression).unwrap_or_default();
    };
    if name.is_empty()
        || !name.chars().enumerate().all(|(index, ch)| {
            ch == '_' || ch.is_ascii_alphanumeric() && (index > 0 || !ch.is_ascii_digit())
        })
    {
        return String::new();
    }

    let current = env::var(name).ok();
    if matches!(operator, "#" | "##" | "%" | "%%") {
        return current
            .map(|value| remove_parameter_pattern(&value, &expand_text(word), operator))
            .unwrap_or_default();
    }
    let is_unset = current.is_none();
    let is_empty = current.as_deref().is_none_or(str::is_empty);
    let use_word = match operator {
        "-" => is_unset,
        ":-" => is_unset || is_empty,
        "=" => is_unset,
        ":=" => is_unset || is_empty,
        "+" => !is_unset,
        ":+" => !is_unset && !is_empty,
        "?" => is_unset,
        ":?" => is_unset || is_empty,
        _ => false,
    };
    if use_word {
        let expanded = expand_text(word);
        if matches!(operator, "=" | ":=") {
            // SAFETY: the shell executor mutates its environment on one thread.
            unsafe {
                env::set_var(name, &expanded);
            }
        } else if matches!(operator, "?" | ":?") {
            eprintln!(
                "mx: {name}: {}",
                if word.is_empty() {
                    "parameter is unset or null".to_owned()
                } else {
                    expanded.clone()
                }
            );
            return String::new();
        }
        expanded
    } else if matches!(operator, "+" | ":+") {
        String::new()
    } else {
        current.unwrap_or_default()
    }
}

fn expand_text(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut result = String::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '$' {
            if chars[index] == '`'
                && let Some(end) = chars[index + 1..].iter().position(|ch| *ch == '`')
            {
                let command_line: String = chars[index + 1..index + 1 + end].iter().collect();
                result.push_str(&command_substitution(&command_line));
                index += end + 2;
                continue;
            }
            result.push(chars[index]);
            index += 1;
            continue;
        }
        if chars.get(index + 1) == Some(&'(')
            && chars.get(index + 2) == Some(&'(')
            && let Some((end, value)) = matching_arithmetic_expansion(&chars, index)
        {
            result.push_str(&value.to_string());
            index = end;
            continue;
        }
        if chars.get(index + 1) == Some(&'(')
            && let Some(end) = matching_command_substitution(&chars, index)
        {
            let command_line: String = chars[index + 2..end].iter().collect();
            result.push_str(&command_substitution(&command_line));
            index = end + 1;
            continue;
        }
        if chars.get(index + 1) == Some(&'#') {
            let count = POSITIONAL_ARGS.with(|stack| stack.borrow().last().map_or(0, Vec::len));
            result.push_str(&count.to_string());
            index += 2;
            continue;
        }
        if matches!(chars.get(index + 1), Some('@' | '*')) {
            let values =
                POSITIONAL_ARGS.with(|stack| stack.borrow().last().cloned().unwrap_or_default());
            result.push_str(&values.join(" "));
            index += 2;
            continue;
        }
        if chars.get(index + 1).is_some_and(|ch| ch.is_ascii_digit()) {
            let position = chars[index + 1].to_digit(10).unwrap_or(0) as usize;
            let value = POSITIONAL_ARGS.with(|stack| {
                stack
                    .borrow()
                    .last()
                    .and_then(|values| values.get(position.saturating_sub(1)))
                    .cloned()
                    .unwrap_or_default()
            });
            result.push_str(&value);
            index += 2;
            continue;
        }
        if chars.get(index + 1) == Some(&'{')
            && let Some(end) = chars[index + 2..].iter().position(|ch| *ch == '}')
        {
            let expression: String = chars[index + 2..index + 2 + end].iter().collect();
            result.push_str(&expand_parameter_expression(&expression));
            index += end + 3;
            continue;
        }
        if chars.get(index + 1) == Some(&'?') {
            result.push_str(&last_status().to_string());
            index += 2;
            continue;
        }
        if chars.get(index + 1) == Some(&'$') {
            result.push_str(&std::process::id().to_string());
            index += 2;
            continue;
        }
        if chars
            .get(index + 1)
            .is_some_and(|ch| ch.is_ascii_alphabetic() || *ch == '_')
        {
            let mut end = index + 1;
            while chars
                .get(end)
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
            {
                end += 1;
            }
            let name: String = chars[index + 1..end].iter().collect();
            result.push_str(&env::var(&name).unwrap_or_default());
            index = end;
            continue;
        }
        result.push('$');
        index += 1;
    }
    result
}

fn split_fields(value: &str) -> Vec<String> {
    let ifs = env::var("IFS").unwrap_or_else(|_| " \t\n".to_owned());
    split_fields_with_ifs(value, &ifs)
}

fn split_fields_with_ifs(value: &str, ifs: &str) -> Vec<String> {
    if ifs.is_empty() {
        return vec![value.to_owned()];
    }
    let whitespace = ifs
        .chars()
        .filter(|ch| matches!(ch, ' ' | '\t' | '\n'))
        .collect::<Vec<_>>();
    let non_whitespace = ifs
        .chars()
        .filter(|ch| !matches!(ch, ' ' | '\t' | '\n'))
        .collect::<Vec<_>>();
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut trailing_non_whitespace = false;
    for ch in value.chars() {
        if non_whitespace.contains(&ch) {
            fields.push(std::mem::take(&mut current));
            started = false;
            trailing_non_whitespace = true;
        } else if whitespace.contains(&ch) {
            if started || !current.is_empty() {
                fields.push(std::mem::take(&mut current));
            }
            started = false;
            trailing_non_whitespace = false;
        } else {
            current.push(ch);
            started = true;
            trailing_non_whitespace = false;
        }
    }
    if started || !current.is_empty() {
        fields.push(current);
    } else if trailing_non_whitespace {
        fields.push(String::new());
    }
    fields
}

fn expand_word_fields(word: &language::Word) -> Vec<String> {
    if word.parts.len() == 1
        && word.parts[0].quote == language::QuoteMode::Double
        && word.parts[0].text == "$@"
    {
        return POSITIONAL_ARGS.with(|stack| stack.borrow().last().cloned().unwrap_or_default());
    }
    let mut fields = vec![String::new()];
    let mut preserve_empty = false;

    for (part_index, part) in word.parts.iter().enumerate() {
        let mut value = if matches!(
            part.quote,
            language::QuoteMode::Single | language::QuoteMode::Escaped
        ) {
            part.text.clone()
        } else {
            expand_text(&part.text)
        };

        if part_index == 0 && part.quote == language::QuoteMode::Unquoted {
            if let Some(rest) = value.strip_prefix("~/") {
                value = env::var("HOME")
                    .map(|home| format!("{home}/{rest}"))
                    .unwrap_or(value);
            } else if value == "~" {
                value = env::var("HOME").unwrap_or(value);
            }
        }

        if part.quote == language::QuoteMode::Unquoted {
            let chunks = split_fields(&value);
            if chunks.is_empty() {
                continue;
            }
            if let Some(first) = chunks.first() {
                fields
                    .last_mut()
                    .expect("one field always exists")
                    .push_str(first);
            }
            for chunk in chunks.iter().skip(1) {
                fields.push(chunk.clone());
            }
        } else {
            if matches!(
                part.quote,
                language::QuoteMode::Single | language::QuoteMode::Double
            ) {
                preserve_empty = true;
            }
            fields
                .last_mut()
                .expect("one field always exists")
                .push_str(&value);
        }
    }

    if fields.len() == 1 && fields[0].is_empty() && !preserve_empty {
        Vec::new()
    } else {
        fields
    }
}

fn expand_word(word: &language::Word) -> String {
    expand_word_fields(word).join(" ")
}

fn expand_command_words(words: &[language::Word]) -> Vec<String> {
    let mut expanded = Vec::new();
    for word in words {
        for field in expand_word_fields(word) {
            let has_unquoted_pattern = word.parts.iter().any(|part| {
                part.quote == language::QuoteMode::Unquoted
                    && (part.text.contains('*')
                        || part.text.contains('?')
                        || part.text.contains('['))
            });
            if has_unquoted_pattern
                && (field.contains('*') || field.contains('?') || field.contains('['))
            {
                let matches = glob::glob(&field)
                    .ok()
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect::<Vec<_>>();
                if matches.is_empty() {
                    expanded.push(field);
                } else {
                    expanded.extend(matches);
                }
            } else {
                expanded.push(field);
            }
        }
    }
    expanded
}

fn open_output(path: &str, append: bool) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(path)
}

fn split_assignment(value: &str) -> Option<(&str, &str)> {
    let (name, content) = value.split_once('=')?;
    if name.is_empty()
        || !name.chars().enumerate().all(|(index, ch)| {
            ch == '_' || ch.is_ascii_alphanumeric() && (index > 0 || !ch.is_ascii_digit())
        })
    {
        return None;
    }
    Some((name, content))
}

fn redirection_target(redirect: &language::Redirection) -> io::Result<String> {
    if matches!(
        redirect.kind,
        language::RedirectionKind::HereDoc | language::RedirectionKind::StderrToStdout
    ) {
        return Ok(String::new());
    }
    let fields = expand_command_words(std::slice::from_ref(&redirect.target));
    if fields.len() != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "ambiguous redirect",
        ));
    }
    Ok(fields.into_iter().next().unwrap())
}

/// Restores the shell's standard descriptors even when a builtin returns early.
struct BuiltinRedirections {
    saved: [OwnedFd; 3],
}

impl BuiltinRedirections {
    fn new() -> io::Result<Self> {
        io::stdout().flush()?;
        io::stderr().flush()?;
        Ok(Self {
            saved: [
                nix::unistd::dup(io::stdin().as_fd()).map_err(io::Error::from)?,
                nix::unistd::dup(io::stdout().as_fd()).map_err(io::Error::from)?,
                nix::unistd::dup(io::stderr().as_fd()).map_err(io::Error::from)?,
            ],
        })
    }

    fn apply(redirects: &[language::Redirection]) -> io::Result<()> {
        for redirect in redirects {
            let target = redirection_target(redirect)?;
            let fd = match redirect.kind {
                language::RedirectionKind::Stdin => Some((File::open(target)?.into(), 0)),
                language::RedirectionKind::Stdout | language::RedirectionKind::StdoutAppend => {
                    Some((
                        open_output(
                            &target,
                            redirect.kind == language::RedirectionKind::StdoutAppend,
                        )?
                        .into(),
                        1,
                    ))
                }
                language::RedirectionKind::Stderr => Some((open_output(&target, false)?.into(), 2)),
                language::RedirectionKind::HereDoc => {
                    let name = std::ffi::CString::new("mx-heredoc").unwrap();
                    let fd = nix::sys::memfd::memfd_create(
                        name.as_c_str(),
                        nix::sys::memfd::MFdFlags::MFD_CLOEXEC,
                    )
                    .map_err(io::Error::from)?;
                    let mut file = File::from(fd);
                    let body = redirect.here_doc_body.as_deref().unwrap_or("");
                    let body = if redirect.here_doc_expand {
                        expand_text(body)
                    } else {
                        body.to_owned()
                    };
                    file.write_all(body.as_bytes())?;
                    std::io::Seek::rewind(&mut file)?;
                    Some((file.into(), 0))
                }
                language::RedirectionKind::StderrToStdout => {
                    let stdout = nix::unistd::dup(io::stdout().as_fd()).map_err(io::Error::from)?;
                    Some((stdout, 2))
                }
            };
            if let Some((fd, target)) = fd {
                match target {
                    0 => nix::unistd::dup2_stdin(&fd),
                    1 => nix::unistd::dup2_stdout(&fd),
                    2 => nix::unistd::dup2_stderr(&fd),
                    _ => unreachable!(),
                }
                .map_err(io::Error::from)?;
            }
        }
        Ok(())
    }
}

impl Drop for BuiltinRedirections {
    fn drop(&mut self) {
        let _ = io::stdout().flush();
        let _ = io::stderr().flush();
        let _ = nix::unistd::dup2_stdin(&self.saved[0]);
        let _ = nix::unistd::dup2_stdout(&self.saved[1]);
        let _ = nix::unistd::dup2_stderr(&self.saved[2]);
    }
}

fn spawn_compound_pipeline_stage(
    node: &language::CommandNode,
    previous_stdout: Option<OwnedFd>,
    has_next: bool,
    process_group: Pid,
) -> io::Result<(Pid, Option<OwnedFd>, Pid)> {
    let (next_reader, next_writer) = if has_next {
        let (reader, writer) = nix::unistd::pipe().map_err(io::Error::from)?;
        (Some(reader), Some(writer))
    } else {
        (None, None)
    };
    io::stdout().flush()?;
    io::stderr().flush()?;
    // SAFETY: the shell executor is single-threaded and no shell mutex is held
    // across fork. This process does not create worker threads in the shell path.
    // The child restores interactive signal defaults, joins the pipeline group,
    // duplicates its inherited pipe ends, drops every original OwnedFd, and
    // evaluates only the already-parsed AST. The parent retains only the next
    // reader; this ownership discipline is required for EOF and child reaping.
    match unsafe { fork() }.map_err(io::Error::from)? {
        ForkResult::Child => {
            if reset_child_signal_dispositions().is_err() {
                std::process::exit(1);
            }
            let target_group = if process_group.as_raw() == 0 {
                Pid::from_raw(0)
            } else {
                process_group
            };
            let _ = setpgid(Pid::from_raw(0), target_group);
            if let Some(stdin) = &previous_stdout
                && unsafe { nix::libc::dup2(stdin.as_raw_fd(), 0) } < 0
            {
                std::process::exit(1);
            }
            if let Some(stdout) = &next_writer
                && unsafe { nix::libc::dup2(stdout.as_raw_fd(), 1) } < 0
            {
                std::process::exit(1);
            }
            drop(previous_stdout);
            drop(next_reader);
            drop(next_writer);
            let item = language::ListItem {
                command: node.clone(),
                background: false,
                source: String::new(),
            };
            let status = execute_script(&language::Script { items: vec![item] });
            std::process::exit(if is_control_status(status) {
                1
            } else {
                status.clamp(0, 255)
            });
        }
        ForkResult::Parent { child } => {
            drop(next_writer);
            let group = if process_group.as_raw() == 0 {
                Pid::from_raw(child.as_raw())
            } else {
                process_group
            };
            let _ = setpgid(child, group);
            drop(previous_stdout);
            Ok((child, next_reader, group))
        }
    }
}

fn execute_pipeline_raw(pipeline: &language::Pipeline, background: bool) -> i32 {
    let mut preexpanded_single_command = None;
    if let [language::PipelineStage::Simple(single_command)] = pipeline.stages.as_slice() {
        let mut words = expand_command_words(&single_command.words);
        let assignments = words
            .iter()
            .take_while(|word| split_assignment(word).is_some())
            .filter_map(|word| {
                split_assignment(word).map(|(key, value)| (key.to_owned(), value.to_owned()))
            })
            .collect::<Vec<_>>();
        let mut force_external = false;
        if words
            .get(assignments.len())
            .is_some_and(|word| word == "command")
        {
            if words.len() == assignments.len() + 1 {
                return 0;
            }
            let option = words.get(assignments.len() + 1).map(String::as_str);
            if matches!(option, Some("-v" | "-V")) {
                let mut result = 0;
                for name in &words[assignments.len() + 2..] {
                    let type_args = vec!["type".to_owned(), name.clone()];
                    if builtin(&type_args).unwrap_or(1) != 0 {
                        result = 1;
                    }
                }
                return result;
            }
            if option.is_some_and(|value| value.starts_with('-') && value != "--") {
                eprintln!(
                    "mx: command: unsupported option: {}",
                    option.unwrap_or_default()
                );
                return 2;
            }
            let remove = if option == Some("--") { 2 } else { 1 };
            words.drain(assignments.len()..assignments.len() + remove);
            force_external = true;
        }
        let command_words = &words[assignments.len()..];
        if command_words.is_empty() {
            if !single_command.redirects.is_empty() {
                let _guard = match BuiltinRedirections::new() {
                    Ok(guard) => guard,
                    Err(error) => {
                        eprintln!("mx: redirection: {error}");
                        return 1;
                    }
                };
                if let Err(error) = BuiltinRedirections::apply(&single_command.redirects) {
                    eprintln!("mx: redirection: {error}");
                    return 1;
                }
            }
            for (key, value) in assignments {
                // SAFETY: the command executor is single-threaded.
                unsafe {
                    env::set_var(key, value);
                }
            }
            return 0;
        }
        if command_words[0] == "builtin" {
            if command_words.len() < 2 {
                eprintln!("mx: builtin: expected a builtin name");
                return 2;
            }
            if !is_builtin_name(&command_words[1])
                || matches!(command_words[1].as_str(), "command" | "builtin")
            {
                eprintln!("mx: builtin: {}: not a builtin", command_words[1]);
                return 1;
            }
            if !single_command.redirects.is_empty() {
                let _guard = match BuiltinRedirections::new() {
                    Ok(guard) => guard,
                    Err(error) => {
                        eprintln!("mx: redirection: {error}");
                        return 1;
                    }
                };
                if let Err(error) = BuiltinRedirections::apply(&single_command.redirects) {
                    eprintln!("mx: redirection: {error}");
                    return 1;
                }
            }
            return builtin(&command_words[1..]).unwrap_or(1);
        }
        let is_function = !force_external
            && functions()
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .contains_key(&command_words[0]);
        if !force_external && (is_function || is_builtin_name(&command_words[0])) {
            if single_command.redirects.is_empty() {
                if is_function {
                    return execute_function(&command_words[0], &command_words[1..]).unwrap_or(1);
                }
                for (key, value) in assignments {
                    // SAFETY: shell execution is single-threaded.
                    unsafe {
                        env::set_var(key, value);
                    }
                }
                return builtin(command_words).unwrap_or(1);
            }
            let _guard = match BuiltinRedirections::new() {
                Ok(guard) => guard,
                Err(error) => {
                    eprintln!("mx: redirection: {error}");
                    return 1;
                }
            };
            if let Err(error) = BuiltinRedirections::apply(&single_command.redirects) {
                eprintln!("mx: redirection: {error}");
                return 1;
            }
            if is_function {
                return execute_function(&command_words[0], &command_words[1..]).unwrap_or(1);
            }
            for (key, value) in assignments {
                // SAFETY: shell execution is single-threaded.
                unsafe {
                    env::set_var(key, value);
                }
            }
            return builtin(command_words).unwrap_or(1);
        }
        preexpanded_single_command = Some(words);
    }

    let mut child_pids: Vec<Pid> = Vec::new();
    let mut previous_stdout: Option<OwnedFd> = None;
    let embedded_background = env::var_os("MILI_BACKGROUND_SUBSHELL").is_some();
    let mut process_group = if embedded_background {
        getpgrp()
    } else {
        Pid::from_raw(0)
    };
    let command_count = pipeline.stages.len();

    for (index, stage) in pipeline.stages.iter().enumerate() {
        if let language::PipelineStage::Compound(node) = stage {
            match spawn_compound_pipeline_stage(
                node,
                previous_stdout.take(),
                index + 1 < command_count,
                process_group,
            ) {
                Ok((pid, next, group)) => {
                    process_group = group;
                    child_pids.push(pid);
                    previous_stdout = next;
                    continue;
                }
                Err(error) => {
                    eprintln!("mx: pipeline: unable to launch compound stage: {error}");
                    if process_group.as_raw() != 0 {
                        let _ = wait_foreground(process_group, &mut child_pids);
                    }
                    return 1;
                }
            }
        }
        let language::PipelineStage::Simple(parsed) = stage else {
            unreachable!();
        };
        let function_name = parsed
            .words
            .iter()
            .map(language::Word::literal)
            .find(|word| split_assignment(word).is_none());
        let is_function_stage = command_count > 1
            && function_name.as_ref().is_some_and(|name| {
                functions()
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .contains_key(name)
            });
        if is_function_stage {
            let function_pipeline = language::Pipeline {
                stages: vec![language::PipelineStage::Simple(parsed.clone())],
                negated: false,
            };
            let function_node = language::CommandNode::AndOr(language::AndOr {
                first: function_pipeline,
                rest: Vec::new(),
            });
            match spawn_compound_pipeline_stage(
                &function_node,
                previous_stdout.take(),
                index + 1 < command_count,
                process_group,
            ) {
                Ok((pid, next, group)) => {
                    process_group = group;
                    child_pids.push(pid);
                    previous_stdout = next;
                    continue;
                }
                Err(error) => {
                    eprintln!("mx: pipeline: unable to launch function stage: {error}");
                    if process_group.as_raw() != 0 {
                        let _ = wait_foreground(process_group, &mut child_pids);
                    }
                    return 1;
                }
            }
        }
        let pipeline_builtin = command_count > 1
            && (parsed.words.is_empty() && !parsed.redirects.is_empty()
                || parsed
                    .words
                    .iter()
                    .map(|word| word.literal())
                    .find(|word| split_assignment(word).is_none())
                    .is_some_and(|word| is_builtin_name(&word))
                || !parsed.words.is_empty()
                    && parsed
                        .words
                        .iter()
                        .all(|word| split_assignment(&word.literal()).is_some()));
        let mut command;
        if pipeline_builtin {
            let executable = env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("mx"));
            command = Command::new(executable);
            command.arg("-c").arg(&parsed.source);
        } else {
            let words = if command_count == 1 {
                preexpanded_single_command
                    .take()
                    .unwrap_or_else(|| expand_command_words(&parsed.words))
            } else {
                expand_command_words(&parsed.words)
            };
            if words.is_empty() {
                eprintln!("mx: empty command in pipeline");
                if process_group.as_raw() != 0 {
                    let _ = wait_foreground(process_group, &mut child_pids);
                }
                return 2;
            }

            let assignment_count = words
                .iter()
                .take_while(|word| split_assignment(word).is_some())
                .count();
            let mut command_words = words[assignment_count..].iter();
            let Some(program) = command_words.next() else {
                continue;
            };
            command = Command::new(program);
            command.args(command_words);
            for assignment in words.iter().take(assignment_count) {
                if let Some((key, value)) = split_assignment(assignment) {
                    command.env(key, value);
                }
            }
        }
        if let Some(stdout) = previous_stdout.take() {
            command.stdin(Stdio::from(stdout));
        } else if index > 0 {
            command.stdin(Stdio::null());
        }
        let mut next_stdout = None;
        let mut stdout_snapshot = if index + 1 < command_count {
            let (reader, writer) = nix::unistd::pipe().expect("pipeline pipe");
            let snapshot = writer.try_clone().expect("pipeline writer clone");
            command.stdout(Stdio::from(writer));
            next_stdout = Some(reader);
            Some(snapshot)
        } else {
            None
        };
        let mut here_doc_body: Option<String> = None;
        let mut stderr_to_stdout = false;
        for redirect in &parsed.redirects {
            if redirect.kind == language::RedirectionKind::StderrToStdout {
                if let Some(snapshot) = &stdout_snapshot {
                    command.stderr(Stdio::from(snapshot.try_clone().expect("stdout clone")));
                    stderr_to_stdout = false;
                } else {
                    stderr_to_stdout = true;
                }
                continue;
            }
            if redirect.kind == language::RedirectionKind::Stderr {
                stderr_to_stdout = false;
            }
            let target = match redirection_target(redirect) {
                Ok(target) => target,
                Err(error) => {
                    eprintln!("mx: {error}");
                    return 1;
                }
            };
            let opened = match redirect.kind {
                language::RedirectionKind::Stdin => File::open(&target).map(Stdio::from),
                language::RedirectionKind::HereDoc => {
                    here_doc_body = redirect.here_doc_body.as_deref().map(|body| {
                        if redirect.here_doc_expand {
                            expand_text(body)
                        } else {
                            body.to_owned()
                        }
                    });
                    Ok(Stdio::piped())
                }
                language::RedirectionKind::Stdout | language::RedirectionKind::StdoutAppend => {
                    open_output(
                        &target,
                        redirect.kind == language::RedirectionKind::StdoutAppend,
                    )
                    .and_then(|file| {
                        if stderr_to_stdout {
                            let snapshot = nix::unistd::dup(std::io::stdout().as_fd())
                                .map_err(io::Error::from)?;
                            command.stderr(Stdio::from(snapshot));
                            stderr_to_stdout = false;
                        }
                        stdout_snapshot = Some(file.try_clone()?.into());
                        Ok(Stdio::from(file))
                    })
                }
                language::RedirectionKind::Stderr => open_output(&target, false).map(Stdio::from),
                language::RedirectionKind::StderrToStdout => unreachable!(),
            };
            match opened {
                Ok(stream) => match redirect.kind {
                    language::RedirectionKind::Stdin | language::RedirectionKind::HereDoc => {
                        command.stdin(stream);
                    }
                    language::RedirectionKind::Stdout | language::RedirectionKind::StdoutAppend => {
                        command.stdout(stream);
                    }
                    language::RedirectionKind::Stderr => {
                        command.stderr(stream);
                    }
                    language::RedirectionKind::StderrToStdout => unreachable!(),
                },
                Err(error) => {
                    eprintln!("mx: {target}: {error}");
                    if process_group.as_raw() != 0 {
                        let _ = wait_foreground(process_group, &mut child_pids);
                    }
                    return 1;
                }
            }
        }

        let target_group = (!embedded_background).then_some(process_group.as_raw());
        // Each foreground pipeline is isolated in its own process group. Descriptor
        // duplication runs after Command has installed the child's stdio handles.
        unsafe {
            command.pre_exec(move || {
                reset_child_signal_dispositions()?;
                if let Some(target_group) = target_group {
                    let target = if target_group == 0 {
                        Pid::from_raw(0)
                    } else {
                        Pid::from_raw(target_group)
                    };
                    setpgid(Pid::from_raw(0), target).map_err(io::Error::from)?;
                }
                if stderr_to_stdout {
                    let stdout = std::os::fd::BorrowedFd::borrow_raw(1);
                    nix::unistd::dup2_stderr(stdout).map_err(io::Error::from)?;
                }
                Ok(())
            });
        }

        match command.spawn() {
            Ok(mut child) => {
                drop(stdout_snapshot);
                if let Some(body) = here_doc_body
                    && let Some(mut stdin) = child.stdin.take()
                {
                    let _ = stdin.write_all(body.as_bytes());
                }
                if process_group.as_raw() == 0 {
                    process_group = Pid::from_raw(child.id() as i32);
                } else {
                    let _ = setpgid(Pid::from_raw(child.id() as i32), process_group);
                }
                previous_stdout = next_stdout;
                child_pids.push(Pid::from_raw(child.id() as i32));
                drop(child);
            }
            Err(error) => {
                eprintln!(
                    "mx: {}: {error}",
                    parsed
                        .words
                        .first()
                        .map(|word| word.literal())
                        .unwrap_or_else(|| parsed.source.clone())
                );
                if process_group.as_raw() != 0 {
                    let _ = wait_foreground(process_group, &mut child_pids);
                }
                return 127;
            }
        }
    }

    if background {
        let id = next_job_id();
        println!(
            "[{id}] started (pid {})",
            child_pids
                .first()
                .map(|pid| pid.as_raw())
                .unwrap_or_default()
        );
        jobs().lock().unwrap_or_else(|e| e.into_inner()).push(Job {
            id,
            pgid: process_group,
            pids: child_pids,
            stopped: false,
            status: 0,
        });
        return 0;
    }

    let (status, stopped) = if embedded_background {
        wait_foreground(process_group, &mut child_pids)
    } else {
        with_tty_foreground(process_group, || {
            wait_foreground(process_group, &mut child_pids)
        })
    };
    if stopped {
        let id = next_job_id();
        println!(
            "
[{id}] stopped"
        );
        jobs().lock().unwrap_or_else(|e| e.into_inner()).push(Job {
            id,
            pgid: process_group,
            pids: child_pids,
            stopped: true,
            status,
        });
    }
    status
}

fn execute_pipeline(pipeline: &language::Pipeline, background: bool) -> i32 {
    let status = execute_pipeline_raw(pipeline, background);
    if is_control_status(status) {
        return status;
    }
    if pipeline.negated && !background {
        if status == 0 { 1 } else { 0 }
    } else {
        status
    }
}

fn spawn_background_list(item: &language::ListItem) -> i32 {
    let executable = match env::current_exe() {
        Ok(executable) => executable,
        Err(error) => {
            eprintln!("mx: background: {error}");
            return 1;
        }
    };
    let mut command = Command::new(executable);
    command
        .arg("-c")
        .arg(&item.source)
        .env("MILI_BACKGROUND_SUBSHELL", "1")
        .process_group(0);
    match command.spawn() {
        Ok(child) => {
            let id = next_job_id();
            println!("[{id}] started (pid {})", child.id());
            jobs()
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(Job {
                    id,
                    pgid: Pid::from_raw(child.id() as i32),
                    pids: vec![Pid::from_raw(child.id() as i32)],
                    stopped: false,
                    status: 0,
                });
            drop(child);
            0
        }
        Err(error) => {
            eprintln!("mx: background: {error}");
            127
        }
    }
}

fn execute_and_or(command: &language::AndOr, background: bool) -> i32 {
    let mut status = execute_pipeline(&command.first, background && command.rest.is_empty());
    for (operator, pipeline) in &command.rest {
        if is_control_status(status) {
            return status;
        }
        let should_run = match operator {
            language::ConditionalOperator::And => status == 0,
            language::ConditionalOperator::Or => status != 0,
        };
        if should_run {
            status = execute_pipeline(pipeline, false);
        }
    }
    status
}

fn execute_if_clause(clause: &language::IfClause) -> i32 {
    let condition_status = execute_script(&clause.condition);
    if is_control_status(condition_status) {
        return condition_status;
    }
    if condition_status == 0 {
        execute_script(&clause.then_body)
    } else if let Some(else_if) = &clause.else_if {
        execute_if_clause(else_if)
    } else if let Some(else_body) = &clause.else_body {
        execute_script(else_body)
    } else {
        0
    }
}

fn execute_for_clause(clause: &language::ForClause) -> i32 {
    let values = if clause.implicit_positional_args {
        POSITIONAL_ARGS.with(|stack| stack.borrow().last().cloned().unwrap_or_default())
    } else {
        clause
            .words
            .iter()
            .flat_map(expand_word_fields)
            .collect::<Vec<_>>()
    };
    let mut status = 0;
    for value in values {
        // SAFETY: the shell executor mutates its process environment on one thread.
        unsafe {
            env::set_var(&clause.variable, value);
        }
        status = execute_loop_body(&clause.body);
        match status {
            BREAK_STATUS => {
                let remaining = LOOP_CONTROL_REMAINING.with(Cell::get);
                if remaining > 1 {
                    LOOP_CONTROL_REMAINING.with(|value| value.set(remaining - 1));
                    return BREAK_STATUS;
                }
                LOOP_CONTROL_REMAINING.with(|value| value.set(0));
                return 0;
            }
            CONTINUE_STATUS => {
                let remaining = LOOP_CONTROL_REMAINING.with(Cell::get);
                if remaining > 1 {
                    LOOP_CONTROL_REMAINING.with(|value| value.set(remaining - 1));
                    return CONTINUE_STATUS;
                }
                LOOP_CONTROL_REMAINING.with(|value| value.set(0));
                status = 0;
                continue;
            }
            RETURN_STATUS => return status,
            _ => {}
        }
    }
    status
}

fn execute_while_clause(clause: &language::WhileClause) -> i32 {
    let mut status = 0;
    loop {
        let condition_status = execute_script(&clause.condition);
        if is_control_status(condition_status) {
            return condition_status;
        }
        if (condition_status != 0) != clause.until {
            break;
        }
        status = execute_loop_body(&clause.body);
        match status {
            BREAK_STATUS => {
                let remaining = LOOP_CONTROL_REMAINING.with(Cell::get);
                if remaining > 1 {
                    LOOP_CONTROL_REMAINING.with(|value| value.set(remaining - 1));
                    return BREAK_STATUS;
                }
                LOOP_CONTROL_REMAINING.with(|value| value.set(0));
                return 0;
            }
            CONTINUE_STATUS => {
                let remaining = LOOP_CONTROL_REMAINING.with(Cell::get);
                if remaining > 1 {
                    LOOP_CONTROL_REMAINING.with(|value| value.set(remaining - 1));
                    return CONTINUE_STATUS;
                }
                LOOP_CONTROL_REMAINING.with(|value| value.set(0));
                status = 0;
                continue;
            }
            RETURN_STATUS => return status,
            _ => {}
        }
    }
    status
}

fn execute_subshell_clause(clause: &language::SubshellClause) -> i32 {
    let Ok(executable) = env::current_exe() else {
        return 1;
    };
    Command::new(executable)
        .arg("-c")
        .arg(&clause.source)
        .env("MILI_SUBSHELL", "1")
        .status()
        .map(|status| status.code().unwrap_or(1))
        .unwrap_or_else(|error| {
            eprintln!("mx: cannot start subshell: {error}");
            1
        })
}

fn execute_case_clause(clause: &language::CaseClause) -> i32 {
    let value = expand_word_fields(&clause.word).join(" ");
    for arm in &clause.arms {
        let matched = arm.patterns.iter().any(|pattern| {
            expand_word_fields(pattern).iter().any(|pattern| {
                glob::Pattern::new(pattern).is_ok_and(|pattern| pattern.matches(&value))
            })
        });
        if matched {
            return execute_script(&arm.body);
        }
    }
    0
}

fn is_control_status(status: i32) -> bool {
    matches!(status, BREAK_STATUS | CONTINUE_STATUS | RETURN_STATUS)
}

fn execute_redirected_command(
    command: &language::CommandNode,
    redirects: &[language::Redirection],
) -> i32 {
    let _guard = match BuiltinRedirections::new() {
        Ok(guard) => guard,
        Err(error) => {
            eprintln!("mx: redirection: {error}");
            return 1;
        }
    };
    if let Err(error) = BuiltinRedirections::apply(redirects) {
        eprintln!("mx: redirection: {error}");
        return 1;
    }
    execute_script(&language::Script {
        items: vec![language::ListItem {
            command: command.clone(),
            background: false,
            source: String::new(),
        }],
    })
}

fn execute_script(script: &language::Script) -> i32 {
    let mut status = 0;
    for item in &script.items {
        status = match &item.command {
            language::CommandNode::AndOr(command) => {
                if item.background && !command.rest.is_empty() {
                    spawn_background_list(item)
                } else {
                    execute_and_or(command, item.background)
                }
            }
            language::CommandNode::If(clause) => {
                if item.background {
                    spawn_background_list(item)
                } else {
                    execute_if_clause(clause)
                }
            }
            language::CommandNode::For(clause) => {
                if item.background {
                    spawn_background_list(item)
                } else {
                    execute_for_clause(clause)
                }
            }
            language::CommandNode::While(clause) => {
                if item.background {
                    spawn_background_list(item)
                } else {
                    execute_while_clause(clause)
                }
            }
            language::CommandNode::Case(clause) => {
                if item.background {
                    spawn_background_list(item)
                } else {
                    execute_case_clause(clause)
                }
            }
            language::CommandNode::FunctionDefinition(function) => {
                functions()
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert(function.name.clone(), function.body.clone());
                0
            }
            language::CommandNode::Subshell(clause) => {
                if item.background {
                    spawn_background_list(item)
                } else {
                    execute_subshell_clause(clause)
                }
            }
            language::CommandNode::Group(group) => {
                if item.background {
                    spawn_background_list(item)
                } else {
                    execute_script(&group.body)
                }
            }
            language::CommandNode::Redirected { command, redirects } => {
                if item.background {
                    spawn_background_list(item)
                } else {
                    execute_redirected_command(command, redirects)
                }
            }
        };
        if is_control_status(status) {
            return status;
        }
        set_last_status(status);
    }
    status
}

pub fn run_command_code(command_line: &str) -> i32 {
    #[cfg(test)]
    let _test_guard = SHELL_EXECUTION_TEST_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    match language::parse(command_line) {
        Ok(script) => execute_script(&script).clamp(0, 255),
        Err(error) => {
            eprintln!("mx: syntax error: {error}");
            2
        }
    }
}

pub fn run_command(command_line: &str) -> ExitCode {
    ExitCode::from(run_command_code(command_line) as u8)
}

fn config_directory() -> PathBuf {
    env::var_os("MILI_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("mili")
}

fn startup_path() -> PathBuf {
    config_directory().join("milirc")
}

fn login_startup_path() -> PathBuf {
    config_directory().join("loginrc")
}

fn run_startup_file(path: &std::path::Path) {
    let Ok(contents) = std::fs::read_to_string(path) else {
        return;
    };
    match language::parse(&contents) {
        Ok(script) => {
            let _ = execute_script(&script);
        }
        Err(error) => eprintln!("mx: {}: {error}", path.display()),
    }
}

pub fn run_script_file(path: &std::path::Path) -> ExitCode {
    match std::fs::read_to_string(path) {
        Ok(contents) => run_command(&contents),
        Err(error) => {
            eprintln!("mx: {}: {error}", path.display());
            ExitCode::from(1)
        }
    }
}

fn history_path() -> PathBuf {
    let data_home = env::var_os("MILI_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share/mili")))
        .unwrap_or_else(|| PathBuf::from(".mili"));
    data_home.join("shell_history")
}

fn initialize_login_environment() -> Result<(), ExitCode> {
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    let executable = env::current_exe().map_err(|error| {
        eprintln!("mx: cannot resolve login shell executable: {error}");
        ExitCode::from(1)
    })?;

    // This is set before starting the POSIX login-profile process.
    unsafe {
        env::set_var("SHELL", &executable);
        env::set_var("MILI_LOGIN_SHELL", "1");
    }

    // A private snapshot file lets /bin/sh keep its normal TTY on stdout/stderr
    // while exporting the environment it assembled from /etc/profile and ~/.profile.
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let snapshot_path =
        std::env::temp_dir().join(format!("mili-login-env-{}-{nonce}", std::process::id()));
    let snapshot = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&snapshot_path)
        .map_err(|error| {
            eprintln!("mx: cannot create login environment snapshot: {error}");
            ExitCode::from(1)
        })?;
    drop(snapshot);

    let status = Command::new("/bin/sh")
        .args(["-lc", "/usr/bin/env -0 > \"$MILI_ENV_SNAPSHOT\""])
        .env("SHELL", &executable)
        .env("MILI_LOGIN_SHELL", "1")
        .env("MILI_ENV_SNAPSHOT", &snapshot_path)
        .status();

    let snapshot_result = std::fs::read(&snapshot_path);
    let _ = std::fs::remove_file(&snapshot_path);
    let output = match snapshot_result {
        Ok(output) => output,
        Err(error) => {
            eprintln!("mx: cannot read login environment snapshot: {error}");
            return Err(ExitCode::from(1));
        }
    };

    let status = status.map_err(|error| {
        eprintln!("mx: cannot execute /bin/sh login profile: {error}");
        ExitCode::from(1)
    })?;
    if output.is_empty() {
        // A profile may intentionally exit before the environment snapshot is written.
        return Err(ExitCode::from(
            status.code().unwrap_or(1).clamp(0, 255) as u8
        ));
    }
    if !status.success() {
        return Err(ExitCode::from(
            status.code().unwrap_or(1).clamp(0, 255) as u8
        ));
    }

    for entry in output.split(|byte| *byte == 0) {
        let Some(separator) = entry.iter().position(|byte| *byte == b'=') else {
            continue;
        };
        if separator == 0 {
            continue;
        }
        let key = std::ffi::OsString::from_vec(entry[..separator].to_vec());
        if key == "MILI_ENV_SNAPSHOT" {
            continue;
        }
        let value = std::ffi::OsString::from_vec(entry[separator + 1..].to_vec());
        // Environment is imported before the shell starts executing user commands.
        unsafe { env::set_var(key, value) };
    }

    // A login profile may cd to a project or workspace directory.
    if let Some(pwd) = env::var_os("PWD")
        && env::set_current_dir(&pwd).is_err()
        && let Ok(actual) = env::current_dir()
    {
        unsafe { env::set_var("PWD", actual) };
    }
    unsafe {
        env::remove_var("MILI_ENV_SNAPSHOT");
        env::set_var("SHELL", executable);
        env::set_var("MILI_LOGIN_SHELL", "1");
    }
    Ok(())
}

pub fn run_login_command(command_line: &str) -> ExitCode {
    if let Err(status) = initialize_login_environment() {
        return status;
    }
    run_startup_file(&login_startup_path());
    run_command(command_line)
}

pub fn run_login_stdin() -> ExitCode {
    if let Err(status) = initialize_login_environment() {
        return status;
    }
    run_startup_file(&login_startup_path());
    let mut script = String::new();
    if let Err(error) = io::stdin().read_to_string(&mut script) {
        eprintln!("mx: cannot read login shell input: {error}");
        return ExitCode::from(1);
    }
    run_command(&script)
}

pub fn run_interactive(login_mode: bool) -> ExitCode {
    if login_mode {
        if let Err(status) = initialize_login_environment() {
            return status;
        }
        run_startup_file(&login_startup_path());
    }
    println!(
        "MILI Shell {VERSION}{}",
        if login_mode {
            " — login session (experimental)"
        } else {
            " — experimental preview"
        }
    );
    println!("Type 'help' for builtins; 'exit' to leave MILI.");
    run_startup_file(&startup_path());

    let path = history_path();
    if let Some(parent) = path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        eprintln!("mx: cannot create history directory: {error}");
    }

    let mut editor = match Editor::<MiliHelper, DefaultHistory>::new() {
        Ok(editor) => editor,
        Err(error) => {
            eprintln!("mx: cannot initialize line editor: {error}");
            return ExitCode::from(1);
        }
    };
    editor.set_helper(Some(MiliHelper::new()));
    let history_enabled = plugins::is_installed("history");
    if history_enabled
        && path.exists()
        && let Err(error) = editor.load_history(&path)
    {
        eprintln!("mx: cannot load history: {error}");
    }

    loop {
        match editor.readline(&prompt()) {
            Ok(line) => {
                let command = line.trim();
                if command.is_empty() {
                    continue;
                }
                if history_enabled {
                    let _ = editor.add_history_entry(command);
                }
                match language::parse(command) {
                    Ok(script) => {
                        if script.items.len() == 1
                            && let language::CommandNode::AndOr(command) = &script.items[0].command
                            && command.first.stages.len() == 1
                            && let language::PipelineStage::Simple(simple) =
                                &command.first.stages[0]
                        {
                            let words = simple.words.iter().map(expand_word).collect::<Vec<_>>();
                            if matches!(words.first().map(String::as_str), Some("exit" | "quit")) {
                                break;
                            }
                        }
                        let status = execute_script(&script);
                        set_last_status(status);
                    }
                    Err(error) => eprintln!("mx: syntax error: {error}"),
                }
            }
            Err(ReadlineError::Interrupted) => {
                println!("^C");
            }
            Err(ReadlineError::Eof) => {
                println!();
                break;
            }
            Err(error) => {
                eprintln!("mx: input error: {error}");
                break;
            }
        }
    }

    if history_enabled && let Err(error) = editor.save_history(&path) {
        eprintln!("mx: cannot save history: {error}");
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simple_command(script: &language::Script) -> &language::AndOr {
        let language::CommandNode::AndOr(command) = &script.items[0].command else {
            panic!("expected a simple command list");
        };
        command
    }

    #[test]
    fn shell_parser_handles_quoted_arguments() {
        let parsed = language::parse("printf '%s\\n' 'hello world'").unwrap();
        assert_eq!(
            match &simple_command(&parsed).first.stages[0] {
                language::PipelineStage::Simple(command) => &command.words,
                _ => panic!("expected simple pipeline stage"),
            }
            .iter()
            .map(language::Word::literal)
            .collect::<Vec<_>>(),
            ["printf", "%s\\n", "hello world"]
        );
    }

    #[test]
    fn pipeline_negation_inverts_exit_status() {
        assert_eq!(run_command_code("! true"), 1);
        assert_eq!(run_command_code("! false"), 0);
        assert_eq!(run_command_code("! true && false"), 1);
    }

    #[test]
    fn if_clauses_execute_only_the_selected_branch() {
        let path = std::env::temp_dir().join(format!("mili-if-{}.txt", std::process::id()));
        let path_text = path.to_string_lossy();
        let script = format!(
            "if false; then printf wrong > {path}; elif true; then if true; then printf selected > {path}; fi; else printf wrong > {path}; fi",
            path = path_text
        );
        assert_eq!(run_command_code(&script), 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "selected");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn shell_functions_execute_with_positional_arguments_and_return_status() {
        let path = std::env::temp_dir().join(format!("mili-function-{}.txt", std::process::id()));
        let path_text = path.to_string_lossy();
        let script = format!(
            "greet() {{ printf '%s:%s:%s' $1 $2 $# > {path}; }}; greet hello world",
            path = path_text
        );
        assert_eq!(run_command_code(&script), 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello:world:2");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn function_return_and_shift_update_the_call_frame() {
        let path =
            std::env::temp_dir().join(format!("mili-function-control-{}.txt", std::process::id()));
        let path_text = path.to_string_lossy();
        let script = format!(
            "report() {{ shift; printf '%s:%s' $1 $# > {path}; return 7; printf unreachable >> {path}; }}; report first second third",
            path = path_text
        );
        assert_eq!(run_command_code(&script), 7);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second:2");
        let _ = std::fs::remove_file(path);
        assert_eq!(run_command_code("return 3"), 2);
    }

    #[test]
    fn stderr_can_be_duplicated_to_stdout_for_files_and_pipelines() {
        let path = std::env::temp_dir().join(format!("mili-dup-{}.txt", std::process::id()));
        let script = format!(
            "sh -c 'printf out; printf err >&2' > {path} 2>&1",
            path = path.display()
        );
        assert_eq!(run_command_code(&script), 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "outerr");
        let _ = std::fs::remove_file(path);
        assert_eq!(
            run_command_code("sh -c 'printf out; printf err >&2' 2>&1 | tr a-z A-Z"),
            0
        );
    }

    #[test]
    fn here_document_feeds_literal_body_to_command_stdin() {
        let path = std::env::temp_dir().join(format!("mili-heredoc-{}.txt", std::process::id()));
        let script = format!(
            "cat <<EOF > {}\nhello\nworld\nEOF\nprintf done >> {}",
            path.display(),
            path.display()
        );
        assert_eq!(run_command_code(&script), 0);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "hello\nworld\ndone"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn functions_support_implicit_for_iteration_and_quoted_at_arguments() {
        let path =
            std::env::temp_dir().join(format!("mili-positional-for-{}.txt", std::process::id()));
        let script = format!(
            "collect() {{ for item; do printf '<%s>' $item >> {path}; done; printf '|'; printf '<%s>' \"$@\" >> {path}; }}; collect alpha beta",
            path = path.display()
        );
        assert_eq!(run_command_code(&script), 0);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "<alpha><beta><alpha><beta>"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn case_clause_selects_first_matching_pattern_and_supports_globs() {
        // SAFETY: the test uses a unique variable name and removes it afterwards.
        unsafe {
            env::set_var("MILI_CASE_TEST", "json-file");
        }
        let path = std::env::temp_dir().join(format!("mili-case-{}.txt", std::process::id()));
        let path_text = path.to_string_lossy();
        let script = format!(
            "case $MILI_CASE_TEST in text|plain) printf text > {path} ;; json-*) printf json > {path} ;; *) printf other > {path} ;; esac",
            path = path_text
        );
        assert_eq!(run_command_code(&script), 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "json");
        let _ = std::fs::remove_file(path);
        // SAFETY: clean up the unique test variable.
        unsafe {
            env::remove_var("MILI_CASE_TEST");
        }
    }

    #[test]
    fn until_loop_runs_until_condition_becomes_true() {
        let path = std::env::temp_dir().join(format!("mili-until-{}.txt", std::process::id()));
        let path_text = path.to_string_lossy();
        let script = format!(
            "until test -e {path}; do touch {path}; done",
            path = path_text
        );
        assert_eq!(run_command_code(&script), 0);
        assert!(path.exists());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn while_loop_rechecks_condition_and_stops_when_it_becomes_false() {
        let path = std::env::temp_dir().join(format!("mili-while-{}.txt", std::process::id()));
        let path_text = path.to_string_lossy();
        std::fs::write(&path, "ready").unwrap();
        let script = format!("while test -e {path}; do rm {path}; done", path = path_text);
        assert_eq!(run_command_code(&script), 0);
        assert!(!path.exists());
    }

    #[test]
    fn control_flow_propagates_through_negation_conditionals_and_loops() {
        assert_eq!(run_command_code("for x in a b; do ! break; false; done"), 0);
        assert_eq!(
            run_command_code("for x in a b; do if break; then false; fi; done"),
            0
        );
        assert_eq!(
            run_command_code(
                "mili_return_test() { for x in a b; do return 23; done; false; }; mili_return_test"
            ),
            23
        );
        assert_eq!(
            run_command_code(
                "mili_return_test2() { while true; do ! return 19; done; false; }; mili_return_test2"
            ),
            19
        );
    }

    #[test]
    fn numbered_break_and_continue_unwind_nested_loops() {
        let path =
            std::env::temp_dir().join(format!("mili-loop-levels-{}.txt", std::process::id()));
        let script = format!(
            "for outer in a b; do for inner in 1 2; do printf '%s%s,' $outer $inner >> {path}; break 2; done; done",
            path = path.display()
        );
        assert_eq!(run_command_code(&script), 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a1,");
        let _ = std::fs::remove_file(&path);

        let path =
            std::env::temp_dir().join(format!("mili-continue-levels-{}.txt", std::process::id()));
        let script = format!(
            "for outer in a b; do for inner in 1 2; do printf '%s%s,' $outer $inner >> {path}; continue 2; done; done",
            path = path.display()
        );
        assert_eq!(run_command_code(&script), 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a1,b1,");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn break_exits_for_loop_without_running_remaining_iterations() {
        let path = std::env::temp_dir().join(format!("mili-break-{}.txt", std::process::id()));
        let path_text = path.to_string_lossy();
        let script = format!(
            "for item in alpha beta gamma; do printf '%s,' $item >> {path}; break; done",
            path = path_text
        );
        assert_eq!(run_command_code(&script), 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "alpha,");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn continue_skips_remaining_commands_in_current_iteration() {
        let path = std::env::temp_dir().join(format!("mili-continue-{}.txt", std::process::id()));
        let path_text = path.to_string_lossy();
        let script = format!(
            "for item in alpha beta; do printf '%s,' $item >> {path}; continue; printf wrong >> {path}; done",
            path = path_text
        );
        assert_eq!(run_command_code(&script), 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "alpha,beta,");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn break_and_continue_outside_loops_fail() {
        assert_eq!(run_command_code("break"), 2);
        assert_eq!(run_command_code("continue"), 2);
    }

    #[test]
    fn for_loop_expands_words_and_runs_body_for_each_value() {
        let path = std::env::temp_dir().join(format!("mili-for-{}.txt", std::process::id()));
        let path_text = path.to_string_lossy();
        let script = format!(
            "for item in alpha beta; do printf '%s,' \"$item\" >> {path}; done",
            path = path_text
        );
        assert_eq!(run_command_code(&script), 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "alpha,beta,");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn if_without_else_returns_success_when_no_branch_matches() {
        assert_eq!(run_command_code("if false; then true; fi"), 0);
        assert_eq!(run_command_code("if true; then false; fi"), 1);
    }

    #[test]
    fn shell_parser_rejects_unclosed_quotes() {
        assert!(language::parse("echo 'unfinished").is_err());
    }

    #[test]
    fn parameter_expansion_removes_shortest_and_longest_prefixes_and_suffixes() {
        unsafe {
            env::set_var("MILI_PARAMETER_PATTERN", "/usr/local/bin/tool.tar.gz");
        }
        assert_eq!(expand_text("${MILI_PARAMETER_PATTERN##*/}"), "tool.tar.gz");
        assert_eq!(
            expand_text("${MILI_PARAMETER_PATTERN%.*}"),
            "/usr/local/bin/tool.tar"
        );
        assert_eq!(
            expand_text("${MILI_PARAMETER_PATTERN%%.*}"),
            "/usr/local/bin/tool"
        );
        unsafe {
            env::remove_var("MILI_PARAMETER_PATTERN");
        }
    }

    #[test]
    fn parameter_expansion_supports_default_assignment_alternates_and_length() {
        unsafe {
            env::remove_var("MILI_PARAMETER_TEST");
        }
        assert_eq!(expand_text("${MILI_PARAMETER_TEST:-fallback}"), "fallback");
        assert_eq!(expand_text("${MILI_PARAMETER_TEST:=assigned}"), "assigned");
        assert_eq!(
            expand_text("${MILI_PARAMETER_TEST:+alternate}"),
            "alternate"
        );
        assert_eq!(expand_text("${#MILI_PARAMETER_TEST}"), "8");
        assert_eq!(env::var("MILI_PARAMETER_TEST").unwrap(), "assigned");
        unsafe {
            env::remove_var("MILI_PARAMETER_TEST");
        }
    }

    #[test]
    fn arithmetic_expansion_obeys_precedence_and_reads_integer_variables() {
        unsafe {
            env::set_var("MILI_ARITHMETIC_VALUE", "8");
        }
        assert_eq!(expand_text("$((1 + 2 * 3))"), "7");
        assert_eq!(expand_text("$(( (MILI_ARITHMETIC_VALUE - 2) / 3 ))"), "2");
        assert_eq!(expand_text("$((-5 + +2))"), "-3");
        unsafe {
            env::remove_var("MILI_ARITHMETIC_VALUE");
        }
    }

    #[test]
    fn field_splitting_obeys_custom_and_empty_ifs() {
        assert_eq!(split_fields_with_ifs("a::b:", ":"), ["a", "", "b", ""]);
        assert_eq!(split_fields_with_ifs("a b", ""), ["a b"]);
        assert_eq!(
            split_fields_with_ifs("  alpha\t beta  ", " \t\n"),
            ["alpha", "beta"]
        );
    }

    #[test]
    fn expansion_respects_quote_modes_and_unquoted_field_splitting() {
        // SAFETY: the test uses a unique variable name and removes it afterwards.
        unsafe {
            env::set_var("MILI_TEST_EXPANSION_9A2", "alpha beta");
        }
        let unquoted = language::Word {
            parts: vec![language::WordPart {
                text: "$MILI_TEST_EXPANSION_9A2".into(),
                quote: language::QuoteMode::Unquoted,
            }],
        };
        let double_quoted = language::Word {
            parts: vec![language::WordPart {
                text: "$MILI_TEST_EXPANSION_9A2".into(),
                quote: language::QuoteMode::Double,
            }],
        };
        let single_quoted = language::Word {
            parts: vec![language::WordPart {
                text: "$MILI_TEST_EXPANSION_9A2".into(),
                quote: language::QuoteMode::Single,
            }],
        };
        assert_eq!(expand_word_fields(&unquoted), ["alpha", "beta"]);
        assert_eq!(expand_word_fields(&double_quoted), ["alpha beta"]);
        assert_eq!(
            expand_word_fields(&single_quoted),
            ["$MILI_TEST_EXPANSION_9A2"]
        );
        // SAFETY: clean up the unique test variable.
        unsafe {
            env::remove_var("MILI_TEST_EXPANSION_9A2");
        }
    }
}
