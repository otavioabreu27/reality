//! Shared external Source registry, immutable snapshots, and latest-content refresh engine.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::XdgPaths;
use crate::domain::{
    utc_now_rfc3339, AgentTarget, BindingsState, ContentEntry, ContentHash, ContentKind,
    ContentSource, GitSourceFields, PluginSourceFields, ProviderProvenance, ProviderSourceFields,
    RealityManifest, RuleEntry, RuleSource, SkillEntry, SkillSource, SourceDeclaration,
    SourceDescriptor, SubagentEntry, SubagentSource,
};
use crate::git_source::{
    ensure_commit_snapshot, git_fetch_repo, resolve_commit_in_bare_repo, short_sha, CommitSnapshot,
};
use crate::projection::{
    compute_desired_entries, compute_desired_rendered_files, find_git_info_exclude,
    reconcile_all_bound_workspaces,
};
use crate::provider::{
    display_provider_metadata, provider_provenance_json, resolve_provider_package,
    store_provider_package, validate_provider_id, validate_provider_locator,
};
use crate::rules::sha256_hex;
use crate::store::{compute_dir_hash, validate_skill_name};
use crate::store_txn::StoreTxn;
use crate::targets::ProjectionScope;
use crate::ui::Ui;

pub(crate) const SOURCE_SNAPSHOT_FORMAT_VERSION: u32 = 1;

/// Marker error for network/upstream unavailability. Only these errors trigger the
/// cached-latest offline fallback; validation/integrity failures always abort.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct UpstreamUnavailableError(pub String);

