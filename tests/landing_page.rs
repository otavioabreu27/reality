mod common;

use std::fs;
use std::path::Path;

use common::{
    assert_forbidden_terms_absent, assert_in_order, job_block, job_permissions, read_at_root,
    read_site, site_dir, top_level_permissions, trigger_block, CANONICAL_INSTALL_COMMAND,
    GLOBAL_SCOPE_OFF_COMMAND, GLOBAL_SCOPE_RESTORE_COMMAND, GLOBAL_SCOPE_STATUS_COMMAND,
    LEGACY_MANIFEST_IMPORT_PHRASES, LEGACY_OR_UNSUPPORTED_TERMS, MANIFEST_ALIAS_FLAG,
    MANIFEST_CREATE_DISCOVERY_COMMAND, MANIFEST_CREATE_FROM_FILE_COMMAND_HTML,
    MANIFEST_EXPORT_WORK_COMMAND, MANIFEST_REPLACE_COMMAND, MANIFEST_REPLACE_SHIFT_COMMAND,
    MANIFEST_SHIFT_COMMAND, PAGES_WORKFLOW, PLANNED_REPO_URL, QUICKSTART_COMMANDS,
    REMOVED_GLOBAL_COMMANDS,
};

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
        "type=\"button\"",
        "skip-link",
    ] {
        assert!(
            html.contains(required),
            "landing page markup must contain '{required}'"
        );
    }
    assert!(
        styles.contains("prefers-reduced-motion"),
        "the stylesheet must respect prefers-reduced-motion"
    );
    assert_eq!(
        html.matches("<h1").count(),
        1,
        "the landing page should have exactly one h1"
    );
    assert!(
        styles.contains(":focus-visible"),
        "the stylesheet should define visible keyboard focus states"
    );

    let js = read_site("assets/site.js");
    assert!(
        js.contains("navigator.clipboard") && js.contains("writeText"),
        "site.js should implement clipboard copying"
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
