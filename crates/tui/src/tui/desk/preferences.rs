//! Presentation preferences shared with Desktop. Opening this panel, switching
//! scope and activating a window only read settings. Each explicit edit
//! publishes one field in one file and leaves all inherited fields alone.
use super::{Action, Desk, Event, KeyCode, KeyEventKind, KeyModifiers, Theme, Ui};
use crate::tui::daily::escaped;
use anyhow::Result;
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout,
    },
    text::{Line, Span},
    widgets::Paragraph,
};
mod store;
use store::{Identity, Store};
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Device,
    User,
    Vault,
    Scope,
    Chat,
}

const LEVELS: [Level; 5] = [
    Level::Device,
    Level::User,
    Level::Vault,
    Level::Scope,
    Level::Chat,
];

impl Level {
    fn name(self) -> &'static str {
        match self {
            Self::Device => "设备",
            Self::User => "用户",
            Self::Vault => "工作区",
            Self::Scope => "范围",
            Self::Chat => "此会话",
        }
    }

    fn description(self, desk: &Desk) -> String {
        match self {
            Self::Device => "设备默认值 · 外观只在此处设置".into(),
            Self::User => format!("{} · 这位用户在本库中的默认值", escaped(desk.user_name())),
            Self::Vault => "仅适用于当前工作区和用户".into(),
            Self::Scope => format!("{} · 由当前范围和子范围继承", escaped(&desk.scope_label())),
            Self::Chat => format!("仅此会话 · {}", desk.conversation_id()),
        }
    }
}

pub(super) struct Preferences {
    store: Result<Store>,
    open: bool,
    level: Level,
    row: usize,
    notice: Option<String>,
}

impl Preferences {
    pub(super) fn load(desk: &Desk) -> Self {
        let level = if desk.is_owner() {
            Level::Device
        } else {
            Level::User
        };
        Self {
            store: Store::load(desk),
            open: false,
            level,
            row: usize::from(level != Level::Device),
            notice: None,
        }
    }
    pub(super) fn open(&self) -> bool {
        self.open
    }

    fn at(&self, level: Level) -> ([bool; 3], [&str; 3]) {
        self.store
            .as_ref()
            .map_or((store::DEFAULT, ["默认"; 3]), |s| s.resolve(level))
    }

    pub(super) fn ctrl_enter(&self) -> bool {
        self.at(Level::Chat).0[0]
    }
    pub(super) fn expand_tools(&self) -> bool {
        self.at(Level::Chat).0[1]
    }
    pub(super) fn show_context(&self) -> bool {
        self.at(Level::Chat).0[2]
    }
    pub(super) fn light(&self) -> Option<bool> {
        self.store.as_ref().ok()?.light()
    }

    fn warning(&self) -> Option<&'static str> {
        match self.store.as_ref() {
            Ok(store) => store.warning(),
            Err(_) => Some("无法载入本机偏好，暂用默认设置"),
        }
    }

    fn select(&mut self, level: Level, owner: bool) {
        if level == Level::Device && !owner {
            self.row = self.row.max(1);
            self.notice = Some("设备默认值由库主设置，请选择用户或更细层级".into());
            return;
        }
        self.level = level;
        self.row = self.row.max(usize::from(level != Level::Device));
    }
}

pub(super) fn reload(ui: &mut Ui) {
    let previous = ui.preferences.light();
    let mut next = Preferences::load(&ui.desk);
    if previous != next.light() && next.store.as_ref().is_ok_and(Store::device_loaded) {
        ui.light = next.light().unwrap_or_default();
    }
    if ui.preferences.open() {
        next.open = true;
        next.row = ui.preferences.row;
        next.select(ui.preferences.level, ui.desk.is_owner());
    }
    ui.preferences = next;
}

pub(super) fn open(ui: &mut Ui) -> Action {
    reload(ui);
    let p = &mut ui.preferences;
    p.open = true;
    if ui.chat {
        p.select(Level::Chat, ui.desk.is_owner());
    }
    Action::Draw
}

pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    use KeyCode::*;
    let Event::Key(key) = event else {
        return Action::Draw;
    };
    if key.kind == KeyEventKind::Release
        || key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return Action::Draw;
    }
    let p = &mut ui.preferences;
    let owner = ui.desk.is_owner();
    match key.code {
        Esc => p.open = false,
        Char('r') => reload(ui),
        Char(ch @ '1'..='5') => p.select(LEVELS[ch as usize - '1' as usize], owner),
        Tab | BackTab => {
            let mut index = p.level as usize;
            loop {
                index = (index + if key.code == Tab { 1 } else { 4 }) % 5;
                if owner || index > 0 {
                    break;
                }
            }
            p.select(LEVELS[index], owner);
        }
        Up | Down | Char('k' | 'j') => {
            let start = usize::from(p.level != Level::Device);
            let len = 4 - start;
            let by = if matches!(key.code, Up | Char('k')) {
                len - 1
            } else {
                1
            };
            p.row = start + (p.row - start + by) % len;
        }
        Left | Right | Enter | Char(' ') | Backspace if key.kind == KeyEventKind::Press => {
            let clear = key.code == Backspace;
            if let Ok(store) = &mut p.store {
                let result = store.edit(
                    Identity::of(&ui.desk),
                    &ui.desk.scopes,
                    p.level,
                    p.row,
                    key.code != Left,
                    clear,
                );
                match result {
                    Ok(()) => {
                        if p.row == 0 {
                            ui.light = store.light().unwrap_or_default();
                        }
                        p.notice = Some(format!(
                            "{} · {}",
                            p.level.name(),
                            if clear {
                                "已恢复继承"
                            } else {
                                "已保存"
                            }
                        ));
                    }
                    Err(error) => {
                        p.notice = Some(format!(
                            "未保存，请按 r 重读 · {}",
                            escaped(&error.to_string())
                        ))
                    }
                }
            }
        }
        _ => {}
    }
    Action::Draw
}

fn value(index: usize, enabled: bool) -> &'static str {
    match (index, enabled) {
        (0, true) => "Ctrl+Enter",
        (0, false) => "Enter",
        (_, true) => "开",
        (_, false) => "关",
    }
}

pub(super) fn draw(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) {
    let p = &ui.preferences;
    let area = frame.area();
    if area.is_empty() {
        return;
    }
    let big = area.width >= 56 && area.height >= 12;
    let panel = area.centered(Length(area.width.min(94)), Length(area.height.min(15)));
    let area = if big {
        let block = theme.focused_panel(" 外观与会话偏好 ");
        let inside = block.inner(panel);
        frame.render_widget(block, panel);
        inside
    } else {
        panel
    };
    let [tabs, description, body, notice, hint] = Layout::vertical([
        Length(1),
        Length(u16::from(big)),
        Min(1),
        Length(u16::from(area.height >= 5)),
        Length(1),
    ])
    .areas(area);
    let mut levels = Line::default();
    for (i, &level) in LEVELS.iter().enumerate() {
        if level == Level::Device && !ui.desk.is_owner() {
            continue;
        }
        if area.width < 47 && level != p.level {
            continue;
        }
        levels.push_span(Span::styled(
            format!(" {} {} ", i + 1, level.name()),
            if p.level == level {
                theme.selected()
            } else {
                theme.muted()
            },
        ));
    }
    if area.width < 47 {
        levels.push_span(Span::styled("Tab 换层级", theme.muted()));
    }
    frame.render_widget(levels, tabs);
    frame.render_widget(
        Span::styled(format!(" {}", p.level.description(&ui.desk)), theme.muted()),
        description,
    );

    let (values, sources) = p.at(p.level);
    let (effective, used) = p.at(Level::Chat);
    let appearance = match p.light() {
        None => "跟随系统",
        Some(false) => "深色",
        Some(true) => "浅色",
    };
    let mut rows = vec![];
    if p.level == Level::Device {
        rows.push(format!(" 外观       {appearance}"));
    }
    let labels = ["发送消息", "展开工具", "上下文栏"];
    for i in 0..3 {
        let mut text = format!(" {}   {}", labels[i], value(i, values[i]));
        if area.width >= 34 {
            let source = if sources[i] == p.level.name() {
                "本层设置".into()
            } else {
                format!("继承自{}", sources[i])
            };
            text.push_str(&format!("  ·  {source}"));
        }
        if used[i] != sources[i] && area.width >= 62 {
            text.push_str(&format!(
                "  ·  当前会话 {}（{}）",
                value(i, effective[i]),
                used[i]
            ));
        }
        rows.push(text);
    }
    let index = p.row.saturating_sub(usize::from(p.level != Level::Device));
    let start = (index + 1).saturating_sub(body.height.into());
    for (rect, (i, text)) in body.rows().zip(rows.into_iter().enumerate().skip(start)) {
        frame.render_widget(
            Paragraph::new(text).style(if i == index {
                theme.selected()
            } else {
                theme.secondary()
            }),
            rect,
        );
    }
    let status = p
        .notice
        .as_deref()
        .or_else(|| p.warning())
        .unwrap_or("更改即时保存 · 仅影响本机 · Backspace 恢复继承");
    frame.render_widget(
        Span::styled(
            status,
            if p.warning().is_some() || status.starts_with("未保存") {
                theme.warning()
            } else {
                theme.accent()
            },
        ),
        notice,
    );
    let help = if area.width >= 68 {
        "Tab 换层级 · ↑↓ 选择 · Enter 或 ←→ 修改 · r 重读 · Esc 返回"
    } else {
        "↑↓ 选择 Enter 改 Esc 返回"
    };
    frame.render_widget(Span::styled(help, theme.muted()), hint);
}
