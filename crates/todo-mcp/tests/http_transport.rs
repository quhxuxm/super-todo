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

    let repeat = post(
        port,
        r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"set_task_ai_action","arguments":{"taskId":1,"trigger":"repeat","enabled":true,"prompt":"定时检查进展","repeatStart":"2026-12-20T09:00","repeatEnd":"2026-12-20T18:00","intervalMinutes":30}}}"#,
    )
    .await;
    assert!(
        repeat.contains("repeat") && repeat.contains("定时检查进展") && repeat.contains("2026-12-20T09:00"),
        "set_task_ai_action repeat failed: {repeat}"
    );

    let repeat_task = post(
        port,
        r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"get_task","arguments":{"id":1}}}"#,
    )
    .await;
    assert!(
        repeat_task.contains("aiRepeatAction")
            && repeat_task.contains("intervalMinutes")
            && repeat_task.contains("定时检查进展")
            && repeat_task.contains("2026-12-20T18:00"),
        "get_task missing repeat action: {repeat_task}"
    );

    cancel.cancel();
    let _ = handle.await;
}
