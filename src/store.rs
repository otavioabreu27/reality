use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

use crate::config::XdgPaths;
use crate::domain::{
    BindingsState, EnvironmentManifest, SkillEntry, SkillSource, canonicalize_workspace,
};

/// Validated metadata extracted from a Skill package's `SKILL.md` frontmatter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillMetadata {
    pub name: String,
    pub description: String,
}

/// Resolve the target environment name from an explicit `--env` flag or the active
/// Workspace Binding of `cwd`.
pub fn resolve_target_env(
    paths: &XdgPaths,
    cwd: &Path,
    env_override: Option<&str>,
) -> Result<String> {
    if let Some(name) = env_override {
        // Validate that the requested environment exists.
        let _ = EnvironmentManifest::load(paths, name)?;
        return Ok(name.to_string());
    }

    let canonical = canonicalize_workspace(cwd)?;
    let state = BindingsState::load(paths)?;
    if let Some((_, binding)) = state.find_for_dir(&canonical) {
        // Ensure the bound environment manifest still exists.
        let _ = EnvironmentManifest::load(paths, &binding.env)?;
        return Ok(binding.env.clone());
    }

    bail!(
        "no active environment in current workspace '{}'; pass --env <name> or activate one with `ctx use <env>`",
        canonical.display()
    )
}

/// Validate a local skill directory by checking and parsing `SKILL.md` frontmatter.
pub fn validate_skill_dir(skill_dir: &Path) -> Result<SkillMetadata> {
    if !skill_dir.exists() {
        bail!("skill path does not exist: {}", skill_dir.display());
    }
    if !skill_dir.is_dir() {
        bail!("skill path is not a directory: {}", skill_dir.display());
    }

    let skill_md = skill_dir.join("SKILL.md");
    if !skill_md.is_file() {
        bail!(
            "missing required SKILL.md in skill directory: {}",
            skill_dir.display()
        );
    }

    let raw = fs::read_to_string(&skill_md)
        .with_context(|| format!("failed to read {}", skill_md.display()))?;
    parse_skill_frontmatter(&raw)
        .with_context(|| format!("invalid SKILL.md frontmatter in {}", skill_md.display()))
}

