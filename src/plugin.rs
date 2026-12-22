//! Plugin Source discovery, extraction, and CLI management.
//!
//! A Plugin Source is a repository or local bundle that exposes one or more of
//! `skills/`, `agents/`, and `rules/` (optionally through a plugin manifest such as
//! `plugin.json`, `.cursor-plugin/plugin.json`, or `.claude-plugin/plugin.json`).
//! Resolution discovers every component and records one immutable Source snapshot.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::config::XdgPaths;
use crate::domain::{
    ContentLifecycle, RealityManifest, RuleEntry, RuleSource, SkillEntry, SkillSource,
    SourceDeclaration, SourceDescriptor, SubagentEntry, SubagentSource,
};
use crate::rules::normalize_slug;
use crate::source::{
    latest_snapshot_plugin_metadata, load_registry, normalize_descriptor,
    reconcile_reality_projections_txn, resolve_source_snapshot, snapshot_cache_exists,
    ResolverContext, SourceLock, SourceSnapshot,
};
use crate::store::{
    store_rule_bytes_txn, store_skill_dir_txn, store_subagent_bytes_txn, validate_skill_dir,
};
use crate::store_txn::StoreTxn;
use crate::subagents::{parse_subagent, render_canonical_subagent};
use crate::ui::Ui;

pub const PLUGIN_MANIFEST_PATHS: [&str; 3] = [
    "plugin.json",
    ".cursor-plugin/plugin.json",
    ".claude-plugin/plugin.json",
];

