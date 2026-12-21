<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme-hero-dark.png">
    <img src="docs/assets/readme-hero-light.png" alt="Reality — Every project, its own Reality. Isolated Skills and Rules for AI coding agents." width="880">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/otavioabreu27/reality/actions/workflows/ci.yml"><img src="https://github.com/otavioabreu27/reality/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a>
  <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT-1a46ff?labelColor=0b0d12&amp;style=flat-square" alt="License: MIT"></a>
  <a href="LICENSE-APACHE"><img src="https://img.shields.io/badge/license-Apache%202.0-0b0d12?labelColor=1a46ff&amp;style=flat-square" alt="License: Apache 2.0"></a>
</p>

<p align="center">
  <a href="https://otavioabreu27.github.io/reality/"><strong>Website</strong></a> ·
  <a href="https://otavioabreu27.github.io/reality/getting-started/"><strong>Getting started</strong></a> ·
  <a href="CHANGELOG.md"><strong>Changelog</strong></a> ·
  <a href="CONTRIBUTING.md"><strong>Contributing</strong></a>
</p>

<p align="center"><strong>Reality (<code>rlt</code>) gives every project its own isolated collection of AI coding agent Skills and Rules — shift your Workspace between Realities without leaking context from one project to another.</strong></p>

## Why Reality

AI coding agents discover Skills and Rules by merging user-global directories with each project's directories. Without isolation, every project sees every globally installed Skill, and two projects open side by side share the same context. Reality keeps global Agent Target directories empty by default and projects only the Skills and Rules of the Current Reality into each bound Workspace, hidden from Git. Open as many projects as you like — each one stays in its own Reality.

## Isolation at a glance

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme-diagram-dark.png">
    <img src="docs/assets/readme-diagram-light.png" alt="Diagram: a shared Skill Store feeds the work and personal Realities; a Reality Shift projects only one Reality into each Workspace's .agents and .claude directories, while global Agent Target directories stay empty by default." width="860">
  </picture>
</p>

A shared **Skill Store** caches Skill revisions once. Each **Reality** owns an explicit set of Skills and Rules, and each **Workspace** is bound to at most one **Reality** through a **Binding**. A **Reality Shift** materializes a non-destructive **Projection** of symlinks into the Workspace's `.agents/` and `.claude/` directories, hidden from Git through `.git/info/exclude`.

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

> [!NOTE]
> **macOS v0.1 Gatekeeper caveat** — v0.1 macOS binaries are unsigned and unnotarized. If you download a release archive through a browser, macOS Gatekeeper may block `rlt` on first launch; open **System Settings → Privacy & Security** and choose **Open Anyway** for `rlt`. The curl installer avoids this because `curl` does not apply the quarantine attribute, and the installer also clears `com.apple.quarantine` defensively when present.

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

> [!TIP]
> Once the Workspace is shifted, content commands (`rlt update`, `rlt packages`, `rlt uninstall my-skill`, and `rlt rule add/list/remove`) target the Current Reality automatically. Pass `--reality <name>` only when you want a content command to target another Reality without shifting, for example `rlt packages --reality personal`.

