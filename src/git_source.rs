use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::XdgPaths;
use crate::domain::{write_atomic, RealityManifest, SkillEntry, SkillSource};
use crate::provider::{
    display_provider_metadata, ensure_provider_update_consent, parse_provider_scheme,
    provider_provenance_json, resolve_provider_package, validate_provider_id,
    validate_provider_locator, ProviderInstallSpec, ProviderPackage,
};
use crate::store::{store_skill_dir_txn, validate_skill_dir};
use crate::store_txn::StoreTxn;
use crate::ui::{Prompter, Ui};

/// Parsed installation target: local filesystem path, Git repository spec, or Skill Provider source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallTarget {
    LocalPath(PathBuf),
    Git(GitSkillSpec),
    Provider(ProviderInstallSpec),
}

/// Parsed Git/GitHub skill installation specification:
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

/// Cached snapshot of all discovered skills at an exact Git commit SHA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitSnapshot {
    pub url: String,
    pub commit: String,
    pub skills: Vec<DiscoveredSkill>,
}

/// Outcome of resolving a Git repository into a cached commit snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitResolveOutcome {
    pub snapshot: CommitSnapshot,
    pub reused_cache: bool,
}

/// Outcome status for a single skill during `rlt update`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateStatus {
    Updated,
    UpToDate,
    Pinned,
}

/// Detailed outcome for a single skill inspected by `rlt update`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UpdateItem {
    pub name: String,
    pub status: UpdateStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_content_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_content_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provenance: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Aggregate result of `rlt update`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct UpdateReport {
    pub reality: String,
    pub items: Vec<UpdateItem>,
    pub updated_count: usize,
    pub refreshed_workspaces: usize,
    pub refreshed_global: bool,
}

/// Classify a raw `rlt install <target>` argument as either a local path or a Git spec.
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

/// Stateful Git source resolver that shares remote fetches and cache lookups across
/// multiple skill requests from the same repository within a single import.
#[derive(Debug, Default)]
pub struct GitResolver {
    fetched_urls: BTreeMap<String, PathBuf>,
    unreachable_urls: BTreeMap<String, String>,
}

impl GitResolver {
    pub fn new() -> Self {
        Self::default()
    }

    /// Resolve a Git repository at an optional pinned `commit`, optional `git_ref`, or the
    /// repository default branch when neither is supplied.
    ///
    /// Precedence: `commit` > `git_ref` > default branch. Cached snapshots and cached refs are
    /// reused offline whenever possible, and each repository URL is fetched at most once.
    pub fn resolve<U: Ui>(
        &mut self,
        paths: &XdgPaths,
        url: &str,
        commit: Option<&str>,
        git_ref: Option<&str>,
        ui: &U,
    ) -> Result<GitResolveOutcome> {
        self.resolve_inner(paths, url, commit, git_ref, None, ui)
    }

    /// Resolve like [`GitResolver::resolve`] while staging store writes inside `txn`.
    pub(crate) fn resolve_staged<U: Ui>(
        &mut self,
        paths: &XdgPaths,
        url: &str,
        commit: Option<&str>,
        git_ref: Option<&str>,
        txn: &StoreTxn,
        ui: &U,
    ) -> Result<GitResolveOutcome> {
        self.resolve_inner(paths, url, commit, git_ref, Some(txn), ui)
    }

