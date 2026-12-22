mod common;

use std::fs;
use std::path::Path;
use std::time::Duration;

use common::fake_skillmd::{
    assert_only_get_requests, base64_encode, bundle_json, dynamic_server, inline_entry,
    inline_entry_with_sha, metadata_json, register_skill, request_targets, safe_metadata,
    set_route, setup_reality, sha256_hex, skill_md_bytes, store_dir_for, FakeResponse,
};
use common::pty::run_in_pty;
use common::{is_symlink, parse_json, parse_toml_file, snapshot_tree, TestEnv};
use predicates::prelude::*;
use serde_json::{json, Value};

const MAX_PACKAGE_BYTES: usize = 20 * 1024 * 1024;

fn run_install(env: &TestEnv, base: &str, ws: &Path, args: &[&str]) -> std::process::Output {
    env.rlt()
        .env("RLT_SKILLMD_API_BASE", base)
        .current_dir(ws)
        .args(args)
        .output()
        .expect("run rlt install")
}

#[test]
fn install_single_skill_projects_records_provenance_and_lists_packages() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let skill_md = skill_md_bytes(
        "single-skill",
        "Single-file provider skill",
        "# Single Skill\nDo one thing well.",
    );
    register_skill(
        &routes,
        "acme/single-skill",
        safe_metadata("acme/single-skill"),
        bundle_json(
            "acme/single-skill",
            vec![inline_entry("SKILL.md", &skill_md)],
        ),
    );

    let output = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/single-skill"],
    );
    assert!(
        output.status.success(),
        "install failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "provider: skillmd",
        "locator: acme/single-skill",
        "content_hash: sha256:",
        "verified: true",
        "license: MIT",
        "ai_audit_verdict: pass",
        "security_flags: (none)",
    ] {
        assert!(
            stdout.contains(expected),
            "install output should contain '{expected}', got:\n{stdout}"
        );
    }

    // Projection symlinks point into the immutable Skill Store.
    let agents_link = ws.join(".agents/skills/single-skill");
    let claude_link = ws.join(".claude/skills/single-skill");
    assert!(is_symlink(&agents_link));
    assert!(is_symlink(&claude_link));
    let target = fs::read_link(&agents_link).expect("read projected symlink");
    let store_skills = env.data_home.join("reality/store/skills");
    assert!(
        target.starts_with(&store_skills),
        "projected target {} should live under {}",
        target.display(),
        store_skills.display()
    );
    assert_eq!(
        fs::read(agents_link.join("SKILL.md")).unwrap(),
        skill_md,
        "provider install must store SKILL.md byte-for-byte"
    );

    // Internal provenance records the pinned content hash and metadata snapshot.
    let manifest = parse_toml_file(&env.reality_manifest_path("work"));
    let entry = &manifest["skills"][0];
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
        .expect("content_hash string");
    let hex = content_hash
        .strip_prefix("sha256:")
        .expect("sha256 content hash");
    let store_dir = env
        .data_home
        .join("reality/store/skills/single-skill")
        .join(hex);
    assert!(
        store_dir.is_dir(),
        "expected store dir {}",
        store_dir.display()
    );
    assert_eq!(
        fs::read(store_dir.join("SKILL.md")).unwrap(),
        skill_md,
        "stored package must remain byte-for-byte identical"
    );

    // Human packages output surfaces provider, locator, content hash, and metadata.
    env.rlt()
        .current_dir(&ws)
        .args(["packages"])
        .assert()
        .success()
        .stdout(predicate::str::contains("single-skill"))
        .stdout(predicate::str::contains("provider:skillmd"))
        .stdout(predicate::str::contains("locator: acme/single-skill"))
        .stdout(predicate::str::contains("verified: true"))
        .stdout(predicate::str::contains("license: MIT"))
        .stdout(predicate::str::contains("ai_audit_verdict: pass"))
        .stdout(predicate::str::contains(content_hash));

    // JSON packages output exposes provider-neutral provenance snapshot fields.
    let packages_out = env
        .rlt()
        .current_dir(&ws)
        .args(["packages", "--json"])
        .assert()
        .success();
    let packages = parse_json(&packages_out.get_output().stdout);
    let pkg = &packages[0];
    assert_eq!(pkg["name"], "single-skill");
    assert_eq!(pkg["source_kind"], "provider");
    assert_eq!(pkg["provider"], "skillmd");
    assert_eq!(pkg["locator"], "acme/single-skill");
    assert_eq!(pkg["content_hash"], content_hash);
    assert_eq!(pkg["provenance"]["provider"], "skillmd");
    assert_eq!(pkg["provenance"]["locator"], "acme/single-skill");
    assert_eq!(pkg["provenance"]["content_hash"], content_hash);
    assert_eq!(pkg["provenance"]["verified"], true);
    assert_eq!(pkg["provenance"]["license"], "MIT");
    assert_eq!(pkg["provenance"]["ai_audit_verdict"], "pass");
    assert_eq!(pkg["provenance"]["security_flags"], json!([]));
    assert_eq!(
        pkg["provenance"]["source_repo"],
        "https://github.com/acme/skills/tree/main/skills"
    );
    assert_eq!(
        pkg["provenance"]["commit_sha"],
        "0123456789abcdef0123456789abcdef01234567"
    );

    // Doctor resolves provider sources to their stored path.
    env.rlt()
        .current_dir(&ws)
        .args(["doctor"])
        .assert()
        .success();

    // Only expected read-only GET requests were made.
    let requests = server.requests();
    assert_only_get_requests(&requests);
    let targets = request_targets(&requests);
    assert_eq!(
        targets,
        vec![
            "/api/skills/acme/single-skill".to_string(),
            "/api/skills/acme/single-skill/bundle?format=json".to_string(),
        ]
    );

    // Offline operations work after shutting the provider server down.
    drop(server);
    env.rlt().current_dir(&ws).args(["off"]).assert().success();
    assert!(!agents_link.exists() && !is_symlink(&agents_link));
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();
    assert!(is_symlink(&agents_link));
    env.rlt()
        .current_dir(&ws)
        .args(["status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Reality:     work"));

    // Removing the immutable store entry makes doctor report the missing provider source.
    fs::remove_dir_all(&store_dir).unwrap();
    env.rlt()
        .current_dir(&ws)
        .args(["doctor"])
        .assert()
        .failure()
        .stdout(predicate::str::contains("single-skill"));
}

