//! Per-task steps, branch/loop process flows and progress calculation.
//!
//! A task owns one `TaskFlow`: a directed graph of step and decision nodes.
//! Step nodes are the units of work shown in the step list and counted by
//! step-based progress; decision nodes carry named branch descriptions and
//! never affect progress directly. Backward edges model loops and are fully
//! supported (unlike task-level dependencies, which must stay acyclic).

use serde::{Deserialize, Serialize};

pub const FLOW_DESCRIPTION_MAX_CHARS: usize = 200;
pub const STEP_AI_PROMPT_MAX_CHARS: usize = 4000;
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

/// Where a task's progress percentage comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum ProgressMode {
    /// User enters a percentage directly.
    #[default]
    Manual,
    /// Percentage derived from completed step nodes.
    Steps,
}

impl ProgressMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Steps => "steps",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "manual" => Some(Self::Manual),
            "steps" => Some(Self::Steps),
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

/// When a step's AI action runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum StepAiTrigger {
    #[default]
    Enter,
    Complete,
    Fail,
    Manual,
}

impl StepAiTrigger {
    pub const ALL: [Self; 4] = [Self::Enter, Self::Complete, Self::Fail, Self::Manual];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Enter => "enter",
            Self::Complete => "complete",
            Self::Fail => "fail",
            Self::Manual => "manual",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "enter" => Some(Self::Enter),
            "complete" => Some(Self::Complete),
            "fail" => Some(Self::Fail),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct StepAiAction {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub trigger: StepAiTrigger,
    #[serde(default)]
    pub prompt: String,
    /// Automatically complete the flow step after this AI action succeeds.
    #[serde(default)]
    pub auto_complete: bool,
}

/// One named branch leaving a decision diamond.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FlowBranch {
    pub id: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FlowNode {
    pub id: String,
    #[serde(rename = "type")]
    pub node_type: FlowNodeType,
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
    #[serde(default)]
    pub ai: Option<StepAiAction>,
}

impl FlowNode {
    pub fn new(id: impl Into<String>, node_type: FlowNodeType, description: impl Into<String>, x: f32, y: f32) -> Self {
        Self {
            id: id.into(),
            node_type,
            description: description.into(),
            done: false,
            x,
            y,
            w: None,
            h: None,
            branches: Vec::new(),
            ai: None,
        }
    }

    /// Effective width/height used both for rendering and port placement.
    pub fn size(&self) -> (f32, f32) {
        let (bw, bh) = match self.node_type {
            FlowNodeType::Start | FlowNodeType::End => (152.0, 56.0),
            FlowNodeType::Decision => (
                176.0,
                136.0 + self.branches.len().saturating_sub(2) as f32 * 34.0,
            ),
            FlowNodeType::Step => (196.0, if self.ai.as_ref().is_some_and(|a| a.enabled) { 92.0 } else { 74.0 }),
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

    pub fn ai_step_count(&self) -> usize {
        self.step_nodes()
            .filter(|node| node.ai.as_ref().is_some_and(|ai| !ai.prompt.trim().is_empty()))
            .count()
    }

    pub fn is_loop(&self, edge: &FlowEdge) -> bool {
        if edge.loop_edge {
            return true;
        }
        let (Some(from), Some(to)) = (self.node(&edge.from), self.node(&edge.to)) else {
            return false;
        };
        to.port_point("in").0 < from.port_point(&edge.port).0 + 20.0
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
    Ok(FlowTrigger {
        enabled: trigger.enabled,
        start_at,
        repeat,
    })
}

/// Persisted flow and progress settings for one task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TaskFlowRecord {
    pub todo_id: i64,
    #[serde(default)]
    pub mode: ProgressMode,
    #[serde(default)]
    pub manual_progress: u8,
    #[serde(default)]
    pub flow: TaskFlow,
    #[serde(default)]
    pub trigger: FlowTrigger,
    #[serde(default)]
    pub updated_at: i64,
}

impl TaskFlowRecord {
    pub fn new(todo_id: i64, now: i64) -> Self {
        Self {
            todo_id,
            mode: ProgressMode::Steps,
            manual_progress: 0,
            flow: TaskFlow::default(),
            trigger: FlowTrigger::default(),
            updated_at: now,
        }
    }

    pub fn progress(&self) -> u8 {
        progress_of(&self.flow, self.mode, self.manual_progress)
    }

    /// Latest flow run instance that represents progress (skipped slots are
    /// ignored because they never started).
    fn progress_run<'a>(&self, runs: &'a [TaskFlowRun]) -> Option<&'a TaskFlowRun> {
        runs.iter()
            .rev()
            .find(|run| run.todo_id == self.todo_id && run.status != FlowRunStatus::Skipped)
    }

