use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};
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
    direct_dependents, external_project_links, is_at_risk, layout_graph_positions,
    project_graph_scope, GraphMode, Todo, TodoDependency, TodoList, NODE_HEIGHT, NODE_WIDTH,
};

use crate::api;
use crate::components::icons::Icon;
use crate::i18n::{tf, tr};
use crate::{date, shorten};
use wasm_bindgen::closure::Closure;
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
}

const CANVAS_PAD: f32 = 24.0;
// Dragging near a container edge scrolls the canvas. The speed grows linearly
// from zero at the inner side of the edge zone to the maximum at the edge.
const EDGE_ZONE: f64 = 72.0;
const EDGE_MAX_SPEED: f64 = 420.0;
// Canvas grown in one go ahead of an auto-scroll that reaches the end of the
// canvas, so the scroll only pauses for the single frame the growth takes.
const DRAG_RUNWAY: f32 = 96.0;

#[derive(Clone, Copy)]
struct NodeDrag {
    id: i64,
    pointer: (f32, f32),
    position: (f32, f32),
    view_origin: (f32, f32),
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

struct GraphNodeView {
    id: i64,
    title: String,
    class: String,
    style: String,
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
}

struct ProjectNodeView {
    node_id: i64,
    project_id: i64,
    name: String,
    color: String,
    style: String,
    class: String,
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
    related: bool,
    done: bool,
    risk: bool,
    critical: bool,
    critical_dimmed: bool,
    project: bool,
}

/// Dependency map for one project: tasks are placed in topological columns
/// (prerequisites on the left, dependents on the right), joined by arrows from
/// prerequisite to dependent. Only edges that stay inside the project are drawn;
/// cross-project prerequisites are still counted in states and surfaced in the
/// inspector. Hovering a node highlights its whole upstream/downstream chain;
/// Double-clicking, tapping, or activating a node with the keyboard opens its inspector.
#[component]
pub fn GraphView(
    todos: Vec<Todo>,
    all_todos: Vec<Todo>,
    lists: Vec<TodoList>,
    dependencies: Vec<TodoDependency>,
    project_id: i64,
    today: String,
    on_edit: EventHandler<Todo>,
    on_toggle: EventHandler<i64>,
    on_open_all: EventHandler<()>,
    on_open_project: EventHandler<i64>,
    on_export_image: EventHandler<Result<String, String>>,
) -> Element {
    let mut selected = use_signal(|| None::<i64>);
    let mut hovered = use_signal(|| None::<i64>);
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
    // Node positions the user has dragged, persisted per project in the browser.
    let mut manual_positions = use_signal(|| HashMap::<i64, (f32, f32)>::new());
    let mut drag_state = use_signal(|| None::<NodeDrag>);
    let mut drag_pointer = use_signal(|| (0.0f64, 0.0f64));
    // Furthest canvas edges reached by drags in this view, in canvas units:
    // (left, top, right, bottom). The canvas only grows, so moving a node
    // back or releasing it never pulls the view out from under it.
    let mut drag_bounds = use_signal(|| (0.0f32, 0.0f32, 0.0f32, 0.0f32));
    // Canvas offset of the current render, readable from the drag loop without
    // subscribing to it.
    let canvas_origin = use_hook(|| Rc::new(Cell::new((0.0f32, 0.0f32))));
    // Set to center the automatic layout in the viewport after a rearrange.
    let mut center_canvas = use_signal(|| false);
    // Set to bring the view back to the top-left (top-down layouts start there).
    let mut scroll_home = use_signal(|| false);
    let mut drag_moved = use_signal(|| false);
    let mut tap_target = use_signal(|| None::<i64>);
    let mut tap_at = use_signal(|| 0.0_f64);
    let mut exporting = use_signal(|| false);

    use_effect(move || {
        let _ = project_id;
        zoom.set(1.0);
        zoom_pending.set(1.0);
        zoom_anchor.set(None);
        zoom_frame.set(false);
        critical_mode.set(false);
        selected.set(None);
        hovered.set(None);
        drag_state.set(None);
        drag_moved.set(false);
        tap_target.set(None);
        drag_bounds.set((0.0, 0.0, 0.0, 0.0));
        let mut loaded = HashMap::new();
        let raw = graph_positions(project_id);
        if let Ok(stored) = serde_json::from_str::<HashMap<String, (f32, f32)>>(&raw) {
            for (key, point) in stored {
                if let Ok(id) = key.parse::<i64>() {
                    loaded.insert(id, point);
                }
            }
        }
        manual_positions.set(loaded);
    });

    // Persist the current dragged positions for this project. Captures only
    // Copy handles, so it can be reused by every pointer handler.
    let persist_positions = move || {
        let map: HashMap<String, (f32, f32)> = manual_positions()
            .iter()
            .map(|(&id, &point)| (id.to_string(), point))
            .collect();
        let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string());
        save_graph_positions(project_id, &json);
    };

