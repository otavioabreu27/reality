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

The v0.2.0 release archives are Linux-only for now: Linux x86_64/aarch64 (static musl). macOS arm64/x86_64 builds are temporarily paused while GitHub-hosted macOS runner capacity is unavailable, and the installer retains macOS detection for when those archives return. The installer downloads the matching release archive, verifies its SHA-256 checksum, and installs `rlt` into `~/.local/bin`. Use `--dir <path>` to choose another directory or `--version <version-or-tag>` to pin a release.

### Build from source (optional)

With a stable Rust toolchain and Git installed:

```sh
cargo install --git https://github.com/otavioabreu27/reality
```

> [!NOTE]
> **macOS Gatekeeper caveat** — v0.1 macOS binaries were unsigned and unnotarized; macOS prebuilt archives are temporarily paused for v0.2.0. If you download a release archive through a browser, macOS Gatekeeper may block `rlt` on first launch; open **System Settings → Privacy & Security** and choose **Open Anyway** for `rlt`. The curl installer avoids this because `curl` does not apply the quarantine attribute, and the installer also clears `com.apple.quarantine` defensively when present.

## Quickstart

Run these commands inside your project directory:

```sh
rlt create work
rlt shift work
rlt install owner/repo
```

1. `rlt create work` creates a new, closed **Reality**. Creating a Reality does not change the Current Reality of the Workspace or the Global Scope.
2. `rlt shift work` performs a **Reality Shift**: it binds the current **Workspace** to `work` and projects its Skills and Rules into `.agents/` and `.claude/`. `work` becomes the Workspace's **Current Reality**.
3. `rlt install owner/repo` installs Skills from a local path, Git/GitHub specification, or **Skill Provider** into the Current Reality (`work`) through the **Skill Store**. Local Skills use the same flow, for example `rlt install ./skills/my-skill`, and Skill Providers use an explicit scheme such as `rlt install skillmd:owner/name`.

> [!TIP]
> Once the Workspace is shifted, content commands (`rlt update`, `rlt packages`, `rlt uninstall my-skill`, and `rlt rule add/list/remove`) target the Current Reality automatically. Pass `--reality <name>` only when you want a content command to target another Reality without shifting, for example `rlt packages --reality personal`.

