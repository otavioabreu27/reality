mod common;

use std::fs;

use common::{is_symlink, parse_json, parse_toml_file, write_subagent, write_text_file, TestEnv};
use predicates::prelude::*;
use serde_json::Value;

const CANONICAL_STORED: &str =
    "---\nname: demo-agent\ndescription: Demo agent\n---\n\n# Demo Agent\n\nReview carefully.\n";

#[test]
fn subagent_add_list_remove_stores_canonical_definition_and_rejects_duplicates() {
    let env = TestEnv::new();
    env.rlt().args(["create", "work"]).assert().success();

    let source = write_text_file(
        &env.home.join("demo-source.md"),
        "---\nname: demo-agent\ndescription: Demo agent\nmodel: claude-sonnet-4\nis_background: true\ntools:\n  - Read\n  - Grep\n---\n\n# Demo Agent\n\nReview carefully.\n",
    );

    let add = env
        .rlt()
        .args(["subagent", "add"])
        .arg(&source)
        .args(["--reality", "work", "--json"])
        .assert()
        .success();
    let payload: Value = parse_json(&add.get_output().stdout);
    assert_eq!(payload["reality"], "work");
    assert_eq!(payload["reconciled_workspaces"], 0);
    assert_eq!(payload["reconciled_global"], false);
    assert_eq!(payload["subagent"]["name"], "demo-agent");
    assert_eq!(payload["subagent"]["description"], "Demo agent");
    assert_eq!(payload["subagent"]["source"]["kind"], "manual");
    assert!(payload["subagent"]["source"]["content_hash"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));

    // Stored copy is canonicalized: vendor-specific frontmatter fields are dropped.
    let stored = env
        .data_home
        .join("reality/realities/work/subagents/demo-agent.md");
    assert!(stored.is_file(), "expected stored subagent copy");
    assert_eq!(fs::read_to_string(&stored).unwrap(), CANONICAL_STORED);

    // Internal manifest records the subagent entry with safe source provenance.
    let manifest = parse_toml_file(&env.reality_manifest_path("work"));
    let subagents = manifest["subagents"].as_array().expect("subagents array");
    assert_eq!(subagents.len(), 1);
    assert_eq!(subagents[0]["name"].as_str(), Some("demo-agent"));
    assert_eq!(subagents[0]["description"].as_str(), Some("Demo agent"));
    assert_eq!(subagents[0]["source"]["kind"].as_str(), Some("manual"));
    assert_eq!(
        subagents[0]["source"]["origin"].as_str(),
        Some(
            source
                .canonicalize()
                .unwrap()
                .display()
                .to_string()
                .as_str()
        )
    );

    // List human and JSON outputs report the canonical subagent.
    env.rlt()
        .args(["subagent", "list", "--reality", "work"])
        .assert()
        .success()
        .stdout(predicate::str::contains("demo-agent"))
        .stdout(predicate::str::contains("[manual]"))
        .stdout(predicate::str::contains("Demo agent"));
    let list = env
        .rlt()
        .args(["subagent", "list", "--reality", "work", "--json"])
        .assert()
        .success();
    let listed: Value = parse_json(&list.get_output().stdout);
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["name"], "demo-agent");
    assert_eq!(listed[0]["source"]["kind"], "manual");

    let reality_list = env.rlt().args(["list", "--json"]).assert().success();
    let realities: Value = parse_json(&reality_list.get_output().stdout);
    assert_eq!(realities[0]["name"], "work");
    assert_eq!(realities[0]["subagents"], 1);
    env.rlt()
        .args(["list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("1 subagents"));

    // Adding a duplicate name is rejected and leaves the manifest and store untouched.
    let duplicate = write_subagent(
        &env.home.join("duplicate.md"),
        "demo-agent",
        "Duplicate",
        "Different body.",
    );
    let manifest_before = fs::read_to_string(env.reality_manifest_path("work")).unwrap();
    env.rlt()
        .args(["subagent", "add"])
        .arg(&duplicate)
        .args(["--reality", "work"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
    assert_eq!(
        fs::read_to_string(env.reality_manifest_path("work")).unwrap(),
        manifest_before
    );
    assert_eq!(fs::read_to_string(&stored).unwrap(), CANONICAL_STORED);

    // Removing deletes the stored copy and the manifest entry.
    let remove = env
        .rlt()
        .args([
            "subagent",
            "remove",
            "demo-agent",
            "--reality",
            "work",
            "--json",
        ])
        .assert()
        .success();
    let removed: Value = parse_json(&remove.get_output().stdout);
    assert_eq!(removed["reality"], "work");
    assert_eq!(removed["removed"], "demo-agent");
    assert!(
        !stored.exists(),
        "removing a stored subagent cleans its copy"
    );
    let manifest_after = parse_toml_file(&env.reality_manifest_path("work"));
    assert_eq!(manifest_after["subagents"].as_array().unwrap().len(), 0);

    env.rlt()
        .args(["subagent", "list", "--reality", "work"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No subagents"));

    env.rlt()
        .args(["subagent", "remove", "missing", "--reality", "work"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("not found"));
}

#[test]
fn subagent_add_editable_links_source_and_preserves_it_on_remove() {
    let env = TestEnv::new();
    env.rlt().args(["create", "work"]).assert().success();

    let source = write_subagent(
        &env.home.join("editable.md"),
        "editable-agent",
        "Editable agent",
        "# Editable\n\nOriginal body.",
    );
    let add = env
        .rlt()
        .args(["subagent", "add"])
        .arg(&source)
        .args(["--reality", "work", "--editable", "--json"])
        .assert()
        .success();
    let payload: Value = parse_json(&add.get_output().stdout);
    assert_eq!(payload["subagent"]["source"]["kind"], "editable");
    assert_eq!(
        payload["subagent"]["source"]["path"],
        source.canonicalize().unwrap().display().to_string()
    );
    let rendered = env
        .data_home
        .join("reality/realities/work/subagents/editable-agent.md");
    assert!(rendered.is_file());
    assert_eq!(
        fs::read_to_string(&rendered).unwrap(),
        "---\nname: editable-agent\ndescription: Editable agent\n---\n\n# Editable\n\nOriginal body.\n"
    );

    let list = env
        .rlt()
        .args(["subagent", "list", "--reality", "work", "--json"])
        .assert()
        .success();
    let listed: Value = parse_json(&list.get_output().stdout);
    assert_eq!(listed[0]["source"]["kind"], "editable");

    // Editable Subagents require the canonical entry name to match frontmatter.
    let mismatch = env
        .rlt()
        .args(["subagent", "add"])
        .arg(&source)
        .args([
            "--reality",
            "work",
            "--editable",
            "--name",
            "different-name",
        ])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&mismatch.get_output().stderr).to_string();
    assert!(
        stderr.contains("does not match frontmatter name"),
        "{stderr}"
    );

    env.rlt()
        .args(["subagent", "remove", "editable-agent", "--reality", "work"])
        .assert()
        .success();
    assert!(source.is_file(), "editable source must never be deleted");
    assert!(
        !rendered.exists(),
        "removal cleans the rendered editable copy"
    );
}

#[test]
fn subagent_validation_rejects_malformed_definitions_without_mutation() {
    let env = TestEnv::new();
    env.rlt().args(["create", "work"]).assert().success();
    let manifest_before = fs::read_to_string(env.reality_manifest_path("work")).unwrap();

    let cases: Vec<(&str, &str, &str)> = vec![
        ("missing-frontmatter", "# Just a body\n", "frontmatter"),
        (
            "missing-name",
            "---\ndescription: No name\n---\n\nBody.\n",
            "name",
        ),
        (
            "missing-description",
            "---\nname: demo\n---\n\nBody.\n",
            "description",
        ),
        (
            "empty-description",
            "---\nname: demo\ndescription: \"\"\n---\n\nBody.\n",
            "description",
        ),
        (
            "empty-body",
            "---\nname: demo\ndescription: Demo\n---\n\n   \n",
            "body",
        ),
        (
            "unsafe-name",
            "---\nname: ../escape\ndescription: Demo\n---\n\nBody.\n",
            "invalid subagent name",
        ),
        (
            "name-too-long",
            "---\nname: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\ndescription: Demo\n---\n\nBody.\n",
            "64 characters",
        ),
        (
            "missing-closing-delimiter",
            "---\nname: demo\ndescription: Demo\n\nBody.\n",
            "closing",
        ),
    ];

    for (label, content, expected_error) in cases {
        let source = write_text_file(&env.home.join(format!("{label}.md")), content);
        let out = env
            .rlt()
            .args(["subagent", "add"])
            .arg(&source)
            .args(["--reality", "work"])
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(
            stderr.contains(expected_error),
            "case {label} expected error containing '{expected_error}', got: {stderr}"
        );
    }

    assert_eq!(
        fs::read_to_string(env.reality_manifest_path("work")).unwrap(),
        manifest_before
    );
    assert!(!env
        .data_home
        .join("reality/realities/work/subagents")
        .exists());
}

#[test]
fn subagent_add_name_override_and_multiline_description_normalize() {
    let env = TestEnv::new();
    env.rlt().args(["create", "work"]).assert().success();

    let source = write_text_file(
        &env.home.join("override.md"),
        "---\nname: original-name\ndescription: >-\n  Reviews pull requests\n  for safety.\nmodel: gpt-5\n---\n\n# Reviewer\n\nCheck every diff.\n",
    );
    env.rlt()
        .args(["subagent", "add"])
        .arg(&source)
        .args(["--reality", "work", "--name", "renamed-agent"])
        .assert()
        .success();

    let stored = env
        .data_home
        .join("reality/realities/work/subagents/renamed-agent.md");
    assert_eq!(
        fs::read_to_string(&stored).unwrap(),
        "---\nname: renamed-agent\ndescription: Reviews pull requests for safety.\n---\n\n# Reviewer\n\nCheck every diff.\n"
    );

    let bad = write_subagent(
        &env.home.join("bad-override.md"),
        "another",
        "Another",
        "Body.",
    );
    env.rlt()
        .args(["subagent", "add"])
        .arg(&bad)
        .args(["--reality", "work", "--name", "bad name"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid subagent name"));
}

#[test]
fn subagent_commands_require_current_reality_guidance() {
    let env = TestEnv::new();
    let unset = env.create_plain_workspace("unset");
    let source = write_subagent(
        &env.home.join("orphan.md"),
        "orphan-agent",
        "Orphan",
        "Body.",
    );

    for args in [
        vec![
            "subagent".to_string(),
            "add".to_string(),
            source.display().to_string(),
        ],
        vec!["subagent".to_string(), "list".to_string()],
        vec![
            "subagent".to_string(),
            "remove".to_string(),
            "orphan-agent".to_string(),
        ],
    ] {
        let out = env.rlt().current_dir(&unset).args(&args).assert().failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(stderr.contains("rlt shift"), "{stderr}");
        assert!(stderr.contains("--reality"), "{stderr}");
        assert!(stderr.contains("Current Reality"), "{stderr}");
    }
}

#[test]
fn subagent_add_and_remove_fan_out_to_bound_workspaces() {
    let env = TestEnv::new();
    let ws_a = env.create_git_workspace("sub-ws-a");
    let ws_b = env.create_git_workspace("sub-ws-b");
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

    let source = write_subagent(
        &env.home.join("fanout.md"),
        "fanout-agent",
        "Fanout agent",
        "# Fanout\n\nBody.",
    );
    env.rlt()
        .args(["subagent", "add"])
        .arg(&source)
        .args(["--reality", "shared", "--json"])
        .assert()
        .success();

    for ws in [&ws_a, &ws_b] {
        assert!(is_symlink(&ws.join(".claude/agents/fanout-agent.md")));
        assert!(is_symlink(&ws.join(".gemini/agents/fanout-agent.md")));
        assert!(ws.join(".codex/agents/fanout-agent.toml").is_file());
        env.assert_git_clean(ws);
    }

    env.rlt()
        .args(["subagent", "remove", "fanout-agent", "--reality", "shared"])
        .assert()
        .success();
    for ws in [&ws_a, &ws_b] {
        assert!(ws
            .join(".claude/agents/fanout-agent.md")
            .symlink_metadata()
            .is_err());
        assert!(!ws.join(".codex/agents/fanout-agent.toml").exists());
        env.assert_git_clean(ws);
    }
}

const ALL_TARGETS: [&str; 6] = ["agents", "claude", "codex", "gemini", "deepseek", "cursor"];

fn create_subagent_reality(env: &TestEnv, reality: &str, name: &str) -> (String, String) {
    let source = write_text_file(
        &env.home.join(format!("{reality}-{name}-source.md")),
        &format!(
            "---\nname: {name}\ndescription: Demo agent\nmodel: claude-sonnet-4\nis_background: true\n---\n\n# Demo Agent\n\nReview carefully.\n"
        ),
    );
    env.rlt().args(["create", reality]).assert().success();
    env.rlt()
        .args(["subagent", "add"])
        .arg(&source)
        .args(["--reality", reality])
        .assert()
        .success();
    (
        name.to_string(),
        source.canonicalize().unwrap().display().to_string(),
    )
}

#[test]
fn subagent_target_matrix_projects_native_markdown_and_codex_toml_with_inventory() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("sub-matrix");
    let unrelated = ws.join(".claude/agents/unrelated.md");
    fs::create_dir_all(unrelated.parent().unwrap()).unwrap();
    fs::write(&unrelated, "# Unrelated\n").unwrap();
    env.git(&ws, &["add", ".claude/agents/unrelated.md"]);
    env.git(&ws, &["commit", "-m", "track unrelated agent"]);

    let (name, origin) = create_subagent_reality(&env, "matrix", "demo-agent");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "matrix"])
        .assert()
        .success();

    let markdown_targets = [
        (".agents/agents/demo-agent.md", "agents"),
        (".claude/agents/demo-agent.md", "claude"),
        (".gemini/agents/demo-agent.md", "gemini"),
        (".deepseek/agents/demo-agent.md", "deepseek"),
        (".cursor/agents/demo-agent.md", "cursor"),
    ];
    let stored = env
        .data_home
        .join("reality/realities/matrix/subagents/demo-agent.md");
    for (rel, target) in markdown_targets {
        let path = ws.join(rel);
        assert!(is_symlink(&path), "{target} subagent must be a symlink");
        assert_eq!(
            fs::read_link(&path).unwrap(),
            stored.canonicalize().unwrap()
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            CANONICAL_STORED,
            "{target} Markdown output must match canonical frontmatter + body"
        );
    }

    let toml_path = ws.join(".codex/agents/demo-agent.toml");
    assert!(toml_path.is_file());
    assert!(!is_symlink(&toml_path));
    let toml_raw = fs::read_to_string(&toml_path).unwrap();
    assert_eq!(
        toml_raw,
        "# Generated by rlt (managed codex subagent). Do not commit.\nname = \"demo-agent\"\ndescription = \"Demo agent\"\ndeveloper_instructions = \"\"\"\n# Demo Agent\n\nReview carefully.\"\"\"\n"
    );
    let parsed: toml::Value = toml::from_str(&toml_raw).expect("valid codex subagent TOML");
    assert_eq!(parsed["name"].as_str(), Some(name.as_str()));
    assert_eq!(parsed["description"].as_str(), Some("Demo agent"));
    assert_eq!(
        parsed["developer_instructions"].as_str(),
        Some("# Demo Agent\n\nReview carefully.")
    );
    assert!(parsed.get("is_background").is_none());
    assert!(parsed.get("model").is_none());

    let expected_projected = vec![
        ".agents/agents/demo-agent.md".to_string(),
        ".claude/agents/demo-agent.md".to_string(),
        ".gemini/agents/demo-agent.md".to_string(),
        ".deepseek/agents/demo-agent.md".to_string(),
        ".cursor/agents/demo-agent.md".to_string(),
        ".codex/agents/demo-agent.toml".to_string(),
    ];
    let status = common::workspace_status(&env, &ws);
    assert_eq!(status["targets"], serde_json::json!(ALL_TARGETS));
    assert_eq!(
        status["projected_paths"],
        serde_json::json!(expected_projected)
    );
    assert_eq!(status["collisions"], serde_json::json!([]));
    let subagent_status = &status["subagents"][0];
    assert_eq!(subagent_status["name"], "demo-agent");
    assert_eq!(subagent_status["description"], "Demo agent");
    assert_eq!(subagent_status["source_kind"], "manual");
    assert_eq!(subagent_status["source_path"], origin);
    assert!(subagent_status["content_hash"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert_eq!(
        subagent_status["target_paths"],
        serde_json::json!([
            ".agents/agents/demo-agent.md",
            ".claude/agents/demo-agent.md",
            ".codex/agents/demo-agent.toml",
            ".gemini/agents/demo-agent.md",
            ".deepseek/agents/demo-agent.md",
            ".cursor/agents/demo-agent.md",
        ])
    );

    let status_human = env
        .rlt()
        .current_dir(&ws)
        .args(["status"])
        .assert()
        .success();
    let status_text = String::from_utf8_lossy(&status_human.get_output().stdout).to_string();
    assert!(status_text.contains("Subagents:"), "{status_text}");
    assert!(status_text.contains("demo-agent"), "{status_text}");
    assert!(
        status_text.contains(".codex/agents/demo-agent.toml"),
        "{status_text}"
    );

    let packages = env
        .rlt()
        .current_dir(&ws)
        .args(["packages", "--json"])
        .assert()
        .success();
    let packages_json = parse_json(&packages.get_output().stdout);
    let packages = packages_json.as_array().expect("packages array");
    assert_eq!(packages.len(), 1);
    assert_eq!(packages[0]["content_type"], "subagent");
    assert_eq!(packages[0]["name"], "demo-agent");
    assert_eq!(packages[0]["description"], "Demo agent");
    assert_eq!(packages[0]["source_kind"], "manual");
    assert_eq!(packages[0]["source_path"], origin);
    assert!(packages[0]["content_hash"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert_eq!(packages[0]["provenance"]["kind"], "manual");
    assert_eq!(packages[0]["provenance"]["origin"], origin);
    assert_eq!(
        packages[0]["target_paths"],
        serde_json::json!([
            ".agents/agents/demo-agent.md",
            ".claude/agents/demo-agent.md",
            ".codex/agents/demo-agent.toml",
            ".gemini/agents/demo-agent.md",
            ".deepseek/agents/demo-agent.md",
            ".cursor/agents/demo-agent.md",
        ])
    );

    let packages_human = env
        .rlt()
        .current_dir(&ws)
        .args(["packages"])
        .assert()
        .success();
    let packages_text = String::from_utf8_lossy(&packages_human.get_output().stdout).to_string();
    assert!(packages_text.contains("demo-agent"), "{packages_text}");
    assert!(packages_text.contains("subagent:manual"), "{packages_text}");
    assert!(
        packages_text.contains(".codex/agents/demo-agent.toml"),
        "{packages_text}"
    );

    let doctor = env
        .rlt()
        .current_dir(&ws)
        .args(["doctor", "--json"])
        .assert()
        .success();
    let doctor_report = parse_json(&doctor.get_output().stdout);
    assert_eq!(doctor_report["healthy"], true);
    let findings = doctor_report["findings"].as_array().unwrap();
    assert!(findings
        .iter()
        .any(|f| f["code"] == "subagent_source_ok" && f["scope"] == "reality:matrix"));
    assert!(findings.iter().any(|f| f["code"] == "symlink_ok"
        && f["message"]
            .as_str()
            .unwrap()
            .contains(".claude/agents/demo-agent.md")));
    assert!(findings.iter().any(|f| f["code"] == "codex_subagent_ok"
        && f["message"]
            .as_str()
            .unwrap()
            .contains(".codex/agents/demo-agent.toml")));

    env.assert_git_clean(&ws);
    let exclude = env.read_git_exclude(&ws);
    for path in &expected_projected {
        assert!(
            exclude.contains(&format!("/{path}")),
            "exclude must contain /{path}: {exclude}"
        );
    }

    // Removal unprojects every generated file/symlink and only the managed excludes lines.
    env.rlt().args(["off"]).current_dir(&ws).assert().success();
    for path in &expected_projected {
        assert!(!ws.join(path).exists(), "off must remove '{path}'");
    }
    assert!(unrelated.is_file(), "unrelated files must remain untouched");
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "# Unrelated\n");
    assert!(!env
        .read_git_exclude(&ws)
        .contains("# >>> rlt managed projection"));
    env.assert_git_clean(&ws);
}

#[test]
fn subagent_target_subset_and_global_scope_projection_and_cleanup() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("sub-subset");
    let outside = env.create_plain_workspace("sub-outside");
    let (_, _) = create_subagent_reality(&env, "subset", "demo-agent");

    env.rlt()
        .current_dir(&ws)
        .args(["shift", "subset", "--target", "claude"])
        .assert()
        .success();
    let status = common::workspace_status(&env, &ws);
    assert_eq!(status["targets"], serde_json::json!(["claude"]));
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([".claude/agents/demo-agent.md"])
    );
    assert_eq!(
        status["subagents"][0]["target_paths"],
        serde_json::json!([".claude/agents/demo-agent.md"])
    );
    assert!(is_symlink(&ws.join(".claude/agents/demo-agent.md")));
    assert!(!ws.join(".gemini").exists());
    assert!(!ws.join(".codex").exists());

    env.rlt()
        .current_dir(&ws)
        .args(["shift", "subset", "--target", "codex"])
        .assert()
        .success();
    let status = common::workspace_status(&env, &ws);
    assert_eq!(status["targets"], serde_json::json!(["codex"]));
    assert_eq!(
        status["projected_paths"],
        serde_json::json!([".codex/agents/demo-agent.toml"])
    );
    assert!(!ws
        .join(".claude/agents/demo-agent.md")
        .symlink_metadata()
        .is_ok());
    assert!(ws.join(".codex/agents/demo-agent.toml").is_file());
    env.assert_git_clean(&ws);

    // Global Scope projects Markdown symlinks plus Codex TOML and cleans them on off.
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "subset", "--global"])
        .assert()
        .success();
    let global = common::global_status(&env);
    let expected_global = serde_json::json!([
        ".agents/agents/demo-agent.md",
        ".claude/agents/demo-agent.md",
        ".gemini/agents/demo-agent.md",
        ".deepseek/agents/demo-agent.md",
        ".cursor/agents/demo-agent.md",
        ".codex/agents/demo-agent.toml",
    ]);
    assert_eq!(global["projected_paths"], expected_global);
    assert_eq!(global["subagents"][0]["name"], "demo-agent");
    assert_eq!(
        global["subagents"][0]["target_paths"],
        serde_json::json!([
            ".agents/agents/demo-agent.md",
            ".claude/agents/demo-agent.md",
            ".codex/agents/demo-agent.toml",
            ".gemini/agents/demo-agent.md",
            ".deepseek/agents/demo-agent.md",
            ".cursor/agents/demo-agent.md",
        ])
    );
    for rel in [
        ".agents/agents/demo-agent.md",
        ".claude/agents/demo-agent.md",
        ".gemini/agents/demo-agent.md",
        ".deepseek/agents/demo-agent.md",
        ".cursor/agents/demo-agent.md",
    ] {
        assert!(is_symlink(&env.home.join(rel)), "missing global {rel}");
    }
    assert!(env.home.join(".codex/agents/demo-agent.toml").is_file());

    env.rlt()
        .current_dir(&outside)
        .args(["shift", "subset", "--global", "--target", "claude"])
        .assert()
        .success();
    let global = common::global_status(&env);
    assert_eq!(
        global["projected_paths"],
        serde_json::json!([".claude/agents/demo-agent.md"])
    );
    assert_eq!(
        global["subagents"][0]["target_paths"],
        serde_json::json!([".claude/agents/demo-agent.md"])
    );
    assert!(!env.home.join(".agents/agents/demo-agent.md").exists());
    assert!(!env.home.join(".codex/agents/demo-agent.toml").exists());

    env.rlt().args(["off", "--global"]).assert().success();
    assert!(!env.home.join(".claude/agents/demo-agent.md").exists());
    let global = common::global_status(&env);
    assert_eq!(global["subagents"], serde_json::json!([]));
}

#[test]
fn subagent_projection_collisions_are_non_destructive_and_reported() {
    // Repository-tracked destination is never overwritten.
    let env = TestEnv::new();
    let tracked_ws = env.create_git_workspace("sub-tracked");
    let tracked_path = tracked_ws.join(".claude/agents/demo-agent.md");
    fs::create_dir_all(tracked_path.parent().unwrap()).unwrap();
    fs::write(&tracked_path, "# Repo-owned agent\n").unwrap();
    env.git(&tracked_ws, &["add", "."]);
    env.git(&tracked_ws, &["commit", "-m", "track agent"]);
    let (_, _) = create_subagent_reality(&env, "collide", "demo-agent");

    env.rlt()
        .current_dir(&tracked_ws)
        .args(["shift", "collide"])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(&tracked_path).unwrap(),
        "# Repo-owned agent\n"
    );
    assert!(is_symlink(&tracked_ws.join(".gemini/agents/demo-agent.md")));
    assert!(tracked_ws.join(".codex/agents/demo-agent.toml").is_file());
    let status = common::workspace_status(&env, &tracked_ws);
    let collisions: Vec<&str> = status["collisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(collisions
        .iter()
        .any(|c| c.starts_with(".claude/agents/demo-agent.md:") && c.contains("tracked in Git")));
    let doctor = env
        .rlt()
        .current_dir(&tracked_ws)
        .args(["doctor", "--json"])
        .assert()
        .success();
    let report = parse_json(&doctor.get_output().stdout);
    assert!(report["findings"].as_array().unwrap().iter().any(|f| {
        f["code"] == "git_tracked_collision"
            && f["status"] == "warning"
            && f["message"]
                .as_str()
                .unwrap()
                .contains(".claude/agents/demo-agent.md")
    }));
    env.assert_git_clean(&tracked_ws);

    // Unmanaged generated-file and Markdown destinations are preserved and reported.
    let unmanaged_ws = env.create_plain_workspace("sub-unmanaged");
    let unmanaged_toml = unmanaged_ws.join(".codex/agents/demo-agent.toml");
    fs::create_dir_all(unmanaged_toml.parent().unwrap()).unwrap();
    fs::write(&unmanaged_toml, "# manual codex config\n").unwrap();
    let unmanaged_md = unmanaged_ws.join(".gemini/agents/demo-agent.md");
    fs::create_dir_all(unmanaged_md.parent().unwrap()).unwrap();
    fs::write(&unmanaged_md, "# manual gemini agent\n").unwrap();

    let out = env
        .rlt()
        .current_dir(&unmanaged_ws)
        .args(["shift", "collide"])
        .assert()
        .success();
    let stderr = String::from_utf8_lossy(&out.get_output().stderr);
    assert!(stderr.contains(".codex/agents/demo-agent.toml"), "{stderr}");
    assert!(stderr.contains(".gemini/agents/demo-agent.md"), "{stderr}");
    assert_eq!(
        fs::read_to_string(&unmanaged_toml).unwrap(),
        "# manual codex config\n"
    );
    assert_eq!(
        fs::read_to_string(&unmanaged_md).unwrap(),
        "# manual gemini agent\n"
    );
    assert!(unmanaged_ws
        .join(".claude/agents/demo-agent.md")
        .is_symlink());
    let status = common::workspace_status(&env, &unmanaged_ws);
    let collisions: Vec<&str> = status["collisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert!(collisions
        .iter()
        .any(|c| c.starts_with(".codex/agents/demo-agent.toml:") && c.contains("unmanaged")));
    assert!(collisions
        .iter()
        .any(|c| c.starts_with(".gemini/agents/demo-agent.md:") && c.contains("unmanaged")));

    let doctor = env
        .rlt()
        .current_dir(&unmanaged_ws)
        .args(["doctor", "--json"])
        .assert()
        .failure();
    let report = parse_json(&doctor.get_output().stdout);
    assert!(report["findings"].as_array().unwrap().iter().any(|f| {
        f["code"] == "unmanaged_codex_subagent"
            && f["status"] == "error"
            && f["message"]
                .as_str()
                .unwrap()
                .contains(".codex/agents/demo-agent.toml")
    }));
    env.rlt()
        .current_dir(&unmanaged_ws)
        .args(["doctor", "--fix"])
        .assert()
        .failure();
    assert_eq!(
        fs::read_to_string(&unmanaged_toml).unwrap(),
        "# manual codex config\n"
    );

    // Doctor detects missing/corrupt projections and --fix repairs them.
    let repair_env = TestEnv::new();
    let repair_ws = repair_env.create_git_workspace("sub-repair");
    let (_, _) = create_subagent_reality(&repair_env, "collide", "demo-agent");
    repair_env
        .rlt()
        .current_dir(&repair_ws)
        .args(["shift", "collide"])
        .assert()
        .success();
    fs::remove_file(repair_ws.join(".claude/agents/demo-agent.md")).unwrap();
    fs::remove_file(repair_ws.join(".codex/agents/demo-agent.toml")).unwrap();
    let doctor = repair_env
        .rlt()
        .current_dir(&repair_ws)
        .args(["doctor", "--json"])
        .assert()
        .failure();
    let report = parse_json(&doctor.get_output().stdout);
    assert!(report["findings"].as_array().unwrap().iter().any(|f| {
        f["code"] == "missing_symlink"
            && f["message"]
                .as_str()
                .unwrap()
                .contains(".claude/agents/demo-agent.md")
    }));
    assert!(report["findings"].as_array().unwrap().iter().any(|f| {
        f["code"] == "missing_codex_subagent"
            && f["message"]
                .as_str()
                .unwrap()
                .contains(".codex/agents/demo-agent.toml")
    }));
    repair_env
        .rlt()
        .current_dir(&repair_ws)
        .args(["doctor", "--fix"])
        .assert()
        .success();
    assert!(is_symlink(&repair_ws.join(".claude/agents/demo-agent.md")));
    assert!(repair_ws.join(".codex/agents/demo-agent.toml").is_file());
    repair_env.assert_git_clean(&repair_ws);
}

#[test]
fn subagent_editable_source_edits_refresh_markdown_and_codex_projections() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("sub-editable-ws");
    env.rlt().args(["create", "live"]).assert().success();
    let source = write_subagent(
        &env.home.join("live.md"),
        "live-agent",
        "Live agent",
        "# Live\n\nVersion one.",
    );
    env.rlt()
        .args(["subagent", "add"])
        .arg(&source)
        .args(["--reality", "live", "--editable"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "live"])
        .assert()
        .success();

    let md_path = ws.join(".claude/agents/live-agent.md");
    let toml_path = ws.join(".codex/agents/live-agent.toml");
    let rendered = env
        .data_home
        .join("reality/realities/live/subagents/live-agent.md");
    assert_eq!(
        fs::read_link(&md_path).unwrap(),
        rendered.canonicalize().unwrap()
    );
    assert!(fs::read_to_string(&md_path)
        .unwrap()
        .contains("Version one."));
    assert!(fs::read_to_string(&toml_path)
        .unwrap()
        .contains("Version one."));

    // Source edits stay editable, while target projections only ever expose canonical
    // rendered content after re-projection/refresh (never leaking vendor fields).
    fs::write(
        &source,
        "---\nname: live-agent\ndescription: Live agent\nmodel: vendor-specific\nis_background: true\ntools:\n  - Read\n---\n\n# Live\n\nVersion two.\n",
    )
    .unwrap();
    assert!(fs::read_to_string(&md_path)
        .unwrap()
        .contains("Version one."));
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "live"])
        .assert()
        .success();
    let md_raw = fs::read_to_string(&md_path).unwrap();
    assert!(md_raw.contains("Version two."), "{md_raw}");
    assert!(!md_raw.contains("model"), "{md_raw}");
    assert!(!md_raw.contains("is_background"), "{md_raw}");
    assert!(!md_raw.contains("tools"), "{md_raw}");
    let toml_raw = fs::read_to_string(&toml_path).unwrap();
    assert!(toml_raw.contains("Version two."), "{toml_raw}");
    assert!(!toml_raw.contains("model"), "{toml_raw}");
    assert!(!toml_raw.contains("is_background"), "{toml_raw}");
    env.assert_git_clean(&ws);
}