    /// Returns `(done_steps, total_steps)`. Step mode prefers the latest flow
    /// run instance and falls back to the template's own `done` flags when no
    /// instance has run yet.
    pub fn step_counts_with_runs(&self, runs: &[TaskFlowRun]) -> (usize, usize) {
        if self.mode != ProgressMode::Steps {
            let total = self.flow.step_nodes().count();
            let done = self.flow.step_nodes().filter(|node| node.done).count();
            return (done, total);
        }
        if let Some(run) = self.progress_run(runs) {
            if !run.state.steps.is_empty() {
                let done = run
                    .state
                    .steps
                    .iter()
                    .filter(|step| step.status == FlowStepStatus::Done)
                    .count();
                return (done, run.state.steps.len());
            }
        }
        let total = self.flow.step_nodes().count();
        let done = self.flow.step_nodes().filter(|node| node.done).count();
        (done, total)
    }

    /// Progress percentage, accounting for the latest flow run instance.
    pub fn progress_with_runs(&self, runs: &[TaskFlowRun]) -> u8 {
        match self.mode {
            ProgressMode::Manual => self.manual_progress.min(100),
            ProgressMode::Steps => {
                let (done, total) = self.step_counts_with_runs(runs);
                if total == 0 {
                    0
                } else {
                    (done * 100 / total) as u8
                }
            }
        }
    }
}

/// IPC payload for replacing one task's flow and progress settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TaskFlowInput {
    pub todo_id: i64,
    #[serde(default)]
    pub mode: ProgressMode,
    #[serde(default)]
    pub manual_progress: u8,
    #[serde(default)]
    pub flow: TaskFlow,
    #[serde(default)]
    pub trigger: FlowTrigger,
}

/// Lifecycle of one flow run instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum FlowRunStatus {
    Pending,
    Running,
    Waiting,
    WaitingDecision,
    Completed,
    Failed,
    Cancelled,
    Skipped,
}

impl FlowRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::WaitingDecision => "waiting_decision",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Skipped => "skipped",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "pending" => Some(Self::Pending),
            "running" => Some(Self::Running),
            "waiting" => Some(Self::Waiting),
            "waiting_decision" => Some(Self::WaitingDecision),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            "skipped" => Some(Self::Skipped),
            _ => None,
        }
    }

    /// An unfinished instance still blocks overlapping trigger slots.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Pending | Self::Running | Self::Waiting | Self::WaitingDecision
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum FlowStepStatus {
    #[default]
    Pending,
    Active,
    Done,
    Failed,
    Skipped,
}

impl FlowStepStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Active => "active",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim() {
            "pending" => Some(Self::Pending),
            "active" => Some(Self::Active),
            "done" => Some(Self::Done),
            "failed" => Some(Self::Failed),
            "skipped" => Some(Self::Skipped),
            _ => None,
        }
    }
}

/// Runtime state of one step inside a flow run snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FlowStepState {
    pub step_id: String,
    pub description: String,
    #[serde(default)]
    pub status: FlowStepStatus,
    #[serde(default)]
    pub auto_completed: bool,
}

