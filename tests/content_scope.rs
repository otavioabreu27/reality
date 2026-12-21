mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::TestEnv;
use serde_json::Value;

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

fn is_symlink(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

fn manifest_snapshot(env: &TestEnv, realities: &[&str]) -> Vec<(String, String)> {
    realities
        .iter()
        .map(|name| {
            let path = env.reality_manifest_path(name);
            let content = fs::read_to_string(&path).unwrap_or_default();
            (name.to_string(), content)
        })
        .collect()
}

#[test]
fn unset_workspace_content_commands_fail_with_shift_guidance_and_no_mutation() {
    let env = TestEnv::new();
    let unset = env.create_plain_workspace("unset");
    let fresh_skill = write_skill(
        &env.workspaces_root.join("fresh-skill-src"),
        "fresh-skill",
        "Should not be installed",
        "# Fresh",
    );
    let existing_skill = write_skill(
        &env.workspaces_root.join("existing-skill-src"),
        "existing-skill",
        "Existing skill",
        "# Existing",
    );
    let new_rule = write_rule(&env.home.join("new-rule.md"), "# New Rule\n");
    let existing_rule = write_rule(&env.home.join("existing-rule.md"), "# Existing Rule\n");

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    env.rlt()
        .args([
            "install",
            existing_skill.to_str().unwrap(),
            "--reality",
            "alpha",
        ])
        .assert()
        .success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&existing_rule)
        .args(["--reality", "alpha"])
        .assert()
        .success();

    let manifest_before = manifest_snapshot(&env, &["alpha", "beta"]);
    let bindings_path = env.data_home.join("reality/bindings.toml");
    let bindings_before = fs::read_to_string(&bindings_path).unwrap_or_default();

    let commands: Vec<Vec<String>> = vec![
        vec!["install".into(), fresh_skill.to_string_lossy().into_owned()],
        vec!["update".into()],
        vec!["packages".into()],
        vec!["uninstall".into(), "existing-skill".into()],
        vec![
            "rule".into(),
            "add".into(),
            new_rule.to_string_lossy().into_owned(),
        ],
        vec!["rule".into(), "list".into()],
        vec!["rule".into(), "remove".into(), "existing-rule".into()],
    ];

    for args in &commands {
        let out = env.rlt().current_dir(&unset).args(args).assert().failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(
            stderr.contains("rlt shift"),
            "{args:?} should guide users to rlt shift: {stderr}"
        );
        assert!(
            stderr.contains("--reality"),
            "{args:?} should mention the --reality override: {stderr}"
        );
    }

    assert_eq!(
        manifest_snapshot(&env, &["alpha", "beta"]),
        manifest_before,
        "unset Workspace failures must not mutate any Reality manifest"
    );
    assert!(
        !env.data_home
            .join("reality/store/skills/fresh-skill")
            .exists(),
        "unset Workspace install must not store the skill"
    );
    assert_eq!(
        fs::read_to_string(&bindings_path).unwrap_or_default(),
        bindings_before,
        "unset Workspace failures must not mutate bindings state"
    );
    assert!(!unset.join(".agents").exists());
    assert!(!unset.join(".claude").exists());
}

#[test]
fn global_unset_content_commands_fail_with_shift_global_guidance_and_no_mutation() {
    let env = TestEnv::new();
    let bound = env.create_plain_workspace("bound");
    let fresh_skill = write_skill(
        &env.workspaces_root.join("fresh-skill-src"),
        "fresh-skill",
        "Should not be installed globally",
        "# Fresh",
    );
    let existing_skill = write_skill(
        &env.workspaces_root.join("existing-skill-src"),
        "existing-skill",
        "Existing skill",
        "# Existing",
    );
    let new_rule = write_rule(&env.home.join("new-rule.md"), "# New Rule\n");
    let existing_rule = write_rule(&env.home.join("existing-rule.md"), "# Existing Rule\n");

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt()
        .args([
            "install",
            existing_skill.to_str().unwrap(),
            "--reality",
            "alpha",
        ])
        .assert()
        .success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&existing_rule)
        .args(["--reality", "alpha"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&bound)
        .args(["shift", "alpha"])
        .assert()
        .success();

    let manifest_before = manifest_snapshot(&env, &["alpha"]);
    let bindings_path = env.data_home.join("reality/bindings.toml");
    let bindings_before = fs::read_to_string(&bindings_path).unwrap_or_default();

    let commands: Vec<Vec<String>> = vec![
        vec![
            "install".into(),
            fresh_skill.to_string_lossy().into_owned(),
            "--global".into(),
        ],
        vec!["update".into(), "--global".into()],
        vec!["packages".into(), "--global".into()],
        vec![
            "uninstall".into(),
            "existing-skill".into(),
            "--global".into(),
        ],
        vec![
            "rule".into(),
            "add".into(),
            new_rule.to_string_lossy().into_owned(),
            "--global".into(),
        ],
        vec!["rule".into(), "list".into(), "--global".into()],
        vec![
            "rule".into(),
            "remove".into(),
            "existing-rule".into(),
            "--global".into(),
        ],
    ];

    for args in &commands {
        let out = env.rlt().current_dir(&bound).args(args).assert().failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(
            stderr.contains("rlt shift") && stderr.contains("--global"),
            "{args:?} should guide users to rlt shift <reality> --global: {stderr}"
        );
        assert!(
            stderr.to_lowercase().contains("global scope"),
            "{args:?} should identify the Global Scope: {stderr}"
        );
    }

    assert_eq!(
        manifest_snapshot(&env, &["alpha"]),
        manifest_before,
        "Global Scope unset failures must not mutate any Reality manifest"
    );
    assert_eq!(
        fs::read_to_string(&bindings_path).unwrap_or_default(),
        bindings_before,
        "Global Scope unset failures must not mutate bindings state"
    );
    assert!(
        !env.data_home
            .join("reality/store/skills/fresh-skill")
            .exists(),
        "Global Scope unset install must not store the skill"
    );
    for rel in [
        ".agents/skills",
        ".claude/skills",
        ".agents/rules",
        ".claude/rules",
    ] {
        let dir = env.home.join(rel);
        if dir.exists() {
            assert!(
                fs::read_dir(&dir).unwrap().next().is_none(),
                "global directory {rel} must remain untouched"
            );
        }
    }
}

