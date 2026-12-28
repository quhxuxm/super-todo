//! Task step list (with inline branch/loop editing) and flowchart editor.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

use dioxus::prelude::*;
use gloo_timers::future::TimeoutFuture;
use dioxus::html::input_data::MouseButton;
use dioxus::html::Modifiers;
use dioxus::web::WebEventExt;
use wasm_bindgen::JsCast;
use super_todo_core::{
    next_flow_trigger_slot, AiRunStatus, FlowBranch, FlowEdge, FlowNode, FlowNodeType, FlowRepeat,
    FlowRunStatus, FlowStepState, FlowStepStatus, ProgressMode, StepAiAction, StepAiTrigger,
    TaskAiRun, TaskFlow,
    TaskFlowInput, TaskFlowRecord, TaskFlowRun, FLOW_COORD_MAX, FLOW_COORD_MIN,
    FLOW_DESCRIPTION_MAX_CHARS, FLOW_MAX_BRANCHES, FLOW_TRIGGER_INTERVAL_MAX_MINUTES,
    FLOW_TRIGGER_INTERVAL_MIN_MINUTES, STEP_AI_PROMPT_MAX_CHARS,
};

use crate::components::ai_action_modal::{
    excerpt, status_class, status_label, trigger_label,
};
use crate::components::date_field::DateField;
use crate::components::icons::Icon;
use crate::date;
use crate::i18n::{t, t_args, tr};

fn live_text(raw: &str, max: usize) -> String {
    raw.chars().take(max).collect()
}

fn apply_mutation(
    todo_id: i64,
    mut record: Signal<TaskFlowRecord>,
    id: &str,
    on_save: EventHandler<TaskFlowInput>,
    f: impl FnOnce(&mut TaskFlowRecord, &str),
) {
    let mut next = record();
    f(&mut next, id);
    commit_record(todo_id, record, on_save, next);
}

#[cfg(target_arch = "wasm32")]
fn now_ms() -> i64 {
    js_sys::Date::now() as i64
}

#[cfg(not(target_arch = "wasm32"))]
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

static UID_COUNTER: AtomicU64 = AtomicU64::new(0);

fn uid(prefix: &str) -> String {
    let seq = UID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{}{}{}", prefix, now_ms() % 10_000_000, seq)
}

pub fn record_for(flows: &[TaskFlowRecord], todo_id: i64) -> TaskFlowRecord {
    flows
        .iter()
        .find(|record| record.todo_id == todo_id)
        .cloned()
        .unwrap_or_else(|| TaskFlowRecord::new(todo_id, 0))
}

fn make_input(todo_id: i64, record: &TaskFlowRecord) -> TaskFlowInput {
    TaskFlowInput {
        todo_id,
        mode: record.mode,
        manual_progress: record.manual_progress,
        flow: record.flow.clone(),
        trigger: record.trigger.clone(),
    }
}

fn commit_record(
    todo_id: i64,
    mut record: Signal<TaskFlowRecord>,
    on_save: EventHandler<TaskFlowInput>,
    mut next: TaskFlowRecord,
) {
    next.updated_at = now_ms();
    record.set(next.clone());
    on_save.call(make_input(todo_id, &next));
}

fn node_type_label(kind: FlowNodeType) -> &'static str {
    match kind {
        FlowNodeType::Step => "flow.node_type.step",
        FlowNodeType::Start => "flow.node_type.start",
        FlowNodeType::Decision => "flow.node_type.decision",
        FlowNodeType::End => "flow.node_type.end",
    }
}

fn flow_step_status_label(status: FlowStepStatus) -> String {
    let key = match status {
        FlowStepStatus::Pending => "flow.step.status.pending",
        FlowStepStatus::Active => "flow.step.status.active",
        FlowStepStatus::Done => "flow.step.status.done",
        FlowStepStatus::Failed => "flow.step.status.failed",
        FlowStepStatus::Skipped => "flow.step.status.skipped",
    };
    t(key).to_string()
}

fn min_size(kind: FlowNodeType) -> (f32, f32) {
    match kind {
        FlowNodeType::Decision => (140.0, 110.0),
        FlowNodeType::Start | FlowNodeType::End => (110.0, 44.0),
        FlowNodeType::Step => (140.0, 60.0),
    }
}

// ==========================================================================
// Task progress card (shown in the task info tab) and grouped flow section
// ==========================================================================

/// Task progress lives in the task info tab. It can switch between step-based
/// progress (from the latest flow run) and a manually entered percentage.
#[component]
pub fn FlowProgressCard(
    todo_id: i64,
    record: Signal<TaskFlowRecord>,
    flow_runs: Vec<TaskFlowRun>,
    on_save: EventHandler<TaskFlowInput>,
    on_open_ai: EventHandler<()>,
) -> Element {
    let current = record();
    let mode = current.mode;
    let progress = current.progress_with_runs(&flow_runs);
    let (done_count, step_total) = current.step_counts_with_runs(&flow_runs);

    let save = {
        let on_save = on_save;
        move |next: TaskFlowRecord| commit_record(todo_id, record, on_save, next)
    };
    let set_mode = {
        let save = save;
        move |next_mode: ProgressMode| {
            let mut next = record();
            next.mode = next_mode;
            save(next);
        }
    };
    let set_manual = {
        let save = save;
        move |value: i64| {
            let mut next = record();
            next.manual_progress = value.clamp(0, 100) as u8;
            save(next);
        }
    };

    rsx! {
        div { class: "flow-progress-card task-info-progress",
            div { class: "flow-section-head",
                div { class: "flow-section-title",
                    {t("flow.progress")}
                }
                div { class: "flow-seg", role: "group", aria_label: t("flow.progress"),
                    button {
                        r#type: "button",
                        class: if mode == ProgressMode::Steps { "on" } else { "" },
                        onclick: move |_| set_mode(ProgressMode::Steps),
                        {t("flow.mode.steps")}
                    }
                    button {
                        r#type: "button",
                        class: if mode == ProgressMode::Manual { "on" } else { "" },
                        onclick: move |_| set_mode(ProgressMode::Manual),
                        {t("flow.mode.manual")}
                    }
                }
            }
            div { class: "flow-progress-hero",
                div { class: if progress == 100 { "flow-progress-big full" } else { "flow-progress-big" }, "{progress}%" }
                div { class: "flow-track",
                    div { class: if progress == 100 { "flow-fill full" } else { "flow-fill" }, style: "width: {progress}%;" }
                }
            }
            div { class: "flow-hint",
                if mode == ProgressMode::Steps {
                    {t_args("flow.steps_hint", &[done_count.to_string(), step_total.to_string()])}
                } else {
                    {t("flow.manual_hint")}
                }
                " "
                button {
                    r#type: "button",
                    class: "flow-link",
                    onclick: move |_| on_open_ai.call(()),
                    {t("flow.open_in_ai")}
                }
            }
            if mode == ProgressMode::Manual {
                div { class: "flow-manual-row",
                    input {
                        r#type: "range", min: "0", max: "100",
                        value: "{progress}",
                        oninput: move |event| {
                            if let Ok(v) = event.value().parse::<i64>() { set_manual(v); }
                        }
                    }
                    input {
                        class: "flow-num-input", r#type: "number", min: "0", max: "100",
                        value: "{progress}",
                        onchange: move |event| {
                            if let Ok(v) = event.value().parse::<i64>() { set_manual(v); }
                        }
                    }
                    span { class: "flow-hint", "%" }
                }
            }
        }
    }
}

