use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sha2::{Digest, Sha256};
use tempfile::TempDir;

const LINUX_X86_64: &str = "x86_64-unknown-linux-musl";
const LINUX_AARCH64: &str = "aarch64-unknown-linux-musl";
const MACOS_AARCH64: &str = "aarch64-apple-darwin";
const MACOS_X86_64: &str = "x86_64-apple-darwin";

fn script_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("site")
        .join("install.sh")
}

fn set_executable(path: &Path) {
    let mut permissions = fs::metadata(path).expect("metadata").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).expect("chmod");
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "installer failed with status {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        stdout(output),
        stderr(output)
    );
}

fn assert_failure(output: &Output) {
    assert!(
        !output.status.success(),
        "installer unexpectedly succeeded\nstdout:\n{}\nstderr:\n{}",
        stdout(output),
        stderr(output)
    );
}

struct Fixture {
    _tmp: TempDir,
    home: PathBuf,
    temp: PathBuf,
    releases: PathBuf,
    stubs: PathBuf,
    xattr_log: PathBuf,
    quarantine_state: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = TempDir::new().expect("create installer fixture temp dir");
        let home = tmp.path().join("home");
        let temp = tmp.path().join("tmp");
        let releases = tmp.path().join("release-root");
        let stubs = tmp.path().join("stubs");
        let xattr_log = tmp.path().join("xattr.log");
        let quarantine_state = tmp.path().join("quarantine.state");
        for dir in [&home, &temp, &releases, &stubs] {
            fs::create_dir_all(dir).expect("create fixture directory");
        }

        let uname = stubs.join("uname");
        fs::write(
            &uname,
            "#!/bin/sh\n\
             case \"$1\" in\n\
               -s) printf '%s\\n' \"$TEST_UNAME_S\" ;;\n\
               -m) printf '%s\\n' \"$TEST_UNAME_M\" ;;\n\
               *) printf 'unexpected uname args: %s\\n' \"$*\" >&2; exit 1 ;;\n\
             esac\n",
        )
        .expect("write uname stub");
        set_executable(&uname);

        let xattr = stubs.join("xattr");
        fs::write(
            &xattr,
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> \"$TEST_XATTR_LOG\"\n\
             if [ \"$1\" = \"-d\" ] && [ \"$2\" = \"com.apple.quarantine\" ]; then\n\
               if [ -f \"$TEST_QUARANTINE_STATE\" ]; then\n\
                 rm -f \"$TEST_QUARANTINE_STATE\"\n\
                 exit 0\n\
               fi\n\
             fi\n\
             exit 1\n",
        )
        .expect("write xattr stub");
        set_executable(&xattr);

