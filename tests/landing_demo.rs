mod common;

use common::{
    assert_forbidden_terms_absent, assert_in_order, read_site, LEGACY_OR_UNSUPPORTED_TERMS,
};

const DEMO_SECTION_OPEN: &str = "<section class=\"section section--demo\" id=\"reality-shift\"";
const FEATURES_OPEN: &str = "<section class=\"section section--features\" id=\"features\"";
const DEMO_STATUS_ID: &str = "demo-shift-status";
const MOTION_SCRIPT: &str = "assets/landing-motion.js";
const MAX_MOTION_SCRIPT_BYTES: usize = 25 * 1024;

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

fn between<'a>(content: &'a str, start: &str, end: &str) -> &'a str {
    let start_index = content
        .find(start)
        .unwrap_or_else(|| panic!("expected to find '{start}'"));
    let after = &content[start_index..];
    let end_index = after
        .find(end)
        .unwrap_or_else(|| panic!("expected to find '{end}' after '{start}'"));
    &after[..end_index]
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
fn workspaces_start_in_work_and_personal_with_projected_skill_and_rule_paths() {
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
        workspace_a.contains("<div class=\"demo-projection\" data-projection=\"work\">")
            && workspace_a
                .contains("<div class=\"demo-projection\" data-projection=\"personal\" hidden>"),
        "Workspace A must show its work Projection initially and hide personal"
    );
    assert!(
        workspace_b.contains("<div class=\"demo-projection\" data-projection=\"work\" hidden>")
            && workspace_b.contains("<div class=\"demo-projection\" data-projection=\"personal\">"),
        "Workspace B must show its personal Projection initially and hide work"
    );

    for workspace in [workspace_a, workspace_b] {
        assert_eq!(
            workspace.matches("<code>.agents/</code>").count(),
            2,
            "each Workspace should project into .agents/ for both sample Realities"
        );
        assert_eq!(
            workspace.matches("<code>.claude/</code>").count(),
            2,
            "each Workspace should project into .claude/ for both sample Realities"
        );
    }

    let work_a = between(
        workspace_a,
        "data-projection=\"work\">",
        "data-projection=\"personal\"",
    );
    let personal_a = between(
        workspace_a,
        "data-projection=\"personal\" hidden>",
        "</article>",
    );
    let work_b = between(
        workspace_b,
        "data-projection=\"work\" hidden>",
        "data-projection=\"personal\"",
    );
    let personal_b = between(workspace_b, "data-projection=\"personal\">", "</article>");

    for work in [work_a, work_b] {
        for path in [
            ".agents/skills/code-review",
            ".agents/skills/deploy",
            ".agents/rules/rlt-release-checklist.md",
            ".claude/skills/code-review",
            ".claude/skills/deploy",
            ".claude/rules/rlt-release-checklist.md",
        ] {
            assert!(
                work.contains(path),
                "the work Projection must render Skill/Rule path '{path}' as DOM text"
            );
        }
        assert_eq!(
            work.matches("projection-kind\">Skill").count(),
            4,
            "the work Projection should label two Skills under each Agent Target"
        );
        assert_eq!(
            work.matches("projection-kind\">Rule").count(),
            2,
            "the work Projection should label one Rule under each Agent Target"
        );
    }

    for personal in [personal_a, personal_b] {
        for path in [
            ".agents/skills/frontend-design",
            ".agents/rules/rlt-writing-voice.md",
            ".claude/skills/frontend-design",
            ".claude/rules/rlt-writing-voice.md",
        ] {
            assert!(
                personal.contains(path),
                "the personal Projection must render Skill/Rule path '{path}' as DOM text"
            );
        }
        assert_eq!(
            personal.matches("projection-kind\">Skill").count(),
            2,
            "the personal Projection should label one Skill under each Agent Target"
        );
        assert_eq!(
            personal.matches("projection-kind\">Rule").count(),
            2,
            "the personal Projection should label one Rule under each Agent Target"
        );
    }
}

