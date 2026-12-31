# Developing MILI plugins

External plugins use a mili-plugin.toml file at the repository root. Version 1 is metadata-only: MILI validates and stores the manifest, but does not execute plugin code.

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
~~~

Required fields:
- id: lowercase letters, digits, and hyphens; maximum 64 characters.
- name: display name.
- version: plugin's declared version string.
- description: short summary.
- author: publisher identity (informational, not verified).
- api_version: currently 1.
- permissions: optional list of known capabilities.

Known permission identifiers are filesystem-read, filesystem-write, network, process-spawn, shell-execute, and environment-read. Unknown or duplicate permissions are rejected.

## Install

~~~bash
# Local development directory
mx plugin install ./path/to/plugin

# GitHub repository, default branch
mx plugin install github:OWNER/REPOSITORY

# A branch or tag
mx plugin install github:OWNER/REPOSITORY@v1.0.0

# A local registry alias
mx plugin registry add my-plugin github:OWNER/REPOSITORY
mx plugin install my-plugin

mx plugin info hello-world
mx plugin permissions hello-world
~~~

GitHub installation uses a shallow clone without checkout or submodules and reads only mili-plugin.toml from the resolved commit. Local installation reads the same file from the supplied directory. Neither path executes scripts, build systems, hooks, or binaries. The resolved commit is recorded for traceability. Plugin metadata is stored under ~/.config/mili/plugins/; the state and registry are stored in plugins.toml.

## Security boundary

- Requested permissions are descriptive metadata only.
- No permission is granted during installation.
- There is no external plugin execution API in this release.
- mx plugin run ID fails closed and does not run plugin code.
- Do not treat the author field or a GitHub repository as a verified publisher.
- Signatures, dependency resolution, updates/rollback, a permission broker, and sandboxing are not implemented yet.

See examples/plugins/hello-world/mili-plugin.toml for a minimal manifest.

## Sandbox preflight

Run `mx plugin sandbox-check` to verify that the host can create a Bubblewrap namespace with an isolated `/home` and `/tmp`, read-only system mounts, and no external IPv4 route. This is a host-capability check only; it does not execute plugin code or grant permissions. External plugin execution remains disabled until the sandbox runtime and permission broker are implemented and tested.
