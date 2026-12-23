mod common;

use common::{
    assert_forbidden_terms_absent, assert_in_order, assert_no_legacy_vocabulary, read_at_root,
    root, ADR_0006_PATH, ADR_0007_PATH, ADR_0008_PATH, ADR_0009_PATH, ADR_0010_PATH, AGENT_TARGETS,
    AUTO_UPDATE_CONFIG_FILE, AUTO_UPDATE_FORCE_ENV, CANONICAL_INSTALL_COMMAND,
    GLOBAL_SCOPE_OFF_COMMAND, GLOBAL_SCOPE_RESTORE_COMMAND, GLOBAL_SCOPE_SHIFT_COMMAND,
    GLOBAL_SCOPE_STATUS_COMMAND, LEGACY_MANIFEST_IMPORT_PHRASES, MANIFEST_ALIAS_FLAG,
    MANIFEST_CREATE_DISCOVERY_COMMAND, MANIFEST_CREATE_FROM_FILE_COMMAND, MANIFEST_EXPORT_COMMAND,
    MANIFEST_EXPORT_WORK_COMMAND, MANIFEST_REPLACE_COMMAND, MANIFEST_REPLACE_SHIFT_COMMAND,
    MANIFEST_SHIFT_COMMAND, NO_AUTO_UPDATE_ENV, OBSOLETE_DOC_TERMS, PLANNED_PAGES_URL,
    PLANNED_REPO_URL, PLUGIN_LIST_COMMAND, PLUGIN_LOCAL_COMMAND, PLUGIN_PSTACK_COMMAND,
    PLUGIN_REMOVE_COMMAND, PLUGIN_UPDATE_COMMAND, PSTACK_MODELS_RULE_COMMAND, QUICKSTART_COMMANDS,
    RELEASE_BASE_URL_ENV, REMOVED_GLOBAL_COMMANDS, SKILLMD_API_BASE, SKILLMD_API_BASE_ENV,
    SKILLMD_INSTALL_COMMAND, SKILLMD_PROVIDER_ID, SKILL_PROVIDER_TERM, SUBAGENT_ADD_COMMAND,
    SUBAGENT_LIST_COMMAND, SUBAGENT_REMOVE_COMMAND,
};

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
fn cargo_metadata_declares_package_identity_and_distribution_links() {
    let raw = read_at_root("Cargo.toml");
    let cargo: toml::Value = toml::from_str(&raw).expect("Cargo.toml should parse");
    let package = &cargo["package"];

    assert_eq!(package["name"].as_str(), Some("reality"));
    assert_eq!(package["version"].as_str(), Some("0.3.0"));
    assert_eq!(package["publish"].as_bool(), Some(false));
    assert_eq!(package["license"].as_str(), Some("MIT OR Apache-2.0"));
    assert_eq!(
        package["authors"].as_array().map(|items| items
            .iter()
            .filter_map(toml::Value::as_str)
            .collect::<Vec<_>>()),
        Some(vec!["Otavio Abreu"])
    );
    assert_eq!(package["repository"].as_str(), Some(PLANNED_REPO_URL));
    assert_eq!(package["homepage"].as_str(), Some(PLANNED_PAGES_URL));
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
fn readme_presents_cross_vendor_model_quickstart_install_and_license() {
    let readme = read_at_root("README.md");
    assert_no_legacy_vocabulary("README.md", &readme);
    let mut forbidden: Vec<&str> = REMOVED_GLOBAL_COMMANDS.to_vec();
    forbidden.extend(LEGACY_MANIFEST_IMPORT_PHRASES);
    forbidden.extend(OBSOLETE_DOC_TERMS);
    forbidden.extend([
        "brew install",
        "homebrew",
        "pinned provenance",
        "pinned `content_hash`",
        "pinned `commit`",
        "rlt-<slug>",
    ]);
    assert_forbidden_terms_absent("README.md", &readme, &forbidden);

    for required in [
        CANONICAL_INSTALL_COMMAND,
        PLANNED_REPO_URL,
        PLANNED_PAGES_URL,
        QUICKSTART_COMMANDS[0],
        QUICKSTART_COMMANDS[1],
        QUICKSTART_COMMANDS[2],
        "rlt install ./skills/my-skill",
        "rlt packages --reality personal",
        "--reality",
        "--target",
        "--global",
        "Current Reality",
        "Global Scope",
        "rlt shift work --global",
        "rlt install owner/repo --global",
        "Workspace-only",
        "AGENTS.override.md",
        GLOBAL_SCOPE_SHIFT_COMMAND,
        GLOBAL_SCOPE_STATUS_COMMAND,
        GLOBAL_SCOPE_OFF_COMMAND,
        GLOBAL_SCOPE_RESTORE_COMMAND,
        "Reality Manifest",
        MANIFEST_EXPORT_COMMAND,
        MANIFEST_EXPORT_WORK_COMMAND,
        MANIFEST_CREATE_DISCOVERY_COMMAND,
        MANIFEST_CREATE_FROM_FILE_COMMAND,
        MANIFEST_REPLACE_COMMAND,
        MANIFEST_SHIFT_COMMAND,
        MANIFEST_REPLACE_SHIFT_COMMAND,
        MANIFEST_ALIAS_FLAG,
        "silent alias",
        "--name",
        "--replace",
        "--shift",
        "--from-file",
        "--from",
        "schema_version = 2",
        "[[sources]]",
        "[[skills]]",
        "[[rules]]",
        "[[subagents]]",
        "kind = \"manual\"",
        "kind = \"editable\"",
        "kind = \"source\"",
        "kind = \"git\"",
        "kind = \"plugin\"",
        "kind = \"provider\"",
        "provider = \"skillmd\"",
        "locator = \"owner/name\"",
        "source = \"",
        "origin",
        "path",
        "content",
        "git_ref",
        "subpath",
        "components",
        "created_at",
        "resolved_path",
        "ordinary binary assets",
        "preserved without network access",
        SKILL_PROVIDER_TERM,
        SKILLMD_PROVIDER_ID,
        SKILLMD_INSTALL_COMMAND,
        "verified",
        "license",
        "audit",
        "security",
        "dependencies",
        "closed",
        "telemetry",
        "read-only",
        "unversioned",
        SKILLMD_API_BASE,
        SKILLMD_API_BASE_ENV,
        "no separate trust prompt",
        "structural validation",
        "non-destructive",
        "ADR-0009",
        "ADR-0010",
        "0001–0010",
        "Auto-Update",
        "24 hours",
        "re-executes",
        "atomic",
        "best-effort",
        "silent",
        "CI",
        "--quiet",
        "--json",
        "debug builds",
        "dist-manifest.json",
        "reality-<target>.tar.xz",
        "tar -xJf",
        "with xz support",
        "regular executable file",
        "no checksum token",
        "No POSIX shell",
        ".sha256",
        "sha256.sum",
        "SHA-256",
        "cryptographic signatures",
        "no authentication",
        "update-check.json",
        "update.lock",
        "four prebuilt Linux and macOS targets",
        "v0.3.0",
        "v0.2.0",
        "v0.1.0",
        AUTO_UPDATE_CONFIG_FILE,
        "auto_update = false",
        "Git repository root",
        "filesystem root",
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
        "Subagent",
        "Source",
        "Plugin Source",
        "Agent Target",
        "Manual",
        "External",
        "immutable snapshot",
        "shared latest",
        "registry.json",
        "offline-fallback",
        "cached snapshot",
        "no cached snapshot",
        "rollback",
        "provenance",
        "revision",
        "snapshot_hash",
        "lifecycle",
        "<slug>.md",
        "rlt rule add",
        "rlt rule list",
        "rlt rule remove",
        SUBAGENT_ADD_COMMAND,
        SUBAGENT_LIST_COMMAND,
        SUBAGENT_REMOVE_COMMAND,
        "rlt subagent add",
        "frontmatter",
        "developer_instructions",
        PLUGIN_PSTACK_COMMAND,
        PLUGIN_LOCAL_COMMAND,
        PLUGIN_LIST_COMMAND,
        PLUGIN_UPDATE_COMMAND,
        PLUGIN_REMOVE_COMMAND,
        PSTACK_MODELS_RULE_COMMAND,
        "--subpath",
        "--ref",
        "--component",
        "plugin.json",
        ".cursor-plugin/plugin.json",
        ".claude-plugin/plugin.json",
        "pstack",
        "60 Skills",
        "poteto-agent",
        "comment-sicko",
        "pstack-models.md",
        "pstack-target-adapters.md",
        "vendor-specific",
        "normalized",
        "marketplace",
        ".agents/skills/<name>/",
        ".agents/rules/<slug>.md",
        ".agents/agents/<name>.md",
        ".claude/skills/<name>/",
        ".claude/rules/<slug>.md",
        ".claude/agents/<name>.md",
        ".codex/agents/<name>.toml",
        ".gemini/agents/<name>.md",
        ".deepseek/agents/<name>.md",
        ".cursor/agents/<name>.md",
        "shared-path deduplication",
        "status",
        "doctor",
        "packages",
        "no backward compatibility",
        "latest `rlt`",
    ] {
        assert!(
            readme.contains(required),
            "README.md should contain '{required}'"
        );
    }
    for required in [
        format!("{NO_AUTO_UPDATE_ENV}=1"),
        format!("{AUTO_UPDATE_FORCE_ENV}=1"),
        RELEASE_BASE_URL_ENV.to_string(),
    ] {
        assert!(
            readme.contains(required.as_str()),
            "README.md should contain '{required}'"
        );
    }
    assert!(
        !readme.contains("0001–0008") && !readme.contains("0001–0007"),
        "README.md should advertise the ADR range through 0010"
    );
    for target in AGENT_TARGETS {
        assert!(
            readme.contains(target),
            "README.md should document built-in Agent Target '{target}'"
        );
    }
    assert_in_order(
        "README.md",
        &readme,
        &[
            QUICKSTART_COMMANDS[0],
            QUICKSTART_COMMANDS[1],
            QUICKSTART_COMMANDS[2],
        ],
    );
    assert_in_order(
        "README.md",
        &readme,
        &[
            MANIFEST_EXPORT_WORK_COMMAND,
            MANIFEST_CREATE_DISCOVERY_COMMAND,
            MANIFEST_CREATE_FROM_FILE_COMMAND,
            MANIFEST_REPLACE_COMMAND,
            MANIFEST_SHIFT_COMMAND,
        ],
    );
    assert_in_order(
        "README.md",
        &readme,
        &[
            "schema_version = 2",
            "[[sources]]",
            "[[skills]]",
            "[[rules]]",
            "[[subagents]]",
        ],
    );
    assert!(
        readme.contains("<picture>") && readme.contains("prefers-color-scheme: dark"),
        "README.md should use theme-adaptive <picture> brand assets"
    );
    for asset in [
        "docs/assets/readme-hero-light.png",
        "docs/assets/readme-hero-dark.png",
        "docs/assets/readme-diagram-light.png",
        "docs/assets/readme-diagram-dark.png",
    ] {
        assert!(
            readme.contains(asset),
            "README.md should reference brand asset '{asset}'"
        );
        let path = root().join(asset);
        assert!(
            path.is_file(),
            "README.md brand asset should exist: {}",
            path.display()
        );
    }
    for markup in [
        "alt=\"Reality — Every project, its own Reality.",
        "alt=\"Diagram:",
        "actions/workflows/ci.yml/badge.svg",
        "license-MIT-1a46ff",
        "license-Apache%202.0-0b0d12",
    ] {
        assert!(
            readme.contains(markup),
            "README.md should contain branded element '{markup}'"
        );
    }
}

#[test]
fn contributing_explains_build_checks_hermetic_tests_and_domain_docs() {
    let contributing = read_at_root("CONTRIBUTING.md");
    assert_no_legacy_vocabulary("CONTRIBUTING.md", &contributing);
    let mut forbidden: Vec<&str> = REMOVED_GLOBAL_COMMANDS.to_vec();
    forbidden.extend(LEGACY_MANIFEST_IMPORT_PHRASES);
    forbidden.extend(OBSOLETE_DOC_TERMS);
    assert_forbidden_terms_absent("CONTRIBUTING.md", &contributing, &forbidden);

    for required in [
        "cargo build",
        "cargo test",
        "cargo fmt --check",
        "cargo clippy -- -D warnings",
        "hermetic",
        "GLOSSARY.md",
        "docs/adr/",
        "GitHub Issues",
        "TestEnv",
        "assert_cmd",
        "install.sh",
        "static",
        "Current Reality",
        "Global Scope",
        "Reality Manifest",
        "Subagent",
        "Source",
        "Plugin Source",
        "0006",
        "0007",
        "0008",
        "0009",
        "0010",
        "0001–0010",
        "ADR-0008",
        "ADR-0009",
        "ADR-0010",
        "Auto-Update",
        "tests/auto_update.rs",
        "tests/common/fake_release.rs",
        "tests/common/host_tools.rs",
        "isolated `PATH`",
        "host `tar`, `xz`, and `sh`",
        "RLT_AUTO_UPDATE_FORCE=1",
        "RLT_RELEASE_BASE_URL",
        "RLT_NO_AUTO_UPDATE",
        "copied",
        "pseudo-terminal",
        "fake release server",
        "Skill Provider",
        "SkillMD",
        "skillmd:",
        SKILLMD_API_BASE_ENV,
        "tests/common/fake_skillmd.rs",
        "tests/target_adapters.rs",
        "tests/subagents.rs",
        "tests/source_lifecycle.rs",
        "tests/plugin_sources.rs",
        "tests/common/plugin_fixture.rs",
        "pstack",
        "bare Git",
        "getting-started",
        "target matrix",
    ] {
        assert!(
            contributing.contains(required),
            "CONTRIBUTING.md should contain '{required}'"
        );
    }
    assert!(
        !contributing.contains("0001–0008")
            && !contributing.contains("0001–0007")
            && !contributing.contains("0001–0006")
            && !contributing.contains("0001–0005"),
        "CONTRIBUTING.md should advertise the ADR range through 0010"
    );
}

#[test]
fn operational_docs_point_issue_tracker_at_current_repository() {
    for (name, content) in [
        ("AGENTS.md", read_at_root("AGENTS.md")),
        ("CONTRIBUTING.md", read_at_root("CONTRIBUTING.md")),
        (
            "docs/agents/issue-tracker.md",
            read_at_root("docs/agents/issue-tracker.md"),
        ),
    ] {
        assert!(
            content.contains("otavioabreu27/reality"),
            "{name} should point operational issue tracking at the current repository"
        );
    }
}

#[test]
fn changelog_records_releases_and_unreleased_cross_vendor_model() {
    let changelog = read_at_root("CHANGELOG.md");
    assert_no_legacy_vocabulary("CHANGELOG.md", &changelog);
    let mut forbidden: Vec<&str> = REMOVED_GLOBAL_COMMANDS.to_vec();
    forbidden.extend(LEGACY_MANIFEST_IMPORT_PHRASES);
    assert_forbidden_terms_absent("CHANGELOG.md", &changelog, &forbidden);

    let unreleased = changelog
        .find("## [Unreleased]")
        .expect("CHANGELOG.md should have an Unreleased section");
    let v0_3 = changelog
        .find("## [0.3.0] - 2026-12-23")
        .expect("CHANGELOG.md should have a dated 0.3.0 release section");
    let v0_2 = changelog
        .find("## [0.2.0] - 2026-12-22")
        .expect("CHANGELOG.md should have a 0.2.0 release section");
    let v0_1 = changelog
        .find("## [0.1.0] - 2026-12-21")
        .expect("CHANGELOG.md should keep its 0.1.0 release section");
    assert!(
        unreleased < v0_3 && v0_3 < v0_2 && v0_2 < v0_1,
        "CHANGELOG.md should list Unreleased before 0.3.0 before 0.2.0 before 0.1.0"
    );
    assert!(
        !changelog.contains("## [0.0"),
        "CHANGELOG.md should not invent pre-0.1 release history"
    );
    assert!(
        changelog[unreleased + "## [Unreleased]".len()..v0_3]
            .trim()
            .is_empty(),
        "CHANGELOG.md should leave an empty Unreleased section above 0.3.0"
    );

    let section = &changelog[v0_3..v0_2];
    assert_forbidden_terms_absent("CHANGELOG.md 0.3.0", section, &OBSOLETE_DOC_TERMS);
    for required in [
        "Agent Target",
        "agents",
        "claude",
        "codex",
        "gemini",
        "deepseek",
        "cursor",
        "Subagent",
        "rlt subagent add",
        "rlt subagent list",
        "rlt subagent remove",
        "name",
        "description",
        "Markdown",
        "TOML",
        "developer_instructions",
        "AGENTS.override.md",
        "<slug>.md",
        "--name",
        "--target",
        "schema_version = 2",
        "no backward compatibility",
        "manual",
        "editable",
        "external",
        "Source",
        "External Source",
        "Plugin Source",
        "[[sources]]",
        "shared latest",
        "rlt shift",
        "rlt update",
        "rlt plugin add",
        "rlt plugin list",
        "rlt plugin remove",
        "rlt plugin update",
        "--subpath",
        "--ref",
        "--component",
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
        "immutable snapshot",
        "offline",
        "cached snapshot",
        "no cached snapshot",
        "rollback",
        "structural validation",
        "user-owned trust",
        "read-only",
        "ADR-0009",
        "ADR-0010",
        "glossary",
        "contract tests",
    ] {
        assert!(
            section.contains(required),
            "CHANGELOG.md 0.3.0 section should mention '{required}'"
        );
    }

    // Released sections keep their historical identity and Auto-Update record.
    let v0_2_section = &changelog[v0_2..v0_1];
    for required in [
        SKILL_PROVIDER_TERM,
        SKILLMD_PROVIDER_ID,
        SKILLMD_INSTALL_COMMAND,
        "Auto-Update",
        "24 hours",
        "RLT_NO_AUTO_UPDATE=1",
        "auto_update = false",
        AUTO_UPDATE_CONFIG_FILE,
        "RLT_AUTO_UPDATE_FORCE=1",
        "RLT_RELEASE_BASE_URL",
        "dist-manifest.json",
        "reality-<target>.tar.xz",
        "tar -xJf",
        "with xz support",
        "update-check.json",
        "update.lock",
        "ADR-0008",
    ] {
        assert!(
            v0_2_section.contains(required),
            "CHANGELOG.md 0.2.0 section should mention '{required}'"
        );
    }
    for required in [
        "Reality",
        "rlt",
        "Reality Shift",
        "Skill",
        "Rule",
        "Workspace",
        "Projection",
        "Adoption",
        "Current Reality",
        "Global Scope",
        "Reality Manifest",
        MANIFEST_EXPORT_COMMAND,
        MANIFEST_CREATE_DISCOVERY_COMMAND,
        MANIFEST_CREATE_FROM_FILE_COMMAND,
        MANIFEST_REPLACE_SHIFT_COMMAND,
        MANIFEST_ALIAS_FLAG,
        "--replace",
        "--shift",
        "--name",
        GLOBAL_SCOPE_SHIFT_COMMAND,
        GLOBAL_SCOPE_STATUS_COMMAND,
        GLOBAL_SCOPE_OFF_COMMAND,
        GLOBAL_SCOPE_RESTORE_COMMAND,
    ] {
        assert!(
            v0_1_section_contains(&changelog, v0_1, required),
            "CHANGELOG.md history should mention '{required}'"
        );
    }
}

fn v0_1_section_contains(changelog: &str, start: usize, needle: &str) -> bool {
    changelog[start..].contains(needle)
}

fn definition_section<'a>(glossary: &'a str, term: &str) -> &'a str {
    let header = format!("**{term}**:");
    let start = glossary
        .find(&header)
        .unwrap_or_else(|| panic!("GLOSSARY.md should define {term}"));
    let rest = &glossary[start + header.len()..];
    let end = rest.find("\n\n").unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn glossary_defines_current_reality_and_global_scope_without_implementation_details() {
    let glossary = read_at_root("GLOSSARY.md");

    let current_reality = definition_section(&glossary, "Current Reality");
    assert!(
        current_reality.contains("Reality")
            && current_reality.contains("Workspace")
            && current_reality.contains("Global Scope"),
        "Current Reality should describe the default target of a Workspace and the Global Scope"
    );
    let global_scope = definition_section(&glossary, "Global Scope");
    assert!(
        global_scope.contains("Reality")
            && global_scope.contains("Agent Target")
            && global_scope.contains("Subagent"),
        "Global Scope should describe the machine-wide projection of a Reality"
    );
    let reality_shift = definition_section(&glossary, "Reality Shift");
    assert!(
        reality_shift.contains("Workspace") && reality_shift.contains("Global Scope"),
        "Reality Shift should cover both Workspace and Global Scope activation"
    );

    assert!(
        glossary.matches("_Avoid_:").count() >= 18,
        "GLOSSARY.md should keep an _Avoid_ list for every canonical term"
    );
    for implementation_detail in [
        "rlt ",
        "--global",
        "--reality",
        "rlt global use",
        "rlt global off",
    ] {
        assert!(
            !glossary.contains(implementation_detail),
            "GLOSSARY.md must stay free of implementation detail '{implementation_detail}'"
        );
    }
}

