mod common;

use common::{
    assert_no_legacy_vocabulary, job_block, read_at_root, root, top_level_permissions,
    trigger_block, CANONICAL_INSTALL_COMMAND, CI_WORKFLOW, OBSOLETE_DOC_TERMS, PLANNED_REPO_URL,
    RELEASE_TARGETS, RELEASE_WORKFLOW, TARGETS,
};

const RELEASE_FORBIDDEN_TERMS: &[&str] = &[
    "crates.io",
    "cargo publish",
    "cargo-binstall",
    "publish-crates",
    "publish-cargo",
    "windows-msvc",
    "pc-windows",
];

fn string_values(value: &toml::Value) -> Vec<&str> {
    value
        .as_array()
        .expect("expected a TOML array")
        .iter()
        .map(|item| item.as_str().expect("expected a TOML string"))
        .collect()
}

#[test]
fn cargo_dist_config_declares_linux_targets_and_checksums_without_homebrew() {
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
        Some(Vec::<&str>::new())
    );
    assert_eq!(
        dist["targets"]
            .as_array()
            .map(|_| string_values(&dist["targets"])),
        Some(RELEASE_TARGETS.to_vec())
    );
    assert!(
        dist.get("tap").is_none(),
        "v0.1 must not configure a Homebrew tap"
    );
    assert!(
        dist.get("formula").is_none(),
        "v0.1 must not publish a Homebrew formula"
    );
    assert!(
        dist.get("publish-jobs").is_none(),
        "v0.1 must not configure Homebrew publish jobs"
    );
    assert_eq!(dist["tag-namespace"].as_str(), Some("v"));
    assert_eq!(dist["pr-run-mode"].as_str(), Some("skip"));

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
    let ci = read_at_root(CI_WORKFLOW);
    let trigger = trigger_block(&ci);
    assert!(
        trigger.contains("push:") && trigger.contains("pull_request:"),
        "ci.yml must run on pushes and pull requests: {trigger}"
    );
    assert_eq!(
        top_level_permissions(&ci)
            .get("contents")
            .map(String::as_str),
        Some("read"),
        "ci.yml should keep minimal read-only contents permissions"
    );
    for required in [
        "dtolnay/rust-toolchain@stable",
        "cargo fmt --check",
        "cargo clippy -- -D warnings",
        "cargo test",
    ] {
        assert!(ci.contains(required), "ci.yml must contain '{required}'");
    }
}

#[test]
fn release_workflow_triggers_on_v_tags_and_publishes_github_release_only() {
    let release = read_at_root(RELEASE_WORKFLOW);
    let trigger = trigger_block(&release);
    assert!(
        trigger.contains("push:") && trigger.contains("tags:"),
        "release workflow must be tag-push triggered: {trigger}"
    );
    for unsupported_trigger in ["pull_request", "workflow_dispatch", "branches:"] {
        assert!(
            !trigger.contains(unsupported_trigger),
            "release workflow must not trigger on {unsupported_trigger}: {trigger}"
        );
    }
    let tag_lines: Vec<&str> = trigger
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("- "))
        .collect();
    assert!(
        !tag_lines.is_empty(),
        "release workflow should declare a tag filter: {trigger}"
    );
    for line in &tag_lines {
        let pattern = line
            .trim_start_matches("- ")
            .trim_matches(|c| c == '\'' || c == '"');
        assert!(
            pattern.starts_with('v'),
            "release workflow must only trigger on v* tags, got filter '{pattern}'"
        );
    }

    let permissions = top_level_permissions(&release);
    assert_eq!(
        permissions.get("contents").map(String::as_str),
        Some("write"),
        "release workflow needs contents: write to create the GitHub Release"
    );

    for job in [
        "plan",
        "build-local-artifacts",
        "build-global-artifacts",
        "host",
        "announce",
    ] {
        assert!(
            job_block(&release, job).is_some(),
            "release workflow must contain the '{job}' job"
        );
    }
    assert!(
        job_block(&release, "publish-homebrew-formula").is_none(),
        "release workflow must not have a Homebrew publish job in v0.1"
    );

    let host = job_block(&release, "host").expect("host job");
    assert!(
        host.contains("dist host") && host.contains("gh release"),
        "host job should publish the GitHub Release artifacts: {host}"
    );

    let lower = release.to_lowercase();
    for forbidden in RELEASE_FORBIDDEN_TERMS {
        assert!(
            !lower.contains(forbidden),
            "release workflow must not configure or advertise '{forbidden}'"
        );
    }
    for forbidden in ["homebrew", "homebrew_tap_token"] {
        assert!(
            !lower.contains(forbidden),
            "release workflow must not reference '{forbidden}' in v0.1"
        );
    }

    let legacy_workflow = root().join(".github/workflows/release.yml");
    assert!(
        !legacy_workflow.exists(),
        "the old release.yml must be removed after cargo-dist tag-namespace generation"
    );
}

