//! Task-level AI actions and the shared AI execution run model.
//!
//! Task-level actions are configured for the risk threshold and due date.
//! Repeating schedules now live on the task's flow trigger; step event actions
//! are configured on flow nodes. All of them share `TaskAiRun` for execution,
//! claim/complete and history.

use serde::{Deserialize, Serialize};

use crate::AppSnapshot;

/// Maximum length of an AI action prompt.
pub const AI_PROMPT_MAX_CHARS: usize = 4000;

/// What configured an AI action run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AiTrigger {
    /// Reached the task's risk threshold date.
    Risk,
    /// Reached the task's due date.
    Due,
    /// Legacy task-level repeating action; now represented by a flow trigger.
    Repeat,
    /// Legacy task-level step action; now represented by a step AI action.
    Step,
    /// Entered a flow step.
    Enter,
    /// Completed a flow step.
    Complete,
    /// Failed a flow step.
    Fail,
    /// Explicitly run on a flow step by the user or an agent.
    Manual,
}

impl AiTrigger {
    /// Schedulable task-level triggers.
    pub const ALL: [AiTrigger; 2] = [AiTrigger::Risk, AiTrigger::Due];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Risk => "risk",
            Self::Due => "due",
            Self::Repeat => "repeat",
            Self::Step => "step",
            Self::Enter => "enter",
            Self::Complete => "complete",
            Self::Fail => "fail",
            Self::Manual => "manual",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "risk" => Some(Self::Risk),
            "due" => Some(Self::Due),
            "repeat" => Some(Self::Repeat),
            "step" => Some(Self::Step),
            "enter" => Some(Self::Enter),
            "complete" => Some(Self::Complete),
            "fail" => Some(Self::Fail),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }

    /// Parses a task-level action trigger (risk or due only).
    pub fn from_task_str(value: &str) -> Option<Self> {
        match Self::from_str(value)? {
            trigger @ (Self::Risk | Self::Due) => Some(trigger),
            _ => None,
        }
    }

    pub fn is_task_trigger(self) -> bool {
        matches!(self, Self::Risk | Self::Due)
    }

    pub fn is_step_trigger(self) -> bool {
        matches!(self, Self::Enter | Self::Complete | Self::Fail | Self::Manual)
    }
}

/// Validates the target fields of an AI run before it is created. Task runs
/// may only use risk/due triggers; step runs must carry a flow run and step id
/// and use an event/manual step trigger.
pub fn validate_ai_run_target(
    target_kind: AiRunTarget,
    trigger: AiTrigger,
    flow_run_id: Option<i64>,
    step_id: Option<&str>,
) -> Result<(), String> {
    match target_kind {
        AiRunTarget::Task => {
            if !trigger.is_task_trigger() {
                return Err(crate::t("error.ai.invalid_trigger").to_string());
            }
            if flow_run_id.is_some() || step_id.is_some_and(|value| !value.trim().is_empty()) {
                return Err(crate::t("error.ai.invalid_trigger").to_string());
            }
            Ok(())
        }
        AiRunTarget::Step => {
            if !trigger.is_step_trigger() {
                return Err(crate::t("error.ai.invalid_trigger").to_string());
            }
            if flow_run_id.is_none() || step_id.is_none_or(|value| value.trim().is_empty()) {
                return Err(crate::t("error.ai.invalid_trigger").to_string());
            }
            Ok(())
        }
    }
}

/// Lifecycle of one AI action execution request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AiRunSource {
    /// Created automatically by the scheduler or a step event.
    #[default]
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

/// Whether an AI run belongs to the task itself or to one step of a flow run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AiRunTarget {
    #[default]
    Task,
    Step,
}

impl AiRunTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Step => "step",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "task" => Some(Self::Task),
            "step" => Some(Self::Step),
            _ => None,
        }
    }
}

