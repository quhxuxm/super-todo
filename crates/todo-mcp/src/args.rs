use schemars::JsonSchema;
use serde::Deserialize;
use super_todo_core::Priority;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EmptyArgs {}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct IdArgs {
    /// The numeric id of the project or task.
    pub id: i64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListTasksArgs {
    /// Only tasks belonging to this project id. Omit for all projects.
    pub list_id: Option<i64>,
    /// Only completed (true) or open (false) tasks. Omit for both.
    pub completed: Option<bool>,
    /// Optional case-insensitive search over titles and notes.
    pub query: Option<String>,
    /// Optional smart view filter: all, today, upcoming, completed.
    pub view: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueryArgs {
    /// Optional case-insensitive search text.
    pub query: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateProjectArgs {
    /// Display name of the new project (max 48 chars, unique).
    pub name: String,
    /// Hex color such as #5B7CFA. Empty uses the default.
    #[serde(default)]
    pub color: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProjectArgs {
    /// Id of the project to rename/recolor.
    pub id: i64,
    /// New display name (max 48 chars, unique).
    pub name: String,
    /// New hex color such as #5B7CFA.
    pub color: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateTaskArgs {
    /// Task title (required, max 200 chars).
    pub title: String,
    /// Rich HTML notes fragment.
    #[serde(default)]
    pub notes: String,
    /// low, medium or high. Defaults to medium.
    #[serde(default)]
    pub priority: Option<Priority>,
    /// Due date/time as YYYY-MM-DDTHH:MM (local time).
    #[serde(default)]
    pub due_date: Option<String>,
    /// Risk threshold date/time as YYYY-MM-DDTHH:MM. Defaults to the due date.
    #[serde(default)]
    pub risk_date: Option<String>,
    /// Marks the task as waiting on an external party.
    #[serde(default)]
    pub external: bool,
    /// Project id. Omit or use 1 for the default project.
    #[serde(default)]
    pub list_id: Option<i64>,
    /// Ids of tasks that must be completed first.
    #[serde(default)]
    pub depends_on_ids: Option<Vec<i64>>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTaskArgs {
    /// Id of the task to update.
    pub id: i64,
    /// New title (max 200 chars).
    pub title: String,
    /// New rich HTML notes fragment.
    #[serde(default)]
    pub notes: String,
    /// low, medium or high.
    #[serde(default)]
    pub priority: Option<Priority>,
    /// New due date/time as YYYY-MM-DDTHH:MM.
    #[serde(default)]
    pub due_date: Option<String>,
    /// New risk threshold date/time.
    #[serde(default)]
    pub risk_date: Option<String>,
    /// Whether the task waits on an external party.
    #[serde(default)]
    pub external: bool,
    /// Project id to move the task to.
    pub list_id: i64,
    /// Pass an array to replace all prerequisites, or omit to keep them unchanged.
    #[serde(default)]
    pub depends_on_ids: Option<Vec<i64>>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DependencyArgs {
    /// The task that will depend on `depends_on_id`.
    pub todo_id: i64,
    /// The prerequisite task that must be completed first.
    pub depends_on_id: i64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskIdArgs {
    /// Id of the task.
    pub id: i64,
}
