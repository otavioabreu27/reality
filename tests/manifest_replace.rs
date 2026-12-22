mod common;

use std::fs;
use std::path::Path;

use common::{
    commit_all, find_entry, global_status, init_git_repo, parse_toml_file, snapshot_tree,
    workspace_status, write_git_skill, write_manifest, write_rule, write_skill, TestEnv,
};

#[test]
fn replace_creates_missing_reality_and_composes_with_name_discovery_and_shift() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("replace-create-project");
    write_skill(
        &project.join("skills/local"),
        "local-skill",
        "Local skill",
        "# Local body",
    );
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        r##"name = "replacement"
description = "Declared description"

[[skills]]
name = "local-skill"
description = "Local skill"
kind = "manual"
origin = "skills/local"

[[rules]]
slug = "inline"
description = "Inline rule"
kind = "manual"
content = "# Inline Rule\n\nInline body\n"
"##,
    );

    // `--replace` creates the Reality normally when it does not yet exist.
    env.rlt()
        .args([
            "create",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--replace",
        ])
        .assert()
        .success();
    let created = parse_toml_file(&env.reality_manifest_path("replacement"));
    assert_eq!(created["name"].as_str(), Some("replacement"));
    assert_eq!(
        created["description"].as_str(),
        Some("Declared description")
    );
    assert_eq!(created["skills"].as_array().unwrap().len(), 1);
    assert_eq!(created["rules"].as_array().unwrap().len(), 1);

    // `--replace` composes with positional `.` discovery, `--name`, and `--shift`.
    let dot_ws = env.create_git_workspace("replace-dot-ws");
    write_skill(
        &dot_ws.join("skills/edit"),
        "edit-skill",
        "Editable skill",
        "# Editable body",
    );
    write_rule(
        &dot_ws.join("rules/editable.md"),
        "# Editable Rule\n\nEditable body\n",
    );
    let dot_manifest = dot_ws.join("reality.toml");
    write_manifest(
        &dot_manifest,
        r##"name = "dot-manifest"

[[skills]]
name = "edit-skill"
kind = "editable"
path = "skills/edit"

[[rules]]
slug = "editable"
kind = "editable"
path = "rules/editable.md"
"##,
    );
    env.rlt()
        .current_dir(&dot_ws)
        .args([
            "create",
            ".",
            "--replace",
            "--name",
            "dot-replaced",
            "--shift",
        ])
        .assert()
        .success();

    let status = workspace_status(&env, &dot_ws);
    assert_eq!(status["bound"], true);
    assert_eq!(status["reality"], "dot-replaced");
    assert_eq!(
        fs::read_link(dot_ws.join(".agents/skills/edit-skill")).unwrap(),
        dot_ws.join("skills/edit").canonicalize().unwrap()
    );
    assert_eq!(
        fs::read_to_string(dot_ws.join(".agents/rules/editable.md")).unwrap(),
        "# Editable Rule\n\nEditable body\n"
    );
    assert!(env.reality_manifest_path("dot-replaced").is_file());
    assert!(!env.reality_manifest_path("dot-manifest").exists());
    assert_eq!(global_status(&env)["active"], false);

    // Replacing an existing Reality discovered via `.` composes with --name and --shift.
    write_manifest(
        &dot_manifest,
        r##"name = "dot-manifest"

[[skills]]
name = "edit-skill"
kind = "editable"
path = "skills/edit"

[[rules]]
slug = "rule-two"
kind = "manual"
content = "# Rule Two\n"
"##,
    );
    env.rlt()
        .current_dir(&dot_ws)
        .args([
            "create",
            ".",
            "--replace",
            "--name",
            "dot-replaced",
            "--shift",
        ])
        .assert()
        .success();
    let status = workspace_status(&env, &dot_ws);
    assert_eq!(status["bound"], true);
    assert_eq!(status["reality"], "dot-replaced");
    assert_eq!(
        fs::read_to_string(dot_ws.join(".agents/rules/rule-two.md")).unwrap(),
        "# Rule Two\n"
    );
    assert!(!dot_ws.join(".agents/rules/editable.md").exists());
}

