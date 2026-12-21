use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use clap::{CommandFactory, Parser, Subcommand};
use serde::Serialize;

use crate::config::XdgPaths;
use crate::doctor::{CheckStatus, run_doctor};
use crate::domain::{
    AgentTarget, BindingsState, DomainError, EnvironmentManifest, RuleSource, SkillSource,
    WorkspaceBinding, canonicalize_workspace, resolve_target_env, write_atomic,
};
use crate::git_source::{
    InstallTarget, UpdateStatus, classify_install_target, install_git_skills, resolve_git_skills,
    select_skills, short_sha, update_env_git_skills,
};
use crate::global::{adopt_global, global_off, global_restore, global_use, init_global};
use crate::projection::{reconcile_all_bound_workspaces, reconcile_workspace, unproject_workspace};
use crate::rules::{add_rule, list_rules, remove_rule};
use crate::shell::{CompletionShell, DEFAULT_PROMPT_FORMAT, emit_prompt, generate_completions};
use crate::store::{install_local_skill, uninstall_skill};
use crate::ui::{TerminalPrompter, Ui};

#[derive(Debug, Parser)]
#[command(
    name = "ctx",
    version,
    about = "Isolated skill and rule environment manager for AI workspaces"
)]
pub struct Cli {
    /// Suppress non-essential output.
    #[arg(short, long, global = true)]
    pub quiet: bool,

    /// Emit machine-readable JSON on stdout and suppress terminal animations.
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Create a new closed environment (empty, cloned via --from, or imported via --file).
    Create {
        /// Environment name (ASCII alphanumeric, `-`, `_`).
        name: String,
        /// Optional description stored in the environment manifest.
        #[arg(short, long)]
        description: Option<String>,
        /// Clone skills and rules from an existing environment into a new independent copy.
        #[arg(long, conflicts_with = "file")]
        from: Option<String>,
        /// Import skills and rules from a declarative TOML manifest file.
        #[arg(long, conflicts_with = "from")]
        file: Option<PathBuf>,
    },

    /// List all managed environments with package and bound workspace counts.
    List,

    /// Remove an environment (refuses if bound to living workspaces unless --force).
    Remove {
        /// Environment name to remove.
        name: String,
        /// Unbind and unproject all living bound workspaces before deleting.
        #[arg(long)]
        force: bool,
    },

    /// Activate an environment in the current workspace.
    Use {
        /// Environment name to activate.
        name: String,
        /// Override active agent targets for this workspace binding (repeatable).
        #[arg(long = "target", value_enum)]
        targets: Vec<AgentTarget>,
    },

    /// Deactivate and clean up the active environment projection in the current workspace.
    Off,

    /// Show the current workspace's active environment, targets, and projected items.
    Status,

    /// Audit environments, skill store references, workspace bindings, and local Git exclusions.
    Doctor {
        /// Automatically prune stale bindings, repair missing/broken symlinks, and restore Git exclusions.
        #[arg(long)]
        fix: bool,
    },

    /// Export an environment's declarative TOML manifest to stdout or a file.
    Export {
        /// Environment name to export.
        name: String,
        /// Write the exported TOML manifest to this path instead of stdout.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },

    /// Manage persistent instruction rules inside an environment.
    Rule {
        #[command(subcommand)]
        command: RuleCommands,
    },

    /// Print the active environment name for shell prompts (fast, side-effect-free).
    Prompt {
        /// Output template supporting `{env}` placeholder.
        #[arg(long, default_value = DEFAULT_PROMPT_FORMAT)]
        format: String,
        /// Omit scope prefix (e.g. `global:`) when resolved from global scope.
        #[arg(long)]
        bare: bool,
    },

    /// Generate native shell completion scripts with dynamic environment name hooks.
    Completions {
        /// Target shell (`bash`, `zsh`, or `fish`).
        #[arg(value_enum)]
        shell: CompletionShell,
    },

    /// Install a skill package from a local directory or Git/GitHub repository.
    Install {
        /// Local skill path or Git spec (`owner/repo[@skill1,skill2][#ref]` or full Git URL).
        source: String,
        /// Link directly to the authoring directory as an Editable Skill (local paths only).
        #[arg(short, long)]
        editable: bool,
        /// Install all discovered skills from a multi-skill Git repository without prompting.
        #[arg(long)]
        all: bool,
        /// Target environment name (defaults to current workspace's active binding).
        #[arg(long)]
        env: Option<String>,
    },

    /// Update Git-backed skills from upstream repositories and refresh bound workspaces.
    Update {
        /// Optional skill name to update (defaults to all Git-backed skills in the environment).
        skill: Option<String>,
        /// Target environment name (defaults to current workspace's active binding).
        #[arg(long)]
        env: Option<String>,
    },

    /// List all skills installed in an environment.
    Packages {
        /// Target environment name (defaults to current workspace's active binding).
        #[arg(long)]
        env: Option<String>,
    },

    /// Uninstall a skill from an environment and remove its projected symlinks.
    Uninstall {
        /// Skill name to uninstall.
        skill: String,
        /// Target environment name (defaults to current workspace's active binding).
        #[arg(long)]
        env: Option<String>,
    },

    /// Onboard this machine by snapshotting and adopting unmanaged global skills and rules.
    Init {
        /// Target environment to import discovered global items into (created if missing).
        #[arg(long)]
        into: Option<String>,
        /// Accept defaults without interactive confirmation prompts.
        #[arg(short, long)]
        yes: bool,
    },

    /// Sweep newly dropped unmanaged global skills and rules into an environment.
    Adopt {
        /// Target environment to import unmanaged global items into.
        #[arg(long)]
        into: Option<String>,
    },

    /// Manage the explicit, reversible machine-global scope (`~/.agents`, `~/.claude`).
    Global {
        #[command(subcommand)]
        command: GlobalCommands,
    },
}

#[derive(Debug, Subcommand)]
pub enum GlobalCommands {
    /// Explicitly project an environment into global agent target folders (with leakage warning).
    Use {
        /// Environment name to project globally.
        env: String,
    },