#[test]
fn install_pack_supports_file_urls_and_manifest_fallback() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let skill_md = skill_md_bytes(
        "pack-skill",
        "Multi-file pack skill",
        "# Pack Skill\nUses local scripts and assets.",
    );
    let script = b"#!/bin/sh\necho pack-ok\n";
    let asset = b"companion asset contents\n";
    let script_sha = sha256_hex(script);
    let asset_sha = sha256_hex(asset);
    let script_url = format!(
        "{}/api/skills/acme/pack-skill/files/scripts/run.sh",
        server.base_url()
    );
    let asset_url = format!(
        "{}/api/skills/acme/pack-skill/files/assets/data.txt",
        server.base_url()
    );

    register_skill(
        &routes,
        "acme/pack-skill",
        safe_metadata("acme/pack-skill"),
        bundle_json(
            "acme/pack-skill",
            vec![
                inline_entry_with_sha("SKILL.md", &skill_md),
                json!({
                    "path": "scripts/run.sh",
                    "url": script_url,
                    "sha256": script_sha,
                    "size_bytes": script.len(),
                    "storage": "r2",
                }),
                // No inline content, no URL in the bundle: adapter resolves via manifest.
                json!({
                    "path": "assets/data.txt",
                    "storage": "r2",
                }),
            ],
        ),
    );
    set_route(
        &routes,
        "/api/skills/acme/pack-skill/bundle?format=manifest",
        FakeResponse::json(json!({
            "slug": "acme/pack-skill",
            "files": [
                {"path": "SKILL.md", "sha256": null, "url": format!("{}/api/skills/acme/pack-skill/raw", server.base_url())},
                {"path": "scripts/run.sh", "sha256": script_sha, "size_bytes": script.len(), "url": script_url},
                {"path": "assets/data.txt", "sha256": asset_sha, "size_bytes": asset.len(), "url": asset_url},
            ]
        })),
    );
    set_route(
        &routes,
        "/api/skills/acme/pack-skill/files/scripts/run.sh",
        FakeResponse::bytes(script.to_vec()),
    );
    set_route(
        &routes,
        "/api/skills/acme/pack-skill/files/assets/data.txt",
        FakeResponse::bytes(asset.to_vec()),
    );

    let output = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/pack-skill"],
    );
    assert!(
        output.status.success(),
        "pack install failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let link = ws.join(".agents/skills/pack-skill");
    assert_eq!(fs::read(link.join("SKILL.md")).unwrap(), skill_md);
    assert_eq!(fs::read(link.join("scripts/run.sh")).unwrap(), script);
    assert_eq!(fs::read(link.join("assets/data.txt")).unwrap(), asset);

    let manifest = parse_toml_file(&env.reality_manifest_path("work"));
    assert_eq!(manifest["skills"][0]["name"].as_str(), Some("pack-skill"));
    let content_hash = manifest["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(content_hash.starts_with("sha256:"));

    let requests = server.requests();
    assert_only_get_requests(&requests);
    let targets = request_targets(&requests);
    assert!(targets.contains(&"/api/skills/acme/pack-skill".to_string()));
    assert!(targets.contains(&"/api/skills/acme/pack-skill/bundle?format=json".to_string()));
    assert!(targets.contains(&"/api/skills/acme/pack-skill/bundle?format=manifest".to_string()));
    assert!(targets.contains(&"/api/skills/acme/pack-skill/files/scripts/run.sh".to_string()));
    assert!(targets.contains(&"/api/skills/acme/pack-skill/files/assets/data.txt".to_string()));
    assert!(
        !targets.iter().any(|target| target.contains("/install")
            || target.contains("/deps")
            || target.contains("/raw")
            || target.contains("/v1/")
            || target.contains("/api/search")),
        "unexpected provider endpoint requested: {targets:?}"
    );
}

#[test]
fn install_supports_explicit_reality_and_global_scope() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("app");
    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    let (server, routes) = dynamic_server();
    let skill_md = skill_md_bytes("scoped-skill", "Scoped provider skill", "# Scoped");
    register_skill(
        &routes,
        "acme/scoped-skill",
        safe_metadata("acme/scoped-skill"),
        bundle_json(
            "acme/scoped-skill",
            vec![inline_entry("SKILL.md", &skill_md)],
        ),
    );

    // Explicit --reality works from an unbound workspace and does not project there.
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/scoped-skill", "--reality", "alpha"],
    );
    assert!(
        out.status.success(),
        "explicit reality install failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!is_symlink(&ws.join(".agents/skills/scoped-skill")));
    let alpha = parse_toml_file(&env.reality_manifest_path("alpha"));
    assert_eq!(alpha["skills"][0]["name"].as_str(), Some("scoped-skill"));
    assert_eq!(
        alpha["skills"][0]["source"]["kind"].as_str(),
        Some("provider")
    );
    assert_eq!(
        parse_toml_file(&env.reality_manifest_path("beta"))["skills"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );

    // --global targets the Global Scope Current Reality and projects into global agent dirs.
    env.rlt()
        .args(["shift", "beta", "--global"])
        .assert()
        .success();
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/scoped-skill", "--global"],
    );
    assert!(
        out.status.success(),
        "global install failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let beta = parse_toml_file(&env.reality_manifest_path("beta"));
    assert_eq!(beta["skills"][0]["name"].as_str(), Some("scoped-skill"));
    let global_link = env.home.join(".agents/skills/scoped-skill");
    assert!(is_symlink(&global_link));
    assert_eq!(fs::read(global_link.join("SKILL.md")).unwrap(), skill_md);
    let global_packages = env
        .rlt()
        .args(["packages", "--global", "--json"])
        .assert()
        .success();
    let parsed = parse_json(&global_packages.get_output().stdout);
    assert_eq!(parsed[0]["name"], "scoped-skill");
    assert_eq!(parsed[0]["provider"], "skillmd");
}

#[test]
fn provider_flags_unknown_provider_and_invalid_locators_fail_clearly_without_requests() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, _routes) = dynamic_server();
    let base = server.base_url();

    for (args, needle) in [
        (
            vec!["install", "skillmd:acme/single", "--editable"],
            "--editable",
        ),
        (vec!["install", "skillmd:acme/single", "--all"], "--all"),
        (vec!["install", "other:acme/single"], "skillmd"),
        (
            vec!["install", "other:acme/single"],
            "unknown Skill Provider",
        ),
    ] {
        let out = run_install(&env, &base, &ws, &args);
        assert!(!out.status.success(), "expected failure for {args:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(needle),
            "expected stderr for {args:?} to contain '{needle}', got:\n{stderr}"
        );
    }

    let invalid_locators = [
        "skillmd:",
        "skillmd:acme",
        "skillmd:acme/single/extra",
        "skillmd:/single",
        "skillmd:acme/",
        "skillmd:acme//single",
        "skillmd:acme/..",
        "skillmd:../single",
        "skillmd:acme/single?x=1",
        "skillmd:acme/single#frag",
        "skillmd:acme name/single",
        "skillmd:acme/single\n",
        "skillmd:acme/sin\tgle",
        "skillmd:acme\\single",
        "skillmd:acme/sin%2Fgle",
    ];
    for locator in invalid_locators {
        let out = run_install(&env, &base, &ws, &["install", locator]);
        assert!(!out.status.success(), "expected failure for '{locator:?}'");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("invalid Skill Provider locator") || stderr.contains("locator"),
            "expected locator error for '{locator:?}', got:\n{stderr}"
        );
    }

    assert!(
        server.requests().is_empty(),
        "invalid provider invocations must fail before any HTTP request: {:?}",
        request_targets(&server.requests())
    );
}

