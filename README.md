<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme-hero-dark.png">
    <img src="docs/assets/readme-hero-light.png" alt="Reality — Every project, its own Reality. Isolated Skills, Rules, and Subagents for AI coding agents." width="880">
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

<p align="center"><strong>Reality (<code>rlt</code>) gives every project its own isolated collection of AI coding agent Skills, Rules, and Subagents — shift your Workspace between Realities without leaking context from one project to another, and project natively to every major vendor.</strong></p>

## Why Reality

AI coding agents discover Skills, Rules, and Subagents by merging user-global directories with each project's directories. Without isolation, every project sees every globally installed capability, and two projects open side by side share the same context. Reality keeps global Agent Target directories empty by default and projects only the Skills, Rules, and Subagents of the Current Reality into each bound Workspace, hidden from Git. One Reality works across Claude Code, Codex, Gemini, DeepSeek, Cursor, and generic `.agents`-compatible agents, and external Sources refresh to their shared latest revision automatically on shift. Open as many projects as you like — each one stays in its own Reality.

## Isolation at a glance

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme-diagram-dark.png">
    <img src="docs/assets/readme-diagram-light.png" alt="Diagram: a shared Skill Store and Source snapshots feed the work and personal Realities; a Reality Shift projects only one Reality into each Workspace's Agent Target directories, while global Agent Target directories stay empty by default." width="860">
  </picture>
</p>

A shared **Skill Store** caches immutable content snapshots once. Each **Reality** owns an explicit set of Skills, Rules, and Subagents, plus shared external **Sources**, and each **Workspace** is bound to at most one **Reality** through a **Binding**. A **Reality Shift** refreshes external Sources to their shared latest revision and materializes a non-destructive **Projection** of symlinks and managed files into the Workspace's Agent Target directories, hidden from Git through `.git/info/exclude`. Content is split cleanly into **Manual** content (owned and editable in the Reality, never auto-updated) and **External** content (immutable snapshots from Sources that always track the shared latest revision).

## Install

### Curl installer (recommended)

```sh
curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh
```

The v0.3.0 release archives are Linux-only for now: Linux x86_64/aarch64 (static musl). macOS arm64/x86_64 builds are temporarily paused while GitHub-hosted macOS runner capacity is unavailable, and the installer retains macOS detection for when those archives return. The installer downloads the matching release archive, verifies its SHA-256 checksum, and installs `rlt` into `~/.local/bin`. Use `--dir <path>` to choose another directory or `--version <version-or-tag>` to pin a release.

### Build from source (optional)

With a stable Rust toolchain and Git installed:

```sh
cargo install --git https://github.com/otavioabreu27/reality
```

> [!NOTE]
> **macOS Gatekeeper caveat** — v0.1 macOS binaries were unsigned and unnotarized; macOS prebuilt archives are temporarily paused for v0.3.0. If you download a release archive through a browser, macOS Gatekeeper may block `rlt` on first launch; open **System Settings → Privacy & Security** and choose **Open Anyway** for `rlt`. The curl installer avoids this because `curl` does not apply the quarantine attribute, and the installer also clears `com.apple.quarantine` defensively when present.

## Quickstart

Run these commands inside your project directory:

```sh
rlt create work
rlt shift work
rlt install owner/repo
```

1. `rlt create work` creates a new, closed **Reality**. Creating a Reality does not change the Current Reality of the Workspace or the Global Scope.
2. `rlt shift work` performs a **Reality Shift**: it binds the current **Workspace** to `work`, refreshes any external **Sources** to their shared latest revision, and projects its Skills, Rules, and Subagents into the Agent Target directories. `work` becomes the Workspace's **Current Reality**.
3. `rlt install owner/repo` installs external Skills from a Git/GitHub repository into the Current Reality (`work`) as immutable snapshots that track the shared latest Source revision and auto-refresh on `rlt shift`. Local directories use the **Manual Content** lifecycle instead: `rlt install ./skills/my-skill` stores a manual copy that is never auto-updated (use `rlt install --editable ./skills/my-skill` to link it directly). Skill Providers use an explicit scheme such as `rlt install skillmd:owner/name` and are external Sources that track shared latest as well.

