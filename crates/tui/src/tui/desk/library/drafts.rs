//! Only this window owns parked drafts. Keep the source address and revision,
//! never a stale inventory. Restoring always rereads the authorized document.
use super::*;
use crate::tui::workbench::move_cursor;
use manage::Purpose;
use mcbtodo_client::desk::environment::new_id;

struct Draft {
    identity: (Id, Option<Id>),
    scope: Id,
    generation: (Id, Id),
    target: Target,
    source: Option<(Id, Option<Id>)>,
    purpose: Purpose,
    title: String,
    editor: editor::Editor,
}

#[derive(Default)]
pub(super) struct Tray {
    drafts: Vec<Draft>,
    selected: Option<usize>,
    dropping: bool,
}

fn revision(s: &Snapshot, id: Id) -> Option<Id> {
    s.inventory
        .resources
        .iter()
        .find(|r| r.id == id)
        .map(|r| r.revision)
}

impl Library {
    pub(super) fn dirty(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|e| match (&self.snapshot, self.purpose) {
                (Some(s), Purpose::Edit) => e.text != s.body,
                _ => !e.text.is_empty(),
            })
    }

    pub(in crate::tui::desk) fn unsaved(&self) -> bool {
        self.dirty() || !self.tray.drafts.is_empty()
    }

    pub(super) fn park(&mut self) -> Result<()> {
        ensure!(
            self.pending.is_none() && self.dialog.is_none(),
            "请先核对上次操作"
        );
        ensure!(!self.purpose.single_line(), "请先完成当前操作");
        ensure!(self.dirty(), "没有需要保留的修改");
        let s = self.snapshot.as_ref().context("当前没有可暂存的原文")?;
        let (target, source, title) = match self.purpose {
            Purpose::Edit => {
                let id = s.id().context("文档不可见")?;
                let title = match s.target {
                    Target::Journal(period, sheet) => format!(
                        "{} {}{} · {}",
                        period.start,
                        period.scale.label(),
                        sheet.label(),
                        code(id)
                    ),
                    _ => format!("文档 {}", code(id)),
                };
                (s.target, Some((id, revision(s, id))), title)
            }
            Purpose::Entry(entry) => (
                Target::Journal(entry.period, Sheet::Note),
                None,
                format!("{} 新日记录", entry.period.start),
            ),
            _ => (
                Target::Directory,
                None,
                self.purpose.title().unwrap_or("新文档").trim().to_owned(),
            ),
        };
        self.tray.drafts.push(Draft {
            identity: s.identity,
            scope: s.scope,
            generation: (s.inventory.cursor.root, s.inventory.cursor.epoch),
            target,
            source,
            purpose: self.purpose,
            title,
            editor: self.editor.take().unwrap(),
        });
        self.close();
        Ok(())
    }

    pub(super) fn restore(&mut self, s: &Snapshot, copy: bool) -> Result<()> {
        let index = self.tray.selected.context("未选择草稿")?;
        let draft = self.tray.drafts.get(index).context("草稿已关闭")?;
        ensure!(
            draft.identity == s.identity
                && draft.scope == s.scope
                && draft.generation == (s.inventory.cursor.root, s.inventory.cursor.epoch),
            "账号、范围或工作区已变化，不能恢复此草稿"
        );
        ensure!(s.inventory.editable, "当前范围只读");
        if !copy {
            ensure!(s.target == draft.target, "页面已变化，未恢复草稿");
            if let Some((id, expected)) = draft.source {
                ensure!(
                    s.editable() && s.id() == Some(id) && revision(s, id) == expected,
                    "原文版本已变化。可按 A 改为独立 Markdown，原文保留"
                );
            }
            if let Purpose::Entry(e) = draft.purpose {
                ensure!(revision(s, e.id).is_none(), "记录编号已被占用，不能覆盖");
            }
        }
        let draft = self.tray.drafts.remove(index);
        self.tray.selected = None;
        self.purpose = if copy {
            Purpose::Markdown(new_id())
        } else {
            draft.purpose
        };
        self.editor = Some(draft.editor);
        self.discarding = false;
        Ok(())
    }
}

impl Tray {
    pub(super) fn active(&self) -> bool {
        self.selected.is_some()
    }
    pub(super) fn count(&self) -> usize {
        self.drafts.len()
    }
    pub(super) fn open(&mut self) -> bool {
        self.dropping = false;
        self.selected = self.count().checked_sub(1);
        self.active()
    }

    pub(super) fn hint(&self) -> &'static str {
        if self.dropping {
            "y 永久放弃这份草稿 · Esc 取消"
        } else {
            "↑↓ 选择 · Enter 继续 · A 改为独立 Markdown · X 放弃草稿 · Esc 返回"
        }
    }

    pub(super) fn draw(&self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        let index = self.selected.unwrap();
        let [head, rows] = Layout::vertical([Length(1), Min(1)]).areas(area);
        let title = if self.dropping {
            format!(" 确认放弃草稿？  {}", self.drafts[index].title)
        } else {
            format!(
                " 文档草稿 · 仅保存在当前窗口   {} / {}",
                index + 1,
                self.count()
            )
        };
        frame.render_widget(
            Span::styled(
                title,
                if self.dropping {
                    theme.warning()
                } else {
                    theme.accent()
                },
            ),
            head,
        );
        let start = (index + 1).saturating_sub(usize::from(rows.height));
        for (rect, (i, draft)) in rows.rows().zip(self.drafts.iter().enumerate().skip(start)) {
            let text = draft
                .editor
                .text
                .lines()
                .find(|s| !s.trim().is_empty())
                .unwrap_or_default();
            let line = format!(" {}   {}", draft.title, escaped(text));
            frame.render_widget(
                Paragraph::new(line).style(if i == index {
                    theme.selected()
                } else {
                    theme.secondary()
                }),
                rect,
            );
        }
    }
}

pub(super) fn input(ui: &mut Ui, event: Event) -> Action {
    use KeyCode::*;
    let Event::Key(key) = event else {
        return Action::Draw;
    };
    let tray = &mut ui.library.tray;
    let mut i = tray.selected.unwrap();
    if tray.dropping {
        if key.code == Esc {
            tray.dropping = false;
        }
        if key.code == Char('y') && key.modifiers.is_empty() && key.kind == KeyEventKind::Press {
            tray.drafts.remove(i);
            tray.selected = tray.count().checked_sub(1).map(|end| i.min(end));
            tray.dropping = false;
        }
        return Action::Draw;
    }
    match key.code {
        Esc => tray.selected = None,
        Char('X') => tray.dropping = true,
        Enter | Char('A') if key.kind == KeyEventKind::Press => {
            if ui.offline.is_some() {
                ui.error = Some("请先按 F5 重连".into());
                return Action::Draw;
            }
            let copy = key.code == Char('A');
            let draft = &tray.drafts[i];
            let target = if copy {
                Target::Directory
            } else {
                draft.target
            };
            let chosen = if copy {
                None
            } else {
                draft.source.map(|(id, _)| id)
            };
            let page = if matches!(target, Target::Journal(..)) {
                Page::Journal
            } else {
                Page::Library
            };
            if ui.page != page {
                ui.open(page);
            }
            return submit(ui, target, chosen, None, After::Resume { copy });
        }
        code => {
            move_cursor(&mut i, tray.count(), code);
            tray.selected = Some(i);
        }
    }
    Action::Draw
}
