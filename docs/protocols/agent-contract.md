# MILI Agent Contract

Status: v1 baseline, evolving with backward-compatible additions.

## CLI contract

Commands that support --json return one JSON envelope:

    {
      "success": true,
      "data": {},
      "error": null,
      "metadata": {
        "version": "1.0.0",
        "runtime": "mili-cli"
      }
    }

- stdout contains exactly one JSON document in JSON mode.
- diagnostics belong on stderr.
- exit code 0 means success; non-zero means failure.
- fields may be added in a backward-compatible minor release; existing field meanings remain stable.

## Runtime transport

- Per-user Unix domain socket.
- JSON-RPC 2.0 with newline-delimited JSON.
- Socket directory mode 0700 and socket mode 0600.
- Agent process launch accepts an absolute executable and a separate argv array; it never evaluates a shell command string.

## Implemented Runtime methods

- system.ping: Runtime health.
- system.shutdown: graceful shutdown and stop-all of managed processes.
- agent.list: process records and current lifecycle state.
- agent.spawn: launch a sandboxed process.
- agent.get: inspect one process.
- agent.stop: terminate one process group.
- agent.stopAll: terminate active process groups.
- agent.logs: bounded stdout/stderr tail.
- agent.sessions: list persisted process-session records.
- audit.list: query the durable audit log.
- memory.stats: local memory counters.
- memory.recall: lexical/event memory retrieval.
- memory.insights: deterministic suggestions.
- memory.add: store a text memory.

## Agent spawn contract

    {
      "jsonrpc": "2.0",
      "id": "request-1",
      "method": "agent.spawn",
      "params": {
        "name": "worker",
        "workspace": "/home/user/Projects/sample",
        "executable": "/usr/bin/python3",
        "args": ["-c", "print('hello')"]
      }
    }

Validation and execution rules:

- Name is restricted to ASCII letters, digits, dash, and underscore.
- Workspace must be an existing canonical absolute directory and cannot be the filesystem root.
- Executable must be an existing canonical executable file with an absolute path.
- Argument count and sizes are bounded.
- Agent is launched through prlimit and Bubblewrap.
- Host filesystem is read-only; only workspace is writable.
- Network, PID, IPC, and UTS namespaces are isolated; Linux capabilities are dropped.
- Resource limits are applied before the sandbox starts.
- Inherited environment variables are cleared. Only a minimal PATH is passed.
- stdout and stderr are stored in separate private log files.

## Lifecycle states

- running
- orphaned: Runtime restarted unexpectedly but process group is still alive.
- interrupted: process group no longer exists after a Runtime restart.
- succeeded
- failed
- cancelled

A graceful Runtime shutdown stops all active agents. Unexpected Runtime termination allows surviving process groups to be rehydrated on the next start.

## Persistent data and audit

The shared SQLite database is stored at $XDG_DATA_HOME/nexus/memory.db or ~/.local/share/nexus/memory.db.

- agent_sessions stores process/session metadata.
- audit_log stores lifecycle transitions and selected provider/ACP activity metadata.
- acp_sessions stores ACP conversation metadata and history.
- memory_embeddings stores Ollama vectors and model/dimension metadata.

The parent directory is mode 0700 and the database file is mode 0600. Audit entries intentionally exclude full prompts and provider secrets.

## LLM provider contract

Supported chat providers:

- ollama: /api/tags and /api/chat; embeddings through /api/embed.
- openai-compatible: /models and /chat/completions.

Configuration uses MILI_OLLAMA_URL, MILI_OPENAI_BASE_URL, and MILI_OPENAI_API_KEY. Credentials are never accepted as CLI arguments. OpenAI-compatible embeddings, Responses API, image input, and streaming token responses are not implemented.

## ACP adapter

Run with mx acp serve over stdio. The adapter negotiates ACP v1 and implements:

- initialize
- session/new
- session/load with transcript replay
- session/prompt
- session/cancel
- ping

Sessions and conversation history are persisted in acp_sessions. Prompt cancellation terminates the in-flight provider request.

The adapter currently accepts text content only and does not expose terminal/file tools, MCP server connections, permission requests, or autonomous code editing. The ACP adapter is a conversational endpoint, not a full coding agent.

## MCP adapter

Run with mx mcp serve over stdio. The MCP adapter exposes only explicit local-memory tools:

- memory_status
- memory_recall
- memory_insights
- memory_add

It does not expose arbitrary shell execution, filesystem access, network access, secrets, or agent spawning.

## Security boundary and known limits

The process sandbox is a Linux namespace and rlimit boundary. It is not a VM and does not currently add cgroups, seccomp profiles, Landlock, or a privileged policy broker. The implementation should be treated as defense-in-depth rather than a complete kernel security boundary.

ACP has no tool execution surface today. A future tool-calling agent must use the same workspace and permission checks; protocol input alone is never authorization.
