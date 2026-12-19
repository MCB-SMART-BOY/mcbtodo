//! Window-local camera shared by both graph projections. Positions are measured
//! relative to the viewport centre. Zooming does not reflow or re-query the DAG.
use super::*;
use gpui_kit::{AppContext as _, DragMoveEvent, Pixels, Point, ScrollEvent, point};
use std::cell::Cell;

type Vector = Point<Pixels>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::desk) struct Camera {
    pub(in crate::desk) scale: f32,
    pub(in crate::desk) pan: Vector,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            scale: 1.,
            pan: Vector::default(),
        }
    }
}

impl Camera {
    fn zoom(&mut self, scale: f32, anchor: Vector) {
        let next = scale.clamp(0.05, 2.5);
        self.pan = anchor + (self.pan - anchor) * (next / self.scale);
        self.scale = next;
    }

    // Keep part of the content reachable, even after a very large drag.
    fn bounded(&self, extent: Vector) -> Vector {
        let half = extent * (self.scale * 0.5);
        point(
            self.pan.x.clamp(-half.x, half.x),
            self.pan.y.clamp(-half.y, half.y),
        )
    }
}

struct Pan(Cell<Vector>);
struct Hand;
impl Render for Hand {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.)).cursor_grabbing()
    }
}

#[derive(Clone, Copy)]
pub(in crate::desk::ui) struct Frame {
    canvas: bool,
    extent: Vector,
    focus: Vector,
    camera: Camera,
}

impl Frame {
    pub(in crate::desk::ui) fn new(
        app: &Workbench,
        layout: &Layout,
        selected: Id,
        canvas: bool,
    ) -> Self {
        let extent = point(px(layout.width), px(layout.height));
        let focus = layout
            .nodes
            .iter()
            .find(|n| app.shown.view.rows[n.index].item.id == selected)
            .map(|n| point(px(n.x + layout.card / 2.), px(n.y + HEIGHT / 2.)) - extent * 0.5)
            .unwrap_or_default();
        let mut camera = app.nav.canvas.cameras[canvas as usize];
        camera.pan = camera.bounded(extent);
        Self {
            canvas,
            extent,
            focus,
            camera,
        }
    }

    pub(in crate::desk::ui) fn scale(self) -> f32 {
        self.camera.scale
    }

    fn update(
        self,
        app: &mut Workbench,
        cx: &mut Context<Workbench>,
        edit: impl FnOnce(&mut Camera),
    ) {
        let camera = &mut app.nav.canvas.cameras[self.canvas as usize];
        camera.pan = camera.bounded(self.extent);
        edit(camera);
        camera.pan = camera.bounded(self.extent);
        cx.notify();
    }

