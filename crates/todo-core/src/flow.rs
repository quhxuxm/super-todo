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
            .filter(|node| node.ai.as_ref().is_some_and(|ai| ai.enabled && !ai.prompt.trim().is_empty()))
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
    pub updated_at: i64,
}

impl TaskFlowRecord {
    pub fn new(todo_id: i64, now: i64) -> Self {
        Self {
            todo_id,
            mode: ProgressMode::Steps,
            manual_progress: 0,
            flow: TaskFlow::default(),
            updated_at: now,
        }
    }

    pub fn progress(&self) -> u8 {
        progress_of(&self.flow, self.mode, self.manual_progress)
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
pub fn clean_flow(flow: &TaskFlow) -> Result<TaskFlow, &'static str> {
    if flow.nodes.len() > FLOW_MAX_NODES {
        return Err("flow.error.too_many_nodes");
    }
    if flow.edges.len() > FLOW_MAX_EDGES {
        return Err("flow.error.too_many_edges");
    }
    let mut nodes = Vec::with_capacity(flow.nodes.len());
    let mut ids = std::collections::HashSet::new();
    for node in &flow.nodes {
        let id = clean_id(&node.id, "n");
        if !ids.insert(id.clone()) {
            return Err("flow.error.duplicate_node");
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
                    return Err("flow.error.too_many_branches");
                }
                let bid = clean_id(&branch.id, "b");
                if !branch_ids.insert(bid.clone()) {
                    return Err("flow.error.duplicate_branch");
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
            clean.ai = node.ai.as_ref().map(|ai| StepAiAction {
                enabled: ai.enabled,
                trigger: ai.trigger,
                prompt: clean_text(&ai.prompt, STEP_AI_PROMPT_MAX_CHARS),
            });
        }
        nodes.push(clean);
    }

    let mut edges = Vec::with_capacity(flow.edges.len());
    let mut edge_ids = std::collections::HashSet::new();
    let lookup = |id: &str| nodes.iter().find(|n| n.id == id);
    for edge in &flow.edges {
        let id = clean_id(&edge.id, "e");
        if !edge_ids.insert(id.clone()) {
            return Err("flow.error.duplicate_edge");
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
}
