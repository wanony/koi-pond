use crate::grid::{AsciiGrid, ColorRgb, HitTarget, hash01, str_seed};
use crate::scene::{
    AsciiScene, CastPreset, CompanionKind, FloatingLabel, PondMetrics, SceneAgent, ScenePalette,
    SpriteDraw, SpriteKind, WeatherMode,
};
use herdr_client::AgentState;
use std::collections::{HashMap, HashSet};
use std::f32::consts::{PI, TAU};

const NODES: usize = 16;
const RAMP: &[char] = &['.', ':', ';', 't', '%', 'S', 'X', '8', '#', '@'];
const FIN_EDGE: &[char] = &['.', ',', '\'', '`'];
const CONTOUR_BODY: &[char] = &['-', '\\', '|', '/'];

#[derive(Clone, Copy)]
struct Vec2 {
    x: f32,
    y: f32,
}

impl Vec2 {
    fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    fn dist(self, other: Self) -> f32 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

#[derive(Clone, Copy)]
enum KoiVariety {
    Kohaku,
    Yamabuki,
    Showa,
    Asagi,
}

struct Koi {
    address: String,
    seed: u32,
    variety: KoiVariety,
    head: Vec2,
    heading: f32,
    ang_vel: f32,
    depth: f32,
    phase: f32,
    nodes: [Vec2; NODES],
    next_ripple_at: f32,
    next_wake_at: f32,
    dragon_until: f32,
}

struct Ripple {
    origin: Vec2,
    age: f32,
    max_age: f32,
    max_radius: f32,
    color: ColorRgb,
}

struct DelayedRipple {
    origin: Vec2,
    delay: f32,
    max_radius: f32,
    max_age: f32,
    color: ColorRgb,
}

struct Raindrop {
    start: Vec2,
    target: Vec2,
    age: f32,
    duration: f32,
    heavy: bool,
}

struct RainSplash {
    pos: Vec2,
    age: f32,
    max_age: f32,
    heavy: bool,
    color: ColorRgb,
}

struct WakeDrop {
    pos: Vec2,
    vel: Vec2,
    age: f32,
    max_age: f32,
    color: ColorRgb,
}

struct Pellet {
    address: String,
    from: Vec2,
    at: Vec2,
    age: f32,
    landed: bool,
    eaten: bool,
}

struct CloudPuff {
    pos: Vec2,
    vel: Vec2,
    age: f32,
    max_age: f32,
}

struct DriftingPetal {
    pos: Vec2,
    vel: Vec2,
    age: f32,
    max_age: f32,
    phase: f32,
    width_px: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PadCluster {
    /// NW cluster linked to actively working koi & sub-agents.
    Work,
    /// SE cluster linked to finished / ready-to-review turns.
    Ready,
}

struct PadProp {
    cluster: PadCluster,
    tier: u8,
    lx: f32,
    ly: f32,
    px: f32,
    py: f32,
    width_px: f32,
    phase: f32,
    flip_x: bool,
    show_portrait: bool,
    nudge_x: f32,
    nudge_y: f32,
}

/// Hybrid 60fps Volumetric ASCII Koi Pond + crisp Style B pixel-art flora & Journey to the West cast,
/// governed by invisible Feng Shui spatial balance (diagonal perimeter clusters, smooth Qu Shui
/// S-curves, continuous 3-wave caustic interference water, and unobstructed central open water)
/// with every lily pad and companion dynamically linked to live `herdr-core` agent telemetry.
pub struct KoiScene {
    palette: ScenePalette,
    agents: Vec<SceneAgent>,
    metrics: PondMetrics,
    koi: HashMap<String, Koi>,
    known_children: HashSet<String>,
    prev_states: HashMap<String, AgentState>,
    ripples: Vec<Ripple>,
    delayed_ripples: Vec<DelayedRipple>,
    raindrops: Vec<Raindrop>,
    splashes: Vec<RainSplash>,
    wakes: Vec<WakeDrop>,
    pellets: Vec<Pellet>,
    puffs: Vec<CloudPuff>,
    petals: Vec<DriftingPetal>,
    pads: Vec<PadProp>,
    cast_preset: CastPreset,
    weather: WeatherMode,
    is_portrait: bool,
    top_safe_rows: f32,
    bottom_safe_rows: f32,
    voice_level: f32,
    next_voice_ripple: f32,
    wukong_phase: f32,
    wukong_col: f32,
    wukong_row: f32,
    wukong_facing_left: bool,
    wukong_dash_until: f32,
    next_wukong_sparkle: f32,
    bajie_awake_until: f32,
    sanzang_aura_until: f32,
    wujing_aura_until: f32,
    horse_aura_until: f32,
    next_horse_ripple: f32,
    next_wujing_ripple: f32,
    next_ambient_ripple: f32,
    next_pad_ripple: f32,
    next_lotus_petal: f32,
    next_rain_at: f32,
    rain_seq: u32,
    water_clock: f32,
    now_sec: f32,
    cols: usize,
    rows: usize,
}

impl KoiScene {
    pub fn new(palette: ScenePalette) -> Self {
        // Feng Shui Diagonal Counterbalance:
        // 4 perimeter lily pads (2 NW Work cluster + 2 SE Ready/Harvest cluster) + Bajie's lily raft = 5 (Wu Xing)
        // in Landscape; 3 perimeter pads in Portrait so central vertical channel stays >55% open.
        let pads = vec![
            PadProp {
                cluster: PadCluster::Work,
                tier: 0,
                lx: 0.11,
                ly: 0.17,
                px: 0.16,
                py: 0.16,
                width_px: 76.0,
                phase: 0.4,
                flip_x: false,
                show_portrait: true,
                nudge_x: 0.0,
                nudge_y: 0.0,
            },
            PadProp {
                cluster: PadCluster::Work,
                tier: 1,
                lx: 0.19,
                ly: 0.25,
                px: 0.29,
                py: 0.23,
                width_px: 48.0,
                phase: 2.2,
                flip_x: true,
                show_portrait: true,
                nudge_x: 0.0,
                nudge_y: 0.0,
            },
            PadProp {
                cluster: PadCluster::Ready,
                tier: 0,
                lx: 0.90,
                ly: 0.80,
                px: 0.84,
                py: 0.79,
                width_px: 78.0,
                phase: 3.8,
                flip_x: true,
                show_portrait: true,
                nudge_x: 0.0,
                nudge_y: 0.0,
            },
            PadProp {
                cluster: PadCluster::Ready,
                tier: 1,
                lx: 0.83,
                ly: 0.87,
                px: 0.72,
                py: 0.86,
                width_px: 48.0,
                phase: 5.1,
                flip_x: false,
                show_portrait: false,
                nudge_x: 0.0,
                nudge_y: 0.0,
            },
        ];

        Self {
            palette,
            agents: Vec::new(),
            metrics: PondMetrics {
                connected: true,
                ..PondMetrics::default()
            },
            koi: HashMap::new(),
            known_children: HashSet::new(),
            prev_states: HashMap::new(),
            ripples: Vec::new(),
            delayed_ripples: Vec::new(),
            raindrops: Vec::new(),
            splashes: Vec::new(),
            wakes: Vec::new(),
            pellets: Vec::new(),
            puffs: Vec::new(),
            petals: Vec::new(),
            pads,
            cast_preset: CastPreset::All5,
            weather: WeatherMode::Drizzle,
            is_portrait: false,
            top_safe_rows: 4.5,
            bottom_safe_rows: 13.0,
            voice_level: 0.0,
            next_voice_ripple: 0.0,
            wukong_phase: 0.25,
            wukong_col: 60.0,
            wukong_row: 8.0,
            wukong_facing_left: false,
            wukong_dash_until: 0.0,
            next_wukong_sparkle: 0.8,
            bajie_awake_until: 0.0,
            sanzang_aura_until: 0.0,
            wujing_aura_until: 0.0,
            horse_aura_until: 0.0,
            next_horse_ripple: 2.2,
            next_wujing_ripple: 1.4,
            next_ambient_ripple: 2.8,
            next_pad_ripple: 2.4,
            next_lotus_petal: 4.5,
            next_rain_at: 0.25,
            rain_seq: 1,
            water_clock: 0.0,
            now_sec: 0.0,
            cols: 120,
            rows: 42,
        }
    }

    fn water_y_bounds(&self) -> (f32, f32) {
        let rows_f = self.rows as f32;
        let min_y = self.top_safe_rows.clamp(3.5, (rows_f * 0.45).max(4.0));
        let max_y = (rows_f - self.bottom_safe_rows)
            .clamp(min_y + 7.0, (rows_f - 3.0).max(min_y + 7.0));
        (min_y, max_y)
    }

    fn sprite_scale(&self) -> f32 {
        if self.is_portrait { 0.80 } else { 1.0 }
    }

    /// Computes a lily pad's live grid position including gentle current drift & koi nudges.
    fn pad_pos(&self, pad: &PadProp, now_sec: f32) -> (f32, f32) {
        let cols_f = self.cols as f32;
        let (min_y, max_y) = self.water_y_bounds();
        let span_y = (max_y - min_y).max(6.0);
        let cx = cols_f * (if self.is_portrait { pad.px } else { pad.lx })
            + (now_sec * 0.34 + pad.phase).sin() * 0.38
            + pad.nudge_x;
        let cy = min_y
            + span_y * (if self.is_portrait { pad.py } else { pad.ly })
            + (now_sec * 0.28 + pad.phase).cos() * 0.16
            + pad.nudge_y;
        (cx, cy)
    }