#[derive(Debug, Clone, Default)]
struct PluginDiscovery {
    plugin_name: Option<String>,
    plugin_description: Option<String>,
    skills: Vec<crate::source::SnapshotSkill>,
    rules: Vec<crate::source::SnapshotRule>,
    subagents: Vec<crate::source::SnapshotSubagent>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginComponentCounts {
    pub skills: usize,
    pub rules: usize,
    pub subagents: usize,
    pub total: usize,
}

impl PluginComponentCounts {
    fn new(skills: usize, rules: usize, subagents: usize) -> Self {
        Self {
            skills,
            rules,
            subagents,
            total: skills + rules + subagents,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginComponentsJson {
    pub skills: Vec<String>,
    pub rules: Vec<String>,
    pub subagents: Vec<String>,
    pub counts: PluginComponentCounts,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginStatusJson {
    pub name: String,
    pub id: String,
    pub source_id: String,
    pub kind: String,
    pub lifecycle: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub component_filter: Vec<String>,
    pub skills: Vec<String>,
    pub rules: Vec<String>,
    pub subagents: Vec<String>,
    pub components: PluginComponentsJson,
    pub component_counts: PluginComponentCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub status: String,
    pub cached: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<String>,
}

pub struct PluginAddResult {
    pub declaration_id: String,
    pub source_id: String,
    pub descriptor: SourceDescriptor,
    pub plugin_name: String,
    pub plugin_description: Option<String>,
    pub revision: String,
    pub snapshot_hash: String,
    pub status: String,
    pub warning: Option<String>,
    pub reused_snapshot: bool,
    pub skills: Vec<SkillEntry>,
    pub rules: Vec<RuleEntry>,
    pub subagents: Vec<SubagentEntry>,
    pub refreshed_workspaces: usize,
    pub refreshed_global: bool,
    pub collisions: Vec<String>,
}

impl PluginAddResult {
    pub fn component_counts(&self) -> PluginComponentCounts {
        PluginComponentCounts::new(self.skills.len(), self.rules.len(), self.subagents.len())
    }

    pub fn skill_names(&self) -> Vec<String> {
        self.skills.iter().map(|s| s.name.clone()).collect()
    }

    pub fn rule_names(&self) -> Vec<String> {
        self.rules.iter().map(|r| r.slug.clone()).collect()
    }

    pub fn subagent_names(&self) -> Vec<String> {
        self.subagents.iter().map(|s| s.name.clone()).collect()
    }
}

pub struct PluginRemoveResult {
    pub declaration_id: String,
    pub source_id: String,
    pub plugin_name: String,
    pub removed_skills: Vec<String>,
    pub removed_rules: Vec<String>,
    pub removed_subagents: Vec<String>,
    pub reconciled_workspaces: usize,
    pub reconciled_global: bool,
    pub collisions: Vec<String>,
}

/// Derive a human-friendly plugin label from a descriptor, preferring the snapshot
/// manifest name when available.
pub fn plugin_display_name(descriptor: &SourceDescriptor, snapshot_name: Option<&str>) -> String {
    if let Some(name) = snapshot_name.map(str::trim).filter(|name| !name.is_empty()) {
        return name.to_string();
    }
    let (url, path, subpath) = match descriptor {
        SourceDescriptor::Plugin {
            url, path, subpath, ..
        } => (url.as_deref(), path.as_deref(), subpath.as_deref()),
        _ => (None, None, None),
    };
    if let Some(subpath) = subpath {
        if let Some(last) = subpath.rsplit('/').find(|seg| !seg.is_empty()) {
            return last.to_string();
        }
    }
    if let Some(path) = path {
        if let Some(name) = Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
        {
            return name.to_string();
        }
    }
    if let Some(url) = url {
        let trimmed = url.trim_end_matches('/');
        let after_scheme = trimmed.rsplit("://").next().unwrap_or(trimmed);
        let last = after_scheme.rsplit('/').next().unwrap_or(after_scheme);
        let last = last.rsplit(':').next().unwrap_or(last);
        let last = last.strip_suffix(".git").unwrap_or(last);
        if !last.is_empty() {
            return last.to_string();
        }
    }
    descriptor.identity()
}

pub(crate) fn build_plugin_snapshot(
    paths: &XdgPaths,
    descriptor: &SourceDescriptor,
    checkout_root: &Path,
    repo_root: &Path,
    revision: &str,
    txn: &StoreTxn,
) -> Result<SourceSnapshot> {
    let SourceDescriptor::Plugin {
        subpath,
        components,
        ..
    } = descriptor
    else {
        bail!("internal error: expected plugin Source descriptor");
    };
    let source_label = descriptor.identity();
    let bundle_root = resolve_bundle_root(checkout_root, subpath.as_deref(), &source_label)?;
    let layout = discover_layout(&bundle_root, &source_label)?;

    let mut skill_paths: Vec<PathBuf> = Vec::new();
    for (root_rel, explicit) in &layout.skills {
        let root = resolve_component_root(&bundle_root, root_rel, "skills", &source_label)?;
        skill_paths.extend(collect_skill_packages(
            &root,
            root_rel,
            *explicit,
            &source_label,
        )?);
    }
    let mut agent_paths: Vec<PathBuf> = Vec::new();
    for (root_rel, explicit) in &layout.agents {
        let root = resolve_component_root(&bundle_root, root_rel, "agents", &source_label)?;
        agent_paths.extend(collect_markdown_files(
            &root,
            root_rel,
            *explicit,
            "agents",
            &source_label,
            false,
        )?);
    }
    let mut rule_paths: Vec<PathBuf> = Vec::new();
    for (root_rel, explicit) in &layout.rules {
        let root = resolve_component_root(&bundle_root, root_rel, "rules", &source_label)?;
        rule_paths.extend(collect_markdown_files(
            &root,
            root_rel,
            *explicit,
            "rules",
            &source_label,
            true,
        )?);
    }
    skill_paths.sort();
    skill_paths.dedup();
    agent_paths.sort();
    agent_paths.dedup();
    rule_paths.sort();
    rule_paths.dedup();

    let mut discovery = PluginDiscovery {
        plugin_name: layout.plugin_name.clone(),
        plugin_description: layout.plugin_description.clone(),
        ..PluginDiscovery::default()
    };

    let mut skill_names: BTreeMap<String, PathBuf> = BTreeMap::new();
    for skill_dir in skill_paths {
        ensure_tree_has_no_symlinks(&skill_dir, &source_label)?;
        let metadata = validate_skill_dir(&skill_dir).with_context(|| {
            format!(
                "invalid Skill package in plugin source '{}' at {}",
                source_label,
                skill_dir.display()
            )
        })?;
        if let Some(previous) = skill_names.insert(metadata.name.clone(), skill_dir.clone()) {
            bail!(
                "plugin source '{}' contains duplicate skill name '{}' at {} and {}",
                source_label,
                metadata.name,
                previous.display(),
                skill_dir.display()
            );
        }
        let stored = store_skill_dir_txn(paths, &metadata.name, &skill_dir, Some(txn))
            .with_context(|| {
                format!(
                    "failed to store skill '{}' from plugin source '{}'",
                    metadata.name, source_label
                )
            })?;
        let component_subpath = repo_relative_subpath(repo_root, &skill_dir)?;
        discovery.skills.push(crate::source::SnapshotSkill {
            name: metadata.name,
            description: metadata.description,
            subpath: component_subpath,
            content_hash: stored.content_hash,
            store_path: stored.store_path,
            provenance: None,
        });
    }

    let mut agent_names: BTreeMap<String, PathBuf> = BTreeMap::new();
    for agent_path in agent_paths {
        let bytes = fs::read(&agent_path)
            .with_context(|| format!("failed to read plugin agent {}", agent_path.display()))?;
        let raw = std::str::from_utf8(&bytes).with_context(|| {
            format!(
                "plugin agent file is not valid UTF-8: {}",
                agent_path.display()
            )
        })?;
        let parsed = parse_subagent(raw).with_context(|| {
            format!(
                "invalid Subagent definition in plugin source '{}' at {}",
                source_label,
                agent_path.display()
            )
        })?;
        if let Some(previous) = agent_names.insert(parsed.name.clone(), agent_path.clone()) {
            bail!(
                "plugin source '{}' contains duplicate subagent name '{}' at {} and {}",
                source_label,
                parsed.name,
                previous.display(),
                agent_path.display()
            );
        }
        let canonical =
            render_canonical_subagent(&parsed.name, &parsed.description, &parsed.instructions);
        let stored = store_subagent_bytes_txn(paths, &parsed.name, canonical.as_bytes(), Some(txn))
            .with_context(|| {
                format!(
                    "failed to store subagent '{}' from plugin source '{}'",
                    parsed.name, source_label
                )
            })?;
        let component_subpath = repo_relative_subpath(repo_root, &agent_path)?;
        discovery.subagents.push(crate::source::SnapshotSubagent {
            name: parsed.name,
            description: parsed.description,
            subpath: component_subpath,
            content_hash: stored.content_hash,
            store_path: stored.store_path,
        });
    }

    let mut rule_slugs: BTreeMap<String, PathBuf> = BTreeMap::new();
    for rule_path in rule_paths {
        let bytes = fs::read(&rule_path)
            .with_context(|| format!("failed to read plugin rule {}", rule_path.display()))?;
        let content = std::str::from_utf8(&bytes).with_context(|| {
            format!(
                "plugin rule file is not valid UTF-8: {}",
                rule_path.display()
            )
        })?;
        let filename = rule_path
            .file_name()
            .and_then(|name| name.to_str())
            .with_context(|| format!("invalid plugin rule filename: {}", rule_path.display()))?;
        let slug = rule_slug_from_filename(filename).with_context(|| {
            format!(
                "invalid rule name in plugin source '{}' at {}",
                source_label,
                rule_path.display()
            )
        })?;
        if let Some(previous) = rule_slugs.insert(slug.clone(), rule_path.clone()) {
            bail!(
                "plugin source '{}' contains duplicate rule slug '{}' at {} and {}",
                source_label,
                slug,
                previous.display(),
                rule_path.display()
            );
        }
        let description = extract_rule_description_pub(content);
        let stored = store_rule_bytes_txn(paths, &slug, &bytes, Some(txn)).with_context(|| {
            format!(
                "failed to store rule '{}' from plugin source '{}'",
                slug, source_label
            )
        })?;
        let component_subpath = repo_relative_subpath(repo_root, &rule_path)?;
        discovery.rules.push(crate::source::SnapshotRule {
            slug,
            description,
            subpath: component_subpath,
            content_hash: stored.content_hash,
            store_path: stored.store_path,
        });
    }

    if discovery.skills.is_empty() && discovery.rules.is_empty() && discovery.subagents.is_empty() {
        bail!(
            "plugin source '{}' resolved to no components (expected Skills, Subagents, or Rules)",
            source_label
        );
    }

    if !components.is_empty() {
        let mut selected_skills = Vec::new();
        let mut selected_rules = Vec::new();
        let mut selected_subagents = Vec::new();
        let mut missing = Vec::new();
        for requested in components {
            let mut matched = false;
            if let Some(component) = discovery
                .skills
                .iter()
                .find(|component| component.name == *requested)
            {
                selected_skills.push(component.clone());
                matched = true;
            }
            if let Some(component) = discovery
                .rules
                .iter()
                .find(|component| component.slug == *requested)
            {
                selected_rules.push(component.clone());
                matched = true;
            }
            if let Some(component) = discovery
                .subagents
                .iter()
                .find(|component| component.name == *requested)
            {
                selected_subagents.push(component.clone());
                matched = true;
            }
            if !matched {
                missing.push(requested.clone());
            }
        }
        if !missing.is_empty() {
            let mut available = Vec::new();
            for skill in &discovery.skills {
                available.push(format!("skill:{}", skill.name));
            }
            for rule in &discovery.rules {
                available.push(format!("rule:{}", rule.slug));
            }
            for subagent in &discovery.subagents {
                available.push(format!("subagent:{}", subagent.name));
            }
            bail!(
                "requested component(s) not found in plugin source '{}': {}\nAvailable components: {}",
                source_label,
                missing.join(", "),
                available.join(", ")
            );
        }
        discovery.skills = selected_skills;
        discovery.rules = selected_rules;
        discovery.subagents = selected_subagents;
    }

    discovery.skills.sort_by(|a, b| a.name.cmp(&b.name));
    discovery.rules.sort_by(|a, b| a.slug.cmp(&b.slug));
    discovery.subagents.sort_by(|a, b| a.name.cmp(&b.name));

    let mut snapshot = SourceSnapshot::new(descriptor.clone(), revision.to_string());
    snapshot.plugin_name = discovery.plugin_name;
    snapshot.plugin_description = discovery.plugin_description;
    snapshot.skills = discovery.skills;
    snapshot.rules = discovery.rules;
    snapshot.subagents = discovery.subagents;
    Ok(snapshot)
}

struct PluginLayout {
    plugin_name: Option<String>,
    plugin_description: Option<String>,
    skills: Vec<(String, bool)>,
    agents: Vec<(String, bool)>,
    rules: Vec<(String, bool)>,
}

#[derive(Default)]
struct ParsedManifest {
    name: Option<String>,
    description: Option<String>,
    skills: Option<Vec<String>>,
    agents: Option<Vec<String>>,
    rules: Option<Vec<String>>,
}

fn discover_layout(bundle_root: &Path, source_label: &str) -> Result<PluginLayout> {
    let manifest = find_manifest(bundle_root, source_label)?;
    let parsed = manifest
        .as_ref()
        .map(|(path, manifest)| parse_plugin_manifest(path, manifest, source_label))
        .transpose()?
        .unwrap_or_default();

    let roots_for = |kind: &str,
                     explicit: Option<Vec<String>>,
                     standard: &str|
     -> Result<Vec<(String, bool)>> {
        match explicit {
            Some(paths) => Ok(paths
                .into_iter()
                .map(|path| (path, true))
                .collect::<Vec<(String, bool)>>()),
            None => {
                let standard_path = bundle_root.join(standard);
                match fs::symlink_metadata(&standard_path) {
                    Ok(meta) if meta.file_type().is_symlink() => bail!(
                        "unsafe symlink in plugin source '{}' at standard {kind} path '{}'",
                        source_label,
                        standard
                    ),
                    Ok(meta) if meta.is_dir() => Ok(vec![(standard.to_string(), false)]),
                    Ok(_) => bail!(
                        "plugin source '{}' standard {kind} path '{}' is not a directory",
                        source_label,
                        standard
                    ),
                    Err(_) => Ok(Vec::new()),
                }
            }
        }
    };

    let skills = roots_for("skills", parsed.skills, "skills")?;
    let agents = roots_for("agents", parsed.agents, "agents")?;
    let rules = roots_for("rules", parsed.rules, "rules")?;

    if manifest.is_none() && skills.is_empty() && agents.is_empty() && rules.is_empty() {
        bail!(
            "plugin source '{}' has no plugin manifest ({}) and no standard skills/, agents/, or rules/ directories; if the repository contains plugins in subdirectories, select one with --subpath <path>",
            source_label,
            PLUGIN_MANIFEST_PATHS.join(", ")
        );
    }

    Ok(PluginLayout {
        plugin_name: parsed.name,
        plugin_description: parsed.description,
        skills,
        agents,
        rules,
    })
}

fn find_manifest(bundle_root: &Path, source_label: &str) -> Result<Option<(PathBuf, String)>> {
    for candidate in PLUGIN_MANIFEST_PATHS {
        let Some(path) = check_manifest_candidate(bundle_root, candidate, source_label)? else {
            continue;
        };
        let meta = fs::symlink_metadata(&path)
            .with_context(|| format!("failed to inspect plugin manifest {}", path.display()))?;
        if meta.file_type().is_symlink() {
            bail!(
                "unsafe symlink in plugin source '{}' at manifest '{}'",
                source_label,
                candidate
            );
        }
        if !meta.is_file() {
            bail!(
                "plugin source '{}' manifest '{}' is not a regular file",
                source_label,
                path.display()
            );
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("failed to read plugin manifest {}", path.display()))?;
        return Ok(Some((path, raw)));
    }
    Ok(None)
}

fn check_manifest_candidate(
    bundle_root: &Path,
    candidate: &str,
    source_label: &str,
) -> Result<Option<PathBuf>> {
    let mut current = bundle_root.to_path_buf();
    let segments: Vec<&str> = candidate.split('/').collect();
    for (index, segment) in segments.iter().enumerate() {
        current.push(segment);
        let is_last = index + 1 == segments.len();
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => bail!(
                "unsafe symlink in plugin source '{}' at '{}'",
                source_label,
                candidate
            ),
            Ok(_) if is_last => return Ok(Some(current)),
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Ok(None),
            Err(_) => return Ok(None),
        }
    }
    Ok(None)
}

fn parse_plugin_manifest(path: &Path, raw: &str, source_label: &str) -> Result<ParsedManifest> {
    let value: serde_json::Value = serde_json::from_str(raw).with_context(|| {
        format!(
            "malformed plugin manifest {} for source '{}'",
            path.display(),
            source_label
        )
    })?;
    let Some(object) = value.as_object() else {
        bail!(
            "malformed plugin manifest {} for source '{}': expected a JSON object",
            path.display(),
            source_label
        );
    };

    let name = match object.get("name") {
        None => None,
        Some(serde_json::Value::String(name)) => {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                bail!(
                    "malformed plugin manifest {} for source '{}': field 'name' cannot be empty",
                    path.display(),
                    source_label
                );
            }
            validate_manifest_name(trimmed).with_context(|| {
                format!(
                    "malformed plugin manifest {} for source '{}'",
                    path.display(),
                    source_label
                )
            })?;
            Some(trimmed.to_string())
        }
        Some(_) => bail!(
            "malformed plugin manifest {} for source '{}': field 'name' must be a string",
            path.display(),
            source_label
        ),
    };
    let description = match object.get("description") {
        None => None,
        Some(serde_json::Value::String(description)) => {
            let trimmed = description.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(_) => bail!(
            "malformed plugin manifest {} for source '{}': field 'description' must be a string",
            path.display(),
            source_label
        ),
    };

    let skills = parse_manifest_component_paths(object, "skills", path, source_label)?;
    let agents = parse_manifest_component_paths(object, "agents", path, source_label)?;
    let rules = parse_manifest_component_paths(object, "rules", path, source_label)?;

    Ok(ParsedManifest {
        name,
        description,
        skills,
        agents,
        rules,
    })
}

fn validate_manifest_name(name: &str) -> Result<()> {
    if name.len() > 128 {
        bail!("plugin name must be 128 characters or fewer");
    }
    if name.chars().any(|c| c.is_control()) {
        bail!("plugin name must not contain control characters");
    }
    if name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        bail!("plugin name '{name}' is not a safe display name");
    }
    Ok(())
}

fn parse_manifest_component_paths(
    object: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    manifest_path: &Path,
    source_label: &str,
) -> Result<Option<Vec<String>>> {
    let Some(value) = object.get(key) else {
        return Ok(None);
    };
    let mut paths = Vec::new();
    match value {
        serde_json::Value::String(raw) => {
            paths.push(normalize_manifest_path(raw, key, manifest_path, source_label)?);
        }
        serde_json::Value::Array(items) => {
            for item in items {
                let Some(raw) = item.as_str() else {
                    bail!(
                        "malformed plugin manifest {} for source '{}': field '{}' must be a string or array of strings",
                        manifest_path.display(),
                        source_label,
                        key
                    );
                };
                paths.push(normalize_manifest_path(
                    raw,
                    key,
                    manifest_path,
                    source_label,
                )?);
            }
        }
        _ => bail!(
            "malformed plugin manifest {} for source '{}': field '{}' must be a string or array of strings",
            manifest_path.display(),
            source_label,
            key
        ),
    }
    Ok(Some(paths))
}

fn normalize_manifest_path(
    raw: &str,
    key: &str,
    manifest_path: &Path,
    source_label: &str,
) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!(
            "malformed plugin manifest {} for source '{}': field '{}' contains an empty path",
            manifest_path.display(),
            source_label,
            key
        );
    }
    if trimmed.chars().any(|c| c.is_control()) {
        bail!(
            "unsafe path '{}' in plugin manifest {} for source '{}': control characters are not allowed",
            raw,
            manifest_path.display(),
            source_label
        );
    }
    if trimmed.contains('\\') {
        bail!(
            "unsafe path '{}' in plugin manifest {} for source '{}': backslashes are not allowed",
            raw,
            manifest_path.display(),
            source_label
        );
    }
    if trimmed.starts_with('/') || trimmed.contains(':') {
        bail!(
            "unsafe path '{}' in plugin manifest {} for source '{}': absolute paths are not allowed",
            raw,
            manifest_path.display(),
            source_label
        );
    }
    let mut normalized = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            bail!(
                "unsafe path '{}' in plugin manifest {} for source '{}': path traversal segments are not allowed",
                raw,
                manifest_path.display(),
                source_label
            );
        }
        if segment.eq_ignore_ascii_case(".git") {
            bail!(
                "unsafe path '{}' in plugin manifest {} for source '{}': reserved '.git' segments are not allowed",
                raw,
                manifest_path.display(),
                source_label
            );
        }
        normalized.push(segment.to_string());
    }
    if normalized.is_empty() {
        bail!(
            "unsafe path '{}' in plugin manifest {} for source '{}': path cannot resolve to the plugin root",
            raw,
            manifest_path.display(),
            source_label
        );
    }
    Ok(normalized.join("/"))
}

