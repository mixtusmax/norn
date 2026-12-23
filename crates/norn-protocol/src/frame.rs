//! Frame codec: `u32 length (big endian) | u8 kind | payload`.
//!
//! `length` counts the kind byte plus the payload.

use bytes::Bytes;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest accepted frame (kind byte + payload).
pub const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

const KIND_JSON: u8 = 0x01;
const KIND_TERMINAL: u8 = 0x02;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// A UTF-8 JSON-RPC message.
    Json(Bytes),
    /// Raw terminal bytes for one terminal.
    Terminal { terminal_id: u64, data: Bytes },
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("frame too large: {0} bytes")]
    TooLarge(usize),
    #[error("empty frame")]
    Empty,
    #[error("unknown frame kind {0:#04x}")]
    UnknownKind(u8),
    #[error("truncated terminal frame")]
    TruncatedTerminal,
}

/// Reads one frame. Returns `Ok(None)` on a clean end of stream between frames.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Option<Frame>, FrameError> {
    let mut len_buf = [0u8; 4];
    match r.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 {
        return Err(FrameError::Empty);
    }
    if len > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge(len));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await?;
    let kind = buf[0];
    let payload = Bytes::from(buf).slice(1..);
    match kind {
        KIND_JSON => Ok(Some(Frame::Json(payload))),
        KIND_TERMINAL => {
            if payload.len() < 8 {
                return Err(FrameError::TruncatedTerminal);
            }
            let mut id = [0u8; 8];
            id.copy_from_slice(&payload[..8]);
            Ok(Some(Frame::Terminal {
                terminal_id: u64::from_be_bytes(id),
                data: payload.slice(8..),
            }))
        }
        other => Err(FrameError::UnknownKind(other)),
    }
}

/// Writes one frame and flushes it.
pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, frame: &Frame) -> Result<(), FrameError> {
    let (kind, head, body): (u8, Option<[u8; 8]>, &[u8]) = match frame {
        Frame::Json(b) => (KIND_JSON, None, b),
        Frame::Terminal { terminal_id, data } => (KIND_TERMINAL, Some(terminal_id.to_be_bytes()), data),
    };
    let len = 1 + head.map_or(0, |h| h.len()) + body.len();
    if len > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge(len));
    }
    let mut out = Vec::with_capacity(4 + len);
    out.extend_from_slice(&(len as u32).to_be_bytes());
    out.push(kind);
    if let Some(h) = head {
        out.extend_from_slice(&h);
    }
    out.extend_from_slice(body);
    w.write_all(&out).await?;
    w.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn round_trip_json_and_terminal() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let json = Frame::Json(Bytes::from_static(br#"{"jsonrpc":"2.0"}"#));
        let term = Frame::Terminal {
            terminal_id: 42,
            data: Bytes::from_static(b"\x1b[31mhi"),
        };
        write_frame(&mut a, &json).await.unwrap();
        write_frame(&mut a, &term).await.unwrap();
        drop(a);
        assert_eq!(read_frame(&mut b).await.unwrap(), Some(json));
        assert_eq!(read_frame(&mut b).await.unwrap(), Some(term));
        assert_eq!(read_frame(&mut b).await.unwrap(), None);
    }

    #[tokio::test]
    async fn rejects_oversized_and_unknown() {
        let (mut a, mut b) = tokio::io::duplex(64);
        use tokio::io::AsyncWriteExt;
        a.write_all(&((MAX_FRAME_LEN as u32) + 1).to_be_bytes()).await.unwrap();
        assert!(matches!(read_frame(&mut b).await, Err(FrameError::TooLarge(_))));

        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&[0, 0, 0, 1, 0x7f]).await.unwrap();
        assert!(matches!(read_frame(&mut b).await, Err(FrameError::UnknownKind(0x7f))));
    }
}
