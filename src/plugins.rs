use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PluginState {
    installed: Vec<String>,
}

const CATALOG: &[(&str, &str)] = &[
    ("history", "Persistent command history and navigation"),
    (
        "autocomplete",
        "Tab completion for commands and filesystem paths",
    ),
    (
        "autosuggestions",
        "Inline suggestions from recent command history",
    ),
    (
        "syntax-highlighting",
        "Live shell syntax feedback in the command editor",
    ),
    (
        "context-awareness",
        "Detect project context and suggest relevant development workflows",
    ),
    (
        "http-client",
        "Interactive HTTP request builder with response inspection",
    ),
    (
        "process-manager",
        "Inspect, search, and safely terminate local processes",
    ),
    (
        "port-manager",
        "Inspect listening sockets and release occupied ports",
    ),
    (
        "workflow-recorder",
        "Record, save, inspect, and replay command workflows",
    ),
];

fn config_path() -> PathBuf {
    let root = std::env::var_os("MILI_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    root.join("mili").join("plugins.toml")
}

fn load() -> Result<PluginState, String> {
    let path = config_path();
    if !path.exists() {
        return Ok(PluginState {
            installed: vec!["history".into()],
        });
    }
    let raw = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    toml::from_str(&raw).map_err(|error| error.to_string())
}

fn save(state: &PluginState) -> Result<(), String> {
    let path = config_path();
    let parent = path.parent().ok_or("invalid plugin config path")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let serialized = toml::to_string_pretty(state).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("toml.tmp");
    std::fs::write(&temporary, serialized).map_err(|error| error.to_string())?;
    std::fs::rename(temporary, path).map_err(|error| error.to_string())
}

pub fn is_installed(name: &str) -> bool {
    load().is_ok_and(|state| state.installed.iter().any(|item| item == name))
}

pub fn list() -> Result<String, String> {
    let state = load()?;
    let mut output = String::from("MILI built-in plugins\n");
    for (name, description) in CATALOG {
        let installed = state.installed.iter().any(|item| item == name);
        output.push_str(&format!(
            "  {} {:<22} {}\n",
            if installed { "✓" } else { "·" },
            name,
            description
        ));
    }
    output.push_str("\nInstall: mx plugin install <name>\nRemove:  mx plugin remove <name>\n");
    Ok(output)
}

pub fn install(names: &[String]) -> Result<String, String> {
    let mut state = load()?;
    let mut changed = Vec::new();
    for name in names {
        if !CATALOG.iter().any(|(known, _)| known == name) {
            return Err(format!(
                "unknown plugin '{name}'. Run 'mx plugin list' to see available plugins."
            ));
        }
        if !state.installed.iter().any(|item| item == name) {
            state.installed.push(name.clone());
            changed.push(name.clone());
        }
    }
    state.installed.sort();
    save(&state)?;
    if changed.is_empty() {
        Ok("Requested plugins are already installed.".into())
    } else {
        Ok(format!("Installed: {}", changed.join(", ")))
    }
}

pub fn remove(names: &[String]) -> Result<String, String> {
    let mut state = load()?;
    let before = state.installed.len();
    state
        .installed
        .retain(|item| !names.iter().any(|name| name == item));
    save(&state)?;
    let removed = before - state.installed.len();
    Ok(format!("Removed {removed} plugin(s)."))
}

pub fn run_cli(args: &[String]) -> i32 {
    let result = match args.first().map(String::as_str) {
        None | Some("list" | "marketplace") => list(),
        Some("install") if args.len() > 1 => install(&args[1..]),
        Some("remove" | "uninstall") if args.len() > 1 => remove(&args[1..]),
        Some("install" | "remove" | "uninstall") => Err("specify at least one plugin name".into()),
        Some(_) => Err("usage: mx plugin [marketplace|list|install|remove] [name ...]".into()),
    };
    match result {
        Ok(output) => {
            print!("{output}");
            if !output.ends_with('\n') {
                println!();
            }
            0
        }
        Err(error) => {
            eprintln!("mx: plugin: {error}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_contains_core_shell_plugins() {
        let names = CATALOG.iter().map(|(name, _)| *name).collect::<Vec<_>>();
        assert!(names.contains(&"history"));
        assert!(names.contains(&"autocomplete"));
        assert!(names.contains(&"autosuggestions"));
        assert!(names.contains(&"syntax-highlighting"));
        assert!(names.contains(&"context-awareness"));
        assert!(names.contains(&"http-client"));
        assert!(names.contains(&"process-manager"));
        assert!(names.contains(&"port-manager"));
        assert!(names.contains(&"workflow-recorder"));
    }

    #[test]
    fn plugin_state_round_trips_toml() {
        let state = PluginState {
            installed: vec!["history".into(), "autocomplete".into()],
        };
        let encoded = toml::to_string(&state).unwrap();
        let decoded: PluginState = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.installed, state.installed);
    }
}
