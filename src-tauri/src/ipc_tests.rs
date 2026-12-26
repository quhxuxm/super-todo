//! End-to-end IPC smoke test using Tauri's mock runtime.
//!
//! These tests send JSON requests through Tauri's real command router (the
//! same `generate_handler!` list used by the app) and assert the responses.
//! This exercises the exact camelCase field names, command names and error
//! strings that the Dioxus frontend and `bridge.js` rely on, without needing a
//! window server or a GitHub token.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY,
};
use tauri::webview::InvokeRequest;
use tauri::{Context, Manager, WebviewWindow, WebviewWindowBuilder};
use tauri_utils::acl::ExecutionContext;

use super::*;

fn temp_state_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "super-todo-ipc-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ipc(webview: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    let body = if args.is_null() {
        InvokeBody::default()
    } else {
        InvokeBody::Json(args)
    };
    get_ipc_response(
        webview,
        InvokeRequest {
            cmd: cmd.to_string(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            // Tauri serves the app from `http://tauri.localhost` on Windows and
            // from `tauri://localhost` on the other desktop platforms.
            url: if cfg!(windows) {
                "http://tauri.localhost"
            } else {
                "tauri://localhost"
            }
            .parse()
            .unwrap(),
            body,
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        },
    )
    .map(|body| body.deserialize::<Value>().expect("command returned JSON"))
}

fn find_todo(snapshot: &Value, id: i64) -> Value {
    snapshot["todos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|todo| todo["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("todo {id} missing from snapshot"))
}