pub(crate) fn is_upstream_unavailable(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|cause| cause.downcast_ref::<UpstreamUnavailableError>().is_some())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotSkill {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    pub content_hash: String,
    pub store_path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<ProviderProvenance>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRule {
    pub slug: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    pub content_hash: String,
    pub store_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotSubagent {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    pub content_hash: String,
    pub store_path: PathBuf,
}

/// Immutable snapshot of every component resolved for one external Source revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSnapshot {
    pub format_version: u32,
    pub descriptor: SourceDescriptor,
    pub revision: String,
    pub snapshot_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<SnapshotSkill>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<SnapshotRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<SnapshotSubagent>,
}

impl SourceSnapshot {
    pub fn new(descriptor: SourceDescriptor, revision: String) -> Self {
        Self {
            format_version: SOURCE_SNAPSHOT_FORMAT_VERSION,
            descriptor,
            revision,
            snapshot_hash: String::new(),
            plugin_name: None,
            plugin_description: None,
            skills: Vec::new(),
            rules: Vec::new(),
            subagents: Vec::new(),
        }
    }

    pub fn finalize(mut self) -> Result<Self> {
        self.snapshot_hash = compute_snapshot_hash(&self)?;
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum RefreshStatus {
    #[default]
    Ok,
    OfflineFallback,
}

impl RefreshStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            RefreshStatus::Ok => "ok",
            RefreshStatus::OfflineFallback => "offline-fallback",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceLatest {
    pub revision: String,
    pub snapshot_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<String>,
    #[serde(default)]
    pub status: RefreshStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceRegistryEntry {
    pub descriptor: SourceDescriptor,
    pub latest: SourceLatest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceRegistry {
    #[serde(default = "default_registry_version")]
    pub version: u32,
    #[serde(default)]
    pub sources: Vec<SourceRegistryEntry>,
}

impl Default for SourceRegistry {
    fn default() -> Self {
        Self {
            version: 1,
            sources: Vec::new(),
        }
    }
}

fn default_registry_version() -> u32 {
    1
}

impl SourceRegistry {
    pub fn find(&self, descriptor: &SourceDescriptor) -> Option<&SourceRegistryEntry> {
        let identity = descriptor.identity();
        self.sources
            .iter()
            .find(|entry| entry.descriptor.identity() == identity)
    }

    pub fn find_mut(&mut self, descriptor: &SourceDescriptor) -> Option<&mut SourceRegistryEntry> {
        let identity = descriptor.identity();
        self.sources
            .iter_mut()
            .find(|entry| entry.descriptor.identity() == identity)
    }

    pub fn upsert(&mut self, descriptor: SourceDescriptor, latest: SourceLatest) {
        if let Some(entry) = self.find_mut(&descriptor) {
            entry.descriptor = descriptor;
            entry.latest = latest;
        } else {
            self.sources
                .push(SourceRegistryEntry { descriptor, latest });
            self.sources.sort_by_key(|a| a.descriptor.identity());
        }
    }
}

/// Result of resolving one Source for a refresh/import operation.
#[derive(Debug, Clone)]
pub struct ResolvedSource {
    pub descriptor: SourceDescriptor,
    pub snapshot: SourceSnapshot,
    pub status: RefreshStatus,
    pub warning: Option<String>,
    pub reused_snapshot: bool,
    pub latest_changed: bool,
    pub previous_snapshot: Option<SourceSnapshot>,
}

/// Per-invocation resolver cache so repeated source references share fetches/indexing.
#[derive(Debug, Default)]
pub struct ResolverContext {
    git_fetched: BTreeMap<String, Result<PathBuf, String>>,
    git_ref_commits: BTreeMap<(String, Option<String>), String>,
    git_commits: BTreeMap<(String, String), CommitSnapshot>,
}

impl ResolverContext {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Serializable refresh status for a Source exposed via CLI JSON.
#[derive(Debug, Clone, Serialize)]
pub struct SourceRefreshItem {
    pub source_id: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    pub revision: String,
    pub snapshot_hash: String,
    pub status: RefreshStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    pub reused_snapshot: bool,
    pub latest_changed: bool,
}

impl SourceRefreshItem {
    pub fn from_resolved(resolved: &ResolvedSource) -> Self {
        let (kind, url, path, git_ref, subpath, provider, locator) = match &resolved.descriptor {
            SourceDescriptor::Git(fields) => (
                "git".to_string(),
                Some(fields.url.clone()),
                None,
                fields.git_ref.clone(),
                fields.subpath.clone(),
                None,
                None,
            ),
            SourceDescriptor::Provider(fields) => (
                "provider".to_string(),
                None,
                None,
                None,
                None,
                Some(fields.provider.clone()),
                Some(fields.locator.clone()),
            ),
            SourceDescriptor::Plugin(fields) => (
                "plugin".to_string(),
                fields.url.clone(),
                fields.path.clone(),
                fields.git_ref.clone(),
                fields.subpath.clone(),
                None,
                None,
            ),
        };
        Self {
            source_id: resolved.descriptor.identity(),
            kind,
            url,
            path,
            git_ref,
            subpath,
            provider,
            locator,
            revision: resolved.snapshot.revision.clone(),
            snapshot_hash: resolved.snapshot.snapshot_hash.clone(),
            status: resolved.status,
            warning: resolved.warning.clone(),
            reused_snapshot: resolved.reused_snapshot,
            latest_changed: resolved.latest_changed,
        }
    }
}

/// Update/report item for one external content component.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateStatus {
    Updated,
    UpToDate,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateItem {
    pub name: String,
    pub content_type: String,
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
    pub source_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provenance: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Shared refresh report used by `rlt shift` and `rlt update`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SharedRefreshReport {
    pub reality: String,
    pub items: Vec<UpdateItem>,
    pub updated_count: usize,
    pub refreshed_workspaces: usize,
    pub refreshed_global: bool,
    pub reconciled_realities: Vec<String>,
    pub sources: Vec<SourceRefreshItem>,
    pub warnings: Vec<String>,
}

/// Selection of external Sources to refresh.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RefreshTarget<'a> {
    /// Refresh every external Source referenced by the Reality.
    All,
    /// Refresh the Source(s) contributing one named content entry.
    Entry(&'a str),
    /// Refresh only Sources whose descriptor identity is in this set.
    Sources(&'a BTreeSet<String>),
}

/// Normalize a Source descriptor with configured Git base URL expansion and safety checks.
pub fn normalize_descriptor(
    descriptor: &SourceDescriptor,
    base_url: &str,
) -> Result<SourceDescriptor> {
    match descriptor {
        SourceDescriptor::Git(fields) => {
            if fields.url.trim().is_empty() {
                bail!("git source url cannot be empty");
            }
            let normalized_url = crate::git_source::normalize_git_url(&fields.url, base_url)?;
            let git_ref = normalize_source_ref(&fields.git_ref, "git")?;
            let subpath = normalize_optional_subpath(&fields.subpath, "git")?;
            let components = normalize_component_filter(&fields.components, "git")?;
            Ok(SourceDescriptor::Git(GitSourceFields::new(
                normalized_url,
                git_ref,
                subpath,
                components,
            )))
        }
        SourceDescriptor::Provider(fields) => {
            let provider = fields.provider.trim();
            if provider.is_empty() {
                bail!("provider source provider id cannot be empty");
            }
            validate_provider_id(provider)
                .with_context(|| format!("invalid provider source '{}'", provider))?;
            let locator = fields.locator.trim();
            if locator.is_empty() {
                bail!("provider source locator cannot be empty");
            }
            let validated = validate_provider_locator(locator)
                .with_context(|| format!("invalid provider source locator '{}'", locator))?;
            Ok(SourceDescriptor::Provider(ProviderSourceFields::new(
                provider,
                validated.to_string(),
            )))
        }
        SourceDescriptor::Plugin(fields) => {
            let (normalized_url, normalized_path) = match (&fields.url, &fields.path) {
                (Some(url), None) => {
                    if url.trim().is_empty() {
                        bail!("plugin source url cannot be empty");
                    }
                    let normalized = crate::git_source::normalize_git_url(url, base_url)?;
                    (Some(normalized), None)
                }
                (None, Some(path)) => {
                    if path.trim().is_empty() {
                        bail!("plugin source path cannot be empty");
                    }
                    (None, Some(normalize_local_plugin_path(path)?))
                }
                (Some(_), Some(_)) => {
                    bail!("plugin source cannot specify both url and path")
                }
                (None, None) => bail!("plugin source requires a url or path"),
            };
            let git_ref = normalize_source_ref(&fields.git_ref, "plugin")?;
            let subpath = normalize_optional_subpath(&fields.subpath, "plugin")?;
            let components = normalize_component_filter(&fields.components, "plugin")?;
            Ok(SourceDescriptor::Plugin(PluginSourceFields::new(
                normalized_url,
                normalized_path,
                git_ref,
                subpath,
                components,
            )))
        }
    }
}

fn normalize_source_ref(value: &Option<String>, kind: &str) -> Result<Option<String>> {
    match value {
        Some(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                bail!("{kind} source ref cannot be empty");
            }
            Ok(Some(trimmed.to_string()))
        }
        None => Ok(None),
    }
}

fn normalize_optional_subpath(value: &Option<String>, kind: &str) -> Result<Option<String>> {
    match value {
        Some(raw) => {
            if raw.trim().is_empty() {
                bail!("{kind} source subpath cannot be empty");
            }
            normalize_source_subpath(raw)
        }
        None => Ok(None),
    }
}

fn normalize_component_filter(components: &[String], kind: &str) -> Result<Vec<String>> {
    let mut normalized = Vec::new();
    for component in components {
        let trimmed = component.trim();
        if trimmed.is_empty() {
            bail!("{kind} source component filter cannot contain an empty name");
        }
        validate_skill_name(trimmed).with_context(|| {
            format!("invalid {kind} source component filter name '{component}'")
        })?;
        if !normalized.iter().any(|existing| existing == trimmed) {
            normalized.push(trimmed.to_string());
        }
    }
    normalized.sort();
    Ok(normalized)
}

fn normalize_local_plugin_path(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("plugin source path cannot be empty");
    }
    if trimmed.chars().any(|c| c.is_control()) {
        bail!("invalid plugin source path '{raw}': control characters are not allowed");
    }
    if trimmed.contains('\\') {
        bail!("invalid plugin source path '{raw}': use forward slashes");
    }
    let path = Path::new(trimmed);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .context("failed to determine current directory")?
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    let final_path = if normalized.exists() {
        normalized.canonicalize().with_context(|| {
            format!(
                "failed to resolve plugin source path {}",
                normalized.display()
            )
        })?
    } else {
        normalized
    };
    final_path
        .to_str()
        .map(ToString::to_string)
        .with_context(|| {
            format!(
                "plugin source path is not valid UTF-8: {}",
                final_path.display()
            )
        })
}

pub fn normalize_declaration(
    declaration: &SourceDeclaration,
    base_url: &str,
) -> Result<SourceDeclaration> {
    let descriptor = normalize_descriptor(&declaration.descriptor(), base_url)?;
    Ok(declaration.with_descriptor(descriptor))
}

fn normalize_source_subpath(raw: &str) -> Result<Option<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.contains('\\') {
        bail!("invalid source subpath '{raw}': use forward slashes");
    }
    if trimmed.starts_with('/') {
        bail!("invalid source subpath '{raw}': must be relative");
    }
    let mut normalized = String::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            bail!("invalid source subpath '{raw}': path traversal segments are not allowed");
        }
        if segment.eq_ignore_ascii_case(".git") {
            bail!("invalid source subpath '{raw}': reserved '.git' segments are not allowed");
        }
        if !normalized.is_empty() {
            normalized.push('/');
        }
        normalized.push_str(segment);
    }
    if normalized.is_empty() {
        Ok(None)
    } else {
        Ok(Some(normalized))
    }
}

pub fn source_key(descriptor: &SourceDescriptor) -> String {
    let digest = Sha256::digest(descriptor.identity().as_bytes());
    bytes_to_hex(&digest)[..24].to_string()
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn load_registry(paths: &XdgPaths) -> Result<SourceRegistry> {
    let file = paths.source_registry_file();
    if !file.is_file() {
        return Ok(SourceRegistry::default());
    }
    let raw = fs::read_to_string(&file)
        .with_context(|| format!("failed to read Source registry {}", file.display()))?;
    let mut registry: SourceRegistry = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse Source registry {}", file.display()))?;
    if registry.version == 0 {
        registry.version = 1;
    }
    Ok(registry)
}

fn save_registry(
    paths: &XdgPaths,
    registry: &SourceRegistry,
    txn: Option<&StoreTxn>,
) -> Result<()> {
    let mut json = serde_json::to_string_pretty(registry)?;
    json.push('\n');
    let file = paths.source_registry_file();
    match txn {
        Some(txn) => txn.write_atomic(&file, json.as_bytes()),
        None => crate::domain::write_atomic(&file, json.as_bytes()),
    }
}

fn compute_snapshot_hash(snapshot: &SourceSnapshot) -> Result<String> {
    let mut canonical = snapshot.clone();
    canonical.snapshot_hash.clear();
    let bytes = serde_json::to_vec(&canonical)?;
    Ok(ContentHash::prefixed_hex(&sha256_hex(&bytes)))
}

fn snapshot_store_dir(paths: &XdgPaths, descriptor: &SourceDescriptor) -> PathBuf {
    paths
        .store_dir()
        .join("sources")
        .join(source_key(descriptor))
}

fn snapshot_file_path(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
    snapshot_hash: &str,
) -> PathBuf {
    let hex = ContentHash::new(snapshot_hash).path_component();
    snapshot_store_dir(paths, descriptor).join(format!("{hex}.json"))
}

fn verify_snapshot_components(snapshot: &SourceSnapshot) -> Result<()> {
    for skill in &snapshot.skills {
        if !skill.store_path.is_dir() {
            bail!(
                "source snapshot '{}' references missing skill store path {}",
                snapshot.descriptor.identity(),
                skill.store_path.display()
            );
        }
        let actual = ContentHash::prefixed_hex(&compute_dir_hash(&skill.store_path)?);
        if actual != skill.content_hash {
            bail!(
                "source snapshot '{}' skill '{}' failed integrity check: expected {}, got {}",
                snapshot.descriptor.identity(),
                skill.name,
                skill.content_hash,
                actual
            );
        }
    }
    for (label, key, path, expected) in snapshot
        .rules
        .iter()
        .map(|r| {
            (
                "rule",
                r.slug.as_str(),
                r.store_path.as_path(),
                r.content_hash.as_str(),
            )
        })
        .chain(snapshot.subagents.iter().map(|s| {
            (
                "subagent",
                s.name.as_str(),
                s.store_path.as_path(),
                s.content_hash.as_str(),
            )
        }))
    {
        if !path.is_file() {
            bail!(
                "source snapshot '{}' references missing {label} store path {}",
                snapshot.descriptor.identity(),
                path.display()
            );
        }
        let bytes = fs::read(path)
            .with_context(|| format!("failed to read source store file {}", path.display()))?;
        let actual = ContentHash::prefixed_hex(&sha256_hex(&bytes));
        if actual != expected {
            bail!(
                "source snapshot '{}' {label} '{}' failed integrity check: expected {}, got {}",
                snapshot.descriptor.identity(),
                key,
                expected,
                actual
            );
        }
    }
    Ok(())
}

fn load_snapshot_from_file(
    path: &Path,
    expected_descriptor: Option<&SourceDescriptor>,
) -> Result<SourceSnapshot> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read source snapshot {}", path.display()))?;
    let snapshot: SourceSnapshot = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse source snapshot {}", path.display()))?;
    if snapshot.format_version != SOURCE_SNAPSHOT_FORMAT_VERSION {
        bail!(
            "source snapshot {} has unsupported format version {}",
            path.display(),
            snapshot.format_version
        );
    }
    if let Some(descriptor) = expected_descriptor {
        if snapshot.descriptor.identity() != descriptor.identity() {
            bail!(
                "source snapshot {} belongs to '{}', expected '{}'",
                path.display(),
                snapshot.descriptor.identity(),
                descriptor.identity()
            );
        }
    }
    let computed = compute_snapshot_hash(&snapshot)?;
    if computed != snapshot.snapshot_hash {
        bail!(
            "source snapshot {} failed integrity check: recorded {}, computed {}",
            path.display(),
            snapshot.snapshot_hash,
            computed
        );
    }
    verify_snapshot_components(&snapshot)?;
    Ok(snapshot)
}

fn store_source_snapshot(
    paths: &XdgPaths,
    snapshot: SourceSnapshot,
    txn: &StoreTxn,
) -> Result<(SourceSnapshot, bool)> {
    let snapshot = snapshot.finalize()?;
    let path = snapshot_file_path(paths, &snapshot.descriptor, &snapshot.snapshot_hash);
    if path.is_file() {
        let existing = load_snapshot_from_file(&path, Some(&snapshot.descriptor))?;
        if existing.snapshot_hash != snapshot.snapshot_hash {
            bail!("immutable source snapshot collision at {}", path.display());
        }
        return Ok((existing, true));
    }
    let mut json = serde_json::to_string_pretty(&snapshot)?;
    json.push('\n');
    txn.write_atomic(&path, json.as_bytes())?;
    Ok((snapshot, false))
}

fn load_snapshot_by_hash(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
    snapshot_hash: &str,
) -> Result<SourceSnapshot> {
    let path = snapshot_file_path(paths, descriptor, snapshot_hash);
    if !path.is_file() {
        bail!(
            "cached source snapshot {} for '{}' is missing",
            snapshot_hash,
            descriptor.identity()
        );
    }
    load_snapshot_from_file(&path, Some(descriptor))
}

fn find_newest_cached_snapshot(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
) -> Result<Option<SourceSnapshot>> {
    let dir = snapshot_store_dir(paths, descriptor);
    if !dir.is_dir() {
        return Ok(None);
    }
    let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in fs::read_dir(&dir)
        .with_context(|| format!("failed to read source snapshot dir {}", dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(UNIX_EPOCH);
        candidates.push((modified, path));
    }
    candidates.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    for (_, path) in candidates {
        match load_snapshot_from_file(&path, Some(descriptor)) {
            Ok(snapshot) => return Ok(Some(snapshot)),
            Err(_) => continue,
        }
    }
    Ok(None)
}

/// Load the latest cached snapshot for a Source, verifying integrity.
pub fn load_latest_snapshot(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
) -> Result<Option<SourceSnapshot>> {
    let registry = load_registry(paths)?;
    if let Some(entry) = registry.find(descriptor) {
        let snapshot = load_snapshot_by_hash(paths, descriptor, &entry.latest.snapshot_hash)?;
        return Ok(Some(snapshot));
    }
    find_newest_cached_snapshot(paths, descriptor)
}

fn resolve_git_upstream<U: Ui>(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
    ctx: &mut ResolverContext,
    txn: &StoreTxn,
    ui: &U,
) -> Result<(SourceSnapshot, bool)> {
    let SourceDescriptor::Git(fields) = descriptor else {
        bail!("internal error: expected Git source descriptor");
    };
    let (url, git_ref, subpath, components) = (
        &fields.url,
        &fields.git_ref,
        &fields.subpath,
        &fields.components,
    );
    let bare_repo = git_fetch_repo(paths, url, &mut ctx.git_fetched, Some(txn), ui)?;
    let commit_key = (url.clone(), git_ref.clone());
    let commit = if let Some(cached) = ctx.git_ref_commits.get(&commit_key) {
        cached.clone()
    } else {
        let resolved = resolve_commit_in_bare_repo(&bare_repo, url, git_ref.as_deref())?;
        ctx.git_ref_commits.insert(commit_key, resolved.clone());
        resolved
    };
    let (raw, raw_reused) = ensure_commit_snapshot(
        paths,
        &bare_repo,
        url,
        &commit,
        &mut ctx.git_commits,
        Some(txn),
        ui,
    )?;
    let snapshot = build_git_snapshot(descriptor, &raw, subpath.as_deref(), components)?;
    let (snapshot, snapshot_reused) = store_source_snapshot(paths, snapshot, txn)?;
    Ok((snapshot, raw_reused || snapshot_reused))
}

fn build_git_snapshot(
    descriptor: &SourceDescriptor,
    raw: &CommitSnapshot,
    subpath: Option<&str>,
    components: &[String],
) -> Result<SourceSnapshot> {
    let mut skills: Vec<SnapshotSkill> = Vec::new();
    for skill in &raw.skills {
        if let Some(subpath) = subpath {
            let matches = skill
                .subpath
                .as_deref()
                .map(|value| value == subpath || value.starts_with(&format!("{subpath}/")))
                .unwrap_or(false);
            if !matches {
                continue;
            }
        }
        skills.push(SnapshotSkill {
            name: skill.name.clone(),
            description: skill.description.clone(),
            subpath: skill.subpath.clone(),
            content_hash: skill.content_hash.clone(),
            store_path: skill.store_path.clone(),
            provenance: None,
        });
    }
    if !components.is_empty() {
        let mut selected = Vec::new();
        let mut missing = Vec::new();
        for requested in components {
            if let Some(found) = skills.iter().find(|skill| skill.name == *requested) {
                if !selected
                    .iter()
                    .any(|skill: &SnapshotSkill| skill.name == found.name)
                {
                    selected.push(found.clone());
                }
            } else {
                missing.push(requested.clone());
            }
        }
        if !missing.is_empty() {
            let available = skills
                .iter()
                .map(|skill| skill.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            bail!(
                "requested component(s) not found in source '{}' at {}: {}\nAvailable components: {}",
                descriptor.identity(),
                short_sha(&raw.commit),
                missing.join(", "),
                available
            );
        }
        skills = selected;
    }
    if skills.is_empty() {
        bail!(
            "source '{}' resolved to no skills at commit {}",
            descriptor.identity(),
            short_sha(&raw.commit)
        );
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    for pair in skills.windows(2) {
        if pair[0].name == pair[1].name {
            bail!(
                "source '{}' contains duplicate skill name '{}' in the same snapshot",
                descriptor.identity(),
                pair[0].name
            );
        }
    }
    let mut snapshot = SourceSnapshot::new(descriptor.clone(), raw.commit.clone());
    snapshot.skills = skills;
    Ok(snapshot)
}

fn resolve_provider_upstream<U: Ui>(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
    txn: &StoreTxn,
    ui: &U,
) -> Result<(SourceSnapshot, bool)> {
    let SourceDescriptor::Provider(fields) = descriptor else {
        bail!("internal error: expected Provider source descriptor");
    };
    let (provider, locator) = (&fields.provider, &fields.locator);
    validate_provider_id(provider)?;
    let locator = validate_provider_locator(locator)?;
    ui.step(&format!(
        "Resolving Skill Provider package '{}:{}'",
        provider, locator
    ));
    let package = ui.with_spinner(
        &format!("Fetching Skill Provider package '{}:{}'", provider, locator),
        || resolve_provider_package(provider, &locator),
    )?;
    display_provider_metadata(ui, &package.provenance);
    let stored = store_provider_package(paths, &package, txn)?;
    let mut snapshot = SourceSnapshot::new(descriptor.clone(), package.content_hash.clone());
    snapshot.skills.push(SnapshotSkill {
        name: package.name.clone(),
        description: package.description.clone(),
        subpath: None,
        content_hash: stored.content_hash.clone(),
        store_path: stored.store_path,
        provenance: Some(package.provenance.clone()),
    });
    let (snapshot, snapshot_reused) = store_source_snapshot(paths, snapshot, txn)?;
    Ok((snapshot, stored.reused_cache && snapshot_reused))
}

fn resolve_plugin_upstream<U: Ui>(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
    ctx: &mut ResolverContext,
    txn: &StoreTxn,
    ui: &U,
) -> Result<(SourceSnapshot, bool)> {
    let SourceDescriptor::Plugin(fields) = descriptor else {
        bail!("internal error: expected Plugin source descriptor");
    };
    let (url, path, git_ref) = (&fields.url, &fields.path, &fields.git_ref);
    match (url, path) {
        (Some(url), _) => {
            let bare_repo = git_fetch_repo(paths, url, &mut ctx.git_fetched, Some(txn), ui)?;
            let commit_key = (url.clone(), git_ref.clone());
            let commit = if let Some(cached) = ctx.git_ref_commits.get(&commit_key) {
                cached.clone()
            } else {
                let resolved = resolve_commit_in_bare_repo(&bare_repo, url, git_ref.as_deref())?;
                ctx.git_ref_commits.insert(commit_key, resolved.clone());
                resolved
            };
            let snapshot = crate::git_source::with_commit_checkout(
                paths,
                &bare_repo,
                url,
                &commit,
                Some(txn),
                |root| {
                    crate::plugin::build_plugin_snapshot(
                        paths, descriptor, root, root, &commit, txn,
                    )
                },
            )?;
            let (snapshot, snapshot_reused) = store_source_snapshot(paths, snapshot, txn)?;
            Ok((snapshot, snapshot_reused))
        }
        (None, Some(path)) => {
            let path_buf = PathBuf::from(path);
            if !path_buf.exists() {
                return Err(anyhow::Error::new(UpstreamUnavailableError(format!(
                    "plugin source path '{}' does not exist",
                    path
                ))));
            }
            if !path_buf.is_dir() {
                bail!("plugin source path is not a directory: {}", path);
            }
            let canonical = path_buf
                .canonicalize()
                .with_context(|| format!("failed to resolve plugin source path '{}'", path))?;
            let is_git_worktree = canonical.join(".git").exists();
            let is_bare = canonical.join("HEAD").is_file() && canonical.join("objects").is_dir();
            if git_ref.is_some() || (is_bare && !is_git_worktree) {
                if !is_git_worktree && !is_bare {
                    bail!(
                        "plugin source '{}' is not a Git repository; ref '{}' cannot be resolved",
                        path,
                        git_ref.as_deref().unwrap_or("")
                    );
                }
                let file_url = format!("file://{}", canonical.display());
                let bare_repo =
                    git_fetch_repo(paths, &file_url, &mut ctx.git_fetched, Some(txn), ui)?;
                let commit =
                    resolve_commit_in_bare_repo(&bare_repo, &file_url, git_ref.as_deref())?;
                let snapshot = crate::git_source::with_commit_checkout(
                    paths,
                    &bare_repo,
                    &file_url,
                    &commit,
                    Some(txn),
                    |root| {
                        crate::plugin::build_plugin_snapshot(
                            paths, descriptor, root, root, &commit, txn,
                        )
                    },
                )?;
                let (snapshot, snapshot_reused) = store_source_snapshot(paths, snapshot, txn)?;
                Ok((snapshot, snapshot_reused))
            } else {
                let revision = ContentHash::prefixed_hex(&compute_dir_hash(&canonical)?);
                let snapshot = crate::plugin::build_plugin_snapshot(
                    paths, descriptor, &canonical, &canonical, &revision, txn,
                )?;
                let (snapshot, snapshot_reused) = store_source_snapshot(paths, snapshot, txn)?;
                Ok((snapshot, snapshot_reused))
            }
        }
        (None, None) => bail!("plugin source requires a url or path"),
    }
}

/// Resolve the latest snapshot for one Source, using the shared registry/snapshot cache and
/// falling back to the cached latest snapshot only for upstream/network failures.
pub(crate) fn resolve_source_snapshot<U: Ui>(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
    ctx: &mut ResolverContext,
    txn: &StoreTxn,
    ui: &U,
) -> Result<ResolvedSource> {
    let registry = load_registry(paths)?;
    let previous_latest = registry.find(descriptor).map(|entry| entry.latest.clone());
    let previous_snapshot = match &previous_latest {
        Some(latest) => load_snapshot_by_hash(paths, descriptor, &latest.snapshot_hash).ok(),
        None => None,
    };

    let upstream = match descriptor {
        SourceDescriptor::Git(_) => resolve_git_upstream(paths, descriptor, ctx, txn, ui),
        SourceDescriptor::Provider(_) => resolve_provider_upstream(paths, descriptor, txn, ui),
        SourceDescriptor::Plugin(_) => resolve_plugin_upstream(paths, descriptor, ctx, txn, ui),
    };

    match upstream {
        Ok((snapshot, reused_snapshot)) => {
            let mut registry = load_registry(paths)?;
            let latest_changed = record_success(
                &mut registry,
                descriptor,
                &snapshot,
                previous_latest.as_ref(),
            )?;
            if latest_changed {
                save_registry(paths, &registry, Some(txn))?;
            }
            Ok(ResolvedSource {
                descriptor: descriptor.clone(),
                snapshot,
                status: RefreshStatus::Ok,
                warning: None,
                reused_snapshot,
                latest_changed,
                previous_snapshot,
            })
        }
        Err(err) if is_upstream_unavailable(&err) => {
            let cached = match open_cached_latest(paths, descriptor, &registry)? {
                Some(snapshot) => snapshot,
                None => {
                    bail!(
                        "failed to refresh source '{}': {err:#}; no cached snapshot is available offline",
                        descriptor.identity()
                    );
                }
            };
            let warning = format!(
                "upstream unavailable for source '{}': {:#}; using cached snapshot at {}",
                descriptor.identity(),
                err,
                short_revision(&cached.revision)
            );
            let mut registry = load_registry(paths)?;
            let changed = record_offline(
                &mut registry,
                descriptor,
                &cached,
                &warning,
                previous_latest.as_ref(),
            );
            if changed {
                save_registry(paths, &registry, Some(txn))?;
            }
            Ok(ResolvedSource {
                descriptor: descriptor.clone(),
                snapshot: cached.clone(),
                status: RefreshStatus::OfflineFallback,
                warning: Some(warning),
                reused_snapshot: true,
                latest_changed: false,
                previous_snapshot: Some(cached),
            })
        }
        Err(err) => Err(err),
    }
}

fn open_cached_latest(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
    registry: &SourceRegistry,
) -> Result<Option<SourceSnapshot>> {
    if let Some(entry) = registry.find(descriptor) {
        let snapshot = load_snapshot_by_hash(paths, descriptor, &entry.latest.snapshot_hash)
            .with_context(|| {
                format!(
                    "cached latest snapshot for source '{}' is unusable",
                    descriptor.identity()
                )
            })?;
        return Ok(Some(snapshot));
    }
    find_newest_cached_snapshot(paths, descriptor)
}

fn record_success(
    registry: &mut SourceRegistry,
    descriptor: &SourceDescriptor,
    snapshot: &SourceSnapshot,
    previous: Option<&SourceLatest>,
) -> Result<bool> {
    let new_revision = snapshot.revision.clone();
    let new_hash = snapshot.snapshot_hash.clone();
    let changed = match previous {
        None => true,
        Some(prev) => {
            prev.revision != new_revision
                || prev.snapshot_hash != new_hash
                || prev.status != RefreshStatus::Ok
                || prev.warning.is_some()
        }
    };
    if !changed {
        return Ok(false);
    }
    let resolved_at = match previous {
        Some(prev)
            if prev.revision == new_revision
                && prev.snapshot_hash == new_hash
                && prev.resolved_at.is_some() =>
        {
            prev.resolved_at.clone()
        }
        _ => Some(utc_now_rfc3339()),
    };
    registry.upsert(
        descriptor.clone(),
        SourceLatest {
            revision: new_revision,
            snapshot_hash: new_hash,
            resolved_at,
            status: RefreshStatus::Ok,
            warning: None,
        },
    );
    Ok(true)
}

fn record_offline(
    registry: &mut SourceRegistry,
    descriptor: &SourceDescriptor,
    snapshot: &SourceSnapshot,
    warning: &str,
    previous: Option<&SourceLatest>,
) -> bool {
    let changed = match previous {
        None => true,
        Some(prev) => {
            prev.status != RefreshStatus::OfflineFallback
                || prev.warning.as_deref() != Some(warning)
                || prev.revision != snapshot.revision
                || prev.snapshot_hash != snapshot.snapshot_hash
        }
    };
    if !changed {
        return false;
    }
    let resolved_at = previous.and_then(|prev| prev.resolved_at.clone());
    registry.upsert(
        descriptor.clone(),
        SourceLatest {
            revision: snapshot.revision.clone(),
            snapshot_hash: snapshot.snapshot_hash.clone(),
            resolved_at,
            status: RefreshStatus::OfflineFallback,
            warning: Some(warning.to_string()),
        },
    );
    true
}

fn short_revision(revision: &str) -> String {
    ContentHash::new(revision).short()
}

/// Acquire an advisory Source lock in the OS temp directory (never leaves XDG state).
pub(crate) struct SourceLock {
    path: PathBuf,
}

impl SourceLock {
    pub fn acquire(paths: &XdgPaths) -> Result<Self> {
        let digest = Sha256::digest(paths.data_dir.to_string_lossy().as_bytes());
        let key = bytes_to_hex(&digest)[..16].to_string();
        let path = std::env::temp_dir().join(format!(".rlt-source-lock-{key}"));
        let started = SystemTime::now();
        loop {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    use std::io::Write;
                    let _ = writeln!(file, "{}", std::process::id());
                    return Ok(Self { path });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(meta) = fs::metadata(&path) {
                        if let Ok(modified) = meta.modified() {
                            if modified
                                .elapsed()
                                .map(|d| d > Duration::from_secs(60))
                                .unwrap_or(false)
                            {
                                let _ = fs::remove_file(&path);
                                continue;
                            }
                        }
                    }
                    if started
                        .elapsed()
                        .map(|d| d > Duration::from_secs(10))
                        .unwrap_or(false)
                    {
                        bail!("timed out waiting for Source lock {}", path.display());
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(err) => {
                    return Err(err).with_context(|| {
                        format!("failed to create Source lock {}", path.display())
                    })
                }
            }
        }
    }
}

impl Drop for SourceLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub(crate) trait SnapshotComponent {
    fn component_name(&self) -> &str;
    fn component_description(&self) -> Option<&str>;
    fn component_subpath(&self) -> Option<&str>;
    fn component_content_hash(&self) -> &str;
    fn component_store_path(&self) -> &Path;
}

impl SnapshotComponent for SnapshotSkill {
    fn component_name(&self) -> &str {
        &self.name
    }

    fn component_description(&self) -> Option<&str> {
        Some(&self.description)
    }

    fn component_subpath(&self) -> Option<&str> {
        self.subpath.as_deref()
    }

    fn component_content_hash(&self) -> &str {
        &self.content_hash
    }

    fn component_store_path(&self) -> &Path {
        &self.store_path
    }
}

impl SnapshotComponent for SnapshotRule {
    fn component_name(&self) -> &str {
        &self.slug
    }

    fn component_description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    fn component_subpath(&self) -> Option<&str> {
        self.subpath.as_deref()
    }

    fn component_content_hash(&self) -> &str {
        &self.content_hash
    }

    fn component_store_path(&self) -> &Path {
        &self.store_path
    }
}

impl SnapshotComponent for SnapshotSubagent {
    fn component_name(&self) -> &str {
        &self.name
    }

    fn component_description(&self) -> Option<&str> {
        Some(&self.description)
    }

    fn component_subpath(&self) -> Option<&str> {
        self.subpath.as_deref()
    }

    fn component_content_hash(&self) -> &str {
        &self.content_hash
    }

    fn component_store_path(&self) -> &Path {
        &self.store_path
    }
}

pub(crate) trait SnapshotContentEntry: ContentEntry {
    type Component: SnapshotComponent;
    const KIND: ContentKind;

    fn snapshot_components(snapshot: &SourceSnapshot) -> &[Self::Component];
    fn from_snapshot_component(
        component: &Self::Component,
        source_id: &str,
        revision: &str,
    ) -> Self;
}

impl SnapshotContentEntry for SkillEntry {
    type Component = SnapshotSkill;
    const KIND: ContentKind = ContentKind::Skill;

    fn snapshot_components(snapshot: &SourceSnapshot) -> &[Self::Component] {
        &snapshot.skills
    }

    fn from_snapshot_component(
        component: &Self::Component,
        source_id: &str,
        revision: &str,
    ) -> Self {
        SkillEntry {
            name: component.name.clone(),
            description: Some(component.description.clone()),
            source: ContentSource::Source {
                source: source_id.to_string(),
                subpath: component.subpath.clone(),
                revision: revision.to_string(),
                content_hash: component.content_hash.clone(),
            },
            resolved_path: Some(component.store_path.clone()),
        }
    }
}

impl SnapshotContentEntry for RuleEntry {
    type Component = SnapshotRule;
    const KIND: ContentKind = ContentKind::Rule;

    fn snapshot_components(snapshot: &SourceSnapshot) -> &[Self::Component] {
        &snapshot.rules
    }

    fn from_snapshot_component(
        component: &Self::Component,
        source_id: &str,
        revision: &str,
    ) -> Self {
        RuleEntry {
            slug: component.slug.clone(),
            description: component.description.clone(),
            source: ContentSource::Source {
                source: source_id.to_string(),
                subpath: component.subpath.clone(),
                revision: revision.to_string(),
                content_hash: component.content_hash.clone(),
            },
            resolved_path: Some(component.store_path.clone()),
        }
    }
}

impl SnapshotContentEntry for SubagentEntry {
    type Component = SnapshotSubagent;
    const KIND: ContentKind = ContentKind::Subagent;

    fn snapshot_components(snapshot: &SourceSnapshot) -> &[Self::Component] {
        &snapshot.subagents
    }

    fn from_snapshot_component(
        component: &Self::Component,
        source_id: &str,
        revision: &str,
    ) -> Self {
        SubagentEntry {
            name: component.name.clone(),
            description: Some(component.description.clone()),
            source: ContentSource::Source {
                source: source_id.to_string(),
                subpath: component.subpath.clone(),
                revision: revision.to_string(),
                content_hash: component.content_hash.clone(),
            },
            resolved_path: Some(component.store_path.clone()),
        }
    }
}

fn find_snapshot_component<'a, C: SnapshotComponent>(
    components: &'a [C],
    name: &str,
    subpath: Option<&str>,
) -> Option<&'a C> {
    if let Some(subpath) = subpath {
        components
            .iter()
            .find(|c| c.component_name() == name && c.component_subpath() == Some(subpath))
    } else {
        components.iter().find(|c| c.component_name() == name)
    }
}

fn find_component<'a, E: SnapshotContentEntry>(
    resolved: &'a ResolvedSource,
    name: &str,
    subpath: Option<&str>,
) -> Option<&'a E::Component> {
    let components = E::snapshot_components(&resolved.snapshot);
    find_snapshot_component(components, name, subpath).or_else(|| {
        if resolved_is_plugin(resolved) {
            find_snapshot_component(components, name, None)
        } else {
            None
        }
    })
}

fn resolved_is_plugin(resolved: &ResolvedSource) -> bool {
    resolved.descriptor.is_plugin()
}

fn description_should_update(
    existing: Option<&str>,
    old_source_description: Option<&str>,
    new_source_description: &str,
) -> bool {
    let Some(existing) = existing else {
        return true;
    };
    if existing == new_source_description {
        return false;
    }
    match old_source_description {
        Some(old) => existing == old,
        None => true,
    }
}

fn apply_entry_updates<E: SnapshotContentEntry>(
    entries: &mut [E],
    resolved_by_id: &BTreeMap<String, &ResolvedSource>,
) -> Result<BTreeSet<(String, String)>> {
    let mut stale: BTreeSet<(String, String)> = BTreeSet::new();
    let noun = E::KIND.noun();
    for entry in entries.iter_mut() {
        let (source, subpath, name) = match entry.content_source() {
            ContentSource::Source {
                source, subpath, ..
            } => (
                source.clone(),
                subpath.clone(),
                entry.content_name().to_string(),
            ),
            _ => continue,
        };
        let Some(resolved) = resolved_by_id.get(&source) else {
            continue;
        };
        let Some(component) = find_component::<E>(resolved, &name, subpath.as_deref()) else {
            if resolved_is_plugin(resolved) {
                stale.insert((source, name));
                continue;
            }
            let available = E::snapshot_components(&resolved.snapshot)
                .iter()
                .map(|component| component.component_name())
                .collect::<Vec<_>>()
                .join(", ");
            bail!(
                "{} '{}' no longer exists in source '{}' at revision {} (available: {})",
                noun,
                name,
                resolved.descriptor.identity(),
                short_revision(&resolved.snapshot.revision),
                available
            );
        };
        let old_desc = resolved.previous_snapshot.as_ref().and_then(|snapshot| {
            find_snapshot_component(E::snapshot_components(snapshot), &name, subpath.as_deref())
                .and_then(|component| component.component_description().map(str::to_string))
        });
        if let Some(new_description) = component.component_description() {
            if description_should_update(
                entry.content_description(),
                old_desc.as_deref(),
                new_description,
            ) {
                entry.set_content_description(Some(new_description.to_string()));
            }
        }
        *entry.content_source_mut() = ContentSource::Source {
            source,
            subpath: component.component_subpath().map(ToString::to_string),
            revision: resolved.snapshot.revision.clone(),
            content_hash: component.component_content_hash().to_string(),
        };
        entry.set_content_resolved_path(Some(component.component_store_path().to_path_buf()));
    }
    Ok(stale)
}

fn retain_non_stale<E: ContentEntry>(entries: &mut Vec<E>, stale: &BTreeSet<(String, String)>) {
    if stale.is_empty() {
        return;
    }
    entries.retain(|entry| match entry.content_source() {
        ContentSource::Source { source, .. } => {
            !stale.contains(&(source.clone(), entry.content_name().to_string()))
        }
        _ => true,
    });
}

fn reconcile_plugin_components<E: SnapshotContentEntry>(
    entries: &mut Vec<E>,
    source_id: &str,
    resolved: &ResolvedSource,
    reality_name: &str,
) -> Result<bool> {
    let mut added = false;
    for component in E::snapshot_components(&resolved.snapshot) {
        let name = component.component_name();
        if let Some(existing) = entries.iter().find(|entry| entry.content_name() == name) {
            if !matches!(
                existing.content_source(),
                ContentSource::Source { source, .. } if source == source_id
            ) {
                bail!(
                    "plugin source '{}' refresh component collision: {} '{}' already exists in Reality '{}'",
                    resolved.descriptor.identity(),
                    E::KIND.noun(),
                    name,
                    reality_name
                );
            }
            continue;
        }
        entries.push(E::from_snapshot_component(
            component,
            source_id,
            &resolved.snapshot.revision,
        ));
        added = true;
    }
    Ok(added)
}

/// Check a Plugin Source's components against existing entries before adding them.
pub(crate) fn check_plugin_collisions<E: SnapshotContentEntry>(
    entries: &[E],
    snapshot: &SourceSnapshot,
    identity: &str,
    reality_name: &str,
    is_owned_source: impl Fn(&str) -> bool,
) -> Result<()> {
    for component in E::snapshot_components(snapshot) {
        let name = component.component_name();
        if let Some(existing) = entries.iter().find(|entry| {
            entry.content_name() == name
                && match entry.content_source() {
                    ContentSource::Source { source, .. } => !is_owned_source(source),
                    _ => true,
                }
        }) {
            bail!(
                "plugin source '{}' component collision: {} '{}' already exists in Reality '{}' (existing source: {})",
                identity,
                E::KIND.noun(),
                name,
                reality_name,
                existing.content_source().conflict_label()
            );
        }
    }
    Ok(())
}

/// Build entries for every component of a Plugin Source snapshot.
pub(crate) fn entries_from_snapshot<E: SnapshotContentEntry>(
    snapshot: &SourceSnapshot,
    source_id: &str,
    revision: &str,
) -> Vec<E> {
    E::snapshot_components(snapshot)
        .iter()
        .map(|component| E::from_snapshot_component(component, source_id, revision))
        .collect()
}

/// Remove entries owned by a set of Source declaration ids, returning removed names.
pub(crate) fn remove_owned_entries<E: ContentEntry>(
    entries: &mut Vec<E>,
    owned_source_ids: &BTreeSet<String>,
) -> Vec<String> {
    let mut removed = Vec::new();
    entries.retain(|entry| {
        let remove = match entry.content_source() {
            ContentSource::Source { source, .. } => owned_source_ids.contains(source),
            _ => false,
        };
        if remove {
            removed.push(entry.content_name().to_string());
        }
        !remove
    });
    removed
}

fn apply_source_updates(
    manifest: &mut RealityManifest,
    resolved_by_id: &BTreeMap<String, &ResolvedSource>,
) -> Result<()> {
    let stale_skills = apply_entry_updates::<SkillEntry>(&mut manifest.skills, resolved_by_id)?;
    let stale_rules = apply_entry_updates::<RuleEntry>(&mut manifest.rules, resolved_by_id)?;
    let stale_subagents =
        apply_entry_updates::<SubagentEntry>(&mut manifest.subagents, resolved_by_id)?;

    retain_non_stale(&mut manifest.skills, &stale_skills);
    retain_non_stale(&mut manifest.rules, &stale_rules);
    retain_non_stale(&mut manifest.subagents, &stale_subagents);

    // Plugin bundles are reconciled as a whole: components added upstream are installed
    // into every Reality that declares the Plugin Source.
    let mut plugin_added = false;
    let reality_name = manifest.name.clone();
    for (source_id, resolved) in resolved_by_id {
        if !resolved_is_plugin(resolved) {
            continue;
        }
        if !manifest
            .sources
            .iter()
            .any(|declaration| declaration.id() == source_id)
        {
            continue;
        }
        plugin_added |= reconcile_plugin_components::<SkillEntry>(
            &mut manifest.skills,
            source_id,
            resolved,
            &reality_name,
        )?;
        plugin_added |= reconcile_plugin_components::<RuleEntry>(
            &mut manifest.rules,
            source_id,
            resolved,
            &reality_name,
        )?;
        plugin_added |= reconcile_plugin_components::<SubagentEntry>(
            &mut manifest.subagents,
            source_id,
            resolved,
            &reality_name,
        )?;
    }
    if plugin_added {
        manifest.skills.sort_by(|a, b| a.name.cmp(&b.name));
        manifest.rules.sort_by(|a, b| a.slug.cmp(&b.slug));
        manifest.subagents.sort_by(|a, b| a.name.cmp(&b.name));
    }
    if !stale_skills.is_empty() || !stale_rules.is_empty() || !stale_subagents.is_empty() {
        manifest.prune_unused_sources();
    }
    Ok(())
}

fn validate_unique_content_names(manifest: &RealityManifest, reality_name: &str) -> Result<()> {
    let mut skills = BTreeSet::new();
    for skill in &manifest.skills {
        if !skills.insert(skill.name.as_str()) {
            bail!(
                "duplicate skill name '{}' in Reality '{}'",
                skill.name,
                reality_name
            );
        }
    }
    let mut rules = BTreeSet::new();
    for rule in &manifest.rules {
        if !rules.insert(rule.slug.as_str()) {
            bail!(
                "duplicate rule slug '{}' in Reality '{}'",
                rule.slug,
                reality_name
            );
        }
    }
    let mut subagents = BTreeSet::new();
    for subagent in &manifest.subagents {
        if !subagents.insert(subagent.name.as_str()) {
            bail!(
                "duplicate subagent name '{}' in Reality '{}'",
                subagent.name,
                reality_name
            );
        }
    }
    Ok(())
}

fn declaration_for_id<'a>(
    manifest: &'a RealityManifest,
    source_id: &str,
) -> Option<&'a SourceDeclaration> {
    manifest
        .sources
        .iter()
        .find(|source| source.id() == source_id)
}

