# MILI Shell and Terminal Workspace

MILI starts its line-oriented shell when launched without arguments from an interactive terminal. The split-pane terminal workspace is available explicitly with mx ui. Use mx --login to request explicit login mode; a login shell invocation also enters the interactive shell when attached to a TTY.

## Start

~~~bash
mx
mx --login
mx ui
mx shell
mx -c 'printf "%s\\n" "hello from MILI"'
mx run ./scripts/dev.mx
~~~

## Shell language and execution

The Rust shell has a separate lexer, parser, expansion stage, and process executor. Supported features currently include:

- Simple commands and arguments.
- Single quotes, double quotes, and backslash escaping.
- Newline and semicolon command separators.
- Pipelines with |, including the optional set -o pipefail behavior; set +o pipefail restores last-stage status semantics.
- Conditional execution with && and ||.
- if/then/elif/else/fi compound conditionals, including nested and multiline blocks.
- for loops with explicit word lists or implicit function positional arguments: for item in alpha beta; do ...; done and for item; do ...; done.
- while and until loops with condition and body lists, including break and continue.
- Background commands with &.
- Job inspection with jobs -p, jobs -l, jobs -r, and jobs -s; process signaling with kill and job targets such as %1.
- Command resolution with type, type -t, and type -a; command bypasses shell functions/builtins, while builtin explicitly invokes a builtin.
- Process permission mask management with umask, including octal and symbolic output.
- Standard status builtins: true, false, and :.
- Input, output, append, and stderr redirections: <, >, >>, 2>, and `2>&1` (left-to-right ordering for `>file 2>&1` and `2>&1 >file`).
- Here-documents with `<<DELIMITER`; unquoted delimiters enable parameter/command/arithmetic expansion, while quoted delimiters preserve literal content. `<<-` strips leading tabs from body and delimiter lines.
- case/esac selection with alternative patterns and wildcard matching.
- Subshell groups `( ... )` with isolated environment and working-directory changes.
- Brace command groups `{ ...; }` that execute in the current shell context.
- POSIX-style shell functions with positional parameters, return, and shift.
- Pipeline negation with a standalone !, for example ! grep -q needle file.
- Environment expansion: $NAME, braced variable names, `${VAR:-default}`, `${VAR:=default}`, `${VAR:+alternate}`, `${#VAR}`, `${VAR#pattern}`, `${VAR##pattern}`, `${VAR%pattern}`, `${VAR%%pattern}`, $?, and $$.
- Integer arithmetic expansion `$((...))` with variables, parentheses, unary signs, and `+`, `-`, `*`, `/`, `%` operators.
- Unquoted field splitting on whitespace.
- Filename expansion for unquoted *, ?, and bracket patterns.
- Command substitution with $(...) and legacy backtick syntax.
- Leading tilde expansion.
- Assignment prefixes such as NAME=value command.
- Comments beginning with # at a token boundary.
- Startup commands from ~/.config/mili/milirc.
- Login-only startup commands from ~/.config/mili/loginrc, loaded before milirc.
- Login sessions export MILI_LOGIN_SHELL=1 and set SHELL to the running mx executable.
- Script execution with mx run FILE and sourcing with source FILE.

Built-ins include cd, pwd, export, unset, read, clear, history, source, jobs, fg, bg, wait, set, type, kill, command, builtin, umask, true, false, :, break, continue, return, shift, help, and exit. read supports basic whitespace-delimited assignment and -r; full custom-IFS behavior is not implemented.

Useful examples:

~~~bash
set -o pipefail
false | true
printf 'pipeline status: %s\\n' $?

type -a printf
command -v sh
builtin pwd

sleep 30 &
jobs -l
kill -TERM %1
wait %1

umask 027
umask -S
~~~

Foreground pipelines run in their own process groups. MILI temporarily transfers terminal foreground ownership to the pipeline and restores it afterwards. Ctrl+C interrupts the foreground pipeline; Ctrl+Z stops it. Stopped and background jobs can be inspected with jobs and its filters, resumed with bg, brought to the foreground with fg, signaled with kill, or waited for with wait.

## Current shell-language limitations

Install or update the user-local binary with `bash scripts/install.sh`. The installer keeps a timestamped backup and deliberately leaves the account login shell unchanged. Roll back to the newest backup with `bash scripts/rollback.sh`, or select one explicitly with `bash scripts/rollback.sh ~/.local/bin/mx.backup.TIMESTAMP`. The rollback script preserves the currently installed binary before replacing it.

