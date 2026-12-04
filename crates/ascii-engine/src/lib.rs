//! Pure-Rust 60fps ASCII cell-grid engine and custom GPUI canvas renderer.

pub mod canvas;
pub mod grid;
pub mod scene;
pub mod scenes;

pub use canvas::{AgentClicked, AsciiStageView};
pub use grid::{AsciiGrid, Cell, ColorRgb, HitTarget};
pub use scene::{AsciiScene, FloatingLabel, SceneAgent, SceneKind, ScenePalette, micro_sprite};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes::{deck::DeckScene, koi::KoiScene, reef::ReefScene};
    use herdr_client::AgentState;

    fn sample_agents(count: usize) -> Vec<SceneAgent> {
        let states = [
            AgentState::Blocked,
            AgentState::Working,
            AgentState::DoneUnread,
            AgentState::Idle,
        ];
        (0..count)
            .map(|i| SceneAgent {
                address: format!("t{i}"),
                label: format!("Agent {i}"),
                project: format!("Proj {}", i % 3),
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
    fn koi_pond_simulates_calmly_in_light_and_dark() {
        for palette in [ScenePalette::gruvbox_dark(), ScenePalette::gruvbox_light()] {
            let mut pond = KoiScene::new(palette);
            let agents = sample_agents(8);
            pond.sync(&agents, 120, 36);
            pond.tap(40.0, 14.0);
            pond.drop_prompt("t0", "check build");

            let mut grid = AsciiGrid::new(120, 36, palette.bg);
            let mut hits = Vec::new();
            let mut labels = Vec::new();
            for f in 0..60 {
                pond.step(1.0 / 60.0, f as f32 / 60.0, 120, 36);
                pond.paint(&mut grid, &mut hits, &mut labels, f as f32 / 60.0);
            }
            assert!(hits.len() >= 7);
            assert!(!labels.is_empty());
        }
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
