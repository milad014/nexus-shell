# 0003 — MILI Shell Language Engine

- Status: Accepted for the incremental MILI shell.
- Implementation: src/shell/language.rs and src/shell.rs.

## Context

A shell must preserve quote provenance and operator boundaries. Splitting command lines into whitespace-delimited strings loses information needed for variable expansion, field splitting, globbing, and command substitution.

## Decision

The shell is separated into four stages:

1. Lexer: produces typed tokens, preserves quote provenance, and reports byte-offset syntax errors.
2. Parser: builds a typed AST for scripts, conditional lists, negated pipelines, if/for/while/until/case clauses, function definitions, subshells, brace groups, commands, words, and redirections.
3. Expansion: handles environment and common parameter expansions, integer arithmetic, command substitution, leading tilde, unquoted field splitting, and unquoted filename patterns.
4. Executor: runs commands and pipelines, applies redirections, evaluates conditional lists, and manages background process groups.

The AST shape is:

~~~
Script
└── ListItem*
    ├── AndOr
    │   ├── Pipeline
    │   │   └── PipelineStage*
    │   │       ├── Simple(Command)
    │   │       │   ├── Word*
    │   │       │   └── Redirection*
    │   │       └── Compound(CommandNode)
    │   └── (ConditionalOperator, Pipeline)*
    └── background
~~~

Words retain ordered fragments with quote provenance: Unquoted, Single, Double, and Escaped.

## Supported grammar

- Simple commands and arguments.
- Single quotes, double quotes, and backslash escapes.
- Pipelines: |
- Conditional operators: && and ||
- List separators: semicolon and newline.
- Background marker: &
- Redirections: <, >, >>, 2>, and canonical `2>&1`.
- Here-documents: `<<` and tab-stripping `<<-`, with quoted delimiters and common expansion.
- Compound commands: if/for/while/until/case, functions, subshells, and brace groups.
- Compound AST nodes and shell functions as isolated stages in multi-command pipelines.
- Loop control and function built-ins: break, continue, return, and shift.
- Common parameter defaults/assignment/alternate/length forms and basic integer arithmetic expansion.
- Token-boundary comments.
- Command substitution with `$(...)` and backticks.

## Process and terminal semantics

Each foreground pipeline is placed in a process group. MILI transfers terminal foreground ownership to that group, waits for completion or stop, and restores the original foreground group. Spawned children restore default dispositions for interactive signals (SIGINT, SIGQUIT, SIGTSTP, SIGTTIN, SIGTTOU), avoiding accidental inheritance of the line editor's signal handlers. Background and stopped jobs are tracked for jobs, fg, bg, and wait. This is an incremental job-control implementation; it is not a claim of complete POSIX job-control conformance.

## Known limitations

The implementation remains incremental and is not a complete POSIX/Bash replacement. Arrays, process substitution, advanced arithmetic operators/assignment expressions, full POSIX break/continue semantics beyond numbered loop levels, all POSIX IFS field-splitting edge cases, and advanced file-descriptor duplication ordering are not implemented. Compound AST nodes and shell functions are supported in multi-stage pipelines, including trailing redirections. Here-document expansion covers common variable, command, and arithmetic forms but not every POSIX quoting/backslash edge case. A standalone quoted `"$@"` preserves argument boundaries; mixed quoted/unquoted positional expansion is not fully POSIX-compatible. Job control is tested interactively but is not claimed to be fully POSIX-conformant.

## Consequences

- Lexing and parsing are independently testable.
- Quote provenance survives until expansion.
- The executor consumes a typed AST rather than reparsing strings.
- Pipeline stages use a single canonical `PipelineStage` representation; simple and compound stages are not mirrored into a legacy command vector.
- MILI can add grammar features without coupling them to terminal rendering.
- The implementation is intentionally incremental and must not be advertised as a POSIX-compatible login shell yet.
