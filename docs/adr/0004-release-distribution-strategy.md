# Distribute v0.1 through GitHub Releases, a custom curl installer, and Homebrew without crates.io

Reality v0.1 ships prebuilt archives with SHA-256 checksums from GitHub Releases for Linux x86_64/aarch64 (musl) and macOS arm64/x86_64, installed either through a custom `install.sh` served from GitHub Pages (`curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh`) that installs `rlt` into `~/.local/bin`, or through the `rlt` formula in `otavioabreu27/homebrew-tap`. Release builds, unsigned archives, checksums, and Homebrew publishing are automated with `cargo-dist`; macOS binaries remain unsigned and unnotarized in v0.1, with the installer clearing `com.apple.quarantine` when present and the Gatekeeper caveat documented.

## Considered Options

- **cargo-dist's generated shell installer**: simpler, but it cannot detect musl versus glibc at install time, defaults to `$HOME/.cargo/bin`, and would expose the artifact URL instead of the branded GitHub Pages install command; a custom installer is maintained outside cargo-dist.
- **Fully custom release workflow**: full control over artifacts and installers, but duplicates target builds, archives, checksums, and Homebrew publishing that cargo-dist already provides.
- **Publish to crates.io and support cargo-binstall**: the natural Rust distribution path, but the `reality`/`rlt` crate names are unavailable and the project opted out of crates.io for v0.1; `cargo-binstall` by crate name is therefore omitted (only an optional `cargo install --git` source-build note remains).
- **Apple Developer ID signing and notarization now**: removes Gatekeeper friction for browser-downloaded tarballs, but cargo-dist lacks stable notarization support and signing requires the paid Apple Developer Program; deferred until v0.1 has traction.

## Consequences

- The landing page is a single static GitHub Pages site whose primary CTA is the copyable `curl | sh` command; documentation lists GitHub Releases, the curl installer, and Homebrew as the only official channels.
- macOS browser downloads remain subject to Gatekeeper and may require "Open Anyway"; the curl installer avoids quarantine because `curl` does not apply it and also strips it defensively.
- Actual public deployment actions — making/renaming the repository, creating the Homebrew tap, enabling Pages, tagging `v0.1.0`, and triggering the first release — stay outside normal development and require an explicit deploy step.
