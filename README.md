# Reality

**Reality (`rlt`) gives every project its own isolated collection of AI coding agent Skills and Rules — shift your Workspace between Realities without leaking context from one project to another.**

[GitHub repository](https://github.com/otavioabreu27/reality) · [Website](https://otavioabreu27.github.io/reality/) · [Getting started](https://otavioabreu27.github.io/reality/getting-started/) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md)

AI coding agents discover Skills and Rules by merging user-global directories with each project's directories. Without isolation, every project sees every globally installed Skill, and two projects open side by side share the same context. Reality keeps global Agent Target directories empty by default and projects only the Skills and Rules of the active Reality into each bound Workspace, hidden from Git. Open as many projects as you like — each one stays in its own Reality.

## Isolation at a glance

```
                 Skill Store (shared, deduplicated Skill revisions)
                    │                                   │
                    ▼                                   ▼
         ┌─────────────────────┐             ┌─────────────────────┐
         │  Reality: work      │             │  Reality: personal  │
         │  Skills + Rules     │             │  Skills + Rules     │
         └──────────┬──────────┘             └──────────┬──────────┘
                    │ Reality Shift                     │ Reality Shift
                    ▼                                   ▼
         ┌─────────────────────┐             ┌─────────────────────┐
         │  Workspace A        │             │  Workspace B        │
         │  .agents/ .claude/  │             │  .agents/ .claude/  │
         │  Projection: work   │             │  Projection:        │
         │  only               │             │  personal only      │
         └─────────────────────┘             └─────────────────────┘

   Global Agent Target directories stay empty by default, so Workspaces
   open at the same time never share Skills or Rules.
```

## Install

### Curl installer (recommended)

```sh
curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh
```

The installer detects Linux x86_64/aarch64 (static musl) and macOS arm64/x86_64 (Apple Silicon and Intel), downloads the matching release archive, verifies its SHA-256 checksum, and installs `rlt` into `~/.local/bin`. Use `--dir <path>` to choose another directory or `--version <version-or-tag>` to pin a release.

### Homebrew

```sh
brew install otavioabreu27/tap/rlt
```

### Build from source (optional)

With a stable Rust toolchain and Git installed:

```sh
cargo install --git https://github.com/otavioabreu27/reality
```

### macOS Gatekeeper caveat

v0.1 macOS binaries are unsigned and unnotarized. If you download a release archive through a browser, macOS Gatekeeper may block `rlt` on first launch; open **System Settings → Privacy & Security** and choose **Open Anyway** for `rlt`. The curl installer avoids this because `curl` does not apply the quarantine attribute, and the installer also clears `com.apple.quarantine` defensively when it is present.

## Quickstart

Run these three commands inside your project directory:

```sh
rlt create work
rlt install owner/repo --reality work
rlt shift work
```

1. `rlt create work` creates a new, closed **Reality**.
2. `rlt install owner/repo --reality work` installs Skills from a local path or Git/GitHub specification into `work` through the **Skill Store**.
3. `rlt shift work` performs a **Reality Shift**: it binds the current **Workspace** to `work` and projects its Skills and Rules into `.agents/` and `.claude/`.

Check what is active with `rlt status`, or detach the Workspace with `rlt off`. For the complete walkthrough — local and Git/GitHub Skills, Editable Skills, updating, removing, and shifting between Realities — read the [Getting started guide](https://otavioabreu27.github.io/reality/getting-started/).

## What `rlt` can do

- **Reality lifecycle**: create Realities empty, by cloning another Reality with `--from`, or by importing a declarative `reality.toml` manifest with `--file`; list and remove Realities.
- **Skills**: install from local directories, Git/GitHub repositories, or multi-Skill repositories (`--all`); link an **Editable Skill** from its authoring directory with `--editable`; update Git-backed Skills, uninstall them, and list installed packages.
- **Rules**: add, list, and remove persistent Markdown **Rules** bound to a Reality; Rules project as `rlt-<slug>.md`.
- **Workspace Binding and Projection**: shift a Workspace to a Reality, inspect or detach it, and target `.agents`-compatible agents, Claude Code, or the opt-in Codex local override. Projected files are symlinks ignored through `.git/info/exclude`, so repository-tracked files stay untouched.
- **Portability**: export a Reality to a `reality.toml` manifest, clone a Reality into an independent copy, or import a manifest into a new Reality.
- **Adoption and global scope**: `rlt init` snapshots and adopts unmanaged global Skills and Rules into a managed Reality (`pre-reality-global` snapshot); `rlt adopt` sweeps newly added unmanaged global items; `rlt global use`, `rlt global off`, and `rlt global restore` manage the explicit, reversible machine-global scope.
- **Auditing and shell integration**: `rlt doctor --fix` audits Realities, Skill Store references, Workspace bindings, and Git exclusions; `rlt prompt` renders the active Reality quickly with `{reality}` in its format string; `rlt completions bash|zsh|fish` generates completions with dynamic Reality names. `--json` and `--quiet` support scripting.

## Documentation

- [Getting started](https://otavioabreu27.github.io/reality/getting-started/) — a step-by-step guide to managing a project's Skills with `rlt`.
- [CHANGELOG.md](CHANGELOG.md) — release notes for v0.1.0.
- [CONTRIBUTING.md](CONTRIBUTING.md) — build, test, and contribution workflow.
- [GLOSSARY.md](GLOSSARY.md) — the vocabulary used throughout Reality: **Reality**, **Reality Shift**, **Skill**, **Rule**, **Workspace**, **Agent Target**, **Skill Store**, **Editable Skill**, **Projection**, **Binding**, and **Adoption**.
- [docs/adr/](docs/adr/) — architecture decisions, including the brand, closed-reality model, and distribution strategy.
- [docs/deploy.md](docs/deploy.md) — maintainer deploy runbook for the deferred public launch steps.

The public home is the [Reality website](https://otavioabreu27.github.io/reality/) and the source lives at [github.com/otavioabreu27/reality](https://github.com/otavioabreu27/reality).

## License

Dual-licensed under `MIT OR Apache-2.0`. You may use Reality under either license, at your option:

- [LICENSE-MIT](LICENSE-MIT)
- [LICENSE-APACHE](LICENSE-APACHE)

Copyright 2026 Otavio Abreu.
