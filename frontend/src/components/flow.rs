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
    build_agent_prompt, next_flow_trigger_slot, AgentPromptInput, AiTrigger, FlowBranch, FlowEdge,
    FlowMode, FlowNode, FlowNodeType, FlowRepeat, TaskFlow, TaskFlowInput, TaskFlowRecord,
    FLOW_COORD_MAX, FLOW_COORD_MIN,
    FLOW_NAME_MAX_CHARS,
    FLOW_TEXT_MAX_CHARS,
    FLOW_TRIGGER_INTERVAL_MAX_MINUTES, FLOW_TRIGGER_INTERVAL_MIN_MINUTES,
};
use crate::components::date_field::DateField;
use crate::components::icons::Icon;
use crate::components::modals::{NotesViewerModal, RichTextEditorModal};
use crate::date;
use crate::i18n::{t, t_args, tr};

fn apply_mutation(
    todo_id: i64,
    record: Signal<TaskFlowRecord>,
    id: &str,
    on_save: EventHandler<TaskFlowInput>,
    f: impl FnOnce(&mut TaskFlowRecord, &str),
) {
    let mut next = record();
    f(&mut next, id);
    commit_record(todo_id, record, on_save, next);
}

fn set_flow_edge_shape(
    todo_id: i64,
    record: Signal<TaskFlowRecord>,
    edge_id: &str,
    shape: &str,
    on_save: EventHandler<TaskFlowInput>,
) {
    let shape = shape.to_string();
    apply_mutation(todo_id, record, edge_id, on_save, move |rec, id| {
        if let Some(edge) = rec.flow.edges.iter_mut().find(|e| e.id == id) {
            edge.shape = shape.clone();
            edge.auto_routed = false;
        }
    });
}