fn resolved_sources_for_manifest<'a>(
    manifest: &RealityManifest,
    resolved_by_identity: &'a BTreeMap<String, ResolvedSource>,
) -> BTreeMap<String, &'a ResolvedSource> {
    let mut by_id = BTreeMap::new();
    for declaration in &manifest.sources {
        let identity = declaration.descriptor().identity();
        if let Some(resolved) = resolved_by_identity.get(&identity) {
            by_id.insert(declaration.id().to_string(), resolved);
        }
    }
    by_id
}

fn manifest_references_resolved(
    manifest: &RealityManifest,
    resolved_by_identity: &BTreeMap<String, ResolvedSource>,
) -> bool {
    let by_id = resolved_sources_for_manifest(manifest, resolved_by_identity);
    if by_id.is_empty() {
        return false;
    }
    manifest.skills.iter().any(|skill| match &skill.source {
        SkillSource::Source { source, .. } => by_id.contains_key(source),
        _ => false,
    }) || manifest.rules.iter().any(|rule| match &rule.source {
        RuleSource::Source { source, .. } => by_id.contains_key(source),
        _ => false,
    }) || manifest
        .subagents
        .iter()
        .any(|subagent| match &subagent.source {
            SubagentSource::Source { source, .. } => by_id.contains_key(source),
            _ => false,
        })
}

