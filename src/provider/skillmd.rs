//! SkillMD Skill Provider adapter.
//!
//! Isolates SkillMD's unversioned public API endpoint shapes and bundle JSON format from
//! the rest of `rlt`. Only read-only `GET` requests are issued; no install telemetry,
//! authentication, dependency resolution, or script execution happens here.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::domain::ProviderProvenance;
use crate::provider::http::{self, HttpResponse};
use crate::provider::{
    create_staging_dir, validate_package_path, ProviderPackage, ProviderRequest,
    SkillProviderAdapter, DEFAULT_SKILLMD_API_BASE, MAX_PACKAGE_FILES, MAX_PACKAGE_TOTAL_BYTES,
    SKILLMD_PROVIDER_ID,
};
use crate::store::{compute_dir_hash, validate_skill_dir};

const MAX_METADATA_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_BUNDLE_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
const MAX_MANIFEST_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_FILE_RESPONSE_BYTES: usize = MAX_PACKAGE_TOTAL_BYTES as usize + 1;

/// Default SkillMD API base, or the `RLT_SKILLMD_API_BASE` override when set.
pub fn skillmd_api_base() -> String {
    if let Ok(value) = std::env::var("RLT_SKILLMD_API_BASE") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return trimmed.trim_end_matches('/').to_string();
        }
    }
    DEFAULT_SKILLMD_API_BASE.to_string()
}

pub(crate) struct SkillmdProvider;

