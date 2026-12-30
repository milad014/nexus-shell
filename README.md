# NEXUS

**An agent-native, adaptive developer environment for Linux.**

NEXUS is a local-first developer companion built around the shell you already use. It combines a Rust CLI, a persistent local Agent Runtime, an adaptive SQLite memory, and offline speech recognition.

> Status: early-stage software. The CLI, local memory, runtime transport, and Persian TinyASR transcription are implemented. Agent process supervision, LLM reasoning, semantic embeddings, and autonomous task execution are not implemented yet.

## Why NEXUS?

Most terminal tools are stateless: they help with the command in front of you, then forget what happened. NEXUS is designed to build a useful, inspectable history of your development workflow and use it to help with the next problem.

Principles:
- **Local-first:** history, memories, and speech recognition stay on your machine.
- **Adaptive, not reckless:** NEXUS observes patterns and proposes improvements; it does not silently execute suggestions.
- **Composable:** a CLI, shell integration, and a local JSON-RPC runtime expose the same capabilities.
- **Auditable:** persistent data is stored in SQLite and can be inspected or paused.
- **Incremental:** core workflows do not require a cloud account or an always-running LLM.

## Features

| Area | What works today |
| --- | --- |
| Terminal | Rust CLI, Zsh prompt integration, command completion |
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
- Zsh (optional, for shell integration)
- curl and gzip (model installation)
- ffmpeg (transcribing audio files)
- alsa-utils / arecord (microphone recording)

On Ubuntu:

~~~bash
sudo apt update
sudo apt install -y build-essential curl gzip ffmpeg alsa-utils zsh
~~~

### Build and install

~~~bash
git clone https://github.com/milad014/nexus-shell.git
cd nexus-shell
cargo fmt --check
cargo test --locked
cargo build --release --locked
install -Dm755 target/release/nx "$HOME/.local/bin/nx"
~~~

Ensure $HOME/.local/bin is on your PATH.

### Try NEXUS

~~~bash
nx doctor
nx system inspect
nx project analyze
nx memory status
nx daemon start
nx agent status
~~~

To enable the Zsh integration, add this line to ~/.zshrc:

~~~zsh
source "$HOME/Projects/nexus-shell/shell/zsh/nexus.zsh"
~~~

Adjust the path if you cloned the repository elsewhere. Start a new interactive Zsh session afterwards.

## Offline speech-to-text

NEXUS integrates [TinyASR](https://github.com/dkaraush/tinyasr), a compact multilingual recognizer. The first model pack currently supported by the NEXUS command interface is Persian (fa).

Install the model once:

~~~bash
nx speech install --pack fa
nx speech status
~~~

Record from the default microphone for eight seconds:

~~~bash
nx listen
nx listen --duration 15 --language fa
~~~

Transcribe an existing audio file:

~~~bash
nx transcribe ./meeting.wav --language fa
nx transcribe ./voice-note.mp3 --language fa --json
~~~

The recognizer expects 16 kHz mono audio. NEXUS uses FFmpeg to decode and resample audio files, and ALSA to capture microphone audio. Recognition runs locally. The model is downloaded on first installation; transcription does not call a remote service.

Audio is processed in memory and is not added to the command-memory database. Transcripts are printed to the terminal; NEXUS does not save them unless you explicitly redirect the output yourself.

See [Speech-to-text guide](docs/speech-to-text.md) for model provenance, commands, audio flow, and troubleshooting.

## Adaptive memory

The shell integration records a limited command event:
- command text (after secret-pattern filtering)
- working directory
- exit code
- timestamp

It does not capture terminal output, environment variables, file contents, microphone audio, or general shell history files.

~~~bash
nx memory status
nx memory pause
nx memory resume
nx memory add --kind note --title "Build fix" --content "The fix that worked..."
nx recall "cargo build"
nx why last
nx insights
nx feedback last --correct --note "This suggestion helped"
nx feedback last --wrong --note "This suggestion was not relevant"
~~~

Memory lives at ~/.local/share/nexus/memory.db. The database directory is private to the current user (0700); the database file is 0600.

## Agent Runtime

~~~bash
nx daemon start
nx daemon status
nx agent list
nx daemon stop
~~~

The runtime uses JSON-RPC 2.0 over a local Unix socket. Implemented methods include system.ping, agent.list, memory.stats, memory.recall, memory.insights, memory.add, and system.shutdown.

The runtime currently provides the transport and shared-memory boundary. It does not yet supervise or spawn independent agent processes, and it does not expose arbitrary shell execution.

## Architecture

~~~text
                 ┌──────────────────────────────┐
                 │          User / Shell        │
                 └──────────────┬───────────────┘
                                │
                 ┌──────────────▼───────────────┐
                 │          nx CLI              │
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
- [System architecture](docs/architecture/system-overview.md)
- [Local adaptive memory decision](docs/architecture/0002-local-adaptive-memory.md)
- [Agent protocol](docs/protocols/agent-contract.md)
- [Privacy and security](docs/privacy-and-security.md)

## Development

~~~bash
cargo fmt --check
cargo test --locked
cargo build --release --locked
zsh -n shell/zsh/nexus.zsh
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

## Third-party components and licenses

NEXUS-authored code is licensed under the MIT License.

- [TinyASR](https://github.com/dkaraush/tinyasr): Apache License 2.0; source is vendored under vendor/tinyasr at the revision documented in that directory.
- TinyASR Persian model and Silero VAD model: distributed by [TelegramMessenger/TinyASR](https://huggingface.co/TelegramMessenger/TinyASR); see [third-party notices](THIRD_PARTY_NOTICES.md).
- FFmpeg, ALSA utilities, Rust crates, and other system tools are external dependencies and are not bundled by NEXUS.

## Contributing

Issues and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) before submitting changes and [SECURITY.md](SECURITY.md) to report a vulnerability.

## License

MIT for NEXUS-authored code. Third-party components retain their own licenses; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