    // Keep the project's tasks (still subject to the search box) and only the
    // edges whose two ends belong to this project.
    let (scoped_todos, scoped_dependencies) =
        project_graph_scope(&todos, &dependencies, project_id);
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

    let connected_todos: Vec<Todo> = scoped_todos
        .iter()
        .filter(|todo| involved.contains(&todo.id))
        .cloned()
        .collect();
    let isolated_todos: Vec<Todo> = scoped_todos
        .iter()
        .filter(|todo| !involved.contains(&todo.id))
        .cloned()
        .collect();
    let has_graph = !connected_todos.is_empty();
    let project_empty = scoped_todos.is_empty();

    let connected_ids: Vec<i64> = connected_todos.iter().map(|todo| todo.id).collect();
    let mode = graph_mode();
    let mut layout_ids = connected_ids.clone();
    layout_ids.extend(project_node_ids.iter().copied());
    let mut layout_edges = visible_deps.clone();
    layout_edges.extend(cross_edges.iter().cloned());
    let layout = layout_graph_positions(&layout_ids, &layout_edges, mode);
    let by_id: HashMap<i64, &Todo> = connected_todos.iter().map(|todo| (todo.id, todo)).collect();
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
    let critical_todos: Vec<Todo> = critical
        .todo_ids
        .iter()
        .filter_map(|id| by_id.get(id).map(|todo| (*todo).clone()))
        .collect();
    let critical_risk_count = critical_todos
        .iter()
        .filter(|todo| is_at_risk(todo, &today))
        .count();
    let show_critical = critical_mode() && critical.length >= 2;

