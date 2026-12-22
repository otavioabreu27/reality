mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::TestEnv;
use predicates::prelude::*;
use serde_json::Value;

fn create_skill_dir(
    base: &Path,
    dir_name: &str,
    name: &str,
    description: &str,
    body: &str,
) -> PathBuf {
    let skill_dir = base.join(dir_name);
    fs::create_dir_all(skill_dir.join("scripts")).expect("create skill dirs");
    let skill_md = format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n");
    fs::write(skill_dir.join("SKILL.md"), skill_md).expect("write SKILL.md");
    fs::write(skill_dir.join("scripts/helper.sh"), "#!/bin/sh\necho v1\n").expect("write helper");
    skill_dir
}

#[test]
fn install_local_store_skill_projects_and_lists_packages() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("app");
    let skill_src = create_skill_dir(
        &env.workspaces_root,
        "author-my-skill",
        "my-skill",
        "Performs helpful checks",
        "# My Skill\nInitial body v1",
    );

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();

    // Install into the active workspace Reality.
    env.rlt()
        .current_dir(&ws)
        .args(["install", skill_src.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("my-skill"));

    // JSON install output exposes the `reality` field and no legacy `env` field.
    let install_json = env
        .rlt()
        .current_dir(&ws)
        .args(["install", skill_src.to_str().unwrap(), "--json"])
        .assert()
        .success();
    let install_payload: Value =
        serde_json::from_slice(&install_json.get_output().stdout).expect("valid install json");
    assert_eq!(install_payload["reality"], "work");
    assert!(install_payload.get("env").is_none());

    // Both default agent targets should have granular symlinks.
    let agents_link = ws.join(".agents/skills/my-skill");
    let claude_link = ws.join(".claude/skills/my-skill");
    assert!(agents_link
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(claude_link
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());

    // Symlinks point into the central Skill Store, not the authoring directory.
    let target = fs::read_link(&agents_link).unwrap();
    let store_dir = env.data_home.join("reality/store");
    assert!(
        target.starts_with(&store_dir),
        "expected symlink target {} to live under store {}",
        target.display(),
        store_dir.display()
    );

    // Git status remains clean and .git/info/exclude records projected paths.
    env.assert_git_clean(&ws);
    let exclude = env.read_git_exclude(&ws);
    assert!(exclude.contains("/.agents/skills/my-skill"));
    assert!(exclude.contains("/.claude/skills/my-skill"));

    // Subsequent edits to the authoring directory must NOT mutate store-backed skill.
    fs::write(
        skill_src.join("SKILL.md"),
        "---\nname: my-skill\ndescription: Updated desc\n---\n\n# My Skill\nMutated v2\n",
    )
    .unwrap();
    let projected_md = fs::read_to_string(agents_link.join("SKILL.md")).unwrap();
    assert!(projected_md.contains("Initial body v1"));
    assert!(!projected_md.contains("Mutated v2"));

    // `rlt packages` (human and JSON) reports installed manual skill and description.
    env.rlt()
        .current_dir(&ws)
        .args(["packages"])
        .assert()
        .success()
        .stdout(predicate::str::contains("my-skill"))
        .stdout(predicate::str::contains("manual"))
        .stdout(predicate::str::contains("Performs helpful checks"));

    let out = env
        .rlt()
        .current_dir(&ws)
        .args(["packages", "--json"])
        .assert()
        .success();
    let packages: Vec<Value> = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(packages.len(), 1);
    assert_eq!(packages[0]["name"], "my-skill");
    assert_eq!(packages[0]["description"], "Performs helpful checks");
    assert_eq!(packages[0]["source_kind"], "manual");
    assert_eq!(packages[0]["lifecycle"], "manual");
}

#[test]
fn install_editable_skill_reflects_live_edits_across_workspaces() {
    let env = TestEnv::new();
    let ws_a = env.create_git_workspace("ws-a");
    let ws_b = env.create_git_workspace("ws-b");
    let skill_src = create_skill_dir(
        &env.workspaces_root,
        "live-skill-src",
        "live-skill",
        "Live editable skill",
        "# Live\nv1 content",
    );

    env.rlt().args(["create", "dev"]).assert().success();
    env.rlt()
        .current_dir(&ws_a)
        .args(["shift", "dev"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws_b)
        .args(["shift", "dev"])
        .assert()
        .success();

    env.rlt()
        .current_dir(&ws_a)
        .args(["install", "-e", skill_src.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("editable"));

    let link_a = ws_a.join(".agents/skills/live-skill");
    let link_b = ws_b.join(".claude/skills/live-skill");
    assert_eq!(
        fs::read_link(&link_a).unwrap(),
        skill_src.canonicalize().unwrap()
    );
    assert_eq!(
        fs::read_link(&link_b).unwrap(),
        skill_src.canonicalize().unwrap()
    );

    // Edit SKILL.md and helper file directly without reinstalling.
    fs::write(
        skill_src.join("SKILL.md"),
        "---\nname: live-skill\ndescription: Live editable skill\n---\n\n# Live\nv2 live edit\n",
    )
    .unwrap();
    fs::write(
        skill_src.join("scripts/helper.sh"),
        "#!/bin/sh\necho v2-live\n",
    )
    .unwrap();

    assert!(fs::read_to_string(link_a.join("SKILL.md"))
        .unwrap()
        .contains("v2 live edit"));
    assert!(fs::read_to_string(link_b.join("SKILL.md"))
        .unwrap()
        .contains("v2 live edit"));
    assert!(fs::read_to_string(link_b.join("scripts/helper.sh"))
        .unwrap()
        .contains("v2-live"));

    env.assert_git_clean(&ws_a);
    env.assert_git_clean(&ws_b);

    let out = env
        .rlt()
        .args(["packages", "--reality", "dev", "--json"])
        .assert()
        .success();
    let packages: Vec<Value> = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(packages.len(), 1);
    assert_eq!(packages[0]["name"], "live-skill");
    assert_eq!(packages[0]["source_kind"], "editable");
    assert_eq!(
        packages[0]["source_path"],
        skill_src.canonicalize().unwrap().to_str().unwrap()
    );
}

#[test]
fn target_resolution_reality_flag_vs_cwd_vs_missing_error() {
    let env = TestEnv::new();
    let unbound = env.create_plain_workspace("unbound");
    let bound = env.create_plain_workspace("bound");
    let nested = bound.join("packages/sub");
    fs::create_dir_all(&nested).unwrap();

    let skill_src = create_skill_dir(
        &env.workspaces_root,
        "target-skill-src",
        "target-skill",
        "Checks target resolution",
        "# Target Skill",
    );

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt()
        .current_dir(&bound)
        .args(["shift", "alpha"])
        .assert()
        .success();

    // Outside any bound workspace without --reality fails clearly.
    env.rlt()
        .current_dir(&unbound)
        .args(["install", skill_src.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no Current Reality is active"));

    env.rlt()
        .current_dir(&unbound)
        .args(["packages"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no Current Reality is active"));

    env.rlt()
        .current_dir(&unbound)
        .args(["uninstall", "target-skill"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no Current Reality is active"));

    // Explicit --reality works from an unbound workspace.
    env.rlt()
        .current_dir(&unbound)
        .args(["install", skill_src.to_str().unwrap(), "--reality", "alpha"])
        .assert()
        .success();

    // Active binding is resolved from nested subdirectories too.
    env.rlt()
        .current_dir(&nested)
        .args(["packages"])
        .assert()
        .success()
        .stdout(predicate::str::contains("target-skill"));

    assert!(bound
        .join(".agents/skills/target-skill")
        .symlink_metadata()
        .is_ok());
    assert!(!unbound.join(".agents/skills/target-skill").exists());
}

#[test]
fn multi_workspace_fanout_and_uninstall_preserves_shared_store() {
    let env = TestEnv::new();
    let work_1 = env.create_git_workspace("work-1");
    let work_2 = env.create_git_workspace("work-2");
    let personal_1 = env.create_git_workspace("personal-1");

    let shared_src = create_skill_dir(
        &env.workspaces_root,
        "shared-skill-src",
        "shared-skill",
        "Used in both realities",
        "# Shared Skill",
    );
    let extra_src = create_skill_dir(
        &env.workspaces_root,
        "extra-skill-src",
        "extra-skill",
        "Work only skill",
        "# Extra Skill",
    );

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt().args(["create", "personal"]).assert().success();

    env.rlt()
        .current_dir(&work_1)
        .args(["shift", "work"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&work_2)
        .args(["shift", "work"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&personal_1)
        .args(["shift", "personal"])
        .assert()
        .success();

    // Both Realities install the same package -> share the same cached store path.
    env.rlt()
        .args(["install", shared_src.to_str().unwrap(), "--reality", "work"])
        .assert()
        .success();
    env.rlt()
        .args([
            "install",
            shared_src.to_str().unwrap(),
            "--reality",
            "personal",
        ])
        .assert()
        .success();

    let work1_store_target = fs::read_link(work_1.join(".agents/skills/shared-skill")).unwrap();
    let work2_store_target = fs::read_link(work_2.join(".agents/skills/shared-skill")).unwrap();
    let personal_store_target =
        fs::read_link(personal_1.join(".agents/skills/shared-skill")).unwrap();
    assert_eq!(work1_store_target, work2_store_target);
    assert_eq!(work1_store_target, personal_store_target);

    // Installing another skill into `work` refreshes both bound workspaces immediately.
    env.rlt()
        .args(["install", extra_src.to_str().unwrap(), "--reality", "work"])
        .assert()
        .success();
    assert!(work_1
        .join(".agents/skills/extra-skill")
        .symlink_metadata()
        .is_ok());
    assert!(work_2
        .join(".claude/skills/extra-skill")
        .symlink_metadata()
        .is_ok());
    assert!(!personal_1.join(".agents/skills/extra-skill").exists());

    // Uninstall shared-skill from `work` -> gone in work_1 & work_2, intact in personal_1 and store.
    let uninstall_out = env
        .rlt()
        .args(["uninstall", "shared-skill", "--reality", "work", "--json"])
        .assert()
        .success();
    let uninstall_payload: Value =
        serde_json::from_slice(&uninstall_out.get_output().stdout).expect("valid uninstall json");
    assert_eq!(uninstall_payload["reality"], "work");
    assert_eq!(uninstall_payload["uninstalled"], "shared-skill");
    assert!(uninstall_payload.get("env").is_none());

    assert!(work_1
        .join(".agents/skills/shared-skill")
        .symlink_metadata()
        .is_err());
    assert!(work_1
        .join(".claude/skills/shared-skill")
        .symlink_metadata()
        .is_err());
    assert!(work_2
        .join(".agents/skills/shared-skill")
        .symlink_metadata()
        .is_err());
    assert!(work_2
        .join(".claude/skills/shared-skill")
        .symlink_metadata()
        .is_err());

    assert!(personal_1
        .join(".agents/skills/shared-skill")
        .symlink_metadata()
        .is_ok());
    assert!(personal_store_target.join("SKILL.md").is_file());

    env.assert_git_clean(&work_1);
    env.assert_git_clean(&work_2);
    env.assert_git_clean(&personal_1);

    // Uninstalling a non-existent skill fails clearly.
    env.rlt()
        .args(["uninstall", "shared-skill", "--reality", "work"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("not installed"));
}

#[test]
fn collision_safety_preserves_git_tracked_and_unmanaged_skills() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("collision-repo");

    // Pre-existing Git-tracked skill at .agents/skills/collide
    let tracked_dir = ws.join(".agents/skills/collide");
    fs::create_dir_all(&tracked_dir).unwrap();
    fs::write(tracked_dir.join("SKILL.md"), "repo-tracked-original\n").unwrap();
    env.git(&ws, &["add", ".agents/skills/collide/SKILL.md"]);
    env.git(&ws, &["commit", "-m", "track repo skill"]);

    // Pre-existing unmanaged local directory at .claude/skills/collide
    let unmanaged_dir = ws.join(".claude/skills/collide");
    fs::create_dir_all(&unmanaged_dir).unwrap();
    fs::write(unmanaged_dir.join("SKILL.md"), "unmanaged-local-original\n").unwrap();

    let incoming = create_skill_dir(
        &env.workspaces_root,
        "incoming-collide",
        "collide",
        "Should not overwrite existing skills",
        "# Incoming",
    );

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();

    env.rlt()
        .current_dir(&ws)
        .args(["install", incoming.to_str().unwrap()])
        .assert()
        .success()
        .stderr(predicate::str::contains("warning"))
        .stderr(predicate::str::contains(".agents/skills/collide"))
        .stderr(predicate::str::contains(".claude/skills/collide"));

    // Both existing files must remain completely untouched (not replaced with symlinks).
    assert!(!tracked_dir
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        fs::read_to_string(tracked_dir.join("SKILL.md")).unwrap(),
        "repo-tracked-original\n"
    );
    assert!(!unmanaged_dir
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        fs::read_to_string(unmanaged_dir.join("SKILL.md")).unwrap(),
        "unmanaged-local-original\n"
    );
}

#[test]
fn install_validates_skill_frontmatter_and_rejects_invalid_packages() {
    let env = TestEnv::new();
    env.rlt().args(["create", "work"]).assert().success();

    // Missing SKILL.md
    let no_md = env.workspaces_root.join("no-md");
    fs::create_dir_all(&no_md).unwrap();
    env.rlt()
        .args(["install", no_md.to_str().unwrap(), "--reality", "work"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("SKILL.md"));

    // Missing frontmatter
    let no_fm = env.workspaces_root.join("no-fm");
    fs::create_dir_all(&no_fm).unwrap();
    fs::write(no_fm.join("SKILL.md"), "# Just markdown\n").unwrap();
    env.rlt()
        .args(["install", no_fm.to_str().unwrap(), "--reality", "work"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("frontmatter"));

    // Missing description
    let no_desc = env.workspaces_root.join("no-desc");
    fs::create_dir_all(&no_desc).unwrap();
    fs::write(no_desc.join("SKILL.md"), "---\nname: only-name\n---\n").unwrap();
    env.rlt()
        .args(["install", no_desc.to_str().unwrap(), "--reality", "work"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("description"));

    // Missing name
    let no_name = env.workspaces_root.join("no-name");
    fs::create_dir_all(&no_name).unwrap();
    fs::write(
        no_name.join("SKILL.md"),
        "---\ndescription: only desc\n---\n",
    )
    .unwrap();
    env.rlt()
        .args(["install", no_name.to_str().unwrap(), "--reality", "work"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("name"));

    // Invalid skill name
    let bad_name = env.workspaces_root.join("bad-name");
    fs::create_dir_all(&bad_name).unwrap();
    fs::write(
        bad_name.join("SKILL.md"),
        "---\nname: ../escape\ndescription: sneaky\n---\n",
    )
    .unwrap();
    env.rlt()
        .args(["install", bad_name.to_str().unwrap(), "--reality", "work"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid skill name"));
}

#[test]
fn reinstall_switches_between_store_and_editable() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("switch-ws");
    let skill_src = create_skill_dir(
        &env.workspaces_root,
        "switch-skill-src",
        "switch-skill",
        "Switchable skill",
        "# Switch v1",
    );

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();

    env.rlt()
        .current_dir(&ws)
        .args(["install", skill_src.to_str().unwrap()])
        .assert()
        .success();

    let link = ws.join(".agents/skills/switch-skill");
    assert!(fs::read_link(&link)
        .unwrap()
        .starts_with(env.data_home.join("reality/store")));

    // Reinstall with --editable -> symlink atomically switches to authoring dir.
    env.rlt()
        .current_dir(&ws)
        .args(["install", "--editable", skill_src.to_str().unwrap()])
        .assert()
        .success();
    assert_eq!(
        fs::read_link(&link).unwrap(),
        skill_src.canonicalize().unwrap()
    );

    let out = env
        .rlt()
        .current_dir(&ws)
        .args(["packages", "--json"])
        .assert()
        .success();
    let packages: Vec<Value> = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(packages.len(), 1);
    assert_eq!(packages[0]["source_kind"], "editable");
}
