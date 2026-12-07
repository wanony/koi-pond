use crate::colors::{TermTheme, rgb_to_rgba};
use crate::keys::keystroke_to_vt;
use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use gpui::{
    App, Bounds, Context, FocusHandle, Font, FontFeatures, FontStyle, FontWeight, Hsla,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, ScrollDelta, ScrollWheelEvent,
    SharedString, Size, TextRun, Window, canvas, div, fill, point, prelude::*, px,
};
use herdr_client::{ChannelPacket, DisplaySpec, HerdrClient};
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::sync::mpsc;
use tracing::{debug, warn};

fn platform_mono_font() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "DejaVu Sans Mono"
    }
}

struct TermSize {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Clone)]
struct ProxyListener {
    tx_auto: Arc<Mutex<Option<mpsc::UnboundedSender<AttachCmd>>>>,
    dirty: Arc<AtomicBool>,
}

impl EventListener for ProxyListener {
    fn send_event(&self, event: TermEvent) {
        match event {
            TermEvent::PtyWrite(text) => {
                if let Some(tx) = self.tx_auto.lock().as_ref() {
                    let _ = tx.send(AttachCmd::AutoInput(text.into_bytes()));
                }
            }
            TermEvent::Wakeup => {
                self.dirty.store(true, Ordering::Relaxed);
            }
            _ => {}
        }
    }
}

