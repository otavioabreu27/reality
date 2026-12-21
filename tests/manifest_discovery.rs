mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{
    find_entry, global_status, init_git_repo, parse_json, parse_toml_file, workspace_status,
    write_rule, write_skill, TestEnv,
};
use serde_json::Value as JsonValue;

const PROJECT_MANIFEST: &str = r##"name = "project-reality"
description = "Project Reality"

[[skills]]
name = "local-skill"
description = "Local skill"
kind = "local-store"
origin = "skills/local"

[[skills]]
name = "edit-skill"
description = "Editable skill"
kind = "editable"
path = "skills/edit"

[[rules]]
slug = "inline"
description = "Inline rule"
kind = "store"
content = "# Inline Rule\n\nInline body\n"

[[rules]]
slug = "editable-rule"
description = "Editable rule"
kind = "editable"
path = "rules/editable-rule.md"
"##;

/// Seed a project directory with local/editable sources and a project-root `reality.toml`.
fn seed_manifest_project(dir: &Path, manifest_name: &str, manifest: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    write_skill(
        &dir.join("skills/local"),
        "local-skill",
        "Local skill",
        "# Local body",
    );
    write_skill(
        &dir.join("skills/edit"),
        "edit-skill",
        "Editable skill",
        "# Editable body",
    );
    write_rule(
        &dir.join("rules/editable-rule.md"),
        "# Editable Rule\n\nEditable body\n",
    );
    let manifest_path = dir.join(manifest_name);
    fs::write(&manifest_path, manifest).unwrap();
    manifest_path
}

#[test]
fn create_dot_from_project_root_discovers_manifest_like_from_file() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("discovery-root");
    let manifest_path = seed_manifest_project(&project, "reality.toml", PROJECT_MANIFEST);

    let out = env
        .rlt()
        .current_dir(&project)
        .args(["create", "."])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&out.get_output().stdout);
    assert!(
        stdout.contains("Imported reality 'project-reality'"),
        "expected import success output, got: {stdout}"
    );
    assert!(
        stdout.contains(&manifest_path.display().to_string()) || stdout.contains("reality.toml"),
        "expected discovered manifest path in output, got: {stdout}"
    );

    let discovered_manifest = env.reality_manifest_path("project-reality");
    assert!(discovered_manifest.is_file());
    let discovered = parse_toml_file(&discovered_manifest);
    assert_eq!(discovered["name"].as_str(), Some("project-reality"));
    assert_eq!(discovered["description"].as_str(), Some("Project Reality"));

    let skills = discovered["skills"].as_array().expect("skills array");
    let local = find_entry(skills, "name", "local-skill");
    assert_eq!(local["source"]["kind"].as_str(), Some("local-store"));
    assert_eq!(
        local["source"]["origin"].as_str(),
        Some(
            project
                .join("skills/local")
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
        )
    );
    let editable = find_entry(skills, "name", "edit-skill");
    assert_eq!(editable["source"]["kind"].as_str(), Some("editable"));
    assert_eq!(
        editable["source"]["path"].as_str(),
        Some(
            project
                .join("skills/edit")
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
        )
    );

    let rules = discovered["rules"].as_array().expect("rules array");
    let inline = find_entry(rules, "slug", "inline");
    assert_eq!(inline["source"]["kind"].as_str(), Some("store"));
    let editable_rule = find_entry(rules, "slug", "editable-rule");
    assert_eq!(editable_rule["source"]["kind"].as_str(), Some("editable"));
    assert_eq!(
        editable_rule["source"]["path"].as_str(),
        Some(
            project
                .join("rules/editable-rule.md")
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
        )
    );

    // `rlt create .` behaves like `rlt create --from-file=<discovered path>`:
    // both produce the exact same portable Reality contents (apart from name).
    env.rlt()
        .args([
            "create",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--name",
            "from-file-reality",
        ])
        .assert()
        .success();
    let export = |reality: &str| -> toml::Value {
        let out = env
            .rlt()
            .current_dir(&project)
            .args(["export", reality])
            .assert()
            .success();
        toml::from_str(&String::from_utf8(out.get_output().stdout.clone()).unwrap()).unwrap()
    };
    let mut discovered_export = export("project-reality");
    let mut from_file_export = export("from-file-reality");
    for value in [&mut discovered_export, &mut from_file_export] {
        value.as_table_mut().unwrap().remove("name");
    }
    assert_eq!(discovered_export, from_file_export);

    // Creating from a manifest does not shift the Workspace or Global Scope by default.
    assert_eq!(workspace_status(&env, &project)["bound"], false);
    assert_eq!(global_status(&env)["active"], false);
}