#[test]
fn glossary_defines_subagent_manual_external_source_and_plugin_source() {
    let glossary = read_at_root("GLOSSARY.md");

    let reality = definition_section(&glossary, "Reality");
    assert!(
        reality.contains("Skill") && reality.contains("Rule") && reality.contains("Subagent"),
        "Reality should be redefined around Skills, Rules, and Subagents"
    );
    let manifest = definition_section(&glossary, "Reality Manifest");
    assert!(
        manifest.contains("Subagent") && manifest.contains("Source"),
        "Reality Manifest should include Subagents and Sources"
    );
    let projection = definition_section(&glossary, "Projection");
    assert!(
        projection.contains("Subagent"),
        "Projection should include Subagents"
    );

    let subagent = definition_section(&glossary, "Subagent");
    for required in [
        "Reality",
        "Agent Target",
        "native",
        "description",
        "instruction",
        "Skill",
        "Rule",
        "_Avoid_:",
    ] {
        assert!(
            subagent.contains(required),
            "Subagent glossary definition should contain '{required}'"
        );
    }
    for implementation_detail in [
        "rlt ",
        "Markdown",
        "frontmatter",
        "content_hash",
        "kind =",
        "TOML",
        ".agents",
    ] {
        assert!(
            !subagent.contains(implementation_detail),
            "Subagent glossary definition must stay free of implementation detail '{implementation_detail}'"
        );
    }

    let manual = definition_section(&glossary, "Manual Content");
    assert!(
        manual.contains("Skill")
            && manual.contains("Rule")
            && manual.contains("Subagent")
            && manual.contains("editable")
            && manual.contains("Source"),
        "Manual Content should describe user-owned editable content"
    );
    let external = definition_section(&glossary, "External Content");
    assert!(
        external.contains("Source")
            && external.contains("immutable")
            && external.contains("latest")
            && external.contains("Skill")
            && external.contains("Rule")
            && external.contains("Subagent"),
        "External Content should describe immutable snapshots tracking shared latest"
    );
    let source = definition_section(&glossary, "Source");
    for required in [
        "external",
        "repository",
        "bundle",
        "service",
        "Reality",
        "Subagent",
        "immutable",
        "latest",
        "_Avoid_:",
    ] {
        assert!(
            source.contains(required),
            "Source glossary definition should contain '{required}'"
        );
    }
    for implementation_detail in ["rlt ", "registry.json", "kind =", "content_hash", "XDG"] {
        assert!(
            !source.contains(implementation_detail),
            "Source glossary definition must stay free of implementation detail '{implementation_detail}'"
        );
    }
    let plugin = definition_section(&glossary, "Plugin Source");
    for required in [
        "Source", "bundle", "Skill", "Rule", "Subagent", "manifest", "install", "refresh",
        "_Avoid_:",
    ] {
        assert!(
            plugin.contains(required),
            "Plugin Source glossary definition should contain '{required}'"
        );
    }
    for implementation_detail in ["rlt ", "plugin.json", "--subpath", "kind ="] {
        assert!(
            !plugin.contains(implementation_detail),
            "Plugin Source glossary definition must stay free of implementation detail '{implementation_detail}'"
        );
    }
}