    /// Remove managed global projections and return to strict per-workspace isolation.
    Off,

    /// Unproject managed global links and restore real global files from a snapshot environment.
    Restore {
        /// Snapshot environment name to restore (defaults to `pre-ctx-global`).
        snapshot: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum RuleCommands {
    /// Add a markdown rule file to an environment (stored copy by default, or editable with -e).
    Add {
        /// Path to the markdown rule file.
        path: PathBuf,
        /// Override the normalized rule slug name.
        #[arg(long)]
        name: Option<String>,
        /// Link the source file directly so edits take effect immediately.
        #[arg(short, long)]
        editable: bool,
        /// Target environment (defaults to the active workspace environment).
        #[arg(long)]
        env: Option<String>,
    },

    /// List rules configured in an environment.
    List {
        /// Target environment (defaults to the active workspace environment).
        #[arg(long)]
        env: Option<String>,
    },

    /// Remove a rule from an environment and unproject it from bound workspaces.
    Remove {
        /// Rule slug to remove.
        slug: String,
        /// Target environment (defaults to the active workspace environment).
        #[arg(long)]
        env: Option<String>,
    },
}

#[derive(Debug, Serialize)]
struct EnvSummaryJson {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    skills: usize,
    rules: usize,
    bound_workspaces: usize,
}

#[derive(Debug, Serialize)]
struct StatusJson {
    workspace: String,
    bound: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    env: Option<String>,
    targets: Vec<String>,
    projected_paths: Vec<String>,
    collisions: Vec<String>,
}

#[derive(Debug, Serialize)]
struct PackageJson {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    source_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    git_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
}

pub fn run<U: Ui>(cli: Cli, paths: &XdgPaths, ui: &U) -> Result<()> {
    match cli.command {
        Commands::Create {
            name,
            description,
            from,
            file,
        } => cmd_create(paths, ui, &name, description, from.as_deref(), file.as_deref()),
        Commands::List => cmd_list(paths, ui),
        Commands::Remove { name, force } => cmd_remove(paths, ui, &name, force),
        Commands::Use { name, targets } => cmd_use(paths, ui, &name, targets),
        Commands::Off => cmd_off(paths, ui),
        Commands::Status => cmd_status(paths, ui),
        Commands::Doctor { fix } => cmd_doctor(paths, ui, fix),
        Commands::Export { name, output } => cmd_export(paths, ui, &name, output.as_deref()),
        Commands::Rule { command } => match command {
            RuleCommands::Add {
                path,
                name,
                editable,
                env,
            } => cmd_rule_add(paths, ui, path, name, editable, env),
            RuleCommands::List { env } => cmd_rule_list(paths, ui, env),
            RuleCommands::Remove { slug, env } => cmd_rule_remove(paths, ui, &slug, env),
        },
        Commands::Prompt { format, bare } => emit_prompt(paths, &format, bare),
        Commands::Completions { shell } => {
            let mut cmd = Cli::command();
            let mut stdout = io::stdout().lock();
            generate_completions(shell, &mut cmd, &mut stdout)
        }
        Commands::Install {
            source,
            editable,
            all,
            env,
        } => cmd_install(paths, ui, &source, editable, all, env.as_deref()),
        Commands::Update { skill, env } => {
            cmd_update(paths, ui, skill.as_deref(), env.as_deref())
        }
        Commands::Packages { env } => cmd_packages(paths, ui, env.as_deref()),
        Commands::Uninstall { skill, env } => cmd_uninstall(paths, ui, &skill, env.as_deref()),
        Commands::Init { into, yes } => cmd_init(paths, ui, into.as_deref(), yes),
        Commands::Adopt { into } => cmd_adopt(paths, ui, into.as_deref()),
        Commands::Global { command } => match command {
            GlobalCommands::Use { env } => cmd_global_use(paths, ui, &env),
            GlobalCommands::Off => cmd_global_off(paths, ui),
            GlobalCommands::Restore { snapshot } => {
                cmd_global_restore(paths, ui, snapshot.as_deref())
            }
        },
    }
}

fn cmd_create<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    name: &str,
    description: Option<String>,
    from: Option<&str>,
    file: Option<&Path>,
) -> Result<()> {
    let started = Instant::now();
    let label = match (from, file) {
        (Some(src), _) => format!("Cloning environment '{src}' into '{name}'"),
        (_, Some(path)) => format!("Importing environment '{name}' from {}", path.display()),
        (None, None) => format!("Creating environment '{name}'"),
    };
    let manifest = ui.with_spinner(&label, || match (from, file) {
        (Some(src), _) => EnvironmentManifest::clone_from(paths, name, src, description),
        (_, Some(path)) => EnvironmentManifest::create_from_file(paths, name, path, description),
        (None, None) => EnvironmentManifest::create_empty(paths, name, description),
    })?;

    if ui.is_json() {
        let json = serde_json::to_string_pretty(&manifest)?;
        ui.emit_json(&json);
    } else {
        let msg = match (from, file) {
            (Some(src), _) => format!("Cloned environment '{src}' into '{}'", manifest.name),
            (_, Some(path)) => format!(
                "Imported environment '{}' from {}",
                manifest.name,
                path.display()
            ),
            (None, None) => format!("Created environment '{}'", manifest.name),
        };
        ui.success(&msg, Some(started.elapsed()));
    }
    Ok(())
}

fn cmd_list<U: Ui>(paths: &XdgPaths, ui: &U) -> Result<()> {
    let envs = EnvironmentManifest::load_all(paths)?;
    let mut state = BindingsState::load(paths)?;
    if !state.prune_orphans().is_empty() {
        state.save(paths)?;
    }

    let summaries: Vec<EnvSummaryJson> = envs
        .into_iter()
        .map(|env| {
            let bound_workspaces = state.living_count_for(&env.name);
            EnvSummaryJson {
                name: env.name,
                description: env.description,
                skills: env.skills.len(),
                rules: env.rules.len(),
                bound_workspaces,
            }
        })
        .collect();

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&summaries)?);
        return Ok(());
    }

    if summaries.is_empty() {
        ui.println("No environments found. Create one with `ctx create <name>`.");
        return Ok(());
    }

    for s in summaries {
        let ws_word = if s.bound_workspaces == 1 {
            "workspace"
        } else {
            "workspaces"
        };
        ui.println(&format!(
            "{}  {} skills  {} rules  {} {}",
            s.name, s.skills, s.rules, s.bound_workspaces, ws_word
        ));
    }
    Ok(())
}

