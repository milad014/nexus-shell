# Privacy and security

NEXUS is designed for local-first operation, but local software still needs explicit security boundaries.

## Stored command history

The shell hook records command text, working directory, exit code, and timestamp. It applies heuristic filtering to commands containing common credential patterns.

This filter is a safety measure, not a formal secret-detection guarantee. Do not type passwords, API tokens, private keys, or other secrets directly into shell commands. Prefer a secret manager, protected environment file, or interactive prompt.

NEXUS does not ingest terminal output, environment-variable values, project file contents, or the user's shell history files.

## Pause and resume

~~~bash
nx memory pause
nx memory status
nx memory resume
~~~

Pausing disables new command-event capture. It does not delete events already stored.

## Local database permissions

The memory database is stored under XDG_DATA_HOME/nexus or ~/.local/share/nexus. NEXUS creates the directory with mode 0700 and the SQLite database with mode 0600.

## Speech data

- Speech recognition runs locally through TinyASR.
- The model pack is downloaded from Hugging Face during installation.
- Audio is not uploaded during inference.
- Raw microphone audio is not written to disk by NEXUS.
- Transcripts are not automatically added to the memory database.

## Agent Runtime

The runtime listens on a Unix domain socket in a per-user runtime/cache directory. The directory is mode 0700 and the socket is mode 0600. The runtime currently exposes only named JSON-RPC methods.

## Public repository hygiene

Before publishing changes:
- Never commit .env files, API tokens, private keys, database files, logs, audio recordings, downloaded models, or personal project data.
- Review git diff --cached before every commit.
- Keep generated build output and local runtime state out of version control.
- Report security issues privately as described in SECURITY.md.

## Known limitations

- Secret filtering is heuristic and may miss novel credential formats.
- The current shell hook stores the command string after filtering; use nx memory pause before running commands containing sensitive arguments.
- NEXUS is early-stage software and has not undergone an independent security audit.
