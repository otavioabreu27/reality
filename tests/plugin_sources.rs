mod common;

use std::fs;

use common::plugin_fixture::{write_pstack_plugin, PstackFixture, PSTACK_SKILL_COUNT};
use common::{
    commit_all, init_git_repo, is_symlink, parse_json, parse_toml_file, snapshot_tree,
    workspace_status, write_rule, write_skill, write_subagent, write_text_file, TestEnv,
};
use serde_json::Value;

#[test]
fn plugin_add_list_remove_manages_local_bundle_components_and_preserves_manual_content() {
    let env = TestEnv::new();
    env.rlt().args(["create", "work"]).assert().success();
    let ws = env.create_git_workspace("ws-plugin-basic");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();

    // Local plugin bundle with standard component directories and no manifest.
    let bundle = env.workspaces_root.join("local-plugin");
    write_skill(
        &bundle.join("skills/demo-skill"),
        "demo-skill",
        "Demo plugin skill",
        "# Demo Skill\n\nPlugin skill body.",
    );
    write_subagent(
        &bundle.join("agents/reviewer.md"),
        "reviewer",
        "Plugin reviewer",
        "# Reviewer\n\nReview plugin changes.",
    );
    write_rule(
        &bundle.join("rules/team-style.md"),
        "# Team Style\n\nPlugin rule body.\n",
    );

    // Manual content, including an exact pstack-style rule name, must stay untouched.
    let manual_rule = write_rule(
        &env.home.join("pstack-models.md"),
        "# Pstack Models\n\nUse the right model.\n",
    );
    env.rlt()
        .args(["rule", "add"])
        .arg(&manual_rule)
        .args(["--name", "pstack-models", "--reality", "work"])
        .assert()
        .success();

    let add = env
        .rlt()
        .args(["plugin", "add"])
        .arg(&bundle)
        .args(["--reality", "work", "--json"])
        .assert()
        .success();
    let payload: Value = parse_json(&add.get_output().stdout);
    assert_eq!(payload["reality"], "work");
    assert_eq!(payload["source_kind"], "plugin");
    assert_eq!(payload["lifecycle"], "external");
    assert_eq!(payload["skills"], serde_json::json!(["demo-skill"]));
    assert_eq!(payload["rules"], serde_json::json!(["team-style"]));
    assert_eq!(payload["subagents"], serde_json::json!(["reviewer"]));
    assert_eq!(payload["component_counts"]["skills"], 1);
    assert_eq!(payload["component_counts"]["rules"], 1);
    assert_eq!(payload["component_counts"]["subagents"], 1);
    assert_eq!(payload["component_counts"]["total"], 3);
    assert!(payload["source_id"]
        .as_str()
        .unwrap()
        .starts_with("plugin:"));
    assert!(payload["source_revision"].as_str().is_some());

    let manifest = parse_toml_file(&env.reality_manifest_path("work"));
    let sources = manifest["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0]["kind"].as_str(), Some("plugin"));
    assert_eq!(
        sources[0]["path"].as_str(),
        Some(bundle.canonicalize().unwrap().to_str().unwrap())
    );
    assert_eq!(manifest["skills"][0]["name"].as_str(), Some("demo-skill"));
    assert_eq!(manifest["rules"].as_array().unwrap().len(), 2);
    assert_eq!(manifest["subagents"][0]["name"].as_str(), Some("reviewer"));

    // All built-in target layouts are projected.
    assert!(is_symlink(&ws.join(".agents/skills/demo-skill")));
    assert!(is_symlink(&ws.join(".claude/skills/demo-skill")));
    assert!(is_symlink(&ws.join(".agents/rules/team-style.md")));
    assert!(is_symlink(&ws.join(".agents/rules/pstack-models.md")));
    assert!(is_symlink(&ws.join(".claude/rules/pstack-models.md")));
    assert!(is_symlink(&ws.join(".agents/agents/reviewer.md")));
    assert!(is_symlink(&ws.join(".claude/agents/reviewer.md")));
    assert!(is_symlink(&ws.join(".gemini/agents/reviewer.md")));
    assert!(is_symlink(&ws.join(".deepseek/agents/reviewer.md")));
    assert!(is_symlink(&ws.join(".cursor/agents/reviewer.md")));
    let codex_agent = ws.join(".codex/agents/reviewer.toml");
    assert!(codex_agent.is_file());
    let codex_text = fs::read_to_string(&codex_agent).unwrap();
    assert!(codex_text.contains("name = \"reviewer\""));
    assert!(codex_text.contains("developer_instructions"));
    let override_text = fs::read_to_string(ws.join("AGENTS.override.md")).unwrap();
    assert!(override_text.contains("Plugin rule body."));
    assert!(override_text.contains("Use the right model."));

    // Status, plugin list, packages, and doctor expose plugin sources/components.
    let status = workspace_status(&env, &ws);
    assert_eq!(status["sources"][0]["kind"], "plugin");
    assert_eq!(status["sources"][0]["plugin_name"], "local-plugin");
    assert_eq!(status["sources"][0]["component_counts"]["total"], 3);
    assert!(status["subagents"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["name"] == "reviewer" && s["source_kind"] == "source"));

    let list = env
        .rlt()
        .args(["plugin", "list", "--reality", "work", "--json"])
        .assert()
        .success();
    let plugins: Value = parse_json(&list.get_output().stdout);
    assert_eq!(plugins.as_array().unwrap().len(), 1);
    assert_eq!(plugins[0]["name"], "local-plugin");
    assert_eq!(plugins[0]["skills"], serde_json::json!(["demo-skill"]));
    assert_eq!(plugins[0]["rules"], serde_json::json!(["team-style"]));
    assert_eq!(plugins[0]["subagents"], serde_json::json!(["reviewer"]));
    assert_eq!(plugins[0]["component_counts"]["total"], 3);

    let packages_out = env
        .rlt()
        .args(["packages", "--reality", "work", "--json"])
        .assert()
        .success();
    let packages: Value = parse_json(&packages_out.get_output().stdout);
    let external: Vec<&Value> = packages
        .as_array()
        .unwrap()
        .iter()
        .filter(|pkg| pkg["lifecycle"] == "external")
        .collect();
    assert_eq!(external.len(), 3);
    assert!(external.iter().all(|pkg| pkg["source_kind"] == "plugin"));
    assert!(external
        .iter()
        .all(|pkg| pkg["provenance"]["kind"] == "plugin"));
    assert!(external.iter().any(|pkg| pkg["content_type"] == "subagent"
        && pkg["name"] == "reviewer"
        && pkg["target_paths"]
            .as_array()
            .unwrap()
            .iter()
            .any(|path| path == ".codex/agents/reviewer.toml")));

    env.rlt().args(["doctor"]).assert().success();

    // Removal reconciles only plugin content; manual exact-name rule stays projected/untouched.
    let remove = env
        .rlt()
        .args([
            "plugin",
            "remove",
            "local-plugin",
            "--reality",
            "work",
            "--json",
        ])
        .assert()
        .success();
    let removed: Value = parse_json(&remove.get_output().stdout);
    assert_eq!(removed["removed"], "local-plugin");
    assert_eq!(
        removed["removed_components"]["skills"],
        serde_json::json!(["demo-skill"])
    );
    assert_eq!(
        removed["removed_components"]["rules"],
        serde_json::json!(["team-style"])
    );
    assert_eq!(
        removed["removed_components"]["subagents"],
        serde_json::json!(["reviewer"])
    );
    assert!(!ws.join(".agents/skills/demo-skill").exists());
    assert!(!ws.join(".agents/rules/team-style.md").exists());
    assert!(!ws.join(".agents/agents/reviewer.md").exists());
    assert!(!ws.join(".codex/agents/reviewer.toml").exists());
    assert!(is_symlink(&ws.join(".agents/rules/pstack-models.md")));
    assert!(is_symlink(&ws.join(".claude/rules/pstack-models.md")));
    assert_eq!(
        fs::read_to_string(
            env.data_home
                .join("reality/realities/work/rules/pstack-models.md")
        )
        .unwrap(),
        "# Pstack Models\n\nUse the right model.\n"
    );
    let manifest_after = parse_toml_file(&env.reality_manifest_path("work"));
    assert!(manifest_after
        .get("sources")
        .and_then(|v| v.as_array())
        .map(|a| a.is_empty())
        .unwrap_or(true));
    assert_eq!(manifest_after["rules"].as_array().unwrap().len(), 1);
    assert_eq!(
        manifest_after["rules"][0]["slug"].as_str(),
        Some("pstack-models")
    );
    assert!(env
        .data_home
        .join("reality/sources/registry.json")
        .is_file());
    env.assert_git_clean(&ws);
}

fn make_pstack_repo(
    env: &TestEnv,
) -> (
    std::path::PathBuf,
    std::path::PathBuf,
    PstackFixture,
    String,
) {
    let remotes = env.workspaces_root.join("_remotes");
    let repo = remotes.join("acme").join("cursor-plugins");
    init_git_repo(env, &repo);
    let fixture = write_pstack_plugin(&repo.join("pstack"));
    let commit = commit_all(env, &repo, "pstack v1");
    (remotes, repo, fixture, commit)
}

fn add_manual_pstack_rules(env: &TestEnv, reality: &str) {
    let models = write_rule(
        &env.home.join("pstack-models.md"),
        "# Pstack Models\n\nUse the right model for each role.\n",
    );
    env.rlt()
        .args(["rule", "add"])
        .arg(&models)
        .args(["--name", "pstack-models", "--reality", reality])
        .assert()
        .success();
    let adapters = write_rule(
        &env.home.join("pstack-target-adapters.md"),
        "# Pstack Target Adapters\n\nUse native target layouts.\n",
    );
    env.rlt()
        .args(["rule", "add"])
        .arg(&adapters)
        .args(["--name", "pstack-target-adapters", "--reality", reality])
        .assert()
        .success();
}

#[test]
fn pstack_plugin_installs_all_components_projects_every_target_and_exposes_inventory() {
    let env = TestEnv::new();
    let (remotes, repo, fixture, c1) = make_pstack_repo(&env);
    assert_eq!(fixture.skills.len(), PSTACK_SKILL_COUNT);
    let base_url = format!("file://{}", remotes.display());

    env.rlt().args(["create", "pstack"]).assert().success();
    let ws = env.create_git_workspace("ws-pstack-full");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "pstack"])
        .assert()
        .success();
    add_manual_pstack_rules(&env, "pstack");

    let add = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "plugin",
            "add",
            "acme/cursor-plugins",
            "--subpath",
            "pstack",
            "--reality",
            "pstack",
            "--json",
        ])
        .output()
        .expect("plugin add pstack");
    assert!(
        add.status.success(),
        "pstack plugin add failed: {}",
        String::from_utf8_lossy(&add.stderr)
    );
    let payload: Value = serde_json::from_slice(&add.stdout).expect("plugin add json");
    assert_eq!(payload["reality"], "pstack");
    assert_eq!(payload["plugin_name"], "pstack");
    assert_eq!(payload["source_kind"], "plugin");
    assert_eq!(payload["lifecycle"], "external");
    assert_eq!(payload["commit"], c1);
    assert_eq!(payload["source_revision"], c1);
    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["skills"], serde_json::json!(fixture.skills));
    assert_eq!(payload["rules"], serde_json::json!(fixture.rules));
    assert_eq!(payload["subagents"], serde_json::json!(fixture.agents));
    assert_eq!(payload["component_counts"]["skills"], 60);
    assert_eq!(payload["component_counts"]["rules"], 1);
    assert_eq!(payload["component_counts"]["subagents"], 2);
    assert_eq!(payload["component_counts"]["total"], 63);
    assert!(payload["source_id"]
        .as_str()
        .unwrap()
        .starts_with("plugin:git:"));
    assert!(payload["source_id"].as_str().unwrap().contains("//pstack"));
    assert_eq!(payload["refreshed_workspaces"], 1);

    let manifest = parse_toml_file(&env.reality_manifest_path("pstack"));
    let sources = manifest["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0]["kind"].as_str(), Some("plugin"));
    assert_eq!(
        sources[0]["url"].as_str(),
        Some(format!("file://{}", repo.display()).as_str())
    );
    assert_eq!(sources[0]["subpath"].as_str(), Some("pstack"));
    let source_id = sources[0]["id"].as_str().unwrap();
    assert_eq!(payload["source_id"].as_str(), Some(source_id));
    assert_eq!(manifest["skills"].as_array().unwrap().len(), 60);
    assert_eq!(manifest["rules"].as_array().unwrap().len(), 3);
    assert_eq!(manifest["subagents"].as_array().unwrap().len(), 2);
    for entry in manifest["subagents"].as_array().unwrap() {
        assert_eq!(entry["source"]["kind"].as_str(), Some("source"));
        assert_eq!(entry["source"]["source"].as_str(), Some(source_id));
        assert_eq!(entry["source"]["revision"].as_str(), Some(c1.as_str()));
    }

    // Full pstack component projections across all built-in targets.
    for skill in &fixture.skills {
        assert!(
            is_symlink(&ws.join(".agents/skills").join(skill)),
            "{skill}"
        );
        assert!(
            is_symlink(&ws.join(".claude/skills").join(skill)),
            "{skill}"
        );
        assert!(
            fs::read_to_string(ws.join(".agents/skills").join(skill).join("SKILL.md"))
                .unwrap()
                .contains(&format!("# {skill}"))
        );
    }
    let rule_paths = [
        ".agents/rules/pstack-review.md",
        ".claude/rules/pstack-review.md",
        ".agents/rules/pstack-models.md",
        ".claude/rules/pstack-models.md",
        ".agents/rules/pstack-target-adapters.md",
        ".claude/rules/pstack-target-adapters.md",
    ];
    for rel in rule_paths {
        assert!(is_symlink(&ws.join(rel)), "expected rule symlink {rel}");
    }
    assert!(!ws.join(".agents/rules/rlt-pstack-models.md").exists());
    assert!(!ws.join(".claude/rules/rlt-pstack-models.md").exists());

    for agent in &fixture.agents {
        for rel in [
            format!(".agents/agents/{agent}.md"),
            format!(".claude/agents/{agent}.md"),
            format!(".gemini/agents/{agent}.md"),
            format!(".deepseek/agents/{agent}.md"),
            format!(".cursor/agents/{agent}.md"),
        ] {
            assert!(
                is_symlink(&ws.join(&rel)),
                "expected subagent symlink {rel}"
            );
            let text = fs::read_to_string(ws.join(&rel)).unwrap();
            assert!(text.contains(&format!("name: {agent}")));
            assert!(!text.contains("is_background"));
            assert!(!text.contains("model:"));
            assert!(!text.contains("readonly"));
            assert!(!text.contains("tools:"));
        }
        let toml_path = ws.join(format!(".codex/agents/{agent}.toml"));
        assert!(toml_path.is_file(), "missing codex subagent {agent}");
        assert!(!is_symlink(&toml_path));
        let toml_text = fs::read_to_string(&toml_path).unwrap();
        assert!(toml_text.starts_with("# Generated by rlt (managed codex subagent)"));
        let parsed: toml::Value = toml::from_str(&toml_text).expect("valid codex agent toml");
        assert_eq!(parsed["name"].as_str(), Some(agent.as_str()));
        assert!(parsed["description"].as_str().is_some());
        assert!(parsed["developer_instructions"].as_str().is_some());
        assert!(parsed.get("model").is_none());
        assert!(parsed.get("is_background").is_none());
    }
    let poteto = fs::read_to_string(ws.join(".claude/agents/poteto-agent.md")).unwrap();
    assert!(poteto.contains("Pstack poteto orchestrator agent"));
    assert!(poteto.contains("Coordinate pstack workflows end to end."));
    let comment = fs::read_to_string(ws.join(".cursor/agents/comment-sicko.md")).unwrap();
    assert!(comment.contains("Reviews code comments for quality"));
    assert!(comment.contains("Inspect comments carefully."));

    let override_text = fs::read_to_string(ws.join("AGENTS.override.md")).unwrap();
    for needle in [
        "Review every pstack change carefully.",
        "Use the right model for each role.",
        "Use native target layouts.",
    ] {
        assert!(override_text.contains(needle), "override missing {needle}");
    }
    let exclude = env.read_git_exclude(&ws);
    for rel in [
        "/.claude/agents/poteto-agent.md",
        "/.cursor/agents/comment-sicko.md",
        "/.codex/agents/poteto-agent.toml",
        "/.agents/rules/pstack-models.md",
        "/.agents/skills/pstack-skill-01",
    ] {
        assert!(exclude.contains(rel), "exclude missing {rel}: {exclude}");
    }
    env.assert_git_clean(&ws);

    let status = workspace_status(&env, &ws);
    assert_eq!(status["sources"].as_array().unwrap().len(), 1);
    assert_eq!(status["sources"][0]["kind"], "plugin");
    assert_eq!(status["sources"][0]["plugin_name"], "pstack");
    assert_eq!(status["sources"][0]["subpath"], "pstack");
    assert_eq!(status["sources"][0]["revision"], c1);
    assert_eq!(status["sources"][0]["status"], "ok");
    assert_eq!(status["sources"][0]["component_counts"]["skills"], 60);
    assert_eq!(status["sources"][0]["component_counts"]["rules"], 1);
    assert_eq!(status["sources"][0]["component_counts"]["subagents"], 2);
    assert_eq!(status["sources"][0]["component_counts"]["total"], 63);
    assert_eq!(status["sources"][0]["skills"].as_array().unwrap().len(), 60);
    assert_eq!(
        status["sources"][0]["rules"],
        serde_json::json!(["pstack-review"])
    );
    assert_eq!(
        status["sources"][0]["subagents"],
        serde_json::json!(["comment-sicko", "poteto-agent"])
    );
    assert!(status["warnings"].as_array().unwrap().is_empty());
    assert_eq!(status["subagents"].as_array().unwrap().len(), 2);
    let poteto_status = status["subagents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "poteto-agent")
        .unwrap();
    assert_eq!(poteto_status["source_kind"], "source");
    let target_paths: Vec<&str> = poteto_status["target_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for rel in [
        ".agents/agents/poteto-agent.md",
        ".claude/agents/poteto-agent.md",
        ".codex/agents/poteto-agent.toml",
        ".gemini/agents/poteto-agent.md",
        ".deepseek/agents/poteto-agent.md",
        ".cursor/agents/poteto-agent.md",
    ] {
        assert!(target_paths.contains(&rel), "missing target path {rel}");
    }
    let projected: Vec<&str> = status["projected_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for rel in [
        ".codex/agents/poteto-agent.toml",
        ".claude/rules/pstack-models.md",
        ".agents/rules/pstack-review.md",
        ".cursor/agents/comment-sicko.md",
    ] {
        assert!(projected.contains(&rel), "missing projected path {rel}");
    }

    let plugin_list = env
        .rlt()
        .args(["plugin", "list", "--reality", "pstack", "--json"])
        .assert()
        .success();
    let plugins = parse_json(&plugin_list.get_output().stdout);
    assert_eq!(plugins.as_array().unwrap().len(), 1);
    assert_eq!(plugins[0]["name"], "pstack");
    assert_eq!(plugins[0]["kind"], "plugin");
    assert_eq!(plugins[0]["source_id"], source_id);
    assert_eq!(plugins[0]["skills"].as_array().unwrap().len(), 60);
    assert_eq!(
        plugins[0]["components"]["skills"].as_array().unwrap().len(),
        60
    );
    assert_eq!(plugins[0]["component_counts"]["total"], 63);
    env.rlt()
        .args(["plugin", "list", "--reality", "pstack"])
        .assert()
        .success()
        .stdout(predicates::str::contains("pstack"))
        .stdout(predicates::str::contains("60 skills, 1 rules, 2 subagents"));

    let packages_out = env
        .rlt()
        .args(["packages", "--reality", "pstack", "--json"])
        .assert()
        .success();
    let packages = parse_json(&packages_out.get_output().stdout);
    let packages = packages.as_array().unwrap();
    assert_eq!(packages.len(), 65);
    let external: Vec<&Value> = packages
        .iter()
        .filter(|pkg| pkg["lifecycle"] == "external")
        .collect();
    assert_eq!(external.len(), 63);
    assert!(external.iter().all(|pkg| pkg["source_kind"] == "plugin"));
    assert!(external
        .iter()
        .all(|pkg| pkg["provenance"]["kind"] == "plugin"));
    assert!(external.iter().all(|pkg| pkg["source_id"] == source_id));
    assert_eq!(
        packages
            .iter()
            .filter(|pkg| pkg["content_type"] == "subagent")
            .count(),
        2
    );
    let poteto_pkg = packages
        .iter()
        .find(|pkg| pkg["content_type"] == "subagent" && pkg["name"] == "poteto-agent")
        .unwrap();
    assert_eq!(poteto_pkg["source_kind"], "plugin");
    assert_eq!(poteto_pkg["provenance"]["kind"], "plugin");
    assert_eq!(poteto_pkg["plugin_name"], "pstack");
    let poteto_targets: Vec<&str> = poteto_pkg["target_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for rel in [
        ".agents/agents/poteto-agent.md",
        ".claude/agents/poteto-agent.md",
        ".codex/agents/poteto-agent.toml",
        ".gemini/agents/poteto-agent.md",
        ".deepseek/agents/poteto-agent.md",
        ".cursor/agents/poteto-agent.md",
    ] {
        assert!(poteto_targets.contains(&rel), "package missing {rel}");
    }
    let manual_rule_package = packages
        .iter()
        .find(|pkg| pkg["content_type"] == "rule" && pkg["name"] == "pstack-models")
        .unwrap();
    assert_eq!(manual_rule_package["lifecycle"], "manual");
    assert_eq!(manual_rule_package["source_kind"], "manual");
    let plugin_rule_package = packages
        .iter()
        .find(|pkg| pkg["content_type"] == "rule" && pkg["name"] == "pstack-review")
        .unwrap();
    assert_eq!(plugin_rule_package["source_kind"], "plugin");
    let rule_targets: Vec<&str> = plugin_rule_package["target_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(rule_targets.contains(&".agents/rules/pstack-review.md"));
    assert!(rule_targets.contains(&".claude/rules/pstack-review.md"));
    let skill_pkg = packages
        .iter()
        .find(|pkg| pkg["content_type"] == "skill" && pkg["name"] == "pstack-skill-01")
        .unwrap();
    assert_eq!(skill_pkg["source_kind"], "plugin");
    let skill_targets: Vec<&str> = skill_pkg["target_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(skill_targets.contains(&".agents/skills/pstack-skill-01"));
    assert!(skill_targets.contains(&".claude/skills/pstack-skill-01"));

    let doctor = env.rlt().args(["doctor", "--json"]).assert().success();
    let doctor_json = parse_json(&doctor.get_output().stdout);
    assert_eq!(doctor_json["healthy"], true);
    assert_eq!(doctor_json["summary"]["errors"], 0);
    let findings = doctor_json["findings"].as_array().unwrap();
    assert!(findings
        .iter()
        .any(|f| f["code"] == "source_snapshot_ok" && f["status"] == "ok"));
    assert!(findings.iter().any(|f| f["code"] == "subagent_source_ok"
        && f["message"].as_str().unwrap().contains("poteto-agent")));
    assert!(findings.iter().any(|f| f["code"] == "rule_source_ok"
        && f["message"].as_str().unwrap().contains("pstack-review")));
    let ok_skills = findings
        .iter()
        .filter(|f| f["code"] == "skill_source_ok")
        .count();
    assert!(ok_skills >= 60);
}

#[test]
fn pstack_plugin_shared_refresh_updates_adds_removes_components_and_handles_offline() {
    let env = TestEnv::new();
    let (remotes, repo, _fixture, c1) = make_pstack_repo(&env);
    let base_url = format!("file://{}", remotes.display());

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    let ws_alpha = env.create_git_workspace("ws-pstack-alpha");
    let ws_beta = env.create_git_workspace("ws-pstack-beta");
    env.rlt()
        .current_dir(&ws_alpha)
        .args(["shift", "alpha"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws_beta)
        .args(["shift", "beta"])
        .assert()
        .success();
    add_manual_pstack_rules(&env, "alpha");
    add_manual_pstack_rules(&env, "beta");

    for reality in ["alpha", "beta"] {
        let out = env
            .rlt()
            .env("RLT_GIT_BASE_URL", &base_url)
            .args([
                "plugin",
                "add",
                "acme/cursor-plugins",
                "--subpath",
                "pstack",
                "--reality",
                reality,
                "--json",
            ])
            .output()
            .expect("add pstack plugin");
        assert!(
            out.status.success(),
            "plugin add {reality}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let payload: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(payload["commit"], c1);
        assert_eq!(payload["component_counts"]["total"], 63);
    }
    let alpha_manifest_v1 = parse_toml_file(&env.reality_manifest_path("alpha"));
    let beta_manifest_v1 = parse_toml_file(&env.reality_manifest_path("beta"));
    let alpha_source_id = alpha_manifest_v1["sources"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        alpha_source_id,
        beta_manifest_v1["sources"][0]["id"].as_str().unwrap()
    );
    let manual_before = fs::read_to_string(
        env.data_home
            .join("reality/realities/alpha/rules/pstack-models.md"),
    )
    .unwrap();
    let manual_link_before =
        fs::read_link(ws_alpha.join(".agents/rules/pstack-models.md")).unwrap();

    // Advance the plugin upstream: update content, remove one component, add new ones.
    let pstack = repo.join("pstack");
    write_text_file(
        &pstack.join("skills/pstack-skill-01/SKILL.md"),
        "---\nname: pstack-skill-01\ndescription: Pstack skill 01 v2\n---\n\n# pstack-skill-01\n\nPstack workflow 01 v2.\n",
    );
    fs::remove_dir_all(pstack.join("skills/pstack-skill-60")).unwrap();
    write_text_file(
        &pstack.join("skills/pstack-skill-61/SKILL.md"),
        "---\nname: pstack-skill-61\ndescription: Pstack skill 61\n---\n\n# pstack-skill-61\n\nPstack workflow 61.\n",
    );
    fs::remove_file(pstack.join("agents/comment-sicko.md")).unwrap();
    write_text_file(
        &pstack.join("agents/triage-agent.md"),
        "---\nname: triage-agent\ndescription: Triage incoming issues\nmodel: cursor-fast\nis_background: false\n---\n\n# Triage Agent\n\nTriage issues quickly.\n",
    );
    write_text_file(
        &pstack.join("agents/poteto-agent.md"),
        "---\nname: poteto-agent\ndescription: Pstack poteto orchestrator v2\nmodel: claude-sonnet-4-5\nis_background: true\n---\n\n# Poteto Agent\n\nCoordinate pstack workflows v2.\n",
    );
    write_text_file(
        &pstack.join("rules/pstack-review.md"),
        "# Pstack Review v2\n\nReview v2 changes carefully.\n",
    );
    write_text_file(
        &pstack.join("rules/pstack-extra.md"),
        "# Pstack Extra\n\nExtra plugin rule v2.\n",
    );
    let c2 = commit_all(&env, &repo, "pstack v2");

    let shift_out = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&ws_alpha)
        .args(["shift", "alpha", "--json"])
        .output()
        .expect("shift alpha");
    assert!(
        shift_out.status.success(),
        "pstack shift failed: {}",
        String::from_utf8_lossy(&shift_out.stderr)
    );
    let shift_json: Value = serde_json::from_slice(&shift_out.stdout).unwrap();
    assert_eq!(shift_json["warnings"].as_array().unwrap().len(), 0);
    assert_eq!(shift_json["sources"][0]["kind"], "plugin");
    assert_eq!(shift_json["sources"][0]["status"], "ok");
    assert_eq!(shift_json["sources"][0]["revision"], c2);
    // Plugin Source declarations are shared; both Realities reconcile to c2 below.

    for (reality, ws) in [("alpha", &ws_alpha), ("beta", &ws_beta)] {
        let manifest = parse_toml_file(&env.reality_manifest_path(reality));
        assert_eq!(
            manifest["sources"][0]["id"].as_str(),
            Some(alpha_source_id.as_str())
        );
        assert_eq!(manifest["sources"][0]["kind"].as_str(), Some("plugin"));
        let skills = manifest["skills"].as_array().unwrap();
        assert_eq!(skills.len(), 60, "{reality} skills");
        for skill in skills {
            assert_eq!(
                skill["source"]["revision"].as_str(),
                Some(c2.as_str()),
                "{reality} skill revision"
            );
        }
        assert!(!skills
            .iter()
            .any(|skill| skill["name"].as_str() == Some("pstack-skill-60")));
        assert!(skills
            .iter()
            .any(|skill| skill["name"].as_str() == Some("pstack-skill-61")));
        let rules = manifest["rules"].as_array().unwrap();
        assert_eq!(rules.len(), 4, "{reality} rules");
        assert_eq!(
            rules
                .iter()
                .filter(|rule| rule["source"]["kind"].as_str() == Some("source"))
                .count(),
            2
        );
        assert_eq!(
            rules
                .iter()
                .filter(|rule| rule["source"]["kind"].as_str() == Some("manual"))
                .count(),
            2
        );
        let subagents = manifest["subagents"].as_array().unwrap();
        assert_eq!(subagents.len(), 2);
        assert!(!subagents
            .iter()
            .any(|subagent| subagent["name"].as_str() == Some("comment-sicko")));
        assert!(subagents
            .iter()
            .any(|subagent| subagent["name"].as_str() == Some("triage-agent")));
        let poteto = subagents
            .iter()
            .find(|subagent| subagent["name"].as_str() == Some("poteto-agent"))
            .unwrap();
        assert_eq!(
            poteto["description"].as_str(),
            Some("Pstack poteto orchestrator v2")
        );
        assert_eq!(poteto["source"]["revision"].as_str(), Some(c2.as_str()));

        assert!(
            fs::read_to_string(ws.join(".agents/skills/pstack-skill-01/SKILL.md"))
                .unwrap()
                .contains("Pstack workflow 01 v2.")
        );
        assert!(!ws.join(".agents/skills/pstack-skill-60").exists());
        assert!(is_symlink(&ws.join(".agents/skills/pstack-skill-61")));
        assert!(is_symlink(&ws.join(".claude/skills/pstack-skill-61")));
        assert!(is_symlink(&ws.join(".agents/rules/pstack-review.md")));
        assert!(
            fs::read_to_string(ws.join(".agents/rules/pstack-review.md"))
                .unwrap()
                .contains("Review v2 changes carefully.")
        );
        assert!(is_symlink(&ws.join(".agents/rules/pstack-extra.md")));
        assert!(is_symlink(&ws.join(".claude/rules/pstack-extra.md")));
        assert!(!ws.join(".agents/agents/comment-sicko.md").exists());
        assert!(!ws.join(".claude/agents/comment-sicko.md").exists());
        assert!(!ws.join(".codex/agents/comment-sicko.toml").exists());
        for rel in [
            ".agents/agents/triage-agent.md",
            ".claude/agents/triage-agent.md",
            ".gemini/agents/triage-agent.md",
            ".deepseek/agents/triage-agent.md",
            ".cursor/agents/triage-agent.md",
        ] {
            assert!(is_symlink(&ws.join(rel)), "{reality} missing {rel}");
        }
        let triage_toml = fs::read_to_string(ws.join(".codex/agents/triage-agent.toml")).unwrap();
        assert!(triage_toml.contains("Triage incoming issues"));
        assert!(triage_toml.contains("Triage issues quickly."));
        assert!(!triage_toml.contains("cursor-fast"));
        let poteto_text = fs::read_to_string(ws.join(".cursor/agents/poteto-agent.md")).unwrap();
        assert!(poteto_text.contains("Pstack poteto orchestrator v2"));
        assert!(poteto_text.contains("Coordinate pstack workflows v2."));
        let override_text = fs::read_to_string(ws.join("AGENTS.override.md")).unwrap();
        assert!(override_text.contains("Review v2 changes carefully."));
        assert!(override_text.contains("Extra plugin rule v2."));
        assert!(override_text.contains("Use the right model for each role."));
        // Manual exact-name rules remain manual and untouched.
        assert!(is_symlink(&ws.join(".agents/rules/pstack-models.md")));
        assert!(is_symlink(&ws.join(".claude/rules/pstack-models.md")));
        assert!(is_symlink(
            &ws.join(".agents/rules/pstack-target-adapters.md")
        ));
        assert_eq!(
            fs::read_to_string(ws.join(".agents/rules/pstack-models.md")).unwrap(),
            manual_before
        );
        assert_eq!(
            fs::read_to_string(env.data_home.join(format!(
                "reality/realities/{reality}/rules/pstack-models.md"
            )))
            .unwrap(),
            manual_before
        );
        env.assert_git_clean(ws);
    }
    assert_eq!(
        fs::read_link(ws_alpha.join(".agents/rules/pstack-models.md")).unwrap(),
        manual_link_before
    );

    // Already-latest shift leaves manifests, store snapshots, and other workspaces untouched.
    let alpha_manifest_before = fs::read(env.reality_manifest_path("alpha")).unwrap();
    let beta_manifest_before = fs::read(env.reality_manifest_path("beta")).unwrap();
    let store_before = snapshot_tree(&env.data_home.join("reality/store"));
    let beta_ws_before = snapshot_tree(&ws_beta);
    let again = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&ws_alpha)
        .args(["shift", "alpha", "--json"])
        .output()
        .expect("second shift");
    assert!(
        again.status.success(),
        "second shift failed: {}",
        String::from_utf8_lossy(&again.stderr)
    );
    let again_json: Value = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(again_json["warnings"].as_array().unwrap().len(), 0);
    assert_eq!(
        fs::read(env.reality_manifest_path("alpha")).unwrap(),
        alpha_manifest_before
    );
    assert_eq!(
        fs::read(env.reality_manifest_path("beta")).unwrap(),
        beta_manifest_before
    );
    assert_eq!(
        snapshot_tree(&env.data_home.join("reality/store")),
        store_before
    );
    assert_eq!(snapshot_tree(&ws_beta), beta_ws_before);

    // Offline cached latest fallback.
    fs::remove_dir_all(&repo).unwrap();
    let offline = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&ws_alpha)
        .args(["shift", "alpha", "--json"])
        .output()
        .expect("offline shift");
    assert!(
        offline.status.success(),
        "offline shift failed: {}",
        String::from_utf8_lossy(&offline.stderr)
    );
    let offline_json: Value = serde_json::from_slice(&offline.stdout).unwrap();
    assert_eq!(offline_json["warnings"].as_array().unwrap().len(), 1);
    assert!(offline_json["warnings"][0]
        .as_str()
        .unwrap()
        .contains("upstream unavailable"));
    assert_eq!(offline_json["sources"][0]["kind"], "plugin");
    assert_eq!(offline_json["sources"][0]["status"], "offline-fallback");
    assert_eq!(offline_json["sources"][0]["revision"], c2);
    assert!(
        fs::read_to_string(ws_alpha.join(".agents/skills/pstack-skill-01/SKILL.md"))
            .unwrap()
            .contains("Pstack workflow 01 v2.")
    );
    assert!(
        fs::read_to_string(ws_beta.join(".agents/agents/poteto-agent.md"))
            .unwrap()
            .contains("Coordinate pstack workflows v2.")
    );
    let status = workspace_status(&env, &ws_alpha);
    assert_eq!(status["sources"][0]["status"], "offline-fallback");
    assert!(status["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains("upstream unavailable")));
    let doctor = env.rlt().args(["doctor", "--json"]).assert().success();
    let doctor_json = parse_json(&doctor.get_output().stdout);
    assert_eq!(doctor_json["healthy"], true);
    assert!(doctor_json["summary"]["warnings"].as_u64().unwrap() >= 1);
    assert!(doctor_json["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["code"] == "source_offline_cache" && f["status"] == "warning"));
    let list = env
        .rlt()
        .args(["plugin", "list", "--reality", "alpha", "--json"])
        .assert()
        .success();
    let list_json = parse_json(&list.get_output().stdout);
    assert_eq!(list_json[0]["status"], "offline-fallback");
    assert!(list_json[0]["warning"]
        .as_str()
        .unwrap()
        .contains("upstream unavailable"));
    let packages = common::parse_json(
        &env.rlt()
            .args(["packages", "--reality", "alpha", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    let skill_pkg = packages
        .as_array()
        .unwrap()
        .iter()
        .find(|pkg| pkg["content_type"] == "skill" && pkg["name"] == "pstack-skill-01")
        .unwrap();
    assert_eq!(skill_pkg["source_kind"], "plugin");
    assert_eq!(skill_pkg["source_status"], "offline-fallback");
    assert!(skill_pkg["source_warning"]
        .as_str()
        .unwrap()
        .contains("upstream unavailable"));

    // No cached snapshot: fail cleanly without mutating manifests, bindings, store, or workspaces.
    let alpha_manifest_before = fs::read(env.reality_manifest_path("alpha")).unwrap();
    let beta_manifest_before = fs::read(env.reality_manifest_path("beta")).unwrap();
    let bindings_path = env.data_home.join("reality/bindings.toml");
    let bindings_before = fs::read(&bindings_path).unwrap_or_default();
    let alpha_ws_before = snapshot_tree(&ws_alpha);
    let beta_ws_before = snapshot_tree(&ws_beta);
    fs::remove_dir_all(env.data_home.join("reality/store")).unwrap();
    fs::remove_dir_all(env.data_home.join("reality/sources")).unwrap();
    let data_tree_before = snapshot_tree(&env.data_home);
    let failed = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&ws_alpha)
        .args(["shift", "alpha", "--json"])
        .output()
        .expect("no-cache shift");
    assert!(!failed.status.success(), "no-cache shift must fail");
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(
        stderr.contains("no cached snapshot") && stderr.contains("offline"),
        "stderr: {stderr}"
    );
    assert_eq!(
        fs::read(env.reality_manifest_path("alpha")).unwrap(),
        alpha_manifest_before
    );
    assert_eq!(
        fs::read(env.reality_manifest_path("beta")).unwrap(),
        beta_manifest_before
    );
    assert_eq!(
        fs::read(&bindings_path).unwrap_or_default(),
        bindings_before
    );
    assert_eq!(snapshot_tree(&ws_alpha), alpha_ws_before);
    assert_eq!(snapshot_tree(&ws_beta), beta_ws_before);
    assert_eq!(snapshot_tree(&env.data_home), data_tree_before);
}

#[test]
fn plugin_add_propagates_newer_shared_snapshot_to_existing_realities() {
    let env = TestEnv::new();
    let bundle = env.workspaces_root.join("fixtures/propagate-plugin");
    write_skill(
        &bundle.join("skills/prop-skill"),
        "prop-skill",
        "Propagated skill v1",
        "PROP_PLUGIN=1",
    );
    write_subagent(
        &bundle.join("agents/prop-agent.md"),
        "prop-agent",
        "Propagated agent v1",
        "Propagated agent body v1.",
    );

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    let ws_alpha = env.create_git_workspace("ws-prop-plugin-a");
    let ws_beta = env.create_git_workspace("ws-prop-plugin-b");
    env.rlt()
        .current_dir(&ws_alpha)
        .args(["shift", "alpha"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws_beta)
        .args(["shift", "beta"])
        .assert()
        .success();

    // Beta installs the plugin at v1.
    env.rlt()
        .args(["plugin", "add"])
        .arg(&bundle)
        .args(["--reality", "beta"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(ws_beta.join(".agents/skills/prop-skill/SKILL.md"))
            .unwrap()
            .contains("PROP_PLUGIN=1")
    );

    // Advance the plugin bundle and add the same Plugin Source to alpha. Alpha's fetch
    // must reconcile beta's manifest and bound projection to the newer shared snapshot.
    write_skill(
        &bundle.join("skills/prop-skill"),
        "prop-skill",
        "Propagated skill v2",
        "PROP_PLUGIN=2",
    );
    write_subagent(
        &bundle.join("agents/prop-agent.md"),
        "prop-agent",
        "Propagated agent v2",
        "Propagated agent body v2.",
    );
    let add = env
        .rlt()
        .args(["plugin", "add"])
        .arg(&bundle)
        .args(["--reality", "alpha", "--json"])
        .assert()
        .success();
    let payload: Value = parse_json(&add.get_output().stdout);
    let revision_v2 = payload["source_revision"].as_str().unwrap().to_string();
    assert!(revision_v2.starts_with("sha256:"));

    for ws in [&ws_alpha, &ws_beta] {
        assert!(
            fs::read_to_string(ws.join(".agents/skills/prop-skill/SKILL.md"))
                .unwrap()
                .contains("PROP_PLUGIN=2")
        );
        assert!(fs::read_to_string(ws.join(".agents/agents/prop-agent.md"))
            .unwrap()
            .contains("Propagated agent body v2."));
    }
    let alpha_manifest = parse_toml_file(&env.reality_manifest_path("alpha"));
    let beta_manifest = parse_toml_file(&env.reality_manifest_path("beta"));
    let alpha_skill = &alpha_manifest["skills"][0];
    let beta_skill = &beta_manifest["skills"][0];
    assert_eq!(
        alpha_skill["source"]["revision"].as_str(),
        Some(revision_v2.as_str())
    );
    assert_eq!(
        beta_skill["source"]["revision"].as_str(),
        Some(revision_v2.as_str())
    );
    assert_eq!(
        beta_skill["source"]["content_hash"].as_str(),
        alpha_skill["source"]["content_hash"].as_str()
    );
    assert_eq!(
        beta_manifest["subagents"][0]["source"]["revision"].as_str(),
        Some(revision_v2.as_str())
    );

    // Status and packages on beta report the consistent shared latest revision/hash.
    let status = workspace_status(&env, &ws_beta);
    assert_eq!(status["sources"][0]["status"], "ok");
    assert_eq!(status["sources"][0]["revision"], revision_v2);
    let packages = parse_json(
        &env.rlt()
            .args(["packages", "--reality", "beta", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    let skill_pkg = packages
        .as_array()
        .unwrap()
        .iter()
        .find(|pkg| pkg["content_type"] == "skill")
        .unwrap();
    assert_eq!(
        skill_pkg["source_revision"].as_str(),
        Some(revision_v2.as_str())
    );
    assert_eq!(
        skill_pkg["source_latest_revision"].as_str(),
        Some(revision_v2.as_str())
    );
}

#[test]
fn plugin_update_scopes_refresh_to_named_or_plugin_sources_only() {
    let env = TestEnv::new();
    let bundle = env.workspaces_root.join("fixtures/scoped-plugin");
    write_skill(
        &bundle.join("skills/plugin-skill"),
        "plugin-skill",
        "Plugin skill v1",
        "PLUGIN_SCOPED=1",
    );
    write_subagent(
        &bundle.join("agents/plugin-agent.md"),
        "plugin-agent",
        "Plugin agent v1",
        "Plugin agent body v1.",
    );

    let remotes = env.workspaces_root.join("_remotes");
    let git_repo = remotes.join("acme").join("scoped-git");
    init_git_repo(&env, &git_repo);
    write_skill(
        &git_repo.join("skills/git-skill"),
        "git-skill",
        "Git skill v1",
        "GIT_SCOPED=1",
    );
    let c1 = commit_all(&env, &git_repo, "git v1");
    let base_url = format!("file://{}", remotes.display());

    env.rlt().args(["create", "alpha"]).assert().success();
    let ws = env.create_git_workspace("ws-plugin-update-scope");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "alpha"])
        .assert()
        .success();
    env.rlt()
        .args(["plugin", "add"])
        .arg(&bundle)
        .args(["--reality", "alpha"])
        .assert()
        .success();
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args(["install", "acme/scoped-git", "--reality", "alpha"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(ws.join(".agents/skills/plugin-skill/SKILL.md"))
            .unwrap()
            .contains("PLUGIN_SCOPED=1")
    );
    assert!(
        fs::read_to_string(ws.join(".agents/skills/git-skill/SKILL.md"))
            .unwrap()
            .contains("GIT_SCOPED=1")
    );

    // Advance both upstream sources.
    write_skill(
        &bundle.join("skills/plugin-skill"),
        "plugin-skill",
        "Plugin skill v2",
        "PLUGIN_SCOPED=2",
    );
    write_skill(
        &git_repo.join("skills/git-skill"),
        "git-skill",
        "Git skill v2",
        "GIT_SCOPED=2",
    );
    let c2 = commit_all(&env, &git_repo, "git v2");
    assert_ne!(c1, c2);

    // A named plugin update refreshes only that Plugin Source and reports only it.
    let named = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "plugin",
            "update",
            "scoped-plugin",
            "--reality",
            "alpha",
            "--json",
        ])
        .output()
        .expect("named plugin update");
    assert!(
        named.status.success(),
        "named plugin update failed: {}",
        String::from_utf8_lossy(&named.stderr)
    );
    let report: Value = serde_json::from_slice(&named.stdout).unwrap();
    assert_eq!(report["sources"].as_array().unwrap().len(), 1);
    assert_eq!(report["sources"][0]["kind"], "plugin");
    let item_names: Vec<&str> = report["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert!(item_names.contains(&"plugin-skill"), "{item_names:?}");
    assert!(item_names.contains(&"plugin-agent"), "{item_names:?}");
    assert!(!item_names.contains(&"git-skill"), "{item_names:?}");
    assert_eq!(report["reconciled_realities"], serde_json::json!(["alpha"]));
    assert!(
        fs::read_to_string(ws.join(".agents/skills/plugin-skill/SKILL.md"))
            .unwrap()
            .contains("PLUGIN_SCOPED=2")
    );
    assert!(
        fs::read_to_string(ws.join(".agents/skills/git-skill/SKILL.md"))
            .unwrap()
            .contains("GIT_SCOPED=1"),
        "named plugin update must leave unrelated Git Sources untouched"
    );
    let manifest = parse_toml_file(&env.reality_manifest_path("alpha"));
    let git_entry = manifest["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"].as_str() == Some("git-skill"))
        .unwrap();
    assert_eq!(git_entry["source"]["revision"].as_str(), Some(c1.as_str()));

    // An unnamed plugin update refreshes Plugin Sources only, never unrelated Git Sources.
    write_skill(
        &bundle.join("skills/plugin-skill"),
        "plugin-skill",
        "Plugin skill v3",
        "PLUGIN_SCOPED=3",
    );
    write_skill(
        &git_repo.join("skills/git-skill"),
        "git-skill",
        "Git skill v3",
        "GIT_SCOPED=3",
    );
    let c3 = commit_all(&env, &git_repo, "git v3");
    assert_ne!(c2, c3);
    let unnamed = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args(["plugin", "update", "--reality", "alpha", "--json"])
        .output()
        .expect("plugin update");
    assert!(
        unnamed.status.success(),
        "plugin update failed: {}",
        String::from_utf8_lossy(&unnamed.stderr)
    );
    let report: Value = serde_json::from_slice(&unnamed.stdout).unwrap();
    assert_eq!(report["sources"].as_array().unwrap().len(), 1);
    assert_eq!(report["sources"][0]["kind"], "plugin");
    assert!(report["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["name"] != "git-skill"));
    assert!(
        fs::read_to_string(ws.join(".agents/skills/plugin-skill/SKILL.md"))
            .unwrap()
            .contains("PLUGIN_SCOPED=3")
    );
    assert!(
        fs::read_to_string(ws.join(".agents/skills/git-skill/SKILL.md"))
            .unwrap()
            .contains("GIT_SCOPED=1"),
        "plugin update must not refresh unrelated Git Sources"
    );
    let manifest = parse_toml_file(&env.reality_manifest_path("alpha"));
    let git_entry = manifest["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"].as_str() == Some("git-skill"))
        .unwrap();
    assert_eq!(git_entry["source"]["revision"].as_str(), Some(c1.as_str()));
}

#[test]
fn plugin_refresh_projection_error_rolls_back_and_update_propagates_latest() {
    let env = TestEnv::new();
    let bundle = env.workspaces_root.join("fixtures/rollback-plugin");
    write_skill(
        &bundle.join("skills/rollback-skill"),
        "rollback-skill",
        "Rollback skill v1",
        "ROLLBACK_PLUGIN=1",
    );
    write_subagent(
        &bundle.join("agents/rollback-agent.md"),
        "rollback-agent",
        "Rollback agent v1",
        "Rollback agent body v1.",
    );
    write_rule(
        &bundle.join("rules/rollback-rule.md"),
        "# Rollback Rule\n\nRule v1.\n",
    );

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    let ws_alpha = env.create_git_workspace("ws-plugin-rollback-a");
    let ws_beta = env.create_git_workspace("ws-plugin-rollback-b");
    env.rlt()
        .current_dir(&ws_alpha)
        .args(["shift", "alpha"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws_beta)
        .args(["shift", "beta"])
        .assert()
        .success();
    for reality in ["alpha", "beta"] {
        env.rlt()
            .args(["plugin", "add"])
            .arg(&bundle)
            .args(["--reality", reality])
            .assert()
            .success();
    }
    assert!(
        fs::read_to_string(ws_alpha.join(".agents/skills/rollback-skill/SKILL.md"))
            .unwrap()
            .contains("ROLLBACK_PLUGIN=1")
    );
    let manifest_v1 = parse_toml_file(&env.reality_manifest_path("alpha"));
    let revision_v1 = manifest_v1["sources"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let _ = revision_v1;
    let skill_hash_v1 = manifest_v1["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();

    // Change the local bundle and create a projection obstacle in beta.
    write_skill(
        &bundle.join("skills/rollback-skill"),
        "rollback-skill",
        "Rollback skill v2",
        "ROLLBACK_PLUGIN=2",
    );
    write_subagent(
        &bundle.join("agents/rollback-agent.md"),
        "rollback-agent",
        "Rollback agent v2",
        "Rollback agent body v2.",
    );
    write_rule(
        &bundle.join("rules/rollback-rule.md"),
        "# Rollback Rule v2\n\nRule v2.\n",
    );
    let obstacle = ws_beta.join(".agents");
    fs::remove_dir_all(&obstacle).unwrap();
    fs::write(&obstacle, "projection obstacle\n").unwrap();

    let alpha_manifest_before = fs::read(env.reality_manifest_path("alpha")).unwrap();
    let beta_manifest_before = fs::read(env.reality_manifest_path("beta")).unwrap();
    let alpha_ws_before = snapshot_tree(&ws_alpha);
    let beta_ws_before = snapshot_tree(&ws_beta);
    let data_before = snapshot_tree(&env.data_home);
    let failed = env
        .rlt()
        .current_dir(&ws_alpha)
        .args(["shift", "alpha", "--json"])
        .output()
        .expect("shift with projection error");
    assert!(!failed.status.success(), "projection error must fail shift");
    assert!(!String::from_utf8_lossy(&failed.stderr).trim().is_empty());
    assert_eq!(
        fs::read(env.reality_manifest_path("alpha")).unwrap(),
        alpha_manifest_before
    );
    assert_eq!(
        fs::read(env.reality_manifest_path("beta")).unwrap(),
        beta_manifest_before
    );
    assert_eq!(snapshot_tree(&ws_alpha), alpha_ws_before);
    assert_eq!(snapshot_tree(&ws_beta), beta_ws_before);
    assert_eq!(snapshot_tree(&env.data_home), data_before);

    // Remove the obstacle; the same refresh succeeds for both Realities.
    fs::remove_file(&obstacle).unwrap();
    env.rlt()
        .current_dir(&ws_alpha)
        .args(["shift", "alpha"])
        .assert()
        .success();
    for ws in [&ws_alpha, &ws_beta] {
        assert!(
            fs::read_to_string(ws.join(".agents/skills/rollback-skill/SKILL.md"))
                .unwrap()
                .contains("ROLLBACK_PLUGIN=2")
        );
        assert!(
            fs::read_to_string(ws.join(".agents/agents/rollback-agent.md"))
                .unwrap()
                .contains("Rollback agent body v2.")
        );
        assert!(
            fs::read_to_string(ws.join(".agents/rules/rollback-rule.md"))
                .unwrap()
                .contains("Rule v2.")
        );
    }
    let manifest_v2 = parse_toml_file(&env.reality_manifest_path("alpha"));
    let skill_hash_v2 = manifest_v2["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(skill_hash_v1, skill_hash_v2);
    assert_eq!(
        parse_toml_file(&env.reality_manifest_path("beta"))["skills"][0]["source"]["content_hash"]
            .as_str(),
        Some(skill_hash_v2.as_str())
    );

    // Explicit update uses the same shared engine and reports plugin component updates.
    write_skill(
        &bundle.join("skills/rollback-skill"),
        "rollback-skill",
        "Rollback skill v3",
        "ROLLBACK_PLUGIN=3",
    );
    write_subagent(
        &bundle.join("agents/rollback-agent.md"),
        "rollback-agent",
        "Rollback agent v3",
        "Rollback agent body v3.",
    );
    let update_out = env
        .rlt()
        .args(["update", "--reality", "alpha", "--json"])
        .output()
        .expect("shared update");
    assert!(
        update_out.status.success(),
        "plugin update failed: {}",
        String::from_utf8_lossy(&update_out.stderr)
    );
    let report: Value = serde_json::from_slice(&update_out.stdout).unwrap();
    assert_eq!(report["reality"], "alpha");
    assert_eq!(
        report["reconciled_realities"],
        serde_json::json!(["alpha", "beta"])
    );
    assert_eq!(report["sources"][0]["kind"], "plugin");
    assert_eq!(report["sources"][0]["status"], "ok");
    assert!(report["updated_count"].as_u64().unwrap() >= 2);
    let skill_item = report["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "rollback-skill")
        .unwrap();
    assert_eq!(skill_item["status"], "updated");
    assert_eq!(skill_item["source_kind"], "plugin");
    assert!(skill_item["old_commit"].as_str().is_some());
    assert_ne!(skill_item["old_commit"], skill_item["new_commit"]);
    assert_eq!(skill_item["new_commit"], report["sources"][0]["revision"]);
    let manifest_v3 = parse_toml_file(&env.reality_manifest_path("alpha"));
    assert_eq!(
        skill_item["content_hash"].as_str(),
        manifest_v3["skills"][0]["source"]["content_hash"].as_str()
    );
    for ws in [&ws_alpha, &ws_beta] {
        assert!(
            fs::read_to_string(ws.join(".agents/skills/rollback-skill/SKILL.md"))
                .unwrap()
                .contains("ROLLBACK_PLUGIN=3")
        );
        assert!(
            fs::read_to_string(ws.join(".agents/agents/rollback-agent.md"))
                .unwrap()
                .contains("Rollback agent body v3.")
        );
    }
    env.rlt()
        .args(["plugin", "update", "--reality", "alpha"])
        .assert()
        .success();
    env.rlt()
        .args(["plugin", "update", "missing-plugin", "--reality", "alpha"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("not found"));

    // Malformed upstream changes abort refresh and roll back without falling back.
    let alpha_manifest_v3 = fs::read(env.reality_manifest_path("alpha")).unwrap();
    let beta_manifest_v3 = fs::read(env.reality_manifest_path("beta")).unwrap();
    let alpha_ws_v3 = snapshot_tree(&ws_alpha);
    let beta_ws_v3 = snapshot_tree(&ws_beta);
    let data_v3 = snapshot_tree(&env.data_home);
    fs::write(bundle.join("plugin.json"), "{not valid json").unwrap();
    let failed_refresh = env
        .rlt()
        .current_dir(&ws_alpha)
        .args(["shift", "alpha", "--json"])
        .output()
        .expect("malformed plugin refresh");
    assert!(!failed_refresh.status.success());
    assert!(String::from_utf8_lossy(&failed_refresh.stderr).contains("malformed plugin manifest"));
    assert_eq!(
        fs::read(env.reality_manifest_path("alpha")).unwrap(),
        alpha_manifest_v3
    );
    assert_eq!(
        fs::read(env.reality_manifest_path("beta")).unwrap(),
        beta_manifest_v3
    );
    assert_eq!(snapshot_tree(&ws_alpha), alpha_ws_v3);
    assert_eq!(snapshot_tree(&ws_beta), beta_ws_v3);
    assert_eq!(snapshot_tree(&env.data_home), data_v3);
    fs::remove_file(bundle.join("plugin.json")).unwrap();

    // Deleting a local plugin bundle falls back to the cached latest snapshot with a warning.
    fs::remove_dir_all(&bundle).unwrap();
    let offline_local = env
        .rlt()
        .current_dir(&ws_alpha)
        .args(["shift", "alpha", "--json"])
        .output()
        .expect("local offline shift");
    assert!(
        offline_local.status.success(),
        "local offline shift failed: {}",
        String::from_utf8_lossy(&offline_local.stderr)
    );
    let offline_local_json: Value = serde_json::from_slice(&offline_local.stdout).unwrap();
    assert_eq!(offline_local_json["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(
        offline_local_json["sources"][0]["status"],
        "offline-fallback"
    );
    assert!(
        fs::read_to_string(ws_alpha.join(".agents/skills/rollback-skill/SKILL.md"))
            .unwrap()
            .contains("ROLLBACK_PLUGIN=3")
    );
}

#[test]
fn plugin_removal_cleans_only_its_components_and_keeps_manual_other_plugin_reality_and_cache() {
    let env = TestEnv::new();
    let remotes = env.workspaces_root.join("_remotes");
    let repo = remotes.join("acme").join("pstack-simple");
    init_git_repo(&env, &repo);
    let plugin_root = repo.join("pstack");
    fs::create_dir_all(plugin_root.join(".claude-plugin")).unwrap();
    fs::write(
        plugin_root.join(".claude-plugin/plugin.json"),
        r#"{"name":"pstack","description":"Simple pstack plugin","skills":["./skills"],"agents":["./agents"],"rules":["./rules"]}"#,
    )
    .unwrap();
    write_skill(
        &plugin_root.join("skills/alpha-skill"),
        "alpha-skill",
        "Alpha plugin skill",
        "# Alpha Skill\n\nAlpha body.",
    );
    write_subagent(
        &plugin_root.join("agents/alpha-agent.md"),
        "alpha-agent",
        "Alpha plugin agent",
        "# Alpha Agent\n\nAlpha agent body.",
    );
    write_rule(
        &plugin_root.join("rules/alpha-rule.md"),
        "# Alpha Rule\n\nAlpha rule body.\n",
    );
    write_skill(
        &plugin_root.join("skills/alpha-second-skill"),
        "alpha-second-skill",
        "Second alpha skill",
        "# Second Skill\n\nSecond body.",
    );
    let _c1 = commit_all(&env, &repo, "simple pstack v1");

    let second_bundle = env.workspaces_root.join("fixtures/second-plugin");
    write_skill(
        &second_bundle.join("skills/other-skill"),
        "other-skill",
        "Other plugin skill",
        "# Other Skill\n\nOther body.",
    );
    write_subagent(
        &second_bundle.join("agents/other-agent.md"),
        "other-agent",
        "Other plugin agent",
        "# Other Agent\n\nOther agent body.",
    );

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    let ws_alpha = env.create_git_workspace("ws-plugin-remove-a");
    let ws_beta = env.create_git_workspace("ws-plugin-remove-b");
    env.rlt()
        .current_dir(&ws_alpha)
        .args(["shift", "alpha"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws_beta)
        .args(["shift", "beta"])
        .assert()
        .success();
    add_manual_pstack_rules(&env, "alpha");
    let manual_before = fs::read_to_string(
        env.data_home
            .join("reality/realities/alpha/rules/pstack-models.md"),
    )
    .unwrap();

    let base_url = format!("file://{}", remotes.display());
    for reality in ["alpha", "beta"] {
        env.rlt()
            .env("RLT_GIT_BASE_URL", &base_url)
            .args([
                "plugin",
                "add",
                "acme/pstack-simple",
                "--subpath",
                "pstack",
                "--reality",
                reality,
            ])
            .assert()
            .success();
    }
    let second_add = env
        .rlt()
        .args(["plugin", "add"])
        .arg(&second_bundle)
        .args(["--reality", "alpha", "--json"])
        .output()
        .expect("second plugin add");
    assert!(
        second_add.status.success(),
        "second plugin add failed: {}",
        String::from_utf8_lossy(&second_add.stderr)
    );
    let second_payload: Value = serde_json::from_slice(&second_add.stdout).unwrap();
    assert_eq!(second_payload["skills"], serde_json::json!(["other-skill"]));
    assert_eq!(
        second_payload["subagents"],
        serde_json::json!(["other-agent"])
    );
    assert_eq!(second_payload["component_counts"]["total"], 2);

    let beta_manifest_before = fs::read(env.reality_manifest_path("beta")).unwrap();
    let beta_ws_before = snapshot_tree(&ws_beta);
    let snapshot_dirs_before: Vec<_> = fs::read_dir(env.data_home.join("reality/store/sources"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    let registry_before = fs::read(env.data_home.join("reality/sources/registry.json")).unwrap();

    let remove = env
        .rlt()
        .args(["plugin", "remove", "pstack", "--reality", "alpha", "--json"])
        .assert()
        .success();
    let removed = parse_json(&remove.get_output().stdout);
    assert_eq!(removed["removed"], "pstack");
    assert_eq!(
        removed["removed_components"]["skills"],
        serde_json::json!(["alpha-second-skill", "alpha-skill"])
    );
    assert_eq!(
        removed["removed_components"]["rules"],
        serde_json::json!(["alpha-rule"])
    );
    assert_eq!(
        removed["removed_components"]["subagents"],
        serde_json::json!(["alpha-agent"])
    );
    assert_eq!(removed["reconciled_workspaces"], 1);

    // Only the removed plugin's entries/projections disappear from alpha.
    for rel in [
        ".agents/skills/alpha-skill",
        ".claude/skills/alpha-skill",
        ".agents/skills/alpha-second-skill",
        ".agents/rules/alpha-rule.md",
        ".claude/rules/alpha-rule.md",
        ".agents/agents/alpha-agent.md",
        ".claude/agents/alpha-agent.md",
        ".cursor/agents/alpha-agent.md",
        ".codex/agents/alpha-agent.toml",
    ] {
        assert!(!ws_alpha.join(rel).exists(), "{rel} should be unprojected");
    }
    assert!(is_symlink(&ws_alpha.join(".agents/skills/other-skill")));
    assert!(is_symlink(&ws_alpha.join(".agents/agents/other-agent.md")));
    assert!(is_symlink(&ws_alpha.join(".agents/rules/pstack-models.md")));
    assert!(is_symlink(
        &ws_alpha.join(".claude/rules/pstack-target-adapters.md")
    ));
    assert_eq!(
        fs::read_to_string(ws_alpha.join(".agents/rules/pstack-models.md")).unwrap(),
        manual_before
    );
    let alpha_manifest = parse_toml_file(&env.reality_manifest_path("alpha"));
    let sources = alpha_manifest["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0]["kind"].as_str(), Some("plugin"));
    assert_eq!(
        sources[0]["path"].as_str(),
        Some(second_bundle.canonicalize().unwrap().to_str().unwrap())
    );
    let skills: Vec<&str> = alpha_manifest["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(skills, vec!["other-skill"]);
    let rules = alpha_manifest["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 2);
    assert!(rules
        .iter()
        .all(|rule| rule["source"]["kind"].as_str() == Some("manual")));
    let subagents: Vec<&str> = alpha_manifest["subagents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(subagents, vec!["other-agent"]);

    // Beta and the shared immutable snapshot/registry cache stay intact.
    assert_eq!(
        fs::read(env.reality_manifest_path("beta")).unwrap(),
        beta_manifest_before
    );
    assert_eq!(snapshot_tree(&ws_beta), beta_ws_before);
    assert_eq!(
        fs::read_dir(env.data_home.join("reality/store/sources"))
            .unwrap()
            .count(),
        snapshot_dirs_before.len()
    );
    assert_eq!(
        fs::read(env.data_home.join("reality/sources/registry.json")).unwrap(),
        registry_before
    );
    assert!(is_symlink(&ws_beta.join(".agents/agents/alpha-agent.md")));
    assert!(is_symlink(&ws_beta.join(".agents/skills/alpha-skill")));

    // Beta can still refresh from the shared cached snapshot after upstream disappears.
    fs::remove_dir_all(&repo).unwrap();
    let offline = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&ws_beta)
        .args(["shift", "beta", "--json"])
        .output()
        .expect("beta offline shift");
    assert!(
        offline.status.success(),
        "beta offline shift failed: {}",
        String::from_utf8_lossy(&offline.stderr)
    );
    let offline_json: Value = serde_json::from_slice(&offline.stdout).unwrap();
    assert_eq!(offline_json["sources"][0]["status"], "offline-fallback");
    assert!(is_symlink(&ws_beta.join(".agents/agents/alpha-agent.md")));

    // Removing the second plugin by its Source identity leaves manual content untouched.
    let second_source_id = sources[0]["id"].as_str().unwrap().to_string();
    env.rlt()
        .args(["plugin", "remove", &second_source_id, "--reality", "alpha"])
        .assert()
        .success();
    assert!(!ws_alpha.join(".agents/skills/other-skill").exists());
    assert!(!ws_alpha.join(".agents/agents/other-agent.md").exists());
    assert!(is_symlink(&ws_alpha.join(".agents/rules/pstack-models.md")));
    let final_manifest = parse_toml_file(&env.reality_manifest_path("alpha"));
    assert!(final_manifest
        .get("sources")
        .and_then(|value| value.as_array())
        .map(|array| array.is_empty())
        .unwrap_or(true));

    env.rlt()
        .args(["plugin", "remove", "missing", "--reality", "alpha"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("not found"));
    env.rlt()
        .args(["plugin", "list", "--reality", "alpha", "--json"])
        .assert()
        .success()
        .stdout(predicates::str::contains("[]"));
}

#[test]
fn plugin_manifests_support_variants_explicit_paths_component_filters_and_subpaths() {
    let env = TestEnv::new();
    env.rlt().args(["create", "work"]).assert().success();
    env.rlt().args(["create", "filtered"]).assert().success();
    env.rlt().args(["create", "other"]).assert().success();

    // A root plugin.json with explicit component paths (ignoring standard dirs).
    let explicit = env.workspaces_root.join("fixtures/explicit-plugin");
    fs::create_dir_all(&explicit).unwrap();
    fs::write(
        explicit.join("plugin.json"),
        r#"{
  "name": "explicit-plugin",
  "skills": ["custom/skills", "./extra-skill"],
  "agents": "./custom/agents/one.md",
  "rules": ["custom/rules"]
}"#,
    )
    .unwrap();
    write_skill(
        &explicit.join("custom/skills/exp-skill"),
        "exp-skill",
        "Explicit skill",
        "# Exp Skill",
    );
    write_skill(
        &explicit.join("extra-skill"),
        "extra-skill",
        "Extra explicit skill",
        "# Extra Skill",
    );
    write_subagent(
        &explicit.join("custom/agents/one.md"),
        "exp-agent",
        "Explicit agent",
        "# Exp Agent\n\nBody.",
    );
    write_rule(
        &explicit.join("custom/rules/exp-rule.md"),
        "# Exp Rule\n\nExplicit rule.\n",
    );
    // Standard dirs at the plugin root are ignored when the manifest is explicit.
    write_skill(
        &explicit.join("skills/ignored-skill"),
        "ignored-skill",
        "Ignored skill",
        "# Ignored",
    );

    let add = env
        .rlt()
        .args(["plugin", "add"])
        .arg(&explicit)
        .args(["--reality", "work", "--json"])
        .assert()
        .success();
    let payload: Value = parse_json(&add.get_output().stdout);
    assert_eq!(payload["plugin_name"], "explicit-plugin");
    assert_eq!(
        payload["skills"],
        serde_json::json!(["exp-skill", "extra-skill"])
    );
    assert_eq!(payload["rules"], serde_json::json!(["exp-rule"]));
    assert_eq!(payload["subagents"], serde_json::json!(["exp-agent"]));
    assert_eq!(payload["component_counts"]["total"], 4);

    // Component selection restricts the snapshot and records the filter in Source identity.
    let filtered_add = env
        .rlt()
        .args(["plugin", "add"])
        .arg(&explicit)
        .args([
            "--reality",
            "filtered",
            "--component",
            "exp-skill",
            "--component",
            "exp-agent",
            "--json",
        ])
        .assert()
        .success();
    let filtered_payload: Value = parse_json(&filtered_add.get_output().stdout);
    assert_eq!(filtered_payload["skills"], serde_json::json!(["exp-skill"]));
    assert_eq!(
        filtered_payload["subagents"],
        serde_json::json!(["exp-agent"])
    );
    assert_eq!(filtered_payload["rules"], serde_json::json!([]));
    assert_eq!(filtered_payload["component_counts"]["total"], 2);
    assert_eq!(
        filtered_payload["component_filter"],
        serde_json::json!(["exp-agent", "exp-skill"])
    );
    assert!(filtered_payload["source_id"]
        .as_str()
        .unwrap()
        .contains("@exp-agent,exp-skill"));
    let filtered_manifest = parse_toml_file(&env.reality_manifest_path("filtered"));
    assert_eq!(filtered_manifest["skills"].as_array().unwrap().len(), 1);
    assert_eq!(filtered_manifest["rules"].as_array().unwrap().len(), 0);
    assert_eq!(filtered_manifest["subagents"].as_array().unwrap().len(), 1);

    // Missing requested components fail clearly without mutating the Reality.
    let filtered_before = fs::read(env.reality_manifest_path("filtered")).unwrap();
    let missing_component = env
        .rlt()
        .args(["plugin", "add"])
        .arg(&explicit)
        .args(["--reality", "filtered", "--component", "ghost", "--json"])
        .output()
        .expect("missing component");
    assert!(!missing_component.status.success());
    let stderr = String::from_utf8_lossy(&missing_component.stderr);
    assert!(stderr.contains("ghost") && stderr.contains("Available components"));
    assert_eq!(
        fs::read(env.reality_manifest_path("filtered")).unwrap(),
        filtered_before
    );

    // A .claude-plugin/plugin.json manifest with string path fields and standard fallback dirs.
    let claude_shaped = env.workspaces_root.join("fixtures/claude-plugin");
    fs::create_dir_all(claude_shaped.join(".claude-plugin")).unwrap();
    fs::write(
        claude_shaped.join(".claude-plugin/plugin.json"),
        r#"{"name":"claude-shaped","description":"Claude shaped","skills":"./skills/","agents":"./agents/"}"#,
    )
    .unwrap();
    write_skill(
        &claude_shaped.join("skills/claude-skill"),
        "claude-skill",
        "Claude skill",
        "# Claude Skill",
    );
    write_subagent(
        &claude_shaped.join("agents/claude-agent.md"),
        "claude-agent",
        "Claude agent",
        "# Claude Agent\n\nBody.",
    );
    write_rule(
        &claude_shaped.join("rules/claude-rule.md"),
        "# Claude Rule\n\nStandard fallback rule.\n",
    );
    let claude_add = env
        .rlt()
        .args(["plugin", "add"])
        .arg(&claude_shaped)
        .args(["--reality", "work", "--json"])
        .assert()
        .success();
    let claude_payload: Value = parse_json(&claude_add.get_output().stdout);
    assert_eq!(claude_payload["plugin_name"], "claude-shaped");
    assert_eq!(
        claude_payload["skills"],
        serde_json::json!(["claude-skill"])
    );
    assert_eq!(claude_payload["rules"], serde_json::json!(["claude-rule"]));
    assert_eq!(
        claude_payload["subagents"],
        serde_json::json!(["claude-agent"])
    );

    // Multiple plugins in one repository require subpath disambiguation; cross-type names
    // (skill/rule/subagent sharing a name) are allowed and project to distinct native paths.
    let repo = env.workspaces_root.join("fixtures/multi-plugin-repo");
    init_git_repo(&env, &repo);
    let one = repo.join("one");
    fs::create_dir_all(one.join(".cursor-plugin")).unwrap();
    fs::write(one.join(".cursor-plugin/plugin.json"), r#"{"name":"one"}"#).unwrap();
    write_skill(
        &one.join("skills/shared-name"),
        "shared-name",
        "Shared skill",
        "# Shared Skill\n\nShared body.",
    );
    write_skill(
        &one.join("skills/one-skill"),
        "one-skill",
        "One skill",
        "# One Skill",
    );
    write_subagent(
        &one.join("agents/shared-name.md"),
        "shared-name",
        "Shared agent",
        "# Shared Agent\n\nAgent body.",
    );
    write_rule(
        &one.join("rules/shared-name.md"),
        "# Shared Rule\n\nRule body.\n",
    );
    let two = repo.join("two");
    fs::create_dir_all(&two).unwrap();
    fs::write(two.join("plugin.json"), r#"{"name":"two"}"#).unwrap();
    write_skill(
        &two.join("skills/two-skill"),
        "two-skill",
        "Two skill",
        "# Two Skill",
    );
    let _ = commit_all(&env, &repo, "multi plugin repo");
    let repo_url = format!("file://{}", repo.display());

    let no_subpath = env
        .rlt()
        .args(["plugin", "add", &repo_url, "--reality", "other"])
        .output()
        .expect("missing subpath");
    assert!(!no_subpath.status.success());
    let stderr = String::from_utf8_lossy(&no_subpath.stderr);
    assert!(
        stderr.contains("no plugin manifest") && stderr.contains("subpath"),
        "stderr: {stderr}"
    );

    let add_one = env
        .rlt()
        .args([
            "plugin",
            "add",
            &repo_url,
            "--subpath",
            "one",
            "--reality",
            "other",
            "--json",
        ])
        .output()
        .expect("add plugin one");
    assert!(
        add_one.status.success(),
        "add one failed: {}",
        String::from_utf8_lossy(&add_one.stderr)
    );
    let one_payload: Value = serde_json::from_slice(&add_one.stdout).unwrap();
    assert_eq!(one_payload["plugin_name"], "one");
    assert_eq!(
        one_payload["skills"],
        serde_json::json!(["one-skill", "shared-name"])
    );
    assert_eq!(one_payload["rules"], serde_json::json!(["shared-name"]));
    assert_eq!(one_payload["subagents"], serde_json::json!(["shared-name"]));
    assert!(one_payload["source_id"].as_str().unwrap().contains("//one"));
    assert!(
        env.rlt()
            .args([
                "plugin",
                "add",
                &repo_url,
                "--subpath",
                "two",
                "--reality",
                "other",
                "--json",
            ])
            .assert()
            .success()
            .get_output()
            .stdout
            .len()
            > 10
    );
    let other_manifest = parse_toml_file(&env.reality_manifest_path("other"));
    assert_eq!(other_manifest["sources"].as_array().unwrap().len(), 2);
    let source_ids: Vec<&str> = other_manifest["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|source| source["id"].as_str().unwrap())
        .collect();
    assert!(source_ids.iter().any(|id| id.contains("//one")));
    assert!(source_ids.iter().any(|id| id.contains("//two")));
    let other_list = parse_json(
        &env.rlt()
            .args(["plugin", "list", "--reality", "other", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(other_list.as_array().unwrap().len(), 2);
    let names: Vec<&str> = other_list
        .as_array()
        .unwrap()
        .iter()
        .map(|plugin| plugin["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"one"));
    assert!(names.contains(&"two"));

    // Cross-type same-name components project to separate native files without collision.
    let ws = env.create_git_workspace("ws-multi-plugin");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "other"])
        .assert()
        .success();
    assert!(is_symlink(&ws.join(".agents/skills/shared-name")));
    assert!(is_symlink(&ws.join(".agents/agents/shared-name.md")));
    assert!(is_symlink(&ws.join(".agents/rules/shared-name.md")));
    assert!(is_symlink(&ws.join(".claude/agents/shared-name.md")));
    assert!(is_symlink(&ws.join(".claude/rules/shared-name.md")));
    let packages = parse_json(
        &env.rlt()
            .args(["packages", "--reality", "other", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(
        packages
            .as_array()
            .unwrap()
            .iter()
            .filter(|pkg| pkg["name"] == "shared-name")
            .count(),
        3
    );
    env.assert_git_clean(&ws);
}

fn write_valid_plugin_bundle(root: &std::path::Path) {
    write_skill(
        &root.join("skills/valid-skill"),
        "valid-skill",
        "Valid plugin skill",
        "# Valid Skill\n\nValid body.",
    );
    write_subagent(
        &root.join("agents/valid-agent.md"),
        "valid-agent",
        "Valid plugin agent",
        "# Valid Agent\n\nValid body.",
    );
    write_rule(
        &root.join("rules/valid-rule.md"),
        "# Valid Rule\n\nValid rule body.\n",
    );
}

#[test]
fn plugin_discovery_rejects_malformed_bundles_unsafe_paths_and_duplicates_atomically() {
    let env = TestEnv::new();
    env.rlt().args(["create", "work"]).assert().success();
    let baseline = snapshot_tree(&env.data_home);

    type Mutation = Box<dyn Fn(&std::path::Path)>;
    let cases: Vec<(&str, Mutation, &[&str])> = vec![
        (
            "malformed-json",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::write(root.join("plugin.json"), "{not valid json").unwrap();
            }),
            &["malformed plugin manifest"],
        ),
        (
            "wrong-field-type",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::write(root.join("plugin.json"), r#"{"name":"bad","skills":42}"#).unwrap();
            }),
            &["field 'skills' must be a string or array of strings"],
        ),
        (
            "missing-explicit-path",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::write(
                    root.join("plugin.json"),
                    r#"{"name":"bad","skills":["./missing"],"agents":["./agents"],"rules":["./rules"]}"#,
                )
                .unwrap();
            }),
            &["missing skills path", "missing"],
        ),
        (
            "path-traversal",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::write(
                    root.join("plugin.json"),
                    r#"{"name":"bad","skills":["../outside"]}"#,
                )
                .unwrap();
            }),
            &["path traversal"],
        ),
        (
            "absolute-path",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::write(
                    root.join("plugin.json"),
                    r#"{"name":"bad","skills":["/tmp/outside"]}"#,
                )
                .unwrap();
            }),
            &["absolute paths are not allowed"],
        ),
        (
            "unsafe-plugin-name",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::write(root.join("plugin.json"), r#"{"name":"../evil"}"#).unwrap();
            }),
            &["not a safe display name"],
        ),
        (
            "malformed-claude-manifest",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::create_dir_all(root.join(".claude-plugin")).unwrap();
                fs::write(root.join(".claude-plugin/plugin.json"), "[1,2,3]").unwrap();
            }),
            &["expected a JSON object"],
        ),
        (
            "missing-skill-md",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::create_dir_all(root.join("skills/broken")).unwrap();
                fs::write(root.join("skills/broken/README.md"), "no skill here").unwrap();
            }),
            &["missing required SKILL.md"],
        ),
        (
            "explicit-empty-skills-dir",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::create_dir_all(root.join("empty-skills")).unwrap();
                fs::write(
                    root.join("plugin.json"),
                    r#"{"name":"bad","skills":["./empty-skills"],"agents":["./agents"],"rules":["./rules"]}"#,
                )
                .unwrap();
            }),
            &["contains no SKILL.md packages"],
        ),
        (
            "explicit-non-markdown-agent",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::write(root.join("notes.txt"), "not markdown").unwrap();
                fs::write(
                    root.join("plugin.json"),
                    r#"{"name":"bad","skills":["./skills"],"agents":["./notes.txt"],"rules":["./rules"]}"#,
                )
                .unwrap();
            }),
            &["is not a Markdown file"],
        ),
        (
            "duplicate-skill-name",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                write_skill(
                    &root.join("skills/duplicate-skill"),
                    "valid-skill",
                    "Duplicate",
                    "Duplicate body.",
                );
            }),
            &["duplicate skill name 'valid-skill'"],
        ),
        (
            "duplicate-agent-name",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                write_subagent(
                    &root.join("agents/duplicate-agent.md"),
                    "valid-agent",
                    "Duplicate agent",
                    "Duplicate body.",
                );
            }),
            &["duplicate subagent name 'valid-agent'"],
        ),
        (
            "duplicate-rule-slug",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                write_rule(
                    &root.join("rules/VALID-RULE.md"),
                    "# Duplicate Rule\n\nDuplicate rule.\n",
                );
            }),
            &["duplicate rule slug 'valid-rule'"],
        ),
        (
            "invalid-skill-name",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::write(
                    root.join("skills/valid-skill/SKILL.md"),
                    "---\nname: ../escape\ndescription: Bad\n---\n\nBody.\n",
                )
                .unwrap();
            }),
            &["SKILL.md", "invalid skill name"],
        ),
        (
            "invalid-agent-name",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                fs::write(
                    root.join("agents/valid-agent.md"),
                    "---\nname: bad/name\ndescription: Bad\n---\n\nBody.\n",
                )
                .unwrap();
            }),
            &["invalid subagent name"],
        ),
        (
            "invalid-rule-name",
            Box::new(|root| {
                write_valid_plugin_bundle(root);
                write_rule(&root.join("rules/---.md"), "# Broken Rule\n");
            }),
            &["invalid rule name"],
        ),
        (
            "empty-manifest-no-components",
            Box::new(|root| {
                fs::create_dir_all(root).unwrap();
                fs::write(root.join("plugin.json"), r#"{"name":"empty"}"#).unwrap();
            }),
            &["resolved to no components"],
        ),
        (
            "empty-directory-no-manifest",
            Box::new(|root| {
                fs::create_dir_all(root).unwrap();
            }),
            &["has no plugin manifest", "--subpath"],
        ),
    ];

    for (label, mutate, needles) in cases {
        let bundle = env.workspaces_root.join("bad-bundles").join(label);
        fs::create_dir_all(&bundle).unwrap();
        mutate(&bundle);
        let output = env
            .rlt()
            .args(["plugin", "add"])
            .arg(&bundle)
            .args(["--reality", "work"])
            .output()
            .expect("plugin add failure case");
        assert!(
            !output.status.success(),
            "case {label} unexpectedly succeeded"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        for needle in needles {
            assert!(
                stderr.contains(needle),
                "case {label}: expected '{needle}' in stderr:\n{stderr}"
            );
        }
        assert_eq!(
            snapshot_tree(&env.data_home),
            baseline,
            "case {label} must not mutate Reality/store/source state"
        );
    }

    #[cfg(unix)]
    {
        let symlink_manifest = env.workspaces_root.join("bad-bundles/symlink-manifest");
        write_valid_plugin_bundle(&symlink_manifest);
        std::os::unix::fs::symlink(
            symlink_manifest.join("skills/valid-skill/SKILL.md"),
            symlink_manifest.join("plugin.json"),
        )
        .unwrap();
        let output = env
            .rlt()
            .args(["plugin", "add"])
            .arg(&symlink_manifest)
            .args(["--reality", "work"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("unsafe symlink"));

        let symlink_rule = env.workspaces_root.join("bad-bundles/symlink-rule");
        write_valid_plugin_bundle(&symlink_rule);
        std::os::unix::fs::symlink(
            symlink_rule.join("rules/valid-rule.md"),
            symlink_rule.join("rules/evil.md"),
        )
        .unwrap();
        let output = env
            .rlt()
            .args(["plugin", "add"])
            .arg(&symlink_rule)
            .args(["--reality", "work"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("unsafe symlink"));

        let symlink_skill_dir = env.workspaces_root.join("bad-bundles/symlink-skill");
        write_valid_plugin_bundle(&symlink_skill_dir);
        std::os::unix::fs::symlink(
            symlink_skill_dir.join("skills/valid-skill"),
            symlink_skill_dir.join("skills/escape"),
        )
        .unwrap();
        let output = env
            .rlt()
            .args(["plugin", "add"])
            .arg(&symlink_skill_dir)
            .args(["--reality", "work"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("unsafe symlink"));
        assert_eq!(snapshot_tree(&env.data_home), baseline);
    }
}

#[test]
fn plugin_cli_help_errors_and_global_scope_are_consistent() {
    let env = TestEnv::new();
    env.rlt()
        .args(["plugin", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Plugin Sources"))
        .stdout(predicates::str::contains("add"))
        .stdout(predicates::str::contains("list"))
        .stdout(predicates::str::contains("remove"))
        .stdout(predicates::str::contains("update"));
    env.rlt()
        .args(["plugin", "add", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--subpath"))
        .stdout(predicates::str::contains("--ref"))
        .stdout(predicates::str::contains("--component"))
        .stdout(predicates::str::contains("--reality"))
        .stdout(predicates::str::contains("--global"));
    let add_help = env
        .rlt()
        .args(["plugin", "add", "--help"])
        .assert()
        .success();
    let add_help_text = String::from_utf8_lossy(&add_help.get_output().stdout).to_string();
    assert!(!add_help_text.contains("@component"));
    assert!(!add_help_text.contains("#ref"));
    assert!(!add_help_text.contains("--components"));
    env.rlt()
        .args(["plugin", "list", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--reality"))
        .stdout(predicates::str::contains("--global"));
    env.rlt()
        .args(["plugin", "remove", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--reality"))
        .stdout(predicates::str::contains("--global"));
    env.rlt()
        .args(["plugin", "add"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("required"));

    env.rlt().args(["create", "work"]).assert().success();
    let bundle = env.workspaces_root.join("fixtures/global-plugin");
    write_valid_plugin_bundle(&bundle);
    let unbound = env.create_plain_workspace("ws-plugin-unbound");
    env.rlt()
        .current_dir(&unbound)
        .args(["plugin", "list"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("no Current Reality is active"))
        .stderr(predicates::str::contains("rlt shift"));
    env.rlt()
        .current_dir(&unbound)
        .args(["plugin", "list", "--global"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("Global Scope"));
    env.rlt()
        .args([
            "plugin",
            "add",
            bundle.to_str().unwrap(),
            "--reality",
            "work",
            "--global",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("cannot be used with"));

    env.rlt()
        .args(["plugin", "add", "skillmd:acme/live", "--reality", "work"])
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "Skill Provider locators are not supported by `rlt plugin add`",
        ));

    env.rlt()
        .args([
            "plugin",
            "add",
            env.workspaces_root
                .join("missing-local-plugin")
                .to_str()
                .unwrap(),
            "--reality",
            "work",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("does not exist"));
    let manifest_after_errors = fs::read(env.reality_manifest_path("work")).unwrap();

    // Global Scope management uses the same --global selector and refresh semantics.
    env.rlt()
        .args(["shift", "work", "--global"])
        .assert()
        .success();
    let add_global = env
        .rlt()
        .args([
            "plugin",
            "add",
            bundle.to_str().unwrap(),
            "--global",
            "--json",
        ])
        .assert()
        .success();
    let global_payload: Value = parse_json(&add_global.get_output().stdout);
    assert_eq!(global_payload["reality"], "work");
    assert_eq!(global_payload["refreshed_global"], true);
    assert!(is_symlink(&env.home.join(".claude/skills/valid-skill")));
    assert!(is_symlink(&env.home.join(".agents/agents/valid-agent.md")));
    assert!(env.home.join(".codex/agents/valid-agent.toml").is_file());
    assert!(is_symlink(&env.home.join(".agents/rules/valid-rule.md")));

    let global_list = parse_json(
        &env.rlt()
            .args(["plugin", "list", "--global", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(global_list.as_array().unwrap().len(), 1);
    assert_eq!(global_list[0]["name"], "global-plugin");
    assert_eq!(global_list[0]["component_counts"]["total"], 3);
    let global_status = common::global_status(&env);
    assert_eq!(global_status["reality"], "work");
    assert_eq!(global_status["sources"][0]["kind"], "plugin");

    let remove_global = env
        .rlt()
        .args(["plugin", "remove", "global-plugin", "--global", "--json"])
        .assert()
        .success();
    let removed_global: Value = parse_json(&remove_global.get_output().stdout);
    assert_eq!(removed_global["reality"], "work");
    assert_eq!(removed_global["removed"], "global-plugin");
    assert_eq!(removed_global["reconciled_global"], true);
    assert!(!env.home.join(".claude/skills/valid-skill").exists());
    assert!(!env.home.join(".agents/agents/valid-agent.md").exists());
    assert!(!env.home.join(".codex/agents/valid-agent.toml").exists());

    // The failed mutations never touched the explicit work Reality.
    assert_eq!(
        fs::read(env.reality_manifest_path("work")).unwrap(),
        manifest_after_errors
    );
}

#[test]
fn plugin_component_collisions_are_rejected_atomically_and_readd_is_idempotent() {
    let env = TestEnv::new();
    env.rlt().args(["create", "work"]).assert().success();
    let ws = env.create_git_workspace("ws-plugin-collision");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();
    let manual_skill = write_skill(
        &env.workspaces_root.join("fixtures/manual-collide-skill"),
        "collide-skill",
        "Manual collide skill",
        "# Manual Collide Skill",
    );
    env.rlt()
        .args(["install"])
        .arg(&manual_skill)
        .args(["--reality", "work"])
        .assert()
        .success();
    let manual_rule = write_rule(
        &env.home.join("collide-rule.md"),
        "# Collide Rule\n\nManual rule.\n",
    );
    env.rlt()
        .args(["rule", "add"])
        .arg(&manual_rule)
        .args(["--reality", "work"])
        .assert()
        .success();
    let manual_agent = write_subagent(
        &env.home.join("collide-agent.md"),
        "collide-agent",
        "Manual collide agent",
        "# Manual Collide Agent\n\nBody.",
    );
    env.rlt()
        .args(["subagent", "add"])
        .arg(&manual_agent)
        .args(["--reality", "work"])
        .assert()
        .success();

    let skill_collision = env.workspaces_root.join("fixtures/skill-collision-plugin");
    write_skill(
        &skill_collision.join("skills/collide-skill"),
        "collide-skill",
        "Plugin collide skill",
        "# Plugin Collide Skill",
    );
    let rule_collision = env.workspaces_root.join("fixtures/rule-collision-plugin");
    write_rule(
        &rule_collision.join("rules/collide-rule.md"),
        "# Plugin Collide Rule\n",
    );
    write_skill(
        &rule_collision.join("skills/unique-rule-plugin-skill"),
        "unique-rule-plugin-skill",
        "Unique",
        "# Unique",
    );
    let agent_collision = env.workspaces_root.join("fixtures/agent-collision-plugin");
    write_subagent(
        &agent_collision.join("agents/collide-agent.md"),
        "collide-agent",
        "Plugin collide agent",
        "# Plugin Collide Agent\n\nBody.",
    );

    let manifest_before = fs::read(env.reality_manifest_path("work")).unwrap();
    let ws_before = snapshot_tree(&ws);
    let data_before = snapshot_tree(&env.data_home);
    for (bundle, needle) in [
        (
            &skill_collision,
            "component collision: skill 'collide-skill'",
        ),
        (&rule_collision, "component collision: rule 'collide-rule'"),
        (
            &agent_collision,
            "component collision: subagent 'collide-agent'",
        ),
    ] {
        let output = env
            .rlt()
            .args(["plugin", "add"])
            .arg(bundle)
            .args(["--reality", "work"])
            .output()
            .expect("collision add");
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(needle) && stderr.contains("collision"),
            "expected {needle}, got: {stderr}"
        );
        assert_eq!(
            fs::read(env.reality_manifest_path("work")).unwrap(),
            manifest_before
        );
        assert_eq!(snapshot_tree(&ws), ws_before);
        assert_eq!(snapshot_tree(&env.data_home), data_before);
    }

    // Cross-plugin duplicate names are rejected while the first plugin remains installed.
    let plugin_a = env.workspaces_root.join("fixtures/plugin-a");
    fs::create_dir_all(&plugin_a).unwrap();
    fs::write(plugin_a.join("plugin.json"), r#"{"name":"plugin-a"}"#).unwrap();
    write_skill(
        &plugin_a.join("skills/cross-plugin-skill"),
        "cross-plugin-skill",
        "Plugin A skill",
        "# Plugin A Skill\n\nA body.",
    );
    env.rlt()
        .args(["plugin", "add"])
        .arg(&plugin_a)
        .args(["--reality", "work"])
        .assert()
        .success();
    let plugin_b = env.workspaces_root.join("fixtures/plugin-b");
    fs::create_dir_all(&plugin_b).unwrap();
    fs::write(plugin_b.join("plugin.json"), r#"{"name":"plugin-b"}"#).unwrap();
    write_skill(
        &plugin_b.join("skills/cross-plugin-skill"),
        "cross-plugin-skill",
        "Plugin B skill",
        "# Plugin B Skill\n\nB body.",
    );
    let manifest_before_b = fs::read(env.reality_manifest_path("work")).unwrap();
    let ws_before_b = snapshot_tree(&ws);
    env.rlt()
        .args(["plugin", "add"])
        .arg(&plugin_b)
        .args(["--reality", "work"])
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "component collision: skill 'cross-plugin-skill'",
        ));
    assert_eq!(
        fs::read(env.reality_manifest_path("work")).unwrap(),
        manifest_before_b
    );
    assert_eq!(snapshot_tree(&ws), ws_before_b);
    assert!(
        fs::read_to_string(ws.join(".agents/skills/cross-plugin-skill/SKILL.md"))
            .unwrap()
            .contains("A body.")
    );

    // Re-adding the same plugin source updates content without duplicating entries.
    write_skill(
        &plugin_a.join("skills/cross-plugin-skill"),
        "cross-plugin-skill",
        "Plugin A skill v2",
        "# Plugin A Skill\n\nA body v2.",
    );
    let readd = env
        .rlt()
        .args(["plugin", "add"])
        .arg(&plugin_a)
        .args(["--reality", "work", "--json"])
        .assert()
        .success();
    let readd_payload: Value = parse_json(&readd.get_output().stdout);
    assert_eq!(
        readd_payload["skills"],
        serde_json::json!(["cross-plugin-skill"])
    );
    assert_eq!(readd_payload["component_counts"]["total"], 1);
    let manifest_after = parse_toml_file(&env.reality_manifest_path("work"));
    assert_eq!(
        manifest_after["sources"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|source| source["kind"].as_str() == Some("plugin"))
            .count(),
        1
    );
    assert_eq!(
        manifest_after["skills"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|skill| skill["name"].as_str() == Some("cross-plugin-skill"))
            .count(),
        1
    );
    assert!(
        fs::read_to_string(ws.join(".agents/skills/cross-plugin-skill/SKILL.md"))
            .unwrap()
            .contains("A body v2.")
    );
    let readd_again = env
        .rlt()
        .args(["plugin", "add"])
        .arg(&plugin_a)
        .args(["--reality", "work", "--json"])
        .assert()
        .success();
    let again_payload: Value = parse_json(&readd_again.get_output().stdout);
    assert_eq!(again_payload["reused_snapshot"], true);
    assert_eq!(again_payload["component_counts"]["total"], 1);
}

#[test]
fn plugin_git_sources_support_refs_suffix_filters_local_git_and_bare_paths() {
    let env = TestEnv::new();
    let remotes = env.workspaces_root.join("_remotes");
    let repo = remotes.join("acme").join("localref");
    init_git_repo(&env, &repo);
    fs::write(repo.join("plugin.json"), r#"{"name":"localref"}"#).unwrap();
    write_skill(
        &repo.join("skills/ref-skill"),
        "ref-skill",
        "Ref skill",
        "REF_PLUGIN=1",
    );
    write_skill(
        &repo.join("skills/other-skill"),
        "other-skill",
        "Other ref skill",
        "OTHER_PLUGIN=1",
    );
    let c1 = commit_all(&env, &repo, "localref v1");
    write_skill(
        &repo.join("skills/ref-skill"),
        "ref-skill",
        "Ref skill v2",
        "REF_PLUGIN=2",
    );
    let c2 = commit_all(&env, &repo, "localref v2");
    let base_url = format!("file://{}", remotes.display());

    env.rlt().args(["create", "pinned"]).assert().success();
    let pinned_ws = env.create_git_workspace("ws-plugin-pinned");
    env.rlt()
        .current_dir(&pinned_ws)
        .args(["shift", "pinned"])
        .assert()
        .success();
    let pinned_add = env
        .rlt()
        .args(["plugin", "add"])
        .arg(&repo)
        .args(["--ref", &c1, "--reality", "pinned", "--json"])
        .assert()
        .success();
    let pinned_payload: Value = parse_json(&pinned_add.get_output().stdout);
    assert_eq!(pinned_payload["commit"], c1);
    assert_eq!(pinned_payload["source_revision"], c1);
    assert_eq!(pinned_payload["git_ref"], c1);
    assert_eq!(
        pinned_payload["skills"],
        serde_json::json!(["other-skill", "ref-skill"])
    );
    assert!(
        fs::read_to_string(pinned_ws.join(".agents/skills/ref-skill/SKILL.md"))
            .unwrap()
            .contains("REF_PLUGIN=1")
    );
    let pinned_manifest = parse_toml_file(&env.reality_manifest_path("pinned"));
    assert_eq!(
        pinned_manifest["sources"][0]["kind"].as_str(),
        Some("plugin")
    );
    assert_eq!(
        pinned_manifest["sources"][0]["git_ref"].as_str(),
        Some(c1.as_str())
    );
    assert_eq!(
        pinned_manifest["sources"][0]["path"].as_str(),
        Some(repo.canonicalize().unwrap().to_str().unwrap())
    );

    // Component and ref selection uses documented flags only; Git-spec suffix grammar
    // and the --components alias are rejected.
    env.rlt()
        .args(["create", "filtered-git"])
        .assert()
        .success();
    for rejected in [
        format!("acme/localref@other-skill#{c1}"),
        format!("acme/localref#{c2}"),
        "acme/localref@other-skill".to_string(),
    ] {
        env.rlt()
            .env("RLT_GIT_BASE_URL", &base_url)
            .args(["plugin", "add", &rejected, "--reality", "filtered-git"])
            .assert()
            .failure()
            .stderr(predicates::str::contains("--component"))
            .stderr(predicates::str::contains("--ref"));
    }
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "plugin",
            "add",
            "acme/localref",
            "--components",
            "other-skill",
            "--reality",
            "filtered-git",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("unexpected argument"));
    let flag_add = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "plugin",
            "add",
            "acme/localref",
            "--component",
            "other-skill",
            "--ref",
            &c1,
            "--reality",
            "filtered-git",
            "--json",
        ])
        .assert()
        .success();
    let flag_payload: Value = parse_json(&flag_add.get_output().stdout);
    assert_eq!(flag_payload["skills"], serde_json::json!(["other-skill"]));
    assert_eq!(flag_payload["subagents"], serde_json::json!([]));
    assert_eq!(flag_payload["commit"], c1);
    assert!(flag_payload["source_id"]
        .as_str()
        .unwrap()
        .contains("@other-skill"));

    // Local working-tree bundles refresh to latest uncommitted content without --ref.
    env.rlt().args(["create", "worktree"]).assert().success();
    let wt_ws = env.create_git_workspace("ws-plugin-worktree");
    env.rlt()
        .current_dir(&wt_ws)
        .args(["shift", "worktree"])
        .assert()
        .success();
    env.rlt()
        .args(["plugin", "add"])
        .arg(&repo)
        .args(["--reality", "worktree"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(wt_ws.join(".agents/skills/ref-skill/SKILL.md"))
            .unwrap()
            .contains("REF_PLUGIN=2")
    );
    write_skill(
        &repo.join("skills/ref-skill"),
        "ref-skill",
        "Ref skill v3",
        "REF_PLUGIN=3",
    );
    let wt_shift = env
        .rlt()
        .current_dir(&wt_ws)
        .args(["shift", "worktree", "--json"])
        .assert()
        .success();
    let wt_json: Value = parse_json(&wt_shift.get_output().stdout);
    assert_eq!(wt_json["sources"][0]["kind"], "plugin");
    assert_eq!(wt_json["sources"][0]["status"], "ok");
    assert!(wt_json["sources"][0]["revision"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert!(
        fs::read_to_string(wt_ws.join(".agents/skills/ref-skill/SKILL.md"))
            .unwrap()
            .contains("REF_PLUGIN=3")
    );
    // Reset uncommitted edits before creating a bare clone.
    env.git(&repo, &["checkout", "--", "."]);

    // A local bare repository path resolves HEAD without a working tree.
    let bare = env.workspaces_root.join("fixtures/localref-bare.git");
    env.git(
        &env.workspaces_root,
        &[
            "clone",
            "--bare",
            repo.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    env.rlt().args(["create", "bare"]).assert().success();
    let bare_add = env
        .rlt()
        .args(["plugin", "add"])
        .arg(&bare)
        .args(["--reality", "bare", "--json"])
        .assert()
        .success();
    let bare_payload: Value = parse_json(&bare_add.get_output().stdout);
    assert_eq!(bare_payload["commit"], c2);
}

#[test]
fn plugin_sources_roundtrip_export_import_clone_replace_and_strict_schema() {
    let env = TestEnv::new();
    let remotes = env.workspaces_root.join("_remotes");
    let repo = remotes.join("acme").join("export-plugin");
    init_git_repo(&env, &repo);
    let plugin_root = repo.join("plugin-root");
    fs::create_dir_all(&plugin_root).unwrap();
    fs::write(plugin_root.join("plugin.json"), r#"{"name":"exported"}"#).unwrap();
    write_skill(
        &plugin_root.join("skills/exp-skill"),
        "exp-skill",
        "Export plugin skill",
        "EXPORT_PLUGIN=1",
    );
    write_subagent(
        &plugin_root.join("agents/exp-agent.md"),
        "exp-agent",
        "Export plugin agent",
        "# Export Agent\n\nExport agent body.",
    );
    write_rule(
        &plugin_root.join("rules/exp-rule.md"),
        "# Export Rule\n\nExport rule body.\n",
    );
    let _c1 = commit_all(&env, &repo, "export plugin v1");
    let base_url = format!("file://{}", remotes.display());

    let project = env.workspaces_root.join("plugin-portable-project");
    fs::create_dir_all(&project).unwrap();
    write_skill(
        &project.join("skills/manual-export"),
        "manual-export",
        "Manual export skill",
        "# Manual Export Skill",
    );
    write_rule(
        &project.join("rules/manual-export-rule.md"),
        "# Manual Export Rule\n\nManual rule.\n",
    );

    env.rlt().args(["create", "source"]).assert().success();
    env.rlt()
        .current_dir(&project)
        .args(["install", "./skills/manual-export", "--reality", "source"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&project)
        .args([
            "rule",
            "add",
            "./rules/manual-export-rule.md",
            "--reality",
            "source",
        ])
        .assert()
        .success();
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "plugin",
            "add",
            "acme/export-plugin",
            "--subpath",
            "plugin-root",
            "--reality",
            "source",
        ])
        .assert()
        .success();

    let manifest_path = project.join("reality.toml");
    env.rlt()
        .args([
            "export",
            "source",
            "--output",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .success();
    let exported = fs::read_to_string(&manifest_path).unwrap();
    assert!(!exported.contains("resolved_path"));
    assert!(!exported.contains("created_at"));
    assert!(!exported.contains("snapshot_hash"));
    let parsed: toml::Value = toml::from_str(&exported).unwrap();
    assert_eq!(parsed["schema_version"].as_integer(), Some(2));
    let sources = parsed["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0]["kind"].as_str(), Some("plugin"));
    assert_eq!(
        sources[0]["url"].as_str(),
        Some(format!("file://{}", repo.display()).as_str())
    );
    assert_eq!(sources[0]["subpath"].as_str(), Some("plugin-root"));
    assert!(sources[0].get("revision").is_none());
    assert!(sources[0].get("snapshot_hash").is_none());
    assert!(sources[0].get("git_ref").is_none());
    let source_id = sources[0]["id"].as_str().unwrap().to_string();
    let skills = parsed["skills"].as_array().unwrap();
    let plugin_skill = skills
        .iter()
        .find(|entry| entry["name"].as_str() == Some("exp-skill"))
        .unwrap();
    assert_eq!(plugin_skill["kind"].as_str(), Some("source"));
    assert_eq!(plugin_skill["source"].as_str(), Some(source_id.as_str()));
    assert!(plugin_skill.get("revision").is_none());
    assert!(plugin_skill.get("content_hash").is_none());
    let rules = parsed["rules"].as_array().unwrap();
    let plugin_rule = rules
        .iter()
        .find(|entry| entry["slug"].as_str() == Some("exp-rule"))
        .unwrap();
    assert_eq!(plugin_rule["kind"].as_str(), Some("source"));
    assert_eq!(plugin_rule["source"].as_str(), Some(source_id.as_str()));
    let subagents = parsed["subagents"].as_array().unwrap();
    let plugin_agent = subagents
        .iter()
        .find(|entry| entry["name"].as_str() == Some("exp-agent"))
        .unwrap();
    assert_eq!(plugin_agent["kind"].as_str(), Some("source"));
    assert_eq!(plugin_agent["source"].as_str(), Some(source_id.as_str()));
    assert_eq!(
        skills
            .iter()
            .find(|entry| entry["name"].as_str() == Some("manual-export"))
            .unwrap()["kind"]
            .as_str(),
        Some("manual")
    );

    // Import the portable manifest into a new Reality and project all components.
    env.rlt()
        .current_dir(&project)
        .args([
            "create",
            "imported",
            "--from-file",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .success();
    let imported_ws = env.create_git_workspace("ws-plugin-imported");
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&imported_ws)
        .args(["shift", "imported"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(imported_ws.join(".agents/skills/exp-skill/SKILL.md"))
            .unwrap()
            .contains("EXPORT_PLUGIN=1")
    );
    assert!(is_symlink(&imported_ws.join(".claude/agents/exp-agent.md")));
    assert!(is_symlink(&imported_ws.join(".agents/rules/exp-rule.md")));
    assert!(is_symlink(
        &imported_ws.join(".agents/rules/manual-export-rule.md")
    ));
    assert!(is_symlink(
        &imported_ws.join(".agents/skills/manual-export")
    ));
    assert!(imported_ws.join(".codex/agents/exp-agent.toml").is_file());

    // Clone preserves Plugin Source references and projects independently.
    env.rlt()
        .args(["create", "cloned", "--from", "source"])
        .assert()
        .success();
    let cloned_manifest = parse_toml_file(&env.reality_manifest_path("cloned"));
    assert_eq!(cloned_manifest["sources"].as_array().unwrap().len(), 1);
    assert_eq!(
        cloned_manifest["sources"][0]["kind"].as_str(),
        Some("plugin")
    );
    assert_eq!(
        cloned_manifest["sources"][0]["subpath"].as_str(),
        Some("plugin-root")
    );
    let cloned_ws = env.create_git_workspace("ws-plugin-cloned");
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&cloned_ws)
        .args(["shift", "cloned"])
        .assert()
        .success();
    assert!(is_symlink(&cloned_ws.join(".agents/agents/exp-agent.md")));
    assert!(
        fs::read_to_string(cloned_ws.join(".agents/skills/exp-skill/SKILL.md"))
            .unwrap()
            .contains("EXPORT_PLUGIN=1")
    );

    // Replace reconciles exact desired state and refreshes bound projections.
    let source_ws = env.create_git_workspace("ws-plugin-source");
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&source_ws)
        .args(["shift", "source"])
        .assert()
        .success();
    let mut updated = parsed.clone();
    updated["skills"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["name"].as_str() != Some("manual-export"));
    updated["rules"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["slug"].as_str() != Some("manual-export-rule"));
    let updated_path = project.join("updated.toml");
    fs::write(&updated_path, toml::to_string_pretty(&updated).unwrap()).unwrap();
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "create",
            "--from-file",
            updated_path.to_str().unwrap(),
            "--name",
            "source",
            "--replace",
        ])
        .assert()
        .success();
    let replaced = parse_toml_file(&env.reality_manifest_path("source"));
    assert!(!replaced["skills"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["name"].as_str() == Some("manual-export")));
    assert!(replaced["skills"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["name"].as_str() == Some("exp-skill")));
    assert!(replaced["subagents"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["name"].as_str() == Some("exp-agent")));
    assert!(!source_ws.join(".agents/skills/manual-export").exists());
    assert!(!source_ws
        .join(".agents/rules/manual-export-rule.md")
        .exists());
    assert!(is_symlink(&source_ws.join(".agents/skills/exp-skill")));
    assert!(is_symlink(&source_ws.join(".agents/agents/exp-agent.md")));

    // Strict portable schema validation for plugin Sources.
    let schema_cases: Vec<(&str, String, Vec<&str>)> = vec![
        (
            "plugin-missing-location",
            "name = \"bad\"\n\n[[sources]]\nid = \"s\"\nkind = \"plugin\"\n".to_string(),
            vec!["exactly one of url or path"],
        ),
        (
            "plugin-both-locations",
            "name = \"bad\"\n\n[[sources]]\nid = \"s\"\nkind = \"plugin\"\nurl = \"https://example.com/r.git\"\npath = \"/tmp/r\"\n".to_string(),
            vec!["exactly one of url or path"],
        ),
        (
            "plugin-unknown-field",
            "name = \"bad\"\n\n[[sources]]\nid = \"s\"\nkind = \"plugin\"\nurl = \"https://example.com/r.git\"\nrevision = \"deadbeef\"\n".to_string(),
            vec!["unknown field 'revision'"],
        ),
        (
            "plugin-traversal-subpath",
            "name = \"bad\"\n\n[[sources]]\nid = \"s\"\nkind = \"plugin\"\nurl = \"https://example.com/r.git\"\nsubpath = \"../evil\"\n".to_string(),
            vec!["path traversal"],
        ),
        (
            "plugin-invalid-component",
            "name = \"bad\"\n\n[[sources]]\nid = \"s\"\nkind = \"plugin\"\nurl = \"https://example.com/r.git\"\ncomponents = [\"-bad\"]\n".to_string(),
            vec!["component filter"],
        ),
        (
            "plugin-unknown-source-ref",
            "name = \"bad\"\n\n[[skills]]\nname = \"x\"\nkind = \"source\"\nsource = \"missing\"\n".to_string(),
            vec!["unknown source 'missing'"],
        ),
    ];
    for (label, body, needles) in schema_cases {
        let path = project.join(format!("{label}.toml"));
        fs::write(&path, body).unwrap();
        let target = format!("target-{label}");
        let failed = env
            .rlt()
            .args([
                "create",
                "target-never",
                "--from-file",
                path.to_str().unwrap(),
                "--name",
                &target,
            ])
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr).to_string();
        for needle in needles {
            assert!(
                stderr.contains(needle),
                "{label}: expected '{needle}' in stderr:\n{stderr}"
            );
        }
        assert!(!env.reality_manifest_path(&target).exists(), "{label}");
    }
}

#[test]
fn local_plugin_exports_relative_path_and_imports_from_any_working_directory() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("local-plugin-portable");
    let bundle = project.join("plugins/local-plugin");
    fs::create_dir_all(&bundle).unwrap();
    fs::write(bundle.join("plugin.json"), r#"{"name":"local-portable"}"#).unwrap();
    write_skill(
        &bundle.join("skills/local-portable-skill"),
        "local-portable-skill",
        "Local portable skill",
        "# Local Portable Skill\n\nLocal body.",
    );
    write_rule(
        &bundle.join("rules/local-portable-rule.md"),
        "# Local Portable Rule\n\nLocal rule.\n",
    );
    env.rlt()
        .args(["create", "portable-src"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&project)
        .args([
            "plugin",
            "add",
            "plugins/local-plugin",
            "--reality",
            "portable-src",
        ])
        .assert()
        .success();
    let manifest_path = project.join("portable.toml");
    env.rlt()
        .args([
            "export",
            "portable-src",
            "--output",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .success();
    let exported = fs::read_to_string(&manifest_path).unwrap();
    let parsed: toml::Value = toml::from_str(&exported).unwrap();
    let source = &parsed["sources"][0];
    assert_eq!(source["kind"].as_str(), Some("plugin"));
    assert_eq!(
        source["path"].as_str(),
        Some("plugins/local-plugin"),
        "local plugin path should be portable relative to the manifest"
    );
    // Import from an unrelated working directory: relative path resolves from manifest dir.
    env.rlt()
        .current_dir(&env.home)
        .args([
            "create",
            "portable-imported",
            "--from-file",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .success();
    let ws = env.create_git_workspace("ws-local-portable");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "portable-imported"])
        .assert()
        .success();
    assert!(is_symlink(&ws.join(".agents/skills/local-portable-skill")));
    assert!(is_symlink(&ws.join(".agents/rules/local-portable-rule.md")));
}
