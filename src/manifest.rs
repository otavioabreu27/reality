use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::XdgPaths;
use crate::domain::{
    utc_now_rfc3339, validate_reality_name, write_atomic, DomainError, RealityManifest, RuleEntry,
    RuleSource, SkillEntry, SkillSource,
};
use crate::git_source::{
    normalize_git_url, short_sha, CommitSnapshot, DiscoveredSkill, GitResolver,
};
use crate::global::reconcile_global_projection;
use crate::projection::reconcile_all_bound_workspaces;
use crate::rules::resolve_rule_path;
use crate::store::{store_skill_dir, validate_skill_name};
use crate::ui::Ui;

/// Canonical filename for a project's portable Reality Manifest.
pub const MANIFEST_FILE_NAME: &str = "reality.toml";

/// Discover the nearest regular `reality.toml` starting in `start_dir` and walking
/// ancestors up to the nearest Git repository root (or the filesystem root outside Git).
pub fn discover_manifest_path(start_dir: &Path) -> Result<PathBuf> {
    let start = start_dir.canonicalize().with_context(|| {
        format!(
            "failed to resolve start directory for Reality Manifest discovery: {}",
            start_dir.display()
        )
    })?;
    let git_root = find_git_root(&start);
    let mut current = Some(start.as_path());
    while let Some(dir) = current {
        let candidate = dir.join(MANIFEST_FILE_NAME);
        if candidate.is_file() {
            return Ok(candidate);
        }
        if git_root.as_deref() == Some(dir) || dir.parent().is_none() {
            break;
        }
        current = dir.parent();
    }
    match git_root {
        Some(root) => bail!(
            "no reality.toml found from {} up to Git repository root {}; add a reality.toml at the project root or pass --from-file <path>",
            start.display(),
            root.display()
        ),
        None => bail!(
            "no reality.toml found from {} up to the filesystem root (outside a Git repository); add a reality.toml at the project root or pass --from-file <path>",
            start.display()
        ),
    }
}

fn find_git_root(start: &Path) -> Option<PathBuf> {
    let mut current = Some(start);
    while let Some(dir) = current {
        if dir.join(".git").symlink_metadata().is_ok() {
            return Some(dir.to_path_buf());
        }
        current = dir.parent();
    }
    None
}

