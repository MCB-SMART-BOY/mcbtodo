//! A single event loop hosts multiple independent views over one client service.
use anyhow::Result;
use gpui_kit::{
    App, AppContext as _, Context, Render, Window, WindowBounds, WindowOptions, open_window, px,
    size,
};
use std::{cell::Cell, rc::Rc};

pub(crate) fn open<V: Render>(
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    failed: impl FnOnce(anyhow::Error, &mut App) + 'static,
) {
    let bounds = WindowBounds::centered(None, size(px(1200.), px(780.)), cx);
    let opening = open_window(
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
    );
    // Keep the pending window alive even if the originating view closes.
    cx.spawn(async move |cx| {
        if let Err(error) = opening.await {
            cx.update(|cx| failed(error, cx));
        }
    })
    .detach();
}

pub(crate) fn launch<V: Render>(
    bind: fn(&mut App),
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> Result<()> {
    let failure = Rc::new(Cell::new(None));
    let first_window = failure.clone();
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
            open(cx, build, move |error, cx| {
                first_window.set(Some(error.context("failed to open the mcbtodo window")));
                cx.quit();
            });
        });
    failure.take().map_or(Ok(()), Err)
}
