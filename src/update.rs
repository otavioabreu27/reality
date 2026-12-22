//! Best-effort self-update for `rlt`.
//!
//! The updater is intentionally isolated from command dispatch and Skill Provider logic.
//! Pure helpers (version, target, checksum, gating, cache freshness, manifest selection)
//! are unit-tested directly; the CLI exercises the full flow through a copied binary and
//! a loopback fake release server.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;

use crate::config::XdgPaths;
use crate::rules::sha256_hex;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
#[cfg(unix)]
use std::os::unix::process::CommandExt;

pub const NO_AUTO_UPDATE_ENV: &str = "RLT_NO_AUTO_UPDATE";
pub const AUTO_UPDATE_FORCE_ENV: &str = "RLT_AUTO_UPDATE_FORCE";
pub const SELF_UPDATED_ENV: &str = "RLT_SELF_UPDATED";
pub const RELEASE_BASE_URL_ENV: &str = "RLT_RELEASE_BASE_URL";
pub const DEFAULT_RELEASE_BASE_URL: &str = "https://github.com/otavioabreu27/reality";
pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedReleaseVersion {
    pub version: Version,
    pub prerelease: bool,
}

/// Parse a release tag or version into a numeric `major.minor.patch` version.
///
/// Accepts an optional leading `v`/`V`, ignores build metadata (`+...`), and reports
/// whether the version carries a prerelease suffix (`-...`). Anything that is not a
/// three-part numeric version is rejected so callers skip it safely.
pub fn parse_release_version(raw: &str) -> Option<ParsedReleaseVersion> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_prefix = if let Some(rest) = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
    {
        if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            rest
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    let without_build = without_prefix.split('+').next().unwrap_or("");
    let (core, prerelease) = match without_build.split_once('-') {
        Some((core, pre)) => (core, !pre.is_empty() || without_build.ends_with('-')),
        None => (without_build, false),
    };
    let mut parts = core.split('.');
    let major = parse_numeric_part(parts.next()?)?;
    let minor = parse_numeric_part(parts.next()?)?;
    let patch = parse_numeric_part(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some(ParsedReleaseVersion {
        version: Version {
            major,
            minor,
            patch,
        },
        prerelease,
    })
}

fn parse_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

/// Map a compiled-in OS/architecture pair to the cargo-dist release target triple.
pub fn release_target_for(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("x86_64-unknown-linux-musl"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-musl"),
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        _ => None,
    }
}

/// Release target triple for this build, derived from compile-time target constants.
pub fn current_release_target() -> Option<&'static str> {
    release_target_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// Validate a 64-character hexadecimal SHA-256 digest and normalize it to lowercase.
pub fn normalize_sha256(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// First whitespace-delimited token in a checksum file, skipping blank lines.
fn first_checksum_token(text: &str) -> Option<&str> {
    text.lines().find_map(|line| line.split_whitespace().next())
}

/// Parse a cargo-dist `.sha256` sidecar (`<64 hex> *<archive>`).
pub fn parse_sidecar_checksum(text: &str) -> Option<String> {
    first_checksum_token(text).and_then(normalize_sha256)
}

/// Parse `sha256.sum` and return the normalized digest for `archive_name`.
pub fn parse_sum_for_archive(text: &str, archive_name: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash_token) = parts.next() else {
            continue;
        };
        let Some(name_token) = parts.next() else {
            continue;
        };
        let name = name_token.strip_prefix('*').unwrap_or(name_token);
        if name != archive_name {
            continue;
        }
        return normalize_sha256(hash_token);
    }
    None
}

