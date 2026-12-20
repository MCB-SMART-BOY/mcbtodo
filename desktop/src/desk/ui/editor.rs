//! Inline editor shared by the day, calendar, and plan inspector.
//! Picker buttons only change the draft. Save still passes through save_form.
use super::*;
use chrome::control;
use chrono::{NaiveDate, TimeDelta, Timelike, Utc};
use mcbtodo_client::model::{
    edit::parse_start,
    time::{DateSpan, date_window},
};

#[derive(Clone, Copy)]
enum Choice {
    Date(NaiveDate),
    Hour(u32),
    Minutes(i64),
    Slot(TimeBlock),
}

fn clock_on(day: NaiveDate, time: &str) -> String {
    if time.contains(['T', ' ']) {
        time.into()
    } else {
        format!("{day} {time}")
    }
}

fn adjusted(
    day: NaiveDate,
    a: &str,
    b: &str,
    choice: Choice,
    zone: chrono_tz::Tz,
) -> Option<TimeBlock> {
    if let Choice::Slot(block) = choice {
        return Some(block);
    }
    let a = clock_on(day, a);
    if let Choice::Minutes(n) = choice {
        let start = parse_start(&a, zone).ok()?.to_utc();
        return Some(TimeBlock {
            start,
            end: start.checked_add_signed(TimeDelta::minutes(n))?,
        });
    }
    let span = parse_block(&a, b, zone).ok()?;
    let old = TimeBlock {
        start: span.start_utc(),
        end: span.end_utc(),
    };
    let local = old.start.with_timezone(&zone);
    let date = match choice {
        Choice::Date(d) if d == local.date_naive() => return Some(old),
        Choice::Date(d) => d.and_time(local.time()),
        Choice::Hour(h) => local.date_naive().and_hms_opt(h, 0, 0)?,
        Choice::Minutes(_) | Choice::Slot(_) => unreachable!(),
    };
    place_block(date, Some(old), zone)
}

// This hint only sees the current Scope. The service checks the entire
// workspace on save, including reservations invisible to the current User.
fn alternatives(
    draft: TimeBlock,
    zone: chrono_tz::Tz,
    busy: impl Iterator<Item = TimeBlock>,
) -> Option<Vec<TimeBlock>> {
    let day = draft.start.with_timezone(&zone).date_naive();
    let (_, until) = date_window(DateSpan::new(day, day).ok()?, zone)?;
    let duration = draft.end - draft.start;
    if duration <= TimeDelta::zero() {
        return None;
    }
    let mut blocks: Vec<_> = busy
        .filter(|b| b.start < until && b.end > draft.start)
        .collect();
    if !blocks.iter().any(|b| b.start < draft.end) {
        return None;
    }
    blocks.sort_unstable_by_key(|b| b.start);
    let mut start = draft.start;
    let mut slots = Vec::new();
    // Each gap may fit several complete, disjoint appointments. A sentinel
    // at the next local day boundary also covers the last gap on DST days.
    for block in blocks.into_iter().chain([TimeBlock {
        start: until,
        end: until,
    }]) {
        while slots.len() < 3 && block.start - start >= duration {
            let end = start + duration;
            slots.push(TimeBlock { start, end });
            start = end;
        }
        start = start.max(block.end);
        if slots.len() == 3 || start >= until {
            break;
        }
    }
    Some(slots)
}

