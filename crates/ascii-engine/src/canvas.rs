use crate::grid::{AsciiGrid, ColorRgb, HitTarget};
use crate::scene::{AsciiScene, FloatingLabel, SceneAgent, SceneKind, ScenePalette};
use crate::scenes::deck::DeckScene;
use crate::scenes::koi::KoiScene;
use crate::scenes::reef::ReefScene;
use gpui::{
    App, Bounds, Context, Corners, Font, FontFeatures, FontStyle, FontWeight, Hsla, MouseButton,
    MouseDownEvent, PaintQuad, Pixels, Point, Render, Rgba, SharedString, Size, TextRun, Window,
    canvas, div, fill, point, prelude::*, px,
};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Instant;

/// Event emitted when the user clicks an agent inside the 60fps ASCII canvas.
#[derive(Debug, Clone)]
pub struct AgentClicked {
    pub address: String,
}

struct EngineCore {
    scene_kind: SceneKind,
    palette: ScenePalette,
    scene: Box<dyn AsciiScene>,
    grid: AsciiGrid,
    hits: Vec<HitTarget>,
    labels: Vec<FloatingLabel>,
    agents: Vec<SceneAgent>,
    started: Instant,
    last_step: Instant,
    last_bounds: Bounds<Pixels>,
    cell_w: f32,
    cell_h: f32,
    paused: bool,
    fps_ema: f32,
}

impl EngineCore {
    fn new(kind: SceneKind, palette: ScenePalette) -> Self {
        let now = Instant::now();
        Self {
            scene_kind: kind,
            palette,
            scene: make_scene(kind, palette),
            grid: AsciiGrid::new(120, 42, palette.bg),
            hits: Vec::new(),
            labels: Vec::new(),
            agents: Vec::new(),
            started: now,
            last_step: now,
            last_bounds: Bounds::default(),
            cell_w: 8.4,
            cell_h: 13.5,
            paused: false,
            fps_ema: 60.0,
        }
    }
}

fn make_scene(kind: SceneKind, palette: ScenePalette) -> Box<dyn AsciiScene> {
    match kind {
        SceneKind::Koi => Box::new(KoiScene::new(palette)),
        SceneKind::Reef => Box::new(ReefScene::new(palette)),
        SceneKind::Deck => Box::new(DeckScene::new(palette)),
    }
}

/// Self-contained GPUI view that animates & GPU-paints an `AsciiScene` at 60fps
/// completely decoupled from UI layout chrome.
pub struct AsciiStageView {
    core: Arc<Mutex<EngineCore>>,
}

impl gpui::EventEmitter<AgentClicked> for AsciiStageView {}

impl AsciiStageView {
    pub fn new(kind: SceneKind, palette: ScenePalette) -> Self {
        Self {
            core: Arc::new(Mutex::new(EngineCore::new(kind, palette))),
        }
    }

    pub fn set_palette(&mut self, palette: ScenePalette, cx: &mut Context<Self>) {
        {
            let mut core = self.core.lock();
            core.palette = palette;
            core.scene.set_palette(palette);
        }
        cx.notify();
    }

    pub fn set_scene(&mut self, kind: SceneKind, cx: &mut Context<Self>) {
        {
            let mut core = self.core.lock();
            if core.scene_kind == kind {
                return;
            }
            core.scene_kind = kind;
            let cols = core.grid.cols;
            let rows = core.grid.rows;
            let agents = core.agents.clone();
            let palette = core.palette;
            let mut next = make_scene(kind, palette);
            next.sync(&agents, cols, rows);
            core.scene = next;
        }
        cx.notify();
    }

    pub fn scene_kind(&self) -> SceneKind {
        self.core.lock().scene_kind
    }

    pub fn set_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        {
            let mut core = self.core.lock();
            if core.paused == paused {
                return;
            }
            core.paused = paused;
            if !paused {
                core.last_step = Instant::now();
            }
        }
        cx.notify();
    }

    pub fn sync_agents(&mut self, agents: Vec<SceneAgent>, cx: &mut Context<Self>) {
        {
            let mut core = self.core.lock();
            let cols = core.grid.cols;
            let rows = core.grid.rows;
            core.scene.sync(&agents, cols, rows);
            core.agents = agents;
        }
        cx.notify();
    }

    pub fn drop_prompt(&mut self, address: &str, preview: &str, cx: &mut Context<Self>) {
        {
            let mut core = self.core.lock();
            core.scene.drop_prompt(address, preview);
        }
        cx.notify();
    }

    pub fn current_fps(&self) -> f32 {
        self.core.lock().fps_ema
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hit_addr = {
            let mut core = self.core.lock();
            let origin = core.last_bounds.origin;
            let local_x = f32::from(event.position.x - origin.x);
            let local_y = f32::from(event.position.y - origin.y);
            let col = local_x / core.cell_w;
            let row = local_y / core.cell_h;
            let hit = core
                .hits
                .iter()
                .filter(|h| h.contains(col, row))
                .max_by(|a, b| {
                    a.priority
                        .partial_cmp(&b.priority)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|h| h.address.clone());
            core.scene.tap(col, row);
            hit
        };
        if let Some(address) = hit_addr {
            cx.emit(AgentClicked { address });
        }
        cx.notify();
    }
}

