use anyhow::Result;

use super::{
    render_markdown_subagent, RuleLayout, SkillLayout, SubagentDocument, SubagentFormat,
    SubagentLayout, TargetAdapter,
};

/// DeepSeek Agent Target.
///
/// DeepSeek shares the `.agents/` compatibility root for Skills and Rules (deduped with the
/// generic `agents` target) and renders native Markdown Subagents under `.deepseek/agents/`.
pub(crate) struct DeepseekAdapter;

impl TargetAdapter for DeepseekAdapter {
    fn id(&self) -> &'static str {
        "deepseek"
    }

    fn summary(&self) -> &'static str {
        "DeepSeek (shared .agents/skills + .agents/rules, .deepseek/agents)"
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
            root: ".deepseek/agents",
            extension: "md",
            format: SubagentFormat::Markdown,
        }
    }

    fn render_subagent(&self, doc: &SubagentDocument<'_>) -> Result<String> {
        Ok(render_markdown_subagent(doc))
    }
}
