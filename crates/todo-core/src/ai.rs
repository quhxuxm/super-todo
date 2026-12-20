//! Task-level AI actions and their scheduled execution runs.
//!
//! Each task can define a prompt for two trigger moments: when it reaches its
//! risk threshold date and when it reaches its due date. Trigger evaluation is
//! kept pure here so the scheduler and tests share the same rules.

use serde::{Deserialize, Serialize};

use crate::AppSnapshot;

/// Maximum length of an AI action prompt.
pub const AI_PROMPT_MAX_CHARS: usize = 4000;

/// When a task AI action should run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AiTrigger {
    /// Reached the task's risk threshold date.
    Risk,
    /// Reached the task's due date.
    Due,
}

impl AiTrigger {
    pub const ALL: [AiTrigger; 2] = [AiTrigger::Risk, AiTrigger::Due];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Risk => "risk",
            Self::Due => "due",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "risk" => Some(Self::Risk),
            "due" => Some(Self::Due),
            _ => None,
        }
    }
}

/// Lifecycle of one AI action execution request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiRunStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl AiRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "pending" => Some(Self::Pending),
            "running" => Some(Self::Running),
            "succeeded" => Some(Self::Succeeded),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    /// Pending and running runs may still change state.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Pending | Self::Running)
    }
}

/// Why an AI action run was created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiRunSource {
    /// Created by the scheduler when the risk/due time was reached.
    Trigger,
    /// Created explicitly by the user or an agent.
    Manual,
}

impl AiRunSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trigger => "trigger",
            Self::Manual => "manual",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "trigger" => Some(Self::Trigger),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }
}

/// Persisted AI action configuration for one task and trigger moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskAiAction {
    pub todo_id: i64,
    pub trigger: AiTrigger,
    pub enabled: bool,
    pub prompt: String,
    pub updated_at: i64,
}

/// One execution request and its result, recorded against a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskAiRun {
    pub id: i64,
    pub todo_id: i64,
    pub trigger: AiTrigger,
    pub source: AiRunSource,
    /// Local `YYYY-MM-DDTHH:MM` time that triggered this run, when scheduled.
    pub scheduled_for: Option<String>,
    pub status: AiRunStatus,
    /// Snapshot of the prompt used for this run.
    pub prompt: String,
    pub result: String,
    pub error: String,
    /// Agent that executed or claimed the run.
    pub agent: String,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

/// Input for one trigger's action when saving from the settings dialog.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskAiActionInput {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub prompt: String,
}

/// Input for saving both trigger actions of a task at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTaskAiActionsInput {
    pub todo_id: i64,
    #[serde(default)]
    pub risk: TaskAiActionInput,
    #[serde(default)]
    pub due: TaskAiActionInput,
}

/// Validates and trims an action prompt. Disabled actions may keep an empty
/// prompt; enabled ones require instructions for the agent.
pub fn clean_ai_prompt(enabled: bool, prompt: &str) -> Result<String, String> {
    let prompt = prompt.trim();
    if prompt.chars().count() > AI_PROMPT_MAX_CHARS {
        return Err(crate::t_args(
            "error.ai.prompt_too_long",
            &[AI_PROMPT_MAX_CHARS.to_string()],
        ));
    }
    if enabled && prompt.is_empty() {
        return Err(crate::t("error.ai.prompt_empty").to_string());
    }
    Ok(prompt.to_string())
}

/// A scheduled trigger that has become due and has no run yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueAiTrigger {
    pub todo_id: i64,
    pub trigger: AiTrigger,
    pub scheduled_for: String,
    pub prompt: String,
}

/// Returns every enabled AI action whose risk/due time has been reached for an
/// unfinished task and has not been triggered for that exact time yet.
///
/// `now_local` uses the same lexicographically sortable `YYYY-MM-DDTHH:MM`
/// format as task dates. Past times are included so a request missed while the
/// app was closed runs once on the next launch.
pub fn due_ai_triggers(snapshot: &AppSnapshot, now_local: &str) -> Vec<DueAiTrigger> {
    let mut triggers = Vec::new();
    for todo in &snapshot.todos {
        if todo.completed {
            continue;
        }
        for (trigger, date) in [
            (AiTrigger::Risk, todo.risk_date.as_deref()),
            (AiTrigger::Due, todo.due_date.as_deref()),
        ] {
            let Some(scheduled_for) = date.map(str::trim).filter(|value| !value.is_empty()) else {
                continue;
            };
            if scheduled_for > now_local {
                continue;
            }
            let Some(action) = snapshot
                .ai_actions
                .iter()
                .find(|action| action.todo_id == todo.id && action.trigger == trigger)
                .filter(|action| action.enabled && !action.prompt.trim().is_empty())
            else {
                continue;
            };
            let already_triggered = snapshot.ai_runs.iter().any(|run| {
                run.todo_id == todo.id
                    && run.trigger == trigger
                    && run.source == AiRunSource::Trigger
                    && run.scheduled_for.as_deref() == Some(scheduled_for)
            });
            if already_triggered {
                continue;
            }
            triggers.push(DueAiTrigger {
                todo_id: todo.id,
                trigger,
                scheduled_for: scheduled_for.to_string(),
                prompt: action.prompt.clone(),
            });
        }
    }
    triggers.sort_by(|left, right| {
        left.scheduled_for
            .cmp(&right.scheduled_for)
            .then(left.todo_id.cmp(&right.todo_id))
            .then(left.trigger.as_str().cmp(right.trigger.as_str()))
    });
    triggers
}

