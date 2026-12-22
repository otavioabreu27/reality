use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};

use crate::config::XdgPaths;
use crate::domain::{write_atomic, ContentHash, RealityManifest, RuleEntry, RuleSource};
use crate::global::reconcile_global_projection;
use crate::projection::reconcile_all_bound_workspaces;

/// Result of adding or updating a rule inside a Reality.
#[derive(Debug, Clone)]
pub struct RuleAddResult {
    pub entry: RuleEntry,
    pub replaced: bool,
    pub reconciled_workspaces: usize,
    pub reconciled_global: bool,
    pub global_collisions: Vec<String>,
}

/// Result of removing a rule from a Reality.
#[derive(Debug, Clone)]
pub struct RuleRemoveResult {
    pub entry: RuleEntry,
    pub reconciled_workspaces: usize,
    pub reconciled_global: bool,
    pub global_collisions: Vec<String>,
}

/// Normalize a raw rule name or filename stem into a safe, lowercase slug.
///
/// Strips trailing `.md` / `.markdown` (case-insensitive), converts ASCII letters
/// to lowercase, collapses runs of non-alphanumeric characters into `-`, and trims
/// leading/trailing `-`.
pub fn normalize_slug(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let stem = if let Some(s) = lower.strip_suffix(".markdown") {
        s
    } else if let Some(s) = lower.strip_suffix(".md") {
        s
    } else {
        lower.as_str()
    };

    let mut slug = String::with_capacity(stem.len());
    let mut prev_dash = false;
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            prev_dash = false;
        } else if !slug.is_empty() && !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }

    if slug.is_empty() {
        bail!("invalid rule name '{raw}': must contain at least one ASCII letter or digit");
    }
    if slug.len() > 64 {
        bail!("invalid rule name '{raw}': normalized slug must be 64 characters or fewer");
    }
    Ok(slug)
}

/// Resolve the source filesystem path for a `RuleEntry`.
pub fn resolve_rule_path(paths: &XdgPaths, reality_name: &str, rule: &RuleEntry) -> PathBuf {
    if let Some(resolved) = &rule.resolved_path {
        return resolved.clone();
    }
    match &rule.source {
        RuleSource::Editable { path } => path.clone(),
        RuleSource::Manual { .. } => paths
            .reality_rules_dir(reality_name)
            .join(format!("{}.md", rule.slug)),
        RuleSource::Source { content_hash, .. } => {
            let hex = ContentHash::new(content_hash).path_component();
            paths
                .store_dir()
                .join("rules")
                .join(&rule.slug)
                .join(format!("{hex}.md"))
        }
    }
}

/// Read the canonical Rule body for rendered projections (for example Codex override).
pub(crate) fn load_rule_body(
    paths: &XdgPaths,
    reality_name: &str,
    rule: &RuleEntry,
) -> Result<String> {
    let rule_path = resolve_rule_path(paths, reality_name, rule);
    fs::read_to_string(&rule_path).with_context(|| {
        format!(
            "failed to read rule '{}' from {}",
            rule.slug,
            rule_path.display()
        )
    })
}

