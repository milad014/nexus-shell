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

The plugin catalog contains built-in feature modules and supports metadata-only installation from GitHub or a local directory using a versioned manifest. A local registry maps user-chosen aliases to GitHub sources. External code is never checked out or executed during installation. Requested capabilities are recorded but all permissions remain denied; executable plugins stay disabled until a permission broker and sandbox boundary exist.

## Consequences

- Interactive terminal programs can run inside independent panes.
- Each pane preserves shell state across commands.
- Terminal emulation and shell execution remain separate.
- The workspace can be tested independently from shell parsing.