#[test]
fn create_dot_from_nested_subdir_discovers_nearest_manifest_and_resolves_paths_from_manifest_dir() {
    let env = TestEnv::new();
    let project = env.create_git_workspace("nested-project");
    seed_manifest_project(&project, "reality.toml", PROJECT_MANIFEST);

    let nested_project = project.join("packages/app");
    let nested_manifest = PROJECT_MANIFEST.replace("project-reality", "nested-reality");
    seed_manifest_project(&nested_project, "reality.toml", &nested_manifest);
    let nested_cwd = nested_project.join("src/deep");
    fs::create_dir_all(&nested_cwd).unwrap();
    // A directory named `reality.toml` is not a manifest file and must be skipped.
    fs::create_dir_all(nested_cwd.join("reality.toml")).unwrap();

    // Nearest manifest wins over the Git-root manifest, and relative sources resolve
    // against the nested manifest's directory rather than the invocation cwd.
    env.rlt()
        .current_dir(&nested_cwd)
        .args(["create", "."])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "Imported reality 'nested-reality'",
        ));
    assert!(env.reality_manifest_path("nested-reality").is_file());
    assert!(!env.reality_manifest_path("project-reality").exists());

    let nested_runtime = parse_toml_file(&env.reality_manifest_path("nested-reality"));
    let skills = nested_runtime["skills"].as_array().unwrap();
    let editable = find_entry(skills, "name", "edit-skill");
    assert_eq!(
        editable["source"]["path"].as_str(),
        Some(
            nested_project
                .join("skills/edit")
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
        ),
        "editable path must resolve against the nested manifest directory"
    );
    let local = find_entry(skills, "name", "local-skill");
    assert_eq!(
        local["source"]["origin"].as_str(),
        Some(
            nested_project
                .join("skills/local")
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
        )
    );
    let rules = nested_runtime["rules"].as_array().unwrap();
    let editable_rule = find_entry(rules, "slug", "editable-rule");
    assert_eq!(
        editable_rule["source"]["path"].as_str(),
        Some(
            nested_project
                .join("rules/editable-rule.md")
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
        )
    );

    // From a nested subdirectory without a nearer manifest, discovery finds the
    // Git-root manifest and still resolves relative paths against the project root.
    let deep_cwd = project.join("src/deep");
    fs::create_dir_all(&deep_cwd).unwrap();
    env.rlt()
        .current_dir(&deep_cwd)
        .args(["create", "."])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "Imported reality 'project-reality'",
        ));
    let root_runtime = parse_toml_file(&env.reality_manifest_path("project-reality"));
    let skills = root_runtime["skills"].as_array().unwrap();
    let editable = find_entry(skills, "name", "edit-skill");
    assert_eq!(
        editable["source"]["path"].as_str(),
        Some(
            project
                .join("skills/edit")
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
        ),
        "editable path must resolve against the project root manifest directory"
    );
    let rules = root_runtime["rules"].as_array().unwrap();
    let editable_rule = find_entry(rules, "slug", "editable-rule");
    assert_eq!(
        editable_rule["source"]["path"].as_str(),
        Some(
            project
                .join("rules/editable-rule.md")
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
        )
    );
    assert!(!deep_cwd.join(".agents").exists());
}