fn matches_refresh_target(
    target: RefreshTarget<'_>,
    entry_name: &str,
    descriptor: &SourceDescriptor,
) -> bool {
    match target {
        RefreshTarget::All => true,
        RefreshTarget::Entry(wanted) => wanted == entry_name,
        RefreshTarget::Sources(identities) => identities.contains(&descriptor.identity()),
    }
}

/// Refresh external Sources referenced by `reality_name` and reconcile every Reality that
/// references those same shared Sources, updating manifests and bound projections atomically
/// inside the caller's [`StoreTxn`].
pub(crate) fn refresh_referenced_sources<U: Ui>(
    paths: &XdgPaths,
    reality_name: &str,
    target: RefreshTarget<'_>,
    txn: &StoreTxn,
    ui: &U,
) -> Result<SharedRefreshReport> {
    let target_manifest_before = RealityManifest::load(paths, reality_name)?;
    validate_unique_content_names(&target_manifest_before, reality_name)?;

    if let RefreshTarget::Entry(name) = target {
        let target_entry_exists = target_manifest_before.skills.iter().any(|s| s.name == name)
            || target_manifest_before.rules.iter().any(|r| r.slug == name)
            || target_manifest_before
                .subagents
                .iter()
                .any(|s| s.name == name);
        if !target_entry_exists {
            bail!("content '{name}' is not installed in Reality '{reality_name}'");
        }
        let is_external = target_manifest_before
            .skills
            .iter()
            .find(|s| s.name == name)
            .map(|s| matches!(s.source, SkillSource::Source { .. }))
            .or_else(|| {
                target_manifest_before
                    .rules
                    .iter()
                    .find(|r| r.slug == name)
                    .map(|r| matches!(r.source, RuleSource::Source { .. }))
            })
            .or_else(|| {
                target_manifest_before
                    .subagents
                    .iter()
                    .find(|s| s.name == name)
                    .map(|s| matches!(s.source, SubagentSource::Source { .. }))
            })
            .unwrap_or(false);
        if !is_external {
            bail!(
                "content '{name}' in Reality '{reality_name}' is manual/editable and is not managed by an external Source; refresh never modifies manual content"
            );
        }
    }

    let config = paths.load_config()?;
    let base_url = config.effective_git_base_url();

    // Collect unique Source descriptors referenced by the targeted content.
    let mut descriptors: BTreeMap<String, SourceDescriptor> = BTreeMap::new();
    let target_declarations: BTreeMap<String, SourceDeclaration> = target_manifest_before
        .sources
        .iter()
        .map(|decl| (decl.id().to_string(), decl.clone()))
        .collect();
    let mut collect = |source_id: &str, entry_name: &str| -> Result<bool> {
        let Some(decl) = target_declarations.get(source_id) else {
            bail!(
                "content '{entry_name}' in Reality '{reality_name}' references unknown source '{source_id}'"
            );
        };
        let descriptor = normalize_descriptor(&decl.descriptor(), &base_url)?;
        let selected = match target {
            RefreshTarget::All => true,
            RefreshTarget::Entry(wanted) => wanted == entry_name,
            RefreshTarget::Sources(identities) => identities.contains(&descriptor.identity()),
        };
        if !selected {
            return Ok(false);
        }
        descriptors
            .entry(descriptor.identity())
            .or_insert(descriptor);
        Ok(true)
    };
    for skill in &target_manifest_before.skills {
        if let SkillSource::Source { source, .. } = &skill.source {
            collect(source, &skill.name)?;
        }
    }
    for rule in &target_manifest_before.rules {
        if let RuleSource::Source { source, .. } = &rule.source {
            collect(source, &rule.slug)?;
        }
    }
    for subagent in &target_manifest_before.subagents {
        if let SubagentSource::Source { source, .. } = &subagent.source {
            collect(source, &subagent.name)?;
        }
    }

    let _lock = SourceLock::acquire(paths)?;
    let mut ctx = ResolverContext::new();
    let mut resolved_by_identity: BTreeMap<String, ResolvedSource> = BTreeMap::new();
    let mut source_items = Vec::new();
    let mut warnings = Vec::new();
    for (identity, descriptor) in &descriptors {
        let resolved = resolve_source_snapshot(paths, descriptor, &mut ctx, txn, ui)?;
        if let Some(warning) = &resolved.warning {
            warnings.push(warning.clone());
            ui.warn(warning);
        }
        source_items.push(SourceRefreshItem::from_resolved(&resolved));
        resolved_by_identity.insert(identity.clone(), resolved);
    }

    let report = SharedRefreshReport {
        reality: reality_name.to_string(),
        items: Vec::new(),
        updated_count: 0,
        refreshed_workspaces: 0,
        refreshed_global: false,
        reconciled_realities: Vec::new(),
        sources: source_items,
        warnings,
    };

    if resolved_by_identity.is_empty() {
        return Ok(report);
    }

    let reconciled =
        reconcile_referencing_realities_txn(paths, &resolved_by_identity, None, txn, ui)?;
    let updated_manifests = reconciled.updated_manifests;
    let dirty_realities = reconciled.dirty_realities;
    let refreshed_workspaces = reconciled.refreshed_workspaces;
    let refreshed_global = reconciled.refreshed_global;

    // Build report items by comparing old and new target Reality external entries.
    let target_after = updated_manifests
        .get(reality_name)
        .cloned()
        .unwrap_or(target_manifest_before.clone());
    let target_decl_by_id: BTreeMap<String, SourceDeclaration> = target_after
        .sources
        .iter()
        .map(|decl| (decl.id().to_string(), decl.clone()))
        .collect();

    let mut items = Vec::new();
    let mut push_item = |name: &str,
                         content_type: &str,
                         old_rev: Option<String>,
                         new_rev: &str,
                         old_hash: Option<String>,
                         new_hash: &str,
                         descriptor: &SourceDescriptor,
                         provenance: Option<serde_json::Value>| {
        let status = if old_rev.as_deref() != Some(new_rev) || old_hash.as_deref() != Some(new_hash)
        {
            UpdateStatus::Updated
        } else {
            UpdateStatus::UpToDate
        };
        let (provider, locator, git_ref, old_commit, new_commit, url, path, source_kind) =
            match descriptor {
                SourceDescriptor::Git(fields) => (
                    None,
                    None,
                    fields.git_ref.clone(),
                    old_rev.clone(),
                    Some(new_rev.to_string()),
                    Some(fields.url.clone()),
                    None,
                    "git".to_string(),
                ),
                SourceDescriptor::Provider(fields) => (
                    Some(fields.provider.clone()),
                    Some(fields.locator.clone()),
                    None,
                    None,
                    None,
                    None,
                    None,
                    "provider".to_string(),
                ),
                SourceDescriptor::Plugin(fields) => (
                    None,
                    None,
                    fields.git_ref.clone(),
                    old_rev.clone(),
                    Some(new_rev.to_string()),
                    fields.url.clone(),
                    fields.path.clone(),
                    "plugin".to_string(),
                ),
            };
        items.push(UpdateItem {
            name: name.to_string(),
            content_type: content_type.to_string(),
            status,
            old_commit,
            new_commit,
            git_ref,
            content_hash: Some(new_hash.to_string()),
            old_content_hash: old_hash.clone(),
            new_content_hash: Some(new_hash.to_string()),
            provider,
            locator,
            source_kind: Some(source_kind),
            url,
            path,
            source_id: Some(descriptor.identity()),
            revision: Some(new_rev.to_string()),
            provenance,
            reason: None,
        });
    };

    for skill in &target_after.skills {
        let SkillSource::Source {
            source,
            revision,
            content_hash,
            ..
        } = &skill.source
        else {
            continue;
        };
        let Some(decl) = target_decl_by_id.get(source) else {
            continue;
        };
        let descriptor = decl.descriptor();
        if !resolved_by_identity.contains_key(&descriptor.identity()) {
            continue;
        }
        if !matches_refresh_target(target, &skill.name, &descriptor) {
            continue;
        }
        let old = target_manifest_before
            .skills
            .iter()
            .find(|s| s.name == skill.name);
        let old_rev = old.and_then(|entry| match &entry.source {
            SkillSource::Source { revision, .. } => Some(revision.clone()),
            _ => None,
        });
        let old_hash = old.and_then(|entry| match &entry.source {
            SkillSource::Source { content_hash, .. } => Some(content_hash.clone()),
            _ => None,
        });
        let provenance = resolved_by_identity
            .get(&descriptor.identity())
            .and_then(|resolved| {
                find_snapshot_component(&resolved.snapshot.skills, &skill.name, None)
                    .and_then(|component| component.provenance.as_ref())
                    .map(provider_provenance_json)
            });
        push_item(
            &skill.name,
            "skill",
            old_rev,
            revision,
            old_hash,
            content_hash,
            &descriptor,
            provenance,
        );
    }
    for rule in &target_after.rules {
        let RuleSource::Source {
            source,
            revision,
            content_hash,
            ..
        } = &rule.source
        else {
            continue;
        };
        let Some(decl) = target_decl_by_id.get(source) else {
            continue;
        };
        let descriptor = decl.descriptor();
        if !resolved_by_identity.contains_key(&descriptor.identity()) {
            continue;
        }
        if !matches_refresh_target(target, &rule.slug, &descriptor) {
            continue;
        }
        let old = target_manifest_before
            .rules
            .iter()
            .find(|r| r.slug == rule.slug);
        let old_rev = old.and_then(|entry| match &entry.source {
            RuleSource::Source { revision, .. } => Some(revision.clone()),
            _ => None,
        });
        let old_hash = old.and_then(|entry| match &entry.source {
            RuleSource::Source { content_hash, .. } => Some(content_hash.clone()),
            _ => None,
        });
        push_item(
            &rule.slug,
            "rule",
            old_rev,
            revision,
            old_hash,
            content_hash,
            &descriptor,
            None,
        );
    }
    for subagent in &target_after.subagents {
        let SubagentSource::Source {
            source,
            revision,
            content_hash,
            ..
        } = &subagent.source
        else {
            continue;
        };
        let Some(decl) = target_decl_by_id.get(source) else {
            continue;
        };
        let descriptor = decl.descriptor();
        if !resolved_by_identity.contains_key(&descriptor.identity()) {
            continue;
        }
        if !matches_refresh_target(target, &subagent.name, &descriptor) {
            continue;
        }
        let old = target_manifest_before
            .subagents
            .iter()
            .find(|s| s.name == subagent.name);
        let old_rev = old.and_then(|entry| match &entry.source {
            SubagentSource::Source { revision, .. } => Some(revision.clone()),
            _ => None,
        });
        let old_hash = old.and_then(|entry| match &entry.source {
            SubagentSource::Source { content_hash, .. } => Some(content_hash.clone()),
            _ => None,
        });
        push_item(
            &subagent.name,
            "subagent",
            old_rev,
            revision,
            old_hash,
            content_hash,
            &descriptor,
            None,
        );
    }

    let updated_count = items
        .iter()
        .filter(|item| item.status == UpdateStatus::Updated)
        .count();
    Ok(SharedRefreshReport {
        updated_count,
        items,
        refreshed_workspaces,
        refreshed_global,
        reconciled_realities: dirty_realities,
        ..report
    })
}

