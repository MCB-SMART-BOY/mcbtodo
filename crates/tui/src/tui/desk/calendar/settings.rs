//! Device-local scheduling preferences shared with Desktop.
use super::*;
use crate::tui::desk::Action;
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use serde::{Deserialize, Serialize};
mod store;
use store::Store;

// Standard fits the working day into the available terminal lines.
const ZOOMS: [u16; 6] = [0, 6, 7, 8, 10, 12];
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Hours {
    pub(super) start: u32,
    pub(super) end: u32,
}
impl Default for Hours {
    fn default() -> Self {
        Self {
            start: 420,
            end: 1380,
        }
    }
}
fn label(minute: u32) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}
impl Hours {
    fn valid(self) -> bool {
        self.start < self.end && self.end <= 1440
    }
    pub(super) fn label(self) -> String {
        format!("{}–{}", label(self.start), label(self.end))
    }
    pub(super) fn contains(self, block: TimeBlock, zone: Tz) -> bool {
        let date = block.start.with_timezone(&zone).date_naive();
        let bounds = DateSpan::new(date, date)
            .ok()
            .and_then(|span| date_window(span, zone));
        let time = |minute: u32| match minute {
            0 => bounds.map(|v| v.0),
            1440 => bounds.map(|v| v.1),
            m => date
                .and_hms_opt(m / 60, m % 60, 0)?
                .and_local_timezone(zone)
                .single()
                .map(|v| v.to_utc()),
        };
        time(self.start)
            .zip(time(self.end))
            .is_some_and(|(start, end)| {
                start <= block.start && block.end <= end && block.start < block.end
            })
    }
}
#[derive(Default, Clone, Copy)]
struct Values {
    hours: Hours,
    zoom: usize,
}
#[derive(Default)]
pub(super) struct Settings {
    values: Values,
    panel: Option<Box<Panel>>,
}
impl Settings {
    pub(super) fn hours(&self) -> Hours {
        self.values.hours
    }
    pub(super) fn zoom(&self) -> u16 {
        ZOOMS[self.values.zoom]
    }
}
impl Mouse {
    pub(in crate::tui::desk) fn new(desk: &Desk) -> Self {
        let mut mouse = Self::default();
        if let Ok(store) = Store::open(desk) {
            mouse.settings.values = store.values();
        }
        mouse
    }
}
pub(in crate::tui::desk) fn reload(ui: &mut Ui) {
    if !setting_open(ui)
        && let Ok(store) = Store::open(&ui.desk)
    {
        ui.mouse.settings.values = store.values();
        ui.mouse.free = None;
    }
}
pub(in crate::tui::desk) fn settings(ui: &mut Ui) -> Action {
    let store = Store::open(&ui.desk);
    let values = store
        .as_ref()
        .map_or(ui.mouse.settings.values, Store::values);
    let panel = Panel::new(store, values);
    ui.mouse.settings.values = values;
    ui.mouse.settings.panel = Some(Box::new(panel));
    ui.mouse.free = None;
    Action::Draw
}
pub(in crate::tui::desk) fn setting_open(ui: &Ui) -> bool {
    ui.mouse.settings.panel.is_some()
}

