//! Search only actions and a snapshot of available model/service names.
//! Never index addresses, credentials or chat history.
use super::*;

pub(super) struct Query {
    input: Entity<InputState>,
    connections: Vec<connections::Target>,
    matches: Vec<Hit>,
    selected: usize,
    scroll: UniformListScrollHandle,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Destination {
    Appearance,
    Send,
    Tools,
    Sidebar,
    Inheritance,
    Models,
    OpenCode,
    Codex,
    Local,
    Access,
    Rights,
    Grants,
    Keys,
}
use Destination::*;

impl Destination {
    const ITEMS: [Self; 13] = [
        Appearance,
        Send,
        Tools,
        Sidebar,
        Inheritance,
        Models,
        OpenCode,
        Codex,
        Local,
        Access,
        Rights,
        Grants,
        Keys,
    ];
    fn entry(self) -> (Tab, &'static str, &'static str) {
        match self {
            Appearance => (
                Tab::Appearance,
                "主题与外观",
                "深色 浅色 跟随系统 夜间 亮色 暗色 配色 theme dark light appearance",
            ),
            Send => (
                Tab::Chat,
                "发送消息与换行",
                "回车 输入 enter ctrl shift send",
            ),
            Tools => (
                Tab::Chat,
                "展开工具调用",
                "自动 显示 折叠 默认 命令 结果 tool calls expand",
            ),
            Sidebar => (
                Tab::Chat,
                "上下文侧栏",
                "侧边栏 右侧 工作 显示 context panel sidebar",
            ),
            Inheritance => (
                Tab::Chat,
                "设置继承与覆盖",
                "设备 用户 工作区 范围 此会话 恢复 默认值 scope vault user device override chat",
            ),
            Models => (
                Tab::Models,
                "服务与默认模型",
                "agent 供应商 测试连接 切换 提供商 重新检测 provider model default",
            ),
            OpenCode => (
                Tab::Models,
                "OpenCode",
                "已有配置 接入 登录 opencode open code",
            ),
            Codex => (Tab::Models, "Codex", "已有配置 接入 登录 openai gpt"),
            Local => (
                Tab::Models,
                "本机模型服务",
                "本地模型 服务地址 添加服务 删除服务 编辑服务 测试连接 自定义 供应商 默认模型 服务商 local url endpoint api",
            ),
            Access => (
                Tab::Privacy,
                "Agent 能力与权限",
                "主体 工具审批 工具请求 允许工具 外发 发送消息 附件 附上当前工作 共享计划 共享草稿 草拟 起草 建议 草案 数据 隐私 shell 命令 权限管理 安全 permission privacy agent tools",
            ),
            Rights => (
                Tab::Privacy,
                "查看我的范围权限",
                "当前用户 主体 权限明细 可用 读取 采纳 编辑 工作 计划 查看 已授权 未授权",
            ),
            Grants => (
                Tab::Privacy,
                "范围授权与来源",
                "管理本范围授权 授权管理 授权来源 查看授权来源 成员 委托 撤权 撤销授权 收回权限 grant revoke",
            ),
            Keys => (
                Tab::Keys,
                "键盘快捷键",
                "热键 键位 按键 快捷方式 shortcut key",
            ),
        }
    }
}
fn results(input: &str) -> Vec<Destination> {
    let q = input.trim().to_lowercase().replace('+', " ");
    if q.is_empty() {
        return vec![Models, Access, Send, Inheritance, Appearance, Keys];
    }
    let words = q.split_whitespace().collect::<Vec<_>>();
    let mut matches = Vec::new();
    for item in Destination::ITEMS {
        let (tab, title, aliases) = item.entry();
        let label = title.to_lowercase();
        let haystack = format!("{} {label} {aliases}", tab.item().0);
        let keyboard = item == Keys
            && palette::GUIDE.iter().any(|(a, b)| {
                let shortcut = format!("{a} {b}").to_lowercase();
                words.iter().all(|w| shortcut.contains(w))
            });
        if keyboard || words.iter().all(|w| haystack.contains(w)) {
            let rank = if label == q {
                0
            } else if label.starts_with(&q) {
                1
            } else if label.contains(&q) {
                2
            } else if keyboard {
                4
            } else {
                3
            };
            matches.push((rank, item));
        }
    }
    matches.sort_by_key(|m| m.0);
    matches.into_iter().map(|m| m.1).collect()
}

#[derive(Clone, Copy)]
enum Hit {
    Setting(Destination),
    Connection(usize),
}

impl Query {
    fn filter(&mut self, text: &str) {
        self.selected = 0;
        self.matches = results(text).into_iter().map(Hit::Setting).collect();
        let q = text.trim().to_lowercase();
        if !q.is_empty() {
            for (index, target) in self.connections.iter().enumerate() {
                let name = format!("{} {}", target.agent, target.title.to_lowercase());
                if q.split_whitespace().all(|word| name.contains(word)) {
                    self.matches.push(Hit::Connection(index));
                }
            }
        }
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
    fn label(&self, hit: Hit) -> (String, String, Icon) {
        match hit {
            Hit::Setting(item) => {
                let (tab, label, _) = item.entry();
                let (category, icon) = tab.item();
                (label.to_owned(), category.to_owned(), icon)
            }
            Hit::Connection(i) => {
                let target = &self.connections[i];
                (
                    target.title.clone(),
                    agent_label(target.agent).to_owned(),
                    Icon::Model,
                )
            }
        }
    }
}
impl Workbench {
    pub(super) fn start_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &mut self.settings else {
            return;
        };
        if self.sending {
            return;
        }
        let query = state.query.get_or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(w, cx).placeholder("搜索设置"));
            cx.subscribe_in(&input, w, |app, field, e: &InputEvent, w, cx| {
                let Some(q) = app
                    .settings
                    .as_mut()
                    .and_then(|s| s.query.as_mut())
                    .filter(|q| q.input == *field)
                else {
                    return;
                };
                match e {
                    InputEvent::Change => {
                        q.filter(&field.read(cx).value());
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        if let Some(&item) = q.matches.get(q.selected) {
                            app.jump_setting(item, w, cx);
                        }
                    }
                    _ => {}
                }
            })
            .detach();
            let mut query = Query {
                input,
                connections: connections::targets(&self.shown),
                matches: Vec::new(),
                selected: 0,
                scroll: Default::default(),
            };
            query.filter("");
            query
        });
        query.input.update(cx, |s, cx| {
            s.focus(w, cx);
            s.select_all(w, cx);
        });
        cx.notify();
    }
    pub(super) fn end_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.settings {
            s.query = None;
        }
        w.focus(&self.focus, cx);
        cx.notify()
    }
    fn jump_setting(&mut self, hit: Hit, w: &mut Window, cx: &mut Context<Self>) {
        let item = match hit {
            Hit::Setting(item) => item,
            Hit::Connection(index) => {
                let Some(target) = self
                    .settings
                    .as_ref()
                    .and_then(|s| s.query.as_ref())
                    .and_then(|q| q.connections.get(index))
                    .cloned()
                else {
                    return;
                };
                self.select_settings(Tab::Models, w, cx);
                self.select_connection(&target, w, cx);
                return;
            }
        };
        self.select_settings(item.entry().0, w, cx);
        match item {
            OpenCode => self.select_program("opencode", w, cx),
            Codex => self.select_program("codex", w, cx),
            Local => self.select_local_services(w, cx),
            Grants | Rights if !self.lost_access() => {
                if item == Grants {
                    self.show_grants(w, cx);
                }
                if let Some(settings) = &mut self.settings {
                    if item == Rights {
                        settings.access.details = true;
                    }
                    settings.scroll.scroll_to_top_of_item(
                        if item == Grants && self.offline.is_none() {
                            2
                        } else {
                            1
                        },
                    );
                }
            }
            _ => {}
        }
    }
    pub(super) fn search_step(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(q) = self.settings.as_mut().and_then(|s| s.query.as_mut()) {
            let len = q.matches.len();
            if len > 0 {
                q.selected = q.selected.saturating_add_signed(step).min(len - 1);
                q.scroll.scroll_to_item(q.selected, ScrollStrategy::Nearest);
                cx.notify();
            }
        }
    }
    pub(super) fn settings_search(
        &self,
        settings: &Settings,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let size = px((width - 230.).clamp(130., 294.));
        if let Some(query) = &settings.query {
            row()
                .key_context("SettingsQuery")
                .w(size)
                .gap_1()
                .child(
                    Input::new(&query.input)
                        .aria_label("搜索设置")
                        .flex_1()
                        .h(px(32.))
                        .bg(rgb(colors().bg)),
                )
                .child(
                    control("end-search")
                        .px_1()
                        .aria_label("退出搜索")
                        .child(icon(Icon::Close, colors().muted))
                        .on_click(cx.listener(|app, _, w, cx| app.end_search(w, cx))),
                )
                .into_any_element()
        } else {
            outline("settings-search")
                .w(size)
                .gap_2()
                .justify_start()
                .bg(rgb(colors().bg))
                .child(icon(Icon::Find, colors().muted))
                .child(caption("搜索设置").flex_1())
                .when(width > 550., |b| b.child(chrome::key("Ctrl F")))
                .on_click(cx.listener(|app, _, w, cx| app.start_search(w, cx)))
                .into_any_element()
        }
    }
    pub(super) fn search_results(&self, q: &Query, cx: &mut Context<Self>) -> Div {
        let text = q.input.read(cx).value();
        let count = q.matches.len();
        let heading = if text.trim().is_empty() {
            "常用设置".to_owned()
        } else {
            format!("搜索结果  ·  {count}")
        };
        let page = column()
            .px_4()
            .flex_1()
            .min_h_0()
            .child(row().h(px(55.)).child(title(heading).text_size(px(22.))));
        if count == 0 {
            return page.child(caption(
                "没有找到相关设置。试试「模型」「权限」或「换行」。",
            ));
        }
        page.child(
            uniform_list(
                "setting-results",
                count,
                cx.processor(|app, range: std::ops::Range<usize>, _, cx| {
                    let Some(q) = app.settings.as_ref().and_then(|s| s.query.as_ref()) else {
                        return vec![];
                    };

                    range
                        .filter_map(|i| {
                            let item = *q.matches.get(i)?;
                            let (label, category, kind) = q.label(item);
                            Some(
                                div().pb_1().child(
                                    control(("setting-result", i))
                                        .w_full()
                                        .h(px(50.))
                                        .px_3()
                                        .gap_3()
                                        .when(q.selected == i, |b| b.bg(rgb(colors().select)))
                                        .child(icon(kind, colors().blue))
                                        .child(
                                            div()
                                                .flex_1()
                                                .truncate()
                                                .text_color(rgb(colors().text))
                                                .child(label),
                                        )
                                        .child(caption(category))
                                        .child(icon(Icon::Right, colors().muted))
                                        .on_click(cx.listener(move |app, _, w, cx| {
                                            app.jump_setting(item, w, cx)
                                        })),
                                ),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&q.scroll)
            .flex_1()
            .min_h_0(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_routes_by_action_category_or_shortcut() {
        for (q, target) in [
            (" codEX ", Codex),
            ("OpenCode", OpenCode),
            ("模型 本地", Local),
            ("工具 审批", Access),
            ("草拟", Access),
            ("共享草稿", Access),
            ("撤权", Grants),
            ("查看我的范围权限", Rights),
            ("换行", Send),
            ("vault", Inheritance),
            ("ctrl shift m", Keys),
            ("侧栏", Sidebar),
            ("深色", Appearance),
        ] {
            assert_eq!(results(q).first(), Some(&target), "{q}");
        }
        assert!(results("nothing-here").is_empty());
        assert!(!results("  ").is_empty());
    }
}