#[test]
fn risky_noninteractive_install_requires_allow_untrusted_and_leaves_state_untouched() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let skill_md = skill_md_bytes("risky-skill", "Risky provider skill", "# Risky");
    register_skill(
        &routes,
        "acme/risky-skill",
        metadata_json(
            "acme/risky-skill",
            false,
            Some("Apache-2.0"),
            &["executes_scripts", "network_calls"],
            Some("caution"),
            &[],
        ),
        bundle_json(
            "acme/risky-skill",
            vec![inline_entry("SKILL.md", &skill_md)],
        ),
    );

    let data_before = snapshot_tree(&env.data_home);
    let ws_before = snapshot_tree(&ws);

    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/risky-skill"],
    );
    assert!(
        !out.status.success(),
        "risky install should fail without flag"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("--allow-untrusted"),
        "stderr should suggest --allow-untrusted, got:\n{stderr}"
    );
    assert!(
        stderr.contains("risky") || stderr.contains("caution"),
        "stderr should explain risk, got:\n{stderr}"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    for expected in [
        "provider: skillmd",
        "locator: acme/risky-skill",
        "verified: false",
        "license: Apache-2.0",
        "ai_audit_verdict: caution",
        "executes_scripts",
        "network_calls",
    ] {
        assert!(
            stdout.contains(expected),
            "metadata summary should be displayed before consent; missing '{expected}' in:\n{stdout}"
        );
    }
    assert_eq!(
        snapshot_tree(&env.data_home),
        data_before,
        "declined/failed risky install must not mutate data/store"
    );
    assert_eq!(
        snapshot_tree(&ws),
        ws_before,
        "declined/failed risky install must not mutate workspace projection"
    );

    // Explicit --allow-untrusted commits the risky package.
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/risky-skill", "--allow-untrusted"],
    );
    assert!(
        out.status.success(),
        "risky install with --allow-untrusted failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(is_symlink(&ws.join(".agents/skills/risky-skill")));
    let packages_out = env
        .rlt()
        .current_dir(&ws)
        .args(["packages", "--json"])
        .assert()
        .success();
    let packages = parse_json(&packages_out.get_output().stdout);
    assert_eq!(
        packages[0]["provenance"]["security_flags"],
        json!(["executes_scripts", "network_calls"])
    );
    assert_eq!(packages[0]["provenance"]["ai_audit_verdict"], "caution");
    assert_eq!(packages[0]["provenance"]["verified"], false);
    assert_eq!(packages[0]["provenance"]["license"], "Apache-2.0");
}

