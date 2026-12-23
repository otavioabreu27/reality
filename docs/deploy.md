# Reality deployment and release runbook

**Current state:** the repository is public at `otavioabreu27/reality`, GitHub Pages is enabled with GitHub Actions and serves the landing page plus the custom curl installer, and `v0.3.0`, `v0.2.0`, and `v0.1.0` are tagged and released. The repository was renamed from its initial `otavioabreu27/context-switcher` name and made public during the completed one-time setup. The `v0.3.0` release is the current release, shipping the cross-vendor content model, Subagents, schema_version = 2 manifests, shared Source lifecycle, and Plugin Sources. The `v0.1.0` release contains four prebuilt archives including macOS; `v0.2.0` is the first Auto-Update-capable release and, like the current `v0.3.0` release, temporarily publishes Linux x86_64/aarch64 `reality-<target>.tar.xz` archives only (with `.sha256` sidecars, `sha256.sum`, `dist-manifest.json`, and source archives) because GitHub-hosted macOS runner capacity is unavailable. All releases use the same checksum and manifest layout. Homebrew distribution is deferred beyond v0.1 and is not part of the release workflow; no package publication is configured. This runbook is the explicit, reviewed sequence for verifying the current public state, cutting a new release, and running post-release smoke tests.

**Post-release verification (2026-12-23):** `v0.3.0` was published from merge commit `288f06b` after CI run `51357027113` passed on `main` and Pages run `51357027461` deployed. Release workflow run `51357357921` succeeded and created a non-draft, non-prerelease `v0.3.0` GitHub Release at <https://github.com/otavioabreu27/reality/releases/tag/v0.3.0> containing `reality-x86_64-unknown-linux-musl.tar.xz`, `reality-aarch64-unknown-linux-musl.tar.xz` and their `.sha256` sidecars, `sha256.sum`, `dist-manifest.json`, and `source.tar.gz` with `.sha256` (no macOS assets). The downloaded x86_64 archive passed `sha256sum -c`, the latest-download `dist-manifest.json` advertises `"announcement_tag": "v0.3.0"` with `"announcement_is_prerelease": false`, and the curl installer smoke tests with isolated `HOME` reported `rlt 0.3.0` for both the default install and `--version v0.3.0 --dir "$tmp_home/bin"`. The interactive PTY Auto-Update smoke test upgraded an isolated `v0.2.0` install to `0.3.0`, re-executed `rlt list` successfully with exit 0, and wrote fresh check state. The served landing page (`Linux x86_64/aarch64 (macOS temporarily paused)`) and getting-started page (`Prebuilt v0.3.0 release archives are Linux-only for now`, macOS paused for `v0.3.0`) reflect the `v0.3.0` release state, and the served installer responds with HTTP 200 and the canonical install command.

Auto-Update shipped in `v0.2.0`, the first Auto-Update-capable release. The already-released `v0.1.0` predates Auto-Update, so users on `v0.1.0` must install `v0.2.0` once with the curl installer or a release archive; after that, interactive Linux users (and macOS users once macOS archives return) receive later stable releases automatically at most once every 24 hours. Auto-Update reads `releases/latest/download/dist-manifest.json` and the matching `reality-<target>.tar.xz`, verifies its SHA-256 from the `.sha256` sidecar (falling back to `sha256.sum` only when the sidecar is unavailable or has no checksum token), validates the extracted `rlt` executable, and extracts with the host `tar -xJf` (`tar` with xz support). Keep the release assets, checksum files, and stable non-prerelease tags intact; Auto-Update requires no release workflow changes.

## Prerequisites

- `gh` authenticated as an account with admin access to `otavioabreu27/reality` and permission to manage releases.
- `git` with push access to the repository, and a clean checkout of the reviewed `main` branch.
- `cargo-dist` (`dist`) v0.34.0, used for release planning and workflow validation.
- Current and next-release targets (Linux-only temporarily while GitHub-hosted macOS runner capacity is unavailable):
  - `x86_64-unknown-linux-musl` (Linux x86_64)
  - `aarch64-unknown-linux-musl` (Linux aarch64)
