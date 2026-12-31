# MILI

**An agent-native, adaptive developer environment for Linux.**

MILI is a local-first developer environment with MILI Shell 1.0 (stable for its documented Linux feature set), a persistent local Agent Runtime, adaptive SQLite memory, and offline speech recognition.

> Status: MILI Shell 1.0 is stable for the documented shell and terminal-workspace scope. The broader agent platform remains early-stage: agent process supervision, LLM reasoning, semantic embeddings, and autonomous task execution are not implemented yet.

## Why MILI?

Most terminal tools are stateless: they help with the command in front of you, then forget what happened. MILI is designed to build a useful, inspectable history of your development workflow and use it to help with the next problem.

Principles:
- **Local-first:** history, memories, and speech recognition stay on your machine.
- **Adaptive, not reckless:** MILI observes patterns and proposes improvements; it does not silently execute suggestions.
- **Composable:** a CLI, shell integration, and a local JSON-RPC runtime expose the same capabilities.
- **Auditable:** persistent data is stored in SQLite and can be inspected or paused.
- **Incremental:** core workflows do not require a cloud account or an always-running LLM.

## Features

| Area | What works today |
| --- | --- |
| Terminal | Stable Rust shell with simple/compound pipelines, trailing compound redirections, parameter/arithmetic expansion, `if`/`for`/`while`/`until`/`case`, functions, loop control, here-documents, `pipefail`, foreground/background job control, nested horizontal/vertical PTY workspace, Command Palette, completion and history |
| Developer tools | Project context detection, interactive HTTP client, process and listening-port inspection |
| Workflows | TOML workflows with parameters, success/failure conditions, dry-run, and configurable failure policy; legacy recorder remains supported |
| Plugins | Built-in catalog, bounded GitHub/local source staging, Bubblewrap runtime, cgroup resource limits, and deny-by-default workspace/network grants |
| Runtime | Per-user daemon over a permission-restricted Unix domain socket |
| Memory | Local SQLite event history, manual memories, retrieval, feedback |
| Adaptive intelligence | Repeated-command suggestions and failed-command lookup |
| Speech | Offline Persian speech-to-text with TinyASR |
| Audio input | Microphone recording through ALSA; audio-file transcription through FFmpeg |
| Agent API | JSON-RPC methods for runtime health and shared memory |

## Quick start

### Requirements

- Linux x86_64 (current integration target)
- Rust toolchain with Edition 2024 support
- Zsh (optional, only for the legacy Zsh integration)
- curl and gzip (model installation)
- ffmpeg (transcribing audio files)
- alsa-utils / arecord (microphone recording)

On Ubuntu:

~~~bash
sudo apt update
sudo apt install -y build-essential curl gzip ffmpeg alsa-utils
~~~

### Build and install

~~~bash
git clone https://github.com/milad014/nexus-shell.git
cd nexus-shell
bash scripts/verify.sh
bash scripts/install.sh
~~~

Ensure $HOME/.local/bin is on your PATH.

### Try MILI

~~~bash
mx doctor
mx system inspect
mx project analyze
mx memory status
mx daemon start
mx agent status
mx
mx --login
mx ui
mx shell
mx plugin marketplace
mx plugin install history autocomplete autosuggestions syntax-highlighting context-awareness http-client process-manager port-manager workflow-recorder
mx plugin registry add sample github:OWNER/REPOSITORY
mx plugin install sample
mx context
mx http
mx process list
mx process search node
mx process show 1234
mx ports list
mx workflow list
mx workflow init release-check
mx workflow run release-check --dry-run --set=package_manager=npm
~~~

