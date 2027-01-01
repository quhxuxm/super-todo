//! Builds the full prompt text handed to an AI agent.
//!
//! The same assembly is used by the backend dispatcher and the frontend
//! prompt preview so what the user sees is exactly what the agent receives.

use crate::{t, t_args, AiTrigger, AppSnapshot, TaskAiRun};

/// Strips HTML tags from rich-text notes and collapses whitespace.
pub fn plain_text_from_html(html: &str) -> String {
    let mut output = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                if in_tag {
                    in_tag = false;
                    output.push(' ');
                }
            }
            _ if !in_tag => output.push(ch),
            _ => {}
        }
    }
    output
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn trigger_label(trigger: AiTrigger) -> &'static str {
    match trigger {
        AiTrigger::Risk => t("ai.trigger.risk"),
        AiTrigger::Due => t("ai.trigger.due"),
        AiTrigger::Repeat => t("ai.trigger.repeat"),
        AiTrigger::Step => t("ai.trigger.step"),
        AiTrigger::Enter => t("ai.trigger.enter"),
        AiTrigger::Complete => t("ai.trigger.complete"),
        AiTrigger::Fail => t("ai.trigger.fail"),
        AiTrigger::Manual => t("ai.trigger.manual"),
        AiTrigger::Flow => t("ai.trigger.flow"),
    }
}

/// Task context and execution instructions used to compose the final prompt.
pub struct AgentPromptInput<'a> {
    pub trigger: AiTrigger,
    pub title: &'a str,
    pub project: &'a str,
    pub due: Option<&'a str>,
    pub risk: Option<&'a str>,
    /// Rich-text notes as stored on the task; tags are stripped for the prompt.
    pub notes_html: &'a str,
    /// The task flow's execution instructions (`TaskFlowRecord::ai_prompt`).
    pub instructions: &'a str,
    /// Global AI context from settings, appended to every AI prompt.
    pub general_context: &'a str,
}

/// Composes the task context template and the execution instructions into the
/// final prompt string sent to the agent.
pub fn build_agent_prompt(input: &AgentPromptInput<'_>) -> String {
    let unset = t("ai.prompt.unset");
    let due = input.due.map(str::trim).filter(|value| !value.is_empty()).unwrap_or(unset);
    let risk = input.risk.map(str::trim).filter(|value| !value.is_empty()).unwrap_or(unset);
    let project = if input.project.trim().is_empty() {
        t("project.default")
    } else {
        input.project
    };
    let notes = plain_text_from_html(input.notes_html);
    let general = input.general_context.trim();
    let general_section = if general.is_empty() {
        String::new()
    } else {
        t_args("ai.prompt.general_context", &[general.to_string()])
    };
    t_args(
        "ai.prompt.context",
        &[
            trigger_label(input.trigger).to_string(),
            input.title.to_string(),
            project.to_string(),
            due.to_string(),
            risk.to_string(),
            notes,
            input.instructions.to_string(),
            general_section,
        ],
    )
}

/// Resolves the task and project for a persisted run and builds its prompt.
pub fn build_agent_prompt_for_run(
    snapshot: &AppSnapshot,
    run: &TaskAiRun,
    general_context: &str,
) -> String {
    let task = snapshot.todos.iter().find(|todo| todo.id == run.todo_id);
    let title = task.map(|todo| todo.title.as_str()).unwrap_or_default();
    let notes = task.map(|todo| todo.notes.as_str()).unwrap_or_default();
    let due = task.and_then(|todo| todo.due_date.as_deref());
    let risk = task.and_then(|todo| todo.risk_date.as_deref());
    let project = task
        .and_then(|todo| {
            snapshot
                .lists
                .iter()
                .find(|list| list.id == todo.list_id)
                .map(|list| list.name.as_str())
        })
        .unwrap_or_else(|| t("project.default"));
    build_agent_prompt(&AgentPromptInput {
        trigger: run.trigger,
        title,
        project,
        due,
        risk,
        notes_html: notes,
        instructions: &run.prompt,
        general_context,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AiRunSource, AiRunStatus, AiRunTarget, Priority, Todo, TodoList};

    #[test]
    fn plain_text_from_html_strips_tags() {
        assert_eq!(
            plain_text_from_html("<p>Hello&nbsp;<b>world</b></p>"),
            "Hello world"
        );
    }

    #[test]
    fn prompt_includes_task_context_and_instructions() {
        let snapshot = AppSnapshot {
            todos: vec![Todo {
                id: 7,
                title: "发布版本".into(),
                notes: "<p>先跑测试</p>".into(),
                completed: false,
                priority: Priority::default(),
                due_date: Some("2027-01-02T09:00".into()),
                risk_date: None,
                external: false,
                progress: 0,
                list_id: 3,
                created_at: 0,
                updated_at: 0,
                completed_at: None,
            }],
            lists: vec![TodoList {
                id: 3,
                name: "研发".into(),
                notes: String::new(),
                color: String::new(),
                position: 0,
                created_at: 0,
            }],
            ..Default::default()
        };
        let run = TaskAiRun {
            id: 1,
            todo_id: 7,
            target_kind: AiRunTarget::Task,
            flow_run_id: None,
            flow_id: None,
            step_id: None,
            step_description: None,
            trigger: AiTrigger::Flow,
            source: AiRunSource::Trigger,
            scheduled_for: None,
            status: AiRunStatus::Pending,
            prompt: "1. 构建\n2. 发布".into(),
            result: String::new(),
            error: String::new(),
            agent: String::new(),
            created_at: 0,
            started_at: None,
            finished_at: None,
            dismissed: false,
        };
        let prompt = build_agent_prompt_for_run(&snapshot, &run, "团队约定：结果用中文");
        assert!(prompt.contains("发布版本"));
        assert!(prompt.contains("团队约定：结果用中文"));
        assert!(prompt.contains("研发"));
        assert!(prompt.contains("2027-01-02T09:00"));
        assert!(prompt.contains("先跑测试"));
        assert!(prompt.contains("1. 构建\n2. 发布"));
    }
}
