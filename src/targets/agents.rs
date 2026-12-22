use anyhow::Result;

use super::{
    render_markdown_subagent, RuleLayout, SkillLayout, SubagentDocument, SubagentFormat,
    SubagentLayout, TargetAdapter,
};

/// Generic `.agents`-compatible Agent Target.
///
/// Skills, Rules, and Subagents all live under the shared `.agents/` compatibility tree.
pub(crate) struct AgentsAdapter;

impl TargetAdapter for AgentsAdapter {
    fn id(&self) -> &'static str {
        "agents"
    }

    fn summary(&self) -> &'static str {
        ".agents-compatible agents (.agents/skills, .agents/rules, .agents/agents)"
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
            root: ".agents/agents",
            extension: "md",
            format: SubagentFormat::Markdown,
        }
    }

    fn render_subagent(&self, doc: &SubagentDocument<'_>) -> Result<String> {
        Ok(render_markdown_subagent(doc))
    }
}
