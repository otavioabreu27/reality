mod common;

use std::fs;
use std::path::Path;

use common::TestEnv;
use predicates::prelude::*;
use serde_json::Value;

use reality::config::XdgPaths;
use reality::domain::{
    AgentTarget, RealityManifest, RuleEntry, RuleSource, SkillEntry, SkillSource,
};
use reality::projection::{
    reconcile_all_bound_workspaces, reconcile_workspace, GIT_EXCLUDE_END, GIT_EXCLUDE_START,
};

#[test]
fn create_and_list_realities() {
    let env = TestEnv::new();

    env.rlt()
        .args(["create", "work", "--description", "Corporate workflows"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Created reality 'work'"));

    let manifest_path = env.reality_manifest_path("work");
    assert!(manifest_path.exists(), "manifest should exist on disk");
    let raw = fs::read_to_string(&manifest_path).unwrap();
    let parsed: toml::Value = toml::from_str(&raw).unwrap();
    assert_eq!(parsed["name"].as_str(), Some("work"));
    assert_eq!(parsed["skills"].as_array().unwrap().len(), 0);
    assert_eq!(parsed["rules"].as_array().unwrap().len(), 0);

    env.rlt().args(["create", "personal"]).assert().success();

    env.rlt()
        .args(["list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("personal"))
        .stdout(predicate::str::contains("work"));

    let out = env.rlt().args(["list", "--json"]).assert().success();
    let json: Vec<Value> = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(json.len(), 2);
    assert_eq!(json[0]["name"], "personal");
    assert_eq!(json[0]["skills"], 0);
    assert_eq!(json[0]["rules"], 0);
    assert_eq!(json[0]["bound_workspaces"], 0);
    assert_eq!(json[1]["name"], "work");
    assert_eq!(json[1]["description"], "Corporate workflows");
}

#[test]
fn create_rejects_duplicate_and_invalid_names() {
    let env = TestEnv::new();

    env.rlt().args(["create", "alpha"]).assert().success();

    env.rlt()
        .args(["create", "alpha"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));

    for bad in [
        "../escape",
        "bad/name",
        "-leading-dash",
        ".hidden",
        "has space",
        "",
    ] {
        env.rlt()
            .args(["create", "--", bad])
            .assert()
            .failure()
            .stderr(predicate::str::contains("invalid reality name"));
    }
}

#[test]
fn shift_replaces_use_and_reality_flag_replaces_env() {
    let env = TestEnv::new();

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .args(["use", "work"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unrecognized subcommand"));
    env.rlt()
        .args(["packages", "--reality", "work"])
        .assert()
        .success();
    env.rlt()
        .args(["packages", "--env", "work"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unexpected argument"));
}

#[test]
fn use_status_and_clean_git_exclude() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("repo-a");
    let gitignore_before = fs::read_to_string(ws.join(".gitignore")).unwrap();

    env.rlt().args(["create", "work"]).assert().success();

    // Unbound status first.
    let unbound_out = env
        .rlt()
        .current_dir(&ws)
        .args(["status", "--json"])
        .assert()
        .success();
    let unbound: Value = serde_json::from_slice(&unbound_out.get_output().stdout).unwrap();
    assert_eq!(unbound["bound"], false);
    assert!(unbound["reality"].is_null());

    // Shift the workspace to the Reality with all built-in default targets.
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();

    env.assert_git_clean(&ws);
    assert_eq!(
        fs::read_to_string(ws.join(".gitignore")).unwrap(),
        gitignore_before,
        "tracked .gitignore must remain untouched"
    );

    let exclude = env.read_git_exclude(&ws);
    assert!(exclude.contains(GIT_EXCLUDE_START));
    assert!(exclude.contains(GIT_EXCLUDE_END));

    let status_out = env
        .rlt()
        .current_dir(&ws)
        .args(["status", "--json"])
        .assert()
        .success();
    let status: Value = serde_json::from_slice(&status_out.get_output().stdout).unwrap();
    assert_eq!(status["bound"], true);
    assert_eq!(status["reality"], "work");
    assert_eq!(
        status["targets"],
        serde_json::json!(["agents", "claude", "codex", "gemini", "deepseek", "cursor"])
    );

    // Shift with explicit --target override.
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work", "--target", "claude"])
        .assert()
        .success();
    let status_out = env
        .rlt()
        .current_dir(&ws)
        .args(["status", "--json"])
        .assert()
        .success();
    let status: Value = serde_json::from_slice(&status_out.get_output().stdout).unwrap();
    assert_eq!(status["targets"], serde_json::json!(["claude"]));
}

#[test]
fn concurrent_workspaces_and_direct_shifting_stay_isolated() {
    let env = TestEnv::new();
    let ws_a = env.create_git_workspace("ws-a");
    let ws_b = env.create_git_workspace("ws-b");

    env.rlt().args(["create", "corp"]).assert().success();
    env.rlt().args(["create", "oss"]).assert().success();

    env.rlt()
        .current_dir(&ws_a)
        .args(["shift", "corp"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws_b)
        .args(["shift", "oss"])
        .assert()
        .success();

    let status_a: Value = serde_json::from_slice(
        &env.rlt()
            .current_dir(&ws_a)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let status_b: Value = serde_json::from_slice(
        &env.rlt()
            .current_dir(&ws_b)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(status_a["reality"], "corp");
    assert_eq!(status_b["reality"], "oss");

    // Directly shift ws_a from corp -> oss; ws_b stays untouched.
    env.rlt()
        .current_dir(&ws_a)
        .args(["shift", "oss"])
        .assert()
        .success();

    let list: Vec<Value> = serde_json::from_slice(
        &env.rlt()
            .args(["list", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let corp = list.iter().find(|e| e["name"] == "corp").unwrap();
    let oss = list.iter().find(|e| e["name"] == "oss").unwrap();
    assert_eq!(corp["bound_workspaces"], 0);
    assert_eq!(oss["bound_workspaces"], 2);
}

#[test]
fn off_cleans_binding_and_git_exclude_in_git_and_non_git_dirs() {
    let env = TestEnv::new();
    let git_ws = env.create_git_workspace("git-off");
    let plain_ws = env.create_plain_workspace("plain-off");

    env.rlt().args(["create", "dev"]).assert().success();

    // Git workspace.
    env.rlt()
        .current_dir(&git_ws)
        .args(["shift", "dev"])
        .assert()
        .success();
    assert!(env.read_git_exclude(&git_ws).contains(GIT_EXCLUDE_START));

    env.rlt()
        .current_dir(&git_ws)
        .args(["off"])
        .assert()
        .success();
    assert!(!env.read_git_exclude(&git_ws).contains(GIT_EXCLUDE_START));
    env.assert_git_clean(&git_ws);

    let status: Value = serde_json::from_slice(
        &env.rlt()
            .current_dir(&git_ws)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(status["bound"], false);

    // Non-Git workspace.
    env.rlt()
        .current_dir(&plain_ws)
        .args(["shift", "dev"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&plain_ws)
        .args(["off"])
        .assert()
        .success();
    let plain_status: Value = serde_json::from_slice(
        &env.rlt()
            .current_dir(&plain_ws)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(plain_status["bound"], false);
}

#[test]
fn off_json_reports_previous_reality_without_avoided_terms() {
    let env = TestEnv::new();
    let ws = env.create_plain_workspace("off-json");

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();

    let output = env
        .rlt()
        .current_dir(&ws)
        .args(["off", "--json"])
        .assert()
        .success()
        .get_output()
        .clone();
    let raw = String::from_utf8(output.stdout).expect("utf8 json output");
    let payload: Value = serde_json::from_str(&raw).expect("valid off json");
    assert_eq!(payload["previous_reality"], "work");
    assert!(
        payload.get("deactivated").is_none(),
        "JSON output must not leak the avoided term: {raw}"
    );
    assert!(
        !raw.to_lowercase().contains("deactivat"),
        "JSON output must not contain avoided 'deactivate' wording: {raw}"
    );
    assert!(
        payload["removed_paths"].is_array(),
        "off json should report removed paths: {raw}"
    );
}

#[test]
fn off_works_from_nested_subdirectory_of_bound_workspace() {
    let env = TestEnv::new();
    let git_ws = env.create_git_workspace("nested-off");
    let nested = git_ws.join("packages/api/src");
    fs::create_dir_all(&nested).unwrap();

    env.rlt().args(["create", "nested-env"]).assert().success();
    env.rlt()
        .current_dir(&git_ws)
        .args(["shift", "nested-env"])
        .assert()
        .success();
    assert!(env.read_git_exclude(&git_ws).contains(GIT_EXCLUDE_START));

    // Unbind from a deeply nested subdirectory.
    env.rlt()
        .current_dir(&nested)
        .args(["off"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Unbound workspace from 'nested-env'",
        ));

    assert!(!env.read_git_exclude(&git_ws).contains(GIT_EXCLUDE_START));
    let status: Value = serde_json::from_slice(
        &env.rlt()
            .current_dir(&git_ws)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(status["bound"], false);
}

#[test]
fn remove_refuses_when_bound_and_force_unbinds_cleanly() {
    let env = TestEnv::new();
    let ws1 = env.create_git_workspace("bound-1");
    let ws2 = env.create_git_workspace("bound-2");

    env.rlt().args(["create", "temp-env"]).assert().success();
    env.rlt()
        .current_dir(&ws1)
        .args(["shift", "temp-env"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws2)
        .args(["shift", "temp-env"])
        .assert()
        .success();

    // Refuses deletion without --force and lists blocking workspaces.
    env.rlt()
        .args(["remove", "temp-env"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(ws1.to_string_lossy().as_ref()))
        .stderr(predicate::str::contains(ws2.to_string_lossy().as_ref()));

    assert!(env.reality_manifest_path("temp-env").exists());

    // --force unbinds and unprojects both workspaces before deleting.
    env.rlt()
        .args(["remove", "temp-env", "--force"])
        .assert()
        .success();

    assert!(!env.reality_manifest_path("temp-env").exists());
    assert!(!env.read_git_exclude(&ws1).contains(GIT_EXCLUDE_START));
    assert!(!env.read_git_exclude(&ws2).contains(GIT_EXCLUDE_START));

    let s1: Value = serde_json::from_slice(
        &env.rlt()
            .current_dir(&ws1)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(s1["bound"], false);
}

#[test]
fn quiet_and_json_modes_emit_no_ansi_escape_sequences_on_stdout() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("ansi-check");

    let create_out = env
        .rlt()
        .args(["create", "clean", "--quiet"])
        .assert()
        .success();
    assert!(create_out.get_output().stdout.is_empty());

    let use_json = env
        .rlt()
        .current_dir(&ws)
        .args(["shift", "clean", "--json"])
        .assert()
        .success();
    let stdout = String::from_utf8(use_json.get_output().stdout.clone()).unwrap();
    assert!(
        !stdout.contains('\x1b'),
        "stdout must not contain ANSI escapes"
    );
    let parsed: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(parsed["reality"], "clean");
}

#[test]
fn projection_engine_projects_symlinks_protects_git_tracked_and_fans_out() {
    let env = TestEnv::new();
    let paths = XdgPaths::from_roots(
        env.home.clone(),
        env.config_home.clone(),
        env.data_home.clone(),
    );

    let ws1 = env.create_git_workspace("proj-1");
    let ws2 = env.create_git_workspace("proj-2");

    // Seed a real skill dir and rule file outside the workspaces.
    let skill_src = env.home.join("src-skill");
    fs::create_dir_all(&skill_src).unwrap();
    fs::write(
        skill_src.join("SKILL.md"),
        "---\nname: demo\ndescription: demo\n---\n",
    )
    .unwrap();
    let rule_src = env.home.join("demo-rule.md");
    fs::write(&rule_src, "# Always be concise\n").unwrap();

    // Commit a colliding skill inside ws1 so Git-tracked files always win.
    let tracked_skill = ws1.join(".agents/skills/demo");
    fs::create_dir_all(&tracked_skill).unwrap();
    fs::write(tracked_skill.join("SKILL.md"), "repo-owned\n").unwrap();
    env.git(&ws1, &["add", "."]);
    env.git(&ws1, &["commit", "-m", "add repo-owned skill"]);

    // Preserve pre-existing custom lines in .git/info/exclude.
    let exclude_path = ws1.join(".git/info/exclude");
    fs::create_dir_all(exclude_path.parent().unwrap()).unwrap();
    fs::write(&exclude_path, "# custom user line\n*.local\n").unwrap();

    // Create a Reality and bind both workspaces while empty.
    env.rlt().args(["create", "shared"]).assert().success();
    env.rlt()
        .current_dir(&ws1)
        .args(["shift", "shared"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws2)
        .args(["shift", "shared"])
        .assert()
        .success();

    // Add a skill and rule to the manifest and fan out to all bound workspaces.
    let mut manifest = RealityManifest::load(&paths, "shared").unwrap();
    manifest.skills.push(SkillEntry {
        name: "demo".to_string(),
        description: Some("Demo skill".to_string()),
        source: SkillSource::Editable {
            path: skill_src.clone(),
        },
        resolved_path: Some(skill_src.clone()),
    });
    manifest.rules.push(RuleEntry {
        slug: "concise".to_string(),
        description: Some("Concise rule".to_string()),
        source: RuleSource::Editable {
            path: rule_src.clone(),
        },
        resolved_path: Some(rule_src.clone()),
    });
    manifest.save(&paths).unwrap();

    let reports = reconcile_all_bound_workspaces(&paths, "shared").unwrap();
    assert_eq!(reports.len(), 2);

    // ws1: colliding .agents/skills/demo kept repo-owned; .claude/skills/demo and rules projected.
    assert_eq!(
        fs::read_to_string(tracked_skill.join("SKILL.md")).unwrap(),
        "repo-owned\n"
    );
    assert!(ws1.join(".claude/skills/demo").is_symlink());
    assert!(ws1.join(".agents/rules/concise.md").is_symlink());
    assert!(ws1.join(".claude/rules/concise.md").is_symlink());
    assert!(env.read_git_exclude(&ws1).contains("*.local"));
    env.assert_git_clean(&ws1);

    // ws2: all 4 symlinks projected cleanly.
    assert!(ws2.join(".agents/skills/demo").is_symlink());
    assert!(ws2.join(".claude/skills/demo").is_symlink());
    assert!(ws2.join(".agents/rules/concise.md").is_symlink());
    assert!(ws2.join(".claude/rules/concise.md").is_symlink());
    env.assert_git_clean(&ws2);

    // Shifting ws2 to an empty Reality removes all previously projected symlinks cleanly.
    env.rlt().args(["create", "empty"]).assert().success();
    env.rlt()
        .current_dir(&ws2)
        .args(["shift", "empty"])
        .assert()
        .success();
    assert!(!Path::new(&ws2.join(".agents/skills/demo")).exists());
    assert!(!Path::new(&ws2.join(".claude/skills/demo")).exists());
    assert!(!Path::new(&ws2.join(".agents/rules/concise.md")).exists());
    assert!(!Path::new(&ws2.join(".claude/rules/concise.md")).exists());
    env.assert_git_clean(&ws2);

    // Direct reconcile_workspace call for the codex target synthesizes AGENTS.override.md.
    let codex = AgentTarget::parse("codex").unwrap();
    let report = reconcile_workspace(&paths, &manifest, &ws2, &[codex], None).unwrap();
    assert_eq!(
        report.projected_paths,
        vec![
            ".agents/skills/demo".to_string(),
            "AGENTS.override.md".to_string()
        ]
    );
    assert!(ws2.join(".agents/skills/demo").is_symlink());
    assert!(ws2.join("AGENTS.override.md").is_file());
}