#[test]
fn replace_without_flag_fails_already_exists_and_invalid_combinations_are_rejected() {
    let env = TestEnv::new();
    env.rlt()
        .args(["create", "existing", "--description", "Original"])
        .assert()
        .success();
    let project = env.workspaces_root.join("replace-validation-project");
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        r##"name = "existing"
description = "Changed"

[[rules]]
slug = "inline"
kind = "manual"
content = "# Inline\n"
"##,
    );

    let before = fs::read_to_string(env.reality_manifest_path("existing")).unwrap();
    let failed = env
        .rlt()
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
    assert!(stderr.contains("already exists"), "{stderr}");
    assert_eq!(
        fs::read_to_string(env.reality_manifest_path("existing")).unwrap(),
        before
    );
    assert!(!env
        .data_home
        .join("reality/realities/existing/rules")
        .exists());

    // --replace requires a Reality Manifest source.
    for (args, extra_needle) in [
        (vec!["create", "plain", "--replace"], "--from-file"),
        (
            vec!["create", "cloned", "--from", "existing", "--replace"],
            "--from cloning",
        ),
        (vec!["create", "--replace"], "--from-file"),
        (
            vec!["create", "--replace", "--name", "named"],
            "--from-file",
        ),
    ] {
        let failed = env.rlt().args(&args).assert().failure();
        let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
        assert!(stderr.contains("--replace"), "args {args:?}: {stderr}");
        assert!(
            stderr.contains(extra_needle),
            "args {args:?} should mention {extra_needle:?}: {stderr}"
        );
    }
    assert!(!env.reality_manifest_path("plain").exists());
    assert!(!env.reality_manifest_path("cloned").exists());
    assert!(!env.reality_manifest_path("named").exists());

    // --force is not accepted on create.
    let failed = env
        .rlt()
        .args([
            "create",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--replace",
            "--force",
        ])
        .assert()
        .failure();
    let stderr = String::from_utf8_lossy(&failed.get_output().stderr);
    assert!(stderr.contains("--force"), "{stderr}");
    assert_eq!(
        fs::read_to_string(env.reality_manifest_path("existing")).unwrap(),
        before
    );

    // Create help advertises --replace and does not advertise a --force alias.
    let help = env.rlt().args(["create", "--help"]).assert().success();
    let help_text = String::from_utf8(help.get_output().stdout.clone()).unwrap();
    assert!(help_text.contains("--replace"), "{help_text}");
    assert!(!help_text.contains("--force"), "{help_text}");
}