        Self {
            _tmp: tmp,
            home,
            temp,
            releases,
            stubs,
            xattr_log,
            quarantine_state,
        }
    }

    fn base_url(&self) -> String {
        format!("file://{}", self.releases.display())
    }

    fn latest_download_dir(&self) -> PathBuf {
        self.releases
            .join("releases")
            .join("latest")
            .join("download")
    }

    fn tagged_download_dir(&self, tag: &str) -> PathBuf {
        self.releases.join("releases").join("download").join(tag)
    }

    fn configure_command(&self, command: &mut Command, system: &str, machine: &str) {
        let host_path = std::env::var("PATH").unwrap_or_default();
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("TMPDIR", &self.temp)
            .env("PATH", format!("{}:{host_path}", self.stubs.display()))
            .env("LC_ALL", "C")
            .env("TEST_UNAME_S", system)
            .env("TEST_UNAME_M", machine)
            .env("TEST_XATTR_LOG", &self.xattr_log)
            .env("TEST_QUARANTINE_STATE", &self.quarantine_state)
            .env("RLT_RELEASE_BASE_URL", self.base_url());
    }

    fn command(&self, system: &str, machine: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.arg(script_path());
        self.configure_command(&mut command, system, machine);
        command
    }

    fn run(&self, system: &str, machine: &str, args: &[&str]) -> Output {
        let mut command = self.command(system, machine);
        command.args(args);
        command.output().expect("run installer")
    }

    fn publish(&self, release_dir: &Path, target: &str, content: &str) -> Published {
        self.publish_with(release_dir, target, content, true, true)
    }

    fn publish_with(
        &self,
        release_dir: &Path,
        target: &str,
        content: &str,
        write_sidecar: bool,
        write_sum: bool,
    ) -> Published {
        fs::create_dir_all(release_dir).expect("create release directory");
        let archive_name = format!("reality-{target}.tar.xz");
        let archive_path = release_dir.join(&archive_name);
        let stage_root = self.temp.join("stage");
        let package_dir = stage_root.join(format!("reality-{target}"));
        if package_dir.exists() {
            fs::remove_dir_all(&package_dir).expect("reset staging dir");
        }
        fs::create_dir_all(&package_dir).expect("create staging package dir");
        let binary_path = package_dir.join("rlt");
        fs::write(&binary_path, content).expect("write fixture binary");
        set_executable(&binary_path);

        let status = Command::new("tar")
            .arg("-cJf")
            .arg(&archive_path)
            .arg("-C")
            .arg(&stage_root)
            .arg(format!("reality-{target}"))
            .status()
            .expect("run tar to create fixture archive");
        assert!(status.success(), "tar failed creating fixture archive");

        let archive_bytes = fs::read(&archive_path).expect("read fixture archive");
        let hash = sha256_hex(&archive_bytes);
        if write_sidecar {
            fs::write(
                release_dir.join(format!("{archive_name}.sha256")),
                format!("{hash} *{archive_name}\n\n"),
            )
            .expect("write checksum sidecar");
        }
        if write_sum {
            let sum_path = release_dir.join("sha256.sum");
            let existing = fs::read_to_string(&sum_path).unwrap_or_default();
            let trimmed = existing.trim_end_matches('\n');
            let mut updated = String::new();
            if !trimmed.is_empty() {
                updated.push_str(trimmed);
                updated.push('\n');
            }
            updated.push_str(&format!("{hash} *{archive_name}\n\n"));
            fs::write(&sum_path, updated).expect("write sha256.sum");
        }

        Published {
            archive_name,
            archive_path,
        }
    }

    fn restricted_tool_path(&self, dir_name: &str, excluded: &[&str]) -> PathBuf {
        let tools = self._tmp.path().join(dir_name);
        fs::create_dir_all(&tools).expect("create restricted tools directory");
        for name in [
            "awk",
            "cat",
            "chmod",
            "cp",
            "curl",
            "env",
            "find",
            "head",
            "mkdir",
            "mktemp",
            "mv",
            "openssl",
            "pwd",
            "rm",
            "sed",
            "sha256sum",
            "shasum",
            "tar",
            "tr",
            "wget",
            "xz",
        ] {
            if excluded.contains(&name) {
                continue;
            }
            if let Some(found) = find_on_host_path(name) {
                let link = tools.join(name);
                if !link.exists() {
                    symlink(found, &link).expect("link system tool");
                }
            }
        }
        symlink(self.stubs.join("uname"), tools.join("uname")).expect("link uname stub");
        tools
    }

    fn tool_path_without_xattr(&self) -> PathBuf {
        self.restricted_tool_path("tools-no-xattr", &["xattr"])
    }

    fn assert_no_install_temp(&self) {
        for entry in fs::read_dir(&self.temp).expect("read fixture temp dir") {
            let entry = entry.expect("read fixture temp entry");
            let name = entry.file_name().to_string_lossy().into_owned();
            assert!(
                !name.starts_with("rlt-install."),
                "installer left a temporary directory behind: {name}"
            );
        }
    }

    fn assert_no_partial_install(&self) {
        let installed = self.home.join(".local").join("bin").join("rlt");
        assert!(
            !installed.exists(),
            "failed install must not leave rlt at {}",
            installed.display()
        );
        self.assert_no_install_temp();
    }
}