#[test]
fn create_dot_stops_at_nearest_git_repository_root_boundary() {
    let env = TestEnv::new();
    let outer = env.workspaces_root.join("boundary-outer");
    fs::create_dir_all(&outer).unwrap();
    // A manifest above the Git repository root must never be discovered from inside Git.
    fs::write(outer.join("reality.toml"), "name = \"outer-reality\"\n").unwrap();

    let repo = outer.join("repo");
    init_git_repo(&env, &repo);
    let nested = repo.join("src/deep");
    fs::create_dir_all(&nested).unwrap();

    let failed = env
        .rlt()
        .current_dir(&nested)
        .args(["create", "."])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
    assert!(stderr.contains("no reality.toml found"), "{stderr}");
    assert!(stderr.contains("Git repository root"), "{stderr}");
    assert!(stderr.contains("--from-file"), "{stderr}");
    assert!(!env.reality_manifest_path("outer-reality").exists());
    let list = env.rlt().args(["list", "--json"]).assert().success();
    assert_eq!(parse_json(&list.get_output().stdout), serde_json::json!([]));

    // The Git repository root itself is within the search boundary.
    fs::write(repo.join("reality.toml"), "name = \"repo-reality\"\n").unwrap();
    env.rlt()
        .current_dir(&nested)
        .args(["create", "."])
        .assert()
        .success()
        .stdout(predicates::str::contains("Imported reality 'repo-reality'"));
    assert!(env.reality_manifest_path("repo-reality").is_file());

    // Outside Git, discovery walks ancestors up to the filesystem root.
    let plain_outer = env.workspaces_root.join("plain-outer");
    fs::create_dir_all(&plain_outer).unwrap();
    fs::write(
        plain_outer.join("reality.toml"),
        "name = \"plain-outer-reality\"\n",
    )
    .unwrap();
    let plain_nested = plain_outer.join("a/b/c");
    fs::create_dir_all(&plain_nested).unwrap();
    env.rlt()
        .current_dir(&plain_nested)
        .args(["create", "."])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "Imported reality 'plain-outer-reality'",
        ));
    assert!(env.reality_manifest_path("plain-outer-reality").is_file());
}

#[test]
fn create_empty_with_shift_binds_workspace_and_never_touches_global_scope() {
    let env = TestEnv::new();

    // Establish an active Global Scope so we can prove create --shift never changes it.
    let global_skill = write_skill(
        &env.workspaces_root.join("global-skill-src"),
        "global-skill",
        "Global skill",
        "# Global",
    );
    env.rlt()
        .args(["create", "global-reality"])
        .assert()
        .success();
    env.rlt()
        .args([
            "install",
            global_skill.to_str().unwrap(),
            "--reality",
            "global-reality",
        ])
        .assert()
        .success();
    env.rlt()
        .current_dir(&env.home)
        .args(["shift", "global-reality", "--global"])
        .assert()
        .success();
    let global_before =
        fs::read_to_string(env.home.join(".agents/skills/global-skill/SKILL.md")).unwrap();
    let global_status_before = global_status(&env);

    // `create <name> --shift` binds the current Workspace to the created Reality.
    let ws = env.create_git_workspace("shift-empty");
    let out = env
        .rlt()
        .current_dir(&ws)
        .args(["create", "empty", "--shift"])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&out.get_output().stdout);
    assert!(stdout.contains("Created reality 'empty'"), "{stdout}");
    assert!(
        stdout.contains("Shifted to 'empty'"),
        "expected shift feedback, got: {stdout}"
    );
    let status = workspace_status(&env, &ws);
    assert_eq!(status["bound"], true);
    assert_eq!(status["reality"], "empty");
    assert_eq!(global_status(&env), global_status_before);
    assert_eq!(
        fs::read_to_string(env.home.join(".agents/skills/global-skill/SKILL.md")).unwrap(),
        global_before
    );
    env.assert_git_clean(&ws);

    // JSON mode emits a single valid create payload while still performing the shift.
    let json_out = env
        .rlt()
        .current_dir(&ws)
        .args(["create", "json-shift", "--shift", "--json"])
        .assert()
        .success();
    let payload: JsonValue = parse_json(&json_out.get_output().stdout);
    assert_eq!(payload["name"], "json-shift");
    assert!(
        payload.get("shift").is_some(),
        "create --shift --json must include a nested shift outcome: {payload}"
    );
    assert_eq!(payload["shift"], workspace_status(&env, &ws));
    assert_eq!(workspace_status(&env, &ws)["reality"], "json-shift");
    assert_eq!(global_status(&env), global_status_before);

    // A later `create --shift` switches the Workspace binding to the new Reality.
    env.rlt()
        .current_dir(&ws)
        .args(["create", "replacement", "--shift"])
        .assert()
        .success();
    let status = workspace_status(&env, &ws);
    assert_eq!(status["reality"], "replacement");
    assert_eq!(global_status(&env), global_status_before);
}

