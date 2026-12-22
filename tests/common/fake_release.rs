//! Shared hermetic release-server fixtures for auto-update tests.
//!
//! Reuses the loopback server in `fake_skillmd.rs` (which records every request and supports
//! redirects) and builds deterministic release archives with `archive.rs`.

use serde_json::{json, Value};

use super::archive;
use super::fake_skillmd::{set_route, sha256_hex, FakeResponse, RecordedRequest, Routes};

pub const LINUX_X86_64: &str = "x86_64-unknown-linux-musl";
pub const LINUX_AARCH64: &str = "aarch64-unknown-linux-musl";
pub const MACOS_AARCH64: &str = "aarch64-apple-darwin";
pub const MACOS_X86_64: &str = "x86_64-apple-darwin";

/// Release target triple for the host running the tests.
pub fn host_target() -> &'static str {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        LINUX_X86_64
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        LINUX_AARCH64
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        MACOS_AARCH64
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        MACOS_X86_64
    } else {
        panic!("auto-update tests require a supported Linux or macOS host target")
    }
}

/// Release download path for a named asset under `releases/latest/download/`.
pub fn release_target_path(name: &str) -> String {
    format!("/releases/latest/download/{name}")
}

/// Release download path for the stable release manifest.
pub fn manifest_target_path() -> String {
    release_target_path("dist-manifest.json")
}

/// Standard release request targets for a manifest, archive, and sidecar checksum.
pub fn release_request_paths(archive_name: &str) -> Vec<String> {
    vec![
        manifest_target_path(),
        release_target_path(archive_name),
        release_target_path(&format!("{archive_name}.sha256")),
    ]
}

/// Standard release request targets when checksum lookup falls back to `sha256.sum`.
pub fn release_request_paths_with_sum(archive_name: &str) -> Vec<String> {
    let mut paths = release_request_paths(archive_name);
    paths.push(release_target_path("sha256.sum"));
    paths
}

pub fn manifest_json(tag: &str, prerelease: bool) -> Value {
    json!({
        "announcement_tag": tag,
        "announcement_is_prerelease": prerelease,
    })
}

pub fn set_manifest(routes: &Routes, tag: &str, prerelease: bool) {
    set_route(
        routes,
        &release_target_path("dist-manifest.json"),
        FakeResponse::json(manifest_json(tag, prerelease)),
    );
}

/// Shell script used as the fake replacement `rlt` executable.
pub fn fake_rlt_script(marker: &str) -> String {
    format!(
        "#!/bin/sh\n\
         printf '{marker}\\n'\n\
         printf 'args:%s\\n' \"$*\"\n\
         printf 'guard:%s\\n' \"${{RLT_SELF_UPDATED:-}}\"\n\
         exit 0\n"
    )
}

pub fn archive_for(target: &str, script: &str) -> Vec<u8> {
    archive::tar_xz_binary(&format!("reality-{target}/rlt"), script.as_bytes())
}

pub struct PublishedRelease {
    pub archive_name: String,
    pub archive_bytes: Vec<u8>,
    pub sha256: String,
}

pub fn publish_archive(
    routes: &Routes,
    target: &str,
    archive_bytes: Vec<u8>,
    write_sidecar: bool,
    write_sum: bool,
) -> PublishedRelease {
    let archive_name = format!("reality-{target}.tar.xz");
    let hash = sha256_hex(&archive_bytes);
    set_route(
        routes,
        &release_target_path(&archive_name),
        FakeResponse::bytes(archive_bytes.clone()),
    );
    if write_sidecar {
        set_route(
            routes,
            &release_target_path(&format!("{archive_name}.sha256")),
            FakeResponse::bytes(format!("{hash} *{archive_name}\n\n").into_bytes()),
        );
    }
    if write_sum {
        set_route(
            routes,
            &release_target_path("sha256.sum"),
            FakeResponse::bytes(format!("{hash} *{archive_name}\n\n").into_bytes()),
        );
    }
    PublishedRelease {
        archive_name,
        archive_bytes,
        sha256: hash,
    }
}

pub fn publish_release(routes: &Routes, target: &str, tag: &str, script: &str) -> PublishedRelease {
    set_manifest(routes, tag, false);
    let archive_bytes = archive_for(target, script);
    publish_archive(routes, target, archive_bytes, true, true)
}

pub fn request_targets(requests: &[RecordedRequest]) -> Vec<String> {
    requests
        .iter()
        .map(|request| request.target.clone())
        .collect()
}

pub fn assert_only_expected_release_requests(
    requests: &[RecordedRequest],
    allowed_targets: &[String],
) {
    assert!(
        !requests.is_empty(),
        "expected the fake release server to receive requests"
    );
    for request in requests {
        assert_eq!(
            request.method, "GET",
            "auto-update must only issue GET requests, saw {} {}",
            request.method, request.target
        );
        assert_eq!(
            request.header("authorization"),
            None,
            "auto-update must not send authentication headers"
        );
        assert!(
            allowed_targets.contains(&request.target),
            "unexpected auto-update request target '{}'; allowed: {allowed_targets:?}",
            request.target
        );
    }
}
