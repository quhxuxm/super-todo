use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use super_todo_core::{
    choose_flow_branch_engine, clean_ai_action, clean_color, clean_flow, clean_flow_trigger,
    clean_list_name, clean_list_notes, clean_todo_fields, complete_flow_step_engine,
    fail_flow_step_engine, normalize_datetime, sort_todos, start_flow_run_engine, t, t_args,
    validate_ai_run_target, validate_dependency_ids, would_create_cycle,
    AiRunSource, AiRunStatus, AiRunTarget, AiTrigger, AppSnapshot, CleanAiActionInput,
    CreateListInput, CreateTodoInput, FlowRepeat, FlowRunState, FlowRunStatus, FlowTrigger,
    GraphArrowDirection, Priority, ProgressMode,
    RestoreCompletionInput, RestoreTodoInput, SaveTaskAiActionsInput, StepAiAction, StepAiTrigger,
    TaskAiAction, TaskAiActionInput, TaskAiRun, TaskFlow, TaskFlowInput, TaskFlowRecord,
    TaskFlowRun, Todo, TodoDependency, TodoList, ToggleTodoResult, UpdateListInput,
    UpdateTodoInput, INBOX_LIST_ID,
};

const DEFAULT_LISTS: [(i64, &str, &str, i64); 3] = [
    (INBOX_LIST_ID, "project.default", "#E8663D", 0),
    (2, "project.work", "#5B7CFA", 1),
    (3, "project.life", "#3F9B72", 2),
];

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS lists (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL,
    notes      TEXT    NOT NULL DEFAULT '',
    color      TEXT    NOT NULL,
    position   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS todos (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    title        TEXT    NOT NULL,
    notes        TEXT    NOT NULL DEFAULT '',
    completed    INTEGER NOT NULL DEFAULT 0,
    priority     TEXT    NOT NULL DEFAULT 'medium',
    due_date     TEXT,
    risk_date    TEXT,
    external     INTEGER NOT NULL DEFAULT 0,
    list_id      INTEGER NOT NULL REFERENCES lists(id) ON DELETE RESTRICT,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    completed_at INTEGER
);

CREATE TABLE IF NOT EXISTS todo_dependencies (
    todo_id       INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
    depends_on_id INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
    created_at    INTEGER NOT NULL,
    PRIMARY KEY (todo_id, depends_on_id),
    CHECK (todo_id != depends_on_id)
);

CREATE INDEX IF NOT EXISTS idx_todos_list_id ON todos(list_id);
CREATE INDEX IF NOT EXISTS idx_todos_completed ON todos(completed);
CREATE INDEX IF NOT EXISTS idx_todo_dependencies_depends_on
    ON todo_dependencies(depends_on_id);
CREATE TABLE IF NOT EXISTS sync_revision (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    modified_at INTEGER NOT NULL CHECK (modified_at >= 0)
);

CREATE TABLE IF NOT EXISTS app_settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS task_flows (
    todo_id          INTEGER PRIMARY KEY REFERENCES todos(id) ON DELETE CASCADE,
    mode             TEXT    NOT NULL DEFAULT 'manual' CHECK (mode IN ('manual', 'steps')),
    manual_progress  INTEGER NOT NULL DEFAULT 0 CHECK (manual_progress BETWEEN 0 AND 100),
    flow_json        TEXT    NOT NULL DEFAULT '{}',
    trigger_json     TEXT    NOT NULL DEFAULT '{}',
    updated_at       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS task_flow_runs (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    todo_id       INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
    source        TEXT    NOT NULL DEFAULT 'trigger' CHECK (source IN ('trigger', 'manual')),
    scheduled_for TEXT,
    status        TEXT    NOT NULL DEFAULT 'pending'
                  CHECK (status IN ('pending', 'running', 'waiting', 'waiting_decision',
                                    'completed', 'failed', 'cancelled', 'skipped')),
    flow_snapshot TEXT    NOT NULL DEFAULT '{}',
    state_json    TEXT    NOT NULL DEFAULT '{}',
    created_at    INTEGER NOT NULL,
    started_at    INTEGER,
    finished_at   INTEGER
);

CREATE INDEX IF NOT EXISTS idx_task_flow_runs_todo ON task_flow_runs(todo_id);
CREATE INDEX IF NOT EXISTS idx_task_flow_runs_status ON task_flow_runs(status);
CREATE UNIQUE INDEX IF NOT EXISTS idx_task_flow_runs_slot_unique
    ON task_flow_runs(todo_id, scheduled_for)
    WHERE source = 'trigger' AND scheduled_for IS NOT NULL;

CREATE TABLE IF NOT EXISTS task_ai_actions (
    todo_id          INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
    trigger_kind     TEXT    NOT NULL CHECK (trigger_kind IN ('risk', 'due')),
    enabled          INTEGER NOT NULL DEFAULT 0,
    prompt           TEXT    NOT NULL DEFAULT '',
    updated_at       INTEGER NOT NULL,
    PRIMARY KEY (todo_id, trigger_kind)
);

CREATE TABLE IF NOT EXISTS task_ai_runs (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    todo_id          INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
    target_kind      TEXT    NOT NULL DEFAULT 'task' CHECK (target_kind IN ('task', 'step')),
    flow_run_id      INTEGER,
    step_id          TEXT,
    step_description TEXT,
    trigger_kind     TEXT    NOT NULL
                     CHECK (trigger_kind IN ('risk', 'due', 'repeat', 'step',
                                             'enter', 'complete', 'fail', 'manual')),
    source           TEXT    NOT NULL DEFAULT 'trigger' CHECK (source IN ('trigger', 'manual')),
    scheduled_for    TEXT,
    status           TEXT    NOT NULL DEFAULT 'pending'
                     CHECK (status IN ('pending', 'running', 'succeeded', 'failed', 'cancelled')),
    prompt           TEXT    NOT NULL DEFAULT '',
    result           TEXT    NOT NULL DEFAULT '',
    error            TEXT    NOT NULL DEFAULT '',
    agent            TEXT    NOT NULL DEFAULT '',
    created_at       INTEGER NOT NULL,
    started_at       INTEGER,
    finished_at      INTEGER
);

CREATE INDEX IF NOT EXISTS idx_task_ai_runs_todo ON task_ai_runs(todo_id);
CREATE INDEX IF NOT EXISTS idx_task_ai_runs_status ON task_ai_runs(status);
CREATE UNIQUE INDEX IF NOT EXISTS idx_task_ai_runs_trigger_unique
    ON task_ai_runs(todo_id, trigger_kind, scheduled_for)
    WHERE source = 'trigger' AND scheduled_for IS NOT NULL;
"#;

const SCHEMA_VERSION: i64 = 12;

const TODO_COLUMNS: &str =
    "id, title, notes, completed, priority, due_date, list_id, created_at, updated_at, completed_at, risk_date, external";

pub enum SyncDecision {
    Upload,
    Pull(AppSnapshot),
    Unchanged,
}

/// SQLite-backed store. A single connection lives behind a mutex in Tauri
/// state; every operation is quick and local.
pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(db_error)?;
        Self::from_connection(conn)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(db_error)?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> Result<Self, String> {
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;",
        )
        .map_err(db_error)?;
        let mut db = Self { conn };
        db.migrate()?;
        db.seed_defaults()?;
        db.initialize_revision()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<(), String> {
        let previous_version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(db_error)?;
        if previous_version > SCHEMA_VERSION {
            return Err(t("db.database.too_new").to_string());
        }
        self.conn.execute_batch(SCHEMA).map_err(db_error)?;
        self.ensure_column("lists", "notes", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("todos", "risk_date", "TEXT")?;
        self.ensure_column("todos", "external", "INTEGER NOT NULL DEFAULT 0")?;
        if previous_version < 3 {
            // Existing tasks adopt their due date as the default risk threshold.
            self.conn
                .execute(
                    "UPDATE todos SET risk_date = due_date
                     WHERE risk_date IS NULL AND due_date IS NOT NULL",
                    [],
                )
                .map_err(db_error)?;
        }
        if previous_version < 5 {
            // Dates now carry minute precision. Legacy calendar-only values
            // keep their day and adopt midnight, so the upgrade neither loses
            // the day nor fires a burst of retroactive notifications.
            self.conn
                .execute_batch(
                    "UPDATE todos SET due_date = due_date || 'T00:00'
                     WHERE length(due_date) = 10;
                     UPDATE todos SET risk_date = risk_date || 'T00:00'
                     WHERE length(risk_date) = 10;",
                )
                .map_err(db_error)?;
        }
        // The inbox list is now presented as the default project. Rename only
        // the untouched legacy name so custom renames are preserved.
        self.conn
            .execute(
                "UPDATE lists SET name = '默认项目' WHERE id = ?1 AND name = '收集箱'",
                [INBOX_LIST_ID],
            )
            .map_err(db_error)?;
        if previous_version > 0 && previous_version < 10 {
            self.rebuild_ai_tables_for_repeat()?;
        }
        if previous_version > 0 && previous_version < 11 {
            self.rebuild_ai_tables_for_step()?;
        }
        self.ensure_column("task_flows", "trigger_json", "TEXT NOT NULL DEFAULT '{}'")?;
        if previous_version > 0 && previous_version < 12 {
            self.migrate_to_v12()?;
        }
        if previous_version < SCHEMA_VERSION {
            self.conn
                .pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(db_error)?;
        }
        Ok(())
    }

    /// Upgrades the v11 AI and flow tables to the flow-run design. Legacy
    /// repeating task actions become a flow trigger plus one AI step, and old
    /// task-level AI runs are preserved as task runs.
    fn migrate_to_v12(&self) -> Result<(), String> {
        // Read legacy repeat configurations before rebuilding the tables.
        let mut legacy_actions: Vec<(i64, i64, String, Option<String>, Option<String>, Option<i64>)> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT todo_id, enabled, prompt, repeat_start, repeat_end, interval_minutes
                     FROM task_ai_actions WHERE trigger_kind = 'repeat' ORDER BY todo_id ASC",
                )
                .map_err(db_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<i64>>(5)?,
                    ))
                })
                .map_err(db_error)?;
            for row in rows {
                legacy_actions.push(row.map_err(db_error)?);
            }
        }

        for (todo_id, enabled, prompt, repeat_start, repeat_end, interval_minutes) in legacy_actions {
            let title: Option<String> = self
                .conn
                .query_row("SELECT title FROM todos WHERE id = ?1", [todo_id], |row| row.get(0))
                .optional()
                .map_err(db_error)?;
            let title = title.unwrap_or_else(|| "AI action".to_string());
            let existing: Option<(String, i64, String, String)> = self
                .conn
                .query_row(
                    "SELECT mode, manual_progress, flow_json, trigger_json
                     FROM task_flows WHERE todo_id = ?1",
                    [todo_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()
                .map_err(db_error)?;
            let (mode, manual_progress, mut flow, now_mode) = match existing {
                Some((mode, manual_progress, json, _)) => (
                    mode,
                    manual_progress,
                    serde_json::from_str::<TaskFlow>(&json).unwrap_or_default(),
                    false,
                ),
                None => ("steps".to_string(), 0, TaskFlow::default(), true),
            };
            let prompt = prompt.trim().chars().take(super_todo_core::STEP_AI_PROMPT_MAX_CHARS).collect::<String>();
            let ai = StepAiAction {
                enabled: enabled != 0 && !prompt.is_empty(),
                trigger: StepAiTrigger::Enter,
                prompt: prompt.clone(),
                auto_complete: true,
            };
            if flow.nodes.is_empty() {
                let description: String = title.chars().take(super_todo_core::FLOW_DESCRIPTION_MAX_CHARS).collect();
                flow = super_todo_core::starter_flow(&description, "s1");
                if let Some(node) = flow.nodes.iter_mut().find(|node| node.id == "s1") {
                    node.ai = Some(ai);
                }
            } else {
                insert_legacy_repeat_step(&mut flow, &title, ai);
            }
            let raw_start = repeat_start
                .filter(|value| super_todo_core::normalize_datetime_value(value).is_some());
            let raw_end = repeat_end
                .filter(|value| super_todo_core::normalize_datetime_value(value).is_some());
            let interval = interval_minutes
                .map(|value| value as u32)
                .filter(|value| {
                    (super_todo_core::FLOW_TRIGGER_INTERVAL_MIN_MINUTES
                        ..=super_todo_core::FLOW_TRIGGER_INTERVAL_MAX_MINUTES)
                        .contains(value)
                });
            let raw_trigger = FlowTrigger {
                enabled: enabled != 0,
                start_at: raw_start,
                repeat: interval.map(|interval_minutes| FlowRepeat {
                    interval_minutes,
                    end_at: raw_end.clone(),
                }),
            };
            let trigger = clean_flow_trigger(&raw_trigger).unwrap_or(raw_trigger);
            let flow_json = serde_json::to_string(&flow)
                .map_err(|e| t_args("db.error", &[e.to_string()]))?;
            let trigger_json = serde_json::to_string(&trigger)
                .map_err(|e| t_args("db.error", &[e.to_string()]))?;
            let now = now_ms();
            let updated_at: Option<i64> = if now_mode {
                None
            } else {
                self.conn
                    .query_row(
                        "SELECT updated_at FROM task_flows WHERE todo_id = ?1",
                        [todo_id],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(db_error)?
            };
            self.conn
                .execute(
                    "INSERT INTO task_flows
                        (todo_id, mode, manual_progress, flow_json, trigger_json, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(todo_id) DO UPDATE SET
                        flow_json = excluded.flow_json,
                        trigger_json = excluded.trigger_json,
                        updated_at = excluded.updated_at",
                    params![
                        todo_id,
                        mode,
                        manual_progress,
                        flow_json,
                        trigger_json,
                        updated_at.unwrap_or(now)
                    ],
                )
                .map_err(db_error)?;
        }

        self.conn
            .execute_batch(
                "BEGIN IMMEDIATE;
                 DROP TABLE IF EXISTS task_ai_actions_new;
                 CREATE TABLE task_ai_actions_new (
                     todo_id       INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
                     trigger_kind  TEXT    NOT NULL CHECK (trigger_kind IN ('risk', 'due')),
                     enabled       INTEGER NOT NULL DEFAULT 0,
                     prompt        TEXT    NOT NULL DEFAULT '',
                     updated_at    INTEGER NOT NULL,
                     PRIMARY KEY (todo_id, trigger_kind)
                 );
                 INSERT INTO task_ai_actions_new (todo_id, trigger_kind, enabled, prompt, updated_at)
                 SELECT todo_id, trigger_kind, enabled, prompt, updated_at
                 FROM task_ai_actions WHERE trigger_kind IN ('risk', 'due');
                 DROP TABLE task_ai_actions;
                 ALTER TABLE task_ai_actions_new RENAME TO task_ai_actions;

                 DROP TABLE IF EXISTS task_ai_runs_new;
                 CREATE TABLE task_ai_runs_new (
                     id               INTEGER PRIMARY KEY AUTOINCREMENT,
                     todo_id          INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
                     target_kind      TEXT    NOT NULL DEFAULT 'task'
                                      CHECK (target_kind IN ('task', 'step')),
                     flow_run_id      INTEGER,
                     step_id          TEXT,
                     step_description TEXT,
                     trigger_kind     TEXT    NOT NULL
                                      CHECK (trigger_kind IN ('risk', 'due', 'repeat', 'step',
                                                              'enter', 'complete', 'fail', 'manual')),
                     source           TEXT    NOT NULL DEFAULT 'trigger'
                                      CHECK (source IN ('trigger', 'manual')),
                     scheduled_for    TEXT,
                     status           TEXT    NOT NULL DEFAULT 'pending'
                                      CHECK (status IN ('pending', 'running', 'succeeded', 'failed', 'cancelled')),
                     prompt           TEXT    NOT NULL DEFAULT '',
                     result           TEXT    NOT NULL DEFAULT '',
                     error            TEXT    NOT NULL DEFAULT '',
                     agent            TEXT    NOT NULL DEFAULT '',
                     created_at       INTEGER NOT NULL,
                     started_at       INTEGER,
                     finished_at      INTEGER
                 );
                 INSERT INTO task_ai_runs_new
                     (id, todo_id, target_kind, flow_run_id, step_id, step_description,
                      trigger_kind, source, scheduled_for, status, prompt, result, error,
                      agent, created_at, started_at, finished_at)
                 SELECT id, todo_id,
                        CASE WHEN trigger_kind = 'step' THEN 'step' ELSE 'task' END,
                        NULL, NULL, NULL,
                        CASE WHEN trigger_kind = 'step' THEN 'manual' ELSE trigger_kind END,
                        source, scheduled_for, status, prompt, result, error, agent,
                        created_at, started_at, finished_at
                 FROM task_ai_runs;
                 DROP TABLE task_ai_runs;
                 ALTER TABLE task_ai_runs_new RENAME TO task_ai_runs;
                 CREATE INDEX IF NOT EXISTS idx_task_ai_runs_todo ON task_ai_runs(todo_id);
                 CREATE INDEX IF NOT EXISTS idx_task_ai_runs_status ON task_ai_runs(status);
                 CREATE UNIQUE INDEX IF NOT EXISTS idx_task_ai_runs_trigger_unique
                     ON task_ai_runs(todo_id, trigger_kind, scheduled_for)
                     WHERE source = 'trigger' AND scheduled_for IS NOT NULL;
                 COMMIT;",
            )
            .map_err(db_error)
    }

    fn rebuild_ai_tables_for_repeat(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "BEGIN IMMEDIATE;
                 DROP TABLE IF EXISTS task_ai_actions_new;
                 CREATE TABLE task_ai_actions_new (
                     todo_id          INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
                     trigger_kind     TEXT    NOT NULL CHECK (trigger_kind IN ('risk', 'due', 'repeat', 'step')),
                     enabled          INTEGER NOT NULL DEFAULT 0,
                     prompt           TEXT    NOT NULL DEFAULT '',
                     repeat_start     TEXT,
                     repeat_end       TEXT,
                     interval_minutes INTEGER CHECK (interval_minutes IS NULL OR (interval_minutes BETWEEN 1 AND 10080)),
                     updated_at       INTEGER NOT NULL,
                     PRIMARY KEY (todo_id, trigger_kind)
                 );
                 INSERT INTO task_ai_actions_new
                     (todo_id, trigger_kind, enabled, prompt, repeat_start, repeat_end, interval_minutes, updated_at)
                 SELECT todo_id, trigger_kind, enabled, prompt, NULL, NULL, NULL, updated_at
                 FROM task_ai_actions;
                 DROP TABLE task_ai_actions;
                 ALTER TABLE task_ai_actions_new RENAME TO task_ai_actions;

                 DROP TABLE IF EXISTS task_ai_runs_new;
                 CREATE TABLE task_ai_runs_new (
                     id            INTEGER PRIMARY KEY AUTOINCREMENT,
                     todo_id       INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
                     trigger_kind  TEXT    NOT NULL CHECK (trigger_kind IN ('risk', 'due', 'repeat', 'step')),
                     source        TEXT    NOT NULL DEFAULT 'trigger' CHECK (source IN ('trigger', 'manual')),
                     scheduled_for TEXT,
                     status        TEXT    NOT NULL DEFAULT 'pending'
                                   CHECK (status IN ('pending', 'running', 'succeeded', 'failed', 'cancelled')),
                     prompt        TEXT    NOT NULL DEFAULT '',
                     result        TEXT    NOT NULL DEFAULT '',
                     error         TEXT    NOT NULL DEFAULT '',
                     agent         TEXT    NOT NULL DEFAULT '',
                     created_at    INTEGER NOT NULL,
                     started_at    INTEGER,
                     finished_at   INTEGER
                 );
                 INSERT INTO task_ai_runs_new
                     (id, todo_id, trigger_kind, source, scheduled_for, status, prompt,
                      result, error, agent, created_at, started_at, finished_at)
                 SELECT id, todo_id, trigger_kind, source, scheduled_for, status, prompt,
                        result, error, agent, created_at, started_at, finished_at
                 FROM task_ai_runs;
                 DROP TABLE task_ai_runs;
                 ALTER TABLE task_ai_runs_new RENAME TO task_ai_runs;
                 CREATE INDEX IF NOT EXISTS idx_task_ai_runs_todo ON task_ai_runs(todo_id);
                 CREATE INDEX IF NOT EXISTS idx_task_ai_runs_status ON task_ai_runs(status);
                 CREATE UNIQUE INDEX IF NOT EXISTS idx_task_ai_runs_trigger_unique
                     ON task_ai_runs(todo_id, trigger_kind, scheduled_for)
                     WHERE source = 'trigger' AND scheduled_for IS NOT NULL;
                 COMMIT;",
            )
            .map_err(db_error)
    }

    /// Allows the `step` trigger in `task_ai_actions` / `task_ai_runs` so step
    /// AI actions can reuse the existing AI runner and result history.
    fn rebuild_ai_tables_for_step(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "BEGIN IMMEDIATE;
                 DROP TABLE IF EXISTS task_ai_actions_new;
                 CREATE TABLE task_ai_actions_new (
                     todo_id          INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
                     trigger_kind     TEXT    NOT NULL CHECK (trigger_kind IN ('risk', 'due', 'repeat', 'step')),
                     enabled          INTEGER NOT NULL DEFAULT 0,
                     prompt           TEXT    NOT NULL DEFAULT '',
                     repeat_start     TEXT,
                     repeat_end       TEXT,
                     interval_minutes INTEGER CHECK (interval_minutes IS NULL OR (interval_minutes BETWEEN 1 AND 10080)),
                     updated_at       INTEGER NOT NULL,
                     PRIMARY KEY (todo_id, trigger_kind)
                 );
                 INSERT INTO task_ai_actions_new
                     (todo_id, trigger_kind, enabled, prompt, repeat_start, repeat_end, interval_minutes, updated_at)
                 SELECT todo_id, trigger_kind, enabled, prompt, repeat_start, repeat_end, interval_minutes, updated_at
                 FROM task_ai_actions;
                 DROP TABLE task_ai_actions;
                 ALTER TABLE task_ai_actions_new RENAME TO task_ai_actions;

                 DROP TABLE IF EXISTS task_ai_runs_new;
                 CREATE TABLE task_ai_runs_new (
                     id            INTEGER PRIMARY KEY AUTOINCREMENT,
                     todo_id       INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
                     trigger_kind  TEXT    NOT NULL CHECK (trigger_kind IN ('risk', 'due', 'repeat', 'step')),
                     source        TEXT    NOT NULL DEFAULT 'trigger' CHECK (source IN ('trigger', 'manual')),
                     scheduled_for TEXT,
                     status        TEXT    NOT NULL DEFAULT 'pending'
                                   CHECK (status IN ('pending', 'running', 'succeeded', 'failed', 'cancelled')),
                     prompt        TEXT    NOT NULL DEFAULT '',
                     result        TEXT    NOT NULL DEFAULT '',
                     error         TEXT    NOT NULL DEFAULT '',
                     agent         TEXT    NOT NULL DEFAULT '',
                     created_at    INTEGER NOT NULL,
                     started_at    INTEGER,
                     finished_at   INTEGER
                 );
                 INSERT INTO task_ai_runs_new
                     (id, todo_id, trigger_kind, source, scheduled_for, status, prompt,
                      result, error, agent, created_at, started_at, finished_at)
                 SELECT id, todo_id, trigger_kind, source, scheduled_for, status, prompt,
                        result, error, agent, created_at, started_at, finished_at
                 FROM task_ai_runs;
                 DROP TABLE task_ai_runs;
                 ALTER TABLE task_ai_runs_new RENAME TO task_ai_runs;
                 CREATE INDEX IF NOT EXISTS idx_task_ai_runs_todo ON task_ai_runs(todo_id);
                 CREATE INDEX IF NOT EXISTS idx_task_ai_runs_status ON task_ai_runs(status);
                 CREATE UNIQUE INDEX IF NOT EXISTS idx_task_ai_runs_trigger_unique
                     ON task_ai_runs(todo_id, trigger_kind, scheduled_for)
                     WHERE source = 'trigger' AND scheduled_for IS NOT NULL;
                 COMMIT;",
            )
            .map_err(db_error)
    }

    fn ensure_column(&self, table: &str, column: &str, definition: &str) -> Result<(), String> {
        let mut stmt = self
            .conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .map_err(db_error)?;
        let names = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(db_error)?;
        let exists = names
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_error)?
            .iter()
            .any(|name| name == column);
        if !exists {
            self.conn
                .execute(
                    &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
                    [],
                )
                .map_err(db_error)?;
        }
        Ok(())
    }

    fn seed_defaults(&mut self) -> Result<(), String> {
        let list_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM lists", [], |row| row.get(0))
            .map_err(db_error)?;
        if list_count > 0 {
            return Ok(());
        }

        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        for (id, name_key, color, position) in DEFAULT_LISTS {
            let name = t(name_key);
            tx.execute(
                "INSERT INTO lists (id, name, notes, color, position, created_at) VALUES (?1, ?2, '', ?3, ?4, ?5)",
                params![id, name, color, position, now],
            )
            .map_err(db_error)?;
        }
        tx.commit().map_err(db_error)
    }

    pub fn snapshot(&self) -> Result<AppSnapshot, String> {
        let lists = {
            let mut stmt = self
                .conn
                .prepare("SELECT id, name, notes, color, position, created_at FROM lists ORDER BY position ASC, id ASC")
                .map_err(db_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok(TodoList {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        notes: row.get(2)?,
                        color: row.get(3)?,
                        position: row.get(4)?,
                        created_at: row.get(5)?,
                    })
                })
                .map_err(db_error)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(db_error)?
        };

        let mut todos = {
            let sql = format!("SELECT {TODO_COLUMNS} FROM todos");
            let mut stmt = self.conn.prepare(&sql).map_err(db_error)?;
            let rows = stmt.query_map([], row_to_todo).map_err(db_error)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(db_error)?
        };
        sort_todos(&mut todos);

        let dependencies = self.load_dependencies()?;
        let ai_actions = self.load_ai_actions()?;
        let ai_runs = self.load_ai_runs()?;
        let flows = self.load_flows()?;
        let flow_runs = self.load_flow_runs()?;
        let arrow_direction = self
            .setting("arrowDirection")?
            .as_deref()
            .and_then(GraphArrowDirection::from_str)
            .unwrap_or_default();

        Ok(AppSnapshot {
            lists,
            todos,
            dependencies,
            arrow_direction,
            graph_state: self.setting("graphState")?.unwrap_or_default(),
            ai_actions,
            ai_runs,
            flows,
            flow_runs,
        })
    }

    // ----------------------------------------------------------- AI actions

    pub fn save_task_ai_actions(
        &mut self,
        input: SaveTaskAiActionsInput,
    ) -> Result<AppSnapshot, String> {
        self.ensure_task_exists(input.todo_id)?;
        let risk = clean_ai_action(AiTrigger::Risk, &input.risk)?;
        let due = clean_ai_action(AiTrigger::Due, &input.due)?;
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let mut changed = false;
        changed |= upsert_ai_action_tx(&tx, input.todo_id, AiTrigger::Risk, &risk, now)?;
        changed |= upsert_ai_action_tx(&tx, input.todo_id, AiTrigger::Due, &due, now)?;
        if !risk.enabled {
            changed |= cancel_pending_ai_runs_tx(&tx, input.todo_id, Some(AiTrigger::Risk), now)?;
        }
        if !due.enabled {
            changed |= cancel_pending_ai_runs_tx(&tx, input.todo_id, Some(AiTrigger::Due), now)?;
        }
        Self::commit_change(tx, changed)?;
        self.snapshot()
    }

    pub fn save_task_ai_action(
        &mut self,
        todo_id: i64,
        trigger: AiTrigger,
        input: TaskAiActionInput,
    ) -> Result<AppSnapshot, String> {
        self.ensure_task_exists(todo_id)?;
        let clean = clean_ai_action(trigger, &input)?;
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let mut changed = upsert_ai_action_tx(&tx, todo_id, trigger, &clean, now)?;
        if !clean.enabled {
            changed |= cancel_pending_ai_runs_tx(&tx, todo_id, Some(trigger), now)?;
        }
        Self::commit_change(tx, changed)?;
        self.snapshot()
    }

    pub fn clear_task_ai_action(
        &mut self,
        todo_id: i64,
        trigger: AiTrigger,
    ) -> Result<AppSnapshot, String> {
        self.ensure_task_exists(todo_id)?;
        if !trigger.is_task_trigger() {
            return Err(t("error.ai.invalid_trigger").to_string());
        }
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let deleted = tx
            .execute(
                "DELETE FROM task_ai_actions WHERE todo_id = ?1 AND trigger_kind = ?2",
                params![todo_id, trigger.as_str()],
            )
            .map_err(db_error)?;
        let cancelled = cancel_pending_ai_runs_tx(&tx, todo_id, Some(trigger), now)?;
        Self::commit_change(tx, deleted > 0 || cancelled)?;
        self.snapshot()
    }

    /// Creates a new pending task-level AI run. Trigger runs are deduplicated
    /// by task, trigger and scheduled time; manual runs are always allowed.
    pub fn create_ai_run(
        &mut self,
        todo_id: i64,
        trigger: AiTrigger,
        source: AiRunSource,
        scheduled_for: Option<&str>,
        prompt: String,
    ) -> Result<Option<TaskAiRun>, String> {
        validate_ai_run_target(AiRunTarget::Task, trigger, None, None)?;
        let completed: Option<i64> = self
            .conn
            .query_row(
                "SELECT completed FROM todos WHERE id = ?1",
                [todo_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        let Some(completed) = completed else {
            return Err(t("db.task.missing").to_string());
        };
        if source == AiRunSource::Trigger {
            if completed != 0 {
                return Ok(None);
            }
            let enabled: Option<i64> = self
                .conn
                .query_row(
                    "SELECT enabled FROM task_ai_actions
                     WHERE todo_id = ?1 AND trigger_kind = ?2",
                    params![todo_id, trigger.as_str()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(db_error)?;
            if enabled.unwrap_or(0) == 0 {
                return Ok(None);
            }
        }
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return Err(t("error.ai.prompt_empty").to_string());
        }
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let inserted = tx
            .execute(
                "INSERT OR IGNORE INTO task_ai_runs
                    (todo_id, target_kind, flow_run_id, step_id, step_description,
                     trigger_kind, source, scheduled_for, status, prompt,
                     result, error, agent, created_at)
                 VALUES (?1, 'task', NULL, NULL, NULL, ?2, ?3, ?4, 'pending', ?5, '', '', '', ?6)",
                params![
                    todo_id,
                    trigger.as_str(),
                    source.as_str(),
                    scheduled_for,
                    prompt,
                    now
                ],
            )
            .map_err(db_error)?;
        if inserted == 0 {
            return Ok(None);
        }
        let run_id: i64 = tx
            .query_row("SELECT last_insert_rowid()", [], |row| row.get(0))
            .map_err(db_error)?;
        Self::commit_change(tx, true)?;
        Ok(Some(self.load_ai_run(run_id)?))
    }

    /// Atomically moves a pending run to running and returns its updated row.
    pub fn claim_ai_run(&mut self, run_id: i64, agent: &str) -> Result<TaskAiRun, String> {
        let current: Option<String> = self
            .conn
            .query_row(
                "SELECT status FROM task_ai_runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        let Some(current) = current else {
            return Err(t("error.ai.run_missing").to_string());
        };
        if current != "pending" {
            return Err(t("error.ai.run_not_pending").to_string());
        }
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let updated = tx
            .execute(
                "UPDATE task_ai_runs
                 SET status = 'running', agent = ?1, started_at = ?2
                 WHERE id = ?3 AND status = 'pending'",
                params![agent.trim(), now, run_id],
            )
            .map_err(db_error)?;
        if updated == 0 {
            return Err(t("error.ai.run_not_pending").to_string());
        }
        Self::commit_change(tx, true)?;
        self.load_ai_run(run_id)
    }

    /// Records the result or failure of a running AI action request. When a
    /// step run succeeds and the step opts into `autoComplete`, the owning flow
    /// run advances immediately.
    pub fn finish_ai_run(
        &mut self,
        run_id: i64,
        status: AiRunStatus,
        result: String,
        error: String,
        agent: Option<&str>,
    ) -> Result<TaskAiRun, String> {
        if !matches!(status, AiRunStatus::Succeeded | AiRunStatus::Failed) {
            return Err(t("error.ai.invalid_status").to_string());
        }
        if status == AiRunStatus::Succeeded && result.trim().is_empty() {
            return Err(t("error.ai.result_empty").to_string());
        }
        let current: Option<String> = self
            .conn
            .query_row(
                "SELECT status FROM task_ai_runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        let Some(current) = current else {
            return Err(t("error.ai.run_missing").to_string());
        };
        if current != "running" {
            return Err(t("error.ai.run_not_running").to_string());
        }
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let updated = tx
            .execute(
                "UPDATE task_ai_runs
                 SET status = ?1, result = ?2, error = ?3,
                     agent = CASE WHEN ?4 IS NULL OR ?4 = '' THEN agent ELSE ?4 END,
                     finished_at = ?5
                 WHERE id = ?6 AND status = 'running'",
                params![
                    status.as_str(),
                    result.trim(),
                    error.trim(),
                    agent.map(str::trim).unwrap_or(""),
                    now,
                    run_id
                ],
            )
            .map_err(db_error)?;
        if updated == 0 {
            return Err(t("error.ai.run_not_running").to_string());
        }
        Self::commit_change(tx, true)?;
        let run = self.load_ai_run(run_id)?;
        if status == AiRunStatus::Succeeded && run.target_kind == AiRunTarget::Step {
            if let (Some(flow_run_id), Some(step_id)) = (run.flow_run_id, run.step_id.as_deref()) {
                let _ = self.auto_complete_flow_step(flow_run_id, step_id);
            }
        }
        self.load_ai_run(run_id)
    }

    /// Cancels a pending request. Running requests finish through the executor.
    pub fn cancel_ai_run(&mut self, run_id: i64) -> Result<TaskAiRun, String> {
        let current: Option<String> = self
            .conn
            .query_row(
                "SELECT status FROM task_ai_runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        let Some(current) = current else {
            return Err(t("error.ai.run_missing").to_string());
        };
        if current != "pending" {
            return Err(t("error.ai.run_not_pending").to_string());
        }
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let updated = tx
            .execute(
                "UPDATE task_ai_runs
                 SET status = 'cancelled', finished_at = ?1
                 WHERE id = ?2 AND status = 'pending'",
                params![now, run_id],
            )
            .map_err(db_error)?;
        if updated == 0 {
            return Err(t("error.ai.run_not_pending").to_string());
        }
        Self::commit_change(tx, true)?;
        self.load_ai_run(run_id)
    }

    /// Replaces the whole persisted graph canvas state. The JSON is validated
    /// so a corrupt payload cannot be written back on the next edit.
    pub fn set_graph_state(&mut self, json: String) -> Result<AppSnapshot, String> {
        if json.len() > 2 * 1024 * 1024 {
            return Err(super_todo_core::t("db.graph_state.too_large").to_string());
        }
        serde_json::from_str::<super_todo_core::GraphState>(&json)
            .map_err(|error| super_todo_core::t_args("db.graph_state.invalid", &[error.to_string()]))?;
        let tx = self.conn.transaction().map_err(db_error)?;
        tx.execute(
            "INSERT INTO app_settings (key, value) VALUES ('graphState', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [json.as_str()],
        )
        .map_err(db_error)?;
        Self::commit_change(tx, true)?;
        self.snapshot()
    }

    /// Writes a consistent, standalone copy of the database (including any
    /// committed WAL contents) to `destination`. Used before uploading to GitHub.
    pub fn export_snapshot(&self, destination: &Path) -> Result<(), String> {
        if destination.exists() {
            std::fs::remove_file(destination)
                .map_err(|error| t_args("db.snapshot.cleanup_failed", &[error.to_string()]))?;
        }
        // `VACUUM INTO` takes a string literal, so quote the path for SQL and
        // normalize separators so the statement also works on Windows.
        let path = destination
            .to_string_lossy()
            .replace('\\', "/")
            .replace('\'', "''");
        self.conn
            .execute_batch(&format!("VACUUM INTO '{path}'"))
            .map_err(db_error)
    }

    fn initialize_revision(&self) -> Result<(), String> {
        if !self
            .conn
            .prepare("SELECT 1 FROM sync_revision WHERE id = 1")
            .map_err(db_error)?
            .exists([])
            .map_err(db_error)?
        {
            let snapshot = self.snapshot()?;
            let allocated_ids: bool = self
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_sequence
                               WHERE (name = 'todos' AND seq > 0)
                                  OR (name = 'lists' AND seq > 3))",
                    [],
                    |row| row.get(0),
                )
                .map_err(db_error)?;
            let default_lists: Vec<(i64, &str, &str, i64)> = DEFAULT_LISTS
                .iter()
                .map(|(id, name_key, color, position)| (*id, t(name_key), *color, *position))
                .collect();
            let pristine = !allocated_ids
                && snapshot.todos.is_empty()
                && snapshot
                    .lists
                    .iter()
                    .map(|list| {
                        (
                            list.id,
                            list.name.as_str(),
                            list.color.as_str(),
                            list.position,
                        )
                    })
                    .eq(default_lists);
            let modified_at = if pristine {
                0
            } else {
                self.conn
                    .query_row(
                        "SELECT MAX(
                         0,
                         COALESCE((SELECT MAX(MAX(created_at, updated_at)) FROM todos), 0),
                         COALESCE((SELECT MAX(created_at) FROM lists), 0),
                         COALESCE((SELECT MAX(created_at) FROM todo_dependencies), 0)
                     )",
                        [],
                        |row| row.get::<_, i64>(0),
                    )
                    .map_err(db_error)?
            };
            self.conn
                .execute(
                    "INSERT INTO sync_revision (id, modified_at) VALUES (1, ?1)",
                    [modified_at],
                )
                .map_err(db_error)?;
        }
        Ok(())
    }

    fn revision(&self) -> Result<i64, String> {
        self.conn
            .query_row(
                "SELECT modified_at FROM sync_revision WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .map_err(db_error)
    }

    fn commit_change(tx: Transaction<'_>, changed: bool) -> Result<(), String> {
        if changed {
            tx.execute(
                "UPDATE sync_revision SET modified_at = MAX(?1, modified_at + 1) WHERE id = 1",
                [now_ms()],
            )
            .map_err(db_error)?;
        }
        tx.commit().map_err(db_error)
    }

    /// Validates a remote backup in an isolated staging directory and returns
    /// the staged copy together with its snapshot, so the caller can decide
    /// whether to replace the live database.
    fn stage_backup(
        directory: &Path,
        bytes: &[u8],
    ) -> Result<(tempfile::TempDir, PathBuf, Self, AppSnapshot), String> {
        if !bytes.starts_with(b"SQLite format 3\0") {
            return Err(t("db.backup.not_sqlite").to_string());
        }
        let staging = tempfile::tempdir_in(directory)
            .map_err(|e| t_args("db.restore.mkdir_failed", &[e.to_string()]))?;
        let path = staging.path().join("backup.db");
        std::fs::write(&path, bytes)
            .map_err(|e| t_args("db.restore.write_failed", &[e.to_string()]))?;
        let conn = Connection::open(&path).map_err(db_error)?;
        conn.execute_batch("PRAGMA trusted_schema = OFF;")
            .map_err(db_error)?;
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(db_error)?;
        if version > SCHEMA_VERSION {
            return Err(t("db.backup.too_new").to_string());
        }
        let tables: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type = 'table' AND name IN ('lists', 'todos')",
            [],
            |row| row.get(0),
        ).map_err(db_error)?;
        let integrity: String = conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .map_err(db_error)?;
        let unsupported_objects: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type IN ('trigger', 'view'))",
                [],
                |row| row.get(0),
            )
            .map_err(db_error)?;
        if tables != 2 || integrity != "ok" || unsupported_objects {
            return Err(t("db.backup.damaged").to_string());
        }
        let source = Self::from_connection(conn)?;
        if source
            .conn
            .prepare("PRAGMA foreign_key_check")
            .map_err(db_error)?
            .exists([])
            .map_err(db_error)?
        {
            return Err(t("db.backup.invalid_dependencies").to_string());
        }
        let snapshot = source.snapshot()?;
        Ok((staging, path, source, snapshot))
    }

    /// Compare under the write mutex, using any local edits committed while
    /// the backup was downloading. SQLite's backup API replaces the local
    /// database atomically only after the remote copy passes validation.
    pub fn reconcile_backup(
        &mut self,
        directory: &Path,
        bytes: &[u8],
    ) -> Result<SyncDecision, String> {
        let (staging, path, source, snapshot) = Self::stage_backup(directory, bytes)?;
        let local_revision = self.revision()?;
        let remote_revision = source.revision()?;
        if local_revision > remote_revision {
            return Ok(SyncDecision::Upload);
        }
        if local_revision == remote_revision && self.snapshot()? == snapshot {
            return Ok(SyncDecision::Unchanged);
        }
        // For distinct snapshots with the same timestamp, GitHub wins the tie.
        self.conn
            .restore(
                rusqlite::MAIN_DB,
                &path,
                None::<fn(rusqlite::backup::Progress)>,
            )
            .map_err(db_error)?;
        drop(staging);
        Ok(SyncDecision::Pull(snapshot))
    }

    /// Replaces the local database with a validated remote backup without
    /// comparing revisions. Used when switching to a different GitHub target:
    /// its existing backup belongs to a separate dataset, so the local
    /// database must adopt it instead of trying to overwrite it.
    pub fn restore_backup(
        &mut self,
        directory: &Path,
        bytes: &[u8],
    ) -> Result<AppSnapshot, String> {
        let (staging, path, _source, snapshot) = Self::stage_backup(directory, bytes)?;
        self.conn
            .restore(
                rusqlite::MAIN_DB,
                &path,
                None::<fn(rusqlite::backup::Progress)>,
            )
            .map_err(db_error)?;
        drop(staging);
        Ok(snapshot)
    }

    // ----------------------------------------------------------------- todos

    pub fn create_todo(&mut self, input: CreateTodoInput) -> Result<AppSnapshot, String> {
        let clean = clean_todo_fields(
            &input.title,
            &input.notes,
            input.due_date.as_deref(),
            input.risk_date.as_deref(),
        )?;
        let list_id = self.resolve_list_id(input.list_id)?;

        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let changed = tx.execute(
                "INSERT INTO todos (title, notes, completed, priority, due_date, list_id, created_at, updated_at, completed_at, risk_date, external)
                 VALUES (?1, ?2, 0, ?3, ?4, ?5, ?6, ?6, NULL, ?7, ?8)",
                params![
                    clean.title,
                    clean.notes,
                    input.priority.as_str(),
                    clean.due_date,
                    list_id,
                    now,
                    clean.risk_date,
                    i64::from(input.external)
                ],
            )
            .map_err(db_error)?;
        Self::commit_change(tx, changed > 0)?;
        self.snapshot()
    }

    pub fn update_todo(&mut self, input: UpdateTodoInput) -> Result<AppSnapshot, String> {
        let clean = clean_todo_fields(
            &input.title,
            &input.notes,
            input.due_date.as_deref(),
            input.risk_date.as_deref(),
        )?;
        let list_id = self.resolve_list_id(input.list_id)?;

        let completed: Option<i64> = self
            .conn
            .query_row(
                "SELECT completed FROM todos WHERE id = ?1",
                [input.id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        let Some(completed) = completed else {
            return Err(t("db.task.missing").to_string());
        };
        let completed = completed != 0;

        // Validate any replacement prerequisites before touching the database.
        let replacement_dependencies = match input.depends_on_ids.as_deref() {
            Some(proposed) => {
                let existing = self.load_dependencies()?;
                let todo_ids = self.load_todo_ids()?;
                let validated = validate_dependency_ids(input.id, proposed, &existing, &todo_ids)?;
                if completed {
                    let incomplete = self.incomplete_titles(&validated)?;
                    if !incomplete.is_empty() {
                        return Err(t_args(
                            "db.completed_dep.unfinished",
                            &[incomplete.join(t("list.separator"))],
                        ));
                    }
                }
                Some(validated)
            }
            None => None,
        };

        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        tx.execute(
            "UPDATE todos
             SET title = ?1, notes = ?2, priority = ?3, due_date = ?4, risk_date = ?5,
                 list_id = ?6, updated_at = ?7, external = ?8
             WHERE id = ?9",
            params![
                clean.title,
                clean.notes,
                input.priority.as_str(),
                clean.due_date,
                clean.risk_date,
                list_id,
                now,
                i64::from(input.external),
                input.id
            ],
        )
        .map_err(db_error)?;

        if let Some(dependency_ids) = replacement_dependencies {
            tx.execute(
                "DELETE FROM todo_dependencies WHERE todo_id = ?1",
                [input.id],
            )
            .map_err(db_error)?;
            for depends_on_id in dependency_ids {
                tx.execute(
                    "INSERT INTO todo_dependencies (todo_id, depends_on_id, created_at)
                     VALUES (?1, ?2, ?3)",
                    params![input.id, depends_on_id, now],
                )
                .map_err(db_error)?;
            }
        }
        Self::commit_change(tx, true)?;
        self.snapshot()
    }

    pub fn toggle_todo(&mut self, id: i64) -> Result<ToggleTodoResult, String> {
        let completed: Option<i64> = self
            .conn
            .query_row("SELECT completed FROM todos WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(db_error)?;
        let Some(completed) = completed else {
            return Err(t("db.task.missing").to_string());
        };

        if completed == 0 {
            let blockers = self.query_titles(
                "SELECT t.title
                 FROM todo_dependencies d
                 JOIN todos t ON t.id = d.depends_on_id
                 WHERE d.todo_id = ?1 AND t.completed = 0
                 ORDER BY t.id",
                id,
            )?;
            if !blockers.is_empty() {
                return Err(t_args(
                    "db.toggle.blocked",
                    &[blockers.join(t("list.separator"))],
                ));
            }
        }

        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let reopened_dependents = if completed != 0 {
            let reopened = tx
                .execute(
                    "WITH RECURSIVE affected(id) AS (
                         SELECT ?2
                         UNION
                         SELECT d.todo_id FROM todo_dependencies d
                         JOIN affected a ON d.depends_on_id = a.id
                     )
                     UPDATE todos
                     SET completed = 0, completed_at = NULL, updated_at = ?1
                     WHERE completed != 0 AND id IN (SELECT id FROM affected)",
                    params![now, id],
                )
                .map_err(db_error)?;
            reopened.saturating_sub(1)
        } else {
            stop_flow_runs_for_task_tx(&tx, id, now)?;
            tx.execute(
                "UPDATE todos SET completed = 1, completed_at = ?1, updated_at = ?1 WHERE id = ?2",
                params![now, id],
            )
            .map_err(db_error)?;
            0
        };
        Self::commit_change(tx, true)?;
        Ok(ToggleTodoResult {
            snapshot: self.snapshot()?,
            reopened_dependents,
        })
    }

    /// Restores completion flags captured before a toggle, used by the undo
    /// action. Reopening cascades to dependents, so every affected task is
    /// restored together while preserving dependency invariants.
    pub fn restore_todo_completion(
        &mut self,
        input: RestoreCompletionInput,
    ) -> Result<AppSnapshot, String> {
        if input.states.is_empty() {
            return self.snapshot();
        }
        let mut target = self.load_completion_map()?;
        for state in &input.states {
            if target.contains_key(&state.id) {
                target.insert(state.id, state.completed);
            }
        }
        let dependencies = self.load_dependencies()?;
        let invalid_ids: Vec<i64> = dependencies
            .iter()
            .filter(|edge| {
                target.get(&edge.todo_id) == Some(&true)
                    && target.get(&edge.depends_on_id) == Some(&false)
            })
            .map(|edge| edge.todo_id)
            .collect();
        let mut unfinished_titles = Vec::new();
        for id in invalid_ids {
            let row: Option<(String, i64)> = self
                .conn
                .query_row(
                    "SELECT title, completed FROM todos WHERE id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(db_error)?;
            if let Some((title, _)) = row {
                unfinished_titles.push(title);
            }
        }
        if !unfinished_titles.is_empty() {
            unfinished_titles.sort();
            unfinished_titles.dedup();
            return Err(t_args(
                "db.completed_dep.unfinished",
                &[unfinished_titles.join(t("list.separator"))],
            ));
        }

        let completed_ids: Vec<i64> = input
            .states
            .iter()
            .filter(|state| state.completed)
            .map(|state| state.id)
            .collect();
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let mut changed = false;
        for state in input.states {
            let completed_at = if state.completed {
                Some(state.completed_at.unwrap_or(now))
            } else {
                None
            };
            let updated = tx
                .execute(
                    "UPDATE todos
                     SET completed = ?1, completed_at = ?2, updated_at = ?3
                     WHERE id = ?4",
                    params![i64::from(state.completed), completed_at, now, state.id],
                )
                .map_err(db_error)?;
            changed |= updated > 0;
        }
        for todo_id in completed_ids {
            changed |= stop_flow_runs_for_task_tx(&tx, todo_id, now)?;
        }
        Self::commit_change(tx, changed)?;
        self.snapshot()
    }

    pub fn delete_todo(&mut self, id: i64) -> Result<AppSnapshot, String> {
        let tx = self.conn.transaction().map_err(db_error)?;
        let changed = tx
            .execute("DELETE FROM todos WHERE id = ?1", [id])
            .map_err(db_error)?;
        Self::commit_change(tx, changed > 0)?;
        self.snapshot()
    }

    /// Re-inserts a previously deleted task, used by the undo action. The
    /// original id and timestamps are kept; if its list disappeared in the
    /// meantime the task falls back to the inbox. Dependency edges that were
    /// cascaded away with the delete are restored when they are still valid.
    pub fn restore_todo(&mut self, input: RestoreTodoInput) -> Result<AppSnapshot, String> {
        let RestoreTodoInput {
            todo,
            depends_on_ids,
            dependent_ids,
        } = input;
        let clean = clean_todo_fields(
            &todo.title,
            &todo.notes,
            todo.due_date.as_deref(),
            todo.risk_date.as_deref(),
        )?;

        let existing: Option<i64> = self
            .conn
            .query_row("SELECT id FROM todos WHERE id = ?1", [todo.id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(db_error)?;
        if existing.is_some() {
            return Err(t("db.undo.exists").to_string());
        }

        let list_id = if todo.list_id > 0 && self.list_exists(todo.list_id)? {
            todo.list_id
        } else {
            INBOX_LIST_ID
        };
        let now = now_ms();
        let completed_at = if todo.completed {
            Some(todo.completed_at.unwrap_or(now))
        } else {
            None
        };
        let created_at = if todo.created_at > 0 {
            todo.created_at
        } else {
            now
        };

        // Work out which of the original edges can safely come back, keeping a
        // working graph so each accepted edge is considered by the next check.
        let mut graph = self.load_dependencies()?;
        let completion = self.load_completion_map()?;
        let mut edges: Vec<TodoDependency> = Vec::new();

        let mut candidate_prerequisites = depends_on_ids;
        candidate_prerequisites.sort_unstable();
        candidate_prerequisites.dedup();
        for depends_on_id in candidate_prerequisites {
            if depends_on_id == todo.id || !completion.contains_key(&depends_on_id) {
                continue;
            }
            // A completed task may only rely on tasks that are already done.
            if todo.completed && !completion.get(&depends_on_id).copied().unwrap_or(false) {
                continue;
            }
            let candidate = TodoDependency {
                todo_id: todo.id,
                depends_on_id,
            };
            if would_create_cycle(todo.id, depends_on_id, &graph) {
                continue;
            }
            graph.push(candidate.clone());
            edges.push(candidate);
        }

        let mut candidate_dependents = dependent_ids;
        candidate_dependents.sort_unstable();
        candidate_dependents.dedup();
        for dependent_id in candidate_dependents {
            if dependent_id == todo.id || !completion.contains_key(&dependent_id) {
                continue;
            }
            let dependent_completed = completion.get(&dependent_id).copied().unwrap_or(false);
            // A completed dependent cannot rely on a task that is being reopened.
            if dependent_completed && !todo.completed {
                continue;
            }
            let candidate = TodoDependency {
                todo_id: dependent_id,
                depends_on_id: todo.id,
            };
            if would_create_cycle(dependent_id, todo.id, &graph) {
                continue;
            }
            graph.push(candidate.clone());
            edges.push(candidate);
        }

        let tx = self.conn.transaction().map_err(db_error)?;
        tx.execute(
            "INSERT INTO todos (id, title, notes, completed, priority, due_date, list_id, created_at, updated_at, completed_at, risk_date, external)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                todo.id,
                clean.title,
                clean.notes,
                i64::from(todo.completed),
                todo.priority.as_str(),
                clean.due_date,
                list_id,
                created_at,
                now,
                completed_at,
                clean.risk_date,
                i64::from(todo.external)
            ],
        )
        .map_err(db_error)?;
        for edge in edges {
            tx.execute(
                "INSERT OR IGNORE INTO todo_dependencies (todo_id, depends_on_id, created_at)
                 VALUES (?1, ?2, ?3)",
                params![edge.todo_id, edge.depends_on_id, now],
            )
            .map_err(db_error)?;
        }
        Self::commit_change(tx, true)?;
        self.snapshot()
    }

    pub fn clear_completed(&mut self) -> Result<AppSnapshot, String> {
        let tx = self.conn.transaction().map_err(db_error)?;
        let changed = tx
            .execute("DELETE FROM todos WHERE completed = 1", [])
            .map_err(db_error)?;
        Self::commit_change(tx, changed > 0)?;
        self.snapshot()
    }

    // ----------------------------------------------------------------- lists

    pub fn create_list(&mut self, input: CreateListInput) -> Result<AppSnapshot, String> {
        let name = clean_list_name(&input.name)?;
        let notes = clean_list_notes(&input.notes)?;
        let color = clean_color(&input.color)?;
        self.ensure_unique_list_name(&name, None)?;

        let next_position: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM lists",
                [],
                |row| row.get(0),
            )
            .map_err(db_error)?;

        let tx = self.conn.transaction().map_err(db_error)?;
        let changed = tx
            .execute(
                "INSERT INTO lists (name, notes, color, position, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![name, notes, color, next_position, now_ms()],
            )
            .map_err(db_error)?;
        Self::commit_change(tx, changed > 0)?;
        self.snapshot()
    }

    pub fn update_list(&mut self, input: UpdateListInput) -> Result<AppSnapshot, String> {
        let name = clean_list_name(&input.name)?;
        let notes = clean_list_notes(&input.notes)?;
        let color = clean_color(&input.color)?;
        self.ensure_list(input.id)?;
        self.ensure_unique_list_name(&name, Some(input.id))?;

        let tx = self.conn.transaction().map_err(db_error)?;
        let changed = tx
            .execute(
                "UPDATE lists SET name = ?1, notes = ?2, color = ?3 WHERE id = ?4",
                params![name, notes, color, input.id],
            )
            .map_err(db_error)?;
        Self::commit_change(tx, changed > 0)?;
        self.snapshot()
    }

    /// Marks every open task in a project complete in one step. Used by the
    /// "finish project" action, which intentionally ignores outstanding
    /// prerequisites so a whole project can be closed out at once.
    pub fn complete_list(&mut self, id: i64) -> Result<AppSnapshot, String> {
        self.ensure_list(id)?;
        let open_ids: Vec<i64> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM todos WHERE list_id = ?1 AND completed = 0")
                .map_err(db_error)?;
            let rows = stmt.query_map([id], |row| row.get(0)).map_err(db_error)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)?
        };
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let mut changed = false;
        for todo_id in open_ids {
            changed |= stop_flow_runs_for_task_tx(&tx, todo_id, now)?;
        }
        changed |= tx
            .execute(
                "UPDATE todos SET completed = 1, completed_at = ?1, updated_at = ?1 \
                 WHERE list_id = ?2 AND completed = 0",
                params![now, id],
            )
            .map_err(db_error)?
            > 0;
        Self::commit_change(tx, changed)?;
        self.snapshot()
    }

    pub fn reorder_lists(&mut self, ids: &[i64]) -> Result<AppSnapshot, String> {
        let current_ids: Vec<i64> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM lists ORDER BY position ASC, id ASC")
                .map_err(db_error)?;
            let rows = stmt
                .query_map([], |row| row.get::<_, i64>(0))
                .map_err(db_error)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(db_error)?
        };

        let unique: BTreeSet<i64> = ids.iter().copied().collect();
        let current: BTreeSet<i64> = current_ids.iter().copied().collect();
        if unique.len() != ids.len() || unique != current {
            return Err(t("db.list.order_invalid").to_string());
        }
        if current_ids == ids {
            return self.snapshot();
        }

        let tx = self.conn.transaction().map_err(db_error)?;
        for (position, id) in ids.iter().enumerate() {
            tx.execute(
                "UPDATE lists SET position = ?1 WHERE id = ?2",
                params![position as i64, id],
            )
            .map_err(db_error)?;
        }
        Self::commit_change(tx, true)?;
        self.snapshot()
    }

    /// Deletes a custom list, moving its tasks to the inbox first so no work is
    /// silently lost.
    pub fn delete_list(&mut self, id: i64) -> Result<AppSnapshot, String> {
        if id == INBOX_LIST_ID {
            return Err(t("db.default_project.delete").to_string());
        }
        self.ensure_list(id)?;

        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        tx.execute(
            "UPDATE todos SET list_id = ?1, updated_at = ?2 WHERE list_id = ?3",
            params![INBOX_LIST_ID, now, id],
        )
        .map_err(db_error)?;
        tx.execute("DELETE FROM lists WHERE id = ?1", [id])
            .map_err(db_error)?;
        Self::commit_change(tx, true)?;
        self.snapshot()
    }

    /// Changes the direction dependency arrows are drawn in. A visual-only
    /// preference, but stored alongside the rest of the app state so it
    /// survives restarts and travels with GitHub backups.
    pub fn set_graph_arrow_direction(
        &mut self,
        direction: GraphArrowDirection,
    ) -> Result<AppSnapshot, String> {
        if self.setting("arrowDirection")?.as_deref() == Some(direction.as_str()) {
            return self.snapshot();
        }
        let tx = self.conn.transaction().map_err(db_error)?;
        tx.execute(
            "INSERT INTO app_settings (key, value) VALUES ('arrowDirection', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [direction.as_str()],
        )
        .map_err(db_error)?;
        Self::commit_change(tx, true)?;
        self.snapshot()
    }

    // ----------------------------------------------------------- task flows

    pub fn save_task_flow(&mut self, input: TaskFlowInput) -> Result<AppSnapshot, String> {
        self.ensure_task_exists(input.todo_id)?;
        let flow = clean_flow(&input.flow)?;
        let trigger = clean_flow_trigger(&input.trigger)?;
        let mode = input.mode;
        let manual_progress = input.manual_progress.min(100);
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let json = serde_json::to_string(&flow).map_err(|e| t_args("db.error", &[e.to_string()]))?;
        let trigger_json = serde_json::to_string(&trigger).map_err(|e| t_args("db.error", &[e.to_string()]))?;
        tx.execute(
            "INSERT INTO task_flows (todo_id, mode, manual_progress, flow_json, trigger_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(todo_id) DO UPDATE SET
                 mode = excluded.mode,
                 manual_progress = excluded.manual_progress,
                 flow_json = excluded.flow_json,
                 trigger_json = excluded.trigger_json,
                 updated_at = excluded.updated_at",
            params![input.todo_id, mode.as_str(), manual_progress, json, trigger_json, now],
        )
        .map_err(db_error)?;
        Self::commit_change(tx, true)?;
        self.snapshot()
    }

    fn load_flows(&self) -> Result<Vec<TaskFlowRecord>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT todo_id, mode, manual_progress, flow_json, trigger_json, updated_at FROM task_flows")
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                let todo_id: i64 = row.get(0)?;
                let mode: String = row.get(1)?;
                let manual_progress: i64 = row.get(2)?;
                let json: String = row.get(3)?;
                let trigger_json: String = row.get(4)?;
                let updated_at: i64 = row.get(5)?;
                Ok((todo_id, mode, manual_progress, json, trigger_json, updated_at))
            })
            .map_err(db_error)?;
        let mut records = Vec::new();
        for row in rows {
            let (todo_id, mode, manual_progress, json, trigger_json, updated_at) = row.map_err(db_error)?;
            let mut flow: TaskFlow = serde_json::from_str(&json).unwrap_or_default();
            for node in flow.nodes.iter_mut() {
                if let Some(ai) = node.ai.as_mut() {
                    ai.enabled = !ai.prompt.trim().is_empty();
                    ai.trigger = StepAiTrigger::Enter;
                }
            }
            let trigger: FlowTrigger = serde_json::from_str(&trigger_json).unwrap_or_default();
            records.push(TaskFlowRecord {
                todo_id,
                mode: ProgressMode::from_str(&mode).unwrap_or_default(),
                manual_progress: manual_progress.clamp(0, 100) as u8,
                flow,
                trigger,
                updated_at,
            });
        }
        Ok(records)
    }

    // ------------------------------------------------------------ flow runs

    /// Starts a new manual flow run instance for a task. Fails when another
    /// instance is still unfinished.
    pub fn run_task_flow(&mut self, todo_id: i64) -> Result<AppSnapshot, String> {
        self.start_flow_run_inner(todo_id, AiRunSource::Manual, None)?;
        self.snapshot()
    }

    /// Scheduler entry point. Creates an instance for a due trigger slot or,
    /// when the previous instance is still active, records a skipped slot.
    pub fn start_flow_run_at(&mut self, todo_id: i64, scheduled_for: &str) -> Result<bool, String> {
        self.start_flow_run_inner(todo_id, AiRunSource::Trigger, Some(scheduled_for))
    }

    fn start_flow_run_inner(
        &mut self,
        todo_id: i64,
        source: AiRunSource,
        scheduled_for: Option<&str>,
    ) -> Result<bool, String> {
        let completed: Option<i64> = self
            .conn
            .query_row("SELECT completed FROM todos WHERE id = ?1", [todo_id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(db_error)?;
        let Some(completed) = completed else {
            return Err(t("db.task.missing").to_string());
        };
        if source == AiRunSource::Trigger && completed != 0 {
            return Ok(false);
        }
        let record = self
            .load_flows()?
            .into_iter()
            .find(|record| record.todo_id == todo_id)
            .unwrap_or_else(|| TaskFlowRecord::new(todo_id, now_ms()));
        let flow = clean_flow(&record.flow)?;
        if flow.step_nodes().next().is_none() {
            if source == AiRunSource::Manual {
                return Err(t("error.flow.empty").to_string());
            }
            return Ok(false);
        }
        if let Some(active) = self
            .load_flow_runs()?
            .into_iter()
            .rev()
            .find(|run| run.todo_id == todo_id && run.is_active())
        {
            if source == AiRunSource::Manual {
                return Err(t("error.flow.run_active").to_string());
            }
            let _ = active;
            let now = now_ms();
            let state = FlowRunState::default();
            let tx = self.conn.transaction().map_err(db_error)?;
            let inserted = insert_flow_run_tx(
                &tx,
                todo_id,
                source,
                scheduled_for,
                FlowRunStatus::Skipped,
                &flow,
                &state,
                now,
            )?;
            let changed = inserted.is_some();
            Self::commit_change(tx, changed)?;
            return Ok(changed);
        }

        let mut state = FlowRunState::default();
        let outcome = start_flow_run_engine(&flow, &mut state);
        let now = now_ms();
        let status = outcome.status;
        let tx = self.conn.transaction().map_err(db_error)?;
        let Some(flow_run_id) = insert_flow_run_tx(
            &tx,
            todo_id,
            source,
            scheduled_for,
            status,
            &flow,
            &state,
            now,
        )?
        else {
            return Ok(false);
        };
        apply_flow_outcome_tx(&tx, flow_run_id, todo_id, &flow, &state, &outcome, now)?;
        Self::commit_change(tx, true)?;
        Ok(true)
    }

    /// Marks the active step complete and advances its flow run instance.
    pub fn complete_flow_step(
        &mut self,
        flow_run_id: i64,
        step_id: &str,
    ) -> Result<AppSnapshot, String> {
        let run = self.load_flow_run(flow_run_id)?;
        if !run.is_active() {
            return Err(t("error.flow.run_not_active").to_string());
        }
        let flow = run.flow_snapshot.clone();
        let mut state = run.state.clone();
        let outcome = complete_flow_step_engine(&flow, &mut state, step_id)?;
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        apply_flow_outcome_tx(&tx, flow_run_id, run.todo_id, &flow, &state, &outcome, now)?;
        Self::commit_change(tx, true)?;
        self.snapshot()
    }

    /// Marks the active step failed and terminates its flow run instance.
    pub fn fail_flow_step(
        &mut self,
        flow_run_id: i64,
        step_id: &str,
    ) -> Result<AppSnapshot, String> {
        let run = self.load_flow_run(flow_run_id)?;
        if !run.is_active() {
            return Err(t("error.flow.run_not_active").to_string());
        }
        let flow = run.flow_snapshot.clone();
        let mut state = run.state.clone();
        let outcome = fail_flow_step_engine(&flow, &mut state, step_id)?;
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        apply_flow_outcome_tx(&tx, flow_run_id, run.todo_id, &flow, &state, &outcome, now)?;
        Self::commit_change(tx, true)?;
        self.snapshot()
    }

    /// Chooses a branch at the active decision node and advances the flow run.
    pub fn choose_flow_branch(
        &mut self,
        flow_run_id: i64,
        decision_id: &str,
        branch_id: &str,
    ) -> Result<AppSnapshot, String> {
        let run = self.load_flow_run(flow_run_id)?;
        if !run.is_active() {
            return Err(t("error.flow.run_not_active").to_string());
        }
        let flow = run.flow_snapshot.clone();
        let mut state = run.state.clone();
        let outcome = choose_flow_branch_engine(&flow, &mut state, decision_id, branch_id)?;
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        apply_flow_outcome_tx(&tx, flow_run_id, run.todo_id, &flow, &state, &outcome, now)?;
        Self::commit_change(tx, true)?;
        self.snapshot()
    }

    /// Cancels an unfinished flow run and its still-pending step AI runs.
    pub fn cancel_flow_run(&mut self, flow_run_id: i64) -> Result<AppSnapshot, String> {
        let run = self.load_flow_run(flow_run_id)?;
        if !run.is_active() {
            return Err(t("error.flow.run_not_active").to_string());
        }
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        let changed = tx
            .execute(
                "UPDATE task_flow_runs SET status = 'cancelled', finished_at = ?1 WHERE id = ?2",
                params![now, flow_run_id],
            )
            .map_err(db_error)?
            > 0;
        tx.execute(
            "UPDATE task_ai_runs SET status = 'cancelled', finished_at = ?1
             WHERE flow_run_id = ?2 AND target_kind = 'step' AND status = 'pending'",
            params![now, flow_run_id],
        )
        .map_err(db_error)?;
        Self::commit_change(tx, changed)?;
        self.snapshot()
    }

    /// Manually runs the AI action of the current step in the active flow run.
    pub fn run_step_ai_action(
        &mut self,
        todo_id: i64,
        node_id: &str,
    ) -> Result<AppSnapshot, String> {
        let run = self
            .load_flow_runs()?
            .into_iter()
            .rev()
            .find(|run| run.todo_id == todo_id && run.is_active())
            .ok_or_else(|| t("error.flow.no_active_run").to_string())?;
        if run.state.current.as_deref() != Some(node_id) {
            return Err(t("error.flow.step_not_active").to_string());
        }
        let Some(node) = run.flow_snapshot.node(node_id) else {
            return Err(t("error.ai.step_missing").to_string());
        };
        let Some(ai) = node
            .ai
            .as_ref()
            .filter(|ai| !ai.prompt.trim().is_empty())
        else {
            return Err(t("error.ai.step_missing").to_string());
        };
        let prompt = ai.prompt.trim().to_string();
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        create_step_ai_run_tx(
            &tx,
            todo_id,
            run.id,
            node_id,
            &node.description,
            AiTrigger::Manual,
            AiRunSource::Manual,
            &prompt,
            now,
        )?;
        Self::commit_change(tx, true)?;
        self.snapshot()
    }

    fn auto_complete_flow_step(&mut self, flow_run_id: i64, step_id: &str) -> Result<(), String> {
        let run = self.load_flow_run(flow_run_id)?;
        if !run.is_active() || run.state.current.as_deref() != Some(step_id) {
            return Ok(());
        }
        let auto_complete = run
            .flow_snapshot
            .node(step_id)
            .and_then(|node| node.ai.as_ref())
            .is_some_and(|ai| ai.enabled && ai.auto_complete);
        if !auto_complete {
            return Ok(());
        }
        let flow = run.flow_snapshot.clone();
        let mut state = run.state.clone();
        let outcome = complete_flow_step_engine(&flow, &mut state, step_id)?;
        if let Some(step) = state.steps.iter_mut().find(|step| step.step_id == step_id) {
            step.auto_completed = true;
        }
        let now = now_ms();
        let tx = self.conn.transaction().map_err(db_error)?;
        apply_flow_outcome_tx(&tx, flow_run_id, run.todo_id, &flow, &state, &outcome, now)?;
        Self::commit_change(tx, true)?;
        Ok(())
    }

    fn load_flow_run(&self, flow_run_id: i64) -> Result<TaskFlowRun, String> {
        self.load_flow_runs()?
            .into_iter()
            .find(|run| run.id == flow_run_id)
            .ok_or_else(|| t("error.flow.run_missing").to_string())
    }

    fn load_flow_runs(&self) -> Result<Vec<TaskFlowRun>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, todo_id, source, scheduled_for, status, flow_snapshot,
                        state_json, created_at, started_at, finished_at
                 FROM task_flow_runs ORDER BY id ASC",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                let source: String = row.get(2)?;
                let status: String = row.get(4)?;
                let flow_snapshot: String = row.get(5)?;
                let state_json: String = row.get(6)?;
                let flow_snapshot =
                    serde_json::from_str::<TaskFlow>(&flow_snapshot).unwrap_or_default();
                let state =
                    serde_json::from_str::<FlowRunState>(&state_json).unwrap_or_default();
                Ok(TaskFlowRun {
                    id: row.get(0)?,
                    todo_id: row.get(1)?,
                    source: AiRunSource::from_str(&source).unwrap_or(AiRunSource::Trigger),
                    scheduled_for: row.get(3)?,
                    status: FlowRunStatus::from_str(&status).unwrap_or(FlowRunStatus::Pending),
                    flow_snapshot,
                    state,
                    created_at: row.get(7)?,
                    started_at: row.get(8)?,
                    finished_at: row.get(9)?,
                })
            })
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    // --------------------------------------------------------------- helpers

    fn setting(&self, key: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)
    }

    fn ensure_task_exists(&self, todo_id: i64) -> Result<(), String> {
        self.task_due_date(todo_id).map(|_| ())
    }

    fn task_due_date(&self, todo_id: i64) -> Result<Option<String>, String> {
        let due: Option<Option<String>> = self
            .conn
            .query_row("SELECT due_date FROM todos WHERE id = ?1", [todo_id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(db_error)?;
        due.ok_or_else(|| t("db.task.missing").to_string())
    }

    fn load_ai_actions(&self) -> Result<Vec<TaskAiAction>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT todo_id, trigger_kind, enabled, prompt, updated_at
                 FROM task_ai_actions ORDER BY todo_id ASC, trigger_kind ASC",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                let trigger: String = row.get(1)?;
                Ok(TaskAiAction {
                    todo_id: row.get(0)?,
                    trigger: AiTrigger::from_task_str(&trigger).unwrap_or(AiTrigger::Risk),
                    enabled: row.get::<_, i64>(2)? != 0,
                    prompt: row.get(3)?,
                    updated_at: row.get(4)?,
                })
            })
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    fn load_ai_runs(&self) -> Result<Vec<TaskAiRun>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, todo_id, target_kind, flow_run_id, step_id, step_description,
                        trigger_kind, source, scheduled_for, status, prompt,
                        result, error, agent, created_at, started_at, finished_at
                 FROM task_ai_runs ORDER BY id ASC",
            )
            .map_err(db_error)?;
        let rows = stmt.query_map([], row_to_ai_run).map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    fn load_ai_run(&self, run_id: i64) -> Result<TaskAiRun, String> {
        self.conn
            .query_row(
                "SELECT id, todo_id, target_kind, flow_run_id, step_id, step_description,
                        trigger_kind, source, scheduled_for, status, prompt,
                        result, error, agent, created_at, started_at, finished_at
                 FROM task_ai_runs WHERE id = ?1",
                [run_id],
                row_to_ai_run,
            )
            .map_err(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => t("error.ai.run_missing").to_string(),
                other => db_error(other),
            })
    }

    fn load_dependencies(&self) -> Result<Vec<TodoDependency>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT todo_id, depends_on_id
                 FROM todo_dependencies
                 ORDER BY todo_id ASC, depends_on_id ASC",
            )
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                Ok(TodoDependency {
                    todo_id: row.get(0)?,
                    depends_on_id: row.get(1)?,
                })
            })
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    fn load_todo_ids(&self) -> Result<BTreeSet<i64>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM todos")
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<BTreeSet<_>>>()
            .map_err(db_error)
    }

    fn load_completion_map(&self) -> Result<HashMap<i64, bool>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, completed FROM todos")
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)? != 0))
            })
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<HashMap<_, _>>>()
            .map_err(db_error)
    }

    fn incomplete_titles(&self, ids: &[i64]) -> Result<Vec<String>, String> {
        let mut titles = Vec::new();
        for id in ids {
            let row: Option<(String, i64)> = self
                .conn
                .query_row(
                    "SELECT title, completed FROM todos WHERE id = ?1",
                    [*id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(db_error)?;
            if let Some((title, 0)) = row {
                titles.push(title);
            }
        }
        Ok(titles)
    }

    fn query_titles(&self, sql: &str, id: i64) -> Result<Vec<String>, String> {
        let mut stmt = self.conn.prepare(sql).map_err(db_error)?;
        let rows = stmt
            .query_map([id], |row| row.get::<_, String>(0))
            .map_err(db_error)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)
    }

    fn resolve_list_id(&self, requested: i64) -> Result<i64, String> {
        if requested <= 0 {
            return Ok(INBOX_LIST_ID);
        }
        self.ensure_list(requested)?;
        Ok(requested)
    }

    fn ensure_list(&self, id: i64) -> Result<(), String> {
        if self.list_exists(id)? {
            Ok(())
        } else {
            Err(t("db.list.missing").to_string())
        }
    }

    fn list_exists(&self, id: i64) -> Result<bool, String> {
        let exists: Option<i64> = self
            .conn
            .query_row("SELECT id FROM lists WHERE id = ?1", [id], |row| row.get(0))
            .optional()
            .map_err(db_error)?;
        Ok(exists.is_some())
    }

    fn ensure_unique_list_name(&self, name: &str, excluding: Option<i64>) -> Result<(), String> {
        let existing: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM lists WHERE name = ?1 COLLATE NOCASE AND id != ?2",
                params![name, excluding.unwrap_or(0)],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        if existing.is_some() {
            return Err(t_args("db.list.duplicate", &[name]));
        }
        Ok(())
    }
}

