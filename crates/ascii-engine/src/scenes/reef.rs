use crate::grid::{AsciiGrid, ColorRgb, HitTarget, hash01, str_seed};
use crate::scene::{AsciiScene, FloatingLabel, SceneAgent, ScenePalette};
use herdr_client::AgentState;
use std::collections::HashMap;
use std::f32::consts::TAU;

const NODES: usize = 14;
const RAMP: &[char] = &[':', ';', 't', '%', 'S', 'X', '8', '#', '@'];
const EDGE: &[char] = &['.', '\'', ',', '`'];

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

struct Shark {
    address: String,
    seed: u32,
    head: Vec2,
    heading: f32,
    z: f32,
    phase: f32,
    hammer: bool,
    nodes: [Vec2; NODES],
    wander: Vec2,
    wander_until: f32,
}

struct Baitfish {
    pos: Vec2,
    vx: f32,
    vy: f32,
}

struct Pellet {
    address: String,
    preview: String,
    from: Vec2,
    at: Vec2,
    stage: PelletStage,
    t: f32,
    bite_heading: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PelletStage {
    Fly,
    Splash,
    Sink,
    Eaten,
}

/// Reimagined 60fps ASCII Reef scene: articulated sharks, sub-agent remoras,
/// surface-breach alert beacons for blocked agents, and glowing review buoys for unread done agents.
pub struct ReefScene {
    palette: ScenePalette,
    agents: Vec<SceneAgent>,
    sharks: HashMap<String, Shark>,
    fish: Vec<Baitfish>,
    pellets: Vec<Pellet>,
    cols: usize,
    rows: usize,
}

impl ReefScene {
    pub fn new(palette: ScenePalette) -> Self {
        let fish = (0..22)
            .map(|i| Baitfish {
                pos: Vec2::new(hash01(i, 9) * 100.0, hash01(i, 17) * 24.0),
                vx: 2.2,
                vy: 0.0,
            })
            .collect();
        Self {
            palette,
            agents: Vec::new(),
            sharks: HashMap::new(),
            fish,
            pellets: Vec::new(),
            cols: 100,
            rows: 22,
        }
    }

    fn spawn_shark(address: &str, cols: f32, rows: f32, existing: &[Vec2]) -> Shark {
        let seed = str_seed(address);
        let mut best = Vec2::new(cols * 0.5, rows * 0.5);
        let mut best_room = -1.0f32;
        for k in 0..8u32 {
            let p = Vec2::new(
                (0.14 + 0.72 * hash01(seed, 1 + 10 * k)) * cols,
                (0.18 + 0.64 * hash01(seed, 2 + 10 * k)) * rows,
            );
            let room = existing.iter().fold(f32::INFINITY, |m, o| {
                m.min((p.x - o.x).powi(2) + ((p.y - o.y) * 1.9).powi(2))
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
                best.x - heading.cos() * i as f32 * 0.9,
                best.y - heading.sin() * i as f32 * 0.9,
            );
        }
        Shark {
            address: address.to_string(),
            seed,
            head: best,
            heading,
            z: 0.35,
            phase: hash01(seed, 7) * TAU,
            hammer: hash01(seed, 4) < 0.35,
            nodes,
            wander: Vec2::new(cols * 0.5, rows * 0.5),
            wander_until: 0.0,
        }
    }

    fn rescale(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(16);
        let rows = rows.max(8);
        if cols == self.cols && rows == self.rows {
            return;
        }
        let fx = cols as f32 / self.cols as f32;
        let fy = rows as f32 / self.rows as f32;
        for s in self.sharks.values_mut() {
            s.head.x *= fx;
            s.head.y *= fy;
            s.wander.x *= fx;
            s.wander.y *= fy;
            for n in &mut s.nodes {
                n.x *= fx;
                n.y *= fy;
            }
        }
        for f in &mut self.fish {
            f.pos.x *= fx;
            f.pos.y *= fy;
        }
        self.cols = cols;
        self.rows = rows;
    }
}

fn wrap_angle(a: f32) -> f32 {
    a.sin().atan2(a.cos())
}

fn girth(u: f32) -> f32 {
    (std::f32::consts::PI * u.powf(0.55)).sin().max(0.28)
}

impl AsciiScene for ReefScene {
    fn set_palette(&mut self, palette: ScenePalette) {
        self.palette = palette;
    }

