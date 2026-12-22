use std::fs;
use std::path::Path;

use anyhow::{anyhow, Context, Result};

use crate::config::XdgPaths;
use crate::domain::{utc_now_rfc3339, validate_reality_name, DomainError, RealityManifest};
use crate::global::reconcile_global_projection;
use crate::manifest::commit::finalize_prepared_reality;
use crate::manifest::prepare::prepare_reality;
use crate::manifest::schema::PortableManifest;
use crate::manifest::validation::validate_portable_manifest;
use crate::projection::reconcile_all_bound_workspaces;
use crate::store_txn::StoreTxn;
use crate::ui::Ui;

/// Create or reconcile a Reality from a portable Reality Manifest file.
///
/// Parses/validates the manifest and resolves/prepares all sources before mutating installed
/// state, then commits the Reality atomically so failures leave no partial Reality or store
/// artifacts.
pub fn create_from_manifest<U: Ui>(
    paths: &XdgPaths,
    target_name: Option<&str>,
    manifest_path: &Path,
    description_override: Option<String>,
    replace: bool,
    ui: &U,
) -> Result<(RealityManifest, Vec<String>)> {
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

    let validated = validate_portable_manifest(&portable, manifest_dir, manifest_path)?;
    let resolved_name = target_name.unwrap_or(&validated.name);
    validate_reality_name(resolved_name)?;
    let existing = if paths.reality_manifest_file(resolved_name).exists() {
        if !replace {
            return Err(DomainError::RealityAlreadyExists(resolved_name.to_string()).into());
        }
        Some(RealityManifest::load(paths, resolved_name)?)
    } else {
        None
    };

    let txn = StoreTxn::new();
    let prepared = prepare_reality(paths, &validated, resolved_name, &txn, ui)?;
    let warnings = prepared.warnings.clone();
    paths.ensure_dirs()?;
    let manifest_description = description_override.or_else(|| validated.description.clone());
    let (created_at, description, replace_existing) = match &existing {
        None => (utc_now_rfc3339(), manifest_description, false),
        Some(existing) => (
            existing.created_at.clone(),
            manifest_description.or_else(|| existing.description.clone()),
            true,
        ),
    };
    txn.guard_path(&paths.reality_dir(resolved_name))?;
    let manifest = finalize_prepared_reality(
        paths,
        resolved_name,
        created_at,
        description,
        prepared,
        replace_existing,
    )?;
    if replace_existing {
        txn.guard_path(&paths.bindings_file())?;
        reconcile_all_bound_workspaces(paths, resolved_name)?;
        reconcile_global_projection(paths, resolved_name)?;
    }
    // The Reality now references the staged store artifacts; keep them from here on.
    txn.commit();
    Ok((manifest, warnings))
}
