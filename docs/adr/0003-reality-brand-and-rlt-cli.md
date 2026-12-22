# Adopt Reality as the product name, rlt as the CLI, and Reality as the domain concept

Before its first public release, the project adopts **Reality** as its product and repository name (`otavioabreu27/reality`), **`rlt`** as the installed binary, and **`reality`** as its Cargo package with `publish = false`. The domain term **Environment** is replaced by **Reality** across the glossary, manifests, CLI, code, and tests, and workspace activation becomes `rlt shift <reality>`.

## Considered Options

- **Morph**: `morph`, `morph-cli`, and `morph-rs` are taken on crates.io, `morph` is taken on npm and PyPI, and active AI-coding products Morph LLM (which already ships a `morph` binary) and Morph Cloud (agent environment branching) occupy the same namespace; the obvious domains are registered.
- **Layoff**: the namespace is free, but the word denotes dismissal/layoff and does not describe isolated environments or switching the context that manages an agent; a poor fit for a reversible developer tool.
- **Brand-only rename, keeping `Environment`**: lower code and documentation churn, but leaves the public vocabulary split between "Reality" and "Environment"; the full rename makes "create a Reality / shift to Reality" coherent.
- **Publish to crates.io as `reality-cli`**: the names `reality` and `rlt` are already taken on crates.io by unrelated projects; the project chose not to publish to crates.io for v0.1, so the local package can simply be `reality` with `publish = false`.

## Consequences

- `rlt use` is removed in favor of `rlt shift <reality>`; `--env` becomes `--reality`, `{env}` becomes `{reality}`, JSON output fields `env` become `reality`, and `env.toml` becomes `reality.toml`. The explicit machine-global scope is later aligned with the same vocabulary through `rlt shift <reality> --global` and `rlt off --global` (see [ADR-0005](0005-current-reality-and-global-scope.md)); `rlt global restore` remains for snapshot restore.
- There is no `ctx` compatibility alias: XDG directories move to `reality`, the snapshot `pre-ctx-global` becomes `pre-reality-global`, and managed markers keep the `rlt` identifier. Rule projection filenames use `<slug>.md` under the later adapter model (see [ADR-0009](0009-cross-vendor-agent-target-adapters.md)).
- `cargo install` and `cargo binstall` by crate name are not supported while the package is not published; official distribution is GitHub Releases and the curl installer (Homebrew distribution is deferred beyond v0.1).