fn resolve_bundle_root(
    checkout_root: &Path,
    subpath: Option<&str>,
    source_label: &str,
) -> Result<PathBuf> {
    let mut current = checkout_root.to_path_buf();
    if let Some(subpath) = subpath {
        for segment in subpath.split('/').filter(|segment| !segment.is_empty()) {
            current.push(segment);
            match fs::symlink_metadata(&current) {
                Ok(meta) if meta.file_type().is_symlink() => bail!(
                    "unsafe symlink in plugin source '{}' at subpath '{}'",
                    source_label,
                    subpath
                ),
                Ok(_) => {}
                Err(_) => bail!(
                    "plugin source '{}' subpath '{}' does not exist",
                    source_label,
                    subpath
                ),
            }
        }
    }
    let meta = fs::symlink_metadata(&current).with_context(|| {
        format!(
            "plugin source '{}' bundle root {} does not exist",
            source_label,
            current.display()
        )
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        bail!(
            "plugin source '{}' bundle root {} is not a directory",
            source_label,
            current.display()
        );
    }
    Ok(current)
}

fn resolve_component_root(
    bundle_root: &Path,
    rel: &str,
    kind: &str,
    source_label: &str,
) -> Result<PathBuf> {
    let mut current = bundle_root.to_path_buf();
    for segment in rel.split('/').filter(|segment| !segment.is_empty()) {
        current.push(segment);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => bail!(
                "unsafe symlink in plugin source '{}' at {} path '{}'",
                source_label,
                kind,
                rel
            ),
            Ok(_) => {}
            Err(_) => bail!(
                "plugin manifest for source '{}' references missing {} path '{}'",
                source_label,
                kind,
                rel
            ),
        }
    }
    Ok(current)
}