#[test]
fn deploy_runbook_reflects_current_release_state_and_next_release_steps() {
    let deploy = read_at_root("docs/deploy.md");
    assert_no_legacy_vocabulary("docs/deploy.md", &deploy);
    let lower = deploy.to_lowercase();

    for required in [
        "otavioabreu27/reality",
        CANONICAL_INSTALL_COMMAND,
        PLANNED_REPO_URL,
        "GitHub Actions",
        "workflow_dispatch",
        "v0.1.0",
        "v0.2.0",
        "v0.3.0",
        "first Auto-Update-capable release",
        "already-released `v0.1.0` predates Auto-Update",
        "Auto-Update",
        "dist-manifest.json",
        "tar -xJf",
        "with xz support",
        "`tar` with xz support",
        "Gatekeeper",
        "Open Anyway",
        "unsigned",
        "sha256.sum",
        "cargo fmt --check",
        "cargo clippy -- -D warnings",
        "cargo test",
        "dist plan",
        "dist generate --check --mode ci",
    ] {
        assert!(
            deploy.contains(required) || lower.contains(&required.to_lowercase()),
            "docs/deploy.md must contain '{required}'"
        );
    }
    assert!(
        lower.contains("smoke test"),
        "docs/deploy.md must cover post-release smoke tests"
    );
    assert!(
        lower.contains("homebrew distribution is deferred"),
        "docs/deploy.md should state that Homebrew is deferred beyond v0.1"
    );
    for target in TARGETS {
        assert!(
            deploy.contains(target),
            "docs/deploy.md must cover the supported target '{target}'"
        );
    }

    let current_state = lower
        .find("current state")
        .expect("docs/deploy.md should describe the current deployment state");
    let first_step = deploy
        .find("## Step ")
        .expect("docs/deploy.md should number its release steps");
    assert!(
        current_state < first_step,
        "the current-state note must appear before any release step"
    );
    assert!(
        lower.contains("tagged and released"),
        "docs/deploy.md should state that v0.1.0–v0.3.0 are already released"
    );
    let current_state_note = &deploy[..first_step];
    assert!(
        current_state_note.contains("`v0.3.0`")
            && current_state_note
                .to_lowercase()
                .contains("current release"),
        "docs/deploy.md current-state note should describe v0.3.0 as the current release"
    );
    let step1 = deploy
        .find("## Step 1")
        .expect("docs/deploy.md should have a Step 1 section");
    let prerequisites = &deploy[..step1];
    assert!(
        prerequisites.contains("substitute the intended next tag"),
        "docs/deploy.md prerequisites should tell maintainers to substitute the intended next tag"
    );
    assert!(
        prerequisites.contains("dist plan --tag=v0.4.0"),
        "docs/deploy.md prerequisites should use the next tag v0.4.0 as the dist plan example"
    );
    assert!(
        !deploy.contains("dist plan --tag=v0.3.0"),
        "docs/deploy.md must not reuse the current released v0.3.0 tag as the next-release dist plan example"
    );

    let step2_start = deploy
        .find("## Step 2")
        .expect("docs/deploy.md should have a Step 2 section");
    let step3_start = deploy
        .find("## Step 3")
        .expect("docs/deploy.md should have a Step 3 section");
    let step4_start = deploy
        .find("## Step 4")
        .expect("docs/deploy.md should have a Step 4 section");
    let step1_section = &deploy[step1..step2_start];
    let step2_section = &deploy[step2_start..step3_start];
    let step3_section = &deploy[step3_start..step4_start];
    let step4_section = &deploy[step4_start..];

    assert!(
        step1_section.contains("gh release view v0.3.0")
            && step1_section.contains("`v0.2.0`")
            && step1_section.contains("`v0.1.0`"),
        "docs/deploy.md Step 1 should verify the current v0.3.0 release and historical v0.2.0/v0.1.0 releases"
    );
    assert!(
        step2_section.contains("git tag -a v0.4.0")
            && step2_section.contains("git push origin v0.4.0"),
        "docs/deploy.md Step 2 should use the next tag v0.4.0 as the example to tag and push"
    );
    assert!(
        !step2_section.contains("v0.3.0"),
        "docs/deploy.md Step 2 must not reuse the current v0.3.0 tag as the next tag to publish"
    );
    assert!(
        step3_section.contains("gh release view v0.4.0")
            && step3_section.contains("gh release download v0.4.0")
            && step3_section.contains("\"announcement_tag\": \"v0.4.0\""),
        "docs/deploy.md Step 3 should verify the next release v0.4.0 assets, manifest, and checksums"
    );
    assert!(
        !step3_section.contains("v0.3.0"),
        "docs/deploy.md Step 3 must not reuse the current v0.3.0 tag as the next release to verify"
    );
    assert!(
        step4_section.contains("--version v0.4.0")
            && step4_section.contains("update to `v0.4.0`")
            && !step4_section.contains("--version v0.3.0")
            && !step4_section.contains("update to `v0.3.0`"),
        "docs/deploy.md Step 4 installer, version, and Auto-Update smoke examples should use the next tag v0.4.0"
    );
    assert!(
        !lower.contains("no `v0.1.0` tag") && !lower.contains("exists yet"),
        "docs/deploy.md must not claim v0.1.0 is not released yet"
    );
    assert!(
        !deploy.contains("ghp_"),
        "docs/deploy.md must never embed an access token"
    );

    let step_headings: Vec<&str> = deploy
        .lines()
        .filter(|line| line.starts_with("## Step "))
        .collect();
    let required_steps: [(&str, &[&str]); 4] = [
        ("verify the current public state", &["verify", "public"]),
        ("tag and publish the next release", &["tag", "release"]),
        (
            "verify release assets, manifest, and checksums",
            &["verify", "manifest", "checksums"],
        ),
        ("run post-release smoke tests", &["smoke"]),
    ];
    let mut next = 0;
    for (label, needles) in required_steps {
        let found = step_headings[next..]
            .iter()
            .position(|heading| {
                let heading = heading.to_lowercase();
                needles.iter().all(|needle| heading.contains(needle))
            })
            .unwrap_or_else(|| {
                panic!(
                    "docs/deploy.md should have an ordered step to {label}; headings: {step_headings:?}"
                )
            });
        next += found + 1;
    }
}

#[test]
fn public_surfaces_share_canonical_install_assets_and_checksums() {
    let readme = read_at_root("README.md");
    let landing = read_at_root("site/index.html");
    let getting_started = read_at_root("site/getting-started/index.html");
    let installer = read_at_root("site/install.sh");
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
        ("site/getting-started/index.html", &getting_started),
    ] {
        let lower = content.to_lowercase();
        assert!(
            !lower.contains("brew install") && !lower.contains("homebrew"),
            "{name} must not advertise Homebrew in v0.1"
        );
        assert!(
            content.contains("Skills, Rules, and Subagents"),
            "{name} must present the cross-vendor Skills, Rules, and Subagents model"
        );
        for obsolete in OBSOLETE_DOC_TERMS {
            assert!(
                !content.contains(obsolete),
                "{name} must not keep obsolete model term '{obsolete}'"
            );
        }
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
}
