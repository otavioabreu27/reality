use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::XdgPaths;
use crate::domain::{write_atomic, ContentHash};
use crate::provider::{parse_provider_scheme, ProviderInstallSpec};
use crate::source::UpstreamUnavailableError;
use crate::store::{compute_dir_hash, store_skill_dir_txn, validate_skill_dir};
use crate::store_txn::StoreTxn;
use crate::ui::{Prompter, Ui};

/// Parsed installation target: local filesystem path, Git repository spec, or Skill Provider source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallTarget {
    LocalPath(PathBuf),
    Git(GitSkillSpec),
    Provider(ProviderInstallSpec),
}

/// Parsed Git/GitHub source specification:
/// `<owner/repo | full-git-url>[@skill1,skill2][#ref]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSkillSpec {
    pub raw: String,
    pub url: String,
    pub skills: Vec<String>,
    pub git_ref: Option<String>,
}

/// A validated skill discovered in a Git repository commit and cached in the Skill Store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredSkill {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    pub store_path: PathBuf,
    pub content_hash: String,
}

/// Cached raw snapshot of all discovered skills at an exact Git commit SHA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitSnapshot {
    pub url: String,
    pub commit: String,
    pub skills: Vec<DiscoveredSkill>,
}

/// Classify a `rlt plugin add` source without accepting Git-spec suffix grammar.
///
/// Plugin component and ref selection is expressed only through documented flags
/// (`--component` and `--ref`); `owner/repo@component#ref` is rejected with guidance.
pub fn classify_plugin_source(raw: &str, base_url: &str) -> Result<InstallTarget> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("plugin source cannot be empty");
    }
    if is_explicit_local_path(trimmed)
        || is_windows_drive_path(trimmed)
        || trimmed.contains('\\')
        || Path::new(trimmed).exists()
    {
        return Ok(InstallTarget::LocalPath(PathBuf::from(trimmed)));
    }
    if is_full_git_url(trimmed) {
        if plugin_source_has_suffix(trimmed) {
            bail!(
                "plugin source suffix syntax is not supported: use `--component <name>` for component selection and `--ref <git-ref>` for a Git ref"
            );
        }
        let spec = parse_git_spec(trimmed, base_url)?;
        return Ok(InstallTarget::Git(spec));
    }
    let provider_candidate = raw.trim_start();
    if let Some(provider) = parse_provider_scheme(provider_candidate)? {
        if raw != provider_candidate {
            bail!(
                "invalid Skill Provider locator '{}': leading whitespace is not allowed",
                provider_candidate
            );
        }
        return Ok(InstallTarget::Provider(provider));
    }
    if plugin_source_has_suffix(trimmed) {
        bail!(
            "plugin source suffix syntax is not supported: use `--component <name>` for component selection and `--ref <git-ref>` for a Git ref"
        );
    }
    if looks_like_github_shorthand(trimmed) {
        let spec = parse_git_spec(trimmed, base_url)?;
        return Ok(InstallTarget::Git(spec));
    }
    Ok(InstallTarget::LocalPath(PathBuf::from(trimmed)))
}

fn plugin_source_has_suffix(raw: &str) -> bool {
    if raw.contains('#') {
        return true;
    }
    let after_userinfo = if let Some(scheme) = raw.find("://") {
        let after = &raw[scheme + 3..];
        after.find('/').map(|p| &after[p..]).unwrap_or("")
    } else if let Some(rest) = raw.strip_prefix("git@") {
        rest.find(':').map(|p| &rest[p + 1..]).unwrap_or("")
    } else {
        raw
    };
    after_userinfo
        .rsplit('/')
        .next()
        .is_some_and(|segment| segment.contains('@'))
}

