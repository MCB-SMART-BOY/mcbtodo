//! A single event loop hosts multiple independent views over one client service.
use anyhow::Result;
use gpui_kit::{
    App, AppContext as _, Context, Render, Window, WindowBounds, WindowOptions, open_window, px,
    size,
};
use std::{cell::Cell, rc::Rc};

// GPUI may close the source window before a newly requested one is ready.
// Keep this count on the event loop only. SDK service handles stay on Desk.
#[derive(Default)]
struct Opening(usize);
impl gpui_kit::Global for Opening {}

impl Opening {
    fn finished(&self, visible: usize) -> bool {
        visible == 0 && self.0 == 0
    }
}

fn quit_if_idle(cx: &mut App) {
    if cx.global::<Opening>().finished(cx.windows().len()) {
        cx.quit();
    }
}

pub(crate) fn open<V: Render>(
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    failed: impl FnOnce(anyhow::Error, &mut App) + 'static,
) {
    let bounds = WindowBounds::centered(None, size(px(1200.), px(780.)), cx);
    cx.default_global::<Opening>().0 += 1;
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
        let result = opening.await;
        cx.update(|cx| {
            cx.global_mut::<Opening>().0 -= 1;
            if let Err(error) = result {
                failed(error, cx);
            }
            quit_if_idle(cx);
        });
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
            cx.on_window_closed(|cx, _| quit_if_idle(cx)).detach();
            open(cx, build, move |error, _| {
                first_window.set(Some(error.context("failed to open the mcbtodo window")));
            });
        });
    failure.take().map_or(Ok(()), Err)
}

#[test]
fn exit_only_after_last_window_and_outstanding_openings_finish() {
    assert!(!Opening(1).finished(0));
    assert!(!Opening(0).finished(1));
    assert!(Opening(0).finished(0));
}
