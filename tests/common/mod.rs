#![allow(dead_code)]

pub mod archive;
pub mod fake_release;
pub mod fake_skillmd;
pub mod host_tools;
pub mod plugin_fixture;
pub mod pty;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::thread;
use std::time::Duration;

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
        Command::from_std(self.rlt_std())
    }

    /// Return a standard-library `rlt` command for PTY and other custom-stdio tests.
    pub fn rlt_std(&self) -> StdCommand {
        let mut cmd = StdCommand::new(env!("CARGO_BIN_EXE_rlt"));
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

/// Retry a process spawn/output operation briefly when another parallel test
/// temporarily holds a just-written executable open (Linux `ETXTBSY`).
pub fn retry_etxtbsy<T>(mut attempt: impl FnMut() -> io::Result<T>, context: &str) -> T {
    let mut last_error = None;
    for _ in 0..50 {
        match attempt() {
            Ok(value) => return value,
            Err(err) if err.raw_os_error() == Some(libc::ETXTBSY) => {
                last_error = Some(err);
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => panic!("{context}: {err}"),
        }
    }
    panic!(
        "{context}: failed after retrying ETXTBSY: {}",
        last_error
            .map(|err| err.to_string())
            .unwrap_or_else(|| "unknown error".to_string())
    );
}

/// Write a minimal valid Skill directory under `dir` and return its path.
pub fn write_skill(dir: &Path, name: &str, desc: &str, body: &str) -> PathBuf {
    fs::create_dir_all(dir).expect("create skill dir");
    let content = format!("---\nname: {name}\ndescription: {desc}\n---\n\n{body}\n");
    fs::write(dir.join("SKILL.md"), content).expect("write SKILL.md");
    dir.to_path_buf()
}

/// Write a Rule markdown file at `path` and return its path.
pub fn write_rule(path: &Path, content: &str) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create rule parent dir");
    }
    fs::write(path, content).expect("write rule file");
    path.to_path_buf()
}

/// Write a Subagent markdown definition with canonical `name`/`description` frontmatter.
pub fn write_subagent(path: &Path, name: &str, description: &str, body: &str) -> PathBuf {
    write_rule(
        path,
        &format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n"),
    )
}

/// Write raw Markdown bytes to `path` (creating parent directories) and return `path`.
pub fn write_text_file(path: &Path, content: &str) -> PathBuf {
    write_rule(path, content)
}

/// Return true when `path` itself is a symbolic link.
pub fn is_symlink(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// Seed the ignored `synced/` cloud bucket under `.claude/skills` and return its file path.
pub fn populate_synced_bucket(home: &Path) -> PathBuf {
    let bucket_file = home.join(".claude/skills/synced/org-bucket/SKILL.md");
    fs::create_dir_all(bucket_file.parent().unwrap()).expect("create synced bucket dir");
    fs::write(
        &bucket_file,
        "---\nname: synced-skill\ndescription: Cloud synced\n---\n\nKeep me.\n",
    )
    .expect("write synced file");
    bucket_file
}

/// Write a Reality Manifest file at `path`, creating parent directories as needed.
pub fn write_manifest(path: &Path, content: &str) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create manifest parent dir");
    }
    fs::write(path, content).expect("write manifest");
    path.to_path_buf()
}

/// Read and parse a TOML file, panicking with a clear message on failure.
pub fn parse_toml_file(path: &Path) -> toml::Value {
    let raw =
        fs::read_to_string(path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
    toml::from_str(&raw).unwrap_or_else(|err| panic!("parse {}: {err}", path.display()))
}

/// Find a TOML array entry by a string field value.
pub fn find_entry<'a>(entries: &'a [toml::Value], key: &str, value: &str) -> &'a toml::Value {
    entries
        .iter()
        .find(|entry| entry[key].as_str() == Some(value))
        .unwrap_or_else(|| panic!("expected entry with {key} = {value}: {entries:?}"))
}

/// Parse a command's stdout bytes as a JSON value.
pub fn parse_json(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).expect("valid JSON output")
}

/// Run `rlt status --json` in `dir` and parse the payload.
pub fn workspace_status(env: &TestEnv, dir: &Path) -> serde_json::Value {
    let out = env
        .rlt()
        .current_dir(dir)
        .args(["status", "--json"])
        .assert()
        .success();
    parse_json(&out.get_output().stdout)
}

/// Run `rlt status --global --json` from the fixture home and parse the payload.
pub fn global_status(env: &TestEnv) -> serde_json::Value {
    let out = env
        .rlt()
        .current_dir(&env.home)
        .args(["status", "--global", "--json"])
        .assert()
        .success();
    parse_json(&out.get_output().stdout)
}

