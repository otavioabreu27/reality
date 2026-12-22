use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::XdgPaths;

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

/// Supported AI coding agent runtime targets.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ValueEnum,
)]
#[serde(rename_all = "kebab-case")]
pub enum AgentTarget {
    /// `.agents`-compatible agents (`.agents/skills/`, `.agents/rules/`).
    Agents,
    /// Claude Code (`.claude/skills/`, `.claude/rules/`).
    Claude,
    /// Opt-in Codex local override instruction file synthesis.
    #[value(name = "codex-override")]
    CodexOverride,
}

impl AgentTarget {
    pub fn as_str(&self) -> &'static str {
        match self {
            AgentTarget::Agents => "agents",
            AgentTarget::Claude => "claude",
            AgentTarget::CodexOverride => "codex-override",
        }
    }

    /// Base dot-directory name for skill/rule projections inside a workspace.
    pub fn dot_dir(&self) -> Option<&'static str> {
        match self {
            AgentTarget::Agents => Some(".agents"),
            AgentTarget::Claude => Some(".claude"),
            AgentTarget::CodexOverride => None,
        }
    }
}

impl fmt::Display for AgentTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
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
    #[serde(default)]
    pub skills: Vec<SkillEntry>,
    #[serde(default)]
    pub rules: Vec<RuleEntry>,
}

impl RealityManifest {
    pub fn new(name: String, description: Option<String>) -> Self {
        Self {
            name,
            description,
            created_at: utc_now_rfc3339(),
            skills: Vec::new(),
            rules: Vec::new(),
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

/// Source descriptor for an installed Skill package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SkillSource {
    LocalStore {
        origin: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_hash: Option<String>,
    },
    Editable {
        path: PathBuf,
    },
    Git {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subpath: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        git_ref: Option<String>,
        commit: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_hash: Option<String>,
    },
    Provider(ProviderProvenance),
}

impl SkillSource {
    /// Build a provider source entry from its normalized provenance snapshot, pinned to
    /// `content_hash`.
    pub fn from_provider_provenance(content_hash: &str, provenance: &ProviderProvenance) -> Self {
        Self::Provider(ProviderProvenance {
            content_hash: content_hash.to_string(),
            ..provenance.clone()
        })
    }

    /// Return the normalized provenance snapshot for a provider source.
    pub fn provider_provenance(&self) -> Option<ProviderProvenance> {
        match self {
            Self::Provider(provenance) => Some(provenance.clone()),
            _ => None,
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

/// Source descriptor for an installed Rule document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RuleSource {
    Store {
        origin: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_hash: Option<String>,
    },
    Editable {
        path: PathBuf,
    },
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
    use super::ProviderProvenance;

    fn provenance(flags: &[&str], verdict: Option<&str>) -> ProviderProvenance {
        ProviderProvenance {
            provider: "skillmd".to_string(),
            locator: "acme/skill".to_string(),
            content_hash: format!("sha256:{}", "0".repeat(64)),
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
