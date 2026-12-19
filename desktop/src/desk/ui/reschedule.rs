//! Local date picker. Only the service can decide which reservations collide.
use super::*;
use chrome::{control, minutes};
use chrono::{NaiveDate, TimeDelta};
use mcbtodo_client::desk::shift_block;

fn day_label(d: NaiveDate) -> String {
    format!(
        "{d}  周{}",
        WEEK[d.weekday().num_days_from_monday() as usize]
    )
}

impl Workbench {
    fn timed_selection(&self) -> impl Iterator<Item = (&str, TimeBlock)> {
        self.nav.marked.iter().filter_map(|id| {
            let row = self
                .shown
                .view
                .rows
                .iter()
                .find(|r| r.item.id == *id && r.item.status.is_active())?;
            Some((row.item.title.as_str(), row.item.block?))
        })
    }
    pub(super) fn marked_start(&self) -> Option<NaiveDate> {
        let mut times = self.timed_selection();
        let first = times.next()?.1;
        (1 + times.count() == self.nav.marked.len())
            .then(|| first.start.with_timezone(&self.shown.zone).date_naive())
    }
    fn offset_day(&mut self, step: i64, cx: &mut Context<Self>) {
        if let Some((_, to)) = &mut self.nav.shift
            && let Some(date) = to.checked_add_signed(TimeDelta::days(step))
        {
            *to = date;
            cx.notify();
        }
    }
    fn date_arrow(&self, n: i64, cx: &mut Context<Self>) -> Stateful<Div> {
        control(format!("offset-{n}"))
            .px_1()
            .child(icon(
                if n < 0 { Icon::Left } else { Icon::Right },
                colors().sky,
            ))
            .on_click(cx.listener(move |app, _, _, cx| app.offset_day(n, cx)))
    }
    fn draft_shift(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((from, to)) = self.nav.shift else {
            return;
        };
        let delta = (to - from).num_days();
        if delta == 0
            || self
                .timed_selection()
                .any(|(_, block)| shift_block(block, delta, self.shown.zone).is_none())
        {
            return;
        }
        self.nav.shift = None;
        self.submit(
            "整体改期".into(),
            Source::Shift(self.nav.marked.clone(), delta),
            w,
            cx,
        );
    }
    pub(super) fn shift_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        match key {
            "left" | "h" => self.offset_day(-1, cx),
            "right" | "l" => self.offset_day(1, cx),
            "enter" => self.draft_shift(w, cx),
            _ => {}
        }
    }
    pub(super) fn date_picker(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let narrow = width < 590.;
        let n = self.nav.marked.len();
        let total = self
            .timed_selection()
            .map(|(_, b)| (b.end - b.start).num_minutes())
            .sum();
        let delta = (to - from).num_days();
        let close = |app: &mut Workbench,
                     _: &gpui_kit::ClickEvent,
                     _: &mut Window,
                     cx: &mut Context<Self>| {
            app.nav.shift = None;
            cx.notify();
        };
        let head = row()
            .flex_none()
            .child(icon(Icon::Calendar, colors().blue))
            .child(title("改期预览"))
            .child(caption(format!("{n} 项  ·  {}", minutes(total))))
            .child(div().flex_1())
            .child(
                control("dismiss-dates")
                    .child(icon(Icon::Close, colors().muted))
                    .on_click(cx.listener(close)),
            );
        let mut range = row()
            .flex_none()
            .justify_center()
            .bg(rgb(colors().bg))
            .rounded_md()
            .px_2()
            .py_2();
        if !narrow {
            range = range
                .child(mono(day_label(from)).text_size(px(15.)))
                .child(div().flex_1())
                .child(icon(Icon::Right, colors().muted))
                .child(div().flex_1());
        }
        range = range
            .child(self.date_arrow(-1, cx))
            .child(
                mono(day_label(to))
                    .text_size(px(15.))
                    .text_color(rgb(colors().blue)),
            )
            .child(self.date_arrow(1, cx));
        let mut dates = row().flex_none().flex_wrap();
        for (offset, label) in [
            (1, "次日"),
            (2, "两天后"),
            (7 - from.weekday().num_days_from_monday() as i64, "下周一"),
            (7, "一周后"),
        ] {
            if label == "下周一" && matches!(offset, 1 | 2 | 7) {
                continue;
            }
            let Some(target) = from.checked_add_signed(TimeDelta::days(offset)) else {
                continue;
            };
            let mut b = control(label)
                .px_2()
                .text_size(px(13.))
                .border_1()
                .border_color(rgb(colors().border))
                .child(label)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.nav.shift = Some((from, target));
                    cx.notify()
                }));
            if to == target {
                b = b.bg(rgb(colors().select)).text_color(rgb(colors().sky));
            }
            dates = dates.child(b);
        }
        let mut list = column().id("shift-lines").overflow_y_scroll().flex_1();
        let mut valid = true;
        for (i, (name, old)) in self.timed_selection().enumerate() {
            let moved = shift_block(old, delta, self.shown.zone);
            valid &= moved.is_some();
            let mut line = row()
                .flex_none()
                .gap_3()
                .h(px(46.))
                .border_b_1()
                .border_color(rgb(colors().border))
                .child(mono((i + 1).to_string()).text_color(rgb(colors().muted)));
            if let Some(block) = moved {
                let at = block.start.with_timezone(&self.shown.zone);
                if !narrow || at.date_naive() != to {
                    line = line
                        .child(mono(at.format("%m/%d").to_string()).text_color(rgb(colors().sky)));
                }
                line = line.child(mono(agenda::time_label(&self.shown, block)));
            } else {
                line = line.child(caption("时间无效").text_color(rgb(colors().red)));
            }
            line = line.child(div().flex_1().truncate().child(name.to_owned()));
            if !narrow {
                line = line.child(
                    mono(minutes((old.end - old.start).num_minutes()))
                        .text_color(rgb(colors().muted)),
                );
            }
            list = list.child(line);
        }
        let hint = if !valid {
            "目标时间不存在或有歧义。请换一天。"
        } else if delta == 0 {
            "请选择其他日期。"
        } else if narrow {
            "保存草稿后核对冲突，尚不改动日程。"
        } else {
            "按首项日期整体移动。保留原时刻、时长及截止日，保存草稿后核对冲突。"
        };
        let mut foot = row().flex_none().justify_end().child(
            control("keep-dates")
                .child("取消")
                .on_click(cx.listener(close)),
        );
        if valid && delta != 0 {
            foot = foot.child(
                control("draft-dates")
                    .bg(rgb(colors().blue))
                    .text_color(rgb(colors().bg))
                    .child("保存草稿  Enter")
                    .on_click(cx.listener(|app, _, w, cx| app.draft_shift(w, cx))),
            );
        }
        let card = dialog(width)
            .h(px((height - 24.).min(312. + n as f32 * 46.)))
            .gap_3()
            .p(px(if narrow { 12. } else { 22. }))
            .child(head)
            .child(range)
            .child(dates)
            .child(list)
            .child(caption(hint).flex_none())
            .child(foot);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui_kit::rgba(colors().scrim))
            .flex()
            .items_center()
            .justify_center()
            .child(card)
    }
}
