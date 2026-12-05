#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod diff_panel;
mod palette;
mod text_input;
mod theme;
mod workspace;

use gpui::{
    App, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};
use herdr_client::spawn_workspace_store;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;
use workspace::ShoalWorkspace;

fn main() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .try_init();

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(4)
            .build()
            .expect("failed to build Tokio runtime"),
    );

    let store = spawn_workspace_store(rt.handle());
    let rt_handle = rt.handle().clone();

    Application::new().run(move |cx: &mut App| {
        // Orientation-aware initial window bounds: adapts cleanly to portrait & landscape displays!
        let (win_w, win_h) = if let Some(disp) = cx.primary_display() {
            let b = disp.bounds();
            let dw = f32::from(b.size.width);
            let dh = f32::from(b.size.height);
            if dh > dw * 1.05 {
                // Portrait Hanging Scroll monitor
                ((dw * 0.88).clamp(520.0, 980.0), (dh * 0.88).clamp(840.0, 1850.0))
            } else {
                // Landscape desktop display
                ((dw * 0.82).min(1440.0).max(960.0), (dh * 0.82).min(900.0).max(660.0))
            }
        } else {
            (1440.0, 900.0)
        };

        let bounds = Bounds::centered(None, size(px(win_w), px(win_h)), cx);
        let store_for_win = store.clone();
        let rt_for_win = rt_handle.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Shoal".into()),
                    ..Default::default()
                }),
                focus: true,
                show: true,
                ..Default::default()
            },
            move |_window, cx| cx.new(|cx| ShoalWorkspace::new(rt_for_win, store_for_win, cx)),
        )
        .expect("failed to open Shoal window");
        cx.activate(true);
    });

    // Keep Tokio runtime alive for the lifetime of the GPUI loop
    drop(rt);
}