/// Task flow group in the AI actions tab. Configures the trigger schedule and
/// opens the flow diagram; execution state is shown directly inside the diagram.
#[component]
pub fn FlowGroup(
    todo_id: i64,
    record: Signal<TaskFlowRecord>,
    flow_runs: Vec<TaskFlowRun>,
    on_save: EventHandler<TaskFlowInput>,
    on_open_editor: EventHandler<Option<String>>,
    on_run_flow: EventHandler<()>,
    on_cancel_flow: EventHandler<i64>,
) -> Element {
    let current = record();
    let trigger = current.trigger.clone();
    let start_at = trigger.start_at.clone().unwrap_or_default();
    let interval = trigger
        .repeat
        .as_ref()
        .map(|repeat| repeat.interval_minutes)
        .unwrap_or(60);
    let repeat_end = trigger
        .repeat
        .as_ref()
        .and_then(|repeat| repeat.end_at.clone())
        .unwrap_or_default();
    let repeat_enabled = trigger.repeat.is_some();
    let next_slot = next_flow_trigger_slot(&trigger, &date::local_now_minute());
    let next_slot_label = next_slot
        .as_ref()
        .map(|slot| slot.replace('T', " "));
    let flow_ai_count = current.flow.ai_step_count();

    let active_run = flow_runs
        .iter()
        .rev()
        .find(|run| run.todo_id == todo_id && run.is_active())
        .cloned();
    let has_steps = current.flow.step_nodes().next().is_some();

    let repeat_summary = trigger.repeat.as_ref().map(|repeat| {
        let mut text = t_args(
            "flow.trigger.every_minutes",
            &[repeat.interval_minutes.to_string()],
        );
        if let Some(end) = repeat
            .end_at
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            text.push_str(&t_args(
                "flow.trigger.until",
                &[end.replace('T', " ")],
            ));
        }
        text
    });
    let summary = if trigger.enabled {
        let mut parts = vec![match next_slot_label.as_ref() {
            Some(slot) => t_args("flow.trigger.summary_enabled", &[slot.clone()]),
            None => t("flow.trigger.summary_no_next").to_string(),
        }];
        if let Some(repeat_text) = repeat_summary {
            parts.push(repeat_text);
        }
        parts.join(" · ")
    } else {
        t("flow.trigger.summary_disabled").to_string()
    };

    let save = {
        let on_save = on_save;
        move |next: TaskFlowRecord| commit_record(todo_id, record, on_save, next)
    };
    let toggle_trigger = {
        let save = save;
        move |_| {
            let mut next = record();
            let turning_on = !next.trigger.enabled;
            next.trigger.enabled = turning_on;
            if turning_on
                && next
                    .trigger
                    .start_at
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty())
            {
                next.trigger.start_at = Some(format!(
                    "{}T09:00",
                    date::add_days(&date::today_iso(), 1)
                ));
            }
            save(next);
        }
    };
    let change_start = {
        let save = save;
        move |value: String| {
            let mut next = record();
            next.trigger.start_at = if value.trim().is_empty() {
                None
            } else {
                Some(value)
            };
            save(next);
        }
    };
    let toggle_repeat = {
        let save = save;
        move |checked: bool| {
            let mut next = record();
            if checked {
                let end_at = next.trigger.repeat.as_ref().and_then(|r| r.end_at.clone());
                next.trigger.repeat = Some(FlowRepeat {
                    interval_minutes: 60,
                    end_at,
                });
            } else {
                next.trigger.repeat = None;
            }
            save(next);
        }
    };
    let change_interval = {
        let save = save;
        move |value: String| {
            let Ok(parsed) = value.trim().parse::<u32>() else {
                return;
            };
            let minutes = parsed.clamp(
                FLOW_TRIGGER_INTERVAL_MIN_MINUTES,
                FLOW_TRIGGER_INTERVAL_MAX_MINUTES,
            );
            let mut next = record();
            if let Some(repeat) = next.trigger.repeat.as_mut() {
                repeat.interval_minutes = minutes;
                save(next);
            }
        }
    };
    let change_end = {
        let save = save;
        move |value: String| {
            let mut next = record();
            if let Some(repeat) = next.trigger.repeat.as_mut() {
                repeat.end_at = if value.trim().is_empty() {
                    None
                } else {
                    Some(value)
                };
                save(next);
            }
        }
    };

    rsx! {
        section { class: "edit-ai-group flow-group-card",
            div { class: "edit-ai-group-head",
                div { class: "edit-ai-group-heading",
                    span { class: "edit-ai-group-icon coral", Icon { name: "list", size: 15 } }
                    div { class: "edit-ai-group-copy",
                        div { class: "edit-ai-group-title", {t("flow.group.title")} }
                        div { class: "edit-ai-group-summary", "{summary}" }
                    }
                }
                div { class: "edit-ai-group-meta",
                    span { class: if trigger.enabled { "flow-summary-tag green" } else { "flow-summary-tag muted" },
                        {t("flow.trigger.title")}
                    }
                    span { class: "flow-summary-tag purple",
                        {format!("{} · {}", t("flow.ai_chip"), flow_ai_count)}
                    }
                }
            }
            div { class: "edit-ai-group-body flow-group-body",
                div { class: "flow-block flow-trigger-block",
                    div { class: "flow-trigger-top",
                        div { class: "flow-trigger-heading",
                            span { class: "flow-trigger-title", {t("flow.trigger.title")} }
                            if trigger.enabled {
                                if let Some(slot) = next_slot_label.as_ref() {
                                    span { class: "flow-next-slot", {slot.clone()} }
                                }
                            }
                        }
                        div { class: "flow-trigger-actions",
                            button {
                                r#type: "button",
                                class: "flow-tool primary",
                                disabled: active_run.is_some() || !has_steps,
                                onclick: move |_| on_run_flow.call(()),
                                {t("flow.run.start")}
                            }
                            if let Some(run) = active_run.as_ref() {
                                button {
                                    r#type: "button",
                                    class: "flow-tool",
                                    onclick: {
                                        let run_id = run.id;
                                        move |_| on_cancel_flow.call(run_id)
                                    },
                                    {t("flow.run.cancel")}
                                }
                            }
                            button {
                                r#type: "button",
                                class: "flow-tool",
                                onclick: move |_| on_open_editor.call(None),
                                {t("flow.edit_flow")}
                            }
                            button {
                                r#type: "button",
                                class: if trigger.enabled { "switch on" } else { "switch" },
                                role: "switch",
                                aria_checked: if trigger.enabled { "true" } else { "false" },
                                aria_label: t("flow.trigger.enable"),
                                onclick: toggle_trigger,
                            }
                        }
                    }
                    div { class: "flow-trigger-form",
                        div { class: "flow-trigger-field",
                            span { class: "flow-trigger-label", {t("flow.trigger.start")} }
                            DateField {
                                id: "flow-trigger-start".to_string(),
                                label: t("flow.trigger.start").to_string(),
                                value: start_at.clone(),
                                today: date::today_iso(),
                                compact: false,
                                disabled: !trigger.enabled,
                                on_change: change_start,
                            }
                        }
                        div { class: "flow-trigger-field",
                            span { class: "flow-trigger-label", {t("flow.trigger.end")} }
                            DateField {
                                id: "flow-trigger-end".to_string(),
                                label: t("flow.trigger.end").to_string(),
                                value: repeat_end.clone(),
                                today: date::today_iso(),
                                compact: false,
                                disabled: !trigger.enabled || !repeat_enabled,
                                on_change: change_end,
                            }
                        }
                        div {
                            class: if repeat_enabled {
                                "flow-trigger-field flow-trigger-repeat-field"
                            } else {
                                "flow-trigger-field flow-trigger-repeat-field off"
                            },
                            span { class: "flow-trigger-label", {t("flow.trigger.repeat")} }
                            div { class: "flow-repeat-control",
                                button {
                                    r#type: "button",
                                    class: if repeat_enabled { "switch on" } else { "switch" },
                                    role: "switch",
                                    aria_checked: if repeat_enabled { "true" } else { "false" },
                                    aria_label: t("flow.trigger.repeat"),
                                    disabled: !trigger.enabled,
                                    onclick: move |_| toggle_repeat(!repeat_enabled),
                                }
                                if repeat_enabled {
                                    span { class: "flow-repeat-prefix", {t("flow.trigger.every")} }
                                    input {
                                        class: "flow-interval-input",
                                        r#type: "number",
                                        min: "{FLOW_TRIGGER_INTERVAL_MIN_MINUTES}",
                                        max: "{FLOW_TRIGGER_INTERVAL_MAX_MINUTES}",
                                        value: "{interval}",
                                        disabled: !trigger.enabled,
                                        onchange: move |event| change_interval(event.value()),
                                    }
                                    span { class: "flow-repeat-unit", {t("flow.trigger.minutes")} }
                                } else {
                                    span { class: "flow-repeat-off-text", {t("flow.trigger.repeat_off")} }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ==========================================================================
// Flowchart geometry helpers
// ==========================================================================

/// Point on the node border along the ray from its center toward `toward`.
fn node_border_toward(node: &FlowNode, toward: (f32, f32)) -> (f32, f32) {
    let (w, h) = node.size();
    let cx = node.x + w / 2.0;
    let cy = node.y + h / 2.0;
    let dx = toward.0 - cx;
    let dy = toward.1 - cy;
    if dx.abs() < 0.001 && dy.abs() < 0.001 {
        return (cx, cy);
    }
    if node.node_type == FlowNodeType::Decision {
        let hw = (w / 2.0 - 4.0).max(1.0);
        let hh = (h / 2.0 - 4.0).max(1.0);
        let denom = dx.abs() / hw + dy.abs() / hh;
        if denom < 0.001 {
            return (cx, cy);
        }
        let t = 1.0 / denom;
        return (cx + dx * t, cy + dy * t);
    }
    let hw = (w / 2.0).max(1.0);
    let hh = (h / 2.0).max(1.0);
    let tx = if dx.abs() > 0.001 { hw / dx.abs() } else { f32::MAX };
    let ty = if dy.abs() > 0.001 { hh / dy.abs() } else { f32::MAX };
    let t = tx.min(ty);
    (cx + dx * t, cy + dy * t)
}

fn node_center(node: &FlowNode) -> (f32, f32) {
    let (w, h) = node.size();
    (node.x + w / 2.0, node.y + h / 2.0)
}

fn border_normal(node: &FlowNode, point: (f32, f32)) -> (f32, f32) {
    let (w, h) = node.size();
    let center = node_center(node);
    let dx = point.0 - center.0;
    let dy = point.1 - center.1;
    let sx = dx.abs() / (w * 0.5).max(1e-3);
    let sy = dy.abs() / (h * 0.5).max(1e-3);
    if sx >= sy {
        (if dx >= 0.0 { 1.0 } else { -1.0 }, 0.0)
    } else {
        (0.0, if dy >= 0.0 { 1.0 } else { -1.0 })
    }
}

fn cubic_controls(
    start: (f32, f32),
    tip: (f32, f32),
    source_normal: (f32, f32),
    target_normal: (f32, f32),
) -> ((f32, f32), (f32, f32)) {
    let horizontal = source_normal.0.abs() >= source_normal.1.abs();
    let span = if horizontal {
        (tip.0 - start.0).abs()
    } else {
        (tip.1 - start.1).abs()
    };
    let min_control = if horizontal { 36.0 } else { 28.0 };
    let control = (span * 0.5).max(min_control);
    (
        (
            start.0 + source_normal.0 * control,
            start.1 + source_normal.1 * control,
        ),
        (
            tip.0 + target_normal.0 * control,
            tip.1 + target_normal.1 * control,
        ),
    )
}

fn curved_edge(
    start: (f32, f32),
    tip: (f32, f32),
    source_normal: (f32, f32),
    target_normal: (f32, f32),
) -> String {
    let (c1, c2) = cubic_controls(start, tip, source_normal, target_normal);
    format!(
        "M {:.1} {:.1} C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1}",
        start.0, start.1, c1.0, c1.1, c2.0, c2.1, tip.0, tip.1
    )
}

fn cubic_midpoint(
    p: (f32, f32),
    q: (f32, f32),
    c1: (f32, f32),
    c2: (f32, f32),
) -> (f32, f32) {
    (
        (p.0 + 3.0 * c1.0 + 3.0 * c2.0 + q.0) / 8.0,
        (p.1 + 3.0 * c1.1 + 3.0 * c2.1 + q.1) / 8.0,
    )
}

fn edge_source_anchor(from: &FlowNode, _port: &str, toward: (f32, f32)) -> (f32, f32) {
    node_border_toward(from, toward)
}

fn edge_port_points(flow: &TaskFlow, edge: &FlowEdge) -> Option<((f32, f32), (f32, f32))> {
    let from = flow.node(&edge.from)?;
    let to = flow.node(&edge.to)?;
    let from_center = node_center(from);
    let to_center = node_center(to);
    let source_toward = edge.bends.first().copied().unwrap_or(to_center);
    let target_toward = edge.bends.last().copied().unwrap_or(from_center);
    let p = edge_source_anchor(from, &edge.port, source_toward);
    let q = node_border_toward(to, target_toward);
    Some((p, q))
}

fn smooth_path(points: &[(f32, f32)]) -> String {
    if points.len() < 2 {
        return String::new();
    }
    let mut d = format!("M {:.1} {:.1}", points[0].0, points[0].1);
    for i in 0..points.len() - 1 {
        let p0 = if i == 0 { points[i] } else { points[i - 1] };
        let p1 = points[i];
        let p2 = points[i + 1];
        let p3 = if i + 2 < points.len() { points[i + 2] } else { points[i + 1] };
        let c1 = (p1.0 + (p2.0 - p0.0) / 6.0, p1.1 + (p2.1 - p0.1) / 6.0);
        let c2 = (p2.0 - (p3.0 - p1.0) / 6.0, p2.1 - (p3.1 - p1.1) / 6.0);
        d.push_str(&format!(
            " C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1}",
            c1.0, c1.1, c2.0, c2.1, p2.0, p2.1
        ));
    }
    d
}

fn polyline_midpoint(points: &[(f32, f32)]) -> (f32, f32) {
    if points.is_empty() {
        return (0.0, 0.0);
    }
    let mut total = 0.0f32;
    for pair in points.windows(2) {
        total += ((pair[1].0 - pair[0].0).powi(2) + (pair[1].1 - pair[0].1).powi(2)).sqrt();
    }
    if total < 0.001 {
        return points[0];
    }
    let half = total / 2.0;
    let mut walked = 0.0f32;
    for pair in points.windows(2) {
        let len = ((pair[1].0 - pair[0].0).powi(2) + (pair[1].1 - pair[0].1).powi(2)).sqrt();
        if walked + len >= half && len > 0.001 {
            let t = (half - walked) / len;
            return (
                pair[0].0 + (pair[1].0 - pair[0].0) * t,
                pair[0].1 + (pair[1].1 - pair[0].1) * t,
            );
        }
        walked += len;
    }
    *points.last().unwrap_or(&points[0])
}

// ==========================================================================
// Flow layout schemes and automatic edge routing
// ==========================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum FlowLayoutMode {
    Horizontal,
    Vertical,
    Tree,
    Star,
}

impl FlowLayoutMode {
    const ALL: [Self; 4] = [Self::Horizontal, Self::Vertical, Self::Tree, Self::Star];

    fn label_key(self) -> &'static str {
        match self {
            Self::Horizontal => "graph.mode.horizontal",
            Self::Vertical => "graph.mode.vertical",
            Self::Tree => "graph.mode.tree",
            Self::Star => "graph.mode.star",
        }
    }
}

fn flow_outgoing(flow: &TaskFlow, node: &FlowNode) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if node.node_type == FlowNodeType::Decision {
        for branch in &node.branches {
            if let Some(edge) = flow
                .edges
                .iter()
                .find(|e| e.from == node.id && e.port == branch.id)
            {
                if edge.to != node.id && !out.contains(&edge.to) {
                    out.push(edge.to.clone());
                }
            }
        }
    }
    for edge in &flow.edges {
        if edge.from == node.id && edge.to != node.id && !out.contains(&edge.to) {
            out.push(edge.to.clone());
        }
    }
    out
}

fn flow_layers(flow: &TaskFlow) -> HashMap<String, usize> {
    let mut layers: HashMap<String, usize> = HashMap::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    let has_incoming = |id: &str| flow.edges.iter().any(|e| e.to == id && e.from != id);
    let mut seeds: Vec<String> = Vec::new();
    if let Some(start) = flow.nodes.iter().find(|n| n.node_type == FlowNodeType::Start) {
        seeds.push(start.id.clone());
    }
    for node in &flow.nodes {
        if !seeds.contains(&node.id) && !has_incoming(&node.id) {
            seeds.push(node.id.clone());
        }
    }
    for node in &flow.nodes {
        if !seeds.contains(&node.id) {
            seeds.push(node.id.clone());
        }
    }
    for root in seeds {
        if layers.contains_key(&root) || flow.node(&root).is_none() {
            continue;
        }
        layers.insert(root.clone(), 0);
        queue.push_back(root);
        while let Some(id) = queue.pop_front() {
            let layer = layers.get(&id).copied().unwrap_or(0);
            let Some(node) = flow.node(&id) else { continue };
            for target in flow_outgoing(flow, node) {
                if !layers.contains_key(&target) && flow.node(&target).is_some() {
                    layers.insert(target.clone(), layer + 1);
                    queue.push_back(target);
                }
            }
        }
    }
    layers
}

fn flow_layer_groups(flow: &TaskFlow) -> Vec<Vec<String>> {
    let layers = flow_layers(flow);
    let max_layer = layers.values().copied().max().unwrap_or(0);
    let mut groups = vec![Vec::new(); max_layer + 1];
    for node in &flow.nodes {
        let layer = layers.get(&node.id).copied().unwrap_or(0).min(max_layer);
        groups[layer].push(node.id.clone());
    }
    let mut positions: HashMap<String, f32> = HashMap::new();
    for (layer, group) in groups.iter_mut().enumerate() {
        if layer > 0 {
            let mut scored: Vec<(f32, usize, String)> = group
                .iter()
                .enumerate()
                .map(|(i, id)| {
                    let mut total = 0.0;
                    let mut count = 0usize;
                    for edge in &flow.edges {
                        if edge.to == *id && edge.from != *id {
                            if let Some(pos) = positions.get(&edge.from) {
                                total += *pos;
                                count += 1;
                            }
                        }
                    }
                    let score = if count > 0 { total / count as f32 } else { i as f32 };
                    (score, i, id.clone())
                })
                .collect();
            scored.sort_by(|a, b| {
                a.0.partial_cmp(&b.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.1.cmp(&b.1))
            });
            *group = scored.into_iter().map(|(_, _, id)| id).collect();
        }
        for (i, id) in group.iter().enumerate() {
            positions.insert(id.clone(), i as f32);
        }
    }
    groups
}

fn layout_flow_layered(flow: &mut TaskFlow, horizontal: bool) {
    let sizes: HashMap<String, (f32, f32)> = flow
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n.size()))
        .collect();
    let size_of = |id: &str| sizes.get(id).copied().unwrap_or((196.0, 74.0));
    let groups = flow_layer_groups(flow);
    let margin = 60.0f32;
    if horizontal {
        let gap_x = 110.0f32;
        let gap_y = 46.0f32;
        let col_w: Vec<f32> = groups
            .iter()
            .map(|g| g.iter().map(|id| size_of(id).0).fold(0.0, f32::max))
            .collect();
        let col_h: Vec<f32> = groups
            .iter()
            .map(|g| {
                if g.is_empty() {
                    0.0
                } else {
                    let sum: f32 = g.iter().map(|id| size_of(id).1).sum();
                    sum + gap_y * (g.len() - 1) as f32
                }
            })
            .collect();
        let max_h = col_h.iter().copied().fold(0.0, f32::max);
        let mut x = margin;
        for (layer, group) in groups.iter().enumerate() {
            if group.is_empty() {
                continue;
            }
            let mut y = margin + (max_h - col_h[layer]) / 2.0;
            for id in group {
                let (w, h) = size_of(id);
                if let Some(node) = flow.node_mut(id) {
                    node.x = x + (col_w[layer] - w) / 2.0;
                    node.y = y;
                }
                y += h + gap_y;
            }
            x += col_w[layer] + gap_x;
        }
    } else {
        let gap_x = 60.0f32;
        let gap_y = 96.0f32;
        let row_h: Vec<f32> = groups
            .iter()
            .map(|g| g.iter().map(|id| size_of(id).1).fold(0.0, f32::max))
            .collect();
        let row_w: Vec<f32> = groups
            .iter()
            .map(|g| {
                if g.is_empty() {
                    0.0
                } else {
                    let sum: f32 = g.iter().map(|id| size_of(id).0).sum();
                    sum + gap_x * (g.len() - 1) as f32
                }
            })
            .collect();
        let max_w = row_w.iter().copied().fold(0.0, f32::max);
        let mut y = margin;
        for (layer, group) in groups.iter().enumerate() {
            if group.is_empty() {
                continue;
            }
            let mut x = margin + (max_w - row_w[layer]) / 2.0;
            for id in group {
                let (w, h) = size_of(id);
                if let Some(node) = flow.node_mut(id) {
                    node.x = x;
                    node.y = y + (row_h[layer] - h) / 2.0;
                }
                x += w + gap_x;
            }
            y += row_h[layer] + gap_y;
        }
    }
}

fn flow_tree_walk(
    id: &str,
    depth: usize,
    flow: &TaskFlow,
    children: &mut HashMap<String, Vec<String>>,
    depths: &mut HashMap<String, usize>,
    visited: &mut HashSet<String>,
) {
    if !visited.insert(id.to_string()) {
        return;
    }
    depths.insert(id.to_string(), depth);
    let Some(node) = flow.node(id) else { return };
    for target in flow_outgoing(flow, node) {
        if visited.contains(&target) {
            continue;
        }
        children.entry(id.to_string()).or_default().push(target.clone());
        flow_tree_walk(&target, depth + 1, flow, children, depths, visited);
    }
}

fn flow_tree_measure(
    id: &str,
    children: &HashMap<String, Vec<String>>,
    sizes: &HashMap<String, (f32, f32)>,
    memo: &mut HashMap<String, f32>,
) -> f32 {
    if let Some(width) = memo.get(id) {
        return *width;
    }
    let own = sizes.get(id).map(|s| s.0).unwrap_or(196.0);
    let gap = 44.0f32;
    let child_ids = children.get(id).cloned().unwrap_or_default();
    let mut total = 0.0f32;
    for child in &child_ids {
        total += flow_tree_measure(child, children, sizes, memo);
    }
    if child_ids.len() > 1 {
        total += gap * (child_ids.len() - 1) as f32;
    }
    let width = own.max(total);
    memo.insert(id.to_string(), width);
    width
}

fn flow_tree_assign_x(
    id: &str,
    center_x: f32,
    children: &HashMap<String, Vec<String>>,
    sizes: &HashMap<String, (f32, f32)>,
    memo: &HashMap<String, f32>,
    xs: &mut HashMap<String, f32>,
) {
    let own = sizes.get(id).map(|s| s.0).unwrap_or(196.0);
    xs.insert(id.to_string(), center_x - own / 2.0);
    let child_ids = children.get(id).cloned().unwrap_or_default();
    if child_ids.is_empty() {
        return;
    }
    let gap = 44.0f32;
    let total: f32 = child_ids
        .iter()
        .map(|c| memo.get(c).copied().unwrap_or(0.0))
        .sum::<f32>()
        + gap * (child_ids.len() - 1) as f32;
    let mut cursor = center_x - total / 2.0;
    for child in child_ids {
        let w = memo.get(&child).copied().unwrap_or(0.0);
        flow_tree_assign_x(&child, cursor + w / 2.0, children, sizes, memo, xs);
        cursor += w + gap;
    }
}

fn layout_flow_tree(flow: &mut TaskFlow) {
    let sizes: HashMap<String, (f32, f32)> = flow
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n.size()))
        .collect();
    let mut children: HashMap<String, Vec<String>> = HashMap::new();
    let mut depths: HashMap<String, usize> = HashMap::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut seeds: Vec<String> = Vec::new();
    if let Some(start) = flow.nodes.iter().find(|n| n.node_type == FlowNodeType::Start) {
        seeds.push(start.id.clone());
    }
    for node in &flow.nodes {
        let has_incoming = flow.edges.iter().any(|e| e.to == node.id && e.from != node.id);
        if !has_incoming && !seeds.contains(&node.id) {
            seeds.push(node.id.clone());
        }
    }
    for node in &flow.nodes {
        if !seeds.contains(&node.id) {
            seeds.push(node.id.clone());
        }
    }
    let mut roots: Vec<String> = Vec::new();
    for root in seeds {
        if visited.contains(&root) {
            continue;
        }
        roots.push(root.clone());
        flow_tree_walk(
            &root,
            0,
            flow,
            &mut children,
            &mut depths,
            &mut visited,
        );
    }
    let mut memo: HashMap<String, f32> = HashMap::new();
    for root in &roots {
        flow_tree_measure(root, &children, &sizes, &mut memo);
    }
    let mut xs: HashMap<String, f32> = HashMap::new();
    let mut cursor = 60.0f32;
    for root in &roots {
        let block_w = memo.get(root).copied().unwrap_or(196.0);
        flow_tree_assign_x(root, cursor + block_w / 2.0, &children, &sizes, &memo, &mut xs);
        cursor += block_w + 64.0;
    }
    let max_depth = depths.values().copied().max().unwrap_or(0);
    let mut row_h = vec![0.0f32; max_depth + 1];
    for node in &flow.nodes {
        let depth = depths.get(&node.id).copied().unwrap_or(0).min(max_depth);
        let h = sizes.get(&node.id).map(|s| s.1).unwrap_or(74.0);
        row_h[depth] = row_h[depth].max(h);
    }
    let gap_y = 96.0f32;
    let mut row_top = vec![0.0f32; max_depth + 1];
    let mut y = 60.0f32;
    for depth in 0..=max_depth {
        row_top[depth] = y;
        y += row_h[depth] + gap_y;
    }
    for node in &mut flow.nodes {
        let depth = depths.get(&node.id).copied().unwrap_or(0).min(max_depth);
        let h = sizes.get(&node.id).map(|s| s.1).unwrap_or(74.0);
        if let Some(x) = xs.get(&node.id).copied() {
            node.x = x;
        }
        node.y = row_top[depth] + (row_h[depth] - h).max(0.0) / 2.0;
    }
}

fn flow_boxes_overlap(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32), gap: f32) -> bool {
    a.0 < b.0 + b.2 + gap
        && a.0 + a.2 + gap > b.0
        && a.1 < b.1 + b.3 + gap
        && a.1 + a.3 + gap > b.1
}

fn layout_flow_star(flow: &mut TaskFlow) {
    let sizes: HashMap<String, (f32, f32)> = flow
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n.size()))
        .collect();
    let order: HashMap<String, usize> = flow
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.clone(), i))
        .collect();
    let mut neighbors: HashMap<String, Vec<String>> = flow
        .nodes
        .iter()
        .map(|n| (n.id.clone(), Vec::new()))
        .collect();
    for edge in &flow.edges {
        if edge.from == edge.to || !sizes.contains_key(&edge.from) || !sizes.contains_key(&edge.to) {
            continue;
        }
        if !neighbors
            .get(&edge.from)
            .is_some_and(|list| list.contains(&edge.to))
        {
            neighbors.entry(edge.from.clone()).or_default().push(edge.to.clone());
        }
        if !neighbors
            .get(&edge.to)
            .is_some_and(|list| list.contains(&edge.from))
        {
            neighbors.entry(edge.to.clone()).or_default().push(edge.from.clone());
        }
    }
    let Some(first) = flow.nodes.first() else { return };
    let mut center = first.id.clone();
    let mut best_degree = neighbors.get(&center).map(|v| v.len()).unwrap_or(0);
    for node in &flow.nodes {
        let degree = neighbors.get(&node.id).map(|v| v.len()).unwrap_or(0);
        if degree > best_degree {
            best_degree = degree;
            center = node.id.clone();
        }
    }
    let mut ring_of: HashMap<String, usize> = HashMap::new();
    ring_of.insert(center.clone(), 0);
    let mut rings: Vec<Vec<String>> = vec![vec![center.clone()]];
    let mut queue = VecDeque::from([center.clone()]);
    while let Some(id) = queue.pop_front() {
        let ring = ring_of.get(&id).copied().unwrap_or(0);
        let mut nexts = neighbors.get(&id).cloned().unwrap_or_default();
        nexts.sort_by_key(|n| order.get(n).copied().unwrap_or(usize::MAX));
        for other in nexts {
            if ring_of.contains_key(&other) {
                continue;
            }
            ring_of.insert(other.clone(), ring + 1);
            if rings.len() <= ring + 1 {
                rings.push(Vec::new());
            }
            rings[ring + 1].push(other.clone());
            queue.push_back(other);
        }
    }
    let disconnected: Vec<String> = flow
        .nodes
        .iter()
        .filter(|n| !ring_of.contains_key(&n.id))
        .map(|n| n.id.clone())
        .collect();
    if !disconnected.is_empty() {
        rings.push(disconnected);
    }
    let mut positions: HashMap<String, (f32, f32)> = HashMap::new();
    let mut angles: HashMap<String, f32> = HashMap::new();
    let (center_w, center_h) = sizes.get(&center).copied().unwrap_or((196.0, 74.0));
    positions.insert(center.clone(), (-center_w / 2.0, -center_h / 2.0));
    angles.insert(center.clone(), 0.0);
    let mut previous_radius = 0.0f32;
    let mut previous_height = center_h;
    for ring_nodes in rings.iter().skip(1) {
        if ring_nodes.is_empty() {
            continue;
        }
        let mut ordered: Vec<(f32, usize, String)> = ring_nodes
            .iter()
            .map(|id| {
                let parent_angle = neighbors
                    .get(id)
                    .and_then(|list| list.iter().find_map(|other| angles.get(other).copied()))
                    .unwrap_or(-std::f32::consts::FRAC_PI_2);
                (
                    parent_angle,
                    order.get(id).copied().unwrap_or(usize::MAX),
                    id.clone(),
                )
            })
            .collect();
        ordered.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.cmp(&b.1))
        });
        let count = ordered.len() as f32;
        let max_dim = ring_nodes
            .iter()
            .map(|id| {
                let (w, h) = sizes.get(id).copied().unwrap_or((196.0, 74.0));
                w.max(h)
            })
            .fold(0.0f32, f32::max);
        let circumference_radius =
            count * (max_dim + 48.0) / (2.0 * std::f32::consts::PI);
        let ring_height = ring_nodes
            .iter()
            .map(|id| sizes.get(id).map(|s| s.1).unwrap_or(74.0))
            .fold(0.0f32, f32::max);
        let mut radius = (previous_radius + previous_height / 2.0 + ring_height / 2.0 + 110.0)
            .max(circumference_radius);
        loop {
            let candidates: Vec<(String, f32, f32, f32)> = ordered
                .iter()
                .enumerate()
                .map(|(slot, (_, _, id))| {
                    let angle = -std::f32::consts::FRAC_PI_2
                        + std::f32::consts::TAU * slot as f32 / count;
                    let (w, h) = sizes.get(id).copied().unwrap_or((196.0, 74.0));
                    (
                        id.clone(),
                        radius * angle.cos() - w / 2.0,
                        radius * angle.sin() - h / 2.0,
                        angle,
                    )
                })
                .collect();
            let mut overlap = false;
            'check: for (index, (id, x, y, _)) in candidates.iter().enumerate() {
                let (w, h) = sizes.get(id).copied().unwrap_or((196.0, 74.0));
                let rect = (*x, *y, w, h);
                for (other_id, (ox, oy)) in &positions {
                    let (ow, oh) = sizes.get(other_id).copied().unwrap_or((196.0, 74.0));
                    if flow_boxes_overlap(rect, (*ox, *oy, ow, oh), 20.0) {
                        overlap = true;
                        break 'check;
                    }
                }
                for (other_id, ox, oy, _) in candidates.iter().skip(index + 1) {
                    let (ow, oh) = sizes.get(other_id).copied().unwrap_or((196.0, 74.0));
                    if flow_boxes_overlap(rect, (*ox, *oy, ow, oh), 20.0) {
                        overlap = true;
                        break 'check;
                    }
                }
            }
            if !overlap {
                for (id, x, y, angle) in candidates {
                    positions.insert(id.clone(), (x, y));
                    angles.insert(id, angle);
                }
                break;
            }
            radius += 40.0;
            if radius > 20000.0 {
                break;
            }
        }
        previous_radius = radius;
        previous_height = ring_height;
    }
    if positions.is_empty() {
        return;
    }
    let min_x = positions.values().map(|p| p.0).fold(f32::MAX, f32::min);
    let min_y = positions.values().map(|p| p.1).fold(f32::MAX, f32::min);
    let shift = (60.0 - min_x, 60.0 - min_y);
    for node in &mut flow.nodes {
        if let Some((x, y)) = positions.get(&node.id).copied() {
            node.x = x + shift.0;
            node.y = y + shift.1;
        }
    }
}