Launching mx in an interactive terminal starts MILI Shell 1.0. Use mx --login to opt into login mode, mx ui for the PTY-backed split-pane workspace, mx -c for one-shot commands, and mx run for script files. MILI Shell 1.0 stabilizes the documented feature subset; it is not a drop-in POSIX/Bash/Zsh replacement. Keep your current account login shell unless you explicitly choose to switch. The workspace includes a searchable Command Palette and nested split groups, so horizontal and vertical splits can coexist. Built-in developer tools include project context, an interactive HTTP request builder, process and port management, and a parameterized workflow engine with dry-run and conditional steps. See the [MILI Shell guide](docs/mili-shell-preview.md) for shortcuts, plugin management, commands, and compatibility limits. The [MILI 1.0 stability checklist](docs/roadmap/1.0-stability.md) defines the release contract. See the [1.0 migration notes](docs/migration/1.0.md) for upgrade and rollback instructions. The [MILI landing page](docs/index.html) is prepared for GitHub Pages. To publish it, open repository Settings → Pages → Build and deployment, select **GitHub Actions** as the source, and push to `main`; the included workflow deploys `docs/` automatically.

To enable the optional Zsh integration, add this line to ~/.zshrc:

~~~zsh
source "$HOME/Projects/nexus-shell/shell/zsh/mili.zsh"
~~~

Adjust the path if you cloned the repository elsewhere. Start a new interactive Zsh session afterwards.

## Offline speech-to-text

