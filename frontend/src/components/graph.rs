use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

use dioxus::html::geometry::{PixelsVector2D, WheelDelta};
use dioxus::html::input_data::MouseButton;
use dioxus::html::{Modifiers, MountedData, ScrollBehavior};
use dioxus::prelude::*;
use dioxus::web::WebEventExt;
use super_todo_core::{
    critical_path, dependency_ancestors, dependency_descendants, direct_dependencies,
    direct_dependents, external_project_links, is_at_risk, layout_graph_positions_sized,
    project_graph_scope, route_all_edge_bends, view_anchor_date, AiTrigger, GraphArrowDirection,
    GraphMode, GraphPoint, RouteBox, TaskAiAction, TaskAiRun, Todo, TodoDependency, TodoList,
    NODE_HEIGHT, NODE_WIDTH, ROW_GAP,
};

use crate::api;
use crate::components::ai_action_modal::{
    excerpt, latest_ai_run, latest_run_for_task, run_meta_label, status_class, status_label,
    trigger_icon, trigger_kind_class, trigger_label,
};
use crate::components::icons::Icon;
use crate::i18n::{t, tf, tr};
use crate::{date, shorten};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = window, js_name = requestAnimationFrame)]
    fn request_animation_frame(callback: &Closure<dyn FnMut()>);

    #[wasm_bindgen(js_name = __superTodoGraphPositions)]
    fn graph_positions(project_id: i64) -> String;

    /// Draws the graph on a canvas in the page and returns a base64 PNG.
    #[wasm_bindgen(js_name = __superTodoGraphPng)]
    fn graph_png(payload: &str) -> String;

    #[wasm_bindgen(js_name = __superTodoSetGraphPositions)]
    fn save_graph_positions(project_id: i64, positions_json: &str);

    #[wasm_bindgen(js_name = __superTodoGraphLayout)]
    fn graph_layout_mode() -> String;

    #[wasm_bindgen(js_name = __superTodoSetGraphLayout)]
    fn save_graph_layout(mode: &str);

    #[wasm_bindgen(js_name = __superTodoGraphState)]
    fn graph_state_json() -> String;

    #[wasm_bindgen(js_name = __superTodoSetGraphState)]
    fn set_graph_state_json(json: &str);

    #[wasm_bindgen(js_name = __superTodoGraphNodeSizes)]
    fn graph_node_sizes_json(project_id: i64) -> String;

    #[wasm_bindgen(js_name = __superTodoSetGraphNodeSizes)]
    fn save_graph_node_sizes_json(project_id: i64, sizes_json: &str);

    #[wasm_bindgen(js_name = __superTodoGraphEdgeRoutes)]
    fn graph_edge_routes_json(project_id: i64) -> String;

    #[wasm_bindgen(js_name = __superTodoSetGraphEdgeRoutes)]
    fn save_graph_edge_routes_json(project_id: i64, routes_json: &str);

    #[wasm_bindgen(js_name = __superTodoGraphViewport)]
    fn graph_viewport_json(project_id: i64) -> String;

    #[wasm_bindgen(js_name = __superTodoSetGraphViewport)]
    fn save_graph_viewport_json(project_id: i64, viewport_json: &str);
}

const CANVAS_PAD: f32 = 24.0;
// Dragging near a container edge scrolls the canvas. The speed grows linearly
// from zero at the inner side of the edge zone to the maximum at the edge.
const EDGE_ZONE: f64 = 72.0;
const EDGE_MAX_SPEED: f64 = 420.0;
// Canvas grown in one go ahead of an auto-scroll that reaches the end of the
// canvas, so the scroll only pauses for the single frame the growth takes.
const DRAG_RUNWAY: f32 = 96.0;

/// Pointer handlers on the canvas call `preventDefault` to keep text selection
/// and native drag out of the way. That also stops the browser from moving
/// focus off the search box, so keyboard shortcuts such as Ctrl/Cmd+Z would be
/// mistaken for text editing. Blur explicitly whenever a canvas pointer
/// gesture begins.
fn blur_canvas_input() {
    spawn(async move {
        let _ = document::eval(
            "if (document.activeElement && document.activeElement.blur) document.activeElement.blur();",
        )
        .await;
    });
}

#[derive(Clone)]
struct NodeDrag {
    id: i64,
    /// Every node moving with this drag (the grabbed node alone, or the whole
    /// marquee selection).
    ids: Vec<i64>,
    pointer: (f32, f32),
    position: (f32, f32),
    /// Starting world position of each dragged node.
    positions: Vec<(i64, (f32, f32))>,
    view_origin: (f32, f32),
}

/// Rubber-band selection drawn on empty canvas space.
#[derive(Clone, Copy)]
struct MarqueeDrag {
    start: (f32, f32),
    current: (f32, f32),
    start_client: (f64, f64),
    moved: bool,
    additive: bool,
}

/// Resizing a card from a border or one of its six edge/corner handles. The
/// starting size and position are kept so the new bounds follow the pointer
/// without accumulating drift.
#[derive(Clone, Copy)]
struct NodeResize {
    id: i64,
    dir: &'static str,
    pointer: (f64, f64),
    origin: (f32, f32),
    size: (f32, f32),
}

fn capture_pointer(event: &PointerEvent) {
    let Some(web) = event.data().try_as_web_event() else {
        return;
    };
    if let Some(target) = web
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
    {
        let _ = target.set_pointer_capture(web.pointer_id());
    }
}

fn graph_border_direction(event: &PointerEvent) -> Option<&'static str> {
    let web = event.data().try_as_web_event()?;
    let raw = web.target()?.dyn_into::<web_sys::Element>().ok()?;
    let node = raw.closest(".graph-node").ok().flatten().unwrap_or(raw);
    let rect = node.get_bounding_client_rect();
    let point = event.client_coordinates();
    let threshold = 8.0;
    let distances = [
        ("w", point.x - rect.left()),
        ("e", rect.right() - point.x),
        ("n", point.y - rect.top()),
        ("s", rect.bottom() - point.y),
    ];
    let (dir, dist) = distances.into_iter().min_by(|a, b| a.1.total_cmp(&b.1))?;
    (dist <= threshold).then_some(dir)
}
/// One dependency line's saved style and custom bend points.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EdgeRoute {
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    points: Vec<(f32, f32)>,
    #[serde(default)]
    auto_routed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EdgeLineShape {
    Straight,
    Curved,
}

impl EdgeLineShape {
    fn as_str(self) -> &'static str {
        match self {
            Self::Straight => "straight",
            Self::Curved => "curved",
        }
    }

    fn from_str(value: &str) -> Option<Self> {
        match value {
            "straight" => Some(Self::Straight),
            "curved" => Some(Self::Curved),
            // Legacy polyline routes now render as a straight line through
            // their saved bend points.
            "polyline" => Some(Self::Straight),
            _ => None,
        }
    }

    fn label(self) -> (String, String) {
        match self {
            Self::Straight => (
                tr("直线", "Straight").to_string(),
                tr("直线连接线；双击线段可添加折点", "Straight connector; double-click a segment to add a bend point").to_string(),
            ),
            Self::Curved => (
                tr("曲线", "Curved").to_string(),
                tr("曲线连接线；双击线段可添加折点", "Curved connector; double-click a segment to add a bend point").to_string(),
            ),
        }
    }

}

fn route_shape(route: &EdgeRoute, default: EdgeLineShape) -> EdgeLineShape {
    route
        .mode
        .as_deref()
        .and_then(EdgeLineShape::from_str)
        .unwrap_or(default)
}

/// Dragging one bend point of the selected connector.
#[derive(Clone, Debug, PartialEq)]
struct BendDrag {
    edge_key: String,
    index: usize,
    pointer: (f64, f64),
    point: (f32, f32),
}

/// Remembers the full layout snapshot waiting to be persisted after a render.
/// Once every visible node has a stored position, task edits, dependency
/// changes, resizes and viewport changes keep cards exactly where they are;
/// only an explicit layout switch or "Re-arrange tasks" clears the snapshot.
#[derive(Default)]
struct GraphLiveCache {
    pending_positions: Option<HashMap<i64, (f32, f32)>>,
}

fn node_rects_overlap(
    candidate: (f32, f32),
    candidate_size: (f32, f32),
    existing: &HashMap<i64, (f32, f32)>,
    node_sizes: &HashMap<i64, (f32, f32)>,
) -> bool {
    let gap = ROW_GAP * 0.5;
    existing.iter().any(|(id, &(x, y))| {
        let (width, height) = node_sizes
            .get(id)
            .copied()
            .unwrap_or((NODE_WIDTH, NODE_HEIGHT));
        candidate.0 < x + width + gap
            && candidate.0 + candidate_size.0 + gap > x
            && candidate.1 < y + height + gap
            && candidate.1 + candidate_size.1 + gap > y
    })
}

/// Notes and AI results only belong on enlarged cards; shrinking the card in
/// either direction hides them again.
fn enlarged_node(size: (f32, f32)) -> bool {
    size.1 >= NODE_HEIGHT * 1.5 && size.0 >= NODE_WIDTH * 1.1
}

fn freeze_graph_positions(
    mut manual_positions: Signal<HashMap<i64, (f32, f32)>>,
    live_positions: &Rc<RefCell<HashMap<i64, (f32, f32)>>>,
    project_id: i64,
) {
    let snapshot = live_positions.borrow().clone();
    if snapshot.is_empty() {
        return;
    }
    manual_positions.set(snapshot.clone());
    store_graph_positions(project_id, &snapshot);
}

/// Right-click menu opened on a selected dependency edge. It remembers the
/// edge's two ends so the menu can delete that exact dependency, plus the
/// viewport point where the menu should open.
#[derive(Clone, PartialEq)]
struct EdgeMenuState {
    edge_key: String,
    prerequisite_id: i64,
    dependent_id: i64,
    x: f64,
    y: f64,
}

#[derive(Clone, Copy, PartialEq)]
struct CanvasMenuState {
    client_x: f64,
    client_y: f64,
    canvas_x: f32,
    canvas_y: f32,
}

#[derive(Clone, Copy, PartialEq)]
struct TaskMenuState {
    todo_id: i64,
    client_x: f64,
    client_y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnchorSide {
    Left,
    Right,
    Top,
    Bottom,
}

impl AnchorSide {
    fn normal(self) -> (f32, f32) {
        match self {
            AnchorSide::Left => (-1.0, 0.0),
            AnchorSide::Right => (1.0, 0.0),
            AnchorSide::Top => (0.0, -1.0),
            AnchorSide::Bottom => (0.0, 1.0),
        }
    }

    fn anchor(self, x: f32, y: f32, size: (f32, f32)) -> (f32, f32) {
        match self {
            AnchorSide::Left => (x, y + size.1 / 2.0),
            AnchorSide::Right => (x + size.0, y + size.1 / 2.0),
            AnchorSide::Top => (x + size.0 / 2.0, y),
            AnchorSide::Bottom => (x + size.0 / 2.0, y + size.1),
        }
    }
}

/// Picks the pair of node borders that gives the shortest, cleanest route
/// between two cards. Comparing the center delta in node-sized units keeps the
/// choice stable during a drag while still switching sides when one card is
/// moved past another.
fn dynamic_edge_sides(
    source: (f32, f32),
    target: (f32, f32),
    mode: GraphMode,
    source_size: (f32, f32),
    target_size: (f32, f32),
) -> (AnchorSide, AnchorSide) {
    let dx = (target.0 + target_size.0 / 2.0) - (source.0 + source_size.0 / 2.0);
    let dy = (target.1 + target_size.1 / 2.0) - (source.1 + source_size.1 / 2.0);
    if dx.abs() < 0.5 && dy.abs() < 0.5 {
        return match mode {
            GraphMode::Vertical | GraphMode::Tree => (AnchorSide::Bottom, AnchorSide::Top),
            GraphMode::Horizontal | GraphMode::Star => (AnchorSide::Right, AnchorSide::Left),
        };
    }
    let (avg_w, avg_h) = (
        (source_size.0 + target_size.0) / 2.0,
        (source_size.1 + target_size.1) / 2.0,
    );
    if dx.abs() * avg_h >= dy.abs() * avg_w {
        if dx >= 0.0 {
            (AnchorSide::Right, AnchorSide::Left)
        } else {
            (AnchorSide::Left, AnchorSide::Right)
        }
    } else if dy >= 0.0 {
        (AnchorSide::Bottom, AnchorSide::Top)
    } else {
        (AnchorSide::Top, AnchorSide::Bottom)
    }
}

fn side_toward_point(node: (f32, f32), point: (f32, f32), size: (f32, f32)) -> AnchorSide {
    let dx = point.0 - (node.0 + size.0 / 2.0);
    let dy = point.1 - (node.1 + size.1 / 2.0);
    if dx.abs() * size.1 >= dy.abs() * size.0 {
        if dx >= 0.0 {
            AnchorSide::Right
        } else {
            AnchorSide::Left
        }
    } else if dy >= 0.0 {
        AnchorSide::Bottom
    } else {
        AnchorSide::Top
    }
}

/// Outward normal of the card border at an arbitrary connection point.
fn border_normal(center: (f32, f32), size: (f32, f32), point: (f32, f32)) -> (f32, f32) {
    let dx = point.0 - center.0;
    let dy = point.1 - center.1;
    let sx = dx.abs() / (size.0 * 0.5).max(1e-3);
    let sy = dy.abs() / (size.1 * 0.5).max(1e-3);
    if sx >= sy {
        (if dx >= 0.0 { 1.0 } else { -1.0 }, 0.0)
    } else {
        (0.0, if dy >= 0.0 { 1.0 } else { -1.0 })
    }
}

/// Builds a cubic between two arbitrary border points, leaving and entering
/// along each card's outward border normal. Returned `forward` is the outward
/// normal at the source, used to orient the arrowhead in reverse mode.
fn curved_edge(
    start: (f32, f32),
    tip: (f32, f32),
    source_normal: (f32, f32),
    target_normal: (f32, f32),
) -> (String, (f32, f32)) {
    let horizontal = source_normal.0.abs() >= source_normal.1.abs();
    let span = if horizontal {
        (tip.0 - start.0).abs()
    } else {
        (tip.1 - start.1).abs()
    };
    let min_control = if horizontal { 36.0 } else { 28.0 };
    let control = (span * 0.5).max(min_control);
    let c1 = (
        start.0 + source_normal.0 * control,
        start.1 + source_normal.1 * control,
    );
    let c2 = (
        tip.0 + target_normal.0 * control,
        tip.1 + target_normal.1 * control,
    );
    let path = format!(
        "M {:.1} {:.1} C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1}",
        start.0, start.1, c1.0, c1.1, c2.0, c2.1, tip.0, tip.1
    );
    (path, source_normal)
}

fn curved_edge_midpoint(
    start: (f32, f32),
    tip: (f32, f32),
    source_normal: (f32, f32),
    target_normal: (f32, f32),
) -> (f32, f32) {
    let horizontal = source_normal.0.abs() >= source_normal.1.abs();
    let span = if horizontal {
        (tip.0 - start.0).abs()
    } else {
        (tip.1 - start.1).abs()
    };
    let min_control = if horizontal { 36.0 } else { 28.0 };
    let control = (span * 0.5).max(min_control);
    let c1 = (
        start.0 + source_normal.0 * control,
        start.1 + source_normal.1 * control,
    );
    let c2 = (
        tip.0 + target_normal.0 * control,
        tip.1 + target_normal.1 * control,
    );
    (
        (start.0 + 3.0 * c1.0 + 3.0 * c2.0 + tip.0) / 8.0,
        (start.1 + 3.0 * c1.1 + 3.0 * c2.1 + tip.1) / 8.0,
    )
}

fn unit_vector(dx: f32, dy: f32, fallback: (f32, f32)) -> (f32, f32) {
    let length = (dx * dx + dy * dy).sqrt();
    if length > 1e-3 {
        (dx / length, dy / length)
    } else {
        fallback
    }
}

fn point_segment_distance_sq(point: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-4 {
        let px = point.0 - a.0;
        let py = point.1 - a.1;
        return px * px + py * py;
    }
    let t = (((point.0 - a.0) * dx + (point.1 - a.1) * dy) / len_sq).clamp(0.0, 1.0);
    let px = point.0 - (a.0 + dx * t);
    let py = point.1 - (a.1 + dy * t);
    px * px + py * py
}

fn push_distinct(points: &mut Vec<(f32, f32)>, point: (f32, f32)) {
    if !point.0.is_finite() || !point.1.is_finite() {
        return;
    }
    if let Some(last) = points.last() {
        let dx = point.0 - last.0;
        let dy = point.1 - last.1;
        if dx * dx + dy * dy < 0.25 {
            return;
        }
    }
    points.push(point);
}

fn polyline_chain(
    start: (f32, f32),
    tip: (f32, f32),
    bends: &[(f32, f32)],
) -> Vec<(f32, f32)> {
    let mut points = vec![start];
    for &point in bends {
        push_distinct(&mut points, point);
    }
    let last = *points.last().unwrap_or(&start);
    let dx = tip.0 - last.0;
    let dy = tip.1 - last.1;
    if points.len() == 1 || dx * dx + dy * dy >= 0.25 {
        points.push(tip);
    }
    if points.len() < 2 {
        points.push(tip);
    }
    points
}

fn edge_from_points(points: &[(f32, f32)]) -> (String, (f32, f32), (f32, f32)) {
    let mut path = String::new();
    for (index, point) in points.iter().enumerate() {
        if index == 0 {
            path.push_str(&format!("M {:.1} {:.1}", point.0, point.1));
        } else {
            path.push_str(&format!(" L {:.1} {:.1}", point.0, point.1));
        }
    }
    let mut start_forward = (1.0, 0.0);
    if points.len() >= 2 {
        for pair in points.windows(2) {
            let dx = pair[1].0 - pair[0].0;
            let dy = pair[1].1 - pair[0].1;
            if dx * dx + dy * dy >= 1e-4 {
                start_forward = unit_vector(dx, dy, (1.0, 0.0));
                break;
            }
        }
    }
    let mut end_back = (-1.0, 0.0);
    if points.len() >= 2 {
        for pair in points.windows(2).rev() {
            let dx = pair[0].0 - pair[1].0;
            let dy = pair[0].1 - pair[1].1;
            if dx * dx + dy * dy >= 1e-4 {
                end_back = unit_vector(dx, dy, (-1.0, 0.0));
                break;
            }
        }
    }
    (path, start_forward, end_back)
}

fn polyline_edge(
    start: (f32, f32),
    tip: (f32, f32),
    bends: &[(f32, f32)],
) -> (String, (f32, f32), (f32, f32)) {
    let points = polyline_chain(start, tip, bends);
    edge_from_points(&points)
}

/// Largest corner rounding applied to auto-routed connectors. A quarter of
/// this radius moves the curve inward, so 24px keeps every bend at least 4px
/// inside the router's 10px card clearance.
const ROUTE_CORNER_RADIUS: f32 = 24.0;

/// Rounds each corner of an obstacle-free orthogonal route with a quadratic
/// curve. Unlike a spline through waypoints, the arc never overshoots its
/// straight corridor, so routed connectors stay clear of task cards.
fn rounded_route_edge(
    start: (f32, f32),
    tip: (f32, f32),
    bends: &[(f32, f32)],
) -> (String, (f32, f32), (f32, f32)) {
    let points = polyline_chain(start, tip, bends);
    let count = points.len();
    if count < 3 {
        return edge_from_points(&points);
    }
    let mut path = format!("M {:.1} {:.1}", points[0].0, points[0].1);
    let mut cursor = points[0];
    for index in 1..count - 1 {
        let previous = points[index - 1];
        let current = points[index];
        let next = points[index + 1];
        let in_dx = current.0 - previous.0;
        let in_dy = current.1 - previous.1;
        let out_dx = next.0 - current.0;
        let out_dy = next.1 - current.1;
        let len_in = (in_dx * in_dx + in_dy * in_dy).sqrt();
        let len_out = (out_dx * out_dx + out_dy * out_dy).sqrt();
        if len_in < 0.5 || len_out < 0.5 {
            continue;
        }
        let (in_x, in_y) = (in_dx / len_in, in_dy / len_in);
        let (out_x, out_y) = (out_dx / len_out, out_dy / len_out);
        if (in_x * out_y - in_y * out_x).abs() < 1e-3 {
            if (current.0 - cursor.0).powi(2) + (current.1 - cursor.1).powi(2) >= 0.01 {
                path.push_str(&format!(" L {:.1} {:.1}", current.0, current.1));
            }
            cursor = current;
            continue;
        }
        let radius = ROUTE_CORNER_RADIUS
            .min(len_in * 0.5)
            .min(len_out * 0.5);
        let before = (
            current.0 - in_x * radius,
            current.1 - in_y * radius,
        );
        let after = (
            current.0 + out_x * radius,
            current.1 + out_y * radius,
        );
        if (before.0 - cursor.0).powi(2) + (before.1 - cursor.1).powi(2) >= 0.01 {
            path.push_str(&format!(" L {:.1} {:.1}", before.0, before.1));
        }
        path.push_str(&format!(
            " Q {:.1} {:.1}, {:.1} {:.1}",
            current.0, current.1, after.0, after.1
        ));
        cursor = after;
    }
    if (tip.0 - cursor.0).powi(2) + (tip.1 - cursor.1).powi(2) >= 0.01 {
        path.push_str(&format!(" L {:.1} {:.1}", tip.0, tip.1));
    }
    let mut start_forward = (1.0, 0.0);
    for pair in points.windows(2) {
        let dx = pair[1].0 - pair[0].0;
        let dy = pair[1].1 - pair[0].1;
        if dx * dx + dy * dy >= 1e-4 {
            start_forward = unit_vector(dx, dy, (1.0, 0.0));
            break;
        }
    }
    let mut end_back = (-1.0, 0.0);
    for pair in points.windows(2).rev() {
        let dx = pair[0].0 - pair[1].0;
        let dy = pair[0].1 - pair[1].1;
        if dx * dx + dy * dy >= 1e-4 {
            end_back = unit_vector(dx, dy, (-1.0, 0.0));
            break;
        }
    }
    (path, start_forward, end_back)
}

/// A smooth spline through every custom waypoint. Replacing the endpoint
/// effects lets waypoints work on any connector style, like draw.io.
fn curved_spline_edge(
    start: (f32, f32),
    tip: (f32, f32),
    bends: &[(f32, f32)],
) -> (String, (f32, f32), (f32, f32)) {
    let points = polyline_chain(start, tip, bends);
    if points.len() < 3 {
        return edge_from_points(&points);
    }
    let count = points.len();
    let mut path = format!("M {:.1} {:.1}", points[0].0, points[0].1);
    let mut first_forward: Option<(f32, f32)> = None;
    let mut last_back = (-1.0, 0.0);
    for index in 0..count - 1 {
        let previous = if index == 0 {
            points[0]
        } else {
            points[index - 1]
        };
        let current = points[index];
        let next = points[index + 1];
        let following = if index + 2 < count {
            points[index + 2]
        } else {
            points[count - 1]
        };
        let control_1 = (
            current.0 + (next.0 - previous.0) / 6.0,
            current.1 + (next.1 - previous.1) / 6.0,
        );
        let control_2 = (
            next.0 - (following.0 - current.0) / 6.0,
            next.1 - (following.1 - current.1) / 6.0,
        );
        path.push_str(&format!(
            " C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1}",
            control_1.0,
            control_1.1,
            control_2.0,
            control_2.1,
            next.0,
            next.1
        ));
        if first_forward.is_none() {
            first_forward = Some(unit_vector(
                control_1.0 - current.0,
                control_1.1 - current.1,
                unit_vector(next.0 - current.0, next.1 - current.1, (1.0, 0.0)),
            ));
        }
        last_back = unit_vector(
            control_2.0 - next.0,
            control_2.1 - next.1,
            unit_vector(current.0 - next.0, current.1 - next.1, (-1.0, 0.0)),
        );
    }
    (
        path,
        first_forward.unwrap_or((1.0, 0.0)),
        last_back,
    )
}

type EdgeRouteSegment = ((f32, f32), (f32, f32), usize);

fn route_anchors(
    start: (f32, f32),
    tip: (f32, f32),
    bends: &[(f32, f32)],
) -> Vec<((f32, f32), usize)> {
    let mut anchors = vec![(start, 0usize)];
    for (index, &point) in bends.iter().enumerate() {
        if point.0.is_finite() && point.1.is_finite() {
            anchors.push((point, index + 1));
        }
    }
    anchors.push((tip, bends.len()));
    anchors
}

fn linear_route_segments(
    start: (f32, f32),
    tip: (f32, f32),
    bends: &[(f32, f32)],
) -> Vec<EdgeRouteSegment> {
    let anchors = route_anchors(start, tip, bends);
    let mut segments = Vec::new();
    let mut previous_point = start;
    let mut previous_gap = 0usize;
    for &(point, gap_after) in anchors.iter().skip(1) {
        if !point.0.is_finite() || !point.1.is_finite() {
            previous_gap = gap_after;
            continue;
        }
        let dx = point.0 - previous_point.0;
        let dy = point.1 - previous_point.1;
        if dx * dx + dy * dy >= 0.25 {
            segments.push((previous_point, point, previous_gap));
            previous_point = point;
        }
        previous_gap = gap_after;
    }
    segments
}

fn nearest_route_insert_index(
    segments: &[EdgeRouteSegment],
    clicked: (f32, f32),
) -> Option<usize> {
    if !clicked.0.is_finite() || !clicked.1.is_finite() {
        return None;
    }
    let mut best: Option<(f32, usize)> = None;
    for &(a, b, gap) in segments {
        let distance = point_segment_distance_sq(clicked, a, b);
        if best.is_none_or(|(closest, _)| distance < closest) {
            best = Some((distance, gap));
        }
    }
    best.map(|(_, gap)| gap)
}

fn border_point_toward(
    center: (f32, f32),
    size: (f32, f32),
    toward: (f32, f32),
    gap: f32,
) -> (f32, f32) {
    let (ux, uy) = unit_vector(toward.0 - center.0, toward.1 - center.1, (1.0, 0.0));
    let along_x = if ux.abs() > 1e-3 {
        (size.0 / 2.0) / ux.abs()
    } else {
        f32::INFINITY
    };
    let along_y = if uy.abs() > 1e-3 {
        (size.1 / 2.0) / uy.abs()
    } else {
        f32::INFINITY
    };
    let reach = along_x.min(along_y) + gap;
    (center.0 + ux * reach, center.1 + uy * reach)
}

/// A dependency change produced by dragging a connection on the canvas.
/// Edges are stored as `(prerequisite_id, dependent_id)`; both directions work
/// the same way, the display direction only decides which end of the arrow is
/// anchored while dragging.
#[derive(Clone, Debug, PartialEq)]
pub struct DependencyChange {
    pub removed: Vec<(i64, i64)>,
    pub added: Vec<(i64, i64)>,
}

/// A graph change recorded after a node drag, layout reset, or layout switch
/// so the user can undo it from the toast.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphHistoryChange {
    pub project_id: i64,
    pub before_positions: HashMap<i64, (f32, f32)>,
    pub before_layout_mode: Option<String>,
    pub message: String,
}

/// Incremented after a graph state save reaches SQLite so the app can run
/// the same automatic GitHub sync other mutations use.
pub static GRAPH_STATE_SAVED: GlobalSignal<u64> = Signal::global(|| 0);

/// Mirrors the browser-side graph state into SQLite. The bridge keeps the
/// JSON current synchronously; the database write happens in the background.
fn persist_graph_state() {
    let json = graph_state_json();
    spawn(async move {
        if api::save_graph_state(&json).await.is_ok() {
            *GRAPH_STATE_SAVED.write() += 1;
        }
    });
}

/// Browser-side graph state as JSON. Used to keep the in-memory snapshot in
/// sync after a local canvas write that happens after that snapshot was read.
pub fn current_graph_state_json() -> String {
    graph_state_json()
}

/// Hydrates the graph state from a freshly loaded snapshot. Called at startup
/// and after a backup restore so positions/sizes/viewport survive a restart or
/// a move to another machine. Returns whether the browser cache changed.
pub fn hydrate_graph_state(json: &str) -> bool {
    if json.trim().is_empty() || graph_state_json() == json {
        return false;
    }
    set_graph_state_json(json);
    true
}

/// Persists manually dragged node positions for a project.
pub fn store_graph_positions(project_id: i64, positions: &HashMap<i64, (f32, f32)>) {
    let map: HashMap<String, (f32, f32)> = positions
        .iter()
        .map(|(&id, &point)| (id.to_string(), point))
        .collect();
    let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string());
    save_graph_positions(project_id, &json);
    persist_graph_state();
}

