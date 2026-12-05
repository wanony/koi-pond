use crate::grid::{AsciiGrid, ColorRgb, HitTarget};
use crate::scene::{
    AsciiScene, CastPreset, CompanionKind, FloatingLabel, PondMetrics, SceneAgent, SceneKind,
    ScenePalette, SpriteDraw, WeatherMode,
};
use crate::scenes::deck::DeckScene;
use crate::scenes::koi::KoiScene;
use crate::scenes::reef::ReefScene;
use crate::sprites::SpriteAtlas;
use gpui::{
    App, Bounds, Context, Corners, Font, FontFeatures, FontStyle, FontWeight, Hsla, MouseButton,
    MouseDownEvent, PaintQuad, Pixels, Point, Render, Rgba, SharedString, Size, TextRun, Window,
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px,
};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Instant;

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

fn platform_ui_font() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        ".AppleSystemUIFont"
    }
    #[cfg(target_os = "windows")]
    {
        "Segoe UI"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Sans"
    }
}

/// Event emitted when the user clicks an agent inside the 60fps ASCII canvas.
#[derive(Debug, Clone)]
pub struct AgentClicked {
    pub address: String,
}

/// Event emitted when the user clicks an interactive Journey to the West companion or lily pad cluster.
#[derive(Debug, Clone)]
pub struct CompanionClicked {
    pub kind: CompanionKind,
}

struct EngineCore {
    scene_kind: SceneKind,
    cast_preset: CastPreset,
    weather: WeatherMode,
    palette: ScenePalette,
    metrics: PondMetrics,
    scene: Box<dyn AsciiScene>,
    grid: AsciiGrid,
    hits: Vec<HitTarget>,
    labels: Vec<FloatingLabel>,
    sprites: Vec<SpriteDraw>,
    agents: Vec<SceneAgent>,
    started: Instant,
    last_step: Instant,
    last_bounds: Bounds<Pixels>,
    cell_w: f32,
    cell_h: f32,
    top_safe_px: f32,
    bottom_safe_px: f32,
    paused: bool,
    fps_ema: f32,
}

impl EngineCore {
    fn new(kind: SceneKind, palette: ScenePalette) -> Self {
        let now = Instant::now();
        Self {
            scene_kind: kind,
            cast_preset: CastPreset::All5,
            weather: WeatherMode::Drizzle,
            palette,
            metrics: PondMetrics {
                connected: true,
                ..PondMetrics::default()
            },
            scene: make_scene(kind, palette),
            grid: AsciiGrid::new(120, 42, palette.bg),
            hits: Vec::new(),
            labels: Vec::new(),
            sprites: Vec::new(),
            agents: Vec::new(),
            started: now,
            last_step: now,
            last_bounds: Bounds::default(),
            cell_w: 8.4,
            cell_h: 13.5,
            top_safe_px: 58.0,
            bottom_safe_px: 175.0,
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

/// Self-contained GPUI view that animates & GPU-paints an `AsciiScene` + Style B pixel sprites
/// at 60fps completely decoupled from UI layout chrome.
pub struct AsciiStageView {
    core: Arc<Mutex<EngineCore>>,
}

impl gpui::EventEmitter<AgentClicked> for AsciiStageView {}
impl gpui::EventEmitter<CompanionClicked> for AsciiStageView {}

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
            let cast_preset = core.cast_preset;
            let weather = core.weather;
            let metrics = core.metrics;
            let mut next = make_scene(kind, palette);
            next.set_cast_preset(cast_preset);
            next.set_weather(weather);
            next.set_metrics(metrics);
            next.sync(&agents, cols, rows);
            core.scene = next;
        }
        cx.notify();
    }

    pub fn scene_kind(&self) -> SceneKind {
        self.core.lock().scene_kind
    }

    pub fn set_cast_preset(&mut self, preset: CastPreset, cx: &mut Context<Self>) {
        {
            let mut core = self.core.lock();
            core.cast_preset = preset;
            core.scene.set_cast_preset(preset);
        }
        cx.notify();
    }

    pub fn cast_preset(&self) -> CastPreset {
        self.core.lock().cast_preset
    }

    pub fn set_weather(&mut self, weather: WeatherMode, cx: &mut Context<Self>) {
        {
            let mut core = self.core.lock();
            core.weather = weather;
            core.scene.set_weather(weather);
        }
        cx.notify();
    }

    pub fn weather(&self) -> WeatherMode {
        self.core.lock().weather
    }

    pub fn set_safe_insets(&mut self, top_px: f32, bottom_px: f32) {
        let mut core = self.core.lock();
        core.top_safe_px = top_px.max(48.0);
        core.bottom_safe_px = bottom_px.max(48.0);
    }

