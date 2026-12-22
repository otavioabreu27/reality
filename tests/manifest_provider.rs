mod common;

use std::fs;
use std::path::PathBuf;

use common::fake_skillmd::{
    assert_only_get_requests, bundle_json, dynamic_server, inline_entry, inline_entry_with_sha,
    metadata_json, provider_command, register_single, register_skill, safe_metadata, set_route,
    skill_md_bytes, store_dir_for, FakeResponse,
};
use common::{
    is_symlink, parse_json, parse_toml_file, snapshot_tree, workspace_status, write_manifest,
    write_skill, TestEnv,
};
use predicates::prelude::*;
use serde_json::json;

fn provider_manifest(name: &str, locator: &str, content_hash: Option<&str>) -> String {
    let hash_line = content_hash
        .map(|hash| format!("content_hash = \"{hash}\"\n"))
        .unwrap_or_default();
    format!(
        r#"name = "{name}"

[[skills]]
name = "{locator_skill}"
kind = "provider"
provider = "skillmd"
locator = "{locator}"
{hash_line}"#,
        locator_skill = locator.split('/').next_back().unwrap_or(locator),
    )
}

fn multi_provider_manifest(name: &str, entries: &[(&str, &str, Option<&str>)]) -> String {
    let mut body = format!("name = \"{name}\"\n");
    for (skill_name, locator, content_hash) in entries {
        body.push_str(&format!(
            r#"
[[skills]]
name = "{skill_name}"
kind = "provider"
provider = "skillmd"
locator = "{locator}"
"#
        ));
        if let Some(hash) = content_hash {
            body.push_str(&format!("content_hash = \"{hash}\"\n"));
        }
    }
    body
}

#[test]
fn manifest_import_export_roundtrip_packages_doctor_and_offline_projection() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    let skill_md = register_single(
        &routes,
        "acme/single-skill",
        "single-skill",
        "Single provider skill",
        "# Single Skill",
        safe_metadata("acme/single-skill"),
    );

    let project = env.workspaces_root.join("provider-project");
    fs::create_dir_all(&project).unwrap();
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &provider_manifest("work", "acme/single-skill", None),
    );

    let out = provider_command(&env, &base)
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();
    let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    for expected in [
        "provider: skillmd",
        "locator: acme/single-skill",
        "verified: true",
        "license: MIT",
        "ai_audit_verdict: pass",
    ] {
        assert!(
            stdout.contains(expected),
            "create output should contain '{expected}':\n{stdout}"
        );
    }

    // Runtime manifest records provider source, pinned hash, and provenance snapshot.
    let runtime = parse_toml_file(&env.reality_manifest_path("work"));
    let entry = &runtime["skills"][0];
    assert_eq!(entry["name"].as_str(), Some("single-skill"));
    assert_eq!(entry["source"]["kind"].as_str(), Some("provider"));
    assert_eq!(entry["source"]["provider"].as_str(), Some("skillmd"));
    assert_eq!(
        entry["source"]["locator"].as_str(),
        Some("acme/single-skill")
    );
    assert_eq!(entry["source"]["verified"].as_bool(), Some(true));
    assert_eq!(entry["source"]["license"].as_str(), Some("MIT"));
    assert_eq!(entry["source"]["ai_audit_verdict"].as_str(), Some("pass"));
    let content_hash = entry["source"]["content_hash"]
        .as_str()
        .expect("content_hash")
        .to_string();
    let store_dir = store_dir_for(&env, "single-skill", &content_hash);
    assert_eq!(fs::read(store_dir.join("SKILL.md")).unwrap(), skill_md);

    // Export emits a portable provider entry with resolved provider/locator/content_hash.
    let exported = env.rlt().args(["export", "work"]).assert().success();
    let exported_toml: toml::Value =
        toml::from_str(&String::from_utf8(exported.get_output().stdout.clone()).unwrap()).unwrap();
    let exported_skill = &exported_toml["skills"][0];
    assert_eq!(exported_skill["kind"].as_str(), Some("provider"));
    assert_eq!(exported_skill["name"].as_str(), Some("single-skill"));
    assert_eq!(exported_skill["provider"].as_str(), Some("skillmd"));
    assert_eq!(
        exported_skill["locator"].as_str(),
        Some("acme/single-skill")
    );
    assert_eq!(
        exported_skill["content_hash"].as_str(),
        Some(content_hash.as_str())
    );
    let exported_hash = exported_skill["content_hash"].as_str().unwrap().to_string();

    // Portable round-trip: import the exported manifest under a new Reality name.
    let roundtrip_manifest = project.join("exported.toml");
    write_manifest(
        &roundtrip_manifest,
        &String::from_utf8(exported.get_output().stdout.clone()).unwrap(),
    );
    provider_command(&env, &base)
        .args([
            "create",
            "--from-file",
            roundtrip_manifest.to_str().unwrap(),
            "--name",
            "work-copy",
        ])
        .assert()
        .success();
    let roundtrip_runtime = parse_toml_file(&env.reality_manifest_path("work-copy"));
    assert_eq!(
        roundtrip_runtime["skills"][0]["source"]["content_hash"].as_str(),
        Some(exported_hash.as_str())
    );
    assert_eq!(
        roundtrip_runtime["skills"][0]["source"]["provider"].as_str(),
        Some("skillmd")
    );
    assert_eq!(
        roundtrip_runtime["skills"][0]["source"]["locator"].as_str(),
        Some("acme/single-skill")
    );

    // Re-exporting the imported Reality produces the same portable provider entry.
    let reexported = env.rlt().args(["export", "work-copy"]).assert().success();
    let reexported_toml: toml::Value =
        toml::from_str(&String::from_utf8(reexported.get_output().stdout.clone()).unwrap())
            .unwrap();
    let reexported_skill = &reexported_toml["skills"][0];
    assert_eq!(reexported_skill["kind"].as_str(), Some("provider"));
    assert_eq!(reexported_skill["name"].as_str(), Some("single-skill"));
    assert_eq!(reexported_skill["provider"].as_str(), Some("skillmd"));
    assert_eq!(
        reexported_skill["locator"].as_str(),
        Some("acme/single-skill")
    );
    assert_eq!(
        reexported_skill["content_hash"].as_str(),
        Some(exported_hash.as_str())
    );

    // Packages human and JSON output describe the provider source and metadata.
    env.rlt()
        .current_dir(&project)
        .args(["packages", "--reality", "work"])
        .assert()
        .success()
        .stdout(predicate::str::contains("single-skill"))
        .stdout(predicate::str::contains("provider:skillmd"))
        .stdout(predicate::str::contains("locator: acme/single-skill"))
        .stdout(predicate::str::contains(&content_hash));
    let packages = env
        .rlt()
        .args(["packages", "--reality", "work", "--json"])
        .assert()
        .success();
    let packages_json = parse_json(&packages.get_output().stdout);
    assert_eq!(packages_json[0]["source_kind"], "provider");
    assert_eq!(packages_json[0]["provider"], "skillmd");
    assert_eq!(packages_json[0]["locator"], "acme/single-skill");
    assert_eq!(packages_json[0]["content_hash"], content_hash);
    assert_eq!(packages_json[0]["provenance"]["verified"], true);
    assert_eq!(packages_json[0]["provenance"]["license"], "MIT");
    assert_eq!(packages_json[0]["provenance"]["ai_audit_verdict"], "pass");

    // Doctor resolves the provider store path.
    env.rlt().args(["doctor"]).assert().success();

    // Only read-only GET requests were made during provider resolution.
    assert_only_get_requests(&server.requests());

    // Offline shift/status/off works after the provider server is shut down.
    drop(server);
    let ws = env.create_git_workspace("offline-ws");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();
    let link = ws.join(".agents/skills/single-skill");
    assert!(is_symlink(&link));
    assert_eq!(fs::read(link.join("SKILL.md")).unwrap(), skill_md);
    assert_eq!(workspace_status(&env, &ws)["reality"], "work");
    env.rlt().current_dir(&ws).args(["off"]).assert().success();
    assert!(!link.exists() && !is_symlink(&link));
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();
    assert!(is_symlink(&link));
}