    fn resolve_inner<U: Ui>(
        &mut self,
        paths: &XdgPaths,
        url: &str,
        commit: Option<&str>,
        git_ref: Option<&str>,
        txn: Option<&StoreTxn>,
        ui: &U,
    ) -> Result<GitResolveOutcome> {
        paths.ensure_dirs()?;
        let url_key = url_cache_key(url);
        let requested_ref = commit.or(git_ref);

        // 1. Fast offline path: if the requested ref is a commit SHA already cached in our store,
        //    return immediately without touching the network or upstream repo.
        if let Some(requested_ref) = requested_ref {
            if is_sha_pin(Some(requested_ref)) {
                if let Some(snapshot) =
                    find_cached_snapshot_by_prefix(paths, &url_key, requested_ref)?
                {
                    return Ok(GitResolveOutcome {
                        snapshot,
                        reused_cache: true,
                    });
                }
            }
        }

        // 2. Fetch upstream into the bare repo cache at most once per URL in this resolver.
        let bare_repo = bare_repo_path(paths, &url_key);
        if !self.fetched_urls.contains_key(url) {
            if let Some(previous_error) = self.unreachable_urls.get(url) {
                if let Some(snapshot) = try_cached_offline(paths, &url_key, requested_ref)? {
                    return Ok(GitResolveOutcome {
                        snapshot,
                        reused_cache: true,
                    });
                }
                bail!("{previous_error}");
            }

            let fetch_result = ui.with_spinner(&format!("Fetching {url}"), || {
                fetch_bare_repo(url, &bare_repo, txn)
            });
            match fetch_result {
                Ok(()) => {
                    self.fetched_urls.insert(url.to_string(), bare_repo.clone());
                }
                Err(fetch_err) => {
                    self.unreachable_urls
                        .insert(url.to_string(), format!("{fetch_err:#}"));
                    // Offline fallback: reuse a cached snapshot/ref mapping if available.
                    if let Some(snapshot) = try_cached_offline(paths, &url_key, requested_ref)? {
                        return Ok(GitResolveOutcome {
                            snapshot,
                            reused_cache: true,
                        });
                    }
                    return Err(fetch_err);
                }
            }
        }

        // 3. Resolve ref (branch, tag, SHA, or default HEAD) to an exact 40-char commit SHA.
        let resolved_commit = resolve_commit_in_bare_repo(&bare_repo, requested_ref)?;

        // 4. Record ref -> commit mapping for future offline reuse.
        record_cached_ref(paths, &url_key, requested_ref, &resolved_commit, txn)?;

        // 5. If this exact commit snapshot is already materialized in the Skill Store, reuse it.
        if let Some(snapshot) = load_commit_snapshot(paths, &url_key, &resolved_commit)? {
            return Ok(GitResolveOutcome {
                snapshot,
                reused_cache: true,
            });
        }

        // 6. Materialize commit tree into a temporary directory, discover skills, and cache them.
        let snapshot = ui.with_spinner(
            &format!("Indexing skills at {}", short_sha(&resolved_commit)),
            || index_commit_snapshot(paths, &bare_repo, url, &url_key, &resolved_commit, txn),
        )?;

        Ok(GitResolveOutcome {
            snapshot,
            reused_cache: false,
        })
    }
}

fn try_cached_offline(
    paths: &XdgPaths,
    url_key: &str,
    requested_ref: Option<&str>,
) -> Result<Option<CommitSnapshot>> {
    if let Some(requested_ref) = requested_ref {
        if is_sha_pin(Some(requested_ref)) {
            if let Some(snapshot) = find_cached_snapshot_by_prefix(paths, url_key, requested_ref)? {
                return Ok(Some(snapshot));
            }
        }
    }
    if let Some(cached_commit) = lookup_cached_ref(paths, url_key, requested_ref)? {
        if let Some(snapshot) = load_commit_snapshot(paths, url_key, &cached_commit)? {
            return Ok(Some(snapshot));
        }
    }
    Ok(None)
}

