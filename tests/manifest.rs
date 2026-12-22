mod common;

use std::fs;
use std::path::Path;

use common::{
    commit_all, find_entry, init_git_repo, parse_toml_file, write_git_skill, write_manifest,
    write_rule, write_skill, TestEnv,
};
use predicates::prelude::*;

fn seed_project(env: &TestEnv) -> std::path::PathBuf {
    let project = env.workspaces_root.join("project");
    fs::create_dir_all(&project).unwrap();
    write_skill(
        &project.join("skills/local"),
        "local-skill",
        "Local skill",
        "# Local v1",
    );
    write_skill(
        &project.join("skills/edit"),
        "edit-skill",
        "Editable skill",
        "# Editable v1",
    );
    write_rule(
        &project.join("rules/stored.md"),
        "# Stored Rule\n\nStored body\n",
    );
    write_rule(
        &project.join("rules/editable.md"),
        "# Editable Rule\n\nEditable body\n",
    );
    project
}

fn populate_reality(env: &TestEnv, project: &Path, reality: &str) {
    env.rlt()
        .args(["create", reality, "--description", "Demo reality"])
        .assert()
        .success();

    env.rlt()
        .current_dir(project)
        .args(["install", "./skills/local", "--reality", reality])
        .assert()
        .success();
    env.rlt()
        .current_dir(project)
        .args([
            "install",
            "./skills/edit",
            "--editable",
            "--reality",
            reality,
        ])
        .assert()
        .success();
    env.rlt()
        .current_dir(project)
        .args(["rule", "add", "./rules/stored.md", "--reality", reality])
        .assert()
        .success();
    env.rlt()
        .current_dir(project)
        .args([
            "rule",
            "add",
            "./rules/editable.md",
            "--editable",
            "--reality",
            reality,
        ])
        .assert()
        .success();
}

