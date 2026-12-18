//! Multi-step agent workflows.
//!
//! A workflow is a fixed sequence of agents. Each agent sees the original
//! request, the sources found in the selected collection, and the output of
//! every earlier step, then writes its own section.

use serde::{Deserialize, Serialize};

use crate::llm::ChatMessage;

/// Longest earlier-step output passed to the next agent, in characters.
const PREVIOUS_OUTPUT_CHARS: usize = 8_000;

/// One agent in a workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentStep {
    pub id: String,
    /// The role the agent plays, e.g. "Business Analyst".
    pub role: String,
    /// What this step produces, shown in the app.
    pub goal: String,
    /// The agent's system instructions.
    pub instructions: String,
}

/// A built-in workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowDefinition {
    pub id: String,
    pub name: String,
    pub description: String,
    pub steps: Vec<AgentStep>,
}

/// Status of a workflow run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Completed,
    Failed,
}

impl RunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            _ => Self::Running,
        }
    }
}

/// What happens while a workflow runs, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkflowEvent {
    RunStarted {
        run_id: String,
        steps: usize,
    },
    StepStarted {
        index: usize,
        step_id: String,
        role: String,
    },
    Token {
        index: usize,
        text: String,
    },
    StepFinished {
        index: usize,
        step_id: String,
    },
    RunFinished {
        run_id: String,
        status: RunStatus,
        error: Option<String>,
    },
}

/// A step's saved output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepResult {
    pub index: usize,
    pub step_id: String,
    pub role: String,
    pub output: String,
}

/// A saved workflow run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowRun {
    pub id: String,
    pub workflow_id: String,
    pub collection_id: Option<String>,
    pub input: String,
    pub model: String,
    pub status: RunStatus,
    pub error: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub steps: Vec<StepResult>,
}

const SHARED_RULES: &str = "\
Write in Markdown. Use the same language as the request. Build on the earlier steps
instead of repeating them. When you rely on a numbered source, cite it like [1].
State assumptions explicitly instead of guessing silently.";

fn step(id: &str, role: &str, goal: &str, focus: &str) -> AgentStep {
    AgentStep {
        id: id.into(),
        role: role.into(),
        goal: goal.into(),
        instructions: format!(
            "You are the {role} in a software delivery team.\n{focus}\n\n{SHARED_RULES}"
        ),
    }
}

/// The workflows that ship with the vault.
pub fn builtin_workflows() -> Vec<WorkflowDefinition> {
    vec![
        WorkflowDefinition {
            id: "sdlc".into(),
            name: "Software delivery".into(),
            description:
                "Turns an idea into requirements, architecture, a plan, code, tests and a review."
                    .into(),
            steps: vec![
                step(
                    "requirements",
                    "Business Analyst",
                    "Requirements",
                    "Write the problem statement, users, user stories with acceptance criteria (Given/When/Then), and what is out of scope.",
                ),
                step(
                    "architecture",
                    "Solution Architect",
                    "Architecture",
                    "Propose the architecture: components, data model, interfaces, technology choices with reasons, and security and privacy concerns.",
                ),
                step(
                    "plan",
                    "Tech Lead",
                    "Delivery plan",
                    "Break the work into ordered tasks with estimates (in hours), dependencies and the files each task touches.",
                ),
                step(
                    "implementation",
                    "Software Engineer",
                    "Implementation",
                    "Write the code for the most important tasks. Give each file with its path in a fenced code block. Keep it runnable and minimal.",
                ),
                step(
                    "tests",
                    "QA Engineer",
                    "Test plan",
                    "Write the test plan and automated tests for the acceptance criteria, including edge cases and failure paths.",
                ),
                step(
                    "review",
                    "Reviewer",
                    "Review",
                    "Review all earlier steps. List gaps, contradictions, risks and unverified assumptions, each with a concrete fix. End with a go / no-go recommendation.",
                ),
            ],
        },
        WorkflowDefinition {
            id: "brief".into(),
            name: "Research brief".into(),
            description: "Collects facts from your documents and writes a sourced brief.".into(),
            steps: vec![
                AgentStep {
                    id: "facts".into(),
                    role: "Researcher".into(),
                    goal: "Key facts".into(),
                    instructions: format!(
                        "You are a careful researcher. List the facts from the sources that answer the request, each with its citation. Note what the sources do not cover.\n\n{SHARED_RULES}"
                    ),
                },
                AgentStep {
                    id: "draft".into(),
                    role: "Writer".into(),
                    goal: "Brief".into(),
                    instructions: format!(
                        "You are a business writer. Turn the researcher's facts into a one-page brief: summary, key points, and recommended next steps. Keep every citation.\n\n{SHARED_RULES}"
                    ),
                },
                AgentStep {
                    id: "check".into(),
                    role: "Editor".into(),
                    goal: "Fact check".into(),
                    instructions: format!(
                        "You are an editor. Check the brief against the facts and sources. List any claim without support, then give the corrected brief.\n\n{SHARED_RULES}"
                    ),
                },
            ],
        },
    ]
}

