use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::domain::{write_atomic, AgentTarget};

pub const UPDATE_STATE_FILE_NAME: &str = "update-check.json";
pub const UPDATE_LOCK_FILE_NAME: &str = "update.lock";

/// Standard XDG base directory layout for `rlt`.
///
/// Honors `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, and `HOME` for hermetic testing
/// and standard Linux/macOS user layouts.
#[derive(Debug, Clone)]
pub struct XdgPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub home_dir: PathBuf,
}

impl XdgPaths {
    pub fn from_env() -> Result<Self> {
        let home_dir = env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .context("HOME environment variable is not set")?;

        let config_dir = env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir.join(".config"))
            .join("reality");

        let data_dir = env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir.join(".local/share"))
            .join("reality");

        Ok(Self {
            config_dir,
            data_dir,
            home_dir,
        })
    }

    pub fn from_roots(home_dir: PathBuf, config_home: PathBuf, data_home: PathBuf) -> Self {
        Self {
            config_dir: config_home.join("reality"),
            data_dir: data_home.join("reality"),
            home_dir,
        }
    }

    /// Global configuration file (`$XDG_CONFIG_HOME/reality/config.toml`).
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    /// Directory containing all named Realities (`$XDG_DATA_HOME/reality/realities`).
    pub fn realities_dir(&self) -> PathBuf {
        self.data_dir.join("realities")
    }

    /// Directory for a single named Reality (`$XDG_DATA_HOME/reality/realities/<name>`).
    pub fn reality_dir(&self, name: &str) -> PathBuf {
        self.realities_dir().join(name)
    }

    /// Manifest file for a named Reality (`$XDG_DATA_HOME/reality/realities/<name>/reality.toml`).
    pub fn reality_manifest_file(&self, name: &str) -> PathBuf {
        self.reality_dir(name).join("reality.toml")
    }

    /// Directory for stored skills belonging to a Reality.
    pub fn reality_skills_dir(&self, name: &str) -> PathBuf {
        self.reality_dir(name).join("skills")
    }

    /// Directory for stored rules belonging to a Reality.
    pub fn reality_rules_dir(&self, name: &str) -> PathBuf {
        self.reality_dir(name).join("rules")
    }

    /// Directory for stored Subagent definitions belonging to a Reality.
    pub fn reality_subagents_dir(&self, name: &str) -> PathBuf {
        self.reality_dir(name).join("subagents")
    }

    /// Central skill/rule content store (`$XDG_DATA_HOME/reality/store`).
    pub fn store_dir(&self) -> PathBuf {
        self.data_dir.join("store")
    }

    /// Central bindings state file (`$XDG_DATA_HOME/reality/bindings.toml`).
    pub fn bindings_file(&self) -> PathBuf {
        self.data_dir.join("bindings.toml")
    }

    /// Auto-update check state file (`$XDG_DATA_HOME/reality/update-check.json`).
    pub fn update_state_file(&self) -> PathBuf {
        self.data_dir.join(UPDATE_STATE_FILE_NAME)
    }

    /// Best-effort auto-update concurrency lock (`$XDG_DATA_HOME/reality/update.lock`).
    pub fn update_lock_file(&self) -> PathBuf {
        self.data_dir.join(UPDATE_LOCK_FILE_NAME)
    }

    /// Shared external Source registry directory (`$XDG_DATA_HOME/reality/sources`).
    pub fn sources_dir(&self) -> PathBuf {
        self.data_dir.join("sources")
    }

    /// Shared external Source registry/latest state file.
    pub fn source_registry_file(&self) -> PathBuf {
        self.sources_dir().join("registry.json")
    }

    /// Ensure core data directories exist on disk.
    pub fn ensure_dirs(&self) -> Result<()> {
        for dir in [
            &self.config_dir,
            &self.data_dir,
            &self.realities_dir(),
            &self.store_dir(),
        ] {
            fs::create_dir_all(dir)
                .with_context(|| format!("failed to create directory {}", dir.display()))?;
        }
        Ok(())
    }

    /// Load global `Config`, returning defaults if no config file exists yet.
    pub fn load_config(&self) -> Result<Config> {
        let path = self.config_file();
        if !path.exists() {
            return Ok(Config::default());
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("failed to read config {}", path.display()))?;
        toml::from_str(&raw).with_context(|| format!("failed to parse config {}", path.display()))
    }

    /// Save global `Config` atomically.
    pub fn save_config(&self, config: &Config) -> Result<()> {
        let path = self.config_file();
        let raw = toml::to_string_pretty(config).context("failed to serialize config")?;
        write_atomic(&path, raw.as_bytes())
    }
}

/// Global user configuration for `rlt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Agent targets projected by default when binding a workspace without `--target`.
    #[serde(default = "default_targets")]
    pub default_targets: Vec<AgentTarget>,

    /// Runtime-managed global folder patterns ignored during adoption scans.
    #[serde(default = "default_ignored_global_patterns")]
    pub ignored_global_patterns: Vec<String>,

    /// Optional base URL override for `owner/repo` Git shorthands (defaults to `https://github.com`).
    /// Overridden by the `RLT_GIT_BASE_URL` environment variable when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_base_url: Option<String>,

    /// Allow interactive invocations to check for and install newer stable releases.
    /// Defaults to `true` so existing configuration files stay backward-compatible.
    #[serde(default = "default_auto_update")]
    pub auto_update: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            default_targets: default_targets(),
            ignored_global_patterns: default_ignored_global_patterns(),
            git_base_url: None,
            auto_update: default_auto_update(),
        }
    }
}

impl Config {
    pub fn is_ignored_global_entry(&self, path: &Path) -> bool {
        let path_str = path.to_string_lossy();
        self.ignored_global_patterns.iter().any(|pattern| {
            path.components()
                .any(|c| c.as_os_str().to_string_lossy() == *pattern)
                || path_str.contains(pattern)
        })
    }

    /// Resolve the effective Git base URL for `owner/repo` shorthands.
    ///
    /// Precedence: `RLT_GIT_BASE_URL` environment variable -> `config.git_base_url` -> `https://github.com`.
    pub fn effective_git_base_url(&self) -> String {
        if let Ok(env_url) = env::var("RLT_GIT_BASE_URL") {
            let trimmed = env_url.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        if let Some(cfg_url) = &self.git_base_url {
            let trimmed = cfg_url.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        "https://github.com".to_string()
    }
}

fn default_targets() -> Vec<AgentTarget> {
    AgentTarget::all().to_vec()
}

fn default_ignored_global_patterns() -> Vec<String> {
    vec!["synced".to_string()]
}

fn default_auto_update() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn default_targets_include_all_builtin_adapters() {
        assert_eq!(
            Config::default().default_targets,
            crate::targets::AgentTarget::all().to_vec()
        );
    }

    #[test]
    fn auto_update_defaults_to_true_for_new_and_existing_configs() {
        assert!(Config::default().auto_update);
        let legacy: Config = toml::from_str("default_targets = [\"claude\"]\n")
            .expect("parse config without auto_update");
        assert!(legacy.auto_update);
        let disabled: Config =
            toml::from_str("auto_update = false\n").expect("parse config with auto_update false");
        assert!(!disabled.auto_update);
    }
}
