#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;

use assert_cmd::Command;
use tempfile::TempDir;

/// Hermetic filesystem fixture for black-box `rlt` CLI integration tests.
///
/// Isolates `HOME`, `XDG_CONFIG_HOME`, and `XDG_DATA_HOME` in a temporary
/// directory so tests never touch the developer's real configuration or data.
pub struct TestEnv {
    _root: TempDir,
    pub home: PathBuf,
    pub config_home: PathBuf,
    pub data_home: PathBuf,
    pub workspaces_root: PathBuf,
}

impl TestEnv {
    pub fn new() -> Self {
        let root = TempDir::new().expect("create temp dir for TestEnv");
        let home = root.path().join("home");
        let config_home = root.path().join("config");
        let data_home = root.path().join("data");
        let workspaces_root = root.path().join("workspaces");

        for dir in [&home, &config_home, &data_home, &workspaces_root] {
            fs::create_dir_all(dir).expect("create fixture dir");
        }

        Self {
            _root: root,
            home,
            config_home,
            data_home,
            workspaces_root,
        }
    }

    /// Return an `rlt` command configured with hermetic HOME/XDG variables.
    pub fn rlt(&self) -> Command {
        let mut cmd = Command::cargo_bin("rlt").expect("locate rlt binary");
        cmd.env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.config_home)
            .env("XDG_DATA_HOME", &self.data_home)
            .env_remove("NO_COLOR");
        cmd
    }

    /// Create a real Git repository workspace with an initial commit and `.gitignore`.
    pub fn create_git_workspace(&self, name: &str) -> PathBuf {
        let dir = self.workspaces_root.join(name);
        fs::create_dir_all(&dir).expect("create workspace dir");
        fs::write(dir.join("README.md"), format!("# {name}\n")).expect("write README");
        fs::write(dir.join(".gitignore"), "/build\n").expect("write .gitignore");

        self.git(&dir, &["init", "-b", "main"]);
        self.git(&dir, &["config", "user.email", "test@example.com"]);
        self.git(&dir, &["config", "user.name", "Test User"]);
        self.git(&dir, &["add", "."]);
        self.git(&dir, &["commit", "-m", "initial commit"]);

        dir.canonicalize().expect("canonicalize workspace")
    }

    /// Create a plain non-Git directory workspace.
    pub fn create_plain_workspace(&self, name: &str) -> PathBuf {
        let dir = self.workspaces_root.join(name);
        fs::create_dir_all(&dir).expect("create plain workspace dir");
        dir.canonicalize().expect("canonicalize plain workspace")
    }

    /// Run a git command inside `dir`, asserting success.
    pub fn git(&self, dir: &Path, args: &[&str]) -> String {
        let output = StdCommand::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("utf8 git stdout")
    }

    /// Assert `git status --porcelain` is completely empty for `dir`.
    pub fn assert_git_clean(&self, dir: &Path) {
        let status = self.git(dir, &["status", "--porcelain"]);
        assert!(
            status.trim().is_empty(),
            "expected clean git status in {}, got:\n{}",
            dir.display(),
            status
        );
    }

    /// Read the `.git/info/exclude` file content for `dir`.
    pub fn read_git_exclude(&self, dir: &Path) -> String {
        fs::read_to_string(dir.join(".git/info/exclude")).unwrap_or_default()
    }

    /// Path to the managed Reality manifest TOML inside XDG data home.
    pub fn reality_manifest_path(&self, reality_name: &str) -> PathBuf {
        self.data_home
            .join("reality")
            .join("realities")
            .join(reality_name)
            .join("reality.toml")
    }
}

impl Default for TestEnv {
    fn default() -> Self {
        Self::new()
    }
}
