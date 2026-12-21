use std::fs;
use std::path::Path;

const CANONICAL_INSTALL_COMMAND: &str =
    "curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh";
const PLANNED_REPO_URL: &str = "https://github.com/otavioabreu27/reality";
const HOMEBREW_INSTALL_COMMAND: &str = "brew install otavioabreu27/tap/rlt";
const TARGETS: [&str; 4] = [
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
];

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read_at_root(file: &str) -> String {
    let path = root().join(file);
    fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("expected {} to exist: {err}", path.display()))
}

fn string_values(value: &toml::Value) -> Vec<&str> {
    value
        .as_array()
        .expect("expected a TOML array")
        .iter()
        .map(|item| item.as_str().expect("expected a TOML string"))
        .collect()
}

#[test]
fn cargo_dist_config_declares_v0_1_targets_checksums_and_homebrew_tap() {
    let raw = read_at_root("dist-workspace.toml");
    let config: toml::Value = toml::from_str(&raw).expect("dist-workspace.toml should parse");
    let dist = &config["dist"];

    assert_eq!(dist["cargo-dist-version"].as_str(), Some("0.34.0"));
    assert_eq!(dist["ci"].as_str(), Some("github"));
    assert_eq!(dist["checksum"].as_str(), Some("sha256"));
    assert_eq!(
        dist["installers"]
            .as_array()
            .map(|_| string_values(&dist["installers"])),
        Some(vec!["homebrew"])
    );
    assert_eq!(
        dist["targets"]
            .as_array()
            .map(|_| string_values(&dist["targets"])),
        Some(TARGETS.to_vec())
    );
    assert_eq!(dist["tap"].as_str(), Some("otavioabreu27/homebrew-tap"));
    assert_eq!(dist["formula"].as_str(), Some("rlt"));
    assert_eq!(
        dist["publish-jobs"]
            .as_array()
            .map(|_| string_values(&dist["publish-jobs"])),
        Some(vec!["homebrew"])
    );

    let lower = raw.to_lowercase();
    for forbidden in ["crates.io", "cargo-binstall", "publish-crates", "windows"] {
        assert!(
            !lower.contains(forbidden),
            "dist-workspace.toml must not advertise or configure '{forbidden}'"
        );
    }
}

#[test]
fn ci_workflow_runs_formatting_clippy_and_tests_on_changes() {
    let ci = read_at_root(".github/workflows/ci.yml");
    for required in [
        "push:",
        "pull_request:",
        "contents: read",
        "cargo fmt --check",
        "cargo clippy -- -D warnings",
        "cargo test",
    ] {
        assert!(ci.contains(required), "ci.yml must contain '{required}'");
    }
}

#[test]
fn release_workflow_triggers_on_version_tags_and_publishes_homebrew_only() {
    let release = read_at_root(".github/workflows/release.yml");
    for required in [
        "push:",
        "tags:",
        "'**[0-9]+.[0-9]+.[0-9]+*'",
        "\"contents\": \"write\"",
        "publish-homebrew-formula",
        "repository: \"otavioabreu27/homebrew-tap\"",
        "secrets.HOMEBREW_TAP_TOKEN",
        "gh release create",
    ] {
        assert!(
            release.contains(required),
            "release.yml must contain '{required}'"
        );
    }

    let lower = release.to_lowercase();
    for forbidden in [
        "crates.io",
        "cargo publish",
        "cargo-binstall",
        "publish-crates",
        "publish-cargo",
        "windows-msvc",
        "pc-windows",
    ] {
        assert!(
            !lower.contains(forbidden),
            "release.yml must not configure or advertise '{forbidden}'"
        );
    }
}