#[test]
fn demo_controls_terminal_and_live_status_are_accessible() {
    let landing = read_site("index.html");
    let demo = demo_slice(&landing);
    let workspace_a = between(&demo, "data-workspace=\"a\"", "data-workspace=\"b\"");
    let workspace_b = between(&demo, "data-workspace=\"b\"", "class=\"demo-console\"");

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
fn demo_script_progressively_enhances_isolation_without_timers() {
    let js = read_site(MOTION_SCRIPT);
    let landing = read_site("index.html");
    let guide = read_site("getting-started/index.html");

    assert!(
        landing.contains(&format!("id=\"{DEMO_STATUS_ID}\"")),
        "the demo status live region must keep its stable id"
    );
    assert!(
        !demo_slice(&landing).contains("onclick"),
        "the demo must not use inline event handlers"
    );

    for required in [
        "data-shift-demo",
        "data-shift-control",
        "dataset.workspace",
        "dataset.reality",
        "data-current-reality",
        "data-projection",
        "data-demo-log",
        "data-demo-status",
        "aria-pressed",
        "setAttribute(",
        "hidden",
        "projection.hidden =",
        "workspace.dataset.reality = reality",
        "textContent",
        "status.textContent =",
        "addEventListener(\"click\"",
        "closest(",
        "rlt shift ",
        "Shifted to '",
        "TARGETS = \"agents, claude\"",
        "(targets: ",
        "createElement",
        "appendChild",
        "removeChild(",
        "firstElementChild",
    ] {
        assert!(
            js.contains(required),
            "landing-motion.js must implement the demo behavior hook '{required}'"
        );
    }

    let lower = js.to_lowercase();
    for timer in ["settimeout", "setinterval"] {
        assert!(
            !lower.contains(timer),
            "landing-motion.js must not use timers or auto-rotation ('{timer}')"
        );
    }
    assert!(
        js.len() <= MAX_MOTION_SCRIPT_BYTES,
        "the landing motion/demo script must stay within the 25 KB budget, got {} bytes",
        js.len()
    );

    for forbidden in [
        "data-shift-demo",
        "data-shift-control",
        "data-projection",
        "data-demo-terminal",
        "data-demo-log",
        "data-demo-status",
        "reality-shift",
        "demo-terminal",
        "landing-motion.js",
    ] {
        assert!(
            !guide.contains(forbidden),
            "site/getting-started/index.html must not include demo markup or script '{forbidden}'"
        );
    }
}

#[test]
fn demo_styles_are_responsive_branded_and_reduced_motion_aware() {
    let styles = read_site("assets/styles.css");

    for required in [
        ".section--demo",
        ".workspace-grid",
        ".reality-workspace",
        ".workspace-head",
        ".workspace-current",
        ".reality-chip",
        ".shift-controls",
        ".shift-legend",
        ".shift-option",
        ".shift-option[aria-pressed=\"true\"]",
        ".shift-option[aria-pressed=\"true\"]::before",
        ".shift-option:focus-visible",
        ".workspace-projections",
        ".demo-projection",
        ".demo-projection[hidden]",
        ".projection-target",
        ".projection-heading",
        ".projection-entry",
        ".projection-kind",
        ".demo-console",
        ".demo-terminal",
        ".demo-terminal__log",
        ".demo-terminal__entry",
        ".demo-terminal__command",
        ".demo-terminal__result",
        ".demo-status",
        "overflow-wrap: anywhere",
        "grid-template-columns: repeat(2, minmax(0, 1fr))",
        "prefers-reduced-motion: reduce",
    ] {
        assert!(
            styles.contains(required),
            "site/assets/styles.css must define demo styling/hook '{required}'"
        );
    }

    let workspace_rule = between(&styles, ".reality-workspace {", "}");
    assert!(
        workspace_rule.contains("background: var(--surface)")
            && workspace_rule.contains("border-top: 2px solid var(--ink)")
            && workspace_rule.contains("min-width: 0"),
        "Workspace mockups must stay light, branded, and shrink-safe: {workspace_rule}"
    );
    let terminal_rule = between(&styles, ".demo-terminal {", "}");
    assert!(
        terminal_rule.contains("background: var(--terminal)")
            && terminal_rule.contains("color: var(--terminal-ink)")
            && terminal_rule.contains("min-width: 0"),
        "the mini-terminal must preserve the dark terminal brand card: {terminal_rule}"
    );
    let selected_rule = between(&styles, ".shift-option[aria-pressed=\"true\"] {", "}");
    assert!(
        selected_rule.contains("background: var(--ink)")
            && selected_rule.contains("color: #ffffff"),
        "the selected shift control must be visibly selected beyond color alone: {selected_rule}"
    );
    assert!(
        styles.contains(".shift-option[aria-pressed=\"true\"]::before")
            && styles.contains("content: \"✓\""),
        "the selected shift control must include a non-color selection cue"
    );
    let hidden_rule = between(&styles, ".demo-projection[hidden] {", "}");
    assert!(
        hidden_rule.contains("display: none"),
        "inactive Projections must be hidden without JavaScript: {hidden_rule}"
    );

    let responsive = between(
        &styles,
        "@media (max-width: 960px) {",
        "@media (max-width: 700px) {",
    );
    let grid_rule = between(responsive, ".workspace-grid {", "}");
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
        mobile.contains(".demo-terminal__entry") || mobile.contains(".demo-terminal"),
        "the mini-terminal must adapt its layout at mobile widths"
    );

    let reduced_start = styles
        .rfind("@media (prefers-reduced-motion: reduce)")
        .expect("the stylesheet must keep its reduced-motion block");
    let reduced_block = &styles[reduced_start..];
    for required in [
        ".shift-option",
        ".reality-chip",
        "transition: none !important",
        "animation: none !important",
    ] {
        assert!(
            reduced_block.contains(required),
            "the reduced-motion block must disable demo motion with '{required}'"
        );
    }
    assert!(
        !styles.contains("prefers-color-scheme: dark"),
        "the landing must stay light with no dark-mode switch"
    );
}
