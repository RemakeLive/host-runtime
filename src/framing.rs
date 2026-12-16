//! Cancellation-safe NDJSON. Keep one reader per connection.
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug, PartialEq)]
pub enum LineOutcome {
    Ok,
    TooLarge,
}

/// Bytes of an overlong line kept for request-id recovery, so the
/// `too_large` error still correlates with the pending call instead of
/// hanging it until timeout. Must cover the `{"jsonrpc","id",...}` prefix.
const ID_PREFIX_RECOVERY_BYTES: usize = 256;

/// Per-connection NDJSON buffer. Progress belongs to the connection, not
/// the read future: the server also polls host events while awaiting input.
pub struct CappedLine {
    bytes: Vec<u8>,
    limit: usize,
    too_large: bool,
    finished: bool,
}

impl CappedLine {
    pub fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(4096),
            limit,
            too_large: false,
            finished: false,
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Reads through the line terminator. Overlong lines keep only a short
    /// request ID prefix and the remaining bytes are discarded.
    pub async fn read<R>(&mut self, reader: &mut R) -> std::io::Result<Option<LineOutcome>>
    where
        R: AsyncBufRead + Unpin,
    {
        if self.finished {
            self.bytes.clear();
            self.too_large = false;
            self.finished = false;
        }

        loop {
            let chunk = reader.fill_buf().await?;
            if chunk.is_empty() {
                self.finished = true;
                return Ok((!self.too_large && !self.bytes.is_empty()).then_some(LineOutcome::Ok));
            }

            let end = chunk.iter().position(|byte| *byte == b'\n');
            let take = end.map_or(chunk.len(), |index| index + 1);
            if !self.too_large {
                if take > self.limit - self.bytes.len() {
                    self.too_large = true;
                    let room = ID_PREFIX_RECOVERY_BYTES.saturating_sub(self.bytes.len());
                    self.bytes.extend_from_slice(&chunk[..take.min(room)]);
                    self.bytes.truncate(ID_PREFIX_RECOVERY_BYTES);
                } else {
                    self.bytes.extend_from_slice(&chunk[..take]);
                }
            }
            reader.consume(take);

            if end.is_some() {
                self.finished = true;
                return Ok(Some(if self.too_large {
                    LineOutcome::TooLarge
                } else {
                    LineOutcome::Ok
                }));
            }
        }
    }
}

pub async fn write<W: AsyncWrite + Unpin>(
    writer: &mut W,
    value: &serde_json::Value,
    limit: usize,
) -> std::io::Result<()> {
    let mut data = serde_json::to_vec(value)?;
    if data.len() >= limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "response too large",
        ));
    }
    data.push(b'\n');
    writer.write_all(&data).await?;
    writer.flush().await
}
