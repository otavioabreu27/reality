use anyhow::Result;

use super::{
    render_markdown_subagent, RuleLayout, SkillLayout, SubagentDocument, SubagentFormat,
    SubagentLayout, TargetAdapter,
};

/// Cursor Agent Target.
///
/// Cursor uses the shared `.agents/` compatibility paths for Skills and Rules (deduped with
/// the generic `agents` target) and renders native Markdown Subagents under `.cursor/agents/`.
pub(crate) struct CursorAdapter;

impl TargetAdapter for CursorAdapter {
    fn id(&self) -> &'static str {
        "cursor"
    }

    fn summary(&self) -> &'static str {
        "Cursor (shared .agents/skills + .agents/rules, .cursor/agents)"
    }

    fn skill_layout(&self) -> SkillLayout {
        SkillLayout {
            root: ".agents/skills",
        }
    }

    fn rule_layout(&self) -> RuleLayout {
        RuleLayout::Directory {
            root: ".agents/rules",
        }
    }

    fn subagent_layout(&self) -> SubagentLayout {
        SubagentLayout {
            root: ".cursor/agents",
            extension: "md",
            format: SubagentFormat::Markdown,
        }
    }

    fn render_subagent(&self, doc: &SubagentDocument<'_>) -> Result<String> {
        Ok(render_markdown_subagent(doc))
    }
}