#[test]
fn glossary_defines_skill_provider_with_avoid_notes_and_no_implementation_details() {
    let glossary = read_at_root("GLOSSARY.md");
    let skill_provider = definition_section(&glossary, "Skill Provider");
    for required in [
        "external service or protocol",
        "Skill",
        "explicit request",
        "provenance",
        "shared latest",
        "SkillMD",
        "_Avoid_:",
        "Registry",
        "marketplace",
        "Skill Store",
    ] {
        assert!(
            skill_provider.contains(required),
            "Skill Provider glossary definition should contain '{required}'"
        );
    }
    for implementation_detail in [
        "rlt ",
        "skillmd:",
        "content_hash",
        "--allow-untrusted",
        "kind =",
        "api.skillmd.com",
    ] {
        assert!(
            !skill_provider.contains(implementation_detail),
            "Skill Provider glossary definition must stay free of implementation detail '{implementation_detail}'"
        );
    }
    assert!(
        definition_section(&glossary, "Skill Store").contains("_Avoid_: Registry, marketplace"),
        "Skill Store should keep avoiding Registry and marketplace so it stays distinct from Skill Provider"
    );
}

#[test]
fn glossary_defines_reality_manifest_concisely_without_implementation_details() {
    let glossary = read_at_root("GLOSSARY.md");
    let manifest = definition_section(&glossary, "Reality Manifest");
    for required in [
        "Reality",
        "Skill",
        "Rule",
        "Subagent",
        "Source",
        "Workspace",
        "machine",
        "_Avoid_:",
        "lockfile",
    ] {
        assert!(
            manifest.contains(required),
            "Reality Manifest glossary definition should contain '{required}'"
        );
    }
    for implementation_detail in [
        "rlt ",
        "reality.toml",
        "TOML",
        "--from-file",
        "--replace",
        "--shift",
        "--file",
        "local-store",
        "schema_version",
        "[[sources]]",
    ] {
        assert!(
            !manifest.contains(implementation_detail),
            "Reality Manifest glossary definition must stay free of implementation detail '{implementation_detail}'"
        );
    }
}

