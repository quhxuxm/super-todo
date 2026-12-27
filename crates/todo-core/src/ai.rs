//! Task-level AI actions and their scheduled execution runs.
//!
//! Each task can define prompts for its risk threshold date, its due date and
//! an optional repeated schedule within a local time window. Trigger evaluation
//! is kept pure here so the scheduler, UI and tests share the same rules.

use serde::{Deserialize, Serialize};

use crate::AppSnapshot;

/// Maximum length of an AI action prompt.
pub const AI_PROMPT_MAX_CHARS: usize = 4000;
pub const AI_REPEAT_INTERVAL_MIN_MINUTES: u32 = 1;
pub const AI_REPEAT_INTERVAL_MAX_MINUTES: u32 = 7 * 24 * 60;

/// When a task AI action should run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AiTrigger {
    /// Reached the task's risk threshold date.
    Risk,
    /// Reached the task's due date.
    Due,
    Repeat,
    /// Executed from a step's AI action in the task flow.
    Step,
}

impl AiTrigger {
    /// Schedulable task-level triggers (step actions are run explicitly).
    pub const ALL: [AiTrigger; 3] = [AiTrigger::Risk, AiTrigger::Due, AiTrigger::Repeat];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Risk => "risk",
            Self::Due => "due",
            Self::Repeat => "repeat",
            Self::Step => "step",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "risk" => Some(Self::Risk),
            "due" => Some(Self::Due),
            "repeat" => Some(Self::Repeat),
            "step" => Some(Self::Step),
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
    #[serde(default)]
    pub repeat_start: Option<String>,
    #[serde(default)]
    pub repeat_end: Option<String>,
    #[serde(default)]
    pub interval_minutes: Option<u32>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiRepeatSchedule {
    pub start: String,
    pub end: String,
    pub interval_minutes: u32,
}

impl AiRepeatSchedule {
    pub fn from_action(action: &TaskAiAction) -> Option<Self> {
        if action.trigger != AiTrigger::Repeat {
            return None;
        }
        let start = crate::normalize_datetime_value(action.repeat_start.as_deref()?)?;
        let end = crate::normalize_datetime_value(action.repeat_end.as_deref()?)?;
        let interval_minutes = action.interval_minutes?;
        if end <= start
            || !(AI_REPEAT_INTERVAL_MIN_MINUTES..=AI_REPEAT_INTERVAL_MAX_MINUTES)
                .contains(&interval_minutes)
        {
            return None;
        }
        Some(Self {
            start,
            end,
            interval_minutes,
        })
    }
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
    #[serde(default)]
    pub repeat_start: Option<String>,
    #[serde(default)]
    pub repeat_end: Option<String>,
    #[serde(default)]
    pub interval_minutes: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTaskAiActionsInput {
    pub todo_id: i64,
    #[serde(default)]
    pub risk: TaskAiActionInput,
    #[serde(default)]
    pub due: TaskAiActionInput,
    #[serde(default)]
    pub repeat: TaskAiActionInput,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanAiActionInput {
    pub enabled: bool,
    pub prompt: String,
    pub repeat_start: Option<String>,
    pub repeat_end: Option<String>,
    pub interval_minutes: Option<u32>,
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

/// Rejects repeat schedules whose start or end is later than the task due time.
pub fn validate_ai_repeat_due(
    start: Option<&str>,
    end: Option<&str>,
    due_date: Option<&str>,
) -> Result<(), String> {
    let Some(due) = due_date.and_then(crate::normalize_datetime_value) else {
        return Ok(());
    };
    if let Some(start) = start.and_then(crate::normalize_datetime_value) {
        if start.as_str() > due.as_str() {
            return Err(crate::t("error.ai.repeat_start_after_due").to_string());
        }
    }
    if let Some(end) = end.and_then(crate::normalize_datetime_value) {
        if end.as_str() > due.as_str() {
            return Err(crate::t("error.ai.repeat_end_after_due").to_string());
        }
    }
    Ok(())
}

/// Clean an action and enforce the task due-date limit for repeat schedules.
pub fn clean_ai_action_with_due(
    trigger: AiTrigger,
    input: &TaskAiActionInput,
    due_date: Option<&str>,
) -> Result<CleanAiActionInput, String> {
    let clean = clean_ai_action(trigger, input)?;
    if trigger == AiTrigger::Repeat {
        validate_ai_repeat_due(
            clean.repeat_start.as_deref(),
            clean.repeat_end.as_deref(),
            due_date,
        )?;
    }
    Ok(clean)
}

pub fn clean_ai_action(
    trigger: AiTrigger,
    input: &TaskAiActionInput,
) -> Result<CleanAiActionInput, String> {
    let prompt = clean_ai_prompt(input.enabled, &input.prompt)?;
    if trigger != AiTrigger::Repeat {
        return Ok(CleanAiActionInput {
            enabled: input.enabled,
            prompt,
            repeat_start: None,
            repeat_end: None,
            interval_minutes: None,
        });
    }
    let start = crate::normalize_datetime(input.repeat_start.as_deref())?;
    let end = crate::normalize_datetime(input.repeat_end.as_deref())?;
    if let Some(minutes) = input.interval_minutes {
        if !(AI_REPEAT_INTERVAL_MIN_MINUTES..=AI_REPEAT_INTERVAL_MAX_MINUTES).contains(&minutes) {
            return Err(crate::t_args(
                "error.ai.repeat_interval_invalid",
                &[
                    AI_REPEAT_INTERVAL_MIN_MINUTES.to_string(),
                    AI_REPEAT_INTERVAL_MAX_MINUTES.to_string(),
                ],
            ));
        }
    }
    if let (Some(start), Some(end)) = (start.as_deref(), end.as_deref()) {
        if end <= start {
            return Err(crate::t("error.ai.repeat_range_invalid").to_string());
        }
    }
    if input.enabled {
        if start.is_none() {
            return Err(crate::t("error.ai.repeat_start_required").to_string());
        }
        if end.is_none() {
            return Err(crate::t("error.ai.repeat_end_required").to_string());
        }
        if input.interval_minutes.is_none() {
            return Err(crate::t("error.ai.repeat_interval_required").to_string());
        }
    }
    Ok(CleanAiActionInput {
        enabled: input.enabled,
        prompt,
        repeat_start: start,
        repeat_end: end,
        interval_minutes: input.interval_minutes,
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

pub fn latest_ai_repeat_slot(schedule: &AiRepeatSchedule, now_local: &str) -> Option<String> {
    let start = parse_local_minute(&schedule.start)?;
    let end = parse_local_minute(&schedule.end)?;
    let now = parse_local_minute(now_local)?;
    if now < start || end < start {
        return None;
    }
    let effective_end = end.min(now);
    let interval = i64::from(schedule.interval_minutes.max(1));
    let slot = start + ((effective_end - start) / interval) * interval;
    Some(format_local_minute(slot))
}

pub fn next_ai_repeat_slot(schedule: &AiRepeatSchedule, now_local: &str) -> Option<String> {
    let start = parse_local_minute(&schedule.start)?;
    let end = parse_local_minute(&schedule.end)?;
    let now = parse_local_minute(now_local)?;
    if end < start || now > end {
        return None;
    }
    let interval = i64::from(schedule.interval_minutes.max(1));
    let slot = if now < start {
        start
    } else {
        start + ((now - start) / interval + 1) * interval
    };
    (slot <= end).then(|| format_local_minute(slot))
}

/// A scheduled trigger that has become due and has no run yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueAiTrigger {
    pub todo_id: i64,
    pub trigger: AiTrigger,
    pub scheduled_for: String,
    pub prompt: String,
}

///
/// `now_local` uses the same lexicographically sortable `YYYY-MM-DDTHH:MM`
/// format as task dates. Past times are included so a request missed while the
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
        if let Some(action) = snapshot.ai_actions.iter().find(|action| {
            action.todo_id == todo.id
                && action.trigger == AiTrigger::Repeat
                && action.enabled
                && !action.prompt.trim().is_empty()
        }) {
            if let Some(schedule) = AiRepeatSchedule::from_action(action) {
                if let Some(scheduled_for) = latest_ai_repeat_slot(&schedule, now_local) {
                    let already_triggered = snapshot.ai_runs.iter().any(|run| {
                        run.todo_id == todo.id
                            && run.trigger == AiTrigger::Repeat
                            && run.source == AiRunSource::Trigger
                            && run.scheduled_for.as_deref() == Some(scheduled_for.as_str())
                    });
                    if !already_triggered {
                        triggers.push(DueAiTrigger {
                            todo_id: todo.id,
                            trigger: AiTrigger::Repeat,
                            scheduled_for,
                            prompt: action.prompt.clone(),
                        });
                    }
                }
            }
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
            repeat_start: None,
            repeat_end: None,
            interval_minutes: None,
            updated_at: 0,
        }
    }

    fn repeat_action(todo_id: i64, enabled: bool) -> TaskAiAction {
        TaskAiAction {
            repeat_start: Some("2026-12-18T09:00".into()),
            repeat_end: Some("2026-12-18T10:00".into()),
            interval_minutes: Some(30),
            ..action(todo_id, AiTrigger::Repeat, enabled)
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
    #[test]
    fn repeat_slots_include_the_end_and_advance_by_interval() {
        let schedule = AiRepeatSchedule {
            start: "2026-12-18T09:00".into(),
            end: "2026-12-18T10:00".into(),
            interval_minutes: 30,
        };
        assert_eq!(latest_ai_repeat_slot(&schedule, "2026-12-18T08:59"), None);
        assert_eq!(
            latest_ai_repeat_slot(&schedule, "2026-12-18T09:00").as_deref(),
            Some("2026-12-18T09:00")
        );
        assert_eq!(
            latest_ai_repeat_slot(&schedule, "2026-12-18T09:45").as_deref(),
            Some("2026-12-18T09:30")
        );
        assert_eq!(
            latest_ai_repeat_slot(&schedule, "2026-12-18T12:00").as_deref(),
            Some("2026-12-18T10:00")
        );
        assert_eq!(
            next_ai_repeat_slot(&schedule, "2026-12-18T08:00").as_deref(),
            Some("2026-12-18T09:00")
        );
        assert_eq!(
            next_ai_repeat_slot(&schedule, "2026-12-18T09:00").as_deref(),
            Some("2026-12-18T09:30")
        );
        assert_eq!(next_ai_repeat_slot(&schedule, "2026-12-18T10:00"), None);
    }

    #[test]
    fn repeat_crosses_dates_and_handles_unaligned_end() {
        let schedule = AiRepeatSchedule {
            start: "2026-12-31T23:30".into(),
            end: "2027-01-01T00:45".into(),
            interval_minutes: 30,
        };
        assert_eq!(
            latest_ai_repeat_slot(&schedule, "2027-01-01T00:45").as_deref(),
            Some("2027-01-01T00:30")
        );
        assert_eq!(next_ai_repeat_slot(&schedule, "2027-01-01T00:30"), None);
    }

    #[test]
    fn repeat_due_uses_latest_slot_only_and_skips_after_run_exists() {
        let mut data = snapshot(
            vec![todo(1, None, None, false)],
            vec![repeat_action(1, true)],
            vec![],
        );
        let triggers = due_ai_triggers(&data, "2026-12-18T10:20");
        assert_eq!(triggers.len(), 1);
        assert_eq!(triggers[0].trigger, AiTrigger::Repeat);
        assert_eq!(triggers[0].scheduled_for, "2026-12-18T10:00");

        data.ai_runs.push(TaskAiRun {
            id: 1,
            todo_id: 1,
            trigger: AiTrigger::Repeat,
            source: AiRunSource::Trigger,
            scheduled_for: Some("2026-12-18T10:00".into()),
            status: AiRunStatus::Succeeded,
            prompt: "repeat prompt".into(),
            result: "done".into(),
            error: String::new(),
            agent: "codex".into(),
            created_at: 1,
            started_at: Some(1),
            finished_at: Some(2),
        });
        assert!(due_ai_triggers(&data, "2026-12-18T10:20").is_empty());
        assert!(due_ai_triggers(&data, "2026-12-18T12:00").is_empty());

        data.todos[0].completed = true;
        assert!(due_ai_triggers(&data, "2026-12-18T12:30").is_empty());
    }

    #[test]
    fn repeat_validation_requires_complete_enabled_schedule_and_order() {
        let input = TaskAiActionInput {
            enabled: true,
            prompt: "检查进展".into(),
            repeat_start: Some("2026-12-18T09:00".into()),
            repeat_end: Some("2026-12-18T10:00".into()),
            interval_minutes: Some(30),
        };
        let clean = clean_ai_action(AiTrigger::Repeat, &input).unwrap();
        assert_eq!(clean.repeat_start.as_deref(), Some("2026-12-18T09:00"));
        assert!(clean_ai_action(AiTrigger::Risk, &input)
            .unwrap()
            .repeat_start
            .is_none());

        let mut invalid = input.clone();
        invalid.repeat_end = Some("2026-12-18T09:00".into());
        assert!(clean_ai_action(AiTrigger::Repeat, &invalid).is_err());
        invalid = input.clone();
        invalid.interval_minutes = Some(0);
        assert!(clean_ai_action(AiTrigger::Repeat, &invalid).is_err());
        invalid = input.clone();
        invalid.repeat_start = None;
        assert!(clean_ai_action(AiTrigger::Repeat, &invalid).is_err());
        invalid = input.clone();
        invalid.enabled = false;
        invalid.repeat_start = None;
        assert!(clean_ai_action(AiTrigger::Repeat, &invalid).is_ok());

        assert!(clean_ai_action_with_due(
            AiTrigger::Repeat,
            &input,
            Some("2026-12-18T10:00"),
        )
        .is_ok());
        assert!(clean_ai_action_with_due(
            AiTrigger::Repeat,
            &input,
            Some("2026-12-18T09:30"),
        )
        .is_err());
        let mut late_end = input.clone();
        late_end.repeat_end = Some("2026-12-18T10:30".into());
        assert!(clean_ai_action_with_due(
            AiTrigger::Repeat,
            &late_end,
            Some("2026-12-18T10:00"),
        )
        .is_err());
        assert!(clean_ai_action_with_due(AiTrigger::Repeat, &late_end, None).is_ok());
    }

}
