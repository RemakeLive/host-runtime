//! In-process testing through the same application dispatcher and wire framing.
use serde_json::{json, Value};
use std::io;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::task::JoinHandle;

pub async fn invoke(host: &impl crate::Dispatch, method: &str, params: Value) -> Value {
    host.dispatch(json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
        .await
}

/// A private, bounded duplex connection, not an OS socket. The server runs
/// the production RPC framing path (limits, errors, request dispatch and EOF).
/// Listener authorization, permissions and OS endpoint ownership still require
/// native socket tests. Dropping the client aborts its in-process server task.
pub struct MemoryClient {
    stream: BufReader<DuplexStream>,
    task: JoinHandle<io::Result<()>>,
    response: crate::framing::CappedLine,
    limit: usize,
}
impl MemoryClient {
    pub fn connect(
        host: impl crate::Dispatch + 'static,
        capacity: usize,
        limit: usize,
    ) -> io::Result<Self> {
        if capacity == 0 || limit == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "capacity and frame limit must be nonzero",
            ));
        }
        let (client, server) = tokio::io::duplex(capacity);
        let task = tokio::spawn(async move {
            let (read, write) = tokio::io::split(server);
            crate::rpc::serve(BufReader::new(read), write, &host, limit).await
        });
        Ok(Self {
            stream: BufReader::new(client),
            task,
            response: crate::framing::CappedLine::new(limit),
            limit,
        })
    }
    /// Send arbitrary bytes (including intentionally invalid or fragmented frames).
    /// For a large multi-frame exchange, alternate writes and reads to honor backpressure.
    pub async fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.stream.get_mut().write_all(bytes).await
    }
    pub async fn close_input(&mut self) -> io::Result<()> {
        self.stream.get_mut().shutdown().await
    }
    pub async fn receive(&mut self, limit: usize) -> io::Result<Option<Value>> {
        if limit != self.limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "response limit must match the connection limit",
            ));
        }
        match self.response.read(&mut self.stream).await? {
            None => Ok(None),
            Some(crate::framing::LineOutcome::TooLarge) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "response too large",
            )),
            Some(crate::framing::LineOutcome::Ok) => {
                serde_json::from_slice(self.response.as_bytes())
                    .map(Some)
                    .map_err(io::Error::other)
            }
        }
    }
    /// Finish writing and drain replies before awaiting this method. An unread
    /// reply can legitimately block the bounded server queue.
    pub async fn finish(mut self) -> io::Result<()> {
        self.close_input().await?;
        // Drain without allocation; callers may explicitly receive replies first.
        while !self.stream.fill_buf().await?.is_empty() {
            let len = self.stream.buffer().len();
            self.stream.consume(len);
        }
        (&mut self.task).await.map_err(io::Error::other)?
    }
}
impl Drop for MemoryClient {
    fn drop(&mut self) {
        self.task.abort();
    }
}
