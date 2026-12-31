# MILI Agent Contract (draft v0)

## Goals

Provide stable, machine-readable interfaces for humans, scripts, and agents. Human-oriented terminal output is presentation only; automation must use JSON.

## CLI contract

Every command that supports --json returns this envelope:

    {
      "success": true,
      "data": {},
      "error": null,
      "metadata": {
        "version": "0.3.0",
        "runtime": "mili-cli"
      }
    }

- stdout contains exactly one JSON document in JSON mode.
- diagnostics belong on stderr.
- exit code 0 means success; non-zero means failure.
- fields may be added in a backward-compatible minor release; existing field meanings are stable.

## Agent Runtime transport

- Unix domain socket, per-user only.
- JSON-RPC 2.0 request/response semantics.
- One JSON object per line.
- Protocol methods are namespaced: system.*, agent.*, session.*, tools.*.
- Notifications use JSON-RPC notifications and do not expect a response.

## Initial method candidates

- system.ping
- system.info
- agent.list
- agent.spawn
- agent.get
- agent.stop
- agent.stopAll
- session.events
- tools.list
- tools.call

## Spawn request shape (draft)

    {
      "jsonrpc": "2.0",
      "id": "request-1",
      "method": "agent.spawn",
      "params": {
        "name": "coder",
        "workspace": "/home/user/Projects/sample",
        "executable": "codex",
        "args": ["--full-auto"],
        "capabilities": {
          "filesystem": ["workspace"],
          "network": false,
          "secrets": []
        }
      }
    }

The runtime must validate the executable, arguments, workspace, and requested capabilities before launch. A request is not authorization by itself.

## Lifecycle states

- queued
- starting
- running
- stopping
- succeeded
- failed
- cancelled

## Protocol adapters

MCP exposes approved MILI tools to compatible clients. ACP integration provides a bridge to compatible coding agents. Neither adapter may bypass the same runtime permission checks.


## Implemented runtime methods (v0.2.0)

All methods below use the local per-user Unix socket and JSON-RPC 2.0.

- `system.ping`: runtime health.
- `agent.list`: list registered agent processes and lifecycle state.
- `agent.spawn`: start a process using an absolute executable path and an argv array.
- `agent.get`: retrieve one registered process by ID.
- `agent.stop`: terminate one process group.
- `agent.stopAll`: terminate every running managed process.
- `memory.stats`: local memory counters and enabled state.
- `memory.recall`: search command events and stored memories. Requires `params.query`.
- `memory.insights`: analyze repeated command patterns and return pending suggestions.
- `memory.add`: add a memory with `params.kind`, `params.title`, and `params.content`.
- `system.shutdown`: gracefully stop the runtime.

Example memory lookup:

    {
      "jsonrpc": "2.0",
      "id": "agent-memory-1",
      "method": "memory.recall",
      "params": { "query": "cargo build" }
    }

These methods let local agents use the same memory store as the CLI. Agent launch never evaluates a shell command string: the executable and arguments are passed separately. The executable must be an absolute executable file, the workspace must resolve to an existing directory, and arguments are bounded. The child receives only a small allowlist of environment variables.

The workspace is a working directory, not a filesystem sandbox. Child processes retain the operating-system permissions of the logged-in user. Network isolation, explicit capability grants, durable process recovery, and persistent audit logs are not implemented. The MCP stdio adapter is documented below; the ACP adapter is not yet implemented.


## MCP adapter (v0.1)

The stdio adapter is started with `mx mcp serve` and implements MCP protocol version `2025-06-18`:

- `initialize`, `notifications/initialized`, and `ping`.
- `tools/list` advertises the four local-memory tools.
- `tools/call` dispatches only to those explicit memory operations.
- JSON-RPC notifications do not receive responses.
- Parse errors and unknown methods return JSON-RPC errors.
- Tool errors use MCP `isError: true` results.

The adapter intentionally does not expose shell execution, arbitrary filesystem operations, network access, secrets, or agent spawning. A future capability system must be implemented and audited before expanding this tool surface.