#[test]
fn manifest_import_pack_stores_all_files_warns_about_deps_and_persists_metadata() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    let skill_md = skill_md_bytes(
        "pack-skill",
        "Multi-file provider pack",
        "# Pack Skill\nUses local scripts.",
    );
    let script = b"#!/bin/sh\necho pack-ok\n";
    let data = b"asset-data\n";
    let metadata = metadata_json(
        "acme/pack-skill",
        true,
        Some("Apache-2.0"),
        &["executes_scripts"],
        Some("pass"),
        &["acme/dependency-skill"],
    );
    register_skill(
        &routes,
        "acme/pack-skill",
        metadata,
        bundle_json(
            "acme/pack-skill",
            vec![
                inline_entry_with_sha("SKILL.md", &skill_md),
                inline_entry_with_sha("scripts/run.sh", script),
                inline_entry("assets/data.txt", data),
            ],
        ),
    );

    let project = env.workspaces_root.join("pack-project");
    fs::create_dir_all(&project).unwrap();
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &provider_manifest("pack-reality", "acme/pack-skill", None),
    );

    // The package is risky because of executes_scripts; consent is required even for a manifest.
    let store_before = snapshot_tree(&env.data_home.join("reality/store"));
    let failed = provider_command(&env, &base)
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .failure();
    let stderr = String::from_utf8(failed.get_output().stderr.clone()).unwrap();
    assert!(stderr.contains("--allow-untrusted"), "stderr:\n{stderr}");
    assert!(
        stderr.contains("risky") && stderr.contains("executes_scripts"),
        "stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("acme/dependency-skill") && stderr.contains("does not install"),
        "deps warning should be shown:\n{stderr}"
    );
    assert!(!env.reality_manifest_path("pack-reality").exists());
    assert_eq!(
        snapshot_tree(&env.data_home.join("reality/store")),
        store_before,
        "no store mutation on consent failure"
    );

    let out = provider_command(&env, &base)
        .args([
            "create",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--allow-untrusted",
        ])
        .assert()
        .success();
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&out.get_output().stdout),
        String::from_utf8_lossy(&out.get_output().stderr)
    );
    assert!(
        combined.contains("executes_scripts"),
        "metadata summary should show security flags:\n{combined}"
    );
    assert!(
        combined.contains("acme/dependency-skill") && combined.contains("does not install"),
        "deps warning should be shown on success:\n{combined}"
    );

    let runtime = parse_toml_file(&env.reality_manifest_path("pack-reality"));
    let skills = runtime["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 1, "deps must never be auto-installed");
    let entry = &skills[0];
    assert_eq!(entry["name"].as_str(), Some("pack-skill"));
    assert_eq!(entry["source"]["locator"].as_str(), Some("acme/pack-skill"));
    assert_eq!(entry["source"]["license"].as_str(), Some("Apache-2.0"));
    let flags: Vec<&str> = entry["source"]["security_flags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert_eq!(flags, vec!["executes_scripts"]);
    let dependencies: Vec<&str> = entry["source"]["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert_eq!(dependencies, vec!["acme/dependency-skill"]);
    let content_hash = entry["source"]["content_hash"].as_str().unwrap();
    let dir = store_dir_for(&env, "pack-skill", content_hash);
    assert_eq!(fs::read(dir.join("SKILL.md")).unwrap(), skill_md);
    assert_eq!(fs::read(dir.join("scripts/run.sh")).unwrap(), script);
    assert_eq!(fs::read(dir.join("assets/data.txt")).unwrap(), data);

    // Packages human + JSON include provider metadata and dependency snapshot.
    env.rlt()
        .args(["packages", "--reality", "pack-reality"])
        .assert()
        .success()
        .stdout(predicate::str::contains("provider:skillmd"))
        .stdout(predicate::str::contains("security_flags: executes_scripts"))
        .stdout(predicate::str::contains(
            "dependencies: acme/dependency-skill",
        ));
    let packages = env
        .rlt()
        .args(["packages", "--reality", "pack-reality", "--json"])
        .assert()
        .success();
    let parsed = parse_json(&packages.get_output().stdout);
    assert_eq!(
        parsed[0]["provenance"]["dependencies"],
        json!(["acme/dependency-skill"])
    );
    assert!(
        parsed[0]["provenance"].get("deps").is_none(),
        "packages JSON must expose only the canonical dependencies field"
    );
    assert_eq!(
        parsed[0]["provenance"]["security_flags"],
        json!(["executes_scripts"])
    );

    let requests = server.requests();
    assert_only_get_requests(&requests);
    for request in &requests {
        assert!(
            request.target == "/api/skills/acme/pack-skill"
                || request.target == "/api/skills/acme/pack-skill/bundle?format=json",
            "unexpected endpoint {}",
            request.target
        );
    }
}

#[test]
fn manifest_supplied_content_hash_matches_and_mismatches_before_mutation() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/pinned-skill",
        "pinned-skill",
        "Pinned provider skill",
        "# Pinned",
        safe_metadata("acme/pinned-skill"),
    );

    let project = env.workspaces_root.join("pinned-project");
    fs::create_dir_all(&project).unwrap();
    let source_manifest = project.join("source.toml");
    write_manifest(
        &source_manifest,
        &provider_manifest("pinned-source", "acme/pinned-skill", None),
    );
    provider_command(&env, &base)
        .args(["create", "--from-file", source_manifest.to_str().unwrap()])
        .assert()
        .success();
    let exported = env
        .rlt()
        .args(["export", "pinned-source"])
        .assert()
        .success();
    let exported_toml = String::from_utf8(exported.get_output().stdout.clone()).unwrap();
    let parsed: toml::Value = toml::from_str(&exported_toml).unwrap();
    let pinned_hash = parsed["skills"][0]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(pinned_hash.starts_with("sha256:"));

    // Supplied hash matching the resolved package succeeds and records the same hash.
    let hit_manifest = project.join("hit.toml");
    write_manifest(
        &hit_manifest,
        &provider_manifest("pinned-hit", "acme/pinned-skill", Some(&pinned_hash)),
    );
    provider_command(&env, &base)
        .args(["create", "--from-file", hit_manifest.to_str().unwrap()])
        .assert()
        .success();
    let hit_runtime = parse_toml_file(&env.reality_manifest_path("pinned-hit"));
    assert_eq!(
        hit_runtime["skills"][0]["source"]["content_hash"].as_str(),
        Some(pinned_hash.as_str())
    );

    // Supplied hash mismatch fails before any store/reality/binding mutation.
    let store_before = snapshot_tree(&env.data_home.join("reality/store"));
    let realities_before = snapshot_tree(&env.data_home.join("reality/realities"));
    let wrong_hash = format!("sha256:{}", "0".repeat(64));
    let miss_manifest = project.join("miss.toml");
    write_manifest(
        &miss_manifest,
        &provider_manifest("pinned-miss", "acme/pinned-skill", Some(&wrong_hash)),
    );
    let failed = provider_command(&env, &base)
        .args(["create", "--from-file", miss_manifest.to_str().unwrap()])
        .assert()
        .failure();
    let stderr = String::from_utf8(failed.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("content hash mismatch")
            && stderr.contains(&wrong_hash)
            && stderr.contains(&pinned_hash),
        "stderr:\n{stderr}"
    );
    assert!(!env.reality_manifest_path("pinned-miss").exists());
    assert_eq!(
        snapshot_tree(&env.data_home.join("reality/store")),
        store_before
    );
    assert_eq!(
        snapshot_tree(&env.data_home.join("reality/realities")),
        realities_before
    );

    // Empty content_hash is a clear validation error and makes no provider requests.
    let request_count = server.requests().len();
    let empty_manifest = project.join("empty-hash.toml");
    write_manifest(
        &empty_manifest,
        &provider_manifest("pinned-empty", "acme/pinned-skill", Some("")),
    );
    let failed = provider_command(&env, &base)
        .args(["create", "--from-file", empty_manifest.to_str().unwrap()])
        .assert()
        .failure();
    let stderr = String::from_utf8(failed.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("content_hash") && stderr.contains("empty"),
        "stderr:\n{stderr}"
    );
    assert_eq!(server.requests().len(), request_count);
    assert!(!env.reality_manifest_path("pinned-empty").exists());
}

