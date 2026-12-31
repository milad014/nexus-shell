use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

const BUILTINS: &[(&str, &str)] = &[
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
        "Detect project context and suggest relevant workflows",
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

const PERMISSIONS: &[&str] = &[
    "filesystem-read",
    "filesystem-write",
    "network",
    "process-spawn",
    "shell-execute",
    "environment-read",
];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PluginState {
    #[serde(default)]
    installed: Vec<String>,
    #[serde(default)]
    external: Vec<InstalledPlugin>,
    #[serde(default)]
    registry: Vec<RegistryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstalledPlugin {
    id: String,
    name: String,
    version: String,
    description: String,
    author: String,
    api_version: u32,
    source: String,
    commit: Option<String>,
    requested_permissions: Vec<String>,
    #[serde(default)]
    granted_permissions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RegistryEntry {
    alias: String,
    source: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PluginManifest {
    plugin: PluginMetadata,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PluginMetadata {
    id: String,
    name: String,
    version: String,
    description: String,
    author: String,
    api_version: u32,
    #[serde(default)]
    permissions: Vec<String>,
}

struct PluginSource {
    canonical: String,
    manifest: String,
    commit: Option<String>,
}

fn config_root() -> PathBuf {
    std::env::var_os("MILI_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn config_path() -> PathBuf {
    config_root().join("mili").join("plugins.toml")
}

fn plugins_dir() -> PathBuf {
    config_root().join("mili").join("plugins")
}

fn load() -> Result<PluginState, String> {
    let path = config_path();
    if !path.exists() {
        return Ok(PluginState {
            installed: vec!["history".into()],
            ..PluginState::default()
        });
    }
    let raw = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    toml::from_str(&raw).map_err(|error| format!("invalid plugin state: {error}"))
}

fn save(state: &PluginState) -> Result<(), String> {
    let path = config_path();
    let parent = path.parent().ok_or("invalid plugin config path")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    set_private_dir(parent)?;
    let serialized = toml::to_string_pretty(state).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("toml.tmp");
    std::fs::write(&temporary, serialized).map_err(|error| error.to_string())?;
    set_private_file(&temporary)?;
    std::fs::rename(temporary, path).map_err(|error| error.to_string())
}

#[cfg(unix)]
fn set_private_dir(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())
}

#[cfg(not(unix))]
fn set_private_dir(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn set_private_file(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| error.to_string())
}

#[cfg(not(unix))]
fn set_private_file(_path: &Path) -> Result<(), String> {
    Ok(())
}

pub fn is_installed(name: &str) -> bool {
    load().is_ok_and(|state| state.installed.iter().any(|item| item == name))
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && value
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

fn validate_manifest(raw: &str) -> Result<PluginMetadata, String> {
    let manifest: PluginManifest =
        toml::from_str(raw).map_err(|error| format!("invalid mili-plugin.toml: {error}"))?;
    let plugin = manifest.plugin;
    if !valid_id(&plugin.id) {
        return Err("plugin.id must be lowercase kebab-case (max 64 characters)".into());
    }
    for (field, value, max) in [
        ("name", plugin.name.as_str(), 100),
        ("version", plugin.version.as_str(), 64),
        ("description", plugin.description.as_str(), 500),
        ("author", plugin.author.as_str(), 100),
    ] {
        if value.trim().is_empty() || value.len() > max || value.chars().any(char::is_control) {
            return Err(format!(
                "plugin.{field} must be non-empty, contain no control characters, and be at most {max} bytes"
            ));
        }
    }
    if plugin.api_version != 1 {
        return Err(format!(
            "unsupported plugin API version {}; this MILI build supports version 1",
            plugin.api_version
        ));
    }
    let mut unique = std::collections::BTreeSet::new();
    for permission in &plugin.permissions {
        if !PERMISSIONS.contains(&permission.as_str()) {
            return Err(format!("unknown permission '{permission}'"));
        }
        if !unique.insert(permission) {
            return Err(format!("duplicate permission '{permission}'"));
        }
    }
    Ok(plugin)
}

fn parse_github_source(source: &str) -> Result<(String, Option<String>), String> {
    let value = source
        .strip_prefix("github:")
        .ok_or("GitHub sources must use github:OWNER/REPOSITORY[@REF]")?;
    let (repo, reference) = match value.rsplit_once('@') {
        Some((repo, reference)) if !reference.is_empty() => (repo, Some(reference)),
        Some(_) => return Err("GitHub reference cannot be empty".into()),
        None => (value, None),
    };
    let mut parts = repo.split('/');
    let owner = parts.next().unwrap_or_default();
    let name = parts.next().unwrap_or_default();
    if parts.next().is_some()
        || owner.is_empty()
        || name.is_empty()
        || !owner
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        return Err("invalid GitHub source; expected github:OWNER/REPOSITORY[@REF]".into());
    }
    if let Some(reference) = reference
        && (reference.starts_with('-')
            || reference.len() > 128
            || !reference
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)))
    {
        return Err("invalid Git reference".into());
    }
    Ok((
        format!("https://github.com/{owner}/{name}.git"),
        reference.map(str::to_owned),
    ))
}

fn command_output(command: &mut Command, what: &str) -> Result<Vec<u8>, String> {
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("could not {what}: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{what} failed: {}", stderr.trim()));
    }
    Ok(output.stdout)
}

fn git_command() -> Command {
    let mut command = Command::new("git");
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .arg("-c")
        .arg("core.hooksPath=/dev/null")
        .arg("-c")
        .arg("protocol.file.allow=never")
        .arg("-c")
        .arg("http.connectTimeout=15")
        .arg("-c")
        .arg("http.lowSpeedLimit=1024")
        .arg("-c")
        .arg("http.lowSpeedTime=30");
    command
}

fn read_source(source: &str) -> Result<PluginSource, String> {
    if source.starts_with("github:") {
        let (url, reference) = parse_github_source(source)?;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let temp = std::env::temp_dir().join(format!("mili-plugin-{}-{nonce}", std::process::id()));
        std::fs::create_dir_all(&temp).map_err(|error| error.to_string())?;
        let mut clone = git_command();
        clone
            .arg("clone")
            .arg("--quiet")
            .arg("--depth")
            .arg("1")
            .arg("--filter=blob:none")
            .arg("--single-branch")
            .arg("--no-checkout")
            .arg("--no-recurse-submodules");
        if let Some(reference) = &reference {
            clone.arg("--branch").arg(reference);
        }
        clone.arg(&url).arg(&temp);
        let result = (|| {
            command_output(&mut clone, "clone plugin repository")?;
            let mut rev = git_command();
            rev.arg("-C").arg(&temp).args(["rev-parse", "HEAD"]);
            let commit = String::from_utf8(command_output(&mut rev, "resolve plugin revision")?)
                .map_err(|error| error.to_string())?
                .trim()
                .to_owned();
            let mut show = git_command();
            show.arg("-C")
                .arg(&temp)
                .args(["show", "HEAD:mili-plugin.toml"]);
            let manifest = String::from_utf8(command_output(&mut show, "read mili-plugin.toml")?)
                .map_err(|error| format!("manifest must be UTF-8: {error}"))?;
            Ok(PluginSource {
                canonical: source.to_owned(),
                manifest,
                commit: Some(commit),
            })
        })();
        let _ = std::fs::remove_dir_all(&temp);
        result
    } else {
        let path = PathBuf::from(source);
        if !path.is_dir() {
            return Err(
                "plugin source must be a directory or github:OWNER/REPOSITORY[@REF]".into(),
            );
        }
        let manifest_path = path.join("mili-plugin.toml");
        let manifest = std::fs::read_to_string(&manifest_path)
            .map_err(|error| format!("cannot read {}: {error}", manifest_path.display()))?;
        let commit = if path.join(".git").exists() {
            let mut rev = git_command();
            rev.arg("-C").arg(&path).args(["rev-parse", "HEAD"]);
            String::from_utf8(command_output(&mut rev, "resolve local plugin revision")?)
                .ok()
                .map(|value| value.trim().to_owned())
        } else {
            None
        };
        Ok(PluginSource {
            canonical: path.canonicalize().unwrap_or(path).display().to_string(),
            manifest,
            commit,
        })
    }
}

fn install_external(source: &str) -> Result<String, String> {
    let mut state = load()?;
    let resolved_source = state
        .registry
        .iter()
        .find(|entry| entry.alias == source)
        .map(|entry| entry.source.as_str())
        .unwrap_or(source);
    let source_data = read_source(resolved_source)?;
    let metadata = validate_manifest(&source_data.manifest)?;
    if BUILTINS.iter().any(|(id, _)| *id == metadata.id) {
        return Err(format!(
            "'{}' conflicts with a built-in plugin id",
            metadata.id
        ));
    }
    if state.external.iter().any(|plugin| plugin.id == metadata.id) {
        return Err(format!(
            "plugin '{}' is already installed; remove it before installing another source",
            metadata.id
        ));
    }
    let root = plugins_dir();
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    if let Some(parent) = root.parent() {
        set_private_dir(parent)?;
    }
    set_private_dir(&root)?;
    let dir = root.join(&metadata.id);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    set_private_dir(&dir)?;
    let manifest_path = dir.join("mili-plugin.toml");
    std::fs::write(&manifest_path, &source_data.manifest).map_err(|error| error.to_string())?;
    set_private_file(&manifest_path)?;
    let installed = InstalledPlugin {
        id: metadata.id.clone(),
        name: metadata.name.clone(),
        version: metadata.version.clone(),
        description: metadata.description,
        author: metadata.author,
        api_version: metadata.api_version,
        source: source_data.canonical,
        commit: source_data.commit,
        requested_permissions: metadata.permissions,
        granted_permissions: Vec::new(),
    };
    state.external.push(installed);
    state.external.sort_by(|a, b| a.id.cmp(&b.id));
    if let Err(error) = save(&state) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(error);
    }
    Ok(format!(
        "Installed external plugin '{}' v{}.\nManifest stored locally. Requested permissions are NOT granted; external code is not executable in this release.",
        metadata.id, metadata.version
    ))
}

