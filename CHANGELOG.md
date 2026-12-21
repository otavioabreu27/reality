# Changelog

All notable changes to Reality (`rlt`) are documented in this file.

## [0.1.0] - Unreleased

First public release. Reality is the project identity, `rlt` is the installed binary, and the domain concept is **Reality**: a named, closed collection of **Skills** and optional **Rules** isolated from every other Reality.

### Added

- **Reality Manifest**: export a portable, declarative `reality.toml` with `rlt export <reality> --output reality.toml` (or pure TOML on stdout) and import it with `rlt create --from-file=<path>` or `rlt create .`, which discovers the nearest `reality.toml` up to the Git repository root (or filesystem root outside Git). Manifests contain no machine-local Skill Store or cache paths, `resolved_path`, or `created_at`: stored Rules travel inline as Markdown `content` with an explicit `kind`, local and Editable sources are relative path dependencies (`local-store` and `editable`), and Git sources record URL/ref/resolved `commit`/hashes and fetch into the Skill Store when missing. The portable schema is strict — every Skill and Rule entry requires an explicit `kind`, unknown fields and legacy manifest shapes are rejected, and local-store/Editable Skills are validated as Skill packages with matching `SKILL.md` names and derived descriptions. Override the imported name with `--name`, reconcile an existing Reality as exact desired state with `--replace`, and opt into a Workspace Reality Shift with `--shift` (compose as `rlt create . --replace --shift`); creating from a manifest leaves the Workspace unset by default and never modifies the Global Scope. `--file` remains a silent alias for `--from-file`.
- **Reality lifecycle**: create an empty Reality, clone one with `rlt create --from`, or import a Reality Manifest with `rlt create --from-file=<path>` or `rlt create .`; list Realities with `rlt list`; remove them with `rlt remove`.
- **Reality Shift and Workspace Binding**: create a Reality with `rlt create <reality>`, then shift a Workspace to it with `rlt shift <reality>`; the shifted Reality becomes the Workspace's **Current Reality**, so content commands target it by default without `--reality`. Detach the Workspace with `rlt off`, and inspect the Current Reality, Agent Targets, and projected items with `rlt status`. Pass `--reality <name>` as an optional explicit override on content commands, or `--global` to select the Global Scope.
- **Current Reality and Global Scope**: each Workspace and the **Global Scope** target a **Current Reality**; both start unset, and global Agent Target directories stay empty by default until an explicit global shift. Activate the Global Scope with `rlt shift <reality> --global`, manage its Current Reality with content commands using `--global`, inspect it with `rlt status --global`, and return to strict isolation with `rlt off --global`.
- **Projection**: materialize the Current Reality inside `.agents/` and `.claude/` as non-destructive symlinks hidden from Git through `.git/info/exclude`, preserving repository-tracked files and `.gitignore`.
- **Skills**: install Skill packages from local directories or Git/GitHub repositories with `rlt install`; select multiple Skills from a repository with `--all`; link an **Editable Skill** with `--editable`; update Git-backed Skills with `rlt update`; uninstall with `rlt uninstall`; list installed Skills with `rlt packages`.
- **Rules**: add, list, and remove persistent Markdown Rules per Reality with `rlt rule add`, `rlt rule list`, and `rlt rule remove`; projected Rules use the `rlt-<slug>.md` filename.
- **Skill Store**: a local, deduplicated catalog of cached Skill revisions with lockfile and commit tracking, shared across Realities.
- **Portability**: export a Reality to a portable Reality Manifest with `rlt export <reality> --output reality.toml` or pure TOML on stdout, clone a Reality into an independent copy with `rlt create --from`, and create or reconcile Realities from a manifest with `rlt create .`/`rlt create --from-file=<path>` and `--replace`/`--shift`.
- **Adoption and snapshot restore**: `rlt init` snapshots and adopts unmanaged global Skills and Rules into a managed Reality (using the `pre-reality-global` snapshot); `rlt adopt` sweeps newly dropped unmanaged global items into a Reality; `rlt global restore` restores real global files from a snapshot Reality and unprojects managed Global Scope links first.
- **Auditing and shell integration**: `rlt doctor --fix` audits Realities, Skill Store references, Workspace bindings, and Git exclusions; `rlt prompt` renders the Current Reality with the `{reality}` placeholder quickly and without side effects; `rlt completions bash|zsh|fish` generates completions with dynamic Reality names.
- **Automation output**: deterministic `--json` output (with the `reality` field), `--quiet` mode, stable exit codes, and pure non-TTY stdout.
- **Distribution**: prebuilt archives and SHA-256 checksums on GitHub Releases for Linux x86_64/aarch64 (static musl) and macOS arm64/x86_64; a custom installer at `https://otavioabreu27.github.io/reality/install.sh` (`curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh`) that installs `rlt` into `~/.local/bin`; a Homebrew formula installable with `brew install otavioabreu27/tap/rlt`; and an optional source build with `cargo install --git https://github.com/otavioabreu27/reality`.
- **Licensing**: dual-licensed under `MIT OR Apache-2.0`, copyright 2026 Otavio Abreu.

### Notes

- v0.1 macOS binaries are unsigned and unnotarized; the installer clears `com.apple.quarantine` when present, and the README documents the Gatekeeper "Open Anyway" flow.
- This is the first public release under the Reality name and `rlt` binary. No earlier release history exists.