enum AttachCmd {
    Input(Vec<u8>),
    AutoInput(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Focus(bool),
    Close,
}

struct TermSession {
    address: String,
    term: Term<ProxyListener>,
    processor: Processor,
    cols: u16,
    rows: u16,
    tx_cmd: mpsc::UnboundedSender<AttachCmd>,
    status_note: Option<String>,
    generation: u64,
}

/// Interactive embedded terminal GPUI view backed by `alacritty_terminal` and `herdr-core`'s `terminal.attach`.
pub struct TerminalView {
    focus_handle: FocusHandle,
    rt: tokio::runtime::Handle,
    session: Arc<Mutex<Option<TermSession>>>,
    tx_auto_slot: Arc<Mutex<Option<mpsc::UnboundedSender<AttachCmd>>>>,
    dirty: Arc<AtomicBool>,
    gen_counter: Arc<AtomicU64>,
    theme: Arc<Mutex<TermTheme>>,
    cell_w: f32,
    cell_h: f32,
}

impl TerminalView {
    pub fn new(rt: tokio::runtime::Handle, cx: &mut Context<Self>) -> Self {
        let dirty = Arc::new(AtomicBool::new(false));
        // Lightweight background poll to wake GPUI only when new PTY bytes arrived
        let dirty_poll = Arc::clone(&dirty);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                if dirty_poll.swap(false, Ordering::Relaxed) {
                    let ok = this.update(cx, |_view, cx| cx.notify()).is_ok();
                    if !ok {
                        break;
                    }
                }
            }
        })
        .detach();

        Self {
            focus_handle: cx.focus_handle(),
            rt,
            session: Arc::new(Mutex::new(None)),
            tx_auto_slot: Arc::new(Mutex::new(None)),
            dirty,
            gen_counter: Arc::new(AtomicU64::new(0)),
            theme: Arc::new(Mutex::new(TermTheme::gruvbox_dark())),
            cell_w: 8.2,
            cell_h: 16.0,
        }
    }

    pub fn set_theme(&mut self, theme: TermTheme, cx: &mut Context<Self>) {
        *self.theme.lock() = theme;
        cx.notify();
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub fn notify_focused(&self, focused: bool) {
        if let Some(s) = self.session.lock().as_ref() {
            let _ = s.tx_cmd.send(AttachCmd::Focus(focused));
        }
    }

    pub fn attached_address(&self) -> Option<String> {
        self.session.lock().as_ref().map(|s| s.address.clone())
    }

    pub fn detach(&mut self, cx: &mut Context<Self>) {
        if let Some(old) = self.session.lock().take() {
            let _ = old.tx_cmd.send(AttachCmd::Close);
        }
        *self.tx_auto_slot.lock() = None;
        cx.notify();
    }

    /// Attach to a `herdr-core` terminal address (idempotent if already attached to the same address).
    pub fn attach(
        &mut self,
        client: HerdrClient,
        address: String,
        cx: &mut Context<Self>,
    ) {
        if self
            .session
            .lock()
            .as_ref()
            .is_some_and(|s| s.address == address && s.status_note.is_none())
        {
            return;
        }

        // Detach previous stream cleanly
        if let Some(old) = self.session.lock().take() {
            let _ = old.tx_cmd.send(AttachCmd::Close);
        }

        let gen_id = self.gen_counter.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel::<AttachCmd>();
        *self.tx_auto_slot.lock() = Some(tx_cmd.clone());

        let init_cols: u16 = 110;
        let init_rows: u16 = 32;
        let listener = ProxyListener {
            tx_auto: Arc::clone(&self.tx_auto_slot),
            dirty: Arc::clone(&self.dirty),
        };
        let mut cfg = TermConfig::default();
        cfg.scrolling_history = 4000;
        let term = Term::new(
            cfg,
            &TermSize {
                cols: init_cols as usize,
                rows: init_rows as usize,
            },
            listener,
        );

        *self.session.lock() = Some(TermSession {
            address: address.clone(),
            term,
            processor: Processor::new(),
            cols: init_cols,
            rows: init_rows,
            tx_cmd: tx_cmd.clone(),
            status_note: Some("Connecting terminal stream…".into()),
            generation: gen_id,
        });
        cx.notify();

        let session_arc = Arc::clone(&self.session);
        let dirty = Arc::clone(&self.dirty);
        let cell_w = self.cell_w as u32;
        let cell_h = self.cell_h as u32;

        let theme_snap = *self.theme.lock();
        self.rt.spawn(async move {
            let disp = DisplaySpec {
                bg: Some(theme_snap.bg_hex()),
                fg: Some(theme_snap.fg_hex()),
                cursor: Some(theme_snap.cursor_hex()),
                cell: Some([cell_w, cell_h]),
            };
            let mut handle = match client
                .terminal_attach(&address, init_cols, init_rows, 500, Some(disp))
                .await
            {
                Ok(h) => h,
                Err(err) => {
                    warn!("terminal.attach failed for {address}: {err}");
                    if let Some(s) = session_arc.lock().as_mut()
                        && s.generation == gen_id
                    {
                        s.status_note = Some(format!("Attach failed: {err}"));
                    }
                    dirty.store(true, Ordering::Relaxed);
                    return;
                }
            };

            debug!(terminal = %address, channel = handle.channel, "terminal attached");
            let _ = handle.set_focus(true);
            if let Some(s) = session_arc.lock().as_mut()
                && s.generation == gen_id
            {
                s.status_note = None;
                // Sync size if bounds were measured while connecting
                if s.cols != init_cols || s.rows != init_rows {
                    let _ = handle.resize(s.cols, s.rows);
                }
            }
            dirty.store(true, Ordering::Relaxed);

            loop {
                tokio::select! {
                    pkt = handle.recv() => {
                        match pkt {
                            Some(ChannelPacket::Data(bytes)) => {
                                let mut guard = session_arc.lock();
                                let Some(s) = guard.as_mut() else { break; };
                                if s.generation != gen_id { break; }
                                let TermSession { term, processor, .. } = s;
                                processor.advance(term, &bytes);
                                dirty.store(true, Ordering::Relaxed);
                            }
                            Some(ChannelPacket::Resize { cols, rows }) => {
                                let mut guard = session_arc.lock();
                                let Some(s) = guard.as_mut() else { break; };
                                if s.generation != gen_id { break; }
                                s.cols = cols;
                                s.rows = rows;
                                s.term.resize(TermSize {
                                    cols: cols as usize,
                                    rows: rows as usize,
                                });
                                dirty.store(true, Ordering::Relaxed);
                            }
                            Some(ChannelPacket::Close(reason)) => {
                                let mut guard = session_arc.lock();
                                if let Some(s) = guard.as_mut()
                                    && s.generation == gen_id
                                {
                                    s.status_note = Some(format!(
                                        "Stream closed{}",
                                        reason.map(|r| format!(": {r}")).unwrap_or_default()
                                    ));
                                }
                                dirty.store(true, Ordering::Relaxed);
                                break;
                            }
                            None => break,
                        }
                    }
                    cmd = rx_cmd.recv() => {
                        match cmd {
                            Some(AttachCmd::Input(bytes)) => {
                                let _ = handle.write_input(&bytes);
                            }
                            Some(AttachCmd::AutoInput(bytes)) => {
                                let _ = handle.write_automatic_input(&bytes);
                            }
                            Some(AttachCmd::Resize { cols, rows }) => {
                                let _ = handle.resize(cols, rows);
                            }
                            Some(AttachCmd::Focus(focused)) => {
                                let _ = handle.set_focus(focused);
                            }
                            Some(AttachCmd::Close) | None => {
                                handle.close();
                                break;
                            }
                        }
                    }
                }
            }
        });
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;

        // Let global workspace navigation shortcuts bubble up (while keeping bare Tab / Shift+Tab inside PTY!)
        let cmd = ks.modifiers.control || ks.modifiers.platform;
        let is_global_cmd = cmd
            && !ks.modifiers.shift
            && !ks.modifiers.alt
            && (ks.key.eq_ignore_ascii_case("k")
                || ks.key.eq_ignore_ascii_case("b")
                || ks.key.eq_ignore_ascii_case("m")
                || ks.key.eq_ignore_ascii_case("o"));
        let is_ctrl_tab = ks.modifiers.control && !ks.modifiers.alt && ks.key == "tab";
        let is_alt_floor = ks.modifiers.alt
            && !cmd
            && !ks.modifiers.shift
            && matches!(ks.key.as_str(), "1" | "2" | "3");
        if is_global_cmd || is_ctrl_tab || is_alt_floor {
            return;
        }

        // Cmd+V (macOS) or Ctrl+Shift+V (cross-platform) -> bracketed paste from clipboard
        let is_paste = (ks.modifiers.platform && !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("v"))
            || (ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("v"));
        if is_paste {
            if let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
            {
                let guard = self.session.lock();
                if let Some(s) = guard.as_ref() {
                    let bracketed = s.term.mode().contains(TermMode::BRACKETED_PASTE);
                    let mut payload = Vec::new();
                    if bracketed {
                        payload.extend_from_slice(b"\x1b[200~");
                    }
                    payload.extend_from_slice(text.as_bytes());
                    if bracketed {
                        payload.extend_from_slice(b"\x1b[201~");
                    }
                    let _ = s.tx_cmd.send(AttachCmd::Input(payload));
                }
            }
            cx.stop_propagation();
            return;
        }

        let guard = self.session.lock();
        let Some(s) = guard.as_ref() else {
            return;
        };
        let app_cursor = s.term.mode().contains(TermMode::APP_CURSOR);
        if let Some(bytes) = keystroke_to_vt(ks, app_cursor) {
            let _ = s.tx_cmd.send(AttachCmd::Input(bytes));
            cx.stop_propagation();
        }
    }

    fn handle_mouse_down(
        &mut self,
        _event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle);
        if let Some(s) = self.session.lock().as_ref() {
            let _ = s.tx_cmd.send(AttachCmd::Focus(true));
        }
        cx.notify();
    }

    fn handle_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lines = match event.delta {
            ScrollDelta::Lines(p) => (p.y * 3.0).round() as i32,
            ScrollDelta::Pixels(p) => (f32::from(p.y) / self.cell_h).round() as i32,
        };
        if lines != 0 {
            if let Some(s) = self.session.lock().as_mut() {
                s.term.scroll_display(Scroll::Delta(lines));
            }
            cx.notify();
        }
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session_arc = Arc::clone(&self.session);
        let theme = *self.theme.lock();
        let cell_w = self.cell_w;
        let cell_h = self.cell_h;
        let focused = self.focus_handle.is_focused(window);
        let font_family: SharedString = platform_mono_font().into();
        let font_size = px(13.0);

        let note = self
            .session
            .lock()
            .as_ref()
            .and_then(|s| s.status_note.clone());

        div()
            .id("shoal-terminal-view")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb_to_rgba(theme.bg.0, theme.bg.1, theme.bg.2))
            .track_focus(&self.focus_handle)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_scroll_wheel(cx.listener(Self::handle_scroll_wheel))
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, _window: &mut Window, _cx: &mut App| bounds,
                    move |bounds: Bounds<Pixels>,
                          _prepaint: Bounds<Pixels>,
                          window: &mut Window,
                          cx: &mut App| {
                        // Paint terminal background
                        window.paint_quad(fill(
                            bounds,
                            rgb_to_rgba(theme.bg.0, theme.bg.1, theme.bg.2),
                        ));

                        let pad_x = 18.0f32;
                        let pad_y = 14.0f32;
                        let inner_w = (f32::from(bounds.size.width) - pad_x * 2.0).max(cell_w);
                        let inner_h = (f32::from(bounds.size.height) - pad_y * 2.0).max(cell_h);
                        let target_cols = ((inner_w / cell_w).floor() as u16).clamp(20, 300);
                        let target_rows = ((inner_h / cell_h).floor() as u16).clamp(6, 120);

                        let mut guard = session_arc.lock();
                        let Some(s) = guard.as_mut() else {
                            return;
                        };

                        if s.cols != target_cols || s.rows != target_rows {
                            s.cols = target_cols;
                            s.rows = target_rows;
                            s.term.resize(TermSize {
                                cols: target_cols as usize,
                                rows: target_rows as usize,
                            });
                            let _ = s.tx_cmd.send(AttachCmd::Resize {
                                cols: target_cols,
                                rows: target_rows,
                            });
                        }

                        let cols = s.cols as usize;
                        let rows = s.rows as usize;
                        let content = s.term.renderable_content();
                        let display_offset = content.display_offset as i32;
                        let cursor = content.cursor;

                        let mut grid_rows: Vec<Vec<(char, (u8, u8, u8), Option<(u8, u8, u8)>, bool)>> =
                            vec![vec![(' ', theme.fg, None, false); cols]; rows];

                        for indexed in content.display_iter {
                            let row_i = indexed.point.line.0 + display_offset;
                            let col_i = indexed.point.column.0;
                            if row_i < 0 || row_i >= rows as i32 || col_i >= cols {
                                continue;
                            }
                            let cell = indexed.cell;
                            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                                continue;
                            }
                            let mut fg = theme.resolve(cell.fg);
                            let mut bg = match cell.bg {
                                Color::Named(NamedColor::Background) => None,
                                other => Some(theme.resolve(other)),
                            };
                            if cell.flags.contains(Flags::INVERSE) {
                                let old_bg = bg.unwrap_or(theme.bg);
                                bg = Some(fg);
                                fg = old_bg;
                            }
                            if cell.flags.contains(Flags::DIM) {
                                fg = (
                                    ((fg.0 as u16 + theme.bg.0 as u16) / 2) as u8,
                                    ((fg.1 as u16 + theme.bg.1 as u16) / 2) as u8,
                                    ((fg.2 as u16 + theme.bg.2 as u16) / 2) as u8,
                                );
                            }
                            let bold = cell.flags.contains(Flags::BOLD);
                            let ch = if cell.c == '\0' { ' ' } else { cell.c };
                            grid_rows[row_i as usize][col_i] = (ch, fg, bg, bold);
                        }

                        let normal_font = Font {
                            family: font_family.clone(),
                            features: FontFeatures::default(),
                            fallbacks: None,
                            weight: FontWeight::NORMAL,
                            style: FontStyle::Normal,
                        };
                        let bold_font = Font {
                            family: font_family.clone(),
                            features: FontFeatures::default(),
                            fallbacks: None,
                            weight: FontWeight::BOLD,
                            style: FontStyle::Normal,
                        };

                        let line_height = px(cell_h);
                        let force_w = Some(px(cell_w));
                        let origin_x = bounds.origin.x + px(pad_x);
                        let origin_y = bounds.origin.y + px(pad_y);
                        let mut line_str = String::with_capacity(cols * 2);
                        let mut runs: Vec<TextRun> = Vec::with_capacity(cols / 2);

                        for (r_idx, row_cells) in grid_rows.iter().enumerate() {
                            let y = origin_y + px(r_idx as f32 * cell_h);

                            // Batched background quads
                            let mut c = 0;
                            while c < row_cells.len() {
                                if let Some(bg_col) = row_cells[c].2 {
                                    let start = c;
                                    while c < row_cells.len() && row_cells[c].2 == Some(bg_col) {
                                        c += 1;
                                    }
                                    let x = origin_x + px(start as f32 * cell_w);
                                    let w = px((c - start) as f32 * cell_w);
                                    window.paint_quad(fill(
                                        Bounds::new(Point::new(x, y), Size::new(w, line_height)),
                                        rgb_to_rgba(bg_col.0, bg_col.1, bg_col.2),
                                    ));
                                } else {
                                    c += 1;
                                }
                            }

                            let last_non_space = row_cells
                                .iter()
                                .rposition(|cell| cell.0 != ' ')
                                .map(|i| i + 1)
                                .unwrap_or(0);
                            if last_non_space == 0 {
                                continue;
                            }

                            line_str.clear();
                            runs.clear();
                            let mut cur_style: Option<((u8, u8, u8), bool)> = None;
                            let mut run_len = 0usize;

                            for &(ch, fg, _, bold) in &row_cells[..last_non_space] {
                                let style = (fg, bold);
                                let blen = ch.len_utf8();
                                if cur_style == Some(style) {
                                    run_len += blen;
                                } else {
                                    if let Some((rgb, b)) = cur_style
                                        && run_len > 0
                                    {
                                        runs.push(TextRun {
                                            len: run_len,
                                            font: if b {
                                                bold_font.clone()
                                            } else {
                                                normal_font.clone()
                                            },
                                            color: Hsla::from(rgb_to_rgba(rgb.0, rgb.1, rgb.2)),
                                            background_color: None,
                                            underline: None,
                                            strikethrough: None,
                                        });
                                    }
                                    cur_style = Some(style);
                                    run_len = blen;
                                }
                                line_str.push(ch);
                            }
                            if let Some((rgb, b)) = cur_style
                                && run_len > 0
                            {
                                runs.push(TextRun {
                                    len: run_len,
                                    font: if b {
                                        bold_font.clone()
                                    } else {
                                        normal_font.clone()
                                    },
                                    color: Hsla::from(rgb_to_rgba(rgb.0, rgb.1, rgb.2)),
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                });
                            }

                            let shaped = window.text_system().shape_line(
                                SharedString::from(line_str.clone()),
                                font_size,
                                &runs,
                                force_w,
                            );
                            let _ = shaped.paint(point(origin_x, y), line_height, window, cx);
                        }

                        // Paint cursor when visible on screen
                        let cur_row = cursor.point.line.0 + display_offset;
                        let cur_col = cursor.point.column.0;
                        if display_offset == 0 && cur_row >= 0 && (cur_row as usize) < rows && cur_col < cols {
                            let cx_px = origin_x + px(cur_col as f32 * cell_w);
                            let cy_px = origin_y + px(cur_row as f32 * cell_h);
                            let cursor_w = if focused { px(cell_w) } else { px(2.0) };
                            let mut cursor_color =
                                rgb_to_rgba(theme.cursor.0, theme.cursor.1, theme.cursor.2);
                            cursor_color.a = if focused { 0.42 } else { 0.25 };
                            window.paint_quad(fill(
                                Bounds::new(Point::new(cx_px, cy_px), Size::new(cursor_w, line_height)),
                                cursor_color,
                            ));
                        }
                    },
                )
                .size_full(),
            )
            .when_some(note, |el, msg| {
                el.child(
                    div()
                        .absolute()
                        .top(px(8.0))
                        .right(px(12.0))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .bg(rgb_to_rgba(22, 30, 43))
                        .text_xs()
                        .text_color(rgb_to_rgba(148, 163, 184))
                        .child(msg),
                )
            })
    }
}
