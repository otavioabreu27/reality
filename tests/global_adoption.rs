mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::TestEnv;
use predicates::prelude::*;

fn write_skill(dir: &Path, name: &str, desc: &str, body: &str) -> PathBuf {
    fs::create_dir_all(dir).expect("create skill dir");
    let content = format!("---\nname: {name}\ndescription: {desc}\n---\n\n{body}\n");
    fs::write(dir.join("SKILL.md"), content).expect("write SKILL.md");
    dir.to_path_buf()
}

fn write_rule(path: &Path, content: &str) -> PathBuf {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create rule parent dir");
    }
    fs::write(path, content).expect("write rule file");
    path.to_path_buf()
}

fn populate_synced_bucket(home: &Path) -> PathBuf {
    let bucket_file = home.join(".claude/skills/synced/org-bucket/SKILL.md");
    fs::create_dir_all(bucket_file.parent().unwrap()).expect("create synced bucket dir");
    fs::write(
        &bucket_file,
        "---\nname: synced-skill\ndescription: Cloud synced\n---\n\nKeep me.\n",
    )
    .expect("write synced file");
    bucket_file
}

fn is_symlink(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

#[test]
fn init_snapshots_pre_reality_global_adopts_into_reality_empties_globals_and_preserves_synced() {
    let env = TestEnv::new();

    write_skill(
        &env.home.join(".agents/skills/rust-helper"),
        "rust-helper",
        "Helps with Rust code",
        "# Rust Helper\nUse idiomatic Rust.",
    );
    write_skill(
        &env.home.join(".claude/skills/review-pr"),
        "review-pr",
        "Reviews pull requests",
        "# Review PR\nBe thorough.",
    );
    write_rule(
        &env.home.join(".claude/rules/Team Style.md"),
        "# Team Style\nAlways format code with rustfmt.\n",
    );
    let synced_file = populate_synced_bucket(&env.home);

    env.rlt()
        .args(["init", "--into", "work"])
        .assert()
        .success();

    assert!(env.reality_manifest_path("pre-reality-global").is_file());
    assert!(env.reality_manifest_path("work").is_file());

    let pkgs = env
        .rlt()
        .args(["packages", "--reality", "work", "--json"])
        .assert()
        .success();
    let pkgs_json: serde_json::Value =
        serde_json::from_slice(&pkgs.get_output().stdout).expect("valid packages json");
    let pkg_names: Vec<&str> = pkgs_json
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(pkg_names, vec!["review-pr", "rust-helper"]);

    let rules = env
        .rlt()
        .args(["rule", "list", "--reality", "work", "--json"])
        .assert()
        .success();
    let rules_json: serde_json::Value =
        serde_json::from_slice(&rules.get_output().stdout).expect("valid rules json");
    let rule_slugs: Vec<&str> = rules_json
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["slug"].as_str().unwrap())
        .collect();
    assert_eq!(rule_slugs, vec!["team-style"]);

    // Snapshot reality `pre-reality-global` also lists the same skills & rules.
    let snap_pkgs = env
        .rlt()
        .args(["packages", "--reality", "pre-reality-global", "--json"])
        .assert()
        .success();
    let snap_pkgs_json: serde_json::Value =
        serde_json::from_slice(&snap_pkgs.get_output().stdout).expect("valid snap packages json");
    let snap_pkg_names: Vec<&str> = snap_pkgs_json
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(snap_pkg_names, vec!["review-pr", "rust-helper"]);

    // Unmanaged global items were removed.
    assert!(!env.home.join(".agents/skills/rust-helper").exists());
    assert!(!env.home.join(".claude/skills/review-pr").exists());
    assert!(!env.home.join(".claude/rules/Team Style.md").exists());

    // `synced/` cloud-sync subtree is untouched.
    assert!(synced_file.is_file());
    assert!(fs::read_to_string(&synced_file)
        .unwrap()
        .contains("Keep me."));
}

