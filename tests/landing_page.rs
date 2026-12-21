mod common;

use std::fs;
use std::path::Path;

use common::{
    assert_contains_all, assert_forbidden_terms_absent, assert_in_order,
    assert_landing_script_clean, between, job_block, job_permissions, read_at_root, read_site,
    site_dir, top_level_permissions, trigger_block, CANONICAL_INSTALL_COMMAND,
    GLOBAL_SCOPE_OFF_COMMAND, GLOBAL_SCOPE_RESTORE_COMMAND, GLOBAL_SCOPE_STATUS_COMMAND,
    LANDING_DEMO_SCRIPT, LANDING_MOTION_SCRIPT, LEGACY_MANIFEST_IMPORT_PHRASES,
    LEGACY_OR_UNSUPPORTED_TERMS, MANIFEST_ALIAS_FLAG, MANIFEST_CREATE_DISCOVERY_COMMAND,
    MANIFEST_CREATE_FROM_FILE_COMMAND_HTML, MANIFEST_EXPORT_WORK_COMMAND, MANIFEST_REPLACE_COMMAND,
    MANIFEST_REPLACE_SHIFT_COMMAND, MANIFEST_SHIFT_COMMAND, MAX_LANDING_SCRIPT_BYTES,
    PAGES_WORKFLOW, PLANNED_REPO_URL, QUICKSTART_COMMANDS, REMOVED_GLOBAL_COMMANDS,
};

const DEMO_SECTION_OPEN: &str = "<section class=\"section section--demo\" id=\"reality-shift\"";
const FEATURES_OPEN: &str = "<section class=\"section section--features\" id=\"features\"";
const DEMO_STATUS_ID: &str = "demo-shift-status";

fn assert_local_asset_exists(base_dir: &Path, page: &str, reference: &str) {
    let trimmed = reference.trim_matches(|c| c == '"' || c == '\'');
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("//")
    {
        return;
    }
    let without_suffix = trimmed
        .split(['?', '#'])
        .next()
        .unwrap_or(trimmed)
        .trim_start_matches("./")
        .trim_start_matches('/');
    let asset = base_dir.join(without_suffix);
    let resolved = if asset.is_dir() {
        asset.join("index.html")
    } else {
        asset
    };
    assert!(
        resolved.is_file(),
        "{page} references local asset '{reference}', but {} does not exist",
        resolved.display()
    );
}