/// Initialize a Git repository in `dir` with deterministic test identity.
pub fn init_git_repo(env: &TestEnv, dir: &Path) {
    fs::create_dir_all(dir).expect("create git repo dir");
    env.git(dir, &["init", "-b", "main"]);
    env.git(dir, &["config", "user.email", "test@example.com"]);
    env.git(dir, &["config", "user.name", "Test User"]);
}

/// Write a Skill package under `root/rel_dir` (or `root` when empty) with the given content.
pub fn write_git_skill(root: &Path, rel_dir: &str, name: &str, description: &str, body: &str) {
    let dir = if rel_dir.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel_dir)
    };
    fs::create_dir_all(&dir).expect("create git skill dir");
    let content = format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n");
    fs::write(dir.join("SKILL.md"), content).expect("write git skill SKILL.md");
}

/// Stage and commit everything in `dir`, returning the new commit SHA.
pub fn commit_all(env: &TestEnv, dir: &Path, message: &str) -> String {
    env.git(dir, &["add", "."]);
    env.git(dir, &["commit", "-m", message]);
    env.git(dir, &["rev-parse", "HEAD"]).trim().to_string()
}

/// Capture a deterministic snapshot of all files, directory entries, and symlinks under `root`.
pub fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, current: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let mut entries: Vec<_> = fs::read_dir(current)
            .unwrap()
            .map(|entry| entry.unwrap())
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                out.insert(format!("{}/", rel.display()).into(), Vec::new());
                walk(root, &path, out);
            } else if meta.file_type().is_symlink() {
                out.insert(
                    rel,
                    fs::read_link(&path)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                        .into_bytes(),
                );
            } else {
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    if root.exists() {
        walk(root, root, &mut out);
    }
    out
}

pub const CANONICAL_INSTALL_COMMAND: &str =
    "curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh";