#[test]
fn tauri_ipc_smoke_test() {
    let dir = temp_state_dir("smoke");
    let setup_dir = dir.clone();

    // The mock context starts with an empty ACL. Allow the app's own commands
    // for local origins, mirroring the real capability setup.
    let mut context: Context<MockRuntime> = mock_context(noop_assets());
    for command in [
        "bootstrap",
        "create_todo",
        "update_todo",
        "toggle_todo",
        "delete_todo",
        "restore_todo",
        "restore_todo_completion",
        "clear_completed",
        "create_list",
        "update_list",
        "reorder_lists",
        "complete_list",
        "delete_list",
        "github_sync_get_settings",
        "github_sync_save_settings",
        "github_sync_now",
        "set_graph_arrow_direction",
        "sqlite_get_location",
        "sqlite_save_location",
        "update_get_download_location",
        "update_save_download_location",
        "save_task_ai_actions",
        "run_task_ai_action",
        "ai_detect_agents",
        "ai_list_models",
        "ai_list_all_models",
        "ai_get_agent_settings",
        "ai_save_agent_settings",
    ] {
        context
            .runtime_authority_mut()
            .__allow_command(command.to_string(), ExecutionContext::Local);
    }

    let app = mock_builder()
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            create_todo,
            update_todo,
            toggle_todo,
            delete_todo,
            restore_todo,
            restore_todo_completion,
            clear_completed,
            create_list,
            update_list,
            reorder_lists,
            complete_list,
            delete_list,
            github_sync_get_settings,
            github_sync_save_settings,
            github_sync_now,
            set_graph_arrow_direction,
            sqlite_get_location,
            sqlite_save_location,
            updater::update_get_download_location,
            updater::update_save_download_location,
            save_task_ai_actions,
            run_task_ai_action,
            ai_detect_agents,
            ai_list_models,
            ai_list_all_models,
            ai_get_agent_settings,
            ai_save_agent_settings
        ])
        .build(context)
        .expect("mock app builds");

    // The `setup` hook only runs when the event loop starts, so register the
    // test state directly on the built app before sending IPC requests.
    let database = Database::open(setup_dir.join("super-todo.db")).expect("open test database");
    let sync = GithubSyncStore::new(GithubSyncStore::config_path(&setup_dir));
    let settings_path = storage::AppSettings::config_path(&setup_dir);
    app.manage(AppState {
        db: Arc::new(Mutex::new(database)),
        sync: Mutex::new(sync),
        sync_gate: tokio::sync::Mutex::new(()),
        data_dir: setup_dir.clone(),
        default_data_dir: setup_dir.clone(),
        default_update_download_dir: setup_dir.join("default-update-packages"),
        settings: Mutex::new(storage::AppSettings::load(settings_path)),
        app_handle: None,
        mcp: Mutex::new(McpRuntime {
            port: 0,
            cancel: None,
        }),
    });

    let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .expect("mock webview builds");

    // 1. bootstrap returns seeded lists and empty collections.
    let snapshot = ipc(&webview, "bootstrap", Value::Null).expect("bootstrap");
    assert_eq!(snapshot["lists"].as_array().unwrap().len(), 3);
    assert_eq!(snapshot["todos"].as_array().unwrap().len(), 0);
    assert_eq!(snapshot["dependencies"].as_array().unwrap().len(), 0);
    assert_eq!(snapshot["arrowDirection"], json!("forward"));
    let changed = ipc(
        &webview,
        "set_graph_arrow_direction",
        json!({ "direction": "reverse" }),
    )
    .expect("set arrow direction");
    assert_eq!(changed["arrowDirection"], json!("reverse"));
    assert_eq!(
        ipc(&webview, "bootstrap", Value::Null).unwrap()["arrowDirection"],
        json!("reverse")
    );
    assert!(ipc(
        &webview,
        "set_graph_arrow_direction",
        json!({ "direction": "diagonal" })
    )
    .is_err());
    ipc(
        &webview,
        "set_graph_arrow_direction",
        json!({ "direction": "forward" }),
    )
    .expect("restore default arrow direction");

    // 2. create_todo trims input and returns a full snapshot.
    let created = ipc(
        &webview,
        "create_todo",
        json!({
            "input": {
                "title": "  Tauri IPC smoke test  ",
                "notes": "smoke",
                "priority": "high",
                "dueDate": "2026-12-16",
                "listId": 2
            }
        }),
    )
    .expect("create_todo");
    let smoke = created["todos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|todo| todo["title"] == "Tauri IPC smoke test")
        .cloned()
        .expect("created task present");
    let smoke_id = smoke["id"].as_i64().unwrap();
    assert_eq!(smoke["listId"], 2);
    assert_eq!(smoke["priority"], "high");
    assert_eq!(smoke["completed"], false);

    let prereq_created = ipc(
        &webview,
        "create_todo",
        json!({
            "input": {
                "title": "前置任务",
                "notes": "",
                "priority": "medium",
                "dueDate": null,
                "listId": 1
            }
        }),
    )
    .expect("create prerequisite");
    let prereq_id = prereq_created["todos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|todo| todo["title"] == "前置任务")
        .unwrap()["id"]
        .as_i64()
        .unwrap();

    // 3. update_todo accepts dependsOnIds and returns dependency edges.
    let updated = ipc(
        &webview,
        "update_todo",
        json!({
            "input": {
                "id": smoke_id,
                "title": "Tauri IPC smoke test",
                "notes": "smoke",
                "priority": "high",
                "dueDate": "2026-12-16",
                "listId": 2,
                "dependsOnIds": [prereq_id]
            }
        }),
    )
    .expect("update_todo with dependency");
    assert_eq!(
        updated["dependencies"],
        json!([{ "todoId": smoke_id, "dependsOnId": prereq_id }])
    );

    // 4. Dependency guard errors travel back through IPC as readable strings.
    let blocked = ipc(&webview, "toggle_todo", json!({ "id": smoke_id }))
        .expect_err("completing a blocked task must fail");
    assert!(
        blocked
            .to_string()
            .contains("还有未完成的前置任务：前置任务"),
        "{blocked}"
    );

    ipc(&webview, "toggle_todo", json!({ "id": prereq_id })).expect("complete prerequisite");
    let completed =
        ipc(&webview, "toggle_todo", json!({ "id": smoke_id })).expect("complete unlocked task");
    assert_eq!(find_todo(&completed, smoke_id)["completed"], true);

    // 5. A completed task cannot gain an incomplete prerequisite.
    let extra_created = ipc(
        &webview,
        "create_todo",
        json!({
            "input": {
                "title": "额外任务",
                "notes": "",
                "priority": "medium",
                "dueDate": null,
                "listId": 1
            }
        }),
    )
    .expect("create extra task");
    let extra_id = extra_created["todos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|todo| todo["title"] == "额外任务")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let invalid_dependency = ipc(
        &webview,
        "update_todo",
        json!({
            "input": {
                "id": smoke_id,
                "title": "Tauri IPC smoke test",
                "notes": "smoke",
                "priority": "high",
                "dueDate": "2026-12-16",
                "listId": 2,
                "dependsOnIds": [prereq_id, extra_id]
            }
        }),
    )
    .expect_err("completed task must not depend on an open task");
    assert!(
        invalid_dependency
            .to_string()
            .contains("已完成的任务不能依赖未完成的任务：额外任务"),
        "{invalid_dependency}"
    );

    // 6. List commands round-trip.
    let with_list = ipc(
        &webview,
        "create_list",
        json!({ "input": { "name": "IPC 清单", "color": "#3d9fb8" } }),
    )
    .expect("create_list");
    let list = with_list["lists"]
        .as_array()
        .unwrap()
        .iter()
        .find(|list| list["name"] == "IPC 清单")
        .cloned()
        .expect("created list");
    let list_id = list["id"].as_i64().unwrap();
    assert_eq!(list["color"], "#3D9FB8");

    let renamed = ipc(
        &webview,
        "update_list",
        json!({
            "input": { "id": list_id, "name": "IPC 重命名", "color": "#3d9fb8" }
        }),
    )
    .expect("update_list");
    assert!(renamed["lists"]
        .as_array()
        .unwrap()
        .iter()
        .any(|list| list["id"] == list_id && list["name"] == "IPC 重命名"));

    let list_task = ipc(
        &webview,
        "create_todo",
        json!({
            "input": {
                "title": "IPC 项目任务",
                "notes": "",
                "priority": "medium",
                "dueDate": null,
                "listId": list_id
            }
        }),
    )
    .expect("create task in list");
    let list_task_id = list_task["todos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|todo| todo["title"] == "IPC 项目任务")
        .unwrap()["id"]
        .as_i64()
        .unwrap();

    let completed_list =
        ipc(&webview, "complete_list", json!({ "id": list_id })).expect("complete_list");
    assert_eq!(find_todo(&completed_list, list_task_id)["completed"], true);
    let completed_again =
        ipc(&webview, "complete_list", json!({ "id": list_id })).expect("idempotent complete_list");
    assert_eq!(find_todo(&completed_again, list_task_id)["completed"], true);
    let missing = ipc(&webview, "complete_list", json!({ "id": 9999 }))
        .expect_err("complete_list rejects unknown list");
    assert!(missing.to_string().contains("所选项目不存在"), "{missing}");

    let before_reorder_order: Vec<i64> = renamed["lists"]
        .as_array()
        .unwrap()
        .iter()
        .map(|list| list["id"].as_i64().unwrap())
        .collect();
    let mut reversed_lists = before_reorder_order.clone();
    reversed_lists.reverse();
    let reordered =
        ipc(&webview, "reorder_lists", json!({ "ids": reversed_lists })).expect("reorder_lists");
    let reordered_ids: Vec<i64> = reordered["lists"]
        .as_array()
        .unwrap()
        .iter()
        .map(|list| list["id"].as_i64().unwrap())
        .collect();
    assert_eq!(reordered_ids, reversed_lists);
    let invalid_order = ipc(
        &webview,
        "reorder_lists",
        json!({ "ids": [before_reorder_order[0]] }),
    )
    .expect_err("reorder_lists rejects incomplete order");
    assert!(
        invalid_order.to_string().contains("项目排序无效"),
        "{invalid_order}"
    );

    let without_list = ipc(&webview, "delete_list", json!({ "id": list_id })).expect("delete_list");
    assert!(!without_list["lists"]
        .as_array()
        .unwrap()
        .iter()
        .any(|list| list["id"] == list_id));

    // 7. Deleting a task cascades edges; restore_todo brings task + edges back.
    let smoke_before_delete = find_todo(&completed, smoke_id);
    let after_delete =
        ipc(&webview, "delete_todo", json!({ "id": smoke_id })).expect("delete_todo");
    assert!(after_delete["todos"]
        .as_array()
        .unwrap()
        .iter()
        .all(|todo| todo["id"] != smoke_id));
    assert!(after_delete["dependencies"].as_array().unwrap().is_empty());

    let restored = ipc(
        &webview,
        "restore_todo",
        json!({
            "input": {
                "todo": smoke_before_delete,
                "dependsOnIds": [prereq_id],
                "dependentIds": []
            }
        }),
    )
    .expect("restore_todo");
    assert_eq!(find_todo(&restored, smoke_id)["completed"], true);
    assert!(restored["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .any(|edge| edge["todoId"] == smoke_id && edge["dependsOnId"] == prereq_id));

    // Undoing a completion toggle restores the captured completion state.
    let completion_before: Vec<Value> = restored["todos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|todo| {
            json!({
                "id": todo["id"],
                "completed": todo["completed"],
                "completedAt": todo["completedAt"],
            })
        })
        .collect();
    let reopened =
        ipc(&webview, "toggle_todo", json!({ "id": smoke_id })).expect("reopen completed task");
    assert_eq!(find_todo(&reopened, smoke_id)["completed"], false);
    let completion_restored = ipc(
        &webview,
        "restore_todo_completion",
        json!({ "input": { "states": completion_before } }),
    )
    .expect("restore_todo_completion");
    assert_eq!(find_todo(&completion_restored, smoke_id)["completed"], true);

    // 8. GitHub sync settings IPC + secret handling + async command guard.
    let settings =
        ipc(&webview, "github_sync_get_settings", Value::Null).expect("get sync settings");
    assert_eq!(settings["enabled"], false);
    assert_eq!(settings["tokenConfigured"], false);
    assert_eq!(settings["repository"], Value::Null);
    assert_eq!(settings["branch"], Value::Null);

    let missing_token = ipc(
        &webview,
        "github_sync_save_settings",
        json!({ "input": { "enabled": true, "token": "", "repository": "acme/repo" } }),
    )
    .expect_err("enabling sync without a token must fail");
    assert!(
        missing_token.to_string().contains("访问令牌"),
        "{missing_token}"
    );

    let saved = ipc(
        &webview,
        "github_sync_save_settings",
        json!({
            "input": {
                "enabled": true,
                "token": "ghp_ipc_smoke_secret",
                "repository": "acme/super-todo",
                "branch": "release",
                "path": "backups/todo.db.b64"
            }
        }),
    )
    .expect("save sync settings");
    assert_eq!(saved["enabled"], true);
    assert_eq!(saved["tokenConfigured"], true);
    assert!(saved.get("token").is_none());
    assert!(!saved.to_string().contains("ghp_ipc_smoke_secret"));

    let missing_repository = ipc(
        &webview,
        "github_sync_save_settings",
        json!({
            "input": {
                "enabled": true,
                "repository": ""
            }
        }),
    )
    .expect_err("repository sync without a repository must fail");
    assert!(
        missing_repository.to_string().contains("owner/repo"),
        "{missing_repository}"
    );

    let repository = ipc(
        &webview,
        "github_sync_save_settings",
        json!({
            "input": {
                "enabled": true,
                "repository": "https://github.com/acme/super-todo.git",
                "branch": "release",
                "path": "/backups/todo.db.b64"
            }
        }),
    )
    .expect("save repository settings");
    assert_eq!(repository["repository"], "acme/super-todo");
    assert_eq!(repository["branch"], "release");
    assert_eq!(repository["path"], "backups/todo.db.b64");
    assert!(!repository.to_string().contains("ghp_ipc_smoke_secret"));

    let disabled = ipc(
        &webview,
        "github_sync_save_settings",
        json!({
            "input": {
                "enabled": false,
                "repository": "acme/super-todo",
                "branch": "release",
                "path": "backups/todo.db.b64"
            }
        }),
    )
    .expect("disable sync settings");
    assert_eq!(disabled["enabled"], false);
    assert_eq!(disabled["tokenConfigured"], true);
    assert_eq!(disabled["repository"], "acme/super-todo");

    // Calling the async sync command while disabled fails before any network I/O.
    let sync_error = ipc(&webview, "github_sync_now", Value::Null)
        .expect_err("sync must be disabled for this smoke test");
    assert!(
        sync_error.to_string().contains("请先在 GitHub 配置中启用"),
        "{sync_error}"
    );

    let sync_config_path = dir.join("github-sync.json");
    let sync_config_text = std::fs::read_to_string(&sync_config_path).expect("sync config file");
    assert!(sync_config_text.contains("ghp_ipc_smoke_secret"));

    // 9. SQLite storage location: saving a new folder exports the database and
    // asks for a restart instead of swapping the open connection.
    let location = ipc(&webview, "sqlite_get_location", Value::Null).expect("get location");
    assert_eq!(location["restartRequired"], false);
    let moved_dir = dir.join("moved-db");
    let saved_location = ipc(
        &webview,
        "sqlite_save_location",
        json!({ "dir": moved_dir.to_string_lossy() }),
    )
    .expect("save storage location");
    assert_eq!(saved_location["restartRequired"], true);
    assert!(moved_dir.join("super-todo.db").is_file());
    let settings_text =
        std::fs::read_to_string(dir.join("app-settings.json")).expect("settings file");
    assert!(settings_text.contains("moved-db"));
    let reset_location = ipc(
        &webview,
        "sqlite_save_location",
        json!({ "dir": setup_dir.to_string_lossy() }),
    )
    .expect("reset storage location");
    assert_eq!(reset_location["restartRequired"], false);
    let relative = ipc(
        &webview,
        "sqlite_save_location",
        json!({ "dir": "relative/folder" }),
    )
    .expect_err("relative path must be rejected");
    assert!(relative.to_string().contains("绝对路径"), "{relative}");

    // 9b. Update installer package folder: save a custom folder, persist it,
    // and reset back to the platform default.
    let download_location =
        ipc(&webview, "update_get_download_location", Value::Null).expect("get update location");
    assert_eq!(download_location["custom"], json!(false));
    assert_eq!(
        download_location["dir"].as_str().unwrap(),
        dir.join("default-update-packages").to_string_lossy()
    );
    let package_dir = dir.join("update-packages");
    let saved_location = ipc(
        &webview,
        "update_save_download_location",
        json!({ "dir": package_dir.to_string_lossy() }),
    )
    .expect("save update download location");
    assert_eq!(saved_location["custom"], json!(true));
    assert_eq!(
        saved_location["dir"].as_str().unwrap(),
        storage::normalize_dir(&package_dir).to_string_lossy()
    );
    let settings_text =
        std::fs::read_to_string(dir.join("app-settings.json")).expect("settings file");
    assert!(settings_text.contains("updateDownloadDir"));
    let reset_location = ipc(
        &webview,
        "update_save_download_location",
        json!({ "dir": null }),
    )
    .expect("reset update download location");
    assert_eq!(reset_location["custom"], json!(false));
    let relative_update_dir = ipc(
        &webview,
        "update_save_download_location",
        json!({ "dir": "relative/updates" }),
    )
    .expect_err("relative update folder must be rejected");
    assert!(
        relative_update_dir.to_string().contains("绝对路径"),
        "{relative_update_dir}"
    );

    // 10. Task AI actions: save configuration, create a manual run, and persist
    // the optional CLI execution command setting.
    let created = ipc(
        &webview,
        "create_todo",
        json!({ "input": { "title": "AI IPC 任务", "listId": 1 } }),
    )
    .expect("create AI test task");
    let task_id = created["todos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|todo| todo["title"] == "AI IPC 任务")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let ai_snapshot = ipc(
        &webview,
        "save_task_ai_actions",
        json!({
            "input": {
                "todoId": task_id,
                "risk": { "enabled": true, "prompt": "分析这个任务的风险" },
                "due": { "enabled": false, "prompt": "" },
                "repeat": {
                    "enabled": true,
                    "prompt": "定时检查进展",
                    "repeatStart": "2099-12-20T09:00",
                    "repeatEnd": "2099-12-20T18:00",
                    "intervalMinutes": 30
                }
            }
        }),
    )
    .expect("save ai actions");
    assert_eq!(ai_snapshot["aiActions"].as_array().unwrap().len(), 3);
    let repeat_action = ai_snapshot["aiActions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["trigger"] == "repeat")
        .expect("repeat action present");
    assert_eq!(repeat_action["repeatStart"], json!("2099-12-20T09:00"));
    assert_eq!(repeat_action["repeatEnd"], json!("2099-12-20T18:00"));
    assert_eq!(repeat_action["intervalMinutes"], json!(30));
    let risk_action = ai_snapshot["aiActions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["trigger"] == "risk")
        .expect("risk action present");
    assert_eq!(risk_action["enabled"], true);
    assert_eq!(risk_action["prompt"], json!("分析这个任务的风险"));

    let agents = ipc(&webview, "ai_detect_agents", Value::Null).expect("detect agents");
    assert_eq!(agents.as_array().unwrap().len(), 3);
    let agent_default =
        ipc(&webview, "ai_get_agent_settings", Value::Null).expect("get agent settings");
    assert_eq!(agent_default["enabled"], true);
    assert_eq!(agent_default["agent"], "");
    assert_eq!(agent_default["model"], "");
    // Disable automatic execution in this test so creating a run never spawns
    // a real agent process installed on the developer machine.
    ipc(
        &webview,
        "ai_save_agent_settings",
        json!({ "input": { "enabled": false, "agent": "" } }),
    )
    .expect("disable agent auto run");

    let ran = ipc(
        &webview,
        "run_task_ai_action",
        json!({ "todoId": task_id, "trigger": "risk" }),
    )
    .expect("run ai action");
    assert_eq!(ran["aiRuns"].as_array().unwrap().len(), 1);
    assert_eq!(ran["aiRuns"][0]["status"], json!("pending"));
    assert_eq!(ran["aiRuns"][0]["source"], json!("manual"));

    let agent_saved = ipc(
        &webview,
        "ai_save_agent_settings",
        json!({ "input": { "enabled": true, "agent": "codex" } }),
    )
    .expect("save agent settings");
    assert_eq!(agent_saved["enabled"], true);
    assert_eq!(agent_saved["agent"], json!("codex"));
    assert_eq!(agent_saved["model"], json!(""));
    let invalid_agent = ipc(
        &webview,
        "ai_save_agent_settings",
        json!({ "input": { "enabled": true, "agent": "unknown" } }),
    )
    .expect_err("unknown agent must be rejected");
    assert!(invalid_agent.to_string().contains("Agent"), "{invalid_agent}");

    drop(webview);
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
