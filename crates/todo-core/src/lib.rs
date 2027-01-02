//! Domain models shared by the Tauri backend and the Dioxus frontend.
//!
//! Nothing in this crate depends on a platform, a database, or a UI toolkit, so
//! the rules below can be exercised on the host and compiled to WebAssembly.

use serde::{Deserialize, Serialize};

mod ai;
mod flow;
mod graph;
mod i18n;
mod prompt;
mod sync;
pub use ai::*;
pub use flow::*;
pub use graph::*;
pub use i18n::*;
pub use prompt::*;
pub use sync::*;

/// The default project. It always exists, every task falls back to it when no
/// project is chosen, and it cannot be deleted.
pub const INBOX_LIST_ID: i64 = 1;
pub const TITLE_MAX_CHARS: usize = 200;
/// Rich notes are stored as a small HTML fragment. The limit counts visible
/// characters only: markup and embedded image data do not consume the budget.
pub const NOTES_MAX_CHARS: usize = 40000;
pub const LIST_NAME_MAX_CHARS: usize = 48;
pub const LIST_NOTES_MAX_CHARS: usize = 40000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Low,
    Medium,
    High,
}

impl Default for Priority {
    fn default() -> Self {
        Self::Medium
    }
}

impl Priority {
    pub const ALL: [Priority; 3] = [Priority::Low, Priority::Medium, Priority::High];

    /// Stable identifier persisted in SQLite and used over the IPC boundary.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }

    /// Used when sorting: higher-priority work floats to the top.
    pub fn rank(self) -> u8 {
        match self {
            Self::Low => 1,
            Self::Medium => 2,
            Self::High => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => crate::t("priority.low"),
            Self::Medium => crate::t("priority.medium"),
            Self::High => crate::t("priority.high"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoList {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub notes: String,
    pub color: String,
    pub position: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Todo {
    pub id: i64,
    pub title: String,
    pub notes: String,
    pub completed: bool,
    pub priority: Priority,
    /// Local date/time in `YYYY-MM-DDTHH:MM` form (minute precision).
    /// Lexicographic order is chronological order, which keeps date filtering
    /// cheap and testable. Legacy `YYYY-MM-DD` values are normalized on read.
    pub due_date: Option<String>,
    /// Local date/time after which an unfinished task is considered at risk.
    /// Uses the same `YYYY-MM-DDTHH:MM` form as `due_date`.
    #[serde(default)]
    pub risk_date: Option<String>,
    /// The task waits on other people or an outside party rather than on
    /// work that can be done in this app.
    #[serde(default)]
    pub external: bool,
    /// Manually entered progress percentage (0-100).
    #[serde(default)]
    pub progress: u8,
    pub list_id: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub completed_at: Option<i64>,
}

/// Direction in which dependency arrows are drawn in the graph.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GraphArrowDirection {
    /// `a -> b` means "a is b's prerequisite": arrows point from a task to the
    /// one that waits on it. This is the default and the historical behaviour.
    #[default]
    Forward,
    /// `a <- b` means "a is b's prerequisite": arrows point from a task back
    /// to the prerequisite it waits on.
    Reverse,
}

impl GraphArrowDirection {
    /// Stable identifier persisted in SQLite and used over the IPC boundary.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Forward => "forward",
            Self::Reverse => "reverse",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "forward" => Some(Self::Forward),
            "reverse" => Some(Self::Reverse),
            _ => None,
        }
    }

    /// The other direction, used by the graph's toggle button.
    pub fn reversed(self) -> Self {
        match self {
            Self::Forward => Self::Reverse,
            Self::Reverse => Self::Forward,
        }
    }
}

/// One dependency edge's saved line style and custom bend points.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEdgeRoute {
    /// `straight` or `curved`; legacy `polyline` is read as `straight`.
    /// Omitted uses the layout default.
    #[serde(default)]
    pub mode: Option<String>,
    /// Custom bend points in canvas coordinates, in path order.
    #[serde(default)]
    pub points: Vec<(f32, f32)>,
    /// The bends were generated by the obstacle-avoiding auto router, so a
    /// curved connector should round each corner instead of splining through
    /// them (which could cut back into a card).
    #[serde(default)]
    pub auto_routed: bool,
}

/// Everything needed to restore a dependency graph exactly as the user left
/// it. Stored as JSON in a single `app_settings` row so it is included in
/// database backups and travels to other machines with them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphState {
    /// project id -> task id -> [x, y]
    #[serde(default)]
    pub positions: std::collections::HashMap<i64, std::collections::HashMap<i64, (f32, f32)>>,
    /// project id -> task id -> [width, height]
    #[serde(default)]
    pub sizes: std::collections::HashMap<i64, std::collections::HashMap<i64, (f32, f32)>>,
    /// project id -> [zoom, scrollLeft, scrollTop]
    #[serde(default)]
    pub viewports: std::collections::HashMap<i64, (f32, f32, f32)>,
    /// project id -> edge key -> connector style and bend points
    #[serde(default)]
    pub edge_routes: std::collections::HashMap<
        i64,
        std::collections::HashMap<String, GraphEdgeRoute>,
    >,
    #[serde(default)]
    pub layout_mode: Option<String>,
}