pub const PLANNED_REPO_URL: &str = "https://github.com/otavioabreu27/reality";
pub const PLANNED_PAGES_URL: &str = "https://otavioabreu27.github.io/reality/";
pub const QUICKSTART_COMMANDS: [&str; 3] = [
    "rlt create work",
    "rlt shift work",
    "rlt install owner/repo",
];
pub const GLOBAL_SCOPE_SHIFT_COMMAND: &str = "rlt shift <reality> --global";
pub const GLOBAL_SCOPE_STATUS_COMMAND: &str = "rlt status --global";
pub const GLOBAL_SCOPE_OFF_COMMAND: &str = "rlt off --global";
pub const GLOBAL_SCOPE_RESTORE_COMMAND: &str = "rlt global restore";
pub const MANIFEST_EXPORT_COMMAND: &str = "rlt export <reality> --output reality.toml";
pub const MANIFEST_EXPORT_WORK_COMMAND: &str = "rlt export work --output reality.toml";
pub const MANIFEST_CREATE_DISCOVERY_COMMAND: &str = "rlt create .";
pub const MANIFEST_CREATE_FROM_FILE_COMMAND: &str = "rlt create --from-file=<path>";
pub const MANIFEST_CREATE_FROM_FILE_COMMAND_HTML: &str = "rlt create --from-file=&lt;path&gt;";
pub const MANIFEST_REPLACE_COMMAND: &str = "rlt create . --replace";
pub const MANIFEST_SHIFT_COMMAND: &str = "rlt create . --shift";
pub const MANIFEST_REPLACE_SHIFT_COMMAND: &str = "rlt create . --replace --shift";
pub const MANIFEST_ALIAS_FLAG: &str = "--file";
pub const SKILLMD_INSTALL_COMMAND: &str = "rlt install skillmd:owner/name";
pub const SKILL_PROVIDER_TERM: &str = "Skill Provider";
pub const SKILLMD_PROVIDER_ID: &str = "skillmd";
pub const SKILLMD_API_BASE: &str = "https://api.skillmd.com";
pub const SKILLMD_API_BASE_ENV: &str = "RLT_SKILLMD_API_BASE";
pub const ADR_0006_PATH: &str = "docs/adr/0006-portable-reality-manifest.md";
pub const ADR_0007_PATH: &str = "docs/adr/0007-skill-provider-strategy-and-skillmd.md";
pub const ADR_0008_PATH: &str = "docs/adr/0008-auto-update.md";
pub const ADR_0009_PATH: &str = "docs/adr/0009-cross-vendor-agent-target-adapters.md";
pub const ADR_0010_PATH: &str = "docs/adr/0010-shared-source-lifecycle-and-latest-propagation.md";
pub const AGENT_TARGETS: [&str; 6] = ["agents", "claude", "codex", "gemini", "deepseek", "cursor"];
pub const SUBAGENT_ADD_COMMAND: &str = "rlt subagent add ./agents/reviewer.md";
pub const SUBAGENT_LIST_COMMAND: &str = "rlt subagent list";
pub const SUBAGENT_REMOVE_COMMAND: &str = "rlt subagent remove reviewer";
pub const PLUGIN_PSTACK_COMMAND: &str = "rlt plugin add owner/repo --subpath pstack";
pub const PLUGIN_LOCAL_COMMAND: &str = "rlt plugin add ./local-plugin";
pub const PLUGIN_LIST_COMMAND: &str = "rlt plugin list";
pub const PLUGIN_UPDATE_COMMAND: &str = "rlt plugin update";
pub const PLUGIN_REMOVE_COMMAND: &str = "rlt plugin remove pstack";
pub const PSTACK_MODELS_RULE_COMMAND: &str = "rlt rule add ./pstack-models.md --name pstack-models";
pub const OBSOLETE_DOC_TERMS: [&str; 7] = [
    "--allow-untrusted",
    "codex-override",
    "local-store",
    "kind = \"store\"",
    "rlt-<slug>",
    "rlt-release-checklist",
    "rlt-writing-voice",
];
pub const NO_AUTO_UPDATE_ENV: &str = "RLT_NO_AUTO_UPDATE";
pub const AUTO_UPDATE_FORCE_ENV: &str = "RLT_AUTO_UPDATE_FORCE";
pub const RELEASE_BASE_URL_ENV: &str = "RLT_RELEASE_BASE_URL";
pub const AUTO_UPDATE_CONFIG_FILE: &str = "$XDG_CONFIG_HOME/reality/config.toml";
pub const AUTO_UPDATE_CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
pub const AUTO_UPDATE_STATE_FILE: &str = "reality/update-check.json";
pub const AUTO_UPDATE_LOCK_FILE: &str = "reality/update.lock";
pub const LEGACY_MANIFEST_IMPORT_PHRASES: [&str; 2] = ["rlt create --file", "--file reality.toml"];
pub const REMOVED_GLOBAL_COMMANDS: [&str; 2] = ["rlt global use", "rlt global off"];
pub const TARGETS: [&str; 4] = [
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
];
// v0.2.0 temporarily publishes Linux archives only while GitHub-hosted macOS runners
// are unavailable; TARGETS keeps the installer's macOS mappings covered.
pub const RELEASE_TARGETS: [&str; 2] = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"];
pub const CI_WORKFLOW: &str = ".github/workflows/ci.yml";
pub const PAGES_WORKFLOW: &str = ".github/workflows/pages.yml";
pub const RELEASE_WORKFLOW: &str = ".github/workflows/v-release.yml";
pub const LANDING_MOTION_SCRIPT: &str = "assets/landing-motion.js";
pub const LANDING_DEMO_SCRIPT: &str = "assets/landing-demo.js";
pub const MAX_LANDING_SCRIPT_BYTES: usize = 25 * 1024;
pub const DEMO_SECTION_OPEN: &str = "<section class=\"section section--demo\" id=\"reality-shift\"";
pub const FEATURES_OPEN: &str = "<section class=\"section section--features\" id=\"features\"";
pub const DEMO_STATUS_ID: &str = "demo-shift-status";
pub const LANDING_ALLOWED_HEX_COLORS: &[&str] = &[
    "#f7f8fa", "#ffffff", "#0b0d12", "#4c5566", "#1a46ff", "#e8edff", "#d8dee8", "#0b0f16",
    "#f1f4f8", "#a6b2c5", "#8fb0ff",
];
pub const DEMO_REDUCED_MOTION_SELECTORS: &[&str] = &[
    ".landing .reality-chip",
    ".landing .reality-workspace",
    ".landing .shift-option",
    ".landing .agent-chip",
    ".landing .demo-projection",
];
pub const DEMO_SHIFT_REDUCED_MOTION_SELECTORS: &[&str] = &[
    ".landing .reality-workspace.is-shifting",
    ".landing .reality-workspace.is-shifting .reality-chip",
    ".landing .reality-workspace.is-shifting .agent-chip",
    ".landing .reality-workspace.is-shifting .workspace-beam",
    ".landing .reality-workspace.is-shifting .shift-option[aria-pressed=\"true\"]",
    ".landing .workspace-beam",
    ".landing .workspace-unchanged",
];
pub const DEMO_MOTION_SCOPE_MARKERS: &[&str] = &[
    ".reality-chip",
    ".reality-workspace",
    ".shift-option",
    ".agent-chip",
    ".demo-projection",
    ".workspace-beam",
    ".workspace-unchanged",
];
pub const LEGACY_OR_UNSUPPORTED_TERMS: &[&str] = &[
    "ctx",
    "environment",
    "crates.io",
    "cargo-binstall",
    "windows",
];
pub const LANDING_FORBIDDEN_DEPENDENCIES: &[&str] = &[
    "http://",
    "https://",
    "//cdn",
    "cdnjs",
    "unpkg",
    "jsdelivr",
    "react",
    "vue",
    "gsap",
    "three.js",
    "webgl",
    "analytics",
    "gtag",
    "googletagmanager",
    "<video",
    ".mp4",
    "fetch(",
    "xmlhttprequest",
    "websocket",
];
pub const LANDING_FORBIDDEN_BEHAVIORS: &[&str] = &[
    "settimeout",
    "setinterval",
    "wheel",
    "scrollto",
    "scrollinto",
    "scrollby",
    "touchmove",
    "preventdefault",
];