struct Published {
    archive_name: String,
    archive_path: PathBuf,
}

fn find_on_host_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn assert_checksum_failure(fixture: &Fixture, output: &Output) {
    assert_failure(output);
    let err = stderr(output).to_lowercase();
    assert!(
        err.contains("checksum") || err.contains("sha-256"),
        "checksum failure should be diagnosed clearly: {err}"
    );
    fixture.assert_no_partial_install();
}

#[test]
fn installs_linux_x86_64_into_default_local_bin() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'rlt fixture linux-x86_64'\n";
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);

    let output = fixture.run("Linux", "x86_64", &[]);
    assert_success(&output);

    let installed = fixture.home.join(".local").join("bin").join("rlt");
    assert_eq!(
        fs::read_to_string(&installed).expect("installed rlt binary should exist"),
        content
    );
    let mode = installed.metadata().expect("metadata").permissions().mode();
    assert!(mode & 0o111 != 0, "installed rlt should be executable");
    let run = Command::new(&installed)
        .output()
        .expect("run installed fixture binary");
    assert!(run.status.success());
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "rlt fixture linux-x86_64\n"
    );
    assert!(
        stderr(&output).is_empty(),
        "successful install should not write to stderr: {}",
        stderr(&output)
    );
    fixture.assert_no_install_temp();
}

#[test]
fn selects_archives_for_all_four_supported_targets() {
    let cases = [
        ("Linux", "x86_64", LINUX_X86_64),
        ("Linux", "aarch64", LINUX_AARCH64),
        ("Darwin", "arm64", MACOS_AARCH64),
        ("Darwin", "x86_64", MACOS_X86_64),
    ];

    for (system, machine, target) in cases {
        let fixture = Fixture::new();
        let content = format!("#!/bin/sh\nprintf '%s\\n' 'rlt fixture {target}'\n");
        for candidate in [LINUX_X86_64, LINUX_AARCH64, MACOS_AARCH64, MACOS_X86_64] {
            let candidate_content =
                format!("#!/bin/sh\nprintf '%s\\n' 'rlt fixture {candidate}'\n");
            fixture.publish(
                &fixture.latest_download_dir(),
                candidate,
                &candidate_content,
            );
        }

        let output = fixture.run(system, machine, &[]);
        assert_success(&output);

        let installed = fixture.home.join(".local").join("bin").join("rlt");
        assert_eq!(
            fs::read_to_string(&installed).expect("installed rlt binary should exist"),
            content,
            "expected {target} archive to be selected for {system}/{machine}"
        );
    }
}

#[test]
fn rejects_unsupported_platforms_with_clear_errors() {
    for (system, machine, expected_word) in [
        ("FreeBSD", "x86_64", "operating system"),
        ("Linux", "riscv64", "architecture"),
        ("Darwin", "ppc64", "architecture"),
    ] {
        let fixture = Fixture::new();
        fixture.publish(
            &fixture.latest_download_dir(),
            LINUX_X86_64,
            "#!/bin/sh\nexit 0\n",
        );

        let output = fixture.run(system, machine, &[]);
        assert_failure(&output);
        let err = stderr(&output);
        assert!(
            err.to_lowercase().contains("unsupported"),
            "error should explain that the platform is unsupported: {err}"
        );
        assert!(
            err.contains(expected_word),
            "error should identify the unsupported {expected_word}: {err}"
        );
        assert!(
            err.contains(system) || err.contains(machine),
            "error should name the rejected platform: {err}"
        );
        let installed = fixture.home.join(".local").join("bin").join("rlt");
        assert!(
            !installed.exists(),
            "unsupported platform must not install rlt"
        );
    }
}

