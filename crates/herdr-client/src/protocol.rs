use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Maximum payload allowed by `herdr-core` framed protocol (16 MiB).
pub const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameKind {
    Data = 0,
    Credit = 1,
    Close = 2,
    Resize = 3,
    Focus = 4,
    Facts = 5,
    AutomaticInput = 6,
}

impl FrameKind {
    pub fn from_u8(v: u8) -> io::Result<Self> {
        match v {
            0 => Ok(Self::Data),
            1 => Ok(Self::Credit),
            2 => Ok(Self::Close),
            3 => Ok(Self::Resize),
            4 => Ok(Self::Focus),
            5 => Ok(Self::Facts),
            6 => Ok(Self::AutomaticInput),
            other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown herdr-core frame kind: {other}"),
            )),
        }
    }
}

/// Wire frame layout: `[channel: u32 LE][kind: u8][len: u32 LE][payload: len bytes]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub channel: u32,
    pub kind: FrameKind,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn data(channel: u32, payload: Vec<u8>) -> Self {
        Self {
            channel,
            kind: FrameKind::Data,
            payload,
        }
    }

    pub fn credit(channel: u32, bytes: u32) -> Self {
        Self {
            channel,
            kind: FrameKind::Credit,
            payload: bytes.to_le_bytes().to_vec(),
        }
    }

    pub fn close(channel: u32, reason_json: Vec<u8>) -> Self {
        Self {
            channel,
            kind: FrameKind::Close,
            payload: reason_json,
        }
    }

    pub fn resize(channel: u32, cols: u16, rows: u16) -> Self {
        let mut payload = Vec::with_capacity(4);
        payload.extend_from_slice(&cols.to_le_bytes());
        payload.extend_from_slice(&rows.to_le_bytes());
        Self {
            channel,
            kind: FrameKind::Resize,
            payload,
        }
    }

    pub fn focus(channel: u32, focused: bool) -> Self {
        Self {
            channel,
            kind: FrameKind::Focus,
            payload: vec![u8::from(focused)],
        }
    }

    pub fn automatic_input(channel: u32, payload: Vec<u8>) -> Self {
        Self {
            channel,
            kind: FrameKind::AutomaticInput,
            payload,
        }
    }

    pub fn decode_resize(&self) -> Option<(u16, u16)> {
        if self.kind != FrameKind::Resize || self.payload.len() < 4 {
            return None;
        }
        let cols = u16::from_le_bytes([self.payload[0], self.payload[1]]);
        let rows = u16::from_le_bytes([self.payload[2], self.payload[3]]);
        Some((cols, rows))
    }

    pub async fn read_from<R: AsyncRead + Unpin>(reader: &mut R) -> io::Result<Option<Self>> {
        let mut header = [0u8; 9];
        match reader.read_exact(&mut header).await {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e),
        }
        let channel = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let kind = FrameKind::from_u8(header[4])?;
        let len = u32::from_le_bytes([header[5], header[6], header[7], header[8]]) as usize;
        if len > MAX_FRAME_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("herdr-core frame too large: {len} bytes"),
            ));
        }
        let mut payload = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut payload).await?;
        }
        Ok(Some(Self {
            channel,
            kind,
            payload,
        }))
    }

    pub async fn write_to<W: AsyncWrite + Unpin>(&self, writer: &mut W) -> io::Result<()> {
        if self.payload.len() > MAX_FRAME_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("frame payload exceeds 16 MiB: {}", self.payload.len()),
            ));
        }
        let mut header = [0u8; 9];
        header[0..4].copy_from_slice(&self.channel.to_le_bytes());
        header[4] = self.kind as u8;
        header[5..9].copy_from_slice(&(self.payload.len() as u32).to_le_bytes());
        writer.write_all(&header).await?;
        if !self.payload.is_empty() {
            writer.write_all(&self.payload).await?;
        }
        writer.flush().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn roundtrip_all_frame_kinds() {
        let frames = vec![
            Frame::data(0, br#"{"jsonrpc":"2.0"}"#.to_vec()),
            Frame::credit(7, 65536),
            Frame::resize(7, 120, 40),
            Frame::focus(7, true),
            Frame::automatic_input(7, b"\x1b[?1;2c".to_vec()),
            Frame::close(7, br#"{"reason":"detached"}"#.to_vec()),
        ];

        let mut buf = Vec::new();
        for f in &frames {
            f.write_to(&mut buf).await.unwrap();
        }

        let mut cursor = std::io::Cursor::new(buf);
        for expected in &frames {
            let decoded = Frame::read_from(&mut cursor).await.unwrap().unwrap();
            assert_eq!(&decoded, expected);
        }
        assert!(Frame::read_from(&mut cursor).await.unwrap().is_none());
    }

    #[test]
    fn resize_payload_decoding() {
        let frame = Frame::resize(3, 132, 48);
        assert_eq!(frame.decode_resize(), Some((132, 48)));
        assert_eq!(frame.payload, vec![132, 0, 48, 0]);
    }
}
