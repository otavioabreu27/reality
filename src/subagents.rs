use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::config::XdgPaths;
use crate::domain::{AgentTarget, RealityManifest, SubagentEntry, SubagentSource};
use crate::global::reconcile_global_projection;
use crate::projection::reconcile_all_bound_workspaces;
use crate::rules::sha256_content_hash;
use crate::store_txn::StoreTxn;
use crate::targets::{render_markdown_subagent, SubagentDocument};

/// Parsed canonical Subagent definition.
///
/// Canonical Subagents are Markdown documents with YAML frontmatter `name` and
/// `description` plus a non-empty instruction body. Vendor-specific frontmatter fields
/// (for example Cursor `is_background` or model slugs) are intentionally ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSubagent {
    pub name: String,
    pub description: String,
    pub instructions: String,
}

/// Result of adding a Subagent inside a Reality.
#[derive(Debug, Clone)]
pub struct SubagentAddResult {
    pub entry: SubagentEntry,
    pub reconciled_workspaces: usize,
    pub reconciled_global: bool,
    pub global_collisions: Vec<String>,
}

/// Result of removing a Subagent from a Reality.
#[derive(Debug, Clone)]
pub struct SubagentRemoveResult {
    pub entry: SubagentEntry,
    pub reconciled_workspaces: usize,
    pub reconciled_global: bool,
    pub global_collisions: Vec<String>,
}

/// Serializable Subagent status/provenance entry surfaced by `status` and `packages`.
#[derive(Debug, Clone, Serialize)]
pub struct SubagentStatus {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub source_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    pub target_paths: Vec<String>,
}

/// Validate a canonical Subagent name safe for filesystem projection.
///
/// Names must be non-empty, <= 64 chars, start with an ASCII alphanumeric character,
/// and contain only ASCII letters, digits, hyphens (`-`), or underscores (`_`).
pub fn validate_subagent_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("invalid subagent name: name cannot be empty");
    }
    if name.len() > 64 {
        bail!("invalid subagent name '{name}': must be 64 characters or fewer");
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_alphanumeric() {
        bail!("invalid subagent name '{name}': must start with an ASCII letter or digit");
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!(
            "invalid subagent name '{name}': only ASCII letters, digits, '-', and '_' are allowed"
        );
    }
    Ok(())
}

/// Parse and normalize a Subagent Markdown definition.
pub fn parse_subagent(content: &str) -> Result<ParsedSubagent> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut lines = content.lines();

    let first = lines
        .next()
        .map(str::trim)
        .ok_or_else(|| anyhow::anyhow!("file is empty"))?;
    if first != "---" {
        bail!("expected opening '---' YAML frontmatter delimiter on first line");
    }

    let mut frontmatter_lines = Vec::new();
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim() == "---" {
            closed = true;
            break;
        }
        frontmatter_lines.push(line);
    }
    if !closed {
        bail!("missing closing '---' YAML frontmatter delimiter");
    }

    let mut name: Option<String> = None;
    let mut description: Option<String> = None;

    let mut i = 0;
    while i < frontmatter_lines.len() {
        let line = frontmatter_lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }
        // Only canonical top-level fields are parsed; nested/vendor keys are dropped.
        if line.starts_with(' ') || line.starts_with('\t') {
            i += 1;
            continue;
        }
        if let Some((key, raw_val)) = trimmed.split_once(':') {
            let key = key.trim();
            let val_trimmed = raw_val.trim();

            let parsed_val = if matches!(val_trimmed, ">" | ">-" | "|" | "|-") {
                let mut block = Vec::new();
                i += 1;
                while i < frontmatter_lines.len() {
                    let next = frontmatter_lines[i];
                    if next.trim().is_empty() {
                        block.push(String::new());
                        i += 1;
                    } else if next.starts_with(' ') || next.starts_with('\t') {
                        block.push(next.trim().to_string());
                        i += 1;
                    } else {
                        break;
                    }
                }
                let joined = if val_trimmed.starts_with('|') {
                    block.join("\n")
                } else {
                    block
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                joined.trim().to_string()
            } else {
                i += 1;
                unquote_yaml_scalar(val_trimmed)
            };

            match key {
                "name" => name = Some(parsed_val),
                "description" => description = Some(parsed_val),
                _ => {}
            }
        } else {
            i += 1;
        }
    }

    let name = name
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required frontmatter field 'name'"))?;
    validate_subagent_name(&name)?;

    let description = description
        .ok_or_else(|| anyhow::anyhow!("missing required frontmatter field 'description'"))?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if description.is_empty() {
        bail!("frontmatter field 'description' cannot be empty");
    }

    let mut body_lines: Vec<&str> = lines.collect();
    while body_lines
        .first()
        .is_some_and(|line| line.trim().is_empty())
    {
        body_lines.remove(0);
    }
    let instructions = body_lines.join("\n").trim_end().to_string();
    if instructions.trim().is_empty() {
        bail!("subagent definition is missing a non-empty instruction body");
    }

    Ok(ParsedSubagent {
        name,
        description,
        instructions,
    })
}

