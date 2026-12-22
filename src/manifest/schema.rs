use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

/// Portable, declarative Reality Manifest stored in a project's `reality.toml`.
///
/// This schema is intentionally separate from runtime Reality state: it never contains
/// `created_at`, `resolved_path`, or machine-local Skill Store/cache paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableManifest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<PortableSkill>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<PortableRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<PortableSubagent>,
}

/// One portable Skill entry, tagged by its source `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PortableSkill {
    Git {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subpath: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        git_ref: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_hash: Option<String>,
    },
    LocalStore {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        origin: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_hash: Option<String>,
    },
    Editable {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        path: String,
    },
    Provider {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        provider: String,
        locator: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_hash: Option<String>,
    },
}

impl PortableSkill {
    pub fn name(&self) -> &str {
        match self {
            PortableSkill::Git { name, .. }
            | PortableSkill::LocalStore { name, .. }
            | PortableSkill::Editable { name, .. }
            | PortableSkill::Provider { name, .. } => name,
        }
    }

    pub fn description(&self) -> Option<&str> {
        match self {
            PortableSkill::Git { description, .. }
            | PortableSkill::LocalStore { description, .. }
            | PortableSkill::Editable { description, .. }
            | PortableSkill::Provider { description, .. } => description.as_deref(),
        }
    }
}

/// One portable Rule entry, tagged by its source `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PortableRule {
    Store {
        slug: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_hash: Option<String>,
    },
    Editable {
        slug: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        path: String,
    },
}

impl PortableRule {
    pub fn slug(&self) -> &str {
        match self {
            PortableRule::Store { slug, .. } | PortableRule::Editable { slug, .. } => slug,
        }
    }

    pub fn description(&self) -> Option<&str> {
        match self {
            PortableRule::Store { description, .. }
            | PortableRule::Editable { description, .. } => description.as_deref(),
        }
    }
}

/// One portable Subagent entry, tagged by its source `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PortableSubagent {
    Store {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content_hash: Option<String>,
    },
    Editable {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        path: String,
    },
}

impl PortableSubagent {
    pub fn name(&self) -> &str {
        match self {
            PortableSubagent::Store { name, .. } | PortableSubagent::Editable { name, .. } => name,
        }
    }

    pub fn description(&self) -> Option<&str> {
        match self {
            PortableSubagent::Store { description, .. }
            | PortableSubagent::Editable { description, .. } => description.as_deref(),
        }
    }
}

const TOP_LEVEL_FIELDS: [&str; 5] = ["name", "description", "skills", "rules", "subagents"];
const SKILL_COMMON_FIELDS: [&str; 3] = ["name", "description", "kind"];
const RULE_COMMON_FIELDS: [&str; 3] = ["slug", "description", "kind"];
const SUBAGENT_COMMON_FIELDS: [&str; 3] = ["name", "description", "kind"];

impl PortableManifest {
    pub fn parse_str(raw: &str, source_label: &str) -> Result<Self> {
        let value: toml::Value = toml::from_str(raw)
            .with_context(|| format!("failed to parse manifest {source_label}"))?;
        Self::from_value(value, source_label)
    }

    pub fn from_value(value: toml::Value, source_label: &str) -> Result<Self> {
        let Some(table) = value.as_table() else {
            bail!("failed to parse manifest {source_label}: expected a top-level table");
        };

        if table.contains_key("extends") {
            bail!(
                "manifest '{source_label}' contains unsupported field 'extends': realities are strictly closed without runtime inheritance (ADR-0002). Use `rlt create <name> --from <source>` to clone instead."
            );
        }
        reject_unknown_fields(table, &TOP_LEVEL_FIELDS, "top-level manifest", source_label)?;

        if let Some(skills) = table.get("skills") {
            validate_skill_entries(skills, source_label)?;
        }
        if let Some(rules) = table.get("rules") {
            validate_rule_entries(rules, source_label)?;
        }
        if let Some(subagents) = table.get("subagents") {
            validate_subagent_entries(subagents, source_label)?;
        }

        value
            .try_into::<Self>()
            .with_context(|| format!("failed to parse manifest {source_label}"))
    }

    pub fn to_toml_string(&self) -> Result<String> {
        let mut raw =
            toml::to_string_pretty(self).context("failed to serialize portable manifest")?;
        if !raw.ends_with('\n') {
            raw.push('\n');
        }
        Ok(raw)
    }
}

fn reject_unknown_fields(
    table: &toml::Table,
    allowed: &[&str],
    label: &str,
    source_label: &str,
) -> Result<()> {
    if let Some(field) = table.keys().find(|key| !allowed.contains(&key.as_str())) {
        bail!("invalid manifest {source_label}: {label} has unknown field '{field}'");
    }
    Ok(())
}

fn entry_table_entries<'a>(
    value: &'a toml::Value,
    source_label: &str,
    section: &str,
) -> Result<&'a [toml::Value]> {
    value.as_array().map(Vec::as_slice).ok_or_else(|| {
        anyhow!(
            "failed to parse manifest {source_label}: expected '{section}' to be an array of tables"
        )
    })
}

