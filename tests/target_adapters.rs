mod common;

use std::fs;

use common::{
    global_status, is_symlink, parse_json, workspace_status, write_rule, write_skill, TestEnv,
};
use serde_json::Value;

const ALL_TARGETS: [&str; 6] = ["agents", "claude", "codex", "gemini", "deepseek", "cursor"];

fn create_reality_with_skill_and_rule(env: &TestEnv, reality: &str) -> (String, String) {
    let skill_src = write_skill(
        &env.workspaces_root.join(format!("{reality}-skill-src")),
        "matrix-skill",
        "Matrix skill",
        "# Matrix Skill\nBody.",
    );
    let rule_src = write_rule(
        &env.home
            .join(format!("{reality}-rule-src"))
            .join("matrix-rule.md"),
        "# Matrix Rule\nKeep projections tidy.\n",
    );
    env.rlt().args(["create", reality]).assert().success();
    env.rlt()
        .args(["install", skill_src.to_str().unwrap(), "--reality", reality])
        .assert()
        .success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--reality", reality])
        .assert()
        .success();
    ("matrix-skill".to_string(), "matrix-rule".to_string())
}

#[test]
fn default_shift_projects_all_builtin_targets_with_shared_dedupe_and_codex_override() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("matrix-default");
    let repo_agents = "# Repo AGENTS\n\nRepo instructions.\n";
    fs::write(ws.join("AGENTS.md"), repo_agents).unwrap();
    env.git(&ws, &["add", "AGENTS.md"]);
    env.git(&ws, &["commit", "-m", "add repo instructions"]);

    let (skill, rule) = create_reality_with_skill_and_rule(&env, "matrix");

    env.rlt()
        .current_dir(&ws)
        .args(["shift", "matrix"])
        .assert()
        .success();

    let status = workspace_status(&env, &ws);
    assert_eq!(status["targets"], serde_json::json!(ALL_TARGETS));
    let projected: Vec<String> = status["projected_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        projected,
        vec![
            format!(".agents/skills/{skill}"),
            format!(".agents/rules/{rule}.md"),
            format!(".claude/skills/{skill}"),
            format!(".claude/rules/{rule}.md"),
            "AGENTS.override.md".to_string(),
        ],
        "shared .agents paths must be deduped while codex appends its managed override"
    );
    let mut unique = projected.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(
        unique.len(),
        projected.len(),
        "projected paths must be deduped"
    );

    assert!(is_symlink(&ws.join(format!(".agents/skills/{skill}"))));
    assert!(is_symlink(&ws.join(format!(".claude/skills/{skill}"))));
    assert!(is_symlink(&ws.join(format!(".agents/rules/{rule}.md"))));
    assert!(is_symlink(&ws.join(format!(".claude/rules/{rule}.md"))));

    let override_path = ws.join("AGENTS.override.md");
    assert!(override_path.is_file());
    let override_content = fs::read_to_string(&override_path).unwrap();
    assert!(override_content.contains("Repo instructions."));
    assert!(override_content.contains("Keep projections tidy."));
    assert!(override_content.contains(&format!("<!-- rlt rule: {rule} -->")));
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.md")).unwrap(),
        repo_agents
    );

    env.assert_git_clean(&ws);
    let exclude = env.read_git_exclude(&ws);
    for path in &projected {
        assert!(
            exclude.contains(&format!("/{path}")),
            "exclude must cover projected path '{path}': {exclude}"
        );
    }

    env.rlt().current_dir(&ws).args(["off"]).assert().success();
    for path in &projected {
        assert!(!ws.join(path).exists(), "off must remove '{path}'");
    }
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.md")).unwrap(),
        repo_agents
    );
    assert!(!env
        .read_git_exclude(&ws)
        .contains("# >>> rlt managed projection"));
    env.assert_git_clean(&ws);
}

