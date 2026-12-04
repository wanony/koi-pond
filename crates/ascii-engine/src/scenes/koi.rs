use crate::grid::{AsciiGrid, ColorRgb, HitTarget, hash01, str_seed};
use crate::scene::{AsciiScene, FloatingLabel, SceneAgent, ScenePalette};
use herdr_client::AgentState;
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

const NODES: usize = 16;
const RAMP: &[char] = &['.', ':', ';', 't', '%', 'S', 'X', '8', '#', '@'];
const FIN_EDGE: &[char] = &['.', ',', '\'', '`'];
const CONTOUR_BODY: &[char] = &['-', '\\', '|', '/'];
const CONTOUR_PAD: &[char] = &['|', '/', '-', '\\'];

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
    depth: f32,
    phase: f32,
    nodes: [Vec2; NODES],
    wander: Vec2,
    wander_until: f32,
    next_ripple_at: f32,
}

struct Ripple {
    origin: Vec2,
    age: f32,
    max_age: f32,
    max_radius: f32,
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

struct LilyPad {
    anchor_x: f32,
    anchor_y: f32,
    radius_x: f32,
    radius_y: f32,
    phase: f32,
    has_lotus: bool,
}

/// High-density volumetric ASCII Koi Pond fusing the original shark distance-field tile
/// renderer with Devault-style directional contour tracing (`/ \ | -`) and clean open water.
pub struct KoiScene {
    palette: ScenePalette,
    agents: Vec<SceneAgent>,
    koi: HashMap<String, Koi>,
    ripples: Vec<Ripple>,
    pellets: Vec<Pellet>,
    pads: Vec<LilyPad>,
    cols: usize,
    rows: usize,
}

impl KoiScene {
    pub fn new(palette: ScenePalette) -> Self {
        let pads = vec![
            LilyPad {
                anchor_x: 0.11,
                anchor_y: 0.24,
                radius_x: 5.5,
                radius_y: 2.6,
                phase: 0.4,
                has_lotus: true,
            },
            LilyPad {
                anchor_x: 0.16,
                anchor_y: 0.36,
                radius_x: 3.4,
                radius_y: 1.7,
                phase: 2.2,
                has_lotus: false,
            },
            LilyPad {
                anchor_x: 0.87,
                anchor_y: 0.70,
                radius_x: 5.8,
                radius_y: 2.8,
                phase: 3.8,
                has_lotus: true,
            },
            LilyPad {
                anchor_x: 0.81,
                anchor_y: 0.78,
                radius_x: 3.2,
                radius_y: 1.6,
                phase: 5.1,
                has_lotus: false,
            },
        ];
        Self {
            palette,
            agents: Vec::new(),
            koi: HashMap::new(),
            ripples: Vec::new(),
            pellets: Vec::new(),
            pads,
            cols: 120,
            rows: 42,
        }
    }

    fn spawn_koi(address: &str, cols: f32, rows: f32, existing: &[Vec2]) -> Koi {
        let seed = str_seed(address);
        let variety = match seed % 4 {
            0 => KoiVariety::Kohaku,
            1 => KoiVariety::Yamabuki,
            2 => KoiVariety::Showa,
            _ => KoiVariety::Asagi,
        };
        let mut best = Vec2::new(cols * 0.5, rows * 0.45);
        let mut best_room = -1.0f32;
        for k in 0..10u32 {
            let p = Vec2::new(
                (0.18 + 0.64 * hash01(seed, 1 + 10 * k)) * cols,
                (0.18 + 0.54 * hash01(seed, 2 + 10 * k)) * rows,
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
                best.x - heading.cos() * i as f32 * 1.05,
                best.y - heading.sin() * i as f32 * 0.65,
            );
        }
        Koi {
            address: address.to_string(),
            seed,
            variety,
            head: best,
            heading,
            depth: 0.55,
            phase: hash01(seed, 7) * TAU,
            nodes,
            wander: Vec2::new(cols * 0.5, rows * 0.45),
            wander_until: 0.0,
            next_ripple_at: 1.4 + hash01(seed, 11) * 3.0,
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
            k.wander.x *= fx;
            k.wander.y *= fy;
            for n in &mut k.nodes {
                n.x *= fx;
                n.y *= fy;
            }
        }
        self.cols = cols;
        self.rows = rows;
    }