struct ReconciledReferencing {
    updated_manifests: BTreeMap<String, RealityManifest>,
    dirty_realities: Vec<String>,
    refreshed_workspaces: usize,
    refreshed_global: bool,
    collisions: Vec<String>,
}

fn reconcile_referencing_realities_txn<U: Ui>(
    paths: &XdgPaths,
    resolved_by_identity: &BTreeMap<String, ResolvedSource>,
    skip_reality: Option<&str>,
    txn: &StoreTxn,
    ui: &U,
) -> Result<ReconciledReferencing> {
    // Load and reconcile every Reality referencing any refreshed Source.
    let mut updated_manifests: BTreeMap<String, RealityManifest> = BTreeMap::new();
    let mut dirty_realities: Vec<String> = Vec::new();
    for name in RealityManifest::list_names(paths)? {
        if skip_reality == Some(name.as_str()) {
            continue;
        }
        let manifest = RealityManifest::load(paths, &name)?;
        if !manifest_references_resolved(&manifest, resolved_by_identity) {
            continue;
        }
        let mut updated = manifest.clone();
        let by_id = resolved_sources_for_manifest(&updated, resolved_by_identity);
        apply_source_updates(&mut updated, &by_id)?;
        if updated != manifest {
            let manifest_toml = updated.to_toml_string()?;
            txn.write_atomic(
                &paths.reality_manifest_file(&name),
                manifest_toml.as_bytes(),
            )?;
            dirty_realities.push(name.clone());
        }
        updated_manifests.insert(name, updated);
    }

    // Guard and reconcile all bound projections for changed Realities.
    let bindings_before = BindingsState::load(paths)?;
    if !dirty_realities.is_empty() {
        txn.guard_path(&paths.bindings_file())?;
    }
    for reality_name in &dirty_realities {
        let manifest = updated_manifests
            .get(reality_name)
            .cloned()
            .unwrap_or(RealityManifest::load(paths, reality_name)?);
        for (root, binding) in &bindings_before.workspaces {
            if binding.reality != *reality_name || !root.exists() {
                continue;
            }
            guard_workspace_projection(
                paths,
                &manifest,
                root,
                &binding.targets,
                Some(binding),
                txn,
            )?;
        }
        if let Some(global) = &bindings_before.global {
            if global.reality == *reality_name {
                guard_global_projection(paths, &manifest, &global.targets, Some(global), txn)?;
            }
        }
    }

    let mut refreshed_workspaces = 0usize;
    let mut refreshed_global = false;
    let mut collisions = Vec::new();
    for reality_name in &dirty_realities {
        let reports = reconcile_all_bound_workspaces(paths, reality_name)?;
        refreshed_workspaces += reports.len();
        for (root, reconcile_report) in &reports {
            for collision in &reconcile_report.collisions {
                ui.warn(&format!(
                    "{}: skipped '{}' ({})",
                    root.display(),
                    collision.rel_path,
                    collision.reason
                ));
                collisions.push(format!(
                    "{}: {}: {}",
                    root.display(),
                    collision.rel_path,
                    collision.reason
                ));
            }
        }
        let global = crate::global::reconcile_global_projection(paths, reality_name)?;
        if global.refreshed {
            refreshed_global = true;
        }
        for collision in &global.collisions {
            ui.warn(&format!("Global Scope: skipped {collision}"));
            collisions.push(format!("Global Scope: {collision}"));
        }
    }

    Ok(ReconciledReferencing {
        updated_manifests,
        dirty_realities,
        refreshed_workspaces,
        refreshed_global,
        collisions,
    })
}