#[test]
fn create_dot_discovers_provider_manifest_and_shift_projects() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    let skill_md = register_single(
        &routes,
        "acme/dot-skill",
        "dot-skill",
        "Dot discovered skill",
        "# Dot Skill",
        safe_metadata("acme/dot-skill"),
    );
    let ws = env.create_git_workspace("dot-provider-ws");
    write_manifest(
        &ws.join("reality.toml"),
        &provider_manifest("dot-provider", "acme/dot-skill", None),
    );

    provider_command(&env, &base)
        .current_dir(&ws)
        .args(["create", ".", "--shift"])
        .assert()
        .success();
    assert_eq!(workspace_status(&env, &ws)["reality"], "dot-provider");
    let link = ws.join(".agents/skills/dot-skill");
    assert!(is_symlink(&link));
    assert_eq!(fs::read(link.join("SKILL.md")).unwrap(), skill_md);
    env.rlt().args(["doctor"]).assert().success();
}

#[test]
fn replace_reconciles_provider_sources_add_update_remove_atomically() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    let alpha_v1 = register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha provider skill",
        "# Alpha v1",
        safe_metadata("acme/alpha"),
    );

    let project = env.workspaces_root.join("replace-provider-project");
    fs::create_dir_all(&project).unwrap();
    let initial_manifest = project.join("initial.toml");
    write_manifest(
        &initial_manifest,
        &multi_provider_manifest("work", &[("alpha", "acme/alpha", None)]),
    );
    provider_command(&env, &base)
        .args(["create", "--from-file", initial_manifest.to_str().unwrap()])
        .assert()
        .success();

    let ws = env.create_git_workspace("replace-provider-ws");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&env.home)
        .args(["shift", "work", "--global"])
        .assert()
        .success();
    assert_eq!(
        fs::read(ws.join(".agents/skills/alpha/SKILL.md")).unwrap(),
        alpha_v1
    );
    assert_eq!(
        fs::read(env.home.join(".agents/skills/alpha/SKILL.md")).unwrap(),
        alpha_v1
    );

    let runtime_before = parse_toml_file(&env.reality_manifest_path("work"));
    let alpha_hash_v1 = runtime_before["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();

    // Update alpha server content and add beta.
    let alpha_v2 = skill_md_bytes("alpha", "Alpha provider skill v2", "# Alpha v2");
    let beta_md = skill_md_bytes("beta", "Beta provider skill", "# Beta");
    set_route(
        &routes,
        "/api/skills/acme/alpha",
        FakeResponse::json(safe_metadata("acme/alpha")),
    );
    set_route(
        &routes,
        "/api/skills/acme/alpha/bundle?format=json",
        FakeResponse::json(bundle_json(
            "acme/alpha",
            vec![inline_entry("SKILL.md", &alpha_v2)],
        )),
    );
    register_single(
        &routes,
        "acme/beta",
        "beta",
        "Beta provider skill",
        "# Beta",
        safe_metadata("acme/beta"),
    );

    let add_update_manifest = project.join("add-update.toml");
    write_manifest(
        &add_update_manifest,
        &multi_provider_manifest(
            "work",
            &[("alpha", "acme/alpha", None), ("beta", "acme/beta", None)],
        ),
    );
    provider_command(&env, &base)
        .args([
            "create",
            "--from-file",
            add_update_manifest.to_str().unwrap(),
            "--replace",
        ])
        .assert()
        .success();

    let runtime_after = parse_toml_file(&env.reality_manifest_path("work"));
    let skills = runtime_after["skills"].as_array().unwrap();
    let names: Vec<&str> = skills
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["alpha", "beta"]);
    let alpha_entry = skills
        .iter()
        .find(|entry| entry["name"].as_str() == Some("alpha"))
        .unwrap();
    let alpha_hash_v2 = alpha_entry["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(alpha_hash_v1, alpha_hash_v2);
    let beta_entry = skills
        .iter()
        .find(|entry| entry["name"].as_str() == Some("beta"))
        .unwrap();
    let beta_hash = beta_entry["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        fs::read(store_dir_for(&env, "alpha", &alpha_hash_v2).join("SKILL.md")).unwrap(),
        alpha_v2
    );
    assert_eq!(
        fs::read(store_dir_for(&env, "beta", &beta_hash).join("SKILL.md")).unwrap(),
        beta_md
    );
    assert_eq!(
        fs::read(ws.join(".agents/skills/alpha/SKILL.md")).unwrap(),
        alpha_v2,
        "projection must follow updated provider content"
    );
    assert!(is_symlink(&ws.join(".agents/skills/beta")));
    assert_eq!(
        fs::read(env.home.join(".agents/skills/alpha/SKILL.md")).unwrap(),
        alpha_v2
    );
    assert!(is_symlink(&env.home.join(".agents/skills/beta")));
    assert_eq!(workspace_status(&env, &ws)["reality"], "work");

    // Remove alpha, keep beta.
    let remove_manifest = project.join("remove.toml");
    write_manifest(
        &remove_manifest,
        &multi_provider_manifest("work", &[("beta", "acme/beta", None)]),
    );
    provider_command(&env, &base)
        .args([
            "create",
            "--from-file",
            remove_manifest.to_str().unwrap(),
            "--replace",
        ])
        .assert()
        .success();
    let runtime_final = parse_toml_file(&env.reality_manifest_path("work"));
    let final_skills = runtime_final["skills"].as_array().unwrap();
    assert_eq!(final_skills.len(), 1);
    assert_eq!(final_skills[0]["name"].as_str(), Some("beta"));
    assert!(
        !ws.join(".agents/skills/alpha").exists() && !is_symlink(&ws.join(".agents/skills/alpha")),
        "removed provider skill projection must be cleaned up"
    );
    assert!(is_symlink(&ws.join(".agents/skills/beta")));
    assert!(
        !env.home.join(".agents/skills/alpha").exists()
            && !is_symlink(&env.home.join(".agents/skills/alpha")),
        "removed provider skill global projection must be cleaned up"
    );
    assert!(is_symlink(&env.home.join(".agents/skills/beta")));
    assert_eq!(workspace_status(&env, &ws)["reality"], "work");
    let before = provider_command(&env, &base)
        .args(["export", "work"])
        .assert()
        .success();
    let exported: toml::Value =
        toml::from_str(&String::from_utf8(before.get_output().stdout.clone()).unwrap()).unwrap();
    assert_eq!(exported["skills"][0]["kind"].as_str(), Some("provider"));
    assert_eq!(
        exported["skills"][0]["content_hash"].as_str(),
        Some(beta_hash.as_str())
    );
}

