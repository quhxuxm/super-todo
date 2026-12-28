use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, ErrorData};
use rmcp::{tool, tool_handler, tool_router, ServerHandler};
use schemars::JsonSchema;
use serde::Serialize;
use super_todo_core::{
    completion_blockers, critical_path, direct_dependencies, direct_dependents, filter_todos,
    latest_ai_run, starter_flow, view_counts, AiRunStatus, AiTrigger, AppSnapshot, CreateListInput,
    CreateTodoInput, FlowEdge, FlowNode, FlowNodeType, FlowRepeat, FlowTrigger, Priority,
    ProgressMode, StepAiAction, StepAiTrigger, TaskAiActionInput, TaskAiRun, TaskFlow,
    TaskFlowInput, TaskFlowRecord, TaskFlowRun, Todo, TodoDependency, UpdateListInput,
    UpdateTodoInput, View,
};
use time::macros::format_description;
use super_todo_store::Database;

use crate::args::{
    CancelAiActionArgs, ChooseBranchArgs, ClaimAiActionArgs, ClearTaskAiActionArgs,
    CompleteAiActionArgs, CompleteStepArgs, CreateProjectArgs, CreateStepArgs, CreateTaskArgs,
    DeleteStepArgs, DependencyArgs, EmptyArgs, FailStepArgs, FlowRunIdArgs, GetTaskFlowArgs,
    IdArgs, ListAiActionsArgs, ListTasksArgs, QueryArgs, SetFlowTriggerArgs, SetTaskAiActionArgs,
    TaskIdArgs, UpdateProjectArgs, UpdateStepArgs, UpdateTaskArgs,
};