/// A complete view of persisted state. Every mutating command returns a fresh
/// snapshot so the UI never has to reconcile partial updates.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub lists: Vec<TodoList>,
    pub todos: Vec<Todo>,
    /// Directed edges `todo_id -> depends_on_id`; always acyclic.
    #[serde(default)]
    pub dependencies: Vec<TodoDependency>,
    /// How dependency arrows are drawn in the graph. Persisted in SQLite.
    #[serde(default)]
    pub arrow_direction: GraphArrowDirection,
    /// Serialized `GraphState`. Kept as a string so the snapshot stays `Eq`
    /// and the canvas geometry stays independent of the domain model.
    #[serde(default)]
    pub graph_state: String,
    /// General AI context shared by every agent prompt; travels with backups.
    #[serde(default)]
    pub ai_context: String,
    /// AI action execution requests and their recorded results.
    #[serde(default)]
    pub ai_runs: Vec<TaskAiRun>,
    /// Per-task step/branch/loop flows and progress settings.
    #[serde(default)]
    pub flows: Vec<TaskFlowRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToggleTodoResult {
    #[serde(flatten)]
    pub snapshot: AppSnapshot,
    #[serde(default)]
    pub reopened_dependents: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTodoInput {
    pub title: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub due_date: Option<String>,
    #[serde(default)]
    pub risk_date: Option<String>,
    #[serde(default)]
    pub external: bool,
    pub list_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTodoInput {
    pub id: i64,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub due_date: Option<String>,
    #[serde(default)]
    pub risk_date: Option<String>,
    #[serde(default)]
    pub external: bool,
    pub list_id: i64,
    /// `None` keeps existing prerequisites; `Some(ids)` replaces them.
    #[serde(default)]
    pub depends_on_ids: Option<Vec<i64>>,
}

/// Payload for undoing a delete: the task plus every edge that was removed
/// with it (both its own prerequisites and the tasks that depended on it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreTodoInput {
    pub todo: Todo,
    #[serde(default)]
    pub depends_on_ids: Vec<i64>,
    #[serde(default)]
    pub dependent_ids: Vec<i64>,
}

/// Completion snapshot used to undo a completion toggle. Reopening a task
/// cascades to its completed dependents, so undo restores every affected task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoCompletionState {
    pub id: i64,
    pub completed: bool,
    #[serde(default)]
    pub completed_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreCompletionInput {
    #[serde(default)]
    pub states: Vec<TodoCompletionState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateListInput {
    pub name: String,
    #[serde(default)]
    pub notes: String,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateListInput {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub notes: String,
    pub color: String,
}

/// A normalized, validated task ready to be written to storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanTodo {
    pub title: String,
    pub notes: String,
    pub due_date: Option<String>,
    pub risk_date: Option<String>,
}

/// Trim and validate user-entered task fields. Returns a message suitable for
/// showing directly in the UI when validation fails.
pub fn clean_todo_fields(
    title: &str,
    notes: &str,
    due_date: Option<&str>,
    risk_date: Option<&str>,
) -> Result<CleanTodo, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err(crate::t("error.task.title_empty").to_string());
    }
    if title.chars().count() > TITLE_MAX_CHARS {
        return Err(crate::t_args(
            "error.task.title_too_long",
            &[TITLE_MAX_CHARS.to_string()],
        ));
    }

    let notes = notes.trim();
    if notes_char_count(notes) > NOTES_MAX_CHARS {
        return Err(crate::t_args(
            "error.task.notes_too_long",
            &[NOTES_MAX_CHARS.to_string()],
        ));
    }

    let due_date = validate_due_date(due_date)?;
    let risk_date = validate_risk_date(risk_date)?;

    Ok(CleanTodo {
        title: title.to_string(),
        notes: notes.to_string(),
        due_date,
        risk_date,
    })
}

/// Counts visible note characters, ignoring HTML markup (including embedded
/// image data) and decoding entities so each visible character counts once.
pub fn notes_char_count(notes: &str) -> usize {
    let chars: Vec<char> = notes.chars().collect();
    let mut count = 0usize;
    let mut i = 0usize;

    while i < chars.len() {
        match chars[i] {
            '<' => {
                let mut j = i + 1;
                while j < chars.len() && chars[j] != '>' {
                    j += 1;
                }
                if j >= chars.len() {
                    count += 1;
                    i += 1;
                } else {
                    i = j + 1;
                }
            }
            '&' => {
                let mut j = i + 1;
                while j < chars.len()
                    && j - i < 12
                    && (chars[j].is_ascii_alphanumeric() || chars[j] == '#')
                {
                    j += 1;
                }
                if j < chars.len() && chars[j] == ';' && j > i + 1 {
                    let entity: String = chars[i..=j].iter().collect();
                    if is_countable_entity(&entity) {
                        count += 1;
                        i = j + 1;
                        continue;
                    }
                }
                count += 1;
                i += 1;
            }
            _ => {
                count += 1;
                i += 1;
            }
        }
    }
    count
}

