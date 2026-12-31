# 0004 — PTY-backed Terminal Workspace

- Status: Accepted for the MILI terminal workspace.
- Implementation: src/workspace.rs.

## Context

A split terminal workspace must support interactive programs, not merely capture the output of short-lived commands. Each pane therefore needs its own terminal device, shell process, input stream, output stream, and terminal state.

## Decision

Each pane owns:

- A pseudo-terminal pair created through portable-pty.
- A persistent MILI shell process attached to the PTY slave.
- A writer for keyboard input.
- A reader thread that forwards PTY output to the workspace event loop.
- A VT100 parser and screen buffer for rendering ANSI output.
- Its own current-directory tracking and pane identity.

The workspace renders each terminal screen in a split layout. It forwards ordinary keyboard input to the active pane and reserves workspace shortcuts for pane management and the Command Palette. Terminal dimensions are propagated to each PTY when the layout changes.

## Workspace controls

Vertical/horizontal splits, pane focus, pane close, proportional resizing, scrollback, mouse focus, and a searchable Command Palette are handled by the workspace layer. Shell parsing and command execution remain in the child shell process.

## Plugin boundary

The plugin catalog contains built-in feature modules and supports bounded source staging from GitHub or a local directory using a versioned manifest. GitHub blobs are read by object ID without checkout; symlinks and submodules are rejected. A local registry maps user-chosen aliases to GitHub sources. Installation never executes plugin code. A declared entrypoint runs inside Bubblewrap with isolated namespaces, read-only system/plugin mounts, scoped workspace mounts, and a systemd user cgroup enforcing task, memory, swap, CPU quota, and wall-clock limits. Workspace and network grants default to denied and require interactive confirmation. This is a containment boundary, not a proof that hostile code is harmless; signatures, publisher verification, dependency resolution, and a full host-call API remain future work.

## Consequences

- Interactive terminal programs can run inside independent panes.
- Each pane preserves shell state across commands.
- Terminal emulation and shell execution remain separate.
- The workspace can be tested independently from shell parsing.