fn collect_skill_packages(
    root: &Path,
    rel: &str,
    explicit: bool,
    source_label: &str,
) -> Result<Vec<PathBuf>> {
    let meta = fs::symlink_metadata(root)
        .with_context(|| format!("failed to inspect {}", root.display()))?;
    if meta.file_type().is_symlink() {
        bail!(
            "unsafe symlink in plugin source '{}' at '{}'",
            source_label,
            rel
        );
    }
    if meta.is_file() {
        if root.file_name().and_then(|name| name.to_str()) == Some("SKILL.md") {
            return Ok(vec![root
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| root.to_path_buf())]);
        }
        bail!(
            "plugin source '{}' skills path '{}' must be a directory or SKILL.md",
            source_label,
            rel
        );
    }
    if !meta.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    walk_skill_packages(root, &mut out, source_label, true)?;
    out.sort();
    out.dedup();
    if explicit && out.is_empty() {
        bail!(
            "plugin source '{}' skills path '{}' contains no SKILL.md packages",
            source_label,
            rel
        );
    }
    Ok(out)
}

fn walk_skill_packages(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    source_label: &str,
    is_root: bool,
) -> Result<bool> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .with_context(|| format!("failed to read directory {}", dir.display()))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    let has_skill_md = entries
        .iter()
        .any(|entry| entry.file_name() == std::ffi::OsStr::new("SKILL.md"));
    if has_skill_md {
        out.push(dir.to_path_buf());
        return Ok(true);
    }
    let mut found = false;
    for entry in entries {
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            bail!(
                "unsafe symlink in plugin source '{}' at {}",
                source_label,
                path.display()
            );
        }
        if file_type.is_dir() && walk_skill_packages(&path, out, source_label, false)? {
            found = true;
        }
    }
    if !is_root && !found {
        bail!(
            "plugin source '{}' skill directory {} is missing required SKILL.md",
            source_label,
            dir.display()
        );
    }
    Ok(found)
}