fn is_countable_entity(entity: &str) -> bool {
    if matches!(
        entity,
        "&amp;" | "&lt;" | "&gt;" | "&quot;" | "&apos;" | "&nbsp;"
    ) {
        return true;
    }
    let Some(body) = entity.strip_prefix("&#").and_then(|v| v.strip_suffix(';')) else {
        return false;
    };
    let digits = body.strip_prefix('x').unwrap_or(body);
    !digits.is_empty() && digits.len() <= 8 && digits.chars().all(|c| c.is_ascii_hexdigit())
}

/// Accepts `None`, an empty string, `YYYY-MM-DD` (legacy) or a local date/time
/// in `YYYY-MM-DDTHH:MM`. Legacy date-only values keep their calendar day and
/// adopt `00:00` as the time; this avoids a burst of retroactive notifications
/// on upgrade and keeps timestamps at midnight out of compact date labels.
pub fn validate_due_date(raw: Option<&str>) -> Result<Option<String>, String> {
    validate_optional_datetime(raw, crate::t("field.due_date"))
}

/// Risk threshold date/times use the same format as due date/times.
pub fn validate_risk_date(raw: Option<&str>) -> Result<Option<String>, String> {
    validate_optional_datetime(raw, crate::t("field.risk_date"))
}

/// Time used when normalizing a legacy date-only value.
pub const LEGACY_MIGRATED_TIME: &str = "00:00";

/// Default time offered by the date/time picker when creating a new value.
pub const PICKER_DEFAULT_TIME: &str = "10:00";

fn validate_optional_datetime(raw: Option<&str>, label: &str) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    normalize_datetime_value(value)
        .map(Some)
        .ok_or_else(|| crate::t_args("error.datetime.format", &[label]))
}

/// Normalizes a stored value into the canonical `YYYY-MM-DDTHH:MM` form.
/// `None`/empty input maps to `None`; malformed input is an error.
pub fn normalize_datetime(raw: Option<&str>) -> Result<Option<String>, String> {
    validate_optional_datetime(raw, crate::t("field.datetime"))
}

/// Like [`normalize_datetime`], but returns `None` for empty *and* malformed
/// input. Handy for defensive reads from older databases where a bad value
/// should not abort loading the whole snapshot.
pub fn normalize_datetime_value(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if is_valid_datetime(value) {
        // `datetime-local` inputs occasionally use a space separator.
        if value.as_bytes().get(10) == Some(&b' ') {
            let mut canonical = value.to_string();
            canonical.replace_range(10..11, "T");
            return Some(canonical);
        }
        return Some(value.to_string());
    }
    if is_valid_date(value) {
        return Some(format!("{value}T{LEGACY_MIGRATED_TIME}"));
    }
    None
}

/// The `YYYY-MM-DD` calendar part of a (possibly time-bearing) value.
pub fn date_part(value: &str) -> &str {
    value.get(..10).unwrap_or(value)
}

/// The `HH:MM` part of a value, if present.
pub fn time_part(value: &str) -> Option<&str> {
    let bytes = value.as_bytes();
    if bytes.len() >= 16 && matches!(bytes.get(10), Some(b'T' | b' ')) {
        value.get(11..16)
    } else {
        None
    }
}

/// Earliest date that governs Today / Upcoming placement for a task: its due
/// date or its risk threshold, whichever falls first. A task without either
/// date stays outside both views.
pub fn view_anchor_date(todo: &Todo) -> Option<&str> {
    match (todo.due_date.as_deref(), todo.risk_date.as_deref()) {
        (Some(due), Some(risk)) => {
            let due_day = date_part(due);
            let risk_day = date_part(risk);
            if risk_day < due_day || (risk_day == due_day && risk < due) {
                Some(risk)
            } else {
                Some(due)
            }
        }
        (Some(due), None) => Some(due),
        (None, Some(risk)) => Some(risk),
        (None, None) => None,
    }
}

/// An unfinished task is at risk once its threshold *calendar day* is strictly
/// in the past. Time-of-day does not change the risk badge, matching the
/// day-based semantics of the "today"/"upcoming" views.
pub fn is_at_risk(todo: &Todo, today: &str) -> bool {
    !todo.completed
        && todo
            .risk_date
            .as_deref()
            .is_some_and(|risk| date_part(risk) < date_part(today))
}

