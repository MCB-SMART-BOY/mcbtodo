//! Collapse overlap per time cell before laying out text. A newly visible
//! appointment always starts a new card, even inside a longer appointment.
use super::*;
use crate::tui::review::wrapped_lines;

// The same line boundaries drive clock labels, hit testing and painted
// cards. Project explicit zoom levels over the grid's actual body height.
#[derive(Clone, Copy)]
pub(super) struct Timeline {
    selected: NaiveDate,
    focus: Option<Id>,
    zoom: u16,
    pub(super) height: u16,
    origin: u16,
    span: u16,
    length: u16,
    manual: bool,
}
impl Timeline {
    pub(super) fn minute(self, row: usize) -> u16 {
        let tick = if self.span / self.height >= 5 { 5 } else { 1 };
        let elapsed = (u32::from(self.span) * row as u32 / u32::from(self.height)) as u16;
        self.origin.saturating_add(elapsed / tick * tick)
    }
}

impl Mouse {
    pub(super) fn scroll(&self, later: bool) {
        if let Some(mut axis) = self.timeline.get() {
            let max = axis.length.saturating_sub(axis.span);
            axis.origin = if later {
                axis.origin.saturating_add(60).min(max)
            } else {
                axis.origin.saturating_sub(60)
            };
            axis.manual = true;
            self.timeline.set(Some(axis));
        }
    }
}

impl Grid<'_> {
    pub(super) fn timeline(&self, days: &[Day<'_>], height: u16) -> Timeline {
        let zoom = self.mouse.settings.zoom();
        let length = days
            .iter()
            .filter_map(|day| day.bounds)
            .map(|(a, b)| (b - a).num_minutes() as u16)
            .max()
            .unwrap_or(1440)
            .max(1440);
        let (mut origin, span) = if zoom == 0 {
            let (origin, step) = scale(days, height);
            (origin, step.saturating_mul(height))
        } else {
            let span = zoom * 60;
            let mut anchor = self.mouse.settings.hours().start as u16;
            if let Some(day) = days.iter().find(|day| day.date == self.selected)
                && let Some((from, _)) = day.bounds
                && let Some(slot) = day
                    .entries
                    .iter()
                    .find(|e| {
                        Some(e.row.item.id) == self.focus && e.original == self.selected_block
                    })
                    .and_then(|e| e.slot)
            {
                let (start, end) = minutes(from, slot);
                if end < anchor || start >= anchor + span {
                    anchor = (start / 60).saturating_sub(1) * 60;
                }
            }
            (anchor, span)
        };
        let old = self.mouse.timeline.get().filter(|v| {
            v.manual && v.selected == self.selected && v.focus == self.focus && v.zoom == zoom
        });
        if let Some(v) = old {
            origin = v.origin;
        }
        let timeline = Timeline {
            selected: self.selected,
            focus: self.focus,
            zoom,
            origin: origin.min(length.saturating_sub(span)),
            span,
            height: height.min(span),
            length,
            manual: old.is_some(),
        };
        self.mouse.timeline.set(Some(timeline));
        timeline
    }
}

struct Card<'a> {
    area: Rect,
    grip: Option<Target>,
    entry: &'a Entry<'a>,
    time: String,
    // A shared axis cannot label both copies of a repeated hour, nor the
    // precise start when the grid has been scaled to longer intervals.
    needs_time: bool,
    folded: usize,
}