    /// Determines whether a lily pad is currently blooming (`PadLotus`) or calm (`PadDew`)
    /// directly from live agent work and completion state.
    fn pad_is_blooming(&self, pad: &PadProp) -> bool {
        let m = self.metrics;
        match (pad.cluster, pad.tier) {
            // NW anchor pad blooms whenever any agent is actively working or spawning sub-agents.
            (PadCluster::Work, 0) => m.working_count > 0 || m.subagent_count > 0,
            // NW inner pad blooms when multi-agent parallel work or sub-agent trees are running.
            (PadCluster::Work, _) => m.working_count >= 2 || m.subagent_count > 0,
            // SE anchor pad blooms whenever completed turns are ready to review or finished.
            (PadCluster::Ready, 0) => m.ready_count > 0 || m.done_count > 0,
            // SE inner pad blooms in full shoal harmony (connected, zero blockers, 2+ finished/ready).
            (PadCluster::Ready, _) => {
                m.connected && m.needs_you_count == 0 && (m.ready_count + m.done_count) >= 2
            }
        }
    }

    fn variety_for(address: &str, app: &str, seed: u32) -> KoiVariety {
        let lower = app.to_ascii_lowercase();
        if lower.contains("claude") {
            KoiVariety::Kohaku
        } else if lower.contains("codex") {
            KoiVariety::Yamabuki
        } else if lower.contains("gemini") {
            KoiVariety::Asagi
        } else if lower.contains("opencode") || lower.contains("shell") {
            KoiVariety::Showa
        } else {
            let _ = address;
            match seed % 4 {
                0 => KoiVariety::Kohaku,
                1 => KoiVariety::Yamabuki,
                2 => KoiVariety::Asagi,
                _ => KoiVariety::Showa,
            }
        }
    }

    fn spawn_koi(agent: &SceneAgent, cols: f32, min_y: f32, max_y: f32, existing: &[Vec2]) -> Koi {
        let seed = str_seed(&agent.address);
        let variety = Self::variety_for(&agent.address, &agent.app, seed);
        let span_y = (max_y - min_y).max(6.0);
        let mut best = Vec2::new(cols * 0.5, min_y + span_y * 0.5);
        let mut best_room = -1.0f32;
        for k in 0..10u32 {
            let p = Vec2::new(
                (0.20 + 0.60 * hash01(seed, 1 + 10 * k)) * cols,
                min_y + (0.18 + 0.64 * hash01(seed, 2 + 10 * k)) * span_y,
            );
            let room = existing.iter().fold(f32::INFINITY, |m, o| {
                m.min((p.x - o.x).powi(2) + ((p.y - o.y) * 2.0).powi(2))
            });
            if room > best_room {
                best_room = room;
                best = p;
            }
        }
        let heading = hash01(seed, 3) * TAU;
        let mut nodes = [best; NODES];
        for (i, n) in nodes.iter_mut().enumerate() {
            *n = Vec2::new(
                best.x - heading.cos() * i as f32 * 1.0,
                best.y - heading.sin() * i as f32 * 0.62,
            );
        }
        Koi {
            address: agent.address.clone(),
            seed,
            variety,
            head: best,
            heading,
            ang_vel: 0.0,
            depth: 0.60,
            phase: hash01(seed, 7) * TAU,
            nodes,
            next_ripple_at: 1.4 + hash01(seed, 11) * 2.8,
            next_wake_at: 0.15 + hash01(seed, 13) * 0.3,
            dragon_until: 0.0,
        }
    }

    fn rescale(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(24);
        let rows = rows.max(12);
        if cols == self.cols && rows == self.rows {
            return;
        }
        let fx = cols as f32 / self.cols as f32;
        let fy = rows as f32 / self.rows as f32;
        for k in self.koi.values_mut() {
            k.head.x *= fx;
            k.head.y *= fy;
            for n in &mut k.nodes {
                n.x *= fx;
                n.y *= fy;
            }
        }
        self.wukong_col *= fx;
        self.wukong_row *= fy;
        self.cols = cols;
        self.rows = rows;
    }

    fn emit_ripple(&mut self, origin: Vec2, max_radius: f32, max_age: f32, color: ColorRgb) {
        if self.ripples.len() < 76 {
            self.ripples.push(Ripple {
                origin,
                age: 0.0,
                max_age,
                max_radius,
                color,
            });
        }
    }

    fn emit_wake(&mut self, pos: Vec2, vel: Vec2, color: ColorRgb) {
        if self.wakes.len() < 48 {
            self.wakes.push(WakeDrop {
                pos,
                vel,
                age: 0.0,
                max_age: 1.35,
                color,
            });
        }
    }

    fn spawn_raindrop(&mut self, cols_f: f32, rows_f: f32, min_y: f32, max_y: f32) {
        if self.raindrops.len() >= 36 {
            return;
        }
        let s = self.rain_seq.wrapping_mul(2654435761);
        self.rain_seq = self.rain_seq.wrapping_add(1);
        let tx = (0.05 + 0.90 * hash01(s, 1)) * cols_f;
        let ty = (min_y * 0.65)
            + hash01(s, 2) * ((max_y + 3.0).min(rows_f - 2.0) - min_y * 0.65).max(4.0);
        // Exact (-1 col, +1 row) cell diagonal matches ASCII '╱' and '/' seamlessly!
        let fall_rows = 7.5 + hash01(s, 3) * 6.5;
        let duration = 0.22 + hash01(s, 4) * 0.16;
        let heavy = hash01(s, 5) > 0.58;
        self.raindrops.push(Raindrop {
            start: Vec2::new(tx + fall_rows, ty - fall_rows),
            target: Vec2::new(tx, ty),
            age: 0.0,
            duration,
            heavy,
        });
    }

    fn spawn_cloud_puff(&mut self, origin: Vec2) {
        for i in 0..10 {
            let a = (i as f32 / 10.0) * TAU;
            self.puffs.push(CloudPuff {
                pos: origin,
                vel: Vec2::new(a.cos() * 3.1, a.sin() * 1.6),
                age: 0.0,
                max_age: 1.4,
            });
        }
        self.wukong_dash_until = self.now_sec + 2.4;
    }

    fn spawn_petals_at(&mut self, origin: Vec2, count: usize) {
        for i in 0..count {
            let s = str_seed(&format!("p-{}-{i}", (self.now_sec * 100.0) as u32));
            self.petals.push(DriftingPetal {
                pos: Vec2::new(
                    origin.x + (hash01(s, 1) - 0.5) * 14.0,
                    origin.y + (hash01(s, 2) - 0.5) * 6.0,
                ),
                // Unified NE -> SW inward gentle breeze
                vel: Vec2::new(-1.1 - hash01(s, 3) * 0.9, 0.35 + hash01(s, 4) * 0.35),
                age: 0.0,
                max_age: 6.5,
                phase: hash01(s, 5) * TAU,
                width_px: 34.0 + hash01(s, 6) * 16.0,
            });
        }
    }

    fn bajie_pos(&self, now_sec: f32) -> (f32, f32) {
        let cols_f = self.cols as f32;
        let (min_y, max_y) = self.water_y_bounds();
        let span_y = (max_y - min_y).max(6.0);
        let x_frac = if self.is_portrait { 0.82 } else { 0.80 };
        let y_frac = if self.is_portrait { 0.56 } else { 0.60 };
        let excited_bob = if now_sec < self.bajie_awake_until {
            -((now_sec * 11.0).sin().abs() * 0.55)
        } else if self.metrics.ready_count > 0 {
            -((now_sec * 3.8).sin().abs() * 0.26)
        } else {
            0.0
        };
        (
            cols_f * x_frac + (now_sec * 0.42).sin() * 0.55,
            min_y + span_y * y_frac + (now_sec * 0.56).cos() * 0.22 + excited_bob,
        )
    }

    fn sanzang_pos(&self) -> (f32, f32) {
        let cols_f = self.cols as f32;
        let (min_y, max_y) = self.water_y_bounds();
        let span_y = (max_y - min_y).max(6.0);
        (
            cols_f * if self.is_portrait { 0.84 } else { 0.89 },
            min_y + span_y * if self.is_portrait { 0.26 } else { 0.28 },
        )
    }

    fn wujing_pos(&self) -> (f32, f32) {
        let cols_f = self.cols as f32;
        let (min_y, max_y) = self.water_y_bounds();
        let span_y = (max_y - min_y).max(6.0);
        (
            cols_f * if self.is_portrait { 0.15 } else { 0.10 },
            min_y + span_y * if self.is_portrait { 0.78 } else { 0.80 },
        )
    }

    fn horse_pos(&self) -> (f32, f32) {
        let cols_f = self.cols as f32;
        let (min_y, max_y) = self.water_y_bounds();
        let span_y = (max_y - min_y).max(6.0);
        (
            cols_f * if self.is_portrait { 0.14 } else { 0.085 },
            min_y + span_y * if self.is_portrait { 0.36 } else { 0.46 },
        )
    }

    /// Finds the highest-priority blocked/error koi so Sun Wukong can fly over and escort it.
    fn primary_blocked_koi(&self) -> Option<Vec2> {
        // Prefer selected blocked koi first, then first blocked koi in scene.
        let mut fallback: Option<Vec2> = None;
        for a in self.agents.iter().filter(|a| a.parent.is_none()) {
            if a.state.needs_attention()
                && let Some(k) = self.koi.get(&a.address)
            {
                if a.selected {
                    return Some(k.head);
                }
                if fallback.is_none() {
                    fallback = Some(k.head);
                }
            }
        }
        fallback
    }
}

fn wrap_angle(a: f32) -> f32 {
    a.sin().atan2(a.cos())
}

fn koi_girth(u: f32) -> f32 {
    if u < 0.72 {
        let t = u / 0.72;
        (PI * t.powf(0.58)).sin().max(0.24)
    } else {
        let t = (u - 0.72) / 0.28;
        0.22 + 0.36 * t * t
    }
}

impl AsciiScene for KoiScene {
    fn set_palette(&mut self, palette: ScenePalette) {
        self.palette = palette;
    }

    fn set_layout_metrics(&mut self, is_portrait: bool, top_safe_rows: f32, bottom_safe_rows: f32) {
        self.is_portrait = is_portrait;
        self.top_safe_rows = top_safe_rows.max(3.5);
        self.bottom_safe_rows = bottom_safe_rows.max(4.0);
    }

    fn set_cast_preset(&mut self, preset: CastPreset) {
        self.cast_preset = preset;
    }

