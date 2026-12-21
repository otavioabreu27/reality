mod common;

use std::fs;
use std::os::unix::fs::symlink;

use common::TestEnv;
use predicates::prelude::*;
use reality::config::XdgPaths;
use reality::domain::{RealityManifest, RuleEntry, RuleSource, SkillEntry, SkillSource};
use reality::projection::{reconcile_all_bound_workspaces, GIT_EXCLUDE_END, GIT_EXCLUDE_START};
use serde_json::Value;

fn xdg_paths(env: &TestEnv) -> XdgPaths {
    XdgPaths::from_roots(
        env.home.clone(),
        env.config_home.clone(),
        env.data_home.clone(),
    )
}

#[test]
fn orphan_workspace_is_pruned_on_list_and_does_not_block_remove() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("ephemeral-ws");

    env.rlt().args(["create", "temp"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "temp"])
        .assert()
        .success();

    // Simulate user deleting the workspace outside rlt.
    fs::remove_dir_all(&ws).unwrap();

    // `rlt list` prunes stale binding so count drops to 0.
    let list_out = env.rlt().args(["list", "--json"]).assert().success();
    let envs: Vec<Value> = serde_json::from_slice(&list_out.get_output().stdout).unwrap();
    let temp = envs.iter().find(|e| e["name"] == "temp").unwrap();
    assert_eq!(temp["bound_workspaces"], 0);

    // Confirm bindings.toml no longer contains the deleted workspace.
    let bindings_raw = fs::read_to_string(env.data_home.join("reality/bindings.toml")).unwrap();
    assert!(
        !bindings_raw.contains("ephemeral-ws"),
        "expected orphan workspace to be pruned from bindings.toml, got:\n{bindings_raw}"
    );

    // `rlt remove temp` succeeds without --force.
    env.rlt()
        .args(["remove", "temp"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Removed reality 'temp'"));
}

#[test]
fn doctor_reports_healthy_workspace_with_json_and_exit_zero() {
    let env = TestEnv::new();
    let paths = xdg_paths(&env);
    let ws = env.create_git_workspace("healthy-ws");

    let skill_src = env.home.join("skills/my-skill");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "---\nname: my-skill\n---\n").unwrap();

    env.rlt().args(["create", "dev"]).assert().success();
    let mut manifest = RealityManifest::load(&paths, "dev").unwrap();
    manifest.skills.push(SkillEntry {
        name: "my-skill".to_string(),
        description: Some("Test skill".to_string()),
        source: SkillSource::Editable {
            path: skill_src.clone(),
        },
        resolved_path: Some(skill_src),
    });
    manifest.save(&paths).unwrap();

    env.rlt()
        .current_dir(&ws)
        .args(["shift", "dev"])
        .assert()
        .success();

    let out = env.rlt().args(["doctor", "--json"]).assert().success();
    let report: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(report["healthy"], true);
    assert_eq!(report["summary"]["errors"], 0);
    assert_eq!(report["summary"]["unresolved"], 0);
}

