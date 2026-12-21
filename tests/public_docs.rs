use std::fs;
use std::path::Path;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn read_at_root(file: &str) -> String {
    let path = root().join(file);
    fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("expected {} to exist: {err}", path.display()))
}

fn assert_no_legacy_vocabulary(file: &str, content: &str) {
    let lower = content.to_lowercase();
    for forbidden in [
        "ctx",
        "environment",
        "crates.io",
        "cargo-binstall",
        "windows",
    ] {
        assert!(
            !lower.contains(forbidden),
            "{file} must not contain forbidden public term '{forbidden}'"
        );
    }
}

#[test]
fn dual_licenses_exist_with_standard_texts_and_copyright_holder() {
    let mit = read_at_root("LICENSE-MIT");
    assert!(
        mit.contains("MIT License"),
        "LICENSE-MIT should use the standard MIT title"
    );
    assert!(
        mit.contains("Permission is hereby granted, free of charge"),
        "LICENSE-MIT should contain the standard MIT permission grant"
    );
    assert!(
        mit.contains("THE SOFTWARE IS PROVIDED \"AS IS\""),
        "LICENSE-MIT should contain the standard MIT warranty disclaimer"
    );
    assert!(
        mit.contains("Copyright (c) 2026 Otavio Abreu"),
        "LICENSE-MIT should name Otavio Abreu as copyright holder"
    );

    let apache = read_at_root("LICENSE-APACHE");
    assert!(
        apache.contains("Apache License") && apache.contains("Version 2.0, January 2004"),
        "LICENSE-APACHE should use the standard Apache 2.0 title"
    );
    assert!(
        apache.contains("TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION"),
        "LICENSE-APACHE should contain the standard Apache 2.0 terms"
    );
    assert!(
        apache.contains("Copyright 2026 Otavio Abreu"),
        "LICENSE-APACHE should name Otavio Abreu as copyright holder"
    );
}

#[test]
fn cargo_metadata_declares_v0_1_identity_and_distribution_links() {
    let raw = read_at_root("Cargo.toml");
    let cargo: toml::Value = toml::from_str(&raw).expect("Cargo.toml should parse");
    let package = &cargo["package"];

    assert_eq!(package["name"].as_str(), Some("reality"));
    assert_eq!(package["version"].as_str(), Some("0.1.0"));
    assert_eq!(package["publish"].as_bool(), Some(false));
    assert_eq!(package["license"].as_str(), Some("MIT OR Apache-2.0"));
    assert_eq!(
        package["authors"].as_array().map(|items| items
            .iter()
            .filter_map(toml::Value::as_str)
            .collect::<Vec<_>>()),
        Some(vec!["Otavio Abreu"])
    );
    assert_eq!(
        package["repository"].as_str(),
        Some("https://github.com/otavioabreu27/reality")
    );
    assert_eq!(
        package["homepage"].as_str(),
        Some("https://otavioabreu27.github.io/reality/")
    );
    let description = package["description"]
        .as_str()
        .expect("Cargo.toml package description should be set");
    assert!(!description.trim().is_empty());
    assert_no_legacy_vocabulary("Cargo.toml description", description);

    let keywords = package["keywords"]
        .as_array()
        .expect("Cargo.toml package keywords should be set");
    assert!(!keywords.is_empty() && keywords.len() <= 5);
    let categories = package["categories"]
        .as_array()
        .expect("Cargo.toml package categories should be set");
    assert!(!categories.is_empty());

    assert_eq!(cargo["lib"]["name"].as_str(), Some("reality"));
    assert_eq!(cargo["bin"][0]["name"].as_str(), Some("rlt"));
}

#[test]
fn readme_presents_pitch_isolation_quickstart_install_and_license() {
    let readme = read_at_root("README.md");
    assert_no_legacy_vocabulary("README.md", &readme);

    for required in [
        "curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh",
        "brew install otavioabreu27/tap/rlt",
        "https://github.com/otavioabreu27/reality",
        "https://otavioabreu27.github.io/reality/",
        "rlt create",
        "rlt install",
        "rlt shift",
        "Open Anyway",
        "MIT OR Apache-2.0",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "Reality",
        "Reality Shift",
        "Workspace",
        "Skill Store",
        "Projection",
        "Binding",
        "Adoption",
    ] {
        assert!(
            readme.contains(required),
            "README.md should contain '{required}'"
        );
    }
    assert!(
        readme.contains("```"),
        "README.md should include a fenced isolation diagram"
    );
}

#[test]
fn contributing_explains_build_checks_hermetic_tests_and_domain_docs() {
    let contributing = read_at_root("CONTRIBUTING.md");
    assert_no_legacy_vocabulary("CONTRIBUTING.md", &contributing);

    for required in [
        "cargo build",
        "cargo test",
        "cargo fmt --check",
        "cargo clippy -- -D warnings",
        "hermetic",
        "GLOSSARY.md",
        "docs/adr/",
        "GitHub Issues",
    ] {
        assert!(
            contributing.contains(required),
            "CONTRIBUTING.md should contain '{required}'"
        );
    }
}

#[test]
fn changelog_records_v0_1_0_capabilities_and_identity() {
    let changelog = read_at_root("CHANGELOG.md");
    assert_no_legacy_vocabulary("CHANGELOG.md", &changelog);

    assert!(
        changelog.contains("0.1.0"),
        "CHANGELOG.md should have a v0.1.0 entry"
    );
    for required in [
        "Reality",
        "rlt",
        "Reality Shift",
        "Skill",
        "Rule",
        "Workspace",
        "Projection",
        "Adoption",
    ] {
        assert!(
            changelog.contains(required),
            "CHANGELOG.md should mention '{required}'"
        );
    }
    assert!(
        !changelog.contains("## [0.0"),
        "CHANGELOG.md should not invent pre-0.1 release history"
    );
}
