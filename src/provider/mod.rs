//! Provider-neutral Skill Provider acquisition strategy.
//!
//! Domain, Store, Projection, doctor, and CLI code depend only on the normalized types in
//! this module. Provider-specific endpoint shapes and package formats live in adapters such
//! as [`skillmd`].

mod http;
mod skillmd;

use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};

use crate::config::XdgPaths;
use crate::domain::{ProviderProvenance, RealityManifest, SkillEntry, SkillSource};
use crate::store::store_skill_dir_txn;
use crate::store_txn::StoreTxn;
use crate::ui::{Prompter, Ui};

/// Maximum number of files accepted in a provider Skill package.
pub const MAX_PACKAGE_FILES: usize = 200;
/// Maximum total decoded size accepted in a provider Skill package (20 MB).
pub const MAX_PACKAGE_TOTAL_BYTES: u64 = 20 * 1024 * 1024;

fn adapters() -> [&'static dyn SkillProviderAdapter; 1] {
    [&skillmd::SkillmdProvider]
}

fn find_adapter(provider_id: &str) -> Option<&'static dyn SkillProviderAdapter> {
    adapters()
        .into_iter()
        .find(|adapter| adapter.id() == provider_id)
}

/// Provider ids supported by this build, derived from the registered adapters.
pub fn supported_providers() -> Vec<&'static str> {
    adapters().into_iter().map(|adapter| adapter.id()).collect()
}

/// Strict provider locator: exactly two safe segments `owner/name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderLocator {
    pub owner: String,
    pub name: String,
}

impl fmt::Display for ProviderLocator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

/// A validated provider-prefixed install source such as `skillmd:owner/name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderInstallSpec {
    pub provider: String,
    pub locator: ProviderLocator,
}

/// Parse an explicit `<provider>:<owner>/<name>` source. Returns `None` when `raw` does not
/// have a provider-id prefix.
pub fn parse_provider_scheme(raw: &str) -> Result<Option<ProviderInstallSpec>> {
    let Some((provider, locator_raw)) = raw.split_once(':') else {
        return Ok(None);
    };
    if !is_provider_id_prefix(provider) {
        return Ok(None);
    }
    if find_adapter(provider).is_none() {
        let supported = supported_providers();
        bail!(
            "unknown Skill Provider '{provider}'; supported provider(s): {}",
            supported.join(", ")
        );
    }
    let locator = validate_provider_locator(locator_raw)?;
    Ok(Some(ProviderInstallSpec {
        provider: provider.to_string(),
        locator,
    }))
}

fn is_provider_id_prefix(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Validate a Skill Provider id used in portable manifests and source specs.
pub fn validate_provider_id(provider: &str) -> Result<()> {
    if provider.trim().is_empty() {
        bail!("Skill Provider id cannot be empty");
    }
    if provider
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
    {
        bail!(
            "invalid Skill Provider id '{provider}': must not contain whitespace or control characters"
        );
    }
    if !is_provider_id_prefix(provider) {
        bail!("invalid Skill Provider id '{provider}': expected letters, digits, '-', or '_'");
    }
    if find_adapter(provider).is_none() {
        let supported = supported_providers();
        bail!(
            "unknown Skill Provider '{provider}'; supported provider(s): {}",
            supported.join(", ")
        );
    }
    Ok(())
}

/// Validate the canonical immutable package content hash format `sha256:<64 hex>`.
pub fn validate_content_hash(value: &str) -> Result<()> {
    let Some(hex) = value.strip_prefix("sha256:") else {
        bail!("invalid content hash '{value}': expected 'sha256:' followed by 64 hex characters");
    };
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("invalid content hash '{value}': expected 'sha256:' followed by 64 hex characters");
    }
    Ok(())
}

/// Validate a provider locator as exactly two safe non-empty `owner/name` segments.
pub fn validate_provider_locator(raw: &str) -> Result<ProviderLocator> {
    if raw.is_empty() {
        bail!("invalid Skill Provider locator '{raw}': expected two segments 'owner/name'");
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!(
            "invalid Skill Provider locator '{raw}': must not contain whitespace or control characters"
        );
    }
    if raw.contains('?') || raw.contains('#') {
        bail!("invalid Skill Provider locator '{raw}': must not contain a query or fragment");
    }
    if raw.contains('\\') {
        bail!("invalid Skill Provider locator '{raw}': must use forward slashes");
    }
    let segments: Vec<&str> = raw.split('/').collect();
    if segments.len() != 2 {
        bail!("invalid Skill Provider locator '{raw}': expected exactly two segments 'owner/name'");
    }
    for (label, segment) in [("owner", segments[0]), ("name", segments[1])] {
        if segment.is_empty() {
            bail!("invalid Skill Provider locator '{raw}': {label} segment cannot be empty");
        }
        if segment == "." || segment == ".." {
            bail!(
                "invalid Skill Provider locator '{raw}': path traversal segment '{segment}' is not allowed"
            );
        }
        if !segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        {
            bail!(
                "invalid Skill Provider locator '{raw}': {label} segment '{segment}' contains unsupported characters"
            );
        }
    }
    Ok(ProviderLocator {
        owner: segments[0].to_string(),
        name: segments[1].to_string(),
    })
}