fn arrange_flow(flow: &mut TaskFlow, mode: FlowLayoutMode) {
    if flow.nodes.is_empty() {
        return;
    }
    match mode {
        FlowLayoutMode::Horizontal => layout_flow_layered(flow, true),
        FlowLayoutMode::Vertical => layout_flow_layered(flow, false),
        FlowLayoutMode::Tree => layout_flow_tree(flow),
        FlowLayoutMode::Star => layout_flow_star(flow),
    }
    for edge in &mut flow.edges {
        edge.bends.clear();
        edge.auto_routed = false;
    }
    let snapshot = flow.clone();
    let routes: HashMap<String, Vec<(f32, f32)>> = snapshot
        .edges
        .iter()
        .filter_map(|edge| {
            auto_route_data(&snapshot, edge).and_then(|(_, bends, _)| {
                (!bends.is_empty()).then(|| (edge.id.clone(), bends))
            })
        })
        .collect();
    for edge in &mut flow.edges {
        if let Some(bends) = routes.get(&edge.id) {
            edge.bends = bends.clone();
            edge.auto_routed = true;
        }
    }
}

// --------------------------------------------------------------------------
// Obstacle-free orthogonal edge routing
// --------------------------------------------------------------------------

const ROUTE_PAD: f32 = 14.0;
const ROUTE_STUB_GAP: f32 = 6.0;
const ROUTE_TURN_COST: i64 = 250;
const ROUTE_SCALE: f32 = 10.0;

#[derive(Clone, Copy)]
struct RouteRect {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl RouteRect {
    fn inside(&self, x: f32, y: f32) -> bool {
        x > self.left + 0.2
            && x < self.right - 0.2
            && y > self.top + 0.2
            && y < self.bottom - 0.2
    }
}

fn node_route_rect(node: &FlowNode, pad: f32) -> RouteRect {
    let (w, h) = node.size();
    RouteRect {
        left: node.x - pad,
        top: node.y - pad,
        right: node.x + w + pad,
        bottom: node.y + h + pad,
    }
}

fn side_toward(from: (f32, f32), to: (f32, f32)) -> usize {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 { 0 } else { 1 }
    } else if dy >= 0.0 {
        2
    } else {
        3
    }
}

fn node_side_anchor(node: &FlowNode, side: usize) -> ((f32, f32), (f32, f32)) {
    let (w, h) = node.size();
    let cx = node.x + w / 2.0;
    let cy = node.y + h / 2.0;
    if node.node_type == FlowNodeType::Decision {
        let hw = 84.0 / 176.0 * w;
        let hh = 64.0 / 136.0 * h;
        return match side {
            0 => ((cx + hw, cy), (1.0, 0.0)),
            1 => ((cx - hw, cy), (-1.0, 0.0)),
            2 => ((cx, cy + hh), (0.0, 1.0)),
            _ => ((cx, cy - hh), (0.0, -1.0)),
        };
    }
    match side {
        0 => ((node.x + w, cy), (1.0, 0.0)),
        1 => ((node.x, cy), (-1.0, 0.0)),
        2 => ((cx, node.y + h), (0.0, 1.0)),
        _ => ((cx, node.y), (0.0, -1.0)),
    }
}

fn auto_source_anchor(
    edge: &FlowEdge,
    from: &FlowNode,
    to_center: (f32, f32),
) -> ((f32, f32), (f32, f32)) {
    if from.node_type == FlowNodeType::Decision && edge.port != "out" {
        let p = from.port_point(&edge.port);
        let c = node_center(from);
        let dx = p.0 - c.0;
        let dy = p.1 - c.1;
        let len = (dx * dx + dy * dy).sqrt().max(1e-3);
        (p, (dx / len, dy / len))
    } else {
        let side = side_toward(node_center(from), to_center);
        node_side_anchor(from, side)
    }
}

fn auto_target_anchor(to: &FlowNode, from_center: (f32, f32)) -> ((f32, f32), (f32, f32)) {
    let side = side_toward(node_center(to), from_center);
    node_side_anchor(to, side)
}

fn ray_exit(p: (f32, f32), dir: (f32, f32), rect: RouteRect, gap: f32) -> Option<(f32, f32)> {
    let mut t = f32::INFINITY;
    if dir.0 > 1e-4 {
        t = t.min((rect.right - p.0) / dir.0);
    } else if dir.0 < -1e-4 {
        t = t.min((rect.left - p.0) / dir.0);
    }
    if dir.1 > 1e-4 {
        t = t.min((rect.bottom - p.1) / dir.1);
    } else if dir.1 < -1e-4 {
        t = t.min((rect.top - p.1) / dir.1);
    }
    if !t.is_finite() || t < 0.0 {
        return None;
    }
    Some((p.0 + dir.0 * (t + gap), p.1 + dir.1 * (t + gap)))
}

fn quant_dir(dir: (f32, f32)) -> usize {
    if dir.0.abs() >= dir.1.abs() {
        if dir.0 >= 0.0 { 0 } else { 1 }
    } else if dir.1 >= 0.0 {
        2
    } else {
        3
    }
}

fn simplify_polyline(points: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    for p in points {
        if out
            .last()
            .map(|q| ((q.0 - p.0).powi(2) + (q.1 - p.1).powi(2)).sqrt() > 0.5)
            .unwrap_or(true)
        {
            out.push(p);
        }
    }
    let mut i = 1;
    while i + 1 < out.len() {
        let a = out[i - 1];
        let b = out[i];
        let c = out[i + 1];
        let ab = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let bc = ((c.0 - b.0).powi(2) + (c.1 - b.1).powi(2)).sqrt();
        let cross = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
        let dot = (b.0 - a.0) * (c.0 - b.0) + (b.1 - a.1) * (c.1 - b.1);
        if ab > 0.0 && bc > 0.0 && cross.abs() <= 2.0 * (ab + bc).max(1.0) && dot >= 0.0 {
            out.remove(i);
        } else {
            i += 1;
        }
    }
    out
}

fn dedicated_route_points(
    start: (f32, f32),
    goal: (f32, f32),
    start_out: (f32, f32),
    target_out: (f32, f32),
    obstacles: &[RouteRect],
) -> Option<Vec<(f32, f32)>> {
    if obstacles.iter().any(|r| r.inside(start.0, start.1) || r.inside(goal.0, goal.1)) {
        return None;
    }
    let mut xs = vec![start.0, goal.0];
    let mut ys = vec![start.1, goal.1];
    let mut min_x = start.0.min(goal.0);
    let mut max_x = start.0.max(goal.0);
    let mut min_y = start.1.min(goal.1);
    let mut max_y = start.1.max(goal.1);
    for rect in obstacles {
        xs.extend([rect.left, rect.right]);
        ys.extend([rect.top, rect.bottom]);
        min_x = min_x.min(rect.left);
        max_x = max_x.max(rect.right);
        min_y = min_y.min(rect.top);
        max_y = max_y.max(rect.bottom);
    }
    xs.extend([min_x - 60.0, max_x + 60.0]);
    ys.extend([min_y - 60.0, max_y + 60.0]);
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    xs.dedup_by(|a, b| (*a - *b).abs() < 0.75);
    ys.dedup_by(|a, b| (*a - *b).abs() < 0.75);
    let nx = xs.len();
    let ny = ys.len();
    let find_idx = |value: f32, list: &[f32]| -> Option<usize> {
        list.iter()
            .enumerate()
            .min_by(|a, b| {
                (a.1 - value)
                    .abs()
                    .partial_cmp(&(b.1 - value).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i)
    };
    let sx = find_idx(start.0, &xs)?;
    let sy = find_idx(start.1, &ys)?;
    let gx = find_idx(goal.0, &xs)?;
    let gy = find_idx(goal.1, &ys)?;
    let total_states = nx * ny * 4;
    let inf = i64::MAX / 4;
    let mut dist = vec![inf; total_states];
    let mut parent = vec![usize::MAX; total_states];
    let state_index = |ix: usize, iy: usize, dir: usize| (iy * nx + ix) * 4 + dir;
    let heuristic = |ix: usize, iy: usize| -> i64 {
        (((xs[ix] - goal.0).abs() + (ys[iy] - goal.1).abs()) * ROUTE_SCALE).round() as i64
    };
    let start_dir = quant_dir(start_out);
    let desired_in_dir = quant_dir((-target_out.0, -target_out.1));
    let start_state = state_index(sx, sy, start_dir);
    dist[start_state] = 0;
    let mut heap: BinaryHeap<Reverse<(i64, usize)>> = BinaryHeap::new();
    heap.push(Reverse((heuristic(sx, sy), start_state)));
    let seg_blocked_h = |y: f32, x1: f32, x2: f32| -> bool {
        obstacles.iter().any(|r| {
            y > r.top + 0.2
                && y < r.bottom - 0.2
                && x2 > r.left + 0.2
                && x1 < r.right - 0.2
        })
    };
    let seg_blocked_v = |x: f32, y1: f32, y2: f32| -> bool {
        obstacles.iter().any(|r| {
            x > r.left + 0.2
                && x < r.right - 0.2
                && y2 > r.top + 0.2
                && y1 < r.bottom - 0.2
        })
    };
    let point_blocked = |x: f32, y: f32| obstacles.iter().any(|r| r.inside(x, y));
    const DIRS: [(isize, isize); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    while let Some(Reverse((_, state))) = heap.pop() {
        let dir = state % 4;
        let cell = state / 4;
        let ix = cell % nx;
        let iy = cell / nx;
        let g = dist[state];
        if g >= inf {
            continue;
        }
        let x = xs[ix];
        let y = ys[iy];
        for (ndir, (dx, dy)) in DIRS.iter().enumerate() {
            let nix = ix as isize + *dx;
            let niy = iy as isize + *dy;
            if nix < 0 || niy < 0 || nix >= nx as isize || niy >= ny as isize {
                continue;
            }
            let nix = nix as usize;
            let niy = niy as usize;
            let nx_pos = xs[nix];
            let ny_pos = ys[niy];
            if point_blocked(nx_pos, ny_pos) {
                continue;
            }
            let blocked = if ndir < 2 {
                seg_blocked_h(y, x.min(nx_pos), x.max(nx_pos))
            } else {
                seg_blocked_v(x, y.min(ny_pos), y.max(ny_pos))
            };
            if blocked {
                continue;
            }
            let len = if ndir < 2 {
                (nx_pos - x).abs()
            } else {
                (ny_pos - y).abs()
            };
            let turn = if ndir == dir { 0 } else { ROUTE_TURN_COST };
            let next_g = g + (len * ROUTE_SCALE).round() as i64 + turn;
            let nstate = state_index(nix, niy, ndir);
            if next_g < dist[nstate] {
                dist[nstate] = next_g;
                parent[nstate] = state;
                heap.push(Reverse((next_g + heuristic(nix, niy), nstate)));
            }
        }
    }
    let mut best: Option<(i64, usize)> = None;
    for dir in 0..4usize {
        let state = state_index(gx, gy, dir);
        if dist[state] >= inf {
            continue;
        }
        let extra = if dir == desired_in_dir { 0 } else { ROUTE_TURN_COST };
        let total = dist[state] + extra;
        if best.map(|(cost, _)| total < cost).unwrap_or(true) {
            best = Some((total, state));
        }
    }
    let (_, goal_state) = best?;
    let mut points: Vec<(f32, f32)> = Vec::new();
    let mut current = goal_state;
    loop {
        let cell = current / 4;
        points.push((xs[cell % nx], ys[cell / nx]));
        if current == start_state {
            break;
        }
        let prev = parent[current];
        if prev == usize::MAX {
            return None;
        }
        current = prev;
    }
    points.reverse();
    if let Some(first) = points.first_mut() {
        *first = start;
    }
    if let Some(last) = points.last_mut() {
        *last = goal;
    }
    let points = simplify_polyline(points);
    (points.len() >= 2).then_some(points)
}

fn orthogonal_path(points: &[(f32, f32)]) -> String {
    if points.len() < 2 {
        return String::new();
    }
    let mut d = format!("M {:.1} {:.1}", points[0].0, points[0].1);
    let radius = 12.0f32;
    for i in 1..points.len() - 1 {
        let prev = points[i - 1];
        let cur = points[i];
        let next = points[i + 1];
        let v1 = (cur.0 - prev.0, cur.1 - prev.1);
        let v2 = (next.0 - cur.0, next.1 - cur.1);
        let l1 = (v1.0 * v1.0 + v1.1 * v1.1).sqrt();
        let l2 = (v2.0 * v2.0 + v2.1 * v2.1).sqrt();
        if l1 < 0.01 || l2 < 0.01 {
            continue;
        }
        let r = radius.min(l1 / 2.0).min(l2 / 2.0);
        let before = (cur.0 - v1.0 / l1 * r, cur.1 - v1.1 / l1 * r);
        let after = (cur.0 + v2.0 / l2 * r, cur.1 + v2.1 / l2 * r);
        d.push_str(&format!(
            " L {:.1} {:.1} Q {:.1} {:.1} {:.1} {:.1}",
            before.0, before.1, cur.0, cur.1, after.0, after.1
        ));
    }
    let last = points[points.len() - 1];
    d.push_str(&format!(" L {:.1} {:.1}", last.0, last.1));
    d
}

/// Route an edge from scratch: returns the source border point, the routed
/// inner points (always including the two short exit/entry stubs), and the
/// target border point.
fn auto_route_data(
    flow: &TaskFlow,
    edge: &FlowEdge,
) -> Option<((f32, f32), Vec<(f32, f32)>, (f32, f32))> {
    let from = flow.node(&edge.from)?;
    let to = flow.node(&edge.to)?;
    let from_center = node_center(from);
    let to_center = node_center(to);
    let (p, p_dir) = auto_source_anchor(edge, from, to_center);
    let (q, q_out) = auto_target_anchor(to, from_center);
    let from_rect = node_route_rect(from, ROUTE_PAD);
    let to_rect = node_route_rect(to, ROUTE_PAD);
    let source_stub = ray_exit(p, p_dir, from_rect, ROUTE_STUB_GAP)?;
    let target_stub = ray_exit(q, q_out, to_rect, ROUTE_STUB_GAP)?;
    let obstacles: Vec<RouteRect> = flow
        .nodes
        .iter()
        .map(|node| node_route_rect(node, ROUTE_PAD))
        .collect();
    let route = dedicated_route_points(source_stub, target_stub, p_dir, q_out, &obstacles)?;
    Some((p, route, q))
}

fn auto_route_points(flow: &TaskFlow, edge: &FlowEdge) -> Option<Vec<(f32, f32)>> {
    let (p, route, q) = auto_route_data(flow, edge)?;
    let mut points = Vec::with_capacity(route.len() + 2);
    points.push(p);
    points.extend(route);
    points.push(q);
    Some(simplify_polyline(points))
}

/// Full polyline for an edge whose route was persisted by `arrange_flow`.
/// The stored points stay fixed; only the two ends follow their nodes.
fn persisted_route_points(flow: &TaskFlow, edge: &FlowEdge) -> Option<Vec<(f32, f32)>> {
    let from = flow.node(&edge.from)?;
    let to = flow.node(&edge.to)?;
    if edge.bends.is_empty() {
        return None;
    }
    let first = *edge.bends.first()?;
    let last = *edge.bends.last()?;
    let p = if from.node_type == FlowNodeType::Decision && edge.port != "out" {
        from.port_point(&edge.port)
    } else {
        node_border_toward(from, first)
    };
    let q = node_border_toward(to, last);
    let mut points = Vec::with_capacity(edge.bends.len() + 2);
    points.push(p);
    points.extend(edge.bends.iter().copied());
    points.push(q);
    Some(points)
}

fn edge_geometry(flow: &TaskFlow, edge: &FlowEdge) -> (String, (f32, f32)) {
    let (Some(from), Some(to)) = (flow.node(&edge.from), flow.node(&edge.to)) else {
        return (String::new(), (0.0, 0.0));
    };
    if edge.auto_routed {
        if let Some(points) = persisted_route_points(flow, edge) {
            let mid = polyline_midpoint(&points);
            return (orthogonal_path(&points), (mid.0, mid.1 - 12.0));
        }
    }
    let Some((p, q)) = edge_port_points(flow, edge) else {
        return (String::new(), (0.0, 0.0));
    };
    if !edge.bends.is_empty() {
        let mut points = Vec::with_capacity(edge.bends.len() + 2);
        points.push(p);
        points.extend(edge.bends.iter().copied());
        points.push(q);
        let mid = polyline_midpoint(&points);
        return (smooth_path(&points), (mid.0, mid.1 - 12.0));
    }
    let source_normal = border_normal(from, p);
    let target_normal = border_normal(to, q);
    let (c1, c2) = cubic_controls(p, q, source_normal, target_normal);
    let d = curved_edge(p, q, source_normal, target_normal);
    let mid = cubic_midpoint(p, q, c1, c2);
    (d, (mid.0, mid.1 - 12.0))
}

fn edge_midpoint(flow: &TaskFlow, edge: &FlowEdge) -> Option<(f32, f32)> {
    if edge.auto_routed {
        if let Some(points) = persisted_route_points(flow, edge) {
            return Some(polyline_midpoint(&points));
        }
    }
    let from = flow.node(&edge.from)?;
    let to = flow.node(&edge.to)?;
    let (p, q) = edge_port_points(flow, edge)?;
    if !edge.bends.is_empty() {
        let mut points = Vec::with_capacity(edge.bends.len() + 2);
        points.push(p);
        points.extend(edge.bends.iter().copied());
        points.push(q);
        return Some(polyline_midpoint(&points));
    }
    let source_normal = border_normal(from, p);
    let target_normal = border_normal(to, q);
    let (c1, c2) = cubic_controls(p, q, source_normal, target_normal);
    Some(cubic_midpoint(p, q, c1, c2))
}

fn client_to_world(client: (f64, f64), view: (f64, f64, f64)) -> (f32, f32) {
    let rect = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("super-todo-flow-canvas"))
        .map(|el| el.get_bounding_client_rect());
    if let Some(rect) = rect {
        (
            ((client.0 - rect.left() - view.0) / view.2) as f32,
            ((client.1 - rect.top() - view.1) / view.2) as f32,
        )
    } else {
        (0.0, 0.0)
    }
}

fn canvas_world_at(client: (f64, f64), view: (f64, f64, f64)) -> Option<(f32, f32)> {
    let rect = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("super-todo-flow-canvas"))
        .map(|el| el.get_bounding_client_rect())?;
    if client.0 < rect.left()
        || client.0 > rect.right()
        || client.1 < rect.top()
        || client.1 > rect.bottom()
    {
        return None;
    }
    Some(client_to_world(client, view))
}

fn canvas_rect() -> Option<web_sys::DomRect> {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("super-todo-flow-canvas"))
        .map(|el| el.get_bounding_client_rect())
}