#[test]
fn deploy_runbook_documents_deferred_public_actions_in_safe_order() {
    let deploy = read_at_root("docs/deploy.md");
    let lower = deploy.to_lowercase();
    for forbidden in [
        "ctx",
        "environment",
        "crates.io",
        "cargo-binstall",
        "windows",
    ] {
        assert!(
            !lower.contains(forbidden),
            "docs/deploy.md must not contain forbidden public term '{forbidden}'"
        );
    }

    for required in [
        "HOMEBREW_TAP_TOKEN",
        "otavioabreu27/context-switcher",
        "otavioabreu27/reality",
        "otavioabreu27/homebrew-tap",
        HOMEBREW_INSTALL_COMMAND,
        CANONICAL_INSTALL_COMMAND,
        PLANNED_REPO_URL,
        "GitHub Actions",
        "workflow_dispatch",
        "v0.1.0",
        "gh secret set",
        "gh repo rename",
        "gh repo edit",
        "gh repo create",
        "Gatekeeper",
        "Open Anyway",
        "unsigned",
        "sha256.sum",
        "smoke test",
    ] {
        assert!(
            deploy.contains(required),
            "docs/deploy.md must contain '{required}'"
        );
    }
    for target in TARGETS {
        assert!(
            deploy.contains(target),
            "docs/deploy.md must cover the supported target '{target}'"
        );
    }

    let warning = lower.find("none of the public actions").expect(
        "docs/deploy.md should warn that public actions are not performed during preparation",
    );
    assert!(
        lower[warning..].contains("during preparation"),
        "the preparation warning should be explicit: {warning}"
    );
    let first_step = deploy
        .find("## Step 1")
        .expect("docs/deploy.md should number its deployment steps");
    assert!(
        warning < first_step,
        "the preparation warning must appear before any public action step"
    );
    assert!(
        !deploy.contains("ghp_"),
        "docs/deploy.md must never embed an access token"
    );

    let step_headings: Vec<&str> = deploy
        .lines()
        .filter(|line| line.starts_with("## Step "))
        .collect();
    assert_eq!(
        step_headings.len(),
        5,
        "docs/deploy.md should have five ordered deployment steps: {step_headings:?}"
    );
    assert!(
        step_headings[0].contains("Rename") && step_headings[0].contains("public"),
        "Step 1 should rename the repository and make it public: {}",
        step_headings[0]
    );
    assert!(
        step_headings[1].contains("Homebrew") && step_headings[1].contains("HOMEBREW_TAP_TOKEN"),
        "Step 2 should create the Homebrew tap and configure HOMEBREW_TAP_TOKEN: {}",
        step_headings[1]
    );
    assert!(
        step_headings[2].contains("Pages"),
        "Step 3 should activate GitHub Pages: {}",
        step_headings[2]
    );
    assert!(
        step_headings[3].contains("v0.1.0"),
        "Step 4 should tag and publish v0.1.0: {}",
        step_headings[3]
    );
    assert!(
        step_headings[4].to_lowercase().contains("smoke"),
        "Step 5 should run post-release smoke tests: {}",
        step_headings[4]
    );
}

#[test]
fn public_surfaces_share_canonical_install_assets_and_homebrew_coordinates() {
    let readme = read_at_root("README.md");
    let landing = read_at_root("site/index.html");
    let installer = read_at_root("site/install.sh");
    let release = read_at_root(".github/workflows/release.yml");
    let deploy = read_at_root("docs/deploy.md");

    for (name, content) in [
        ("README.md", &readme),
        ("site/index.html", &landing),
        ("site/install.sh", &installer),
        ("docs/deploy.md", &deploy),
    ] {
        assert!(
            content.contains(CANONICAL_INSTALL_COMMAND),
            "{name} must use the canonical curl install command"
        );
    }

    for (name, content) in [
        ("README.md", &readme),
        ("site/index.html", &landing),
        ("docs/deploy.md", &deploy),
    ] {
        assert!(
            content.contains(HOMEBREW_INSTALL_COMMAND),
            "{name} must use the canonical Homebrew install command"
        );
    }

    for (name, content) in [
        ("README.md", &readme),
        ("site/index.html", &landing),
        ("docs/deploy.md", &deploy),
    ] {
        assert!(
            content.contains(PLANNED_REPO_URL),
            "{name} must link to the planned repository"
        );
    }

    for target in TARGETS {
        assert!(
            installer.contains(target),
            "site/install.sh must map the supported target '{target}'"
        );
    }
    assert!(
        installer.contains("archive=\"reality-$TARGET.tar.xz\""),
        "installer archive naming must match cargo-dist's versionless archives"
    );
    assert!(
        installer.contains("$archive_url.sha256") && installer.contains("sha256.sum"),
        "installer must verify cargo-dist's .sha256 sidecars and sha256.sum"
    );
    assert!(
        release.contains("otavioabreu27/homebrew-tap")
            && deploy.contains("otavioabreu27/homebrew-tap"),
        "the release workflow and deploy runbook must agree on the Homebrew tap"
    );
}