    pub fn set_voice_level(&mut self, level: f32) {
        let mut core = self.core.lock();
        core.scene.set_voice_level(level);
    }

    pub fn set_metrics(&mut self, metrics: PondMetrics) {
        let mut core = self.core.lock();
        core.metrics = metrics;
        core.scene.set_metrics(metrics);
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

    pub fn trigger_completion(&mut self, address: &str, cx: &mut Context<Self>) {
        {
            let mut core = self.core.lock();
            core.scene.trigger_completion(address);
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
        let (hit_addr, hit_companion) = {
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
            if hit.is_some() {
                (hit, None)
            } else {
                let comp = core.scene.tap(col, row);
                (None, comp)
            }
        };
        if let Some(address) = hit_addr {
            cx.emit(AgentClicked { address });
        } else if let Some(kind) = hit_companion {
            cx.emit(CompanionClicked { kind });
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
        let mono_family: SharedString = platform_mono_font().into();
        let ui_family: SharedString = platform_ui_font().into();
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
                        let is_portrait = height_px > width_px * 1.05 || width_px < 760.0;

                        // Supports ultrawide AND 4K portrait monitors cleanly (up to 320 cols x 260 rows)
                        let cols = ((width_px / cell_w).floor() as usize).clamp(24, 320);
                        let rows = ((height_px / cell_h).floor() as usize).clamp(10, 260);
                        let top_safe_rows = core.top_safe_px / cell_h;
                        let bottom_safe_rows = core.bottom_safe_px / cell_h;

                        let now = Instant::now();
                        let dt = (now - core.last_step).as_secs_f32();
                        core.last_step = now;
                        if dt > 0.0005 && dt < 0.5 {
                            let inst_fps = (1.0 / dt).clamp(1.0, 240.0);
                            core.fps_ema = core.fps_ema * 0.9 + inst_fps * 0.1;
                        }
                        let now_sec = (now - core.started).as_secs_f32();
                        let palette = core.palette;
                        let top_px_clamp = core.top_safe_px;
                        let bottom_px_clamp = core.bottom_safe_px;

                        core.grid.resize(cols, rows);
                        core.scene
                            .set_layout_metrics(is_portrait, top_safe_rows, bottom_safe_rows);
                        if !core.paused {
                            core.scene.step(dt, now_sec, cols, rows);
                        }
                        let EngineCore {
                            scene,
                            grid,
                            hits,
                            labels,
                            sprites,
                            ..
                        } = &mut *core;
                        scene.paint(grid, hits, labels, now_sec);
                        scene.paint_sprites(sprites, now_sec);

                        // 1. Paint pure velvety seamless pond water bed:
                        //    Smooth wide 4-shore bathymetry depth fades (zero stacked ovals, zero stripes).
                        window.paint_quad(fill(bounds, palette.bg.to_rgba()));

                        let deep_solid = palette.water_deep.to_rgba();
                        let deep_clear = Rgba { a: 0.0, ..deep_solid };
                        let deep_top = Rgba { a: 0.68, ..deep_solid };
                        let deep_bot = Rgba { a: 0.78, ..deep_solid };
                        let deep_side = Rgba { a: 0.48, ..deep_solid };

                        // Top shore depth fade (top -> open basin)
                        window.paint_quad(fill(
                            Bounds::new(bounds.origin, Size::new(bounds.size.width, px(height_px * 0.38))),
                            linear_gradient(
                                180.0,
                                linear_color_stop(deep_top, 0.0),
                                linear_color_stop(deep_clear, 1.0),
                            ),
                        ));
                        // Bottom deep pool fade (bottom -> open basin)
                        let bot_h = height_px * 0.40;
                        window.paint_quad(fill(
                            Bounds::new(
                                Point::new(bounds.origin.x, bounds.origin.y + px(height_px - bot_h)),
                                Size::new(bounds.size.width, px(bot_h)),
                            ),
                            linear_gradient(
                                0.0,
                                linear_color_stop(deep_bot, 0.0),
                                linear_color_stop(deep_clear, 1.0),
                            ),
                        ));
                        // Left & right bank depth fades
                        let side_w = width_px * 0.25;
                        window.paint_quad(fill(
                            Bounds::new(bounds.origin, Size::new(px(side_w), bounds.size.height)),
                            linear_gradient(
                                90.0,
                                linear_color_stop(deep_side, 0.0),
                                linear_color_stop(deep_clear, 1.0),
                            ),
                        ));
                        window.paint_quad(fill(
                            Bounds::new(
                                Point::new(bounds.origin.x + px(width_px - side_w), bounds.origin.y),
                                Size::new(px(side_w), bounds.size.height),
                            ),
                            linear_gradient(
                                270.0,
                                linear_color_stop(deep_side, 0.0),
                                linear_color_stop(deep_clear, 1.0),
                            ),
                        ));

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

                        // 2. Paint ASCII cell rows (water shimmer, ripples, volumetric SDF koi, pellets)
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

                        // 3. Paint crisp Style B pixel-art sprites (lily pads, lotus, stone lantern, JTTW cast!)
                        let atlas = SpriteAtlas::global();
                        for sp in sprites.iter() {
                            let Some(cached) = atlas.get(sp.kind) else {
                                continue;
                            };
                            let dw = sp.width_px.max(8.0);
                            let dh = (dw * cached.aspect).max(8.0);
                            let cx_px = bounds.origin.x + px(sp.col * cell_w);
                            let cy_px = bounds.origin.y + px(sp.row * cell_h);

                            // Optional softly feathered ambient lantern / lotus / companion halo
                            if let Some((gcol, grad, galpha)) = sp.glow {
                                for (r_frac, a_frac) in [(1.0f32, 0.22f32), (0.70, 0.42), (0.42, 0.68)] {
                                    let r = grad * r_frac;
                                    let b = Bounds::new(
                                        Point::new(cx_px - px(r), cy_px - px(r)),
                                        Size::new(px(r * 2.0), px(r * 2.0)),
                                    );
                                    let mut c = gcol.to_rgba();
                                    c.a = galpha * a_frac;
                                    window.paint_quad(PaintQuad {
                                        bounds: b,
                                        corner_radii: Corners::all(px(r)),
                                        background: c.into(),
                                        border_widths: gpui::Edges::default(),
                                        border_color: Hsla::transparent_black(),
                                        border_style: gpui::BorderStyle::Solid,
                                    });
                                }
                            }

                            // Soft underwater shadow beneath floating pads & characters
                            if sp.shadow {
                                let sw = dw * 0.78;
                                let sh = (dh * 0.34).max(10.0);
                                let sb = Bounds::new(
                                    Point::new(
                                        cx_px - px(sw * 0.5) + px(4.0),
                                        cy_px + px(dh * sp.shadow_dy_frac) - px(sh * 0.5),
                                    ),
                                    Size::new(px(sw), px(sh)),
                                );
                                window.paint_quad(PaintQuad {
                                    bounds: sb,
                                    corner_radii: Corners::all(px(sh * 0.5)),
                                    background: Rgba {
                                        r: 0.06,
                                        g: 0.05,
                                        b: 0.05,
                                        a: 0.42,
                                    }
                                    .into(),
                                    border_widths: gpui::Edges::default(),
                                    border_color: Hsla::transparent_black(),
                                    border_style: gpui::BorderStyle::Solid,
                                });
                            }

                            let img_bounds = Bounds::new(
                                Point::new(cx_px - px(dw * 0.5), cy_px - px(dh * 0.5)),
                                Size::new(px(dw), px(dh)),
                            );
                            let render_img = if sp.flip_x {
                                Arc::clone(&cached.flipped)
                            } else {
                                Arc::clone(&cached.normal)
                            };
                            let _ = window.paint_image(
                                img_bounds,
                                Corners::default(),
                                render_img,
                                0,
                                false,
                            );
                        }

                        // 4. Paint clean floating frosted sans-serif pills over active koi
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
                            let center_x = (lbl.col * cell_w).clamp(
                                pill_w * 0.5 + 12.0,
                                (width_px - pill_w * 0.5 - 12.0).max(pill_w * 0.5 + 12.0),
                            );
                            let top_y = (lbl.row * cell_h).clamp(
                                top_px_clamp,
                                (height_px - pill_h - bottom_px_clamp.min(height_px * 0.45))
                                    .max(top_px_clamp),
                            );

                            let pill_bounds = Bounds::new(
                                Point::new(
                                    bounds.origin.x + px(center_x - pill_w * 0.5),
                                    bounds.origin.y + px(top_y),
                                ),
                                Size::new(px(pill_w), px(pill_h)),
                            );
                            window.paint_quad(PaintQuad {
                                bounds: pill_bounds,
                                corner_radii: Corners::all(px(11.0)),
                                background: pill_rgba.into(),
                                border_widths: gpui::Edges::all(px(1.0)),
                                border_color: Hsla::from(Rgba {
                                    r: palette.selected_ring.r as f32 / 255.0,
                                    g: palette.selected_ring.g as f32 / 255.0,
                                    b: palette.selected_ring.b as f32 / 255.0,
                                    a: if lbl.selected { 0.62 } else { 0.22 },
                                }),
                                border_style: gpui::BorderStyle::Solid,
                            });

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