#[test]
fn rule_default_filename_uses_slug_and_name_override_without_rlt_prefix() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("rule-names");

    let source = env.home.join("draft-models.md");
    fs::write(&source, "# Models\n\nChoose the right model.\n").unwrap();

    env.rlt().args(["create", "names"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "names"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws)
        .args(["rule", "add"])
        .arg(&source)
        .args(["--name", "pstack-models"])
        .assert()
        .success();

    let agents_link = ws.join(".agents/rules/pstack-models.md");
    let claude_link = ws.join(".claude/rules/pstack-models.md");
    assert!(is_symlink(&agents_link));
    assert!(is_symlink(&claude_link));
    assert_eq!(
        fs::read_to_string(&agents_link).unwrap(),
        "# Models\n\nChoose the right model.\n"
    );
    assert!(!ws.join(".agents/rules/rlt-pstack-models.md").exists());
    assert!(!ws.join(".claude/rules/rlt-pstack-models.md").exists());

    let list_out = env
        .rlt()
        .current_dir(&ws)
        .args(["rule", "list", "--json"])
        .assert()
        .success();
    let rules = parse_json(&list_out.get_output().stdout);
    assert_eq!(rules[0]["slug"], "pstack-models");

    // Adding without --name derives the exact slug from the source filename.
    let style_src = env.home.join("team-style.md");
    fs::write(&style_src, "# Team Style\n").unwrap();
    env.rlt()
        .current_dir(&ws)
        .args(["rule", "add"])
        .arg(&style_src)
        .assert()
        .success();
    assert!(is_symlink(&ws.join(".agents/rules/team-style.md")));
    assert!(is_symlink(&ws.join(".claude/rules/team-style.md")));

    let status = workspace_status(&env, &ws);
    let projected: Vec<&str> = status["projected_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(projected.contains(&".agents/rules/pstack-models.md"));
    assert!(projected.contains(&".claude/rules/pstack-models.md"));
    assert!(projected.contains(&"AGENTS.override.md"));
    let exclude = env.read_git_exclude(&ws);
    assert!(exclude.contains("/.agents/rules/pstack-models.md"));
    assert!(exclude.contains("/.claude/rules/pstack-models.md"));
    env.assert_git_clean(&ws);

    env.rlt()
        .current_dir(&ws)
        .args(["rule", "remove", "pstack-models"])
        .assert()
        .success();
    assert!(!agents_link.symlink_metadata().is_ok());
    assert!(!claude_link.symlink_metadata().is_ok());
    let override_content = fs::read_to_string(ws.join("AGENTS.override.md")).unwrap();
    assert!(!override_content.contains("Choose the right model."));
    assert!(override_content.contains("<!-- rlt rule: team-style -->"));
}

#[test]
fn rule_collisions_with_tracked_and_unmanaged_destinations_are_non_destructive() {
    // 1. Repository-tracked destination.
    let env = TestEnv::new();
    let tracked_ws = env.create_git_workspace("tracked-rule");
    let tracked_rule_path = tracked_ws.join(".agents/rules/pstack-models.md");
    fs::create_dir_all(tracked_rule_path.parent().unwrap()).unwrap();
    let tracked_body = "# Repo-owned models rule\n";
    fs::write(&tracked_rule_path, tracked_body).unwrap();
    env.git(&tracked_ws, &["add", "."]);
    env.git(&tracked_ws, &["commit", "-m", "track models rule"]);

    let source = env.home.join("models.md");
    fs::write(&source, "# Reality models rule\n").unwrap();
    env.rlt().args(["create", "collide"]).assert().success();
    env.rlt()
        .current_dir(&tracked_ws)
        .args(["shift", "collide"])
        .assert()
        .success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&source)
        .args(["--name", "pstack-models", "--reality", "collide"])
        .assert()
        .success();

    assert_eq!(
        fs::read_to_string(&tracked_rule_path).unwrap(),
        tracked_body,
        "tracked destination must never be overwritten"
    );
    assert!(
        is_symlink(&tracked_ws.join(".claude/rules/pstack-models.md")),
        "other rule-capable targets still project"
    );
    let status = workspace_status(&env, &tracked_ws);
    let collisions: Vec<&str> = status["collisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(collisions
        .iter()
        .any(|c| c.starts_with(".agents/rules/pstack-models.md:") && c.contains("tracked in Git")));
    let tracked_doctor = env.rlt().args(["doctor", "--json"]).assert().success();
    let report = parse_json(&tracked_doctor.get_output().stdout);
    assert!(report["findings"].as_array().unwrap().iter().any(|f| {
        f["code"] == "git_tracked_collision"
            && f["status"] == "warning"
            && f["message"]
                .as_str()
                .unwrap()
                .contains(".agents/rules/pstack-models.md")
    }));
    env.assert_git_clean(&tracked_ws);

    // 2. Unmanaged local file destination.
    let unmanaged_ws = env.create_plain_workspace("unmanaged-rule");
    let unmanaged_path = unmanaged_ws.join(".agents/rules/pstack-models.md");
    fs::create_dir_all(unmanaged_path.parent().unwrap()).unwrap();
    let unmanaged_body = "# Unmanaged models rule\n";
    fs::write(&unmanaged_path, unmanaged_body).unwrap();

    let out = env
        .rlt()
        .current_dir(&unmanaged_ws)
        .args(["shift", "collide"])
        .assert()
        .success();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("skipped"), "{stderr}");
    assert!(
        stderr.contains(".agents/rules/pstack-models.md"),
        "{stderr}"
    );
    assert_eq!(
        fs::read_to_string(&unmanaged_path).unwrap(),
        unmanaged_body,
        "unmanaged destination must never be overwritten"
    );
    assert!(is_symlink(
        &unmanaged_ws.join(".claude/rules/pstack-models.md")
    ));

    let status = workspace_status(&env, &unmanaged_ws);
    let collisions: Vec<&str> = status["collisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(collisions
        .iter()
        .any(|c| c.starts_with(".agents/rules/pstack-models.md:") && c.contains("unmanaged")));

    let doctor = env.rlt().args(["doctor", "--json"]).assert().failure();
    let report = parse_json(&doctor.get_output().stdout);
    assert!(report["findings"].as_array().unwrap().iter().any(|f| {
        f["code"] == "replaced_symlink"
            && f["status"] == "error"
            && f["message"]
                .as_str()
                .unwrap()
                .contains(".agents/rules/pstack-models.md")
    }));
    env.rlt().args(["doctor", "--fix"]).assert().failure();
    assert_eq!(fs::read_to_string(&unmanaged_path).unwrap(), unmanaged_body);
}

