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
    canonicalize_workspace, resolve_target_reality, short_hash, write_atomic, AgentTarget,
    BindingsState, DomainError, ProviderProvenance, RealityManifest, RealityTarget, RuleSource,
    SkillEntry, SkillSource, SourceDeclaration, SourceDescriptor, SubagentSource, WorkspaceBinding,
    GLOBAL_SCOPE_JSON_ID, GLOBAL_SCOPE_LABEL,
};
use crate::git_source::{
    classify_install_target, select_skills, short_sha, CommitSnapshot, DiscoveredSkill,
    InstallTarget,
};
use crate::global::{
    adopt_global, clear_global_scope_binding, global_off, global_restore, global_shift,
    init_global, reconcile_global_projection, GlobalRefreshReport,
};
use crate::manifest::{
    clone_reality, create_from_manifest, discover_manifest_path, export_reality,
};
use crate::plugin::{add_plugin, list_plugins, remove_plugin, resolve_plugin_declaration};
use crate::projection::{
    reconcile_all_bound_workspaces, reconcile_workspace, unproject_workspace, ReconcileReport,
};
use crate::provider::{print_provider_provenance, provider_provenance_json, ProviderInstallSpec};
use crate::rules::{add_rule, list_rules, remove_rule};
use crate::shell::{emit_prompt, generate_completions, CompletionShell, DEFAULT_PROMPT_FORMAT};
use crate::source::{
    guard_shift_workspace, manifest_source_statuses, normalize_descriptor,
    reconcile_reality_projections_txn, refresh_referenced_sources, resolve_source_snapshot,
    source_descriptor_for_id, ResolverContext, SourceLock, SourceStatusJson, UpdateStatus,
};
use crate::store::{install_local_skill, uninstall_skill};
use crate::store_txn::StoreTxn;
use crate::subagents::{
    add_subagent, list_subagents, remove_subagent, subagent_status_list, subagent_target_paths,
    SubagentStatus,
};
use crate::ui::{TerminalPrompter, Ui};