/// Serializable state of a running flow instance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FlowRunState {
    #[serde(default)]
    pub steps: Vec<FlowStepState>,
    #[serde(default)]
    pub current: Option<String>,
    #[serde(default)]
    pub transitions: u32,
}

/// One persisted flow run instance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TaskFlowRun {
    pub id: i64,
    pub todo_id: i64,
    #[serde(default)]
    pub source: crate::AiRunSource,
    pub scheduled_for: Option<String>,
    pub status: FlowRunStatus,
    pub flow_snapshot: TaskFlow,
    #[serde(default)]
    pub state: FlowRunState,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

impl TaskFlowRun {
    pub fn is_active(&self) -> bool {
        self.status.is_active()
    }

    pub fn current_step(&self) -> Option<&FlowStepState> {
        let current = self.state.current.as_deref()?;
        self.state.steps.iter().find(|step| step.step_id == current)
    }

    pub fn step_state(&self, step_id: &str) -> Option<&FlowStepState> {
        self.state.steps.iter().find(|step| step.step_id == step_id)
    }
}

/// Event emitted by the flow engine for one step transition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowStepEvent {
    pub step_id: String,
    pub step_description: String,
    pub trigger: StepAiTrigger,
}

/// Result of advancing a flow engine state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowAdvanceOutcome {
    pub status: FlowRunStatus,
    pub events: Vec<FlowStepEvent>,
    pub entered_step: Option<String>,
}

fn active_step_state<'a>(state: &'a mut FlowRunState, step_id: &str) -> Option<&'a mut FlowStepState> {
    state.steps.iter_mut().find(|step| step.step_id == step_id)
}

fn next_non_loop_edge<'a>(flow: &'a TaskFlow, from: &str, port: &str) -> Option<&'a FlowEdge> {
    flow.edges
        .iter()
        .find(|edge| edge.from == from && edge.port == port && !flow.is_loop(edge))
        .or_else(|| flow.edges.iter().find(|edge| edge.from == from && edge.port == port))
}

fn enter_node(
    flow: &TaskFlow,
    state: &mut FlowRunState,
    start_id: &str,
    events: &mut Vec<FlowStepEvent>,
) -> (FlowRunStatus, Option<String>) {
    let mut next = Some(start_id.to_string());
    let mut hops = 0usize;
    while let Some(node_id) = next.take() {
        hops += 1;
        state.transitions = state.transitions.saturating_add(1);
        if hops > 200 || state.transitions > 2000 {
            state.current = None;
            return (FlowRunStatus::Failed, None);
        }
        let Some(node) = flow.node(&node_id) else {
            state.current = None;
            return (FlowRunStatus::Completed, None);
        };
        match node.node_type {
            FlowNodeType::Start => {
                next = flow
                    .main_edge(&node.id, "out")
                    .or_else(|| next_non_loop_edge(flow, &node.id, "out"))
                    .map(|edge| edge.to.clone());
                if next.is_none() {
                    state.current = None;
                    return (FlowRunStatus::Completed, None);
                }
            }
            FlowNodeType::Step => {
                state.current = Some(node.id.clone());
                if let Some(step) = active_step_state(state, &node.id) {
                    step.status = FlowStepStatus::Active;
                }
                events.push(FlowStepEvent {
                    step_id: node.id.clone(),
                    step_description: node.description.clone(),
                    trigger: StepAiTrigger::Enter,
                });
                return (FlowRunStatus::Waiting, Some(node.id.clone()));
            }
            FlowNodeType::Decision => {
                state.current = Some(node.id.clone());
                return (FlowRunStatus::WaitingDecision, None);
            }
            FlowNodeType::End => {
                state.current = Some(node.id.clone());
                return (FlowRunStatus::Completed, None);
            }
        }
    }
    state.current = None;
    (FlowRunStatus::Completed, None)
}

