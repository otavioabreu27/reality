mod common;

use std::fs;

use common::{
    assert_contains_all, assert_forbidden_terms_absent, assert_in_order,
    assert_landing_script_clean, assert_local_asset_exists, assert_reduced_motion_disables,
    attribute_values, between, demo_slice, demo_workspaces, hex_colors, job_block, job_permissions,
    read_at_root, read_site, reduced_motion_block, site_dir, top_level_permissions, trigger_block,
    AGENT_TARGETS, CANONICAL_INSTALL_COMMAND, DEMO_MOTION_SCOPE_MARKERS,
    DEMO_REDUCED_MOTION_SELECTORS, DEMO_SECTION_OPEN, DEMO_SHIFT_REDUCED_MOTION_SELECTORS,
    DEMO_STATUS_ID, FEATURES_OPEN, GLOBAL_SCOPE_OFF_COMMAND, GLOBAL_SCOPE_RESTORE_COMMAND,
    GLOBAL_SCOPE_STATUS_COMMAND, LANDING_ALLOWED_HEX_COLORS, LANDING_DEMO_SCRIPT,
    LANDING_MOTION_SCRIPT, LEGACY_MANIFEST_IMPORT_PHRASES, LEGACY_OR_UNSUPPORTED_TERMS,
    MANIFEST_ALIAS_FLAG, MANIFEST_CREATE_DISCOVERY_COMMAND, MANIFEST_CREATE_FROM_FILE_COMMAND_HTML,
    MANIFEST_EXPORT_WORK_COMMAND, MANIFEST_REPLACE_COMMAND, MANIFEST_REPLACE_SHIFT_COMMAND,
    MANIFEST_SHIFT_COMMAND, MAX_LANDING_SCRIPT_BYTES, OBSOLETE_DOC_TERMS, PAGES_WORKFLOW,
    PLANNED_REPO_URL, PLUGIN_LIST_COMMAND, PLUGIN_LOCAL_COMMAND, PLUGIN_PSTACK_COMMAND,
    PLUGIN_REMOVE_COMMAND, PLUGIN_UPDATE_COMMAND, PSTACK_MODELS_RULE_COMMAND, QUICKSTART_COMMANDS,
    REMOVED_GLOBAL_COMMANDS, SKILLMD_API_BASE, SKILLMD_API_BASE_ENV, SKILLMD_INSTALL_COMMAND,
    SKILLMD_PROVIDER_ID, SKILL_PROVIDER_TERM, SUBAGENT_ADD_COMMAND, SUBAGENT_LIST_COMMAND,
    SUBAGENT_REMOVE_COMMAND,
};