#[test]
fn missing_audit_verdict_or_flags_alone_define_risk() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let missing_verdict_md = skill_md_bytes("no-verdict", "No audit verdict", "# No verdict");
    register_skill(
        &routes,
        "acme/no-verdict",
        metadata_json("acme/no-verdict", true, Some("MIT"), &[], None, &[]),
        bundle_json(
            "acme/no-verdict",
            vec![inline_entry("SKILL.md", &missing_verdict_md)],
        ),
    );
    let flagged_md = skill_md_bytes("flagged", "Flagged but pass", "# Flagged");
    register_skill(
        &routes,
        "acme/flagged",
        metadata_json(
            "acme/flagged",
            true,
            Some("MIT"),
            &["reads_secrets"],
            Some("pass"),
            &[],
        ),
        bundle_json("acme/flagged", vec![inline_entry("SKILL.md", &flagged_md)]),
    );

    let before = snapshot_tree(&env.data_home);
    for locator in ["skillmd:acme/no-verdict", "skillmd:acme/flagged"] {
        let out = run_install(&env, &server.base_url(), &ws, &["install", locator]);
        assert!(!out.status.success(), "{locator} should be risky");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("--allow-untrusted"),
            "expected --allow-untrusted suggestion for {locator}: {stderr}"
        );
    }
    assert_eq!(snapshot_tree(&env.data_home), before);
}

#[test]
fn deps_are_warned_about_never_installed_and_never_fetched() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let skill_md = skill_md_bytes("deps-skill", "Declares deps", "# Deps");
    register_skill(
        &routes,
        "acme/deps-skill",
        metadata_json(
            "acme/deps-skill",
            true,
            Some("MIT"),
            &[],
            Some("pass"),
            &["acme/dependency-skill"],
        ),
        bundle_json("acme/deps-skill", vec![inline_entry("SKILL.md", &skill_md)]),
    );

    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/deps-skill"],
    );
    assert!(
        out.status.success(),
        "safe install with deps failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        combined.contains("acme/dependency-skill"),
        "deps warning should mention declared dependency:\n{combined}"
    );
    assert!(
        combined.contains("does not install") || combined.contains("warning"),
        "deps warning should be displayed:\n{combined}"
    );

    let manifest = parse_toml_file(&env.reality_manifest_path("work"));
    let skills = manifest["skills"].as_array().unwrap();
    assert_eq!(skills.len(), 1, "dependencies must not be auto-installed");
    assert_eq!(skills[0]["name"].as_str(), Some("deps-skill"));
    let dependencies: Vec<&str> = skills[0]["source"]["dependencies"]
        .as_array()
        .expect("dependencies array")
        .iter()
        .map(|value| value.as_str().expect("dependency string"))
        .collect();
    assert_eq!(dependencies, vec!["acme/dependency-skill"]);

    let requests = server.requests();
    assert_only_get_requests(&requests);
    let targets = request_targets(&requests);
    assert_eq!(
        targets,
        vec![
            "/api/skills/acme/deps-skill".to_string(),
            "/api/skills/acme/deps-skill/bundle?format=json".to_string(),
        ]
    );
}