#[derive(Clone)]
pub struct TodoMcpServer {
    db: std::sync::Arc<Mutex<Database>>,
    signal_path: PathBuf,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

fn ok<T: Serialize>(value: T) -> Result<CallToolResult, ErrorData> {
    let text = serde_json::to_string_pretty(&value)
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

fn fail(message: impl Into<String>) -> Result<CallToolResult, ErrorData> {
    Ok(CallToolResult::error(vec![ContentBlock::text(message.into())]))
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct ProjectSummary {
    id: i64,
    name: String,
    notes: String,
    color: String,
    position: i64,
    open_tasks: usize,
    total_tasks: usize,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct AiRunSummary {
    id: i64,
    target_kind: String,
    flow_run_id: Option<i64>,
    step_id: Option<String>,
    step_description: Option<String>,
    trigger: String,
    source: String,
    scheduled_for: Option<String>,
    status: String,
    prompt: String,
    result: String,
    error: String,
    agent: String,
    created_at: i64,
    started_at: Option<i64>,
    finished_at: Option<i64>,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct TaskAiActionSummary {
    enabled: bool,
    prompt: String,
    latest_run: Option<AiRunSummary>,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct TaskSummary {
    id: i64,
    title: String,
    completed: bool,
    priority: Priority,
    due_date: Option<String>,
    risk_date: Option<String>,
    external: bool,
    list_id: i64,
    project_name: String,
    prerequisites: Vec<i64>,
    dependents: Vec<i64>,
    blockers: Vec<i64>,
    blocked: bool,
    at_risk: bool,
    ai_risk_action: Option<TaskAiActionSummary>,
    ai_due_action: Option<TaskAiActionSummary>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AiActionConfigView {
    trigger: String,
    enabled: bool,
    prompt: String,
    updated_at: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskAiActionsView {
    task_id: i64,
    task_title: String,
    actions: Vec<AiActionConfigView>,
    runs: Vec<AiRunSummary>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AiActionRequest {
    run_id: i64,
    target_kind: String,
    flow_run_id: Option<i64>,
    step_id: Option<String>,
    step_description: Option<String>,
    task_id: i64,
    task_title: String,
    project_name: String,
    task_notes: String,
    due_date: Option<String>,
    risk_date: Option<String>,
    completed: bool,
    trigger: String,
    source: String,
    status: String,
    scheduled_for: Option<String>,
    prompt: String,
    result: String,
    error: String,
    agent: String,
    created_at: i64,
    started_at: Option<i64>,
    finished_at: Option<i64>,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct DependencyEdge {
    todo_id: i64,
    depends_on_id: i64,
    todo_title: String,
    depends_on_title: String,
    prerequisite_completed: bool,
    satisfied: bool,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct TaskDependencies {
    task_id: i64,
    task_title: String,
    prerequisites: Vec<TaskSummary>,
    dependents: Vec<TaskSummary>,
    direct_prerequisites: Vec<i64>,
    direct_dependents: Vec<i64>,
    incomplete_prerequisites: Vec<i64>,
    critical_path: Vec<i64>,
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct StatsSummary {
    total_tasks: usize,
    open_tasks: usize,
    completed_tasks: usize,
    today: usize,
    upcoming: usize,
    at_risk: usize,
    projects: usize,
    dependencies: usize,
}

fn stamp_now(path: &PathBuf) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let _ = std::fs::write(path, nanos.to_string());
}

fn today_local() -> String {
    let now = time::OffsetDateTime::now_local()
        .unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    now.format(format_description!("[year]-[month]-[day]"))
        .unwrap_or_default()
}

fn find_task(snapshot: &AppSnapshot, id: i64) -> Option<&Todo> {
    snapshot.todos.iter().find(|task| task.id == id)
}

fn project_name(snapshot: &AppSnapshot, list_id: i64) -> String {
    snapshot
        .lists
        .iter()
        .find(|list| list.id == list_id)
        .map(|list| list.name.clone())
        .unwrap_or_else(|| "默认项目".to_string())
}

fn ai_run_summary(run: &TaskAiRun) -> AiRunSummary {
    AiRunSummary {
        id: run.id,
        target_kind: run.target_kind.as_str().to_string(),
        flow_run_id: run.flow_run_id,
        step_id: run.step_id.clone(),
        step_description: run.step_description.clone(),
        trigger: run.trigger.as_str().to_string(),
        source: run.source.as_str().to_string(),
        scheduled_for: run.scheduled_for.clone(),
        status: run.status.as_str().to_string(),
        prompt: run.prompt.clone(),
        result: run.result.clone(),
        error: run.error.clone(),
        agent: run.agent.clone(),
        created_at: run.created_at,
        started_at: run.started_at,
        finished_at: run.finished_at,
    }
}

fn task_ai_action_summary(
    snapshot: &AppSnapshot,
    todo_id: i64,
    trigger: AiTrigger,
) -> Option<TaskAiActionSummary> {
    let action = snapshot
        .ai_actions
        .iter()
        .find(|action| action.todo_id == todo_id && action.trigger == trigger);
    let latest = latest_ai_run(snapshot, todo_id, trigger).map(ai_run_summary);
    if action.is_none() && latest.is_none() {
        return None;
    }
    Some(TaskAiActionSummary {
        enabled: action.is_some_and(|action| action.enabled),
        prompt: action.map(|action| action.prompt.clone()).unwrap_or_default(),
        latest_run: latest,
    })
}

fn ai_action_request(snapshot: &AppSnapshot, run: &TaskAiRun) -> Option<AiActionRequest> {
    let task = find_task(snapshot, run.todo_id)?;
    Some(AiActionRequest {
        run_id: run.id,
        target_kind: run.target_kind.as_str().to_string(),
        flow_run_id: run.flow_run_id,
        step_id: run.step_id.clone(),
        step_description: run.step_description.clone(),
        task_id: task.id,
        task_title: task.title.clone(),
        project_name: project_name(snapshot, task.list_id),
        task_notes: task.notes.clone(),
        due_date: task.due_date.clone(),
        risk_date: task.risk_date.clone(),
        completed: task.completed,
        trigger: run.trigger.as_str().to_string(),
        source: run.source.as_str().to_string(),
        status: run.status.as_str().to_string(),
        scheduled_for: run.scheduled_for.clone(),
        prompt: run.prompt.clone(),
        result: run.result.clone(),
        error: run.error.clone(),
        agent: run.agent.clone(),
        created_at: run.created_at,
        started_at: run.started_at,
        finished_at: run.finished_at,
    })
}

fn task_summary(snapshot: &AppSnapshot, task: &Todo) -> TaskSummary {
    let prerequisites = direct_dependencies(task.id, &snapshot.dependencies);
    let dependents = direct_dependents(task.id, &snapshot.dependencies);
    let blockers = completion_blockers(task.id, &snapshot.todos, &snapshot.dependencies);
    let now = today_local();
    let at_risk = super_todo_core::is_at_risk(task, &now);
    TaskSummary {
        id: task.id,
        title: task.title.clone(),
        completed: task.completed,
        priority: task.priority,
        due_date: task.due_date.clone(),
        risk_date: task.risk_date.clone(),
        external: task.external,
        list_id: task.list_id,
        project_name: project_name(snapshot, task.list_id),
        prerequisites,
        dependents,
        blocked: !blockers.is_empty(),
        blockers,
        at_risk,
        ai_risk_action: task_ai_action_summary(snapshot, task.id, AiTrigger::Risk),
        ai_due_action: task_ai_action_summary(snapshot, task.id, AiTrigger::Due),
    }
}

fn task_ref(snapshot: &AppSnapshot, id: i64) -> Option<TaskSummary> {
    find_task(snapshot, id).map(|task| task_summary(snapshot, task))
}

impl TodoMcpServer {
    pub fn new(db_path: PathBuf) -> Result<Self, String> {
        let signal_path = db_path.with_extension("mcp-changed");
        let db = Database::open(&db_path)?;
        Ok(Self {
            db: std::sync::Arc::new(Mutex::new(db)),
            signal_path,
            tool_router: Self::tool_router(),
        })
    }

    /// Builds a server handler from a shared database handle. Used by the
    /// embedded HTTP transport, where one handler is created per request but
    /// the database connection is owned by the desktop app.
    pub fn from_shared(db: std::sync::Arc<Mutex<Database>>, db_path: PathBuf) -> Self {
        Self {
            db,
            signal_path: db_path.with_extension("mcp-changed"),
            tool_router: Self::tool_router(),
        }
    }

    fn snapshot(&self) -> Result<AppSnapshot, ErrorData> {
        let db = self.db.lock().map_err(|_| {
            ErrorData::internal_error("database lock is unavailable", None)
        })?;
        db.snapshot()
            .map_err(|error| ErrorData::internal_error(error, None))
    }

    fn mutate<T>(
        &self,
        action: impl FnOnce(&mut Database) -> Result<T, String>,
    ) -> Result<T, ErrorData> {
        let result = {
            let mut db = self.db.lock().map_err(|_| {
                ErrorData::internal_error("database lock is unavailable", None)
            })?;
            action(&mut db)
        };
        match result {
            Ok(value) => {
                stamp_now(&self.signal_path);
                Ok(value)
            }
            Err(error) => Err(ErrorData::internal_error(error, None)),
        }
    }
}


#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskFlowView {
    todo_id: i64,
    mode: ProgressMode,
    manual_progress: u8,
    progress: u8,
    step_count: usize,
    completed_steps: usize,
    flow: TaskFlow,
    trigger: FlowTrigger,
    runs: Vec<TaskFlowRun>,
}

fn flow_view(record: &TaskFlowRecord, runs: &[TaskFlowRun]) -> TaskFlowView {
    let (completed_steps, step_count) = record.step_counts_with_runs(runs);
    TaskFlowView {
        todo_id: record.todo_id,
        mode: record.mode,
        manual_progress: record.manual_progress,
        progress: record.progress_with_runs(runs),
        step_count,
        completed_steps,
        flow: record.flow.clone(),
        trigger: record.trigger.clone(),
        runs: runs
            .iter()
            .filter(|run| run.todo_id == record.todo_id)
            .cloned()
            .collect(),
    }
}

fn flow_view_for(snapshot: &AppSnapshot, todo_id: i64) -> Result<TaskFlowView, String> {
    let record = snapshot
        .flows
        .iter()
        .find(|record| record.todo_id == todo_id)
        .cloned()
        .unwrap_or_else(|| TaskFlowRecord::new(todo_id, mcp_now_ms()));
    Ok(flow_view(&record, &snapshot.flow_runs))
}

fn mcp_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn next_flow_id(flow: &TaskFlow, prefix: &str) -> String {
    let mut n = (mcp_now_ms() % 1_000_000) as u64;
    loop {
        let id = format!("{prefix}{n}");
        if flow.node(&id).is_none() && !flow.edges.iter().any(|edge| edge.id == id) {
            return id;
        }
        n += 1;
    }
}

fn load_flow_record(db: &Database, todo_id: i64) -> Result<TaskFlowRecord, String> {
    let snapshot = db.snapshot()?;
    if !snapshot.todos.iter().any(|todo| todo.id == todo_id) {
        return Err(format!("task {todo_id} was not found"));
    }
    Ok(snapshot
        .flows
        .iter()
        .find(|record| record.todo_id == todo_id)
        .cloned()
        .unwrap_or_else(|| TaskFlowRecord::new(todo_id, mcp_now_ms())))
}

fn last_step_in_chain(flow: &TaskFlow, start_step_id: &str) -> String {
    let mut current = start_step_id.to_string();
    let mut seen = std::collections::HashSet::new();
    seen.insert(current.clone());
    while let Some(edge) = flow
        .edges
        .iter()
        .find(|edge| edge.from == current && edge.port == "out" && !flow.is_loop(edge))
    {
        let Some(next) = flow.node(&edge.to) else { break };
        if next.node_type != FlowNodeType::Step || !seen.insert(next.id.clone()) {
            break;
        }
        current = next.id.clone();
    }
    current
}

/// Splices a new step after the anchor output (a step's "out" port, a start
/// node, or a decision branch port), preserving the downstream connection.
fn splice_step_after(flow: &mut TaskFlow, anchor_id: &str, port: &str, mut node: FlowNode) {
    let anchor = flow.node(anchor_id).cloned();
    let anchor_x = anchor.as_ref().map(|n| n.x).unwrap_or(0.0);
    let anchor_y = anchor.as_ref().map(|n| n.y).unwrap_or(240.0);
    let anchor_is_decision = anchor
        .as_ref()
        .is_some_and(|n| n.node_type == FlowNodeType::Decision);
    let branch_offset = anchor
        .as_ref()
        .and_then(|n| n.branches.iter().position(|branch| branch.id == port))
        .unwrap_or(0)
        as f32;
    let existing_index = flow
        .edges
        .iter()
        .position(|edge| edge.from == anchor_id && edge.port == port && !flow.is_loop(edge));

    if let Some(index) = existing_index {
        let target_id = flow.edges[index].to.clone();
        let target_is_step = flow
            .node(&target_id)
            .is_some_and(|n| n.node_type == FlowNodeType::Step);
        if target_is_step {
            let last_id = last_step_in_chain(flow, &target_id);
            let last = flow.node(&last_id).cloned();
            node.x = last.as_ref().map(|n| n.x).unwrap_or(anchor_x) + 235.0;
            node.y = last.as_ref().map(|n| n.y).unwrap_or(anchor_y);
            let downstream = flow
                .edges
                .iter()
                .position(|edge| edge.from == last_id && edge.port == "out" && !flow.is_loop(edge));
            if let Some(downstream_index) = downstream {
                let next_to = flow.edges[downstream_index].to.clone();
                let label = flow.edges[downstream_index].label.clone();
                let loop_edge = flow.edges[downstream_index].loop_edge;
                let bends = flow.edges[downstream_index].bends.clone();
                let auto_routed = flow.edges[downstream_index].auto_routed;
                let new_edge_id = next_flow_id(flow, "e");
                flow.edges[downstream_index] = FlowEdge {
                    id: new_edge_id,
                    from: node.id.clone(),
                    port: "out".into(),
                    to: next_to,
                    label,
                    loop_edge,
                    bends,
                    auto_routed,
                };
            }
            let new_edge_id = next_flow_id(flow, "e");
            flow.edges.push(FlowEdge {
                id: new_edge_id,
                from: last_id,
                port: "out".into(),
                to: node.id.clone(),
                label: String::new(),
                loop_edge: false,
                bends: Vec::new(),
                auto_routed: false,
            });
            flow.nodes.push(node);
            return;
        }
        // The anchor currently points to a non-step node (end/decision): insert
        // the new step directly on that edge.
        node.x = anchor_x + if anchor_is_decision { 245.0 } else { 235.0 };
        node.y = if anchor_is_decision {
            anchor_y + branch_offset * 150.0
        } else {
            anchor_y
        };
        flow.edges[index].to = node.id.clone();
        let new_edge_id = next_flow_id(flow, "e");
        flow.edges.push(FlowEdge {
            id: new_edge_id,
            from: node.id.clone(),
            port: "out".into(),
            to: target_id,
            label: String::new(),
            loop_edge: false,
            bends: Vec::new(),
            auto_routed: false,
        });
        flow.nodes.push(node);
        return;
    }

    // No outgoing connection yet.
    node.x = anchor_x + if anchor_is_decision { 245.0 } else { 235.0 };
    node.y = if anchor_is_decision {
        anchor_y + branch_offset * 150.0
    } else {
        anchor_y
    };
    let new_edge_id = next_flow_id(flow, "e");
    flow.edges.push(FlowEdge {
        id: new_edge_id,
        from: anchor_id.to_string(),
        port: port.to_string(),
        to: node.id.clone(),
        label: String::new(),
        loop_edge: false,
        bends: Vec::new(),
        auto_routed: false,
    });
    flow.nodes.push(node);
}

fn save_flow_record(db: &mut Database, record: &TaskFlowRecord) -> Result<TaskFlowView, String> {
    let snapshot = db.save_task_flow(TaskFlowInput {
        todo_id: record.todo_id,
        mode: record.mode,
        manual_progress: record.manual_progress,
        flow: record.flow.clone(),
        trigger: record.trigger.clone(),
    })?;
    flow_view_for(&snapshot, record.todo_id)
}

#[tool_router]
impl TodoMcpServer {
    #[tool(
        name = "get_snapshot",
        description = "Get the complete current state: all projects, tasks and dependency edges. Use this for a full overview.",
        annotations(read_only_hint = true)
    )]
    async fn get_snapshot(&self, Parameters(_args): Parameters<EmptyArgs>) -> Result<CallToolResult, ErrorData> {
        ok(self.snapshot()?)
    }

    #[tool(
        name = "list_projects",
        description = "List all projects with open/total task counts.",
        annotations(read_only_hint = true)
    )]
    async fn list_projects(&self, Parameters(_args): Parameters<EmptyArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        let projects: Vec<ProjectSummary> = snapshot
            .lists
            .iter()
            .map(|list| {
                let tasks: Vec<&Todo> = snapshot
                    .todos
                    .iter()
                    .filter(|task| task.list_id == list.id)
                    .collect();
                ProjectSummary {
                    id: list.id,
                    name: list.name.clone(),
                    notes: list.notes.clone(),
                    color: list.color.clone(),
                    position: list.position,
                    open_tasks: tasks.iter().filter(|task| !task.completed).count(),
                    total_tasks: tasks.len(),
                }
            })
            .collect();
        ok(projects)
    }

    #[tool(
        name = "list_tasks",
        description = "List tasks with rich status (project, prerequisites, dependents, blockers, at-risk). Filter by project, completion, smart view or text query.",
        annotations(read_only_hint = true)
    )]
    async fn list_tasks(&self, Parameters(args): Parameters<ListTasksArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        let view = match args.view.as_deref().unwrap_or("all") {
            "today" => View::Today,
            "upcoming" => View::Upcoming,
            "completed" => View::Completed,
            _ => View::All,
        };
        let today = today_local();
        let query = args.query.unwrap_or_default();
        let mut tasks = filter_todos(&snapshot.todos, &view, &query, &today);
        if let Some(list_id) = args.list_id {
            tasks.retain(|task| task.list_id == list_id);
        }
        if let Some(completed) = args.completed {
            tasks.retain(|task| task.completed == completed);
        }
        let summaries: Vec<TaskSummary> = tasks
            .iter()
            .map(|task| task_summary(&snapshot, task))
            .collect();
        ok(summaries)
    }

    #[tool(
        name = "get_task",
        description = "Get one task by id with its status and dependency information.",
        annotations(read_only_hint = true)
    )]
    async fn get_task(&self, Parameters(args): Parameters<TaskIdArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        match task_ref(&snapshot, args.id) {
            Some(task) => ok(task),
            None => fail(format!("task {} not found", args.id)),
        }
    }

    #[tool(
        name = "get_stats",
        description = "Get aggregate statistics: totals, today/upcoming/at-risk counts, project and dependency counts.",
        annotations(read_only_hint = true)
    )]
    async fn get_stats(&self, Parameters(_args): Parameters<EmptyArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        let today = today_local();
        let counts = view_counts(&snapshot.todos, &today);
        let at_risk = snapshot
            .todos
            .iter()
            .filter(|task| !task.completed && super_todo_core::is_at_risk(task, &today))
            .count();
        ok(StatsSummary {
            total_tasks: snapshot.todos.len(),
            open_tasks: counts.all,
            completed_tasks: counts.completed,
            today: counts.today,
            upcoming: counts.upcoming,
            at_risk,
            projects: snapshot.lists.len(),
            dependencies: snapshot.dependencies.len(),
        })
    }

