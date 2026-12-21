use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use clap::{CommandFactory, Parser, Subcommand};
use serde::Serialize;

use crate::config::XdgPaths;
use crate::doctor::{run_doctor, CheckStatus};
use crate::domain::{
    canonicalize_workspace, resolve_target_reality, write_atomic, AgentTarget, BindingsState,
    DomainError, RealityManifest, RuleSource, SkillSource, WorkspaceBinding,
};
use crate::git_source::{
    classify_install_target, install_git_skills, resolve_git_skills, select_skills, short_sha,
    update_reality_git_skills, InstallTarget, UpdateStatus,
};
use crate::global::{
    adopt_global, global_off, global_restore, global_shift, init_global,
    reconcile_global_projection, GlobalRefreshReport,
};
use crate::projection::{
    reconcile_all_bound_workspaces, reconcile_workspace, unproject_workspace, ReconcileReport,
};
use crate::rules::{add_rule, list_rules, remove_rule};
use crate::shell::{emit_prompt, generate_completions, CompletionShell, DEFAULT_PROMPT_FORMAT};
use crate::store::{install_local_skill, uninstall_skill};
use crate::ui::{TerminalPrompter, Ui};

#[derive(Debug, Parser)]
#[command(
    name = "rlt",
    version,
    about = "Manage isolated Realities of skills and rules for AI workspaces"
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
    /// Create a new closed Reality (empty, cloned via --from, or imported via --file).
    Create {
        /// Reality name (ASCII alphanumeric, `-`, `_`).
        name: String,
        /// Optional description stored in the Reality manifest.
        #[arg(short, long)]
        description: Option<String>,
        /// Clone skills and rules from an existing Reality into a new independent copy.
        #[arg(long, conflicts_with = "file")]
        from: Option<String>,
        /// Import skills and rules from a declarative TOML manifest file.
        #[arg(long, conflicts_with = "from")]
        file: Option<PathBuf>,
    },

    /// List all managed Realities with package and bound workspace counts.
    List,

    /// Remove a Reality (refuses if bound to living workspaces unless --force).
    Remove {
        /// Reality name to remove.
        name: String,
        /// Unbind and unproject all living bound workspaces before deleting.
        #[arg(long)]
        force: bool,
    },

    /// Shift a Workspace, or the Global Scope with --global, to a Reality.
    Shift {
        /// Reality name to shift to.
        name: String,
        /// Shift the machine-global Global Scope instead of the current Workspace.
        #[arg(long)]
        global: bool,
        /// Override active Agent Targets for this binding (repeatable).
        #[arg(long = "target", value_enum)]
        targets: Vec<AgentTarget>,
    },

    /// Remove the active Reality projection and binding in the current Workspace,
    /// or clear the Global Scope with --global.
    Off {
        /// Clear the machine-global Global Scope instead of the current Workspace.
        #[arg(long)]
        global: bool,
    },

    /// Show the current Workspace's or Global Scope's active Reality, targets, and projected items.
    Status {
        /// Show the machine-global Global Scope instead of the current Workspace.
        #[arg(long)]
        global: bool,
    },

    /// Audit Realities, skill store references, workspace bindings, and local Git exclusions.
    Doctor {
        /// Automatically prune stale bindings, repair missing/broken symlinks, and restore Git exclusions.
        #[arg(long)]
        fix: bool,
    },

    /// Export a Reality's declarative TOML manifest to stdout or a file.
    Export {
        /// Reality name to export.
        name: String,
        /// Write the exported TOML manifest to this path instead of stdout.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },

    /// Manage persistent instruction rules inside a Reality.
    Rule {
        #[command(subcommand)]
        command: RuleCommands,
    },

    /// Print the active Reality name for shell prompts (Workspace Current Reality first,
    /// then Global Scope with a `global:` prefix).
    Prompt {
        /// Output template supporting `{reality}` placeholder.
        #[arg(long, default_value = DEFAULT_PROMPT_FORMAT)]
        format: String,
        /// Omit scope prefix (e.g. `global:`) when resolved from Global Scope.
        #[arg(long)]
        bare: bool,
    },

    /// Generate native shell completion scripts with dynamic Reality name hooks.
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
        /// Target Reality name (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// Update Git-backed skills from upstream repositories and refresh bound workspaces.
    Update {
        /// Optional skill name to update (defaults to all Git-backed skills in the Reality).
        skill: Option<String>,
        /// Target Reality name (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// List all skills installed in a Reality.
    Packages {
        /// Target Reality name (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// Uninstall a skill from a Reality and remove its projected symlinks.
    Uninstall {
        /// Skill name to uninstall.
        skill: String,
        /// Target Reality name (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// Onboard this machine by snapshotting and adopting unmanaged global skills and rules.
    Init {
        /// Target Reality to import discovered global items into (created if missing).
        #[arg(long)]
        into: Option<String>,
        /// Accept defaults without interactive confirmation prompts.
        #[arg(short, long)]
        yes: bool,
    },

    /// Sweep newly dropped unmanaged global skills and rules into a Reality.
    Adopt {
        /// Target Reality to import unmanaged global items into.
        #[arg(long)]
        into: Option<String>,
    },

    /// Manage machine-global snapshot restore for the Global Scope (`~/.agents`, `~/.claude`).
    Global {
        #[command(subcommand)]
        command: GlobalCommands,
    },
}

#[derive(Debug, Subcommand)]
pub enum GlobalCommands {
    /// Unproject managed Global Scope links and restore real global files from a snapshot Reality.
    Restore {
        /// Snapshot Reality name to restore (defaults to `pre-reality-global`).
        snapshot: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum RuleCommands {
    /// Add a markdown rule file to a Reality (stored copy by default, or editable with -e).
    Add {
        /// Path to the markdown rule file.
        path: PathBuf,
        /// Override the normalized rule slug name.
        #[arg(long)]
        name: Option<String>,
        /// Link the source file directly so edits take effect immediately.
        #[arg(short, long)]
        editable: bool,
        /// Target Reality (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// List rules configured in a Reality.
    List {
        /// Target Reality (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// Remove a rule from a Reality and unproject it from bound workspaces.
    Remove {
        /// Rule slug to remove.
        slug: String,
        /// Target Reality (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },
}

#[derive(Debug, Serialize)]
struct RealitySummaryJson {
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
    reality: Option<String>,
    targets: Vec<String>,
    projected_paths: Vec<String>,
    collisions: Vec<String>,
}

#[derive(Debug, Serialize)]
struct GlobalStatusJson {
    scope: String,
    active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reality: Option<String>,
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
        } => cmd_create(
            paths,
            ui,
            &name,
            description,
            from.as_deref(),
            file.as_deref(),
        ),
        Commands::List => cmd_list(paths, ui),
        Commands::Remove { name, force } => cmd_remove(paths, ui, &name, force),
        Commands::Shift {
            name,
            global,
            targets,
        } => {
            if global {
                cmd_shift_global(paths, ui, &name, targets)
            } else {
                cmd_shift(paths, ui, &name, targets)
            }
        }
        Commands::Off { global } => {
            if global {
                cmd_off_global(paths, ui)
            } else {
                cmd_off(paths, ui)
            }
        }
        Commands::Status { global } => {
            if global {
                cmd_status_global(paths, ui)
            } else {
                cmd_status(paths, ui)
            }
        }
        Commands::Doctor { fix } => cmd_doctor(paths, ui, fix),
        Commands::Export { name, output } => cmd_export(paths, ui, &name, output.as_deref()),
        Commands::Rule { command } => match command {
            RuleCommands::Add {
                path,
                name,
                editable,
                reality,
                global,
            } => cmd_rule_add(paths, ui, path, name, editable, reality, global),
            RuleCommands::List { reality, global } => cmd_rule_list(paths, ui, reality, global),
            RuleCommands::Remove {
                slug,
                reality,
                global,
            } => cmd_rule_remove(paths, ui, &slug, reality, global),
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
            reality,
            global,
        } => cmd_install(
            paths,
            ui,
            &source,
            editable,
            all,
            reality.as_deref(),
            global,
        ),
        Commands::Update {
            skill,
            reality,
            global,
        } => cmd_update(paths, ui, skill.as_deref(), reality.as_deref(), global),
        Commands::Packages { reality, global } => {
            cmd_packages(paths, ui, reality.as_deref(), global)
        }
        Commands::Uninstall {
            skill,
            reality,
            global,
        } => cmd_uninstall(paths, ui, &skill, reality.as_deref(), global),
        Commands::Init { into, yes } => cmd_init(paths, ui, into.as_deref(), yes),
        Commands::Adopt { into } => cmd_adopt(paths, ui, into.as_deref()),
        Commands::Global { command } => match command {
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
        (Some(src), _) => format!("Cloning reality '{src}' into '{name}'"),
        (_, Some(path)) => format!("Importing reality '{name}' from {}", path.display()),
        (None, None) => format!("Creating reality '{name}'"),
    };
    let manifest = ui.with_spinner(&label, || match (from, file) {
        (Some(src), _) => RealityManifest::clone_from(paths, name, src, description),
        (_, Some(path)) => RealityManifest::create_from_file(paths, name, path, description),
        (None, None) => RealityManifest::create_empty(paths, name, description),
    })?;

    if ui.is_json() {
        let json = serde_json::to_string_pretty(&manifest)?;
        ui.emit_json(&json);
    } else {
        let msg = match (from, file) {
            (Some(src), _) => format!("Cloned reality '{src}' into '{}'", manifest.name),
            (_, Some(path)) => format!(
                "Imported reality '{}' from {}",
                manifest.name,
                path.display()
            ),
            (None, None) => format!("Created reality '{}'", manifest.name),
        };
        ui.success(&msg, Some(started.elapsed()));
    }
    Ok(())
}

fn cmd_list<U: Ui>(paths: &XdgPaths, ui: &U) -> Result<()> {
    let realities = RealityManifest::load_all(paths)?;
    let mut state = BindingsState::load(paths)?;
    if !state.prune_orphans().is_empty() {
        state.save(paths)?;
    }

    let summaries: Vec<RealitySummaryJson> = realities
        .into_iter()
        .map(|reality| {
            let bound_workspaces = state.living_count_for(&reality.name);
            RealitySummaryJson {
                name: reality.name,
                description: reality.description,
                skills: reality.skills.len(),
                rules: reality.rules.len(),
                bound_workspaces,
            }
        })
        .collect();

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&summaries)?);
        return Ok(());
    }

    if summaries.is_empty() {
        ui.println("No realities found. Create one with `rlt create <name>`.");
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
    // Ensure the Reality exists before checking bindings.
    let _ = RealityManifest::load(paths, name)?;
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
        return Err(DomainError::RealityStillBound {
            reality: name.to_string(),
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
            .filter(|(_, b)| b.reality == name)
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
        // Prune any dead/non-existent bindings referencing this reality.
        state.workspaces.retain(|_, b| b.reality != name);
        state.save(paths)?;
    }

    let reality_dir = paths.reality_dir(name);
    if reality_dir.exists() {
        fs::remove_dir_all(&reality_dir).with_context(|| {
            format!(
                "failed to remove reality directory {}",
                reality_dir.display()
            )
        })?;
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
            &format!("Removed reality '{name}'{extra}"),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_shift<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    name: &str,
    target_overrides: Vec<AgentTarget>,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let workspace = canonicalize_workspace(&cwd)?;
    let reality = RealityManifest::load(paths, name)?;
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
        || reconcile_workspace(paths, &reality, &workspace, &targets, previous.as_ref()),
    )?;

    for collision in &report.collisions {
        ui.warn(&format!(
            "skipped '{}' ({})",
            collision.rel_path, collision.reason
        ));
    }

    let binding = WorkspaceBinding {
        reality: reality.name.clone(),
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
            reality: Some(reality.name),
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
            &format!("Shifted to '{}' (targets: {})", reality.name, targets_str),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_shift_global<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    name: &str,
    target_overrides: Vec<AgentTarget>,
) -> Result<()> {
    let started = Instant::now();
    let report = ui.with_spinner(
        &format!("Projecting '{name}' into the Global Scope"),
        || global_shift(paths, name, &target_overrides),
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
                "Shifted Global Scope to Reality '{}' (targets: {targets_str})",
                report.reality
            ),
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
    let mut previous_reality = None;

    if let (Some(root), Some(binding)) = (&matched_root, binding) {
        previous_reality = Some(binding.reality.clone());
        removed_paths = unproject_workspace(root, &binding)?;
        state.save(paths)?;
    } else if pruned {
        state.save(paths)?;
    }

    let reported_workspace = matched_root.as_deref().unwrap_or(workspace.as_path());
    if ui.is_json() {
        let payload = serde_json::json!({
            "workspace": reported_workspace.display().to_string(),
            "previous_reality": previous_reality,
            "removed_paths": removed_paths,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else if let Some(reality_name) = previous_reality {
        ui.success(
            &format!("Unbound workspace from '{reality_name}'"),
            Some(started.elapsed()),
        );
    } else {
        ui.println("No reality is active in this workspace.");
    }
    Ok(())
}

fn cmd_off_global<U: Ui>(paths: &XdgPaths, ui: &U) -> Result<()> {
    let started = Instant::now();
    let report = global_off(paths)?;

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&report)?);
    } else if let Some(reality_name) = &report.previous_reality {
        ui.success(
            &format!(
                "Cleared Global Scope (removed projection for '{}', {} link(s))",
                reality_name,
                report.removed_paths.len()
            ),
            Some(started.elapsed()),
        );
    } else {
        ui.println(
            "No global reality is currently active; Global Scope is already unset with no managed projection to remove.",
        );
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
                reality: Some(binding.reality.clone()),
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
                reality: None,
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
            ui.println(&format!("Reality:     {}", binding.reality));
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
            ui.println("Reality:     (none)");
        }
    }
    Ok(())
}

fn cmd_status_global<U: Ui>(paths: &XdgPaths, ui: &U) -> Result<()> {
    let state = BindingsState::load(paths)?;
    let binding = state.global;

    if ui.is_json() {
        let status = match binding {
            Some(binding) => GlobalStatusJson {
                scope: "global".to_string(),
                active: true,
                reality: Some(binding.reality),
                targets: binding
                    .targets
                    .iter()
                    .map(|t| t.as_str().to_string())
                    .collect(),
                projected_paths: binding.projected_paths,
                collisions: binding.collisions,
            },
            None => GlobalStatusJson {
                scope: "global".to_string(),
                active: false,
                reality: None,
                targets: Vec::new(),
                projected_paths: Vec::new(),
                collisions: Vec::new(),
            },
        };
        ui.emit_json(&serde_json::to_string_pretty(&status)?);
        return Ok(());
    }

    ui.println("Scope:       global");
    match binding {
        Some(binding) => {
            let targets_str = binding
                .targets
                .iter()
                .map(AgentTarget::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            ui.println("Status:      active");
            ui.println(&format!("Reality:     {}", binding.reality));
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
            ui.println("Status:      unset");
            ui.println("Reality:     (none)");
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
            ui.println(&format!(
                "[{label}] {} ({}): {}",
                f.scope, f.code, f.message
            ));
            if let Some(hint) = &f.hint {
                ui.println(&format!("       hint: {hint}"));
            }
        }
        ui.println(&format!(
            "Summary: {} ok, {} fixed, {} warning(s), {} error(s)",
            report.summary.ok, report.summary.fixed, report.summary.warnings, report.summary.errors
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

fn cmd_export<U: Ui>(paths: &XdgPaths, ui: &U, name: &str, output: Option<&Path>) -> Result<()> {
    let started = Instant::now();
    let manifest = RealityManifest::load(paths, name)?;
    let toml_str = manifest.to_toml_string()?;

    match output {
        Some(path) => {
            write_atomic(path, toml_str.as_bytes())?;
            if ui.is_json() {
                let payload = serde_json::json!({
                    "reality": manifest.name,
                    "output": path.display().to_string(),
                });
                ui.emit_json(&serde_json::to_string_pretty(&payload)?);
            } else {
                ui.success(
                    &format!("Exported reality '{}' to {}", manifest.name, path.display()),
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

struct MutationRefresh {
    workspace_reports: Vec<(PathBuf, ReconcileReport)>,
    global: GlobalRefreshReport,
    collisions_out: Vec<String>,
}

/// Refresh every affected projection after a Reality content mutation: all bound
/// Workspaces for the Reality plus the Global Scope Projection if it is active for it.
fn refresh_after_mutation<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    reality_name: &str,
) -> Result<MutationRefresh> {
    let workspace_reports = ui.with_spinner(
        &format!("Refreshing bound workspaces for '{reality_name}'"),
        || reconcile_all_bound_workspaces(paths, reality_name),
    )?;
    let global = ui.with_spinner(
        &format!("Refreshing Global Scope for '{reality_name}'"),
        || reconcile_global_projection(paths, reality_name),
    )?;

    let mut collisions_out = Vec::new();
    for (ws_root, report) in &workspace_reports {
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
    for collision in &global.collisions {
        ui.warn(&format!("Global Scope: skipped {collision}"));
        collisions_out.push(format!("Global Scope: {collision}"));
    }

    Ok(MutationRefresh {
        workspace_reports,
        global,
        collisions_out,
    })
}

fn cmd_rule_add<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    path: PathBuf,
    name: Option<String>,
    editable: bool,
    explicit_reality: Option<String>,
    global: bool,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, explicit_reality.as_deref(), global)?;
    let result = ui.with_spinner(&format!("Adding rule to '{reality_name}'"), || {
        add_rule(paths, &reality_name, &path, name.as_deref(), editable)
    })?;
    for collision in &result.global_collisions {
        ui.warn(&format!("Global Scope: skipped {collision}"));
    }

    if ui.is_json() {
        let payload = serde_json::json!({
            "reality": reality_name,
            "rule": result.entry,
            "replaced": result.replaced,
            "reconciled_workspaces": result.reconciled_workspaces,
            "reconciled_global": result.reconciled_global,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        let verb = if result.replaced { "Updated" } else { "Added" };
        let mode = if editable { "editable" } else { "stored" };
        ui.success(
            &format!(
                "{verb} rule '{}' ({mode}) in '{}' ({} workspace(s) reconciled)",
                result.entry.slug, reality_name, result.reconciled_workspaces
            ),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_rule_list<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    explicit_reality: Option<String>,
    global: bool,
) -> Result<()> {
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, explicit_reality.as_deref(), global)?;
    let rules = list_rules(paths, &reality_name)?;

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&rules)?);
        return Ok(());
    }

    if rules.is_empty() {
        ui.println(&format!(
            "No rules in reality '{reality_name}'. Add one with `rlt rule add <path>`."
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
    explicit_reality: Option<String>,
    global: bool,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, explicit_reality.as_deref(), global)?;
    let result = ui.with_spinner(
        &format!("Removing rule '{slug}' from '{reality_name}'"),
        || remove_rule(paths, &reality_name, slug),
    )?;
    for collision in &result.global_collisions {
        ui.warn(&format!("Global Scope: skipped {collision}"));
    }

    if ui.is_json() {
        let payload = serde_json::json!({
            "reality": reality_name,
            "removed": result.entry.slug,
            "reconciled_workspaces": result.reconciled_workspaces,
            "reconciled_global": result.reconciled_global,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        ui.success(
            &format!(
                "Removed rule '{}' from '{}' ({} workspace(s) reconciled)",
                result.entry.slug, reality_name, result.reconciled_workspaces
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
    reality_override: Option<&str>,
    global: bool,
) -> Result<()> {
    let config = paths.load_config()?;
    let target = classify_install_target(source, &config.effective_git_base_url())?;

    match target {
        InstallTarget::LocalPath(local_path) => {
            cmd_install_local(paths, ui, &local_path, editable, reality_override, global)
        }
        InstallTarget::Git(spec) => cmd_install_git(
            paths,
            ui,
            spec,
            editable,
            install_all,
            reality_override,
            global,
        ),
    }
}

fn cmd_install_local<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    local_path: &Path,
    editable: bool,
    reality_override: Option<&str>,
    global: bool,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, reality_override, global)?;

    let mode_label = if editable { "editable" } else { "store" };
    ui.step(&format!(
        "Validating skill at {} ({mode_label})",
        local_path.display()
    ));

    let (entry, reused_cache) = ui
        .with_spinner(&format!("Installing skill into '{reality_name}'"), || {
            install_local_skill(paths, &reality_name, local_path, editable)
        })?;

    if !editable && reused_cache {
        ui.step("Reused existing cached revision in Skill Store");
    }

    let refresh = refresh_after_mutation(paths, ui, &reality_name)?;
    let reports = refresh.workspace_reports;
    let collisions_out = refresh.collisions_out;
    let refreshed_global = refresh.global.refreshed;

    if ui.is_json() {
        let (source_kind, source_path, content_hash) = describe_skill_source(&entry.source);
        let payload = serde_json::json!({
            "reality": reality_name,
            "name": entry.name,
            "description": entry.description,
            "source_kind": source_kind,
            "source_path": source_path,
            "content_hash": content_hash,
            "reused_cache": reused_cache,
            "refreshed_workspaces": reports.len(),
            "refreshed_global": refreshed_global,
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
                "Installed '{}' into '{reality_name}' ({cache_note}){ws_note}",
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
    reality_override: Option<&str>,
    global: bool,
) -> Result<()> {
    if editable {
        anyhow::bail!("--editable is only supported for local skill paths, not Git repositories");
    }

    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, reality_override, global)?;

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
        &reality_name,
        &snapshot,
        &selected,
        spec.git_ref.as_deref(),
    )?;

    let refresh = refresh_after_mutation(paths, ui, &reality_name)?;
    let reports = refresh.workspace_reports;
    let collisions_out = refresh.collisions_out;
    let refreshed_global = refresh.global.refreshed;

    if ui.is_json() {
        if installed.len() == 1 {
            let entry = &installed[0];
            let (source_kind, source_path, content_hash) = describe_skill_source(&entry.source);
            let payload = serde_json::json!({
                "reality": reality_name,
                "name": entry.name,
                "description": entry.description,
                "source_kind": source_kind,
                "source_path": source_path,
                "git_ref": spec.git_ref,
                "commit": snapshot.commit,
                "content_hash": content_hash,
                "reused_cache": reused_cache,
                "refreshed_workspaces": reports.len(),
                "refreshed_global": refreshed_global,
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
                "reality": reality_name,
                "source_kind": "git",
                "source_path": snapshot.url,
                "git_ref": spec.git_ref,
                "commit": snapshot.commit,
                "reused_cache": reused_cache,
                "installed": items,
                "refreshed_workspaces": reports.len(),
                "refreshed_global": refreshed_global,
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
            &format!("Installed '{names}' into '{reality_name}' ({cache_note}){ws_note}"),
            Some(started.elapsed()),
        );
    }

    Ok(())
}

fn cmd_update<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    skill_filter: Option<&str>,
    reality_override: Option<&str>,
    global: bool,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, reality_override, global)?;

    let mut report = update_reality_git_skills(paths, &reality_name, skill_filter, ui)?;

    if report.updated_count > 0 {
        let refresh = refresh_after_mutation(paths, ui, &reality_name)?;
        report.refreshed_workspaces = refresh.workspace_reports.len();
        report.refreshed_global = refresh.global.refreshed;
    }

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if report.items.is_empty() {
        ui.println(&format!(
            "No Git-backed skills installed in '{reality_name}'."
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
            "Updated {} skill(s) in '{reality_name}'{ws_note}",
            report.updated_count
        ),
        Some(started.elapsed()),
    );
    Ok(())
}

fn cmd_packages<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    reality_override: Option<&str>,
    global: bool,
) -> Result<()> {
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, reality_override, global)?;
    let manifest = RealityManifest::load(paths, &reality_name)?;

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
        ui.println(&format!("No skills installed in '{reality_name}'."));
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
    reality_override: Option<&str>,
    global: bool,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, reality_override, global)?;

    let removed = uninstall_skill(paths, &reality_name, skill_name)?;
    let refresh = refresh_after_mutation(paths, ui, &reality_name)?;
    let reports = refresh.workspace_reports;

    if ui.is_json() {
        let payload = serde_json::json!({
            "reality": reality_name,
            "uninstalled": removed.name,
            "refreshed_workspaces": reports.len(),
            "refreshed_global": refresh.global.refreshed,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        let ws_note = if reports.is_empty() {
            String::new()
        } else {
            format!(" across {} workspace(s)", reports.len())
        };
        ui.success(
            &format!(
                "Uninstalled '{}' from '{reality_name}'{ws_note}",
                removed.name
            ),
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
        .snapshot_reality
        .as_deref()
        .map(|s| format!("snapshot '{s}', "))
        .unwrap_or_default();
    let target = report.target_reality.as_deref().unwrap_or("default");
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

    let target = report.target_reality.as_deref().unwrap_or("default");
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

fn cmd_global_restore<U: Ui>(paths: &XdgPaths, ui: &U, snapshot: Option<&str>) -> Result<()> {
    let started = Instant::now();
    let report = ui.with_spinner("Restoring Global Scope snapshot", || {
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