#[test]
fn failed_provider_manifest_operations_leave_store_realities_bindings_and_projections_untouched() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha provider skill",
        "# Stable Alpha",
        safe_metadata("acme/alpha"),
    );
    register_single(
        &routes,
        "acme/risky",
        "risky",
        "Risky provider skill",
        "# Risky",
        metadata_json(
            "acme/risky",
            false,
            Some("MIT"),
            &["executes_scripts"],
            Some("caution"),
            &[],
        ),
    );

    let project = env.workspaces_root.join("rollback-provider-project");
    fs::create_dir_all(&project).unwrap();
    let initial = project.join("initial.toml");
    write_manifest(
        &initial,
        &multi_provider_manifest("stable", &[("alpha", "acme/alpha", None)]),
    );
    provider_command(&env, &base)
        .args(["create", "--from-file", initial.to_str().unwrap()])
        .assert()
        .success();

    let ws = env.create_git_workspace("rollback-provider-ws");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "stable"])
        .assert()
        .success();
    env.rlt()
        .current_dir(&env.home)
        .args(["shift", "stable", "--global"])
        .assert()
        .success();

    let store_dir = env.data_home.join("reality/store");
    let reality_dir = env.data_home.join("reality/realities/stable");
    let bindings_path = env.data_home.join("reality/bindings.toml");
    let store_before = snapshot_tree(&store_dir);
    let reality_before = snapshot_tree(&reality_dir);
    let bindings_before = fs::read(&bindings_path).unwrap_or_default();
    let ws_status_before = workspace_status(&env, &ws);
    let global_status_before = common::global_status(&env);
    let ws_alpha_before = fs::read_to_string(ws.join(".agents/skills/alpha/SKILL.md")).unwrap();
    let global_alpha_before =
        fs::read_to_string(env.home.join(".agents/skills/alpha/SKILL.md")).unwrap();

    let wrong_hash = format!("sha256:{}", "f".repeat(64));
    let cases: Vec<(&str, String, Vec<&str>)> = vec![
        (
            "hash-mismatch",
            multi_provider_manifest("stable", &[("alpha", "acme/alpha", Some(&wrong_hash))]),
            vec!["content hash mismatch"],
        ),
        (
            "fetch-404",
            multi_provider_manifest("stable", &[("missing", "acme/missing", None)]),
            vec!["missing", "404"],
        ),
        (
            "risky-consent",
            multi_provider_manifest("stable", &[("risky", "acme/risky", None)]),
            vec!["risky", "--allow-untrusted"],
        ),
        (
            "duplicate-skill",
            multi_provider_manifest(
                "stable",
                &[("alpha", "acme/alpha", None), ("alpha", "acme/missing", None)],
            ),
            vec!["duplicate skill"],
        ),
        (
            "package-name-mismatch",
            multi_provider_manifest("stable", &[("wrong-name", "acme/alpha", None)]),
            vec!["does not match", "alpha"],
        ),
        (
            "unknown-provider",
            "name = \"stable\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"unknown\"\nlocator = \"acme/alpha\"\n".to_string(),
            vec!["unknown Skill Provider", "skillmd"],
        ),
        (
            "valid-first-then-failing",
            multi_provider_manifest(
                "stable",
                &[("beta", "acme/beta", None), ("missing", "acme/missing", None)],
            ),
            vec!["missing", "404"],
        ),
    ];

    // Register beta so the valid-first-then-failing case has a resolvable first provider.
    register_single(
        &routes,
        "acme/beta",
        "beta",
        "Beta provider skill",
        "# Beta",
        safe_metadata("acme/beta"),
    );

    for (label, body, needles) in &cases {
        let manifest_path = project.join(format!("{label}.toml"));
        write_manifest(&manifest_path, body);
        let mut assert = provider_command(&env, &base)
            .args([
                "create",
                "--from-file",
                manifest_path.to_str().unwrap(),
                "--replace",
                "--shift",
            ])
            .assert()
            .failure();
        for needle in needles {
            assert = assert.stderr(predicate::str::contains(*needle));
        }
        assert_eq!(
            snapshot_tree(&store_dir),
            store_before,
            "{label}: store changed"
        );
        assert_eq!(
            snapshot_tree(&reality_dir),
            reality_before,
            "{label}: reality changed"
        );
        assert_eq!(
            fs::read(&bindings_path).unwrap_or_default(),
            bindings_before,
            "{label}: bindings changed"
        );
        assert_eq!(
            workspace_status(&env, &ws),
            ws_status_before,
            "{label}: workspace status changed"
        );
        assert_eq!(
            common::global_status(&env),
            global_status_before,
            "{label}: global status changed"
        );
        assert_eq!(
            fs::read_to_string(ws.join(".agents/skills/alpha/SKILL.md")).unwrap(),
            ws_alpha_before,
            "{label}: workspace projection changed"
        );
        assert_eq!(
            fs::read_to_string(env.home.join(".agents/skills/alpha/SKILL.md")).unwrap(),
            global_alpha_before,
            "{label}: global projection changed"
        );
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

    // Failed import of a brand-new target also rolls back resolved provider artifacts.
    let new_target_manifest = project.join("new-target-failing.toml");
    write_manifest(
        &new_target_manifest,
        &multi_provider_manifest(
            "new-target",
            &[
                ("beta", "acme/beta", None),
                ("missing", "acme/missing", None),
            ],
        ),
    );
    provider_command(&env, &base)
        .args([
            "create",
            "--from-file",
            new_target_manifest.to_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("404"));
    assert!(!env.reality_manifest_path("new-target").exists());
    assert_eq!(snapshot_tree(&store_dir), store_before);

    // The same risky provider manifest succeeds atomically when consent is explicit.
    let risky_manifest = project.join("risky-replace.toml");
    write_manifest(
        &risky_manifest,
        &multi_provider_manifest("stable", &[("risky", "acme/risky", None)]),
    );
    provider_command(&env, &base)
        .args([
            "create",
            "--from-file",
            risky_manifest.to_str().unwrap(),
            "--replace",
            "--allow-untrusted",
        ])
        .assert()
        .success();
    let runtime = parse_toml_file(&env.reality_manifest_path("stable"));
    assert_eq!(runtime["skills"].as_array().unwrap().len(), 1);
    assert_eq!(runtime["skills"][0]["name"].as_str(), Some("risky"));
    let risk_hash = runtime["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    let dir = store_dir_for(&env, "risky", &risk_hash);
    assert_eq!(
        fs::read(dir.join("SKILL.md")).unwrap(),
        b"---\nname: risky\ndescription: Risky provider skill\n---\n\n# Risky\n"
    );
    assert!(
        !ws.join(".agents/skills/alpha").exists() && !is_symlink(&ws.join(".agents/skills/alpha")),
        "successful --replace must refresh workspace projections"
    );
    let ws_link = ws.join(".agents/skills/risky");
    assert!(is_symlink(&ws_link));
    assert_eq!(
        fs::read(ws_link.join("SKILL.md")).unwrap(),
        b"---\nname: risky\ndescription: Risky provider skill\n---\n\n# Risky\n"
    );
    assert!(is_symlink(&env.home.join(".agents/skills/risky")));
}

#[test]
fn clone_re_resolves_provider_source_content_provenance_and_path() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    let skill_md = register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha provider skill",
        "# Clone Alpha",
        safe_metadata("acme/alpha"),
    );
    let project = env.workspaces_root.join("clone-provider-project");
    fs::create_dir_all(&project).unwrap();
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &provider_manifest("source", "acme/alpha", None),
    );
    provider_command(&env, &base)
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();
    let source_runtime = parse_toml_file(&env.reality_manifest_path("source"));
    let source_entry = &source_runtime["skills"][0];
    let source_hash = source_entry["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    let source_resolved = source_entry["resolved_path"].as_str().unwrap().to_string();

    // Remove the source store revision so the clone must re-fetch and re-store it rather
    // than inheriting a dangling local path.
    let source_store = store_dir_for(&env, "alpha", &source_hash);
    fs::remove_dir_all(&source_store).unwrap();
    assert!(!source_store.exists());

    let requests_before = server.requests().len();
    provider_command(&env, &base)
        .args(["create", "clone", "--from", "source"])
        .assert()
        .success();
    let requests = server.requests();
    assert_eq!(
        requests.len(),
        requests_before + 2,
        "clone must fetch metadata and bundle from the provider"
    );
    assert_only_get_requests(&requests);
    let clone_runtime = parse_toml_file(&env.reality_manifest_path("clone"));
    let clone_entry = &clone_runtime["skills"][0];
    assert_eq!(clone_entry["source"]["kind"].as_str(), Some("provider"));
    assert_eq!(clone_entry["source"]["provider"].as_str(), Some("skillmd"));
    assert_eq!(
        clone_entry["source"]["locator"].as_str(),
        Some("acme/alpha")
    );
    assert_eq!(
        clone_entry["source"]["content_hash"].as_str(),
        Some(source_hash.as_str())
    );
    assert_eq!(clone_entry["source"]["verified"].as_bool(), Some(true));
    assert_eq!(clone_entry["source"]["license"].as_str(), Some("MIT"));
    assert_eq!(
        clone_entry["source"]["ai_audit_verdict"].as_str(),
        Some("pass")
    );
    assert_eq!(
        clone_entry["source"]["source_repo"].as_str(),
        source_entry["source"]["source_repo"].as_str()
    );
    assert_eq!(
        clone_entry["source"]["commit_sha"].as_str(),
        source_entry["source"]["commit_sha"].as_str()
    );
    assert_eq!(
        clone_entry["resolved_path"].as_str(),
        Some(source_resolved.as_str())
    );
    assert_eq!(
        fs::read_to_string(PathBuf::from(&source_resolved).join("SKILL.md")).unwrap(),
        String::from_utf8(skill_md.clone()).unwrap()
    );

    // After cloning, offline operations use the immutable local store copy.
    drop(server);
    let ws = env.create_git_workspace("clone-provider-ws");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "clone"])
        .assert()
        .success();
    assert_eq!(
        fs::read(ws.join(".agents/skills/alpha/SKILL.md")).unwrap(),
        skill_md
    );
    env.rlt()
        .args(["packages", "--reality", "clone", "--json"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"provider\": \"skillmd\""));
    env.rlt().args(["doctor"]).assert().success();
}