/// Resolve a Git spec into a `CommitSnapshot` cached in the central Skill Store.
///
/// Reuses cached commit snapshots offline without contacting upstream whenever possible.
pub fn resolve_git_skills<U: Ui>(
    paths: &XdgPaths,
    spec: &GitSkillSpec,
    ui: &U,
) -> Result<GitResolveOutcome> {
    let mut resolver = GitResolver::new();
    resolver.resolve(paths, &spec.url, None, spec.git_ref.as_deref(), ui)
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

/// Write selected Git-backed skills into `reality_name`'s manifest, locking commit SHA & content hash.
pub fn install_git_skills(
    paths: &XdgPaths,
    reality_name: &str,
    snapshot: &CommitSnapshot,
    selected: &[DiscoveredSkill],
    git_ref: Option<&str>,
) -> Result<Vec<SkillEntry>> {
    let mut manifest = RealityManifest::load(paths, reality_name)?;
    let mut entries = Vec::with_capacity(selected.len());

    for skill in selected {
        let entry = SkillEntry {
            name: skill.name.clone(),
            description: Some(skill.description.clone()),
            source: SkillSource::Git {
                url: snapshot.url.clone(),
                subpath: skill.subpath.clone(),
                git_ref: git_ref.map(ToString::to_string),
                commit: snapshot.commit.clone(),
                content_hash: Some(skill.content_hash.clone()),
            },
            resolved_path: Some(skill.store_path.clone()),
        };

        if let Some(existing) = manifest.skills.iter_mut().find(|s| s.name == entry.name) {
            *existing = entry.clone();
        } else {
            manifest.skills.push(entry.clone());
        }
        entries.push(entry);
    }

    manifest.skills.sort_by(|a, b| a.name.cmp(&b.name));
    manifest.save(paths)?;
    Ok(entries)
}

/// Check upstream sources for Git-backed and Skill Provider skills in `reality_name` and
/// update changed content.
///
/// Explicitly SHA-pinned Git skills are left unchanged unless re-pinned via `rlt install`.
/// Provider packages are re-resolved through their Skill Provider adapter with full package
/// validation, provenance snapshots, and explicit consent for risky packages. All resolution
/// and validation happen before mutation; failures roll back new store, manifest, and Git
/// cache artifacts through a shared [`StoreTxn`].
pub fn update_reality_git_skills<U: Ui>(
    paths: &XdgPaths,
    reality_name: &str,
    skill_filter: Option<&str>,
    ui: &U,
) -> Result<UpdateReport> {
    update_reality_skills(paths, reality_name, skill_filter, false, ui)
}

/// Transactional update entry point supporting both Git-backed and Skill Provider skills.
pub fn update_reality_skills<U: Ui>(
    paths: &XdgPaths,
    reality_name: &str,
    skill_filter: Option<&str>,
    allow_untrusted: bool,
    ui: &U,
) -> Result<UpdateReport> {
    let mut manifest = RealityManifest::load(paths, reality_name)?;

    // Reject corrupt runtime manifests with duplicate skill names before any network or store
    // work so update cannot ambiguously update one of two entries.
    let mut seen_names = BTreeMap::new();
    for skill in &manifest.skills {
        if seen_names.insert(skill.name.clone(), ()).is_some() {
            bail!(
                "duplicate skill name '{}' in Reality '{}'",
                skill.name,
                reality_name
            );
        }
    }

    if let Some(target_name) = skill_filter {
        let Some(entry) = manifest.skills.iter().find(|s| s.name == target_name) else {
            bail!("skill '{target_name}' is not installed in Reality '{reality_name}'");
        };
        if !matches!(
            entry.source,
            SkillSource::Git { .. } | SkillSource::Provider { .. }
        ) {
            bail!(
                "skill '{target_name}' in Reality '{reality_name}' is not a Git-backed or Skill Provider skill and cannot be updated with `rlt update`"
            );
        }
    }

    // Resolve and validate every targeted provider package before any mutation (including
    // Git cache/store changes), so network/validation/integrity/consent failures are atomic.
    let mut resolved_providers: BTreeMap<String, ProviderPackage> = BTreeMap::new();
    for skill in &manifest.skills {
        if let Some(filter) = skill_filter {
            if skill.name != filter {
                continue;
            }
        }
        let SkillSource::Provider {
            provider, locator, ..
        } = &skill.source
        else {
            continue;
        };
        validate_provider_id(provider).with_context(|| {
            format!(
                "invalid Skill Provider '{}' for skill '{}' in Reality '{}'",
                provider, skill.name, reality_name
            )
        })?;
        let validated_locator = validate_provider_locator(locator).with_context(|| {
            format!(
                "invalid Skill Provider locator '{}' for skill '{}' in Reality '{}'",
                locator, skill.name, reality_name
            )
        })?;
        ui.step(&format!(
            "Resolving Skill Provider package '{}:{}'",
            provider, locator
        ));
        let package = ui.with_spinner(
            &format!("Fetching Skill Provider package '{}:{}'", provider, locator),
            || resolve_provider_package(provider, &validated_locator, None),
        )?;
        display_provider_metadata(ui, &package.provenance);
        if package.name != skill.name {
            bail!(
                "skill '{}' in Reality '{}' does not match SKILL.md name '{}' from Skill Provider '{}:{}'; refusing to rename",
                skill.name,
                reality_name,
                package.name,
                provider,
                locator
            );
        }
        ensure_provider_update_consent(&package.provenance, allow_untrusted)?;
        resolved_providers.insert(skill.name.clone(), package);
    }

    let txn = StoreTxn::new();
    let mut report = UpdateReport {
        reality: reality_name.to_string(),
        items: Vec::new(),
        updated_count: 0,
        refreshed_workspaces: 0,
        refreshed_global: false,
    };

    // Track already-fetched URLs in this update invocation so monorepo skills share one fetch.
    let mut fetched_urls: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut manifest_dirty = false;

    for skill in &mut manifest.skills {
        if let Some(filter) = skill_filter {
            if skill.name != filter {
                continue;
            }
        }

        match skill.source.clone() {
            SkillSource::Git {
                url,
                subpath,
                git_ref,
                commit,
                content_hash,
            } => {
                if is_sha_pin(git_ref.as_deref()) {
                    report.items.push(UpdateItem {
                        name: skill.name.clone(),
                        status: UpdateStatus::Pinned,
                        old_commit: Some(commit.clone()),
                        new_commit: Some(commit.clone()),
                        git_ref: git_ref.clone(),
                        content_hash: content_hash.clone(),
                        old_content_hash: None,
                        new_content_hash: None,
                        provider: None,
                        locator: None,
                        provenance: None,
                        reason: Some("explicitly pinned to commit SHA".to_string()),
                    });
                    continue;
                }

                let url_key = url_cache_key(&url);
                let bare_repo = if let Some(existing) = fetched_urls.get(&url) {
                    existing.clone()
                } else {
                    let repo_dir = bare_repo_path(paths, &url_key);
                    ui.with_spinner(&format!("Checking updates for {url}"), || {
                        fetch_bare_repo(&url, &repo_dir, Some(&txn))
                    })?;
                    fetched_urls.insert(url.clone(), repo_dir.clone());
                    repo_dir
                };

                let latest_commit = resolve_commit_in_bare_repo(&bare_repo, git_ref.as_deref())?;
                record_cached_ref(
                    paths,
                    &url_key,
                    git_ref.as_deref(),
                    &latest_commit,
                    Some(&txn),
                )?;

                if latest_commit == commit {
                    report.items.push(UpdateItem {
                        name: skill.name.clone(),
                        status: UpdateStatus::UpToDate,
                        old_commit: Some(commit.clone()),
                        new_commit: Some(latest_commit),
                        git_ref: git_ref.clone(),
                        content_hash: content_hash.clone(),
                        old_content_hash: None,
                        new_content_hash: None,
                        provider: None,
                        locator: None,
                        provenance: None,
                        reason: None,
                    });
                    continue;
                }

                let snapshot = match load_commit_snapshot(paths, &url_key, &latest_commit)? {
                    Some(s) => s,
                    None => ui.with_spinner(
                        &format!("Indexing {} at {}", skill.name, short_sha(&latest_commit)),
                        || {
                            index_commit_snapshot(
                                paths,
                                &bare_repo,
                                &url,
                                &url_key,
                                &latest_commit,
                                Some(&txn),
                            )
                        },
                    )?,
                };

                let discovered = snapshot
                    .skills
                    .iter()
                    .find(|s| s.name == skill.name)
                    .or_else(|| {
                        subpath.as_deref().and_then(|sp| {
                            snapshot
                                .skills
                                .iter()
                                .find(|s| s.subpath.as_deref() == Some(sp))
                        })
                    })
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "skill '{}' no longer exists in '{}' at commit {}",
                            skill.name,
                            url,
                            short_sha(&latest_commit)
                        )
                    })?;

                let old_commit = commit.clone();
                let url_owned = url.clone();
                let git_ref_owned = git_ref.clone();
                skill.description = Some(discovered.description.clone());
                skill.source = SkillSource::Git {
                    url: url_owned,
                    subpath: discovered.subpath.clone(),
                    git_ref: git_ref_owned.clone(),
                    commit: latest_commit.clone(),
                    content_hash: Some(discovered.content_hash.clone()),
                };
                skill.resolved_path = Some(discovered.store_path.clone());
                manifest_dirty = true;
                report.updated_count += 1;

                report.items.push(UpdateItem {
                    name: skill.name.clone(),
                    status: UpdateStatus::Updated,
                    old_commit: Some(old_commit),
                    new_commit: Some(latest_commit),
                    git_ref: git_ref_owned,
                    content_hash: Some(discovered.content_hash.clone()),
                    old_content_hash: None,
                    new_content_hash: None,
                    provider: None,
                    locator: None,
                    provenance: None,
                    reason: None,
                });
            }
            SkillSource::Provider { content_hash, .. } => {
                let package = resolved_providers.remove(&skill.name).ok_or_else(|| {
                    anyhow::anyhow!(
                        "internal error: Skill Provider package for '{}' was not resolved",
                        skill.name
                    )
                })?;
                let old_hash = content_hash.clone();
                let old_resolved_path = skill.resolved_path.clone().unwrap_or_else(|| {
                    crate::projection::provider_store_path(paths, &skill.name, &old_hash)
                });
                let preserve_description_override =
                    provider_description_is_override(skill, &old_resolved_path);
                let candidate_source = SkillSource::from_provider_provenance(
                    &package.content_hash,
                    &package.provenance,
                );

                if package.content_hash == old_hash {
                    // Unchanged content is a no-op for store/projections. Refresh only the
                    // provenance metadata snapshot if it changed, deterministically.
                    if skill.source != candidate_source {
                        skill.source = candidate_source;
                        manifest_dirty = true;
                    }
                    report.items.push(UpdateItem {
                        name: skill.name.clone(),
                        status: UpdateStatus::UpToDate,
                        old_commit: None,
                        new_commit: None,
                        git_ref: None,
                        content_hash: Some(package.content_hash.clone()),
                        old_content_hash: Some(old_hash),
                        new_content_hash: Some(package.content_hash.clone()),
                        provider: Some(package.provenance.provider.clone()),
                        locator: Some(package.provenance.locator.clone()),
                        provenance: Some(provider_provenance_json(&package.provenance)),
                        reason: None,
                    });
                    continue;
                }

                let stored =
                    store_skill_dir_txn(paths, &package.name, package.staging.path(), Some(&txn))
                        .with_context(|| {
                        format!(
                            "failed to store Skill Provider package '{}:{}'",
                            package.provenance.provider, package.provenance.locator
                        )
                    })?;
                if stored.content_hash != package.content_hash {
                    bail!(
                        "internal content hash mismatch while storing Skill Provider package '{}:{}'",
                        package.provenance.provider,
                        package.provenance.locator
                    );
                }

                if !preserve_description_override {
                    skill.description = Some(package.description.clone());
                }
                skill.source = SkillSource::from_provider_provenance(
                    &stored.content_hash,
                    &package.provenance,
                );
                skill.resolved_path = Some(stored.store_path.clone());
                manifest_dirty = true;
                report.updated_count += 1;

                report.items.push(UpdateItem {
                    name: skill.name.clone(),
                    status: UpdateStatus::Updated,
                    old_commit: None,
                    new_commit: None,
                    git_ref: None,
                    content_hash: Some(stored.content_hash.clone()),
                    old_content_hash: Some(old_hash),
                    new_content_hash: Some(stored.content_hash.clone()),
                    provider: Some(package.provenance.provider.clone()),
                    locator: Some(package.provenance.locator.clone()),
                    provenance: Some(provider_provenance_json(&package.provenance)),
                    reason: None,
                });
            }
            SkillSource::LocalStore { .. } | SkillSource::Editable { .. } => {}
        }
    }

    if manifest_dirty {
        let manifest_toml = manifest.to_toml_string()?;
        txn.write_atomic(
            &paths.reality_manifest_file(reality_name),
            manifest_toml.as_bytes(),
        )?;
    }
    txn.commit();

    Ok(report)
}

