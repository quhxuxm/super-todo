//! Per-task AI execution flows.
//!
//! Each task can own multiple `TaskFlowRecord` entries, each with its own
//! execution mode (plain description or a directed flowchart), prompt source
//! and schedule trigger. A `TaskFlow` is a directed graph of step and decision
//! nodes with named branch descriptions; backward edges model loops and are
//! fully supported (unlike task-level dependencies, which must stay acyclic).
//! Task progress is entered manually and is no longer derived from steps.

use serde::{Deserialize, Serialize};

pub const FLOW_DESCRIPTION_MAX_CHARS: usize = 200;
pub const FLOW_NAME_MAX_CHARS: usize = 80;
pub const FLOW_TEXT_MAX_CHARS: usize = 4000;
pub const FLOW_MAX_NODES: usize = 80;
pub const FLOW_MAX_EDGES: usize = 160;
pub const FLOW_MAX_BRANCHES: usize = 8;
pub const FLOW_COORD_MIN: f32 = -10000.0;
pub const FLOW_COORD_MAX: f32 = 10000.0;
pub const FLOW_TRIGGER_INTERVAL_MIN_MINUTES: u32 = 1;
pub const FLOW_TRIGGER_INTERVAL_MAX_MINUTES: u32 = 7 * 24 * 60;
/// Legacy names kept for callers that share the scheduling limits.
pub const AI_REPEAT_INTERVAL_MIN_MINUTES: u32 = FLOW_TRIGGER_INTERVAL_MIN_MINUTES;
pub const AI_REPEAT_INTERVAL_MAX_MINUTES: u32 = FLOW_TRIGGER_INTERVAL_MAX_MINUTES;

/// How a task describes what its AI execution should do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum FlowMode {
    /// A plain text description of the task.
    #[default]
    Description,
    /// An advanced flowchart that AI follows step by step.
    Flow,
}

impl FlowMode {
    pub const ALL: [Self; 2] = [Self::Description, Self::Flow];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Description => "description",
            Self::Flow => "flow",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "description" => Some(Self::Description),
            "flow" => Some(Self::Flow),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum FlowNodeType {
    #[default]
    Step,
    Start,
    Decision,
    End,
}

impl FlowNodeType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Step => "step",
            Self::Start => "start",
            Self::Decision => "decision",
            Self::End => "end",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "step" => Some(Self::Step),
            "start" => Some(Self::Start),
            "decision" => Some(Self::Decision),
            "end" => Some(Self::End),
            _ => None,
        }
    }
}

/// One named branch leaving a decision diamond.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FlowBranch {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub description: String,
}