- macOS targets paused for now and restored in a later release:
  - `aarch64-apple-darwin` (macOS arm64)
  - `x86_64-apple-darwin` (macOS x86_64)

Before starting, merge the reviewed work into `main`, push it, and run the preparation checks with the next stable version tag (the examples below use `v0.4.0` as the next tag; substitute the intended next tag). The full test suite includes the workflow-structure, distribution, landing-page, installer, and Auto-Update contract checks; none of these checks perform a public action:

```sh
cargo fmt --check
cargo clippy -- -D warnings
cargo test
dist plan --tag=v0.4.0 --output-format=json
dist generate --check --mode ci
```

## Step 1 — Verify the current public state

Confirm the repository identity and visibility, and that the current `v0.3.0` release and the historical `v0.2.0` and `v0.1.0` releases exist with their public assets:

```sh
gh repo view otavioabreu27/reality --json nameWithOwner,visibility,url,homepageUrl
git ls-remote --heads origin main
gh release view v0.3.0 --repo otavioabreu27/reality \
  --json tagName,isDraft,isPrerelease,assets \
  --jq '{tag: .tagName, draft: .isDraft, prerelease: .isPrerelease, assets: [.assets[].name]}'
```

Confirm that `main` contains `.github/workflows/pages.yml` and `site/` (including the executable `site/install.sh`), then verify that the landing page and installer are served from the documented URL:

```sh
curl -fsSLI https://otavioabreu27.github.io/reality/install.sh
curl -fsSL https://otavioabreu27.github.io/reality/install.sh | head -n 5
curl -fsSL https://otavioabreu27.github.io/reality/ | grep -F "curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh"
```

The landing page should show the copyable `curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh` command and the three-command shift-first quickstart. The Pages workflow supports `workflow_dispatch`, which is useful because enabling Pages does not replay an earlier push. If the Pages site needs to be republished, trigger the Pages workflow from `main` and watch the run:

```sh
gh workflow run pages.yml --repo otavioabreu27/reality --ref main
gh run list --repo otavioabreu27/reality --workflow pages.yml --limit 5
gh run watch <run-id> --repo otavioabreu27/reality
```

## Step 2 — Tag and publish the next release

Pushing an annotated `v*` tag triggers `.github/workflows/v-release.yml`, which is generated by cargo-dist v0.34.0 and runs only for tag pushes (not pull requests). The workflow builds the configured Linux x86_64/aarch64 release targets, publishes versionless `reality-<target>.tar.xz` archives with `.sha256` sidecars and `sha256.sum`, creates the GitHub Release, and publishes no build-system installers (Homebrew remains deferred beyond v0.1). Do not create the GitHub Release manually. The examples below use `v0.4.0` as the next tag; substitute the intended next tag.

```sh
git switch main
git pull --ff-only origin main
git tag -l v0.4.0
git tag -a v0.4.0 -m "Reality v0.4.0"
git push origin v0.4.0
```

Use a stable, non-prerelease tag so Auto-Update selects the release. Monitor the release workflow:

```sh
gh run list --repo otavioabreu27/reality --workflow v-release.yml --limit 5
gh run watch <run-id> --repo otavioabreu27/reality
```

## Step 3 — Verify release assets, manifest, and checksums

Verify that the release exists with all expected assets (the examples use `v0.4.0` as the next tag; substitute the intended next tag):

```sh
gh release view v0.4.0 --repo otavioabreu27/reality \
  --json tagName,isDraft,isPrerelease,assets \
  --jq '{tag: .tagName, draft: .isDraft, prerelease: .isPrerelease, assets: [.assets[].name]}'
```

Expected release asset names for v0.4.0 (Linux-only temporarily while GitHub-hosted macOS runners are unavailable):

- `reality-x86_64-unknown-linux-musl.tar.xz` and `reality-x86_64-unknown-linux-musl.tar.xz.sha256`
- `reality-aarch64-unknown-linux-musl.tar.xz` and `reality-aarch64-unknown-linux-musl.tar.xz.sha256`
- `sha256.sum`
- `dist-manifest.json`
- `source.tar.gz` and `source.tar.gz.sha256`