impl SkillProviderAdapter for SkillmdProvider {
    fn id(&self) -> &'static str {
        SKILLMD_PROVIDER_ID
    }

    fn resolve(&self, request: &ProviderRequest<'_>) -> Result<ProviderPackage> {
        let base = skillmd_api_base();
        let locator = &request.locator;
        let locator_text = locator.as_string();
        let owner = &locator.owner;
        let name = &locator.name;

        // 1. Fetch rich metadata (safety verdict, flags, provenance, dependencies).
        let metadata_url = format!("{base}/api/skills/{owner}/{name}");
        let metadata_response = http::get(&metadata_url, MAX_METADATA_RESPONSE_BYTES)
            .with_context(|| format!("failed to fetch SkillMD metadata for '{locator_text}'"))?;
        check_http_status(
            &metadata_response,
            &format!("SkillMD metadata for '{locator_text}'"),
        )?;
        let metadata = parse_metadata(&metadata_response.body, &locator_text)?;

        // 2. Fetch the full package bundle JSON.
        let bundle_url = format!("{base}/api/skills/{owner}/{name}/bundle?format=json");
        let bundle_response = http::get(&bundle_url, MAX_BUNDLE_RESPONSE_BYTES)
            .with_context(|| format!("failed to fetch SkillMD bundle for '{locator_text}'"))?;
        check_http_status(
            &bundle_response,
            &format!("SkillMD bundle for '{locator_text}'"),
        )?;
        let bundle: RawBundle = serde_json::from_slice(&bundle_response.body).with_context(|| {
            format!("malformed SkillMD bundle for '{locator_text}': expected JSON with a files array")
        })?;

        if bundle.files.len() > MAX_PACKAGE_FILES {
            bail!(
                "SkillMD package '{locator_text}' contains {} files, exceeding the maximum of 200 files",
                bundle.files.len()
            );
        }

        // 3. Decode/fetch, validate, and write every file into a clean staging directory.
        let staging = create_staging_dir("skillmd")?;
        let staging_dir = staging.path().to_path_buf();
        let mut seen_paths = BTreeSet::new();
        let mut total_bytes: u64 = 0;
        let mut manifest_files: Option<Vec<RawBundleFile>> = None;

        for file in &bundle.files {
            validate_package_path(&file.path, &locator_text)?;
            if !seen_paths.insert(file.path.clone()) {
                bail!(
                    "malformed SkillMD bundle for '{locator_text}': duplicate file path '{}'",
                    file.path
                );
            }
            if file.entry_type.as_deref() == Some("symlink")
                || file.is_symlink == Some(true)
                || file.symlink_target.is_some()
                || file.symlink.as_ref().is_some_and(|value| !value.is_null())
            {
                bail!(
                    "SkillMD package '{locator_text}' contains unsupported symlink '{}'",
                    file.path
                );
            }
            if let Some(declared_size) = file.size_bytes {
                if declared_size > MAX_PACKAGE_TOTAL_BYTES {
                    bail!(
                        "SkillMD package '{locator_text}' file '{}' exceeds the maximum total package size of 20 MB",
                        file.path
                    );
                }
            }

            let (bytes, sha256, size_bytes) = if let Some(inline) = &file.content_base64 {
                let compact: String = inline.chars().filter(|c| !c.is_whitespace()).collect();
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(compact.as_bytes())
                    .with_context(|| {
                        format!(
                            "malformed base64 content for file '{}' in SkillMD bundle for '{locator_text}'",
                            file.path
                        )
                    })?;
                (decoded, file.sha256.clone(), file.size_bytes)
            } else {
                let (url, manifest_sha, manifest_size) = resolve_remote_file(
                    file,
                    &base,
                    owner,
                    name,
                    &locator_text,
                    &mut manifest_files,
                )?;
                let response = http::get(&url, MAX_FILE_RESPONSE_BYTES).with_context(|| {
                    format!(
                        "failed to fetch SkillMD file '{}' for '{locator_text}'",
                        file.path
                    )
                })?;
                check_http_status(
                    &response,
                    &format!("SkillMD file '{}' for '{locator_text}'", file.path),
                )?;
                (
                    response.body,
                    file.sha256.clone().or(manifest_sha),
                    file.size_bytes.or(manifest_size),
                )
            };

            if let Some(expected_sha) = &sha256 {
                verify_sha256(expected_sha, &bytes, &file.path, &locator_text)?;
            }
            if let Some(expected_size) = size_bytes {
                if bytes.len() as u64 != expected_size {
                    bail!(
                        "size mismatch for file '{}' in SkillMD package '{locator_text}': expected {expected_size} bytes, got {}",
                        file.path,
                        bytes.len()
                    );
                }
            }
            total_bytes = total_bytes.saturating_add(bytes.len() as u64);
            if total_bytes > MAX_PACKAGE_TOTAL_BYTES {
                bail!(
                    "SkillMD package '{locator_text}' exceeds the maximum total package size of 20 MB (20971520 bytes)"
                );
            }
            if is_native_binary_payload(&file.path, &bytes) {
                bail!(
                    "SkillMD package '{locator_text}' contains unsupported native binary/program payload '{}'",
                    file.path
                );
            }

            let destination = safe_join(&staging_dir, &file.path)?;
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).with_context(|| {
                    format!("failed to create package directory {}", parent.display())
                })?;
            }
            fs::write(&destination, &bytes)
                .with_context(|| format!("failed to stage SkillMD file '{}'", file.path))?;
        }

        let skill_md = staging_dir.join("SKILL.md");
        if !skill_md.is_file() {
            bail!("SkillMD package '{locator_text}' is missing required SKILL.md at package root");
        }

        // 4. Apply the same frontmatter/name validation as local Skill packages.
        let skill = validate_skill_dir(&staging_dir).with_context(|| {
            format!(
                "invalid SkillMD package '{locator_text}': invalid SKILL.md frontmatter or Skill name"
            )
        })?;

        // 5. Compute the immutable rlt content hash over the validated package directory.
        let content_hash = format!("sha256:{}", compute_dir_hash(&staging_dir)?);

        let provenance = ProviderProvenance {
            provider: SKILLMD_PROVIDER_ID.to_string(),
            locator: locator_text,
            content_hash: content_hash.clone(),
            license: metadata.license,
            verified: metadata.verified,
            ai_audit_verdict: metadata.ai_audit_verdict,
            security_flags: metadata.security_flags,
            source_repo: metadata.source_repo,
            commit_sha: metadata.commit_sha,
            dependencies: metadata.dependencies,
        };

        Ok(ProviderPackage {
            name: skill.name,
            description: skill.description,
            content_hash,
            provenance,
            staging,
        })
    }
}