MILI is an incremental shell implementation, not yet a complete POSIX or Bash replacement. Unsupported language features include arrays, process substitution, advanced arithmetic operators and assignment expressions, full POSIX break/continue semantics beyond supported numbered loop levels, and advanced file-descriptor duplication/ordering combinations. The common `$@`/`$*` expansions and basic custom/empty `IFS` behavior are supported; full POSIX field-splitting and globbing corner cases are not. Simple commands and supported built-ins can be used as pipeline stages, with redirections handled by the process executor. Compound AST nodes (if/for/while/case/group/subshell) and shell functions are supported as isolated pipeline stages. Compound stages execute from the parsed AST in child processes, with pipeline stdin/stdout and process-group membership wired by the executor. Compound commands also support trailing input/output/error redirections. Here-document expansion supports the implemented variable, command, and arithmetic expansion forms, not every POSIX quoting/backslash edge case.

MILI can now be launched directly as an interactive shell, but it is not yet ready to replace the account's login shell. Keep Zsh as the account's login shell until the compatibility and security checklist is complete. The 1.0 scope intentionally excludes arrays, process substitution, full POSIX field splitting/globbing, advanced arithmetic, and complete POSIX job-control compatibility; these are not release blockers unless the documented contract changes. See [the 1.0 stability checklist](roadmap/1.0-stability.md).

Login startup order: when invoked as a login shell (argv[0] begins with '-' or with mx --login), MILI starts /bin/sh as a login shell to process /etc/profile and ~/.profile, imports the resulting environment and working directory, sets SHELL to the running mx executable, and exports MILI_LOGIN_SHELL=1. It then evaluates ~/.config/mili/loginrc before the interactive milirc. A login invocation with -c runs the command after loginrc; a non-interactive login invocation without arguments reads a MILI script from stdin. The POSIX profile files run under /bin/sh; Bash- and Zsh-specific profile files such as ~/.bash_profile and ~/.zprofile are not sourced.

## Terminal workspace

The workspace uses a real pseudo-terminal for every pane, with an independent MILI shell process in each pane. A VT100-compatible terminal parser renders ANSI colors, cursor movement, alternate screens, and terminal output. Interactive terminal programs can run inside panes; the workspace does not capture commands into a non-interactive output buffer.

Workspace capabilities:

- Nested split groups: vertical and horizontal layouts can coexist in one workspace.
- Split tree reflows recursively when panes are added or closed.
- Exiting a pane's shell closes that pane; exiting the final pane returns to the parent terminal.
- Independent shell sessions, current directories, environment, and job tables.
- Pane resizing and terminal-size propagation.
- Click-to-focus and keyboard pane switching.
- Per-pane scrollback with mouse wheel or Ctrl+PageUp / Ctrl+PageDown.
- Searchable Command Palette.
- Closing a pane terminates its shell session.
- Each pane uses a real PTY, so interactive programs can use terminal input and terminal control sequences.

### Workspace shortcuts

| Shortcut | Action |
|---|---|
| Ctrl+P | Open Command Palette |
| Ctrl+B | Create a vertical split |
| Ctrl+Shift+B | Create a horizontal split |
| Ctrl+Tab | Switch active pane |
| Ctrl+W | Close active pane |
| Ctrl+Q | Quit workspace |
| Ctrl+Alt+Left / Right | Resize active vertical pane |
| Ctrl+Alt+Up / Down | Resize active horizontal pane |
| Ctrl+PageUp / PageDown | Scroll pane history |
| Mouse click | Focus a pane |
| Mouse wheel | Scroll active pane |
| Tab | Shell completion |
| Up / Down | Shell command history |
| Right | Accept an autosuggestion when available |

The Command Palette includes pane creation, pane switching, close, resize, terminal clearing, project context, HTTP request builder, process and port inspection, workflow listing, plugin marketplace, help, and quit actions. The HTTP request builder opens as a full-screen terminal workbench with separate request and response panes; it does not launch an external GUI.

## Plugin marketplace and external manifests

Built-in plugin state is stored in XDG_CONFIG_HOME/mili/plugins.toml or ~/.config/mili/plugins.toml. External plugin manifests are stored under ~/.config/mili/plugins/.

~~~bash
mx plugin marketplace
mx plugin install history autocomplete autosuggestions syntax-highlighting context-awareness http-client process-manager port-manager workflow-recorder

# Register a GitHub source under a short local alias
mx plugin registry add sample github:OWNER/REPOSITORY
mx plugin registry list
mx plugin install sample

# Or install directly from GitHub, optionally pinning a branch or tag
mx plugin install github:OWNER/REPOSITORY@v1.0.0

# Inspect metadata and requested capabilities
mx plugin info sample-plugin
mx plugin permissions sample-plugin
mx plugin remove sample-plugin
~~~

An external repository must contain a root-level mili-plugin.toml manifest. MILI fetches GitHub sources without checkout or submodules, reads regular Git blobs by object ID, rejects symlinks and submodules, and records the resolved commit. Local source traversal also rejects symlinks. Source staging is bounded to 128 files, 5 MiB per file, and 20 MiB total; no install script or build hook is executed.