/// Portable, declarative Reality Manifest stored in a project's `reality.toml`.
///
/// This schema is intentionally separate from runtime Reality state: it never contains
/// `created_at`, `resolved_path`, or machine-local Skill Store/cache paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableManifest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<PortableSkill>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<PortableRule>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PortableSkillKind {
    Git,
    LocalStore,
    Editable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableSkill {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub kind: PortableSkillKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PortableRuleKind {
    #[serde(alias = "stored")]
    Store,
    Editable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableRule {
    pub slug: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PortableRuleKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl PortableManifest {
    pub fn parse_str(raw: &str, source_label: &str) -> Result<Self> {
        let value: toml::Value = toml::from_str(raw)
            .with_context(|| format!("failed to parse manifest {source_label}"))?;
        Self::from_value(value, source_label)
    }

    pub fn from_value(mut value: toml::Value, source_label: &str) -> Result<Self> {
        let Some(table) = value.as_table_mut() else {
            bail!("failed to parse manifest {source_label}: expected a top-level table");
        };

        if table.contains_key("extends") {
            bail!(
                "manifest '{source_label}' contains unsupported field 'extends': realities are strictly closed without runtime inheritance (ADR-0002). Use `rlt create <name> --from <source>` to clone instead."
            );
        }

        if let Some(skills) = table.get_mut("skills") {
            normalize_entry_tables(skills, true, source_label)?;
        }
        if let Some(rules) = table.get_mut("rules") {
            normalize_entry_tables(rules, false, source_label)?;
        }

        value
            .try_into::<Self>()
            .with_context(|| format!("failed to parse manifest {source_label}"))
    }

    pub fn to_toml_string(&self) -> Result<String> {
        let mut raw =
            toml::to_string_pretty(self).context("failed to serialize portable manifest")?;
        if !raw.ends_with('\n') {
            raw.push('\n');
        }
        Ok(raw)
    }
}

/// Normalize legacy nested `source` tables into flat portable entry fields and infer
/// omitted skill source kinds from their descriptor fields.
fn normalize_entry_tables(
    value: &mut toml::Value,
    is_skill: bool,
    source_label: &str,
) -> Result<()> {
    let Some(entries) = value.as_array_mut() else {
        bail!("failed to parse manifest {source_label}: expected an array of tables");
    };
    for entry in entries.iter_mut() {
        let Some(table) = entry.as_table_mut() else {
            bail!("failed to parse manifest {source_label}: expected an array-of-tables entry");
        };
        if let Some(source_value) = table.remove("source") {
            let Some(source_table) = source_value.as_table() else {
                bail!("failed to parse manifest {source_label}: source must be a table");
            };
            for (key, value) in source_table {
                table.insert(key.clone(), value.clone());
            }
        }
        if is_skill {
            if !table.contains_key("kind") {
                let inferred = if table.contains_key("url") {
                    Some("git")
                } else if table.contains_key("origin") {
                    Some("local-store")
                } else if table.contains_key("path") {
                    Some("editable")
                } else {
                    None
                };
                if let Some(kind) = inferred {
                    table.insert("kind".to_string(), toml::Value::String(kind.to_string()));
                }
            } else if table.get("kind").and_then(toml::Value::as_str) == Some("store") {
                table.insert(
                    "kind".to_string(),
                    toml::Value::String("local-store".to_string()),
                );
            }
        } else if table.get("kind").and_then(toml::Value::as_str) == Some("stored") {
            table.insert("kind".to_string(), toml::Value::String("store".to_string()));
        }
    }
    Ok(())
}

/// Build a portable Reality Manifest from internal runtime state.
///
/// Local/editable paths are emitted relative to `base_dir` (the output file's parent
/// directory, or the current working directory for stdout). Stored rules are inlined as
/// Markdown content. Missing local sources or unreadable stored rules fail clearly.
pub fn export_reality(
    paths: &XdgPaths,
    reality: &RealityManifest,
    base_dir: &Path,
) -> Result<PortableManifest> {
    let base = absolute_normalized(base_dir)?;
    let mut skills = Vec::with_capacity(reality.skills.len());
    for skill in &reality.skills {
        let portable = match &skill.source {
            SkillSource::Git {
                url,
                subpath,
                git_ref,
                commit,
                content_hash,
            } => {
                if url.trim().is_empty() {
                    bail!("cannot export skill '{}': git url is empty", skill.name);
                }
                if commit.trim().is_empty() {
                    bail!("cannot export skill '{}': git commit is empty", skill.name);
                }
                PortableSkill {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    kind: PortableSkillKind::Git,
                    url: Some(url.clone()),
                    subpath: subpath.clone(),
                    git_ref: git_ref.clone(),
                    commit: Some(commit.clone()),
                    content_hash: content_hash.clone(),
                    origin: None,
                    path: None,
                }
            }
            SkillSource::LocalStore {
                origin,
                content_hash,
            } => {
                let label = format!("local-store skill '{}' source path", skill.name);
                let origin = canonical_local_source(origin, &label, true)?;
                let relative = relative_path(&base, &origin)
                    .with_context(|| format!("cannot export skill '{}'", skill.name))?;
                PortableSkill {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    kind: PortableSkillKind::LocalStore,
                    url: None,
                    subpath: None,
                    git_ref: None,
                    commit: None,
                    content_hash: content_hash.clone(),
                    origin: Some(relative),
                    path: None,
                }
            }
            SkillSource::Editable { path } => {
                let label = format!("editable skill '{}' source path", skill.name);
                let source = canonical_local_source(path, &label, true)?;
                let relative = relative_path(&base, &source)
                    .with_context(|| format!("cannot export skill '{}'", skill.name))?;
                PortableSkill {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    kind: PortableSkillKind::Editable,
                    url: None,
                    subpath: None,
                    git_ref: None,
                    commit: None,
                    content_hash: None,
                    origin: None,
                    path: Some(relative),
                }
            }
        };
        skills.push(portable);
    }

    let mut rules = Vec::with_capacity(reality.rules.len());
    for rule in &reality.rules {
        let portable = match &rule.source {
            RuleSource::Store { content_hash, .. } => {
                let rule_path = resolve_rule_path(paths, &reality.name, rule);
                if !rule_path.is_file() {
                    bail!(
                        "cannot export stored rule '{}': content file does not exist: {}",
                        rule.slug,
                        rule_path.display()
                    );
                }
                let content = fs::read_to_string(&rule_path).with_context(|| {
                    format!(
                        "cannot export stored rule '{}': failed to read {}",
                        rule.slug,
                        rule_path.display()
                    )
                })?;
                PortableRule {
                    slug: rule.slug.clone(),
                    description: rule.description.clone(),
                    kind: None,
                    content: Some(content),
                    content_hash: content_hash.clone(),
                    path: None,
                }
            }
            RuleSource::Editable { path } => {
                let label = format!("editable rule '{}' source path", rule.slug);
                let source = canonical_local_source(path, &label, false)?;
                let relative = relative_path(&base, &source)
                    .with_context(|| format!("cannot export rule '{}'", rule.slug))?;
                PortableRule {
                    slug: rule.slug.clone(),
                    description: rule.description.clone(),
                    kind: None,
                    content: None,
                    content_hash: None,
                    path: Some(relative),
                }
            }
        };
        rules.push(portable);
    }

    Ok(PortableManifest {
        name: reality.name.clone(),
        description: reality.description.clone(),
        skills,
        rules,
    })
}

struct PreparedReality {
    skills: Vec<SkillEntry>,
    rules: Vec<RuleEntry>,
    stored_rule_contents: Vec<(String, Vec<u8>)>,
}

/// Create a new Reality from a portable Reality Manifest file.
///
/// Parses/validates the manifest and resolves/prepares all sources before mutating installed
/// state, then commits the Reality atomically so failures leave no partial Reality.
pub fn create_from_manifest<U: Ui>(
    paths: &XdgPaths,
    target_name: Option<&str>,
    manifest_path: &Path,
    description_override: Option<String>,
    replace: bool,
    ui: &U,
) -> Result<RealityManifest> {
    let raw = fs::read_to_string(manifest_path)
        .with_context(|| format!("failed to read manifest file {}", manifest_path.display()))?;
    let portable = PortableManifest::parse_str(&raw, &manifest_path.display().to_string())?;
    let canonical_manifest = manifest_path.canonicalize().with_context(|| {
        format!(
            "failed to resolve manifest path {}",
            manifest_path.display()
        )
    })?;
    let manifest_dir = canonical_manifest.parent().ok_or_else(|| {
        anyhow!(
            "manifest path has no parent directory: {}",
            manifest_path.display()
        )
    })?;

    validate_portable_manifest(&portable, manifest_dir, manifest_path)?;

    let resolved_name = target_name.unwrap_or(&portable.name);
    validate_reality_name(resolved_name)?;
    let existing = if paths.reality_manifest_file(resolved_name).exists() {
        if !replace {
            return Err(DomainError::RealityAlreadyExists(resolved_name.to_string()).into());
        }
        Some(RealityManifest::load(paths, resolved_name)?)
    } else {
        None
    };

    paths.ensure_dirs()?;
    let prepared = prepare_reality(paths, &portable, manifest_dir, resolved_name, ui)?;
    match existing {
        None => commit_prepared_reality(
            paths,
            resolved_name,
            description_override.or(portable.description),
            prepared,
        ),
        Some(existing) => {
            let description = description_override
                .or(portable.description)
                .or(existing.description);
            let manifest = replace_prepared_reality(
                paths,
                resolved_name,
                existing.created_at,
                description,
                prepared,
            )?;
            reconcile_all_bound_workspaces(paths, resolved_name)?;
            reconcile_global_projection(paths, resolved_name)?;
            Ok(manifest)
        }
    }
}

fn validate_portable_manifest(
    manifest: &PortableManifest,
    manifest_dir: &Path,
    manifest_path: &Path,
) -> Result<()> {
    validate_reality_name(&manifest.name).with_context(|| {
        format!(
            "invalid manifest {}: invalid Reality name",
            manifest_path.display()
        )
    })?;

    let mut seen_skills = BTreeSet::new();
    for skill in &manifest.skills {
        if skill.name.trim().is_empty() {
            bail!(
                "invalid manifest {}: skill entry has an empty name",
                manifest_path.display()
            );
        }
        validate_skill_name(&skill.name).with_context(|| {
            format!(
                "invalid manifest {}: invalid skill entry '{}'",
                manifest_path.display(),
                skill.name
            )
        })?;
        if !seen_skills.insert(skill.name.as_str()) {
            bail!(
                "invalid manifest {}: duplicate skill entry '{}'",
                manifest_path.display(),
                skill.name
            );
        }

        match skill.kind {
            PortableSkillKind::Git => {
                if skill.origin.is_some() || skill.path.is_some() {
                    bail!(
                        "invalid manifest {}: git skill '{}' cannot specify local path fields",
                        manifest_path.display(),
                        skill.name
                    );
                }
                let url = skill.url.as_deref().unwrap_or("");
                if url.trim().is_empty() {
                    bail!(
                        "invalid manifest {}: skill '{}' has incomplete git source: url is required",
                        manifest_path.display(),
                        skill.name
                    );
                }
                for (field, value) in [
                    ("subpath", &skill.subpath),
                    ("git_ref", &skill.git_ref),
                    ("commit", &skill.commit),
                    ("content_hash", &skill.content_hash),
                ] {
                    if let Some(value) = value {
                        if value.trim().is_empty() {
                            bail!(
                                "invalid manifest {}: skill '{}' has incomplete git source: {} cannot be empty",
                                manifest_path.display(),
                                skill.name,
                                field
                            );
                        }
                    }
                }
            }
            PortableSkillKind::LocalStore => {
                if skill.url.is_some()
                    || skill.subpath.is_some()
                    || skill.git_ref.is_some()
                    || skill.commit.is_some()
                    || skill.path.is_some()
                {
                    bail!(
                        "invalid manifest {}: local-store skill '{}' cannot specify git or editable fields",
                        manifest_path.display(),
                        skill.name
                    );
                }
                let origin = match skill.origin.as_deref() {
                    Some(origin) if !origin.trim().is_empty() => origin,
                    Some(_) => bail!(
                        "invalid manifest {}: local-store skill '{}' origin cannot be empty",
                        manifest_path.display(),
                        skill.name
                    ),
                    None => bail!(
                        "invalid manifest {}: local-store skill '{}' requires origin",
                        manifest_path.display(),
                        skill.name
                    ),
                };
                validate_local_source(
                    &format!(
                        "invalid manifest {}: skill '{}' local-store source",
                        manifest_path.display(),
                        skill.name
                    ),
                    manifest_dir,
                    origin,
                    true,
                )?;
            }
            PortableSkillKind::Editable => {
                if skill.url.is_some()
                    || skill.subpath.is_some()
                    || skill.git_ref.is_some()
                    || skill.commit.is_some()
                    || skill.origin.is_some()
                {
                    bail!(
                        "invalid manifest {}: editable skill '{}' cannot specify git or local-store fields",
                        manifest_path.display(),
                        skill.name
                    );
                }
                let path = match skill.path.as_deref() {
                    Some(path) if !path.trim().is_empty() => path,
                    Some(_) => bail!(
                        "invalid manifest {}: editable skill '{}' path cannot be empty",
                        manifest_path.display(),
                        skill.name
                    ),
                    None => bail!(
                        "invalid manifest {}: editable skill '{}' requires path",
                        manifest_path.display(),
                        skill.name
                    ),
                };
                validate_local_source(
                    &format!(
                        "invalid manifest {}: skill '{}' editable source",
                        manifest_path.display(),
                        skill.name
                    ),
                    manifest_dir,
                    path,
                    true,
                )?;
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
        validate_rule_slug(&rule.slug).with_context(|| {
            format!(
                "invalid manifest {}: invalid rule entry '{}'",
                manifest_path.display(),
                rule.slug
            )
        })?;
        if !seen_rules.insert(rule.slug.as_str()) {
            bail!(
                "invalid manifest {}: duplicate rule entry '{}'",
                manifest_path.display(),
                rule.slug
            );
        }

        match rule.kind {
            Some(PortableRuleKind::Store) => {
                if rule.path.is_some() {
                    bail!(
                        "invalid manifest {}: stored rule '{}' cannot specify a path",
                        manifest_path.display(),
                        rule.slug
                    );
                }
                match rule.content.as_deref() {
                    Some(content) if !content.trim().is_empty() => {}
                    Some(_) => bail!(
                        "invalid manifest {}: invalid stored rule '{}': content cannot be empty",
                        manifest_path.display(),
                        rule.slug
                    ),
                    None => bail!(
                        "invalid manifest {}: stored rule '{}' is missing inline content",
                        manifest_path.display(),
                        rule.slug
                    ),
                }
            }
            Some(PortableRuleKind::Editable) => {
                if rule.content.is_some() {
                    bail!(
                        "invalid manifest {}: editable rule '{}' cannot specify inline content",
                        manifest_path.display(),
                        rule.slug
                    );
                }
                let path = match rule.path.as_deref() {
                    Some(path) if !path.trim().is_empty() => path,
                    Some(_) => bail!(
                        "invalid manifest {}: editable rule '{}' path cannot be empty",
                        manifest_path.display(),
                        rule.slug
                    ),
                    None => bail!(
                        "invalid manifest {}: editable rule '{}' requires path",
                        manifest_path.display(),
                        rule.slug
                    ),
                };
                validate_local_source(
                    &format!(
                        "invalid manifest {}: rule '{}' editable source",
                        manifest_path.display(),
                        rule.slug
                    ),
                    manifest_dir,
                    path,
                    false,
                )?;
            }
            None => match (rule.content.as_deref(), rule.path.as_deref()) {
                (Some(content), None) => {
                    if content.trim().is_empty() {
                        bail!(
                            "invalid manifest {}: invalid stored rule '{}': content cannot be empty",
                            manifest_path.display(),
                            rule.slug
                        );
                    }
                }
                (None, Some(path)) => {
                    if path.trim().is_empty() {
                        bail!(
                            "invalid manifest {}: editable rule '{}' path cannot be empty",
                            manifest_path.display(),
                            rule.slug
                        );
                    }
                    validate_local_source(
                        &format!(
                            "invalid manifest {}: rule '{}' editable source",
                            manifest_path.display(),
                            rule.slug
                        ),
                        manifest_dir,
                        path,
                        false,
                    )?;
                }
                (Some(_), Some(_)) => bail!(
                    "invalid manifest {}: rule '{}' cannot specify both inline content and an editable path",
                    manifest_path.display(),
                    rule.slug
                ),
                (None, None) => bail!(
                    "invalid manifest {}: rule '{}' is missing inline content or an editable path",
                    manifest_path.display(),
                    rule.slug
                ),
            },
        }
    }

    Ok(())
}

fn validate_rule_slug(slug: &str) -> Result<()> {
    if slug.is_empty() {
        bail!("rule slug cannot be empty");
    }
    if slug.len() > 64 {
        bail!("invalid rule slug '{slug}': must be 64 characters or fewer");
    }
    let mut chars = slug.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_alphanumeric() {
        bail!("invalid rule slug '{slug}': must start with an ASCII letter or digit");
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("invalid rule slug '{slug}': only ASCII letters, digits, '-', and '_' are allowed");
    }
    Ok(())
}

fn validate_local_source(
    label: &str,
    manifest_dir: &Path,
    raw: &str,
    expect_dir: bool,
) -> Result<PathBuf> {
    let joined = resolve_manifest_local_path(manifest_dir, raw);
    if !joined.exists() {
        bail!("{label} path does not exist: {}", joined.display());
    }
    if expect_dir && !joined.is_dir() {
        bail!("{label} path is not a directory: {}", joined.display());
    }
    if !expect_dir && !joined.is_file() {
        bail!("{label} path is not a file: {}", joined.display());
    }
    Ok(joined)
}

fn resolve_manifest_local_path(manifest_dir: &Path, raw: &str) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        manifest_dir.join(path)
    }
}

fn prepare_reality<U: Ui>(
    paths: &XdgPaths,
    manifest: &PortableManifest,
    manifest_dir: &Path,
    target_name: &str,
    ui: &U,
) -> Result<PreparedReality> {
    let config = paths.load_config()?;
    let base_url = config.effective_git_base_url();
    let mut resolver = GitResolver::new();

    enum PendingSkill {
        Ready(SkillEntry),
        LocalStore {
            name: String,
            description: Option<String>,
            source: PathBuf,
        },
    }

    let mut pending_skills = Vec::with_capacity(manifest.skills.len());
    for skill in &manifest.skills {
        match skill.kind {
            PortableSkillKind::Git => {
                let raw_url = skill.url.as_deref().unwrap_or("");
                let url = normalize_git_url(raw_url, &base_url)?;
                let (snapshot, _reused) = resolver.resolve(
                    paths,
                    &url,
                    skill.commit.as_deref(),
                    skill.git_ref.as_deref(),
                    ui,
                )?;
                let discovered = select_discovered_skill(
                    &snapshot,
                    &skill.name,
                    skill.subpath.as_deref(),
                    &url,
                )?;
                pending_skills.push(PendingSkill::Ready(SkillEntry {
                    name: skill.name.clone(),
                    description: skill
                        .description
                        .clone()
                        .or_else(|| Some(discovered.description.clone())),
                    source: SkillSource::Git {
                        url: snapshot.url.clone(),
                        subpath: discovered.subpath.clone(),
                        git_ref: skill.git_ref.clone(),
                        commit: snapshot.commit.clone(),
                        content_hash: Some(discovered.content_hash.clone()),
                    },
                    resolved_path: Some(discovered.store_path.clone()),
                }));
            }
            PortableSkillKind::LocalStore => {
                let raw = skill.origin.as_deref().unwrap_or("");
                let source = resolve_manifest_local_path(manifest_dir, raw)
                    .canonicalize()
                    .with_context(|| {
                        format!(
                            "skill '{}' local-store source path does not exist: {}",
                            skill.name,
                            resolve_manifest_local_path(manifest_dir, raw).display()
                        )
                    })?;
                pending_skills.push(PendingSkill::LocalStore {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    source,
                });
            }
            PortableSkillKind::Editable => {
                let raw = skill.path.as_deref().unwrap_or("");
                let source = resolve_manifest_local_path(manifest_dir, raw)
                    .canonicalize()
                    .with_context(|| {
                        format!(
                            "skill '{}' editable source path does not exist: {}",
                            skill.name,
                            resolve_manifest_local_path(manifest_dir, raw).display()
                        )
                    })?;
                pending_skills.push(PendingSkill::Ready(SkillEntry {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    source: SkillSource::Editable {
                        path: source.clone(),
                    },
                    resolved_path: Some(source),
                }));
            }
        }
    }
    let mut rules = Vec::with_capacity(manifest.rules.len());
    let mut stored_rule_contents = Vec::new();
    for rule in &manifest.rules {
        let entry = match rule.kind {
            Some(PortableRuleKind::Store) => {
                prepare_stored_rule(paths, target_name, rule, &mut stored_rule_contents)
            }
            Some(PortableRuleKind::Editable) => prepare_editable_rule(manifest_dir, rule)?,
            None => match (rule.content.as_deref(), rule.path.as_deref()) {
                (Some(_), None) => {
                    prepare_stored_rule(paths, target_name, rule, &mut stored_rule_contents)
                }
                (None, Some(_)) => prepare_editable_rule(manifest_dir, rule)?,
                _ => unreachable!("validated rule shape"),
            },
        };
        rules.push(entry);
    }
    rules.sort_by(|a, b| a.slug.cmp(&b.slug));

    // Materialize local-store skills only after every source has been resolved and all
    // local paths and rule entries have been validated, so preparation failures do not
    // leave partial artifacts or mutate existing Reality state.
    let mut skills = Vec::with_capacity(pending_skills.len());
    for pending in pending_skills {
        match pending {
            PendingSkill::Ready(entry) => skills.push(entry),
            PendingSkill::LocalStore {
                name,
                description,
                source,
            } => {
                let stored = store_skill_dir(paths, &name, &source)?;
                skills.push(SkillEntry {
                    name,
                    description,
                    source: SkillSource::LocalStore {
                        origin: source,
                        content_hash: Some(stored.content_hash),
                    },
                    resolved_path: Some(stored.store_path),
                });
            }
        }
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(PreparedReality {
        skills,
        rules,
        stored_rule_contents,
    })
}

fn prepare_stored_rule(
    paths: &XdgPaths,
    target_name: &str,
    rule: &PortableRule,
    stored_rule_contents: &mut Vec<(String, Vec<u8>)>,
) -> RuleEntry {
    let content = rule.content.as_deref().unwrap_or("").as_bytes().to_vec();
    let stored_path = paths
        .reality_rules_dir(target_name)
        .join(format!("{}.md", rule.slug));
    let content_hash = sha256_content_hash(&content);
    stored_rule_contents.push((rule.slug.clone(), content));
    RuleEntry {
        slug: rule.slug.clone(),
        description: rule.description.clone(),
        source: RuleSource::Store {
            origin: stored_path.clone(),
            content_hash: Some(content_hash),
        },
        resolved_path: Some(stored_path),
    }
}

fn prepare_editable_rule(manifest_dir: &Path, rule: &PortableRule) -> Result<RuleEntry> {
    let raw = rule.path.as_deref().unwrap_or("");
    let source = resolve_manifest_local_path(manifest_dir, raw)
        .canonicalize()
        .with_context(|| {
            format!(
                "rule '{}' editable source path does not exist: {}",
                rule.slug,
                resolve_manifest_local_path(manifest_dir, raw).display()
            )
        })?;
    Ok(RuleEntry {
        slug: rule.slug.clone(),
        description: rule.description.clone(),
        source: RuleSource::Editable {
            path: source.clone(),
        },
        resolved_path: Some(source),
    })
}

fn select_discovered_skill<'a>(
    snapshot: &'a CommitSnapshot,
    name: &str,
    subpath: Option<&str>,
    url: &str,
) -> Result<&'a DiscoveredSkill> {
    let available = || {
        snapshot
            .skills
            .iter()
            .map(|skill| match &skill.subpath {
                Some(subpath) => format!("{} ({})", skill.name, subpath),
                None => skill.name.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };

    if let Some(subpath) = subpath {
        let needle = normalize_subpath(subpath);
        if let Some(found) = snapshot.skills.iter().find(|skill| {
            skill.name == name
                && normalize_subpath(skill.subpath.as_deref().unwrap_or("")) == needle
        }) {
            return Ok(found);
        }
        bail!(
            "skill '{}' at subpath '{}' not found in repository '{}' at commit {}: Available skills: {}",
            name,
            subpath,
            url,
            short_sha(&snapshot.commit),
            available()
        );
    }

    if let Some(found) = snapshot.skills.iter().find(|skill| skill.name == name) {
        return Ok(found);
    }
    bail!(
        "skill '{}' not found in repository '{}' at commit {}: Available skills: {}",
        name,
        url,
        short_sha(&snapshot.commit),
        available()
    )
}

fn normalize_subpath(raw: &str) -> String {
    let mut normalized = raw.trim().replace('\\', "/");
    while let Some(rest) = normalized.strip_prefix("./") {
        normalized = rest.to_string();
    }
    let trimmed = normalized.trim_matches('/').to_string();
    if trimmed == "." {
        String::new()
    } else {
        trimmed
    }
}

struct CleanupGuard {
    path: PathBuf,
    committed: bool,
}

impl Drop for CleanupGuard {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn temporary_reality_dir(paths: &XdgPaths, target_name: &str) -> Result<(PathBuf, CleanupGuard)> {
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    let temp_dir = paths
        .realities_dir()
        .join(format!(".tmp-{target_name}-{pid}-{nanos}"));
    let guard = CleanupGuard {
        path: temp_dir.clone(),
        committed: false,
    };
    fs::create_dir_all(&temp_dir).with_context(|| {
        format!(
            "failed to create temporary reality directory {}",
            temp_dir.display()
        )
    })?;
    Ok((temp_dir, guard))
}

fn write_reality_tree(
    temp_dir: &Path,
    manifest: &RealityManifest,
    stored_rule_contents: &[(String, Vec<u8>)],
) -> Result<()> {
    let manifest_toml = manifest.to_toml_string()?;
    for (slug, content) in stored_rule_contents {
        let rule_path = temp_dir.join("rules").join(format!("{slug}.md"));
        write_atomic(&rule_path, content)?;
    }
    write_atomic(&temp_dir.join("reality.toml"), manifest_toml.as_bytes())?;
    Ok(())
}

fn commit_prepared_reality(
    paths: &XdgPaths,
    target_name: &str,
    description: Option<String>,
    prepared: PreparedReality,
) -> Result<RealityManifest> {
    let PreparedReality {
        skills,
        rules,
        stored_rule_contents,
    } = prepared;
    let manifest = RealityManifest {
        name: target_name.to_string(),
        description,
        created_at: utc_now_rfc3339(),
        skills,
        rules,
    };
    let (temp_dir, mut guard) = temporary_reality_dir(paths, target_name)?;
    write_reality_tree(&temp_dir, &manifest, &stored_rule_contents)?;

    let final_dir = paths.reality_dir(target_name);
    fs::rename(&temp_dir, &final_dir).with_context(|| {
        format!(
            "failed to finalize reality '{}' at {}",
            target_name,
            final_dir.display()
        )
    })?;
    guard.committed = true;
    Ok(manifest)
}

fn replace_prepared_reality(
    paths: &XdgPaths,
    target_name: &str,
    created_at: String,
    description: Option<String>,
    prepared: PreparedReality,
) -> Result<RealityManifest> {
    let PreparedReality {
        skills,
        rules,
        stored_rule_contents,
    } = prepared;
    let manifest = RealityManifest {
        name: target_name.to_string(),
        description,
        created_at,
        skills,
        rules,
    };
    let (temp_dir, mut guard) = temporary_reality_dir(paths, target_name)?;
    write_reality_tree(&temp_dir, &manifest, &stored_rule_contents)?;

    let final_dir = paths.reality_dir(target_name);
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    let backup_dir = paths
        .realities_dir()
        .join(format!(".backup-{target_name}-{pid}-{nanos}"));
    fs::rename(&final_dir, &backup_dir).with_context(|| {
        format!(
            "failed to stage existing reality '{}' for replacement",
            target_name
        )
    })?;
    if let Err(err) = fs::rename(&temp_dir, &final_dir) {
        let _ = fs::rename(&backup_dir, &final_dir);
        return Err(err).with_context(|| {
            format!(
                "failed to finalize replaced reality '{}' at {}",
                target_name,
                final_dir.display()
            )
        });
    }
    guard.committed = true;
    let _ = fs::remove_dir_all(&backup_dir);
    Ok(manifest)
}

fn sha256_content_hash(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(digest.len() * 2 + 7);
    out.push_str("sha256:");
    for byte in &digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn canonical_local_source(path: &Path, label: &str, expect_dir: bool) -> Result<PathBuf> {
    if !path.exists() {
        bail!("{label} does not exist: {}", path.display());
    }
    if expect_dir && !path.is_dir() {
        bail!("{label} is not a directory: {}", path.display());
    }
    if !expect_dir && !path.is_file() {
        bail!("{label} is not a file: {}", path.display());
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .context("failed to determine current directory")?
            .join(path)
    };
    absolute
        .canonicalize()
        .with_context(|| format!("failed to resolve {label}: {}", path.display()))
}

fn absolute_normalized(path: &Path) -> Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .context("failed to determine current directory")?
            .join(path)
    };
    if absolute.exists() {
        absolute
            .canonicalize()
            .with_context(|| format!("failed to resolve directory {}", absolute.display()))
    } else {
        Ok(lexical_normalize(&absolute))
    }
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() && !normalized.has_root() {
                    normalized.push("..");
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn relative_path(base: &Path, target: &Path) -> Result<String> {
    let base_components: Vec<_> = base.components().collect();
    let target_components: Vec<_> = target.components().collect();
    if base_components.first() != target_components.first() {
        bail!(
            "cannot represent path {} relative to {}",
            target.display(),
            base.display()
        );
    }
    let mut common = 0;
    while common < base_components.len()
        && common < target_components.len()
        && base_components[common] == target_components[common]
    {
        common += 1;
    }

    let mut relative = PathBuf::new();
    for _ in common..base_components.len() {
        relative.push("..");
    }
    for component in &target_components[common..] {
        relative.push(component.as_os_str());
    }
    if relative.as_os_str().is_empty() {
        relative.push(".");
    }
    relative.to_str().map(ToString::to_string).ok_or_else(|| {
        anyhow!(
            "path cannot be represented as UTF-8 relative to {}",
            base.display()
        )
    })
}
