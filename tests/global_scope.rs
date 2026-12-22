mod common;

use std::fs;

use common::{is_symlink, populate_synced_bucket, write_rule, write_skill, TestEnv};
use predicates::prelude::*;
use serde_json::Value;

#[test]
fn shift_global_projects_content_warns_and_leaves_workspace_bindings_untouched() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("outside");
    let bound = env.create_plain_workspace("bound");

    let skill_src = write_skill(
        &env.workspaces_root.join("global-skill-src"),
        "global-skill",
        "Global lifecycle skill",
        "# Global Skill\nProjected globally.",
    );
    let rule_src = write_rule(
        &env.home.join("global-policy.md"),
        "# Global Policy\nBe deliberate.\n",
    );
    let other_skill_src = write_skill(
        &env.workspaces_root.join("other-skill-src"),
        "other-skill",
        "Workspace-only skill",
        "# Other Skill\nProjected in a workspace.",
    );

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt().args(["create", "other"]).assert().success();
    env.rlt()
        .args(["install", skill_src.to_str().unwrap(), "--reality", "work"])
        .assert()
        .success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--reality", "work"])
        .assert()
        .success();

    env.rlt()
        .args([
            "install",
            other_skill_src.to_str().unwrap(),
            "--reality",
            "other",
        ])
        .assert()
        .success();
    env.rlt()
        .current_dir(&bound)
        .args(["shift", "other"])
        .assert()
        .success();

    // Shift the Global Scope from an unrelated directory: no Workspace binding created.
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "work", "--global"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Global Scope"))
        .stderr(
            predicate::str::contains("warning")
                .and(predicate::str::contains("Global Scope is active"))
                .and(predicate::str::contains("union"))
                .and(predicate::str::contains("Skills, Rules, and Subagents"))
                .and(predicate::str::contains("every Workspace"))
                .and(predicate::str::contains("Current Reality"))
                .and(predicate::str::contains("rlt off --global")),
        );

    // Global Agent Target directories receive the projected Skills, Rules, and Subagents.
    for rel in [
        ".agents/skills/global-skill",
        ".claude/skills/global-skill",
        ".agents/rules/global-policy.md",
        ".claude/rules/global-policy.md",
    ] {
        assert!(
            is_symlink(&env.home.join(rel)),
            "expected global projection symlink at {rel}"
        );
    }

    // Workspace scope is untouched: neither the current directory nor existing bindings change.
    let outside_status = env
        .rlt()
        .current_dir(&outside)
        .args(["status", "--json"])
        .assert()
        .success();
    let outside_json: Value = serde_json::from_slice(&outside_status.get_output().stdout).unwrap();
    assert_eq!(outside_json["bound"], false);

    let bound_status = env
        .rlt()
        .current_dir(&bound)
        .args(["status", "--json"])
        .assert()
        .success();
    let bound_json: Value = serde_json::from_slice(&bound_status.get_output().stdout).unwrap();
    assert_eq!(bound_json["bound"], true);
    assert_eq!(bound_json["reality"], "other");
    assert!(is_symlink(&bound.join(".agents/skills/other-skill")));
    assert!(!bound.join(".agents/skills/global-skill").exists());

    // `status --global` reports the active scope, Reality, targets, and projected paths.
    let status_text = env.rlt().args(["status", "--global"]).assert().success();
    let text = String::from_utf8_lossy(&status_text.get_output().stdout).to_string();
    assert!(text.to_lowercase().contains("global"), "{text}");
    assert!(text.contains("Scope:       Global Scope"), "{text}");
    assert!(text.to_lowercase().contains("active"), "{text}");
    assert!(text.contains("work"), "{text}");
    assert!(text.contains("Targets:"), "{text}");
    assert!(text.contains(".agents/skills/global-skill"), "{text}");
    assert!(text.contains(".claude/rules/global-policy.md"), "{text}");

    let status_json = env
        .rlt()
        .args(["status", "--global", "--json"])
        .assert()
        .success();
    let payload: Value = serde_json::from_slice(&status_json.get_output().stdout).unwrap();
    assert_eq!(payload["scope"], "global_scope");
    assert_eq!(payload["active"], true);
    assert_eq!(payload["reality"], "work");
    assert_eq!(
        payload["targets"],
        serde_json::json!(["agents", "claude", "codex", "gemini", "deepseek", "cursor"])
    );
    let projected: Vec<&str> = payload["projected_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        projected,
        vec![
            ".agents/skills/global-skill",
            ".agents/rules/global-policy.md",
            ".claude/skills/global-skill",
            ".claude/rules/global-policy.md",
        ]
    );
    assert_eq!(payload["collisions"], serde_json::json!([]));

    // JSON shift output stays deterministic, pure JSON, and uses Reality vocabulary.
    let shift_json = env
        .rlt()
        .current_dir(&outside)
        .args(["shift", "work", "--global", "--json"])
        .assert()
        .success();
    let raw = String::from_utf8(shift_json.get_output().stdout.clone()).unwrap();
    let shift_payload: Value = serde_json::from_str(&raw).expect("valid shift --global json");
    assert_eq!(shift_payload["scope"], "global_scope");
    assert_eq!(shift_payload["reality"], "work");
    assert_eq!(
        shift_payload["targets"],
        serde_json::json!(["agents", "claude", "codex", "gemini", "deepseek", "cursor"])
    );
    assert_eq!(shift_payload["projected_paths"], payload["projected_paths"]);
    assert_eq!(shift_payload["collisions"], serde_json::json!([]));
    assert!(shift_payload["warning"]
        .as_str()
        .unwrap()
        .contains("rlt off --global"));
    let lower = raw.to_lowercase();
    assert!(!lower.contains("\"env\""));
    assert!(!lower.contains("environment"));
    assert!(!lower.contains("deactivat"));
}

