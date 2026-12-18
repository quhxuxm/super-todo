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
    view_counts, AppSnapshot, CreateListInput, CreateTodoInput, Priority, Todo, TodoDependency,
    UpdateListInput, UpdateTodoInput, View,
};
use time::macros::format_description;
use super_todo_store::Database;

use crate::args::{
    CreateProjectArgs, CreateTaskArgs, DependencyArgs, EmptyArgs, IdArgs, ListTasksArgs, QueryArgs,
    TaskIdArgs, UpdateProjectArgs, UpdateTaskArgs,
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
    color: String,
    position: i64,
    open_tasks: usize,
    total_tasks: usize,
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
                color: args.color,
            })
        })?;
        ok(snapshot)
    }

    #[tool(
        name = "update_project",
        description = "Rename or recolor an existing project by id."
    )]
    async fn update_project(&self, Parameters(args): Parameters<UpdateProjectArgs>) -> Result<CallToolResult, ErrorData> {
        let snapshot = self.mutate(|db| {
            db.update_list(UpdateListInput {
                id: args.id,
                name: args.name,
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
    instructions = "Manage Super Todo projects, tasks and their prerequisite dependencies. All dates use YYYY-MM-DDTHH:MM local time. Read tools are safe to call freely; write tools immediately affect the desktop app's data."
)]
impl ServerHandler for TodoMcpServer {}