#[test]
fn invalid_packages_fail_atomically_before_any_store_or_reality_mutation() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let data_before = snapshot_tree(&env.data_home);
    let ws_before = snapshot_tree(&ws);

    // Each case uses a unique locator so routes do not collide.
    struct Case {
        name: String,
        metadata: Value,
        bundle: Value,
        stderr_needles: Vec<&'static str>,
    }

    let valid = skill_md_bytes("case-skill", "Case skill", "# Case");
    let mut cases = Vec::new();

    let bad_skill_md = b"---\nname: case-skill\n---\n\nMissing description.\n".to_vec();
    cases.push(Case {
        name: "missing-description".to_string(),
        metadata: safe_metadata("acme/missing-description"),
        bundle: bundle_json(
            "acme/missing-description",
            vec![inline_entry("SKILL.md", &bad_skill_md)],
        ),
        stderr_needles: vec!["description", "SKILL.md"],
    });

    let bad_name_md = skill_md_bytes("-bad-name", "Starts with dash", "# Bad name");
    cases.push(Case {
        name: "invalid-name".to_string(),
        metadata: safe_metadata("acme/invalid-name"),
        bundle: bundle_json(
            "acme/invalid-name",
            vec![inline_entry("SKILL.md", &bad_name_md)],
        ),
        stderr_needles: vec!["invalid skill name", "-bad-name"],
    });

    cases.push(Case {
        name: "missing-skill-md".to_string(),
        metadata: safe_metadata("acme/missing-skill-md"),
        bundle: bundle_json(
            "acme/missing-skill-md",
            vec![inline_entry("README.md", b"not a skill")],
        ),
        stderr_needles: vec!["SKILL.md"],
    });

    for (case_name, bad_path) in [
        ("traversal", "../escape.txt"),
        ("absolute", "/tmp/escape.txt"),
        ("backslash", "dir\\escape.txt"),
        ("dot-segment", "./escape.txt"),
        ("control", "dir/\u{0001}escape.txt"),
        ("git-dir", ".git/config"),
    ] {
        let locator = format!("acme/path-{case_name}");
        cases.push(Case {
            name: format!("path-{case_name}"),
            metadata: safe_metadata(&locator),
            bundle: bundle_json(
                &locator,
                vec![
                    inline_entry("SKILL.md", &valid),
                    inline_entry(bad_path, b"evil"),
                ],
            ),
            stderr_needles: vec!["unsafe path"],
        });
    }

    let elf_md = skill_md_bytes("binary-skill", "Binary payload", "# Binary");
    let elf_payload = b"\x7fELF\x02\x01\x01\x00rest-of-binary".to_vec();
    cases.push(Case {
        name: "binary-elf".to_string(),
        metadata: safe_metadata("acme/binary-elf"),
        bundle: bundle_json(
            "acme/binary-elf",
            vec![
                inline_entry("SKILL.md", &elf_md),
                inline_entry("scripts/tool", &elf_payload),
            ],
        ),
        stderr_needles: vec!["binary", "scripts/tool"],
    });
    let exe_payload = b"arbitrary program bytes".to_vec();
    cases.push(Case {
        name: "binary-exe".to_string(),
        metadata: safe_metadata("acme/binary-exe"),
        bundle: bundle_json(
            "acme/binary-exe",
            vec![
                inline_entry("SKILL.md", &elf_md),
                inline_entry("bin/tool.exe", &exe_payload),
            ],
        ),
        stderr_needles: vec!["binary", "bin/tool.exe"],
    });

    let hash_md = skill_md_bytes("hash-skill", "Hash mismatch", "# Hash");
    cases.push(Case {
        name: "sha-mismatch".to_string(),
        metadata: safe_metadata("acme/sha-mismatch"),
        bundle: bundle_json(
            "acme/sha-mismatch",
            vec![json!({
                "path": "SKILL.md",
                "content_base64": base64_encode(&hash_md),
                "sha256": sha256_hex(b"different content"),
                "size_bytes": hash_md.len(),
            })],
        ),
        stderr_needles: vec!["sha256 mismatch", "SKILL.md"],
    });
    cases.push(Case {
        name: "size-mismatch".to_string(),
        metadata: safe_metadata("acme/size-mismatch"),
        bundle: bundle_json(
            "acme/size-mismatch",
            vec![json!({
                "path": "SKILL.md",
                "content_base64": base64_encode(&hash_md),
                "sha256": sha256_hex(&hash_md),
                "size_bytes": hash_md.len() + 1,
            })],
        ),
        stderr_needles: vec!["size mismatch", "SKILL.md"],
    });

    let symlink_md = skill_md_bytes("symlink-skill", "Symlink payload", "# Symlink");
    cases.push(Case {
        name: "symlink-entry".to_string(),
        metadata: safe_metadata("acme/symlink-entry"),
        bundle: bundle_json(
            "acme/symlink-entry",
            vec![
                inline_entry("SKILL.md", &symlink_md),
                json!({
                    "path": "link.txt",
                    "content_base64": base64_encode(b"target"),
                    "is_symlink": true,
                }),
            ],
        ),
        stderr_needles: vec!["symlink", "link.txt"],
    });

    // 200 files total is allowed, 201 is rejected by the file-count limit.
    let mut too_many_files = vec![inline_entry(
        "SKILL.md",
        &skill_md_bytes("too-many", "Too many files", "# Many"),
    )];
    for index in 0..200 {
        too_many_files.push(inline_entry(&format!("assets/file-{index}.txt"), b"x"));
    }
    cases.push(Case {
        name: "too-many-files".to_string(),
        metadata: safe_metadata("acme/too-many-files"),
        bundle: bundle_json("acme/too-many-files", too_many_files),
        stderr_needles: vec!["200 files"],
    });

    for case in cases {
        let locator = format!("acme/{}", case.name);
        register_skill(&routes, &locator, case.metadata, case.bundle);
        let out = run_install(
            &env,
            &server.base_url(),
            &ws,
            &["install", &format!("skillmd:{locator}")],
        );
        assert!(!out.status.success(), "case '{}' should fail", case.name);
        let stderr = String::from_utf8_lossy(&out.stderr);
        for needle in &case.stderr_needles {
            assert!(
                stderr.contains(needle),
                "case '{}' stderr missing '{needle}':\n{stderr}",
                case.name
            );
        }
        assert_eq!(
            snapshot_tree(&env.data_home),
            data_before,
            "case '{}' must not mutate data/store state",
            case.name
        );
        assert_eq!(
            snapshot_tree(&ws),
            ws_before,
            "case '{}' must not mutate workspace projection",
            case.name
        );
    }
}

