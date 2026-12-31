# Developing MILI plugins

External plugins are installed from a root-level `mili-plugin.toml` manifest. MILI stages source files without running build scripts, package managers, hooks, or binaries. Plugins with an `entrypoint` can be run inside Bubblewrap after explicit capability grants.

## Manifest

~~~toml
[plugin]
id = "hello-world"
name = "Hello World"
version = "0.1.0"
description = "A short description of the plugin."
author = "Your name or organization"
api_version = 1
permissions = ["filesystem-read", "network"]
entrypoint = "hello.sh"
~~~

Required fields: `id` (lowercase kebab-case, max 64 chars), `name`, `version`, `description`, `author`, and `api_version = 1`. `permissions` and `entrypoint` are optional. Entrypoint must be a relative path contained in the plugin source. `.sh` entrypoints run with `/usr/bin/sh`; other entrypoints must be executable in the source tree.

Known permission identifiers are `filesystem-read`, `filesystem-write`, `network`, `process-spawn`, `shell-execute`, and `environment-read`. Unknown or duplicate permissions are rejected. In this runtime, only filesystem-read, filesystem-write, and network can be granted. The other identifiers are displayed as unsupported and cannot be approved because MILI does not yet enforce them as distinct capabilities.

## Install and run

~~~bash
mx plugin install ./path/to/plugin
mx plugin install github:OWNER/REPOSITORY@v1.0.0
mx plugin info hello-world
mx plugin permissions hello-world

# Each grant prompts for confirmation in an interactive terminal.
mx plugin grant hello-world filesystem-read
mx plugin grant hello-world filesystem-write
mx plugin grant hello-world network

mx plugin run hello-world --optional-argument
mx plugin revoke hello-world network
mx plugin remove hello-world
~~~

GitHub sources are fetched without checkout or submodules. MILI reads the Git tree and regular blobs by object ID; symlinks and submodules are rejected. Local sources are walked without following symlinks. Staging is limited to 128 files, 5 MiB per file, 20 MiB total, and a 64 KiB manifest. Installation never executes plugin code.

## Runtime boundary

- Runtime prerequisites: Linux, `/usr/bin/bwrap`, `/usr/bin/prlimit`, and a working `systemd --user` manager with delegated cgroup v2 controls. `mx plugin sandbox-check` verifies these before use.
- Plugins run in a Bubblewrap namespace with a private PID/network/IPC/UTS namespace, isolated `/home` and `/tmp`, read-only system mounts, and a read-only plugin payload.
- Network is isolated by default. `network` requires an explicit interactive grant and opts into the host network namespace.
- The current working directory is not mounted by default. `filesystem-read` mounts it read-only; `filesystem-write` mounts it read/write. MILI refuses to mount the home directory or one of its parent directories as the workspace.
- Host environment variables are cleared. Only a small PATH, HOME, and TMPDIR are provided.
- Child resource limits: 30 CPU seconds, 512 MiB address space, 10 MiB maximum file size, 64 open files, no core dumps, and a 45-second wall-clock timeout. Captured output is capped at 1 MiB per stream.
- Requested permissions are never granted during installation. `grant` requires an interactive confirmation; `revoke` takes effect on the next run.
- `process-spawn`, `shell-execute`, and `environment-read` are not independently enforceable in this runtime and cannot be granted as separate capabilities. Arbitrary plugin code can still launch subprocesses inside the sandbox; systemd cgroups cap the whole task tree at 32 tasks. The `network` grant exposes the host network namespace, not a per-domain allowlist. The current sandbox is a containment boundary, not a proof that hostile code is harmless. Do not run untrusted plugins with sensitive workspace or network grants.
- The marketplace is a user-managed source registry, not a curated or signed publisher ecosystem. Signatures, dependency management, updates/rollback, and a full API/host-call broker are not implemented.

## Example

See `examples/plugins/hello-world/`. Run it from the repository root after installing it. It prints a message and demonstrates that the host workspace is not mounted without a grant.