    fn set_weather(&mut self, weather: WeatherMode) {
        self.weather = weather;
        if weather == WeatherMode::Clear {
            self.raindrops.clear();
        }
    }

    fn set_voice_level(&mut self, level: f32) {
        self.voice_level = level.clamp(0.0, 1.0);
    }

    fn set_metrics(&mut self, metrics: PondMetrics) {
        self.metrics = metrics;
    }

    fn trigger_completion(&mut self, address: &str) {
        let pos = if let Some(k) = self.koi.get_mut(address) {
            k.dragon_until = self.now_sec + 5.2;
            k.head
        } else {
            Vec2::new(self.cols as f32 * 0.5, self.rows as f32 * 0.45)
        };
        self.bajie_awake_until = self.now_sec + 3.8;
        self.spawn_petals_at(pos, 4);
        self.emit_ripple(pos, 12.0, 2.4, self.palette.accent);
        self.emit_ripple(pos, 8.5, 2.0, self.palette.ready);
    }

    fn sync(&mut self, agents: &[SceneAgent], cols: usize, rows: usize) {
        self.rescale(cols, rows);
        let (min_y, max_y) = self.water_y_bounds();

        // Detect newly spawned sub-agents (Wukong 72-Clones cloud burst!)
        let mut new_child_parents: Vec<String> = Vec::new();
        for a in agents {
            if let Some(parent) = &a.parent
                && self.known_children.insert(a.address.clone())
            {
                new_child_parents.push(parent.clone());
            }
        }
        let live_children: HashSet<&str> = agents
            .iter()
            .filter(|a| a.parent.is_some())
            .map(|a| a.address.as_str())
            .collect();
        self.known_children
            .retain(|id| live_children.contains(id.as_str()));

        // Detect agents newly transitioning to DoneUnread (Peach Blossoms + Dragon Gate shimmer!)
        let mut newly_completed: Vec<String> = Vec::new();
        for a in agents {
            let prev = self.prev_states.insert(a.address.clone(), a.state);
            if let Some(old_st) = prev
                && old_st != AgentState::DoneUnread
                && a.state == AgentState::DoneUnread
            {
                newly_completed.push(a.address.clone());
            }
        }

        // Keep live agent-state counts aligned with visible agents even before external set_metrics.
        let mut needs_n = 0usize;
        let mut ready_n = 0usize;
        let mut work_n = 0usize;
        let mut done_n = 0usize;
        let mut idle_n = 0usize;
        let mut sub_n = 0usize;
        for a in agents {
            if a.parent.is_some() {
                sub_n += 1;
            }
            match a.state {
                AgentState::Blocked | AgentState::Error => needs_n += 1,
                AgentState::DoneUnread => ready_n += 1,
                AgentState::Working => work_n += 1,
                AgentState::DoneRead => done_n += 1,
                AgentState::Idle | AgentState::Shell | AgentState::Finished => idle_n += 1,
            }
        }
        self.metrics.needs_you_count = needs_n;
        self.metrics.ready_count = ready_n;
        self.metrics.working_count = work_n;
        self.metrics.done_count = done_n;
        self.metrics.idle_count = idle_n;
        self.metrics.subagent_count = sub_n;

        self.agents = agents.to_vec();

        let root_ids: HashSet<&str> = agents
            .iter()
            .filter(|a| a.parent.is_none())
            .map(|a| a.address.as_str())
            .collect();

        self.koi.retain(|addr, _| root_ids.contains(addr.as_str()));
        for a in agents.iter().filter(|a| a.parent.is_none()) {
            if !self.koi.contains_key(&a.address) {
                let heads: Vec<Vec2> = self.koi.values().map(|k| k.head).collect();
                let fish = Self::spawn_koi(a, self.cols as f32, min_y, max_y, &heads);
                self.koi.insert(a.address.clone(), fish);
            }
        }

        for parent in new_child_parents {
            if let Some(k) = self.koi.get(&parent) {
                let tail = k.nodes[NODES - 1];
                self.spawn_cloud_puff(tail);
                self.emit_ripple(tail, 8.5, 1.8, self.palette.ready);
            }
        }
        for addr in newly_completed {
            self.trigger_completion(&addr);
        }
    }

    fn drop_prompt(&mut self, address: &str, _preview: &str) {
        let cols = self.cols as f32;
        let (min_y, max_y) = self.water_y_bounds();
        let target = if let Some(k) = self.koi.get(address) {
            Vec2::new(
                (k.head.x + k.heading.cos() * 10.0).clamp(8.0, (cols - 8.0).max(9.0)),
                (k.head.y + k.heading.sin() * 5.0)
                    .clamp(min_y + 1.0, (max_y - 1.0).max(min_y + 2.0)),
            )
        } else {
            Vec2::new(cols * 0.5, (min_y + max_y) * 0.5)
        };
        // Wakes up Floating Zhu Bajie playfully when a prompt drops into the pond!
        self.bajie_awake_until = self.now_sec + 3.0;
        self.pellets.push(Pellet {
            address: address.to_string(),
            from: Vec2::new(cols * 0.5, (self.rows as f32 - 3.5).max(2.0)),
            at: target,
            age: 0.0,
            landed: false,
            eaten: false,
        });
    }

    fn tap(&mut self, col: f32, row: f32) -> Option<CompanionKind> {
        let tapped = Vec2::new(col, row);
        // 1. Check interactive Journey to the West character clicks!
        if self.cast_preset != CastPreset::PadsOnly {
            if tapped.dist(Vec2::new(self.wukong_col, self.wukong_row)) < 6.4 {
                self.spawn_cloud_puff(Vec2::new(self.wukong_col, self.wukong_row));
                self.emit_ripple(
                    Vec2::new(self.wukong_col, self.wukong_row),
                    9.5,
                    1.9,
                    self.palette.ready,
                );
                return Some(CompanionKind::Wukong);
            }
            let (bx, by) = self.bajie_pos(self.now_sec);
            if tapped.dist(Vec2::new(bx, by)) < 6.4 {
                self.bajie_awake_until = self.now_sec + 3.0;
                self.emit_ripple(Vec2::new(bx, by), 10.5, 2.0, self.palette.ready);
                return Some(CompanionKind::Bajie);
            }
            let show_full_cast = self.cast_preset == CastPreset::All5 && self.cols >= 46;
            if show_full_cast {
                let (sx, sy) = self.sanzang_pos();
                if tapped.dist(Vec2::new(sx, sy)) < 5.8 {
                    self.sanzang_aura_until = self.now_sec + 4.0;
                    self.emit_ripple(Vec2::new(sx, sy), 11.0, 2.3, self.palette.ready);
                    return Some(CompanionKind::Sanzang);
                }
                let (jx, jy) = self.wujing_pos();
                if tapped.dist(Vec2::new(jx, jy)) < 5.8 {
                    self.wujing_aura_until = self.now_sec + 3.2;
                    self.emit_ripple(Vec2::new(jx, jy), 10.0, 2.1, self.palette.working);
                    return Some(CompanionKind::Wujing);
                }
                let (hx, hy) = self.horse_pos();
                if tapped.dist(Vec2::new(hx, hy)) < 5.8 {
                    self.horse_aura_until = self.now_sec + 3.2;
                    self.emit_ripple(Vec2::new(hx, hy), 10.0, 2.1, self.palette.accent);
                    return Some(CompanionKind::Horse);
                }
            }
        }

        // 2. Check interactive agent-linked Lily Pad clusters!
        let mut hit_pad: Option<(usize, PadCluster, Vec2)> = None;
        for (i, pad) in self.pads.iter().enumerate() {
            if self.is_portrait && !pad.show_portrait {
                continue;
            }
            let (px, py) = self.pad_pos(pad, self.now_sec);
            let hit_r = if pad.tier == 0 { 5.4 } else { 3.8 };
            if (col - px).hypot((row - py) * 1.6) < hit_r {
                hit_pad = Some((i, pad.cluster, Vec2::new(px, py)));
                break;
            }
        }
        if let Some((idx, cluster, pos)) = hit_pad {
            let dir_x = (pos.x - col).clamp(-1.0, 1.0);
            let dir_y = (pos.y - row).clamp(-1.0, 1.0);
            if let Some(pad) = self.pads.get_mut(idx) {
                pad.nudge_x = if dir_x.abs() < 0.1 { 0.7 } else { dir_x * 0.9 };
                pad.nudge_y = if dir_y.abs() < 0.1 { 0.35 } else { dir_y * 0.55 };
            }
            match cluster {
                PadCluster::Work => {
                    self.emit_ripple(pos, 9.5, 2.0, self.palette.working);
                    return Some(CompanionKind::LilyPadWork);
                }
                PadCluster::Ready => {
                    self.emit_ripple(pos, 9.5, 2.0, self.palette.ready);
                    self.spawn_petals_at(pos, 2);
                    return Some(CompanionKind::LilyPadReady);
                }
            }
        }

        // 3. Open tranquil water tap
        self.emit_ripple(tapped, 9.5, 2.0, self.palette.accent);
        None
    }

