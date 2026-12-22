use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::XdgPaths;

pub use crate::targets::AgentTarget;

/// Canonical user-facing label for the explicit machine-wide scope.
pub const GLOBAL_SCOPE_LABEL: &str = "Global Scope";

/// Stable machine-readable scope identifier for JSON output.
pub const GLOBAL_SCOPE_JSON_ID: &str = "global_scope";

#[derive(Debug, Error)]
pub enum DomainError {
    #[error("invalid reality name '{name}': {reason}")]
    InvalidRealityName { name: String, reason: String },

    #[error("reality '{0}' already exists")]
    RealityAlreadyExists(String),

    #[error("reality '{0}' does not exist")]
    RealityNotFound(String),

    #[error(
        "cannot remove reality '{reality}': still bound to {count} living workspace(s):\n{list}\nUse `rlt remove {reality} --force` to unbind and unproject them first."
    )]
    RealityStillBound {
        reality: String,
        count: usize,
        list: String,
    },

    #[error(
        "cannot remove reality '{reality}': it is the Global Scope's Current Reality.\nUse `rlt off --global` to clear the Global Scope first, or `rlt remove {reality} --force` to unproject and clear it before deleting."
    )]
    RealityStillBoundInGlobalScope { reality: String },

    #[error(
        "cannot remove reality '{reality}': still bound to {count} living workspace(s):\n{list}\nIt is also the Global Scope's Current Reality.\nUse `rlt remove {reality} --force` to unbind the workspaces and clear the Global Scope before deleting, or `rlt off --global` first."
    )]
    RealityStillBoundWithGlobalScope {
        reality: String,
        count: usize,
        list: String,
    },
}

/// Validate a Reality name.
///
/// Names must be non-empty, <= 64 chars, start with an ASCII alphanumeric character,
/// and contain only ASCII letters, digits, hyphens (`-`), or underscores (`_`).
pub fn validate_reality_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(DomainError::InvalidRealityName {
            name: name.to_string(),
            reason: "name cannot be empty".to_string(),
        }
        .into());
    }
    if name.len() > 64 {
        return Err(DomainError::InvalidRealityName {
            name: name.to_string(),
            reason: "name must be 64 characters or fewer".to_string(),
        }
        .into());
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_alphanumeric() {
        return Err(DomainError::InvalidRealityName {
            name: name.to_string(),
            reason: "must start with an ASCII letter or digit".to_string(),
        }
        .into());
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(DomainError::InvalidRealityName {
            name: name.to_string(),
            reason: "only ASCII letters, digits, '-', and '_' are allowed".to_string(),
        }
        .into());
    }
    Ok(())
}

/// Declarative TOML manifest for a closed, self-contained Reality (ADR-0002).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealityManifest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceDeclaration>,
    #[serde(default)]
    pub skills: Vec<SkillEntry>,
    #[serde(default)]
    pub rules: Vec<RuleEntry>,
    #[serde(default)]
    pub subagents: Vec<SubagentEntry>,
}

impl RealityManifest {
    pub fn new(name: String, description: Option<String>) -> Self {
        Self {
            name,
            description,
            created_at: utc_now_rfc3339(),
            sources: Vec::new(),
            skills: Vec::new(),
            rules: Vec::new(),
            subagents: Vec::new(),
        }
    }

    pub fn load(paths: &XdgPaths, name: &str) -> Result<Self> {
        let file = paths.reality_manifest_file(name);
        if !file.exists() {
            return Err(DomainError::RealityNotFound(name.to_string()).into());
        }
        let raw = fs::read_to_string(&file)
            .with_context(|| format!("failed to read manifest {}", file.display()))?;
        toml::from_str(&raw).with_context(|| format!("failed to parse manifest {}", file.display()))
    }

    pub fn save(&self, paths: &XdgPaths) -> Result<()> {
        let file = paths.reality_manifest_file(&self.name);
        let raw = self.to_toml_string()?;
        write_atomic(&file, raw.as_bytes())
    }

    pub fn to_toml_string(&self) -> Result<String> {
        let mut raw = toml::to_string_pretty(self).context("failed to serialize manifest")?;
        if !raw.ends_with('\n') {
            raw.push('\n');
        }
        Ok(raw)
    }