#[test]
fn target_subset_narrows_projection_and_dedupes_shared_paths() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("subset-ws");
    let (skill, rule) = create_reality_with_skill_and_rule(&env, "subset");

    // Claude-only projection.
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "subset", "--target", "claude"])
        .assert()
        .success();
    let status = workspace_status(&env, &ws);
    assert_eq!(status["targets"], serde_json::json!(["claude"]));
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([
            format!(".claude/skills/{skill}"),
            format!(".claude/rules/{rule}.md"),
        ])
    );
    assert!(is_symlink(&ws.join(format!(".claude/skills/{skill}"))));
    assert!(!ws.join(".agents").exists());
    assert!(!ws.join("AGENTS.override.md").exists());
    let exclude = env.read_git_exclude(&ws);
    assert!(exclude.contains(&format!("/.claude/rules/{rule}.md")));
    assert!(!exclude.contains("/.agents/"));

    // Multiple shared-layout adapters dedupe.
    env.rlt()
        .current_dir(&ws)
        .args([
            "shift", "subset", "--target", "agents", "--target", "gemini", "--target", "cursor",
        ])
        .assert()
        .success();
    let status = workspace_status(&env, &ws);
    assert_eq!(
        status["targets"],
        serde_json::json!(["agents", "gemini", "cursor"])
    );
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([
            format!(".agents/skills/{skill}"),
            format!(".agents/rules/{rule}.md"),
        ])
    );
    assert!(!ws.join(".claude").exists());
    assert!(!ws.join("AGENTS.override.md").exists());
    assert!(is_symlink(&ws.join(format!(".agents/rules/{rule}.md"))));
    env.assert_git_clean(&ws);

    // Codex-only projection synthesizes only its managed override.
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "subset", "--target", "codex"])
        .assert()
        .success();
    let status = workspace_status(&env, &ws);
    assert_eq!(status["targets"], serde_json::json!(["codex"]));
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([format!(".agents/skills/{skill}"), "AGENTS.override.md"])
    );
    assert!(is_symlink(&ws.join(format!(".agents/skills/{skill}"))));
    assert!(!ws.join(".agents/rules").exists());
    assert!(!ws.join(".claude").exists());
    let override_content = fs::read_to_string(ws.join("AGENTS.override.md")).unwrap();
    assert!(override_content.contains("Keep projections tidy."));
    env.assert_git_clean(&ws);

    // DeepSeek and Gemini individually use the shared rules layout.
    for target in ["gemini", "deepseek"] {
        env.rlt()
            .current_dir(&ws)
            .args(["shift", "subset", "--target", target])
            .assert()
            .success();
        let status = workspace_status(&env, &ws);
        assert_eq!(status["targets"], serde_json::json!([target]));
        assert_eq!(
            status["projected_paths"],
            serde_json::json!([
                format!(".agents/skills/{skill}"),
                format!(".agents/rules/{rule}.md"),
            ])
        );
        assert!(is_symlink(&ws.join(format!(".agents/rules/{rule}.md"))));
        assert!(!ws.join("AGENTS.override.md").exists());
    }
    env.assert_git_clean(&ws);
}