#[test]
fn installer_is_posix_shell_with_help_and_no_legacy_naming() {
    let script = fs::read_to_string(script_path()).expect("read install.sh");
    assert!(
        script.starts_with("#!/bin/sh\n"),
        "installer should be a POSIX sh script"
    );
    assert!(
        script.contains("set -eu"),
        "installer should run cleanly under set -eu"
    );
    let lower = script.to_lowercase();
    for forbidden in ["ctx", "environment"] {
        assert!(
            !lower.contains(forbidden),
            "installer must not contain legacy term '{forbidden}'"
        );
    }
    let status = Command::new("sh")
        .arg("-n")
        .arg(script_path())
        .status()
        .expect("run sh -n");
    assert!(status.success(), "install.sh should pass sh -n");

    let fixture = Fixture::new();
    let output = fixture.run("Linux", "x86_64", &["--help"]);
    assert_success(&output);
    let help = stdout(&output);
    for required in [
        "Usage:",
        "--dir",
        "--version",
        "RLT_RELEASE_BASE_URL",
        "~/.local/bin",
    ] {
        assert!(
            help.contains(required),
            "help output should contain '{required}': {help}"
        );
    }
    assert!(
        stderr(&output).is_empty(),
        "help should not write to stderr: {}",
        stderr(&output)
    );
}

#[test]
fn rejects_unknown_arguments_and_missing_option_values() {
    let fixture = Fixture::new();
    fixture.publish(
        &fixture.latest_download_dir(),
        LINUX_X86_64,
        "#!/bin/sh\nexit 0\n",
    );

    for args in [vec!["--bogus"], vec!["unexpected-positional"]] {
        let output = fixture.run("Linux", "x86_64", &args);
        assert_failure(&output);
        let err = stderr(&output).to_lowercase();
        assert!(
            err.contains("unknown") || err.contains("unexpected"),
            "unknown argument should produce a clear diagnostic: {err}"
        );
        assert!(
            err.contains(&args[0]),
            "diagnostic should name the offending argument: {err}"
        );
    }

    for args in [
        vec!["--dir"],
        vec!["--version"],
        vec!["--base-url"],
        vec!["--dir="],
        vec!["--version="],
        vec!["--base-url="],
    ] {
        let output = fixture.run("Linux", "x86_64", &args);
        assert_failure(&output);
        let err = stderr(&output).to_lowercase();
        assert!(
            err.contains("missing value"),
            "missing option value should produce a clear diagnostic: {err}"
        );
    }

    let installed = fixture.home.join(".local").join("bin").join("rlt");
    assert!(!installed.exists(), "argument errors must not install rlt");
}

#[test]
fn installs_into_custom_directory_with_dir() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'rlt fixture custom dir'\n";
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);
    let custom_dir = fixture.home.join("custom bin");

    let output = fixture.run(
        "Linux",
        "x86_64",
        &["--dir", custom_dir.to_str().expect("utf8 path")],
    );
    assert_success(&output);
    let installed = custom_dir.join("rlt");
    assert_eq!(
        fs::read_to_string(&installed).expect("rlt should be installed in --dir"),
        content
    );
    assert!(
        !fixture.home.join(".local").join("bin").join("rlt").exists(),
        "--dir should replace the default install directory"
    );

    let out = stdout(&output);
    assert!(
        out.contains(&custom_dir.display().to_string()) && out.contains("export PATH="),
        "custom --dir install should print a PATH hint naming the directory: {out}"
    );

    let equals_dir = fixture.home.join("equals-dir");
    let arg = format!("--dir={}", equals_dir.display());
    let output = fixture.run("Linux", "x86_64", &[&arg]);
    assert_success(&output);
    assert_eq!(
        fs::read_to_string(equals_dir.join("rlt")).expect("rlt should be installed with --dir="),
        content
    );

    let mut command = fixture.command("Linux", "x86_64");
    command
        .current_dir(&fixture.home)
        .args(["--dir", "relative-bin"]);
    let output = command.output().expect("run installer with relative --dir");
    assert_success(&output);
    assert_eq!(
        fs::read_to_string(fixture.home.join("relative-bin").join("rlt"))
            .expect("rlt should be installed into relative --dir"),
        content
    );
}

