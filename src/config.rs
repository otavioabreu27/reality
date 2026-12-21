use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::domain::{AgentTarget, write_atomic};

/// Standard XDG base directory layout for `ctx`.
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
            .join("ctx");

        let data_dir = env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir.join(".local/share"))
            .join("ctx");

        Ok(Self {
            config_dir,
            data_dir,
            home_dir,
        })
    }

    pub fn from_roots(home_dir: PathBuf, config_home: PathBuf, data_home: PathBuf) -> Self {
        Self {
            config_dir: config_home.join("ctx"),
            data_dir: data_home.join("ctx"),
            home_dir,
        }
    }

    /// Global configuration file (`$XDG_CONFIG_HOME/ctx/config.toml`).
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    /// Directory containing all named environments (`$XDG_DATA_HOME/ctx/envs`).
    pub fn envs_dir(&self) -> PathBuf {
        self.data_dir.join("envs")
    }

    /// Directory for a single named environment (`$XDG_DATA_HOME/ctx/envs/<name>`).
    pub fn env_dir(&self, name: &str) -> PathBuf {
        self.envs_dir().join(name)
    }

    /// Manifest file for a named environment (`$XDG_DATA_HOME/ctx/envs/<name>/env.toml`).
    pub fn env_manifest_file(&self, name: &str) -> PathBuf {
        self.env_dir(name).join("env.toml")
    }

    /// Directory for stored skills belonging to an environment.
    pub fn env_skills_dir(&self, name: &str) -> PathBuf {
        self.env_dir(name).join("skills")
    }

    /// Directory for stored rules belonging to an environment.
    pub fn env_rules_dir(&self, name: &str) -> PathBuf {
        self.env_dir(name).join("rules")
    }

    /// Central skill/rule content store (`$XDG_DATA_HOME/ctx/store`).
    pub fn store_dir(&self) -> PathBuf {
        self.data_dir.join("store")
    }

    /// Central binding registry (`$XDG_DATA_HOME/ctx/bindings.toml`).
    pub fn bindings_file(&self) -> PathBuf {
        self.data_dir.join("bindings.toml")
    }

    /// Ensure core data directories exist on disk.
    pub fn ensure_dirs(&self) -> Result<()> {
        for dir in [
            &self.config_dir,
            &self.data_dir,
            &self.envs_dir(),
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

    /// Global agent directory path for a given target (e.g. `~/.agents`, `~/.claude`).
    pub fn global_agent_dir(&self, target: AgentTarget) -> Option<PathBuf> {
        match target {
            AgentTarget::Agents => Some(self.home_dir.join(".agents")),
            AgentTarget::Claude => Some(self.home_dir.join(".claude")),
            AgentTarget::CodexOverride => None,
        }
    }
}

/// Global user configuration for `ctx`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Agent targets activated by default when binding a workspace without `--target`.
    #[serde(default = "default_targets")]
    pub default_targets: Vec<AgentTarget>,

    /// Runtime-managed global folder patterns ignored during adoption scans.
    #[serde(default = "default_ignored_global_patterns")]
    pub ignored_global_patterns: Vec<String>,

    /// Optional base URL override for `owner/repo` Git shorthands (defaults to `https://github.com`).
    /// Overridden by the `CTX_GIT_BASE_URL` environment variable when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_base_url: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            default_targets: default_targets(),
            ignored_global_patterns: default_ignored_global_patterns(),
            git_base_url: None,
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
    /// Precedence: `CTX_GIT_BASE_URL` env var -> `config.git_base_url` -> `https://github.com`.
    pub fn effective_git_base_url(&self) -> String {
        if let Ok(env_url) = env::var("CTX_GIT_BASE_URL") {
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
    vec![AgentTarget::Agents, AgentTarget::Claude]
}

fn default_ignored_global_patterns() -> Vec<String> {
    vec!["synced".to_string()]
}