MILI integrates [TinyASR](https://github.com/dkaraush/tinyasr), a compact multilingual recognizer. The first model pack currently supported by the MILI command interface is Persian (fa).

Install the model once:

~~~bash
mx speech install --pack fa
mx speech status
~~~

Record from the default microphone for eight seconds:

~~~bash
mx listen
mx listen --duration 15 --language fa
~~~

Transcribe an existing audio file:

~~~bash
mx transcribe ./meeting.wav --language fa
mx transcribe ./voice-note.mp3 --language fa --json
~~~

The recognizer expects 16 kHz mono audio. MILI uses FFmpeg to decode and resample audio files, and ALSA to capture microphone audio. Recognition runs locally. The model is downloaded on first installation; transcription does not call a remote service.

Audio is processed in memory and is not added to the command-memory database. Transcripts are printed to the terminal; MILI does not save them unless you explicitly redirect the output yourself.

See [Speech-to-text guide](docs/speech-to-text.md) for model provenance, commands, audio flow, and troubleshooting.

## Adaptive memory

The shell integration records a limited command event:
- command text (after secret-pattern filtering)
- working directory
- exit code
- timestamp

It does not capture terminal output, environment variables, file contents, microphone audio, or general shell history files.

~~~bash
mx memory status
mx memory pause
mx memory resume
mx memory add --kind note --title "Build fix" --content "The fix that worked..."
mx recall "cargo build"
mx why last
mx insights
mx feedback last --correct --note "This suggestion helped"
mx feedback last --wrong --note "This suggestion was not relevant"
~~~

Memory lives at ~/.local/share/nexus/memory.db. The database directory is private to the current user (0700); the database file is 0600.

## Agent Runtime

~~~bash
mx daemon start
mx daemon status
mx agent list
mx daemon stop
~~~

The runtime uses JSON-RPC 2.0 over a local Unix socket. Implemented methods include system.ping, agent.list, memory.stats, memory.recall, memory.insights, memory.add, and system.shutdown.

The runtime supervises local agent processes independently from the interactive shell. Spawn requests require an absolute executable path, a canonical existing workspace directory, and a separate argument array; shell-string evaluation is never used. The runtime tracks process IDs and lifecycle states and supports individual and stop-all termination. Agent processes receive a reduced environment that excludes inherited API tokens and other unapproved variables.

Start an agent with:

```bash
mx daemon start
mx agent spawn --name coder --workspace "$PWD" --exec /absolute/path/to/agent --arg --your-flag
mx agent list
mx agent stop <agent-id>
mx agent stop-all
mx daemon stop
```

The workspace is currently the process working directory, not an OS-enforced filesystem sandbox. Agents still run with the current user's operating-system permissions. Network restrictions, filesystem isolation, explicit secret grants, durable session recovery, and audit-log persistence remain future security work.

### MCP server

MILI provides a local Model Context Protocol (MCP) server over stdio:

```bash
mx mcp serve
```

Register the command in an MCP-compatible client as a stdio server with executable `mx` and argument `mcp serve`. The initial adapter exposes only local-memory tools: `memory_status`, `memory_recall`, `memory_insights`, and `memory_add`. It does not expose arbitrary command execution, filesystem access, or network access.

## Architecture

~~~text
                 ┌──────────────────────────────┐
                 │          User / Shell        │
                 └──────────────┬───────────────┘
                                │
                 ┌──────────────▼───────────────┐
                 │          mx CLI              │
                 │ memory · speech · diagnostics│
                 └───────┬──────────────┬───────┘
                         │              │
              ┌──────────▼──────┐  ┌────▼─────────────┐
              │ Adaptive Memory │  │ Speech Pipeline │
              │ SQLite + FTS   │  │ ALSA / FFmpeg    │
              │ feedback        │  │ TinyASR          │
              └──────────┬──────┘  └──────────────────┘
                         │
                 ┌───────▼──────────────────────┐
                 │ Local Agent Runtime          │
                 │ JSON-RPC · Unix domain socket│
                 └──────────────────────────────┘
~~~

More detail:
- [MILI Shell guide](docs/mili-shell-preview.md)
- [Shell language engine architecture](docs/architecture/0003-shell-language-engine.md)
- [PTY-backed terminal workspace](docs/architecture/0004-terminal-workspace.md)
- [Context-aware tools and workflows](docs/architecture/0005-context-devtools-workflows.md)
- [System architecture](docs/architecture/system-overview.md)
- [Local adaptive memory decision](docs/architecture/0002-local-adaptive-memory.md)
- [Agent protocol](docs/protocols/agent-contract.md)
- [Privacy and security](docs/privacy-and-security.md)

## Development

~~~bash
cargo fmt --check
cargo test --locked
cargo build --release --locked
zsh -n shell/zsh/mili.zsh
~~~

CI runs formatting, tests, and a release build on pushes and pull requests.

## Roadmap

- [x] Rust CLI foundation
- [x] Persistent local Agent Runtime and JSON-RPC protocol
- [x] SQLite memory and shell event capture
- [x] Deterministic adaptive suggestions and feedback
- [x] Persian offline speech-to-text with TinyASR
- [ ] English and additional language packs
- [ ] Streaming microphone transcription
- [ ] Semantic search and memory ranking
- [ ] Versioned troubleshooting recipes
- [ ] Local LLM reasoning provider
- [ ] Agent lifecycle management and MCP adapter
- [x] Nested split-pane terminal workspace
- [x] Context-aware project inspection and developer utilities
- [x] Interactive HTTP request builder
- [x] Process and listening-port inspection
- [x] Local workflow recording and replay
- [x] Versioned TOML workflows with parameters, conditions, and dry-run
- [x] Built-in plugin marketplace/catalog
- [x] GitHub/local external plugin manifest installation and local registry aliases
- [x] Deny-by-default permission grants with interactive approval and revocation
- [x] Bubblewrap plugin runtime with isolated namespaces, scoped workspace mounts, and resource limits
- [ ] Signed releases, dependency management, and publisher verification

## Third-party components and licenses

MILI-authored code is licensed under the MIT License.

- [TinyASR](https://github.com/dkaraush/tinyasr): Apache License 2.0; source is vendored under vendor/tinyasr at the revision documented in that directory.
- TinyASR Persian model and Silero VAD model: distributed by [TelegramMessenger/TinyASR](https://huggingface.co/TelegramMessenger/TinyASR); see [third-party notices](THIRD_PARTY_NOTICES.md).
- FFmpeg, ALSA utilities, Rust crates, and other system tools are external dependencies and are not bundled by MILI.

## Contributing

Issues and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) before submitting changes and [SECURITY.md](SECURITY.md) to report a vulnerability.

## License

MIT for MILI-authored code. Third-party components retain their own licenses; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
