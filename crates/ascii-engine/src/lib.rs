//! Pure-Rust 60fps ASCII cell-grid engine, Style B pixel-art sprite atlas, and GPUI canvas renderer.

pub mod canvas;
pub mod grid;
pub mod scene;
pub mod scenes;
pub mod sprites;

pub use canvas::{AgentClicked, AsciiStageView, CompanionClicked};
pub use grid::{AsciiGrid, Cell, ColorRgb, HitTarget};
pub use scene::{
    AsciiScene, CastPreset, CompanionKind, FloatingLabel, PondMetrics, SceneAgent, SceneKind,
    ScenePalette, SpriteDraw, SpriteKind, WaterTheme, WeatherMode, micro_sprite,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes::{deck::DeckScene, koi::KoiScene, reef::ReefScene};
    use crate::sprites::SpriteAtlas;
    use herdr_client::AgentState;

    fn sample_agents(count: usize) -> Vec<SceneAgent> {
        let states = [
            AgentState::Blocked,
            AgentState::Working,
            AgentState::DoneUnread,
            AgentState::Idle,
        ];
        let apps = ["claude-code", "codex", "gemini-cli", "opencode"];
        (0..count)
            .map(|i| SceneAgent {
                address: format!("t{i}"),
                label: format!("Agent {i}"),
                project: format!("Proj {}", i % 3),
                app: apps[i % apps.len()].into(),
                state: states[i % states.len()],
                parent: if i > 0 && i % 5 == 0 {
                    Some("t0".into())
                } else {
                    None
                },
                headline: Some("Running build checks".into()),
                selected: i == 0,
                pinned: i == 0,
            })
            .collect()
    }

    #[test]
    fn sprite_atlas_decodes_all_nine_embedded_sprites() {
        let atlas = SpriteAtlas::global();
        for kind in [
            SpriteKind::PadLotus,
            SpriteKind::PadDew,
            SpriteKind::Lantern,
            SpriteKind::Bajie,
            SpriteKind::Wukong,
            SpriteKind::Sanzang,
            SpriteKind::Wujing,
            SpriteKind::Horse,
            SpriteKind::Petals,
        ] {
            let sp = atlas.get(kind).expect("embedded PNG sprite should decode");
            assert!(sp.aspect > 0.2 && sp.aspect < 3.0);
        }
    }

    #[test]
    fn reef_scene_simulates_16_agents_and_emits_hits() {
        let palette = ScenePalette::gruvbox_dark();
        let mut reef = ReefScene::new(palette);
        let agents = sample_agents(16);
        reef.sync(&agents, 120, 24);
        reef.drop_prompt("t0", "run unit tests");

        let mut grid = AsciiGrid::new(120, 24, palette.bg);
        let mut hits = Vec::new();
        let mut labels = Vec::new();
        for f in 0..60 {
            reef.step(1.0 / 60.0, f as f32 / 60.0, 120, 24);
            reef.paint(&mut grid, &mut hits, &mut labels, f as f32 / 60.0);
        }
        assert!(hits.len() >= 13);
    }

    #[test]
    fn koi_pond_simulates_landscape_and_portrait_with_sprites() {
        let palette = ScenePalette::gruvbox_dark();
        for (cols, rows, portrait) in [(120usize, 36usize, false), (58usize, 82usize, true)] {
            let mut pond = KoiScene::new(palette);
            pond.set_layout_metrics(portrait, 5.0, 12.0);
            let agents = sample_agents(8);
            pond.sync(&agents, cols, rows);
            pond.set_metrics(PondMetrics {
                connected: true,
                dirty_files: 3,
                total_churn: 84,
                worktree_count: 1,
                branch_count: 2,
                subagent_count: 1,
                needs_you_count: 2,
                ready_count: 2,
                working_count: 2,
                done_count: 0,
                idle_count: 2,
            });
            let _ = pond.tap(24.0, 14.0);
            pond.drop_prompt("t0", "check build");
            pond.trigger_completion("t2");

            let mut grid = AsciiGrid::new(cols, rows, palette.bg);
            let mut hits = Vec::new();
            let mut labels = Vec::new();
            let mut sprites = Vec::new();
            for f in 0..60 {
                pond.step(1.0 / 60.0, f as f32 / 60.0, cols, rows);
                pond.paint(&mut grid, &mut hits, &mut labels, f as f32 / 60.0);
                pond.paint_sprites(&mut sprites, f as f32 / 60.0);
            }
            assert!(hits.len() >= 7);
            assert!(!labels.is_empty());
            assert!(sprites.len() >= 6);
            assert!(
                sprites.iter().any(|s| s.kind == SpriteKind::PadLotus),
                "active working/ready pond should bloom lotus pads"
            );
        }
    }

    #[test]
    fn koi_pond_pads_and_companions_reflect_metrics_and_taps() {
        let palette = ScenePalette::moonlit_jade();
        let mut pond = KoiScene::new(palette);
        pond.set_layout_metrics(false, 4.5, 13.0);
        pond.step(0.016, 1.0, 120, 42);

        // Idle pond: all perimeter lily pads stay calm PadDew
        pond.set_metrics(PondMetrics {
            connected: true,
            ..PondMetrics::default()
        });
        let mut idle_sprites = Vec::new();
        pond.paint_sprites(&mut idle_sprites, 1.0);
        assert!(
            !idle_sprites.iter().any(|s| s.kind == SpriteKind::PadLotus),
            "idle pond should keep lily pads as calm dew pads"
        );

        // Active pond: NW & SE anchor pads bloom into PadLotus
        pond.set_metrics(PondMetrics {
            connected: true,
            working_count: 1,
            ready_count: 1,
            dirty_files: 2,
            ..PondMetrics::default()
        });
        let mut active_sprites = Vec::new();
        pond.paint_sprites(&mut active_sprites, 1.0);
        let lotus_count = active_sprites
            .iter()
            .filter(|s| s.kind == SpriteKind::PadLotus)
            .count();
        assert!(lotus_count >= 2);

        // Tapping Sha Wujing & White Dragon Horse at their sprite coordinates returns their CompanionKind
        let wujing = active_sprites
            .iter()
            .find(|s| s.kind == SpriteKind::Wujing)
            .expect("wujing sprite present");
        assert_eq!(pond.tap(wujing.col, wujing.row), Some(CompanionKind::Wujing));

        let horse = active_sprites
            .iter()
            .find(|s| s.kind == SpriteKind::Horse)
            .expect("horse sprite present");
        assert_eq!(pond.tap(horse.col, horse.row), Some(CompanionKind::Horse));

        // Rain shower spawns falling streaks and reacts on impact with expanding ASCII ripples
        pond.set_weather(WeatherMode::Shower);
        let mut grid = AsciiGrid::new(120, 42, palette.bg);
        let mut hits = Vec::new();
        let mut labels = Vec::new();
        let mut saw_rain_or_ripple = false;
        for f in 0..90 {
            let t = 1.0 + f as f32 / 60.0;
            pond.step(1.0 / 60.0, t, 120, 42);
            pond.paint(&mut grid, &mut hits, &mut labels, t);
            for r in 0..grid.rows {
                if grid
                    .row_slice(r)
                    .iter()
                    .any(|c| matches!(c.ch, '╱' | '/' | 'o' | '°'))
                {
                    saw_rain_or_ripple = true;
                }
            }
        }
        assert!(saw_rain_or_ripple, "rain shower should paint falling streaks and reactive ASCII ripples");
    }

    #[test]
    fn deck_scene_renders_cards_and_hits() {
        let palette = ScenePalette::gruvbox_dark();
        let mut deck = DeckScene::new(palette);
        let agents = sample_agents(8);
        deck.sync(&agents, 120, 24);
        deck.drop_prompt("t1", "status");

        let mut grid = AsciiGrid::new(120, 24, palette.bg);
        let mut hits = Vec::new();
        let mut labels = Vec::new();
        deck.step(1.0 / 60.0, 1.5, 120, 24);
        deck.paint(&mut grid, &mut hits, &mut labels, 1.5);
        assert_eq!(hits.len(), 8);
    }
}