impl Grid<'_> {
    pub(super) fn appointments(
        &self,
        frame: &mut Frame<'_>,
        day: &Day<'_>,
        lines: impl Iterator<Item = Rect>,
        timeline: Timeline,
    ) {
        let Some((from, to)) = day.bounds else {
            return;
        };
        let length = (to - from).num_minutes() as u16;
        let mut cards: Vec<Card<'_>> = Vec::new();
        for (j, line) in lines.take(usize::from(timeline.height)).enumerate() {
            let minute = timeline.minute(j);
            let step = timeline.minute(j + 1) - minute;
            if minute >= length {
                break;
            }
            // This rule stays outside the card fill, separating dates
            // even on terminals with a monochrome palette.
            let rule = if minute.is_multiple_of(60) {
                "┊"
            } else {
                "·"
            };
            frame.render_widget(Span::styled(rule, Style::new().fg(self.theme.border)), line);
            let area = Rect::new(line.x + 1, line.y, line.width - 1, 1);
            let mut count = 0;
            let event = day
                .entries
                .iter()
                .filter_map(|entry| {
                    let slot = entry.slot?;
                    let (start, end) = minutes(from, slot);
                    if start >= minute + step || end < minute {
                        return None;
                    }
                    count += 1;
                    Some((entry, slot, start))
                })
                .min_by_key(|(entry, _, start)| {
                    (
                        *start < minute,
                        Some(entry.row.item.id) != self.focus,
                        entry.original != self.selected_block,
                    )
                });
            let instant = from + chrono::TimeDelta::minutes(minute.into());
            self.mouse.register(
                area,
                Target::Slot(
                    day.date,
                    instant,
                    event.and_then(|(e, _, _)| Some((e.row.item.id, e.original?))),
                ),
            );
            if let Some((entry, slot, start)) = event {
                let item = &entry.row.item;
                let Some(original) = entry.original else {
                    continue;
                };
                let grip = (self.editable
                    && item.status.is_active()
                    && original.end == slot.end
                    && slot.end <= instant + chrono::TimeDelta::minutes(step.into()))
                .then_some(Target::End(day.date, instant, item.id, original));
                if let Some(card) = cards.last_mut()
                    && card.entry.index == entry.index
                    && card.entry.original == entry.original
                    && card.area.bottom() == area.y
                {
                    card.area.height += 1;
                    card.grip = grip;
                } else {
                    cards.push(Card {
                        area,
                        grip,
                        entry,
                        time: clock(slot.start, self.zone),
                        needs_time: length != 1440 || start != minute,
                        folded: count - 1,
                    });
                }
            } else if length != 1440 {
                frame.render_widget(
                    Span::styled(clock(instant, self.zone), self.theme.muted()),
                    area,
                );
            }
        }
        for card in cards {
            self.week_card(frame, card);
        }
    }

    fn week_card(&self, frame: &mut Frame<'_>, card: Card<'_>) {
        let Card {
            area,
            grip,
            entry,
            time,
            needs_time,
            folded,
        } = card;
        let (marker, style) = self.card_label(entry);
        let mut width = area.width;
        if folded > 0 {
            let more = format!("+{folded}");
            let n = more.len() as u16;
            if n + 3 <= width {
                width -= n;
                frame.render_widget(
                    Span::styled(more, self.theme.accent()),
                    Rect::new(area.x + width, area.y, n, 1),
                );
            }
        }
        let title = escaped(&entry.row.item.title);
        let time_width = Span::raw(&time).width() as u16;
        if area.height == 1 {
            let mut label = Rect { width, ..area };
            if needs_time && time_width + 4 <= width {
                frame.render_widget(Span::styled(time, self.theme.accent()), label);
                label.x += time_width + 1;
                label.width -= time_width + 1;
            }
            frame.render_widget(Span::styled(format!("{marker}{title}"), style), label);
            self.owner_mark(frame, label, entry);
        } else {
            // A start on the labelled grid line can yield its second row
            // to a long title. Otherwise always reserve a row for the clock.
            let limit = area.height - u16::from(needs_time);
            let mut parts = wrapped_lines(&title, usize::from(width - 1)).take(limit.into());
            let mut stamp = Some(time);
            for (i, line) in area.rows().enumerate() {
                let prefix = if i == 0 { marker } else { "│" };
                let (text, ink) = if let Some(text) = parts.next() {
                    (text, style)
                } else {
                    (
                        stamp.take().unwrap_or_default(),
                        Style::new().fg(self.theme.text_muted),
                    )
                };
                frame.render_widget(Span::styled(format!("{prefix}{text}"), ink), line);
            }
            self.owner_mark(frame, area, entry);
        }
        // A terminal may reserve Shift+drag for text selection. Provide
        // a second grip only at the actual end, never over a wide title.
        if let Some(handle) = grip {
            let x = area.right() - 1;
            let y = area.bottom() - 1;
            let buf = frame.buffer_mut();
            if buf[(x - 1, y)].symbol() == " " && buf[(x, y)].symbol() == " " {
                let grip = Rect::new(x, y, 1, 1);
                frame.render_widget(Span::styled("↕", self.theme.muted()), grip);
                self.mouse.register(grip, handle);
            }
        }
        // Apply the surface last, including the clock, folded count and
        // trailing cells that a wide glyph resets when it is written.
        let fill = if Some(entry.row.item.id) == self.focus {
            self.theme.selected()
        } else {
            Style::new().bg(self.theme.surface_active)
        };
        frame.buffer_mut().set_style(area, fill);
    }
}