/// Interpret an environment-variable value as a boolean flag.
///
/// Empty, `0`, `false`, `no`, and `off` are false; any other non-empty value is true.
pub fn env_truthy(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    !matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

/// Whether a cached check-attempt timestamp is fresh relative to `now`.
///
/// Missing, future, and at-least-24h-old timestamps are stale.
pub fn state_is_fresh(last_checked: Option<u64>, now: u64) -> bool {
    match last_checked {
        Some(last) if now >= last => now - last < CHECK_INTERVAL_SECS,
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Eligibility {
    pub config_auto_update: bool,
    pub no_auto_update_env: bool,
    pub stderr_is_tty: bool,
    pub quiet: bool,
    pub json: bool,
    pub ci_env: bool,
    pub debug_build: bool,
    pub force_env: bool,
    pub self_updated_guard: bool,
}

impl Eligibility {
    /// Auto-update is allowed only for interactive, opted-in invocations.
    ///
    /// `RLT_AUTO_UPDATE_FORCE` bypasses only the debug-build and CI gates; explicit
    /// opt-outs, config, quiet/JSON, TTY, and the anti-loop guard always win.
    pub fn eligible(&self) -> bool {
        if self.self_updated_guard
            || self.no_auto_update_env
            || !self.config_auto_update
            || self.quiet
            || self.json
            || !self.stderr_is_tty
        {
            return false;
        }
        if !self.force_env && (self.debug_build || self.ci_env) {
            return false;
        }
        true
    }
}

#[derive(Debug, Deserialize)]
struct DistManifest {
    #[serde(default, alias = "tag")]
    announcement_tag: Option<String>,
    #[serde(default)]
    announcement_version: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default, alias = "is_prerelease")]
    announcement_is_prerelease: Option<bool>,
}

/// Decide whether the release manifest advertises a newer stable version.
///
/// Missing, malformed, prerelease, equal, and older announcements return `None`;
/// malformed JSON is an error so the caller records the attempt and skips safely.
pub fn decide_update(manifest_bytes: &[u8], current: Version) -> Result<Option<Version>> {
    let manifest: DistManifest = serde_json::from_slice(manifest_bytes)?;
    if manifest.announcement_is_prerelease.unwrap_or(false) {
        return Ok(None);
    }
    let Some(raw) = manifest
        .announcement_tag
        .as_deref()
        .or(manifest.announcement_version.as_deref())
        .or(manifest.version.as_deref())
    else {
        return Ok(None);
    };
    let Some(parsed) = parse_release_version(raw) else {
        return Ok(None);
    };
    if parsed.prerelease {
        return Ok(None);
    }
    if parsed.version > current {
        Ok(Some(parsed.version))
    } else {
        Ok(None)
    }
}

const MAX_MANIFEST_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_CHECKSUM_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_ARCHIVE_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const LOCK_STALE_AFTER: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy)]
struct UpdateLimits {
    max_manifest_bytes: usize,
    max_checksum_bytes: usize,
    max_archive_bytes: usize,
}