    fn sync(&mut self, agents: &[SceneAgent], cols: usize, rows: usize) {
        self.rescale(cols, rows);
        self.agents = agents.to_vec();

        // Keep root sharks for top-level agents (sub-agents swim as trailing remoras).
        let root_ids: Vec<String> = agents
            .iter()
            .filter(|a| a.parent.is_none())
            .map(|a| a.address.clone())
            .collect();

        self.sharks.retain(|addr, _| root_ids.contains(addr));
        for addr in root_ids {
            if !self.sharks.contains_key(&addr) {
                let heads: Vec<Vec2> = self.sharks.values().map(|s| s.head).collect();
                let shark = Self::spawn_shark(&addr, self.cols as f32, self.rows as f32, &heads);
                self.sharks.insert(addr, shark);
            }
        }
    }

    fn drop_prompt(&mut self, address: &str, preview: &str) {
        let cols = self.cols as f32;
        let rows = self.rows as f32;
        let target = if let Some(s) = self.sharks.get(address) {
            Vec2::new(
                (s.head.x + s.heading.cos() * 8.0).clamp(4.0, cols - 4.0),
                (s.head.y + s.heading.sin() * 4.5).clamp(2.5, rows - 2.5),
            )
        } else {
            Vec2::new(cols * 0.5, rows * 0.5)
        };
        self.pellets.push(Pellet {
            address: address.to_string(),
            preview: preview.chars().take(28).collect(),
            from: Vec2::new(cols * 0.5, 0.5),
            at: target,
            stage: PelletStage::Fly,
            t: 0.0,
            bite_heading: 0.0,
        });
    }

