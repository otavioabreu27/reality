use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Command, ValueEnum};
use clap_complete::{Shell as ClapShell, generate};

use crate::config::XdgPaths;
use crate::domain::BindingsState;

/// Default template used by `ctx prompt` when `--format` is not supplied.
pub const DEFAULT_PROMPT_FORMAT: &str = "{env}";

/// Scope from which the active prompt Environment was resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptScope {
    Workspace,
    Global,
}

/// Active Environment resolution result for prompt rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptInfo {
    pub env: String,
    pub scope: PromptScope,
}

/// Supported shells for `ctx completions <shell>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CompletionShell {
    Bash,
    Zsh,
    Fish,
}

impl CompletionShell {
    fn into_clap_shell(self) -> ClapShell {
        match self {
            CompletionShell::Bash => ClapShell::Bash,
            CompletionShell::Zsh => ClapShell::Zsh,
            CompletionShell::Fish => ClapShell::Fish,
        }
    }
}

/// Resolve the active Environment for `dir` (workspace root, nested subdir, or global fallback).
pub fn resolve_prompt_for_dir(state: &BindingsState, dir: &Path) -> Option<PromptInfo> {
    if let Some((_, binding)) = state.find_for_dir(dir) {
        return Some(PromptInfo {
            env: binding.env.clone(),
            scope: PromptScope::Workspace,
        });
    }

    state.global.as_ref().map(|global| PromptInfo {
        env: global.env.clone(),
        scope: PromptScope::Global,
    })
}

/// Format a resolved `PromptInfo` using a template containing `{env}`.
pub fn format_prompt(info: &PromptInfo, format: &str, bare: bool) -> String {
    let label = match info.scope {
        PromptScope::Workspace => info.env.as_str(),
        PromptScope::Global if bare => info.env.as_str(),
        PromptScope::Global => {
            return format.replace("{env}", &format!("global:{}", info.env));
        }
    };
    format.replace("{env}", label)
}

/// Parse arguments for the `ctx prompt` fast path.
///
/// Returns `Some((format, bare))` only for simple prompt invocations so flags
/// like `--help`, `--json`, or unknown flags fall through to `clap`.
pub fn parse_fast_prompt_args(args: &[String]) -> Option<(String, bool)> {
    let mut format = DEFAULT_PROMPT_FORMAT.to_string();
    let mut bare = false;
    let mut iter = args.iter();

    while let Some(arg) = iter.next() {
        if arg == "--bare" {
            bare = true;
        } else if arg == "--format" {
            let value = iter.next()?;
            format = value.clone();
        } else if let Some(value) = arg.strip_prefix("--format=") {
            format = value.to_string();
        } else if arg == "-q" || arg == "--quiet" {
            // Accepted and ignored for prompt output.
        } else {
            return None;
        }
    }

    Some((format, bare))
}

/// Ultra-fast entry point for `ctx prompt` that bypasses `clap` and `indicatif`.
pub fn fast_prompt_main(format: &str, bare: bool) -> ExitCode {
    if let Ok(paths) = XdgPaths::from_env() {
        let _ = emit_prompt(&paths, format, bare);
    }
    ExitCode::SUCCESS
}

/// Resolve and emit the active prompt indicator for the current working directory.
///
/// Emits nothing and returns `Ok(())` when unbound with no active global Environment.
pub fn emit_prompt(paths: &XdgPaths, format: &str, bare: bool) -> Result<()> {
    let bindings_file = paths.bindings_file();
    if !bindings_file.exists() {
        return Ok(());
    }

    let raw = fs::read_to_string(&bindings_file)?;
    let state: BindingsState = toml::from_str(&raw)?;

    let cwd = env::current_dir()?;
    let resolved_dir = fs::canonicalize(&cwd).unwrap_or(cwd);

    if let Some(info) = resolve_prompt_for_dir(&state, &resolved_dir) {
        let rendered = format_prompt(&info, format, bare);
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "{rendered}")?;
    }

    Ok(())
}

/// Generate a native shell completion script including dynamic Environment name hooks.
pub fn generate_completions(
    shell: CompletionShell,
    cmd: &mut Command,
    out: &mut impl Write,
) -> Result<()> {
    generate(shell.into_clap_shell(), cmd, "ctx", out);

    match shell {
        CompletionShell::Bash => out.write_all(BASH_DYNAMIC_HOOK.as_bytes())?,
        CompletionShell::Zsh => out.write_all(ZSH_DYNAMIC_HOOK.as_bytes())?,
        CompletionShell::Fish => out.write_all(FISH_DYNAMIC_HOOK.as_bytes())?,
    }

    Ok(())
}

const BASH_DYNAMIC_HOOK: &str = r#"
_ctx_env_names() {
    local envs_dir="${XDG_DATA_HOME:-$HOME/.local/share}/ctx/envs"
    if [[ -d "$envs_dir" ]]; then
        local manifest
        for manifest in "$envs_dir"/*/env.toml; do
            [[ -f "$manifest" ]] || continue
            local dir="${manifest%/env.toml}"
            printf '%s\n' "${dir##*/}"
        done
    fi
}

_ctx_with_envs() {
    local cur="${COMP_WORDS[COMP_CWORD]}"
    local prev="${COMP_WORDS[COMP_CWORD-1]}"
    if [[ "$cur" != -* ]]; then
        case "$prev" in
            use|remove|export|--env)
                COMPREPLY=( $(compgen -W "$(_ctx_env_names)" -- "$cur") )
                return 0
                ;;
        esac
    fi
    _ctx "$@"
}

complete -F _ctx_with_envs -o nosort -o bashdefault -o default ctx
"#;

const ZSH_DYNAMIC_HOOK: &str = r#"
_ctx_env_names() {
    local envs_dir="${XDG_DATA_HOME:-$HOME/.local/share}/ctx/envs"
    local -a envs
    if [[ -d "$envs_dir" ]]; then
        envs=( "$envs_dir"/*/env.toml(N:h:t) )
    fi
    compadd -a envs
}

_ctx_with_envs() {
    if [[ "${words[CURRENT]}" != -* ]]; then
        if [[ "${words[CURRENT-1]}" == "--env" ]]; then
            _ctx_env_names
            return
        fi
        if (( CURRENT == 3 )) && [[ "${words[2]}" == (use|remove|export) ]]; then
            _ctx_env_names
            return
        fi
        if (( CURRENT == 4 )) && [[ "${words[2]}" == "global" && "${words[3]}" == "use" ]]; then
            _ctx_env_names
            return
        fi
    fi
    _ctx "$@"
}

compdef _ctx_with_envs ctx
"#;

const FISH_DYNAMIC_HOOK: &str = r#"
function __fish_ctx_env_names
    set -l data_home "$HOME/.local/share"
    if set -q XDG_DATA_HOME; and test -n "$XDG_DATA_HOME"
        set data_home "$XDG_DATA_HOME"
    end
    set -l envs_dir "$data_home/ctx/envs"
    if test -d "$envs_dir"
        for manifest in "$envs_dir"/*/env.toml
            if test -f "$manifest"
                basename (dirname "$manifest")
            end
        end
    end
end

complete -c ctx -f -n "__fish_seen_subcommand_from use remove export; and not __fish_seen_subcommand_from global" -a "(__fish_ctx_env_names)" -d "Environment"
complete -c ctx -f -n "__fish_seen_subcommand_from global; and __fish_seen_subcommand_from use" -a "(__fish_ctx_env_names)" -d "Environment"
complete -c ctx -f -l env -a "(__fish_ctx_env_names)" -d "Environment"
"#;