#[test]
fn global_scope_projects_all_targets_dedupes_and_honors_target_subsets() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("global-matrix-outside");
    let (skill, rule) = create_reality_with_skill_and_rule(&env, "global-matrix");

    env.rlt()
        .current_dir(&outside)
        .args(["shift", "global-matrix", "--global"])
        .assert()
        .success();

    let status = global_status(&env);
    assert_eq!(status["targets"], serde_json::json!(ALL_TARGETS));
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([
            format!(".agents/skills/{skill}"),
            format!(".agents/rules/{rule}.md"),
            format!(".claude/skills/{skill}"),
            format!(".claude/rules/{rule}.md"),
        ])
    );
    assert!(is_symlink(
        &env.home.join(format!(".agents/skills/{skill}"))
    ));
    assert!(is_symlink(
        &env.home.join(format!(".agents/rules/{rule}.md"))
    ));
    assert!(is_symlink(
        &env.home.join(format!(".claude/skills/{skill}"))
    ));
    assert!(is_symlink(
        &env.home.join(format!(".claude/rules/{rule}.md"))
    ));
    assert!(!env.home.join("AGENTS.override.md").exists());

    // Narrow global selection to Claude only.
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "global-matrix", "--global", "--target", "claude"])
        .assert()
        .success();
    let status = global_status(&env);
    assert_eq!(status["targets"], serde_json::json!(["claude"]));
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([
            format!(".claude/skills/{skill}"),
            format!(".claude/rules/{rule}.md"),
        ])
    );
    assert!(!env.home.join(".agents/skills").exists());
    assert!(!env.home.join(".agents/rules").exists());

    // Codex is global-capable through its shared skills layout.
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "global-matrix", "--global", "--target", "codex"])
        .assert()
        .success();
    let status = global_status(&env);
    assert_eq!(status["targets"], serde_json::json!(["codex"]));
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([format!(".agents/skills/{skill}")])
    );
    assert!(is_symlink(
        &env.home.join(format!(".agents/skills/{skill}"))
    ));
    assert!(!env.home.join(".claude").exists());

    env.rlt().args(["off", "--global"]).assert().success();
    assert!(!env.home.join(format!(".agents/skills/{skill}")).exists());
}

