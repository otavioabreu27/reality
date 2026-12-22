# Project Realities per workspace and empty global skill directories

AI coding agents discover Skills, Rules, and Subagents hierarchically by merging user-global directories (`~/.agents/`, `~/.claude/`, `~/.codex/`, `~/.gemini/`, `~/.deepseek/`, `~/.cursor/`) with project-level directories (`./.agents/`, `./.claude/`, `./.codex/`, `./.gemini/`, `./.deepseek/`, `./.cursor/`). To isolate Realities across projects open at the same time in both CLI shells and GUI IDEs, `rlt` keeps global Agent Target directories empty by default (via initial adoption) and projects the Current Reality as granular symlinks and managed generated files inside each bound Workspace, hidden from Git via `.git/info/exclude`. Built-in Agent Target adapters own each runtime's native layout for Skills, Rules, and Subagents (see [ADR-0009](0009-cross-vendor-agent-target-adapters.md)), and external Sources refresh shared latest content across all bound projections (see [ADR-0010](0010-shared-source-lifecycle-and-latest-propagation.md)).

## Considered Options

- **Global symlink switching (`~/.agents/skills` → Current Reality)**: Simple and leaves zero files inside repositories, but switches the entire machine at once—two terminals or IDE windows working on different projects collide immediately.
- **CLI process/shell-variable wrappers**: Isolates concurrent terminal sessions without touching disk, but fails completely for GUI IDEs and desktop apps (Antigravity, Cursor, Codex desktop) launched outside that shell wrapper.
- **Per-workspace symlink projection + empty global directories (chosen)**: Works concurrently across terminals and GUI IDEs alike while leaving repository-tracked files and `.gitignore` untouched.

## Consequences

- Unmanaged skills or rules placed in global directories by external tools (such as `npx skills -g` or corporate CLIs) leak into every workspace until imported via `rlt adopt`; runtime-internal subtrees (such as `~/.claude/skills/synced/`) must be explicitly ignored rather than deleted.
- Projecting a Reality globally via `rlt shift <reality> --global` cannot act as a "fallback only outside projects" because agents always union global and workspace directories; the Global Scope therefore starts unset with empty global Agent Target directories and remains opt-in with an explicit leakage warning (see [ADR-0005](0005-current-reality-and-global-scope.md)).