    fn step(&mut self, dt: f32, now_sec: f32, cols: usize, rows: usize) {
        self.now_sec = now_sec;
        self.rescale(cols, rows);
        let dt = dt.clamp(0.001, 0.06);
        let cols_f = self.cols as f32;
        let (min_y, max_y) = self.water_y_bounds();
        let mid_y = (min_y + max_y) * 0.5;
        let span_y = (max_y - min_y).max(6.0);

        // Water current cadence gently mirrors live agent momentum (calm glassy idle -> flowing active work).
        let current_flow = 0.62
            + (self.metrics.working_count.min(4) as f32) * 0.21
            + (self.metrics.needs_you_count.min(2) as f32) * 0.12;
        self.water_clock += dt * current_flow;

        for r in &mut self.ripples {
            r.age += dt;
        }
        self.ripples.retain(|r| r.age < r.max_age);

        // Fire queued secondary concentric ripples (e.g. heavy raindrop double-rings)
        let mut ready_delayed: Vec<(Vec2, f32, f32, ColorRgb)> = Vec::new();
        for dr in &mut self.delayed_ripples {
            dr.delay -= dt;
            if dr.delay <= 0.0 {
                ready_delayed.push((dr.origin, dr.max_radius, dr.max_age, dr.color));
            }
        }
        self.delayed_ripples.retain(|dr| dr.delay > 0.0);
        for (origin, max_r, max_age, color) in ready_delayed {
            self.emit_ripple(origin, max_r, max_age, color);
        }

        // Rain spawning, falling, surface splashes & reactive ASCII pond ripples
        let rows_f = self.rows as f32;
        if self.weather != WeatherMode::Clear && now_sec >= self.next_rain_at {
            let (base_lo, base_hi) = match self.weather {
                WeatherMode::Drizzle => (0.24f32, 0.50f32),
                WeatherMode::Shower => (0.07f32, 0.16f32),
                WeatherMode::Clear => (999.0, 999.0),
            };
            self.spawn_raindrop(cols_f, rows_f, min_y, max_y);
            if self.weather == WeatherMode::Shower && self.rain_seq % 3 == 0 {
                self.spawn_raindrop(cols_f, rows_f, min_y, max_y);
            }
            let r_hash = hash01(self.rain_seq, 7);
            self.next_rain_at = now_sec + base_lo + r_hash * (base_hi - base_lo);
        }

        let mut landed_drops: Vec<(Vec2, bool)> = Vec::new();
        for drop in &mut self.raindrops {
            drop.age += dt;
            if drop.age >= drop.duration {
                landed_drops.push((drop.target, drop.heavy));
            }
        }
        self.raindrops.retain(|d| d.age < d.duration);

        for (pos, heavy) in landed_drops {
            let rain_tint = if heavy {
                self.palette.water_tint.mix(self.palette.accent, 0.72)
            } else {
                self.palette.water_tint.mix(self.palette.accent, 0.45)
            };
            // Check if the raindrop taps a floating lily pad!
            let mut hit_pad_idx: Option<usize> = None;
            for (idx, pad) in self.pads.iter().enumerate() {
                if self.is_portrait && !pad.show_portrait {
                    continue;
                }
                let (px, py) = self.pad_pos(pad, now_sec);
                let pad_r = if pad.tier == 0 { 4.2 } else { 2.8 };
                if (pos.x - px).hypot((pos.y - py) * 1.6) < pad_r {
                    hit_pad_idx = Some(idx);
                    break;
                }
            }
            if let Some(idx) = hit_pad_idx {
                if let Some(pad) = self.pads.get_mut(idx) {
                    pad.nudge_x = (pad.nudge_x - 0.16).clamp(-0.9, 0.9);
                    pad.nudge_y = (pad.nudge_y + 0.24).clamp(-0.6, 0.6);
                }
                self.emit_ripple(pos, if heavy { 6.2 } else { 4.6 }, 1.65, rain_tint);
            } else {
                if self.splashes.len() < 32 {
                    self.splashes.push(RainSplash {
                        pos,
                        age: 0.0,
                        max_age: if heavy { 0.15 } else { 0.11 },
                        heavy,
                        color: self.palette.accent.mix(self.palette.fg, 0.35),
                    });
                }
                let max_r = if heavy { 7.6 } else { 4.9 };
                let max_age = if heavy { 2.15 } else { 1.55 };
                self.emit_ripple(pos, max_r, max_age, rain_tint);
                if heavy && self.delayed_ripples.len() < 24 {
                    self.delayed_ripples.push(DelayedRipple {
                        origin: pos,
                        delay: 0.25,
                        max_radius: max_r * 0.62,
                        max_age: max_age * 0.85,
                        color: self.palette.water_tint.mix(self.palette.accent, 0.48),
                    });
                }
            }
        }

        for sp in &mut self.splashes {
            sp.age += dt;
        }
        self.splashes.retain(|sp| sp.age < sp.max_age);

        for w in &mut self.wakes {
            w.age += dt;
            w.pos.x += w.vel.x * dt;
            w.pos.y += w.vel.y * dt;
            w.vel.x *= 0.92;
            w.vel.y *= 0.92;
        }
        self.wakes.retain(|w| w.age < w.max_age);

        for pf in &mut self.puffs {
            pf.age += dt;
            pf.pos.x += pf.vel.x * dt;
            pf.pos.y += pf.vel.y * dt;
            pf.vel.x *= 0.93;
            pf.vel.y *= 0.93;
        }
        self.puffs.retain(|pf| pf.age < pf.max_age);

        for pt in &mut self.petals {
            pt.age += dt;
            pt.pos.x += (pt.vel.x + (now_sec * 1.2 + pt.phase).sin() * 0.35) * dt;
            pt.pos.y += pt.vel.y * dt;
        }
        self.petals.retain(|pt| pt.age < pt.max_age);

        // Sun Wukong: escorts blocked/needs-you koi directly, or cruises faster with active working koi!
        let dash_mult = if now_sec < self.wukong_dash_until {
            3.0
        } else {
            1.0
        };
        let work_mult = 1.0 + (self.metrics.working_count.min(4) as f32) * 0.26;
        self.wukong_phase += dt * 0.19 * dash_mult * work_mult;
        let prev_wx = self.wukong_col;

        let (target_wx, target_wy) = if let Some(blocked_head) = self.primary_blocked_koi() {
            // Orbit right above the koi that needs attention!
            let orb = now_sec * 1.35;
            let ox = (blocked_head.x + orb.cos() * 6.5).clamp(8.0, (cols_f - 8.0).max(9.0));
            let oy = (blocked_head.y - 3.2 + orb.sin() * 1.4)
                .clamp(min_y + 1.0, (max_y - 2.0).max(min_y + 2.0));
            if now_sec >= self.next_wukong_sparkle {
                self.puffs.push(CloudPuff {
                    pos: Vec2::new(self.wukong_col, self.wukong_row + 0.8),
                    vel: Vec2::new((orb.sin()) * 0.9, 0.55),
                    age: 0.0,
                    max_age: 1.15,
                });
                self.next_wukong_sparkle = now_sec + 0.55;
            }
            (ox, oy)
        } else {
            let amp_x = if self.is_portrait { 0.25 } else { 0.30 };
            let fx = cols_f * (0.50 + self.wukong_phase.sin() * amp_x);
            let fy = min_y
                + span_y
                    * (if self.is_portrait { 0.13 } else { 0.15 }
                        + (self.wukong_phase * 2.0).sin() * 0.042)
                + (now_sec * 2.1).sin() * 0.25;
            (fx, fy)
        };
        let smooth_w = 1.0 - (-dt * 3.2).exp();
        self.wukong_col += (target_wx - self.wukong_col) * smooth_w;
        self.wukong_row += (target_wy - self.wukong_row) * smooth_w;
        if (self.wukong_col - prev_wx).abs() > 0.008 {
            self.wukong_facing_left = self.wukong_col < prev_wx;
        }

        // Ambient companion & lily pad ripples reflecting live git / branch / agent state
        let show_full_cast = self.cast_preset == CastPreset::All5 && self.cols >= 46;
        if show_full_cast {
            if now_sec >= self.next_horse_ripple {
                let (hx, hy) = self.horse_pos();
                let active_stream = self.metrics.worktree_count > 0
                    || self.metrics.branch_count > 1
                    || self.metrics.ready_count > 0;
                let r_col = if active_stream {
                    self.palette.accent
                } else {
                    self.palette.water_tint.mix(self.palette.accent, 0.55)
                };
                self.emit_ripple(
                    Vec2::new(hx - 1.2, hy + 1.4),
                    if active_stream { 6.8 } else { 5.2 },
                    2.2,
                    r_col,
                );
                self.next_horse_ripple = now_sec + if active_stream { 2.8 } else { 4.4 };
            }
            if now_sec >= self.next_wujing_ripple {
                let (jx, jy) = self.wujing_pos();
                let dirty = self.metrics.dirty_files;
                let r_col = if dirty > 0 {
                    self.palette.working
                } else {
                    self.palette.water_tint.mix(self.palette.accent, 0.5)
                };
                let rad = if dirty > 0 { 7.2 } else { 5.4 };
                self.emit_ripple(Vec2::new(jx, jy + 1.6), rad, 2.3, r_col);
                let interval = if dirty > 0 {
                    (3.6 - (dirty.min(10) as f32) * 0.16).max(1.9)
                } else {
                    4.6
                };
                self.next_wujing_ripple = now_sec + interval;
            }
        }

        // Blooming lily pads emit subtle jade/gold water-kiss ripples & occasional golden petals when ready!
        if now_sec >= self.next_pad_ripple {
            let mut pad_ripples: Vec<(Vec2, ColorRgb)> = Vec::new();
            for pad in &self.pads {
                if self.is_portrait && !pad.show_portrait {
                    continue;
                }
                if pad.tier == 0 && self.pad_is_blooming(pad) {
                    let (px, py) = self.pad_pos(pad, now_sec);
                    let col = match pad.cluster {
                        PadCluster::Work => self.palette.working,
                        PadCluster::Ready => self.palette.ready,
                    };
                    pad_ripples.push((Vec2::new(px, py), col));
                }
            }
            for (pos, col) in pad_ripples {
                self.emit_ripple(pos, 7.6, 2.5, self.palette.water_tint.mix(col, 0.65));
            }
            self.next_pad_ripple = now_sec + 3.8;
        }
        if self.metrics.ready_count > 0 && now_sec >= self.next_lotus_petal {
            if let Some(se_pad) = self
                .pads
                .iter()
                .find(|p| p.cluster == PadCluster::Ready && p.tier == 0)
            {
                let (px, py) = self.pad_pos(se_pad, now_sec);
                self.spawn_petals_at(Vec2::new(px, py), 1);
            }
            self.next_lotus_petal = now_sec + 7.5;
        }

        // Serene ambient surface water-kiss ripple when Clear (rain supplies natural ripples otherwise)
        if self.weather == WeatherMode::Clear && now_sec >= self.next_ambient_ripple {
            let s = str_seed(&format!("amb-{}", (now_sec * 10.0) as u32));
            let ax = (0.20 + 0.60 * hash01(s, 1)) * cols_f;
            let ay = min_y + (0.20 + 0.60 * hash01(s, 2)) * span_y;
            let rad = 5.5 + hash01(s, 3) * 4.5;
            self.emit_ripple(
                Vec2::new(ax, ay),
                rad,
                2.8,
                self.palette.water_tint.mix(self.palette.accent, 0.45),
            );
            self.next_ambient_ripple = now_sec + 3.6 + hash01(s, 4) * 2.2;
        }

        // Live Voice Mic Ripples!
        if self.voice_level > 0.04 && now_sec >= self.next_voice_ripple {
            let rad = 7.5 + self.voice_level * 12.0;
            self.emit_ripple(
                Vec2::new(cols_f * 0.5, (max_y - 0.8).max(min_y + 1.0)),
                rad,
                1.9,
                self.palette.accent,
            );
            self.next_voice_ripple = now_sec + 0.36;
        }

        let mut new_ripples: Vec<(Vec2, f32, f32, ColorRgb)> = Vec::new();
        let mut new_wakes: Vec<(Vec2, Vec2, ColorRgb)> = Vec::new();
        for p in &mut self.pellets {
            p.age += dt;
            if !p.landed && p.age >= 0.45 {
                p.landed = true;
                new_ripples.push((p.at, 9.5, 2.0, self.palette.ready));
            }
        }
        self.pellets.retain(|p| !p.eaten && p.age < 10.0);

        for pad in &mut self.pads {
            pad.nudge_x *= 0.16f32.powf(dt);
            pad.nudge_y *= 0.16f32.powf(dt);
        }

        let active_pad_centers: Vec<Vec2> = self
            .pads
            .iter()
            .filter(|pad| !self.is_portrait || pad.show_portrait)
            .map(|pad| {
                let (px, py) = self.pad_pos(pad, now_sec);
                Vec2::new(px, py)
            })
            .collect();

        let state_by_addr: HashMap<&str, AgentState> = self
            .agents
            .iter()
            .map(|a| (a.address.as_str(), a.state))
            .collect();

        for k in self.koi.values_mut() {
            let status = state_by_addr
                .get(k.address.as_str())
                .copied()
                .unwrap_or(AgentState::Idle);
            let food = self
                .pellets
                .iter()
                .find(|p| p.address == k.address && p.landed && !p.eaten)
                .map(|p| p.at);

            let (speed, turn_rate, target_depth) = if food.is_some() {
                (10.5, 3.0, 0.96)
            } else {
                match status {
                    AgentState::Working => (4.6, 1.35, 0.76),
                    AgentState::Blocked | AgentState::Error => (2.2, 1.25, 0.98),
                    AgentState::DoneUnread => (2.6, 1.05, 0.90),
                    AgentState::DoneRead => (1.2, 0.65, 0.36),
                    AgentState::Idle | AgentState::Shell | AgentState::Finished => {
                        (0.95, 0.50, 0.28)
                    }
                }
            };

            // Quiet Feng Shui spatial gravity:
            // - Needs You rises in open center water (escorted by Wukong)
            // - Working glides through the active left-center channel near the NW blooming lotuses
            // - Ready drifts gracefully toward the SE lotus & Bajie's raft
            // - Idle / DoneRead shelters peacefully beneath the perimeter lily pads!
            let goal = if let Some(food_pos) = food {
                food_pos
            } else if status.needs_attention() {
                Vec2::new(
                    cols_f * 0.50 + (now_sec * 0.34 + k.seed as f32).cos() * (cols_f * 0.14),
                    mid_y + (now_sec * 0.34 + k.seed as f32).sin() * (span_y * 0.14),
                )
            } else if status == AgentState::Working {
                Vec2::new(
                    cols_f * 0.38 + (now_sec * 0.40 + k.seed as f32).cos() * (cols_f * 0.16),
                    mid_y + (now_sec * 0.36 + k.seed as f32).sin() * (span_y * 0.22),
                )
            } else if status == AgentState::DoneUnread {
                Vec2::new(
                    cols_f * 0.64 + (now_sec * 0.28 + k.seed as f32).cos() * (cols_f * 0.14),
                    mid_y + span_y * 0.06 + (now_sec * 0.28 + k.seed as f32).sin() * (span_y * 0.18),
                )
            } else if !active_pad_centers.is_empty() {
                let pad_home = active_pad_centers[(k.seed as usize) % active_pad_centers.len()];
                Vec2::new(
                    (pad_home.x + (now_sec * 0.22 + k.seed as f32).cos() * 7.5)
                        .clamp(7.0, (cols_f - 8.0).max(8.0)),
                    (pad_home.y + (now_sec * 0.22 + k.seed as f32).sin() * 3.0)
                        .clamp(min_y + 1.0, (max_y - 1.0).max(min_y + 2.0)),
                )
            } else {
                Vec2::new(
                    cols_f * 0.50 + (now_sec * 0.19 + k.seed as f32).cos() * (cols_f * 0.24),
                    min_y + span_y * 0.26 + (now_sec * 0.22 + k.seed as f32).sin() * (span_y * 0.12),
                )
            };

            // Smooth Qu Shui S-curve angular momentum steering
            let desired = (goal.y - k.head.y).atan2(goal.x - k.head.x);
            let delta = wrap_angle(desired - k.heading);
            let meander = (now_sec * 0.92 + k.seed as f32).sin() * 0.22;
            let target_ang_vel = (delta * 1.4 + meander).clamp(-turn_rate, turn_rate);
            k.ang_vel += (target_ang_vel - k.ang_vel) * (dt * 3.2).min(1.0);
            k.heading += k.ang_vel * dt;

            k.head.x =
                (k.head.x + k.heading.cos() * speed * dt).clamp(6.0, (cols_f - 7.0).max(7.0));
            k.head.y = (k.head.y + k.heading.sin() * speed * dt * 0.58).clamp(min_y, max_y);
            k.phase += dt * (1.45 + speed * 0.62);
            k.depth += (target_depth + (now_sec * 0.48 + k.seed as f32).sin() * 0.04 - k.depth)
                * (dt * 0.95).min(1.0);

            let seg = 0.92 + 0.30 * k.depth;
            k.nodes[0] = k.head;
            for i in 1..NODES {
                let a = k.nodes[i - 1];
                let b = k.nodes[i];
                let dx = b.x - a.x;
                let dy = b.y - a.y;
                let d = dx.hypot(dy).max(0.0001);
                if d > seg {
                    k.nodes[i] = Vec2::new(a.x + (dx / d) * seg, a.y + (dy / d) * seg);
                }
            }

            // Emit whisper-soft trailing water wake dots behind fast-swimming koi
            if speed >= 2.4 && now_sec >= k.next_wake_at {
                let tail = k.nodes[NODES - 1];
                let perp_x = -k.heading.sin();
                let perp_y = k.heading.cos() * 0.55;
                let side = if (k.phase * 1.1).sin() >= 0.0 {
                    1.0
                } else {
                    -1.0
                };
                let wake_col = self
                    .palette
                    .water_tint
                    .mix(self.palette.tint_for(status), 0.28);
                new_wakes.push((
                    Vec2::new(tail.x + perp_x * side * 0.6, tail.y + perp_y * side * 0.4),
                    Vec2::new(
                        -k.heading.cos() * 0.35 + perp_x * side * 0.55,
                        -k.heading.sin() * 0.22 + perp_y * side * 0.35,
                    ),
                    wake_col,
                ));
                k.next_wake_at = now_sec + (0.58 - (speed * 0.035)).clamp(0.28, 0.54);
            }

            // Koi swimming underneath floating pixel lily pads nudges them gently!
            for pad in &mut self.pads {
                if self.is_portrait && !pad.show_portrait {
                    continue;
                }
                let px = cols_f * if self.is_portrait { pad.px } else { pad.lx };
                let py = min_y + span_y * if self.is_portrait { pad.py } else { pad.ly };
                let d = (k.head.x - px).hypot((k.head.y - py) * 1.7);
                if d < 5.0 && pad.nudge_x.hypot(pad.nudge_y) < 0.25 {
                    pad.nudge_x = k.heading.cos() * 0.75;
                    pad.nudge_y = k.heading.sin() * 0.45;
                    new_ripples.push((Vec2::new(px, py), 7.2, 1.8, self.palette.accent));
                }
            }

            if now_sec >= k.next_ripple_at {
                if status.needs_attention() {
                    new_ripples.push((k.head, 10.5, 2.5, self.palette.blocked));
                    k.next_ripple_at = now_sec + 2.5;
                } else if status == AgentState::DoneUnread {
                    new_ripples.push((k.head, 8.5, 2.6, self.palette.ready));
                    k.next_ripple_at = now_sec + 3.5;
                } else if status == AgentState::Working {
                    new_ripples.push((
                        k.head,
                        6.8,
                        2.1,
                        self.palette.water_tint.mix(self.palette.working, 0.45),
                    ));
                    k.next_ripple_at = now_sec + 4.0;
                } else {
                    k.next_ripple_at = now_sec + 6.0;
                }
            }

            for p in &mut self.pellets {
                if p.address == k.address && p.landed && !p.eaten && k.head.dist(p.at) < 2.8 {
                    p.eaten = true;
                    new_ripples.push((p.at, 11.0, 2.0, self.palette.ready));
                }
            }
        }

        for (origin, max_r, max_age, color) in new_ripples {
            self.emit_ripple(origin, max_r, max_age, color);
        }
        for (pos, vel, color) in new_wakes {
            self.emit_wake(pos, vel, color);
        }

        let ids: Vec<String> = self.koi.keys().cloned().collect();
        for i in 0..ids.len() {
            for j in (i + 1)..ids.len() {
                let (ah, bh) = (self.koi[&ids[i]].head, self.koi[&ids[j]].head);
                let dx = ah.x - bh.x;
                let dy = (ah.y - bh.y) * 1.8;
                let d = dx.hypot(dy);
                let min_d = if self.is_portrait { 12.0 } else { 14.0 };
                if d > 0.01 && d < min_d {
                    let push = ((min_d - d) / min_d) * 3.4 * dt;
                    let ux = (dx / d) * push;
                    let uy = (dy / d) * push * 0.5;
                    if let Some(ka) = self.koi.get_mut(&ids[i]) {
                        ka.head.x = (ka.head.x + ux).clamp(6.0, (cols_f - 7.0).max(7.0));
                        ka.head.y = (ka.head.y + uy).clamp(min_y, max_y);
                    }
                    if let Some(kb) = self.koi.get_mut(&ids[j]) {
                        kb.head.x = (kb.head.x - ux).clamp(6.0, (cols_f - 7.0).max(7.0));
                        kb.head.y = (kb.head.y - uy).clamp(min_y, max_y);
                    }
                }
            }
        }
    }