impl Workbench {
    fn time_options(&self, form: &Form, cx: &mut Context<Self>) -> Option<Div> {
        if !form.kind.schedule() || form.context != DraftContext::new(&self.shown) {
            return None;
        }
        let work = match form.kind {
            FormKind::Schedule => form.context.focus?,
            FormKind::SetSchedule(0) => {
                let [line] = self.shown.plan.as_ref()?.rows.as_slice() else {
                    return None;
                };
                line.id
            }
            _ => return None,
        };
        let span = parse_block(
            &clock_on(form.day, self.field.read(cx).value().trim()),
            self.end.read(cx).value().trim(),
            self.shown.zone,
        )
        .ok()?;
        let draft = TimeBlock {
            start: span.start_utc(),
            end: span.end_utc(),
        };
        let busy = self
            .shown
            .view
            .rows
            .iter()
            .filter(|r| r.item.id != work)
            .filter_map(|r| r.item.block);
        let slots = alternatives(draft, self.shown.zone, busy)?;
        let mut options = column()
            .flex_none()
            .gap_1()
            .child(caption("与当前范围的安排重叠").text_color(rgb(colors().amber)));
        if slots.is_empty() {
            return Some(options.child(caption("当天稍后没有足够的空档，可以换一天。")));
        }
        options = options.child(caption("以下时段保留原时长，保存时再次核对。"));
        for slot in slots {
            let label = agenda::time_label(&self.shown, slot);
            options =
                options.child(
                    row()
                        .id(format!("slot-{}", slot.start.timestamp()))
                        .h(px(34.))
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(colors().hover)))
                        .child(div().flex_1().child(label))
                        .child(caption("改到这里").text_color(rgb(colors().blue)))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            app.choose_time(Choice::Slot(slot), w, cx)
                        })),
                );
        }
        Some(options)
    }

    fn choose_time(&mut self, choice: Choice, w: &mut Window, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let Some(form) = &mut self.form else { return };
        self.error = None;
        if form.kind.due()
            && let Choice::Date(day) = choice
        {
            self.field
                .update(cx, |s, cx| s.set_value(day.to_string(), w, cx));
        } else if form.kind.schedule() {
            let Some(block) = adjusted(
                form.day,
                self.field.read(cx).value().trim(),
                self.end.read(cx).value().trim(),
                choice,
                self.shown.zone,
            ) else {
                self.error = Some(
                    "请检查开始和结束时间。遇到夏令时切换，请换一个时间或指定时区偏移。".into(),
                );
                cx.notify();
                return;
            };
            let FormValue::Time(start, end) = FormValue::schedule(&self.shown, Some(block)) else {
                unreachable!()
            };
            form.day = block.start.with_timezone(&self.shown.zone).date_naive();
            self.field.update(cx, |s, cx| s.set_value(start, w, cx));
            self.end.update(cx, |s, cx| s.set_value(end, w, cx));
        }
        // A pointer click can take focus off both inputs. Keep Enter bound to
        // this form even when the last edit came from a date or time choice.
        self.field.update(cx, |s, cx| s.focus(w, cx));
        cx.notify();
    }

    fn date_choices(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let text = self.field.read(cx).value();
        let zone = self.shown.zone;
        let day = if form.kind.schedule() {
            parse_start(&clock_on(form.day, text.trim()), zone)
                .ok()
                .map(|t| t.date_naive())
        } else {
            text.trim().parse().ok()
        }
        .unwrap_or(form.day);
        let today = Utc::now().with_timezone(&zone).date_naive();
        let arrow = |offset: i64, kind, cx: &mut Context<Self>| {
            control(format!("move-date-{offset}"))
                .child(icon(kind, colors().sky))
                .on_click(cx.listener(move |app, _, w, cx| {
                    if let Some(d) = day.checked_add_signed(TimeDelta::days(offset)) {
                        app.choose_time(Choice::Date(d), w, cx);
                    }
                }))
        };
        let mut shortcuts = row().gap_1();
        for (days, label) in [(0, "今天"), (1, "明天"), (7, "一周后")] {
            let Some(d) = today.checked_add_signed(TimeDelta::days(days)) else {
                continue;
            };
            let mut pick = control(label)
                .text_size(px(13.))
                .flex_1()
                .child(label)
                .on_click(
                    cx.listener(move |app, _, w, cx| app.choose_time(Choice::Date(d), w, cx)),
                );
            if d == day {
                pick = pick.bg(rgb(colors().select)).text_color(rgb(colors().sky));
            }
            shortcuts = shortcuts.child(pick);
        }
        column()
            .gap_1()
            .child(
                row()
                    .gap_0()
                    .child(arrow(-1, Icon::Left, cx))
                    .child(div().flex_1().text_center().child(format!(
                        "{}  周{}",
                        day.format("%Y/%m/%d"),
                        WEEK[day.weekday().num_days_from_monday() as usize]
                    )))
                    .child(arrow(1, Icon::Right, cx)),
            )
            .child(shortcuts)
    }

    fn clock_choices(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let zone = self.shown.zone;
        let span = parse_block(
            &clock_on(form.day, self.field.read(cx).value().trim()),
            self.end.read(cx).value().trim(),
            zone,
        )
        .ok();
        let mut start = row().gap_1();
        let mut length = row().gap_1();

        let pick = |label: String, choice, selected: bool, cx: &mut Context<Self>| {
            let mut b = control(label.clone())
                .flex_1()
                .px_0()
                .text_size(px(13.))
                .child(label)
                .on_click(cx.listener(move |app, _, w, cx| app.choose_time(choice, w, cx)));
            if selected {
                b = b.bg(rgb(colors().select)).text_color(rgb(colors().sky));
            }
            b
        };
        for hour in [9, 10, 14, 16] {
            let time = format!("{hour:02}:00");
            start = start.child(pick(
                time,
                Choice::Hour(hour),
                span.as_ref()
                    .is_some_and(|s| s.start().hour() == hour && s.start().minute() == 0),
                cx,
            ));
        }
        for n in [15, 30, 60, 90] {
            length = length.child(pick(
                format!("{n} 分"),
                Choice::Minutes(n),
                span.as_ref()
                    .is_some_and(|s| s.end_utc() - s.start_utc() == TimeDelta::minutes(n)),
                cx,
            ));
        }
        column()
            .gap_1()
            .child(caption("常用时间"))
            .child(start)
            .child(caption("时长").mt_1())
            .child(length)
    }

    pub(super) fn edit_form(&self, form: &Form, width: f32, cx: &mut Context<Self>) -> Div {
        let add = form.kind == FormKind::Add;
        let quick = form.kind.schedule() || form.kind.due();
        let entry = |state: &Entity<InputState>, label: String, i| {
            div().flex_1().min_w_0().child(
                Input::new(state)
                    .aria_label(label)
                    .tab_index(i)
                    .disabled(self.sending)
                    .w_full()
                    .h(px(38.))
                    .bg(rgb(colors().bg)),
            )
        };
        let mut panel = column().flex_none().gap_3();
        let wide = width >= 520.;
        if !quick && !add && form.kind != FormKind::Rename {
            panel = panel.p_3().bg(rgb(colors().card)).rounded_lg();
        }
        let mut heading = row().child(
            title(if add {
                "工作名称".into()
            } else {
                form.caption.clone()
            })
            .text_size(px(15.)),
        );
        if form.kind.schedule() {
            heading = heading.child(caption(self.shown.zone.to_string()).truncate());
        }
        panel = panel.child(heading);
        if quick {
            panel = panel.child(self.date_choices(form, cx));
        }
        if form.kind == FormKind::Slots {
            panel = panel.child(caption("给第一项安排时间，其余工作按选择顺序等长排列。"));
        }
        let inputs = if form.kind.schedule() && !wide {
            column()
                .gap_1()
                .flex_none()
                .child(
                    row()
                        .child(caption("开始"))
                        .child(entry(&self.field, "开始".into(), 0)),
                )
                .child(
                    row()
                        .child(caption("结束"))
                        .child(entry(&self.end, "结束".into(), 1)),
                )
        } else if form.kind.schedule() {
            row()
                .child(caption("开始"))
                .child(entry(&self.field, "开始".into(), 0))
                .child(caption("结束"))
                .child(entry(&self.end, "结束".into(), 1))
        } else {
            row().child(entry(&self.field, form.caption.clone(), 0))
        };
        let alternatives = self.time_options(form, cx);
        let buttons = row()
            .child(
                button("cancel-edit", "取消")
                    .on_click(cx.listener(|app, _, w, cx| app.cancel_form(w, cx))),
            )
            .child(primary(
                button(
                    "save-edit",
                    if add {
                        "创建"
                    } else if form.kind.plan_row().is_some() {
                        "保存草案"
                    } else if form.kind == FormKind::Slots || alternatives.is_some() {
                        "预览"
                    } else {
                        "保存"
                    },
                )
                .on_click(cx.listener(|app, _, w, cx| app.save_form(w, cx))),
            ));
        if wide && !quick {
            return panel.child(inputs.child(buttons));
        }
        panel = panel.child(inputs);
        if quick && form.kind.schedule() {
            panel = panel.child(self.clock_choices(form, cx));
        }
        panel
            .child(row().justify_end().child(buttons))
            .children(alternatives)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slots_respect_open_ends_merged_reservations_and_the_day_boundary() {
        let zone = chrono_tz::Asia::Shanghai;
        let day = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let midnight = day
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_local_timezone(zone)
            .unwrap()
            .to_utc();
        let at = |a, b| TimeBlock {
            start: midnight + TimeDelta::minutes(a),
            end: midnight + TimeDelta::minutes(b),
        };
        let draft = at(600, 660);
        assert_eq!(
            alternatives(draft, zone, [at(540, 600), at(660, 720)].into_iter()),
            None
        );
        let occupied = [at(735, 780), at(600, 630), at(590, 675), at(660, 690)];
        assert_eq!(
            alternatives(draft, zone, occupied.into_iter()).unwrap(),
            [at(780, 840), at(840, 900), at(900, 960)]
        );
        assert_eq!(
            alternatives(draft, zone, [at(0, 1380)].into_iter()).unwrap(),
            [at(1380, 1440)]
        );
        assert!(
            alternatives(draft, zone, [at(0, 1381)].into_iter())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn spring_forward_does_not_create_a_spare_hour_after_midnight() {
        let zone = chrono_tz::America::New_York;
        let day = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap();
        let requested = adjusted(day, "01:30", "", Choice::Minutes(60), zone).unwrap();
        let busy = adjusted(day, "01:00", "23:15", Choice::Date(day), zone).unwrap();
        assert!(
            alternatives(requested, zone, [busy].into_iter())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn presets_follow_the_edited_start_and_keep_elapsed_time_across_midnight() {
        let zone = chrono_tz::Asia::Shanghai;
        let day = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let extended = adjusted(day, "23:45", "", Choice::Minutes(30), zone).unwrap();
        assert_eq!(
            extended.end.with_timezone(&zone).naive_local(),
            day.succ_opt().unwrap().and_hms_opt(0, 15, 0).unwrap()
        );
        let moved = adjusted(
            day,
            "2027-01-02 23:45",
            "2027-01-03 00:15",
            Choice::Date(day),
            zone,
        )
        .unwrap();
        assert_eq!(extended, moved);
        assert!(adjusted(day, "bad", "10:00", Choice::Date(day), zone).is_none());
    }
    #[test]
    fn picker_never_guesses_a_nonexistent_or_repeated_hour() {
        let zone = chrono_tz::America::New_York;
        for (month, day, hour) in [(3, 8, "02:30"), (11, 1, "01:30")] {
            let target = NaiveDate::from_ymd_opt(2026, month, day).unwrap();
            assert!(
                adjusted(
                    target.pred_opt().unwrap(),
                    hour,
                    "03:30",
                    Choice::Date(target),
                    zone
                )
                .is_none()
            );
        }
    }
}
