//! GPUI desktop front end for the mcbtodo workspace.
//!
//! The GUI is a thin presentation adapter over [`mcbtodo_client`]: every
//! query and write travels the same daemon protocol as the TUI and CLI.

mod app;
mod desk;
mod setup;
pub use setup::run_setup;
mod palette;
mod widgets;

use anyhow::Result;
use chrono::NaiveDate;
use chrono_tz::Tz;
use gpui_kit::{App, AppContext as _, Context, Render, Window, WindowOptions, open_window};
use mcbtodo_client::desk::Desk;
use mcbtodo_platform::{TuiTheme, WorkspacePaths};

#[derive(Clone, Copy, Default)]
pub struct Opening {
    pub date: Option<NaiveDate>,
    pub chat: bool,
    pub review: bool,
    pub agenda: bool,
}

/// Opens the workspace window and runs the GPUI event loop until quit.
pub fn run(
    paths: WorkspacePaths,
    timezone: Tz,
    workspace_zone: Tz,
    theme: TuiTheme,
    opening: Opening,
) -> Result<()> {
    launch(app::bind_keys, move |window, cx| {
        app::WorkspaceApp::new(window, cx, paths, timezone, workspace_zone, theme, opening)
    })
}

/// Open a single-root daily workbench with the same session commands as the TUI.
pub fn run_desk(desk: Desk, opening: Opening) -> Result<()> {
    launch(desk::bind_keys, move |window, cx| {
        desk::Workbench::new(desk, opening, window, cx)
    })
}

fn launch<V: Render>(
    bind: fn(&mut App),
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> Result<()> {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
            bind(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let bounds = gpui_kit::WindowBounds::centered(
                None,
                gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(780.0)),
                cx,
            );
            open_window(
                WindowOptions {
                    window_bounds: Some(bounds),
                    ..Default::default()
                },
                cx,
                move |window, cx| cx.new(|cx| build(window, cx)),
            )
            .expect("failed to open the mcbtodo window");
        });
    Ok(())
}