fn attribute_values<'a>(html: &'a str, attribute: &str) -> Vec<&'a str> {
    let needle = format!("{attribute}=\"");
    let mut values = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find(&needle) {
        let after = &rest[start + needle.len()..];
        if let Some(end) = after.find('"') {
            values.push(&after[..end]);
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    values
}

fn demo_slice<'a>(landing: &'a str) -> &'a str {
    let start = landing.find(DEMO_SECTION_OPEN).unwrap_or_else(|| {
        panic!("site/index.html must include the demo section: {DEMO_SECTION_OPEN}")
    });
    let after = &landing[start..];
    let end = after
        .find(FEATURES_OPEN)
        .unwrap_or_else(|| panic!("the demo section must sit before the features section"));
    &after[..end]
}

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
    assert_forbidden_terms_absent("site/index.html", &html, &forbidden);

    for required in [
        "Every project,<br>its own Reality.",
        "Reality (<code>rlt</code>) is a command-line tool for AI coding agent Skills and Rules.",
        "Reality",
        "Reality Shift",
        "Workspace",
        "Skill",
        "Rule",
        "Projection",
        "Adoption",
        "Current Reality",
        "Global Scope",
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
fn getting_started_guide_covers_project_skill_management_and_anchors() {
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
    assert_forbidden_terms_absent("site/getting-started/index.html", &html, &forbidden);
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
        "Projection",
        "Binding",
        "Current Reality",
        "Global Scope",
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
        "rlt packages --reality personal",
        "--reality",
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
        "local-store",
        "editable",
        "git_ref",
        "commit",
        "content_hash",
        "inline",
        "already exists",
        "desired state",
        "rlt shift work --global",
        "rlt packages --global",
        "codex-override",
        "Workspace-only",
        GLOBAL_SCOPE_STATUS_COMMAND,
        GLOBAL_SCOPE_OFF_COMMAND,
        GLOBAL_SCOPE_RESTORE_COMMAND,
        "SKILL.md",
    ] {
        assert!(
            html.contains(required),
            "site/getting-started/index.html must contain '{required}'"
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

    let anchors = [
        "install",
        "create-reality",
        "shift",
        "install-skills",
        "update-remove",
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
        "data-workspace-projections",
        "data-demo-terminal",
        "data-demo-log",
        "data-demo-status",
        "reality-shift",
        "demo-terminal",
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

    let reduced_start = styles
        .rfind("@media (prefers-reduced-motion: reduce)")
        .expect("the stylesheet must have a reduced-motion block");
    let reduced_block = &styles[reduced_start..];
    let reduced_markers = [
        ".hero-field__fallback",
        ".shift-mark__ghost",
        ".logo-mark__ghost",
        ".terminal-caret",
        ".reality-chip",
        ".shift-option",
        ".demo-projection",
        "[data-reveal]",
        ".feature-card:hover",
        ".step:hover",
        ".wordmark:hover .logo-mark__ghost",
    ];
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
fn demo_section_sits_between_hero_and_features_with_canonical_copy() {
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
    assert!(
        demo.contains("Shift one Workspace. The other stays put."),
        "the demo section must keep its canonical heading copy"
    );
    assert!(
        demo.contains("class=\"section-head demo-head\" data-reveal"),
        "the demo heading should opt into the landing reveal enhancement"
    );

    for term in [
        "Reality",
        "Reality Shift",
        "Current Reality",
        "Workspace",
        "Skill",
        "Rule",
        "Projection",
        ".agents/",
        ".claude/",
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
fn workspaces_start_in_work_and_personal_with_initial_projected_dom() {
    let landing = read_site("index.html");
    let demo = demo_slice(&landing);

    assert!(
        demo.contains("<article class=\"reality-workspace\" data-workspace=\"a\" data-reality=\"work\" aria-labelledby=\"workspace-a-title\">"),
        "Workspace A must start in the work Reality"
    );
    assert!(
        demo.contains("<article class=\"reality-workspace\" data-workspace=\"b\" data-reality=\"personal\" aria-labelledby=\"workspace-b-title\">"),
        "Workspace B must start in the personal Reality"
    );

    let workspace_a = between(&demo, "data-workspace=\"a\"", "data-workspace=\"b\"");
    let workspace_b = between(&demo, "data-workspace=\"b\"", "class=\"demo-console\"");

    assert!(
        workspace_a.contains("id=\"workspace-a-title\">Workspace A</h3>")
            && workspace_a.contains("data-current-reality>work</span>")
            && workspace_a.contains(">Current Reality</span>"),
        "Workspace A must render its name and initial Current Reality as DOM text"
    );
    assert!(
        workspace_b.contains("id=\"workspace-b-title\">Workspace B</h3>")
            && workspace_b.contains("data-current-reality>personal</span>")
            && workspace_b.contains(">Current Reality</span>"),
        "Workspace B must render its name and initial Current Reality as DOM text"
    );
    assert!(
        workspace_a.matches("data-workspace-projections").count() == 1
            && workspace_b.matches("data-workspace-projections").count() == 1,
        "each Workspace must expose a single Projection container hook"
    );

    assert_eq!(
        demo.matches("class=\"demo-projection\"").count(),
        2,
        "static demo markup should render only one initial Projection per Workspace"
    );
    assert!(
        workspace_a.contains("<div class=\"demo-projection\" data-projection=\"work\">")
            && !workspace_a.contains("data-projection=\"personal\""),
        "Workspace A must statically render its initial work Projection only"
    );
    assert!(
        workspace_b.contains("<div class=\"demo-projection\" data-projection=\"personal\">")
            && !workspace_b.contains("data-projection=\"work\""),
        "Workspace B must statically render its initial personal Projection only"
    );
    assert!(
        !demo.contains("data-projection=\"work\" hidden")
            && !demo.contains("data-projection=\"personal\" hidden"),
        "the static demo must not rely on hidden alternate Projections"
    );

    for workspace in [workspace_a, workspace_b] {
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
    }

    let work_a = between(workspace_a, "data-projection=\"work\">", "</article>");
    let personal_b = between(workspace_b, "data-projection=\"personal\">", "</article>");

    for path in [
        ".agents/skills/code-review",
        ".agents/skills/deploy",
        ".agents/rules/rlt-release-checklist.md",
        ".claude/skills/code-review",
        ".claude/skills/deploy",
        ".claude/rules/rlt-release-checklist.md",
    ] {
        assert!(
            work_a.contains(path),
            "the initial work Projection must render Skill/Rule path '{path}' as DOM text"
        );
        assert_eq!(
            demo.matches(path).count(),
            1,
            "the initial work Projection path '{path}' should not be duplicated in static markup"
        );
    }
    assert_eq!(
        work_a.matches("projection-kind\">Skill").count(),
        4,
        "the work Projection should label two Skills under each Agent Target"
    );
    assert_eq!(
        work_a.matches("projection-kind\">Rule").count(),
        2,
        "the work Projection should label one Rule under each Agent Target"
    );

    for path in [
        ".agents/skills/frontend-design",
        ".agents/rules/rlt-writing-voice.md",
        ".claude/skills/frontend-design",
        ".claude/rules/rlt-writing-voice.md",
    ] {
        assert!(
            personal_b.contains(path),
            "the initial personal Projection must render Skill/Rule path '{path}' as DOM text"
        );
        assert_eq!(
            demo.matches(path).count(),
            1,
            "the initial personal Projection path '{path}' should not be duplicated in static markup"
        );
    }
    assert_eq!(
        personal_b.matches("projection-kind\">Skill").count(),
        2,
        "the personal Projection should label one Skill under each Agent Target"
    );
    assert_eq!(
        personal_b.matches("projection-kind\">Rule").count(),
        2,
        "the personal Projection should label one Rule under each Agent Target"
    );
}

#[test]
fn demo_controls_terminal_and_live_status_are_accessible() {
    let landing = read_site("index.html");
    let demo = demo_slice(&landing);
    let workspace_a = between(&demo, "data-workspace=\"a\"", "data-workspace=\"b\"");
    let workspace_b = between(&demo, "data-workspace=\"b\"", "class=\"demo-console\"");

    assert!(
        demo.contains("class=\"shift-demo\" data-shift-demo data-demo-targets=\"agents, claude\""),
        "the demo root must expose the shared CLI target names for the terminal"
    );
    assert_eq!(
        demo.matches("data-shift-control").count(),
        4,
        "each Workspace needs a work and personal shift control"
    );
    assert_eq!(
        demo.matches("<button class=\"shift-option\" type=\"button\"")
            .count(),
        4,
        "shift controls must be real type=button buttons"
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

    for (workspace, label, initial, other) in [
        (workspace_a, "Workspace A", "work", "personal"),
        (workspace_b, "Workspace B", "personal", "work"),
    ] {
        assert!(
            workspace.contains("<fieldset class=\"shift-controls\" data-shift-group>")
                && workspace.contains(&format!(
                    "<legend class=\"shift-legend\">Shift {label}</legend>"
                )),
            "{label} shift controls must be grouped with an accessible legend"
        );
        assert!(
            workspace.contains(&format!(
                "data-workspace=\"{}\" data-reality=\"{initial}\" aria-label=\"Shift {label} to {initial}\" aria-pressed=\"true\"",
                if label == "Workspace A" { "a" } else { "b" }
            )),
            "{label} must mark {initial} as the selected shift control"
        );
        assert!(
            workspace.contains(&format!(
                "data-workspace=\"{}\" data-reality=\"{other}\" aria-label=\"Shift {label} to {other}\" aria-pressed=\"false\"",
                if label == "Workspace A" { "a" } else { "b" }
            )),
            "{label} must mark {other} as unselected"
        );
    }

    assert!(
        demo.contains(
            "<p class=\"demo-status\" id=\"demo-shift-status\" data-demo-status role=\"status\" aria-live=\"polite\" aria-atomic=\"true\">Workspace A is work. Workspace B is personal.</p>"
        ),
        "the demo must include a polite live status region with meaningful initial text"
    );
    assert!(
        demo.contains("data-demo-terminal")
            && demo.contains("role=\"region\"")
            && demo.contains("aria-label=\"Reality Shift demo terminal\"")
            && demo.contains("data-demo-log"),
        "the demo must include an accessible mini-terminal log"
    );
    assert_eq!(
        demo.matches("class=\"demo-terminal__entry\"").count(),
        2,
        "the static terminal should ship meaningful initial shift entries"
    );
    assert!(
        !demo.contains("onclick"),
        "the demo must not use inline event handlers"
    );
    assert_in_order(
        "Reality Shift demo terminal",
        demo,
        &[
            "rlt shift work",
            "Shifted to 'work' (targets: agents, claude)",
            "rlt shift personal",
            "Shifted to 'personal' (targets: agents, claude)",
        ],
    );
}

#[test]
fn demo_script_rebuilds_projections_from_shared_data_on_clicks() {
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
            "data-workspace-projections",
            "data-projection",
            "data-demo-log",
            "data-demo-status",
            "data-demo-targets",
            "aria-pressed",
            "addEventListener(\"click\"",
            "rlt shift ",
            "Shifted to '",
            "(targets: ",
            ".agents",
            ".claude",
            "code-review",
            "deploy",
            "rlt-release-checklist.md",
            "frontend-design",
            "rlt-writing-voice.md",
        ],
    );
    assert!(
        !js.contains("agents, claude"),
        "the demo script must read target names from landing data instead of duplicating them"
    );
    assert!(
        landing.contains(&format!("id=\"{DEMO_STATUS_ID}\"")),
        "the demo status live region must keep its stable id"
    );
    assert!(
        !js.contains("data-shift-field") && !js.contains("requestAnimationFrame"),
        "the demo script must not carry the hero Shift field or scroll reveal behavior"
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
            ".landing .workspace-current",
            ".landing .reality-chip",
            ".landing .shift-controls",
            ".landing .shift-legend",
            ".landing .shift-options",
            ".landing .shift-option",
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
            "grid-template-columns: repeat(2, minmax(0, 1fr))",
        ],
    );

    let workspace_rule = between(&styles, ".landing .reality-workspace {", "}");
    assert!(
        workspace_rule.contains("background: var(--surface)")
            && workspace_rule.contains("border-top: 2px solid var(--ink)")
            && workspace_rule.contains("min-width: 0"),
        "Workspace mockups must stay light, branded, and shrink-safe: {workspace_rule}"
    );
    let terminal_rule = between(&styles, ".landing .demo-terminal {", "}");
    assert!(
        terminal_rule.contains("background: var(--terminal)")
            && terminal_rule.contains("color: var(--terminal-ink)")
            && terminal_rule.contains("min-width: 0"),
        "the mini-terminal must preserve the dark terminal brand card: {terminal_rule}"
    );
    let selected_rule = between(
        &styles,
        ".landing .shift-option[aria-pressed=\"true\"] {",
        "}",
    );
    assert!(
        selected_rule.contains("background: var(--ink)")
            && selected_rule.contains("color: #ffffff"),
        "the selected shift control must be visibly selected beyond color alone: {selected_rule}"
    );
    assert!(
        styles.contains(".landing .shift-option[aria-pressed=\"true\"]::before")
            && styles.contains("content: \"✓\""),
        "the selected shift control must include a non-color selection cue"
    );

    let responsive = between(
        &styles,
        "@media (max-width: 960px) {",
        "@media (max-width: 700px) {",
    );
    let grid_rule = between(responsive, ".landing .workspace-grid {", "}");
    assert!(
        grid_rule.contains("grid-template-columns: minmax(0, 1fr)"),
        "workspace mockups must stack on narrow screens: {grid_rule}"
    );
    let mobile = between(
        &styles,
        "@media (max-width: 700px) {",
        "@media (max-width: 420px) {",
    );
    assert!(
        mobile.contains(".landing .demo-terminal__entry")
            || mobile.contains(".landing .demo-terminal"),
        "the mini-terminal must adapt its layout at mobile widths"
    );

    let reduced_start = styles
        .rfind("@media (prefers-reduced-motion: reduce)")
        .expect("the stylesheet must keep its reduced-motion block");
    let reduced_block = &styles[reduced_start..];
    for required in [
        ".landing .shift-option",
        ".landing .reality-chip",
        ".landing .demo-projection",
    ] {
        assert!(
            reduced_block.contains(required),
            "the reduced-motion block must disable demo motion for '{required}'"
        );
    }
}