#[test]
fn clone_of_risky_provider_reality_requires_allow_untrusted_without_prompting() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/risky",
        "risky",
        "Risky provider skill",
        "# Risky",
        metadata_json(
            "acme/risky",
            true,
            Some("MIT"),
            &["executes_scripts"],
            Some("pass"),
            &[],
        ),
    );
    let project = env.workspaces_root.join("clone-risky-project");
    fs::create_dir_all(&project).unwrap();
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &provider_manifest("risky-source", "acme/risky", None),
    );
    provider_command(&env, &base)
        .args([
            "create",
            "--from-file",
            manifest_path.to_str().unwrap(),
            "--allow-untrusted",
        ])
        .assert()
        .success();

    let before = snapshot_tree(&env.data_home);
    let requests_before = server.requests().len();
    let failed = provider_command(&env, &base)
        .args(["create", "risky-clone", "--from", "risky-source"])
        .assert()
        .failure();
    let stderr = String::from_utf8(failed.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("risky") && stderr.contains("--allow-untrusted"),
        "stderr:\n{stderr}"
    );
    assert!(
        server.requests().len() >= requests_before + 2,
        "clone must query the provider before enforcing consent"
    );
    assert_eq!(
        snapshot_tree(&env.data_home),
        before,
        "declined clone must leave source state untouched"
    );
    assert!(!env.reality_manifest_path("risky-clone").exists());
    assert!(!env.data_home.join("reality/realities/risky-clone").exists());

    provider_command(&env, &base)
        .args([
            "create",
            "risky-clone",
            "--from",
            "risky-source",
            "--allow-untrusted",
        ])
        .assert()
        .success();
    let runtime = parse_toml_file(&env.reality_manifest_path("risky-clone"));
    assert_eq!(
        runtime["skills"][0]["source"]["security_flags"],
        toml::Value::Array(vec![toml::Value::String("executes_scripts".into())])
    );
    assert_eq!(
        runtime["skills"][0]["source"]["content_hash"].as_str(),
        Some(
            parse_toml_file(&env.reality_manifest_path("risky-source"))["skills"][0]["source"]
                ["content_hash"]
                .as_str()
                .unwrap()
        )
    );
}

