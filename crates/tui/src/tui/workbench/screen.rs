use super::*;
use mcbtodo_domain::planning::PlanRow;

pub(in crate::tui) struct Screen<'a> {
    pub view: View<'a>,
    hints: [&'static str; 3],
}

pub(in crate::tui) enum View<'a> {
    Board(Board<'a>),
    List {
        rows: Vec<String>,
        selected: usize,
    },
    Review {
        rows: Vec<String>,
        selected: usize,
        text: String,
        title: &'static str,
        viewport: &'a ReviewViewport,
        input: Option<String>,
    },
}

pub(in crate::tui) struct Board<'a> {
    panel: &'a Panel,
    pub current: usize,
    pub labels: [&'static str; 3],
}

impl Screen<'_> {
    pub(in crate::tui) fn hint(&self, width: u16) -> &'static str {
        self.hints
            .iter()
            .copied()
            .find(|h| ratatui::text::Line::raw(*h).width() < usize::from(width))
            .unwrap_or("Esc")
    }
}

impl Board<'_> {
    pub(in crate::tui) fn len(&self, col: usize) -> usize {
        self.panel.len(col)
    }
    pub(in crate::tui) fn focus(&self, col: usize) -> usize {
        self.panel.rows[col]
    }

    pub(in crate::tui) fn visible(
        &self,
        col: usize,
        height: usize,
    ) -> impl Iterator<Item = (bool, bool, String, String)> {
        let n = self.len(col);
        let panel = self.panel;
        let board = &panel.board;
        let focus_id = panel
            .identity(self.current, self.focus(self.current))
            .map(FocusIdentity::document_id);
        let first = self
            .focus(col)
            .saturating_sub(height / 2)
            .min(n.saturating_sub(height));
        (first..(first + height).min(n)).map(move |row| {
            let (title, detail) = match col {
                0 => {
                    let work = &board.pending[row];
                    let mut tags = Vec::new();
                    let mut title = escaped(&work.item.title);
                    if work.item.blocked {
                        title.insert_str(0, "! ");
                    }
                    if work.overdue
                        && let Some(day) = work.item.deadline.and_then(|d| d.local_date(panel.zone))
                    {
                        tags.push(format!("overdue {}", day.format("%m-%d")));
                    }
                    if work.yesterday
                        && let Some(block) = work.previous
                    {
                        let time = block.start().with_timezone(&panel.zone);
                        tags.push(format!("yesterday {}", time.format("%H:%M")));
                    }
                    if work.unscheduled {
                        title.push_str(" · unscheduled");
                    }
                    if tags.is_empty() {
                        tags.push(if work.item.blocked {
                            "blocked".into()
                        } else {
                            escaped(&work.item.task)
                        });
                    }
                    (title, tags.join(" · "))
                }
                1 => {
                    let work = &board.ready[row];
                    (
                        escaped(&work.title),
                        format!("{} / {}", escaped(&work.project), escaped(&work.task)),
                    )
                }
                _ => {
                    let item = &board.timeline[row];
                    let mut title = escaped(&calendar::day_label(item, board.date, panel.zone));
                    if item.kind == CalendarKind::Deadline {
                        title.insert_str(0, "Due  ");
                    }
                    (title, String::new())
                }
            };
            let linked = col != self.current
                && panel
                    .identity(col, row)
                    .is_some_and(|id| Some(id.document_id()) == focus_id);
            (
                col == self.current && self.focus(col) == row,
                linked,
                title,
                detail,
            )
        })
    }
}

fn operation(edit: &Edit) -> &'static str {
    match edit {
        Edit::Schedule {
            replace: Some(_), ..
        } => "Move",
        Edit::Schedule { .. } => "Schedule",
        Edit::Due { .. } => "Deadline",
        Edit::Dependency { add: true, .. } => "Require",
        Edit::Dependency { .. } => "Detach",
        Edit::Unschedule { .. } => "Unschedule",
        Edit::Rename { .. } => "Rename",
        _ => "Change",
    }
}

fn status(status: PlanStatus) -> &'static str {
    match status {
        PlanStatus::Draft => "Draft",
        PlanStatus::Applied => "Applied",
        PlanStatus::Undone => "Undone",
    }
}

