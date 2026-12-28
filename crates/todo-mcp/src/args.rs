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
    /// Optional rich-text project notes as HTML (max 40000 visible chars, excluding embedded images).
    #[serde(default)]
    pub notes: Option<String>,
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
    /// New rich-text project notes as HTML (max 40000 visible chars, excluding embedded images). Omit to keep existing notes.
    #[serde(default)]
    pub notes: Option<String>,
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

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetTaskAiActionArgs {
    /// Id of the task.
    pub task_id: i64,
    pub trigger: String,
    /// Whether this AI action is enabled.
    pub enabled: bool,
    /// Instructions sent to the AI agent when the trigger fires.
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub repeat_start: Option<String>,
    #[serde(default)]
    pub repeat_end: Option<String>,
    #[serde(default)]
    pub interval_minutes: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClearTaskAiActionArgs {
    /// Id of the task.
    pub task_id: i64,
    pub trigger: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListAiActionsArgs {
    /// Filter by status: pending (default), running, succeeded, failed, cancelled or all.
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub trigger: Option<String>,
    /// Only requests for this task id.
    #[serde(default)]
    pub task_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimAiActionArgs {
    /// Id of the AI action request returned by list_pending_ai_actions.
    pub run_id: i64,
    /// Agent name recorded on the run. Defaults to mcp-agent.
    #[serde(default)]
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompleteAiActionArgs {
    /// Id of the claimed AI action request.
    pub run_id: i64,
    /// succeeded (default) or failed.
    #[serde(default)]
    pub status: Option<String>,
    /// Execution result text stored on the task; required and non-empty when status is succeeded.
    #[serde(default)]
    pub result: Option<String>,
    /// Error message when status is failed.
    #[serde(default)]
    pub error: Option<String>,
    /// Agent name recorded on the run.
    #[serde(default)]
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CancelAiActionArgs {
    /// Id of a pending AI action request.
    pub run_id: i64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetTaskFlowArgs {
    /// Id of the task.
    pub task_id: i64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateStepArgs {
    /// Id of the task that owns the flow.
    pub task_id: i64,
    /// Description of the new step.
    pub description: String,
    /// Whether the new step starts completed.
    #[serde(default)]
    pub done: Option<bool>,
    /// Decision node id when adding the step into one of its branches.
    #[serde(default)]
    pub decision_id: Option<String>,
    /// Branch id of the decision when adding into a branch.
    #[serde(default)]
    pub branch_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStepArgs {
    /// Id of the task that owns the flow.
    pub task_id: i64,
    /// Node id of the step to modify.
    pub node_id: String,
    /// New step description.
    #[serde(default)]
    pub description: Option<String>,
    /// Mark the step completed or not.
    #[serde(default)]
    pub done: Option<bool>,
    /// Enable or disable the step's AI action.
    #[serde(default)]
    pub ai_enabled: Option<bool>,
    /// Step AI trigger: enter, complete, fail or manual.
    #[serde(default)]
    pub ai_trigger: Option<String>,
    /// Prompt for the step's AI action.
    #[serde(default)]
    pub ai_prompt: Option<String>,
    /// Automatically complete the step when its AI action succeeds.
    #[serde(default)]
    pub ai_auto_complete: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CompleteStepArgs {
    /// Id of the active flow run instance.
    pub flow_run_id: i64,
    /// Node id of the active step to complete.
    pub step_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FailStepArgs {
    /// Id of the active flow run instance.
    pub flow_run_id: i64,
    /// Node id of the active step to mark failed.
    pub step_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChooseBranchArgs {
    /// Id of the active flow run instance.
    pub flow_run_id: i64,
    /// Node id of the decision waiting for a branch.
    pub decision_id: String,
    /// Branch id to take.
    pub branch_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FlowRunIdArgs {
    /// Id of the flow run instance.
    pub flow_run_id: i64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetFlowTriggerArgs {
    /// Id of the task that owns the flow.
    pub task_id: i64,
    /// Whether the flow trigger is enabled.
    pub enabled: bool,
    /// First trigger time as YYYY-MM-DDTHH:MM local time.
    #[serde(default)]
    pub start_at: Option<String>,
    /// Repeating interval in minutes (1..10080). Omit for a one-time trigger.
    #[serde(default)]
    pub interval_minutes: Option<u32>,
    /// Inclusive end of the repeat window as YYYY-MM-DDTHH:MM. Omit to repeat indefinitely.
    #[serde(default)]
    pub repeat_end_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeleteStepArgs {
    /// Id of the task that owns the flow.
    pub task_id: i64,
    /// Node id of the step to delete.
    pub node_id: String,
}
