mod common;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::fake_skillmd::{
    base64_encode, sha256_hex, FakeResponse, FakeSkillmdServer, RecordedRequest,
};
use common::{
    global_status, is_symlink, parse_toml_file, snapshot_tree, workspace_status, TestEnv,
};
use predicates::prelude::*;
use serde_json::{json, Value};

type Routes = Arc<Mutex<HashMap<String, FakeResponse>>>;

fn dynamic_server() -> (FakeSkillmdServer, Routes) {
    let routes: Routes = Arc::new(Mutex::new(HashMap::new()));
    let handler_routes = Arc::clone(&routes);
    let server = FakeSkillmdServer::start(move |request| {
        if request.method != "GET" {
            return FakeResponse::status_bytes(405, "method not allowed");
        }
        handler_routes
            .lock()
            .expect("lock routes")
            .get(&request.target)
            .cloned()
            .unwrap_or_else(FakeResponse::not_found)
    });
    (server, routes)
}

fn set_route(routes: &Routes, target: &str, response: FakeResponse) {
    routes
        .lock()
        .expect("lock routes")
        .insert(target.to_string(), response);
}

fn metadata_json(
    slug: &str,
    verified: bool,
    license: Option<&str>,
    flags: &[&str],
    verdict: Option<&str>,
    deps: &[&str],
) -> Value {
    let mut value = json!({
        "slug": slug,
        "verified": verified,
        "license": license,
        "source_repo": "https://github.com/acme/skills/tree/main/skills",
        "commit_sha": "0123456789abcdef0123456789abcdef01234567",
        "security_flags": flags,
        "deps": deps,
    });
    if let Some(verdict) = verdict {
        value["ai_audit_verdict"] = json!(verdict);
    }
    value
}

fn safe_metadata(slug: &str) -> Value {
    metadata_json(slug, true, Some("MIT"), &[], Some("pass"), &[])
}

fn skill_md_bytes(name: &str, description: &str, body: &str) -> Vec<u8> {
    format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n").into_bytes()
}

fn inline_entry(path: &str, bytes: &[u8]) -> Value {
    json!({
        "path": path,
        "content_base64": base64_encode(bytes),
        "storage": "r2",
    })
}

fn bundle_json(slug: &str, files: Vec<Value>) -> Value {
    json!({"slug": slug, "files": files})
}

fn register_skill(routes: &Routes, locator: &str, metadata: Value, bundle: Value) {
    let base = format!("/api/skills/{locator}");
    set_route(routes, &base, FakeResponse::json(metadata));
    set_route(
        routes,
        &format!("{base}/bundle?format=json"),
        FakeResponse::json(bundle),
    );
}

fn register_single(
    routes: &Routes,
    locator: &str,
    name: &str,
    description: &str,
    body: &str,
    metadata: Value,
) -> Vec<u8> {
    let skill_md = skill_md_bytes(name, description, body);
    register_skill(
        routes,
        locator,
        metadata,
        bundle_json(locator, vec![inline_entry("SKILL.md", &skill_md)]),
    );
    skill_md
}

fn setup_reality(env: &TestEnv) -> PathBuf {
    let ws = env.create_git_workspace("app");
    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();
    ws
}

fn provider_cmd<'a>(env: &'a TestEnv, base: &str, ws: &Path) -> assert_cmd::Command {
    let mut cmd = env.rlt();
    cmd.env("RLT_SKILLMD_API_BASE", base).current_dir(ws);
    cmd
}

fn run_update(env: &TestEnv, base: &str, ws: &Path, args: &[&str]) -> std::process::Output {
    let mut cmd = env.rlt();
    cmd.env("RLT_SKILLMD_API_BASE", base)
        .current_dir(ws)
        .args(args);
    cmd.output().expect("run rlt update")
}

fn assert_only_get_requests(requests: &[RecordedRequest]) {
    assert!(
        !requests.is_empty(),
        "expected the fake SkillMD server to receive requests"
    );
    for request in requests {
        assert_eq!(
            request.method, "GET",
            "provider must only issue GET requests, saw {} {}",
            request.method, request.target
        );
        assert_eq!(
            request.header("authorization"),
            None,
            "provider must not send authentication headers"
        );
    }
}

fn store_dir_for(env: &TestEnv, skill: &str, content_hash: &str) -> PathBuf {
    let hex = content_hash
        .strip_prefix("sha256:")
        .expect("sha256 content hash");
    env.data_home
        .join("reality/store/skills")
        .join(skill)
        .join(hex)
}

