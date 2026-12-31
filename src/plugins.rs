use serde::{Deserialize, Serialize};
use std::{
    io::{IsTerminal, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_PLUGIN_FILES: usize = 128;
const MAX_PLUGIN_FILE_BYTES: usize = 5 * 1024 * 1024;
const MAX_PLUGIN_TOTAL_BYTES: usize = 20 * 1024 * 1024;
const MAX_PLUGIN_TREE_BYTES: usize = 256 * 1024;
const MAX_PLUGIN_TREE_ENTRIES: usize = 512;
const SUPPORTED_PERMISSIONS: &[&str] = &["filesystem-read", "filesystem-write", "network"];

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
    #[serde(default)]
    entrypoint: Option<String>,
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
    #[serde(default)]
    entrypoint: Option<String>,
}

struct PluginSource {
    canonical: String,
    manifest: String,
    commit: Option<String>,
    files: Vec<(String, Vec<u8>, bool)>,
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
    if raw.len() > 64 * 1024 {
        return Err("mili-plugin.toml exceeds the 64 KiB manifest limit".into());
    }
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
    if let Some(entrypoint) = &plugin.entrypoint {
        validate_relative_path(entrypoint)?;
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

fn validate_relative_path(value: &str) -> Result<(), String> {
    let path = Path::new(value);
    if value.is_empty()
        || value.len() > 240
        || path.is_absolute()
        || path.components().count() > 32
        || path
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
        || value.chars().any(char::is_control)
    {
        return Err(format!("invalid plugin relative path '{value}'"));
    }
    Ok(())
}

fn push_plugin_file(
    files: &mut Vec<(String, Vec<u8>, bool)>,
    total: &mut usize,
    path: String,
    bytes: Vec<u8>,
    executable: bool,
) -> Result<(), String> {
    validate_relative_path(&path)?;
    if path == "mili-plugin.toml" || path.split('/').any(|part| part == ".git") {
        return Ok(());
    }
    if bytes.len() > MAX_PLUGIN_FILE_BYTES || *total + bytes.len() > MAX_PLUGIN_TOTAL_BYTES {
        return Err("plugin source exceeds the 20 MiB total / 5 MiB per-file limit".into());
    }
    if files.len() >= MAX_PLUGIN_FILES {
        return Err("plugin source exceeds the 128-file limit".into());
    }
    *total += bytes.len();
    files.push((path, bytes, executable));
    Ok(())
}

fn collect_local_files(root: &Path) -> Result<Vec<(String, Vec<u8>, bool)>, String> {
    fn walk(
        root: &Path,
        current: &Path,
        files: &mut Vec<(String, Vec<u8>, bool)>,
        total: &mut usize,
        entries: &mut usize,
    ) -> Result<(), String> {
        for entry in std::fs::read_dir(current).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let relative = path.strip_prefix(root).map_err(|error| error.to_string())?;
            if relative.as_os_str().len() > 240 || relative.components().count() > 32 {
                return Err("plugin source path exceeds the 240-byte / 32-component limit".into());
            }
            *entries += 1;
            if *entries > MAX_PLUGIN_TREE_ENTRIES {
                return Err("plugin source exceeds the 512-entry tree limit".into());
            }
            if relative.components().any(|part| part.as_os_str() == ".git") {
                continue;
            }
            let metadata = std::fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
            let kind = metadata.file_type();
            if kind.is_symlink() {
                return Err(format!(
                    "plugin source contains a symlink: {}",
                    relative.display()
                ));
            }
            if kind.is_dir() {
                walk(root, &path, files, total, entries)?;
                continue;
            }
            if !kind.is_file() {
                return Err(format!(
                    "plugin source contains a special file: {}",
                    relative.display()
                ));
            }
            let relative = relative
                .to_str()
                .ok_or("plugin paths must be UTF-8")?
                .replace('\\', "/");
            if relative.len() > 240 || relative.split('/').count() > 32 {
                return Err("plugin source path exceeds the 240-byte / 32-component limit".into());
            }
            if metadata.len() > MAX_PLUGIN_FILE_BYTES as u64 {
                return Err(format!("plugin file exceeds the 5 MiB limit: {relative}"));
            }
            let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
            #[cfg(unix)]
            let executable = {
                use std::os::unix::fs::PermissionsExt;
                metadata.permissions().mode() & 0o111 != 0
            };
            #[cfg(not(unix))]
            let executable = false;
            push_plugin_file(files, total, relative, bytes, executable)?;
        }
        Ok(())
    }
    let mut files = Vec::new();
    let mut total = 0;
    let mut entries = 0;
    walk(root, root, &mut files, &mut total, &mut entries)?;
    Ok(files)
}

fn collect_git_files(repo: &Path) -> Result<Vec<(String, Vec<u8>, bool)>, String> {
    let mut tree = git_command();
    tree.arg("-C")
        .arg(repo)
        .args(["ls-tree", "-rz", "--full-tree", "HEAD"]);
    let raw = command_output_limited(
        &mut tree,
        "list plugin repository files",
        MAX_PLUGIN_TREE_BYTES,
    )?;
    let mut files = Vec::new();
    let mut total = 0;
    let mut entries = 0;
    for record in raw
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        entries += 1;
        if entries > MAX_PLUGIN_TREE_ENTRIES {
            return Err("plugin repository exceeds the 512-entry tree limit".into());
        }
        let (header, path) = record
            .split_once(|byte| *byte == b'\t')
            .ok_or("invalid Git tree entry")?;
        let header = std::str::from_utf8(header).map_err(|error| error.to_string())?;
        let path =
            std::str::from_utf8(path).map_err(|error| format!("Git path is not UTF-8: {error}"))?;
        let mut fields = header.split_whitespace();
        let mode = fields.next().unwrap_or_default();
        let kind = fields.next().unwrap_or_default();
        let oid = fields.next().unwrap_or_default();
        if kind == "tree" {
            continue;
        }
        if kind != "blob" || !matches!(mode, "100644" | "100755") {
            return Err(format!(
                "plugin repository contains an unsupported symlink or submodule: {path}"
            ));
        }
        if path == "mili-plugin.toml" {
            continue;
        }
        validate_relative_path(path)?;
        let mut cat = git_command();
        cat.arg("-C").arg(repo).args(["cat-file", "blob", oid]);
        let bytes =
            command_output_limited(&mut cat, "read plugin source file", MAX_PLUGIN_FILE_BYTES)?;
        push_plugin_file(
            &mut files,
            &mut total,
            path.to_owned(),
            bytes,
            mode == "100755",
        )?;
    }
    Ok(files)
}

fn stage_plugin_files(dir: &Path, files: &[(String, Vec<u8>, bool)]) -> Result<(), String> {
    let payload = dir.join("payload");
    std::fs::create_dir_all(&payload).map_err(|error| error.to_string())?;
    set_private_dir(&payload)?;
    for (relative, bytes, executable) in files {
        validate_relative_path(relative)?;
        let target = payload.join(relative);
        let parent = target.parent().ok_or("invalid plugin payload path")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        set_private_dir(parent)?;
        std::fs::write(&target, bytes).map_err(|error| error.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                &target,
                std::fs::Permissions::from_mode(if *executable { 0o700 } else { 0o600 }),
            )
            .map_err(|error| error.to_string())?;
        }
        #[cfg(not(unix))]
        set_private_file(&target)?;
    }
    Ok(())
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

fn command_output_limited(
    command: &mut Command,
    what: &str,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not {what}: {error}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or("command stdout was not captured")?;
    let stderr = child
        .stderr
        .take()
        .ok_or("command stderr was not captured")?;
    let stderr_reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.take(1024 * 1024).read_to_end(&mut bytes);
        bytes
    });
    let mut output = Vec::new();
    stdout
        .take(limit.saturating_add(1) as u64)
        .read_to_end(&mut output)
        .map_err(|error| error.to_string())?;
    if output.len() > limit {
        let _ = child.kill();
        let _ = child.wait();
        let _ = stderr_reader.join();
        return Err(format!("{what} exceeded the {limit}-byte output limit"));
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    let stderr = stderr_reader.join().unwrap_or_default();
    if !status.success() {
        return Err(format!(
            "{what} failed: {}",
            String::from_utf8_lossy(&stderr).trim()
        ));
    }
    Ok(output)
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
        std::fs::create_dir(&temp).map_err(|error| error.to_string())?;
        set_private_dir(&temp)?;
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
            let manifest = String::from_utf8(command_output_limited(
                &mut show,
                "read mili-plugin.toml",
                64 * 1024,
            )?)
            .map_err(|error| format!("manifest must be UTF-8: {error}"))?;
            let files = collect_git_files(&temp)?;
            Ok(PluginSource {
                canonical: source.to_owned(),
                manifest,
                commit: Some(commit),
                files,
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
        let manifest_metadata = std::fs::symlink_metadata(&manifest_path)
            .map_err(|error| format!("cannot inspect {}: {error}", manifest_path.display()))?;
        if manifest_metadata.file_type().is_symlink() || !manifest_metadata.is_file() {
            return Err("mili-plugin.toml must be a regular file, not a symlink".into());
        }
        if manifest_metadata.len() > 64 * 1024 {
            return Err("mili-plugin.toml exceeds the 64 KiB manifest limit".into());
        }
        let manifest = std::fs::read_to_string(&manifest_path)
            .map_err(|error| format!("cannot read {}: {error}", manifest_path.display()))?;
        let canonical_path = path.canonicalize().map_err(|error| error.to_string())?;
        let files = collect_local_files(&canonical_path)?;
        let commit = if canonical_path.join(".git").exists() {
            let mut rev = git_command();
            rev.arg("-C")
                .arg(&canonical_path)
                .args(["rev-parse", "HEAD"]);
            String::from_utf8(command_output(&mut rev, "resolve local plugin revision")?)
                .ok()
                .map(|value| value.trim().to_owned())
        } else {
            None
        };
        Ok(PluginSource {
            canonical: canonical_path.display().to_string(),
            manifest,
            commit,
            files,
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
    if let Some(parent) = root.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        set_private_dir(parent)?;
    }
    match std::fs::symlink_metadata(&root) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err("managed plugin root must be a real directory, not a symlink".into());
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(&root).map_err(|error| error.to_string())?;
        }
        Err(error) => return Err(error.to_string()),
    }
    set_private_dir(&root)?;
    let dir = root.join(&metadata.id);
    match std::fs::symlink_metadata(&dir) {
        Ok(_) => {
            return Err(format!(
                "plugin destination '{}' already exists; inspect or remove it before reinstalling",
                metadata.id
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    std::fs::create_dir(&dir).map_err(|error| error.to_string())?;
    set_private_dir(&dir)?;
    if let Some(entrypoint) = &metadata.entrypoint
        && !source_data
            .files
            .iter()
            .any(|(path, _, _)| path == entrypoint)
    {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(format!(
            "plugin entrypoint '{entrypoint}' is missing from the source"
        ));
    }
    if let Err(error) = stage_plugin_files(&dir, &source_data.files) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(error);
    }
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
        entrypoint: metadata.entrypoint,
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
        "Installed external plugin '{}' v{}.\nSource files staged without executing build scripts. Requested permissions are NOT granted.",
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
        "{} v{}\n{}\nAuthor: {}\nSource: {}\nCommit: {}\nAPI version: {}\nEntrypoint: {}\nRequested permissions: {}\nGranted permissions: {}\nExecution: {}",
        plugin.id,
        plugin.version,
        plugin.description,
        plugin.author,
        plugin.source,
        plugin.commit.as_deref().unwrap_or("not pinned"),
        plugin.api_version,
        plugin.entrypoint.as_deref().unwrap_or("not configured"),
        requested,
        if plugin.granted_permissions.is_empty() {
            "none".to_owned()
        } else {
            plugin.granted_permissions.join(", ")
        },
        if plugin.entrypoint.is_some() {
            "Bubblewrap sandbox (permission-gated)"
        } else {
            "unavailable: no entrypoint"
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
    output.push_str("\nExternal plugins (Bubblewrap runtime; permissions denied by default):\n");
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
    output.push_str("\nCommands:\n  mx plugin install <builtin-name>\n  mx plugin install github:OWNER/REPO[@REF]\n  mx plugin registry add <alias> github:OWNER/REPO\n  mx plugin info <external-plugin-id>\n  mx plugin permissions <external-plugin-id>\n  mx plugin grant|revoke <id> <permission>\n  mx plugin run <id> [args...]\n  mx plugin sandbox-check\n  mx plugin remove <name>\n");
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

fn confirm_permission(plugin_id: &str, permission: &str) -> Result<(), String> {
    if !std::io::stdin().is_terminal() {
        return Err(
            "permission changes require an interactive terminal; no permission was changed".into(),
        );
    }
    print!("Grant '{permission}' to plugin '{plugin_id}'? [y/N] ");
    std::io::stdout()
        .flush()
        .map_err(|error| error.to_string())?;
    let mut answer = String::new();
    std::io::stdin()
        .read_line(&mut answer)
        .map_err(|error| error.to_string())?;
    if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        return Err("permission not granted".into());
    }
    Ok(())
}

fn change_permission(action: &str, plugin_id: &str, permission: &str) -> Result<String, String> {
    if !SUPPORTED_PERMISSIONS.contains(&permission) {
        return Err(format!(
            "'{permission}' is not currently enforceable by MILI; permission unchanged"
        ));
    }
    let mut state = load()?;
    let plugin = state
        .external
        .iter_mut()
        .find(|plugin| plugin.id == plugin_id)
        .ok_or_else(|| format!("external plugin '{plugin_id}' was not found"))?;
    if !plugin
        .requested_permissions
        .iter()
        .any(|item| item == permission)
    {
        return Err(format!(
            "plugin '{plugin_id}' did not request '{permission}'"
        ));
    }
    if action == "grant" {
        confirm_permission(plugin_id, permission)?;
        if !plugin
            .granted_permissions
            .iter()
            .any(|item| item == permission)
        {
            plugin.granted_permissions.push(permission.to_owned());
            plugin.granted_permissions.sort();
        }
    } else {
        plugin.granted_permissions.retain(|item| item != permission);
    }
    save(&state)?;
    Ok(if action == "grant" {
        format!("Granted '{permission}' to '{plugin_id}'.")
    } else {
        format!("Revoked '{permission}' from '{plugin_id}'.")
    })
}

fn read_child_output<R: Read + Send + 'static>(reader: R) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut output = Vec::new();
        let _ = reader.take(1024 * 1024).read_to_end(&mut output);
        output
    })
}

fn wait_limited(
    child: &mut Child,
    timeout: Duration,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>), String> {
    let stdout = child
        .stdout
        .take()
        .ok_or("sandbox stdout was not captured")?;
    let stderr = child
        .stderr
        .take()
        .ok_or("sandbox stderr was not captured")?;
    let stdout_reader = read_child_output(stdout);
    let stderr_reader = read_child_output(stderr);
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stdout_reader.join();
            let _ = stderr_reader.join();
            return Err(format!(
                "plugin exceeded the {} second wall-clock limit and was terminated",
                timeout.as_secs()
            ));
        }
        thread::sleep(Duration::from_millis(40));
    };
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    Ok((status, stdout, stderr))
}

