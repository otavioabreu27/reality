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

    // Create a Reality and shift the workspace to it.
    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();

    // Create a user rule outside the workspace.
    let rule_src = env.home.join("Coding_Style.md");
    let rule_body = "# Coding Style\n\nPrefer explicit error handling.\n";
    fs::write(&rule_src, rule_body).unwrap();

    // Add rule to the active workspace Reality (stored copy by default).
    env.rlt()
        .current_dir(&ws)
        .args(["rule", "add"])
        .arg(&rule_src)
        .assert()
        .success();

    // Prefixed symlinks exist inside both agent target rule directories.
    let agents_link = ws.join(".agents/rules/rlt-coding-style.md");
    let claude_link = ws.join(".claude/rules/rlt-coding-style.md");
    assert!(is_symlink(&agents_link), "expected .agents symlink");
    assert!(is_symlink(&claude_link), "expected .claude symlink");
    assert_eq!(fs::read_to_string(&agents_link).unwrap(), rule_body);
    assert_eq!(fs::read_to_string(&claude_link).unwrap(), rule_body);

    // Stored copy lives under XDG data dir, not directly pointing at source.
    let stored_path = env
        .data_home
        .join("reality/realities/work/rules/coding-style.md");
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
    assert!(exclude.contains("/.agents/rules/rlt-coding-style.md"));
    assert!(exclude.contains("/.claude/rules/rlt-coding-style.md"));
    assert!(exclude.contains("# >>> rlt managed projection"));
    assert!(exclude.contains("# <<< rlt managed projection"));

    // List rules as JSON.
    let list_out = env
        .rlt()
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
    env.rlt()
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
    env.rlt()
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

    env.rlt().args(["create", "dev"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "dev"])
        .assert()
        .success();

    let source = env.home.join("draft_notes.md");
    fs::write(&source, "# Draft v1\n\nInitial guidance.\n").unwrap();

    env.rlt()
        .current_dir(&ws)
        .args(["rule", "add"])
        .arg(&source)
        .args(["--name", "My Custom Rule!", "-e"])
        .assert()
        .success();

    let agents_link = ws.join(".agents/rules/rlt-my-custom-rule.md");
    let claude_link = ws.join(".claude/rules/rlt-my-custom-rule.md");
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
        .rlt()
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
    env.rlt()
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

    env.rlt().args(["create", "shared"]).assert().success();
    env.rlt()
        .current_dir(&ws_a)
        .args(["shift", "shared"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws_b)
        .args(["shift", "shared"])
        .assert()
        .success();

    let rule_src = env.home.join("security-baseline.md");
    fs::write(&rule_src, "# Security Baseline\n\nNever log secrets.\n").unwrap();

    // Mutate from outside both workspaces using --reality.
    env.rlt()
        .current_dir(&env.home)
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--reality", "shared"])
        .assert()
        .success();

    for ws in [&ws_a, &ws_b] {
        assert!(is_symlink(
            &ws.join(".agents/rules/rlt-security-baseline.md")
        ));
        assert!(is_symlink(
            &ws.join(".claude/rules/rlt-security-baseline.md")
        ));
        env.assert_git_clean(ws);
    }

    env.rlt()
        .current_dir(&env.home)
        .args(["rule", "remove", "security-baseline", "--reality", "shared"])
        .assert()
        .success();

    for ws in [&ws_a, &ws_b] {
        assert!(!ws
            .join(".agents/rules/rlt-security-baseline.md")
            .symlink_metadata()
            .is_ok());
        assert!(!ws
            .join(".claude/rules/rlt-security-baseline.md")
            .symlink_metadata()
            .is_ok());
        env.assert_git_clean(ws);
    }
}

#[test]
fn rule_add_without_active_reality_or_flag_errors_clearly() {
    let env = TestEnv::new();
    let ws = env.create_plain_workspace("unbound");
    let rule_src = env.home.join("orphan.md");
    fs::write(&rule_src, "# Orphan\n").unwrap();

    env.rlt()
        .current_dir(&ws)
        .args(["rule", "add"])
        .arg(&rule_src)
        .assert()
        .failure()
        .stderr(predicate::str::contains("--reality"));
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
    fs::write(
        &rule_one,
        "# Style Rule\n\nPrefer clarity over cleverness.\n",
    )
    .unwrap();
    let rule_two = env.home.join("testing.md");
    fs::write(&rule_two, "# Testing Rule\n\nWrite black-box tests.\n").unwrap();

    env.rlt()
        .args(["create", "codex-reality"])
        .assert()
        .success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&rule_one)
        .args(["--reality", "codex-reality"])
        .assert()
        .success();

    env.rlt()
        .current_dir(&ws)
        .args(["shift", "codex-reality", "--target", "codex-override"])
        .assert()
        .success();

    let override_path = ws.join("AGENTS.override.md");
    assert!(
        override_path.is_file(),
        "expected synthesized AGENTS.override.md"
    );
    let synthesized = fs::read_to_string(&override_path).unwrap();
    assert!(synthesized.contains("managed codex-override"));
    assert!(synthesized.contains("Generated by rlt"));
    assert!(synthesized.contains("<!-- rlt rule: style -->"));
    assert!(synthesized.contains("Use trunk-based development."));
    assert!(synthesized.contains("Prefer clarity over cleverness."));

    // Original repo AGENTS.md is completely untouched.
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.md")).unwrap(),
        repo_agents
    );

    // Excluded locally from git status.
    env.assert_git_clean(&ws);
    assert!(env.read_git_exclude(&ws).contains("/AGENTS.override.md"));

    // Adding a second rule updates the synthesized override across bound workspaces.
    env.rlt()
        .args(["rule", "add"])
        .arg(&rule_two)
        .args(["--reality", "codex-reality"])
        .assert()
        .success();
    let updated = fs::read_to_string(&override_path).unwrap();
    assert!(updated.contains("Prefer clarity over cleverness."));
    assert!(updated.contains("Write black-box tests."));
    env.assert_git_clean(&ws);

    // Turning off removes AGENTS.override.md and the managed exclude block.
    env.rlt().current_dir(&ws).args(["off"]).assert().success();
    assert!(!override_path.exists());
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.md")).unwrap(),
        repo_agents
    );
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

    env.rlt()
        .args(["create", "codex-collision-reality"])
        .assert()
        .success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&rule)
        .args(["--reality", "codex-collision-reality"])
        .assert()
        .success();

    env.rlt()
        .current_dir(&ws)
        .args([
            "shift",
            "codex-collision-reality",
            "--target",
            "codex-override",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("AGENTS.override.md"));

    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.override.md")).unwrap(),
        custom_override
    );

    env.rlt().current_dir(&ws).args(["off"]).assert().success();
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.override.md")).unwrap(),
        custom_override
    );
}