    fn paint(
        &self,
        grid: &mut AsciiGrid,
        hits: &mut Vec<HitTarget>,
        labels: &mut Vec<FloatingLabel>,
        now_sec: f32,
    ) {
        let p = self.palette;
        grid.clear(p.bg);
        hits.clear();
        labels.clear();

        // 1. Tranquil airy pond water shimmer (restoring the clean, serene negative-space feel of v1
        //    with subtle organic jitter so glints float softly instead of sitting on stiff grid lines)
        let t = self.water_clock;
        for row in (2..grid.rows.saturating_sub(2)).step_by(3) {
            for col in (3..grid.cols.saturating_sub(3)).step_by(9) {
                let seed = (row as u32).wrapping_mul(131) ^ (col as u32).wrapping_mul(17);
                let jx = (hash01(seed, 1) - 0.5) * 3.0;
                let jy = (hash01(seed, 2) - 0.5) * 1.2;
                let cx = col as f32 + jx;
                let ry = row as f32 + jy;
                let c_wave = (cx * 0.07 - t * 0.42 + ry * 0.55).sin()
                    * (cx * 0.05 + t * 0.28 - ry * 0.35).cos();
                if c_wave > 0.58 {
                    let ch = if c_wave > 0.78 { '·' } else { '.' };
                    grid.put(cx, ry, -3.4, ch, p.caustic, None, false);
                }
            }
        }
        for row in (3..grid.rows.saturating_sub(3)).step_by(4) {
            for col in (4..grid.cols.saturating_sub(4)).step_by(12) {
                let seed = (row as u32).wrapping_mul(97) ^ (col as u32).wrapping_mul(31);
                let jx = (hash01(seed, 3) - 0.5) * 3.6;
                let jy = (hash01(seed, 4) - 0.5) * 1.4;
                let cx = col as f32 + jx;
                let ry = row as f32 + jy;
                let w = (cx * 0.085 - t * 0.55 + ry * 0.42).sin();
                if w > 0.75 {
                    let ch = if w > 0.92 { '≈' } else { '~' };
                    let tint = if w > 0.92 {
                        p.water_tint.mix(p.accent, 0.28)
                    } else {
                        p.water_tint
                    };
                    grid.put(cx, ry, -3.0, ch, tint, None, false);
                }
            }
        }

        // 1b. Whisper-soft trailing wake glints behind moving koi
        for w in &self.wakes {
            let prog = (w.age / w.max_age).clamp(0.0, 1.0);
            let fade = (1.0 - prog).powf(1.5);
            let ch = if prog < 0.52 { '·' } else { '.' };
            let col = p.bg.mix(w.color, 0.12 + 0.45 * fade);
            grid.put(w.pos.x, w.pos.y, -2.4, ch, col, None, false);
        }

        // 2. Clean, silky concentric ASCII ripples (raindrop impacts, koi, companions & taps)
        for r in &self.ripples {
            let prog = (r.age / r.max_age).clamp(0.0, 1.0);
            let rad = 0.8 + prog * r.max_radius;
            let fade = (1.0 - prog).powf(1.45);
            let col = p.bg.mix(r.color, 0.12 + 0.62 * fade);
            let ch = if prog < 0.26 {
                'o'
            } else if prog < 0.54 {
                '°'
            } else if prog < 0.80 {
                '·'
            } else {
                '.'
            };
            let steps = (rad * 4.4).clamp(10.0, 42.0) as usize;
            for s in 0..steps {
                let a = s as f32 * (TAU / steps as f32);
                grid.put(
                    r.origin.x + a.cos() * rad,
                    r.origin.y + a.sin() * rad * 0.52,
                    -0.5,
                    ch,
                    col,
                    None,
                    false,
                );
            }
        }

        // 2b. Crisp surface impact micro-splashes when raindrops strike the pond
        for sp in &self.splashes {
            let prog = (sp.age / sp.max_age).clamp(0.0, 1.0);
            let fade = (1.0 - prog).clamp(0.0, 1.0);
            let col = p.bg.mix(sp.color, 0.25 + 0.72 * fade);
            let center_ch = if prog < 0.48 { 'o' } else { '°' };
            grid.put(sp.pos.x, sp.pos.y, -0.35, center_ch, col, None, prog < 0.4);
            if sp.heavy && prog < 0.55 {
                let bead_col = p.bg.mix(sp.color, 0.18 + 0.48 * fade);
                grid.put(sp.pos.x - 1.0, sp.pos.y - 0.4, -0.38, '\'', bead_col, None, false);
                grid.put(sp.pos.x + 1.0, sp.pos.y - 0.4, -0.38, ',', bead_col, None, false);
            }
        }

        // 3. Volumetric Distance-Field + Contour-Traced Koi (swimming serenely beneath pixel pads!)
        let (min_safe_y, _) = self.water_y_bounds();
        for agent in self.agents.iter().filter(|a| a.parent.is_none()) {
            let Some(k) = self.koi.get(&agent.address) else {
                continue;
            };
            let resting = matches!(
                agent.state,
                AgentState::Idle | AgentState::DoneRead | AgentState::Shell | AgentState::Finished
            );
            let vis = if agent.selected {
                1.0
            } else if agent.state.needs_attention() {
                0.98
            } else if agent.state == AgentState::DoneUnread {
                0.94
            } else if agent.state == AgentState::Working {
                0.86
            } else {
                0.50
            };
            let radius = (if self.is_portrait { 1.78 } else { 1.95 }) + 1.08 * k.depth;

            let mut pts = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); NODES];
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;