fn validate_skill_entries(value: &toml::Value, source_label: &str) -> Result<()> {
    for entry in entry_table_entries(value, source_label, "skills")? {
        let Some(table) = entry.as_table() else {
            bail!("failed to parse manifest {source_label}: expected skills entries to be tables");
        };
        let name = entry_identifier(table, "name", "skill", source_label)?;
        let label = if name.trim().is_empty() {
            "skill entry".to_string()
        } else {
            format!("skill '{name}'")
        };
        let kind = entry_kind(
            table,
            &label,
            "git, local-store, editable, or provider",
            source_label,
        )?;
        let (allowed, required): (Vec<&str>, Vec<(&str, &str)>) = match kind.as_str() {
            "git" => {
                let mut fields = SKILL_COMMON_FIELDS.to_vec();
                fields.extend(["url", "subpath", "git_ref", "commit", "content_hash"]);
                (
                    fields,
                    vec![("url", "has incomplete git source: url is required")],
                )
            }
            "local-store" => {
                let mut fields = SKILL_COMMON_FIELDS.to_vec();
                fields.extend(["origin", "content_hash"]);
                (fields, vec![("origin", "requires origin")])
            }
            "editable" => {
                let mut fields = SKILL_COMMON_FIELDS.to_vec();
                fields.push("path");
                (fields, vec![("path", "requires path")])
            }
            "provider" => {
                let mut fields = SKILL_COMMON_FIELDS.to_vec();
                fields.extend(["provider", "locator", "content_hash"]);
                (
                    fields,
                    vec![
                        (
                            "provider",
                            "has incomplete provider source: provider is required",
                        ),
                        (
                            "locator",
                            "has incomplete provider source: locator is required",
                        ),
                    ],
                )
            }
            other => bail!(
                "invalid manifest {source_label}: {label} has unknown kind '{other}' (expected git, local-store, editable, or provider)"
            ),
        };
        reject_unknown_fields(table, &allowed, &label, source_label)?;
        for (field, message) in required {
            if !table.contains_key(field) {
                bail!("invalid manifest {source_label}: {label} {message}");
            }
        }
    }
    Ok(())
}

fn validate_rule_entries(value: &toml::Value, source_label: &str) -> Result<()> {
    for entry in entry_table_entries(value, source_label, "rules")? {
        let Some(table) = entry.as_table() else {
            bail!("failed to parse manifest {source_label}: expected rules entries to be tables");
        };
        let slug = entry_identifier(table, "slug", "rule", source_label)?;
        let label = if slug.trim().is_empty() {
            "rule entry".to_string()
        } else {
            format!("rule '{slug}'")
        };
        let kind = entry_kind(table, &label, "store or editable", source_label)?;
        let (allowed, required): (Vec<&str>, Vec<(&str, &str)>) = match kind.as_str() {
            "store" => {
                let mut fields = RULE_COMMON_FIELDS.to_vec();
                fields.extend(["content", "content_hash"]);
                (fields, vec![("content", "is missing inline content")])
            }
            "editable" => {
                let mut fields = RULE_COMMON_FIELDS.to_vec();
                fields.push("path");
                (fields, vec![("path", "requires path")])
            }
            other => bail!(
                "invalid manifest {source_label}: {label} has unknown kind '{other}' (expected store or editable)"
            ),
        };
        reject_unknown_fields(table, &allowed, &label, source_label)?;
        for (field, message) in required {
            if !table.contains_key(field) {
                bail!("invalid manifest {source_label}: {label} {message}");
            }
        }
    }
    Ok(())
}

fn validate_subagent_entries(value: &toml::Value, source_label: &str) -> Result<()> {
    for entry in entry_table_entries(value, source_label, "subagents")? {
        let Some(table) = entry.as_table() else {
            bail!(
                "failed to parse manifest {source_label}: expected subagents entries to be tables"
            );
        };
        let name = entry_identifier(table, "name", "subagent", source_label)?;
        let label = if name.trim().is_empty() {
            "subagent entry".to_string()
        } else {
            format!("subagent '{name}'")
        };
        let kind = entry_kind(table, &label, "store or editable", source_label)?;
        let (allowed, required): (Vec<&str>, Vec<(&str, &str)>) = match kind.as_str() {
            "store" => {
                let mut fields = SUBAGENT_COMMON_FIELDS.to_vec();
                fields.extend(["content", "content_hash"]);
                (fields, vec![("content", "is missing inline content")])
            }
            "editable" => {
                let mut fields = SUBAGENT_COMMON_FIELDS.to_vec();
                fields.push("path");
                (fields, vec![("path", "requires path")])
            }
            other => bail!(
                "invalid manifest {source_label}: {label} has unknown kind '{other}' (expected store or editable)"
            ),
        };
        reject_unknown_fields(table, &allowed, &label, source_label)?;
        for (field, message) in required {
            if !table.contains_key(field) {
                bail!("invalid manifest {source_label}: {label} {message}");
            }
        }
    }
    Ok(())
}

fn entry_identifier(
    table: &toml::Table,
    field: &str,
    noun: &str,
    source_label: &str,
) -> Result<String> {
    match table.get(field) {
        Some(toml::Value::String(value)) => Ok(value.clone()),
        Some(_) => {
            bail!("invalid manifest {source_label}: {noun} field '{field}' must be a string")
        }
        None => bail!(
            "invalid manifest {source_label}: {noun} entry is missing required field '{field}'"
        ),
    }
}

fn entry_kind(
    table: &toml::Table,
    label: &str,
    expected: &str,
    source_label: &str,
) -> Result<String> {
    match table.get("kind") {
        Some(toml::Value::String(kind)) => Ok(kind.clone()),
        Some(_) => bail!(
            "invalid manifest {source_label}: {label} field 'kind' must be a string (expected {expected})"
        ),
        None => bail!(
            "invalid manifest {source_label}: {label} is missing required field 'kind' (expected {expected})"
        ),
    }
}
