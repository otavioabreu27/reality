use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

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