/// Detect whether an existing provider skill description overrides the package's SKILL.md
/// description. If the previous package cannot be inspected, preserve the current value.
fn provider_description_is_override(skill: &SkillEntry, old_resolved_path: &Path) -> bool {
    let Some(current) = skill.description.as_deref() else {
        return false;
    };
    match validate_skill_dir(old_resolved_path) {
        Ok(metadata) => current != metadata.description,
        Err(_) => true,
    }
}

/// Shorten a Git commit SHA to 12 characters for human-readable output.
pub fn short_sha(sha: &str) -> &str {
    if sha.len() > 12 {
        &sha[..12]
    } else {
        sha
    }
}

fn url_cache_key(url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    let digest = hasher.finalize();
    bytes_to_hex(&digest)[..24].to_string()
}

fn git_store_dir(paths: &XdgPaths) -> PathBuf {
    paths.store_dir().join("git")
}

fn bare_repo_path(paths: &XdgPaths, url_key: &str) -> PathBuf {
    git_store_dir(paths)
        .join("repos")
        .join(format!("{url_key}.git"))
}

fn commit_snapshot_path(paths: &XdgPaths, url_key: &str, commit: &str) -> PathBuf {
    git_store_dir(paths)
        .join("commits")
        .join(url_key)
        .join(format!("{commit}.json"))
}