/// Parse and validate YAML frontmatter from a `SKILL.md` file.
///
/// Requires both non-empty `name` and `description` fields.
pub fn parse_skill_frontmatter(content: &str) -> Result<SkillMetadata> {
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
    for line in lines {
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
        // Only parse top-level key: value lines (no leading indentation).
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
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required frontmatter field 'name'"))?;
    let description = description
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing required frontmatter field 'description'"))?;

    validate_skill_name(&name)?;

    Ok(SkillMetadata { name, description })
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

/// Ensure a skill name is safe for filesystem projection (`.agents/skills/<name>`).
pub fn validate_skill_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("skill name cannot be empty");
    }
    if name.len() > 64 {
        bail!("invalid skill name '{name}': must be 64 characters or fewer");
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap();
    if !first.is_ascii_alphanumeric() {
        bail!("invalid skill name '{name}': must start with an ASCII letter or digit");
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("invalid skill name '{name}': only ASCII letters, digits, '-', and '_' are allowed");
    }
    Ok(())
}

/// Outcome of storing a skill directory into the central content-addressed Skill Store.
#[derive(Debug, Clone)]
pub struct StoredSkill {
    pub store_path: PathBuf,
    pub content_hash: String,
    pub reused_cache: bool,
}

/// Compute a deterministic SHA-256 hash over all files in `skill_dir` (excluding `.git`).
pub fn compute_dir_hash(skill_dir: &Path) -> Result<String> {
    let mut files = Vec::new();
    collect_files_sorted(skill_dir, skill_dir, &mut files)?;

    let mut hasher = Sha256::new();
    for rel in files {
        let rel_str = rel.to_string_lossy();
        hasher.update(rel_str.as_bytes());
        hasher.update(b"\0");
        let full = skill_dir.join(&rel);
        let bytes =
            fs::read(&full).with_context(|| format!("failed to read {}", full.display()))?;
        hasher.update((bytes.len() as u64).to_be_bytes());
        hasher.update(&bytes);
        hasher.update(b"\0");
    }

    let digest = hasher.finalize();
    Ok(bytes_to_hex(&digest))
}

/// Store a validated skill directory immutably inside `$XDG_DATA_HOME/ctx/store/skills/<name>/<hash>`.
pub fn store_skill_dir(paths: &XdgPaths, skill_name: &str, skill_dir: &Path) -> Result<StoredSkill> {
    let hex = compute_dir_hash(skill_dir)?;
    let content_hash = format!("sha256:{hex}");
    let bucket_dir = paths.store_dir().join("skills").join(skill_name);
    let dest_dir = bucket_dir.join(&hex);

    if dest_dir.is_dir() {
        return Ok(StoredSkill {
            store_path: dest_dir,
            content_hash,
            reused_cache: true,
        });
    }

    fs::create_dir_all(&bucket_dir).with_context(|| {
        format!(
            "failed to create skill store directory {}",
            bucket_dir.display()
        )
    })?;

    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let tmp_dir = bucket_dir.join(format!(".{hex}.tmp.{pid}.{nanos}"));
    copy_dir_recursive(skill_dir, &tmp_dir)?;

    if let Err(err) = fs::rename(&tmp_dir, &dest_dir) {
        let _ = fs::remove_dir_all(&tmp_dir);
        if dest_dir.is_dir() {
            return Ok(StoredSkill {
                store_path: dest_dir,
                content_hash,
                reused_cache: true,
            });
        }
        return Err(err).with_context(|| {
            format!(
                "failed to finalize skill store entry {}",
                dest_dir.display()
            )
        });
    }

    Ok(StoredSkill {
        store_path: dest_dir,
        content_hash,
        reused_cache: false,
    })
}

/// Install a local skill directory into `env_name` (either cached in Skill Store or Editable).
pub fn install_local_skill(
    paths: &XdgPaths,
    env_name: &str,
    local_path: &Path,
    editable: bool,
) -> Result<(SkillEntry, bool)> {
    let canonical_src = local_path
        .canonicalize()
        .with_context(|| format!("skill path does not exist: {}", local_path.display()))?;
    let meta = validate_skill_dir(&canonical_src)?;
    let mut manifest = EnvironmentManifest::load(paths, env_name)?;

    let (entry, reused_cache) = if editable {
        let entry = SkillEntry {
            name: meta.name.clone(),
            description: Some(meta.description),
            source: SkillSource::Editable {
                path: canonical_src.clone(),
            },
            resolved_path: Some(canonical_src),
        };
        (entry, false)
    } else {
        let stored = store_skill_dir(paths, &meta.name, &canonical_src)?;
        let entry = SkillEntry {
            name: meta.name.clone(),
            description: Some(meta.description),
            source: SkillSource::LocalStore {
                origin: canonical_src,
                content_hash: Some(stored.content_hash),
            },
            resolved_path: Some(stored.store_path),
        };
        (entry, stored.reused_cache)
    };

    if let Some(existing) = manifest.skills.iter_mut().find(|s| s.name == meta.name) {
        *existing = entry.clone();
    } else {
        manifest.skills.push(entry.clone());
        manifest.skills.sort_by(|a, b| a.name.cmp(&b.name));
    }

    manifest.save(paths)?;
    Ok((entry, reused_cache))
}

/// Remove a skill from `env_name`'s manifest without deleting shared Skill Store entries.
pub fn uninstall_skill(paths: &XdgPaths, env_name: &str, skill_name: &str) -> Result<SkillEntry> {
    let mut manifest = EnvironmentManifest::load(paths, env_name)?;
    let idx = manifest
        .skills
        .iter()
        .position(|s| s.name == skill_name)
        .ok_or_else(|| {
            anyhow::anyhow!("skill '{skill_name}' is not installed in environment '{env_name}'")
        })?;
    let removed = manifest.skills.remove(idx);
    manifest.save(paths)?;
    Ok(removed)
}

fn collect_files_sorted(root: &Path, current: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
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
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_files_sorted(root, &path, out)?;
        } else if file_type.is_file() {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            out.push(rel);
        }
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)
        .with_context(|| format!("failed to create directory {}", dst.display()))?;
    for entry in fs::read_dir(src)
        .with_context(|| format!("failed to read directory {}", src.display()))?
    {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else if file_type.is_file() {
            fs::copy(&src_path, &dst_path).with_context(|| {
                format!(
                    "failed to copy {} to {}",
                    src_path.display(),
                    dst_path.display()
                )
            })?;
        } else if file_type.is_symlink() {
            let target = fs::read_link(&src_path)?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &dst_path)?;
            #[cfg(not(unix))]
            {
                if src_path.is_dir() {
                    std::os::windows::fs::symlink_dir(&target, &dst_path)?;
                } else {
                    std::os::windows::fs::symlink_file(&target, &dst_path)?;
                }
            }
        }
    }
    Ok(())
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