            for i in 0..NODES {
                let u = i as f32 / (NODES - 1) as f32;
                let nx = k.nodes[(i + 1).min(NODES - 1)];
                let pv = k.nodes[i.saturating_sub(1)];
                let ang = (nx.y - pv.y).atan2(nx.x - pv.x);
                let wag = (k.phase - u * 4.6).sin() * 0.65 * u.powf(1.35);
                let norm_x = -ang.sin();
                let norm_y = ang.cos();
                let x = k.nodes[i].x + norm_x * wag;
                let y = k.nodes[i].y + norm_y * wag * 0.58;
                pts[i] = (x, y, norm_x, norm_y);
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }

            hits.push(HitTarget {
                address: agent.address.clone(),
                x0: min_x - radius - 2.0,
                y0: min_y - radius - 2.0,
                x1: max_x + radius + 2.0,
                y1: max_y + radius + 2.0,
                priority: k.depth + if agent.selected { 2.0 } else { 0.0 },
            });

            let x0 = (min_x - radius - 4.0).floor() as isize;
            let y0 = (min_y - radius - 3.0).floor() as isize;
            let x1 = (max_x + radius + 4.0).ceil() as isize;
            let y1 = (max_y + radius + 3.0).ceil() as isize;
            let gw = (x1 - x0 + 1).max(1) as usize;
            let gh = (y1 - y0 + 1).max(1) as usize;
            if gw * gh > 6400 {
                continue;
            }
            let mut shade = vec![0.0f32; gw * gh];
            let mut node_at = vec![0u8; gw * gh];
            let mut is_fin = vec![false; gw * gh];
            let mut dir_at = vec![0.0f32; gw * gh];

            let mut stamp = |ax: f32,
                             ay: f32,
                             bx: f32,
                             by: f32,
                             r_a: f32,
                             r_b: f32,
                             idx_node: u8,
                             flat: Option<f32>,
                             fin: bool| {
                let vx = bx - ax;
                let vy = (by - ay) * 1.75;
                let len2 = (vx * vx + vy * vy).max(0.001);
                let seg_ang = vy.atan2(vx);
                let rm = r_a.max(r_b) + 0.6;
                let gx0 = ((ax.min(bx) - rm).floor() as isize - x0).max(0) as usize;
                let gx1 = (((ax.max(bx) + rm).ceil() as isize - x0).min(gw as isize - 1)).max(0)
                    as usize;
                let gy0 = ((ay.min(by) - rm).floor() as isize - y0).max(0) as usize;
                let gy1 = (((ay.max(by) + rm).ceil() as isize - y0).min(gh as isize - 1)).max(0)
                    as usize;
                for gy in gy0..=gy1 {
                    for gx in gx0..=gx1 {
                        let cx = (gx as isize + x0) as f32 + 0.5 - ax;
                        let cy = ((gy as isize + y0) as f32 + 0.5 - ay) * 1.75;
                        let h = ((cx * vx + cy * vy) / len2).clamp(0.0, 1.0);
                        let dx = cx - vx * h;
                        let dy = cy - vy * h;
                        let r = r_a + (r_b - r_a) * h;
                        let d2 = dx * dx + dy * dy;
                        if d2 >= r * r {
                            continue;
                        }
                        let v = flat.unwrap_or_else(|| 1.0 - d2.sqrt() / r);
                        let g = gy * gw + gx;
                        if v > shade[g] {
                            shade[g] = v;
                            node_at[g] = idx_node;
                            is_fin[g] = fin;
                            dir_at[g] = seg_ang;
                        }
                    }
                }
            };

            for i in 0..(NODES - 1) {
                let u0 = i as f32 / (NODES - 1) as f32;
                let u1 = (i + 1) as f32 / (NODES - 1) as f32;
                stamp(
                    pts[i].0,
                    pts[i].1,
                    pts[i + 1].0,
                    pts[i + 1].1,
                    radius * koi_girth(u0),
                    radius * koi_girth(u1),
                    i as u8,
                    None,
                    u0 > 0.76,
                );
            }

