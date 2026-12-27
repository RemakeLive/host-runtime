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
                return Ok(if self.too_large {
                    Some(LineOutcome::TooLarge)
                } else if !self.bytes.is_empty() {
                    Some(LineOutcome::Ok)
                } else {
                    None
                });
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::Future,
        task::{Context, Waker},
    };

    #[tokio::test]
    async fn capped_line_resumes_after_a_pending_read_is_dropped() {
        let (read, mut write) = tokio::io::duplex(64);
        let mut reader = tokio::io::BufReader::with_capacity(4, read);
        let mut frame = CappedLine::new(16);

        write.write_all(b"frag").await.unwrap();
        {
            let mut pending = std::pin::pin!(frame.read(&mut reader));
            assert!(pending
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending());
        }

        write.write_all(b"ment\nnext\n").await.unwrap();
        assert_eq!(
            frame.read(&mut reader).await.unwrap(),
            Some(LineOutcome::Ok)
        );
        assert_eq!(frame.as_bytes(), b"fragment\n");
        assert_eq!(
            frame.read(&mut reader).await.unwrap(),
            Some(LineOutcome::Ok)
        );
        assert_eq!(frame.as_bytes(), b"next\n");
    }

    #[tokio::test]
    async fn capped_line_retains_id_prefix_and_preserves_the_next_frame_at_the_cap() {
        let mut frame = CappedLine::new(320);
        let mut input = vec![b'a'; 319];
        input.push(b'\n'); // The newline counts toward the limit.
        let mut oversized = br#"{"jsonrpc":"2.0","id":91,"method":"test","params":"#.to_vec();
        oversized.resize(320, b'x');
        input.extend_from_slice(&oversized);
        input.extend_from_slice(b"\nready\n");
        let mut reader = tokio::io::BufReader::with_capacity(64, input.as_slice());

        assert_eq!(
            frame.read(&mut reader).await.unwrap(),
            Some(LineOutcome::Ok)
        );
        assert_eq!(frame.as_bytes().len(), 320);
        assert_eq!(
            frame.read(&mut reader).await.unwrap(),
            Some(LineOutcome::TooLarge)
        );
        assert_eq!(frame.as_bytes(), &oversized[..ID_PREFIX_RECOVERY_BYTES]);
        assert!(frame
            .as_bytes()
            .starts_with(br#"{"jsonrpc":"2.0","id":91,"#));
        assert_eq!(
            frame.read(&mut reader).await.unwrap(),
            Some(LineOutcome::Ok)
        );
        assert_eq!(frame.as_bytes(), b"ready\n");
        assert_eq!(frame.read(&mut reader).await.unwrap(), None);
    }
}
