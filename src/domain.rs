use std::collections::{BTreeMap, BTreeSet};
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

    pub fn clone_from(
        paths: &XdgPaths,
        new_name: &str,
        source_name: &str,
        description_override: Option<String>,
    ) -> Result<Self> {
        validate_reality_name(new_name)?;
        paths.ensure_dirs()?;
        if paths.reality_manifest_file(new_name).exists() {
            return Err(DomainError::RealityAlreadyExists(new_name.to_string()).into());
        }
        let source = Self::load(paths, source_name)?;
        let source_reality_dir = paths.reality_dir(source_name);
        let new_reality_dir = paths.reality_dir(new_name);

        let mut skills = Vec::with_capacity(source.skills.len());
        for skill in source.skills {
            let mut cloned = skill.clone();
            if let Some(resolved) = &skill.resolved_path {
                if let Ok(rel) = resolved.strip_prefix(&source_reality_dir) {
                    let dst = new_reality_dir.join(rel);
                    if resolved.exists() || is_symlink(resolved) {
                        copy_entry_recursive(resolved, &dst)?;
                    }
                    cloned.resolved_path = Some(dst);
                }
            } else if matches!(
                skill.source,
                SkillSource::LocalStore { .. } | SkillSource::Git { .. }
            ) {
                let src = paths.reality_skills_dir(source_name).join(&skill.name);
                if src.exists() || is_symlink(&src) {
                    let dst = paths.reality_skills_dir(new_name).join(&skill.name);
                    copy_entry_recursive(&src, &dst)?;
                }
            }
            skills.push(cloned);
        }

        let mut rules = Vec::with_capacity(source.rules.len());
        for rule in source.rules {
            let mut cloned = rule.clone();
            if let Some(resolved) = &rule.resolved_path {
                if let Ok(rel) = resolved.strip_prefix(&source_reality_dir) {
                    let dst = new_reality_dir.join(rel);
                    if resolved.exists() || is_symlink(resolved) {
                        copy_entry_recursive(resolved, &dst)?;
                    }
                    cloned.resolved_path = Some(dst);
                }
            } else if matches!(rule.source, RuleSource::Store { .. }) {
                let src = paths
                    .reality_rules_dir(source_name)
                    .join(format!("{}.md", rule.slug));
                if src.exists() || is_symlink(&src) {
                    let dst = paths
                        .reality_rules_dir(new_name)
                        .join(format!("{}.md", rule.slug));
                    copy_entry_recursive(&src, &dst)?;
                }
            }
            rules.push(cloned);
        }

        let manifest = Self {
            name: new_name.to_string(),
            description: description_override.or(source.description),
            created_at: utc_now_rfc3339(),
            skills,
            rules,
        };
        manifest.save(paths)?;
        Ok(manifest)
    }

    pub fn create_from_file(
        paths: &XdgPaths,
        name: &str,
        manifest_path: &Path,
        description_override: Option<String>,
    ) -> Result<Self> {
        validate_reality_name(name)?;
        paths.ensure_dirs()?;
        if paths.reality_manifest_file(name).exists() {
            return Err(DomainError::RealityAlreadyExists(name.to_string()).into());
        }

        let raw = fs::read_to_string(manifest_path)
            .with_context(|| format!("failed to read manifest file {}", manifest_path.display()))?;
        let parsed_value: toml::Value = toml::from_str(&raw)
            .with_context(|| format!("failed to parse manifest {}", manifest_path.display()))?;

        if let Some(table) = parsed_value.as_table() {
            if table.contains_key("extends") {
                bail!(
                    "manifest '{}' contains unsupported field 'extends': realities are strictly closed without runtime inheritance (ADR-0002). Use `rlt create {name} --from <source>` to clone instead.",
                    manifest_path.display()
                );
            }
        }

        let imported: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse manifest {}", manifest_path.display()))?;

        validate_imported_manifest(&imported, manifest_path)?;

        let mut skills = imported.skills;
        for skill in &mut skills {
            if let SkillSource::LocalStore { origin, .. } = &skill.source {
                let needs_materialize = match &skill.resolved_path {
                    None => true,
                    Some(resolved) => {
                        resolved.starts_with(paths.realities_dir())
                            && !resolved.starts_with(paths.reality_dir(name))
                    }
                };
                if needs_materialize {
                    let src = skill.resolved_path.as_deref().unwrap_or(origin.as_path());
                    if src.exists() || is_symlink(src) {
                        let dst = paths.reality_skills_dir(name).join(&skill.name);
                        copy_entry_recursive(src, &dst)?;
                        skill.resolved_path = Some(dst);
                    }
                }
            }
        }

        let mut rules = imported.rules;
        for rule in &mut rules {
            if let RuleSource::Store { origin, .. } = &rule.source {
                let needs_materialize = match &rule.resolved_path {
                    None => true,
                    Some(resolved) => {
                        resolved.starts_with(paths.realities_dir())
                            && !resolved.starts_with(paths.reality_dir(name))
                    }
                };
                if needs_materialize {
                    let src = rule.resolved_path.as_deref().unwrap_or(origin.as_path());
                    if src.exists() || is_symlink(src) {
                        let dst = paths
                            .reality_rules_dir(name)
                            .join(format!("{}.md", rule.slug));
                        copy_entry_recursive(src, &dst)?;
                        rule.resolved_path = Some(dst);
                    }
                }
            }
        }

        let manifest = Self {
            name: name.to_string(),
            description: description_override.or(imported.description),
            created_at: utc_now_rfc3339(),
            skills,
            rules,
        };
        manifest.save(paths)?;
        Ok(manifest)
    }
}