    #[tool(
        name = "list_dependencies",
        description = "List every dependency edge with task titles and whether the prerequisite is satisfied. Each edge means the task waits on the prerequisite.",
        annotations(read_only_hint = true)
    )]
    async fn list_dependencies(&self, Parameters(_args): Parameters<EmptyArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        let mut edges: Vec<DependencyEdge> = Vec::new();
        for TodoDependency { todo_id, depends_on_id, .. } in &snapshot.dependencies {
            let (Some(todo), Some(prereq)) = (
                find_task(&snapshot, *todo_id),
                find_task(&snapshot, *depends_on_id),
            ) else {
                continue;
            };
            edges.push(DependencyEdge {
                todo_id: *todo_id,
                depends_on_id: *depends_on_id,
                todo_title: todo.title.clone(),
                depends_on_title: prereq.title.clone(),
                prerequisite_completed: prereq.completed,
                satisfied: prereq.completed,
            });
        }
        ok(edges)
    }

    #[tool(
        name = "get_task_dependencies",
        description = "Get the full dependency context for one task: its prerequisites, dependents, incomplete blockers and its position in the critical path.",
        annotations(read_only_hint = true)
    )]
    async fn get_task_dependencies(&self, Parameters(args): Parameters<TaskIdArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        if find_task(&snapshot, args.id).is_none() {
            return fail(format!("task {} not found", args.id));
        }
        let visible: Vec<i64> = snapshot.todos.iter().map(|task| task.id).collect();
        let path = critical_path(&visible, &snapshot.dependencies);
        let prerequisites: Vec<TaskSummary> = direct_dependencies(args.id, &snapshot.dependencies)
            .into_iter()
            .filter_map(|id| task_ref(&snapshot, id))
            .collect();
        let dependents: Vec<TaskSummary> = direct_dependents(args.id, &snapshot.dependencies)
            .into_iter()
            .filter_map(|id| task_ref(&snapshot, id))
            .collect();
        let incomplete = completion_blockers(args.id, &snapshot.todos, &snapshot.dependencies);
        ok(TaskDependencies {
            task_id: args.id,
            task_title: find_task(&snapshot, args.id).unwrap().title.clone(),
            prerequisites,
            dependents,
            direct_prerequisites: direct_dependencies(args.id, &snapshot.dependencies),
            direct_dependents: direct_dependents(args.id, &snapshot.dependencies),
            incomplete_prerequisites: incomplete,
            critical_path: path.todo_ids,
        })
    }

    #[tool(
        name = "get_critical_path",
        description = "Find the longest prerequisite chain (critical path) among tasks, returned as ordered task ids.",
        annotations(read_only_hint = true)
    )]
    async fn get_critical_path(&self, Parameters(_args): Parameters<EmptyArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        let visible: Vec<i64> = snapshot.todos.iter().map(|task| task.id).collect();
        ok(critical_path(&visible, &snapshot.dependencies))
    }

    #[tool(
        name = "query_tasks",
        description = "Simple text search over task titles and notes (case-insensitive). Returns matching tasks with status.",
        annotations(read_only_hint = true)
    )]
    async fn query_tasks(&self, Parameters(args): Parameters<QueryArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        let query = args.query.unwrap_or_default();
        let today = today_local();
        let tasks = filter_todos(&snapshot.todos, &View::All, &query, &today);
        let summaries: Vec<TaskSummary> = tasks
            .iter()
            .map(|task| task_summary(&snapshot, task))
            .collect();
        ok(summaries)
    }

    #[tool(
        name = "create_project",
        description = "Create a new project. Returns the created project id in the full snapshot."
    )]
    async fn create_project(&self, Parameters(args): Parameters<CreateProjectArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.mutate(|db| {
            db.create_list(CreateListInput {
                name: args.name,
                notes: args.notes.unwrap_or_default(),
                color: args.color,
            })
        })?;
        ok(snapshot)
    }

    #[tool(
        name = "update_project",
        description = "Rename, recolor or update notes of an existing project by id. Omit notes to keep them."
    )]
    async fn update_project(&self, Parameters(args): Parameters<UpdateProjectArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.mutate(|db| {
            let notes = match args.notes {
                Some(notes) => notes,
                None => db
                    .snapshot()?
                    .lists
                    .into_iter()
                    .find(|list| list.id == args.id)
                    .map(|list| list.notes)
                    .unwrap_or_default(),
            };
            db.update_list(UpdateListInput {
                id: args.id,
                name: args.name,
                notes,
                color: args.color,
            })
        })?;
        ok(snapshot)
    }

    #[tool(
        name = "delete_project",
        description = "Delete a project by id. Its tasks move to the default project; dependencies are preserved. The default project (id 1) cannot be deleted."
    )]
    async fn delete_project(&self, Parameters(args): Parameters<IdArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.mutate(|db| db.delete_list(args.id))?;
        ok(snapshot)
    }

    #[tool(
        name = "complete_project",
        description = "Mark all open tasks in a project as completed in one step."
    )]
    async fn complete_project(&self, Parameters(args): Parameters<IdArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.mutate(|db| db.complete_list(args.id))?;
        ok(snapshot)
    }

    #[tool(
        name = "create_task",
        description = "Create a new task, optionally with prerequisites (dependsOnIds). Due/risk dates use YYYY-MM-DDTHH:MM local format."
    )]
    async fn create_task(&self, Parameters(args): Parameters<CreateTaskArgs>) -> Result<CallToolResult, ErrorData> {
        let list_id = args.list_id.unwrap_or(1);
        let dependencies = args.depends_on_ids.clone();
        let notes = args.notes.clone();
        let title = args.title.clone();
        let priority = args.priority.unwrap_or_default();
        let due_date = args.due_date.clone();
        let risk_date = args.risk_date.clone();
        let external = args.external;

        let snapshot = self.mutate(|db| {
            let snapshot = db.create_todo(CreateTodoInput {
                title: title.clone(),
                notes: notes.clone(),
                priority,
                due_date: due_date.clone(),
                risk_date: risk_date.clone(),
                external,
                list_id,
            })?;
            if let Some(ids) = &dependencies {
                let task = snapshot
                    .todos
                    .iter()
                    .find(|task| task.title == title && task.list_id == list_id)
                    .ok_or_else(|| "created task was not found".to_string())?;
                let existing = snapshot.dependencies.clone();
                let todo_ids: std::collections::BTreeSet<i64> =
                    snapshot.todos.iter().map(|task| task.id).collect();
                let validated = super_todo_core::validate_dependency_ids(task.id, ids, &existing, &todo_ids)?;
                let mut updated = snapshot.todos.clone();
                let current = updated.iter_mut().find(|item| item.id == task.id).unwrap();
                return db.update_todo(UpdateTodoInput {
                    id: task.id,
                    title: current.title.clone(),
                    notes: current.notes.clone(),
                    priority: current.priority,
                    due_date: current.due_date.clone(),
                    risk_date: current.risk_date.clone(),
                    external: current.external,
                    list_id: current.list_id,
                    depends_on_ids: Some(validated),
                });
            }
            Ok(snapshot)
        })?;
        ok(snapshot)
    }

    #[tool(
        name = "update_task",
        description = "Update a task by id. Pass dependsOnIds to replace all prerequisites, or omit to keep them."
    )]
    async fn update_task(&self, Parameters(args): Parameters<UpdateTaskArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.mutate(|db| {
            db.update_todo(UpdateTodoInput {
                id: args.id,
                title: args.title.clone(),
                notes: args.notes.clone(),
                priority: args.priority.unwrap_or_default(),
                due_date: args.due_date.clone(),
                risk_date: args.risk_date.clone(),
                external: args.external,
                list_id: args.list_id,
                depends_on_ids: args.depends_on_ids.clone(),
            })
        })?;
        ok(snapshot)
    }

    #[tool(
        name = "complete_task",
        description = "Toggle a task's completion. Completing a task with unfinished prerequisites is rejected; reopening cascades to completed dependents."
    )]
    async fn complete_task(&self, Parameters(args): Parameters<TaskIdArgs>) -> Result<CallToolResult, ErrorData> {
        let result = self.mutate(|db| db.toggle_todo(args.id))?;
        ok(result)
    }

    #[tool(
        name = "delete_task",
        description = "Delete a task by id. All dependency edges touching it are removed."
    )]
    async fn delete_task(&self, Parameters(args): Parameters<TaskIdArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.mutate(|db| db.delete_todo(args.id))?;
        ok(snapshot)
    }

    #[tool(
        name = "add_dependency",
        description = "Make one task depend on another (the prerequisite). Cycles, self-dependencies and invalid ids are rejected."
    )]
    async fn add_dependency(&self, Parameters(args): Parameters<DependencyArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        let task = match task_ref(&snapshot, args.todo_id) {
            Some(task) => task,
            None => return fail(format!("task {} not found", args.todo_id)),
        };
        if find_task(&snapshot, args.depends_on_id).is_none() {
            return fail(format!("prerequisite task {} not found", args.depends_on_id));
        }
        let mut ids = task.prerequisites;
        if !ids.contains(&args.depends_on_id) {
            ids.push(args.depends_on_id);
        }
        let snapshot = self.mutate(|db| {
            db.update_todo(UpdateTodoInput {
                id: args.todo_id,
                title: task.title.clone(),
                notes: String::new(),
                priority: task.priority,
                due_date: task.due_date.clone(),
                risk_date: task.risk_date.clone(),
                external: task.external,
                list_id: task.list_id,
                depends_on_ids: Some(ids.clone()),
            })
        })?;
        ok(snapshot)
    }

    #[tool(
        name = "remove_dependency",
        description = "Remove a prerequisite from a task."
    )]
    async fn remove_dependency(&self, Parameters(args): Parameters<DependencyArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        let task = match task_ref(&snapshot, args.todo_id) {
            Some(task) => task,
            None => return fail(format!("task {} not found", args.todo_id)),
        };
        let ids: Vec<i64> = task
            .prerequisites
            .into_iter()
            .filter(|id| *id != args.depends_on_id)
            .collect();
        let snapshot = self.mutate(|db| {
            db.update_todo(UpdateTodoInput {
                id: args.todo_id,
                title: task.title.clone(),
                notes: String::new(),
                priority: task.priority,
                due_date: task.due_date.clone(),
                risk_date: task.risk_date.clone(),
                external: task.external,
                list_id: task.list_id,
                depends_on_ids: Some(ids.clone()),
            })
        })?;
        ok(snapshot)
    }

    #[tool(
        name = "get_task_ai_actions",
        description = "Get a task's task-level AI action configuration (risk and due triggers) together with all AI execution runs, including step AI runs that carry flowRunId and stepId.",
        annotations(read_only_hint = true)
    )]
    async fn get_task_ai_actions(&self, Parameters(args): Parameters<TaskIdArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        let Some(task) = find_task(&snapshot, args.id) else {
            return fail(format!("task {} not found", args.id));
        };
        let actions = snapshot
            .ai_actions
            .iter()
            .filter(|action| action.todo_id == args.id)
            .map(|action| AiActionConfigView {
                trigger: action.trigger.as_str().to_string(),
                enabled: action.enabled,
                prompt: action.prompt.clone(),
                updated_at: action.updated_at,
            })
            .collect();
        let mut runs: Vec<&TaskAiRun> = snapshot
            .ai_runs
            .iter()
            .filter(|run| run.todo_id == args.id)
            .collect();
        runs.sort_by_key(|run| (run.created_at, run.id));
        ok(TaskAiActionsView {
            task_id: task.id,
            task_title: task.title.clone(),
            actions,
            runs: runs.into_iter().map(ai_run_summary).collect(),
        })
    }

    #[tool(
        name = "set_task_ai_action",
        description = "Configure a task-level AI action for a task. trigger is risk or due; it fires once when that time is reached. Repeating flow triggers are configured on the flow with set_flow_trigger, and step AI actions with update_step. Returns the updated snapshot."
    )]
    async fn set_task_ai_action(&self, Parameters(args): Parameters<SetTaskAiActionArgs>) -> Result<CallToolResult, ErrorData> {
        let Some(trigger) = AiTrigger::from_task_str(&args.trigger) else {
            return fail(super_todo_core::t("error.ai.invalid_trigger").to_string());
        };
        let snapshot = self.mutate(|db| {
            db.save_task_ai_action(
                args.task_id,
                trigger,
                TaskAiActionInput {
                    enabled: args.enabled,
                    prompt: args.prompt.clone(),
                },
            )
        })?;
        ok(snapshot)
    }

    #[tool(
        name = "clear_task_ai_action",
        description = "Remove one AI action configuration from a task and cancel its pending requests. Returns the updated snapshot."
    )]
    async fn clear_task_ai_action(&self, Parameters(args): Parameters<ClearTaskAiActionArgs>) -> Result<CallToolResult, ErrorData> {
        let Some(trigger) = AiTrigger::from_task_str(&args.trigger) else {
            return fail(super_todo_core::t("error.ai.invalid_trigger").to_string());
        };
        let snapshot = self.mutate(|db| db.clear_task_ai_action(args.task_id, trigger))?;
        ok(snapshot)
    }

    #[tool(
        name = "list_ai_actions",
        description = "List task AI action execution requests. Defaults to pending requests; filter by status (pending, running, succeeded, failed, cancelled, all), trigger (risk/due/enter/complete/fail/manual) or task id. Step runs include flowRunId and stepId. Includes task context and the prompt to execute.",
        annotations(read_only_hint = true)
    )]
    async fn list_ai_actions(&self, Parameters(args): Parameters<ListAiActionsArgs>) -> Result<CallToolResult, ErrorData> {
        let status_filter = match args.status.as_deref().unwrap_or("pending") {
            "all" => None,
            value => match AiRunStatus::from_str(value) {
                Some(status) => Some(status),
                None => return fail(format!("invalid status filter: {value}")),
            },
        };
        let trigger_filter = match args.trigger.as_deref() {
            Some(value) => match AiTrigger::from_str(value) {
                Some(trigger) => Some(trigger),
                None => return fail(format!("invalid trigger filter: {value}")),
            },
            None => None,
        };
        let snapshot = self.snapshot()?;
        let mut requests: Vec<AiActionRequest> = snapshot
            .ai_runs
            .iter()
            .filter(|run| status_filter.is_none_or(|status| run.status == status))
            .filter(|run| trigger_filter.is_none_or(|trigger| run.trigger == trigger))
            .filter(|run| args.task_id.is_none_or(|task_id| run.todo_id == task_id))
            .filter_map(|run| ai_action_request(&snapshot, run))
            .collect();
        requests.sort_by_key(|request| (request.created_at, request.run_id));
        ok(requests)
    }

    #[tool(
        name = "claim_ai_action",
        description = "Atomically claim a pending AI action request (pending -> running). Returns the full task context and prompt to execute. Fails if another agent already claimed it."
    )]
    async fn claim_ai_action(&self, Parameters(args): Parameters<ClaimAiActionArgs>) -> Result<CallToolResult, ErrorData> {
        let agent = args.agent.clone().unwrap_or_else(|| "mcp-agent".to_string());
        let request = self.mutate(|db| {
            db.claim_ai_run(args.run_id, &agent)?;
            let snapshot = db.snapshot()?;
            snapshot
                .ai_runs
                .iter()
                .find(|run| run.id == args.run_id)
                .and_then(|run| ai_action_request(&snapshot, run))
                .ok_or_else(|| super_todo_core::t("error.ai.run_missing").to_string())
        })?;
        ok(request)
    }

    #[tool(
        name = "complete_ai_action",
        description = "Record an AI action execution result on its task. status is succeeded (default) or failed; succeeded requires a non-empty result, and result/error plus agent are stored on the run and shown in the task detail."
    )]
    async fn complete_ai_action(&self, Parameters(args): Parameters<CompleteAiActionArgs>) -> Result<CallToolResult, ErrorData> {
        let status = match args.status.as_deref().unwrap_or("succeeded") {
            "succeeded" | "completed" | "success" => AiRunStatus::Succeeded,
            "failed" | "error" => AiRunStatus::Failed,
            other => return fail(format!("invalid status: {other}")),
        };
        let request = self.mutate(|db| {
            db.finish_ai_run(
                args.run_id,
                status,
                args.result.clone().unwrap_or_default(),
                args.error.clone().unwrap_or_default(),
                args.agent.as_deref(),
            )?;
            let snapshot = db.snapshot()?;
            snapshot
                .ai_runs
                .iter()
                .find(|run| run.id == args.run_id)
                .and_then(|run| ai_action_request(&snapshot, run))
                .ok_or_else(|| super_todo_core::t("error.ai.run_missing").to_string())
        })?;
        ok(request)
    }

    #[tool(
        name = "cancel_ai_action",
        description = "Cancel a pending AI action request so it will not be executed."
    )]
    async fn cancel_ai_action(&self, Parameters(args): Parameters<CancelAiActionArgs>) -> Result<CallToolResult, ErrorData> {
        let request = self.mutate(|db| {
            db.cancel_ai_run(args.run_id)?;
            let snapshot = db.snapshot()?;
            snapshot
                .ai_runs
                .iter()
                .find(|run| run.id == args.run_id)
                .and_then(|run| ai_action_request(&snapshot, run))
                .ok_or_else(|| super_todo_core::t("error.ai.run_missing").to_string())
        })?;
        ok(request)
    }


    #[tool(
        name = "get_task_flow",
        description = "Read a task's step flow: progress mode, progress, step nodes, branch/decision nodes, edges and each step's AI action."
    )]
    async fn get_task_flow(&self, Parameters(args): Parameters<GetTaskFlowArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.snapshot()?;
        if !snapshot.todos.iter().any(|todo| todo.id == args.task_id) {
            return fail(format!("task {} was not found", args.task_id));
        }
        let record = snapshot
            .flows
            .iter()
            .find(|record| record.todo_id == args.task_id)
            .cloned()
            .unwrap_or_else(|| TaskFlowRecord::new(args.task_id, mcp_now_ms()));
        ok(flow_view(&record, &snapshot.flow_runs))
    }

    #[tool(
        name = "create_step",
        description = "Create a step in a task's flow. Without decisionId/branchId the step is appended to the main flow before the end; with both it is appended at the end of that decision branch."
    )]
    async fn create_step(&self, Parameters(args): Parameters<CreateStepArgs>) -> Result<CallToolResult, ErrorData> {
        let description = args.description.trim().to_string();
        if description.is_empty() {
            return fail("step description must not be empty");
        }
        if args.decision_id.is_some() != args.branch_id.is_some() {
            return fail("decisionId and branchId must be provided together");
        }
        let view = self.mutate(|db| {
            let mut record = load_flow_record(db, args.task_id)?;
            let done = args.done.unwrap_or(false);
            if record.flow.nodes.is_empty() {
                if args.decision_id.is_some() {
                    return Err("task has no flow yet; create a main step first".to_string());
                }
                let id = next_flow_id(&record.flow, "s");
                record.flow = starter_flow(&description, &id);
                if done {
                    if let Some(node) = record.flow.node_mut(&id) {
                        node.done = true;
                    }
                }
                return save_flow_record(db, &record);
            }
            if let Some(decision_id) = &args.decision_id {
                let branch_id = args.branch_id.as_deref().unwrap_or_default();
                let decision = record.flow.node(decision_id).cloned().ok_or_else(|| {
                    format!("decision node {decision_id} was not found")
                })?;
                if decision.node_type != FlowNodeType::Decision {
                    return Err(format!("node {decision_id} is not a decision node"));
                }
                if !decision.branches.iter().any(|branch| branch.id == branch_id) {
                    return Err(format!(
                        "branch {branch_id} was not found on decision {decision_id}"
                    ));
                }
                let id = next_flow_id(&record.flow, "s");
                let mut node = FlowNode::new(id, FlowNodeType::Step, description, 0.0, 0.0);
                node.done = done;
                node.ai = Some(StepAiAction::default());
                splice_step_after(&mut record.flow, decision_id, branch_id, node);
            } else {
                let anchor_id = if let Some(start) = record
                    .flow
                    .nodes
                    .iter()
                    .find(|node| node.node_type == FlowNodeType::Start)
                {
                    Some(start.id.clone())
                } else if let Some(step) = record
                    .flow
                    .step_nodes()
                    .find(|node| {
                        !record.flow.edges.iter().any(|edge| {
                            edge.from == node.id && edge.port == "out" && !record.flow.is_loop(edge)
                        })
                    })
                    .or_else(|| {
                        record
                            .flow
                            .step_nodes()
                            .max_by(|a, b| a.x.total_cmp(&b.x))
                    }) {
                    Some(step.id.clone())
                } else {
                    None
                };
                let id = next_flow_id(&record.flow, "s");
                let mut node = FlowNode::new(id, FlowNodeType::Step, description, 0.0, 0.0);
                node.done = done;
                node.ai = Some(StepAiAction::default());
                if let Some(anchor_id) = anchor_id {
                    splice_step_after(&mut record.flow, &anchor_id, "out", node);
                } else {
                    let max_x = record
                        .flow
                        .nodes
                        .iter()
                        .map(|node| node.x)
                        .fold(0.0f32, f32::max);
                    node.x = max_x + 235.0;
                    node.y = 240.0;
                    record.flow.nodes.push(node);
                }
            }
            save_flow_record(db, &record)
        })?;
        ok(view)
    }

    #[tool(
        name = "update_step",
        description = "Modify a step: description, completion, or its AI action (enabled/trigger/prompt)."
    )]
    async fn update_step(&self, Parameters(args): Parameters<UpdateStepArgs>) -> Result<CallToolResult, ErrorData> {
        let view = self.mutate(|db| {
            let mut record = load_flow_record(db, args.task_id)?;
            {
                let node = record
                    .flow
                    .node_mut(&args.node_id)
                    .ok_or_else(|| format!("node {} was not found", args.node_id))?;
                if node.node_type != FlowNodeType::Step {
                    return Err(format!("node {} is not a step", args.node_id));
                }
                if let Some(description) = &args.description {
                    let trimmed = description.trim();
                    if trimmed.is_empty() {
                        return Err("step description must not be empty".to_string());
                    }
                    node.description = trimmed.to_string();
                }
                if let Some(done) = args.done {
                    node.done = done;
                }
                let trigger = match &args.ai_trigger {
                    Some(value) => Some(
                        StepAiTrigger::from_str(value)
                            .ok_or_else(|| format!("unknown step AI trigger: {value}"))?,
                    ),
                    None => None,
                };
                if args.ai_enabled.is_some()
                    || trigger.is_some()
                    || args.ai_prompt.is_some()
                    || args.ai_auto_complete.is_some()
                {
                    let ai = node.ai.get_or_insert_with(StepAiAction::default);
                    if let Some(enabled) = args.ai_enabled {
                        ai.enabled = enabled;
                    }
                    if let Some(trigger) = trigger {
                        ai.trigger = trigger;
                    }
                    if let Some(prompt) = &args.ai_prompt {
                        ai.prompt = prompt.clone();
                    }
                    if let Some(auto_complete) = args.ai_auto_complete {
                        ai.auto_complete = auto_complete;
                    }
                    if ai.enabled && ai.prompt.trim().is_empty() {
                        return Err(super_todo_core::t("error.ai.prompt_empty").to_string());
                    }
                }
            }
            save_flow_record(db, &record)?;
            if args.done == Some(true) {
                let snapshot = db.snapshot()?;
                if let Some(run) = snapshot.flow_runs.iter().rev().find(|run| {
                    run.todo_id == args.task_id
                        && run.is_active()
                        && run.state.current.as_deref() == Some(args.node_id.as_str())
                }) {
                    db.complete_flow_step(run.id, &args.node_id)?;
                }
            }
            let snapshot = db.snapshot()?;
            flow_view_for(&snapshot, args.task_id)
        })?;
        ok(view)
    }

    #[tool(
        name = "delete_step",
        description = "Delete a step from a task's flow and reconnect its upstream/downstream main-flow neighbors."
    )]
    async fn delete_step(&self, Parameters(args): Parameters<DeleteStepArgs>) -> Result<CallToolResult, ErrorData> {
        let view = self.mutate(|db| {
            let mut record = load_flow_record(db, args.task_id)?;
            let node = record
                .flow
                .node(&args.node_id)
                .cloned()
                .ok_or_else(|| format!("node {} was not found", args.node_id))?;
            if node.node_type != FlowNodeType::Step {
                return Err(format!("node {} is not a step", args.node_id));
            }
            let incoming = record
                .flow
                .edges
                .iter()
                .find(|edge| edge.to == args.node_id && !record.flow.is_loop(edge))
                .cloned();
            let outgoing = record
                .flow
                .edges
                .iter()
                .find(|edge| edge.from == args.node_id && edge.port == "out" && !record.flow.is_loop(edge))
                .cloned();
            record
                .flow
                .edges
                .retain(|edge| edge.from != args.node_id && edge.to != args.node_id);
            record.flow.nodes.retain(|item| item.id != args.node_id);
            if let (Some(incoming), Some(outgoing)) = (incoming, outgoing) {
                let id = next_flow_id(&record.flow, "e");
                record.flow.edges.push(FlowEdge {
                    id,
                    from: incoming.from,
                    port: incoming.port,
                    to: outgoing.to,
                    label: outgoing.label,
                    loop_edge: outgoing.loop_edge,
                    bends: outgoing.bends,
                    auto_routed: outgoing.auto_routed,
                });
            }
            save_flow_record(db, &record)
        })?;
        ok(view)
    }

    #[tool(
        name = "run_task_flow",
        description = "Start a manual flow run instance for a task. Fails if another instance is still unfinished. Step AI actions configured for enter/complete/fail fire as the instance advances."
    )]
    async fn run_task_flow(&self, Parameters(args): Parameters<GetTaskFlowArgs>) -> Result<CallToolResult, ErrorData> {
        let view = self.mutate(|db| {
            let snapshot = db.run_task_flow(args.task_id)?;
            flow_view_for(&snapshot, args.task_id)
        })?;
        ok(view)
    }

    #[tool(
        name = "complete_flow_step",
        description = "Mark the active step of a flow run instance complete, trigger its complete AI action and advance to the next node (or waiting decision/end)."
    )]
    async fn complete_flow_step(&self, Parameters(args): Parameters<CompleteStepArgs>) -> Result<CallToolResult, ErrorData> {
        let view = self.mutate(|db| {
            let snapshot = db.complete_flow_step(args.flow_run_id, &args.step_id)?;
            let todo_id = snapshot
                .flow_runs
                .iter()
                .find(|run| run.id == args.flow_run_id)
                .map(|run| run.todo_id)
                .ok_or_else(|| super_todo_core::t("error.flow.run_missing").to_string())?;
            flow_view_for(&snapshot, todo_id)
        })?;
        ok(view)
    }

    #[tool(
        name = "fail_flow_step",
        description = "Mark the active step of a flow run instance failed, trigger its fail AI action and terminate the instance."
    )]
    async fn fail_flow_step(&self, Parameters(args): Parameters<FailStepArgs>) -> Result<CallToolResult, ErrorData> {
        let view = self.mutate(|db| {
            let snapshot = db.fail_flow_step(args.flow_run_id, &args.step_id)?;
            let todo_id = snapshot
                .flow_runs
                .iter()
                .find(|run| run.id == args.flow_run_id)
                .map(|run| run.todo_id)
                .ok_or_else(|| super_todo_core::t("error.flow.run_missing").to_string())?;
            flow_view_for(&snapshot, todo_id)
        })?;
        ok(view)
    }

    #[tool(
        name = "choose_flow_branch",
        description = "Choose a branch at the decision node currently waiting in a flow run instance and advance."
    )]
    async fn choose_flow_branch(&self, Parameters(args): Parameters<ChooseBranchArgs>) -> Result<CallToolResult, ErrorData> {
        let view = self.mutate(|db| {
            let snapshot = db.choose_flow_branch(args.flow_run_id, &args.decision_id, &args.branch_id)?;
            let todo_id = snapshot
                .flow_runs
                .iter()
                .find(|run| run.id == args.flow_run_id)
                .map(|run| run.todo_id)
                .ok_or_else(|| super_todo_core::t("error.flow.run_missing").to_string())?;
            flow_view_for(&snapshot, todo_id)
        })?;
        ok(view)
    }

    #[tool(
        name = "cancel_flow_run",
        description = "Cancel an unfinished flow run instance and its pending step AI runs."
    )]
    async fn cancel_flow_run(&self, Parameters(args): Parameters<FlowRunIdArgs>) -> Result<CallToolResult, ErrorData> {
        let view = self.mutate(|db| {
            let snapshot = db.cancel_flow_run(args.flow_run_id)?;
            let todo_id = snapshot
                .flow_runs
                .iter()
                .find(|run| run.id == args.flow_run_id)
                .map(|run| run.todo_id)
                .ok_or_else(|| super_todo_core::t("error.flow.run_missing").to_string())?;
            flow_view_for(&snapshot, todo_id)
        })?;
        ok(view)
    }

    #[tool(
        name = "set_flow_trigger",
        description = "Configure the flow trigger of a task: reaching startAt starts one flow run instance; provide intervalMinutes (and optionally repeatEndAt) to repeat. When the previous instance is still unfinished, the slot is recorded as skipped."
    )]
    async fn set_flow_trigger(&self, Parameters(args): Parameters<SetFlowTriggerArgs>) -> Result<CallToolResult, ErrorData> {
        let view = self.mutate(|db| {
            let mut record = load_flow_record(db, args.task_id)?;
            record.trigger = FlowTrigger {
                enabled: args.enabled,
                start_at: args.start_at.clone(),
                repeat: args.interval_minutes.map(|interval_minutes| FlowRepeat {
                    interval_minutes,
                    end_at: args.repeat_end_at.clone(),
                }),
            };
            save_flow_record(db, &record)
        })?;
        ok(view)
    }

    #[tool(
        name = "clear_completed",
        description = "Permanently delete all completed tasks."
    )]
    async fn clear_completed(&self, Parameters(_args): Parameters<EmptyArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.mutate(|db| db.clear_completed())?;
        ok(snapshot)
    }
}

#[tool_handler(
    name = "super-todo-mcp",
    version = "0.1.0",
    instructions = "Manage Super Todo projects, tasks, prerequisites, task steps/flows and task AI actions. Use get_task_flow/create_step/update_step/delete_step for task steps. All dates use YYYY-MM-DDTHH:MM local time. Use list_ai_actions to find triggered AI action requests, claim one, then complete_ai_action with the result. Read tools are safe to call freely; write tools immediately affect the desktop app's data."
)]
impl ServerHandler for TodoMcpServer {}
