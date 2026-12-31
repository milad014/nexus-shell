# MILI Tool, Permission and Multi-Agent Orchestration

- Status: Initial integrated implementation
- Date: 2026-12-31

## Dynamic tool registry and external MCP

At the beginning of an orchestration run, MILI reads `mcp-servers.toml` from `MILI_CONFIG_HOME`, `XDG_CONFIG_HOME/mili`, or `~/.config/mili`. Each enabled server has an absolute executable path and an argument array. The process is started directly without a shell. MILI negotiates MCP `2025-06-18`, sends `notifications/initialized`, calls `tools/list`, and namespaces tools as `mcp.<server>.<tool>`. Calls use a fresh stdio process and a 20-second process budget. The model never chooses a process command or executable.

Example:

```toml
[servers.local]
command = "/home/me/.local/bin/mx"
args = ["mcp", "serve"]
enabled = true
```

Run `mx mcp tools` to discover the configured tools. External MCP calls require one-time approval.

## Permissions

`permission_requests` stores every decision in the local SQLite database. Shell execution, workspace writes, sensitive file reads, and external MCP tool calls prompt on an interactive terminal. Non-interactive calls are denied. Approvals are one-time; there is no blanket or persistent auto-approval. Decisions are also written to the audit log.

## Workspace and sandbox

Workspace paths are relative to the canonical workspace root. Traversal and symlink escapes are rejected. Text reads are capped at 64 KiB; writes are capped at 64 KiB and require approval. Reads of credential-like paths (such as `.env*`, `.ssh`, `.aws`, `*.pem`, `*.key`) also require approval.

Shell execution reuses the existing Agent Runtime Bubblewrap sandbox: host filesystem is read-only, only the selected workspace is writable, network and other namespaces are isolated, and existing process/resource limits apply. Each command requires a fresh approval and has a 30-second execution budget.

## Specialist agents

The orchestrator can delegate a bounded task to independent `researcher`, `architect`, `coder`, or `reviewer` role prompts. Delegates use the configured LLM provider and return a bounded text result to the parent. They do not receive independent shell or MCP permissions; tool execution remains centralized in the parent orchestrator.

## Durable orchestration

`orchestration_runs` stores run ID, goal, provider, model, workspace, status, transcript, step count and timestamps in the existing local SQLite database. The transcript is persisted before tool execution and after each result. Use `mx agent runs` to find runs and `mx agent resume RUN_ID` to continue a run after a restart. A pending tool call is recorded before execution; after an abrupt crash, the model is instructed to reconcile its outcome rather than blindly repeat it.

## Important limitations

- MCP support is stdio transport only; HTTP/SSE transports, OAuth handshakes, resource subscriptions and server notifications are not implemented.
- External server environment-variable injection and per-server credential vault integration are not implemented.
- Specialist delegates are bounded role-specific LLM calls, not independently long-lived processes with their own memory and tool sessions.
- Permission decisions are per-operation; a policy editor and approval UI are future work.
- Filesystem support is limited to safe list/read/write operations; rename, delete and binary file editing are not exposed to the model.
- Audit writes remain best-effort in the existing audit subsystem.