impl FlowBranch {
    pub fn title(&self) -> &str {
        let name = self.name.trim();
        if !name.is_empty() {
            name
        } else {
            self.description.trim()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FlowNode {
    pub id: String,
    #[serde(rename = "type")]
    pub node_type: FlowNodeType,
    #[serde(default)]
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub w: Option<f32>,
    #[serde(default)]
    pub h: Option<f32>,
    #[serde(default)]
    pub branches: Vec<FlowBranch>,
}

impl FlowNode {
    pub fn new(id: impl Into<String>, node_type: FlowNodeType, description: impl Into<String>, x: f32, y: f32) -> Self {
        let detail = match node_type {
            FlowNodeType::Start | FlowNodeType::End => String::new(),
            _ => description.into(),
        };
        Self {
            id: id.into(),
            node_type,
            name: String::new(),
            description: detail,
            done: false,
            x,
            y,
            w: None,
            h: None,
            branches: Vec::new(),
        }
    }

    pub fn title(&self) -> &str {
        let name = self.name.trim();
        if !name.is_empty() {
            name
        } else {
            self.description.trim()
        }
    }

    /// Plain-text description for AI prompts (rich HTML becomes readable text).
    pub fn plain_description(&self) -> String {
        strip_html_plain(&self.description)
    }

    /// Plain-text display title for AI prompts (first line of the description
    /// once legacy `name` has been merged into `description`).
    pub fn plain_title(&self) -> String {
        let name = self.name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
        self.plain_description()
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_string()
    }

    /// Plain-text detail for AI prompts, avoiding repeating the title line.
    pub fn plain_detail(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.plain_description();
        }
        let plain = self.plain_description();
        let mut skipped_title = false;
        plain
            .lines()
            .filter(|line| {
                if !skipped_title && !line.trim().is_empty() {
                    skipped_title = true;
                    false
                } else {
                    true
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Effective width/height used both for rendering and port placement.
    pub fn size(&self) -> (f32, f32) {
        let (bw, bh) = match self.node_type {
            FlowNodeType::Start | FlowNodeType::End => (152.0, 56.0),
            FlowNodeType::Decision => (
                176.0,
                136.0 + self.branches.len().saturating_sub(2) as f32 * 34.0,
            ),
            FlowNodeType::Step => (196.0, 74.0),
        };
        (self.w.unwrap_or(bw).clamp(min_width(self.node_type), 520.0),
         self.h.unwrap_or(bh).clamp(min_height(self.node_type), 420.0))
    }

    /// Port position on the shape border in canvas coordinates.
    pub fn port_point(&self, port: &str) -> (f32, f32) {
        let (w, h) = self.size();
        if port == "in" {
            return match self.node_type {
                FlowNodeType::Decision => (self.x + 4.0 / 176.0 * w, self.y + h / 2.0),
                _ => (self.x, self.y + h / 2.0),
            };
        }
        if self.node_type == FlowNodeType::Decision {
            let idx = self.branches.iter().position(|b| b.id == port).unwrap_or(0);
            let t = (idx as f32 + 0.5) / self.branches.len().max(1) as f32;
            let (px, py) = if t <= 0.5 {
                let u = t * 2.0;
                (88.0 + 84.0 * u, 4.0 + 64.0 * u)
            } else {
                let u = (t - 0.5) * 2.0;
                (172.0 - 84.0 * u, 68.0 + 64.0 * u)
            };
            return (self.x + px / 176.0 * w, self.y + py / 136.0 * h);
        }
        (self.x + w, self.y + h / 2.0)
    }
}

fn min_width(kind: FlowNodeType) -> f32 {
    match kind {
        FlowNodeType::Decision => 140.0,
        FlowNodeType::Start | FlowNodeType::End => 110.0,
        FlowNodeType::Step => 140.0,
    }
}

fn min_height(kind: FlowNodeType) -> f32 {
    match kind {
        FlowNodeType::Decision => 110.0,
        FlowNodeType::Start | FlowNodeType::End => 44.0,
        FlowNodeType::Step => 60.0,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FlowEdge {
    pub id: String,
    pub from: String,
    pub port: String,
    pub to: String,
    #[serde(default)]
    pub label: String,
    #[serde(default, rename = "loop")]
    pub loop_edge: bool,
    /// Bend points (flow world coordinates) for this connector. When
    /// `auto_routed` is set these are the automatically routed points.
    #[serde(default)]
    pub bends: Vec<(f32, f32)>,
    /// True when `bends` holds an automatically routed path computed by layout.
    #[serde(default)]
    pub auto_routed: bool,
    /// `straight` or `curved` connector line style; empty uses `curved`.
    #[serde(default)]
    pub shape: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TaskFlow {
    #[serde(default)]
    pub nodes: Vec<FlowNode>,
    #[serde(default)]
    pub edges: Vec<FlowEdge>,
}

impl TaskFlow {
    pub fn node(&self, id: &str) -> Option<&FlowNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn node_mut(&mut self, id: &str) -> Option<&mut FlowNode> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    pub fn step_nodes(&self) -> impl Iterator<Item = &FlowNode> {
        self.nodes.iter().filter(|node| node.node_type == FlowNodeType::Step)
    }

    /// Whether `edge` is a loop (back edge). Only the explicit `loop_edge` flag
    /// and the directed graph order decide this; node coordinates never do, so
    /// moving or re-laying-out nodes cannot change how the flow reads.
    pub fn is_loop(&self, edge: &FlowEdge) -> bool {
        if edge.loop_edge {
            return true;
        }
        if edge.from == edge.to {
            return true;
        }
        if self.node(&edge.from).is_none() || self.node(&edge.to).is_none() {
            return false;
        }
        let mut done = std::collections::HashSet::new();
        let mut on_stack = std::collections::HashSet::new();
        if let Some(start) = self
            .nodes
            .iter()
            .find(|node| node.node_type == FlowNodeType::Start)
            .map(|node| node.id.as_str())
        {
            if let Some(result) = self.classify_edge(start, edge, &mut on_stack, &mut done) {
                return result;
            }
        }
        for node in &self.nodes {
            if done.contains(node.id.as_str()) {
                continue;
            }
            if let Some(result) = self.classify_edge(&node.id, edge, &mut on_stack, &mut done) {
                return result;
            }
        }
        false
    }

    /// DFS helper: finds `target` while walking the flow from `id` and reports
    /// whether its destination is an ancestor on the current path (a loop).
    fn classify_edge<'a>(
        &'a self,
        id: &'a str,
        target: &FlowEdge,
        on_stack: &mut std::collections::HashSet<&'a str>,
        done: &mut std::collections::HashSet<&'a str>,
    ) -> Option<bool> {
        on_stack.insert(id);
        for candidate in self.edges.iter().filter(|edge| edge.from == id) {
            if candidate.id == target.id {
                let is_loop = on_stack.contains(candidate.to.as_str());
                on_stack.remove(id);
                return Some(is_loop);
            }
            let to = candidate.to.as_str();
            if done.contains(to) || on_stack.contains(to) || self.node(to).is_none() {
                continue;
            }
            if let Some(result) = self.classify_edge(to, target, on_stack, done) {
                on_stack.remove(id);
                return Some(result);
            }
        }
        on_stack.remove(id);
        done.insert(id);
        None
    }

    /// First forward (non-loop) edge leaving `from` through `port`.
    pub fn main_edge(&self, from: &str, port: &str) -> Option<&FlowEdge> {
        self.edges
            .iter()
            .find(|edge| edge.from == from && edge.port == port && !self.is_loop(edge))
    }
}

/// Repeating schedule of a flow trigger. When absent the trigger fires once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FlowRepeat {
    pub interval_minutes: u32,
    /// Inclusive local end time; `None` keeps repeating indefinitely.
    #[serde(default)]
    pub end_at: Option<String>,
}

/// Trigger stored on the task flow. Reaching the start time (or a repeat slot)
/// starts one flow run instance instead of running a task-level prompt.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FlowTrigger {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub start_at: Option<String>,
    #[serde(default)]
    pub repeat: Option<FlowRepeat>,
    /// Base minute used for repeat slots after the repeat interval is edited.
    /// `None` aligns repeat slots to `start_at` (used by flows created before
    /// interval re-anchoring and after `start_at` is edited).
    #[serde(default)]
    pub repeat_anchor: Option<String>,
}

/// Validates and normalizes a flow trigger.
pub fn clean_flow_trigger(trigger: &FlowTrigger) -> Result<FlowTrigger, String> {
    let start_at = match trigger.start_at.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(value) => {
            let normalized = crate::normalize_datetime_value(value)
                .ok_or_else(|| crate::t("error.datetime.format").to_string())?;
            Some(normalized)
        }
        None => None,
    };
    if trigger.enabled && start_at.is_none() {
        return Err(crate::t("error.flow.trigger_start_required").to_string());
    }
    let repeat = match &trigger.repeat {
        Some(repeat) => {
            if !(FLOW_TRIGGER_INTERVAL_MIN_MINUTES..=FLOW_TRIGGER_INTERVAL_MAX_MINUTES)
                .contains(&repeat.interval_minutes)
            {
                return Err(crate::t_args(
                    "error.flow.trigger_interval_invalid",
                    &[
                        FLOW_TRIGGER_INTERVAL_MIN_MINUTES.to_string(),
                        FLOW_TRIGGER_INTERVAL_MAX_MINUTES.to_string(),
                    ],
                ));
            }
            let end_at = match repeat.end_at.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                Some(value) => Some(
                    crate::normalize_datetime_value(value)
                        .ok_or_else(|| crate::t("error.datetime.format").to_string())?,
                ),
                None => None,
            };
            if let (Some(start), Some(end)) = (start_at.as_deref(), end_at.as_deref()) {
                if end < start {
                    return Err(crate::t("error.flow.trigger_range_invalid").to_string());
                }
            }
            Some(FlowRepeat {
                interval_minutes: repeat.interval_minutes,
                end_at,
            })
        }
        None => None,
    };
    let repeat_anchor = if repeat.is_some() {
        match trigger.repeat_anchor.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            Some(value) => Some(
                crate::normalize_datetime_value(value)
                    .ok_or_else(|| crate::t("error.datetime.format").to_string())?,
            ),
            None => None,
        }
    } else {
        None
    };
    Ok(FlowTrigger {
        enabled: trigger.enabled,
        start_at,
        repeat,
        repeat_anchor,
    })
}

/// Persisted AI execution flow for one task. A task can have several
/// executions, each with its own prompt source and trigger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TaskFlowRecord {
    #[serde(default)]
    pub id: i64,
    pub todo_id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub flow_mode: FlowMode,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub flow: TaskFlow,
    #[serde(default)]
    pub trigger: FlowTrigger,
    #[serde(default)]
    pub updated_at: i64,
}

impl TaskFlowRecord {
    pub fn new(todo_id: i64, now: i64) -> Self {
        Self::with_id(0, todo_id, now)
    }

    pub fn with_id(id: i64, todo_id: i64, now: i64) -> Self {
        Self {
            id,
            todo_id,
            name: String::new(),
            flow_mode: FlowMode::Description,
            description: String::new(),
            flow: TaskFlow::default(),
            trigger: FlowTrigger::default(),
            updated_at: now,
        }
    }

    /// Total number of step nodes in this execution's flowchart.
    pub fn step_count(&self) -> usize {
        self.flow.step_nodes().count()
    }

    /// The prompt AI receives for this task flow: the plain description in
    /// description mode, or a textual rendering of the flowchart in flow mode.
    pub fn ai_prompt(&self) -> String {
        match self.flow_mode {
            FlowMode::Description => self.description.trim().to_string(),
            FlowMode::Flow => describe_flow(&self.flow),
        }
    }
}

/// IPC payload for saving one task AI execution flow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TaskFlowInput {
    /// Existing execution id, or 0 to update the task's first execution
    /// (creating one when the task has none). Positive ids not present yet are
    /// inserted with that id, which lets the UI create executions offline.
    #[serde(default)]
    pub id: i64,
    pub todo_id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub flow_mode: FlowMode,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub flow: TaskFlow,
    #[serde(default)]
    pub trigger: FlowTrigger,
}

/// Finds the most recent trigger slot that is due at `now_local` (inclusive).
pub fn latest_due_flow_slot(trigger: &FlowTrigger, now_local: &str) -> Option<String> {
    if !trigger.enabled {
        return None;
    }
    let start = trigger.start_at.as_deref().and_then(crate::local_minute_value)?;
    let now = crate::local_minute_value(now_local)?;
    match &trigger.repeat {
        None => (now >= start).then(|| crate::format_local_minute_value(start)),
        Some(repeat) => {
            let interval = i64::from(repeat.interval_minutes.max(1));
            let end = match repeat.end_at.as_deref().and_then(crate::local_minute_value) {
                Some(end) => Some(end.max(start)),
                None => None,
            };
            // After the interval changes, slots are anchored to the edit time
            // and start one full interval later; no catch-up run is invented
            // for slots that never existed under the previous interval.
            let (base, first_slot_offset) =
                match trigger.repeat_anchor.as_deref().and_then(crate::local_minute_value) {
                    Some(anchor) => (anchor, interval),
                    None => (start, 0),
                };
            let effective_now = end.map(|end| now.min(end)).unwrap_or(now);
            if effective_now < base + first_slot_offset {
                return None;
            }
            let slot = base + ((effective_now - base) / interval) * interval;
            Some(crate::format_local_minute_value(slot))
        }
    }
}

/// Finds the next trigger slot strictly after `now_local` (inclusive end).
/// Returns `None` when the trigger is disabled, already past a one-time slot,
/// or after the repeat window ends.
pub fn next_flow_trigger_slot(trigger: &FlowTrigger, now_local: &str) -> Option<String> {
    if !trigger.enabled {
        return None;
    }
    let start = trigger.start_at.as_deref().and_then(crate::local_minute_value)?;
    let now = crate::local_minute_value(now_local)?;
    match &trigger.repeat {
        None => (now < start).then(|| crate::format_local_minute_value(start)),
        Some(repeat) => {
            let interval = i64::from(repeat.interval_minutes.max(1));
            let end = match repeat.end_at.as_deref().and_then(crate::local_minute_value) {
                Some(end) => Some(end),
                None => None,
            };
            let (base, min_slot) =
                match trigger.repeat_anchor.as_deref().and_then(crate::local_minute_value) {
                    Some(anchor) => (anchor, anchor + interval),
                    None => (start, start),
                };
            if end.is_some_and(|end| end < min_slot) {
                return None;
            }
            let slot = if now < base {
                min_slot
            } else {
                (base + ((now - base) / interval + 1) * interval).max(min_slot)
            };
            if end.is_some_and(|end| slot > end) {
                return None;
            }
            Some(crate::format_local_minute_value(slot))
        }
    }
}

/// A flow trigger slot that has arrived and has no AI run yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueFlowTrigger {
    pub todo_id: i64,
    pub flow_id: i64,
    pub scheduled_for: String,
    pub prompt: String,
}

