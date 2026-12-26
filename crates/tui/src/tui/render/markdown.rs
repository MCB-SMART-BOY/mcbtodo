use super::*;
use crate::tui::markdown::{Body, Panel};

pub(super) fn draw(frame: &mut Frame<'_>, area: Rect, panel: &Panel<'_>, theme: Theme) {
    use Constraint::*;
    let [title, body, notice, hint] = Layout::vertical([
        Length(1),
        Min(1),
        Length(u16::from(!panel.notice.is_empty())),
        Length(1),
    ])
    .areas(area);
    frame.render_widget(Span::styled(panel.heading.as_str(), theme.title()), title);
    frame.render_widget(Span::styled(panel.notice.as_str(), theme.warning()), notice);
    frame.render_widget(Span::styled(panel.tip, theme.secondary()), hint);
    match &panel.body {
        Body::Text(view, text) => view.draw(frame, body, "", text, theme),
        Body::Form { fields, active } => {
            for (i, ((name, value), r)) in fields.iter().zip(body.rows()).enumerate() {
                let current = i == *active;
                let mut line = Line::raw(format!(
                    "{} {name}  {value}{}",
                    if current { "›" } else { " " },
                    if current { "▏" } else { "" }
                ));
                if current {
                    line = line.style(theme.focus());
                }
                if line.width() > usize::from(r.width) {
                    line = line.right_aligned();
                }
                frame.render_widget(line, r);
            }
        }
        Body::List {
            query,
            lines,
            selected,
        } => {
            let [filter, rows] =
                Layout::vertical([Length(u16::from(query.is_some())), Min(1)]).areas(body);
            if let Some(q) = query {
                let mut line = Line::styled(format!("› {q}▏"), theme.accent());
                if line.width() > usize::from(filter.width) {
                    line = line.right_aligned();
                }
                frame.render_widget(line, filter);
            }
            let items = lines
                .iter()
                .map(|s| ListItem::new(s.as_str()))
                .collect::<Vec<_>>();
            if items.is_empty() {
                frame.render_widget("没有匹配的工作", rows);
            } else {
                let list = List::new(items)
                    .highlight_symbol("› ")
                    .highlight_style(theme.focus());
                frame.render_stateful_widget(
                    list,
                    rows,
                    &mut ListState::default().with_selected(Some(*selected)),
                );
            }
        }
    }
}