/// Find a built-in workflow by id.
pub fn find_workflow(id: &str) -> Option<WorkflowDefinition> {
    builtin_workflows().into_iter().find(|w| w.id == id)
}

/// Messages for one step of a run.
pub fn step_messages(
    step: &AgentStep,
    request: &str,
    sources: &str,
    previous: &[StepResult],
) -> Vec<ChatMessage> {
    let mut prompt = format!("## Request\n{}\n", request.trim());
    if !sources.trim().is_empty() {
        prompt.push_str(&format!("\n## Sources\n{}\n", sources.trim()));
    }
    for result in previous {
        prompt.push_str(&format!(
            "\n## {} ({})\n{}\n",
            result.role,
            result.step_id,
            truncate(&result.output, PREVIOUS_OUTPUT_CHARS)
        ));
    }
    prompt.push_str(&format!("\nNow write the {} section.", step.goal));
    vec![
        ChatMessage::system(step.instructions.clone()),
        ChatMessage::user(prompt),
    ]
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let cut: String = text.chars().take(max).collect();
        format!("{cut}\n\n[…truncated]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ships_the_delivery_and_brief_workflows() {
        let workflows = builtin_workflows();
        assert_eq!(workflows.len(), 2);
        let sdlc = find_workflow("sdlc").unwrap();
        assert_eq!(sdlc.steps.len(), 6);
        assert_eq!(sdlc.steps[0].role, "Business Analyst");
        assert_eq!(sdlc.steps[5].id, "review");
        assert!(find_workflow("missing").is_none());
    }

    #[test]
    fn step_ids_are_unique_within_each_workflow() {
        for workflow in builtin_workflows() {
            let mut ids: Vec<_> = workflow.steps.iter().map(|s| s.id.as_str()).collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), workflow.steps.len(), "{}", workflow.id);
        }
    }

    #[test]
    fn step_prompts_include_request_sources_and_earlier_steps() {
        let sdlc = find_workflow("sdlc").unwrap();
        let previous = vec![StepResult {
            index: 0,
            step_id: "requirements".into(),
            role: "Business Analyst".into(),
            output: "x".repeat(PREVIOUS_OUTPUT_CHARS + 10),
        }];
        let messages = step_messages(&sdlc.steps[1], "Build a CRM", "[1] spec", &previous);
        assert_eq!(messages.len(), 2);
        assert!(messages[0].content.contains("Solution Architect"));
        let user = &messages[1].content;
        assert!(user.contains("## Request\nBuild a CRM"));
        assert!(user.contains("## Sources\n[1] spec"));
        assert!(user.contains("## Business Analyst (requirements)"));
        assert!(user.contains("[…truncated]"));
        assert!(user.ends_with("Now write the Architecture section."));

        let bare = step_messages(&sdlc.steps[0], "Idea", " ", &[]);
        assert!(!bare[1].content.contains("## Sources"));
    }

    #[test]
    fn run_status_round_trips() {
        for status in [RunStatus::Running, RunStatus::Completed, RunStatus::Failed] {
            assert_eq!(RunStatus::parse(status.as_str()), status);
        }
    }
}
