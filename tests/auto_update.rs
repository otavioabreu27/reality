mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::archive;
use common::fake_release::{
    archive_for, assert_only_expected_release_requests, fake_rlt_script, host_target,
    manifest_json, manifest_target_path, publish_archive, publish_release, release_request_paths,
    release_request_paths_with_sum, release_target_path, request_targets, set_manifest,
};
use common::fake_skillmd::{assert_only_get_requests, dynamic_server, set_route, FakeResponse};
use common::host_tools;
use common::pty::{run_in_pty, PtyOutput};
use common::{
    retry_etxtbsy, TestEnv, AUTO_UPDATE_CHECK_INTERVAL_SECS, AUTO_UPDATE_LOCK_FILE,
    AUTO_UPDATE_STATE_FILE,
};
use serde_json::{json, Value};
use tempfile::TempDir;

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after unix epoch")
        .as_secs()
}

fn set_mode(path: &Path, mode: u32) {
    let mut permissions = fs::metadata(path).expect("metadata").permissions();
    permissions.set_mode(mode);
    fs::set_permissions(path, permissions).expect("chmod");
}

fn file_mode(path: &Path) -> u32 {
    fs::metadata(path).expect("metadata").permissions().mode() & 0o777
}

fn state_path(env: &TestEnv) -> PathBuf {
    env.data_home.join(AUTO_UPDATE_STATE_FILE)
}

fn write_raw_cache(env: &TestEnv, raw: &str) {
    let path = state_path(env);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create cache parent");
    }
    fs::write(&path, raw).expect("write cache");
}

fn cached_timestamp(env: &TestEnv) -> u64 {
    let raw = fs::read_to_string(state_path(env)).expect("cache file should exist");
    let value: Value = serde_json::from_str(&raw).expect("cache should be valid JSON");
    value["last_checked"]
        .as_u64()
        .expect("cache should contain last_checked timestamp")
}

fn write_config(env: &TestEnv, content: &str) {
    let dir = env.config_home.join("reality");
    fs::create_dir_all(&dir).expect("create config dir");
    fs::write(dir.join("config.toml"), content).expect("write config");
}

struct BinFixture {
    _tmp: TempDir,
    dir: PathBuf,
    bin: PathBuf,
    tools: PathBuf,
}

