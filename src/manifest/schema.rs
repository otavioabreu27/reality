use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::domain::SourceDeclaration;

/// Current portable Reality Manifest schema version.
pub const MANIFEST_SCHEMA_VERSION: u32 = 2;

/// Portable, declarative Reality Manifest stored in a project's `reality.toml`.
///
/// This schema is intentionally separate from runtime Reality state: it never contains
/// `created_at`, `resolved_path`, resolved Source revisions/content hashes, or
/// machine-local Skill Store/cache paths. External Sources are declared once in `sources`
/// and referenced by content entries as the shared latest, with no per-Reality pins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableManifest {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceDeclaration>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<PortableSkill>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<PortableRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<PortableSubagent>,
}

fn default_schema_version() -> u32 {
    MANIFEST_SCHEMA_VERSION
}

/// One portable Skill entry, tagged by its lifecycle/source `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PortableSkill {
    Manual {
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
    Source {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        source: String,
    },
}

impl PortableSkill {
    pub fn name(&self) -> &str {
        match self {
            PortableSkill::Manual { name, .. }
            | PortableSkill::Editable { name, .. }
            | PortableSkill::Source { name, .. } => name,
        }
    }

    pub fn description(&self) -> Option<&str> {
        match self {
            PortableSkill::Manual { description, .. }
            | PortableSkill::Editable { description, .. }
            | PortableSkill::Source { description, .. } => description.as_deref(),
        }
    }
}

/// One portable Rule entry, tagged by its lifecycle/source `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PortableRule {
    Manual {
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
    Source {
        slug: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        source: String,
    },
}

impl PortableRule {
    pub fn slug(&self) -> &str {
        match self {
            PortableRule::Manual { slug, .. }
            | PortableRule::Editable { slug, .. }
            | PortableRule::Source { slug, .. } => slug,
        }
    }

    pub fn description(&self) -> Option<&str> {
        match self {
            PortableRule::Manual { description, .. }
            | PortableRule::Editable { description, .. }
            | PortableRule::Source { description, .. } => description.as_deref(),
        }
    }
}

/// One portable Subagent entry, tagged by its lifecycle/source `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PortableSubagent {
    Manual {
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
    Source {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        source: String,
    },
}

impl PortableSubagent {
    pub fn name(&self) -> &str {
        match self {
            PortableSubagent::Manual { name, .. }
            | PortableSubagent::Editable { name, .. }
            | PortableSubagent::Source { name, .. } => name,
        }
    }

    pub fn description(&self) -> Option<&str> {
        match self {
            PortableSubagent::Manual { description, .. }
            | PortableSubagent::Editable { description, .. }
            | PortableSubagent::Source { description, .. } => description.as_deref(),
        }
    }
}

const TOP_LEVEL_FIELDS: [&str; 7] = [
    "schema_version",
    "name",
    "description",
    "sources",
    "skills",
    "rules",
    "subagents",
];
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

        if let Some(value) = table.get("schema_version") {
            match value.as_integer() {
                Some(version) if version == MANIFEST_SCHEMA_VERSION as i64 => {}
                Some(version) => bail!(
                    "manifest {source_label} has unsupported schema_version {version}; expected {MANIFEST_SCHEMA_VERSION}"
                ),
                None => bail!(
                    "manifest {source_label} has invalid schema_version: expected {MANIFEST_SCHEMA_VERSION}"
                ),
            }
        }

        if let Some(sources) = table.get("sources") {
            validate_source_entries(sources, source_label)?;
        }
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

fn validate_source_entries(value: &toml::Value, source_label: &str) -> Result<()> {
    for entry in entry_table_entries(value, source_label, "sources")? {
        let Some(table) = entry.as_table() else {
            bail!("failed to parse manifest {source_label}: expected sources entries to be tables");
        };
        let id = entry_identifier(table, "id", "source", source_label)?;
        let label = if id.trim().is_empty() {
            "source entry".to_string()
        } else {
            format!("source '{id}'")
        };
        let kind = entry_kind(table, &label, "git or provider", source_label)?;
        let (allowed, required): (Vec<&str>, Vec<(&str, &str)>) = match kind.as_str() {
            "git" => {
                let allowed = vec![
                    "id",
                    "kind",
                    "url",
                    "git_ref",
                    "subpath",
                    "components",
                ];
                (
                    allowed,
                    vec![("url", "has incomplete git source: url is required")],
                )
            }
            "provider" => {
                let allowed = vec!["id", "kind", "provider", "locator"];
                (
                    allowed,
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
            "plugin" => {
                let allowed = vec![
                    "id",
                    "kind",
                    "url",
                    "path",
                    "git_ref",
                    "subpath",
                    "components",
                ];
                let has_url = table.contains_key("url");
                let has_path = table.contains_key("path");
                if has_url == has_path {
                    bail!(
                        "invalid manifest {source_label}: {label} must specify exactly one of url or path"
                    );
                }
                (allowed, Vec::new())
            }
            other => bail!(
                "invalid manifest {source_label}: {label} has unknown kind '{other}' (expected git, provider, or plugin)"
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
        let kind = entry_kind(table, &label, "manual, editable, or source", source_label)?;
        let (allowed, required): (Vec<&str>, Vec<(&str, &str)>) = match kind.as_str() {
            "manual" => {
                let mut fields = SKILL_COMMON_FIELDS.to_vec();
                fields.extend(["origin", "content_hash"]);
                (fields, vec![("origin", "is missing manual origin path")])
            }
            "editable" => {
                let mut fields = SKILL_COMMON_FIELDS.to_vec();
                fields.push("path");
                (fields, vec![("path", "requires path")])
            }
            "source" => {
                let mut fields = SKILL_COMMON_FIELDS.to_vec();
                fields.push("source");
                (fields, vec![("source", "requires source")])
            }
            other => bail!(
                "invalid manifest {source_label}: {label} has unknown kind '{other}' (expected manual, editable, or source)"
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
        let kind = entry_kind(table, &label, "manual, editable, or source", source_label)?;
        let (allowed, required): (Vec<&str>, Vec<(&str, &str)>) = match kind.as_str() {
            "manual" => {
                let mut fields = RULE_COMMON_FIELDS.to_vec();
                fields.extend(["content", "content_hash"]);
                (fields, vec![("content", "is missing inline content")])
            }
            "editable" => {
                let mut fields = RULE_COMMON_FIELDS.to_vec();
                fields.push("path");
                (fields, vec![("path", "requires path")])
            }
            "source" => {
                let mut fields = RULE_COMMON_FIELDS.to_vec();
                fields.push("source");
                (fields, vec![("source", "requires source")])
            }
            other => bail!(
                "invalid manifest {source_label}: {label} has unknown kind '{other}' (expected manual, editable, or source)"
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
        let kind = entry_kind(table, &label, "manual, editable, or source", source_label)?;
        let (allowed, required): (Vec<&str>, Vec<(&str, &str)>) = match kind.as_str() {
            "manual" => {
                let mut fields = SUBAGENT_COMMON_FIELDS.to_vec();
                fields.extend(["content", "content_hash"]);
                (fields, vec![("content", "is missing inline content")])
            }
            "editable" => {
                let mut fields = SUBAGENT_COMMON_FIELDS.to_vec();
                fields.push("path");
                (fields, vec![("path", "requires path")])
            }
            "source" => {
                let mut fields = SUBAGENT_COMMON_FIELDS.to_vec();
                fields.push("source");
                (fields, vec![("source", "requires source")])
            }
            other => bail!(
                "invalid manifest {source_label}: {label} has unknown kind '{other}' (expected manual, editable, or source)"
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
