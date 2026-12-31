# MILI Agent Orchestrator

- Status: Initial implementation
- Date: 2026-12-31

The Orchestrator is the bounded control loop between an LLM provider and MILI's local capability registry. It is invoked with `mx agent run --goal ...` and currently runs in the CLI process.

## Execution cycle

1. Validate the goal, provider model identifier, and step budget.
2. Send the goal and a strict JSON action contract to the configured LLM provider.
3. Parse exactly one action: `tool_call` or `final`.
4. Resolve tool calls only through the local allowlist.
5. Append the bounded tool result to the transcript and request the next action.
6. Stop on a final response, an error, or the configured step limit (1-8).
7. Write metadata-only audit events for tool calls, completion, and step-limit termination.

## Initial tool registry

| Tool | Capability |
| --- | --- |
| `memory_recall` | Semantic memory lookup with lexical fallback |
| `memory_save` | Save a bounded explicit memory |

There is no generic command, shell, filesystem, HTTP, or arbitrary MCP dispatch tool. Unknown tool names are rejected. Tool results are bounded before being added to the next model request. The goal is limited to 8 KiB and tool output to 16 KiB.

## CLI

```sh
mx agent run --goal "Find what I previously decided about the project architecture"
ollama pull qwen2.5-coder:1.5b
mx agent run --goal "Summarize my Rust ownership notes" --provider ollama --model qwen2.5-coder:1.5b --max-steps 6
MILI_AGENT_MODEL=qwen2.5-coder:1.5b mx agent run --goal "..."
```

Defaults: Ollama provider and six steps. A model must be supplied with `--model` or `MILI_AGENT_MODEL`; MILI deliberately does not select an arbitrary installed model because base/completion-only and vision models may not follow the action contract. The maximum supported step budget is eight.

## Current limitations and next work

- This first iteration uses a JSON action contract over ordinary chat completions; native provider tool/function calling is not implemented.
- Runs are synchronous and do not yet persist resumable orchestration state.
- The tool registry currently contains memory tools only. MCP client connections, sandboxed process execution, file operations, approval/permission requests, and multi-agent delegation are future work.
- The model's JSON response is untrusted input. The allowlist and argument validation are mandatory security boundaries, not prompt-based assurances.