#[test]
fn shift_global_honors_target_overrides_and_replaces_stale_links() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("outside");

    let alpha_v1 = write_skill(
        &env.workspaces_root.join("alpha-v1-src"),
        "alpha",
        "Alpha skill",
        "# Alpha\nVersion one.",
    );
    let alpha_v2 = write_skill(
        &env.workspaces_root.join("alpha-v2-src"),
        "alpha",
        "Alpha skill",
        "# Alpha\nVersion two.",
    );
    let only_first = write_skill(
        &env.workspaces_root.join("only-first-src"),
        "only-first",
        "First only skill",
        "# Only First",
    );
    let policy = write_rule(
        &env.home.join("policy.md"),
        "# Policy\nStale rule should disappear.\n",
    );

    env.rlt().args(["create", "first"]).assert().success();
    env.rlt().args(["create", "second"]).assert().success();
    for (reality, source) in [
        ("first", &alpha_v1),
        ("first", &only_first),
        ("second", &alpha_v2),
    ] {
        env.rlt()
            .args(["install", source.to_str().unwrap(), "--reality", reality])
            .assert()
            .success();
    }
    env.rlt()
        .args(["rule", "add"])
        .arg(&policy)
        .args(["--reality", "first"])
        .assert()
        .success();

    // Explicit --target override projects only the Claude global dirs.
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "first", "--global", "--target", "claude"])
        .assert()
        .success();

    assert!(is_symlink(&env.home.join(".claude/skills/alpha")));
    assert!(is_symlink(&env.home.join(".claude/skills/only-first")));
    assert!(is_symlink(&env.home.join(".claude/rules/policy.md")));
    assert!(!env.home.join(".agents/skills/alpha").exists());
    assert!(!env.home.join(".agents/skills/only-first").exists());
    assert!(!env.home.join(".agents/rules/policy.md").exists());

    let first_link_target = fs::read_link(env.home.join(".claude/skills/alpha")).unwrap();

    let override_status: Value = serde_json::from_slice(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(override_status["targets"], serde_json::json!(["claude"]));
    assert_eq!(
        override_status["projected_paths"],
        serde_json::json!([
            ".claude/skills/alpha",
            ".claude/skills/only-first",
            ".claude/rules/policy.md"
        ])
    );

    // Shifting to another Reality with default targets replaces stale links atomically.
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "second", "--global"])
        .assert()
        .success();

    let agents_alpha = env.home.join(".agents/skills/alpha");
    let claude_alpha = env.home.join(".claude/skills/alpha");
    assert!(is_symlink(&agents_alpha));
    assert!(is_symlink(&claude_alpha));
    assert_ne!(
        fs::read_link(&claude_alpha).unwrap(),
        first_link_target,
        "same-path symlink should be retargeted to the new Reality"
    );
    assert!(fs::read_to_string(claude_alpha.join("SKILL.md"))
        .unwrap()
        .contains("Version two."));

    assert!(!env.home.join(".agents/skills/only-first").exists());
    assert!(!env.home.join(".claude/skills/only-first").exists());
    assert!(!env.home.join(".agents/rules/policy.md").exists());
    assert!(!env.home.join(".claude/rules/policy.md").exists());

    // No temporary symlink artifacts are left behind during atomic replacement.
    for relative in [".agents/skills", ".claude/skills"] {
        let dir = env.home.join(relative);
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|name| name.contains(".rlt-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "unexpected temp links: {leftovers:?}");
    }

    let status: Value = serde_json::from_slice(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(status["reality"], "second");
    assert_eq!(
        status["targets"],
        serde_json::json!(["agents", "claude", "codex", "gemini", "deepseek", "cursor"])
    );
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([".agents/skills/alpha", ".claude/skills/alpha"])
    );
}