impl Default for UpdateLimits {
    fn default() -> Self {
        Self {
            max_manifest_bytes: MAX_MANIFEST_RESPONSE_BYTES,
            max_checksum_bytes: MAX_CHECKSUM_RESPONSE_BYTES,
            max_archive_bytes: MAX_ARCHIVE_RESPONSE_BYTES,
        }
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

enum UpdateOutcome {
    UpToDate,
    Updated { executable: PathBuf },
}

/// Run the best-effort auto-update hook. Every error is swallowed silently.
pub fn maybe_auto_update(quiet: bool, json: bool, paths: &XdgPaths) {
    let _ = try_auto_update(quiet, json, paths);
}

fn try_auto_update(quiet: bool, json: bool, paths: &XdgPaths) -> Result<()> {
    let Ok(config) = paths.load_config() else {
        return Ok(());
    };
    let eligibility = Eligibility {
        config_auto_update: config.auto_update,
        no_auto_update_env: env_flag(NO_AUTO_UPDATE_ENV),
        stderr_is_tty: io::stderr().is_terminal(),
        quiet,
        json,
        ci_env: env_flag("CI"),
        debug_build: cfg!(debug_assertions),
        force_env: env_flag(AUTO_UPDATE_FORCE_ENV),
        self_updated_guard: env_flag(SELF_UPDATED_ENV),
    };
    if !eligibility.eligible() {
        return Ok(());
    }
    let Some(target) = current_release_target() else {
        return Ok(());
    };

    let state_path = paths.update_state_file();
    if state_is_fresh(load_state(&state_path), now_unix()) {
        return Ok(());
    }

    let Some(lock) = UpdateLock::acquire(paths.update_lock_file()) else {
        return Ok(());
    };
    // Another process may have completed a check while we waited for the lock.
    if state_is_fresh(load_state(&state_path), now_unix()) {
        return Ok(());
    }

    let base = release_base_url();
    let outcome = perform_update(&base, target, env!("CARGO_PKG_VERSION"), &paths.data_dir);
    // Record the attempt regardless of outcome so failures are not retried on every run.
    let _ = write_state(&state_path, now_unix());

    if let Ok(UpdateOutcome::Updated { executable }) = outcome {
        drop(lock);
        let _ = re_exec(&executable);
    }
    Ok(())
}

fn perform_update(
    base: &str,
    target: &str,
    current_version: &str,
    data_dir: &Path,
) -> Result<UpdateOutcome> {
    perform_update_with_limits(
        base,
        target,
        current_version,
        data_dir,
        UpdateLimits::default(),
    )
}

fn perform_update_with_limits(
    base: &str,
    target: &str,
    current_version: &str,
    data_dir: &Path,
    limits: UpdateLimits,
) -> Result<UpdateOutcome> {
    let Some(current) = parse_release_version(current_version)
        .filter(|parsed| !parsed.prerelease)
        .map(|parsed| parsed.version)
    else {
        return Ok(UpdateOutcome::UpToDate);
    };

    let download_base = format!("{base}/releases/latest/download");
    let manifest_url = format!("{download_base}/dist-manifest.json");
    let manifest_body = get_ok(&manifest_url, limits.max_manifest_bytes)?;
    let Some(_newer) = decide_update(&manifest_body, current)? else {
        return Ok(UpdateOutcome::UpToDate);
    };

    let archive_name = format!("reality-{target}.tar.xz");
    let archive_url = format!("{download_base}/{archive_name}");
    let archive_bytes = get_ok(&archive_url, limits.max_archive_bytes)?;
    let expected = fetch_expected_checksum(
        &download_base,
        &archive_url,
        &archive_name,
        limits.max_checksum_bytes,
    )?;
    let actual = sha256_hex(&archive_bytes);
    if actual != expected {
        bail!("SHA-256 mismatch for {archive_name}");
    }

    let executable = env::current_exe().context("failed to resolve current executable")?;
    let temp_dir = UpdateTempDir::create(data_dir)?;
    let archive_path = temp_dir.path().join(&archive_name);
    fs::write(&archive_path, &archive_bytes)
        .with_context(|| format!("failed to write {}", archive_path.display()))?;
    let extract_dir = temp_dir.path().join("extract");
    fs::create_dir(&extract_dir).context("failed to create extraction directory")?;
    let status = Command::new("tar")
        .arg("-xJf")
        .arg(&archive_path)
        .arg("-C")
        .arg(&extract_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("failed to run tar")?;
    if !status.success() {
        bail!("failed to extract {archive_name}");
    }
    let staged_binary = locate_extracted_binary(&extract_dir, target)
        .ok_or_else(|| anyhow!("archive {archive_name} does not contain rlt"))?;
    replace_current_executable(&executable, &staged_binary)?;
    Ok(UpdateOutcome::Updated { executable })
}

fn fetch_expected_checksum(
    download_base: &str,
    archive_url: &str,
    archive_name: &str,
    max_checksum_bytes: usize,
) -> Result<String> {
    let sidecar_url = format!("{archive_url}.sha256");
    match get_ok(&sidecar_url, max_checksum_bytes) {
        Ok(body) => {
            let text = std::str::from_utf8(&body)
                .map_err(|_| anyhow!("invalid checksum sidecar encoding for {archive_name}"))?;
            if let Some(token) = first_checksum_token(text) {
                return normalize_sha256(token).ok_or_else(|| {
                    anyhow!("invalid SHA-256 checksum in sidecar for {archive_name}")
                });
            }
            // An empty sidecar has no checksum token; fall back to sha256.sum like install.sh.
        }
        Err(_) => {
            // An unavailable sidecar (for example 404 or a network error) falls back too.
        }
    }
    let sum_url = format!("{download_base}/sha256.sum");
    let body = get_ok(&sum_url, max_checksum_bytes)?;
    let text = std::str::from_utf8(&body).context("invalid sha256.sum encoding")?;
    parse_sum_for_archive(text, archive_name)
        .ok_or_else(|| anyhow!("no SHA-256 checksum for {archive_name}"))
}

fn get_ok(url: &str, max_body_bytes: usize) -> Result<Vec<u8>> {
    let response = crate::http::get(url, max_body_bytes)?;
    if !(200..300).contains(&response.status) {
        bail!("GET {url} failed with HTTP {}", response.status);
    }
    Ok(response.body)
}

fn release_base_url() -> String {
    if let Ok(value) = env::var(RELEASE_BASE_URL_ENV) {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return trimmed.trim_end_matches('/').to_string();
        }
    }
    DEFAULT_RELEASE_BASE_URL.to_string()
}

fn env_flag(name: &str) -> bool {
    env::var(name)
        .map(|value| env_truthy(&value))
        .unwrap_or(false)
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateState {
    last_checked: u64,
}

fn parse_state(raw: &[u8]) -> Option<u64> {
    serde_json::from_slice::<UpdateState>(raw)
        .ok()
        .map(|state| state.last_checked)
}

fn load_state(path: &Path) -> Option<u64> {
    parse_state(&fs::read(path).ok()?)
}

fn write_state(path: &Path, now: u64) -> Result<()> {
    let payload = serde_json::to_vec(&serde_json::json!({ "last_checked": now }))?;
    crate::domain::write_atomic(path, &payload)
}

struct UpdateLock {
    path: PathBuf,
}

impl UpdateLock {
    fn acquire(path: PathBuf) -> Option<Self> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if try_create_lock_file(&path) {
            return Some(Self { path });
        }
        if lock_is_stale(&path) {
            let _ = fs::remove_file(&path);
            if try_create_lock_file(&path) {
                return Some(Self { path });
            }
        }
        None
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn try_create_lock_file(path: &Path) -> bool {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .is_ok()
}

fn lock_is_stale(path: &Path) -> bool {
    fs::metadata(path)
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age > LOCK_STALE_AFTER)
}

/// Create a uniquely named entry under `parent`, retrying name collisions.
fn create_unique_entry<T>(
    parent: &Path,
    name_prefix: &str,
    description: &str,
    mut create: impl FnMut(&Path) -> io::Result<T>,
) -> Result<(PathBuf, T)> {
    for _ in 0..100 {
        let path = parent.join(format!("{name_prefix}{}", unique_suffix()));
        match create(&path) {
            Ok(value) => return Ok((path, value)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(anyhow!(
                    "failed to create {description} {}: {err}",
                    path.display()
                ));
            }
        }
    }
    bail!(
        "failed to create a unique {description} in {}",
        parent.display()
    )
}

struct UpdateTempDir {
    path: PathBuf,
}

impl UpdateTempDir {
    fn create(data_dir: &Path) -> Result<Self> {
        fs::create_dir_all(data_dir)
            .with_context(|| format!("failed to create {}", data_dir.display()))?;
        let (path, ()) =
            create_unique_entry(data_dir, ".rlt-update.", "update temp directory", |path| {
                let mut builder = fs::DirBuilder::new();
                #[cfg(unix)]
                builder.mode(0o700);
                builder.create(path)
            })?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for UpdateTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let count = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{}.{}.{}", std::process::id(), nanos, count)
}

fn locate_extracted_binary(extract_dir: &Path, target: &str) -> Option<PathBuf> {
    let expected = extract_dir.join(format!("reality-{target}")).join("rlt");
    if is_executable_file(&expected) {
        return Some(expected);
    }
    find_executable_file_named(extract_dir, "rlt", 0)
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    if !metadata.file_type().is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        false
    }
}

fn find_executable_file_named(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    if depth > 6 {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            subdirs.push(path);
        } else if metadata.is_file()
            && entry.file_name().to_string_lossy() == name
            && is_executable_file(&path)
        {
            return Some(path);
        }
    }
    subdirs.sort();
    for subdir in subdirs {
        if let Some(found) = find_executable_file_named(&subdir, name, depth + 1) {
            return Some(found);
        }
    }
    None
}

struct TempFileGuard {
    path: Option<PathBuf>,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
        }
    }
}

