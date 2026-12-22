mod common;

use std::fs;

use common::{
    commit_all, init_git_repo, is_symlink, parse_json, parse_toml_file, snapshot_tree,
    write_git_skill, write_rule, write_skill, TestEnv,
};
use predicates::prelude::*;
use serde_json::Value;

fn make_git_source(env: &TestEnv, name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let remotes = env.workspaces_root.join("_remotes");
    let repo = remotes.join("acme").join(name);
    init_git_repo(env, &repo);
    (remotes, repo)
}

#[test]
fn shift_auto_refreshes_shared_git_source_across_realities_atomically() {
    let env = TestEnv::new();
    let (remotes, repo) = make_git_source(&env, "shared-git");
    write_git_skill(&repo, "skills/demo", "demo-skill", "Demo v1", "VERSION=1");
    let c1 = commit_all(&env, &repo, "v1");
    let base_url = format!("file://{}", remotes.display());

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    let ws_alpha = env.create_git_workspace("ws-alpha");
    let ws_beta = env.create_git_workspace("ws-beta");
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

    // Manual editable content that refresh must never touch.
    let manual_rule = write_rule(&env.home.join("manual-rule.md"), "# Manual Rule\n");
    env.rlt()
        .args(["rule", "add"])
        .arg(&manual_rule)
        .args(["--reality", "alpha"])
        .assert()
        .success();

    // Both Realities reference the same external Git source.
    for reality in ["alpha", "beta"] {
        let out = env
            .rlt()
            .env("RLT_GIT_BASE_URL", &base_url)
            .args(["install", "acme/shared-git", "--reality", reality, "--json"])
            .output()
            .expect("install shared git source");
        assert!(
            out.status.success(),
            "install into {reality} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let payload: Value = serde_json::from_slice(&out.stdout).expect("json");
        assert_eq!(payload["commit"], c1);
        assert_eq!(payload["lifecycle"], "external");
        assert!(payload["source_id"].as_str().is_some());
        assert!(payload["source_revision"].as_str().is_some());
    }

    let alpha_manifest_v1 = parse_toml_file(&env.reality_manifest_path("alpha"));
    let beta_manifest_v1 = parse_toml_file(&env.reality_manifest_path("beta"));
    assert_eq!(alpha_manifest_v1["sources"].as_array().unwrap().len(), 1);
    assert_eq!(beta_manifest_v1["sources"].as_array().unwrap().len(), 1);
    assert!(alpha_manifest_v1["skills"][0].get("kind").is_none());
    assert_eq!(
        alpha_manifest_v1["skills"][0]["source"]["kind"].as_str(),
        Some("source")
    );
    assert_eq!(
        alpha_manifest_v1["skills"][0]["source"]["revision"].as_str(),
        Some(c1.as_str())
    );

    // Add a manual stored rule to beta too, to verify manual content is untouched.
    let beta_manual = write_rule(&env.home.join("beta-manual.md"), "# Beta Manual\n");
    env.rlt()
        .args(["rule", "add"])
        .arg(&beta_manual)
        .args(["--reality", "beta"])
        .assert()
        .success();

    // Advance the upstream repo and note the alpha manual manifest content.
    write_git_skill(&repo, "skills/demo", "demo-skill", "Demo v2", "VERSION=2");
    let c2 = commit_all(&env, &repo, "v2");
    assert_ne!(c1, c2);
    let alpha_rules_before = fs::read_to_string(
        env.data_home
            .join("reality/realities/alpha/rules/manual-rule.md"),
    )
    .unwrap();
    let beta_rules_before = fs::read_to_string(
        env.data_home
            .join("reality/realities/beta/rules/beta-manual.md"),
    )
    .unwrap();

    // Shifting alpha fetches v2 once, updates both Realities, and refreshes both projections.
    let shift_out = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&ws_alpha)
        .args(["shift", "alpha", "--json"])
        .output()
        .expect("shift alpha");
    assert!(
        shift_out.status.success(),
        "shift failed: {}",
        String::from_utf8_lossy(&shift_out.stderr)
    );
    let shift_json: Value = serde_json::from_slice(&shift_out.stdout).expect("shift json");
    assert!(
        shift_json.get("sources").is_some(),
        "shift JSON should expose source refresh status: {shift_json}"
    );
    assert_eq!(shift_json["warnings"].as_array().map(|a| a.len()), Some(0));

    for (reality, ws, expected) in [
        ("alpha", &ws_alpha, "VERSION=2"),
        ("beta", &ws_beta, "VERSION=2"),
    ] {
        let manifest = parse_toml_file(&env.reality_manifest_path(reality));
        let entry = &manifest["skills"][0];
        assert_eq!(
            entry["source"]["revision"].as_str(),
            Some(c2.as_str()),
            "{reality} manifest revision should be reconciled to shared latest"
        );
        assert_eq!(entry["name"].as_str(), Some("demo-skill"));
        assert!(is_symlink(&ws.join(".agents/skills/demo-skill")));
        assert!(is_symlink(&ws.join(".claude/skills/demo-skill")));
        assert!(
            fs::read_to_string(ws.join(".agents/skills/demo-skill/SKILL.md"))
                .unwrap()
                .contains(expected)
        );
        assert!(
            fs::read_to_string(ws.join(".claude/skills/demo-skill/SKILL.md"))
                .unwrap()
                .contains(expected)
        );
    }

    // Manual content untouched in both Realities.
    assert_eq!(
        fs::read_to_string(
            env.data_home
                .join("reality/realities/alpha/rules/manual-rule.md")
        )
        .unwrap(),
        alpha_rules_before
    );
    assert_eq!(
        fs::read_to_string(
            env.data_home
                .join("reality/realities/beta/rules/beta-manual.md")
        )
        .unwrap(),
        beta_rules_before
    );
    env.assert_git_clean(&ws_alpha);
    env.assert_git_clean(&ws_beta);

    // Already-latest shift is a no-op for manifests, store snapshots, and projections.
    let alpha_manifest_before = fs::read(env.reality_manifest_path("alpha")).unwrap();
    let beta_manifest_before = fs::read(env.reality_manifest_path("beta")).unwrap();
    let store_before = snapshot_tree(&env.data_home.join("reality/store"));
    let ws_beta_before = snapshot_tree(&ws_beta);
    let again = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&ws_alpha)
        .args(["shift", "alpha", "--json"])
        .output()
        .expect("second shift alpha");
    assert!(
        again.status.success(),
        "second shift failed: {}",
        String::from_utf8_lossy(&again.stderr)
    );
    let again_json: Value = serde_json::from_slice(&again.stdout).expect("shift json");
    assert_eq!(again_json["warnings"].as_array().map(|a| a.len()), Some(0));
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
    assert_eq!(snapshot_tree(&ws_beta), ws_beta_before);
}