#[test]
fn adr_0002_uses_reality_manifest_flow_and_subagents_without_legacy_wording() {
    let adr2 = read_at_root("docs/adr/0002-closed-realities-without-runtime-inheritance.md");
    assert_no_legacy_vocabulary("ADR-0002", &adr2);
    for required in [
        "extends",
        "--from",
        "Reality Manifest",
        MANIFEST_CREATE_FROM_FILE_COMMAND,
        MANIFEST_CREATE_DISCOVERY_COMMAND,
        "ADR-0006",
        "Subagent",
        "Source",
    ] {
        assert!(
            adr2.contains(required),
            "ADR-0002 should contain '{required}'"
        );
    }
    for stale in ["exported manifest file", "(`--file`)"] {
        assert!(
            !adr2.contains(stale),
            "ADR-0002 should not keep legacy manifest wording '{stale}'"
        );
    }
}

#[test]
fn adr_0006_records_schema_v2_portable_manifest_decisions_and_rejected_alternatives() {
    let adr6 = read_at_root(ADR_0006_PATH);
    assert_no_legacy_vocabulary("ADR-0006", &adr6);
    let mut forbidden: Vec<&str> = REMOVED_GLOBAL_COMMANDS.to_vec();
    forbidden.extend(OBSOLETE_DOC_TERMS);
    assert_forbidden_terms_absent("ADR-0006", &adr6, &forbidden);
    for required in [
        "Reality Manifest",
        "reality.toml",
        "source manifest",
        "bundle",
        "schema_version = 2",
        "sources",
        "skills",
        "rules",
        "subagents",
        "manual",
        "editable",
        "source",
        "kind = \"manual\"",
        "kind = \"editable\"",
        "kind = \"source\"",
        "kind = \"git\"",
        "kind = \"provider\"",
        "kind = \"plugin\"",
        "origin",
        "path",
        "content",
        "source",
        "provider",
        "locator",
        "Skill Provider",
        "ADR-0007",
        "ADR-0009",
        "ADR-0010",
        "preserved without network access",
        "fails clearly when shared snapshot content is missing",
        "inline",
        "created_at",
        "resolved_path",
        "Skill Store",
        "Projection",
        "Global Scope",
        MANIFEST_EXPORT_WORK_COMMAND,
        "stdout",
        MANIFEST_CREATE_FROM_FILE_COMMAND,
        MANIFEST_ALIAS_FLAG,
        "silent alias",
        MANIFEST_CREATE_DISCOVERY_COMMAND,
        "--name",
        "--replace",
        "--shift",
        "desired state",
        "Git repository root",
        "filesystem root",
        "single file",
        "lockfile",
        "Bundle manual content",
        "Separate lockfile",
        "separate sync/apply command",
        "Auto-shift",
        "`--force` as an alias",
        "ADR-0002",
        "--from",
        "no backward compatibility",
        "`--file` accepts the portable schema only",
    ] {
        assert!(
            adr6.contains(required),
            "ADR-0006 should contain '{required}'"
        );
    }
    for obsolete_promise in [
        "pinned provenance",
        "pinned `content_hash`",
        "pinned `commit`",
        "Pinning is single file",
        "allows `content_hash` pins",
    ] {
        assert!(
            !adr6.contains(obsolete_promise),
            "ADR-0006 should not document obsolete pinning promise '{obsolete_promise}'"
        );
    }
}

