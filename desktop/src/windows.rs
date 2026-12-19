//! A single event loop hosts multiple independent views over one client service.
use anyhow::Result;
use gpui_kit::{
    App, AppContext as _, Context, Render, Window, WindowBounds, WindowOptions, open_window, px,
    size,
};

pub(crate) fn open<V: Render>(
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> Result<()> {
    let bounds = WindowBounds::centered(None, size(px(1200.), px(780.)), cx);
    open_window(
        WindowOptions {
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(480.), px(380.))),
            ..Default::default()
        },
        cx,
        move |window, cx| {
            crate::appearance::observe(window, cx);
            cx.new(|cx| build(window, cx))
        },
    )?;
    Ok(())
}

pub(crate) fn launch<V: Render>(
    bind: fn(&mut App),
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> Result<()> {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            bind(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            open(cx, build).expect("failed to open the mcbtodo window");
        });
    Ok(())
}
