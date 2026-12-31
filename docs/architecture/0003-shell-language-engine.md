# 0003 — MILI Shell Language Engine

- Status: Accepted for the incremental MILI shell.
- Implementation: src/shell/language.rs and src/shell.rs.

## Context

A shell must preserve quote provenance and operator boundaries. Splitting command lines into whitespace-delimited strings loses information needed for variable expansion, field splitting, globbing, and command substitution.

## Decision

The shell is separated into four stages:

1. Lexer: produces typed tokens, preserves quote provenance, and reports byte-offset syntax errors.
2. Parser: builds a typed AST for scripts, conditional lists, negated pipelines, if/for/while/case clauses, function definitions, commands, words, and redirections.
3. Expansion: handles environment variables, command substitution, leading tilde, unquoted field splitting, and unquoted filename patterns.
4. Executor: runs commands and pipelines, applies redirections, evaluates conditional lists, and manages background process groups.

The AST shape is:

~~~
Script
└── ListItem*
    ├── AndOr
    │   ├── Pipeline
    │   │   └── Command*
    │   │       ├── Word*
    │   │       └── Redirection*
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
- Redirections: <, >, >>, and 2>
- Token-boundary comments.
- Command substitution with $(...).

## Process and terminal semantics

Each foreground pipeline is placed in a process group. MILI transfers terminal foreground ownership to that group, waits for completion or stop, and restores the original foreground group. Background and stopped jobs are tracked for jobs, fg, bg, and wait. This is an incremental job-control implementation; it is not a claim of complete POSIX job-control conformance.

## Known limitations

if/then/elif/else/fi, explicit-word-list for loops, while loops, case/esac selection, and POSIX-style function definitions are supported as standalone list items. for loops support explicit word lists and implicit function positional parameters; numbered break/continue levels are not implemented. Functions support `return` and `shift`; `$@` and `$*` currently join positional arguments with spaces. Arrays, subshells, advanced arithmetic operators and assignment expressions, full here-document expansion semantics, process substitution, advanced arithmetic operators and assignment expressions, parameter pattern-removal modifiers, advanced file-descriptor duplication and ordering combinations, full IFS semantics, and compound commands embedded in pipelines or conditional lists remain unsupported. Built-ins in multi-stage pipelines are not yet executed as child built-ins.

## Consequences

- Lexing and parsing are independently testable.
- Quote provenance survives until expansion.
- The executor consumes a typed AST rather than reparsing strings.
- MILI can add grammar features without coupling them to terminal rendering.
- The implementation is intentionally incremental and must not be advertised as a POSIX-compatible login shell yet.
