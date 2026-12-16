use crate::framing::{write, CappedLine, LineOutcome};
use serde_json::{json, Value};
use std::{collections::HashMap, future::Future, io, pin::Pin, sync::Arc};

pub trait Dispatch: Send + Sync {
    fn dispatch(&self, request: Value) -> impl Future<Output = Value> + Send;
}

pub type Reply = Result<Value, String>;
type Handler<S> =
    Box<dyn Fn(Arc<S>, Value) -> Pin<Box<dyn Future<Output = Reply> + Send>> + Send + Sync>;
pub struct HostBuilder<S> {
    state: Arc<S>,
    commands: HashMap<String, Handler<S>>,
}
pub struct Host<S>(HostBuilder<S>);

impl<S: Send + Sync + 'static> HostBuilder<S> {
    pub fn new(state: S) -> Self {
        Self {
            state: Arc::new(state),
            commands: HashMap::new(),
        }
    }
    pub fn command<F, Fut>(mut self, name: &str, handler: F) -> Self
    where
        F: Fn(Arc<S>, Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Reply> + Send + 'static,
    {
        assert!(
            !name.is_empty() && !self.commands.contains_key(name),
            "empty or duplicate command"
        );
        self.commands
            .insert(name.into(), Box::new(move |s, p| Box::pin(handler(s, p))));
        self
    }
    pub fn build(self) -> Host<S> {
        Host(self)
    }
}

pub fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

impl<S: Send + Sync> Dispatch for Host<S> {
    async fn dispatch(&self, request: Value) -> Value {
        let id = request["id"].clone();
        if request["jsonrpc"] != "2.0"
            || !(id.is_number() || id.is_string())
            || !request["method"].is_string()
        {
            return error(Value::Null, -32600, "invalid request");
        }
        let Some(command) = self
            .0
            .commands
            .get(request["method"].as_str().unwrap_or_default())
        else {
            return error(id, -32601, "unknown method");
        };
        match command(self.0.state.clone(), request["params"].clone()).await {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err(message) => error(id, -32000, &message),
        }
    }
}

pub async fn handle(host: &impl Dispatch, bytes: &[u8]) -> Value {
    match serde_json::from_slice(bytes) {
        Ok(request) => host.dispatch(request).await,
        Err(_) => error(Value::Null, -32700, "invalid JSON"),
    }
}

pub async fn serve<R: tokio::io::AsyncBufRead + Unpin, W: tokio::io::AsyncWrite + Unpin>(
    mut reader: R,
    mut writer: W,
    host: &impl Dispatch,
    limit: usize,
) -> io::Result<()> {
    let mut line = CappedLine::new(limit);
    while let Some(result) = line.read(&mut reader).await? {
        let response = match result {
            LineOutcome::Ok => handle(host, line.as_bytes()).await,
            LineOutcome::TooLarge => error(Value::Null, -32600, "request too large"),
        };
        write(&mut writer, &response, limit).await?;
    }
    Ok(())
}
