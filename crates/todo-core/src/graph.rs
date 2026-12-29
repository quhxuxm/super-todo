//! Task dependency graph rules and layout.
//!
//! An edge `todo_id -> depends_on_id` means "`todo_id` depends on
//! `depends_on_id`", so `depends_on_id` has to be completed first. Dependencies
//! must form a DAG (no self loops, no cycles) and completed tasks may only
//! depend on completed tasks.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::Todo;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoDependency {
    pub todo_id: i64,
    pub depends_on_id: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphStats {
    /// Tasks that participate in at least one dependency edge.
    pub involved_tasks: usize,
    pub edge_count: usize,
}

/// Tasks belonging to one project together with the dependency edges that stay
/// inside it. Every project gets an independent view of the graph; edges that
/// cross project boundaries are excluded here.
pub fn project_graph_scope(
    todos: &[Todo],
    dependencies: &[TodoDependency],
    list_id: i64,
) -> (Vec<Todo>, Vec<TodoDependency>) {
    let scoped: Vec<Todo> = todos
        .iter()
        .filter(|todo| todo.list_id == list_id)
        .cloned()
        .collect();
    let ids: HashSet<i64> = scoped.iter().map(|todo| todo.id).collect();
    let edges: Vec<TodoDependency> = dependencies
        .iter()
        .filter(|edge| ids.contains(&edge.todo_id) && ids.contains(&edge.depends_on_id))
        .cloned()
        .collect();
    (scoped, edges)
}

/// Prerequisites that live in other projects, grouped per project so the graph
/// can draw each of those projects as a single node labelled with its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalProjectLink {
    pub project_id: i64,
    /// Tasks in the current project that wait on this project, sorted.
    pub waiting: Vec<i64>,
    /// Prerequisite tasks in this project that are depended on, sorted.
    pub prerequisites: Vec<i64>,
    /// Per waiting task, its prerequisite ids in this project, sorted.
    pub links: Vec<(i64, Vec<i64>)>,
}

/// Finds every direct prerequisite that lives outside `project_id` for the
/// given (already scoped) tasks. Prerequisites that are missing from
/// `all_todos` are ignored, as are dependencies on the same project.
pub fn external_project_links(
    todos: &[Todo],
    all_todos: &[Todo],
    dependencies: &[TodoDependency],
    project_id: i64,
) -> Vec<ExternalProjectLink> {
    let by_id: HashMap<i64, &Todo> = all_todos.iter().map(|todo| (todo.id, todo)).collect();
    let mut grouped: BTreeMap<i64, BTreeMap<i64, BTreeSet<i64>>> = BTreeMap::new();
    for todo in todos.iter().filter(|todo| todo.list_id == project_id) {
        for edge in dependencies {
            if edge.todo_id != todo.id || edge.todo_id == edge.depends_on_id {
                continue;
            }
            let Some(prerequisite) = by_id.get(&edge.depends_on_id).copied() else {
                continue;
            };
            if prerequisite.list_id == project_id {
                continue;
            }
            grouped
                .entry(prerequisite.list_id)
                .or_default()
                .entry(todo.id)
                .or_default()
                .insert(prerequisite.id);
        }
    }
    grouped
        .into_iter()
        .map(|(project_id, waiting_map)| {
            let mut waiting = Vec::new();
            let mut prerequisites = BTreeSet::new();
            let mut links = Vec::new();
            for (todo_id, prerequisites_of_task) in waiting_map {
                waiting.push(todo_id);
                prerequisites.extend(prerequisites_of_task.iter().copied());
                links.push((todo_id, prerequisites_of_task.into_iter().collect()));
            }
            ExternalProjectLink {
                project_id,
                waiting,
                prerequisites: prerequisites.into_iter().collect(),
                links,
            }
        })
        .collect()
}