fn auto_pan_delta(point: (f64, f64)) -> Option<(f64, f64)> {
    let rect = canvas_rect()?;
    if point.0 < rect.left()
        || point.0 > rect.right()
        || point.1 < rect.top()
        || point.1 > rect.bottom()
    {
        return None;
    }
    let threshold = 48.0;
    let speed = 10.0;
    let dist_left = point.0 - rect.left();
    let dist_right = rect.right() - point.0;
    let dist_top = point.1 - rect.top();
    let dist_bottom = rect.bottom() - point.1;
    let mut dx = 0.0;
    let mut dy = 0.0;
    if dist_left < threshold {
        dx = ((threshold - dist_left) / threshold).min(1.0) * speed;
    } else if dist_right < threshold {
        dx = -((threshold - dist_right) / threshold).min(1.0) * speed;
    }
    if dist_top < threshold {
        dy = ((threshold - dist_top) / threshold).min(1.0) * speed;
    } else if dist_bottom < threshold {
        dy = -((threshold - dist_bottom) / threshold).min(1.0) * speed;
    }
    if dx == 0.0 && dy == 0.0 {
        None
    } else {
        Some((dx, dy))
    }
}

fn shift_drag_start(d: FlowDrag, dx: f64, dy: f64) -> FlowDrag {
    match d {
        FlowDrag::Move { ids, start } => FlowDrag::Move {
            ids,
            start: (start.0 + dx, start.1 + dy),
        },
        FlowDrag::Resize { id, dir, start, origin, size } => FlowDrag::Resize {
            id,
            dir,
            start: (start.0 + dx, start.1 + dy),
            origin,
            size,
        },
        FlowDrag::Bend { edge_id, index, start, origin } => FlowDrag::Bend {
            edge_id,
            index,
            start: (start.0 + dx, start.1 + dy),
            origin,
        },
        FlowDrag::Endpoint { edge_id, end, start } => FlowDrag::Endpoint {
            edge_id,
            end,
            start: (start.0 + dx, start.1 + dy),
        },
        FlowDrag::Pan { start, origin } => FlowDrag::Pan { start, origin },
    }
}

fn apply_drag_point(
    point: (f64, f64),
    d: &FlowDrag,
    view: (f64, f64, f64),
    mut draft: Signal<TaskFlowRecord>,
) {
    let (_, _, z) = view;
    let mut next = draft();
    match d {
        FlowDrag::Move { ids, start } => {
            for (id, origin) in ids {
                if let Some(node) = next.flow.node_mut(id) {
                    node.x = (origin.0 + ((point.0 - start.0) / z) as f32)
                        .clamp(FLOW_COORD_MIN, FLOW_COORD_MAX);
                    node.y = (origin.1 + ((point.1 - start.1) / z) as f32)
                        .clamp(FLOW_COORD_MIN, FLOW_COORD_MAX);
                }
            }
            draft.set(next);
        }
        FlowDrag::Resize { id, dir, start, origin, size } => {
            let dx = ((point.0 - start.0) / z) as f32;
            let dy = ((point.1 - start.1) / z) as f32;
            let min = min_size(next.flow.node(id).map(|n| n.node_type).unwrap_or_default());
            let mut w = size.0;
            let mut h = size.1;
            let mut x = origin.0;
            let mut y = origin.1;
            if dir.contains('e') { w = (size.0 + dx).max(min.0); }
            if dir.contains('w') { w = (size.0 - dx).max(min.0); x = origin.0 + size.0 - w; }
            if dir.contains('s') { h = (size.1 + dy).max(min.1); }
            if dir.contains('n') { h = (size.1 - dy).max(min.1); y = origin.1 + size.1 - h; }
            if let Some(node) = next.flow.node_mut(id) {
                node.x = x.clamp(FLOW_COORD_MIN, FLOW_COORD_MAX);
                node.y = y.clamp(FLOW_COORD_MIN, FLOW_COORD_MAX);
                node.w = Some(w);
                node.h = Some(h);
            }
            draft.set(next);
        }
        FlowDrag::Bend { edge_id, index, start, origin } => {
            let x = (origin.0 + ((point.0 - start.0) / z) as f32)
                .clamp(FLOW_COORD_MIN, FLOW_COORD_MAX);
            let y = (origin.1 + ((point.1 - start.1) / z) as f32)
                .clamp(FLOW_COORD_MIN, FLOW_COORD_MAX);
            if let Some(edge) = next.flow.edges.iter_mut().find(|e| e.id == *edge_id) {
                if let Some(bend) = edge.bends.get_mut(*index) {
                    *bend = (x, y);
                }
            }
            draft.set(next);
        }
        FlowDrag::Endpoint { .. } => {}
        FlowDrag::Pan { .. } => {}
    }
}

fn raise_nodes_to_front(flow: &mut TaskFlow, ids: &[(String, (f32, f32))]) {
    let moved_ids: HashSet<&str> = ids.iter().map(|(id, _)| id.as_str()).collect();
    if moved_ids.is_empty() {
        return;
    }
    let mut kept = Vec::with_capacity(flow.nodes.len());
    let mut raised = Vec::new();
    for node in flow.nodes.drain(..) {
        if moved_ids.contains(node.id.as_str()) {
            raised.push(node);
        } else {
            kept.push(node);
        }
    }
    kept.extend(raised);
    flow.nodes = kept;
}

fn flow_node_at(flow: &TaskFlow, point: (f32, f32)) -> Option<String> {
    let pad = 6.0f32;
    flow.nodes.iter().rev().find_map(|node| {
        let (w, h) = node.size();
        if node.node_type == FlowNodeType::Decision {
            let cx = node.x + w / 2.0;
            let cy = node.y + h / 2.0;
            let hw = (w / 2.0 + pad).max(1.0);
            let hh = (h / 2.0 + pad).max(1.0);
            let inside = (point.0 - cx).abs() / hw + (point.1 - cy).abs() / hh <= 1.0;
            inside.then(|| node.id.clone())
        } else {
            let inside = point.0 >= node.x - pad
                && point.0 <= node.x + w + pad
                && point.1 >= node.y - pad
                && point.1 <= node.y + h + pad;
            inside.then(|| node.id.clone())
        }
    })
}

fn border_direction(event: &PointerEvent, w: f32, h: f32, zoom: f64) -> Option<&'static str> {
    let _ = (w, h);
    let web = event.data().try_as_web_event()?;
    let raw = web.target()?.dyn_into::<web_sys::Element>().ok()?;
    let target = raw.closest(".flow-node").ok().flatten().unwrap_or(raw);
    let rect = target.get_bounding_client_rect();
    let point = event.client_coordinates();
    let threshold = 8.0 * zoom;
    let distances = [
        ("w", point.x - rect.left()),
        ("e", rect.right() - point.x),
        ("n", point.y - rect.top()),
        ("s", rect.bottom() - point.y),
    ];
    let (dir, dist) = distances.into_iter().min_by(|a, b| a.1.total_cmp(&b.1))?;
    (dist <= threshold).then_some(dir)
}

// ==========================================================================
// Flowchart editor modal
// ==========================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum EdgeEnd {
    Source,
    Target,
}

#[derive(Clone)]
enum FlowDrag {
    Move { ids: Vec<(String, (f32, f32))>, start: (f64, f64) },
    Resize {
        id: String,
        dir: &'static str,
        start: (f64, f64),
        origin: (f32, f32),
        size: (f32, f32),
    },
    Bend { edge_id: String, index: usize, start: (f64, f64), origin: (f32, f32) },
    Endpoint { edge_id: String, end: EdgeEnd, start: (f64, f64) },
    Pan { start: (f64, f64), origin: (f64, f64) },
}

struct EndpointPreview {
    fixed: (f32, f32),
    tip: (f32, f32),
    target_id: Option<String>,
}

fn endpoint_drop_port(
    flow: &TaskFlow,
    edge: &FlowEdge,
    end: EdgeEnd,
    target_id: &str,
) -> Option<String> {
    match end {
        EdgeEnd::Target => {
            if target_id == edge.from {
                return None;
            }
            Some(edge.port.clone())
        }
        EdgeEnd::Source => {
            if target_id == edge.to || target_id == edge.from {
                return None;
            }
            let node = flow.node(target_id)?;
            if node.node_type == FlowNodeType::End {
                return None;
            }
            if node.node_type == FlowNodeType::Decision {
                node.branches
                    .iter()
                    .find(|branch| {
                        !flow.edges.iter().any(|e| {
                            e.id != edge.id && e.from == target_id && e.port == branch.id
                        })
                    })
                    .map(|branch| branch.id.clone())
            } else {
                Some("out".to_string())
            }
        }
    }
}

fn apply_endpoint_drop(flow: &mut TaskFlow, edge_id: &str, end: EdgeEnd, target_id: &str) -> bool {
    let Some(edge) = flow.edges.iter().find(|e| e.id == edge_id).cloned() else {
        return false;
    };
    let Some(port) = endpoint_drop_port(flow, &edge, end, target_id) else {
        return false;
    };
    let changed = match end {
        EdgeEnd::Target => edge.to != target_id,
        EdgeEnd::Source => edge.from != target_id || edge.port != port,
    };
    if !changed {
        return false;
    }
    if let Some(edge) = flow.edges.iter_mut().find(|e| e.id == edge_id) {
        match end {
            EdgeEnd::Source => {
                edge.from = target_id.to_string();
                edge.port = port;
            }
            EdgeEnd::Target => edge.to = target_id.to_string(),
        }
        edge.bends.clear();
        edge.auto_routed = false;
    }
    true
}

#[derive(Clone)]
struct FlowMarquee {
    start: (f32, f32),
    current: (f32, f32),
    start_client: (f64, f64),
    moved: bool,
    additive: bool,
}

#[derive(Clone, PartialEq)]
enum FlowContextTarget {
    Node(String),
    Edge(String),
    Selection,
}

#[derive(Clone, PartialEq)]
struct FlowContextMenu {
    x: f64,
    y: f64,
    target: FlowContextTarget,
}

#[derive(Clone)]
struct FlowSim {
    path: Vec<String>,
    idx: usize,
    visits: HashMap<String, usize>,
    log: Vec<String>,
    last_edge: Option<String>,
}

fn sim_goto(state: &mut FlowSim, edge: &FlowEdge) -> bool {
    state.last_edge = Some(edge.id.clone());
    let idx = match state.path.iter().position(|id| id == &edge.to) {
        Some(i) => i,
        None => {
            state.path.push(edge.to.clone());
            state.path.len() - 1
        }
    };
    let visits = state.visits.entry(edge.to.clone()).or_insert(0);
    *visits += 1;
    if *visits > 4 {
        state.log.push(t("flow.sim.loop_limit").to_string());
        return false;
    }
    state.idx = idx;
    true
}


fn connect_to_node(
    todo_id: i64,
    draft: Signal<TaskFlowRecord>,
    mut connect_from: Signal<Option<(String, String)>>,
    on_save: EventHandler<TaskFlowInput>,
    target_id: &str,
    from_release: bool,
) -> bool {
    let Some((from_id, port)) = connect_from() else {
        return false;
    };
    if from_release && from_id == target_id {
        return false;
    }
    let mut next = draft();
    let from_is_decision = next
        .flow
        .node(&from_id)
        .is_some_and(|node| node.node_type == FlowNodeType::Decision);
    let branch_taken = from_is_decision
        && next
            .flow
            .edges
            .iter()
            .any(|e| e.from == from_id && e.port == port);
    if from_id != target_id
        && !branch_taken
        && !next
            .flow
            .edges
            .iter()
            .any(|e| e.from == from_id && e.port == port && e.to == target_id)
    {
        let new_edge_id = uid("e");
        next.flow.edges.push(FlowEdge {
            id: new_edge_id.clone(),
            from: from_id,
            port,
            to: target_id.to_string(),
            label: String::new(),
            loop_edge: false,
            bends: Vec::new(),
            auto_routed: false,
        });
        commit_record(todo_id, draft, on_save, next);
    }
    connect_from.set(None);
    true
}

fn fit_view_now(mut view: Signal<(f64, f64, f64)>, flow: &TaskFlow) {
    if flow.nodes.is_empty() {
        return;
    }
    let Some(canvas) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("super-todo-flow-canvas"))
    else {
        return;
    };
    let min_x = flow.nodes.iter().map(|n| n.x).fold(f32::MAX, f32::min);
    let max_x = flow.nodes.iter().map(|n| n.x + n.size().0).fold(f32::MIN, f32::max) + 80.0;
    let min_y = flow.nodes.iter().map(|n| n.y).fold(f32::MAX, f32::min);
    let max_y = flow.nodes.iter().map(|n| n.y + n.size().1).fold(f32::MIN, f32::max) + 80.0;
    let width = (max_x - min_x).max(200.0) as f64;
    let height = (max_y - min_y).max(200.0) as f64;
    let z = ((canvas.client_width() as f64 - 50.0) / width)
        .min((canvas.client_height() as f64 - 50.0) / height)
        .min(1.0)
        .max(0.42);
    view.set((
        24.0 - min_x as f64 * z,
        (canvas.client_height() as f64 - height * z) / 2.0 - min_y as f64 * z,
        z,
    ));
}

fn add_node_at(
    todo_id: i64,
    mut draft: Signal<TaskFlowRecord>,
    mut selected_node: Signal<Option<String>>,
    mut selected_edge: Signal<Option<String>>,
    mut selected_nodes: Signal<HashSet<String>>,
    mut selected_edges: Signal<HashSet<String>>,
    on_save: EventHandler<TaskFlowInput>,
    kind: FlowNodeType,
    world: (f32, f32),
) {
    let mut next = draft();
    if kind == FlowNodeType::Start {
        if let Some(existing) = next.flow.nodes.iter().find(|n| n.node_type == FlowNodeType::Start) {
            selected_node.set(Some(existing.id.clone()));
            selected_edge.set(None);
            selected_nodes.set(HashSet::from([existing.id.clone()]));
            selected_edges.set(HashSet::new());
            return;
        }
    }
    let mut node = FlowNode::new(
        uid("n"),
        kind,
        t(match kind {
            FlowNodeType::Step => "flow.new_step",
            FlowNodeType::Decision => "flow.new_decision",
            FlowNodeType::End => "flow.node_type.end",
            FlowNodeType::Start => "flow.node_type.start",
        }),
        0.0,
        0.0,
    );
    if kind == FlowNodeType::Decision {
        node.branches = vec![
            FlowBranch { id: uid("b"), description: t("flow.new_branch").to_string() },
            FlowBranch { id: uid("b"), description: t("flow.new_branch").to_string() },
        ];
    }
    if kind == FlowNodeType::Step {
        node.ai = Some(StepAiAction::default());
    }
    let (w, h) = node.size();
    node.x = (world.0 - w / 2.0).clamp(FLOW_COORD_MIN, FLOW_COORD_MAX);
    node.y = (world.1 - h / 2.0).clamp(FLOW_COORD_MIN, FLOW_COORD_MAX);
    selected_node.set(Some(node.id.clone()));
    selected_edge.set(None);
    selected_nodes.set(HashSet::from([node.id.clone()]));
    selected_edges.set(HashSet::new());
    next.flow.nodes.push(node);
    commit_record(todo_id, draft, on_save, next);
}

fn delete_selected_now(
    todo_id: i64,
    mut draft: Signal<TaskFlowRecord>,
    mut selected_node: Signal<Option<String>>,
    mut selected_edge: Signal<Option<String>>,
    mut selected_nodes: Signal<HashSet<String>>,
    mut selected_edges: Signal<HashSet<String>>,
    on_save: EventHandler<TaskFlowInput>,
) {
    let mut next = draft();
    let mut node_ids: HashSet<String> = selected_nodes();
    let mut edge_ids: HashSet<String> = selected_edges();
    if let Some(id) = selected_node() {
        node_ids.insert(id);
    }
    if let Some(id) = selected_edge() {
        edge_ids.insert(id);
    }
    node_ids.retain(|id| {
        !next
            .flow
            .node(id)
            .is_some_and(|n| n.node_type == FlowNodeType::Start)
    });
    if node_ids.is_empty() && edge_ids.is_empty() {
        return;
    }
    next.flow.nodes.retain(|n| !node_ids.contains(&n.id));
    next.flow.edges.retain(|e| {
        !edge_ids.contains(&e.id) && !node_ids.contains(&e.from) && !node_ids.contains(&e.to)
    });
    selected_node.set(None);
    selected_edge.set(None);
    selected_nodes.set(HashSet::new());
    selected_edges.set(HashSet::new());
    commit_record(todo_id, draft, on_save, next);
}

fn palette_ghost_preview(kind: FlowNodeType) -> Element {
    let title = match kind {
        FlowNodeType::Step => t("flow.new_step"),
        FlowNodeType::Decision => t("flow.new_decision"),
        FlowNodeType::End => t("flow.node_type.end"),
        FlowNodeType::Start => t("flow.node_type.start"),
    };
    let type_label = t(node_type_label(kind));
    let (w, h) = match kind {
        FlowNodeType::Start | FlowNodeType::End => (152.0f32, 56.0f32),
        FlowNodeType::Decision => (176.0f32, 136.0f32),
        FlowNodeType::Step => (196.0f32, 74.0f32),
    };
    let cls = format!("flow-node {}", kind.as_str());
    let style = format!("width:{w}px;height:{h}px;");
    rsx! {
        div { class: "{cls}", style: "{style}",
            if kind == FlowNodeType::Decision {
                svg { class: "flow-diamond", view_box: "0 0 176 136", preserve_aspect_ratio: "none",
                    polygon { points: "88,4 172,68 88,132 4,68" }
                }
            }
            div { class: "flow-node-content",
                div { class: "flow-node-type", "{type_label}" }
                div { class: "flow-node-title", "{title}" }
            }
        }
    }
}

