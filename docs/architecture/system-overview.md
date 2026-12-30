# NEXUS system architecture

## Goals

NEXUS is a local-first developer environment with a small core and independently evolvable capabilities. It should be useful without a cloud model, preserve the user's existing shell, and provide stable interfaces for future agents.

## Current components

### CLI

The nx binary is the user-facing entry point. It handles diagnostics, project inspection, memory operations, speech-to-text, and Agent Runtime lifecycle commands.

### Zsh integration

The Zsh integration adds a prompt and command lifecycle hooks. It records command text, current directory, and exit status through the CLI. It does not replace Zsh or Oh My Zsh.

### Adaptive memory

SQLite is the durable local store. Current data includes command events, manually saved memories, suggestions, and feedback. The first retrieval implementation uses deterministic SQL/FTS-based matching and historical exact-command lookup.

### Speech pipeline

Speech recognition is an isolated capability. The CLI obtains audio from ALSA or FFmpeg, normalizes it to 16 kHz mono PCM, and feeds chunks into the TinyASR transcription API. The result is returned to stdout or as JSON. Speech data is not automatically ingested into adaptive memory.

### Agent Runtime

The runtime is a separate process reached through a per-user Unix domain socket. It uses newline-delimited JSON-RPC 2.0. Socket and runtime directory permissions are restricted to the current user.

## Data flow

~~~text
Zsh hooks ──> nx memory record ──> SQLite
                                     ▲
CLI recall / insights ───────────────┤
                                     │
Agent Runtime ── JSON-RPC ───────────┘

Microphone ──> ALSA ──┐
                      ├─> PCM 16 kHz mono ─> TinyASR ─> transcript
Audio file ─> FFmpeg ─┘
~~~

## Trust boundaries

- Shell capture is opt-out through nx memory pause, and secret-pattern filtering is applied before persistence.
- Speech recognition is local; audio is not sent to an external service.
- The runtime exposes named methods, not arbitrary command execution.
- Suggestions are advisory and are never automatically executed.
- Destructive operations and future automation must require explicit approval.

## Deliberate non-goals for the current release

- No mandatory cloud account or telemetry.
- No automatic execution of learned commands.
- No autonomous agent spawning.
- No LLM reasoning loop.
- No semantic vector database yet.
- No automatic retention of microphone recordings or transcripts.

## Planned extension points

1. Memory service API for CLI, runtime, and MCP adapters.
2. Retrieval interface supporting lexical and semantic ranking.
3. Provider abstraction for local and remote reasoning engines.
4. Recipe engine with preconditions, approvals, and verification steps.
5. Agent lifecycle manager with isolated workspaces and resource limits.