#[test]
fn version_flag_pins_release_and_accepts_version_or_tag() {
    let fixture = Fixture::new();
    let latest_content = "#!/bin/sh\nprintf '%s\\n' 'latest'\n";
    let pinned_content = "#!/bin/sh\nprintf '%s\\n' 'pinned'\n";
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, latest_content);
    fixture.publish(
        &fixture.tagged_download_dir("v0.9.9"),
        LINUX_X86_64,
        pinned_content,
    );

    let output = fixture.run("Linux", "x86_64", &["--version", "0.9.9"]);
    assert_success(&output);
    let installed = fixture.home.join(".local").join("bin").join("rlt");
    assert_eq!(
        fs::read_to_string(&installed).expect("pinned rlt should be installed"),
        pinned_content
    );

    let tagged_dir = fixture.home.join("tagged-dir");
    let output = fixture.run(
        "Linux",
        "x86_64",
        &[
            "--version",
            "v0.9.9",
            "--dir",
            tagged_dir.to_str().expect("utf8 path"),
        ],
    );
    assert_success(&output);
    assert_eq!(
        fs::read_to_string(tagged_dir.join("rlt")).expect("tagged rlt should be installed"),
        pinned_content
    );
}

#[test]
fn prints_actionable_path_hint_only_when_install_dir_is_not_on_path() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'rlt fixture path hint'\n";
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);
    let default_dir = fixture.home.join(".local").join("bin");

    let output = fixture.run("Linux", "x86_64", &[]);
    assert_success(&output);
    let out = stdout(&output);
    assert!(
        out.contains(&default_dir.display().to_string()),
        "PATH hint should name the install directory: {out}"
    );
    assert!(
        out.contains("PATH") && out.contains("export PATH="),
        "PATH hint should show how to update PATH: {out}"
    );

    for path_entry in [
        default_dir.display().to_string(),
        format!("{}/", default_dir.display()),
    ] {
        let mut command = fixture.command("Linux", "x86_64");
        let host_path = std::env::var("PATH").unwrap_or_default();
        command.env(
            "PATH",
            format!("{path_entry}:{}:{host_path}", fixture.stubs.display()),
        );
        let output = command.output().expect("run installer with PATH");
        assert_success(&output);
        let out = stdout(&output);
        assert!(
            !out.to_lowercase().contains("not on your path"),
            "installer should not print a PATH hint when the directory is on PATH: {out}"
        );
        assert!(
            !out.contains("export PATH="),
            "installer should not print an export hint when the directory is on PATH: {out}"
        );
    }
}

#[test]
fn verifies_checksum_from_sha256_sum_when_sidecar_is_absent() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'rlt fixture sum checksum'\n";
    fixture.publish_with(
        &fixture.latest_download_dir(),
        LINUX_AARCH64,
        "#!/bin/sh\nprintf '%s\\n' 'other target'\n",
        false,
        true,
    );
    fixture.publish_with(
        &fixture.latest_download_dir(),
        LINUX_X86_64,
        content,
        false,
        true,
    );

    let output = fixture.run("Linux", "x86_64", &[]);
    assert_success(&output);

    let installed = fixture.home.join(".local").join("bin").join("rlt");
    assert_eq!(
        fs::read_to_string(&installed).expect("rlt should be installed via sha256.sum"),
        content
    );
    fixture.assert_no_install_temp();
}