#[test]
fn update_provider_changed_content_updates_store_manifest_projections_packages_and_doctor() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work", "--global"])
        .assert()
        .success();
    let (server, routes) = dynamic_server();
    let base = server.base_url();

    let v1 = register_single(
        &routes,
        "acme/live",
        "live-skill",
        "Live v1",
        "# Live v1",
        safe_metadata("acme/live"),
    );
    let install = provider_cmd(&env, &base, &ws)
        .args(["install", "skillmd:acme/live"])
        .output()
        .expect("run rlt install");
    assert!(
        install.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );
    let manifest_v1 = parse_toml_file(&env.reality_manifest_path("work"));
    let hash_v1 = manifest_v1["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    let old_store_v1 = store_dir_for(&env, "live-skill", &hash_v1);
    assert_eq!(fs::read(old_store_v1.join("SKILL.md")).unwrap(), v1);

    let mut metadata_v2 = safe_metadata("acme/live");
    metadata_v2["license"] = json!("Apache-2.0");
    metadata_v2["commit_sha"] = json!("fedcba9876543210fedcba9876543210fedcba98");
    let v2 = register_single(
        &routes,
        "acme/live",
        "live-skill",
        "Live v2",
        "# Live v2",
        metadata_v2,
    );
    let requests_before_update = server.requests().len();

    let out = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(
        out.status.success(),
        "update failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("parse update json");
    assert_eq!(report["reality"], "work");
    assert_eq!(report["updated_count"], 1);
    assert_eq!(report["refreshed_workspaces"], 1);
    assert_eq!(report["refreshed_global"], true);
    let item = &report["items"][0];
    assert_eq!(item["name"], "live-skill");
    assert_eq!(item["status"], "updated");
    assert_eq!(item["provider"], "skillmd");
    assert_eq!(item["locator"], "acme/live");
    assert_eq!(item["old_content_hash"], hash_v1);
    let hash_v2 = item["new_content_hash"].as_str().unwrap().to_string();
    assert_ne!(hash_v2, hash_v1);
    assert_eq!(item["content_hash"], hash_v2);

    let manifest_v2 = parse_toml_file(&env.reality_manifest_path("work"));
    let entry = &manifest_v2["skills"][0];
    assert_eq!(entry["source"]["kind"].as_str(), Some("provider"));
    assert_eq!(entry["source"]["provider"].as_str(), Some("skillmd"));
    assert_eq!(entry["source"]["locator"].as_str(), Some("acme/live"));
    assert_eq!(
        entry["source"]["content_hash"].as_str(),
        Some(hash_v2.as_str())
    );
    assert_eq!(entry["source"]["license"].as_str(), Some("Apache-2.0"));
    assert_eq!(
        entry["source"]["commit_sha"].as_str(),
        Some("fedcba9876543210fedcba9876543210fedcba98")
    );
    assert_eq!(entry["description"].as_str(), Some("Live v2"));
    let new_store_v2 = store_dir_for(&env, "live-skill", &hash_v2);
    assert_eq!(
        entry["resolved_path"].as_str(),
        Some(new_store_v2.display().to_string()).as_deref()
    );
    assert_eq!(fs::read(new_store_v2.join("SKILL.md")).unwrap(), v2);
    assert!(
        old_store_v1.is_dir(),
        "old immutable store entry may remain after update"
    );

    // Projections in both workspace and global scope follow the new immutable store path.
    for root in [ws.clone(), env.home.clone()] {
        let link = root.join(".agents/skills/live-skill");
        let claude = root.join(".claude/skills/live-skill");
        assert!(is_symlink(&link));
        assert!(is_symlink(&claude));
        assert_eq!(fs::read_link(&link).unwrap(), new_store_v2);
        assert_eq!(fs::read(link.join("SKILL.md")).unwrap(), v2);
    }
    assert_eq!(workspace_status(&env, &ws)["reality"], "work");
    assert_eq!(global_status(&env)["reality"], "work");

    // Packages human + JSON reflect the updated provenance and content hash.
    env.rlt()
        .current_dir(&ws)
        .args(["packages", "--json"])
        .assert()
        .success()
        .stdout(predicate::str::contains(hash_v2.as_str()))
        .stdout(predicate::str::contains("Apache-2.0"));
    env.rlt()
        .current_dir(&ws)
        .args(["packages"])
        .assert()
        .success()
        .stdout(predicate::str::contains(hash_v2.as_str()))
        .stdout(predicate::str::contains("license: Apache-2.0"));
    env.rlt()
        .current_dir(&ws)
        .args(["doctor"])
        .assert()
        .success();

    // Only read-only GET requests were sent during update; no telemetry POST.
    let update_requests = &server.requests()[requests_before_update..];
    assert_eq!(update_requests.len(), 2);
    assert_only_get_requests(update_requests);
    let targets: Vec<&str> = update_requests.iter().map(|r| r.target.as_str()).collect();
    assert_eq!(
        targets,
        vec![
            "/api/skills/acme/live",
            "/api/skills/acme/live/bundle?format=json",
        ]
    );
    assert_only_get_requests(&server.requests());

    // Offline operations work after the provider server is shut down.
    drop(server);
    env.rlt().current_dir(&ws).args(["off"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();
    assert!(is_symlink(&ws.join(".agents/skills/live-skill")));
}

#[test]
fn update_provider_unchanged_content_is_up_to_date_noop_and_refreshes_metadata_only() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work", "--global"])
        .assert()
        .success();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    let stable_md = register_single(
        &routes,
        "acme/stable",
        "stable-skill",
        "Stable provider skill",
        "# Stable",
        safe_metadata("acme/stable"),
    );
    let install = provider_cmd(&env, &base, &ws)
        .args(["install", "skillmd:acme/stable"])
        .output()
        .expect("run rlt install");
    assert!(
        install.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );
    let manifest_path = env.reality_manifest_path("work");
    let manifest_before = fs::read(&manifest_path).unwrap();
    let hash_v1 = parse_toml_file(&manifest_path)["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    let store_before = snapshot_tree(&env.data_home.join("reality/store"));
    let bindings_before = fs::read(env.data_home.join("reality/bindings.toml")).unwrap_or_default();
    let ws_before = snapshot_tree(&ws);
    let global_before = snapshot_tree(&env.home);

    let requests_before = server.requests().len();
    let out = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(
        out.status.success(),
        "unchanged update failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("parse update json");
    assert_eq!(report["updated_count"], 0);
    assert_eq!(report["refreshed_workspaces"], 0);
    assert_eq!(report["refreshed_global"], false);
    let item = &report["items"][0];
    assert_eq!(item["name"], "stable-skill");
    assert_eq!(item["status"], "up-to-date");
    assert_eq!(item["content_hash"], hash_v1);
    assert_eq!(item["old_content_hash"], hash_v1);
    assert_eq!(item["new_content_hash"], hash_v1);

    // No store, manifest, binding, or projection mutation on unchanged content.
    assert_eq!(
        snapshot_tree(&env.data_home.join("reality/store")),
        store_before
    );
    assert_eq!(fs::read(&manifest_path).unwrap(), manifest_before);
    assert_eq!(
        fs::read(env.data_home.join("reality/bindings.toml")).unwrap_or_default(),
        bindings_before
    );
    assert_eq!(snapshot_tree(&ws), ws_before);
    assert_eq!(snapshot_tree(&env.home), global_before);
    let update_requests = &server.requests()[requests_before..];
    assert_eq!(update_requests.len(), 2);
    assert_only_get_requests(update_requests);

    // Human output reports up-to-date and displays provider metadata.
    let human = run_update(&env, &base, &ws, &["update"]);
    assert!(
        human.status.success(),
        "human update failed: {}",
        String::from_utf8_lossy(&human.stderr)
    );
    let stdout = String::from_utf8_lossy(&human.stdout);
    for expected in [
        "provider: skillmd",
        "locator: acme/stable",
        "content_hash:",
        hash_v1.as_str(),
        "stable-skill  up to date",
    ] {
        assert!(
            stdout.contains(expected),
            "human update output missing '{expected}':\n{stdout}"
        );
    }
    assert_eq!(fs::read(&manifest_path).unwrap(), manifest_before);
    assert_eq!(
        snapshot_tree(&env.data_home.join("reality/store")),
        store_before
    );

    // Metadata-only changes refresh the persisted provenance snapshot without storing or
    // re-projecting changed content.
    let mut metadata_v2 = safe_metadata("acme/stable");
    metadata_v2["license"] = json!("BSD-3-Clause");
    metadata_v2["commit_sha"] = json!("1111111111111111111111111111111111111111");
    metadata_v2["verified"] = json!(false);
    register_skill(
        &routes,
        "acme/stable",
        metadata_v2,
        bundle_json("acme/stable", vec![inline_entry("SKILL.md", &stable_md)]),
    );
    let out = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(
        out.status.success(),
        "metadata update failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("parse update json");
    assert_eq!(report["updated_count"], 0);
    assert_eq!(report["items"][0]["status"], "up-to-date");
    assert_eq!(report["items"][0]["content_hash"], hash_v1);
    assert_eq!(report["refreshed_workspaces"], 0);
    assert_eq!(report["refreshed_global"], false);
    let manifest_after = parse_toml_file(&manifest_path);
    let source = &manifest_after["skills"][0]["source"];
    assert_eq!(source["content_hash"].as_str(), Some(hash_v1.as_str()));
    assert_eq!(source["license"].as_str(), Some("BSD-3-Clause"));
    assert_eq!(
        source["commit_sha"].as_str(),
        Some("1111111111111111111111111111111111111111")
    );
    assert_eq!(source["verified"].as_bool(), Some(false));
    assert_eq!(
        snapshot_tree(&env.data_home.join("reality/store")),
        store_before,
        "metadata-only update must not add store entries"
    );
    assert_eq!(snapshot_tree(&ws), ws_before);
    assert_eq!(
        fs::read(env.data_home.join("reality/bindings.toml")).unwrap_or_default(),
        bindings_before
    );
}

#[test]
fn update_provider_risky_package_requires_allow_untrusted_and_never_prompts() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/risky-update",
        "risky-update",
        "Safe v1",
        "# Safe v1",
        safe_metadata("acme/risky-update"),
    );
    let install = provider_cmd(&env, &base, &ws)
        .args(["install", "skillmd:acme/risky-update"])
        .output()
        .expect("run rlt install");
    assert!(
        install.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );
    let manifest_path = env.reality_manifest_path("work");
    let store_before = snapshot_tree(&env.data_home.join("reality/store"));
    let realities_before = snapshot_tree(&env.data_home.join("reality/realities"));
    let bindings_before = fs::read(env.data_home.join("reality/bindings.toml")).unwrap_or_default();
    let ws_before = snapshot_tree(&ws);

    let risky_metadata = metadata_json(
        "acme/risky-update",
        false,
        Some("Apache-2.0"),
        &["executes_scripts", "network_calls"],
        Some("caution"),
        &[],
    );
    let v2 = register_single(
        &routes,
        "acme/risky-update",
        "risky-update",
        "Risky v2",
        "# Risky v2",
        risky_metadata,
    );

    // Updates are non-interactive and fail before mutation without --allow-untrusted.
    let failed = run_update(&env, &base, &ws, &["update"]);
    assert!(!failed.status.success(), "risky update should fail");
    let stderr = String::from_utf8_lossy(&failed.stderr);
    for needle in [
        "--allow-untrusted",
        "risky",
        "executes_scripts",
        "network_calls",
        "caution",
    ] {
        assert!(
            stderr.contains(needle),
            "risky update stderr missing '{needle}':\n{stderr}"
        );
    }
    let stdout = String::from_utf8_lossy(&failed.stdout);
    for expected in [
        "provider: skillmd",
        "locator: acme/risky-update",
        "verified: false",
        "license: Apache-2.0",
        "ai_audit_verdict: caution",
        "executes_scripts",
        "network_calls",
    ] {
        assert!(
            stdout.contains(expected),
            "risky update metadata summary missing '{expected}':\n{stdout}"
        );
    }
    assert_eq!(
        snapshot_tree(&env.data_home.join("reality/store")),
        store_before
    );
    assert_eq!(
        snapshot_tree(&env.data_home.join("reality/realities")),
        realities_before
    );
    assert_eq!(
        fs::read(env.data_home.join("reality/bindings.toml")).unwrap_or_default(),
        bindings_before
    );
    assert_eq!(snapshot_tree(&ws), ws_before);

    // Explicit --allow-untrusted commits the risky update.
    let ok = run_update(&env, &base, &ws, &["update", "--allow-untrusted", "--json"]);
    assert!(
        ok.status.success(),
        "risky update with --allow-untrusted failed: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let report: Value = serde_json::from_slice(&ok.stdout).expect("parse update json");
    assert_eq!(report["updated_count"], 1);
    assert_eq!(report["items"][0]["status"], "updated");
    let manifest = parse_toml_file(&manifest_path);
    let source = &manifest["skills"][0]["source"];
    assert_eq!(source["license"].as_str(), Some("Apache-2.0"));
    assert_eq!(source["ai_audit_verdict"].as_str(), Some("caution"));
    assert_eq!(source["verified"].as_bool(), Some(false));
    let flags: Vec<&str> = source["security_flags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert_eq!(flags, vec!["executes_scripts", "network_calls"]);
    assert_eq!(
        fs::read(ws.join(".agents/skills/risky-update/SKILL.md")).unwrap(),
        v2
    );
    env.rlt()
        .current_dir(&ws)
        .args(["packages", "--json"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "\"ai_audit_verdict\": \"caution\"",
        ))
        .stdout(predicate::str::contains("executes_scripts"));
    assert_only_get_requests(&server.requests());

    // A later newly resolved safe package no longer requires the flag.
    let safe_v3 = register_single(
        &routes,
        "acme/risky-update",
        "risky-update",
        "Safe v3",
        "# Safe v3",
        safe_metadata("acme/risky-update"),
    );
    let ok = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(
        ok.status.success(),
        "safe update after risky install should not require flag: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let report: Value = serde_json::from_slice(&ok.stdout).expect("parse update json");
    assert_eq!(report["updated_count"], 1);
    assert_eq!(
        fs::read(ws.join(".agents/skills/risky-update/SKILL.md")).unwrap(),
        safe_v3
    );
}

struct RollbackSnapshot {
    store: std::collections::BTreeMap<PathBuf, Vec<u8>>,
    realities: std::collections::BTreeMap<PathBuf, Vec<u8>>,
    bindings: Vec<u8>,
    ws: std::collections::BTreeMap<PathBuf, Vec<u8>>,
    home: std::collections::BTreeMap<PathBuf, Vec<u8>>,
}

impl RollbackSnapshot {
    fn capture(env: &TestEnv, ws: &Path) -> Self {
        Self {
            store: snapshot_tree(&env.data_home.join("reality/store")),
            realities: snapshot_tree(&env.data_home.join("reality/realities")),
            bindings: fs::read(env.data_home.join("reality/bindings.toml")).unwrap_or_default(),
            ws: snapshot_tree(ws),
            home: snapshot_tree(&env.home),
        }
    }

    fn assert_unchanged(&self, env: &TestEnv, ws: &Path, label: &str) {
        assert_eq!(
            snapshot_tree(&env.data_home.join("reality/store")),
            self.store,
            "{label}: store changed"
        );
        assert_eq!(
            snapshot_tree(&env.data_home.join("reality/realities")),
            self.realities,
            "{label}: reality manifest changed"
        );
        assert_eq!(
            fs::read(env.data_home.join("reality/bindings.toml")).unwrap_or_default(),
            self.bindings,
            "{label}: bindings changed"
        );
        assert_eq!(snapshot_tree(ws), self.ws, "{label}: workspace changed");
        assert_eq!(
            snapshot_tree(&env.home),
            self.home,
            "{label}: global projection changed"
        );
    }
}

#[test]
fn update_provider_failures_roll_back_store_manifest_bindings_and_projections() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work", "--global"])
        .assert()
        .success();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/rollback",
        "rollback-skill",
        "Rollback v1",
        "# Rollback v1",
        safe_metadata("acme/rollback"),
    );
    let install = provider_cmd(&env, &base, &ws)
        .args(["install", "skillmd:acme/rollback"])
        .output()
        .expect("run rlt install");
    assert!(
        install.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );
    let state = RollbackSnapshot::capture(&env, &ws);

    let assert_failure = |args: &[&str], needles: &[&str], label: &str| {
        let out = run_update(&env, &base, &ws, args);
        assert!(!out.status.success(), "{label}: update should fail");
        let stderr = String::from_utf8_lossy(&out.stderr);
        for needle in needles {
            assert!(
                stderr.contains(needle),
                "{label}: stderr missing '{needle}':\n{stderr}"
            );
        }
        state.assert_unchanged(&env, &ws, label);
    };

    // Metadata fetch 404.
    routes
        .lock()
        .expect("lock routes")
        .remove("/api/skills/acme/rollback");
    assert_failure(&["update", "--json"], &["404", "metadata"], "metadata-404");

    // Bundle HTTP 500.
    register_skill(
        &routes,
        "acme/rollback",
        safe_metadata("acme/rollback"),
        bundle_json("acme/rollback", vec![]),
    );
    set_route(
        &routes,
        "/api/skills/acme/rollback/bundle?format=json",
        FakeResponse::status_bytes(500, "server error"),
    );
    assert_failure(&["update", "--json"], &["HTTP 500", "bundle"], "bundle-500");

    // Package validation failure (missing required SKILL.md description).
    let bad_md = b"---\nname: rollback-skill\n---\n\n# Missing description\n".to_vec();
    register_skill(
        &routes,
        "acme/rollback",
        safe_metadata("acme/rollback"),
        bundle_json("acme/rollback", vec![inline_entry("SKILL.md", &bad_md)]),
    );
    assert_failure(
        &["update", "--json"],
        &["description", "SKILL.md"],
        "validation",
    );

    // Unsafe path traversal failure.
    let good_v2 = skill_md_bytes("rollback-skill", "Rollback v2", "# Rollback v2");
    register_skill(
        &routes,
        "acme/rollback",
        safe_metadata("acme/rollback"),
        bundle_json(
            "acme/rollback",
            vec![
                inline_entry("SKILL.md", &good_v2),
                inline_entry("../escape.txt", b"evil"),
            ],
        ),
    );
    assert_failure(&["update", "--json"], &["unsafe path"], "traversal");

    // Per-file sha256 integrity mismatch.
    register_skill(
        &routes,
        "acme/rollback",
        safe_metadata("acme/rollback"),
        bundle_json(
            "acme/rollback",
            vec![json!({
                "path": "SKILL.md",
                "content_base64": base64_encode(&good_v2),
                "sha256": sha256_hex(b"different content"),
                "size_bytes": good_v2.len(),
            })],
        ),
    );
    assert_failure(
        &["update", "--json"],
        &["sha256 mismatch", "SKILL.md"],
        "integrity",
    );

    // Risky resolved package without consent.
    register_single(
        &routes,
        "acme/rollback",
        "rollback-skill",
        "Rollback risky v2",
        "# Rollback risky v2",
        metadata_json(
            "acme/rollback",
            true,
            Some("MIT"),
            &["reads_secrets"],
            Some("pass"),
            &[],
        ),
    );
    assert_failure(
        &["update", "--json"],
        &["risky", "--allow-untrusted", "reads_secrets"],
        "consent",
    );

    // Resolved package name mismatch refuses silent rename.
    register_single(
        &routes,
        "acme/rollback",
        "renamed-skill",
        "Renamed package",
        "# Renamed",
        safe_metadata("acme/rollback"),
    );
    assert_failure(
        &["update", "--json"],
        &["does not match", "refusing to rename", "renamed-skill"],
        "name-mismatch",
    );

    assert_only_get_requests(&server.requests());

    // A subsequent valid update succeeds and leaves the prior state behind.
    let v2 = register_single(
        &routes,
        "acme/rollback",
        "rollback-skill",
        "Rollback v2",
        "# Rollback v2",
        safe_metadata("acme/rollback"),
    );
    let ok = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(
        ok.status.success(),
        "valid recovery update failed: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(
        fs::read(ws.join(".agents/skills/rollback-skill/SKILL.md")).unwrap(),
        v2
    );
    env.rlt()
        .current_dir(&ws)
        .args(["doctor"])
        .assert()
        .success();
}

#[test]
fn update_provider_displays_metadata_summary_and_dependency_warning() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/deps-update",
        "deps-update",
        "Deps v1",
        "# Deps v1",
        safe_metadata("acme/deps-update"),
    );
    let install = provider_cmd(&env, &base, &ws)
        .args(["install", "skillmd:acme/deps-update"])
        .output()
        .expect("run rlt install");
    assert!(
        install.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );

    let deps_metadata = metadata_json(
        "acme/deps-update",
        true,
        Some("MIT"),
        &[],
        Some("pass"),
        &["acme/dependency-skill"],
    );
    let v2 = register_single(
        &routes,
        "acme/deps-update",
        "deps-update",
        "Deps v2",
        "# Deps v2",
        deps_metadata,
    );
    let out = run_update(&env, &base, &ws, &["update"]);
    assert!(
        out.status.success(),
        "update failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    for expected in [
        "provider: skillmd",
        "locator: acme/deps-update",
        "verified: true",
        "license: MIT",
        "ai_audit_verdict: pass",
        "deps-update  updated",
    ] {
        assert!(
            stdout.contains(expected),
            "update output missing '{expected}':\n{stdout}"
        );
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("acme/dependency-skill") && stderr.contains("does not install"),
        "dependency warning missing from update stderr:\n{stderr}"
    );
    let manifest = parse_toml_file(&env.reality_manifest_path("work"));
    let dependencies: Vec<&str> = manifest["skills"][0]["source"]["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert_eq!(dependencies, vec!["acme/dependency-skill"]);
    assert_eq!(
        fs::read(ws.join(".agents/skills/deps-update/SKILL.md")).unwrap(),
        v2
    );
    assert_only_get_requests(&server.requests());
}

fn provider_manifest_with_descriptions(
    name: &str,
    entries: &[(&str, &str, Option<&str>)],
) -> String {
    let mut body = format!("name = \"{name}\"\n");
    for (skill_name, locator, description) in entries {
        body.push_str(&format!(
            "\n[[skills]]\nname = \"{skill_name}\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"{locator}\"\n"
        ));
        if let Some(description) = description {
            body.push_str(&format!("description = \"{description}\"\n"));
        }
    }
    body
}

#[test]
fn update_provider_filters_all_skill_multiple_realities_and_preserves_description_override() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("app");
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    let alpha_v1 = register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha v1",
        "# Alpha v1",
        safe_metadata("acme/alpha"),
    );
    register_single(
        &routes,
        "acme/beta",
        "beta",
        "Beta v1",
        "# Beta v1",
        safe_metadata("acme/beta"),
    );

    let project = env.workspaces_root.join("provider-manifest");
    fs::create_dir_all(&project).unwrap();
    let manifest_file = project.join("reality.toml");
    common::write_manifest(
        &manifest_file,
        &provider_manifest_with_descriptions(
            "work",
            &[
                ("alpha", "acme/alpha", Some("Custom Alpha Description")),
                ("beta", "acme/beta", None),
            ],
        ),
    );
    let create = provider_cmd(&env, &base, &ws)
        .args([
            "create",
            "--from-file",
            manifest_file.to_str().unwrap(),
            "--shift",
        ])
        .output()
        .expect("run rlt create");
    assert!(
        create.status.success(),
        "create failed: {}",
        String::from_utf8_lossy(&create.stderr)
    );
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work", "--global"])
        .assert()
        .success();
    let runtime = parse_toml_file(&env.reality_manifest_path("work"));
    assert_eq!(
        runtime["skills"][0]["description"].as_str(),
        Some("Custom Alpha Description")
    );

    // A second Reality with the same skill name must remain untouched by work updates.
    let other_ws = env.create_git_workspace("other-app");
    env.rlt().args(["create", "other"]).assert().success();
    let other_install = provider_cmd(&env, &base, &other_ws)
        .args([
            "install",
            "skillmd:acme/alpha",
            "--reality",
            "other",
            "--json",
        ])
        .output()
        .expect("run install into other");
    assert!(
        other_install.status.success(),
        "other install failed: {}",
        String::from_utf8_lossy(&other_install.stderr)
    );
    env.rlt()
        .current_dir(&other_ws)
        .args(["shift", "other"])
        .assert()
        .success();
    let other_manifest_before = fs::read(env.reality_manifest_path("other")).unwrap();
    let other_ws_before = snapshot_tree(&other_ws);
    assert_eq!(
        fs::read(other_ws.join(".agents/skills/alpha/SKILL.md")).unwrap(),
        alpha_v1
    );

    let alpha_v2 = register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha v2",
        "# Alpha v2",
        safe_metadata("acme/alpha"),
    );
    let beta_v2 = register_single(
        &routes,
        "acme/beta",
        "beta",
        "Beta v2",
        "# Beta v2",
        safe_metadata("acme/beta"),
    );
    let out = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(
        out.status.success(),
        "all-skill update failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("parse update json");
    assert_eq!(report["updated_count"], 2);
    assert_eq!(report["items"].as_array().unwrap().len(), 2);
    let names: Vec<&str> = report["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["alpha", "beta"]);

    let manifest = parse_toml_file(&env.reality_manifest_path("work"));
    let alpha_entry = &manifest["skills"][0];
    assert_eq!(
        alpha_entry["description"].as_str(),
        Some("Custom Alpha Description"),
        "explicit description override must be preserved across provider update"
    );
    assert_eq!(
        manifest["skills"][1]["description"].as_str(),
        Some("Beta v2")
    );
    assert_eq!(
        fs::read(ws.join(".agents/skills/alpha/SKILL.md")).unwrap(),
        alpha_v2
    );
    assert_eq!(
        fs::read(ws.join(".agents/skills/beta/SKILL.md")).unwrap(),
        beta_v2
    );
    assert_eq!(
        fs::read(env.home.join(".agents/skills/alpha/SKILL.md")).unwrap(),
        alpha_v2
    );
    assert_eq!(
        fs::read(env.home.join(".agents/skills/beta/SKILL.md")).unwrap(),
        beta_v2
    );
    assert_eq!(
        fs::read(env.reality_manifest_path("other")).unwrap(),
        other_manifest_before,
        "other Realities must remain untouched"
    );
    assert_eq!(snapshot_tree(&other_ws), other_ws_before);

    // Explicit single-skill target updates only that skill.
    let alpha_v3 = register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha v3",
        "# Alpha v3",
        safe_metadata("acme/alpha"),
    );
    let beta_v3 = register_single(
        &routes,
        "acme/beta",
        "beta",
        "Beta v3",
        "# Beta v3",
        safe_metadata("acme/beta"),
    );
    let out = run_update(&env, &base, &ws, &["update", "alpha", "--json"]);
    assert!(
        out.status.success(),
        "filtered update failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("parse update json");
    assert_eq!(report["updated_count"], 1);
    assert_eq!(report["items"].as_array().unwrap().len(), 1);
    assert_eq!(report["items"][0]["name"], "alpha");
    assert_eq!(report["items"][0]["status"], "updated");
    assert_eq!(
        fs::read(ws.join(".agents/skills/alpha/SKILL.md")).unwrap(),
        alpha_v3
    );
    assert_eq!(
        fs::read(ws.join(".agents/skills/beta/SKILL.md")).unwrap(),
        beta_v2,
        "explicit skill filter must not update other provider skills"
    );
    let manifest = parse_toml_file(&env.reality_manifest_path("work"));
    assert_eq!(
        manifest["skills"][0]["description"].as_str(),
        Some("Custom Alpha Description")
    );
    assert_eq!(
        manifest["skills"][1]["description"].as_str(),
        Some("Beta v2")
    );

    // Subsequent all-skill update reports alpha up-to-date and updates beta.
    let out = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(
        out.status.success(),
        "second all-skill update failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("parse update json");
    assert_eq!(report["updated_count"], 1);
    let items = report["items"].as_array().unwrap();
    let alpha_item = items.iter().find(|i| i["name"] == "alpha").unwrap();
    let beta_item = items.iter().find(|i| i["name"] == "beta").unwrap();
    assert_eq!(alpha_item["status"], "up-to-date");
    assert_eq!(beta_item["status"], "updated");
    assert_eq!(
        fs::read(ws.join(".agents/skills/beta/SKILL.md")).unwrap(),
        beta_v3
    );
    assert_eq!(
        fs::read(env.reality_manifest_path("other")).unwrap(),
        other_manifest_before
    );

    // Local/editable skills remain non-updatable when explicitly targeted.
    let editable_dir = env.workspaces_root.join("local-editable");
    common::write_skill(&editable_dir, "local-editable", "Local", "# Local");
    env.rlt()
        .current_dir(&ws)
        .args([
            "install",
            editable_dir.to_str().unwrap(),
            "--reality",
            "other",
        ])
        .assert()
        .success();
    let failed = run_update(
        &env,
        &base,
        &ws,
        &["update", "local-editable", "--reality", "other"],
    );
    assert!(!failed.status.success());
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(
        stderr.contains("not a Git-backed or Skill Provider skill"),
        "stderr:\n{stderr}"
    );
    assert_only_get_requests(&server.requests());
}

#[test]
fn update_global_scope_targets_global_current_reality() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("unbound-ws");
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/global-skill",
        "global-skill",
        "Global v1",
        "# Global v1",
        safe_metadata("acme/global-skill"),
    );
    env.rlt().args(["create", "work"]).assert().success();
    env.rlt().args(["create", "global-work"]).assert().success();
    env.rlt()
        .args(["shift", "global-work", "--global"])
        .assert()
        .success();
    let install = provider_cmd(&env, &base, &ws)
        .args(["install", "skillmd:acme/global-skill", "--global"])
        .output()
        .expect("run global install");
    assert!(
        install.status.success(),
        "global install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );
    assert!(is_symlink(&env.home.join(".agents/skills/global-skill")));
    assert!(!is_symlink(&ws.join(".agents/skills/global-skill")));

    let v2 = register_single(
        &routes,
        "acme/global-skill",
        "global-skill",
        "Global v2",
        "# Global v2",
        safe_metadata("acme/global-skill"),
    );
    let out = run_update(&env, &base, &ws, &["update", "--global", "--json"]);
    assert!(
        out.status.success(),
        "global update failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("parse update json");
    assert_eq!(report["reality"], "global-work");
    assert_eq!(report["updated_count"], 1);
    assert_eq!(report["refreshed_global"], true);
    assert_eq!(report["refreshed_workspaces"], 0);
    assert_eq!(
        fs::read(env.home.join(".agents/skills/global-skill/SKILL.md")).unwrap(),
        v2
    );
    let work_manifest = parse_toml_file(&env.reality_manifest_path("work"));
    assert_eq!(work_manifest["skills"].as_array().map(Vec::len), Some(0));
    assert!(!ws.join(".agents").exists());
}

#[test]
fn update_rejects_unknown_provider_and_invalid_locator_without_requests_or_mutation() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/tamper",
        "tamper",
        "Tamper v1",
        "# Tamper v1",
        safe_metadata("acme/tamper"),
    );
    let install = provider_cmd(&env, &base, &ws)
        .args(["install", "skillmd:acme/tamper"])
        .output()
        .expect("run rlt install");
    assert!(
        install.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );
    let manifest_path = env.reality_manifest_path("work");
    let valid_manifest = fs::read_to_string(&manifest_path).unwrap();
    let requests_before = server.requests().len();

    // Unknown provider id in the runtime manifest.
    let unknown = valid_manifest.replace("provider = \"skillmd\"", "provider = \"other\"");
    assert_ne!(unknown, valid_manifest);
    fs::write(&manifest_path, unknown).unwrap();
    let state = RollbackSnapshot::capture(&env, &ws);
    let out = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unknown Skill Provider"),
        "stderr:\n{stderr}"
    );
    assert!(stderr.contains("skillmd"), "stderr:\n{stderr}");
    assert_eq!(server.requests().len(), requests_before);
    state.assert_unchanged(&env, &ws, "unknown-provider");

    // Invalid locator in the runtime manifest.
    let invalid =
        valid_manifest.replace("locator = \"acme/tamper\"", "locator = \"acme/bad/extra\"");
    assert_ne!(invalid, valid_manifest);
    fs::write(&manifest_path, invalid).unwrap();
    let state = RollbackSnapshot::capture(&env, &ws);
    let out = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("invalid Skill Provider locator"),
        "stderr:\n{stderr}"
    );
    assert_eq!(server.requests().len(), requests_before);
    state.assert_unchanged(&env, &ws, "invalid-locator");

    // Restore valid manifest and confirm update help documents --allow-untrusted and update scope.
    fs::write(&manifest_path, valid_manifest).unwrap();
    let help = env.rlt().args(["update", "--help"]).assert().success();
    let help_text = String::from_utf8_lossy(&help.get_output().stdout).to_string();
    for needle in [
        "--allow-untrusted",
        "Skill Provider",
        "--reality",
        "--global",
        "Global Scope",
        "Current Reality",
    ] {
        assert!(
            help_text.contains(needle),
            "update help missing '{needle}':\n{help_text}"
        );
    }
}

