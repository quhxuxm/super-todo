use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super_todo_core::{AiRunSource, AiTrigger};
use super_todo_mcp::serve_http;
use super_todo_store::Database;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn post(port: u16, body: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect to MCP endpoint");
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

#[tokio::test]
async fn http_transport_handles_initialize_and_tool_calls() {
    let cancel = tokio_util::sync::CancellationToken::new();
    let db = Arc::new(Mutex::new(Database::open(":memory:").unwrap()));
    let db_handle = db.clone();
    let port = 39444u16;
    let addr: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let handle = tokio::spawn(serve_http(addr, db, PathBuf::from("/tmp/super-todo-test.db"), cancel.clone()));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let init = post(
        port,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#,
    )
    .await;
    assert!(
        init.contains("super-todo-mcp") || init.contains("protocolVersion"),
        "initialize failed: {init}"
    );

    let created = post(
        port,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"create_task","arguments":{"title":"HTTP 测试任务","listId":1}}}"#,
    )
    .await;
    assert!(created.contains("HTTP \u{6d4b}\u{8bd5}\u{4efb}\u{52a1}"), "create_task failed: {created}");

    let listed = post(
        port,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_projects","arguments":{}}}"#,
    )
    .await;
    assert!(listed.contains("default") || listed.contains("\u{9ed8}\u{8ba4}"), "list_projects failed: {listed}");

    // Task AI actions: configure, queue a run, claim it and record the result.
    let configured = post(
        port,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"set_task_ai_action","arguments":{"taskId":1,"trigger":"risk","enabled":true,"prompt":"分析风险"}}}"#,
    )
    .await;
    assert!(configured.contains("分析风险"), "set_task_ai_action failed: {configured}");

    {
        let mut db = db_handle.lock().unwrap();
        db.create_ai_run(
            1,
            AiTrigger::Risk,
            AiRunSource::Trigger,
            Some("2026-12-20T09:00"),
            "分析风险".into(),
        )
        .unwrap()
        .expect("run created");
    }

    let pending = post(
        port,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"list_ai_actions","arguments":{}}}"#,
    )
    .await;
    assert!(pending.contains("分析风险") && pending.contains("pending"), "list_ai_actions failed: {pending}");

    let claimed = post(
        port,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"claim_ai_action","arguments":{"runId":1,"agent":"test-agent"}}}"#,
    )
    .await;
    assert!(claimed.contains("running") && claimed.contains("test-agent"), "claim_ai_action failed: {claimed}");

    let duplicate = post(
        port,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"claim_ai_action","arguments":{"runId":1}}}"#,
    )
    .await;
    assert!(duplicate.contains("isError") || duplicate.contains("error"), "duplicate claim should fail: {duplicate}");

    let completed = post(
        port,
        r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"complete_ai_action","arguments":{"runId":1,"status":"succeeded","result":"建议先处理法务审核","agent":"test-agent"}}}"#,
    )
    .await;
    assert!(completed.contains("建议先处理法务审核") && completed.contains("succeeded"), "complete_ai_action failed: {completed}");

    let task = post(
        port,
        r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"get_task","arguments":{"id":1}}}"#,
    )
    .await;
    assert!(task.contains("建议先处理法务审核") && task.contains("aiRiskAction"), "get_task missing AI result: {task}");

    let trigger = post(
        port,
        r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"set_flow_trigger","arguments":{"taskId":1,"enabled":true,"startAt":"2026-12-20T09:00","intervalMinutes":30,"repeatEndAt":"2026-12-20T18:00"}}}"#,
    )
    .await;
    assert!(
        trigger.contains("2026-12-20T09:00")
            && trigger.contains("intervalMinutes")
            && trigger.contains("2026-12-20T18:00"),
        "set_flow_trigger failed: {trigger}"
    );

    let triggered_flow = post(
        port,
        r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"get_task_flow","arguments":{"taskId":1}}}"#,
    )
    .await;
    assert!(
        triggered_flow.contains("trigger")
            && triggered_flow.contains("2026-12-20T09:00")
            && triggered_flow.contains("intervalMinutes"),
        "get_task_flow missing trigger: {triggered_flow}"
    );

    // Task steps: read, create, update and delete flow steps.
    let initial_flow = post(
        port,
        r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"get_task_flow","arguments":{"taskId":1}}}"#,
    )
    .await;
    assert!(initial_flow.contains("stepCount") && initial_flow.contains("todoId"), "get_task_flow failed: {initial_flow}");

    let created_step = post(
        port,
        r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"create_step","arguments":{"taskId":1,"description":"需求梳理"}}}"#,
    )
    .await;
    assert!(
        created_step.contains("需求梳理") && created_step.contains("stepCount"),
        "create_step failed: {created_step}"
    );
    let step_id = {
        let db = db_handle.lock().unwrap();
        let snapshot = db.snapshot().unwrap();
        let record = snapshot.flows.iter().find(|r| r.todo_id == 1).unwrap();
        let id = record.flow.step_nodes().next().unwrap().id.clone();
        id
    };

    let updated_step = post(
        port,
        &format!(
            r#"{{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{{"name":"update_step","arguments":{{"taskId":1,"nodeId":"{step_id}","description":"需求梳理完成","done":true,"aiEnabled":true,"aiTrigger":"enter","aiPrompt":"整理需求清单","aiAutoComplete":true}}}}}}"#
        ),
    )
    .await;
    assert!(
        updated_step.contains("需求梳理完成") && updated_step.contains("整理需求清单"),
        "update_step failed: {updated_step}"
    );
    {
        let db = db_handle.lock().unwrap();
        let snapshot = db.snapshot().unwrap();
        let record = snapshot.flows.iter().find(|r| r.todo_id == 1).unwrap();
        assert_eq!(record.progress(), 100);
        let step = record.flow.step_nodes().next().unwrap();
        assert!(step.ai.as_ref().is_some_and(|ai| ai.enabled && ai.prompt == "整理需求清单"));
    }

    let started_flow = post(
        port,
        r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"run_task_flow","arguments":{"taskId":1}}}"#,
    )
    .await;
    assert!(
        started_flow.contains("waiting") && started_flow.contains("runs"),
        "run_task_flow failed: {started_flow}"
    );
    {
        let db = db_handle.lock().unwrap();
        let snapshot = db.snapshot().unwrap();
        let flow_run = snapshot.flow_runs.last().expect("flow run instance");
        assert_eq!(flow_run.state.current.as_deref(), Some(step_id.as_str()));
        let step_run = snapshot
            .ai_runs
            .iter()
            .find(|run| run.flow_run_id == Some(flow_run.id))
            .expect("enter step AI run");
        assert_eq!(step_run.step_id.as_deref(), Some(step_id.as_str()));
        assert_eq!(step_run.prompt, "整理需求清单");
    }

    let deleted_step = post(
        port,
        &format!(
            r#"{{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{{"name":"delete_step","arguments":{{"taskId":1,"nodeId":"{step_id}"}}}}}}"#
        ),
    )
    .await;
    assert!(deleted_step.contains("stepCount"), "delete_step failed: {deleted_step}");
    {
        let db = db_handle.lock().unwrap();
        let snapshot = db.snapshot().unwrap();
        let record = snapshot.flows.iter().find(|r| r.todo_id == 1).unwrap();
        assert_eq!(record.flow.step_nodes().count(), 0);
    }

    cancel.cancel();
    let _ = handle.await;
}