fn check_http_status(response: &HttpResponse, label: &str) -> Result<()> {
    if (200..300).contains(&response.status) {
        return Ok(());
    }
    let preview: String = String::from_utf8_lossy(&response.body)
        .trim()
        .chars()
        .take(200)
        .collect();
    let suffix = if preview.is_empty() {
        String::new()
    } else {
        format!(": {preview}")
    };
    if response.status == 404 {
        bail!("{label} was not found (HTTP 404){suffix}");
    }
    bail!("{label} failed with HTTP {}{suffix}", response.status);
}

#[derive(Debug, Deserialize)]
struct RawMetadata {
    #[serde(default)]
    verified: Option<bool>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    source_repo: Option<String>,
    #[serde(default)]
    commit_sha: Option<String>,
    #[serde(default)]
    security_flags: Option<Vec<String>>,
    #[serde(default)]
    ai_audit_verdict: Option<String>,
    #[serde(default)]
    deps: Option<serde_json::Value>,
    #[serde(default)]
    provenance: Option<RawMetadataProvenance>,
}

#[derive(Debug, Deserialize)]
struct RawMetadataProvenance {
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    source_repo: Option<String>,
    #[serde(default)]
    commit_sha: Option<String>,
}

struct MetadataSnapshot {
    license: Option<String>,
    verified: bool,
    ai_audit_verdict: Option<String>,
    security_flags: Vec<String>,
    source_repo: Option<String>,
    commit_sha: Option<String>,
    dependencies: Vec<String>,
}

fn parse_metadata(body: &[u8], locator: &str) -> Result<MetadataSnapshot> {
    let value: serde_json::Value = serde_json::from_slice(body).with_context(|| {
        format!("malformed SkillMD metadata for '{locator}': expected a JSON object")
    })?;
    let Some(object) = value.as_object() else {
        bail!("malformed SkillMD metadata for '{locator}': expected a JSON object");
    };
    const KNOWN_FIELDS: [&str; 9] = [
        "verified",
        "license",
        "source_repo",
        "commit_sha",
        "security_flags",
        "ai_audit_verdict",
        "deps",
        "provenance",
        "slug",
    ];
    if !KNOWN_FIELDS.iter().any(|field| object.contains_key(*field)) {
        bail!(
            "malformed SkillMD metadata for '{locator}': response object lacks expected metadata fields"
        );
    }
    let raw: RawMetadata = serde_json::from_value(value).with_context(|| {
        format!("malformed SkillMD metadata for '{locator}': unexpected field types")
    })?;
    let fallback = raw.provenance.as_ref();
    let license = raw
        .license
        .or_else(|| fallback.and_then(|p| p.license.clone()));
    let source_repo = raw
        .source_repo
        .or_else(|| fallback.and_then(|p| p.source_repo.clone()));
    let commit_sha = raw
        .commit_sha
        .or_else(|| fallback.and_then(|p| p.commit_sha.clone()));
    let dependencies = parse_dependencies(raw.deps.as_ref(), locator)?;
    Ok(MetadataSnapshot {
        license,
        verified: raw.verified.unwrap_or(false),
        ai_audit_verdict: raw.ai_audit_verdict,
        security_flags: raw.security_flags.unwrap_or_default(),
        source_repo,
        commit_sha,
        dependencies,
    })
}