/// Creates the initial runtime state and advances from the start node.
pub fn start_flow_run_engine(flow: &TaskFlow, state: &mut FlowRunState) -> FlowAdvanceOutcome {
    *state = FlowRunState {
        steps: flow
            .step_nodes()
            .map(|node| FlowStepState {
                step_id: node.id.clone(),
                description: node.description.clone(),
                status: FlowStepStatus::Pending,
                auto_completed: false,
            })
            .collect(),
        current: None,
        transitions: 0,
    };
    let mut events = Vec::new();
    let (status, entered_step) = match flow
        .nodes
        .iter()
        .find(|node| node.node_type == FlowNodeType::Start)
    {
        Some(start) => enter_node(flow, state, &start.id, &mut events),
        None => match flow.nodes.iter().find(|node| {
            matches!(node.node_type, FlowNodeType::Step | FlowNodeType::Decision)
        }) {
            Some(node) => enter_node(flow, state, &node.id, &mut events),
            None => {
                state.current = None;
                (FlowRunStatus::Completed, None)
            }
        },
    };
    FlowAdvanceOutcome {
        status,
        events,
        entered_step,
    }
}

/// Marks the active step as done and advances the flow.
pub fn complete_flow_step_engine(
    flow: &TaskFlow,
    state: &mut FlowRunState,
    step_id: &str,
) -> Result<FlowAdvanceOutcome, String> {
    if state.current.as_deref() != Some(step_id) {
        return Err(crate::t("error.flow.step_not_active").to_string());
    }
    let Some(node) = flow.node(step_id).filter(|node| node.node_type == FlowNodeType::Step) else {
        return Err(crate::t("error.flow.step_not_active").to_string());
    };
    if let Some(step) = active_step_state(state, step_id) {
        step.status = FlowStepStatus::Done;
    }
    let mut events = vec![FlowStepEvent {
        step_id: node.id.clone(),
        step_description: node.description.clone(),
        trigger: StepAiTrigger::Complete,
    }];
    let (status, entered_step) = match flow
        .main_edge(&node.id, "out")
        .or_else(|| next_non_loop_edge(flow, &node.id, "out"))
        .map(|edge| edge.to.clone())
    {
        Some(next_id) => enter_node(flow, state, &next_id, &mut events),
        None => {
            state.current = None;
            (FlowRunStatus::Completed, None)
        }
    };
    Ok(FlowAdvanceOutcome {
        status,
        events,
        entered_step,
    })
}

/// Marks the active step as failed and terminates the flow run.
pub fn fail_flow_step_engine(
    flow: &TaskFlow,
    state: &mut FlowRunState,
    step_id: &str,
) -> Result<FlowAdvanceOutcome, String> {
    if state.current.as_deref() != Some(step_id) {
        return Err(crate::t("error.flow.step_not_active").to_string());
    }
    let Some(node) = flow.node(step_id).filter(|node| node.node_type == FlowNodeType::Step) else {
        return Err(crate::t("error.flow.step_not_active").to_string());
    };
    if let Some(step) = active_step_state(state, step_id) {
        step.status = FlowStepStatus::Failed;
    }
    Ok(FlowAdvanceOutcome {
        status: FlowRunStatus::Failed,
        events: vec![FlowStepEvent {
            step_id: node.id.clone(),
            step_description: node.description.clone(),
            trigger: StepAiTrigger::Fail,
        }],
        entered_step: None,
    })
}

