# ADR 0001: Keep the Agent Runtime independent from the interactive shell

- Status: Accepted
- Date: 2026-12-31

## Context

MILI must support long-running and concurrent agents without coupling their lifecycle to a terminal window or an interactive Zsh process. A shell exit, terminal crash, or prompt reload must not terminate an agent session.

## Decision

The Agent Runtime is a separate per-user process managed independently from Zsh.

- The initial transport is a Unix domain socket under the user's runtime directory.
- The local API uses JSON-RPC 2.0 with newline-delimited JSON frames.
- The CLI is a client of the runtime; it is not the runtime itself.
- MCP and ACP are protocol adapters at the boundary, not dependencies of the core scheduler.
- Agent sessions have explicit IDs, lifecycle states, workspace roots, and audit events.
- The first service runs as the logged-in user. No root daemon or privileged helper is required.

## Security invariants

1. No shell-string execution for agent process launch; use executable plus argv.
2. Workspace access is deny-by-default and path-canonicalized.
3. Network, secrets, and process capabilities require explicit grants.
4. Destructive or privileged operations require an approval policy.
5. Every tool invocation and lifecycle transition is auditable.
6. Output is bounded and sessions have configurable timeouts.
7. A stop-all control is always available to the user.

## Consequences

The runtime can survive shell restarts and can serve multiple clients. It adds a local IPC boundary and therefore requires socket ownership and permissions, request validation, and protocol versioning.


## Implementation status (2026-12-31)

The first process-supervision slice is implemented: spawn/list/get/stop/stop-all over the per-user JSON-RPC socket, process-group termination, bounded argv, absolute executable validation, canonical workspace validation, and a reduced child environment. This is process lifecycle management, not a security sandbox. Filesystem/network capability enforcement, persistent audit records, and restart recovery remain open.