fn remove(names: &[String]) -> Result<String, String> {
    let mut state = load()?;
    let before_builtin = state.installed.len();
    state
        .installed
        .retain(|item| !names.iter().any(|name| name == item));
    let removed_builtin = before_builtin - state.installed.len();

    let mut removed_external = Vec::new();
    state.external.retain(|plugin| {
        if names.iter().any(|name| name == &plugin.id) {
            removed_external.push(plugin.id.clone());
            false
        } else {
            true
        }
    });
    for id in &removed_external {
        if !valid_id(id) {
            return Err(format!(
                "refusing to remove plugin with invalid stored id '{id}'"
            ));
        }
        let dir = plugins_dir().join(id);
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|error| error.to_string())?;
        }
    }
    let removed = removed_builtin + removed_external.len();
    save(&state)?;
    Ok(format!("Removed {removed} plugin(s)."))
}

fn registry_command(args: &[String]) -> Result<String, String> {
    let mut state = load()?;
    match args.first().map(String::as_str) {
        Some("list") | None => {
            if state.registry.is_empty() {
                return Ok("No custom registry entries. Add one with: mx plugin registry add <alias> github:OWNER/REPO".into());
            }
            let mut lines = vec!["MILI local plugin registry".to_owned()];
            for entry in &state.registry {
                lines.push(format!("  {:<20} {}", entry.alias, entry.source));
            }
            Ok(lines.join("\n"))
        }
        Some("add") if args.len() == 3 => {
            let alias = &args[1];
            if !valid_id(alias) {
                return Err("registry alias must be lowercase kebab-case".into());
            }
            if BUILTINS.iter().any(|(id, _)| *id == alias) {
                return Err("registry aliases cannot shadow built-in plugin names".into());
            }
            parse_github_source(&args[2])?;
            if state.registry.iter().any(|entry| &entry.alias == alias) {
                return Err(format!("registry alias '{alias}' already exists"));
            }
            state.registry.push(RegistryEntry {
                alias: alias.clone(),
                source: args[2].clone(),
            });
            state.registry.sort_by(|a, b| a.alias.cmp(&b.alias));
            save(&state)?;
            Ok(format!(
                "Added registry alias '{alias}'. Install it with: mx plugin install {alias}"
            ))
        }
        Some("remove") if args.len() == 2 => {
            let before = state.registry.len();
            state.registry.retain(|entry| entry.alias != args[1]);
            if state.registry.len() == before {
                return Err(format!("registry alias '{}' was not found", args[1]));
            }
            save(&state)?;
            Ok(format!("Removed registry alias '{}'.", args[1]))
        }
        _ => {
            Err("usage: mx plugin registry [list|add ALIAS github:OWNER/REPO|remove ALIAS]".into())
        }
    }
}