#[test]
fn global_bound_content_commands_use_global_current_reality_and_refresh_projection() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("outside");
    let base_skill = write_skill(
        &env.workspaces_root.join("base-skill-src"),
        "base-skill",
        "Base global skill",
        "# Base",
    );
    let added_skill = write_skill(
        &env.workspaces_root.join("added-skill-src"),
        "added-skill",
        "Added global skill",
        "# Added",
    );
    let rule_src = write_rule(
        &env.home.join("team-style.md"),
        "# Team Style\nPrefer explicit code.\n",
    );

    env.rlt().args(["create", "global-one"]).assert().success();
    env.rlt()
        .args(["create", "workspace-only"])
        .assert()
        .success();
    env.rlt()
        .args([
            "install",
            base_skill.to_str().unwrap(),
            "--reality",
            "global-one",
        ])
        .assert()
        .success();
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "global-one", "--global"])
        .assert()
        .success();
    assert!(is_symlink(&env.home.join(".agents/skills/base-skill")));
    assert!(is_symlink(&env.home.join(".claude/skills/base-skill")));

    // install --global installs into the Global Scope's Current Reality and refreshes its Projection.
    let install_out = env
        .rlt()
        .current_dir(&outside)
        .args([
            "install",
            added_skill.to_str().unwrap(),
            "--global",
            "--json",
        ])
        .assert()
        .success();
    let install_payload = parse_json(&install_out.get_output().stdout);
    assert_eq!(install_payload["reality"], "global-one");
    assert!(install_payload.get("env").is_none());
    for rel in [
        ".agents/skills/base-skill",
        ".claude/skills/base-skill",
        ".agents/skills/added-skill",
        ".claude/skills/added-skill",
    ] {
        assert!(
            is_symlink(&env.home.join(rel)),
            "expected refreshed global projection at {rel}"
        );
    }
    assert!(!outside.join(".agents").exists());
    assert!(!outside.join(".claude").exists());

    let status: Value = parse_json(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(status["reality"], "global-one");
    let projected: Vec<&str> = status["projected_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        projected.contains(&".agents/skills/added-skill"),
        "{projected:?}"
    );
    assert!(
        projected.contains(&".claude/skills/added-skill"),
        "{projected:?}"
    );

    // packages --global reads the Global Scope's Current Reality.
    let packages_out = env
        .rlt()
        .current_dir(&outside)
        .args(["packages", "--global", "--json"])
        .assert()
        .success();
    let packages_raw = String::from_utf8(packages_out.get_output().stdout.clone()).unwrap();
    let packages: Value = serde_json::from_str(&packages_raw).expect("valid packages json");
    let names: Vec<&str> = packages
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["added-skill", "base-skill"]);
    assert!(!packages_raw.to_lowercase().contains("\"env\""));
    assert!(!packages_raw.to_lowercase().contains("environment"));

    // rule add --global refreshes the Global Scope Projection.
    let rule_add_out = env
        .rlt()
        .current_dir(&outside)
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--global", "--json"])
        .assert()
        .success();
    let rule_add_payload = parse_json(&rule_add_out.get_output().stdout);
    assert_eq!(rule_add_payload["reality"], "global-one");
    assert!(rule_add_payload.get("env").is_none());
    for rel in [
        ".agents/rules/rlt-team-style.md",
        ".claude/rules/rlt-team-style.md",
    ] {
        assert!(
            is_symlink(&env.home.join(rel)),
            "expected refreshed global rule projection at {rel}"
        );
    }

    // rule list --global reads the Global Scope's Current Reality.
    let rule_list_out = env
        .rlt()
        .current_dir(&outside)
        .args(["rule", "list", "--global", "--json"])
        .assert()
        .success();
    let rules: Value = parse_json(&rule_list_out.get_output().stdout);
    let slugs: Vec<&str> = rules
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["slug"].as_str().unwrap())
        .collect();
    assert_eq!(slugs, vec!["team-style"]);

    // rule remove --global refreshes the Global Scope Projection.
    let rule_remove_out = env
        .rlt()
        .current_dir(&outside)
        .args(["rule", "remove", "team-style", "--global", "--json"])
        .assert()
        .success();
    let rule_remove_payload = parse_json(&rule_remove_out.get_output().stdout);
    assert_eq!(rule_remove_payload["reality"], "global-one");
    for rel in [
        ".agents/rules/rlt-team-style.md",
        ".claude/rules/rlt-team-style.md",
    ] {
        assert!(
            !env.home.join(rel).exists(),
            "removed global rule projection should be cleaned up at {rel}"
        );
    }

    // uninstall --global refreshes the Global Scope Projection.
    let uninstall_out = env
        .rlt()
        .current_dir(&outside)
        .args(["uninstall", "base-skill", "--global", "--json"])
        .assert()
        .success();
    let uninstall_payload = parse_json(&uninstall_out.get_output().stdout);
    assert_eq!(uninstall_payload["reality"], "global-one");
    assert_eq!(uninstall_payload["uninstalled"], "base-skill");
    assert!(uninstall_payload.get("env").is_none());
    for rel in [".agents/skills/base-skill", ".claude/skills/base-skill"] {
        assert!(
            !env.home.join(rel).exists(),
            "uninstalled global skill projection should be cleaned up at {rel}"
        );
    }
    assert!(is_symlink(&env.home.join(".agents/skills/added-skill")));

    // update --global resolves the Global Scope's Current Reality.
    let update_out = env
        .rlt()
        .current_dir(&outside)
        .args(["update", "--global", "--json"])
        .assert()
        .success();
    let update_raw = String::from_utf8(update_out.get_output().stdout.clone()).unwrap();
    let update_payload: Value = serde_json::from_str(&update_raw).expect("valid update json");
    assert_eq!(update_payload["reality"], "global-one");
    assert!(update_payload.get("env").is_none());
    assert!(!update_raw.to_lowercase().contains("environment"));
    assert!(!update_raw.to_lowercase().contains("deactivat"));

    // Other Realities and Workspaces are untouched by Global Scope content commands.
    let other_packages: Value = parse_json(
        &env.rlt()
            .args(["packages", "--reality", "workspace-only", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert!(other_packages.as_array().unwrap().is_empty());
    assert!(!outside.join(".agents").exists());
    assert!(!outside.join(".claude").exists());
}

#[test]
fn workspace_bound_content_commands_default_to_current_reality_from_nested_subdirs() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("app");
    let nested = ws.join("src/deep/nested");
    fs::create_dir_all(&nested).unwrap();
    let skill_src = write_skill(
        &env.workspaces_root.join("nested-skill-src"),
        "nested-skill",
        "Nested resolution skill",
        "# Nested",
    );
    let rule_src = write_rule(&env.home.join("nested-rule.md"), "# Nested Rule\n");

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();

    // install from a nested subdirectory without --reality.
    let install_out = env
        .rlt()
        .current_dir(&nested)
        .args(["install", skill_src.to_str().unwrap(), "--json"])
        .assert()
        .success();
    let install_payload = parse_json(&install_out.get_output().stdout);
    assert_eq!(install_payload["reality"], "work");
    assert!(is_symlink(&ws.join(".agents/skills/nested-skill")));
    assert!(is_symlink(&ws.join(".claude/skills/nested-skill")));

    // packages from a nested subdirectory without --reality.
    let packages_out = env
        .rlt()
        .current_dir(&nested)
        .args(["packages", "--json"])
        .assert()
        .success();
    let packages: Value = parse_json(&packages_out.get_output().stdout);
    assert_eq!(packages[0]["name"], "nested-skill");

    // rule add from a nested subdirectory without --reality.
    let rule_add_out = env
        .rlt()
        .current_dir(&nested)
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--json"])
        .assert()
        .success();
    let rule_add_payload = parse_json(&rule_add_out.get_output().stdout);
    assert_eq!(rule_add_payload["reality"], "work");
    assert!(is_symlink(&ws.join(".agents/rules/rlt-nested-rule.md")));
    assert!(is_symlink(&ws.join(".claude/rules/rlt-nested-rule.md")));

    // rule list from a nested subdirectory without --reality.
    let rule_list_out = env
        .rlt()
        .current_dir(&nested)
        .args(["rule", "list", "--json"])
        .assert()
        .success();
    let rules: Value = parse_json(&rule_list_out.get_output().stdout);
    assert_eq!(rules[0]["slug"], "nested-rule");

    // update from a nested subdirectory without --reality.
    let update_out = env
        .rlt()
        .current_dir(&nested)
        .args(["update", "--json"])
        .assert()
        .success();
    let update_payload = parse_json(&update_out.get_output().stdout);
    assert_eq!(update_payload["reality"], "work");

    // uninstall from a nested subdirectory without --reality.
    let uninstall_out = env
        .rlt()
        .current_dir(&nested)
        .args(["uninstall", "nested-skill", "--json"])
        .assert()
        .success();
    let uninstall_payload = parse_json(&uninstall_out.get_output().stdout);
    assert_eq!(uninstall_payload["reality"], "work");
    assert!(!ws.join(".agents/skills/nested-skill").exists());
    assert!(!ws.join(".claude/skills/nested-skill").exists());

    // rule remove from a nested subdirectory without --reality.
    let rule_remove_out = env
        .rlt()
        .current_dir(&nested)
        .args(["rule", "remove", "nested-rule", "--json"])
        .assert()
        .success();
    let rule_remove_payload = parse_json(&rule_remove_out.get_output().stdout);
    assert_eq!(rule_remove_payload["reality"], "work");
    assert!(!ws.join(".agents/rules/rlt-nested-rule.md").exists());
    assert!(!ws.join(".claude/rules/rlt-nested-rule.md").exists());

    assert!(!nested.join(".agents").exists());
    assert!(!nested.join(".claude").exists());
    env.assert_git_clean(&ws);
}

#[test]
fn explicit_reality_override_is_workspace_independent_across_content_commands() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("outside");
    let bound = env.create_plain_workspace("bound");
    let skill_src = write_skill(
        &env.workspaces_root.join("override-skill-src"),
        "override-skill",
        "Explicit override skill",
        "# Override",
    );
    let rule_src = write_rule(&env.home.join("override-rule.md"), "# Override Rule\n");

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    env.rlt()
        .current_dir(&bound)
        .args(["shift", "alpha"])
        .assert()
        .success();

    // install --reality from an unbound, non-Git directory.
    let install_out = env
        .rlt()
        .current_dir(&outside)
        .args([
            "install",
            skill_src.to_str().unwrap(),
            "--reality",
            "beta",
            "--json",
        ])
        .assert()
        .success();
    let install_payload = parse_json(&install_out.get_output().stdout);
    assert_eq!(install_payload["reality"], "beta");
    assert!(!outside.join(".agents").exists());
    assert!(!bound.join(".agents/skills/override-skill").exists());

    // packages --reality from the home directory (no Git repository).
    let packages_out = env
        .rlt()
        .current_dir(&env.home)
        .args(["packages", "--reality", "beta", "--json"])
        .assert()
        .success();
    let packages: Value = parse_json(&packages_out.get_output().stdout);
    assert_eq!(packages[0]["name"], "override-skill");

    // rule add --reality from an unbound, non-Git directory.
    let rule_add_out = env
        .rlt()
        .current_dir(&outside)
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--reality", "beta", "--json"])
        .assert()
        .success();
    let rule_add_payload = parse_json(&rule_add_out.get_output().stdout);
    assert_eq!(rule_add_payload["reality"], "beta");
    assert!(!bound.join(".agents/rules/rlt-override-rule.md").exists());

    // rule list --reality from an unbound, non-Git directory.
    let rule_list_out = env
        .rlt()
        .current_dir(&env.home)
        .args(["rule", "list", "--reality", "beta", "--json"])
        .assert()
        .success();
    let rules: Value = parse_json(&rule_list_out.get_output().stdout);
    assert_eq!(rules[0]["slug"], "override-rule");

    // update --reality from an unbound, non-Git directory.
    let update_out = env
        .rlt()
        .current_dir(&env.home)
        .args(["update", "--reality", "beta", "--json"])
        .assert()
        .success();
    let update_payload = parse_json(&update_out.get_output().stdout);
    assert_eq!(update_payload["reality"], "beta");
    assert!(update_payload.get("env").is_none());

    // uninstall --reality from an unbound, non-Git directory.
    let uninstall_out = env
        .rlt()
        .current_dir(&env.home)
        .args(["uninstall", "override-skill", "--reality", "beta", "--json"])
        .assert()
        .success();
    let uninstall_payload = parse_json(&uninstall_out.get_output().stdout);
    assert_eq!(uninstall_payload["reality"], "beta");

    // rule remove --reality from an unbound, non-Git directory.
    let rule_remove_out = env
        .rlt()
        .current_dir(&env.home)
        .args([
            "rule",
            "remove",
            "override-rule",
            "--reality",
            "beta",
            "--json",
        ])
        .assert()
        .success();
    let rule_remove_payload = parse_json(&rule_remove_out.get_output().stdout);
    assert_eq!(rule_remove_payload["reality"], "beta");

    // Bound Workspace stayed on alpha; explicit override never targeted it.
    let status: Value = parse_json(
        &env.rlt()
            .current_dir(&bound)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(status["reality"], "alpha");
    assert_eq!(status["projected_paths"], serde_json::json!([]));
    let global_status: Value = parse_json(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(global_status["active"], false);
}

#[test]
fn reality_and_global_conflict_is_rejected_before_mutation() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("outside");
    let bound = env.create_plain_workspace("bound");
    let fresh_skill = write_skill(
        &env.workspaces_root.join("conflict-fresh-skill-src"),
        "conflict-fresh-skill",
        "Must not be installed",
        "# Fresh",
    );
    let existing_skill = write_skill(
        &env.workspaces_root.join("conflict-existing-skill-src"),
        "conflict-existing-skill",
        "Existing skill",
        "# Existing",
    );
    let new_rule = write_rule(&env.home.join("conflict-new-rule.md"), "# New\n");
    let existing_rule = write_rule(&env.home.join("conflict-existing-rule.md"), "# Existing\n");

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt()
        .args([
            "install",
            existing_skill.to_str().unwrap(),
            "--reality",
            "alpha",
        ])
        .assert()
        .success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&existing_rule)
        .args(["--reality", "alpha"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&bound)
        .args(["shift", "alpha"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "alpha", "--global"])
        .assert()
        .success();

    let manifest_before = manifest_snapshot(&env, &["alpha"]);
    let bindings_path = env.data_home.join("reality/bindings.toml");
    let bindings_before = fs::read_to_string(&bindings_path).unwrap_or_default();
    let ws_status_before = env
        .rlt()
        .current_dir(&bound)
        .args(["status", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let global_status_before = env
        .rlt()
        .args(["status", "--global", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let commands: Vec<Vec<String>> = vec![
        vec![
            "install".into(),
            fresh_skill.to_string_lossy().into_owned(),
            "--reality".into(),
            "alpha".into(),
            "--global".into(),
        ],
        vec![
            "install".into(),
            fresh_skill.to_string_lossy().into_owned(),
            "--global".into(),
            "--reality".into(),
            "alpha".into(),
        ],
        vec![
            "update".into(),
            "--reality".into(),
            "alpha".into(),
            "--global".into(),
        ],
        vec![
            "packages".into(),
            "--reality".into(),
            "alpha".into(),
            "--global".into(),
        ],
        vec![
            "uninstall".into(),
            "conflict-existing-skill".into(),
            "--reality".into(),
            "alpha".into(),
            "--global".into(),
        ],
        vec![
            "rule".into(),
            "add".into(),
            new_rule.to_string_lossy().into_owned(),
            "--reality".into(),
            "alpha".into(),
            "--global".into(),
        ],
        vec![
            "rule".into(),
            "list".into(),
            "--reality".into(),
            "alpha".into(),
            "--global".into(),
        ],
        vec![
            "rule".into(),
            "remove".into(),
            "conflict-existing-rule".into(),
            "--reality".into(),
            "alpha".into(),
            "--global".into(),
        ],
    ];

    for args in &commands {
        let out = env
            .rlt()
            .current_dir(&outside)
            .args(args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(
            stderr.contains("cannot be used with"),
            "{args:?} should be rejected as conflicting arguments: {stderr}"
        );
        assert!(
            stderr.contains("--reality") && stderr.contains("--global"),
            "{args:?} conflict error should mention both flags: {stderr}"
        );
    }

    assert_eq!(
        manifest_snapshot(&env, &["alpha"]),
        manifest_before,
        "conflicting arguments must not mutate any Reality manifest"
    );
    assert_eq!(
        fs::read_to_string(&bindings_path).unwrap_or_default(),
        bindings_before,
        "conflicting arguments must not mutate bindings state"
    );
    assert_eq!(
        env.rlt()
            .current_dir(&bound)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
        ws_status_before
    );
    assert_eq!(
        env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
        global_status_before
    );
    assert!(!env
        .data_home
        .join("reality/store/skills/conflict-fresh-skill")
        .exists());
}

#[test]
fn workspace_mutations_refresh_global_projection_for_same_reality() {
    let env = TestEnv::new();
    let ws = env.create_plain_workspace("shared-ws");
    let outside = env.create_plain_workspace("outside");
    let skill_src = write_skill(
        &env.workspaces_root.join("shared-skill-src"),
        "shared-skill",
        "Shared projection skill",
        "# Shared",
    );
    let rule_src = write_rule(&env.home.join("shared-rule.md"), "# Shared Rule\n");

    env.rlt().args(["create", "shared"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "shared"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "shared", "--global"])
        .assert()
        .success();

    // A Workspace content mutation refreshes both the Workspace and Global projections.
    env.rlt()
        .current_dir(&ws)
        .args(["install", skill_src.to_str().unwrap()])
        .assert()
        .success();
    for root in [&ws, &env.home] {
        assert!(is_symlink(&root.join(".agents/skills/shared-skill")));
        assert!(is_symlink(&root.join(".claude/skills/shared-skill")));
    }

    let rule_add_out = env
        .rlt()
        .current_dir(&ws)
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--json"])
        .assert()
        .success();
    let rule_add_payload = parse_json(&rule_add_out.get_output().stdout);
    assert_eq!(rule_add_payload["reconciled_global"], true);
    for root in [&ws, &env.home] {
        assert!(is_symlink(&root.join(".agents/rules/rlt-shared-rule.md")));
        assert!(is_symlink(&root.join(".claude/rules/rlt-shared-rule.md")));
    }

    let uninstall_out = env
        .rlt()
        .current_dir(&ws)
        .args(["uninstall", "shared-skill", "--json"])
        .assert()
        .success();
    let uninstall_payload = parse_json(&uninstall_out.get_output().stdout);
    assert_eq!(uninstall_payload["refreshed_global"], true);
    for root in [&ws, &env.home] {
        assert!(!root.join(".agents/skills/shared-skill").exists());
        assert!(!root.join(".claude/skills/shared-skill").exists());
    }

    let rule_remove_out = env
        .rlt()
        .current_dir(&ws)
        .args(["rule", "remove", "shared-rule", "--json"])
        .assert()
        .success();
    let rule_remove_payload = parse_json(&rule_remove_out.get_output().stdout);
    assert_eq!(rule_remove_payload["reconciled_global"], true);
    for root in [&ws, &env.home] {
        assert!(!root.join(".agents/rules/rlt-shared-rule.md").exists());
        assert!(!root.join(".claude/rules/rlt-shared-rule.md").exists());
    }

    // An explicit --reality mutation also refreshes the active Global projection for that Reality.
    let install_out = env
        .rlt()
        .current_dir(&outside)
        .args([
            "install",
            skill_src.to_str().unwrap(),
            "--reality",
            "shared",
            "--json",
        ])
        .assert()
        .success();
    let install_payload = parse_json(&install_out.get_output().stdout);
    assert_eq!(install_payload["refreshed_workspaces"], 1);
    assert_eq!(install_payload["refreshed_global"], true);
    assert!(is_symlink(&ws.join(".agents/skills/shared-skill")));
    assert!(is_symlink(&env.home.join(".agents/skills/shared-skill")));

    let rule_add_out = env
        .rlt()
        .current_dir(&outside)
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--reality", "shared", "--json"])
        .assert()
        .success();
    let rule_add_payload = parse_json(&rule_add_out.get_output().stdout);
    assert_eq!(rule_add_payload["reconciled_global"], true);
    assert!(is_symlink(&ws.join(".agents/rules/rlt-shared-rule.md")));
    assert!(is_symlink(
        &env.home.join(".agents/rules/rlt-shared-rule.md")
    ));
}

#[test]
fn workspace_and_global_content_commands_stay_independent() {
    let env = TestEnv::new();
    let ws_alpha = env.create_plain_workspace("ws-alpha");
    let unbound = env.create_plain_workspace("unbound");
    let outside = env.create_plain_workspace("outside");
    let alpha_skill = write_skill(
        &env.workspaces_root.join("alpha-skill-src"),
        "alpha-skill",
        "Alpha skill",
        "# Alpha",
    );
    let beta_skill = write_skill(
        &env.workspaces_root.join("beta-skill-src"),
        "beta-skill",
        "Beta skill",
        "# Beta",
    );
    let override_skill = write_skill(
        &env.workspaces_root.join("override-only-skill-src"),
        "override-only-skill",
        "Override skill",
        "# Override",
    );

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    env.rlt()
        .current_dir(&ws_alpha)
        .args(["shift", "alpha"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "beta", "--global"])
        .assert()
        .success();

    // Workspace-scoped content command targets alpha only, not the active Global beta.
    let install_out = env
        .rlt()
        .current_dir(&ws_alpha)
        .args(["install", alpha_skill.to_str().unwrap(), "--json"])
        .assert()
        .success();
    let install_payload = parse_json(&install_out.get_output().stdout);
    assert_eq!(install_payload["reality"], "alpha");
    assert_eq!(install_payload["refreshed_workspaces"], 1);
    assert_eq!(install_payload["refreshed_global"], false);
    assert!(is_symlink(&ws_alpha.join(".agents/skills/alpha-skill")));
    assert!(!env.home.join(".agents/skills/alpha-skill").exists());
    assert!(!env.home.join(".claude/skills/alpha-skill").exists());

    // Global-scoped content command targets beta only, not the Workspace alpha.
    let global_install_out = env
        .rlt()
        .current_dir(&ws_alpha)
        .args([
            "install",
            beta_skill.to_str().unwrap(),
            "--global",
            "--json",
        ])
        .assert()
        .success();
    let global_install_payload = parse_json(&global_install_out.get_output().stdout);
    assert_eq!(global_install_payload["reality"], "beta");
    assert_eq!(global_install_payload["refreshed_global"], true);
    assert!(is_symlink(&env.home.join(".agents/skills/beta-skill")));
    assert!(is_symlink(&env.home.join(".claude/skills/beta-skill")));
    assert!(!ws_alpha.join(".agents/skills/beta-skill").exists());
    assert!(!ws_alpha.join(".claude/skills/beta-skill").exists());

    // In an unbound Workspace, content commands without flags do not fall back to Global.
    for args in [
        vec!["packages"],
        vec!["update"],
        vec!["rule", "list"],
        vec!["install", override_skill.to_str().unwrap()],
    ] {
        let out = env
            .rlt()
            .current_dir(&unbound)
            .args(&args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(
            stderr.contains("rlt shift"),
            "{args:?} in unbound Workspace should not use Global Scope: {stderr}"
        );
        assert!(
            !stderr.contains("--global` to set"),
            "{args:?} should report Workspace unset, not Global unset: {stderr}"
        );
    }
    assert!(!ws_alpha.join(".agents/skills/override-only-skill").exists());
    assert!(!env.home.join(".agents/skills/override-only-skill").exists());

    // --global still works from the unbound Workspace and sees beta's content.
    let packages_out = env
        .rlt()
        .current_dir(&unbound)
        .args(["packages", "--global", "--json"])
        .assert()
        .success();
    let packages: Value = parse_json(&packages_out.get_output().stdout);
    assert_eq!(packages[0]["name"], "beta-skill");

    // An explicit --reality override from the unbound Workspace targets alpha only.
    let override_out = env
        .rlt()
        .current_dir(&unbound)
        .args([
            "install",
            override_skill.to_str().unwrap(),
            "--reality",
            "alpha",
            "--json",
        ])
        .assert()
        .success();
    let override_payload = parse_json(&override_out.get_output().stdout);
    assert_eq!(override_payload["reality"], "alpha");
    assert_eq!(override_payload["refreshed_global"], false);
    assert!(is_symlink(
        &ws_alpha.join(".agents/skills/override-only-skill")
    ));
    assert!(!env.home.join(".agents/skills/override-only-skill").exists());
    assert!(!unbound.join(".agents").exists());

    // Workspace binding and Global binding state remain independent.
    let ws_status: Value = parse_json(
        &env.rlt()
            .current_dir(&ws_alpha)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(ws_status["reality"], "alpha");
    let global_status: Value = parse_json(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(global_status["reality"], "beta");
    assert_eq!(
        global_status["projected_paths"],
        serde_json::json!([".agents/skills/beta-skill", ".claude/skills/beta-skill"])
    );
}

fn init_git_repo(env: &TestEnv, dir: &Path) {
    fs::create_dir_all(dir).expect("create git fixture dir");
    env.git(dir, &["init", "-b", "main"]);
    env.git(dir, &["config", "user.email", "test@example.com"]);
    env.git(dir, &["config", "user.name", "Test User"]);
}

fn commit_all(env: &TestEnv, dir: &Path, msg: &str) -> String {
    env.git(dir, &["add", "."]);
    env.git(dir, &["commit", "-m", msg]);
    env.git(dir, &["rev-parse", "HEAD"]).trim().to_string()
}

#[test]
fn git_install_and_update_with_global_refresh_global_and_bound_workspace_projections() {
    let env = TestEnv::new();
    let remotes = env.workspaces_root.join("_remotes");
    let repo_dir = remotes.join("acme").join("live-skill");
    init_git_repo(&env, &repo_dir);
    write_skill(&repo_dir, "deploy", "Deploy v1", "DEPLOY_VERSION=1");
    let c1 = commit_all(&env, &repo_dir, "v1");

    let ws = env.create_plain_workspace("team-ws");
    let outside = env.create_plain_workspace("outside");
    env.rlt().args(["create", "team"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "team"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "team", "--global"])
        .assert()
        .success();

    let base_url = format!("file://{}", remotes.display());
    let install_out = env
        .rlt()
        .current_dir(&outside)
        .env("RLT_GIT_BASE_URL", &base_url)
        .args(["install", "acme/live-skill", "--global", "--json"])
        .assert()
        .success();
    let install_payload = parse_json(&install_out.get_output().stdout);
    assert_eq!(install_payload["reality"], "team");
    assert_eq!(install_payload["refreshed_global"], true);
    assert_eq!(install_payload["refreshed_workspaces"], 1);
    assert_eq!(install_payload["commit"], c1);
    assert!(install_payload.get("env").is_none());
    for root in [&env.home, &ws] {
        let projected = root.join(".agents/skills/deploy/SKILL.md");
        assert!(projected.is_file(), "missing {}", projected.display());
        assert!(fs::read_to_string(&projected)
            .unwrap()
            .contains("DEPLOY_VERSION=1"));
    }

    // Advance upstream and update through the Global Scope.
    write_skill(&repo_dir, "deploy", "Deploy v2", "DEPLOY_VERSION=2");
    let c2 = commit_all(&env, &repo_dir, "v2");
    let update_out = env
        .rlt()
        .current_dir(&outside)
        .args(["update", "--global", "--json"])
        .assert()
        .success();
    let update_raw = String::from_utf8(update_out.get_output().stdout.clone()).unwrap();
    let update_payload: Value = serde_json::from_str(&update_raw).expect("valid update json");
    assert_eq!(update_payload["reality"], "team");
    assert_eq!(update_payload["updated_count"], 1);
    assert_eq!(update_payload["refreshed_global"], true);
    assert_eq!(update_payload["refreshed_workspaces"], 1);
    assert_eq!(update_payload["items"][0]["new_commit"], c2);
    assert!(update_payload.get("env").is_none());
    assert!(!update_raw.to_lowercase().contains("environment"));
    assert!(!update_raw.to_lowercase().contains("deactivat"));
    for root in [&env.home, &ws] {
        let projected = root.join(".agents/skills/deploy/SKILL.md");
        assert!(fs::read_to_string(&projected)
            .unwrap()
            .contains("DEPLOY_VERSION=2"));
    }

    // A Workspace-scoped update also refreshes the Global projection for the same Reality.
    write_skill(&repo_dir, "deploy", "Deploy v3", "DEPLOY_VERSION=3");
    let c3 = commit_all(&env, &repo_dir, "v3");
    let ws_update_out = env
        .rlt()
        .current_dir(&ws)
        .args(["update", "--json"])
        .assert()
        .success();
    let ws_update_payload = parse_json(&ws_update_out.get_output().stdout);
    assert_eq!(ws_update_payload["reality"], "team");
    assert_eq!(ws_update_payload["updated_count"], 1);
    assert_eq!(ws_update_payload["refreshed_global"], true);
    assert_eq!(ws_update_payload["items"][0]["new_commit"], c3);
    for root in [&env.home, &ws] {
        let projected = root.join(".agents/skills/deploy/SKILL.md");
        assert!(fs::read_to_string(&projected)
            .unwrap()
            .contains("DEPLOY_VERSION=3"));
    }
}

#[test]
fn global_mutation_refresh_preserves_collisions_and_replaces_links_atomically() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("outside");
    let solo_src = write_skill(
        &env.workspaces_root.join("solo-v1-src"),
        "solo",
        "Solo v1",
        "# Solo v1",
    );
    let collide_src = write_skill(
        &env.workspaces_root.join("colliding-src"),
        "colliding",
        "Colliding skill",
        "# Colliding",
    );

    env.rlt().args(["create", "guard"]).assert().success();
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "guard", "--global"])
        .assert()
        .success();

    env.rlt()
        .current_dir(&outside)
        .args(["install", solo_src.to_str().unwrap(), "--global"])
        .assert()
        .success();
    let claude_solo = env.home.join(".claude/skills/solo");
    let agents_solo = env.home.join(".agents/skills/solo");
    assert!(is_symlink(&claude_solo));
    assert!(is_symlink(&agents_solo));
    let first_target = fs::read_link(&claude_solo).unwrap();

    // Reinstall with changed content -> existing managed links retarget atomically.
    fs::write(
        solo_src.join("SKILL.md"),
        "---\nname: solo\ndescription: Solo v2\n---\n\n# Solo v2\n",
    )
    .unwrap();
    env.rlt()
        .current_dir(&outside)
        .args(["install", solo_src.to_str().unwrap(), "--global"])
        .assert()
        .success();
    let second_target = fs::read_link(&claude_solo).unwrap();
    assert_ne!(second_target, first_target);
    assert!(fs::read_to_string(claude_solo.join("SKILL.md"))
        .unwrap()
        .contains("Solo v2"));
    for sub in [".claude/skills", ".agents/skills"] {
        let leftovers: Vec<_> = fs::read_dir(env.home.join(sub))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|name| name.contains(".rlt-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "unexpected temp links: {leftovers:?}");
    }

    // Pre-existing unmanaged global entry is a collision and must stay untouched.
    let unmanaged = env.home.join(".agents/skills/colliding");
    write_skill(&unmanaged, "colliding", "Unmanaged", "unmanaged-original");
    let out = env
        .rlt()
        .current_dir(&outside)
        .args(["install", collide_src.to_str().unwrap(), "--global"])
        .assert()
        .success();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("Global Scope: skipped"), "{stderr}");
    assert!(stderr.contains(".agents/skills/colliding"), "{stderr}");
    assert!(!is_symlink(&unmanaged));
    assert!(fs::read_to_string(unmanaged.join("SKILL.md"))
        .unwrap()
        .contains("unmanaged-original"));
    assert!(is_symlink(&env.home.join(".claude/skills/colliding")));

    let status: Value = parse_json(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(status["reality"], "guard");
    let projected: Vec<&str> = status["projected_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(projected.contains(&".agents/skills/solo"), "{projected:?}");
    assert!(
        projected.contains(&".claude/skills/colliding"),
        "{projected:?}"
    );
    assert!(
        !projected.contains(&".agents/skills/colliding"),
        "{projected:?}"
    );
    let collisions: Vec<&str> = status["collisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        collisions
            .iter()
            .any(|c| c.starts_with(".agents/skills/colliding:") && c.contains("unmanaged")),
        "{collisions:?}"
    );
}

#[test]
fn init_and_adopt_into_keep_workspace_and_global_scopes_unset() {
    let env = TestEnv::new();
    let ws = env.create_plain_workspace("onboard-ws");
    write_skill(
        &env.home.join(".agents/skills/legacy-skill"),
        "legacy-skill",
        "Legacy global skill",
        "# Legacy",
    );
    write_rule(
        &env.home.join(".claude/rules/Legacy Rule.md"),
        "# Legacy Rule\nUse legacy conventions.\n",
    );

    env.rlt()
        .current_dir(&ws)
        .args(["init", "--into", "onboard"])
        .assert()
        .success();

    let packages: Value = parse_json(
        &env.rlt()
            .args(["packages", "--reality", "onboard", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    let names: Vec<&str> = packages
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["legacy-skill"]);
    let rules: Value = parse_json(
        &env.rlt()
            .args(["rule", "list", "--reality", "onboard", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(rules[0]["slug"], "legacy-rule");

    // Adoption into --into does not shift either scope.
    let ws_status: Value = parse_json(
        &env.rlt()
            .current_dir(&ws)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(ws_status["bound"], false);
    let global_status: Value = parse_json(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(global_status["active"], false);
    assert!(!ws.join(".agents").exists());
    assert!(!env.home.join(".agents/skills/legacy-skill").exists());

    // Later adopt --into keeps the same scope independence.
    write_skill(
        &env.home.join(".agents/skills/later-skill"),
        "later-skill",
        "Later global skill",
        "# Later",
    );
    write_rule(
        &env.home.join(".claude/rules/Later Rule.md"),
        "# Later Rule\n",
    );
    env.rlt()
        .current_dir(&ws)
        .args(["adopt", "--into", "onboard"])
        .assert()
        .success();

    let packages: Value = parse_json(
        &env.rlt()
            .args(["packages", "--reality", "onboard", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    let names: Vec<&str> = packages
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["later-skill", "legacy-skill"]);
    let rules: Value = parse_json(
        &env.rlt()
            .args(["rule", "list", "--reality", "onboard", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    let slugs: Vec<&str> = rules
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["slug"].as_str().unwrap())
        .collect();
    assert_eq!(slugs, vec!["later-rule", "legacy-rule"]);

    let ws_status: Value = parse_json(
        &env.rlt()
            .current_dir(&ws)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(ws_status["bound"], false);
    let global_status: Value = parse_json(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(global_status["active"], false);
    assert!(!ws.join(".agents").exists());
    assert!(!env.home.join(".agents/skills/later-skill").exists());
}

#[allow(dead_code)]
fn parse_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).expect("valid json output")
}