/// Stores one task's manual canvas position centered on the point where the
/// user opened the canvas context menu, so a newly created card appears under
/// the cursor instead of hanging from its top-left corner.
pub fn store_graph_node_at(project_id: i64, todo_id: i64, center_x: f32, center_y: f32) {
    let mut positions = load_stored_positions(project_id);
    positions.insert(
        todo_id,
        (center_x - NODE_WIDTH / 2.0, center_y - NODE_HEIGHT / 2.0),
    );
    store_graph_positions(project_id, &positions);
}

/// Persists the chosen automatic layout mode.
pub fn store_graph_layout(mode: &str) {
    save_graph_layout(mode);
    persist_graph_state();
}

/// Current layout mode, used to capture graph state before an undo so it can
/// be restored by redo.
pub fn current_graph_layout_mode() -> String {
    graph_layout_mode()
}

fn load_id_map(raw: &str) -> HashMap<i64, (f32, f32)> {
    let mut loaded = HashMap::new();
    if let Ok(stored) = serde_json::from_str::<HashMap<String, (f32, f32)>>(raw) {
        for (key, point) in stored {
            if let Ok(id) = key.parse::<i64>() {
                loaded.insert(id, point);
            }
        }
    }
    loaded
}

pub fn load_stored_positions(project_id: i64) -> HashMap<i64, (f32, f32)> {
    load_id_map(&graph_positions(project_id))
}

/// Per-task card sizes, keyed by project.
pub fn load_stored_node_sizes(project_id: i64) -> HashMap<i64, (f32, f32)> {
    load_id_map(&graph_node_sizes_json(project_id))
}

pub fn store_graph_node_sizes(project_id: i64, sizes: &HashMap<i64, (f32, f32)>) {
    let map: HashMap<String, (f32, f32)> = sizes
        .iter()
        .map(|(&id, &size)| (id.to_string(), size))
        .collect();
    let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string());
    save_graph_node_sizes_json(project_id, &json);
    persist_graph_state();
}

fn load_stored_edge_routes(project_id: i64) -> HashMap<String, EdgeRoute> {
    let raw = graph_edge_routes_json(project_id);
    let mut routes: HashMap<String, EdgeRoute> =
        serde_json::from_str(&raw).unwrap_or_default();
    for route in routes.values_mut() {
        route.points.retain(|(x, y)| x.is_finite() && y.is_finite());
        if route
            .mode
            .as_deref()
            .and_then(EdgeLineShape::from_str)
            .is_none()
        {
            route.mode = None;
        }
    }
    routes.retain(|_, route| route.mode.is_some() || !route.points.is_empty());
    routes
}

pub fn store_graph_edge_routes(project_id: i64, routes: &HashMap<String, EdgeRoute>) {
    let json = serde_json::to_string(routes).unwrap_or_else(|_| "{}".to_string());
    save_graph_edge_routes_json(project_id, &json);
    persist_graph_state();
}

fn set_edge_route_shape(
    mut edge_routes: Signal<HashMap<String, EdgeRoute>>,
    project_id: i64,
    edge_key: String,
    shape: EdgeLineShape,
) {
    let mut routes = edge_routes();
    let route = routes.entry(edge_key).or_default();
    route.mode = Some(shape.as_str().to_string());
    edge_routes.set(routes);
    store_graph_edge_routes(project_id, &edge_routes());
}

fn clear_edge_route_bends(
    mut edge_routes: Signal<HashMap<String, EdgeRoute>>,
    project_id: i64,
    edge_key: String,
) {
    let mut routes = edge_routes();
    if let Some(route) = routes.get_mut(&edge_key) {
        route.points.clear();
        route.auto_routed = false;
    }
    edge_routes.set(routes);
    store_graph_edge_routes(project_id, &edge_routes());
}

/// Replaces every edge's bend points with obstacle-free orthogonal routes for
/// the current arrangement. Connectors are drawn in curved style: auto-routed
/// bends are smoothed with bounded corner radii that stay inside the routed
/// clearance corridor, so the lines look softened without cutting into cards.
fn apply_auto_edge_routes(
    mut edge_routes: Signal<HashMap<String, EdgeRoute>>,
    project_id: i64,
    routed: &HashMap<String, Vec<(f32, f32)>>,
) {
    let mut routes = edge_routes();
    for route in routes.values_mut() {
        route.points.clear();
        route.auto_routed = false;
    }
    for (key, bends) in routed {
        let entry = routes.entry(key.clone()).or_default();
        entry.mode = Some(EdgeLineShape::Curved.as_str().to_string());
        entry.points = bends.clone();
        entry.auto_routed = true;
    }
    routes.retain(|_, route| {
        route.mode.is_some() || !route.points.is_empty() || route.auto_routed
    });
    edge_routes.set(routes);
    store_graph_edge_routes(project_id, &edge_routes());
}

fn remove_edge_route(
    mut edge_routes: Signal<HashMap<String, EdgeRoute>>,
    project_id: i64,
    edge_key: &str,
) {
    let mut routes = edge_routes();
    if routes.remove(edge_key).is_some() {
        edge_routes.set(routes);
        store_graph_edge_routes(project_id, &edge_routes());
    }
}

/// `[zoom, scrollLeft, scrollTop]` for one project's canvas.
pub fn load_stored_viewport(project_id: i64) -> (f32, f32, f32) {
    let raw = graph_viewport_json(project_id);
    serde_json::from_str::<(f32, f32, f32)>(&raw).unwrap_or((1.0, 0.0, 0.0))
}

pub fn store_graph_viewport(project_id: i64, zoom: f32, left: f32, top: f32) {
    let json = serde_json::to_string(&(zoom, left, top)).unwrap_or_else(|_| "[1,0,0]".to_string());
    save_graph_viewport_json(project_id, &json);
    persist_graph_state();
}

#[derive(Clone)]
struct LinkDrag {
    /// Existing edge when dragging or clicking a line; `None` for a new link
    /// dragged out of a node's plus handle.
    edge_key: Option<String>,
    /// Whether the press started on the line's endpoint grip. Only a drag
    /// from the grip onto empty canvas may delete the dependency.
    from_endpoint: bool,
    /// Current shape and displayed bend handles, captured when the line is
    /// pressed so a double click can add a bend point without moving.
    edge_shape: EdgeLineShape,
    edge_bends: Vec<(f32, f32)>,
    /// Rendered route segments with the waypoint insertion index each maps to.
    edge_segments: Vec<EdgeRouteSegment>,
    /// Canvas position where the press began, used to detect a double click
    /// and as the inserted bend point.
    down_canvas: Option<(f32, f32)>,
    /// Node that stays anchored during the drag: the prerequisite in forward
    /// mode, the dependent in reverse mode, or the handle's node for a new link.
    anchor_id: i64,
    /// Some when an existing edge is being moved or removed: the endpoint that
    /// is being retargeted (dependent in forward mode, prerequisite in reverse).
    previous_partner_id: Option<i64>,
    /// Concrete stored dependency pairs represented by this edge. A
    /// cross-project edge aggregates every prerequisite link it stands for.
    previous_removals: Vec<(i64, i64)>,
    pointer: (f64, f64),
    /// Pointer-down position, used to tell a click from a real drag.
    start: (f64, f64),
    moved: bool,
    origin: (f32, f32),
    origin_side: AnchorSide,
    canvas: (f32, f32),
    target: Option<i64>,
    /// Whether the pointer is over any node, including ones excluded from
    /// `target` (the anchor and the edge's current relay partner).
    over_node: bool,
}

/// Resolves on the next animation frame.
struct NextFrame {
    fired: Rc<Cell<bool>>,
    closure: Option<Closure<dyn FnMut()>>,
}

impl Future for NextFrame {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.fired.get() {
            return Poll::Ready(());
        }
        let fired = self.fired.clone();
        let waker = cx.waker().clone();
        self.closure = Some(Closure::wrap(Box::new(move || {
            fired.set(true);
            waker.wake_by_ref();
        })));
        request_animation_frame(self.closure.as_ref().expect("frame callback"));
        Poll::Pending
    }
}

/// Scroll speed in pixels per second for a pointer position along one axis.
/// Negative values scroll towards the start of the axis.
fn edge_scroll_speed(position: f64, size: f64) -> f64 {
    let into_start_zone = EDGE_ZONE - position;
    let into_end_zone = position - (size - EDGE_ZONE);
    let (depth, direction) = if into_start_zone > into_end_zone {
        (into_start_zone, -1.0)
    } else {
        (into_end_zone, 1.0)
    };
    direction * EDGE_MAX_SPEED * (depth / EDGE_ZONE).clamp(0.0, 1.0)
}

/// Zoom range shared by the zoom buttons and the wheel/pinch gestures.
const MIN_ZOOM: f32 = 0.5;
const MAX_ZOOM: f32 = 2.0;

/// Zoom factor for one wheel event. A mouse wheel notch is one step, while
/// browsers encode a trackpad pinch as a ctrl-modified wheel that moves in much
/// smaller increments; the deltas are normalized accordingly. The factor is
/// clamped so a fast flick or momentum scrolling never jumps in big leaps.
fn wheel_zoom_factor(delta: WheelDelta, pinch: bool) -> f32 {
    let (value, unit) = match delta {
        WheelDelta::Pixels(vector) => (vector.y, 1.0),
        WheelDelta::Lines(vector) => (vector.y, 40.0),
        WheelDelta::Pages(vector) => (vector.y, 800.0),
    };
    let step = if pinch { 200.0 } else { 1000.0 };
    (1.0 - (value * unit) as f32 / step).clamp(0.75, 1.35)
}

/// Display name of a layout mode in the current language.
fn mode_label(mode: GraphMode) -> &'static str {
    match mode {
        GraphMode::Horizontal => tr("横排", "Horizontal"),
        GraphMode::Vertical => tr("竖排", "Vertical"),
        GraphMode::Tree => tr("树形", "Tree"),
        GraphMode::Star => tr("星形", "Star"),
    }
}

/// Triangle arrowhead with its tip at `tip`. `back` points from the tip
/// towards the tail, so the arrow itself points the other way.
fn arrowhead(tip: (f32, f32), back: (f32, f32)) -> String {
    let length = (back.0 * back.0 + back.1 * back.1).sqrt().max(1e-3);
    let (ux, uy) = (back.0 / length, back.1 / length);
    let base = (tip.0 + ux * 9.0, tip.1 + uy * 9.0);
    let (px, py) = (-uy * 4.2, ux * 4.2);
    format!(
        "M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} Z",
        tip.0,
        tip.1,
        base.0 + px,
        base.1 + py,
        base.0 - px,
        base.1 - py
    )
}

#[derive(Clone)]
struct NodeAiPreview {
    key: String,
    trigger_label: String,
    icon: &'static str,
    kind_class: &'static str,
    status: String,
    class: &'static str,
    meta: String,
    text: String,
    summary: String,
    expanded: bool,
}

#[derive(Clone)]
struct GraphNodeView {
    id: i64,
    title: String,
    class: String,
    style: String,
    /// Sanitized rich-text notes preview, shown only on enlarged cards.
    notes_preview: Option<String>,
    /// Latest results for the risk and due triggers, shown on enlarged cards.
    ai_previews: Vec<NodeAiPreview>,
    size: (f32, f32),
    x: f32,
    y: f32,
    completed: bool,
    blocked: bool,
    status: String,
    list_name: String,
    list_color: String,
    due_label: Option<String>,
    due_state: &'static str,
    at_risk: bool,
    external: bool,
    critical: bool,
    critical_dimmed: bool,
    ai_badge: Option<String>,
    ai_class: String,
    ai_title: String,
    ai_icon: &'static str,
}

struct ProjectNodeView {
    node_id: i64,
    project_id: i64,
    name: String,
    color: String,
    style: String,
    class: String,
    notes_preview: Option<String>,
    size: (f32, f32),
    x: f32,
    y: f32,
    waiting: usize,
    prerequisites: usize,
    dimmed: bool,
}

/// One drawn edge: either a task-to-task dependency inside the project or a
/// link from an external project node to the task that waits on it.
struct GraphEdgeLink {
    key: String,
    todo_id: i64,
    depends_on_id: i64,
    done: bool,
    risk: bool,
    project: bool,
    critical: bool,
}

#[derive(Clone)]
struct GraphEdgeView {
    key: String,
    path: String,
    arrow_path: String,
    class: String,
    arrow_class: String,
    shape: EdgeLineShape,
    auto_routed: bool,
    ghost_midpoint: Option<(f32, f32)>,
    bend_points: Vec<(f32, f32)>,
    route_segments: Vec<EdgeRouteSegment>,
    related: bool,
    done: bool,
    risk: bool,
    critical: bool,
    critical_dimmed: bool,
    project: bool,
    prerequisite_id: i64,
    dependent_id: i64,
    start: (f32, f32),
    end: (f32, f32),
    tip: (f32, f32),
}

/// Phones and touch devices render the dependency graph as a simple vertical
/// list with edge rail lines instead of the desktop canvas.
fn is_mobile_graph_list() -> bool {
    web_sys::window()
        .and_then(|window| window.match_media("(max-width: 940px), (hover: none)").ok().flatten())
        .is_some_and(|query| query.matches())
}

const LIST_ROW_HEIGHT: f32 = 92.0;
const LIST_ROW_GAP: f32 = 10.0;