/// Request handed to a provider adapter.
pub struct ProviderRequest<'a> {
    pub locator: &'a ProviderLocator,
    pub expected_content_hash: Option<&'a str>,
}

/// Provider-neutral staged package returned by an adapter.
pub struct ProviderPackage {
    pub name: String,
    pub description: String,
    /// Immutable `rlt` package content hash (`sha256:<hex>`).
    pub content_hash: String,
    pub provenance: ProviderProvenance,
    pub(crate) staging: StagedPackage,
}

/// Provider adapter boundary keyed by provider id.
pub trait SkillProviderAdapter {
    fn id(&self) -> &'static str;
    fn resolve(&self, request: &ProviderRequest<'_>) -> Result<ProviderPackage>;
}

struct TempDirGuard {
    path: PathBuf,
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Temporary staging directory holding the downloaded, validated package before it is
/// committed to the Skill Store. Dropping it removes the staged directory.
pub(crate) struct StagedPackage {
    dir: PathBuf,
    _guard: TempDirGuard,
}

impl StagedPackage {
    pub(crate) fn path(&self) -> &Path {
        &self.dir
    }
}

pub(crate) fn create_staging_dir(prefix: &str) -> Result<StagedPackage> {
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = env::temp_dir().join(format!("rlt-provider-{prefix}-{pid}-{nanos}"));
    fs::create_dir(&dir).with_context(|| {
        format!(
            "failed to create provider staging directory {}",
            dir.display()
        )
    })?;
    let guard = TempDirGuard { path: dir.clone() };
    Ok(StagedPackage { dir, _guard: guard })
}

/// Resolve and validate a provider package into staging, keyed by provider id.
pub fn resolve_provider_package(
    provider_id: &str,
    locator: &ProviderLocator,
    expected_content_hash: Option<&str>,
) -> Result<ProviderPackage> {
    let Some(adapter) = find_adapter(provider_id) else {
        let supported = supported_providers();
        bail!(
            "unknown Skill Provider '{provider_id}'; supported provider(s): {}",
            supported.join(", ")
        );
    };
    let package = adapter
        .resolve(&ProviderRequest {
            locator,
            expected_content_hash,
        })
        .with_context(|| {
            format!(
                "failed to resolve Skill Provider package '{}:{}'",
                provider_id, locator
            )
        })?;
    if let Some(expected) = expected_content_hash {
        if package.content_hash != expected {
            bail!(
                "content hash mismatch for '{}:{}': expected '{expected}', got '{}'",
                provider_id,
                locator,
                package.content_hash
            );
        }
    }
    Ok(package)
}

/// Validate a package-relative file path from a provider bundle.
///
/// Rejects absolute paths, traversal/`.` segments, backslashes, empty components, control
/// characters, and reserved `.git` metadata components.
pub(crate) fn validate_package_path(raw: &str, locator: &str) -> Result<()> {
    if raw.is_empty() {
        bail!("malformed provider bundle for '{locator}': file path cannot be empty");
    }
    if raw.chars().any(|c| c.is_control()) {
        bail!(
            "unsafe path '{raw}' in provider package '{locator}': control characters are not allowed"
        );
    }
    if raw.contains('\\') {
        bail!("unsafe path '{raw}' in provider package '{locator}': backslashes are not allowed");
    }
    if raw.starts_with('/') {
        bail!(
            "unsafe path '{raw}' in provider package '{locator}': absolute paths are not allowed"
        );
    }
    for component in raw.split('/') {
        if component.is_empty() {
            bail!(
                "unsafe path '{raw}' in provider package '{locator}': empty path segments are not allowed"
            );
        }
        if component == "." || component == ".." {
            bail!(
                "unsafe path '{raw}' in provider package '{locator}': path traversal segments are not allowed"
            );
        }
        if component.eq_ignore_ascii_case(".git") {
            bail!(
                "unsafe path '{raw}' in provider package '{locator}': reserved '.git' components are not allowed"
            );
        }
    }
    Ok(())
}

/// Outcome of a successful provider Skill install.
#[derive(Debug)]
pub struct ProviderInstallOutcome {
    pub entry: SkillEntry,
    pub reused_cache: bool,
    pub provenance: ProviderProvenance,
}

/// Print the provider-neutral metadata snapshot to a `Ui` (human output only).
pub fn print_provider_provenance<U: Ui>(ui: &U, provenance: &ProviderProvenance) {
    ui.println(&format!("provider: {}", provenance.provider));
    ui.println(&format!("locator: {}", provenance.locator));
    ui.println(&format!("content_hash: {}", provenance.content_hash));
    ui.println(&format!(
        "verified: {}",
        if provenance.verified { "true" } else { "false" }
    ));
    ui.println(&format!(
        "license: {}",
        provenance
            .license
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("(none)")
    ));
    ui.println(&format!(
        "ai_audit_verdict: {}",
        provenance
            .ai_audit_verdict
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("(missing)")
    ));
    let flags = provenance.effective_security_flags();
    ui.println(&format!(
        "security_flags: {}",
        if flags.is_empty() {
            "(none)".to_string()
        } else {
            flags.join(", ")
        }
    ));
    if let Some(source_repo) = &provenance.source_repo {
        ui.println(&format!("source_repo: {source_repo}"));
    }
    if let Some(commit_sha) = &provenance.commit_sha {
        ui.println(&format!("commit_sha: {commit_sha}"));
    }
    if !provenance.dependencies.is_empty() {
        ui.println(&format!(
            "dependencies: {}",
            provenance.dependencies.join(", ")
        ));
    }
}

/// Display provider metadata and dependency/risk warnings before install consent.
pub fn display_provider_metadata<U: Ui>(ui: &U, provenance: &ProviderProvenance) {
    ui.println("Skill Provider metadata:");
    print_provider_provenance(ui, provenance);
    if !provenance.dependencies.is_empty() {
        ui.warn(&format!(
            "Skill Provider package '{}:{}' declares dependencies ({}); rlt does not install Skill Provider dependencies automatically",
            provenance.provider,
            provenance.locator,
            provenance.dependencies.join(", ")
        ));
    }
    if provenance.is_risky() {
        ui.warn(&format!(
            "Skill Provider package '{}:{}' is risky ({})",
            provenance.provider,
            provenance.locator,
            provenance.risk_summary()
        ));
    }
}

/// Context for enforcing risk consent for a resolved provider package.
pub enum ProviderConsentContext<'a> {
    /// `rlt install`: prompt interactively when possible, otherwise require the flag.
    Install {
        interactive: bool,
        prompter: &'a dyn Prompter,
    },
    /// Manifest import/replace or clone: never prompts, requires the flag.
    ManifestImport,
    /// `rlt update`: never prompts, requires the flag.
    Update,
    /// `rlt create --from` clone of a Reality containing provider sources.
    Clone { source_reality: &'a str },
}

/// Enforce risk consent for a resolved provider package.
///
/// Safe packages or packages with `--allow-untrusted` need no prompt. Risky packages prompt
/// interactively with a default of "no" only in the interactive install flow; non-interactive
/// installs, manifests, cloning, and updates fail clearly before any mutation.
pub fn ensure_provider_consent(
    provenance: &ProviderProvenance,
    allow_untrusted: bool,
    context: ProviderConsentContext<'_>,
) -> Result<()> {
    if !provenance.is_risky() || allow_untrusted {
        return Ok(());
    }
    let summary = provenance.risk_summary();
    match context {
        ProviderConsentContext::Install {
            interactive,
            prompter,
        } => {
            if interactive {
                let message = format!(
                    "Skill Provider package '{}:{}' is risky ({}). Install anyway?",
                    provenance.provider, provenance.locator, summary
                );
                let confirmed = prompter
                    .confirm(&message, false)
                    .context("failed to read confirmation for risky Skill Provider package")?;
                if !confirmed {
                    bail!(
                        "installation of risky Skill Provider package '{}:{}' was declined; no changes were made",
                        provenance.provider,
                        provenance.locator
                    );
                }
                Ok(())
            } else {
                bail!(
                    "Skill Provider package '{}:{}' is risky ({}); re-run with --allow-untrusted to install it in a non-interactive environment",
                    provenance.provider,
                    provenance.locator,
                    summary
                );
            }
        }
        ProviderConsentContext::ManifestImport => bail!(
            "Skill Provider package '{}:{}' is risky ({}); re-run with --allow-untrusted to allow risky Skill Provider packages",
            provenance.provider,
            provenance.locator,
            summary
        ),
        ProviderConsentContext::Update => bail!(
            "Skill Provider package '{}:{}' is risky ({}); re-run `rlt update` with --allow-untrusted to allow risky Skill Provider updates",
            provenance.provider,
            provenance.locator,
            summary
        ),
        ProviderConsentContext::Clone { source_reality } => bail!(
            "Skill Provider package '{}:{}' is risky ({}); re-run with --allow-untrusted to clone Reality '{}'",
            provenance.provider,
            provenance.locator,
            summary,
            source_reality
        ),
    }
}

/// Stored/verified provider package ready to be referenced by a Reality manifest entry.
pub(crate) struct StoredProviderPackage {
    pub store_path: PathBuf,
    pub content_hash: String,
    pub reused_cache: bool,
    pub source: SkillSource,
}

impl StoredProviderPackage {
    pub(crate) fn into_entry(self, name: String, description: Option<String>) -> SkillEntry {
        SkillEntry {
            name,
            description,
            source: self.source,
            resolved_path: Some(self.store_path),
        }
    }
}

/// Store a resolved provider package immutably in the Skill Store, verify the computed hash
/// matches the resolved package hash, and build its persisted provider source entry.
pub(crate) fn store_provider_package(
    paths: &XdgPaths,
    package: &ProviderPackage,
    txn: &StoreTxn,
) -> Result<StoredProviderPackage> {
    let stored = store_skill_dir_txn(paths, &package.name, package.staging.path(), Some(txn))
        .with_context(|| {
            format!(
                "failed to store Skill Provider package '{}:{}'",
                package.provenance.provider, package.provenance.locator
            )
        })?;
    if stored.content_hash != package.content_hash {
        bail!(
            "internal content hash mismatch while storing Skill Provider package '{}:{}'",
            package.provenance.provider,
            package.provenance.locator
        );
    }
    Ok(StoredProviderPackage {
        source: SkillSource::from_provider_provenance(&stored.content_hash, &package.provenance),
        store_path: stored.store_path,
        content_hash: stored.content_hash,
        reused_cache: stored.reused_cache,
    })
}

/// Resolve, validate, consent, store, and bind a provider Skill without partially mutating
/// the Reality or Skill Store on failure or decline.
pub fn install_provider_skill<P: Prompter, U: Ui>(
    paths: &XdgPaths,
    reality_name: &str,
    spec: &ProviderInstallSpec,
    allow_untrusted: bool,
    interactive: bool,
    prompter: &P,
    ui: &U,
) -> Result<ProviderInstallOutcome> {
    let locator = &spec.locator;
    // Fail fast before network work if the target Reality does not exist.
    let mut manifest = RealityManifest::load(paths, reality_name)?;

    ui.step(&format!(
        "Resolving Skill Provider package '{}:{}'",
        spec.provider, locator
    ));
    let package = ui.with_spinner(
        &format!(
            "Fetching Skill Provider package '{}:{}'",
            spec.provider, locator
        ),
        || resolve_provider_package(&spec.provider, locator, None),
    )?;

    display_provider_metadata(ui, &package.provenance);

    if manifest
        .skills
        .iter()
        .any(|skill| skill.name == package.name)
    {
        bail!(
            "skill '{}' already exists in Reality '{}' (duplicate Skill name); Skill Provider package '{}:{}' was not installed",
            package.name,
            reality_name,
            spec.provider,
            locator
        );
    }

    ensure_provider_consent(
        &package.provenance,
        allow_untrusted,
        ProviderConsentContext::Install {
            interactive,
            prompter,
        },
    )?;

    let txn = StoreTxn::new();
    let stored = store_provider_package(paths, &package, &txn)?;
    let reused_cache = stored.reused_cache;
    let entry = stored.into_entry(package.name.clone(), Some(package.description.clone()));
    manifest.skills.push(entry.clone());
    manifest.skills.sort_by(|a, b| a.name.cmp(&b.name));

    let manifest_toml = manifest.to_toml_string()?;
    txn.write_atomic(
        &paths.reality_manifest_file(reality_name),
        manifest_toml.as_bytes(),
    )?;
    txn.commit();

    Ok(ProviderInstallOutcome {
        entry,
        reused_cache,
        provenance: package.provenance,
    })
}

/// Serialize a provider provenance snapshot for human/machine CLI output.
pub fn provider_provenance_json(provenance: &ProviderProvenance) -> serde_json::Value {
    use serde_json::{json, Map, Value};
    let mut map = Map::new();
    map.insert("provider".to_string(), json!(provenance.provider));
    map.insert("locator".to_string(), json!(provenance.locator));
    map.insert("content_hash".to_string(), json!(provenance.content_hash));
    if let Some(license) = &provenance.license {
        map.insert("license".to_string(), json!(license));
    }
    map.insert("verified".to_string(), json!(provenance.verified));
    if let Some(verdict) = &provenance.ai_audit_verdict {
        map.insert("ai_audit_verdict".to_string(), json!(verdict));
    }
    map.insert(
        "security_flags".to_string(),
        json!(provenance.security_flags),
    );
    if let Some(source_repo) = &provenance.source_repo {
        map.insert("source_repo".to_string(), json!(source_repo));
    }
    if let Some(commit_sha) = &provenance.commit_sha {
        map.insert("commit_sha".to_string(), json!(commit_sha));
    }
    map.insert("dependencies".to_string(), json!(provenance.dependencies));
    Value::Object(map)
}