/// Add or update a rule in `reality_name`, save the manifest, and refresh all bound workspaces.
pub fn add_rule(
    paths: &XdgPaths,
    reality_name: &str,
    source_path: &Path,
    name_override: Option<&str>,
    editable: bool,
) -> Result<RuleAddResult> {
    if !source_path.exists() {
        bail!("rule file does not exist: {}", source_path.display());
    }
    if !source_path.is_file() {
        bail!(
            "rule path must be a regular file: {}",
            source_path.display()
        );
    }
    let canonical_source = source_path
        .canonicalize()
        .with_context(|| format!("failed to canonicalize rule path {}", source_path.display()))?;

    let raw_bytes = fs::read(&canonical_source)
        .with_context(|| format!("failed to read rule file {}", canonical_source.display()))?;
    let content = std::str::from_utf8(&raw_bytes).with_context(|| {
        format!(
            "rule file is not valid UTF-8: {}",
            canonical_source.display()
        )
    })?;

    let raw_name = match name_override {
        Some(n) => n,
        None => canonical_source
            .file_name()
            .and_then(|n| n.to_str())
            .with_context(|| format!("invalid rule filename: {}", canonical_source.display()))?,
    };
    let slug = normalize_slug(raw_name)?;
    let description = extract_rule_description(content);

    let mut manifest = RealityManifest::load(paths, reality_name)?;

    let stored_path = paths
        .reality_rules_dir(reality_name)
        .join(format!("{slug}.md"));
    let (source, resolved_path) = if editable {
        if stored_path.exists() {
            let _ = fs::remove_file(&stored_path);
        }
        (
            RuleSource::Editable {
                path: canonical_source.clone(),
            },
            canonical_source.clone(),
        )
    } else {
        write_atomic(&stored_path, &raw_bytes)?;
        let resolved = stored_path.canonicalize().unwrap_or(stored_path);
        (
            RuleSource::Manual {
                origin: canonical_source,
                content_hash: Some(sha256_content_hash(&raw_bytes)),
            },
            resolved,
        )
    };

    let entry = RuleEntry {
        slug: slug.clone(),
        description,
        source,
        resolved_path: Some(resolved_path),
    };

    let replaced = if let Some(existing) = manifest.rules.iter_mut().find(|r| r.slug == slug) {
        *existing = entry.clone();
        true
    } else {
        manifest.rules.push(entry.clone());
        manifest.rules.sort_by(|a, b| a.slug.cmp(&b.slug));
        false
    };

    manifest.save(paths)?;
    let reconciled = reconcile_all_bound_workspaces(paths, reality_name)?;
    let global = reconcile_global_projection(paths, reality_name)?;

    Ok(RuleAddResult {
        entry,
        replaced,
        reconciled_workspaces: reconciled.len(),
        reconciled_global: global.refreshed,
        global_collisions: global.collisions,
    })
}

/// List all rules configured in `reality_name`.
pub fn list_rules(paths: &XdgPaths, reality_name: &str) -> Result<Vec<RuleEntry>> {
    let manifest = RealityManifest::load(paths, reality_name)?;
    Ok(manifest.rules)
}

/// Remove a rule by slug from `reality_name`, delete stored copies (never editable sources),
/// and refresh all bound workspaces.
pub fn remove_rule(
    paths: &XdgPaths,
    reality_name: &str,
    slug_input: &str,
) -> Result<RuleRemoveResult> {
    let slug = normalize_slug(slug_input)?;
    let mut manifest = RealityManifest::load(paths, reality_name)?;

    let idx = manifest
        .rules
        .iter()
        .position(|r| r.slug == slug)
        .with_context(|| format!("rule '{slug}' not found in Reality '{reality_name}'"))?;
    let entry = manifest.rules.remove(idx);
    manifest.prune_unused_sources();

    manifest.save(paths)?;

    if matches!(entry.source, RuleSource::Manual { .. }) {
        let stored_path = paths
            .reality_rules_dir(reality_name)
            .join(format!("{slug}.md"));
        if stored_path.exists() {
            fs::remove_file(&stored_path).with_context(|| {
                format!("failed to remove stored rule {}", stored_path.display())
            })?;
        }
    }

    let reconciled = reconcile_all_bound_workspaces(paths, reality_name)?;
    let global = reconcile_global_projection(paths, reality_name)?;

    Ok(RuleRemoveResult {
        entry,
        reconciled_workspaces: reconciled.len(),
        reconciled_global: global.refreshed,
        global_collisions: global.collisions,
    })
}

fn extract_rule_description(content: &str) -> Option<String> {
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

/// Compute the lowercase 64-character hexadecimal SHA-256 digest of `bytes`.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(digest.len() * 2);
    for &b in &digest {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// Canonical content hash string (`sha256:<64 hex>`) used by manifests and store entries.
pub(crate) fn sha256_content_hash(bytes: &[u8]) -> String {
    ContentHash::prefixed_hex(&sha256_hex(bytes))
}
