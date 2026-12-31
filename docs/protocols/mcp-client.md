# External MCP Client Configuration

MILI currently supports Model Context Protocol servers over stdio.

1. Create `~/.config/mili/mcp-servers.toml` (or set `MILI_CONFIG_HOME` to the directory containing it).
2. Add a `[servers.NAME]` section with an absolute executable `command`, string-array `args`, and optional `enabled = false`.
3. Run `mx mcp tools` to inspect dynamically discovered tool names.
4. Run `mx agent run --goal ... --model ...`. The orchestrator may call discovered tools; each external call asks for one-time approval.

See `docs/examples/mcp-servers.toml`. Commands are launched directly with argument arrays, never through a shell. Do not configure an MCP server unless you trust its executable and dependencies.
