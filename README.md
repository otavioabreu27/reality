# Reality

**Reality (`rlt`) gives every project its own isolated collection of AI coding agent Skills and Rules — shift your Workspace between Realities without leaking context from one project to another.**

[GitHub repository](https://github.com/otavioabreu27/reality) · [Website](https://otavioabreu27.github.io/reality/) · [Getting started](https://otavioabreu27.github.io/reality/getting-started/) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md)

AI coding agents discover Skills and Rules by merging user-global directories with each project's directories. Without isolation, every project sees every globally installed Skill, and two projects open side by side share the same context. Reality keeps global Agent Target directories empty by default and projects only the Skills and Rules of the Current Reality into each bound Workspace, hidden from Git. Open as many projects as you like — each one stays in its own Reality.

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

Run these commands inside your project directory:

```sh
rlt create work
rlt shift work
rlt install owner/repo
```

1. `rlt create work` creates a new, closed **Reality**. Creating a Reality does not change the Current Reality of the Workspace or the Global Scope.
2. `rlt shift work` performs a **Reality Shift**: it binds the current **Workspace** to `work` and projects its Skills and Rules into `.agents/` and `.claude/`. `work` becomes the Workspace's **Current Reality**.
3. `rlt install owner/repo` installs Skills from a local path or Git/GitHub specification into the Current Reality (`work`) through the **Skill Store**. Local Skills use the same flow, for example `rlt install ./skills/my-skill`.

Once the Workspace is shifted, content commands (`rlt update`, `rlt packages`, `rlt uninstall my-skill`, and `rlt rule add/list/remove`) target the Current Reality without repeating `--reality`. Pass `--reality <name>` as an optional explicit override when you want a content command to target another Reality without shifting, for example `rlt packages --reality personal`.

Check what is active with `rlt status`, or detach the Workspace with `rlt off`. For the complete walkthrough — local and Git/GitHub Skills, Editable Skills, updating, removing, and shifting between Realities — read the [Getting started guide](https://otavioabreu27.github.io/reality/getting-started/).

## Global Scope

The **Global Scope** is the explicit machine-global scope for one Reality. It starts unset, and global **Agent Target** directories (`~/.agents/`, `~/.claude/`) stay empty by default, so a fresh installation never leaks Skills or Rules into every project.

Opt in deliberately with `rlt shift <reality> --global` — for example, `rlt shift work --global`. This projects the Reality's Skills and Rules into the global Agent Target directories and prints a leakage warning, because AI coding agents union global directories with every Workspace. It does not bind or change the current Workspace's Current Reality. Pass `--target` to choose applicable global Agent Targets explicitly (`agents` or `claude`); `codex-override` is Workspace-only.

While the Global Scope is active, content commands with `--global` target its Current Reality, for example `rlt install owner/repo --global`, `rlt update --global`, `rlt packages --global`, and `rlt rule list --global`. `--global` cannot be combined with `--reality`. Inspect the Global Scope with `rlt status --global` (or `rlt status --global --json`), and return to strict per-Workspace isolation with `rlt off --global`, which removes the global Projection and leaves the Global Scope unset; repeating `rlt off --global` is a safe no-op. `rlt global restore` restores real global files from the `pre-reality-global` snapshot created by `rlt init`, unprojecting managed Global Scope links first.

## What `rlt` can do

- **Reality lifecycle**: create Realities empty, by cloning another Reality with `--from`, or by importing a declarative `reality.toml` manifest with `--file`; list and remove Realities. Creating a Reality never shifts a Workspace or the Global Scope.
- **Skills**: target the Workspace's **Current Reality** by default after a shift; install from local directories, Git/GitHub repositories, or multi-Skill repositories (`--all`); link an **Editable Skill** from its authoring directory with `--editable`; update Git-backed Skills, uninstall them, and list installed packages. Content commands accept optional `--reality <name>` as an explicit override or `--global` for the Global Scope.
- **Rules**: add, list, and remove persistent Markdown **Rules** bound to a Reality; Rules project as `rlt-<slug>.md`.
- **Workspace Binding and Projection**: shift a Workspace to a Reality, inspect or detach it, and target `.agents`-compatible agents, Claude Code, or the opt-in Codex local override. Projected files are symlinks ignored through `.git/info/exclude`, so repository-tracked files stay untouched.
- **Portability**: export a Reality to a `reality.toml` manifest, clone a Reality into an independent copy, or import a manifest into a new Reality.
- **Adoption and Global Scope**: `rlt init` snapshots and adopts unmanaged global Skills and Rules into a managed Reality (`pre-reality-global` snapshot); `rlt adopt` sweeps newly added unmanaged global items; the explicit, reversible **Global Scope** starts unset and is managed with `rlt shift <reality> --global`, content commands with `--global`, `rlt status --global`, and `rlt off --global`, while `rlt global restore` restores the snapshot.
- **Auditing and shell integration**: `rlt doctor --fix` audits Realities, Skill Store references, Workspace bindings, and Git exclusions; `rlt prompt` renders the Current Reality quickly with `{reality}` in its format string; `rlt completions bash|zsh|fish` generates completions with dynamic Reality names. `--json` and `--quiet` support scripting.

## Documentation

- [Getting started](https://otavioabreu27.github.io/reality/getting-started/) — a step-by-step guide to managing a project's Skills with `rlt`.
- [CHANGELOG.md](CHANGELOG.md) — release notes for v0.1.0.
- [CONTRIBUTING.md](CONTRIBUTING.md) — build, test, and contribution workflow.
- [GLOSSARY.md](GLOSSARY.md) — the vocabulary used throughout Reality: **Reality**, **Current Reality**, **Global Scope**, **Reality Shift**, **Skill**, **Rule**, **Workspace**, **Agent Target**, **Skill Store**, **Editable Skill**, **Projection**, **Binding**, and **Adoption**.
- [docs/adr/](docs/adr/) — architecture decisions 0001–0005, including the two-scope Current Reality model, brand, closed-reality model, and distribution strategy.
- [docs/deploy.md](docs/deploy.md) — maintainer deploy runbook for the deferred public launch steps.

The public home is the [Reality website](https://otavioabreu27.github.io/reality/) and the source lives at [github.com/otavioabreu27/reality](https://github.com/otavioabreu27/reality).

## License

Dual-licensed under `MIT OR Apache-2.0`. You may use Reality under either license, at your option:

- [LICENSE-MIT](LICENSE-MIT)
- [LICENSE-APACHE](LICENSE-APACHE)

Copyright 2026 Otavio Abreu.