pub fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

pub fn read_at_root(file: &str) -> String {
    let path = root().join(file);
    fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("expected {} to exist: {err}", path.display()))
}

pub fn site_dir() -> PathBuf {
    root().join("site")
}

pub fn read_site(file: &str) -> String {
    let path = site_dir().join(file);
    fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("expected {} to exist: {err}", path.display()))
}

pub fn attribute_values<'a>(html: &'a str, attribute: &str) -> Vec<&'a str> {
    let needle = format!("{attribute}=\"");
    let mut values = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find(&needle) {
        let after = &rest[start + needle.len()..];
        if let Some(end) = after.find('"') {
            values.push(&after[..end]);
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    values
}

pub fn assert_local_asset_exists(base_dir: &Path, page: &str, reference: &str) {
    let trimmed = reference.trim_matches(|c| c == '"' || c == '\'');
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("//")
    {
        return;
    }
    let without_suffix = trimmed
        .split(['?', '#'])
        .next()
        .unwrap_or(trimmed)
        .trim_start_matches("./")
        .trim_start_matches('/');
    let asset = base_dir.join(without_suffix);
    let resolved = if asset.is_dir() {
        asset.join("index.html")
    } else {
        asset
    };
    assert!(
        resolved.is_file(),
        "{page} references local asset '{reference}', but {} does not exist",
        resolved.display()
    );
}

pub fn demo_slice(landing: &str) -> &str {
    let start = landing.find(DEMO_SECTION_OPEN).unwrap_or_else(|| {
        panic!("site/index.html must include the demo section: {DEMO_SECTION_OPEN}")
    });
    let after = &landing[start..];
    let end = after
        .find(FEATURES_OPEN)
        .unwrap_or_else(|| panic!("the demo section must sit before the features section"));
    &after[..end]
}

pub fn demo_workspaces(demo: &str) -> (&str, &str) {
    let acme = between(demo, "data-workspace=\"acme\"", "class=\"isolation-cue\"");
    let side = between(demo, "data-workspace=\"side\"", "class=\"benefit-strip\"");
    (acme, side)
}

pub fn hex_colors(css: &str) -> Vec<String> {
    let bytes = css.as_bytes();
    let mut colors = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'#' {
            let start = index;
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_hexdigit() {
                index += 1;
            }
            let len = index - start;
            if len == 4 || len == 7 || len == 9 {
                colors.push(css[start..index].to_ascii_lowercase());
            }
        } else {
            index += 1;
        }
    }
    colors
}

pub fn reduced_motion_block(styles: &str) -> &str {
    let start = styles
        .rfind("@media (prefers-reduced-motion: reduce)")
        .expect("the stylesheet must have a reduced-motion block");
    &styles[start..]
}

pub fn assert_reduced_motion_disables(styles: &str, selectors: &[&str]) {
    let reduced_block = reduced_motion_block(styles);
    for selector in selectors {
        assert!(
            reduced_block.contains(selector),
            "the reduced-motion block must disable motion for '{selector}'"
        );
    }
}

pub fn assert_forbidden_terms_absent(file: &str, content: &str, terms: &[&str]) {
    let lower = content.to_lowercase();
    for term in terms {
        assert!(
            !lower.contains(term),
            "{file} must not contain forbidden legacy or unsupported term '{term}'"
        );
    }
}