    fn emit_ripple(&mut self, origin: Vec2, max_radius: f32, max_age: f32, color: ColorRgb) {
        if self.ripples.len() < 32 {
            self.ripples.push(Ripple {
                origin,
                age: 0.0,
                max_age,
                max_radius,
                color,
            });
        }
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

    fn sync(&mut self, agents: &[SceneAgent], cols: usize, rows: usize) {
        self.rescale(cols, rows);
        self.agents = agents.to_vec();

        let root_ids: Vec<String> = agents
            .iter()
            .filter(|a| a.parent.is_none())
            .map(|a| a.address.clone())
            .collect();

        self.koi.retain(|addr, _| root_ids.contains(addr));
        for addr in root_ids {
            if !self.koi.contains_key(&addr) {
                let heads: Vec<Vec2> = self.koi.values().map(|k| k.head).collect();
                let fish = Self::spawn_koi(&addr, self.cols as f32, self.rows as f32, &heads);
                self.koi.insert(addr, fish);
            }
        }
    }

    fn drop_prompt(&mut self, address: &str, _preview: &str) {
        let cols = self.cols as f32;
        let rows = self.rows as f32;
        let target = if let Some(k) = self.koi.get(address) {
            Vec2::new(
                (k.head.x + k.heading.cos() * 11.0).clamp(10.0, cols - 10.0),
                (k.head.y + k.heading.sin() * 6.0).clamp(6.0, rows - 12.0),
            )
        } else {
            Vec2::new(cols * 0.5, rows * 0.45)
        };
        self.pellets.push(Pellet {
            address: address.to_string(),
            from: Vec2::new(cols * 0.5, (rows - 4.0).max(2.0)),
            at: target,
            age: 0.0,
            landed: false,
            eaten: false,
        });
    }

    fn tap(&mut self, col: f32, row: f32) {
        self.emit_ripple(Vec2::new(col, row), 9.5, 2.0, self.palette.accent);
    }

    fn step(&mut self, dt: f32, now_sec: f32, cols: usize, rows: usize) {
        self.rescale(cols, rows);
        let dt = dt.clamp(0.001, 0.06);
        let cols_f = self.cols as f32;
        let rows_f = self.rows as f32;
        let max_y = (rows_f - 10.0).max(6.0);

        for r in &mut self.ripples {
            r.age += dt;
        }
        self.ripples.retain(|r| r.age < r.max_age);

        let mut new_ripples: Vec<(Vec2, f32, f32, ColorRgb)> = Vec::new();
        for p in &mut self.pellets {
            p.age += dt;
            if !p.landed && p.age >= 0.40 {
                p.landed = true;
                new_ripples.push((p.at, 9.5, 2.0, self.palette.ready));
            }
        }
        self.pellets.retain(|p| !p.eaten && p.age < 10.0);

        let state_by_addr: HashMap<&str, AgentState> = self
            .agents
            .iter()
            .map(|a| (a.address.as_str(), a.state))
            .collect();

        let other_heads: Vec<(String, Vec2)> = self
            .koi
            .iter()
            .map(|(id, k)| (id.clone(), k.head))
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
                (11.0, 3.1, 0.95)
            } else {
                match status {
                    AgentState::Working => (5.2, 1.45, 0.72),
                    AgentState::Blocked | AgentState::Error => (2.1, 1.3, 0.98),
                    AgentState::DoneUnread => (2.8, 1.05, 0.90),
                    AgentState::DoneRead => (1.2, 0.65, 0.36),
                    AgentState::Idle | AgentState::Shell | AgentState::Finished => (0.9, 0.48, 0.22),
                }
            };

            let goal = if let Some(food_pos) = food {
                food_pos
            } else if status.needs_attention() {
                Vec2::new(
                    cols_f * 0.44 + (now_sec * 0.34 + k.seed as f32).cos() * (cols_f * 0.15),
                    rows_f * 0.42 + (now_sec * 0.34 + k.seed as f32).sin() * (rows_f * 0.14),
                )
            } else if status == AgentState::DoneUnread {
                Vec2::new(
                    cols_f * 0.56 + (now_sec * 0.26 + k.seed as f32).cos() * (cols_f * 0.19),
                    rows_f * 0.44 + (now_sec * 0.26 + k.seed as f32).sin() * (rows_f * 0.16),
                )
            } else {
                if k.head.dist(k.wander) < 5.0 || now_sec > k.wander_until {
                    let mut best = Vec2::new(cols_f * 0.5, rows_f * 0.44);
                    let mut best_room = -1.0f32;
                    for attempt in 0..8u32 {
                        let p = Vec2::new(
                            10.0 + hash01(k.seed.wrapping_add((now_sec * 4.0) as u32), attempt * 5)
                                * (cols_f - 20.0).max(4.0),
                            6.0 + hash01(k.seed.wrapping_add((now_sec * 4.0) as u32), attempt * 5 + 1)
                                * (max_y - 6.0).max(2.0),
                        );
                        let room = other_heads.iter().fold(f32::INFINITY, |m, (id, o)| {
                            if id == &k.address {
                                m
                            } else {
                                m.min((p.x - o.x).powi(2) + ((p.y - o.y) * 2.0).powi(2))
                            }
                        });
                        if room > best_room {
                            best_room = room;
                            best = p;
                        }
                    }
                    k.wander = best;
                    k.wander_until = now_sec + 6.0 + hash01(k.seed, (now_sec as u32) + 9) * 6.0;
                }
                k.wander
            };

            let desired = (goal.y - k.head.y).atan2(goal.x - k.head.x);
            let delta = wrap_angle(desired - k.heading);
            let max_turn = turn_rate * dt;
            k.heading += delta.clamp(-max_turn, max_turn);

            k.head.x = (k.head.x + k.heading.cos() * speed * dt).clamp(6.0, cols_f - 7.0);
            k.head.y = (k.head.y + k.heading.sin() * speed * dt * 0.58).clamp(5.0, max_y);
            k.phase += dt * (1.4 + speed * 0.65);
            k.depth += (target_depth + (now_sec * 0.48 + k.seed as f32).sin() * 0.05 - k.depth)
                * (dt * 0.9).min(1.0);

            let seg = 0.95 + 0.32 * k.depth;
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

            if now_sec >= k.next_ripple_at {
                if status.needs_attention() {
                    new_ripples.push((k.head, 10.5, 2.5, self.palette.blocked));
                    k.next_ripple_at = now_sec + 2.5;
                } else if status == AgentState::DoneUnread {
                    new_ripples.push((k.head, 8.5, 2.6, self.palette.ready));
                    k.next_ripple_at = now_sec + 3.5;
                } else {
                    k.next_ripple_at = now_sec + 5.5;
                }
            }

            for p in &mut self.pellets {
                if p.address == k.address && p.landed && !p.eaten && k.head.dist(p.at) < 2.6 {
                    p.eaten = true;
                    new_ripples.push((p.at, 11.0, 2.0, self.palette.ready));
                }
            }
        }