#[test]
fn subagent_help_documents_global_scope_and_completions() {
    let env = TestEnv::new();
    let top_help = env.rlt().args(["--help"]).assert().success();
    let top = String::from_utf8_lossy(&top_help.get_output().stdout).to_string();
    assert!(top.contains("subagent"), "{top}");

    for args in [
        vec!["subagent", "add", "--help"],
        vec!["subagent", "list", "--help"],
        vec!["subagent", "remove", "--help"],
    ] {
        let out = env.rlt().args(&args).assert().success();
        let text = String::from_utf8_lossy(&out.get_output().stdout).to_string();
        assert!(text.contains("--global"), "{args:?} help: {text}");
        assert!(text.contains("--reality"), "{args:?} help: {text}");
        assert!(
            text.to_lowercase().contains("global scope"),
            "{args:?} help: {text}"
        );
        assert!(text.contains("Current Reality"), "{args:?} help: {text}");
    }

    let bash = env.rlt().args(["completions", "bash"]).assert().success();
    let script = String::from_utf8_lossy(&bash.get_output().stdout).to_string();
    for marker in [
        "rlt__subcmd__subagent__subcmd__add)",
        "rlt__subcmd__subagent__subcmd__list)",
        "rlt__subcmd__subagent__subcmd__remove)",
    ] {
        assert!(
            script.contains(marker),
            "missing completion marker {marker}"
        );
    }
}