pub fn classify_install_target(raw: &str, base_url: &str) -> Result<InstallTarget> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("install target cannot be empty");
    }

    // Explicit local path prefixes always win.
    if is_explicit_local_path(trimmed) || is_windows_drive_path(trimmed) {
        return Ok(InstallTarget::LocalPath(PathBuf::from(trimmed)));
    }

    // Full Git URLs are unambiguous (and contain a scheme colon).
    if is_full_git_url(trimmed) {
        let spec = parse_git_spec(trimmed, base_url)?;
        return Ok(InstallTarget::Git(spec));
    }

    // Explicit Skill Provider schemes take precedence over local-path fallback.
    // Parse the untrimmed argument so whitespace in the locator is rejected, not normalized.
    let provider_candidate = raw.trim_start();
    if let Some(provider) = parse_provider_scheme(provider_candidate)? {
        if raw != provider_candidate {
            bail!(
                "invalid Skill Provider locator '{}': leading whitespace is not allowed",
                provider_candidate
            );
        }
        return Ok(InstallTarget::Provider(provider));
    }

    if trimmed.contains('\\') || Path::new(trimmed).exists() {
        return Ok(InstallTarget::LocalPath(PathBuf::from(trimmed)));
    }

    if looks_like_github_shorthand(trimmed) {
        let spec = parse_git_spec(trimmed, base_url)?;
        return Ok(InstallTarget::Git(spec));
    }

    // Fall back to LocalPath so non-existent local paths produce the familiar error message.
    Ok(InstallTarget::LocalPath(PathBuf::from(trimmed)))
}

fn is_explicit_local_path(s: &str) -> bool {
    s.starts_with('/')
        || s.starts_with("./")
        || s.starts_with("../")
        || s == "."
        || s == ".."
        || s.starts_with("~/")
}

fn is_windows_drive_path(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn is_full_git_url(s: &str) -> bool {
    s.starts_with("https://")
        || s.starts_with("http://")
        || s.starts_with("file://")
        || s.starts_with("ssh://")
        || s.starts_with("git://")
        || s.starts_with("git@")
}

fn looks_like_github_shorthand(s: &str) -> bool {
    let (without_ref, _) = split_ref_suffix(s);
    let (base, _) = split_skill_suffix(without_ref);
    let mut parts = base.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(owner), Some(repo), None) => {
            !owner.is_empty()
                && !repo.is_empty()
                && !owner.contains(char::is_whitespace)
                && !repo.contains(char::is_whitespace)
                && !owner.contains(':')
        }
        _ => false,
    }
}

/// Parse `<owner/repo | full-git-url>[@skill1,skill2][#ref]` into a normalized `GitSkillSpec`.
pub fn parse_git_spec(raw: &str, base_url: &str) -> Result<GitSkillSpec> {
    let trimmed = raw.trim();
    let (without_ref, git_ref) = split_ref_suffix(trimmed);
    let (repo_part, skills_part) = split_skill_suffix(without_ref);

    if repo_part.is_empty() {
        bail!("invalid git skill spec '{raw}': missing repository");
    }

    let skills = match skills_part {
        Some(list) => {
            let parsed: Vec<String> = list
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            if parsed.is_empty() {
                bail!("invalid git skill spec '{raw}': empty skill selector after '@'");
            }
            parsed
        }
        None => Vec::new(),
    };

    let git_ref = match git_ref {
        Some(r) => {
            let r = r.trim();
            if r.is_empty() {
                bail!("invalid git skill spec '{raw}': empty ref after '#'");
            }
            Some(r.to_string())
        }
        None => None,
    };

    let url = if is_full_git_url(repo_part) {
        repo_part.to_string()
    } else {
        resolve_shorthand_url(repo_part, base_url)?
    };

    Ok(GitSkillSpec {
        raw: trimmed.to_string(),
        url,
        skills,
        git_ref,
    })
}

fn split_ref_suffix(s: &str) -> (&str, Option<&str>) {
    match s.rsplit_once('#') {
        Some((before, after)) => (before, Some(after)),
        None => (s, None),
    }
}