            let fp = pts[3];
            let fq = pts[5];
            for side in [-1.0f32, 1.0] {
                stamp(
                    fp.0,
                    fp.1,
                    fq.0 + fq.2 * side * (radius + 1.8),
                    fq.1 + fq.3 * side * (radius + 0.9) * 0.58,
                    0.85,
                    0.65,
                    4,
                    Some(0.25),
                    true,
                );
            }

            let dragon_active = now_sec < k.dragon_until;
            for (g, &best) in shade.iter().enumerate() {
                if best <= 0.0 {
                    continue;
                }
                let gx = (g % gw) as isize + x0;
                let gy = (g / gw) as isize + y0;
                let node = node_at[g] as u32;
                let fin_cell = is_fin[g];
                let spot = hash01(k.seed, node / 2 + 19);

                let raw = if dragon_active {
                    if spot < 0.55 { p.ready } else { p.accent }
                } else if agent.state.needs_attention() {
                    if spot < 0.65 { p.blocked } else { p.koi_pearl }
                } else if agent.state == AgentState::DoneUnread {
                    if spot < 0.72 { p.ready } else { p.koi_pearl }
                } else if fin_cell {
                    p.koi_pearl
                } else {
                    match k.variety {
                        KoiVariety::Kohaku => {
                            if spot < 0.45 { p.blocked } else { p.koi_pearl }
                        }
                        KoiVariety::Yamabuki => p.ready,
                        KoiVariety::Asagi => {
                            if spot < 0.58 { p.accent } else { p.koi_pearl }
                        }
                        KoiVariety::Showa => {
                            if spot < 0.28 {
                                p.blocked
                            } else if spot < 0.68 {
                                p.koi_ink
                            } else {
                                p.koi_pearl
                            }
                        }
                    }
                };

                let depth_mix = (0.38 + 0.62 * k.depth) * vis;
                let tile_bg = if fin_cell {
                    None
                } else {
                    Some(p.bg.mix(raw, (0.14 + 0.36 * best) * depth_mix))
                };
                let fg_col = p.bg.mix(raw, (0.42 + 0.58 * best) * depth_mix);

                let ch = if !fin_cell && best < 0.24 {
                    let sector = ((dir_at[g] / PI * 4.0).round() as isize).rem_euclid(4) as usize;
                    CONTOUR_BODY[sector]
                } else if fin_cell {
                    FIN_EDGE[((node as isize + gx).unsigned_abs() as usize) % FIN_EDGE.len()]
                } else {
                    RAMP[((best * RAMP.len() as f32) as usize).min(RAMP.len() - 1)]
                };

                grid.put(gx as f32, gy as f32, k.depth + 1.0, ch, fg_col, tile_bg, best > 0.62);

                if !fin_cell && !resting && k.depth > 0.35 {
                    grid.put(
                        gx as f32 + 1.8,
                        gy as f32 + 1.2,
                        -1.2,
                        ' ',
                        p.bg,
                        Some(p.bg.mix(p.shadow, 0.48 * k.depth)),
                        false,
                    );
                }
            }

            // Crisp eyes
            let e = pts[1];
            for side in [-1.0f32, 1.0] {
                grid.put(
                    e.0 + e.2 * side * radius * 0.42,
                    e.1 + e.3 * side * radius * 0.26,
                    k.depth + 1.2,
                    'o',
                    p.eye_color,
                    None,
                    true,
                );
            }

            // Dragon Gate golden whiskers on turn completion
            if dragon_active {
                let hd = pts[0];
                for side in [-1.0f32, 1.0] {
                    let wx = hd.0 + k.heading.cos() * 1.4 + hd.2 * side * 1.8;
                    let wy = hd.1 + k.heading.sin() * 0.9 + hd.3 * side * 1.0;
                    grid.put(wx, wy, k.depth + 1.4, '~', p.ready, None, true);
                }
            }

            if !resting || agent.selected {
                let short_name: String = agent.label.chars().take(24).collect();
                let text = if agent.state.needs_attention() {
                    format!("{short_name} · needs you")
                } else if agent.state == AgentState::DoneUnread {
                    format!("{short_name} · ready")
                } else {
                    short_name
                };
                labels.push(FloatingLabel {
                    col: k.head.x,
                    row: (min_y - 2.4).max(min_safe_y),
                    text,
                    dot_color: p.tint_for(agent.state),
                    selected: agent.selected,
                });
            }
        }

        // 4. Tiny trailing sub-agent minnows
        let mut child_order: HashMap<&str, usize> = HashMap::new();
        for child in self.agents.iter().filter(|a| a.parent.is_some()) {
            let Some(parent_addr) = child.parent.as_deref() else {
                continue;
            };
            let Some(parent_koi) = self.koi.get(parent_addr) else {
                continue;
            };
            let ord = *child_order
                .entry(parent_addr)
                .and_modify(|n| *n += 1)
                .or_insert(0);
            let tail = parent_koi.nodes[NODES - 1];
            let side = if ord % 2 == 0 { 1.0 } else { -1.0 };
            let trailing = 2.6 + (ord / 2) as f32 * 1.8;
            let sway = side * (1.2 + 0.35 * (parent_koi.phase * 0.5 + ord as f32).sin());
            let x = tail.x - parent_koi.heading.cos() * trailing + parent_koi.heading.sin() * sway;
            let y = tail.y - parent_koi.heading.sin() * trailing * 0.58
                - parent_koi.heading.cos() * sway * 0.58;
            let tint = p.tint_for(child.state);
            grid.put(x, y, parent_koi.depth + 1.1, 'o', tint, None, false);
            hits.push(HitTarget {
                address: child.address.clone(),
                x0: x - 2.0,
                y0: y - 1.0,
                x1: x + 2.0,
                y1: y + 1.0,
                priority: parent_koi.depth + 1.3,
            });
        }

        // 5. Somersault Cloud prompt pellets & Wukong 72-Clones sparkles
        for pl in &self.pellets {
            let h = (pl.age / 0.45).clamp(0.0, 1.0);
            let arc = (h * PI).sin() * 4.0;
            let x = if pl.landed {
                pl.at.x
            } else {
                pl.from.x + (pl.at.x - pl.from.x) * h
            };
            let y = if pl.landed {
                pl.at.y
            } else {
                pl.from.y + (pl.at.y - pl.from.y) * h - arc
            };
            grid.put(x, y, 5.0, '●', p.ready, None, true);
            if !pl.landed {
                for t in 1..=4 {
                    let tp = (h - t as f32 * 0.08).max(0.0);
                    let tx = pl.from.x + (pl.at.x - pl.from.x) * tp;
                    let ty = pl.from.y + (pl.at.y - pl.from.y) * tp - (tp * PI).sin() * 4.0;
                    grid.put(
                        tx,
                        ty,
                        4.9,
                        if t < 3 { '~' } else { '·' },
                        p.bg.mix(p.ready, 0.85 - t as f32 * 0.16),
                        None,
                        false,
                    );
                }
            }
        }
        for pf in &self.puffs {
            let fade = (1.0 - pf.age / pf.max_age).clamp(0.0, 1.0);
            grid.put(
                pf.pos.x,
                pf.pos.y,
                4.8,
                if fade > 0.5 { '*' } else { '·' },
                p.bg.mix(p.ready, fade),
                None,
                fade > 0.6,
            );
        }

        // 5b. Falling slanted evening raindrop streaks (aligned cleanly to NE -> SW cell diagonal)
        for drop in &self.raindrops {
            let prog = (drop.age / drop.duration).clamp(0.0, 1.0);
            let hx = drop.start.x + (drop.target.x - drop.start.x) * prog;
            let hy = drop.start.y + (drop.target.y - drop.start.y) * prog;
            let head_strength = if drop.heavy { 0.62 } else { 0.44 };
            let head_col = p.bg.mix(p.accent, head_strength * (0.55 + 0.45 * prog));
            let trail_col = p.bg.mix(p.water_tint.mix(p.accent, 0.35), 0.50);
            let tail_col = p.bg.mix(p.water_tint, 0.38);

            // Lead streak + fading tail along exact (+1 col, -1 row) behind head
            grid.put(
                hx,
                hy,
                4.5,
                if drop.heavy { '╱' } else { '/' },
                head_col,
                None,
                false,
            );
            if prog > 0.14 {
                grid.put(hx + 1.0, hy - 1.0, 4.4, '/', trail_col, None, false);
            }
            if drop.heavy && prog > 0.26 {
                grid.put(hx + 2.0, hy - 2.0, 4.3, '·', tail_col, None, false);
            }
        }

