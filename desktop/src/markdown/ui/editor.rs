//! Desktop-specific controls. All mutation decisions, conflicts and unlocks
//! are reported by the workspace service.
use super::super::edit::{Editor, Notice};
use super::*;
use gpui_kit::component::input::Input;
use mcbtodo_client::model::time::DateTimeSpan;

fn span_label(when: DateTimeSpan, zone: Tz) -> String {
    let start = when.start().with_timezone(&zone);
    let end = when.end().with_timezone(&zone);
    if [start, end]
        .iter()
        .any(|t| t.timestamp_subsec_nanos() != 0 || t.timestamp().rem_euclid(60) != 0)
    {
        return format!("{} – {}", start.to_rfc3339(), end.to_rfc3339());
    }
    let fmt = if start.date_naive() == end.date_naive() {
        "%H:%M"
    } else {
        "%Y-%m-%d %H:%M"
    };
    use chrono::TimeZone;
    if start.offset().to_string() != end.offset().to_string()
        || [start, end].iter().any(|t| {
            zone.from_local_datetime(&t.naive_local())
                .single()
                .is_none()
        })
    {
        format!(
            "{} – {}",
            start.format("%Y-%m-%d %H:%M %:z"),
            end.format("%Y-%m-%d %H:%M %:z")
        )
    } else {
        format!("{} – {}", start.format("%Y-%m-%d %H:%M"), end.format(fmt))
    }
}

fn conflict_time(item: &CalendarItem, zone: Tz) -> String {
    match item.occurrence {
        Occurrence::Span(Span::DateTimeSpan(span)) => span_label(span, zone),
        Occurrence::Span(Span::DateSpan(span)) if span.start() == span.through() => {
            format!("{}  全天", span.start())
        }
        Occurrence::Span(Span::DateSpan(span)) => {
            format!("{} – {}  全天", span.start(), span.through())
        }
        Occurrence::Deadline(_) => time_text(item, zone),
    }
}