fn row_to_todo(row: &Row<'_>) -> rusqlite::Result<Todo> {
    let priority: String = row.get(4)?;
    let due_date: Option<String> = row.get(5)?;
    let risk_date: Option<String> = row.get(10)?;
    // Defensive normalization: a database restored from an older backup is
    // migrated on open, but never trust a stored string to abort a snapshot.
    let normalize = |value: Option<String>| {
        normalize_datetime(value.as_deref())
            .ok()
            .flatten()
            .or(value)
    };
    Ok(Todo {
        id: row.get(0)?,
        title: row.get(1)?,
        notes: row.get(2)?,
        completed: row.get::<_, i64>(3)? != 0,
        priority: Priority::from_str(&priority).unwrap_or_default(),
        due_date: normalize(due_date),
        list_id: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
        completed_at: row.get(9)?,
        risk_date: normalize(risk_date),
        external: row.get::<_, i64>(11)? != 0,
    })
}

fn row_to_ai_run(row: &Row<'_>) -> rusqlite::Result<TaskAiRun> {
    let target_kind: String = row.get(2)?;
    let trigger: String = row.get(6)?;
    let source: String = row.get(7)?;
    let status: String = row.get(9)?;
    Ok(TaskAiRun {
        id: row.get(0)?,
        todo_id: row.get(1)?,
        target_kind: AiRunTarget::from_str(&target_kind).unwrap_or_default(),
        flow_run_id: row.get(3)?,
        step_id: row.get(4)?,
        step_description: row.get(5)?,
        trigger: AiTrigger::from_str(&trigger).unwrap_or(AiTrigger::Risk),
        source: AiRunSource::from_str(&source).unwrap_or(AiRunSource::Trigger),
        scheduled_for: row.get(8)?,
        status: AiRunStatus::from_str(&status).unwrap_or(AiRunStatus::Pending),
        prompt: row.get(10)?,
        result: row.get(11)?,
        error: row.get(12)?,
        agent: row.get(13)?,
        created_at: row.get(14)?,
        started_at: row.get(15)?,
        finished_at: row.get(16)?,
    })
}

