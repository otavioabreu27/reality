use std::fs;
use std::path::{Path, PathBuf};

const CANONICAL_INSTALL_COMMAND: &str =
    "curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh";
const PLANNED_REPO_URL: &str = "https://github.com/otavioabreu27/reality";

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn site_dir() -> PathBuf {
    root().join("site")
}

fn read_site(file: &str) -> String {
    let path = site_dir().join(file);
    fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("expected {} to exist: {err}", path.display()))
}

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
    assert!(
        asset.is_file(),
        "{page} references local asset '{reference}', but {} does not exist",
        asset.display()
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
    let lower = html.to_lowercase();
    for forbidden in [
        "ctx",
        "environment",
        "windows",
        "crates.io",
        "cargo-binstall",
        "gatekeeper",
        "notarized",
        "rlt use",
        "--env",
        "{env}",
        "env.toml",
    ] {
        assert!(
            !lower.contains(forbidden),
            "site/index.html must not contain forbidden legacy or unsupported term '{forbidden}'"
        );
    }

    for required in [
        "Reality",
        "Reality Shift",
        "Workspace",
        "Skill",
        "Rule",
        "Projection",
        "Adoption",
        "rlt create work",
        "rlt install owner/repo --reality work",
        "rlt shift work",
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
}

#[test]
fn landing_page_has_semantic_accessible_copy_feedback_and_reduced_motion() {
    let html = read_site("index.html");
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
        "prefers-reduced-motion",
    ] {
        let haystack = if required == "prefers-reduced-motion" {
            read_site("assets/styles.css")
        } else {
            html.clone()
        };
        assert!(
            haystack.contains(required),
            "landing page assets must contain '{required}'"
        );
    }
    assert_eq!(
        html.matches("<h1").count(),
        1,
        "the landing page should have exactly one h1"
    );

    let css = read_site("assets/styles.css");
    assert!(
        css.contains(":focus-visible"),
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
    let workflow_path = root().join(".github/workflows/pages.yml");
    let workflow = fs::read_to_string(&workflow_path)
        .unwrap_or_else(|err| panic!("expected {} to exist: {err}", workflow_path.display()));

    for required in [
        "pages: write",
        "id-token: write",
        "contents: read",
        "workflow_dispatch",
        "main",
        "actions/upload-pages-artifact",
        "path: site",
        "actions/deploy-pages",
    ] {
        assert!(
            workflow.contains(required),
            "pages workflow must contain '{required}'"
        );
    }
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