struct Panel {
    store: anyhow::Result<Store>,
    row: usize,
    text: [String; 2],
    replace: bool,
    zoom: usize,
    notice: Option<String>,
    saved: bool,
}
fn parse(text: &str) -> Option<u32> {
    let (h, m) = text.trim().split_once(':')?;
    if !(1..=2).contains(&h.len())
        || m.len() != 2
        || !h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h <= 24 && m < 60 && h * 60 + m <= 1440).then_some(h * 60 + m)
}
impl Panel {
    fn new(store: anyhow::Result<Store>, values: Values) -> Self {
        let notice = match &store {
            Err(_) => Some("无法打开本机偏好，按 r 重读".into()),
            Ok(store) => store.warning(),
        };
        Self {
            store,
            row: 0,
            text: [label(values.hours.start), label(values.hours.end)],
            replace: true,
            zoom: values.zoom,
            notice,
            saved: false,
        }
    }
    fn change(&mut self, forward: bool) {
        if self.row == 2 {
            let n = ZOOMS.len();
            self.zoom = (self.zoom + if forward { 1 } else { n - 1 }) % n;
        } else {
            let current = &mut self.text[self.row];
            if let Some(minute) = parse(current) {
                let next = if forward {
                    minute + 15
                } else {
                    minute.saturating_sub(15)
                };
                *current = label(next.min(if self.row == 1 { 1440 } else { 1425 }));
            }
        }
        self.replace = true;
    }
    fn values(&self) -> Option<Values> {
        let hours = Hours {
            start: parse(&self.text[0])?,
            end: parse(&self.text[1])?,
        };
        hours.valid().then_some(Values {
            hours,
            zoom: self.zoom,
        })
    }
    fn save(&mut self, desk: &Desk) -> Option<Values> {
        let Some(values) = self.values() else {
            self.notice = Some("请填同日递增时段，最晚到 24:00".into());
            return None;
        };
        let Ok(store) = &mut self.store else {
            self.notice = Some("本机偏好不可用，按 r 重读".into());
            return None;
        };
        match store.save(desk, values) {
            Ok(()) => {
                self.saved = true;
                self.notice = Some("已保存 · Esc 返回设置".into());
            }
            Err(e) => self.notice = Some(e.to_string()),
        }
        self.replace = true;
        Some(store.values())
    }
}
pub(in crate::tui::desk) fn setting_input(ui: &mut Ui, event: Event) -> Action {
    use KeyCode::*;
    let state = &mut ui.mouse.settings;
    let Some(p) = &mut state.panel else {
        return Action::Draw;
    };
    if let Event::Paste(s) = event {
        if p.row < 2 && parse(&s).is_some() {
            p.text[p.row] = s.trim().to_owned();
            p.replace = true;
            p.notice = None;
        }
        return Action::Draw;
    }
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
    p.notice = None;
    p.saved = false;
    match key.code {
        Esc => state.panel = None,
        Char('r') => return settings(ui),
        Tab | Down | BackTab | Up => {
            p.row = (p.row
                + if matches!(key.code, Up | BackTab) {
                    2
                } else {
                    1
                })
                % 3;
            p.replace = true;
        }
        Right | Left => p.change(key.code == Right),
        Char('d') => {
            p.text = [label(Hours::default().start), label(Hours::default().end)];
            p.zoom = 0;
            p.replace = true;
        }
        Char(c @ ('0'..='9' | ':')) if p.row < 2 => {
            let text = &mut p.text[p.row];
            if p.replace {
                text.clear();
                p.replace = false;
            }
            if text.len() < 5 {
                text.push(c);
            }
        }
        Backspace if p.row < 2 => {
            p.text[p.row].pop();
            p.replace = false;
        }
        Enter if key.kind == KeyEventKind::Press => {
            if let Some(values) = p.save(&ui.desk) {
                state.values = values;
                ui.mouse.timeline.set(None);
                ui.mouse.free = None;
            }
        }
        _ => {}
    }
    Action::Draw
}
pub(in crate::tui::desk) fn setting_draw(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) {
    let Some(p) = &ui.mouse.settings.panel else {
        return;
    };
    let area = frame.area();
    let outer = area.centered(
        Constraint::Length(area.width.min(76)),
        Constraint::Length(area.height.min(16)),
    );
    let inner = if outer.width >= 32 && outer.height >= 9 {
        let block = theme.panel(" 本机设置 / 8 日程 ");
        let inner = block.inner(outer);
        frame.render_widget(block, outer);
        inner
    } else {
        outer
    };
    let mut lines = Vec::new();
    if inner.height >= 5 {
        lines.push(Line::styled(
            format!(" 偏好排期时段 · {}", ui.desk.zone),
            theme.title(),
        ));
    }
    let zoom = match ZOOMS[p.zoom] {
        0 => "标准".into(),
        n => format!("约 {n} 小时"),
    };
    for (i, (name, value)) in [
        ("开始", &p.text[0]),
        ("结束", &p.text[1]),
        ("周历比例", &zoom),
    ]
    .into_iter()
    .enumerate()
    {
        let active = p.row == i;
        let mark = if active { "›" } else { " " };
        let caret = if active && i < 2 && !p.replace {
            "▏"
        } else {
            ""
        };
        if inner.height >= 4 || active {
            lines.push(Line::styled(
                format!("{mark} {name}  ‹ {value}{caret} ›"),
                if active {
                    theme.selected()
                } else {
                    theme.secondary()
                },
            ));
        }
    }
    if inner.height >= 8 {
        lines.push(Line::default());
        lines.push(Line::styled(
            " 时段按本账号与工作区保存，周历比例在本机共用。",
            theme.muted(),
        ));
        lines.push(Line::styled(
            " 与桌面端共用偏好。已有安排保持原样，仍可在偏好时段以外排期。",
            theme.muted(),
        ));
    }
    if inner.height >= 10 {
        lines.push(Line::styled(
            " 标准比例自动适应终端。在周历用 [ ] 或滚轮上下查看全天。",
            theme.muted(),
        ));
        lines.push(Line::styled(
            " ↑↓ / Tab 选择 · ←→ 调整 15 分或比例 · 可输入 HH:MM",
            theme.secondary(),
        ));
    }
    let bottom = inner.height.saturating_sub(1);
    for (r, line) in inner.rows().take(usize::from(bottom)).zip(lines) {
        frame.render_widget(line, r);
    }
    if !inner.is_empty() {
        let help = if inner.width >= 48 {
            " Enter 保存 · Esc 返回 · d 恢复默认 · r 重读"
        } else {
            " Enter 保存 · Esc 返回"
        };
        let style = if p.notice.is_some() && !p.saved {
            theme.warning()
        } else {
            theme.accent()
        };
        frame.render_widget(
            Span::styled(p.notice.as_deref().unwrap_or(help), style),
            Rect::new(inner.x, inner.y + bottom, inner.width, 1),
        );
    }
}