#[test]
fn checksum_mismatch_or_tampering_fails_without_installing() {
    let content = "#!/bin/sh\nprintf '%s\\n' 'rlt fixture tamper'\n";

    // Tampered archive while checksums still describe the original archive.
    let fixture = Fixture::new();
    let published = fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);
    let mut archive_bytes = fs::read(&published.archive_path).expect("read archive");
    archive_bytes.extend_from_slice(b"tampered");
    fs::write(&published.archive_path, archive_bytes).expect("tamper archive");
    let output = fixture.run("Linux", "x86_64", &[]);
    assert_checksum_failure(&fixture, &output);

    // Tampered sidecar with a valid-looking but wrong hash; sha256.sum still has the good hash.
    let fixture = Fixture::new();
    let published = fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);
    let sidecar = fixture
        .latest_download_dir()
        .join(format!("{}.sha256", published.archive_name));
    fs::write(
        &sidecar,
        format!("{} *{}\n\n", "0".repeat(64), published.archive_name),
    )
    .expect("tamper sidecar");
    let output = fixture.run("Linux", "x86_64", &[]);
    assert_checksum_failure(&fixture, &output);

    // Tampered sha256.sum when the sidecar is absent.
    let fixture = Fixture::new();
    let published = fixture.publish_with(
        &fixture.latest_download_dir(),
        LINUX_X86_64,
        content,
        false,
        true,
    );
    let sum_path = fixture.latest_download_dir().join("sha256.sum");
    fs::write(
        &sum_path,
        format!("{} *{}\n\n", "f".repeat(64), published.archive_name),
    )
    .expect("tamper sha256.sum");
    let output = fixture.run("Linux", "x86_64", &[]);
    assert_checksum_failure(&fixture, &output);
}

#[test]
fn missing_checksum_assets_fail_cleanly() {
    let content = "#!/bin/sh\nprintf '%s\\n' 'rlt fixture no checksum'\n";

    let fixture = Fixture::new();
    fixture.publish_with(
        &fixture.latest_download_dir(),
        LINUX_X86_64,
        content,
        false,
        false,
    );
    let output = fixture.run("Linux", "x86_64", &[]);
    assert_failure(&output);
    let err = stderr(&output).to_lowercase();
    assert!(
        err.contains("checksum"),
        "missing checksum should be diagnosed clearly: {err}"
    );
    fixture.assert_no_partial_install();

    // sha256.sum exists, but has no entry for the requested archive.
    let fixture = Fixture::new();
    fixture.publish_with(
        &fixture.latest_download_dir(),
        LINUX_X86_64,
        content,
        false,
        false,
    );
    fs::write(
        fixture.latest_download_dir().join("sha256.sum"),
        format!("{} *reality-{LINUX_AARCH64}.tar.xz\n\n", "a".repeat(64)),
    )
    .expect("write unrelated sha256.sum");
    let output = fixture.run("Linux", "x86_64", &[]);
    assert_failure(&output);
    let err = stderr(&output).to_lowercase();
    assert!(
        err.contains("checksum"),
        "missing checksum entry should be diagnosed clearly: {err}"
    );
    fixture.assert_no_partial_install();
}

#[test]
fn missing_release_asset_or_version_fails_cleanly() {
    let fixture = Fixture::new();
    let output = fixture.run("Linux", "x86_64", &[]);
    assert_failure(&output);
    let err = stderr(&output).to_lowercase();
    assert!(
        err.contains("failed to download") && err.contains(LINUX_X86_64),
        "missing latest asset should be diagnosed clearly: {err}"
    );
    fixture.assert_no_partial_install();

    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'latest only'\n";
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);
    let output = fixture.run("Linux", "x86_64", &["--version", "9.9.9"]);
    assert_failure(&output);
    let err = stderr(&output).to_lowercase();
    assert!(
        err.contains("failed to download") && err.contains("v9.9.9") && err.contains(LINUX_X86_64),
        "missing pinned version should be diagnosed clearly: {err}"
    );
    fixture.assert_no_partial_install();
}

