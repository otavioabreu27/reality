mod common;

use std::fs;
use std::path::Path;

use common::TestEnv;
use predicates::prelude::*;
use reality::config::XdgPaths;
use reality::domain::{RealityManifest, RuleEntry, RuleSource, SkillEntry, SkillSource};
use reality::projection::reconcile_all_bound_workspaces;

fn xdg_paths(env: &TestEnv) -> XdgPaths {
    XdgPaths::from_roots(
        env.home.clone(),
        env.config_home.clone(),
        env.data_home.clone(),
    )
}

fn seed_skill_dir(root: &Path, name: &str, content: &str) -> std::path::PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("SKILL.md"), content).unwrap();
    dir
}

fn seed_rule_file(root: &Path, name: &str, content: &str) -> std::path::PathBuf {
    fs::create_dir_all(root).unwrap();
    let path = root.join(name);
    fs::write(&path, content).unwrap();
    path
}

#[test]
fn clone_creates_independent_reality_without_affecting_source_or_bound_workspace() {
    let env = TestEnv::new();
    let paths = xdg_paths(&env);
    let ws_source = env.create_git_workspace("ws-source");
    let ws_clone = env.create_git_workspace("ws-clone");

    // Seed central store artifacts and editable artifacts.
    let store_skill = seed_skill_dir(&paths.store_dir().join("skills"), "deploy", "# Deploy\n");
    let editable_skill =
        seed_skill_dir(&env.workspaces_root.join("dev-skills"), "lint", "# Lint\n");
    let store_rule = seed_rule_file(&paths.store_dir().join("rules"), "style.md", "# Style\n");
    let editable_rule = seed_rule_file(
        &env.workspaces_root.join("dev-rules"),
        "security.md",
        "# Security\n",
    );

    // Also seed a reality-local skill artifact inside `base`'s Reality dir to verify independence
    // even when artifacts live inside the source Reality directory.
    let reality_local_skill =
        seed_skill_dir(&paths.reality_skills_dir("base"), "local-only", "# Local\n");

    let mut source =
        RealityManifest::create_empty(&paths, "base", Some("Baseline reality".into())).unwrap();
    source.skills.push(SkillEntry {
        name: "deploy".into(),
        description: Some("Deploy helper".into()),
        source: SkillSource::LocalStore {
            origin: store_skill.clone(),
            content_hash: Some("sha256:abc".into()),
        },
        resolved_path: Some(store_skill.clone()),
    });
    source.skills.push(SkillEntry {
        name: "lint".into(),
        description: None,
        source: SkillSource::Editable {
            path: editable_skill.clone(),
        },
        resolved_path: None,
    });
    source.skills.push(SkillEntry {
        name: "local-only".into(),
        description: None,
        source: SkillSource::LocalStore {
            origin: reality_local_skill.clone(),
            content_hash: None,
        },
        resolved_path: Some(reality_local_skill.clone()),
    });
    source.rules.push(RuleEntry {
        slug: "style".into(),
        description: Some("Code style".into()),
        source: RuleSource::Store {
            origin: store_rule.clone(),
            content_hash: Some("sha256:def".into()),
        },
        resolved_path: Some(store_rule.clone()),
    });
    source.rules.push(RuleEntry {
        slug: "security".into(),
        description: None,
        source: RuleSource::Editable {
            path: editable_rule.clone(),
        },
        resolved_path: None,
    });
    source.save(&paths).unwrap();

    // Bind a workspace to `base`.
    env.rlt()
        .current_dir(&ws_source)
        .args(["shift", "base"])
        .assert()
        .success();

    // Clone `base` -> `derived`.
    env.rlt()
        .args(["create", "derived", "--from", "base"])
        .assert()
        .success()
        .stdout(predicate::str::contains("derived"));

    let derived = RealityManifest::load(&paths, "derived").unwrap();
    assert_eq!(derived.name, "derived");
    assert_eq!(derived.description.as_deref(), Some("Baseline reality"));
    assert_eq!(derived.skills.len(), 3);
    assert_eq!(derived.rules.len(), 2);

    // Store artifact path is reused without duplication.
    assert_eq!(
        derived.skills[0].resolved_path.as_deref(),
        Some(store_skill.as_path())
    );
    assert_eq!(
        derived.rules[0].resolved_path.as_deref(),
        Some(store_rule.as_path())
    );

    // Reality-local artifact was copied into `derived`'s own directory so mutating it never touches `base`.
    let derived_local_path = paths.reality_skills_dir("derived").join("local-only");
    assert_eq!(
        derived.skills[2].resolved_path.as_deref(),
        Some(derived_local_path.as_path())
    );
    assert!(derived_local_path.join("SKILL.md").exists());

    // Bind a workspace to `derived`.
    env.rlt()
        .current_dir(&ws_clone)
        .args(["shift", "derived"])
        .assert()
        .success();

    // Mutate `derived`: remove a skill and rule, edit the Reality-local skill file, and add a new skill.
    let extra_skill = seed_skill_dir(&paths.store_dir().join("skills"), "extra", "# Extra\n");
    let mut derived_mut = RealityManifest::load(&paths, "derived").unwrap();
    derived_mut.skills.retain(|s| s.name != "deploy");
    derived_mut.rules.retain(|r| r.slug != "style");
    derived_mut.skills.push(SkillEntry {
        name: "extra".into(),
        description: None,
        source: SkillSource::LocalStore {
            origin: extra_skill.clone(),
            content_hash: None,
        },
        resolved_path: Some(extra_skill),
    });
    derived_mut.save(&paths).unwrap();
    fs::write(derived_local_path.join("SKILL.md"), "# Mutated Clone\n").unwrap();
    reconcile_all_bound_workspaces(&paths, "derived").unwrap();

    // Source Reality and its bound workspace remain completely untouched.
    let source_after = RealityManifest::load(&paths, "base").unwrap();
    assert_eq!(source_after.skills.len(), 3);
    assert_eq!(source_after.rules.len(), 2);
    assert_eq!(
        fs::read_to_string(reality_local_skill.join("SKILL.md")).unwrap(),
        "# Local\n"
    );
    assert!(ws_source.join(".agents/skills/deploy").is_symlink());
    assert!(ws_source.join(".agents/rules/rlt-style.md").is_symlink());
    assert!(!ws_source.join(".agents/skills/extra").exists());

    // Clone workspace reflects only the derived changes.
    assert!(!ws_clone.join(".agents/skills/deploy").exists());
    assert!(!ws_clone.join(".agents/rules/rlt-style.md").exists());
    assert!(ws_clone.join(".agents/skills/extra").is_symlink());
}