fn replace_current_executable(executable: &Path, staged_binary: &Path) -> Result<()> {
    let metadata = fs::metadata(executable)
        .with_context(|| format!("failed to inspect {}", executable.display()))?;
    if !metadata.file_type().is_file() {
        bail!("current executable is not a regular file");
    }
    if metadata.permissions().readonly() {
        bail!("current executable is read-only");
    }
    let parent = executable
        .parent()
        .ok_or_else(|| anyhow!("current executable has no parent directory"))?;
    let base_name = executable
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("rlt")
        .to_string();

    let (tmp_path, mut tmp_file) = create_temp_file(parent, &base_name)?;
    let mut guard = TempFileGuard::new(tmp_path.clone());
    let mut source = File::open(staged_binary)
        .with_context(|| format!("failed to open {}", staged_binary.display()))?;
    io::copy(&mut source, &mut tmp_file).context("failed to stage updated binary")?;
    tmp_file
        .sync_all()
        .context("failed to sync updated binary")?;
    #[cfg(unix)]
    {
        let original_mode = metadata.permissions().mode() & 0o777;
        let permissions = fs::Permissions::from_mode(original_mode | 0o100);
        fs::set_permissions(&tmp_path, permissions).context("failed to set executable mode")?;
    }
    drop(tmp_file);
    fs::rename(&tmp_path, executable)
        .with_context(|| format!("failed to replace {}", executable.display()))?;
    guard.disarm();
    if let Ok(parent_dir) = File::open(parent) {
        let _ = parent_dir.sync_all();
    }
    Ok(())
}