#[test]
fn offline_fallback_uses_cached_latest_with_warning_and_no_cache_fails_cleanly() {
    let env = TestEnv::new();
    let (remotes, repo) = make_git_source(&env, "offline-git");
    write_git_skill(
        &repo,
        "skills/demo",
        "offline-skill",
        "Offline v1",
        "OFFLINE=1",
    );
    commit_all(&env, &repo, "v1");
    let base_url = format!("file://{}", remotes.display());

    env.rlt().args(["create", "alpha"]).assert().success();
    let ws = env.create_git_workspace("ws-offline");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "alpha"])
        .assert()
        .success();
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args(["install", "acme/offline-git", "--reality", "alpha"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(ws.join(".agents/skills/offline-skill/SKILL.md"))
            .unwrap()
            .contains("OFFLINE=1")
    );

    // Delete the upstream repo: shift must use the cached snapshot with a clear warning.
    fs::remove_dir_all(&repo).unwrap();
    let out = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&ws)
        .args(["shift", "alpha", "--json"])
        .output()
        .expect("offline shift");
    assert!(
        out.status.success(),
        "offline shift failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("json");
    let warnings = json["warnings"].as_array().expect("warnings array");
    assert_eq!(warnings.len(), 1, "{json}");
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .contains("upstream unavailable")
            && warnings[0].as_str().unwrap().contains("cached snapshot"),
        "{json}"
    );
    assert_eq!(json["sources"][0]["status"], "offline-fallback");
    assert_eq!(
        json["sources"][0]["source_id"].as_str(),
        parse_toml_file(&env.reality_manifest_path("alpha"))["sources"][0]["id"].as_str()
    );
    assert!(
        fs::read_to_string(ws.join(".agents/skills/offline-skill/SKILL.md"))
            .unwrap()
            .contains("OFFLINE=1")
    );

    // Status, doctor, and packages surface the offline cached warning and provenance.
    let status = common::workspace_status(&env, &ws);
    assert_eq!(status["sources"][0]["status"], "offline-fallback");
    assert!(status["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains("upstream unavailable")));
    let doctor = env
        .rlt()
        .current_dir(&ws)
        .args(["doctor", "--json"])
        .assert()
        .success();
    let doctor_json = parse_json(&doctor.get_output().stdout);
    assert_eq!(doctor_json["healthy"], true);
    assert!(doctor_json["summary"]["warnings"].as_u64().unwrap() >= 1);
    assert!(doctor_json["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| { f["code"] == "source_offline_cache" && f["status"] == "warning" }));
    let packages = common::parse_json(
        &env.rlt()
            .current_dir(&ws)
            .args(["packages", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(packages[0]["lifecycle"], "external");
    assert_eq!(packages[0]["source_kind"], "git");
    assert_eq!(packages[0]["source_status"], "offline-fallback");
    assert!(packages[0]["source_warning"]
        .as_str()
        .unwrap()
        .contains("upstream unavailable"));
    assert_eq!(packages[0]["source_id"], json["sources"][0]["source_id"]);
    assert!(packages[0]["source_revision"].as_str().is_some());

    // No-cache failure: remove the shared cache and leave upstream unreachable.
    let manifest_before = fs::read(env.reality_manifest_path("alpha")).unwrap();
    let bindings_path = env.data_home.join("reality/bindings.toml");
    let bindings_before = fs::read(&bindings_path).unwrap_or_default();
    let ws_before = snapshot_tree(&ws);
    fs::remove_dir_all(env.data_home.join("reality/store")).unwrap();
    fs::remove_dir_all(env.data_home.join("reality/sources")).unwrap();
    let data_tree_before = snapshot_tree(&env.data_home);
    let failed = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&ws)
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
        manifest_before
    );
    assert_eq!(
        fs::read(&bindings_path).unwrap_or_default(),
        bindings_before
    );
    assert_eq!(snapshot_tree(&ws), ws_before);
    assert_eq!(snapshot_tree(&env.data_home), data_tree_before);
}

#[test]
fn provider_source_auto_refreshes_shared_latest_and_reuses_snapshot_at_scale() {
    use common::fake_skillmd::{
        dynamic_server, provider_command_in, register_single, safe_metadata, setup_reality,
    };

    let env = TestEnv::new();
    let ws_alpha = setup_reality(&env); // reality "work"
    env.rlt().args(["create", "other"]).assert().success();
    let ws_beta = env.create_git_workspace("ws-other-source");
    env.rlt()
        .current_dir(&ws_beta)
        .args(["shift", "other"])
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
    for (reality, ws) in [("work", &ws_alpha), ("other", &ws_beta)] {
        let out = provider_command_in(&env, &base, ws)
            .args([
                "install",
                "skillmd:acme/live",
                "--reality",
                reality,
                "--json",
            ])
            .output()
            .expect("install provider source");
        assert!(
            out.status.success(),
            "provider install {reality}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let payload: Value = serde_json::from_slice(&out.stdout).expect("json");
        assert_eq!(payload["lifecycle"], "external");
        assert_eq!(payload["source_kind"], "provider");
        assert!(payload["source_id"].as_str().is_some());
    }
    let manifest_a_before = parse_toml_file(&env.reality_manifest_path("work"));
    let manifest_b_before = parse_toml_file(&env.reality_manifest_path("other"));
    assert_eq!(
        manifest_a_before["sources"][0]["id"],
        manifest_b_before["sources"][0]["id"]
    );

    let v2 = register_single(
        &routes,
        "acme/live",
        "live-skill",
        "Live v2",
        "# Live v2",
        safe_metadata("acme/live"),
    );
    let requests_before = server.requests().len();
    let out = provider_command_in(&env, &base, &ws_alpha)
        .args(["shift", "work", "--json"])
        .output()
        .expect("shift provider reality");
    assert!(
        out.status.success(),
        "provider shift failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let shift_json: Value = serde_json::from_slice(&out.stdout).expect("shift json");
    assert_eq!(shift_json["warnings"].as_array().map(|a| a.len()), Some(0));
    assert_eq!(shift_json["sources"][0]["kind"], "provider");
    assert_eq!(shift_json["sources"][0]["status"], "ok");
    // Only one provider resolution (metadata + bundle) for the shared source.
    let reqs = &server.requests()[requests_before..];
    assert_eq!(
        reqs.len(),
        2,
        "expected one provider resolution: {:?}",
        reqs.iter().map(|r| &r.target).collect::<Vec<_>>()
    );
    assert!(reqs.iter().all(|r| r.method == "GET"));

    for ws in [&ws_alpha, &ws_beta] {
        assert_eq!(
            fs::read(ws.join(".agents/skills/live-skill/SKILL.md")).unwrap(),
            v2
        );
    }
    assert_eq!(
        parse_toml_file(&env.reality_manifest_path("work"))["skills"][0]["source"]["content_hash"],
        parse_toml_file(&env.reality_manifest_path("other"))["skills"][0]["source"]["content_hash"]
    );
    let _ = v1;

    // Already-latest shift does not mutate manifests or projections.
    let manifest_before = fs::read(env.reality_manifest_path("work")).unwrap();
    let ws_b_before = snapshot_tree(&ws_beta);
    provider_command_in(&env, &base, &ws_alpha)
        .args(["shift", "work", "--json"])
        .assert()
        .success();
    assert_eq!(
        fs::read(env.reality_manifest_path("work")).unwrap(),
        manifest_before
    );
    assert_eq!(snapshot_tree(&ws_beta), ws_b_before);

    // Provider server down: shift uses the cached latest snapshot with a warning.
    drop(server);
    let out = provider_command_in(&env, &base, &ws_beta)
        .args(["shift", "other", "--json"])
        .output()
        .expect("offline provider shift");
    assert!(
        out.status.success(),
        "offline provider shift failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let offline_json: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(
        offline_json["warnings"].as_array().map(|a| a.len()),
        Some(1)
    );
    assert_eq!(offline_json["sources"][0]["status"], "offline-fallback");
    assert_eq!(
        fs::read(ws_beta.join(".agents/skills/live-skill/SKILL.md")).unwrap(),
        v2
    );

    // Packages exposes provider provenance plus latest/source lifecycle metadata.
    let packages = common::parse_json(
        &env.rlt()
            .current_dir(&ws_beta)
            .args(["packages", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    assert_eq!(packages[0]["lifecycle"], "external");
    assert_eq!(packages[0]["source_kind"], "provider");
    assert_eq!(packages[0]["provider"], "skillmd");
    assert_eq!(packages[0]["locator"], "acme/live");
    assert_eq!(packages[0]["provenance"]["verified"], true);
    assert_eq!(packages[0]["provenance"]["license"], "MIT");
    assert_eq!(packages[0]["source_status"], "offline-fallback");
}

#[test]
fn update_uses_shared_engine_and_manual_content_is_never_refreshed() {
    let env = TestEnv::new();
    let (remotes, repo) = make_git_source(&env, "update-shared");
    write_git_skill(
        &repo,
        "skills/demo",
        "update-skill",
        "Update v1",
        "UPDATE=1",
    );
    let c1 = commit_all(&env, &repo, "v1");
    let base_url = format!("file://{}", remotes.display());

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    let ws_a = env.create_git_workspace("ws-update-a");
    let ws_b = env.create_git_workspace("ws-update-b");
    env.rlt()
        .current_dir(&ws_a)
        .args(["shift", "alpha"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws_b)
        .args(["shift", "beta"])
        .assert()
        .success();

    for reality in ["alpha", "beta"] {
        env.rlt()
            .env("RLT_GIT_BASE_URL", &base_url)
            .args(["install", "acme/update-shared", "--reality", reality])
            .assert()
            .success();
    }
    let manual_rule = write_rule(&env.home.join("manual-update.md"), "# Manual Update Rule\n");
    env.rlt()
        .args(["rule", "add"])
        .arg(&manual_rule)
        .args(["--reality", "alpha"])
        .assert()
        .success();
    let manual_skill_src = write_skill(
        &env.workspaces_root.join("manual-update-skill"),
        "manual-update-skill",
        "Manual skill",
        "# Manual v1",
    );
    env.rlt()
        .args([
            "install",
            manual_skill_src.to_str().unwrap(),
            "--reality",
            "alpha",
            "--editable",
        ])
        .assert()
        .success();
    let manual_skill_before = fs::read_to_string(manual_skill_src.join("SKILL.md")).unwrap();

    write_git_skill(
        &repo,
        "skills/demo",
        "update-skill",
        "Update v2",
        "UPDATE=2",
    );
    let c2 = commit_all(&env, &repo, "v2");
    let out = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args(["update", "--reality", "alpha", "--json"])
        .output()
        .expect("shared update");
    assert!(
        out.status.success(),
        "update failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(report["reality"], "alpha");
    assert_eq!(report["updated_count"], 1);
    assert_eq!(report["refreshed_workspaces"], 2);
    assert_eq!(
        report["reconciled_realities"],
        serde_json::json!(["alpha", "beta"])
    );
    assert_eq!(report["items"][0]["name"], "update-skill");
    assert_eq!(report["items"][0]["status"], "updated");
    assert_eq!(report["items"][0]["old_commit"], c1);
    assert_eq!(report["items"][0]["new_commit"], c2);

    for (reality, ws) in [("alpha", &ws_a), ("beta", &ws_b)] {
        let manifest = parse_toml_file(&env.reality_manifest_path(reality));
        let skill = manifest["skills"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"].as_str() == Some("update-skill"))
            .unwrap();
        assert_eq!(skill["source"]["revision"].as_str(), Some(c2.as_str()));
        assert!(
            fs::read_to_string(ws.join(".agents/skills/update-skill/SKILL.md"))
                .unwrap()
                .contains("UPDATE=2")
        );
    }
    assert_eq!(
        fs::read_to_string(manual_skill_src.join("SKILL.md")).unwrap(),
        manual_skill_before
    );
    assert_eq!(
        fs::read_to_string(
            env.data_home
                .join("reality/realities/alpha/rules/manual-update.md")
        )
        .unwrap(),
        "# Manual Update Rule\n"
    );
    // Explicit update targeting manual content fails clearly and does not mutate it.
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args(["update", "manual-update-skill", "--reality", "alpha"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("manual/editable"));
}

#[test]
fn projection_error_rolls_back_shared_refresh_manifests_store_and_projections() {
    let env = TestEnv::new();
    let (remotes, repo) = make_git_source(&env, "rollback-git");
    write_git_skill(
        &repo,
        "skills/demo",
        "rollback-skill",
        "Rollback v1",
        "ROLLBACK=1",
    );
    let c1 = commit_all(&env, &repo, "v1");
    let base_url = format!("file://{}", remotes.display());

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    let ws_a = env.create_git_workspace("ws-rollback-a");
    let ws_b = env.create_git_workspace("ws-rollback-b");
    env.rlt()
        .current_dir(&ws_a)
        .args(["shift", "alpha"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws_b)
        .args(["shift", "beta"])
        .assert()
        .success();
    for reality in ["alpha", "beta"] {
        env.rlt()
            .env("RLT_GIT_BASE_URL", &base_url)
            .args(["install", "acme/rollback-git", "--reality", reality])
            .assert()
            .success();
    }
    assert!(
        fs::read_to_string(ws_a.join(".agents/skills/rollback-skill/SKILL.md"))
            .unwrap()
            .contains("ROLLBACK=1")
    );

    // Advance upstream, then make beta's projection fail by replacing `.agents` with a file.
    write_git_skill(
        &repo,
        "skills/demo",
        "rollback-skill",
        "Rollback v2",
        "ROLLBACK=2",
    );
    commit_all(&env, &repo, "v2");
    let agents_dir = ws_b.join(".agents");
    fs::remove_dir_all(&agents_dir).unwrap();
    fs::write(&agents_dir, "projection obstacle\n").unwrap();

    let alpha_manifest_before = fs::read(env.reality_manifest_path("alpha")).unwrap();
    let beta_manifest_before = fs::read(env.reality_manifest_path("beta")).unwrap();
    let alpha_ws_before = snapshot_tree(&ws_a);
    let beta_ws_before = snapshot_tree(&ws_b);
    let data_before = snapshot_tree(&env.data_home);

    let failed = env
        .rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&ws_a)
        .args(["shift", "alpha", "--json"])
        .output()
        .expect("shift with projection error");
    assert!(!failed.status.success(), "projection error must fail shift");
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(!stderr.trim().is_empty());

    assert_eq!(
        fs::read(env.reality_manifest_path("alpha")).unwrap(),
        alpha_manifest_before
    );
    assert_eq!(
        fs::read(env.reality_manifest_path("beta")).unwrap(),
        beta_manifest_before
    );
    assert_eq!(
        snapshot_tree(&ws_a),
        alpha_ws_before,
        "alpha projection must roll back"
    );
    assert_eq!(
        snapshot_tree(&ws_b),
        beta_ws_before,
        "beta obstacle must remain untouched"
    );
    assert_eq!(
        snapshot_tree(&env.data_home),
        data_before,
        "store, snapshots, registry, manifests, and bindings must roll back"
    );
    assert_eq!(
        parse_toml_file(&env.reality_manifest_path("alpha"))["skills"][0]["source"]["revision"]
            .as_str(),
        Some(c1.as_str())
    );

    // Removing the obstacle lets the same refresh succeed for every referencing Reality.
    fs::remove_file(&agents_dir).unwrap();
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .current_dir(&ws_a)
        .args(["shift", "alpha"])
        .assert()
        .success();
    for ws in [&ws_a, &ws_b] {
        assert!(
            fs::read_to_string(ws.join(".agents/skills/rollback-skill/SKILL.md"))
                .unwrap()
                .contains("ROLLBACK=2")
        );
    }
}

#[test]
fn source_removal_cleanup_prunes_reality_reference_without_deleting_shared_cache_or_other_realities(
) {
    let env = TestEnv::new();
    let (remotes, repo) = make_git_source(&env, "cleanup-git");
    write_git_skill(
        &repo,
        "skills/demo",
        "cleanup-skill",
        "Cleanup v1",
        "CLEANUP=1",
    );
    commit_all(&env, &repo, "v1");
    let base_url = format!("file://{}", remotes.display());

    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    let ws_a = env.create_git_workspace("ws-cleanup-a");
    let ws_b = env.create_git_workspace("ws-cleanup-b");
    env.rlt()
        .current_dir(&ws_a)
        .args(["shift", "alpha"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&ws_b)
        .args(["shift", "beta"])
        .assert()
        .success();
    for reality in ["alpha", "beta"] {
        env.rlt()
            .env("RLT_GIT_BASE_URL", &base_url)
            .args(["install", "acme/cleanup-git", "--reality", reality])
            .assert()
            .success();
    }
    let beta_manifest_before = fs::read(env.reality_manifest_path("beta")).unwrap();
    let beta_ws_before = snapshot_tree(&ws_b);
    let snapshot_dirs_before: Vec<_> = fs::read_dir(env.data_home.join("reality/store/sources"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();

    env.rlt()
        .args(["uninstall", "cleanup-skill", "--reality", "alpha"])
        .assert()
        .success();
    assert!(!ws_a.join(".agents/skills/cleanup-skill").exists());
    assert!(!ws_a.join(".claude/skills/cleanup-skill").exists());
    let alpha_manifest = parse_toml_file(&env.reality_manifest_path("alpha"));
    assert!(alpha_manifest
        .get("sources")
        .and_then(|v| v.as_array())
        .map(|a| a.is_empty())
        .unwrap_or(true));
    assert_eq!(
        fs::read(env.reality_manifest_path("beta")).unwrap(),
        beta_manifest_before
    );
    assert_eq!(snapshot_tree(&ws_b), beta_ws_before);
    assert!(
        fs::read_to_string(ws_b.join(".agents/skills/cleanup-skill/SKILL.md"))
            .unwrap()
            .contains("CLEANUP=1")
    );
    assert_eq!(
        fs::read_dir(env.data_home.join("reality/store/sources"))
            .unwrap()
            .count(),
        snapshot_dirs_before.len(),
        "shared snapshot cache must remain for other Realities"
    );

    // Removing a Reality must not delete another Reality's shared source content.
    env.rlt()
        .args(["remove", "alpha", "--force"])
        .assert()
        .success();
    assert_eq!(
        fs::read(env.reality_manifest_path("beta")).unwrap(),
        beta_manifest_before
    );
    assert_eq!(snapshot_tree(&ws_b), beta_ws_before);

    // Removing beta's last reference prunes its declaration; shared cache may stay cached.
    env.rlt()
        .args(["uninstall", "cleanup-skill", "--reality", "beta"])
        .assert()
        .success();
    let beta_after = parse_toml_file(&env.reality_manifest_path("beta"));
    assert!(beta_after
        .get("sources")
        .and_then(|v| v.as_array())
        .map(|a| a.is_empty())
        .unwrap_or(true));
    assert!(!ws_b.join(".agents/skills/cleanup-skill").exists());
    assert!(env.data_home.join("reality/store/sources").is_dir());
    assert!(env
        .data_home
        .join("reality/sources/registry.json")
        .is_file());
}

#[test]
fn portable_manifest_roundtrip_export_import_clone_replace_under_new_schema() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("roundtrip-source-project");
    fs::create_dir_all(&project).unwrap();
    write_skill(
        &project.join("skills/local"),
        "local-manual",
        "Local manual skill",
        "# Local manual",
    );
    write_skill(
        &project.join("skills/edit"),
        "edit-manual",
        "Editable manual skill",
        "# Editable manual",
    );
    write_rule(
        &project.join("rules/manual.md"),
        "# Manual Rule\n\nManual body.\n",
    );
    write_rule(
        &project.join("rules/editable.md"),
        "# Editable Rule\n\nEditable body.\n",
    );

    let (remotes, repo) = make_git_source(&env, "roundtrip-source");
    write_git_skill(
        &repo,
        "skills/demo",
        "transport-skill",
        "Transport v1",
        "TRANSPORT=1",
    );
    commit_all(&env, &repo, "v1");
    let base_url = format!("file://{}", remotes.display());

    env.rlt()
        .args(["create", "source", "--description", "Roundtrip reality"])
        .assert()
        .success();
    for args in [
        vec!["install", "./skills/local", "--reality", "source"],
        vec![
            "install",
            "./skills/edit",
            "--editable",
            "--reality",
            "source",
        ],
        vec!["rule", "add", "./rules/manual.md", "--reality", "source"],
        vec![
            "rule",
            "add",
            "./rules/editable.md",
            "--editable",
            "--reality",
            "source",
        ],
    ] {
        env.rlt()
            .current_dir(&project)
            .args(&args)
            .assert()
            .success();
    }
    env.rlt()
        .env("RLT_GIT_BASE_URL", &base_url)
        .args(["install", "acme/roundtrip-source", "--reality", "source"])
        .assert()
        .success();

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
    assert_eq!(parsed["schema_version"].as_integer(), Some(2));
    let sources = parsed["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0]["kind"].as_str(), Some("git"));
    assert_eq!(
        sources[0]["url"].as_str(),
        Some(format!("file://{}", repo.display()).as_str())
    );
    assert!(sources[0].get("commit").is_none());
    assert!(sources[0].get("content_hash").is_none());
    let source_id = sources[0]["id"].as_str().unwrap().to_string();
    let skills = parsed["skills"].as_array().unwrap();
    let external = skills
        .iter()
        .find(|entry| entry["name"].as_str() == Some("transport-skill"))
        .unwrap();
    assert_eq!(external["kind"].as_str(), Some("source"));
    assert_eq!(external["source"].as_str(), Some(source_id.as_str()));
    assert!(external.get("commit").is_none());
    assert!(external.get("git_ref").is_none());
    assert!(external.get("content_hash").is_none());
    let manual = skills
        .iter()
        .find(|entry| entry["name"].as_str() == Some("local-manual"))
        .unwrap();
    assert_eq!(manual["kind"].as_str(), Some("manual"));
    assert_eq!(manual["origin"].as_str(), Some("skills/local"));
    let editable = skills
        .iter()
        .find(|entry| entry["name"].as_str() == Some("edit-manual"))
        .unwrap();
    assert_eq!(editable["kind"].as_str(), Some("editable"));
    assert_eq!(editable["path"].as_str(), Some("skills/edit"));
    let rules = parsed["rules"].as_array().unwrap();
    assert_eq!(
        rules
            .iter()
            .find(|r| r["slug"].as_str() == Some("manual"))
            .unwrap()["kind"]
            .as_str(),
        Some("manual")
    );
    assert_eq!(
        rules
            .iter()
            .find(|r| r["slug"].as_str() == Some("editable"))
            .unwrap()["kind"]
            .as_str(),
        Some("editable")
    );

    // Import the portable manifest as a new Reality offline from cache (server/repo available).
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
    let ws = env.create_git_workspace("ws-imported");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "imported"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(ws.join(".agents/skills/transport-skill/SKILL.md"))
            .unwrap()
            .contains("TRANSPORT=1")
    );
    assert_eq!(
        fs::read_to_string(ws.join(".agents/rules/manual.md")).unwrap(),
        "# Manual Rule\n\nManual body.\n"
    );
    assert_eq!(
        fs::read_link(ws.join(".agents/rules/editable.md")).unwrap(),
        project.join("rules/editable.md").canonicalize().unwrap()
    );

    // Clone preserves Source references and manual/editable content.
    env.rlt()
        .args(["create", "cloned", "--from", "source"])
        .assert()
        .success();
    let cloned = parse_toml_file(&env.reality_manifest_path("cloned"));
    assert_eq!(cloned["sources"].as_array().unwrap().len(), 1);
    let cloned_skill = cloned["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"].as_str() == Some("transport-skill"))
        .unwrap();
    assert_eq!(cloned_skill["source"]["kind"].as_str(), Some("source"));
    let ws_clone = env.create_git_workspace("ws-cloned");
    env.rlt()
        .current_dir(&ws_clone)
        .args(["shift", "cloned"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(ws_clone.join(".agents/skills/transport-skill/SKILL.md"))
            .unwrap()
            .contains("TRANSPORT=1")
    );

    // Replace reconciles exact desired state from the portable manifest and refreshes projections.
    let mut updated = parsed.clone();
    updated["skills"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["name"].as_str() != Some("local-manual"));
    let updated_toml = toml::to_string_pretty(&updated).unwrap();
    let updated_path = project.join("updated.toml");
    fs::write(&updated_path, updated_toml).unwrap();
    env.rlt()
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
        .any(|s| s["name"].as_str() == Some("local-manual")));
    assert!(replaced["skills"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["name"].as_str() == Some("transport-skill")));
}

#[test]
fn strict_portable_schema_rejects_legacy_kinds_pins_and_unknown_sources_without_mutation() {
    let env = TestEnv::new();
    let project = env.workspaces_root.join("strict-project");
    write_skill(&project.join("skills/ok"), "ok-skill", "Ok", "# Ok");

    let cases: Vec<(&str, String, Vec<&str>)> = vec![
        (
            "legacy-skill-git",
            "name = \"legacy-git\"\n\n[[skills]]\nname = \"x\"\nkind = \"git\"\nurl = \"https://example.com/repo.git\"\n".to_string(),
            vec!["unknown kind 'git'"],
        ),
        (
            "legacy-local-store",
            "name = \"legacy-local\"\n\n[[skills]]\nname = \"ok-skill\"\nkind = \"local-store\"\norigin = \"skills/ok\"\n".to_string(),
            vec!["unknown kind 'local-store'"],
        ),
        (
            "legacy-provider",
            "name = \"legacy-provider\"\n\n[[skills]]\nname = \"x\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/x\"\n".to_string(),
            vec!["unknown kind 'provider'"],
        ),
        (
            "legacy-rule-store",
            "name = \"legacy-rule\"\n\n[[rules]]\nslug = \"x\"\nkind = \"store\"\ncontent = \"# X\\n\"\n".to_string(),
            vec!["unknown kind 'store'"],
        ),
        (
            "source-entry-pin-commit",
            "name = \"pin\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"https://example.com/r.git\"\n\n[[skills]]\nname = \"x\"\nkind = \"source\"\nsource = \"s\"\ncommit = \"deadbeef\"\n".to_string(),
            vec!["unknown field 'commit'"],
        ),
        (
            "source-entry-pin-hash",
            "name = \"pin\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"https://example.com/r.git\"\n\n[[skills]]\nname = \"x\"\nkind = \"source\"\nsource = \"s\"\ncontent_hash = \"sha256:0000000000000000000000000000000000000000000000000000000000000000\"\n".to_string(),
            vec!["unknown field 'content_hash'"],
        ),
        (
            "source-decl-pin",
            "name = \"pin\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"https://example.com/r.git\"\ncommit = \"deadbeef\"\n".to_string(),
            vec!["unknown field 'commit'"],
        ),
        (
            "unknown-source-reference",
            "name = \"unknown-ref\"\n\n[[skills]]\nname = \"x\"\nkind = \"source\"\nsource = \"missing\"\n".to_string(),
            vec!["unknown source 'missing'"],
        ),
        (
            "unknown-source-kind",
            "name = \"bad-source\"\n\n[[sources]]\nid = \"s\"\nkind = \"mercurial\"\nurl = \"x\"\n".to_string(),
            vec!["unknown kind 'mercurial'"],
        ),
        (
            "duplicate-source-id",
            "name = \"dup-source\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"https://example.com/a.git\"\n\n[[sources]]\nid = \"s\"\nkind = \"git\"\nurl = \"https://example.com/b.git\"\n".to_string(),
            vec!["duplicate source id 's'"],
        ),
        (
            "unsupported-schema-version",
            "schema_version = 1\nname = \"old-schema\"\n".to_string(),
            vec!["unsupported schema_version 1"],
        ),
        (
            "unknown-top-level",
            "name = \"extra\"\nextra = \"nope\"\n".to_string(),
            vec!["unknown field 'extra'"],
        ),
        (
            "source-provider-missing-locator",
            "name = \"bad-provider\"\n\n[[sources]]\nid = \"s\"\nkind = \"provider\"\nprovider = \"skillmd\"\n".to_string(),
            vec!["locator"],
        ),
    ];

    for (label, body, needles) in cases {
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
    let _ = parse_json;
}