> [!TIP]
> Once the Workspace is shifted, content commands (`rlt update`, `rlt packages`, `rlt uninstall my-skill`, `rlt rule add/list/remove`, `rlt subagent add/list/remove`, and `rlt plugin add/list/remove/update`) target the Current Reality automatically. Pass `--reality <name>` only when you want a content command to target another Reality without shifting, for example `rlt packages --reality personal`.

Check what is active with `rlt status`, and detach the Workspace with `rlt off`. If your project already has a `reality.toml`, `rlt create . --shift` discovers it, imports it, and shifts the Workspace in one command. For a complete walkthrough — local, Git/GitHub, Skill Provider, and Plugin Source Skills/Subagents, Editable content, Rules, shared Sources, Reality Manifests, updating, removing, and shifting between Realities — read the [Getting started guide](https://otavioabreu27.github.io/reality/getting-started/).

## Cross-vendor Agent Targets

Every built-in **Agent Target** participates by default, with **shared-path deduplication** whenever adapters emit the same relative path. All projected symlinks and managed generated files are recorded in the binding, covered in `.git/info/exclude`, and reconciled non-destructively. Pass `--target <target>` (repeatable) to narrow a Workspace or Global Scope binding to a subset; `rlt status` and `rlt doctor` report targets, projected paths, and collisions. Generated files such as Codex TOML Subagents and the synthesized `AGENTS.override.md` are managed transactionally and collision-safe — repository-tracked or unmanaged destinations are never overwritten.

| Agent Target | Skills | Rules | Subagents |
| --- | --- | --- | --- |
| `agents` | `.agents/skills/<name>/` | `.agents/rules/<slug>.md` | `.agents/agents/<name>.md` |
| `claude` | `.claude/skills/<name>/` | `.claude/rules/<slug>.md` | `.claude/agents/<name>.md` |
| `codex` | `.agents/skills/<name>/` | synthesized `AGENTS.override.md` (merges the workspace `AGENTS.md`) | `.codex/agents/<name>.toml` |
| `gemini` | `.agents/skills/<name>/` | `.agents/rules/<slug>.md` | `.gemini/agents/<name>.md` |
| `deepseek` | `.agents/skills/<name>/` | `.agents/rules/<slug>.md` | `.deepseek/agents/<name>.md` |
| `cursor` | `.agents/skills/<name>/` | `.agents/rules/<slug>.md` | `.cursor/agents/<name>.md` |

Markdown Subagents use the generic `.agents/agents/`, Claude `.claude/agents/`, Gemini `.gemini/agents/`, DeepSeek `.deepseek/agents/`, and Cursor `.cursor/agents/` paths with `name`/`description` frontmatter and the instruction body. Codex renders native TOML with `name`, `description`, and `developer_instructions`; its `AGENTS.override.md` rule synthesis is Workspace-only because it merges the repository's `AGENTS.md`, while shared Skills and `.codex/agents/` Subagents also project in the Global Scope. Adding a future vendor is an adapter, not a domain, Manifest, or CLI rewrite. Rules always project as `<slug>.md` in rule-directory targets with no namespace prefix, and `rlt rule add --name <slug>` explicitly overrides the normalized slug.

## Subagents

A **Subagent** is a first-class Reality content type: a named, reusable delegation definition with canonical Markdown frontmatter `name` and `description` plus a non-empty instruction body. Names must be safe unique slugs (`<= 64` ASCII letters, digits, `-`, or `_`). Source-specific fields such as `model`, `is_background`, `readonly`, or `tools` are vendor-specific, normalized out of the canonical model, and dropped when rendering; target adapters own native output fields so Cursor-specific metadata does not break other runtimes. The instruction body is preserved semantically.

```markdown
---
name: reviewer
description: Reviews pull requests for correctness
---

# Reviewer

Review changes carefully and report concrete issues.
```

```sh
rlt subagent add ./agents/reviewer.md
rlt subagent add ./agents/reviewer.md --editable --reality work
rlt subagent list
rlt subagent remove reviewer
```

`rlt subagent add <path>` stores a canonical copy by default; `--editable` links the local authoring source and regenerates canonical rendered target content whenever projections are refreshed (for example on `rlt shift`), so vendor-specific source fields never leak into any target; `--name` overrides the canonical name for stored manual entries, while editable Subagents must match their frontmatter `name` (a mismatched `--name` is rejected); `--reality`/`--global` select the Reality scope. `rlt subagent list` and `rlt subagent remove <name>` list and remove entries (removal never deletes an editable source). Subagents appear in `rlt status`, `rlt doctor`, `rlt packages` (human and JSON with target paths and provenance), and in portable manifests under `[[subagents]]` with `kind = "manual"`, `kind = "editable"`, or `kind = "source"`.

## Rules

Rules are persistent Markdown instruction documents bound to a Reality. Add, list, and remove them with:

```sh
rlt rule add ./rules/style.md
rlt rule add ./rules/style.md --name pstack-models
rlt rule list
rlt rule remove style
```

The projected Rule filename defaults to `<slug>.md` (for example `pstack-models.md`), with `--name <slug>` as the slug override and no namespace prefix anywhere. A collision with a repository-tracked or unmanaged destination is never overwritten: the colliding destination is skipped, reported by `rlt shift`/status, and audited by `rlt doctor`. Rules travel in portable manifests as `kind = "manual"` inline `content`, `kind = "editable"` linked `path`, or `kind = "source"` external entries. Rules are not subject to prefix rewriting; the legacy prefixed naming and its compatibility mode are removed with no backward compatibility.

## Manual and external content lifecycles

Every piece of content is explicitly one of two lifecycles:

- **Manual and editable content** belongs to the Reality and stays editable: `rlt install <local-dir>` creates a manual stored Skill, `rlt install --editable <local-dir>` links an Editable Skill, and `rlt rule add` / `rlt subagent add` (with optional `--editable`) create manual or editable Rules and Subagents. Source refresh never auto-updates, overwrites, or deletes manual/editable content.
- **External content** comes from a **Source** — a Git repository (`rlt install owner/repo`), a **Skill Provider** (`rlt install skillmd:owner/name`), or a **Plugin Source** (`rlt plugin add ...`). External content is resolved into an immutable snapshot and always tracks the shared latest revision of its Source, with provenance, `revision`, `content_hash`, and `snapshot_hash` recorded for audit and rollback. External entries live in an internal Reality manifest keyed by Source identity, not a per-Reality pin.

Shared Source state is stored under `$XDG_DATA_HOME/reality/sources/registry.json` with one latest pointer per Source identity and immutable snapshots under `$XDG_DATA_HOME/reality/store` (`store/sources/<source-key>/<snapshot-hash>.json` plus content-addressed component copies). `rlt shift` refreshes every external Source referenced by the target Reality (Workspace and Global Scope) before projecting; `rlt update [name]` triggers the same shared engine explicitly for all external Sources in the Reality or one named external entry, and rejects manual/editable targets. When any Reality resolves a newer revision, every Reality referencing that same Source reconciles its manifest and bound projections atomically in one transaction; already-latest shifts reuse the shared snapshot without a redundant fetch and become a no-op. Fresh fetches are stored once and shared; failures roll back manifests, snapshots, store entries, bindings, and projections together.

Offline and failure behavior is deliberate: if upstream is unreachable, `rlt shift`/`rlt update` falls back to the latest cached snapshot, prints a warning, and reports status `offline-fallback` in status, plugin list, packages JSON, and doctor; if no cached snapshot exists for a required Source, the command fails cleanly before mutating manifests, store state, or projections. Validation and integrity failures always abort and roll back. `rlt status`, `rlt doctor`, and `rlt packages` expose lifecycle, source/provenance, revision, snapshot status, warnings, component counts, and target paths in human and JSON output. Removing an entry or Reality prunes only its own references and projections, leaving shared snapshot caches available to other Realities.

## Plugin Sources and full pstack

A **Plugin Source** is a Source that exposes a complete plugin bundle of Skills, Rules, and Subagents. `rlt plugin add` (alias `install`) accepts a local bundle path, Git URL, or `owner/repo` shorthand, with `--subpath <path>`, `--ref <git-ref>`, `--component <name>` (repeatable or comma-separated), and `--reality`/`--global`; `rlt plugin list`, `rlt plugin remove` (alias `uninstall`), and `rlt plugin update [<name>]` (alias `refresh`) manage it; `plugin update` refreshes the named Plugin Source or all Plugin Sources in the Reality without touching unrelated Git or provider Sources. Discovery checks `plugin.json`, `.cursor-plugin/plugin.json`, and `.claude-plugin/plugin.json` for `name`/`description` and optional `skills`/`agents`/`rules` paths, and/or standard `skills/`, `agents/`, and `rules/` directories. Symlinks, traversal, duplicates, malformed manifests or frontmatter, and collisions with existing manual or external content are rejected structurally. Re-adding a Plugin Source reconciles its exact component set; refresh adds, updates, and removes upstream components across every referencing Reality, while removal deletes only that Source's components and never touches manual/editable content, other Realities, or shared caches.

```sh
rlt plugin add owner/repo --subpath pstack
rlt plugin add ./local-plugin --component review-skill,reviewer
rlt plugin list
rlt plugin update
rlt plugin remove pstack
```

For the **pstack** plugin, a Plugin Source pointing at its repository subdirectory installs the full bundle in one step — all 60 Skills plus the `poteto-agent` and `comment-sicko` Subagents and any repository Rules — with no Claude marketplace plugin required:

```sh
rlt plugin add owner/repo --subpath pstack
rlt rule add ./pstack-models.md --name pstack-models
rlt rule add ./pstack-target-adapters.md --name pstack-target-adapters
```

The plugin's Skills, Subagents, and Rules are immutable external snapshots projected through every Agent Target adapter, with Subagents rendered natively for Claude, Codex, Gemini, DeepSeek, Cursor, and generic `.agents` layouts; vendor-specific fields in the source definitions are normalized and dropped. pstack's model roles and target adapter guidance stay as manual, editable Rules inside the Reality (exact names such as `pstack-models.md` and `pstack-target-adapters.md`), so plugin updates never overwrite your model/adapter tuning and no marketplace plugin install is needed.

## Skill Providers

A **Skill Provider** is an external service or protocol from which Reality acquires Skill packages on explicit request, recording provenance while tracking the shared latest revision. SkillMD is the first supported Skill Provider. Provider installs use an explicit `<provider>:<owner>/<name>` scheme, so they stay unambiguous next to GitHub shorthand (`owner/repo`), full Git URLs, and local paths:

```sh
rlt install skillmd:owner/name
```

Only the `skillmd` provider id is supported in this release; an unknown provider fails with an error listing supported providers. `--editable` and `--all` apply only to local and Git installs and are rejected for Skill Provider sources, and SkillMD page URLs are not accepted as sugar — use the `skillmd:` scheme.

**Full packages and validation.** Reality fetches the complete SkillMD package — both single-file Skills and multi-file `pack` bundles with scripts, assets, and companion files — validates it, and stores it in the shared **Skill Store** byte-for-byte under its computed `content_hash`. A package must contain `SKILL.md` at its root with valid `name` and `description` frontmatter and a frontmatter `name` matching the installed Skill identity. Validation rejects unsafe relative paths (absolute paths, traversal segments, backslashes, control characters, reserved `.git` components, and symlinks; safe relative names may contain `:`), enforces a 200 files and 20 MB total decoded-size limit, verifies any provided per-file SHA-256 and size, and rejects native executable/program payloads while allowing ordinary binary assets such as fonts, images, archives, and PDFs. The Skill identity is the canonical `SKILL.md` name and the provider locator `owner/name` is provenance; invalid names fail clearly instead of being renamed, a same-name collision inside one Reality fails, different Realities may bind different providers or content with the same name, and the Skill Store deduplicates immutable revisions by computed `content_hash` (`sha256:<64 hex>`). Downloaded scripts are never executed during install or update.

**Safety metadata and user-owned trust.** Reality displays the provider, locator, `content_hash`, publisher `verified` status, `license`, `ai_audit_verdict` / audit verdict, `security_flags` (capability flags), optional upstream source repository and commit, and any declared `dependencies` in install/update output and in `rlt packages` (human and JSON). A package is risky when any security flag is present or its audit verdict is not exactly `pass`, including missing or unknown verdicts; publisher verification is shown but does not by itself block. Trust is user-owned: there is no separate trust prompt or consent gate, so risky packages install and update with a clear warning and recorded provenance. Any fetch, validation, integrity, or write failure leaves no partial Reality, Skill Store entry, snapshot, binding, or projection change; all staged artifacts roll back atomically.

**Closed Realities, offline use, and read-only access.** SkillMD-declared dependencies are never auto-installed: Reality prints a warning when the provider reports dependencies, keeping Realities strictly closed (ADR-0002). After installation, the immutable local snapshot lets `rlt off`, projections, `rlt status`, and `rlt packages` work offline; `rlt shift` and `rlt update` refresh from upstream when available and fall back to the latest cached snapshot with a warning when not, failing cleanly if no cached snapshot exists. The SkillMD adapter uses SkillMD's unversioned public API with default base `https://api.skillmd.com`; a compatible base can be overridden for tests or a proxy with `RLT_SKILLMD_API_BASE`. It performs only read-only `GET` requests, sends no telemetry or install counts, never uses `POST` install endpoints or authentication tokens, and supports no private Skills. `rlt search`, `rlt info`, and publishing to SkillMD are out of scope for this release, and the unversioned API is isolated inside the `skillmd` adapter so future endpoint drift or additional Skill Providers do not change the manifest schema or commands.

**Updating provider Skills.** `rlt shift` and `rlt update` (all external content or a named entry) re-resolve provider Sources through the same shared latest engine, validate the complete new package, display metadata and dependency warnings, and propagate the newer snapshot to every Reality referencing that provider Source. Changed content atomically updates the Skill Store, Reality manifests, provenance snapshots, and every bound Projection; unchanged content reports `up to date` with no store or projection mutation. A package whose `SKILL.md` name changed is rejected, refusing to rename the Skill; an explicit description override is preserved across updates; and any failure rolls back everything. Old immutable snapshots may remain after an update; Reality does not run automatic garbage collection.

## Reality Manifest

A **Reality Manifest** is a portable, declarative `reality.toml` file you can commit to a project. It describes a Reality's Skills, Rules, Subagents, and external Sources, and recreates or reconciles that Reality on another machine or Workspace. The current portable schema is `schema_version = 2`:

```sh
rlt export work --output reality.toml
rlt create .
rlt create --from-file=<path> --name work-copy
rlt create . --replace
rlt create . --shift
```

- `rlt export work --output reality.toml` writes the portable manifest; `rlt export <reality> --output reality.toml` is the same form for any Reality. Without `--output`, `rlt export work` writes pure TOML to stdout. Exports contain no Skill Store or snapshot-cache paths, `resolved_path`, `created_at`, or resolved external revisions/hashes.
- `rlt create .` discovers the nearest `reality.toml` from the current directory up to the Git repository root (or filesystem root outside Git) and fails clearly when none is found. `rlt create --from-file=<path>` reads an explicit manifest; `--file` remains a silent alias for `--from-file`, and `--name <reality>` overrides the manifest `name`. Relative paths resolve from the manifest's directory.
- Importing creates the Reality without shifting the Workspace by default. `--replace` reconciles an existing Reality to the manifest as exact desired state, adding, updating, and removing Skills, Rules, Subagents, and Source references and refreshing Projections; `--shift` opts into a Workspace Reality Shift after success (compose them as `rlt create . --replace --shift`). Neither ever modifies the Global Scope.
- `rlt create <new> --from <reality>` clones an existing Reality. Manual and editable content, shared Source references, and their immutable snapshots are preserved without network access or re-pinning; cloning fails clearly when shared snapshot content is missing, and the next `rlt shift`/`rlt update` refreshes Source latest. There is no separate lockfile, and there is no backward compatibility with legacy manifest kinds, pins, nested source shapes, or old schema versions; use the latest `rlt`.
- Every Skill, Rule, and Subagent entry requires an explicit `kind`: `kind = "manual"` (user-owned: `origin` for Skills, inline `content` for Rules and Subagents), `kind = "editable"` (`path` linked directly), or `kind = "source"` (`source = "<declared-id>"`, always following the shared latest Source revision). External Sources are declared once under `[[sources]]` as `kind = "git"` (`url`, optional `git_ref`, `subpath`, `components`), `kind = "provider"` (`provider`, `locator`), or `kind = "plugin"` (`url` or `path`, optional `git_ref`, `subpath`, `components`). Unknown fields, absent or unknown kinds, unknown source references, unsupported schema versions, duplicate entries, and malformed manual content are rejected.
- Manual and editable Skills are validated as Skill packages (`SKILL.md` frontmatter with matching `name` and `description`) and manual/editable Subagents must be valid canonical Markdown definitions.

```toml
schema_version = 2
name = "work"
description = "Project Skills, Rules, and Subagents"

[[sources]]
id = "skillmd-src"
kind = "provider"
provider = "skillmd"
locator = "owner/name"

[[sources]]
id = "pstack-src"
kind = "plugin"
url = "https://github.com/owner/repo"
subpath = "pstack"

[[skills]]
name = "manual-skill"
kind = "manual"
origin = "skills/manual-skill"

[[skills]]
name = "editable-skill"
kind = "editable"
path = "skills/editable-skill"

[[skills]]
name = "provider-skill"
kind = "source"
source = "skillmd-src"

[[rules]]
slug = "style"
kind = "manual"
content = "# Style\n\nFollow the project style guide.\n"

[[rules]]
slug = "editable-rule"
kind = "editable"
path = "rules/editable-rule.md"

[[subagents]]
name = "reviewer"
kind = "manual"
content = "---\nname: reviewer\ndescription: Reviews pull requests\n---\n\n# Reviewer\n\nReview carefully.\n"

[[subagents]]
name = "poteto-agent"
kind = "source"
source = "pstack-src"
```

[Getting started](https://otavioabreu27.github.io/reality/getting-started/#manifest) covers the full workflow, including Editable sources, Subagents, Plugin Sources, and reconciliation.

## Global Scope

The **Global Scope** is the explicit machine-global scope for one Reality. It starts unset, and global **Agent Target** directories (`~/.agents/`, `~/.claude/`, `~/.codex/`, `~/.gemini/`, `~/.deepseek/`, `~/.cursor/`) stay empty by default, so a fresh installation never leaks Skills, Rules, or Subagents into every project.

Opt in deliberately with `rlt shift <reality> --global`, for example:

```sh
rlt shift work --global
```

> [!WARNING]
> While the Global Scope is active, AI coding agents union global directories with every Workspace's Current Reality. Projected Skills, Rules, and Subagents appear in every project until you return to strict per-Workspace isolation.

This refreshes `work`'s external Sources, projects its Skills, Rules, and Subagents into the global Agent Target directories, and prints a leakage warning. It does not bind or change the Current Reality of the Workspace. Pass `--target` to choose any subset of the built-in Agent Targets explicitly; Codex's `AGENTS.override.md` rule synthesis is Workspace-only while its shared Skills and `.codex/agents/` Subagents project globally like other targets.

While the Global Scope is active, content commands with `--global` target its Current Reality, for example `rlt install owner/repo --global`, `rlt update --global`, `rlt packages --global`, `rlt rule list --global`, `rlt subagent list --global`, `rlt plugin list --global`, and `rlt shift work --global`. `--global` cannot be combined with `--reality`.

Inspect the Global Scope with `rlt status --global` (or `rlt status --global --json`) and return to strict per-Workspace isolation with:

```sh
rlt off --global
```

`rlt off --global` removes the global Projection and leaves the Global Scope unset; repeating it is a safe no-op. `rlt global restore` restores real global files from the `pre-reality-global` snapshot created by `rlt init`, unprojecting managed Global Scope links first. `rlt init` and `rlt adopt` perform **Adoption** of unmanaged global Skills and Rules into a managed Reality.

## Auto-Update

`rlt` keeps itself current in interactive terminals. On an eligible invocation it checks at most once every 24 hours for a newer stable GitHub Release, and when one exists it downloads the matching `reality-<target>.tar.xz` archive, verifies its SHA-256 checksum, extracts it with the host `tar -xJf`, validates that `rlt` is a regular executable file, atomically replaces the running binary while preserving its permissions, and re-executes once with the same arguments. The check runs after CLI parsing and before command dispatch, so `rlt prompt`, `--help`, `--version`, and usage errors stay fast and side-effect-free.

Auto-Update is silent and best-effort: any network, cache, checksum, extraction, permission, replacement, or re-exec failure is ignored, and the original command runs with the current binary. It is interactive-only (stderr must be a TTY) and skipped in CI, non-interactive scripts, `--quiet`, `--json`, and debug builds. It supports only the four prebuilt Linux and macOS targets listed in [Install](#install) (the v0.3.0 release temporarily ships Linux x86_64/aarch64 archives only while GitHub-hosted macOS runners are unavailable), reuses the release-hosted `dist-manifest.json` and `reality-<target>.tar.xz` archive, verifies its SHA-256 from the `.sha256` sidecar (falling back to `sha256.sum` only when the sidecar is unavailable or has no checksum token; an invalid sidecar checksum fails the update), and extracts with the host `tar -xJf` using `tar` with xz support, the same convention as the installer. No POSIX shell or other external downloader is required at runtime, and Auto-Update requires no release workflow or raw binary asset changes. Check state is cached atomically in `$XDG_DATA_HOME/reality/update-check.json`, and a best-effort `update.lock` prevents concurrent replacement races. Auto-Update refreshes only the binary; Reality content Sources refresh through the separate shared latest lifecycle on `rlt shift`/`rlt update`.

Pin a version for benchmarks, CI, or reproducible scripts by opting out:

- Set `RLT_NO_AUTO_UPDATE=1` in the shell.
- Or set `auto_update = false` in `$XDG_CONFIG_HOME/reality/config.toml` (default `~/.config/reality/config.toml`); new and existing config files default to `auto_update = true`.

```toml
auto_update = false
```

For tests and developers, `RLT_AUTO_UPDATE_FORCE=1` bypasses only the debug-build and `CI` gates while still honoring TTY, `--quiet`/`--json`, config, and `RLT_NO_AUTO_UPDATE` opt-outs; `RLT_RELEASE_BASE_URL` overrides the release host (default `https://github.com/otavioabreu27/reality`) for mirrors or hermetic tests. The updater sends no authentication token, telemetry, or `POST` request.

> [!WARNING]
> Release archives are verified with SHA-256 checksums published with the release, not cryptographic signatures or a transparency log. Auto-Update ships in v0.2.0; users on v0.1.0 must install v0.2.0 once with the curl installer or a release archive to receive the updater itself, after which stable updates arrive automatically.

## What `rlt` can do

- **Reality lifecycle** — create Realities empty, by cloning another Reality with `--from`, or by importing a portable **Reality Manifest** with `rlt create --from-file=<path>` or `rlt create .`; override the imported name with `--name`, reconcile an existing Reality with `--replace`, and opt into a Workspace Reality Shift with `--shift`; list and remove Realities. Creating a Reality never shifts the Workspace or Global Scope unless `--shift` is passed.
- **Skills** — target the Workspace's **Current Reality** by default after a shift; install manual stored Skills from local directories or external Skills from Git/GitHub repositories, multi-Skill repositories (`--all`), or **Skill Providers** such as SkillMD (`rlt install skillmd:owner/name`); link an **Editable Skill** from its authoring directory with `--editable`; refresh external Sources with `rlt update` or `rlt shift`, uninstall Skills, and list installed packages including provenance metadata. Content commands accept optional `--reality <name>` as an explicit override or `--global` for the Global Scope.
- **Rules** — add, list, and remove persistent Markdown **Rules** bound to a Reality; Rules project as `<slug>.md` in rule-directory targets, with `--name` as the slug override and non-destructive collision handling. Rules travel in manifests as manual inline `content`, editable `path`, or external `source` entries.
- **Subagents** — add, list, and remove canonical Markdown **Subagents** with `rlt subagent add/list/remove` (`--editable`, `--name`, `--reality`/`--global`); editable Subagents re-render canonical content on projection refresh and require their entry name to match frontmatter, while stored manual entries may use `--name`; Subagents render natively for every Agent Target (Markdown frontmatter + body, or Codex TOML with `developer_instructions`) and are reported by status/doctor/packages/JSON and manifest round-trips.
- **Agent Target adapters and Projection** — project Skills, Rules, and Subagents to all six built-in targets with shared-path deduplication, `--target` narrowing, non-destructive collision handling, managed generated files, and `.git/info/exclude`; adding a future vendor is an adapter.
- **Manual vs External Sources** — keep manual/editable content user-owned and untouched while external Git, Skill Provider, and Plugin Sources resolve into immutable snapshots under `$XDG_DATA_HOME/reality/store` and share latest pointers in `$XDG_DATA_HOME/reality/sources/registry.json`. `rlt shift` and `rlt update` refresh to shared latest, reconcile every referencing Reality and bound projection atomically, fall back to the latest cached snapshot with warnings offline, and fail cleanly with no cache.
- **Plugin Sources and pstack** — install full plugin bundles with `rlt plugin add/list/remove/update` (`--subpath`, `--ref`, `--component`, `--reality`/`--global`); `plugin.json`, `.cursor-plugin/plugin.json`, and `.claude-plugin/plugin.json` plus standard `skills/`, `agents/`, and `rules/` layouts are supported. The full pstack plugin (60 Skills plus `poteto-agent`, `comment-sicko`, and repository Rules) installs through a Reality with no Claude marketplace needed, while manual Rules such as `pstack-models.md` and `pstack-target-adapters.md` stay editable and are never overwritten by plugin refresh.
- **Trust, safety, and audit** — structural validation (safe names/paths, frontmatter, duplicate and collision detection), non-destructive projection, immutable third-party snapshots, transactional rollback, and user-owned trust with no separate trust prompt; `rlt doctor --fix` audits Realities, Source snapshots, content sources, Subagents, Bindings, projections, and Git exclusions; `rlt prompt` and `rlt completions bash|zsh|fish` remain available, and `--json`/`--quiet` support scripting.
- **Portability** — export schema_version = 2 manifests with `rlt export <reality> --output reality.toml` (or pure TOML on stdout), clone a Reality into an independent copy with `--from`, and import or reconcile a manifest with `rlt create .`/`--from-file`. No backward compatibility shims exist; always use the latest `rlt`.
- **Distribution and Auto-Update** — interactive invocations check at most once every 24 hours for a newer stable release, verify its SHA-256 checksum, atomically replace `rlt`, and re-execute once with the same arguments; silent and best-effort, with opt-outs via `RLT_NO_AUTO_UPDATE=1` or `auto_update = false` and automatic skips in CI, non-interactive, `--quiet`, `--json`, and debug builds.

## Documentation

- **[Getting started](https://otavioabreu27.github.io/reality/getting-started/)** — a step-by-step guide to managing a project's Skills, Rules, and Subagents with `rlt`, including cross-vendor targets, Subagents, Plugin Sources/pstack, shared Sources, and the Reality Manifest workflow.
- **[CHANGELOG.md](CHANGELOG.md)** — release notes for v0.3.0, v0.2.0, v0.1.0, and unreleased changes.
- **[CONTRIBUTING.md](CONTRIBUTING.md)** — build, test, and contribution workflow.
- **[GLOSSARY.md](GLOSSARY.md)** — the vocabulary used throughout Reality: **Reality**, **Reality Manifest**, **Current Reality**, **Global Scope**, **Reality Shift**, **Skill**, **Rule**, **Subagent**, **Workspace**, **Agent Target**, **Skill Store**, **Skill Provider**, **Source**, **Plugin Source**, **Manual Content**, **External Content**, **Editable Skill**, **Projection**, **Binding**, and **Adoption**.
- **[docs/adr/](docs/adr/)** — architecture decisions 0001–0010, including the portable schema_version = 2 Reality Manifest (ADR-0006), the Skill Provider strategy and SkillMD adapter (ADR-0007), Auto-Update (ADR-0008), cross-vendor Agent Target adapters and Subagents (ADR-0009), shared Source lifecycle and latest propagation (ADR-0010), the two-scope Current Reality model, brand, closed-reality model, and distribution strategy.
- **[docs/deploy.md](docs/deploy.md)** — maintainer release and deployment runbook for the current public state and next release steps.

## License

Dual-licensed under `MIT OR Apache-2.0`. You may use Reality under either license, at your option:

- [LICENSE-MIT](LICENSE-MIT)
- [LICENSE-APACHE](LICENSE-APACHE)

Copyright 2026 Otavio Abreu.

---

<p align="center"><strong>Reality</strong> — Every project, its own Reality.</p>
<p align="center">Source and issues at <a href="https://github.com/otavioabreu27/reality">github.com/otavioabreu27/reality</a> · Public home at <a href="https://otavioabreu27.github.io/reality/">otavioabreu27.github.io/reality</a></p>