/// Chooses a branch at a decision node and advances the flow.
pub fn choose_flow_branch_engine(
    flow: &TaskFlow,
    state: &mut FlowRunState,
    decision_id: &str,
    branch_id: &str,
) -> Result<FlowAdvanceOutcome, String> {
    if state.current.as_deref() != Some(decision_id) {
        return Err(crate::t("error.flow.decision_not_active").to_string());
    }
    let Some(decision) = flow
        .node(decision_id)
        .filter(|node| node.node_type == FlowNodeType::Decision)
    else {
        return Err(crate::t("error.flow.decision_not_active").to_string());
    };
    if !decision.branches.iter().any(|branch| branch.id == branch_id) {
        return Err(crate::t("error.flow.branch_missing").to_string());
    }
    let Some(edge) = flow
        .edges
        .iter()
        .find(|edge| edge.from == decision_id && edge.port == branch_id && !flow.is_loop(edge))
        .or_else(|| {
            flow.edges
                .iter()
                .find(|edge| edge.from == decision_id && edge.port == branch_id)
        })
    else {
        return Err(crate::t("error.flow.branch_missing").to_string());
    };
    for other in &decision.branches {
        if other.id == branch_id {
            continue;
        }
        if let Some(other_edge) = flow
            .edges
            .iter()
            .find(|e| e.from == decision_id && e.port == other.id)
        {
            if let Some(step) = active_step_state(state, &other_edge.to) {
                if step.status == FlowStepStatus::Pending {
                    step.status = FlowStepStatus::Skipped;
                }
            }
        }
    }
    let mut events = Vec::new();
    let (status, entered_step) = enter_node(flow, state, &edge.to, &mut events);
    Ok(FlowAdvanceOutcome {
        status,
        events,
        entered_step,
    })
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
            let effective_now = end.map(|end| now.min(end)).unwrap_or(now);
            if effective_now < start {
                return None;
            }
            let slot = start + ((effective_now - start) / interval) * interval;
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
            if end.is_some_and(|end| end < start) {
                return None;
            }
            let slot = if now < start {
                start
            } else {
                start + ((now - start) / interval + 1) * interval
            };
            if end.is_some_and(|end| slot > end) {
                return None;
            }
            Some(crate::format_local_minute_value(slot))
        }
    }
}

/// A flow trigger slot that has arrived and has no flow run instance yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueFlowTrigger {
    pub todo_id: i64,
    pub scheduled_for: String,
}

/// Flow trigger slots that should create a new instance on this scheduler tick.
/// Only the latest missed slot is caught up after sleep; completed tasks and
/// already-recorded slots are ignored.
pub fn due_flow_triggers(snapshot: &crate::AppSnapshot, now_local: &str) -> Vec<DueFlowTrigger> {
    let mut due = Vec::new();
    for todo in &snapshot.todos {
        if todo.completed {
            continue;
        }
        let Some(record) = snapshot.flows.iter().find(|record| record.todo_id == todo.id) else {
            continue;
        };
        if record.flow.step_nodes().next().is_none() {
            continue;
        }
        let Some(slot) = latest_due_flow_slot(&record.trigger, now_local) else {
            continue;
        };
        let exists = snapshot.flow_runs.iter().any(|run| {
            run.todo_id == todo.id
                && run.source == crate::AiRunSource::Trigger
                && run.scheduled_for.as_deref() == Some(slot.as_str())
        });
        if exists {
            continue;
        }
        due.push(DueFlowTrigger {
            todo_id: todo.id,
            scheduled_for: slot,
        });
    }
    due.sort_by(|a, b| {
        a.scheduled_for
            .cmp(&b.scheduled_for)
            .then(a.todo_id.cmp(&b.todo_id))
    });
    due
}

pub fn progress_of(flow: &TaskFlow, mode: ProgressMode, manual_progress: u8) -> u8 {
    match mode {
        ProgressMode::Manual => manual_progress.min(100),
        ProgressMode::Steps => {
            let steps: Vec<_> = flow.step_nodes().collect();
            if steps.is_empty() {
                return 0;
            }
            let done = steps.iter().filter(|node| node.done).count();
            (done * 100 / steps.len()) as u8
        }
    }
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
}

