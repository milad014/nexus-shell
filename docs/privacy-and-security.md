# Privacy and security

MILI is designed for local-first operation, but local software still needs explicit security boundaries.

## Stored command history

The shell hook records command text, working directory, exit code, and timestamp. It applies heuristic filtering to commands containing common credential patterns.

This filter is a safety measure, not a formal secret-detection guarantee. Do not type passwords, API tokens, private keys, or other secrets directly into shell commands. Prefer a secret manager, protected environment file, or interactive prompt.

MILI does not ingest terminal output, environment-variable values, project file contents, or the user's shell history files.

## Pause and resume

~~~bash
mx memory pause
mx memory status
mx memory resume
~~~

Pausing disables new command-event capture. It does not delete events already stored.

## Local database permissions

The memory database is stored under XDG_DATA_HOME/nexus or ~/.local/share/nexus. MILI creates the directory with mode 0700 and the SQLite database with mode 0600.

## Speech data

- Speech recognition runs locally through TinyASR.
- The model pack is downloaded from Hugging Face during installation.
- Audio is not uploaded during inference.
- Raw microphone audio is not written to disk by MILI.
- Transcripts are not automatically added to the memory database.

## Agent Runtime and sandbox

The runtime listens on a Unix domain socket in a per-user runtime/cache directory. The directory is mode 0700 and the socket is mode 0600. Managed Agent processes run through Bubblewrap and prlimit: the host filesystem is read-only, only the selected workspace is writable, network/PID/IPC/UTS namespaces are isolated, Linux capabilities are dropped, and resource limits are applied. Agent stdout and stderr are stored separately in a private 0700 directory.

This is a Linux namespace and rlimit boundary, not a VM or complete kernel security boundary. MILI does not currently use cgroups, seccomp profiles, or Landlock for this Agent Runtime. Do not provide secrets to an Agent; inherited environment variables are cleared and no secret grant mechanism exists.

## LLM providers and audit

Ollama is local by default. OpenAI-compatible requests use MILI_OPENAI_BASE_URL and MILI_OPENAI_API_KEY. The API key is read from the environment and is not accepted as a CLI argument. Agent processes do not inherit the host environment.

The audit log stores lifecycle transitions and metadata such as provider/model identifiers. It intentionally does not store full prompts or model responses. ACP sessions store text conversation history in the local SQLite database, so treat the database as private user data.

## Public repository hygiene

Before publishing changes:
- Never commit .env files, API tokens, private keys, database files, logs, audio recordings, downloaded models, or personal project data.
- Review git diff --cached before every commit.
- Keep generated build output and local runtime state out of version control.
- Report security issues privately as described in SECURITY.md.

## Known limitations

- Secret filtering is heuristic and may miss novel credential formats.
- The current shell hook stores the command string after filtering; use mx memory pause before running commands containing sensitive arguments.
- MILI is early-stage software and has not undergone an independent security audit.
- The ACP adapter is text-only and does not expose file/terminal tools or autonomous code editing.
- OpenAI-compatible provider requests leave the machine and are subject to the configured provider's data policies.