#[test]
fn clone_verifies_pinned_hash_and_rejects_offline_missing_store_without_dangling() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha provider skill",
        "# Alpha v1",
        safe_metadata("acme/alpha"),
    );
    let project = env.workspaces_root.join("clone-hash-project");
    fs::create_dir_all(&project).unwrap();
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &provider_manifest("source", "acme/alpha", None),
    );
    provider_command(&env, &base)
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();
    let source_runtime = parse_toml_file(&env.reality_manifest_path("source"));
    let source_hash = source_runtime["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    let source_store = store_dir_for(&env, "alpha", &source_hash);

    // Provider content changes upstream: the pinned source hash must fail before mutation.
    register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha provider skill",
        "# Alpha v2 changed",
        safe_metadata("acme/alpha"),
    );
    let before = snapshot_tree(&env.data_home);
    let failed = provider_command(&env, &base)
        .args(["create", "mismatch-clone", "--from", "source"])
        .assert()
        .failure();
    let stderr = String::from_utf8(failed.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("content hash mismatch") && stderr.contains("acme/alpha"),
        "stderr:\n{stderr}"
    );
    assert_eq!(
        snapshot_tree(&env.data_home),
        before,
        "hash mismatch must fail before any store or Reality mutation"
    );
    assert!(!env.reality_manifest_path("mismatch-clone").exists());
    assert!(!env
        .data_home
        .join("reality/realities/mismatch-clone")
        .exists());

    // Offline clone with a missing store entry fails cleanly instead of dangling.
    register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha provider skill",
        "# Alpha v1",
        safe_metadata("acme/alpha"),
    );
    fs::remove_dir_all(&source_store).unwrap();
    let offline_base = server.base_url();
    drop(server);
    let failed = provider_command(&env, &offline_base)
        .args(["create", "offline-clone", "--from", "source"])
        .assert()
        .failure();
    let stderr = String::from_utf8(failed.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("failed to resolve Skill Provider package"),
        "stderr:\n{stderr}"
    );
    assert!(!env.reality_manifest_path("offline-clone").exists());
    assert!(!env
        .data_home
        .join("reality/realities/offline-clone")
        .exists());
    assert!(
        !source_store.exists(),
        "failed offline clone must not leave a dangling store path"
    );
}

#[test]
fn clone_rolls_back_resolved_store_artifacts_when_a_later_provider_fails() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha provider skill",
        "# Alpha",
        safe_metadata("acme/alpha"),
    );
    register_single(
        &routes,
        "acme/beta",
        "beta",
        "Beta provider skill",
        "# Beta",
        safe_metadata("acme/beta"),
    );
    let project = env.workspaces_root.join("clone-rollback-project");
    fs::create_dir_all(&project).unwrap();
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &multi_provider_manifest(
            "source",
            &[("alpha", "acme/alpha", None), ("beta", "acme/beta", None)],
        ),
    );
    provider_command(&env, &base)
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();
    let source_runtime = parse_toml_file(&env.reality_manifest_path("source"));
    let alpha_hash = source_runtime["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    let alpha_store = store_dir_for(&env, "alpha", &alpha_hash);
    fs::remove_dir_all(&alpha_store).unwrap();

    // Make the second provider fail validation after alpha has been staged/stored.
    register_skill(
        &routes,
        "acme/beta",
        safe_metadata("acme/beta"),
        bundle_json(
            "acme/beta",
            vec![inline_entry("README.md", b"missing SKILL.md")],
        ),
    );
    let before = snapshot_tree(&env.data_home);
    let failed = provider_command(&env, &base)
        .args(["create", "rollback-clone", "--from", "source"])
        .assert()
        .failure();
    let stderr = String::from_utf8(failed.get_output().stderr.clone()).unwrap();
    assert!(stderr.contains("SKILL.md"), "stderr:\n{stderr}");
    assert_eq!(
        snapshot_tree(&env.data_home),
        before,
        "failed clone must roll back newly created store artifacts and leave source untouched"
    );
    assert!(!alpha_store.exists());
    assert!(!env.reality_manifest_path("rollback-clone").exists());
    assert!(!env
        .data_home
        .join("reality/realities/rollback-clone")
        .exists());
}