#[test]
fn adr_0007_records_skill_provider_strategy_skillmd_and_shared_latest() {
    let adr7 = read_at_root(ADR_0007_PATH);
    assert_no_legacy_vocabulary("ADR-0007", &adr7);
    let mut forbidden: Vec<&str> = REMOVED_GLOBAL_COMMANDS.to_vec();
    forbidden.extend(OBSOLETE_DOC_TERMS);
    assert_forbidden_terms_absent("ADR-0007", &adr7, &forbidden);
    for required in [
        "Skill Provider",
        "SkillMD",
        "provider-neutral",
        "strategy",
        "adapter",
        "[[sources]]",
        "kind = \"provider\"",
        "provider",
        "locator",
        "content_hash",
        "name",
        "description",
        "unknown fields",
        SKILLMD_API_BASE,
        "/api/skills/<owner>/<name>",
        "/bundle?format=json",
        "unversioned",
        SKILLMD_API_BASE_ENV,
        "GET",
        "POST",
        "telemetry",
        "authentication",
        "200 files",
        "20 MB",
        "traversal",
        "symlink",
        "binary",
        "ordinary binary assets",
        "safe relative path names may include",
        "blank/whitespace-only flags are ignored",
        "SKILL.md",
        "SHA-256",
        "provenance",
        "verified",
        "license",
        "ai_audit_verdict",
        "security_flags",
        "dependencies",
        "closed",
        "ADR-0002",
        "ADR-0006",
        "ADR-0010",
        "no separate trust prompt",
        "warning",
        "shared latest",
        "rlt shift",
        "rlt update",
        "rollback",
        "up to date",
        "description override",
        "refusing to rename",
        "garbage collection",
        "offline",
        "## Considered Options",
        "## Consequences",
        "Hard-code SkillMD",
        "dedicated SkillMD kind",
        "Auto-install",
    ] {
        assert!(
            adr7.contains(required),
            "ADR-0007 should contain '{required}'"
        );
    }
}