/// Apply resolved shared Source snapshots to an already-loaded target manifest.
pub(crate) fn apply_resolved_sources_to_manifest(
    manifest: &mut RealityManifest,
    resolved_by_identity: &BTreeMap<String, ResolvedSource>,
) -> Result<()> {
    let by_id = resolved_sources_for_manifest(manifest, resolved_by_identity);
    apply_source_updates(manifest, &by_id)
}

/// Reconcile every other Reality referencing a newly resolved Source snapshot inside `txn`.
pub(crate) fn propagate_resolved_sources_txn<U: Ui>(
    paths: &XdgPaths,
    resolved_by_identity: &BTreeMap<String, ResolvedSource>,
    skip_reality: Option<&str>,
    txn: &StoreTxn,
    ui: &U,
) -> Result<(usize, bool, Vec<String>)> {
    if resolved_by_identity.is_empty() {
        return Ok((0, false, Vec::new()));
    }
    let outcome =
        reconcile_referencing_realities_txn(paths, resolved_by_identity, skip_reality, txn, ui)?;
    Ok((
        outcome.refreshed_workspaces,
        outcome.refreshed_global,
        outcome.collisions,
    ))
}

fn guard_workspace_projection(
    paths: &XdgPaths,
    reality: &RealityManifest,
    workspace: &Path,
    targets: &[AgentTarget],
    previous_binding: Option<&crate::domain::WorkspaceBinding>,
    txn: &StoreTxn,
) -> Result<()> {
    let desired = compute_desired_entries(paths, reality, targets);
    let rendered = compute_desired_rendered_files(
        paths,
        reality,
        targets,
        ProjectionScope::Workspace,
        workspace,
    )?;
    let mut rels: BTreeSet<String> = desired.iter().map(|entry| entry.rel_path.clone()).collect();
    rels.extend(rendered.iter().map(|file| file.rel_path.clone()));
    if let Some(previous) = previous_binding {
        rels.extend(previous.projected_paths.iter().cloned());
    }
    for rel in rels {
        txn.guard_path(&workspace.join(rel))?;
    }
    if let Some(exclude) = find_git_info_exclude(workspace) {
        txn.guard_path(&exclude)?;
    }
    Ok(())
}