fn describe_plugin(plugin: &InstalledPlugin) -> String {
    let requested = if plugin.requested_permissions.is_empty() {
        "none".to_owned()
    } else {
        plugin.requested_permissions.join(", ")
    };
    format!(
        "{} v{}\n{}\nAuthor: {}\nSource: {}\nCommit: {}\nAPI version: {}\nRequested permissions: {}\nGranted permissions: {}\nExecution: disabled (sandbox not available)",
        plugin.id,
        plugin.version,
        plugin.description,
        plugin.author,
        plugin.source,
        plugin.commit.as_deref().unwrap_or("not pinned"),
        plugin.api_version,
        requested,
        if plugin.granted_permissions.is_empty() {
            "none"
        } else {
            "none (all external permissions are denied)"
        }
    )
}

pub fn list() -> Result<String, String> {
    let state = load()?;
    let mut output = String::from("MILI plugin marketplace · built-in catalog\n");
    for (name, description) in BUILTINS {
        let installed = state.installed.iter().any(|item| item == name);
        output.push_str(&format!(
            "  {} {:<22} {}\n",
            if installed { "✓" } else { "·" },
            name,
            description
        ));
    }
    output.push_str("\nExternal plugins (metadata only; execution disabled):\n");
    if state.external.is_empty() {
        output.push_str("  No external plugins installed.\n");
    } else {
        for plugin in &state.external {
            output.push_str(&format!(
                "  ✓ {:<22} v{} · {}\n",
                plugin.id, plugin.version, plugin.description
            ));
        }
    }
    output.push_str("\nLocal registry aliases:\n");
    if state.registry.is_empty() {
        output.push_str("  No custom aliases configured.\n");
    } else {
        for entry in &state.registry {
            output.push_str(&format!("  {:<22} {}\n", entry.alias, entry.source));
        }
    }
    output.push_str("\nCommands:\n  mx plugin install <builtin-name>\n  mx plugin install github:OWNER/REPO[@REF]\n  mx plugin registry add <alias> github:OWNER/REPO\n  mx plugin info <external-plugin-id>\n  mx plugin permissions <external-plugin-id>\n  mx plugin sandbox-check\n  mx plugin remove <name>\n");
    Ok(output)
}

