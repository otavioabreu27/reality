mod common;

use std::fs;
use std::path::Path;
use std::time::Instant;

use common::TestEnv;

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

    // Activate the Global Scope through the public CLI lifecycle.
    env.rlt()
        .args(["shift", "base", "--global"])
        .assert()
        .success();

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

fn bash_completion_candidates(
    env: &TestEnv,
    script_path: &Path,
    words: &[&str],
    cword: usize,
) -> Vec<String> {
    let words_literal = words
        .iter()
        .map(|word| format!("'{word}'"))
        .collect::<Vec<_>>()
        .join(" ");
    let command = format!(
        "source '{}'; COMP_WORDS=({words_literal}); COMP_CWORD={cword}; COMPREPLY=(); _rlt_with_realities >/dev/null 2>&1 || true; printf '%s\\n' \"${{COMPREPLY[@]}}\"",
        script_path.display()
    );
    let output = std::process::Command::new("bash")
        .arg("-c")
        .arg(command)
        .env("HOME", &env.home)
        .env("XDG_CONFIG_HOME", &env.config_home)
        .env("XDG_DATA_HOME", &env.data_home)
        .output()
        .expect("run bash completion hook");
    assert!(
        output.status.success(),
        "bash completion hook failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut candidates: Vec<String> = String::from_utf8(output.stdout)
        .expect("utf8 completions")
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    candidates.sort();
    candidates
}

#[test]
fn completion_hooks_offer_reality_names_and_omit_removed_global_commands() {
    let env = TestEnv::new();
    env.rlt().args(["create", "alpha"]).assert().success();
    env.rlt().args(["create", "beta"]).assert().success();
    let expected = vec!["alpha".to_string(), "beta".to_string()];

    let bash_out = env
        .rlt()
        .args(["completions", "bash"])
        .assert()
        .success()
        .get_output()
        .clone();
    let bash_script = String::from_utf8(bash_out.stdout).expect("utf8 bash completions");
    let bash_path = env.workspaces_root.join("rlt_completion_contexts.bash");
    fs::write(&bash_path, &bash_script).unwrap();

    for words in [
        vec!["rlt", "shift", ""],
        vec!["rlt", "remove", ""],
        vec!["rlt", "export", ""],
        vec!["rlt", "packages", "--reality", ""],
        vec!["rlt", "rule", "list", "--reality", ""],
        vec!["rlt", "shift", "--global", ""],
        vec!["rlt", "shift", "--target", "claude", ""],
        vec!["rlt", "shift", "--target=claude", ""],
        vec!["rlt", "shift", "--global", "--target", "claude", ""],
        vec!["rlt", "remove", "--force", ""],
        vec!["rlt", "export", "--output", "reality.toml", ""],
        vec!["rlt", "--json", "shift", "--global", ""],
        vec!["rlt", "packages", "--global", "--reality", ""],
    ] {
        let cword = words.len() - 1;
        assert_eq!(
            bash_completion_candidates(&env, &bash_path, &words, cword),
            expected,
            "bash should complete Reality names for {:?}",
            words
        );
    }

    // A flag value position (such as --target) must not offer Reality names.
    let target_values =
        bash_completion_candidates(&env, &bash_path, &["rlt", "shift", "--target", ""], 3);
    assert!(
        target_values.iter().all(|value| !expected.contains(value)),
        "bash must not complete Reality names for --target values: {target_values:?}"
    );

    // Removed commands are not Reality-name contexts.
    let removed_global_use =
        bash_completion_candidates(&env, &bash_path, &["rlt", "global", "use", ""], 3);
    assert!(
        removed_global_use
            .iter()
            .all(|name| !expected.contains(name)),
        "bash must not complete Reality names for removed `global use`: {removed_global_use:?}"
    );
    let top_level_use = bash_completion_candidates(&env, &bash_path, &["rlt", "use", ""], 2);
    assert!(
        top_level_use.is_empty(),
        "bash must not complete Reality names for removed top-level `use`: {top_level_use:?}"
    );
    assert!(
        !bash_script.contains("global use"),
        "bash completions must not reference removed `global use`"
    );

    let zsh_out = env
        .rlt()
        .args(["completions", "zsh"])
        .assert()
        .success()
        .get_output()
        .clone();
    let zsh_script = String::from_utf8(zsh_out.stdout).expect("utf8 zsh completions");
    let zsh_hook = zsh_script
        .split_once("_rlt_reality_names() {")
        .map(|(_, rest)| rest)
        .expect("zsh script should include the dynamic realities hook");
    assert!(
        zsh_hook.contains("shift|remove|export"),
        "zsh should complete Reality names for shift, remove, and export"
    );
    assert!(
        zsh_hook.contains("\"--reality\""),
        "zsh should complete Reality names for --reality: {zsh_hook}"
    );
    assert!(
        zsh_hook.contains("--target"),
        "zsh should skip flag values such as --target before the positional: {zsh_hook}"
    );
    assert!(
        !zsh_hook.contains("global") && !zsh_hook.contains("use"),
        "zsh hook must not reference removed global use: {zsh_hook}"
    );
    assert!(
        !zsh_script.contains("global use"),
        "zsh completions must not reference removed `global use`"
    );

    let fish_out = env
        .rlt()
        .args(["completions", "fish"])
        .assert()
        .success()
        .get_output()
        .clone();
    let fish_script = String::from_utf8(fish_out.stdout).expect("utf8 fish completions");
    let fish_hook = fish_script
        .split_once("function __fish_rlt_reality_names")
        .map(|(_, rest)| rest)
        .expect("fish script should include the dynamic realities hook");
    assert!(
        fish_hook.contains("__fish_seen_subcommand_from shift remove export"),
        "fish should complete Reality names for shift, remove, and export"
    );
    assert!(
        fish_hook.contains("-l reality"),
        "fish should complete Reality names for --reality: {fish_hook}"
    );
    assert!(
        !fish_hook.contains("global") && !fish_hook.contains(" use"),
        "fish hook must not reference removed global use: {fish_hook}"
    );
    assert!(
        !fish_script.contains("global use"),
        "fish completions must not reference removed `global use`"
    );
}

#[test]
fn zsh_completion_hook_recognizes_flag_before_reality_positions() {
    if !which_exists("zsh") {
        return;
    }
    let env = TestEnv::new();
    env.rlt().args(["create", "alpha"]).assert().success();
    let zsh_out = env
        .rlt()
        .args(["completions", "zsh"])
        .assert()
        .success()
        .get_output()
        .clone();
    let zsh_script = String::from_utf8(zsh_out.stdout).expect("utf8 zsh completions");
    let zsh_path = env.workspaces_root.join("rlt_completion_contexts.zsh");
    fs::write(&zsh_path, &zsh_script).unwrap();

    for words in [
        "rlt shift --global ''",
        "rlt shift --target claude ''",
        "rlt shift --global --target claude ''",
        "rlt remove --force ''",
        "rlt export --output reality.toml ''",
        "rlt packages --reality ''",
    ] {
        let command = format!(
            "compdef() {{ :; }}; source '{}'; _rlt() {{ print -l __CLAP__ }}; _rlt_reality_names() {{ print -l __REALITY__ }}; words=({}); CURRENT={}; _rlt_with_realities",
            zsh_path.display(),
            words,
            words.split_whitespace().count()
        );
        let output = std::process::Command::new("zsh")
            .arg("-c")
            .arg(&command)
            .output()
            .expect("run zsh completion hook");
        assert!(
            output.status.success(),
            "zsh completion hook failed for {words}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("__REALITY__"),
            "zsh should complete Reality names for {words}: {stdout}"
        );
    }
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
        let (format_flag, bare_flag, global_flag) = if shell == "fish" {
            ("-l format", "-l bare", "-l global")
        } else {
            ("--format", "--bare", "--global")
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
            script.contains(global_flag),
            "{shell} completion script missing global scope flag ({global_flag})"
        );
        assert!(
            !script.contains("global use"),
            "{shell} completion script must not reference removed `global use`"
        );
        assert!(
            script.contains("restore"),
            "{shell} completion script missing preserved `global restore` command"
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

#[test]
fn content_command_help_and_completions_document_global_scope() {
    let env = TestEnv::new();
    let command_help: &[&[&str]] = &[
        &["install", "--help"],
        &["update", "--help"],
        &["packages", "--help"],
        &["uninstall", "--help"],
        &["rule", "add", "--help"],
        &["rule", "list", "--help"],
        &["rule", "remove", "--help"],
    ];
    for args in command_help {
        let out = env.rlt().args(*args).assert().success();
        let text = String::from_utf8_lossy(&out.get_output().stdout).to_string();
        assert!(text.contains("--global"), "{args:?} help: {text}");
        assert!(text.contains("--reality"), "{args:?} help: {text}");
        assert!(
            text.to_lowercase().contains("global scope"),
            "{args:?} help should describe the Global Scope: {text}"
        );
        assert!(
            text.contains("Current Reality"),
            "{args:?} help should mention Current Reality: {text}"
        );
    }

    let bash_out = env.rlt().args(["completions", "bash"]).assert().success();
    let bash_script = String::from_utf8(bash_out.get_output().stdout.clone()).unwrap();
    for marker in [
        "rlt__subcmd__install)",
        "rlt__subcmd__update)",
        "rlt__subcmd__packages)",
        "rlt__subcmd__uninstall)",
        "rlt__subcmd__rule__subcmd__add)",
        "rlt__subcmd__rule__subcmd__list)",
        "rlt__subcmd__rule__subcmd__remove)",
    ] {
        let (_, rest) = bash_script
            .split_once(marker)
            .unwrap_or_else(|| panic!("bash completions missing {marker}"));
        let block = rest
            .split_once(";;")
            .map(|(block, _)| block)
            .unwrap_or(rest);
        assert!(
            block.contains("--global") && block.contains("--reality"),
            "bash completions for {marker} should include --reality and --global: {block}"
        );
    }

    let fish_out = env.rlt().args(["completions", "fish"]).assert().success();
    let fish_script = String::from_utf8(fish_out.get_output().stdout.clone()).unwrap();
    for subcommand in ["install", "update", "packages", "uninstall"] {
        let needle = format!("__fish_rlt_using_subcommand {subcommand}\" -l global");
        assert!(
            fish_script.contains(&needle),
            "fish completions for {subcommand} should include -l global"
        );
    }
    for subcommand in ["add", "list", "remove"] {
        let needle = format!(
            "__fish_rlt_using_subcommand rule; and __fish_seen_subcommand_from {subcommand}\" -l global"
        );
        assert!(
            fish_script.contains(&needle),
            "fish completions for rule {subcommand} should include -l global"
        );
    }
}

fn which_exists(cmd: &str) -> bool {
    std::process::Command::new("which")
        .arg(cmd)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