    pub fn list_names(paths: &XdgPaths) -> Result<Vec<String>> {
        let dir = paths.realities_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut names = Vec::new();
        for entry in fs::read_dir(&dir)
            .with_context(|| format!("failed to read realities dir {}", dir.display()))?
        {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() && path.join("reality.toml").exists() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    names.push(name.to_string());
                }
            }
        }
        names.sort();
        Ok(names)
    }

    pub fn load_all(paths: &XdgPaths) -> Result<Vec<Self>> {
        let mut realities = Vec::new();
        for name in Self::list_names(paths)? {
            realities.push(Self::load(paths, &name)?);
        }
        Ok(realities)
    }

    /// Remove Source declarations no longer referenced by any content entry in this Reality.
    pub fn prune_unused_sources(&mut self) {
        let mut used = std::collections::BTreeSet::new();
        for skill in &self.skills {
            if let SkillSource::Source { source, .. } = &skill.source {
                used.insert(source.clone());
            }
        }
        for rule in &self.rules {
            if let RuleSource::Source { source, .. } = &rule.source {
                used.insert(source.clone());
            }
        }
        for subagent in &self.subagents {
            if let SubagentSource::Source { source, .. } = &subagent.source {
                used.insert(source.clone());
            }
        }
        self.sources
            .retain(|declaration| used.contains(declaration.id()));
    }

    pub fn create_empty(paths: &XdgPaths, name: &str, description: Option<String>) -> Result<Self> {
        validate_reality_name(name)?;
        paths.ensure_dirs()?;
        let reality_dir = paths.reality_dir(name);
        if reality_dir.join("reality.toml").exists() {
            return Err(DomainError::RealityAlreadyExists(name.to_string()).into());
        }
        let manifest = Self::new(name.to_string(), description);
        manifest.save(paths)?;
        Ok(manifest)
    }
}

/// Provider-neutral provenance/metadata snapshot for a provider-sourced Skill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProvenance {
    pub provider: String,
    pub locator: String,
    pub content_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default)]
    pub verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_audit_verdict: Option<String>,
    #[serde(default)]
    pub security_flags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
}

impl ProviderProvenance {
    /// Non-empty, trimmed capability/security flags, ignoring blank placeholders.
    pub fn effective_security_flags(&self) -> Vec<&str> {
        self.security_flags
            .iter()
            .map(|flag| flag.trim())
            .filter(|flag| !flag.is_empty())
            .collect()
    }

    /// A provider package is risky when it declares any non-empty capability/security flag or
    /// its audit verdict is not exactly `pass` (including missing/unknown verdicts).
    pub fn is_risky(&self) -> bool {
        !self.effective_security_flags().is_empty()
            || self.ai_audit_verdict.as_deref() != Some("pass")
    }

    /// Human-readable summary of why this provider package is considered risky.
    pub fn risk_summary(&self) -> String {
        let mut parts = Vec::new();
        match self.ai_audit_verdict.as_deref() {
            Some("pass") => {}
            Some(verdict) => parts.push(format!("audit verdict '{verdict}'")),
            None => parts.push("missing audit verdict".to_string()),
        }
        let flags = self.effective_security_flags();
        if !flags.is_empty() {
            parts.push(format!("security flags: {}", flags.join(", ")));
        }
        if parts.is_empty() {
            "unknown risk".to_string()
        } else {
            parts.join("; ")
        }
    }
}

/// Shared locator fields for a Git-backed Source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GitSourceFields {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<String>,
}

impl GitSourceFields {
    pub fn new(
        url: impl Into<String>,
        git_ref: Option<String>,
        subpath: Option<String>,
        components: Vec<String>,
    ) -> Self {
        Self {
            url: url.into(),
            git_ref,
            subpath,
            components,
        }
    }

    pub fn identity(&self) -> String {
        let mut identity = format!("git:{}", self.url.trim());
        append_identity_suffixes(
            &mut identity,
            &self.git_ref,
            &self.subpath,
            &self.components,
        );
        identity
    }
}

/// Shared locator fields for a Skill Provider Source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProviderSourceFields {
    pub provider: String,
    pub locator: String,
}

impl ProviderSourceFields {
    pub fn new(provider: impl Into<String>, locator: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            locator: locator.into(),
        }
    }

    pub fn identity(&self) -> String {
        format!("provider:{}:{}", self.provider.trim(), self.locator.trim())
    }
}

/// Shared locator fields for a Plugin Source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PluginSourceFields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<String>,
}

