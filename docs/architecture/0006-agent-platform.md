# MILI Agent Platform

- Status: Implemented baseline
- Date: 2026-12-31

This document describes the agent and model integration layer added alongside MILI Shell 1.0. The shell remains stable; the agent platform is an experimental 1.x capability and does not change the shell compatibility contract.

## 1. LLM provider layer

The provider boundary is implemented in src/llm.rs.

| Provider | Chat | Model discovery | Embeddings |
| --- | --- | --- | --- |
| Ollama | /api/chat | /api/tags | /api/embed |
| OpenAI-compatible | /chat/completions | /models | Not implemented |

Configuration:

- MILI_OLLAMA_URL: defaults to http://127.0.0.1:11434.
- MILI_OPENAI_BASE_URL: defaults to https://api.openai.com/v1.
- MILI_OPENAI_API_KEY: bearer token for the OpenAI-compatible provider. Credentials are read from the environment, never CLI arguments.
- MILI_ACP_PROVIDER and MILI_ACP_MODEL: defaults for new ACP sessions.
- MILI_EMBED_MODEL: Ollama embedding model; defaults to nomic-embed-text.

Examples:

    mx llm models --provider ollama
    mx llm chat --provider ollama --model qwen2.5-coder:1.5b-base --prompt "Explain ownership"
    MILI_OPENAI_BASE_URL=https://api.openai.com/v1 MILI_OPENAI_API_KEY="$OPENAI_API_KEY" mx llm chat --provider openai --model gpt-4.1-mini --prompt "Explain ownership"

The OpenAI-compatible integration uses the Chat Completions API. It does not yet implement Responses API, tool calling, image input, or streaming tokens. Requests have connection and total-time limits, and ACP prompts can cancel an in-flight curl request.

## 2. Agent process I/O

Agent stdout and stderr are redirected to separate persistent files in:

    $XDG_DATA_HOME/nexus/agents/<agent-id>.stdout.log
    $XDG_DATA_HOME/nexus/agents/<agent-id>.stderr.log

The fallback data directory is ~/.local/share/nexus/agents. The directory is mode 0700. The runtime exposes a bounded tail through agent.logs; the CLI can follow appended output:

    mx agent list
    mx agent logs <agent-id> stdout
    mx agent logs <agent-id> stderr
    mx agent logs <agent-id> stdout --follow

The follow operation refreshes process state while polling, so it exits when the process reaches a terminal state.

## 3. Persistent process sessions

The agent_sessions table in memory.db stores the agent ID, executable, workspace, PID/process-group ID, log paths, state, start time, and exit code.

At Runtime startup, active records are rehydrated. If the original child handle no longer exists but its process group is alive, the session is reported as orphaned and can still be stopped. If the process group no longer exists, it transitions to interrupted.

A normal mx daemon stop is a graceful shutdown and stops active agents. Recovery applies to unexpected Runtime termination (crash, kill, or host interruption), not an intentional stop-all request.

    mx daemon start
    mx agent sessions
    mx agent list
    mx agent stop <agent-id>

## 4. Security sandbox

Agent launch is fail-closed and requires bubblewrap (bwrap) and prlimit from util-linux. The executable must be an absolute, canonical executable file. The workspace must be an existing canonical directory; shell-string evaluation is not used.

The current sandbox:

- Mounts the host filesystem read-only.
- Rebinds only the selected workspace as writable.
- Hides user homes, temporary directories, runtime state, removable mounts, and media mounts behind private temporary filesystems.
- Uses separate network, PID, IPC, and UTS namespaces.
- Drops Linux capabilities.
- Applies process resource limits: 4 GiB address space, 600 seconds CPU time, 256 open files, 256 MiB per output file, and no core dumps.
- Clears inherited environment variables and passes only a minimal PATH.
- Captures stdout and stderr outside the workspace with private directory permissions.

This is a per-process namespace and rlimit sandbox, not a VM or a complete kernel security boundary. It does not currently use cgroups, seccomp profiles, Landlock, or a privileged policy broker. A compromised kernel or vulnerable host service is outside this isolation model. Secrets and host network access are not granted to agents.

## 5. Audit log

The audit_log table is stored in the same private SQLite database. Each event includes a timestamp, actor, action, optional resource ID, and structured details.

Current events include:

- Agent spawn, stop, stop-all, and lifecycle state transitions.
- LLM chat provider/model and success outcome (prompt contents are not recorded).
- ACP session creation, prompt metadata, and cancellation.

    mx audit
    mx audit --limit 100

The audit database uses a 0700 parent directory, a 0600 database file, SQLite WAL, a busy timeout, and full synchronous commits. Audit records are metadata, not a transcript of all user or model content.

## 6. Semantic memory

Manual memories are still stored as text in SQLite. When the configured Ollama embedding model is available, MILI also stores a float vector and its model/dimension metadata in memory_embeddings.

    ollama pull nomic-embed-text
    mx memory add --kind note --title "Rust ownership" --content "Ownership and borrowing prevent data races."
    mx memory semantic "How does Rust prevent data races?"

The query vector and stored vectors are compared with cosine similarity. Up to 1,000 indexed memories are ranked and the top ten are returned. Older memories without vectors are batch-backfilled on semantic search. If the embedding model is unavailable, a new memory is still saved as text with saved_without_embedding; semantic search requires the embedding model to be available.

Embeddings are generated locally through Ollama. OpenAI-compatible embeddings are not implemented.

## 7. ACP adapter

The adapter is launched as a stdio process:

    mx acp serve

It negotiates ACP protocol version 1 (and selects v1 when a client offers a newer compatible major version), using JSON-RPC 2.0 messages. The baseline implementation supports:

- initialize
- session/new
- session/load with history replay through session/update
- session/prompt
- session/cancel
- ping

Session metadata and conversation history are persisted in acp_sessions. Prompt cancellation is propagated to the provider request and terminates the in-flight curl process.

This adapter is currently a text-only conversational ACP agent. It does not yet expose terminal/file tools, MCP server connections, image/audio content, permission requests, or autonomous code-editing workflows. It should not be described as a full coding agent until those capabilities are implemented.

## Verification

The implementation is covered by unit and integration tests for:

- Ollama embedding generation and semantic ranking (manual local integration check).
- OpenAI-compatible request routing and bearer-token handling.
- Agent stdout/stderr capture and live follow.
- Filesystem write denial and network namespace isolation.
- Session restoration after an unexpected Runtime restart.
- Audit event persistence.
- ACP negotiation, session history replay, and in-flight cancellation.