fn validate_imported_manifest(manifest: &RealityManifest, manifest_path: &Path) -> Result<()> {
    let mut seen_skills = BTreeSet::new();
    for skill in &manifest.skills {
        if skill.name.trim().is_empty() {
            bail!(
                "invalid manifest {}: skill entry has an empty name",
                manifest_path.display()
            );
        }
        if !seen_skills.insert(skill.name.as_str()) {
            bail!(
                "invalid manifest {}: duplicate skill entry '{}'",
                manifest_path.display(),
                skill.name
            );
        }
        match &skill.source {
            SkillSource::Editable { path } => {
                if !path.exists() {
                    bail!(
                        "skill '{}' references missing editable path: {}",
                        skill.name,
                        path.display()
                    );
                }
            }
            SkillSource::LocalStore { origin, .. } => {
                if let Some(resolved) = &skill.resolved_path {
                    if !resolved.exists() {
                        bail!(
                            "skill '{}' references missing cached artifact path: {}",
                            skill.name,
                            resolved.display()
                        );
                    }
                } else if !origin.exists() {
                    bail!(
                        "skill '{}' references missing local artifact path: {}",
                        skill.name,
                        origin.display()
                    );
                }
            }
            SkillSource::Git { url, commit, .. } => {
                if url.trim().is_empty() || commit.trim().is_empty() {
                    bail!(
                        "skill '{}' has incomplete git source (url and commit are required)",
                        skill.name
                    );
                }
                if let Some(resolved) = &skill.resolved_path {
                    if !resolved.exists() {
                        bail!(
                            "skill '{}' references missing cached artifact path: {}",
                            skill.name,
                            resolved.display()
                        );
                    }
                }
            }
        }
    }

    let mut seen_rules = BTreeSet::new();
    for rule in &manifest.rules {
        if rule.slug.trim().is_empty() {
            bail!(
                "invalid manifest {}: rule entry has an empty slug",
                manifest_path.display()
            );
        }
        if !seen_rules.insert(rule.slug.as_str()) {
            bail!(
                "invalid manifest {}: duplicate rule entry '{}'",
                manifest_path.display(),
                rule.slug
            );
        }
        match &rule.source {
            RuleSource::Editable { path } => {
                if !path.exists() {
                    bail!(
                        "rule '{}' references missing editable path: {}",
                        rule.slug,
                        path.display()
                    );
                }
            }
            RuleSource::Store { origin, .. } => {
                if let Some(resolved) = &rule.resolved_path {
                    if !resolved.exists() {
                        bail!(
                            "rule '{}' references missing cached artifact path: {}",
                            rule.slug,
                            resolved.display()
                        );
                    }
                } else if !origin.exists() {
                    bail!(
                        "rule '{}' references missing local artifact path: {}",
                        rule.slug,
                        origin.display()
                    );
                }
            }
        }
    }

    Ok(())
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

fn is_symlink(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

fn copy_entry_recursive(src: &Path, dst: &Path) -> Result<()> {
    let meta =
        fs::symlink_metadata(src).with_context(|| format!("failed to stat {}", src.display()))?;
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }
    if meta.file_type().is_symlink() {
        let target = fs::read_link(src)
            .with_context(|| format!("failed to read symlink {}", src.display()))?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, dst).with_context(|| {
            format!(
                "failed to create symlink {} -> {}",
                dst.display(),
                target.display()
            )
        })?;
        #[cfg(not(unix))]
        if target.is_dir() {
            std::os::windows::fs::symlink_dir(&target, dst)?;
        } else {
            std::os::windows::fs::symlink_file(&target, dst)?;
        }
        return Ok(());
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)
            .with_context(|| format!("failed to create directory {}", dst.display()))?;
        for entry in fs::read_dir(src)
            .with_context(|| format!("failed to read directory {}", src.display()))?
        {
            let entry = entry?;
            copy_entry_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
        return Ok(());
    }
    fs::copy(src, dst)
        .with_context(|| format!("failed to copy {} to {}", src.display(), dst.display()))?;
    Ok(())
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