/// Flow trigger slots that should start an AI run on this scheduler tick.
/// Only the latest missed slot is caught up after sleep; completed tasks,
/// empty flows and already-recorded slots are ignored.
pub fn due_flow_triggers(snapshot: &crate::AppSnapshot, now_local: &str) -> Vec<DueFlowTrigger> {
    let mut due = Vec::new();
    for record in &snapshot.flows {
        let Some(todo) = snapshot.todos.iter().find(|todo| todo.id == record.todo_id) else {
            continue;
        };
        if todo.completed {
            continue;
        }
        let prompt = record.ai_prompt();
        if prompt.is_empty() {
            continue;
        }
        let Some(slot) = latest_due_flow_slot(&record.trigger, now_local) else {
            continue;
        };
        let exists = snapshot.ai_runs.iter().any(|run| {
            run.todo_id == todo.id
                && run.trigger == crate::AiTrigger::Flow
                && run.source == crate::AiRunSource::Trigger
                && run.scheduled_for.as_deref() == Some(slot.as_str())
                && run.flow_id == Some(record.id)
        });
        if exists {
            continue;
        }
        due.push(DueFlowTrigger {
            todo_id: todo.id,
            flow_id: record.id,
            scheduled_for: slot,
            prompt,
        });
    }
    due.sort_by(|a, b| {
        a.scheduled_for
            .cmp(&b.scheduled_for)
            .then(a.todo_id.cmp(&b.todo_id))
            .then(a.flow_id.cmp(&b.flow_id))
    });
    due
}

