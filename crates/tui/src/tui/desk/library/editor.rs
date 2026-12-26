//! The editor holds the original Markdown, including whitespace. Escaping
//! applies only to the terminal projection, never the submitted revision.
use super::*;
use crate::tui::review::wrapped_lines;

pub(super) struct Editor {
    pub(super) text: String,
    cursor: usize,
}

impl Editor {
    pub(super) fn new(text: String) -> Self {
        Self {
            cursor: text.len(),
            text,
        }
    }

    pub(super) fn insert(&mut self, text: &str) {
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
    }

    fn line_bounds(&self) -> (usize, usize) {
        let first = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        let last = self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i);
        (first, last)
    }

    fn vertical(&mut self, down: bool) {
        let (first, last) = self.line_bounds();
        let next = if down {
            if last == self.text.len() {
                return;
            }
            last + 1
        } else {
            if first == 0 {
                return;
            }
            self.text[..first - 1].rfind('\n').map_or(0, |i| i + 1)
        };
        let col = self.text[first..self.cursor].chars().count();
        self.cursor = next
            + self.text[next..]
                .chars()
                .take(col)
                .take_while(|&ch| ch != '\n')
                .map(char::len_utf8)
                .sum::<usize>();
    }

    pub(super) fn key(&mut self, key: KeyEvent) {
        use KeyCode::*;
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let prev = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = self.cursor
            + self.text[self.cursor..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        match key.code {
            Home => self.cursor = if control { 0 } else { self.line_bounds().0 },
            End => {
                self.cursor = if control {
                    self.text.len()
                } else {
                    self.line_bounds().1
                }
            }
            Left => self.cursor = prev,
            Right => self.cursor = next,
            Up => self.vertical(false),
            Down => self.vertical(true),
            Backspace => {
                self.text.drain(prev..self.cursor);
                self.cursor = prev;
            }
            Delete => {
                self.text.drain(self.cursor..next);
            }
            Enter => self.insert("\n"),
            Tab => self.insert("\t"),
            Char(ch)
                if !ch.is_control() && !control && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.insert(ch.encode_utf8(&mut [0; 4]));
            }
            _ => {}
        }
    }

    pub(super) fn draw(&self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        if area.is_empty() {
            return;
        }
        let (first, last) = self.line_bounds();
        let w = usize::from(area.width);
        let h = usize::from(area.height);
        let mut rows = Vec::new();
        if first > 0 {
            let previous: Vec<_> = self.text[..first - 1].rsplit('\n').take(h).collect();
            for row in previous.into_iter().rev() {
                rows.extend(wrapped_lines(&escaped(row), w));
            }
        }
        let mut y = rows.len();
        let prefix = escaped(&self.text[first..self.cursor]);
        let mut iter = wrapped_lines(&prefix, w);
        let mut x = iter.next_back().map_or(0, |s| Line::raw(s).width());
        y += iter.count();
        let next = self.text[self.cursor..last]
            .chars()
            .next()
            .map_or(1, |ch| Line::raw(ch.to_string()).width());
        if x + next > w {
            x = 0;
            y += 1;
        }
        rows.extend(wrapped_lines(&escaped(&self.text[first..last]), w));
        if y == rows.len() {
            rows.push(String::new());
        }
        if last < self.text.len() {
            for row in self.text[last + 1..].split('\n').take(h) {
                rows.extend(wrapped_lines(&escaped(row), w));
            }
        }
        let start = y.saturating_sub(h / 2).min(rows.len().saturating_sub(h));
        let lines: Vec<_> = rows
            .into_iter()
            .skip(start)
            .take(h)
            .map(Line::raw)
            .collect();
        frame.render_widget(Paragraph::new(lines).style(theme.secondary()), area);
        frame.set_cursor_position((
            area.x + (x as u16).min(area.width - 1),
            area.y + (y - start) as u16,
        ));
    }
}

/// Read-only selection over the exact saved revision. Use character movement
/// shared with the editor and show the resulting single-line title throughout.
pub(super) struct Excerpt {
    source: Editor,
    anchor: Option<usize>,
    purpose: Option<manage::Purpose>,
}
impl Excerpt {
    pub(super) fn new(s: &Snapshot, line: usize) -> Result<Self> {
        let doc = s
            .inventory
            .resources
            .iter()
            .find(|r| Some(r.id) == s.id())
            .context("请先打开已保存的文档")?;
        let cursor = s.body.split_inclusive('\n').take(line).map(str::len).sum();
        Ok(Self {
            source: Editor {
                text: s.body.clone(),
                cursor,
            },
            anchor: None,
            purpose: (s.editable() && doc.home == s.scope && doc.media == "text/markdown")
                .then_some(manage::Purpose::Extract {
                    id: doc.id,
                    revision: doc.revision,
                }),
        })
    }

    pub(super) fn selected(&self) -> &str {
        let cursor = self.source.cursor;
        let (start, end) = self.anchor.map_or_else(
            || self.source.line_bounds(),
            |start| (start.min(cursor), start.max(cursor)),
        );
        &self.source.text[start..end]
    }

    fn title(&self) -> String {
        self.selected()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(super) fn key(&mut self, event: Event) -> Result<Option<(manage::Purpose, String)>> {
        use KeyCode::*;
        let Event::Key(mut key) = event else {
            return Ok(None);
        };
        match key.code {
            Char(' ') if key.kind == KeyEventKind::Press => {
                self.anchor = if self.anchor.is_none() {
                    Some(self.source.cursor)
                } else {
                    None
                }
            }
            Enter if key.kind == KeyEventKind::Press => {
                let title = self.title();
                ensure!(!title.is_empty(), "请先选中文字");
                return Ok(Some((
                    self.purpose.context("当前原文仅支持复制选段")?,
                    title,
                )));
            }
            Left | Right | Up | Down | Home | End | Char('h' | 'j' | 'k' | 'l') => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.anchor.get_or_insert(self.source.cursor);
                }
                key.code = match key.code {
                    Char('h') => Left,
                    Char('j') => Down,
                    Char('k') => Up,
                    Char('l') => Right,
                    c => c,
                };
                self.source.key(key);
            }
            _ => {}
        }
        Ok(None)
    }

    pub(super) fn draw(&self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        let [header, body, preview] = Layout::vertical([Length(1), Min(1), Length(1)]).areas(area);
        let line = 1 + self.source.text[..self.source.cursor]
            .bytes()
            .filter(|&b| b == b'\n')
            .count();
        let mark = if self.anchor.is_some() {
            "选段中 · 空格取消标记"
        } else {
            "当前行 · 空格开始选段"
        };
        let label = if self.purpose.is_some() {
            "提取工作"
        } else {
            "复制选段"
        };
        frame.render_widget(
            Span::styled(format!(" {label} · 第 {line} 行 · {mark}"), theme.accent()),
            header,
        );
        frame.render_widget(
            Span::styled(
                format!(
                    " {}  {}",
                    if self.purpose.is_some() {
                        "标题"
                    } else {
                        "选文"
                    },
                    escaped(&self.title())
                ),
                theme.selected(),
            ),
            preview,
        );
        self.source.draw(frame, body, theme);
    }
}