fn guard_global_projection(
    paths: &XdgPaths,
    reality: &RealityManifest,
    targets: &[AgentTarget],
    previous_binding: Option<&crate::domain::GlobalBinding>,
    txn: &StoreTxn,
) -> Result<()> {
    let desired = compute_desired_entries(paths, reality, targets);
    let rendered = compute_desired_rendered_files(
        paths,
        reality,
        targets,
        ProjectionScope::Global,
        &paths.home_dir,
    )?;
    let mut rels: BTreeSet<String> = desired.iter().map(|entry| entry.rel_path.clone()).collect();
    rels.extend(rendered.iter().map(|file| file.rel_path.clone()));
    if let Some(previous) = previous_binding {
        rels.extend(previous.projected_paths.iter().cloned());
    }
    for rel in rels {
        txn.guard_path(&paths.home_dir.join(rel))?;
    }
    Ok(())
}

/// Guard a workspace projection and bindings file into a transaction before a shift.
pub(crate) fn guard_shift_workspace(
    paths: &XdgPaths,
    reality: &RealityManifest,
    workspace: &Path,
    targets: &[AgentTarget],
    previous_binding: Option<&crate::domain::WorkspaceBinding>,
    txn: &StoreTxn,
) -> Result<()> {
    txn.guard_path(&paths.bindings_file())?;
    guard_workspace_projection(paths, reality, workspace, targets, previous_binding, txn)
}

/// Guard the Global Scope projection and bindings file into a transaction before a shift.
pub(crate) fn guard_shift_global(
    paths: &XdgPaths,
    reality: &RealityManifest,
    targets: &[AgentTarget],
    previous_binding: Option<&crate::domain::GlobalBinding>,
    txn: &StoreTxn,
) -> Result<()> {
    txn.guard_path(&paths.bindings_file())?;
    guard_global_projection(paths, reality, targets, previous_binding, txn)
}

/// Reconcile all bound Workspace and Global Scope projections for one Reality inside a
/// transaction, guarding every touched projection path first.
pub(crate) fn reconcile_reality_projections_txn<U: Ui>(
    paths: &XdgPaths,
    reality_name: &str,
    txn: &StoreTxn,
    ui: &U,
) -> Result<(usize, bool, Vec<String>)> {
    let reality = RealityManifest::load(paths, reality_name)?;
    let state = BindingsState::load(paths)?;
    txn.guard_path(&paths.bindings_file())?;
    for (root, binding) in &state.workspaces {
        if binding.reality == reality_name && root.exists() {
            guard_workspace_projection(
                paths,
                &reality,
                root,
                &binding.targets,
                Some(binding),
                txn,
            )?;
        }
    }
    if let Some(global) = &state.global {
        if global.reality == reality_name {
            guard_global_projection(paths, &reality, &global.targets, Some(global), txn)?;
        }
    }
    let reports = reconcile_all_bound_workspaces(paths, reality_name)?;
    let mut collisions = Vec::new();
    for (root, report) in &reports {
        for collision in &report.collisions {
            let label = format!(
                "{}: {}: {}",
                root.display(),
                collision.rel_path,
                collision.reason
            );
            ui.warn(&format!(
                "{}: skipped '{}' ({})",
                root.display(),
                collision.rel_path,
                collision.reason
            ));
            collisions.push(label);
        }
    }
    let global = crate::global::reconcile_global_projection(paths, reality_name)?;
    for collision in &global.collisions {
        ui.warn(&format!("Global Scope: skipped {collision}"));
        collisions.push(format!("Global Scope: {collision}"));
    }
    Ok((reports.len(), global.refreshed, collisions))
}