fn split_skill_suffix(s: &str) -> (&str, Option<&str>) {
    // Skip any '@' belonging to userinfo (e.g. `git@github.com:owner/repo.git` or `https://user@host/...`).
    let search_start = if let Some(scheme_pos) = s.find("://") {
        let after_scheme = scheme_pos + 3;
        s[after_scheme..]
            .find('/')
            .map(|p| after_scheme + p)
            .unwrap_or(s.len())
    } else if s.starts_with("git@") {
        s.find(':').map(|p| p + 1).unwrap_or(s.len())
    } else {
        0
    };

    let tail = &s[search_start..];
    match tail.rsplit_once('@') {
        Some((before_tail, after)) => {
            let split_at = search_start + before_tail.len();
            (&s[..split_at], Some(after))
        }
        None => (s, None),
    }
}

fn resolve_shorthand_url(shorthand: &str, base_url: &str) -> Result<String> {
    let mut parts = shorthand.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        bail!("invalid repository shorthand '{shorthand}': expected 'owner/repo'");
    };
    if owner.is_empty() || repo.is_empty() {
        bail!("invalid repository shorthand '{shorthand}': expected 'owner/repo'");
    }

    let base = base_url.trim_end_matches('/');
    if let Some(local_base) = base.strip_prefix("file://") {
        let base_path = Path::new(local_base);
        let with_git = base_path.join(owner).join(format!("{repo}.git"));
        if with_git.exists() {
            return Ok(format!("file://{}", with_git.display()));
        }
        let plain = base_path.join(owner).join(repo);
        return Ok(format!("file://{}", plain.display()));
    }
    if Path::new(base).is_absolute() {
        let base_path = Path::new(base);
        let with_git = base_path.join(owner).join(format!("{repo}.git"));
        if with_git.exists() {
            return Ok(format!("file://{}", with_git.display()));
        }
        let plain = base_path.join(owner).join(repo);
        return Ok(format!("file://{}", plain.display()));
    }

    if repo.ends_with(".git") {
        Ok(format!("{base}/{owner}/{repo}"))
    } else {
        Ok(format!("{base}/{owner}/{repo}.git"))
    }
}

/// Return true if `git_ref` looks like an explicit Git commit SHA (7..=40 hex chars).
pub fn is_sha_pin(git_ref: Option<&str>) -> bool {
    let Some(r) = git_ref.map(str::trim) else {
        return false;
    };
    (7..=40).contains(&r.len()) && r.chars().all(|c| c.is_ascii_hexdigit())
}

/// Resolve a manifest Git repository URL, expanding `owner/repo` shorthands with `base_url`.
pub fn normalize_git_url(raw: &str, base_url: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("git url cannot be empty");
    }
    if is_full_git_url(trimmed) {
        return Ok(trimmed.to_string());
    }
    if looks_like_github_shorthand(trimmed) {
        return resolve_shorthand_url(trimmed, base_url);
    }
    Ok(trimmed.to_string())
}

/// Select which skills from a `CommitSnapshot` should be installed.
pub fn select_skills<P: Prompter>(
    snapshot: &CommitSnapshot,
    spec: &GitSkillSpec,
    install_all: bool,
    interactive: bool,
    prompter: &P,
) -> Result<Vec<DiscoveredSkill>> {
    if snapshot.skills.is_empty() {
        bail!(
            "no valid SKILL.md found in repository '{}' at commit {}",
            snapshot.url,
            short_sha(&snapshot.commit)
        );
    }

    // Explicit `@skill1,skill2` filter.
    if !spec.skills.is_empty() {
        let mut selected = Vec::new();
        let mut missing = Vec::new();
        for req in &spec.skills {
            if let Some(found) = snapshot.skills.iter().find(|s| s.name == *req) {
                if !selected
                    .iter()
                    .any(|s: &DiscoveredSkill| s.name == found.name)
                {
                    selected.push(found.clone());
                }
            } else {
                missing.push(req.clone());
            }
        }
        if !missing.is_empty() {
            let available = snapshot
                .skills
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            bail!(
                "requested skill(s) not found in '{}' at {}: {}\nAvailable skills: {}",
                snapshot.url,
                short_sha(&snapshot.commit),
                missing.join(", "),
                available
            );
        }
        return Ok(selected);
    }

    // Explicit `--all`.
    if install_all {
        return Ok(snapshot.skills.clone());
    }

    // Single-skill repository installs directly.
    if snapshot.skills.len() == 1 {
        return Ok(snapshot.skills.clone());
    }

    // Multi-skill repository without filter or `--all`.
    if interactive {
        let items: Vec<String> = snapshot
            .skills
            .iter()
            .map(|s| format!("{} - {}", s.name, s.description))
            .collect();
        let prompt = format!(
            "Repository '{}' contains {} skills. Select skills to install:",
            spec.raw,
            snapshot.skills.len()
        );
        let indices = prompter
            .multi_select(&prompt, &items)
            .context("failed to read interactive skill selection")?;
        if indices.is_empty() {
            bail!("no skills selected; installation cancelled");
        }
        let mut selected = Vec::new();
        for idx in indices {
            if let Some(skill) = snapshot.skills.get(idx) {
                selected.push(skill.clone());
            }
        }
        return Ok(selected);
    }

    let list = snapshot
        .skills
        .iter()
        .map(|s| format!("  - {}: {}", s.name, s.description))
        .collect::<Vec<_>>()
        .join("\n");
    bail!(
        "repository '{}' contains {} skills:\n{list}\nRe-run with `@<skill1,skill2>` (e.g. `rlt install {}@{}`) or pass `--all` to install all discovered skills.",
        spec.url,
        snapshot.skills.len(),
        spec.raw,
        snapshot.skills[0].name
    );
}