/// Flattens the flow graph into the ordered outline rendered in the step list.
/// Loops are shown as notes rather than expanded so traversal always terminates.
pub fn build_outline(flow: &TaskFlow) -> Vec<FlowOutlineItem> {
    use std::collections::HashSet;
    let mut visited = HashSet::new();
    let mut root = Vec::new();
    let mut number = 0usize;

    fn walk(
        flow: &TaskFlow,
        id: &str,
        container: &mut Vec<FlowOutlineItem>,
        visited: &mut HashSet<String>,
        number: &mut usize,
    ) {
        let Some(node) = flow.node(id) else { return };
        if !visited.insert(node.id.clone()) {
            return;
        }
        match node.node_type {
            FlowNodeType::Start => {
                if let Some(edge) = flow.main_edge(&node.id, "out") {
                    walk(flow, &edge.to, container, visited, number);
                }
            }
            FlowNodeType::End => {}
            FlowNodeType::Decision => {
                let branches = node
                    .branches
                    .iter()
                    .map(|branch| {
                        let mut children = Vec::new();
                        if let Some(edge) = flow.main_edge(&node.id, &branch.id) {
                            walk(flow, &edge.to, &mut children, visited, number);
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
                            target_description: target.description.clone(),
                        })
                    })
                    .collect();
                *number += 1;
                container.push(FlowOutlineItem::Step { node: node.clone(), number: *number, loops });
                if let Some(edge) = flow.main_edge(&node.id, "out") {
                    walk(flow, &edge.to, container, visited, number);
                }
            }
        }
    }

    if let Some(start) = flow.nodes.iter().find(|node| node.node_type == FlowNodeType::Start) {
        walk(flow, &start.id, &mut root, &mut visited, &mut number);
    }
    // Include nodes that are not yet connected to the start (e.g. freshly added).
    for node in &flow.nodes {
        if visited.contains(&node.id) || matches!(node.node_type, FlowNodeType::Start | FlowNodeType::End) {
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
            visited.insert(node.id.clone());
        } else {
            number += 1;
            root.push(FlowOutlineItem::Step { node: node.clone(), number, loops: Vec::new() });
            visited.insert(node.id.clone());
        }
    }
    root
}

fn clean_text(value: &str, max: usize) -> String {
    value.trim().chars().take(max).collect()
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
        let mut clean = FlowNode {
            id,
            node_type: node.node_type,
            description: clean_text(&node.description, FLOW_DESCRIPTION_MAX_CHARS),
            done: node.done && node.node_type == FlowNodeType::Step,
            x: node.x.clamp(FLOW_COORD_MIN, FLOW_COORD_MAX),
            y: node.y.clamp(FLOW_COORD_MIN, FLOW_COORD_MAX),
            w: node.w.map(|v| v.clamp(min_width(node.node_type), 520.0)),
            h: node.h.map(|v| v.clamp(min_height(node.node_type), 420.0)),
            branches: Vec::new(),
            ai: None,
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
                clean.branches.push(FlowBranch {
                    id: bid,
                    description: clean_text(&branch.description, FLOW_DESCRIPTION_MAX_CHARS),
                });
            }
            if clean.branches.is_empty() {
                clean.branches.push(FlowBranch { id: "b1".into(), description: "default".into() });
            }
        }
        if clean.node_type == FlowNodeType::Step {
            clean.ai = match node.ai.as_ref() {
                Some(ai) => {
                    let prompt = ai.prompt.trim();
                    if prompt.chars().count() > STEP_AI_PROMPT_MAX_CHARS {
                        return Err(crate::t_args(
                            "error.ai.prompt_too_long",
                            &[STEP_AI_PROMPT_MAX_CHARS.to_string()],
                        ));
                    }
                    if ai.enabled && prompt.is_empty() {
                        return Err(crate::t("error.ai.prompt_empty").to_string());
                    }
                    Some(StepAiAction {
                        enabled: !prompt.is_empty(),
                        trigger: StepAiTrigger::Enter,
                        prompt: prompt.to_string(),
                        auto_complete: ai.auto_complete,
                    })
                }
                None => None,
            };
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
            label: clean_text(&edge.label, FLOW_DESCRIPTION_MAX_CHARS),
            loop_edge: edge.loop_edge,
            bends: edge
                .bends
                .iter()
                .take(32)
                .map(|&(x, y)| (x.clamp(FLOW_COORD_MIN, FLOW_COORD_MAX), y.clamp(FLOW_COORD_MIN, FLOW_COORD_MAX)))
                .collect(),
            auto_routed: edge.auto_routed,
        });
    }
    Ok(TaskFlow { nodes, edges })
}