fn ref_cache_path(paths: &XdgPaths, url_key: &str) -> PathBuf {
    git_store_dir(paths)
        .join("refs")
        .join(format!("{url_key}.json"))
}

fn load_commit_snapshot(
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

    // Verify all referenced store paths still exist on disk before trusting the cache.
    if snapshot.skills.iter().all(|s| s.store_path.is_dir()) {
        Ok(Some(snapshot))
    } else {
        Ok(None)
    }
}

fn find_cached_snapshot_by_prefix(
    paths: &XdgPaths,
    url_key: &str,
    sha_prefix: &str,
) -> Result<Option<CommitSnapshot>> {
    let dir = git_store_dir(paths).join("commits").join(url_key);
    if !dir.is_dir() {
        return Ok(None);
    }
    let needle = sha_prefix.to_ascii_lowercase();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let fname = entry.file_name();
        let Some(name_str) = fname.to_str() else {
            continue;
        };
        if let Some(commit) = name_str.strip_suffix(".json") {
            if commit.to_ascii_lowercase().starts_with(&needle) {
                return load_commit_snapshot(paths, url_key, commit);
            }
        }
    }
    Ok(None)
}

fn save_commit_snapshot(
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

fn load_ref_cache(paths: &XdgPaths, url_key: &str) -> Result<BTreeMap<String, String>> {
    let path = ref_cache_path(paths, url_key);
    if !path.is_file() {
        return Ok(BTreeMap::new());
    }
    let raw = fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&raw).unwrap_or_default())
}

