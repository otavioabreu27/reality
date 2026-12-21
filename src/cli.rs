use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use clap::{CommandFactory, Parser, Subcommand};
use serde::Serialize;

use crate::config::XdgPaths;
use crate::domain::{
    AgentTarget, BindingsState, DomainError, EnvironmentManifest, RuleSource, WorkspaceBinding,
    canonicalize_workspace, write_atomic,
};
use crate::projection::{reconcile_workspace, unproject_workspace};
use crate::rules::{add_rule, list_rules, remove_rule, resolve_target_env};
use crate::shell::{CompletionShell, DEFAULT_PROMPT_FORMAT, emit_prompt, generate_completions};
use crate::ui::Ui;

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
}

#[derive(Debug, Subcommand)]
pub enum RuleCommands {
    /// Add a markdown rule file to an environment (stored copy by default, or live with -e).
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
    let state = BindingsState::load(paths)?;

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

    let binding = state.workspaces.remove(&workspace);
    let mut removed_paths = Vec::new();
    let mut previous_env = None;

    if let Some(binding) = binding {
        previous_env = Some(binding.env.clone());
        removed_paths = unproject_workspace(&workspace, &binding)?;
        state.save(paths)?;
    }

    if ui.is_json() {
        let payload = serde_json::json!({
            "workspace": workspace.display().to_string(),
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
    let state = BindingsState::load(paths)?;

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
    let env_name = resolve_target_env(paths, explicit_env.as_deref())?;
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
    let env_name = resolve_target_env(paths, explicit_env.as_deref())?;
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
    let env_name = resolve_target_env(paths, explicit_env.as_deref())?;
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
