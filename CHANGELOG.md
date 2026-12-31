# Changelog

## 1.0.0

- Declare MILI Shell 1.0 stable for the documented Linux shell and terminal-workspace feature set.
- Stabilize typed simple/compound pipeline stages, function pipelines, compound trailing redirections, and pipeline process-group behavior.
- Stabilize foreground/background job control (`jobs`, `fg`, `bg`, `kill`, `wait`) with real-PTY regression coverage.
- Define explicit non-goals instead of claiming POSIX/Bash/Zsh compatibility.
- Add tested user-local install rollback, migration notes, malformed-startup recovery, and release verification.
- Upgrade bundled SQLite to the patched 3.54.x source and require RustSec dependency auditing in CI.
- Verify formatting, locked build, tests, Clippy, release build, dependency audit, and rollback on Ubuntu 22.04 and 24.04.

## 0.10.3

- Upgrade bundled SQLite through `rusqlite` 0.41.0 / `libsqlite3-sys` 0.39.1 to include the patched SQLite 3.54.x source after RustSec identified RUSTSEC-2026-0459 in the prior bundled version.
- Grant the CI audit action the Checks permission required to publish its audit result.

## 0.10.2


- Restore default interactive signal dispositions in spawned command and compound-stage children.
- Fix Ctrl+Z job stopping when the interactive line editor has installed signal handlers.
- Add real-PTY acceptance coverage for Ctrl+C, Ctrl+Z, fg, and terminal restoration; cover bg/wait resumption separately.
- Add deterministic malformed-input corpus testing to guard lexer/parser panic safety.
- Add a tested atomic rollback script that restores a selected or newest timestamped binary backup.
- Extend CI with RustSec dependency auditing and Ubuntu 22.04/24.04 build/test coverage.

## 0.10.1

- Remove the legacy duplicate command-vector representation from pipeline ASTs.
- Attach trailing redirections to compound commands and execute them with descriptor restoration.
- Cover redirected compound commands both standalone and as pipeline stages.
- Expand pipeline regression tests for function arguments, case/while stages, repeated multi-stage pipelines, and background execution.

## 0.10.0

- Introduce typed pipeline stages for simple and compound AST nodes.
- Execute if/for/while/case/group/subshell stages directly in child processes with pipeline descriptor wiring and process-group membership.
- Execute shell functions as isolated pipeline stages while preserving the parent shell's function definitions and positional arguments.
- Add parser and integration coverage for compound, multi-stage, and function pipelines.

## 0.9.4

- Refresh the shell guide with pipefail, job-control, command-resolution, umask, and status-builtin usage.
- Clarify the remaining compound-command pipeline limitation and next execution-engine milestone.
- Remove duplicated plugin-permissions documentation.


## 0.9.3

- Add the standard true, false, and colon status builtins.
- Expose the new status builtins through command classification and shell help.
- Add integration coverage for exit-status behavior and builtin introspection.


## 0.9.2

- Add the umask builtin with octal read/set support and symbolic permission output.
- Support umask -p for reusable command output and reject invalid modes.
- Refresh builtin help output to include the new shell controls.
- Add integration coverage for umask state, formatting, and validation.


## 0.9.1

- Add command to bypass shell functions and builtins when executing external commands.
- Support command -v/-V for command classification and command -- for option termination.
- Add builtin to invoke a builtin even when a shell function shadows its name.
- Add integration coverage for function shadowing, builtin dispatch, and command lookup.


## 0.9.0

- Expand jobs with -p process-group output and -l detailed job/PID information.
- Add -r and -s filters for running and stopped jobs, with incompatible-option validation.
- Add integration coverage for job listing modes and filtering.


## 0.8.0

- Add the kill builtin with named/numeric signal selection and PID/job targets.
- Support process-group signaling for job specifications such as %1.
- Add kill -l signal listing and regression coverage for job termination and invalid signals.


## 0.7.0

- Add the type builtin to identify shell builtins, functions, and executable files on PATH.
- Support type -t for machine-friendly classification and type -a for all executable matches.
- Add integration coverage for known and unknown command resolution.


## 0.6.6