#[test]
fn replace_reconciles_git_local_editable_skills_and_rules_and_preserves_metadata() {
    let env = TestEnv::new();
    let remotes = env.workspaces_root.join("_replace_remotes");
    let repo = remotes.join("acme").join("replace-repo");
    init_git_repo(&env, &repo);
    write_git_skill(&repo, "skills/alpha", "alpha", "Alpha skill", "# Alpha v1");
    write_git_skill(&repo, "skills/drop", "drop-me", "Drop skill", "# Drop v1");
    let c1 = commit_all(&env, &repo, "v1");
    env.git(&repo, &["tag", "v1"]);
    write_git_skill(&repo, "skills/alpha", "alpha", "Alpha skill", "# Alpha v2");
    write_git_skill(&repo, "skills/beta", "beta", "Beta skill", "# Beta v2");
    let c2 = commit_all(&env, &repo, "v2");
    env.git(&repo, &["tag", "v2"]);
    let url = format!("file://{}", repo.display());

    let project = env.workspaces_root.join("replace-reconcile-project");
    write_skill(
        &project.join("skills/local"),
        "local-skill",
        "Local skill",
        "# Local v1",
    );
    write_skill(
        &project.join("skills/moved-a"),
        "moved-skill",
        "Moved skill",
        "# Moved body",
    );
    write_skill(
        &project.join("skills/moved-b"),
        "moved-skill",
        "Moved skill",
        "# Moved body",
    );
    write_skill(
        &project.join("skills/edit-a"),
        "edit-skill",
        "Editable skill",
        "# Editable body",
    );
    write_skill(
        &project.join("skills/edit-b"),
        "edit-skill",
        "Editable skill",
        "# Editable body",
    );
    write_rule(&project.join("rules/edit-a.md"), "# Editable A\n");
    write_rule(&project.join("rules/edit-b.md"), "# Editable B\n");

    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &format!(
            r##"name = "replace-demo"
description = "Original description"

[[sources]]
id = "replace-v1"
kind = "git"
url = "{url}"
git_ref = "v1"
components = ["alpha", "drop-me"]

[[skills]]
name = "alpha"
description = "Alpha skill"
kind = "source"
source = "replace-v1"

[[skills]]
name = "drop-me"
description = "Drop skill"
kind = "source"
source = "replace-v1"

[[skills]]
name = "local-skill"
description = "Local skill"
kind = "manual"
origin = "skills/local"

[[skills]]
name = "moved-skill"
description = "Moved skill"
kind = "manual"
origin = "skills/moved-a"

[[skills]]
name = "edit-skill"
description = "Editable skill"
kind = "editable"
path = "skills/edit-a"

[[rules]]
slug = "stored"
description = "Stored v1"
kind = "manual"
content = "# Stored v1\n"

[[rules]]
slug = "removed-rule"
kind = "manual"
content = "# Removed\n"

[[rules]]
slug = "editable-rule"
kind = "editable"
path = "rules/edit-a.md"
"##
        ),
    );

    env.rlt()
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();

    // Pin a distinctive created_at so preservation is observable regardless of timing.
    let sentinel_created_at = "2020-01-02T03:04:05Z";
    let initial_manifest_path = env.reality_manifest_path("replace-demo");
    let mut initial: toml::Value =
        toml::from_str(&fs::read_to_string(&initial_manifest_path).unwrap()).unwrap();
    initial["created_at"] = toml::Value::String(sentinel_created_at.to_string());
    fs::write(
        &initial_manifest_path,
        toml::to_string_pretty(&initial).unwrap(),
    )
    .unwrap();
    let initial: toml::Value =
        toml::from_str(&fs::read_to_string(&initial_manifest_path).unwrap()).unwrap();
    let initial_skills = initial["skills"].as_array().unwrap();
    let alpha_before = find_entry(initial_skills, "name", "alpha");
    assert_eq!(
        alpha_before["source"]["revision"].as_str(),
        Some(c1.as_str())
    );
    assert_eq!(initial["sources"][0]["git_ref"].as_str(), Some("v1"));
    let local_before = find_entry(initial_skills, "name", "local-skill");
    let local_hash_before = local_before["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();

    // Update manual content, add a Git skill, move/update everything, and omit description.
    write_skill(
        &project.join("skills/local"),
        "local-skill",
        "Local skill",
        "# Local v2",
    );
    write_manifest(
        &manifest_path,
        &format!(
            r##"name = "replace-demo"

[[sources]]
id = "replace-v2"
kind = "git"
url = "{url}"
git_ref = "v2"
components = ["alpha", "beta"]

[[skills]]
name = "alpha"
description = "Alpha skill"
kind = "source"
source = "replace-v2"

[[skills]]
name = "beta"
description = "Beta skill"
kind = "source"
source = "replace-v2"

[[skills]]
name = "local-skill"
description = "Local skill"
kind = "manual"
origin = "skills/local"

[[skills]]
name = "moved-skill"
description = "Moved skill"
kind = "manual"
origin = "skills/moved-b"

[[skills]]
name = "edit-skill"
description = "Editable skill"
kind = "editable"
path = "skills/edit-b"

[[rules]]
slug = "stored"
description = "Stored v2"
kind = "manual"
content = "# Stored v2\n"

[[rules]]
slug = "added-rule"
kind = "manual"
content = "# Added\n"

[[rules]]
slug = "editable-rule"
kind = "editable"
path = "rules/edit-b.md"
"##
        ),
    );

    env.rlt()
        .args([
            "create",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--replace",
        ])
        .assert()
        .success();

    let replaced = parse_toml_file(&env.reality_manifest_path("replace-demo"));
    assert_eq!(replaced["created_at"].as_str(), Some(sentinel_created_at));
    assert_eq!(
        replaced["description"].as_str(),
        Some("Original description"),
        "replace must preserve existing description when manifest omits it"
    );
    let skills = replaced["skills"].as_array().unwrap();
    let names: Vec<&str> = skills
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["alpha", "beta", "edit-skill", "local-skill", "moved-skill"]
    );

    let alpha = find_entry(skills, "name", "alpha");
    assert_eq!(alpha["source"]["kind"].as_str(), Some("source"));
    assert_eq!(alpha["source"]["revision"].as_str(), Some(c2.as_str()));
    assert_ne!(
        alpha["source"]["content_hash"].as_str().unwrap(),
        alpha_before["source"]["content_hash"].as_str().unwrap()
    );
    let beta = find_entry(skills, "name", "beta");
    assert_eq!(beta["source"]["revision"].as_str(), Some(c2.as_str()));
    assert!(beta["resolved_path"].as_str().unwrap().contains("beta"));
    assert_eq!(replaced["sources"].as_array().unwrap().len(), 1);
    assert_eq!(replaced["sources"][0]["git_ref"].as_str(), Some("v2"));
    assert_eq!(
        replaced["sources"][0]["components"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(alpha["source"].get("commit").is_none());
    assert!(alpha["source"].get("git_ref").is_none());

    let local = find_entry(skills, "name", "local-skill");
    let local_hash_after = local["source"]["content_hash"].as_str().unwrap();
    assert_ne!(local_hash_after, local_hash_before);
    let local_resolved = Path::new(local["resolved_path"].as_str().unwrap());
    assert!(fs::read_to_string(local_resolved.join("SKILL.md"))
        .unwrap()
        .contains("# Local v2"));
    assert_eq!(
        local["source"]["origin"].as_str(),
        replaced_origin(&project, "skills/local").to_str()
    );

    let moved = find_entry(skills, "name", "moved-skill");
    assert_eq!(
        moved["source"]["origin"].as_str().unwrap(),
        replaced_origin(&project, "skills/moved-b")
            .to_str()
            .unwrap()
    );

    let edit = find_entry(skills, "name", "edit-skill");
    assert_eq!(
        edit["source"]["path"].as_str().unwrap(),
        replaced_origin(&project, "skills/edit-b").to_str().unwrap()
    );

    let rules = replaced["rules"].as_array().unwrap();
    let rule_slugs: Vec<&str> = rules
        .iter()
        .map(|entry| entry["slug"].as_str().unwrap())
        .collect();
    assert_eq!(rule_slugs, vec!["added-rule", "editable-rule", "stored"]);
    let stored = find_entry(rules, "slug", "stored");
    assert_eq!(stored["description"].as_str(), Some("Stored v2"));
    let stored_rule_path = env
        .data_home
        .join("reality/realities/replace-demo/rules/stored.md");
    assert_eq!(
        fs::read_to_string(&stored_rule_path).unwrap(),
        "# Stored v2\n"
    );
    let added_rule_path = env
        .data_home
        .join("reality/realities/replace-demo/rules/added-rule.md");
    assert_eq!(fs::read_to_string(&added_rule_path).unwrap(), "# Added\n");
    assert!(!env
        .data_home
        .join("reality/realities/replace-demo/rules/removed-rule.md")
        .exists());
    let editable_rule = find_entry(rules, "slug", "editable-rule");
    assert_eq!(
        editable_rule["source"]["path"].as_str().unwrap(),
        replaced_origin(&project, "rules/edit-b.md")
            .to_str()
            .unwrap()
    );

    // A later replace that supplies a description updates it while keeping created_at.
    write_manifest(
        &manifest_path,
        &format!(
            r##"name = "replace-demo"
description = "Reconciled description"

[[sources]]
id = "replace-v2"
kind = "git"
url = "{url}"
git_ref = "v2"
components = ["alpha"]

[[skills]]
name = "alpha"
kind = "source"
source = "replace-v2"

[[rules]]
slug = "stored"
kind = "manual"
content = "# Stored v2\n"
"##
        ),
    );
    env.rlt()
        .args([
            "create",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--replace",
        ])
        .assert()
        .success();
    let final_manifest = parse_toml_file(&env.reality_manifest_path("replace-demo"));
    assert_eq!(
        final_manifest["created_at"].as_str(),
        Some(sentinel_created_at)
    );
    assert_eq!(
        final_manifest["description"].as_str(),
        Some("Reconciled description")
    );
    assert_eq!(final_manifest["skills"].as_array().unwrap().len(), 1);
    assert_eq!(final_manifest["rules"].as_array().unwrap().len(), 1);
    assert_eq!(
        final_manifest["skills"][0]["source"]["revision"].as_str(),
        Some(c2.as_str())
    );
}

fn replaced_origin(project: &Path, rel: &str) -> std::path::PathBuf {
    project.join(rel).canonicalize().unwrap()
}

#[test]
fn replace_refreshes_bound_workspace_and_global_projections_and_cleans_stale_paths() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("replace-projection-project");
    write_skill(
        &project.join("skills/keep"),
        "keep-skill",
        "Keep skill",
        "# Keep v1",
    );
    write_skill(
        &project.join("skills/drop"),
        "drop-skill",
        "Drop skill",
        "# Drop v1",
    );
    write_skill(
        &project.join("skills/move-a"),
        "move-skill",
        "Move skill",
        "# Move body",
    );
    write_skill(
        &project.join("skills/move-b"),
        "move-skill",
        "Move skill",
        "# Move body",
    );
    write_skill(
        &project.join("skills/collide"),
        "collide-skill",
        "Collide skill",
        "# Collide body",
    );
    write_rule(&project.join("rules/edit-a.md"), "# Edit A\n");
    write_rule(&project.join("rules/edit-b.md"), "# Edit B\n");

    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        r##"name = "replace-proj"

[[skills]]
name = "keep-skill"
kind = "manual"
origin = "skills/keep"

[[skills]]
name = "drop-skill"
kind = "editable"
path = "skills/drop"

[[skills]]
name = "move-skill"
kind = "editable"
path = "skills/move-a"

[[rules]]
slug = "keep-rule"
kind = "manual"
content = "# Keep Rule v1\n"

[[rules]]
slug = "drop-rule"
kind = "manual"
content = "# Drop Rule\n"

[[rules]]
slug = "edit-rule"
kind = "editable"
path = "rules/edit-a.md"
"##,
    );
    env.rlt()
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();

    // An unrelated Reality and workspace must remain untouched.
    let other_src = write_skill(
        &env.workspaces_root.join("other-src"),
        "other-skill",
        "Other skill",
        "# Other",
    );
    env.rlt()
        .args(["create", "other-reality"])
        .assert()
        .success();
    env.rlt()
        .args([
            "install",
            other_src.to_str().unwrap(),
            "--reality",
            "other-reality",
        ])
        .assert()
        .success();
    let ws_other = env.create_git_workspace("ws-other");
    env.rlt()
        .current_dir(&ws_other)
        .args(["shift", "other-reality"])
        .assert()
        .success();
    let other_status_before = workspace_status(&env, &ws_other);
    let other_projected_before =
        fs::read_to_string(ws_other.join(".agents/skills/other-skill/SKILL.md")).unwrap();

    let ws_one = env.create_git_workspace("ws-one");
    let ws_two = env.create_git_workspace("ws-two");
    for ws in [&ws_one, &ws_two] {
        env.rlt()
            .current_dir(ws)
            .args(["shift", "replace-proj"])
            .assert()
            .success();
    }
    env.rlt()
        .current_dir(&env.home)
        .args(["shift", "replace-proj", "--global"])
        .assert()
        .success();
    let targets_before = workspace_status(&env, &ws_one)["targets"].clone();

    // Seed collisions in one workspace and the Global Scope for a newly added skill.
    let workspace_collision = ws_two.join(".agents/skills/collide-skill");
    fs::create_dir_all(&workspace_collision).unwrap();
    fs::write(
        workspace_collision.join("SKILL.md"),
        "workspace-unmanaged\n",
    )
    .unwrap();
    let global_collision = env.home.join(".agents/skills/collide-skill");
    fs::create_dir_all(&global_collision).unwrap();
    fs::write(global_collision.join("SKILL.md"), "global-unmanaged\n").unwrap();

    // Updated manual content, added/moved/removed skills and rules.
    write_skill(
        &project.join("skills/keep"),
        "keep-skill",
        "Keep skill",
        "# Keep v2",
    );
    write_manifest(
        &manifest_path,
        r##"name = "replace-proj"

[[skills]]
name = "keep-skill"
kind = "manual"
origin = "skills/keep"

[[skills]]
name = "move-skill"
kind = "editable"
path = "skills/move-b"

[[skills]]
name = "collide-skill"
kind = "editable"
path = "skills/collide"

[[rules]]
slug = "keep-rule"
kind = "manual"
content = "# Keep Rule v2\n"

[[rules]]
slug = "edit-rule"
kind = "editable"
path = "rules/edit-b.md"

[[rules]]
slug = "new-rule"
kind = "manual"
content = "# New Rule\n"
"##,
    );
    env.rlt()
        .args([
            "create",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--replace",
        ])
        .assert()
        .success();

    for (ws, is_collision_ws) in [(&ws_one, false), (&ws_two, true)] {
        let status = workspace_status(&env, ws);
        assert_eq!(status["bound"], true, "{}", ws.display());
        assert_eq!(status["reality"], "replace-proj", "{}", ws.display());
        assert_eq!(status["targets"], targets_before, "{}", ws.display());
        let projected: Vec<&str> = status["projected_paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        for stale in [
            ".agents/skills/drop-skill",
            ".claude/skills/drop-skill",
            ".agents/rules/drop-rule.md",
            ".claude/rules/drop-rule.md",
        ] {
            assert!(
                !projected.contains(&stale),
                "{} still lists stale {stale}: {projected:?}",
                ws.display()
            );
            assert!(
                !ws.join(stale).symlink_metadata().is_ok(),
                "stale path {stale} should be removed from {}",
                ws.display()
            );
        }
        for current in [
            ".agents/skills/keep-skill",
            ".agents/skills/move-skill",
            ".agents/rules/keep-rule.md",
            ".agents/rules/edit-rule.md",
            ".agents/rules/new-rule.md",
            ".claude/skills/keep-skill",
            ".claude/skills/move-skill",
            ".claude/rules/keep-rule.md",
            ".claude/rules/edit-rule.md",
            ".claude/rules/new-rule.md",
            ".claude/skills/collide-skill",
        ] {
            assert!(
                projected.contains(&current),
                "{} missing {current}: {projected:?}",
                ws.display()
            );
        }
        assert!(
            fs::read_to_string(ws.join(".agents/skills/keep-skill/SKILL.md"))
                .unwrap()
                .contains("# Keep v2")
        );
        assert_eq!(
            fs::read_link(ws.join(".agents/skills/move-skill")).unwrap(),
            project.join("skills/move-b").canonicalize().unwrap()
        );
        assert_eq!(
            fs::read_to_string(ws.join(".agents/rules/keep-rule.md")).unwrap(),
            "# Keep Rule v2\n"
        );
        assert_eq!(
            fs::read_link(ws.join(".agents/rules/edit-rule.md")).unwrap(),
            project.join("rules/edit-b.md").canonicalize().unwrap()
        );
        assert_eq!(
            fs::read_to_string(ws.join(".agents/rules/new-rule.md")).unwrap(),
            "# New Rule\n"
        );
        let exclude = env.read_git_exclude(ws);
        assert!(
            !exclude.contains(".agents/skills/drop-skill"),
            "stale git exclude entry remained: {exclude}"
        );
        assert!(
            exclude.contains("/.agents/skills/keep-skill"),
            "missing refreshed git exclude entry: {exclude}"
        );
        if !is_collision_ws {
            env.assert_git_clean(ws);
        }

        if is_collision_ws {
            assert!(
                !common::is_symlink(&workspace_collision) && workspace_collision.is_dir(),
                "unmanaged collision directory must be preserved"
            );
            assert_eq!(
                fs::read_to_string(workspace_collision.join("SKILL.md")).unwrap(),
                "workspace-unmanaged\n"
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
                    .any(|c| c.starts_with(".agents/skills/collide-skill:")),
                "{collisions:?}"
            );
            assert!(common::is_symlink(
                &ws_two.join(".claude/skills/collide-skill")
            ));
        } else {
            assert!(
                common::is_symlink(&ws_one.join(".agents/skills/collide-skill")),
                "new skill should project into first workspace"
            );
        }
    }

    let global = global_status(&env);
    assert_eq!(global["active"], true);
    assert_eq!(global["reality"], "replace-proj");
    let global_projected: Vec<&str> = global["projected_paths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for stale in [
        ".agents/skills/drop-skill",
        ".claude/skills/drop-skill",
        ".agents/rules/drop-rule.md",
        ".claude/rules/drop-rule.md",
    ] {
        assert!(
            !global_projected.contains(&stale),
            "global still lists stale {stale}: {global_projected:?}"
        );
        assert!(
            !env.home.join(stale).symlink_metadata().is_ok(),
            "stale global path {stale} should be removed"
        );
    }
    for current in [
        ".agents/skills/keep-skill",
        ".claude/skills/keep-skill",
        ".agents/rules/keep-rule.md",
        ".claude/rules/edit-rule.md",
        ".agents/rules/new-rule.md",
    ] {
        assert!(
            global_projected.contains(&current),
            "global missing {current}: {global_projected:?}"
        );
    }
    assert!(
        fs::read_to_string(env.home.join(".agents/skills/keep-skill/SKILL.md"))
            .unwrap()
            .contains("# Keep v2")
    );
    assert_eq!(
        fs::read_to_string(env.home.join(".agents/rules/keep-rule.md")).unwrap(),
        "# Keep Rule v2\n"
    );
    assert!(
        !common::is_symlink(&global_collision) && global_collision.is_dir(),
        "global unmanaged collision directory must be preserved"
    );
    assert_eq!(
        fs::read_to_string(global_collision.join("SKILL.md")).unwrap(),
        "global-unmanaged\n"
    );
    let global_collisions: Vec<&str> = global["collisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        global_collisions
            .iter()
            .any(|c| c.starts_with(".agents/skills/collide-skill:")),
        "{global_collisions:?}"
    );
    assert!(common::is_symlink(
        &env.home.join(".claude/skills/collide-skill")
    ));

    // Unrelated workspace stayed untouched.
    assert_eq!(workspace_status(&env, &ws_other), other_status_before);
    assert_eq!(
        fs::read_to_string(ws_other.join(".agents/skills/other-skill/SKILL.md")).unwrap(),
        other_projected_before
    );
}

