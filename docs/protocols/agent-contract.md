# NEXUS Agent Contract (draft v0)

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
        "runtime": "nexus-cli"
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

MCP exposes approved NEXUS tools to compatible clients. ACP integration provides a bridge to compatible coding agents. Neither adapter may bypass the same runtime permission checks.


## Implemented runtime methods (v0.2.0)

All methods below use the local per-user Unix socket and JSON-RPC 2.0.

- `system.ping`: runtime health.
- `agent.list`: registered agent list (currently empty; process supervision is not implemented).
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

These methods let local agents use the same memory store as the CLI. They do not expose arbitrary shell execution. MCP and ACP adapters are not yet implemented.