impl PluginSourceFields {
    pub fn new(
        url: Option<String>,
        path: Option<String>,
        git_ref: Option<String>,
        subpath: Option<String>,
        components: Vec<String>,
    ) -> Self {
        Self {
            url,
            path,
            git_ref,
            subpath,
            components,
        }
    }

    pub fn identity(&self) -> String {
        let mut identity = match (self.url.as_deref(), self.path.as_deref()) {
            (Some(url), _) => format!("plugin:git:{}", url.trim()),
            (_, Some(path)) => format!("plugin:path:{}", path.trim()),
            _ => "plugin:invalid".to_string(),
        };
        append_identity_suffixes(
            &mut identity,
            &self.git_ref,
            &self.subpath,
            &self.components,
        );
        identity
    }
}

fn append_identity_suffixes(
    identity: &mut String,
    git_ref: &Option<String>,
    subpath: &Option<String>,
    components: &[String],
) {
    if let Some(git_ref) = git_ref.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        identity.push('#');
        identity.push_str(git_ref);
    }
    if let Some(subpath) = subpath.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        identity.push_str("//");
        identity.push_str(subpath);
    }
    if !components.is_empty() {
        let mut sorted = components.to_vec();
        sorted.sort();
        sorted.dedup();
        identity.push('@');
        identity.push_str(&sorted.join(","));
    }
}

/// Identity descriptor for an external content Source.
///
/// A Source is shared across Realities. Its identity is derived from its canonical
/// locator fields (Git URL/ref/subpath/component filter, Skill Provider id+locator, or
/// Plugin Source locator) so that refreshing one Reality reconciles every Reality
/// referencing the same Source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SourceDescriptor {
    Git(GitSourceFields),
    Provider(ProviderSourceFields),
    Plugin(PluginSourceFields),
}

impl SourceDescriptor {
    pub fn git(
        url: impl Into<String>,
        git_ref: Option<String>,
        subpath: Option<String>,
        components: Vec<String>,
    ) -> Self {
        Self::Git(GitSourceFields::new(url, git_ref, subpath, components))
    }

    pub fn provider(provider: impl Into<String>, locator: impl Into<String>) -> Self {
        Self::Provider(ProviderSourceFields::new(provider, locator))
    }

    pub fn plugin(
        url: Option<String>,
        path: Option<String>,
        git_ref: Option<String>,
        subpath: Option<String>,
        components: Vec<String>,
    ) -> Self {
        Self::Plugin(PluginSourceFields::new(
            url, path, git_ref, subpath, components,
        ))
    }

    /// Deterministic human-readable identity string for this Source.
    pub fn identity(&self) -> String {
        match self {
            SourceDescriptor::Git(fields) => fields.identity(),
            SourceDescriptor::Provider(fields) => fields.identity(),
            SourceDescriptor::Plugin(fields) => fields.identity(),
        }
    }

    pub fn is_plugin(&self) -> bool {
        matches!(self, SourceDescriptor::Plugin(_))
    }
}

/// Portable/internal declaration of an external Source inside a Reality Manifest.
///
/// The `id` is referenced by content entries; the remaining fields identify the Source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SourceDeclaration {
    Git {
        id: String,
        #[serde(flatten)]
        fields: GitSourceFields,
    },
    Provider {
        id: String,
        #[serde(flatten)]
        fields: ProviderSourceFields,
    },
    Plugin {
        id: String,
        #[serde(flatten)]
        fields: PluginSourceFields,
    },
}

impl SourceDeclaration {
    pub fn id(&self) -> &str {
        match self {
            SourceDeclaration::Git { id, .. }
            | SourceDeclaration::Provider { id, .. }
            | SourceDeclaration::Plugin { id, .. } => id,
        }
    }

    pub fn descriptor(&self) -> SourceDescriptor {
        match self {
            SourceDeclaration::Git { fields, .. } => SourceDescriptor::Git(fields.clone()),
            SourceDeclaration::Provider { fields, .. } => {
                SourceDescriptor::Provider(fields.clone())
            }
            SourceDeclaration::Plugin { fields, .. } => SourceDescriptor::Plugin(fields.clone()),
        }
    }