    pub(in crate::desk::ui) fn controls(self, cx: &mut Context<Workbench>) -> Div {
        let zoom = self.camera.scale;
        let unit = |id, label: &str, tip: &'static str| {
            control(id)
                .h(px(29.))
                .px_2()
                .text_size(px(13.))
                .child(label.to_owned())
                .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(w, cx))
        };
        let zero = Vector::default();
        row()
            .gap_0()
            .flex_none()
            .child(
                row()
                    .gap_0()
                    .bg(rgb(colors().card))
                    .rounded_lg()
                    .child(
                        unit("view-minus", "−", "缩小 · Ctrl + 滚轮")
                            .text_size(px(18.))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                self.update(app, cx, |c| c.zoom(zoom / 1.2, zero))
                            })),
                    )
                    .child(
                        unit("view-actual", &format!("{:.0}%", zoom * 100.), "原始大小")
                            .w(px(56.))
                            .px_0()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                self.update(app, cx, |c| *c = Camera::default())
                            })),
                    )
                    .child(
                        unit("view-plus", "＋", "放大 · Ctrl + 滚轮")
                            .text_size(px(16.))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                self.update(app, cx, |c| c.zoom(zoom * 1.2, zero))
                            })),
                    ),
            )
            .child(
                unit("view-fit", "适配", "显示当前图中的全部工作").on_click(cx.listener(
                    move |app, _, _, cx| {
                        let size = app.nav.graph_viewport.bounds().size;
                        let s = (f32::from(size.width) / (f32::from(self.extent.x) + 24.))
                            .min(f32::from(size.height) / (f32::from(self.extent.y) + 72.));
                        self.update(app, cx, |c| {
                            c.zoom(s.min(1.), zero);
                            c.pan = zero;
                        })
                    },
                )),
            )
            .child(
                unit("view-focus", "定位", "将选中工作移到视图中心").on_click(cx.listener(
                    move |app, _, _, cx| {
                        self.update(app, cx, |c| {
                            c.scale = c.scale.max(1.);
                            c.pan = self.focus * -c.scale;
                        })
                    },
                )),
            )
    }

    fn step(self, app: &mut Workbench, cx: &mut Context<Workbench>, at: Vector, factor: f32) {
        let anchor = at - app.nav.graph_viewport.bounds().center();
        self.update(app, cx, |cam| cam.zoom(cam.scale * factor, anchor));
        cx.stop_propagation();
    }

    pub(in crate::desk::ui) fn viewport(
        self,
        app: &Workbench,
        plane: Div,
        cx: &mut Context<Workbench>,
    ) -> Stateful<Div> {
        let offset = self.camera.pan - self.extent * (self.scale() * 0.5);
        div()
            .id(if self.canvas {
                "canvas-view"
            } else {
                "graph-view"
            })
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .track_scroll(&app.nav.graph_viewport)
            .cursor_grab()
            .on_drag(Pan(Cell::default()), |p, _, w, cx| {
                p.0.set(w.mouse_position());
                cx.new(|_| Hand)
            })
            .on_drag_move(cx.listener(move |app, e: &DragMoveEvent<Pan>, _, cx| {
                let delta = e.event.position - e.drag(cx).0.replace(e.event.position);
                self.update(app, cx, |c| c.pan += delta);
            }))
            .on_scroll(cx.listener(move |app, e: &ScrollEvent, _, cx| {
                let delta = e.delta.pixel_delta(px(32.));
                if e.modifiers.control {
                    let factor = (f32::from(delta.y) / 530.).clamp(-0.22, 0.22).exp();
                    self.step(app, cx, e.position, factor);
                } else {
                    self.update(app, cx, |c| c.pan += delta);
                    cx.stop_propagation();
                }
            }))
            .on_pinch(cx.listener(move |app, e: &gpui_kit::PinchEvent, _, cx| {
                self.step(app, cx, e.position, 1. + e.delta)
            }))
            .child(
                gpui_kit::canvas(
                    |_, _, _| {},
                    |bounds, _, w, _| {
                        let mut dots = gpui_kit::PathBuilder::stroke(px(1.5));
                        for i in (10..f32::from(bounds.size.width) as usize).step_by(22) {
                            for j in (10..f32::from(bounds.size.height) as usize).step_by(22) {
                                let pos = bounds.origin + point(px(i as f32), px(j as f32));
                                dots.move_to(pos);
                                dots.line_to(pos + point(px(1.5), px(0.)));
                            }
                        }
                        if let Ok(path) = dots.build() {
                            w.paint_path(path, rgb(colors().rule));
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top(gpui_kit::relative(0.5))
                    .left(gpui_kit::relative(0.5))
                    .child(plane.absolute().left(offset.x).top(offset.y)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zoom_keeps_the_work_under_the_pointer_and_limits_extreme_gestures() {
        let mut camera = Camera {
            scale: 1.,
            pan: point(px(5.), px(-10.)),
        };
        let pointer = point(px(75.), px(20.));
        let world = pointer - camera.pan;
        for s in [2., 0.5, 10., 0., 1.] {
            camera.zoom(s, pointer);
            assert!((camera.pan + world * camera.scale - pointer).magnitude() < 0.01);
            assert!((0.05..=2.5).contains(&camera.scale));
        }
        camera.pan = point(px(-800.), px(100.));
        assert_eq!(
            camera.bounded(point(px(200.), px(400.))),
            point(px(-100.), px(100.))
        );
    }
}
