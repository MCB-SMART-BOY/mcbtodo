//! Standalone local conversation. Board forms and the composer keep
//! independent drafts. Only Desk decides what a command means.
use super::*;

impl Workbench {
    pub(super) fn scroll_history(&self, direction: f32, cx: &mut Context<Self>) {
        if self.page == Page::Chat {
            cx.stop_propagation();
            let mut offset = self.history.offset();
            offset.y += self.history.bounds().size.height * direction * 0.85;
            self.history.set_offset(offset);
            cx.notify();
        }
    }

    pub(super) fn dialogue(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let narrow = width < 600.;
        let desk = &self.shown;
        let selected = desk
            .view
            .rows
            .iter()
            .find(|r| Some(r.item.id) == desk.focus);
        let mut head = row()
            .flex_none()
            .gap_3()
            .py_2()
            .child(title(format!("会话 · {}", scope_caption(desk, desk.scope))).flex_1())
            .child(chip(desk.view.date.to_string(), rgb(SKY)));
        if !narrow {
            head = head.child(caption("Esc 工作台    ·    Ctrl S 选择范围"));
        }
        let context = selected.map_or("尚未选择工作", |r| &r.item.title);
        let sharing = Desk::shares_focus(&self.input.read(cx).value());
        let mut thread = column()
            .id("history")
            .overflow_y_scroll()
            .track_scroll(&self.history)
            .flex_1()
            .gap_4()
            .py_3();
        if desk.messages.is_empty() {
            thread = thread
                .justify_center()
                .items_center()
                .child(title("今天想先做什么？").text_size(px(if narrow { 22. } else { 29. })))
                .child(caption("这里可以查工作、记想法、草拟计划。"))
                .child(
                    row()
                        .flex_wrap()
                        .justify_center()
                        .child(command("下一步", "下一步", cx))
                        .child(command("为什么", "/why", cx))
                        .child(command("输入方式", "/agent", cx))
                        .child(command("可用命令", "/help", cx)),
                );
        } else {
            for message in &desk.messages {
                let mut block = column().flex_none().gap_2().p_3().border_l_2();
                block = if message.user {
                    block
                        .bg(rgb(CARD))
                        .border_color(rgb(SKY))
                        .child(caption("我").text_color(rgb(SKY)))
                } else {
                    block
                        .border_color(rgb(MINT))
                        .child(caption("工作台").text_color(rgb(MINT)))
                };
                thread =
                    thread.child(block.child(div().text_size(px(16.)).child(message.text.clone())));
            }
        }
        if desk.confirm
            && let Some(plan) = &desk.plan
        {
            let undo = plan.status == PlanStatus::Applied;
            let mut review = column()
                .flex_none()
                .gap_2()
                .p_3()
                .bg(rgb(CARD))
                .rounded_lg()
                .child(title(if undo { "撤回预览" } else { "提交预览" }).text_size(px(16.)));
            for r in plan.rows.iter().filter(|r| r.selected) {
                let (from, to) = changes(r, undo);
                review = review.child(
                    column()
                        .gap_1()
                        .child(r.title.clone())
                        .child(caption(format!("{from}   →   {to}"))),
                );
            }
            for item in &plan.conflicts {
                review = review.child(caption(item.clone()).text_color(rgb(AMBER)));
            }
            thread =
                thread.child(
                    review.child(row().child(command("取消", "/cancel", cx)).child(primary(
                        command(
                            if undo {
                                "确认整批撤回"
                            } else {
                                "确认整批提交"
                            },
                            "/confirm",
                            cx,
                        ),
                    ))),
                );
        }
        let mut page = column()
            .flex_1()
            .max_w(px(876.))
            .w_full()
            .gap_2()
            .child(head)
            .child(
                row()
                    .flex_none()
                    .child(if sharing {
                        chip("将分享工作与日期", rgb(AMBER))
                    } else {
                        chip("当前工作", rgb(MINT))
                    })
                    .child(div().flex_1().truncate().child(context.to_owned())),
            )
            .child(thread);
        if let Some(error) = self.feedback() {
            page = page.child(error);
        }
        let mut foot = row().flex_none().child(
            caption(if desk.agent_name() == "local" {
                format!("{}  ·  本地输入  ·  /agent", desk.user_name())
            } else if sharing {
                format!("发给 {}  ·  可生成共享草稿", desk.agent_name())
            } else {
                format!(
                    "{}  ·  仅 /ask 发给 {}",
                    desk.user_name(),
                    desk.agent_name()
                )
            })
            .flex_1()
            .truncate(),
        );
        if !narrow {
            foot = foot.child(caption("Enter 发送    ·    PgUp / PgDn 查看记录"));
        }
        let composer = column()
            .flex_none()
            .p_3()
            .rounded_lg()
            .gap_2()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .child(
                row()
                    .child(
                        div().min_w_0().flex_1().child(
                            Input::new(&self.input)
                                .aria_label("本地会话")
                                .w_full()
                                .h(px(44.))
                                .text_size(px(16.))
                                .bg(rgb(BG)),
                        ),
                    )
                    .child(primary(
                        button("send", if self.sending { "…" } else { "发送 ↑" })
                            .h(px(42.))
                            .on_click(cx.listener(|app, _, window, cx| {
                                let text = app.input.read(cx).value().to_string();
                                app.submit(text, Source::Chat, window, cx)
                            })),
                    )),
            )
            .child(foot);
        column().flex_1().items_center().child(page.child(composer))
    }
}