fn parse_dependencies(value: Option<&serde_json::Value>, locator: &str) -> Result<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    match value {
        serde_json::Value::Null => Ok(Vec::new()),
        serde_json::Value::String(single) => Ok(vec![single.clone()]),
        serde_json::Value::Array(items) => parse_dependency_items(items, locator),
        serde_json::Value::Object(map) => {
            if let Some(nested) = map
                .get("items")
                .or_else(|| map.get("deps"))
                .or_else(|| map.get("dependencies"))
            {
                return parse_dependencies(Some(nested), locator);
            }
            if map.is_empty() {
                Ok(Vec::new())
            } else {
                Ok(map.keys().cloned().collect())
            }
        }
        other => bail!(
            "malformed SkillMD metadata for '{locator}': field 'deps' must be an array or object (got {other})"
        ),
    }
}

fn parse_dependency_items(items: &[serde_json::Value], locator: &str) -> Result<Vec<String>> {
    let mut dependencies = Vec::new();
    for item in items {
        match item {
            serde_json::Value::String(single) => dependencies.push(single.clone()),
            serde_json::Value::Number(number) => dependencies.push(number.to_string()),
            serde_json::Value::Object(map) => {
                let identifier = ["locator", "slug", "name", "id", "skill"]
                    .iter()
                    .find_map(|key| map.get(*key).and_then(serde_json::Value::as_str))
                    .map(ToString::to_string)
                    .unwrap_or_else(|| {
                        serde_json::to_string(item).unwrap_or_else(|_| "dependency".to_string())
                    });
                dependencies.push(identifier);
            }
            serde_json::Value::Null => {}
            other => bail!(
                "malformed SkillMD metadata for '{locator}': unsupported dependency entry {other}"
            ),
        }
    }
    Ok(dependencies)
}

#[derive(Debug, Deserialize)]
struct RawBundle {
    files: Vec<RawBundleFile>,
}

#[derive(Debug, Deserialize)]
struct RawBundleFile {
    path: String,
    #[serde(default, alias = "content", alias = "contentBase64", alias = "base64")]
    content_base64: Option<String>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(alias = "size", default)]
    size_bytes: Option<u64>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    source_url: Option<String>,
    #[serde(default)]
    file_url: Option<String>,
    #[serde(default)]
    content_url: Option<String>,
    #[serde(default)]
    download_url: Option<String>,
    #[serde(default)]
    raw_url: Option<String>,
    #[serde(rename = "type", default)]
    entry_type: Option<String>,
    #[serde(default)]
    is_symlink: Option<bool>,
    #[serde(default)]
    symlink_target: Option<String>,
    #[serde(default)]
    symlink: Option<serde_json::Value>,
}

fn resolve_remote_file(
    file: &RawBundleFile,
    base: &str,
    owner: &str,
    name: &str,
    locator: &str,
    manifest_files: &mut Option<Vec<RawBundleFile>>,
) -> Result<(String, Option<String>, Option<u64>)> {
    let direct_url = file
        .url
        .clone()
        .or_else(|| file.source_url.clone())
        .or_else(|| file.file_url.clone())
        .or_else(|| file.content_url.clone())
        .or_else(|| file.download_url.clone())
        .or_else(|| file.raw_url.clone());
    if let Some(url) = direct_url {
        if url.trim().is_empty() {
            bail!(
                "malformed SkillMD bundle for '{locator}': file '{}' has an empty file URL",
                file.path
            );
        }
        return Ok((resolve_file_url(base, &url), None, None));
    }

    if manifest_files.is_none() {
        let manifest_url = format!("{base}/api/skills/{owner}/{name}/bundle?format=manifest");
        let response = http::get(&manifest_url, MAX_MANIFEST_RESPONSE_BYTES)
            .with_context(|| format!("failed to fetch SkillMD bundle manifest for '{locator}'"))?;
        check_http_status(
            &response,
            &format!("SkillMD bundle manifest for '{locator}'"),
        )?;
        let manifest: RawBundle = serde_json::from_slice(&response.body).with_context(|| {
            format!("malformed SkillMD bundle manifest for '{locator}': expected JSON with a files array")
        })?;
        *manifest_files = Some(manifest.files);
    }

    let entry = manifest_files
        .as_ref()
        .and_then(|files| files.iter().find(|entry| entry.path == file.path))
        .ok_or_else(|| {
            anyhow!(
                "malformed SkillMD bundle for '{locator}': file '{}' has no inline content, no file URL, and no bundle manifest entry",
                file.path
            )
        })?;
    let url = entry
        .url
        .clone()
        .or_else(|| entry.source_url.clone())
        .or_else(|| entry.file_url.clone())
        .or_else(|| entry.content_url.clone())
        .or_else(|| entry.download_url.clone())
        .or_else(|| entry.raw_url.clone())
        .ok_or_else(|| {
            anyhow!(
                "malformed SkillMD bundle manifest for '{locator}': file '{}' has no file URL",
                file.path
            )
        })?;
    if url.trim().is_empty() {
        bail!(
            "malformed SkillMD bundle manifest for '{locator}': file '{}' has an empty file URL",
            file.path
        );
    }
    Ok((
        resolve_file_url(base, &url),
        entry.sha256.clone(),
        entry.size_bytes,
    ))
}