#[test]
fn codex_override_managed_file_is_transactional_and_collision_safe() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("codex-managed");
    let repo_agents = "# Repo AGENTS\n\nUse trunk-based development.\n";
    fs::write(ws.join("AGENTS.md"), repo_agents).unwrap();
    env.git(&ws, &["add", "AGENTS.md"]);
    env.git(&ws, &["commit", "-m", "add AGENTS.md"]);

    let rule = env.home.join("style.md");
    fs::write(&rule, "# Style\n\nPrefer clarity.\n").unwrap();
    env.rlt()
        .args(["create", "codex-reality"])
        .assert()
        .success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&rule)
        .args(["--reality", "codex-reality"])
        .assert()
        .success();

    // Pre-existing unmanaged override is never overwritten.
    let custom = "# My manual override\nDo not touch.\n";
    fs::write(ws.join("AGENTS.override.md"), custom).unwrap();
    let out = env
        .rlt()
        .current_dir(&ws)
        .args(["shift", "codex-reality"])
        .assert()
        .success();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("AGENTS.override.md"), "{stderr}");
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.override.md")).unwrap(),
        custom
    );
    let status = workspace_status(&env, &ws);
    let collisions: Vec<&str> = status["collisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(collisions
        .iter()
        .any(|c| c.starts_with("AGENTS.override.md:") && c.contains("unmanaged")));

    let doctor = env.rlt().args(["doctor", "--json"]).assert().failure();
    let report = parse_json(&doctor.get_output().stdout);
    assert!(report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["code"] == "unmanaged_codex_override" && f["status"] == "error"));
    env.rlt().args(["doctor", "--fix"]).assert().failure();
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.override.md")).unwrap(),
        custom
    );

    // Removing the unmanaged collision lets codex manage the generated override.
    fs::remove_file(ws.join("AGENTS.override.md")).unwrap();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "codex-reality"])
        .assert()
        .success();
    let synthesized = fs::read_to_string(ws.join("AGENTS.override.md")).unwrap();
    assert!(synthesized.contains("Generated by rlt (managed codex)"));
    assert!(synthesized.contains("Repo AGENTS"));
    assert!(synthesized.contains("Prefer clarity."));
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.md")).unwrap(),
        repo_agents
    );
    env.assert_git_clean(&ws);

    // If a managed rendered file is replaced by unmanaged content, shift refuses to clobber it.
    let replaced = "# User replaced override\n";
    fs::write(ws.join("AGENTS.override.md"), replaced).unwrap();
    let out = env
        .rlt()
        .current_dir(&ws)
        .args(["shift", "codex-reality"])
        .assert()
        .success();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("AGENTS.override.md"), "{stderr}");
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.override.md")).unwrap(),
        replaced
    );

    // Restore a managed override, then `off` removes it.
    fs::remove_file(ws.join("AGENTS.override.md")).unwrap();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "codex-reality"])
        .assert()
        .success();
    assert!(ws.join("AGENTS.override.md").is_file());
    env.rlt().current_dir(&ws).args(["off"]).assert().success();
    assert!(!ws.join("AGENTS.override.md").exists());
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.md")).unwrap(),
        repo_agents
    );
    env.assert_git_clean(&ws);
}

#[test]
fn codex_tracked_override_is_not_overwritten_and_is_reported() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("codex-tracked");
    let repo_override = "# Tracked override\n";
    fs::write(ws.join("AGENTS.override.md"), repo_override).unwrap();
    env.git(&ws, &["add", "AGENTS.override.md"]);
    env.git(&ws, &["commit", "-m", "track override"]);

    let rule = env.home.join("tracked-rule.md");
    fs::write(&rule, "# Rule\nBody.\n").unwrap();
    env.rlt().args(["create", "tracked"]).assert().success();
    env.rlt()
        .args(["rule", "add"])
        .arg(&rule)
        .args(["--reality", "tracked"])
        .assert()
        .success();

    let out = env
        .rlt()
        .current_dir(&ws)
        .args(["shift", "tracked"])
        .assert()
        .success();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
    assert!(stderr.contains("AGENTS.override.md"), "{stderr}");
    assert_eq!(
        fs::read_to_string(ws.join("AGENTS.override.md")).unwrap(),
        repo_override
    );
    env.assert_git_clean(&ws);

    let doctor = env.rlt().args(["doctor", "--json"]).assert().success();
    let report: Value = parse_json(&doctor.get_output().stdout);
    assert!(report["findings"].as_array().unwrap().iter().any(|f| {
        f["code"] == "git_tracked_collision"
            && f["status"] == "warning"
            && f["message"]
                .as_str()
                .unwrap()
                .contains("AGENTS.override.md")
    }));
}