Check what is active with `rlt status`, and detach the Workspace with `rlt off`. If your project already has a `reality.toml`, `rlt create . --shift` discovers it, imports it, and shifts the Workspace in one command. For a complete walkthrough — local and Git/GitHub Skills, Editable Skills, Rules, Reality Manifests, updating, removing, and shifting between Realities — read the [Getting started guide](https://otavioabreu27.github.io/reality/getting-started/).

## Reality Manifest

A **Reality Manifest** is a portable, declarative `reality.toml` file you can commit to a project. It describes a Reality's Skills, Rules, and their sources, and recreates or reconciles that Reality on another machine or Workspace:

```sh
rlt export work --output reality.toml
rlt create .
rlt create --from-file=<path> --name work-copy
rlt create . --replace
rlt create . --shift
```

- `rlt export work --output reality.toml` writes the portable manifest; `rlt export <reality> --output reality.toml` is the same form for any Reality. Without `--output`, `rlt export work` writes pure TOML to stdout. Exports contain no Skill Store or cache paths, `resolved_path`, or `created_at`.
- `rlt create .` discovers the nearest `reality.toml` from the current directory up to the Git repository root (or filesystem root outside Git) and fails clearly when none is found. `rlt create --from-file=<path>` reads an explicit manifest; `--file` remains a silent alias for `--from-file`, and `--name <reality>` overrides the manifest `name`. Relative paths resolve from the manifest's directory.
- Importing creates the Reality without shifting the Workspace by default. `--replace` reconciles an existing Reality to the manifest as exact desired state, adding, updating, and removing entries and refreshing Projections; `--shift` opts into a Workspace Reality Shift after success (compose them as `rlt create . --replace --shift`). Neither ever modifies the Global Scope.
- Skills can be `git` (fetched from upstream at the pinned `commit`, or `git_ref`, or the default branch), `local-store` (a relative or absolute `origin` copied into the Skill Store), or `editable` (a relative or absolute `path` linked directly). Stored Rules travel inline as Markdown `content` with `kind = "store"`; Editable Rules use `kind = "editable"` and `path`. Every Skill and Rule entry requires an explicit `kind`, and unknown fields, absent kinds, and legacy nested `source` shapes are rejected. Local-store and Editable Skills are validated as Skill packages (required `SKILL.md` frontmatter and matching `name`), and omitted descriptions derive from `SKILL.md`. Exported Git entries record their resolved `commit` and available hashes in the single file — there is no separate lockfile.

```toml
name = "work"
description = "Project Skills and Rules"

[[skills]]
name = "my-skill"
kind = "local-store"
origin = "skills/my-skill"

[[skills]]
name = "my-editable"
kind = "editable"
path = "skills/my-editable"

[[skills]]
name = "frontend-design"
kind = "git"
url = "https://github.com/anthropics/skills"
subpath = "skills/frontend-design"
commit = "c82f95bc9d46"

[[rules]]
slug = "style"
kind = "store"
content = "# Style\n\nFollow the project style guide.\n"
```

[Getting started](https://otavioabreu27.github.io/reality/getting-started/#manifest) covers the full workflow, including Editable sources and reconciliation.

## Global Scope

The **Global Scope** is the explicit machine-global scope for one Reality. It starts unset, and global **Agent Target** directories (`~/.agents/`, `~/.claude/`) stay empty by default, so a fresh installation never leaks Skills or Rules into every project.

Opt in deliberately with `rlt shift <reality> --global`, for example:

```sh
rlt shift work --global
```

> [!WARNING]
> While the Global Scope is active, AI coding agents union global directories with every Workspace's Current Reality. Projected Skills and Rules appear in every project until you return to strict per-Workspace isolation.

This projects `work`'s Skills and Rules into the global Agent Target directories and prints a leakage warning. It does not bind or change the Current Reality of the Workspace. Pass `--target` to choose applicable global Agent Targets explicitly (`agents` or `claude`); `codex-override` is Workspace-only.

While the Global Scope is active, content commands with `--global` target its Current Reality, for example `rlt install owner/repo --global`, `rlt update --global`, `rlt packages --global`, and `rlt rule list --global`. `--global` cannot be combined with `--reality`.

Inspect the Global Scope with `rlt status --global` (or `rlt status --global --json`) and return to strict per-Workspace isolation with:

```sh
rlt off --global
```

`rlt off --global` removes the global Projection and leaves the Global Scope unset; repeating it is a safe no-op. `rlt global restore` restores real global files from the `pre-reality-global` snapshot created by `rlt init`, unprojecting managed Global Scope links first.

## What `rlt` can do

- **Reality lifecycle** — create Realities empty, by cloning another Reality with `--from`, or by importing a portable **Reality Manifest** with `rlt create --from-file=<path>` or `rlt create .`; override the imported name with `--name`, reconcile an existing Reality with `--replace`, and opt into a Workspace Reality Shift with `--shift`; list and remove Realities. Creating a Reality never shifts the Workspace or Global Scope unless `--shift` is passed.
- **Skills** — target the Workspace's **Current Reality** by default after a shift; install from local directories, Git/GitHub repositories, or multi-Skill repositories (`--all`); link an **Editable Skill** from its authoring directory with `--editable`; update Git-backed Skills, uninstall them, and list installed packages. Content commands accept optional `--reality <name>` as an explicit override or `--global` for the Global Scope.
- **Rules** — add, list, and remove persistent Markdown **Rules** bound to a Reality; Rules project as `rlt-<slug>.md`. Stored Rules travel inline in a Reality Manifest, while Editable Rules travel as path dependencies.
- **Workspace Binding and Projection** — shift a Workspace to a Reality, inspect or detach it, and target `.agents`-compatible agents, Claude Code, or the opt-in Codex local override. Projected files are symlinks ignored through `.git/info/exclude`, so repository-tracked files stay untouched.
- **Portability** — export a portable Reality Manifest with `rlt export <reality> --output reality.toml` (or pure TOML on stdout), clone a Reality into an independent copy with `--from`, import or reconcile a manifest with `rlt create .`/`--from-file`, and reproduce Git sources at their pinned `commit`.
- **Adoption and Global Scope** — `rlt init` snapshots and adopts unmanaged global Skills and Rules into a managed Reality (`pre-reality-global` snapshot); `rlt adopt` sweeps newly added unmanaged global items; the explicit, reversible **Global Scope** starts unset and is managed with `rlt shift <reality> --global`, content commands with `--global`, `rlt status --global`, and `rlt off --global`, while `rlt global restore` restores the snapshot.
- **Auditing and shell integration** — `rlt doctor --fix` audits Realities, Skill Store references, Workspace bindings, and Git exclusions; `rlt prompt` renders the Current Reality quickly with `{reality}` in its format string; `rlt completions bash|zsh|fish` generates completions with dynamic Reality names. `--json` and `--quiet` support scripting.

## Documentation

- **[Getting started](https://otavioabreu27.github.io/reality/getting-started/)** — a step-by-step guide to managing a project's Skills and Rules with `rlt`, including the Reality Manifest workflow.
- **[CHANGELOG.md](CHANGELOG.md)** — release notes for v0.1.0.
- **[CONTRIBUTING.md](CONTRIBUTING.md)** — build, test, and contribution workflow.
- **[GLOSSARY.md](GLOSSARY.md)** — the vocabulary used throughout Reality: **Reality**, **Reality Manifest**, **Current Reality**, **Global Scope**, **Reality Shift**, **Skill**, **Rule**, **Workspace**, **Agent Target**, **Skill Store**, **Editable Skill**, **Projection**, **Binding**, and **Adoption**.
- **[docs/adr/](docs/adr/)** — architecture decisions 0001–0006, including the portable Reality Manifest, the two-scope Current Reality model, brand, closed-reality model, and distribution strategy.
- **[docs/deploy.md](docs/deploy.md)** — maintainer deploy runbook for the deferred public launch steps.

## License

Dual-licensed under `MIT OR Apache-2.0`. You may use Reality under either license, at your option:

- [LICENSE-MIT](LICENSE-MIT)
- [LICENSE-APACHE](LICENSE-APACHE)

Copyright 2026 Otavio Abreu.

---

<p align="center"><strong>Reality</strong> — Every project, its own Reality.</p>
<p align="center">Source and issues at <a href="https://github.com/otavioabreu27/reality">github.com/otavioabreu27/reality</a> · Public home at <a href="https://otavioabreu27.github.io/reality/">otavioabreu27.github.io/reality</a></p>