#[test]
fn doctor_detects_missing_workspace_and_fix_prunes_it() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("gone-ws");

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();

    fs::remove_dir_all(&ws).unwrap();

    // Without --fix: doctor detects missing workspace and exits non-zero.
    let out = env.rlt().args(["doctor", "--json"]).assert().failure();
    let report: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(report["healthy"], false);
    assert!(report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["code"] == "missing_workspace" && f["status"] == "error"));

    // With --fix: prunes the stale binding and exits zero.
    let fix_out = env
        .rlt()
        .args(["doctor", "--fix", "--json"])
        .assert()
        .success();
    let fixed: Value = serde_json::from_slice(&fix_out.get_output().stdout).unwrap();
    assert_eq!(fixed["healthy"], true);
    assert!(fixed["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["code"] == "missing_workspace" && f["status"] == "fixed"));

    let bindings_raw = fs::read_to_string(env.data_home.join("reality/bindings.toml")).unwrap();
    assert!(!bindings_raw.contains("gone-ws"));
}

#[test]
fn doctor_detects_and_repairs_deleted_and_broken_symlinks() {
    let env = TestEnv::new();
    let paths = xdg_paths(&env);
    let ws = env.create_git_workspace("symlink-ws");

    let skill_src = env.home.join("skills/alpha");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "---\nname: alpha\n---\n").unwrap();

    env.rlt().args(["create", "eng"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "eng"])
        .assert()
        .success();

    let mut manifest = RealityManifest::load(&paths, "eng").unwrap();
    manifest.skills.push(SkillEntry {
        name: "alpha".to_string(),
        description: None,
        source: SkillSource::Editable {
            path: skill_src.clone(),
        },
        resolved_path: Some(skill_src.clone()),
    });
    manifest.save(&paths).unwrap();
    reconcile_all_bound_workspaces(&paths, "eng").unwrap();

    // Delete one projected symlink and corrupt the other into a dangling symlink.
    let agents_link = ws.join(".agents/skills/alpha");
    let claude_link = ws.join(".claude/skills/alpha");
    fs::remove_file(&agents_link).unwrap();
    fs::remove_file(&claude_link).unwrap();
    symlink(env.home.join("does-not-exist"), &claude_link).unwrap();

    // Detection without --fix.
    let out = env.rlt().args(["doctor", "--json"]).assert().failure();
    let report: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    let findings = report["findings"].as_array().unwrap();
    assert!(findings
        .iter()
        .any(|f| f["code"] == "missing_symlink" && f["status"] == "error"));
    assert!(findings
        .iter()
        .any(|f| f["code"] == "broken_symlink" && f["status"] == "error"));

    // Repair with --fix.
    let fix_out = env
        .rlt()
        .args(["doctor", "--fix", "--json"])
        .assert()
        .success();
    let fixed: Value = serde_json::from_slice(&fix_out.get_output().stdout).unwrap();
    assert_eq!(fixed["healthy"], true);
    assert!(agents_link.is_symlink());
    assert!(claude_link.is_symlink());
    assert_eq!(fs::read_link(&agents_link).unwrap(), skill_src);
    assert_eq!(fs::read_link(&claude_link).unwrap(), skill_src);
    env.assert_git_clean(&ws);
}

#[test]
fn doctor_detects_and_restores_stripped_git_exclude_without_touching_tracked_files() {
    let env = TestEnv::new();
    let paths = xdg_paths(&env);
    let ws = env.create_git_workspace("exclude-ws");
    let gitignore_before = fs::read_to_string(ws.join(".gitignore")).unwrap();

    let skill_src = env.home.join("skills/beta");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "---\nname: beta\n---\n").unwrap();

    // Track a colliding file in git to prove doctor --fix never overwrites repo-tracked files.
    let tracked = ws.join(".agents/skills/beta");
    fs::create_dir_all(&tracked).unwrap();
    fs::write(tracked.join("SKILL.md"), "repo-owned\n").unwrap();
    env.git(&ws, &["add", "."]);
    env.git(&ws, &["commit", "-m", "track beta skill"]);

    env.rlt().args(["create", "sec"]).assert().success();
    let mut manifest = RealityManifest::load(&paths, "sec").unwrap();
    manifest.skills.push(SkillEntry {
        name: "beta".to_string(),
        description: None,
        source: SkillSource::Editable {
            path: skill_src.clone(),
        },
        resolved_path: Some(skill_src),
    });
    manifest.save(&paths).unwrap();

    env.rlt()
        .current_dir(&ws)
        .args(["shift", "sec"])
        .assert()
        .success();

    // Strip the managed block while preserving custom user lines.
    let exclude_path = ws.join(".git/info/exclude");
    fs::write(&exclude_path, "# custom rule\n*.scratch\n").unwrap();

    let out = env.rlt().args(["doctor", "--json"]).assert().failure();
    let report: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert!(report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["code"] == "missing_git_exclude" && f["status"] == "error"));

    let fix_out = env
        .rlt()
        .args(["doctor", "--fix", "--json"])
        .assert()
        .success();
    let fixed: Value = serde_json::from_slice(&fix_out.get_output().stdout).unwrap();
    assert_eq!(fixed["healthy"], true);

    let exclude_after = env.read_git_exclude(&ws);
    assert!(exclude_after.contains("*.scratch"));
    assert!(exclude_after.contains(GIT_EXCLUDE_START));
    assert!(exclude_after.contains(GIT_EXCLUDE_END));
    assert_eq!(
        fs::read_to_string(tracked.join("SKILL.md")).unwrap(),
        "repo-owned\n"
    );
    assert_eq!(
        fs::read_to_string(ws.join(".gitignore")).unwrap(),
        gitignore_before
    );
    env.assert_git_clean(&ws);
}