#[test]
fn shift_global_preserves_collisions_ignored_patterns_and_synced_bucket() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("outside");
    let synced_file = populate_synced_bucket(&env.home);

    let beta = write_skill(
        &env.workspaces_root.join("beta-src"),
        "beta",
        "Beta skill",
        "# Beta",
    );
    let synced_skill = write_skill(
        &env.workspaces_root.join("synced-src"),
        "synced",
        "Skill named synced",
        "# Synced Skill",
    );
    let policy = write_rule(
        &env.home.join("policy.md"),
        "# Guard Policy\nProtect collisions.\n",
    );

    let unmanaged_beta = env.home.join(".agents/skills/beta");
    write_skill(&unmanaged_beta, "beta", "Unmanaged", "unmanaged beta");

    let custom_policy = write_rule(
        &env.home.join("custom-policy.md"),
        "# Custom Policy\nUser-owned symlink target.\n",
    );
    let claude_policy = env.home.join(".claude/rules/policy.md");
    fs::create_dir_all(claude_policy.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&custom_policy, &claude_policy).unwrap();

    env.rlt().args(["create", "guard"]).assert().success();
    for source in [&beta, &synced_skill] {
        env.rlt()
            .args(["install", source.to_str().unwrap(), "--reality", "guard"])
            .assert()
            .success();
    }
    env.rlt()
        .args(["rule", "add"])
        .arg(&policy)
        .args(["--reality", "guard"])
        .assert()
        .success();

    let out = env
        .rlt()
        .current_dir(&outside)
        .args(["shift", "guard", "--global"])
        .assert()
        .success();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("skipped"), "{stderr}");
    assert!(stderr.contains(".agents/skills/beta"), "{stderr}");
    assert!(stderr.contains("synced"), "{stderr}");

    // Unmanaged collision stays intact; the other target still receives the projection.
    assert!(!is_symlink(&unmanaged_beta));
    assert!(fs::read_to_string(unmanaged_beta.join("SKILL.md"))
        .unwrap()
        .contains("unmanaged beta"));
    assert!(is_symlink(&env.home.join(".claude/skills/beta")));

    // Unmanaged symlink collision is not overwritten; the other target is projected.
    #[cfg(unix)]
    {
        let policy_link = fs::read_link(&claude_policy).unwrap();
        assert_eq!(policy_link, custom_policy);
    }
    assert!(is_symlink(&env.home.join(".agents/rules/policy.md")));

    // Ignored `synced` patterns and the cloud-sync bucket are untouched.
    assert!(!env.home.join(".agents/skills/synced").exists());
    assert!(!is_symlink(&env.home.join(".claude/skills/synced")));
    assert!(synced_file.is_file());
    assert!(fs::read_to_string(&synced_file)
        .unwrap()
        .contains("Keep me."));

    let status: Value = serde_json::from_slice(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([".agents/rules/policy.md", ".claude/skills/beta"])
    );
    let collisions: Vec<&str> = status["collisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(collisions.len(), 4, "collisions: {collisions:?}");
    assert!(collisions
        .iter()
        .any(|c| c.starts_with(".agents/skills/beta:") && c.contains("unmanaged")));
    assert!(collisions
        .iter()
        .any(|c| c.starts_with(".claude/rules/policy.md:") && c.contains("unmanaged symlink")));
    assert!(collisions
        .iter()
        .any(|c| c.starts_with(".agents/skills/synced:") && c.contains("ignored_global_patterns")));
    assert!(collisions
        .iter()
        .any(|c| c.starts_with(".claude/skills/synced:") && c.contains("ignored_global_patterns")));
}