#[test]
fn adr_0008_records_auto_update_behavior_gates_and_tradeoffs() {
    let adr8 = read_at_root(ADR_0008_PATH);
    assert_no_legacy_vocabulary("ADR-0008", &adr8);
    assert_forbidden_terms_absent("ADR-0008", &adr8, &REMOVED_GLOBAL_COMMANDS);
    for required in [
        "Auto-Update",
        "24 hours",
        "86400",
        AUTO_UPDATE_CONFIG_FILE,
        "auto_update = false",
        "RLT_NO_AUTO_UPDATE",
        "RLT_AUTO_UPDATE_FORCE=1",
        "RLT_SELF_UPDATED=1",
        "RLT_RELEASE_BASE_URL",
        "https://github.com/otavioabreu27/reality",
        "releases/latest/download/dist-manifest.json",
        "announcement_tag",
        "prerelease",
        "x86_64-unknown-linux-musl",
        "aarch64-unknown-linux-musl",
        "aarch64-apple-darwin",
        "x86_64-apple-darwin",
        "reality-<target>.tar.xz",
        "rustls",
        "redirect",
        "timeouts",
        "size",
        ".sha256",
        "sha256.sum",
        "64",
        "hex",
        "SHA-256",
        "tar -xJf",
        "with xz support",
        "regular executable file",
        "executable bit",
        "canonical shape",
        "future timestamps",
        "no checksum token",
        "atomic rename",
        "read-only",
        "re-exec",
        "silent",
        "best-effort",
        "update-check.json",
        "update.lock",
        "last_checked",
        "copied",
        "fake release server",
        "PTY",
        "RLT_AUTO_UPDATE_FORCE",
        "isolated `PATH`",
        "tests/common/host_tools.rs",
        "no signatures",
        "GitHub API",
        "rate limit",
        "raw binary",
        "delta",
        "release workflow",
        "v0.3.0",
        "v0.2.0",
        "v0.1.0",
        "ADR-0007",
        "ADR-0009",
        "ADR-0010",
        "0001–0010",
        "quiet",
        "JSON",
        "debug",
        "CI",
        "stderr",
        "prompt",
        "--help",
        "--version",
        "no authentication",
        "POST",
        "telemetry",
        "## Considered Options",
        "## Consequences",
    ] {
        assert!(
            adr8.contains(required),
            "ADR-0008 should contain '{required}'"
        );
    }
    assert!(
        !adr8.contains("no runtime tool dependencies"),
        "ADR-0008 must acknowledge the host tar/xz extraction requirement"
    );
    assert!(
        adr8.contains("v0.2.0 and the current `v0.3.0` temporarily publish")
            && adr8.contains("v0.2.0 temporarily published"),
        "ADR-0008 should preserve the historical v0.2.0 Linux-only scope while stating v0.3.0 does the same"
    );
}