fn create_temp_file(parent: &Path, base_name: &str) -> Result<(PathBuf, File)> {
    create_unique_entry(parent, &format!(".{base_name}.tmp."), "temp file", |path| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        options.open(path)
    })
}

fn re_exec(executable: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let args: Vec<_> = env::args_os().skip(1).collect();
        let mut command = Command::new(executable);
        command.args(args).env(SELF_UPDATED_ENV, "1");
        let err = command.exec();
        Err(anyhow!("failed to re-exec {}: {err}", executable.display()))
    }
    #[cfg(not(unix))]
    {
        let _ = executable;
        bail!("self-update re-exec is only supported on Unix")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn version(major: u64, minor: u64, patch: u64) -> Version {
        Version {
            major,
            minor,
            patch,
        }
    }

    fn allowed_eligibility() -> Eligibility {
        Eligibility {
            config_auto_update: true,
            no_auto_update_env: false,
            stderr_is_tty: true,
            quiet: false,
            json: false,
            ci_env: false,
            debug_build: false,
            force_env: false,
            self_updated_guard: false,
        }
    }

    #[test]
    fn parses_release_versions_with_optional_prefix_and_build_metadata() {
        let parsed = parse_release_version(" v0.2.0 ").expect("parse v prefix");
        assert_eq!(parsed.version, version(0, 2, 0));
        assert!(!parsed.prerelease);

        let parsed = parse_release_version("V1.10.3").expect("parse uppercase V");
        assert_eq!(parsed.version, version(1, 10, 3));

        let parsed = parse_release_version("0.2.0+build.5").expect("parse build metadata");
        assert_eq!(parsed.version, version(0, 2, 0));
        assert!(!parsed.prerelease);

        let prerelease = parse_release_version("v0.2.0-rc.1").expect("parse prerelease");
        assert_eq!(prerelease.version, version(0, 2, 0));
        assert!(prerelease.prerelease);
    }

    #[test]
    fn rejects_malformed_release_versions_and_compares_numerically() {
        for raw in ["", "nightly", "1.2", "1.2.3.4", "1.x.3", "v"] {
            assert!(
                parse_release_version(raw).is_none(),
                "expected '{raw}' to be unparseable"
            );
        }
        assert!(version(0, 10, 0) > version(0, 9, 9));
        assert!(version(1, 0, 0) > version(0, 99, 99));
    }

    #[test]
    fn release_target_mapping_covers_all_four_supported_targets_only() {
        assert_eq!(
            release_target_for("linux", "x86_64"),
            Some("x86_64-unknown-linux-musl")
        );
        assert_eq!(
            release_target_for("linux", "aarch64"),
            Some("aarch64-unknown-linux-musl")
        );
        assert_eq!(
            release_target_for("macos", "aarch64"),
            Some("aarch64-apple-darwin")
        );
        assert_eq!(
            release_target_for("macos", "x86_64"),
            Some("x86_64-apple-darwin")
        );
        assert_eq!(release_target_for("windows", "x86_64"), None);
        assert_eq!(release_target_for("linux", "riscv64"), None);
        assert_eq!(release_target_for("freebsd", "x86_64"), None);
        assert!(current_release_target().is_some());
    }

    #[test]
    fn checksum_parsers_validate_and_normalize_64_hex() {
        let lower = "a".repeat(64);
        let upper = "A".repeat(64);
        assert_eq!(normalize_sha256(&lower), Some(lower.clone()));
        assert_eq!(normalize_sha256(&upper), Some(lower.clone()));
        assert_eq!(normalize_sha256(&"g".repeat(64)), None);
        assert_eq!(normalize_sha256(&"a".repeat(63)), None);
        assert_eq!(normalize_sha256(&"a".repeat(65)), None);
        assert_eq!(normalize_sha256(""), None);
    }

    #[test]
    fn sidecar_and_sum_parsers_match_installer_formats() {
        let archive = "reality-x86_64-unknown-linux-musl.tar.xz";
        let hash = "b".repeat(64);
        let sidecar = format!("{hash} *{archive}\n\n");
        assert_eq!(parse_sidecar_checksum(&sidecar), Some(hash.clone()));
        let sidecar_space = format!("{}  {archive}\n", hash.to_uppercase());
        assert_eq!(parse_sidecar_checksum(&sidecar_space), Some(hash.clone()));
        let sidecar_leading_blank = format!("\n \n{hash} *{archive}\n");
        assert_eq!(
            parse_sidecar_checksum(&sidecar_leading_blank),
            Some(hash.clone())
        );
        assert_eq!(parse_sidecar_checksum("not-a-checksum\n"), None);
        assert_eq!(parse_sidecar_checksum(""), None);

        let other_hash = "c".repeat(64);
        let sum =
            format!("{other_hash} *reality-aarch64-apple-darwin.tar.xz\n{hash} *{archive}\n\n");
        assert_eq!(parse_sum_for_archive(&sum, archive), Some(hash.clone()));
        assert_eq!(
            parse_sum_for_archive(&sum, "reality-x86_64-apple-darwin.tar.xz"),
            None
        );
        let bad_sum = format!("{} *{archive}\n", "z".repeat(64));
        assert_eq!(parse_sum_for_archive(&bad_sum, archive), None);
    }

    #[test]
    fn env_truthy_accepts_truthy_and_rejects_falsey_values() {
        for value in ["1", "true", "TRUE", "yes", "on", "anything"] {
            assert!(env_truthy(value), "expected '{value}' to be truthy");
        }
        for value in ["", "  ", "0", "false", "FALSE", "no", "off"] {
            assert!(!env_truthy(value), "expected '{value}' to be falsey");
        }
    }

    #[test]
    fn cache_state_is_fresh_within_24_hours_only() {
        let now = 1_700_000_000;
        assert!(!state_is_fresh(None, now));
        assert!(state_is_fresh(Some(now), now));
        assert!(state_is_fresh(Some(now - CHECK_INTERVAL_SECS + 1), now));
        assert!(!state_is_fresh(Some(now - CHECK_INTERVAL_SECS), now));
        assert!(!state_is_fresh(Some(now - CHECK_INTERVAL_SECS - 1), now));
        assert!(!state_is_fresh(Some(now + 1), now));
    }

    #[test]
    fn cache_state_parser_accepts_only_canonical_last_checked_object() {
        assert_eq!(parse_state(br#"{"last_checked":42}"#), Some(42));

        let rejected: &[&[u8]] = &[
            br#"{"checked_at":43}"#,
            br#"{"custom":44}"#,
            br#"{"last_checked":45,"extra":true}"#,
            br#"{"last_checked":"46"}"#,
            br#"{"last_checked":47.5}"#,
            br#"{"last_checked":-1}"#,
            br#"47"#,
            br#""47""#,
            b"{}",
            b"not json",
            b"",
        ];
        for raw in rejected {
            assert_eq!(
                parse_state(raw),
                None,
                "expected {:?} to be rejected as non-canonical state",
                String::from_utf8_lossy(raw)
            );
        }
    }

    fn serve_routes_once(routes: HashMap<String, Vec<u8>>) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback test server");
        let addr = listener.local_addr().expect("loopback test server address");
        let expected_requests = routes.len();
        let handle = thread::spawn(move || {
            for _ in 0..expected_requests {
                let (mut stream, _) = listener.accept().expect("accept loopback request");
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 1024];
                let header_end = loop {
                    if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                        break end + 4;
                    }
                    let read = stream.read(&mut chunk).expect("read loopback request");
                    if read == 0 {
                        break buffer.len();
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                };
                let head = String::from_utf8_lossy(&buffer[..header_end]);
                let target = head
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("");
                let (status, body) = match routes.get(target) {
                    Some(body) => ("200 OK", body.clone()),
                    None => ("404 Not Found", b"not found".to_vec()),
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn archive_download_respects_configured_size_cap() {
        let target = current_release_target().expect("supported host release target");
        let manifest_path = "/releases/latest/download/dist-manifest.json".to_string();
        let archive_path = format!("/releases/latest/download/reality-{target}.tar.xz");
        let routes = HashMap::from([
            (
                manifest_path,
                br#"{"announcement_tag":"v9.9.9","announcement_is_prerelease":false}"#.to_vec(),
            ),
            (archive_path, vec![0u8; 128]),
        ]);
        let (base, handle) = serve_routes_once(routes);
        let temp = tempfile::tempdir().expect("create update temp dir");
        let limits = UpdateLimits {
            max_manifest_bytes: 1024,
            max_checksum_bytes: 1024,
            max_archive_bytes: 32,
        };

        let error = match perform_update_with_limits(&base, target, "0.1.0", temp.path(), limits) {
            Ok(_) => panic!("oversized archive should fail before extraction"),
            Err(err) => err,
        };
        handle.join().expect("join loopback test server");

        let message = format!("{error:#}");
        assert!(
            message.contains("exceeds the limit of 32 bytes"),
            "archive size cap should be enforced, got: {message}"
        );
    }

    #[test]
    fn eligibility_matrix_enforces_gates_and_force_semantics() {
        assert!(allowed_eligibility().eligible());

        let mut no_update = allowed_eligibility();
        no_update.no_auto_update_env = true;
        assert!(!no_update.eligible());
        no_update.force_env = true;
        assert!(!no_update.eligible());

        let mut config_off = allowed_eligibility();
        config_off.config_auto_update = false;
        config_off.force_env = true;
        assert!(!config_off.eligible());

        let mut no_tty = allowed_eligibility();
        no_tty.stderr_is_tty = false;
        no_tty.force_env = true;
        assert!(!no_tty.eligible());

        for mutate in [
            |eligibility: &mut Eligibility| eligibility.quiet = true,
            |eligibility: &mut Eligibility| eligibility.json = true,
        ] {
            let mut eligibility = allowed_eligibility();
            mutate(&mut eligibility);
            eligibility.force_env = true;
            assert!(!eligibility.eligible());
        }

        let mut debug_feature = allowed_eligibility();
        debug_feature.debug_build = true;
        assert!(!debug_feature.eligible());
        debug_feature.force_env = true;
        assert!(debug_feature.eligible());

        let mut ci = allowed_eligibility();
        ci.ci_env = true;
        assert!(!ci.eligible());
        ci.force_env = true;
        assert!(ci.eligible());

        let mut guard = allowed_eligibility();
        guard.self_updated_guard = true;
        guard.force_env = true;
        assert!(!guard.eligible());
    }

    #[test]
    fn manifest_selection_skips_prerelease_missing_malformed_and_non_newer() {
        let current = version(0, 1, 0);
        let newer = serde_json::to_vec(&json!({
            "announcement_tag": "v0.2.0",
            "announcement_is_prerelease": false,
        }))
        .unwrap();
        assert_eq!(
            decide_update(&newer, current).unwrap(),
            Some(version(0, 2, 0))
        );

        for tag in ["v0.1.0", "v0.0.9", "nightly", "v0.2.0-rc.1"] {
            let manifest = serde_json::to_vec(&json!({
                "announcement_tag": tag,
                "announcement_is_prerelease": false,
            }))
            .unwrap();
            assert_eq!(
                decide_update(&manifest, current).unwrap(),
                None,
                "tag '{tag}' should not trigger an update"
            );
        }

        let prerelease_flag = serde_json::to_vec(&json!({
            "announcement_tag": "v0.2.0",
            "announcement_is_prerelease": true,
        }))
        .unwrap();
        assert_eq!(decide_update(&prerelease_flag, current).unwrap(), None);

        assert_eq!(decide_update(b"{}", current).unwrap(), None);
        assert_eq!(
            decide_update(br#"{"announcement_tag":"v0.2.0"}"#, current).unwrap(),
            Some(version(0, 2, 0))
        );
        assert!(decide_update(b"not json", current).is_err());
    }
}