#[test]
fn doctor_reports_missing_editable_sources_and_stays_nonzero_after_fix() {
    let env = TestEnv::new();
    let paths = xdg_paths(&env);

    let missing_skill = env.home.join("gone/editable-skill");
    let missing_rule = env.home.join("gone/editable-rule.md");

    env.rlt()
        .args(["create", "broken-reality"])
        .assert()
        .success();
    let mut manifest = RealityManifest::load(&paths, "broken-reality").unwrap();
    manifest.skills.push(SkillEntry {
        name: "missing-s".to_string(),
        description: None,
        source: SkillSource::Editable {
            path: missing_skill.clone(),
        },
        resolved_path: Some(missing_skill),
    });
    manifest.rules.push(RuleEntry {
        slug: "missing-r".to_string(),
        description: None,
        source: RuleSource::Editable {
            path: missing_rule.clone(),
        },
        resolved_path: Some(missing_rule),
    });
    manifest.save(&paths).unwrap();

    let out = env
        .rlt()
        .args(["doctor", "--fix", "--json"])
        .assert()
        .failure();
    let report: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(report["healthy"], false);
    let findings = report["findings"].as_array().unwrap();
    assert!(findings
        .iter()
        .any(|f| f["code"] == "missing_editable_skill" && f["status"] == "error"));
    assert!(findings
        .iter()
        .any(|f| f["code"] == "missing_editable_rule" && f["status"] == "error"));
}

#[test]
fn doctor_detects_manually_replaced_projection_and_does_not_overwrite_it() {
    let env = TestEnv::new();
    let paths = xdg_paths(&env);
    let ws = env.create_git_workspace("replaced-ws");

    let skill_src = env.home.join("skills/gamma");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "---\nname: gamma\n---\n").unwrap();

    env.rlt().args(["create", "custom"]).assert().success();
    let mut manifest = RealityManifest::load(&paths, "custom").unwrap();
    manifest.skills.push(SkillEntry {
        name: "gamma".to_string(),
        description: None,
        source: SkillSource::Editable {
            path: skill_src.clone(),
        },
        resolved_path: Some(skill_src),
    });
    manifest.save(&paths).unwrap();

    env.rlt()
        .current_dir(&ws)
        .args(["shift", "custom"])
        .assert()
        .success();

    // Replace managed symlink with a regular directory containing user edits.
    let link_path = ws.join(".agents/skills/gamma");
    fs::remove_file(&link_path).unwrap();
    fs::create_dir_all(&link_path).unwrap();
    fs::write(link_path.join("SKILL.md"), "manual-override\n").unwrap();

    let out = env
        .rlt()
        .args(["doctor", "--fix", "--json"])
        .assert()
        .failure();
    let report: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(report["healthy"], false);
    assert!(report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["code"] == "replaced_symlink" && f["status"] == "error"));
    assert_eq!(
        fs::read_to_string(link_path.join("SKILL.md")).unwrap(),
        "manual-override\n"
    );
}