/// Shorten a Git commit SHA to 12 characters for human-readable output.
pub fn short_sha(sha: &str) -> &str {
    crate::domain::short_hash(sha)
}

pub(crate) fn url_cache_key(url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    let digest = hasher.finalize();
    bytes_to_hex(&digest)[..24].to_string()
}

pub(crate) fn git_store_dir(paths: &XdgPaths) -> PathBuf {
    paths.store_dir().join("git")
}

pub(crate) fn bare_repo_path(paths: &XdgPaths, url_key: &str) -> PathBuf {
    git_store_dir(paths)
        .join("repos")
        .join(format!("{url_key}.git"))
}

pub(crate) fn commit_snapshot_path(paths: &XdgPaths, url_key: &str, commit: &str) -> PathBuf {
    git_store_dir(paths)
        .join("commits")
        .join(url_key)
        .join(format!("{commit}.json"))
}

pub(crate) fn save_commit_snapshot(
    paths: &XdgPaths,
    url_key: &str,
    snapshot: &CommitSnapshot,
    txn: Option<&StoreTxn>,
) -> Result<()> {
    let path = commit_snapshot_path(paths, url_key, &snapshot.commit);
    let json = serde_json::to_string_pretty(snapshot)?;
    match txn {
        Some(txn) => txn.write_atomic(&path, json.as_bytes()),
        None => write_atomic(&path, json.as_bytes()),
    }
}