fn collect_markdown_files(
    root: &Path,
    rel: &str,
    explicit: bool,
    kind: &str,
    source_label: &str,
    allow_mdc: bool,
) -> Result<Vec<PathBuf>> {
    let meta = fs::symlink_metadata(root)
        .with_context(|| format!("failed to inspect {}", root.display()))?;
    if meta.file_type().is_symlink() {
        bail!(
            "unsafe symlink in plugin source '{}' at '{}'",
            source_label,
            rel
        );
    }
    if meta.is_file() {
        let filename = root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if is_markdown_file(filename, allow_mdc) {
            return Ok(vec![root.to_path_buf()]);
        }
        bail!(
            "plugin source '{}' {} path '{}' is not a Markdown file",
            source_label,
            kind,
            rel
        );
    }
    if !meta.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    walk_markdown_files(root, &mut out, kind, source_label, allow_mdc)?;
    out.sort();
    out.dedup();
    if explicit && out.is_empty() {
        bail!(
            "plugin source '{}' {} path '{}' contains no Markdown files",
            source_label,
            kind,
            rel
        );
    }
    Ok(out)
}

fn walk_markdown_files(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    kind: &str,
    source_label: &str,
    allow_mdc: bool,
) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .with_context(|| format!("failed to read directory {}", dir.display()))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            bail!(
                "unsafe symlink in plugin source '{}' at {}",
                source_label,
                path.display()
            );
        }
        if file_type.is_dir() {
            walk_markdown_files(&path, out, kind, source_label, allow_mdc)?;
        } else if file_type.is_file() {
            let filename = name.to_string_lossy();
            if is_markdown_file(&filename, allow_mdc) {
                out.push(path);
            } else if kind == "rules" && filename.starts_with('.') {
                continue;
            }
        }
    }
    Ok(())
}

fn is_markdown_file(filename: &str, allow_mdc: bool) -> bool {
    let lower = filename.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown") || (allow_mdc && lower.ends_with(".mdc"))
}

fn rule_slug_from_filename(filename: &str) -> Result<String> {
    let lower = filename.to_ascii_lowercase();
    let stem = if lower.ends_with(".mdc") {
        &filename[..filename.len() - 4]
    } else {
        filename
    };
    normalize_slug(stem)
}

fn extract_rule_description_pub(content: &str) -> Option<String> {
    let mut lines = content.lines();
    let first = lines.next()?;
    let body_lines: Box<dyn Iterator<Item = &str>> = if first.trim() == "---" {
        let mut after_fm = Vec::new();
        let mut in_fm = true;
        for line in lines {
            if in_fm {
                if let Some(rest) = line.trim().strip_prefix("description:") {
                    let desc = rest.trim().trim_matches('"').trim_matches('\'').trim();
                    if !desc.is_empty() {
                        return Some(desc.to_string());
                    }
                }
                if line.trim() == "---" {
                    in_fm = false;
                }
            } else {
                after_fm.push(line);
            }
        }
        Box::new(after_fm.into_iter())
    } else {
        Box::new(std::iter::once(first).chain(lines))
    };
    for line in body_lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix("# ") {
            let h = heading.trim();
            if !h.is_empty() {
                return Some(h.to_string());
            }
        }
        break;
    }
    None
}

