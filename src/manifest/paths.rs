use std::env;
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};

/// Expected local filesystem source shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalSourceKind {
    Directory,
    File,
}

impl LocalSourceKind {
    fn noun(self) -> &'static str {
        match self {
            LocalSourceKind::Directory => "directory",
            LocalSourceKind::File => "file",
        }
    }

    fn matches(self, path: &Path) -> bool {
        match self {
            LocalSourceKind::Directory => path.is_dir(),
            LocalSourceKind::File => path.is_file(),
        }
    }
}

/// Resolve a manifest-relative path against the manifest directory.
pub(crate) fn resolve_manifest_local_path(manifest_dir: &Path, raw: &str) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        manifest_dir.join(path)
    }
}

/// Validate that a local source exists with the expected shape and return its canonical path.
pub(crate) fn canonical_local_source(
    path: &Path,
    kind: LocalSourceKind,
    label: &str,
) -> Result<PathBuf> {
    if !path.exists() {
        bail!("{label} does not exist: {}", path.display());
    }
    if !kind.matches(path) {
        bail!("{label} is not a {}: {}", kind.noun(), path.display());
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

pub(crate) fn absolute_normalized(path: &Path) -> Result<PathBuf> {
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

pub(crate) fn relative_path(base: &Path, target: &Path) -> Result<String> {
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