pub(crate) fn fetch_bare_repo(url: &str, bare_repo: &Path, txn: Option<&StoreTxn>) -> Result<()> {
    if let Some(txn) = txn {
        txn.guard_path(bare_repo)?;
    }
    if bare_repo.join("HEAD").exists() {
        let output = Command::new("git")
            .args([
                "-C",
                &bare_repo.to_string_lossy(),
                "fetch",
                "--prune",
                "--force",
                "--tags",
                "origin",
                "+refs/heads/*:refs/heads/*",
                "+HEAD:refs/remotes/origin/HEAD",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| {
                anyhow::Error::new(UpstreamUnavailableError(format!(
                    "failed to execute git fetch for '{url}': {err}"
                )))
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(anyhow::Error::new(UpstreamUnavailableError(format!(
                "failed to fetch git repository '{url}': {}",
                stderr.trim()
            ))));
        }
        return Ok(());
    }

    if let Some(parent) = bare_repo.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!("failed to create git cache directory {}", parent.display())
        })?;
    }

    let output = Command::new("git")
        .args([
            "clone",
            "--bare",
            "--quiet",
            url,
            &bare_repo.to_string_lossy(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| {
            anyhow::Error::new(UpstreamUnavailableError(format!(
                "failed to execute git clone for '{url}': {err}"
            )))
        })?;

    if !output.status.success() {
        let _ = fs::remove_dir_all(bare_repo);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow::Error::new(UpstreamUnavailableError(format!(
            "failed to clone git repository '{url}': {}",
            stderr.trim()
        ))));
    }

    // Ensure origin/HEAD tracks the remote default branch for subsequent fetches.
    let _ = Command::new("git")
        .args([
            "-C",
            &bare_repo.to_string_lossy(),
            "remote",
            "set-head",
            "origin",
            "-a",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    Ok(())
}

pub(crate) fn resolve_commit_in_bare_repo(
    bare_repo: &Path,
    url: &str,
    git_ref: Option<&str>,
) -> Result<String> {
    let repo_str = bare_repo.to_string_lossy();
    let candidates: Vec<String> = match git_ref {
        None => vec!["refs/remotes/origin/HEAD".to_string(), "HEAD".to_string()],
        Some(r) => vec![
            format!("refs/tags/{r}^{{commit}}"),
            format!("refs/heads/{r}^{{commit}}"),
            format!("refs/remotes/origin/{r}^{{commit}}"),
            format!("{r}^{{commit}}"),
        ],
    };

    for cand in &candidates {
        let output = Command::new("git")
            .args(["-C", &repo_str, "rev-parse", "--verify", "--quiet", cand])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .map_err(|err| {
                anyhow::Error::new(UpstreamUnavailableError(format!(
                    "failed to execute git rev-parse for '{url}': {err}"
                )))
            })?;
        if output.status.success() {
            let sha = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !sha.is_empty() {
                return Ok(sha);
            }
        }
    }

    match git_ref {
        Some(r) => Err(anyhow::Error::new(UpstreamUnavailableError(format!(
            "ref '{r}' not found in git repository '{url}'"
        )))),
        None => Err(anyhow::Error::new(UpstreamUnavailableError(format!(
            "could not resolve default HEAD commit in git repository '{url}'"
        )))),
    }
}

pub(crate) fn git_fetch_repo<U: Ui>(
    paths: &XdgPaths,
    url: &str,
    fetched: &mut BTreeMap<String, Result<PathBuf, String>>,
    txn: Option<&StoreTxn>,
    ui: &U,
) -> Result<PathBuf> {
    if let Some(existing) = fetched.get(url) {
        return match existing {
            Ok(path) => Ok(path.clone()),
            Err(message) => Err(anyhow::Error::new(UpstreamUnavailableError(
                message.clone(),
            ))),
        };
    }
    let url_key = url_cache_key(url);
    let bare_repo = bare_repo_path(paths, &url_key);
    let result = ui.with_spinner(&format!("Fetching {url}"), || {
        fetch_bare_repo(url, &bare_repo, txn)
    });
    match result {
        Ok(()) => {
            fetched.insert(url.to_string(), Ok(bare_repo.clone()));
            Ok(bare_repo)
        }
        Err(err) => {
            fetched.insert(url.to_string(), Err(format!("{err:#}")));
            Err(err)
        }
    }
}

/// Load a cached raw commit snapshot from disk, verifying component store integrity.
pub(crate) fn load_commit_snapshot(
    paths: &XdgPaths,
    url_key: &str,
    commit: &str,
) -> Result<Option<CommitSnapshot>> {
    let path = commit_snapshot_path(paths, url_key, commit);
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path)
        .with_context(|| format!("failed to read git commit cache {}", path.display()))?;
    let snapshot: CommitSnapshot = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse git commit cache {}", path.display()))?;

    for skill in &snapshot.skills {
        if !skill.store_path.is_dir() {
            return Ok(None);
        }
        let actual = ContentHash::prefixed_hex(&compute_dir_hash(&skill.store_path)?);
        if actual != skill.content_hash {
            bail!(
                "cached git snapshot for '{}' at {} failed integrity check for skill '{}': expected {}, got {}",
                snapshot.url,
                short_sha(commit),
                skill.name,
                skill.content_hash,
                actual
            );
        }
    }
    Ok(Some(snapshot))
}

/// Load or index the raw commit snapshot once per invocation.
pub(crate) fn ensure_commit_snapshot<U: Ui>(
    paths: &XdgPaths,
    bare_repo: &Path,
    url: &str,
    commit: &str,
    cache: &mut BTreeMap<(String, String), CommitSnapshot>,
    txn: Option<&StoreTxn>,
    ui: &U,
) -> Result<(CommitSnapshot, bool)> {
    let url_key = url_cache_key(url);
    let key = (url_key.clone(), commit.to_string());
    if let Some(snapshot) = cache.get(&key) {
        return Ok((snapshot.clone(), true));
    }
    if let Some(snapshot) = load_commit_snapshot(paths, &url_key, commit)? {
        cache.insert(key, snapshot.clone());
        return Ok((snapshot, true));
    }
    let snapshot = ui.with_spinner(&format!("Indexing skills at {}", short_sha(commit)), || {
        index_commit_snapshot(paths, bare_repo, url, &url_key, commit, txn)
    })?;
    cache.insert(key, snapshot.clone());
    Ok((snapshot, false))
}

pub(crate) fn index_commit_snapshot(
    paths: &XdgPaths,
    bare_repo: &Path,
    url: &str,
    url_key: &str,
    commit: &str,
    txn: Option<&StoreTxn>,
) -> Result<CommitSnapshot> {
    let tmp_root = make_temp_checkout_dir(paths, url_key, commit, txn)?;
    let cleanup = TempDirGuard(tmp_root.clone());

    checkout_commit_to_dir(bare_repo, commit, &cleanup.0)?;

    let mut skill_dirs = Vec::new();
    find_skill_dirs(&cleanup.0, &cleanup.0, &mut skill_dirs)?;
    skill_dirs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut discovered = Vec::new();
    let mut validation_errors = Vec::new();

    for (rel_subpath, full_dir) in skill_dirs {
        match validate_skill_dir(&full_dir) {
            Ok(meta) => {
                let stored = store_skill_dir_txn(paths, &meta.name, &full_dir, txn)?;
                discovered.push(DiscoveredSkill {
                    name: meta.name,
                    description: meta.description,
                    subpath: if rel_subpath.is_empty() {
                        None
                    } else {
                        Some(rel_subpath)
                    },
                    store_path: stored.store_path,
                    content_hash: stored.content_hash,
                });
            }
            Err(err) => {
                validation_errors.push(format!("{}: {err:#}", full_dir.display()));
            }
        }
    }

    if discovered.is_empty() {
        if !validation_errors.is_empty() {
            bail!(
                "no valid SKILL.md found in '{url}' at {}: {}",
                short_sha(commit),
                validation_errors.join("; ")
            );
        }
        bail!(
            "no valid SKILL.md found in repository '{url}' at commit {}",
            short_sha(commit)
        );
    }

    discovered.sort_by(|a, b| a.name.cmp(&b.name));

    let snapshot = CommitSnapshot {
        url: url.to_string(),
        commit: commit.to_string(),
        skills: discovered,
    };
    save_commit_snapshot(paths, url_key, &snapshot, txn)?;
    Ok(snapshot)
}

pub(crate) fn make_temp_checkout_dir(
    paths: &XdgPaths,
    url_key: &str,
    commit: &str,
    txn: Option<&StoreTxn>,
) -> Result<PathBuf> {
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let dir = git_store_dir(paths)
        .join("tmp")
        .join(format!("{url_key}-{}-{pid}-{nanos}", short_sha(commit)));
    if let Some(txn) = txn {
        txn.guard_path(&dir)?;
    }
    fs::create_dir_all(&dir)
        .with_context(|| format!("failed to create temp checkout dir {}", dir.display()))?;
    Ok(dir)
}

/// Materialize an exact commit into a temporary checkout directory and run `f` against it.
/// The temporary directory is always cleaned up when this function returns.
pub(crate) fn with_commit_checkout<T, F>(
    paths: &XdgPaths,
    bare_repo: &Path,
    url: &str,
    commit: &str,
    txn: Option<&StoreTxn>,
    f: F,
) -> Result<T>
where
    F: FnOnce(&Path) -> Result<T>,
{
    let url_key = url_cache_key(url);
    let tmp_root = make_temp_checkout_dir(paths, &url_key, commit, txn)?;
    let guard = TempDirGuard(tmp_root);
    checkout_commit_to_dir(bare_repo, commit, &guard.0)?;
    f(&guard.0)
}

fn checkout_commit_to_dir(bare_repo: &Path, commit: &str, dest: &Path) -> Result<()> {
    // Use a throwaway index inside the temporary checkout so repeated materializations
    // never mutate the shared bare repository cache.
    let index_file = dest.join(".rlt-checkout-index");
    let output = Command::new("git")
        .env("GIT_INDEX_FILE", &index_file)
        .args([
            "-C",
            &bare_repo.to_string_lossy(),
            &format!("--work-tree={}", dest.to_string_lossy()),
            "checkout",
            "--force",
            "--quiet",
            commit,
            "--",
            ".",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .context("failed to execute git checkout");
    let _ = fs::remove_file(&index_file);
    let output = output?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "failed to materialize commit {}: {}",
            short_sha(commit),
            stderr.trim()
        );
    }
    Ok(())
}

fn find_skill_dirs(root: &Path, current: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
    if current.join("SKILL.md").is_file() {
        let rel = current
            .strip_prefix(root)
            .unwrap_or(current)
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        out.push((rel, current.to_path_buf()));
    }

    let mut entries: Vec<_> = fs::read_dir(current)
        .with_context(|| format!("failed to read directory {}", current.display()))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            find_skill_dirs(root, &path, out)?;
        }
    }
    Ok(())
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_shorthand_with_skills_and_ref() {
        let spec = parse_git_spec("acme/skills@rust,testing#v1.2.0", "https://github.com").unwrap();
        assert_eq!(spec.url, "https://github.com/acme/skills.git");
        assert_eq!(spec.skills, vec!["rust", "testing"]);
        assert_eq!(spec.git_ref.as_deref(), Some("v1.2.0"));
    }

    #[test]
    fn parses_scp_git_url_without_confusing_at_sign() {
        let spec = parse_git_spec(
            "git@github.com:acme/skills.git@rust#main",
            "https://github.com",
        )
        .unwrap();
        assert_eq!(spec.url, "git@github.com:acme/skills.git");
        assert_eq!(spec.skills, vec!["rust"]);
        assert_eq!(spec.git_ref.as_deref(), Some("main"));
    }

    #[test]
    fn parses_file_url_with_skill_and_ref() {
        let spec = parse_git_spec(
            "file:///tmp/my-repo.git@alpha,beta#abc1234",
            "https://github.com",
        )
        .unwrap();
        assert_eq!(spec.url, "file:///tmp/my-repo.git");
        assert_eq!(spec.skills, vec!["alpha", "beta"]);
        assert_eq!(spec.git_ref.as_deref(), Some("abc1234"));
    }

    #[test]
    fn classifies_local_paths_and_git_specs() {
        assert!(matches!(
            classify_install_target("./my-skill", "https://github.com").unwrap(),
            InstallTarget::LocalPath(_)
        ));
        assert!(matches!(
            classify_install_target("/abs/path/skill", "https://github.com").unwrap(),
            InstallTarget::LocalPath(_)
        ));
        assert!(matches!(
            classify_install_target("acme/skills", "https://github.com").unwrap(),
            InstallTarget::Git(_)
        ));
        assert!(matches!(
            classify_install_target("https://example.com/a/b.git", "https://github.com").unwrap(),
            InstallTarget::Git(_)
        ));
    }

    #[test]
    fn detects_sha_pins() {
        assert!(is_sha_pin(Some("abc1234")));
        assert!(is_sha_pin(Some("0123456789abcdef0123456789abcdef01234567")));
        assert!(!is_sha_pin(Some("main")));
        assert!(!is_sha_pin(Some("v1.0.0")));
        assert!(!is_sha_pin(Some("abc12")));
        assert!(!is_sha_pin(None));
    }
}