fn unquote_yaml_scalar(val: &str) -> String {
    if val.len() >= 2 && val.starts_with('"') && val.ends_with('"') {
        val[1..val.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else if val.len() >= 2 && val.starts_with('\'') && val.ends_with('\'') {
        val[1..val.len() - 1].replace("''", "'")
    } else {
        val.to_string()
    }
}

/// Render canonical Markdown for a Subagent definition.
pub fn render_canonical_subagent(name: &str, description: &str, instructions: &str) -> String {
    render_markdown_subagent(&SubagentDocument {
        name,
        description,
        instructions,
    })
}

/// Resolve the source filesystem path for a `SubagentEntry`.
pub fn resolve_subagent_path(
    paths: &XdgPaths,
    reality_name: &str,
    subagent: &SubagentEntry,
) -> PathBuf {
    if let Some(resolved) = &subagent.resolved_path {
        return resolved.clone();
    }
    match &subagent.source {
        SubagentSource::Editable { path } => path.clone(),
        SubagentSource::Manual { .. } => paths
            .reality_subagents_dir(reality_name)
            .join(format!("{}.md", subagent.name)),
        SubagentSource::Source { content_hash, .. } => {
            let hex = content_hash.strip_prefix("sha256:").unwrap_or(content_hash);
            paths
                .store_dir()
                .join("subagents")
                .join(&subagent.name)
                .join(format!("{hex}.md"))
        }
    }
}

/// Describe a Subagent source with its provenance metadata.
pub fn describe_subagent_source(
    source: &SubagentSource,
) -> (String, Option<String>, Option<String>) {
    match source {
        SubagentSource::Manual {
            origin,
            content_hash,
        } => (
            "manual".to_string(),
            Some(origin.display().to_string()),
            content_hash.clone(),
        ),
        SubagentSource::Editable { path } => (
            "editable".to_string(),
            Some(path.display().to_string()),
            None,
        ),
        SubagentSource::Source {
            revision,
            content_hash,
            ..
        } => (
            "source".to_string(),
            Some(revision.clone()),
            Some(content_hash.clone()),
        ),
    }
}

/// Native target paths for a Subagent across the requested Agent Targets (deduped, ordered).
pub fn subagent_target_paths(name: &str, targets: &[AgentTarget]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut paths = Vec::new();
    for target in targets {
        let rel = target.adapter().subagent_rel_path(name);
        if seen.insert(rel.clone()) {
            paths.push(rel);
        }
    }
    paths
}

/// Build Subagent status entries for a Reality and target list.
pub fn subagent_status_list(
    reality: Option<&RealityManifest>,
    targets: &[AgentTarget],
) -> Vec<SubagentStatus> {
    let Some(reality) = reality else {
        return Vec::new();
    };
    reality
        .subagents
        .iter()
        .map(|subagent| {
            let (source_kind, source_path, content_hash) =
                describe_subagent_source(&subagent.source);
            SubagentStatus {
                name: subagent.name.clone(),
                description: subagent.description.clone(),
                source_kind,
                source_path,
                content_hash,
                target_paths: subagent_target_paths(&subagent.name, targets),
            }
        })
        .collect()
}

/// Add a canonical Subagent to a Reality, store or link its source, and refresh projections.
pub fn add_subagent(
    paths: &XdgPaths,
    reality_name: &str,
    source_path: &Path,
    name_override: Option<&str>,
    editable: bool,
) -> Result<SubagentAddResult> {
    if !source_path.exists() {
        bail!("subagent file does not exist: {}", source_path.display());
    }
    if !source_path.is_file() {
        bail!(
            "subagent path must be a regular file: {}",
            source_path.display()
        );
    }
    let canonical_source = source_path.canonicalize().with_context(|| {
        format!(
            "failed to canonicalize subagent path {}",
            source_path.display()
        )
    })?;

    let raw_bytes = fs::read(&canonical_source).with_context(|| {
        format!(
            "failed to read subagent file {}",
            canonical_source.display()
        )
    })?;
    let content = std::str::from_utf8(&raw_bytes).with_context(|| {
        format!(
            "subagent file is not valid UTF-8: {}",
            canonical_source.display()
        )
    })?;

    let parsed = parse_subagent(content)
        .with_context(|| format!("invalid subagent definition {}", canonical_source.display()))?;

    let name = match name_override {
        Some(value) => {
            let candidate = value.trim();
            validate_subagent_name(candidate)?;
            candidate.to_string()
        }
        None => parsed.name.clone(),
    };

    let mut manifest = RealityManifest::load(paths, reality_name)?;
    if manifest.subagents.iter().any(|s| s.name == name) {
        bail!("subagent '{name}' already exists in Reality '{reality_name}'");
    }

    let canonical_content =
        render_canonical_subagent(&name, &parsed.description, &parsed.instructions);
    let stored_path = paths
        .reality_subagents_dir(reality_name)
        .join(format!("{name}.md"));
    let txn = StoreTxn::new();

    let (source, resolved_path) = if editable {
        if stored_path.exists() {
            txn.guard_path(&stored_path)?;
            fs::remove_file(&stored_path).with_context(|| {
                format!(
                    "failed to remove stale stored subagent {}",
                    stored_path.display()
                )
            })?;
        }
        (
            SubagentSource::Editable {
                path: canonical_source.clone(),
            },
            canonical_source.clone(),
        )
    } else {
        txn.write_atomic(&stored_path, canonical_content.as_bytes())?;
        let resolved = stored_path.canonicalize().unwrap_or(stored_path);
        (
            SubagentSource::Manual {
                origin: canonical_source,
                content_hash: Some(sha256_content_hash(canonical_content.as_bytes())),
            },
            resolved,
        )
    };

    let entry = SubagentEntry {
        name: name.clone(),
        description: Some(parsed.description),
        source,
        resolved_path: Some(resolved_path),
    };
    manifest.subagents.push(entry.clone());
    manifest.subagents.sort_by(|a, b| a.name.cmp(&b.name));

    let manifest_toml = manifest.to_toml_string()?;
    txn.write_atomic(
        &paths.reality_manifest_file(reality_name),
        manifest_toml.as_bytes(),
    )?;
    let refreshed = match reconcile_after_manifest_change(paths, reality_name) {
        Ok(refreshed) => refreshed,
        Err(err) => {
            txn.rollback();
            rollback_projections(paths, reality_name);
            return Err(err);
        }
    };
    txn.commit();
    let (reconciled, global) = refreshed;

    Ok(SubagentAddResult {
        entry,
        reconciled_workspaces: reconciled.len(),
        reconciled_global: global.refreshed,
        global_collisions: global.collisions,
    })
}

/// List all Subagents configured in a Reality.
pub fn list_subagents(paths: &XdgPaths, reality_name: &str) -> Result<Vec<SubagentEntry>> {
    let manifest = RealityManifest::load(paths, reality_name)?;
    Ok(manifest.subagents)
}

/// Remove a Subagent by name from a Reality, delete stored copies (never editable sources),
/// and refresh all bound projections.
pub fn remove_subagent(
    paths: &XdgPaths,
    reality_name: &str,
    name: &str,
) -> Result<SubagentRemoveResult> {
    let mut manifest = RealityManifest::load(paths, reality_name)?;
    let idx = manifest
        .subagents
        .iter()
        .position(|s| s.name == name)
        .with_context(|| format!("subagent '{name}' not found in Reality '{reality_name}'"))?;
    let entry = manifest.subagents.remove(idx);
    manifest.prune_unused_sources();

    let txn = StoreTxn::new();
    if matches!(entry.source, SubagentSource::Manual { .. }) {
        let stored_path = paths
            .reality_subagents_dir(reality_name)
            .join(format!("{}.md", entry.name));
        if stored_path.exists() {
            txn.guard_path(&stored_path)?;
            fs::remove_file(&stored_path).with_context(|| {
                format!("failed to remove stored subagent {}", stored_path.display())
            })?;
        }
    }

    let manifest_toml = manifest.to_toml_string()?;
    txn.write_atomic(
        &paths.reality_manifest_file(reality_name),
        manifest_toml.as_bytes(),
    )?;
    let refreshed = match reconcile_after_manifest_change(paths, reality_name) {
        Ok(refreshed) => refreshed,
        Err(err) => {
            txn.rollback();
            rollback_projections(paths, reality_name);
            return Err(err);
        }
    };
    txn.commit();
    let (reconciled, global) = refreshed;

    Ok(SubagentRemoveResult {
        entry,
        reconciled_workspaces: reconciled.len(),
        reconciled_global: global.refreshed,
        global_collisions: global.collisions,
    })
}

fn reconcile_after_manifest_change(
    paths: &XdgPaths,
    reality_name: &str,
) -> Result<(
    Vec<(PathBuf, crate::projection::ReconcileReport)>,
    crate::global::GlobalRefreshReport,
)> {
    let reconciled = reconcile_all_bound_workspaces(paths, reality_name)?;
    let global = reconcile_global_projection(paths, reality_name)?;
    Ok((reconciled, global))
}

/// Best-effort re-projection after a rolled-back mutation so bindings match the restored manifest.
fn rollback_projections(paths: &XdgPaths, reality_name: &str) {
    let _ = reconcile_all_bound_workspaces(paths, reality_name);
    let _ = reconcile_global_projection(paths, reality_name);
}
