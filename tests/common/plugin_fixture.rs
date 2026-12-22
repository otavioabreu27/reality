use std::fs;
use std::path::Path;

/// Names and metadata produced by the hermetic pstack-shaped plugin fixture.
#[derive(Debug, Clone)]
pub struct PstackFixture {
    pub skills: Vec<String>,
    pub rules: Vec<String>,
    pub agents: Vec<String>,
}

pub const PSTACK_SKILL_COUNT: usize = 60;

/// Write a pstack-shaped plugin into `plugin_root`: 60 Skills, two Subagents with
/// Cursor-specific frontmatter, one Rule, and a `.cursor-plugin/plugin.json` manifest.
pub fn write_pstack_plugin(plugin_root: &Path) -> PstackFixture {
    write_pstack_plugin_with_manifest(plugin_root, true)
}

/// Write the same pstack-shaped component tree, optionally omitting the manifest.
pub fn write_pstack_plugin_with_manifest(plugin_root: &Path, with_manifest: bool) -> PstackFixture {
    fs::create_dir_all(plugin_root).expect("create pstack plugin root");

    if with_manifest {
        let manifest_dir = plugin_root.join(".cursor-plugin");
        fs::create_dir_all(&manifest_dir).expect("create .cursor-plugin dir");
        fs::write(
            manifest_dir.join("plugin.json"),
            r#"{
  "name": "pstack",
  "description": "Pstack cross-vendor plugin fixture",
  "version": "1.0.0"
}
"#,
        )
        .expect("write pstack manifest");
    }

    let mut skills = Vec::new();
    for index in 1..=PSTACK_SKILL_COUNT {
        let name = format!("pstack-skill-{index:02}");
        let dir = plugin_root.join("skills").join(&name);
        fs::create_dir_all(&dir).expect("create pstack skill dir");
        fs::write(
            dir.join("SKILL.md"),
            format!(
                "---\nname: {name}\ndescription: Pstack skill {index:02}\n---\n\n# {name}\n\nPstack workflow {index:02}.\n"
            ),
        )
        .expect("write pstack SKILL.md");
        skills.push(name);
    }

    let agents_dir = plugin_root.join("agents");
    fs::create_dir_all(&agents_dir).expect("create pstack agents dir");
    fs::write(
        agents_dir.join("poteto-agent.md"),
        "---\nname: poteto-agent\ndescription: Pstack poteto orchestrator agent\nmodel: claude-sonnet-4\nis_background: true\nreadonly: false\ntools:\n  - Read\n  - Grep\n---\n\n# Poteto Agent\n\nCoordinate pstack workflows end to end.\n",
    )
    .expect("write poteto-agent");
    fs::write(
        agents_dir.join("comment-sicko.md"),
        "---\nname: comment-sicko\ndescription: Reviews code comments for quality\nmodel: gpt-5\nis_background: false\n---\n\n# Comment Sicko\n\nInspect comments carefully.\n",
    )
    .expect("write comment-sicko");

    let rules_dir = plugin_root.join("rules");
    fs::create_dir_all(&rules_dir).expect("create pstack rules dir");
    fs::write(
        rules_dir.join("pstack-review.md"),
        "# Pstack Review\n\nReview every pstack change carefully.\n",
    )
    .expect("write pstack review rule");

    PstackFixture {
        skills,
        rules: vec!["pstack-review".to_string()],
        agents: vec!["comment-sicko".to_string(), "poteto-agent".to_string()],
    }
}