    fn step(&mut self, dt: f32, now_sec: f32, cols: usize, rows: usize) {
        self.rescale(cols, rows);
        let dt = dt.clamp(0.001, 0.08);
        let cols_f = self.cols as f32;
        let rows_f = self.rows as f32;

        // Advance pellets
        for p in &mut self.pellets {
            p.t += dt;
            match p.stage {
                PelletStage::Fly if p.t >= 0.45 => {
                    p.stage = PelletStage::Splash;
                    p.t = 0.0;
                }
                PelletStage::Splash if p.t >= 0.35 => {
                    p.stage = PelletStage::Sink;
                    p.t = 0.0;
                }
                _ => {}
            }
        }
        self.pellets.retain(|p| match p.stage {
            PelletStage::Eaten => p.t < 0.55,
            _ => p.t < 12.0,
        });

        let state_by_addr: HashMap<&str, AgentState> = self
            .agents
            .iter()
            .map(|a| (a.address.as_str(), a.state))
            .collect();

        let other_heads: Vec<(String, Vec2)> = self
            .sharks
            .iter()
            .map(|(k, s)| (k.clone(), s.head))
            .collect();

        // Update shark kinematics
        for s in self.sharks.values_mut() {
            let status = state_by_addr
                .get(s.address.as_str())
                .copied()
                .unwrap_or(AgentState::Idle);
            let food = self
                .pellets
                .iter()
                .find(|p| p.address == s.address && matches!(p.stage, PelletStage::Splash | PelletStage::Sink))
                .map(|p| p.at);

            let (base_speed, turn_rate, target_z) = if food.is_some() {
                (14.0, 4.2, 0.85)
            } else {
                match status {
                    AgentState::Working => (9.2, 2.7, 0.65),
                    AgentState::Blocked | AgentState::Error => (2.6, 2.4, 0.98),
                    AgentState::DoneUnread => (3.8, 1.8, 0.88),
                    AgentState::DoneRead => (1.8, 1.1, 0.45),
                    AgentState::Idle | AgentState::Shell | AgentState::Finished => (0.9, 0.5, 0.14),
                }
            };

            let goal = if let Some(food_pos) = food {
                food_pos
            } else if status.needs_attention() {
                // Breaches near left/right glass with an urgent pulse
                Vec2::new(
                    if s.head.x < cols_f * 0.5 { 8.0 } else { cols_f - 9.0 },
                    rows_f * 0.45 + (now_sec * 2.6 + s.seed as f32).sin() * 2.0,
                )
            } else if status == AgentState::DoneUnread {
                // Circles near upper-center review surface
                Vec2::new(
                    cols_f * 0.5 + (now_sec * 0.45 + s.seed as f32).cos() * cols_f * 0.28,
                    rows_f * 0.45 + (now_sec * 0.45 + s.seed as f32).sin() * rows_f * 0.22,
                )
            } else {
                if s.head.dist(s.wander) < 4.0 || now_sec > s.wander_until {
                    let mut best = Vec2::new(cols_f * 0.5, rows_f * 0.5);
                    let mut best_room = -1.0f32;
                    for k in 0..6u32 {
                        let p = Vec2::new(
                            5.0 + hash01(s.seed.wrapping_add((now_sec * 10.0) as u32), k * 3)
                                * (cols_f - 10.0).max(2.0),
                            2.5 + hash01(s.seed.wrapping_add((now_sec * 10.0) as u32), k * 3 + 1)
                                * (rows_f - 5.0).max(2.0),
                        );
                        let room = other_heads.iter().fold(f32::INFINITY, |m, (id, o)| {
                            if id == &s.address {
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
                    s.wander = best;
                    s.wander_until = now_sec + 4.0 + hash01(s.seed, (now_sec as u32) + 5) * 4.5;
                }
                s.wander
            };

            let desired = (goal.y - s.head.y).atan2(goal.x - s.head.x);
            let delta = wrap_angle(desired - s.heading);
            let max_turn = turn_rate * dt;
            s.heading += delta.clamp(-max_turn, max_turn);

            let speed = if status.needs_attention() && s.head.dist(goal) < 3.0 {
                base_speed * 0.25
            } else {
                base_speed
            };
            s.head.x = (s.head.x + s.heading.cos() * speed * dt).clamp(3.0, cols_f - 4.0);
            s.head.y = (s.head.y + s.heading.sin() * speed * dt * 0.62).clamp(2.0, rows_f - 3.0);
            s.phase += dt * if matches!(status, AgentState::Idle | AgentState::Shell) && food.is_none() {
                1.0
            } else {
                2.5 + speed * 0.9
            };
            s.z += (target_z + (now_sec * 0.7 + s.seed as f32).sin() * 0.06 - s.z)
                * (dt * 1.1).min(1.0);

            // Follow-the-leader articulated spine
            let seg = 0.85 + 0.28 * s.z;
            s.nodes[0] = s.head;
            for i in 1..NODES {
                let a = s.nodes[i - 1];
                let b = s.nodes[i];
                let dx = b.x - a.x;
                let dy = b.y - a.y;
                let d = dx.hypot(dy).max(0.0001);
                if d > seg {
                    s.nodes[i] = Vec2::new(a.x + (dx / d) * seg, a.y + (dy / d) * seg);
                }
            }

            // Chomp pellet if reached
            for p in &mut self.pellets {
                if p.address == s.address
                    && matches!(p.stage, PelletStage::Splash | PelletStage::Sink)
                    && s.head.dist(p.at) < 2.2
                {
                    p.stage = PelletStage::Eaten;
                    p.t = 0.0;
                    p.bite_heading = s.heading;
                }
            }
        }

        // Gentle shark-to-shark separation so labels & bodies don't stack
        let keys: Vec<String> = self.sharks.keys().cloned().collect();
        for i in 0..keys.len() {
            for j in (i + 1)..keys.len() {
                let (a_head, b_head) = (self.sharks[&keys[i]].head, self.sharks[&keys[j]].head);
                let dx = a_head.x - b_head.x;
                let dy = (a_head.y - b_head.y) * 1.8;
                let d = dx.hypot(dy);
                let min_d = 9.0;
                if d > 0.001 && d < min_d {
                    let push = ((min_d - d) / min_d) * 5.0 * dt;
                    let ux = (dx / d) * push;
                    let uy = (dy / d) * push * 0.55;
                    if let Some(sa) = self.sharks.get_mut(&keys[i]) {
                        sa.head.x = (sa.head.x + ux).clamp(3.0, cols_f - 4.0);
                        sa.head.y = (sa.head.y + uy).clamp(2.0, rows_f - 3.0);
                    }
                    if let Some(sb) = self.sharks.get_mut(&keys[j]) {
                        sb.head.x = (sb.head.x - ux).clamp(3.0, cols_f - 4.0);
                        sb.head.y = (sb.head.y - uy).clamp(2.0, rows_f - 3.0);
                    }
                }
            }
        }

        // Ambient baitfish school scattering from shark heads
        let drift = Vec2::new((now_sec * 0.14).cos() * 2.5, (now_sec * 0.19).sin() * 0.6);
        let heads: Vec<Vec2> = self.sharks.values().map(|s| s.head).collect();
        for f in &mut self.fish {
            f.vx += (drift.x - f.vx) * dt * 0.7;
            f.vy += (drift.y - f.vy) * dt * 0.7;
            for h in &heads {
                let d = f.pos.dist(*h);
                if d > 0.1 && d < 7.0 {
                    f.vx += ((f.pos.x - h.x) / d) * 14.0 * dt;
                    f.vy += ((f.pos.y - h.y) / d) * 8.0 * dt;
                }
            }
            f.pos.x = (f.pos.x + f.vx * dt).rem_euclid(cols_f);
            f.pos.y = (f.pos.y + f.vy * dt).rem_euclid(rows_f);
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

        // Subtle animated pelagic water caustics in background
        let caustic_fg = p.bg.mix(p.water_tint, 0.85);
        for row in (1..grid.rows).step_by(3) {
            for col in (2..grid.cols).step_by(9) {
                let wave = ((col as f32 * 0.12 + now_sec * 0.9 + row as f32 * 0.7).sin() + 1.0) * 0.5;
                if wave > 0.78 {
                    let ch = if wave > 0.9 { '~' } else { '·' };
                    grid.put(col as f32, row as f32, -2.0, ch, caustic_fg, None, false);
                }
            }
        }

        // Baitfish
        let fish_fg = p.bg.mix(p.dim, 0.55);
        for f in &self.fish {
            let ch = if f.vx >= 0.0 { '>' } else { '<' };
            grid.put(f.pos.x, f.pos.y, -0.5, ch, fish_fg, None, false);
        }

        let flecks = [
            ColorRgb::from_hex(0x38bdf8),
            ColorRgb::from_hex(0x818cf8),
            ColorRgb::from_hex(0x2dd4bf),
        ];

        // Paint root sharks
        for agent in self.agents.iter().filter(|a| a.parent.is_none()) {
            let Some(s) = self.sharks.get(&agent.address) else {
                continue;
            };
            let tint = p.tint_for(agent.state);
            let k = 0.45 + 0.55 * s.z;
            let radius = 1.45 + 0.95 * s.z;

            // Wagging spine points
            let mut pts = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); NODES];
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;

            for i in 0..NODES {
                let u = i as f32 / (NODES - 1) as f32;
                let nx = s.nodes[(i + 1).min(NODES - 1)];
                let pv = s.nodes[i.saturating_sub(1)];
                let ang = (nx.y - pv.y).atan2(nx.x - pv.x);
                let wag = (s.phase - u * 4.8).sin() * 0.45 * u.powf(1.4);
                let norm_x = -ang.sin();
                let norm_y = ang.cos();
                let x = s.nodes[i].x + norm_x * wag;
                let y = s.nodes[i].y + norm_y * wag * 0.6;
                pts[i] = (x, y, norm_x, norm_y);
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }

            // Record click hit target generously around the shark body + label
            hits.push(HitTarget {
                address: agent.address.clone(),
                x0: min_x - radius - 2.0,
                y0: min_y - radius - 2.5,
                x1: max_x + radius + 3.0,
                y1: max_y + radius + 1.5,
                priority: s.z + if agent.selected { 2.0 } else { 0.0 },
            });

            // Stamp body capsules onto grid (aspect-corrected y by ~1.7x so sharks look sleek in monospace cells)
            let x0 = (min_x - radius - 3.0).floor() as isize;
            let y0 = (min_y - radius - 2.0).floor() as isize;
            let x1 = (max_x + radius + 3.0).ceil() as isize;
            let y1 = (max_y + radius + 2.0).ceil() as isize;
            let gw = (x1 - x0 + 1).max(1) as usize;
            let gh = (y1 - y0 + 1).max(1) as usize;
            if gw * gh > 4096 {
                continue;
            }
            let mut shade = vec![0.0f32; gw * gh];
            let mut node_at = vec![0u8; gw * gh];

            let mut stamp = |ax: f32, ay: f32, bx: f32, by: f32, r_a: f32, r_b: f32, idx_node: u8, flat: Option<f32>| {
                let vx = bx - ax;
                let vy = (by - ay) * 1.7;
                let len2 = (vx * vx + vy * vy).max(0.001);
                let rm = r_a.max(r_b) + 0.5;
                let gx0 = ((ax.min(bx) - rm).floor() as isize - x0).max(0) as usize;
                let gx1 = (((ax.max(bx) + rm).ceil() as isize - x0).min(gw as isize - 1)).max(0) as usize;
                let gy0 = ((ay.min(by) - rm).floor() as isize - y0).max(0) as usize;
                let gy1 = (((ay.max(by) + rm).ceil() as isize - y0).min(gh as isize - 1)).max(0) as usize;
                for gy in gy0..=gy1 {
                    for gx in gx0..=gx1 {
                        let cx = (gx as isize + x0) as f32 + 0.5 - ax;
                        let cy = ((gy as isize + y0) as f32 + 0.5 - ay) * 1.7;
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
                    radius * girth(u0),
                    radius * girth(u1),
                    i as u8,
                    None,
                );
            }

            // Pectoral fins, tail lobes, and optional hammerhead
            let fin_p = pts[4];
            let fin_q = pts[6];
            let tail_base = pts[NODES - 2];
            let tail_tip = pts[NODES - 1];
            for side in [-1.0f32, 1.0] {
                stamp(
                    fin_p.0,
                    fin_p.1,
                    fin_q.0 + fin_q.2 * side * (radius + 1.3),
                    fin_q.1 + fin_q.3 * side * (radius + 0.7) * 0.65,
                    0.7,
                    0.5,
                    4,
                    Some(0.24),
                );
                stamp(
                    tail_base.0,
                    tail_base.1,
                    tail_tip.0 + tail_tip.2 * side * 1.7,
                    tail_tip.1 + tail_tip.3 * side * 1.1,
                    0.6,
                    0.45,
                    (NODES - 1) as u8,
                    Some(0.26),
                );
                if s.hammer {
                    let h = pts[0];
                    stamp(
                        h.0,
                        h.1,
                        h.0 + h.2 * side * (radius + 1.1),
                        h.1 + h.3 * side * (radius + 0.6) * 0.65,
                        0.65,
                        0.55,
                        0,
                        Some(0.32),
                    );
                }
            }

            // Commit shaded cells to AsciiGrid
            for (g, &best) in shade.iter().enumerate() {
                if best <= 0.0 {
                    continue;
                }
                let gx = (g % gw) as isize + x0;
                let gy = (g / gw) as isize + y0;
                let node = node_at[g] as u32;
                let fleck = hash01(s.seed, node * 13 + (best * 10.0) as u32) < 0.08;
                let tile_bg = if fleck {
                    p.bg.mix(flecks[(node as usize) % 3], 0.45 * k)
                } else {
                    p.bg.mix(tint, (0.18 + 0.42 * best) * k)
                };
                let ch = if best < 0.16 {
                    EDGE[((node as isize + gx).unsigned_abs() as usize) % EDGE.len()]
                } else {
                    RAMP[((best * RAMP.len() as f32) as usize).min(RAMP.len() - 1)]
                };
                let fg = p.bg.mix(tint, 0.55 + 0.45 * best * k);
                grid.put(gx as f32, gy as f32, s.z + 1.0, ch, fg, Some(tile_bg), agent.selected);
                // Soft sand shadow below surface-swimming sharks
                if s.z > 0.35 && !matches!(agent.state, AgentState::Idle | AgentState::Shell) {
                    grid.put(
                        gx as f32 + 1.5,
                        gy as f32 + 1.0,
                        -1.0,
                        ' ',
                        p.bg,
                        Some(p.bg.mix(ColorRgb::new(0, 0, 0), 0.4 * s.z)),
                        false,
                    );
                }
            }

            // Glowing eyes
            let e = pts[1];
            for side in [-1.0f32, 1.0] {
                grid.put(
                    e.0 + e.2 * side * radius * 0.45,
                    e.1 + e.3 * side * radius * 0.28,
                    s.z + 1.2,
                    'o',
                    ColorRgb::new(255, 255, 255),
                    Some(p.bg.mix(tint, 0.6 * k)),
                    true,
                );
            }

            // Pulsing beacon for Blocked / Error / Ready!
            if agent.state.needs_attention() || agent.state == AgentState::DoneUnread {
                let pulse = ((now_sec * 4.5).sin() + 1.0) * 0.5;
                let badge = if agent.state.needs_attention() {
                    if pulse > 0.5 { "[! NEEDS YOU]" } else { "<! NEEDS YOU>" }
                } else {
                    "[* READY]"
                };
                let bx = (s.head.x as isize - (badge.len() as isize / 2))
                    .clamp(1, (grid.cols as isize - badge.len() as isize - 1).max(1));
                let by = (min_y.floor() as isize - 2).clamp(0, grid.rows as isize - 1);
                grid.put_text(
                    bx,
                    by,
                    8.5,
                    badge,
                    ColorRgb::new(255, 255, 255),
                    Some(p.bg.mix(tint, 0.55 + 0.35 * pulse)),
                    true,
                );
            }

            // Crisp floating shark label (selection highlighted)
            let short_label: String = agent.label.chars().take(24).collect();
            let prefix = if agent.selected { "▸ " } else { "" };
            let tag = format!("{prefix}{short_label}");
            let lx = (s.head.x as isize - (tag.len() as isize / 2))
                .clamp(1, (grid.cols as isize - tag.len() as isize - 1).max(1));
            let ly = if min_y > 2.5 {
                min_y.floor() as isize - 1
            } else {
                (max_y.ceil() as isize + 1).min(grid.rows as isize - 1)
            };
            let label_bg = if agent.selected {
                Some(p.bg.mix(p.selected_ring, 0.32))
            } else {
                Some(p.bg.mix(ColorRgb::new(0, 0, 0), 0.45))
            };
            grid.put_text(
                lx,
                ly,
                7.0,
                &tag,
                if agent.selected { p.fg } else { tint },
                label_bg,
                agent.selected,
            );
        }

        // Paint sub-agent remoras trailing their parent shark
        let mut child_order: HashMap<&str, usize> = HashMap::new();
        for child in self.agents.iter().filter(|a| a.parent.is_some()) {
            let Some(parent_addr) = child.parent.as_deref() else {
                continue;
            };
            let Some(parent_shark) = self.sharks.get(parent_addr) else {
                continue;
            };
            let ord = *child_order.entry(parent_addr).and_modify(|n| *n += 1).or_insert(0);
            let tail = parent_shark.nodes[NODES - 1];
            let side = if ord % 2 == 0 { 1.0 } else { -1.0 };
            let trailing = 2.5 + (ord / 2) as f32 * 1.8;
            let sway = side * (1.2 + 0.4 * (parent_shark.phase * 0.6 + ord as f32).sin());
            let x = tail.x - parent_shark.heading.cos() * trailing + parent_shark.heading.sin() * sway;
            let y = tail.y - parent_shark.heading.sin() * trailing * 0.6 - parent_shark.heading.cos() * sway * 0.6;
            let forward = if parent_shark.heading.cos() >= 0.0 { 1.0 } else { -1.0 };
            let tint = p.tint_for(child.state);
            grid.put(x, y, parent_shark.z + 1.3, 'o', tint, None, true);
            grid.put(
                x - forward,
                y,
                parent_shark.z + 1.3,
                if forward > 0.0 { '>' } else { '<' },
                tint,
                None,
                false,
            );
            hits.push(HitTarget {
                address: child.address.clone(),
                x0: x - 2.0,
                y0: y - 1.0,
                x1: x + 2.0,
                y1: y + 1.0,
                priority: parent_shark.z + 1.5,
            });
        }

        // Feeder chute at top-center + animated prompt pellets
        let feeding = self.pellets.iter().any(|pl| pl.stage == PelletStage::Fly);
        let chute_bg = p.bg.mix(p.accent, if feeding { 0.55 } else { 0.22 });
        grid.put_text(
            (grid.cols as isize / 2) - 1,
            0,
            9.0,
            "[≡]",
            p.accent,
            Some(chute_bg),
            true,
        );

        for pl in &self.pellets {
            match pl.stage {
                PelletStage::Fly => {
                    let h = (pl.t / 0.45).min(1.0);
                    let x = pl.from.x + (pl.at.x - pl.from.x) * h;
                    let y = pl.from.y + (pl.at.y - pl.from.y) * h;
                    grid.put(x, y, 8.5, '●', p.ready, None, true);
                }
                PelletStage::Splash => {
                    let r = 0.8 + pl.t * 7.0;
                    for step in 0..10 {
                        let a = step as f32 * (TAU / 10.0);
                        grid.put(
                            pl.at.x + a.cos() * r,
                            pl.at.y + a.sin() * r * 0.55,
                            6.5,
                            '°',
                            p.bg.mix(p.accent, 1.0 - pl.t * 2.2),
                            None,
                            false,
                        );
                    }
                    grid.put(pl.at.x, pl.at.y, 7.5, '●', p.ready, None, true);
                }
                PelletStage::Sink => {
                    grid.put(
                        pl.at.x,
                        pl.at.y,
                        2.5,
                        '●',
                        p.ready,
                        Some(p.bg.mix(p.ready, 0.2)),
                        true,
                    );
                    if !pl.preview.is_empty() {
                        grid.put_text(
                            pl.at.x as isize + 2,
                            pl.at.y as isize,
                            7.2,
                            &pl.preview,
                            p.ready,
                            None,
                            false,
                        );
                    }
                }
                PelletStage::Eaten => {
                    let bite_red = ColorRgb::new(255, 56, 92);
                    for i in 0..8u32 {
                        let a = i as f32 * 2.39996 + pl.bite_heading;
                        let r = 1.6 + pl.t * 6.5;
                        let ch = match i % 3 {
                            0 => '*',
                            1 => '!',
                            _ => '+',
                        };
                        grid.put(
                            pl.at.x + a.cos() * r,
                            pl.at.y + a.sin() * r * 0.55,
                            8.0,
                            ch,
                            p.bg.mix(bite_red, (1.0 - pl.t / 0.55).max(0.0)),
                            None,
                            true,
                        );
                    }
                }
            }
        }
    }
}