fn count(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn difference(index: usize, row: &PlanRow, undo: bool) -> String {
    let (from, to) = if undo && row.selected {
        (&row.after, &row.before)
    } else {
        (&row.before, &row.after)
    };
    format!(
        "{}  {} · {}\n  − {}\n  + {}\n  {}",
        index + 1,
        operation(&row.edit),
        escaped(&row.title),
        escaped(from),
        escaped(to),
        row.id
    )
}

impl Panel {
    pub(in crate::tui) fn mode(&self) -> &'static str {
        if self.failure.is_some() {
            return "CHECK";
        }
        if self.input_open() {
            return "EDIT";
        }
        match self.page {
            Page::Board if self.plan.is_some() => "APPEND",
            Page::Board => ["Pending", "Ready", "Timeline"][self.column],
            Page::List => "PLANS",
            Page::Detail => self
                .plan
                .as_ref()
                .map_or("PLAN", |plan| status(plan.status)),
            Page::Confirm
                if self
                    .plan
                    .as_ref()
                    .is_some_and(|p| p.status == PlanStatus::Applied) =>
            {
                "Undo?"
            }
            Page::Confirm => "Apply?",
        }
    }

    pub(in crate::tui) fn heading(&self) -> (&'static str, String, String) {
        if let Some(plan) = &self.plan {
            let n = plan.summary().selected;
            let detail = if self.changed {
                "Vault changed · r refresh".into()
            } else if self.page == Page::Board {
                format!(
                    "{} · {} · Pick another change for this draft",
                    self.board.date, self.zone
                )
            } else {
                format!("{} · {} · {}", escaped(&plan.source), self.zone, plan.id)
            };
            (
                if plan.conflicts.is_empty() && plan.issues.is_empty() {
                    "Plan"
                } else {
                    "Plan !"
                },
                format!(
                    "  {n}/{} included · {} · {}",
                    plan.rows.len(),
                    count(plan.conflicts.len(), "conflict"),
                    count(plan.issues.len(), "issue")
                ),
                detail,
            )
        } else if self.page == Page::List {
            (
                "Shared plans",
                format!("  {}", self.plans.len()),
                "Source · included changes · plan ID".into(),
            )
        } else {
            let n = self
                .plans
                .iter()
                .filter(|p| p.status == PlanStatus::Draft)
                .count();
            (
                "Workbench",
                format!("  {}", self.board.date),
                format!(
                    "{} · p shared plans ({}) · [ ] date · r refresh · a add work · x done · Enter graph",
                    self.zone,
                    count(n, "draft")
                ),
            )
        }
    }

    pub(in crate::tui) fn project(&self) -> Screen<'_> {
        let mut rows = vec![];
        let mut input = None;
        let (title, text, hints) = if let Some(reason) = &self.failure {
            (
                " Check the latest version ",
                reason.clone(),
                [
                    "r refresh  ↑↓ scroll  Esc close",
                    "r reload  Esc close",
                    "r  Esc",
                ],
            )
        } else if let Some(query) = &self.target {
            input = Some(escaped(query));
            (
                " 追加时段 ",
                "输入工作标题或 UUID，重名时请填写完整编号。".into(),
                ["Enter 继续 · Esc 返回", "Enter 继续 · Esc", "Esc"],
            )
        } else if let Some(field) = &self.input {
            input = Some(escaped(&field.value));
            let prompt = match field.edit {
                Edit::Due { .. } => "YYYY-MM-DD or clear",
                Edit::Rename { .. } => "New title",
                _ => "[YYYY-MM-DD] HH:MM HH:MM",
            };
            let current = if self.page == Page::Detail {
                self.plan
                    .as_ref()
                    .and_then(|p| p.rows.get(self.row))
                    .map(|r| format!("\nCurrent draft  {}", escaped(&r.after)))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            (
                " Edit shared draft ",
                format!(
                    "{} · {}\n{prompt} · {} · {}{current}",
                    operation(&field.edit),
                    escaped(&field.title),
                    field.date(self.board.date, self.zone),
                    self.zone
                ),
                ["Enter save draft  Esc cancel", "Enter save  Esc", "Esc"],
            )
        } else if self.page == Page::Board {
            return Screen {
                view: View::Board(Board {
                    panel: self,
                    current: self.column,
                    labels: ["Pending", "Ready", "Timeline"],
                }),
                hints: if self.plan.is_some() {
                    [
                        "Tab column  ↑↓ pick  s schedule  m move  n unschedule  d due  Esc back to plan",
                        "Tab  s schedule  m move  d due  Esc back",
                        "Tab s m n d Esc",
                    ]
                } else {
                    [
                        "Tab column  s schedule  m move  n unschedule  d due  p plans  Esc",
                        "Tab  s add block  m move  p plans  Esc",
                        "Tab s m d p plans Esc",
                    ]
                },
            };
        } else if self.page == Page::List {
            return Screen {
                view: View::List {
                    selected: self.list_row,
                    rows: self
                        .plans
                        .iter()
                        .map(|plan| {
                            format!(
                                "{}  {}  {}/{}  {}",
                                status(plan.status),
                                escaped(&plan.source),
                                plan.selected,
                                plan.total,
                                plan.id
                            )
                        })
                        .collect(),
                },
                hints: [
                    "↑↓ select  Enter open  r refresh  Esc workbench",
                    "Enter open  r refresh  Esc",
                    "Enter open  r  Esc",
                ],
            };
        } else {
            let plan = self.plan.as_ref().expect("Detail has a plan");
            let undo = plan.status != PlanStatus::Draft;
            let mut lines: Vec<_> = plan
                .issues
                .iter()
                .map(|&s| format!("! Issue  {}", crate::tui::review::issue(plan, s)))
                .collect();
            lines.extend(
                plan.conflicts
                    .iter()
                    .map(|s| format!("! Conflict  {}", crate::tui::review::conflict(plan, s))),
            );
            if self.page == Page::Confirm {
                lines.extend(
                    plan.rows
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.selected)
                        .map(|(i, r)| difference(i, r, undo)),
                );
                (
                    if !self.reviewed.permits(plan) {
                        " Plan changed · Esc to review again "
                    } else if undo {
                        " Undo batch? "
                    } else {
                        " Apply selected changes? "
                    },
                    lines.join("\n\n"),
                    if !self.reviewed.permits(plan) {
                        ["Esc cancel", "Esc", "Esc"]
                    } else if undo {
                        [
                            "Ctrl+Enter / Ctrl+S / y undo batch  Esc cancel  ↑↓ scroll",
                            "y undo  Esc cancel",
                            "y  Esc",
                        ]
                    } else {
                        [
                            "Ctrl+Enter / Ctrl+S / y apply batch  Esc cancel  ↑↓ scroll",
                            "y apply  Esc cancel",
                            "y  Esc",
                        ]
                    },
                )
            } else {
                rows = plan
                    .rows
                    .iter()
                    .map(|r| {
                        format!(
                            "[{}] {}  {}",
                            if r.selected { "x" } else { " " },
                            operation(&r.edit),
                            escaped(&r.title)
                        )
                    })
                    .collect();
                if let Some(row) = plan.rows.get(self.row) {
                    let marker = if row.selected { "" } else { "Skipped · " };
                    lines.insert(0, format!("{marker}{}", difference(self.row, row, undo)));
                }
                let hints = match plan.status {
                    PlanStatus::Draft => [
                        "Space skip  e edit  A append  ←→ plans  Enter review  PgDn details  b board  r reload  Esc",
                        "Space skip  e edit  + add  Enter review  Esc",
                        "Space e + Enter PgDn",
                    ],
                    PlanStatus::Applied => [
                        "u review batch undo  ↑↓ select  PgDn details  b workbench  Esc plans",
                        "u undo  b board  Esc",
                        "u undo  Esc",
                    ],
                    PlanStatus::Undone => {
                        ["↑↓ select  b workbench  Esc plans", "b board  Esc", "Esc"]
                    }
                };
                (
                    match plan.status {
                        PlanStatus::Applied => " Undo preview ",
                        PlanStatus::Undone => " Restored ",
                        PlanStatus::Draft => " Change ",
                    },
                    lines.join("\n\n"),
                    hints,
                )
            }
        };
        Screen {
            view: View::Review {
                rows,
                selected: self.row,
                title,
                text,
                input,
                viewport: &self.viewport,
            },
            hints,
        }
    }
}
