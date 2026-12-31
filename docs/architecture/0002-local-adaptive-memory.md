# ADR 0002: Local adaptive memory

- Status: Accepted
- Date: 2026-12-31

## Context

MILI should learn from the developer's local workflow, retrieve previous solutions, and make useful suggestions without depending on a remote account or a running language model.

## Decision

Use SQLite as the first durable local store. The database lives under `$XDG_DATA_HOME/nexus/memory.db`, falling back to `~/.local/share/nexus/memory.db`.

The first implementation stores:
- Episodic command events: command text, working directory, exit code, timestamp, category.
- Semantic memories: manually saved notes and feedback-validated suggestions.
- Suggestions: stable fingerprint, evidence, pending/accepted/rejected state.
- Feedback: user rating and optional note.

The interactive Zsh integration records command text, current directory, and exit code after each command. It does not capture terminal output, environment values, or file contents. Commands matching common secret patterns are skipped. Capture can be paused and resumed.

## Adaptive loop (initial version)

1. Observe command events.
2. Detect repeated command patterns and failed commands.
3. Retrieve previous exact successful commands from the same working directory.
4. Create a persistent shortcut suggestion after five successful uses of the same command in the same working directory; surface it from the next prompt.
5. Ask for explicit feedback.
6. Promote accepted suggestions to higher-confidence semantic memories; retain rejected status to avoid repeating the same suggestion.

## Constraints

- No automatic command execution.
- No shell configuration changes from suggestions.
- No remote memory provider.
- Semantic retrieval is optional and depends on a locally installed Ollama embedding model.
- Suggestions are deterministic heuristics and must be labeled as such.

## Consequences

The system remains usable without a model. When Ollama and the configured embedding model are available, MILI stores vectors in SQLite and ranks semantic matches with cosine similarity. SQLite schema changes must remain backward-compatible.