#[test]
fn export_emits_portable_reality_manifest_without_runtime_or_cache_fields() {
    let env = TestEnv::new();
    let project = seed_project(&env);
    populate_reality(&env, &project, "demo");

    let exported = env
        .rlt()
        .current_dir(&project)
        .args(["export", "demo"])
        .assert()
        .success();
    let stdout = String::from_utf8(exported.get_output().stdout.clone()).unwrap();
    assert!(!stdout.contains('\x1b'), "stdout must not contain ANSI");
    assert!(!stdout.contains("resolved_path"));
    assert!(!stdout.contains("created_at"));
    assert!(
        !stdout.contains(env.data_home.to_str().unwrap()),
        "export must not leak internal data paths: {stdout}"
    );

    let parsed: toml::Value = toml::from_str(&stdout).expect("portable TOML");
    assert_eq!(parsed["name"].as_str(), Some("demo"));
    assert_eq!(parsed["description"].as_str(), Some("Demo reality"));
    assert!(parsed.get("created_at").is_none());

    let skills = parsed["skills"].as_array().expect("skills array");
    let local = find_entry(skills, "name", "local-skill");
    assert_eq!(local["kind"].as_str(), Some("manual"));
    assert_eq!(local["origin"].as_str(), Some("skills/local"));
    assert!(local["content_hash"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert!(local.get("resolved_path").is_none());
    let editable = find_entry(skills, "name", "edit-skill");
    assert_eq!(editable["kind"].as_str(), Some("editable"));
    assert_eq!(editable["path"].as_str(), Some("skills/edit"));

    let rules = parsed["rules"].as_array().expect("rules array");
    let stored = find_entry(rules, "slug", "stored");
    assert_eq!(stored["kind"].as_str(), Some("manual"));
    assert_eq!(
        stored["content"].as_str(),
        Some("# Stored Rule\n\nStored body\n")
    );
    assert!(stored.get("path").is_none());
    let editable = find_entry(rules, "slug", "editable");
    assert_eq!(editable["kind"].as_str(), Some("editable"));
    assert_eq!(editable["path"].as_str(), Some("rules/editable.md"));
    assert!(editable.get("content").is_none());

    // --output computes relative paths against the output file's parent, not cwd.
    let out_file = project.join("reality.toml");
    let json_out = env
        .rlt()
        .current_dir(&env.home)
        .args([
            "export",
            "demo",
            "--output",
            out_file.to_str().unwrap(),
            "--json",
        ])
        .assert()
        .success();
    let payload: serde_json::Value =
        serde_json::from_slice(&json_out.get_output().stdout).expect("export json");
    assert_eq!(payload["reality"], "demo");
    assert_eq!(payload["output"].as_str(), Some(out_file.to_str().unwrap()));
    assert!(payload.get("env").is_none());
    let file_contents = fs::read_to_string(&out_file).unwrap();
    let from_file: toml::Value = toml::from_str(&file_contents).unwrap();
    assert_eq!(from_file["name"].as_str(), Some("demo"));
    let skills = from_file["skills"].as_array().unwrap();
    assert_eq!(
        find_entry(skills, "name", "local-skill")["origin"].as_str(),
        Some("skills/local")
    );
    assert_eq!(
        find_entry(skills, "name", "edit-skill")["path"].as_str(),
        Some("skills/edit")
    );
    let rules = from_file["rules"].as_array().unwrap();
    assert_eq!(
        find_entry(rules, "slug", "editable")["path"].as_str(),
        Some("rules/editable.md")
    );
}

#[test]
fn export_fails_clearly_when_local_source_is_missing() {
    let env = TestEnv::new();
    let project = seed_project(&env);
    populate_reality(&env, &project, "demo");

    fs::remove_dir_all(project.join("skills/edit")).unwrap();
    let out_file = project.join("should-not-exist.toml");
    env.rlt()
        .current_dir(&project)
        .args(["export", "demo", "--output", out_file.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("edit-skill"))
        .stderr(predicate::str::contains("does not exist"));
    assert!(!out_file.exists());

    // Missing editable rule source also fails clearly.
    let project2 = env.workspaces_root.join("project2");
    fs::create_dir_all(&project2).unwrap();
    write_skill(
        &project2.join("skills/edit"),
        "edit-skill",
        "Editable skill",
        "# Editable v1",
    );
    write_rule(&project2.join("rules/editable.md"), "# Editable\n");
    env.rlt().args(["create", "demo2"]).assert().success();
    env.rlt()
        .current_dir(&project2)
        .args([
            "install",
            "./skills/edit",
            "--editable",
            "--reality",
            "demo2",
        ])
        .assert()
        .success();
    env.rlt()
        .current_dir(&project2)
        .args([
            "rule",
            "add",
            "./rules/editable.md",
            "--editable",
            "--reality",
            "demo2",
        ])
        .assert()
        .success();
    fs::remove_file(project2.join("rules/editable.md")).unwrap();
    env.rlt()
        .current_dir(&project2)
        .args(["export", "demo2"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("editable"))
        .stderr(predicate::str::contains("does not exist"));
}

#[test]
fn create_from_portable_manifest_imports_local_editable_skills_and_rules() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("import-project");
    write_skill(
        &project.join("skills/local"),
        "local-skill",
        "Local skill",
        "# Local v1",
    );
    write_skill(
        &project.join("skills/edit"),
        "edit-skill",
        "Editable skill",
        "# Editable v1",
    );
    write_rule(
        &project.join("rules/editable-rule.md"),
        "# Editable Rule\n\nEditable body\n",
    );
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        r##"name = "team"
description = "Team reality"

[[skills]]
name = "local-skill"
description = "Local skill"
kind = "manual"
origin = "skills/local"

[[skills]]
name = "edit-skill"
description = "Editable skill"
kind = "editable"
path = "skills/edit"

[[rules]]
slug = "inline"
description = "Inline rule"
kind = "manual"
content = "# Inline Rule\n\nAlways check tests.\n"

[[rules]]
slug = "editable-rule"
description = "Editable rule"
kind = "editable"
path = "rules/editable-rule.md"
"##,
    );

    let nested = project.join("nested/deep");
    fs::create_dir_all(&nested).unwrap();
    env.rlt()
        .current_dir(&nested)
        .args(["create", "--from-file", "../../reality.toml"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Imported reality 'team'"));

    // Creating from a manifest does not shift the current Workspace.
    let ws = env.create_git_workspace("ws-imported");
    let status = env
        .rlt()
        .current_dir(&ws)
        .args(["status", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let status_json: serde_json::Value = serde_json::from_slice(&status).unwrap();
    assert_eq!(status_json["bound"], false);

    env.rlt()
        .current_dir(&ws)
        .args(["shift", "team"])
        .assert()
        .success();
    assert!(ws.join(".agents/skills/local-skill/SKILL.md").is_file());
    assert_eq!(
        fs::read_link(ws.join(".agents/skills/edit-skill")).unwrap(),
        project.join("skills/edit").canonicalize().unwrap()
    );
    assert_eq!(
        fs::read_to_string(ws.join(".agents/rules/inline.md")).unwrap(),
        "# Inline Rule\n\nAlways check tests.\n"
    );
    assert_eq!(
        fs::read_link(ws.join(".agents/rules/editable-rule.md")).unwrap(),
        project
            .join("rules/editable-rule.md")
            .canonicalize()
            .unwrap()
    );

    // Local-store source is copied into the Skill Store and stays independent of the source path.
    fs::remove_dir_all(project.join("skills/local")).unwrap();
    assert!(ws.join(".agents/skills/local-skill/SKILL.md").is_file());
    env.assert_git_clean(&ws);
}

#[test]
fn create_from_manifest_name_resolution_alias_and_conflicts() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("names-project");
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        "name = \"manifest-name\"\ndescription = \"Names\"\n",
    );

    // Manifest name is used when no positional name or --name override is supplied.
    env.rlt()
        .args([
            "create",
            &format!("--from-file={}", manifest_path.display()),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("manifest-name"));
    assert!(env.reality_manifest_path("manifest-name").is_file());

    // Positional name overrides the manifest name.
    env.rlt()
        .args([
            "create",
            "positional-name",
            "--from-file",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert!(env.reality_manifest_path("positional-name").is_file());

    // --name overrides both a positional name and the manifest name.
    env.rlt()
        .args([
            "create",
            "ignored-positional",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--name",
            "override-name",
        ])
        .assert()
        .success();
    assert!(env.reality_manifest_path("override-name").is_file());
    assert!(!env.reality_manifest_path("ignored-positional").exists());

    // --name without positional works with the hidden --file alias too.
    env.rlt()
        .args([
            "create",
            "--file",
            manifest_path.to_str().unwrap(),
            "--name",
            "alias-name",
        ])
        .assert()
        .success();
    assert!(env.reality_manifest_path("alias-name").is_file());

    // --file=<path> alias form works and is hidden from help output.
    let help = env.rlt().args(["create", "--help"]).assert().success();
    let help_text = String::from_utf8(help.get_output().stdout.clone()).unwrap();
    assert!(help_text.contains("--from-file"), "{help_text}");
    assert!(help_text.contains("--name"), "{help_text}");
    assert!(
        help_text
            .lines()
            .all(|line| !line.trim_start().starts_with("--file")),
        "hidden --file alias must not appear in create help: {help_text}"
    );
    env.rlt()
        .args([
            "create",
            &format!("--file={}", manifest_path.display()),
            "--name",
            "alias-equals-name",
        ])
        .assert()
        .success();
    assert!(env.reality_manifest_path("alias-equals-name").is_file());

    // --from-file conflicts with --from cloning (both canonical flag and alias).
    env.rlt()
        .args([
            "create",
            "conflict",
            "--from",
            "manifest-name",
            "--from-file",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
    env.rlt()
        .args([
            "create",
            "conflict",
            "--from",
            "manifest-name",
            "--file",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot be used with"));
    assert!(!env.reality_manifest_path("conflict").exists());

    // --name only applies to manifest imports.
    env.rlt()
        .args(["create", "plain-name", "--name", "other-name"])
        .assert()
        .failure();

    // Existing creation without a name still errors.
    env.rlt().args(["create"]).assert().failure();

    // Positional '.' combined with an explicit manifest path is rejected clearly.
    env.rlt()
        .args([
            "create",
            ".",
            "--from-file",
            manifest_path.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("."));
}

#[test]
fn create_from_manifest_rejects_invalid_manifests_without_partial_reality() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("invalid-project");
    fs::create_dir_all(&project).unwrap();
    write_skill(&project.join("skills/ok"), "ok-skill", "Ok", "# Ok");

    let cases: &[(&str, &str, &[&str])] = &[
        (
            "bad-toml",
            "name = [\nnot valid toml",
            &["failed to parse manifest"],
        ),
        (
            "extends",
            "name = \"extends-child\"\nextends = \"base\"\n",
            &["extends"],
        ),
        (
            "missing-name",
            "description = \"No name\"\n",
            &["name"],
        ),
        (
            "empty-name",
            "name = \"\"\n",
            &["empty"],
        ),
        (
            "invalid-name",
            "name = \"../escape\"\n",
            &["invalid reality name"],
        ),
        (
            "empty-skill-name",
            "name = \"empty-skill-name\"\n\n[[skills]]\nname = \"\"\nkind = \"editable\"\npath = \"skills/ok\"\n",
            &["empty name"],
        ),
        (
            "duplicate-skill",
            "name = \"duplicate-skill\"\n\n[[skills]]\nname = \"ok-skill\"\nkind = \"editable\"\npath = \"skills/ok\"\n\n[[skills]]\nname = \"ok-skill\"\nkind = \"editable\"\npath = \"skills/ok\"\n",
            &["duplicate skill"],
        ),
        (
            "empty-rule-slug",
            "name = \"empty-rule-slug\"\n\n[[rules]]\nslug = \"\"\nkind = \"manual\"\ncontent = \"# Rule\\n\"\n",
            &["empty slug"],
        ),
        (
            "duplicate-rule",
            "name = \"duplicate-rule\"\n\n[[rules]]\nslug = \"dup\"\nkind = \"manual\"\ncontent = \"# One\\n\"\n\n[[rules]]\nslug = \"dup\"\nkind = \"manual\"\ncontent = \"# Two\\n\"\n",
            &["duplicate rule"],
        ),
        (
            "incomplete-git",
            "name = \"incomplete-git\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\n",
            &["source 's'", "url"],
        ),
        (
            "empty-git-url",
            "name = \"empty-git-url\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"\"\n",
            &["url"],
        ),
        (
            "missing-local-store",
            "name = \"missing-local-store\"\n\n[[skills]]\nname = \"ghost\"\nkind = \"manual\"\norigin = \"skills/does-not-exist\"\n",
            &["ghost", "does-not-exist"],
        ),
        (
            "missing-local-origin",
            "name = \"missing-local-origin\"\n\n[[skills]]\nname = \"ghost\"\nkind = \"manual\"\n",
            &["ghost", "origin"],
        ),
        (
            "missing-editable-skill",
            "name = \"missing-editable-skill\"\n\n[[skills]]\nname = \"ghost\"\nkind = \"editable\"\npath = \"skills/does-not-exist\"\n",
            &["ghost", "does-not-exist"],
        ),
        (
            "missing-editable-rule",
            "name = \"missing-editable-rule\"\n\n[[rules]]\nslug = \"phantom\"\nkind = \"editable\"\npath = \"rules/does-not-exist.md\"\n",
            &["phantom", "does-not-exist"],
        ),
        (
            "stored-rule-missing-content",
            "name = \"stored-rule-missing-content\"\n\n[[rules]]\nslug = \"bad\"\nkind = \"manual\"\n",
            &["bad", "content"],
        ),
        (
            "stored-rule-empty-content",
            "name = \"stored-rule-empty-content\"\n\n[[rules]]\nslug = \"bad\"\nkind = \"manual\"\ncontent = \"\"\n",
            &["bad", "content"],
        ),
        (
            "rule-ambiguous",
            "name = \"rule-ambiguous\"\n\n[[rules]]\nslug = \"bad\"\nkind = \"manual\"\ncontent = \"# Inline\\n\"\npath = \"rules/does-not-exist.md\"\n",
            &["bad", "path"],
        ),
        (
            "rule-missing-source",
            "name = \"rule-missing-source\"\n\n[[rules]]\nslug = \"bad\"\n",
            &["bad", "kind"],
        ),
        (
            "legacy-nested-skill-source",
            "name = \"legacy-nested-skill-source\"\n\n[[skills]]\nname = \"stub\"\nkind = \"editable\"\npath = \"skills/ok\"\n[skills.source]\nkind = \"editable\"\npath = \"skills/ok\"\n",
            &["stub", "source"],
        ),
        (
            "legacy-skill-kind-store",
            "name = \"legacy-skill-kind-store\"\n\n[[skills]]\nname = \"stub\"\nkind = \"store\"\norigin = \"skills/ok\"\n",
            &["stub", "store"],
        ),
        (
            "legacy-skill-kind-git",
            "name = \"legacy-skill-kind-git\"\n\n[[skills]]\nname = \"stub\"\nkind = \"git\"\nurl = \"https://example.com/repo.git\"\n",
            &["stub", "git"],
        ),
        (
            "legacy-skill-kind-provider",
            "name = \"legacy-skill-kind-provider\"\n\n[[skills]]\nname = \"stub\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"a/b\"\n",
            &["stub", "provider"],
        ),
        (
            "legacy-rule-kind-stored",
            "name = \"legacy-rule-kind-stored\"\n\n[[rules]]\nslug = \"stub\"\nkind = \"stored\"\ncontent = \"# Stub\\n\"\n",
            &["stub", "stored"],
        ),
        (
            "missing-skill-kind",
            "name = \"missing-skill-kind\"\n\n[[skills]]\nname = \"stub\"\npath = \"skills/ok\"\n",
            &["stub", "kind"],
        ),
        (
            "missing-rule-kind",
            "name = \"missing-rule-kind\"\n\n[[rules]]\nslug = \"stub\"\ncontent = \"# Stub\\n\"\n",
            &["stub", "kind"],
        ),
        (
            "unknown-skill-kind",
            "name = \"unknown-skill-kind\"\n\n[[skills]]\nname = \"stub\"\nkind = \"http\"\n",
            &["stub", "http"],
        ),
        (
            "unknown-rule-kind",
            "name = \"unknown-rule-kind\"\n\n[[rules]]\nslug = \"stub\"\nkind = \"external\"\n",
            &["stub", "external"],
        ),
        (
            "unknown-top-level-created-at",
            "name = \"unknown-top-level-created-at\"\ncreated_at = \"2020-01-01T00:00:00Z\"\n",
            &["created_at"],
        ),
        (
            "unknown-top-level-resolved-path",
            "name = \"unknown-top-level-resolved-path\"\nresolved_path = \"/tmp/cache\"\n",
            &["resolved_path"],
        ),
        (
            "unknown-skill-resolved-path",
            "name = \"unknown-skill-resolved-path\"\n\n[[skills]]\nname = \"stub\"\nkind = \"manual\"\norigin = \"skills/ok\"\nresolved_path = \"/tmp/store/stub\"\n",
            &["stub", "resolved_path"],
        ),
        (
            "unknown-rule-created-at",
            "name = \"unknown-rule-created-at\"\n\n[[rules]]\nslug = \"stub\"\nkind = \"manual\"\ncontent = \"# Stub\\n\"\ncreated_at = \"2020-01-01T00:00:00Z\"\n",
            &["stub", "created_at"],
        ),
        (
            "unknown-rule-field",
            "name = \"unknown-rule-field\"\n\n[[rules]]\nslug = \"stub\"\nkind = \"manual\"\ncontent = \"# Stub\\n\"\nextra = \"nope\"\n",
            &["stub", "extra"],
        ),
    ];

    for (name, body, expected) in cases {
        let manifest_path = project.join(format!("{name}.toml"));
        fs::write(&manifest_path, body).unwrap();
        let target = format!("target-{name}");
        let mut assert = env
            .rlt()
            .args([
                "create",
                &target,
                "--from-file",
                manifest_path.to_str().unwrap(),
            ])
            .assert()
            .failure();
        for needle in *expected {
            assert = assert.stderr(predicate::str::contains(*needle));
        }
        assert!(!env.reality_manifest_path(&target).exists());
        assert!(!env
            .data_home
            .join("reality/realities")
            .join(&target)
            .exists());
    }

    // Even when --name overrides the target, an empty manifest name is still rejected.
    let empty_name_manifest = project.join("empty-name-override.toml");
    fs::write(&empty_name_manifest, "name = \"\"\n").unwrap();
    env.rlt()
        .args([
            "create",
            "--from-file",
            empty_name_manifest.to_str().unwrap(),
            "--name",
            "override-target",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("empty"));
    assert!(!env.reality_manifest_path("override-target").exists());
}

#[test]
fn create_from_manifest_accepts_absolute_paths() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("abs-project");
    let local_skill = write_skill(
        &project.join("local-abs"),
        "abs-local",
        "Abs local",
        "# Abs Local",
    );
    let editable_skill = write_skill(
        &project.join("edit-abs"),
        "abs-edit",
        "Abs edit",
        "# Abs Edit",
    );
    let editable_rule = write_rule(&project.join("rules/abs.md"), "# Abs Rule\n");
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &format!(
            r#"name = "abs-reality"

[[skills]]
name = "abs-local"
kind = "manual"
origin = "{}"

[[skills]]
name = "abs-edit"
kind = "editable"
path = "{}"

[[rules]]
slug = "abs-rule"
kind = "editable"
path = "{}"
"#,
            local_skill.display(),
            editable_skill.display(),
            editable_rule.display()
        ),
    );

    env.rlt()
        .current_dir(&env.home)
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();

    let ws = env.create_git_workspace("ws-abs");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "abs-reality"])
        .assert()
        .success();
    assert_eq!(
        fs::read_link(ws.join(".agents/skills/abs-edit")).unwrap(),
        editable_skill.canonicalize().unwrap()
    );
    assert_eq!(
        fs::read_link(ws.join(".agents/rules/abs-rule.md")).unwrap(),
        editable_rule.canonicalize().unwrap()
    );
    assert!(ws.join(".agents/skills/abs-local/SKILL.md").is_file());
}

#[test]
fn local_and_editable_skills_validate_package_and_derive_description() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("skill-validation-project");
    write_skill(
        &project.join("skills/local"),
        "local-skill",
        "Local SKILL description",
        "# Local",
    );
    write_skill(
        &project.join("skills/edit"),
        "edit-skill",
        "Editable SKILL description",
        "# Editable",
    );
    write_skill(
        &project.join("skills/custom"),
        "custom-skill",
        "Custom SKILL description",
        "# Custom",
    );
    let manifest_path = write_manifest(
        &project.join("valid.toml"),
        &format!(
            r#"name = "validated"

[[skills]]
name = "local-skill"
kind = "manual"
origin = "{}"

[[skills]]
name = "edit-skill"
kind = "editable"
path = "{}"

[[skills]]
name = "custom-skill"
description = "Manifest description"
kind = "editable"
path = "{}"
"#,
            project.join("skills/local").display(),
            project.join("skills/edit").display(),
            project.join("skills/custom").display(),
        ),
    );
    env.rlt()
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();

    let runtime = parse_toml_file(&env.reality_manifest_path("validated"));
    let skills = runtime["skills"].as_array().expect("skills array");
    assert_eq!(
        find_entry(skills, "name", "local-skill")["description"].as_str(),
        Some("Local SKILL description")
    );
    assert_eq!(
        find_entry(skills, "name", "edit-skill")["description"].as_str(),
        Some("Editable SKILL description")
    );
    assert_eq!(
        find_entry(skills, "name", "custom-skill")["description"].as_str(),
        Some("Manifest description")
    );

    // Missing SKILL.md is rejected for both local-store and editable Skills.
    let missing_dir = project.join("skills/missing-md");
    fs::create_dir_all(&missing_dir).unwrap();
    for (kind, field) in [("manual", "origin"), ("editable", "path")] {
        let reality = format!("missing-md-{kind}");
        let manifest = project.join(format!("{reality}.toml"));
        write_manifest(
            &manifest,
            &format!(
                "name = \"{reality}\"\n\n[[skills]]\nname = \"missing-md\"\nkind = \"{kind}\"\n{field} = \"{}\"\n",
                missing_dir.display()
            ),
        );
        env.rlt()
            .args(["create", "--from-file", manifest.to_str().unwrap()])
            .assert()
            .failure()
            .stderr(predicate::str::contains("SKILL.md"))
            .stderr(predicate::str::contains("missing-md"));
        assert!(!env.reality_manifest_path(&reality).exists());
    }

    // Invalid SKILL.md frontmatter is rejected for both local-store and editable Skills.
    let invalid_dir = project.join("skills/bad-frontmatter");
    fs::create_dir_all(&invalid_dir).unwrap();
    fs::write(
        invalid_dir.join("SKILL.md"),
        "---\nname: bad-frontmatter\n---\n\nMissing description.\n",
    )
    .unwrap();
    for (kind, field) in [("manual", "origin"), ("editable", "path")] {
        let reality = format!("bad-frontmatter-{kind}");
        let manifest = project.join(format!("{reality}.toml"));
        write_manifest(
            &manifest,
            &format!(
                "name = \"{reality}\"\n\n[[skills]]\nname = \"bad-frontmatter\"\nkind = \"{kind}\"\n{field} = \"{}\"\n",
                invalid_dir.display()
            ),
        );
        env.rlt()
            .args(["create", "--from-file", manifest.to_str().unwrap()])
            .assert()
            .failure()
            .stderr(predicate::str::contains("frontmatter"))
            .stderr(predicate::str::contains("description"));
        assert!(!env.reality_manifest_path(&reality).exists());
    }

    // SKILL.md frontmatter name must match the manifest Skill entry name.
    let mismatch_dir = project.join("skills/mismatch");
    write_skill(
        &mismatch_dir,
        "frontmatter-name",
        "Mismatch description",
        "# Mismatch",
    );
    for (kind, field) in [("manual", "origin"), ("editable", "path")] {
        let reality = format!("mismatch-{kind}");
        let manifest = project.join(format!("{reality}.toml"));
        write_manifest(
            &manifest,
            &format!(
                "name = \"{reality}\"\n\n[[skills]]\nname = \"manifest-name\"\nkind = \"{kind}\"\n{field} = \"{}\"\n",
                mismatch_dir.display()
            ),
        );
        env.rlt()
            .args(["create", "--from-file", manifest.to_str().unwrap()])
            .assert()
            .failure()
            .stderr(predicate::str::contains("manifest-name"))
            .stderr(predicate::str::contains("frontmatter-name"))
            .stderr(predicate::str::contains("match"));
        assert!(!env.reality_manifest_path(&reality).exists());
    }
}

fn make_monorepo(env: &TestEnv) -> (std::path::PathBuf, String, String) {
    let remotes = env.workspaces_root.join("_remotes");
    let repo = remotes.join("acme").join("mono");
    init_git_repo(env, &repo);
    write_git_skill(&repo, "skills/alpha", "alpha", "Alpha skill", "# Alpha v1");
    write_git_skill(&repo, "skills/beta", "beta", "Beta skill", "# Beta v1");
    let c1 = commit_all(env, &repo, "v1");
    env.git(&repo, &["tag", "v1"]);

    write_git_skill(&repo, "skills/alpha", "alpha", "Alpha skill", "# Alpha v2");
    write_git_skill(&repo, "skills/beta", "beta", "Beta skill", "# Beta v2");
    let c2 = commit_all(env, &repo, "v2");
    (repo, c1, c2)
}

#[test]
fn create_from_manifest_fetches_multiple_skills_from_one_repo_with_single_fetch() {
    let env = TestEnv::new();
    let (repo, _c1, _c2) = make_monorepo(&env);
    let url = format!("file://{}", repo.display());
    let project = env.workspaces_root.join("git-project");
    fs::create_dir_all(&project).unwrap();
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &format!(
            r#"name = "mono-git"

[[sources]]
id = "mono"
kind = "git"
url = "{url}"
git_ref = "v1"

[[skills]]
name = "alpha"
kind = "source"
source = "mono"

[[skills]]
name = "beta"
kind = "source"
source = "mono"
"#
        ),
    );

    // Instrument `git` to prove multiple skills from one repository share a single fetch.
    let real_git = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let real_git = String::from_utf8(real_git.stdout)
        .unwrap()
        .trim()
        .to_string();
    let bin_dir = env.workspaces_root.join("fake-bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let git_log = env.workspaces_root.join("git-calls.log");
    let wrapper = bin_dir.join("git");
    fs::write(
        &wrapper,
        format!("#!/bin/sh\necho \"$@\" >> \"$RLT_GIT_LOG\"\nexec {real_git} \"$@\"\n"),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    env.rlt()
        .env("PATH", path)
        .env("RLT_GIT_LOG", &git_log)
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();

    let log = fs::read_to_string(&git_log).unwrap_or_default();
    let fetch_or_clone = log
        .lines()
        .filter(|line| {
            line.trim_start().starts_with("clone ") || line.trim_start().starts_with("fetch ")
        })
        .count();
    assert_eq!(
        fetch_or_clone, 1,
        "expected one shared fetch/clone, git calls:\n{log}"
    );

    let ws = env.create_git_workspace("ws-mono");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "mono-git"])
        .assert()
        .success();
    assert!(fs::read_to_string(ws.join(".agents/skills/alpha/SKILL.md"))
        .unwrap()
        .contains("# Alpha v1"));
    assert!(fs::read_to_string(ws.join(".agents/skills/beta/SKILL.md"))
        .unwrap()
        .contains("# Beta v1"));
}

#[test]
fn manifest_git_import_resolves_ref_or_default_branch_and_latest_revision() {
    let env = TestEnv::new();
    let (repo, c1, c2) = make_monorepo(&env);
    let url = format!("file://{}", repo.display());
    let project = env.workspaces_root.join("ref-project");
    fs::create_dir_all(&project).unwrap();

    let write_and_create = |name: &str, source_fields: &str| {
        let manifest = project.join(format!("{name}.toml"));
        write_manifest(
            &manifest,
            &format!(
                r#"name = "{name}"

[[sources]]
id = "src"
kind = "git"
url = "{url}"
{source_fields}

[[skills]]
name = "alpha"
kind = "source"
source = "src"
"#
            ),
        );
        env.rlt()
            .args(["create", "--from-file", manifest.to_str().unwrap()])
            .assert()
            .success();
    };

    // Tag ref resolves to v1.
    write_and_create("tag-only", "git_ref = \"v1\"\ncomponents = [\"alpha\"]");
    // Branch ref resolves latest branch tip (v2).
    write_and_create(
        "branch-main",
        "git_ref = \"main\"\ncomponents = [\"alpha\"]",
    );
    // No ref resolves the repository default branch (v2).
    write_and_create("default-branch", "components = [\"alpha\"]");

    let check_projection = |reality: &str, expected: &str| {
        let ws = env.create_git_workspace(&format!("ws-{reality}"));
        env.rlt()
            .current_dir(&ws)
            .args(["shift", reality])
            .assert()
            .success();
        let content = fs::read_to_string(ws.join(".agents/skills/alpha/SKILL.md")).unwrap();
        assert!(
            content.contains(expected),
            "reality {reality} should contain {expected}: {content}"
        );
    };
    check_projection("tag-only", "# Alpha v1");
    check_projection("branch-main", "# Alpha v2");
    check_projection("default-branch", "# Alpha v2");

    // Internal manifests record resolved revisions; portable exports carry no pins.
    let tag_manifest = parse_toml_file(&env.reality_manifest_path("tag-only"));
    assert_eq!(
        tag_manifest["skills"][0]["source"]["revision"].as_str(),
        Some(c1.as_str())
    );
    let tag_source = &tag_manifest["sources"][0];
    assert_eq!(tag_source["git_ref"].as_str(), Some("v1"));
    assert_eq!(tag_source["components"][0].as_str(), Some("alpha"));
    let default_manifest = parse_toml_file(&env.reality_manifest_path("default-branch"));
    assert_eq!(
        default_manifest["skills"][0]["source"]["revision"].as_str(),
        Some(c2.as_str())
    );

    let exported = env.rlt().args(["export", "tag-only"]).assert().success();
    let parsed: toml::Value =
        toml::from_str(&String::from_utf8(exported.get_output().stdout.clone()).unwrap()).unwrap();
    let source = &parsed["sources"][0];
    assert_eq!(source["kind"].as_str(), Some("git"));
    assert_eq!(source["url"].as_str(), Some(url.as_str()));
    assert_eq!(source["git_ref"].as_str(), Some("v1"));
    assert_eq!(source["components"][0].as_str(), Some("alpha"));
    assert!(source.get("commit").is_none());
    assert!(source.get("content_hash").is_none());
    let skill = &parsed["skills"][0];
    assert_eq!(skill["kind"].as_str(), Some("source"));
    assert_eq!(skill["source"].as_str(), Some("src"));
    assert!(skill.get("commit").is_none());
    assert!(skill.get("content_hash").is_none());

    let default_export = env
        .rlt()
        .args(["export", "default-branch"])
        .assert()
        .success();
    let default_parsed: toml::Value =
        toml::from_str(&String::from_utf8(default_export.get_output().stdout.clone()).unwrap())
            .unwrap();
    assert!(default_parsed["sources"][0].get("git_ref").is_none());
    assert!(default_parsed["sources"][0].get("commit").is_none());
}

#[test]
fn manifest_git_import_reuses_offline_shared_cache_for_commit_ref_and_head() {
    let env = TestEnv::new();
    let (repo, c1, c2) = make_monorepo(&env);
    let url = format!("file://{}", repo.display());
    let project = env.workspaces_root.join("offline-project");
    fs::create_dir_all(&project).unwrap();

    let make_manifest = |name: &str, source_fields: &str| {
        let path = project.join(format!("{name}.toml"));
        write_manifest(
            &path,
            &format!(
                r#"name = "{name}"

[[sources]]
id = "src"
kind = "git"
url = "{url}"
{source_fields}

[[skills]]
name = "alpha"
kind = "source"
source = "src"
"#
            ),
        );
        path
    };
    let commit_manifest = make_manifest(
        "commit-online",
        &format!("git_ref = \"{c1}\"\ncomponents = [\"alpha\"]"),
    );
    let ref_manifest = make_manifest("ref-online", "git_ref = \"v1\"\ncomponents = [\"alpha\"]");
    let head_manifest = make_manifest("head-online", "components = [\"alpha\"]");

    for manifest in [&commit_manifest, &ref_manifest, &head_manifest] {
        env.rlt()
            .args(["create", "--from-file", manifest.to_str().unwrap()])
            .assert()
            .success();
    }

    // Delete the upstream repository to simulate a completely offline machine.
    fs::remove_dir_all(&repo).unwrap();

    for (source, target) in [
        (&commit_manifest, "commit-offline"),
        (&ref_manifest, "ref-offline"),
        (&head_manifest, "head-offline"),
    ] {
        env.rlt()
            .args([
                "create",
                "--from-file",
                source.to_str().unwrap(),
                "--name",
                target,
            ])
            .assert()
            .success();
    }

    let assert_content = |reality: &str, expected: &str| {
        let ws = env.create_git_workspace(&format!("ws-{reality}"));
        env.rlt()
            .current_dir(&ws)
            .args(["shift", reality])
            .assert()
            .success();
        let content = fs::read_to_string(ws.join(".agents/skills/alpha/SKILL.md")).unwrap();
        assert!(content.contains(expected), "{reality}: {content}");
    };
    assert_content("commit-offline", "# Alpha v1");
    assert_content("ref-offline", "# Alpha v1");
    assert_content("head-offline", "# Alpha v2");

    let commit_internal = parse_toml_file(&env.reality_manifest_path("commit-offline"));
    assert_eq!(
        commit_internal["skills"][0]["source"]["revision"].as_str(),
        Some(c1.as_str())
    );
    let head_internal = parse_toml_file(&env.reality_manifest_path("head-offline"));
    assert_eq!(
        head_internal["skills"][0]["source"]["revision"].as_str(),
        Some(c2.as_str())
    );
    // Portable export remains pin-free: source declarations record only the ref selector.
    let head_export = env
        .rlt()
        .args(["export", "head-offline"])
        .assert()
        .success();
    let head: toml::Value =
        toml::from_str(&String::from_utf8(head_export.get_output().stdout.clone()).unwrap())
            .unwrap();
    assert!(head["sources"][0].get("commit").is_none());
    assert!(head["skills"][0].get("commit").is_none());
}

#[test]
fn manifest_git_import_errors_leave_no_partial_reality() {
    let env = TestEnv::new();
    let (repo, _c1, _c2) = make_monorepo(&env);
    let url = format!("file://{}", repo.display());
    let project = env.workspaces_root.join("git-errors");
    fs::create_dir_all(&project).unwrap();
    write_skill(
        &project.join("skills/local"),
        "local-skill",
        "Local",
        "# Local",
    );

    let cases: &[(&str, String, &[&str])] = &[
        (
            "missing-skill",
            format!(
                r#"name = "missing-skill"

[[sources]]
id = "src"
kind = "git"
url = "{url}"
components = ["does-not-exist"]
"#
            ),
            &["does-not-exist", "Available components"],
        ),
        (
            "bad-subpath",
            format!(
                r#"name = "bad-subpath"

[[sources]]
id = "src"
kind = "git"
url = "{url}"
subpath = "skills/nope"
components = ["alpha"]
"#
            ),
            &["skills/nope"],
        ),
        (
            "bad-ref",
            format!(
                r#"name = "bad-ref"

[[sources]]
id = "src"
kind = "git"
url = "{url}"
git_ref = "no-such-ref"
components = ["alpha"]
"#
            ),
            &["no-such-ref"],
        ),
        (
            "bad-url",
            format!(
                r#"name = "bad-url"

[[sources]]
id = "src"
kind = "git"
url = "file:///definitely/missing/repo.git"
components = ["alpha"]
"#
            ),
            &["missing/repo.git"],
        ),
        (
            "partial-after-local",
            format!(
                r#"name = "partial-after-local"

[[sources]]
id = "src"
kind = "git"
url = "{url}"
git_ref = "v1"

[[skills]]
name = "local-skill"
kind = "manual"
origin = "skills/local"

[[skills]]
name = "alpha"
kind = "source"
source = "src"

[[skills]]
name = "ghost"
kind = "source"
source = "src"
"#
            ),
            &["ghost"],
        ),
    ];

    for (target, manifest_body, expected) in cases {
        let manifest_path = project.join(format!("{target}.toml"));
        fs::write(&manifest_path, manifest_body).unwrap();
        let mut assert = env
            .rlt()
            .args(["create", "--from-file", manifest_path.to_str().unwrap()])
            .assert()
            .failure();
        for needle in *expected {
            assert = assert.stderr(predicate::str::contains(*needle));
        }
        assert!(!env.reality_manifest_path(target).exists());
        assert!(!env
            .data_home
            .join("reality/realities")
            .join(target)
            .exists());
    }
}

#[test]
fn portable_manifest_round_trips_full_reality_with_projections() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("roundtrip-project");
    fs::create_dir_all(&project).unwrap();
    write_skill(
        &project.join("skills/local"),
        "local-skill",
        "Local skill",
        "# Local v1",
    );
    write_skill(
        &project.join("skills/edit"),
        "edit-skill",
        "Editable skill",
        "# Editable v1",
    );
    write_rule(
        &project.join("rules/stored.md"),
        "# Stored Rule\n\nStored body\n",
    );
    write_rule(
        &project.join("rules/editable.md"),
        "# Editable Rule\n\nEditable body\n",
    );

    let remotes = env.workspaces_root.join("_roundtrip_remotes");
    let repo = remotes.join("acme").join("roundtrip");
    init_git_repo(&env, &repo);
    write_git_skill(
        &repo,
        "skills/git-skill",
        "git-skill",
        "Git skill",
        "# Git Skill v1",
    );
    let _c1 = commit_all(&env, &repo, "v1");
    env.git(&repo, &["tag", "v1"]);
    let base_url = format!("file://{}", remotes.display());

    env.rlt()
        .args(["create", "source", "--description", "Source reality"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&project)
        .args(["install", "./skills/local", "--reality", "source"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&project)
        .args([
            "install",
            "./skills/edit",
            "--editable",
            "--reality",
            "source",
        ])
        .assert()
        .success();
    env.rlt()
        .current_dir(&project)
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "install",
            "acme/roundtrip@git-skill#v1",
            "--reality",
            "source",
        ])
        .assert()
        .success();
    env.rlt()
        .current_dir(&project)
        .args(["rule", "add", "./rules/stored.md", "--reality", "source"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&project)
        .args([
            "rule",
            "add",
            "./rules/editable.md",
            "--editable",
            "--reality",
            "source",
        ])
        .assert()
        .success();

    let ws_source = env.create_git_workspace("ws-source");
    env.rlt()
        .current_dir(&ws_source)
        .args(["shift", "source"])
        .assert()
        .success();
    assert!(ws_source
        .join(".agents/skills/git-skill/SKILL.md")
        .is_file());
    assert!(ws_source
        .join(".agents/skills/local-skill/SKILL.md")
        .is_file());
    assert!(ws_source
        .join(".agents/skills/edit-skill/SKILL.md")
        .is_file());
    assert_eq!(
        fs::read_link(ws_source.join(".agents/rules/editable.md")).unwrap(),
        project.join("rules/editable.md").canonicalize().unwrap()
    );

    // Export to the project root from an unrelated cwd.
    let manifest_path = project.join("reality.toml");
    env.rlt()
        .current_dir(&env.home)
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
    assert!(!exported.contains(env.data_home.to_str().unwrap()));

    let parsed: toml::Value = toml::from_str(&exported).unwrap();
    assert_eq!(parsed["name"].as_str(), Some("source"));
    assert_eq!(parsed["description"].as_str(), Some("Source reality"));
    let sources = parsed["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0]["kind"].as_str(), Some("git"));
    assert_eq!(
        sources[0]["url"].as_str(),
        Some(format!("file://{}", repo.display()).as_str())
    );
    assert_eq!(sources[0]["git_ref"].as_str(), Some("v1"));
    assert!(sources[0].get("commit").is_none());
    let source_id = sources[0]["id"].as_str().unwrap();
    let skills = parsed["skills"].as_array().unwrap();
    let git = find_entry(skills, "name", "git-skill");
    assert_eq!(git["kind"].as_str(), Some("source"));
    assert_eq!(git["source"].as_str(), Some(source_id));
    assert!(git.get("subpath").is_none());
    assert!(git.get("git_ref").is_none());
    assert!(git.get("commit").is_none());
    assert!(git.get("content_hash").is_none());
    assert_eq!(
        find_entry(skills, "name", "local-skill")["origin"].as_str(),
        Some("skills/local")
    );
    assert_eq!(
        find_entry(skills, "name", "edit-skill")["path"].as_str(),
        Some("skills/edit")
    );
    let rules = parsed["rules"].as_array().unwrap();
    assert_eq!(
        find_entry(rules, "slug", "stored")["content"].as_str(),
        Some("# Stored Rule\n\nStored body\n")
    );
    assert_eq!(
        find_entry(rules, "slug", "editable")["path"].as_str(),
        Some("rules/editable.md")
    );

    // Remove the source Reality, then recreate it from the portable manifest.
    env.rlt()
        .args(["remove", "source", "--force"])
        .assert()
        .success();
    env.rlt()
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();

    let ws_recreated = env.create_git_workspace("ws-recreated");
    env.rlt()
        .current_dir(&ws_recreated)
        .args(["shift", "source"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(ws_recreated.join(".agents/skills/git-skill/SKILL.md"))
            .unwrap()
            .contains("# Git Skill v1")
    );
    assert!(
        fs::read_to_string(ws_recreated.join(".agents/skills/local-skill/SKILL.md"))
            .unwrap()
            .contains("# Local v1")
    );
    assert_eq!(
        fs::read_link(ws_recreated.join(".agents/skills/edit-skill")).unwrap(),
        project.join("skills/edit").canonicalize().unwrap()
    );
    assert_eq!(
        fs::read_to_string(ws_recreated.join(".agents/rules/stored.md")).unwrap(),
        "# Stored Rule\n\nStored body\n"
    );
    assert_eq!(
        fs::read_link(ws_recreated.join(".agents/rules/editable.md")).unwrap(),
        project.join("rules/editable.md").canonicalize().unwrap()
    );
    env.assert_git_clean(&ws_recreated);

    // Exporting the recreated Reality yields the same portable manifest.
    let reexport_path = project.join("reexported.toml");
    env.rlt()
        .current_dir(&project)
        .args([
            "export",
            "source",
            "--output",
            reexport_path.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(&reexport_path).unwrap(), exported);
}

#[test]
fn manifest_git_import_expands_shorthand_url_and_honors_description_override() {
    let env = TestEnv::new();
    let remotes = env.workspaces_root.join("_remotes");
    let repo = remotes.join("acme").join("shorthand");
    init_git_repo(&env, &repo);
    write_git_skill(
        &repo,
        "",
        "shorthand-skill",
        "Shorthand skill",
        "# Shorthand v1",
    );
    let c1 = commit_all(&env, &repo, "v1");

    let project = env.workspaces_root.join("shorthand-project");
    fs::create_dir_all(&project).unwrap();
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        r#"name = "shorthand"

[[sources]]
id = "src"
kind = "git"
url = "acme/shorthand"

[[skills]]
name = "shorthand-skill"
kind = "source"
source = "src"
"#,
    );

    env.rlt()
        .env("RLT_GIT_BASE_URL", format!("file://{}", remotes.display()))
        .args([
            "create",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--description",
            "Overridden description",
        ])
        .assert()
        .success();

    let runtime = parse_toml_file(&env.reality_manifest_path("shorthand"));
    assert_eq!(
        runtime["skills"][0]["source"]["revision"].as_str(),
        Some(c1.as_str())
    );
    let exported = env.rlt().args(["export", "shorthand"]).assert().success();
    let parsed: toml::Value =
        toml::from_str(&String::from_utf8(exported.get_output().stdout.clone()).unwrap()).unwrap();
    assert_eq!(
        parsed["description"].as_str(),
        Some("Overridden description")
    );
    let source = &parsed["sources"][0];
    assert_eq!(source["kind"].as_str(), Some("git"));
    assert_eq!(
        source["url"].as_str(),
        Some(format!("file://{}", repo.display()).as_str())
    );
    assert!(source.get("git_ref").is_none());
    assert!(source.get("commit").is_none());
    let skill = &parsed["skills"][0];
    assert_eq!(skill["kind"].as_str(), Some("source"));
    assert!(skill.get("subpath").is_none());
    assert!(skill.get("commit").is_none());
    assert!(skill.get("content_hash").is_none());
}