    pub fn fields(&self) -> SourceFieldsRef<'_> {
        match self {
            SourceDeclaration::Git { fields, .. } => SourceFieldsRef::Git(fields),
            SourceDeclaration::Provider { fields, .. } => SourceFieldsRef::Provider(fields),
            SourceDeclaration::Plugin { fields, .. } => SourceFieldsRef::Plugin(fields),
        }
    }

    /// Build a declaration whose id is the deterministic descriptor identity.
    pub fn from_descriptor(descriptor: SourceDescriptor) -> Self {
        let id = descriptor.identity();
        Self::from_id_and_descriptor(id, descriptor)
    }

    pub fn with_descriptor(&self, descriptor: SourceDescriptor) -> Self {
        Self::from_id_and_descriptor(self.id().to_string(), descriptor)
    }

    pub fn with_id(self, id: impl Into<String>) -> Self {
        let id = id.into();
        match self {
            SourceDeclaration::Git { fields, .. } => SourceDeclaration::Git { id, fields },
            SourceDeclaration::Provider { fields, .. } => {
                SourceDeclaration::Provider { id, fields }
            }
            SourceDeclaration::Plugin { fields, .. } => SourceDeclaration::Plugin { id, fields },
        }
    }

    fn from_id_and_descriptor(id: String, descriptor: SourceDescriptor) -> Self {
        match descriptor {
            SourceDescriptor::Git(fields) => SourceDeclaration::Git { id, fields },
            SourceDescriptor::Provider(fields) => SourceDeclaration::Provider { id, fields },
            SourceDescriptor::Plugin(fields) => SourceDeclaration::Plugin { id, fields },
        }
    }
}

/// Borrowed shared locator fields for a Source declaration.
pub enum SourceFieldsRef<'a> {
    Git(&'a GitSourceFields),
    Provider(&'a ProviderSourceFields),
    Plugin(&'a PluginSourceFields),
}

/// Lifecycle/source descriptor for a managed content entry (Skill, Rule, or Subagent).
///
/// Manual and editable entries are user-owned and never auto-updated. `Source`
/// entries are immutable snapshots managed by a shared external Source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ContentSource {
    Manual {
        origin: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_hash: Option<String>,
    },
    Editable {
        path: PathBuf,
    },
    Source {
        source: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subpath: Option<String>,
        revision: String,
        content_hash: String,
    },
}

/// Backwards-compatible type aliases for the shared content-source model.
pub type SkillSource = ContentSource;
pub type RuleSource = ContentSource;
pub type SubagentSource = ContentSource;

impl ContentSource {
    pub fn lifecycle(&self) -> ContentLifecycle {
        match self {
            ContentSource::Manual { .. } | ContentSource::Editable { .. } => {
                ContentLifecycle::Manual
            }
            ContentSource::Source { .. } => ContentLifecycle::External,
        }
    }

    /// Short source-kind label used in `list` output and provenance.
    pub fn kind_label(&self) -> &'static str {
        match self {
            ContentSource::Manual { .. } => "manual",
            ContentSource::Editable { .. } => "editable",
            ContentSource::Source { .. } => "source",
        }
    }

    /// Source label used in collision error messages.
    pub fn conflict_label(&self) -> &'static str {
        match self {
            ContentSource::Manual { .. } => "manual",
            ContentSource::Editable { .. } => "editable",
            ContentSource::Source { .. } => "another source",
        }
    }

    /// `(source_kind, source_path, content_hash)` summary used by packages/status output.
    pub fn describe(&self) -> (String, Option<String>, Option<String>) {
        match self {
            ContentSource::Manual {
                origin,
                content_hash,
            } => (
                "manual".to_string(),
                Some(origin.display().to_string()),
                content_hash.clone(),
            ),
            ContentSource::Editable { path } => (
                "editable".to_string(),
                Some(path.display().to_string()),
                None,
            ),
            ContentSource::Source {
                source,
                content_hash,
                ..
            } => (
                "source".to_string(),
                Some(source.clone()),
                Some(content_hash.clone()),
            ),
        }
    }

    /// Like [`describe`](Self::describe), but external entries surface their revision.
    pub fn describe_with_revision(&self) -> (String, Option<String>, Option<String>) {
        match self {
            ContentSource::Source {
                revision,
                content_hash,
                ..
            } => (
                "source".to_string(),
                Some(revision.clone()),
                Some(content_hash.clone()),
            ),
            other => other.describe(),
        }
    }

    pub fn source_id(&self) -> Option<&str> {
        match self {
            ContentSource::Source { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Coarse content type used by shared helpers and status output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ContentKind {
    Skill,
    Rule,
    Subagent,
}

impl ContentKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ContentKind::Skill => "skill",
            ContentKind::Rule => "rule",
            ContentKind::Subagent => "subagent",
        }
    }

    pub fn noun(&self) -> &'static str {
        self.as_str()
    }
}