impl BinFixture {
    fn new() -> Self {
        let tmp = TempDir::new().expect("create binary fixture temp dir");
        let dir = tmp.path().join("bin");
        fs::create_dir_all(&dir).expect("create binary dir");
        let bin = dir.join("rlt");
        fs::copy(env!("CARGO_BIN_EXE_rlt"), &bin).expect("copy rlt binary under test");
        set_mode(&bin, 0o755);
        let required = host_tools::resolve_required_tools(&["tar", "xz", "sh"], "Auto-update");
        let tools = host_tools::create_tool_directory(&tmp.path().join("tools"), &required);
        Self {
            _tmp: tmp,
            dir,
            bin,
            tools,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        fs::read(&self.bin).expect("read copied rlt binary")
    }
}

fn base_command(fixture: &BinFixture, env: &TestEnv, base_url: &str) -> StdCommand {
    let mut command = StdCommand::new(&fixture.bin);
    command
        .env_clear()
        .env("HOME", &env.home)
        .env("XDG_CONFIG_HOME", &env.config_home)
        .env("XDG_DATA_HOME", &env.data_home)
        .env("PATH", &fixture.tools)
        .env("RLT_RELEASE_BASE_URL", base_url)
        .current_dir(&env.home);
    command
}

fn forced_command(fixture: &BinFixture, env: &TestEnv, base_url: &str) -> StdCommand {
    let mut command = base_command(fixture, env, base_url);
    command.env("RLT_AUTO_UPDATE_FORCE", "1");
    command
}

fn run_pty(mut command: StdCommand, args: &[&str]) -> PtyOutput {
    command.args(args);
    run_in_pty(command, "", Duration::from_secs(20))
}

fn run_output(mut command: StdCommand) -> std::process::Output {
    retry_etxtbsy(|| command.output(), "run auto-update test command")
}

fn assert_normal_list_run(output: &PtyOutput) {
    assert!(
        output.success(),
        "command should succeed:\n{}",
        output.output
    );
    assert!(
        output.output.contains("No realities found"),
        "original rlt command should run when auto-update is skipped/fails:\n{}",
        output.output
    );
}

fn assert_no_update_artifacts(fixture: &BinFixture, env: &TestEnv) {
    for entry in fs::read_dir(&fixture.dir).expect("read binary dir") {
        let name = entry.expect("binary dir entry").file_name();
        let name = name.to_string_lossy();
        assert!(
            !name.starts_with(".rlt.tmp."),
            "auto-update left a temp binary behind: {name}"
        );
    }
    let data_dir = env.data_home.join("reality");
    if let Ok(entries) = fs::read_dir(&data_dir) {
        for entry in entries {
            let name = entry.expect("data dir entry").file_name();
            let name = name.to_string_lossy();
            assert!(
                !name.starts_with(".rlt-update."),
                "auto-update left a temp directory behind: {name}"
            );
            assert!(
                !name.starts_with(".update-check.json.tmp."),
                "auto-update left a cache temp file behind: {name}"
            );
        }
    }
    assert!(
        !env.data_home.join(AUTO_UPDATE_LOCK_FILE).exists(),
        "auto-update left its lock file behind"
    );
}

#[test]
fn successful_update_replaces_binary_preserves_permissions_and_reexecs_with_same_args() {
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    set_mode(&fixture.bin, 0o751);
    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "NEW_REALITY_BINARY";
    let script = fake_rlt_script(marker);
    let published = publish_release(&routes, target, "v9.9.9", &script);

    let mut command = forced_command(&fixture, &env, &server.base_url());
    // Force must bypass both debug-build and CI gates; NO_COLOR must not affect eligibility.
    command.env("CI", "1").env("NO_COLOR", "1");
    let before = now_unix();
    let output = run_pty(command, &["rule", "list", "--global"]);

    assert!(
        output.success(),
        "updated invocation should succeed:\n{}",
        output.output
    );
    assert!(
        output.output.contains(marker),
        "new binary should run:\n{}",
        output.output
    );
    assert!(
        output.output.contains("args:rule list --global"),
        "re-exec should pass the same arguments:\n{}",
        output.output
    );
    assert!(
        output.output.contains("guard:1"),
        "re-exec should set the anti-loop guard:\n{}",
        output.output
    );
    assert_eq!(
        fs::read(&fixture.bin).expect("read replaced binary"),
        script.as_bytes(),
        "copied binary should be atomically replaced"
    );
    assert_eq!(
        file_mode(&fixture.bin),
        0o751,
        "replacement should preserve original executable permissions"
    );
    let cached = cached_timestamp(&env);
    assert!(
        cached >= before && cached <= now_unix() + 5,
        "cache should be written before re-exec"
    );

    let requests = server.requests();
    let allowed = release_request_paths(&published.archive_name);
    assert_only_expected_release_requests(&requests, &allowed);
    assert_eq!(request_targets(&requests).len(), 3);
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn fresh_cache_skips_network_request_without_updating() {
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    let original = fixture.bytes();
    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "FRESH_CACHE_MUST_NOT_RUN";
    publish_release(&routes, target, "v9.9.9", &fake_rlt_script(marker));
    write_raw_cache(&env, &format!("{{\"last_checked\":{}}}", now_unix()));

    let command = forced_command(&fixture, &env, &server.base_url());
    let output = run_pty(command, &["list"]);

    assert_normal_list_run(&output);
    assert!(!output.output.contains(marker));
    assert!(
        server.requests().is_empty(),
        "fresh cache must not issue a network request"
    );
    assert_eq!(fixture.bytes(), original);
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn corrupt_stale_and_future_cache_trigger_one_check_then_cache_suppresses_second_request() {
    let cases = [
        ("corrupt", "not valid json".to_string()),
        (
            "stale",
            format!(
                "{{\"last_checked\":{}}}",
                now_unix() - AUTO_UPDATE_CHECK_INTERVAL_SECS - 60
            ),
        ),
        (
            "future",
            format!("{{\"last_checked\":{}}}", now_unix() + 3600),
        ),
        ("unrelated", "{\"unrelated\":true}".to_string()),
        ("alias-key", format!("{{\"checked_at\":{}}}", now_unix())),
        (
            "string-timestamp",
            format!("{{\"last_checked\":\"{}\"}}", now_unix()),
        ),
    ];

    for (label, initial_cache) in cases {
        let env = TestEnv::new();
        let fixture = BinFixture::new();
        let original = fixture.bytes();
        let target = host_target();
        let (server, routes) = dynamic_server();
        publish_release(
            &routes,
            target,
            "v0.0.9",
            &fake_rlt_script("SHOULD_NOT_UPDATE"),
        );
        write_raw_cache(&env, &initial_cache);

        let first_command = forced_command(&fixture, &env, &server.base_url());
        let first = run_pty(first_command, &["list"]);
        assert_normal_list_run(&first);
        let requests_after_first = server.requests().len();
        assert_eq!(
            requests_after_first, 1,
            "{label}: one manifest request expected"
        );
        let cached = cached_timestamp(&env);
        assert!(
            cached >= now_unix().saturating_sub(5),
            "{label}: cache should be rewritten after the attempt"
        );
        assert_eq!(fixture.bytes(), original);

        let second_command = forced_command(&fixture, &env, &server.base_url());
        let second = run_pty(second_command, &["list"]);
        assert_normal_list_run(&second);
        assert_eq!(
            server.requests().len(),
            requests_after_first,
            "{label}: fresh cache should prevent a second network check"
        );
        assert_no_update_artifacts(&fixture, &env);
    }
}

#[test]
fn cache_write_failure_does_not_break_update_or_command_output() {
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    // Make the state path a directory so the atomic rename must fail.
    fs::create_dir_all(state_path(&env)).expect("create cache path as directory");
    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "UPDATED_DESPITE_CACHE_FAILURE";
    let script = fake_rlt_script(marker);
    let published = publish_release(&routes, target, "v9.9.9", &script);

    let command = forced_command(&fixture, &env, &server.base_url());
    let output = run_pty(command, &["list"]);

    assert!(
        output.success(),
        "command should succeed:\n{}",
        output.output
    );
    assert!(
        output.output.contains(marker),
        "update should still apply:\n{}",
        output.output
    );
    assert_eq!(fs::read(&fixture.bin).unwrap(), script.as_bytes());
    let allowed = release_request_paths(&published.archive_name);
    assert_only_expected_release_requests(&server.requests(), &allowed);
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn unwritable_data_directory_skips_update_silently() {
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    let original = fixture.bytes();
    let data_dir = env.data_home.join("reality");
    fs::create_dir_all(&data_dir).expect("create data dir");
    set_mode(&data_dir, 0o555);

    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "UNWRITABLE_DATA_MUST_NOT_RUN";
    publish_release(&routes, target, "v9.9.9", &fake_rlt_script(marker));

    let command = forced_command(&fixture, &env, &server.base_url());
    let output = run_pty(command, &["list"]);
    set_mode(&data_dir, 0o755);

    assert_normal_list_run(&output);
    assert!(!output.output.contains(marker));
    assert_eq!(fixture.bytes(), original);
    assert!(
        server.requests().is_empty(),
        "lock failure should skip the update before any network request"
    );
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn read_only_binary_directory_skips_update_safely() {
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    let original = fixture.bytes();
    set_mode(&fixture.dir, 0o555);

    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "READ_ONLY_BINARY_MUST_NOT_RUN";
    let script = fake_rlt_script(marker);
    publish_release(&routes, target, "v9.9.9", &script);

    let command = forced_command(&fixture, &env, &server.base_url());
    let output = run_pty(command, &["list"]);
    set_mode(&fixture.dir, 0o755);

    assert_normal_list_run(&output);
    assert!(!output.output.contains(marker));
    assert_eq!(
        fixture.bytes(),
        original,
        "read-only binary must remain intact"
    );
    assert!(
        state_path(&env).is_file(),
        "check attempt should still be cached"
    );
    let requests = server.requests();
    assert_only_get_requests(&requests);
    assert_eq!(
        request_targets(&requests).first().map(String::as_str),
        Some(manifest_target_path().as_str())
    );
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn non_newer_prerelease_and_malformed_manifests_are_skipped() {
    let cases: Vec<(&str, FakeResponse)> = vec![
        ("older", FakeResponse::json(manifest_json("v0.0.9", false))),
        (
            "equal",
            FakeResponse::json(manifest_json(
                &format!("v{}", env!("CARGO_PKG_VERSION")),
                false,
            )),
        ),
        (
            "prerelease-flag",
            FakeResponse::json(manifest_json("v9.9.9", true)),
        ),
        (
            "prerelease-tag",
            FakeResponse::json(manifest_json("v9.9.9-rc.1", false)),
        ),
        (
            "unparseable-tag",
            FakeResponse::json(manifest_json("nightly", false)),
        ),
        (
            "missing-tag",
            FakeResponse::json(json!({"announcement_is_prerelease": false})),
        ),
        (
            "malformed-json",
            FakeResponse {
                status: 200,
                content_type: "application/json".to_string(),
                body: b"{not valid json".to_vec(),
                headers: Vec::new(),
            },
        ),
    ];

    for (label, response) in cases {
        let env = TestEnv::new();
        let fixture = BinFixture::new();
        let original = fixture.bytes();
        let (server, routes) = dynamic_server();
        let manifest_path = manifest_target_path();
        set_route(&routes, &manifest_path, response);

        let command = forced_command(&fixture, &env, &server.base_url());
        let output = run_pty(command, &["list"]);

        assert_normal_list_run(&output);
        assert_eq!(
            fixture.bytes(),
            original,
            "{label}: binary must stay intact"
        );
        let requests = server.requests();
        assert_eq!(
            requests.len(),
            1,
            "{label}: only the manifest should be requested, got {:?}",
            request_targets(&requests)
        );
        assert_eq!(requests[0].target, manifest_path, "{label}");
        assert_only_get_requests(&requests);
        assert!(
            state_path(&env).is_file(),
            "{label}: check attempt should be cached"
        );
        assert_no_update_artifacts(&fixture, &env);
    }
}

#[test]
fn follows_bounded_redirects_for_manifest_and_archive() {
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "REDIRECTED_UPDATE";
    let script = fake_rlt_script(marker);
    let published = publish_release(&routes, target, "v9.9.9", &script);

    let standard_manifest = manifest_target_path();
    let mirror_manifest = "/mirror/dist-manifest.json".to_string();
    let standard_archive = release_target_path(&published.archive_name);
    let mirror_archive = format!("/mirror/{}", published.archive_name);

    set_route(
        &routes,
        &standard_manifest,
        FakeResponse::redirect(302, &mirror_manifest),
    );
    set_route(
        &routes,
        &mirror_manifest,
        FakeResponse::json(manifest_json("v9.9.9", false)),
    );
    set_route(
        &routes,
        &standard_archive,
        FakeResponse::redirect(301, format!("{}{}", server.base_url(), mirror_archive)),
    );
    set_route(
        &routes,
        &mirror_archive,
        FakeResponse::bytes(published.archive_bytes.clone()),
    );

    let command = forced_command(&fixture, &env, &server.base_url());
    let output = run_pty(command, &["list"]);

    assert!(
        output.success(),
        "redirected update should succeed:\n{}",
        output.output
    );
    assert!(
        output.output.contains(marker),
        "new binary should run:\n{}",
        output.output
    );
    assert_eq!(fs::read(&fixture.bin).unwrap(), script.as_bytes());
    let requests = server.requests();
    let mut allowed = release_request_paths(&published.archive_name);
    allowed.extend([mirror_manifest, mirror_archive]);
    assert_only_expected_release_requests(&requests, &allowed);
    assert_eq!(requests.len(), 5);
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn redirect_loop_and_unsupported_redirect_scheme_abort_safely() {
    // Redirect loop must stop after the bounded hop cap.
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    let original = fixture.bytes();
    let (server, routes) = dynamic_server();
    let manifest_path = manifest_target_path();
    set_route(
        &routes,
        &manifest_path,
        FakeResponse::redirect(302, "/loop"),
    );
    set_route(&routes, "/loop", FakeResponse::redirect(302, "/loop"));
    let command = forced_command(&fixture, &env, &server.base_url());
    let output = run_pty(command, &["list"]);
    assert_normal_list_run(&output);
    assert_eq!(fixture.bytes(), original);
    let requests = server.requests();
    assert!(
        (2..=8).contains(&requests.len()),
        "redirect loop should stop after a bounded number of hops, got {}",
        requests.len()
    );
    assert_only_get_requests(&requests);
    assert!(state_path(&env).is_file());
    assert_no_update_artifacts(&fixture, &env);

    // Unsupported redirect schemes must not be followed.
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    let original = fixture.bytes();
    let (server, routes) = dynamic_server();
    let manifest_path = manifest_target_path();
    set_route(
        &routes,
        &manifest_path,
        FakeResponse::redirect(302, "file:///etc/passwd"),
    );
    let command = forced_command(&fixture, &env, &server.base_url());
    let output = run_pty(command, &["list"]);
    assert_normal_list_run(&output);
    assert_eq!(fixture.bytes(), original);
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_only_get_requests(&requests);
    assert!(state_path(&env).is_file());
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn verifies_checksum_from_sha256_sum_fallback_when_sidecar_is_unavailable_or_empty() {
    for (label, sidecar_body) in [
        ("unavailable", None),
        ("empty", Some(Vec::new())),
        ("whitespace-only", Some(b" \n\t\n".to_vec())),
    ] {
        let env = TestEnv::new();
        let fixture = BinFixture::new();
        let target = host_target();
        let (server, routes) = dynamic_server();
        let marker = "SUM_FALLBACK_UPDATE";
        let script = fake_rlt_script(marker);
        set_manifest(&routes, "v9.9.9", false);
        let archive_bytes = archive_for(target, &script);
        let published = publish_archive(&routes, target, archive_bytes, false, true);
        if let Some(body) = sidecar_body {
            set_route(
                &routes,
                &release_target_path(&format!("{}.sha256", published.archive_name)),
                FakeResponse::bytes(body),
            );
        }

        let command = forced_command(&fixture, &env, &server.base_url());
        let output = run_pty(command, &["list"]);

        assert!(
            output.success(),
            "{label}: sum fallback update should succeed:\n{}",
            output.output
        );
        assert!(output.output.contains(marker), "{label}");
        assert_eq!(
            fs::read(&fixture.bin).unwrap(),
            script.as_bytes(),
            "{label}"
        );
        let requests = server.requests();
        let allowed = release_request_paths_with_sum(&published.archive_name);
        assert_only_expected_release_requests(&requests, &allowed);
        assert_eq!(
            requests.len(),
            4,
            "{label}: {:?}",
            request_targets(&requests)
        );
        assert!(
            request_targets(&requests).contains(&release_target_path("sha256.sum")),
            "{label}"
        );
        assert_no_update_artifacts(&fixture, &env);
    }
}

#[test]
fn invalid_or_mismatched_sidecar_does_not_fall_back_to_sha256_sum() {
    for case in ["malformed", "wrong-length", "mismatch", "invalid-utf8"] {
        let env = TestEnv::new();
        let fixture = BinFixture::new();
        let original = fixture.bytes();
        let target = host_target();
        let (server, routes) = dynamic_server();
        let marker = "INVALID_SIDECAR_MUST_NOT_RUN";
        let script = fake_rlt_script(marker);
        let archive_bytes = archive_for(target, &script);
        set_manifest(&routes, "v9.9.9", false);
        let published = publish_archive(&routes, target, archive_bytes, false, true);
        let sidecar_body = match case {
            "malformed" => b"not-a-valid-checksum\n".to_vec(),
            "wrong-length" => {
                format!("{} *{}\n\n", "a".repeat(63), published.archive_name).into_bytes()
            }
            "mismatch" => {
                format!("{} *{}\n\n", "0".repeat(64), published.archive_name).into_bytes()
            }
            "invalid-utf8" => vec![0xff, 0xfe, b'\n'],
            other => panic!("unexpected case {other}"),
        };
        set_route(
            &routes,
            &release_target_path(&format!("{}.sha256", published.archive_name)),
            FakeResponse::bytes(sidecar_body),
        );

        let command = forced_command(&fixture, &env, &server.base_url());
        let output = run_pty(command, &["list"]);

        assert_normal_list_run(&output);
        assert!(!output.output.contains(marker), "case {case}");
        assert_eq!(
            fixture.bytes(),
            original,
            "case {case}: invalid sidecar must leave binary intact"
        );
        assert!(
            state_path(&env).is_file(),
            "case {case}: check attempt should be cached"
        );
        let requests = server.requests();
        let allowed = release_request_paths(&published.archive_name);
        assert_only_expected_release_requests(&requests, &allowed);
        assert!(
            !request_targets(&requests).contains(&release_target_path("sha256.sum")),
            "case {case}: invalid sidecar must not fall back to sha256.sum"
        );
        assert_eq!(requests.len(), 3, "case {case}");
        assert_no_update_artifacts(&fixture, &env);
    }
}

#[test]
fn checksum_mismatch_missing_and_malformed_checksums_leave_binary_intact() {
    for case in ["mismatch", "malformed-sidecar", "missing", "unrelated-sum"] {
        let env = TestEnv::new();
        let fixture = BinFixture::new();
        let original = fixture.bytes();
        let target = host_target();
        let (server, routes) = dynamic_server();
        let marker = "BAD_CHECKSUM_MUST_NOT_RUN";
        let script = fake_rlt_script(marker);
        let archive_bytes = archive_for(target, &script);
        set_manifest(&routes, "v9.9.9", false);
        let published = publish_archive(&routes, target, archive_bytes, false, false);
        let sidecar_path = release_target_path(&format!("{}.sha256", published.archive_name));
        let sum_path = release_target_path("sha256.sum");
        match case {
            "mismatch" => set_route(
                &routes,
                &sidecar_path,
                FakeResponse::bytes(
                    format!("{} *{}\n\n", "0".repeat(64), published.archive_name).into_bytes(),
                ),
            ),
            "malformed-sidecar" => set_route(
                &routes,
                &sidecar_path,
                FakeResponse::bytes(b"not-a-valid-checksum\n".to_vec()),
            ),
            "missing" => {}
            "unrelated-sum" => set_route(
                &routes,
                &sum_path,
                FakeResponse::bytes(
                    format!(
                        "{} *reality-aarch64-apple-darwin.tar.xz\n\n",
                        "a".repeat(64)
                    )
                    .into_bytes(),
                ),
            ),
            other => panic!("unexpected case {other}"),
        }

        let command = forced_command(&fixture, &env, &server.base_url());
        let output = run_pty(command, &["list"]);

        assert_normal_list_run(&output);
        assert!(!output.output.contains(marker), "case {case}");
        assert_eq!(
            fixture.bytes(),
            original,
            "case {case}: checksum failure must leave binary intact"
        );
        assert!(
            state_path(&env).is_file(),
            "case {case}: check attempt should be cached"
        );
        assert_only_get_requests(&server.requests());
        assert_no_update_artifacts(&fixture, &env);
    }
}

#[test]
fn unextractable_or_incomplete_archives_leave_binary_intact() {
    for case in ["garbage-archive", "missing-rlt"] {
        let env = TestEnv::new();
        let fixture = BinFixture::new();
        let original = fixture.bytes();
        let target = host_target();
        let (server, routes) = dynamic_server();
        let marker = "BAD_ARCHIVE_MUST_NOT_RUN";
        let archive_bytes = match case {
            "garbage-archive" => b"not an xz archive".to_vec(),
            "missing-rlt" => {
                archive::tar_xz_binary(&format!("reality-{target}/README.md"), b"no binary here\n")
            }
            other => panic!("unexpected case {other}"),
        };
        set_manifest(&routes, "v9.9.9", false);
        publish_archive(&routes, target, archive_bytes, true, false);

        let command = forced_command(&fixture, &env, &server.base_url());
        let output = run_pty(command, &["list"]);

        assert_normal_list_run(&output);
        assert!(!output.output.contains(marker), "case {case}");
        assert_eq!(fixture.bytes(), original, "case {case}");
        assert!(state_path(&env).is_file(), "case {case}");
        assert_only_get_requests(&server.requests());
        assert_no_update_artifacts(&fixture, &env);
    }
}

#[test]
fn archive_with_non_executable_rlt_does_not_update() {
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    let original = fixture.bytes();
    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "NON_EXECUTABLE_RTL_MUST_NOT_RUN";
    let script = fake_rlt_script(marker);
    let archive_bytes = archive::tar_xz_binary_with_mode(
        &format!("reality-{target}/rlt"),
        script.as_bytes(),
        0o644,
    );
    set_manifest(&routes, "v9.9.9", false);
    let published = publish_archive(&routes, target, archive_bytes, true, false);

    let command = forced_command(&fixture, &env, &server.base_url());
    let output = run_pty(command, &["list"]);

    assert_normal_list_run(&output);
    assert!(!output.output.contains(marker));
    assert_eq!(
        fixture.bytes(),
        original,
        "non-executable extracted rlt must not replace the binary"
    );
    assert!(
        state_path(&env).is_file(),
        "check attempt should be cached after validation failure"
    );
    let requests = server.requests();
    let allowed = release_request_paths(&published.archive_name);
    assert_only_expected_release_requests(&requests, &allowed);
    assert_eq!(requests.len(), 3);
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn missing_tar_in_controlled_path_skips_update_silently() {
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    let original = fixture.bytes();
    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "MISSING_TAR_MUST_NOT_RUN";
    publish_release(&routes, target, "v9.9.9", &fake_rlt_script(marker));
    let empty_tools = env.home.join("empty-tools");
    fs::create_dir_all(&empty_tools).expect("create empty tools directory");

    let mut command = forced_command(&fixture, &env, &server.base_url());
    command.env("PATH", &empty_tools);
    let output = run_pty(command, &["list"]);

    assert_normal_list_run(&output);
    assert!(!output.output.contains(marker));
    assert_eq!(fixture.bytes(), original);
    assert!(
        state_path(&env).is_file(),
        "failed extraction attempt should still be cached"
    );
    let requests = server.requests();
    let allowed = release_request_paths(&format!("reality-{target}.tar.xz"));
    assert_only_expected_release_requests(&requests, &allowed);
    assert_eq!(requests.len(), 3);
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn http_errors_and_network_failures_are_silent_and_original_command_runs() {
    for (label, response) in [
        ("http-500", FakeResponse::status_bytes(500, b"server error")),
        ("http-404", FakeResponse::not_found()),
    ] {
        let env = TestEnv::new();
        let fixture = BinFixture::new();
        let original = fixture.bytes();
        let (server, routes) = dynamic_server();
        let manifest_path = manifest_target_path();
        set_route(&routes, &manifest_path, response);

        let command = forced_command(&fixture, &env, &server.base_url());
        let output = run_pty(command, &["list"]);

        assert_normal_list_run(&output);
        assert_eq!(fixture.bytes(), original, "{label}");
        assert!(
            state_path(&env).is_file(),
            "{label}: failure should be cached"
        );
        let requests = server.requests();
        assert_eq!(requests.len(), 1, "{label}");
        assert_eq!(requests[0].target, manifest_path, "{label}");
        assert_only_get_requests(&requests);
        assert_no_update_artifacts(&fixture, &env);
    }

    // Connection refused: start and stop a server to obtain a closed loopback port.
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    let original = fixture.bytes();
    let server = dynamic_server().0;
    let base_url = server.base_url();
    drop(server);
    let command = forced_command(&fixture, &env, &base_url);
    let output = run_pty(command, &["list"]);
    assert_normal_list_run(&output);
    assert_eq!(fixture.bytes(), original);
    assert!(state_path(&env).is_file());
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn config_auto_update_false_disables_update_even_with_force_and_tty() {
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    let original = fixture.bytes();
    write_config(&env, "auto_update = false\n");
    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "CONFIG_DISABLED_MUST_NOT_RUN";
    publish_release(&routes, target, "v9.9.9", &fake_rlt_script(marker));

    let command = forced_command(&fixture, &env, &server.base_url());
    let output = run_pty(command, &["list"]);

    assert_normal_list_run(&output);
    assert!(!output.output.contains(marker));
    assert_eq!(fixture.bytes(), original);
    assert!(server.requests().is_empty());
    assert!(!state_path(&env).exists());
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn legacy_config_without_auto_update_defaults_to_enabled() {
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    write_config(&env, "default_targets = [\"claude\"]\n");
    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "LEGACY_CONFIG_UPDATE";
    let script = fake_rlt_script(marker);
    publish_release(&routes, target, "v9.9.9", &script);

    let command = forced_command(&fixture, &env, &server.base_url());
    let output = run_pty(command, &["list"]);

    assert!(
        output.success(),
        "update should succeed:\n{}",
        output.output
    );
    assert!(
        output.output.contains(marker),
        "legacy config should enable updates:\n{}",
        output.output
    );
    assert_eq!(fs::read(&fixture.bin).unwrap(), script.as_bytes());
    assert_no_update_artifacts(&fixture, &env);
}

#[derive(Clone, Copy)]
enum GateCase {
    NoAutoUpdate,
    Quiet,
    Json,
    Guard,
    NonTty,
}

#[test]
fn env_quiet_json_guard_and_non_tty_gates_block_even_with_force() {
    let cases = [
        (GateCase::NoAutoUpdate, "no-auto-update-env"),
        (GateCase::Quiet, "--quiet"),
        (GateCase::Json, "--json"),
        (GateCase::Guard, "self-updated-guard"),
        (GateCase::NonTty, "non-tty"),
    ];

    for (case, label) in cases {
        let env = TestEnv::new();
        let fixture = BinFixture::new();
        let original = fixture.bytes();
        let target = host_target();
        let (server, routes) = dynamic_server();
        let marker = "GATED_MUST_NOT_RUN";
        let script = fake_rlt_script(marker);
        publish_release(&routes, target, "v9.9.9", &script);

        match case {
            GateCase::NoAutoUpdate => {
                let mut command = forced_command(&fixture, &env, &server.base_url());
                command.env("RLT_NO_AUTO_UPDATE", "1");
                let output = run_pty(command, &["list"]);
                assert_normal_list_run(&output);
                assert!(!output.output.contains(marker), "{label}");
            }
            GateCase::Quiet => {
                let command = forced_command(&fixture, &env, &server.base_url());
                let output = run_pty(command, &["list", "--quiet"]);
                assert!(output.success(), "{label}:\n{}", output.output);
                assert!(!output.output.contains(marker), "{label}");
            }
            GateCase::Json => {
                let command = forced_command(&fixture, &env, &server.base_url());
                let output = run_pty(command, &["list", "--json"]);
                assert!(output.success(), "{label}:\n{}", output.output);
                assert!(output.output.contains("[]"), "{label}:\n{}", output.output);
                assert!(!output.output.contains(marker), "{label}");
            }
            GateCase::Guard => {
                let mut command = forced_command(&fixture, &env, &server.base_url());
                command.env("RLT_SELF_UPDATED", "1");
                let output = run_pty(command, &["list"]);
                assert_normal_list_run(&output);
                assert!(!output.output.contains(marker), "{label}");
            }
            GateCase::NonTty => {
                let mut command = forced_command(&fixture, &env, &server.base_url());
                command.arg("list");
                let output = run_output(command);
                assert!(output.status.success(), "{label}");
                assert!(String::from_utf8_lossy(&output.stdout).contains("No realities found"));
                assert!(
                    String::from_utf8_lossy(&output.stderr).trim().is_empty(),
                    "{label}: unexpected stderr: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                assert!(
                    !String::from_utf8_lossy(&output.stdout).contains(marker),
                    "{label}"
                );
            }
        }

        assert!(
            server.requests().is_empty(),
            "{label}: gated invocation must not make any request"
        );
        assert_eq!(
            fixture.bytes(),
            original,
            "{label}: binary must stay intact"
        );
        assert!(
            !state_path(&env).exists(),
            "{label}: gated invocation should not write cache state"
        );
        assert_no_update_artifacts(&fixture, &env);
    }
}

#[test]
fn debug_build_without_force_skips_even_on_tty() {
    if !cfg!(debug_assertions) {
        return;
    }
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    let original = fixture.bytes();
    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "DEBUG_BUILD_MUST_NOT_RUN";
    publish_release(&routes, target, "v9.9.9", &fake_rlt_script(marker));

    // No RLT_AUTO_UPDATE_FORCE on a debug build inside a PTY.
    let command = base_command(&fixture, &env, &server.base_url());
    let output = run_pty(command, &["list"]);

    assert_normal_list_run(&output);
    assert!(!output.output.contains(marker));
    assert_eq!(fixture.bytes(), original);
    assert!(server.requests().is_empty());
    assert!(!state_path(&env).exists());
    assert_no_update_artifacts(&fixture, &env);
}

#[test]
fn prompt_fast_path_help_version_and_clap_errors_skip_auto_update() {
    let cases: Vec<(Vec<&str>, bool)> = vec![
        (vec!["prompt"], true),
        (vec!["prompt", "--format", "(rlt:{reality})"], true),
        (vec!["prompt", "--help"], true),
        (vec!["--help"], true),
        (vec!["--version"], true),
        (vec!["--definitely-invalid"], false),
    ];

    for (args, expect_success) in cases {
        let env = TestEnv::new();
        let fixture = BinFixture::new();
        let original = fixture.bytes();
        let target = host_target();
        let (server, routes) = dynamic_server();
        let marker = "SKIPPED_PATH_MUST_NOT_RUN";
        publish_release(&routes, target, "v9.9.9", &fake_rlt_script(marker));

        let command = forced_command(&fixture, &env, &server.base_url());
        let output = run_pty(command, &args);

        assert_eq!(
            output.success(),
            expect_success,
            "args {args:?} status mismatch:\n{}",
            output.output
        );
        assert!(
            server.requests().is_empty(),
            "args {args:?} must skip the auto-update hook"
        );
        assert!(!output.output.contains(marker), "args {args:?}");
        assert_eq!(fixture.bytes(), original, "args {args:?}");
        assert!(!state_path(&env).exists(), "args {args:?}");
        assert_no_update_artifacts(&fixture, &env);
    }
}

#[test]
fn concurrent_invocations_serialize_update_and_leave_a_valid_binary() {
    let env = TestEnv::new();
    let fixture = BinFixture::new();
    set_mode(&fixture.bin, 0o751);
    let target = host_target();
    let (server, routes) = dynamic_server();
    let marker = "CONCURRENT_NEW_BINARY";
    let script = fake_rlt_script(marker);
    let published = publish_release(&routes, target, "v9.9.9", &script);

    let (first, second) = std::thread::scope(|scope| {
        let mut first = forced_command(&fixture, &env, &server.base_url());
        first.arg("list");
        let mut second = forced_command(&fixture, &env, &server.base_url());
        second.arg("list");
        let handle = scope.spawn(move || run_in_pty(first, "", Duration::from_secs(25)));
        let other = scope.spawn(move || run_in_pty(second, "", Duration::from_secs(25)));
        (
            handle.join().expect("join first concurrent invocation"),
            other.join().expect("join second concurrent invocation"),
        )
    });

    for output in [&first, &second] {
        assert!(
            output.success(),
            "concurrent invocation should succeed:\n{}",
            output.output
        );
    }
    assert!(
        first.output.contains(marker) || second.output.contains(marker),
        "at least one invocation should re-exec the new binary:\nfirst:\n{}\nsecond:\n{}",
        first.output,
        second.output
    );
    assert_eq!(fs::read(&fixture.bin).unwrap(), script.as_bytes());
    assert_eq!(file_mode(&fixture.bin), 0o751);

    let requests = server.requests();
    let manifest_path = manifest_target_path();
    let manifest_count = requests
        .iter()
        .filter(|request| request.target == manifest_path)
        .count();
    assert_eq!(
        manifest_count,
        1,
        "only one concurrent process should perform the check: {:?}",
        request_targets(&requests)
    );
    assert_only_get_requests(&requests);
    let allowed = release_request_paths(&published.archive_name);
    assert_only_expected_release_requests(&requests, &allowed);
    assert_no_update_artifacts(&fixture, &env);
}
