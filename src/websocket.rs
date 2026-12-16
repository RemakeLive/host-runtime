//! Upgrade only after the host authorizes the origin, session and connection quota.
use futures_util::{SinkExt, StreamExt};
use hyper::{upgrade::Upgraded, Request, Response};
use hyper_util::rt::TokioIo;
use std::future::Future;
use tokio_tungstenite::{
    tungstenite::{
        handshake::server::create_response,
        protocol::{Role, WebSocketConfig},
        Message,
    },
    WebSocketStream,
};

pub type Socket = WebSocketStream<TokioIo<Upgraded>>;

pub fn upgrade<B: Send + 'static, F, Fut>(
    request: &mut Request<B>,
    limit: usize,
    connected: F,
) -> Result<Response<()>, hyper::StatusCode>
where
    F: FnOnce(Socket) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let mut handshake = Request::builder()
        .method(request.method())
        .uri(request.uri())
        .version(request.version())
        .body(())
        .map_err(|_| hyper::StatusCode::BAD_REQUEST)?;
    *handshake.headers_mut() = request.headers().clone();
    let response = create_response(&handshake).map_err(|_| hyper::StatusCode::BAD_REQUEST)?;
    let upgrade = hyper::upgrade::on(request);
    let config = WebSocketConfig::default()
        .max_message_size(Some(limit))
        .max_frame_size(Some(limit));
    tokio::spawn(async move {
        if let Ok(upgraded) = upgrade.await {
            let socket = WebSocketStream::from_raw_socket(
                TokioIo::new(upgraded),
                Role::Server,
                Some(config),
            )
            .await;
            connected(socket).await;
        }
    });
    Ok(response)
}

pub async fn serve<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    mut socket: WebSocketStream<S>,
    host: &impl crate::Dispatch,
    limit: usize,
) -> Result<(), tokio_tungstenite::tungstenite::Error> {
    while let Some(message) = socket.next().await {
        match message? {
            Message::Text(text) if text.len() <= limit => {
                let response = crate::rpc::handle(host, text.as_bytes()).await.to_string();
                if response.len() > limit {
                    break;
                }
                socket.send(Message::Text(response.into())).await?;
            }
            Message::Ping(_) | Message::Pong(_) => socket.flush().await?,
            Message::Close(_) => {
                socket.flush().await?;
                break;
            }
            _ => break,
        }
    }
    Ok(())
}