        // 6. Subtle, uncluttered water-etched live telemetry whispers for active Journey to the West companions
        if self.cast_preset != CastPreset::PadsOnly {
            // Wukong scout whisper when escorting blocked agents or patrolling active work
            if self.metrics.needs_you_count > 0 {
                let tag = format!("! {} needs you", self.metrics.needs_you_count);
                let tx = (self.wukong_col - tag.len() as f32 * 0.5).round() as isize;
                let ty = (self.wukong_row + 2.8).round() as isize;
                grid.put_text(tx, ty, 5.4, &tag, p.blocked.mix(p.ready, 0.35), None, true);
            } else if self.metrics.working_count > 0 {
                let tag = format!("~ {} working", self.metrics.working_count);
                let tx = (self.wukong_col - tag.len() as f32 * 0.5).round() as isize;
                let ty = (self.wukong_row + 2.8).round() as isize;
                grid.put_text(tx, ty, 5.4, &tag, p.dim.mix(p.working, 0.72), None, false);
            }

            // Floating Bajie: sleepy 'z' when pond is calm, gleaming '✦ N ready' when turns await review!
            let (bx, by) = self.bajie_pos(now_sec);
            if self.metrics.ready_count > 0 {
                let tag = format!("✦ {} ready", self.metrics.ready_count);
                let tx = (bx - tag.len() as f32 * 0.5).round() as isize;
                let ty = (by - 2.9).round() as isize;
                grid.put_text(tx, ty, 5.4, &tag, p.ready, None, true);
            } else if now_sec < self.bajie_awake_until {
                grid.put(bx + 2.0, by - 2.6, 5.2, '✦', p.ready, None, true);
                grid.put(bx + 3.0, by - 2.6, 5.2, '!', p.ready, None, true);
            } else {
                let z_off = (now_sec * 1.1) % 1.8;
                let z_col = p.bg.mix(p.fg, (0.70 - z_off * 0.30).clamp(0.15, 0.70));
                grid.put(
                    bx + 2.0 + (now_sec * 2.0).sin() * 0.4,
                    by - 2.2 - z_off,
                    5.2,
                    'z',
                    z_col,
                    None,
                    false,
                );
            }

            let show_full_cast = self.cast_preset == CastPreset::All5 && self.cols >= 46;
            if show_full_cast {
                // Tang Sanzang: only shows brief status when disconnected or tapped
                let (sx, sy) = self.sanzang_pos();
                if !self.metrics.connected {
                    grid.put_text(
                        (sx - 3.5).round() as isize,
                        (sy + 2.7).round() as isize,
                        5.4,
                        "offline",
                        p.dim,
                        None,
                        false,
                    );
                } else if now_sec < self.sanzang_aura_until {
                    let tag = format!(
                        "{}w · {}r · {}!",
                        self.metrics.working_count,
                        self.metrics.ready_count,
                        self.metrics.needs_you_count
                    );
                    grid.put_text(
                        (sx - tag.len() as f32 * 0.5).round() as isize,
                        (sy + 2.7).round() as isize,
                        5.4,
                        &tag,
                        p.ready,
                        None,
                        false,
                    );
                }

                // Sha Wujing: subtle git dirty-file & churn whisper when repo has live edits
                if self.metrics.dirty_files > 0 {
                    let (jx, jy) = self.wujing_pos();
                    let tag = if self.metrics.total_churn > 0 {
                        format!("{}f ±{}", self.metrics.dirty_files, self.metrics.total_churn)
                    } else {
                        format!("{} changed", self.metrics.dirty_files)
                    };
                    grid.put_text(
                        (jx - tag.len() as f32 * 0.5).max(1.0).round() as isize,
                        (jy + 2.7).round() as isize,
                        5.4,
                        &tag,
                        p.dim.mix(p.working, 0.72),
                        None,
                        false,
                    );
                }

                // White Dragon Horse: subtle worktree / multi-branch whisper when active
                if self.metrics.worktree_count > 0 || self.metrics.branch_count > 1 {
                    let (hx, hy) = self.horse_pos();
                    let tag = if self.metrics.worktree_count > 0 {
                        format!("{} wt", self.metrics.worktree_count)
                    } else {
                        format!("{} br", self.metrics.branch_count)
                    };
                    grid.put_text(
                        (hx - tag.len() as f32 * 0.5).max(1.0).round() as isize,
                        (hy + 2.7).round() as isize,
                        5.4,
                        &tag,
                        p.dim.mix(p.accent, 0.72),
                        None,
                        false,
                    );
                }
            }
        }
    }

    fn paint_sprites(&self, sprites: &mut Vec<SpriteDraw>, now_sec: f32) {
        sprites.clear();
        let cols_f = self.cols as f32;
        let (min_y, max_y) = self.water_y_bounds();
        let k = self.sprite_scale();

        // 1. Dynamic Agent-Linked Pixel Lily Pads & Blooming Lotuses (Feng Shui diagonal clusters)
        for pad in &self.pads {
            if self.is_portrait && !pad.show_portrait {
                continue;
            }
            let (cx, cy) = self.pad_pos(pad, now_sec);
            let blooming = self.pad_is_blooming(pad);
            let kind = if blooming {
                SpriteKind::PadLotus
            } else {
                SpriteKind::PadDew
            };
            // Subtle water luminescence beneath actively blooming anchor pads
            let glow = if blooming && pad.tier == 0 {
                let pulse = 0.09 + 0.03 * (now_sec * 1.9 + pad.phase).sin();
                match pad.cluster {
                    PadCluster::Work => Some((self.palette.working, 44.0 * k, pulse)),
                    PadCluster::Ready => Some((self.palette.ready, 46.0 * k, pulse + 0.02)),
                }
            } else {
                None
            };
            sprites.push(SpriteDraw {
                kind,
                col: cx,
                row: cy,
                width_px: pad.width_px * k,
                flip_x: pad.flip_x,
                shadow: true,
                shadow_dy_frac: 0.22,
                glow,
            });
        }

        // 2. NE Mossy Stone Garden Lantern — live herdr-core & courtyard health beacon
        let lan_col = cols_f * if self.is_portrait { 0.89 } else { 0.93 };
        let lan_row = (min_y + 1.8).min(max_y - 2.0);
        let lantern_glow = if !self.metrics.connected {
            Some((ColorRgb::from_hex(0x5b707d), 38.0 * k, 0.06))
        } else if self.metrics.needs_you_count > 0 {
            let alert_flicker = 0.16 + 0.06 * (now_sec * 4.8).sin().abs();
            Some((ColorRgb::from_hex(0xee7856), 68.0 * k, alert_flicker))
        } else {
            let calm_flicker = 0.14 + 0.025 * (now_sec * 3.4).sin();
            Some((ColorRgb::from_hex(0xe0984a), 64.0 * k, calm_flicker))
        };
        sprites.push(SpriteDraw {
            kind: SpriteKind::Lantern,
            col: lan_col,
            row: lan_row,
            width_px: 46.0 * k,
            flip_x: false,
            shadow: false,
            shadow_dy_frac: 0.0,
            glow: lantern_glow,
        });

        // 3. Agent-Linked Journey to the West Pixel Cast (~25% refined sizes!)
        if self.cast_preset != CastPreset::PadsOnly {
            let (bx, by) = self.bajie_pos(now_sec);
            let bajie_glow = if self.metrics.ready_count > 0 {
                let p_alpha = 0.12 + 0.04 * (now_sec * 2.8).sin();
                Some((self.palette.ready, 52.0 * k, p_alpha))
            } else {
                None
            };
            sprites.push(SpriteDraw {
                kind: SpriteKind::Bajie,
                col: bx,
                row: by,
                width_px: 86.0 * k,
                flip_x: false,
                shadow: true,
                shadow_dy_frac: 0.26,
                glow: bajie_glow,
            });

            let wukong_glow = if self.metrics.needs_you_count > 0 {
                let p_alpha = 0.13 + 0.05 * (now_sec * 4.2).sin().abs();
                Some((self.palette.blocked.mix(self.palette.ready, 0.45), 50.0 * k, p_alpha))
            } else if now_sec < self.wukong_dash_until {
                Some((self.palette.ready, 44.0 * k, 0.16))
            } else {
                None
            };
            sprites.push(SpriteDraw {
                kind: SpriteKind::Wukong,
                col: self.wukong_col,
                row: self.wukong_row,
                width_px: 82.0 * k,
                flip_x: self.wukong_facing_left,
                shadow: true,
                shadow_dy_frac: 0.44,
                glow: wukong_glow,
            });

            let show_full_cast = self.cast_preset == CastPreset::All5 && self.cols >= 46;
            if show_full_cast {
                let (sx, sy) = self.sanzang_pos();
                let aura = if now_sec < self.sanzang_aura_until {
                    Some((ColorRgb::from_hex(0xebbc66), 54.0 * k, 0.24))
                } else if self.metrics.connected
                    && self.metrics.needs_you_count == 0
                    && (self.metrics.working_count
                        + self.metrics.ready_count
                        + self.metrics.done_count)
                        > 0
                {
                    Some((ColorRgb::from_hex(0xe2b25c), 42.0 * k, 0.08))
                } else {
                    None
                };
                sprites.push(SpriteDraw {
                    kind: SpriteKind::Sanzang,
                    col: sx,
                    row: sy,
                    width_px: 64.0 * k,
                    flip_x: false,
                    shadow: true,
                    shadow_dy_frac: 0.34,
                    glow: aura,
                });

                let (jx, jy) = self.wujing_pos();
                let wujing_glow = if now_sec < self.wujing_aura_until {
                    Some((self.palette.working, 48.0 * k, 0.22))
                } else if self.metrics.dirty_files > 0 {
                    let pulse = 0.08 + 0.03 * (now_sec * 2.4).sin();
                    Some((self.palette.working, 42.0 * k, pulse))
                } else {
                    None
                };
                sprites.push(SpriteDraw {
                    kind: SpriteKind::Wujing,
                    col: jx,
                    row: jy,
                    width_px: 68.0 * k,
                    flip_x: false,
                    shadow: false,
                    shadow_dy_frac: 0.0,
                    glow: wujing_glow,
                });

                let (hx, hy) = self.horse_pos();
                let horse_glow = if now_sec < self.horse_aura_until {
                    Some((self.palette.accent, 48.0 * k, 0.22))
                } else if self.metrics.worktree_count > 0 || self.metrics.branch_count > 1 {
                    let pulse = 0.08 + 0.03 * (now_sec * 2.0).sin();
                    Some((self.palette.accent, 42.0 * k, pulse))
                } else {
                    None
                };
                sprites.push(SpriteDraw {
                    kind: SpriteKind::Horse,
                    col: hx,
                    row: hy,
                    width_px: 76.0 * k,
                    flip_x: false,
                    shadow: false,
                    shadow_dy_frac: 0.0,
                    glow: horse_glow,
                });
            }
        }

        // 4. Drifting Peach Blossom Petals on Turn Completion & Ready Lotuses
        for pt in &self.petals {
            sprites.push(SpriteDraw {
                kind: SpriteKind::Petals,
                col: pt.pos.x,
                row: pt.pos.y,
                width_px: pt.width_px * k,
                flip_x: false,
                shadow: false,
                shadow_dy_frac: 0.0,
                glow: None,
            });
        }
    }
}