#[test]
fn init_non_tty_without_flags_fails_cleanly_and_yes_uses_default_reality() {
    let env = TestEnv::new();
    write_skill(
        &env.home.join(".agents/skills/lint-fix"),
        "lint-fix",
        "Fixes lint errors",
        "# Lint Fix\n",
    );

    env.rlt()
        .args(["init"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--into"));

    // Nothing deleted on refusal.
    assert!(env.home.join(".agents/skills/lint-fix/SKILL.md").is_file());

    env.rlt().args(["init", "--yes"]).assert().success();
    assert!(env.reality_manifest_path("default").is_file());
    assert!(env.reality_manifest_path("pre-reality-global").is_file());
    assert!(!env.home.join(".agents/skills/lint-fix").exists());

    // Running init again when clean succeeds idempotently.
    env.rlt().args(["init"]).assert().success();
}

#[test]
fn adopt_sweeps_new_unmanaged_global_artifacts_reconciles_workspace_and_preserves_synced() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("corp-app");
    let synced_file = populate_synced_bucket(&env.home);

    env.rlt().args(["create", "corp"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "corp"])
        .assert()
        .success();

    // External corporate CLI drops a new global skill and rule.
    write_skill(
        &env.home.join(".claude/skills/corp-deploy"),
        "corp-deploy",
        "Corporate deploy workflow",
        "# Corp Deploy\nRun safely.",
    );
    write_rule(
        &env.home.join(".agents/rules/Corp Security.md"),
        "# Corp Security\nNever commit secrets.\n",
    );

    // Non-TTY adopt without --into fails without deleting originals.
    env.rlt()
        .args(["adopt"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--into"));
    assert!(env
        .home
        .join(".claude/skills/corp-deploy/SKILL.md")
        .is_file());

    env.rlt()
        .args(["adopt", "--into", "corp"])
        .assert()
        .success();

    // Originals removed from global dirs.
    assert!(!env.home.join(".claude/skills/corp-deploy").exists());
    assert!(!env.home.join(".agents/rules/Corp Security.md").exists());

    // Synced bucket untouched.
    assert!(synced_file.is_file());

    // Bound workspace immediately receives projected symlinks for both adopted items.
    assert!(is_symlink(&ws.join(".agents/skills/corp-deploy")));
    assert!(is_symlink(&ws.join(".claude/skills/corp-deploy")));
    assert!(is_symlink(&ws.join(".agents/rules/rlt-corp-security.md")));
    assert!(is_symlink(&ws.join(".claude/rules/rlt-corp-security.md")));
}

#[test]
fn shift_global_projects_with_leakage_warning_updates_prompt_and_off_global_cleans_up() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("outside");
    let synced_file = populate_synced_bucket(&env.home);

    // Seed global skills/rules and onboard into `shared`.
    write_skill(
        &env.home.join(".agents/skills/git-flow"),
        "git-flow",
        "Git branching helpers",
        "# Git Flow\n",
    );
    write_rule(
        &env.home.join(".claude/rules/Concise.md"),
        "# Concise\nKeep answers brief.\n",
    );
    env.rlt()
        .args(["init", "--into", "shared"])
        .assert()
        .success();

    // Explicitly shift the Global Scope to `shared`.
    env.rlt()
        .args(["shift", "shared", "--global"])
        .assert()
        .success()
        .stderr(
            predicate::str::contains("warning")
                .and(predicate::str::contains("union"))
                .and(predicate::str::contains("every workspace"))
                .and(predicate::str::contains("rlt off --global")),
        );

    // JSON output exposes the renamed `reality` field and no legacy `env` field.
    let shift_global_json = env
        .rlt()
        .args(["shift", "shared", "--global", "--json"])
        .assert()
        .success();
    let shift_global_payload: serde_json::Value =
        serde_json::from_slice(&shift_global_json.get_output().stdout)
            .expect("valid shift --global json");
    assert_eq!(shift_global_payload["reality"], "shared");
    assert!(shift_global_payload.get("env").is_none());

    // Symlinks are projected into both global Agent Target folders.
    assert!(is_symlink(&env.home.join(".agents/skills/git-flow")));
    assert!(is_symlink(&env.home.join(".claude/skills/git-flow")));
    assert!(is_symlink(&env.home.join(".agents/rules/rlt-concise.md")));
    assert!(is_symlink(&env.home.join(".claude/rules/rlt-concise.md")));

    // `rlt prompt` reflects `global:shared` outside bound workspaces.
    env.rlt()
        .current_dir(&outside)
        .args(["prompt"])
        .assert()
        .success()
        .stdout(predicate::str::contains("global:shared"));

    // `rlt off --global` removes managed global links and returns to empty isolation.
    let off_global_json = env
        .rlt()
        .args(["off", "--global", "--json"])
        .assert()
        .success();
    let raw_off =
        String::from_utf8(off_global_json.get_output().stdout.clone()).expect("utf8 off json");
    let off_global_payload: serde_json::Value =
        serde_json::from_str(&raw_off).expect("valid off --global json");
    assert_eq!(off_global_payload["previous_reality"], "shared");
    assert!(
        off_global_payload.get("deactivated").is_none(),
        "off --global JSON must not leak the avoided term: {raw_off}"
    );
    assert!(
        !raw_off.to_lowercase().contains("deactivat"),
        "off --global JSON must not contain avoided 'deactivate' wording: {raw_off}"
    );
    assert!(!env.home.join(".agents/skills/git-flow").exists());
    assert!(!env.home.join(".claude/skills/git-flow").exists());
    assert!(!env.home.join(".agents/rules/rlt-concise.md").exists());
    assert!(!env.home.join(".claude/rules/rlt-concise.md").exists());

    // `synced/` preserved and prompt is now empty outside workspaces.
    assert!(synced_file.is_file());
    env.rlt()
        .current_dir(&outside)
        .args(["prompt"])
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
}

#[test]
fn global_restore_unprojects_managed_links_and_restores_exact_real_files() {
    let env = TestEnv::new();
    let synced_file = populate_synced_bucket(&env.home);

    let skill_a_body = "# Alpha Skill\nOriginal alpha content.\n";
    write_skill(
        &env.home.join(".agents/skills/alpha"),
        "alpha",
        "Alpha skill",
        skill_a_body,
    );
    let skill_b_body = "# Beta Skill\nOriginal beta content.\n";
    write_skill(
        &env.home.join(".claude/skills/beta"),
        "beta",
        "Beta skill",
        skill_b_body,
    );
    let rule_body = "# Team Style\nOriginal rule text with spaces in filename.\n";
    write_rule(&env.home.join(".claude/rules/Team Style.md"), rule_body);

    // 1. Init snapshots everything into `pre-reality-global` and empties globals.
    env.rlt()
        .args(["init", "--into", "work"])
        .assert()
        .success();
    assert!(!env.home.join(".agents/skills/alpha").exists());
    assert!(!env.home.join(".claude/skills/beta").exists());
    assert!(!env.home.join(".claude/rules/Team Style.md").exists());

    // 2. Project the Reality globally with managed symlinks.
    env.rlt()
        .args(["shift", "work", "--global"])
        .assert()
        .success();
    assert!(is_symlink(&env.home.join(".agents/skills/alpha")));
    assert!(is_symlink(
        &env.home.join(".claude/rules/rlt-team-style.md")
    ));

    // 3. Restore (defaults to `pre-reality-global`): unprojects managed links and restores real files.
    env.rlt().args(["global", "restore"]).assert().success();

    // Managed global symlinks (including `rlt-` prefixed rules) are gone.
    assert!(!env.home.join(".claude/rules/rlt-team-style.md").exists());
    assert!(!env.home.join(".agents/rules/rlt-team-style.md").exists());
    assert!(!env.home.join(".claude/skills/alpha").exists());
    assert!(!env.home.join(".agents/skills/beta").exists());

    // Original global locations contain REAL directories/files (not symlinks).
    let restored_alpha = env.home.join(".agents/skills/alpha");
    assert!(restored_alpha.is_dir() && !is_symlink(&restored_alpha));
    assert!(fs::read_to_string(restored_alpha.join("SKILL.md"))
        .unwrap()
        .contains("Original alpha content."));

    let restored_beta = env.home.join(".claude/skills/beta");
    assert!(restored_beta.is_dir() && !is_symlink(&restored_beta));
    assert!(fs::read_to_string(restored_beta.join("SKILL.md"))
        .unwrap()
        .contains("Original beta content."));

    let restored_rule = env.home.join(".claude/rules/Team Style.md");
    assert!(restored_rule.is_file() && !is_symlink(&restored_rule));
    assert_eq!(fs::read_to_string(&restored_rule).unwrap(), rule_body);

    // `synced/` bucket remained untouched throughout the full round-trip.
    assert!(synced_file.is_file());
    assert!(fs::read_to_string(&synced_file)
        .unwrap()
        .contains("Keep me."));
}

#[test]
fn global_restore_supports_named_reality_and_json_output() {
    let env = TestEnv::new();
    let skill_src = write_skill(
        &env.workspaces_root.join("src-skill"),
        "portable",
        "Portable skill",
        "# Portable\nWorks anywhere.\n",
    );
    let rule_src = write_rule(
        &env.workspaces_root.join("guidelines.md"),
        "# Guidelines\nBe clear.\n",
    );

    env.rlt().args(["create", "snapshot-a"]).assert().success();
    env.rlt()
        .args([
            "install",
            skill_src.to_str().unwrap(),
            "--reality",
            "snapshot-a",
        ])
        .assert()
        .success();
    env.rlt()
        .args([
            "rule",
            "add",
            rule_src.to_str().unwrap(),
            "--reality",
            "snapshot-a",
        ])
        .assert()
        .success();

    let out = env
        .rlt()
        .args(["global", "restore", "snapshot-a", "--json"])
        .assert()
        .success();
    let json: serde_json::Value =
        serde_json::from_slice(&out.get_output().stdout).expect("valid restore json");
    assert_eq!(json["snapshot"], "snapshot-a");
    assert_eq!(json["used_sidecar"], false);

    let restored_skill = env.home.join(".agents/skills/portable");
    assert!(restored_skill.is_dir() && !is_symlink(&restored_skill));
    let restored_rule = env.home.join(".claude/rules/guidelines.md");
    assert!(restored_rule.is_file() && !is_symlink(&restored_rule));
}