/// Shared accessors implemented by every Reality content entry.
pub trait ContentEntry {
    fn content_kind(&self) -> ContentKind;
    fn content_name(&self) -> &str;
    fn content_description(&self) -> Option<&str>;
    fn set_content_description(&mut self, description: Option<String>);
    fn content_source(&self) -> &ContentSource;
    fn content_source_mut(&mut self) -> &mut ContentSource;
    fn content_resolved_path(&self) -> Option<&PathBuf>;
    fn set_content_resolved_path(&mut self, path: Option<PathBuf>);
}

/// Explicit content lifecycle classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContentLifecycle {
    Manual,
    External,
}

impl ContentLifecycle {
    pub fn as_str(&self) -> &'static str {
        match self {
            ContentLifecycle::Manual => "manual",
            ContentLifecycle::External => "external",
        }
    }
}

/// Installed Skill entry in a Reality manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub source: SkillSource,
    /// Optional resolved filesystem path (used when materialized in store/reality).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_path: Option<PathBuf>,
}

/// Installed Rule entry in a Reality manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleEntry {
    pub slug: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub source: RuleSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_path: Option<PathBuf>,
}

/// Installed Subagent entry in a Reality manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub source: SubagentSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_path: Option<PathBuf>,
}

impl ContentEntry for SkillEntry {
    fn content_kind(&self) -> ContentKind {
        ContentKind::Skill
    }

    fn content_name(&self) -> &str {
        &self.name
    }

    fn content_description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    fn set_content_description(&mut self, description: Option<String>) {
        self.description = description;
    }

    fn content_source(&self) -> &ContentSource {
        &self.source
    }

    fn content_source_mut(&mut self) -> &mut ContentSource {
        &mut self.source
    }

    fn content_resolved_path(&self) -> Option<&PathBuf> {
        self.resolved_path.as_ref()
    }

    fn set_content_resolved_path(&mut self, path: Option<PathBuf>) {
        self.resolved_path = path;
    }
}

impl ContentEntry for RuleEntry {
    fn content_kind(&self) -> ContentKind {
        ContentKind::Rule
    }

    fn content_name(&self) -> &str {
        &self.slug
    }

    fn content_description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    fn set_content_description(&mut self, description: Option<String>) {
        self.description = description;
    }

    fn content_source(&self) -> &ContentSource {
        &self.source
    }

    fn content_source_mut(&mut self) -> &mut ContentSource {
        &mut self.source
    }

    fn content_resolved_path(&self) -> Option<&PathBuf> {
        self.resolved_path.as_ref()
    }

    fn set_content_resolved_path(&mut self, path: Option<PathBuf>) {
        self.resolved_path = path;
    }
}

impl ContentEntry for SubagentEntry {
    fn content_kind(&self) -> ContentKind {
        ContentKind::Subagent
    }

    fn content_name(&self) -> &str {
        &self.name
    }

    fn content_description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    fn set_content_description(&mut self, description: Option<String>) {
        self.description = description;
    }

    fn content_source(&self) -> &ContentSource {
        &self.source
    }

    fn content_source_mut(&mut self) -> &mut ContentSource {
        &mut self.source
    }

    fn content_resolved_path(&self) -> Option<&PathBuf> {
        self.resolved_path.as_ref()
    }

    fn set_content_resolved_path(&mut self, path: Option<PathBuf>) {
        self.resolved_path = path;
    }
}

/// Central bindings state mapping canonical workspace root paths to active bindings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindingsState {
    #[serde(default)]
    pub workspaces: BTreeMap<PathBuf, WorkspaceBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global: Option<GlobalBinding>,
}

/// Active binding between a workspace directory and a Reality.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceBinding {
    pub reality: String,
    pub targets: Vec<AgentTarget>,
    #[serde(default)]
    pub projected_paths: Vec<String>,
    #[serde(default)]
    pub collisions: Vec<String>,
}

/// Optional explicit machine-global scope binding (`rlt shift <reality> --global`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalBinding {
    pub reality: String,
    pub targets: Vec<AgentTarget>,
    #[serde(default)]
    pub projected_paths: Vec<String>,
    #[serde(default)]
    pub collisions: Vec<String>,
}