#[test]
fn clears_quarantine_attribute_on_macos_when_present() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'rlt fixture macos quarantined'\n";
    fixture.publish(&fixture.latest_download_dir(), MACOS_AARCH64, content);
    fs::write(&fixture.quarantine_state, "present").expect("mark quarantine present");

    let output = fixture.run("Darwin", "arm64", &[]);
    assert_success(&output);

    let installed = fixture.home.join(".local").join("bin").join("rlt");
    assert_eq!(
        fs::read_to_string(&installed).expect("macOS rlt should be installed"),
        content
    );
    assert!(
        !fixture.quarantine_state.exists(),
        "com.apple.quarantine should be cleared when present"
    );
    let log = fs::read_to_string(&fixture.xattr_log).expect("xattr stub should be invoked");
    assert!(
        log.lines()
            .any(|line| line.contains("-d com.apple.quarantine") && line.contains("rlt")),
        "installer should remove the quarantine attribute from rlt: {log}"
    );
}

#[test]
fn succeeds_on_macos_when_quarantine_attribute_is_absent() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'rlt fixture macos clean'\n";
    fixture.publish(&fixture.latest_download_dir(), MACOS_X86_64, content);

    let output = fixture.run("Darwin", "x86_64", &[]);
    assert_success(&output);

    let installed = fixture.home.join(".local").join("bin").join("rlt");
    assert_eq!(
        fs::read_to_string(&installed).expect("macOS rlt should be installed"),
        content
    );
    assert!(
        !fixture.quarantine_state.exists(),
        "absent quarantine attribute should remain absent"
    );
    assert!(
        stderr(&output).is_empty(),
        "absent quarantine attribute must not produce stderr noise: {}",
        stderr(&output)
    );
}

#[test]
fn succeeds_on_macos_when_xattr_tool_is_absent() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'rlt fixture macos no xattr'\n";
    fixture.publish(&fixture.latest_download_dir(), MACOS_AARCH64, content);
    let tools = fixture.tool_path_without_xattr();

    let mut command = fixture.command("Darwin", "arm64");
    command.env("PATH", &tools);
    let output = command.output().expect("run installer without xattr");
    assert_success(&output);

    let installed = fixture.home.join(".local").join("bin").join("rlt");
    assert_eq!(
        fs::read_to_string(&installed).expect("macOS rlt should install without xattr"),
        content
    );
}

#[test]
fn does_not_invoke_xattr_on_linux() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'rlt fixture linux clean'\n";
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);

    let output = fixture.run("Linux", "x86_64", &[]);
    assert_success(&output);
    assert!(
        !fixture.xattr_log.exists(),
        "Linux install must not invoke macOS xattr tooling"
    );
}

#[test]
fn failed_install_leaves_no_partial_binary_and_preserves_existing_rlt() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'new binary'\n";
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);
    let install_dir = fixture.home.join(".local").join("bin");
    fs::create_dir_all(&install_dir).expect("create install dir");
    let installed = install_dir.join("rlt");
    fs::write(&installed, "old binary").expect("write existing binary");
    set_executable(&installed);

    // Simulate a failed copy that leaves a partial temporary file behind.
    let failing_cp = fixture.stubs.join("cp");
    fs::write(
        &failing_cp,
        "#!/bin/sh\nprintf 'partial' > \"$2\"\nexit 1\n",
    )
    .expect("write failing cp stub");
    set_executable(&failing_cp);

    let output = fixture.run("Linux", "x86_64", &[]);
    assert_failure(&output);
    assert!(
        stderr(&output).to_lowercase().contains("failed"),
        "copy failure should be diagnosed: {}",
        stderr(&output)
    );
    assert_eq!(
        fs::read_to_string(&installed).expect("existing rlt should be preserved"),
        "old binary"
    );
    for entry in fs::read_dir(&install_dir).expect("read install dir") {
        let name = entry
            .expect("read install dir entry")
            .file_name()
            .to_string_lossy()
            .into_owned();
        assert!(
            !name.starts_with(".rlt.tmp."),
            "failed install left a partial binary behind: {name}"
        );
    }
    fixture.assert_no_install_temp();
}