fn ensure_tree_has_no_symlinks(dir: &Path, source_label: &str) -> Result<()> {
    let meta = fs::symlink_metadata(dir)
        .with_context(|| format!("failed to inspect {}", dir.display()))?;
    if meta.file_type().is_symlink() {
        bail!(
            "unsafe symlink in plugin source '{}' at {}",
            source_label,
            dir.display()
        );
    }
    if !meta.is_dir() {
        return Ok(());
    }
    let mut entries: Vec<_> = fs::read_dir(dir)
        .with_context(|| format!("failed to read directory {}", dir.display()))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            bail!(
                "unsafe symlink in plugin source '{}' at {}",
                source_label,
                path.display()
            );
        }
        if file_type.is_dir() {
            ensure_tree_has_no_symlinks(&path, source_label)?;
        }
    }
    Ok(())
}

fn repo_relative_subpath(repo_root: &Path, path: &Path) -> Result<Option<String>> {
    let rel = path.strip_prefix(repo_root).with_context(|| {
        format!(
            "plugin component {} is outside bundle root {}",
            path.display(),
            repo_root.display()
        )
    })?;
    let parts: Vec<String> = rel
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.is_empty() {
        Ok(None)
    } else {
        Ok(Some(parts.join("/")))
    }
}

fn entry_source_is_same(
    manifest: &RealityManifest,
    source_id: &str,
    target_identity: &str,
) -> bool {
    if source_id == target_identity {
        return true;
    }
    manifest
        .sources
        .iter()
        .find(|declaration| declaration.id() == source_id)
        .is_some_and(|declaration| declaration.descriptor().identity() == target_identity)
}

fn skill_entry_from_component(
    component: &crate::source::SnapshotSkill,
    source_id: &str,
    revision: &str,
) -> SkillEntry {
    SkillEntry {
        name: component.name.clone(),
        description: Some(component.description.clone()),
        source: SkillSource::Source {
            source: source_id.to_string(),
            subpath: component.subpath.clone(),
            revision: revision.to_string(),
            content_hash: component.content_hash.clone(),
        },
        resolved_path: Some(component.store_path.clone()),
    }
}

fn rule_entry_from_component(
    component: &crate::source::SnapshotRule,
    source_id: &str,
    revision: &str,
) -> RuleEntry {
    RuleEntry {
        slug: component.slug.clone(),
        description: component.description.clone(),
        source: RuleSource::Source {
            source: source_id.to_string(),
            subpath: component.subpath.clone(),
            revision: revision.to_string(),
            content_hash: component.content_hash.clone(),
        },
        resolved_path: Some(component.store_path.clone()),
    }
}

fn subagent_entry_from_component(
    component: &crate::source::SnapshotSubagent,
    source_id: &str,
    revision: &str,
) -> SubagentEntry {
    SubagentEntry {
        name: component.name.clone(),
        description: Some(component.description.clone()),
        source: SubagentSource::Source {
            source: source_id.to_string(),
            subpath: component.subpath.clone(),
            revision: revision.to_string(),
            content_hash: component.content_hash.clone(),
        },
        resolved_path: Some(component.store_path.clone()),
    }
}

fn ensure_plugin_source(manifest: &mut RealityManifest, descriptor: &SourceDescriptor) -> String {
    let identity = descriptor.identity();
    if let Some(existing) = manifest
        .sources
        .iter()
        .find(|declaration| declaration.descriptor().identity() == identity)
    {
        return existing.id().to_string();
    }
    let declaration = SourceDeclaration::from_descriptor(descriptor.clone());
    let id = declaration.id().to_string();
    manifest.sources.push(declaration);
    manifest.sources.sort_by(|a, b| a.id().cmp(b.id()));
    id
}

