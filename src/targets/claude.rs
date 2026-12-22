use anyhow::Result;

use super::{
    render_markdown_subagent, RuleLayout, SkillLayout, SubagentDocument, SubagentFormat,
    SubagentLayout, TargetAdapter,
};

/// Claude Code Agent Target.
///
/// Skills, Rules, and Subagents live under `.claude/`.
pub(crate) struct ClaudeAdapter;

impl TargetAdapter for ClaudeAdapter {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn summary(&self) -> &'static str {
        "Claude Code (.claude/skills, .claude/rules, .claude/agents)"
    }

    fn skill_layout(&self) -> SkillLayout {
        SkillLayout {
            root: ".claude/skills",
        }
    }

    fn rule_layout(&self) -> RuleLayout {
        RuleLayout::Directory {
            root: ".claude/rules",
        }
    }

    fn subagent_layout(&self) -> SubagentLayout {
        SubagentLayout {
            root: ".claude/agents",
            extension: "md",
            format: SubagentFormat::Markdown,
        }
    }

    fn render_subagent(&self, doc: &SubagentDocument<'_>) -> Result<String> {
        Ok(render_markdown_subagent(doc))
    }
}