#[test]
fn create_manifest_and_dot_with_shift_project_content_into_workspace() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("shift-manifest-project");
    let manifest_path = seed_manifest_project(&project, "reality.toml", PROJECT_MANIFEST);

    let ws = env.create_git_workspace("shift-manifest-ws");
    let out = env
        .rlt()
        .current_dir(&ws)
        .args([
            "create",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--shift",
        ])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&out.get_output().stdout);
    assert!(
        stdout.contains("Imported reality 'project-reality'"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Shifted to 'project-reality'"),
        "expected shift feedback, got: {stdout}"
    );

    let status = workspace_status(&env, &ws);
    assert_eq!(status["bound"], true);
    assert_eq!(status["reality"], "project-reality");
    let projected: Vec<&str> = status["projected_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for expected in [
        ".agents/skills/local-skill",
        ".agents/skills/edit-skill",
        ".agents/rules/rlt-inline.md",
        ".agents/rules/rlt-editable-rule.md",
        ".claude/skills/local-skill",
        ".claude/skills/edit-skill",
        ".claude/rules/rlt-inline.md",
        ".claude/rules/rlt-editable-rule.md",
    ] {
        assert!(
            projected.contains(&expected),
            "missing {expected}: {projected:?}"
        );
    }
    assert!(
        fs::read_to_string(ws.join(".agents/skills/local-skill/SKILL.md"))
            .unwrap()
            .contains("# Local body")
    );
    assert_eq!(
        fs::read_link(ws.join(".agents/skills/edit-skill")).unwrap(),
        project.join("skills/edit").canonicalize().unwrap()
    );
    assert_eq!(
        fs::read_to_string(ws.join(".agents/rules/rlt-inline.md")).unwrap(),
        "# Inline Rule\n\nInline body\n"
    );
    assert_eq!(
        fs::read_link(ws.join(".agents/rules/rlt-editable-rule.md")).unwrap(),
        project
            .join("rules/editable-rule.md")
            .canonicalize()
            .unwrap()
    );
    env.assert_git_clean(&ws);
    assert_eq!(global_status(&env)["active"], false);

    // `rlt create . --shift` from the project root discovers the manifest and shifts
    // the project Workspace in one command; `--name` still overrides the Reality name.
    let dot_project = env.create_git_workspace("shift-dot-project");
    let dot_manifest = PROJECT_MANIFEST.replace("project-reality", "ignored-dot-name");
    seed_manifest_project(&dot_project, "reality.toml", &dot_manifest);
    env.git(&dot_project, &["add", "."]);
    env.git(&dot_project, &["commit", "-m", "seed manifest project"]);
    env.rlt()
        .current_dir(&dot_project)
        .args(["create", ".", "--name", "dot-shift", "--shift"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Shifted to 'dot-shift'"));
    let status = workspace_status(&env, &dot_project);
    assert_eq!(status["bound"], true);
    assert_eq!(status["reality"], "dot-shift");
    assert!(fs::read_link(dot_project.join(".agents/skills/edit-skill"))
        .unwrap()
        .ends_with("skills/edit"));
    assert!(!env.reality_manifest_path("ignored-dot-name").exists());
    env.assert_git_clean(&dot_project);
    assert_eq!(global_status(&env)["active"], false);

    // `create --from-file ... --shift --json` returns the manifest plus the nested shift
    // outcome and keeps stdout valid JSON without warnings.
    let json_ws = env.create_git_workspace("shift-manifest-json-ws");
    let json_out = env
        .rlt()
        .current_dir(&json_ws)
        .args([
            "create",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--name",
            "project-reality-json",
            "--shift",
            "--json",
        ])
        .assert()
        .success();
    let json_stderr = String::from_utf8_lossy(&json_out.get_output().stderr).to_string();
    assert!(!json_stderr.contains("warning:"), "{json_stderr}");
    let payload: JsonValue = parse_json(&json_out.get_output().stdout);
    assert_eq!(payload["name"], "project-reality-json");
    assert_eq!(payload["description"], "Project Reality");
    assert!(payload["skills"].is_array());
    let shift = payload
        .get("shift")
        .expect("manifest create --shift --json must include a nested shift outcome");
    assert_eq!(shift, &workspace_status(&env, &json_ws));
    assert_eq!(shift["bound"], true);
    assert_eq!(shift["reality"], "project-reality-json");
    assert_eq!(global_status(&env)["active"], false);
}

#[test]
fn create_clone_with_shift_binds_and_projects_cloned_content() {
    let env = TestEnv::new();
    let skill_src = write_skill(
        &env.workspaces_root.join("clone-skill-src"),
        "clone-skill",
        "Clone skill",
        "# Clone body",
    );
    env.rlt()
        .args(["create", "source-reality", "--description", "Source"])
        .assert()
        .success();
    env.rlt()
        .args([
            "install",
            skill_src.to_str().unwrap(),
            "--reality",
            "source-reality",
        ])
        .assert()
        .success();

    let ws = env.create_git_workspace("shift-clone-ws");
    let out = env
        .rlt()
        .current_dir(&ws)
        .args([
            "create",
            "derived-reality",
            "--from",
            "source-reality",
            "--shift",
        ])
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&out.get_output().stdout);
    assert!(
        stdout.contains("Cloned reality 'source-reality' into 'derived-reality'"),
        "{stdout}"
    );
    assert!(stdout.contains("Shifted to 'derived-reality'"), "{stdout}");

    let status = workspace_status(&env, &ws);
    assert_eq!(status["bound"], true);
    assert_eq!(status["reality"], "derived-reality");
    assert!(
        fs::read_to_string(ws.join(".agents/skills/clone-skill/SKILL.md"))
            .unwrap()
            .contains("# Clone body")
    );
    assert!(
        fs::read_to_string(ws.join(".claude/skills/clone-skill/SKILL.md"))
            .unwrap()
            .contains("# Clone body")
    );
    env.assert_git_clean(&ws);
    assert_eq!(global_status(&env)["active"], false);
}

#[test]
fn create_without_shift_leaves_workspace_current_reality_unset_for_all_paths() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("no-shift-ws");
    let project = env.workspaces_root.join("no-shift-project");
    let manifest_path = seed_manifest_project(&project, "reality.toml", PROJECT_MANIFEST);

    // Empty create.
    env.rlt()
        .current_dir(&ws)
        .args(["create", "plain-empty"])
        .assert()
        .success();
    assert_eq!(workspace_status(&env, &ws)["bound"], false);
    assert!(!ws.join(".agents").exists());
    assert!(!ws.join(".claude").exists());

    // Clone create.
    env.rlt()
        .current_dir(&ws)
        .args(["create", "cloned-empty", "--from", "plain-empty"])
        .assert()
        .success();
    assert_eq!(workspace_status(&env, &ws)["bound"], false);
    assert!(!ws.join(".agents").exists());

    // Explicit --from-file create.
    env.rlt()
        .current_dir(&ws)
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();
    assert_eq!(workspace_status(&env, &ws)["bound"], false);
    assert!(!ws.join(".agents").exists());
    assert!(!ws.join(".claude").exists());

    // Positional `.` discovery create.
    env.rlt()
        .current_dir(&project)
        .args(["create", ".", "--name", "dot-discovered"])
        .assert()
        .success();
    assert_eq!(workspace_status(&env, &ws)["bound"], false);
    assert_eq!(workspace_status(&env, &project)["bound"], false);
    assert!(env.reality_manifest_path("dot-discovered").is_file());
    assert!(!project.join(".agents").exists());
    assert_eq!(global_status(&env)["active"], false);
    env.assert_git_clean(&ws);

    // Non-shift create JSON keeps the manifest payload shape without a nested shift field.
    let json_out = env
        .rlt()
        .current_dir(&ws)
        .args(["create", "plain-json", "--json"])
        .assert()
        .success();
    let payload: JsonValue = parse_json(&json_out.get_output().stdout);
    assert_eq!(payload["name"], "plain-json");
    assert!(payload.get("shift").is_none());
    assert_eq!(workspace_status(&env, &ws)["bound"], false);
}