/// Install or reconcile a Plugin Source into a Reality, recording all resolved components
/// and refreshing bound projections atomically.
pub fn add_plugin<U: Ui>(
    paths: &XdgPaths,
    reality_name: &str,
    descriptor: SourceDescriptor,
    ui: &U,
) -> Result<PluginAddResult> {
    let config = paths.load_config()?;
    let descriptor = normalize_descriptor(&descriptor, &config.effective_git_base_url())?;
    let mut manifest = RealityManifest::load(paths, reality_name)?;
    let _lock = SourceLock::acquire(paths)?;
    let txn = StoreTxn::new();
    let mut ctx = ResolverContext::new();
    let resolved = resolve_source_snapshot(paths, &descriptor, &mut ctx, &txn, ui)?;
    if let Some(warning) = &resolved.warning {
        ui.warn(warning);
    }
    let snapshot = resolved.snapshot.clone();
    let identity = descriptor.identity();
    let source_id = ensure_plugin_source(&mut manifest, &descriptor);
    let owned_source_ids: BTreeSet<String> = manifest
        .sources
        .iter()
        .filter(|declaration| {
            declaration.id() == source_id || declaration.descriptor().identity() == identity
        })
        .map(|declaration| declaration.id().to_string())
        .collect();
    let is_owned_source = |source: &str| owned_source_ids.contains(source);

    for component in &snapshot.skills {
        if let Some(existing) = manifest.skills.iter().find(|skill| {
            skill.name == component.name
                && match &skill.source {
                    SkillSource::Source { source, .. } => !is_owned_source(source),
                    _ => true,
                }
        }) {
            bail!(
                "plugin source '{}' component collision: skill '{}' already exists in Reality '{}' (existing source: {})",
                identity,
                component.name,
                reality_name,
                describe_skill_source_for_error(&existing.source)
            );
        }
    }
    for component in &snapshot.rules {
        if let Some(existing) = manifest.rules.iter().find(|rule| {
            rule.slug == component.slug
                && match &rule.source {
                    RuleSource::Source { source, .. } => !is_owned_source(source),
                    _ => true,
                }
        }) {
            bail!(
                "plugin source '{}' component collision: rule '{}' already exists in Reality '{}' (existing source: {})",
                identity,
                component.slug,
                reality_name,
                describe_rule_source_for_error(&existing.source)
            );
        }
    }
    for component in &snapshot.subagents {
        if let Some(existing) = manifest.subagents.iter().find(|subagent| {
            subagent.name == component.name
                && match &subagent.source {
                    SubagentSource::Source { source, .. } => !is_owned_source(source),
                    _ => true,
                }
        }) {
            bail!(
                "plugin source '{}' component collision: subagent '{}' already exists in Reality '{}' (existing source: {})",
                identity,
                component.name,
                reality_name,
                describe_subagent_source_for_error(&existing.source)
            );
        }
    }

    // Replace all components previously owned by this Source so re-adding reconciles
    // exactly the resolved snapshot set while preserving manual/editable content.
    manifest.skills.retain(|skill| match &skill.source {
        SkillSource::Source { source, .. } => !is_owned_source(source),
        _ => true,
    });
    manifest.rules.retain(|rule| match &rule.source {
        RuleSource::Source { source, .. } => !is_owned_source(source),
        _ => true,
    });
    manifest
        .subagents
        .retain(|subagent| match &subagent.source {
            SubagentSource::Source { source, .. } => !is_owned_source(source),
            _ => true,
        });

    let skills: Vec<SkillEntry> = snapshot
        .skills
        .iter()
        .map(|component| skill_entry_from_component(component, &source_id, &snapshot.revision))
        .collect();
    let rules: Vec<RuleEntry> = snapshot
        .rules
        .iter()
        .map(|component| rule_entry_from_component(component, &source_id, &snapshot.revision))
        .collect();
    let subagents: Vec<SubagentEntry> = snapshot
        .subagents
        .iter()
        .map(|component| subagent_entry_from_component(component, &source_id, &snapshot.revision))
        .collect();
    manifest.skills.extend(skills.clone());
    manifest.rules.extend(rules.clone());
    manifest.subagents.extend(subagents.clone());
    manifest.skills.sort_by(|a, b| a.name.cmp(&b.name));
    manifest.rules.sort_by(|a, b| a.slug.cmp(&b.slug));
    manifest.subagents.sort_by(|a, b| a.name.cmp(&b.name));

    let manifest_toml = manifest.to_toml_string()?;
    txn.write_atomic(
        &paths.reality_manifest_file(reality_name),
        manifest_toml.as_bytes(),
    )?;
    let (refreshed_workspaces, refreshed_global, collisions) =
        reconcile_reality_projections_txn(paths, reality_name, &txn, ui)?;
    txn.commit();

    let plugin_name = plugin_display_name(&descriptor, snapshot.plugin_name.as_deref());
    Ok(PluginAddResult {
        declaration_id: source_id,
        source_id: identity,
        descriptor,
        plugin_name,
        plugin_description: snapshot.plugin_description.clone(),
        revision: snapshot.revision.clone(),
        snapshot_hash: snapshot.snapshot_hash.clone(),
        status: resolved.status.as_str().to_string(),
        warning: resolved.warning.clone(),
        reused_snapshot: resolved.reused_snapshot,
        skills,
        rules,
        subagents,
        refreshed_workspaces,
        refreshed_global,
        collisions,
    })
}

fn describe_skill_source_for_error(source: &SkillSource) -> &'static str {
    match source {
        SkillSource::Manual { .. } => "manual",
        SkillSource::Editable { .. } => "editable",
        SkillSource::Source { .. } => "another source",
    }
}

fn describe_rule_source_for_error(source: &RuleSource) -> &'static str {
    match source {
        RuleSource::Manual { .. } => "manual",
        RuleSource::Editable { .. } => "editable",
        RuleSource::Source { .. } => "another source",
    }
}

fn describe_subagent_source_for_error(source: &SubagentSource) -> &'static str {
    match source {
        SubagentSource::Manual { .. } => "manual",
        SubagentSource::Editable { .. } => "editable",
        SubagentSource::Source { .. } => "another source",
    }
}