#[test]
fn package_assets_allow_colon_paths_and_binary_files() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let skill_md = skill_md_bytes("asset-skill", "Asset provider skill", "# Assets");
    let font = b"\0wOF2\x00\x01binary-font\x00\xff".to_vec();
    let archive = b"PK\x03\x04\x00\x00zipdata\x00".to_vec();
    let pdf = b"%PDF-1.7\x00binary\x00".to_vec();
    let image = b"\x89PNG\r\n\x1a\n\x00\x00image".to_vec();
    let colon_data = b"colon-path-data".to_vec();
    register_skill(
        &routes,
        "acme/asset-skill",
        safe_metadata("acme/asset-skill"),
        bundle_json(
            "acme/asset-skill",
            vec![
                inline_entry_with_sha("SKILL.md", &skill_md),
                inline_entry_with_sha("assets/font.woff2", &font),
                inline_entry_with_sha("assets/archive.zip", &archive),
                inline_entry_with_sha("assets/doc.pdf", &pdf),
                inline_entry_with_sha("assets/image.png", &image),
                inline_entry_with_sha("assets/time:12:00.txt", &colon_data),
            ],
        ),
    );

    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/asset-skill"],
    );
    assert!(
        out.status.success(),
        "colon paths and binary assets should be accepted: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let manifest = parse_toml_file(&env.reality_manifest_path("work"));
    let content_hash = manifest["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap();
    let store = store_dir_for(&env, "asset-skill", content_hash);
    assert_eq!(fs::read(store.join("SKILL.md")).unwrap(), skill_md);
    assert_eq!(fs::read(store.join("assets/font.woff2")).unwrap(), font);
    assert_eq!(fs::read(store.join("assets/archive.zip")).unwrap(), archive);
    assert_eq!(fs::read(store.join("assets/doc.pdf")).unwrap(), pdf);
    assert_eq!(fs::read(store.join("assets/image.png")).unwrap(), image);
    assert_eq!(
        fs::read(store.join("assets/time:12:00.txt")).unwrap(),
        colon_data
    );
    assert_only_get_requests(&server.requests());
}

#[test]
fn blank_security_flags_are_not_risky_and_do_not_block_install() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let skill_md = skill_md_bytes("blank-flags", "Blank flags skill", "# Blank flags");
    register_skill(
        &routes,
        "acme/blank-flags",
        metadata_json(
            "acme/blank-flags",
            true,
            Some("MIT"),
            &["", "   "],
            Some("pass"),
            &[],
        ),
        bundle_json(
            "acme/blank-flags",
            vec![inline_entry("SKILL.md", &skill_md)],
        ),
    );

    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/blank-flags", "--json"],
    );
    assert!(
        out.status.success(),
        "blank security flags must not require consent: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload = parse_json(&out.stdout);
    assert_eq!(payload["risky"], false);
    assert_eq!(payload["provenance"]["security_flags"], json!([]));
    let packages = env
        .rlt()
        .args(["packages", "--reality", "work", "--json"])
        .assert()
        .success();
    let packages = parse_json(&packages.get_output().stdout);
    assert_eq!(packages[0]["provenance"]["security_flags"], json!([]));
}

#[test]
fn package_total_size_limit_rejects_oversized_packages_atomically() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let skill_md = skill_md_bytes("oversized", "Oversized skill", "# Oversized");
    let oversized = vec![b'a'; MAX_PACKAGE_BYTES + 1];
    register_skill(
        &routes,
        "acme/oversized",
        safe_metadata("acme/oversized"),
        bundle_json(
            "acme/oversized",
            vec![
                inline_entry("SKILL.md", &skill_md),
                inline_entry("big.txt", &oversized),
            ],
        ),
    );
    let before = snapshot_tree(&env.data_home);
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/oversized"],
    );
    assert!(
        !out.status.success(),
        "oversized package should be rejected"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("20 MB") || stderr.contains("exceeds"),
        "oversized error should mention size limit:\n{stderr}"
    );
    assert_eq!(snapshot_tree(&env.data_home), before);
}

#[test]
fn fetched_file_hash_and_size_mismatches_are_rejected_atomically() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let before = snapshot_tree(&env.data_home);

    let skill_md = skill_md_bytes("fetch-skill", "Fetched file skill", "# Fetch");
    let good_content = b"echo ok\n";
    let wrong_content = b"echo evil\n";
    let good_sha = sha256_hex(good_content);

    // Hash mismatch on a fetched file.
    register_skill(
        &routes,
        "acme/fetch-hash",
        safe_metadata("acme/fetch-hash"),
        bundle_json(
            "acme/fetch-hash",
            vec![
                inline_entry("SKILL.md", &skill_md),
                json!({
                    "path": "scripts/run.sh",
                    "url": format!("{}/api/skills/acme/fetch-hash/files/scripts/run.sh", server.base_url()),
                    "sha256": good_sha,
                    "size_bytes": good_content.len(),
                }),
            ],
        ),
    );
    set_route(
        &routes,
        "/api/skills/acme/fetch-hash/files/scripts/run.sh",
        FakeResponse::bytes(wrong_content.to_vec()),
    );
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/fetch-hash"],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("sha256 mismatch"), "stderr:\n{stderr}");
    assert_eq!(snapshot_tree(&env.data_home), before);

    // Size mismatch on a fetched file with correct hash.
    register_skill(
        &routes,
        "acme/fetch-size",
        safe_metadata("acme/fetch-size"),
        bundle_json(
            "acme/fetch-size",
            vec![
                inline_entry("SKILL.md", &skill_md),
                json!({
                    "path": "scripts/run.sh",
                    "url": format!("{}/api/skills/acme/fetch-size/files/scripts/run.sh", server.base_url()),
                    "sha256": good_sha,
                    "size_bytes": good_content.len(),
                }),
            ],
        ),
    );
    set_route(
        &routes,
        "/api/skills/acme/fetch-size/files/scripts/run.sh",
        FakeResponse::bytes(b"echo ok extra\n".to_vec()),
    );
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/fetch-size"],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("mismatch") || stderr.contains("size"),
        "stderr:\n{stderr}"
    );
    assert_eq!(snapshot_tree(&env.data_home), before);

    let requests = server.requests();
    assert_only_get_requests(&requests);
}

