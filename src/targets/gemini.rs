use anyhow::Result;

use super::{
    render_markdown_subagent, RuleLayout, SkillLayout, SubagentDocument, SubagentFormat,
    SubagentLayout, TargetAdapter,
};

/// Google Gemini CLI Agent Target.
///
/// Gemini shares the `.agents/` compatibility root for Skills and Rules (deduped with the
/// generic `agents` target) and renders native Markdown Subagents under `.gemini/agents/`.
pub(crate) struct GeminiAdapter;

impl TargetAdapter for GeminiAdapter {
    fn id(&self) -> &'static str {
        "gemini"
    }

    fn summary(&self) -> &'static str {
        "Google Gemini (shared .agents/skills + .agents/rules, .gemini/agents)"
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
            root: ".gemini/agents",
            extension: "md",
            format: SubagentFormat::Markdown,
        }
    }

    fn render_subagent(&self, doc: &SubagentDocument<'_>) -> Result<String> {
        Ok(render_markdown_subagent(doc))
    }
}