#[test]
fn landing_page_is_self_contained_with_canonical_install_command() {
    let html = read_site("index.html");
    assert!(
        html.contains(CANONICAL_INSTALL_COMMAND),
        "site/index.html must present the canonical install command"
    );
    assert!(
        html.contains("id=\"install-command\""),
        "the install command should have a stable target for the copy button"
    );

    let mut local_refs = attribute_values(&html, "href");
    local_refs.extend(attribute_values(&html, "src"));
    assert!(
        local_refs.iter().any(|value| value.starts_with("assets/")),
        "the page should load local CSS/JS assets"
    );
    for reference in &local_refs {
        assert_local_asset_exists(&site_dir(), "site/index.html", reference);
    }

    let css_dir = site_dir().join("assets");
    let css = read_site("assets/styles.css");
    let mut rest = css.as_str();
    while let Some(start) = rest.find("url(") {
        let after = &rest[start + 4..];
        if let Some(end) = after.find(')') {
            assert_local_asset_exists(&css_dir, "site/assets/styles.css", &after[..end]);
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
}

#[test]
fn landing_page_uses_reality_vocabulary_and_real_commands() {
    let html = read_site("index.html");
    let mut forbidden: Vec<&str> = LEGACY_OR_UNSUPPORTED_TERMS.to_vec();
    forbidden.extend([
        "gatekeeper",
        "notarized",
        "rlt use",
        "--env",
        "{env}",
        "env.toml",
        "brew install",
        "homebrew",
    ]);
    forbidden.extend(REMOVED_GLOBAL_COMMANDS);
    forbidden.extend(OBSOLETE_DOC_TERMS);
    assert_forbidden_terms_absent("site/index.html", &html, &forbidden);

    for required in [
        "Every project,<br>its own Reality.",
        "Reality (<code>rlt</code>) is a command-line tool for AI coding agent Skills, Rules, and Subagents.",
        "Reality",
        "Reality Shift",
        "Workspace",
        "Skill",
        "Rule",
        "Subagent",
        "Projection",
        "Adoption",
        "Current Reality",
        "Global Scope",
        "AGENTS.override.md",
        "release-checklist.md",
        "writing-voice.md",
        QUICKSTART_COMMANDS[0],
        QUICKSTART_COMMANDS[1],
        QUICKSTART_COMMANDS[2],
        "rlt shift work --global",
        GLOBAL_SCOPE_STATUS_COMMAND,
        GLOBAL_SCOPE_OFF_COMMAND,
        GLOBAL_SCOPE_RESTORE_COMMAND,
        "--reality",
        "--global",
        "MIT OR Apache-2.0",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        PLANNED_REPO_URL,
        "href=\"#features\"",
        "href=\"#quickstart\"",
        "id=\"features\"",
        "id=\"quickstart\"",
        "class=\"site-footer\"",
    ] {
        assert!(
            html.contains(required),
            "site/index.html must contain '{required}'"
        );
    }
    assert_in_order(
        "site/index.html",
        &html,
        &[
            QUICKSTART_COMMANDS[0],
            QUICKSTART_COMMANDS[1],
            QUICKSTART_COMMANDS[2],
        ],
    );
}

#[test]
fn landing_page_has_semantic_accessible_copy_feedback_and_reduced_motion() {
    let html = read_site("index.html");
    let styles = read_site("assets/styles.css");
    for required in [
        "<html lang=\"en\">",
        "<header",
        "<main",
        "<footer",
        "<h1",
        "aria-live=\"polite\"",
        "role=\"status\"",
        "data-copy-target=\"install-command\"",
        "data-copy-text=\"curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh\"",
        "id=\"copy-status\"",
        "type=\"button\"",
        "skip-link",
    ] {
        assert!(
            html.contains(required),
            "landing page markup must contain '{required}'"
        );
    }
    assert_contains_all(
        "site/assets/styles.css",
        &styles,
        &[
            "--paper: #f7f8fa",
            "--accent: #1a46ff",
            "--ink: #0b0d12",
            "--terminal: #0b0f16",
            "\"Archivo\"",
            "\"IBM Plex Mono\"",
            ":focus-visible",
            "prefers-reduced-motion",
        ],
    );
    assert!(
        !styles.contains("prefers-color-scheme: dark"),
        "the landing must stay light and must not add dark mode"
    );
    assert_eq!(
        html.matches("<h1").count(),
        1,
        "the landing page should have exactly one h1"
    );
    assert_eq!(
        html.matches("<main").count(),
        1,
        "the landing page must keep a single main landmark"
    );

    let js = read_site("assets/site.js");
    assert!(
        js.contains("navigator.clipboard") && js.contains("writeText"),
        "site.js should implement clipboard copying"
    );
    assert!(
        js.contains("CustomEvent(\"reality:copy\"") && js.contains("bubbles: true"),
        "site.js should announce copy clicks so the landing background can react"
    );
}

#[test]
fn pages_workflow_deploys_static_site_with_minimal_permissions() {
    let workflow = read_at_root(PAGES_WORKFLOW);
    let trigger = trigger_block(&workflow);
    for required in ["push:", "workflow_dispatch", "main"] {
        assert!(
            trigger.contains(required),
            "pages workflow trigger must contain '{required}': {trigger}"
        );
    }
    assert_eq!(
        top_level_permissions(&workflow)
            .get("contents")
            .map(String::as_str),
        Some("read"),
        "pages workflow should keep contents read-only at the top level"
    );

    let build = job_block(&workflow, "build").expect("pages workflow should have a build job");
    let build_permissions = job_permissions(build);
    assert_eq!(
        build_permissions.get("contents").map(String::as_str),
        Some("read"),
        "the build job must keep contents: read for checkout: {build}"
    );
    assert_eq!(
        build_permissions.get("pages").map(String::as_str),
        Some("write"),
        "the build job must have pages: write for actions/configure-pages and artifact upload: {build}"
    );
    assert_eq!(
        build_permissions.get("id-token").map(String::as_str),
        Some("write"),
        "the build job should follow the GitHub Pages starter permissions: {build}"
    );
    assert!(
        build.contains("actions/configure-pages"),
        "the build job should configure GitHub Pages"
    );
    assert!(
        build.contains("actions/upload-pages-artifact") && build.contains("path: site"),
        "the build job should upload the static site directory"
    );

    let deploy = job_block(&workflow, "deploy").expect("pages workflow should have a deploy job");
    let deploy_permissions = job_permissions(deploy);
    assert_eq!(
        deploy_permissions.get("pages").map(String::as_str),
        Some("write"),
        "the deploy job needs pages: write"
    );
    assert_eq!(
        deploy_permissions.get("id-token").map(String::as_str),
        Some("write"),
        "the deploy job needs id-token: write"
    );
    assert!(
        deploy.contains("actions/deploy-pages") && deploy.contains("needs:"),
        "the deploy job should deploy after the build job"
    );
    assert!(
        !workflow.contains("secrets."),
        "pages workflow must not reference repository secrets"
    );
    assert!(
        !workflow.contains("enablement: true"),
        "pages workflow must not activate GitHub Pages"
    );

    let installer = site_dir().join("install.sh");
    assert!(
        installer.is_file(),
        "site/install.sh must be deployed with the site"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&installer)
            .expect("installer metadata")
            .permissions()
            .mode();
        assert!(mode & 0o111 != 0, "site/install.sh must remain executable");
    }
}

#[test]
fn getting_started_guide_is_hosted_linked_and_self_contained() {
    let html = read_site("getting-started/index.html");
    assert!(
        html.contains(CANONICAL_INSTALL_COMMAND),
        "site/getting-started/index.html must present the canonical install command"
    );
    assert!(
        html.contains("../assets/styles.css") && html.contains("../assets/docs.css"),
        "the guide should reuse the shared styles and load its docs stylesheet"
    );

    let mut local_refs = attribute_values(&html, "href");
    local_refs.extend(attribute_values(&html, "src"));
    let base = site_dir().join("getting-started");
    for reference in &local_refs {
        assert_local_asset_exists(&base, "site/getting-started/index.html", reference);
    }

    let landing = read_site("index.html");
    assert!(
        landing.contains("getting-started/"),
        "the landing page must link to the getting-started guide"
    );

    let readme = read_at_root("README.md");
    assert!(
        readme.contains("https://otavioabreu27.github.io/reality/getting-started/"),
        "README.md must link to the hosted getting-started guide"
    );
}

#[test]
fn getting_started_guide_covers_cross_vendor_content_and_anchors() {
    let html = read_site("getting-started/index.html");
    let mut forbidden: Vec<&str> = LEGACY_OR_UNSUPPORTED_TERMS.to_vec();
    forbidden.extend([
        "rlt use",
        "--env",
        "{env}",
        "env.toml",
        "brew install",
        "homebrew",
    ]);
    forbidden.extend(REMOVED_GLOBAL_COMMANDS);
    forbidden.extend(LEGACY_MANIFEST_IMPORT_PHRASES);
    forbidden.extend(OBSOLETE_DOC_TERMS);
    assert_forbidden_terms_absent("site/getting-started/index.html", &html, &forbidden);
    for legacy_name in [
        "rlt-&lt;slug&gt;.md",
        "rlt-release-checklist",
        "rlt-writing-voice",
        "rlt-pstack-models",
    ] {
        assert!(
            !html.contains(legacy_name),
            "the getting-started guide must not keep legacy prefixed Rule filename '{legacy_name}'"
        );
    }
    assert!(
        !html.contains("--reality work"),
        "the getting-started guide should omit --reality from normal examples once shifted"
    );

    for required in [
        "Reality",
        "Reality Manifest",
        "Reality Shift",
        "Workspace",
        "Skill",
        "Skill Store",
        "Editable Skill",
        "Rule",
        "Subagent",
        "Source",
        "Plugin Source",
        "Manual",
        "External",
        "Projection",
        "Binding",
        "Current Reality",
        "Global Scope",
        "Agent Target",
        "rlt --version",
        "rlt create work",
        "rlt shift work",
        "rlt status",
        "rlt off",
        "rlt install ./skills/my-skill",
        "rlt install anthropics/skills@frontend-design",
        "rlt install mattpocock/skills@code-review",
        "rlt install owner/repo@skill-one,skill-two#v1.2.0",
        "rlt packages",
        "rlt update",
        "rlt update my-skill",
        "rlt uninstall my-skill",
        "rlt install --editable ./skills/my-skill",
        "rlt rule add",
        "rlt rule list",
        "rlt subagent add",
        "rlt subagent list",
        "rlt subagent remove",
        SUBAGENT_ADD_COMMAND,
        SUBAGENT_LIST_COMMAND,
        SUBAGENT_REMOVE_COMMAND,
        "frontmatter",
        "developer_instructions",
        "rlt packages --reality personal",
        "--reality",
        "--target",
        "--name",
        "--editable",
        "--global",
        "--subpath",
        "--ref",
        "--component",
        "--from",
        "--from-file",
        MANIFEST_EXPORT_WORK_COMMAND,
        MANIFEST_CREATE_DISCOVERY_COMMAND,
        MANIFEST_CREATE_FROM_FILE_COMMAND_HTML,
        MANIFEST_REPLACE_COMMAND,
        MANIFEST_SHIFT_COMMAND,
        MANIFEST_REPLACE_SHIFT_COMMAND,
        MANIFEST_ALIAS_FLAG,
        "silent alias",
        "Git repository root",
        "filesystem root",
        "created_at",
        "resolved_path",
        "already exists",
        "desired state",
        "rollback",
        "schema_version = 2",
        "[[sources]]",
        "[[skills]]",
        "[[rules]]",
        "[[subagents]]",
        "kind = \"manual\"",
        "kind = \"editable\"",
        "kind = \"source\"",
        "kind = \"git\"",
        "kind = \"provider\"",
        "kind = \"plugin\"",
        "origin",
        "path",
        "content",
        "source = \"",
        "git_ref",
        "subpath",
        "components",
        "provider = \"skillmd\"",
        "locator = \"owner/name\"",
        ".agents/skills/&lt;name&gt;/",
        ".agents/rules/&lt;slug&gt;.md",
        ".agents/agents/&lt;name&gt;.md",
        ".claude/skills/&lt;name&gt;/",
        ".claude/rules/&lt;slug&gt;.md",
        ".claude/agents/&lt;name&gt;.md",
        ".codex/agents/&lt;name&gt;.toml",
        ".gemini/agents/&lt;name&gt;.md",
        ".deepseek/agents/&lt;name&gt;.md",
        ".cursor/agents/&lt;name&gt;.md",
        "AGENTS.override.md",
        "shared-path deduplication",
        ".git/info/exclude",
        "&lt;slug&gt;.md",
        "non-destructive",
        "collision",
        "vendor-specific",
        "normalized",
        "dropped",
        "Workspace-only",
        "SKILL.md",
        SKILL_PROVIDER_TERM,
        SKILLMD_PROVIDER_ID,
        SKILLMD_INSTALL_COMMAND,
        "verified",
        "license",
        "audit",
        "security flags",
        "dependencies",
        "closed",
        "telemetry",
        "read-only",
        "GET",
        "unversioned",
        SKILLMD_API_BASE,
        SKILLMD_API_BASE_ENV,
        "no separate trust prompt",
        "200 files",
        "20 MB",
        "traversal",
        "symlink",
        "binary",
        "ordinary binary assets",
        "preserved without network access",
        "up to date",
        "description override",
        "renaming",
        "garbage collection",
        "immutable snapshot",
        "shared latest",
        "registry",
        "$XDG_DATA_HOME/reality/sources/registry.json",
        "$XDG_DATA_HOME/reality/store",
        "offline",
        "cached snapshot",
        "no cached snapshot",
        "offline-fallback",
        "atomic",
        "reconciles",
        "provenance",
        "revision",
        "snapshot_hash",
        "lifecycle",
        "rlt plugin add",
        "rlt plugin list",
        "rlt plugin remove",
        "rlt plugin update",
        PLUGIN_PSTACK_COMMAND,
        PLUGIN_LOCAL_COMMAND,
        PLUGIN_LIST_COMMAND,
        PLUGIN_UPDATE_COMMAND,
        PLUGIN_REMOVE_COMMAND,
        PSTACK_MODELS_RULE_COMMAND,
        "plugin.json",
        ".cursor-plugin/plugin.json",
        ".claude-plugin/plugin.json",
        "skills/",
        "agents/",
        "rules/",
        "pstack",
        "60 Skills",
        "poteto-agent",
        "comment-sicko",
        "pstack-models.md",
        "pstack-target-adapters.md",
        "marketplace",
        "uninstall",
        "refresh",
        "rlt shift work --global",
        "rlt install ./skills/my-skill --global",
        "rlt update --global",
        "rlt packages --global",
        "rlt rule list --global",
        "rlt subagent list --global",
        "rlt plugin list --global",
        GLOBAL_SCOPE_STATUS_COMMAND,
        GLOBAL_SCOPE_OFF_COMMAND,
        GLOBAL_SCOPE_RESTORE_COMMAND,
        "Auto-Update",
        "24 hours",
        "RLT_NO_AUTO_UPDATE=1",
        "auto_update = false",
        "$XDG_CONFIG_HOME/reality/config.toml",
        "~/.config/reality/config.toml",
        "RLT_AUTO_UPDATE_FORCE=1",
        "RLT_RELEASE_BASE_URL",
        "https://github.com/otavioabreu27/reality",
        "SHA-256",
        "tar -xJf",
        "with xz support",
        "regular executable file",
        "no checksum token",
        "no shell is required at runtime",
        "signatures",
        "update-check.json",
        ".sha256",
        "sha256.sum",
        "re-executes",
        "atomic",
        "best-effort",
        "silent",
        "interactive",
        "CI",
        "--quiet",
        "--json",
        "debug builds",
        "Linux x86_64/aarch64",
        "macOS arm64/x86_64",
        "v0.3.0",
        "v0.2.0",
        "v0.1.0",
        "no authentication",
    ] {
        assert!(
            html.contains(required),
            "site/getting-started/index.html must contain '{required}'"
        );
    }
    for target in AGENT_TARGETS {
        assert!(
            html.contains(target),
            "getting-started should document Agent Target '{target}'"
        );
    }
    assert_in_order(
        "site/getting-started/index.html",
        &html,
        &[
            "rlt create work",
            "rlt shift work",
            "rlt install ./skills/my-skill",
        ],
    );
    assert_in_order(
        "site/getting-started/index.html",
        &html,
        &[
            MANIFEST_EXPORT_WORK_COMMAND,
            MANIFEST_CREATE_DISCOVERY_COMMAND,
            MANIFEST_CREATE_FROM_FILE_COMMAND_HTML,
            MANIFEST_REPLACE_COMMAND,
            MANIFEST_SHIFT_COMMAND,
            MANIFEST_REPLACE_SHIFT_COMMAND,
        ],
    );
    assert_in_order(
        "site/getting-started/index.html",
        &html,
        &[
            "schema_version = 2",
            "[[sources]]",
            "kind = \"provider\"",
            "provider = \"skillmd\"",
            "locator = \"owner/name\"",
            "kind = \"plugin\"",
            "subpath = \"pstack\"",
            "[[skills]]",
            "kind = \"manual\"",
            "origin = \"skills/manual-skill\"",
            "kind = \"editable\"",
            "path = \"skills/editable-skill\"",
            "kind = \"source\"",
            "source = \"skillmd-src\"",
            "[[rules]]",
            "kind = \"manual\"",
            "content =",
            "[[subagents]]",
        ],
    );
    assert_in_order(
        "site/getting-started/index.html",
        &html,
        &[
            PLUGIN_PSTACK_COMMAND,
            PSTACK_MODELS_RULE_COMMAND,
            "pstack-models.md",
            "pstack-target-adapters.md",
        ],
    );

    let anchors = [
        "install",
        "create-reality",
        "shift",
        "targets",
        "install-skills",
        "skill-provider",
        "subagents",
        "plugins",
        "sources",
        "update-remove",
        "auto-update",
        "editable",
        "manifest",
        "global-scope",
        "next-steps",
    ];
    for anchor in anchors {
        assert!(
            html.contains(&format!("href=\"#{anchor}\"")),
            "the guide TOC should link to '#{anchor}'"
        );
        assert!(
            html.contains(&format!("id=\"{anchor}\"")),
            "the guide should define section id '{anchor}'"
        );
    }
    let toc_order: Vec<String> = anchors
        .iter()
        .map(|anchor| format!("href=\"#{anchor}\""))
        .collect();
    assert_in_order(
        "site/getting-started/index.html",
        &html,
        &toc_order.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let section_order: Vec<String> = anchors
        .iter()
        .map(|anchor| format!("id=\"{anchor}\""))
        .collect();
    assert_in_order(
        "site/getting-started/index.html",
        &html,
        &section_order.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    assert!(
        !html
            .contains("copies the local store copy and provenance without contacting the provider"),
        "getting-started must not claim source cloning copies the local store offline"
    );
}

#[test]
fn getting_started_guide_is_accessible_and_copy_controls_target_unique_ids() {
    let html = read_site("getting-started/index.html");
    for required in [
        "<html lang=\"en\">",
        "<header",
        "<main",
        "<footer",
        "<h1",
        "skip-link",
        "aria-live=\"polite\"",
        "role=\"status\"",
        "type=\"button\"",
        "data-copy-target=",
    ] {
        assert!(
            html.contains(required),
            "the getting-started guide must contain '{required}'"
        );
    }
    assert_eq!(
        html.matches("<h1").count(),
        1,
        "the getting-started guide should have exactly one h1"
    );

    let targets = attribute_values(&html, "data-copy-target");
    assert!(
        targets.len() >= 10,
        "the guide should provide copy controls for its commands"
    );
    let mut seen = std::collections::HashSet::new();
    for target in targets {
        assert!(
            seen.insert(target),
            "duplicate data-copy-target value '{target}'"
        );
        assert!(
            html.contains(&format!("id=\"{target}\"")),
            "copy button targets missing element id '{target}'"
        );
    }
    assert!(
        html.contains("id=\"copy-status\""),
        "the guide must include the shared copy status live region"
    );

    let styles = read_site("assets/styles.css");
    let docs_styles = read_site("assets/docs.css");
    assert!(
        styles.contains("prefers-reduced-motion") && styles.contains(":focus-visible"),
        "shared site styles must keep reduced-motion and focus styles"
    );
    assert!(
        docs_styles.contains(".docs-toc") && docs_styles.contains("@media"),
        "docs styles should include the guide layout and responsive rules"
    );
    let js = read_site("assets/site.js");
    assert!(
        js.contains("navigator.clipboard") && js.contains("writeText"),
        "site.js should implement clipboard copying"
    );
}

#[test]
fn landing_loads_local_landing_scripts_with_defer_and_guide_stays_calm() {
    let landing = read_site("index.html");
    let guide = read_site("getting-started/index.html");

    let site_script = "<script src=\"assets/site.js\" defer></script>";
    let motion_script = "<script src=\"assets/landing-motion.js\" defer></script>";
    let demo_script = "<script src=\"assets/landing-demo.js\" defer></script>";
    assert_contains_all(
        "site/index.html",
        &landing,
        &[site_script, motion_script, demo_script],
    );
    assert_in_order(
        "site/index.html",
        &landing,
        &[site_script, motion_script, demo_script],
    );
    assert!(
        !landing.contains("<script src=\"http") && !landing.contains("<script src=\"//"),
        "site/index.html must not load external scripts"
    );
    assert!(
        !landing.to_lowercase().contains("<video"),
        "site/index.html must not embed video"
    );

    for script in [LANDING_MOTION_SCRIPT, LANDING_DEMO_SCRIPT] {
        let script_path = site_dir().join(script);
        assert!(
            script_path.is_file(),
            "the landing-only script must exist at {}",
            script_path.display()
        );
    }

    assert!(
        guide.contains("<script src=\"../assets/site.js\" defer></script>"),
        "the getting-started guide must keep loading site.js"
    );
    for forbidden in [
        "landing-motion.js",
        "landing-demo.js",
        "<canvas",
        "data-hero-field",
        "data-shift-field",
        "hero-field",
        "data-reveal",
        "motion-enhanced",
        "data-shift-demo",
        "data-shift-control",
        "data-projection",
        "data-current-reality",
        "data-reality-name",
        "data-agent-sees",
        "data-agent-chips",
        "data-workspace-projections",
        "data-demo-terminal",
        "data-demo-log",
        "data-demo-status",
        "reality-shift",
        "demo-terminal",
        "agent-chip",
        "agent-sees",
        "benefit-strip",
        "isolation-cue",
        "Acme Web",
        "Side Project",
        "icon-briefcase",
        "icon-moon",
        "class=\"landing\"",
    ] {
        assert!(
            !guide.contains(forbidden),
            "site/getting-started/index.html must not include landing markup or script '{forbidden}'"
        );
    }
}

#[test]
fn hero_shift_field_is_decorative_hero_scoped_and_has_css_fallback() {
    let landing = read_site("index.html");
    let styles = read_site("assets/styles.css");

    assert_eq!(
        landing.matches("<canvas").count(),
        1,
        "the landing page should have exactly one decorative canvas"
    );
    assert_contains_all(
        "site/index.html",
        &landing,
        &[
            "<section class=\"hero\"",
            "class=\"hero-field\" data-hero-field aria-hidden=\"true\"",
            "<canvas class=\"hero-field__canvas\" data-shift-field aria-hidden=\"true\"></canvas>",
            "class=\"hero-field__fallback\" aria-hidden=\"true\"",
            "class=\"container hero-inner\"",
        ],
    );
    assert_in_order(
        "site/index.html",
        &landing,
        &[
            "<section class=\"hero\"",
            "data-hero-field",
            "data-shift-field",
            "hero-title",
            "data-copy-target=\"install-command\"",
            "id=\"features\"",
        ],
    );

    assert_contains_all(
        "site/assets/styles.css",
        &styles,
        &[
            ".landing .hero-field {",
            ".landing .hero-field::before {",
            ".landing .hero-field.is-copy-pulse::before {",
            "@keyframes field-copy-pulse",
            ".landing .hero-field::after {",
            ".landing .hero-field__canvas {",
            ".landing .hero-field__fallback {",
            ".landing .hero-field.is-live .hero-field__fallback {",
            ".landing .hero-field.is-copy-pulse .hero-field__fallback {",
            "@keyframes fallback-copy-pulse",
            "linear-gradient",
            "var(--paper)",
            "radial-gradient",
        ],
    );
    let hero_field_rule = between(&styles, ".landing .hero-field {", "}");
    assert!(
        hero_field_rule.contains("pointer-events: none")
            && hero_field_rule.contains("position: absolute")
            && hero_field_rule.contains("inset: 0")
            && hero_field_rule.contains("z-index: 0")
            && hero_field_rule.contains("overflow: hidden"),
        "the hero field layer must sit behind hero content without intercepting pointers: {hero_field_rule}"
    );
    let canvas_rule = between(&styles, ".landing .hero-field__canvas {", "}");
    assert!(
        canvas_rule.contains("pointer-events: none"),
        "the canvas itself must be pointer-events: none: {canvas_rule}"
    );
    let fade_rule = between(&styles, ".landing .hero-field::after {", "}");
    assert!(
        fade_rule.contains("linear-gradient") && fade_rule.contains("var(--paper)"),
        "the hero field must fade into the paper background at its lower edge: {fade_rule}"
    );
    let fallback_rule = between(&styles, ".landing .hero-field__fallback {", "}");
    assert!(
        fallback_rule.contains("radial-gradient"),
        "the CSS fallback must provide ambient brand orbs when canvas is unavailable: {fallback_rule}"
    );
}

#[test]
fn landing_only_motion_styles_are_scoped_to_the_landing_body_class() {
    let landing = read_site("index.html");
    let guide = read_site("getting-started/index.html");
    let styles = read_site("assets/styles.css");

    assert!(
        landing.contains("<body id=\"top\" class=\"landing\">"),
        "site/index.html must opt into landing-only motion with a landing body class"
    );
    assert!(
        guide.contains("<body id=\"top\">") && !guide.contains("class=\"landing\""),
        "site/getting-started/index.html must not opt into landing-only motion"
    );

    let landing_only_markers = [
        ".hero-field",
        ".shift-mark__ghost",
        ".terminal-caret",
        ".section--demo",
        ".demo-head",
        ".shift-demo",
        ".workspace-",
        ".shift-controls",
        ".shift-legend",
        ".shift-options",
        ".shift-option",
        ".reality-workspace",
        ".reality-chip",
        ".agent-",
        ".target-",
        ".isolation-",
        ".benefit-",
        ".projection-",
        ".demo-",
        ".feature-card:hover",
        ".step:hover",
        ".wordmark:hover .logo-mark__ghost",
        ".wordmark .logo-mark__ghost",
    ];
    for line in styles.lines() {
        let trimmed = line.trim();
        if !(trimmed.ends_with('{') || trimmed.ends_with(',')) {
            continue;
        }
        if !landing_only_markers
            .iter()
            .any(|marker| trimmed.contains(marker))
        {
            continue;
        }
        assert!(
            trimmed.starts_with(".landing ") || trimmed.starts_with(".motion-enhanced .landing "),
            "landing-only selector must be scoped under .landing: {trimmed}"
        );
    }

    assert!(
        styles.contains(".motion-enhanced .landing [data-reveal]:not(.is-revealed)")
            && styles.contains(".motion-enhanced .landing [data-reveal].is-revealed"),
        "scroll reveal states must be scoped to the landing page"
    );
    assert!(
        !styles.contains(".motion-enhanced [data-reveal]"),
        "unscoped scroll reveal states would leak to other pages"
    );

    let fine_pointer = between(
        &styles,
        "@media (hover: hover) and (pointer: fine) {",
        "@media (max-width: 960px) {",
    );
    for line in fine_pointer.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('@')
            || !(trimmed.ends_with('{') || trimmed.ends_with(','))
        {
            continue;
        }
        assert!(
            trimmed.starts_with(".landing "),
            "fine-pointer motion selector must be scoped under .landing: {trimmed}"
        );
    }
    assert_contains_all(
        "site/assets/styles.css",
        &fine_pointer,
        &[
            ".landing .button--primary:hover",
            "box-shadow: 0 14px 28px rgba(26, 70, 255, 0.3);",
            ".landing .wordmark .logo-mark__ghost",
            ".landing .wordmark:hover .logo-mark__ghost",
            ".landing .feature-card:hover",
            ".landing .step:hover",
            ".landing .shift-option:not([aria-pressed=\"true\"]):hover",
        ],
    );

    let base_button_rule = between(&styles, ".button {", "}");
    assert!(
        !base_button_rule.contains("box-shadow"),
        "the shared base button transition must stay unchanged for getting-started: {base_button_rule}"
    );
    let landing_button_rule = between(&styles, ".landing .button--primary {", "}");
    assert!(
        landing_button_rule.contains("box-shadow"),
        "landing primary buttons may opt into the box-shadow hover transition: {landing_button_rule}"
    );

    let reduced_block = reduced_motion_block(&styles);
    assert!(
        !reduced_block.contains(".landing *"),
        "reduced-motion overrides must be scoped to landing elements, not applied with `.landing *`"
    );
    for preserved in [
        ".button--primary:hover",
        ".landing .hero-field__fallback",
        ".landing .shift-mark__ghost",
        ".landing .logo-mark__ghost",
        ".landing .terminal-caret",
        ".motion-enhanced .landing [data-reveal]:not(.is-revealed)",
        ".motion-enhanced .landing [data-reveal].is-revealed",
        ".landing .feature-card:hover",
        ".landing .step:hover",
        ".landing .wordmark:hover .logo-mark__ghost",
    ] {
        assert!(
            reduced_block.contains(preserved),
            "reduced-motion must preserve the existing landing rule '{preserved}'"
        );
    }
    let mut reduced_markers = vec![
        ".hero-field__fallback",
        ".shift-mark__ghost",
        ".logo-mark__ghost",
        ".terminal-caret",
        "[data-reveal]",
        ".feature-card:hover",
        ".step:hover",
        ".wordmark:hover .logo-mark__ghost",
    ];
    reduced_markers.extend(DEMO_MOTION_SCOPE_MARKERS);
    for line in reduced_block.lines() {
        let trimmed = line.trim();
        if !(trimmed.ends_with('{') || trimmed.ends_with(',')) {
            continue;
        }
        if trimmed.starts_with('@') || trimmed.starts_with('*') || trimmed == "html {" {
            continue;
        }
        if !reduced_markers
            .iter()
            .any(|marker| trimmed.contains(marker))
        {
            continue;
        }
        assert!(
            trimmed.starts_with(".landing ") || trimmed.starts_with(".motion-enhanced .landing "),
            "landing-only reduced-motion selector must be scoped under .landing: {trimmed}"
        );
    }
}

#[test]
fn motion_script_implements_field_lifecycle_gating_and_accessibility_hooks() {
    let js = read_site(LANDING_MOTION_SCRIPT);

    assert_contains_all(
        "site/assets/landing-motion.js",
        &js,
        &[
            "\"use strict\"",
            "data-hero-field",
            "data-shift-field",
            "getContext(\"2d\")",
            "devicePixelRatio",
            "MAX_DPR = 2",
            "MIN_PARTICLES = 90",
            "MAX_PARTICLES = 140",
            "PULSE_DURATION = 900",
            "requestAnimationFrame",
            "cancelAnimationFrame",
            "IntersectionObserver",
            "visibilitychange",
            "visibilityState",
            "isIntersecting",
            "prefers-reduced-motion: reduce",
            "reality:copy",
            "is-copy-pulse",
            "animationend",
            "field-copy-pulse",
            "drawPulseRings",
            "createRadialGradient",
            "clearRect",
            "matchMedia",
        ],
    );
    assert!(
        js.contains("addEventListener(\"change\"") || js.contains("addListener"),
        "the motion script should subscribe to reduced-motion media query changes"
    );
    assert!(
        !js.contains("pointermove") && !js.contains("pointerleave") && !js.contains("MAX_PARALLAX"),
        "the Shift field must not react to pointer movement"
    );
    assert!(
        js.contains("document.addEventListener(\"reality:copy\"")
            || js.contains("\"reality:copy\""),
        "the Shift field must react to the copy action event"
    );
    assert!(
        !js.contains("data-shift-demo"),
        "the motion script must not carry the interactive Reality Shift demo behavior"
    );
}

#[test]
fn landing_scripts_stay_local_small_and_timer_free() {
    let motion = read_site(LANDING_MOTION_SCRIPT);
    let demo = read_site(LANDING_DEMO_SCRIPT);
    assert_landing_script_clean("site/assets/landing-motion.js", &motion);
    assert_landing_script_clean("site/assets/landing-demo.js", &demo);
    let total = motion.len() + demo.len();
    assert!(
        total > 0 && total <= MAX_LANDING_SCRIPT_BYTES,
        "landing-only JavaScript must stay within the 25 KB budget, got {total} bytes"
    );
}

#[test]
fn reveal_hooks_microinteractions_and_reduced_motion_gating_are_present() {
    let landing = read_site("index.html");
    let styles = read_site("assets/styles.css");

    assert_eq!(
        landing.matches("data-reveal").count(),
        9,
        "demo and feature section heads, three feature cards, quickstart intro, and three steps should opt into reveals"
    );
    assert_in_order(
        "site/index.html",
        &landing,
        &[
            "id=\"features\"",
            "class=\"section-head\" data-reveal",
            "class=\"feature-card\" data-reveal",
            "class=\"feature-card\" data-reveal",
            "class=\"feature-card\" data-reveal",
            "id=\"quickstart\"",
            "class=\"quickstart-intro\" data-reveal",
            "class=\"step\" data-reveal",
            "class=\"step\" data-reveal",
            "class=\"step\" data-reveal",
        ],
    );
    assert_contains_all(
        "site/index.html",
        &landing,
        &[
            "class=\"terminal-caret\" aria-hidden=\"true\"></span>",
            "id=\"install-command\"",
            "data-copy-target=\"install-command\"",
        ],
    );

    assert_contains_all(
        "site/assets/styles.css",
        &styles,
        &[
            ".motion-enhanced .landing [data-reveal]:not(.is-revealed)",
            "translate: 0 22px",
            "@keyframes reveal-rise",
            "520ms",
            "--reveal-delay",
            ".motion-enhanced .landing [data-reveal].is-revealed",
            ".landing .terminal-caret",
            "@keyframes caret-blink",
            "animation: caret-blink",
            ".landing .shift-mark__ghost",
            "@keyframes ghost-drift",
            "animation: ghost-drift",
            "@media (hover: hover) and (pointer: fine)",
            ".landing .feature-card:hover",
            ".landing .step:hover",
            ".landing .button--primary:hover",
            "prefers-reduced-motion: reduce",
            "animation: none !important",
            "translate: none !important",
            "transform: none !important",
            "transition: none !important",
        ],
    );
    let hidden_rule = between(
        &styles,
        ".motion-enhanced .landing [data-reveal]:not(.is-revealed)",
        "}",
    );
    assert!(
        hidden_rule.contains("opacity: 0") && hidden_rule.contains("translate: 0 22px"),
        "the reveal hidden state must be scoped behind the JS motion class and translate 22px: {hidden_rule}"
    );
    assert!(
        !styles.contains("[data-reveal] {\n  opacity: 0"),
        "content must remain visible without JavaScript"
    );

    let reduced_start = styles
        .rfind("@media (prefers-reduced-motion: reduce)")
        .expect("the stylesheet must have a reduced-motion block");
    let reduced_block = &styles[reduced_start..];
    for required in [
        "animation: none !important",
        "translate: none !important",
        "transform: none !important",
        "transition: none !important",
    ] {
        assert!(
            reduced_block.contains(required),
            "the final reduced-motion block must disable motion with '{required}'"
        );
    }
}

#[test]
fn demo_section_sits_between_hero_and_features_with_benefit_led_copy() {
    let landing = read_site("index.html");
    let demo = demo_slice(&landing);

    assert_in_order(
        "site/index.html",
        &landing,
        &[
            "<section class=\"hero\"",
            DEMO_SECTION_OPEN,
            FEATURES_OPEN,
            "id=\"quickstart\"",
            "class=\"site-footer\"",
        ],
    );
    assert!(
        demo.contains("aria-labelledby=\"reality-shift-title\""),
        "the demo section must have an accessible name via its heading"
    );
    assert!(
        demo.contains("id=\"reality-shift-title\""),
        "the demo section heading must provide the section label target"
    );
    assert_eq!(
        demo.matches("<h2").count(),
        1,
        "the demo section should have exactly one h2 heading"
    );
    let head = between(
        demo,
        "class=\"section-head demo-head\" data-reveal>",
        "class=\"shift-demo\"",
    );
    for required in [
        "id=\"reality-shift-title\">Your agent sees only this project&rsquo;s Skills, Rules, and Subagents.</h2>",
        "Every Workspace has its own Reality",
        "shifting one project changes only what its agent knows",
        "No Skills, Rules, or Subagents leak in from other projects",
        "no Git changes",
        "other Workspaces stay untouched",
    ] {
        assert!(
            head.contains(required),
            "the benefit-led demo heading/subcopy must contain '{required}'"
        );
    }
    assert!(
        demo.contains("class=\"section-head demo-head\" data-reveal"),
        "the demo heading should opt into the landing reveal enhancement"
    );
    assert!(
        !demo.contains("Shift one Workspace. The other stays put."),
        "the old mechanics-first heading should be replaced by the benefit-led heading"
    );
    assert!(
        !demo.contains("Workspace A") && !demo.contains("Workspace B"),
        "the demo must replace generic Workspace A/B labels with concrete projects"
    );

    for term in [
        "Reality",
        "Reality Shift",
        "Current Reality",
        "Workspace",
        "Skill",
        "Rule",
        "Subagent",
        "Projection",
        ".agents/",
        ".claude/",
        "AGENTS.override.md",
        ".codex/agents/",
        ".gemini/agents/",
        ".deepseek/agents/",
        ".cursor/agents/",
    ] {
        assert!(
            demo.contains(term),
            "the demo section copy must use canonical vocabulary term '{term}'"
        );
    }

    let mut forbidden: Vec<&str> = LEGACY_OR_UNSUPPORTED_TERMS.to_vec();
    forbidden.extend([
        "rlt use",
        "--env",
        "{env}",
        "env.toml",
        "brew install",
        "homebrew",
    ]);
    assert_forbidden_terms_absent("the Reality Shift demo section", demo, &forbidden);

    for forbidden_markup in ["<canvas", "<img", "<iframe", "<video", "<script"] {
        assert!(
            !demo.to_lowercase().contains(forbidden_markup),
            "the demo must render real DOM text and must not embed '{forbidden_markup}'"
        );
    }
    assert!(
        !demo.contains("http://") && !demo.contains("https://"),
        "the demo must not reference external assets or URLs"
    );
}

#[test]
fn demo_workspaces_start_in_work_and_personal_with_agent_sees_panels() {
    let landing = read_site("index.html");
    let demo = demo_slice(&landing);

    assert!(
        demo.contains("<article class=\"reality-workspace\" data-workspace=\"acme\" data-reality=\"work\" aria-labelledby=\"acme-web-title\">"),
        "Acme Web must start in the work Reality"
    );
    assert!(
        demo.contains("<article class=\"reality-workspace\" data-workspace=\"side\" data-reality=\"personal\" aria-labelledby=\"side-project-title\">"),
        "Side Project must start in the personal Reality"
    );
    assert_eq!(
        demo.matches("data-workspace=").count(),
        2,
        "only the two Workspace cards should carry data-workspace; shift controls derive it from their card"
    );

    let (acme, side) = demo_workspaces(demo);

    for (name, slice, slug, title_id, reality) in [
        ("Acme Web", acme, "acme", "acme-web-title", "work"),
        (
            "Side Project",
            side,
            "side",
            "side-project-title",
            "personal",
        ),
    ] {
        assert!(
            slice.contains(&format!("id=\"{title_id}\">{name}</h3>")),
            "{name} must render its concrete name as a heading"
        );
        assert!(
            slice.contains("class=\"workspace-kind\">Workspace</span>"),
            "{name} must carry an accessible Workspace label"
        );
        assert!(
            slice.contains("data-current-reality>")
                && slice.contains(&format!("data-reality-name>{reality}</span>"))
                && slice.contains(">Current Reality</span>"),
            "{name} must render its initial Current Reality as DOM text"
        );
        assert!(
            slice.contains(&format!("reality-chip reality-chip--{reality}")),
            "{name} must render its Current Reality identity chip"
        );
        assert!(
            slice.contains(&format!(
                "<section class=\"agent-sees\" aria-labelledby=\"{slug}-agent-sees-title\">"
            )),
            "{name} must expose a prominent accessible Agent sees panel"
        );
        assert!(
            slice.contains(">Agent sees</h4>"),
            "{name} Agent sees panel must have a visible heading"
        );
        assert!(
            slice.contains("data-agent-chips") && slice.contains("data-target-badges"),
            "{name} Agent sees panel must expose chip and target hooks"
        );
        assert_eq!(
            slice.matches("class=\"target-badge\"").count(),
            6,
            "{name} must show all six built-in Agent Target directory badges once each"
        );
        for target in AGENT_TARGETS {
            let badge = format!("<li class=\"target-badge\"><code>.{target}</code></li>");
            assert!(
                slice.contains(&badge),
                "{name} must render .{target} target badge as text"
            );
        }
        assert_eq!(
            slice.matches("<details").count(),
            1,
            "{name} must keep one collapsed Projection details disclosure"
        );
        assert!(
            slice.contains("<details class=\"projection-details\">"),
            "{name} details must expose the Projection disclosure"
        );
    }

    assert_eq!(
        acme.matches("class=\"agent-chip agent-chip--skill\"")
            .count(),
        2,
        "Acme Web on work should render two Skill chips"
    );
    assert_eq!(
        acme.matches("class=\"agent-chip agent-chip--rule\"")
            .count(),
        1,
        "Acme Web on work should render one Rule chip"
    );
    assert_eq!(
        acme.matches("class=\"agent-chip agent-chip--subagent\"")
            .count(),
        1,
        "Acme Web on work should render one Subagent chip"
    );
    assert_eq!(
        acme.matches("agent-chip__kind\">Skill</span>").count(),
        2,
        "Acme Web chips must visibly distinguish Skill with text"
    );
    assert_eq!(
        acme.matches("agent-chip__kind\">Rule</span>").count(),
        1,
        "Acme Web chips must visibly distinguish Rule with text"
    );
    assert_eq!(
        acme.matches("agent-chip__kind\">Subagent</span>").count(),
        1,
        "Acme Web chips must visibly distinguish Subagent with text"
    );
    assert_in_order(
        "Acme Web Agent sees chips",
        acme,
        &["code-review", "deploy", "release-checklist", "reviewer"],
    );
    assert!(
        !acme.contains("frontend-design") && !acme.contains("writing-voice"),
        "Acme Web must not show Side Project personal Skills or Rules"
    );

    assert_eq!(
        side.matches("class=\"agent-chip agent-chip--skill\"")
            .count(),
        1,
        "Side Project on personal should render one Skill chip"
    );
    assert_eq!(
        side.matches("class=\"agent-chip agent-chip--rule\"")
            .count(),
        1,
        "Side Project on personal should render one Rule chip"
    );
    assert_eq!(
        side.matches("class=\"agent-chip agent-chip--subagent\"")
            .count(),
        1,
        "Side Project on personal should render one Subagent chip"
    );
    assert_eq!(
        side.matches("agent-chip__kind\">Skill</span>").count(),
        1,
        "Side Project chips must visibly distinguish Skill with text"
    );
    assert_eq!(
        side.matches("agent-chip__kind\">Rule</span>").count(),
        1,
        "Side Project chips must visibly distinguish Rule with text"
    );
    assert_eq!(
        side.matches("agent-chip__kind\">Subagent</span>").count(),
        1,
        "Side Project chips must visibly distinguish Subagent with text"
    );
    assert_in_order(
        "Side Project Agent sees chips",
        side,
        &["frontend-design", "writing-voice", "editor"],
    );
    assert!(
        !side.contains("code-review")
            && !side.contains("deploy")
            && !side.contains("release-checklist"),
        "Side Project must not show Acme Web work Skills or Rules"
    );

    assert!(
        acme.matches("data-workspace-projections").count() == 1
            && side.matches("data-workspace-projections").count() == 1,
        "each Workspace must expose a single Projection container hook"
    );
    assert_eq!(
        demo.matches("class=\"demo-projection\"").count(),
        2,
        "static demo markup should render only one initial Projection per Workspace"
    );
    assert!(
        acme.contains("<div class=\"demo-projection\" data-projection=\"work\">")
            && !acme.contains("data-projection=\"personal\""),
        "Acme Web must statically render its initial work Projection only"
    );
    assert!(
        side.contains("<div class=\"demo-projection\" data-projection=\"personal\">")
            && !side.contains("data-projection=\"work\""),
        "Side Project must statically render its initial personal Projection only"
    );

    for workspace in [acme, side] {
        assert_eq!(
            workspace.matches("<code>.agents/</code>").count(),
            1,
            "each Workspace should project into .agents/ once for its initial Reality"
        );
        assert_eq!(
            workspace.matches("<code>.claude/</code>").count(),
            1,
            "each Workspace should project into .claude/ once for its initial Reality"
        );
        assert_eq!(
            workspace.matches("<code>codex</code>").count(),
            1,
            "each Workspace should show Codex's generated rule/subagent projection once"
        );
    }

    let work_acme = between(acme, "data-projection=\"work\">", "</article>");
    let personal_side = between(side, "data-projection=\"personal\">", "</article>");

    for path in [
        ".agents/skills/code-review",
        ".agents/skills/deploy",
        ".agents/rules/release-checklist.md",
        ".agents/agents/reviewer.md",
        ".claude/skills/code-review",
        ".claude/skills/deploy",
        ".claude/rules/release-checklist.md",
        ".claude/agents/reviewer.md",
        ".codex/agents/reviewer.toml",
        ".gemini/agents/reviewer.md",
        ".deepseek/agents/reviewer.md",
        ".cursor/agents/reviewer.md",
    ] {
        assert!(
            work_acme.contains(path),
            "the initial work Projection must render path '{path}' as DOM text"
        );
        assert_eq!(
            demo.matches(path).count(),
            1,
            "the initial work Projection path '{path}' should not be duplicated in static markup"
        );
    }
    assert_eq!(
        demo.matches("AGENTS.override.md").count(),
        2,
        "each Workspace's Codex projection should render AGENTS.override.md once"
    );
    assert_eq!(
        work_acme.matches("projection-kind\">Skill").count(),
        4,
        "the work Projection should label two Skills under each rule-capable target block"
    );
    assert_eq!(
        work_acme.matches("projection-kind\">Rule").count(),
        3,
        "the work Projection should label the shared Rules and Codex override Rule"
    );
    assert_eq!(
        work_acme.matches("projection-kind\">Subagent").count(),
        6,
        "the work Projection should label the native Subagent path for every built-in target"
    );

    for path in [
        ".agents/skills/frontend-design",
        ".agents/rules/writing-voice.md",
        ".agents/agents/editor.md",
        ".claude/skills/frontend-design",
        ".claude/rules/writing-voice.md",
        ".claude/agents/editor.md",
        ".codex/agents/editor.toml",
        ".gemini/agents/editor.md",
        ".deepseek/agents/editor.md",
        ".cursor/agents/editor.md",
    ] {
        assert!(
            personal_side.contains(path),
            "the initial personal Projection must render path '{path}' as DOM text"
        );
        assert_eq!(
            demo.matches(path).count(),
            1,
            "the initial personal Projection path '{path}' should not be duplicated in static markup"
        );
    }
    assert_eq!(
        personal_side.matches("projection-kind\">Skill").count(),
        2,
        "the personal Projection should label one Skill under each rule-capable target block"
    );
    assert_eq!(
        personal_side.matches("projection-kind\">Rule").count(),
        3,
        "the personal Projection should label the shared Rule and Codex override Rule"
    );
    assert_eq!(
        personal_side.matches("projection-kind\">Subagent").count(),
        6,
        "the personal Projection should label the native Subagent path for every built-in target"
    );
}

#[test]
fn demo_controls_terminal_and_live_status_are_accessible() {
    let landing = read_site("index.html");
    let demo = demo_slice(&landing);
    let (acme, side) = demo_workspaces(demo);

    assert!(
        demo.contains("class=\"shift-demo\" data-shift-demo")
            && !demo.contains("data-demo-targets"),
        "the demo root must keep the shift hook while JS owns the Agent Target list"
    );
    assert_eq!(
        demo.matches("data-shift-control").count(),
        4,
        "each Workspace needs a work and personal shift control"
    );
    assert_eq!(
        demo.matches("<button class=\"shift-option shift-option--")
            .count(),
        4,
        "shift controls must be real buttons"
    );
    assert_eq!(
        acme.matches("type=\"button\"").count(),
        2,
        "Acme Web shift controls must be real type=button buttons"
    );
    assert_eq!(
        side.matches("type=\"button\"").count(),
        2,
        "Side Project shift controls must be real type=button buttons"
    );
    assert_eq!(
        demo.matches("aria-pressed=\"true\"").count(),
        2,
        "each Workspace should expose exactly one selected shift control"
    );
    assert_eq!(
        demo.matches("aria-pressed=\"false\"").count(),
        2,
        "each Workspace should expose one unselected shift control"
    );

    for (name, workspace, initial, other) in [
        ("Acme Web", acme, "work", "personal"),
        ("Side Project", side, "personal", "work"),
    ] {
        assert!(
            workspace.contains("<fieldset class=\"shift-controls\">")
                && workspace.contains(&format!(
                    "<legend class=\"shift-legend\">Shift {name}</legend>"
                )),
            "{name} shift controls must be grouped with an accessible legend"
        );
        assert!(
            workspace.contains(&format!(
                "data-reality=\"{initial}\" aria-label=\"Shift {name} to {initial}\" aria-pressed=\"true\""
            )),
            "{name} must mark {initial} as the selected shift control"
        );
        assert!(
            workspace.contains(&format!(
                "data-reality=\"{other}\" aria-label=\"Shift {name} to {other}\" aria-pressed=\"false\""
            )),
            "{name} must mark {other} as unselected"
        );
    }

    assert!(
        demo.contains(
            "<p class=\"demo-status\" id=\"demo-shift-status\" data-demo-status role=\"status\" aria-live=\"polite\" aria-atomic=\"true\">Acme Web is work. Side Project is personal.</p>"
        ),
        "the demo must include a polite live status region with meaningful initial text"
    );
    assert!(
        demo.contains("<div class=\"demo-terminal\" role=\"region\" aria-label=\"Reality Shift demo terminal\">")
            && demo.contains("data-demo-log"),
        "the demo must include an accessible secondary terminal log"
    );
    assert_eq!(
        demo.matches("class=\"demo-terminal__entry\"").count(),
        2,
        "the static terminal should ship meaningful initial shift entries"
    );
    assert!(
        demo.contains("<span class=\"demo-terminal__workspace\">Acme Web</span>")
            && demo.contains("<span class=\"demo-terminal__workspace\">Side Project</span>"),
        "terminal entries must carry concrete Workspace labels"
    );
    assert_in_order(
        "Reality Shift demo terminal",
        demo,
        &[
            "rlt shift work",
            "Shifted to 'work' (targets: agents, claude, codex, gemini, deepseek, cursor)",
            "rlt shift personal",
            "Shifted to 'personal' (targets: agents, claude, codex, gemini, deepseek, cursor)",
        ],
    );
}

#[test]
fn demo_shows_isolation_cue_and_benefit_strip() {
    let landing = read_site("index.html");
    let demo = demo_slice(&landing);

    assert_in_order(
        "Reality Shift demo layout",
        demo,
        &[
            "data-workspace=\"acme\"",
            "class=\"isolation-cue\"",
            "data-workspace=\"side\"",
            "class=\"benefit-strip\"",
            "class=\"demo-console\"",
        ],
    );

    let cue = between(demo, "class=\"isolation-cue\"", "data-workspace=\"side\"");
    assert_contains_all(
        "the isolation cue",
        cue,
        &[
            "role=\"note\"",
            "href=\"#icon-lock\"",
            "Separate Workspaces",
            "No shared Skills, Rules, or Subagents",
        ],
    );

    assert!(
        demo.contains("<ul class=\"benefit-strip\" aria-label=\"Reality Shift benefits\">"),
        "the benefit strip must be semantic list markup"
    );
    let benefits = between(demo, "class=\"benefit-strip\"", "class=\"demo-console\"");
    assert_eq!(
        benefits.matches("<li class=\"benefit-item\">").count(),
        3,
        "the benefit strip must list three benefits"
    );
    for required in [
        "Focused context",
        "Other Workspaces untouched",
        "Clean repo &amp; global folders",
        "Skills, Rules, and Subagents",
        "Current Reality",
        "Shifting one project changes only that Workspace",
        ".git/info/exclude",
        "global Agent Target folders stay empty by default",
    ] {
        assert!(
            benefits.contains(required),
            "the benefit strip must contain '{required}'"
        );
    }
}

#[test]
fn reality_identities_use_brand_palette_and_distinct_icons() {
    let landing = read_site("index.html");
    let demo = demo_slice(&landing);
    let styles = read_site("assets/styles.css");

    assert_contains_all(
        "site/index.html",
        &landing,
        &[
            "<symbol id=\"icon-briefcase\"",
            "<symbol id=\"icon-moon\"",
            "<symbol id=\"icon-lock\"",
        ],
    );

    let (acme, side) = demo_workspaces(demo);
    assert!(
        acme.contains("reality-chip reality-chip--work")
            && acme.contains("data-reality-name>work</span>")
            && acme.contains("href=\"#icon-briefcase\""),
        "Acme Web's work identity must use the briefcase icon and a visible label"
    );
    assert!(
        side.contains("reality-chip reality-chip--personal")
            && side.contains("data-reality-name>personal</span>")
            && side.contains("href=\"#icon-moon\""),
        "Side Project's personal identity must use the moon icon and a visible label"
    );
    for workspace in [acme, side] {
        assert!(
            workspace.contains("shift-option--work")
                && workspace.contains("shift-option--personal")
                && workspace.contains("href=\"#icon-briefcase\"")
                && workspace.contains("href=\"#icon-moon\""),
            "shift controls must show distinct icons and labels for both Realities"
        );
    }

    let work_identity = between(&styles, ".landing .reality-chip--work,", "}");
    assert!(
        work_identity
            .contains(".landing .shift-option[data-reality=\"work\"][aria-pressed=\"true\"]")
            && work_identity.contains("background: var(--accent)")
            && work_identity.contains("color: #ffffff"),
        "work identity colors must be shared by the Current Reality chip and selected shift option: {work_identity}"
    );
    let personal_identity = between(&styles, ".landing .reality-chip--personal,", "}");
    assert!(
        personal_identity.contains(
            ".landing .shift-option[data-reality=\"personal\"][aria-pressed=\"true\"]"
        ) && personal_identity.contains("background: var(--terminal)")
            && personal_identity.contains("color: var(--terminal-ink)"),
        "personal identity colors must be shared by the Current Reality chip and selected shift option: {personal_identity}"
    );
    let work_card = between(
        &styles,
        ".landing .reality-workspace[data-reality=\"work\"] {",
        "}",
    );
    assert!(
        work_card.contains("var(--accent)"),
        "work Workspace card must carry the brand blue identity: {work_card}"
    );
    let personal_card = between(
        &styles,
        ".landing .reality-workspace[data-reality=\"personal\"] {",
        "}",
    );
    assert!(
        personal_card.contains("var(--ink)"),
        "personal Workspace card must carry the dark ink identity: {personal_card}"
    );
    for color in hex_colors(&styles) {
        assert!(
            LANDING_ALLOWED_HEX_COLORS.contains(&color.as_str()),
            "the landing stylesheet must not introduce new palette color '{color}'"
        );
    }
    assert!(
        !styles.contains("prefers-color-scheme: dark"),
        "the landing must stay light and must not add dark mode"
    );
}

#[test]
fn demo_static_markup_is_meaningful_without_javascript() {
    let landing = read_site("index.html");
    let demo = demo_slice(&landing);

    // Initial Workspace and Agent sees content is asserted by
    // demo_workspaces_start_in_work_and_personal_with_agent_sees_panels; this
    // test guards the no-JS-specific fallback guarantees.
    assert_eq!(
        demo.matches("<details").count(),
        2,
        "each Workspace should ship one details disclosure"
    );
    assert!(
        !demo.contains("<details open") && !demo.contains("open=\"\""),
        "Projection details must be collapsed in the initial no-JS state"
    );
    assert!(
        !demo.contains("data-projection=\"work\" hidden")
            && !demo.contains("data-projection=\"personal\" hidden"),
        "the static demo must not rely on hidden alternate Projections"
    );
    assert!(
        !demo.contains("onclick") && !demo.contains("<script"),
        "static demo markup must not depend on inline scripts"
    );
    for removed_hook in [
        "data-shift-beam",
        "data-isolation-cue",
        "data-agent-sees",
        "data-projection-details",
        "data-demo-targets",
        "data-demo-terminal",
        "data-shift-group",
        "data-kind",
    ] {
        assert!(
            !demo.contains(removed_hook),
            "the demo must not carry unused data hook '{removed_hook}'"
        );
    }
}

#[test]
fn demo_script_owns_shared_data_and_handles_shift_clicks() {
    let js = read_site(LANDING_DEMO_SCRIPT);
    let landing = read_site("index.html");

    assert_contains_all(
        "site/assets/landing-demo.js",
        &js,
        &[
            "\"use strict\"",
            "data-shift-demo",
            "data-shift-control",
            "data-workspace",
            "data-reality",
            "data-current-reality",
            "data-reality-name",
            "data-agent-chips",
            "data-target-badges",
            "data-workspace-projections",
            "data-projection",
            "data-demo-log",
            "data-demo-status",
            "aria-pressed",
            "addEventListener(\"click\"",
            "rlt shift ",
            "Shifted to '",
            "(targets: ",
            "/skills/",
            "/rules/",
            "/agents/",
            ".codex/agents/",
            ".gemini/agents/",
            ".deepseek/agents/",
            ".cursor/agents/",
            "AGENTS.override.md",
            "\"Acme Web\"",
            "\"Side Project\"",
            "\"work\"",
            "\"personal\"",
            "\"code-review\"",
            "\"deploy\"",
            "\"release-checklist\"",
            "\"release-checklist.md\"",
            "\"frontend-design\"",
            "\"writing-voice\"",
            "\"writing-voice.md\"",
            "\"reviewer\"",
            "\"editor\"",
            "\"icon-briefcase\"",
            "\"icon-moon\"",
            "\"Skill\"",
            "\"Rule\"",
            "\"Subagent\"",
            "stays ",
            "(unchanged)",
        ],
    );
    assert!(
        !landing.contains("data-demo-targets") && !js.contains("data-demo-targets"),
        "the Agent Target list must live in landing-demo.js rather than a markup data attribute"
    );
    for target in AGENT_TARGETS {
        assert!(
            js.contains(&format!("\"{target}\"")),
            "the demo script must own the shared Agent Target '{target}'"
        );
    }
    assert!(
        !js.contains("rlt-"),
        "the demo script must not carry legacy prefixed Rule filenames"
    );
    assert!(
        js.matches("initialReality").count() >= 3,
        "the demo script must define initialReality for each Workspace and initialize runtime state from it"
    );
    assert!(
        !js.contains("Workspace A") && !js.contains("Workspace B"),
        "the demo script must use concrete Workspace names instead of Workspace A/B"
    );
    assert!(
        !js.contains("data-shift-field") && !js.contains("requestAnimationFrame"),
        "the demo script must not carry the hero Shift field or scroll reveal behavior"
    );
    assert!(
        !js.contains("setTimeout") && !js.contains("setInterval"),
        "the demo script must not use timers or autoplay"
    );
    assert!(
        landing.contains(&format!("id=\"{DEMO_STATUS_ID}\"")),
        "the demo status live region must keep its stable id"
    );
}

#[test]
fn demo_script_treats_activating_the_current_reality_as_a_noop() {
    let js = read_site(LANDING_DEMO_SCRIPT);
    assert!(
        js.lines().any(|line| {
            let trimmed = line.trim();
            trimmed.starts_with("if (")
                && trimmed.contains("state[id] === reality")
                && trimmed.ends_with("return;")
        }),
        "the demo script must short-circuit when the requested Reality is already current"
    );
}

#[test]
fn demo_styles_are_responsive_branded_and_reduced_motion_aware() {
    let styles = read_site("assets/styles.css");

    assert_contains_all(
        "site/assets/styles.css",
        &styles,
        &[
            ".landing .section--demo",
            ".landing .demo-head",
            ".landing .shift-demo",
            ".landing .workspace-grid",
            ".landing .reality-workspace",
            ".landing .workspace-head",
            ".landing .workspace-kind",
            ".landing .workspace-current",
            ".landing .reality-chip",
            ".landing .reality-chip--work",
            ".landing .reality-chip--personal",
            ".landing .agent-sees",
            ".landing .agent-sees__head",
            ".landing .agent-sees__chips",
            ".landing .agent-chip",
            ".landing .agent-chip__kind",
            ".landing .agent-chip--subagent",
            ".landing .agent-chip--subagent .agent-chip__kind",
            ".landing .target-badges",
            ".landing .target-badge",
            ".landing .projection-details",
            ".landing .isolation-cue",
            ".landing .benefit-strip",
            ".landing .benefit-item",
            ".landing .shift-controls",
            ".landing .shift-legend",
            ".landing .shift-options",
            ".landing .shift-option",
            ".landing .shift-option__icon",
            ".landing .shift-option[aria-pressed=\"true\"]",
            ".landing .shift-option[aria-pressed=\"true\"]::before",
            ".landing .shift-option:focus-visible",
            ".landing .workspace-projections",
            ".landing .demo-projection",
            ".landing .projection-target",
            ".landing .projection-heading",
            ".landing .projection-list",
            ".landing .projection-entry",
            ".landing .projection-kind",
            ".landing .demo-console",
            ".landing .demo-terminal",
            ".landing .demo-terminal__log",
            ".landing .demo-terminal__entry",
            ".landing .demo-terminal__command",
            ".landing .demo-terminal__result",
            ".landing .demo-status",
            "overflow-wrap: anywhere",
            "grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr)",
        ],
    );

    let workspace_rule = between(&styles, ".landing .reality-workspace {", "}");
    assert!(
        workspace_rule.contains("background: var(--surface)")
            && workspace_rule.contains("border-top: 4px solid var(--ink)")
            && workspace_rule.contains("min-width: 0"),
        "Workspace cards must stay light, branded, and shrink-safe: {workspace_rule}"
    );
    let agent_sees_rule = between(&styles, ".landing .agent-sees {", "}");
    assert!(
        agent_sees_rule.contains("min-width: 0") && agent_sees_rule.contains("background:"),
        "the Agent sees panel must be a distinct, shrink-safe panel: {agent_sees_rule}"
    );
    let terminal_rule = between(&styles, ".landing .demo-terminal {", "}");
    assert!(
        terminal_rule.contains("background: var(--terminal)")
            && terminal_rule.contains("color: var(--terminal-ink)")
            && terminal_rule.contains("min-width: 0"),
        "the terminal must preserve the dark terminal brand card: {terminal_rule}"
    );
    let log_rule = between(&styles, ".landing .demo-terminal__log {", "}");
    assert!(
        log_rule.contains("max-height"),
        "the terminal log must stay compact with capped height: {log_rule}"
    );
    let selected_rule = between(
        &styles,
        ".landing .shift-option[aria-pressed=\"true\"] {",
        "}",
    );
    assert!(
        selected_rule.contains("background: var(--ink)")
            && selected_rule.contains("color: #ffffff"),
        "selected shift controls must remain visibly selected: {selected_rule}"
    );
    assert!(
        styles.contains(".landing .shift-option[aria-pressed=\"true\"]::before")
            && styles.contains("content: \"✓\""),
        "the selected shift control must include a non-color selection cue"
    );
    let cue_rule = between(&styles, ".landing .isolation-cue {", "}");
    assert!(
        cue_rule.contains("width:") && cue_rule.contains("text-align: center"),
        "the isolation cue must render as a visible divider between Workspace cards: {cue_rule}"
    );

    let responsive = between(
        &styles,
        "@media (max-width: 960px) {",
        "@media (max-width: 700px) {",
    );
    let grid_rule = between(responsive, ".landing .workspace-grid {", "}");
    assert!(
        grid_rule.contains("grid-template-columns: minmax(0, 1fr)"),
        "Workspace cards must stack on narrow screens: {grid_rule}"
    );
    let cue_responsive = between(responsive, ".landing .isolation-cue {", "}");
    assert!(
        cue_responsive.contains("flex-direction: row"),
        "the isolation cue must switch to a horizontal divider when cards stack: {cue_responsive}"
    );
    let benefit_responsive = between(responsive, ".landing .benefit-strip {", "}");
    assert!(
        benefit_responsive.contains("grid-template-columns: minmax(0, 1fr)"),
        "the benefit strip must stack on narrow screens: {benefit_responsive}"
    );
    let mobile = between(
        &styles,
        "@media (max-width: 700px) {",
        "@media (max-width: 420px) {",
    );
    assert!(
        mobile.contains(".landing .demo-terminal__entry")
            || mobile.contains(".landing .demo-terminal"),
        "the terminal must adapt its layout at mobile widths"
    );

    assert_reduced_motion_disables(&styles, DEMO_REDUCED_MOTION_SELECTORS);
}

#[test]
fn shift_motion_isolates_the_shifted_workspace_and_marks_the_untouched_one() {
    let landing = read_site("index.html");
    let demo = demo_slice(&landing);
    let styles = read_site("assets/styles.css");
    let js = read_site(LANDING_DEMO_SCRIPT);
    let (acme, side) = demo_workspaces(demo);

    for (name, slice, reality) in [
        ("Acme Web", acme, "work"),
        ("Side Project", side, "personal"),
    ] {
        assert!(
            slice.contains("class=\"workspace-beam\" aria-hidden=\"true\""),
            "{name} must include a decorative beam element for the shift highlight"
        );
        assert!(
            slice.contains("class=\"workspace-unchanged\" data-workspace-unchanged hidden"),
            "{name} must ship a hidden discrete Unchanged cue that JS can reveal"
        );
        assert!(
            slice.contains("<span class=\"workspace-unchanged__label\">Unchanged</span>")
                && slice.contains(
                    "<span class=\"workspace-unchanged__detail\">stays on <span data-unchanged-reality>"
                )
                && slice.contains("</span></span>"),
            "{name} unchanged cue must be readable without relying on color"
        );
        assert!(
            slice.contains(&format!("data-unchanged-reality>{reality}</span></span>")),
            "{name} unchanged cue must name its initial Reality '{reality}'"
        );
    }

    assert_contains_all(
        "site/assets/styles.css",
        &styles,
        &[
            ".landing .reality-workspace.is-shifting {",
            ".landing .reality-workspace.is-shifting .reality-chip {",
            ".landing .reality-workspace.is-shifting .agent-chip {",
            ".landing .reality-workspace.is-shifting .agent-chip:nth-child(2)",
            ".landing .reality-workspace.is-shifting .agent-chip:nth-child(3)",
            ".landing .reality-workspace.is-shifting .workspace-beam {",
            ".landing .reality-workspace.is-shifting .shift-option[aria-pressed=\"true\"] {",
            ".landing .workspace-beam {",
            ".landing .workspace-unchanged {",
            ".landing .workspace-unchanged[hidden] {",
            "@keyframes shift-glow",
            "@keyframes shift-beam",
            "@keyframes shift-identity-in",
            "@keyframes shift-chip-in",
            "animation: shift-beam 420ms",
            "animation: shift-identity-in 400ms",
            "animation: shift-chip-in 350ms",
            "animation-delay: 25ms",
            "animation-delay: 50ms",
            "--shift-color: var(--accent)",
            "--shift-color: var(--ink)",
            "rgba(26, 70, 255, 0.3)",
            "rgba(11, 13, 18, 0.26)",
        ],
    );
    let card_glow_rule = between(&styles, ".landing .reality-workspace.is-shifting {", "}");
    assert!(
        card_glow_rule.contains("animation: shift-glow 420ms"),
        "the shifted Workspace card must use the shared glow keyframes: {card_glow_rule}"
    );
    let option_glow_rule = between(
        &styles,
        ".landing .reality-workspace.is-shifting .shift-option[aria-pressed=\"true\"] {",
        "}",
    );
    assert!(
        option_glow_rule.contains("animation: shift-glow 420ms"),
        "the selected shift control must share the glow keyframes: {option_glow_rule}"
    );

    let workspace_rule = between(&styles, ".landing .reality-workspace {", "}");
    assert!(
        workspace_rule.contains("position: relative"),
        "Workspace cards must anchor their beam and unchanged cue: {workspace_rule}"
    );
    let beam_rule = between(&styles, ".landing .workspace-beam {", "}");
    assert!(
        beam_rule.contains("position: absolute")
            && beam_rule.contains("pointer-events: none")
            && beam_rule.contains("opacity: 0"),
        "the beam must be decorative, anchored, and hidden until a shift: {beam_rule}"
    );
    let unchanged_rule = between(&styles, ".landing .workspace-unchanged {", "}");
    assert!(
        unchanged_rule.contains("position: absolute") && unchanged_rule.contains("background:"),
        "the unchanged cue must be anchored without shifting the untouched card layout: {unchanged_rule}"
    );
    let chips_rule = between(&styles, ".landing .agent-sees__chips {", "}");
    assert!(
        chips_rule.contains("min-height:"),
        "the Agent sees chip area must reserve a stable height so the untouched card does not reflow: {chips_rule}"
    );

    for (rule, max_ms) in [
        ("animation: shift-glow 420ms", 450u32),
        ("animation: shift-beam 420ms", 450),
        ("animation: shift-identity-in 400ms", 450),
        ("animation: shift-chip-in 350ms", 450),
    ] {
        let ms: u32 = rule
            .split_whitespace()
            .find_map(|part| part.strip_suffix("ms").and_then(|value| value.parse().ok()))
            .expect("duration in ms");
        assert!(
            (350..=max_ms).contains(&ms),
            "shift motion duration must stay within 350-450ms: {rule}"
        );
    }

    assert_reduced_motion_disables(&styles, DEMO_SHIFT_REDUCED_MOTION_SELECTORS);

    assert_contains_all(
        "site/assets/landing-demo.js",
        &js,
        &[
            "prefers-reduced-motion: reduce",
            "matchMedia",
            "animationend",
            "animationName",
            "shift-glow",
            "is-shifting",
            "data-workspace-unchanged",
            "data-unchanged-reality",
            "offsetWidth",
            "hidden = false",
            "hidden = true",
        ],
    );
    assert!(
        !js.contains("setTimeout")
            && !js.contains("setInterval")
            && !js.contains("requestAnimationFrame"),
        "the demo shift motion must be event-driven without timers or frame loops"
    );
    assert!(
        !js.to_lowercase().contains("scroll")
            && !js.to_lowercase().contains("wheel")
            && !js.to_lowercase().contains("preventdefault"),
        "the demo must not hijack scrolling or intercept wheel/touch defaults"
    );
}