    let focusable = |id: &i64| involved.contains(id) || project_node_ids.contains(id);
    let selected_id = selected().filter(focusable);
    let hovered_id = hovered().filter(focusable);
    let focus_id = hovered_id.or(selected_id);
    let related: BTreeSet<i64> = match focus_id {
        Some(id) if id < 0 => {
            let mut set = BTreeSet::new();
            set.insert(id);
            for (waiting, linked_project, _) in &cross_pairs {
                if -*linked_project == id {
                    set.insert(*waiting);
                }
            }
            set
        }
        Some(id) => {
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
        None => BTreeSet::new(),
    };

    // ------------------------------------------------------------ pixel layout
    let content_w = if layout.points.is_empty() {
        0.0
    } else {
        CANVAS_PAD * 2.0 + layout.width
    };
    let content_h = if layout.points.is_empty() {
        0.0
    } else {
        CANVAS_PAD * 2.0 + layout.height
    };
    // Fill the viewport when the graph is smaller so the canvas uses the whole
    // screen; keep the automatic content centered inside it. Centering is based
    // only on the auto layout, so dragging one node never shifts the others.
    // Zooming scales a fixed coordinate layer, while the scroll container sees
    // the scaled dimensions.
    let zoom_value = zoom();
    let (viewport_w, viewport_h) = viewport();
    let base_w = (viewport_w / zoom_value).max(1.0);
    let base_h = (viewport_h / zoom_value).max(1.0);
    let offset_x = ((base_w - content_w) * 0.5).max(0.0);
    let offset_y = ((base_h - content_h) * 0.5).max(0.0);
    let mut positions: HashMap<i64, (f32, f32)> = layout
        .points
        .iter()
        .map(|point| {
            let x = offset_x + CANVAS_PAD + point.x;
            let y = offset_y + CANVAS_PAD + point.y;
            (point.todo_id, (x, y))
        })
        .collect();

    for (id, &point) in manual_positions().iter() {
        if let Some(position) = positions.get_mut(id) {
            *position = point;
        }
    }
    // Size the canvas from the visible nodes, including any manually moved
    // nodes, while leaving the automatic nodes in their original positions.
    let (mut left, mut top, mut right, mut bottom) = (0.0f32, 0.0f32, base_w, base_h);
    for &(x, y) in positions.values() {
        if x < 0.0 {
            left = left.min(x - CANVAS_PAD);
        }
        if y < 0.0 {
            top = top.min(y - CANVAS_PAD);
        }
        if x + NODE_WIDTH > base_w {
            right = right.max(x + NODE_WIDTH + CANVAS_PAD);
        }
        if y + NODE_HEIGHT > base_h {
            bottom = bottom.max(y + NODE_HEIGHT + CANVAS_PAD);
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

    // Place the dragged node for a pointer position. The node follows the
    // pointer but stops a padding inside the viewport; once the pointer
    // reaches an edge zone the canvas scrolls under it instead.
    let loop_origin = canvas_origin.clone();
    let update_drag = Rc::new(move |point: (f64, f64)| {
        let mut drag_moved = drag_moved;
        let mut manual_positions = manual_positions;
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
        let view_size = (
            element.client_width() as f32 / zoom_value,
            element.client_height() as f32 / zoom_value,
        );
        let pointer_delta = (
            (point.0 as f32 - drag.pointer.0) / zoom_value,
            (point.1 as f32 - drag.pointer.1) / zoom_value,
        );
        let view_start = (origin_x + scroll.0, origin_y + scroll.1);
        let raw = (
            drag.position.0 + pointer_delta.0 + view_start.0 - drag.view_origin.0,
            drag.position.1 + pointer_delta.1 + view_start.1 - drag.view_origin.1,
        );
        let node = (
            raw.0.clamp(
                view_start.0 + CANVAS_PAD,
                (view_start.0 + view_size.0 - CANVAS_PAD - NODE_WIDTH)
                    .max(view_start.0 + CANVAS_PAD),
            ),
            raw.1.clamp(
                view_start.1 + CANVAS_PAD,
                (view_start.1 + view_size.1 - CANVAS_PAD - NODE_HEIGHT)
                    .max(view_start.1 + CANVAS_PAD),
            ),
        );
        if !drag_moved() {
            if (node.0 - drag.position.0).abs() <= 0.5 && (node.1 - drag.position.1).abs() <= 0.5 {
                return;
            }
            drag_moved.set(true);
        }
        manual_positions.write().insert(drag.id, node);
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
        let (name, color) = list_by_id
            .get(&link.project_id)
            .map(|list| (list.name.clone(), list.color.clone()))
            .unwrap_or_else(|| (tr("未分组", "Ungrouped").to_string(), "#a79e91".to_string()));
        let mut class = String::from("graph-node graph-project");
        if selected_id == Some(node_id) {
            class.push_str(" selected");
        }
        if hovered_id == Some(node_id) {
            class.push_str(" hovered");
        }
        let dimmed = focus_id.is_some() && !related.contains(&node_id);
        if dimmed {
            class.push_str(" dimmed");
        }
        project_views.push(ProjectNodeView {
            node_id,
            project_id: link.project_id,
            name,
            color,
            style: format!(
                "left: {x:.1}px; top: {y:.1}px; width: {NODE_WIDTH}px; height: {NODE_HEIGHT}px;"
            ),
            class,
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

    let mut edges: Vec<GraphEdgeView> = Vec::new();
    for edge in &edge_links {
        let (Some(&(source_x, source_y)), Some(&(target_x, target_y))) = (
            positions.get(&edge.depends_on_id),
            positions.get(&edge.todo_id),
        ) else {
            continue;
        };
        let (path, arrow_path) = match mode {
            GraphMode::Horizontal => {
                let start_x = source_x + NODE_WIDTH;
                let start_y = source_y + NODE_HEIGHT / 2.0;
                let tip_x = target_x - 3.0;
                let tip_y = target_y + NODE_HEIGHT / 2.0;
                let base_x = tip_x - 9.0;
                let control = ((base_x - start_x) * 0.5).max(36.0);
                let path = format!(
                    "M {start_x:.1} {start_y:.1} C {:.1} {start_y:.1}, {:.1} {tip_y:.1}, {base_x:.1} {tip_y:.1}",
                    start_x + control,
                    base_x - control
                );
                let arrow_path = format!(
                    "M {tip_x:.1} {tip_y:.1} L {base_x:.1} {:.1} L {base_x:.1} {:.1} Z",
                    tip_y - 4.2,
                    tip_y + 4.2
                );
                (path, arrow_path)
            }
            GraphMode::Vertical | GraphMode::Tree => {
                let start_x = source_x + NODE_WIDTH / 2.0;
                let start_y = source_y + NODE_HEIGHT;
                let tip_y = target_y - 3.0;
                let tip_x = target_x + NODE_WIDTH / 2.0;
                let base_y = tip_y - 9.0;
                let control = ((base_y - start_y) * 0.5).max(28.0);
                let path = format!(
                    "M {start_x:.1} {start_y:.1} C {start_x:.1} {:.1}, {tip_x:.1} {:.1}, {tip_x:.1} {base_y:.1}",
                    start_y + control,
                    base_y - control
                );
                let arrow_path = format!(
                    "M {tip_x:.1} {tip_y:.1} L {:.1} {base_y:.1} L {:.1} {base_y:.1} Z",
                    tip_x - 4.2,
                    tip_x + 4.2
                );
                (path, arrow_path)
            }
            GraphMode::Star => {
                // Straight edge between node borders with an arrow at the target.
                let sx = source_x + NODE_WIDTH / 2.0;
                let sy = source_y + NODE_HEIGHT / 2.0;
                let tx = target_x + NODE_WIDTH / 2.0;
                let ty = target_y + NODE_HEIGHT / 2.0;
                let dx = tx - sx;
                let dy = ty - sy;
                let len = (dx * dx + dy * dy).sqrt().max(1.0);
                let (ux, uy) = (dx / len, dy / len);
                let reach = |distance: f32| {
                    let along_x = if ux.abs() > 1e-3 {
                        (NODE_WIDTH / 2.0) / ux.abs()
                    } else {
                        f32::INFINITY
                    };
                    let along_y = if uy.abs() > 1e-3 {
                        (NODE_HEIGHT / 2.0) / uy.abs()
                    } else {
                        f32::INFINITY
                    };
                    along_x.min(along_y) + distance
                };
                let start = (sx + ux * reach(4.0), sy + uy * reach(4.0));
                let tip = (tx - ux * reach(3.0), ty - uy * reach(3.0));
                let base = (tip.0 - ux * 9.0, tip.1 - uy * 9.0);
                let perp = (-uy, ux);
                let path = format!(
                    "M {:.1} {:.1} L {:.1} {:.1}",
                    start.0, start.1, base.0, base.1
                );
                let arrow_path = format!(
                    "M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} Z",
                    tip.0,
                    tip.1,
                    base.0 + perp.0 * 4.2,
                    base.1 + perp.1 * 4.2,
                    base.0 - perp.0 * 4.2,
                    base.1 - perp.1 * 4.2
                );
                (path, arrow_path)
            }
        };

        let base_class = if edge.done {
            "edge-done"
        } else {
            "edge-blocking"
        };
        let relation_class = match focus_id {
            Some(_) => {
                if related.contains(&edge.todo_id) && related.contains(&edge.depends_on_id) {
                    "related"
                } else {
                    "dimmed"
                }
            }
            None => "",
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
        edges.push(GraphEdgeView {
            key: edge.key.clone(),
            path,
            arrow_path,
            class: format!(
                "graph-edge {base_class} {relation_class}{critical_class}{project_class}{risk_class}"
            ),
            arrow_class: format!(
                "graph-arrow {base_class} {relation_class}{critical_class}{project_class}{risk_class}"
            ),
            related: edge_is_related,
            done: edge.done,
            risk: edge.risk,
            critical: edge.critical,
            critical_dimmed: show_critical && !edge.critical,
            project: edge.project,
        });
    }
    let focus_edges: Vec<GraphEdgeView> =
        edges.iter().filter(|edge| edge.related).cloned().collect();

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
        if selected_id == Some(todo.id) {
            class.push_str(" selected");
        }
        if hovered_id == Some(todo.id) {
            class.push_str(" hovered");
        }
        if focus_id.is_some() && !related.contains(&todo.id) {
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

        if drag_moved() && drag_state().is_some_and(|drag| drag.id == todo.id) {
            class.push_str(" dragging");
        }
        node_views.push(GraphNodeView {
            id: todo.id,
            title: todo.title.clone(),
            class,
            style: format!(
                "left: {x:.1}px; top: {y:.1}px; width: {NODE_WIDTH}px; height: {NODE_HEIGHT}px;"
            ),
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
        });
    }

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
                        onclick: move |_| selected.set(None),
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
                                                key: "pre-{pre_id}",
                                                class: if pre_done { "relation-chip done" } else { "relation-chip blocked" },
                                                title: "{pre.title}",
                                                onclick: move |_| selected.set(Some(pre_id)),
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
                                                onclick: move |_| selected.set(Some(dep_id)),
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
    } else if has_graph {
        rsx! {
            div { class: "graph-inspector graph-inspector-hint",
                span { class: "hint-icon", Icon { name: "graph", size: 20 } }
                div {
                    p { {tf(
                        format!("{project_name} · {} 个任务 · {} 条依赖", scoped_todos.len(), link_count),
                        format!(
                            "{project_name} · {} task{} · {} link{}",
                            scoped_todos.len(),
                            if scoped_todos.len() == 1 { "" } else { "s" },
                            link_count,
                            if link_count == 1 { "" } else { "s" }
                        ),
                    )} }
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
                    "title": node.title,
                    "list": node.list_name,
                    "listColor": node.list_color,
                    "due": node.due_label,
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
        if graph_mode() == next {
            return;
        }
        graph_mode.set(next);
        save_graph_layout(next.as_str());
        // Hand-placed nodes belong to the previous arrangement.
        manual_positions.set(HashMap::new());
        drag_state.set(None);
        drag_bounds.set((0.0, 0.0, 0.0, 0.0));
        save_graph_positions(project_id, "");
        match next {
            GraphMode::Horizontal | GraphMode::Star => center_canvas.set(true),
            GraphMode::Vertical | GraphMode::Tree => scroll_home.set(true),
        }
    };

    rsx! {
        if has_graph {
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
                        class: "graph-control",
                        r#type: "button",
                        title: tr("重新排列任务", "Re-arrange tasks"),
                        aria_label: tr("重新排列任务", "Re-arrange tasks"),
                        disabled: positions.is_empty(),
                        onclick: move |_| {
                            manual_positions.set(HashMap::new());
                            drag_state.set(None);
                            drag_bounds.set((0.0, 0.0, 0.0, 0.0));
                            save_graph_positions(project_id, "");
                            center_canvas.set(true);
                        },
                        Icon { name: "restore", size: 14 }
                    }
                    button {
                        class: "graph-control",
                        r#type: "button",
                        title: tr("缩小画布", "Zoom out"),
                        aria_label: tr("缩小画布", "Zoom out"),
                        disabled: zoom_value <= MIN_ZOOM,
                        onclick: move |_| zoom.set((zoom() - 0.1).max(MIN_ZOOM)),
                        Icon { name: "minus", size: 14 }
                    }
                    button {
                        class: "graph-zoom-value",
                        r#type: "button",
                        title: tr("重置缩放", "Reset zoom"),
                        aria_label: tr("重置缩放", "Reset zoom"),
                        onclick: move |_| zoom.set(1.0),
                        "{zoom_percent}"
                    }
                    button {
                        class: "graph-control",
                        r#type: "button",
                        title: tr("放大画布", "Zoom in"),
                        aria_label: tr("放大画布", "Zoom in"),
                        disabled: zoom_value >= MAX_ZOOM,
                        onclick: move |_| zoom.set((zoom() + 0.1).min(MAX_ZOOM)),
                        Icon { name: "plus", size: 14 }
                    }
                    button {
                        class: if show_critical { "graph-critical-toggle active" } else { "graph-critical-toggle" },
                        r#type: "button",
                        title: tr(
                            "高亮项目内最长依赖链",
                            "Highlight the longest dependency chain in the project",
                        ),
                        aria_label: tr("显示关键路径", "Show critical path"),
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
                }
            }

            if show_critical {
                div { class: "graph-critical-panel",
                    div { class: "critical-panel-head",
                        span { class: "critical-panel-icon", Icon { name: "sparkle", size: 16 } }
                        div {
                            p { {tf(
                                format!("关键路径 · {} 个任务", critical.length),
                                format!(
                                    "Critical path · {} task{}",
                                    critical.length,
                                    if critical.length == 1 { "" } else { "s" }
                                ),
                            )} }
                            span { {tr("项目内最长的前置依赖链", "The longest prerequisite chain in this project")} }
                        }
                        if critical_risk_count > 0 {
                            span { class: "critical-risk-count", Icon { name: "alert", size: 12 } {tf(format!("{critical_risk_count} 项风险"), format!("{} at risk", critical_risk_count))} }
                        }
                    }
                    div { class: "critical-route",
                        for (index, task) in critical_todos.iter().enumerate() {
                            {
                                let task_id = task.id;
                                let task_title = shorten(&task.title, 18);
                                let task_risk = is_at_risk(task, &today);
                                let task_done = task.completed;
                                rsx! {
                                    if index > 0 {
                                        span { class: "critical-arrow", aria_hidden: "true", Icon { name: "arrow-right", size: 12 } }
                                    }
                                    button {
                                        class: if task_done {
                                            "critical-chip done"
                                        } else if task_risk {
                                            "critical-chip at-risk"
                                        } else {
                                            "critical-chip"
                                        },
                                        title: "{task.title}",
                                        onclick: move |_| selected.set(Some(task_id)),
                                        span { class: "critical-index", "{index + 1}" }
                                        span { class: "critical-chip-title", "{task_title}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            div { class: "graph-board",
                div { class: "graph-main",
                div {
                class: if panning() { "graph-scroll panning" } else { "graph-scroll" },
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
                    });
                },
                onpointerdown: move |event| {
                    if event.trigger_button() != Some(MouseButton::Primary) {
                        return;
                    }
                    event.prevent_default();
                    drag_moved.set(false);
                    tap_target.set(None);
                    selected.set(None);
                    let start = event.client_coordinates();
                    panning.set(false);
                    pointer_active.set(true);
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
                },
                onpointermove: move |event| {
                    if drag_state().is_some() {
                        let point = event.client_coordinates();
                        drag_pointer.set((point.x, point.y));
                        update_drag((point.x, point.y));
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
                    if let Some(drag) = drag_state() {
                        drag_state.set(None);
                        if drag_moved() {
                            persist_positions();
                        } else if matches!(event.pointer_type().as_str(), "touch" | "pen") {
                            tap_target.set(Some(drag.id));
                        }
                        return;
                    }
                    pointer_active.set(false);
                    panning.set(false);
                    drag_origin.set(None);
                },
                onpointercancel: move |_| {
                    if drag_state().is_some() {
                        drag_state.set(None);
                        persist_positions();
                        return;
                    }
                    pointer_active.set(false);
                    panning.set(false);
                    drag_origin.set(None);
                },
                onpointerleave: move |_| {
                    if drag_state().is_some() {
                        drag_state.set(None);
                        persist_positions();
                        return;
                    }
                    pointer_active.set(false);
                    panning.set(false);
                    drag_origin.set(None);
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
                        for edge in edges {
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

                    for project in project_views {
                        {
                            let node_id = project.node_id;
                            let project_id = project.project_id;
                            let project_x = project.x;
                            let project_y = project.y;
                            let start_autoscroll = start_autoscroll.clone();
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
                                    onpointerdown: move |event| {
                                        event.stop_propagation();
                                        if event.trigger_button() != Some(MouseButton::Primary) {
                                            return;
                                        }
                                        event.prevent_default();
                                        drag_moved.set(false);
                                        tap_target.set(None);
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
                                            }));
                                        }
                                        drag_pointer.set((point.x, point.y));
                                        start_autoscroll();
                                    },
                                    onmouseenter: move |_| hovered.set(Some(node_id)),
                                    onmouseleave: move |_| hovered.set(None),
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
                                            selected.set(Some(node_id));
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
                                }
                            }
                        }
                    }

                    for node in node_views {
                        {
                            let node_id = node.id;
                            let node_x = node.x;
                            let node_y = node.y;
                            let aria = tf(
                                format!("查看依赖关系：{}", node.title),
                                format!("View dependencies: {}", node.title),
                            );
                            let start_autoscroll = start_autoscroll.clone();
                            rsx! {
                                button {
                                    key: "graph-node-{node_id}",
                                    r#type: "button",
                                    class: "{node.class}",
                                    style: "{node.style}",
                                    title: "{aria}",
                                    onpointerdown: move |event| {
                                        event.stop_propagation();
                                        if event.trigger_button() != Some(MouseButton::Primary) {
                                            return;
                                        }
                                        event.prevent_default();
                                        drag_moved.set(false);
                                        tap_target.set(None);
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
                                            }));
                                        }
                                        drag_pointer.set((point.x, point.y));
                                        start_autoscroll();
                                    },
                                    onmouseenter: move |_| hovered.set(Some(node_id)),
                                    onmouseleave: move |_| hovered.set(None),
                                    onclick: move |event| {
                                        event.stop_propagation();
                                        // Keyboard and assistive technology activate buttons
                                        // with a click that has no pointer click count.
                                        let from_keyboard = event.data().try_as_web_event().is_some_and(|event| event.detail() == 0);
                                        if from_keyboard || tap_target() == Some(node_id) {
                                            tap_target.set(None);
                                            selected.set(Some(node_id));
                                        }
                                    },
                                    ondoubleclick: move |event| {
                                        event.stop_propagation();
                                        if !drag_moved() {
                                            selected.set(Some(node_id));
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
                                }
                            }
                        }
                    }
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
                    if project_empty {
                        {tr("这个项目还没有任务", "This project has no tasks yet")}
                    } else {
                        {tr("还没有项目内的依赖关系", "No dependencies in this project yet")}
                    }
                }
                p { class: "graph-empty-body",
                    if project_empty {
                        {tr(
                            "先在这个项目里创建任务，再回到这里为它们建立前置依赖。",
                            "Create tasks in this project first, then come back to add prerequisites."
                        )}
                    } else {
                        {tr(
                            "点击下方任意任务，在「前置依赖」里选择它必须先完成的任务。关系图会按项目独立展示。",
                            "Pick any task below and choose its prerequisites under \"Prerequisites\". Each project has its own graph."
                        )}
                    }
                }
                if project_empty {
                    button { class: "btn-soft", onclick: move |_| on_open_all.call(()),
                        Icon { name: "plus", size: 15 }
                        {tr("去添加任务", "Add a task")}
                    }
                }
            }
        }

        if !isolated_todos.is_empty() {
            div { class: "graph-isolated",
                div { class: "graph-isolated-head",
                    span { class: "graph-isolated-title",
                        if has_graph { {tr("独立任务", "Standalone tasks")} } else { {tr("项目任务", "Project tasks")} }
                    }
                    span { class: "graph-isolated-count", {tf(
                        format!("{} 项 · 尚未参与项目内依赖关系，点击即可添加", isolated_todos.len()),
                        format!("{} · not in any project dependency yet, click to add", isolated_todos.len())
                    )} }
                }
                div { class: "isolated-list",
                    for task in isolated_todos {
                        {
                            let task_id = task.id;
                            let task_title = task.title.clone();
                            let aria = tf(
                                format!("编辑任务并添加依赖：{}", task.title),
                                format!("Edit task and add dependencies: {}", task.title),
                            );
                            let task_done = task.completed;
                            let edit_todo = task.clone();
                            rsx! {
                                button {
                                    key: "isolated-{task_id}",
                                    class: if task_done { "isolated-chip done" } else { "isolated-chip" },
                                    title: "{aria}",
                                    onclick: move |_| on_edit.call(edit_todo.clone()),
                                    span { class: "isolated-state", aria_hidden: "true",
                                        if task_done {
                                            Icon { name: "check", size: 10 }
                                        }
                                    }
                                    span { class: "isolated-title", "{task_title}" }
                                    Icon { name: "plus", size: 13 }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