#[test]
fn adr_0004_preserves_historical_v0_2_0_linux_only_scope() {
    let adr4 = read_at_root("docs/adr/0004-release-distribution-strategy.md");
    assert!(
        adr4.contains("v0.2.0 and the current `v0.3.0` temporarily publish"),
        "ADR-0004 should preserve the historical v0.2.0 Linux-only scope while stating v0.3.0 does the same"
    );
}

#[test]
fn adr_0009_records_cross_vendor_adapters_and_first_class_subagents() {
    let adr9 = read_at_root(ADR_0009_PATH);
    assert_no_legacy_vocabulary("ADR-0009", &adr9);
    let mut forbidden: Vec<&str> = REMOVED_GLOBAL_COMMANDS.to_vec();
    forbidden.extend(OBSOLETE_DOC_TERMS);
    assert_forbidden_terms_absent("ADR-0009", &adr9, &forbidden);
    for required in [
        "Agent Target",
        "adapter",
        "registry",
        "agents",
        "claude",
        "codex",
        "gemini",
        "deepseek",
        "cursor",
        ".agents/skills/<name>/",
        ".agents/rules/<slug>.md",
        ".agents/agents/<name>.md",
        ".claude/skills/<name>/",
        ".claude/rules/<slug>.md",
        ".claude/agents/<name>.md",
        ".codex/agents/<name>.toml",
        ".gemini/agents/<name>.md",
        ".deepseek/agents/<name>.md",
        ".cursor/agents/<name>.md",
        "AGENTS.override.md",
        "AGENTS.md",
        "developer_instructions",
        "Markdown",
        "TOML",
        "Subagent",
        "name",
        "description",
        "instruction",
        "frontmatter",
        "vendor-specific",
        "normalized",
        "dropped",
        "rlt subagent add",
        "rlt subagent list",
        "rlt subagent remove",
        "--editable",
        "--name",
        "--reality",
        "--global",
        "--target",
        "shared-path deduplication",
        ".git/info/exclude",
        "non-destructive",
        "<slug>.md",
        "collision",
        "schema",
        "Manifest",
        "ADR-0006",
        "ADR-0010",
        "no backward compatibility",
        "## Considered Options",
        "## Consequences",
    ] {
        assert!(
            adr9.contains(required),
            "ADR-0009 should contain '{required}'"
        );
    }
}