impl BindingsState {
    pub fn load(paths: &XdgPaths) -> Result<Self> {
        let file = paths.bindings_file();
        if !file.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(&file)
            .with_context(|| format!("failed to read bindings state {}", file.display()))?;
        toml::from_str(&raw)
            .with_context(|| format!("failed to parse bindings state {}", file.display()))
    }

    pub fn save(&self, paths: &XdgPaths) -> Result<()> {
        let file = paths.bindings_file();
        let raw = toml::to_string_pretty(self).context("failed to serialize bindings state")?;
        write_atomic(&file, raw.as_bytes())
    }

    /// Return all living (currently existing on disk) workspace roots bound to `reality`.
    pub fn living_workspaces_for(&self, reality: &str) -> Vec<PathBuf> {
        self.workspaces
            .iter()
            .filter(|(path, binding)| binding.reality == reality && path.exists())
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// Count living workspaces bound to `reality`.
    pub fn living_count_for(&self, reality: &str) -> usize {
        self.living_workspaces_for(reality).len()
    }

    /// Remove bindings whose workspace directory no longer exists on disk.
    /// Returns the sorted list of pruned workspace root paths.
    pub fn prune_orphans(&mut self) -> Vec<PathBuf> {
        let orphans: Vec<PathBuf> = self
            .workspaces
            .keys()
            .filter(|path| !path.exists())
            .cloned()
            .collect();
        for path in &orphans {
            self.workspaces.remove(path);
        }
        orphans
    }

    /// Find the binding whose workspace root is `dir` or an ancestor of `dir`.
    /// Returns the deepest matching workspace root and its binding.
    pub fn find_for_dir<'a>(&'a self, dir: &Path) -> Option<(&'a PathBuf, &'a WorkspaceBinding)> {
        self.workspaces
            .iter()
            .filter(|(root, _)| dir == root.as_path() || dir.starts_with(root.as_path()))
            .max_by_key(|(root, _)| root.components().count())
    }
}

/// Selector for the Reality targeted by a content command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealityTarget {
    /// The current Workspace's Current Reality.
    Workspace,
    /// The Global Scope's Current Reality.
    Global,
    /// An explicit Reality name, independent of either scope.
    Explicit(String),
}

impl RealityTarget {
    /// Convert the mutually exclusive `--reality` / `--global` CLI flags into a selector.
    pub fn from_cli(reality: Option<String>, global: bool) -> Self {
        match (reality, global) {
            (Some(name), _) => Self::Explicit(name),
            (None, true) => Self::Global,
            (None, false) => Self::Workspace,
        }
    }
}

/// Resolve the target Reality name for a content command from its [`RealityTarget`]
/// selector, validating that the selected Reality manifest exists.
pub fn resolve_target_reality(
    paths: &XdgPaths,
    cwd: &Path,
    target: &RealityTarget,
) -> Result<String> {
    match target {
        // Explicit overrides are Workspace-independent and work from any directory.
        RealityTarget::Explicit(name) => {
            let _ = RealityManifest::load(paths, name)?;
            Ok(name.clone())
        }
        RealityTarget::Global => {
            let state = BindingsState::load(paths)?;
            if let Some(binding) = state.global {
                let _ = RealityManifest::load(paths, &binding.reality)?;
                return Ok(binding.reality);
            }
            bail!(
                "no Current Reality is active in the Global Scope; run `rlt shift <reality> --global` to set the Global Scope Current Reality"
            );
        }
        RealityTarget::Workspace => {
            let canonical = canonicalize_workspace(cwd)?;
            let state = BindingsState::load(paths)?;
            if let Some((_, binding)) = state.find_for_dir(&canonical) {
                let _ = RealityManifest::load(paths, &binding.reality)?;
                return Ok(binding.reality.clone());
            }
            bail!(
                "no Current Reality is active in current Workspace '{}'; run `rlt shift <reality>` to set the Current Reality or pass --reality <reality>",
                canonical.display()
            );
        }
    }
}

/// Canonicalize a workspace directory path for binding keys.
pub fn canonicalize_workspace(dir: &Path) -> Result<PathBuf> {
    if !dir.exists() {
        bail!("workspace directory does not exist: {}", dir.display());
    }
    dir.canonicalize()
        .with_context(|| format!("failed to canonicalize workspace path {}", dir.display()))
}

