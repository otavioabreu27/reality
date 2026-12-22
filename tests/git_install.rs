mod common;

use std::fs;
use std::io;
use std::path::PathBuf;

use common::{commit_all, init_git_repo, write_git_skill as write_skill, TestEnv};
use predicates::prelude::*;
use reality::git_source::{select_skills, CommitSnapshot, DiscoveredSkill, GitSkillSpec};
use reality::ui::Prompter;
use serde_json::Value;

fn make_remotes_root(env: &TestEnv) -> PathBuf {
    let root = env.workspaces_root.join("_remotes");
    fs::create_dir_all(&root).expect("create remotes root");
    root
}

struct FakePrompter {
    selection: Vec<usize>,
}

impl Prompter for FakePrompter {
    fn confirm(&self, _message: &str, default: bool) -> io::Result<bool> {
        Ok(default)
    }

    fn multi_select(&self, _message: &str, _items: &[String]) -> io::Result<Vec<usize>> {
        Ok(self.selection.clone())
    }
}

#[test]
fn single_skill_repo_auto_installs_and_locks_commit_and_hash() {
    let env = TestEnv::new();
    let remotes = make_remotes_root(&env);
    let repo_dir = remotes.join("acme").join("single-skill");
    init_git_repo(&env, &repo_dir);
    write_skill(
        &repo_dir,
        "",
        "rust-helper",
        "Rust helper skill",
        "# Rust v1",
    );
    let commit = commit_all(&env, &repo_dir, "initial v1");

    let ws = env.create_git_workspace("proj-a");

    env.rlt().args(["create", "dev"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "dev"])
        .assert()
        .success();

    let out = env
        .rlt()
        .current_dir(&ws)
        .env("RLT_GIT_BASE_URL", format!("file://{}", remotes.display()))
        .args(["install", "acme/single-skill", "--json"])
        .output()
        .expect("run rlt install");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload: Value = serde_json::from_slice(&out.stdout).expect("parse json");
    assert_eq!(payload["reality"], "dev");
    assert!(payload.get("env").is_none());
    assert_eq!(payload["name"], "rust-helper");
    assert_eq!(payload["source_kind"], "git");
    assert_eq!(payload["commit"], commit);
    assert!(payload["content_hash"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert_eq!(payload["reused_cache"], false);
    assert_eq!(payload["refreshed_workspaces"], 1);

    let projected = ws.join(".agents/skills/rust-helper/SKILL.md");
    assert!(projected.is_file());
    assert!(fs::read_to_string(&projected)
        .unwrap()
        .contains("# Rust v1"));
    env.assert_git_clean(&ws);

    let manifest = fs::read_to_string(env.reality_manifest_path("dev")).unwrap();
    assert!(manifest.contains("[[sources]]"));
    assert!(manifest.contains("kind = \"git\""));
    assert!(manifest.contains(&format!("revision = \"{commit}\"")));
    assert!(manifest.contains("kind = \"source\""));
    assert!(manifest.contains("content_hash = \"sha256:"));

    // Verify `rlt packages --json` exposes git source metadata.
    let pkg_out = env
        .rlt()
        .current_dir(&ws)
        .args(["packages", "--json"])
        .output()
        .expect("run rlt packages");
    assert!(pkg_out.status.success());
    let pkgs: Value = serde_json::from_slice(&pkg_out.stdout).expect("parse packages json");
    assert_eq!(pkgs[0]["name"], "rust-helper");
    assert_eq!(pkgs[0]["source_kind"], "git");
    assert_eq!(pkgs[0]["commit"], commit);
}

#[test]
fn full_file_url_install_works() {
    let env = TestEnv::new();
    let repo_dir = env.workspaces_root.join("standalone-skill");
    init_git_repo(&env, &repo_dir);
    write_skill(&repo_dir, "", "solo", "Solo skill", "# Solo body");
    let commit = commit_all(&env, &repo_dir, "initial");

    env.rlt().args(["create", "dev"]).assert().success();
    let url = format!("file://{}", repo_dir.display());
    let out = env
        .rlt()
        .args(["install", &url, "--reality", "dev", "--json"])
        .output()
        .expect("install file://");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload: Value = serde_json::from_slice(&out.stdout).expect("parse json");
    assert_eq!(payload["name"], "solo");
    assert_eq!(payload["commit"], commit);
    assert_eq!(payload["source_path"], url);
}

#[test]
fn multi_skill_repo_non_tty_lists_skills_and_exits_nonzero() {
    let env = TestEnv::new();
    let remotes = make_remotes_root(&env);
    let repo_dir = remotes.join("acme").join("monorepo");
    init_git_repo(&env, &repo_dir);
    write_skill(&repo_dir, "skills/alpha", "alpha", "Alpha skill", "# Alpha");
    write_skill(&repo_dir, "skills/beta", "beta", "Beta skill", "# Beta");
    write_skill(&repo_dir, "skills/gamma", "gamma", "Gamma skill", "# Gamma");
    commit_all(&env, &repo_dir, "three skills");

    env.rlt().args(["create", "dev"]).assert().success();

    env.rlt()
        .env("RLT_GIT_BASE_URL", format!("file://{}", remotes.display()))
        .args(["install", "acme/monorepo", "--reality", "dev"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("alpha"))
        .stderr(predicate::str::contains("beta"))
        .stderr(predicate::str::contains("gamma"))
        .stderr(predicate::str::contains("--all"));
}

#[test]
fn multi_skill_repo_installs_selected_skills_and_all_flag() {
    let env = TestEnv::new();
    let remotes = make_remotes_root(&env);
    let repo_dir = remotes.join("acme").join("monorepo");
    init_git_repo(&env, &repo_dir);
    write_skill(&repo_dir, "skills/alpha", "alpha", "Alpha skill", "# Alpha");
    write_skill(&repo_dir, "skills/beta", "beta", "Beta skill", "# Beta");
    write_skill(&repo_dir, "skills/gamma", "gamma", "Gamma skill", "# Gamma");
    commit_all(&env, &repo_dir, "three skills");

    let ws_sel = env.create_git_workspace("ws-sel");
    env.rlt().args(["create", "subset"]).assert().success();
    env.rlt()
        .current_dir(&ws_sel)
        .args(["shift", "subset"])
        .assert()
        .success();

    env.rlt()
        .current_dir(&ws_sel)
        .env("RLT_GIT_BASE_URL", format!("file://{}", remotes.display()))
        .args(["install", "acme/monorepo@alpha,gamma"])
        .assert()
        .success();

    assert!(ws_sel.join(".agents/skills/alpha/SKILL.md").is_file());
    assert!(ws_sel.join(".agents/skills/gamma/SKILL.md").is_file());
    assert!(!ws_sel.join(".agents/skills/beta").exists());

    // `--all` installs all three skills into another Reality.
    env.rlt().args(["create", "full"]).assert().success();
    let out = env
        .rlt()
        .env("RLT_GIT_BASE_URL", format!("file://{}", remotes.display()))
        .args([
            "install",
            "acme/monorepo",
            "--all",
            "--reality",
            "full",
            "--json",
        ])
        .output()
        .expect("install --all");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload: Value = serde_json::from_slice(&out.stdout).expect("parse json");
    assert_eq!(payload["installed"].as_array().unwrap().len(), 3);
}

#[test]
fn multi_skill_interactive_selector_via_prompter() {
    let snapshot = CommitSnapshot {
        url: "https://example.com/acme/mono.git".to_string(),
        commit: "0123456789abcdef0123456789abcdef01234567".to_string(),
        skills: vec![
            DiscoveredSkill {
                name: "alpha".to_string(),
                description: "Alpha".to_string(),
                subpath: Some("skills/alpha".to_string()),
                store_path: PathBuf::from("/tmp/alpha"),
                content_hash: "sha256:aaa".to_string(),
            },
            DiscoveredSkill {
                name: "beta".to_string(),
                description: "Beta".to_string(),
                subpath: Some("skills/beta".to_string()),
                store_path: PathBuf::from("/tmp/beta"),
                content_hash: "sha256:bbb".to_string(),
            },
            DiscoveredSkill {
                name: "gamma".to_string(),
                description: "Gamma".to_string(),
                subpath: Some("skills/gamma".to_string()),
                store_path: PathBuf::from("/tmp/gamma"),
                content_hash: "sha256:ccc".to_string(),
            },
        ],
    };
    let spec = GitSkillSpec {
        raw: "acme/mono".to_string(),
        url: snapshot.url.clone(),
        skills: Vec::new(),
        git_ref: None,
    };

    let selected = select_skills(
        &snapshot,
        &spec,
        false,
        true,
        &FakePrompter {
            selection: vec![0, 2],
        },
    )
    .expect("interactive selection should succeed");
    assert_eq!(
        selected.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        vec!["alpha", "gamma"]
    );

    let err = select_skills(
        &snapshot,
        &spec,
        false,
        true,
        &FakePrompter {
            selection: Vec::new(),
        },
    )
    .expect_err("empty selection should cancel");
    assert!(err.to_string().contains("cancelled"));
}

#[test]
fn ref_pinning_tag_branch_sha_and_missing_errors() {
    let env = TestEnv::new();
    let remotes = make_remotes_root(&env);
    let repo_dir = remotes.join("acme").join("versioned");
    init_git_repo(&env, &repo_dir);

    write_skill(&repo_dir, "skills/lint", "lint", "Lint v1", "VERSION=1");
    let sha_v1 = commit_all(&env, &repo_dir, "v1");
    env.git(&repo_dir, &["tag", "v1.0.0"]);

    write_skill(&repo_dir, "skills/lint", "lint", "Lint v2", "VERSION=2");
    let _sha_v2 = commit_all(&env, &repo_dir, "v2");

    env.git(&repo_dir, &["checkout", "-b", "canary"]);
    write_skill(&repo_dir, "skills/lint", "lint", "Lint canary", "VERSION=3");
    let sha_canary = commit_all(&env, &repo_dir, "canary v3");
    env.git(&repo_dir, &["checkout", "main"]);

    let base_url = format!("file://{}", remotes.display());

    // Pin to tag v1.0.0
    env.rlt().args(["create", "tag-reality"]).assert().success();
    let ws_tag = env.create_git_workspace("ws-tag");
    env.rlt()
        .current_dir(&ws_tag)
        .args(["shift", "tag-reality"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws_tag)
        .env("RLT_GIT_BASE_URL", &base_url)
        .args(["install", "acme/versioned@lint#v1.0.0"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(ws_tag.join(".agents/skills/lint/SKILL.md"))
            .unwrap()
            .contains("VERSION=1")
    );

    // Pin to branch canary
    env.rlt()
        .args(["create", "branch-reality"])
        .assert()
        .success();
    let out = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "install",
            "acme/versioned@lint#canary",
            "--reality",
            "branch-reality",
            "--json",
        ])
        .output()
        .expect("install branch ref");
    assert!(out.status.success());
    let payload: Value = serde_json::from_slice(&out.stdout).expect("parse json");
    assert_eq!(payload["commit"], sha_canary);

    // Pin to exact commit SHA (short prefix)
    let short_v1 = &sha_v1[..10];
    env.rlt().args(["create", "sha-reality"]).assert().success();
    let out_sha = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "install",
            &format!("acme/versioned@lint#{short_v1}"),
            "--reality",
            "sha-reality",
            "--json",
        ])
        .output()
        .expect("install sha ref");
    assert!(out_sha.status.success());
    let sha_payload: Value = serde_json::from_slice(&out_sha.stdout).expect("parse json");
    assert_eq!(sha_payload["commit"], sha_v1);

    // Missing skill name fails clearly.
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "install",
            "acme/versioned@does-not-exist",
            "--reality",
            "tag-reality",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("does-not-exist"))
        .stderr(predicate::str::contains("Available skills"));

    // Missing ref fails clearly.
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "install",
            "acme/versioned@lint#no-such-ref",
            "--reality",
            "tag-reality",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no-such-ref"));
}

