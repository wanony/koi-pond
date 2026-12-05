use crate::protocol::{Frame, FrameKind};
use crate::types::{
    AttachResult, DecodedExec, DisplaySpec, DocGetResult, DocSetResult, ExecResult,
    FileReadResult, HelloResult, InterruptResult, KeysResult, ListResult, MachineListResult,
    ReadResult, SendResult, StatusResult, SubscribeResult, TemplatesResult, Terminal,
};
use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use parking_lot::Mutex;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, trace, warn};

/// Incoming item on a non-zero stream channel (`events.subscribe` or `terminal.attach`).
#[derive(Debug, Clone)]
pub enum ChannelPacket {
    Data(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Close(Option<String>),
}

/// Event pushed by `events.subscribe`.
#[derive(Debug, Clone)]
pub enum CoreEvent {
    Fact {
        seq: u64,
        raw: Value,
    },
    Heartbeat {
        seq: u64,
    },
    Missed {
        seq: u64,
        terminals: Vec<Terminal>,
    },
    Closed {
        reason: Option<String>,
    },
}

/// Handle to an attached terminal VT stream (`terminal.attach`).
pub struct AttachHandle {
    pub channel: u32,
    pub terminal: Terminal,
    pub automatic_input: bool,
    pub resize_notifications: bool,
    tx_frame: mpsc::UnboundedSender<Frame>,
    rx: mpsc::UnboundedReceiver<ChannelPacket>,
}

impl AttachHandle {
    pub async fn recv(&mut self) -> Option<ChannelPacket> {
        self.rx.recv().await
    }

    pub fn try_recv(&mut self) -> Result<ChannelPacket, mpsc::error::TryRecvError> {
        self.rx.try_recv()
    }

    pub fn write_input(&self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.tx_frame
            .send(Frame::data(self.channel, bytes.to_vec()))
            .map_err(|_| anyhow!("herdr-core connection closed"))
    }

    pub fn write_automatic_input(&self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let frame = if self.automatic_input {
            Frame::automatic_input(self.channel, bytes.to_vec())
        } else {
            Frame::data(self.channel, bytes.to_vec())
        };
        self.tx_frame
            .send(frame)
            .map_err(|_| anyhow!("herdr-core connection closed"))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        self.tx_frame
            .send(Frame::resize(self.channel, cols.max(1), rows.max(1)))
            .map_err(|_| anyhow!("herdr-core connection closed"))
    }

    pub fn set_focus(&self, focused: bool) -> Result<()> {
        self.tx_frame
            .send(Frame::focus(self.channel, focused))
            .map_err(|_| anyhow!("herdr-core connection closed"))
    }

    pub fn close(&self) {
        let _ = self.tx_frame.send(Frame::close(self.channel, Vec::new()));
    }
}

impl Drop for AttachHandle {
    fn drop(&mut self) {
        self.close();
    }
}

/// Subscription stream for `events.subscribe`.
pub struct EventStream {
    pub channel: u32,
    rx: mpsc::UnboundedReceiver<ChannelPacket>,
    line_buf: Vec<u8>,
    tx_frame: mpsc::UnboundedSender<Frame>,
}

impl EventStream {
    pub async fn next_event(&mut self) -> Option<CoreEvent> {
        loop {
            if let Some(pos) = self.line_buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.line_buf.drain(..=pos).collect();
                if let Some(ev) = parse_event_line(&line) {
                    return Some(ev);
                }
                continue;
            }
            match self.rx.recv().await {
                Some(ChannelPacket::Data(bytes)) => {
                    self.line_buf.extend_from_slice(&bytes);
                }
                Some(ChannelPacket::Resize { .. }) => {}
                Some(ChannelPacket::Close(reason)) => {
                    return Some(CoreEvent::Closed { reason });
                }
                None => return None,
            }
        }
    }
}

impl Drop for EventStream {
    fn drop(&mut self) {
        let _ = self.tx_frame.send(Frame::close(self.channel, Vec::new()));
    }
}