#[test]
fn off_global_is_friendly_noop_when_unset_and_cleans_active_projection() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("outside");
    let bound = env.create_plain_workspace("bound");
    let synced_file = populate_synced_bucket(&env.home);

    // Already unset: friendly no-op, exit 0, deterministic JSON.
    let noop = env.rlt().args(["off", "--global"]).assert().success();
    let noop_text = String::from_utf8_lossy(&noop.get_output().stdout).to_string();
    assert!(
        noop_text.contains("Global Scope is not active"),
        "no-op message should use canonical Global Scope wording: {noop_text}"
    );
    assert!(
        !noop_text.to_lowercase().contains("global reality"),
        "no-op message must not use avoided 'global reality' wording: {noop_text}"
    );
    assert!(
        noop_text.to_lowercase().contains("unset") || noop_text.to_lowercase().contains("no "),
        "no-op message should clearly say nothing is active: {noop_text}"
    );

    let noop_json = env
        .rlt()
        .args(["off", "--global", "--json"])
        .assert()
        .success();
    let noop_raw = String::from_utf8(noop_json.get_output().stdout.clone()).unwrap();
    let noop_payload: Value = serde_json::from_str(&noop_raw).expect("valid off --global json");
    assert_eq!(noop_payload["scope"], "global_scope");
    assert!(noop_payload["previous_reality"].is_null());
    assert_eq!(noop_payload["removed_paths"], serde_json::json!([]));
    assert!(!noop_raw.to_lowercase().contains("deactivat"));

    let skill_src = write_skill(
        &env.workspaces_root.join("shared-skill-src"),
        "shared-skill",
        "Shared skill",
        "# Shared Skill",
    );
    let ws_skill_src = write_skill(
        &env.workspaces_root.join("ws-skill-src"),
        "ws-skill",
        "Workspace skill",
        "# Workspace Skill",
    );
    let rule_src = write_rule(
        &env.home.join("shared-rule.md"),
        "# Shared Rule\nGlobal rule.\n",
    );

    env.rlt().args(["create", "shared"]).assert().success();
    env.rlt()
        .args(["create", "workspace-reality"])
        .assert()
        .success();
    env.rlt()
        .args([
            "install",
            skill_src.to_str().unwrap(),
            "--reality",
            "shared",
        ])
        .assert()
        .success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--reality", "shared"])
        .assert()
        .success();
    env.rlt()
        .args([
            "install",
            ws_skill_src.to_str().unwrap(),
            "--reality",
            "workspace-reality",
        ])
        .assert()
        .success();
    env.rlt()
        .current_dir(&bound)
        .args(["shift", "workspace-reality"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "shared", "--global"])
        .assert()
        .success();

    for rel in [
        ".agents/skills/shared-skill",
        ".claude/skills/shared-skill",
        ".agents/rules/shared-rule.md",
        ".claude/rules/shared-rule.md",
    ] {
        assert!(is_symlink(&env.home.join(rel)), "expected {rel}");
    }

    let off_text = env.rlt().args(["off", "--global"]).assert().success();
    let text = String::from_utf8_lossy(&off_text.get_output().stdout).to_string();
    assert!(text.contains("Global Scope"), "{text}");
    assert!(text.contains("shared"), "{text}");

    for rel in [
        ".agents/skills/shared-skill",
        ".claude/skills/shared-skill",
        ".agents/rules/shared-rule.md",
        ".claude/rules/shared-rule.md",
    ] {
        assert!(!env.home.join(rel).exists(), "{rel} should be removed");
    }
    assert!(synced_file.is_file());
    assert!(fs::read_to_string(&synced_file)
        .unwrap()
        .contains("Keep me."));

    // Workspace binding/projection is independent and remains active.
    assert!(is_symlink(&bound.join(".agents/skills/ws-skill")));
    let ws_status: Value = serde_json::from_slice(
        &env.rlt()
            .current_dir(&bound)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(ws_status["bound"], true);
    assert_eq!(ws_status["reality"], "workspace-reality");

    let global_status: Value = serde_json::from_slice(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(global_status["active"], false);

    // Global prompt fallback is gone after cleanup.
    let prompt = env
        .rlt()
        .current_dir(&outside)
        .args(["prompt"])
        .assert()
        .success();
    assert!(prompt.get_output().stdout.is_empty());

    // Structured off report includes previous Reality and removed paths without legacy terms.
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "shared", "--global"])
        .assert()
        .success();
    let off_json = env
        .rlt()
        .args(["off", "--global", "--json"])
        .assert()
        .success();
    let raw = String::from_utf8(off_json.get_output().stdout.clone()).unwrap();
    let payload: Value = serde_json::from_str(&raw).expect("valid off --global json");
    assert_eq!(payload["scope"], "global_scope");
    assert_eq!(payload["previous_reality"], "shared");
    assert_eq!(
        payload["removed_paths"],
        serde_json::json!([
            ".agents/skills/shared-skill",
            ".agents/rules/shared-rule.md",
            ".claude/skills/shared-skill",
            ".claude/rules/shared-rule.md"
        ])
    );
    assert!(payload.get("deactivated").is_none());
    assert!(!raw.to_lowercase().contains("deactivat"));
    assert!(!raw.to_lowercase().contains("\"env\""));
    assert!(!raw.to_lowercase().contains("environment"));
}