#[test]
fn http_404_and_malformed_responses_fail_clearly_without_mutation() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let before = snapshot_tree(&env.data_home);

    // Metadata 404 (no route registered).
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/missing"],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("metadata") && stderr.contains("404"),
        "stderr:\n{stderr}"
    );
    assert_eq!(snapshot_tree(&env.data_home), before);

    // Malformed metadata JSON.
    set_route(
        &routes,
        "/api/skills/acme/bad-metadata",
        FakeResponse {
            status: 200,
            content_type: "application/json".to_string(),
            body: b"{not json".to_vec(),
            headers: Vec::new(),
        },
    );
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/bad-metadata"],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("malformed") && stderr.contains("metadata"),
        "stderr:\n{stderr}"
    );
    assert_eq!(snapshot_tree(&env.data_home), before);

    // Bundle 404.
    set_route(
        &routes,
        "/api/skills/acme/bundle-missing",
        FakeResponse::json(safe_metadata("acme/bundle-missing")),
    );
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/bundle-missing"],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("bundle") && stderr.contains("404"),
        "stderr:\n{stderr}"
    );
    assert_eq!(snapshot_tree(&env.data_home), before);

    // Malformed bundle JSON.
    register_skill(
        &routes,
        "acme/bad-bundle",
        safe_metadata("acme/bad-bundle"),
        json!({"unexpected": true}),
    );
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/bad-bundle"],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("malformed") && stderr.contains("bundle"),
        "stderr:\n{stderr}"
    );
    assert_eq!(snapshot_tree(&env.data_home), before);

    // HTTP 500 on bundle.
    set_route(
        &routes,
        "/api/skills/acme/bundle-error",
        FakeResponse::json(safe_metadata("acme/bundle-error")),
    );
    set_route(
        &routes,
        "/api/skills/acme/bundle-error/bundle?format=json",
        FakeResponse::status_bytes(500, "server error"),
    );
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/bundle-error"],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("HTTP 500"), "stderr:\n{stderr}");
    assert_eq!(snapshot_tree(&env.data_home), before);

    let requests = server.requests();
    assert_only_get_requests(&requests);
    for request in &requests {
        assert!(
            request.target.starts_with("/api/skills/acme/"),
            "unexpected endpoint: {}",
            request.target
        );
        assert!(
            !request.target.contains("/install") && !request.target.contains("/deps"),
            "unexpected endpoint: {}",
            request.target
        );
    }
}