fn parse_event_line(line: &[u8]) -> Option<CoreEvent> {
    let text = std::str::from_utf8(line).ok()?.trim();
    if text.is_empty() {
        return None;
    }
    let val: Value = serde_json::from_str(text).ok()?;
    let method = val.get("method").and_then(Value::as_str).unwrap_or("");
    let params = val.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "heartbeat" => {
            let seq = params.get("seq").and_then(Value::as_u64).unwrap_or(0);
            Some(CoreEvent::Heartbeat { seq })
        }
        "missed" => {
            let seq = params.get("seq").and_then(Value::as_u64).unwrap_or(0);
            let terminals = params
                .get("terminals")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            Some(CoreEvent::Missed { seq, terminals })
        }
        "event" => {
            let seq = params.get("seq").and_then(Value::as_u64).unwrap_or(0);
            Some(CoreEvent::Fact { seq, raw: params })
        }
        _ => {
            // Some cores send raw event objects directly on the stream channel.
            let seq = val.get("seq").and_then(Value::as_u64).unwrap_or(0);
            if val.get("type").is_some() || val.get("event").is_some() || val.get("kind").is_some()
            {
                Some(CoreEvent::Fact { seq, raw: val })
            } else {
                trace!("ignoring unknown subscribe line: {text}");
                None
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct RpcErrorObj {
    code: i64,
    message: String,
    #[serde(default)]
    data: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct RpcResponse {
    id: Option<Value>,
    result: Option<Value>,
    error: Option<RpcErrorObj>,
}

struct ClientInner {
    hello: HelloResult,
    next_id: AtomicU64,
    tx_frame: mpsc::UnboundedSender<Frame>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>,
    channels: Mutex<HashMap<u32, mpsc::UnboundedSender<ChannelPacket>>>,
    early_packets: Mutex<HashMap<u32, Vec<ChannelPacket>>>,
    _child: Mutex<Option<Child>>,
}

/// Async client connected to `herdr-core` via `hc connect` in framed mode.
#[derive(Clone)]
pub struct HerdrClient {
    inner: Arc<ClientInner>,
}

/// Locate the `hc` binary across macOS, Windows, and Linux (honoring `SHOAL_HC_BIN` override).
pub fn resolve_hc_binary() -> PathBuf {
    if let Some(explicit) = std::env::var_os("SHOAL_HC_BIN") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return p;
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let candidate = PathBuf::from(local)
            .join("Programs")
            .join("herdr-core")
            .join("hc.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home_dir = PathBuf::from(home);
        for rel in [".local/bin/hc", ".cargo/bin/hc", "bin/hc"] {
            let candidate = home_dir.join(rel);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    for sys in ["/opt/homebrew/bin/hc", "/usr/local/bin/hc"] {
        let candidate = PathBuf::from(sys);
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("hc")
}

impl HerdrClient {
    /// Connect to local `herdr-core` via `hc connect`, negotiating framed protocol generation 1.
    pub async fn connect() -> Result<Self> {
        let hc_bin = resolve_hc_binary();
        let mut cmd = Command::new(&hc_bin);
        cmd.arg("connect")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn {:?} connect", hc_bin))?;
        let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("missing hc stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("missing hc stdout"))?;

        // Step 1: Plain-line JSON-RPC `hello { generation: 1, framed: true }`.
        let hello_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "hello",
            "params": {
                "generation": 1,
                "framed": true
            }
        });
        let mut line = serde_json::to_string(&hello_req)?;
        line.push('\n');
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await?;

        let mut reader = BufReader::new(stdout);
        let mut resp_line = String::new();
        let n = reader.read_line(&mut resp_line).await?;
        if n == 0 {
            return Err(anyhow!("hc connect closed before hello response"));
        }
        let resp: RpcResponse = serde_json::from_str(resp_line.trim())
            .with_context(|| format!("invalid hello response: {}", resp_line.trim()))?;
        if let Some(err) = resp.error {
            return Err(anyhow!("hello failed ({}): {}", err.code, err.message));
        }
        let hello: HelloResult = serde_json::from_value(
            resp.result
                .ok_or_else(|| anyhow!("hello missing result"))?,
        )?;
        if !hello.framed {
            return Err(anyhow!("herdr-core did not enter framed mode"));
        }
        debug!(
            core = %hello.core.name,
            version = %hello.version,
            "connected to herdr-core (framed)"
        );

        let (tx_frame, mut rx_frame) = mpsc::unbounded_channel::<Frame>();
        let inner = Arc::new(ClientInner {
            hello,
            next_id: AtomicU64::new(2),
            tx_frame: tx_frame.clone(),
            pending: Mutex::new(HashMap::new()),
            channels: Mutex::new(HashMap::new()),
            early_packets: Mutex::new(HashMap::new()),
            _child: Mutex::new(Some(child)),
        });

        // Writer task
        tokio::spawn(async move {
            while let Some(frame) = rx_frame.recv().await {
                if let Err(err) = frame.write_to(&mut stdin).await {
                    warn!("herdr-core writer error: {err}");
                    break;
                }
            }
        });

        // Reader / demux task
        let reader_inner = Arc::clone(&inner);
        tokio::spawn(async move {
            loop {
                match Frame::read_from(&mut reader).await {
                    Ok(Some(frame)) => {
                        dispatch_frame(&reader_inner, frame);
                    }
                    Ok(None) => {
                        debug!("herdr-core connection EOF");
                        break;
                    }
                    Err(err) => {
                        warn!("herdr-core reader error: {err}");
                        break;
                    }
                }
            }
            // Fail all pending RPC calls and close all stream channels.
            let mut pending = reader_inner.pending.lock();
            for (_, tx) in pending.drain() {
                let _ = tx.send(Err(anyhow!("herdr-core connection closed")));
            }
            let mut channels = reader_inner.channels.lock();
            for (_, tx) in channels.drain() {
                let _ = tx.send(ChannelPacket::Close(Some("connection_closed".into())));
            }
        });

        Ok(Self { inner })
    }

    pub fn hello(&self) -> &HelloResult {
        &self.inner.hello
    }

    pub async fn call<T: DeserializeOwned>(&self, method: &str, params: Value) -> Result<T> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let mut payload = serde_json::to_vec(&req)?;
        payload.push(b'\n');

        let (tx, rx) = oneshot::channel();
        self.inner.pending.lock().insert(id, tx);

        if self
            .inner
            .tx_frame
            .send(Frame::data(0, payload))
            .is_err()
        {
            self.inner.pending.lock().remove(&id);
            return Err(anyhow!("herdr-core connection closed"));
        }

        let val = rx
            .await
            .map_err(|_| anyhow!("herdr-core RPC response channel dropped"))??;
        serde_json::from_value(val)
            .with_context(|| format!("failed to deserialize response for {method}"))
    }

    pub async fn server_status(&self) -> Result<StatusResult> {
        self.call("server.status", json!({})).await
    }

    pub async fn terminal_list(&self, all: bool) -> Result<ListResult> {
        self.call("terminal.list", json!({ "all": all })).await
    }

    pub async fn terminal_get(&self, terminal: &str) -> Result<Terminal> {
        self.call("terminal.get", json!({ "terminal": terminal }))
            .await
    }

    pub async fn terminal_read(&self, terminal: &str, lines: usize) -> Result<ReadResult> {
        self.call(
            "terminal.read",
            json!({ "terminal": terminal, "lines": lines }),
        )
        .await
    }

    pub async fn terminal_send(
        &self,
        terminal: &str,
        text: &str,
        force: bool,
    ) -> Result<SendResult> {
        self.call(
            "terminal.send",
            json!({
                "terminal": terminal,
                "text": text,
                "force": force
            }),
        )
        .await
    }

    pub async fn terminal_keys(&self, terminal: &str, keys: Vec<String>) -> Result<KeysResult> {
        self.call(
            "terminal.keys",
            json!({
                "terminal": terminal,
                "keys": keys
            }),
        )
        .await
    }

    pub async fn terminal_interrupt(&self, terminal: &str) -> Result<InterruptResult> {
        self.call(
            "terminal.interrupt",
            json!({ "terminal": terminal, "timeout": 5.0 }),
        )
        .await
    }

    pub async fn terminal_label(
        &self,
        terminal: &str,
        labels: HashMap<String, String>,
    ) -> Result<Terminal> {
        self.call(
            "terminal.label",
            json!({
                "terminal": terminal,
                "labels": labels
            }),
        )
        .await
    }

    pub async fn terminal_kill(&self, terminal: &str) -> Result<Terminal> {
        self.call("terminal.kill", json!({ "terminal": terminal }))
            .await
    }

    pub async fn terminal_rm(&self, terminal: &str) -> Result<Value> {
        self.call("terminal.rm", json!({ "terminal": terminal }))
            .await
    }

    pub async fn terminal_run(
        &self,
        argv: Vec<String>,
        cwd: Option<&str>,
        on: Option<&str>,
        name: Option<&str>,
        labels: HashMap<String, String>,
    ) -> Result<Terminal> {
        let mut params = serde_json::Map::new();
        if !argv.is_empty() {
            params.insert("argv".into(), json!(argv));
        }
        if let Some(cwd) = cwd {
            params.insert("cwd".into(), json!(cwd));
        }
        if let Some(on) = on {
            params.insert("on".into(), json!(on));
        }
        if let Some(name) = name {
            params.insert("name".into(), json!(name));
        }
        if !labels.is_empty() {
            params.insert("labels".into(), json!(labels));
        }
        params.insert("keep".into(), json!(true));
        self.call("terminal.run", Value::Object(params)).await
    }

    pub async fn machine_list(&self) -> Result<MachineListResult> {
        self.call("machine.list", json!({})).await
    }

    pub async fn machine_exec(
        &self,
        argv: &[&str],
        cwd: Option<&str>,
        on: Option<&str>,
        timeout_secs: Option<f64>,
    ) -> Result<DecodedExec> {
        let mut params = serde_json::Map::new();
        params.insert("argv".into(), json!(argv));
        if let Some(cwd) = cwd {
            params.insert("cwd".into(), json!(cwd));
        }
        if let Some(on) = on {
            params.insert("on".into(), json!(on));
        }
        if let Some(timeout) = timeout_secs {
            params.insert("timeout".into(), json!(timeout));
        }
        let raw: ExecResult = self.call("machine.exec", Value::Object(params)).await?;
        let stdout_bytes = base64::engine::general_purpose::STANDARD
            .decode(raw.stdout.trim())
            .unwrap_or_default();
        let stderr_bytes = base64::engine::general_purpose::STANDARD
            .decode(raw.stderr.trim())
            .unwrap_or_default();
        Ok(DecodedExec {
            code: raw.code,
            stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
            timed_out: raw.timed_out,
            ms: raw.ms,
        })
    }

    pub async fn file_read(
        &self,
        path: &str,
        cwd: Option<&str>,
        on: Option<&str>,
        offset: Option<usize>,
        limit: Option<usize>,
    ) -> Result<FileReadResult> {
        let mut params = serde_json::Map::new();
        params.insert("path".into(), json!(path));
        if let Some(cwd) = cwd {
            params.insert("cwd".into(), json!(cwd));
        }
        if let Some(on) = on {
            params.insert("on".into(), json!(on));
        }
        if let Some(offset) = offset {
            params.insert("offset".into(), json!(offset));
        }
        if let Some(limit) = limit {
            params.insert("limit".into(), json!(limit));
        }
        self.call("file.read", Value::Object(params)).await
    }

    pub async fn doc_get(&self, name: &str, on: Option<&str>) -> Result<DocGetResult> {
        let mut params = serde_json::Map::new();
        params.insert("name".into(), json!(name));
        if let Some(on) = on {
            params.insert("on".into(), json!(on));
        }
        self.call("doc.get", Value::Object(params)).await
    }

    pub async fn doc_set(
        &self,
        name: &str,
        value: Value,
        version: u64,
        on: Option<&str>,
    ) -> Result<DocSetResult> {
        let mut params = serde_json::Map::new();
        params.insert("name".into(), json!(name));
        params.insert("value".into(), value);
        params.insert("version".into(), json!(version));
        if let Some(on) = on {
            params.insert("on".into(), json!(on));
        }
        self.call("doc.set", Value::Object(params)).await
    }

    pub async fn templates_list(&self) -> Result<TemplatesResult> {
        self.call("templates.list", json!({})).await
    }

    fn register_channel(&self, channel: u32) -> mpsc::UnboundedReceiver<ChannelPacket> {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut channels = self.inner.channels.lock();
        let mut early = self.inner.early_packets.lock();
        if let Some(buffered) = early.remove(&channel) {
            let mut closed = false;
            for pkt in buffered {
                if let ChannelPacket::Data(ref b) = pkt
                    && !b.is_empty()
                {
                    let _ = self
                        .inner
                        .tx_frame
                        .send(Frame::credit(channel, b.len() as u32));
                }
                if matches!(pkt, ChannelPacket::Close(_)) {
                    closed = true;
                }
                let _ = tx.send(pkt);
            }
            if !closed {
                channels.insert(channel, tx);
            }
        } else {
            channels.insert(channel, tx);
        }
        rx
    }

    /// Subscribe to live fact updates across all terminals.
    pub async fn events_subscribe(
        &self,
        docs: Vec<String>,
    ) -> Result<(SubscribeResult, EventStream)> {
        let mut params = serde_json::Map::new();
        if !docs.is_empty() {
            params.insert("docs".into(), json!(docs));
        }
        let res: SubscribeResult = self.call("events.subscribe", Value::Object(params)).await?;
        let channel = res
            .channel
            .ok_or_else(|| anyhow!("events.subscribe did not return a framed channel"))?;
        let rx = self.register_channel(channel);
        let _ = self.inner.tx_frame.send(Frame::credit(channel, 256 * 1024));
        Ok((
            res,
            EventStream {
                channel,
                rx,
                line_buf: Vec::new(),
                tx_frame: self.inner.tx_frame.clone(),
            },
        ))
    }

    /// Attach a bidirectional live terminal stream (`terminal.attach`).
    pub async fn terminal_attach(
        &self,
        terminal: &str,
        cols: u16,
        rows: u16,
        history: usize,
        display: Option<DisplaySpec>,
    ) -> Result<AttachHandle> {
        let mut params = serde_json::Map::new();
        params.insert("terminal".into(), json!(terminal));
        params.insert("cols".into(), json!(cols.max(10)));
        params.insert("rows".into(), json!(rows.max(4)));
        params.insert("history".into(), json!(history));
        params.insert("resize_notifications".into(), json!(true));
        if let Some(disp) = display {
            params.insert("display".into(), serde_json::to_value(disp)?);
        }

        let res: AttachResult = self.call("terminal.attach", Value::Object(params)).await?;
        let rx = self.register_channel(res.channel);
        let _ = self
            .inner
            .tx_frame
            .send(Frame::credit(res.channel, 256 * 1024));
        Ok(AttachHandle {
            channel: res.channel,
            terminal: res.terminal,
            automatic_input: res.automatic_input,
            resize_notifications: res.resize_notifications,
            tx_frame: self.inner.tx_frame.clone(),
            rx,
        })
    }
}

fn dispatch_frame(inner: &ClientInner, frame: Frame) {
    if frame.channel == 0 {
        if frame.kind != FrameKind::Data {
            return;
        }
        let Ok(text) = std::str::from_utf8(&frame.payload) else {
            return;
        };
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<RpcResponse>(trimmed) {
                Ok(resp) => {
                    if let Some(id_val) = resp.id
                        && let Some(id) = id_val.as_u64()
                        && let Some(tx) = inner.pending.lock().remove(&id)
                    {
                        if let Some(err) = resp.error {
                            let kind = err
                                .data
                                .as_ref()
                                .and_then(|d| d.get("kind"))
                                .and_then(Value::as_str)
                                .unwrap_or("rpc_error");
                            let _ = tx.send(Err(anyhow!("{kind}: {}", err.message)));
                        } else {
                            let _ = tx.send(Ok(resp.result.unwrap_or(Value::Null)));
                        }
                    }
                }
                Err(e) => {
                    trace!("non-response JSON on channel 0: {e}");
                }
            }
        }
        return;
    }

    let channel = frame.channel;
    let packet = match frame.kind {
        FrameKind::Data => Some((ChannelPacket::Data(frame.payload), true)),
        FrameKind::Resize => frame
            .decode_resize()
            .map(|(cols, rows)| (ChannelPacket::Resize { cols, rows }, false)),
        FrameKind::Close => {
            let reason = String::from_utf8(frame.payload).ok();
            Some((ChannelPacket::Close(reason), false))
        }
        _ => None,
    };

    if let Some((pkt, is_data)) = packet {
        let data_len = if is_data {
            if let ChannelPacket::Data(ref b) = pkt {
                b.len() as u32
            } else {
                0
            }
        } else {
            0
        };
        let is_close = matches!(pkt, ChannelPacket::Close(_));
        let mut channels = inner.channels.lock();
        if let Some(tx) = if is_close {
            channels.remove(&channel)
        } else {
            channels.get(&channel).cloned()
        } {
            drop(channels);
            if tx.send(pkt).is_ok() && data_len > 0 {
                let _ = inner.tx_frame.send(Frame::credit(channel, data_len));
            }
        } else {
            let mut early = inner.early_packets.lock();
            let buf = early.entry(channel).or_default();
            if buf.len() < 256 {
                buf.push(pkt);
            }
        }
    }
}
