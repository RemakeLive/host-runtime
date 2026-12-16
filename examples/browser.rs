use axum::{
    http::StatusCode,
    response::{Html, IntoResponse},
    routing::get,
    Router,
};
use remakelive_host::{http, websocket, HostBuilder};
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    println!("{origin}");
    let router = Router::new()
        .route(
            "/",
            get(|| async {
                Html(
                    r#"<pre id="out"></pre><script>
const ws=new WebSocket('ws://'+location.host+'/ws');
ws.onopen=()=>ws.send(JSON.stringify({jsonrpc:'2.0',id:1,method:'echo',params:'hello'}));
ws.onmessage=e=>document.querySelector('#out').textContent=e.data;
</script>"#,
                )
            }),
        )
        .route(
            "/ws",
            get(move |mut req: axum::extract::Request| async move {
                if req.headers().get("origin").and_then(|v| v.to_str().ok())
                    != Some(origin.as_str())
                {
                    return StatusCode::FORBIDDEN.into_response();
                }
                match websocket::upgrade(&mut req, 65536, |socket| async move {
                    let host = HostBuilder::new(())
                        .command("echo", |_, params| async move { Ok(params) })
                        .build();
                    let _ = websocket::serve(socket, &host, 65536).await;
                }) {
                    Ok(response) => response.map(|_| axum::body::Body::empty()),
                    Err(status) => status.into_response(),
                }
            }),
        );
    http::serve(listener, router, std::future::pending()).await
}