/// Latest run for a task and trigger regardless of its status.
pub fn latest_ai_run(
    snapshot: &AppSnapshot,
    todo_id: i64,
    trigger: AiTrigger,
) -> Option<&TaskAiRun> {
    snapshot
        .ai_runs
        .iter()
        .filter(|run| run.todo_id == todo_id && run.trigger == trigger)
        .max_by_key(|run| (run.created_at, run.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Priority, Todo};

    fn todo(id: i64, due: Option<&str>, risk: Option<&str>, completed: bool) -> Todo {
        Todo {
            id,
            title: format!("任务 {id}"),
            notes: String::new(),
            completed,
            priority: Priority::Medium,
            due_date: due.map(str::to_string),
            risk_date: risk.map(str::to_string),
            external: false,
            list_id: 1,
            created_at: 0,
            updated_at: 0,
            completed_at: None,
        }
    }

    fn action(todo_id: i64, trigger: AiTrigger, enabled: bool) -> TaskAiAction {
        TaskAiAction {
            todo_id,
            trigger,
            enabled,
            prompt: format!("{} prompt", trigger.as_str()),
            updated_at: 0,
        }
    }

    fn snapshot(todos: Vec<Todo>, actions: Vec<TaskAiAction>, runs: Vec<TaskAiRun>) -> AppSnapshot {
        AppSnapshot {
            todos,
            ai_actions: actions,
            ai_runs: runs,
            ..Default::default()
        }
    }

    #[test]
    fn triggers_due_actions_once_and_skips_disabled_or_completed_tasks() {
        let now = "2026-12-18T18:00";
        let data = snapshot(
            vec![
                todo(1, Some("2026-12-19T09:00"), Some("2026-12-18T18:00"), false),
                todo(2, Some("2026-12-18T17:00"), None, true),
            ],
            vec![
                action(1, AiTrigger::Risk, true),
                action(1, AiTrigger::Due, true),
                action(2, AiTrigger::Due, true),
            ],
            vec![],
        );
        let triggers = due_ai_triggers(&data, now);
        assert_eq!(triggers.len(), 1);
        assert_eq!(triggers[0].todo_id, 1);
        assert_eq!(triggers[0].trigger, AiTrigger::Risk);
        assert_eq!(triggers[0].scheduled_for, "2026-12-18T18:00");

        let mut with_run = data.clone();
        with_run.ai_runs.push(TaskAiRun {
            id: 1,
            todo_id: 1,
            trigger: AiTrigger::Risk,
            source: AiRunSource::Trigger,
            scheduled_for: Some("2026-12-18T18:00".into()),
            status: AiRunStatus::Succeeded,
            prompt: "risk prompt".into(),
            result: "done".into(),
            error: String::new(),
            agent: "codex".into(),
            created_at: 1,
            started_at: Some(1),
            finished_at: Some(2),
        });
        assert!(due_ai_triggers(&with_run, now).is_empty());
        // A later time still triggers the due action.
        let due = due_ai_triggers(&with_run, "2026-12-19T09:00");
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].trigger, AiTrigger::Due);
    }

    #[test]
    fn changed_date_rearms_and_manual_runs_do_not_block_triggers() {
        let data = snapshot(
            vec![todo(1, Some("2026-12-19T09:00"), None, false)],
            vec![action(1, AiTrigger::Due, true)],
            vec![TaskAiRun {
                id: 3,
                todo_id: 1,
                trigger: AiTrigger::Due,
                source: AiRunSource::Manual,
                scheduled_for: Some("2026-12-19T09:00".into()),
                status: AiRunStatus::Succeeded,
                prompt: "p".into(),
                result: "r".into(),
                error: String::new(),
                agent: "cli".into(),
                created_at: 1,
                started_at: Some(1),
                finished_at: Some(2),
            }],
        );
        let triggers = due_ai_triggers(&data, "2026-12-19T09:05");
        assert_eq!(triggers.len(), 1);
    }

    #[test]
    fn validates_prompt_length_and_required_when_enabled() {
        assert!(clean_ai_prompt(true, "   ").is_err());
        assert_eq!(clean_ai_prompt(false, "   ").unwrap(), "");
        assert_eq!(clean_ai_prompt(true, "  帮我总结  ").unwrap(), "帮我总结");
        let too_long = "字".repeat(AI_PROMPT_MAX_CHARS + 1);
        assert!(clean_ai_prompt(false, &too_long).is_err());
    }
}