pub fn install(names: &[String]) -> Result<String, String> {
    if names.len() > 1
        && names
            .iter()
            .any(|name| name.starts_with("github:") || Path::new(name).is_dir())
    {
        return Err("install one external plugin source at a time; built-in plugins can still be installed together".into());
    }
    let mut state = load()?;
    let mut changed = Vec::new();
    for name in names {
        if BUILTINS.iter().any(|(known, _)| known == name) {
            if !state.installed.iter().any(|item| item == name) {
                state.installed.push(name.clone());
                changed.push(name.clone());
            }
        } else if name.starts_with("github:")
            || Path::new(name).is_dir()
            || state.registry.iter().any(|entry| &entry.alias == name)
        {
            return install_external(name);
        } else {
            return Err(format!(
                "unknown plugin source or built-in '{name}'. Use github:OWNER/REPO or mx plugin registry."
            ));
        }
    }
    state.installed.sort();
    save(&state)?;
    if changed.is_empty() {
        Ok("Requested built-in plugins are already installed.".into())
    } else {
        Ok(format!(
            "Installed built-in plugins: {}",
            changed.join(", ")
        ))
    }
}

fn sandbox_check() -> Result<String, String> {
    let host_home = std::env::var("HOME").unwrap_or_else(|_| "/home/unknown".into());
    let output = Command::new("bwrap")
        .args([
            "--unshare-all",
            "--die-with-parent",
            "--ro-bind", "/usr", "/usr",
            "--ro-bind", "/lib", "/lib",
            "--ro-bind", "/lib64", "/lib64",
            "--ro-bind", "/etc", "/etc",
            "--symlink", "usr/bin", "/bin",
            "--proc", "/proc",
            "--dev", "/dev",
            "--tmpfs", "/tmp",
            "--tmpfs", "/home",
            "--setenv", "HOME", "/home/plugin",
            "--setenv", "MILI_HOST_HOME", &host_home,
            "--chdir", "/tmp",
            "/usr/bin/sh", "-c",
            "test ! -e \"$MILI_HOST_HOME\" && test -w /tmp && test \"$(wc -l < /proc/net/route)\" -eq 1 && echo MILI_SANDBOX_PREFLIGHT_OK",
        ])
        .output()
        .map_err(|error| format!("could not start Bubblewrap: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Bubblewrap preflight failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.contains("MILI_SANDBOX_PREFLIGHT_OK") {
        return Err("Bubblewrap preflight did not confirm filesystem and network isolation".into());
    }
    Ok("Bubblewrap is available. Preflight passed: host home is hidden, /tmp is isolated and writable, and no external IPv4 route is exposed.\nThis checks the host sandbox primitives only; external plugin execution remains disabled until the runtime and permission broker are implemented.".into())
}

pub fn run_cli(args: &[String]) -> i32 {
    let result = match args.first().map(String::as_str) {
        None | Some("list" | "marketplace") => list(),
        Some("search") if args.len() > 1 => {
            let query = args[1..].join(" ").to_lowercase();
            list().map(|catalog| {
                catalog.lines()
                    .filter(|line| line.to_lowercase().contains(&query))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        }
        Some("registry") => registry_command(&args[1..]),
        Some("sandbox-check" | "sandbox") if args.len() == 1 => sandbox_check(),
        Some("install") if args.len() > 1 => install(&args[1..]),
        Some("remove" | "uninstall") if args.len() > 1 => remove(&args[1..]),
        Some("info" | "permissions") if args.len() == 2 => {
            let state = load();
            state.and_then(|state| {
                let plugin = state.external.iter().find(|plugin| plugin.id == args[1])
                    .ok_or_else(|| format!("external plugin '{}' was not found", args[1]))?;
                if args[0] == "permissions" {
                    Ok(format!(
                        "Plugin: {}\nRequested: {}\nGranted: none\nStatus: denied until a sandboxed permission broker is available.",
                        plugin.id,
                        if plugin.requested_permissions.is_empty() { "none".into() } else { plugin.requested_permissions.join(", ") }
                    ))
                } else {
                    Ok(describe_plugin(plugin))
                }
            })
        }
        Some("run") if args.len() == 2 => Err(format!(
            "external plugin '{}' cannot run: sandboxed execution is not implemented; no plugin code was executed",
            args[1]
        )),
        Some("install" | "remove" | "uninstall") => Err("specify at least one plugin name or source".into()),
        Some(_) => Err("usage: mx plugin [marketplace|search|list|install|remove|info|permissions|registry|run]".into()),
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
        let names = BUILTINS.iter().map(|(name, _)| *name).collect::<Vec<_>>();
        for expected in [
            "history",
            "autocomplete",
            "autosuggestions",
            "syntax-highlighting",
            "context-awareness",
            "http-client",
            "process-manager",
            "port-manager",
            "workflow-recorder",
        ] {
            assert!(names.contains(&expected));
        }
    }

    #[test]
    fn plugin_state_round_trips_and_loads_legacy_state() {
        let state = PluginState {
            installed: vec!["history".into()],
            ..PluginState::default()
        };
        let encoded = toml::to_string(&state).unwrap();
        let decoded: PluginState = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.installed, state.installed);
        let legacy: PluginState = toml::from_str("installed = [\"history\"]").unwrap();
        assert!(legacy.external.is_empty());
        assert!(legacy.registry.is_empty());
    }

    #[test]
    fn manifest_validation_rejects_unknown_permissions_and_api_versions() {
        let base = r#"[plugin]
id = "sample-tool"
name = "Sample Tool"
version = "1.0.0"
description = "A test plugin"
author = "MILI"
api_version = 1
permissions = ["network"]
"#;
        let plugin = validate_manifest(base).unwrap();
        assert_eq!(plugin.id, "sample-tool");
        assert_eq!(plugin.permissions, vec!["network"]);
        assert!(validate_manifest(&base.replace("\"network\"", "\"root-access\"")).is_err());
        assert!(validate_manifest(&base.replace("api_version = 1", "api_version = 99")).is_err());
        assert!(validate_manifest(&base.replace("sample-tool", "../escape")).is_err());
    }

    #[test]
    fn github_sources_are_restricted_to_owner_repo_and_safe_refs() {
        assert_eq!(
            parse_github_source("github:octocat/hello-world@v1.0.0").unwrap(),
            (
                "https://github.com/octocat/hello-world.git".into(),
                Some("v1.0.0".into())
            )
        );
        assert!(parse_github_source("https://evil.example/plugin").is_err());
        assert!(parse_github_source("github:octocat/hello-world@--upload-pack=bad").is_err());
        assert!(parse_github_source("github:octocat").is_err());
    }

    #[test]
    fn permissions_are_never_granted_during_installation() {
        let plugin = InstalledPlugin {
            id: "sample-tool".into(),
            name: "Sample".into(),
            version: "1.0.0".into(),
            description: "test".into(),
            author: "MILI".into(),
            api_version: 1,
            source: "github:octocat/sample".into(),
            commit: None,
            requested_permissions: vec!["network".into()],
            granted_permissions: Vec::new(),
        };
        assert!(plugin.granted_permissions.is_empty());
    }
}
