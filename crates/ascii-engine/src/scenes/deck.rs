use crate::grid::{AsciiGrid, ColorRgb, HitTarget, str_seed};
use crate::scene::{AsciiScene, FloatingLabel, SceneAgent, ScenePalette, micro_sprite};
use herdr_client::AgentState;
use std::collections::BTreeMap;

struct Packet {
    address: String,
    t: f32,
}

/// Crisp cyber-terminal ASCII Telemetry Deck: projects arranged as live clusters,
/// agents rendered as animated ASCII radar cards with activity waveforms, pulsing alerts,
/// and animated prompt packets.
pub struct DeckScene {
    palette: ScenePalette,
    agents: Vec<SceneAgent>,
    packets: Vec<Packet>,
    cols: usize,
    rows: usize,
}

impl DeckScene {
    pub fn new(palette: ScenePalette) -> Self {
        Self {
            palette,
            agents: Vec::new(),
            packets: Vec::new(),
            cols: 100,
            rows: 22,
        }
    }
}

impl AsciiScene for DeckScene {
    fn set_palette(&mut self, palette: ScenePalette) {
        self.palette = palette;
    }

    fn sync(&mut self, agents: &[SceneAgent], cols: usize, rows: usize) {
        self.agents = agents.to_vec();
        self.cols = cols.max(20);
        self.rows = rows.max(8);
    }

    fn drop_prompt(&mut self, address: &str, _preview: &str) {
        self.packets.push(Packet {
            address: address.to_string(),
            t: 0.0,
        });
    }

    fn step(&mut self, dt: f32, _now_sec: f32, cols: usize, rows: usize) {
        self.cols = cols.max(20);
        self.rows = rows.max(8);
        for p in &mut self.packets {
            p.t += dt;
        }
        self.packets.retain(|p| p.t < 1.2);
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

        // Subtle radar dot grid
        let dot_fg = p.bg.mix(p.dim, 0.35);
        for r in (1..grid.rows).step_by(2) {
            for c in (2..grid.cols).step_by(6) {
                grid.put(c as f32, r as f32, -2.0, '·', dot_fg, None, false);
            }
        }

        // Animated top telemetry sweep line
        let sweep_col = ((now_sec * 28.0) as usize) % grid.cols.max(1);
        for offset in 0..8usize {
            let col = sweep_col.saturating_sub(offset);
            let fade = 1.0 - offset as f32 / 8.0;
            grid.put(
                col as f32,
                0.0,
                1.0,
                '━',
                p.bg.mix(p.accent, 0.25 + 0.65 * fade),
                None,
                offset == 0,
            );
        }

        if self.agents.is_empty() {
            grid.put_text(
                3,
                (grid.rows / 2) as isize,
                5.0,
                "[ NO ACTIVE AGENTS IN VIEW ]",
                p.dim,
                None,
                false,
            );
            return;
        }

        // Group agents by project cleanly into columns/cards
        let mut by_project: BTreeMap<&str, Vec<&SceneAgent>> = BTreeMap::new();
        for a in &self.agents {
            by_project.entry(a.project.as_str()).or_default().push(a);
        }

        let card_w: usize = 28;
        let card_h: usize = 4;
        let gap_x: usize = 2;
        let gap_y: usize = 1;
        let per_row = ((grid.cols.saturating_sub(2)) / (card_w + gap_x)).max(1);
        let frame_idx = (now_sec * 6.0) as usize;

        let mut slot = 0usize;
        for a in &self.agents {
            let col_idx = slot % per_row;
            let row_idx = slot / per_row;
            let x = 2 + col_idx * (card_w + gap_x);
            let y = 1 + row_idx * (card_h + gap_y);
            slot += 1;

            if y + card_h > grid.rows {
                break;
            }

            let tint = p.tint_for(a.state);
            let pulse = ((now_sec * 4.2 + str_seed(&a.address) as f32).sin() + 1.0) * 0.5;
            let border_fg = if a.selected {
                p.selected_ring
            } else if a.state.needs_attention() {
                p.bg.mix(tint, 0.55 + 0.45 * pulse)
            } else {
                p.bg.mix(tint, 0.55)
            };
            let card_bg = if a.selected {
                Some(p.bg.mix(p.selected_ring, 0.16))
            } else if a.state.needs_attention() {
                Some(p.bg.mix(tint, 0.12 + 0.08 * pulse))
            } else {
                Some(p.bg.mix(ColorRgb::new(22, 30, 42), 0.7))
            };

            // Card box
            let top = format!("┌{}┐", "─".repeat(card_w - 2));
            let mid = format!("│{}│", " ".repeat(card_w - 2));
            let bot = format!("└{}┘", "─".repeat(card_w - 2));
            grid.put_text(x as isize, y as isize, 2.0, &top, border_fg, card_bg, a.selected);
            grid.put_text(x as isize, (y + 1) as isize, 2.0, &mid, border_fg, card_bg, false);
            grid.put_text(x as isize, (y + 2) as isize, 2.0, &mid, border_fg, card_bg, false);
            grid.put_text(x as isize, (y + 3) as isize, 2.0, &bot, border_fg, card_bg, a.selected);

            // Row 1: micro-sprite + agent label
            let sprite = micro_sprite(a.state, frame_idx);
            grid.put_text((x + 2) as isize, (y + 1) as isize, 4.0, sprite, tint, card_bg, true);
            let title: String = a.label.chars().take(card_w - 8).collect();
            grid.put_text(
                (x + 6) as isize,
                (y + 1) as isize,
                4.0,
                &title,
                if a.selected { p.fg } else { p.fg.mix(tint, 0.25) },
                card_bg,
                a.selected,
            );

            // Row 2: live ASCII waveform (working) or state + project tag
            if a.state == AgentState::Working {
                let bars = ['▁', '▂', '▃', '▄', '▅', '▆', '▇'];
                let seed = str_seed(&a.address) as f32;
                let wave: String = (0..12)
                    .map(|i| {
                        let v = ((now_sec * 6.5 + seed + i as f32 * 0.7).sin() + 1.0) * 0.5;
                        bars[((v * bars.len() as f32) as usize).min(bars.len() - 1)]
                    })
                    .collect();
                let line2 = format!("{wave}  WORKING");
                grid.put_text((x + 2) as isize, (y + 2) as isize, 4.0, &line2, tint, card_bg, false);
            } else {
                let info = a
                    .headline
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(a.project.as_str());
                let clipped: String = info.chars().take(card_w - 4).collect();
                grid.put_text((x + 2) as isize, (y + 2) as isize, 4.0, &clipped, p.dim.mix(tint, 0.35), card_bg, false);
            }

            // Packet arrival flash
            if self.packets.iter().any(|pk| pk.address == a.address) {
                grid.put_text(
                    (x + card_w - 7) as isize,
                    y as isize,
                    6.0,
                    "[TX▸]",
                    p.ready,
                    Some(p.bg.mix(p.ready, 0.3)),
                    true,
                );
            }

            hits.push(HitTarget {
                address: a.address.clone(),
                x0: x as f32,
                y0: y as f32,
                x1: (x + card_w) as f32,
                y1: (y + card_h) as f32,
                priority: if a.selected { 2.0 } else { 1.0 },
            });
        }
    }
}