macOS archives (`aarch64-apple-darwin`, `x86_64-apple-darwin`) return in a later release once runner capacity is available; do not expect them in v0.4.0.

Verify one archive and its checksum:

```sh
mkdir -p /tmp/rlt-release-check
gh release download v0.4.0 \
  --repo otavioabreu27/reality \
  --dir /tmp/rlt-release-check \
  --pattern "reality-x86_64-unknown-linux-musl.tar.xz*"
(cd /tmp/rlt-release-check && sha256sum -c reality-x86_64-unknown-linux-musl.tar.xz.sha256)
```

On macOS, use `shasum -a 256 -c reality-x86_64-unknown-linux-musl.tar.xz.sha256` instead of `sha256sum -c`.

Confirm that the latest-download manifest is reachable and advertises the new stable tag without a prerelease flag:

```sh
curl -fsSL https://github.com/otavioabreu27/reality/releases/latest/download/dist-manifest.json | grep -F '"announcement_tag": "v0.4.0"'
```

## Step 4 — Run post-release smoke tests

Run the curl installer once on each target published in the release (the examples use `v0.4.0` as the next tag; substitute the intended next tag. `v0.4.0` temporarily covers Linux x86_64 and Linux aarch64; macOS arm64 and macOS x86_64 smoke tests resume when those archives return) using an isolated temporary `HOME`:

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
| macOS arm64 | `aarch64-apple-darwin` | Paused in v0.4.0 while GitHub-hosted macOS runners are unavailable |
| macOS x86_64 | `x86_64-apple-darwin` | Paused in v0.4.0 while GitHub-hosted macOS runners are unavailable |

Also verify version pinning and `--dir` support:

```sh
tmp_home=$(mktemp -d)
curl -fsSL https://otavioabreu27.github.io/reality/install.sh | HOME="$tmp_home" sh -s -- --version v0.4.0 --dir "$tmp_home/bin"
"$tmp_home/bin/rlt" --version
rm -rf "$tmp_home"
```

The curl installer should print `Installed rlt to ...`, and `rlt --version` should report `0.4.0` for the `v0.4.0` example (adjust for the tag being verified). For the current `v0.3.0` baseline the same pinning check reports `0.3.0`, for the released `v0.2.0` baseline it reports `0.2.0`, and for `v0.1.0` it reports `0.1.0`.

### Auto-Update release smoke check

For the next release `v0.4.0` upgrade path from the current `v0.3.0` release (the `v0.3.0` release itself was verified from the earlier Auto-Update-capable `v0.2.0` release), verify one upgrade path interactively in a PTY. Install the earlier Auto-Update-capable release into an isolated `HOME` (for the `v0.4.0` example, install `v0.3.0`; for the historical `v0.3.0` upgrade path, install `v0.2.0`), remove any cached check state (`$XDG_DATA_HOME/reality/update-check.json`) or wait for the 24-hour interval, then run an interactive command such as `rlt list` in a terminal. The command should update to `v0.4.0` (or the next tag being verified), re-execute once, and keep working. `rlt prompt`, `--help`, and `--version` intentionally skip Auto-Update, and non-interactive, CI, `--quiet`, and `--json` runs must not trigger a check.

### Unsigned macOS Gatekeeper caveat

Reality v0.1 macOS binaries were unsigned and unnotarized; macOS prebuilt archives are temporarily paused for the current `v0.3.0` release and remain paused for the next release example (`v0.4.0`). The curl installer avoids Gatekeeper quarantine because `curl` does not apply `com.apple.quarantine`, and `install.sh` clears the attribute defensively when `xattr` is available.

If a user downloads a release archive through a browser instead, macOS Gatekeeper may block the first launch of `rlt`. The user must open **System Settings → Privacy & Security** and choose **Open Anyway** for `rlt`. Document this caveat in release notes and support replies; Developer ID signing and notarization are deferred beyond v0.1.