fn resolve_file_url(base: &str, raw: &str) -> String {
    if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else if raw.starts_with('/') {
        match base
            .split_once("://")
            .and_then(|(_, rest)| rest.split_once('/'))
        {
            Some((authority, _)) => {
                let scheme = base.split_once("://").map(|(s, _)| s).unwrap_or("https");
                format!("{scheme}://{authority}{raw}")
            }
            None => format!("{base}{raw}"),
        }
    } else {
        format!(
            "{}/{}",
            base.trim_end_matches('/'),
            raw.trim_start_matches('/')
        )
    }
}

fn verify_sha256(expected: &str, bytes: &[u8], path: &str, locator: &str) -> Result<()> {
    let trimmed = expected.trim();
    let normalized = trimmed.strip_prefix("sha256:").unwrap_or(trimmed);
    if normalized.len() != 64 || !normalized.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("malformed sha256 '{expected}' for file '{path}' in SkillMD package '{locator}'");
    }
    let digest = Sha256::digest(bytes);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut actual = String::with_capacity(64);
    for &byte in digest.as_slice() {
        actual.push(HEX[(byte >> 4) as usize] as char);
        actual.push(HEX[(byte & 0x0f) as usize] as char);
    }
    if !actual.eq_ignore_ascii_case(normalized) {
        bail!(
            "sha256 mismatch for file '{path}' in SkillMD package '{locator}': expected {normalized}, got {actual}"
        );
    }
    Ok(())
}

fn safe_join(root: &Path, relative: &str) -> Result<PathBuf> {
    let path = root.join(relative);
    if !path.starts_with(root) {
        bail!("path traversal rejected for package file '{relative}'");
    }
    Ok(path)
}

fn is_native_binary_payload(path: &str, bytes: &[u8]) -> bool {
    const EXECUTABLE_EXTENSIONS: &[&str] = &[
        "exe", "dll", "so", "dylib", "o", "obj", "a", "lib", "wasm", "class", "msi", "dmg", "com",
        "apk", "jar", "bin",
    ];
    const BINARY_ASSET_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "ico", "pdf"];

    if bytes.starts_with(b"\x7fELF")
        || bytes.starts_with(b"MZ")
        || bytes.starts_with(b"\0asm")
        || bytes.starts_with(&[0xca, 0xfe, 0xba, 0xbe])
        || bytes.starts_with(&[0xfe, 0xed, 0xfa, 0xce])
        || bytes.starts_with(&[0xfe, 0xed, 0xfa, 0xcf])
        || bytes.starts_with(&[0xce, 0xfa, 0xed, 0xfe])
        || bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
    {
        return true;
    }

    let extension = Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    if let Some(ext) = &extension {
        if EXECUTABLE_EXTENSIONS.contains(&ext.as_str()) {
            return true;
        }
        if BINARY_ASSET_EXTENSIONS.contains(&ext.as_str()) {
            return false;
        }
    }
    bytes.contains(&0)
}
