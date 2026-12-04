#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod diff_panel;
mod palette;
mod text_input;
mod theme;
mod workspace;

use gpui::{App, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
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
        let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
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
