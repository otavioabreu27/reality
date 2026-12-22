# Contributing to Reality

Thank you for helping improve Reality (`rlt`). This guide covers how to build, test, and propose changes. All project communication and documentation are in English.

## Prerequisites

- A stable Rust toolchain (`rustup` is recommended) with Cargo.
- Git, used both for source control and by the integration tests.
- `tar` with xz support, used by the installer and Auto-Update extraction.
- A POSIX shell for running the project's build and test commands.

## Build and verify

Run these commands from the repository root before proposing a change:

```sh
cargo build
cargo test
cargo fmt --check
cargo clippy -- -D warnings
```

The binary is named `rlt`; you can try your build with `cargo run -- --help`.

## Hermetic tests

The test suite is deterministic, offline, and hermetic. Tests live in `tests/` and use the shared fixtures and contract helpers in `tests/common/`:

- **Black-box CLI seam**: lifecycle, Skills, Rules, Subagents, cloning, portable Reality Manifest export/import/discovery/reconciliation, Skill Provider (`skillmd:`) installs and manifest Sources, update, Adoption, global scope, doctor, prompt, and completion tests drive the compiled `rlt` binary through `TestEnv` and `assert_cmd`. `TestEnv` creates a temporary `HOME`, `XDG_CONFIG_HOME`, and `XDG_DATA_HOME`, plus temporary Git and non-Git Workspaces, so tests never read or modify your real configuration, data, or agent directories.
- **Target matrix and Subagent seam**: `tests/target_adapters.rs` and `tests/subagents.rs` cover the built-in Agent Target matrix (`agents`, `claude`, `codex`, `gemini`, `deepseek`, `cursor`), shared-path deduplication, generated Codex TOML and `AGENTS.override.md` files, `<slug>.md` Rule filenames, non-destructive collisions, `--target` subsets, and canonical Subagent add/list/remove and native rendering against the compiled CLI.
- **Source lifecycle and Plugin Source seam**: `tests/source_lifecycle.rs`, `tests/plugin_sources.rs`, `tests/manifest_provider.rs`, and `tests/provider_*.rs` use local bare Git repositories and plugin bundle fixtures under temporary directories (not real network remotes), including the pstack-shaped fixture in `tests/common/plugin_fixture.rs` (60 Skills, `poteto-agent`, `comment-sicko`, and repository Rules) and the fake SkillMD server in `tests/common/fake_skillmd.rs`. These tests cover manual versus external lifecycles, immutable snapshots, shared latest propagation across multiple Realities, single-fetch reuse, offline cached fallback, no-cache failure, removal cleanup, transaction rollback, plugin manifest discovery, component reconciliation, and Skill Provider GET-only behavior with `RLT_SKILLMD_API_BASE`.
- **Auto-update seam**: `tests/auto_update.rs` copies the compiled `rlt` test binary into a temporary directory (never replacing the test runner binary), serves fake `dist-manifest.json`, archives, checksums, and redirects from the loopback fake release server in `tests/common/fake_release.rs` (with deterministic archive fixtures in `tests/common/archive.rs`), and drives interactive eligibility through the pseudo-terminal helper (`tests/common/pty.rs`). Each test resolves the required host `tar`, `xz`, and `sh` tools at setup through `tests/common/host_tools.rs`, fails clearly when a required host tool is missing, and runs the copied binary with an isolated `PATH` containing only symlinks to those tools instead of inheriting the ambient `PATH`; `sh` is used only by test fixture scripts, not at runtime. Tests point the copied binary at the fake server with `RLT_RELEASE_BASE_URL`, use `RLT_AUTO_UPDATE_FORCE=1` only to bypass the debug-build/CI gates (TTY, quiet/JSON, config, and `RLT_NO_AUTO_UPDATE` gates stay enforced), and assert read-only `GET` requests with no authentication headers or `POST` telemetry; they never contact GitHub or the real network.
- **Installer process seam**: `tests/installer.rs` runs `site/install.sh` as a subprocess against a local fixture release tree with a controlled `PATH` and stubbed platform tools, so installation tests require no network access.
- **Distribution and landing contract checks**: `tests/distribution.rs`, `tests/public_docs.rs`, and `tests/landing_page.rs` are static contract checks that validate the cargo-dist configuration, workflow structure and permissions, documentation, licensing, and landing-page contracts without a browser or deployment. All landing page, motion, and Reality Shift demo checks live in `tests/landing_page.rs`, with shared readers, helpers, assertions, the landing palette allowlist, and landing script constants/size budget in `tests/common/mod.rs`. Public docs contracts cover README/getting-started, GLOSSARY terms (**Subagent**, **Source**, **Plugin Source**, **Manual Content**, **External Content**), ADR-0009/ADR-0010, schema_version = 2 manifest claims, commands, target matrix, and no-backward-compatibility wording.

