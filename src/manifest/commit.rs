use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use crate::config::XdgPaths;
use crate::domain::{write_atomic, RealityManifest};
use crate::manifest::prepare::PreparedReality;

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

fn unique_reality_sibling(paths: &XdgPaths, stem: &str, target_name: &str) -> PathBuf {
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    paths
        .realities_dir()
        .join(format!(".{stem}-{target_name}-{pid}-{nanos}"))
}

fn temporary_reality_dir(paths: &XdgPaths, target_name: &str) -> Result<(PathBuf, CleanupGuard)> {
    let temp_dir = unique_reality_sibling(paths, "tmp", target_name);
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
    stored_subagent_contents: &[(String, Vec<u8>)],
) -> Result<()> {
    let manifest_toml = manifest.to_toml_string()?;
    for (slug, content) in stored_rule_contents {
        let rule_path = temp_dir.join("rules").join(format!("{slug}.md"));
        write_atomic(&rule_path, content)?;
    }
    for (name, content) in stored_subagent_contents {
        let subagent_path = temp_dir.join("subagents").join(format!("{name}.md"));
        write_atomic(&subagent_path, content)?;
    }
    write_atomic(&temp_dir.join("reality.toml"), manifest_toml.as_bytes())?;
    Ok(())
}

/// Atomically create or replace a Reality from prepared contents.
pub(crate) fn finalize_prepared_reality(
    paths: &XdgPaths,
    target_name: &str,
    created_at: String,
    description: Option<String>,
    prepared: PreparedReality,
    replace_existing: bool,
) -> Result<RealityManifest> {
    let PreparedReality {
        sources,
        skills,
        rules,
        subagents,
        stored_rule_contents,
        stored_subagent_contents,
        warnings: _,
    } = prepared;
    let manifest = RealityManifest {
        name: target_name.to_string(),
        description,
        created_at,
        sources,
        skills,
        rules,
        subagents,
    };
    let (temp_dir, mut guard) = temporary_reality_dir(paths, target_name)?;
    write_reality_tree(
        &temp_dir,
        &manifest,
        &stored_rule_contents,
        &stored_subagent_contents,
    )?;

    let final_dir = paths.reality_dir(target_name);
    if !replace_existing {
        fs::rename(&temp_dir, &final_dir).with_context(|| {
            format!(
                "failed to finalize reality '{}' at {}",
                target_name,
                final_dir.display()
            )
        })?;
        guard.committed = true;
        return Ok(manifest);
    }

    let backup_dir = unique_reality_sibling(paths, "backup", target_name);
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
