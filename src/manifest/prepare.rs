use std::path::PathBuf;

use anyhow::{bail, Context, Result};

use crate::config::XdgPaths;
use crate::domain::{RuleEntry, RuleSource, SkillEntry, SkillSource};
use crate::git_source::{
    normalize_git_url, short_sha, CommitSnapshot, DiscoveredSkill, GitResolver,
};
use crate::manifest::validation::{ValidatedManifest, ValidatedRuleSource, ValidatedSkillSource};
use crate::provider::{
    display_provider_metadata, ensure_provider_manifest_consent, resolve_provider_package,
    ProviderPackage,
};
use crate::rules::sha256_hex;
use crate::store::store_skill_dir_txn;
use crate::store_txn::StoreTxn;
use crate::ui::Ui;

pub(crate) struct PreparedReality {
    pub skills: Vec<SkillEntry>,
    pub rules: Vec<RuleEntry>,
    pub stored_rule_contents: Vec<(String, Vec<u8>)>,
}

/// Resolve every source and prepare the Reality contents before mutating installed state.
///
/// Store writes are staged inside `txn` so a later failure rolls back newly created cache
/// and store artifacts.
pub(crate) fn prepare_reality<U: Ui>(
    paths: &XdgPaths,
    manifest: &ValidatedManifest,
    target_name: &str,
    txn: &StoreTxn,
    allow_untrusted: bool,
    ui: &U,
) -> Result<PreparedReality> {
    let config = paths.load_config()?;
    let base_url = config.effective_git_base_url();
    let mut resolver = GitResolver::new();

    enum PendingSkill {
        Ready(Box<SkillEntry>),
        LocalStore {
            name: String,
            description: Option<String>,
            source: PathBuf,
        },
        Provider {
            name: String,
            description: Option<String>,
            package: Box<ProviderPackage>,
        },
    }

    let mut pending_skills = Vec::with_capacity(manifest.skills.len());
    for skill in &manifest.skills {
        let pending = match &skill.source {
            ValidatedSkillSource::Git {
                url,
                subpath,
                git_ref,
                commit,
            } => {
                let url = normalize_git_url(url, &base_url)?;
                let resolved = resolver.resolve_staged(
                    paths,
                    &url,
                    commit.as_deref(),
                    git_ref.as_deref(),
                    txn,
                    ui,
                )?;
                let snapshot = resolved.snapshot;
                let discovered =
                    select_discovered_skill(&snapshot, &skill.name, subpath.as_deref(), &url)?;
                PendingSkill::Ready(Box::new(SkillEntry {
                    name: skill.name.clone(),
                    description: skill
                        .description
                        .clone()
                        .or_else(|| Some(discovered.description.clone())),
                    source: SkillSource::Git {
                        url: snapshot.url.clone(),
                        subpath: discovered.subpath.clone(),
                        git_ref: git_ref.clone(),
                        commit: snapshot.commit.clone(),
                        content_hash: Some(discovered.content_hash.clone()),
                    },
                    resolved_path: Some(discovered.store_path.clone()),
                }))
            }
            ValidatedSkillSource::LocalStore { source } => PendingSkill::LocalStore {
                name: skill.name.clone(),
                description: skill.description.clone(),
                source: source.clone(),
            },
            ValidatedSkillSource::Editable { source } => {
                PendingSkill::Ready(Box::new(SkillEntry {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    source: SkillSource::Editable {
                        path: source.clone(),
                    },
                    resolved_path: Some(source.clone()),
                }))
            }
            ValidatedSkillSource::Provider {
                provider,
                locator,
                content_hash,
            } => {
                let package = resolve_provider_package(provider, locator, content_hash.as_deref())?;
                display_provider_metadata(ui, &package.provenance);
                if package.name != skill.name {
                    bail!(
                        "skill '{}' does not match SKILL.md name '{}' from Skill Provider '{}:{}'",
                        skill.name,
                        package.name,
                        provider,
                        locator
                    );
                }
                ensure_provider_manifest_consent(&package.provenance, allow_untrusted)?;
                PendingSkill::Provider {
                    name: skill.name.clone(),
                    description: skill
                        .description
                        .clone()
                        .or_else(|| Some(package.description.clone())),
                    package: Box::new(package),
                }
            }
        };
        pending_skills.push(pending);
    }

    let mut rules = Vec::with_capacity(manifest.rules.len());
    let mut stored_rule_contents = Vec::new();
    for rule in &manifest.rules {
        let entry = match &rule.source {
            ValidatedRuleSource::Store { content } => {
                let bytes = content.as_bytes().to_vec();
                let stored_path = paths
                    .reality_rules_dir(target_name)
                    .join(format!("{}.md", rule.slug));
                let content_hash = sha256_hex(&bytes);
                stored_rule_contents.push((rule.slug.clone(), bytes));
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
            ValidatedRuleSource::Editable { source } => RuleEntry {
                slug: rule.slug.clone(),
                description: rule.description.clone(),
                source: RuleSource::Editable {
                    path: source.clone(),
                },
                resolved_path: Some(source.clone()),
            },
        };
        rules.push(entry);
    }
    rules.sort_by(|a, b| a.slug.cmp(&b.slug));

    // Materialize local-store skills only after every source and rule has been prepared;
    // the transaction still rolls these back if materialization or the final commit fails.
    let mut skills = Vec::with_capacity(pending_skills.len());
    for pending in pending_skills {
        match pending {
            PendingSkill::Ready(entry) => skills.push(*entry),
            PendingSkill::LocalStore {
                name,
                description,
                source,
            } => {
                let stored = store_skill_dir_txn(paths, &name, &source, Some(txn))?;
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
            PendingSkill::Provider {
                name,
                description,
                package,
            } => {
                let stored = store_skill_dir_txn(paths, &name, package.staging.path(), Some(txn))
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
                skills.push(SkillEntry {
                    name,
                    description,
                    source: SkillSource::from_provider_provenance(
                        &stored.content_hash,
                        &package.provenance,
                    ),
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
