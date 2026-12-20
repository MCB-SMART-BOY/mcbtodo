//! Read the actual scope, then review each persistent authorization separately.
use super::*;
use mcbtodo_client::desk::{GrantEdit, ScopeAccess};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Grants {
    open: bool,
    caller: Option<Id>,
    pending: Option<Id>,
    message: Option<String>,
    snapshot: Option<ScopeAccess>,
    edit: Option<GrantEdit>,
    reviewing: bool,
}

fn rights_label(rights: &BTreeSet<ScopeRight>) -> String {
    rights
        .iter()
        .copied()
        .map(name)
        .collect::<Vec<_>>()
        .join("、")
}

fn member(desk: &Desk, list: &ScopeAccess, id: Id) -> String {
    let short = &id.to_string()[..8];
    if desk.user_id() == id {
        return "我".into();
    }
    list.users
        .iter()
        .find(|u| u.id == id)
        .map(|u| format!("{} · {short}", u.name))
        .unwrap_or_else(|| format!("成员 {short}"))
}

impl Workbench {
    pub(in crate::desk::ui::settings) fn show_grants(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .settings
            .as_ref()
            .is_some_and(|s| !s.access.grants.open)
            && !self.lost_access()
        {
            self.load_grants(false, w, cx);
        }
    }

    fn change_grants(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Grants)) {
        if let Some(s) = &mut self.settings
            && s.access.grants.pending.is_none()
        {
            change(&mut s.access.grants);
            cx.notify();
        }
    }

    fn load_grants(&mut self, submit: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.settings.as_mut().map(|s| &mut s.access.grants) else {
            return;
        };
        if self.offline.is_some() || page.pending.is_some() {
            return;
        }
        let request = if submit {
            let (true, Some(base), Some(edit)) =
                (page.reviewing, page.snapshot.take(), page.edit.take())
            else {
                return;
            };
            Some((base, edit))
        } else {
            None
        };
        let token = Id::new_v4();
        let desk = self.shown.clone();
        *page = Grants {
            open: true,
            pending: Some(token),
            caller: Some(desk.user_id()),
            ..Default::default()
        };
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    if let Some((base, edit)) = request {
                        desk.update_scope_access(&base, edit)?;
                    }
                    desk.scope_access()
                })
                .await;
            let _ = this.update_in(cx, |app, _, cx| {
                if let Some(s) = &mut app.settings
                    && s.access.grants.pending == Some(token)
                {
                    let page = &mut s.access.grants;
                    page.pending = None;
                    match result {
                        Ok(list) if list.scope == app.shown.scope => {
                            page.snapshot = Some(list);
                            page.message = submit.then(|| "授权已更新".into());
                        }
                        Ok(_) => *page = Default::default(),
                        Err(e) => {
                            let error = e.to_string();
                            let error = error.strip_prefix("workspace: ").unwrap_or(&error);
                            page.message = Some(format!("{error}。请刷新授权列表。"));
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn grant_controls(&self, page: &Grants, cx: &mut Context<Self>) -> Div {
        let desk = &self.shown;
        let owner = desk.is_owner();
        let mut panel = column().gap_2();
        if page.pending.is_some() {
            return panel.child(caption("正在核实授权…"));
        }
        let open = page.open;
        let mut header = row().child(
            control("scope-access")
                .px_0()
                .child(icon(
                    if open { Icon::Down } else { Icon::Right },
                    colors().muted,
                ))
                .child(if owner {
                    "管理本范围授权"
                } else {
                    "查看授权来源"
                })
                .on_click(cx.listener(move |app, _, w, cx| {
                    if open {
                        app.change_grants(cx, |g| *g = Default::default());
                    } else {
                        app.load_grants(false, w, cx);
                    }
                })),
        );
        if !open {
            return panel.child(header);
        }
        let head = &desk.view.cursor;
        let stale = page.snapshot.as_ref().is_some_and(|list| {
            page.caller != Some(desk.user_id())
                || list.scope != desk.scope
                || list.cursor.root != head.root
                || list.cursor.epoch != head.epoch
                || list.cursor.seq < head.seq
        });
        if page.edit.is_none() || stale {
            header = header.child(div().flex_1()).child(
                control("reload-grants")
                    .child("刷新")
                    .on_click(cx.listener(|app, _, w, cx| app.load_grants(false, w, cx))),
            );
        }
        panel = panel.child(header);
        if stale {
            return panel.child(caption("工作区已更新，请刷新后重新核对授权。"));
        }
        if let Some(message) = &page.message {
            panel = panel.child(caption(message.clone()));
        }
        let Some(list) = &page.snapshot else {
            return panel;
        };
        if owner && let Some(edit) = &page.edit {
            return panel.child(self.grant_review(list, edit, page.reviewing, cx));
        }
        if owner {
            panel = panel.child(caption(
                "工作区成员 · 仅授权到当前范围，同一工作区的所有会话生效。",
            ));
            if !list.users.iter().any(|u| !u.owner) {
                return panel.child(caption(
                    "目前只有你。添加其他工作区成员后，即可在这里授权。",
                ));
            }
            for (i, u) in list.users.iter().filter(|u| !u.owner).enumerate() {
                let user = u.id;
                panel = panel.child(
                    row()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .child(member(desk, list, user)),
                        )
                        .child(button(("give-access", i), "授权…").on_click(cx.listener(
                            move |app, _, _, cx| {
                                app.change_grants(cx, |g| {
                                    g.edit = Some(GrantEdit::Give {
                                        user,
                                        rights: [ScopeRight::Read].into(),
                                    });
                                    g.message = None;
                                });
                            },
                        ))),
                );
            }
        }
        panel = panel.child(caption(format!("生效中的授权 · {}", list.grants.len())));
        for (i, grant) in list.grants.iter().enumerate() {
            let id = grant.id;
            let mut item = row().child(
                column()
                    .flex_1()
                    .gap_1()
                    .child(format!(
                        "{} → {}",
                        if !owner && grant.parent.is_none() {
                            "工作区所有者".into()
                        } else {
                            member(desk, list, grant.issuer)
                        },
                        member(desk, list, grant.user)
                    ))
                    .child(caption(rights_label(&grant.rights)).line_height(px(20.))),
            );
            if owner {
                item = item.child(button(("revoke-access", i), "撤销…").on_click(cx.listener(
                    move |app, _, _, cx| {
                        app.change_grants(cx, |g| {
                            g.edit = Some(GrantEdit::Revoke(id));
                            g.reviewing = true;
                            g.message = None;
                        });
                    },
                )));
            }
            panel = panel.child(item);
        }
        panel
    }

    fn grant_review(
        &self,
        list: &ScopeAccess,
        edit: &GrantEdit,
        reviewing: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let desk = &self.shown;
        let mut panel = column()
            .gap_2()
            .child(caption(scope_caption(desk, list.scope)));
        let label = match edit {
            GrantEdit::Give { user, rights } => {
                panel = panel.child(format!("授权给 {}", member(desk, list, *user)));
                if reviewing {
                    panel = panel.child(rights_label(rights)).child(caption(
                        "该成员在此范围的所有会话将获得这些权限。已有授权保留。",
                    ));
                } else {
                    panel = panel.child(caption("查看工作是必需权限，其余逐项选择。"));
                    for (i, right) in ScopeRight::ALL.into_iter().enumerate().skip(1) {
                        panel = panel.child(
                            row().child(name(right)).child(div().flex_1()).child(
                                Switch::new(("grant-right", i))
                                    .accessibility_label(name(right))
                                    .checked(rights.contains(&right))
                                    .on_change(cx.listener(move |app, checked: &bool, _, cx| {
                                        app.change_grants(cx, |g| {
                                            if let Some(GrantEdit::Give { rights, .. }) =
                                                &mut g.edit
                                            {
                                                if *checked {
                                                    rights.insert(right);
                                                } else {
                                                    rights.remove(&right);
                                                }
                                            }
                                        });
                                    })),
                            ),
                        );
                    }
                }
                "确认授权"
            }
            GrantEdit::Revoke(id) => {
                let Some(g) = list.grants.iter().find(|g| g.id == *id) else {
                    return panel;
                };
                panel = panel
                    .child(format!(
                        "撤销授权 · {} → {}",
                        member(desk, list, g.issuer),
                        member(desk, list, g.user)
                    ))
                    .child(rights_label(&g.rights))
                    .child(caption(
                        "通过此项转授的权限一并失效。其他独立授权保留，已执行的操作无法撤回。",
                    ));
                "确认撤销"
            }
        };
        panel.child(
            row()
                .justify_end()
                .child(control("cancel-grant").child("取消").on_click(cx.listener(
                    |app, _, _, cx| {
                        app.change_grants(cx, |g| {
                            g.edit = None;
                            g.reviewing = false;
                        });
                    },
                )))
                .child(
                    primary(button(
                        if reviewing {
                            "commit-grant"
                        } else {
                            "review-grant"
                        },
                        if reviewing { label } else { "核对权限" },
                    ))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        if reviewing {
                            app.load_grants(true, w, cx);
                        } else {
                            app.change_grants(cx, |g| g.reviewing = true);
                        }
                    })),
                ),
        )
    }
}