const STORED_CANONICAL: &str =
    "---\nname: stored-agent\ndescription: Stored agent\n---\n\n# Stored\n\nCanonical body.\n";

#[test]
fn subagent_export_import_reimport_and_clone_round_trip() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("subagent-project");
    fs::create_dir_all(&project).unwrap();
    let stored_source = write_text_file(
        &project.join("agents/stored.md"),
        "---\nname: stored-agent\ndescription: Stored agent\nis_background: true\ntools:\n  - Read\n---\n\n# Stored\n\nCanonical body.\n",
    );
    let editable_source = write_subagent(
        &project.join("agents/editable.md"),
        "editable-agent",
        "Editable agent",
        "# Editable\n\nLive body.",
    );

    env.rlt()
        .current_dir(&project)
        .args(["create", "work"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&project)
        .args(["subagent", "add"])
        .arg(&stored_source)
        .args(["--reality", "work"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&project)
        .args(["subagent", "add"])
        .arg(&editable_source)
        .args(["--reality", "work", "--editable"])
        .assert()
        .success();

    let exported = env
        .rlt()
        .current_dir(&project)
        .args(["export", "work"])
        .assert()
        .success();
    let stdout = String::from_utf8(exported.get_output().stdout.clone()).unwrap();
    assert!(!stdout.contains('\x1b'));
    assert!(!stdout.contains("resolved_path"));
    assert!(!stdout.contains("created_at"));
    assert!(
        !stdout.contains(env.data_home.to_str().unwrap()),
        "export must not leak internal data paths: {stdout}"
    );
    let parsed: toml::Value = toml::from_str(&stdout).expect("portable TOML");
    let subagents = parsed["subagents"].as_array().expect("portable subagents");
    assert_eq!(subagents.len(), 2);
    let stored = common::find_entry(subagents, "name", "stored-agent");
    assert_eq!(stored["kind"].as_str(), Some("manual"));
    assert_eq!(stored["description"].as_str(), Some("Stored agent"));
    assert_eq!(stored["content"].as_str(), Some(STORED_CANONICAL));
    assert!(stored["content_hash"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert!(stored.get("path").is_none());
    assert!(stored.get("origin").is_none());
    let editable = common::find_entry(subagents, "name", "editable-agent");
    assert_eq!(editable["kind"].as_str(), Some("editable"));
    assert_eq!(editable["description"].as_str(), Some("Editable agent"));
    assert_eq!(editable["path"].as_str(), Some("agents/editable.md"));
    assert!(editable.get("content").is_none());

    let manifest_path = project.join("reality.toml");
    fs::write(&manifest_path, &stdout).unwrap();

    // Import preserves canonical metadata/body/provenance.
    let imported = env
        .rlt()
        .current_dir(&project)
        .args([
            "create",
            "--from-file",
            "reality.toml",
            "--name",
            "imported",
            "--json",
        ])
        .assert()
        .success();
    let imported_json = parse_json(&imported.get_output().stdout);
    assert_eq!(imported_json["subagents"].as_array().unwrap().len(), 2);
    let imported_stored = env
        .data_home
        .join("reality/realities/imported/subagents/stored-agent.md");
    assert_eq!(
        fs::read_to_string(&imported_stored).unwrap(),
        STORED_CANONICAL
    );
    let imported_manifest = parse_toml_file(&env.reality_manifest_path("imported"));
    let imported_entries = imported_manifest["subagents"].as_array().unwrap();
    let imported_stored_entry = common::find_entry(imported_entries, "name", "stored-agent");
    assert_eq!(
        imported_stored_entry["source"]["kind"].as_str(),
        Some("manual")
    );
    assert!(imported_stored_entry["source"]["content_hash"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    let imported_editable_entry = common::find_entry(imported_entries, "name", "editable-agent");
    assert_eq!(
        imported_editable_entry["source"]["kind"].as_str(),
        Some("editable")
    );
    assert_eq!(
        imported_editable_entry["source"]["path"].as_str(),
        Some(editable_source.canonicalize().unwrap().to_str().unwrap())
    );
    let imported_editable_cache = env
        .data_home
        .join("reality/realities/imported/subagents/editable-agent.md");
    assert_eq!(
        imported_editable_entry["resolved_path"].as_str(),
        Some(
            imported_editable_cache
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
        )
    );
    assert_eq!(
        fs::read_to_string(&imported_editable_cache).unwrap(),
        "---\nname: editable-agent\ndescription: Editable agent\n---\n\n# Editable\n\nLive body.\n"
    );

    let reexported = env
        .rlt()
        .current_dir(&project)
        .args(["export", "imported"])
        .assert()
        .success();
    let reexported_toml: toml::Value =
        toml::from_str(&String::from_utf8_lossy(&reexported.get_output().stdout)).unwrap();
    assert_eq!(
        reexported_toml["subagents"], parsed["subagents"],
        "export/import round-trip must preserve canonical Subagent entries"
    );

    // Projections render imported stored and editable definitions natively.
    let ws = env.create_git_workspace("imported-ws");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "imported"])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(ws.join(".claude/agents/stored-agent.md")).unwrap(),
        STORED_CANONICAL
    );
    assert_eq!(
        fs::read_link(ws.join(".claude/agents/editable-agent.md")).unwrap(),
        imported_editable_cache.canonicalize().unwrap()
    );
    let codex = fs::read_to_string(ws.join(".codex/agents/stored-agent.toml")).unwrap();
    assert!(codex.contains("Canonical body."), "{codex}");
    assert!(env
        .read_git_exclude(&ws)
        .contains("/.codex/agents/editable-agent.toml"));

    // Clone copies stored definitions independently while sharing editable sources.
    let cloned = env
        .rlt()
        .current_dir(&env.home)
        .args(["create", "cloned", "--from", "work", "--json"])
        .assert()
        .success();
    let cloned_json = parse_json(&cloned.get_output().stdout);
    assert_eq!(cloned_json["subagents"].as_array().unwrap().len(), 2);
    let cloned_stored = env
        .data_home
        .join("reality/realities/cloned/subagents/stored-agent.md");
    assert_eq!(
        fs::read_to_string(&cloned_stored).unwrap(),
        STORED_CANONICAL
    );
    let cloned_manifest = parse_toml_file(&env.reality_manifest_path("cloned"));
    let cloned_entries = cloned_manifest["subagents"].as_array().unwrap();
    let cloned_stored_entry = common::find_entry(cloned_entries, "name", "stored-agent");
    assert_eq!(
        cloned_stored_entry["resolved_path"].as_str(),
        Some(cloned_stored.canonicalize().unwrap().to_str().unwrap())
    );
    let cloned_editable_entry = common::find_entry(cloned_entries, "name", "editable-agent");
    let cloned_editable_cache = env
        .data_home
        .join("reality/realities/cloned/subagents/editable-agent.md");
    assert_eq!(
        cloned_editable_entry["source"]["path"].as_str(),
        Some(editable_source.canonicalize().unwrap().to_str().unwrap())
    );
    assert_eq!(
        cloned_editable_entry["resolved_path"].as_str(),
        Some(
            cloned_editable_cache
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
        )
    );
    assert_eq!(
        fs::read_to_string(&cloned_editable_cache).unwrap(),
        "---\nname: editable-agent\ndescription: Editable agent\n---\n\n# Editable\n\nLive body.\n"
    );

    env.rlt()
        .args(["subagent", "remove", "stored-agent", "--reality", "cloned"])
        .assert()
        .success();
    assert!(!cloned_stored.exists());
    assert!(env
        .data_home
        .join("reality/realities/work/subagents/stored-agent.md")
        .is_file());
    let work_manifest = parse_toml_file(&env.reality_manifest_path("work"));
    assert_eq!(work_manifest["subagents"].as_array().unwrap().len(), 2);

    let cloned_ws = env.create_git_workspace("cloned-ws");
    env.rlt()
        .current_dir(&cloned_ws)
        .args(["shift", "cloned"])
        .assert()
        .success();
    assert!(!cloned_ws.join(".claude/agents/stored-agent.md").exists());
    assert!(is_symlink(
        &cloned_ws.join(".claude/agents/editable-agent.md")
    ));
    assert!(!cloned_ws.join(".codex/agents/stored-agent.toml").exists());
    assert!(cloned_ws
        .join(".codex/agents/editable-agent.toml")
        .is_file());
}

const UPDATED_MANIFEST: &str = r#"name = "work"

[[subagents]]
name = "edit-agent"
kind = "editable"
description = "Edit agent"
path = "edit-source.md"

[[subagents]]
name = "new-agent"
kind = "manual"
description = "New agent"
content = '''---
name: new-agent
description: New agent
model: gpt-5
---

# New

Updated body.
'''
content_hash = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
"#;

const INVALID_REPLACE_MANIFEST: &str = r#"name = "work"

[[subagents]]
name = "newer-agent"
kind = "manual"
description = "Newer agent"
content = '''---
name: newer-agent
description: Newer agent
---

# Newer

Should not apply.
'''

[[subagents]]
name = "broken-agent"
kind = "manual"
description = "Broken"
content = "not a valid subagent definition"
"#;

#[test]
fn subagent_manifest_replace_updates_projections_and_rolls_back_on_failure() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("replace-sub");
    env.rlt().args(["create", "work"]).assert().success();
    let old_source = write_text_file(
        &env.home.join("old.md"),
        "---\nname: old-agent\ndescription: Old agent\n---\n\n# Old\n\nOld body.\n",
    );
    let edit_source = write_subagent(
        &env.home.join("edit-source.md"),
        "edit-agent",
        "Edit agent",
        "# Edit\n\nOld editable body.",
    );
    env.rlt()
        .args(["subagent", "add"])
        .arg(&old_source)
        .args(["--reality", "work"])
        .assert()
        .success();
    env.rlt()
        .args(["subagent", "add"])
        .arg(&edit_source)
        .args(["--reality", "work", "--editable"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();
    assert!(is_symlink(&ws.join(".claude/agents/old-agent.md")));
    assert!(ws.join(".codex/agents/old-agent.toml").is_file());

    let updated_manifest = env.home.join("updated-reality.toml");
    fs::write(&updated_manifest, UPDATED_MANIFEST).unwrap();
    let replaced = env
        .rlt()
        .current_dir(&env.home)
        .args([
            "create",
            "--from-file",
            updated_manifest.to_str().unwrap(),
            "--replace",
            "--json",
        ])
        .assert()
        .success();
    let replaced_json = parse_json(&replaced.get_output().stdout);
    assert_eq!(replaced_json["subagents"].as_array().unwrap().len(), 2);

    let old_stored = env
        .data_home
        .join("reality/realities/work/subagents/old-agent.md");
    assert!(
        !old_stored.exists(),
        "replace must remove stale stored copies"
    );
    let new_stored = env
        .data_home
        .join("reality/realities/work/subagents/new-agent.md");
    assert_eq!(
        fs::read_to_string(&new_stored).unwrap(),
        "---\nname: new-agent\ndescription: New agent\n---\n\n# New\n\nUpdated body.\n",
        "imported stored content must normalize vendor frontmatter fields"
    );
    assert!(!ws
        .join(".claude/agents/old-agent.md")
        .symlink_metadata()
        .is_ok());
    assert!(!ws.join(".codex/agents/old-agent.toml").exists());
    assert_eq!(
        fs::read_to_string(ws.join(".claude/agents/new-agent.md")).unwrap(),
        "---\nname: new-agent\ndescription: New agent\n---\n\n# New\n\nUpdated body.\n"
    );
    assert!(ws.join(".codex/agents/new-agent.toml").is_file());
    assert!(is_symlink(&ws.join(".claude/agents/edit-agent.md")));
    let exclude = env.read_git_exclude(&ws);
    assert!(!exclude.contains("/.claude/agents/old-agent.md"));
    assert!(!exclude.contains("/.codex/agents/old-agent.toml"));
    assert!(exclude.contains("/.claude/agents/new-agent.md"));
    assert!(exclude.contains("/.codex/agents/new-agent.toml"));
    env.assert_git_clean(&ws);

    let status = common::workspace_status(&env, &ws);
    let subagents = status["subagents"].as_array().unwrap();
    let names: Vec<&str> = subagents
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["edit-agent", "new-agent"]);
    env.rlt()
        .current_dir(&ws)
        .args(["doctor"])
        .assert()
        .success();

    // Invalid replacement leaves the prior Reality, store, and projections intact.
    let manifest_before = fs::read_to_string(env.reality_manifest_path("work")).unwrap();
    let reality_tree_before = common::snapshot_tree(&env.data_home.join("reality/realities/work"));
    let projection_before = common::snapshot_tree(&ws);
    let invalid_manifest = env.home.join("invalid-replace.toml");
    fs::write(&invalid_manifest, INVALID_REPLACE_MANIFEST).unwrap();
    let failure = env
        .rlt()
        .current_dir(&env.home)
        .args([
            "create",
            "--from-file",
            invalid_manifest.to_str().unwrap(),
            "--replace",
        ])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failure.get_output().stderr);
    assert!(stderr.contains("subagent"), "{stderr}");
    assert_eq!(
        fs::read_to_string(env.reality_manifest_path("work")).unwrap(),
        manifest_before
    );
    assert_eq!(
        common::snapshot_tree(&env.data_home.join("reality/realities/work")),
        reality_tree_before
    );
    assert_eq!(common::snapshot_tree(&ws), projection_before);
    env.assert_git_clean(&ws);

    // A failed initial import creates no Reality and no stored projections.
    let failed_new = env
        .rlt()
        .current_dir(&env.home)
        .args([
            "create",
            "--from-file",
            invalid_manifest.to_str().unwrap(),
            "--name",
            "never-created",
        ])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failed_new.get_output().stderr);
    assert!(stderr.contains("subagent"), "{stderr}");
    assert!(!env
        .data_home
        .join("reality/realities/never-created")
        .exists());
}