When adding behavior:

- Put behavior integration tests at the public seam (the CLI via `TestEnv` and `assert_cmd`, or the installer script process for `site/install.sh`) and assert observable results such as files, symlinks, manifests, Git status, exit codes, stdout/stderr, and JSON payloads. Provider behavior tests use the fake SkillMD server via `RLT_SKILLMD_API_BASE` and assert only expected read-only requests; Plugin Source and Source lifecycle tests use local Git repositories/bundles (including bare Git fixtures) and never contact the network; interactive prompt tests drive the compiled CLI through the bounded pseudo-terminal helper in `tests/common/pty.rs` with per-command `TestEnv` variables only. Do not mock internal helpers at the CLI seam or mutate process-global variables.
- Keep tests fast and self-contained: no network access, no reliance on ambient machine-specific `PATH` values, and no mocks of internal helpers. Process tests that shell out to host tools (installer and Auto-Update tests) must resolve required tools at setup, run under a controlled tool directory on `PATH`, and fail clearly when a genuinely required standard tool is unavailable rather than silently skipping checks.
- Run `cargo test` to execute both unit and integration tests.
- Keep public documentation aligned with the current model when commands or vocabulary change: update the README, `site/getting-started/index.html`, `site/index.html` and landing assets if needed, `CHANGELOG.md`, `GLOSSARY.md`, and the matching ADR, and extend the static contract checks in `tests/public_docs.rs`, `tests/landing_page.rs`, and `tests/distribution.rs` (with shared commands, readers, helpers, assertions, the landing palette allowlist, and landing script contract constants in `tests/common/mod.rs`) so docs examples stay true to the CLI and the landing contract stays covered.
- For Agent Target changes, update the adapter layout/renderer, the target matrix in docs, and the compiled-CLI matrix tests in `tests/target_adapters.rs` and `tests/subagents.rs`; adding a vendor should not change the Manifest schema or domain model.

## Project language and design docs

Before changing behavior or user-facing text, read the project's domain documentation:

- [`GLOSSARY.md`](GLOSSARY.md) defines the canonical vocabulary — **Reality**, **Reality Manifest**, **Current Reality**, **Global Scope**, **Reality Shift**, **Skill**, **Rule**, **Subagent**, **Workspace**, **Agent Target**, **Skill Store**, **Skill Provider**, **Source**, **Plugin Source**, **Manual Content**, **External Content**, **Editable Skill**, **Projection**, **Binding**, and **Adoption**. Use these terms in code, tests, help output, and documentation, and respect each term's `_Avoid_` list.
- [`docs/adr/`](docs/adr/) records architecture decisions 0001–0010, covering per-Workspace projection, closed Realities, the Reality/`rlt` brand, the distribution strategy, the two-scope Current Reality model, the portable schema_version = 2 Reality Manifest (ADR-0006), the Skill Provider strategy and SkillMD integration (ADR-0007), Auto-Update (ADR-0008), cross-vendor Agent Target adapters and first-class Subagents (ADR-0009), and shared Source lifecycle, latest propagation, Plugin Sources, and pstack (ADR-0010).
- [`AGENTS.md`](AGENTS.md) and [`docs/agents/domain.md`](docs/agents/domain.md) describe how to consume the domain docs.

If a change would contradict an existing ADR, surface that conflict in the issue or pull request instead of silently overriding it.

## Issue workflow

Work is tracked in GitHub Issues at `otavioabreu27/reality` using the `gh` CLI. Before starting substantial work, find or create the relevant issue and link it in your proposal. Issue conventions, including sub-issues, dependencies, labels, and comments, are documented in [`docs/agents/issue-tracker.md`](docs/agents/issue-tracker.md), and the triage labels are listed in [`docs/agents/triage-labels.md`](docs/agents/triage-labels.md).

## Change checklist

- Keep the change focused on its issue and avoid unrelated refactors.
- Update user-facing help, README, `site/getting-started/index.html`, CHANGELOG, GLOSSARY, or ADRs when behavior or vocabulary changes.
- Add or update integration tests for behavior changes.
- Ensure `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` pass.
- Use English for code comments, commit messages, and documentation.

## License

By contributing, you agree that your contributions are dual-licensed under `MIT OR Apache-2.0`. See [`LICENSE-MIT`](LICENSE-MIT) and [`LICENSE-APACHE`](LICENSE-APACHE).
