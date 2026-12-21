mod common;

use common::{
    assert_forbidden_terms_absent, assert_in_order, read_site, site_dir, CANONICAL_INSTALL_COMMAND,
    LEGACY_OR_UNSUPPORTED_TERMS, QUICKSTART_COMMANDS,
};

const MOTION_SCRIPT: &str = "assets/landing-motion.js";
const MAX_MOTION_SCRIPT_BYTES: usize = 25 * 1024;

const MOTION_FORBIDDEN_TERMS: &[&str] = &[
    "http://",
    "https://",
    "//cdn",
    "cdnjs",
    "unpkg",
    "jsdelivr",
    "react",
    "vue",
    "gsap",
    "three.js",
    "webgl",
    "analytics",
    "gtag",
    "googletagmanager",
    "<video",
    ".mp4",
    "fetch(",
    "xmlhttprequest",
    "websocket",
];

fn assert_contains_all(file: &str, content: &str, needles: &[&str]) {
    for needle in needles {
        assert!(content.contains(needle), "{file} must contain '{needle}'");
    }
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
fn landing_loads_local_motion_script_with_defer_and_guide_stays_calm() {
    let landing = read_site("index.html");
    let guide = read_site("getting-started/index.html");

    assert!(
        landing.contains("<script src=\"assets/site.js\" defer></script>"),
        "site/index.html must keep loading site.js with defer"
    );
    assert!(
        landing.contains("<script src=\"assets/landing-motion.js\" defer></script>"),
        "site/index.html must load the landing-only motion script with defer"
    );
    assert_in_order(
        "site/index.html",
        &landing,
        &[
            "<script src=\"assets/site.js\" defer></script>",
            "<script src=\"assets/landing-motion.js\" defer></script>",
        ],
    );
    assert!(
        !landing.contains("<script src=\"http") && !landing.contains("<script src=\"//"),
        "site/index.html must not load external scripts"
    );
    assert!(
        !landing.to_lowercase().contains("<video"),
        "site/index.html must not embed video"
    );

    let script_path = site_dir().join(MOTION_SCRIPT);
    assert!(
        script_path.is_file(),
        "the landing motion script must exist at {}",
        script_path.display()
    );

    assert!(
        guide.contains("<script src=\"../assets/site.js\" defer></script>"),
        "the getting-started guide must keep loading site.js"
    );
    for forbidden in [
        "landing-motion.js",
        "<canvas",
        "data-hero-field",
        "data-shift-field",
        "hero-field",
        "data-reveal",
        "motion-enhanced",
    ] {
        assert!(
            !guide.contains(forbidden),
            "site/getting-started/index.html must not include landing motion markup or script '{forbidden}'"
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
            ".hero-field",
            "position: absolute",
            "inset: 0",
            "pointer-events: none",
            "z-index: 0",
            ".hero-inner",
            "z-index: 1",
            ".hero-field__canvas",
            ".hero-field__fallback",
            ".hero-field.is-live .hero-field__fallback",
            "opacity: 0",
            "linear-gradient",
            "var(--paper)",
            "radial-gradient",
            "overflow: hidden",
        ],
    );
    let hero_field_rule = between(&styles, ".hero-field {", "}");
    assert!(
        hero_field_rule.contains("pointer-events: none")
            && hero_field_rule.contains("position: absolute")
            && hero_field_rule.contains("inset: 0")
            && hero_field_rule.contains("z-index: 0"),
        "the hero field layer must sit behind hero content without intercepting pointers: {hero_field_rule}"
    );
    let canvas_rule = between(&styles, ".hero-field__canvas {", "}");
    assert!(
        canvas_rule.contains("pointer-events: none"),
        "the canvas itself must be pointer-events: none: {canvas_rule}"
    );
    let fade_rule = between(&styles, ".hero-field::after {", "}");
    assert!(
        fade_rule.contains("linear-gradient") && fade_rule.contains("var(--paper)"),
        "the hero field must fade into the paper background at its lower edge: {fade_rule}"
    );
    let fallback_rule = between(&styles, ".hero-field__fallback {", "}");
    assert!(
        fallback_rule.contains("radial-gradient"),
        "the CSS fallback must provide ambient brand orbs when canvas is unavailable: {fallback_rule}"
    );
}

#[test]
fn motion_script_implements_field_lifecycle_gating_and_accessibility_hooks() {
    let js = read_site(MOTION_SCRIPT);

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
            "MAX_PARALLAX = 12",
            "MIN_PARTICLES = 60",
            "MAX_PARTICLES = 90",
            "requestAnimationFrame",
            "cancelAnimationFrame",
            "IntersectionObserver",
            "visibilitychange",
            "visibilityState",
            "isIntersecting",
            "prefers-reduced-motion: reduce",
            "\"(hover: hover) and (pointer: fine)\"",
            "pointermove",
            "createRadialGradient",
            "clearRect",
        ],
    );
    assert!(
        js.contains("Math.min(window.devicePixelRatio || 1, MAX_DPR)")
            || js.contains("Math.min(devicePixelRatio")
            || js.contains("MAX_DPR = 2"),
        "device pixel ratio must be capped at 2"
    );
    assert!(
        js.contains("removeEventListener") || js.contains("matchMedia"),
        "the motion script should react to media query changes"
    );
    assert!(
        js.contains("addEventListener(\"change\"") || js.contains("addListener"),
        "the motion script should subscribe to reduced-motion and pointer media query changes"
    );

    assert_forbidden_terms_absent(
        "site/assets/landing-motion.js",
        &js,
        LEGACY_OR_UNSUPPORTED_TERMS,
    );
    let lower = js.to_lowercase();
    for forbidden in MOTION_FORBIDDEN_TERMS {
        assert!(
            !lower.contains(forbidden),
            "landing-motion.js must not depend on or reference '{forbidden}'"
        );
    }
    for scroll_jacking in [
        "wheel",
        "scrollto",
        "scrollinto",
        "scrollby",
        "touchmove",
        "preventdefault",
        "setinterval",
    ] {
        assert!(
            !lower.contains(scroll_jacking),
            "landing-motion.js must not hijack scrolling or run timers ('{scroll_jacking}')"
        );
    }

    let bytes = js.len();
    assert!(
        bytes > 0 && bytes <= MAX_MOTION_SCRIPT_BYTES,
        "landing-motion.js must stay within the 25 KB budget, got {bytes} bytes"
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
            ".motion-enhanced [data-reveal]:not(.is-revealed)",
            "translate: 0 16px",
            "@keyframes reveal-rise",
            "420ms",
            "--reveal-delay",
            ".motion-enhanced [data-reveal].is-revealed",
            ".terminal-caret",
            "@keyframes caret-blink",
            "animation: caret-blink",
            ".shift-mark__ghost",
            "@keyframes ghost-drift",
            "animation: ghost-drift",
            "@media (hover: hover) and (pointer: fine)",
            ".feature-card:hover",
            ".step:hover",
            ".button--primary:hover",
            ":focus-visible",
            "prefers-reduced-motion: reduce",
            "animation: none !important",
            "translate: none !important",
            "transform: none !important",
            "transition: none !important",
        ],
    );
    let hidden_rule = between(
        &styles,
        ".motion-enhanced [data-reveal]:not(.is-revealed)",
        "}",
    );
    assert!(
        hidden_rule.contains("opacity: 0") && hidden_rule.contains("translate: 0 16px"),
        "the reveal hidden state must be scoped behind the JS motion class and translate 16px: {hidden_rule}"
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
fn landing_preserves_exact_light_brand_copy_accessibility_and_clipboard_hooks() {
    let landing = read_site("index.html");
    let styles = read_site("assets/styles.css");
    let site_js = read_site("assets/site.js");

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
        ],
    );
    assert!(
        !styles.contains("prefers-color-scheme: dark"),
        "the landing must stay light and must not add dark mode"
    );

    for required in [
        "Every project,<br>its own Reality.",
        "Reality (<code>rlt</code>) is a command-line tool for AI coding agent Skills and Rules.",
        CANONICAL_INSTALL_COMMAND,
        "href=\"#features\"",
        "href=\"#quickstart\"",
        "href=\"getting-started/\"",
        "id=\"features\"",
        "id=\"quickstart\"",
        "class=\"site-footer\"",
        "MIT OR Apache-2.0",
        QUICKSTART_COMMANDS[0],
        QUICKSTART_COMMANDS[1],
        QUICKSTART_COMMANDS[2],
        "data-copy-target=\"install-command\"",
        "data-copy-text=\"curl -fsSL https://otavioabreu27.github.io/reality/install.sh | sh\"",
        "id=\"copy-status\"",
        "aria-live=\"polite\"",
        "role=\"status\"",
        "class=\"skip-link\"",
    ] {
        assert!(
            landing.contains(required),
            "site/index.html must preserve '{required}'"
        );
    }
    assert_eq!(
        landing.matches("<h1").count(),
        1,
        "the landing page must keep exactly one h1"
    );
    assert_eq!(
        landing.matches("<main").count(),
        1,
        "the landing page must keep a single main landmark"
    );
    assert!(
        site_js.contains("navigator.clipboard") && site_js.contains("writeText"),
        "site.js must keep clipboard copy behavior intact"
    );
}