#[component]
pub fn FlowEditorModal(
    todo_id: i64,
    record: Signal<TaskFlowRecord>,
    flow_runs: Vec<TaskFlowRun>,
    ai_runs: Vec<TaskAiRun>,
    initial_selected: Option<String>,
    on_save: EventHandler<TaskFlowInput>,
    on_close: EventHandler<()>,
    on_run_step_ai: EventHandler<String>,
    on_complete_step: EventHandler<(i64, String)>,
    on_fail_step: EventHandler<(i64, String)>,
    on_choose_branch: EventHandler<(i64, String, String)>,
) -> Element {
    let mut draft = record;
    let initial_nodes: HashSet<String> = initial_selected.iter().cloned().collect();
    let mut selected_node = use_signal(|| initial_selected);
    let mut selected_edge = use_signal(|| None::<String>);
    let mut selected_nodes = use_signal(move || initial_nodes.clone());
    let mut selected_edges = use_signal(HashSet::<String>::new);
    let mut marquee = use_signal(|| None::<FlowMarquee>);
    let mut marquee_base_nodes = use_signal(HashSet::<String>::new);
    let mut marquee_base_edges = use_signal(HashSet::<String>::new);
    let mut connect_from = use_signal(|| None::<(String, String)>);
    let mut connect_preview = use_signal(|| None::<(f32, f32)>);
    let mut connect_target = use_signal(|| None::<String>);
    let mut context_menu = use_signal(|| None::<FlowContextMenu>);
    let mut palette_drag = use_signal(|| None::<(FlowNodeType, f64, f64)>);
    let mut palette_open = use_signal(|| true);
    let mut inspector_open = use_signal(|| true);
    let mut drag = use_signal(|| None::<FlowDrag>);
    let mut pointer_pos = use_signal(|| None::<(f64, f64)>);
    let mut view = use_signal(|| (20.0f64, 20.0f64, 0.85f64));
    let mut sim = use_signal(|| None::<FlowSim>);
    let mut layout_mode = use_signal(|| FlowLayoutMode::Horizontal);

    use_future(move || async move {
        loop {
            TimeoutFuture::new(16).await;
            let palette_active = palette_drag().is_some();
            let drag_active = drag()
                .is_some_and(|d| !matches!(d, FlowDrag::Pan { .. }));
            if !palette_active && !drag_active {
                continue;
            }
            let Some(point) = pointer_pos() else { continue };
            let Some((dx, dy)) = auto_pan_delta(point) else { continue };
            let (vx, vy, vz) = view();
            let next_view = (vx + dx, vy + dy, vz);
            view.set(next_view);
            if let Some(d) = drag() {
                let shifted = shift_drag_start(d, dx, dy);
                drag.set(Some(shifted.clone()));
                apply_drag_point(point, &shifted, next_view, draft);
            }
        }
    });

    let current = draft();
    let flow = current.flow.clone();
    let (vx, vy, vz) = view();
    let sel_node = selected_node();
    let flow_runs_for_todo: Vec<TaskFlowRun> = flow_runs
        .iter()
        .filter(|run| run.todo_id == todo_id)
        .cloned()
        .collect();
    let active_run = flow_runs_for_todo
        .iter()
        .rev()
        .find(|run| run.is_active())
        .cloned();
    let shown_run = active_run.clone().or_else(|| {
        flow_runs_for_todo
            .iter()
            .rev()
            .find(|run| run.status != FlowRunStatus::Skipped)
            .cloned()
    });
    let active_current_id = active_run
        .as_ref()
        .and_then(|run| run.state.current.clone());
    let inspector_run_step = sel_node.as_ref().and_then(|id| {
        shown_run
            .as_ref()
            .and_then(|run| run.state.steps.iter().find(|step| step.step_id == *id).cloned())
    });
    let inspector_step_ai_run = sel_node.as_ref().and_then(|id| {
        shown_run.as_ref().and_then(|run| {
            ai_runs
                .iter()
                .rev()
                .find(|item| {
                    item.todo_id == todo_id
                        && item.target_kind == super_todo_core::AiRunTarget::Step
                        && item.step_id.as_deref() == Some(id.as_str())
                        && item.flow_run_id == Some(run.id)
                })
                .cloned()
        })
    });
    let sel_edge = selected_edge();
    let sel_nodes = selected_nodes();
    let sel_edges = selected_edges();
    let marquee_state = marquee();
    let connecting = connect_from();
    let sim_value = sim();
    let menu_state = context_menu();
    let palette_state = palette_drag();
    let body_class = format!(
        "flow-body{}{}",
        if palette_open() { "" } else { " palette-collapsed" },
        if inspector_open() { "" } else { " inspector-collapsed" }
    );
    let canvas_class = format!(
        "flow-canvas-wrap{}{}",
        if palette_state.is_some() { " drop-active" } else { "" },
        if marquee_state.is_some() { " selecting" } else { "" }
    );
    let marquee_rect = marquee_state.as_ref().filter(|m| m.moved).map(|m| {
        let x = m.start.0.min(m.current.0);
        let y = m.start.1.min(m.current.1);
        (
            x,
            y,
            (m.start.0 - m.current.0).abs(),
            (m.start.1 - m.current.1).abs(),
        )
    });
    let sim_node = sim_value.as_ref().and_then(|s| s.path.get(s.idx)).cloned();
    let sim_active = sim_value
        .as_ref()
        .and_then(|s| s.path.get(s.idx))
        .and_then(|id| flow.node(id))
        .cloned();
    let connect_target_id = if connecting.is_some() {
        connect_target().filter(|id| {
            connecting.as_ref().is_some_and(|(from_id, _)| id != from_id)
        })
    } else {
        None
    };
    let preview_pair = connecting.as_ref().and_then(|(from_id, port)| {
        let from = flow.node(from_id)?;
        let from_center = node_center(from);
        if let Some(target) = connect_target_id.as_ref().and_then(|id| flow.node(id)) {
            let target_center = node_center(target);
            let p = edge_source_anchor(from, port, target_center);
            let q = node_border_toward(target, from_center);
            let d = curved_edge(p, q, border_normal(from, p), border_normal(target, q));
            return Some((d, q));
        }
        let cursor = connect_preview()?;
        let p = edge_source_anchor(from, port, cursor);
        let d = format!("M {:.1} {:.1} L {:.1} {:.1}", p.0, p.1, cursor.0, cursor.1);
        Some((d, cursor))
    });
    let selected_edge_data = sel_edge
        .as_ref()
        .and_then(|id| flow.edges.iter().find(|edge| &edge.id == id))
        .cloned();
    let selected_edge_ports = selected_edge_data
        .as_ref()
        .and_then(|edge| edge_port_points(&flow, edge));
    let selected_edge_mid = selected_edge_data
        .as_ref()
        .filter(|edge| edge.bends.is_empty())
        .and_then(|edge| edge_midpoint(&flow, edge));
    let endpoint_preview = (|| -> Option<EndpointPreview> {
        let drag_state = drag();
        let FlowDrag::Endpoint { edge_id, end, .. } = drag_state.as_ref()? else {
            return None;
        };
        let edge = flow.edges.iter().find(|e| &e.id == edge_id)?;
        let (source, target) = edge_port_points(&flow, edge)?;
        let cursor = client_to_world(pointer_pos()?, view());
        let raw_target = flow_node_at(&flow, cursor);
        let target_id = raw_target.filter(|id| endpoint_drop_port(&flow, edge, *end, id).is_some());
        let movable = if let Some(target_id) = target_id.as_ref().and_then(|id| flow.node(id)) {
            let fixed_node = match end {
                EdgeEnd::Source => flow.node(&edge.to),
                EdgeEnd::Target => flow.node(&edge.from),
            };
            node_border_toward(
                target_id,
                fixed_node.map(node_center).unwrap_or(cursor),
            )
        } else {
            cursor
        };
        let (fixed, tip) = match end {
            EdgeEnd::Source => (target, movable),
            EdgeEnd::Target => (source, movable),
        };
        Some(EndpointPreview {
            fixed,
            tip,
            target_id,
        })
    })();
    let endpoint_target_id = endpoint_preview
        .as_ref()
        .and_then(|preview| preview.target_id.clone());
    let endpoint_preview_d = endpoint_preview.as_ref().map(|preview| {
        format!(
            "M {:.1} {:.1} L {:.1} {:.1}",
            preview.fixed.0, preview.fixed.1, preview.tip.0, preview.tip.1
        )
    });

    let save = {
        let on_save = on_save;
        move |next: TaskFlowRecord| commit_record(todo_id, draft, on_save, next)
    };

    let apply_layout = {
        let save = save;
        move |mode: FlowLayoutMode| {
            let mut next = record();
            arrange_flow(&mut next.flow, mode);
            let fit_flow = next.flow.clone();
            save(next);
            fit_view_now(view, &fit_flow);
        }
    };

    let start_sim = {
        let mut sim = sim;
        let mut selected_node = selected_node;
        let mut selected_edge = selected_edge;
        move |_| {
            let cur = draft();
            let start = cur.flow.nodes.iter().find(|n| n.node_type == FlowNodeType::Start)
                .or_else(|| cur.flow.nodes.first()).cloned();
            selected_node.set(None);
            selected_edge.set(None);
            selected_nodes.set(HashSet::new());
            selected_edges.set(HashSet::new());
            if let Some(start) = start {
                let mut visits = HashMap::new();
                visits.insert(start.id.clone(), 1);
                sim.set(Some(FlowSim {
                    path: vec![start.id],
                    idx: 0,
                    visits,
                    log: vec![t("flow.sim.start_log").to_string()],
                    last_edge: None,
                }));
            }
        }
    };

    let mut stop_sim = {
        let mut sim = sim;
        move || sim.set(None)
    };

    rsx! {
        div { class: "flow-overlay", role: "dialog", aria_label: t("flow.title"),
            div { class: "flow-backdrop", onclick: move |_| on_close.call(()) }
            div { class: "flow-modal",
                onpointerdown: move |_| context_menu.set(None),
                onpointerleave: move |_| {
                    palette_drag.set(None);
                    pointer_pos.set(None);
                    marquee.set(None);
                },
                onpointermove: move |event| {
                    let cp = event.client_coordinates();
                    let point = (cp.x, cp.y);
                    if let Some((kind, _, _)) = palette_drag() {
                        pointer_pos.set(Some(point));
                        palette_drag.set(Some((kind, point.0, point.1)));
                        return;
                    }
                    if let Some(mut m) = marquee() {
                        let world = client_to_world(point, view());
                        m.current = world;
                        let dx = point.0 - m.start_client.0;
                        let dy = point.1 - m.start_client.1;
                        if !m.moved && dx * dx + dy * dy > 9.0 {
                            m.moved = true;
                        }
                        if m.moved {
                            let left = m.start.0.min(m.current.0);
                            let right = m.start.0.max(m.current.0);
                            let top = m.start.1.min(m.current.1);
                            let bottom = m.start.1.max(m.current.1);
                            let flow_now = draft().flow;
                            let mut next_nodes = if m.additive {
                                marquee_base_nodes()
                            } else {
                                HashSet::new()
                            };
                            let mut next_edges = if m.additive {
                                marquee_base_edges()
                            } else {
                                HashSet::new()
                            };
                            for node in &flow_now.nodes {
                                let (nw, nh) = node.size();
                                if node.x < right
                                    && node.x + nw > left
                                    && node.y < bottom
                                    && node.y + nh > top
                                {
                                    next_nodes.insert(node.id.clone());
                                }
                            }
                            for edge in &flow_now.edges {
                                if let (Some(from), Some(to)) =
                                    (flow_now.node(&edge.from), flow_now.node(&edge.to))
                                {
                                    let a = node_center(from);
                                    let b = node_center(to);
                                    let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                                    if mid.0 > left && mid.0 < right && mid.1 > top && mid.1 < bottom {
                                        next_edges.insert(edge.id.clone());
                                    }
                                }
                            }
                            if next_nodes.len() == 1 && next_edges.is_empty() {
                                selected_node.set(next_nodes.iter().next().cloned());
                                selected_edge.set(None);
                            } else if next_nodes.is_empty() && next_edges.len() == 1 {
                                selected_edge.set(next_edges.iter().next().cloned());
                                selected_node.set(None);
                            } else {
                                selected_node.set(None);
                                selected_edge.set(None);
                            }
                            selected_nodes.set(next_nodes);
                            selected_edges.set(next_edges);
                        }
                        marquee.set(Some(m));
                        return;
                    }
                    if let Some((from_id, _)) = connect_from() {
                        let world = client_to_world(point, view());
                        connect_preview.set(Some(world));
                        let hovered = flow_node_at(&draft().flow, world)
                            .filter(|id| id != &from_id);
                        connect_target.set(hovered);
                    }
                    let Some(d) = drag() else {
                        pointer_pos.set(None);
                        return;
                    };
                    if let FlowDrag::Pan { start, origin } = d {
                        let (_, _, z) = view();
                        view.set((origin.0 + point.0 - start.0, origin.1 + point.1 - start.1, z));
                        return;
                    }
                    pointer_pos.set(Some(point));
                    if !matches!(d, FlowDrag::Endpoint { .. }) {
                        apply_drag_point(point, &d, view(), draft);
                    }
                },
                onpointerup: move |event| {
                    pointer_pos.set(None);
                    if let Some(m) = marquee() {
                        marquee.set(None);
                        if !m.moved && !m.additive {
                            selected_node.set(None);
                            selected_edge.set(None);
                            selected_nodes.set(HashSet::new());
                            selected_edges.set(HashSet::new());
                        }
                        return;
                    }
                    if let Some((kind, _, _)) = palette_drag() {
                        palette_drag.set(None);
                        let cp = event.client_coordinates();
                        if let Some(world) = canvas_world_at((cp.x, cp.y), view()) {
                            add_node_at(
                                todo_id,
                                draft,
                                selected_node,
                                selected_edge,
                                selected_nodes,
                                selected_edges,
                                on_save,
                                kind,
                                world,
                            );
                        }
                        return;
                    }
                    if let Some(d) = drag() {
                        drag.set(None);
                        if !matches!(d, FlowDrag::Pan { .. }) {
                            let mut next = draft();
                            let mut commit = true;
                            if let FlowDrag::Move { ids, .. } = &d {
                                let moved = ids.iter().any(|(id, (x, y))| {
                                    next.flow
                                        .node(id)
                                        .is_some_and(|n| (n.x - x).abs() > 0.01 || (n.y - y).abs() > 0.01)
                                });
                                if moved {
                                    raise_nodes_to_front(&mut next.flow, ids);
                                }
                            }
                            if let FlowDrag::Endpoint { edge_id, end, start } = &d {
                                let cp = event.client_coordinates();
                                let moved = ((cp.x - start.0).powi(2) + (cp.y - start.1).powi(2)).sqrt() >= 3.0;
                                if !moved {
                                    commit = false;
                                } else {
                                    match canvas_world_at((cp.x, cp.y), view()) {
                                        Some(world) => match flow_node_at(&next.flow, world) {
                                            Some(target_id) => {
                                                commit = apply_endpoint_drop(
                                                    &mut next.flow,
                                                    edge_id,
                                                    *end,
                                                    &target_id,
                                                );
                                            }
                                            None => {
                                                next.flow.edges.retain(|e| &e.id != edge_id);
                                                if selected_edge().as_deref() == Some(edge_id.as_str()) {
                                                    selected_edge.set(None);
                                                }
                                                let mut edges = selected_edges();
                                                edges.remove(edge_id);
                                                selected_edges.set(edges);
                                            }
                                        },
                                        None => commit = false,
                                    }
                                }
                            }
                            if commit {
                                save(next);
                            }
                        }
                    }
                },
                onpointercancel: move |_| {
                    palette_drag.set(None);
                    pointer_pos.set(None);
                    marquee.set(None);
                    drag.set(None);
                },
                div { class: "flow-topbar",
                    div { class: "modal-eyebrow", "PROCESS EDITOR" }
                    div { class: "flow-topbar-title", {t("flow.title")} }
                    div { class: "flow-toolbar",
                        div { class: "flow-layouts",
                            span { class: "flow-layout-label", {t("flow.layout.label")} }
                            div {
                                class: "flow-seg flow-layout-switch",
                                role: "group",
                                aria_label: t("flow.layout.label"),
                                for option in FlowLayoutMode::ALL {
                                    button {
                                        key: "{option.label_key()}",
                                        r#type: "button",
                                        class: if layout_mode() == option { "on" } else { "" },
                                        aria_pressed: if layout_mode() == option { "true" } else { "false" },
                                        title: t(option.label_key()),
                                        onclick: move |_| {
                                            layout_mode.set(option);
                                            apply_layout(option);
                                        },
                                        {t(option.label_key())}
                                    }
                                }
                            }
                        }
                        div { class: "graph-controls flow-zoom-controls",
                            button {
                                class: "graph-control",
                                r#type: "button",
                                title: tr("缩小画布", "Zoom out"),
                                aria_label: tr("缩小画布", "Zoom out"),
                                onclick: move |_| { let (x, y, z) = view(); view.set((x, y, (z / 1.15).max(0.4))); },
                                Icon { name: "minus", size: 14 }
                            }
                            button {
                                class: "graph-zoom-value",
                                r#type: "button",
                                title: tr("重置缩放", "Reset zoom"),
                                aria_label: tr("重置缩放", "Reset zoom"),
                                onclick: move |_| { let (x, y, _) = view(); view.set((x, y, 1.0)); },
                                {format!("{:.0}%", vz * 100.0)}
                            }
                            button {
                                class: "graph-control",
                                r#type: "button",
                                title: tr("放大画布", "Zoom in"),
                                aria_label: tr("放大画布", "Zoom in"),
                                onclick: move |_| { let (x, y, z) = view(); view.set((x, y, (z * 1.15).min(1.5))); },
                                Icon { name: "plus", size: 14 }
                            }
                            button {
                                class: "graph-control",
                                r#type: "button",
                                title: tr("适应画布", "Fit to view"),
                                aria_label: tr("适应画布", "Fit to view"),
                                onclick: move |_| fit_view_now(view, &draft().flow),
                                Icon { name: "zen", size: 14 }
                            }
                        }
                        button { r#type: "button", class: "flow-tool play", onclick: start_sim, {t("flow.tool.simulate")} }
                        button {
                            r#type: "button",
                            class: "flow-close-btn",
                            title: t("flow.tool.close"),
                            aria_label: t("flow.tool.close"),
                            onclick: move |_| on_close.call(()),
                            Icon { name: "close", size: 16 }
                        }
                    }
                }

                div { class: "{body_class}",
                    if palette_open() {
                    aside { class: "flow-palette",
                        div { class: "flow-palette-head",
                            div { class: "flow-palette-title", {t("flow.palette.title")} }
                            button {
                                r#type: "button",
                                class: "flow-palette-collapse",
                                title: t("flow.palette.collapse"),
                                aria_label: t("flow.palette.collapse"),
                                onclick: move |_| {
                                    palette_drag.set(None);
                                    pointer_pos.set(None);
                                    palette_open.set(false);
                                },
                                "‹"
                            }
                        }
                        div { class: "flow-palette-list",
                            button {
                                r#type: "button", class: "flow-palette-item",
                                onpointerdown: move |event| {
                                    if event.trigger_button() != Some(MouseButton::Primary) { return; }
                                    event.stop_propagation();
                                    event.prevent_default();
                                    context_menu.set(None);
                                    let cp = event.client_coordinates();
                                    palette_drag.set(Some((FlowNodeType::Start, cp.x, cp.y)));
                                },
                                {t("flow.tool.start")}
                            }
                            button {
                                r#type: "button", class: "flow-palette-item",
                                onpointerdown: move |event| {
                                    if event.trigger_button() != Some(MouseButton::Primary) { return; }
                                    event.stop_propagation();
                                    event.prevent_default();
                                    context_menu.set(None);
                                    let cp = event.client_coordinates();
                                    palette_drag.set(Some((FlowNodeType::Step, cp.x, cp.y)));
                                },
                                {t("flow.tool.step")}
                            }
                            button {
                                r#type: "button", class: "flow-palette-item",
                                onpointerdown: move |event| {
                                    if event.trigger_button() != Some(MouseButton::Primary) { return; }
                                    event.stop_propagation();
                                    event.prevent_default();
                                    context_menu.set(None);
                                    let cp = event.client_coordinates();
                                    palette_drag.set(Some((FlowNodeType::Decision, cp.x, cp.y)));
                                },
                                {t("flow.tool.decision")}
                            }
                            button {
                                r#type: "button", class: "flow-palette-item",
                                onpointerdown: move |event| {
                                    if event.trigger_button() != Some(MouseButton::Primary) { return; }
                                    event.stop_propagation();
                                    event.prevent_default();
                                    context_menu.set(None);
                                    let cp = event.client_coordinates();
                                    palette_drag.set(Some((FlowNodeType::End, cp.x, cp.y)));
                                },
                                {t("flow.tool.end")}
                            }
                        }
                    }
                    }
                    div {
                        id: "super-todo-flow-canvas",
                        class: "{canvas_class}",
                        onpointerdown: move |event| {
                            event.stop_propagation();
                            context_menu.set(None);
                            let button = event.trigger_button();
                            let primary = button == Some(MouseButton::Primary);
                            let auxiliary = button == Some(MouseButton::Auxiliary);
                            if !primary && !auxiliary {
                                return;
                            }
                            let cp = event.client_coordinates();
                            let point = (cp.x, cp.y);
                            if connect_from().is_some() {
                                connect_from.set(None);
                                connect_preview.set(None);
                                connect_target.set(None);
                                return;
                            }
                            let modifiers = event.modifiers();
                            let touch = matches!(event.pointer_type().as_str(), "touch" | "pen");
                            let wants_pan = auxiliary
                                || (primary
                                    && (touch
                                        || modifiers.contains(Modifiers::ALT)
                                        || modifiers.contains(Modifiers::CONTROL)));
                            if wants_pan {
                                drag.set(None);
                                marquee.set(None);
                                let (ox, oy, _) = view();
                                drag.set(Some(FlowDrag::Pan { start: point, origin: (ox, oy) }));
                                return;
                            }
                            if !primary {
                                return;
                            }
                            let additive = modifiers.contains(Modifiers::SHIFT)
                                || modifiers.contains(Modifiers::META);
                            if additive {
                                marquee_base_nodes.set(selected_nodes());
                                marquee_base_edges.set(selected_edges());
                            } else {
                                marquee_base_nodes.set(HashSet::new());
                                marquee_base_edges.set(HashSet::new());
                                selected_node.set(None);
                                selected_edge.set(None);
                                selected_nodes.set(HashSet::new());
                                selected_edges.set(HashSet::new());
                            }
                            let world = client_to_world(point, view());
                            drag.set(None);
                            marquee.set(Some(FlowMarquee {
                                start: world,
                                current: world,
                                start_client: point,
                                moved: false,
                                additive,
                            }));
                        },
                        oncontextmenu: move |event| {
                            event.stop_propagation();
                            event.prevent_default();
                            context_menu.set(None);
                            let modifiers = event.modifiers();
                            if drag().is_some_and(|d| matches!(d, FlowDrag::Pan { .. }))
                                || modifiers.contains(Modifiers::CONTROL)
                                || modifiers.contains(Modifiers::ALT)
                            {
                                return;
                            }
                            let has_selection = selected_node().is_some()
                                || selected_edge().is_some()
                                || !selected_nodes().is_empty()
                                || !selected_edges().is_empty();
                            if has_selection {
                                let cp = event.client_coordinates();
                                context_menu.set(Some(FlowContextMenu {
                                    x: cp.x,
                                    y: cp.y,
                                    target: FlowContextTarget::Selection,
                                }));
                            }
                        },
                        if !palette_open() {
                            button {
                                r#type: "button",
                                class: "flow-palette-open",
                                title: t("flow.palette.expand"),
                                onclick: move |_| palette_open.set(true),
                                "› " {t("flow.palette.reopen")}
                            }
                        },
                        if !inspector_open() {
                            button {
                                r#type: "button",
                                class: "flow-inspector-open",
                                title: t("flow.inspector.expand"),
                                onclick: move |_| inspector_open.set(true),
                                "‹ " {t("flow.inspector.reopen")}
                            }
                        },
                        div { class: "flow-world", style: "transform: translate({vx}px, {vy}px) scale({vz});",
                            svg { class: "flow-edges",
                                defs {
                                    marker { id: "ft-arrow", view_box: "0 0 10 10", ref_x: "10", ref_y: "5", marker_width: "9", marker_height: "9", marker_units: "userSpaceOnUse", orient: "auto-start-reverse",
                                        path { class: "flow-arrow-default", d: "M 0 0 L 10 5 L 0 10 z" }
                                    }
                                    marker { id: "ft-arrow-branch", view_box: "0 0 10 10", ref_x: "10", ref_y: "5", marker_width: "9", marker_height: "9", marker_units: "userSpaceOnUse", orient: "auto-start-reverse",
                                        path { class: "flow-arrow-branch", d: "M 0 0 L 10 5 L 0 10 z" }
                                    }
                                    marker { id: "ft-arrow-coral", view_box: "0 0 10 10", ref_x: "10", ref_y: "5", marker_width: "9", marker_height: "9", marker_units: "userSpaceOnUse", orient: "auto-start-reverse",
                                        path { class: "flow-arrow-active", d: "M 0 0 L 10 5 L 0 10 z" }
                                    }
                                }
                                for edge in &flow.edges {
                                    {
                                        let (d, lp) = edge_geometry(&flow, edge);
                                        let from_decision = flow.node(&edge.from).is_some_and(|n| n.node_type == FlowNodeType::Decision);
                                        let is_loop = flow.is_loop(edge);
                                        let is_sel = sel_edge.as_deref() == Some(edge.id.as_str())
                                            || sel_edges.contains(&edge.id);
                                        let active = sim_value.as_ref().and_then(|s| s.last_edge.as_ref()) == Some(&edge.id);
                                        let cls = format!(
                                            "flow-edge-line {}{}{}",
                                            if is_loop { " loop" } else if from_decision { " branch" } else { "" },
                                            if is_sel { " sel" } else { "" },
                                            if active { " active" } else { "" }
                                        );
                                        let marker = if active { "ft-arrow-coral" }
                                            else if is_loop || !from_decision { "ft-arrow" }
                                            else { "ft-arrow-branch" };
                                        let branch_condition = flow
                                            .node(&edge.from)
                                            .filter(|n| n.node_type == FlowNodeType::Decision)
                                            .and_then(|n| n.branches.iter().find(|b| b.id == edge.port))
                                            .map(|b| b.description.clone());
                                        let label = branch_condition
                                            .filter(|text| !text.trim().is_empty())
                                            .unwrap_or_else(|| edge.label.clone());
                                        let eid = edge.id.clone();
                                        let eid_dbl = edge.id.clone();
                                        let eid_ctx = edge.id.clone();
                                        let width = (label.chars().count() as f32 * 11.0 + 14.0).max(34.0);
                                        rsx! {
                                            g { key: "{eid}",
                                                path { d: "{d}", class: "{cls}", marker_end: "url(#{marker})" }
                                                path {
                                                    d: "{d}", class: "flow-edge-hit",
                                                    onpointerdown: move |event| {
                                                        event.stop_propagation();
                                                        context_menu.set(None);
                                                        if event.trigger_button() != Some(MouseButton::Primary) {
                                                            return;
                                                        }
                                                        selected_edge.set(Some(eid.clone()));
                                                        selected_node.set(None);
                                                        selected_nodes.set(HashSet::new());
                                                        selected_edges.set(HashSet::from([eid.clone()]));
                                                    },
                                                    oncontextmenu: move |event| {
                                                        event.stop_propagation();
                                                        event.prevent_default();
                                                        let multi = selected_edges().contains(&eid_ctx)
                                                            && (selected_nodes().len() + selected_edges().len() > 1);
                                                        if !multi {
                                                            selected_edge.set(Some(eid_ctx.clone()));
                                                            selected_node.set(None);
                                                            selected_nodes.set(HashSet::new());
                                                            selected_edges.set(HashSet::from([eid_ctx.clone()]));
                                                        }
                                                        let cp = event.client_coordinates();
                                                        let target = if multi {
                                                            FlowContextTarget::Selection
                                                        } else {
                                                            FlowContextTarget::Edge(eid_ctx.clone())
                                                        };
                                                        context_menu.set(Some(FlowContextMenu {
                                                            x: cp.x,
                                                            y: cp.y,
                                                            target,
                                                        }));
                                                    },
                                                    ondblclick: move |event| {
                                                        event.stop_propagation();
                                                        event.prevent_default();
                                                        let cp = event.client_coordinates();
                                                        let world = client_to_world((cp.x, cp.y), view());
                                                        let mut next = record();
                                                        if let Some(edge) = next.flow.edges.iter_mut().find(|e| e.id == eid_dbl) {
                                                            if edge.auto_routed {
                                                                edge.auto_routed = false;
                                                                edge.bends.clear();
                                                            }
                                                            edge.bends.push(world);
                                                        }
                                                        commit_record(todo_id, draft, on_save, next);
                                                        selected_edge.set(Some(eid_dbl.clone()));
                                                        selected_node.set(None);
                                                        selected_nodes.set(HashSet::new());
                                                        selected_edges.set(HashSet::from([eid_dbl.clone()]));
                                                    }
                                                }
                                                if !label.is_empty() {
                                                    rect { class: "flow-edge-label-bg", x: "{lp.0 - width / 2.0}", y: "{lp.1 - 10.0}", width: "{width}", height: "19", rx: "6" }
                                                    text { class: "flow-edge-label", x: "{lp.0}", y: "{lp.1 + 3.0}", text_anchor: "middle", "{label}" }
                                                }
                                            }
                                        }
                                    }
                                }
                                if let Some((d, t)) = preview_pair {
                                    path { d: "{d}", class: "flow-edge-line preview", marker_end: "url(#ft-arrow-coral)" }
                                    circle { class: "flow-preview-dot", cx: "{t.0}", cy: "{t.1}", r: "4" }
                                }
                                if let Some(preview) = &endpoint_preview {
                                    if let Some(d) = &endpoint_preview_d {
                                        path {
                                            d: "{d}",
                                            class: "flow-edge-line preview",
                                            marker_end: "url(#ft-arrow-coral)",
                                        }
                                    }
                                    circle { class: "flow-preview-dot", cx: "{preview.tip.0}", cy: "{preview.tip.1}", r: "4" }
                                }
                            }
                            for node in &flow.nodes {
                                {
                                    let (w, h) = node.size();
                                    let is_sel = sel_node.as_deref() == Some(node.id.as_str())
                                        || sel_nodes.contains(&node.id);
                                    let is_run = sim_node.as_deref() == Some(node.id.as_str());
                                    let is_link_target = connect_target_id.as_deref() == Some(node.id.as_str())
                                        || endpoint_target_id.as_deref() == Some(node.id.as_str());
                                    let is_dragging = drag().is_some_and(|d| match d {
                                        FlowDrag::Move { ids, .. } => ids.iter().any(|(id, _)| id == &node.id),
                                        FlowDrag::Resize { id, .. } => id == node.id,
                                        _ => false,
                                    });
                                    let run_step = shown_run.as_ref().and_then(|run| {
                                        run.state
                                            .steps
                                            .iter()
                                            .find(|step| step.step_id == node.id)
                                            .cloned()
                                    });
                                    let run_status = run_step.as_ref().map(|step| step.status);
                                    let is_run_current = active_current_id.as_deref() == Some(node.id.as_str());
                                    let run_cls = match run_status {
                                        Some(FlowStepStatus::Done) => " run-done",
                                        Some(FlowStepStatus::Active) => " run-active",
                                        Some(FlowStepStatus::Failed) => " run-failed",
                                        Some(FlowStepStatus::Pending) if is_run_current => " run-active",
                                        _ if is_run_current && node.node_type == FlowNodeType::Decision => " run-active",
                                        _ => "",
                                    };
                                    let node_ai_run = if node.node_type == FlowNodeType::Step {
                                        shown_run.as_ref().and_then(|run| {
                                            ai_runs
                                                .iter()
                                                .rev()
                                                .find(|item| {
                                                    item.todo_id == todo_id
                                                        && item.target_kind == super_todo_core::AiRunTarget::Step
                                                        && item.step_id.as_deref() == Some(node.id.as_str())
                                                        && item.flow_run_id == Some(run.id)
                                                })
                                                .cloned()
                                        })
                                    } else {
                                        None
                                    };
                                    let ai_preview = node_ai_run.as_ref().and_then(|run| {
                                        if !run.result.trim().is_empty() {
                                            Some(excerpt(run.result.trim(), 44))
                                        } else if !run.error.trim().is_empty() {
                                            Some(excerpt(run.error.trim(), 44))
                                        } else if run.status != AiRunStatus::Succeeded {
                                            Some(status_label(run.status).to_string())
                                        } else {
                                            None
                                        }
                                    });
                                    let ai_preview_cls = if ai_preview.is_some() {
                                        " has-ai-preview"
                                    } else {
                                        ""
                                    };
                                    let cls = format!(
                                        "flow-node {}{}{}{}{}{}{}{}{}",
                                        node.node_type.as_str(),
                                        if is_sel { " sel" } else { "" },
                                        if node.done { " done" } else { "" },
                                        if is_run { " running" } else { "" },
                                        if is_link_target { " link-target" } else { "" },
                                        if is_dragging { " dragging" } else { "" },
                                        run_cls,
                                        ai_preview_cls,
                                        ""
                                    );
                                    let style = format!("left:{}px;top:{}px;width:{}px;height:{}px;", node.x, node.y, w, h);
                                    let nid = node.id.clone();
                                    let nid_main = nid.clone();
                                    let nid_up = nid.clone();
                                    let nid_out = nid.clone();
                                    let nid_ctx = nid.clone();
                                    let show_out = node.node_type != FlowNodeType::End;
                                    let branches = node.branches.clone();
                                    let is_decision = node.node_type == FlowNodeType::Decision;
                                    let show_badges = node.node_type == FlowNodeType::Step;
                                    let done_badge = node.done;
                                    let ai_badge = node.ai.as_ref().is_some_and(|a| a.enabled);
                                    rsx! {
                                        div {
                                            key: "{nid}",
                                            class: "{cls}",
                                            style: "{style}",
                                            onpointerdown: move |event| {
                                                event.stop_propagation();
                                                context_menu.set(None);
                                                if event.trigger_button() != Some(MouseButton::Primary) {
                                                    return;
                                                }
                                                if connect_to_node(todo_id, draft, connect_from, on_save, &nid_main, false) {
                                                    return;
                                                }
                                                let cp = event.client_coordinates();
                                                let point = (cp.x, cp.y);
                                                let (_, _, z) = view();
                                                let border_dir = border_direction(&event, w, h, z);
                                                let flow_now = draft().flow;
                                                let cur_node = flow_now.node(&nid_main).cloned();
                                                if let Some(dir) = border_dir {
                                                    if let Some(n) = &cur_node {
                                                        drag.set(Some(FlowDrag::Resize {
                                                            id: nid_main.clone(), dir, start: point,
                                                            origin: (n.x, n.y), size: (w, h),
                                                        }));
                                                    }
                                                    selected_node.set(Some(nid_main.clone()));
                                                    selected_edge.set(None);
                                                    selected_nodes.set(HashSet::from([nid_main.clone()]));
                                                    selected_edges.set(HashSet::new());
                                                } else if let Some(n) = cur_node {
                                                    let already = selected_nodes().contains(&nid_main);
                                                    if already {
                                                        selected_node.set(Some(nid_main.clone()));
                                                        selected_edge.set(None);
                                                    } else {
                                                        selected_node.set(Some(nid_main.clone()));
                                                        selected_edge.set(None);
                                                        selected_nodes.set(HashSet::from([nid_main.clone()]));
                                                        selected_edges.set(HashSet::new());
                                                    }
                                                    let drag_ids: Vec<(String, (f32, f32))> = if already {
                                                        let items: Vec<(String, (f32, f32))> = selected_nodes()
                                                            .into_iter()
                                                            .filter_map(|id| {
                                                                flow_now
                                                                    .node(&id)
                                                                    .map(|node| (id, (node.x, node.y)))
                                                            })
                                                            .collect();
                                                        if items.is_empty() {
                                                            vec![(nid_main.clone(), (n.x, n.y))]
                                                        } else {
                                                            items
                                                        }
                                                    } else {
                                                        vec![(nid_main.clone(), (n.x, n.y))]
                                                    };
                                                    drag.set(Some(FlowDrag::Move {
                                                        ids: drag_ids,
                                                        start: point,
                                                    }));
                                                }
                                            },
                                            onpointerup: move |_| {
                                                connect_to_node(todo_id, draft, connect_from, on_save, &nid_up, true);
                                            },
                                            oncontextmenu: move |event| {
                                                event.stop_propagation();
                                                event.prevent_default();
                                                let multi = selected_nodes().contains(&nid_ctx)
                                                    && (selected_nodes().len() + selected_edges().len() > 1);
                                                if !multi {
                                                    selected_node.set(Some(nid_ctx.clone()));
                                                    selected_edge.set(None);
                                                    selected_nodes.set(HashSet::from([nid_ctx.clone()]));
                                                    selected_edges.set(HashSet::new());
                                                }
                                                let cp = event.client_coordinates();
                                                let target = if multi {
                                                    FlowContextTarget::Selection
                                                } else {
                                                    FlowContextTarget::Node(nid_ctx.clone())
                                                };
                                                context_menu.set(Some(FlowContextMenu {
                                                    x: cp.x,
                                                    y: cp.y,
                                                    target,
                                                }));
                                            },
                                            if is_decision {
                                                svg { class: "flow-diamond", view_box: "0 0 176 136", preserve_aspect_ratio: "none",
                                                    polygon { points: "88,4 172,68 88,132 4,68" }
                                                }
                                            }
                                            div { class: "flow-node-content",
                                                div { class: "flow-node-type", {t(node_type_label(node.node_type))} }
                                                div { class: "flow-node-title", "{node.description}" }
                                                if show_badges {
                                                    div { class: "flow-node-badges",
                                                        if done_badge { span { class: "flow-mini-badge done", "✓" } }
                                                        if ai_badge { span { class: "flow-mini-badge ai", "✦ AI" } }
                                                        if let Some(status) = run_status {
                                                            span { class: "flow-mini-badge run-{status.as_str()}",
                                                                {flow_step_status_label(status)}
                                                            }
                                                        }
                                                    }
                                                }
                                                if let Some(preview) = ai_preview.as_ref() {
                                                    div { class: "flow-node-ai-preview", title: "{preview}",
                                                        {preview.clone()}
                                                    }
                                                }
                                            }
                                            if is_decision {
                                                for branch in &branches {
                                                    {
                                                        let branch_taken = flow
                                                            .edges
                                                            .iter()
                                                            .any(|e| e.from == node.id && e.port == branch.id);
                                                        if branch_taken {
                                                            rsx! {}
                                                        } else {
                                                            let p = node.port_point(&branch.id);
                                                            let x_pct = (p.0 - node.x) / w * 100.0;
                                                            let y_pct = (p.1 - node.y) / h * 100.0;
                                                            let bid = branch.id.clone();
                                                            let nid_bp = nid.clone();
                                                            rsx! {
                                                                div {
                                                                    key: "{bid}",
                                                                    class: "flow-port out",
                                                                    style: "left:{x_pct}%;top:{y_pct}%;margin-left:-8px;margin-top:-8px",
                                                                    title: "{branch.description}",
                                                                    onpointerdown: move |event| {
                                                                        if event.trigger_button() != Some(MouseButton::Primary) {
                                                                            return;
                                                                        }
                                                                        event.stop_propagation();
                                                                        context_menu.set(None);
                                                                        connect_preview.set(None);
                                                                        connect_target.set(None);
                                                                        connect_from.set(Some((nid_bp.clone(), bid.clone())));
                                                                        selected_node.set(Some(nid_bp.clone()));
                                                                        selected_edge.set(None);
                                                                        selected_nodes.set(HashSet::from([nid_bp.clone()]));
                                                                        selected_edges.set(HashSet::new());
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            } else if show_out {
                                                div {
                                                    class: "flow-port out",
                                                    title: t("flow.tool.connect"),
                                                    onpointerdown: move |event| {
                                                        if event.trigger_button() != Some(MouseButton::Primary) {
                                                            return;
                                                        }
                                                        event.stop_propagation();
                                                        context_menu.set(None);
                                                        connect_preview.set(None);
                                                        connect_target.set(None);
                                                        connect_from.set(Some((nid_out.clone(), "out".to_string())));
                                                        selected_node.set(Some(nid_out.clone()));
                                                        selected_edge.set(None);
                                                        selected_nodes.set(HashSet::from([nid_out.clone()]));
                                                        selected_edges.set(HashSet::new());
                                                    }
                                                }
                                            }
                                            for dir in ["nw", "n", "ne", "sw", "s", "se"] {
                                                {
                                                    let nid_rs = nid.clone();
                                                    rsx! {
                                                        div {
                                                            key: "{dir}",
                                                            class: "flow-resize-handle {dir}",
                                                            onpointerdown: move |event| {
                                                                if event.trigger_button() != Some(MouseButton::Primary) {
                                                                    return;
                                                                }
                                                                event.stop_propagation();
                                                                context_menu.set(None);
                                                                let cp = event.client_coordinates();
                                                                let point = (cp.x, cp.y);
                                                                if let Some(n) = draft().flow.node(&nid_rs).cloned() {
                                                                    let (cw, ch) = n.size();
                                                                    drag.set(Some(FlowDrag::Resize {
                                                                        id: nid_rs.clone(), dir, start: point,
                                                                        origin: (n.x, n.y), size: (cw, ch),
                                                                    }));
                                                                }
                                                                selected_node.set(Some(nid_rs.clone()));
                                                                selected_edge.set(None);
                                                                selected_nodes.set(HashSet::from([nid_rs.clone()]));
                                                                selected_edges.set(HashSet::new());
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(edge) = selected_edge_data.clone() {
                                if let Some((source_pt, target_pt)) = selected_edge_ports {
                                svg { class: "flow-bend-overlay",
                                    if !edge.auto_routed && edge.bends.is_empty() {
                                        if let Some(mid) = selected_edge_mid {
                                            {
                                                let edge_id_drag = edge.id.clone();
                                                let edge_id_sel = edge.id.clone();
                                                rsx! {
                                                    circle {
                                                        class: "flow-bend-handle ghost",
                                                        cx: "{mid.0}", cy: "{mid.1}", r: "6",
                                                        onpointerdown: move |event| {
                                                            event.stop_propagation();
                                                            event.prevent_default();
                                                            let cp = event.client_coordinates();
                                                            let mut next = record();
                                                            let mut index = 0usize;
                                                            if let Some(e) = next.flow.edges.iter_mut().find(|e| e.id == edge_id_drag) {
                                                                e.bends.push(mid);
                                                                index = e.bends.len() - 1;
                                                            }
                                                            draft.set(next);
                                                            drag.set(Some(FlowDrag::Bend {
                                                                edge_id: edge_id_drag.clone(),
                                                                index,
                                                                start: (cp.x, cp.y),
                                                                origin: mid,
                                                            }));
                                                            selected_edge.set(Some(edge_id_sel.clone()));
                                                            selected_node.set(None);
                                                            selected_nodes.set(HashSet::new());
                                                            selected_edges.set(HashSet::from([edge_id_sel.clone()]));
                                                        },
                                                    }
                                                }
                                            }
                                        }
                                    } else if !edge.auto_routed {
                                        for (bend_index, bend) in edge.bends.clone().into_iter().enumerate() {
                                            {
                                                let edge_id_drag = edge.id.clone();
                                                let edge_id_sel = edge.id.clone();
                                                let edge_id_del = edge.id.clone();
                                                rsx! {
                                                    circle {
                                                        key: "bend-{bend_index}",
                                                        class: "flow-bend-handle",
                                                        cx: "{bend.0}", cy: "{bend.1}", r: "5.5",
                                                        onpointerdown: move |event| {
                                                            event.stop_propagation();
                                                            event.prevent_default();
                                                            let cp = event.client_coordinates();
                                                            drag.set(Some(FlowDrag::Bend {
                                                                edge_id: edge_id_drag.clone(),
                                                                index: bend_index,
                                                                start: (cp.x, cp.y),
                                                                origin: bend,
                                                            }));
                                                            selected_edge.set(Some(edge_id_sel.clone()));
                                                            selected_node.set(None);
                                                            selected_nodes.set(HashSet::new());
                                                            selected_edges.set(HashSet::from([edge_id_sel.clone()]));
                                                        },
                                                        ondoubleclick: move |event| {
                                                            event.stop_propagation();
                                                            event.prevent_default();
                                                            drag.set(None);
                                                            let mut next = record();
                                                            if let Some(e) = next.flow.edges.iter_mut().find(|e| e.id == edge_id_del) {
                                                                if bend_index < e.bends.len() {
                                                                    e.bends.remove(bend_index);
                                                                }
                                                            }
                                                            commit_record(todo_id, draft, on_save, next);
                                                        },
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    {
                                        let eid_source = edge.id.clone();
                                        let eid_source_sel = edge.id.clone();
                                        let eid_target = edge.id.clone();
                                        let eid_target_sel = edge.id.clone();
                                        rsx! {
                                            circle {
                                                class: "flow-endpoint-handle source",
                                                cx: "{source_pt.0}", cy: "{source_pt.1}", r: "6",
                                                onpointerdown: move |event| {
                                                    if event.trigger_button() != Some(MouseButton::Primary) {
                                                        return;
                                                    }
                                                    event.stop_propagation();
                                                    event.prevent_default();
                                                    context_menu.set(None);
                                                    let cp = event.client_coordinates();
                                                    pointer_pos.set(Some((cp.x, cp.y)));
                                                    drag.set(Some(FlowDrag::Endpoint {
                                                        edge_id: eid_source.clone(),
                                                        end: EdgeEnd::Source,
                                                        start: (cp.x, cp.y),
                                                    }));
                                                    selected_edge.set(Some(eid_source_sel.clone()));
                                                    selected_node.set(None);
                                                    selected_nodes.set(HashSet::new());
                                                    selected_edges.set(HashSet::from([eid_source_sel.clone()]));
                                                },
                                            }
                                            circle {
                                                class: "flow-endpoint-handle target",
                                                cx: "{target_pt.0}", cy: "{target_pt.1}", r: "6",
                                                onpointerdown: move |event| {
                                                    if event.trigger_button() != Some(MouseButton::Primary) {
                                                        return;
                                                    }
                                                    event.stop_propagation();
                                                    event.prevent_default();
                                                    context_menu.set(None);
                                                    let cp = event.client_coordinates();
                                                    pointer_pos.set(Some((cp.x, cp.y)));
                                                    drag.set(Some(FlowDrag::Endpoint {
                                                        edge_id: eid_target.clone(),
                                                        end: EdgeEnd::Target,
                                                        start: (cp.x, cp.y),
                                                    }));
                                                    selected_edge.set(Some(eid_target_sel.clone()));
                                                    selected_node.set(None);
                                                    selected_nodes.set(HashSet::new());
                                                    selected_edges.set(HashSet::from([eid_target_sel.clone()]));
                                                },
                                            }
                                        }
                                    }
                                }
                                }
                            }
                            if let Some((mx, my, mw, mh)) = marquee_rect {
                                div {
                                    class: "flow-marquee",
                                    style: "left:{mx}px;top:{my}px;width:{mw}px;height:{mh}px;",
                                }
                            }
                        }
                    }

                    if inspector_open() {
                    aside { class: "flow-inspector",
                        div { class: "flow-inspector-head",
                            span {
                                if sel_node.is_some() { {t("flow.inspector.node")} }
                                else if sel_edge.is_some() { {t("flow.inspector.edge")} }
                                else { {t("flow.node_desc")} }
                            }
                            button {
                                r#type: "button",
                                class: "flow-inspector-collapse",
                                title: t("flow.inspector.collapse"),
                                aria_label: t("flow.inspector.collapse"),
                                onclick: move |_| inspector_open.set(false),
                                "›"
                            }
                        }
                        div { class: "flow-inspector-body",
                            if let Some(id) = sel_node {
                                FlowNodeInspector {
                                    todo_id,
                                    id,
                                    draft,
                                    record: current.clone(),
                                    run_step: inspector_run_step.clone(),
                                    step_ai_run: inspector_step_ai_run.clone(),
                                    active_run: active_run.clone(),
                                    on_save,
                                    on_run_ai: on_run_step_ai,
                                    on_complete_step,
                                    on_fail_step,
                                    on_choose_branch,
                                }
                            } else if let Some(eid) = sel_edge {
                                FlowEdgeInspector {
                                    todo_id,
                                    eid,
                                    draft,
                                    record: current.clone(),
                                    on_save,
                                }
                            } else {
                                div { class: "flow-empty",
                                    div { {t("flow.inspector.empty")} }
                                    div { style: "margin-top:10px",
                                        {t_args(
                                            "flow.inspector.stats",
                                            &[
                                                flow.nodes.len().to_string(),
                                                flow.edges.len().to_string(),
                                                flow.step_nodes().count().to_string(),
                                                flow.edges.iter().filter(|e| flow.is_loop(e)).count().to_string(),
                                            ],
                                        )}
                                    }
                                }
                            }
                        }
                    }
                    }
                }

                div { class: "flow-simbar",
                    div { class: "flow-sim-status",
                        span { class: if sim_value.is_some() { "flow-sim-dot live" } else { "flow-sim-dot" } }
                        if let Some(s) = &sim_value {
                            {s.path.get(s.idx).and_then(|id| flow.node(id))
                                .map(|n| t_args("flow.sim.current", &[n.description.clone()]))
                                .unwrap_or_else(|| t("flow.sim.done").to_string())}
                        } else {
                            {t("flow.sim.idle")}
                        }
                    }
                    div { class: "flow-sim-log",
                        if let Some(s) = &sim_value {
                            span { "{t(\"flow.sim.log\")} · " }
                            {s.log.iter().rev().take(3).rev().cloned().collect::<Vec<String>>().join(" · ")}
                        } else {
                            {t("flow.sim.idle_hint")}
                        }
                    }
                    if let Some(s) = &sim_value {
                        if let Some(sim_node_now) = sim_active.clone() {
                            if sim_node_now.node_type == FlowNodeType::Decision {
                                div { class: "flow-sim-branches",
                                    for branch in sim_node_now.branches.clone() {
                                        button {
                                            r#type: "button", class: "flow-tool",
                                            onclick: {
                                                let bid = branch.id.clone();
                                                let mut sim = sim;
                                                move |_| {
                                                    if let Some(mut state) = sim() {
                                                        let cur_flow = draft().flow;
                                                        let decision = state.path.get(state.idx)
                                                            .and_then(|id| cur_flow.node(id)).cloned();
                                                        let desc = decision.as_ref()
                                                            .and_then(|d| d.branches.iter().find(|b| b.id == bid))
                                                            .map(|b| b.description.clone())
                                                            .unwrap_or_default();
                                                        let edge = cur_flow.edges.iter()
                                                            .find(|e| e.from == state.path[state.idx] && e.port == bid).cloned();
                                                        if let Some(edge) = edge {
                                                            state.log.push(t_args("flow.sim.branch_log", &[
                                                                decision.as_ref().map(|d| d.description.clone()).unwrap_or_default(),
                                                                desc,
                                                            ]));
                                                            if sim_goto(&mut state, &edge) {
                                                                sim.set(Some(state));
                                                            } else {
                                                                sim.set(None);
                                                            }
                                                        } else {
                                                            state.log.push(t("flow.sim.branch_missing").to_string());
                                                            sim.set(Some(state));
                                                            sim.set(None);
                                                        }
                                                    }
                                                }
                                            },
                                            "{branch.description}"
                                        }
                                    }
                                }
                            } else {
                                button {
                                    r#type: "button", class: "flow-tool",
                                    onclick: move |_| {
                                        let cur_flow = draft().flow;
                                        let mut rec = draft();
                                        if let Some(mut state) = sim() {
                                            sim_advance_step(&mut state, &mut rec, &cur_flow, None);
                                            if state.path.get(state.idx).is_some() {
                                                sim.set(Some(state));
                                            } else {
                                                sim.set(None);
                                            }
                                            save(rec);
                                        }
                                    },
                                    {t("flow.sim.next")}
                                }
                            }
                            if flow.edges.iter().any(|e| e.from == sim_node_now.id && flow.is_loop(e)) {
                                button {
                                    r#type: "button", class: "flow-tool",
                                    onclick: move |_| {
                                        let cur_flow = draft().flow;
                                        let mut rec = draft();
                                        let loop_edge = cur_flow.edges.iter()
                                            .find(|e| e.from == sim_node_now.id && cur_flow.is_loop(e)).cloned();
                                        if let (Some(mut state), Some(edge)) = (sim(), loop_edge) {
                                            sim_advance_step(&mut state, &mut rec, &cur_flow, Some(edge.id));
                                            if state.path.get(state.idx).is_some() {
                                                sim.set(Some(state));
                                            } else {
                                                sim.set(None);
                                            }
                                            save(rec);
                                        }
                                    },
                                    {t("flow.sim.loop")}
                                }
                            }
                        }
                        button { r#type: "button", class: "flow-tool", onclick: move |_| stop_sim(), {t("flow.sim.stop")} }
                    }
                }
                if let Some(menu) = menu_state.clone() {
                    {
                        let flow_now = draft().flow;
                        let is_start = match &menu.target {
                            FlowContextTarget::Node(id) => flow_now
                                .node(id)
                                .is_some_and(|n| n.node_type == FlowNodeType::Start),
                            FlowContextTarget::Edge(_) => false,
                            FlowContextTarget::Selection => {
                                let mut any_node = false;
                                let mut any_deletable = false;
                                let mut any_start = false;
                                for id in selected_nodes().iter().chain(selected_node().iter()) {
                                    if let Some(node) = flow_now.node(id) {
                                        any_node = true;
                                        if node.node_type == FlowNodeType::Start {
                                            any_start = true;
                                        } else {
                                            any_deletable = true;
                                        }
                                    }
                                }
                                if !selected_edges().is_empty() || selected_edge().is_some() {
                                    any_deletable = true;
                                }
                                any_node && any_start && !any_deletable
                            }
                        };
                        let label = if is_start {
                            t("flow.menu.start_locked").to_string()
                        } else {
                            match &menu.target {
                                FlowContextTarget::Node(_) => t("flow.menu.delete_node").to_string(),
                                FlowContextTarget::Edge(_) => t("flow.menu.delete_edge").to_string(),
                                FlowContextTarget::Selection => t("flow.menu.delete_selected").to_string(),
                            }
                        };
                        let menu_step = match &menu.target {
                            FlowContextTarget::Node(id) => flow_now
                                .node(id)
                                .filter(|n| n.node_type == FlowNodeType::Step)
                                .map(|n| (id.clone(), n.done)),
                            _ => None,
                        };
                        rsx! {
                            div {
                                class: "flow-context-menu",
                                style: "left:{menu.x}px;top:{menu.y}px;",
                                onpointerdown: move |event| event.stop_propagation(),
                                oncontextmenu: move |event| {
                                    event.stop_propagation();
                                    event.prevent_default();
                                },
                                if let Some((step_id, done)) = menu_step.clone() {
                                    button {
                                        r#type: "button",
                                        class: "flow-context-item",
                                        onclick: move |_| {
                                            context_menu.set(None);
                                            let mut next = draft();
                                            if let Some(node) = next.flow.node_mut(&step_id) {
                                                node.done = !done;
                                            }
                                            commit_record(todo_id, draft, on_save, next);
                                        },
                                        {if done { t("flow.menu.mark_undone") } else { t("flow.menu.mark_done") }}
                                    }
                                }
                                button {
                                    r#type: "button",
                                    class: "flow-context-item danger",
                                    disabled: is_start,
                                    onclick: move |_| {
                                        context_menu.set(None);
                                        delete_selected_now(todo_id, draft, selected_node, selected_edge, selected_nodes, selected_edges, on_save);
                                    },
                                    {label}
                                }
                            }
                        }
                    }
                }
            }
            if let Some((kind, px, py)) = palette_state {
                div { class: "flow-palette-ghost", style: "left:{px}px;top:{py}px;",
                    {palette_ghost_preview(kind)}
                }
            }
        }
    }
}

fn sim_advance_step(
    state: &mut FlowSim,
    record: &mut TaskFlowRecord,
    flow: &TaskFlow,
    edge_id: Option<String>,
) {
    let cur_id = state.path[state.idx].clone();
    let Some(node) = flow.node(&cur_id).cloned() else { return };
    if node.node_type == FlowNodeType::Step {
        let mut line = t_args("flow.sim.complete", &[node.description.clone()]);
        if node.ai.as_ref().is_some_and(|a| a.enabled) {
            line.push(' ');
            line.push_str(&t("flow.sim.ai"));
        }
        state.log.push(line);
        if let Some(step) = record.flow.node_mut(&cur_id) {
            step.done = true;
        }
    }
    let edge = edge_id
        .and_then(|id| flow.edges.iter().find(|e| e.id == id).cloned())
        .or_else(|| {
            flow.edges
                .iter()
                .find(|e| e.from == cur_id && e.port == "out" && !flow.is_loop(e))
                .cloned()
        });
    let Some(edge) = edge else {
        state.log.push(t("flow.sim.done").to_string());
        state.path.clear();
        return;
    };
    if flow.is_loop(&edge) {
        if let Some(target) = record.flow.node_mut(&edge.to) {
            if target.node_type == FlowNodeType::Step {
                target.done = false;
            }
        }
        let target_desc = flow.node(&edge.to).map(|n| n.description.clone()).unwrap_or_default();
        state.log.push(t_args("flow.sim.loop_log", &[edge.label.clone(), target_desc]));
    }
    if !sim_goto(state, &edge) {
        state.path.clear();
    }
}

#[component]
fn FlowNodeInspector(
    todo_id: i64,
    id: String,
    draft: Signal<TaskFlowRecord>,
    record: TaskFlowRecord,
    run_step: Option<FlowStepState>,
    step_ai_run: Option<TaskAiRun>,
    active_run: Option<TaskFlowRun>,
    on_save: EventHandler<TaskFlowInput>,
    on_run_ai: EventHandler<String>,
    on_complete_step: EventHandler<(i64, String)>,
    on_fail_step: EventHandler<(i64, String)>,
    on_choose_branch: EventHandler<(i64, String, String)>,
) -> Element {
    let Some(node) = record.flow.node(&id).cloned() else { return rsx! {}; };
    let kind = node.node_type;
    let is_step = kind == FlowNodeType::Step;
    let ai = node.ai.clone().unwrap_or_default();
    let active_step_here = active_run.as_ref().is_some_and(|run| {
        run.status == FlowRunStatus::Waiting && run.state.current.as_deref() == Some(id.as_str())
    });
    let active_decision_here = active_run.as_ref().is_some_and(|run| {
        run.status == FlowRunStatus::WaitingDecision && run.state.current.as_deref() == Some(id.as_str())
    });

    let ai_mutate = {
        let id = id.clone();
        move |enabled: bool,
              trigger: StepAiTrigger,
              prompt: String,
              auto_complete: bool| {
            apply_mutation(todo_id, draft, &id, on_save, move |rec, nid| {
                if let Some(node) = rec.flow.node_mut(nid) {
                    let action = node.ai.get_or_insert_with(StepAiAction::default);
                    action.enabled = enabled;
                    action.trigger = trigger;
                    action.prompt = live_text(&prompt, STEP_AI_PROMPT_MAX_CHARS);
                    action.auto_complete = auto_complete;
                }
            });
        }
    };

    rsx! {
        div { class: "flow-field",
            label { {t("flow.node_desc")} }
            input {
                r#type: "text",
                value: "{node.description}",
                oninput: {
                    let record = record.clone();
                    let id = id.clone();
                    move |event| {
                        let value = event.value();
                        apply_mutation(todo_id, draft, &id, on_save, move |rec, nid| {
                            if let Some(node) = rec.flow.node_mut(nid) {
                                node.description = live_text(&value, FLOW_DESCRIPTION_MAX_CHARS);
                            }
                        });
                    }
                }
            }
        }
        if is_step {
            label { class: "flow-check-row",
                input {
                    r#type: "checkbox",
                    checked: node.done,
                    onchange: {
                        let record = record.clone();
                        let id = id.clone();
                        move |event| {
                            let done = event.checked();
                            apply_mutation(todo_id, draft, &id, on_save, move |rec, nid| {
                                if let Some(node) = rec.flow.node_mut(nid) {
                                    node.done = done;
                                }
                            });
                        }
                    }
                }
                {t("flow.node_done")}
            }
            if let Some(step) = run_step.as_ref() {
                div { class: "flow-run-step-box {step.status.as_str()}",
                    div { class: "flow-run-step-head",
                        span { class: "flow-run-step-state {step.status.as_str()}",
                            {flow_step_status_label(step.status)}
                        }
                        if active_step_here {
                            if let Some(run) = active_run.as_ref() {
                                div { class: "flow-run-step-actions",
                                    button {
                                        r#type: "button",
                                        class: "flow-tool primary",
                                        onclick: {
                                            let run_id = run.id;
                                            let sid = id.clone();
                                            move |_| on_complete_step.call((run_id, sid.clone()))
                                        },
                                        {t("flow.run.complete_step")}
                                    }
                                    button {
                                        r#type: "button",
                                        class: "flow-tool",
                                        onclick: {
                                            let run_id = run.id;
                                            let sid = id.clone();
                                            move |_| on_fail_step.call((run_id, sid.clone()))
                                        },
                                        {t("flow.run.fail_step")}
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "flow-subhead",
                span { {t("flow.inspector.ai")} }
                label { class: "flow-toggle",
                    input {
                        r#type: "checkbox",
                        checked: ai.enabled,
                        onchange: {
                            let ai_mutate = ai_mutate.clone();
                            let prompt = ai.prompt.clone();
                            let trigger = ai.trigger;
                            let auto_complete = ai.auto_complete;
                            move |event| {
                                ai_mutate(event.checked(), trigger, prompt.clone(), auto_complete)
                            }
                        }
                    }
                    {t("flow.inspector.ai_enable")}
                }
            }
            div { class: "flow-inspector-box",
                div { class: "flow-field",
                    label { {t("flow.inspector.ai_trigger")} }
                    div { class: "flow-seg", role: "group", aria_label: t("flow.inspector.ai_trigger"),
                        for option in StepAiTrigger::ALL {
                            {
                                let key = match option {
                                    StepAiTrigger::Enter => "flow.step_ai.enter",
                                    StepAiTrigger::Complete => "flow.step_ai.complete",
                                    StepAiTrigger::Fail => "flow.step_ai.fail",
                                    StepAiTrigger::Manual => "flow.step_ai.manual",
                                };
                                let selected = ai.trigger == option;
                                rsx! {
                                    button {
                                        key: "{key}",
                                        r#type: "button",
                                        class: if selected { "on" } else { "" },
                                        onclick: {
                                            let ai_mutate = ai_mutate.clone();
                                            let enabled = ai.enabled;
                                            let prompt = ai.prompt.clone();
                                            let auto_complete = ai.auto_complete;
                                            move |_| {
                                                ai_mutate(enabled, option, prompt.clone(), auto_complete)
                                            }
                                        },
                                        {t(key)}
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "flow-field",
                    label { {t("flow.inspector.ai_prompt")} }
                    textarea {
                        maxlength: "{STEP_AI_PROMPT_MAX_CHARS}",
                        oninput: {
                            let ai_mutate = ai_mutate.clone();
                            let enabled = ai.enabled;
                            let trigger = ai.trigger;
                            let auto_complete = ai.auto_complete;
                            move |event| {
                                ai_mutate(enabled, trigger, event.value(), auto_complete)
                            }
                        },
                        "{ai.prompt}"
                    }
                }
                label { class: "flow-check-row",
                    input {
                        r#type: "checkbox",
                        checked: ai.auto_complete,
                        onchange: {
                            let ai_mutate = ai_mutate.clone();
                            let enabled = ai.enabled;
                            let trigger = ai.trigger;
                            let prompt = ai.prompt.clone();
                            move |event| {
                                ai_mutate(enabled, trigger, prompt.clone(), event.checked())
                            }
                        }
                    }
                    {t("flow.inspector.ai_auto_complete")}
                }
                button {
                    r#type: "button", class: "flow-tool",
                    disabled: !ai.enabled || ai.prompt.trim().is_empty(),
                    onclick: {
                        let run_id = id.clone();
                        move |_| on_run_ai.call(run_id.clone())
                    },
                    {t("flow.inspector.ai_run")}
                }
            }
            if let Some(run) = step_ai_run.as_ref() {
                div { class: "flow-ai-result-box {status_class(run.status)}",
                    div { class: "flow-ai-result-head",
                        span { class: "flow-ai-result-trigger",
                            Icon { name: "sparkle", size: 11 }
                            {trigger_label(run.trigger)}
                        }
                        span { class: "flow-ai-result-status {status_class(run.status)}",
                            {status_label(run.status)}
                        }
                    }
                    if !run.result.trim().is_empty() {
                        div { class: "flow-ai-result-text", "{run.result}" }
                    } else if !run.error.trim().is_empty() {
                        div { class: "flow-ai-result-text error", "{run.error}" }
                    } else {
                        div { class: "flow-ai-result-empty", {t("ai.status.pending")} }
                    }
                }
            }
        }
        if kind == FlowNodeType::Decision {
            if active_decision_here {
                if let Some(run) = active_run.as_ref() {
                    div { class: "flow-decision-choose",
                        div { class: "flow-subhead",
                            span { {t("flow.run.choose_branch")} }
                        }
                        div { class: "flow-decision-branches",
                            for branch in node.branches.clone() {
                                button {
                                    key: "flow-run-branch-{branch.id}",
                                    r#type: "button",
                                    class: "flow-tool",
                                    onclick: {
                                        let run_id = run.id;
                                        let did = id.clone();
                                        let bid = branch.id.clone();
                                        move |_| on_choose_branch.call((run_id, did.clone(), bid.clone()))
                                    },
                                    "{branch.description}"
                                }
                            }
                        }
                    }
                }
            }
            div { class: "flow-subhead",
                span { {t_args("flow.node_branches", &[node.branches.len().to_string()])} }
                button {
                    r#type: "button", class: "flow-link",
                    onclick: {
                        let record = record.clone();
                        let id = id.clone();
                        move |_| apply_mutation(todo_id, draft, &id, on_save, |rec, nid| {
                            if let Some(node) = rec.flow.node_mut(nid) {
                                if node.branches.len() < FLOW_MAX_BRANCHES {
                                    node.branches.push(FlowBranch {
                                        id: uid("b"),
                                        description: t("flow.new_branch").to_string(),
                                    });
                                }
                            }
                        })
                    },
                    {t("flow.add_branch")}
                }
            }
            for (i, branch) in node.branches.iter().enumerate() {
                div { class: "flow-branch-row",
                    span { class: "flow-idx", "{i + 1}" }
                    input {
                        r#type: "text",
                        value: "{branch.description}",
                        oninput: {
                            let record = record.clone();
                            let id = id.clone();
                            let bid = branch.id.clone();
                            move |event| {
                                let value = event.value();
                                let bid = bid.clone();
                                apply_mutation(todo_id, draft, &id, on_save, move |rec, nid| {
                                    if let Some(node) = rec.flow.node_mut(nid) {
                                        if let Some(b) = node.branches.iter_mut().find(|b| b.id == bid) {
                                            b.description = live_text(&value, FLOW_DESCRIPTION_MAX_CHARS);
                                        }
                                    }
                                });
                            }
                        }
                    }
                    button {
                        r#type: "button", class: "flow-branch-del",
                        disabled: node.branches.len() <= 1,
                        onclick: {
                            let record = record.clone();
                            let id = id.clone();
                            let bid = branch.id.clone();
                            move |_| {
                                let bid = bid.clone();
                                apply_mutation(todo_id, draft, &id, on_save, move |rec, nid| {
                                if let Some(node) = rec.flow.node_mut(nid) {
                                    if node.branches.len() > 1 {
                                        node.branches.retain(|b| b.id != bid);
                                        rec.flow.edges.retain(|e| !(e.from == nid && e.port == bid));
                                    }
                                }
                                })
                            }
                        },
                        "×"
                    }
                }
            }
            div { class: "flow-empty", {t("flow.node_branches_hint")} }
        }
        if !is_step && kind != FlowNodeType::Decision {
            div { class: "flow-empty", {t("flow.node_start_hint")} }
        }
    }
}

#[component]
fn FlowEdgeInspector(
    todo_id: i64,
    eid: String,
    draft: Signal<TaskFlowRecord>,
    record: TaskFlowRecord,
    on_save: EventHandler<TaskFlowInput>,
) -> Element {
    let Some(edge) = record.flow.edges.iter().find(|e| e.id == eid).cloned() else { return rsx! {}; };
    let from_desc = record.flow.node(&edge.from).map(|n| n.description.clone()).unwrap_or_default();
    let to_desc = record.flow.node(&edge.to).map(|n| n.description.clone()).unwrap_or_default();
    let branch = record
        .flow
        .node(&edge.from)
        .filter(|n| n.node_type == FlowNodeType::Decision)
        .and_then(|n| n.branches.iter().find(|b| b.id == edge.port))
        .map(|b| (edge.from.clone(), b.description.clone()));
    rsx! {
        div { class: "flow-empty", style: "padding-top:0",
            b { "{from_desc}" } " → " b { "{to_desc}" }
        }
        if let Some((from_id, branch_description)) = branch.clone() {
            div { class: "flow-field",
                label { {t("flow.inspector.branch_condition")} }
                input {
                    r#type: "text",
                    value: "{branch_description}",
                    oninput: {
                        let record = record.clone();
                        let eid = eid.clone();
                        let from_id = from_id.clone();
                        let edge_port = edge.port.clone();
                        move |event| {
                            let value = event.value();
                            let from_id = from_id.clone();
                            let edge_port = edge_port.clone();
                            apply_mutation(todo_id, draft, &eid, on_save, move |rec, _id| {
                                if let Some(node) = rec.flow.node_mut(&from_id) {
                                    if let Some(branch) = node.branches.iter_mut().find(|b| b.id == edge_port) {
                                        branch.description = live_text(&value, FLOW_DESCRIPTION_MAX_CHARS);
                                    }
                                }
                            });
                        }
                    }
                }
            }
        } else {
            div { class: "flow-field",
                label { {t("flow.inspector.edge_label")} }
                input {
                    r#type: "text",
                    value: "{edge.label}",
                    oninput: {
                        let record = record.clone();
                        let eid = eid.clone();
                        move |event| {
                            let value = event.value();
                            apply_mutation(todo_id, draft, &eid, on_save, move |rec, id| {
                                if let Some(edge) = rec.flow.edges.iter_mut().find(|e| e.id == id) {
                                    edge.label = live_text(&value, FLOW_DESCRIPTION_MAX_CHARS);
                                }
                            });
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod routing_tests {
    use super::*;
    use super_todo_core::starter_flow;

    fn sample_flow() -> TaskFlow {
        let mut flow = starter_flow("first", "s1");
        let mut decision = FlowNode::new("d1", FlowNodeType::Decision, "which?", 500.0, 232.0);
        decision.branches = vec![
            FlowBranch { id: "b1".into(), description: "yes".into() },
            FlowBranch { id: "b2".into(), description: "no".into() },
        ];
        flow.nodes.push(decision);
        flow.nodes.push(FlowNode::new("s2", FlowNodeType::Step, "second", 740.0, 120.0));
        flow.nodes.push(FlowNode::new("s3", FlowNodeType::Step, "third", 740.0, 360.0));
        flow.edges.retain(|e| e.id != "e2");
        flow.edges.extend([
            FlowEdge { id: "e2".into(), from: "s1".into(), port: "out".into(), to: "d1".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e3".into(), from: "d1".into(), port: "b1".into(), to: "s2".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e4".into(), from: "d1".into(), port: "b2".into(), to: "s3".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e5".into(), from: "s3".into(), port: "out".into(), to: "s1".into(), label: "retry".into(), loop_edge: true, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e6".into(), from: "s2".into(), port: "out".into(), to: "end".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
        ]);
        flow
    }

    fn boxes_overlap(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
        a.0 < b.0 + b.2 - 1.0
            && a.0 + a.2 > b.0 + 1.0
            && a.1 < b.1 + b.3 - 1.0
            && a.1 + a.3 > b.1 + 1.0
    }

    fn route_hits_node(points: &[(f32, f32)], node: &FlowNode) -> bool {
        let (w, h) = node.size();
        let cx = node.x + w / 2.0;
        let cy = node.y + h / 2.0;
        let diamond = node.node_type == FlowNodeType::Decision;
        for pair in points.windows(2) {
            for step in 0..=40 {
                let k = step as f32 / 40.0;
                let x = pair[0].0 + (pair[1].0 - pair[0].0) * k;
                let y = pair[0].1 + (pair[1].1 - pair[0].1) * k;
                if diamond {
                    let hw = 84.0 / 176.0 * w - 2.0;
                    let hh = 64.0 / 136.0 * h - 2.0;
                    if (x - cx).abs() / hw + (y - cy).abs() / hh < 1.0 {
                        return true;
                    }
                } else {
                    let (l, t, r, b) = (node.x + 2.0, node.y + 2.0, node.x + w - 2.0, node.y + h - 2.0);
                    if x > l && x < r && y > t && y < b {
                        return true;
                    }
                }
            }
        }
        false
    }

    #[test]
    fn layout_modes_keep_nodes_separate() {
        for mode in FlowLayoutMode::ALL {
            let mut flow = sample_flow();
            arrange_flow(&mut flow, mode);
            let mut boxes = Vec::new();
            for node in &flow.nodes {
                let (w, h) = node.size();
                assert!(node.x.is_finite() && node.y.is_finite());
                assert!(node.x >= 0.0 && node.y >= 0.0, "{:?} placed at {},{}", mode_label(mode), node.x, node.y);
                let rect = (node.x, node.y, w, h);
                for other in &boxes {
                    assert!(!boxes_overlap(rect, *other), "overlap in {:?}: {:?} vs {:?}", mode_label(mode), rect, other);
                }
                boxes.push(rect);
            }
            for edge in &flow.edges {
                assert!(
                    edge.auto_routed,
                    "edge {} not routed in {:?}",
                    edge.id,
                    mode_label(mode)
                );
                let (d, _) = edge_geometry(&flow, edge);
                assert!(!d.is_empty());
                let raw = auto_route_points(&flow, edge).unwrap();
                let stored = persisted_route_points(&flow, edge).unwrap();
                for (a, b) in [(raw.first().unwrap(), stored.first().unwrap()), (raw.last().unwrap(), stored.last().unwrap())] {
                    assert!((a.0 - b.0).abs() < 0.2 && (a.1 - b.1).abs() < 0.2, "anchors differ in {:?}: {:?} vs {:?}", mode_label(mode), a, b);
                }
            }
        }
    }

    fn mode_label(mode: FlowLayoutMode) -> &'static str {
        match mode {
            FlowLayoutMode::Horizontal => "horizontal",
            FlowLayoutMode::Vertical => "vertical",
            FlowLayoutMode::Tree => "tree",
            FlowLayoutMode::Star => "star",
        }
    }

    #[test]
    fn routes_around_blocking_node() {
        let mut flow = TaskFlow { nodes: vec![
            FlowNode::new("a", FlowNodeType::Step, "a", 40.0, 120.0),
            FlowNode::new("b", FlowNodeType::Step, "b", 290.0, 120.0),
            FlowNode::new("c", FlowNodeType::Step, "c", 540.0, 120.0),
        ], edges: vec![
            FlowEdge { id: "e".into(), from: "a".into(), port: "out".into(), to: "c".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
        ] };
        let edge = flow.edges[0].clone();
        let points = auto_route_points(&flow, &edge).expect("route should exist");
        assert!(route_hits_node(&points, flow.node("b").unwrap()) == false, "route crosses blocker: {:?}", points);
        for node in &flow.nodes {
            let (w, h) = node.size();
            assert!(points.len() >= 2 && w > 0.0 && h > 0.0);
        }
        // The straight line would cross the blocker, so the route must bend.
        let ys: Vec<f32> = points.iter().map(|p| p.1).collect();
        assert!(ys.iter().cloned().fold(f32::MAX, f32::min) < 120.0
            || ys.iter().cloned().fold(f32::MIN, f32::max) > 194.0);
    }

    #[test]
    fn endpoint_drag_retargets_edges() {
        let mut flow = sample_flow();
        let mut decision = FlowNode::new("d2", FlowNodeType::Decision, "again?", 260.0, 420.0);
        decision.branches = vec![
            FlowBranch { id: "b1".into(), description: "yes".into() },
            FlowBranch { id: "b2".into(), description: "no".into() },
        ];
        flow.nodes.push(decision);
        flow.edges.push(FlowEdge {
            id: "e7".into(),
            from: "d2".into(),
            port: "b1".into(),
            to: "end".into(),
            label: String::new(),
            loop_edge: false,
            bends: vec![(10.0, 10.0)],
            auto_routed: true,
        });
        assert!(!apply_endpoint_drop(&mut flow, "e3", EdgeEnd::Target, "d1"));
        assert!(!apply_endpoint_drop(&mut flow, "e3", EdgeEnd::Source, "end"));
        assert!(apply_endpoint_drop(&mut flow, "e3", EdgeEnd::Target, "s3"));
        let edge = flow.edges.iter().find(|e| e.id == "e3").unwrap();
        assert_eq!(edge.to, "s3");
        assert!(edge.bends.is_empty() && !edge.auto_routed);
        assert!(!apply_endpoint_drop(&mut flow, "e3", EdgeEnd::Source, "d1"));
        assert!(apply_endpoint_drop(&mut flow, "e3", EdgeEnd::Source, "d2"));
        let edge = flow.edges.iter().find(|e| e.id == "e3").unwrap();
        assert_eq!((edge.from.as_str(), edge.port.as_str()), ("d2", "b2"));
    }

    #[test]
    fn routed_edges_avoid_nodes_after_layout() {
        for mode in FlowLayoutMode::ALL {
            let mut flow = sample_flow();
            arrange_flow(&mut flow, mode);
            for edge in &flow.edges {
                let Some(points) = auto_route_points(&flow, edge) else { continue };
                for node in &flow.nodes {
                    assert!(
                        !route_hits_node(&points, node),
                        "edge {} crosses {} in {:?}: {:?}",
                        edge.id,
                        node.id,
                        mode_label(mode),
                        points
                    );
                }
            }
        }
    }
}