        for (origin, max_r, max_age, color) in new_ripples {
            self.emit_ripple(origin, max_r, max_age, color);
        }

        let ids: Vec<String> = self.koi.keys().cloned().collect();
        for i in 0..ids.len() {
            for j in (i + 1)..ids.len() {
                let (ah, bh) = (self.koi[&ids[i]].head, self.koi[&ids[j]].head);
                let dx = ah.x - bh.x;
                let dy = (ah.y - bh.y) * 1.8;
                let d = dx.hypot(dy);
                let min_d = 14.0;
                if d > 0.01 && d < min_d {
                    let push = ((min_d - d) / min_d) * 3.5 * dt;
                    let ux = (dx / d) * push;
                    let uy = (dy / d) * push * 0.5;
                    if let Some(ka) = self.koi.get_mut(&ids[i]) {
                        ka.head.x = (ka.head.x + ux).clamp(6.0, cols_f - 7.0);
                        ka.head.y = (ka.head.y + uy).clamp(5.0, max_y);
                    }
                    if let Some(kb) = self.koi.get_mut(&ids[j]) {
                        kb.head.x = (kb.head.x - ux).clamp(6.0, cols_f - 7.0);
                        kb.head.y = (kb.head.y - uy).clamp(5.0, max_y);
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

        // 1. Quiet, sparse water shimmer (Devault Hide-Shadows calm)
        for row in (3..grid.rows.saturating_sub(4)).step_by(4) {
            for col in (4..grid.cols.saturating_sub(4)).step_by(15) {
                let w = (col as f32 * 0.09 + now_sec * 0.5 + row as f32 * 0.7).sin();
                if w > 0.76 {
                    grid.put(col as f32, row as f32, -3.0, '~', p.water_tint, None, false);
                }
            }
        }

        // 2. Expanding concentric ASCII ripples
        for r in &self.ripples {
            let prog = (r.age / r.max_age).clamp(0.0, 1.0);
            let rad = 1.0 + prog * r.max_radius;
            let fade = (1.0 - prog).powf(1.3);
            let col = p.bg.mix(r.color, 0.14 + 0.58 * fade);
            let ch = if prog < 0.35 {
                'o'
            } else if prog < 0.7 {
                '°'
            } else {
                '·'
            };
            let steps = (rad * 4.5).clamp(12.0, 42.0) as usize;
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

        // 3. Sculpted Volumetric ASCII Lily Pads with Devault contour rims
        for pad in &self.pads {
            let cx = pad.anchor_x * grid.cols as f32 + (now_sec * 0.35 + pad.phase).sin() * 0.7;
            let cy = pad.anchor_y * grid.rows as f32 + (now_sec * 0.28 + pad.phase).cos() * 0.35;
            let x0 = (cx - pad.radius_x - 1.0).floor() as isize;
            let x1 = (cx + pad.radius_x + 1.0).ceil() as isize;
            let y0 = (cy - pad.radius_y - 1.0).floor() as isize;
            let y1 = (cy + pad.radius_y + 1.0).ceil() as isize;
            for py in y0..=y1 {
                for px in x0..=x1 {
                    let dx = (px as f32 - cx) / pad.radius_x;
                    let dy = (py as f32 - cy) / pad.radius_y;
                    let r2 = dx * dx + dy * dy;
                    if r2 > 1.0 {
                        continue;
                    }
                    // Classic V-notch
                    if dx > 0.18 && dy.abs() < 0.28 {
                        continue;
                    }
                    let edge = r2 > 0.68;
                    let ch = if edge {
                        let ang = dy.atan2(dx);
                        let sector = ((ang / PI * 4.0).round() as isize).rem_euclid(4) as usize;
                        CONTOUR_PAD[sector]
                    } else if r2 < 0.25 {
                        ':'
                    } else {
                        '.'
                    };
                    let pad_bg = p.bg.mix(p.pad, if edge { 0.26 } else { 0.16 });
                    let pad_fg = p.bg.mix(p.pad, if edge { 0.78 } else { 0.48 });
                    grid.put(px as f32, py as f32, 3.2, ch, pad_fg, Some(pad_bg), false);
                }
            }
            if pad.has_lotus {
                grid.put(cx, cy, 3.5, '*', p.lotus, Some(p.bg.mix(p.lotus, 0.22)), true);
                grid.put(cx - 1.0, cy, 3.4, '(', p.bg.mix(p.lotus, 0.75), None, false);
                grid.put(cx + 1.0, cy, 3.4, ')', p.bg.mix(p.lotus, 0.75), None, false);
            }
        }

        // 4. Volumetric Distance-Field + Contour-Traced Koi (Shark + Devault Hybrid)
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
                0.85
            } else {
                0.42
            };
            let radius = 1.95 + 1.15 * k.depth;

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

            // Sweeping pectoral fins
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

            for (g, &best) in shade.iter().enumerate() {
                if best <= 0.0 {
                    continue;
                }
                let gx = (g % gw) as isize + x0;
                let gy = (g / gw) as isize + y0;
                let node = node_at[g] as u32;
                let fin_cell = is_fin[g];
                let spot = hash01(k.seed, node / 2 + 19);

                let raw = if agent.state.needs_attention() {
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
                            if spot < 0.34 {
                                p.blocked
                            } else if spot < 0.56 {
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

                // Devault-style directional contour edge glyphs + volumetric density ramp
                let ch = if !fin_cell && best < 0.24 {
                    let sector = ((dir_at[g] / PI * 4.0).round() as isize).rem_euclid(4) as usize;
                    CONTOUR_BODY[sector]
                } else if fin_cell {
                    FIN_EDGE[((node as isize + gx).unsigned_abs() as usize) % FIN_EDGE.len()]
                } else {
                    RAMP[((best * RAMP.len() as f32) as usize).min(RAMP.len() - 1)]
                };

                grid.put(gx as f32, gy as f32, k.depth + 1.0, ch, fg_col, tile_bg, best > 0.62);

                if !fin_cell && !resting && k.depth > 0.38 {
                    grid.put(
                        gx as f32 + 1.8,
                        gy as f32 + 1.2,
                        -1.2,
                        ' ',
                        p.bg,
                        Some(p.bg.mix(p.shadow, 0.45 * k.depth)),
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

            // Emit clean modern sans-serif floating whisper label (ONLY for active/needs-you/ready/selected)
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
                    row: (min_y - 2.6).max(3.8),
                    text,
                    dot_color: p.tint_for(agent.state),
                    selected: agent.selected,
                });
            }
        }

        // 5. Tiny trailing sub-agent minnows
        let mut child_order: HashMap<&str, usize> = HashMap::new();
        for child in self.agents.iter().filter(|a| a.parent.is_some()) {
            let Some(parent_addr) = child.parent.as_deref() else {
                continue;
            };
            let Some(parent_koi) = self.koi.get(parent_addr) else {
                continue;
            };
            let ord = *child_order.entry(parent_addr).and_modify(|n| *n += 1).or_insert(0);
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

        // 6. Floating prompt pellets
        for pl in &self.pellets {
            let h = (pl.age / 0.40).clamp(0.0, 1.0);
            let x = if pl.landed {
                pl.at.x
            } else {
                pl.from.x + (pl.at.x - pl.from.x) * h
            };
            let y = if pl.landed {
                pl.at.y
            } else {
                pl.from.y + (pl.at.y - pl.from.y) * h
            };
            grid.put(x, y, 5.0, '●', p.ready, None, true);
        }
    }
}