#[test]
fn doctor_hint_points_to_shift_when_projection_symlink_is_retargeted() {
    let env = TestEnv::new();
    let paths = xdg_paths(&env);
    let ws = env.create_git_workspace("retargeted-projection-ws");
    let skill_src = env.home.join("skills/delta");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(skill_src.join("SKILL.md"), "---\nname: delta\n---\n").unwrap();

    env.rlt().args(["create", "delta"]).assert().success();
    let mut manifest = RealityManifest::load(&paths, "delta").unwrap();
    manifest.skills.push(SkillEntry {
        name: "delta".to_string(),
        description: None,
        source: SkillSource::Editable {
            path: skill_src.clone(),
        },
        resolved_path: Some(skill_src),
    });
    manifest.save(&paths).unwrap();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "delta"])
        .assert()
        .success();

    // Point the projected symlink at an unexpected directory.
    let link_path = ws.join(".agents/skills/delta");
    let other = env.home.join("skills/other");
    fs::create_dir_all(&other).unwrap();
    fs::remove_file(&link_path).unwrap();
    symlink(&other, &link_path).unwrap();

    let out = env.rlt().args(["doctor", "--json"]).assert().failure();
    let report: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    let hint = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "replaced_symlink")
        .filter_map(|f| f["hint"].as_str())
        .find(|hint| hint.contains("Inspect the symlink"))
        .expect("retargeted projection should include a symlink hint");
    assert!(
        hint.contains("rlt shift"),
        "doctor hint should point to `rlt shift`: {hint}"
    );
    assert!(
        !hint.contains("rlt use"),
        "doctor hint must not mention the removed `rlt use` command: {hint}"
    );
}

#[test]
fn doctor_reports_missing_reality_and_nonzero_exit() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("missing-reality-ws");

    env.rlt().args(["create", "ephemeral"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "ephemeral"])
        .assert()
        .success();

    // Remove the Reality manifest out from under the binding.
    fs::remove_dir_all(env.reality_manifest_path("ephemeral").parent().unwrap()).unwrap();

    let out = env.rlt().args(["doctor", "--json"]).assert().failure();
    let report: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(report["healthy"], false);
    assert!(report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["code"] == "missing_reality"
            && f["status"] == "error"
            && f["scope"] == format!("workspace:{}", ws.display())));
}

#[test]
fn doctor_audits_and_repairs_missing_codex_override() {
    let env = TestEnv::new();
    let paths = xdg_paths(&env);
    let ws = env.create_git_workspace("codex-ws");

    let rule_src = env.home.join("rules/codex-rule.md");
    fs::create_dir_all(rule_src.parent().unwrap()).unwrap();
    fs::write(&rule_src, "# Use strict types\n").unwrap();

    env.rlt()
        .args(["create", "codex-reality"])
        .assert()
        .success();
    let mut manifest = RealityManifest::load(&paths, "codex-reality").unwrap();
    manifest.rules.push(RuleEntry {
        slug: "codex-rule".to_string(),
        description: None,
        source: RuleSource::Editable {
            path: rule_src.clone(),
        },
        resolved_path: Some(rule_src),
    });
    manifest.save(&paths).unwrap();

    env.rlt()
        .current_dir(&ws)
        .args(["shift", "codex-reality", "--target", "codex-override"])
        .assert()
        .success();

    let override_path = ws.join("AGENTS.override.md");
    assert!(override_path.is_file());

    // Delete the synthesized override file.
    fs::remove_file(&override_path).unwrap();

    // Without --fix: doctor reports missing_codex_override error.
    let out = env.rlt().args(["doctor", "--json"]).assert().failure();
    let report: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(report["healthy"], false);
    assert!(report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["code"] == "missing_codex_override" && f["status"] == "error"));

    // With --fix: doctor re-synthesizes AGENTS.override.md.
    let fix_out = env
        .rlt()
        .args(["doctor", "--fix", "--json"])
        .assert()
        .success();
    let fixed: Value = serde_json::from_slice(&fix_out.get_output().stdout).unwrap();
    assert_eq!(fixed["healthy"], true);
    assert!(fixed["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["code"] == "missing_codex_override" && f["status"] == "fixed"));
    let content = fs::read_to_string(&override_path).unwrap();
    assert!(content.contains("Use strict types"));
}