fn record_cached_ref(
    paths: &XdgPaths,
    url_key: &str,
    git_ref: Option<&str>,
    commit: &str,
    txn: Option<&StoreTxn>,
) -> Result<()> {
    let mut map = load_ref_cache(paths, url_key)?;
    let key = git_ref.unwrap_or("HEAD").to_string();
    map.insert(key, commit.to_string());
    let path = ref_cache_path(paths, url_key);
    let json = serde_json::to_string_pretty(&map)?;
    match txn {
        Some(txn) => txn.write_atomic(&path, json.as_bytes()),
        None => write_atomic(&path, json.as_bytes()),
    }
}

fn lookup_cached_ref(
    paths: &XdgPaths,
    url_key: &str,
    git_ref: Option<&str>,
) -> Result<Option<String>> {
    let map = load_ref_cache(paths, url_key)?;
    let key = git_ref.unwrap_or("HEAD");
    Ok(map.get(key).cloned())
}

fn fetch_bare_repo(url: &str, bare_repo: &Path, txn: Option<&StoreTxn>) -> Result<()> {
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
            .context("failed to execute git fetch")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!("failed to fetch git repository '{url}': {}", stderr.trim());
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
        .context("failed to execute git clone")?;

    if !output.status.success() {
        let _ = fs::remove_dir_all(bare_repo);
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("failed to clone git repository '{url}': {}", stderr.trim());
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

fn resolve_commit_in_bare_repo(bare_repo: &Path, git_ref: Option<&str>) -> Result<String> {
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
            .context("failed to execute git rev-parse")?;
        if output.status.success() {
            let sha = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !sha.is_empty() {
                return Ok(sha);
            }
        }
    }

    match git_ref {
        Some(r) => bail!("ref '{r}' not found in git repository"),
        None => bail!("could not resolve default HEAD commit in git repository"),
    }
}

fn index_commit_snapshot(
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

fn make_temp_checkout_dir(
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

fn checkout_commit_to_dir(bare_repo: &Path, commit: &str, dest: &Path) -> Result<()> {
    let output = Command::new("git")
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
        .context("failed to execute git checkout")?;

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