impl WorkspaceApp {
    pub(super) fn feedback(&self, notice: &Notice, cx: &mut Context<Self>) -> Div {
        let tint = if notice.warning {
            self.palette.warning
        } else {
            self.palette.success
        };
        let mut panel = column()
            .flex_none()
            .px_5()
            .py_2()
            .bg(tint.gpui_alpha(0.10))
            .child(
                row()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(tint.gpui())
                            .child(notice.text.clone()),
                    )
                    .child(
                        button("dismiss", "关闭", Dismiss).text_color(self.palette.muted.gpui()),
                    ),
            );
        if !notice.unlocked.is_empty() {
            let count = notice.unlocked.len();
            panel = panel.child(
                uniform_list(
                    "unlocked",
                    count,
                    cx.processor(|app, range: std::ops::Range<usize>, _, cx| {
                        let Some(notice) = &app.notice else {
                            return Vec::new();
                        };
                        range
                            .filter_map(|index| {
                                let item = notice.unlocked.get(index)?;
                                let id = item.id;
                                Some(
                                    row()
                                        .id(id.to_string())
                                        .h(px(31.))
                                        .cursor_pointer()
                                        .rounded_md()
                                        .px_2()
                                        .hover(|s| s.bg(rgb(colors().hover)))
                                        .child(app.muted(if index == 0 {
                                            "打开  U"
                                        } else {
                                            "打开"
                                        }))
                                        .child(div().flex_1().truncate().child(item.title.clone()))
                                        .child(app.muted(abbreviated(id)))
                                        .child(app.muted("›"))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            app.open_unlocked(id, cx)
                                        })),
                                )
                            })
                            .collect()
                    }),
                )
                .h(px((count.min(3) * 31) as f32))
                .flex_none(),
            );
        }
        panel
    }

    pub(super) fn edit_actions(&self, d: &DependencyDetails, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut actions = column().flex_none().gap_2();
        let closed = matches!(
            d.item.status,
            WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
        );
        let mut timing = row();
        if let Some(entry) = self.review_row()
            && let Some(span) = entry.previous
        {
            actions = actions.child(
                column()
                    .flex_none()
                    .gap_1()
                    .mb_1()
                    .child(self.muted(format!("昨日    {}", span_label(span, self.workspace_zone))))
                    .child(
                        button("carry", "移到所选日期…   M", MoveBlock)
                            .bg(p.accent.gpui_alpha(0.16))
                            .text_color(p.accent.gpui()),
                    ),
            );
        }
        if !closed {
            timing = timing.child(
                button("schedule", "安排时间  S", ScheduleBlock)
                    .flex_1()
                    .bg(p.accent.gpui())
                    .text_color(rgb(colors().bg)),
            );
        }
        actions = actions.child(
            timing.child(
                button("due", "截止日期  D", Due)
                    .flex_1()
                    .bg(rgb(colors().card)),
            ),
        );
        let mut links = row().child(
            button("follow-up", "＋ 后续  F", FollowUp)
                .flex_1()
                .bg(rgb(colors().card)),
        );
        if !closed {
            links = links.child(if d.item.blocked {
                button("prerequisite", "查看前置  gd", Prerequisite)
                    .flex_1()
                    .bg(p.warning.gpui_alpha(0.12))
                    .text_color(p.warning.gpui())
            } else {
                button("done", "✓ 完成  X", Done)
                    .flex_1()
                    .bg(p.success.gpui_alpha(0.16))
                    .text_color(p.success.gpui())
            });
        } else {
            links = links.child(
                button("reopen", "重开  O", Reopen)
                    .flex_1()
                    .bg(p.accent.gpui_alpha(0.14))
                    .text_color(p.accent.gpui()),
            );
        }
        actions = actions.child(links).child(
            row()
                .child(
                    button("rename", "改标题  E", Rename)
                        .flex_1()
                        .bg(rgb(colors().card)),
                )
                .child(
                    button("undo", "撤回  Ctrl-Z", Undo)
                        .flex_1()
                        .bg(rgb(colors().card)),
                ),
        );
        if !closed {
            actions = actions.child(
                row()
                    .child(
                        button("link", "＋ 前置  B", Link)
                            .flex_1()
                            .bg(rgb(colors().card)),
                    )
                    .children((!d.prerequisites.is_empty()).then(|| {
                        button("unlink", "移除前置", Unlink)
                            .flex_1()
                            .bg(rgb(colors().card))
                    })),
            );
        }
        if !d.blocks.is_empty() {
            let len = d.blocks.len();
            let blocks = uniform_list(
                format!("blocks-{}", d.item.id),
                len,
                cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                    let Some(d) = &app.details else {
                        return Vec::new();
                    };
                    let selected = app.selected_span();
                    range
                        .filter_map(|i| {
                            let when = d.blocks.get(i)?.when;
                            let active = selected == Some(when);
                            let mut block = row()
                                .id(ElementId::named_usize("move", i))
                                .h(px(36.))
                                .px_2()
                                .rounded_md()
                                .bg(if active {
                                    p.block.gpui_alpha(0.12)
                                } else {
                                    rgb(colors().card)
                                })
                                .child(
                                    mono(span_label(when, app.timezone))
                                        .text_size(px(12.))
                                        .flex_1(),
                                );
                            if !closed {
                                let label = if active { "移动 M" } else { "移动" };
                                block = block
                                    .child(app.muted(label).text_color(p.block.gpui()))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(colors().hover)))
                                    .on_click(cx.listener(move |app, _, w, cx| {
                                        app.edit_span(Some(when), false, w, cx)
                                    }));
                            }
                            Some(div().h(px(40.)).child(block))
                        })
                        .collect()
                }),
            )
            .h(px((len.min(3) * 40) as f32))
            .flex_none();
            let mut label = row()
                .child(self.muted(format!("时间块   {len}")).flex_1())
                .pt_2();
            if len > 1 && !closed && self.selected_span().is_none() {
                label = label.child(
                    button("pick-block", "移动  M", MoveBlock)
                        .px_2()
                        .text_color(p.block.gpui()),
                );
            }
            if !closed {
                label = label.child(
                    button("unschedule", "取消时段  N", Unschedule)
                        .px_2()
                        .text_color(p.warning.gpui()),
                );
            }
            actions = actions.child(label).child(blocks);
        }
        actions
    }

    pub(super) fn shift_controls(&self, cx: &mut Context<Self>) -> Div {
        let mut controls = row().child(self.muted("整体调整")).child(div().flex_1());
        for (label, minutes) in [("−30 分钟", -30), ("＋30 分钟", 30), ("＋1 小时", 60)] {
            controls = controls.child(
                row()
                    .id(label)
                    .cursor_pointer()
                    .px_3()
                    .h(px(30.))
                    .rounded_md()
                    .bg(rgb(colors().card))
                    .text_size(px(13.))
                    .hover(|s| s.bg(rgb(colors().hover)))
                    .child(label)
                    .on_click(cx.listener(move |app, _, w, cx| {
                        if app.board.panel.is_some() {
                            app.shift_change(minutes, w, cx)
                        } else {
                            app.shift(minutes, w, cx)
                        }
                    })),
            );
        }
        controls
    }

    pub(super) fn dialog(&self, editor: &Editor, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let review = editor.preview.is_some() || editor.prerequisite.is_some();
        let (heading, item, submit) = match &editor.form {
            Form::Add(Some((_, title))) => (
                "新建后续工作项",
                Some(format!("前置  ·  {title}")),
                "创建后续",
            ),
            Form::Add(None) => ("新建工作项", None, "创建"),
            Form::Capture => ("收集到收件箱", None, "收集"),
            Form::File(t) => ("转为工作项", Some(t.title.clone()), "确认转入"),
            Form::Pick { target, remove, .. } => (
                if *remove {
                    "选择要取消的时间块"
                } else {
                    "选择要移动的时间块"
                },
                Some(target.title.clone()),
                "下一步",
            ),
            Form::Due(t) => ("设置截止日期", Some(t.title.clone()), "保存"),
            Form::Schedule(t, old) => {
                let heading = if review {
                    "确认排期"
                } else if old.is_some() {
                    "移动时间块"
                } else {
                    "安排时间块"
                };
                (
                    heading,
                    Some(t.title.clone()),
                    if editor
                        .preview
                        .as_ref()
                        .is_some_and(|r| !r.conflicts.is_empty())
                    {
                        "仍然安排"
                    } else if review {
                        "确认排期"
                    } else {
                        "预览"
                    },
                )
            }
            Form::Rename(t) => ("修改工作项标题", Some(t.title.clone()), "保存"),
            Form::Undo(t) => ("撤回最近一次修改", Some(t.title.clone()), "确认撤回"),
            Form::Reopen(t) => ("重新打开工作项", Some(t.title.clone()), "重新打开"),
            Form::Unschedule(t, _) => ("取消时间块", Some(t.title.clone()), "移除时段"),
            Form::Dependency(t, add) => (
                if *add {
                    "添加前置工作项"
                } else {
                    "移除前置工作项"
                },
                Some(format!("当前工作项   {}", t.title)),
                if !review {
                    "核对"
                } else if *add {
                    "添加前置"
                } else {
                    "移除前置"
                },
            ),
            Form::Done(t) => ("完成工作项", Some(t.title.clone()), "确认完成"),
        };
        let mut panel = column()
            .id("draft")
            .w(px(488.))
            .max_w_full()
            .max_h_full()
            .overflow_y_scroll()
            .p_6()
            .rounded_xl()
            .bg(rgb(colors().panel))
            .border_1()
            .border_color(rgb(colors().border))
            .shadow_lg()
            .gap_4()
            .child(title(heading));
        if let Some(item) = item {
            panel = panel.child(div().flex_none().text_color(p.accent.gpui()).child(item));
        }
        match &editor.form {
            Form::Undo(t) => {
                panel = panel.child(mono(t.id.to_string()));
                if let Some(change) = &editor.undo {
                    use mcbtodo_client::model::Restore;
                    let mut effect = column()
                        .flex_none()
                        .gap_2()
                        .bg(rgb(colors().card))
                        .rounded_md()
                        .p_3();
                    match &change.change {
                        Restore::Block { remove, restore } => {
                            for (label, span) in [("移除", remove), ("恢复", restore)] {
                                if let Some(span) = span {
                                    effect = effect.child(div().child(format!(
                                        "{label}    {}",
                                        span_label(*span, self.workspace_zone)
                                    )));
                                }
                            }
                            effect = effect.child(self.muted(self.workspace_zone.name()));
                        }
                        Restore::Dependency { prerequisite, .. } => {
                            effect = effect
                                .child(change.summary_zh())
                                .child(mono(prerequisite.to_string()));
                        }
                        _ => {
                            effect = effect.child(change.summary_zh());
                        }
                    }
                    panel = panel
                        .child(effect)
                        .child(self.muted("只撤回这次编辑。已发生的执行和历史记录会保留。"));
                }
            }
            Form::Unschedule(_, span) => {
                panel = panel
                    .child(mono(span_label(*span, self.workspace_zone)))
                    .child(self.muted(format!(
                        "{}    ·    其他时间块和截止日期保留",
                        self.workspace_zone
                    )));
            }
            Form::Reopen(_) => {
                panel = panel.child(div().child("恢复为待办，依赖它的后续工作可能重新受阻。"))
            }
            Form::Dependency(t, add) => {
                if let Some(item) = &editor.prerequisite {
                    panel = panel
                        .child(div().child(format!("{}  →  {}", item.title, t.title)))
                        .child(self.muted(format!("前置   {}  /  {}", item.project, item.task)))
                        .child(mono(item.id.to_string()))
                        .child(self.muted(if *add {
                            "该前置未完成时，当前工作将受阻。"
                        } else {
                            "仅移除这条依赖，保留两个工作项。"
                        }));
                } else {
                    panel = panel.child(self.muted(if *add {
                        "当前工作将等待此项完成。"
                    } else {
                        "仅移除当前工作的直接前置。"
                    }));
                }
            }
            Form::File(_) => panel = panel.child(self.muted("转入默认任务，保留收件箱原文。")),
            Form::Done(_) => panel = panel.child(self.muted("完成后将显示本次解锁的工作项。")),

            Form::Pick { spans, scroll, .. } => {
                panel = panel.child(self.muted(format!(
                    "{}    ·    ↑ ↓  选择    Enter  编辑",
                    self.timezone
                )));
                let entries = uniform_list(
                    "pick-block",
                    spans.len(),
                    cx.processor(|app, range: std::ops::Range<usize>, _, cx| {
                        let Some(Editor {
                            form:
                                Form::Pick {
                                    spans, selected, ..
                                },
                            ..
                        }) = &app.editor
                        else {
                            return Vec::new();
                        };
                        range
                            .filter_map(|i| {
                                let when = spans.get(i)?;
                                let active = i == *selected;
                                let bg = if active {
                                    app.palette.accent.gpui_alpha(0.16)
                                } else {
                                    rgb(colors().card)
                                };
                                Some(
                                    div().h(px(44.)).child(
                                        row()
                                            .id(ElementId::named_usize("choose", i))
                                            .h(px(40.))
                                            .px_3()
                                            .rounded_md()
                                            .bg(bg)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(rgb(colors().hover)))
                                            .child(mono(span_label(*when, app.timezone)).flex_1())
                                            .child(app.muted(if active { "↵" } else { "›" }))
                                            .on_click(cx.listener(move |app, _, w, cx| {
                                                app.choose_block(Some(i), w, cx)
                                            })),
                                    ),
                                )
                            })
                            .collect()
                    }),
                )
                .h(px((spans.len().min(7) * 44) as f32))
                .flex_none()
                .track_scroll(scroll);
                panel = panel.child(entries);
            }
            Form::Due(t) => {
                let old = t.due;
                panel = if let Some(at) = old.and_then(|d| d.datetime(self.workspace_zone)) {
                    panel.child(div().text_color(p.warning.gpui()).child(format!(
                        "原截止精确到 {}。保存为日期将移除具体时刻。",
                        at.format("%Y-%m-%d %H:%M %:z")
                    )))
                } else {
                    panel.child(
                        self.muted(
                            old.and_then(|d| d.local_date(self.workspace_zone))
                                .map_or_else(
                                    || "只设置日期，不安排时间块。".into(),
                                    |day| format!("原截止  {day}   ·   清空并保存可移除截止日期"),
                                ),
                        ),
                    )
                };
            }
            Form::Schedule(target, original) => {
                let mut timing =
                    row().child(self.muted(format!("工作区   {}", self.workspace_zone)));
                if let Some(due) = target.due {
                    let label = due
                        .datetime(self.workspace_zone)
                        .map(|t| t.format("%Y-%m-%d %H:%M %:z").to_string())
                        .or_else(|| due.local_date(self.workspace_zone).map(|d| d.to_string()))
                        .unwrap_or_default();
                    timing = timing.child(div().flex_1()).child(
                        div()
                            .flex_none()
                            .text_size(px(13.))
                            .text_color(p.warning.gpui())
                            .child(format!("截止不变   {label}")),
                    );
                }
                panel = panel.child(timing);
                if let Some(span) = original {
                    panel = panel.child(
                        mono(format!(
                            "原时段    {}",
                            span_label(*span, self.workspace_zone)
                        ))
                        .text_color(p.muted.gpui()),
                    );
                }
                if self.workspace_zone != self.timezone {
                    panel =
                        panel.child(div().text_color(p.warning.gpui()).text_size(px(13.)).child(
                            format!(
                                "日程以 {} 显示，输入和预览以工作区时区为准。",
                                self.timezone
                            ),
                        ));
                }
            }
            _ => {}
        }
        if let Some(preview) = &editor.preview {
            if let Some(span) = preview.after {
                panel = panel.child(
                    mono(format!(
                        "新时段    {}",
                        span_label(span, self.workspace_zone)
                    ))
                    .text_color(p.accent.gpui()),
                );
            }
            if editor.locked {
                panel = panel.child(self.muted("本次预览已失效，以上时段仅供核对。"));
            } else if preview.conflicts.is_empty() {
                panel = panel.child(
                    self.muted("未发现忙碌时段重叠，确认后写入。")
                        .text_color(p.success.gpui()),
                );
            } else {
                panel = panel.child(div().text_color(p.warning.gpui()).child(format!(
                    "有 {} 处时间冲突，当前计划尚未改变",
                    preview.conflicts.len()
                )));
                let mut list = column()
                    .id("conflicts")
                    .max_h(px(170.))
                    .overflow_y_scroll()
                    .gap_2();
                for conflict in &preview.conflicts {
                    let (kind, tint) = self.kind(conflict.kind);
                    list = list.child(
                        column()
                            .flex_none()
                            .bg(rgb(colors().card))
                            .p_2()
                            .gap_1()
                            .rounded_md()
                            .child(
                                row()
                                    .child(chip(kind, tint))
                                    .child(div().flex_1().truncate().child(conflict.title.clone()))
                                    .child(self.muted(abbreviated(conflict.id))),
                            )
                            .child(
                                div()
                                    .text_color(p.muted.gpui())
                                    .text_size(px(13.))
                                    .child(conflict_time(conflict, self.workspace_zone)),
                            ),
                    );
                }
                panel = panel.child(list);
            }
        } else if !review {
            for (i, (label, input)) in editor.fields.iter().enumerate() {
                panel = panel.child(
                    column()
                        .gap_2()
                        .flex_none()
                        .child(self.muted(*label))
                        .child(
                            Input::new(input)
                                .tab_index(i as isize)
                                .disabled(editor.busy || editor.locked)
                                .w_full()
                                .h(px(39.))
                                .bg(rgb(colors().bg))
                                .text_size(px(15.)),
                        ),
                );
            }
            if matches!(editor.form, Form::Schedule(..)) && !editor.busy && !editor.locked {
                panel = panel.child(self.shift_controls(cx));
            }
        }
        if let Some(error) = &editor.error {
            panel = panel.child(
                div()
                    .flex_none()
                    .text_size(px(13.))
                    .text_color(p.error.gpui())
                    .child(error.clone()),
            );
        }
        let mut footer = row()
            .flex_none()
            .pt_3()
            .border_t_1()
            .border_color(rgb(colors().border));
        if editor.busy {
            footer = footer.child(self.muted("正在处理…"));
        } else {
            if !editor.locked {
                if review {
                    footer = footer.child(
                        button("revise", "修改  Ctrl-E", Revise).text_color(p.accent.gpui()),
                    );
                } else if matches!(&editor.form, Form::Due(t) if t.due.is_some()) {
                    footer = footer.child(
                        button("clear", "清空  Ctrl-D", ClearDate).text_color(p.warning.gpui()),
                    );
                }
            }
            footer = footer.child(div().flex_1()).child(
                button(
                    "cancel",
                    if editor.locked {
                        "关闭  Esc"
                    } else {
                        "取消  Esc"
                    },
                    Cancel,
                )
                .text_color(p.muted.gpui()),
            );
            if !editor.locked {
                footer = footer.child(
                    button("confirm", submit, Confirm)
                        .child("↵")
                        .bg(p.accent.gpui())
                        .text_color(rgb(colors().bg))
                        .h(px(36.))
                        .font_weight(FontWeight::SEMIBOLD),
                );
            }
        }
        let panel = panel.child(footer);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(gpui_kit::rgba(colors().scrim))
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_client::model::edit::parse_block;

    #[test]
    fn duplicate_wall_times_are_distinct_in_picker_and_review() {
        let zone = chrono_tz::America::New_York;
        let label = |offset: &str| {
            span_label(
                parse_block(
                    &format!("2026-11-01T01:00:00{offset}"),
                    &format!("2026-11-01T01:30:00{offset}"),
                    zone,
                )
                .unwrap(),
                zone,
            )
        };
        assert_ne!(label("-04:00"), label("-05:00"));
        let span = parse_block("2026-12-18T09:05:01+00:00", "10:00", chrono_tz::UTC).unwrap();
        assert!(span_label(span, chrono_tz::UTC).contains("09:05:01"));
    }

    #[test]
    fn same_title_conflicts_show_their_own_workspace_times() {
        let mut conflict = CalendarItem {
            occurrence_key: None,
            id: Id::from_u128(7),
            title: "设计复核".to_string(),
            kind: CalendarKind::TimeBlock,
            busy: true,
            occurrence: Occurrence::Span(Span::DateTimeSpan(
                parse_block("2026-12-18 15:30", "16:30", chrono_tz::UTC).unwrap(),
            )),
        };
        let zone = chrono_tz::Asia::Shanghai;
        assert_eq!(
            conflict_time(&conflict, zone),
            "2026-12-18 23:30 – 2026-12-19 00:30"
        );
        conflict.occurrence = Occurrence::Span(Span::DateTimeSpan(
            parse_block("2026-12-18 16:30", "17:15", chrono_tz::UTC).unwrap(),
        ));
        assert_eq!(conflict_time(&conflict, zone), "2026-12-19 00:30 – 01:15");

        let day = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        conflict.occurrence = Occurrence::Span(Span::DateSpan(DateSpan::new(day, day).unwrap()));
        assert_eq!(conflict_time(&conflict, zone), "2026-12-18  全天");
        conflict.occurrence = Occurrence::Span(Span::DateSpan(
            DateSpan::new(day, day.succ_opt().unwrap()).unwrap(),
        ));
        assert_eq!(
            conflict_time(&conflict, zone),
            "2026-12-18 – 2026-12-19  全天"
        );
    }
}