impl Render for AsciiStageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let core = Arc::clone(&self.core);
        let is_active = window.is_window_active();
        let paused = {
            let c = core.lock();
            c.paused
        };

        if !paused && is_active {
            window.request_animation_frame();
        }

        let core_for_paint = Arc::clone(&self.core);
        let mono_family: SharedString = "Consolas".into();
        let ui_family: SharedString = "Segoe UI".into();
        let mono_size = px(11.5);
        let pill_font_size = px(11.5);

        div()
            .id("shoal-ascii-stage")
            .size_full()
            .overflow_hidden()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, _window: &mut Window, _cx: &mut App| bounds,
                    move |bounds: Bounds<Pixels>,
                          _prepaint: Bounds<Pixels>,
                          window: &mut Window,
                          cx: &mut App| {
                        let mut core = core_for_paint.lock();
                        core.last_bounds = bounds;

                        let cell_w = core.cell_w;
                        let cell_h = core.cell_h;
                        let width_px = f32::from(bounds.size.width).max(1.0);
                        let height_px = f32::from(bounds.size.height).max(1.0);
                        let cols = ((width_px / cell_w).floor() as usize).clamp(24, 280);
                        let rows = ((height_px / cell_h).floor() as usize).clamp(10, 120);

                        let now = Instant::now();
                        let dt = (now - core.last_step).as_secs_f32();
                        core.last_step = now;
                        if dt > 0.0005 && dt < 0.5 {
                            let inst_fps = (1.0 / dt).clamp(1.0, 240.0);
                            core.fps_ema = core.fps_ema * 0.9 + inst_fps * 0.1;
                        }
                        let now_sec = (now - core.started).as_secs_f32();
                        let palette = core.palette;

                        core.grid.resize(cols, rows);
                        if !core.paused {
                            core.scene.step(dt, now_sec, cols, rows);
                        }
                        let EngineCore {
                            scene,
                            grid,
                            hits,
                            labels,
                            ..
                        } = &mut *core;
                        scene.paint(grid, hits, labels, now_sec);

                        // 1. Paint solid pond water bed
                        window.paint_quad(fill(bounds, grid.bg_color.to_rgba()));

                        let normal_font = Font {
                            family: mono_family.clone(),
                            features: FontFeatures::default(),
                            fallbacks: None,
                            weight: FontWeight::NORMAL,
                            style: FontStyle::Normal,
                        };
                        let bold_font = Font {
                            family: mono_family.clone(),
                            features: FontFeatures::default(),
                            fallbacks: None,
                            weight: FontWeight::SEMIBOLD,
                            style: FontStyle::Normal,
                        };

                        let line_height = px(cell_h);
                        let force_w = Some(px(cell_w));
                        let mut line_str = String::with_capacity(cols * 2);
                        let mut runs: Vec<TextRun> = Vec::with_capacity(cols / 2);

                        // 2. Paint ASCII cell rows: batched bg quads + single shaped line per row
                        for row_idx in 0..grid.rows {
                            let row_cells = grid.row_slice(row_idx);
                            let y = bounds.origin.y + px(row_idx as f32 * cell_h);

                            let mut col = 0;
                            while col < row_cells.len() {
                                if let Some(bg_col) = row_cells[col].bg {
                                    let start = col;
                                    while col < row_cells.len() && row_cells[col].bg == Some(bg_col)
                                    {
                                        col += 1;
                                    }
                                    let x = bounds.origin.x + px(start as f32 * cell_w + 0.4);
                                    let w = px(((col - start) as f32 * cell_w - 0.8).max(1.0));
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            Point::new(x, y + px(0.4)),
                                            Size::new(w, px((cell_h - 0.8).max(1.0))),
                                        ),
                                        bg_col.to_rgba(),
                                    ));
                                } else {
                                    col += 1;
                                }
                            }

                            let last_non_space = row_cells
                                .iter()
                                .rposition(|c| c.ch != ' ')
                                .map(|i| i + 1)
                                .unwrap_or(0);
                            if last_non_space == 0 {
                                continue;
                            }

                            line_str.clear();
                            runs.clear();
                            let mut run_fg: Option<(ColorRgb, bool)> = None;
                            let mut run_bytes: usize = 0;

                            for cell in &row_cells[..last_non_space] {
                                let key = (cell.fg, cell.bold);
                                let ch_len = cell.ch.len_utf8();
                                if run_fg == Some(key) {
                                    run_bytes += ch_len;
                                } else {
                                    if let Some((fg, bold)) = run_fg
                                        && run_bytes > 0
                                    {
                                        runs.push(TextRun {
                                            len: run_bytes,
                                            font: if bold {
                                                bold_font.clone()
                                            } else {
                                                normal_font.clone()
                                            },
                                            color: Hsla::from(fg.to_rgba()),
                                            background_color: None,
                                            underline: None,
                                            strikethrough: None,
                                        });
                                    }
                                    run_fg = Some(key);
                                    run_bytes = ch_len;
                                }
                                line_str.push(cell.ch);
                            }
                            if let Some((fg, bold)) = run_fg
                                && run_bytes > 0
                            {
                                runs.push(TextRun {
                                    len: run_bytes,
                                    font: if bold {
                                        bold_font.clone()
                                    } else {
                                        normal_font.clone()
                                    },
                                    color: Hsla::from(fg.to_rgba()),
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                });
                            }

                            let shaped = window.text_system().shape_line(
                                SharedString::from(line_str.clone()),
                                mono_size,
                                &runs,
                                force_w,
                            );
                            let _ = shaped.paint(
                                point(bounds.origin.x, y),
                                line_height,
                                window,
                                cx,
                            );
                        }

                        // 3. Paint clean ChatGPT-style floating frosted sans-serif pills over active koi
                        let pill_font = Font {
                            family: ui_family.clone(),
                            features: FontFeatures::default(),
                            fallbacks: None,
                            weight: FontWeight::MEDIUM,
                            style: FontStyle::Normal,
                        };
                        let mut pill_rgba = palette.pill_bg.to_rgba();
                        pill_rgba.a = 0.90;

                        for lbl in labels.iter() {
                            let run = TextRun {
                                len: lbl.text.len(),
                                font: pill_font.clone(),
                                color: Hsla::from(palette.fg.to_rgba()),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            let shaped = window.text_system().shape_line(
                                SharedString::from(lbl.text.clone()),
                                pill_font_size,
                                &[run],
                                None,
                            );
                            let tw = f32::from(shaped.width);
                            let pill_w = tw + 26.0;
                            let pill_h = 22.0f32;
                            let center_x = (lbl.col * cell_w)
                                .clamp(pill_w * 0.5 + 14.0, (width_px - pill_w * 0.5 - 14.0).max(pill_w * 0.5 + 14.0));
                            let top_y = (lbl.row * cell_h)
                                .clamp(56.0, (height_px - pill_h - 110.0).max(56.0));

                            let pill_bounds = Bounds::new(
                                Point::new(bounds.origin.x + px(center_x - pill_w * 0.5), bounds.origin.y + px(top_y)),
                                Size::new(px(pill_w), px(pill_h)),
                            );
                            window.paint_quad(PaintQuad {
                                bounds: pill_bounds,
                                corner_radii: Corners::all(px(11.0)),
                                background: pill_rgba.into(),
                                border_widths: gpui::Edges::all(px(1.0)),
                                border_color: Hsla::from(Rgba {
                                    r: palette.dim.r as f32 / 255.0,
                                    g: palette.dim.g as f32 / 255.0,
                                    b: palette.dim.b as f32 / 255.0,
                                    a: if lbl.selected { 0.55 } else { 0.25 },
                                }),
                                border_style: gpui::BorderStyle::Solid,
                            });

                            // Status dot
                            let dot_bounds = Bounds::new(
                                Point::new(
                                    pill_bounds.origin.x + px(8.0),
                                    pill_bounds.origin.y + px((pill_h - 6.0) * 0.5),
                                ),
                                Size::new(px(6.0), px(6.0)),
                            );
                            window.paint_quad(PaintQuad {
                                bounds: dot_bounds,
                                corner_radii: Corners::all(px(3.0)),
                                background: lbl.dot_color.to_rgba().into(),
                                border_widths: gpui::Edges::default(),
                                border_color: Hsla::transparent_black(),
                                border_style: gpui::BorderStyle::Solid,
                            });

                            let _ = shaped.paint(
                                Point::new(
                                    pill_bounds.origin.x + px(18.0),
                                    pill_bounds.origin.y + px(3.0),
                                ),
                                px(16.0),
                                window,
                                cx,
                            );
                        }
                    },
                )
                .size_full(),
            )
    }
}