/// Validates a canonical or legacy-space-separated local date/time.
pub fn is_valid_datetime(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 16
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b' ')
        || bytes[13] != b':'
    {
        return false;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(i, b)| matches!(i, 4 | 7 | 10 | 13) || b.is_ascii_digit())
    {
        return false;
    }
    if !is_valid_date(&value[..10]) {
        return false;
    }
    let hour: u32 = value[11..13].parse().unwrap_or(24);
    let minute: u32 = value[14..16].parse().unwrap_or(60);
    hour <= 23 && minute <= 59
}

pub fn is_valid_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return false;
    }

    let year: u32 = value[0..4].parse().unwrap_or(0);
    let month: u32 = value[5..7].parse().unwrap_or(0);
    let day: u32 = value[8..10].parse().unwrap_or(0);
    if year == 0 || !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    day <= days_in_month(year, month)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_leap_year(year: u32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Trim and validate a project name.
pub fn clean_list_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(crate::t("error.project.name_empty").to_string());
    }
    if name.chars().count() > LIST_NAME_MAX_CHARS {
        return Err(crate::t_args(
            "error.project.name_too_long",
            &[LIST_NAME_MAX_CHARS.to_string()],
        ));
    }
    Ok(name.to_string())
}

/// Trim and validate project notes.
pub fn clean_list_notes(raw: &str) -> Result<String, String> {
    let notes = raw.trim();
    if notes_char_count(notes) > LIST_NOTES_MAX_CHARS {
        return Err(crate::t_args(
            "error.project.notes_too_long",
            &[LIST_NOTES_MAX_CHARS.to_string()],
        ));
    }
    Ok(notes.to_string())
}

/// Validate a `#RRGGBB` color and normalize it to uppercase.
pub fn clean_color(raw: &str) -> Result<String, String> {
    let color = raw.trim();
    if color.len() != 7
        || !color.starts_with('#')
        || !color[1..].chars().all(|c| c.is_ascii_hexdigit())
    {
        return Err(crate::t("error.project.color_invalid").to_string());
    }
    Ok(color.to_ascii_uppercase())
}

/// Canonical ordering used everywhere tasks are displayed: open tasks first,
/// ordered by the earliest of due date and risk threshold (undated last),
/// priority, then newest; completed tasks last, most recently completed first.
pub fn sort_todos(todos: &mut [Todo]) {
    todos.sort_by(|a, b| {
        a.completed.cmp(&b.completed).then_with(|| {
            if a.completed {
                b.completed_at
                    .unwrap_or(0)
                    .cmp(&a.completed_at.unwrap_or(0))
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
            } else {
                let a_due = view_anchor_date(a).unwrap_or("9999-12-31");
                let b_due = view_anchor_date(b).unwrap_or("9999-12-31");
                a_due
                    .cmp(b_due)
                    .then_with(|| b.priority.rank().cmp(&a.priority.rank()))
                    .then_with(|| b.created_at.cmp(&a.created_at))
                    .then_with(|| a.id.cmp(&b.id))
            }
        })
    });
}

/// The selected sidebar destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    All,
    Today,
    Upcoming,
    Completed,
    /// Dependency graph; matches every task (both open and completed).
    Graph,
    List(i64),
}

impl View {
    pub fn matches(&self, todo: &Todo, today: &str) -> bool {
        match self {
            View::All => !todo.completed,
            // "今天" intentionally includes overdue work (by either the due
            // date or the risk threshold) so nothing slips through.
            View::Today => {
                !todo.completed
                    && view_anchor_date(todo)
                        .is_some_and(|anchor| date_part(anchor) <= date_part(today))
            }
            View::Upcoming => {
                !todo.completed
                    && view_anchor_date(todo)
                        .is_some_and(|anchor| date_part(anchor) > date_part(today))
            }
            View::Completed => todo.completed,
            View::Graph => true,
            View::List(id) => todo.list_id == *id,
        }
    }

    pub fn only_completed(&self) -> bool {
        matches!(self, View::Completed)
    }
}