#[test]
fn successful_install_atomically_replaces_existing_binary() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'replacement binary'\n";
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);
    let install_dir = fixture.home.join(".local").join("bin");
    fs::create_dir_all(&install_dir).expect("create install dir");
    let installed = install_dir.join("rlt");
    fs::write(&installed, "old binary").expect("write existing binary");

    let output = fixture.run("Linux", "x86_64", &[]);
    assert_success(&output);
    assert_eq!(
        fs::read_to_string(&installed).expect("new rlt should replace old one"),
        content
    );
    fixture.assert_no_install_temp();
}

#[test]
fn runs_when_script_is_piped_through_stdin() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'piped install'\n";
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);

    let mut command = Command::new("/bin/sh");
    fixture.configure_command(&mut command, "Linux", "x86_64");
    command.stdin(fs::File::open(script_path()).expect("open install.sh as stdin"));
    let output = command.output().expect("run piped installer");
    assert_success(&output);

    let installed = fixture.home.join(".local").join("bin").join("rlt");
    assert_eq!(
        fs::read_to_string(&installed).expect("piped install should install rlt"),
        content
    );
}

#[test]
fn honors_base_url_flag_and_release_base_url_alias() {
    let content = "#!/bin/sh\nprintf '%s\\n' 'base url override'\n";

    // --base-url takes precedence over the environment variable.
    let fixture = Fixture::new();
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);
    let mut command = fixture.command("Linux", "x86_64");
    command
        .env("RLT_RELEASE_BASE_URL", "file:///nonexistent-release-root")
        .arg("--base-url")
        .arg(fixture.base_url());
    let output = command.output().expect("run installer with --base-url");
    assert_success(&output);
    assert_eq!(
        fs::read_to_string(fixture.home.join(".local").join("bin").join("rlt"))
            .expect("rlt should be installed using --base-url"),
        content
    );

    // REALITY_RELEASE_BASE_URL is accepted as an alias when RLT_RELEASE_BASE_URL is unset.
    let fixture = Fixture::new();
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);
    let mut command = fixture.command("Linux", "x86_64");
    command
        .env_remove("RLT_RELEASE_BASE_URL")
        .env("REALITY_RELEASE_BASE_URL", fixture.base_url());
    let output = command.output().expect("run installer with alias base URL");
    assert_success(&output);
    assert_eq!(
        fs::read_to_string(fixture.home.join(".local").join("bin").join("rlt"))
            .expect("rlt should be installed using alias base URL"),
        content
    );
}

#[test]
fn falls_back_to_wget_when_curl_is_unavailable() {
    let fixture = Fixture::new();
    let content = "#!/bin/sh\nprintf '%s\\n' 'wget fallback'\n";
    fixture.publish(&fixture.latest_download_dir(), LINUX_X86_64, content);
    let tools = fixture.restricted_tool_path("tools-wget", &["curl", "wget"]);
    let wget = tools.join("wget");
    fs::write(
        &wget,
        "#!/bin/sh\n\
         out=\"\"\n\
         url=\"\"\n\
         while [ $# -gt 0 ]; do\n\
           case \"$1\" in\n\
             -q) shift ;;\n\
             -O) out=$2; shift 2 ;;\n\
             *) url=$1; shift ;;\n\
           esac\n\
         done\n\
         path=${url#file://}\n\
         [ -f \"$path\" ] || exit 1\n\
         cp \"$path\" \"$out\"\n",
    )
    .expect("write wget stub");
    set_executable(&wget);

    let mut command = fixture.command("Linux", "x86_64");
    command.env("PATH", &tools);
    let output = command.output().expect("run installer with wget only");
    assert_success(&output);
    assert_eq!(
        fs::read_to_string(fixture.home.join(".local").join("bin").join("rlt"))
            .expect("rlt should be installed through wget fallback"),
        content
    );
}