#[test]
fn failed_create_with_shift_leaves_binding_and_projection_unchanged() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("failed-shift-ws");
    let alpha_skill = write_skill(
        &env.workspaces_root.join("alpha-skill-src"),
        "alpha-skill",
        "Alpha skill",
        "# Alpha",
    );
    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt()
        .args([
            "install",
            alpha_skill.to_str().unwrap(),
            "--reality",
            "alpha",
        ])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "alpha"])
        .assert()
        .success();
    let status_before = workspace_status(&env, &ws);
    let global_before = global_status(&env);
    let projected_before =
        fs::read_to_string(ws.join(".agents/skills/alpha-skill/SKILL.md")).unwrap();

    env.rlt().args(["create", "taken"]).assert().success();

    let invalid_project = env.workspaces_root.join("invalid-shift-project");
    fs::create_dir_all(&invalid_project).unwrap();
    let invalid_manifest = invalid_project.join("reality.toml");
    fs::write(
        &invalid_manifest,
        "name = \"bad\"\n\n[[skills]]\nname = \"ghost\"\nkind = \"editable\"\npath = \"missing\"\n",
    )
    .unwrap();
    let taken_manifest = invalid_project.join("taken.toml");
    fs::write(&taken_manifest, "name = \"taken\"\n").unwrap();

    let invalid_manifest_arg = invalid_manifest.display().to_string();
    let taken_manifest_arg = taken_manifest.display().to_string();
    let invalid_args = [
        "create",
        "--from-file",
        invalid_manifest_arg.as_str(),
        "--shift",
    ];
    let taken_args = [
        "create",
        "--from-file",
        taken_manifest_arg.as_str(),
        "--shift",
    ];
    let failures: Vec<(&[&str], &str)> = vec![
        (&["create", ".", "--shift"], "no reality.toml found"),
        (&invalid_args, "does not exist"),
        (&taken_args, "already exists"),
        (&["create", "taken", "--shift"], "already exists"),
        (
            &["create", "clone-fail", "--from", "missing", "--shift"],
            "does not exist",
        ),
    ];

    for (args, expected_error) in failures {
        let failed = env.rlt().current_dir(&ws).args(args).assert().failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
        assert!(
            stderr.contains(expected_error),
            "args {args:?} should mention {expected_error:?}: {stderr}"
        );
        assert_eq!(workspace_status(&env, &ws), status_before, "args {args:?}");
        assert_eq!(global_status(&env), global_before, "args {args:?}");
        assert_eq!(
            fs::read_to_string(ws.join(".agents/skills/alpha-skill/SKILL.md")).unwrap(),
            projected_before
        );
        assert!(!env.reality_manifest_path("bad").exists());
        assert!(!env.reality_manifest_path("clone-fail").exists());
    }
}

