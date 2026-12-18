//! GPUI desktop front end for the mcbtodo workspace.
//!
//! The GUI is a thin presentation adapter over [`mcbtodo_client`]: every
//! query and write travels the same daemon protocol as the TUI and CLI.
//! It serves the default Vault through `mcbtodo-daemon`; external Vaults
//! stay on the foreground CLI/TUI paths.

mod app;
mod palette;

use anyhow::Result;
use chrono::NaiveDate;
use chrono_tz::Tz;
use gpui_kit::{AppContext as _, WindowOptions, open_window};
use mcbtodo_platform::{TuiTheme, WorkspacePaths};

#[derive(Clone, Copy)]
pub struct Opening {
    pub date: Option<NaiveDate>,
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
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
            app::bind_keys(cx);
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
                move |window, cx| {
                    cx.new(|cx| {
                        app::WorkspaceApp::new(
                            window,
                            cx,
                            paths.clone(),
                            timezone,
                            workspace_zone,
                            theme,
                            opening,
                        )
                    })
                },
            )
            .expect("failed to open the mcbtodo window");
        });
    Ok(())
}