#[test]
fn invalid_provider_manifest_fields_and_create_flag_rules_fail_clearly() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha provider skill",
        "# Alpha",
        safe_metadata("acme/alpha"),
    );
    let project = env.workspaces_root.join("invalid-provider-project");
    fs::create_dir_all(&project).unwrap();

    let cases: Vec<(&str, String, Vec<&str>)> = vec![
        (
            "missing-provider",
            "name = \"case-missing-provider\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nlocator = \"acme/alpha\"\n".to_string(),
            vec!["alpha", "provider"],
        ),
        (
            "missing-locator",
            "name = \"case-missing-locator\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\n".to_string(),
            vec!["alpha", "locator"],
        ),
        (
            "unknown-field-url",
            "name = \"case-unknown-field-url\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/alpha\"\nurl = \"https://example.com\"\n".to_string(),
            vec!["alpha", "url"],
        ),
        (
            "unknown-field-extra",
            "name = \"case-unknown-field-extra\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/alpha\"\nextra = \"nope\"\n".to_string(),
            vec!["alpha", "extra"],
        ),
        (
            "empty-provider",
            "name = \"case-empty-provider\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"\"\nlocator = \"acme/alpha\"\n".to_string(),
            vec!["provider", "empty"],
        ),
        (
            "invalid-provider-id",
            "name = \"case-invalid-provider-id\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"bad/id\"\nlocator = \"acme/alpha\"\n".to_string(),
            vec!["invalid Skill Provider id", "bad/id"],
        ),
        (
            "unknown-provider",
            "name = \"case-unknown-provider\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"other\"\nlocator = \"acme/alpha\"\n".to_string(),
            vec!["unknown Skill Provider", "skillmd"],
        ),
        (
            "locator-extra-segment",
            "name = \"case-locator-extra-segment\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/alpha/extra\"\n".to_string(),
            vec!["locator", "acme/alpha/extra"],
        ),
        (
            "locator-empty-segment",
            "name = \"case-locator-empty-segment\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/\"\n".to_string(),
            vec!["locator", "empty"],
        ),
        (
            "locator-traversal",
            "name = \"case-locator-traversal\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/..\"\n".to_string(),
            vec!["locator", "traversal"],
        ),
        (
            "locator-whitespace",
            "name = \"case-locator-whitespace\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/na me\"\n".to_string(),
            vec!["locator", "whitespace"],
        ),
        (
            "locator-query",
            "name = \"case-locator-query\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/alpha?x=1\"\n".to_string(),
            vec!["locator", "query"],
        ),
        (
            "locator-backslash",
            "name = \"case-locator-backslash\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme\\\\alpha\"\n".to_string(),
            vec!["locator", "forward slashes"],
        ),
        (
            "locator-invalid-chars",
            "name = \"case-locator-invalid-chars\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/na$me\"\n".to_string(),
            vec!["locator", "unsupported characters"],
        ),
        (
            "empty-content-hash",
            "name = \"case-empty-content-hash\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/alpha\"\ncontent_hash = \"\"\n".to_string(),
            vec!["content_hash", "empty"],
        ),
        (
            "malformed-content-hash",
            "name = \"case-malformed-content-hash\"\n\n[[skills]]\nname = \"alpha\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/alpha\"\ncontent_hash = \"deadbeef\"\n".to_string(),
            vec!["malformed", "content_hash", "deadbeef"],
        ),
        (
            "duplicate-provider-skill",
            multi_provider_manifest(
                "case-duplicate-provider-skill",
                &[("alpha", "acme/alpha", None), ("alpha", "acme/alpha", None)],
            ),
            vec!["duplicate skill"],
        ),
        (
            "invalid-skill-name",
            "name = \"case-invalid-skill-name\"\n\n[[skills]]\nname = \"-bad\"\nkind = \"provider\"\nprovider = \"skillmd\"\nlocator = \"acme/alpha\"\n".to_string(),
            vec!["invalid skill name", "-bad"],
        ),
    ];

    let request_count = server.requests().len();
    for (label, body, needles) in &cases {
        let manifest_path = project.join(format!("{label}.toml"));
        write_manifest(&manifest_path, body);
        let target = format!("target-{label}");
        let mut assert = provider_command(&env, &base)
            .args([
                "create",
                "--from-file",
                manifest_path.to_str().unwrap(),
                "--name",
                &target,
            ])
            .assert()
            .failure();
        for needle in needles {
            assert = assert.stderr(predicate::str::contains(*needle));
        }
        assert!(!env.reality_manifest_path(&target).exists(), "{label}");
        assert!(
            !env.data_home
                .join("reality/realities")
                .join(&target)
                .exists(),
            "{label}"
        );
    }
    assert_eq!(
        server.requests().len(),
        request_count,
        "validation errors must fail before contacting the Skill Provider"
    );

    // Provider package name must match the manifest entry name.
    let mismatch_manifest = project.join("package-name-mismatch.toml");
    write_manifest(
        &mismatch_manifest,
        &provider_manifest("case-package-name-mismatch", "acme/alpha", None)
            .replace("name = \"alpha\"", "name = \"other-name\""),
    );
    let failed = provider_command(&env, &base)
        .args(["create", "--from-file", mismatch_manifest.to_str().unwrap()])
        .assert()
        .failure();
    let stderr = String::from_utf8(failed.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("does not match")
            && stderr.contains("other-name")
            && stderr.contains("alpha"),
        "stderr:\n{stderr}"
    );
    assert!(!env
        .reality_manifest_path("case-package-name-mismatch")
        .exists());

    // --allow-untrusted is accepted for manifest forms and rejected for empty creation.
    let help = env.rlt().args(["create", "--help"]).assert().success();
    let help_text = String::from_utf8(help.get_output().stdout.clone()).unwrap();
    assert!(help_text.contains("--allow-untrusted"), "{help_text}");
    let failed = env
        .rlt()
        .args(["create", "plain", "--allow-untrusted"])
        .assert()
        .failure();
    let stderr = String::from_utf8(failed.get_output().stderr.clone()).unwrap();
    assert!(stderr.contains("--allow-untrusted"), "stderr:\n{stderr}");
    assert!(!env.reality_manifest_path("plain").exists());

    // A safe manifest import accepts the explicit flag.
    let safe_manifest = project.join("safe-flag.toml");
    write_manifest(
        &safe_manifest,
        &provider_manifest("safe-flag", "acme/alpha", None),
    );
    provider_command(&env, &base)
        .args([
            "create",
            "--from-file",
            safe_manifest.to_str().unwrap(),
            "--allow-untrusted",
        ])
        .assert()
        .success();
    assert!(env.reality_manifest_path("safe-flag").is_file());
}

#[test]
fn manifest_export_validates_provider_ids_and_fields() {
    let env = TestEnv::new();
    let cases = [
        (
            "export-unknown-provider",
            "other",
            "unknown Skill Provider",
            "other",
        ),
        (
            "export-invalid-provider",
            "bad/id",
            "invalid Skill Provider id",
            "bad/id",
        ),
        (
            "export-empty-provider",
            "",
            "provider id cannot be empty",
            "alpha",
        ),
    ];
    for (name, provider, first_needle, second_needle) in cases {
        let runtime = format!(
            r#"name = "{name}"
created_at = "2026-01-01T00:00:00Z"

[[skills]]
name = "alpha"

[skills.source]
kind = "provider"
provider = "{provider}"
locator = "acme/alpha"
content_hash = "sha256:{hash}"
"#,
            hash = "0".repeat(64)
        );
        let runtime_path = env.reality_manifest_path(name);
        write_manifest(&runtime_path, &runtime);
        let output_path = env.workspaces_root.join(format!("{name}.toml"));
        let failed = env
            .rlt()
            .args(["export", name, "--output", output_path.to_str().unwrap()])
            .assert()
            .failure();
        let stderr = String::from_utf8(failed.get_output().stderr.clone()).unwrap();
        assert!(
            stderr.contains(first_needle),
            "{name} stderr missing '{first_needle}':\n{stderr}"
        );
        assert!(
            stderr.contains(second_needle),
            "{name} stderr missing '{second_needle}':\n{stderr}"
        );
        assert!(
            stderr.contains("alpha"),
            "{name} stderr should name the skill:\n{stderr}"
        );
        assert!(
            !output_path.exists(),
            "{name} failed export must not write output"
        );
    }
}

