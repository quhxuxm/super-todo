//! The shared AI execution run model.
//!
//! Task flows (a plain description or an advanced flowchart) are executed as
//! task AI runs started manually or by the flow trigger. `TaskAiRun` stores
//! execution, claim/complete and history; older risk/due/step triggers remain
//! as legacy run labels only.

use serde::{Deserialize, Serialize};

/// What configured an AI action run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum AiTrigger {
    /// Legacy run created for the task's risk threshold date.
    Risk,
    /// Legacy run created for the task's due date.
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
    /// Explicitly run on a flow step by the user or an agent (legacy).
    Manual,
    /// Started by a task flow's schedule or manual run.
    Flow,
}

impl AiTrigger {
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
            Self::Flow => "flow",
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
            "flow" => Some(Self::Flow),
            _ => None,
        }
    }

    pub fn is_task_trigger(self) -> bool {
        matches!(self, Self::Flow)
    }

    pub fn is_step_trigger(self) -> bool {
        matches!(self, Self::Enter | Self::Complete | Self::Fail | Self::Manual)
    }
}

/// Validates the target fields of an AI run before it is created. New task
/// runs only use the flow trigger; legacy step runs must carry a flow run and
/// step id and use an event/manual step trigger.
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

/// One execution request and its result, recorded against a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskAiRun {
    pub id: i64,
    pub todo_id: i64,
    #[serde(default)]
    pub target_kind: AiRunTarget,
    /// Flow run instance that owns a legacy step run.
    #[serde(default)]
    pub flow_run_id: Option<i64>,
    /// Task flow/execution that generated this run.
    #[serde(default)]
    pub flow_id: Option<i64>,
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
    /// True when the user cleared this finished result. The row stays as a
    /// minimal tombstone so scheduled triggers are not re-run for the same slot.
    #[serde(default)]
    pub dismissed: bool,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_flow_is_a_new_task_trigger() {
        assert!(AiTrigger::Flow.is_task_trigger());
        assert!(!AiTrigger::Risk.is_task_trigger());
        assert!(!AiTrigger::Due.is_task_trigger());
        assert!(AiTrigger::Risk.is_step_trigger() == false);
        assert!(validate_ai_run_target(AiRunTarget::Task, AiTrigger::Flow, None, None).is_ok());
        assert!(validate_ai_run_target(AiRunTarget::Task, AiTrigger::Risk, None, None).is_err());
        assert!(validate_ai_run_target(AiRunTarget::Task, AiTrigger::Due, None, None).is_err());
    }
}