/// A loop edge shown beneath a step in the step list.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowLoopNote {
    pub edge_id: String,
    pub label: String,
    pub target_description: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowOutlineBranch {
    pub branch: FlowBranch,
    pub children: Vec<FlowOutlineItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FlowOutlineItem {
    Step {
        node: FlowNode,
        number: usize,
        loops: Vec<FlowLoopNote>,
    },
    Decision {
        node: FlowNode,
        branches: Vec<FlowOutlineBranch>,
    },
    End {
        node: FlowNode,
    },
    Start {
        node: FlowNode,
    },
}

/// Flattens the flow graph into the ordered outline rendered in the step list.
/// Traversal follows the directed edges (not node positions). A shared node
/// reached by several branches is expanded under every branch; only cycles are
/// cut, so traversal always terminates.
pub fn build_outline(flow: &TaskFlow) -> Vec<FlowOutlineItem> {
    use std::collections::{HashMap, HashSet};
    let mut seen = HashSet::new();
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut root = Vec::new();
    let mut number = 0usize;

    fn number_for(
        id: &str,
        numbers: &mut HashMap<String, usize>,
        number: &mut usize,
    ) -> usize {
        *numbers.entry(id.to_string()).or_insert_with(|| {
            *number += 1;
            *number
        })
    }

    fn walk(
        flow: &TaskFlow,
        id: &str,
        container: &mut Vec<FlowOutlineItem>,
        path: &mut HashSet<String>,
        seen: &mut HashSet<String>,
        numbers: &mut HashMap<String, usize>,
        number: &mut usize,
    ) {
        let Some(node) = flow.node(id) else { return };
        if !path.insert(node.id.clone()) {
            return;
        }
        seen.insert(node.id.clone());
        match node.node_type {
            FlowNodeType::Start => {
                container.push(FlowOutlineItem::Start { node: node.clone() });
                if let Some(edge) = flow.main_edge(&node.id, "out") {
                    walk(flow, &edge.to, container, path, seen, numbers, number);
                }
            }
            FlowNodeType::End => {
                container.push(FlowOutlineItem::End { node: node.clone() });
            }
            FlowNodeType::Decision => {
                let branches = node
                    .branches
                    .iter()
                    .map(|branch| {
                        let mut children = Vec::new();
                        if let Some(edge) = flow.main_edge(&node.id, &branch.id) {
                            walk(flow, &edge.to, &mut children, path, seen, numbers, number);
                        }
                        FlowOutlineBranch { branch: branch.clone(), children }
                    })
                    .collect();
                container.push(FlowOutlineItem::Decision { node: node.clone(), branches });
            }
            FlowNodeType::Step => {
                let loops = flow
                    .edges
                    .iter()
                    .filter(|edge| edge.from == node.id && flow.is_loop(edge))
                    .filter_map(|edge| {
                        flow.node(&edge.to).map(|target| FlowLoopNote {
                            edge_id: edge.id.clone(),
                            label: edge.label.clone(),
                            target_description: target.title().to_string(),
                        })
                    })
                    .collect();
                let step_number = number_for(&node.id, numbers, number);
                container.push(FlowOutlineItem::Step {
                    node: node.clone(),
                    number: step_number,
                    loops,
                });
                if let Some(edge) = flow.main_edge(&node.id, "out") {
                    walk(flow, &edge.to, container, path, seen, numbers, number);
                }
            }
        }
        path.remove(&node.id);
    }

    if let Some(start) = flow.nodes.iter().find(|node| node.node_type == FlowNodeType::Start) {
        walk(
            flow,
            &start.id,
            &mut root,
            &mut HashSet::new(),
            &mut seen,
            &mut numbers,
            &mut number,
        );
    }
    // Include nodes that are not yet connected to the start (e.g. freshly added).
    for node in &flow.nodes {
        if seen.contains(&node.id) || matches!(node.node_type, FlowNodeType::Start | FlowNodeType::End) {
            continue;
        }
        if node.node_type == FlowNodeType::Decision {
            root.push(FlowOutlineItem::Decision {
                node: node.clone(),
                branches: node.branches.iter().map(|branch| FlowOutlineBranch {
                    branch: branch.clone(),
                    children: Vec::new(),
                }).collect(),
            });
            seen.insert(node.id.clone());
        } else {
            let step_number = number_for(&node.id, &mut numbers, &mut number);
            root.push(FlowOutlineItem::Step { node: node.clone(), number: step_number, loops: Vec::new() });
            seen.insert(node.id.clone());
        }
    }
    root
}

/// Renders a flowchart as a textual step/branch outline that is given to AI.
pub fn describe_flow(flow: &TaskFlow) -> String {
    fn render(items: &[FlowOutlineItem], depth: usize, lines: &mut Vec<String>) {
        let indent = "  ".repeat(depth);
        for item in items {
            match item {
                FlowOutlineItem::Step { node, number, loops } => {
                    lines.push(format!(
                        "{indent}{}",
                        crate::t_args(
                            "flow.prompt.step",
                            &[number.to_string(), node.plain_title()],
                        )
                    ));
                    let detail = node.plain_detail();
                    if !detail.is_empty() {
                        lines.push(format!("{indent}  {}", crate::t_args("flow.prompt.detail", &[detail.to_string()])));
                    }
                    for note in loops {
                        let label = if note.label.trim().is_empty() {
                            "-".to_string()
                        } else {
                            note.label.trim().to_string()
                        };
                        lines.push(format!(
                            "{indent}  {}",
                            crate::t_args(
                                "flow.prompt.loop",
                                &[label, note.target_description.trim().to_string()],
                            )
                        ));
                    }
                }
                FlowOutlineItem::Start { node } => {
                    let title = if node.plain_title().is_empty() {
                        crate::t("flow.node_type.start").to_string()
                    } else {
                        node.plain_title()
                    };
                    lines.push(format!("{indent}{}", crate::t_args("flow.prompt.start", &[title])));
                }
                FlowOutlineItem::End { node } => {
                    let title = if node.plain_title().is_empty() {
                        crate::t("flow.node_type.end").to_string()
                    } else {
                        node.plain_title()
                    };
                    lines.push(format!("{indent}{}", crate::t_args("flow.prompt.end", &[title])));
                }
                FlowOutlineItem::Decision { node, branches } => {
                    lines.push(format!(
                        "{indent}{}",
                        crate::t_args("flow.prompt.decision", &[node.plain_title()])
                    ));
                    let detail = node.plain_detail();
                    if !detail.is_empty() {
                        lines.push(format!("{indent}  {}", crate::t_args("flow.prompt.detail", &[detail.to_string()])));
                    }
                    for branch in branches {
                        lines.push(format!(
                            "{indent}  - {}",
                            crate::t_args(
                                "flow.prompt.branch",
                                &[branch.branch.title().to_string()],
                            )
                        ));
                        render(&branch.children, depth + 2, lines);
                    }
                }
            }
        }
    }
    let outline = build_outline(flow);
    let mut lines = Vec::new();
    render(&outline, 0, &mut lines);
    lines.join("\n")
}

fn clean_text(value: &str, max: usize) -> String {
    value.trim().chars().take(max).collect()
}

/// Converts rich-text HTML descriptions into readable plain text for prompts.
fn strip_html_plain(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '<' {
            out.push(ch);
            continue;
        }
        let mut tag = String::new();
        for next in chars.by_ref() {
            if next == '>' {
                break;
            }
            tag.push(next);
        }
        let lower = tag.trim().to_ascii_lowercase();
        if lower.starts_with("br") || lower.starts_with("/p") || lower.starts_with("/div")
            || lower.starts_with("/li") || lower.starts_with("/h")
        {
            out.push('\n');
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn clean_id(value: &str, prefix: &str) -> String {
    let cleaned: String = value.trim().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').take(48).collect();
    if cleaned.is_empty() { prefix.to_string() } else { cleaned }
}

/// Validates and sanitizes a flow coming from the UI before persisting it.
pub fn clean_flow(flow: &TaskFlow) -> Result<TaskFlow, String> {
    if flow.nodes.len() > FLOW_MAX_NODES {
        return Err(crate::t("flow.error.too_many_nodes").to_string());
    }
    if flow.edges.len() > FLOW_MAX_EDGES {
        return Err(crate::t("flow.error.too_many_edges").to_string());
    }
    let mut nodes = Vec::with_capacity(flow.nodes.len());
    let mut ids = std::collections::HashSet::new();
    for node in &flow.nodes {
        let id = clean_id(&node.id, "n");
        if !ids.insert(id.clone()) {
            return Err(crate::t("flow.error.duplicate_node").to_string());
        }
        // Elements are defined by a single (rich-text) description. Merge any
        // legacy name into the description once, in order, then clear the name.
        let legacy_name = clean_text(&node.name, FLOW_NAME_MAX_CHARS);
        let detail = node.description.trim();
        let description = match (legacy_name.is_empty(), detail.is_empty()) {
            (false, false) => format!("{legacy_name}\n{detail}"),
            (false, true) => legacy_name,
            (true, false) => detail.to_string(),
            (true, true) => String::new(),
        };
        if crate::notes_char_count(&description) > crate::NOTES_MAX_CHARS {
            return Err(crate::t_args(
                "flow.error.description_too_long",
                &[crate::NOTES_MAX_CHARS.to_string()],
            ));
        }
        let name = String::new();
        let mut clean = FlowNode {
            id,
            node_type: node.node_type,
            name,
            description,
            done: node.done && node.node_type == FlowNodeType::Step,
            x: node.x.clamp(FLOW_COORD_MIN, FLOW_COORD_MAX),
            y: node.y.clamp(FLOW_COORD_MIN, FLOW_COORD_MAX),
            w: node.w.map(|v| v.clamp(min_width(node.node_type), 520.0)),
            h: node.h.map(|v| v.clamp(min_height(node.node_type), 420.0)),
            branches: Vec::new(),
        };
        if clean.node_type == FlowNodeType::Decision {
            let mut branch_ids = std::collections::HashSet::new();
            for branch in &node.branches {
                if clean.branches.len() >= FLOW_MAX_BRANCHES {
                    return Err(crate::t("flow.error.too_many_branches").to_string());
                }
                let bid = clean_id(&branch.id, "b");
                if !branch_ids.insert(bid.clone()) {
                    return Err(crate::t("flow.error.duplicate_branch").to_string());
                }
                let name = clean_text(&branch.name, FLOW_NAME_MAX_CHARS);
                let name = if name.is_empty() {
                    clean_text(&branch.description, FLOW_NAME_MAX_CHARS)
                } else {
                    name
                };
                clean.branches.push(FlowBranch { id: bid, name, description: String::new() });
            }
            if clean.branches.is_empty() {
                clean.branches.push(FlowBranch { id: "b1".into(), name: "default".into(), description: String::new() });
            }
        }
        nodes.push(clean);
    }

    let mut edges = Vec::with_capacity(flow.edges.len());
    let mut edge_ids = std::collections::HashSet::new();
    let lookup = |id: &str| nodes.iter().find(|n| n.id == id);
    for edge in &flow.edges {
        let id = clean_id(&edge.id, "e");
        if !edge_ids.insert(id.clone()) {
            return Err(crate::t("flow.error.duplicate_edge").to_string());
        }
        let Some(from) = lookup(&edge.from) else { continue };
        let Some(_to) = lookup(&edge.to) else { continue };
        if from.node_type == FlowNodeType::End {
            continue;
        }
        let valid_port = match from.node_type {
            FlowNodeType::Decision => from.branches.iter().any(|b| b.id == edge.port),
            _ => edge.port == "out",
        };
        if !valid_port {
            continue;
        }
        edges.push(FlowEdge {
            id,
            from: edge.from.clone(),
            port: edge.port.clone(),
            to: edge.to.clone(),
            // Connector labels are not user-editable: branch conditions live
            // on the decision's branches, so any stored edge label is dropped.
            label: String::new(),
            loop_edge: edge.loop_edge,
            bends: edge
                .bends
                .iter()
                .take(32)
                .map(|&(x, y)| (x.clamp(FLOW_COORD_MIN, FLOW_COORD_MAX), y.clamp(FLOW_COORD_MIN, FLOW_COORD_MAX)))
                .collect(),
            auto_routed: edge.auto_routed,
            shape: if edge.shape == "straight" {
                "straight".to_string()
            } else {
                String::new()
            },
        });
    }
    Ok(TaskFlow { nodes, edges })
}

/// A minimal flow with one step between start and end, used when the first
/// step is added to a task that had no flow yet.
pub fn starter_flow(description: &str, node_id: &str) -> TaskFlow {
    let desc = description.trim().to_string();
    let step_id = if node_id.trim().is_empty() { "s1".to_string() } else { clean_id(node_id, "s1") };
    TaskFlow {
        nodes: vec![
            FlowNode::new("start", FlowNodeType::Start, crate::t("flow.node_type.start"), 40.0, 240.0),
            FlowNode::new(step_id.clone(), FlowNodeType::Step, desc, 260.0, 232.0),
            FlowNode::new("end", FlowNodeType::End, crate::t("flow.node_type.end"), 500.0, 240.0),
        ],
        edges: vec![
            FlowEdge { id: "e1".into(), from: "start".into(), port: "out".into(), to: step_id.clone(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
            FlowEdge { id: "e2".into(), from: step_id, port: "out".into(), to: "end".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> TaskFlow {
        let mut flow = starter_flow("first", "s1");
        flow.nodes.push(FlowNode {
            id: "d1".into(),
            node_type: FlowNodeType::Decision,
            name: "which?".into(),
            description: String::new(),
            done: false,
            x: 500.0,
            y: 232.0,
            w: None,
            h: None,
            branches: vec![
                FlowBranch { id: "b1".into(), name: "yes".into(), description: String::new() },
                FlowBranch { id: "b2".into(), name: "no".into(), description: String::new() },
            ],
        });
        flow.nodes.push(FlowNode::new("s2", FlowNodeType::Step, "second", 740.0, 120.0));
        flow.nodes.push(FlowNode::new("s3", FlowNodeType::Step, "third", 740.0, 360.0));
        flow.edges.retain(|e| e.id != "e2");
        flow.edges.extend([
            FlowEdge { id: "e2".into(), from: "s1".into(), port: "out".into(), to: "d1".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
            FlowEdge { id: "e3".into(), from: "d1".into(), port: "b1".into(), to: "s2".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
            FlowEdge { id: "e4".into(), from: "d1".into(), port: "b2".into(), to: "s3".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
            FlowEdge { id: "e5".into(), from: "s3".into(), port: "out".into(), to: "d1".into(), label: "retry".into(), loop_edge: true, bends: Vec::new(), auto_routed: false, shape: String::new() },
            FlowEdge { id: "e6".into(), from: "s2".into(), port: "out".into(), to: "end".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false, shape: String::new() },
        ]);
        flow
    }

    #[test]
    fn outline_contains_branches_and_loops() {
        let flow = sample();
        let outline = build_outline(&flow);
        assert_eq!(outline.len(), 3);
        assert!(matches!(outline[0], FlowOutlineItem::Start { .. }));
        let FlowOutlineItem::Decision { branches, .. } = &outline[2] else { panic!("expected decision") };
        assert_eq!(branches.len(), 2);
        assert_eq!(branches[0].branch.name, "yes");
        assert!(branches[0].children.iter().any(|item| matches!(item, FlowOutlineItem::End { .. })));
        assert_eq!(branches[1].children.len(), 1);
        let FlowOutlineItem::Step { loops, .. } = &branches[1].children[0] else { panic!("expected step") };
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].label, "retry");
    }

    #[test]
    fn flow_order_ignores_node_positions() {
        let edge = |id: &str, from: &str, to: &str| FlowEdge {
            id: id.into(),
            from: from.into(),
            port: "out".into(),
            to: to.into(),
            label: String::new(),
            loop_edge: false,
            bends: Vec::new(),
            auto_routed: false,
            shape: String::new(),
        };
        // Vertical/leftward placement: every successor sits left of its source.
        let flow = TaskFlow {
            nodes: vec![
                FlowNode::new("start", FlowNodeType::Start, "start", 600.0, 0.0),
                FlowNode::new("s1", FlowNodeType::Step, "first", 400.0, 200.0),
                FlowNode::new("s2", FlowNodeType::Step, "second", 100.0, 400.0),
                FlowNode::new("end", FlowNodeType::End, "end", 80.0, 600.0),
            ],
            edges: vec![
                edge("e1", "start", "s1"),
                edge("e2", "s1", "s2"),
                edge("e3", "s2", "end"),
            ],
        };
        assert!(flow.edges.iter().all(|edge| !flow.is_loop(edge)));
        let text = describe_flow(&flow);
        let first = text.find("first").expect("first step");
        let second = text.find("second").expect("second step");
        assert!(first < second);
    }

    #[test]
    fn loop_edges_are_detected_from_flow_direction() {
        let edge = |id: &str, from: &str, to: &str| FlowEdge {
            id: id.into(),
            from: from.into(),
            port: "out".into(),
            to: to.into(),
            label: "retry".into(),
            loop_edge: false,
            bends: Vec::new(),
            auto_routed: false,
            shape: String::new(),
        };
        let flow = TaskFlow {
            nodes: vec![
                FlowNode::new("start", FlowNodeType::Start, "start", 0.0, 0.0),
                FlowNode::new("s1", FlowNodeType::Step, "first", 200.0, 0.0),
                FlowNode::new("s2", FlowNodeType::Step, "second", 400.0, 0.0),
                FlowNode::new("end", FlowNodeType::End, "end", 600.0, 0.0),
            ],
            edges: vec![
                edge("e1", "start", "s1"),
                edge("e2", "s1", "s2"),
                edge("e3", "s2", "s1"),
                edge("e4", "s2", "end"),
            ],
        };
        assert!(!flow.is_loop(&flow.edges[1]));
        assert!(flow.is_loop(&flow.edges[2]));
        let text = describe_flow(&flow);
        assert!(text.contains("first"));
        assert!(text.contains("second"));
        assert!(text.contains("retry"));
    }

    #[test]
    fn shared_downstream_step_appears_under_every_branch() {
        let edge = |id: &str, from: &str, port: &str, to: &str| FlowEdge {
            id: id.into(),
            from: from.into(),
            port: port.into(),
            to: to.into(),
            label: String::new(),
            loop_edge: false,
            bends: Vec::new(),
            auto_routed: false,
            shape: String::new(),
        };
        let mut decision = FlowNode::new("d1", FlowNodeType::Decision, "compare dates", 0.0, 0.0);
        decision.name = "compare dates".into();
        decision.description.clear();
        decision.branches = vec![
            FlowBranch { id: "b1".into(), name: "<=3天".into(), description: String::new() },
            FlowBranch { id: "b2".into(), name: ">3天".into(), description: String::new() },
        ];
        let flow = TaskFlow {
            nodes: vec![
                FlowNode::new("start", FlowNodeType::Start, "start", 0.0, 0.0),
                decision,
                FlowNode::new("mark", FlowNodeType::Step, "add marker", 200.0, 100.0),
                FlowNode::new("list", FlowNodeType::Step, "list bugs per person", 200.0, 200.0),
                FlowNode::new("end", FlowNodeType::End, "end", 400.0, 200.0),
            ],
            edges: vec![
                edge("e1", "start", "out", "d1"),
                edge("e2", "d1", "b1", "list"),
                edge("e3", "d1", "b2", "mark"),
                edge("e4", "mark", "out", "list"),
                edge("e5", "list", "out", "end"),
            ],
        };
        let outline = build_outline(&flow);
        assert!(matches!(outline[0], FlowOutlineItem::Start { .. }));
        let FlowOutlineItem::Decision { branches, .. } = &outline[1] else {
            panic!("expected decision");
        };
        for branch in branches {
            assert!(
                branch.children.iter().any(|item| matches!(
                    item,
                    FlowOutlineItem::Step { node, .. } if node.id == "list"
                )),
                "branch {} should include shared step",
                branch.branch.name
            );
        }
        let text = describe_flow(&flow);
        assert_eq!(text.matches("list bugs per person").count(), 2);
    }

    #[test]
    fn decision_ports_follow_size() {
        let mut flow = sample();
        let d = flow.node_mut("d1").unwrap();
        let p0 = d.port_point("b1");
        d.w = Some(240.0);
        d.h = Some(200.0);
        let p1 = d.port_point("b1");
        assert!(p1.0 > p0.0);
        assert!((p1.1 - (d.y + 36.0 / 136.0 * 200.0)).abs() < 0.01);
    }

    #[test]
    fn clean_flow_keeps_loops_and_drops_invalid_edges() {
        let mut flow = sample();
        flow.edges.push(FlowEdge {
            id: "bad".into(), from: "d1".into(), port: "missing".into(),
            to: "s1".into(), label: String::new(), loop_edge: true, bends: Vec::new(), auto_routed: false, shape: String::new(),
        });
        let clean = clean_flow(&flow).unwrap();
        assert_eq!(clean.edges.len(), flow.edges.len() - 1);
        assert!(clean.edges.iter().any(|e| e.loop_edge));
    }

    #[test]
    fn flow_trigger_slot_uses_latest_missed_slot_and_stops_at_end() {
        let trigger = FlowTrigger {
            enabled: true,
            start_at: Some("2026-12-28T09:00".into()),
            repeat: Some(FlowRepeat {
                interval_minutes: 60,
                end_at: Some("2026-12-28T11:00".into()),
            }),
            ..Default::default()
        };
        assert_eq!(latest_due_flow_slot(&trigger, "2026-12-28T08:59"), None);
        assert_eq!(
            latest_due_flow_slot(&trigger, "2026-12-28T09:00").as_deref(),
            Some("2026-12-28T09:00")
        );
        // Sleeping past two slots catches up only the latest aligned slot.
        assert_eq!(
            latest_due_flow_slot(&trigger, "2026-12-28T10:30").as_deref(),
            Some("2026-12-28T10:00")
        );
        // After the end time the final slot is still the last due slot.
        assert_eq!(
            latest_due_flow_slot(&trigger, "2026-12-29T12:00").as_deref(),
            Some("2026-12-28T11:00")
        );
        let once = FlowTrigger {
            enabled: true,
            start_at: Some("2026-12-28T09:00".into()),
            repeat: None,
            ..Default::default()
        };
        assert_eq!(
            latest_due_flow_slot(&once, "2026-12-28T12:00").as_deref(),
            Some("2026-12-28T09:00")
        );
        assert_eq!(latest_due_flow_slot(&FlowTrigger::default(), "2026-12-28T12:00"), None);
    }

    #[test]
    fn flow_trigger_json_includes_repeat_anchor() {
        let trigger = FlowTrigger {
            enabled: true,
            start_at: Some("2026-12-29T10:00".into()),
            repeat: None,
            repeat_anchor: None,
        };
        assert_eq!(
            serde_json::to_string(&trigger).unwrap(),
            r#"{"enabled":true,"startAt":"2026-12-29T10:00","repeat":null,"repeatAnchor":null}"#
        );
        let mut anchored = trigger;
        anchored.repeat_anchor = Some("2026-12-29T11:22".into());
        assert!(serde_json::to_string(&anchored)
            .unwrap()
            .contains(r#""repeatAnchor":"2026-12-29T11:22""#));
    }

    #[test]
    fn changing_repeat_interval_reanchors_next_slot_without_catch_up() {
        // The interval was changed at 10:57 from 30 to 15 minutes; the old
        // start time stays at 10:00, but future slots follow the new interval.
        let trigger = FlowTrigger {
            enabled: true,
            start_at: Some("2026-12-29T10:00".into()),
            repeat: Some(FlowRepeat {
                interval_minutes: 15,
                end_at: None,
            }),
            repeat_anchor: Some("2026-12-29T10:57".into()),
        };
        assert_eq!(latest_due_flow_slot(&trigger, "2026-12-29T10:57"), None);
        assert_eq!(
            next_flow_trigger_slot(&trigger, "2026-12-29T10:57").as_deref(),
            Some("2026-12-29T11:12")
        );
        assert_eq!(
            latest_due_flow_slot(&trigger, "2026-12-29T11:20").as_deref(),
            Some("2026-12-29T11:12")
        );
        assert_eq!(
            next_flow_trigger_slot(&trigger, "2026-12-29T11:20").as_deref(),
            Some("2026-12-29T11:27")
        );
    }

    #[test]
    fn ai_prompt_uses_description_or_rendered_flow() {
        let flow = sample();
        let mut record = TaskFlowRecord {
            id: 7,
            todo_id: 1,
            name: String::new(),
            flow_mode: FlowMode::Description,
            description: "  ship the release  ".into(),
            flow: flow.clone(),
            trigger: FlowTrigger::default(),
            updated_at: 0,
        };
        assert_eq!(record.ai_prompt(), "ship the release");
        record.flow_mode = FlowMode::Flow;
        let text = record.ai_prompt();
        assert!(text.contains("first"));
        assert!(text.contains("which?"));
        assert!(text.contains("yes"));
        assert!(text.contains("retry"));
        assert!(!TaskFlowRecord::new(1, 0).ai_prompt().contains("first"));
        assert_eq!(record.step_count(), 3);
    }

    #[test]
    fn clean_flow_merges_legacy_name_and_description_into_description() {
        let mut flow = starter_flow("first", "s1");
        flow.node_mut("start").unwrap().description = crate::t("flow.node_type.start").to_string();
        flow.node_mut("s1").unwrap().name = "first".into();
        flow.node_mut("s1").unwrap().description = "detailed instructions".into();
        let mut decision = FlowNode::new("d1", FlowNodeType::Decision, "", 500.0, 232.0);
        decision.name = "need more?".into();
        decision.description = "<p>extra detail</p>".into();
        decision.branches = vec![FlowBranch { id: "b1".into(), name: String::new(), description: "yes".into() }];
        flow.nodes.push(decision);
        let clean = clean_flow(&flow).unwrap();
        assert_eq!(clean.node("s1").unwrap().name, "");
        assert_eq!(clean.node("s1").unwrap().description, "first\ndetailed instructions");
        assert_eq!(clean.node("start").unwrap().description, crate::t("flow.node_type.start"));
        assert_eq!(clean.node("d1").unwrap().description, "need more?\n<p>extra detail</p>");
        assert_eq!(clean.node("d1").unwrap().branches[0].name, "yes");
        // Re-cleaning an already migrated flow must not duplicate the text.
        let clean_again = clean_flow(&clean).unwrap();
        assert_eq!(clean_again, clean);
        let outline = describe_flow(&clean);
        assert!(outline.contains("first"), "outline: {outline}");
        assert!(outline.contains("detailed instructions"), "outline: {outline}");
        assert!(outline.contains("extra detail"), "outline: {outline}");
        assert!(!outline.contains("<p>"), "outline: {outline}");
    }

    #[test]
    fn describe_flow_includes_name_and_detail() {
        let mut flow = sample();
        flow.node_mut("s1").unwrap().description = "first\ndetailed instructions".into();
        let text = describe_flow(&flow);
        assert!(text.contains("first"));
        assert!(text.contains("detailed instructions"));
    }

    #[test]
    fn clean_flow_counts_node_description_like_task_notes() {
        let mut flow = sample();
        let long = "说".repeat(crate::NOTES_MAX_CHARS);
        flow.node_mut("s1").unwrap().name.clear();
        flow.node_mut("s1").unwrap().description = format!("<p>{long}</p>");
        let clean = clean_flow(&flow).unwrap();
        assert_eq!(crate::notes_char_count(&clean.node("s1").unwrap().description), crate::NOTES_MAX_CHARS);
        assert_eq!(clean.node("s1").unwrap().description.chars().count(), crate::NOTES_MAX_CHARS + 7);

        flow.node_mut("s1").unwrap().description = format!("<p>{}</p>", "说".repeat(crate::NOTES_MAX_CHARS + 1));
        assert!(clean_flow(&flow).is_err());
        flow.node_mut("s1").unwrap().description = format!("<p>{long}</p>");
        flow.node_mut("s1").unwrap().name = "first".into();
        assert!(clean_flow(&flow).is_err());
    }

    #[test]
    fn clean_flow_preserves_edge_shape() {
        let mut flow = sample();
        flow.edges[0].shape = "straight".into();
        flow.edges[0].bends = vec![(120.0, 100.0)];
        let clean = clean_flow(&flow).unwrap();
        assert_eq!(clean.edges[0].shape, "straight");
        assert_eq!(clean.edges[0].bends, vec![(120.0, 100.0)]);
        let clean_again = clean_flow(&clean).unwrap();
        assert_eq!(clean_again, clean);
    }
}