fn upsert_ai_action_tx(
    tx: &Transaction<'_>,
    todo_id: i64,
    trigger: AiTrigger,
    input: &CleanAiActionInput,
    now: i64,
) -> Result<bool, String> {
    let existing: Option<(i64, String)> = tx
        .query_row(
            "SELECT enabled, prompt FROM task_ai_actions
             WHERE todo_id = ?1 AND trigger_kind = ?2",
            params![todo_id, trigger.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(db_error)?;
    if existing
        .as_ref()
        .is_some_and(|(enabled, prompt)| (*enabled != 0) == input.enabled && prompt == &input.prompt)
    {
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO task_ai_actions (todo_id, trigger_kind, enabled, prompt, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(todo_id, trigger_kind) DO UPDATE SET
            enabled = excluded.enabled,
            prompt = excluded.prompt,
            updated_at = excluded.updated_at",
        params![
            todo_id,
            trigger.as_str(),
            i64::from(input.enabled),
            input.prompt,
            now,
        ],
    )
    .map_err(db_error)?;
    Ok(true)
}

/// Adds one step carrying a migrated legacy repeat prompt to the main flow.
fn insert_legacy_repeat_step(flow: &mut TaskFlow, title: &str, ai: StepAiAction) {
    let mut counter = 1usize;
    let step_id = loop {
        let candidate = format!("s_ai{counter}");
        if flow.node(&candidate).is_none()
            && !flow.edges.iter().any(|edge| edge.id == candidate)
        {
            break candidate;
        }
        counter += 1;
    };
    let mut edge_counter = 1usize;
    let next_edge_id = loop {
        let candidate = format!("e_ai{edge_counter}");
        if flow.node(&candidate).is_none()
            && !flow.edges.iter().any(|edge| edge.id == candidate)
        {
            break candidate;
        }
        edge_counter += 1;
    };
    let end = flow
        .nodes
        .iter()
        .find(|node| node.node_type == super_todo_core::FlowNodeType::End)
        .map(|node| (node.id.clone(), node.x, node.y));
    let x = flow
        .nodes
        .iter()
        .map(|node| node.x)
        .fold(0.0f32, f32::max);
    let y = flow
        .nodes
        .iter()
        .map(|node| node.y)
        .fold(0.0f32, f32::max);
    let description: String = if title.trim().is_empty() {
        "AI action".to_string()
    } else {
        title.trim().chars().take(super_todo_core::FLOW_DESCRIPTION_MAX_CHARS).collect()
    };
    let mut node = super_todo_core::FlowNode::new(
        step_id.clone(),
        super_todo_core::FlowNodeType::Step,
        description,
        end.as_ref().map(|(_, ex, _)| ex - 235.0).unwrap_or(x + 235.0),
        end.as_ref().map(|(_, _, ey)| *ey).unwrap_or(y.max(232.0)),
    );
    node.ai = Some(ai);
    if let Some((end_id, _, _)) = end.clone() {
        if let Some(index) = flow
            .edges
            .iter()
            .position(|edge| edge.to == end_id && !flow.is_loop(edge))
        {
            let port = flow.edges[index].port.clone();
            let label = flow.edges[index].label.clone();
            flow.edges[index].to = step_id.clone();
            flow.nodes.push(node);
            flow.edges.push(super_todo_core::FlowEdge {
                id: next_edge_id,
                from: step_id,
                port: "out".into(),
                to: end_id,
                label,
                loop_edge: false,
                bends: Vec::new(),
                auto_routed: false,
            });
            let _ = port;
        } else if let Some(start_id) = flow
            .nodes
            .iter()
            .find(|node| node.node_type == super_todo_core::FlowNodeType::Start)
            .map(|node| node.id.clone())
        {
            flow.nodes.push(node);
            flow.edges.push(super_todo_core::FlowEdge {
                id: next_edge_id,
                from: start_id,
                port: "out".into(),
                to: step_id,
                label: String::new(),
                loop_edge: false,
                bends: Vec::new(),
                auto_routed: false,
            });
        } else {
            flow.nodes.push(node);
        }
    } else {
        flow.nodes.push(node);
    }
}

fn step_trigger_to_ai(trigger: StepAiTrigger) -> AiTrigger {
    match trigger {
        StepAiTrigger::Enter => AiTrigger::Enter,
        StepAiTrigger::Complete => AiTrigger::Complete,
        StepAiTrigger::Fail => AiTrigger::Fail,
        StepAiTrigger::Manual => AiTrigger::Manual,
    }
}

fn insert_flow_run_tx(
    tx: &Transaction<'_>,
    todo_id: i64,
    source: AiRunSource,
    scheduled_for: Option<&str>,
    status: FlowRunStatus,
    flow: &TaskFlow,
    state: &FlowRunState,
    now: i64,
) -> Result<Option<i64>, String> {
    let flow_json = serde_json::to_string(flow)
        .map_err(|error| t_args("db.error", &[error.to_string()]))?;
    let state_json = serde_json::to_string(state)
        .map_err(|error| t_args("db.error", &[error.to_string()]))?;
    let finished_at = if status.is_active() { None } else { Some(now) };
    let started_at = if status == FlowRunStatus::Skipped {
        None
    } else {
        Some(now)
    };
    let inserted = tx
        .execute(
            "INSERT OR IGNORE INTO task_flow_runs
                (todo_id, source, scheduled_for, status, flow_snapshot, state_json,
                 created_at, started_at, finished_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                todo_id,
                source.as_str(),
                scheduled_for,
                status.as_str(),
                flow_json,
                state_json,
                now,
                started_at,
                finished_at
            ],
        )
        .map_err(db_error)?;
    if inserted == 0 {
        return Ok(None);
    }
    let id: i64 = tx
        .query_row("SELECT last_insert_rowid()", [], |row| row.get(0))
        .map_err(db_error)?;
    Ok(Some(id))
}

fn create_step_ai_run_tx(
    tx: &Transaction<'_>,
    todo_id: i64,
    flow_run_id: i64,
    step_id: &str,
    step_description: &str,
    trigger: AiTrigger,
    source: AiRunSource,
    prompt: &str,
    now: i64,
) -> Result<(), String> {
    validate_ai_run_target(
        AiRunTarget::Step,
        trigger,
        Some(flow_run_id),
        Some(step_id),
    )?;
    tx.execute(
        "INSERT INTO task_ai_runs
            (todo_id, target_kind, flow_run_id, step_id, step_description,
             trigger_kind, source, scheduled_for, status, prompt,
             result, error, agent, created_at)
         VALUES (?1, 'step', ?2, ?3, ?4, ?5, ?6, NULL, 'pending', ?7, '', '', '', ?8)",
        params![
            todo_id,
            flow_run_id,
            step_id,
            step_description,
            trigger.as_str(),
            source.as_str(),
            prompt,
            now,
        ],
    )
    .map_err(db_error)?;
    Ok(())
}

fn apply_flow_outcome_tx(
    tx: &Transaction<'_>,
    flow_run_id: i64,
    todo_id: i64,
    flow: &TaskFlow,
    state: &FlowRunState,
    outcome: &super_todo_core::FlowAdvanceOutcome,
    now: i64,
) -> Result<(), String> {
    let state_json = serde_json::to_string(state)
        .map_err(|error| t_args("db.error", &[error.to_string()]))?;
    let finished_at = if outcome.status.is_active() {
        None
    } else {
        Some(now)
    };
    tx.execute(
        "UPDATE task_flow_runs
         SET status = ?1, state_json = ?2, started_at = COALESCE(started_at, ?3),
             finished_at = ?4
         WHERE id = ?5",
        params![
            outcome.status.as_str(),
            state_json,
            now,
            finished_at,
            flow_run_id
        ],
    )
    .map_err(db_error)?;
    for event in &outcome.events {
        if event.trigger != StepAiTrigger::Enter {
            continue;
        }
        let Some(node) = flow.node(&event.step_id) else {
            continue;
        };
        let Some(ai) = node
            .ai
            .as_ref()
            .filter(|ai| !ai.prompt.trim().is_empty())
        else {
            continue;
        };
        create_step_ai_run_tx(
            tx,
            todo_id,
            flow_run_id,
            &event.step_id,
            &node.description,
            step_trigger_to_ai(StepAiTrigger::Enter),
            AiRunSource::Trigger,
            ai.prompt.trim(),
            now,
        )?;
    }
    Ok(())
}

fn stop_flow_runs_for_task_tx(
    tx: &Transaction<'_>,
    todo_id: i64,
    now: i64,
) -> Result<bool, String> {
    let cancelled_runs = tx
        .execute(
            "UPDATE task_flow_runs SET status = 'cancelled', finished_at = ?1
             WHERE todo_id = ?2
               AND status IN ('pending', 'running', 'waiting', 'waiting_decision')",
            params![now, todo_id],
        )
        .map_err(db_error)?;
    let cancelled_ai = cancel_pending_ai_runs_tx(tx, todo_id, None, now)?;
    Ok(cancelled_runs > 0 || cancelled_ai)
}

fn cancel_pending_ai_runs_tx(
    tx: &Transaction<'_>,
    todo_id: i64,
    trigger: Option<AiTrigger>,
    now: i64,
) -> Result<bool, String> {
    let updated = match trigger {
        Some(trigger) => tx
            .execute(
                "UPDATE task_ai_runs SET status = 'cancelled', finished_at = ?1
                 WHERE todo_id = ?2 AND trigger_kind = ?3 AND status = 'pending'",
                params![now, todo_id, trigger.as_str()],
            )
            .map_err(db_error)?,
        None => tx
            .execute(
                "UPDATE task_ai_runs SET status = 'cancelled', finished_at = ?1
                 WHERE todo_id = ?2 AND status = 'pending'",
                params![now, todo_id],
            )
            .map_err(db_error)?,
    };
    Ok(updated > 0)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

fn db_error(error: rusqlite::Error) -> String {
    t_args("db.error", &[error.to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use super_todo_core::TodoCompletionState;

    fn create_input(title: &str) -> CreateTodoInput {
        CreateTodoInput {
            title: title.to_string(),
            notes: String::new(),
            priority: Priority::Medium,
            due_date: None,
            risk_date: None,
            external: false,
            list_id: INBOX_LIST_ID,
        }
    }

    fn temp_db_path(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "super-todo-{label}-{}-{nanos}.db",
            std::process::id()
        ))
    }

    fn create_task(db: &mut Database, title: &str) -> i64 {
        let snapshot = db.create_todo(create_input(title)).unwrap();
        snapshot
            .todos
            .into_iter()
            .find(|todo| todo.title == title)
            .expect("created task present in snapshot")
            .id
    }

    fn set_dependencies(
        db: &mut Database,
        id: i64,
        depends_on: Vec<i64>,
    ) -> Result<AppSnapshot, String> {
        let snapshot = db.snapshot()?;
        let todo = snapshot
            .todos
            .into_iter()
            .find(|todo| todo.id == id)
            .expect("task exists");
        db.update_todo(UpdateTodoInput {
            id,
            title: todo.title,
            notes: todo.notes,
            priority: todo.priority,
            due_date: todo.due_date,
            risk_date: todo.risk_date,
            external: false,
            list_id: todo.list_id,
            depends_on_ids: Some(depends_on),
        })
    }

    #[test]
    fn github_backup_restores_into_fresh_database_and_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.db");
        let mut source = Database::open_in_memory().unwrap();
        let prerequisite = create_task(&mut source, "已完成的前置");
        let dependent = create_task(&mut source, "待办后续任务");
        set_dependencies(&mut source, dependent, vec![prerequisite]).unwrap();
        let expected = source.toggle_todo(prerequisite).unwrap().snapshot;
        let exported = dir.path().join("exported.db");
        source.export_snapshot(&exported).unwrap();
        let bytes = std::fs::read(exported).unwrap();

        let mut local = Database::open(&path).unwrap();
        assert!(local
            .reconcile_backup(dir.path(), b"broken backup")
            .is_err());
        assert_eq!(local.revision().unwrap(), 0);
        let SyncDecision::Pull(restored) = local.reconcile_backup(dir.path(), &bytes).unwrap()
        else {
            panic!("the remote backup should replace a fresh database");
        };
        assert_eq!(restored, expected);
        assert_eq!(local.revision().unwrap(), source.revision().unwrap());
        assert!(matches!(
            local.reconcile_backup(dir.path(), &bytes).unwrap(),
            SyncDecision::Unchanged
        ));
        drop(local);

        let mut local = Database::open(&path).unwrap();
        assert_eq!(local.snapshot().unwrap().todos, expected.todos);
        assert!(local
            .toggle_todo(dependent)
            .unwrap()
            .snapshot
            .todos
            .iter()
            .any(|todo| todo.id == dependent && todo.completed));
        assert!(matches!(
            local.reconcile_backup(dir.path(), &bytes).unwrap(),
            SyncDecision::Upload
        ));
    }

    #[test]
    fn restore_backup_adopts_a_different_repository_even_when_local_is_newer() {
        let dir = tempfile::tempdir().unwrap();
        let mut local = Database::open_in_memory().unwrap();
        create_task(&mut local, "仓库 A 的任务");
        let exported = dir.path().join("repo-b.db");
        let mut repo_b = Database::open_in_memory().unwrap();
        let b_task = create_task(&mut repo_b, "仓库 B 的任务");
        repo_b.export_snapshot(&exported).unwrap();
        let bytes = std::fs::read(&exported).unwrap();

        // Local data from repository A was edited more recently, but switching
        // to repository B must adopt B's backup instead of winning by revision.
        local
            .conn
            .execute(
                "UPDATE sync_revision SET modified_at = modified_at + 10000 WHERE id = 1",
                [],
            )
            .unwrap();
        assert!(local.revision().unwrap() > repo_b.revision().unwrap());
        assert!(matches!(
            local.reconcile_backup(dir.path(), &bytes).unwrap(),
            SyncDecision::Upload
        ));
        let expected = repo_b.snapshot().unwrap();
        assert_eq!(local.restore_backup(dir.path(), &bytes).unwrap(), expected);
        assert_eq!(local.snapshot().unwrap().todos, expected.todos);
        assert_eq!(local.revision().unwrap(), repo_b.revision().unwrap());
        assert!(local.snapshot().unwrap().todos.iter().any(|t| t.id == b_task));
        assert!(local.restore_backup(dir.path(), b"broken backup").is_err());
    }

    #[test]
    fn graph_layout_state_travels_with_github_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.db");
        let mut source = Database::open(&path).unwrap();
        let layout = r#"{"positions":{"1":{"7":[120,80]}},"sizes":{"1":{"7":[280,210]}},"viewports":{"1":[1.25,40,90]},"edgeRoutes":{"1":{"edge-8-7":{"mode":"polyline","points":[[160,90],[200,140]]}}},"layoutMode":"tree"}"#;
        let before = source.revision().unwrap();
        source.set_graph_state(layout.to_string()).unwrap();
        assert!(source.revision().unwrap() > before);
        let exported = dir.path().join("export.db");
        source.export_snapshot(&exported).unwrap();
        let bytes = std::fs::read(exported).unwrap();

        let mut local = Database::open_in_memory().unwrap();
        let SyncDecision::Pull(restored) = local.reconcile_backup(dir.path(), &bytes).unwrap()
        else {
            panic!("the newer graph layout should replace the fresh database");
        };
        assert_eq!(restored.graph_state, layout);
        assert_eq!(local.snapshot().unwrap().graph_state, layout);

        let moved = r#"{"positions":{"1":{"7":[200,160]}},"sizes":{},"viewports":{},"edgeRoutes":{"1":{"edge-8-7":{"mode":"curved","points":[]}}},"layoutMode":"tree"}"#;
        local.set_graph_state(moved.to_string()).unwrap();
        assert!(matches!(
            local.reconcile_backup(dir.path(), &bytes).unwrap(),
            SyncDecision::Upload
        ));
    }

    #[test]
    fn sync_compares_both_directions_and_propagates_deletions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("older.db");
        let mut remote = Database::open_in_memory().unwrap();
        let todo = create_task(&mut remote, "删除后应同步");
        remote.export_snapshot(&path).unwrap();
        let mut local = Database::open(&path).unwrap();
        let original = local.revision().unwrap();
        let older = std::fs::read(&path).unwrap();

        local.delete_todo(todo).unwrap();
        assert!(local.revision().unwrap() > original);
        assert!(matches!(
            local.reconcile_backup(dir.path(), &older).unwrap(),
            SyncDecision::Upload
        ));

        let newer_path = dir.path().join("newer.db");
        local.export_snapshot(&newer_path).unwrap();
        let newer = std::fs::read(newer_path).unwrap();
        let SyncDecision::Pull(snapshot) = remote.reconcile_backup(dir.path(), &newer).unwrap()
        else {
            panic!("the later deletion should win");
        };
        assert!(snapshot.todos.is_empty());
        assert_eq!(remote.revision().unwrap(), local.revision().unwrap());
    }

    #[test]
    fn sync_accepts_an_older_backup_format_and_prefers_github_on_ties() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.db");
        let mut remote = Database::open_in_memory().unwrap();
        create_task(&mut remote, "旧版备份任务");
        remote
            .conn
            .execute_batch("DROP TABLE sync_revision; PRAGMA user_version = 3;")
            .unwrap();
        remote.export_snapshot(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();

        let mut local = Database::open_in_memory().unwrap();
        create_task(&mut local, "本机任务");
        let legacy_revision = Database::open(&path).unwrap().revision().unwrap();
        local
            .conn
            .execute(
                "UPDATE sync_revision SET modified_at = ?1",
                [legacy_revision],
            )
            .unwrap();
        let SyncDecision::Pull(snapshot) = local.reconcile_backup(dir.path(), &bytes).unwrap()
        else {
            panic!("GitHub should win a tie between different datasets");
        };
        assert_eq!(snapshot.todos[0].title, "旧版备份任务");
        assert_eq!(local.revision().unwrap(), legacy_revision);
    }

    #[test]
    fn project_only_updates_advance_revision_but_no_op_deletes_do_not() {
        let mut db = Database::open_in_memory().unwrap();
        db.delete_todo(999).unwrap();
        db.clear_completed().unwrap();
        assert_eq!(db.revision().unwrap(), 0);
        db.update_list(UpdateListInput {
            id: INBOX_LIST_ID,
            name: "已更名".into(),
            notes: String::new(),
            color: "#E8663D".into(),
        })
        .unwrap();
        assert!(db.revision().unwrap() > 0);
    }

    /// Dependency pairs sorted by `(todo_id, depends_on_id)` for stable assertions.
    fn edge_pairs(dependencies: &[TodoDependency]) -> Vec<(i64, i64)> {
        let mut pairs: Vec<(i64, i64)> = dependencies
            .iter()
            .map(|edge| (edge.todo_id, edge.depends_on_id))
            .collect();
        pairs.sort_unstable();
        pairs
    }

    fn sorted_pairs(mut pairs: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
        pairs.sort_unstable();
        pairs
    }

    #[test]
    fn seeds_default_lists_once() {
        let db = Database::open_in_memory().unwrap();
        let snapshot = db.snapshot().unwrap();
        assert_eq!(snapshot.lists.len(), 3);
        assert_eq!(snapshot.lists[0].id, INBOX_LIST_ID);
        assert_eq!(snapshot.lists[0].name, "默认项目");
        assert!(snapshot.todos.is_empty());
    }

    #[test]
    fn creates_updates_toggles_and_deletes_todos() {
        let mut db = Database::open_in_memory().unwrap();

        let snapshot = db
            .create_todo(CreateTodoInput {
                title: "  写周报  ".into(),
                notes: "  汇总本周进展 ".into(),
                priority: Priority::High,
                due_date: Some("2026-12-16".into()),
                risk_date: None,
                external: false,
                list_id: 2,
            })
            .unwrap();
        assert_eq!(snapshot.todos.len(), 1);
        let created = &snapshot.todos[0];
        assert_eq!(created.title, "写周报");
        assert_eq!(created.notes, "汇总本周进展");
        assert_eq!(created.priority, Priority::High);
        assert_eq!(created.due_date.as_deref(), Some("2026-12-16T00:00"));
        assert!(!created.completed);
        assert_eq!(created.completed_at, None);
        let id = created.id;

        let snapshot = db
            .update_todo(UpdateTodoInput {
                id,
                title: "写周报并发送".into(),
                notes: String::new(),
                priority: Priority::Low,
                due_date: None,
                risk_date: None,
                external: false,
                list_id: 3,
                depends_on_ids: None,
            })
            .unwrap();
        let updated = &snapshot.todos[0];
        assert_eq!(updated.title, "写周报并发送");
        assert_eq!(updated.notes, "");
        assert_eq!(updated.priority, Priority::Low);
        assert_eq!(updated.due_date, None);
        assert_eq!(updated.list_id, 3);
        assert!(updated.updated_at >= updated.created_at);

        let snapshot = db.toggle_todo(id).unwrap().snapshot;
        assert!(snapshot.todos[0].completed);
        assert!(snapshot.todos[0].completed_at.is_some());

        let snapshot = db.toggle_todo(id).unwrap().snapshot;
        assert!(!snapshot.todos[0].completed);
        assert_eq!(snapshot.todos[0].completed_at, None);

        let snapshot = db.delete_todo(id).unwrap();
        assert!(snapshot.todos.is_empty());
    }

    #[test]
    fn external_flag_is_stored_and_old_databases_default_to_internal() {
        let mut db = Database::open_in_memory().unwrap();
        let snapshot = db
            .create_todo(CreateTodoInput {
                title: "等待对方回复".to_string(),
                notes: String::new(),
                priority: Priority::Medium,
                due_date: None,
                risk_date: None,
                external: true,
                list_id: INBOX_LIST_ID,
            })
            .unwrap();
        let created = snapshot
            .todos
            .iter()
            .find(|todo| todo.title == "等待对方回复")
            .unwrap()
            .clone();
        assert!(created.external);
        let updated = db
            .update_todo(UpdateTodoInput {
                id: created.id,
                title: created.title.clone(),
                notes: created.notes.clone(),
                priority: created.priority,
                due_date: None,
                risk_date: None,
                external: false,
                list_id: INBOX_LIST_ID,
                depends_on_ids: None,
            })
            .unwrap();
        assert!(
            !updated
                .todos
                .iter()
                .find(|todo| todo.id == created.id)
                .unwrap()
                .external
        );

        // A database from before the flag existed gains the column with false.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.db");
        {
            let mut legacy = Database::open(&path).unwrap();
            legacy.create_todo(create_input("旧任务")).unwrap();
            legacy
                .conn
                .execute_batch(
                    "ALTER TABLE todos DROP COLUMN external;
                     PRAGMA user_version = 5;",
                )
                .unwrap();
        }
        let reopened = Database::open(&path).unwrap();
        let todo = reopened
            .snapshot()
            .unwrap()
            .todos
            .into_iter()
            .find(|todo| todo.title == "旧任务")
            .unwrap();
        assert!(!todo.external);
    }

    #[test]
    fn migrates_legacy_date_only_values_to_minute_precision() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy-dates.db");
        {
            let mut db = Database::open(&path).unwrap();
            let id = db.create_todo(create_input("旧日期任务")).unwrap().todos[0].id;
            db.conn
                .execute(
                    "UPDATE todos SET due_date = '2026-12-10', risk_date = '2026-12-08' \
                     WHERE id = ?1",
                    [id],
                )
                .unwrap();
            db.conn
                .execute_batch(
                    "DROP TABLE task_flow_runs;
                     DROP TABLE task_ai_runs;
                     DROP TABLE task_ai_actions;
                     DROP TABLE task_flows;
                     CREATE TABLE task_ai_actions (
                         todo_id      INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
                         trigger_kind TEXT    NOT NULL CHECK (trigger_kind IN ('risk', 'due')),
                         enabled      INTEGER NOT NULL DEFAULT 0,
                         prompt       TEXT    NOT NULL DEFAULT '',
                         updated_at   INTEGER NOT NULL,
                         PRIMARY KEY (todo_id, trigger_kind)
                     );
                     CREATE TABLE task_ai_runs (
                         id            INTEGER PRIMARY KEY AUTOINCREMENT,
                         todo_id       INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
                         trigger_kind  TEXT    NOT NULL CHECK (trigger_kind IN ('risk', 'due')),
                         source        TEXT    NOT NULL DEFAULT 'trigger' CHECK (source IN ('trigger', 'manual')),
                         scheduled_for TEXT,
                         status        TEXT    NOT NULL DEFAULT 'pending'
                                       CHECK (status IN ('pending', 'running', 'succeeded', 'failed', 'cancelled')),
                         prompt        TEXT    NOT NULL DEFAULT '',
                         result        TEXT    NOT NULL DEFAULT '',
                         error         TEXT    NOT NULL DEFAULT '',
                         agent         TEXT    NOT NULL DEFAULT '',
                         created_at    INTEGER NOT NULL,
                         started_at    INTEGER,
                         finished_at   INTEGER
                     );",
                )
                .unwrap();
            db.conn.pragma_update(None, "user_version", 4).unwrap();
        }

        let db = Database::open(&path).unwrap();
        let todo = &db.snapshot().unwrap().todos[0];
        assert_eq!(todo.due_date.as_deref(), Some("2026-12-10T00:00"));
        assert_eq!(todo.risk_date.as_deref(), Some("2026-12-08T00:00"));
    }

    #[test]
    fn complete_list_finishes_project_tasks_and_ignores_open_prereqs() {
        let mut db = Database::open_in_memory().unwrap();
        let prereq = create_task(&mut db, "跨项目前置");
        let target = db
            .create_todo(CreateTodoInput {
                title: "项目任务".into(),
                notes: String::new(),
                priority: Priority::Medium,
                due_date: None,
                risk_date: None,
                external: false,
                list_id: 2,
            })
            .unwrap()
            .todos
            .into_iter()
            .find(|todo| todo.title == "项目任务")
            .unwrap()
            .id;
        set_dependencies(&mut db, target, vec![prereq]).unwrap();
        let untouched = create_task(&mut db, "默认项目任务");

        let snapshot = db.complete_list(2).unwrap();
        let finished = snapshot
            .todos
            .iter()
            .find(|todo| todo.id == target)
            .unwrap();
        assert!(finished.completed);
        assert!(finished.completed_at.is_some());
        assert!(
            !snapshot
                .todos
                .iter()
                .find(|t| t.id == prereq)
                .unwrap()
                .completed
        );
        assert!(
            !snapshot
                .todos
                .iter()
                .find(|t| t.id == untouched)
                .unwrap()
                .completed
        );

        let completed_at = finished.completed_at;
        let again = db.complete_list(2).unwrap();
        assert_eq!(
            again
                .todos
                .iter()
                .find(|todo| todo.id == target)
                .unwrap()
                .completed_at,
            completed_at
        );
        assert!(db.complete_list(999).is_err());
    }

    #[test]
    fn rejects_invalid_task_input() {
        let mut db = Database::open_in_memory().unwrap();

        assert!(db.create_todo(create_input("   ")).is_err());
        assert!(db
            .create_todo(CreateTodoInput {
                due_date: Some("2026-02-30".into()),
                risk_date: None,
                ..create_input("坏日期")
            })
            .is_err());

        let missing_list = db
            .create_todo(CreateTodoInput {
                external: false,
                list_id: 999,
                ..create_input("不存在的清单")
            })
            .unwrap_err();
        assert!(missing_list.contains("项目不存在"));
        assert!(db.snapshot().unwrap().todos.is_empty());

        let snapshot = db.create_todo(create_input("保留我")).unwrap();
        let id = snapshot.todos[0].id;
        assert!(db
            .update_todo(UpdateTodoInput {
                id,
                title: "  ".into(),
                notes: String::new(),
                priority: Priority::Medium,
                due_date: None,
                risk_date: None,
                external: false,
                list_id: INBOX_LIST_ID,
                depends_on_ids: Some(vec![id]),
            })
            .is_err());
        assert!(db.toggle_todo(9999).is_err());
    }

    #[test]
    fn tasks_without_a_project_fall_back_to_the_default_project() {
        let mut db = Database::open_in_memory().unwrap();
        let snapshot = db
            .create_todo(CreateTodoInput {
                external: false,
                list_id: 0,
                ..create_input("没有选项目")
            })
            .unwrap();
        let created = snapshot.todos.last().unwrap();
        assert_eq!(created.list_id, INBOX_LIST_ID);

        let snapshot = db
            .update_todo(UpdateTodoInput {
                id: created.id,
                title: created.title.clone(),
                notes: created.notes.clone(),
                priority: created.priority,
                due_date: created.due_date.clone(),
                risk_date: None,
                external: false,
                list_id: -3,
                depends_on_ids: None,
            })
            .unwrap();
        assert_eq!(snapshot.todos[0].list_id, INBOX_LIST_ID);
    }

    #[test]
    fn clear_completed_only_removes_finished_tasks() {
        let mut db = Database::open_in_memory().unwrap();
        db.create_todo(create_input("任务一")).unwrap();
        db.create_todo(create_input("任务二")).unwrap();
        db.create_todo(create_input("任务三")).unwrap();
        let snapshot = db.snapshot().unwrap();
        let first = snapshot.todos[0].id;
        let second = snapshot.todos[1].id;

        db.toggle_todo(first).unwrap();
        db.toggle_todo(second).unwrap();

        let snapshot = db.clear_completed().unwrap();
        assert_eq!(snapshot.todos.len(), 1);
        assert!(!snapshot.todos[0].completed);
    }

    #[test]
    fn manages_lists_and_moves_tasks_to_inbox_on_delete() {
        let mut db = Database::open_in_memory().unwrap();

        let snapshot = db
            .create_list(CreateListInput {
                name: "  阅读  ".into(),
                notes: "  我的读书计划  ".into(),
                color: "#c05ddb".into(),
            })
            .unwrap();
        let reading = snapshot.lists.last().unwrap();
        assert_eq!(reading.name, "阅读");
        assert_eq!(reading.notes, "我的读书计划");
        assert_eq!(reading.color, "#C05DDB");
        let reading_id = reading.id;

        let duplicate = db
            .create_list(CreateListInput {
                name: "阅读".into(),
                notes: String::new(),
                color: "#3D9FB8".into(),
            })
            .unwrap_err();
        assert!(duplicate.contains("已存在"));

        let renamed = db
            .update_list(UpdateListInput {
                id: reading_id,
                name: "读书清单".into(),
                notes: "每周读完一本".into(),
                color: "#3D9FB8".into(),
            })
            .unwrap();
        assert_eq!(renamed.lists.last().unwrap().name, "读书清单");
        assert_eq!(renamed.lists.last().unwrap().notes, "每周读完一本");
        assert_eq!(renamed.lists.last().unwrap().color, "#3D9FB8");

        let snapshot = db
            .create_todo(CreateTodoInput {
                external: false,
                list_id: reading_id,
                ..create_input("读完《海风中失落的血色馈赠》")
            })
            .unwrap();
        let task_id = snapshot.todos[0].id;

        assert!(db.delete_list(INBOX_LIST_ID).is_err());
        assert!(db.delete_list(999).is_err());

        let snapshot = db.delete_list(reading_id).unwrap();
        assert!(snapshot.lists.iter().all(|list| list.id != reading_id));
        let moved = snapshot
            .todos
            .iter()
            .find(|todo| todo.id == task_id)
            .unwrap();
        assert_eq!(moved.list_id, INBOX_LIST_ID);
    }

    #[test]
    fn reorders_lists_and_rejects_incomplete_orders() {
        let mut db = Database::open_in_memory().unwrap();
        let snapshot = db
            .create_list(CreateListInput {
                name: "阅读".into(),
                notes: String::new(),
                color: "#C05DDB".into(),
            })
            .unwrap();
        let ids: Vec<i64> = snapshot.lists.iter().map(|list| list.id).collect();
        assert_eq!(ids.len(), 4);
        let baseline = db.revision().unwrap();

        let same = db.reorder_lists(&ids).unwrap();
        assert_eq!(same.lists.iter().map(|l| l.id).collect::<Vec<_>>(), ids);
        assert_eq!(db.revision().unwrap(), baseline);

        let reversed: Vec<i64> = ids.iter().rev().copied().collect();
        let reordered = db.reorder_lists(&reversed).unwrap();
        assert_eq!(
            reordered.lists.iter().map(|l| l.id).collect::<Vec<_>>(),
            reversed
        );
        assert!(db.revision().unwrap() > baseline);

        for invalid in [
            ids[..3].to_vec(),
            vec![ids[0], ids[0], ids[1], ids[2]],
            vec![ids[0], ids[1], ids[2], 999],
        ] {
            let error = db.reorder_lists(&invalid).unwrap_err();
            assert!(error.contains("项目排序无效"), "{error}");
        }

        // A rejected order leaves the stored order untouched.
        let after = db.snapshot().unwrap();
        assert_eq!(
            after.lists.iter().map(|l| l.id).collect::<Vec<_>>(),
            reversed
        );
    }

    #[test]
    fn restores_a_deleted_task_with_undo_semantics() {
        let mut db = Database::open_in_memory().unwrap();
        let snapshot = db
            .create_todo(CreateTodoInput {
                title: "写完发布说明".into(),
                notes: "附上截图".into(),
                priority: Priority::High,
                due_date: Some("2026-12-18".into()),
                risk_date: None,
                external: false,
                list_id: 2,
            })
            .unwrap();
        let original = snapshot.todos[0].clone();
        let undo_payload = || RestoreTodoInput {
            todo: original.clone(),
            depends_on_ids: Vec::new(),
            dependent_ids: Vec::new(),
        };

        db.delete_todo(original.id).unwrap();
        assert!(db.snapshot().unwrap().todos.is_empty());

        let restored = db.restore_todo(undo_payload()).unwrap();
        assert_eq!(restored.todos.len(), 1);
        let task = &restored.todos[0];
        assert_eq!(task.id, original.id);
        assert_eq!(task.title, original.title);
        assert_eq!(task.notes, "附上截图");
        assert_eq!(task.priority, Priority::High);
        assert_eq!(task.due_date.as_deref(), Some("2026-12-18T00:00"));
        assert_eq!(task.list_id, 2);
        assert!(!task.completed);

        // Restoring twice is rejected instead of silently duplicating the task.
        assert!(db.restore_todo(undo_payload()).is_err());

        // A task whose list vanished falls back to the inbox.
        db.delete_list(2).unwrap();
        db.delete_todo(original.id).unwrap();
        let restored = db.restore_todo(undo_payload()).unwrap();
        assert_eq!(restored.todos[0].list_id, INBOX_LIST_ID);
    }

    #[test]
    fn manages_dependencies_and_guards_cycles() {
        let mut db = Database::open_in_memory().unwrap();
        let top = create_task(&mut db, "发布版本");
        let middle = create_task(&mut db, "完成测试");
        let base = create_task(&mut db, "修复登录");

        // Duplicate ids are deduplicated.
        let snapshot = set_dependencies(&mut db, top, vec![middle, middle]).unwrap();
        assert_eq!(edge_pairs(&snapshot.dependencies), vec![(top, middle)]);
        set_dependencies(&mut db, middle, vec![base]).unwrap();

        // base -> top would close the cycle base -> middle -> top -> base.
        let cycle = set_dependencies(&mut db, base, vec![top]).unwrap_err();
        assert!(cycle.contains("循环依赖"), "{cycle}");
        assert_eq!(
            edge_pairs(&db.snapshot().unwrap().dependencies),
            sorted_pairs(vec![(top, middle), (middle, base)]),
            "failed update must not modify stored prerequisites"
        );

        let self_dependency = set_dependencies(&mut db, top, vec![top]).unwrap_err();
        assert!(self_dependency.contains("不能依赖自己"));
        let missing = set_dependencies(&mut db, top, vec![9999]).unwrap_err();
        assert!(missing.contains("前置任务不存在"));

        // Editing fields without `depends_on_ids` leaves prerequisites alone.
        db.update_todo(UpdateTodoInput {
            id: top,
            title: "发布 v1.0".into(),
            notes: "先完成测试再发布".into(),
            priority: Priority::High,
            due_date: None,
            risk_date: None,
            external: false,
            list_id: INBOX_LIST_ID,
            depends_on_ids: None,
        })
        .unwrap();
        assert_eq!(
            edge_pairs(&db.snapshot().unwrap().dependencies),
            sorted_pairs(vec![(top, middle), (middle, base)])
        );

        // Some(vec![]) clears the prerequisites of just that task.
        let snapshot = set_dependencies(&mut db, top, vec![]).unwrap();
        assert_eq!(edge_pairs(&snapshot.dependencies), vec![(middle, base)]);
    }

    #[test]
    fn completion_and_reopen_respect_dependencies() {
        let mut db = Database::open_in_memory().unwrap();
        let top = create_task(&mut db, "发布版本");
        let middle = create_task(&mut db, "完成测试");
        let base = create_task(&mut db, "修复登录");
        set_dependencies(&mut db, top, vec![middle]).unwrap();
        set_dependencies(&mut db, middle, vec![base]).unwrap();

        let top_blocked = db.toggle_todo(top).unwrap_err();
        assert!(
            top_blocked.contains("还有未完成的前置任务：完成测试"),
            "{top_blocked}"
        );
        assert!(
            !db.snapshot()
                .unwrap()
                .todos
                .iter()
                .find(|t| t.id == top)
                .unwrap()
                .completed
        );

        let middle_blocked = db.toggle_todo(middle).unwrap_err();
        assert!(
            middle_blocked.contains("还有未完成的前置任务：修复登录"),
            "{middle_blocked}"
        );

        // Completing in dependency order unlocks the chain.
        db.toggle_todo(base).unwrap();
        db.toggle_todo(middle).unwrap();
        let snapshot = db.toggle_todo(top).unwrap().snapshot;
        assert!(
            snapshot
                .todos
                .iter()
                .find(|t| t.id == top)
                .unwrap()
                .completed
        );
        assert!(snapshot.dependencies.iter().any(|edge| edge.todo_id == top));

        // A completed task cannot gain an incomplete prerequisite afterwards.
        let extra = create_task(&mut db, "补充文档");
        let invalid = set_dependencies(&mut db, top, vec![middle, extra]).unwrap_err();
        assert!(
            invalid.contains("已完成的任务不能依赖未完成的任务：补充文档"),
            "{invalid}"
        );
        assert_eq!(
            edge_pairs(&db.snapshot().unwrap().dependencies),
            sorted_pairs(vec![(top, middle), (middle, base)])
        );

        db.toggle_todo(extra).unwrap();
        let pending = create_task(&mut db, "后续观察");
        let before = set_dependencies(&mut db, pending, vec![top]).unwrap();
        let result = db.toggle_todo(base).unwrap();
        assert_eq!(result.reopened_dependents, 2);
        let snapshot = result.snapshot;
        assert_eq!(snapshot.dependencies, before.dependencies);
        for id in [base, middle, top] {
            let todo = snapshot.todos.iter().find(|t| t.id == id).unwrap();
            assert!(!todo.completed);
            assert_eq!(todo.completed_at, None);
        }
        for id in [extra, pending] {
            let previous = before.todos.iter().find(|t| t.id == id).unwrap();
            let current = snapshot.todos.iter().find(|t| t.id == id).unwrap();
            assert_eq!(current, previous);
        }
        assert!(db.toggle_todo(top).unwrap_err().contains("完成测试"));
    }

    #[test]
    fn undo_restores_exact_completion_states() {
        let mut db = Database::open_in_memory().unwrap();
        let base = create_task(&mut db, "修复登录");
        let middle = create_task(&mut db, "完成测试");
        let top = create_task(&mut db, "发布版本");
        set_dependencies(&mut db, middle, vec![base]).unwrap();
        set_dependencies(&mut db, top, vec![middle]).unwrap();
        for id in [base, middle, top] {
            db.toggle_todo(id).unwrap();
        }
        let before = db.snapshot().unwrap();
        let reopened = db.toggle_todo(base).unwrap();
        assert_eq!(reopened.reopened_dependents, 2);
        assert!(
            !reopened
                .snapshot
                .todos
                .iter()
                .find(|t| t.id == base)
                .unwrap()
                .completed
        );

        let states: Vec<TodoCompletionState> = before
            .todos
            .iter()
            .map(|todo| TodoCompletionState {
                id: todo.id,
                completed: todo.completed,
                completed_at: todo.completed_at,
            })
            .collect();
        let restored = db
            .restore_todo_completion(RestoreCompletionInput { states })
            .unwrap();
        for id in [base, middle, top] {
            let old = before.todos.iter().find(|t| t.id == id).unwrap();
            let new = restored.todos.iter().find(|t| t.id == id).unwrap();
            assert!(new.completed);
            assert_eq!(new.completed_at, old.completed_at);
        }

        // Restoring an invalid combination is rejected atomically.
        let invalid = RestoreCompletionInput {
            states: vec![
                TodoCompletionState {
                    id: base,
                    completed: false,
                    completed_at: None,
                },
                TodoCompletionState {
                    id: middle,
                    completed: true,
                    completed_at: Some(1),
                },
            ],
        };
        let err = db.restore_todo_completion(invalid).unwrap_err();
        assert!(
            err.contains("已完成的任务不能依赖未完成的任务：完成测试"),
            "{err}"
        );
        let unchanged = db.snapshot().unwrap();
        assert!(
            unchanged
                .todos
                .iter()
                .find(|t| t.id == base)
                .unwrap()
                .completed
        );
    }

    #[test]
    fn undo_restores_dependencies_and_filters_invalid_edges() {
        let mut db = Database::open_in_memory().unwrap();
        let top = create_task(&mut db, "发布版本");
        let middle = create_task(&mut db, "完成测试");
        let base = create_task(&mut db, "修复登录");
        set_dependencies(&mut db, middle, vec![base]).unwrap();
        set_dependencies(&mut db, top, vec![middle]).unwrap();

        let middle_todo = db
            .snapshot()
            .unwrap()
            .todos
            .into_iter()
            .find(|todo| todo.id == middle)
            .unwrap();
        let undo_payload = RestoreTodoInput {
            todo: middle_todo,
            depends_on_ids: vec![base],
            dependent_ids: vec![top],
        };

        // Deleting a task cascades every edge touching it.
        let snapshot = db.delete_todo(middle).unwrap();
        assert!(snapshot.dependencies.is_empty());
        assert_eq!(snapshot.todos.len(), 2);

        // Undo restores both the task and the edges in both directions.
        let restored = db.restore_todo(undo_payload.clone()).unwrap();
        assert_eq!(
            edge_pairs(&restored.dependencies),
            sorted_pairs(vec![(middle, base), (top, middle)])
        );
        assert!(db.restore_todo(undo_payload).is_err());

        // A completed task restored as-is drops prerequisites that are still incomplete.
        let done_prerequisite = create_task(&mut db, "写发布说明");
        db.toggle_todo(done_prerequisite).unwrap();
        let done_todo = db
            .snapshot()
            .unwrap()
            .todos
            .into_iter()
            .find(|todo| todo.id == done_prerequisite)
            .unwrap();
        db.delete_todo(done_prerequisite).unwrap();
        let restored = db
            .restore_todo(RestoreTodoInput {
                todo: done_todo,
                depends_on_ids: vec![base], // `base` is still open
                dependent_ids: vec![],
            })
            .unwrap();
        assert!(
            restored
                .todos
                .iter()
                .find(|todo| todo.id == done_prerequisite)
                .unwrap()
                .completed
        );
        assert!(restored
            .dependencies
            .iter()
            .all(|edge| edge.todo_id != done_prerequisite));
        // Existing edges were preserved.
        assert!(restored
            .dependencies
            .iter()
            .any(|edge| edge.todo_id == middle && edge.depends_on_id == base));
    }

    #[test]
    fn clearing_completed_and_deleting_lists_keep_edges_consistent() {
        let mut db = Database::open_in_memory().unwrap();
        let base = create_task(&mut db, "前置任务");
        let dependent = create_task(&mut db, "后续任务");
        set_dependencies(&mut db, dependent, vec![base]).unwrap();

        db.delete_list(INBOX_LIST_ID).unwrap_err();
        let snapshot = db
            .update_todo(UpdateTodoInput {
                id: dependent,
                title: "后续任务".into(),
                notes: String::new(),
                priority: Priority::Medium,
                due_date: None,
                risk_date: None,
                external: false,
                list_id: 2,
                depends_on_ids: None,
            })
            .unwrap();
        assert_eq!(snapshot.dependencies.len(), 1);
        // Moving the task to another list and deleting that list keeps the edge.
        let moved = db.delete_list(2).unwrap();
        assert_eq!(moved.dependencies.len(), 1);

        // Clearing completed prerequisites removes their edges and leaves the
        // open dependent in place.
        db.toggle_todo(base).unwrap();
        let snapshot = db.clear_completed().unwrap();
        assert_eq!(snapshot.todos.len(), 1);
        assert_eq!(snapshot.todos[0].id, dependent);
        assert!(!snapshot.todos[0].completed);
        assert!(snapshot.dependencies.is_empty());
    }

    #[test]
    fn exports_a_consistent_standalone_snapshot() {
        let mut db = Database::open_in_memory().unwrap();
        let base = create_task(&mut db, "同步前置");
        let dependent = create_task(&mut db, "同步后续");
        set_dependencies(&mut db, dependent, vec![base]).unwrap();

        let path = temp_db_path("export");
        db.export_snapshot(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(
            &bytes[..16],
            b"SQLite format 3\0",
            "snapshot is a standalone SQLite file"
        );

        let copy = Database::open(&path).unwrap();
        let snapshot = copy.snapshot().unwrap();
        assert_eq!(snapshot.todos.len(), 2);
        assert_eq!(snapshot.lists.len(), 3);
        assert_eq!(edge_pairs(&snapshot.dependencies), vec![(dependent, base)]);

        // Exporting again overwrites the old snapshot.
        drop(copy);
        drop(db);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn persists_across_reopen() {
        let path = temp_db_path("persist");
        let (base, dependent) = {
            let mut db = Database::open(&path).unwrap();
            let base = create_task(&mut db, "重启后仍在");
            let dependent = create_task(&mut db, "依赖它");
            set_dependencies(&mut db, dependent, vec![base]).unwrap();
            (base, dependent)
        };

        let db = Database::open(&path).unwrap();
        let snapshot = db.snapshot().unwrap();
        assert_eq!(snapshot.lists.len(), 3, "seeding must not run twice");
        assert_eq!(snapshot.todos.len(), 2);
        let base_todo = snapshot
            .todos
            .iter()
            .find(|todo| todo.id == base)
            .expect("restored prerequisite");
        assert_eq!(base_todo.title, "重启后仍在");
        assert_eq!(edge_pairs(&snapshot.dependencies), vec![(dependent, base)]);
        drop(db);

        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn graph_arrow_direction_defaults_and_persists_across_reopen() {
        let path = temp_db_path("arrow-direction");
        {
            let mut db = Database::open(&path).unwrap();
            assert_eq!(
                db.snapshot().unwrap().arrow_direction,
                GraphArrowDirection::Forward
            );
            let snapshot = db
                .set_graph_arrow_direction(GraphArrowDirection::Reverse)
                .unwrap();
            assert_eq!(snapshot.arrow_direction, GraphArrowDirection::Reverse);
        }
        {
            let mut db = Database::open(&path).unwrap();
            assert_eq!(
                db.snapshot().unwrap().arrow_direction,
                GraphArrowDirection::Reverse
            );
            // Re-applying the same value is a no-op that keeps the revision.
            let revision = db.revision().unwrap();
            db.set_graph_arrow_direction(GraphArrowDirection::Reverse)
                .unwrap();
            assert_eq!(db.revision().unwrap(), revision);
            // Changing it advances the revision so backups pick it up.
            let snapshot = db
                .set_graph_arrow_direction(GraphArrowDirection::Forward)
                .unwrap();
            assert_eq!(snapshot.arrow_direction, GraphArrowDirection::Forward);
            assert!(db.revision().unwrap() > revision);
        }
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn ai_actions_save_validate_and_cancel_pending_runs() {
        let mut db = Database::open_in_memory().unwrap();
        let task_id = create_task(&mut db, "AI 动作任务");
        let snapshot = db
            .save_task_ai_actions(SaveTaskAiActionsInput {
                todo_id: task_id,
                risk: TaskAiActionInput {
                    enabled: true,
                    prompt: " 分析风险 ".into(),
                },
                due: TaskAiActionInput {
                    enabled: false,
                    prompt: "".into(),
                },
            })
            .unwrap();
        assert_eq!(snapshot.ai_actions.len(), 2);
        let risk = snapshot
            .ai_actions
            .iter()
            .find(|action| action.todo_id == task_id && action.trigger == AiTrigger::Risk)
            .unwrap();
        assert!(risk.enabled);
        assert_eq!(risk.prompt, "分析风险");

        let run = db
            .create_ai_run(
                task_id,
                AiTrigger::Risk,
                AiRunSource::Trigger,
                Some("2026-12-18T18:00"),
                "分析风险".into(),
            )
            .unwrap()
            .expect("first trigger creates run");
        assert_eq!(run.status, AiRunStatus::Pending);
        assert_eq!(run.target_kind, AiRunTarget::Task);
        assert!(db
            .create_ai_run(
                task_id,
                AiTrigger::Risk,
                AiRunSource::Trigger,
                Some("2026-12-18T18:00"),
                "分析风险".into(),
            )
            .unwrap()
            .is_none());

        db.save_task_ai_actions(SaveTaskAiActionsInput {
            todo_id: task_id,
            risk: TaskAiActionInput {
                enabled: false,
                prompt: "分析风险".into(),
            },
            due: TaskAiActionInput::default(),
        })
        .unwrap();
        let snapshot = db.snapshot().unwrap();
        assert_eq!(snapshot.ai_runs[0].status, AiRunStatus::Cancelled);

        let invalid = db.save_task_ai_action(
            task_id,
            AiTrigger::Due,
            TaskAiActionInput {
                enabled: true,
                prompt: "   ".into(),
            },
        );
        assert!(invalid.is_err());
        assert!(db
            .save_task_ai_action(
                task_id,
                AiTrigger::Repeat,
                TaskAiActionInput {
                    enabled: true,
                    prompt: "旧触发器".into(),
                },
            )
            .is_err());
    }

    fn flow_with_two_ai_steps() -> TaskFlow {
        use super_todo_core::{starter_flow, FlowEdge, FlowNode, FlowNodeType, StepAiAction, StepAiTrigger};
        let mut flow = starter_flow("第一步", "s1");
        // Replace the default s1 -> end edge with s1 -> s2 -> end.
        flow.edges.retain(|edge| edge.id != "e2");
        flow.nodes.push(FlowNode::new("s2", FlowNodeType::Step, "第二步", 500.0, 232.0));
        flow.edges.push(FlowEdge {
            id: "e2".into(),
            from: "s1".into(),
            port: "out".into(),
            to: "s2".into(),
            label: String::new(),
            loop_edge: false,
            bends: Vec::new(),
            auto_routed: false,
        });
        flow.edges.push(FlowEdge {
            id: "e3".into(),
            from: "s2".into(),
            port: "out".into(),
            to: "end".into(),
            label: String::new(),
            loop_edge: false,
            bends: Vec::new(),
            auto_routed: false,
        });
        flow.node_mut("s1").unwrap().ai = Some(StepAiAction {
            enabled: true,
            trigger: StepAiTrigger::Enter,
            prompt: "进入第一步时处理".into(),
            auto_complete: false,
        });
        flow.node_mut("s2").unwrap().ai = Some(StepAiAction {
            enabled: true,
            trigger: StepAiTrigger::Enter,
            prompt: "进入第二步时总结".into(),
            auto_complete: false,
        });
        flow
    }

    #[test]
    fn flow_trigger_starts_runs_and_step_events_create_ai_runs() {
        let mut db = Database::open_in_memory().unwrap();
        let task_id = create_task(&mut db, "流程触发任务");
        let snapshot = db
            .save_task_flow(TaskFlowInput {
                todo_id: task_id,
                mode: ProgressMode::Steps,
                manual_progress: 0,
                flow: flow_with_two_ai_steps(),
                trigger: FlowTrigger {
                    enabled: true,
                    start_at: Some("2026-12-18T09:00".into()),
                    repeat: Some(FlowRepeat {
                        interval_minutes: 30,
                        end_at: Some("2026-12-18T18:00".into()),
                    }),
                },
            })
            .unwrap();
        let record = snapshot.flows.iter().find(|r| r.todo_id == task_id).unwrap();
        assert!(record.trigger.enabled);
        assert_eq!(record.trigger.start_at.as_deref(), Some("2026-12-18T09:00"));
        assert_eq!(
            record.trigger.repeat.as_ref().map(|r| r.interval_minutes),
            Some(30)
        );

        assert!(db.start_flow_run_at(task_id, "2026-12-18T09:00").unwrap());
        assert!(!db.start_flow_run_at(task_id, "2026-12-18T09:00").unwrap());
        let snapshot = db.snapshot().unwrap();
        assert_eq!(snapshot.flow_runs.len(), 1);
        let run = snapshot.flow_runs[0].clone();
        assert_eq!(run.status, FlowRunStatus::Waiting);
        assert_eq!(run.state.current.as_deref(), Some("s1"));
        let enter_run = snapshot
            .ai_runs
            .iter()
            .find(|item| item.target_kind == AiRunTarget::Step)
            .expect("enter event creates a step AI run");
        assert_eq!(enter_run.flow_run_id, Some(run.id));
        assert_eq!(enter_run.step_id.as_deref(), Some("s1"));
        assert_eq!(enter_run.trigger, AiTrigger::Enter);
        assert_eq!(enter_run.source, AiRunSource::Trigger);
        assert_eq!(enter_run.prompt, "进入第一步时处理");

        // Overlapping slot is recorded as skipped instead of starting a second instance.
        assert!(db.start_flow_run_at(task_id, "2026-12-18T09:30").unwrap());
        let snapshot = db.snapshot().unwrap();
        assert_eq!(snapshot.flow_runs.len(), 2);
        assert_eq!(snapshot.flow_runs[1].status, FlowRunStatus::Skipped);
        assert_eq!(
            snapshot.flow_runs[1].scheduled_for.as_deref(),
            Some("2026-12-18T09:30")
        );

        // Completing s1 advances to s2, which triggers s2's AI action on entry.
        let snapshot = db.complete_flow_step(run.id, "s1").unwrap();
        let updated = snapshot.flow_runs.iter().find(|r| r.id == run.id).unwrap();
        assert_eq!(updated.status, FlowRunStatus::Waiting);
        assert_eq!(updated.state.current.as_deref(), Some("s2"));
        let step_runs: Vec<_> = snapshot
            .ai_runs
            .iter()
            .filter(|item| item.target_kind == AiRunTarget::Step && item.flow_run_id == Some(run.id))
            .collect();
        assert_eq!(step_runs.len(), 2);
        let s2_run = step_runs
            .iter()
            .find(|item| item.step_id.as_deref() == Some("s2"))
            .expect("entering s2 creates its step AI run");
        assert_eq!(s2_run.trigger, AiTrigger::Enter);
        assert_eq!(s2_run.prompt, "进入第二步时总结");

        // Completing s2 finishes the instance without another AI run.
        let snapshot = db.complete_flow_step(run.id, "s2").unwrap();
        let updated = snapshot.flow_runs.iter().find(|r| r.id == run.id).unwrap();
        assert_eq!(updated.status, FlowRunStatus::Completed);
        assert_eq!(
            snapshot
                .ai_runs
                .iter()
                .filter(|item| item.target_kind == AiRunTarget::Step && item.flow_run_id == Some(run.id))
                .count(),
            2
        );

        // A new slot can start a fresh instance once the previous one completed.
        assert!(db.start_flow_run_at(task_id, "2026-12-18T10:00").unwrap());
        let snapshot = db.snapshot().unwrap();
        let new_run = snapshot.flow_runs.last().unwrap();
        assert_eq!(new_run.status, FlowRunStatus::Waiting);
        assert_eq!(new_run.state.current.as_deref(), Some("s1"));
        assert_eq!(
            snapshot
                .ai_runs
                .iter()
                .filter(|item| item.flow_run_id == Some(new_run.id))
                .count(),
            1
        );
    }

    #[test]
    fn flow_branch_choice_and_failure_record_step_events() {
        use super_todo_core::{starter_flow, FlowBranch, FlowEdge, FlowNode, FlowNodeType, StepAiAction, StepAiTrigger};
        let mut db = Database::open_in_memory().unwrap();
        let task_id = create_task(&mut db, "分支流程");
        let mut flow = starter_flow("判断前", "s1");
        flow.edges.retain(|edge| edge.id != "e2");
        flow.nodes.push(FlowNode {
            id: "d1".into(),
            node_type: FlowNodeType::Decision,
            description: "是否需要升级？".into(),
            done: false,
            x: 500.0,
            y: 232.0,
            w: None,
            h: None,
            branches: vec![
                FlowBranch { id: "b1".into(), description: "是".into() },
                FlowBranch { id: "b2".into(), description: "否".into() },
            ],
            ai: None,
        });
        flow.nodes.push(FlowNode::new("s2", FlowNodeType::Step, "升级给负责人", 740.0, 120.0));
        flow.nodes.push(FlowNode::new("s3", FlowNodeType::Step, "发布结果", 740.0, 360.0));
        flow.edges.extend([
            FlowEdge { id: "e2".into(), from: "s1".into(), port: "out".into(), to: "d1".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e3".into(), from: "d1".into(), port: "b1".into(), to: "s2".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e4".into(), from: "d1".into(), port: "b2".into(), to: "s3".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e5".into(), from: "s2".into(), port: "out".into(), to: "end".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
            FlowEdge { id: "e6".into(), from: "s3".into(), port: "out".into(), to: "end".into(), label: String::new(), loop_edge: false, bends: Vec::new(), auto_routed: false },
        ]);
        flow.node_mut("s3").unwrap().ai = Some(StepAiAction {
            enabled: true,
            trigger: StepAiTrigger::Enter,
            prompt: "发布失败时分析原因".into(),
            auto_complete: false,
        });
        db.save_task_flow(TaskFlowInput {
            todo_id: task_id,
            mode: ProgressMode::Steps,
            manual_progress: 0,
            flow,
            trigger: FlowTrigger::default(),
        })
        .unwrap();
        let snapshot = db.run_task_flow(task_id).unwrap();
        let run_id = snapshot.flow_runs[0].id;
        assert!(db.run_task_flow(task_id).is_err(), "manual overlap is rejected");
        let snapshot = db.complete_flow_step(run_id, "s1").unwrap();
        let run = &snapshot.flow_runs[0];
        assert_eq!(run.status, FlowRunStatus::WaitingDecision);
        assert_eq!(run.state.current.as_deref(), Some("d1"));

        let snapshot = db.choose_flow_branch(run_id, "d1", "b2").unwrap();
        let run = &snapshot.flow_runs[0];
        assert_eq!(run.status, FlowRunStatus::Waiting);
        assert_eq!(run.state.current.as_deref(), Some("s3"));
        assert!(snapshot
            .ai_runs
            .iter()
            .any(|item| item.target_kind == AiRunTarget::Step
                && item.trigger == AiTrigger::Enter
                && item.step_id.as_deref() == Some("s3")));
        let snapshot = db.fail_flow_step(run_id, "s3").unwrap();
        let run = &snapshot.flow_runs[0];
        assert_eq!(run.status, FlowRunStatus::Failed);
        assert_eq!(
            snapshot
                .ai_runs
                .iter()
                .filter(|item| item.target_kind == AiRunTarget::Step
                    && item.step_id.as_deref() == Some("s3"))
                .count(),
            1
        );
    }

    #[test]
    fn step_ai_runs_on_enter_and_auto_complete_advances_the_flow() {
        use super_todo_core::{starter_flow, StepAiAction, StepAiTrigger};
        let mut db = Database::open_in_memory().unwrap();
        let task_id = create_task(&mut db, "自动完成流程");
        let mut flow = starter_flow("自动步骤", "s1");
        flow.node_mut("s1").unwrap().ai = Some(StepAiAction {
            enabled: true,
            trigger: StepAiTrigger::Enter,
            prompt: "整理结论".into(),
            auto_complete: true,
        });
        db.save_task_flow(TaskFlowInput {
            todo_id: task_id,
            mode: ProgressMode::Steps,
            manual_progress: 0,
            flow,
            trigger: FlowTrigger::default(),
        })
        .unwrap();
        let snapshot = db.run_task_flow(task_id).unwrap();
        let flow_run_id = snapshot.flow_runs[0].id;
        let step_run = snapshot
            .ai_runs
            .iter()
            .find(|item| item.target_kind == AiRunTarget::Step)
            .cloned()
            .expect("entering the step creates its AI run");
        assert_eq!(step_run.trigger, AiTrigger::Enter);
        assert_eq!(step_run.source, AiRunSource::Trigger);
        assert_eq!(step_run.flow_run_id, Some(flow_run_id));
        assert_eq!(step_run.prompt, "整理结论");
        db.claim_ai_run(step_run.id, "codex").unwrap();
        db.finish_ai_run(
            step_run.id,
            AiRunStatus::Succeeded,
            "已完成整理".into(),
            String::new(),
            Some("codex"),
        )
        .unwrap();
        let snapshot = db.snapshot().unwrap();
        let run = snapshot.flow_runs.iter().find(|r| r.id == flow_run_id).unwrap();
        assert_eq!(run.status, FlowRunStatus::Completed);
        assert!(run.step_state("s1").unwrap().auto_completed);
    }

    #[test]
    fn completing_task_cancels_active_flow_run_and_pending_ai_runs() {
        let mut db = Database::open_in_memory().unwrap();
        let task_id = create_task(&mut db, "完成后停止流程");
        db.save_task_flow(TaskFlowInput {
            todo_id: task_id,
            mode: ProgressMode::Steps,
            manual_progress: 0,
            flow: flow_with_two_ai_steps(),
            trigger: FlowTrigger {
                enabled: true,
                start_at: Some("2026-12-18T09:00".into()),
                repeat: None,
            },
        })
        .unwrap();
        db.start_flow_run_at(task_id, "2026-12-18T09:00").unwrap();
        let pending_id = db.snapshot().unwrap().ai_runs[0].id;
        let snapshot = db.toggle_todo(task_id).unwrap().snapshot;
        let run = snapshot.flow_runs.iter().find(|r| r.todo_id == task_id).unwrap();
        assert_eq!(run.status, FlowRunStatus::Cancelled);
        assert_eq!(
            snapshot
                .ai_runs
                .iter()
                .find(|item| item.id == pending_id)
                .unwrap()
                .status,
            AiRunStatus::Cancelled
        );
        // A completed task does not start new instances from trigger slots.
        assert!(!db.start_flow_run_at(task_id, "2026-12-19T09:00").unwrap());
    }

    #[test]
    fn migration_to_flow_trigger_schema_preserves_actions_and_runs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v12-migration.db");
        {
            let mut db = Database::open(&path).unwrap();
            let task_id = create_task(&mut db, "迁移任务");
            db.conn
                .execute_batch(&format!(
                    "DROP TABLE task_flow_runs;
                     DROP TABLE task_ai_runs;
                     DROP TABLE task_ai_actions;
                     DROP TABLE task_flows;
                     CREATE TABLE task_flows (
                         todo_id          INTEGER PRIMARY KEY REFERENCES todos(id) ON DELETE CASCADE,
                         mode             TEXT    NOT NULL DEFAULT 'manual' CHECK (mode IN ('manual', 'steps')),
                         manual_progress  INTEGER NOT NULL DEFAULT 0,
                         flow_json        TEXT    NOT NULL DEFAULT '{{}}',
                         updated_at       INTEGER NOT NULL
                     );
                     CREATE TABLE task_ai_actions (
                         todo_id          INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
                         trigger_kind     TEXT    NOT NULL CHECK (trigger_kind IN ('risk', 'due', 'repeat', 'step')),
                         enabled          INTEGER NOT NULL DEFAULT 0,
                         prompt           TEXT    NOT NULL DEFAULT '',
                         repeat_start     TEXT,
                         repeat_end       TEXT,
                         interval_minutes INTEGER,
                         updated_at       INTEGER NOT NULL,
                         PRIMARY KEY (todo_id, trigger_kind)
                     );
                     CREATE TABLE task_ai_runs (
                         id            INTEGER PRIMARY KEY AUTOINCREMENT,
                         todo_id       INTEGER NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
                         trigger_kind  TEXT    NOT NULL CHECK (trigger_kind IN ('risk', 'due', 'repeat', 'step')),
                         source        TEXT    NOT NULL DEFAULT 'trigger' CHECK (source IN ('trigger', 'manual')),
                         scheduled_for TEXT,
                         status        TEXT    NOT NULL DEFAULT 'pending'
                                       CHECK (status IN ('pending', 'running', 'succeeded', 'failed', 'cancelled')),
                         prompt        TEXT    NOT NULL DEFAULT '',
                         result        TEXT    NOT NULL DEFAULT '',
                         error         TEXT    NOT NULL DEFAULT '',
                         agent         TEXT    NOT NULL DEFAULT '',
                         created_at    INTEGER NOT NULL,
                         started_at    INTEGER,
                         finished_at   INTEGER
                     );
                     INSERT INTO task_ai_actions
                         (todo_id, trigger_kind, enabled, prompt, repeat_start, repeat_end, interval_minutes, updated_at)
                     VALUES
                         ({task_id}, 'risk', 1, '旧风险动作', NULL, NULL, NULL, 1),
                         ({task_id}, 'repeat', 1, '旧重复动作', '2026-12-18T09:00', '2026-12-18T18:00', 30, 1);
                     INSERT INTO task_ai_runs
                         (todo_id, trigger_kind, source, scheduled_for, status, prompt, created_at)
                     VALUES
                         ({task_id}, 'risk', 'trigger', '2026-12-18T18:00', 'pending', '旧风险动作', 1),
                         ({task_id}, 'repeat', 'trigger', '2026-12-18T09:30', 'succeeded', '旧重复动作', 2),
                         ({task_id}, 'step', 'manual', NULL, 'succeeded', '旧步骤动作', 3);
                     PRAGMA user_version = 11;"
                ))
                .unwrap();
        }
        let mut db = Database::open(&path).unwrap();
        let snapshot = db.snapshot().unwrap();
        assert_eq!(snapshot.ai_actions.len(), 1);
        assert_eq!(snapshot.ai_actions[0].trigger, AiTrigger::Risk);
        assert_eq!(snapshot.ai_actions[0].prompt, "旧风险动作");

        let record = snapshot.flows.iter().find(|r| r.todo_id == snapshot.todos[0].id).unwrap();
        assert!(record.trigger.enabled);
        assert_eq!(record.trigger.start_at.as_deref(), Some("2026-12-18T09:00"));
        assert_eq!(record.trigger.repeat.as_ref().unwrap().interval_minutes, 30);
        assert_eq!(
            record.trigger.repeat.as_ref().unwrap().end_at.as_deref(),
            Some("2026-12-18T18:00")
        );
        let ai_step = record
            .flow
            .step_nodes()
            .find(|node| node.ai.as_ref().is_some_and(|ai| ai.enabled))
            .expect("legacy repeat prompt became a flow step AI action");
        assert_eq!(ai_step.ai.as_ref().unwrap().prompt, "旧重复动作");

        assert_eq!(snapshot.ai_runs.len(), 3);
        let legacy_repeat = snapshot.ai_runs.iter().find(|run| run.trigger == AiTrigger::Repeat).unwrap();
        assert_eq!(legacy_repeat.target_kind, AiRunTarget::Task);
        let legacy_step = snapshot.ai_runs.iter().find(|run| run.prompt == "旧步骤动作").unwrap();
        assert_eq!(legacy_step.target_kind, AiRunTarget::Step);
        assert_eq!(legacy_step.trigger, AiTrigger::Manual);
        assert!(legacy_step.flow_run_id.is_none());

        // The migrated trigger can start a flow run with the migrated step AI.
        assert!(db.start_flow_run_at(snapshot.todos[0].id, "2026-12-18T10:00").unwrap());
        let after = db.snapshot().unwrap();
        assert_eq!(after.flow_runs.len(), 1);
        assert!(after.ai_runs.iter().any(|run| {
            run.target_kind == AiRunTarget::Step
                && run.flow_run_id == Some(after.flow_runs[0].id)
                && run.prompt == "旧重复动作"
        }));
    }

    #[test]
    fn ai_runs_claim_finish_and_cascade_with_task() {
        let mut db = Database::open_in_memory().unwrap();
        let task_id = create_task(&mut db, "执行任务");
        db.save_task_ai_action(
            task_id,
            AiTrigger::Due,
            TaskAiActionInput {
                enabled: true,
                prompt: "总结任务".into(),
            },
        )
        .unwrap();
        let run = db
            .create_ai_run(
                task_id,
                AiTrigger::Due,
                AiRunSource::Trigger,
                Some("2026-12-20T09:00"),
                "总结任务".into(),
            )
            .unwrap()
            .unwrap();
        let claimed = db.claim_ai_run(run.id, "codex").unwrap();
        assert_eq!(claimed.status, AiRunStatus::Running);
        assert_eq!(claimed.agent, "codex");
        assert!(db.claim_ai_run(run.id, "other").is_err());

        assert!(db
            .finish_ai_run(
                run.id,
                AiRunStatus::Succeeded,
                "   ".into(),
                String::new(),
                Some("codex"),
            )
            .is_err());
        let finished = db
            .finish_ai_run(
                run.id,
                AiRunStatus::Succeeded,
                "已完成总结".into(),
                String::new(),
                Some("codex"),
            )
            .unwrap();
        assert_eq!(finished.status, AiRunStatus::Succeeded);
        assert_eq!(finished.result, "已完成总结");
        assert!(finished.finished_at.is_some());
        let snapshot = db.snapshot().unwrap();
        assert_eq!(snapshot.ai_runs[0].result, "已完成总结");

        // Manual runs bypass trigger deduplication and can be created freely.
        let manual1 = db
            .create_ai_run(task_id, AiTrigger::Due, AiRunSource::Manual, None, "总结任务".into())
            .unwrap();
        let manual2 = db
            .create_ai_run(task_id, AiTrigger::Due, AiRunSource::Manual, None, "总结任务".into())
            .unwrap();
        assert!(manual1.is_some() && manual2.is_some());
        assert!(db.cancel_ai_run(manual1.unwrap().id).is_ok());

        db.delete_todo(task_id).unwrap();
        let snapshot = db.snapshot().unwrap();
        assert!(snapshot.ai_actions.is_empty());
        assert!(snapshot.ai_runs.is_empty());
    }

    #[test]
    fn task_flow_persists_and_cascades_on_delete() {
        use super_todo_core::{starter_flow, FlowBranch, FlowEdge, FlowNode, FlowNodeType, ProgressMode};
        let mut db = Database::open_in_memory().unwrap();
        let task_id = create_task(&mut db, "流程任务");
        let mut flow = starter_flow("第一步", "s1");
        flow.nodes.push(FlowNode {
            id: "d1".into(),
            node_type: FlowNodeType::Decision,
            description: "判断条件".into(),
            done: false,
            x: 500.0,
            y: 232.0,
            w: Some(220.0),
            h: None,
            branches: vec![
                FlowBranch { id: "b1".into(), description: "通过".into() },
                FlowBranch { id: "b2".into(), description: "重试".into() },
            ],
            ai: None,
        });
        flow.edges.push(FlowEdge {
            id: "e3".into(),
            from: "s1".into(),
            port: "out".into(),
            to: "d1".into(),
            label: String::new(),
            loop_edge: false,
            bends: Vec::new(),
            auto_routed: false,
        });
        flow.edges.push(FlowEdge {
            id: "e4".into(),
            from: "d1".into(),
            port: "b2".into(),
            to: "s1".into(),
            label: "重新执行".into(),
            loop_edge: true,
            bends: Vec::new(),
            auto_routed: false,
        });
        let snapshot = db
            .save_task_flow(TaskFlowInput {
                todo_id: task_id,
                mode: ProgressMode::Steps,
                manual_progress: 77,
                flow: flow.clone(),
                trigger: FlowTrigger {
                    enabled: true,
                    start_at: Some("2026-12-20T09:00".into()),
                    repeat: Some(FlowRepeat {
                        interval_minutes: 60,
                        end_at: None,
                    }),
                },
            })
            .unwrap();
        let record = snapshot.flows.iter().find(|r| r.todo_id == task_id).unwrap();
        assert_eq!(record.mode, ProgressMode::Steps);
        assert_eq!(record.progress(), 0);
        assert_eq!(record.flow.nodes.len(), 4);
        assert_eq!(record.flow.edges.len(), 4);
        assert_eq!(record.flow.node("d1").unwrap().w, Some(220.0));
        assert!(record.flow.edges.iter().any(|e| e.loop_edge));
        assert!(record.trigger.enabled);
        assert_eq!(record.trigger.repeat.as_ref().unwrap().interval_minutes, 60);

        db.delete_todo(task_id).unwrap();
        let snapshot = db.snapshot().unwrap();
        assert!(snapshot.flows.is_empty());
        assert!(snapshot.flow_runs.is_empty());
    }
}