#[test]
fn target_subset_persists_across_rule_mutations_for_workspace_and_global() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("persist-ws");
    let outside = env.create_plain_workspace("persist-outside");
    let rule_src = write_rule(
        &env.home.join("persist-rule.md"),
        "# Persisted Rule\nKeep the subset.\n",
    );

    env.rlt().args(["create", "persist"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "persist", "--target", "claude"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws)
        .args(["rule", "add"])
        .arg(&rule_src)
        .assert()
        .success();

    let status = workspace_status(&env, &ws);
    assert_eq!(status["targets"], serde_json::json!(["claude"]));
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([".claude/rules/persist-rule.md"])
    );
    assert!(is_symlink(&ws.join(".claude/rules/persist-rule.md")));
    assert!(!ws.join(".agents").exists());
    assert!(!ws.join("AGENTS.override.md").exists());
    let exclude = env.read_git_exclude(&ws);
    assert!(exclude.contains("/.claude/rules/persist-rule.md"));
    assert!(!exclude.contains("/.agents/"));
    env.assert_git_clean(&ws);
    env.rlt().args(["doctor"]).assert().success();

    env.rlt()
        .current_dir(&ws)
        .args(["rule", "remove", "persist-rule"])
        .assert()
        .success();
    let status = workspace_status(&env, &ws);
    assert_eq!(status["projected_paths"], serde_json::json!([]));
    assert!(!ws.join(".claude/rules/persist-rule.md").exists());

    // Global Scope target subset persists across global content mutations too.
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "persist", "--global", "--target", "gemini"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&outside)
        .args(["rule", "add"])
        .arg(&rule_src)
        .args(["--global"])
        .assert()
        .success();
    let global = global_status(&env);
    assert_eq!(global["targets"], serde_json::json!(["gemini"]));
    assert_eq!(
        global["projected_paths"],
        serde_json::json!([".agents/rules/persist-rule.md"])
    );
    assert!(is_symlink(&env.home.join(".agents/rules/persist-rule.md")));
    assert!(!env.home.join(".claude").exists());
    env.rlt().args(["off", "--global"]).assert().success();
    assert!(!env.home.join(".agents/rules/persist-rule.md").exists());
}

#[test]
fn packages_target_paths_follow_bound_targets_and_include_codex_override() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("packages-targets");
    let (skill, rule) = create_reality_with_skill_and_rule(&env, "packaged");

    // Claude-only Workspace binding: packages target paths contain only Claude.
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "packaged", "--target", "claude"])
        .assert()
        .success();
    let packages = common::parse_json(
        &env.rlt()
            .current_dir(&ws)
            .args(["packages", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    let skill_pkg = packages
        .as_array()
        .unwrap()
        .iter()
        .find(|pkg| pkg["name"] == skill.as_str())
        .unwrap();
    assert_eq!(
        skill_pkg["target_paths"],
        serde_json::json!([format!(".claude/skills/{skill}")])
    );
    let rule_pkg = packages
        .as_array()
        .unwrap()
        .iter()
        .find(|pkg| pkg["name"] == rule.as_str())
        .unwrap();
    assert_eq!(
        rule_pkg["target_paths"],
        serde_json::json!([format!(".claude/rules/{rule}.md")])
    );

    // Codex Workspace binding: Rules report the synthesized AGENTS.override.md path,
    // matching status projected paths.
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "packaged", "--target", "codex"])
        .assert()
        .success();
    let status = workspace_status(&env, &ws);
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([format!(".agents/skills/{skill}"), "AGENTS.override.md"])
    );
    let packages = common::parse_json(
        &env.rlt()
            .current_dir(&ws)
            .args(["packages", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    let skill_pkg = packages
        .as_array()
        .unwrap()
        .iter()
        .find(|pkg| pkg["name"] == skill.as_str())
        .unwrap();
    assert_eq!(
        skill_pkg["target_paths"],
        serde_json::json!([format!(".agents/skills/{skill}")])
    );
    let rule_pkg = packages
        .as_array()
        .unwrap()
        .iter()
        .find(|pkg| pkg["name"] == rule.as_str())
        .unwrap();
    assert_eq!(
        rule_pkg["target_paths"],
        serde_json::json!(["AGENTS.override.md"])
    );

    // Global Scope Codex does not synthesize AGENTS.override.md, so packages agrees
    // with the Global Scope status projection.
    let outside = env.create_plain_workspace("packages-targets-outside");
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "packaged", "--global", "--target", "codex"])
        .assert()
        .success();
    let global = global_status(&env);
    assert_eq!(
        global["projected_paths"],
        serde_json::json!([format!(".agents/skills/{skill}")])
    );
    let global_packages = common::parse_json(
        &env.rlt()
            .current_dir(&outside)
            .args(["packages", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    let global_rule = global_packages
        .as_array()
        .unwrap()
        .iter()
        .find(|pkg| pkg["name"] == rule.as_str())
        .unwrap();
    assert!(global_rule.get("target_paths").is_none());
}