/// Returns the tasks visible for `view`, narrowed by an optional search query,
/// in canonical display order.
pub fn filter_todos(todos: &[Todo], view: &View, query: &str, today: &str) -> Vec<Todo> {
    let query = query.trim().to_lowercase();
    let mut visible: Vec<Todo> = todos
        .iter()
        .filter(|todo| view.matches(todo, today))
        .filter(|todo| {
            query.is_empty()
                || todo.title.to_lowercase().contains(&query)
                || todo.notes.to_lowercase().contains(&query)
        })
        .cloned()
        .collect();
    sort_todos(&mut visible);
    visible
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewCounts {
    pub all: usize,
    pub today: usize,
    pub upcoming: usize,
    pub completed: usize,
}

/// Sidebar badge counts. Only open tasks are counted for All/Today/Upcoming.
pub fn view_counts(todos: &[Todo], today: &str) -> ViewCounts {
    let mut counts = ViewCounts::default();
    for todo in todos {
        if todo.completed {
            counts.completed += 1;
            continue;
        }
        counts.all += 1;
        if let Some(anchor) = view_anchor_date(todo) {
            if date_part(anchor) <= date_part(today) {
                counts.today += 1;
            } else {
                counts.upcoming += 1;
            }
        }
    }
    counts
}

/// Number of open tasks inside a single list.
pub fn list_open_count(todos: &[Todo], list_id: i64) -> usize {
    todos
        .iter()
        .filter(|todo| !todo.completed && todo.list_id == list_id)
        .count()
}

/// Effective progress of one task (0-100). Completed tasks always count as 100%.
pub fn task_progress_percent(todo: &Todo) -> u32 {
    if todo.completed {
        100
    } else {
        u32::from(todo.progress.min(100))
    }
}

/// Average effective task progress of a project (`None` means all projects).
/// Returns `(percent, completed_count, total_count)` for the progress card.
pub fn project_progress(todos: &[Todo], list_id: Option<i64>) -> (u32, usize, usize) {
    let mut sum = 0u64;
    let mut done = 0usize;
    let mut total = 0usize;
    for todo in todos {
        if list_id.is_some_and(|id| todo.list_id != id) {
            continue;
        }
        total += 1;
        done += usize::from(todo.completed);
        sum += u64::from(task_progress_percent(todo));
    }
    let percent = if total == 0 {
        0
    } else {
        (sum as f64 / total as f64).round() as u32
    };
    (percent, done, total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo(id: i64, title: &str, priority: Priority, due: Option<&str>, list: i64) -> Todo {
        Todo {
            id,
            title: title.to_string(),
            notes: String::new(),
            completed: false,
            priority,
            due_date: due.map(str::to_string),
            risk_date: None,
            external: false,
            progress: 0,
            list_id: list,
            created_at: id,
            updated_at: id,
            completed_at: None,
        }
    }

    #[test]
    fn priority_round_trips_through_its_storage_form() {
        for priority in Priority::ALL {
            assert_eq!(Priority::from_str(priority.as_str()), Some(priority));
        }
        assert_eq!(Priority::from_str("urgent"), None);
        assert!(Priority::High.rank() > Priority::Medium.rank());
        assert!(Priority::Medium.rank() > Priority::Low.rank());
    }

    #[test]
    fn arrow_direction_round_trips_and_defaults_to_forward() {
        assert_eq!(GraphArrowDirection::default(), GraphArrowDirection::Forward);
        for direction in [GraphArrowDirection::Forward, GraphArrowDirection::Reverse] {
            assert_eq!(
                GraphArrowDirection::from_str(direction.as_str()),
                Some(direction)
            );
            assert_eq!(direction.reversed().reversed(), direction);
        }
        assert_eq!(GraphArrowDirection::from_str("sideways"), None);
    }

    #[test]
    fn validates_real_calendar_dates() {
        assert!(is_valid_date("2026-12-15"));
        assert!(is_valid_date("2028-02-29"));
        assert!(!is_valid_date("2027-02-29"));
        assert!(is_valid_date("2000-02-29"));
        assert!(!is_valid_date("1900-02-29"));
        assert!(!is_valid_date("2026-13-01"));
        assert!(!is_valid_date("2026-04-31"));
        assert!(!is_valid_date("2026-1-5"));
        assert!(!is_valid_date("not-a-date"));
        assert!(!is_valid_date("0000-01-01"));
    }

    #[test]
    fn normalizes_task_fields_and_reports_errors() {
        let cleaned = clean_todo_fields(
            "  写周报  ",
            "  先整理数据  ",
            Some(" 2026-12-16 "),
            Some(" 2026-12-14 "),
        )
        .expect("valid task");
        assert_eq!(cleaned.title, "写周报");
        assert_eq!(cleaned.notes, "先整理数据");
        assert_eq!(cleaned.due_date.as_deref(), Some("2026-12-16T00:00"));
        assert_eq!(cleaned.risk_date.as_deref(), Some("2026-12-14T00:00"));

        let undated = clean_todo_fields("任务", "", Some("  "), Some(" ")).unwrap();
        assert_eq!(undated.due_date, None);
        assert_eq!(undated.risk_date, None);

        assert!(clean_todo_fields("任务", "", None, Some("2026-02-30")).is_err());

        assert!(clean_todo_fields("   ", "", None, None).is_err());
        assert!(clean_todo_fields(&"字".repeat(TITLE_MAX_CHARS + 1), "", None, None).is_err());
        assert!(clean_todo_fields("任务", &"字".repeat(NOTES_MAX_CHARS + 1), None, None).is_err());
        let image = format!(
            "<p>截图</p><img src=\"data:image/png;base64,{}\">",
            "A".repeat(NOTES_MAX_CHARS * 2)
        );
        assert!(clean_todo_fields("任务", &image, None, None).is_ok());
        let long_text = format!(
            "<p>{}</p><img src=\"data:image/png;base64,{}\">",
            "字".repeat(NOTES_MAX_CHARS),
            "A".repeat(100)
        );
        assert!(clean_todo_fields("任务", &long_text, None, None).is_ok());
        let too_long = format!("<p>{}</p>", "字".repeat(NOTES_MAX_CHARS + 1));
        assert!(clean_todo_fields("任务", &too_long, None, None).is_err());
        let escaped = format!("<p>{}</p>", "&gt;".repeat(NOTES_MAX_CHARS));
        assert!(clean_todo_fields("任务", &escaped, None, None).is_ok());
        assert!(clean_todo_fields("任务", "", Some("2026-02-30"), None).is_err());
    }

    #[test]
    fn counts_visible_note_characters_only() {
        assert_eq!(notes_char_count("<p>Hello <strong>world</strong></p>"), 11);
        assert_eq!(notes_char_count("<p>A &amp; B</p>"), 5);
        assert_eq!(notes_char_count("<p>a &lt; b</p>"), 5);
        assert_eq!(notes_char_count("<p>a &gt; b</p>"), 5);
        assert_eq!(
            notes_char_count("<p>封面</p><img src=\"data:image/png;base64,AAAA\">"),
            2
        );
        assert_eq!(notes_char_count("plain -> text"), 13);
        assert_eq!(notes_char_count("a < b"), 5);
    }

    #[test]
    fn validates_and_normalizes_minute_precision_datetimes() {
        assert!(is_valid_datetime("2026-12-15T09:30"));
        assert!(is_valid_datetime("2026-12-15 09:30"));
        assert!(is_valid_datetime("2028-02-29T23:59"));
        assert!(!is_valid_datetime("2027-02-29T09:00"));
        assert!(!is_valid_datetime("2026-12-15T24:00"));
        assert!(!is_valid_datetime("2026-12-15T09:60"));
        assert!(!is_valid_datetime("2026-12-15T9:30"));
        assert!(!is_valid_datetime("2026-12-15T09:30:00"));
        assert!(!is_valid_datetime("not-a-date"));

        // Legacy date-only values migrate deterministically to midnight.
        assert_eq!(
            normalize_datetime(Some(" 2026-12-15 ")).unwrap().as_deref(),
            Some("2026-12-15T00:00")
        );
        assert_eq!(
            normalize_datetime(Some("2026-12-15T14:35"))
                .unwrap()
                .as_deref(),
            Some("2026-12-15T14:35")
        );
        assert_eq!(
            normalize_datetime(Some("2026-12-15 14:35"))
                .unwrap()
                .as_deref(),
            Some("2026-12-15T14:35")
        );
        assert_eq!(normalize_datetime(Some("   ")).unwrap(), None);
        assert_eq!(normalize_datetime(None).unwrap(), None);
        assert!(normalize_datetime(Some("2026-02-30T09:00")).is_err());

        assert_eq!(date_part("2026-12-15T14:35"), "2026-12-15");
        assert_eq!(date_part("2026-12-15"), "2026-12-15");
        assert_eq!(time_part("2026-12-15T14:35"), Some("14:35"));
        assert_eq!(time_part("2026-12-15"), None);

        // A malformed stored value is dropped defensively rather than panicking.
        assert_eq!(normalize_datetime_value("garbage"), None);
    }

    #[test]
    fn validates_list_name_and_color() {
        assert_eq!(clean_list_name("  阅读清单 ").unwrap(), "阅读清单");
        assert!(clean_list_name("   ").is_err());
        assert_eq!(
            clean_list_name(&"字".repeat(LIST_NAME_MAX_CHARS))
                .unwrap()
                .chars()
                .count(),
            LIST_NAME_MAX_CHARS
        );
        assert!(clean_list_name(&"字".repeat(LIST_NAME_MAX_CHARS + 1)).is_err());

        assert_eq!(clean_list_notes("  每周读完一本  ").unwrap(), "每周读完一本");
        assert!(clean_list_notes(&"字".repeat(LIST_NOTES_MAX_CHARS + 1)).is_err());
        let image = format!(
            "<p>封面</p><img src=\"data:image/png;base64,{}\">",
            "A".repeat(LIST_NOTES_MAX_CHARS * 2)
        );
        assert!(clean_list_notes(&image).is_ok());

        assert_eq!(clean_color(" #4c7df0 ").unwrap(), "#4C7DF0");
        assert!(clean_color("4c7df0").is_err());
        assert!(clean_color("#4C7DF").is_err());
        assert!(clean_color("#GGGGGG").is_err());
    }

    #[test]
    fn today_includes_overdue_tasks_and_upcoming_starts_tomorrow() {
        let mut overdue = todo(
            1,
            "逾期",
            Priority::Medium,
            Some("2026-12-14"),
            INBOX_LIST_ID,
        );
        overdue.completed = false;
        let due_today = todo(2, "今天", Priority::High, Some("2026-12-15"), INBOX_LIST_ID);
        let tomorrow = todo(3, "明天", Priority::Low, Some("2026-12-16"), 2);
        let undated = todo(4, "无日期", Priority::Medium, None, 2);
        let mut finished = todo(
            5,
            "已完成",
            Priority::Medium,
            Some("2026-12-15"),
            INBOX_LIST_ID,
        );
        finished.completed = true;
        finished.completed_at = Some(100);
        let todos = vec![
            overdue,
            due_today.clone(),
            tomorrow,
            undated.clone(),
            finished,
        ];

        let today = "2026-12-15";
        let today_ids: Vec<i64> = filter_todos(&todos, &View::Today, "", today)
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(today_ids, vec![1, 2]);

        let upcoming_ids: Vec<i64> = filter_todos(&todos, &View::Upcoming, "", today)
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(upcoming_ids, vec![3]);

        let all_ids: Vec<i64> = filter_todos(&todos, &View::All, "", today)
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(all_ids, vec![1, 2, 3, 4]);

        let completed_ids: Vec<i64> = filter_todos(&todos, &View::Completed, "", today)
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(completed_ids, vec![5]);

        let list_ids: Vec<i64> = filter_todos(&todos, &View::List(2), "", today)
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(list_ids, vec![3, 4]);
    }

    #[test]
    fn risk_threshold_counts_in_today_and_upcoming_views() {
        let mut risk_today = todo(
            1,
            "风险今天",
            Priority::Medium,
            Some("2026-12-20"),
            INBOX_LIST_ID,
        );
        risk_today.risk_date = Some("2026-12-15".to_string());
        let mut risk_upcoming = todo(
            2,
            "风险明天",
            Priority::Medium,
            Some("2026-12-20"),
            INBOX_LIST_ID,
        );
        risk_upcoming.risk_date = Some("2026-12-16T09:00".to_string());
        let mut risk_only_today = todo(3, "只有风险今天", Priority::Medium, None, INBOX_LIST_ID);
        risk_only_today.risk_date = Some("2026-12-15T23:30".to_string());
        let mut risk_only_upcoming = todo(4, "只有风险明天", Priority::Medium, None, 2);
        risk_only_upcoming.risk_date = Some("2026-12-16T00:01".to_string());
        let mut risk_past = todo(
            5,
            "风险已过",
            Priority::High,
            Some("2026-12-25"),
            INBOX_LIST_ID,
        );
        risk_past.risk_date = Some("2026-12-14".to_string());
        let mut done = todo(
            6,
            "已完成",
            Priority::Medium,
            Some("2026-12-20"),
            INBOX_LIST_ID,
        );
        done.risk_date = Some("2026-12-14".to_string());
        done.completed = true;
        done.completed_at = Some(100);
        let todos = vec![
            risk_today,
            risk_upcoming,
            risk_only_today,
            risk_only_upcoming,
            risk_past,
            done,
        ];
        let today = "2026-12-15";

        let today_ids: Vec<i64> = filter_todos(&todos, &View::Today, "", today)
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(today_ids, vec![5, 1, 3]);

        let upcoming_ids: Vec<i64> = filter_todos(&todos, &View::Upcoming, "", today)
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(upcoming_ids, vec![4, 2]);

        let counts = view_counts(&todos, today);
        assert_eq!(counts.today, 3);
        assert_eq!(counts.upcoming, 2);
        assert_eq!(counts.completed, 1);
    }

    #[test]
    fn day_based_views_ignore_the_time_of_day() {
        let due_today_at_night = todo(
            1,
            "今晚",
            Priority::Medium,
            Some("2026-12-15T22:30"),
            INBOX_LIST_ID,
        );
        let due_tomorrow_morning = todo(
            2,
            "明早",
            Priority::Medium,
            Some("2026-12-16T08:00"),
            INBOX_LIST_ID,
        );
        let todos = vec![due_today_at_night, due_tomorrow_morning];
        let today = "2026-12-15";

        let today_ids: Vec<i64> = filter_todos(&todos, &View::Today, "", today)
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(today_ids, vec![1]);
        let upcoming_ids: Vec<i64> = filter_todos(&todos, &View::Upcoming, "", today)
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(upcoming_ids, vec![2]);
        assert_eq!(view_counts(&todos, today).today, 1);
        assert_eq!(view_counts(&todos, today).upcoming, 1);
    }

    #[test]
    fn search_matches_title_and_notes_case_insensitively() {
        let mut a = todo(
            1,
            "Write Release Notes",
            Priority::Medium,
            None,
            INBOX_LIST_ID,
        );
        a.notes = "Include the SQLite migration".to_string();
        let b = todo(2, "买菜", Priority::Low, None, INBOX_LIST_ID);

        let by_title = filter_todos(&[a.clone(), b.clone()], &View::All, "release", "2026-12-15");
        assert_eq!(by_title.len(), 1);
        assert_eq!(by_title[0].id, 1);

        let by_notes = filter_todos(&[a.clone(), b.clone()], &View::All, "sqlite", "2026-12-15");
        assert_eq!(by_notes.len(), 1);
        assert_eq!(by_notes[0].id, 1);

        let none = filter_todos(&[a, b.clone()], &View::All, "不存在", "2026-12-15");
        assert!(none.is_empty());

        let empty = filter_todos(&[b], &View::All, "  ", "2026-12-15");
        assert_eq!(empty.len(), 1);
    }

    #[test]
    fn sorts_by_due_date_priority_and_completion() {
        let mut later = todo(
            1,
            "later",
            Priority::High,
            Some("2026-12-20"),
            INBOX_LIST_ID,
        );
        later.created_at = 10;
        let mut no_due = todo(2, "no due", Priority::High, None, INBOX_LIST_ID);
        no_due.created_at = 20;
        let mut high_today = todo(
            3,
            "high today",
            Priority::High,
            Some("2026-12-15"),
            INBOX_LIST_ID,
        );
        high_today.created_at = 5;
        let mut low_today = todo(
            4,
            "low today",
            Priority::Low,
            Some("2026-12-15"),
            INBOX_LIST_ID,
        );
        low_today.created_at = 30;
        let mut done_old = todo(
            5,
            "done old",
            Priority::Low,
            Some("2026-12-01"),
            INBOX_LIST_ID,
        );
        done_old.completed = true;
        done_old.completed_at = Some(100);
        let mut done_new = todo(
            6,
            "done new",
            Priority::Low,
            Some("2026-12-01"),
            INBOX_LIST_ID,
        );
        done_new.completed = true;
        done_new.completed_at = Some(200);

        let mut todos = vec![no_due, done_old, low_today, later, done_new, high_today];
        sort_todos(&mut todos);
        let ids: Vec<i64> = todos.iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![3, 4, 1, 2, 6, 5]);
    }

    #[test]
    fn risk_dates_mark_only_unfinished_overdue_tasks() {
        let mut risky = todo(1, "有风险", Priority::Medium, None, INBOX_LIST_ID);
        risky.risk_date = Some("2026-12-14".to_string());
        let mut safe = todo(2, "未到期", Priority::Medium, None, INBOX_LIST_ID);
        safe.risk_date = Some("2026-12-15".to_string());
        let mut done = todo(3, "已完成", Priority::Medium, None, INBOX_LIST_ID);
        done.risk_date = Some("2026-12-01".to_string());
        done.completed = true;
        let plain = todo(4, "无阈值", Priority::Medium, None, INBOX_LIST_ID);

        assert!(is_at_risk(&risky, "2026-12-15"));
        assert!(!is_at_risk(&safe, "2026-12-15"));
        assert!(!is_at_risk(&done, "2026-12-15"));
        assert!(!is_at_risk(&plain, "2026-12-15"));
    }

    #[test]
    fn counts_tasks_for_sidebar_badges() {
        let mut overdue_done = todo(
            1,
            "done",
            Priority::Medium,
            Some("2026-12-10"),
            INBOX_LIST_ID,
        );
        overdue_done.completed = true;
        let todos = vec![
            todo(
                2,
                "overdue",
                Priority::Medium,
                Some("2026-12-14"),
                INBOX_LIST_ID,
            ),
            todo(3, "today", Priority::High, Some("2026-12-15"), 2),
            todo(4, "upcoming", Priority::Low, Some("2026-12-18"), 2),
            todo(5, "someday", Priority::Medium, None, 2),
            overdue_done,
        ];

        let counts = view_counts(&todos, "2026-12-15");
        assert_eq!(
            counts,
            ViewCounts {
                all: 4,
                today: 2,
                upcoming: 1,
                completed: 1
            }
        );
        assert_eq!(list_open_count(&todos, 2), 3);
        assert_eq!(list_open_count(&todos, INBOX_LIST_ID), 1);
    }

    #[test]
    fn project_progress_averages_task_progress_and_counts_completed_as_100() {
        let mut a = todo(1, "a", Priority::Medium, None, 2);
        a.progress = 30;
        let mut b = todo(2, "b", Priority::Medium, None, 2);
        b.progress = 70;
        let mut c = todo(3, "c", Priority::Medium, None, 2);
        c.completed = true;
        c.progress = 0;
        let mut other = todo(4, "other", Priority::Medium, None, 3);
        other.progress = 100;

        // (30 + 70 + 100) / 3 = 66.67 -> 67; completed task counts as 100%.
        assert_eq!(project_progress(&[a.clone(), b.clone(), c.clone(), other.clone()], Some(2)), (67, 1, 3));
        // Overall: (30 + 70 + 100 + 100) / 4 = 75.
        assert_eq!(project_progress(&[a.clone(), b.clone(), c.clone(), other], None), (75, 1, 4));
        assert_eq!(project_progress(&[], Some(2)), (0, 0, 0));
        assert_eq!(task_progress_percent(&c), 100);
    }
}
