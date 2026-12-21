# Contributing to Reality

Thank you for helping improve Reality (`rlt`). This guide covers how to build, test, and propose changes. All project communication and documentation are in English.

## Prerequisites

- A stable Rust toolchain (`rustup` is recommended) with Cargo.
- Git, used both for source control and by the integration tests.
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

The test suite is deterministic, offline, and hermetic. Integration tests live in `tests/` and drive the compiled `rlt` binary as a black box through the shared `TestEnv` fixture in `tests/common/mod.rs`. `TestEnv` creates a temporary `HOME`, `XDG_CONFIG_HOME`, and `XDG_DATA_HOME`, plus temporary Git and non-Git Workspaces, so tests never read or modify your real configuration, data, or agent directories.

When adding behavior:

- Put integration tests at the CLI seam using `TestEnv` and `assert_cmd`, asserting observable results such as files, symlinks, manifests, Git status, exit codes, stdout/stderr, and JSON payloads.
- Keep tests fast and self-contained: no network access, no reliance on machine-specific paths, and no mocks of internal helpers.
- Run `cargo test` to execute both unit and integration tests.

## Project language and design docs

Before changing behavior or user-facing text, read the project's domain documentation:

- [`GLOSSARY.md`](GLOSSARY.md) defines the canonical vocabulary — **Reality**, **Reality Shift**, **Skill**, **Rule**, **Workspace**, **Agent Target**, **Skill Store**, **Editable Skill**, **Projection**, **Binding**, and **Adoption**. Use these terms in code, tests, help output, and documentation, and respect each term's `_Avoid_` list.
- [`docs/adr/`](docs/adr/) records architecture decisions 0001–0004, covering per-Workspace projection, closed Realities, the Reality/`rlt` brand, and the distribution strategy.
- [`AGENTS.md`](AGENTS.md) and [`docs/agents/domain.md`](docs/agents/domain.md) describe how to consume the domain docs.

If a change would contradict an existing ADR, surface that conflict in the issue or pull request instead of silently overriding it.

## Issue workflow

Work is tracked in GitHub Issues at `otavioabreu27/reality` using the `gh` CLI. Before starting substantial work, find or create the relevant issue and link it in your proposal. Issue conventions, including sub-issues, dependencies, labels, and comments, are documented in [`docs/agents/issue-tracker.md`](docs/agents/issue-tracker.md), and the triage labels are listed in [`docs/agents/triage-labels.md`](docs/agents/triage-labels.md).

## Change checklist

- Keep the change focused on its issue and avoid unrelated refactors.
- Update user-facing help, README, CHANGELOG, or ADRs when behavior or vocabulary changes.
- Add or update integration tests for behavior changes.
- Ensure `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` pass.
- Use English for code comments, commit messages, and documentation.

## License

By contributing, you agree that your contributions are dual-licensed under `MIT OR Apache-2.0`. See [`LICENSE-MIT`](LICENSE-MIT) and [`LICENSE-APACHE`](LICENSE-APACHE).