Permissions are denied by default. `mx plugin grant ID PERMISSION` asks for interactive confirmation; `mx plugin revoke` removes a grant. Only `filesystem-read`, `filesystem-write`, and `network` are currently grantable. The workspace is not mounted unless explicitly granted, and the home directory cannot be mounted as a workspace. `mx plugin run ID` launches the declared entrypoint in Bubblewrap with isolated namespaces, read-only system/plugin mounts, cleared host environment, resource limits, and a wall-clock timeout. Run `mx plugin sandbox-check` to test the host's Bubblewrap support. This sandbox is a containment layer, not a guarantee that hostile code is harmless; avoid granting sensitive workspace or network access to untrusted publishers. The local registry is user-managed and not a signed marketplace.

Available built-in plugins:

- history — persistent command history and history navigation.
- autocomplete — executable and filesystem path completion with Tab.
- autosuggestions — suggestions from prior commands, accepted with Right.
- syntax-highlighting — live syntax feedback in the command editor.
- context-awareness — detect common project markers and show relevant suggestions.
- http-client — interactive HTTP request builder using curl.
- process-manager — inspect processes and request graceful SIGTERM after confirmation.
- port-manager — inspect listening sockets and request release of a port after confirmation.
- workflow-recorder — record named command sequences and replay them step by step.

See docs/plugin-development.md for the manifest format and installation security model.

Developer tools:

~~~bash
mx context
mx http                    # Open the full-screen HTTP workbench
mx process list
mx process search node
mx process show PID
mx process kill PID
mx ports list
mx ports release PORT
~~~

Process termination and port release require explicit confirmation. Port release uses `ss` to inspect listeners and `lsof` to resolve owning PIDs; install `iproute2` and `lsof` for full functionality. The HTTP workbench requires `curl` and stays inside the current terminal session. Use Left/Right to choose the method, Tab / Shift+Tab to move between fields, Enter to add a line in Headers or Body, F5 or Ctrl+Enter to send, PageUp/PageDown to scroll the response, and Esc to close the workbench.

The built-in catalog remains auditable. External GitHub/local manifest ingestion, bounded source staging, and sandboxed execution are implemented. Only filesystem-read, filesystem-write, and network are independently grantable; process-spawn, shell-execute, and environment-read are not separate enforceable grants. Arbitrary plugin code can still spawn child processes inside the sandbox, bounded by the 32-task cgroup limit; a network grant exposes the host network namespace rather than a per-domain allowlist. The runtime constrains processes with Bubblewrap namespaces and systemd cgroups, but this is not a guarantee against kernel or sandbox vulnerabilities. Signatures, dependency resolution, publisher verification, updates, rollback, and a full host-call API broker remain future work.

## Login-shell migration checklist

The first login-shell runtime milestone is implemented and live-tested, but do not change the account's login shell yet.

Completed:
- Login invocation detection through a leading-dash argv[0] and explicit mx --login.
- Interactive default entry through mx; the split-pane workspace remains available through mx ui.
- POSIX login profile loading through /bin/sh -lc, including /etc/profile, ~/.profile, exported environment, and working-directory changes.
- MILI-specific startup order: ~/.config/mili/loginrc, then ~/.config/mili/milirc for interactive sessions.
- Non-interactive login command execution (-c) and script input through stdin.
- Live PTY checks for interactive entry, login mode, Ctrl+C recovery, Ctrl+Z, jobs, bg, fg, and terminal return.
- Automated coverage for login argv[0], profile environment import, loginrc ordering, and non-TTY guards.

Still required:
1. Broader POSIX/Bash compatibility, especially arrays, here-documents, descriptor duplication, and allowing compound commands in pipelines and conditional lists.
2. A security audit for expansion, command substitution, file redirections, and script execution.
3. Real SSH login and remote-command tests, plus compatibility checks for system tools that invoke the user's shell.
4. Signal and terminal restoration tests for crashes, forced termination, and abnormal child-process exits.
5. A stable install/uninstall path, /etc/shells registration, backup, and tested recovery procedure.
6. A release candidate and user acceptance testing.

MILI is installed as an executable and can be launched with mx, but the account's login shell remains Zsh. No /etc/shells, passwd, or chsh setting has been changed.


## Structured workflows

The original manual recorder remains available with mx workflow record NAME. For a structured workflow, run mx workflow init NAME and edit the generated TOML file. Version 1 supports declared parameters ({{name}}), {{last_exit}}, step conditions (always, success, failure), on_failure stop/continue policy, and --dry-run. Override declared values with --set=KEY=VALUE. Example:

    mx workflow run release-check --dry-run --set=package_manager=npm

mx workflow show NAME and mx workflow list support both structured TOML and legacy .mx files. Workflow files are local plaintext; do not store secrets in them.