#[derive(Debug, Parser)]
#[command(
    name = "rlt",
    version,
    about = "Manage isolated Realities of skills, rules, and subagents for AI workspaces"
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
    /// Create a new closed Reality (empty, cloned via --from, or imported from a Reality Manifest).
    Create {
        /// Reality name, or `.` to discover the nearest reality.toml up to the Git root
        /// (required unless --from-file supplies one; ASCII alphanumeric, `-`, `_`).
        name: Option<String>,
        /// Optional description stored in the Reality manifest.
        #[arg(short, long)]
        description: Option<String>,
        /// Clone skills, rules, subagents, and shared Source references from an existing Reality
        /// into a new independent copy.
        #[arg(long, conflicts_with = "from_file")]
        from: Option<String>,
        /// Import skills, rules, and subagents from a portable Reality Manifest file.
        #[arg(long = "from-file", alias = "file", conflicts_with = "from")]
        from_file: Option<PathBuf>,
        /// Override the Reality name when importing a Reality Manifest (`--from-file` or `.`).
        #[arg(long = "name", value_name = "REALITY")]
        name_override: Option<String>,
        /// Perform a Workspace Reality Shift to the created Reality after success
        /// (never affects the Global Scope).
        #[arg(long)]
        shift: bool,
        /// Reconcile an existing Reality to the Reality Manifest as exact desired state
        /// (creates it when missing; requires --from-file or positional `.`).
        #[arg(long)]
        replace: bool,
    },

    /// List all managed Realities with package and bound workspace counts.
    List,

    /// Remove a Reality (refuses if bound to living workspaces or the Global Scope unless --force).
    Remove {
        /// Reality name to remove.
        name: String,
        /// Unbind workspaces and clear the Global Scope projection before deleting.
        #[arg(long)]
        force: bool,
    },

    /// Shift a Workspace, or the Global Scope with --global, to a Reality.
    ///
    /// Before projecting, refreshes every external Source referenced by the Reality to its
    /// shared latest revision, updates all Realities referencing the same Source, and
    /// reconciles bound projections atomically. Offline/upstream failures use the latest
    /// cached snapshot with a warning when available.
    Shift {
        /// Reality name to shift to.
        name: String,
        /// Shift the machine-global Global Scope instead of the current Workspace.
        #[arg(long)]
        global: bool,
        /// Override Agent Targets for this binding (repeatable; defaults to all built-in targets).
        #[arg(long = "target", value_enum)]
        targets: Vec<AgentTarget>,
    },

    /// Remove the Current Reality projection and binding in the current Workspace,
    /// or clear the Global Scope with --global.
    Off {
        /// Clear the machine-global Global Scope instead of the current Workspace.
        #[arg(long)]
        global: bool,
    },

    /// Show the current Workspace's or Global Scope's Current Reality, targets, and projected items.
    Status {
        /// Show the machine-global Global Scope instead of the current Workspace.
        #[arg(long)]
        global: bool,
    },

    /// Audit Realities, content sources, workspace bindings, and local Git exclusions.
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

    /// Manage Subagent definitions inside a Reality.
    Subagent {
        #[command(subcommand)]
        command: SubagentCommands,
    },

    /// Manage Plugin Sources (full plugin bundles of Skills, Subagents, and Rules) in a Reality.
    Plugin {
        #[command(subcommand)]
        command: PluginCommands,
    },

    /// Print the Current Reality name for shell prompts (Workspace Current Reality first,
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

    /// Install a skill package from a local directory, Git/GitHub repository, or Skill Provider.
    Install {
        /// Local skill path, Git spec (`owner/repo[@skill1,skill2][#ref]` or full Git URL),
        /// or Skill Provider locator (`<provider>:<owner>/<name>`, e.g. `skillmd:owner/name`).
        source: String,
        /// Link directly to the authoring directory as an Editable Skill (local paths only).
        #[arg(short, long)]
        editable: bool,
        /// Install all discovered skills from a multi-skill Git repository without prompting
        /// (Git sources only).
        #[arg(long)]
        all: bool,
        /// Target Reality name (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// Refresh external Sources referenced by a Reality to their shared latest revision and
    /// reconcile every Reality referencing those Sources plus bound projections.
    Update {
        /// Optional external content name (skill, rule, or subagent) whose Source should be
        /// refreshed (defaults to all external Sources referenced by the Reality).
        skill: Option<String>,
        /// Target Reality name (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// List all skills and subagents installed in a Reality.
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

    /// Manage machine-global snapshot restore for the Global Scope Agent Target directories.
    Global {
        #[command(subcommand)]
        command: GlobalCommands,
    },
}

#[derive(Debug, Subcommand)]
pub enum SubagentCommands {
    /// Add a canonical Subagent markdown definition to a Reality (stored copy by default, or editable with -e).
    Add {
        /// Path to the Subagent markdown file with `name` and `description` frontmatter.
        path: PathBuf,
        /// Override the canonical Subagent name (safe slug: letters, digits, '-', '_').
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

    /// List Subagents configured in a Reality.
    List {
        /// Target Reality (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// Remove a Subagent from a Reality and unproject it from bound workspaces.
    Remove {
        /// Subagent name to remove.
        name: String,
        /// Target Reality (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum PluginCommands {
    /// Install a Plugin Source (Git repository or local bundle with a plugin manifest and/or
    /// standard skills/, agents/, and rules/ directories) into a Reality.
    #[command(visible_alias = "install")]
    Add {
        /// Local plugin bundle path, Git URL, or `owner/repo` shorthand
        /// (supports `@component1,component2` and `#ref` suffixes for Git sources).
        source: String,
        /// Optional subpath inside the repository/bundle that contains the plugin root
        /// (for example `pstack` in a multi-plugin repository).
        #[arg(long)]
        subpath: Option<String>,
        /// Git ref (branch, tag, or commit SHA) to resolve for a Git-backed Plugin Source.
        #[arg(long = "ref", value_name = "GIT_REF")]
        git_ref: Option<String>,
        /// Restrict installation to specific component names (repeatable or comma-separated;
        /// Skills/Subagents by name, Rules by slug). Defaults to all components in the bundle.
        #[arg(long = "component", alias = "components", value_name = "NAME")]
        components: Vec<String>,
        /// Target Reality (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// List Plugin Sources installed in a Reality with their components and refresh status.
    List {
        /// Target Reality (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// Remove a Plugin Source and all of its components from a Reality without touching
    /// manual/editable content, other Realities, or shared snapshot caches.
    #[command(visible_alias = "uninstall")]
    Remove {
        /// Plugin name, manifest source id, or Source identity to remove.
        name: String,
        /// Target Reality (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
    },

    /// Refresh the Plugin Sources referenced by a Reality to their shared latest revision.
    #[command(visible_alias = "refresh")]
    Update {
        /// Optional plugin name/source id to validate before refreshing (defaults to all
        /// external Sources referenced by the Reality).
        name: Option<String>,
        /// Target Reality (defaults to the Current Reality of the current Workspace).
        #[arg(long, conflicts_with = "global")]
        reality: Option<String>,
        /// Target the Global Scope's Current Reality instead of the Workspace.
        #[arg(long, conflicts_with = "reality")]
        global: bool,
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
    subagents: usize,
    bound_workspaces: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
struct ProjectionJson {
    targets: Vec<String>,
    projected_paths: Vec<String>,
    collisions: Vec<String>,
}

impl ProjectionJson {
    fn from_slices(
        targets: &[AgentTarget],
        projected_paths: &[String],
        collisions: &[String],
    ) -> Self {
        Self {
            targets: targets
                .iter()
                .map(|target| target.as_str().to_string())
                .collect(),
            projected_paths: projected_paths.to_vec(),
            collisions: collisions.to_vec(),
        }
    }

    fn render<U: Ui>(&self, ui: &U) {
        let targets = if self.targets.is_empty() {
            "(none)".to_string()
        } else {
            self.targets.join(", ")
        };
        ui.println(&format!("Targets:     {targets}"));
        if self.projected_paths.is_empty() {
            ui.println("Projected:   (none)");
        } else {
            ui.println("Projected:");
            for path in &self.projected_paths {
                ui.println(&format!("  - {path}"));
            }
        }
        if !self.collisions.is_empty() {
            ui.println("Collisions:");
            for collision in &self.collisions {
                ui.println(&format!("  - {collision}"));
            }
        }
    }
}

#[derive(Debug, Serialize)]
struct StatusJson {
    workspace: String,
    bound: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reality: Option<String>,
    #[serde(flatten)]
    projection: ProjectionJson,
    subagents: Vec<SubagentStatus>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sources: Vec<SourceStatusJson>,
    warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
struct GlobalStatusJson {
    scope: String,
    active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reality: Option<String>,
    #[serde(flatten)]
    projection: ProjectionJson,
    subagents: Vec<SubagentStatus>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sources: Vec<SourceStatusJson>,
    warnings: Vec<String>,
}

fn render_subagents<U: Ui>(subagents: &[SubagentStatus], ui: &U) {
    if subagents.is_empty() {
        return;
    }
    ui.println("Subagents:");
    for subagent in subagents {
        let targets = if subagent.target_paths.is_empty() {
            "(none)".to_string()
        } else {
            subagent.target_paths.join(", ")
        };
        ui.println(&format!(
            "  - {}  [{}]  {}",
            subagent.name, subagent.source_kind, targets
        ));
    }
}

#[derive(Debug, Serialize)]
struct PackageJson {
    content_type: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    lifecycle: String,
    source_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_latest_revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    git_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subpath: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plugin_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    locator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provenance: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    target_paths: Vec<String>,
    #[serde(skip)]
    provenance_snapshot: Option<ProviderProvenance>,
}

pub fn run<U: Ui>(cli: Cli, paths: &XdgPaths, ui: &U) -> Result<()> {
    match cli.command {
        Commands::Create {
            name,
            description,
            from,
            from_file,
            name_override,
            shift,
            replace,
        } => cmd_create(
            paths,
            ui,
            CreateOptions {
                name: name.as_deref(),
                description,
                from: from.as_deref(),
                from_file: from_file.as_deref(),
                name_override: name_override.as_deref(),
                shift,
                replace,
            },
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
            } => cmd_rule_add(
                paths,
                ui,
                path,
                name,
                editable,
                RealityTarget::from_cli(reality, global),
            ),
            RuleCommands::List { reality, global } => {
                cmd_rule_list(paths, ui, RealityTarget::from_cli(reality, global))
            }
            RuleCommands::Remove {
                slug,
                reality,
                global,
            } => cmd_rule_remove(paths, ui, &slug, RealityTarget::from_cli(reality, global)),
        },
        Commands::Subagent { command } => match command {
            SubagentCommands::Add {
                path,
                name,
                editable,
                reality,
                global,
            } => cmd_subagent_add(
                paths,
                ui,
                path,
                name,
                editable,
                RealityTarget::from_cli(reality, global),
            ),
            SubagentCommands::List { reality, global } => {
                cmd_subagent_list(paths, ui, RealityTarget::from_cli(reality, global))
            }
            SubagentCommands::Remove {
                name,
                reality,
                global,
            } => cmd_subagent_remove(paths, ui, &name, RealityTarget::from_cli(reality, global)),
        },
        Commands::Plugin { command } => match command {
            PluginCommands::Add {
                source,
                subpath,
                git_ref,
                components,
                reality,
                global,
            } => cmd_plugin_add(
                paths,
                ui,
                &source,
                subpath,
                git_ref,
                components,
                RealityTarget::from_cli(reality, global),
            ),
            PluginCommands::List { reality, global } => {
                cmd_plugin_list(paths, ui, RealityTarget::from_cli(reality, global))
            }
            PluginCommands::Remove {
                name,
                reality,
                global,
            } => cmd_plugin_remove(paths, ui, &name, RealityTarget::from_cli(reality, global)),
            PluginCommands::Update {
                name,
                reality,
                global,
            } => cmd_plugin_update(
                paths,
                ui,
                name.as_deref(),
                RealityTarget::from_cli(reality, global),
            ),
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
            RealityTarget::from_cli(reality, global),
        ),
        Commands::Update {
            skill,
            reality,
            global,
        } => cmd_update(
            paths,
            ui,
            skill.as_deref(),
            RealityTarget::from_cli(reality, global),
        ),
        Commands::Packages { reality, global } => {
            cmd_packages(paths, ui, RealityTarget::from_cli(reality, global))
        }
        Commands::Uninstall {
            skill,
            reality,
            global,
        } => cmd_uninstall(paths, ui, &skill, RealityTarget::from_cli(reality, global)),
        Commands::Init { into, yes } => cmd_init(paths, ui, into.as_deref(), yes),
        Commands::Adopt { into } => cmd_adopt(paths, ui, into.as_deref()),
        Commands::Global { command } => match command {
            GlobalCommands::Restore { snapshot } => {
                cmd_global_restore(paths, ui, snapshot.as_deref())
            }
        },
    }
}

struct CreateOptions<'a> {
    name: Option<&'a str>,
    description: Option<String>,
    from: Option<&'a str>,
    from_file: Option<&'a Path>,
    name_override: Option<&'a str>,
    shift: bool,
    replace: bool,
}

/// Positional `create` name input; `.` is a discovery marker rather than a Reality name.
enum PositionalName<'a> {
    Absent,
    Discover,
    Named(&'a str),
}

impl<'a> PositionalName<'a> {
    fn parse(name: Option<&'a str>) -> Self {
        match name {
            None => Self::Absent,
            Some(".") => Self::Discover,
            Some(name) => Self::Named(name),
        }
    }

    fn is_discover(&self) -> bool {
        matches!(self, Self::Discover)
    }

    fn name(&self) -> Option<&'a str> {
        match self {
            Self::Named(name) => Some(name),
            _ => None,
        }
    }
}

enum CreatePlan {
    Empty {
        name: String,
    },
    Clone {
        name: String,
        source: String,
    },
    Manifest {
        path: PathBuf,
        target_name: Option<String>,
    },
}

struct CreateOutcome {
    manifest: RealityManifest,
    message: String,
    warnings: Vec<String>,
}

impl CreatePlan {
    fn label(&self) -> String {
        match self {
            Self::Empty { name } => format!("Creating reality '{name}'"),
            Self::Clone { name, source } => format!("Cloning reality '{source}' into '{name}'"),
            Self::Manifest { path, .. } => format!("Importing reality from {}", path.display()),
        }
    }

    fn execute<U: Ui>(
        &self,
        paths: &XdgPaths,
        description: Option<String>,
        replace: bool,
        ui: &U,
    ) -> Result<CreateOutcome> {
        match self {
            Self::Empty { name } => {
                let manifest = RealityManifest::create_empty(paths, name, description)?;
                Ok(CreateOutcome {
                    message: format!("Created reality '{}'", manifest.name),
                    manifest,
                    warnings: Vec::new(),
                })
            }
            Self::Clone { name, source } => {
                let manifest = clone_reality(paths, name, source, description, ui)?;
                Ok(CreateOutcome {
                    message: format!("Cloned reality '{source}' into '{}'", manifest.name),
                    manifest,
                    warnings: Vec::new(),
                })
            }
            Self::Manifest { path, target_name } => {
                let (manifest, warnings) = create_from_manifest(
                    paths,
                    target_name.as_deref(),
                    path,
                    description,
                    replace,
                    ui,
                )?;
                Ok(CreateOutcome {
                    message: format!(
                        "Imported reality '{}' from {}",
                        manifest.name,
                        path.display()
                    ),
                    manifest,
                    warnings,
                })
            }
        }
    }
}

fn plan_create(options: &CreateOptions<'_>) -> Result<CreatePlan> {
    let positional = PositionalName::parse(options.name);
    if positional.is_discover() && options.from_file.is_some() {
        anyhow::bail!(
            "positional '.' cannot be combined with --from-file/--file; pass the manifest path explicitly"
        );
    }
    if positional.is_discover() && options.from.is_some() {
        anyhow::bail!(
            "positional '.' selects Reality Manifest discovery and cannot be combined with --from"
        );
    }
    if options.replace && options.from.is_some() {
        anyhow::bail!(
            "--replace cannot be used with --from cloning; it requires a Reality Manifest source (--from-file or positional '.')"
        );
    }
    if options.replace && options.from_file.is_none() && !positional.is_discover() {
        anyhow::bail!(
            "--replace can only be used with a Reality Manifest source (--from-file or positional '.')"
        );
    }
    if options.name_override.is_some() && !positional.is_discover() && options.from_file.is_none() {
        anyhow::bail!(
            "--name can only be used with a Reality Manifest source (--from-file or positional '.')"
        );
    }
    let manifest_path = if let Some(path) = options.from_file {
        Some(path.to_path_buf())
    } else if positional.is_discover() {
        let cwd = env::current_dir().context("failed to determine current directory")?;
        Some(discover_manifest_path(&cwd)?)
    } else {
        None
    };

    if let Some(source) = options.from {
        let name = positional
            .name()
            .ok_or_else(|| anyhow::anyhow!("a Reality name is required when using --from"))?;
        return Ok(CreatePlan::Clone {
            name: name.to_string(),
            source: source.to_string(),
        });
    }
    if let Some(path) = manifest_path {
        let target_name = options
            .name_override
            .or_else(|| positional.name())
            .map(ToString::to_string);
        return Ok(CreatePlan::Manifest { path, target_name });
    }
    let name = positional
        .name()
        .ok_or_else(|| anyhow::anyhow!("a Reality name is required unless --from-file is used"))?;
    Ok(CreatePlan::Empty {
        name: name.to_string(),
    })
}

#[derive(Debug, Serialize)]
struct CreateJson<'a> {
    #[serde(flatten)]
    manifest: &'a RealityManifest,
    #[serde(skip_serializing_if = "Option::is_none")]
    shift: Option<StatusJson>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

fn cmd_create<U: Ui>(paths: &XdgPaths, ui: &U, options: CreateOptions<'_>) -> Result<()> {
    let started = Instant::now();
    let shift = options.shift;
    let replace = options.replace;
    let plan = plan_create(&options)?;
    let outcome = ui.with_spinner(&plan.label(), || {
        plan.execute(paths, options.description, replace, ui)
    })?;

    let shift_outcome = if shift {
        let outcome = perform_workspace_shift(paths, ui, &outcome.manifest.name, Vec::new())?;
        warn_shift_collisions(ui, &outcome);
        Some(outcome)
    } else {
        None
    };

    if ui.is_json() {
        let payload = CreateJson {
            manifest: &outcome.manifest,
            shift: shift_outcome
                .as_ref()
                .map(WorkspaceShiftOutcome::status_json),
            warnings: outcome.warnings.clone(),
        };
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        ui.success(&outcome.message, Some(started.elapsed()));
    }
    if let Some(outcome) = &shift_outcome {
        emit_shift_success(ui, outcome, started);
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
                subagents: reality.subagents.len(),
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
            "{}  {} skills  {} rules  {} subagents  {} {}",
            s.name, s.skills, s.rules, s.subagents, s.bound_workspaces, ws_word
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
    let global_bound = state
        .global
        .as_ref()
        .is_some_and(|binding| binding.reality == name);

    if (!living.is_empty() || global_bound) && !force {
        let list = living
            .iter()
            .map(|p| format!("  - {}", p.display()))
            .collect::<Vec<_>>()
            .join("\n");
        let error = match (living.is_empty(), global_bound) {
            (false, true) => DomainError::RealityStillBoundWithGlobalScope {
                reality: name.to_string(),
                count: living.len(),
                list,
            },
            (false, false) => DomainError::RealityStillBound {
                reality: name.to_string(),
                count: living.len(),
                list,
            },
            (true, true) => DomainError::RealityStillBoundInGlobalScope {
                reality: name.to_string(),
            },
            (true, false) => unreachable!("guarded by the binding check above"),
        };
        return Err(error.into());
    }

    let mut unbound = 0usize;
    let mut cleared_global_scope = false;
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
        if global_bound {
            clear_global_scope_binding(paths, &mut state)?;
            cleared_global_scope = true;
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
            "cleared_global_scope": cleared_global_scope,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        let mut notes = Vec::new();
        if unbound > 0 {
            notes.push(format!("unbound {unbound} workspace(s)"));
        }
        if cleared_global_scope {
            notes.push(format!("cleared {GLOBAL_SCOPE_LABEL}"));
        }
        let extra = if notes.is_empty() {
            String::new()
        } else {
            format!(" ({})", notes.join(", "))
        };
        ui.success(
            &format!("Removed reality '{name}'{extra}"),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

struct WorkspaceShiftOutcome {
    workspace: PathBuf,
    reality: String,
    targets: Vec<AgentTarget>,
    report: ReconcileReport,
    subagents: Vec<SubagentStatus>,
    sources: Vec<SourceStatusJson>,
    warnings: Vec<String>,
}

impl WorkspaceShiftOutcome {
    fn status_json(&self) -> StatusJson {
        let collision_labels: Vec<String> = self
            .report
            .collisions
            .iter()
            .map(|c| format!("{}: {}", c.rel_path, c.reason))
            .collect();
        StatusJson {
            workspace: self.workspace.display().to_string(),
            bound: true,
            reality: Some(self.reality.clone()),
            projection: ProjectionJson::from_slices(
                &self.targets,
                &self.report.projected_paths,
                &collision_labels,
            ),
            subagents: self.subagents.clone(),
            sources: self.sources.clone(),
            warnings: self.warnings.clone(),
        }
    }
}

fn perform_workspace_shift<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    name: &str,
    target_overrides: Vec<AgentTarget>,
) -> Result<WorkspaceShiftOutcome> {
    let txn = StoreTxn::new();
    // Refresh external Sources and reconcile all referencing Realities inside the same
    // transaction as this shift projection so any error rolls everything back.
    let refresh = refresh_referenced_sources(paths, name, None, &txn, ui)?;

    let cwd = env::current_dir().context("failed to determine current directory")?;
    let workspace = canonicalize_workspace(&cwd)?;
    let reality = RealityManifest::load(paths, name)?;
    let config = paths.load_config()?;

    let targets = if target_overrides.is_empty() {
        config.default_targets
    } else {
        target_overrides
    };
    let subagents = subagent_status_list(Some(&reality), &targets);
    let sources = manifest_source_statuses(paths, &reality);

    let mut state = BindingsState::load(paths)?;
    state.prune_orphans();
    let previous = state.workspaces.get(&workspace).cloned();
    guard_shift_workspace(
        paths,
        &reality,
        &workspace,
        &targets,
        previous.as_ref(),
        &txn,
    )?;

    let report = ui.with_spinner(
        &format!("Projecting '{name}' into {}", workspace.display()),
        || reconcile_workspace(paths, &reality, &workspace, &targets, previous.as_ref()),
    )?;

    let collision_labels: Vec<String> = report
        .collisions
        .iter()
        .map(|c| format!("{}: {}", c.rel_path, c.reason))
        .collect();
    let binding = WorkspaceBinding {
        reality: reality.name.clone(),
        targets: targets.clone(),
        projected_paths: report.projected_paths.clone(),
        collisions: collision_labels,
    };
    state.workspaces.insert(workspace.clone(), binding);
    state.save(paths)?;
    txn.commit();

    Ok(WorkspaceShiftOutcome {
        workspace,
        reality: reality.name,
        targets,
        report,
        subagents,
        sources,
        warnings: refresh.warnings,
    })
}

fn warn_shift_collisions<U: Ui>(ui: &U, outcome: &WorkspaceShiftOutcome) {
    for collision in &outcome.report.collisions {
        ui.warn(&format!(
            "skipped '{}' ({})",
            collision.rel_path, collision.reason
        ));
    }
}

fn emit_shift_success<U: Ui>(ui: &U, outcome: &WorkspaceShiftOutcome, started: Instant) {
    if ui.is_json() {
        return;
    }
    let targets_str = outcome
        .targets
        .iter()
        .map(AgentTarget::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    ui.success(
        &format!(
            "Shifted to '{}' (targets: {})",
            outcome.reality, targets_str
        ),
        Some(started.elapsed()),
    );
}

fn cmd_shift<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    name: &str,
    target_overrides: Vec<AgentTarget>,
) -> Result<()> {
    let started = Instant::now();
    let outcome = perform_workspace_shift(paths, ui, name, target_overrides)?;
    warn_shift_collisions(ui, &outcome);

    if ui.is_json() {
        let status = outcome.status_json();
        ui.emit_json(&serde_json::to_string_pretty(&status)?);
    } else {
        emit_shift_success(ui, &outcome, started);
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
    let txn = StoreTxn::new();
    let refresh = refresh_referenced_sources(paths, name, None, &txn, ui)?;
    let mut report = ui.with_spinner(
        &format!("Projecting '{name}' into the Global Scope"),
        || global_shift(paths, name, &target_overrides, &txn),
    )?;
    report.warnings = refresh.warnings.clone();
    if let Ok(reality) = RealityManifest::load(paths, name) {
        report.sources = manifest_source_statuses(paths, &reality);
    }
    txn.commit();

    for collision in &report.collisions {
        warn_global_collision(ui, collision);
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
        ui.println("No Current Reality is active in this Workspace.");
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
            "Global Scope is not active; it is already unset with no managed projection to remove.",
        );
    }
    Ok(())
}

fn source_status_and_warnings(
    paths: &XdgPaths,
    reality: Option<&RealityManifest>,
) -> (Vec<SourceStatusJson>, Vec<String>) {
    let Some(reality) = reality else {
        return (Vec::new(), Vec::new());
    };
    let sources = manifest_source_statuses(paths, reality);
    let mut warnings = Vec::new();
    for source in &sources {
        if let Some(warning) = &source.warning {
            if !warnings.contains(warning) {
                warnings.push(warning.clone());
            }
        }
    }
    (sources, warnings)
}

fn render_sources<U: Ui>(sources: &[SourceStatusJson], ui: &U) {
    if sources.is_empty() {
        return;
    }
    ui.println("Sources:");
    for source in sources {
        let locator = source
            .url
            .clone()
            .or_else(|| source.path.clone())
            .or_else(|| {
                source
                    .provider
                    .as_ref()
                    .zip(source.locator.as_ref())
                    .map(|(provider, locator)| format!("{provider}:{locator}"))
            })
            .unwrap_or_else(|| source.source_id.clone());
        let revision = source
            .revision
            .as_deref()
            .map(short_content_hash)
            .unwrap_or_else(|| "(not cached)".to_string());
        let plugin_label = source
            .plugin_name
            .as_deref()
            .map(|name| format!("{name} "))
            .unwrap_or_default();
        ui.println(&format!(
            "  - {}{plugin_label}  [{}]  {}  @ {}  ({})",
            source.id, source.kind, locator, revision, source.status
        ));
        if source.component_counts.total > 0 {
            ui.println(&format!(
                "    components: {} skills, {} rules, {} subagents",
                source.component_counts.skills,
                source.component_counts.rules,
                source.component_counts.subagents
            ));
        }
        if let Some(warning) = &source.warning {
            ui.println(&format!("    warning: {warning}"));
        }
    }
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
            Some((root, binding)) => {
                let reality = RealityManifest::load(paths, &binding.reality).ok();
                let (sources, warnings) = source_status_and_warnings(paths, reality.as_ref());
                StatusJson {
                    workspace: root.display().to_string(),
                    bound: true,
                    reality: Some(binding.reality.clone()),
                    projection: ProjectionJson::from_slices(
                        &binding.targets,
                        &binding.projected_paths,
                        &binding.collisions,
                    ),
                    subagents: subagent_status_list(reality.as_ref(), &binding.targets),
                    sources,
                    warnings,
                }
            }
            None => StatusJson {
                workspace: workspace.display().to_string(),
                bound: false,
                reality: None,
                projection: ProjectionJson::default(),
                subagents: Vec::new(),
                sources: Vec::new(),
                warnings: Vec::new(),
            },
        };
        ui.emit_json(&serde_json::to_string_pretty(&status)?);
        return Ok(());
    }

    match matched {
        Some((root, binding)) => {
            ui.println(&format!("Reality:     {}", binding.reality));
            ui.println(&format!("Workspace:   {}", root.display()));
            ProjectionJson::from_slices(
                &binding.targets,
                &binding.projected_paths,
                &binding.collisions,
            )
            .render(ui);
            let reality = RealityManifest::load(paths, &binding.reality).ok();
            let subagents = subagent_status_list(reality.as_ref(), &binding.targets);
            render_subagents(&subagents, ui);
            let (sources, _warnings) = source_status_and_warnings(paths, reality.as_ref());
            render_sources(&sources, ui);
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
    let projection = binding
        .as_ref()
        .map(|binding| {
            ProjectionJson::from_slices(
                &binding.targets,
                &binding.projected_paths,
                &binding.collisions,
            )
        })
        .unwrap_or_default();
    let reality = binding
        .as_ref()
        .and_then(|binding| RealityManifest::load(paths, &binding.reality).ok());
    let subagents = binding
        .as_ref()
        .map(|binding| subagent_status_list(reality.as_ref(), &binding.targets))
        .unwrap_or_default();
    let (sources, warnings) = source_status_and_warnings(paths, reality.as_ref());

    if ui.is_json() {
        let status = GlobalStatusJson {
            scope: GLOBAL_SCOPE_JSON_ID.to_string(),
            active: binding.is_some(),
            reality: binding.as_ref().map(|binding| binding.reality.clone()),
            projection,
            subagents,
            sources,
            warnings,
        };
        ui.emit_json(&serde_json::to_string_pretty(&status)?);
        return Ok(());
    }

    ui.println(&format!("Scope:       {GLOBAL_SCOPE_LABEL}"));
    match binding {
        Some(binding) => {
            ui.println("Status:      active");
            ui.println(&format!("Reality:     {}", binding.reality));
            projection.render(ui);
            render_subagents(&subagents, ui);
            render_sources(&sources, ui);
        }
        None => {
            ui.println("Status:      unset");
            ui.println("Reality:     (none)");
            projection.render(ui);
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
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let base_dir = match output {
        Some(path) => {
            let absolute = if path.is_absolute() {
                path.to_path_buf()
            } else {
                cwd.join(path)
            };
            absolute
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| cwd.clone())
        }
        None => cwd,
    };
    let portable = export_reality(paths, &manifest, &base_dir)?;
    let toml_str = portable.to_toml_string()?;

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

fn warn_global_collision<U: Ui>(ui: &U, collision: &str) {
    ui.warn(&format!("{GLOBAL_SCOPE_LABEL}: skipped {collision}"));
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
        warn_global_collision(ui, collision);
        collisions_out.push(format!("{GLOBAL_SCOPE_LABEL}: {collision}"));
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
    target: RealityTarget,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let result = ui.with_spinner(&format!("Adding rule to '{reality_name}'"), || {
        add_rule(paths, &reality_name, &path, name.as_deref(), editable)
    })?;
    for collision in &result.global_collisions {
        warn_global_collision(ui, collision);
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

fn cmd_rule_list<U: Ui>(paths: &XdgPaths, ui: &U, target: RealityTarget) -> Result<()> {
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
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
            RuleSource::Manual { .. } => "manual",
            RuleSource::Editable { .. } => "editable",
            RuleSource::Source { .. } => "source",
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
    target: RealityTarget,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let result = ui.with_spinner(
        &format!("Removing rule '{slug}' from '{reality_name}'"),
        || remove_rule(paths, &reality_name, slug),
    )?;
    for collision in &result.global_collisions {
        warn_global_collision(ui, collision);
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

fn cmd_subagent_add<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    path: PathBuf,
    name: Option<String>,
    editable: bool,
    target: RealityTarget,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let result = ui.with_spinner(&format!("Adding subagent to '{reality_name}'"), || {
        add_subagent(paths, &reality_name, &path, name.as_deref(), editable)
    })?;
    for collision in &result.global_collisions {
        warn_global_collision(ui, collision);
    }

    if ui.is_json() {
        let payload = serde_json::json!({
            "reality": reality_name,
            "subagent": result.entry,
            "reconciled_workspaces": result.reconciled_workspaces,
            "reconciled_global": result.reconciled_global,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        let mode = if editable { "editable" } else { "store" };
        ui.success(
            &format!(
                "Added subagent '{}' ({mode}) in '{}' ({} workspace(s) reconciled)",
                result.entry.name, reality_name, result.reconciled_workspaces
            ),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_subagent_list<U: Ui>(paths: &XdgPaths, ui: &U, target: RealityTarget) -> Result<()> {
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let subagents = list_subagents(paths, &reality_name)?;

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&subagents)?);
        return Ok(());
    }

    if subagents.is_empty() {
        ui.println(&format!(
            "No subagents in reality '{reality_name}'. Add one with `rlt subagent add <path>`."
        ));
        return Ok(());
    }

    for subagent in subagents {
        let mode = match &subagent.source {
            SubagentSource::Manual { .. } => "manual",
            SubagentSource::Editable { .. } => "editable",
            SubagentSource::Source { .. } => "source",
        };
        let desc = subagent
            .description
            .as_deref()
            .map(|d| format!("  {d}"))
            .unwrap_or_default();
        ui.println(&format!("{}  [{mode}]{desc}", subagent.name));
    }
    Ok(())
}

fn cmd_subagent_remove<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    name: &str,
    target: RealityTarget,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let result = ui.with_spinner(
        &format!("Removing subagent '{name}' from '{reality_name}'"),
        || remove_subagent(paths, &reality_name, name),
    )?;
    for collision in &result.global_collisions {
        warn_global_collision(ui, collision);
    }

    if ui.is_json() {
        let payload = serde_json::json!({
            "reality": reality_name,
            "removed": result.entry.name,
            "reconciled_workspaces": result.reconciled_workspaces,
            "reconciled_global": result.reconciled_global,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        ui.success(
            &format!(
                "Removed subagent '{}' from '{}' ({} workspace(s) reconciled)",
                result.entry.name, reality_name, result.reconciled_workspaces
            ),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn expand_plugin_components(raw: Vec<String>) -> Result<Vec<String>> {
    let mut expanded = Vec::new();
    for value in raw {
        for part in value.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                anyhow::bail!("plugin component filter cannot contain an empty name");
            }
            expanded.push(trimmed.to_string());
        }
    }
    Ok(expanded)
}

fn parse_plugin_add_descriptor(
    raw: &str,
    subpath: Option<String>,
    git_ref: Option<String>,
    mut components: Vec<String>,
    base_url: &str,
) -> Result<SourceDescriptor> {
    let install_target = classify_install_target(raw, base_url)?;
    match install_target {
        InstallTarget::LocalPath(path) => Ok(SourceDescriptor::Plugin {
            url: None,
            path: Some(path.to_string_lossy().into_owned()),
            git_ref,
            subpath,
            components: expand_plugin_components(components)?,
        }),
        InstallTarget::Git(spec) => {
            let resolved_ref = match (git_ref, spec.git_ref) {
                (Some(flag), Some(spec)) if flag.trim() != spec.trim() => {
                    anyhow::bail!(
                        "conflicting Git refs for plugin source: --ref '{}' vs '{}'",
                        flag,
                        spec
                    );
                }
                (Some(flag), _) => Some(flag),
                (None, Some(spec)) => Some(spec),
                (None, None) => None,
            };
            components.extend(spec.skills);
            Ok(SourceDescriptor::Plugin {
                url: Some(spec.url),
                path: None,
                git_ref: resolved_ref,
                subpath,
                components: expand_plugin_components(components)?,
            })
        }
        InstallTarget::Provider(_) => {
            anyhow::bail!(
                "Skill Provider locators are not supported by `rlt plugin add`; use `rlt install` for Skill Provider packages"
            )
        }
    }
}

struct DescriptorPluginFields {
    url: Option<String>,
    path: Option<String>,
    git_ref: Option<String>,
    subpath: Option<String>,
    components: Vec<String>,
}

fn descriptor_plugin_fields(descriptor: &SourceDescriptor) -> DescriptorPluginFields {
    match descriptor {
        SourceDescriptor::Plugin {
            url,
            path,
            git_ref,
            subpath,
            components,
        } => DescriptorPluginFields {
            url: url.clone(),
            path: path.clone(),
            git_ref: git_ref.clone(),
            subpath: subpath.clone(),
            components: components.clone(),
        },
        _ => DescriptorPluginFields {
            url: None,
            path: None,
            git_ref: None,
            subpath: None,
            components: Vec::new(),
        },
    }
}

fn cmd_plugin_add<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    source: &str,
    subpath: Option<String>,
    git_ref: Option<String>,
    components: Vec<String>,
    target: RealityTarget,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let config = paths.load_config()?;
    let base_url = config.effective_git_base_url();
    let descriptor = parse_plugin_add_descriptor(source, subpath, git_ref, components, &base_url)?;
    let result = ui.with_spinner(
        &format!("Resolving plugin source into '{reality_name}'"),
        || add_plugin(paths, &reality_name, descriptor, ui),
    )?;
    for collision in &result.collisions {
        ui.warn(&format!("projection collision: {collision}"));
    }

    if ui.is_json() {
        let DescriptorPluginFields {
            url,
            path,
            git_ref,
            subpath,
            components: component_filter,
        } = descriptor_plugin_fields(&result.descriptor);
        let skills = result.skill_names();
        let rules = result.rule_names();
        let subagents = result.subagent_names();
        let counts = result.component_counts();
        let mut installed: Vec<String> = Vec::new();
        installed.extend(skills.iter().cloned());
        installed.extend(rules.iter().cloned());
        installed.extend(subagents.iter().cloned());
        let source_path = url.clone().or_else(|| path.clone());
        let commit = Some(result.revision.clone());
        let plugin_obj = serde_json::json!({
            "name": result.plugin_name,
            "id": result.declaration_id,
            "source_id": result.source_id,
            "kind": "plugin",
            "lifecycle": "external",
            "url": url,
            "path": path,
            "git_ref": git_ref,
            "subpath": subpath,
            "component_filter": component_filter,
            "skills": skills,
            "rules": rules,
            "subagents": subagents,
            "component_counts": counts,
            "revision": result.revision,
            "source_revision": result.revision,
            "snapshot_hash": result.snapshot_hash,
            "status": result.status,
            "warning": result.warning,
        });
        let payload = serde_json::json!({
            "reality": reality_name,
            "plugin": plugin_obj,
            "name": result.plugin_name,
            "plugin_name": result.plugin_name,
            "description": result.plugin_description,
            "lifecycle": "external",
            "source_kind": "plugin",
            "source_id": result.source_id,
            "source_path": source_path,
            "id": result.declaration_id,
            "url": url,
            "path": path,
            "git_ref": git_ref,
            "subpath": subpath,
            "component_filter": component_filter,
            "revision": result.revision,
            "source_revision": result.revision,
            "snapshot_hash": result.snapshot_hash,
            "commit": commit,
            "status": result.status,
            "warning": result.warning,
            "reused_snapshot": result.reused_snapshot,
            "reused_cache": result.reused_snapshot,
            "skills": skills,
            "rules": rules,
            "subagents": subagents,
            "components": {
                "skills": skills.clone(),
                "rules": rules.clone(),
                "subagents": subagents.clone(),
                "counts": counts.clone(),
            },
            "component_counts": counts,
            "installed": installed,
            "refreshed_workspaces": result.refreshed_workspaces,
            "refreshed_global": result.refreshed_global,
            "collisions": result.collisions,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        let counts = result.component_counts();
        let ws_note = if result.refreshed_workspaces == 0 {
            String::new()
        } else {
            format!(" across {} workspace(s)", result.refreshed_workspaces)
        };
        let cache_note = if result.reused_snapshot {
            format!(", cached @ {}", short_hash(&result.revision))
        } else {
            format!(" @ {}", short_hash(&result.revision))
        };
        ui.success(
            &format!(
                "Added plugin '{}' to '{}' ({} skills, {} rules, {} subagents{cache_note}){ws_note}",
                result.plugin_name,
                reality_name,
                counts.skills,
                counts.rules,
                counts.subagents
            ),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_plugin_list<U: Ui>(paths: &XdgPaths, ui: &U, target: RealityTarget) -> Result<()> {
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let plugins = list_plugins(paths, &reality_name)?;
    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&plugins)?);
        return Ok(());
    }
    if plugins.is_empty() {
        ui.println(&format!(
            "No plugin sources in reality '{reality_name}'. Add one with `rlt plugin add <source>`."
        ));
        return Ok(());
    }
    for plugin in plugins {
        let locator = plugin
            .url
            .clone()
            .or_else(|| plugin.path.clone())
            .unwrap_or_else(|| plugin.source_id.clone());
        let revision = plugin
            .revision
            .as_deref()
            .map(short_hash)
            .unwrap_or("(not cached)");
        ui.println(&format!(
            "{}  [plugin]  {}  @ {}  ({})",
            plugin.name, locator, revision, plugin.status
        ));
        ui.println(&format!(
            "  source: {}  ({} skills, {} rules, {} subagents)",
            plugin.id,
            plugin.component_counts.skills,
            plugin.component_counts.rules,
            plugin.component_counts.subagents
        ));
        if let Some(subpath) = &plugin.subpath {
            ui.println(&format!("  subpath: {subpath}"));
        }
        if let Some(warning) = &plugin.warning {
            ui.println(&format!("  warning: {warning}"));
        }
    }
    Ok(())
}

fn cmd_plugin_remove<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    name: &str,
    target: RealityTarget,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let result = ui.with_spinner(
        &format!("Removing plugin source '{name}' from '{reality_name}'"),
        || remove_plugin(paths, &reality_name, name, ui),
    )?;
    for collision in &result.collisions {
        ui.warn(&format!("projection collision: {collision}"));
    }
    if ui.is_json() {
        let payload = serde_json::json!({
            "reality": reality_name,
            "removed": result.plugin_name,
            "plugin": result.plugin_name,
            "source_id": result.source_id,
            "id": result.declaration_id,
            "removed_components": {
                "skills": result.removed_skills.clone(),
                "rules": result.removed_rules.clone(),
                "subagents": result.removed_subagents.clone(),
            },
            "removed_skills": result.removed_skills,
            "removed_rules": result.removed_rules,
            "removed_subagents": result.removed_subagents,
            "reconciled_workspaces": result.reconciled_workspaces,
            "reconciled_global": result.reconciled_global,
            "collisions": result.collisions,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        let ws_note = if result.reconciled_workspaces == 0 {
            String::new()
        } else {
            format!(" across {} workspace(s)", result.reconciled_workspaces)
        };
        ui.success(
            &format!(
                "Removed plugin '{}' from '{}' ({} skills, {} rules, {} subagents){ws_note}",
                result.plugin_name,
                reality_name,
                result.removed_skills.len(),
                result.removed_rules.len(),
                result.removed_subagents.len()
            ),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_plugin_update<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    name: Option<&str>,
    target: RealityTarget,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    if let Some(name) = name {
        let manifest = RealityManifest::load(paths, &reality_name)?;
        if resolve_plugin_declaration(paths, &manifest, name)?.is_none() {
            anyhow::bail!("plugin source '{name}' not found in Reality '{reality_name}'");
        }
    }
    let txn = StoreTxn::new();
    let report = refresh_referenced_sources(paths, &reality_name, None, &txn, ui)?;
    txn.commit();
    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    if report.items.is_empty() {
        ui.println(&format!(
            "No external Source content referenced by '{reality_name}'."
        ));
        return Ok(());
    }
    for item in &report.items {
        let from = item
            .old_commit
            .as_deref()
            .map(short_content_hash)
            .unwrap_or_else(|| "(none)".to_string());
        let to = item
            .new_commit
            .as_deref()
            .or(item.revision.as_deref())
            .map(short_content_hash)
            .unwrap_or_else(|| "(none)".to_string());
        let status = match item.status {
            UpdateStatus::Updated => format!("updated {from} -> {to}"),
            UpdateStatus::UpToDate => format!("up to date ({to})"),
        };
        ui.println(&format!("{}  {status}", item.name));
    }
    let ws_note = if report.refreshed_workspaces == 0 {
        String::new()
    } else {
        format!(" across {} workspace(s)", report.refreshed_workspaces)
    };
    ui.success(
        &format!(
            "Updated {} item(s) in '{reality_name}'{ws_note}",
            report.updated_count
        ),
        Some(started.elapsed()),
    );
    Ok(())
}

fn cmd_install<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    source: &str,
    editable: bool,
    install_all: bool,
    target: RealityTarget,
) -> Result<()> {
    let config = paths.load_config()?;
    let install_target = classify_install_target(source, &config.effective_git_base_url())?;

    match install_target {
        InstallTarget::LocalPath(local_path) => {
            cmd_install_local(paths, ui, &local_path, editable, target)
        }
        InstallTarget::Git(spec) => cmd_install_git(paths, ui, spec, editable, install_all, target),
        InstallTarget::Provider(spec) => {
            cmd_install_provider(paths, ui, spec, editable, install_all, target)
        }
    }
}

fn cmd_install_local<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    local_path: &Path,
    editable: bool,
    target: RealityTarget,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;

    let mode_label = if editable { "editable" } else { "manual" };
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
            "lifecycle": entry.source.lifecycle().as_str(),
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
            "manual, cached"
        } else {
            "manual"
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

fn ensure_manifest_source(manifest: &mut RealityManifest, descriptor: &SourceDescriptor) -> String {
    let identity = descriptor.identity();
    if let Some(existing) = manifest
        .sources
        .iter()
        .find(|declaration| declaration.descriptor().identity() == identity)
    {
        return existing.id().to_string();
    }
    let declaration = SourceDeclaration::from_descriptor(descriptor.clone());
    let id = declaration.id().to_string();
    manifest.sources.push(declaration);
    manifest.sources.sort_by(|a, b| a.id().cmp(b.id()));
    id
}

fn cmd_install_git<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    spec: crate::git_source::GitSkillSpec,
    editable: bool,
    install_all: bool,
    target: RealityTarget,
) -> Result<()> {
    if editable {
        anyhow::bail!("--editable is only supported for local skill paths, not Git repositories");
    }

    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let _lock = SourceLock::acquire(paths)?;
    let txn = StoreTxn::new();
    let config = paths.load_config()?;
    let base_url = config.effective_git_base_url();
    let mut ctx = ResolverContext::new();

    ui.step(&format!("Resolving Git source {}", spec.url));
    let discovery_descriptor = normalize_descriptor(
        &SourceDescriptor::Git {
            url: spec.url.clone(),
            git_ref: spec.git_ref.clone(),
            subpath: None,
            components: Vec::new(),
        },
        &base_url,
    )?;
    let discovery = resolve_source_snapshot(paths, &discovery_descriptor, &mut ctx, &txn, ui)?;
    let discovered_snapshot = CommitSnapshot {
        url: spec.url.clone(),
        commit: discovery.snapshot.revision.clone(),
        skills: discovery
            .snapshot
            .skills
            .iter()
            .map(|skill| DiscoveredSkill {
                name: skill.name.clone(),
                description: skill.description.clone(),
                subpath: skill.subpath.clone(),
                store_path: skill.store_path.clone(),
                content_hash: skill.content_hash.clone(),
            })
            .collect(),
    };
    if discovery.reused_snapshot {
        ui.step(&format!(
            "Reused cached revision {} from Skill Store",
            short_sha(&discovery.snapshot.revision)
        ));
    }

    let selected = select_skills(
        &discovered_snapshot,
        &spec,
        install_all,
        ui.is_interactive(),
        &TerminalPrompter,
    )?;
    let all_selected = selected.len() == discovered_snapshot.skills.len();
    let components = if all_selected {
        Vec::new()
    } else {
        let mut names: Vec<String> = selected.iter().map(|skill| skill.name.clone()).collect();
        names.sort();
        names.dedup();
        names
    };
    let final_descriptor = normalize_descriptor(
        &SourceDescriptor::Git {
            url: spec.url.clone(),
            git_ref: spec.git_ref.clone(),
            subpath: None,
            components,
        },
        &base_url,
    )?;
    let snapshot = if final_descriptor.identity() == discovery.descriptor.identity() {
        discovery.snapshot.clone()
    } else {
        let resolved = resolve_source_snapshot(paths, &final_descriptor, &mut ctx, &txn, ui)?;
        if let Some(warning) = &resolved.warning {
            ui.warn(warning);
        }
        resolved.snapshot
    };
    let reused_cache = discovery.reused_snapshot;

    let mut manifest = RealityManifest::load(paths, &reality_name)?;
    let source_id = ensure_manifest_source(&mut manifest, &final_descriptor);
    let mut entries = Vec::with_capacity(selected.len());
    for skill in &selected {
        let component = snapshot
            .skills
            .iter()
            .find(|component| {
                component.name == skill.name
                    && (skill.subpath.is_none() || component.subpath == skill.subpath)
            })
            .or_else(|| {
                snapshot
                    .skills
                    .iter()
                    .find(|component| component.name == skill.name)
            })
            .with_context(|| {
                format!(
                    "skill '{}' was not present in the resolved snapshot for source '{}'",
                    skill.name,
                    final_descriptor.identity()
                )
            })?;
        let entry = SkillEntry {
            name: component.name.clone(),
            description: Some(component.description.clone()),
            source: SkillSource::Source {
                source: source_id.clone(),
                subpath: component.subpath.clone(),
                revision: snapshot.revision.clone(),
                content_hash: component.content_hash.clone(),
            },
            resolved_path: Some(component.store_path.clone()),
        };
        if let Some(existing) = manifest.skills.iter_mut().find(|s| s.name == entry.name) {
            *existing = entry.clone();
        } else {
            manifest.skills.push(entry.clone());
        }
        entries.push(entry);
    }
    manifest.skills.sort_by(|a, b| a.name.cmp(&b.name));
    let manifest_toml = manifest.to_toml_string()?;
    txn.write_atomic(
        &paths.reality_manifest_file(&reality_name),
        manifest_toml.as_bytes(),
    )?;
    let (refreshed_workspaces, refreshed_global, collisions_out) =
        reconcile_reality_projections_txn(paths, &reality_name, &txn, ui)?;
    txn.commit();

    if ui.is_json() {
        let descriptor_url = final_descriptor_url(&final_descriptor);
        if entries.len() == 1 {
            let entry = &entries[0];
            let (_, _, content_hash) = describe_skill_source(&entry.source);
            let payload = serde_json::json!({
                "reality": reality_name,
                "name": entry.name,
                "description": entry.description,
                "lifecycle": entry.source.lifecycle().as_str(),
                "source_kind": "git",
                "source_path": descriptor_url,
                "source_id": source_id,
                "source_revision": snapshot.revision,
                "git_ref": spec.git_ref,
                "commit": snapshot.revision,
                "content_hash": content_hash,
                "reused_cache": reused_cache,
                "refreshed_workspaces": refreshed_workspaces,
                "refreshed_global": refreshed_global,
                "collisions": collisions_out,
                "installed": entries.iter().map(|e| &e.name).collect::<Vec<_>>(),
            });
            ui.emit_json(&serde_json::to_string_pretty(&payload)?);
        } else {
            let items: Vec<_> = entries
                .iter()
                .map(|entry| {
                    let (_, _, content_hash) = describe_skill_source(&entry.source);
                    serde_json::json!({
                        "name": entry.name,
                        "description": entry.description,
                        "lifecycle": entry.source.lifecycle().as_str(),
                        "source_kind": "git",
                        "source_path": descriptor_url,
                        "source_id": source_id,
                        "source_revision": snapshot.revision,
                        "git_ref": spec.git_ref,
                        "commit": snapshot.revision,
                        "content_hash": content_hash,
                    })
                })
                .collect();
            let payload = serde_json::json!({
                "reality": reality_name,
                "lifecycle": "external",
                "source_kind": "git",
                "source_path": descriptor_url,
                "source_id": source_id,
                "source_revision": snapshot.revision,
                "git_ref": spec.git_ref,
                "commit": snapshot.revision,
                "reused_cache": reused_cache,
                "installed": items,
                "refreshed_workspaces": refreshed_workspaces,
                "refreshed_global": refreshed_global,
                "collisions": collisions_out,
            });
            ui.emit_json(&serde_json::to_string_pretty(&payload)?);
        }
    } else {
        let cache_note = if reused_cache {
            format!("git @ {}, cached", short_sha(&snapshot.revision))
        } else {
            format!("git @ {}", short_sha(&snapshot.revision))
        };
        let ws_note = if refreshed_workspaces == 0 {
            String::new()
        } else {
            format!(" across {refreshed_workspaces} workspace(s)")
        };
        let names = entries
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

fn final_descriptor_url(descriptor: &SourceDescriptor) -> Option<String> {
    match descriptor {
        SourceDescriptor::Git { url, .. } => Some(url.clone()),
        SourceDescriptor::Provider { .. } => None,
        SourceDescriptor::Plugin { url, path, .. } => url.clone().or_else(|| path.clone()),
    }
}

fn cmd_install_provider<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    spec: ProviderInstallSpec,
    editable: bool,
    install_all: bool,
    target: RealityTarget,
) -> Result<()> {
    if editable {
        anyhow::bail!(
            "--editable is only supported for local skill paths, not Skill Provider installs"
        );
    }
    if install_all {
        anyhow::bail!(
            "--all is only supported for Git repository installs, not Skill Provider installs"
        );
    }

    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let _lock = SourceLock::acquire(paths)?;
    let txn = StoreTxn::new();
    let config = paths.load_config()?;
    let base_url = config.effective_git_base_url();
    let mut ctx = ResolverContext::new();
    let descriptor = normalize_descriptor(
        &SourceDescriptor::Provider {
            provider: spec.provider.clone(),
            locator: spec.locator.to_string(),
        },
        &base_url,
    )?;
    let resolved = resolve_source_snapshot(paths, &descriptor, &mut ctx, &txn, ui)?;
    if let Some(warning) = &resolved.warning {
        ui.warn(warning);
    }
    let component =
        resolved.snapshot.skills.first().cloned().ok_or_else(|| {
            anyhow::anyhow!("Skill Provider package resolved with no skill content")
        })?;
    let mut manifest = RealityManifest::load(paths, &reality_name)?;
    if manifest
        .skills
        .iter()
        .any(|skill| skill.name == component.name)
    {
        anyhow::bail!(
            "skill '{}' already exists in Reality '{}' (duplicate Skill name); Skill Provider package '{}:{}' was not installed",
            component.name,
            reality_name,
            spec.provider,
            spec.locator
        );
    }
    let source_id = ensure_manifest_source(&mut manifest, &descriptor);
    let entry = SkillEntry {
        name: component.name.clone(),
        description: Some(component.description.clone()),
        source: SkillSource::Source {
            source: source_id.clone(),
            subpath: component.subpath.clone(),
            revision: resolved.snapshot.revision.clone(),
            content_hash: component.content_hash.clone(),
        },
        resolved_path: Some(component.store_path.clone()),
    };
    manifest.skills.push(entry.clone());
    manifest.skills.sort_by(|a, b| a.name.cmp(&b.name));
    let manifest_toml = manifest.to_toml_string()?;
    txn.write_atomic(
        &paths.reality_manifest_file(&reality_name),
        manifest_toml.as_bytes(),
    )?;
    let (refreshed_workspaces, refreshed_global, collisions_out) =
        reconcile_reality_projections_txn(paths, &reality_name, &txn, ui)?;
    txn.commit();

    let provenance = component
        .provenance
        .clone()
        .unwrap_or_else(|| ProviderProvenance {
            provider: spec.provider.clone(),
            locator: spec.locator.to_string(),
            content_hash: component.content_hash.clone(),
            license: None,
            verified: false,
            ai_audit_verdict: None,
            security_flags: Vec::new(),
            source_repo: None,
            commit_sha: None,
            dependencies: Vec::new(),
        });
    let reused_cache = resolved.reused_snapshot;

    if ui.is_json() {
        let payload = serde_json::json!({
            "reality": reality_name,
            "name": entry.name,
            "description": entry.description,
            "lifecycle": "external",
            "source_kind": "provider",
            "source_path": format!("{}:{}", spec.provider, spec.locator),
            "source_id": source_id,
            "source_revision": resolved.snapshot.revision,
            "provider": provenance.provider,
            "locator": provenance.locator,
            "content_hash": component.content_hash,
            "provenance": provider_provenance_json(&provenance),
            "risky": provenance.is_risky(),
            "reused_cache": reused_cache,
            "refreshed_workspaces": refreshed_workspaces,
            "refreshed_global": refreshed_global,
            "collisions": collisions_out,
        });
        ui.emit_json(&serde_json::to_string_pretty(&payload)?);
    } else {
        let ws_note = if refreshed_workspaces == 0 {
            String::new()
        } else {
            format!(" across {refreshed_workspaces} workspace(s)")
        };
        let cache_note = if reused_cache {
            "provider, cached"
        } else {
            "provider"
        };
        ui.success(
            &format!(
                "Installed '{}' into '{}' ({}: {} {}){ws_note}",
                entry.name, reality_name, cache_note, provenance.provider, provenance.locator
            ),
            Some(started.elapsed()),
        );
    }
    Ok(())
}

fn cmd_update<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    skill_filter: Option<&str>,
    target: RealityTarget,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let txn = StoreTxn::new();
    let report = refresh_referenced_sources(paths, &reality_name, skill_filter, &txn, ui)?;
    txn.commit();

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if report.items.is_empty() {
        ui.println(&format!(
            "No external Source content referenced by '{reality_name}'."
        ));
        return Ok(());
    }

    for item in &report.items {
        let is_provider = item.provider.is_some();
        match item.status {
            UpdateStatus::Updated => {
                if is_provider {
                    ui.println(&format!(
                        "{}  updated {} -> {}",
                        item.name,
                        short_content_hash(item.old_content_hash.as_deref().unwrap_or("")),
                        short_content_hash(item.new_content_hash.as_deref().unwrap_or(""))
                    ));
                } else {
                    ui.println(&format!(
                        "{}  updated {} -> {}",
                        item.name,
                        short_update_revision(item.old_commit.as_deref().unwrap_or("")),
                        short_update_revision(item.new_commit.as_deref().unwrap_or(""))
                    ));
                }
            }
            UpdateStatus::UpToDate => {
                if is_provider {
                    ui.println(&format!(
                        "{}  up to date ({})",
                        item.name,
                        short_content_hash(item.content_hash.as_deref().unwrap_or(""))
                    ));
                } else {
                    ui.println(&format!(
                        "{}  up to date ({})",
                        item.name,
                        short_update_revision(item.new_commit.as_deref().unwrap_or(""))
                    ));
                }
            }
        }
    }

    let ws_note = if report.refreshed_workspaces == 0 {
        String::new()
    } else {
        format!(" across {} workspace(s)", report.refreshed_workspaces)
    };
    ui.success(
        &format!(
            "Updated {} item(s) in '{reality_name}'{ws_note}",
            report.updated_count
        ),
        Some(started.elapsed()),
    );
    Ok(())
}

fn skill_target_paths(name: &str) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut paths = Vec::new();
    for target in AgentTarget::all() {
        let rel = target.adapter().skill_rel_path(name);
        if seen.insert(rel.clone()) {
            paths.push(rel);
        }
    }
    paths
}

fn rule_target_paths(slug: &str) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut paths = Vec::new();
    for target in AgentTarget::all() {
        if let Some(rel) = target.adapter().rule_rel_path(slug) {
            if seen.insert(rel.clone()) {
                paths.push(rel);
            }
        }
    }
    paths
}

fn cmd_packages<U: Ui>(paths: &XdgPaths, ui: &U, target: RealityTarget) -> Result<()> {
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;
    let manifest = RealityManifest::load(paths, &reality_name)?;
    let registry = crate::source::load_registry(paths).ok();

    let mut packages: Vec<PackageJson> = Vec::new();

    for skill in &manifest.skills {
        let (source_kind, source_path, content_hash) = describe_skill_source(&skill.source);
        let mut package = PackageJson {
            content_type: "skill".to_string(),
            name: skill.name.clone(),
            description: skill.description.clone(),
            lifecycle: skill.source.lifecycle().as_str().to_string(),
            source_kind,
            source_path,
            content_hash: content_hash.clone(),
            source_id: None,
            source_revision: None,
            source_latest_revision: None,
            source_status: None,
            source_warning: None,
            git_ref: None,
            subpath: None,
            plugin_name: None,
            commit: None,
            provider: None,
            locator: None,
            provenance: None,
            target_paths: skill_target_paths(&skill.name),
            provenance_snapshot: None,
        };
        if let SkillSource::Source {
            source,
            revision,
            content_hash: entry_hash,
            ..
        } = &skill.source
        {
            package.source_id = Some(source.clone());
            package.source_revision = Some(revision.clone());
            if let Some(descriptor) = source_descriptor_for_id(&manifest, source) {
                if let Some(entry) = registry
                    .as_ref()
                    .and_then(|registry| registry.find(&descriptor))
                {
                    package.source_latest_revision = Some(entry.latest.revision.clone());
                    package.source_status = Some(entry.latest.status.as_str().to_string());
                    package.source_warning = entry.latest.warning.clone();
                }
                match &descriptor {
                    SourceDescriptor::Git {
                        git_ref, subpath, ..
                    } => {
                        package.git_ref = git_ref.clone();
                        package.subpath = subpath.clone();
                        package.commit = Some(revision.clone());
                        package.source_kind = "git".to_string();
                        package.source_path = final_descriptor_url(&descriptor);
                        package.provenance = Some(serde_json::json!({
                            "kind": "git",
                            "source_id": descriptor.identity(),
                            "url": final_descriptor_url(&descriptor),
                            "git_ref": git_ref,
                            "subpath": subpath,
                            "revision": revision,
                            "content_hash": entry_hash,
                        }));
                    }
                    SourceDescriptor::Provider { provider, locator } => {
                        package.provider = Some(provider.clone());
                        package.locator = Some(locator.clone());
                        package.source_kind = "provider".to_string();
                        package.source_path = Some(format!("{provider}:{locator}"));
                        if let Ok(Some(snapshot)) =
                            crate::source::load_latest_snapshot(paths, &descriptor)
                        {
                            if let Some(component) = snapshot
                                .skills
                                .iter()
                                .find(|component| component.name == skill.name)
                            {
                                if let Some(provenance) = &component.provenance {
                                    package.provenance = Some(provider_provenance_json(provenance));
                                    package.provenance_snapshot = Some(provenance.clone());
                                }
                            }
                        }
                    }
                    SourceDescriptor::Plugin {
                        url,
                        path,
                        git_ref,
                        subpath,
                        ..
                    } => {
                        package.source_kind = "plugin".to_string();
                        package.source_path = url.clone().or_else(|| path.clone());
                        package.git_ref = git_ref.clone();
                        package.subpath = subpath.clone();
                        package.plugin_name =
                            crate::source::latest_snapshot_plugin_metadata(paths, &descriptor)
                                .and_then(|(name, _)| name);
                        package.commit = Some(revision.clone());
                        package.provenance = Some(serde_json::json!({
                            "kind": "plugin",
                            "source_id": descriptor.identity(),
                            "url": url,
                            "path": path,
                            "git_ref": git_ref,
                            "subpath": subpath,
                            "revision": revision,
                            "content_hash": entry_hash,
                        }));
                    }
                }
            }
        }
        packages.push(package);
    }

    for rule in &manifest.rules {
        let (source_kind, source_path, content_hash) = describe_rule_source(&rule.source);
        let mut package = PackageJson {
            content_type: "rule".to_string(),
            name: rule.slug.clone(),
            description: rule.description.clone(),
            lifecycle: rule.source.lifecycle().as_str().to_string(),
            source_kind,
            source_path,
            content_hash: content_hash.clone(),
            source_id: None,
            source_revision: None,
            source_latest_revision: None,
            source_status: None,
            source_warning: None,
            git_ref: None,
            subpath: None,
            plugin_name: None,
            commit: None,
            provider: None,
            locator: None,
            provenance: None,
            target_paths: rule_target_paths(&rule.slug),
            provenance_snapshot: None,
        };
        if let RuleSource::Source {
            source,
            revision,
            content_hash: entry_hash,
            ..
        } = &rule.source
        {
            package.source_id = Some(source.clone());
            package.source_revision = Some(revision.clone());
            if let Some(descriptor) = source_descriptor_for_id(&manifest, source) {
                if let Some(entry) = registry
                    .as_ref()
                    .and_then(|registry| registry.find(&descriptor))
                {
                    package.source_latest_revision = Some(entry.latest.revision.clone());
                    package.source_status = Some(entry.latest.status.as_str().to_string());
                    package.source_warning = entry.latest.warning.clone();
                }
                match &descriptor {
                    SourceDescriptor::Git {
                        git_ref, subpath, ..
                    } => {
                        package.git_ref = git_ref.clone();
                        package.subpath = subpath.clone();
                        package.commit = Some(revision.clone());
                        package.source_kind = "git".to_string();
                        package.source_path = final_descriptor_url(&descriptor);
                        package.provenance = Some(serde_json::json!({
                            "kind": "git",
                            "source_id": descriptor.identity(),
                            "url": final_descriptor_url(&descriptor),
                            "git_ref": git_ref,
                            "subpath": subpath,
                            "revision": revision,
                            "content_hash": entry_hash,
                        }));
                    }
                    SourceDescriptor::Provider { provider, locator } => {
                        package.provider = Some(provider.clone());
                        package.locator = Some(locator.clone());
                        package.source_kind = "provider".to_string();
                        package.source_path = Some(format!("{provider}:{locator}"));
                    }
                    SourceDescriptor::Plugin {
                        url,
                        path,
                        git_ref,
                        subpath,
                        ..
                    } => {
                        package.source_kind = "plugin".to_string();
                        package.source_path = url.clone().or_else(|| path.clone());
                        package.git_ref = git_ref.clone();
                        package.subpath = subpath.clone();
                        package.plugin_name =
                            crate::source::latest_snapshot_plugin_metadata(paths, &descriptor)
                                .and_then(|(name, _)| name);
                        package.commit = Some(revision.clone());
                        package.provenance = Some(serde_json::json!({
                            "kind": "plugin",
                            "source_id": descriptor.identity(),
                            "url": url,
                            "path": path,
                            "git_ref": git_ref,
                            "subpath": subpath,
                            "revision": revision,
                            "content_hash": entry_hash,
                        }));
                    }
                }
            }
        }
        packages.push(package);
    }

    for subagent in &manifest.subagents {
        let (source_kind, source_path, content_hash) =
            crate::subagents::describe_subagent_source(&subagent.source);
        let mut package = PackageJson {
            content_type: "subagent".to_string(),
            name: subagent.name.clone(),
            description: subagent.description.clone(),
            lifecycle: subagent.source.lifecycle().as_str().to_string(),
            source_kind,
            source_path,
            content_hash,
            source_id: None,
            source_revision: None,
            source_latest_revision: None,
            source_status: None,
            source_warning: None,
            git_ref: None,
            subpath: None,
            plugin_name: None,
            commit: None,
            provider: None,
            locator: None,
            provenance: Some(subagent_provenance_json(&subagent.source)),
            target_paths: subagent_target_paths(&subagent.name, AgentTarget::all()),
            provenance_snapshot: None,
        };
        if let SubagentSource::Source {
            source, revision, ..
        } = &subagent.source
        {
            package.source_id = Some(source.clone());
            package.source_revision = Some(revision.clone());
            if let Some(descriptor) = source_descriptor_for_id(&manifest, source) {
                if let Some(entry) = registry
                    .as_ref()
                    .and_then(|registry| registry.find(&descriptor))
                {
                    package.source_latest_revision = Some(entry.latest.revision.clone());
                    package.source_status = Some(entry.latest.status.as_str().to_string());
                    package.source_warning = entry.latest.warning.clone();
                }
                match &descriptor {
                    SourceDescriptor::Git {
                        git_ref, subpath, ..
                    } => {
                        package.git_ref = git_ref.clone();
                        package.subpath = subpath.clone();
                        package.commit = Some(revision.clone());
                        package.source_kind = "git".to_string();
                        package.source_path = final_descriptor_url(&descriptor);
                        package.provenance = Some(serde_json::json!({
                            "kind": "git",
                            "source_id": descriptor.identity(),
                            "url": final_descriptor_url(&descriptor),
                            "git_ref": git_ref,
                            "subpath": subpath,
                            "revision": revision,
                        }));
                    }
                    SourceDescriptor::Provider { provider, locator } => {
                        package.provider = Some(provider.clone());
                        package.locator = Some(locator.clone());
                        package.source_kind = "provider".to_string();
                        package.source_path = Some(format!("{provider}:{locator}"));
                    }
                    SourceDescriptor::Plugin {
                        url,
                        path,
                        git_ref,
                        subpath,
                        ..
                    } => {
                        package.source_kind = "plugin".to_string();
                        package.source_path = url.clone().or_else(|| path.clone());
                        package.git_ref = git_ref.clone();
                        package.subpath = subpath.clone();
                        package.plugin_name =
                            crate::source::latest_snapshot_plugin_metadata(paths, &descriptor)
                                .and_then(|(name, _)| name);
                        package.commit = Some(revision.clone());
                        package.provenance = Some(serde_json::json!({
                            "kind": "plugin",
                            "source_id": descriptor.identity(),
                            "url": url,
                            "path": path,
                            "git_ref": git_ref,
                            "subpath": subpath,
                            "revision": revision,
                        }));
                    }
                }
            }
        }
        packages.push(package);
    }

    if ui.is_json() {
        ui.emit_json(&serde_json::to_string_pretty(&packages)?);
        return Ok(());
    }

    if packages.is_empty() {
        ui.println(&format!(
            "No skills, rules, or subagents installed in '{reality_name}'."
        ));
        return Ok(());
    }

    for pkg in packages {
        let desc = pkg.description.clone().unwrap_or_default();
        let kind_label = match pkg.content_type.as_str() {
            "subagent" => format!("subagent:{}", pkg.source_kind),
            "rule" => format!("rule:{}", pkg.source_kind),
            _ => match pkg.source_kind.as_str() {
                "editable" => "editable".to_string(),
                "manual" => "manual".to_string(),
                "git" => match &pkg.commit {
                    Some(sha) => format!("git@{}", short_sha(sha)),
                    None => "git".to_string(),
                },
                "provider" => match &pkg.provider {
                    Some(provider) => format!("provider:{provider}"),
                    None => "provider".to_string(),
                },
                "plugin" => match &pkg.commit {
                    Some(sha) => format!(
                        "plugin{}@{}",
                        pkg.plugin_name
                            .as_deref()
                            .map(|name| format!(":{name}"))
                            .unwrap_or_default(),
                        short_content_hash(sha)
                    ),
                    None => "plugin".to_string(),
                },
                other => other.to_string(),
            },
        };
        if desc.is_empty() {
            ui.println(&format!("{}  [{}]", pkg.name, kind_label));
        } else {
            ui.println(&format!("{}  [{}]  {}", pkg.name, kind_label, desc));
        }
        if let Some(source_id) = &pkg.source_id {
            let revision = pkg
                .source_revision
                .as_deref()
                .map(short_hash)
                .unwrap_or("(none)");
            ui.println(&format!("  source: {source_id} @ {revision}"));
        } else if let Some(path) = &pkg.source_path {
            match &pkg.content_hash {
                Some(hash) => ui.println(&format!("  source: {path} ({hash})")),
                None => ui.println(&format!("  source: {path}")),
            }
        }
        if let Some(provenance) = &pkg.provenance_snapshot {
            print_provider_provenance(ui, provenance);
        }
        if let Some(warning) = &pkg.source_warning {
            ui.println(&format!("  warning: {warning}"));
        }
        if !pkg.target_paths.is_empty() {
            ui.println(&format!("  targets: {}", pkg.target_paths.join(", ")));
        }
    }
    Ok(())
}

fn describe_rule_source(source: &RuleSource) -> (String, Option<String>, Option<String>) {
    match source {
        RuleSource::Manual {
            origin,
            content_hash,
        } => (
            "manual".to_string(),
            Some(origin.display().to_string()),
            content_hash.clone(),
        ),
        RuleSource::Editable { path } => (
            "editable".to_string(),
            Some(path.display().to_string()),
            None,
        ),
        RuleSource::Source {
            source,
            content_hash,
            ..
        } => (
            "source".to_string(),
            Some(source.clone()),
            Some(content_hash.clone()),
        ),
    }
}

fn subagent_provenance_json(source: &SubagentSource) -> serde_json::Value {
    match source {
        SubagentSource::Manual {
            origin,
            content_hash,
        } => serde_json::json!({
            "kind": "manual",
            "origin": origin.display().to_string(),
            "content_hash": content_hash,
        }),
        SubagentSource::Editable { path } => serde_json::json!({
            "kind": "editable",
            "path": path.display().to_string(),
        }),
        SubagentSource::Source {
            source,
            revision,
            content_hash,
            ..
        } => serde_json::json!({
            "kind": "source",
            "source": source,
            "revision": revision,
            "content_hash": content_hash,
        }),
    }
}

fn cmd_uninstall<U: Ui>(
    paths: &XdgPaths,
    ui: &U,
    skill_name: &str,
    target: RealityTarget,
) -> Result<()> {
    let started = Instant::now();
    let cwd = env::current_dir().context("failed to determine current directory")?;
    let reality_name = resolve_target_reality(paths, &cwd, &target)?;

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

fn short_content_hash(hash: &str) -> String {
    match hash.strip_prefix("sha256:") {
        Some(hex) => format!("sha256:{}", short_hash(hex)),
        None => short_hash(hash).to_string(),
    }
}

fn short_update_revision(value: &str) -> String {
    if value.starts_with("sha256:") {
        short_content_hash(value)
    } else {
        short_sha(value).to_string()
    }
}

fn describe_skill_source(source: &SkillSource) -> (String, Option<String>, Option<String>) {
    match source {
        SkillSource::Manual {
            origin,
            content_hash,
        } => (
            "manual".to_string(),
            Some(origin.display().to_string()),
            content_hash.clone(),
        ),
        SkillSource::Editable { path } => (
            "editable".to_string(),
            Some(path.display().to_string()),
            None,
        ),
        SkillSource::Source {
            source,
            content_hash,
            ..
        } => (
            "source".to_string(),
            Some(source.clone()),
            Some(content_hash.clone()),
        ),
    }
}
