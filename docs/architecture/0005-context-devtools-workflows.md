# Context-aware developer tools and workflows

## Scope

MILI exposes common development utilities as built-in plugins and CLI commands. The current implementation is local-first and uses installed Linux command-line tools instead of introducing a privileged daemon.

## Context inspection

`mx context` inspects the current working directory for common project markers (Cargo, Node, Python, Go, Java, PHP, Ruby, Docker, and Git). For Node projects it performs lightweight package-manifest substring checks for frameworks such as Next.js, React, Vue, Vite, Nuxt, and Angular. Git branch and changed-path count are reported when Git is available.

This is deterministic project detection, not an LLM-based inference engine. It does not read source files or transmit project metadata.

## HTTP workbench

`mx http` opens a full-screen Ratatui workbench in the current terminal. The form has separate method, URL, headers, and body fields, with the response in a second pane. Requests are sent by invoking curl with an argument vector; the URL, headers, and body are not interpolated into a shell command.

- Supported methods: GET, POST, PUT, PATCH, DELETE, HEAD.
- Headers: one `Name: Value` entry per line.
- Body: multi-line text.
- Response: response headers/body plus HTTP status, elapsed time, and downloaded byte count.
- Request timeout: 45 seconds.

The workbench inherits the current terminal and returns to the caller on exit. It does not persist request bodies or responses. Authentication helpers, saved collections, environment profiles, TLS controls, and request scripting are future work.

## Process and port management

`mx process list|search|show` uses `ps` to inspect processes. `mx process kill PID` sends SIGTERM only after showing the target and receiving confirmation. It does not send SIGKILL.

`mx ports list` uses `ss` to display listening TCP and UDP sockets. `mx ports release PORT` resolves only listening TCP owners or UDP socket owners with `lsof`, then sends SIGTERM after explicit confirmation. It excludes PID 1 and the current MILI process. Processes owned by another user may require administrative privileges; MILI does not silently escalate privileges.

These are inspection and graceful-stop helpers, not a process supervisor. A process may ignore SIGTERM or restart under an external service manager.

## Workflow recorder

Workflows are plain-text `.mx` files stored in `~/.config/mili/workflows/` (or the XDG/MILI config directory). The recorder accepts one command per line until `:save`; `:cancel` discards the current recording. `mx workflow show` inspects a workflow and `mx workflow run` executes it sequentially, stopping at the first non-zero result.

Workflow names are restricted to letters, digits, hyphens, and underscores. Workflows are local plaintext files. Do not record API tokens, passwords, or other secrets; reference environment variables or a dedicated secret manager instead.

The first recorder version is explicit/manual: it does not silently capture every command typed in unrelated shells, and it does not support branching, parameters, approvals per step, or parallel execution.

## Plugin catalog

The catalog includes shell plugins (history, autocomplete, autosuggestions, syntax highlighting) and developer-tool plugins (context awareness, HTTP client, process manager, port manager, workflow recorder). Plugin installation state is stored in the user's MILI configuration directory.

The marketplace combines the built-in feature catalog with metadata-only external plugin installation. mx plugin install github:OWNER/REPOSITORY[@REF] fetches a repository without checking out files, reads only the root mili-plugin.toml, records the resolved commit, and stores the manifest under ~/.config/mili/plugins/<id>/. Local directories are supported for development. mx plugin registry add ALIAS github:OWNER/REPOSITORY creates a user-managed source alias; it is not a centrally curated public registry.

Manifest API version 1 has a [plugin] table with id, name, version, description, author, api_version, and optional permissions. IDs are lowercase kebab-case. Known permissions are filesystem-read, filesystem-write, network, process-spawn, shell-execute, and environment-read. Unknown permissions and API versions are rejected. Installation never grants permissions, copies binaries, checks out a Git worktree, or runs plugin scripts. mx plugin info and mx plugin permissions inspect stored metadata. mx plugin run explicitly refuses external execution.

This is not yet a signed or executable public marketplace. Release signatures, dependency resolution, a permission broker, update/rollback management, and sandboxed execution remain future work.

## GitHub Pages

The static landing page lives at `docs/index.html`. `.github/workflows/pages.yml` builds and deploys the `docs/` directory on pushes to `main`. To activate the deployment for the repository, select **Settings → Pages → Build and deployment → Source: GitHub Actions**. The workflow needs the repository's Pages feature enabled.


## Structured workflow engine (version 1)

The original manually recorded plain-text .mx format remains supported. Structured workflows are TOML files stored beside legacy workflows. Create a starter with:

    mx workflow init release-check

Example workflow:

    version = 1

    [params]
    package_manager = "pnpm"

    [settings]
    on_failure = "stop" # stop | continue

    [[steps]]
    name = "Install dependencies"
    run = "{{package_manager}} install"
    when = "always" # always | success | failure

    [[steps]]
    name = "Run tests"
    run = "{{package_manager}} test"
    when = "success"

    [[steps]]
    name = "Report previous exit code"
    run = "printf 'Last exit: {{last_exit}}\\n'"
    when = "always"

Use mx workflow run NAME --dry-run to inspect expanded commands without executing them. Override declared parameters with --set=KEY=VALUE. Placeholder values are shell-quoted before parsing; they are passed as arguments, not interpreted as additional shell syntax. {{last_exit}} expands to the previous executed step's exit code. Step conditions are always, success, and failure. settings.on_failure controls whether a failed step stops the workflow or permits later eligible steps to run.

Workflow names and parameter names are validated. Workflow files are local plaintext; do not store tokens or passwords in them. The engine is sequential. Per-step approvals, parallel execution, and external plugin actions remain future work.
