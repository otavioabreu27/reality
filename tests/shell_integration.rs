mod common;

use std::fs;
use std::time::Instant;

use common::TestEnv;
use reality::config::XdgPaths;
use reality::domain::{AgentTarget, BindingsState, GlobalBinding};

#[test]
fn prompt_prints_reality_for_bound_workspace_and_nested_subdirs() {
    let env = TestEnv::new();
    let ws = env.create_git_workspace("app");
    let nested = ws.join("src/components/deep");
    fs::create_dir_all(&nested).unwrap();

    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "work"])
        .assert()
        .success();

    // Workspace root
    let root_out = env
        .rlt()
        .current_dir(&ws)
        .args(["prompt"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert_eq!(String::from_utf8_lossy(&root_out.stdout).trim(), "work");
    assert!(
        root_out.stderr.is_empty(),
        "expected empty stderr, got: {}",
        String::from_utf8_lossy(&root_out.stderr)
    );

    // Deeply nested subdirectory
    let nested_out = env
        .rlt()
        .current_dir(&nested)
        .args(["prompt"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert_eq!(String::from_utf8_lossy(&nested_out.stdout).trim(), "work");
    assert!(nested_out.stderr.is_empty());

    // Custom --format template
    let fmt_out = env
        .rlt()
        .current_dir(&nested)
        .args(["prompt", "--format", "(rlt:{reality})"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert_eq!(
        String::from_utf8_lossy(&fmt_out.stdout).trim(),
        "(rlt:work)"
    );
    assert!(fmt_out.stderr.is_empty());
}

#[test]
fn prompt_is_silent_when_unbound_and_no_global() {
    let env = TestEnv::new();
    let ws = env.create_plain_workspace("unbound");

    let out = env
        .rlt()
        .current_dir(&ws)
        .args(["prompt"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert!(
        out.stdout.is_empty(),
        "expected empty stdout for unbound dir, got: {:?}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        out.stderr.is_empty(),
        "expected empty stderr for unbound dir, got: {:?}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn prompt_indicates_global_scope_when_unbound_and_global_active() {
    let env = TestEnv::new();
    let unbound = env.create_plain_workspace("unbound");
    let bound = env.create_plain_workspace("bound");

    env.rlt().args(["create", "base"]).assert().success();
    env.rlt().args(["create", "work"]).assert().success();
    env.rlt()
        .current_dir(&bound)
        .args(["shift", "work"])
        .assert()
        .success();

    let paths = XdgPaths::from_roots(
        env.home.clone(),
        env.config_home.clone(),
        env.data_home.clone(),
    );
    let mut state = BindingsState::load(&paths).unwrap();
    state.global = Some(GlobalBinding {
        reality: "base".to_string(),
        targets: vec![AgentTarget::Agents],
        projected_paths: Vec::new(),
    });
    state.save(&paths).unwrap();

    // Unbound dir shows global scope by default.
    let global_out = env
        .rlt()
        .current_dir(&unbound)
        .args(["prompt"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert_eq!(
        String::from_utf8_lossy(&global_out.stdout).trim(),
        "global:base"
    );
    assert!(global_out.stderr.is_empty());

    // --bare strips the global: prefix.
    let bare_out = env
        .rlt()
        .current_dir(&unbound)
        .args(["prompt", "--bare"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert_eq!(String::from_utf8_lossy(&bare_out.stdout).trim(), "base");
    assert!(bare_out.stderr.is_empty());

    // --format wraps the resolved label.
    let fmt_out = env
        .rlt()
        .current_dir(&unbound)
        .args(["prompt", "--format", "(rlt:{reality})"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert_eq!(
        String::from_utf8_lossy(&fmt_out.stdout).trim(),
        "(rlt:global:base)"
    );
    assert!(fmt_out.stderr.is_empty());

    // Bound workspace takes precedence over global scope.
    let ws_out = env
        .rlt()
        .current_dir(&bound)
        .args(["prompt"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert_eq!(String::from_utf8_lossy(&ws_out.stdout).trim(), "work");
    assert!(ws_out.stderr.is_empty());
}

#[test]
fn prompt_executes_within_5ms_budget() {
    let env = TestEnv::new();
    let ws = env.create_plain_workspace("speed");

    env.rlt().args(["create", "fast"]).assert().success();
    env.rlt()
        .current_dir(&ws)
        .args(["shift", "fast"])
        .assert()
        .success();

    let bin = assert_cmd::cargo::cargo_bin("rlt");

    // Warm filesystem page cache with one invocation.
    let _ = std::process::Command::new(&bin)
        .current_dir(&ws)
        .env("HOME", &env.home)
        .env("XDG_CONFIG_HOME", &env.config_home)
        .env("XDG_DATA_HOME", &env.data_home)
        .arg("prompt")
        .output()
        .unwrap();

    // Measure median across several cold-process invocations.
    let mut samples = Vec::new();
    for _ in 0..7 {
        let start = Instant::now();
        let output = std::process::Command::new(&bin)
            .current_dir(&ws)
            .env("HOME", &env.home)
            .env("XDG_CONFIG_HOME", &env.config_home)
            .env("XDG_DATA_HOME", &env.data_home)
            .arg("prompt")
            .output()
            .unwrap();
        let elapsed = start.elapsed();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "fast");
        assert!(output.stderr.is_empty());
        samples.push(elapsed);
    }
    samples.sort();
    let median = samples[samples.len() / 2];
    assert!(
        median.as_micros() < 5_000,
        "expected rlt prompt median cold execution < 5ms, got {:?}",
        median
    );
}

#[test]
fn prompt_help_falls_through_to_clap() {
    let env = TestEnv::new();
    let out = env
        .rlt()
        .args(["prompt", "--help"])
        .assert()
        .success()
        .get_output()
        .clone();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("--format"));
    assert!(stdout.contains("--bare"));
    assert!(stdout.contains("{reality}"));
    assert!(out.stderr.is_empty());
}

#[test]
fn completions_generate_valid_scripts_for_bash_zsh_and_fish() {
    let env = TestEnv::new();
    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();

    for (shell, expected_hook) in [
        ("bash", "_rlt_reality_names"),
        ("zsh", "_rlt_reality_names"),
        ("fish", "__fish_rlt_reality_names"),
    ] {
        let out = env
            .rlt()
            .args(["completions", shell])
            .assert()
            .success()
            .get_output()
            .clone();
        let script = String::from_utf8(out.stdout).expect("utf8 completion script");
        assert!(
            out.stderr.is_empty(),
            "expected empty stderr for completions {shell}, got: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !script.trim().is_empty(),
            "expected non-empty completion script for {shell}"
        );
        for subcommand in [
            "create",
            "list",
            "remove",
            "shift",
            "off",
            "status",
            "prompt",
            "completions",
        ] {
            assert!(
                script.contains(subcommand),
                "{shell} completion script missing subcommand '{subcommand}'"
            );
        }
        let (format_flag, bare_flag) = if shell == "fish" {
            ("-l format", "-l bare")
        } else {
            ("--format", "--bare")
        };
        assert!(
            script.contains(format_flag),
            "{shell} completion script missing format flag ({format_flag})"
        );
        assert!(
            script.contains(bare_flag),
            "{shell} completion script missing bare flag ({bare_flag})"
        );
        assert!(
            script.contains(expected_hook),
            "{shell} completion script missing dynamic reality hook '{expected_hook}'"
        );
        assert!(
            script.contains("reality/realities"),
            "{shell} completion script must read the reality data layout"
        );
        assert!(
            script.contains("reality.toml"),
            "{shell} completion script must read reality.toml manifests"
        );
        assert!(
            script.contains("rlt"),
            "{shell} completion script must target rlt"
        );
        assert!(
            !script.contains("ctx"),
            "{shell} completion script must not contain legacy ctx branding"
        );

        // Validate shell syntax for bash (and zsh/fish when available on host).
        let syntax_check = match shell {
            "bash" => Some(("bash", vec!["-n"])),
            "zsh" if which_exists("zsh") => Some(("zsh", vec!["-n"])),
            "fish" if which_exists("fish") => Some(("fish", vec!["-n"])),
            _ => None,
        };
        if let Some((bin, args)) = syntax_check {
            let script_path = env.workspaces_root.join(format!("rlt.{shell}"));
            fs::write(&script_path, &script).unwrap();
            let status = std::process::Command::new(bin)
                .args(&args)
                .arg(&script_path)
                .output()
                .expect("run shell syntax check");
            assert!(
                status.status.success(),
                "{bin} -n failed for {shell} completions: {}",
                String::from_utf8_lossy(&status.stderr)
            );
        }
    }

    // Smoke-test the bash dynamic env-name hook against real XDG realities directory.
    let bash_out = env
        .rlt()
        .args(["completions", "bash"])
        .assert()
        .success()
        .get_output()
        .clone();
    let bash_script = String::from_utf8(bash_out.stdout).unwrap();
    let script_path = env.workspaces_root.join("rlt_hook.bash");
    fs::write(&script_path, &bash_script).unwrap();
    let hook_out = std::process::Command::new("bash")
        .arg("-c")
        .arg(format!(
            "source '{}' && _rlt_reality_names",
            script_path.display()
        ))
        .env("HOME", &env.home)
        .env("XDG_CONFIG_HOME", &env.config_home)
        .env("XDG_DATA_HOME", &env.data_home)
        .output()
        .expect("run bash dynamic reality hook");
    assert!(
        hook_out.status.success(),
        "bash hook failed: {}",
        String::from_utf8_lossy(&hook_out.stderr)
    );
    let mut names: Vec<&str> = std::str::from_utf8(&hook_out.stdout)
        .unwrap()
        .lines()
        .collect();
    names.sort();
    assert_eq!(names, vec!["alpha", "beta"]);
}

fn which_exists(cmd: &str) -> bool {
    std::process::Command::new("which")
        .arg(cmd)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