#[test]
fn removed_global_commands_are_absent_from_cli_help_and_dispatch() {
    let env = TestEnv::new();
    env.rlt().args(["create", "work"]).assert().success();

    // No compatibility aliases for the removed command family.
    env.rlt()
        .args(["global", "use", "work"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unrecognized subcommand"));
    env.rlt()
        .args(["global", "off"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unrecognized subcommand"));

    // Help advertises `global restore` but not removed `global use`/`global off`.
    let global_help = env.rlt().args(["global", "--help"]).assert().success();
    let global_help_text = String::from_utf8_lossy(&global_help.get_output().stdout).to_string();
    assert!(global_help_text.contains("restore"), "{global_help_text}");
    assert!(
        !global_help_text.contains("global use"),
        "{global_help_text}"
    );
    assert!(
        !global_help_text.contains("global off"),
        "{global_help_text}"
    );
    for line in global_help_text.lines() {
        let trimmed = line.trim_start();
        assert!(
            !trimmed.starts_with("use ") && !trimmed.starts_with("off "),
            "removed global subcommand leaked into help: {global_help_text}"
        );
    }

    let top_help = env.rlt().args(["--help"]).assert().success();
    let top_help_text = String::from_utf8_lossy(&top_help.get_output().stdout).to_string();
    assert!(top_help_text.contains("shift"), "{top_help_text}");
    assert!(top_help_text.contains("status"), "{top_help_text}");
    assert!(!top_help_text.contains("global use"), "{top_help_text}");
    assert!(!top_help_text.contains("global off"), "{top_help_text}");

    // Scope-aware lifecycle help documents --global.
    for command in ["shift", "off", "status"] {
        let help = env.rlt().args([command, "--help"]).assert().success();
        let text = String::from_utf8_lossy(&help.get_output().stdout).to_string();
        assert!(
            text.contains("--global"),
            "{command} help should document --global: {text}"
        );
        assert!(
            text.to_lowercase().contains("global scope")
                || text.to_lowercase().contains("machine-global"),
            "{command} help should describe the Global Scope: {text}"
        );
    }

    // `global restore` remains available for snapshot restore.
    let restore_help = env
        .rlt()
        .args(["global", "restore", "--help"])
        .assert()
        .success();
    let restore_text = String::from_utf8_lossy(&restore_help.get_output().stdout).to_string();
    assert!(restore_text.contains("snapshot"), "{restore_text}");
    env.rlt()
        .args(["global", "restore", "missing-snapshot"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("does not exist"));
}

#[test]
fn fresh_install_reports_unset_workspace_and_global_scope_without_projection() {
    let env = TestEnv::new();
    let ws = env.create_plain_workspace("fresh");

    // Fresh Workspace is unset.
    let ws_status = env
        .rlt()
        .current_dir(&ws)
        .args(["status", "--json"])
        .assert()
        .success();
    let ws_json: Value = serde_json::from_slice(&ws_status.get_output().stdout)
        .expect("valid workspace status json");
    assert_eq!(ws_json["bound"], false);
    assert!(ws_json["reality"].is_null());

    // Fresh Global Scope is unset (text + JSON), from any directory.
    let global_text = env.rlt().args(["status", "--global"]).assert().success();
    let text = String::from_utf8_lossy(&global_text.get_output().stdout).to_string();
    assert!(
        text.contains("Scope:       Global Scope"),
        "global status text should identify the Global Scope: {text}"
    );
    assert!(
        text.contains("Status:      unset"),
        "global status text should report unset: {text}"
    );
    assert!(
        text.contains("Reality:     (none)"),
        "global status text should report no Current Reality: {text}"
    );
    assert!(
        text.contains("Targets:     (none)"),
        "global status text should report empty Agent Targets: {text}"
    );
    assert!(
        text.contains("Projected:   (none)"),
        "global status text should report empty projected paths: {text}"
    );

    let global_json = env
        .rlt()
        .args(["status", "--global", "--json"])
        .assert()
        .success();
    let payload: Value =
        serde_json::from_slice(&global_json.get_output().stdout).expect("valid global status json");
    assert_eq!(payload["scope"], "global_scope");
    assert_eq!(payload["active"], false);
    assert!(payload["reality"].is_null());
    assert_eq!(payload["targets"], serde_json::json!([]));
    assert_eq!(payload["projected_paths"], serde_json::json!([]));
    assert_eq!(payload["collisions"], serde_json::json!([]));

    // Creating a Reality never activates either scope.
    env.rlt().args(["create", "work"]).assert().success();
    let ws_after = env
        .rlt()
        .current_dir(&ws)
        .args(["status", "--json"])
        .assert()
        .success();
    let ws_after_json: Value = serde_json::from_slice(&ws_after.get_output().stdout).unwrap();
    assert_eq!(ws_after_json["bound"], false);

    let global_after = env
        .rlt()
        .args(["status", "--global", "--json"])
        .assert()
        .success();
    let global_after_json: Value =
        serde_json::from_slice(&global_after.get_output().stdout).unwrap();
    assert_eq!(global_after_json["active"], false);

    // Global Agent Target directories contain no managed projection.
    for target in [".agents", ".claude"] {
        for sub in ["skills", "rules"] {
            let dir = env.home.join(target).join(sub);
            if !dir.exists() {
                continue;
            }
            let mut entries: Vec<_> = fs::read_dir(&dir)
                .expect("read global target dir")
                .map(|e| e.expect("entry").path())
                .collect();
            entries.sort();
            assert!(
                entries.is_empty(),
                "fresh global target dir {} should have no managed projection: {:?}",
                dir.display(),
                entries
            );
        }
    }
}

#[test]
fn remove_refuses_global_scope_current_reality_and_force_clears_binding_and_projection() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("remove-outside");
    let skill_src = write_skill(
        &env.workspaces_root.join("remove-global-skill-src"),
        "remove-global-skill",
        "Global remove skill",
        "# Global Remove",
    );

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .args(["install", skill_src.to_str().unwrap(), "--reality", "work"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "work", "--global"])
        .assert()
        .success();

    let global_paths = [
        ".agents/skills/remove-global-skill",
        ".claude/skills/remove-global-skill",
    ];
    for rel in global_paths {
        assert!(is_symlink(&env.home.join(rel)), "expected {rel}");
    }

    let refused = env.rlt().args(["remove", "work"]).assert().failure();
    let stderr = String::from_utf8_lossy(&refused.get_output().stderr).to_string();
    assert!(stderr.contains("Global Scope"), "{stderr}");
    assert!(stderr.contains("Current Reality"), "{stderr}");
    assert!(stderr.contains("rlt remove work --force"), "{stderr}");
    assert!(stderr.contains("rlt off --global"), "{stderr}");
    assert!(env.reality_manifest_path("work").is_file());
    for rel in global_paths {
        assert!(
            is_symlink(&env.home.join(rel)),
            "{rel} should remain after refusal"
        );
    }
    let status_before: Value = serde_json::from_slice(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(status_before["active"], true);
    assert_eq!(status_before["reality"], "work");

    let removed = env
        .rlt()
        .args(["remove", "work", "--force", "--json"])
        .assert()
        .success();
    let payload: Value = serde_json::from_slice(&removed.get_output().stdout).unwrap();
    assert_eq!(payload["removed"], "work");
    assert_eq!(payload["unbound_workspaces"], 0);
    assert_eq!(payload["cleared_global_scope"], true);

    assert!(!env.reality_manifest_path("work").exists());
    for rel in global_paths {
        assert!(
            !is_symlink(&env.home.join(rel)) && !env.home.join(rel).exists(),
            "{rel} should be unprojected"
        );
    }

    let status_after: Value = serde_json::from_slice(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(status_after["active"], false);
    assert!(status_after["reality"].is_null());
    assert_eq!(status_after["projected_paths"], serde_json::json!([]));

    let prompt = env
        .rlt()
        .current_dir(&outside)
        .args(["prompt"])
        .assert()
        .success();
    assert!(prompt.get_output().stdout.is_empty());

    let bindings_raw =
        fs::read_to_string(env.data_home.join("reality/bindings.toml")).unwrap_or_default();
    let bindings: toml::Value = toml::from_str(&bindings_raw).expect("valid bindings toml");
    assert!(bindings.get("global").is_none(), "{bindings_raw}");
}

#[test]
fn remove_refuses_when_bound_to_workspace_and_global_scope_and_force_clears_both() {
    let env = TestEnv::new();
    let ws = env.create_plain_workspace("combined-ws");
    let outside = env.create_plain_workspace("combined-outside");
    let skill_src = write_skill(
        &env.workspaces_root.join("combined-skill-src"),
        "combined-skill",
        "Combined remove skill",
        "# Combined",
    );

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .args(["install", skill_src.to_str().unwrap(), "--reality", "work"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "work", "--global"])
        .assert()
        .success();

    assert!(is_symlink(&ws.join(".agents/skills/combined-skill")));
    assert!(is_symlink(&env.home.join(".agents/skills/combined-skill")));

    let refused = env.rlt().args(["remove", "work"]).assert().failure();
    let stderr = String::from_utf8_lossy(&refused.get_output().stderr).to_string();
    assert!(stderr.contains(ws.to_string_lossy().as_ref()), "{stderr}");
    assert!(stderr.contains("Global Scope"), "{stderr}");
    assert!(stderr.contains("--force"), "{stderr}");
    assert!(env.reality_manifest_path("work").is_file());
    assert!(is_symlink(&ws.join(".agents/skills/combined-skill")));
    assert!(is_symlink(&env.home.join(".agents/skills/combined-skill")));

    let removed = env
        .rlt()
        .args(["remove", "work", "--force", "--json"])
        .assert()
        .success();
    let payload: Value = serde_json::from_slice(&removed.get_output().stdout).unwrap();
    assert_eq!(payload["removed"], "work");
    assert_eq!(payload["unbound_workspaces"], 1);
    assert_eq!(payload["cleared_global_scope"], true);

    assert!(!env.reality_manifest_path("work").exists());
    for rel in [
        ".agents/skills/combined-skill",
        ".claude/skills/combined-skill",
    ] {
        assert!(!is_symlink(&ws.join(rel)) && !ws.join(rel).exists());
        assert!(!is_symlink(&env.home.join(rel)) && !env.home.join(rel).exists());
    }

    let ws_status: Value = serde_json::from_slice(
        &env.rlt()
            .current_dir(&ws)
            .args(["status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(ws_status["bound"], false);

    let global_status: Value = serde_json::from_slice(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(global_status["active"], false);
    assert!(global_status["reality"].is_null());

    let prompt = env
        .rlt()
        .current_dir(&outside)
        .args(["prompt"])
        .assert()
        .success();
    assert!(prompt.get_output().stdout.is_empty());

    let bindings_raw =
        fs::read_to_string(env.data_home.join("reality/bindings.toml")).unwrap_or_default();
    let bindings: toml::Value = toml::from_str(&bindings_raw).expect("valid bindings toml");
    assert!(bindings.get("global").is_none(), "{bindings_raw}");
}

#[test]
fn shift_global_accepts_codex_and_projects_shared_skills_without_workspace_override() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("codex-outside");
    let skill_src = write_skill(
        &env.workspaces_root.join("codex-global-skill-src"),
        "codex-global-skill",
        "Codex global skill",
        "# Codex Global Skill",
    );
    let rule_src = write_rule(
        &env.home.join("codex-global-rule.md"),
        "# Codex Global Rule\nBody.\n",
    );

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .args(["install", skill_src.to_str().unwrap(), "--reality", "work"])
        .assert()
        .success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--reality", "work"])
        .assert()
        .success();

    env.rlt()
        .current_dir(&outside)
        .args(["shift", "work", "--global", "--target", "codex"])
        .assert()
        .success();

    let status: Value = serde_json::from_slice(
        &env.rlt()
            .args(["status", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(status["active"], true);
    assert_eq!(status["reality"], "work");
    assert_eq!(status["targets"], serde_json::json!(["codex"]));
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([".agents/skills/codex-global-skill"])
    );
    assert!(is_symlink(
        &env.home.join(".agents/skills/codex-global-skill")
    ));
    assert!(!env.home.join("AGENTS.override.md").exists());
    assert!(!env.home.join(".claude/skills").exists());
}
