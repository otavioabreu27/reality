mod common;

use std::fs;
use std::path::Path;

use predicates::prelude::*;
use serde_json::Value;

use common::TestEnv;

fn is_symlink(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

#[test]
fn rule_add_list_remove_stored_copy_projects_prefixed_symlinks_and_preserves_repo_files() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("repo-rules");

    // Seed repository-tracked instruction files and native team rules.
    let agents_md = "# Repo AGENTS\n\nFollow team conventions.\n";
    let claude_md = "# Repo CLAUDE\n\nUse cargo test.\n";
    let team_agent_rule = "# Team Policy\n\nAlways review PRs.\n";
    let team_claude_rule = "# Team Claude Rule\n\nKeep commits small.\n";

    fs::write(ws.join("AGENTS.md"), agents_md).unwrap();
    fs::write(ws.join("CLAUDE.md"), claude_md).unwrap();
    fs::create_dir_all(ws.join(".agents/rules")).unwrap();
    fs::create_dir_all(ws.join(".claude/rules")).unwrap();
    fs::write(ws.join(".agents/rules/team-policy.md"), team_agent_rule).unwrap();
    fs::write(ws.join(".claude/rules/team-claude.md"), team_claude_rule).unwrap();
    env.git(&ws, &["add", "."]);
    env.git(&ws, &["commit", "-m", "add repo instructions"]);

    // Create an environment and activate it in the workspace.
    env.ctx().args(["create", "work"]).assert().success();
    env.ctx()
        .current_dir(&ws)
        .args(["use", "work"])
        .assert()
        .success();

    // Create a user rule outside the workspace.
    let rule_src = env.home.join("Coding_Style.md");
    let rule_body = "# Coding Style\n\nPrefer explicit error handling.\n";
    fs::write(&rule_src, rule_body).unwrap();

    // Add rule to the active workspace environment (stored copy by default).
    env.ctx()
        .current_dir(&ws)
        .args(["rule", "add"])
        .arg(&rule_src)
        .assert()
        .success();

    // Prefixed symlinks exist inside both agent target rule directories.
    let agents_link = ws.join(".agents/rules/ctx-coding-style.md");
    let claude_link = ws.join(".claude/rules/ctx-coding-style.md");
    assert!(is_symlink(&agents_link), "expected .agents symlink");
    assert!(is_symlink(&claude_link), "expected .claude symlink");
    assert_eq!(fs::read_to_string(&agents_link).unwrap(), rule_body);
    assert_eq!(fs::read_to_string(&claude_link).unwrap(), rule_body);

    // Stored copy lives under XDG data dir, not directly pointing at source.
    let stored_path = env
        .data_home
        .join("ctx/envs/work/rules/coding-style.md");
    assert!(stored_path.is_file(), "expected stored rule copy");
    assert_eq!(
        fs::read_link(&agents_link).unwrap(),
        stored_path.canonicalize().unwrap()
    );

    // Repository-tracked instruction files and native team rules remain untouched.
    assert_eq!(fs::read_to_string(ws.join("AGENTS.md")).unwrap(), agents_md);
    assert_eq!(fs::read_to_string(ws.join("CLAUDE.md")).unwrap(), claude_md);
    assert_eq!(
        fs::read_to_string(ws.join(".agents/rules/team-policy.md")).unwrap(),
        team_agent_rule
    );
    assert_eq!(
        fs::read_to_string(ws.join(".claude/rules/team-claude.md")).unwrap(),
        team_claude_rule
    );

    // Default targets do not synthesize AGENTS.override.md.
    assert!(!ws.join("AGENTS.override.md").exists());

    // Git status stays completely clean via .git/info/exclude.
    env.assert_git_clean(&ws);
    let exclude = env.read_git_exclude(&ws);
    assert!(exclude.contains("/.agents/rules/ctx-coding-style.md"));
    assert!(exclude.contains("/.claude/rules/ctx-coding-style.md"));

    // List rules as JSON.
    let list_out = env
        .ctx()
        .current_dir(&ws)
        .args(["rule", "list", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let rules_json: Value = serde_json::from_slice(&list_out).unwrap();
    let rules = rules_json.as_array().expect("JSON array");
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["slug"], "coding-style");
    assert_eq!(rules[0]["source"]["kind"], "store");

    // Removing the rule cleans up prefixed symlinks while preserving team rules.
    env.ctx()
        .current_dir(&ws)
        .args(["rule", "remove", "coding-style"])
        .assert()
        .success();
    assert!(!agents_link.symlink_metadata().is_ok());
    assert!(!claude_link.symlink_metadata().is_ok());
    assert!(!stored_path.exists());
    assert_eq!(
        fs::read_to_string(ws.join(".agents/rules/team-policy.md")).unwrap(),
        team_agent_rule
    );
    assert_eq!(
        fs::read_to_string(ws.join(".claude/rules/team-claude.md")).unwrap(),
        team_claude_rule
    );
    env.assert_git_clean(&ws);

    // List is now empty.
    env.ctx()
        .current_dir(&ws)
        .args(["rule", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No rules"));
}

#[test]
fn rule_add_with_name_override_and_editable_reflects_live_edits() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("editable-ws");

    env.ctx().args(["create", "dev"]).assert().success();
    env.ctx()
        .current_dir(&ws)
        .args(["use", "dev"])
        .assert()
        .success();

    let source = env.home.join("draft_notes.md");
    fs::write(&source, "# Draft v1\n\nInitial guidance.\n").unwrap();

    env.ctx()
        .current_dir(&ws)
        .args(["rule", "add"])
        .arg(&source)
        .args(["--name", "My Custom Rule!", "-e"])
        .assert()
        .success();

    let agents_link = ws.join(".agents/rules/ctx-my-custom-rule.md");
    let claude_link = ws.join(".claude/rules/ctx-my-custom-rule.md");
    assert!(is_symlink(&agents_link));
    assert!(is_symlink(&claude_link));
    assert_eq!(
        fs::read_link(&agents_link).unwrap(),
        source.canonicalize().unwrap()
    );

    // Editing the source file immediately reflects through projected symlinks.
    let updated = "# Draft v2\n\nUpdated live guidance.\n";
    fs::write(&source, updated).unwrap();
    assert_eq!(fs::read_to_string(&agents_link).unwrap(), updated);
    assert_eq!(fs::read_to_string(&claude_link).unwrap(), updated);

    // JSON listing reports editable source kind.
    let list_out = env
        .ctx()
        .current_dir(&ws)
        .args(["rule", "list", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let rules_json: Value = serde_json::from_slice(&list_out).unwrap();
    assert_eq!(rules_json[0]["slug"], "my-custom-rule");
    assert_eq!(rules_json[0]["source"]["kind"], "editable");

    // Removing an editable rule unprojects symlinks without deleting the source file.
    env.ctx()
        .current_dir(&ws)
        .args(["rule", "remove", "my-custom-rule"])
        .assert()
        .success();
    assert!(!agents_link.symlink_metadata().is_ok());
    assert!(!claude_link.symlink_metadata().is_ok());
    assert!(source.is_file(), "editable source must never be deleted");
    env.assert_git_clean(&ws);
}

#[test]
fn rule_add_and_remove_fans_out_to_all_bound_workspaces() {
    let env = TestEnv::new();
    let ws_a = env.create_git_workspace("ws-a");
    let ws_b = env.create_git_workspace("ws-b");

    env.ctx().args(["create", "shared"]).assert().success();
    env.ctx()
        .current_dir(&ws_a)
        .args(["use", "shared"])
        .assert()
        .success();
    env.ctx()
        .current_dir(&ws_b)
        .args(["use", "shared"])
        .assert()
        .success();

    let rule_src = env.home.join("security-baseline.md");
    fs::write(&rule_src, "# Security Baseline\n\nNever log secrets.\n").unwrap();

    // Mutate from outside both workspaces using --env.
    env.ctx()
        .current_dir(&env.home)
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--env", "shared"])
        .assert()
        .success();

    for ws in [&ws_a, &ws_b] {
        assert!(is_symlink(&ws.join(".agents/rules/ctx-security-baseline.md")));
        assert!(is_symlink(&ws.join(".claude/rules/ctx-security-baseline.md")));
        env.assert_git_clean(ws);
    }

    env.ctx()
        .current_dir(&env.home)
        .args(["rule", "remove", "security-baseline", "--env", "shared"])
        .assert()
        .success();

    for ws in [&ws_a, &ws_b] {
        assert!(!ws.join(".agents/rules/ctx-security-baseline.md").symlink_metadata().is_ok());
        assert!(!ws.join(".claude/rules/ctx-security-baseline.md").symlink_metadata().is_ok());
        env.assert_git_clean(ws);
    }
}

#[test]
fn rule_add_without_active_env_or_flag_errors_clearly() {
    let env = TestEnv::new();
    let ws = env.create_plain_workspace("unbound");
    let rule_src = env.home.join("orphan.md");
    fs::write(&rule_src, "# Orphan\n").unwrap();

    env.ctx()
        .current_dir(&ws)
        .args(["rule", "add"])
        .arg(&rule_src)
        .assert()
        .failure()
        .stderr(predicate::str::contains("--env"));
}

#[test]
fn codex_override_synthesizes_combined_file_and_cleans_up_on_off() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("codex-ws");

    let repo_agents = "# Repo AGENTS\n\nUse trunk-based development.\n";
    fs::write(ws.join("AGENTS.md"), repo_agents).unwrap();
    env.git(&ws, &["add", "AGENTS.md"]);
    env.git(&ws, &["commit", "-m", "add AGENTS.md"]);

    let rule_one = env.home.join("style.md");
    fs::write(&rule_one, "# Style Rule\n\nPrefer clarity over cleverness.\n").unwrap();
    let rule_two = env.home.join("testing.md");
    fs::write(&rule_two, "# Testing Rule\n\nWrite black-box tests.\n").unwrap();

    env.ctx().args(["create", "codex-env"]).assert().success();
    env.ctx()
        .args(["rule", "add"])
        .arg(&rule_one)
        .args(["--env", "codex-env"])
        .assert()
        .success();

    env.ctx()
        .current_dir(&ws)
        .args(["use", "codex-env", "--target", "codex-override"])
        .assert()
        .success();

    let override_path = ws.join("AGENTS.override.md");
    assert!(override_path.is_file(), "expected synthesized AGENTS.override.md");
    let synthesized = fs::read_to_string(&override_path).unwrap();
    assert!(synthesized.contains("managed codex-override"));
    assert!(synthesized.contains("Use trunk-based development."));
    assert!(synthesized.contains("Prefer clarity over cleverness."));

    // Original repo AGENTS.md is completely untouched.
    assert_eq!(fs::read_to_string(ws.join("AGENTS.md")).unwrap(), repo_agents);

    // Excluded locally from git status.
    env.assert_git_clean(&ws);
    assert!(env.read_git_exclude(&ws).contains("/AGENTS.override.md"));

    // Adding a second rule updates the synthesized override across bound workspaces.
    env.ctx()
        .args(["rule", "add"])
        .arg(&rule_two)
        .args(["--env", "codex-env"])
        .assert()
        .success();
    let updated = fs::read_to_string(&override_path).unwrap();
    assert!(updated.contains("Prefer clarity over cleverness."));
    assert!(updated.contains("Write black-box tests."));
    env.assert_git_clean(&ws);

    // Deactivating removes AGENTS.override.md and the managed exclude block.
    env.ctx()
        .current_dir(&ws)
        .args(["off"])
        .assert()
        .success();
    assert!(!override_path.exists());
    assert_eq!(fs::read_to_string(ws.join("AGENTS.md")).unwrap(), repo_agents);
    assert!(!env.read_git_exclude(&ws).contains("AGENTS.override.md"));
    env.assert_git_clean(&ws);
}

#[test]
fn codex_override_refuses_to_overwrite_unmanaged_file() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("codex-collision");

    let custom_override = "# My manual local override\nDo not touch.\n";
    fs::write(ws.join("AGENTS.override.md"), custom_override).unwrap();

    let rule = env.home.join("r.md");
    fs::write(&rule, "# Rule R\n\nBody.\n").unwrap();

    env.ctx().args(["create", "cenv"]).assert().success();
    env.ctx()
        .args(["rule", "add"])
        .arg(&rule)
        .args(["--env", "cenv"])
        .assert()
        .success();

    env.ctx()
        .current_dir(&ws)
        .args(["use", "cenv", "--target", "codex-override"])
        .assert()
        .success()
        .stderr(predicate::str::contains("AGENTS.override.md"));

    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.override.md")).unwrap(),
        custom_override
    );

    env.ctx()
        .current_dir(&ws)
        .args(["off"])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.override.md")).unwrap(),
        custom_override
    );
}