/// Write bytes to `path` atomically using a sibling temporary file and rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .with_context(|| format!("path has no parent directory: {}", path.display()))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create parent directory {}", parent.display()))?;

    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{pid}.{nanos}"));

    let mut file = fs::File::create(&tmp_path)
        .with_context(|| format!("failed to create temp file {}", tmp_path.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("failed to write temp file {}", tmp_path.display()))?;
    file.sync_all()
        .with_context(|| format!("failed to sync temp file {}", tmp_path.display()))?;
    drop(file);

    fs::rename(&tmp_path, path).with_context(|| {
        let _ = fs::remove_file(&tmp_path);
        format!(
            "failed to rename {} to {}",
            tmp_path.display(),
            path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{ContentHash, ProviderProvenance};

    fn provenance(flags: &[&str], verdict: Option<&str>) -> ProviderProvenance {
        ProviderProvenance {
            provider: "skillmd".to_string(),
            locator: "acme/skill".to_string(),
            content_hash: ContentHash::prefixed_hex(&"0".repeat(64)),
            license: Some("MIT".to_string()),
            verified: true,
            ai_audit_verdict: verdict.map(ToString::to_string),
            security_flags: flags.iter().map(ToString::to_string).collect(),
            source_repo: None,
            commit_sha: None,
            dependencies: Vec::new(),
        }
    }

    #[test]
    fn content_hash_formats_strips_prefix_shortens_and_validates_components() {
        let hex = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let prefixed = ContentHash::prefixed_hex(hex);
        assert_eq!(prefixed, format!("sha256:{hex}"));
        let hash = ContentHash::new(&prefixed);
        assert!(hash.is_prefixed());
        assert_eq!(hash.hex(), hex);
        assert_eq!(hash.path_component(), hex);
        assert_eq!(hash.short(), "sha256:0123456789ab");
        let bare = ContentHash::new("abcdef1234567890");
        assert!(!bare.is_prefixed());
        assert_eq!(bare.hex(), "abcdef1234567890");
        assert_eq!(bare.short(), "abcdef123456");
    }

    #[test]
    fn blank_security_flags_do_not_make_provider_provenance_risky() {
        let safe = provenance(&["", "   "], Some("pass"));
        assert!(!safe.is_risky());
        assert_eq!(safe.risk_summary(), "unknown risk");
        assert_eq!(
            provenance(&["reads_secrets"], Some("pass")).is_risky(),
            true
        );
        assert_eq!(provenance(&[], Some("caution")).is_risky(), true);
        assert_eq!(provenance(&[], None).is_risky(), true);
    }
}

/// Canonical content-hash prefix.
pub const CONTENT_HASH_PREFIX: &str = "sha256:";

/// Borrowed helper for canonical content hashes and revisions.
///
/// Content hashes are stored as `sha256:<hex>` strings, while store paths use the bare
/// hex component and human output shortens the hex while preserving the prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentHash<'a> {
    raw: &'a str,
}

impl<'a> ContentHash<'a> {
    pub fn new(raw: &'a str) -> Self {
        Self { raw }
    }

    pub fn as_str(&self) -> &'a str {
        self.raw
    }

    pub fn is_prefixed(&self) -> bool {
        self.raw.starts_with(CONTENT_HASH_PREFIX)
    }

    /// Bare hex/value component with an optional `sha256:` prefix removed.
    pub fn hex(&self) -> &'a str {
        self.raw
            .strip_prefix(CONTENT_HASH_PREFIX)
            .unwrap_or(self.raw)
    }

    pub fn path_component(&self) -> &'a str {
        self.hex()
    }

    /// Human-readable abbreviation preserving the `sha256:` prefix when present.
    pub fn short(&self) -> String {
        if self.is_prefixed() {
            Self::prefixed_hex(short_hash(self.hex()))
        } else {
            short_hash(self.raw).to_string()
        }
    }

    pub fn prefixed_hex(hex: &str) -> String {
        format!("{CONTENT_HASH_PREFIX}{hex}")
    }
}

/// Length of the abbreviated hex/hash prefix used in human-readable output.
pub const SHORT_HASH_LEN: usize = 12;

/// Abbreviate a commit SHA or hash string to at most [`SHORT_HASH_LEN`] characters.
pub fn short_hash(value: &str) -> &str {
    if value.len() > SHORT_HASH_LEN {
        &value[..SHORT_HASH_LEN]
    } else {
        value
    }
}

/// Lightweight zero-dependency UTC ISO-8601 timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn utc_now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };

    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}