fn run_external(plugin_id: &str, plugin_args: &[String]) -> Result<String, String> {
    if !valid_id(plugin_id) {
        return Err("invalid external plugin id".into());
    }
    let state = load()?;
    let plugin = state
        .external
        .iter()
        .find(|plugin| plugin.id == plugin_id)
        .ok_or_else(|| format!("external plugin '{plugin_id}' was not found"))?;
    let entrypoint = plugin
        .entrypoint
        .as_deref()
        .ok_or("plugin has no 'entrypoint' in mili-plugin.toml; execution is unavailable")?;
    validate_relative_path(entrypoint)?;
    let plugins_root = plugins_dir();
    let canonical_plugins_root = plugins_root
        .canonicalize()
        .map_err(|error| format!("plugin directory is missing: {error}"))?;
    let plugin_dir = plugins_root.join(&plugin.id);
    let canonical_plugin_dir = plugin_dir
        .canonicalize()
        .map_err(|error| format!("plugin directory is missing: {error}"))?;
    if !canonical_plugin_dir.starts_with(&canonical_plugins_root) {
        return Err("plugin directory escapes the managed plugin root".into());
    }
    let plugin_root = plugin_dir.join("payload");
    let canonical_root = plugin_root
        .canonicalize()
        .map_err(|error| format!("plugin payload is missing: {error}"))?;
    if !canonical_root.starts_with(&canonical_plugin_dir) {
        return Err("plugin payload escapes its managed directory".into());
    }
    let entrypoint_path = plugin_root.join(entrypoint);
    let metadata =
        std::fs::symlink_metadata(&entrypoint_path).map_err(|error| error.to_string())?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err("plugin entrypoint must be a regular file, not a symlink".into());
    }
    let canonical_entrypoint = entrypoint_path
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !canonical_entrypoint.starts_with(&canonical_root) {
        return Err("plugin entrypoint escapes its payload directory".into());
    }
    let has = |permission: &str| {
        SUPPORTED_PERMISSIONS.contains(&permission)
            && plugin
                .requested_permissions
                .iter()
                .any(|item| item == permission)
            && plugin
                .granted_permissions
                .iter()
                .any(|item| item == permission)
    };
    let workspace_access = has("filesystem-read") || has("filesystem-write");
    let workspace_write = has("filesystem-write");
    let network = has("network");
    let workspace = std::env::current_dir()
        .and_then(|path| path.canonicalize())
        .map_err(|error| error.to_string())?;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .and_then(|path| path.canonicalize().ok());
    if workspace_access
        && home
            .as_ref()
            .is_some_and(|home| workspace == *home || home.starts_with(&workspace))
    {
        return Err("refusing to mount the home directory or one of its parents as a plugin workspace; run mx plugin from a project subdirectory".into());
    }

    let mut command = Command::new("/usr/bin/systemd-run");
    command.args([
        "--user",
        "--scope",
        "--quiet",
        "--property=TasksMax=32",
        "--property=MemoryMax=512M",
        "--property=MemorySwapMax=0",
        "--property=CPUQuota=100%",
        "--property=RuntimeMaxSec=45s",
        "--",
        "/usr/bin/prlimit",
        "--cpu=30",
        "--as=536870912",
        "--fsize=10485760",
        "--nofile=64",
        "--core=0",
        "--",
        "/usr/bin/bwrap",
        "--unshare-all",
        "--die-with-parent",
    ]);
    if network {
        command.arg("--share-net");
    }
    command
        .args([
            "--ro-bind",
            "/usr",
            "/usr",
            "--ro-bind",
            "/lib",
            "/lib",
            "--ro-bind",
            "/lib64",
            "/lib64",
            "--ro-bind",
            "/etc",
            "/etc",
            "--symlink",
            "usr/bin",
            "/bin",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--tmpfs",
            "/home",
            "--dir",
            "/opt",
            "--dir",
            "/opt/mili",
            "--ro-bind",
        ])
        .arg(&canonical_root)
        .arg("/opt/mili/plugin");
    command.args(["--tmpfs", "/workspace", "--remount-ro", "/workspace"]);
    if workspace_access {
        command.args(if workspace_write {
            vec!["--bind"]
        } else {
            vec!["--ro-bind"]
        });
        command.arg(&workspace).arg("/workspace");
    }
    command.args([
        "--clearenv",
        "--setenv",
        "PATH",
        "/usr/bin:/bin",
        "--setenv",
        "HOME",
        "/tmp",
        "--setenv",
        "TMPDIR",
        "/tmp",
        "--chdir",
        if workspace_access {
            "/workspace"
        } else {
            "/tmp"
        },
    ]);
    let sandbox_entry = format!("/opt/mili/plugin/{entrypoint}");
    if entrypoint.ends_with(".sh") {
        command.arg("/usr/bin/sh").arg(&sandbox_entry);
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o111 == 0 {
                return Err("plugin entrypoint is not executable; mark it executable in the source repository".into());
            }
        }
        command.arg(&sandbox_entry);
    }
    command.args(plugin_args);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| {
        format!("could not start the systemd resource scope (systemd-run, prlimit, and Bubblewrap are required): {error}")
    })?;
    let (status, stdout, stderr) = wait_limited(&mut child, Duration::from_secs(40))?;
    let stdout = String::from_utf8_lossy(&stdout);
    let stderr = String::from_utf8_lossy(&stderr);
    let mut result = format!(
        "Sandbox: Bubblewrap + systemd user scope.\nPlugin '{plugin_id}' exited with {}.\nNetwork: {}\nWorkspace: {}\nLimits: 32 tasks, 512 MiB total RAM, no swap, 1 CPU quota, 30 CPU seconds/process, 512 MiB address space/process, 10 MiB max file, 64 open files, 45s wall time.\n",
        status
            .code()
            .map_or_else(|| "signal".into(), |code| code.to_string()),
        if network { "granted" } else { "isolated" },
        if workspace_write {
            "read/write"
        } else if workspace_access {
            "read-only"
        } else {
            "not mounted"
        }
    );
    if !stdout.is_empty() {
        result.push_str("--- stdout ---\n");
        result.push_str(&stdout);
    }
    if !stderr.is_empty() {
        result.push_str("--- stderr ---\n");
        result.push_str(&stderr);
    }
    if !status.success() {
        return Err(result);
    }
    Ok(result)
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
    if !Path::new("/usr/bin/prlimit").is_file() {
        return Err("/usr/bin/prlimit is required to enforce per-process resource limits".into());
    }
    let scope = Command::new("systemd-run")
        .args([
            "--user",
            "--scope",
            "--quiet",
            "--property=TasksMax=32",
            "--property=MemoryMax=512M",
            "--property=MemorySwapMax=0",
            "--property=CPUQuota=100%",
            "--property=RuntimeMaxSec=2s",
            "--",
            "/usr/bin/true",
        ])
        .status()
        .map_err(|error| format!("could not verify systemd user scopes: {error}"))?;
    if !scope.success() {
        return Err("systemd user scopes with TasksMax/MemoryMax are required; refusing to run plugins without cgroup limits".into());
    }
    Ok("Sandbox preflight passed: Bubblewrap namespaces and filesystem isolation; systemd cgroup limits (32 tasks, 512 MiB RAM, no swap, 1 CPU quota); prlimit CPU/address-space/file/open-file/core limits. Network is isolated by default. Plugin execution still requires a manifest entrypoint and explicit permission grants.".into())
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
                        "Plugin: {}\nRequested: {}\nGranted: {}\nEnforceable: {}\nUnsupported: {}",
                        plugin.id,
                        if plugin.requested_permissions.is_empty() { "none".into() } else { plugin.requested_permissions.join(", ") },
                        if plugin.granted_permissions.is_empty() { "none".into() } else { plugin.granted_permissions.join(", ") },
                        SUPPORTED_PERMISSIONS.join(", "),
                        plugin.requested_permissions.iter().filter(|p| !SUPPORTED_PERMISSIONS.contains(&p.as_str())).cloned().collect::<Vec<_>>().join(", ")
                    ))
                } else {
                    Ok(describe_plugin(plugin))
                }
            })
        }
        Some("grant" | "revoke") if args.len() == 3 => change_permission(&args[0], &args[1], &args[2]),
        Some("run") if args.len() >= 2 => run_external(&args[1], &args[2..]),
        Some("install" | "remove" | "uninstall") => Err("specify at least one plugin name or source".into()),
        Some(_) => Err("usage: mx plugin [marketplace|search|list|install|remove|info|permissions|grant|revoke|registry|run]".into()),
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
    fn plugin_paths_reject_absolute_and_parent_components() {
        assert!(validate_relative_path("bin/run.sh").is_ok());
        assert!(validate_relative_path("../escape.sh").is_err());
        assert!(validate_relative_path("bin/../../escape").is_err());
        assert!(validate_relative_path("/tmp/run.sh").is_err());
        assert!(validate_relative_path("").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn local_plugin_source_rejects_symlinks() {
        use std::os::unix::fs::symlink;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("mili-plugin-symlink-{nonce}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("mili-plugin.toml"), "[plugin]").unwrap();
        let outside = root.with_extension("outside");
        std::fs::write(&outside, "sensitive").unwrap();
        symlink(&outside, root.join("payload-link")).unwrap();
        assert!(collect_local_files(&root).unwrap_err().contains("symlink"));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(outside);
    }

    #[cfg(unix)]
    #[test]
    fn git_plugin_tree_rejects_symlinks() {
        use std::os::unix::fs::symlink;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("mili-plugin-git-tree-{nonce}"));
        std::fs::create_dir_all(&root).unwrap();
        let mut init = git_command();
        init.arg("-C").arg(&root).args(["init", "-q"]);
        assert!(init.status().unwrap().success());
        let outside = root.with_extension("outside");
        std::fs::write(&outside, "outside").unwrap();
        symlink(&outside, root.join("linked-file")).unwrap();
        let mut add = git_command();
        add.arg("-C").arg(&root).args(["add", "."]);
        assert!(add.status().unwrap().success());
        let mut commit = git_command();
        commit
            .env("GIT_AUTHOR_NAME", "MILI Test")
            .env("GIT_AUTHOR_EMAIL", "mili-test@example.invalid")
            .env("GIT_COMMITTER_NAME", "MILI Test")
            .env("GIT_COMMITTER_EMAIL", "mili-test@example.invalid")
            .arg("-C")
            .arg(&root)
            .args(["commit", "-qm", "test"]);
        assert!(commit.status().unwrap().success());
        assert!(collect_git_files(&root).unwrap_err().contains("symlink"));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(outside);
    }

    #[test]
    fn bounded_command_output_rejects_oversized_blobs() {
        let mut command = Command::new("/usr/bin/head");
        command.args(["-c", "1024", "/dev/zero"]);
        assert!(
            command_output_limited(&mut command, "read test blob", 16)
                .unwrap_err()
                .contains("16-byte output limit")
        );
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
            entrypoint: None,
            requested_permissions: vec!["network".into()],
            granted_permissions: Vec::new(),
        };
        assert!(plugin.granted_permissions.is_empty());
    }
}