- Add the set -o pipefail shell option and its set +o pipefail counterpart.
- Select the rightmost non-zero pipeline stage status when pipefail is enabled.
- Add integration coverage for default, enabled, disabled, and multiple-failure pipeline status.


## 0.6.5

- Preserve completed background job exit statuses so wait can retrieve them after jobs.
- Keep completed jobs available until explicitly consumed by wait.
- Add regression coverage for completed-job status retention.

## 0.6.4

- Track the real child PID for background compound command lists.
- Return the actual stop signal status from wait.
- Add regression tests for background compound jobs and SIGSTOP.

## 0.6.3

- Run assignment-only pipeline stages in isolated shell processes.
- Use consistent job identifiers for stopped foreground pipelines.

## 0.6.2

- Reject ambiguous redirect targets for builtins and external commands instead of joining fields into an unintended filename.

## 0.6.1

- Support wait operands for known process IDs and job specifications, returning child status.
- Select the most recently registered job by default for fg and bg.

## 0.6.0

- Correct wait-without-operands exit status and retain stopped jobs rather than resuming them automatically.
- Add regression coverage for failing background jobs.

## 0.5.2

- Support redirection-only pipeline stages without attempting to launch an external command.

## 0.5.1

- Execute redirection-only commands and assignment-prefixed pipeline builtins correctly.
- Add regression coverage for empty output files, failed redirects, and pipeline assignment prefixes.

## 0.5.0

- Support redirections for standalone builtins and shell functions while preserving parent-shell state.
- Restore standard file descriptors after builtin execution, including early returns.
- Support builtin redirection inside pipelines and add regression tests.

## 0.4.4

- Preserve left-to-right ordering for `2>&1` and stdout redirection, including pipeline stages.
- Add integration coverage for both redirection orders.

## 0.4.3

- Execute simple shell built-ins in isolated child shells when they appear as pipeline stages.
- Add `scripts/verify.sh` for repeatable formatting, test, lint, and release-build verification.
- Add a safe user-local installer with atomic replacement and automatic binary backup; it does not modify the account login shell.

## 0.4.2

- Add basic custom `IFS` field splitting, including non-whitespace delimiters, empty fields, and empty-IFS behavior.
- Serialize shell execution unit tests that mutate process-global environment state to eliminate parallel-test races.
- Expand integration coverage for custom IFS behavior and repeat-run test stability.

## 0.4.1

- Add the `read` builtin with basic field assignment and `-r` raw input mode.
- Add `${VAR#pattern}`, `${VAR##pattern}`, `${VAR%pattern}`, and `${VAR%%pattern}` pattern-removal expansions.
- Add numbered `break N` and `continue N` across nested loops, and prevent external exit codes from colliding with internal loop-control signals.
- Expand regression coverage for parameter expansion, nested loop control, and interactive job-control recovery.

## 0.4.0

- Complete the first substantial MILI shell-language expansion: `while`/`until`, `case`, functions, `return`, `shift`, implicit positional `for`, subshells, and brace groups.
- Add here-documents (`<<`, `<<-`) with quoted-delimiter behavior and variable/command expansion.
- Add integer arithmetic expansion and common parameter defaults, assignment, alternate-value, and length operators.
- Add stderr-to-stdout duplication (`2>&1`) and correct single-pass command expansion for external commands.
- Add regression coverage for loop-control status isolation, positional parameters, terminal behavior, and here-document processing.
- Keep the account login shell unchanged pending final compatibility and SSH validation.

## 0.3.0

- Add offline Persian speech-to-text powered by TinyASR.
- Add verified model installation with pinned Hugging Face revision and SHA-256 checks.
- Add microphone capture through ALSA arecord.
- Add audio-file transcription through FFmpeg.
- Add JSON output with word-level timestamps.
- Vendor TinyASR source at a recorded upstream revision under its Apache-2.0 license.
- Add public-project documentation, architecture notes, privacy guidance, contribution guide, and CI.

## 0.2.0

- Add local SQLite memory and adaptive command insights.
- Add persistent per-user Agent Runtime over a Unix domain socket.
- Add JSON-RPC memory methods.