pub fn resolve_plugin_declaration(
    paths: &XdgPaths,
    manifest: &RealityManifest,
    query: &str,
) -> Result<Option<(SourceDeclaration, String)>> {
    let mut candidates = Vec::new();
    for declaration in &manifest.sources {
        let SourceDeclaration::Plugin { .. } = declaration else {
            continue;
        };
        let descriptor = declaration.descriptor();
        let snapshot_name =
            latest_snapshot_plugin_metadata(paths, &descriptor).and_then(|(name, _)| name);
        let display = plugin_display_name(&descriptor, snapshot_name.as_deref());
        candidates.push((declaration.clone(), display));
    }
    if let Some((declaration, display)) = candidates
        .iter()
        .find(|(declaration, _)| declaration.id() == query)
    {
        return Ok(Some((declaration.clone(), display.clone())));
    }
    if let Some((declaration, display)) = candidates
        .iter()
        .find(|(declaration, _)| declaration.descriptor().identity() == query)
    {
        return Ok(Some((declaration.clone(), display.clone())));
    }
    let matches: Vec<_> = candidates
        .iter()
        .filter(|(_, display)| display == query)
        .cloned()
        .collect();
    match matches.len() {
        0 => Ok(None),
        1 => Ok(Some(matches.into_iter().next().unwrap())),
        _ => {
            let labels = matches
                .iter()
                .map(|(declaration, _)| declaration.id().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            bail!(
                "plugin source name '{}' is ambiguous; matching sources: {}",
                query,
                labels
            )
        }
    }
}

pub fn list_plugins(paths: &XdgPaths, reality_name: &str) -> Result<Vec<PluginStatusJson>> {
    let manifest = RealityManifest::load(paths, reality_name)?;
    let registry = load_registry(paths).ok();
    let mut plugins = Vec::new();
    for declaration in &manifest.sources {
        let SourceDeclaration::Plugin {
            url,
            path,
            git_ref,
            subpath,
            components,
            ..
        } = declaration
        else {
            continue;
        };
        let descriptor = declaration.descriptor();
        let identity = descriptor.identity();
        let snapshot_metadata = latest_snapshot_plugin_metadata(paths, &descriptor);
        let snapshot_name = snapshot_metadata
            .as_ref()
            .and_then(|(name, _)| name.clone());
        let snapshot_description = snapshot_metadata
            .as_ref()
            .and_then(|(_, description)| description.clone());
        let name = plugin_display_name(&descriptor, snapshot_name.as_deref());
        let skills: Vec<String> = manifest
            .skills
            .iter()
            .filter(|skill| match &skill.source {
                SkillSource::Source { source, .. } => {
                    source == declaration.id() || entry_source_is_same(&manifest, source, &identity)
                }
                _ => false,
            })
            .map(|skill| skill.name.clone())
            .collect();
        let rules: Vec<String> = manifest
            .rules
            .iter()
            .filter(|rule| match &rule.source {
                RuleSource::Source { source, .. } => {
                    source == declaration.id() || entry_source_is_same(&manifest, source, &identity)
                }
                _ => false,
            })
            .map(|rule| rule.slug.clone())
            .collect();
        let subagents: Vec<String> = manifest
            .subagents
            .iter()
            .filter(|subagent| match &subagent.source {
                SubagentSource::Source { source, .. } => {
                    source == declaration.id() || entry_source_is_same(&manifest, source, &identity)
                }
                _ => false,
            })
            .map(|subagent| subagent.name.clone())
            .collect();
        let counts = PluginComponentCounts::new(skills.len(), rules.len(), subagents.len());
        let (revision, snapshot_hash, status, cached, warning, resolved_at) = match registry
            .as_ref()
            .and_then(|registry| registry.find(&descriptor))
        {
            Some(entry) => (
                Some(entry.latest.revision.clone()),
                Some(entry.latest.snapshot_hash.clone()),
                entry.latest.status.as_str().to_string(),
                snapshot_cache_exists(paths, &descriptor, &entry.latest.snapshot_hash),
                entry.latest.warning.clone(),
                entry.latest.resolved_at.clone(),
            ),
            None => (None, None, "not-cached".to_string(), false, None, None),
        };
        let components_json = PluginComponentsJson {
            skills: skills.clone(),
            rules: rules.clone(),
            subagents: subagents.clone(),
            counts: counts.clone(),
        };
        plugins.push(PluginStatusJson {
            name,
            id: declaration.id().to_string(),
            source_id: identity,
            kind: "plugin".to_string(),
            lifecycle: ContentLifecycle::External.as_str().to_string(),
            url: url.clone(),
            path: path.clone(),
            git_ref: git_ref.clone(),
            subpath: subpath.clone(),
            component_filter: components.clone(),
            skills,
            rules,
            subagents,
            components: components_json,
            component_counts: counts,
            revision,
            snapshot_hash,
            description: snapshot_description,
            status,
            cached,
            warning,
            resolved_at,
        });
    }
    Ok(plugins)
}

pub fn remove_plugin<U: Ui>(
    paths: &XdgPaths,
    reality_name: &str,
    query: &str,
    ui: &U,
) -> Result<PluginRemoveResult> {
    let mut manifest = RealityManifest::load(paths, reality_name)?;
    let Some((declaration, plugin_name)) = resolve_plugin_declaration(paths, &manifest, query)?
    else {
        let available: Vec<String> = manifest
            .sources
            .iter()
            .filter_map(|declaration| match declaration {
                SourceDeclaration::Plugin { .. } => {
                    let descriptor = declaration.descriptor();
                    let snapshot_name = latest_snapshot_plugin_metadata(paths, &descriptor)
                        .and_then(|(name, _)| name);
                    Some(plugin_display_name(&descriptor, snapshot_name.as_deref()))
                }
                _ => None,
            })
            .collect();
        let available_note = if available.is_empty() {
            "no plugin sources are installed".to_string()
        } else {
            format!("available plugin sources: {}", available.join(", "))
        };
        bail!(
            "plugin source '{}' not found in Reality '{}' ({})",
            query,
            reality_name,
            available_note
        );
    };
    let declaration_id = declaration.id().to_string();
    let identity = declaration.descriptor().identity();
    let owned_source_ids: BTreeSet<String> = manifest
        .sources
        .iter()
        .filter(|declaration| {
            declaration.id() == declaration_id || declaration.descriptor().identity() == identity
        })
        .map(|declaration| declaration.id().to_string())
        .collect();

    let mut removed_skills = Vec::new();
    manifest.skills.retain(|skill| {
        let remove = match &skill.source {
            SkillSource::Source { source, .. } => owned_source_ids.contains(source),
            _ => false,
        };
        if remove {
            removed_skills.push(skill.name.clone());
        }
        !remove
    });
    let mut removed_rules = Vec::new();
    manifest.rules.retain(|rule| {
        let remove = match &rule.source {
            RuleSource::Source { source, .. } => owned_source_ids.contains(source),
            _ => false,
        };
        if remove {
            removed_rules.push(rule.slug.clone());
        }
        !remove
    });
    let mut removed_subagents = Vec::new();
    manifest.subagents.retain(|subagent| {
        let remove = match &subagent.source {
            SubagentSource::Source { source, .. } => owned_source_ids.contains(source),
            _ => false,
        };
        if remove {
            removed_subagents.push(subagent.name.clone());
        }
        !remove
    });
    manifest.sources.retain(|declaration| {
        declaration.id() != declaration_id && declaration.descriptor().identity() != identity
    });
    manifest.prune_unused_sources();

    let txn = StoreTxn::new();
    let manifest_toml = manifest.to_toml_string()?;
    txn.write_atomic(
        &paths.reality_manifest_file(reality_name),
        manifest_toml.as_bytes(),
    )?;
    let (reconciled_workspaces, reconciled_global, collisions) =
        reconcile_reality_projections_txn(paths, reality_name, &txn, ui)?;
    txn.commit();

    Ok(PluginRemoveResult {
        declaration_id,
        source_id: identity,
        plugin_name,
        removed_skills,
        removed_rules,
        removed_subagents,
        reconciled_workspaces,
        reconciled_global,
        collisions,
    })
}