/// Graph cards keep their slots when a task is completed or restored to todo.
/// The shared task-list sort groups completed tasks at the end, which would
/// reorder the graph; this comparator ignores completion state entirely.
fn sort_graph_todos(todos: &mut [Todo]) {
    todos.sort_by(|a, b| {
        let a_due = view_anchor_date(a).unwrap_or("9999-12-31");
        let b_due = view_anchor_date(b).unwrap_or("9999-12-31");
        a_due
            .cmp(b_due)
            .then_with(|| b.priority.rank().cmp(&a.priority.rank()))
            .then_with(|| b.created_at.cmp(&a.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn graph_task_order(
    scoped_todos: &[Todo],
    scoped_dependencies: &[TodoDependency],
) -> Vec<i64> {
    let index: HashMap<i64, usize> = scoped_todos
        .iter()
        .enumerate()
        .map(|(i, todo)| (todo.id, i))
        .collect();
    let mut indegree: HashMap<i64, usize> =
        scoped_todos.iter().map(|todo| (todo.id, 0)).collect();
    let mut outgoing: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut seen: HashSet<(i64, i64)> = HashSet::new();
    for edge in scoped_dependencies {
        if edge.todo_id == edge.depends_on_id
            || !index.contains_key(&edge.depends_on_id)
            || !index.contains_key(&edge.todo_id)
        {
            continue;
        }
        if !seen.insert((edge.depends_on_id, edge.todo_id)) {
            continue;
        }
        outgoing
            .entry(edge.depends_on_id)
            .or_default()
            .push(edge.todo_id);
        *indegree.entry(edge.todo_id).or_insert(0) += 1;
    }
    let mut ready: BinaryHeap<Reverse<usize>> = BinaryHeap::new();
    for (i, todo) in scoped_todos.iter().enumerate() {
        if indegree.get(&todo.id).copied().unwrap_or(0) == 0 {
            ready.push(Reverse(i));
        }
    }
    let mut order = Vec::with_capacity(scoped_todos.len());
    let mut visited = HashSet::new();
    while let Some(Reverse(i)) = ready.pop() {
        let id = scoped_todos[i].id;
        if !visited.insert(id) {
            continue;
        }
        order.push(id);
        if let Some(nexts) = outgoing.get(&id) {
            for next in nexts {
                if let Some(degree) = indegree.get_mut(next) {
                    *degree = degree.saturating_sub(1);
                    if *degree == 0 {
                        if let Some(&next_index) = index.get(next) {
                            ready.push(Reverse(next_index));
                        }
                    }
                }
            }
        }
    }
    for todo in scoped_todos {
        if visited.insert(todo.id) {
            order.push(todo.id);
        }
    }
    order
}

struct ListEdgeView {
    key: String,
    path: String,
    arrow: String,
    class: String,
    port: (f32, f32),
    source_id: i64,
    target_id: i64,
}

#[component]
pub fn GraphView(
    todos: Vec<Todo>,
    all_todos: Vec<Todo>,
    lists: Vec<TodoList>,
    dependencies: Vec<TodoDependency>,
    ai_actions: Vec<TaskAiAction>,
    ai_runs: Vec<TaskAiRun>,
    project_id: i64,
    today: String,
    focus_todo: Signal<Option<i64>>,
    arrow_direction: GraphArrowDirection,
    history_version: Signal<u64>,
    graph_state_version: Signal<u64>,
    can_undo: bool,
    can_redo: bool,
    on_history: EventHandler<GraphHistoryChange>,
    on_undo: EventHandler<()>,
    on_redo: EventHandler<()>,
    on_toggle_arrow: EventHandler<()>,
    on_edit: EventHandler<Todo>,
    on_view_notes: EventHandler<Todo>,
    on_toggle: EventHandler<i64>,
    on_open_all: EventHandler<()>,
    on_open_project: EventHandler<i64>,
    on_relink: EventHandler<DependencyChange>,
    on_export_image: EventHandler<Result<Option<String>, String>>,
    on_create_task: EventHandler<(f32, f32)>,
    on_delete_task: EventHandler<i64>,
) -> Element {
    if is_mobile_graph_list() {
        return rsx! {
            GraphListView {
                todos: todos,
                all_todos: all_todos,
                lists: lists,
                dependencies: dependencies,
                ai_actions: ai_actions,
                ai_runs: ai_runs,
                project_id: project_id,
                today: today,
                focus_todo: focus_todo,
                can_undo: can_undo,
                can_redo: can_redo,
                on_undo: on_undo,
                on_redo: on_redo,
                on_edit: on_edit,
                on_toggle: on_toggle,
                on_open_all: on_open_all,
            }
        };
    }
    rsx! {
        GraphCanvasView {
            todos: todos,
            all_todos: all_todos,
            lists: lists,
            dependencies: dependencies,
            ai_actions: ai_actions,
            ai_runs: ai_runs,
            project_id: project_id,
            today: today,
            focus_todo: focus_todo,
            arrow_direction: arrow_direction,
            history_version: history_version,
            graph_state_version: graph_state_version,
            can_undo: can_undo,
            can_redo: can_redo,
            on_history: on_history,
            on_undo: on_undo,
            on_redo: on_redo,
            on_toggle_arrow: on_toggle_arrow,
            on_edit: on_edit,
            on_view_notes: on_view_notes,
            on_toggle: on_toggle,
            on_open_all: on_open_all,
            on_open_project: on_open_project,
            on_relink: on_relink,
            on_export_image: on_export_image,
            on_create_task: on_create_task,
            on_delete_task: on_delete_task,
        }
    }
}

#[component]
fn GraphListView(
    todos: Vec<Todo>,
    all_todos: Vec<Todo>,
    lists: Vec<TodoList>,
    dependencies: Vec<TodoDependency>,
    ai_actions: Vec<TaskAiAction>,
    ai_runs: Vec<TaskAiRun>,
    project_id: i64,
    today: String,
    focus_todo: Signal<Option<i64>>,
    can_undo: bool,
    can_redo: bool,
    on_undo: EventHandler<()>,
    on_redo: EventHandler<()>,
    on_edit: EventHandler<Todo>,
    on_toggle: EventHandler<i64>,
    on_open_all: EventHandler<()>,
) -> Element {
    let mut selected = use_signal(|| None::<i64>);
    let mut focused = use_signal(|| None::<i64>);
    let mut focused_edge = use_signal(|| None::<(i64, i64)>);
    let mut tap_target = use_signal(|| None::<i64>);
    let mut tap_at = use_signal(|| 0.0_f64);
    use_effect(move || {
        if let Some(id) = focus_todo() {
            selected.set(None);
            focused.set(Some(id));
            focused_edge.set(None);
            tap_target.set(None);
        }
    });
    let (mut scoped_todos, scoped_dependencies) =
        project_graph_scope(&todos, &dependencies, project_id);
    sort_graph_todos(&mut scoped_todos);
    if scoped_todos.is_empty() {
        return rsx! {
            div { class: "graph-empty",
                div { class: "empty-art violet",
                    span { class: "empty-orbit orbit-a", aria_hidden: "true" }
                    span { class: "empty-orbit orbit-b", aria_hidden: "true" }
                    div { class: "empty-icon", Icon { name: "graph", size: 34 } }
                    span { class: "empty-spark spark-a", aria_hidden: "true", Icon { name: "sparkle", size: 15 } }
                    span { class: "empty-spark spark-b", aria_hidden: "true" }
                }
                h3 { class: "graph-empty-title",
                    {tr("这个项目还没有任务", "This project has no tasks yet")}
                }
                button { class: "btn-soft", onclick: move |_| on_open_all.call(()),
                    Icon { name: "plus", size: 15 }
                    {tr("去添加任务", "Add a task")}
                }
            }
        };
    }

    let by_id: HashMap<i64, &Todo> = scoped_todos
        .iter()
        .map(|todo| (todo.id, todo))
        .collect();
    let all_by_id: HashMap<i64, &Todo> =
        all_todos.iter().map(|todo| (todo.id, todo)).collect();
    let list_by_id: HashMap<i64, &TodoList> =
        lists.iter().map(|list| (list.id, list)).collect();
    let visible_ids: HashSet<i64> = scoped_todos.iter().map(|todo| todo.id).collect();

    let order = graph_task_order(&scoped_todos, &scoped_dependencies);
    let order_index: HashMap<i64, usize> = order
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    let ordered_todos: Vec<Todo> = order
        .iter()
        .filter_map(|id| by_id.get(id).map(|todo| (*todo).clone()))
        .collect();

    let focused_task = focused().filter(|id| visible_ids.contains(id));
    let focused_edge_value =
        focused_edge().filter(|(pre, dep)| visible_ids.contains(pre) && visible_ids.contains(dep));
    let focus_active = focused_task.is_some() || focused_edge_value.is_some();
    let related_ids: BTreeSet<i64> = if let Some(id) = focused_task {
        let mut set = dependency_ancestors(id, &scoped_dependencies);
        set.extend(dependency_descendants(id, &scoped_dependencies));
        set.insert(id);
        set
    } else if let Some((pre, dep)) = focused_edge_value {
        let mut set = BTreeSet::new();
        set.insert(pre);
        set.insert(dep);
        set
    } else {
        BTreeSet::new()
    };

    let external_projects =
        external_project_links(&scoped_todos, &all_todos, &dependencies, project_id);
    let mut external_by_todo: HashMap<i64, Vec<(String, String)>> = HashMap::new();
    for link in &external_projects {
        let (name, color) = list_by_id
            .get(&link.project_id)
            .map(|list| (list.name.clone(), list.color.clone()))
            .unwrap_or_else(|| {
                (
                    tr("未分组", "Ungrouped").to_string(),
                    "#A79E91".to_string(),
                )
            });
        for (waiting, _) in &link.links {
            let entry = external_by_todo.entry(*waiting).or_default();
            if !entry.iter().any(|(existing, _)| existing == &name) {
                entry.push((name.clone(), color.clone()));
            }
        }
    }

    let mut raw_edges: Vec<(usize, usize, bool, bool)> = Vec::new();
    let mut seen_edges: BTreeSet<(usize, usize)> = BTreeSet::new();
    for edge in &scoped_dependencies {
        if edge.todo_id == edge.depends_on_id {
            continue;
        }
        let (Some(&source), Some(&target)) = (
            order_index.get(&edge.depends_on_id),
            order_index.get(&edge.todo_id),
        ) else {
            continue;
        };
        if source >= target || !seen_edges.insert((source, target)) {
            continue;
        }
        let prerequisite_done = by_id
            .get(&edge.depends_on_id)
            .is_some_and(|todo| todo.completed);
        let risk = by_id
            .get(&edge.todo_id)
            .is_some_and(|todo| is_at_risk(todo, &today))
            || by_id
                .get(&edge.depends_on_id)
                .is_some_and(|todo| is_at_risk(todo, &today));
        raw_edges.push((source, target, prerequisite_done, risk));
    }
    raw_edges.sort_by_key(|&(source, target, _, _)| (source, target));

    let mut lanes: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut edge_lanes: Vec<usize> = Vec::with_capacity(raw_edges.len());
    for &(source, target, _, _) in &raw_edges {
        let mut lane = None;
        for (index, intervals) in lanes.iter().enumerate() {
            let can_share = intervals.iter().all(|&(start, end)| {
                // Edges that leave the same row or arrive at the same row
                // share one vertical trunk, so 8 prerequisites converging on
                // a task use a single lane instead of 8 parallel ones.
                let disjoint = target < start || source > end;
                let shares_row =
                    source == start || source == end || target == start || target == end;
                disjoint || shares_row
            });
            if can_share {
                lane = Some(index);
                break;
            }
        }
        let lane = match lane {
            Some(index) => index,
            None => {
                lanes.push(Vec::new());
                lanes.len() - 1
            }
        };
        lanes[lane].push((source, target));
        edge_lanes.push(lane);
    }
    let lane_count = lanes.len();
    let rail_width = if lane_count == 0 {
        0.0
    } else {
        (10.0 + (lane_count as f32 - 1.0) * 5.0 + 12.0)
            .min(54.0)
            .max(28.0)
    };
    let lane_spacing = if lane_count > 1 {
        ((rail_width - 12.0 - 10.0) / (lane_count as f32 - 1.0)).clamp(2.0, 5.5)
    } else {
        0.0
    };
    let row_step = LIST_ROW_HEIGHT + LIST_ROW_GAP;
    let total_height = ordered_todos.len() as f32 * row_step - LIST_ROW_GAP;

    let mut edge_views: Vec<ListEdgeView> = Vec::with_capacity(raw_edges.len());
    for (index, &(source, target, done, risk)) in raw_edges.iter().enumerate() {
        let lane = edge_lanes[index];
        let x = 10.0 + lane as f32 * lane_spacing;
        let y1 = source as f32 * row_step + LIST_ROW_HEIGHT / 2.0;
        let y2 = target as f32 * row_step + LIST_ROW_HEIGHT / 2.0;
        let radius = 8.0_f32.min((y2 - y1) / 2.0);
        let tip_x = rail_width;
        let base_x = (rail_width - 8.0).max(0.0);
        let path = format!(
            "M {tip_x:.1} {y1:.1} L {:.1} {y1:.1} Q {x:.1} {y1:.1} {x:.1} {:.1} L {x:.1} {:.1} Q {x:.1} {y2:.1} {:.1} {y2:.1} L {base_x:.1} {y2:.1}",
            x + radius,
            y1 + radius,
            y2 - radius,
            x + radius
        );
        let arrow = format!(
            "M {tip_x:.1} {y2:.1} L {base_x:.1} {:.1} L {base_x:.1} {:.1} Z",
            y2 - 4.5,
            y2 + 4.5
        );
        let mut class = if done {
            "graph-list-edge done".to_string()
        } else {
            "graph-list-edge blocking".to_string()
        };
        if risk {
            class.push_str(" risk");
        }
        let source_id = ordered_todos[source].id;
        let target_id = ordered_todos[target].id;
        if focus_active {
            let is_related = if let Some((pre, dep)) = focused_edge_value {
                source_id == pre && target_id == dep
            } else {
                related_ids.contains(&source_id) && related_ids.contains(&target_id)
            };
            if is_related {
                class.push_str(if focused_edge_value.is_some() {
                    " selected"
                } else {
                    " related"
                });
            } else {
                class.push_str(" dimmed");
            }
        }
        edge_views.push(ListEdgeView {
            key: format!("list-edge-{source}-{target}"),
            path,
            arrow,
            class,
            port: (tip_x, y1),
            source_id,
            target_id,
        });
    }

    let selected_id = selected().filter(|id| visible_ids.contains(id));
    let detail_state = selected_id.and_then(|id| {
        let focus = all_by_id.get(&id).copied()?.clone();
        let relations = |ids: Vec<i64>| -> Vec<(Todo, bool)> {
            ids.iter()
                .filter_map(|relation_id| {
                    all_by_id
                        .get(relation_id)
                        .map(|todo| ((*todo).clone(), visible_ids.contains(relation_id)))
                })
                .collect()
        };
        let prerequisites = relations(direct_dependencies(id, &dependencies));
        let dependents = relations(direct_dependents(id, &dependencies));
        Some((focus, prerequisites, dependents))
    });

    let detail_view: Element = if let Some((focus, prereq_todos, dependent_todos)) = detail_state {
        {
            let focus_id = focus.id;
            let focus_completed = focus.completed;
            let focus_external = focus.external;
            let focus_title = focus.title.clone();
            let focus_risk = focus.risk_date.clone();
            let focus_at_risk = is_at_risk(&focus, &today);
            let edit_todo = focus.clone();
            let blocked_names: Vec<String> = prereq_todos
                .iter()
                .filter(|(todo, _)| !todo.completed)
                .map(|(todo, _)| todo.title.clone())
                .collect();
            let blocked_count = blocked_names.len();
            let state_class = if focus_completed {
                "state-completed"
            } else if blocked_count > 0 {
                "state-blocked"
            } else {
                "state-ready"
            };
            let state_icon = if focus_completed {
                "check"
            } else if blocked_count > 0 {
                "lock"
            } else {
                "sparkle"
            };
            let status_sentence = if focus_completed {
                let done_at = focus
                    .completed_at
                    .map(date::format_completed)
                    .unwrap_or_else(|| tr("已完成", "Done").to_string());
                if dependent_todos.is_empty() {
                    format!("{done_at}.")
                } else {
                    tf(
                        format!("{done_at}，已解锁 {} 个后续任务。", dependent_todos.len()),
                        format!(
                            "{done_at}, unlocking {} following task{}.",
                            dependent_todos.len(),
                            if dependent_todos.len() == 1 { "" } else { "s" }
                        ),
                    )
                }
            } else if blocked_count > 0 {
                tf(
                    format!(
                        "还在等待 {blocked_count} 项前置任务：{}。",
                        blocked_names.join("、")
                    ),
                    format!(
                        "Still waiting on {blocked_count} prerequisite{}: {}.",
                        if blocked_count == 1 { "" } else { "s" },
                        blocked_names.join(", ")
                    ),
                )
            } else if focus_external {
                tr(
                    "外部任务：依赖其他人或外部条件，需要等待对方推进。",
                    "External task: waits on other people or outside conditions.",
                )
                .to_string()
            } else if !prereq_todos.is_empty() {
                tr(
                    "所有前置任务都已完成，可以开始处理。",
                    "All prerequisites are done; this task can start.",
                )
                .to_string()
            } else {
                tr(
                    "没有前置依赖，可以随时开始。",
                    "No prerequisites; it can start anytime.",
                )
                .to_string()
            };
            let complete_title = if blocked_count > 0 {
                tf(
                    format!("先完成前置任务：{}", blocked_names.join("、")),
                    format!(
                        "Finish the prerequisites first: {}",
                        blocked_names.join(", ")
                    ),
                )
            } else {
                tr("标记为已完成", "Mark as done").to_string()
            };
            rsx! {
                div { class: "modal-overlay graph-inspector-overlay", role: "presentation",
                    div { class: "modal-backdrop", onclick: move |_| selected.set(None) }
                    div {
                        class: "modal-card graph-inspector",
                        role: "dialog",
                        aria_modal: "true",
                        aria_label: tr("任务依赖详情", "Task dependency details"),
                        div { class: "inspector-head",
                            div { class: "inspector-title-row",
                                span { class: "inspector-state {state_class}", Icon { name: state_icon, size: 14 } }
                                h3 { class: "inspector-title", "{focus_title}" }
                                if focus_external {
                                    span {
                                        class: "inspector-external",
                                        title: tr(
                                            "外部任务：依赖其他人或外部条件",
                                            "External task: waits on other people or outside conditions",
                                        ),
                                        Icon { name: "external", size: 11 }
                                        {tr("外部", "External")}
                                    }
                                }
                            }
                            div { class: "inspector-actions",
                                if focus_completed {
                                    button {
                                        class: "btn-secondary btn-small",
                                        onclick: move |_| on_toggle.call(focus_id),
                                        Icon { name: "restore", size: 14 }
                                        {tr("恢复为待办", "Reopen")}
                                    }
                                } else {
                                    button {
                                        class: "btn-primary btn-small",
                                        disabled: blocked_count > 0,
                                        title: "{complete_title}",
                                        onclick: move |_| on_toggle.call(focus_id),
                                        Icon { name: "check", size: 14 }
                                        if blocked_count > 0 { {tr("等待前置完成", "Waiting on prerequisites")} } else { {tr("标记为完成", "Mark done")} }
                                    }
                                }
                                button {
                                    class: "btn-secondary btn-small",
                                    onclick: move |_| {
                                        selected.set(None);
                                        on_edit.call(edit_todo.clone());
                                    },
                                    Icon { name: "edit", size: 14 }
                                    {tr("编辑任务与依赖", "Edit task & dependencies")}
                                }
                                button {
                                    class: "icon-btn graph-inspector-close",
                                    title: tr("关闭", "Close"),
                                    aria_label: tr("关闭任务详情", "Close task details"),
                                    onclick: move |_| selected.set(None),
                                    Icon { name: "close", size: 17 }
                                }
                            }
                        }
                        p { class: "inspector-summary", "{status_sentence}" }
                        if let Some(risk) = focus_risk {
                            div { class: if focus_at_risk { "inspector-risk at-risk" } else { "inspector-risk" },
                                Icon { name: "alert", size: 13 }
                                span { {tf(format!("风险阈值：{risk}"), format!("Risk threshold: {risk}"))} }
                                if focus_at_risk {
                                    span { class: "inspector-risk-tag", "{date::risk_pill(&risk, &today)}" }
                                } else {
                                    span { class: "inspector-risk-note", {tr("尚未超期", "Not overdue yet")} }
                                }
                            }
                        }
                        div { class: "inspector-relations",
                            div { class: "relation-col",
                                div { class: "relation-label", {tf(format!("前置任务 · {}", prereq_todos.len()), format!("Prerequisites · {}", prereq_todos.len()))} }
                                if prereq_todos.is_empty() {
                                    span { class: "relation-empty", {tr("无，可直接开始", "None, ready to start")} }
                                }
                                for (pre, internal) in prereq_todos {
                                    {
                                        let pre_id = pre.id;
                                        let pre_title = shorten(&pre.title, 18);
                                        let pre_done = pre.completed;
                                        let pre_project = list_by_id
                                            .get(&pre.list_id)
                                            .map(|list| list.name.clone())
                                            .unwrap_or_else(|| tr("未分组", "Ungrouped").to_string());
                                        rsx! {
                                            if internal {
                                                button {
                                                    key: "list-pre-{pre_id}",
                                                    class: if pre_done { "relation-chip done" } else { "relation-chip blocked" },
                                                    title: "{pre.title}",
                                                    onclick: move |_| {
                                                        selected.set(Some(pre_id));
                                                        focused.set(Some(pre_id));
                                                        focused_edge.set(None);
                                                    },
                                                    if pre_done {
                                                        Icon { name: "check", size: 11 }
                                                    } else {
                                                        Icon { name: "lock", size: 11 }
                                                    }
                                                    span { class: "relation-chip-title", "{pre_title}" }
                                                }
                                            } else {
                                                span {
                                                    key: "list-pre-ext-{pre_id}",
                                                    class: if pre_done { "relation-chip external done" } else { "relation-chip external blocked" },
                                                    title: tf(
                                                        format!("{} · 属于「{}」", pre.title, pre_project),
                                                        format!("{} · belongs to \"{}\"", pre.title, pre_project),
                                                    ),
                                                    if pre_done {
                                                        Icon { name: "check", size: 11 }
                                                    } else {
                                                        Icon { name: "lock", size: 11 }
                                                    }
                                                    span { class: "relation-chip-title", "{pre_title}" }
                                                    span { class: "relation-chip-project", "{pre_project}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "relation-divider", Icon { name: "arrow-right", size: 16 } }
                            div { class: "relation-col",
                                div { class: "relation-label", {tf(format!("后续任务 · {}", dependent_todos.len()), format!("Dependents · {}", dependent_todos.len()))} }
                                if dependent_todos.is_empty() {
                                    span { class: "relation-empty", {tr("暂无任务依赖它", "Nothing depends on it yet")} }
                                }
                                for (dep, internal) in dependent_todos {
                                    {
                                        let dep_id = dep.id;
                                        let dep_title = shorten(&dep.title, 18);
                                        let dep_done = dep.completed;
                                        let dep_project = list_by_id
                                            .get(&dep.list_id)
                                            .map(|list| list.name.clone())
                                            .unwrap_or_else(|| tr("未分组", "Ungrouped").to_string());
                                        rsx! {
                                            if internal {
                                                button {
                                                    key: "list-dep-{dep_id}",
                                                    class: if dep_done { "relation-chip done" } else { "relation-chip" },
                                                    title: "{dep.title}",
                                                    onclick: move |_| {
                                                        selected.set(Some(dep_id));
                                                        focused.set(Some(dep_id));
                                                        focused_edge.set(None);
                                                    },
                                                    if dep_done {
                                                        Icon { name: "check", size: 11 }
                                                    } else {
                                                        Icon { name: "arrow-right", size: 11 }
                                                    }
                                                    span { class: "relation-chip-title", "{dep_title}" }
                                                }
                                            } else {
                                                span {
                                                    key: "list-dep-ext-{dep_id}",
                                                    class: if dep_done { "relation-chip external done" } else { "relation-chip external" },
                                                    title: tf(
                                                        format!("{} · 属于「{}」", dep.title, dep_project),
                                                        format!("{} · belongs to \"{}\"", dep.title, dep_project),
                                                    ),
                                                    if dep_done {
                                                        Icon { name: "check", size: 11 }
                                                    } else {
                                                        Icon { name: "arrow-right", size: 11 }
                                                    }
                                                    span { class: "relation-chip-title", "{dep_title}" }
                                                    span { class: "relation-chip-project", "{dep_project}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    } else {
        rsx! {}
    };

    let list_style = format!(
        "--rail-w: {rail_width:.1}px; --list-row-h: {LIST_ROW_HEIGHT}px; --list-row-gap: {LIST_ROW_GAP}px;"
    );
    rsx! {
        div { class: "graph-list-shell",
            if !edge_views.is_empty() || can_undo || can_redo || focus_active {
                div { class: "graph-legend graph-list-legend",
                    if !edge_views.is_empty() {
                        span { class: "legend-title", {tr("依赖线", "Dependency lines")} }
                        span { class: "legend-item",
                            span { class: "legend-line done" }
                            {tr("前置已完成", "Prereq done")}
                        }
                        span { class: "legend-item",
                            span { class: "legend-line blocking" }
                            {tr("未完成", "Open")}
                        }
                        span { class: "legend-item",
                            span { class: "legend-line risk" }
                            {tr("风险", "Risk")}
                        }
                    }
                    if can_undo {
                        button {
                            class: "graph-list-undo",
                            r#type: "button",
                            title: tr("回退上次修改", "Undo last change"),
                            aria_label: tr("回退", "Undo"),
                            onclick: move |_| on_undo.call(()),
                            Icon { name: "restore", size: 13 }
                            {tr("回退", "Undo")}
                        }
                    }
                    if can_redo {
                        button {
                            class: "graph-list-redo",
                            r#type: "button",
                            title: tr("重做上次修改", "Redo last change"),
                            aria_label: tr("重做", "Redo"),
                            onclick: move |_| on_redo.call(()),
                            Icon { name: "redo", size: 13 }
                            {tr("重做", "Redo")}
                        }
                    }
                    if focus_active {
                        button {
                            class: "graph-list-clear",
                            r#type: "button",
                            title: tr("取消聚焦", "Clear focus"),
                            aria_label: tr("取消聚焦", "Clear focus"),
                            onclick: move |_| {
                                focused.set(None);
                                focused_edge.set(None);
                                tap_target.set(None);
                            },
                            Icon { name: "close", size: 13 }
                            {tr("取消聚焦", "Clear focus")}
                        }
                    }
                }
            }
            if focus_active {
                button {
                    id: "graph-focus-clear",
                    class: "graph-edge-delete-hotkey",
                    r#type: "button",
                    tabindex: "-1",
                    aria_hidden: "true",
                    onclick: move |_| {
                        focused.set(None);
                        focused_edge.set(None);
                        tap_target.set(None);
                    },
                    {tr("取消聚焦", "Clear focus")}
                }
            }
            div { class: "graph-list", style: "{list_style}",
                if !edge_views.is_empty() {
                    svg {
                        class: "graph-list-lines",
                        width: "{rail_width}",
                        height: "{total_height}",
                        view_box: "0 0 {rail_width} {total_height}",
                        for edge in &edge_views {
                            g { key: "{edge.key}",
                                path { class: "{edge.class}", d: "{edge.path}" }
                                path { class: "{edge.class} arrow", d: "{edge.arrow}" }
                                circle {
                                    class: "{edge.class} port",
                                    cx: "{edge.port.0}",
                                    cy: "{edge.port.1}",
                                    r: "2.6",
                                }
                                path {
                                    class: "graph-list-edge-hit",
                                    d: "{edge.path}",
                                    onclick: {
                                        let source_id = edge.source_id;
                                        let target_id = edge.target_id;
                                        move |event| {
                                            event.stop_propagation();
                                            selected.set(None);
                                            focused.set(None);
                                            tap_target.set(None);
                                            if focused_edge() == Some((source_id, target_id)) {
                                                focused_edge.set(None);
                                            } else {
                                                focused_edge.set(Some((source_id, target_id)));
                                            }
                                        }
                                    },
                                }
                            }
                        }
                    }
                }
                for todo in ordered_todos {
                    {
                        let todo_id = todo.id;
                        let title = todo.title.clone();
                        let completed = todo.completed;
                        let prerequisites = direct_dependencies(todo_id, &dependencies);
                        let dependents = direct_dependents(todo_id, &dependencies);
                        let blocked_names: Vec<String> = prerequisites
                            .iter()
                            .filter_map(|id| all_by_id.get(id))
                            .filter(|item| !item.completed)
                            .map(|item| item.title.clone())
                            .collect();
                        let blocked_count = blocked_names.len();
                        let at_risk = is_at_risk(&todo, &today);
                        let ai_configured = ai_actions
                            .iter()
                            .any(|action| action.todo_id == todo_id && action.enabled);
                        let ai_latest = latest_run_for_task(&ai_runs, todo_id);
                        let ai_badge = if let Some(run) = ai_latest {
                            Some((
                                status_label(run.status).to_string(),
                                status_class(run.status).to_string(),
                            ))
                        } else if ai_configured {
                            Some((t("ai.row.configured").to_string(), "ai-configured".to_string()))
                        } else {
                            None
                        };
                        let mut row_class = String::from("graph-list-row");
                        if completed {
                            row_class.push_str(" state-completed");
                        } else if blocked_count > 0 {
                            row_class.push_str(" state-blocked");
                        } else {
                            row_class.push_str(" state-ready");
                        }
                        if at_risk {
                            row_class.push_str(" at-risk");
                        }
                        if todo.external {
                            row_class.push_str(" external");
                        }
                        if focus_active {
                            if focused_task == Some(todo_id) {
                                row_class.push_str(" focused");
                            } else if related_ids.contains(&todo_id) {
                                row_class.push_str(" related");
                            } else {
                                row_class.push_str(" dimmed");
                            }
                        }
                        let status = if completed {
                            tr("已完成", "Done").to_string()
                        } else if blocked_count > 0 {
                            tf(
                                format!("等待 {blocked_count} 项"),
                                format!("Waiting on {blocked_count}"),
                            )
                        } else if todo.external {
                            tr("等待外部", "Waiting").to_string()
                        } else if prerequisites.is_empty() {
                            tr("可开始", "Ready").to_string()
                        } else {
                            tr("前置已就绪", "Prerequisites ready").to_string()
                        };
                        let (due_label, due_state) = match todo.due_date.as_deref() {
                            Some(due) => {
                                let (label, state) =
                                    date::short_due_pill(due, &today, completed);
                                (Some(label), state)
                            }
                            None => (None, "normal"),
                        };
                        let pre_count = prerequisites.len();
                        let dep_count = dependents.len();
                        let cross_projects = external_by_todo
                            .get(&todo_id)
                            .cloned()
                            .unwrap_or_default();
                        let cross_title = tf(
                            format!(
                                "跨项目依赖：{}",
                                cross_projects
                                    .iter()
                                    .map(|(name, _)| name.as_str())
                                    .collect::<Vec<_>>()
                                    .join("、")
                            ),
                            format!(
                                "Cross-project dependencies: {}",
                                cross_projects
                                    .iter()
                                    .map(|(name, _)| name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        );
                        let toggle_title = if completed {
                            tr("恢复为待办", "Reopen").to_string()
                        } else if blocked_count > 0 {
                            tf(
                                format!("先完成前置任务：{}", blocked_names.join("、")),
                                format!(
                                    "Finish the prerequisites first: {}",
                                    blocked_names.join(", ")
                                ),
                            )
                        } else {
                            tr("标记为完成", "Mark done").to_string()
                        };
                        let toggle_disabled = !completed && blocked_count > 0;
                        let toggle_icon = if completed {
                            "restore"
                        } else if blocked_count > 0 {
                            "lock"
                        } else {
                            "check"
                        };
                        let deps_title = tf(
                            format!("{pre_count} 个前置任务，{dep_count} 个后续任务"),
                            format!("{pre_count} prerequisites, {dep_count} dependents"),
                        );
                        let deps_label = tf(
                            format!("{pre_count}前置 · {dep_count}后续"),
                            format!("{pre_count} req · {dep_count} next"),
                        );
                        let todo_for_edit = todo.clone();
                        let todo_for_activate = todo.clone();
                        rsx! {
                            article {
                                key: "{todo_id}",
                                class: "{row_class}",
                                button {
                                    class: "graph-list-main",
                                    r#type: "button",
                                    title: "{title}",
                                    aria_label: tf(
                                        format!("聚焦「{}」的依赖，再次点击或双击编辑任务", title),
                                        format!("Focus dependencies for {}, click again or double-tap to edit", title),
                                    ),
                                    onclick: move |event| {
                                        event.stop_propagation();
                                        let from_keyboard = event
                                            .data()
                                            .try_as_web_event()
                                            .is_some_and(|web_event| web_event.detail() == 0);
                                        let now = js_sys::Date::now();
                                        let second_tap =
                                            tap_target() == Some(todo_id) && now - tap_at() < 450.0;
                                        if from_keyboard || second_tap {
                                            tap_target.set(None);
                                            focused_edge.set(None);
                                            focused.set(Some(todo_id));
                                            selected.set(None);
                                            on_edit.call(todo_for_activate.clone());
                                        } else {
                                            tap_target.set(Some(todo_id));
                                            tap_at.set(now);
                                            selected.set(None);
                                            focused_edge.set(None);
                                            if focused() == Some(todo_id) {
                                                focused.set(None);
                                            } else {
                                                focused.set(Some(todo_id));
                                            }
                                        }
                                    },
                                    div { class: "graph-list-title-row",
                                        span { class: "node-state", aria_hidden: "true",
                                            if completed {
                                                Icon { name: "check", size: 12 }
                                            } else if blocked_count > 0 {
                                                Icon { name: "lock", size: 11 }
                                            }
                                        }
                                        span { class: "graph-list-title", "{title}" }
                                        if let Some((label, class)) = ai_badge.as_ref() {
                                            span { class: "graph-list-ai {class}",
                                                title: format!("{} · {}", t("ai.title"), label),
                                                aria_label: format!("{} · {}", t("ai.title"), label),
                                                Icon { name: "sparkle", size: 11 }
                                            }
                                        }
                                        if !cross_projects.is_empty() {
                                            span {
                                                class: "graph-list-cross",
                                                title: "{cross_title}",
                                                aria_label: "{cross_title}",
                                                Icon { name: "external", size: 12 }
                                            }
                                        }
                                        if at_risk {
                                            span {
                                                class: "graph-list-risk",
                                                title: tr("已超过风险阈值", "Past the risk threshold"),
                                                Icon { name: "alert", size: 12 }
                                            }
                                        }
                                        if todo.external {
                                            span {
                                                class: "node-external graph-list-external",
                                                title: tr(
                                                    "外部任务：依赖其他人或外部条件",
                                                    "External task: waits on other people or outside conditions",
                                                ),
                                                Icon { name: "external", size: 10 }
                                                {tr("外部", "External")}
                                            }
                                        }
                                    }
                                    div { class: "graph-list-meta",
                                        if let Some(label) = due_label {
                                            span { class: "node-due due-{due_state}", "{label}" }
                                        }
                                        span { class: "node-status", "{status}" }
                                        if pre_count > 0 || dep_count > 0 {
                                            span {
                                                class: "graph-list-deps",
                                                title: "{deps_title}",
                                                Icon { name: "git-branch", size: 11 }
                                                span { "{deps_label}" }
                                            }
                                        }
                                    }
                                }
                                div { class: "graph-list-actions",
                                    button {
                                        class: "icon-btn graph-list-action",
                                        r#type: "button",
                                        disabled: toggle_disabled,
                                        title: "{toggle_title}",
                                        aria_label: "{toggle_title}",
                                        onclick: move |_| on_toggle.call(todo_id),
                                        Icon { name: toggle_icon, size: 15 }
                                    }
                                    button {
                                        class: "icon-btn graph-list-action",
                                        r#type: "button",
                                        title: tr("编辑任务与依赖", "Edit task & dependencies"),
                                        aria_label: tr("编辑任务与依赖", "Edit task & dependencies"),
                                        onclick: move |_| on_edit.call(todo_for_edit.clone()),
                                        Icon { name: "edit", size: 15 }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        {detail_view}
    }
}

/// Dependency map for one project: tasks are placed in topological columns
/// (prerequisites on the left, dependents on the right), joined by arrows from
/// prerequisite to dependent. Only edges that stay inside the project are drawn;
/// cross-project prerequisites are still counted in states and surfaced in the
/// inspector. Clicking a node focuses its whole upstream/downstream chain;
/// Double-clicking, double-tapping, or activating a node with the keyboard opens its inspector.
#[component]
fn GraphCanvasView(
    todos: Vec<Todo>,
    all_todos: Vec<Todo>,
    lists: Vec<TodoList>,
    dependencies: Vec<TodoDependency>,
    ai_actions: Vec<TaskAiAction>,
    ai_runs: Vec<TaskAiRun>,
    project_id: i64,
    today: String,
    focus_todo: Signal<Option<i64>>,
    arrow_direction: GraphArrowDirection,
    history_version: Signal<u64>,
    graph_state_version: Signal<u64>,
    can_undo: bool,
    can_redo: bool,
    on_history: EventHandler<GraphHistoryChange>,
    on_undo: EventHandler<()>,
    on_redo: EventHandler<()>,
    on_toggle_arrow: EventHandler<()>,
    on_edit: EventHandler<Todo>,
    on_view_notes: EventHandler<Todo>,
    on_toggle: EventHandler<i64>,
    on_open_all: EventHandler<()>,
    on_open_project: EventHandler<i64>,
    on_relink: EventHandler<DependencyChange>,
    on_export_image: EventHandler<Result<Option<String>, String>>,
    on_create_task: EventHandler<(f32, f32)>,
    on_delete_task: EventHandler<i64>,
) -> Element {
    let mut selected = use_signal(|| None::<i64>);
    let mut multi_selected = use_signal(BTreeSet::<i64>::new);
    let mut marquee = use_signal(|| None::<MarqueeDrag>);
    let mut marquee_base = use_signal(BTreeSet::<i64>::new);
    let mut selected_edge = use_signal(|| None::<String>);
    let mut edge_menu = use_signal(|| None::<EdgeMenuState>);
    let mut canvas_menu = use_signal(|| None::<CanvasMenuState>);
    let mut task_menu = use_signal(|| None::<TaskMenuState>);
    let mut focused = use_signal(|| None::<i64>);
    let mut mounted = use_signal(|| None::<Rc<MountedData>>);
    let mut viewport = use_signal(|| (0.0f32, 0.0f32));
    let mut drag_origin = use_signal(|| None::<(f64, f64, f64, f64)>);
    let mut panning = use_signal(|| false);
    let mut pointer_active = use_signal(|| false);
    let mut zoom = use_signal(|| 1.0_f32);
    // Wheel and pinch events only accumulate a factor and a pointer anchor;
    // one frame loop applies both so a burst of events cannot use stale
    // scroll positions to anchor the zoom.
    let mut zoom_pending = use_signal(|| 1.0_f32);
    let mut zoom_anchor = use_signal(|| None::<(f64, f64)>);
    let mut zoom_frame = use_signal(|| false);
    let mut graph_mode =
        use_signal(|| GraphMode::from_str(&graph_layout_mode()).unwrap_or_default());
    let mut critical_mode = use_signal(|| false);
    // Every visible node's stored position, persisted per project in the
    // browser. Existing nodes keep these coordinates until an explicit
    // re-arrange; only newly appearing nodes are laid out automatically.
    let mut manual_positions = use_signal(|| load_stored_positions(project_id));
    // Per-task card sizes. Cards grow on demand to show a notes preview.
    let mut node_sizes = use_signal(|| load_stored_node_sizes(project_id));
    // Which AI result sections on enlarged cards are expanded.
    let mut expanded_ai = use_signal(|| HashSet::<String>::new());
    let size_of = move |id: i64| -> (f32, f32) {
        node_sizes()
            .get(&id)
            .copied()
            .unwrap_or((NODE_WIDTH, NODE_HEIGHT))
    };
    let mut drag_state = use_signal(|| None::<NodeDrag>);
    // The most recently dropped node(s) stay above their neighbours even after
    // losing selection, so cards placed on top keep that visual order instead
    // of dropping behind them.
    let mut topmost_nodes = use_signal(BTreeSet::<i64>::new);
    let mut resize_state = use_signal(|| None::<NodeResize>);
    let mut bend_drag = use_signal(|| None::<BendDrag>);
    let mut edge_routes = use_signal(|| load_stored_edge_routes(project_id));
    // Set by a re-layout to compute obstacle-free bend points after the new
    // node positions have been resolved for this render.
    let mut auto_route_requested = use_signal(|| false);
    let mut drag_before_positions = use_signal(|| None::<HashMap<i64, (f32, f32)>>);
    let mut drag_pointer = use_signal(|| (0.0f64, 0.0f64));
    // Furthest canvas edges reached by drags in this view, in canvas units:
    // (left, top, right, bottom). The canvas only grows, so moving a node
    // back or releasing it never pulls the view out from under it.
    let mut drag_bounds = use_signal(|| (0.0f32, 0.0f32, 0.0f32, 0.0f32));
    // Canvas offset of the current render, readable from the drag loop without
    // subscribing to it.
    let canvas_origin = use_hook(|| Rc::new(Cell::new((0.0f32, 0.0f32))));
    let live_positions = use_hook(|| Rc::new(RefCell::new(HashMap::<i64, (f32, f32)>::new())));
    let live_cache = use_hook(|| Rc::new(RefCell::new(GraphLiveCache::default())));
    // Set to center the automatic layout in the viewport after a rearrange.
    let mut center_canvas = use_signal(|| false);
    // Set to bring the view back to the top-left (top-down layouts start there).
    let mut scroll_home = use_signal(|| false);
    let mut drag_moved = use_signal(|| false);
    let mut link_drag = use_signal(|| None::<LinkDrag>);
    // Set by the endpoint grip's pointer-down before the parent line group
    // handles the same event, so a drag can tell the two origins apart.
    let mut endpoint_drag_pending = use_signal(|| false);
    let mut tap_target = use_signal(|| None::<i64>);
    let mut tap_at = use_signal(|| 0.0_f64);
    use_effect(move || {
        if let Some(id) = focus_todo() {
            selected.set(None);
            multi_selected.set(BTreeSet::new());
            selected_edge.set(None);
            focused.set(Some(id));
            tap_target.set(None);
        }
    });
    // Last plain click on a dependency line, used to detect a double click
    // that materializes a bend point without moving the line.
    let mut edge_tap_target = use_signal(|| None::<(String, (f32, f32))>);
    let mut edge_tap_at = use_signal(|| 0.0_f64);
    let mut exporting = use_signal(|| false);
    // Zen mode makes the graph the only thing on screen, with the window in
    // fullscreen. The class on <html> lets CSS hide the surrounding chrome.
    let mut zen = use_signal(|| false);

    let mut toggle_zen = move || {
        let next = !zen();
        zen.set(next);
        let script = if next {
            "document.documentElement.classList.add('graph-zen'); const b=document.querySelector('.graph-board'); if(b&&b.focus)b.focus();"
        } else {
            "document.documentElement.classList.remove('graph-zen');"
        };
        let _ = document::eval(script);
        spawn(async move {
            let _ = api::set_graph_fullscreen(next).await;
        });
    };

    use_drop(move || {
        let _ = document::eval(
            "document.documentElement.classList.remove('graph-zen');",
        );
        spawn(async move {
            let _ = api::set_graph_fullscreen(false).await;
        });
    });

    use_effect(move || {
        let _ = project_id;
        let (saved_zoom, _, _) = load_stored_viewport(project_id);
        zoom.set(saved_zoom.clamp(MIN_ZOOM, MAX_ZOOM));
        zoom_pending.set(1.0);
        zoom_anchor.set(None);
        zoom_frame.set(false);
        critical_mode.set(false);
        selected.set(None);
        multi_selected.set(BTreeSet::new());
        selected_edge.set(None);
        edge_menu.set(None);
        canvas_menu.set(None);
        task_menu.set(None);
        focused.set(None);
        drag_state.set(None);
        resize_state.set(None);
        bend_drag.set(None);
        drag_before_positions.set(None);
        drag_moved.set(false);
        link_drag.set(None);
        tap_target.set(None);
        drag_bounds.set((0.0, 0.0, 0.0, 0.0));
        manual_positions.set(load_stored_positions(project_id));
        node_sizes.set(load_stored_node_sizes(project_id));
        edge_routes.set(load_stored_edge_routes(project_id));
        auto_route_requested.set(false);
    });

    // Restore the saved pan offset once the canvas has mounted and its size is
    // known. A couple of frames let the scaled canvas settle before scrolling.
    use_effect(move || {
        let Some(data) = mounted() else {
            return;
        };
        let (_, left, top) = load_stored_viewport(project_id);
        spawn(async move {
            NextFrame {
                fired: Rc::new(Cell::new(false)),
                closure: None,
            }
            .await;
            NextFrame {
                fired: Rc::new(Cell::new(false)),
                closure: None,
            }
            .await;
            let coordinates = PixelsVector2D::new(left as f64, top as f64);
            let _ = data.scroll(coordinates, ScrollBehavior::Instant).await;
        });
    });

    // Persist the current dragged positions for this project. Captures only
    // Copy handles, so it can be reused by every pointer handler.
    let persist_positions = move || {
        store_graph_positions(project_id, &manual_positions());
    };

    // Reads the live scroll offset from the DOM, so the saved viewport
    // reflects exactly what the user sees rather than a stale scroll signal.
    let persist_viewport = move || {
        let current_zoom = zoom();
        let data = mounted();
        spawn(async move {
            let (left, top) = match data {
                Some(data) => data
                    .get_scroll_offset()
                    .await
                    .map(|offset| (offset.x as f32, offset.y as f32))
                    .unwrap_or((0.0, 0.0)),
                None => (0.0, 0.0),
            };
            store_graph_viewport(project_id, current_zoom, left, top);
        });
    };

    let mut applied_history_version = use_signal(|| history_version());
    use_effect(move || {
        // Read the signal inside the effect so undo reloads the manual
        // positions here. A plain version number copied in as a prop would not
        // re-trigger an effect that never subscribes to it.
        let version = history_version();
        if version == applied_history_version() {
            return;
        }
        applied_history_version.set(version);
        manual_positions.set(load_stored_positions(project_id));
        node_sizes.set(load_stored_node_sizes(project_id));
        edge_routes.set(load_stored_edge_routes(project_id));
        auto_route_requested.set(false);
        if let Some(next) = GraphMode::from_str(&graph_layout_mode()) {
            if graph_mode() != next {
                graph_mode.set(next);
                match next {
                    GraphMode::Horizontal | GraphMode::Star => center_canvas.set(true),
                    GraphMode::Vertical | GraphMode::Tree => scroll_home.set(true),
                }
            }
        }
        drag_state.set(None);
        resize_state.set(None);
        bend_drag.set(None);
        drag_before_positions.set(None);
        drag_bounds.set((0.0, 0.0, 0.0, 0.0));
        edge_menu.set(None);
    });

    // A synced snapshot can replace the graph layout while this project is
    // already open. Reload positions, card sizes, layout mode and viewport as
    // soon as the hydrated graph state changes.
    let mut applied_graph_state_version = use_signal(|| graph_state_version());
    let live_cache_for_state = live_cache.clone();
    use_effect(move || {
        let version = graph_state_version();
        if version == applied_graph_state_version() {
            return;
        }
        applied_graph_state_version.set(version);
        live_cache_for_state.borrow_mut().pending_positions = None;
        let (saved_zoom, left, top) = load_stored_viewport(project_id);
        zoom.set(saved_zoom.clamp(MIN_ZOOM, MAX_ZOOM));
        zoom_pending.set(1.0);
        zoom_anchor.set(None);
        zoom_frame.set(false);
        if let Some(mode) = GraphMode::from_str(&graph_layout_mode()) {
            graph_mode.set(mode);
        }
        manual_positions.set(load_stored_positions(project_id));
        node_sizes.set(load_stored_node_sizes(project_id));
        edge_routes.set(load_stored_edge_routes(project_id));
        auto_route_requested.set(false);
        selected.set(None);
        multi_selected.set(BTreeSet::new());
        selected_edge.set(None);
        edge_menu.set(None);
        canvas_menu.set(None);
        task_menu.set(None);
        focused.set(None);
        drag_state.set(None);
        resize_state.set(None);
        bend_drag.set(None);
        drag_before_positions.set(None);
        drag_moved.set(false);
        link_drag.set(None);
        marquee.set(None);
        tap_target.set(None);
        drag_bounds.set((0.0, 0.0, 0.0, 0.0));
        if let Some(data) = mounted() {
            spawn(async move {
                NextFrame {
                    fired: Rc::new(Cell::new(false)),
                    closure: None,
                }
                .await;
                NextFrame {
                    fired: Rc::new(Cell::new(false)),
                    closure: None,
                }
                .await;
                let coordinates = PixelsVector2D::new(left as f64, top as f64);
                let _ = data.scroll(coordinates, ScrollBehavior::Instant).await;
            });
        }
    });

    // Keep the project's tasks (still subject to the search box) and only the
    // edges whose two ends belong to this project.
    let (mut scoped_todos, scoped_dependencies) =
        project_graph_scope(&todos, &dependencies, project_id);
    sort_graph_todos(&mut scoped_todos);
    let visible_ids: HashSet<i64> = scoped_todos.iter().map(|todo| todo.id).collect();
    let mut seen_edges: BTreeSet<(i64, i64)> = BTreeSet::new();
    let visible_deps: Vec<TodoDependency> = scoped_dependencies
        .into_iter()
        .filter(|edge| {
            edge.todo_id != edge.depends_on_id
                && visible_ids.contains(&edge.todo_id)
                && visible_ids.contains(&edge.depends_on_id)
                && seen_edges.insert((edge.todo_id, edge.depends_on_id))
        })
        .collect();

    // A prerequisite that lives in another project is drawn as a node for
    // that project, labelled with its name, with an edge to the task waiting
    // on it. One node covers every link to the same project.
    let external_projects =
        external_project_links(&scoped_todos, &all_todos, &dependencies, project_id);
    let mut involved: BTreeSet<i64> = visible_deps
        .iter()
        .flat_map(|edge| [edge.todo_id, edge.depends_on_id])
        .collect();
    // (waiting task, project it waits on, that task's prerequisites there)
    let mut cross_pairs: Vec<(i64, i64, Vec<i64>)> = Vec::new();
    for link in &external_projects {
        for (waiting, prerequisites) in &link.links {
            involved.insert(*waiting);
            cross_pairs.push((*waiting, link.project_id, prerequisites.clone()));
        }
    }
    let cross_edge_prereqs: HashMap<(i64, i64), Vec<i64>> = cross_pairs
        .iter()
        .map(|(waiting, linked_project, prerequisites)| {
            ((*waiting, *linked_project), prerequisites.clone())
        })
        .collect();
    let project_node_ids: BTreeSet<i64> = external_projects
        .iter()
        .map(|link| -link.project_id)
        .collect();
    let cross_edges: Vec<TodoDependency> = cross_pairs
        .iter()
        .map(|(waiting, linked_project, _)| TodoDependency {
            todo_id: *waiting,
            depends_on_id: -linked_project,
        })
        .collect();
    let link_count = visible_deps.len() + cross_edges.len();

    let connected_ids: Vec<i64> = scoped_todos
        .iter()
        .filter(|todo| involved.contains(&todo.id))
        .map(|todo| todo.id)
        .collect();
    let standalone_ids: Vec<i64> = scoped_todos
        .iter()
        .filter(|todo| !involved.contains(&todo.id))
        .map(|todo| todo.id)
        .collect();
    let has_graph = !scoped_todos.is_empty();

    let mode = graph_mode();
    let node_sizes_snapshot = node_sizes();
    let mut layout_ids = connected_ids.clone();
    layout_ids.extend(project_node_ids.iter().copied());
    let mut layout_edges = visible_deps.clone();
    layout_edges.extend(cross_edges.iter().cloned());
    let mut layout =
        layout_graph_positions_sized(&layout_ids, &layout_edges, mode, &node_sizes_snapshot);
    let (viewport_w, viewport_h) = viewport();

    // Standalone cards sit in a fixed grid keyed by each task's position in
    // the project list, with the column count derived only from the viewport.
    // A dependency drag moves the linked tasks into the flow layout below the
    // grid while every task that stayed standalone keeps its exact slot.
    // Column widths and row heights follow the largest card in each lane so
    // enlarged cards never overlap after a re-arrange.
    let total_tasks = scoped_todos.len();
    let column_step = NODE_WIDTH + ROW_GAP;
    let visible_width = viewport_w - CANVAS_PAD * 2.0;
    let columns = (((visible_width + ROW_GAP) / column_step) as usize).max(1);
    let ref_cols = columns.min(total_tasks);
    let ref_rows = total_tasks.div_ceil(columns);
    let mut ref_col_widths = vec![NODE_WIDTH; ref_cols];
    let mut ref_row_heights = vec![NODE_HEIGHT; ref_rows];
    for (index, todo) in scoped_todos.iter().enumerate() {
        let col = index % columns;
        let row = index / columns;
        let (node_w, node_h) = size_of(todo.id);
        if let Some(width) = ref_col_widths.get_mut(col) {
            *width = width.max(node_w);
        }
        if let Some(height) = ref_row_heights.get_mut(row) {
            *height = height.max(node_h);
        }
    }
    let ref_width = if ref_cols == 0 {
        0.0
    } else {
        ref_col_widths.iter().sum::<f32>() + ROW_GAP * (ref_cols - 1) as f32
    };
    let ref_height = if ref_rows == 0 {
        0.0
    } else {
        ref_row_heights.iter().sum::<f32>() + ROW_GAP * (ref_rows - 1) as f32
    };
    if !standalone_ids.is_empty() {
        let rows = total_tasks.div_ceil(columns);
        let mut col_widths = vec![0.0_f32; columns];
        let mut row_heights = vec![0.0_f32; rows];
        for (index, todo) in scoped_todos.iter().enumerate() {
            if involved.contains(&todo.id) {
                continue;
            }
            let col = index % columns;
            let row = index / columns;
            let (node_w, node_h) = size_of(todo.id);
            col_widths[col] = col_widths[col].max(node_w);
            row_heights[row] = row_heights[row].max(node_h);
        }
        for width in &mut col_widths {
            if *width <= 0.0 {
                *width = NODE_WIDTH;
            }
        }
        for height in &mut row_heights {
            if *height <= 0.0 {
                *height = NODE_HEIGHT;
            }
        }
        let mut col_x = Vec::with_capacity(columns);
        let mut x = 0.0_f32;
        for width in &col_widths {
            col_x.push(x);
            x += *width + ROW_GAP;
        }
        let mut row_y = Vec::with_capacity(rows);
        let mut y = 0.0_f32;
        for height in &row_heights {
            row_y.push(y);
            y += *height + ROW_GAP;
        }
        let mut grid_points = Vec::new();
        let mut max_col = 0usize;
        let mut max_row = 0usize;
        for (index, todo) in scoped_todos.iter().enumerate() {
            if involved.contains(&todo.id) {
                continue;
            }
            let col = index % columns;
            let row = index / columns;
            max_col = max_col.max(col);
            max_row = max_row.max(row);
            grid_points.push(GraphPoint {
                todo_id: todo.id,
                x: col_x[col],
                y: row_y[row],
            });
        }
        let grid_width = col_x[max_col] + col_widths[max_col];
        let grid_height = row_y[max_row] + row_heights[max_row];
        let has_connected = !layout.points.is_empty();
        let connected_top = if has_connected {
            grid_height + ROW_GAP * 2.0
        } else {
            0.0
        };
        for point in &mut layout.points {
            point.y += connected_top;
        }
        let connected_height = if has_connected {
            connected_top + layout.height
        } else {
            0.0
        };
        layout.points.extend(grid_points);
        layout.width = layout.width.max(grid_width);
        layout.height = connected_height.max(grid_height);
    }

    let by_id: HashMap<i64, &Todo> = scoped_todos.iter().map(|todo| (todo.id, todo)).collect();
    let all_by_id: HashMap<i64, &Todo> = all_todos.iter().map(|todo| (todo.id, todo)).collect();
    let list_by_id: HashMap<i64, &TodoList> = lists.iter().map(|list| (list.id, list)).collect();
    let project_name = list_by_id
        .get(&project_id)
        .map(|list| list.name.clone())
        .unwrap_or_else(|| tr("未分组", "Ungrouped").to_string());

    let critical = critical_path(&connected_ids, &visible_deps);
    let critical_ids: HashSet<i64> = critical.todo_ids.iter().copied().collect();
    let critical_edges: BTreeSet<(i64, i64)> = critical
        .todo_ids
        .windows(2)
        .map(|pair| (pair[1], pair[0]))
        .collect();
    let show_critical = critical_mode() && critical.length >= 2;

    let focusable = |id: &i64| visible_ids.contains(id) || project_node_ids.contains(id);
    let selected_id = selected().filter(focusable);
    let selected_edge_key = selected_edge();
    let focused_id = focused().filter(focusable);
    // A standalone task (one with no dependencies yet) is still focusable:
    // dragging it dims the rest of the canvas just like a task in a chain, so
    // the grabbed card stays the clear center of attention.
    // A selected dependency focuses its two endpoint tasks, matching the
    // list view's edge focus behavior. Cross-project edges focus the waiting
    // task and the external project node.
    let selected_edge_focus: Option<(i64, i64)> = selected_edge_key.as_deref().and_then(|key| {
        let rest = key.strip_prefix("edge-")?;
        if let Some((waiting, project)) = rest.split_once("-p") {
            let waiting = waiting.parse::<i64>().ok()?;
            let project_node = -project.parse::<i64>().ok()?;
            return (visible_ids.contains(&waiting)
                && project_node_ids.contains(&project_node))
            .then_some((project_node, waiting));
        }
        let (dependent, prerequisite) = rest.split_once('-')?;
        let prerequisite = prerequisite.parse::<i64>().ok()?;
        let dependent = dependent.parse::<i64>().ok()?;
        (visible_ids.contains(&prerequisite) && visible_ids.contains(&dependent))
            .then_some((prerequisite, dependent))
    });
    let focus_id = focused_id.or(selected_id);
    let edge_focus = if focus_id.is_none() {
        selected_edge_focus
    } else {
        None
    };
    let focus_active = focus_id.is_some() || edge_focus.is_some();
    let related: BTreeSet<i64> = if let Some(id) = focus_id {
        if id < 0 {
            let mut set = BTreeSet::new();
            set.insert(id);
            for (waiting, linked_project, _) in &cross_pairs {
                if -*linked_project == id {
                    set.insert(*waiting);
                }
            }
            set
        } else {
            let mut set = dependency_ancestors(id, &visible_deps);
            set.extend(dependency_descendants(id, &visible_deps));
            set.insert(id);
            for (waiting, linked_project, _) in &cross_pairs {
                if set.contains(waiting) {
                    set.insert(-*linked_project);
                }
            }
            set
        }
    } else if let Some((prerequisite, dependent)) = edge_focus {
        BTreeSet::from([prerequisite, dependent])
    } else {
        BTreeSet::new()
    };

    // ------------------------------------------------------------ pixel layout
    // Fill the viewport when the graph is smaller so the canvas uses the whole
    // screen; center against the grid the full task list would occupy instead
    // of the current content. That reference is stable while dependencies
    // change, so the frame never nudges existing cards as the flow grows.
    // Zooming scales a fixed coordinate layer, while the scroll container sees
    // the scaled dimensions.
    let zoom_value = zoom();
    let base_w = (viewport_w / zoom_value).max(1.0);
    let base_h = (viewport_h / zoom_value).max(1.0);
    let offset_x = ((base_w - (CANVAS_PAD * 2.0 + ref_width)) * 0.5).max(0.0);
    let offset_y = ((base_h - (CANVAS_PAD * 2.0 + ref_height)) * 0.5).max(0.0);
    let auto_positions: HashMap<i64, (f32, f32)> = layout
        .points
        .iter()
        .map(|point| {
            let x = offset_x + CANVAS_PAD + point.x;
            let y = offset_y + CANVAS_PAD + point.y;
            (point.todo_id, (x, y))
        })
        .collect();
    let mut ordered_ids = Vec::with_capacity(auto_positions.len());
    let mut ordered_seen = HashSet::new();
    for point in &layout.points {
        if ordered_seen.insert(point.todo_id) {
            ordered_ids.push(point.todo_id);
        }
    }

    // A version bump means another path (for example the canvas "New task"
    // handler or an undo) just saved coordinates before this render. Read the
    // fresh stored map now so the new position takes effect without a flash
    // at the automatic layout slot.
    let stored_positions =
        if history_version() != applied_history_version()
            || graph_state_version() != applied_graph_state_version()
        {
            load_stored_positions(project_id)
        } else {
            manual_positions()
        };
    let mut positions: HashMap<i64, (f32, f32)> = HashMap::with_capacity(auto_positions.len());
    for id in ordered_ids {
        let (width, height) = node_sizes_snapshot
            .get(&id)
            .copied()
            .unwrap_or((NODE_WIDTH, NODE_HEIGHT));
        let point = if let Some(&point) = stored_positions.get(&id) {
            point
        } else {
            let mut candidate = auto_positions
                .get(&id)
                .copied()
                .unwrap_or((CANVAS_PAD, CANVAS_PAD));
            let step_y = height + ROW_GAP;
            let max_tries = positions.len() + 1;
            for _ in 0..max_tries {
                if !node_rects_overlap(
                    candidate,
                    (width, height),
                    &positions,
                    &node_sizes_snapshot,
                ) {
                    break;
                }
                candidate.1 += step_y;
            }
            candidate
        };
        positions.insert(id, point);
    }

    // Every visible node is pinned to its rendered position. A newly seen
    // node (or a full layout switch/re-arrange) becomes the new baseline after
    // this render, so later data changes never shuffle existing cards.
    let mut persisted_positions = stored_positions;
    let mut positions_changed = false;
    for (&id, &point) in &positions {
        if persisted_positions.get(&id).copied() != Some(point) {
            persisted_positions.insert(id, point);
            positions_changed = true;
        }
    }
    live_cache.borrow_mut().pending_positions =
        positions_changed.then_some(persisted_positions);
    *live_positions.borrow_mut() = positions.clone();
    // Size the canvas from the visible nodes, including any manually moved
    // nodes, while leaving the automatic nodes in their original positions.
    let (mut left, mut top, mut right, mut bottom) = (0.0f32, 0.0f32, base_w, base_h);
    for (&id, &(x, y)) in positions.iter() {
        let (node_w, node_h) = size_of(id);
        if x < 0.0 {
            left = left.min(x - CANVAS_PAD);
        }
        if y < 0.0 {
            top = top.min(y - CANVAS_PAD);
        }
        if x + node_w > base_w {
            right = right.max(x + node_w + CANVAS_PAD);
        }
        if y + node_h > base_h {
            bottom = bottom.max(y + node_h + CANVAS_PAD);
        }
    }

    let (drag_left, drag_top, drag_right, drag_bottom) = drag_bounds();
    left = left.min(drag_left);
    top = top.min(drag_top);
    right = right.max(drag_right);
    bottom = bottom.max(drag_bottom);
    let canvas_w = right - left;
    let canvas_h = bottom - top;
    let scaled_w = canvas_w * zoom_value;
    let scaled_h = canvas_h * zoom_value;
    let zoom_percent = format!("{:.0}%", zoom_value * 100.0);
    canvas_origin.set((left, top));

    let live_cache_for_effect = live_cache.clone();
    let effect_positions = positions.clone();
    let effect_manual_positions = manual_positions();
    use_effect(use_reactive!(|(
        project_id,
        effect_positions,
        effect_manual_positions,
        graph_state_version
    )| {
        let _ = (&effect_positions, &effect_manual_positions);
        if graph_state_version() != applied_graph_state_version() {
            live_cache_for_effect.borrow_mut().pending_positions = None;
            return;
        }
        let snapshot = live_cache_for_effect.borrow_mut().pending_positions.take();
        if let Some(snapshot) = snapshot {
            // Only fill nodes that are still missing from the stored map. A
            // history/state reload may have already supplied an exact
            // coordinate (such as the context-menu click point), so merge
            // into the freshly persisted map rather than the possibly stale
            // signal snapshot.
            let mut merged = load_stored_positions(project_id);
            let mut changed = false;
            for (id, point) in snapshot {
                if !merged.contains_key(&id) {
                    merged.insert(id, point);
                    changed = true;
                }
            }
            if changed {
                manual_positions.set(merged.clone());
                store_graph_positions(project_id, &merged);
            }
        }
    }));

    // Place the dragged node for a pointer position. The node follows the
    // pointer freely, including past the current canvas edge; the canvas
    // expands to fit it and auto-scrolls when the pointer rests in an edge
    // zone, matching the flow editor's canvas behaviour.
    let loop_origin = canvas_origin.clone();
    let canvas_origin_for_menu = canvas_origin.clone();
    let update_drag = Rc::new(move |point: (f64, f64)| {
        let mut drag_moved = drag_moved;
        let mut manual_positions = manual_positions;
        let mut drag_bounds = drag_bounds;
        let Some(drag) = drag_state() else {
            return;
        };
        let Some(element) = mounted().and_then(|data| data.try_as_web_event()) else {
            return;
        };
        let (origin_x, origin_y) = Cell::get(&canvas_origin);
        let scroll = (
            element.scroll_left() as f32 / zoom_value,
            element.scroll_top() as f32 / zoom_value,
        );
        let pointer_delta = (
            (point.0 as f32 - drag.pointer.0) / zoom_value,
            (point.1 as f32 - drag.pointer.1) / zoom_value,
        );
        let view_start = (origin_x + scroll.0, origin_y + scroll.1);
        let base_delta = (
            pointer_delta.0 + view_start.0 - drag.view_origin.0,
            pointer_delta.1 + view_start.1 - drag.view_origin.1,
        );
        let raw = (
            drag.position.0 + base_delta.0,
            drag.position.1 + base_delta.1,
        );
        let delta = (raw.0 - drag.position.0, raw.1 - drag.position.1);
        if !drag_moved() {
            if delta.0.abs() <= 0.5 && delta.1.abs() <= 0.5 {
                return;
            }
            drag_moved.set(true);
        }
        let sizes = node_sizes();
        {
            let mut positions = manual_positions.write();
            for &(id, start) in &drag.positions {
                positions.insert(id, (start.0 + delta.0, start.1 + delta.1));
            }
        }
        let margin = CANVAS_PAD * 2.0;
        let bounds = drag_bounds();
        let mut next_bounds = bounds;
        for &(id, start) in &drag.positions {
            let (nw, nh) = sizes
                .get(&id)
                .copied()
                .unwrap_or((NODE_WIDTH, NODE_HEIGHT));
            let nx = start.0 + delta.0;
            let ny = start.1 + delta.1;
            next_bounds.0 = next_bounds.0.min(nx - margin);
            next_bounds.1 = next_bounds.1.min(ny - margin);
            next_bounds.2 = next_bounds.2.max(nx + nw + margin);
            next_bounds.3 = next_bounds.3.max(ny + nh + margin);
        }
        if next_bounds != bounds {
            let (origin_x, origin_y) = Cell::get(&canvas_origin);
            canvas_origin.set((origin_x.min(next_bounds.0), origin_y.min(next_bounds.1)));
            drag_bounds.set(next_bounds);
        }
    });

    // While a node is dragged, scroll the canvas when the pointer rests in an
    // edge zone. Runs per animation frame, so the speed stays independent of
    // how far the pointer moved or how many pointer events were delivered.
    let loop_drag = update_drag.clone();
    let start_autoscroll = Rc::new(move || {
        let update_drag = loop_drag.clone();
        let canvas_origin = loop_origin.clone();
        spawn(async move {
            let mut last = None::<f64>;
            let mut carry = (0.0f64, 0.0f64);
            loop {
                NextFrame {
                    fired: Rc::new(Cell::new(false)),
                    closure: None,
                }
                .await;
                if drag_state().is_none() {
                    break;
                }
                let Some(element) = mounted().and_then(|data| data.try_as_web_event()) else {
                    break;
                };
                let rect = element.get_bounding_client_rect();
                let point = drag_pointer();
                let now = js_sys::Date::now();
                let elapsed = last.map_or(0.0, |previous| ((now - previous) / 1000.0).min(0.05));
                last = Some(now);
                let speed = (
                    edge_scroll_speed(point.0 - rect.left(), rect.width()),
                    edge_scroll_speed(point.1 - rect.top(), rect.height()),
                );
                carry.0 += speed.0 * elapsed;
                carry.1 += speed.1 * elapsed;
                let step = (carry.0.trunc(), carry.1.trunc());
                carry.0 -= step.0;
                carry.1 -= step.1;
                if step == (0.0, 0.0) {
                    continue;
                }
                // An auto-scroll that runs into an edge of the canvas grows the
                // canvas so the scroll can continue.
                let (origin_x, origin_y) = Cell::get(&canvas_origin);
                let view = (
                    origin_x + element.scroll_left() as f32 / zoom_value,
                    origin_y + element.scroll_top() as f32 / zoom_value,
                );
                let view_size = (
                    element.client_width() as f32 / zoom_value,
                    element.client_height() as f32 / zoom_value,
                );
                let reach = (
                    element.scroll_width() - element.client_width(),
                    element.scroll_height() - element.client_height(),
                );
                let mut bounds = drag_bounds();
                let grown = (step.0 as f32 / zoom_value, step.1 as f32 / zoom_value);
                if step.0 > 0.0 && element.scroll_left() >= reach.0 {
                    bounds.2 = bounds.2.max(view.0 + view_size.0 + DRAG_RUNWAY);
                }
                if step.0 < 0.0 && element.scroll_left() == 0 {
                    bounds.0 = bounds.0.min(view.0 + grown.0);
                }
                if step.1 > 0.0 && element.scroll_top() >= reach.1 {
                    bounds.3 = bounds.3.max(view.1 + view_size.1 + DRAG_RUNWAY);
                }
                if step.1 < 0.0 && element.scroll_top() == 0 {
                    bounds.1 = bounds.1.min(view.1 + grown.1);
                }
                if bounds != drag_bounds() {
                    let mut drag_bounds = drag_bounds;
                    drag_bounds.set(bounds);
                    // Growing towards the start shifts the canvas in the next
                    // render; place the node as if that had already happened.
                    canvas_origin.set((origin_x.min(bounds.0), origin_y.min(bounds.1)));
                }
                element.set_scroll_left((element.scroll_left() as f64 + step.0).max(0.0) as i32);
                element.set_scroll_top((element.scroll_top() as f64 + step.1).max(0.0) as i32);
                update_drag(point);
            }
        });
    });

    use_effect(move || {
        if !center_canvas() {
            return;
        }
        let Some(element) = mounted().and_then(|data| data.try_as_web_event()) else {
            return;
        };
        let width = element.client_width() as f32;
        let height = element.client_height() as f32;
        element.set_scroll_left(((scaled_w - width) / 2.0).round() as i32);
        element.set_scroll_top(((scaled_h - height) / 2.0).round() as i32);
        center_canvas.set(false);
    });

    use_effect(move || {
        if !scroll_home() {
            return;
        }
        let Some(element) = mounted().and_then(|data| data.try_as_web_event()) else {
            return;
        };
        element.set_scroll_left(0);
        element.set_scroll_top(0);
        scroll_home.set(false);
    });

    for (x, y) in positions.values_mut() {
        *x -= left;
        *y -= top;
    }

    let mut project_views: Vec<ProjectNodeView> = Vec::new();
    for link in &external_projects {
        let node_id = -link.project_id;
        let Some(&(x, y)) = positions.get(&node_id) else {
            continue;
        };
        let (name, color, notes) = list_by_id
            .get(&link.project_id)
            .map(|list| {
                (
                    list.name.clone(),
                    list.color.clone(),
                    list.notes.clone(),
                )
            })
            .unwrap_or_else(|| {
                (
                    tr("未分组", "Ungrouped").to_string(),
                    "#a79e91".to_string(),
                    String::new(),
                )
            });
        let size = size_of(node_id);
        let (node_w, node_h) = size;
        let notes_preview = if enlarged_node(size)
            && !crate::richtext::plain_text(&notes).trim().is_empty()
        {
            Some(crate::richtext::sanitize(&notes))
        } else {
            None
        };
        let mut class = String::from("graph-node graph-project");
        if selected_id == Some(node_id) || focused_id == Some(node_id) {
            class.push_str(" selected");
        }
        if topmost_nodes().contains(&node_id) {
            class.push_str(" topmost");
        }
        let dimmed = focus_active && !related.contains(&node_id);
        if dimmed {
            class.push_str(" dimmed");
        }
        project_views.push(ProjectNodeView {
            node_id,
            project_id: link.project_id,
            name,
            color,
            style: format!(
                "left: {x:.1}px; top: {y:.1}px; width: {node_w:.1}px; height: {node_h:.1}px;"
            ),
            class,
            notes_preview,
            size,
            x,
            y,
            waiting: link.waiting.len(),
            prerequisites: link.prerequisites.len(),
            dimmed,
        });
    }

    // ------------------------------------------------------------------ edges
    let mut edge_links: Vec<GraphEdgeLink> = Vec::new();
    for edge in &visible_deps {
        let prerequisite_done = by_id
            .get(&edge.depends_on_id)
            .is_some_and(|todo| todo.completed);
        let risk_edge = by_id
            .get(&edge.todo_id)
            .is_some_and(|todo| is_at_risk(todo, &today))
            || by_id
                .get(&edge.depends_on_id)
                .is_some_and(|todo| is_at_risk(todo, &today));
        edge_links.push(GraphEdgeLink {
            key: format!("edge-{}-{}", edge.todo_id, edge.depends_on_id),
            todo_id: edge.todo_id,
            depends_on_id: edge.depends_on_id,
            done: prerequisite_done,
            risk: risk_edge,
            project: false,
            critical: show_critical && critical_edges.contains(&(edge.todo_id, edge.depends_on_id)),
        });
    }
    for (waiting, linked_project, prerequisites) in &cross_pairs {
        let prerequisite_done = prerequisites
            .iter()
            .all(|id| all_by_id.get(id).is_some_and(|todo| todo.completed));
        let risk_edge = by_id
            .get(waiting)
            .is_some_and(|todo| is_at_risk(todo, &today))
            || prerequisites.iter().any(|id| {
                all_by_id
                    .get(id)
                    .is_some_and(|todo| is_at_risk(todo, &today))
            });
        edge_links.push(GraphEdgeLink {
            key: format!("edge-{}-p{}", waiting, linked_project),
            todo_id: *waiting,
            depends_on_id: -*linked_project,
            done: prerequisite_done,
            risk: risk_edge,
            project: true,
            critical: false,
        });
    }

    // After a re-layout, compute obstacle-free bend points from the positions
    // resolved for this render, so no connector crosses a task card.
    let auto_route_input = auto_route_requested().then(|| {
        let boxes: Vec<RouteBox> = positions
            .iter()
            .map(|(&id, &(x, y))| {
                let (width, height) = size_of(id);
                RouteBox {
                    id,
                    x,
                    y,
                    width,
                    height,
                }
            })
            .collect();
        let edge_inputs: Vec<(String, i64, i64)> = edge_links
            .iter()
            .map(|edge| (edge.key.clone(), edge.depends_on_id, edge.todo_id))
            .collect();
        (boxes, edge_inputs)
    });
    use_effect(move || {
        if !auto_route_requested() {
            return;
        }
        let Some((boxes, edge_inputs)) = auto_route_input.as_ref() else {
            return;
        };
        let routed = route_all_edge_bends(edge_inputs, boxes);
        apply_auto_edge_routes(edge_routes, project_id, &routed);
        auto_route_requested.set(false);
    });

    let routes_snapshot = edge_routes();
    let mut edges: Vec<GraphEdgeView> = Vec::new();
    for edge in &edge_links {
        let (Some(&(source_x, source_y)), Some(&(target_x, target_y))) = (
            positions.get(&edge.depends_on_id),
            positions.get(&edge.todo_id),
        ) else {
            continue;
        };
        // The line always runs prerequisite -> dependent; the arrowhead may
        // sit at either end depending on the persisted direction setting.
        let reverse = arrow_direction == GraphArrowDirection::Reverse;
        // Leave the small 3px gap at whichever end carries the arrowhead so
        // both directions look identical (and the line ends at the arrow).
        let (start_gap, tip_gap): (f32, f32) = if reverse { (3.0, 0.0) } else { (0.0, 3.0) };
        let source_size = size_of(edge.depends_on_id);
        let target_size = size_of(edge.todo_id);
        let default_shape = EdgeLineShape::Curved;
        let stored_route = routes_snapshot.get(&edge.key);
        let auto_routed = stored_route.is_some_and(|route| route.auto_routed);
        let shape = stored_route
            .map(|route| route_shape(route, default_shape))
            .unwrap_or(default_shape);
        let stored_points = stored_route
            .map(|route| route.points.clone())
            .unwrap_or_default();
        let (
            path,
            start,
            tip,
            start_forward,
            end_back,
            bend_points,
            route_segments,
        ) = match shape {
            EdgeLineShape::Straight => {
                if mode == GraphMode::Star {
                    if stored_points.is_empty() {
                        // Straight star edge between node borders, arrow at one end.
                        let sx = source_x + source_size.0 / 2.0;
                        let sy = source_y + source_size.1 / 2.0;
                        let tx = target_x + target_size.0 / 2.0;
                        let ty = target_y + target_size.1 / 2.0;
                        let dx = tx - sx;
                        let dy = ty - sy;
                        let len = (dx * dx + dy * dy).sqrt().max(1.0);
                        let (ux, uy) = (dx / len, dy / len);
                        let reach = |size: (f32, f32), distance: f32| {
                            let along_x = if ux.abs() > 1e-3 {
                                (size.0 / 2.0) / ux.abs()
                            } else {
                                f32::INFINITY
                            };
                            let along_y = if uy.abs() > 1e-3 {
                                (size.1 / 2.0) / uy.abs()
                            } else {
                                f32::INFINITY
                            };
                            along_x.min(along_y) + distance
                        };
                        let start = (
                            sx + ux * reach(source_size, start_gap.max(3.0)),
                            sy + uy * reach(source_size, start_gap.max(3.0)),
                        );
                        let tip = (
                            tx - ux * reach(target_size, tip_gap.max(3.0)),
                            ty - uy * reach(target_size, tip_gap.max(3.0)),
                        );
                        let path = format!(
                            "M {:.1} {:.1} L {:.1} {:.1}",
                            start.0, start.1, tip.0, tip.1
                        );
                        let forward =
                            unit_vector(tip.0 - start.0, tip.1 - start.1, (ux, uy));
                        (
                            path,
                            start,
                            tip,
                            forward,
                            (-forward.0, -forward.1),
                            Vec::new(),
                            vec![(start, tip, 0)],
                        )
                    } else {
                        let source_center = (
                            source_x + source_size.0 / 2.0,
                            source_y + source_size.1 / 2.0,
                        );
                        let target_center = (
                            target_x + target_size.0 / 2.0,
                            target_y + target_size.1 / 2.0,
                        );
                        let first = stored_points[0];
                        let last = *stored_points.last().unwrap_or(&first);
                        let start = border_point_toward(
                            source_center,
                            source_size,
                            first,
                            start_gap.max(3.0),
                        );
                        let tip = border_point_toward(
                            target_center,
                            target_size,
                            last,
                            tip_gap.max(3.0),
                        );
                        let (path, forward, back) =
                            polyline_edge(start, tip, &stored_points);
                        let segments =
                            linear_route_segments(start, tip, &stored_points);
                        (
                            path,
                            start,
                            tip,
                            forward,
                            back,
                            stored_points,
                            segments,
                        )
                    }
                } else {
                    if stored_points.is_empty() {
                        let source_center = (
                            source_x + source_size.0 / 2.0,
                            source_y + source_size.1 / 2.0,
                        );
                        let target_center = (
                            target_x + target_size.0 / 2.0,
                            target_y + target_size.1 / 2.0,
                        );
                        let start = border_point_toward(
                            source_center,
                            source_size,
                            target_center,
                            start_gap.max(3.0),
                        );
                        let tip = border_point_toward(
                            target_center,
                            target_size,
                            source_center,
                            tip_gap.max(3.0),
                        );
                        let path = format!(
                            "M {:.1} {:.1} L {:.1} {:.1}",
                            start.0, start.1, tip.0, tip.1
                        );
                        let forward =
                            unit_vector(tip.0 - start.0, tip.1 - start.1, (1.0, 0.0));
                        (path, start, tip, forward, (-forward.0, -forward.1), Vec::new(), vec![(start, tip, 0)])
                    } else {
                        let source_center = (
                            source_x + source_size.0 / 2.0,
                            source_y + source_size.1 / 2.0,
                        );
                        let target_center = (
                            target_x + target_size.0 / 2.0,
                            target_y + target_size.1 / 2.0,
                        );
                        let first = stored_points[0];
                        let last = *stored_points.last().unwrap_or(&first);
                        let start = border_point_toward(
                            source_center,
                            source_size,
                            first,
                            start_gap.max(3.0),
                        );
                        let tip = border_point_toward(
                            target_center,
                            target_size,
                            last,
                            tip_gap.max(3.0),
                        );
                        let (path, forward, back) =
                            polyline_edge(start, tip, &stored_points);
                        let segments =
                            linear_route_segments(start, tip, &stored_points);
                        (path, start, tip, forward, back, stored_points, segments)
                    }
                }
            }
            EdgeLineShape::Curved => {
                if stored_points.is_empty() {
                    let source_center = (
                        source_x + source_size.0 / 2.0,
                        source_y + source_size.1 / 2.0,
                    );
                    let target_center = (
                        target_x + target_size.0 / 2.0,
                        target_y + target_size.1 / 2.0,
                    );
                    let start = border_point_toward(
                        source_center,
                        source_size,
                        target_center,
                        start_gap.max(3.0),
                    );
                    let tip = border_point_toward(
                        target_center,
                        target_size,
                        source_center,
                        tip_gap.max(3.0),
                    );
                    let source_normal = border_normal(source_center, source_size, start);
                    let target_normal = border_normal(target_center, target_size, tip);
                    let (path, forward) = curved_edge(start, tip, source_normal, target_normal);
                    (path, start, tip, forward, target_normal, Vec::new(), vec![(start, tip, 0)])
                } else {
                    let source_center = (
                        source_x + source_size.0 / 2.0,
                        source_y + source_size.1 / 2.0,
                    );
                    let target_center = (
                        target_x + target_size.0 / 2.0,
                        target_y + target_size.1 / 2.0,
                    );
                    let first = stored_points[0];
                    let last = *stored_points.last().unwrap_or(&first);
                    let start = border_point_toward(
                        source_center,
                        source_size,
                        first,
                        start_gap.max(3.0),
                    );
                    let tip = border_point_toward(
                        target_center,
                        target_size,
                        last,
                        tip_gap.max(3.0),
                    );
                    let (path, forward, back) = if auto_routed {
                        rounded_route_edge(start, tip, &stored_points)
                    } else {
                        curved_spline_edge(start, tip, &stored_points)
                    };
                    let segments =
                        linear_route_segments(start, tip, &stored_points);
                    (path, start, tip, forward, back, stored_points, segments)
                }
            }
        };

        let (arrow_tip, arrow_back) = if reverse {
            // `a <- b` means a is b's prerequisite: the arrow points back at
            // the prerequisite. `start` already sits 3px off its border.
            (start, start_forward)
        } else {
            (tip, end_back)
        };
        let arrow_path = arrowhead(arrow_tip, arrow_back);

        let base_class = if edge.done {
            "edge-done"
        } else {
            "edge-blocking"
        };
        let relation_class = if focus_active {
            if related.contains(&edge.todo_id) && related.contains(&edge.depends_on_id) {
                "related"
            } else {
                "dimmed"
            }
        } else {
            ""
        };
        let edge_is_related = relation_class == "related";
        let critical_class = if show_critical {
            if edge.critical {
                " critical"
            } else {
                " critical-dimmed"
            }
        } else {
            ""
        };
        let project_class = if edge.project { " edge-project" } else { "" };
        let risk_class = if edge.risk { " is-risk" } else { "" };
        let selected_class = if selected_edge_key.as_deref() == Some(edge.key.as_str()) {
            " selected"
        } else {
            ""
        };
        let ghost_midpoint = if bend_points.is_empty() && !auto_routed {
            Some(match shape {
                EdgeLineShape::Straight => (
                    (start.0 + tip.0) / 2.0,
                    (start.1 + tip.1) / 2.0,
                ),
                EdgeLineShape::Curved => {
                    let source_center = (
                        source_x + source_size.0 / 2.0,
                        source_y + source_size.1 / 2.0,
                    );
                    let target_center = (
                        target_x + target_size.0 / 2.0,
                        target_y + target_size.1 / 2.0,
                    );
                    let source_normal = border_normal(source_center, source_size, start);
                    let target_normal = border_normal(target_center, target_size, tip);
                    curved_edge_midpoint(start, tip, source_normal, target_normal)
                }
            })
        } else {
            None
        };
        edges.push(GraphEdgeView {
            key: edge.key.clone(),
            path,
            arrow_path,
            class: format!(
                "graph-edge {base_class} {relation_class}{critical_class}{project_class}{risk_class}{selected_class}"
            ),
            arrow_class: format!(
                "graph-arrow {base_class} {relation_class}{critical_class}{project_class}{risk_class}{selected_class}"
            ),
            shape,
            auto_routed,
            ghost_midpoint,
            bend_points,
            route_segments,
            related: edge_is_related,
            done: edge.done,
            risk: edge.risk,
            critical: edge.critical,
            critical_dimmed: show_critical && !edge.critical,
            project: edge.project,
            prerequisite_id: edge.depends_on_id,
            dependent_id: edge.todo_id,
            start,
            end: tip,
            tip: arrow_tip,
        });
    }
    let focus_edges: Vec<GraphEdgeView> =
        edges.iter().filter(|edge| edge.related).cloned().collect();
    let selected_bend_edge = selected_edge_key.as_deref().and_then(|key| {
        edges
            .iter()
            .find(|edge| edge.key == key)
            .cloned()
    });

    // Dependencies represented by the selected edge. A cross-project edge
    // aggregates every prerequisite the waiting task has in that project.
    let selected_edge_removals = selected_edge_key.as_deref().and_then(|key| {
        edges.iter().find(|edge| edge.key == key).and_then(|edge| {
            if edge.project {
                cross_pairs
                    .iter()
                    .find(|(waiting, linked_project, _)| {
                        *waiting == edge.dependent_id && -*linked_project == edge.prerequisite_id
                    })
                    .map(|(waiting, _, prerequisites)| {
                        prerequisites
                            .iter()
                            .map(|prerequisite| (*prerequisite, *waiting))
                            .collect::<Vec<_>>()
                    })
                    .filter(|removals| !removals.is_empty())
            } else {
                Some(vec![(edge.prerequisite_id, edge.dependent_id)])
            }
        })
    });
    let has_selected_edge = selected_edge_removals.is_some();
    let selected_edge_removals = Rc::new(selected_edge_removals);
    let mut delete_edge_now =
        move |live: &Rc<RefCell<HashMap<i64, (f32, f32)>>>, removed: Vec<(i64, i64)>| {
            if let Some(key) = selected_edge() {
                remove_edge_route(edge_routes, project_id, &key);
            }
            selected_edge.set(None);
            edge_menu.set(None);
            freeze_graph_positions(manual_positions, live, project_id);
            on_relink.call(DependencyChange {
                removed,
                added: Vec::new(),
            });
        };
    let hotkey_edge_removals = selected_edge_removals.clone();
    let menu_edge_removals = selected_edge_removals.clone();

    // ------------------------------------------------------------------ nodes
    let mut node_views: Vec<GraphNodeView> = Vec::new();
    for placement in &layout.points {
        let Some(todo) = by_id.get(&placement.todo_id).copied() else {
            continue;
        };
        let prerequisites = direct_dependencies(todo.id, &dependencies);
        let blocked_count = prerequisites
            .iter()
            .filter(|id| all_by_id.get(id).is_some_and(|item| !item.completed))
            .count();

        let at_risk = is_at_risk(todo, &today);
        let mut class = String::from("graph-node");
        if todo.completed {
            class.push_str(" state-completed");
        } else if blocked_count > 0 {
            class.push_str(" state-blocked");
        } else {
            class.push_str(" state-ready");
        }
        if at_risk {
            class.push_str(" at-risk");
        }
        if todo.external {
            class.push_str(" external");
        }
        let on_critical = show_critical && critical_ids.contains(&todo.id);
        if show_critical {
            if on_critical {
                class.push_str(" critical");
            } else {
                class.push_str(" critical-dimmed");
            }
        }
        if selected_id == Some(todo.id)
            || focused_id == Some(todo.id)
            || multi_selected().contains(&todo.id)
        {
            class.push_str(" selected");
        }
        if link_drag().and_then(|drag| drag.target) == Some(todo.id) {
            class.push_str(" link-target");
        }
        if focus_active && !related.contains(&todo.id) {
            class.push_str(" dimmed");
        }

        let status = if todo.completed {
            tr("已完成", "Done").to_string()
        } else if blocked_count > 0 {
            tf(
                format!("等待 {blocked_count} 项"),
                format!("Waiting on {blocked_count}"),
            )
        } else if todo.external {
            tr("等待外部", "Waiting").to_string()
        } else if prerequisites.is_empty() {
            tr("可开始", "Ready").to_string()
        } else {
            tr("前置已就绪", "Prerequisites ready").to_string()
        };

        let (list_name, list_color) = list_by_id
            .get(&todo.list_id)
            .map(|list| (list.name.clone(), list.color.clone()))
            .unwrap_or_else(|| (tr("未分组", "Ungrouped").to_string(), "#A79E91".to_string()));
        let (due_label, due_state) = match todo.due_date.as_deref() {
            Some(due) => {
                let (label, state) = date::short_due_pill(due, &today, todo.completed);
                (Some(label), state)
            }
            None => (None, "normal"),
        };
        let (x, y) = positions
            .get(&todo.id)
            .copied()
            .unwrap_or((CANVAS_PAD, CANVAS_PAD));

        if drag_moved() && drag_state().is_some_and(|drag| drag.ids.contains(&todo.id)) {
            class.push_str(" dragging");
        }
        if topmost_nodes().contains(&todo.id) {
            class.push_str(" topmost");
        }
        let (node_w, node_h) = size_of(todo.id);
        let enlarged = enlarged_node((node_w, node_h));
        // Enlarged cards make room for the notes preview and the latest AI
        // action result summary.
        let notes_preview = if enlarged
            && !crate::richtext::plain_text(&todo.notes).trim().is_empty()
        {
            Some(crate::richtext::sanitize(&todo.notes))
        } else {
            None
        };
        let ai_configured = ai_actions
            .iter()
            .any(|action| action.todo_id == todo.id && action.enabled);
        let ai_latest = latest_run_for_task(&ai_runs, todo.id);
        let ai_previews: Vec<NodeAiPreview> = if enlarged {
            AiTrigger::ALL
                .into_iter()
                .filter_map(|trigger| {
                    let run = latest_ai_run(&ai_runs, todo.id, trigger)?;
                    let key = format!("{}:{}", todo.id, trigger.as_str());
                    let text = if !run.result.trim().is_empty() {
                        run.result.clone()
                    } else if !run.error.trim().is_empty() {
                        run.error.clone()
                    } else {
                        status_label(run.status).to_string()
                    };
                    let summary = excerpt(&text, 56);
                    let icon = trigger_icon(trigger);
                    let kind_class = trigger_kind_class(trigger);
                    Some(NodeAiPreview {
                        expanded: expanded_ai().contains(&key),
                        key,
                        trigger_label: trigger_label(trigger).to_string(),
                        icon,
                        kind_class,
                        status: status_label(run.status).to_string(),
                        class: status_class(run.status),
                        meta: run_meta_label(run),
                        text,
                        summary,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let (ai_badge, ai_class, ai_icon, ai_label) = if let Some(run) = ai_latest {
            let icon = match run.status {
                super_todo_core::AiRunStatus::Succeeded => "check",
                super_todo_core::AiRunStatus::Failed => "alert",
                _ => "sparkle",
            };
            (
                Some("AI".to_string()),
                status_class(run.status).to_string(),
                icon,
                status_label(run.status).to_string(),
            )
        } else if ai_configured {
            (
                Some("AI".to_string()),
                "ai-configured".to_string(),
                "sparkle",
                t("ai.row.configured").to_string(),
            )
        } else {
            (None, String::new(), "sparkle", String::new())
        };
        let ai_class = if ai_badge.is_some() && at_risk {
            format!("{ai_class} shifted")
        } else {
            ai_class
        };
        let ai_title = ai_badge
            .as_ref()
            .map(|_| format!("{} · {}", t("ai.title"), ai_label))
            .unwrap_or_default();
        if ai_badge.is_some() {
            class.push_str(" has-ai");
        }
        node_views.push(GraphNodeView {
            id: todo.id,
            title: todo.title.clone(),
            class,
            style: format!(
                "left: {x:.1}px; top: {y:.1}px; width: {node_w:.1}px; height: {node_h:.1}px;"
            ),
            notes_preview,
            ai_previews,
            size: (node_w, node_h),
            x,
            y,
            completed: todo.completed,
            blocked: blocked_count > 0 && !todo.completed,
            status,
            list_name,
            list_color,
            due_label,
            due_state,
            at_risk,
            external: todo.external,
            critical: on_critical,
            critical_dimmed: show_critical && !on_critical,
            ai_badge,
            ai_class,
            ai_title,
            ai_icon,
        });
    }

    // Convert a client pointer into canvas-local coordinates. Node positions,
    // edge anchors and bend points all live in this space.
    let pointer_to_canvas = Rc::new(move |point: (f64, f64)| -> Option<(f32, f32)> {
        let element = mounted().and_then(|data| data.try_as_web_event())?;
        let rect = element.get_bounding_client_rect();
        Some((
            ((point.0 - rect.left() + element.scroll_left() as f64) / zoom_value as f64) as f32,
            ((point.1 - rect.top() + element.scroll_top() as f64) / zoom_value as f64) as f32,
        ))
    });
    let world_positions: Rc<HashMap<i64, (f32, f32)>> = Rc::new(
        positions
            .iter()
            .map(|(&id, &(x, y))| (id, (x + left, y + top)))
            .collect(),
    );
    let marquee_nodes = node_views.clone();
    let marquee_pointer = pointer_to_canvas.clone();
    let update_marquee = Rc::new(RefCell::new(move |point: (f64, f64)| {
        let Some(mut drag) = marquee() else {
            return;
        };
        let Some(canvas) = marquee_pointer(point) else {
            return;
        };
        drag.current = canvas;
        let dx = point.0 - drag.start_client.0;
        let dy = point.1 - drag.start_client.1;
        if !drag.moved && dx * dx + dy * dy > 9.0 {
            drag.moved = true;
        }
        if drag.moved {
            let rect_left = drag.start.0.min(canvas.0);
            let rect_right = drag.start.0.max(canvas.0);
            let rect_top = drag.start.1.min(canvas.1);
            let rect_bottom = drag.start.1.max(canvas.1);
            let mut next = if drag.additive {
                marquee_base()
            } else {
                BTreeSet::new()
            };
            for node in marquee_nodes.iter() {
                let size = size_of(node.id);
                if node.x < rect_right
                    && node.x + size.0 > rect_left
                    && node.y < rect_bottom
                    && node.y + size.1 > rect_top
                {
                    next.insert(node.id);
                }
            }
            multi_selected.set(next);
            selected.set(None);
            selected_edge.set(None);
        }
        marquee.set(Some(drag));
    }));
    // Translate a client pointer into canvas coordinates and find the task
    // card underneath it. Hit testing in canvas space also works while the
    // canvas is scrolled or zoomed, and avoids relying on pointer capture.
    let hit_nodes = node_views.clone();
    let update_link_drag = Rc::new(RefCell::new(move |point: (f64, f64)| {
        let Some(mut drag) = link_drag() else {
            return;
        };
        drag.pointer = point;
        if !drag.moved {
            let dx = point.0 - drag.start.0;
            let dy = point.1 - drag.start.1;
            // A plain click on a line must not remove the dependency.
            drag.moved = dx * dx + dy * dy > 36.0;
        }
        drag.target = None;
        drag.over_node = false;
        drag.canvas = (0.0, 0.0);
        if let Some(element) = mounted().and_then(|data| data.try_as_web_event()) {
            let rect = element.get_bounding_client_rect();
            // Node positions, edge anchors and bend points are all expressed in
            // canvas-local coordinates (the render shifts world positions by
            // the canvas origin), so convert the pointer without re-adding the
            // origin. Otherwise a canvas that grew left/up offsets the dragged
            // link line by the origin distance.
            let canvas = (
                ((point.0 - rect.left() + element.scroll_left() as f64) / zoom_value as f64) as f32,
                ((point.1 - rect.top() + element.scroll_top() as f64) / zoom_value as f64) as f32,
            );
            if drag.down_canvas.is_none() {
                drag.down_canvas = Some(canvas);
            }
            let mut target_rect: Option<(i64, (f32, f32))> = None;
            for node in hit_nodes.iter().rev() {
                let size = size_of(node.id);
                if canvas.0 >= node.x
                    && canvas.0 <= node.x + size.0
                    && canvas.1 >= node.y
                    && canvas.1 <= node.y + size.1
                {
                    drag.over_node = true;
                    // Dropping on the anchor or on the edge's current partner
                    // is a no-op, not a removal.
                    if node.id != drag.anchor_id && Some(node.id) != drag.previous_partner_id {
                        drag.target = Some(node.id);
                        target_rect = Some((node.id, (node.x, node.y)));
                    }
                    break;
                }
            }
            let anchor_rect = hit_nodes
                .iter()
                .find(|node| node.id == drag.anchor_id)
                .map(|node| (node.x, node.y));
            if let Some(anchor) = anchor_rect {
                let anchor_size = size_of(drag.anchor_id);
                if let Some((target_id, target)) = target_rect {
                    let target_size = size_of(target_id);
                    let (source_side, target_side) = dynamic_edge_sides(
                        anchor,
                        target,
                        mode,
                        anchor_size,
                        target_size,
                    );
                    let (ox, oy) = source_side.anchor(anchor.0, anchor.1, anchor_size);
                    let (onx, ony) = source_side.normal();
                    drag.origin_side = source_side;
                    drag.origin = (ox + onx * 3.0, oy + ony * 3.0);
                    let (tx, ty) = target_side.anchor(target.0, target.1, target_size);
                    let (tnx, tny) = target_side.normal();
                    drag.canvas = (tx + tnx * 3.0, ty + tny * 3.0);
                } else {
                    let side = side_toward_point(anchor, canvas, anchor_size);
                    let (ox, oy) = side.anchor(anchor.0, anchor.1, anchor_size);
                    let (nx, ny) = side.normal();
                    drag.origin_side = side;
                    drag.origin = (ox + nx * 3.0, oy + ny * 3.0);
                    drag.canvas = canvas;
                }
            } else {
                drag.canvas = canvas;
            }
        }
        link_drag.set(Some(drag));
    }));

    // --------------------------------------------------------------- inspector
    let inspector: Option<(Todo, Vec<(Todo, bool)>, Vec<(Todo, bool)>, Vec<String>)> = selected_id
        .and_then(|id| {
            let todo = by_id.get(&id).copied()?.clone();
            let relations = |ids: Vec<i64>| -> Vec<(Todo, bool)> {
                ids.iter()
                    .filter_map(|dep_id| {
                        all_by_id
                            .get(dep_id)
                            .map(|item| ((*item).clone(), visible_ids.contains(dep_id)))
                    })
                    .collect()
            };
            let prerequisites = relations(direct_dependencies(id, &dependencies));
            let dependents = relations(direct_dependents(id, &dependencies));
            let blockers: Vec<String> = prerequisites
                .iter()
                .filter(|(item, _)| !item.completed)
                .map(|(item, _)| item.title.clone())
                .collect();
            Some((todo, prerequisites, dependents, blockers))
        });

    let inspector_view: Element = if let Some((
        focus,
        prereq_todos,
        dependent_todos,
        blocked_names,
    )) = inspector
    {
        {
            let focus_id = focus.id;
            let focus_completed = focus.completed;
            let focus_external = focus.external;
            let focus_title = focus.title.clone();
            let edit_todo = focus.clone();
            let blocked_count = blocked_names.len();
            let state_class = if focus_completed {
                "state-completed"
            } else if blocked_count > 0 {
                "state-blocked"
            } else {
                "state-ready"
            };
            let state_icon = if focus_completed {
                "check"
            } else if blocked_count > 0 {
                "lock"
            } else {
                "sparkle"
            };
            let status_sentence = if focus_completed {
                let done_at = focus
                    .completed_at
                    .map(date::format_completed)
                    .unwrap_or_else(|| tr("已完成", "Done").to_string());
                if dependent_todos.is_empty() {
                    format!("{done_at}.")
                } else {
                    tf(
                        format!("{done_at}，已解锁 {} 个后续任务。", dependent_todos.len()),
                        format!(
                            "{done_at}, unlocking {} following task{}.",
                            dependent_todos.len(),
                            if dependent_todos.len() == 1 { "" } else { "s" }
                        ),
                    )
                }
            } else if blocked_count > 0 {
                tf(
                    format!(
                        "还在等待 {blocked_count} 项前置任务：{}。完成它们之后才能勾选此任务。",
                        blocked_names.join("、")
                    ),
                    format!(
                        "Still waiting on {blocked_count} prerequisite{}: {}. Finish them before completing this task.",
                        if blocked_count == 1 { "" } else { "s" },
                        blocked_names.join(", ")
                    ),
                )
            } else if focus_external {
                if prereq_todos.is_empty() {
                    tr(
                        "外部任务：依赖其他人或外部条件，需要等待对方推进。",
                        "External task: waits on other people or outside conditions.",
                    )
                    .to_string()
                } else {
                    tr(
                        "前置任务都已完成，接下来需要等待其他人或外部条件推进。",
                        "All prerequisites are done; now it waits on other people or outside conditions.",
                    )
                    .to_string()
                }
            } else if !prereq_todos.is_empty() {
                tr(
                    "所有前置任务都已完成，可以开始处理。",
                    "All prerequisites are done; this task can start.",
                )
                .to_string()
            } else {
                tr(
                    "没有前置依赖，可以随时开始。",
                    "No prerequisites; it can start anytime.",
                )
                .to_string()
            };
            let complete_title = if blocked_count > 0 {
                tf(
                    format!("先完成前置任务：{}", blocked_names.join("、")),
                    format!(
                        "Finish the prerequisites first: {}",
                        blocked_names.join(", ")
                    ),
                )
            } else {
                tr("标记为已完成", "Mark as done").to_string()
            };
            let focus_risk = focus.risk_date.clone();
            let focus_at_risk = is_at_risk(&focus, &today);

            rsx! {
                div { class: "modal-overlay graph-inspector-overlay", role: "presentation",
                    div {
                        class: "modal-backdrop",
                        onclick: move |_| {
                            focused.set(None);
                            selected.set(None);
                            multi_selected.set(BTreeSet::new());
                        },
                    }
                    div {
                        class: "modal-card graph-inspector",
                        role: "dialog",
                        aria_modal: "true",
                        aria_label: tr("任务依赖详情", "Task dependency details"),
                    div { class: "inspector-head",
                        div { class: "inspector-title-row",
                            span { class: "inspector-state {state_class}", Icon { name: state_icon, size: 14 } }
                            h3 { class: "inspector-title", "{focus_title}" }
                            if focus_external {
                                span {
                                    class: "inspector-external",
                                    title: tr(
                                        "外部任务：依赖其他人或外部条件",
                                        "External task: waits on other people or outside conditions",
                                    ),
                                    Icon { name: "external", size: 11 }
                                    {tr("外部", "External")}
                                }
                            }
                        }
                        div { class: "inspector-actions",
                            if focus_completed {
                                button {
                                    class: "btn-secondary btn-small",
                                    onclick: move |_| on_toggle.call(focus_id),
                                    Icon { name: "restore", size: 14 }
                                    {tr("恢复为待办", "Reopen")}
                                }
                            } else {
                                button {
                                    class: "btn-primary btn-small",
                                    disabled: blocked_count > 0,
                                    title: "{complete_title}",
                                    onclick: move |_| on_toggle.call(focus_id),
                                    Icon { name: "check", size: 14 }
                                    if blocked_count > 0 { {tr("等待前置完成", "Waiting on prerequisites")} } else { {tr("标记为完成", "Mark done")} }
                                }
                            }
                            button {
                                class: "btn-secondary btn-small",
                                onclick: move |_| {
                                    focused.set(None);
                                    selected.set(None);
                                    multi_selected.set(BTreeSet::new());
                                    on_edit.call(edit_todo.clone());
                                },
                                Icon { name: "edit", size: 14 }
                                {tr("编辑任务与依赖", "Edit task & dependencies")}
                            }
                            button {
                                class: "icon-btn graph-inspector-close",
                                title: tr("关闭", "Close"),
                                aria_label: tr("关闭任务详情", "Close task details"),
                                onclick: move |_| {
                                    focused.set(None);
                                    selected.set(None);
                                    multi_selected.set(BTreeSet::new());
                                },
                                Icon { name: "close", size: 17 }
                            }
                        }
                    }

                    p { class: "inspector-summary", "{status_sentence}" }

                    if let Some(risk) = focus_risk {
                        div { class: if focus_at_risk { "inspector-risk at-risk" } else { "inspector-risk" },
                            Icon { name: "alert", size: 13 }
                            span { {tf(format!("风险阈值：{risk}"), format!("Risk threshold: {risk}"))} }
                            if focus_at_risk {
                                span { class: "inspector-risk-tag", "{date::risk_pill(&risk, &today)}" }
                            } else {
                                span { class: "inspector-risk-note", {tr("尚未超期", "Not overdue yet")} }
                            }
                        }
                    }

                    div { class: "inspector-relations",
                        div { class: "relation-col",
                            div { class: "relation-label", {tf(format!("前置任务 · {}", prereq_todos.len()), format!("Prerequisites · {}", prereq_todos.len()))} }
                            if prereq_todos.is_empty() {
                                span { class: "relation-empty", {tr("无，可直接开始", "None, ready to start")} }
                            }
                            for (pre, internal) in prereq_todos {
                                {
                                    let pre_id = pre.id;
                                    let pre_title = shorten(&pre.title, 18);
                                    let pre_done = pre.completed;
                                    let pre_project = list_by_id
                                        .get(&pre.list_id)
                                        .map(|list| list.name.clone())
                                        .unwrap_or_else(|| tr("未分组", "Ungrouped").to_string());
                                    rsx! {
                                        if internal {
                                            button {
                                                key: "pre-{pre_id}",
                                                class: if pre_done { "relation-chip done" } else { "relation-chip blocked" },
                                                title: "{pre.title}",
                                                onclick: move |_| {
                                                    selected_edge.set(None);
                                                    focused.set(Some(pre_id));
                                                    selected.set(Some(pre_id));
                                                },
                                                if pre_done {
                                                    Icon { name: "check", size: 11 }
                                                } else {
                                                    Icon { name: "lock", size: 11 }
                                                }
                                                span { class: "relation-chip-title", "{pre_title}" }
                                            }
                                        } else {
                                            span {
                                                key: "pre-ext-{pre_id}",
                                                class: if pre_done { "relation-chip external done" } else { "relation-chip external blocked" },
                                                title: tf(
                                                    format!("{} · 属于「{}」", pre.title, pre_project),
                                                    format!("{} · belongs to \"{}\"", pre.title, pre_project),
                                                ),
                                                if pre_done {
                                                    Icon { name: "check", size: 11 }
                                                } else {
                                                    Icon { name: "lock", size: 11 }
                                                }
                                                span { class: "relation-chip-title", "{pre_title}" }
                                                span { class: "relation-chip-project", "{pre_project}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        div { class: "relation-divider", Icon { name: "arrow-right", size: 16 } }
                        div { class: "relation-col",
                            div { class: "relation-label", {tf(format!("后续任务 · {}", dependent_todos.len()), format!("Dependents · {}", dependent_todos.len()))} }
                            if dependent_todos.is_empty() {
                                span { class: "relation-empty", {tr("暂无任务依赖它", "Nothing depends on it yet")} }
                            }
                            for (dep, internal) in dependent_todos {
                                {
                                    let dep_id = dep.id;
                                    let dep_title = shorten(&dep.title, 18);
                                    let dep_done = dep.completed;
                                    let dep_project = list_by_id
                                        .get(&dep.list_id)
                                        .map(|list| list.name.clone())
                                        .unwrap_or_else(|| tr("未分组", "Ungrouped").to_string());
                                    rsx! {
                                        if internal {
                                            button {
                                                key: "dep-{dep_id}",
                                                class: if dep_done { "relation-chip done" } else { "relation-chip" },
                                                title: "{dep.title}",
                                                onclick: move |_| {
                                                    selected_edge.set(None);
                                                    focused.set(Some(dep_id));
                                                    selected.set(Some(dep_id));
                                                },
                                                if dep_done {
                                                    Icon { name: "check", size: 11 }
                                                } else {
                                                    Icon { name: "arrow-right", size: 11 }
                                                }
                                                span { class: "relation-chip-title", "{dep_title}" }
                                            }
                                        } else {
                                            span {
                                                key: "dep-ext-{dep_id}",
                                                class: if dep_done { "relation-chip external done" } else { "relation-chip external" },
                                                title: tf(
                                                    format!("{} · 属于「{}」", dep.title, dep_project),
                                                    format!("{} · belongs to \"{}\"", dep.title, dep_project),
                                                ),
                                                if dep_done {
                                                    Icon { name: "check", size: 11 }
                                                } else {
                                                    Icon { name: "arrow-right", size: 11 }
                                                }
                                                span { class: "relation-chip-title", "{dep_title}" }
                                                span { class: "relation-chip-project", "{dep_project}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    }
                }
            }
        }
    } else {
        rsx! {}
    };

    // Payload for the canvas renderer that draws the PNG export. The image
    // shows the whole graph (not just the scrolled viewport), including the
    // current theme and critical-path highlighting.
    let now = js_sys::Date::new_0();
    let has_export_nodes = !node_views.is_empty() || !project_views.is_empty();
    let export_payload: Option<String> = if node_views.is_empty() {
        None
    } else {
        let mut export_nodes: Vec<serde_json::Value> = node_views
            .iter()
            .map(|node| {
                serde_json::json!({
                    "x": node.x,
                    "y": node.y,
                    "w": node.size.0,
                    "h": node.size.1,
                    "notes": node.notes_preview,
                    "title": node.title,
                    "list": node.list_name,
                    "listColor": node.list_color,
                    "due": node.due_label,
                    "dueState": node.due_state,
                    "status": node.status,
                    "state": if node.completed {
                        "completed"
                    } else if node.blocked {
                        "blocked"
                    } else {
                        "ready"
                    },
                    "external": node.external,
                    "atRisk": node.at_risk,
                    "critical": node.critical,
                    "dimmed": node.critical_dimmed,
                })
            })
            .collect();
        for project in &project_views {
            export_nodes.push(serde_json::json!({
                "x": project.x,
                "y": project.y,
                "w": project.size.0,
                "h": project.size.1,
                "notes": project.notes_preview,
                "title": project.name,
                "color": project.color,
                "waiting": project.waiting,
                "prerequisites": project.prerequisites,
                "project": true,
                "dimmed": project.dimmed,
            }));
        }
        let export_edges: Vec<serde_json::Value> = edges
            .iter()
            .map(|edge| {
                serde_json::json!({
                    "path": edge.path,
                    "arrow": edge.arrow_path,
                    "done": edge.done,
                    "risk": edge.risk,
                    "critical": edge.critical,
                    "dimmed": edge.critical_dimmed,
                    "project": edge.project,
                })
            })
            .collect();
        Some(
            serde_json::json!({
                "title": tf(
                    format!("依赖图谱 · {project_name}"),
                    format!("Dependency graph · {project_name}"),
                ),
                "subtitle": tf(
                    format!(
                        "{project_name} · {} 个任务 · {} 条依赖 · 导出于 {:04}-{:02}-{:02} {:02}:{:02}",
                        scoped_todos.len(),
                        link_count,
                        now.get_full_year(),
                        now.get_month() + 1,
                        now.get_date(),
                        now.get_hours(),
                        now.get_minutes(),
                    ),
                    format!(
                        "{project_name} · {} task{} · {} link{} · exported {:04}-{:02}-{:02} {:02}:{:02}",
                        scoped_todos.len(),
                        if scoped_todos.len() == 1 { "" } else { "s" },
                        link_count,
                        if link_count == 1 { "" } else { "s" },
                        now.get_full_year(),
                        now.get_month() + 1,
                        now.get_date(),
                        now.get_hours(),
                        now.get_minutes(),
                    ),
                ),
                "nodes": export_nodes,
                "edges": export_edges,
            })
            .to_string(),
        )
    };
    let export_file_name = format!(
        "super-todo-graph-{project_name}-{:04}{:02}{:02}-{:02}{:02}.png",
        now.get_full_year(),
        now.get_month() + 1,
        now.get_date(),
        now.get_hours(),
        now.get_minutes(),
    );
    let export_click = move |_| {
        if exporting() {
            return;
        }
        let Some(payload) = export_payload.clone() else {
            on_export_image.call(Err(tr(
                "图谱中还没有可导出的任务",
                "There are no tasks to export yet",
            )
            .to_string()));
            return;
        };
        let data = graph_png(&payload);
        if data.is_empty() {
            on_export_image.call(Err(
                tr("生成图片失败", "Could not render the image").to_string()
            ));
            return;
        }
        exporting.set(true);
        let file_name = export_file_name.clone();
        let on_export_image = on_export_image;
        spawn(async move {
            let result = api::export_graph_image(data, file_name).await;
            exporting.set(false);
            on_export_image.call(result);
        });
    };

    let mut switch_mode = move |next: GraphMode| {
        let previous_mode = graph_mode();
        let before_positions = manual_positions();
        graph_mode.set(next);
        save_graph_layout(next.as_str());
        // Hand-placed nodes belong to the previous arrangement.
        manual_positions.set(HashMap::new());
        drag_state.set(None);
        drag_before_positions.set(None);
        drag_bounds.set((0.0, 0.0, 0.0, 0.0));
        store_graph_positions(project_id, &HashMap::new());
        auto_route_requested.set(true);
        match next {
            GraphMode::Horizontal | GraphMode::Star => center_canvas.set(true),
            GraphMode::Vertical | GraphMode::Tree => scroll_home.set(true),
        }
        on_history.call(GraphHistoryChange {
            project_id,
            before_positions,
            before_layout_mode: Some(previous_mode.as_str().to_string()),
            message: tr("已切换图谱排列方式", "Changed graph layout").to_string(),
        });
    };

    let (arrow_label, arrow_title) = match arrow_direction {
        GraphArrowDirection::Forward => (
            tr("前置→后续", "Prereq → Dependent"),
            tr(
                "箭头从前置任务指向后续任务；点击反转",
                "Arrows point from a prerequisite to its dependent; click to reverse",
            ),
        ),
        GraphArrowDirection::Reverse => (
            tr("后续→前置", "Dependent → Prereq"),
            tr(
                "箭头从后续任务指向前置任务；点击反转",
                "Arrows point from a dependent to its prerequisite; click to reverse",
            ),
        ),
    };

    let marquee_rect = marquee().filter(|drag| drag.moved).map(|drag| {
        let x = drag.start.0.min(drag.current.0);
        let y = drag.start.1.min(drag.current.1);
        (
            x,
            y,
            (drag.start.0 - drag.current.0).abs(),
            (drag.start.1 - drag.current.1).abs(),
        )
    });
    let live_positions_for_pointerup = live_positions.clone();
    let live_positions_for_delete_hotkey = live_positions.clone();
    let live_positions_for_delete_menu = live_positions.clone();
    rsx! {
        if has_graph {
            // The layout row and the flow legend are part of the canvas frame:
            // keep them on screen before any dependency exists so adding the
            // first link does not pop the frame in and shift every node.
            div { class: "graph-layouts",
                span { class: "layouts-label", {tr("排列方式", "Layout")} }
                div { class: "layout-switch", role: "group", aria_label: tr("排列方式", "Layout"),
                    for option in GraphMode::ALL {
                        button {
                            key: "layout-{option.as_str()}",
                            r#type: "button",
                            class: if option == mode { "layout-option active" } else { "layout-option" },
                            aria_pressed: if option == mode { "true" } else { "false" },
                            title: tf(
                                format!("按{}排列任务", mode_label(option)),
                                format!("Arrange tasks: {}", mode_label(option)),
                            ),
                            onclick: move |_| switch_mode(option),
                            "{mode_label(option)}"
                        }
                    }
                }
            }
            div { class: "graph-legend",
                span { class: "legend-title", {tr("流向", "Flow")} }
                span { class: "legend-item",
                    span { class: "legend-line done" }
                    {tr("已完成", "Done")}
                }
                span { class: "legend-item",
                    span { class: "legend-line blocking" }
                    {tr("未完成", "Open")}
                }
                span { class: "legend-item",
                    span { class: "legend-line risk" }
                    {tr("风险", "Risk")}
                }
                span { class: "legend-item",
                    span { class: "legend-line critical" }
                    {tr("关键", "Key")}
                }
                if !cross_edges.is_empty() {
                    span { class: "legend-item",
                        span { class: "legend-line project" }
                        {tr("跨项目", "Project")}
                    }
                }
                div { class: "graph-controls",
                    button {
                        id: "graph-undo",
                        class: "graph-control graph-undo",
                        r#type: "button",
                        title: tr("回退 (Ctrl/Cmd+Z)", "Undo (Ctrl/Cmd+Z)"),
                        aria_label: tr("回退", "Undo"),
                        disabled: !can_undo,
                        onclick: move |_| on_undo.call(()),
                        Icon { name: "restore", size: 14 }
                        span { {tr("回退", "Undo")} }
                    }
                    button {
                        id: "graph-redo",
                        class: "graph-control graph-redo",
                        r#type: "button",
                        title: tr("重做 (Ctrl/Cmd+Shift+Z)", "Redo (Ctrl/Cmd+Shift+Z)"),
                        aria_label: tr("重做", "Redo"),
                        disabled: !can_redo,
                        onclick: move |_| on_redo.call(()),
                        Icon { name: "redo", size: 14 }
                        span { {tr("重做", "Redo")} }
                    }
                    button {
                        class: "graph-control",
                        r#type: "button",
                        title: tr("缩小画布", "Zoom out"),
                        aria_label: tr("缩小画布", "Zoom out"),
                        disabled: zoom_value <= MIN_ZOOM,
                        onclick: move |_| {
                            zoom.set((zoom() - 0.1).max(MIN_ZOOM));
                            persist_viewport();
                        },
                        Icon { name: "minus", size: 14 }
                    }
                    button {
                        class: "graph-zoom-value",
                        r#type: "button",
                        title: tr("重置缩放", "Reset zoom"),
                        aria_label: tr("重置缩放", "Reset zoom"),
                        onclick: move |_| {
                            zoom.set(1.0);
                            persist_viewport();
                        },
                        "{zoom_percent}"
                    }
                    button {
                        class: "graph-control",
                        r#type: "button",
                        title: tr("放大画布", "Zoom in"),
                        aria_label: tr("放大画布", "Zoom in"),
                        disabled: zoom_value >= MAX_ZOOM,
                        onclick: move |_| {
                            zoom.set((zoom() + 0.1).min(MAX_ZOOM));
                            persist_viewport();
                        },
                        Icon { name: "plus", size: 14 }
                    }
                    button {
                        class: "graph-arrow-toggle",
                        r#type: "button",
                        title: arrow_title,
                        aria_label: tr("切换箭头方向", "Toggle arrow direction"),
                        onclick: move |_| on_toggle_arrow.call(()),
                        {arrow_label}
                    }
                    button {
                        class: if show_critical { "graph-critical-toggle active" } else { "graph-critical-toggle" },
                        r#type: "button",
                        title: tr(
                            "高亮项目内最长依赖链",
                            "Highlight the longest dependency chain in the project",
                        ),
                        aria_label: tr("显示关键路径", "Show critical path"),
                        aria_pressed: if show_critical { "true" } else { "false" },
                        disabled: critical.length < 2,
                        onclick: move |_| critical_mode.set(!critical_mode()),
                        Icon { name: "sparkle", size: 13 }
                        {tr("关键路径", "Critical path")}
                    }
                    button {
                        class: "graph-export",
                        r#type: "button",
                        title: tr(
                            "把整张图谱导出为 PNG 图片",
                            "Export the whole graph as a PNG image",
                        ),
                        aria_label: tr("导出图片", "Export image"),
                        disabled: exporting() || !has_export_nodes,
                        onclick: export_click,
                        Icon { name: "download", size: 13 }
                        if exporting() { {tr("导出中…", "Exporting…")} } else { {tr("导出图片", "Export image")} }
                    }
                    button {
                        class: if zen() { "graph-control graph-zen active" } else { "graph-control graph-zen" },
                        r#type: "button",
                        title: if zen() {
                            tr("退出禅模式 (Esc)", "Exit Zen mode (Esc)").to_string()
                        } else {
                            tr("进入禅模式，全屏显示图谱", "Enter Zen mode (fullscreen)").to_string()
                        },
                        aria_label: if zen() {
                            tr("退出禅模式", "Exit Zen mode").to_string()
                        } else {
                            tr("禅模式", "Zen mode").to_string()
                        },
                        aria_pressed: if zen() { "true" } else { "false" },
                        onclick: move |_| toggle_zen(),
                        Icon { name: "zen", size: 14 }
                    }
                }
            }

            div {
                class: "graph-board",
                tabindex: "0",
                onkeydown: move |event| {
                    if event.key() != Key::Escape {
                        return;
                    }
                    if zen() {
                        event.prevent_default();
                        event.stop_propagation();
                        toggle_zen();
                    } else if focus_active {
                        event.prevent_default();
                        event.stop_propagation();
                        selected.set(None);
                        multi_selected.set(BTreeSet::new());
                        focused.set(None);
                        selected_edge.set(None);
                    }
                },
                div { class: "graph-main",
                div {
                class: if panning() {
                    "graph-scroll panning"
                } else if marquee().is_some() {
                    "graph-scroll selecting"
                } else {
                    "graph-scroll"
                },
                onmounted: move |event| {
                    let data = event.data();
                    if let Some(element) = data.try_as_web_event() {
                        viewport.set((element.client_width() as f32, element.client_height() as f32));
                    }
                    mounted.set(Some(data));
                },
                onresize: move |event| {
                    if let Ok(size) = event.data().get_content_box_size() {
                        viewport.set((size.width as f32, size.height as f32));
                    }
                },
                // Wheel and trackpad pinch zoom around the pointer. Browsers
                // report a pinch as a ctrl-modified wheel; WebKit reports it
                // as gesture events, which the bridge turns into the same
                // ctrl-modified wheel before it gets here.
                onwheel: move |event| {
                    event.prevent_default();
                    let pinch = event.modifiers().contains(Modifiers::CONTROL);
                    let factor = wheel_zoom_factor(event.delta(), pinch);
                    if (factor - 1.0).abs() < 1e-4 {
                        return;
                    }
                    let point = event.client_coordinates();
                    zoom_pending.set(zoom_pending() * factor);
                    zoom_anchor.set(Some((point.x, point.y)));
                    if zoom_frame() {
                        return;
                    }
                    let Some(data) = mounted() else {
                        return;
                    };
                    zoom_frame.set(true);
                    spawn(async move {
                        loop {
                            NextFrame {
                                fired: Rc::new(Cell::new(false)),
                                closure: None,
                            }
                            .await;
                            let factor = zoom_pending();
                            zoom_pending.set(1.0);
                            let Some(point) = zoom_anchor() else {
                                break;
                            };
                            zoom_anchor.set(None);
                            if (factor - 1.0).abs() < 1e-4 {
                                continue;
                            }
                            let current = zoom();
                            let next = (current * factor).clamp(MIN_ZOOM, MAX_ZOOM);
                            if (next - current).abs() < 1e-4 {
                                continue;
                            }
                            let Some(element) = data.try_as_web_event() else {
                                zoom.set(next);
                                continue;
                            };
                            // Keep the content under the pointer in place
                            // while the canvas changes size.
                            let rect = element.get_bounding_client_rect();
                            let local = (point.0 - rect.left(), point.1 - rect.top());
                            let anchor = (
                                (element.scroll_left() as f64 + local.0) / current as f64,
                                (element.scroll_top() as f64 + local.1) / current as f64,
                            );
                            let target = (
                                (anchor.0 * next as f64 - local.0).max(0.0),
                                (anchor.1 * next as f64 - local.1).max(0.0),
                            );
                            zoom.set(next);
                            // Let the canvas take its new size before
                            // scrolling the anchored content back under the
                            // pointer.
                            NextFrame {
                                fired: Rc::new(Cell::new(false)),
                                closure: None,
                            }
                            .await;
                            let coordinates = PixelsVector2D::new(target.0, target.1);
                            let _ = data.scroll(coordinates, ScrollBehavior::Instant).await;
                        }
                        zoom_frame.set(false);
                        persist_viewport();
                    });
                },
                onpointerdown: move |event| {
                    let button = event.trigger_button();
                    let primary = button == Some(MouseButton::Primary);
                    let auxiliary = button == Some(MouseButton::Auxiliary);
                    if !primary && !auxiliary {
                        return;
                    }
                    canvas_menu.set(None);
                    task_menu.set(None);
                    edge_menu.set(None);
                    event.prevent_default();
                    capture_pointer(&event);
                    blur_canvas_input();
                    drag_moved.set(false);
                    tap_target.set(None);
                    let start = event.client_coordinates();
                    panning.set(false);
                    pointer_active.set(true);
                    let modifiers = event.modifiers();
                    let touch = matches!(event.pointer_type().as_str(), "touch" | "pen");
                    // Empty-canvas drag draws a selection box. Panning stays
                    // available with the middle button, Alt+drag or touch.
                    let wants_pan = auxiliary
                        || (primary
                            && (touch
                                || modifiers.contains(Modifiers::ALT)
                                || modifiers.contains(Modifiers::CONTROL)));
                    if wants_pan {
                        marquee.set(None);
                        if let Some(data) = mounted() {
                            spawn(async move {
                                if let Ok(offset) = data.get_scroll_offset().await {
                                    if pointer_active() {
                                        drag_origin.set(Some((
                                            start.x,
                                            start.y,
                                            offset.x,
                                            offset.y,
                                        )));
                                    }
                                }
                            });
                        }
                        return;
                    }
                    drag_origin.set(None);
                    let Some(canvas) = pointer_to_canvas((start.x, start.y)) else {
                        return;
                    };
                    let additive = modifiers.contains(Modifiers::SHIFT)
                        || modifiers.contains(Modifiers::META);
                    marquee_base.set(if additive {
                        multi_selected()
                    } else {
                        BTreeSet::new()
                    });
                    if !additive {
                        multi_selected.set(BTreeSet::new());
                    }
                    selected.set(None);
                    selected_edge.set(None);
                    focused.set(None);
                    marquee.set(Some(MarqueeDrag {
                        start: canvas,
                        current: canvas,
                        start_client: (start.x, start.y),
                        moved: false,
                        additive,
                    }));
                },
                onpointermove: move |event| {
                    if let Some(drag) = bend_drag() {
                        let point = event.client_coordinates();
                        let scale = zoom() as f64;
                        let next = (
                            drag.point.0 + ((point.x - drag.pointer.0) / scale) as f32,
                            drag.point.1 + ((point.y - drag.pointer.1) / scale) as f32,
                        );
                        let mut routes = edge_routes();
                        if let Some(route) = routes.get_mut(&drag.edge_key) {
                            if drag.index < route.points.len() {
                                route.points[drag.index] = next;
                            }
                        }
                        edge_routes.set(routes);
                        return;
                    }
                    if link_drag().is_some() {
                        let point = event.client_coordinates();
                        update_link_drag.borrow_mut()((point.x, point.y));
                        return;
                    }
                    if let Some(resize) = resize_state() {
                        let point = event.client_coordinates();
                        let scale = zoom() as f64;
                        let dx = ((point.x - resize.pointer.0) / scale) as f32;
                        let dy = ((point.y - resize.pointer.1) / scale) as f32;
                        let mut width = resize.size.0;
                        let mut height = resize.size.1;
                        let mut x = resize.origin.0;
                        let mut y = resize.origin.1;
                        if resize.dir.contains('e') {
                            width = (resize.size.0 + dx).clamp(NODE_WIDTH, 560.0);
                        }
                        if resize.dir.contains('w') {
                            width = (resize.size.0 - dx).clamp(NODE_WIDTH, 560.0);
                            x = resize.origin.0 + resize.size.0 - width;
                        }
                        if resize.dir.contains('s') {
                            height = (resize.size.1 + dy).clamp(NODE_HEIGHT, 460.0);
                        }
                        if resize.dir.contains('n') {
                            height = (resize.size.1 - dy).clamp(NODE_HEIGHT, 460.0);
                            y = resize.origin.1 + resize.size.1 - height;
                        }
                        let mut sizes = node_sizes();
                        sizes.insert(resize.id, (width, height));
                        node_sizes.set(sizes);
                        if resize.dir.contains('w') || resize.dir.contains('n') {
                            let mut positions = manual_positions();
                            positions.insert(resize.id, (x, y));
                            manual_positions.set(positions);
                        }
                        return;
                    }
                    if drag_state().is_some() {
                        let point = event.client_coordinates();
                        drag_pointer.set((point.x, point.y));
                        update_drag((point.x, point.y));
                        return;
                    }
                    if marquee().is_some() {
                        let point = event.client_coordinates();
                        update_marquee.borrow_mut()((point.x, point.y));
                        return;
                    }
                    let Some((start_x, start_y, origin_x, origin_y)) = drag_origin() else {
                        return;
                    };
                    let point = event.client_coordinates();
                    let dx = point.x - start_x;
                    let dy = point.y - start_y;
                    if dx.abs() > 1.0 || dy.abs() > 1.0 {
                        panning.set(true);
                    }
                    if let Some(data) = mounted() {
                        let coordinates = PixelsVector2D::new(
                            (origin_x - dx).max(0.0),
                            (origin_y - dy).max(0.0),
                        );
                        let future = data.scroll(coordinates, ScrollBehavior::Instant);
                        spawn(async move {
                            let _ = future.await;
                        });
                    }
                },
                onpointerup: move |event| {
                    if bend_drag().is_some() {
                        bend_drag.set(None);
                        store_graph_edge_routes(project_id, &edge_routes());
                        return;
                    }
                    if resize_state().is_some() {
                        resize_state.set(None);
                        store_graph_node_sizes(project_id, &node_sizes());
                        persist_positions();
                        return;
                    }
                    if let Some(drag) = marquee() {
                        marquee.set(None);
                        pointer_active.set(false);
                        drag_origin.set(None);
                        panning.set(false);
                        if !drag.moved && !drag.additive {
                            multi_selected.set(BTreeSet::new());
                            selected.set(None);
                            selected_edge.set(None);
                            focused.set(None);
                        }
                        return;
                    }
                    if let Some(drag) = link_drag() {
                        let was_drag = drag.moved;
                        link_drag.set(None);
                        if !was_drag {
                            if let (Some(edge_key), Some(clicked)) =
                                (drag.edge_key.clone(), drag.down_canvas)
                            {
                                let now = js_sys::Date::now();
                                let second_tap = edge_tap_target()
                                    .as_ref()
                                    .is_some_and(|(key, point)| {
                                        key == &edge_key
                                            && now - edge_tap_at() < 450.0
                                            && {
                                                let dx = point.0 - clicked.0;
                                                let dy = point.1 - clicked.1;
                                                dx * dx + dy * dy < 144.0
                                            }
                                    });
                                if second_tap {
                                    let mut routes = edge_routes();
                                    let auto_routed = routes
                                        .get(&edge_key)
                                        .is_some_and(|route| route.auto_routed);
                                    let points = if auto_routed {
                                        vec![clicked]
                                    } else {
                                        let mut points = drag.edge_bends.clone();
                                        let insert_at = nearest_route_insert_index(
                                            &drag.edge_segments,
                                            clicked,
                                        )
                                        .unwrap_or(points.len())
                                        .min(points.len());
                                        points.insert(insert_at, clicked);
                                        points
                                    };
                                    routes.insert(
                                        edge_key.clone(),
                                        EdgeRoute {
                                            mode: Some(
                                                drag.edge_shape.as_str().to_string()
                                            ),
                                            points,
                                            auto_routed: false,
                                        },
                                    );
                                    edge_routes.set(routes);
                                    store_graph_edge_routes(project_id, &edge_routes());
                                    edge_tap_target.set(None);
                                    edge_tap_at.set(0.0);
                                } else {
                                    edge_tap_target
                                        .set(Some((edge_key.clone(), clicked)));
                                    edge_tap_at.set(now);
                                }
                                selected_edge.set(Some(edge_key));
                            } else {
                                edge_tap_target.set(None);
                                focused.set(None);
                            }
                            return;
                        }
                        edge_tap_target.set(None);
                        selected_edge.set(None);
                        let reverse = arrow_direction == GraphArrowDirection::Reverse;
                        let removed: Vec<(i64, i64)> = drag.previous_removals.clone();
                        if let Some(target_id) = drag.target {
                            // Forward: keep the prerequisite and retarget the
                            // dependent. Reverse: keep the dependent and
                            // retarget the prerequisite. A cross-project edge
                            // retargets every underlying prerequisite link.
                            let added_edges: Vec<(i64, i64)> = if drag.anchor_id < 0 {
                                removed
                                    .iter()
                                    .map(|(prerequisite_id, _)| (*prerequisite_id, target_id))
                                    .collect()
                            } else if reverse {
                                vec![(target_id, drag.anchor_id)]
                            } else {
                                vec![(drag.anchor_id, target_id)]
                            };
                            let new_edges: Vec<(i64, i64)> = added_edges
                                .into_iter()
                                .filter(|added| {
                                    !dependencies.iter().any(|edge| {
                                        edge.todo_id == added.1 && edge.depends_on_id == added.0
                                    }) && !removed.contains(added)
                                })
                                .collect();
                            if !new_edges.is_empty() {
                                if let Some(key) = drag.edge_key.as_deref() {
                                    remove_edge_route(edge_routes, project_id, key);
                                }
                                freeze_graph_positions(
                                    manual_positions,
                                    &live_positions_for_pointerup,
                                    project_id,
                                );
                                on_relink.call(DependencyChange {
                                    removed,
                                    added: new_edges,
                                });
                            }
                        } else if drag.moved && !drag.over_node && drag.from_endpoint {
                            // Dragged from the endpoint grip onto empty canvas:
                            // remove the dependency this arrow stood for.
                            if !removed.is_empty() {
                                if let Some(key) = drag.edge_key.as_deref() {
                                    remove_edge_route(edge_routes, project_id, key);
                                }
                                freeze_graph_positions(
                                    manual_positions,
                                    &live_positions_for_pointerup,
                                    project_id,
                                );
                                on_relink.call(DependencyChange {
                                    removed,
                                    added: Vec::new(),
                                });
                            }
                        }
                        return;
                    }
                    if let Some(drag) = drag_state() {
                        drag_state.set(None);
                        let before_positions = drag_before_positions();
                        drag_before_positions.set(None);
                        if drag_moved() {
                            // Keep the dropped card(s) above the cards they were
                            // placed on, even after focus/selection moves on.
                            topmost_nodes.set(drag.ids.iter().copied().collect());
                            persist_positions();
                            if let Some(before_positions) = before_positions {
                                on_history.call(GraphHistoryChange {
                                    project_id,
                                    before_positions,
                                    before_layout_mode: None,
                                    message: tr("已移动图谱节点", "Moved graph node").to_string(),
                                });
                            }
                        } else if matches!(event.pointer_type().as_str(), "touch" | "pen") {
                            tap_target.set(Some(drag.id));
                        }
                        return;
                    }
                    pointer_active.set(false);
                    let was_panning = panning();
                    panning.set(false);
                    drag_origin.set(None);
                    if was_panning {
                        persist_viewport();
                    }
                    if !was_panning {
                        selected.set(None);
                        multi_selected.set(BTreeSet::new());
                        selected_edge.set(None);
                        focused.set(None);
                    }
                },
                onpointercancel: move |_| {
                    if marquee().is_some() {
                        marquee.set(None);
                        pointer_active.set(false);
                        panning.set(false);
                        drag_origin.set(None);
                        return;
                    }
                    if bend_drag().is_some() {
                        bend_drag.set(None);
                        store_graph_edge_routes(project_id, &edge_routes());
                        return;
                    }
                    if resize_state().is_some() {
                        resize_state.set(None);
                        store_graph_node_sizes(project_id, &node_sizes());
                        persist_positions();
                        return;
                    }
                    if link_drag().is_some() {
                        link_drag.set(None);
                        return;
                    }
                    if drag_state().is_some() {
                        let was_moved = drag_moved();
                        drag_state.set(None);
                        let before_positions = drag_before_positions();
                        drag_before_positions.set(None);
                        persist_positions();
                        if was_moved {
                            if let Some(before_positions) = before_positions {
                                on_history.call(GraphHistoryChange {
                                    project_id,
                                    before_positions,
                                    before_layout_mode: None,
                                    message: tr("已移动图谱节点", "Moved graph node").to_string(),
                                });
                            }
                        }
                        return;
                    }
                    pointer_active.set(false);
                    panning.set(false);
                    drag_origin.set(None);
                },
                onpointerleave: move |_| {
                    if marquee().is_some() {
                        marquee.set(None);
                        pointer_active.set(false);
                        panning.set(false);
                        drag_origin.set(None);
                        return;
                    }
                    if bend_drag().is_some() {
                        bend_drag.set(None);
                        store_graph_edge_routes(project_id, &edge_routes());
                        return;
                    }
                    if link_drag().is_some() {
                        link_drag.set(None);
                        return;
                    }
                    if drag_state().is_some() {
                        let was_moved = drag_moved();
                        drag_state.set(None);
                        let before_positions = drag_before_positions();
                        drag_before_positions.set(None);
                        persist_positions();
                        if was_moved {
                            if let Some(before_positions) = before_positions {
                                on_history.call(GraphHistoryChange {
                                    project_id,
                                    before_positions,
                                    before_layout_mode: None,
                                    message: tr("已移动图谱节点", "Moved graph node").to_string(),
                                });
                            }
                        }
                        return;
                    }
                    pointer_active.set(false);
                    panning.set(false);
                    drag_origin.set(None);
                },
                oncontextmenu: move |event| {
                    event.prevent_default();
                    event.stop_propagation();
                    // macOS turns Control+click into a secondary click. Do not
                    // open the canvas menu while a pan gesture is starting or
                    // the pan modifiers are held, so Ctrl-drag pans like it
                    // does in the flow editor.
                    let modifiers = event.modifiers();
                    if panning()
                        || pointer_active()
                        || modifiers.contains(Modifiers::CONTROL)
                        || modifiers.contains(Modifiers::ALT)
                    {
                        return;
                    }
                    blur_canvas_input();
                    selected.set(None);
                    multi_selected.set(BTreeSet::new());
                    focused.set(None);
                    selected_edge.set(None);
                    edge_menu.set(None);
                    task_menu.set(None);
                    let point = event.client_coordinates();
                    let (origin_x, origin_y) = canvas_origin_for_menu.get();
                    let (canvas_x, canvas_y) = if let Some(element) =
                        mounted().and_then(|data| data.try_as_web_event())
                    {
                        let rect = element.get_bounding_client_rect();
                        let local_x = (point.x - rect.left() + element.scroll_left() as f64)
                            / zoom_value as f64;
                        let local_y = (point.y - rect.top() + element.scroll_top() as f64)
                            / zoom_value as f64;
                        (local_x as f32 + origin_x, local_y as f32 + origin_y)
                    } else {
                        (CANVAS_PAD, CANVAS_PAD)
                    };
                    canvas_menu.set(Some(CanvasMenuState {
                        client_x: point.x,
                        client_y: point.y,
                        canvas_x,
                        canvas_y,
                    }));
                },

                div {
                    class: "graph-canvas",
                    style: "width: {scaled_w}px; height: {scaled_h}px;",

                    div {
                        class: "graph-zoom-layer",
                        style: "width: {canvas_w}px; height: {canvas_h}px; transform: scale({zoom_value});",

                    svg {
                        class: "graph-edges",
                        width: "{canvas_w}",
                        height: "{canvas_h}",
                        view_box: "0 0 {canvas_w} {canvas_h}",
                        for edge in &edges {
                            g { key: "{edge.key}",
                                path { class: "{edge.class}", d: "{edge.path}" }
                                path { class: "{edge.arrow_class}", d: "{edge.arrow_path}" }
                            }
                        }
                    }

                    if !focus_edges.is_empty() {
                        svg {
                            class: "graph-edges graph-edges-focus",
                            width: "{canvas_w}",
                            height: "{canvas_h}",
                            view_box: "0 0 {canvas_w} {canvas_h}",
                            for edge in focus_edges {
                                g { key: "focus-{edge.key}",
                                    path { class: "{edge.class}", d: "{edge.path}" }
                                    path { class: "{edge.arrow_class}", d: "{edge.arrow_path}" }
                                }
                            }
                        }
                    }

                    // Invisible, generous hit areas let an existing edge be
                    // grabbed anywhere along its length and retargeted.
                    svg {
                        class: "graph-edges graph-edges-links",
                        width: "{canvas_w}",
                        height: "{canvas_h}",
                        view_box: "0 0 {canvas_w} {canvas_h}",
                        for edge in &edges {
                            {
                                let previous_removals: Vec<(i64, i64)> = if edge.project {
                                    cross_edge_prereqs
                                        .get(&(edge.dependent_id, -edge.prerequisite_id))
                                        .map(|prerequisites| {
                                            prerequisites
                                                .iter()
                                                .map(|prerequisite| (*prerequisite, edge.dependent_id))
                                                .collect()
                                        })
                                        .unwrap_or_default()
                                } else {
                                    vec![(edge.prerequisite_id, edge.dependent_id)]
                                };
                                let reverse = arrow_direction == GraphArrowDirection::Reverse;
                                let (anchor_id, previous_partner_id, origin) = if reverse {
                                    (edge.dependent_id, Some(edge.prerequisite_id), edge.end)
                                } else {
                                    (edge.prerequisite_id, Some(edge.dependent_id), edge.start)
                                };
                                let tip = edge.tip;
                                let path = edge.path.clone();
                                let edge_key = edge.key.clone();
                                let start_edge_key = edge_key.clone();
                                let select_key = edge_key.clone();
                                let menu_key = edge_key.clone();
                                let edge_shape = edge.shape;
                                let edge_bends = edge.bend_points.clone();
                                let edge_segments = edge.route_segments.clone();
                                let menu_prerequisite_id = edge.prerequisite_id;
                                let menu_dependent_id = edge.dependent_id;
                                let selected_hit =
                                    selected_edge_key.as_deref() == Some(edge.key.as_str());
                                let move_update = update_link_drag.clone();
                                let mut start_link = move |event: Event<dioxus::html::events::PointerData>| {
                                    let from_endpoint = endpoint_drag_pending();
                                    endpoint_drag_pending.set(false);
                                    event.stop_propagation();
                                    if event.trigger_button() != Some(MouseButton::Primary) {
                                        return;
                                    }
                                    event.prevent_default();
                                    blur_canvas_input();
                                    selected.set(None);
                                    multi_selected.set(BTreeSet::new());
                                    focused.set(None);
                                    selected_edge.set(Some(select_key.clone()));
                                    let point = event.client_coordinates();
                                    link_drag.set(Some(LinkDrag {
                                        edge_key: Some(start_edge_key.clone()),
                                        from_endpoint,
                                        edge_shape,
                                        edge_bends: edge_bends.clone(),
                                        edge_segments: edge_segments.clone(),
                                        down_canvas: None,
                                        anchor_id,
                                        previous_partner_id,
                                        previous_removals: previous_removals.clone(),
                                        pointer: (point.x, point.y),
                                        start: (point.x, point.y),
                                        moved: false,
                                        origin,
                                        origin_side: AnchorSide::Right,
                                        canvas: origin,
                                        target: None,
                                        over_node: false,
                                    }));
                                    move_update.borrow_mut()((point.x, point.y));
                                };
                                rsx! {
                                    g {
                                        key: "hit-{edge_key}",
                                        class: if selected_hit { "is-selected" } else { "" },
                                        onpointerdown: move |event| start_link(event),
                                        oncontextmenu: move |event| {
                                            event.stop_propagation();
                                            event.prevent_default();
                                            blur_canvas_input();
                                            canvas_menu.set(None);
                                            task_menu.set(None);
                                            selected.set(None);
                                            multi_selected.set(BTreeSet::new());
                                            focused.set(None);
                                            selected_edge.set(Some(menu_key.clone()));
                                            let point = event.client_coordinates();
                                            edge_menu.set(Some(EdgeMenuState {
                                                edge_key: menu_key.clone(),
                                                prerequisite_id: menu_prerequisite_id,
                                                dependent_id: menu_dependent_id,
                                                x: point.x,
                                                y: point.y,
                                            }));
                                        },
                                        path { class: "graph-edge-hit", d: "{path}" }
                                        circle {
                                            class: "graph-edge-grip",
                                            cx: "{tip.0}",
                                            cy: "{tip.1}",
                                            r: "5",
                                            onpointerdown: move |_| endpoint_drag_pending.set(true),
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if let Some(bend_edge) = selected_bend_edge.clone().filter(|edge| !edge.auto_routed) {
                        svg {
                            class: "graph-edges graph-edge-bends",
                            width: "{canvas_w}",
                            height: "{canvas_h}",
                            view_box: "0 0 {canvas_w} {canvas_h}",
                            if let Some(ghost_point) = bend_edge.ghost_midpoint.filter(|_| bend_edge.bend_points.is_empty()) {
                                {
                                    let ghost_key = bend_edge.key.clone();
                                    let ghost_drag_key = bend_edge.key.clone();
                                    let ghost_shape = bend_edge.shape.as_str().to_string();
                                    let ghost_menu_key = bend_edge.key.clone();
                                    let ghost_prerequisite_id = bend_edge.prerequisite_id;
                                    let ghost_dependent_id = bend_edge.dependent_id;
                                    rsx! {
                                        g {
                                            key: "bend-ghost-{ghost_key}",
                                            class: "graph-edge-bend ghost",
                                            onpointerdown: move |event| {
                                                event.stop_propagation();
                                                if event.trigger_button() != Some(MouseButton::Primary) {
                                                    return;
                                                }
                                                event.prevent_default();
                                                blur_canvas_input();
                                                selected.set(None);
                                                multi_selected.set(BTreeSet::new());
                                                focused.set(None);
                                                selected_edge.set(Some(ghost_drag_key.clone()));
                                                edge_menu.set(None);
                                                canvas_menu.set(None);
                                                task_menu.set(None);
                                                let mut routes = edge_routes();
                                                let route = routes.entry(ghost_drag_key.clone()).or_default();
                                                route.mode = Some(ghost_shape.clone());
                                                route.points = vec![ghost_point];
                                                route.auto_routed = false;
                                                edge_routes.set(routes);
                                                let point = event.client_coordinates();
                                                bend_drag.set(Some(BendDrag {
                                                    edge_key: ghost_drag_key.clone(),
                                                    index: 0,
                                                    pointer: (point.x, point.y),
                                                    point: ghost_point,
                                                }));
                                            },
                                            oncontextmenu: move |event| {
                                                event.stop_propagation();
                                                event.prevent_default();
                                                blur_canvas_input();
                                                canvas_menu.set(None);
                                                task_menu.set(None);
                                                selected.set(None);
                                                multi_selected.set(BTreeSet::new());
                                                focused.set(None);
                                                selected_edge.set(Some(ghost_menu_key.clone()));
                                                let point = event.client_coordinates();
                                                edge_menu.set(Some(EdgeMenuState {
                                                    edge_key: ghost_menu_key.clone(),
                                                    prerequisite_id: ghost_prerequisite_id,
                                                    dependent_id: ghost_dependent_id,
                                                    x: point.x,
                                                    y: point.y,
                                                }));
                                            },
                                            circle {
                                                class: "graph-edge-bend-hit",
                                                cx: "{ghost_point.0}",
                                                cy: "{ghost_point.1}",
                                                r: "13",
                                            }
                                            circle {
                                                class: "graph-edge-bend-dot",
                                                cx: "{ghost_point.0}",
                                                cy: "{ghost_point.1}",
                                                r: "6",
                                            }
                                        }
                                    }
                                }
                            }
                            for (bend_index, bend_point) in bend_edge.bend_points.iter().copied().enumerate() {
                                {
                                    let handle_key = bend_edge.key.clone();
                                    let drag_key = bend_edge.key.clone();
                                    let double_key = bend_edge.key.clone();
                                    let menu_key = bend_edge.key.clone();
                                    let double_bends = bend_edge.bend_points.clone();
                                    let materialized = bend_edge.bend_points.clone();
                                    let edge_prerequisite_id = bend_edge.prerequisite_id;
                                    let edge_dependent_id = bend_edge.dependent_id;
                                    rsx! {
                                        g {
                                            key: "bend-{handle_key}-{bend_index}",
                                            class: "graph-edge-bend",
                                            onpointerdown: move |event| {
                                                event.stop_propagation();
                                                if event.trigger_button() != Some(MouseButton::Primary) {
                                                    return;
                                                }
                                                event.prevent_default();
                                                blur_canvas_input();
                                                selected.set(None);
                                                multi_selected.set(BTreeSet::new());
                                                focused.set(None);
                                                selected_edge.set(Some(drag_key.clone()));
                                                edge_menu.set(None);
                                                canvas_menu.set(None);
                                                task_menu.set(None);
                                                let mut routes = edge_routes();
                                                let route = routes.entry(drag_key.clone()).or_default();
                                                if route.points.is_empty() {
                                                    route.points = materialized.clone();
                                                }
                                                let start_point = route
                                                    .points
                                                    .get(bend_index)
                                                    .copied()
                                                    .unwrap_or(bend_point);
                                                edge_routes.set(routes);
                                                let point = event.client_coordinates();
                                                bend_drag.set(Some(BendDrag {
                                                    edge_key: drag_key.clone(),
                                                    index: bend_index,
                                                    pointer: (point.x, point.y),
                                                    point: start_point,
                                                }));
                                            },
                                            ondoubleclick: move |event| {
                                                event.stop_propagation();
                                                event.prevent_default();
                                                let mut routes = edge_routes();
                                                if let Some(route) = routes.get_mut(&double_key) {
                                                    if route.points.is_empty() {
                                                        route.points = double_bends.clone();
                                                    }
                                                    if bend_index < route.points.len() {
                                                        route.points.remove(bend_index);
                                                    }
                                                    route.auto_routed = false;
                                                }
                                                edge_routes.set(routes);
                                                store_graph_edge_routes(project_id, &edge_routes());
                                            },
                                            oncontextmenu: move |event| {
                                                event.stop_propagation();
                                                event.prevent_default();
                                                blur_canvas_input();
                                                canvas_menu.set(None);
                                                task_menu.set(None);
                                                selected.set(None);
                                                multi_selected.set(BTreeSet::new());
                                                focused.set(None);
                                                selected_edge.set(Some(menu_key.clone()));
                                                let point = event.client_coordinates();
                                                edge_menu.set(Some(EdgeMenuState {
                                                    edge_key: menu_key.clone(),
                                                    prerequisite_id: edge_prerequisite_id,
                                                    dependent_id: edge_dependent_id,
                                                    x: point.x,
                                                    y: point.y,
                                                }));
                                            },
                                            circle {
                                                class: "graph-edge-bend-hit",
                                                cx: "{bend_point.0}",
                                                cy: "{bend_point.1}",
                                                r: "13",
                                            }
                                            circle {
                                                class: "graph-edge-bend-dot",
                                                cx: "{bend_point.0}",
                                                cy: "{bend_point.1}",
                                                r: "5",
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Only endpoint drags show the floating preview line:
                    // an existing line's grip or a new link from a node handle.
                    if let Some(drag) = link_drag().filter(|drag| {
                        drag.moved && (drag.from_endpoint || drag.edge_key.is_none())
                    }) {
                        {
                            let (sx, sy) = drag.origin;
                            let (tx, ty) = drag.canvas;
                            let preview_path = if mode == GraphMode::Star {
                                format!("M {sx:.1} {sy:.1} L {tx:.1} {ty:.1}")
                            } else {
                                let (nx, ny) = drag.origin_side.normal();
                                let horizontal = matches!(
                                    drag.origin_side,
                                    AnchorSide::Left | AnchorSide::Right
                                );
                                let span = if horizontal {
                                    (tx - sx).abs()
                                } else {
                                    (ty - sy).abs()
                                };
                                let min_control = if horizontal { 36.0 } else { 28.0 };
                                let control = (span * 0.5).max(min_control);
                                let c1 = (sx + nx * control, sy + ny * control);
                                let c2 = (tx - nx * control, ty - ny * control);
                                format!(
                                    "M {sx:.1} {sy:.1} C {:.1} {:.1}, {:.1} {:.1}, {tx:.1} {ty:.1}",
                                    c1.0, c1.1, c2.0, c2.1
                                )
                            };
                            rsx! {
                                svg {
                                    class: "graph-edges graph-edges-preview",
                                    width: "{canvas_w}",
                                    height: "{canvas_h}",
                                    view_box: "0 0 {canvas_w} {canvas_h}",
                                    path { class: "graph-edge-preview", d: "{preview_path}" }
                                    circle { class: "graph-link-cursor", cx: "{tx}", cy: "{ty}", r: "5" }
                                }
                            }
                        }
                    }

                    for project in project_views {
                        {
                            let node_id = project.node_id;
                            let project_id = project.project_id;
                            let project_x = project.x;
                            let project_y = project.y;
                            let project_size = project.size;
                            let start_autoscroll = start_autoscroll.clone();
                            let live_positions_for_resize = live_positions.clone();
                            let aria = tf(
                                format!("双击打开项目：{}", project.name),
                                format!("Double-click to open project: {}", project.name),
                            );
                            let waiting_label = tf(
                                format!("{} 个任务等待", project.waiting),
                                format!(
                                    "{} task{} waiting",
                                    project.waiting,
                                    if project.waiting == 1 { "" } else { "s" }
                                ),
                            );
                            let prerequisites_label = tf(
                                format!("{} 个前置任务", project.prerequisites),
                                format!(
                                    "{} prerequisite{}",
                                    project.prerequisites,
                                    if project.prerequisites == 1 { "" } else { "s" }
                                ),
                            );
                            rsx! {
                                button {
                                    key: "graph-project-{node_id}",
                                    r#type: "button",
                                    class: "{project.class}",
                                    style: "{project.style}",
                                    title: "{aria}",
                                    oncontextmenu: move |event| {
                                        event.stop_propagation();
                                        event.prevent_default();
                                    },
                                    onpointerdown: move |event| {
                                        // Interactive content inside the enlarged
                                        // preview (AI result toggles, scrolling text)
                                        // must not start a card drag or lose its click
                                        // to preventDefault.
                                        if let Some(web_event) = event.data().try_as_web_event() {
                                            if let Some(target) = web_event
                                                .target()
                                                .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
                                            {
                                                if target
                                                    .closest(".node-detail-preview")
                                                    .ok()
                                                    .flatten()
                                                    .is_some()
                                                {
                                                    return;
                                                }
                                            }
                                        }
                                        event.stop_propagation();
                                        if event.trigger_button() != Some(MouseButton::Primary) {
                                            return;
                                        }
                                        capture_pointer(&event);
                                        event.prevent_default();
                                        blur_canvas_input();
                                        drag_moved.set(false);
                                        tap_target.set(None);
                                        multi_selected.set(BTreeSet::new());
                                        focused.set(Some(node_id));
                                        selected_edge.set(None);
                                        if let Some(dir) = graph_border_direction(&event) {
                                            drag_moved.set(true);
                                            freeze_graph_positions(
                                                manual_positions,
                                                &live_positions_for_resize,
                                                project_id,
                                            );
                                            let point = event.client_coordinates();
                                            resize_state.set(Some(NodeResize {
                                                id: node_id,
                                                dir,
                                                pointer: (point.x, point.y),
                                                origin: (project_x + left, project_y + top),
                                                size: project_size,
                                            }));
                                            return;
                                        }
                                        drag_before_positions.set(Some(manual_positions()));
                                        let point = event.client_coordinates();
                                        if let Some(element) = mounted().and_then(|data| data.try_as_web_event()) {
                                            drag_state.set(Some(NodeDrag {
                                                id: node_id,
                                                pointer: (point.x as f32, point.y as f32),
                                                position: (project_x + left, project_y + top),
                                                view_origin: (
                                                    left + element.scroll_left() as f32 / zoom_value,
                                                    top + element.scroll_top() as f32 / zoom_value,
                                                ),
                                                ids: vec![node_id],
                                                positions: vec![(
                                                    node_id,
                                                    (project_x + left, project_y + top),
                                                )],
                                            }));
                                        }
                                        drag_pointer.set((point.x, point.y));
                                        start_autoscroll();
                                    },
                                    onclick: move |event| {
                                        event.stop_propagation();
                                        if drag_moved() {
                                            return;
                                        }
                                        // Keyboard and assistive technology activate buttons
                                        // with a click that has no pointer click count.
                                        let from_keyboard = event.data().try_as_web_event().is_some_and(|event| event.detail() == 0);
                                        let now = js_sys::Date::now();
                                        let second_tap = tap_target() == Some(node_id) && now - tap_at() < 450.0;
                                        if from_keyboard || second_tap {
                                            tap_target.set(None);
                                            on_open_project.call(project_id);
                                        } else {
                                            tap_target.set(Some(node_id));
                                            tap_at.set(now);
                                            focused.set(Some(node_id));
                                            selected_edge.set(None);
                                            selected.set(None);
                                            multi_selected.set(BTreeSet::new());
                                        }
                                    },
                                    ondoubleclick: move |event| {
                                        event.stop_propagation();
                                        if drag_moved() {
                                            return;
                                        }
                                        tap_target.set(None);
                                        on_open_project.call(project_id);
                                    },
                                    div { class: "node-head",
                                        span { class: "project-node-icon", aria_hidden: "true",
                                            span { class: "project-node-dot", style: "background: {project.color};" }
                                        }
                                        span { class: "node-title project-node-title", "{project.name}" }
                                        span { class: "project-node-badge",
                                            {tr("外部项目", "Other project")}
                                        }
                                    }
                                    div { class: "node-meta",
                                        div { class: "node-schedule",
                                            span { class: "node-status project-node-waiting", "{waiting_label}" }
                                            span { class: "node-due project-node-prereq", "{prerequisites_label}" }
                                        }
                                    }
                                    if let Some(preview) = &project.notes_preview {
                                        div {
                                            class: "node-detail-preview has-notes",
                                            onpointerdown: move |event| event.stop_propagation(),
                                            onwheel: move |event| event.stop_propagation(),
                                            div {
                                                class: "node-notes-preview notes-rich",
                                                dangerous_inner_html: "{preview}",
                                            }
                                        }
                                    }
                                    for dir in ["nw", "n", "ne", "sw", "s", "se"] {
                                        {
                                            let live_for_handle = live_positions_for_resize.clone();
                                            rsx! {
                                                span {
                                                    key: "{dir}",
                                                    class: "node-resize-handle {dir}",
                                                    title: {tr("拖拽调整项目卡片大小", "Drag to resize project card")},
                                                    aria_label: {tr("调整卡片大小", "Resize card")},
                                                    onpointerdown: move |event| {
                                                        event.stop_propagation();
                                                        if event.trigger_button() != Some(MouseButton::Primary) {
                                                            return;
                                                        }
                                                        event.prevent_default();
                                                        blur_canvas_input();
                                                        drag_moved.set(true);
                                                        multi_selected.set(BTreeSet::new());
                                                        focused.set(Some(node_id));
                                                        selected_edge.set(None);
                                                        freeze_graph_positions(
                                                            manual_positions,
                                                            &live_for_handle,
                                                            project_id,
                                                        );
                                                        let point = event.client_coordinates();
                                                        resize_state.set(Some(NodeResize {
                                                            id: node_id,
                                                            dir,
                                                            pointer: (point.x, point.y),
                                                            origin: (project_x + left, project_y + top),
                                                            size: project_size,
                                                        }));
                                                    },
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    for node in node_views {
                        {
                            let node_id = node.id;
                            let node_x = node.x;
                            let node_y = node.y;
                            let node_size = size_of(node_id);
                            let aria = tf(
                                format!("编辑任务：{}", node.title),
                                format!("Edit task: {}", node.title),
                            );
                            let node_todo = by_id.get(&node_id).map(|todo| (**todo).clone());
                            let node_todo_key = node_todo.clone();
                            let node_todo_click = node_todo.clone();
                            let node_todo_dbl = node_todo;
                            let start_autoscroll = start_autoscroll.clone();
                            let vertical = matches!(mode, GraphMode::Vertical | GraphMode::Tree);
                            let handle_class = if vertical {
                                "node-link-handle vertical"
                            } else {
                                "node-link-handle"
                            };
                            // The link handle sits at the bottom edge's center,
                            // away from the resize grip in the bottom-right corner.
                            let handle_origin =
                                (node.x + node_size.0 / 2.0, node.y + node_size.1);
                            let node_update = update_link_drag.clone();
                            let node_world_positions = world_positions.clone();
                            let live_positions_for_resize = live_positions.clone();
                            let handle_tip = if arrow_direction == GraphArrowDirection::Reverse {
                                tf(
                                    format!("拖拽到其他任务，将其设为「{}」的前置", node.title),
                                    format!("Drag to another task to make it a prerequisite of \"{}\"", node.title),
                                )
                            } else {
                                tf(
                                    format!("拖拽到其他任务，添加「{}」为前置", node.title),
                                    format!("Drag to another task to make \"{}\" its prerequisite", node.title),
                                )
                            };
                            rsx! {
                                div {
                                    key: "graph-node-{node_id}",
                                    role: "button",
                                    tabindex: "0",
                                    class: "{node.class}",
                                    style: "{node.style}",
                                    title: "{aria}",
                                    onkeydown: move |event| {
                                        if event.key() == Key::Enter {
                                            event.stop_propagation();
                                            tap_target.set(None);
                                            focused.set(Some(node_id));
                                            selected_edge.set(None);
                                            selected.set(None);
                                            multi_selected.set(BTreeSet::new());
                                            if let Some(todo) = node_todo_key.clone() {
                                                on_edit.call(todo);
                                            }
                                        }
                                    },
                                    oncontextmenu: move |event| {
                                        event.stop_propagation();
                                        event.prevent_default();
                                        blur_canvas_input();
                                        canvas_menu.set(None);
                                        edge_menu.set(None);
                                        selected_edge.set(None);
                                        selected.set(None);
                                        multi_selected.set(BTreeSet::new());
                                        focused.set(Some(node_id));
                                        let point = event.client_coordinates();
                                        task_menu.set(Some(TaskMenuState {
                                            todo_id: node_id,
                                            client_x: point.x,
                                            client_y: point.y,
                                        }));
                                    },
                                    onpointerdown: move |event| {
                                        event.stop_propagation();
                                        if event.trigger_button() != Some(MouseButton::Primary) {
                                            return;
                                        }
                                        capture_pointer(&event);
                                        if let Some(dir) = graph_border_direction(&event) {
                                            event.prevent_default();
                                            blur_canvas_input();
                                            drag_moved.set(true);
                                            tap_target.set(None);
                                            multi_selected.set(BTreeSet::new());
                                            focused.set(Some(node_id));
                                            selected_edge.set(None);
                                            freeze_graph_positions(
                                                manual_positions,
                                                &live_positions_for_resize,
                                                project_id,
                                            );
                                            let point = event.client_coordinates();
                                            resize_state.set(Some(NodeResize {
                                                id: node_id,
                                                dir,
                                                pointer: (point.x, point.y),
                                                origin: (node_x + left, node_y + top),
                                                size: node_size,
                                            }));
                                            return;
                                        }
                                        // Do not preventDefault() here: WebKit then
                                        // suppresses the subsequent click, which would
                                        // break the AI result expand buttons inside
                                        // the enlarged card. Text selection is disabled
                                        // with CSS instead.
                                        blur_canvas_input();
                                        drag_moved.set(false);
                                        tap_target.set(None);
                                        selected_edge.set(None);
                                        let current_multi = multi_selected();
                                        let (group, positions): (Vec<i64>, Vec<(i64, (f32, f32))>) =
                                            if current_multi.contains(&node_id) {
                                                selected.set(None);
                                                focused.set(None);
                                                let ids: Vec<i64> = current_multi.into_iter().collect();
                                                let positions = ids
                                                    .iter()
                                                    .filter_map(|id| {
                                                        node_world_positions
                                                            .get(id)
                                                            .map(|&pos| (*id, pos))
                                                    })
                                                    .collect();
                                                (ids, positions)
                                            } else {
                                                multi_selected.set(BTreeSet::new());
                                                focused.set(Some(node_id));
                                                (
                                                    vec![node_id],
                                                    vec![(
                                                        node_id,
                                                        (node_x + left, node_y + top),
                                                    )],
                                                )
                                            };
                                        drag_before_positions.set(Some(manual_positions()));
                                        let point = event.client_coordinates();
                                        if let Some(element) = mounted().and_then(|data| data.try_as_web_event()) {
                                            drag_state.set(Some(NodeDrag {
                                                id: node_id,
                                                pointer: (point.x as f32, point.y as f32),
                                                position: (node_x + left, node_y + top),
                                                view_origin: (
                                                    left + element.scroll_left() as f32 / zoom_value,
                                                    top + element.scroll_top() as f32 / zoom_value,
                                                ),
                                                ids: group,
                                                positions,
                                            }));
                                        }
                                        drag_pointer.set((point.x, point.y));
                                        start_autoscroll();
                                    },
                                    onclick: move |event| {
                                        event.stop_propagation();
                                        if drag_moved() {
                                            return;
                                        }
                                        // Keyboard and assistive technology activate buttons
                                        // with a click that has no pointer click count.
                                        let from_keyboard = event.data().try_as_web_event().is_some_and(|event| event.detail() == 0);
                                        let now = js_sys::Date::now();
                                        let second_tap = tap_target() == Some(node_id) && now - tap_at() < 450.0;
                                        if from_keyboard || second_tap {
                                            tap_target.set(None);
                                            focused.set(Some(node_id));
                                            selected_edge.set(None);
                                            selected.set(None);
                                            multi_selected.set(BTreeSet::new());
                                            if let Some(todo) = node_todo_click.clone() {
                                                on_edit.call(todo);
                                            }
                                        } else {
                                            tap_target.set(Some(node_id));
                                            tap_at.set(now);
                                            focused.set(Some(node_id));
                                            selected_edge.set(None);
                                            selected.set(None);
                                            multi_selected.set(BTreeSet::new());
                                        }
                                    },
                                    ondoubleclick: move |event| {
                                        event.stop_propagation();
                                        if !drag_moved() {
                                            tap_target.set(None);
                                            focused.set(Some(node_id));
                                            selected_edge.set(None);
                                            selected.set(None);
                                            multi_selected.set(BTreeSet::new());
                                            if let Some(todo) = node_todo_dbl.clone() {
                                                on_edit.call(todo);
                                            }
                                        }
                                    },
                                    if node.at_risk {
                                        span {
                                            class: "node-risk-flag",
                                            title: tr("已超过风险阈值", "Past the risk threshold"),
                                            aria_label: tr("风险任务", "At-risk task"),
                                            Icon { name: "alert", size: 12 }
                                        }
                                    }
                                    if let Some(label) = node.ai_badge.as_ref() {
                                        span {
                                            class: "node-ai-flag {node.ai_class}",
                                            title: "{node.ai_title}",
                                            aria_label: "{node.ai_title}",
                                            Icon { name: node.ai_icon, size: 10 }
                                            span { class: "node-ai-flag-text", "{label}" }
                                        }
                                    }
                                    div { class: "node-head",
                                        span { class: "node-state", aria_hidden: "true",
                                            if node.completed {
                                                Icon { name: "check", size: 12 }
                                            } else if node.blocked {
                                                Icon { name: "lock", size: 11 }
                                            }
                                        }
                                        span { class: "node-title", "{node.title}" }
                                        if node.external {
                                            span {
                                                class: "node-external",
                                                title: tr(
                                                    "外部任务：依赖其他人或外部条件",
                                                    "External task: waits on other people or outside conditions",
                                                ),
                                                Icon { name: "external", size: 10 }
                                                {tr("外部", "External")}
                                            }
                                        }
                                    }
                                    div { class: "node-meta",
                                        span { class: "node-list", title: "{node.list_name}",
                                            span { class: "node-list-dot", style: "background: {node.list_color};" }
                                            span { class: "node-list-name", "{node.list_name}" }
                                        }
                                        div { class: "node-schedule",
                                            if let Some(label) = node.due_label {
                                                span { class: "node-due due-{node.due_state}", "{label}" }
                                            }
                                            span { class: "node-status", "{node.status}" }
                                        }
                                    }
                                    if node.notes_preview.is_some() || !node.ai_previews.is_empty() {
                                        div {
                                            class: if node.notes_preview.is_some() { "node-detail-preview has-notes" } else { "node-detail-preview" },
                                            onpointerdown: move |event| event.stop_propagation(),
                                            onwheel: move |event| event.stop_propagation(),
                                            if let Some(preview) = &node.notes_preview {
                                                div {
                                                    class: "node-notes-preview notes-rich",
                                                    dangerous_inner_html: "{preview}",
                                                }
                                            }
                                            if !node.ai_previews.is_empty() {
                                                div { class: "node-ai-results",
                                                    for ai in &node.ai_previews {
                                                        {
                                                            let key = ai.key.clone();
                                                            let expanded = ai.expanded;
                                                            let toggle_key = key.clone();
                                                            let head_title = if expanded {
                                                                t("ai.hide_history")
                                                            } else {
                                                                t("ai.row.view_result")
                                                            };
                                                            let chevron_icon = if expanded {
                                                                "chevron-up"
                                                            } else {
                                                                "chevron-down"
                                                            };
                                                            rsx! {
                                                                div { key: "ai-result-{ai.key}", class: "node-ai-result {ai.class}",
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "node-ai-result-head",
                                                                        aria_expanded: if expanded { "true" } else { "false" },
                                                                        title: head_title,
                                                                        onkeydown: move |event| event.stop_propagation(),
                                                                        onclick: move |event| {
                                                                            event.stop_propagation();
                                                                            if expanded {
                                                                                expanded_ai.write().remove(&toggle_key);
                                                                            } else {
                                                                                expanded_ai.write().insert(toggle_key.clone());
                                                                            }
                                                                        },
                                                                        span { class: "node-ai-result-trigger-icon {ai.kind_class}",
                                                                            Icon { name: ai.icon, size: 11 }
                                                                        }
                                                                        span { class: "node-ai-result-trigger", {ai.trigger_label.clone()} }
                                                                        span { class: "node-ai-result-status", {ai.status.clone()} }
                                                                        span { class: "node-ai-result-chevron",
                                                                            Icon { name: chevron_icon, size: 11 }
                                                                        }
                                                                    }
                                                                    if expanded {
                                                                        div { class: "node-ai-result-body",
                                                                            div { class: "node-ai-preview-meta", {ai.meta.clone()} }
                                                                            div { class: "node-ai-preview-text", {ai.text.clone()} }
                                                                        }
                                                                    } else {
                                                                        div { class: "node-ai-result-excerpt", {ai.summary.clone()} }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    for dir in ["nw", "n", "ne", "sw", "s", "se"] {
                                        {
                                            let live_for_handle = live_positions_for_resize.clone();
                                            rsx! {
                                                span {
                                                    key: "{dir}",
                                                    class: "node-resize-handle {dir}",
                                                    title: {tr("拖拽调整任务卡片大小", "Drag to resize task card")},
                                                    aria_label: {tr("调整卡片大小", "Resize card")},
                                                    onpointerdown: move |event| {
                                                        event.stop_propagation();
                                                        if event.trigger_button() != Some(MouseButton::Primary) {
                                                            return;
                                                        }
                                                        event.prevent_default();
                                                        blur_canvas_input();
                                                        drag_moved.set(true);
                                                        multi_selected.set(BTreeSet::new());
                                                        focused.set(Some(node_id));
                                                        selected_edge.set(None);
                                                        freeze_graph_positions(
                                                            manual_positions,
                                                            &live_for_handle,
                                                            project_id,
                                                        );
                                                        let point = event.client_coordinates();
                                                        resize_state.set(Some(NodeResize {
                                                            id: node_id,
                                                            dir,
                                                            pointer: (point.x, point.y),
                                                            origin: (node_x + left, node_y + top),
                                                            size: node_size,
                                                        }));
                                                    },
                                                }
                                            }
                                        }
                                    }
                                    span {
                                        class: "{handle_class}",
                                        title: "{handle_tip}",
                                        aria_label: "{handle_tip}",
                                        onpointerdown: move |event| {
                                            event.stop_propagation();
                                            if event.trigger_button() != Some(MouseButton::Primary) {
                                                return;
                                            }
                                            event.prevent_default();
                                            blur_canvas_input();
                                            selected_edge.set(None);
                                            multi_selected.set(BTreeSet::new());
                                            let point = event.client_coordinates();
                                            link_drag.set(Some(LinkDrag {
                                                edge_key: None,
                                                from_endpoint: false,
                                                edge_shape: if mode == GraphMode::Star {
                                                    EdgeLineShape::Straight
                                                } else {
                                                    EdgeLineShape::Curved
                                                },
                                                edge_bends: Vec::new(),
                                                edge_segments: Vec::new(),
                                                down_canvas: None,
                                                anchor_id: node_id,
                                                previous_partner_id: None,
                                                previous_removals: Vec::new(),
                                                pointer: (point.x, point.y),
                                                start: (point.x, point.y),
                                                moved: false,
                                                origin: handle_origin,
                                                origin_side: AnchorSide::Bottom,
                                                canvas: handle_origin,
                                                target: None,
                                                over_node: false,
                                            }));
                                            node_update.borrow_mut()((point.x, point.y));
                                        },
                                        Icon { name: "plus", size: 9 }
                                    }
                                }
                            }
                        }
                    }
                    if let Some((x, y, w, h)) = marquee_rect {
                        div {
                            class: "graph-marquee",
                            style: "left: {x:.1}px; top: {y:.1}px; width: {w:.1}px; height: {h:.1}px;",
                        }
                    }
                    }
                }
                }
                }
            }
            if has_selected_edge {
                button {
                    id: "graph-edge-delete",
                    class: "graph-edge-delete-hotkey",
                    r#type: "button",
                    tabindex: "-1",
                    aria_hidden: "true",
                    onclick: move |_| {
                        if let Some(removed) = hotkey_edge_removals.as_ref().clone() {
                            delete_edge_now(&live_positions_for_delete_hotkey, removed);
                        }
                    },
                    {tr("删除依赖", "Delete dependency")}
                }
            }
            if focus_active {
                button {
                    id: "graph-focus-clear",
                    class: "graph-edge-delete-hotkey",
                    r#type: "button",
                    tabindex: "-1",
                    aria_hidden: "true",
                    onclick: move |_| {
                        selected.set(None);
                        multi_selected.set(BTreeSet::new());
                        focused.set(None);
                        selected_edge.set(None);
                    },
                    {tr("取消聚焦", "Clear focus")}
                }
            }
            if let Some(menu) = canvas_menu() {
                div {
                    class: "graph-edge-menu-layer",
                    onpointerdown: move |_| canvas_menu.set(None),
                    oncontextmenu: move |event| {
                        event.stop_propagation();
                        event.prevent_default();
                        canvas_menu.set(None);
                    },
                    div {
                        class: "graph-edge-menu graph-context-menu",
                        role: "menu",
                        aria_label: tr("画布操作", "Canvas actions"),
                        style: format!(
                            "left: min({:.1}px, calc(100vw - 196px)); top: min({:.1}px, calc(100vh - 54px));",
                            menu.client_x, menu.client_y
                        ),
                        onpointerdown: move |event| event.stop_propagation(),
                        button {
                            id: "graph-canvas-menu-new-task",
                            class: "graph-edge-menu-item graph-context-menu-item",
                            r#type: "button",
                            role: "menuitem",
                            onmounted: move |_| crate::focus_selector("#graph-canvas-menu-new-task"),
                            onclick: move |_| {
                                let Some(menu) = canvas_menu() else {
                                    return;
                                };
                                canvas_menu.set(None);
                                on_create_task.call((menu.canvas_x, menu.canvas_y));
                            },
                            Icon { name: "plus", size: 14 }
                            span { {tr("新建任务", "New task")} }
                        }
                    }
                    button {
                        id: "graph-edge-menu-dismiss",
                        class: "graph-edge-menu-dismiss",
                        r#type: "button",
                        tabindex: "-1",
                        aria_hidden: "true",
                        onclick: move |_| canvas_menu.set(None),
                        {tr("关闭菜单", "Close menu")}
                    }
                }
            }
            if let Some(menu) = task_menu().filter(|menu| by_id.contains_key(&menu.todo_id)) {
                {
                    let menu_todo = by_id.get(&menu.todo_id).copied();
                    let completed = menu_todo.is_some_and(|todo| todo.completed);
                    let edit_todo = menu_todo.cloned();
                    let overview_todo = menu_todo.cloned();
                    let prerequisites = direct_dependencies(menu.todo_id, &dependencies);
                    let blocked_names: Vec<String> = prerequisites
                        .iter()
                        .filter_map(|id| all_by_id.get(id))
                        .filter(|todo| !todo.completed)
                        .map(|todo| todo.title.clone())
                        .collect();
                    let blocked = !completed && !blocked_names.is_empty();
                    let done_label = if completed {
                        tr("恢复为待办", "Reopen")
                    } else {
                        tr("标记为完成", "Mark done")
                    };
                    let done_title = if blocked {
                        tf(
                            format!("先完成前置任务：{}", blocked_names.join("、")),
                            format!(
                                "Finish the prerequisites first: {}",
                                blocked_names.join(", ")
                            ),
                        )
                    } else {
                        done_label.to_string()
                    };
                    let todo_id = menu.todo_id;
                    let done_icon = if completed { "restore" } else { "check" };
                    rsx! {
                        div {
                            class: "graph-edge-menu-layer",
                            onpointerdown: move |_| task_menu.set(None),
                            oncontextmenu: move |event| {
                                event.stop_propagation();
                                event.prevent_default();
                                task_menu.set(None);
                            },
                            div {
                                class: "graph-edge-menu graph-context-menu",
                                role: "menu",
                                aria_label: tr("任务操作", "Task actions"),
                                style: format!(
                                    "left: min({:.1}px, calc(100vw - 196px)); top: min({:.1}px, calc(100vh - 180px));",
                                    menu.client_x, menu.client_y
                                ),
                                onpointerdown: move |event| event.stop_propagation(),
                                if let Some(todo) = edit_todo {
                                    button {
                                        id: "graph-task-menu-edit",
                                        class: "graph-edge-menu-item graph-context-menu-item",
                                        r#type: "button",
                                        role: "menuitem",
                                        title: {tr("编辑任务", "Edit task")},
                                        onclick: move |_| {
                                            task_menu.set(None);
                                            on_edit.call(todo.clone());
                                        },
                                        Icon { name: "edit", size: 14 }
                                        span { {tr("编辑任务", "Edit task")} }
                                    }
                                }
                                if let Some(todo) = overview_todo {
                                    button {
                                        id: "graph-task-menu-overview",
                                        class: "graph-edge-menu-item graph-context-menu-item",
                                        r#type: "button",
                                        role: "menuitem",
                                        title: {tr("查看任务概况", "View task overview")},
                                        onclick: move |_| {
                                            task_menu.set(None);
                                            on_view_notes.call(todo.clone());
                                        },
                                        Icon { name: "notes", size: 14 }
                                        span { {tr("任务概况", "Task overview")} }
                                    }
                                }
                                button {
                                    id: "graph-task-menu-done",
                                    class: "graph-edge-menu-item graph-context-menu-item",
                                    r#type: "button",
                                    role: "menuitem",
                                    disabled: blocked,
                                    title: "{done_title}",
                                    onmounted: move |_| crate::focus_selector("#graph-task-menu-done"),
                                    onclick: move |_| {
                                        task_menu.set(None);
                                        on_toggle.call(todo_id);
                                    },
                                    Icon { name: done_icon, size: 14 }
                                    span { "{done_label}" }
                                }
                                button {
                                    id: "graph-task-menu-delete",
                                    class: "graph-edge-menu-item graph-context-menu-item danger",
                                    r#type: "button",
                                    role: "menuitem",
                                    onclick: move |_| {
                                        task_menu.set(None);
                                        on_delete_task.call(todo_id);
                                    },
                                    Icon { name: "trash", size: 14 }
                                    span { {tr("删除当前任务", "Delete this task")} }
                                }
                            }
                            button {
                                id: "graph-edge-menu-dismiss",
                                class: "graph-edge-menu-dismiss",
                                r#type: "button",
                                tabindex: "-1",
                                aria_hidden: "true",
                                onclick: move |_| task_menu.set(None),
                                {tr("关闭菜单", "Close menu")}
                            }
                        }
                    }
                }
            }
            if let Some(menu) = edge_menu().filter(|menu| {
                edges.iter().any(|edge| edge.key == menu.edge_key)
            }) {
                {
                    let menu_edge = edges.iter().find(|edge| edge.key == menu.edge_key);
                    let current_shape = menu_edge.map(|edge| edge.shape);
                    let has_custom_bends = edge_routes()
                        .get(&menu.edge_key)
                        .is_some_and(|route| !route.points.is_empty());
                    let straight_key = menu.edge_key.clone();
                    let curved_key = menu.edge_key.clone();
                    let clear_key = menu.edge_key.clone();
                    let (straight_label, straight_title) = EdgeLineShape::Straight.label();
                    let (curved_label, curved_title) = EdgeLineShape::Curved.label();
                    let straight_active = if current_shape == Some(EdgeLineShape::Straight) {
                        " active"
                    } else {
                        ""
                    };
                    let curved_active = if current_shape == Some(EdgeLineShape::Curved) {
                        " active"
                    } else {
                        ""
                    };
                    rsx! {
                div {
                    class: "graph-edge-menu-layer",
                    onpointerdown: move |_| edge_menu.set(None),
                    oncontextmenu: move |event| {
                        event.stop_propagation();
                        event.prevent_default();
                        edge_menu.set(None);
                    },
                    div {
                        class: "graph-edge-menu graph-context-menu",
                        role: "menu",
                        aria_label: tr("依赖操作", "Dependency actions"),
                        style: format!(
                            "left: min({:.1}px, calc(100vw - 204px)); top: min({:.1}px, calc(100vh - 236px));",
                            menu.x, menu.y
                        ),
                        onpointerdown: move |event| event.stop_propagation(),
                        button {
                            id: "graph-edge-menu-straight",
                            class: "graph-edge-menu-item graph-context-menu-item{straight_active}",
                            r#type: "button",
                            role: "menuitem",
                            title: "{straight_title}",
                            onmounted: move |_| crate::focus_selector("#graph-edge-menu-straight"),
                            onclick: move |_| {
                                set_edge_route_shape(
                                    edge_routes,
                                    project_id,
                                    straight_key.clone(),
                                    EdgeLineShape::Straight,
                                );
                                edge_menu.set(None);
                            },
                            Icon { name: "edge-straight", size: 14 }
                            span { "{straight_label}" }
                        }
                        button {
                            id: "graph-edge-menu-curved",
                            class: "graph-edge-menu-item graph-context-menu-item{curved_active}",
                            r#type: "button",
                            role: "menuitem",
                            title: "{curved_title}",
                            onclick: move |_| {
                                set_edge_route_shape(
                                    edge_routes,
                                    project_id,
                                    curved_key.clone(),
                                    EdgeLineShape::Curved,
                                );
                                edge_menu.set(None);
                            },
                            Icon { name: "edge-curved", size: 14 }
                            span { "{curved_label}" }
                        }
                        if has_custom_bends {
                            button {
                                id: "graph-edge-menu-clear-bends",
                                class: "graph-edge-menu-item graph-context-menu-item",
                                r#type: "button",
                                role: "menuitem",
                                onclick: move |_| {
                                    clear_edge_route_bends(
                                        edge_routes,
                                        project_id,
                                        clear_key.clone(),
                                    );
                                    edge_menu.set(None);
                                },
                                Icon { name: "minus", size: 14 }
                                span { {tr("清除折点", "Clear bend points")} }
                            }
                        }
                        button {
                            id: "graph-edge-menu-delete",
                            class: "graph-edge-menu-item graph-context-menu-item danger",
                            r#type: "button",
                            role: "menuitem",
                            onclick: move |_| {
                                if let Some(removed) = menu_edge_removals.as_ref().clone() {
                                    delete_edge_now(&live_positions_for_delete_menu, removed);
                                }
                            },
                            Icon { name: "trash", size: 14 }
                            span { {tr("删除依赖", "Delete dependency")} }
                        }
                    }
                    button {
                        id: "graph-edge-menu-dismiss",
                        class: "graph-edge-menu-dismiss",
                        r#type: "button",
                        tabindex: "-1",
                        aria_hidden: "true",
                        onclick: move |_| edge_menu.set(None),
                        {tr("关闭菜单", "Close menu")}
                    }
                }
                    }
                }
            }
            {inspector_view}
        } else {
            div { class: "graph-empty",
                div { class: "empty-art violet",
                    span { class: "empty-orbit orbit-a", aria_hidden: "true" }
                    span { class: "empty-orbit orbit-b", aria_hidden: "true" }
                    div { class: "empty-icon", Icon { name: "graph", size: 34 } }
                    span { class: "empty-spark spark-a", aria_hidden: "true", Icon { name: "sparkle", size: 15 } }
                    span { class: "empty-spark spark-b", aria_hidden: "true" }
                }
                h3 { class: "graph-empty-title",
                    {tr("这个项目还没有任务", "This project has no tasks yet")}
                }
                button { class: "btn-soft", onclick: move |_| on_open_all.call(()),
                    Icon { name: "plus", size: 15 }
                    {tr("去添加任务", "Add a task")}
                }
            }
        }
    }
}