fn cmd_remove<U: Ui>(paths: &XdgPaths, ui: &U, name: &str, force: bool) -> Result<()> {
    let started = Instant::now();
    // Ensure the environment exists before checking bindings.
    let _ = EnvironmentManifest::load(paths, name)?;
    let mut state = BindingsState::load(paths)?;
    let pruned = state.prune_orphans();
    if !pruned.is_empty() {
        state.save(paths)?;
    }
    let living = state.living_workspaces_for(name);

    if !living.is_empty() && !force {
        let list = living
            .iter()
            .map(|p| format!("  - {}", p.display()))
            .collect::<Vec<_>>()
            .join("\n");
        return Err(DomainError::EnvStillBound {
            env: name.to_string(),
            count: living.len(),
            list,
        }
        .into());
    }

    let mut unbound = 0usize;
    if force {
        let bound_all: Vec<_> = state
            .workspaces
            .iter()
            .filter(|(_, b)| b.env == name)
            .map(|(p, b)| (p.clone(), b.clone()))
            .collect();
        for (ws_path, binding) in bound_all {
            if ws_path.exists() {
                unproject_workspace(&ws_path, &binding)?;
                unbound += 1;
            }
            state.workspaces.remove(&ws_path);
        }
        state.save(paths)?;
    } else {
        // Prune any dead/non-existent bindings referencing this env.
        state.workspaces.retain(|_, b| b.env != name);
        state.save(paths)?;
    }

    let env_dir = paths.env_dir(name);
    if env_dir.exists() {
        fs::remove_dir_all(&env_dir)
            .with_context(|| format!("failed to remove environment directory {}", env_dir.display()))?;
    }

    if ui.is_json() {
        let payload = serde_json::json!({
            "removed": name,
            "unbound_workspaces": unbound,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        let extra = if unbound > 0 {
            format!(" (unbound {unbound} workspace(s))")
        } else {
            String::new()
        };
        ui.success(
            &format!("Removed environment '{name}'{extra}"),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_use<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    name: &str,
    target_overrides: Vec<AgentTarget>,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let workspace = canonicalize_workspace(&cwd)?;
    let env = EnvironmentManifest::load(paths, name)?;
    let config = paths.load_config()?;

    let targets = if target_overrides.is_empty() {
        config.default_targets
    } else {
        target_overrides
    };

    let mut state = BindingsState::load(paths)?;
    state.prune_orphans();
    let previous = state.workspaces.get(&workspace).cloned();

    let report = ui.with_spinner(
        &format!("Projecting '{name}' into {}", workspace.display()),
        || reconcile_workspace(paths, &env, &workspace, &targets, previous.as_ref()),
    )?;

    for collision in &report.collisions {
        ui.warn(&format!(
            "skipped '{}' ({})",
            collision.rel_path, collision.reason
        ));
    }

    let binding = WorkspaceBinding {
        env: env.name.clone(),
        targets: targets.clone(),
        projected_paths: report.projected_paths.clone(),
        collisions: report
            .collisions
            .iter()
            .map(|c| format!("{}: {}", c.rel_path, c.reason))
            .collect(),
    };
    state.workspaces.insert(workspace.clone(), binding);
    state.save(paths)?;

    if ui.is_json() {
        let status = StatusJson {
            workspace: workspace.display().to_string(),
            bound: true,
            env: Some(env.name),
            targets: targets.iter().map(|t| t.as_str().to_string()).collect(),
            projected_paths: report.projected_paths,
            collisions: report
                .collisions
                .into_iter()
                .map(|c| format!("{}: {}", c.rel_path, c.reason))
                .collect(),
        };
        ui.emit_json(&serde_json::to_string_pretty(&status)?);
    } else {
        let targets_str = targets
            .iter()
            .map(AgentTarget::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        ui.success(
            &format!("Activated '{}' (targets: {})", env.name, targets_str),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_off<U: Ui>(paths: &XdgPaths, ui: &U) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let workspace = canonicalize_workspace(&cwd)?;
    let mut state = BindingsState::load(paths)?;
    let pruned = !state.prune_orphans().is_empty();

    let matched_root = state.find_for_dir(&workspace).map(|(root, _)| root.clone());
    let binding = matched_root
        .as_ref()
        .and_then(|root| state.workspaces.remove(root));
    let mut removed_paths = Vec::new();
    let mut previous_env = None;

    if let (Some(root), Some(binding)) = (&matched_root, binding) {
        previous_env = Some(binding.env.clone());
        removed_paths = unproject_workspace(root, &binding)?;
        state.save(paths)?;
    } else if pruned {
        state.save(paths)?;
    }

    let reported_workspace = matched_root.as_deref().unwrap_or(workspace.as_path());
    if ui.is_json() {
        let payload = serde_json::json!({
            "workspace": reported_workspace.display().to_string(),
            "deactivated": previous_env,
            "removed_paths": removed_paths,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else if let Some(env_name) = previous_env {
        ui.success(
            &format!("Deactivated '{env_name}'"),
            Some(started.elapsed()),
        );
    } else {
        ui.println("No environment is active in this workspace.");
    }
    Ok(())
}

fn cmd_status<U: Ui>(paths: &XdgPaths, ui: &U) -> Result<()> {
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let workspace = canonicalize_workspace(&cwd)?;
    let mut state = BindingsState::load(paths)?;
    if !state.prune_orphans().is_empty() {
        state.save(paths)?;
    }

    let matched = state.find_for_dir(&workspace);

    if ui.is_json() {
        let status = match matched {
            Some((root, binding)) => StatusJson {
                workspace: root.display().to_string(),
                bound: true,
                env: Some(binding.env.clone()),
                targets: binding
                    .targets
                    .iter()
                    .map(|t| t.as_str().to_string())
                    .collect(),
                projected_paths: binding.projected_paths.clone(),
                collisions: binding.collisions.clone(),
            },
            None => StatusJson {
                workspace: workspace.display().to_string(),
                bound: false,
                env: None,
                targets: Vec::new(),
                projected_paths: Vec::new(),
                collisions: Vec::new(),
            },
        };
        ui.emit_json(&serde_json::to_string_pretty(&status)?);
        return Ok(());
    }

    match matched {
        Some((root, binding)) => {
            let targets_str = binding
                .targets
                .iter()
                .map(AgentTarget::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            ui.println(&format!("Environment: {}", binding.env));
            ui.println(&format!("Workspace:   {}", root.display()));
            ui.println(&format!("Targets:     {targets_str}"));
            if binding.projected_paths.is_empty() {
                ui.println("Projected:   (none)");
            } else {
                ui.println("Projected:");
                for p in &binding.projected_paths {
                    ui.println(&format!("  - {p}"));
                }
            }
            if !binding.collisions.is_empty() {
                ui.println("Collisions:");
                for c in &binding.collisions {
                    ui.println(&format!("  - {c}"));
                }
            }
        }
        None => {
            ui.println(&format!("Workspace:   {}", workspace.display()));
            ui.println("Environment: (none)");
        }
    }
    Ok(())
}

fn cmd_doctor<U: Ui>(paths: &XdgPaths, ui: &U, fix: bool) -> Result<()> {
    let report = ui.with_spinner("Running diagnostics", || run_doctor(paths, fix))?;

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&report)?);
    } else {
        for f in &report.findings {
            let label = match f.status {
                CheckStatus::Ok => "ok",
                CheckStatus::Warning => "warn",
                CheckStatus::Error => "error",
                CheckStatus::Fixed => "fixed",
            };
            ui.println(&format!("[{label}] {} ({}): {}", f.scope, f.code, f.message));
            if let Some(hint) = &f.hint {
                ui.println(&format!("       hint: {hint}"));
            }
        }
        ui.println(&format!(
            "Summary: {} ok, {} fixed, {} warning(s), {} error(s)",
            report.summary.ok,
            report.summary.fixed,
            report.summary.warnings,
            report.summary.errors
        ));
    }

    if !report.healthy {
        anyhow::bail!(
            "doctor found {} unresolved issue(s)",
            report.summary.unresolved
        );
    }
    Ok(())
}

fn cmd_export<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    name: &str,
    output: Option<&Path>,
) -> Result<()> {
    let started = Instant::now();
    let manifest = EnvironmentManifest::load(paths, name)?;
    let toml_str = manifest.to_toml_string()?;

    match output {
        Some(path) => {
            write_atomic(path, toml_str.as_bytes())?;
            if ui.is_json() {
                let payload = serde_json::json!({
                    "env": manifest.name,
                    "output": path.display().to_string(),
                });
                ui.emit_json(&serde_json::to_string_pretty(&payload)?);
            } else {
                ui.success(
                    &format!("Exported environment '{}' to {}", manifest.name, path.display()),
                    Some(started.elapsed()),
                );
            }
        }
        None => {
            // Write pure declarative TOML directly to stdout with zero UI chrome.
            let mut stdout = io::stdout().lock();
            stdout
                .write_all(toml_str.as_bytes())
                .context("failed to write exported manifest to stdout")?;
            stdout
                .flush()
                .context("failed to flush exported manifest to stdout")?;
        }
    }
    Ok(())
}

fn cmd_rule_add<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    path: PathBuf,
    name: Option<String>,
    editable: bool,
    explicit_env: Option<String>,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let env_name = resolve_target_env(paths, &cwd, explicit_env.as_deref())?;
    let result = ui.with_spinner(&format!("Adding rule to '{env_name}'"), || {
        add_rule(paths, &env_name, &path, name.as_deref(), editable)
    })?;

    if ui.is_json() {
        let payload = serde_json::json!({
            "env": env_name,
            "rule": result.entry,
            "replaced": result.replaced,
            "reconciled_workspaces": result.reconciled_workspaces,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        let verb = if result.replaced { "Updated" } else { "Added" };
        let mode = if editable { "editable" } else { "stored" };
        ui.success(
            &format!(
                "{verb} rule '{}' ({mode}) in '{}' ({} workspace(s) reconciled)",
                result.entry.slug, env_name, result.reconciled_workspaces
            ),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_rule_list<U: Ui>(paths: &XdgPaths, ui: &U, explicit_env: Option<String>) -> Result<()> {
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let env_name = resolve_target_env(paths, &cwd, explicit_env.as_deref())?;
    let rules = list_rules(paths, &env_name)?;

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&rules)?);
        return Ok(());
    }

    if rules.is_empty() {
        ui.println(&format!(
            "No rules in environment '{env_name}'. Add one with `ctx rule add <path>`."
        ));
        return Ok(());
    }

    for rule in rules {
        let mode = match &rule.source {
            RuleSource::Store { .. } => "store",
            RuleSource::Editable { .. } => "editable",
        };
        let desc = rule
            .description
            .as_deref()
            .map(|d| format!("  {d}"))
            .unwrap_or_default();
        ui.println(&format!("{}  [{mode}]{desc}", rule.slug));
    }
    Ok(())
}

fn cmd_rule_remove<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    slug: &str,
    explicit_env: Option<String>,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let env_name = resolve_target_env(paths, &cwd, explicit_env.as_deref())?;
    let result = ui.with_spinner(&format!("Removing rule '{slug}' from '{env_name}'"), || {
        remove_rule(paths, &env_name, slug)
    })?;

    if ui.is_json() {
        let payload = serde_json::json!({
            "env": env_name,
            "removed": result.entry.slug,
            "reconciled_workspaces": result.reconciled_workspaces,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        ui.success(
            &format!(
                "Removed rule '{}' from '{}' ({} workspace(s) reconciled)",
                result.entry.slug, env_name, result.reconciled_workspaces
            ),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_install<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    source: &str,
    editable: bool,
    install_all: bool,
    env_override: Option<&str>,
) -> Result<()> {
    let config = paths.load_config()?;
    let target = classify_install_target(source, &config.effective_git_base_url())?;

    match target {
        InstallTarget::LocalPath(local_path) => {
            cmd_install_local(paths, ui, &local_path, editable, env_override)
        }
        InstallTarget::Git(spec) => {
            cmd_install_git(paths, ui, spec, editable, install_all, env_override)
        }
    }
}

fn cmd_install_local<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    local_path: &PathBuf,
    editable: bool,
    env_override: Option<&str>,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let env_name = resolve_target_env(paths, &cwd, env_override)?;

    let mode_label = if editable { "editable" } else { "store" };
    ui.step(&format!(
        "Validating skill at {} ({mode_label})",
        local_path.display()
    ));

    let (entry, reused_cache) = ui.with_spinner(
        &format!("Installing skill into '{env_name}'"),
        || install_local_skill(paths, &env_name, local_path, editable),
    )?;

    if !editable && reused_cache {
        ui.step("Reused existing cached revision in Skill Store");
    }

    let reports = ui.with_spinner(
        &format!("Refreshing bound workspaces for '{env_name}'"),
        || reconcile_all_bound_workspaces(paths, &env_name),
    )?;

    let mut collisions_out = Vec::new();
    for (ws_root, report) in &reports {
        for collision in &report.collisions {
            ui.warn(&format!(
                "{}: skipped '{}' ({})",
                ws_root.display(),
                collision.rel_path,
                collision.reason
            ));
            collisions_out.push(format!(
                "{}: {}: {}",
                ws_root.display(),
                collision.rel_path,
                collision.reason
            ));
        }
    }

    if ui.is_json() {
        let (source_kind, source_path, content_hash) = describe_skill_source(&entry.source);
        let payload = serde_json::json!({
            "env": env_name,
            "name": entry.name,
            "description": entry.description,
            "source_kind": source_kind,
            "source_path": source_path,
            "content_hash": content_hash,
            "reused_cache": reused_cache,
            "refreshed_workspaces": reports.len(),
            "collisions": collisions_out,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        let cache_note = if editable {
            "editable"
        } else if reused_cache {
            "store, cached"
        } else {
            "store"
        };
        let ws_note = if reports.is_empty() {
            String::new()
        } else {
            format!(" across {} workspace(s)", reports.len())
        };
        ui.success(
            &format!(
                "Installed '{}' into '{env_name}' ({cache_note}){ws_note}",
                entry.name
            ),
            Some(started.elapsed()),
        );
    }

    Ok(())
}

fn cmd_install_git<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    spec: crate::git_source::GitSkillSpec,
    editable: bool,
    install_all: bool,
    env_override: Option<&str>,
) -> Result<()> {
    if editable {
        anyhow::bail!("--editable is only supported for local skill paths, not Git repositories");
    }

    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let env_name = resolve_target_env(paths, &cwd, env_override)?;

    ui.step(&format!("Resolving Git source {}", spec.url));
    let (snapshot, reused_cache) = resolve_git_skills(paths, &spec, ui)?;
    if reused_cache {
        ui.step(&format!(
            "Reused cached revision {} from Skill Store",
            short_sha(&snapshot.commit)
        ));
    }

    let selected = select_skills(
        &snapshot,
        &spec,
        install_all,
        ui.is_interactive(),
        &TerminalPrompter,
    )?;

    let installed = install_git_skills(
        paths,
        &env_name,
        &snapshot,
        &selected,
        spec.git_ref.as_deref(),
    )?;

    let reports = ui.with_spinner(
        &format!("Refreshing bound workspaces for '{env_name}'"),
        || reconcile_all_bound_workspaces(paths, &env_name),
    )?;

    let mut collisions_out = Vec::new();
    for (ws_root, report) in &reports {
        for collision in &report.collisions {
            ui.warn(&format!(
                "{}: skipped '{}' ({})",
                ws_root.display(),
                collision.rel_path,
                collision.reason
            ));
            collisions_out.push(format!(
                "{}: {}: {}",
                ws_root.display(),
                collision.rel_path,
                collision.reason
            ));
        }
    }

    if ui.is_json() {
        if installed.len() == 1 {
            let entry = &installed[0];
            let (source_kind, source_path, content_hash) = describe_skill_source(&entry.source);
            let payload = serde_json::json!({
                "env": env_name,
                "name": entry.name,
                "description": entry.description,
                "source_kind": source_kind,
                "source_path": source_path,
                "git_ref": spec.git_ref,
                "commit": snapshot.commit,
                "content_hash": content_hash,
                "reused_cache": reused_cache,
                "refreshed_workspaces": reports.len(),
                "collisions": collisions_out,
                "installed": installed.iter().map(|e| &e.name).collect::<Vec<_>>(),
            });
            ui.emit_json(&serde_json::to_string_pretty(&payload)?);
        } else {
            let items: Vec<_> = installed
                .iter()
                .map(|entry| {
                    let (source_kind, source_path, content_hash) =
                        describe_skill_source(&entry.source);
                    serde_json::json!({
                        "name": entry.name,
                        "description": entry.description,
                        "source_kind": source_kind,
                        "source_path": source_path,
                        "git_ref": spec.git_ref,
                        "commit": snapshot.commit,
                        "content_hash": content_hash,
                    })
                })
                .collect();
            let payload = serde_json::json!({
                "env": env_name,
                "source_kind": "git",
                "source_path": snapshot.url,
                "git_ref": spec.git_ref,
                "commit": snapshot.commit,
                "reused_cache": reused_cache,
                "installed": items,
                "refreshed_workspaces": reports.len(),
                "collisions": collisions_out,
            });
            ui.emit_json(&serde_json::to_string_pretty(&payload)?);
        }
    } else {
        let cache_note = if reused_cache {
            format!("git @ {}, cached", short_sha(&snapshot.commit))
        } else {
            format!("git @ {}", short_sha(&snapshot.commit))
        };
        let ws_note = if reports.is_empty() {
            String::new()
        } else {
            format!(" across {} workspace(s)", reports.len())
        };
        let names = installed
            .iter()
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        ui.success(
            &format!("Installed '{names}' into '{env_name}' ({cache_note}){ws_note}"),
            Some(started.elapsed()),
        );
    }

    Ok(())
}

fn cmd_update<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    skill_filter: Option<&str>,
    env_override: Option<&str>,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let env_name = resolve_target_env(paths, &cwd, env_override)?;

    let mut report = update_env_git_skills(paths, &env_name, skill_filter, ui)?;

    if report.updated_count > 0 {
        let ws_reports = ui.with_spinner(
            &format!("Refreshing bound workspaces for '{env_name}'"),
            || reconcile_all_bound_workspaces(paths, &env_name),
        )?;
        report.refreshed_workspaces = ws_reports.len();
    }

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if report.items.is_empty() {
        ui.println(&format!(
            "No Git-backed skills installed in '{env_name}'."
        ));
        return Ok(());
    }

    for item in &report.items {
        match item.status {
            UpdateStatus::Updated => ui.println(&format!(
                "{}  updated {} -> {}",
                item.name,
                short_sha(&item.old_commit),
                short_sha(&item.new_commit)
            )),
            UpdateStatus::UpToDate => ui.println(&format!(
                "{}  up to date ({})",
                item.name,
                short_sha(&item.old_commit)
            )),
            UpdateStatus::Pinned => ui.println(&format!(
                "{}  pinned at {} (unchanged)",
                item.name,
                short_sha(&item.old_commit)
            )),
        }
    }

    let ws_note = if report.refreshed_workspaces == 0 {
        String::new()
    } else {
        format!(" across {} workspace(s)", report.refreshed_workspaces)
    };
    ui.success(
        &format!(
            "Updated {} skill(s) in '{env_name}'{ws_note}",
            report.updated_count
        ),
        Some(started.elapsed()),
    );
    Ok(())
}

fn cmd_packages<U: Ui>(paths: &XdgPaths, ui: &U, env_override: Option<&str>) -> Result<()> {
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let env_name = resolve_target_env(paths, &cwd, env_override)?;
    let manifest = EnvironmentManifest::load(paths, &env_name)?;

    let packages: Vec<PackageJson> = manifest
        .skills
        .into_iter()
        .map(|s| {
            let (source_kind, source_path, content_hash) = describe_skill_source(&s.source);
            let (git_ref, commit) = match &s.source {
                SkillSource::Git {
                    git_ref, commit, ..
                } => (git_ref.clone(), Some(commit.clone())),
                _ => (None, None),
            };
            PackageJson {
                name: s.name,
                description: s.description,
                source_kind,
                source_path,
                content_hash,
                git_ref,
                commit,
            }
        })
        .collect();

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&packages)?);
        return Ok(());
    }

    if packages.is_empty() {
        ui.println(&format!("No skills installed in '{env_name}'."));
        return Ok(());
    }

    for pkg in packages {
        let kind_label = match pkg.source_kind.as_str() {
            "editable" => "editable".to_string(),
            "local-store" => "store".to_string(),
            "git" => match &pkg.commit {
                Some(sha) => format!("git@{}", short_sha(sha)),
                None => "git".to_string(),
            },
            other => other.to_string(),
        };
        let desc = pkg.description.unwrap_or_default();
        if desc.is_empty() {
            ui.println(&format!("{}  [{}]", pkg.name, kind_label));
        } else {
            ui.println(&format!("{}  [{}]  {}", pkg.name, kind_label, desc));
        }
    }
    Ok(())
}

fn cmd_uninstall<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    skill_name: &str,
    env_override: Option<&str>,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let env_name = resolve_target_env(paths, &cwd, env_override)?;

    let removed = uninstall_skill(paths, &env_name, skill_name)?;
    let reports = ui.with_spinner(
        &format!("Refreshing bound workspaces for '{env_name}'"),
        || reconcile_all_bound_workspaces(paths, &env_name),
    )?;

    if ui.is_json() {
        let payload = serde_json::json!({
            "env": env_name,
            "uninstalled": removed.name,
            "refreshed_workspaces": reports.len(),
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        let ws_note = if reports.is_empty() {
            String::new()
        } else {
            format!(" across {} workspace(s)", reports.len())
        };
        ui.success(
            &format!("Uninstalled '{}' from '{env_name}'{ws_note}", removed.name),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_init<U: Ui>(paths: &XdgPaths, ui: &U, into: Option<&str>, yes: bool) -> Result<()> {
    let started = Instant::now();
    let prompter = TerminalPrompter;
    let interactive = ui.is_interactive();
    let report = init_global(paths, into, yes, interactive, &prompter)?;

    for w in &report.warnings {
        ui.warn(w);
    }

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if report.already_clean {
        ui.success(
            "Global agent folders are already clean (no unmanaged items found)",
            Some(started.elapsed()),
        );
        return Ok(());
    }

    let snap_note = report
        .snapshot_env
        .as_deref()
        .map(|s| format!("snapshot '{s}', "))
        .unwrap_or_default();
    let target = report.target_env.as_deref().unwrap_or("default");
    ui.success(
        &format!(
            "Initialized ({snap_note}adopted {} skill(s) and {} rule(s) into '{target}', removed {} global item(s))",
            report.adopted_skills.len(),
            report.adopted_rules.len(),
            report.removed_global_paths.len(),
        ),
        Some(started.elapsed()),
    );
    Ok(())
}

fn cmd_adopt<U: Ui>(paths: &XdgPaths, ui: &U, into: Option<&str>) -> Result<()> {
    let started = Instant::now();
    let prompter = TerminalPrompter;
    let interactive = ui.is_interactive();
    let report = adopt_global(paths, into, interactive, &prompter)?;

    for w in &report.warnings {
        ui.warn(w);
    }

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if report.nothing_to_adopt {
        ui.println("No unmanaged global items found to adopt.");
        return Ok(());
    }

    let target = report.target_env.as_deref().unwrap_or("default");
    ui.success(
        &format!(
            "Adopted {} skill(s) and {} rule(s) into '{target}' (removed {} global item(s), {} workspace(s) reconciled)",
            report.adopted_skills.len(),
            report.adopted_rules.len(),
            report.removed_global_paths.len(),
            report.reconciled_workspaces,
        ),
        Some(started.elapsed()),
    );
    Ok(())
}

fn cmd_global_use<U: Ui>(paths: &XdgPaths, ui: &U, env_name: &str) -> Result<()> {
    let started = Instant::now();
    let report = ui.with_spinner(
        &format!("Projecting '{env_name}' globally"),
        || global_use(paths, env_name),
    )?;

    for collision in &report.collisions {
        ui.warn(&format!("skipped {collision}"));
    }
    ui.warn(&report.warning);

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&report)?);
    } else {
        let targets_str = report.targets.join(", ");
        ui.success(
            &format!(
                "Activated global environment '{}' (targets: {targets_str})",
                report.env
            ),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_global_off<U: Ui>(paths: &XdgPaths, ui: &U) -> Result<()> {
    let started = Instant::now();
    let report = global_off(paths)?;

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&report)?);
    } else if let Some(env_name) = report.deactivated {
        ui.success(
            &format!(
                "Deactivated global environment '{env_name}' (removed {} link(s))",
                report.removed_paths.len()
            ),
            Some(started.elapsed()),
        );
    } else {
        ui.println("No global environment is currently active.");
    }
    Ok(())
}

fn cmd_global_restore<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    snapshot: Option<&str>,
) -> Result<()> {
    let started = Instant::now();
    let report = ui.with_spinner("Restoring global agent folders", || {
        global_restore(paths, snapshot)
    })?;

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&report)?);
    } else {
        ui.success(
            &format!(
                "Restored {} global item(s) from '{}'",
                report.restored_paths.len(),
                report.snapshot
            ),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn describe_skill_source(source: &SkillSource) -> (String, Option<String>, Option<String>) {
    match source {
        SkillSource::LocalStore {
            origin,
            content_hash,
        } => (
            "local-store".to_string(),
            Some(origin.display().to_string()),
            content_hash.clone(),
        ),
        SkillSource::Editable { path } => (
            "editable".to_string(),
            Some(path.display().to_string()),
            None,
        ),
        SkillSource::Git {
            url, content_hash, ..
        } => ("git".to_string(), Some(url.clone()), content_hash.clone()),
    }
}