#[test]
fn offline_cache_reuse_across_realities_after_remote_deleted() {
    let env = TestEnv::new();
    let remotes = make_remotes_root(&env);
    let repo_dir = remotes.join("acme").join("cached-skill");
    init_git_repo(&env, &repo_dir);
    write_skill(&repo_dir, "", "offline-ok", "Cached skill", "OFFLINE_BODY");
    let commit = commit_all(&env, &repo_dir, "initial");

    let base_url = format!("file://{}", remotes.display());
    env.rlt().args(["create", "reality-one"]).assert().success();
    env.rlt().args(["create", "reality-two"]).assert().success();

    let first_out = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "install",
            &format!("acme/cached-skill#{commit}"),
            "--reality",
            "reality-one",
            "--json",
        ])
        .output()
        .expect("first install");
    assert!(first_out.status.success());
    let first: Value = serde_json::from_slice(&first_out.stdout).expect("parse json");
    assert_eq!(first["reused_cache"], false);

    // Delete upstream repository completely to simulate a 100% offline Reality.
    fs::remove_dir_all(&repo_dir).expect("delete upstream repo");
    assert!(!repo_dir.exists());

    let second_out = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "install",
            &format!("acme/cached-skill#{commit}"),
            "--reality",
            "reality-two",
            "--json",
        ])
        .output()
        .expect("offline second install");
    assert!(
        second_out.status.success(),
        "offline install failed: {}",
        String::from_utf8_lossy(&second_out.stderr)
    );
    let second: Value = serde_json::from_slice(&second_out.stdout).expect("parse json");
    assert_eq!(second["reused_cache"], true);
    assert_eq!(second["commit"], commit);
    assert_eq!(second["content_hash"], first["content_hash"]);
}

