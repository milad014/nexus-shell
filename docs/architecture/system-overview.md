# MILI system architecture

## Goals

MILI is a local-first developer environment with a small core and independently evolvable capabilities. It should be useful without a cloud model, preserve the user's existing shell, and provide stable interfaces for future agents.

## Current components

### CLI

The mx binary is the user-facing entry point. It handles diagnostics, project inspection, memory operations, speech-to-text, and Agent Runtime lifecycle commands.

### Zsh integration

The Zsh integration adds a prompt and command lifecycle hooks. It records command text, current directory, and exit status through the CLI. It does not replace Zsh or Oh My Zsh.

### Adaptive and semantic memory

SQLite is the durable local store for command events, manually saved memories, suggestions, feedback, embeddings, ACP sessions, agent process sessions, and audit events. Lexical lookup remains available without a model; semantic retrieval uses Ollama embeddings and cosine similarity.

### Speech pipeline

Speech recognition is an isolated capability. The CLI obtains audio from ALSA or FFmpeg, normalizes it to 16 kHz mono PCM, and feeds chunks into the TinyASR transcription API. The result is returned to stdout or as JSON. Speech data is not automatically ingested into adaptive memory.

### Agent Runtime and provider layer

The runtime is a separate process reached through a per-user Unix domain socket. It uses newline-delimited JSON-RPC 2.0. It supervises processes launched through Bubblewrap and prlimit, persists process/session metadata and output logs, and records lifecycle transitions in SQLite. A provider layer supports Ollama and OpenAI-compatible Chat Completions. A separate stdio ACP v1 adapter persists text sessions and supports cancellation.

## Data flow

~~~text
Zsh hooks ──> mx memory record ──> SQLite
                                     ▲
CLI recall / insights ───────────────┤
                                     │
Agent Runtime ── JSON-RPC ───────────┘

Microphone ──> ALSA ──┐
                      ├─> PCM 16 kHz mono ─> TinyASR ─> transcript
Audio file ─> FFmpeg ─┘
~~~

## Trust boundaries

- Shell capture is opt-out through mx memory pause, and secret-pattern filtering is applied before persistence.
- Speech recognition is local; audio is not sent to an external service.
- The runtime exposes named methods, not arbitrary command execution.
- Managed Agent processes run with a read-only host root, workspace-only writes, network isolation, private namespaces, dropped capabilities, and rlimit constraints.
- Provider credentials are read from environment variables and are not inherited by sandboxed Agents.
- Audit records contain activity metadata, not full prompt transcripts.
- Suggestions are advisory and are never automatically executed.
- Destructive operations and future automation must require explicit approval.

## Current limits

- No mandatory cloud account or telemetry.
- No automatic execution of learned commands.
- No full autonomous coding-agent loop or tool-calling orchestration.
- No cgroup, seccomp, or Landlock sandbox policy yet.
- ACP currently supports text conversations, not terminal/file tools or MCP server bridging.
- No automatic retention of microphone recordings or transcripts.

## Planned extension points

1. Tool-calling and permission-gated agent execution.
2. MCP server connections from ACP sessions.
3. Cgroup/seccomp/Landlock policies and stronger sandbox profiles.
4. OpenAI-compatible embeddings and streaming provider responses.
5. ACP terminal/file operations and richer content types.
6. Recipe engine with preconditions, approvals, and verification steps.
