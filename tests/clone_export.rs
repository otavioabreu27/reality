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
        source: SkillSource::Manual {
            origin: store_skill.clone(),
            content_hash: Some(
                "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            ),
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
        source: SkillSource::Manual {
            origin: reality_local_skill.clone(),
            content_hash: None,
        },
        resolved_path: Some(reality_local_skill.clone()),
    });
    source.rules.push(RuleEntry {
        slug: "style".into(),
        description: Some("Code style".into()),
        source: RuleSource::Manual {
            origin: store_rule.clone(),
            content_hash: Some(
                "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd".into(),
            ),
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
        source: SkillSource::Manual {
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
    assert!(ws_source.join(".agents/rules/style.md").is_symlink());
    assert!(!ws_source.join(".agents/skills/extra").exists());

    // Clone workspace reflects only the derived changes.
    assert!(!ws_clone.join(".agents/skills/deploy").exists());
    assert!(!ws_clone.join(".agents/rules/style.md").exists());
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

    let local_skill = seed_skill_dir(
        &env.workspaces_root.join("local-skills"),
        "deploy",
        "# Deploy\n",
    );
    let rule_path = paths.reality_rules_dir("itm").join("style.md");
    seed_rule_file(
        rule_path.parent().unwrap(),
        "style.md",
        "# Style\n\nStyle body\n",
    );

    let mut manifest =
        RealityManifest::create_empty(&paths, "itm", Some("ITM workflows".into())).unwrap();
    manifest.skills.push(SkillEntry {
        name: "deploy".into(),
        description: Some("Deploy helper".into()),
        source: SkillSource::Manual {
            origin: local_skill.clone(),
            content_hash: Some(
                "sha256:1111111111111111111111111111111111111111111111111111111111111111".into(),
            ),
        },
        resolved_path: Some(local_skill),
    });
    manifest.rules.push(RuleEntry {
        slug: "style".into(),
        description: Some("Code style".into()),
        source: RuleSource::Manual {
            origin: rule_path.clone(),
            content_hash: Some(
                "sha256:2222222222222222222222222222222222222222222222222222222222222222".into(),
            ),
        },
        resolved_path: Some(rule_path),
    });
    manifest.save(&paths).unwrap();

    // Piped stdout export must be pure portable TOML with zero ANSI escapes or spinner chrome.
    let assert = env
        .rlt()
        .current_dir(&env.workspaces_root)
        .args(["export", "itm"])
        .assert()
        .success();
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
    assert!(!stdout.contains("created_at"));
    assert!(!stdout.contains("resolved_path"));
    assert!(!stdout.contains(env.data_home.to_str().unwrap()));

    let parsed: toml::Value =
        toml::from_str(&stdout).expect("stdout must be valid portable manifest TOML");
    assert_eq!(parsed["name"].as_str(), Some("itm"));
    assert_eq!(parsed["description"].as_str(), Some("ITM workflows"));
    assert_eq!(parsed["skills"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["skills"][0]["name"].as_str(), Some("deploy"));
    assert_eq!(parsed["skills"][0]["kind"].as_str(), Some("manual"));
    assert_eq!(
        parsed["skills"][0]["origin"].as_str(),
        Some("local-skills/deploy")
    );
    assert_eq!(parsed["rules"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["rules"][0]["slug"].as_str(), Some("style"));
    assert_eq!(
        parsed["rules"][0]["content"].as_str(),
        Some("# Style\n\nStyle body\n")
    );
    assert!(parsed["rules"][0].get("path").is_none());

    // Export to --output <path>.
    let out_file = env.workspaces_root.join("itm.reality.toml");
    env.rlt()
        .current_dir(&env.workspaces_root)
        .args(["export", "itm", "--output", out_file.to_str().unwrap()])
        .assert()
        .success();
    let file_contents = fs::read_to_string(&out_file).unwrap();
    let from_file: toml::Value = toml::from_str(&file_contents).unwrap();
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
    let project = env.workspaces_root.join("itm-project");

    let local_skill = seed_skill_dir(
        &project.join("skills"),
        "deploy",
        "---\nname: deploy\ndescription: Deploy helper\n---\n\n# Deploy\n",
    );
    let editable_skill = seed_skill_dir(
        &project.join("skills"),
        "lint",
        "---\nname: lint\ndescription: Lint helper\n---\n\n# Lint\n",
    );
    let rule_path = paths.reality_rules_dir("itm").join("style.md");
    seed_rule_file(
        rule_path.parent().unwrap(),
        "style.md",
        "# Style\n\nCode style body\n",
    );

    let mut source =
        RealityManifest::create_empty(&paths, "itm", Some("ITM baseline".into())).unwrap();
    source.skills.push(SkillEntry {
        name: "deploy".into(),
        description: Some("Deploy helper".into()),
        source: SkillSource::Manual {
            origin: local_skill.clone(),
            content_hash: Some(
                "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            ),
        },
        resolved_path: Some(local_skill.clone()),
    });
    source.skills.push(SkillEntry {
        name: "lint".into(),
        description: None,
        source: SkillSource::Editable {
            path: editable_skill.clone(),
        },
        resolved_path: Some(editable_skill.clone()),
    });
    source.rules.push(RuleEntry {
        slug: "style".into(),
        description: Some("Code style".into()),
        source: RuleSource::Manual {
            origin: rule_path.clone(),
            content_hash: Some(
                "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
            ),
        },
        resolved_path: Some(rule_path),
    });
    source.save(&paths).unwrap();

    // Simulate shell pipe: capture pure stdout TOML from the manifest directory and write it
    // to a manifest file so relative path dependencies resolve beside it.
    let exported = env
        .rlt()
        .current_dir(&project)
        .args(["export", "itm"])
        .assert()
        .success();
    let manifest_path = project.join("reality.toml");
    fs::write(&manifest_path, &exported.get_output().stdout).unwrap();

    // Recreate under a new Reality name from the exported manifest using the --file alias.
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
    assert_eq!(imported.skills.len(), 2);
    assert_eq!(imported.rules.len(), 1);

    let deploy = imported
        .skills
        .iter()
        .find(|skill| skill.name == "deploy")
        .unwrap();
    match &deploy.source {
        SkillSource::Manual { origin, .. } => {
            assert_eq!(origin, &local_skill.canonicalize().unwrap());
        }
        other => panic!("expected manual source, got {other:?}"),
    }
    assert!(deploy
        .resolved_path
        .as_ref()
        .unwrap()
        .join("SKILL.md")
        .is_file());

    let lint = imported
        .skills
        .iter()
        .find(|skill| skill.name == "lint")
        .unwrap();
    assert_eq!(
        lint.source,
        SkillSource::Editable {
            path: editable_skill.canonicalize().unwrap()
        }
    );

    let style = &imported.rules[0];
    let stored_rule_path = paths.reality_rules_dir("itm-copy").join("style.md");
    assert_eq!(
        style.resolved_path.as_deref(),
        Some(stored_rule_path.as_path())
    );
    assert_eq!(
        fs::read_to_string(&stored_rule_path).unwrap(),
        "# Style\n\nCode style body\n"
    );

    // Imported Reality projects cleanly into a workspace.
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "itm-copy"])
        .assert()
        .success();
    assert!(ws.join(".agents/skills/deploy").is_symlink());
    assert!(ws.join(".agents/skills/lint").is_symlink());
    assert!(ws.join(".agents/rules/style.md").is_symlink());
    assert_eq!(
        fs::read_to_string(ws.join(".agents/rules/style.md")).unwrap(),
        "# Style\n\nCode style body\n"
    );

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

[[skills]]
name = "ghost"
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

    // Missing editable rule path.
    let missing_rule_path = env.workspaces_root.join("does-not-exist-rule.md");
    let missing_rule_toml = env.workspaces_root.join("missing-rule.toml");
    fs::write(
        &missing_rule_toml,
        format!(
            r#"
name = "missing-rule"

[[rules]]
slug = "phantom"
kind = "editable"
path = "{}"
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

    let raw_skill = seed_skill_dir(
        &env.workspaces_root.join("raw-skills"),
        "helper",
        "---\nname: helper\ndescription: Helper\n---\n\n# Helper v1\n",
    );

    let manifest_file = env.workspaces_root.join("independent.toml");
    fs::write(
        &manifest_file,
        format!(
            r##"
name = "template"

[[skills]]
name = "helper"
kind = "manual"
origin = "{}"

[[rules]]
slug = "tone"
kind = "manual"
content = "# Tone v1\n"
"##,
            raw_skill.display(),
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
    let helper = &imported.skills[0];
    let helper_store_path = helper.resolved_path.clone().unwrap();
    assert!(helper_store_path.starts_with(paths.store_dir()));
    assert_eq!(
        fs::read_to_string(helper_store_path.join("SKILL.md")).unwrap(),
        "---\nname: helper\ndescription: Helper\n---\n\n# Helper v1\n"
    );
    let tone_dst = paths.reality_rules_dir("isolated").join("tone.md");
    assert_eq!(
        imported.rules[0].resolved_path.as_deref(),
        Some(tone_dst.as_path())
    );
    assert_eq!(fs::read_to_string(&tone_dst).unwrap(), "# Tone v1\n");

    // Remove the external local source and verify the imported Reality remains self-contained.
    fs::remove_dir_all(&raw_skill).unwrap();
    assert_eq!(
        fs::read_to_string(helper_store_path.join("SKILL.md")).unwrap(),
        "---\nname: helper\ndescription: Helper\n---\n\n# Helper v1\n"
    );
    assert_eq!(fs::read_to_string(&tone_dst).unwrap(), "# Tone v1\n");
}