#[test]
fn clone_rejects_missing_source_and_duplicate_name() {
    let env = TestEnv::new();
    env.rlt().args(["create", "existing"]).assert().success();

    env.rlt()
        .args(["create", "fresh", "--from", "missing"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("does not exist"));

    env.rlt()
        .args(["create", "existing", "--from", "existing"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
}

#[test]
fn export_emits_pure_toml_to_stdout_and_supports_output_file() {
    let env = TestEnv::new();
    let paths = xdg_paths(&env);

    let store_skill = seed_skill_dir(&paths.store_dir().join("skills"), "deploy", "# Deploy\n");
    let store_rule = seed_rule_file(&paths.store_dir().join("rules"), "style.md", "# Style\n");

    let mut manifest =
        RealityManifest::create_empty(&paths, "itm", Some("ITM workflows".into())).unwrap();
    manifest.skills.push(SkillEntry {
        name: "deploy".into(),
        description: Some("Deploy helper".into()),
        source: SkillSource::LocalStore {
            origin: store_skill.clone(),
            content_hash: Some("sha256:111".into()),
        },
        resolved_path: Some(store_skill),
    });
    manifest.rules.push(RuleEntry {
        slug: "style".into(),
        description: Some("Code style".into()),
        source: RuleSource::Store {
            origin: store_rule.clone(),
            content_hash: Some("sha256:222".into()),
        },
        resolved_path: Some(store_rule),
    });
    manifest.save(&paths).unwrap();

    // Piped stdout export must be pure TOML with zero ANSI escapes or spinner chrome.
    let assert = env.rlt().args(["export", "itm"]).assert().success();
    let stdout = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
    assert!(
        !stdout.contains('\x1b'),
        "stdout must not contain ANSI escapes"
    );
    assert!(
        !stdout.contains('│'),
        "stdout must not contain spinner chrome"
    );
    assert!(
        !stdout.contains('✓'),
        "stdout must not contain status chrome"
    );

    let parsed: RealityManifest =
        toml::from_str(&stdout).expect("stdout must be valid manifest TOML");
    assert_eq!(parsed.name, "itm");
    assert_eq!(parsed.description.as_deref(), Some("ITM workflows"));
    assert_eq!(parsed.skills.len(), 1);
    assert_eq!(parsed.skills[0].name, "deploy");
    assert_eq!(parsed.rules.len(), 1);
    assert_eq!(parsed.rules[0].slug, "style");

    // Export to --output <path>.
    let out_file = env.workspaces_root.join("itm.reality.toml");
    env.rlt()
        .args(["export", "itm", "--output", out_file.to_str().unwrap()])
        .assert()
        .success();
    let file_contents = fs::read_to_string(&out_file).unwrap();
    let from_file: RealityManifest = toml::from_str(&file_contents).unwrap();
    assert_eq!(from_file, parsed);

    // Export --json exposes the renamed `reality` field and no legacy `env` field.
    let json_output_file = env.workspaces_root.join("itm.reality-json.toml");
    let json_out = env
        .rlt()
        .args([
            "export",
            "itm",
            "--output",
            json_output_file.to_str().unwrap(),
            "--json",
        ])
        .assert()
        .success();
    let payload: serde_json::Value =
        serde_json::from_slice(&json_out.get_output().stdout).expect("valid export json");
    assert_eq!(payload["reality"], "itm");
    assert!(payload.get("env").is_none());

    // Export of missing Reality fails clearly.
    env.rlt()
        .args(["export", "nonexistent"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("does not exist"));
}

#[test]
fn export_round_trips_into_create_from_file() {
    let env = TestEnv::new();
    let paths = xdg_paths(&env);
    let ws = env.create_git_workspace("ws-imported");

    let store_skill = seed_skill_dir(&paths.store_dir().join("skills"), "deploy", "# Deploy\n");
    let editable_skill =
        seed_skill_dir(&env.workspaces_root.join("dev-skills"), "lint", "# Lint\n");
    let store_rule = seed_rule_file(&paths.store_dir().join("rules"), "style.md", "# Style\n");

    let mut source =
        RealityManifest::create_empty(&paths, "itm", Some("ITM baseline".into())).unwrap();
    source.skills.push(SkillEntry {
        name: "deploy".into(),
        description: Some("Deploy helper".into()),
        source: SkillSource::LocalStore {
            origin: store_skill.clone(),
            content_hash: Some("sha256:aaa".into()),
        },
        resolved_path: Some(store_skill.clone()),
    });
    source.skills.push(SkillEntry {
        name: "lint".into(),
        description: None,
        source: SkillSource::Editable {
            path: editable_skill.clone(),
        },
        resolved_path: None,
    });
    source.rules.push(RuleEntry {
        slug: "style".into(),
        description: Some("Code style".into()),
        source: RuleSource::Store {
            origin: store_rule.clone(),
            content_hash: Some("sha256:bbb".into()),
        },
        resolved_path: Some(store_rule.clone()),
    });
    source.save(&paths).unwrap();

    // Simulate shell pipe: capture pure stdout TOML and write it to a manifest file.
    let exported = env.rlt().args(["export", "itm"]).assert().success();
    let manifest_path = env.workspaces_root.join("itm.reality.toml");
    fs::write(&manifest_path, &exported.get_output().stdout).unwrap();

    // Recreate under a new Reality name from the exported manifest.
    env.rlt()
        .args([
            "create",
            "itm-copy",
            "--file",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("itm-copy"));

    let imported = RealityManifest::load(&paths, "itm-copy").unwrap();
    assert_eq!(imported.name, "itm-copy");
    assert_eq!(imported.description.as_deref(), Some("ITM baseline"));
    assert_eq!(imported.skills, source.skills);
    assert_eq!(imported.rules, source.rules);

    // Imported Reality projects cleanly into a workspace.
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "itm-copy"])
        .assert()
        .success();
    assert!(ws.join(".agents/skills/deploy").is_symlink());
    assert!(ws.join(".agents/skills/lint").is_symlink());
    assert!(ws.join(".agents/rules/rlt-style.md").is_symlink());

    // Duplicate Reality name with --file fails.
    env.rlt()
        .args([
            "create",
            "itm-copy",
            "--file",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));

    // --from and --file cannot be combined.
    env.rlt()
        .args([
            "create",
            "conflict",
            "--from",
            "itm",
            "--file",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
}

#[test]
fn create_from_file_validates_schema_and_local_artifact_paths() {
    let env = TestEnv::new();

    // Malformed TOML.
    let bad_toml = env.workspaces_root.join("bad.toml");
    fs::write(&bad_toml, "name = [\nnot valid toml").unwrap();
    env.rlt()
        .args(["create", "bad-env", "--file", bad_toml.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("failed to parse manifest"));

    // Runtime inheritance `extends` is rejected per ADR-0002.
    let extends_toml = env.workspaces_root.join("extends.toml");
    fs::write(
        &extends_toml,
        r#"
name = "child"
extends = "base"
created_at = "2026-01-01T00:00:00Z"
skills = []
rules = []
"#,
    )
    .unwrap();
    env.rlt()
        .args(["create", "child", "--file", extends_toml.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("extends"));

    // Missing editable skill path.
    let missing_skill_path = env.workspaces_root.join("does-not-exist-skill");
    let missing_skill_toml = env.workspaces_root.join("missing-skill.toml");
    fs::write(
        &missing_skill_toml,
        format!(
            r#"
name = "missing-skill"
created_at = "2026-01-01T00:00:00Z"

[[skills]]
name = "ghost"
[skills.source]
kind = "editable"
path = "{}"
"#,
            missing_skill_path.display()
        ),
    )
    .unwrap();
    env.rlt()
        .args([
            "create",
            "missing-skill",
            "--file",
            missing_skill_toml.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("ghost"))
        .stderr(predicate::str::contains("does-not-exist-skill"));

    // Missing store rule path.
    let missing_rule_path = env.workspaces_root.join("does-not-exist-rule.md");
    let missing_rule_toml = env.workspaces_root.join("missing-rule.toml");
    fs::write(
        &missing_rule_toml,
        format!(
            r#"
name = "missing-rule"
created_at = "2026-01-01T00:00:00Z"

[[rules]]
slug = "phantom"
[rules.source]
kind = "store"
origin = "{}"
"#,
            missing_rule_path.display()
        ),
    )
    .unwrap();
    env.rlt()
        .args([
            "create",
            "missing-rule",
            "--file",
            missing_rule_toml.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("phantom"))
        .stderr(predicate::str::contains("does-not-exist-rule.md"));
}

#[test]
fn create_from_file_materializes_local_store_artifacts_for_independence() {
    let env = TestEnv::new();
    let paths = xdg_paths(&env);

    // Artifact with omitted `resolved_path` (origin points outside the Reality dir).
    let raw_skill = seed_skill_dir(
        &env.workspaces_root.join("raw-skills"),
        "helper",
        "# Helper v1\n",
    );
    let raw_rule = seed_rule_file(
        &env.workspaces_root.join("raw-rules"),
        "tone.md",
        "# Tone v1\n",
    );

    // Artifacts whose `resolved_path` points inside ANOTHER Reality directory.
    let other_skill = seed_skill_dir(
        &paths.reality_skills_dir("other"),
        "sibling",
        "# Sibling v1\n",
    );
    let other_rule = seed_rule_file(
        &paths.reality_rules_dir("other"),
        "other-rule.md",
        "# Other v1\n",
    );

    let manifest_file = env.workspaces_root.join("independent.toml");
    fs::write(
        &manifest_file,
        format!(
            r#"
name = "template"
created_at = "2026-01-01T00:00:00Z"

[[skills]]
name = "helper"
[skills.source]
kind = "local-store"
origin = "{}"

[[skills]]
name = "sibling"
resolved_path = "{}"
[skills.source]
kind = "local-store"
origin = "{}"

[[rules]]
slug = "tone"
[rules.source]
kind = "store"
origin = "{}"

[[rules]]
slug = "other-rule"
resolved_path = "{}"
[rules.source]
kind = "store"
origin = "{}"
"#,
            raw_skill.display(),
            other_skill.display(),
            other_skill.display(),
            raw_rule.display(),
            other_rule.display(),
            other_rule.display(),
        ),
    )
    .unwrap();

    env.rlt()
        .args([
            "create",
            "isolated",
            "--file",
            manifest_file.to_str().unwrap(),
        ])
        .assert()
        .success();

    let imported = RealityManifest::load(&paths, "isolated").unwrap();
    let helper_dst = paths.reality_skills_dir("isolated").join("helper");
    let sibling_dst = paths.reality_skills_dir("isolated").join("sibling");
    let tone_dst = paths.reality_rules_dir("isolated").join("tone.md");
    let other_rule_dst = paths.reality_rules_dir("isolated").join("other-rule.md");

    assert_eq!(
        imported.skills[0].resolved_path.as_deref(),
        Some(helper_dst.as_path())
    );
    assert_eq!(
        imported.skills[1].resolved_path.as_deref(),
        Some(sibling_dst.as_path())
    );
    assert_eq!(
        imported.rules[0].resolved_path.as_deref(),
        Some(tone_dst.as_path())
    );
    assert_eq!(
        imported.rules[1].resolved_path.as_deref(),
        Some(other_rule_dst.as_path())
    );

    // Remove all external/other-Reality originals and verify the imported Reality remains self-contained.
    fs::remove_dir_all(&raw_skill).unwrap();
    fs::remove_file(&raw_rule).unwrap();
    fs::remove_dir_all(&other_skill).unwrap();
    fs::remove_file(&other_rule).unwrap();

    assert_eq!(
        fs::read_to_string(helper_dst.join("SKILL.md")).unwrap(),
        "# Helper v1\n"
    );
    assert_eq!(
        fs::read_to_string(sibling_dst.join("SKILL.md")).unwrap(),
        "# Sibling v1\n"
    );
    assert_eq!(fs::read_to_string(&tone_dst).unwrap(), "# Tone v1\n");
    assert_eq!(fs::read_to_string(&other_rule_dst).unwrap(), "# Other v1\n");
}