Check what is active with `rlt status`, and detach the Workspace with `rlt off`. If your project already has a `reality.toml`, `rlt create . --shift` discovers it, imports it, and shifts the Workspace in one command. For a complete walkthrough — local, Git/GitHub, and Skill Provider Skills, Editable Skills, Rules, Reality Manifests, updating, removing, and shifting between Realities — read the [Getting started guide](https://otavioabreu27.github.io/reality/getting-started/).

## Auto-Update

`rlt` keeps itself current in interactive terminals. On an eligible invocation it checks at most once every 24 hours for a newer stable GitHub Release, and when one exists it downloads the matching `reality-<target>.tar.xz` archive, verifies its SHA-256 checksum, extracts it with the host `tar -xJf`, validates that `rlt` is a regular executable file, atomically replaces the running binary while preserving its permissions, and re-executes once with the same arguments. The check runs after CLI parsing and before command dispatch, so `rlt prompt`, `--help`, `--version`, and usage errors stay fast and side-effect-free.

Auto-Update is silent and best-effort: any network, cache, checksum, extraction, permission, replacement, or re-exec failure is ignored, and the original command runs with the current binary. It is interactive-only (stderr must be a TTY) and skipped in CI, non-interactive scripts, `--quiet`, `--json`, and debug builds. It supports only the four prebuilt Linux and macOS targets listed in [Install](#install) (the v0.2.0 release temporarily ships Linux x86_64/aarch64 archives only while GitHub-hosted macOS runners are unavailable), reuses the release-hosted `dist-manifest.json` and `reality-<target>.tar.xz` archive, verifies its SHA-256 from the `.sha256` sidecar (falling back to `sha256.sum` only when the sidecar is unavailable or has no checksum token; an invalid sidecar checksum fails the update), and extracts with the host `tar -xJf` using `tar` with xz support, the same convention as the installer. No POSIX shell or other external downloader is required at runtime, and Auto-Update requires no release workflow or raw binary asset changes. Check state is cached atomically in `$XDG_DATA_HOME/reality/update-check.json`, and a best-effort `update.lock` prevents concurrent replacement races.

Pin a version for benchmarks, CI, or reproducible scripts by opting out:

- Set `RLT_NO_AUTO_UPDATE=1` in the shell.
- Or set `auto_update = false` in `$XDG_CONFIG_HOME/reality/config.toml` (default `~/.config/reality/config.toml`); new and existing config files default to `auto_update = true`.

```toml
auto_update = false
```

For tests and developers, `RLT_AUTO_UPDATE_FORCE=1` bypasses only the debug-build and `CI` gates while still honoring TTY, `--quiet`/`--json`, config, and `RLT_NO_AUTO_UPDATE` opt-outs; `RLT_RELEASE_BASE_URL` overrides the release host (default `https://github.com/otavioabreu27/reality`) for mirrors or hermetic tests. The updater sends no authentication token, telemetry, or `POST` request.

> [!WARNING]
> Release archives are verified with SHA-256 checksums published with the release, not cryptographic signatures or a transparency log. Auto-Update ships in v0.2.0; users on v0.1.0 must install v0.2.0 once with the curl installer or a release archive to receive the updater itself, after which stable updates arrive automatically.

## Skill Providers

A **Skill Provider** is an external service or protocol from which Reality acquires Skill packages on explicit request, recording pinned provenance. SkillMD is the first supported Skill Provider. Provider installs use an explicit `<provider>:<owner>/<name>` scheme, so they stay unambiguous next to GitHub shorthand (`owner/repo`), full Git URLs, and local paths:

```sh
rlt install skillmd:owner/name
```

Only the `skillmd` provider id is supported in this release; an unknown provider fails with an error listing supported providers. `--editable` and `--all` apply only to local and Git installs and are rejected for Skill Provider sources, and SkillMD page URLs are not accepted as sugar — use the `skillmd:` scheme.

**Full packages and validation.** Reality fetches the complete SkillMD package — both single-file Skills and multi-file `pack` bundles with scripts, assets, and companion files — validates it, and stores it in the shared **Skill Store** byte-for-byte. A package must contain `SKILL.md` at its root with valid `name` and `description` frontmatter and a frontmatter `name` matching the installed Skill identity. Validation rejects unsafe relative paths (absolute paths, traversal segments, backslashes, control characters, reserved `.git` components, and symlinks; safe relative names may contain `:`), enforces a 200 files and 20 MB total decoded-size limit, verifies any provided per-file SHA-256 and size, and rejects native executable/program payloads while allowing ordinary binary assets such as fonts, images, archives, and PDFs. The Skill identity is the canonical `SKILL.md` name and the provider locator `owner/name` is provenance; invalid names fail clearly instead of being renamed, a same-name collision inside one Reality fails, different Realities may bind different providers or content with the same name, and the Skill Store deduplicates immutable revisions by computed `content_hash` (`sha256:<64 hex>`). Downloaded scripts are never executed during install or update.

**Safety metadata and consent.** Reality displays the provider, locator, pinned `content_hash`, publisher `verified` status, `license`, `ai_audit_verdict` / audit verdict, `security_flags` (capability flags), optional upstream source repository and commit, and any declared `dependencies` in install/update output and in `rlt packages` (human and JSON). A package is risky when any security flag is present or its audit verdict is not exactly `pass`, including missing or unknown verdicts; publisher verification is shown but does not by itself block. Interactive `rlt install` asks for explicit confirmation before installing a risky package (default no). Non-interactive installs, manifest imports/replace/clone, and `rlt update` never prompt and require `--allow-untrusted` for risky packages:

```sh
rlt install skillmd:owner/name --allow-untrusted
```

`--allow-untrusted` is available on `install`, `create` (manifest imports via `--from-file` or `.`, and `--from` cloning), and `update`; it is rejected when creating an empty Reality. Declining or any fetch, validation, integrity, consent, or write failure leaves no partial Reality, Skill Store entry, binding, or projection change; update failures roll back all staged artifacts.

**Closed Realities, offline use, and read-only access.** SkillMD-declared dependencies are never auto-installed: Reality prints a warning when the provider reports dependencies, keeping Realities strictly closed (ADR-0002). After installation, the immutable local store copy with its pinned hash lets `rlt shift`, `rlt off`, projections, `rlt status`, and `rlt packages` work offline; only install, manifest provider resolution, `--from` cloning of provider sources, and `rlt update` contact the provider. The SkillMD adapter uses SkillMD's unversioned public API with default base `https://api.skillmd.com`; a compatible base can be overridden for tests or a proxy with `RLT_SKILLMD_API_BASE`. It performs only read-only `GET` requests, sends no telemetry or install counts, never uses `POST` install endpoints or authentication tokens, and supports no private Skills. `rlt search`, `rlt info`, and publishing to SkillMD are out of scope for this release, and the unversioned API is isolated inside the `skillmd` adapter so future endpoint drift or additional Skill Providers do not change the manifest schema or commands.

**Updating provider Skills.** `rlt update` (all Skills or a named Skill) re-resolves provider sources, validates the complete new package, displays metadata and dependency warnings, requires `--allow-untrusted` if the newly resolved package is risky, and never prompts. Changed content atomically updates the Skill Store, Reality manifest, provenance snapshot, and every bound Projection; unchanged content reports `up to date` with no store or projection mutation (only a changed metadata snapshot is refreshed). A package whose `SKILL.md` name changed is rejected, refusing to rename the Skill; an explicit description override is preserved across updates; and any failure rolls back everything. Old immutable store revisions may remain after update; Reality does not run automatic garbage collection.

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
- `rlt create <new> --from <reality>` clones an existing Reality. Provider-sourced Skills are re-resolved through the provider strategy and verified against the source Reality's pinned `content_hash` (validating the full package and requiring `--allow-untrusted` for risky packages without prompting), then stored immutably with rollback so a clone never silently inherits missing or stale provider content. Git, `local-store`, and `editable` sources keep their existing copy/share behavior.
- Skills can be `git` (fetched from upstream at the pinned `commit`, or `git_ref`, or the default branch), `local-store` (a relative or absolute `origin` copied into the Skill Store), `editable` (a relative or absolute `path` linked directly), or `provider` (acquired through a **Skill Provider** such as `skillmd` from a `provider` id and `locator`, with an optional pinned `content_hash` verified on import and always emitted by export; risky provider imports require `--allow-untrusted`). Stored Rules travel inline as Markdown `content` with `kind = "store"`; Editable Rules use `kind = "editable"` and `path`. Every Skill and Rule entry requires an explicit `kind`, and unknown fields, absent kinds, and legacy nested `source` shapes are rejected. Local-store and Editable Skills are validated as Skill packages (required `SKILL.md` frontmatter and matching `name`), and omitted descriptions derive from `SKILL.md`. Exported Git entries record their resolved `commit` and available hashes in the single file — there is no separate lockfile. Provider entries include their resolved provider id, locator, and pinned `content_hash`.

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

[[skills]]
name = "skillmd-skill"
kind = "provider"
provider = "skillmd"
locator = "owner/name"
content_hash = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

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
- **Skills** — target the Workspace's **Current Reality** by default after a shift; install from local directories, Git/GitHub repositories, multi-Skill repositories (`--all`), or **Skill Providers** such as SkillMD (`rlt install skillmd:owner/name`); link an **Editable Skill** from its authoring directory with `--editable`; update Git-backed and Skill Provider Skills, uninstall them, and list installed packages including provider provenance metadata. Content commands accept optional `--reality <name>` as an explicit override or `--global` for the Global Scope.
- **Rules** — add, list, and remove persistent Markdown **Rules** bound to a Reality; Rules project as `rlt-<slug>.md`. Stored Rules travel inline in a Reality Manifest, while Editable Rules travel as path dependencies.
- **Workspace Binding and Projection** — shift a Workspace to a Reality, inspect or detach it, and target `.agents`-compatible agents, Claude Code, or the opt-in Codex local override. Projected files are symlinks ignored through `.git/info/exclude`, so repository-tracked files stay untouched.
- **Portability** — export a portable Reality Manifest with `rlt export <reality> --output reality.toml` (or pure TOML on stdout), clone a Reality into an independent copy with `--from` (provider sources re-resolved and verified against their pinned `content_hash`), import or reconcile a manifest with `rlt create .`/`--from-file`, and reproduce Git sources at their pinned `commit` and Skill Provider sources at their pinned `content_hash`.
- **Adoption and Global Scope** — `rlt init` snapshots and adopts unmanaged global Skills and Rules into a managed Reality (`pre-reality-global` snapshot); `rlt adopt` sweeps newly added unmanaged global items; the explicit, reversible **Global Scope** starts unset and is managed with `rlt shift <reality> --global`, content commands with `--global`, `rlt status --global`, and `rlt off --global`, while `rlt global restore` restores the snapshot.
- **Auditing and shell integration** — `rlt doctor --fix` audits Realities, Skill Store references, Workspace bindings, and Git exclusions; `rlt prompt` renders the Current Reality quickly with `{reality}` in its format string; `rlt completions bash|zsh|fish` generates completions with dynamic Reality names. `--json` and `--quiet` support scripting.
- **Auto-Update** — interactive invocations check at most once every 24 hours for a newer stable release, verify its SHA-256 checksum, atomically replace `rlt`, and re-execute once with the same arguments; silent and best-effort, with opt-outs via `RLT_NO_AUTO_UPDATE=1` or `auto_update = false` and automatic skips in CI, non-interactive, `--quiet`, `--json`, and debug builds.

## Documentation

- **[Getting started](https://otavioabreu27.github.io/reality/getting-started/)** — a step-by-step guide to managing a project's Skills and Rules with `rlt`, including the Reality Manifest workflow.
- **[CHANGELOG.md](CHANGELOG.md)** — release notes for v0.2.0, v0.1.0, and unreleased changes.
- **[CONTRIBUTING.md](CONTRIBUTING.md)** — build, test, and contribution workflow.
- **[GLOSSARY.md](GLOSSARY.md)** — the vocabulary used throughout Reality: **Reality**, **Reality Manifest**, **Current Reality**, **Global Scope**, **Reality Shift**, **Skill**, **Rule**, **Workspace**, **Agent Target**, **Skill Store**, **Skill Provider**, **Editable Skill**, **Projection**, **Binding**, and **Adoption**.
- **[docs/adr/](docs/adr/)** — architecture decisions 0001–0008, including the portable Reality Manifest, the Skill Provider strategy and SkillMD adapter (ADR-0007), Auto-Update (ADR-0008), the two-scope Current Reality model, brand, closed-reality model, and distribution strategy.
- **[docs/deploy.md](docs/deploy.md)** — maintainer release and deployment runbook for the current public state and next release steps.

## License

Dual-licensed under `MIT OR Apache-2.0`. You may use Reality under either license, at your option:

- [LICENSE-MIT](LICENSE-MIT)
- [LICENSE-APACHE](LICENSE-APACHE)

Copyright 2026 Otavio Abreu.

---

<p align="center"><strong>Reality</strong> — Every project, its own Reality.</p>
<p align="center">Source and issues at <a href="https://github.com/otavioabreu27/reality">github.com/otavioabreu27/reality</a> · Public home at <a href="https://otavioabreu27.github.io/reality/">otavioabreu27.github.io/reality</a></p>