pub fn assert_in_order(file: &str, content: &str, needles: &[&str]) {
    let mut offset = 0;
    for needle in needles {
        let Some(found) = content[offset..].find(needle) else {
            panic!("{file} must contain '{needle}' after the preceding required text");
        };
        offset += found + needle.len();
    }
}

pub fn assert_contains_all(file: &str, content: &str, needles: &[&str]) {
    for needle in needles {
        assert!(content.contains(needle), "{file} must contain '{needle}'");
    }
}

pub fn between<'a>(content: &'a str, start: &str, end: &str) -> &'a str {
    let start_index = content
        .find(start)
        .unwrap_or_else(|| panic!("expected to find '{start}'"));
    let after = &content[start_index..];
    let end_index = after
        .find(end)
        .unwrap_or_else(|| panic!("expected to find '{end}' after '{start}'"));
    &after[..end_index]
}

pub fn assert_landing_script_clean(file: &str, content: &str) {
    assert_forbidden_terms_absent(file, content, LEGACY_OR_UNSUPPORTED_TERMS);
    let lower = content.to_lowercase();
    for forbidden in LANDING_FORBIDDEN_DEPENDENCIES {
        assert!(
            !lower.contains(forbidden),
            "{file} must not depend on or reference '{forbidden}'"
        );
    }
    for forbidden in LANDING_FORBIDDEN_BEHAVIORS {
        assert!(
            !lower.contains(forbidden),
            "{file} must not run timers or hijack scrolling ('{forbidden}')"
        );
    }
}

pub fn assert_no_legacy_vocabulary(file: &str, content: &str) {
    assert_forbidden_terms_absent(file, content, LEGACY_OR_UNSUPPORTED_TERMS);
}

/// Return the block nested under a top-level YAML key, without the key line.
pub fn top_level_block<'a>(yaml: &'a str, key: &str) -> Option<&'a str> {
    let header = format!("{key}:");
    let mut offset = 0;
    let mut start = None;
    for line in yaml.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if let Some(block_start) = start {
            if !trimmed.is_empty() && !trimmed.starts_with(' ') && !trimmed.starts_with('#') {
                return Some(&yaml[block_start..offset]);
            }
        } else if trimmed == header || trimmed.starts_with(&format!("{header} ")) {
            start = Some(offset + line.len());
        }
        offset += line.len();
    }
    start.map(|start| &yaml[start..])
}

pub fn trigger_block(workflow: &str) -> &str {
    top_level_block(workflow, "on").expect("workflow should declare an 'on' trigger block")
}

/// Return a job block from the workflow's `jobs:` map, without the job key line.
pub fn job_block<'a>(workflow: &'a str, job: &str) -> Option<&'a str> {
    let jobs = top_level_block(workflow, "jobs")?;
    let marker = format!("  {job}:");
    let mut offset = 0;
    let mut start = None;
    for line in jobs.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if let Some(block_start) = start {
            if line.starts_with("  ")
                && !line.starts_with("   ")
                && !trimmed.trim_start().starts_with('#')
                && !trimmed.trim().is_empty()
            {
                return Some(&jobs[block_start..offset]);
            }
        } else if trimmed == marker || trimmed.starts_with(&format!("{marker} ")) {
            start = Some(offset);
        }
        offset += line.len();
    }
    start.map(|start| &jobs[start..])
}

fn parse_permissions(block: &str) -> BTreeMap<String, String> {
    block
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            let (key, value) = trimmed.split_once(':')?;
            let clean = |text: &str| text.trim().trim_matches(['"', '\'']).to_string();
            Some((clean(key), clean(value)))
        })
        .collect()
}

pub fn top_level_permissions(workflow: &str) -> BTreeMap<String, String> {
    top_level_block(workflow, "permissions")
        .map(parse_permissions)
        .unwrap_or_default()
}

pub fn job_permissions(job_yaml: &str) -> BTreeMap<String, String> {
    let mut indent = None;
    let mut block = String::new();
    for line in job_yaml.lines() {
        let trimmed = line.trim();
        if indent.is_none() {
            if trimmed == "permissions:" {
                indent = Some(line.len() - line.trim_start().len());
            }
            continue;
        }
        let line_indent = line.len() - line.trim_start().len();
        if trimmed.is_empty() {
            continue;
        }
        if line_indent <= indent.unwrap() {
            break;
        }
        block.push_str(line);
        block.push('\n');
    }
    parse_permissions(&block)
}