#[test]
fn git_install_propagates_newer_shared_snapshot_to_existing_realities() {
    let env = TestEnv::new();
    let remotes = make_remotes_root(&env);
    let repo_dir = remotes.join("acme").join("propagate-install");
    init_git_repo(&env, &repo_dir);
    write_skill(&repo_dir, "", "prop-skill", "Prop skill v1", "PROP_GIT=1");
    let c1 = commit_all(&env, &repo_dir, "v1");
    let base_url = format!("file://{}", remotes.display());

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    let ws_alpha = env.create_git_workspace("ws-prop-git-a");
    let ws_beta = env.create_git_workspace("ws-prop-git-b");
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

    // Beta binds the shared Git Source at v1.
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args(["install", "acme/propagate-install", "--reality", "beta"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(ws_beta.join(".agents/skills/prop-skill/SKILL.md"))
            .unwrap()
            .contains("PROP_GIT=1")
    );

    write_skill(&repo_dir, "", "prop-skill", "Prop skill v2", "PROP_GIT=2");
    let c2 = commit_all(&env, &repo_dir, "v2");
    assert_ne!(c1, c2);

    // Installing the same Git Source into alpha fetches v2 and must reconcile beta too.
    let install = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "install",
            "acme/propagate-install",
            "--reality",
            "alpha",
            "--json",
        ])
        .output()
        .expect("install into alpha");
    assert!(
        install.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );
    let payload: Value = serde_json::from_slice(&install.stdout).unwrap();
    assert_eq!(payload["commit"], c2);

    for ws in [&ws_alpha, &ws_beta] {
        assert!(
            fs::read_to_string(ws.join(".agents/skills/prop-skill/SKILL.md"))
                .unwrap()
                .contains("PROP_GIT=2")
        );
    }
    let beta_manifest = common::parse_toml_file(&env.reality_manifest_path("beta"));
    assert_eq!(
        beta_manifest["skills"][0]["source"]["revision"].as_str(),
        Some(c2.as_str())
    );
    let status = common::workspace_status(&env, &ws_beta);
    assert_eq!(status["sources"][0]["revision"], c2);
    assert_eq!(status["sources"][0]["status"], "ok");
    let packages = common::parse_json(
        &env.rlt()
            .args(["packages", "--reality", "beta", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(packages[0]["source_revision"], c2);
    assert_eq!(packages[0]["source_latest_revision"], c2);
}

#[test]
fn update_fetches_newer_commit_and_propagates_to_all_bound_workspaces() {
    let env = TestEnv::new();
    let remotes = make_remotes_root(&env);
    let repo_dir = remotes.join("acme").join("live-skill");
    init_git_repo(&env, &repo_dir);
    write_skill(&repo_dir, "", "deploy", "Deploy v1", "DEPLOY_VERSION=1");
    let c1 = commit_all(&env, &repo_dir, "v1");

    let ws1 = env.create_git_workspace("ws1");
    let ws2 = env.create_git_workspace("ws2");

    env.rlt().args(["create", "team"]).assert().success();
    env.rlt()
        .current_dir(&ws1)
        .args(["shift", "team"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws2)
        .args(["shift", "team"])
        .assert()
        .success();

    let base_url = format!("file://{}", remotes.display());
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args(["install", "acme/live-skill", "--reality", "team"])
        .assert()
        .success();

    assert!(
        fs::read_to_string(ws1.join(".agents/skills/deploy/SKILL.md"))
            .unwrap()
            .contains("DEPLOY_VERSION=1")
    );
    assert!(
        fs::read_to_string(ws2.join(".agents/skills/deploy/SKILL.md"))
            .unwrap()
            .contains("DEPLOY_VERSION=1")
    );

    // Push a new commit upstream.
    write_skill(&repo_dir, "", "deploy", "Deploy v2", "DEPLOY_VERSION=2");
    let c2 = commit_all(&env, &repo_dir, "v2");
    assert_ne!(c1, c2);

    let upd_out = env
        .rlt()
        .args(["update", "--reality", "team", "--json"])
        .output()
        .expect("run rlt update");
    assert!(
        upd_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&upd_out.stderr)
    );
    let report: Value = serde_json::from_slice(&upd_out.stdout).expect("parse update json");
    assert_eq!(report["reality"], "team");
    assert!(report.get("env").is_none());
    assert_eq!(report["updated_count"], 1);
    assert_eq!(report["refreshed_workspaces"], 2);
    assert_eq!(report["items"][0]["status"], "updated");
    assert_eq!(report["items"][0]["old_commit"], c1);
    assert_eq!(report["items"][0]["new_commit"], c2);

    // Both bound workspaces immediately see v2!
    assert!(
        fs::read_to_string(ws1.join(".agents/skills/deploy/SKILL.md"))
            .unwrap()
            .contains("DEPLOY_VERSION=2")
    );
    assert!(
        fs::read_to_string(ws2.join(".agents/skills/deploy/SKILL.md"))
            .unwrap()
            .contains("DEPLOY_VERSION=2")
    );
    env.assert_git_clean(&ws1);
    env.assert_git_clean(&ws2);
}

#[test]
fn update_reports_sha_ref_at_same_commit_up_to_date() {
    let env = TestEnv::new();
    let remotes = make_remotes_root(&env);
    let repo_dir = remotes.join("acme").join("pinned-skill");
    init_git_repo(&env, &repo_dir);
    write_skill(&repo_dir, "", "strict", "Strict v1", "STRICT_VERSION=1");
    let c1 = commit_all(&env, &repo_dir, "v1");

    let ws = env.create_git_workspace("ws-pin");
    env.rlt().args(["create", "pinned"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "pinned"])
        .assert()
        .success();

    let base_url = format!("file://{}", remotes.display());
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args([
            "install",
            &format!("acme/pinned-skill#{c1}"),
            "--reality",
            "pinned",
        ])
        .assert()
        .success();

    // Advance upstream repo.
    write_skill(&repo_dir, "", "strict", "Strict v2", "STRICT_VERSION=2");
    let _c2 = commit_all(&env, &repo_dir, "v2");

    let upd_out = env
        .rlt()
        .args(["update", "strict", "--reality", "pinned", "--json"])
        .output()
        .expect("run rlt update");
    assert!(upd_out.status.success());
    let report: Value = serde_json::from_slice(&upd_out.stdout).expect("parse json");
    assert_eq!(report["updated_count"], 0);
    assert_eq!(report["items"][0]["status"], "up-to-date");
    assert_eq!(report["items"][0]["old_commit"], c1);
    assert_eq!(report["items"][0]["new_commit"], c1);

    assert!(
        fs::read_to_string(ws.join(".agents/skills/strict/SKILL.md"))
            .unwrap()
            .contains("STRICT_VERSION=1")
    );
}

#[test]
fn editable_flag_rejected_for_git_source() {
    let env = TestEnv::new();
    env.rlt().args(["create", "dev"]).assert().success();
    env.rlt()
        .args([
            "install",
            "acme/some-repo",
            "--editable",
            "--reality",
            "dev",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--editable"));
}