#[test]
fn adr_0010_records_shared_source_lifecycle_plugins_pstack_and_trust() {
    let adr10 = read_at_root(ADR_0010_PATH);
    assert_no_legacy_vocabulary("ADR-0010", &adr10);
    let mut forbidden: Vec<&str> = REMOVED_GLOBAL_COMMANDS.to_vec();
    forbidden.extend(OBSOLETE_DOC_TERMS);
    assert_forbidden_terms_absent("ADR-0010", &adr10, &forbidden);
    for required in [
        "Source",
        "External Content",
        "Manual Content",
        "manual",
        "editable",
        "external",
        "immutable snapshot",
        "shared latest",
        "registry",
        "$XDG_DATA_HOME/reality/sources/registry.json",
        "$XDG_DATA_HOME/reality/store",
        "rlt shift",
        "rlt update",
        "rlt plugin add",
        "rlt plugin list",
        "rlt plugin remove",
        "rlt plugin update",
        "install",
        "uninstall",
        "refresh",
        "--subpath",
        "--ref",
        "--component",
        "--reality",
        "--global",
        "plugin.json",
        ".cursor-plugin/plugin.json",
        ".claude-plugin/plugin.json",
        "skills/",
        "agents/",
        "rules/",
        "Plugin Source",
        "pstack",
        "60 Skills",
        "poteto-agent",
        "comment-sicko",
        "pstack-models.md",
        "pstack-target-adapters.md",
        "manual",
        "Claude marketplace",
        "reconcile",
        "atomic",
        "rollback",
        "offline",
        "cached snapshot",
        "no cached snapshot",
        "validation",
        "integrity",
        "no separate trust prompt",
        "user-owned trust",
        "structural validation",
        "non-destructive",
        "schema_version = 2",
        "no backward compatibility",
        "latest `rlt`",
        "ADR-0006",
        "ADR-0007",
        "ADR-0009",
        "## Considered Options",
        "## Consequences",
    ] {
        assert!(
            adr10.contains(required),
            "ADR-0010 should contain '{required}'"
        );
    }
}

#[test]
fn adr_0005_records_two_scope_model_and_removed_global_commands_are_aligned() {
    let adr5 = read_at_root("docs/adr/0005-current-reality-and-global-scope.md");
    for required in [
        "Current Reality",
        "Global Scope",
        "rlt shift <reality> --global",
        "rlt off --global",
        "rlt global restore",
        "rlt global use",
        "rlt global off",
        "separate global Skill store",
        "install-only",
        "ADR-0001",
        "ADR-0006",
        "empty",
        "backward-compatible",
        "collisions",
        "Workspace-only",
        "AGENTS.override.md",
        "Subagent",
        "--shift",
        "by default",
    ] {
        assert!(
            adr5.contains(required),
            "ADR-0005 should contain '{required}'"
        );
    }
    assert!(
        !adr5.contains("rlt create` still only creates a Reality and never shifts a scope"),
        "ADR-0005 should reflect the opt-in --shift flag on create"
    );

    let adr1 = read_at_root("docs/adr/0001-workspace-projection-over-global-switching.md");
    for required in [
        "empty by default",
        "rlt shift <reality> --global",
        "ADR-0005",
    ] {
        assert!(
            adr1.contains(required),
            "ADR-0001 should contain '{required}'"
        );
    }
    for removed in REMOVED_GLOBAL_COMMANDS {
        assert!(
            !adr1.contains(removed),
            "ADR-0001 must not describe removed command '{removed}' as current"
        );
    }

    let adr3 = read_at_root("docs/adr/0003-reality-brand-and-rlt-cli.md");
    for required in ["ADR-0005", "rlt shift <reality> --global", "ADR-0009"] {
        assert!(
            adr3.contains(required),
            "ADR-0003 should contain '{required}'"
        );
    }
    for removed in REMOVED_GLOBAL_COMMANDS {
        assert!(
            !adr3.contains(removed),
            "ADR-0003 must not describe removed command '{removed}' as current"
        );
    }
}