#[test]
fn runtime_provider_sources_parse_without_optional_provenance_fields() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/alpha",
        "alpha",
        "Alpha provider skill",
        "# Runtime Alpha",
        safe_metadata("acme/alpha"),
    );
    let project = env.workspaces_root.join("runtime-compat-project");
    fs::create_dir_all(&project).unwrap();
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &provider_manifest("runtime-compat", "acme/alpha", None),
    );
    provider_command(&env, &base)
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();

    let runtime_path = env.reality_manifest_path("runtime-compat");
    let runtime = parse_toml_file(&runtime_path);
    let content_hash = runtime["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    let resolved_path = runtime["skills"][0]["resolved_path"]
        .as_str()
        .unwrap()
        .to_string();
    let minimal = format!(
        r#"name = "runtime-compat"
created_at = "{}"

[[skills]]
name = "alpha"
description = "Alpha provider skill"
resolved_path = "{resolved_path}"

[skills.source]
kind = "provider"
provider = "skillmd"
locator = "acme/alpha"
content_hash = "{content_hash}"
"#,
        runtime["created_at"].as_str().unwrap()
    )
    .replace(&resolved_path, &resolved_path.replace('\\', "/"));
    fs::write(&runtime_path, minimal).unwrap();

    let packages = env
        .rlt()
        .args(["packages", "--reality", "runtime-compat", "--json"])
        .assert()
        .success();
    let parsed = parse_json(&packages.get_output().stdout);
    assert_eq!(parsed[0]["provider"], "skillmd");
    assert_eq!(parsed[0]["provenance"]["verified"], false);
    assert_eq!(parsed[0]["provenance"]["security_flags"], json!([]));
    assert_eq!(parsed[0]["provenance"]["dependencies"], json!([]));
    env.rlt().args(["doctor"]).assert().success();
    let ws = env.create_git_workspace("runtime-compat-ws");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "runtime-compat"])
        .assert()
        .success();
    assert!(is_symlink(&ws.join(".agents/skills/alpha")));
}

#[test]
fn mixed_provider_local_and_editable_manifest_sources_coexist_and_project() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    let provider_md = skill_md_bytes(
        "provider-skill",
        "Provider package description",
        "# Provider Mixed",
    );
    register_skill(
        &routes,
        "acme/mixed",
        safe_metadata("acme/mixed"),
        bundle_json("acme/mixed", vec![inline_entry("SKILL.md", &provider_md)]),
    );

    let project = env.workspaces_root.join("mixed-provider-project");
    write_skill(
        &project.join("skills/local"),
        "local-skill",
        "Local skill",
        "# Local Mixed",
    );
    write_skill(
        &project.join("skills/edit"),
        "edit-skill",
        "Editable skill",
        "# Editable Mixed",
    );
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        r##"name = "mixed-provider"
description = "Mixed provider reality"

[[skills]]
name = "provider-skill"
description = "Manifest description override"
kind = "provider"
provider = "skillmd"
locator = "acme/mixed"

[[skills]]
name = "local-skill"
kind = "local-store"
origin = "skills/local"

[[skills]]
name = "edit-skill"
kind = "editable"
path = "skills/edit"

[[rules]]
slug = "stored"
kind = "store"
content = "# Stored Mixed Rule\n"
"##,
    );

    provider_command(&env, &base)
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .success();
    let runtime = parse_toml_file(&env.reality_manifest_path("mixed-provider"));
    let skills = runtime["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 3);
    let provider_entry = skills
        .iter()
        .find(|entry| entry["name"].as_str() == Some("provider-skill"))
        .unwrap();
    assert_eq!(
        provider_entry["description"].as_str(),
        Some("Manifest description override")
    );
    assert_eq!(
        provider_entry["source"]["provider"].as_str(),
        Some("skillmd")
    );
    assert_eq!(
        provider_entry["source"]["locator"].as_str(),
        Some("acme/mixed")
    );

    let ws = env.create_git_workspace("mixed-provider-ws");
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "mixed-provider"])
        .assert()
        .success();
    assert_eq!(
        fs::read(ws.join(".agents/skills/provider-skill/SKILL.md")).unwrap(),
        provider_md
    );
    assert_eq!(
        fs::read(ws.join(".agents/skills/local-skill/SKILL.md")).unwrap(),
        fs::read(project.join("skills/local/SKILL.md")).unwrap()
    );
    assert_eq!(
        fs::read_link(ws.join(".agents/skills/edit-skill")).unwrap(),
        project.join("skills/edit").canonicalize().unwrap()
    );
    assert_eq!(
        fs::read_to_string(ws.join(".agents/rules/rlt-stored.md")).unwrap(),
        "# Stored Mixed Rule\n"
    );

    let exported = env
        .rlt()
        .args(["export", "mixed-provider"])
        .assert()
        .success();
    let exported_toml: toml::Value =
        toml::from_str(&String::from_utf8(exported.get_output().stdout.clone()).unwrap()).unwrap();
    let exported_skills = exported_toml["skills"].as_array().unwrap();
    let exported_provider = exported_skills
        .iter()
        .find(|entry| entry["kind"].as_str() == Some("provider"))
        .unwrap();
    assert_eq!(
        exported_provider["description"].as_str(),
        Some("Manifest description override")
    );
    assert_eq!(exported_provider["provider"].as_str(), Some("skillmd"));
    assert_eq!(exported_provider["locator"].as_str(), Some("acme/mixed"));
    assert!(exported_provider["content_hash"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert!(exported_skills
        .iter()
        .any(|entry| entry["kind"].as_str() == Some("local-store")));
    assert!(exported_skills
        .iter()
        .any(|entry| entry["kind"].as_str() == Some("editable")));
}

#[test]
fn failed_risky_manifest_import_from_fresh_env_leaves_data_home_unchanged() {
    let env = TestEnv::new();
    let (server, routes) = dynamic_server();
    let base = server.base_url();
    register_single(
        &routes,
        "acme/risky",
        "risky",
        "Risky provider skill",
        "# Risky",
        metadata_json(
            "acme/risky",
            true,
            Some("MIT"),
            &["executes_scripts"],
            Some("pass"),
            &[],
        ),
    );
    let project = env.workspaces_root.join("fresh-failure-project");
    fs::create_dir_all(&project).unwrap();
    let manifest_path = project.join("reality.toml");
    write_manifest(
        &manifest_path,
        &provider_manifest("fresh-failure", "acme/risky", None),
    );
    let before = snapshot_tree(&env.data_home);
    let failed = provider_command(&env, &base)
        .args(["create", "--from-file", manifest_path.to_str().unwrap()])
        .assert()
        .failure();
    let stderr = String::from_utf8(failed.get_output().stderr.clone()).unwrap();
    assert!(stderr.contains("--allow-untrusted"), "stderr:\n{stderr}");
    assert_eq!(
        snapshot_tree(&env.data_home),
        before,
        "failed provider manifest import must not create any store/reality state"
    );
    assert!(!env.reality_manifest_path("fresh-failure").exists());
}
