use super_todo_core::{AiRunStatus, AiTrigger, TaskAiRun};

use crate::date;
use crate::i18n::{t, t_args};

/// Most recent run across all trigger moments and steps, for compact previews.
pub fn latest_run_for_task<'a>(runs: &'a [TaskAiRun], todo_id: i64) -> Option<&'a TaskAiRun> {
    runs.iter()
        .filter(|run| !run.dismissed && run.todo_id == todo_id)
        .max_by_key(|run| (run.created_at, run.id))
}

pub fn trigger_label(trigger: AiTrigger) -> &'static str {
    t(match trigger {
        AiTrigger::Risk => "ai.trigger.risk",
        AiTrigger::Due => "ai.trigger.due",
        AiTrigger::Repeat => "ai.trigger.repeat",
        AiTrigger::Step => "ai.trigger.step",
        AiTrigger::Enter => "ai.trigger.enter",
        AiTrigger::Complete => "ai.trigger.complete",
        AiTrigger::Fail => "ai.trigger.fail",
        AiTrigger::Flow => "ai.trigger.flow",
        AiTrigger::Manual => "ai.trigger.manual",
    })
}

pub fn trigger_kind_class(trigger: AiTrigger) -> &'static str {
    match trigger {
        AiTrigger::Risk => "risk",
        AiTrigger::Due => "due",
        AiTrigger::Repeat => "repeat",
        AiTrigger::Flow
        | AiTrigger::Step
        | AiTrigger::Enter
        | AiTrigger::Complete
        | AiTrigger::Fail
        | AiTrigger::Manual => "step",
    }
}

pub fn trigger_icon(trigger: AiTrigger) -> &'static str {
    match trigger {
        AiTrigger::Risk => "alert",
        AiTrigger::Due => "calendar",
        AiTrigger::Repeat => "repeat",
        AiTrigger::Flow
        | AiTrigger::Step
        | AiTrigger::Enter
        | AiTrigger::Complete
        | AiTrigger::Fail
        | AiTrigger::Manual => "sparkle",
    }
}

pub fn status_label(status: AiRunStatus) -> &'static str {
    t(match status {
        AiRunStatus::Pending => "ai.status.pending",
        AiRunStatus::Running => "ai.status.running",
        AiRunStatus::Succeeded => "ai.status.succeeded",
        AiRunStatus::Failed => "ai.status.failed",
        AiRunStatus::Cancelled => "ai.status.cancelled",
    })
}

pub fn status_class(status: AiRunStatus) -> &'static str {
    match status {
        AiRunStatus::Succeeded => "ai-done",
        AiRunStatus::Failed => "ai-failed",
        AiRunStatus::Pending | AiRunStatus::Running => "ai-pending",
        AiRunStatus::Cancelled => "ai-off",
    }
}

pub fn run_time_label(timestamp_ms: i64) -> String {
    date::format_sync_time(timestamp_ms)
}

pub fn excerpt(text: &str, max_chars: usize) -> String {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() <= max_chars {
        cleaned
    } else {
        let mut short: String = cleaned.chars().take(max_chars).collect();
        short.push('…');
        short
    }
}

pub fn run_meta_label(run: &TaskAiRun) -> String {
    let when = run
        .finished_at
        .or(run.started_at)
        .map(run_time_label)
        .or_else(|| run.scheduled_for.clone().map(|value| value.replace('T', " ")))
        .or_else(|| (run.created_at > 0).then(|| run_time_label(run.created_at)))
        .unwrap_or_default();
    let agent = if run.agent.trim().is_empty() {
        t("ai.agent_unknown").to_string()
    } else {
        run.agent.clone()
    };
    let mut meta = t_args("ai.run_meta", &[when, agent]);
    if run.target_kind == super_todo_core::AiRunTarget::Step {
        let step = run
            .step_description
            .as_deref()
            .or(run.step_id.as_deref())
            .unwrap_or("");
        if !step.is_empty() {
            meta.push_str(&format!(" · {step}"));
        }
    }
    meta
}
