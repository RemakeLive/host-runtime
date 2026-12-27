use remakelive_host::{events::Events, rpc, Dispatch, HostBuilder};
use serde_json::json;

fn host() -> impl Dispatch {
    HostBuilder::new(3)
        .command("add", |state, params| async move {
            Ok(json!(*state + params.as_i64().ok_or("expected integer")?))
        })
        .build()
}
const ADD: &str = r#"{"jsonrpc":"2.0","method":"add","id":1,"params":4}"#;
#[tokio::test]
async fn framing_recovers_after_invalid_and_oversized_requests() {
    let input = format!("{}\n{{\n{ADD}\n", "x".repeat(300));
    let mut out = Vec::new();
    rpc::serve(input.as_bytes(), &mut out, &host(), 256)
        .await
        .unwrap();
    let values: Vec<serde_json::Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(values[0]["error"]["code"], -32600);
    assert_eq!(values[1]["error"]["code"], -32700);
    assert_eq!(values[2]["result"], 7);
}
#[cfg(feature = "testkit")]
#[tokio::test]
async fn direct_calls_share_wire_semantics() {
    use remakelive_host::testkit::invoke;
    assert_eq!(
        invoke(&host(), "add", json!(4)).await,
        rpc::handle(&host(), ADD.as_bytes()).await
    );
    assert_eq!(
        invoke(&host(), "missing", json!(null)).await["error"]["code"],
        -32601
    );
    assert_eq!(
        invoke(&host(), "add", json!("bad")).await["error"]["code"],
        -32000
    );
}
#[tokio::test]
async fn bounded_events_report_loss() {
    let events = Events::new(1);
    let mut rx = events.subscribe();
    for i in 0..2 {
        events.emit("tick", json!(i));
    }
    assert!(matches!(
        rx.recv().await,
        Err(tokio::sync::broadcast::error::RecvError::Lagged(1))
    ));
    assert_eq!(rx.recv().await.unwrap()["params"]["data"], 1);
}
#[cfg(feature = "websocket")]
#[tokio::test]
async fn websocket_dispatches_the_same_command() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{
        tungstenite::{protocol::Role, Message},
        WebSocketStream,
    };
    let (a, b) = tokio::io::duplex(1024);
    let server = WebSocketStream::from_raw_socket(a, Role::Server, None).await;
    let mut client = WebSocketStream::from_raw_socket(b, Role::Client, None).await;
    let task =
        tokio::spawn(async move { remakelive_host::websocket::serve(server, &host(), 256).await });
    client.send(Message::Text(ADD.into())).await.unwrap();
    assert_eq!(
        client
            .next()
            .await
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap()
            .as_str(),
        rpc::handle(&host(), ADD.as_bytes()).await.to_string()
    );
    client.close(None).await.unwrap();
    assert!(matches!(client.next().await, Some(Ok(Message::Close(_)))));
    task.await.unwrap().unwrap();
}

#[cfg(feature = "ipc")]
#[tokio::test]
async fn connected_ipc_dispatches_the_same_command() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (server, mut client) = tokio::io::duplex(1024);
    let task = tokio::spawn(async move { remakelive_host::ipc::serve(server, &host(), 256).await });
    client
        .write_all(format!("{ADD}\n").as_bytes())
        .await
        .unwrap();
    client.shutdown().await.unwrap();
    let mut reply = String::new();
    client.read_to_string(&mut reply).await.unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(
        reply.trim(),
        rpc::handle(&host(), ADD.as_bytes()).await.to_string()
    );
}

#[cfg(feature = "http")]
#[tokio::test]
async fn http_rejects_public_listeners_before_serving() {
    let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
    let result = remakelive_host::http::serve(listener, axum::Router::new(), async {}).await;
    assert_eq!(
        result.unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
}

#[cfg(feature = "testkit")]
#[tokio::test]
async fn memory_client_exercises_fragmentation_errors_and_eof() {
    use remakelive_host::testkit::MemoryClient;
    use tokio::time::{timeout, Duration};
    timeout(Duration::from_secs(2), async {
        let mut client = MemoryClient::connect(host(), 32, 256).unwrap();
        client.send(b"{\n").await.unwrap();
        assert_eq!(
            client.receive(256).await.unwrap().unwrap()["error"]["code"],
            -32700
        );
        client.send(&ADD.as_bytes()[..7]).await.unwrap();
        client.send(&ADD.as_bytes()[7..]).await.unwrap();
        client.send(b"\n").await.unwrap();
        assert_eq!(client.receive(256).await.unwrap().unwrap()["result"], 7);
        client.send(&[b'x'; 300]).await.unwrap();
        client.send(b"\n").await.unwrap();
        assert_eq!(
            client.receive(256).await.unwrap().unwrap()["error"]["code"],
            -32600
        );
        client.close_input().await.unwrap();
        assert_eq!(client.receive(256).await.unwrap(), None);
        client.finish().await.unwrap();
    })
    .await
    .expect("bounded in-process connection stalled");
}

#[cfg(feature = "testkit")]
#[tokio::test]
async fn memory_client_reports_oversized_unterminated_frame_at_eof() {
    use remakelive_host::testkit::MemoryClient;
    let mut client = MemoryClient::connect(host(), 32, 256).unwrap();
    client.send(&[b'x'; 300]).await.unwrap();
    client.close_input().await.unwrap();
    assert_eq!(
        client.receive(256).await.unwrap().unwrap()["error"]["code"],
        -32600
    );
    assert_eq!(client.receive(256).await.unwrap(), None);
    client.finish().await.unwrap();
}
