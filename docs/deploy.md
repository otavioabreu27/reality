# Reality v0.1 deployment runbook

**Preparation warning:** None of the public actions in this runbook are performed during preparation. The repository remains private as `otavioabreu27/context-switcher`; no `otavioabreu27/reality` repository exists yet, no `otavioabreu27/homebrew-tap` repository exists, no `HOMEBREW_TAP_TOKEN` secret is configured, GitHub Pages is not enabled, no `v0.1.0` tag or GitHub Release exists, and no package has been published.

This runbook is the explicit, reviewed sequence for performing the deferred public launch. Run it only after the preparation work has been reviewed and the launch has been approved. Nothing in the steps below is reversible without public impact.

## Current prepared state

Before the first public step, the repository is intentionally left prepared but unreleased:

- `otavioabreu27/context-switcher` is private.
- There is no `otavioabreu27/reality` repository and no `otavioabreu27/homebrew-tap` repository.
- No repository secret named `HOMEBREW_TAP_TOKEN` is configured.
- GitHub Pages is disabled (`GET /repos/otavioabreu27/context-switcher/pages` returns 404).
- There is no `v0.1.0` tag and no GitHub Release.
- Nothing has been published to any package registry.

## Prerequisites

- `gh` authenticated as an account with admin access to `otavioabreu27/context-switcher` and permission to create public repositories.
- `git` with push access to the repository, and a clean checkout of the reviewed `main` branch.
- `cargo-dist` (`dist`) v0.34.0, used for release planning and workflow validation.
- Homebrew on a machine used for the post-release Homebrew smoke test (macOS or Linux).
- A personal access token with write access to `otavioabreu27/homebrew-tap` for the release workflow. A classic token needs the `repo` scope; a fine-grained token needs `Contents: Read and write` on `otavioabreu27/homebrew-tap`. Keep the token value in a password manager or local file outside this repository.
- The four v0.1 release targets:
  - `x86_64-unknown-linux-musl` (Linux x86_64)
  - `aarch64-unknown-linux-musl` (Linux aarch64)
  - `aarch64-apple-darwin` (macOS arm64)
  - `x86_64-apple-darwin` (macOS x86_64)

Before starting, merge the reviewed work into `main`, push it, and run the pre-deployment readiness checks:

```sh
cargo fmt --check
cargo clippy -- -D warnings
cargo test
dist plan --tag=v0.1.0 --output-format=json
dist generate --check --mode ci
```

## Step 1 — Rename the repository and make it public

The GitHub Pages URL is derived from the repository name, so rename before enabling Pages. From a local clone whose `origin` points at the current repository:

```sh
gh repo rename reality --repo otavioabreu27/context-switcher --yes
git remote set-url origin git@github.com:otavioabreu27/reality.git
gh repo edit otavioabreu27/reality \
  --visibility public \
  --accept-visibility-change-consequences \
  --description "Manage isolated Realities of skills and rules for AI coding agents" \
  --homepage "https://otavioabreu27.github.io/reality/"
```

Confirm the new identity and visibility:

```sh
gh repo view otavioabreu27/reality --json nameWithOwner,visibility,url,homepageUrl
git ls-remote --heads origin main
```

GitHub redirects the old repository URL, but update any local clones to `git@github.com:otavioabreu27/reality.git` (or the HTTPS equivalent) and expect `https://github.com/otavioabreu27/reality` to be the canonical repository URL.

## Step 2 — Create the Homebrew tap and configure HOMEBREW_TAP_TOKEN

Create the public tap repository with an initial commit so the release workflow can check it out and push `Formula/rlt.rb`:

```sh
gh repo create otavioabreu27/homebrew-tap \
  --public \
  --add-readme \
  --description "Homebrew formulae for Reality (rlt)"
gh repo view otavioabreu27/homebrew-tap --json nameWithOwner,visibility,url,defaultBranchRef
```

Create the token described in Prerequisites and store it as the repository secret `HOMEBREW_TAP_TOKEN`. The command below prompts for the value without writing it to shell history; never commit the token or pass it as a command-line argument:

```sh
gh secret set HOMEBREW_TAP_TOKEN --repo otavioabreu27/reality
```

Alternatively, read it from a local file outside the repository:

```sh
gh secret set HOMEBREW_TAP_TOKEN --repo otavioabreu27/reality < /secure/path/homebrew-tap-token.txt
```

Verify that the secret name exists (the value is never displayed) and that the tap is reachable:

```sh
gh secret list --repo otavioabreu27/reality
gh repo view otavioabreu27/homebrew-tap --json nameWithOwner,visibility
```

If the release workflow is blocked by default workflow permissions, allow read and write permissions for GitHub Actions under **Settings → Actions → General → Workflow permissions**. The release workflow also requests `contents: write` for creating the GitHub Release.

## Step 3 — Activate GitHub Pages with GitHub Actions

Confirm that `main` contains `.github/workflows/pages.yml` and `site/` (including the executable `site/install.sh`). Enable GitHub Pages with the GitHub Actions source, either in the UI under **Settings → Pages → Build and deployment → Source: GitHub Actions**, or with the API:

```sh
gh api --method POST repos/otavioabreu27/reality/pages -f build_type=workflow
```

Trigger the prepared Pages workflow. `workflow_dispatch` is useful because enabling Pages does not replay an earlier push:

```sh
gh workflow run pages.yml --repo otavioabreu27/reality --ref main
gh run list --repo otavioabreu27/reality --workflow pages.yml --limit 5
gh run watch <run-id> --repo otavioabreu27/reality
```

Verify that the landing page and installer are served from the planned URL:

```sh
curl -fsSLI https://otavioabreu27.github.io/reality/install.sh
curl -fsSL https://otavioabreu27.github.io/reality/install.sh | head -n 5
curl -fsSL https://otavioabreu27.github.io/reality/ | grep -F "curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh"
```

The landing page should show the copyable `curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh` command, the three-command quickstart, and the Homebrew alternative `brew install otavioabreu27/tap/rlt`. If the Pages API returns a not-found or conflict error, re-check that the repository is public and wait a minute before retrying.

## Step 4 — Tag and publish v0.1.0

Pushing the annotated `v0.1.0` tag triggers `.github/workflows/release.yml`, which is generated by cargo-dist v0.34.0. The workflow builds the four support targets, publishes versionless `reality-<target>.tar.xz` archives with `.sha256` sidecars and `sha256.sum`, creates the GitHub Release, and publishes `Formula/rlt.rb` to `otavioabreu27/homebrew-tap` using `HOMEBREW_TAP_TOKEN`. Do not create the GitHub Release manually.

```sh
git switch main
git pull --ff-only origin main
git tag -l v0.1.0
git tag -a v0.1.0 -m "Reality v0.1.0"
git push origin v0.1.0
```

Monitor the release workflow:

```sh
gh run list --repo otavioabreu27/reality --workflow release.yml --limit 5
gh run watch <run-id> --repo otavioabreu27/reality
```

Verify that the release exists with all expected assets:

```sh
gh release view v0.1.0 --repo otavioabreu27/reality \
  --json tagName,isDraft,isPrerelease,assets \
  --jq '{tag: .tagName, draft: .isDraft, prerelease: .isPrerelease, assets: [.assets[].name]}'
```

Expected release asset names:

- `reality-x86_64-unknown-linux-musl.tar.xz` and `reality-x86_64-unknown-linux-musl.tar.xz.sha256`
- `reality-aarch64-unknown-linux-musl.tar.xz` and `reality-aarch64-unknown-linux-musl.tar.xz.sha256`
- `reality-aarch64-apple-darwin.tar.xz` and `reality-aarch64-apple-darwin.tar.xz.sha256`
- `reality-x86_64-apple-darwin.tar.xz` and `reality-x86_64-apple-darwin.tar.xz.sha256`
- `sha256.sum`
- `rlt.rb`
- `source.tar.gz` and `source.tar.gz.sha256`

Verify the published Homebrew formula and one archive checksum:

```sh
gh api repos/otavioabreu27/homebrew-tap/contents/Formula/rlt.rb --jq .path
mkdir -p /tmp/rlt-release-check
gh release download v0.1.0 \
  --repo otavioabreu27/reality \
  --dir /tmp/rlt-release-check \
  --pattern "reality-x86_64-unknown-linux-musl.tar.xz*"
(cd /tmp/rlt-release-check && sha256sum -c reality-x86_64-unknown-linux-musl.tar.xz.sha256)
```

On macOS, use `shasum -a 256 -c reality-x86_64-unknown-linux-musl.tar.xz.sha256` instead of `sha256sum -c`.

## Step 5 — Run post-release smoke tests

Run the curl installer once on each supported target (Linux x86_64, Linux aarch64, macOS arm64, and macOS x86_64) using an isolated temporary `HOME`:

```sh
tmp_home=$(mktemp -d)
curl -fsSL https://otavioabreu27.github.io/reality/install.sh | HOME="$tmp_home" sh
"$tmp_home/.local/bin/rlt" --version
"$tmp_home/.local/bin/rlt" --help | head -n 5
rm -rf "$tmp_home"
```

The smoke test on each target verifies the expected binary and checksum path:

| Platform | Target triple | Installer smoke test |
| --- | --- | --- |
| Linux x86_64 | `x86_64-unknown-linux-musl` | `curl ... \| HOME="$tmp_home" sh`, then `rlt --version` |
| Linux aarch64 | `aarch64-unknown-linux-musl` | `curl ... \| HOME="$tmp_home" sh`, then `rlt --version` |
| macOS arm64 | `aarch64-apple-darwin` | `curl ... \| HOME="$tmp_home" sh`, then `rlt --version` |
| macOS x86_64 | `x86_64-apple-darwin` | `curl ... \| HOME="$tmp_home" sh`, then `rlt --version` |

Also verify version pinning and `--dir` support:

```sh
tmp_home=$(mktemp -d)
curl -fsSL https://otavioabreu27.github.io/reality/install.sh | HOME="$tmp_home" sh -s -- --version v0.1.0 --dir "$tmp_home/bin"
"$tmp_home/bin/rlt" --version
rm -rf "$tmp_home"
```

Run the Homebrew smoke test on a machine with Homebrew:

```sh
brew update
brew install otavioabreu27/tap/rlt
rlt --version
rlt --help | head -n 5
brew uninstall rlt
```

The curl installer should print `Installed rlt to ...`, and `rlt --version` should report `0.1.0`.

### Unsigned macOS Gatekeeper caveat

Reality v0.1 macOS binaries are unsigned and unnotarized. The curl installer avoids Gatekeeper quarantine because `curl` does not apply `com.apple.quarantine`, and `install.sh` clears the attribute defensively when `xattr` is available.

If a user downloads a release archive through a browser instead, macOS Gatekeeper may block the first launch of `rlt`. The user must open **System Settings → Privacy & Security** and choose **Open Anyway** for `rlt`. Document this caveat in release notes and support replies; Developer ID signing and notarization are deferred beyond v0.1.

## Prepared-state verification (recorded for the preparation pass)

These checks were run on 2026-12-21 in the preparation worktree without performing any public action:

| Check | Command | Recorded result |
| --- | --- | --- |
| Formatting | `cargo fmt --check` | Passed |
| Linting | `cargo clippy -- -D warnings` | Passed |
| Tests | `cargo test` | Passed |
| Release plan | `dist plan --tag=v0.1.0 --output-format=json` | Passed with cargo-dist v0.34.0; four target archives, `.sha256` sidecars, `sha256.sum`, and `rlt.rb`, with Homebrew as the only publisher |
| Generated workflow drift | `dist generate --check --mode ci` | Passed; `.github/workflows/release.yml` matches the cargo-dist configuration |
| Workflow structure | `cargo test --test distribution` | Passed; CI, release, and Pages workflows match the v0.1 contract |
| Landing and installer smoke tests | `cargo test --test landing_page --test installer` | Passed |
| Unintended legacy or unsupported-channel terms | Repository-wide search across docs, site, workflows, and source | No unintended matches in public surfaces; deliberate mentions remain only in the glossary, ADRs, negative test assertions, and third-party generated or vendored files |
| Public side effects | `git tag -l v0.1.0`, `gh repo view otavioabreu27/context-switcher`, `gh repo view otavioabreu27/reality`, `gh repo view otavioabreu27/homebrew-tap`, Pages API, secret list, release list | None: no tag, repository still private as `otavioabreu27/context-switcher`, no renamed repo, no tap, no secret, Pages disabled, no release, nothing published |

To re-check the prepared state later without triggering any public action:

```sh
git tag -l v0.1.0
gh repo view otavioabreu27/context-switcher --json nameWithOwner,visibility,isPrivate
gh repo view otavioabreu27/reality --json nameWithOwner
gh repo view otavioabreu27/homebrew-tap --json nameWithOwner
gh api repos/otavioabreu27/context-switcher/pages
gh secret list --repo otavioabreu27/context-switcher
gh release list --repo otavioabreu27/context-switcher
```

Expected prepared-state results: empty tag list, private `context-switcher`, not-found errors for `reality` and `homebrew-tap`, 404 for Pages, empty secret list, and empty release list.