/// Direct prerequisites of `todo_id`, sorted and deduplicated.
pub fn direct_dependencies(todo_id: i64, dependencies: &[TodoDependency]) -> Vec<i64> {
    let mut ids: Vec<i64> = dependencies
        .iter()
        .filter(|edge| edge.todo_id == todo_id && edge.todo_id != edge.depends_on_id)
        .map(|edge| edge.depends_on_id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Tasks that directly depend on `todo_id`, sorted and deduplicated.
pub fn direct_dependents(todo_id: i64, dependencies: &[TodoDependency]) -> Vec<i64> {
    let mut ids: Vec<i64> = dependencies
        .iter()
        .filter(|edge| edge.depends_on_id == todo_id && edge.todo_id != edge.depends_on_id)
        .map(|edge| edge.todo_id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn prerequisites_map(dependencies: &[TodoDependency]) -> HashMap<i64, Vec<i64>> {
    let mut map: HashMap<i64, Vec<i64>> = HashMap::new();
    for edge in dependencies {
        if edge.todo_id == edge.depends_on_id {
            continue;
        }
        map.entry(edge.todo_id)
            .or_default()
            .push(edge.depends_on_id);
    }
    map
}

fn reachable(start: i64, target: i64, adjacency: &HashMap<i64, Vec<i64>>) -> bool {
    let mut stack = vec![start];
    let mut seen = HashSet::new();
    while let Some(node) = stack.pop() {
        if node == target {
            return true;
        }
        if !seen.insert(node) {
            continue;
        }
        if let Some(next) = adjacency.get(&node) {
            stack.extend(next.iter().copied());
        }
    }
    false
}

/// True when making `todo_id` depend on `candidate` would introduce a cycle.
pub fn would_create_cycle(todo_id: i64, candidate: i64, dependencies: &[TodoDependency]) -> bool {
    if todo_id == candidate {
        return true;
    }
    let adjacency = prerequisites_map(dependencies);
    reachable(candidate, todo_id, &adjacency)
}

/// Validate a proposed new prerequisite set for `todo_id`, returning a sorted,
/// deduplicated list. Existing outgoing edges of `todo_id` are ignored for the
/// cycle check because the whole set is replaced atomically.
pub fn validate_dependency_ids(
    todo_id: i64,
    proposed: &[i64],
    existing: &[TodoDependency],
    todo_ids: &BTreeSet<i64>,
) -> Result<Vec<i64>, String> {
    let mut ids = proposed.to_vec();
    ids.sort_unstable();
    ids.dedup();

    let existing_without_self: Vec<TodoDependency> = existing
        .iter()
        .filter(|edge| edge.todo_id != todo_id)
        .cloned()
        .collect();

    for id in &ids {
        if *id == todo_id {
            return Err(crate::t("error.dependency.self").to_string());
        }
        if !todo_ids.contains(id) {
            return Err(crate::t("error.dependency.missing").to_string());
        }
        if would_create_cycle(todo_id, *id, &existing_without_self) {
            return Err(crate::t("error.dependency.cycle").to_string());
        }
    }
    Ok(ids)
}

/// Incomplete direct prerequisites of `todo_id`.
pub fn completion_blockers(
    todo_id: i64,
    todos: &[Todo],
    dependencies: &[TodoDependency],
) -> Vec<i64> {
    let by_id: HashMap<i64, &Todo> = todos.iter().map(|todo| (todo.id, todo)).collect();
    direct_dependencies(todo_id, dependencies)
        .into_iter()
        .filter(|id| by_id.get(id).is_some_and(|todo| !todo.completed))
        .collect()
}

/// Completed tasks that directly depend on `todo_id`; reopening `todo_id`
/// would leave those dependents in an invalid state.
pub fn completed_dependents(
    todo_id: i64,
    todos: &[Todo],
    dependencies: &[TodoDependency],
) -> Vec<i64> {
    let by_id: HashMap<i64, &Todo> = todos.iter().map(|todo| (todo.id, todo)).collect();
    direct_dependents(todo_id, dependencies)
        .into_iter()
        .filter(|id| by_id.get(id).is_some_and(|todo| todo.completed))
        .collect()
}

/// All transitive prerequisites of `todo_id`, excluding `todo_id` itself.
pub fn dependency_ancestors(todo_id: i64, dependencies: &[TodoDependency]) -> BTreeSet<i64> {
    let adjacency = prerequisites_map(dependencies);
    let mut result = BTreeSet::new();
    let mut stack: Vec<i64> = adjacency.get(&todo_id).cloned().unwrap_or_default();
    while let Some(node) = stack.pop() {
        if node == todo_id || !result.insert(node) {
            continue;
        }
        if let Some(next) = adjacency.get(&node) {
            stack.extend(next.iter().copied());
        }
    }
    result
}

/// All transitive dependents of `todo_id`, excluding `todo_id` itself.
pub fn dependency_descendants(todo_id: i64, dependencies: &[TodoDependency]) -> BTreeSet<i64> {
    let mut reverse: HashMap<i64, Vec<i64>> = HashMap::new();
    for edge in dependencies {
        if edge.todo_id == edge.depends_on_id {
            continue;
        }
        reverse
            .entry(edge.depends_on_id)
            .or_default()
            .push(edge.todo_id);
    }
    let mut result = BTreeSet::new();
    let mut stack: Vec<i64> = reverse.get(&todo_id).cloned().unwrap_or_default();
    while let Some(node) = stack.pop() {
        if node == todo_id || !result.insert(node) {
            continue;
        }
        if let Some(next) = reverse.get(&node) {
            stack.extend(next.iter().copied());
        }
    }
    result
}

/// Tasks that take part in at least one existing dependency edge.
pub fn involved_task_ids(dependencies: &[TodoDependency]) -> BTreeSet<i64> {
    let mut ids = BTreeSet::new();
    for edge in dependencies {
        if edge.todo_id == edge.depends_on_id {
            continue;
        }
        ids.insert(edge.todo_id);
        ids.insert(edge.depends_on_id);
    }
    ids
}

/// Counts for badges and graph headers, ignoring edges that point at missing
/// tasks or at themselves.
pub fn graph_stats(todos: &[Todo], dependencies: &[TodoDependency]) -> GraphStats {
    let valid: HashSet<i64> = todos.iter().map(|todo| todo.id).collect();
    let mut involved = HashSet::new();
    let mut edge_count = 0;
    for edge in dependencies {
        if edge.todo_id == edge.depends_on_id
            || !valid.contains(&edge.todo_id)
            || !valid.contains(&edge.depends_on_id)
        {
            continue;
        }
        edge_count += 1;
        involved.insert(edge.todo_id);
        involved.insert(edge.depends_on_id);
    }
    GraphStats {
        involved_tasks: involved.len(),
        edge_count,
    }
}

/// The longest prerequisite-to-dependent chain in a project. When several
/// chains tie, the one whose final task appears first in `visible_ids` wins, so
/// the result is deterministic.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CriticalPath {
    /// Task ids from the earliest prerequisite to the final dependent.
    pub todo_ids: Vec<i64>,
    pub length: usize,
}

/// Finds the longest dependency chain among the visible tasks. Edges touching
/// hidden tasks, self loops and duplicate edges are ignored. An empty or
/// edgeless graph yields an empty path.
pub fn critical_path(visible_ids: &[i64], dependencies: &[TodoDependency]) -> CriticalPath {
    let visible: HashSet<i64> = visible_ids.iter().copied().collect();
    let order: HashMap<i64, usize> = visible_ids
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();

    let mut dependents_of: HashMap<i64, Vec<i64>> =
        visible_ids.iter().map(|id| (*id, Vec::new())).collect();
    let mut indegree: HashMap<i64, usize> = visible_ids.iter().map(|id| (*id, 0_usize)).collect();
    let mut seen_edges: BTreeSet<(i64, i64)> = BTreeSet::new();
    for edge in dependencies {
        if edge.todo_id == edge.depends_on_id
            || !visible.contains(&edge.todo_id)
            || !visible.contains(&edge.depends_on_id)
            || !seen_edges.insert((edge.todo_id, edge.depends_on_id))
        {
            continue;
        }
        if let Some(children) = dependents_of.get_mut(&edge.depends_on_id) {
            children.push(edge.todo_id);
        }
        if let Some(count) = indegree.get_mut(&edge.todo_id) {
            *count += 1;
        }
    }

    let mut queue: VecDeque<i64> = visible_ids
        .iter()
        .copied()
        .filter(|id| indegree.get(id).copied().unwrap_or(0) == 0)
        .collect();
    let mut longest: HashMap<i64, usize> = visible_ids.iter().map(|id| (*id, 1)).collect();
    let mut previous: HashMap<i64, i64> = HashMap::new();
    let mut processed: HashSet<i64> = HashSet::new();

    while let Some(node) = queue.pop_front() {
        processed.insert(node);
        let base = longest.get(&node).copied().unwrap_or(1);
        if let Some(children) = dependents_of.get(&node).cloned() {
            for child in children {
                let candidate = base + 1;
                let child_len = longest.get(&child).copied().unwrap_or(1);
                let earlier_previous = previous
                    .get(&child)
                    .and_then(|old| order.get(old).copied())
                    .is_some_and(|old_index| {
                        order
                            .get(&node)
                            .copied()
                            .is_some_and(|new_index| new_index < old_index)
                    });
                if candidate > child_len || (candidate == child_len && earlier_previous) {
                    longest.insert(child, candidate);
                    previous.insert(child, node);
                }
                if let Some(count) = indegree.get_mut(&child) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        queue.push_back(child);
                    }
                }
            }
        }
    }

    let end = processed.iter().copied().max_by(|left, right| {
        longest
            .get(left)
            .copied()
            .unwrap_or(0)
            .cmp(&longest.get(right).copied().unwrap_or(0))
            .then_with(|| {
                order
                    .get(right)
                    .copied()
                    .unwrap_or(usize::MAX)
                    .cmp(&order.get(left).copied().unwrap_or(usize::MAX))
            })
    });

    let Some(mut current) = end else {
        return CriticalPath::default();
    };
    let mut todo_ids = vec![current];
    while let Some(prev) = previous.get(&current).copied() {
        todo_ids.push(prev);
        current = prev;
    }
    todo_ids.reverse();
    if todo_ids.len() < 2 {
        return CriticalPath::default();
    }
    CriticalPath {
        length: todo_ids.len(),
        todo_ids,
    }
}

/// Maximum number of nodes stacked vertically in a single drawn column. A
/// topological layer with more nodes than this wraps into extra columns so a
/// wide layer forms a grid instead of one tall pile.
const GRID_MAX_ROWS: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct GraphPlacement {
    pub todo_id: i64,
    /// Drawn column, left to right. Tasks without prerequisites start at 0 and
    /// dependents sit in later columns. A single topological layer may span
    /// several drawn columns when it holds more than `GRID_MAX_ROWS` nodes.
    pub layer: usize,
    pub row: usize,
    /// Vertical slot within the tallest column, already centered for shorter
    /// columns (may be fractional). The frontend multiplies it by row height.
    pub y_slot: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphLayout {
    pub placements: Vec<GraphPlacement>,
    /// Number of drawn columns, including wrapped sub-columns.
    pub layer_count: usize,
    pub max_rows: usize,
}

/// Layered left-to-right layout for a DAG. `visible_ids` supplies the
/// deterministic tie-break order; edges touching hidden tasks are ignored.
pub fn layout_dependency_graph(
    visible_ids: &[i64],
    dependencies: &[TodoDependency],
) -> GraphLayout {
    let visible: HashSet<i64> = visible_ids.iter().copied().collect();
    let order: HashMap<i64, usize> = visible_ids
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();

    let mut deps_of: HashMap<i64, Vec<i64>> =
        visible_ids.iter().map(|id| (*id, Vec::new())).collect();
    let mut dependents_of: HashMap<i64, Vec<i64>> =
        visible_ids.iter().map(|id| (*id, Vec::new())).collect();

    let mut seen_edges: BTreeSet<(i64, i64)> = BTreeSet::new();
    for edge in dependencies {
        if edge.todo_id == edge.depends_on_id
            || !visible.contains(&edge.todo_id)
            || !visible.contains(&edge.depends_on_id)
            || !seen_edges.insert((edge.todo_id, edge.depends_on_id))
        {
            continue;
        }
        if let Some(list) = deps_of.get_mut(&edge.todo_id) {
            list.push(edge.depends_on_id);
        }
        if let Some(list) = dependents_of.get_mut(&edge.depends_on_id) {
            list.push(edge.todo_id);
        }
    }

    // Longest-path layering via Kahn's algorithm.
    let mut indegree: HashMap<i64, usize> =
        deps_of.iter().map(|(id, list)| (*id, list.len())).collect();
    let mut layer: HashMap<i64, usize> = visible_ids.iter().map(|id| (*id, 0)).collect();
    let mut queue: VecDeque<i64> = visible_ids
        .iter()
        .copied()
        .filter(|id| indegree.get(id).copied().unwrap_or(0) == 0)
        .collect();

    while let Some(node) = queue.pop_front() {
        let next_layer = layer.get(&node).copied().unwrap_or(0) + 1;
        if let Some(children) = dependents_of.get(&node) {
            for child in children.iter().copied() {
                if next_layer > layer.get(&child).copied().unwrap_or(0) {
                    layer.insert(child, next_layer);
                }
                if let Some(remaining) = indegree.get_mut(&child) {
                    *remaining = remaining.saturating_sub(1);
                    if *remaining == 0 {
                        queue.push_back(child);
                    }
                }
            }
        }
    }

    let max_layer = visible_ids
        .iter()
        .map(|id| layer.get(id).copied().unwrap_or(0))
        .max()
        .unwrap_or(0);
    let layer_count = if visible_ids.is_empty() {
        0
    } else {
        max_layer + 1
    };

    let mut layers: Vec<Vec<i64>> = vec![Vec::new(); layer_count];
    for id in visible_ids {
        let index = layer.get(id).copied().unwrap_or(0).min(layer_count - 1);
        layers[index].push(*id);
    }

    // Order each column by the average normalized position of its prerequisites
    // so edges tend to flow without crossing.
    let mut normalized: HashMap<i64, f32> = HashMap::new();
    for (layer_index, nodes) in layers.iter_mut().enumerate() {
        if layer_index == 0 {
            nodes.sort_by_key(|id| order.get(id).copied().unwrap_or(usize::MAX));
        } else {
            let mut scored: Vec<(f32, usize, i64)> = nodes
                .iter()
                .map(|id| {
                    let mut sum = 0.0_f32;
                    let mut count = 0_usize;
                    if let Some(prerequisites) = deps_of.get(id) {
                        for prerequisite in prerequisites {
                            if let Some(value) = normalized.get(prerequisite) {
                                sum += *value;
                                count += 1;
                            }
                        }
                    }
                    let barycenter = if count > 0 { sum / count as f32 } else { 0.5 };
                    (
                        barycenter,
                        order.get(id).copied().unwrap_or(usize::MAX),
                        *id,
                    )
                })
                .collect();
            scored.sort_by(|left, right| {
                left.0
                    .partial_cmp(&right.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| left.1.cmp(&right.1))
            });
            *nodes = scored.into_iter().map(|(_, _, id)| id).collect();
        }

        let len = nodes.len();
        for (row, id) in nodes.iter().enumerate() {
            let ratio = if len <= 1 {
                0.5
            } else {
                row as f32 / (len - 1) as f32
            };
            normalized.insert(*id, ratio);
        }
    }

    // Each topological layer is laid out as a grid: at most GRID_MAX_ROWS
    // nodes per drawn column, wrapping into extra columns as needed. Nodes in
    // a layer are already ordered by barycenter, so column-major filling keeps
    // related tasks close together and edges start before their targets.
    let columns_in = |len: usize| {
        if len == 0 {
            0
        } else {
            (len + GRID_MAX_ROWS - 1) / GRID_MAX_ROWS
        }
    };
    let max_rows = layers
        .iter()
        .flat_map(|nodes| {
            (0..columns_in(nodes.len())).map(move |column| {
                nodes
                    .len()
                    .saturating_sub(column * GRID_MAX_ROWS)
                    .min(GRID_MAX_ROWS)
            })
        })
        .max()
        .unwrap_or(0);

    let mut placements = Vec::new();
    let mut column_cursor = 0usize;
    for nodes in &layers {
        let columns = columns_in(nodes.len());
        if columns == 0 {
            continue;
        }
        for sub_column in 0..columns {
            let start = sub_column * GRID_MAX_ROWS;
            let count = nodes.len().saturating_sub(start).min(GRID_MAX_ROWS);
            let offset = (max_rows - count) as f32 / 2.0;
            for row in 0..count {
                placements.push(GraphPlacement {
                    todo_id: nodes[start + row],
                    layer: column_cursor + sub_column,
                    row,
                    y_slot: offset + row as f32,
                });
            }
        }
        column_cursor += columns;
    }

    GraphLayout {
        placements,
        layer_count: column_cursor,
        max_rows,
    }
}

/// Node box and spacing in canvas units, shared with the frontend renderer.
pub const NODE_WIDTH: f32 = 236.0;
pub const NODE_HEIGHT: f32 = 112.0;
pub const COLUMN_GAP: f32 = 86.0;
pub const ROW_GAP: f32 = 26.0;

/// How the dependency graph arranges its tasks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GraphMode {
    /// Topological columns from left to right (the classic view).
    #[default]
    Horizontal,
    /// Topological layers from top to bottom.
    Vertical,
    /// Top-down tree: roots at the top, children centered under their parent.
    Tree,
    /// Radial star around the best-connected task, grouped by hop distance.
    Star,
}

impl GraphMode {
    pub const ALL: [GraphMode; 4] = [
        GraphMode::Horizontal,
        GraphMode::Vertical,
        GraphMode::Tree,
        GraphMode::Star,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            GraphMode::Horizontal => "horizontal",
            GraphMode::Vertical => "vertical",
            GraphMode::Tree => "tree",
            GraphMode::Star => "star",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "horizontal" => Some(GraphMode::Horizontal),
            "vertical" => Some(GraphMode::Vertical),
            "tree" => Some(GraphMode::Tree),
            "star" => Some(GraphMode::Star),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GraphMode::Horizontal => crate::t("graph.mode.horizontal"),
            GraphMode::Vertical => crate::t("graph.mode.vertical"),
            GraphMode::Tree => crate::t("graph.mode.tree"),
            GraphMode::Star => crate::t("graph.mode.star"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphPoint {
    pub todo_id: i64,
    /// Top-left corner of the node inside the graph content box.
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphPositions {
    pub points: Vec<GraphPoint>,
    /// Size of the content box that encloses every node.
    pub width: f32,
    pub height: f32,
}

fn graph_neighbors(
    visible_ids: &[i64],
    dependencies: &[TodoDependency],
) -> (HashMap<i64, Vec<i64>>, HashMap<i64, Vec<i64>>) {
    let visible: HashSet<i64> = visible_ids.iter().copied().collect();
    let mut deps_of: HashMap<i64, Vec<i64>> =
        visible_ids.iter().map(|id| (*id, Vec::new())).collect();
    let mut dependents_of: HashMap<i64, Vec<i64>> =
        visible_ids.iter().map(|id| (*id, Vec::new())).collect();
    let mut seen: BTreeSet<(i64, i64)> = BTreeSet::new();
    for edge in dependencies {
        if edge.todo_id == edge.depends_on_id
            || !visible.contains(&edge.todo_id)
            || !visible.contains(&edge.depends_on_id)
            || !seen.insert((edge.todo_id, edge.depends_on_id))
        {
            continue;
        }
        if let Some(list) = deps_of.get_mut(&edge.todo_id) {
            list.push(edge.depends_on_id);
        }
        if let Some(list) = dependents_of.get_mut(&edge.depends_on_id) {
            list.push(edge.todo_id);
        }
    }
    (deps_of, dependents_of)
}

/// Topological layers (prerequisites first), each ordered by the average
/// position of its prerequisites so related tasks stay close together.
fn ordered_layers(
    visible_ids: &[i64],
    deps_of: &HashMap<i64, Vec<i64>>,
    dependents_of: &HashMap<i64, Vec<i64>>,
) -> Vec<Vec<i64>> {
    let order: HashMap<i64, usize> = visible_ids
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    let mut indegree: HashMap<i64, usize> =
        deps_of.iter().map(|(id, list)| (*id, list.len())).collect();
    let mut layer: HashMap<i64, usize> = visible_ids.iter().map(|id| (*id, 0)).collect();
    let mut queue: VecDeque<i64> = visible_ids
        .iter()
        .copied()
        .filter(|id| indegree.get(id).copied().unwrap_or(0) == 0)
        .collect();
    while let Some(node) = queue.pop_front() {
        let next_layer = layer.get(&node).copied().unwrap_or(0) + 1;
        if let Some(children) = dependents_of.get(&node) {
            for child in children.iter().copied() {
                if next_layer > layer.get(&child).copied().unwrap_or(0) {
                    layer.insert(child, next_layer);
                }
                if let Some(remaining) = indegree.get_mut(&child) {
                    *remaining = remaining.saturating_sub(1);
                    if *remaining == 0 {
                        queue.push_back(child);
                    }
                }
            }
        }
    }
    let max_layer = visible_ids
        .iter()
        .map(|id| layer.get(id).copied().unwrap_or(0))
        .max()
        .unwrap_or(0);
    let mut layers: Vec<Vec<i64>> = vec![Vec::new(); max_layer + 1];
    for id in visible_ids {
        let index = layer.get(id).copied().unwrap_or(0).min(max_layer);
        layers[index].push(*id);
    }
    let mut normalized: HashMap<i64, f32> = HashMap::new();
    for (layer_index, nodes) in layers.iter_mut().enumerate() {
        if layer_index == 0 {
            nodes.sort_by_key(|id| order.get(id).copied().unwrap_or(usize::MAX));
        } else {
            let mut scored: Vec<(f32, usize, i64)> = nodes
                .iter()
                .map(|id| {
                    let mut sum = 0.0_f32;
                    let mut count = 0_usize;
                    if let Some(prerequisites) = deps_of.get(id) {
                        for prerequisite in prerequisites {
                            if let Some(value) = normalized.get(prerequisite) {
                                sum += *value;
                                count += 1;
                            }
                        }
                    }
                    let barycenter = if count > 0 { sum / count as f32 } else { 0.5 };
                    (
                        barycenter,
                        order.get(id).copied().unwrap_or(usize::MAX),
                        *id,
                    )
                })
                .collect();
            scored.sort_by(|left, right| {
                left.0
                    .partial_cmp(&right.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| left.1.cmp(&right.1))
            });
            *nodes = scored.into_iter().map(|(_, _, id)| id).collect();
        }
        let len = nodes.len();
        for (row, id) in nodes.iter().enumerate() {
            let ratio = if len <= 1 {
                0.5
            } else {
                row as f32 / (len - 1) as f32
            };
            normalized.insert(*id, ratio);
        }
    }
    layers
}

/// Places every visible task for the chosen layout mode using the default
/// card size for every task.
pub fn layout_graph_positions(
    visible_ids: &[i64],
    dependencies: &[TodoDependency],
    mode: GraphMode,
) -> GraphPositions {
    layout_graph_positions_sized(visible_ids, dependencies, mode, &HashMap::new())
}

fn node_size(sizes: &HashMap<i64, (f32, f32)>, id: i64) -> (f32, f32) {
    sizes
        .get(&id)
        .copied()
        .filter(|(width, height)| {
            width.is_finite() && height.is_finite() && *width > 0.0 && *height > 0.0
        })
        .unwrap_or((NODE_WIDTH, NODE_HEIGHT))
}

fn boxes_overlap(first: (f32, f32, f32, f32), second: (f32, f32, f32, f32)) -> bool {
    let (ax, ay, aw, ah) = first;
    let (bx, by, bw, bh) = second;
    ax < bx + bw && ax + aw > bx && ay < by + bh && ay + ah > by
}

fn measure_tree_block(
    id: i64,
    children: &HashMap<i64, Vec<i64>>,
    sizes: &HashMap<i64, (f32, f32)>,
    metrics: &mut HashMap<i64, (f32, f32, f32)>,
) -> (f32, f32) {
    const TREE_GAP_X: f32 = 44.0;
    let (node_w, _) = node_size(sizes, id);
    let kids = children.get(&id).map(Vec::as_slice).unwrap_or(&[]);
    if kids.is_empty() {
        metrics.insert(id, (node_w, node_w / 2.0, 0.0));
        return (node_w, node_w / 2.0);
    }
    let mut cursor = 0.0_f32;
    let mut centers = Vec::with_capacity(kids.len());
    for kid in kids {
        let (child_w, child_center) = measure_tree_block(*kid, children, sizes, metrics);
        centers.push(cursor + child_center);
        cursor += child_w + TREE_GAP_X;
    }
    let children_width = (cursor - TREE_GAP_X).max(0.0);
    let parent_center = centers.iter().sum::<f32>() / centers.len() as f32;
    let left = parent_center - node_w / 2.0;
    let right = parent_center + node_w / 2.0;
    let left_overflow = (-left).max(0.0);
    let right_overflow = (right - children_width).max(0.0);
    let shift = left_overflow;
    let width = children_width + left_overflow + right_overflow;
    let center = parent_center + shift;
    metrics.insert(id, (width, center, shift));
    (width, center)
}

fn assign_tree_x(
    id: i64,
    offset: f32,
    children: &HashMap<i64, Vec<i64>>,
    sizes: &HashMap<i64, (f32, f32)>,
    metrics: &HashMap<i64, (f32, f32, f32)>,
    xs: &mut HashMap<i64, f32>,
) {
    const TREE_GAP_X: f32 = 44.0;
    let (_, center, shift) = metrics.get(&id).copied().unwrap_or((
        node_size(sizes, id).0,
        node_size(sizes, id).0 / 2.0,
        0.0,
    ));
    let (node_w, _) = node_size(sizes, id);
    xs.insert(id, offset + center - node_w / 2.0);
    if let Some(kids) = children.get(&id) {
        let mut cursor = 0.0_f32;
        for kid in kids {
            let child_w = metrics
                .get(kid)
                .map(|(width, _, _)| *width)
                .unwrap_or_else(|| node_size(sizes, *kid).0);
            assign_tree_x(
                *kid,
                offset + shift + cursor,
                children,
                sizes,
                metrics,
                xs,
            );
            cursor += child_w + TREE_GAP_X;
        }
    }
}

/// Places every visible task for the chosen layout mode, reserving each task's
/// actual card size so enlarged cards do not overlap when arranged.
pub fn layout_graph_positions_sized(
    visible_ids: &[i64],
    dependencies: &[TodoDependency],
    mode: GraphMode,
    sizes: &HashMap<i64, (f32, f32)>,
) -> GraphPositions {
    if visible_ids.is_empty() {
        return GraphPositions {
            points: Vec::new(),
            width: 0.0,
            height: 0.0,
        };
    }
    let order: HashMap<i64, usize> = visible_ids
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    let (deps_of, dependents_of) = graph_neighbors(visible_ids, dependencies);

    match mode {
        GraphMode::Horizontal => {
            let layout = layout_dependency_graph(visible_ids, dependencies);
            if layout.layer_count == 0 {
                return GraphPositions {
                    points: Vec::new(),
                    width: 0.0,
                    height: 0.0,
                };
            }
            let mut columns: Vec<Vec<&GraphPlacement>> = vec![Vec::new(); layout.layer_count];
            for placement in &layout.placements {
                if let Some(column) = columns.get_mut(placement.layer) {
                    column.push(placement);
                }
            }
            for column in &mut columns {
                column.sort_by_key(|placement| placement.row);
            }
            let column_widths: Vec<f32> = columns
                .iter()
                .map(|column| {
                    column
                        .iter()
                        .map(|placement| node_size(sizes, placement.todo_id).0)
                        .fold(0.0_f32, f32::max)
                })
                .collect();
            let column_heights: Vec<f32> = columns
                .iter()
                .map(|column| {
                    if column.is_empty() {
                        return 0.0_f32;
                    }
                    let heights: f32 = column
                        .iter()
                        .map(|placement| node_size(sizes, placement.todo_id).1)
                        .sum();
                    heights + ROW_GAP * (column.len() - 1) as f32
                })
                .collect();
            let height = column_heights.iter().copied().fold(0.0_f32, f32::max);
            let mut points = Vec::with_capacity(layout.placements.len());
            let mut x = 0.0_f32;
            for (index, column) in columns.iter().enumerate() {
                let mut y = (height - column_heights[index]) / 2.0;
                for placement in column {
                    let (_, node_h) = node_size(sizes, placement.todo_id);
                    points.push(GraphPoint {
                        todo_id: placement.todo_id,
                        x,
                        y,
                    });
                    y += node_h + ROW_GAP;
                }
                x += column_widths[index] + COLUMN_GAP;
            }
            GraphPositions {
                points,
                width: (x - COLUMN_GAP).max(0.0),
                height,
            }
        }
        GraphMode::Vertical => {
            let layers = ordered_layers(visible_ids, &deps_of, &dependents_of);
            let row_widths: Vec<f32> = layers
                .iter()
                .map(|nodes| {
                    if nodes.is_empty() {
                        return 0.0_f32;
                    }
                    let widths: f32 = nodes
                        .iter()
                        .map(|id| node_size(sizes, *id).0)
                        .sum();
                    widths + COLUMN_GAP * (nodes.len() - 1) as f32
                })
                .collect();
            let width = row_widths.iter().copied().fold(0.0_f32, f32::max);
            let row_heights: Vec<f32> = layers
                .iter()
                .map(|nodes| {
                    nodes
                        .iter()
                        .map(|id| node_size(sizes, *id).1)
                        .fold(0.0_f32, f32::max)
                })
                .collect();
            let mut points = Vec::new();
            let mut y = 0.0_f32;
            for (row, nodes) in layers.iter().enumerate() {
                let mut x = (width - row_widths[row]) / 2.0;
                for id in nodes {
                    let (node_w, _) = node_size(sizes, *id);
                    points.push(GraphPoint {
                        todo_id: *id,
                        x,
                        y,
                    });
                    x += node_w + COLUMN_GAP;
                }
                y += row_heights[row] + ROW_GAP;
            }
            let height = (y - ROW_GAP).max(0.0);
            GraphPositions {
                points,
                width,
                height,
            }
        }
        GraphMode::Tree => {
            const TREE_GAP_X: f32 = 44.0;
            const TREE_GAP_Y: f32 = 68.0;
            let layers = ordered_layers(visible_ids, &deps_of, &dependents_of);
            let mut depth: HashMap<i64, usize> = HashMap::new();
            for (index, nodes) in layers.iter().enumerate() {
                for id in nodes {
                    depth.insert(*id, index);
                }
            }
            // Each task hangs under its first prerequisite; extra prerequisites
            // become cross edges without duplicating the node.
            let mut children: HashMap<i64, Vec<i64>> =
                visible_ids.iter().map(|id| (*id, Vec::new())).collect();
            let mut has_parent: HashSet<i64> = HashSet::new();
            for id in visible_ids {
                let mut parents = deps_of.get(id).cloned().unwrap_or_default();
                parents.sort_by_key(|parent| order.get(parent).copied().unwrap_or(usize::MAX));
                if let Some(primary) = parents.first() {
                    children.entry(*primary).or_default().push(*id);
                    has_parent.insert(*id);
                }
            }
            for list in children.values_mut() {
                list.sort_by_key(|child| order.get(child).copied().unwrap_or(usize::MAX));
            }
            let roots: Vec<i64> = visible_ids
                .iter()
                .copied()
                .filter(|id| !has_parent.contains(id))
                .collect();
            let mut metrics: HashMap<i64, (f32, f32, f32)> = HashMap::new();
            for root in &roots {
                measure_tree_block(*root, &children, sizes, &mut metrics);
            }
            let mut xs: HashMap<i64, f32> = HashMap::new();
            let mut cursor = 0.0_f32;
            for root in &roots {
                let block_width = metrics
                    .get(root)
                    .map(|(width, _, _)| *width)
                    .unwrap_or_else(|| node_size(sizes, *root).0);
                assign_tree_x(*root, cursor, &children, sizes, &metrics, &mut xs);
                cursor += block_width + TREE_GAP_X;
            }
            let width = if roots.is_empty() {
                0.0
            } else {
                (cursor - TREE_GAP_X).max(0.0)
            };
            let max_depth = depth.values().copied().max().unwrap_or(0);
            let mut row_heights = vec![0.0_f32; max_depth + 1];
            for id in visible_ids {
                let d = depth.get(id).copied().unwrap_or(0);
                let height = node_size(sizes, *id).1;
                if let Some(row_height) = row_heights.get_mut(d) {
                    *row_height = row_height.max(height);
                }
            }
            let mut row_tops = vec![0.0_f32; max_depth + 1];
            let mut next_y = 0.0_f32;
            for (row, row_height) in row_heights.iter().enumerate() {
                row_tops[row] = next_y;
                next_y += *row_height + TREE_GAP_Y;
            }
            let height = row_tops[max_depth] + row_heights[max_depth];
            let points: Vec<GraphPoint> = visible_ids
                .iter()
                .map(|id| {
                    let d = depth.get(id).copied().unwrap_or(0);
                    GraphPoint {
                        todo_id: *id,
                        x: xs.get(id).copied().unwrap_or(0.0),
                        y: row_tops[d],
                    }
                })
                .collect();
            GraphPositions {
                points,
                width,
                height,
            }
        }
        GraphMode::Star => {
            let mut degree: HashMap<i64, usize> = visible_ids.iter().map(|id| (*id, 0)).collect();
            for (id, prerequisites) in &deps_of {
                if let Some(count) = degree.get_mut(id) {
                    *count += prerequisites.len();
                }
            }
            for (id, dependents) in &dependents_of {
                if let Some(count) = degree.get_mut(id) {
                    *count += dependents.len();
                }
            }
            // The best-connected task sits in the middle.
            let mut center = visible_ids[0];
            let mut best_degree = degree.get(&center).copied().unwrap_or(0);
            for id in visible_ids {
                let value = degree.get(id).copied().unwrap_or(0);
                if value > best_degree {
                    best_degree = value;
                    center = *id;
                }
            }
            let mut ring: HashMap<i64, usize> = HashMap::new();
            ring.insert(center, 0);
            let mut rings: Vec<Vec<i64>> = vec![vec![center]];
            let mut queue: VecDeque<i64> = VecDeque::from([center]);
            while let Some(node) = queue.pop_front() {
                let current = ring.get(&node).copied().unwrap_or(0);
                let mut neighbors: Vec<i64> = deps_of
                    .get(&node)
                    .into_iter()
                    .flatten()
                    .chain(dependents_of.get(&node).into_iter().flatten())
                    .copied()
                    .collect();
                neighbors.sort_by_key(|other| order.get(other).copied().unwrap_or(usize::MAX));
                neighbors.dedup();
                for other in neighbors {
                    if ring.contains_key(&other) {
                        continue;
                    }
                    ring.insert(other, current + 1);
                    if rings.len() <= current + 1 {
                        rings.push(Vec::new());
                    }
                    rings[current + 1].push(other);
                    queue.push_back(other);
                }
            }
            // Disconnected pieces share an outer ring instead of vanishing.
            let disconnected: Vec<i64> = visible_ids
                .iter()
                .copied()
                .filter(|id| !ring.contains_key(id))
                .collect();
            if !disconnected.is_empty() {
                rings.push(disconnected);
            }
            let mut positions: HashMap<i64, (f32, f32)> = HashMap::new();
            let (center_w, center_h) = node_size(sizes, center);
            positions.insert(center, (-center_w / 2.0, -center_h / 2.0));
            let mut angles: HashMap<i64, f32> = HashMap::new();
            angles.insert(center, 0.0);
            let mut previous_radius = 0.0_f32;
            let mut previous_height = center_h;
            for ring_nodes in rings.iter().skip(1) {
                let mut ordered: Vec<(f32, usize, i64)> = ring_nodes
                    .iter()
                    .map(|id| {
                        let parent_angle = deps_of
                            .get(id)
                            .into_iter()
                            .flatten()
                            .chain(dependents_of.get(id).into_iter().flatten())
                            .filter_map(|other| angles.get(other))
                            .next()
                            .copied()
                            .unwrap_or(-std::f32::consts::FRAC_PI_2);
                        (
                            parent_angle,
                            order.get(id).copied().unwrap_or(usize::MAX),
                            *id,
                        )
                    })
                    .collect();
                ordered.sort_by(|left, right| {
                    left.0
                        .partial_cmp(&right.0)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| left.1.cmp(&right.1))
                });
                let count = ordered.len() as f32;
                let max_dim = ring_nodes
                    .iter()
                    .map(|id| {
                        let (width, height) = node_size(sizes, *id);
                        width.max(height)
                    })
                    .fold(0.0_f32, f32::max);
                let circumference_radius =
                    count * (max_dim + 40.0) / (2.0 * std::f32::consts::PI);
                let ring_height = ring_nodes
                    .iter()
                    .map(|id| node_size(sizes, *id).1)
                    .fold(0.0_f32, f32::max);
                let mut radius = (previous_radius
                    + previous_height / 2.0
                    + ring_height / 2.0
                    + 150.0)
                    .max(circumference_radius);
                loop {
                    let candidate: Vec<(i64, f32, f32)> = ordered
                        .iter()
                        .enumerate()
                        .map(|(slot, (_, _, id))| {
                            let angle = -std::f32::consts::FRAC_PI_2
                                + std::f32::consts::TAU * slot as f32 / count;
                            let (width, height) = node_size(sizes, *id);
                            (
                                *id,
                                radius * angle.cos() - width / 2.0,
                                radius * angle.sin() - height / 2.0,
                            )
                        })
                        .collect();
                    let mut overlap = false;
                    'check: for (index, (id, x, y)) in candidate.iter().enumerate() {
                        let (width, height) = node_size(sizes, *id);
                        let box_rect = (*x, *y, width, height);
                        for (other_id, (other_x, other_y)) in &positions {
                            let (other_w, other_h) = node_size(sizes, *other_id);
                            if boxes_overlap(box_rect, (*other_x, *other_y, other_w, other_h)) {
                                overlap = true;
                                break 'check;
                            }
                        }
                        for (other_id, other_x, other_y) in candidate.iter().skip(index + 1) {
                            let (other_w, other_h) = node_size(sizes, *other_id);
                            if boxes_overlap(box_rect, (*other_x, *other_y, other_w, other_h)) {
                                overlap = true;
                                break 'check;
                            }
                        }
                    }
                    if overlap {
                        radius += 24.0;
                        continue;
                    }
                    for (slot, (_, _, id)) in ordered.iter().enumerate() {
                        let angle = -std::f32::consts::FRAC_PI_2
                            + std::f32::consts::TAU * slot as f32 / count;
                        angles.insert(*id, angle);
                        let (width, height) = node_size(sizes, *id);
                        let cx = radius * angle.cos();
                        let cy = radius * angle.sin();
                        positions.insert(*id, (cx - width / 2.0, cy - height / 2.0));
                    }
                    previous_radius = radius;
                    previous_height = ring_height;
                    break;
                }
            }
            let min_x = positions
                .values()
                .map(|(x, _)| *x)
                .fold(f32::INFINITY, f32::min);
            let min_y = positions
                .values()
                .map(|(_, y)| *y)
                .fold(f32::INFINITY, f32::min);
            let max_x = positions
                .iter()
                .map(|(id, (x, _))| *x + node_size(sizes, *id).0)
                .fold(f32::NEG_INFINITY, f32::max);
            let max_y = positions
                .iter()
                .map(|(id, (_, y))| *y + node_size(sizes, *id).1)
                .fold(f32::NEG_INFINITY, f32::max);
            let points: Vec<GraphPoint> = visible_ids
                .iter()
                .map(|id| {
                    let (x, y) = positions.get(id).copied().unwrap_or((0.0, 0.0));
                    GraphPoint {
                        todo_id: *id,
                        x: x - min_x,
                        y: y - min_y,
                    }
                })
                .collect();
            GraphPositions {
                points,
                width: max_x - min_x,
                height: max_y - min_y,
            }
        }
    }
}

/// Clearance kept between an automatically routed dependency line and the
/// border of every task card.
pub const ROUTE_CLEARANCE: f32 = 10.0;

/// Axis-aligned rectangle of a drawn graph node (a task card or an external
/// project node), in canvas coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RouteBox {
    pub id: i64,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RouteSide {
    Left,
    Right,
    Top,
    Bottom,
}

impl RouteSide {
    const ALL: [RouteSide; 4] = [
        RouteSide::Right,
        RouteSide::Left,
        RouteSide::Bottom,
        RouteSide::Top,
    ];

    fn normal(self) -> (f32, f32) {
        match self {
            RouteSide::Left => (-1.0, 0.0),
            RouteSide::Right => (1.0, 0.0),
            RouteSide::Top => (0.0, -1.0),
            RouteSide::Bottom => (0.0, 1.0),
        }
    }

    fn border(self, b: RouteBox) -> (f32, f32) {
        match self {
            RouteSide::Left => (b.x, b.y + b.height / 2.0),
            RouteSide::Right => (b.x + b.width, b.y + b.height / 2.0),
            RouteSide::Top => (b.x + b.width / 2.0, b.y),
            RouteSide::Bottom => (b.x + b.width / 2.0, b.y + b.height),
        }
    }

    fn port(self, b: RouteBox) -> (f32, f32) {
        let (nx, ny) = self.normal();
        let (x, y) = self.border(b);
        (x + nx * ROUTE_CLEARANCE, y + ny * ROUTE_CLEARANCE)
    }
}

type InflatedBox = (i64, f32, f32, f32, f32);

fn inside_inflated(point: (f32, f32), box_rect: InflatedBox) -> bool {
    let (_, x, y, width, height) = box_rect;
    let eps = 0.01;
    point.0 > x + eps
        && point.0 < x + width - eps
        && point.1 > y + eps
        && point.1 < y + height - eps
}

fn sorted_unique(mut coords: Vec<f32>) -> Vec<f32> {
    coords.sort_by(|a, b| a.total_cmp(b));
    let mut result = Vec::with_capacity(coords.len());
    for value in coords {
        if !value.is_finite() {
            continue;
        }
        if result.last().is_none_or(|&last| value - last >= 0.5) {
            result.push(value);
        }
    }
    result
}

fn grid_index(coords: &[f32], value: f32) -> Option<usize> {
    coords.iter().position(|&coord| (coord - value).abs() < 0.5)
}

/// Sparse orthogonal grid whose lines run along every card's inflated border
/// and center. Segments running strictly inside any inflated card are blocked,
/// while segments along the clearance boundary stay open.
struct RouteGrid {
    xs: Vec<f32>,
    ys: Vec<f32>,
    /// Segment from `(ix, iy)` to `(ix + 1, iy)`.
    blocked_right: Vec<bool>,
    /// Segment from `(ix, iy)` to `(ix, iy + 1)`.
    blocked_down: Vec<bool>,
    inflated: Vec<InflatedBox>,
}

impl RouteGrid {
    fn new(boxes: &[RouteBox]) -> Self {
        let c = ROUTE_CLEARANCE;
        let mut xs = Vec::with_capacity(boxes.len() * 3);
        let mut ys = Vec::with_capacity(boxes.len() * 3);
        let mut inflated = Vec::with_capacity(boxes.len());
        for b in boxes {
            xs.push(b.x - c);
            xs.push(b.x + b.width / 2.0);
            xs.push(b.x + b.width + c);
            ys.push(b.y - c);
            ys.push(b.y + b.height / 2.0);
            ys.push(b.y + b.height + c);
            inflated.push((b.id, b.x - c, b.y - c, b.width + 2.0 * c, b.height + 2.0 * c));
        }
        let xs = sorted_unique(xs);
        let ys = sorted_unique(ys);
        let nx = xs.len();
        let ny = ys.len();
        if nx < 2 || ny < 2 {
            return RouteGrid {
                xs,
                ys,
                blocked_right: Vec::new(),
                blocked_down: Vec::new(),
                inflated,
            };
        }
        let eps = 0.01;
        let mut blocked_right = vec![false; (nx.saturating_sub(1)) * ny];
        let mut blocked_down = vec![false; nx * (ny.saturating_sub(1))];
        for (iy, &y) in ys.iter().enumerate() {
            for ix in 0..nx.saturating_sub(1) {
                let (x1, x2) = (xs[ix], xs[ix + 1]);
                blocked_right[iy * (nx - 1) + ix] = inflated.iter().any(|&(_, ox, oy, ow, oh)| {
                    y > oy + eps && y < oy + oh - eps && x2 > ox + eps && x1 < ox + ow - eps
                });
            }
        }
        for (ix, &x) in xs.iter().enumerate() {
            for iy in 0..ny.saturating_sub(1) {
                let (y1, y2) = (ys[iy], ys[iy + 1]);
                blocked_down[iy * nx + ix] = inflated.iter().any(|&(_, ox, oy, ow, oh)| {
                    x > ox + eps && x < ox + ow - eps && y2 > oy + eps && y1 < oy + oh - eps
                });
            }
        }
        RouteGrid {
            xs,
            ys,
            blocked_right,
            blocked_down,
            inflated,
        }
    }

    fn port_available(&self, side: RouteSide, b: RouteBox) -> bool {
        let port = side.port(b);
        !self
            .inflated
            .iter()
            .any(|&obstacle| obstacle.0 != b.id && inside_inflated(port, obstacle))
    }

    /// Finds the lowest-cost orthogonal path between two grid points using A*
    /// with a bend penalty. Cost ties are broken deterministically by cell id.
    fn search(&self, start: (usize, usize), goal: (usize, usize)) -> Option<Vec<(f32, f32)>> {
        let nx = self.xs.len();
        let ny = self.ys.len();
        if nx == 0 || ny == 0 {
            return None;
        }
        const TURN_PENALTY: f32 = 24.0;
        let goal_point = (self.xs[goal.0], self.ys[goal.1]);
        let heuristic = |ix: usize, iy: usize| {
            (self.xs[ix] - goal_point.0).abs() + (self.ys[iy] - goal_point.1).abs()
        };
        let cell_count = nx * ny;
        let mut costs = vec![f32::INFINITY; cell_count * 3];
        let mut parents = vec![usize::MAX; cell_count * 3];
        let start_state = (start.1 * nx + start.0) * 3;
        let goal_cell = goal.1 * nx + goal.0;
        costs[start_state] = 0.0;
        let mut open = BinaryHeap::new();
        open.push(Reverse((Cost(heuristic(start.0, start.1)), start_state)));

        let mut found = None;
        while let Some(Reverse((_, state))) = open.pop() {
            let cell = state / 3;
            let dir = state % 3;
            let current_cost = costs[state];
            if current_cost.is_infinite() {
                continue;
            }
            if cell == goal_cell {
                found = Some(state);
                break;
            }
            let ix = cell % nx;
            let iy = cell / nx;
            let mut neighbors = Vec::with_capacity(4);
            if ix + 1 < nx && !self.blocked_right[iy * (nx - 1) + ix] {
                neighbors.push(((ix + 1, iy), 1));
            }
            if ix > 0 && !self.blocked_right[iy * (nx - 1) + ix - 1] {
                neighbors.push(((ix - 1, iy), 1));
            }
            if iy + 1 < ny && !self.blocked_down[iy * nx + ix] {
                neighbors.push(((ix, iy + 1), 2));
            }
            if iy > 0 && !self.blocked_down[(iy - 1) * nx + ix] {
                neighbors.push(((ix, iy - 1), 2));
            }
            for ((next_ix, next_iy), next_dir) in neighbors {
                let step =
                    (self.xs[next_ix] - self.xs[ix]).abs() + (self.ys[next_iy] - self.ys[iy]).abs();
                let turn = if dir != 0 && dir != next_dir {
                    TURN_PENALTY
                } else {
                    0.0
                };
                let next_cost = current_cost + step + turn;
                let next_state = (next_iy * nx + next_ix) * 3 + next_dir;
                if next_cost + 1e-3 < costs[next_state] {
                    costs[next_state] = next_cost;
                    parents[next_state] = state;
                    open.push(Reverse((
                        Cost(next_cost + heuristic(next_ix, next_iy)),
                        next_state,
                    )));
                }
            }
        }
        let Some(mut state) = found else {
            return None;
        };
        let mut points = Vec::new();
        loop {
            let cell = state / 3;
            points.push((self.xs[cell % nx], self.ys[cell / nx]));
            let parent = parents[state];
            if parent == usize::MAX {
                break;
            }
            state = parent;
        }
        points.reverse();
        Some(points)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Cost(f32);

impl Eq for Cost {}

impl PartialOrd for Cost {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Cost {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

fn simplify_polyline(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut compact: Vec<(f32, f32)> = Vec::with_capacity(points.len());
    for &point in points {
        if let Some(&last) = compact.last() {
            if (point.0 - last.0).abs() < 0.5 && (point.1 - last.1).abs() < 0.5 {
                continue;
            }
        }
        compact.push(point);
    }
    let mut result = Vec::with_capacity(compact.len());
    for (index, &point) in compact.iter().enumerate() {
        if index == 0 || index + 1 == compact.len() {
            result.push(point);
            continue;
        }
        let previous = compact[index - 1];
        let next = compact[index + 1];
        let cross = (point.0 - previous.0) * (next.1 - point.1)
            - (point.1 - previous.1) * (next.0 - point.0);
        if cross.abs() > 0.1 {
            result.push(point);
        }
    }
    result
}

fn route_side_pairs(from: RouteBox, to: RouteBox) -> Vec<(RouteSide, RouteSide)> {
    let dx = (to.x + to.width / 2.0) - (from.x + from.width / 2.0);
    let dy = (to.y + to.height / 2.0) - (from.y + from.height / 2.0);
    let mut pairs = Vec::with_capacity(16);
    for &from_side in &RouteSide::ALL {
        for &to_side in &RouteSide::ALL {
            let from_normal = from_side.normal();
            let to_normal = to_side.normal();
            let aligned = (from_normal.0 * dx + from_normal.1 * dy > 0.0) as usize
                + (to_normal.0 * dx + to_normal.1 * dy < 0.0) as usize;
            let away = 2 - aligned;
            let first = from_side.port(from);
            let last = to_side.port(to);
            let span = (first.0 - last.0).abs() + (first.1 - last.1).abs();
            pairs.push((away, span, from_side, to_side));
        }
    }
    pairs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    pairs
        .into_iter()
        .map(|(_, _, from_side, to_side)| (from_side, to_side))
        .collect()
}

/// Routes every `(edge_key, from_id, to_id)` against the same set of cards,
/// returning bend points. Points are in canvas coordinates: the first sits
/// just outside `from_id`'s border along its exit normal, and the last just
/// outside `to_id`'s border along its entry normal. A clear direct line still
/// receives one default bend point so every routed connector has a handle.
pub fn route_all_edge_bends(
    edges: &[(String, i64, i64)],
    boxes: &[RouteBox],
) -> HashMap<String, Vec<(f32, f32)>> {
    let mut result = HashMap::new();
    if edges.is_empty() || boxes.len() < 2 {
        return result;
    }
    let by_id: HashMap<i64, RouteBox> = boxes.iter().map(|b| (b.id, *b)).collect();
    let grid = RouteGrid::new(boxes);
    for (key, from_id, to_id) in edges {
        let (Some(&from), Some(&to)) = (by_id.get(from_id), by_id.get(to_id)) else {
            continue;
        };
        if from_id == to_id {
            continue;
        }
        let mut bends = Vec::new();
        for (from_side, to_side) in route_side_pairs(from, to) {
            if !grid.port_available(from_side, from) || !grid.port_available(to_side, to) {
                continue;
            }
            let (Some(start_ix), Some(goal_ix)) = (
                grid_index(&grid.xs, from_side.port(from).0),
                grid_index(&grid.xs, to_side.port(to).0),
            ) else {
                continue;
            };
            let (Some(start_iy), Some(goal_iy)) = (
                grid_index(&grid.ys, from_side.port(from).1),
                grid_index(&grid.ys, to_side.port(to).1),
            ) else {
                continue;
            };
            let Some(path) = grid.search((start_ix, start_iy), (goal_ix, goal_iy)) else {
                continue;
            };
            let mut full = Vec::with_capacity(path.len() + 2);
            full.push(from_side.border(from));
            full.extend(path);
            full.push(to_side.border(to));
            let simplified = simplify_polyline(&full);
            bends = if simplified.len() <= 2 {
                match (simplified.first(), simplified.last()) {
                    (Some(first), Some(last)) => vec![(
                        (first.0 + last.0) / 2.0,
                        (first.1 + last.1) / 2.0,
                    )],
                    _ => Vec::new(),
                }
            } else {
                simplified[1..simplified.len() - 1].to_vec()
            };
            break;
        }
        result.insert(key.clone(), bends);
    }
    result
}

/// Finds an obstacle-free list of bend points between two nodes.
pub fn route_edge_bends(from_id: i64, to_id: i64, boxes: &[RouteBox]) -> Vec<(f32, f32)> {
    let mut routes = route_all_edge_bends(&[("edge".to_string(), from_id, to_id)], boxes);
    routes.remove("edge").unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Priority, INBOX_LIST_ID};

    fn edge(todo_id: i64, depends_on_id: i64) -> TodoDependency {
        TodoDependency {
            todo_id,
            depends_on_id,
        }
    }

    fn todo(id: i64, title: &str, completed: bool) -> Todo {
        Todo {
            id,
            title: title.to_string(),
            notes: String::new(),
            completed,
            priority: Priority::Medium,
            due_date: None,
            risk_date: None,
            external: false,
            progress: 0,
            list_id: INBOX_LIST_ID,
            created_at: id,
            updated_at: id,
            completed_at: completed.then_some(id),
        }
    }

    #[test]
    fn critical_path_returns_the_longest_chain() {
        let ids = vec![1, 2, 3, 4, 5, 6];
        let edges = vec![
            edge(2, 1),
            edge(3, 2),
            edge(4, 3),
            edge(5, 4),
            edge(6, 5),
            edge(3, 1),
        ];
        let path = critical_path(&ids, &edges);
        assert_eq!(path.todo_ids, vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(path.length, 6);
    }

    #[test]
    fn critical_path_is_deterministic_and_ignores_hidden_edges() {
        let ids = vec![1, 2, 3, 4, 5, 6];
        let edges = vec![edge(2, 1), edge(3, 2), edge(5, 4), edge(6, 5), edge(9, 1)];
        let path = critical_path(&ids, &edges);
        assert_eq!(path.todo_ids, vec![1, 2, 3]);
        assert_eq!(path.length, 3);
        assert_eq!(critical_path(&ids, &[]), CriticalPath::default());
        assert_eq!(critical_path(&[7], &[]), CriticalPath::default());
    }

    #[test]
    fn rejects_self_missing_and_cyclic_dependencies() {
        let ids: BTreeSet<i64> = [1, 2, 3].into_iter().collect();
        let existing = vec![edge(2, 1)]; // task 2 depends on task 1

        assert_eq!(
            validate_dependency_ids(2, &[1, 1], &existing, &ids).unwrap(),
            vec![1]
        );
        assert!(validate_dependency_ids(1, &[1], &existing, &ids).is_err());
        assert!(validate_dependency_ids(2, &[99], &existing, &ids).is_err());

        // 1 -> 2 would close the loop 1 -> 2 -> 1.
        assert!(would_create_cycle(1, 2, &existing));
        assert!(validate_dependency_ids(1, &[2], &existing, &ids).is_err());

        // A longer chain 3 -> 2 -> 1 must not allow 1 -> 3.
        let chain = vec![edge(3, 2), edge(2, 1)];
        assert!(would_create_cycle(1, 3, &chain));
        assert!(validate_dependency_ids(1, &[3], &chain, &ids).is_err());

        // Replacing a task's own prerequisites is allowed when no cycle forms.
        assert_eq!(
            validate_dependency_ids(2, &[3], &existing, &ids).unwrap(),
            vec![3]
        );
    }

    #[test]
    fn computes_blockers_dependents_and_transitive_relations() {
        // 3 depends on 2, 2 depends on 1; 4 also depends on 1.
        let todos = vec![
            todo(1, "设计", false),
            todo(2, "实现", false),
            todo(3, "发布", false),
            todo(4, "文档", true),
        ];
        let deps = vec![edge(3, 2), edge(2, 1), edge(4, 1)];

        assert_eq!(direct_dependencies(2, &deps), vec![1]);
        assert_eq!(direct_dependents(1, &deps), vec![2, 4]);
        assert_eq!(completion_blockers(3, &todos, &deps), vec![2]);
        assert_eq!(completion_blockers(2, &todos, &deps), vec![1]);
        assert!(completion_blockers(1, &todos, &deps).is_empty());
        assert_eq!(completed_dependents(1, &todos, &deps), vec![4]);
        assert!(completed_dependents(2, &todos, &deps).is_empty());

        let ancestors: Vec<i64> = dependency_ancestors(3, &deps).into_iter().collect();
        assert_eq!(ancestors, vec![1, 2]);
        let descendants: Vec<i64> = dependency_descendants(1, &deps).into_iter().collect();
        assert_eq!(descendants, vec![2, 3, 4]);
        assert!(dependency_ancestors(1, &deps).is_empty());
        assert!(dependency_descendants(4, &deps).is_empty());
    }

    #[test]
    fn counts_involved_tasks_and_valid_edges() {
        let todos = vec![
            todo(1, "a", false),
            todo(2, "b", false),
            todo(3, "c", false),
        ];
        let deps = vec![edge(2, 1), edge(3, 2), edge(1, 1), edge(99, 1), edge(1, 2)];
        // The self edge and the edge touching missing task 99 are ignored.
        let stats = graph_stats(&todos, &deps);
        assert_eq!(
            stats,
            GraphStats {
                involved_tasks: 3,
                edge_count: 3
            }
        );
        let ids: Vec<i64> = involved_task_ids(&deps).into_iter().collect();
        assert_eq!(ids, vec![1, 2, 3, 99]);
    }

    #[test]
    fn lays_out_chains_diamonds_and_parallel_components() {
        // Chain: 3 -> 2 -> 1 (1 is the root prerequisite).
        let visible = vec![3, 2, 1];
        let deps = vec![edge(3, 2), edge(2, 1)];
        let layout = layout_dependency_graph(&visible, &deps);
        assert_eq!(layout.layer_count, 3);
        assert_eq!(layout.max_rows, 1);
        let layer_of = |id: i64| {
            layout
                .placements
                .iter()
                .find(|p| p.todo_id == id)
                .unwrap()
                .layer
        };
        assert_eq!((layer_of(1), layer_of(2), layer_of(3)), (0, 1, 2));
        assert!(layout.placements.iter().all(|p| p.y_slot == 0.0));

        // Diamond: 4 depends on 2 and 3; both depend on 1.
        let visible = vec![1, 2, 3, 4];
        let deps = vec![edge(4, 2), edge(4, 3), edge(2, 1), edge(3, 1)];
        let layout = layout_dependency_graph(&visible, &deps);
        assert_eq!(layout.layer_count, 3);
        assert_eq!(layout.max_rows, 2);
        let placement = |id: i64| {
            layout
                .placements
                .iter()
                .find(|p| p.todo_id == id)
                .unwrap()
                .clone()
        };
        assert_eq!(placement(1).layer, 0);
        assert_eq!(placement(4).layer, 2);
        assert_eq!(placement(1).y_slot, 0.5);
        assert_eq!(placement(4).y_slot, 0.5);
        assert_eq!(placement(2).y_slot, 0.0);
        assert_eq!(placement(3).y_slot, 1.0);

        // Two disconnected chains land side by side in two columns.
        let visible = vec![1, 2, 3, 4];
        let deps = vec![edge(2, 1), edge(4, 3)];
        let layout = layout_dependency_graph(&visible, &deps);
        assert_eq!(layout.layer_count, 2);
        assert_eq!(layout.max_rows, 2);
        let y: HashMap<i64, f32> = layout
            .placements
            .iter()
            .map(|p| (p.todo_id, p.y_slot))
            .collect();
        assert_eq!(y[&1], 0.0);
        assert_eq!(y[&3], 1.0);
        assert_eq!(y[&2], 0.0);
        assert_eq!(y[&4], 1.0);

        // Hidden endpoints simply drop their edges.
        let layout = layout_dependency_graph(&[2], &deps);
        assert_eq!(layout.placements.len(), 1);
        assert_eq!(layout.placements[0].layer, 0);
        assert!(layout_dependency_graph(&[], &deps).placements.is_empty());
    }

    #[test]
    fn wraps_wide_layers_into_a_grid_instead_of_one_tall_column() {
        // Nine independent roots used to stack in a single 9-node column.
        let ids: Vec<i64> = (1..=9).collect();
        let layout = layout_dependency_graph(&ids, &[]);
        assert_eq!(layout.layer_count, 3);
        assert_eq!(layout.max_rows, 3);
        let mut per_column: HashMap<usize, Vec<f32>> = HashMap::new();
        for placement in &layout.placements {
            per_column
                .entry(placement.layer)
                .or_default()
                .push(placement.y_slot);
        }
        assert_eq!(per_column.len(), 3);
        for column in 0..3 {
            let slots = per_column.get(&column).unwrap();
            assert_eq!(slots.len(), 3);
            // Distinct, evenly spaced rows inside each column.
            assert!(slots.windows(2).all(|pair| pair[1] - pair[0] == 1.0));
        }
        // Every task has exactly one position.
        assert_eq!(layout.placements.len(), 9);

        // A layered graph keeps every drawn column of a layer to the right of
        // the previous layer, so edges still flow left to right.
        let ids = vec![1, 2, 3, 4, 5];
        let deps = vec![edge(4, 1), edge(5, 1)];
        let layout = layout_dependency_graph(&ids, &deps);
        let layer_of = |id: i64| {
            layout
                .placements
                .iter()
                .find(|p| p.todo_id == id)
                .unwrap()
                .layer
        };
        assert!(layer_of(1) < layer_of(4));
        assert!(layer_of(1) < layer_of(5));
        // Tasks with no prerequisites remain in the first column.
        assert_eq!(layer_of(1), layer_of(2));
        assert_eq!(layer_of(2), layer_of(3));
    }
    #[test]
    fn project_scope_keeps_only_internal_tasks_and_edges() {
        let mut a = todo(1, "a", true);
        a.list_id = 2;
        let mut b = todo(2, "b", false);
        b.list_id = 2;
        let mut c = todo(3, "c", false);
        c.list_id = 3;
        let mut d = todo(4, "d", false);
        d.list_id = 2;
        let todos = vec![a, b, c, d];
        // 2 -> 1 (inside project 2), 2 -> 3 (cross project), 4 -> 2 (inside).
        let deps = vec![edge(2, 1), edge(2, 3), edge(4, 2)];
        let (scoped, scoped_edges) = project_graph_scope(&todos, &deps, 2);
        let ids: Vec<i64> = scoped.iter().map(|todo| todo.id).collect();
        assert_eq!(ids, vec![1, 2, 4]);
        assert_eq!(
            scoped_edges,
            vec![edge(2, 1), edge(4, 2)],
            "only edges with both ends in the project survive"
        );

        let (scoped, scoped_edges) = project_graph_scope(&todos, &deps, 3);
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].id, 3);
        assert!(scoped_edges.is_empty());

        let (scoped, scoped_edges) = project_graph_scope(&todos, &deps, 99);
        assert!(scoped.is_empty());
        assert!(scoped_edges.is_empty());
    }

    fn no_overlap(positions: &GraphPositions) {
        for (i, left) in positions.points.iter().enumerate() {
            for right in positions.points.iter().skip(i + 1) {
                let overlap_x = (left.x - right.x).abs() < NODE_WIDTH - 0.5;
                let overlap_y = (left.y - right.y).abs() < NODE_HEIGHT - 0.5;
                assert!(
                    !(overlap_x && overlap_y),
                    "nodes {} and {} overlap: {:?} {:?}",
                    left.todo_id,
                    right.todo_id,
                    left,
                    right
                );
            }
        }
    }

    #[test]
    fn layout_modes_place_every_task_without_overlap() {
        let ids = vec![1, 2, 3, 4, 5, 6];
        let edges = vec![edge(2, 1), edge(3, 1), edge(4, 2), edge(4, 3), edge(5, 4)];
        for mode in GraphMode::ALL {
            let positions = layout_graph_positions(&ids, &edges, mode);
            assert_eq!(positions.points.len(), ids.len(), "{mode:?}");
            assert!(positions.width > 0.0 && positions.height > 0.0, "{mode:?}");
            no_overlap(&positions);
            for point in &positions.points {
                assert!(point.x >= -0.01 && point.y >= -0.01, "{mode:?} {:?}", point);
                assert!(point.x + NODE_WIDTH <= positions.width + 0.01, "{mode:?}");
                assert!(point.y + NODE_HEIGHT <= positions.height + 0.01, "{mode:?}");
            }
        }
    }

    #[test]
    fn vertical_layout_stacks_layers_top_to_bottom() {
        let ids = vec![1, 2, 3];
        let edges = vec![edge(2, 1), edge(3, 2)];
        let positions = layout_graph_positions(&ids, &edges, GraphMode::Vertical);
        let find = |id: i64| positions.points.iter().find(|p| p.todo_id == id).unwrap();
        assert!(find(1).y < find(2).y && find(2).y < find(3).y);
        assert_eq!(find(1).x, find(2).x);
        assert_eq!(find(2).x, find(3).x);
    }

    #[test]
    fn tree_layout_centers_parents_over_children() {
        let ids = vec![1, 2, 3, 4];
        let edges = vec![edge(2, 1), edge(3, 1), edge(4, 2)];
        let positions = layout_graph_positions(&ids, &edges, GraphMode::Tree);
        let find = |id: i64| positions.points.iter().find(|p| p.todo_id == id).unwrap();
        assert!(find(1).y < find(2).y && find(2).y < find(4).y);
        assert_eq!(find(2).y, find(3).y);
        // Root sits between its two children; task 4 hangs directly under 2.
        assert!((find(1).x - (find(2).x + find(3).x) / 2.0).abs() < 0.01);
        assert_eq!(find(4).x, find(2).x);
    }

    #[test]
    fn star_layout_puts_the_best_connected_task_in_the_center() {
        let ids = vec![1, 2, 3, 4, 5];
        let edges = vec![edge(2, 1), edge(3, 1), edge(4, 1), edge(5, 2)];
        let positions = layout_graph_positions(&ids, &edges, GraphMode::Star);
        let find = |id: i64| positions.points.iter().find(|p| p.todo_id == id).unwrap();
        let center = find(1);
        let center_pt = (center.x + NODE_WIDTH / 2.0, center.y + NODE_HEIGHT / 2.0);
        // Task 1 has the most connections, so it sits nearest the middle.
        let distance = |id: i64| {
            let p = find(id);
            let dx = p.x + NODE_WIDTH / 2.0 - center_pt.0;
            let dy = p.y + NODE_HEIGHT / 2.0 - center_pt.1;
            (dx * dx + dy * dy).sqrt()
        };
        assert!(distance(2) > 100.0 && distance(3) > 100.0 && distance(4) > 100.0);
        assert!(distance(5) > distance(2));
        assert_eq!(positions.points.len(), 5);
        no_overlap(&positions);
    }

    #[test]
    fn star_layout_keeps_disconnected_pieces_visible() {
        let ids = vec![1, 2, 3, 4];
        let edges = vec![edge(2, 1), edge(4, 3)];
        let positions = layout_graph_positions(&ids, &edges, GraphMode::Star);
        assert_eq!(positions.points.len(), 4);
        no_overlap(&positions);
    }

    fn todo_in(id: i64, list_id: i64) -> Todo {
        let mut item = todo(id, "task", false);
        item.list_id = list_id;
        item
    }

    #[test]
    fn external_links_group_prerequisites_by_project() {
        let current = vec![todo_in(1, 10), todo_in(2, 10)];
        let all = vec![
            todo_in(1, 10),
            todo_in(2, 10),
            todo_in(20, 11),
            todo_in(21, 11),
            todo_in(30, 12),
        ];
        let edges = vec![edge(1, 20), edge(1, 21), edge(2, 20), edge(2, 30)];
        let links = external_project_links(&current, &all, &edges, 10);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].project_id, 11);
        assert_eq!(links[0].waiting, vec![1, 2]);
        assert_eq!(links[0].prerequisites, vec![20, 21]);
        assert_eq!(links[0].links, vec![(1, vec![20, 21]), (2, vec![20])]);
        assert_eq!(links[1].project_id, 12);
        assert_eq!(links[1].waiting, vec![2]);
        assert_eq!(links[1].prerequisites, vec![30]);
    }

    #[test]
    fn external_links_ignore_same_project_and_missing_prerequisites() {
        let current = vec![todo_in(1, 10)];
        let all = vec![todo_in(1, 10), todo_in(2, 10)];
        let edges = vec![edge(1, 2), edge(1, 99)];
        assert!(external_project_links(&current, &all, &edges, 10).is_empty());
    }

    #[test]
    fn external_links_are_unique_and_scoped_to_the_project() {
        let current = vec![todo_in(1, 10)];
        let all = vec![todo_in(1, 10), todo_in(20, 11), todo_in(40, 13)];
        let edges = vec![edge(1, 20), edge(1, 20), edge(40, 20)];
        let links = external_project_links(&current, &all, &edges, 10);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].project_id, 11);
        assert_eq!(links[0].waiting, vec![1]);
        assert_eq!(links[0].prerequisites, vec![20]);
    }
    fn layout_with_sizes_no_overlap(sizes: &HashMap<i64, (f32, f32)>, positions: &GraphPositions) {
        for (i, left) in positions.points.iter().enumerate() {
            let (left_w, left_h) = sizes
                .get(&left.todo_id)
                .copied()
                .unwrap_or((NODE_WIDTH, NODE_HEIGHT));
            assert!(left.x >= -0.01 && left.y >= -0.01, "{left:?}");
            assert!(
                left.x + left_w <= positions.width + 0.1,
                "{left:?} width {}",
                positions.width
            );
            assert!(
                left.y + left_h <= positions.height + 0.1,
                "{left:?} height {}",
                positions.height
            );
            for right in positions.points.iter().skip(i + 1) {
                let (right_w, right_h) = sizes
                    .get(&right.todo_id)
                    .copied()
                    .unwrap_or((NODE_WIDTH, NODE_HEIGHT));
                let overlap_x = left.x < right.x + right_w - 0.5
                    && left.x + left_w > right.x + 0.5;
                let overlap_y = left.y < right.y + right_h - 0.5
                    && left.y + left_h > right.y + 0.5;
                assert!(
                    !(overlap_x && overlap_y),
                    "nodes {} and {} overlap: {:?} {:?}",
                    left.todo_id,
                    right.todo_id,
                    left,
                    right
                );
            }
        }
    }

    #[test]
    fn layout_modes_reserve_enlarged_card_sizes_without_overlap() {
        let ids = vec![1, 2, 3, 4, 5, 6];
        let edges = vec![
            edge(2, 1),
            edge(3, 1),
            edge(4, 2),
            edge(4, 3),
            edge(5, 4),
            edge(6, 1),
        ];
        let mut sizes = HashMap::new();
        sizes.insert(1, (460.0, 270.0));
        sizes.insert(2, (260.0, 190.0));
        sizes.insert(3, (390.0, 150.0));
        sizes.insert(4, (520.0, 410.0));
        sizes.insert(5, (300.0, 230.0));
        sizes.insert(6, (280.0, 180.0));
        for mode in GraphMode::ALL {
            let positions = layout_graph_positions_sized(&ids, &edges, mode, &sizes);
            assert_eq!(positions.points.len(), ids.len(), "{mode:?}");
            layout_with_sizes_no_overlap(&sizes, &positions);
            let default = layout_graph_positions(&ids, &edges, mode);
            assert!(
                positions.width > default.width || positions.height > default.height,
                "{mode:?} did not account for enlarged cards"
            );
        }
    }

    #[test]
    fn tree_layout_keeps_wide_parent_centered_and_inside_canvas() {
        let ids = vec![1, 2, 3, 4];
        let edges = vec![edge(2, 1), edge(3, 1), edge(4, 2)];
        let mut sizes = HashMap::new();
        sizes.insert(1, (500.0, 220.0));
        sizes.insert(2, (240.0, 180.0));
        sizes.insert(3, (320.0, 140.0));
        sizes.insert(4, (240.0, 180.0));
        let positions = layout_graph_positions_sized(&ids, &edges, GraphMode::Tree, &sizes);
        layout_with_sizes_no_overlap(&sizes, &positions);
        let find = |id: i64| positions.points.iter().find(|p| p.todo_id == id).unwrap();
        let center_of = |id: i64| find(id).x + sizes[&id].0 / 2.0;
        assert!((center_of(1) - (center_of(2) + center_of(3)) / 2.0).abs() < 0.01);
        assert_eq!(find(4).x, find(2).x);
    }

    #[test]
    fn star_layout_spreads_rings_for_large_cards() {
        let ids = vec![1, 2, 3, 4, 5, 6];
        let edges = vec![edge(2, 1), edge(3, 1), edge(4, 1), edge(5, 1), edge(6, 5)];
        let mut sizes = HashMap::new();
        sizes.insert(1, (470.0, 300.0));
        sizes.insert(2, (360.0, 240.0));
        sizes.insert(3, (300.0, 400.0));
        sizes.insert(4, (430.0, 180.0));
        sizes.insert(5, (340.0, 260.0));
        sizes.insert(6, (280.0, 210.0));
        let positions = layout_graph_positions_sized(&ids, &edges, GraphMode::Star, &sizes);
        layout_with_sizes_no_overlap(&sizes, &positions);
    }

    fn route_box(id: i64, x: f32, y: f32, width: f32, height: f32) -> RouteBox {
        RouteBox {
            id,
            x,
            y,
            width,
            height,
        }
    }

    fn segment_hits_box(a: (f32, f32), b: (f32, f32), box_rect: RouteBox) -> bool {
        let x1 = a.0.min(b.0);
        let x2 = a.0.max(b.0);
        let y1 = a.1.min(b.1);
        let y2 = a.1.max(b.1);
        let eps = 0.5;
        let right = box_rect.x + box_rect.width;
        let bottom = box_rect.y + box_rect.height;
        if (a.0 - b.0).abs() < eps {
            // Vertical segment.
            x1 > box_rect.x + eps
                && x1 < right - eps
                && y2 > box_rect.y + eps
                && y1 < bottom - eps
        } else if (a.1 - b.1).abs() < eps {
            // Horizontal segment.
            y1 > box_rect.y + eps
                && y1 < bottom - eps
                && x2 > box_rect.x + eps
                && x1 < right - eps
        } else {
            // Direct diagonal fallback: sample the segment.
            (0..=40).any(|step| {
                let t = step as f32 / 40.0;
                let x = a.0 + (b.0 - a.0) * t;
                let y = a.1 + (b.1 - a.1) * t;
                x > box_rect.x + eps
                    && x < right - eps
                    && y > box_rect.y + eps
                    && y < bottom - eps
            })
        }
    }

    fn assert_route_clear(
        from: RouteBox,
        to: RouteBox,
        bends: &[(f32, f32)],
        boxes: &[RouteBox],
    ) {
        let mut points = Vec::new();
        let start = bends
            .first()
            .map(|&first| {
                let center = (from.x + from.width / 2.0, from.y + from.height / 2.0);
                let dx = first.0 - center.0;
                let dy = first.1 - center.1;
                if dx.abs() * from.height >= dy.abs() * from.width {
                    if dx >= 0.0 {
                        RouteSide::Right.border(from)
                    } else {
                        RouteSide::Left.border(from)
                    }
                } else if dy >= 0.0 {
                    RouteSide::Bottom.border(from)
                } else {
                    RouteSide::Top.border(from)
                }
            })
            .unwrap_or((from.x + from.width / 2.0, from.y + from.height / 2.0));
        let end = bends
            .last()
            .map(|&last| {
                let center = (to.x + to.width / 2.0, to.y + to.height / 2.0);
                let dx = last.0 - center.0;
                let dy = last.1 - center.1;
                if dx.abs() * to.height >= dy.abs() * to.width {
                    if dx >= 0.0 {
                        RouteSide::Right.border(to)
                    } else {
                        RouteSide::Left.border(to)
                    }
                } else if dy >= 0.0 {
                    RouteSide::Bottom.border(to)
                } else {
                    RouteSide::Top.border(to)
                }
            })
            .unwrap_or((to.x + to.width / 2.0, to.y + to.height / 2.0));
        points.push(start);
        points.extend(bends.iter().copied());
        points.push(end);
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert!(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite());
            for obstacle in boxes {
                if obstacle.id == from.id || obstacle.id == to.id {
                    continue;
                }
                assert!(
                    !segment_hits_box(a, b, *obstacle),
                    "segment {:?} -> {:?} crosses box {:?} (bends {:?})",
                    a,
                    b,
                    obstacle,
                    bends
                );
            }
        }
    }

    #[test]
    fn routed_edge_detours_around_an_intermediate_card() {
        let boxes = vec![
            route_box(1, 0.0, 0.0, NODE_WIDTH, NODE_HEIGHT),
            route_box(2, 322.0, 0.0, NODE_WIDTH, NODE_HEIGHT),
            route_box(3, 644.0, 0.0, NODE_WIDTH, NODE_HEIGHT),
        ];
        let bends = route_edge_bends(1, 3, &boxes);
        assert!(!bends.is_empty(), "a straight line would cross card 2");
        assert_route_clear(boxes[0], boxes[2], &bends, &boxes);
        assert_eq!(bends, route_edge_bends(1, 3, &boxes));
    }

    #[test]
    fn routed_edges_avoid_every_card_in_a_dense_graph() {
        let ids = vec![1, 2, 3, 4, 5, 6, 7, 8];
        let edges = vec![
            edge(2, 1),
            edge(3, 1),
            edge(4, 2),
            edge(4, 3),
            edge(5, 4),
            edge(6, 5),
            edge(7, 6),
            edge(8, 7),
            edge(8, 2),
            edge(6, 1),
        ];
        for mode in GraphMode::ALL {
            let positions = layout_graph_positions(&ids, &edges, mode);
            let boxes: Vec<RouteBox> = positions
                .points
                .iter()
                .map(|point| {
                    route_box(
                        point.todo_id,
                        point.x,
                        point.y,
                        NODE_WIDTH,
                        NODE_HEIGHT,
                    )
                })
                .collect();
            let inputs: Vec<(String, i64, i64)> = edges
                .iter()
                .map(|e| (format!("edge-{}-{}", e.todo_id, e.depends_on_id), e.depends_on_id, e.todo_id))
                .collect();
            let routes = route_all_edge_bends(&inputs, &boxes);
            assert_eq!(routes.len(), edges.len(), "{mode:?}");
            let by_id: HashMap<i64, RouteBox> = boxes.iter().map(|b| (b.id, *b)).collect();
            for (key, from_id, to_id) in &inputs {
                let bends = &routes[key];
                assert_route_clear(by_id[from_id], by_id[to_id], bends, &boxes);
            }
        }
    }

    #[test]
    fn routed_edges_keep_clearance_from_obstacles() {
        let boxes = vec![
            route_box(1, 0.0, 0.0, NODE_WIDTH, NODE_HEIGHT),
            route_box(2, 322.0, 0.0, NODE_WIDTH, NODE_HEIGHT),
            route_box(3, 644.0, 0.0, NODE_WIDTH, NODE_HEIGHT),
            route_box(4, 322.0, 138.0, NODE_WIDTH, NODE_HEIGHT),
        ];
        let bends = route_edge_bends(1, 3, &boxes);
        assert!(!bends.is_empty());
        assert_route_clear(boxes[0], boxes[2], &bends, &boxes);
        // Every bend stays outside every card's inflated clearance box.
        for &point in &bends {
            for obstacle in &boxes {
                assert!(!inside_inflated(
                    point,
                    (
                        obstacle.id,
                        obstacle.x - ROUTE_CLEARANCE,
                        obstacle.y - ROUTE_CLEARANCE,
                        obstacle.width + 2.0 * ROUTE_CLEARANCE,
                        obstacle.height + 2.0 * ROUTE_CLEARANCE,
                    )
                ));
            }
        }
        // Backward and upward edges also find a clear route.
        let backward = route_edge_bends(3, 1, &boxes);
        assert!(!backward.is_empty());
        assert_route_clear(boxes[2], boxes[0], &backward, &boxes);
    }

    #[test]
    fn routed_edges_respect_enlarged_card_sizes() {
        let ids = vec![1, 2, 3, 4, 5, 6];
        let edges = vec![
            edge(2, 1),
            edge(3, 1),
            edge(4, 2),
            edge(4, 3),
            edge(5, 4),
            edge(6, 5),
            edge(6, 1),
        ];
        let mut sizes = HashMap::new();
        sizes.insert(1, (460.0, 270.0));
        sizes.insert(2, (260.0, 190.0));
        sizes.insert(3, (390.0, 150.0));
        sizes.insert(4, (520.0, 410.0));
        sizes.insert(5, (300.0, 230.0));
        sizes.insert(6, (280.0, 180.0));
        for mode in GraphMode::ALL {
            let positions = layout_graph_positions_sized(&ids, &edges, mode, &sizes);
            let boxes: Vec<RouteBox> = positions
                .points
                .iter()
                .map(|point| {
                    let (width, height) = sizes[&point.todo_id];
                    route_box(point.todo_id, point.x, point.y, width, height)
                })
                .collect();
            let inputs: Vec<(String, i64, i64)> = edges
                .iter()
                .map(|e| {
                    (
                        format!("edge-{}-{}", e.todo_id, e.depends_on_id),
                        e.depends_on_id,
                        e.todo_id,
                    )
                })
                .collect();
            let routes = route_all_edge_bends(&inputs, &boxes);
            let by_id: HashMap<i64, RouteBox> = boxes.iter().map(|b| (b.id, *b)).collect();
            for (key, from_id, to_id) in &inputs {
                assert_route_clear(by_id[from_id], by_id[to_id], &routes[key], &boxes);
            }
        }
    }

    #[test]
    fn routed_edge_without_obstacles_has_default_bend() {
        let boxes = vec![
            route_box(1, 0.0, 0.0, NODE_WIDTH, NODE_HEIGHT),
            route_box(2, 322.0, 0.0, NODE_WIDTH, NODE_HEIGHT),
        ];
        let bends = route_edge_bends(1, 2, &boxes);
        assert_eq!(bends.len(), 1);
        assert!(bends[0].0.is_finite() && bends[0].1.is_finite());
        assert_route_clear(boxes[0], boxes[1], &bends, &boxes);
        assert!(route_edge_bends(99, 2, &boxes).is_empty());
        assert!(route_edge_bends(1, 1, &boxes).is_empty());
    }

}