/// Status/provenance summary for the Sources declared in a Reality manifest.
#[derive(Debug, Clone, Serialize, Default)]
pub struct SourceComponentCountsJson {
    pub skills: usize,
    pub rules: usize,
    pub subagents: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceStatusJson {
    pub id: String,
    pub source_id: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugin_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub component_filter: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<String>,
    pub component_counts: SourceComponentCountsJson,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_hash: Option<String>,
    pub status: String,
    pub cached: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<String>,
}

pub fn manifest_source_statuses(
    paths: &XdgPaths,
    manifest: &RealityManifest,
) -> Vec<SourceStatusJson> {
    let registry = load_registry(paths).unwrap_or_default();
    manifest
        .sources
        .iter()
        .map(|declaration| {
            let descriptor = declaration.descriptor();
            let identity = descriptor.identity();
            let source_id = declaration.id();
            let skills: Vec<String> = manifest
                .skills
                .iter()
                .filter(|skill| match &skill.source {
                    SkillSource::Source { source, .. } => source == source_id,
                    _ => false,
                })
                .map(|skill| skill.name.clone())
                .collect();
            let rules: Vec<String> = manifest
                .rules
                .iter()
                .filter(|rule| match &rule.source {
                    RuleSource::Source { source, .. } => source == source_id,
                    _ => false,
                })
                .map(|rule| rule.slug.clone())
                .collect();
            let subagents: Vec<String> = manifest
                .subagents
                .iter()
                .filter(|subagent| match &subagent.source {
                    SubagentSource::Source { source, .. } => source == source_id,
                    _ => false,
                })
                .map(|subagent| subagent.name.clone())
                .collect();
            let counts = SourceComponentCountsJson {
                skills: skills.len(),
                rules: rules.len(),
                subagents: subagents.len(),
                total: skills.len() + rules.len() + subagents.len(),
            };
            let (
                kind,
                plugin_name,
                url,
                path,
                git_ref,
                subpath,
                provider,
                locator,
                component_filter,
            ) = match &descriptor {
                SourceDescriptor::Git(fields) => (
                    "git".to_string(),
                    None,
                    Some(fields.url.clone()),
                    None,
                    fields.git_ref.clone(),
                    fields.subpath.clone(),
                    None,
                    None,
                    fields.components.clone(),
                ),
                SourceDescriptor::Provider(fields) => (
                    "provider".to_string(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(fields.provider.clone()),
                    Some(fields.locator.clone()),
                    Vec::new(),
                ),
                SourceDescriptor::Plugin(fields) => {
                    let snapshot_name = latest_snapshot_plugin_metadata(paths, &descriptor)
                        .and_then(|(name, _)| name);
                    let display =
                        crate::plugin::plugin_display_name(&descriptor, snapshot_name.as_deref());
                    (
                        "plugin".to_string(),
                        Some(display),
                        fields.url.clone(),
                        fields.path.clone(),
                        fields.git_ref.clone(),
                        fields.subpath.clone(),
                        None,
                        None,
                        fields.components.clone(),
                    )
                }
            };
            match registry.find(&descriptor) {
                Some(entry) => {
                    let cached =
                        snapshot_cache_exists(paths, &descriptor, &entry.latest.snapshot_hash);
                    SourceStatusJson {
                        id: source_id.to_string(),
                        source_id: identity,
                        kind,
                        plugin_name,
                        url,
                        path,
                        git_ref,
                        subpath,
                        provider,
                        locator,
                        component_filter,
                        skills,
                        rules,
                        subagents,
                        component_counts: counts,
                        revision: Some(entry.latest.revision.clone()),
                        snapshot_hash: Some(entry.latest.snapshot_hash.clone()),
                        status: entry.latest.status.as_str().to_string(),
                        cached,
                        warning: entry.latest.warning.clone(),
                        resolved_at: entry.latest.resolved_at.clone(),
                    }
                }
                None => SourceStatusJson {
                    id: source_id.to_string(),
                    source_id: identity,
                    kind,
                    plugin_name,
                    url,
                    path,
                    git_ref,
                    subpath,
                    provider,
                    locator,
                    component_filter,
                    skills,
                    rules,
                    subagents,
                    component_counts: counts,
                    revision: None,
                    snapshot_hash: None,
                    status: "not-cached".to_string(),
                    cached: false,
                    warning: None,
                    resolved_at: None,
                },
            }
        })
        .collect()
}

/// Lightweight lookup of a cached snapshot's plugin manifest metadata without re-hashing
/// every component store entry (used for display names in status/list/remove).
pub fn latest_snapshot_plugin_metadata(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
) -> Option<(Option<String>, Option<String>)> {
    let registry = load_registry(paths).ok()?;
    let entry = registry.find(descriptor)?;
    let path = snapshot_file_path(paths, descriptor, &entry.latest.snapshot_hash);
    let raw = fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let name = value
        .get("plugin_name")
        .and_then(|value| value.as_str())
        .map(ToString::to_string);
    let description = value
        .get("plugin_description")
        .and_then(|value| value.as_str())
        .map(ToString::to_string);
    Some((name, description))
}

/// Whether the immutable snapshot JSON for a Source revision exists in the shared cache.
pub fn snapshot_cache_exists(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
    snapshot_hash: &str,
) -> bool {
    snapshot_file_path(paths, descriptor, snapshot_hash).is_file()
}

pub fn source_descriptor_for_id(
    manifest: &RealityManifest,
    source_id: &str,
) -> Option<SourceDescriptor> {
    declaration_for_id(manifest, source_id).map(SourceDeclaration::descriptor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        RuleEntry, RuleSource, SkillEntry, SkillSource, SubagentEntry, SubagentSource,
    };
    use std::path::PathBuf;

    fn git_descriptor() -> SourceDescriptor {
        SourceDescriptor::git(
            "file:///tmp/example-source",
            Some("v2".to_string()),
            Some("plugin".to_string()),
            Vec::new(),
        )
    }

    #[test]
    fn source_snapshots_structurally_carry_skills_rules_and_subagents() {
        let descriptor = git_descriptor();
        let mut next = SourceSnapshot::new(descriptor.clone(), "rev-2".to_string());
        next.skills.push(SnapshotSkill {
            name: "demo-skill".to_string(),
            description: "Demo v2".to_string(),
            subpath: Some("plugin/skills/demo".to_string()),
            content_hash: "sha256:2222".to_string(),
            store_path: PathBuf::from("/store/skills/demo/2222"),
            provenance: None,
        });
        next.rules.push(SnapshotRule {
            slug: "models".to_string(),
            description: Some("Models v2".to_string()),
            subpath: Some("plugin/rules/models.md".to_string()),
            content_hash: "sha256:rule2".to_string(),
            store_path: PathBuf::from("/store/rules/models/rule2.md"),
        });
        next.subagents.push(SnapshotSubagent {
            name: "reviewer".to_string(),
            description: "Reviewer v2".to_string(),
            subpath: Some("plugin/agents/reviewer.md".to_string()),
            content_hash: "sha256:agent2".to_string(),
            store_path: PathBuf::from("/store/subagents/reviewer/agent2.md"),
        });
        let next = next.finalize().expect("finalize snapshot");
        assert_eq!(next.snapshot_hash, compute_snapshot_hash(&next).unwrap());

        let mut previous = SourceSnapshot::new(descriptor.clone(), "rev-1".to_string());
        previous.skills.push(SnapshotSkill {
            name: "demo-skill".to_string(),
            description: "Demo v1".to_string(),
            subpath: Some("plugin/skills/demo".to_string()),
            content_hash: "sha256:1111".to_string(),
            store_path: PathBuf::from("/store/skills/demo/1111"),
            provenance: None,
        });
        previous.rules.push(SnapshotRule {
            slug: "models".to_string(),
            description: Some("Models v1".to_string()),
            subpath: Some("plugin/rules/models.md".to_string()),
            content_hash: "sha256:rule1".to_string(),
            store_path: PathBuf::from("/store/rules/models/rule1.md"),
        });
        previous.subagents.push(SnapshotSubagent {
            name: "reviewer".to_string(),
            description: "Reviewer v1".to_string(),
            subpath: Some("plugin/agents/reviewer.md".to_string()),
            content_hash: "sha256:agent1".to_string(),
            store_path: PathBuf::from("/store/subagents/reviewer/agent1.md"),
        });
        let previous = previous.finalize().expect("finalize previous");

        let mut manifest = RealityManifest::new("demo".to_string(), None);
        manifest
            .sources
            .push(SourceDeclaration::from_descriptor(descriptor.clone()));
        let source_id = manifest.sources[0].id().to_string();
        manifest.skills.push(SkillEntry {
            name: "demo-skill".to_string(),
            description: Some("Demo v1".to_string()),
            source: SkillSource::Source {
                source: source_id.clone(),
                subpath: Some("plugin/skills/demo".to_string()),
                revision: "rev-1".to_string(),
                content_hash: "sha256:1111".to_string(),
            },
            resolved_path: Some(PathBuf::from("/store/skills/demo/1111")),
        });
        manifest.skills.push(SkillEntry {
            name: "manual-skill".to_string(),
            description: Some("Manual".to_string()),
            source: SkillSource::Manual {
                origin: PathBuf::from("/manual/skill"),
                content_hash: Some("sha256:manual".to_string()),
            },
            resolved_path: Some(PathBuf::from("/manual/skill")),
        });
        manifest.rules.push(RuleEntry {
            slug: "models".to_string(),
            description: Some("Models v1".to_string()),
            source: RuleSource::Source {
                source: source_id.clone(),
                subpath: Some("plugin/rules/models.md".to_string()),
                revision: "rev-1".to_string(),
                content_hash: "sha256:rule1".to_string(),
            },
            resolved_path: Some(PathBuf::from("/store/rules/models/rule1.md")),
        });
        manifest.subagents.push(SubagentEntry {
            name: "reviewer".to_string(),
            description: Some("Reviewer v1".to_string()),
            source: SubagentSource::Source {
                source: source_id.clone(),
                subpath: Some("plugin/agents/reviewer.md".to_string()),
                revision: "rev-1".to_string(),
                content_hash: "sha256:agent1".to_string(),
            },
            resolved_path: Some(PathBuf::from("/store/subagents/reviewer/agent1.md")),
        });

        let resolved = ResolvedSource {
            descriptor,
            snapshot: next,
            status: RefreshStatus::Ok,
            warning: None,
            reused_snapshot: true,
            latest_changed: true,
            previous_snapshot: Some(previous),
        };
        let mut by_id = BTreeMap::new();
        by_id.insert(source_id, &resolved);
        apply_source_updates(&mut manifest, &by_id).expect("apply source updates");

        assert_eq!(manifest.skills[0].description.as_deref(), Some("Demo v2"));
        assert_eq!(
            manifest.skills[0].resolved_path.as_deref(),
            Some(std::path::Path::new("/store/skills/demo/2222"))
        );
        assert!(matches!(
            &manifest.skills[0].source,
            SkillSource::Source { revision, content_hash, .. }
                if revision == "rev-2" && content_hash == "sha256:2222"
        ));
        assert_eq!(manifest.skills[1].description.as_deref(), Some("Manual"));
        assert!(matches!(
            &manifest.skills[1].source,
            SkillSource::Manual { .. }
        ));
        assert_eq!(manifest.rules[0].description.as_deref(), Some("Models v2"));
        assert!(matches!(
            &manifest.rules[0].source,
            RuleSource::Source { revision, content_hash, .. }
                if revision == "rev-2" && content_hash == "sha256:rule2"
        ));
        assert_eq!(
            manifest.subagents[0].description.as_deref(),
            Some("Reviewer v2")
        );
        assert!(matches!(
            &manifest.subagents[0].source,
            SubagentSource::Source { revision, content_hash, .. }
                if revision == "rev-2" && content_hash == "sha256:agent2"
        ));
    }
}