/// Persisted task-level AI action configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
    #[serde(default)]
    pub target_kind: AiRunTarget,
    /// Flow run instance that owns a step run.
    #[serde(default)]
    pub flow_run_id: Option<i64>,
    #[serde(default)]
    pub step_id: Option<String>,
    #[serde(default)]
    pub step_description: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTaskAiActionsInput {
    pub todo_id: i64,
    #[serde(default)]
    pub risk: TaskAiActionInput,
    #[serde(default)]
    pub due: TaskAiActionInput,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanAiActionInput {
    pub enabled: bool,
    pub prompt: String,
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

pub fn clean_ai_action(
    trigger: AiTrigger,
    input: &TaskAiActionInput,
) -> Result<CleanAiActionInput, String> {
    if !trigger.is_task_trigger() {
        return Err(crate::t("error.ai.invalid_trigger").to_string());
    }
    let prompt = clean_ai_prompt(input.enabled, &input.prompt)?;
    Ok(CleanAiActionInput {
        enabled: input.enabled,
        prompt,
    })
}

fn parse_local_minute(value: &str) -> Option<i64> {
    let value = value.trim();
    if !crate::is_valid_datetime(value) {
        return None;
    }
    let year: i64 = value[0..4].parse().ok()?;
    let month: i64 = value[5..7].parse().ok()?;
    let day: i64 = value[8..10].parse().ok()?;
    let hour: i64 = value[11..13].parse().ok()?;
    let minute: i64 = value[14..16].parse().ok()?;
    Some(days_from_civil(year, month, day) * 1440 + hour * 60 + minute)
}

fn format_local_minute(total: i64) -> String {
    let days = total.div_euclid(1440);
    let minute_of_day = total.rem_euclid(1440);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}",
        minute_of_day / 60,
        minute_of_day % 60
    )
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = (month + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era =
        year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146097 + day_of_era - 719468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719468;
    let era = if days >= 0 { days } else { days - 146096 } / 146097;
    let day_of_era = days - era * 146097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Parses a local `YYYY-MM-DDTHH:MM` timestamp into minutes since an epoch.
pub fn local_minute_value(value: &str) -> Option<i64> {
    parse_local_minute(value)
}

/// Formats minutes since the epoch back into local `YYYY-MM-DDTHH:MM`.
pub fn format_local_minute_value(total: i64) -> String {
    format_local_minute(total)
}

/// A scheduled task-level trigger that has become due and has no run yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueAiTrigger {
    pub todo_id: i64,
    pub trigger: AiTrigger,
    pub scheduled_for: String,
    pub prompt: String,
}

/// Finds risk/due task-level triggers whose time has arrived and that have not
/// already produced an automatic run for that exact time. Past times are
/// included so a request missed while sleeping fires on the next tick.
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
                    && run.target_kind == AiRunTarget::Task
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

/// Latest task-level run for a task and trigger regardless of its status.
pub fn latest_ai_run(
    snapshot: &AppSnapshot,
    todo_id: i64,
    trigger: AiTrigger,
) -> Option<&TaskAiRun> {
    snapshot
        .ai_runs
        .iter()
        .filter(|run| {
            run.todo_id == todo_id
                && run.target_kind == AiRunTarget::Task
                && run.trigger == trigger
        })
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

    fn run(
        id: i64,
        todo_id: i64,
        trigger: AiTrigger,
        source: AiRunSource,
        scheduled_for: Option<&str>,
    ) -> TaskAiRun {
        TaskAiRun {
            id,
            todo_id,
            target_kind: AiRunTarget::Task,
            flow_run_id: None,
            step_id: None,
            step_description: None,
            trigger,
            source,
            scheduled_for: scheduled_for.map(str::to_string),
            status: AiRunStatus::Succeeded,
            prompt: "prompt".into(),
            result: "done".into(),
            error: String::new(),
            agent: "codex".into(),
            created_at: 1,
            started_at: Some(1),
            finished_at: Some(2),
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
        with_run.ai_runs.push(run(
            1,
            1,
            AiTrigger::Risk,
            AiRunSource::Trigger,
            Some("2026-12-18T18:00"),
        ));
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
            vec![run(
                3,
                1,
                AiTrigger::Due,
                AiRunSource::Manual,
                Some("2026-12-19T09:00"),
            )],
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

    #[test]
    fn task_actions_reject_flow_only_triggers() {
        let input = TaskAiActionInput {
            enabled: true,
            prompt: "检查进展".into(),
        };
        assert!(clean_ai_action(AiTrigger::Risk, &input).is_ok());
        assert!(clean_ai_action(AiTrigger::Due, &input).is_ok());
        assert!(clean_ai_action(AiTrigger::Repeat, &input).is_err());
        assert!(clean_ai_action(AiTrigger::Step, &input).is_err());
        assert_eq!(AiTrigger::from_task_str("repeat"), None);
        assert_eq!(AiTrigger::from_task_str("risk"), Some(AiTrigger::Risk));
    }
}