#[test]
fn subagent_manifest_validation_rejects_malformed_entries_with_strict_schema() {
    let env = TestEnv::new();
    let manifest_dir = env.home.join("manifests");
    fs::create_dir_all(&manifest_dir).unwrap();
    let bad_source = write_text_file(
        &manifest_dir.join("bad-source.md"),
        "---\nname: bad-source\n---\n\nMissing description.\n",
    );
    assert!(bad_source.is_file());

    let empty_description_content = r#"content = '''---
name: valid
description: ""
---

Body.
'''"#;
    let mismatch_name_content = r#"content = '''---
name: other-name
description: Valid
---

Body.
'''"#;
    let mismatch_desc_content = r#"content = '''---
name: valid
description: Other description
---

Body.
'''"#;
    let vendor_content = r#"content = '''---
name: valid
description: Valid
model: gpt-5
---

Body.
'''"#;

    let cases: Vec<(String, String, &str)> = vec![
        (
            "unknown-top-level".to_string(),
            "name = \"x\"\nextra = \"nope\"\n".to_string(),
            "unknown field 'extra'",
        ),
        (
            "unknown-subagent-field".to_string(),
            format!(
                "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"editable\"\npath = \"valid.md\"\nextra = \"nope\"\n"
            ),
            "unknown field 'extra'",
        ),
        (
            "missing-kind".to_string(),
            "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\ncontent = \"Body\"\n".to_string(),
            "missing required field 'kind'",
        ),
        (
            "unknown-kind".to_string(),
            "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"git\"\nurl = \"https://example.com\"\n".to_string(),
            "unknown kind 'git'",
        ),
        (
            "missing-content".to_string(),
            "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"manual\"\n".to_string(),
            "missing inline content",
        ),
        (
            "empty-content".to_string(),
            "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"manual\"\ncontent = \"   \"\n".to_string(),
            "content cannot be empty",
        ),
        (
            "duplicate-subagent".to_string(),
            format!(
                "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"manual\"\n{STORED_CONTENT_A}\n\n[[subagents]]\nname = \"valid\"\nkind = \"manual\"\n{STORED_CONTENT_A}\n"
            ),
            "duplicate subagent entry",
        ),
        (
            "empty-name".to_string(),
            format!(
                "name = \"x\"\n\n[[subagents]]\nname = \"\"\nkind = \"manual\"\n{STORED_CONTENT_A}\n"
            ),
            "empty name",
        ),
        (
            "invalid-name".to_string(),
            format!(
                "name = \"x\"\n\n[[subagents]]\nname = \"../escape\"\nkind = \"manual\"\n{STORED_CONTENT_A}\n"
            ),
            "invalid subagent entry",
        ),
        (
            "store-name-mismatch".to_string(),
            format!(
                "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"manual\"\n{mismatch_name_content}\n"
            ),
            "does not match frontmatter name",
        ),
        (
            "store-description-mismatch".to_string(),
            format!(
                "name = \"x\"\n\n[[subagents]]\ndescription = \"Different\"\nname = \"valid\"\nkind = \"manual\"\n{mismatch_desc_content}\n"
            ),
            "description does not match frontmatter description",
        ),
        (
            "store-invalid-content".to_string(),
            "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"manual\"\ndescription = \"Valid\"\ncontent = \"not a valid definition\"\n".to_string(),
            "invalid canonical definition",
        ),
        (
            "store-empty-description".to_string(),
            format!(
                "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"manual\"\n{empty_description_content}\n"
            ),
            "invalid canonical definition",
        ),
        (
            "missing-editable-path".to_string(),
            "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"editable\"\n".to_string(),
            "requires path",
        ),
        (
            "missing-editable-file".to_string(),
            "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"editable\"\npath = \"missing-editable.md\"\n".to_string(),
            "does not exist",
        ),
        (
            "invalid-editable-source".to_string(),
            "name = \"x\"\n\n[[subagents]]\nname = \"bad-source\"\nkind = \"editable\"\npath = \"bad-source.md\"\n".to_string(),
            "invalid definition",
        ),
        (
            "editable-description-empty".to_string(),
            format!(
                "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"editable\"\ndescription = \"\"\npath = \"valid.md\"\n"
            ),
            "description cannot be empty",
        ),
        (
            "editable-name-mismatch".to_string(),
            "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"editable\"\npath = \"other-name.md\"\n".to_string(),
            "does not match frontmatter name",
        ),
        (
            "empty-content-hash".to_string(),
            format!(
                "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"manual\"\n{STORED_CONTENT_A}\ncontent_hash = \"\"\n"
            ),
            "content_hash cannot be empty",
        ),
        (
            "malformed-content-hash".to_string(),
            format!(
                "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"manual\"\n{STORED_CONTENT_A}\ncontent_hash = \"not-a-hash\"\n"
            ),
            "malformed content_hash",
        ),
    ];

    // Create valid editable sources for cases that reference them.
    write_subagent(&manifest_dir.join("valid.md"), "valid", "Valid", "Body.");
    write_subagent(
        &manifest_dir.join("other-name.md"),
        "different-name",
        "Different",
        "Body.",
    );

    for (label, content, expected) in cases {
        let path = manifest_dir.join(format!("{label}.toml"));
        fs::write(&path, content).unwrap();
        let out = env
            .rlt()
            .current_dir(&manifest_dir)
            .args([
                "create",
                "--from-file",
                path.to_str().unwrap(),
                "--name",
                &format!("bad-{label}"),
            ])
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(
            stderr.contains(expected),
            "case {label} expected error containing '{expected}', got: {stderr}"
        );
        assert!(
            !env.data_home
                .join(format!("reality/realities/bad-{label}"))
                .exists(),
            "case {label} must not create a Reality"
        );
    }

    // Unknown fields remain rejected when a valid subagent entry is present.
    let unknown = manifest_dir.join("unknown-with-valid.toml");
    fs::write(
        &unknown,
        format!(
            "name = \"x\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"manual\"\n{STORED_CONTENT_A}\nunknown = 1\n"
        ),
    )
    .unwrap();
    env.rlt()
        .current_dir(&manifest_dir)
        .args([
            "create",
            "--from-file",
            unknown.to_str().unwrap(),
            "--name",
            "bad-unknown",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown field 'unknown'"));

    // Vendor-specific fields inside stored content are normalized on valid import.
    let normalized = manifest_dir.join("vendor.toml");
    fs::write(
        &normalized,
        format!("name = \"vendor-import\"\n\n[[subagents]]\nname = \"valid\"\nkind = \"manual\"\ndescription = \"Valid\"\n{vendor_content}\n"),
    )
    .unwrap();
    env.rlt()
        .current_dir(&manifest_dir)
        .args([
            "create",
            "--from-file",
            normalized.to_str().unwrap(),
            "--name",
            "vendor-import",
        ])
        .assert()
        .success();
    let stored = env
        .data_home
        .join("reality/realities/vendor-import/subagents/valid.md");
    assert_eq!(
        fs::read_to_string(&stored).unwrap(),
        "---\nname: valid\ndescription: Valid\n---\n\nBody.\n"
    );
}

const STORED_CONTENT_A: &str = r#"content = '''---
name: valid
description: Valid
---

Body.
'''"#;

#[test]
fn subagent_global_scope_commands_project_refresh_and_clean_up() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("sub-global-outside");
    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&outside)
        .args(["shift", "work", "--global"])
        .assert()
        .success();
    let source = write_subagent(
        &env.home.join("global-agent.md"),
        "global-agent",
        "Global agent",
        "# Global\n\nGlobal body.",
    );
    env.rlt()
        .current_dir(&outside)
        .args(["subagent", "add"])
        .arg(&source)
        .args(["--global", "--json"])
        .assert()
        .success();

    assert!(is_symlink(&env.home.join(".claude/agents/global-agent.md")));
    assert!(env.home.join(".codex/agents/global-agent.toml").is_file());
    let global = common::global_status(&env);
    assert_eq!(global["subagents"][0]["name"], "global-agent");
    assert_eq!(
        global["subagents"][0]["target_paths"],
        serde_json::json!([
            ".agents/agents/global-agent.md",
            ".claude/agents/global-agent.md",
            ".codex/agents/global-agent.toml",
            ".gemini/agents/global-agent.md",
            ".deepseek/agents/global-agent.md",
            ".cursor/agents/global-agent.md",
        ])
    );
    let packages = env
        .rlt()
        .current_dir(&outside)
        .args(["packages", "--global", "--json"])
        .assert()
        .success();
    let packages = parse_json(&packages.get_output().stdout);
    assert_eq!(packages[0]["content_type"], "subagent");
    assert_eq!(packages[0]["name"], "global-agent");

    env.rlt()
        .current_dir(&outside)
        .args(["subagent", "remove", "global-agent", "--global"])
        .assert()
        .success();
    assert!(!env.home.join(".claude/agents/global-agent.md").exists());
    assert!(!env.home.join(".codex/agents/global-agent.toml").exists());
    let global = common::global_status(&env);
    assert_eq!(global["subagents"], serde_json::json!([]));
}

#[test]
fn subagent_global_unset_commands_fail_with_guidance() {
    let env = TestEnv::new();
    let outside = env.create_plain_workspace("sub-global-unset");
    let source = write_subagent(
        &env.home.join("global-orphan.md"),
        "global-orphan",
        "Orphan",
        "Body.",
    );
    for args in [
        vec![
            "subagent".to_string(),
            "add".to_string(),
            source.display().to_string(),
            "--global".to_string(),
        ],
        vec![
            "subagent".to_string(),
            "list".to_string(),
            "--global".to_string(),
        ],
        vec![
            "subagent".to_string(),
            "remove".to_string(),
            "global-orphan".to_string(),
            "--global".to_string(),
        ],
    ] {
        let out = env
            .rlt()
            .current_dir(&outside)
            .args(&args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&out.get_output().stderr).to_string();
        assert!(stderr.contains("--global"), "{stderr}");
        assert!(stderr.contains("Global Scope"), "{stderr}");
    }
}

#[test]
fn subagent_removal_updates_all_projections_and_preserves_remaining_content() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("sub-remove-ws");
    env.rlt().args(["create", "multi"]).assert().success();
    let keep = write_subagent(
        &env.home.join("keep.md"),
        "keep-agent",
        "Keep agent",
        "# Keep\n\nKeep body.",
    );
    let drop = write_subagent(
        &env.home.join("drop.md"),
        "drop-agent",
        "Drop agent",
        "# Drop\n\nDrop body.",
    );
    for source in [&keep, &drop] {
        env.rlt()
            .args(["subagent", "add"])
            .arg(source)
            .args(["--reality", "multi"])
            .assert()
            .success();
    }
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "multi"])
        .assert()
        .success();
    assert!(ws.join(".codex/agents/keep-agent.toml").is_file());
    assert!(ws.join(".codex/agents/drop-agent.toml").is_file());

    env.rlt()
        .current_dir(&ws)
        .args(["subagent", "remove", "drop-agent"])
        .assert()
        .success();
    for rel in [
        ".agents/agents/drop-agent.md",
        ".claude/agents/drop-agent.md",
        ".gemini/agents/drop-agent.md",
        ".deepseek/agents/drop-agent.md",
        ".cursor/agents/drop-agent.md",
        ".codex/agents/drop-agent.toml",
    ] {
        assert!(!ws.join(rel).exists(), "removed subagent projection {rel}");
    }
    for rel in [
        ".agents/agents/keep-agent.md",
        ".claude/agents/keep-agent.md",
        ".gemini/agents/keep-agent.md",
        ".deepseek/agents/keep-agent.md",
        ".cursor/agents/keep-agent.md",
        ".codex/agents/keep-agent.toml",
    ] {
        assert!(
            ws.join(rel).symlink_metadata().is_ok() || ws.join(rel).is_file(),
            "remaining subagent projection {rel}"
        );
    }
    let exclude = env.read_git_exclude(&ws);
    assert!(!exclude.contains("drop-agent"));
    assert!(exclude.contains("/.claude/agents/keep-agent.md"));
    assert!(exclude.contains("/.codex/agents/keep-agent.toml"));
    let status = common::workspace_status(&env, &ws);
    let subagents = status["subagents"].as_array().unwrap();
    assert_eq!(subagents.len(), 1);
    assert_eq!(subagents[0]["name"], "keep-agent");
    let packages = env
        .rlt()
        .current_dir(&ws)
        .args(["packages", "--json"])
        .assert()
        .success();
    let packages = parse_json(&packages.get_output().stdout);
    assert_eq!(packages.as_array().unwrap().len(), 1);
    assert_eq!(packages[0]["name"], "keep-agent");
    env.assert_git_clean(&ws);
    env.rlt()
        .current_dir(&ws)
        .args(["doctor"])
        .assert()
        .success();
}

#[test]
fn subagent_mutations_roll_back_on_render_errors() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("sub-txn-ws");
    env.rlt().args(["create", "txn"]).assert().success();
    let stored = write_subagent(
        &env.home.join("stored-txn.md"),
        "stored-txn",
        "Stored txn",
        "# Stored\n\nBody.",
    );
    let editable = write_subagent(
        &env.home.join("editable-txn.md"),
        "editable-txn",
        "Editable txn",
        "# Editable\n\nBody.",
    );
    env.rlt()
        .args(["subagent", "add"])
        .arg(&stored)
        .args(["--reality", "txn"])
        .assert()
        .success();
    env.rlt()
        .args(["subagent", "add"])
        .arg(&editable)
        .args(["--reality", "txn", "--editable"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "txn"])
        .assert()
        .success();

    // Corrupt the editable subagent source so Codex rendering fails during reconciliation.
    fs::write(
        &editable,
        "---\nname: editable-txn\n---\n\nMissing description.\n",
    )
    .unwrap();
    let manifest_before = fs::read_to_string(env.reality_manifest_path("txn")).unwrap();
    let reality_before = common::snapshot_tree(&env.data_home.join("reality/realities/txn"));
    let ws_before = common::snapshot_tree(&ws);

    let new_source = write_subagent(
        &env.home.join("new-txn.md"),
        "new-txn",
        "New txn",
        "# New\n\nBody.",
    );
    let failure = env
        .rlt()
        .args(["subagent", "add"])
        .arg(&new_source)
        .args(["--reality", "txn"])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failure.get_output().stderr).to_string();
    assert!(stderr.contains("editable-txn"), "{stderr}");
    assert_eq!(
        fs::read_to_string(env.reality_manifest_path("txn")).unwrap(),
        manifest_before
    );
    assert_eq!(
        common::snapshot_tree(&env.data_home.join("reality/realities/txn")),
        reality_before
    );
    assert_eq!(common::snapshot_tree(&ws), ws_before);

    // Removal also rolls back manifest/store changes when reconciliation fails.
    let failure = env
        .rlt()
        .args(["subagent", "remove", "stored-txn", "--reality", "txn"])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failure.get_output().stderr).to_string();
    assert!(stderr.contains("editable-txn"), "{stderr}");
    assert_eq!(
        fs::read_to_string(env.reality_manifest_path("txn")).unwrap(),
        manifest_before
    );
    assert_eq!(
        common::snapshot_tree(&env.data_home.join("reality/realities/txn")),
        reality_before
    );
    assert_eq!(common::snapshot_tree(&ws), ws_before);

    // Shift failures leave the prior projection and binding intact.
    let failure = env
        .rlt()
        .current_dir(&ws)
        .args(["shift", "txn"])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failure.get_output().stderr).to_string();
    assert!(stderr.contains("editable-txn"), "{stderr}");
    assert_eq!(common::snapshot_tree(&ws), ws_before);
}

#[test]
fn subagent_quoted_description_renders_valid_yaml_and_round_trips() {
    let env = TestEnv::new();
    env.rlt().args(["create", "quoted"]).assert().success();
    let source = write_text_file(
        &env.home.join("quoted.md"),
        "---\nname: quoted-agent\ndescription: \"Reviews code: safely\"\n---\n\n# Quoted\n\nBody.\n",
    );
    env.rlt()
        .args(["subagent", "add"])
        .arg(&source)
        .args(["--reality", "quoted"])
        .assert()
        .success();
    let stored = env
        .data_home
        .join("reality/realities/quoted/subagents/quoted-agent.md");
    assert_eq!(
        fs::read_to_string(&stored).unwrap(),
        "---\nname: quoted-agent\ndescription: \"Reviews code: safely\"\n---\n\n# Quoted\n\nBody.\n"
    );
    let ws = env.create_git_workspace("quoted-ws");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "quoted"])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(ws.join(".claude/agents/quoted-agent.md")).unwrap(),
        fs::read_to_string(&stored).unwrap()
    );
    let toml_raw = fs::read_to_string(ws.join(".codex/agents/quoted-agent.toml")).unwrap();
    let parsed: toml::Value = toml::from_str(&toml_raw).expect("valid codex TOML");
    assert_eq!(parsed["description"].as_str(), Some("Reviews code: safely"));
}

#[test]
fn subagent_doctor_reports_invalid_and_missing_editable_sources_as_json() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("doctor-sub-ws");
    env.rlt().args(["create", "doctor-sub"]).assert().success();
    let source = write_subagent(
        &env.home.join("doctor-editable.md"),
        "doctor-agent",
        "Doctor agent",
        "# Doctor\n\nBody.",
    );
    env.rlt()
        .args(["subagent", "add"])
        .arg(&source)
        .args(["--reality", "doctor-sub", "--editable"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "doctor-sub"])
        .assert()
        .success();

    fs::write(
        &source,
        "---\nname: doctor-agent\n---\n\nMissing description.\n",
    )
    .unwrap();
    let doctor = env
        .rlt()
        .current_dir(&ws)
        .args(["doctor", "--json"])
        .assert()
        .failure();
    let report = parse_json(&doctor.get_output().stdout);
    assert_eq!(report["healthy"], false);
    let findings = report["findings"].as_array().unwrap();
    assert!(findings.iter().any(|f| {
        f["code"] == "invalid_subagent_source"
            && f["status"] == "error"
            && f["path"].as_str().unwrap().contains("doctor-editable.md")
    }));
    assert!(findings
        .iter()
        .any(|f| f["code"] == "render_error" && f["status"] == "error"));

    fs::remove_file(&source).unwrap();
    let doctor = env
        .rlt()
        .current_dir(&ws)
        .args(["doctor", "--json"])
        .assert()
        .failure();
    let report = parse_json(&doctor.get_output().stdout);
    let findings = report["findings"].as_array().unwrap();
    assert!(findings
        .iter()
        .any(|f| f["code"] == "missing_editable_subagent" && f["status"] == "error"));
}