/// A minimal flow with one step between start and end, used when the first
/// step is added to a task that had no flow yet.
pub fn starter_flow(description: &str, node_id: &str) -> TaskFlow {
    let desc = clean_text(description, FLOW_DESCRIPTION_MAX_CHARS);
    let step_id = if node_id.trim().is_empty() { "s1".to_string() } else { clean_id(node_id, "s1") };
    TaskFlow {
        nodes: vec![
            FlowNode::new("start", FlowNodeType::Start, crate::t("flow.node_type.start"), 40.0, 240.0),
            FlowNode::new(step_id.clone(), FlowNodeType::Step, desc, 260.0, 232.0),
            FlowNode::new("end", FlowNodeType::End, crate::t("flow.node_type.end"), 500.0, 240.0),
        ],
        edges: vec![
            FlowEdge { id: "e1".into(), from: "start".into(), port: "out".into(), to: step_id.clone(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e2".into(), from: step_id, port: "out".into(), to: "end".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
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
            description: "which?".into(),
            done: false,
            x: 500.0,
            y: 232.0,
            w: None,
            h: None,
            branches: vec![
                FlowBranch { id: "b1".into(), description: "yes".into() },
                FlowBranch { id: "b2".into(), description: "no".into() },
            ],
            ai: None,
        });
        flow.nodes.push(FlowNode::new("s2", FlowNodeType::Step, "second", 740.0, 120.0));
        flow.nodes.push(FlowNode::new("s3", FlowNodeType::Step, "third", 740.0, 360.0));
        flow.edges.retain(|e| e.id != "e2");
        flow.edges.extend([
            FlowEdge { id: "e2".into(), from: "s1".into(), port: "out".into(), to: "d1".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e3".into(), from: "d1".into(), port: "b1".into(), to: "s2".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e4".into(), from: "d1".into(), port: "b2".into(), to: "s3".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e5".into(), from: "s3".into(), port: "out".into(), to: "d1".into(), label: "retry".into(), loop_edge: true, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e6".into(), from: "s2".into(), port: "out".into(), to: "end".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
        ]);
        flow
    }

    #[test]
    fn progress_manual_and_steps() {
        let mut flow = sample();
        assert_eq!(progress_of(&flow, ProgressMode::Manual, 42), 42);
        assert_eq!(progress_of(&flow, ProgressMode::Steps, 99), 0);
        flow.node_mut("s1").unwrap().done = true;
        assert_eq!(progress_of(&flow, ProgressMode::Steps, 0), 33);
        flow.node_mut("s2").unwrap().done = true;
        flow.node_mut("s3").unwrap().done = true;
        assert_eq!(progress_of(&flow, ProgressMode::Steps, 0), 100);
    }

    #[test]
    fn outline_contains_branches_and_loops() {
        let flow = sample();
        let outline = build_outline(&flow);
        assert_eq!(outline.len(), 2);
        let FlowOutlineItem::Decision { branches, .. } = &outline[1] else { panic!("expected decision") };
        assert_eq!(branches.len(), 2);
        assert_eq!(branches[0].branch.description, "yes");
        assert_eq!(branches[1].children.len(), 1);
        let FlowOutlineItem::Step { loops, .. } = &branches[1].children[0] else { panic!("expected step") };
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].label, "retry");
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
            to: "s1".into(), label: String::new(), loop_edge: true, bends: Vec::new(), auto_routed: false,
        });
        let clean = clean_flow(&flow).unwrap();
        assert_eq!(clean.edges.len(), flow.edges.len() - 1);
        assert!(clean.edges.iter().any(|e| e.loop_edge));
    }

    #[test]
    fn flow_engine_advances_through_branch_and_emits_events() {
        let flow = sample();
        let mut state = FlowRunState::default();
        let started = start_flow_run_engine(&flow, &mut state);
        assert_eq!(started.status, FlowRunStatus::Waiting);
        assert_eq!(state.current.as_deref(), Some("s1"));
        assert_eq!(started.events.len(), 1);
        assert_eq!(started.events[0].trigger, StepAiTrigger::Enter);

        let completed = complete_flow_step_engine(&flow, &mut state, "s1").unwrap();
        assert_eq!(completed.status, FlowRunStatus::WaitingDecision);
        assert_eq!(state.current.as_deref(), Some("d1"));
        assert_eq!(completed.events.len(), 1);
        assert_eq!(completed.events[0].trigger, StepAiTrigger::Complete);

        let chosen = choose_flow_branch_engine(&flow, &mut state, "d1", "b1").unwrap();
        assert_eq!(chosen.status, FlowRunStatus::Waiting);
        assert_eq!(state.current.as_deref(), Some("s2"));
        assert_eq!(chosen.events.len(), 1);
        assert_eq!(chosen.events[0].step_id, "s2");
        assert_eq!(chosen.events[0].trigger, StepAiTrigger::Enter);

        let failed = fail_flow_step_engine(&flow, &mut state, "s2").unwrap();
        assert_eq!(failed.status, FlowRunStatus::Failed);
        assert_eq!(failed.events[0].trigger, StepAiTrigger::Fail);

        // Choosing the loop branch and completing its step returns to the decision.
        let mut loop_state = FlowRunState::default();
        start_flow_run_engine(&flow, &mut loop_state);
        complete_flow_step_engine(&flow, &mut loop_state, "s1").unwrap();
        choose_flow_branch_engine(&flow, &mut loop_state, "d1", "b2").unwrap();
        assert_eq!(loop_state.current.as_deref(), Some("s3"));
        let looped = complete_flow_step_engine(&flow, &mut loop_state, "s3").unwrap();
        assert_eq!(looped.status, FlowRunStatus::WaitingDecision);
        assert_eq!(loop_state.current.as_deref(), Some("d1"));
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
        };
        assert_eq!(
            latest_due_flow_slot(&once, "2026-12-28T12:00").as_deref(),
            Some("2026-12-28T09:00")
        );
        assert_eq!(latest_due_flow_slot(&FlowTrigger::default(), "2026-12-28T12:00"), None);
    }

    #[test]
    fn progress_prefers_latest_flow_run_instance() {
        let flow = sample();
        let record = TaskFlowRecord {
            todo_id: 1,
            mode: ProgressMode::Steps,
            manual_progress: 0,
            flow: flow.clone(),
            trigger: FlowTrigger::default(),
            updated_at: 0,
        };
        let run = TaskFlowRun {
            id: 1,
            todo_id: 1,
            source: crate::AiRunSource::Manual,
            scheduled_for: None,
            status: FlowRunStatus::Waiting,
            flow_snapshot: flow.clone(),
            state: FlowRunState {
                steps: vec![
                    FlowStepState {
                        step_id: "s1".into(),
                        description: "first".into(),
                        status: FlowStepStatus::Done,
                        auto_completed: false,
                    },
                    FlowStepState {
                        step_id: "s2".into(),
                        description: "second".into(),
                        status: FlowStepStatus::Active,
                        auto_completed: false,
                    },
                    FlowStepState {
                        step_id: "s3".into(),
                        description: "third".into(),
                        status: FlowStepStatus::Pending,
                        auto_completed: false,
                    },
                ],
                current: Some("s2".into()),
                transitions: 2,
            },
            created_at: 1,
            started_at: Some(1),
            finished_at: None,
        };
        assert_eq!(record.step_counts_with_runs(&[run.clone()]), (1, 3));
        assert_eq!(record.progress_with_runs(&[run]), 33);
    }
}