fn clear_flow_edge_bends(
    todo_id: i64,
    record: Signal<TaskFlowRecord>,
    edge_id: &str,
    on_save: EventHandler<TaskFlowInput>,
) {
    apply_mutation(todo_id, record, edge_id, on_save, move |rec, id| {
        if let Some(edge) = rec.flow.edges.iter_mut().find(|e| e.id == id) {
            edge.bends.clear();
            edge.auto_routed = false;
        }
    });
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

pub fn records_for(flows: &[TaskFlowRecord], todo_id: i64) -> Vec<TaskFlowRecord> {
    let mut records: Vec<TaskFlowRecord> = flows
        .iter()
        .filter(|record| record.todo_id == todo_id)
        .cloned()
        .collect();
    records.sort_by_key(|record| record.id);
    records
}

/// Generates a positive id for a new execution flow. The UI assigns ids so a
/// new card can be edited immediately without waiting for a server round-trip.
pub fn new_flow_id() -> i64 {
    let seq = UID_COUNTER.fetch_add(1, Ordering::Relaxed) % 1000;
    now_ms().max(1) * 1000 + seq as i64
}

fn make_input(todo_id: i64, record: &TaskFlowRecord) -> TaskFlowInput {
    TaskFlowInput {
        id: record.id,
        todo_id,
        name: record.name.clone(),
        flow_mode: record.flow_mode,
        description: record.description.clone(),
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

/// Rich HTML preview shown inside a flow element. Legacy `name` and
/// `description` are merged into one description until the node is saved.
fn node_description_html(node: &FlowNode) -> String {
    let name = node.name.trim();
    let detail = node.description.trim();
    let combined = match (name.is_empty(), detail.is_empty()) {
        (false, false) => format!("{name}\n{detail}"),
        (false, true) => name.to_string(),
        (true, false) => detail.to_string(),
        (true, true) => String::new(),
    };
    crate::richtext::to_html(&combined)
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

/// Task progress lives in the task info tab and is entered manually.
#[component]
pub fn FlowProgressCard(
    todo_id: i64,
    progress: u8,
    on_save: EventHandler<(i64, i64)>,
) -> Element {
    let mut value = use_signal(|| i64::from(progress.min(100)));
    let current = value().clamp(0, 100);
    let pct = current;
    rsx! {
        div { class: "flow-progress-card task-info-progress",
            div { class: "flow-section-head",
                div { class: "flow-section-title",
                    {t("flow.progress")}
                }
            }
            div { class: "flow-manual-row",
                input {
                    r#type: "range", min: "0", max: "100",
                    value: "{pct}",
                    oninput: move |event| {
                        if let Ok(v) = event.value().parse::<i64>() {
                            let v = v.clamp(0, 100);
                            value.set(v);
                            on_save.call((todo_id, v));
                        }
                    }
                }
                input {
                    class: "flow-num-input", r#type: "number", min: "0", max: "100",
                    value: "{pct}",
                    onchange: move |event| {
                        if let Ok(v) = event.value().parse::<i64>() {
                            let v = v.clamp(0, 100);
                            value.set(v);
                            on_save.call((todo_id, v));
                        }
                    }
                }
                span { class: "flow-hint", "%" }
            }
        }
    }
}

fn commit_execution(
    mut records: Signal<Vec<TaskFlowRecord>>,
    on_save: EventHandler<TaskFlowInput>,
    todo_id: i64,
    record_id: i64,
    f: impl FnOnce(&mut TaskFlowRecord),
) {
    let mut list = records();
    let Some(slot) = list.iter_mut().find(|record| record.id == record_id) else {
        return;
    };
    f(slot);
    slot.updated_at = now_ms();
    let next = slot.clone();
    records.set(list);
    on_save.call(make_input(todo_id, &next));
}

/// Task flow group in the smart flow tab. Each flow is a compact row that
/// expands into its editor; only one flow is open at a time.
#[component]
pub fn FlowGroup(
    todo_id: i64,
    records: Signal<Vec<TaskFlowRecord>>,
    task_title: String,
    task_notes: String,
    task_due: Option<String>,
    task_risk: Option<String>,
    project_name: String,
    ai_context: String,
    on_save: EventHandler<TaskFlowInput>,
    on_delete: EventHandler<i64>,
    on_open_editor: EventHandler<(i64, Option<String>)>,
    on_run_flow: EventHandler<i64>,
) -> Element {
    let items = records();
    let mut expanded_id = use_signal(|| items.first().map(|record| record.id));
    rsx! {
        div { class: "flow-executions",
            div { class: "flow-executions-bar",
                div { class: "flow-executions-heading",
                    div { class: "flow-executions-title", {t("flow.executions.title")} }
                    div { class: "flow-executions-subtitle",
                        {t_args("flow.executions.count", &[items.len().to_string()])}
                    }
                }
                button {
                    r#type: "button",
                    class: "flow-executions-add",
                    onclick: move |_| {
                        let id = new_flow_id();
                        let mut list = records();
                        list.push(TaskFlowRecord::with_id(id, todo_id, now_ms()));
                        records.set(list);
                        expanded_id.set(Some(id));
                    },
                    Icon { name: "plus", size: 14 }
                    {t("flow.execution.add")}
                }
            }
            if items.is_empty() {
                div { class: "flow-executions-empty",
                    div { class: "flow-executions-empty-icon", Icon { name: "sparkle", size: 22 } }
                    div { class: "flow-executions-empty-title", {t("flow.executions.empty_title")} }
                    div { class: "flow-executions-empty-desc", {t("flow.executions.empty_desc")} }
                    button {
                        r#type: "button",
                        class: "flow-executions-empty-btn",
                        onclick: move |_| {
                            let id = new_flow_id();
                            let mut list = records();
                            list.push(TaskFlowRecord::with_id(id, todo_id, now_ms()));
                            records.set(list);
                            expanded_id.set(Some(id));
                        },
                        Icon { name: "plus", size: 15 }
                        {t("flow.executions.empty_add")}
                    }
                }
            } else {
                div { class: "flow-acc-list",
                    for (index, record) in items.iter().enumerate() {
                        FlowExecutionCard {
                            key: "{record.id}",
                            todo_id,
                            index: index + 1,
                            record: record.clone(),
                            records,
                            expanded_id,
                            task_title: task_title.clone(),
                            task_notes: task_notes.clone(),
                            task_due: task_due.clone(),
                            task_risk: task_risk.clone(),
                            project_name: project_name.clone(),
                            ai_context: ai_context.clone(),
                            on_save,
                            on_delete,
                            on_open_editor,
                            on_run_flow,
                        }
                    }
                }
            }
        }
    }
}

#[component]
#[allow(clippy::too_many_arguments)]
fn FlowExecutionCard(
    todo_id: i64,
    index: usize,
    record: TaskFlowRecord,
    records: Signal<Vec<TaskFlowRecord>>,
    expanded_id: Signal<Option<i64>>,
    task_title: String,
    task_notes: String,
    task_due: Option<String>,
    task_risk: Option<String>,
    project_name: String,
    ai_context: String,
    on_save: EventHandler<TaskFlowInput>,
    on_delete: EventHandler<i64>,
    on_open_editor: EventHandler<(i64, Option<String>)>,
    on_run_flow: EventHandler<i64>,
) -> Element {
    let mut expanded = expanded_id;
    let mut prompt_preview_open = use_signal(|| false);
    let record_id = record.id;
    let is_open = expanded_id() == Some(record_id);
    let record_name = record.name.clone();
    let trigger = record.trigger.clone();
    let flow_mode = record.flow_mode;
    let description = record.description.clone();
    let prompt_empty = record.ai_prompt().is_empty();
    let preview_prompt = build_agent_prompt(&AgentPromptInput {
        trigger: AiTrigger::Flow,
        title: &task_title,
        project: &project_name,
        due: task_due.as_deref(),
        risk: task_risk.as_deref(),
        notes_html: &task_notes,
        instructions: &record.ai_prompt(),
        general_context: &ai_context,
    });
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
    let next_slot_label = next_slot.as_ref().map(|slot| slot.replace('T', " "));
    let step_count = record.step_count();
    let decision_count = record
        .flow
        .nodes
        .iter()
        .filter(|node| node.node_type == FlowNodeType::Decision)
        .count();
    let display_name = if record.name.trim().is_empty() {
        t_args("flow.execution.title", &[index.to_string()])
    } else {
        record.name.trim().to_string()
    };
    let mode_short = if flow_mode == FlowMode::Flow {
        t("flow.execution.mode_flow")
    } else {
        t("flow.execution.mode_desc")
    };
    let status_label = if trigger.enabled {
        t("flow.execution.status_enabled")
    } else {
        t("flow.execution.status_disabled")
    };
    let content_preview = if flow_mode == FlowMode::Flow {
        if step_count == 0 {
            t("flow.execution.no_steps").to_string()
        } else {
            t_args(
                "flow.flowchart.summary",
                &[step_count.to_string(), decision_count.to_string()],
            )
        }
    } else {
        let cleaned = record.description.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() {
            t("flow.execution.content_empty").to_string()
        } else if cleaned.chars().count() > 36 {
            let mut short: String = cleaned.chars().take(36).collect();
            short.push('…');
            short
        } else {
            cleaned
        }
    };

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
            text.push_str(&t_args("flow.trigger.until", &[end.replace('T', " ")]));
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
    let start_id = format!("flow-trigger-start-{record_id}");
    let end_id = format!("flow-trigger-end-{record_id}");
    let description_id = format!("flow-description-{record_id}");

    rsx! {
        div { class: if is_open { "flow-acc-item open" } else { "flow-acc-item" },
            div {
                class: "flow-acc-row",
                role: "button",
                tabindex: "0",
                onclick: move |_| {
                    if expanded() == Some(record_id) {
                        expanded.set(None);
                    } else {
                        expanded.set(Some(record_id));
                    }
                },
                span { class: "flow-acc-index", "{index}" }
                div { class: "flow-acc-copy",
                    div { class: "flow-acc-name", "{display_name}" }
                    div { class: "flow-acc-meta",
                        span { class: if trigger.enabled { "flow-exec-dot on" } else { "flow-exec-dot" } }
                        span { class: "flow-acc-schedule", "{summary}" }
                        span { class: "flow-acc-sep", "·" }
                        span { class: "flow-acc-preview", "{content_preview}" }
                    }
                }
                span { class: "flow-acc-mode", "{mode_short}" }
                div { class: "flow-acc-actions",
                    button {
                        r#type: "button",
                        class: "flow-acc-run",
                        disabled: prompt_empty,
                        title: t("flow.trigger.manual_run"),
                        aria_label: t("flow.trigger.manual_run"),
                        onclick: move |event| {
                            event.stop_propagation();
                            on_run_flow.call(record_id);
                        },
                        {t("flow.trigger.manual_run")}
                    }
                    button {
                        r#type: "button",
                        class: if trigger.enabled { "flow-acc-status on" } else { "flow-acc-status" },
                        role: "switch",
                        aria_checked: if trigger.enabled { "true" } else { "false" },
                        title: t("flow.trigger.enable"),
                        aria_label: t("flow.trigger.enable"),
                        onclick: move |event| {
                            event.stop_propagation();
                            commit_execution(records, on_save, todo_id, record_id, |rec| {
                                let turning_on = !rec.trigger.enabled;
                                rec.trigger.enabled = turning_on;
                                if turning_on
                                    && rec
                                        .trigger
                                        .start_at
                                        .as_deref()
                                        .is_none_or(|value| value.trim().is_empty())
                                {
                                    rec.trigger.start_at = Some(format!(
                                        "{}T09:00",
                                        date::add_days(&date::today_iso(), 1)
                                    ));
                                }
                            });
                        },
                        "{status_label}"
                    }
                    span { class: "flow-acc-chevron", "›" }
                }
            }
            if is_open {
                div { class: "flow-acc-body",
                    div { class: "flow-execution-head",
                        div { class: "flow-execution-identity",
                            span { class: if trigger.enabled { "flow-exec-dot on" } else { "flow-exec-dot" } }
                            div { class: "flow-execution-copy",
                                input {
                                    class: "flow-execution-name-input",
                                    r#type: "text",
                                    maxlength: "{FLOW_NAME_MAX_CHARS}",
                                    value: "{record_name}",
                                    placeholder: t_args("flow.execution.title", &[index.to_string()]),
                                    aria_label: t("flow.execution.name_label"),
                                    oninput: move |event| {
                                        let value = event.value();
                                        commit_execution(records, on_save, todo_id, record_id, move |rec| {
                                            rec.name = value.clone();
                                        });
                                    },
                                }
                            }
                        }
                        div { class: "flow-execution-actions",
                            button {
                                r#type: "button",
                                class: "flow-execution-del",
                                title: t("flow.execution.delete"),
                                aria_label: t("flow.execution.delete"),
                                onclick: move |_| {
                                    let mut list = records();
                                    list.retain(|item| item.id != record_id);
                                    let next_id = list.first().map(|item| item.id);
                                    records.set(list);
                                    if expanded() == Some(record_id) {
                                        expanded.set(next_id);
                                    }
                                    if record_id > 0 {
                                        on_delete.call(record_id);
                                    }
                                },
                                Icon { name: "trash", size: 14 }
                            }
                        }
                    }
                    div { class: "flow-execution-body",
                        div { class: "flow-block flow-mode-block",
                            div { class: "flow-section-head",
                                span { class: "flow-trigger-title", {t("flow.ai_mode")} }
                                div { class: "flow-seg", role: "group", aria_label: t("flow.ai_mode"),
                                    button {
                                        r#type: "button",
                                        class: if flow_mode == FlowMode::Description { "on" } else { "" },
                                        onclick: move |_| commit_execution(records, on_save, todo_id, record_id, |rec| {
                                            rec.flow_mode = FlowMode::Description;
                                        }),
                                        {t("flow.mode.description")}
                                    }
                                    button {
                                        r#type: "button",
                                        class: if flow_mode == FlowMode::Flow { "on" } else { "" },
                                        onclick: move |_| commit_execution(records, on_save, todo_id, record_id, |rec| {
                                            rec.flow_mode = FlowMode::Flow;
                                        }),
                                        {t("flow.mode.flow")}
                                    }
                                }
                            }
                        }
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
                                        class: if trigger.enabled { "switch on" } else { "switch" },
                                        role: "switch",
                                        aria_checked: if trigger.enabled { "true" } else { "false" },
                                        aria_label: t("flow.trigger.enable"),
                                        onclick: move |_| commit_execution(records, on_save, todo_id, record_id, |rec| {
                                            let turning_on = !rec.trigger.enabled;
                                            rec.trigger.enabled = turning_on;
                                            if turning_on
                                                && rec
                                                    .trigger
                                                    .start_at
                                                    .as_deref()
                                                    .is_none_or(|value| value.trim().is_empty())
                                            {
                                                rec.trigger.start_at = Some(format!(
                                                    "{}T09:00",
                                                    date::add_days(&date::today_iso(), 1)
                                                ));
                                            }
                                        }),
                                    }
                                }
                            }
                            div { class: "flow-trigger-form",
                                div { class: "flow-trigger-field",
                                    span { class: "flow-trigger-label", {t("flow.trigger.start")} }
                                    DateField {
                                        id: start_id.clone(),
                                        label: t("flow.trigger.start").to_string(),
                                        value: start_at.clone(),
                                        today: date::today_iso(),
                                        compact: false,
                                        on_change: move |value: String| {
                                            commit_execution(records, on_save, todo_id, record_id, move |rec| {
                                                rec.trigger.start_at = if value.trim().is_empty() {
                                                    None
                                                } else {
                                                    Some(value.clone())
                                                };
                                            });
                                        },
                                    }
                                }
                                div { class: "flow-trigger-field",
                                    span { class: "flow-trigger-label", {t("flow.trigger.end")} }
                                    DateField {
                                        id: end_id.clone(),
                                        label: t("flow.trigger.end").to_string(),
                                        value: repeat_end.clone(),
                                        today: date::today_iso(),
                                        compact: false,
                                        on_change: move |value: String| {
                                            commit_execution(records, on_save, todo_id, record_id, move |rec| {
                                                if let Some(repeat) = rec.trigger.repeat.as_mut() {
                                                    repeat.end_at = if value.trim().is_empty() {
                                                        None
                                                    } else {
                                                        Some(value.clone())
                                                    };
                                                }
                                            });
                                        },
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
                                            onclick: move |_| commit_execution(records, on_save, todo_id, record_id, |rec| {
                                                if rec.trigger.repeat.is_some() {
                                                    rec.trigger.repeat = None;
                                                } else {
                                                    let end_at = rec
                                                        .trigger
                                                        .repeat
                                                        .as_ref()
                                                        .and_then(|r| r.end_at.clone());
                                                    rec.trigger.repeat = Some(FlowRepeat {
                                                        interval_minutes: 60,
                                                        end_at,
                                                    });
                                                }
                                            }),
                                        }
                                        if repeat_enabled {
                                            span { class: "flow-repeat-prefix", {t("flow.trigger.every")} }
                                            input {
                                                class: "flow-interval-input",
                                                r#type: "number",
                                                min: "{FLOW_TRIGGER_INTERVAL_MIN_MINUTES}",
                                                max: "{FLOW_TRIGGER_INTERVAL_MAX_MINUTES}",
                                                value: "{interval}",
                                                onchange: move |event| {
                                                    let value = event.value();
                                                    commit_execution(records, on_save, todo_id, record_id, move |rec| {
                                                        if let Ok(parsed) = value.trim().parse::<u32>() {
                                                            let minutes = parsed.clamp(
                                                                FLOW_TRIGGER_INTERVAL_MIN_MINUTES,
                                                                FLOW_TRIGGER_INTERVAL_MAX_MINUTES,
                                                            );
                                                            if let Some(repeat) = rec.trigger.repeat.as_mut() {
                                                                repeat.interval_minutes = minutes;
                                                            }
                                                        }
                                                    });
                                                },
                                            }
                                            span { class: "flow-repeat-unit", {t("flow.trigger.minutes")} }
                                        } else {
                                            span { class: "flow-repeat-off-text", {t("flow.trigger.repeat_off")} }
                                        }
                                    }
                                }
                            }
                            div { class: "flow-content-block",
                                if flow_mode == FlowMode::Description {
                                    div { class: "flow-content-label-row",
                                        label { class: "flow-content-label", r#for: "{description_id}", {t("flow.description.label")} }
                                        button {
                                            r#type: "button",
                                            class: "flow-link flow-content-prompt-btn",
                                            onclick: move |_| prompt_preview_open.set(true),
                                            Icon { name: "sparkle", size: 13 }
                                            span { {tr("查看 AI 任务描述", "View AI prompt")} }
                                        }
                                    }
                                    textarea {
                                        id: "{description_id}",
                                        class: "flow-description-input",
                                        maxlength: "{FLOW_TEXT_MAX_CHARS}",
                                        placeholder: t("flow.description.placeholder"),
                                        value: "{description}",
                                        oninput: move |event| {
                                            let value = event.value();
                                            commit_execution(records, on_save, todo_id, record_id, move |rec| {
                                                rec.description = value.clone();
                                            });
                                        },
                                    }
                                } else {
                                    label { class: "flow-content-label", {t("flow.flowchart.label")} }
                                    div { class: "flow-flowchart-card",
                                        span { class: "flow-flowchart-icon", Icon { name: "graph", size: 18 } }
                                        div { class: "flow-flowchart-copy",
                                            div { class: "flow-flowchart-meta",
                                                if step_count == 0 {
                                                    {t("flow.flowchart.empty")}
                                                } else {
                                                    {t_args("flow.flowchart.summary", &[
                                                        step_count.to_string(),
                                                        decision_count.to_string(),
                                                    ])}
                                                }
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            class: "flow-tool primary",
                                            onclick: move |_| on_open_editor.call((record_id, None)),
                                            {t("flow.edit_flow")}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if prompt_preview_open() {
            div { class: "flow-prompt-overlay", role: "dialog", aria_label: tr("AI 任务描述", "AI prompt"),
                div { class: "modal-backdrop", onclick: move |_| prompt_preview_open.set(false) }
                div { class: "modal-card notes-viewer-card flow-prompt-card",
                    div { class: "modal-head",
                        div {
                            div { class: "modal-eyebrow", "AI PROMPT" }
                            h2 { class: "modal-title", {tr("AI 任务描述", "AI prompt")} }
                        }
                        button {
                            class: "icon-btn modal-close",
                            title: tr("关闭", "Close"),
                            aria_label: tr("关闭", "Close"),
                            onclick: move |_| prompt_preview_open.set(false),
                            Icon { name: "close", size: 18 }
                        }
                    }
                    div { class: "flow-prompt-body",
                        pre { class: "flow-prompt-text", "{preview_prompt}" }
                    }
                    div { class: "rich-footer",
                        span { class: "rich-count-wrap", {tr("实时根据当前内容生成", "Generated live from the current content")} }
                        div { class: "rich-footer-actions",
                            button {
                                r#type: "button",
                                class: "btn-secondary",
                                onclick: move |_| {
                                    let literal = serde_json::to_string(&preview_prompt).unwrap_or_default();
                                    let _ = document::eval(&format!(
                                        "navigator.clipboard?.writeText({literal});"
                                    ));
                                },
                                {tr("复制", "Copy")}
                            }
                            button {
                                r#type: "button",
                                class: "btn-primary",
                                onclick: move |_| prompt_preview_open.set(false),
                                {tr("关闭", "Close")}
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

fn straight_path(points: &[(f32, f32)]) -> String {
    if points.len() < 2 {
        return String::new();
    }
    let mut d = format!("M {:.1} {:.1}", points[0].0, points[0].1);
    for point in &points[1..] {
        d.push_str(&format!(" L {:.1} {:.1}", point.0, point.1));
    }
    d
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

#[cfg(test)]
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
        let d = if edge.shape == "straight" {
            straight_path(&points)
        } else {
            smooth_path(&points)
        };
        return (d, (mid.0, mid.1 - 12.0));
    }
    if edge.shape == "straight" {
        return (
            straight_path(&[p, q]),
            ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0 - 12.0),
        );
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
            } else if flow
                .edges
                .iter()
                .any(|e| e.id != edge.id && e.from == target_id && e.port == "out")
            {
                None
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
    let port_taken = next
        .flow
        .edges
        .iter()
        .any(|e| e.from == from_id && e.port == port);
    if from_id != target_id && !port_taken {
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
            shape: String::new(),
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
    draft: Signal<TaskFlowRecord>,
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
            FlowBranch { id: uid("b"), name: t("flow.new_branch").to_string(), description: String::new() },
            FlowBranch { id: uid("b"), name: t("flow.new_branch").to_string(), description: String::new() },
        ];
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
    draft: Signal<TaskFlowRecord>,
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
            div { class: "flow-node-content flow-node-desc",
                span { class: "flow-node-desc-empty", "{title}" }
            }
        }
    }
}

#[component]
pub fn FlowEditorModal(
    todo_id: i64,
    record: Signal<TaskFlowRecord>,
    initial_selected: Option<String>,
    task_title: String,
    task_notes: String,
    task_due: Option<String>,
    task_risk: Option<String>,
    project_name: String,
    ai_context: String,
    on_save: EventHandler<TaskFlowInput>,
    on_close: EventHandler<()>,
) -> Element {
    let mut draft = record;
    let mut prompt_preview_open = use_signal(|| false);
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
    let mut desc_preview_node = use_signal(|| None::<String>);
    let mut desc_edit_node = use_signal(|| None::<String>);
    let mut drag = use_signal(|| None::<FlowDrag>);
    let mut pointer_pos = use_signal(|| None::<(f64, f64)>);
    let mut view = use_signal(|| (20.0f64, 20.0f64, 0.85f64));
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
    let preview_prompt = build_agent_prompt(&AgentPromptInput {
        trigger: AiTrigger::Flow,
        title: &task_title,
        project: &project_name,
        due: task_due.as_deref(),
        risk: task_risk.as_deref(),
        notes_html: &task_notes,
        instructions: &current.ai_prompt(),
        general_context: &ai_context,
    });
    let (vx, vy, vz) = view();
    let sel_node = selected_node();
    let sel_edge = selected_edge();
    let sel_nodes = selected_nodes();
    let sel_edges = selected_edges();
    let marquee_state = marquee();
    let connecting = connect_from();
    let menu_state = context_menu();
    let palette_state = palette_drag();
    let body_class = if palette_open() {
        "flow-body"
    } else {
        "flow-body palette-collapsed"
    };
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

    let node_description = |id: &str| {
        flow.node(id).map(node_description_html).unwrap_or_default()
    };
    let desc_preview = desc_preview_node().map(|id| (id.clone(), node_description(&id)));
    let desc_edit = desc_edit_node().map(|id| (id.clone(), node_description(&id)));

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
                        button {
                            r#type: "button",
                            class: "flow-topbar-btn",
                            onclick: move |_| prompt_preview_open.set(true),
                            Icon { name: "sparkle", size: 14 }
                            span { {tr("查看 AI 任务描述", "View AI prompt")} }
                        }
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
                                        let cls = format!(
                                            "flow-edge-line {}{}",
                                            if is_loop { " loop" } else if from_decision { " branch" } else { "" },
                                            if is_sel { " sel" } else { "" }
                                        );
                                        let marker = if is_loop || !from_decision { "ft-arrow" }
                                            else { "ft-arrow-branch" };
                                        let branch_label = flow
                                            .node(&edge.from)
                                            .filter(|n| n.node_type == FlowNodeType::Decision)
                                            .and_then(|n| n.branches.iter().find(|b| b.id == edge.port))
                                            .map(|b| b.title().trim().to_string())
                                            .filter(|text| !text.is_empty());
                                        let label = branch_label.unwrap_or_default();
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
                                                    ondoubleclick: move |event| {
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
                                    let is_link_target = connect_target_id.as_deref() == Some(node.id.as_str())
                                        || endpoint_target_id.as_deref() == Some(node.id.as_str());
                                    let is_dragging = drag().is_some_and(|d| match d {
                                        FlowDrag::Move { ids, .. } => ids.iter().any(|(id, _)| id == &node.id),
                                        FlowDrag::Resize { id, .. } => id == node.id,
                                        _ => false,
                                    });
                                    let cls = format!(
                                        "flow-node {}{}{}{}",
                                        node.node_type.as_str(),
                                        if is_sel { " sel" } else { "" },
                                        if is_link_target { " link-target" } else { "" },
                                        if is_dragging { " dragging" } else { "" },
                                    );
                                    let style = format!("left:{}px;top:{}px;width:{}px;height:{}px;", node.x, node.y, w, h);
                                    let nid = node.id.clone();
                                    let nid_main = nid.clone();
                                    let nid_up = nid.clone();
                                    let nid_out = nid.clone();
                                    let nid_ctx = nid.clone();
                                    let nid_dbl = nid.clone();
                                    let show_out = node.node_type != FlowNodeType::End;
                                    let branches = node.branches.clone();
                                    let is_decision = node.node_type == FlowNodeType::Decision;
                                    let desc_html = node_description_html(node);
                                    let empty_label = match node.node_type {
                                        FlowNodeType::Start | FlowNodeType::End => t(node_type_label(node.node_type)).to_string(),
                                        _ => t("flow.desc.empty").to_string(),
                                    };
                                    let desc_hint = t("flow.desc.hint").to_string();
                                    rsx! {
                                        div {
                                            key: "{nid}",
                                            class: "{cls}",
                                            style: "{style}",
                                            title: "{desc_hint}",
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
                                            ondoubleclick: move |event| {
                                                event.stop_propagation();
                                                event.prevent_default();
                                                drag.set(None);
                                                desc_preview_node.set(Some(nid_dbl.clone()));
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
                                            div { class: "flow-node-content flow-node-desc",
                                                if desc_html.is_empty() {
                                                    span { class: "flow-node-desc-empty", "{empty_label}" }
                                                } else {
                                                    div {
                                                        class: "flow-node-desc-preview notes-rich",
                                                        dangerous_inner_html: "{desc_html}",
                                                        onwheel: move |event| event.stop_propagation(),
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
                                                                    title: "{branch.title()}",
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
                                            } else if show_out
                                                && !flow
                                                    .edges
                                                    .iter()
                                                    .any(|e| e.from == node.id && e.port == "out")
                                            {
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

                }

                if let Some(menu) = menu_state.clone() {
                    match menu.target.clone() {
                        FlowContextTarget::Edge(edge_id) => {
                            let flow_now = draft().flow;
                            let edge = flow_now.edges.iter().find(|e| e.id == edge_id);
                            let shape = edge.map(|e| e.shape.as_str()).unwrap_or("");
                            let has_bends = edge.is_some_and(|e| e.auto_routed || !e.bends.is_empty());
                            let straight_active = if shape == "straight" { " active" } else { "" };
                            let curved_active = if shape != "straight" { " active" } else { "" };
                            let straight_id = edge_id.clone();
                            let curved_id = edge_id.clone();
                            let clear_id = edge_id.clone();
                            let straight_label = t("flow.menu.straight").to_string();
                            let straight_title = t("flow.menu.straight_title").to_string();
                            let curved_label = t("flow.menu.curved").to_string();
                            let curved_title = t("flow.menu.curved_title").to_string();
                            let clear_label = t("flow.menu.clear_bends").to_string();
                            let delete_label = t("flow.menu.delete_edge").to_string();
                            rsx! {
                                div {
                                    class: "flow-context-menu",
                                    style: "left:{menu.x}px;top:{menu.y}px;",
                                    onpointerdown: move |event| event.stop_propagation(),
                                    oncontextmenu: move |event| {
                                        event.stop_propagation();
                                        event.prevent_default();
                                    },
                                    button {
                                        r#type: "button",
                                        class: "flow-context-item{straight_active}",
                                        title: "{straight_title}",
                                        onclick: move |_| {
                                            set_flow_edge_shape(todo_id, draft, &straight_id, "straight", on_save);
                                            context_menu.set(None);
                                        },
                                        Icon { name: "edge-straight", size: 14 }
                                        span { "{straight_label}" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "flow-context-item{curved_active}",
                                        title: "{curved_title}",
                                        onclick: move |_| {
                                            set_flow_edge_shape(todo_id, draft, &curved_id, "curved", on_save);
                                            context_menu.set(None);
                                        },
                                        Icon { name: "edge-curved", size: 14 }
                                        span { "{curved_label}" }
                                    }
                                    if has_bends {
                                        button {
                                            r#type: "button",
                                            class: "flow-context-item",
                                            onclick: move |_| {
                                                clear_flow_edge_bends(todo_id, draft, &clear_id, on_save);
                                                context_menu.set(None);
                                            },
                                            Icon { name: "minus", size: 14 }
                                            span { "{clear_label}" }
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "flow-context-item danger",
                                        onclick: move |_| {
                                            context_menu.set(None);
                                            delete_selected_now(todo_id, draft, selected_node, selected_edge, selected_nodes, selected_edges, on_save);
                                        },
                                        Icon { name: "trash", size: 14 }
                                        span { "{delete_label}" }
                                    }
                                }
                            }
                        }
                        _ => {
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
                            rsx! {
                                div {
                                    class: "flow-context-menu",
                                    style: "left:{menu.x}px;top:{menu.y}px;",
                                    onpointerdown: move |event| event.stop_propagation(),
                                    oncontextmenu: move |event| {
                                        event.stop_propagation();
                                        event.prevent_default();
                                    },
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
            }
            if let Some((kind, px, py)) = palette_state {
                div { class: "flow-palette-ghost", style: "left:{px}px;top:{py}px;",
                    {palette_ghost_preview(kind)}
                }
            }
            if prompt_preview_open() {
                div { class: "flow-prompt-overlay", role: "dialog", aria_label: tr("AI 任务描述", "AI prompt"),
                    div { class: "modal-backdrop", onclick: move |_| prompt_preview_open.set(false) }
                    div { class: "modal-card notes-viewer-card flow-prompt-card",
                        div { class: "modal-head",
                            div {
                                div { class: "modal-eyebrow", "AI PROMPT" }
                                h2 { class: "modal-title", {tr("AI 任务描述", "AI prompt")} }
                            }
                            button {
                                class: "icon-btn modal-close",
                                title: tr("关闭", "Close"),
                                aria_label: tr("关闭", "Close"),
                                onclick: move |_| prompt_preview_open.set(false),
                                Icon { name: "close", size: 18 }
                            }
                        }
                        div { class: "flow-prompt-body",
                            pre { class: "flow-prompt-text", "{preview_prompt}" }
                        }
                        div { class: "rich-footer",
                            span { class: "rich-count-wrap", {tr("实时根据当前流程生成", "Generated live from the current flow")} }
                            div { class: "rich-footer-actions",
                                button {
                                    r#type: "button",
                                    class: "btn-secondary",
                                    onclick: move |_| {
                                        let literal = serde_json::to_string(&preview_prompt).unwrap_or_default();
                                        let _ = document::eval(&format!(
                                            "navigator.clipboard?.writeText({literal});"
                                        ));
                                    },
                                    {tr("复制", "Copy")}
                                }
                                button {
                                    r#type: "button",
                                    class: "btn-primary",
                                    onclick: move |_| prompt_preview_open.set(false),
                                    {tr("关闭", "Close")}
                                }
                            }
                        }
                    }
                }
            }
            if let Some((id, html)) = desc_preview {
                NotesViewerModal {
                    eyebrow: "DESCRIPTION".to_string(),
                    title: t("flow.desc.title").to_string(),
                    html,
                    edit_label: t("flow.desc.edit").to_string(),
                    on_close: move |_| desc_preview_node.set(None),
                    on_edit: move |_| {
                        desc_preview_node.set(None);
                        desc_edit_node.set(Some(id.clone()));
                    },
                }
            }
            if let Some((id, initial)) = desc_edit {
                RichTextEditorModal {
                    initial,
                    on_done: move |html: String| {
                        apply_mutation(todo_id, draft, &id, on_save, move |rec, nid| {
                            if let Some(node) = rec.flow.node_mut(nid) {
                                node.description = crate::richtext::sanitize(&html);
                                node.name.clear();
                            }
                        });
                        desc_edit_node.set(None);
                    },
                    on_cancel: move |_| desc_edit_node.set(None),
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
            FlowBranch { id: "b1".into(), name: "yes".into(), description: String::new() },
            FlowBranch { id: "b2".into(), name: "no".into(), description: String::new() },
        ];
        flow.nodes.push(decision);
        flow.nodes.push(FlowNode::new("s2", FlowNodeType::Step, "second", 740.0, 120.0));
        flow.nodes.push(FlowNode::new("s3", FlowNodeType::Step, "third", 740.0, 360.0));
        flow.edges.retain(|e| e.id != "e2");
        flow.edges.extend([
            FlowEdge { id: "e2".into(), from: "s1".into(), port: "out".into(), to: "d1".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
            FlowEdge { id: "e3".into(), from: "d1".into(), port: "b1".into(), to: "s2".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
            FlowEdge { id: "e4".into(), from: "d1".into(), port: "b2".into(), to: "s3".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
            FlowEdge { id: "e5".into(), from: "s3".into(), port: "out".into(), to: "s1".into(), label: "retry".into(), loop_edge: true, bends: Vec::new(), auto_routed: false, shape: String::new() },
            FlowEdge { id: "e6".into(), from: "s2".into(), port: "out".into(), to: "end".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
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
            FlowEdge { id: "e".into(), from: "a".into(), port: "out".into(), to: "c".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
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
            FlowBranch { id: "b1".into(), name: "yes".into(), description: String::new() },
            FlowBranch { id: "b2".into(), name: "no".into(), description: String::new() },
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
            shape: String::new(),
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

    #[test]
    fn edge_shape_switches_between_straight_and_curved() {
        let mut flow = TaskFlow { nodes: vec![
            FlowNode::new("a", FlowNodeType::Step, "a", 40.0, 120.0),
            FlowNode::new("b", FlowNodeType::Step, "b", 340.0, 280.0),
        ], edges: vec![
            FlowEdge { id: "e".into(), from: "a".into(), port: "out".into(), to: "b".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
        ] };
        let (curved, _) = edge_geometry(&flow, &flow.edges[0]);
        assert!(curved.contains('C'), "default edge should be curved: {curved}");
        flow.edges[0].shape = "straight".into();
        let (straight, _) = edge_geometry(&flow, &flow.edges[0]);
        assert!(straight.contains('L') && !straight.contains('C'), "straight edge: {straight}");
        flow.edges[0].bends = vec![(240.0, 120.0)];
        let (bent_straight, _) = edge_geometry(&flow, &flow.edges[0]);
        assert!(bent_straight.matches(" L ").count() >= 2, "bent straight edge: {bent_straight}");
        flow.edges[0].shape = "curved".into();
        let (bent_curved, _) = edge_geometry(&flow, &flow.edges[0]);
        assert!(bent_curved.contains('C'), "bent curved edge: {bent_curved}");
    }
}
