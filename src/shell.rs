use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Command, ValueEnum};
use clap_complete::{generate, Shell as ClapShell};

use crate::config::XdgPaths;
use crate::domain::BindingsState;

/// Default template used by `rlt prompt` when `--format` is not supplied.
pub const DEFAULT_PROMPT_FORMAT: &str = "{reality}";

/// Scope from which the active prompt Reality was resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptScope {
    Workspace,
    Global,
}

/// Current Reality resolution result for prompt rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptInfo {
    pub reality: String,
    pub scope: PromptScope,
}

/// Supported shells for `rlt completions <shell>`.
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

/// Resolve the Current Reality for `dir` (Workspace root, nested subdir, or Global Scope fallback).
pub fn resolve_prompt_for_dir(state: &BindingsState, dir: &Path) -> Option<PromptInfo> {
    if let Some((_, binding)) = state.find_for_dir(dir) {
        return Some(PromptInfo {
            reality: binding.reality.clone(),
            scope: PromptScope::Workspace,
        });
    }

    state.global.as_ref().map(|global| PromptInfo {
        reality: global.reality.clone(),
        scope: PromptScope::Global,
    })
}

/// Format a resolved `PromptInfo` using a template containing `{reality}`.
pub fn format_prompt(info: &PromptInfo, format: &str, bare: bool) -> String {
    let label = match info.scope {
        PromptScope::Workspace => info.reality.as_str(),
        PromptScope::Global if bare => info.reality.as_str(),
        PromptScope::Global => {
            return format.replace("{reality}", &format!("global:{}", info.reality));
        }
    };
    format.replace("{reality}", label)
}

/// Parse arguments for the `rlt prompt` fast path.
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

/// Ultra-fast entry point for `rlt prompt` that bypasses `clap` and `indicatif`.
pub fn fast_prompt_main(format: &str, bare: bool) -> ExitCode {
    if let Ok(paths) = XdgPaths::from_env() {
        let _ = emit_prompt(&paths, format, bare);
    }
    ExitCode::SUCCESS
}

/// Resolve and emit the active prompt indicator for the current working directory.
///
/// Emits nothing and returns `Ok(())` when unbound with no Global Scope Current Reality.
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

/// Generate a native shell completion script including dynamic Reality name hooks.
pub fn generate_completions(
    shell: CompletionShell,
    cmd: &mut Command,
    out: &mut impl Write,
) -> Result<()> {
    generate(shell.into_clap_shell(), cmd, "rlt", out);

    match shell {
        CompletionShell::Bash => out.write_all(BASH_DYNAMIC_HOOK.as_bytes())?,
        CompletionShell::Zsh => out.write_all(ZSH_DYNAMIC_HOOK.as_bytes())?,
        CompletionShell::Fish => out.write_all(FISH_DYNAMIC_HOOK.as_bytes())?,
    }

    Ok(())
}

const BASH_DYNAMIC_HOOK: &str = r#"
_rlt_reality_names() {
    local realities_dir="${XDG_DATA_HOME:-$HOME/.local/share}/reality/realities"
    if [[ -d "$realities_dir" ]]; then
        local manifest
        for manifest in "$realities_dir"/*/reality.toml; do
            [[ -f "$manifest" ]] || continue
            local dir="${manifest%/reality.toml}"
            printf '%s\n' "${dir##*/}"
        done
    fi
}

_rlt_expects_reality_name() {
    local cur="${COMP_WORDS[COMP_CWORD]}"
    [[ "$cur" == -* ]] && return 1
    local prev="${COMP_WORDS[COMP_CWORD-1]}"
    [[ "$prev" == "--reality" ]] && return 0
    case "$prev" in
        --target|--output|-o)
            return 1
            ;;
    esac

    local i=1 command=""
    local word
    while (( i < COMP_CWORD )); do
        word="${COMP_WORDS[i]}"
        if [[ "$word" == -* ]]; then
            i=$((i + 1))
            continue
        fi
        command="$word"
        break
    done

    case "$command" in
        shift|remove|export) ;;
        *) return 1 ;;
    esac

    i=$((i + 1))
    while (( i < COMP_CWORD )); do
        word="${COMP_WORDS[i]}"
        case "$word" in
            --target|--output|-o)
                i=$((i + 2))
                ;;
            --target=*|--output=*|-o*)
                i=$((i + 1))
                ;;
            -*)
                i=$((i + 1))
                ;;
            *)
                return 1
                ;;
        esac
    done
    return 0
}

_rlt_with_realities() {
    if _rlt_expects_reality_name; then
        COMPREPLY=( $(compgen -W "$(_rlt_reality_names)" -- "${COMP_WORDS[COMP_CWORD]}") )
        return 0
    fi
    _rlt "$@"
}

complete -F _rlt_with_realities -o nosort -o bashdefault -o default rlt
"#;

const ZSH_DYNAMIC_HOOK: &str = r#"
_rlt_reality_names() {
    local realities_dir="${XDG_DATA_HOME:-$HOME/.local/share}/reality/realities"
    local -a realities
    if [[ -d "$realities_dir" ]]; then
        realities=( "$realities_dir"/*/reality.toml(N:h:t) )
    fi
    compadd -a realities
}

_rlt_expects_reality_name() {
    [[ "${words[CURRENT]}" == -* ]] && return 1
    [[ "${words[CURRENT-1]}" == "--reality" ]] && return 0
    case "${words[CURRENT-1]}" in
        --target|--output|-o)
            return 1
            ;;
    esac

    local i=2 command=""
    local word
    while (( i < CURRENT )); do
        word="${words[i]}"
        if [[ "$word" == -* ]]; then
            i=$((i + 1))
            continue
        fi
        command="$word"
        break
    done

    case "$command" in
        shift|remove|export) ;;
        *) return 1 ;;
    esac

    i=$((i + 1))
    while (( i < CURRENT )); do
        word="${words[i]}"
        case "$word" in
            --target|--output|-o)
                i=$((i + 2))
                ;;
            --target=*|--output=*|-o*)
                i=$((i + 1))
                ;;
            -*)
                i=$((i + 1))
                ;;
            *)
                return 1
                ;;
        esac
    done
    return 0
}

_rlt_with_realities() {
    if _rlt_expects_reality_name; then
        _rlt_reality_names
    else
        _rlt "$@"
    fi
}

compdef _rlt_with_realities rlt
"#;

const FISH_DYNAMIC_HOOK: &str = r#"
function __fish_rlt_reality_names
    set -l data_home "$HOME/.local/share"
    if set -q XDG_DATA_HOME; and test -n "$XDG_DATA_HOME"
        set data_home "$XDG_DATA_HOME"
    end
    set -l realities_dir "$data_home/reality/realities"
    if test -d "$realities_dir"
        for manifest in "$realities_dir"/*/reality.toml
            if test -f "$manifest"
                basename (dirname "$manifest")
            end
        end
    end
end

complete -c rlt -f -n "__fish_seen_subcommand_from shift remove export" -a "(__fish_rlt_reality_names)" -d "Reality"
complete -c rlt -f -l reality -a "(__fish_rlt_reality_names)" -d "Reality"
"#;
