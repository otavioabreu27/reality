# Project environments per workspace and empty global skill directories

AI coding agents discover skills and rules hierarchically by merging user-global directories (`~/.agents/`, `~/.claude/`) with project-level directories (`./.agents/`, `./.claude/`). To isolate environments across projects open at the same time in both CLI shells and GUI IDEs, `ctx` keeps global skill and rule directories empty by default (via initial adoption) and projects the active environment as granular symlinks inside each bound workspace, hidden from Git via `.git/info/exclude`.

## Considered Options

- **Global symlink switching (`~/.agents/skills` → active env)**: Simple and leaves zero files inside repositories, but switches the entire machine at once—two terminals or IDE windows working on different projects collide immediately.
- **CLI process/environment-variable wrappers**: Isolates concurrent terminal sessions without touching disk, but fails completely for GUI IDEs and desktop apps (Antigravity, Cursor, Codex desktop) launched outside that shell wrapper.
- **Per-workspace symlink projection + empty global directories (chosen)**: Works concurrently across terminals and GUI IDEs alike while leaving repository-tracked files and `.gitignore` untouched.

## Consequences

- Unmanaged skills or rules placed in global directories by external tools (such as `npx skills -g` or corporate CLIs) leak into every workspace until imported via `ctx adopt`; runtime-internal subtrees (such as `~/.claude/skills/synced/`) must be explicitly ignored rather than deleted.
- Activating an environment via `ctx global use` cannot act as a "fallback only outside projects" because agents always union global and workspace directories; global activation must therefore remain opt-in with an explicit leakage warning.