#[test]
fn duplicate_skill_names_are_rejected_within_one_reality_but_allowed_across_realities() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let first_md = skill_md_bytes("same-name", "First provider copy", "# First");
    let second_md = skill_md_bytes("same-name", "Second provider copy", "# Second");
    register_skill(
        &routes,
        "acme/first-copy",
        safe_metadata("acme/first-copy"),
        bundle_json("acme/first-copy", vec![inline_entry("SKILL.md", &first_md)]),
    );
    register_skill(
        &routes,
        "other/second-copy",
        safe_metadata("other/second-copy"),
        bundle_json(
            "other/second-copy",
            vec![inline_entry("SKILL.md", &second_md)],
        ),
    );

    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:acme/first-copy"],
    );
    assert!(
        out.status.success(),
        "first install failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let manifest_before = snapshot_tree(&env.data_home.join("reality/realities/work"));
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:other/second-copy"],
    );
    assert!(
        !out.status.success(),
        "duplicate name in same Reality should fail"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("already exists") || stderr.contains("duplicate"),
        "duplicate error should be clear:\n{stderr}"
    );
    assert_eq!(
        snapshot_tree(&env.data_home.join("reality/realities/work")),
        manifest_before
    );

    // Same skill name in a different Reality is allowed with different content.
    env.rlt().args(["create", "other"]).assert().success();
    let out = run_install(
        &env,
        &server.base_url(),
        &ws,
        &["install", "skillmd:other/second-copy", "--reality", "other"],
    );
    assert!(
        out.status.success(),
        "same name in another Reality should succeed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let other_manifest = parse_toml_file(&env.reality_manifest_path("other"));
    assert_eq!(
        other_manifest["skills"][0]["name"].as_str(),
        Some("same-name")
    );
    let other_hash = other_manifest["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap();
    let work_manifest = parse_toml_file(&env.reality_manifest_path("work"));
    let work_hash = work_manifest["skills"][0]["source"]["content_hash"]
        .as_str()
        .unwrap();
    assert_ne!(
        work_hash, other_hash,
        "different contents for same name should have distinct pinned hashes"
    );
}

#[test]
fn interactive_risky_install_prompts_in_pty_and_decline_rolls_back_everything() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let (server, routes) = dynamic_server();
    let skill_md = skill_md_bytes("prompt-skill", "Prompted provider skill", "# Prompt");
    register_skill(
        &routes,
        "acme/prompt-skill",
        metadata_json(
            "acme/prompt-skill",
            true,
            Some("MIT"),
            &["executes_scripts"],
            Some("pass"),
            &[],
        ),
        bundle_json(
            "acme/prompt-skill",
            vec![inline_entry("SKILL.md", &skill_md)],
        ),
    );

    let data_before = snapshot_tree(&env.data_home);
    let ws_before = snapshot_tree(&ws);

    // Real PTY invocation: declining the prompt must fail and roll back everything.
    let mut decline_cmd = env.rlt_std();
    decline_cmd
        .env("RLT_SKILLMD_API_BASE", server.base_url())
        .current_dir(&ws)
        .args(["install", "skillmd:acme/prompt-skill"]);
    let decline = run_in_pty(decline_cmd, "n\n", Duration::from_secs(15));
    assert!(
        !decline.success(),
        "declining risky install must fail:\n{}",
        decline.output
    );
    assert!(
        decline.output.contains("risky") && decline.output.contains("executes_scripts"),
        "prompt should describe the risk:\n{}",
        decline.output
    );
    assert!(
        decline.output.contains("declined"),
        "decline error should be clear:\n{}",
        decline.output
    );
    assert_eq!(
        snapshot_tree(&env.data_home),
        data_before,
        "interactive decline must leave no store/reality/binding state"
    );
    assert_eq!(
        snapshot_tree(&ws),
        ws_before,
        "interactive decline must leave workspace projection untouched"
    );

    // Accepting the PTY prompt installs and projects the risky package.
    let mut accept_cmd = env.rlt_std();
    accept_cmd
        .env("RLT_SKILLMD_API_BASE", server.base_url())
        .current_dir(&ws)
        .args(["install", "skillmd:acme/prompt-skill"]);
    let accept = run_in_pty(accept_cmd, "y\n", Duration::from_secs(15));
    assert!(
        accept.success(),
        "accepting risky install should succeed:\n{}",
        accept.output
    );
    assert!(
        accept.output.contains("risky") && accept.output.contains("executes_scripts"),
        "accept prompt should describe the risk:\n{}",
        accept.output
    );
    let manifest = parse_toml_file(&env.reality_manifest_path("work"));
    assert_eq!(manifest["skills"][0]["name"].as_str(), Some("prompt-skill"));
    assert!(env
        .data_home
        .join("reality/store/skills/prompt-skill")
        .is_dir());
    assert!(is_symlink(&ws.join(".agents/skills/prompt-skill")));

    // Explicit `--allow-untrusted` skips the prompt entirely, even on a TTY.
    env.rlt().args(["create", "skip-prompt"]).assert().success();
    let mut skip_cmd = env.rlt_std();
    skip_cmd
        .env("RLT_SKILLMD_API_BASE", server.base_url())
        .args([
            "install",
            "skillmd:acme/prompt-skill",
            "--reality",
            "skip-prompt",
            "--allow-untrusted",
        ]);
    let skip = run_in_pty(skip_cmd, "n\n", Duration::from_secs(15));
    assert!(
        skip.success(),
        "allow-untrusted should install without prompting:\n{}",
        skip.output
    );
    assert!(
        !skip.output.contains("Install anyway?"),
        "allow-untrusted must not prompt:\n{}",
        skip.output
    );
    let skip_manifest = parse_toml_file(&env.reality_manifest_path("skip-prompt"));
    assert_eq!(
        skip_manifest["skills"][0]["name"].as_str(),
        Some("prompt-skill")
    );
}

#[test]
fn local_editable_and_github_classification_remain_unchanged() {
    let env = TestEnv::new();
    let ws = setup_reality(&env);
    let skill_dir = env.workspaces_root.join("local-skill");
    fs::create_dir_all(&skill_dir).unwrap();
    fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: local-skill\ndescription: Local skill\n---\n\n# Local\n",
    )
    .unwrap();

    env.rlt()
        .current_dir(&ws)
        .args(["install", skill_dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("local-skill"));

    let editable_dir = env.workspaces_root.join("editable-skill");
    fs::create_dir_all(&editable_dir).unwrap();
    fs::write(
        editable_dir.join("SKILL.md"),
        "---\nname: editable-skill\ndescription: Editable skill\n---\n\n# Editable\n",
    )
    .unwrap();
    env.rlt()
        .current_dir(&ws)
        .args(["install", "-e", editable_dir.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("editable-skill"));
    assert_eq!(
        fs::read_link(ws.join(".agents/skills/editable-skill")).unwrap(),
        editable_dir.canonicalize().unwrap()
    );

    // Existing GitHub shorthand still classifies as Git (unreachable local remote fails as git,
    // not as an unknown Skill Provider).
    let out = env
        .rlt()
        .current_dir(&ws)
        .env("RLT_GIT_BASE_URL", "file:///nonexistent-remotes")
        .args(["install", "acme/missing-repo"])
        .output()
        .expect("run git shorthand install");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("git") || stderr.contains("repository"),
        "GitHub shorthand should retain Git error behavior:\n{stderr}"
    );
    assert!(!stderr.contains("Skill Provider"));
}