#[test]
fn update_all_skill_resolves_providers_before_mutating_when_a_later_provider_fails() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/second",
        "second",
        "Second v1",
        "# Second v1",
        safe_metadata("acme/second"),
    );
    register_single(
        &routes,
        "acme/first",
        "first",
        "First v1",
        "# First v1",
        safe_metadata("acme/first"),
    );
    for locator in ["skillmd:acme/first", "skillmd:acme/second"] {
        let out = provider_cmd(&env, &base, &ws)
            .args(["install", locator])
            .output()
            .expect("run install");
        assert!(
            out.status.success(),
            "install {locator} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let state = RollbackSnapshot::capture(&env, &ws);

    // First provider resolves changed content; second fails metadata fetch. Because all
    // provider resolution precedes mutation, neither store nor manifest/projection changes.
    let first_v2 = register_single(
        &routes,
        "acme/first",
        "first",
        "First v2",
        "# First v2",
        safe_metadata("acme/first"),
    );
    routes
        .lock()
        .expect("lock routes")
        .remove("/api/skills/acme/second");
    let failed = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(!failed.status.success());
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(
        stderr.contains("second") && stderr.contains("404"),
        "stderr:\n{stderr}"
    );
    state.assert_unchanged(&env, &ws, "multi-provider-atomic-failure");

    // Restoring the second provider and updating both succeeds.
    let second_v2 = register_single(
        &routes,
        "acme/second",
        "second",
        "Second v2",
        "# Second v2",
        safe_metadata("acme/second"),
    );
    let ok = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(
        ok.status.success(),
        "multi update failed: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let report: Value = serde_json::from_slice(&ok.stdout).expect("parse update json");
    assert_eq!(report["updated_count"], 2);
    assert_eq!(
        fs::read(ws.join(".agents/skills/first/SKILL.md")).unwrap(),
        first_v2
    );
    assert_eq!(
        fs::read(ws.join(".agents/skills/second/SKILL.md")).unwrap(),
        second_v2
    );
}

#[test]
fn update_all_skill_updates_mixed_git_and_provider_sources_together() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let base = server.base_url();

    let remotes = env.workspaces_root.join("_remotes");
    let repo_dir = remotes.join("acme").join("git-live");
    common::init_git_repo(&env, &repo_dir);
    common::write_git_skill(&repo_dir, "", "git-live", "Git v1", "GIT_VERSION=1");
    let c1 = common::commit_all(&env, &repo_dir, "v1");
    let git_base = format!("file://{}", remotes.display());
    let git_install = env
        .rlt()
        .current_dir(&ws)
        .env("RLT_GIT_BASE_URL", &git_base)
        .args(["install", "acme/git-live", "--json"])
        .output()
        .expect("install git skill");
    assert!(
        git_install.status.success(),
        "git install failed: {}",
        String::from_utf8_lossy(&git_install.stderr)
    );

    register_single(
        &routes,
        "acme/provider-live",
        "provider-live",
        "Provider v1",
        "# Provider v1",
        safe_metadata("acme/provider-live"),
    );
    let provider_install = provider_cmd(&env, &base, &ws)
        .args(["install", "skillmd:acme/provider-live", "--json"])
        .output()
        .expect("install provider skill");
    assert!(
        provider_install.status.success(),
        "provider install failed: {}",
        String::from_utf8_lossy(&provider_install.stderr)
    );

    common::write_git_skill(&repo_dir, "", "git-live", "Git v2", "GIT_VERSION=2");
    let c2 = common::commit_all(&env, &repo_dir, "v2");
    assert_ne!(c1, c2);
    let provider_v2 = register_single(
        &routes,
        "acme/provider-live",
        "provider-live",
        "Provider v2",
        "# Provider v2",
        safe_metadata("acme/provider-live"),
    );

    let out = env
        .rlt()
        .current_dir(&ws)
        .env("RLT_GIT_BASE_URL", &git_base)
        .env("RLT_SKILLMD_API_BASE", &base)
        .args(["update", "--json"])
        .output()
        .expect("run mixed update");
    assert!(
        out.status.success(),
        "mixed update failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("parse update json");
    assert_eq!(report["updated_count"], 2);
    let items = report["items"].as_array().unwrap();
    let git_item = items.iter().find(|i| i["name"] == "git-live").unwrap();
    let provider_item = items.iter().find(|i| i["name"] == "provider-live").unwrap();
    assert_eq!(git_item["status"], "updated");
    assert_eq!(git_item["old_commit"], c1);
    assert_eq!(git_item["new_commit"], c2);
    assert_eq!(provider_item["status"], "updated");
    assert_eq!(provider_item["provider"], "skillmd");
    assert!(
        fs::read_to_string(ws.join(".agents/skills/git-live/SKILL.md"))
            .unwrap()
            .contains("GIT_VERSION=2")
    );
    assert_eq!(
        fs::read(ws.join(".agents/skills/provider-live/SKILL.md")).unwrap(),
        provider_v2
    );
    assert_only_get_requests(&server.requests());
}

#[test]
fn update_rejects_duplicate_skill_names_before_network_or_mutation() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/dup",
        "dup",
        "Dup v1",
        "# Dup v1",
        safe_metadata("acme/dup"),
    );
    let install = provider_cmd(&env, &base, &ws)
        .args(["install", "skillmd:acme/dup"])
        .output()
        .expect("run install");
    assert!(
        install.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );
    let manifest_path = env.reality_manifest_path("work");
    let valid = fs::read_to_string(&manifest_path).unwrap();
    let skill_section = valid
        .find("[[skills]]")
        .map(|idx| &valid[idx..])
        .expect("runtime manifest should contain a [[skills]] section");
    fs::write(&manifest_path, format!("{valid}\n{skill_section}")).unwrap();
    let requests_before = server.requests().len();
    let state = RollbackSnapshot::capture(&env, &ws);
    let out = run_update(&env, &base, &ws, &["update", "--json"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("duplicate skill name") && stderr.contains("dup"),
        "stderr:\n{stderr}"
    );
    assert_eq!(server.requests().len(), requests_before);
    state.assert_unchanged(&env, &ws, "duplicate");
}