#[test]
fn replace_validation_and_preparation_failures_leave_existing_state_untouched() {
    let env = TestEnv::new();
    let remotes = env.workspaces_root.join("_replace_failure_remotes");
    let repo = remotes.join("acme").join("failure-repo");
    init_git_repo(&env, &repo);
    write_git_skill(
        &repo,
        "skills/alpha",
        "alpha",
        "Alpha skill",
        "# Stable Alpha",
    );
    let c1 = commit_all(&env, &repo, "v1");
    let url = format!("file://{}", repo.display());

    let project = env.workspaces_root.join("replace-failure-project");
    write_skill(
        &project.join("skills/local"),
        "local-skill",
        "Local skill",
        "# Stable Local",
    );
    write_skill(
        &project.join("skills/edit"),
        "edit-skill",
        "Editable skill",
        "# Stable Edit",
    );
    write_skill(
        &project.join("skills/new-local"),
        "new-local",
        "New local",
        "# New Local",
    );
    fs::create_dir_all(project.join("skills/no-skill-md")).unwrap();
    write_rule(&project.join("rules/edit.md"), "# Stable Editable Rule\n");

    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &format!(
            r##"name = "stable"
description = "Stable reality"

[[sources]]
id = "stable-git"
kind = "git"
url = "{url}"
git_ref = "{c1}"
components = ["alpha"]

[[skills]]
name = "alpha"
kind = "source"
source = "stable-git"

[[skills]]
name = "local-skill"
kind = "manual"
origin = "skills/local"

[[skills]]
name = "edit-skill"
kind = "editable"
path = "skills/edit"

[[rules]]
slug = "stored"
kind = "manual"
content = "# Stable Stored Rule\n"

[[rules]]
slug = "editable-rule"
kind = "editable"
path = "rules/edit.md"
"##
        ),
    );
    env.rlt()
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();

    let ws_one = env.create_git_workspace("failure-ws-one");
    let ws_two = env.create_git_workspace("failure-ws-two");
    for ws in [&ws_one, &ws_two] {
        env.rlt()
            .current_dir(ws)
            .args(["shift", "stable"])
            .assert()
            .success();
    }
    env.rlt()
        .current_dir(&env.home)
        .args(["shift", "stable", "--global"])
        .assert()
        .success();

    let reality_dir = env.data_home.join("reality/realities/stable");
    let bindings_path = env.data_home.join("reality/bindings.toml");
    let reality_before = snapshot_tree(&reality_dir);
    let bindings_before = fs::read(&bindings_path).unwrap_or_default();
    let status_one_before = workspace_status(&env, &ws_one);
    let status_two_before = workspace_status(&env, &ws_two);
    let global_before = global_status(&env);
    let ws_alpha_before = fs::read_to_string(ws_one.join(".agents/skills/alpha/SKILL.md")).unwrap();
    let ws_rule_before = fs::read_to_string(ws_one.join(".agents/rules/stored.md")).unwrap();
    let global_alpha_before =
        fs::read_to_string(env.home.join(".agents/skills/alpha/SKILL.md")).unwrap();
    let global_rule_before = fs::read_to_string(env.home.join(".agents/rules/stored.md")).unwrap();

    let cases: Vec<(&str, String, &[&str])> = vec![
        (
            "malformed",
            "name = [\nnot valid toml".to_string(),
            &["failed to parse manifest"],
        ),
        (
            "extends",
            "name = \"stable\"\nextends = \"base\"\n".to_string(),
            &["extends"],
        ),
        (
            "missing-local-skill",
            "name = \"stable\"\n\n[[skills]]\nname = \"new-local\"\nkind = \"manual\"\norigin = \"skills/does-not-exist\"\n".to_string(),
            &["does-not-exist"],
        ),
        (
            "missing-local-rule",
            "name = \"stable\"\n\n[[rules]]\nslug = \"missing\"\nkind = \"editable\"\npath = \"rules/does-not-exist.md\"\n".to_string(),
            &["does-not-exist"],
        ),
        (
            "bad-git-url",
            "name = \"stable\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"file:///definitely/missing/repo.git\"\ncomponents = [\"alpha\"]\n".to_string(),
            &["missing/repo.git"],
        ),
        (
            "bad-git-ref",
            format!(
                "name = \"stable\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"{url}\"\ngit_ref = \"no-such-ref\"\ncomponents = [\"alpha\"]\n"
            ),
            &["no-such-ref"],
        ),
        (
            "bad-git-skill",
            format!(
                "name = \"stable\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"{url}\"\ngit_ref = \"{c1}\"\ncomponents = [\"ghost\"]\n"
            ),
            &["ghost"],
        ),
        (
            "valid-local-then-bad-git",
            format!(
                "name = \"stable\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"{url}\"\ngit_ref = \"no-such-ref\"\ncomponents = [\"alpha\"]\n\n[[skills]]\nname = \"new-local\"\nkind = \"manual\"\norigin = \"skills/new-local\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"source\"\nsource = \"s\"\n\n[[rules]]\nslug = \"stored\"\nkind = \"manual\"\ncontent = \"# Changed but should not apply\\n\"\n"
            ),
            &["no-such-ref"],
        ),
        (
            "legacy-nested-source",
            "name = \"stable\"\n\n[[skills]]\nname = \"edit-skill\"\nkind = \"editable\"\npath = \"skills/edit\"\n[skills.source]\nkind = \"editable\"\npath = \"skills/edit\"\n".to_string(),
            &["edit-skill", "source"],
        ),
        (
            "unknown-created-at",
            "name = \"stable\"\ncreated_at = \"2020-01-01T00:00:00Z\"\n".to_string(),
            &["created_at"],
        ),
        (
            "unknown-resolved-path",
            format!(
                "name = \"stable\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"{url}\"\ngit_ref = \"{c1}\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"source\"\nsource = \"s\"\nresolved_path = \"/tmp/store/alpha\"\n"
            ),
            &["alpha", "resolved_path"],
        ),
        (
            "invalid-skill-package",
            "name = \"stable\"\n\n[[skills]]\nname = \"missing-skill\"\nkind = \"editable\"\npath = \"skills/no-skill-md\"\n".to_string(),
            &["SKILL.md"],
        ),
    ];

    for (label, body, expected) in &cases {
        let bad_manifest = project.join(format!("bad-{label}.toml"));
        write_manifest(&bad_manifest, body);
        let mut assert = env
            .rlt()
            .args([
                "create",
                "--from-file",
                bad_manifest.to_str().unwrap(),
                "--replace",
            ])
            .assert()
            .failure();
        for needle in *expected {
            assert = assert.stderr(predicates::str::contains(*needle));
        }

        assert_eq!(
            snapshot_tree(&reality_dir),
            reality_before,
            "{label}: existing reality artifacts changed"
        );
        assert_eq!(
            fs::read(&bindings_path).unwrap_or_default(),
            bindings_before,
            "{label}: bindings changed"
        );
        assert_eq!(
            workspace_status(&env, &ws_one),
            status_one_before,
            "{label}: workspace one status changed"
        );
        assert_eq!(
            workspace_status(&env, &ws_two),
            status_two_before,
            "{label}: workspace two status changed"
        );
        assert_eq!(
            global_status(&env),
            global_before,
            "{label}: global status changed"
        );
        assert_eq!(
            fs::read_to_string(ws_one.join(".agents/skills/alpha/SKILL.md")).unwrap(),
            ws_alpha_before,
            "{label}"
        );
        assert_eq!(
            fs::read_to_string(ws_one.join(".agents/rules/stored.md")).unwrap(),
            ws_rule_before,
            "{label}"
        );
        assert_eq!(
            fs::read_to_string(env.home.join(".agents/skills/alpha/SKILL.md")).unwrap(),
            global_alpha_before,
            "{label}"
        );
        assert_eq!(
            fs::read_to_string(env.home.join(".agents/rules/stored.md")).unwrap(),
            global_rule_before,
            "{label}"
        );
        if *label == "valid-local-then-bad-git" {
            assert!(
                !env.data_home
                    .join("reality/store/skills/new-local")
                    .exists(),
                "local-store artifact should not be materialized before later Git failure"
            );
        }
        let leftovers: Vec<String> = fs::read_dir(env.data_home.join("reality/realities"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with('.'))
            .collect();
        assert!(
            leftovers.is_empty(),
            "{label}: temporary reality directories left behind: {leftovers:?}"
        );
    }

    // Failed `--replace --shift` on a new target creates nothing and does not shift.
    let new_target_bad = project.join("bad-new-target.toml");
    write_manifest(
        &new_target_bad,
        "name = \"new-target\"\n\n[[skills]]\nname = \"ghost\"\nkind = \"editable\"\npath = \"skills/missing\"\n",
    );
    env.rlt()
        .current_dir(&ws_one)
        .args([
            "create",
            "--from-file",
            new_target_bad.to_str().unwrap(),
            "--name",
            "new-target",
            "--replace",
            "--shift",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("does not exist"));
    assert!(!env.reality_manifest_path("new-target").exists());
    assert!(!env.data_home.join("reality/realities/new-target").exists());
    assert_eq!(workspace_status(&env, &ws_one), status_one_before);
    assert_eq!(global_status(&env), global_before);
    assert_eq!(snapshot_tree(&reality_dir), reality_before);

    // Failed `--replace --shift` against the existing target leaves the old binding.
    let existing_bad = project.join("bad-existing-shift.toml");
    write_manifest(
        &existing_bad,
        &format!(
            "name = \"stable\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"{url}\"\ngit_ref = \"no-such-ref\"\ncomponents = [\"alpha\"]\n"
        ),
    );
    env.rlt()
        .current_dir(&ws_one)
        .args([
            "create",
            "--from-file",
            existing_bad.to_str().unwrap(),
            "--replace",
            "--shift",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("no-such-ref"));
    assert_eq!(workspace_status(&env, &ws_one), status_one_before);
    assert_eq!(snapshot_tree(&reality_dir), reality_before);
}

#[test]
fn git_store_artifacts_are_rolled_back_when_later_manifest_entry_fails() {
    let env = TestEnv::new();
    let remotes = env.workspaces_root.join("_txn_remotes");
    let new_repo = remotes.join("acme").join("uncached");
    init_git_repo(&env, &new_repo);
    write_git_skill(&new_repo, "skills/gamma", "gamma", "Gamma skill", "# Gamma");
    let gamma_commit = commit_all(&env, &new_repo, "gamma v1");
    let gamma_url = format!("file://{}", new_repo.display());

    let project = env.workspaces_root.join("txn-project");
    write_skill(
        &project.join("skills/local"),
        "local-skill",
        "Local skill",
        "# Local",
    );
    let existing_manifest = project.join("stable.toml");
    write_manifest(
        &existing_manifest,
        r##"name = "stable-txn"

[[skills]]
name = "local-skill"
kind = "manual"
origin = "skills/local"

[[rules]]
slug = "stored"
kind = "manual"
content = "# Stored\n"
"##,
    );
    env.rlt()
        .args(["create", "--from-file", existing_manifest.to_str().unwrap()])
        .assert()
        .success();

    let ws = env.create_git_workspace("txn-ws");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "stable-txn"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&env.home)
        .args(["shift", "stable-txn", "--global"])
        .assert()
        .success();

    let store_dir = env.data_home.join("reality/store");
    let reality_dir = env.data_home.join("reality/realities/stable-txn");
    let bindings_path = env.data_home.join("reality/bindings.toml");
    let store_before = snapshot_tree(&store_dir);
    let reality_before = snapshot_tree(&reality_dir);
    let bindings_before = fs::read(&bindings_path).unwrap_or_default();
    let ws_status_before = workspace_status(&env, &ws);
    let global_status_before = global_status(&env);
    let projected_before =
        fs::read_to_string(ws.join(".agents/skills/local-skill/SKILL.md")).unwrap();
    let global_projected_before =
        fs::read_to_string(env.home.join(".agents/skills/local-skill/SKILL.md")).unwrap();

    let failing_manifest = project.join("failing.toml");
    write_manifest(
        &failing_manifest,
        &format!(
            r#"name = "stable-txn"

[[sources]]
id = "gamma-src"
kind = "git"
url = "{gamma_url}"
git_ref = "{gamma_commit}"

[[skills]]
name = "gamma"
kind = "source"
source = "gamma-src"

[[skills]]
name = "delta"
kind = "source"
source = "gamma-src"
"#
        ),
    );

    // Failed --replace rolls back every newly fetched/staged Skill Store artifact.
    env.rlt()
        .args([
            "create",
            "--from-file",
            failing_manifest.to_str().unwrap(),
            "--replace",
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("delta"));

    assert_eq!(
        snapshot_tree(&store_dir),
        store_before,
        "Skill Store tree must be unchanged after failed --replace"
    );
    assert_eq!(snapshot_tree(&reality_dir), reality_before);
    assert_eq!(
        fs::read(&bindings_path).unwrap_or_default(),
        bindings_before
    );
    assert_eq!(workspace_status(&env, &ws), ws_status_before);
    assert_eq!(global_status(&env), global_status_before);
    assert_eq!(
        fs::read_to_string(ws.join(".agents/skills/local-skill/SKILL.md")).unwrap(),
        projected_before
    );
    assert_eq!(
        fs::read_to_string(env.home.join(".agents/skills/local-skill/SKILL.md")).unwrap(),
        global_projected_before
    );
    assert!(!store_dir.join("skills/gamma").exists());
    assert!(
        !store_dir.join("git").exists(),
        "failed fetch/index must not leave bare repos or commit caches behind"
    );

    // The same failure safety applies when creating a brand-new Reality.
    let new_target_manifest = project.join("new-target-failing.toml");
    write_manifest(
        &new_target_manifest,
        &format!(
            r#"name = "new-txn-target"

[[sources]]
id = "gamma-src"
kind = "git"
url = "{gamma_url}"
git_ref = "{gamma_commit}"

[[skills]]
name = "gamma"
kind = "source"
source = "gamma-src"

[[skills]]
name = "delta"
kind = "source"
source = "gamma-src"
"#
        ),
    );
    env.rlt()
        .args([
            "create",
            "--from-file",
            new_target_manifest.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicates::str::contains("delta"));
    assert!(!env.reality_manifest_path("new-txn-target").exists());
    assert!(!env
        .data_home
        .join("reality/realities/new-txn-target")
        .exists());
    assert_eq!(snapshot_tree(&store_dir), store_before);
    assert!(!store_dir.join("skills/gamma").exists());
    assert!(!store_dir.join("git").exists());
}