#[test]
fn create_with_shift_handles_collisions_and_shift_errors_like_shift() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("collision-shift-project");
    fs::create_dir_all(project.join("skills/colliding")).unwrap();
    write_skill(
        &project.join("skills/colliding"),
        "colliding",
        "Colliding skill",
        "# Incoming",
    );
    let manifest = project.join("reality.toml");
    fs::write(
        &manifest,
        "name = \"collision-reality\"\n\n[[skills]]\nname = \"colliding\"\nkind = \"editable\"\npath = \"skills/colliding\"\n",
    )
    .unwrap();

    let prepare_collision = |name: &str| {
        let ws = env.create_git_workspace(name);
        let unmanaged = ws.join(".agents/skills/colliding");
        fs::create_dir_all(&unmanaged).unwrap();
        fs::write(unmanaged.join("SKILL.md"), "unmanaged-original\n").unwrap();
        ws
    };

    // create --shift collision behavior.
    let ws_create = prepare_collision("collision-create-ws");
    let created = env
        .rlt()
        .current_dir(&ws_create)
        .args([
            "create",
            "--from-file",
            manifest.to_str().unwrap(),
            "--shift",
        ])
        .assert()
        .success();
    let create_stderr = String::from_utf8_lossy(&created.get_output().stderr).to_string();
    assert!(
        create_stderr.contains("warning: skipped '.agents/skills/colliding'"),
        "{create_stderr}"
    );
    assert!(
        create_stderr.contains("unmanaged file or directory already exists"),
        "{create_stderr}"
    );
    let create_status = workspace_status(&env, &ws_create);

    // Same collision handled via plain create + `rlt shift`.
    let ws_shift = prepare_collision("collision-shift-ws");
    env.rlt()
        .current_dir(&ws_shift)
        .args([
            "create",
            "--from-file",
            manifest.to_str().unwrap(),
            "--name",
            "collision-reality-shift",
        ])
        .assert()
        .success();
    let shifted = env
        .rlt()
        .current_dir(&ws_shift)
        .args(["shift", "collision-reality-shift"])
        .assert()
        .success();
    let shift_stderr = String::from_utf8_lossy(&shifted.get_output().stderr).to_string();
    assert!(
        shift_stderr.contains("warning: skipped '.agents/skills/colliding'"),
        "{shift_stderr}"
    );
    let shift_status = workspace_status(&env, &ws_shift);

    for status in [&create_status, &shift_status] {
        assert_eq!(status["bound"], true);
        let projected: Vec<&str> = status["projected_paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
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
    assert_eq!(create_status["targets"], shift_status["targets"]);
    assert_eq!(
        create_status["projected_paths"],
        shift_status["projected_paths"]
    );
    assert_eq!(create_status["collisions"], shift_status["collisions"]);
    for ws in [&ws_create, &ws_shift] {
        let unmanaged = ws.join(".agents/skills/colliding");
        assert!(!common::is_symlink(&unmanaged));
        assert_eq!(
            fs::read_to_string(unmanaged.join("SKILL.md")).unwrap(),
            "unmanaged-original\n"
        );
        assert!(common::is_symlink(&ws.join(".claude/skills/colliding")));
    }

    // JSON create --shift reports collisions in the nested shift outcome, matching `rlt shift --json`.
    let ws_json = prepare_collision("collision-json-ws");
    let create_json = env
        .rlt()
        .current_dir(&ws_json)
        .args([
            "create",
            "--from-file",
            manifest.to_str().unwrap(),
            "--name",
            "collision-reality-json",
            "--shift",
            "--json",
        ])
        .assert()
        .success();
    let json_stderr = String::from_utf8_lossy(&create_json.get_output().stderr).to_string();
    assert!(!json_stderr.contains("warning:"), "{json_stderr}");
    let payload: JsonValue = parse_json(&create_json.get_output().stdout);
    assert_eq!(payload["name"], "collision-reality-json");
    let shift = payload
        .get("shift")
        .expect("create --shift --json must include a nested shift outcome");
    assert_eq!(shift, &workspace_status(&env, &ws_json));
    assert_eq!(shift["bound"], true);
    assert_eq!(shift["reality"], "collision-reality-json");
    let projected: Vec<&str> = shift["projected_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        projected.contains(&".claude/skills/colliding"),
        "{projected:?}"
    );
    assert!(
        !projected.contains(&".agents/skills/colliding"),
        "{projected:?}"
    );
    let collisions: Vec<&str> = shift["collisions"]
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
    assert_eq!(
        fs::read_to_string(ws_json.join(".agents/skills/colliding/SKILL.md")).unwrap(),
        "unmanaged-original\n"
    );

    // Shift errors propagate consistently with `rlt shift`.
    let error_env = TestEnv::new();
    let ws = error_env.create_git_workspace("shift-error-ws");
    error_env.rlt().args(["create", "alpha"]).assert().success();
    let bindings = error_env.data_home.join("reality/bindings.toml");
    fs::create_dir_all(bindings.parent().unwrap()).unwrap();
    fs::write(&bindings, "not = [valid toml\n").unwrap();

    let shift_failed = error_env
        .rlt()
        .current_dir(&ws)
        .args(["shift", "alpha"])
        .assert()
        .failure();
    let shift_error = String::from_utf8_lossy(&shift_failed.get_output().stderr).to_string();
    assert!(
        shift_error.contains("failed to parse bindings state"),
        "{shift_error}"
    );

    let create_failed = error_env
        .rlt()
        .current_dir(&ws)
        .args(["create", "beta", "--shift"])
        .assert()
        .failure();
    let create_error = String::from_utf8_lossy(&create_failed.get_output().stderr).to_string();
    assert!(
        create_error.contains("failed to parse bindings state"),
        "{create_error}"
    );
    assert!(!ws.join(".agents").exists());
}

#[test]
fn create_dot_name_override_conflict_and_non_dot_semantics() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("name-precedence");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("reality.toml"), "name = \"manifest-name\"\n").unwrap();

    // `--name` overrides the manifest name discovered via positional `.`.
    env.rlt()
        .current_dir(&project)
        .args(["create", ".", "--name", "dot-override"])
        .assert()
        .success()
        .stdout(predicates::str::contains("dot-override"));
    assert!(env.reality_manifest_path("dot-override").is_file());
    assert!(!env.reality_manifest_path("manifest-name").exists());

    // `--name` still works with explicit --from-file.
    env.rlt()
        .current_dir(&project)
        .args([
            "create",
            "--from-file",
            "reality.toml",
            "--name",
            "file-override",
        ])
        .assert()
        .success();
    assert!(env.reality_manifest_path("file-override").is_file());

    // Combining `.` with an explicit manifest path is rejected clearly.
    for extra in [
        vec!["--from-file", "reality.toml"],
        vec!["--file", "reality.toml"],
    ] {
        let mut args = vec!["create", "."];
        args.extend(extra);
        let failed = env
            .rlt()
            .current_dir(&project)
            .args(&args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
        assert!(stderr.contains("positional '.'"), "{stderr}");
        assert!(stderr.contains("--from-file"), "{stderr}");
    }
    assert!(!env.reality_manifest_path("manifest-name").exists());

    // Non-`.` positional names keep normal empty and clone creation semantics,
    // ignoring any project manifest in the current directory.
    env.rlt()
        .current_dir(&project)
        .args(["create", "plain"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Created reality 'plain'"));
    let plain = parse_toml_file(&env.reality_manifest_path("plain"));
    assert_eq!(plain["skills"].as_array().unwrap().len(), 0);
    assert!(!env.reality_manifest_path("manifest-name").exists());

    env.rlt()
        .current_dir(&project)
        .args(["create", "cloned", "--from", "plain"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "Cloned reality 'plain' into 'cloned'",
        ));
    assert!(env.reality_manifest_path("cloned").is_file());

    // `--name` only applies to manifest imports, not empty or clone creation.
    for args in [
        vec!["create", "plain", "--name", "other"],
        vec!["create", "cloned2", "--from", "plain", "--name", "other"],
    ] {
        let failed = env
            .rlt()
            .current_dir(&project)
            .args(&args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
        assert!(stderr.contains("--name"), "{stderr}");
        assert!(stderr.contains("--from-file"), "{stderr}");
        assert!(!env.reality_manifest_path("other").exists());
    }

    // Positional `.` is a discovery marker, not a Reality name, so it cannot be
    // combined with `--from` cloning either.
    let failed = env
        .rlt()
        .current_dir(&project)
        .args(["create", ".", "--from", "plain"])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
    assert!(stderr.contains("positional '.'"), "{stderr}");
    assert!(stderr.contains("--from"), "{stderr}");

    // Help documents the discovery marker, name override, and conflict-free flags.
    let help = env.rlt().args(["create", "--help"]).assert().success();
    let help_text = String::from_utf8_lossy(&help.get_output().stdout).to_string();
    assert!(help_text.contains("--from-file"), "{help_text}");
    assert!(help_text.contains("--name"), "{help_text}");
    assert!(help_text.contains("reality.toml"), "{help_text}");
}

#[test]
fn create_dot_without_manifest_within_boundary_fails_clearly_and_creates_nothing() {
    let env = TestEnv::new();

    // Outside Git: walks to the filesystem root and reports the boundary.
    let plain = env.workspaces_root.join("no-manifest/a/b");
    fs::create_dir_all(&plain).unwrap();
    let failed = env
        .rlt()
        .current_dir(&plain)
        .args(["create", "."])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
    assert!(stderr.contains("no reality.toml found"), "{stderr}");
    assert!(stderr.contains("filesystem root"), "{stderr}");
    assert!(stderr.contains("--from-file"), "{stderr}");

    // Inside Git: reports the nearest Git repository root boundary.
    let repo = env.workspaces_root.join("no-manifest-repo");
    init_git_repo(&env, &repo);
    let nested = repo.join("src/deep");
    fs::create_dir_all(&nested).unwrap();
    let failed = env
        .rlt()
        .current_dir(&nested)
        .args(["create", "."])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
    assert!(stderr.contains("no reality.toml found"), "{stderr}");
    assert!(stderr.contains("Git repository root"), "{stderr}");
    assert!(stderr.contains("--from-file"), "{stderr}");

    let list = env.rlt().args(["list", "--json"]).assert().success();
    assert_eq!(parse_json(&list.get_output().stdout), serde_json::json!([]));
    assert!(
        !env.data_home.join("reality/realities").exists()
            || fs::read_dir(env.data_home.join("reality/realities"))
                .unwrap()
                .next()
                .is_none()
    );
}
