//! One card per visible work item. Geometry follows the dependency graph.
//! Membership, focus and hypothetical dates change paint, never the graph.
use super::*;
pub(super) mod camera;
use camera::Frame;
use chrono::NaiveDate;
use graph::{HEIGHT, Layout, Node};
use mcbtodo_client::model::workspace::Member;
use scopes::{boundary::outlines, sets::reachable};
use std::collections::{BTreeMap, HashSet};

const MARKS: [&str; 3] = ["▲", "■", "◆"];
const INSET: f32 = 30.;
const LIMIT: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Home(Id),
    Today,
    Collection(Id),
}

#[derive(Clone, Default, PartialEq)]
pub(in crate::desk) struct Lens {
    pub(in crate::desk) cameras: [camera::Camera; 2],
    hidden: bool,
    pair: Vec<Group>,
    operation: usize,
    references: bool,
    // Record the work revision so an edit invalidates an old trial.
    trial: Option<(Id, u64, NaiveDate)>,
}

impl Lens {
    fn trial_for(&self, row: &Row, day: NaiveDate) -> bool {
        row.item.status.is_active() && self.trial == Some((row.item.id, row.item.rev, day))
    }
    pub(in crate::desk) fn clear(&mut self) -> bool {
        if self.pair.is_empty() {
            return self.trial.take().is_some();
        }
        self.pair.clear();
        self.references = false;
        self.operation = 0;
        true
    }
    fn toggle(&mut self, key: Group) {
        if self.pair.contains(&key) {
            self.pair.retain(|&g| g != key);
        } else {
            if self.pair.len() == 2 {
                self.pair.remove(0);
            }
            self.pair.push(key);
        }
        self.references = false;
        self.operation = 0;
        self.hidden = false;
    }
    fn accepts(&self, id: Id, groups: &Groups) -> bool {
        let has = |key| groups.get(key).is_some_and(|s| s.contains(&id));
        match &self.pair[..] {
            [a, b] => match self.operation {
                1 => has(a) || has(b),
                2 => has(a) && !has(b),
                3 => has(b) && !has(a),
                _ => has(a) && has(b),
            },
            [a] => has(a),
            _ => true,
        }
    }
}

struct Flow {
    layout: Layout,
    columns: usize,
    cell: [f32; 2],
    local: bool,
    lone: bool,
}

impl Flow {
    fn new(rows: &[Row], focus: &Row, width: f32) -> Self {
        // Use the same DAG ordering and high-degree fallback as the graph.
        // Leave enough space around every card for three inset boundaries.
        let lone = |r: &Row| r.requires.is_empty() && r.dependents.is_empty();
        let isolated = lone(focus);
        let vertical = !isolated && width < 600.;
        let (mut levels, mut local) = if isolated {
            let mut items: Vec<_> = rows
                .iter()
                .enumerate()
                .filter_map(|(i, r)| lone(r).then_some(i))
                .collect();
            items.sort_by_key(|&i| (rows[i].item.home, rows[i].item.id));
            let page = items
                .iter()
                .position(|&i| rows[i].item.id == focus.item.id)
                .unwrap_or(0)
                / LIMIT;
            let count = ((width / 218.) as usize).clamp(1, 5);
            let levels = items[page * LIMIT..]
                .iter()
                .take(LIMIT)
                .copied()
                .collect::<Vec<_>>()
                .chunks(count)
                .map(<[_]>::to_vec)
                .collect();
            (levels, items.len() > LIMIT)
        } else {
            let scaled = if vertical {
                (width - 48.).clamp(0., 529.)
            } else {
                // Allow one extra level when the terminal pair can stack.
                (width * 0.86 + 168.).max(530.)
            };
            let graph = graph::layers(rows, focus, scaled, true);
            (graph.levels, graph.local)
        };
        // Turn a linear tail down beside a fork/join. Only a terminal
        // one-to-one edge can do this without changing the reading order.
        if !isolated && !vertical && !local {
            if let [_, _, .., previous, last] = levels.as_slice()
                && let ([a], [b]) = (previous.as_slice(), last.as_slice())
                && levels.iter().any(|items| items.len() > 1)
                && rows[*b].requires.as_slice() == [rows[*a].item.id]
                && rows[*a].dependents.as_slice() == [rows[*b].item.id]
            {
                let tail = *b;
                levels.pop();
                levels.last_mut().unwrap().push(tail);
            }
            if levels.len() as f32 * 182. + 10. > width {
                let graph = graph::layers(rows, focus, width * 0.86, true);
                levels = graph.levels;
                local = graph.local;
            }
        }
        let down = vertical || isolated;
        let breadth = levels.iter().map(Vec::len).max().unwrap_or(1);
        let (columns, count) = if down {
            (breadth, levels.len())
        } else {
            (levels.len(), breadth)
        };
        let cw = ((width - 10.) / columns as f32).clamp(182., 264.);
        let ch = HEIGHT + INSET * 2. + 32.;
        let mut nodes = vec![];
        for (lane, items) in levels.iter().enumerate() {
            let indent = if isolated {
                0.
            } else {
                (breadth - items.len()) as f32 / 2.
            };
            for (slot, &index) in items.iter().enumerate() {
                let (x, y) = if down {
                    (slot as f32 + indent, lane as f32)
                } else {
                    (lane as f32, slot as f32 + indent)
                };
                nodes.push(Node {
                    index,
                    x: cw * x + INSET,
                    y: ch * y + (ch - HEIGHT) / 2.,
                });
            }
        }
        Self {
            layout: Layout {
                nodes,
                card: cw - INSET * 2.,
                width: cw * columns as f32,
                height: ch * count as f32,
                vertical,
            },
            columns,
            cell: [cw, ch],
            local,
            lone: isolated,
        }
    }

    fn masks(&self, rows: &[Row], groups: &Groups, painted: &[Group]) -> Vec<u8> {
        let [cw, ch] = self.cell;
        let mut bits = vec![0; self.columns * 2 * (self.layout.height / ch).round() as usize];
        for n in &self.layout.nodes {
            // Half cells let a single join sit between two parallel inputs.
            let i = (2. * (n.y - (ch - HEIGHT) / 2.) / ch).round() as usize * self.columns
                + (n.x / cw) as usize;
            for (j, key) in painted.iter().enumerate() {
                if groups[key].contains(&rows[n.index].item.id) {
                    bits[i] |= 1 << j;
                    bits[i + self.columns] |= 1 << j;
                }
            }
        }
        bits
    }
}

type Groups = BTreeMap<Group, HashSet<Id>>;

fn groups<'a>(
    visible: impl Iterator<Item = &'a Row>,
    members: &[Member],
    lens: &Lens,
    day: NaiveDate,
) -> Groups {
    let mut groups = Groups::from([(Group::Today, HashSet::new())]);
    let mut ids = HashSet::new();
    for row in visible {
        let item = &row.item;
        ids.insert(item.id);
        groups
            .entry(Group::Home(item.home))
            .or_default()
            .insert(item.id);
        if row.today || lens.trial_for(row, day) {
            groups.entry(Group::Today).or_default().insert(item.id);
        }
    }
    for m in members {
        if ids.contains(&m.item) {
            groups
                .entry(Group::Collection(m.scope))
                .or_default()
                .insert(m.item);
        }
    }
    // A collection with no direct work can still reference a visible
    // collection. Only offer it if a path actually leads to these cards.
    let mut parents = HashMap::<_, Vec<_>>::new();
    for m in members {
        parents.entry(m.item).or_default().push(m.scope);
    }
    let mut next: Vec<_> = groups
        .keys()
        .filter_map(|g| match g {
            Group::Collection(id) => Some(*id),
            _ => None,
        })
        .collect();
    while let Some(id) = next.pop() {
        for p in parents.remove(&id).into_iter().flatten() {
            if let std::collections::btree_map::Entry::Vacant(e) =
                groups.entry(Group::Collection(p))
            {
                e.insert(HashSet::new());
                next.push(p);
            }
        }
    }
    if lens.references {
        for &key in &lens.pair {
            if let Group::Collection(scope) = key
                && let Some(group) = groups.get_mut(&key)
            {
                group.extend(
                    reachable(scope, members)
                        .into_iter()
                        .filter(|i| ids.contains(i)),
                );
            }
        }
    }
    groups
}

impl Group {
    fn name(self, desk: &Desk) -> String {
        match self {
            Group::Home(id) => format!("归属 · {}", agenda::scope_name(desk, id)),
            Group::Today => "当日待办".into(),
            Group::Collection(id) => format!("收录 · {}", agenda::scope_name(desk, id)),
        }
    }
    fn hint(self, desk: &Desk) -> String {
        match self {
            Group::Home(id) => format!("归属在 {}", scope_caption(desk, id)),
            Group::Today => format!("{} 有时段或截止的未完成工作", desk.view.date),
            Group::Collection(id) => {
                format!("{} 收录的工作，可沿引用展开", scope_caption(desk, id))
            }
        }
    }
}

fn group_order(groups: &Groups, lens: &Lens, visible: usize) -> (Vec<Group>, Vec<Group>) {
    // Give overlapping regions priority over identical whole-flow outlines.
    // The legend still lists all collections. Clicking one pins it.
    let mut keys = groups.keys().copied().collect::<Vec<_>>();
    keys.sort_by_key(|key| {
        let count = groups[key].len();
        (
            count == 0 || count == visible,
            match key {
                Group::Collection(_) => 0,
                Group::Today => 1,
                Group::Home(_) => 2,
            },
            std::cmp::Reverse(count),
        )
    });
    let mut painted = Vec::new();
    for &key in lens.pair.iter().chain(&keys) {
        if painted.len() == 3 {
            break;
        }
        let set = &groups[&key];
        if set.is_empty() || painted.iter().any(|g| groups[g] == *set) {
            continue;
        }
        if set.len() == visible && !painted.is_empty() && !lens.pair.contains(&key) {
            continue;
        }
        painted.push(key);
    }
    painted.sort_by_key(|g| keys.iter().position(|k| k == g));
    (keys, painted)
}

struct Drawing {
    flow: Flow,
    groups: Groups,
    lens: Lens,
    painted: Vec<Group>,
    frame: Frame,
}

impl Drawing {
    fn ink(&self, rank: usize) -> u32 {
        if self.painted.get(rank) == Some(&Group::Today) {
            return colors().amber;
        }
        let non_date = self
            .painted
            .iter()
            .take(rank)
            .filter(|g| **g != Group::Today)
            .count();
        [colors().violet, colors().sky, colors().jade][non_date]
    }
}

impl Workbench {
    fn canvas_change(&mut self, edit: impl FnOnce(&mut Lens), cx: &mut Context<Self>) {
        if self.sending || self.form.is_some() {
            return;
        }
        self.remember();
        edit(&mut self.nav.canvas);
        cx.notify();
    }

    pub(super) fn canvas(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let rows = &self.shown.view.rows;
        let Some(focus) = self.selected().or_else(|| rows.first()) else {
            let mut blank = column()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .child(icon(Icon::Graph, colors().muted))
                .child(title("还没有可展示的工作"))
                .child(caption("在此范围创建工作，或收录已有工作。"));
            if self.page == Page::Board && self.shown.can_write_work() {
                blank = blank.child(
                    primary(button("canvas-add", "新建工作"))
                        .on_click(cx.listener(|app, _, w, cx| app.new_work(w, cx))),
                );
            }
            return blank;
        };
        let mut lens = self.nav.canvas.clone();
        let flow = Flow::new(rows, focus, width);
        let layout = &flow.layout;
        let visible = || layout.nodes.iter().map(|n| &rows[n.index]);
        let members = self
            .room
            .inventory
            .as_ref()
            .filter(|env| env.cursor == self.shown.view.cursor && env.date == self.shown.view.date)
            .map_or(&[][..], |env| env.members.as_slice());
        let groups = groups(visible(), members, &lens, self.shown.view.date);
        lens.pair.retain(|g| groups.contains_key(g));
        let (keys, painted) = group_order(&groups, &lens, layout.nodes.len());

        let frame = Frame::new(self, layout, focus.item.id, true);
        let view = Drawing {
            frame,
            flow,
            groups,
            lens,
            painted,
        };
        let mut plane = self.canvas_regions(&view, cx);
        let layout = &view.flow.layout;
        for n in &layout.nodes {
            plane = plane.child(self.canvas_card(&view, n, cx));
        }
        let field = frame.viewport(
            self,
            div()
                .w(px(layout.width * frame.scale()))
                .h(px(layout.height * frame.scale()))
                .child(graph::links(
                    layout,
                    rows,
                    focus.item.id,
                    view.flow.local,
                    true,
                    frame.scale(),
                ))
                .child(plane),
            cx,
        );
        let (tags, bottom) = self.canvas_legend(&view, &keys, cx);
        let bar = self.canvas_controls(&view, focus, width, cx);
        column()
            .flex_1()
            .overflow_hidden()
            .child(bar)
            .child(field)
            .child(tags)
            .child(bottom)
    }
    fn canvas_controls(
        &self,
        view: &Drawing,
        focus: &Row,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let flow = &view.flow;
        let layout = &flow.layout;
        let rows = &self.shown.view.rows;
        let visible = || layout.nodes.iter().map(|n| &rows[n.index]);
        let lens = &view.lens;
        let trial = visible().find(|r| lens.trial_for(r, self.shown.view.date));
        let trial_to = visible()
            .find(|r| r.item.id == focus.item.id && r.item.status.is_active() && !r.today)
            .or_else(|| {
                visible().find(|r| r.item.status.is_active() && !r.today && r.item.block.is_none())
            });
        let count = layout.nodes.len();
        let context = match (flow.lone, flow.local) {
            (true, true) => "部分无依赖工作",
            (true, false) => "无依赖工作",
            (false, true) => "直接关联",
            (false, false) => "关联工作",
        };
        let mut bar = row()
            .h(px(48.))
            .px_3()
            .flex_none()
            .bg(rgb(colors().panel))
            .border_b_1()
            .border_color(rgb(colors().border))
            .child(
                caption(if (525. ..700.).contains(&width) {
                    format!("{count} 项")
                } else {
                    format!("{context}  {count} 项")
                })
                .truncate()
                .min_w_0()
                .flex_1(),
            );
        if width >= 525. {
            bar = bar.child(view.frame.controls(cx));
        }
        if let Some(r) = trial.or(trial_to) {
            let id = (r.item.id, r.item.rev, self.shown.view.date);
            let next = trial.is_none().then_some(id);
            let label = if trial.is_some() {
                "撤销试排".into()
            } else if width < 700. {
                "试排当日".into()
            } else {
                format!("试排「{}」", r.item.title)
            };
            let tip = format!("仅预览「{}」进入当日待办，不改动日程和依赖", r.item.title);
            bar = bar.child(
                outline("canvas-trial")
                    .max_w(px(210.))
                    .child(div().truncate().child(label))
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.canvas_change(
                            |lens| {
                                lens.trial = next;
                                lens.hidden = false;
                            },
                            cx,
                        )
                    })),
            );
        }
        bar = bar.child(
            control("canvas-show")
                .child(icon(
                    Icon::Scope,
                    if lens.hidden {
                        colors().muted
                    } else {
                        colors().jade
                    },
                ))
                .child(if lens.hidden {
                    "显示边界"
                } else {
                    "隐藏边界"
                })
                .on_click(cx.listener(|app, _, _, cx| {
                    app.canvas_change(|lens| lens.hidden = !lens.hidden, cx)
                })),
        );

        if width < 525. {
            return column().flex_none().child(bar).child(
                row()
                    .bg(rgb(colors().panel))
                    .flex_none()
                    .h(px(38.))
                    .justify_center()
                    .child(view.frame.controls(cx)),
            );
        }
        bar
    }

    fn canvas_regions(&self, view: &Drawing, cx: &mut Context<Self>) -> Div {
        let Drawing {
            flow,
            lens,
            painted,
            groups,
            frame,
        } = view;
        let z = frame.scale();
        let layout = &flow.layout;
        let rows = &self.shown.view.rows;
        let masks = flow.masks(rows, groups, painted);
        let mut order = [0, 1, 2];
        order.sort_by_key(|&i| std::cmp::Reverse(painted.get(i).map_or(0, |k| groups[k].len())));
        let mut plane = div()
            .flex_none()
            .relative()
            .w(px(layout.width * z))
            .h(px(layout.height * z));
        if !lens.hidden {
            plane = plane.child(outlines(
                masks,
                flow.columns,
                flow.cell[1] * z / 2.,
                z,
                order,
                std::array::from_fn(|i| view.ink(i)),
            ));
            // Place each label on a member cell, never over another label.
            let mut occupied = HashSet::new();
            for (rank, &j) in order.iter().enumerate() {
                let Some(&key) = painted.get(j) else { continue };
                let mut choices = layout
                    .nodes
                    .iter()
                    .filter(|n| groups[&key].contains(&rows[n.index].item.id))
                    .collect::<Vec<_>>();
                choices.sort_by_key(|n| (n.y as usize, n.x as usize));
                let Some(node) = choices.into_iter().find(|n| occupied.insert(n.index)) else {
                    continue;
                };
                let short = key.name(&self.shown);
                let color = view.ink(j);
                let hint = key.hint(&self.shown);
                let current = lens.pair.clone();
                plane = plane.child(
                    control(("canvas-label", j))
                        .absolute()
                        .left(px((node.x + 4.) * z))
                        .top(px((node.y - (flow.cell[1] - HEIGHT) / 2.
                            + 9. * rank as f32
                            - 9.)
                            * z))
                        .h(px(26. * z))
                        .px(px(8. * z))
                        .gap(px(6. * z))
                        .line_height(px(17. * z))
                        .max_w(px((layout.card - 8.) * z))
                        .border_1()
                        .border_color(rgb(color))
                        .bg(rgb(colors().panel))
                        .text_color(rgb(color))
                        .text_size(px(12. * z))
                        .child(MARKS[j])
                        .child(
                            div()
                                .truncate()
                                .child(format!("{short}  {}", groups[&key].len())),
                        )
                        .tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.canvas_change(
                                |s| {
                                    s.pair = current.clone();
                                    s.toggle(key)
                                },
                                cx,
                            )
                        })),
                );
            }
        }
        plane
    }

    fn canvas_card(&self, view: &Drawing, n: &Node, cx: &mut Context<Self>) -> Stateful<Div> {
        let Drawing {
            flow,
            lens,
            painted,
            groups,
            frame,
        } = view;
        let z = frame.scale();
        let layout = &flow.layout;
        let rows = &self.shown.view.rows;
        let r = &rows[n.index];
        let id = r.item.id;
        let selected = Some(id) == self.shown.focus;
        let marked = self.nav.marked.iter().position(|&v| v == id);
        let hit = lens.accepts(id, groups);
        let (status, ink) = inspect::status(r);
        let mut head = row().min_w_0().gap(px(4. * z)).child(
            caption(status)
                .text_size(px(13. * z))
                .line_height(px(17. * z))
                .text_color(rgb(ink))
                .flex_1()
                .truncate(),
        );
        if let Some(i) = marked {
            head = head.child(
                mono(format!("{}", i + 1))
                    .text_size(px(13. * z))
                    .text_color(rgb(colors().violet)),
            );
        } else if !lens.hidden {
            for (i, g) in painted.iter().enumerate() {
                if groups[g].contains(&id) {
                    head = head.child(
                        caption(MARKS[i])
                            .text_color(rgb(view.ink(i)))
                            .text_size(px(11. * z)),
                    );
                }
            }
        }
        let trial_here = lens.trial_for(r, self.shown.view.date);
        let time = if trial_here {
            "当日 · 试排".into()
        } else if let Some(block) = r.item.block {
            block
                .start
                .with_timezone(&self.shown.zone)
                .format("%m-%d  %R")
                .to_string()
        } else if let Some(day) = r.item.due {
            format!("{} 截止", day.format("%m-%d"))
        } else {
            "未排期".into()
        };
        let border = if selected {
            colors().jade
        } else if marked.is_some() {
            colors().violet
        } else if hit && !lens.pair.is_empty() {
            colors().sky
        } else {
            colors().border
        };
        let title = r.item.title.clone();
        let active = r.item.status.is_active();
        column()
            .id(format!("canvas-card-{id}"))
            .absolute()
            .left(px(n.x * z))
            .top(px(n.y * z))
            .w(px(layout.card * z))
            .h(px(HEIGHT * z))
            .p(px(12. * z))
            .line_height(px(18. * z))
            .overflow_hidden()
            .justify_between()
            .rounded(px(11. * z))
            .border(px(if selected { 2. * z } else { z }))
            .border_color(rgb(border))
            .bg(rgb(if selected {
                colors().select
            } else {
                colors().card
            }))
            .opacity(if hit || selected || marked.is_some() {
                1.
            } else {
                0.52
            })
            .cursor_pointer()
            .hover(|s| s.bg(rgb(colors().hover)).border_color(rgb(colors().sky)))
            .tooltip(move |w, cx| {
                gpui_kit::component::tooltip::Tooltip::new(title.clone()).build(w, cx)
            })
            .child(head)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15. * z))
                    .truncate()
                    .child(r.item.title.clone()),
            )
            .child(
                mono(time)
                    .text_size(px(12. * z))
                    .text_color(rgb(if trial_here {
                        colors().amber
                    } else {
                        colors().muted
                    })),
            )
            .on_click(cx.listener(move |app, e: &gpui_kit::ClickEvent, w, cx| {
                if app.form.is_some() || app.sending {
                    return;
                }
                if active
                    && app.page == Page::Board
                    && app.shown.can_write_work()
                    && (app.nav.multi || e.modifiers().control)
                {
                    if !app.nav.multi {
                        app.toggle_selection(cx)
                    }
                    app.mark(id, cx);
                } else if e.click_count() == 2 {
                    app.inspect_visible_work(id, w, cx);
                } else {
                    app.follow(id, w, cx);
                }
            }))
    }

    fn canvas_legend(
        &self,
        view: &Drawing,
        keys: &[Group],
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, Stateful<Div>) {
        let Drawing {
            flow,
            lens,
            painted,
            groups,
            ..
        } = view;
        let visible = || {
            flow.layout
                .nodes
                .iter()
                .map(|n| &self.shown.view.rows[n.index])
        };
        let mut tags = row()
            .id("canvas-legend")
            .h(px(48.))
            .px_3()
            .flex_none()
            .border_t_1()
            .border_color(rgb(colors().border))
            .bg(rgb(colors().panel))
            .overflow_x_scroll();
        for (i, &key) in keys.iter().enumerate() {
            let rank = painted
                .iter()
                .position(|&k| k == key)
                .filter(|_| !lens.hidden);
            let tone = rank.map_or(colors().muted, |j| view.ink(j));
            let mut tag = control(("canvas-group", i))
                .max_w(px(202.))
                .text_size(px(13.))
                .text_color(rgb(tone));
            if let Some(k) = lens.pair.iter().position(|&g| g == key) {
                tag = tag
                    .bg(rgb(tone))
                    .text_color(rgb(colors().bg))
                    .child(if k == 0 { "A" } else { "B" });
            } else if let Some(j) = rank {
                tag = tag.child(MARKS[j]);
            }
            let hint = key.hint(&self.shown);
            let current = lens.pair.clone();
            tags = tags.child(
                tag.child(div().truncate().child(key.name(&self.shown)))
                    .child(mono(groups[&key].len().to_string()))
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.canvas_change(
                            |s| {
                                s.pair = current.clone();
                                s.toggle(key);
                            },
                            cx,
                        )
                    })),
            );
        }
        let mut bottom = row()
            .id("canvas-results")
            .min_w_0()
            .h(px(44.))
            .flex_none()
            .bg(rgb(colors().panel))
            .border_t_1()
            .border_color(rgb(colors().rule))
            .px_3()
            .overflow_x_scroll();
        if lens.pair.len() == 2 {
            for (i, name) in ["交集", "并集", "A − B", "B − A"].into_iter().enumerate() {
                let mut b = control(("canvas-op", i)).child(name);
                if i == lens.operation {
                    b = b.bg(rgb(colors().select)).text_color(rgb(colors().sky))
                }
                bottom =
                    bottom.child(b.on_click(cx.listener(move |app, _, _, cx| {
                        app.canvas_change(|s| s.operation = i, cx)
                    })));
            }
        }
        if lens.pair.iter().any(|g| matches!(g, Group::Collection(_))) {
            bottom = bottom.child(
                outline("canvas-reference")
                    .child(if lens.references {
                        "仅直接收录"
                    } else {
                        "沿引用展开"
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.canvas_change(|s| s.references = !s.references, cx)
                    })),
            );
        }
        if lens.pair.is_empty() {
            let hint = if visible().any(|r| lens.trial_for(r, self.shown.view.date)) {
                "试排中，未改动日程或依赖"
            } else if lens.hidden {
                "边界已隐藏"
            } else {
                "点图例比较范围 · 拖动平移 · Ctrl + 滚轮缩放"
            };
            bottom = bottom.child(caption(hint));
        } else {
            let matched = visible()
                .filter(|r| lens.accepts(r.item.id, groups))
                .count();
            bottom = bottom
                .child(caption(format!("图中 {matched} 项")).text_color(rgb(colors().jade)))
                .child(
                    control("canvas-clear")
                        .child(icon(Icon::Close, colors().muted))
                        .child("清除")
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.canvas_change(
                                |s| {
                                    s.clear();
                                },
                                cx,
                            )
                        })),
                );
        }

        (tags, bottom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graph::tests::fixture;

    #[test]
    fn one_card_per_work_and_trial_moves_only_the_day_boundary() {
        let day = NaiveDate::default();
        let mut rows = fixture(5, &[(0, 1), (0, 2), (1, 3), (2, 3)]);
        rows[1].today = true;
        let mut lens = Lens::default();
        let flow = Flow::new(&rows, &rows[3], 940.);
        let before = groups(rows[..4].iter(), &[], &lens, day);
        assert_eq!(flow.layout.nodes.len(), 4);
        assert_eq!(
            flow.layout
                .nodes
                .iter()
                .map(|n| n.index)
                .collect::<HashSet<_>>()
                .len(),
            4
        );
        let (_, keys) = group_order(&before, &lens, 4);
        let bits = flow.masks(&rows, &before, &keys);
        let item = rows[2].item.id;
        lens.trial = Some((item, rows[2].item.rev, day));
        assert_eq!(
            groups(rows[..4].iter(), &[], &lens, day.succ_opt().unwrap()),
            before
        );
        let after = groups(rows[..4].iter(), &[], &lens, day);
        assert_eq!(after[&Group::Today].len(), 2);
        assert_eq!(
            flow.masks(&rows, &after, &keys)
                .iter()
                .zip(&bits)
                .filter(|(a, b)| a != b)
                .count(),
            2
        );
        assert!(!rows[2].today);
        assert!(!rows[3].ready);
        rows[2].item.rev += 1;
        assert_eq!(groups(rows[..4].iter(), &[], &lens, day), before);
        let shifted = Flow::new(&rows, &rows[1], 940.);
        let positions = |f: &Flow| {
            f.layout
                .nodes
                .iter()
                .map(|n| (n.index, n.x, n.y))
                .collect::<Vec<_>>()
        };
        assert_eq!(positions(&flow), positions(&shifted));
    }

    #[test]
    fn a_reference_is_not_direct_membership_and_never_expands_the_visible_slice() {
        let mut rows = fixture(3, &[]);
        rows[0].today = true;
        let [a, b, hidden] = std::array::from_fn(|i| rows[i].item.id);
        let (package, checks) = (Id::from_u128(24), Id::from_u128(25));
        let edges = [
            (package, checks),
            (checks, package),
            (checks, a),
            (checks, hidden),
            (package, b),
        ]
        .map(|(scope, item)| Member { scope, item });
        let mut lens = Lens::default();
        lens.toggle(Group::Collection(package));
        lens.toggle(Group::Today);
        let direct = groups(rows[..2].iter(), &edges, &lens, NaiveDate::default());
        assert!(!lens.accepts(a, &direct));
        assert!(!lens.accepts(b, &direct));
        lens.references = true;
        let refs = groups(rows[..2].iter(), &edges, &lens, NaiveDate::default());
        assert!(lens.accepts(a, &refs));
        assert!(!lens.accepts(b, &refs));
        assert!(refs.values().all(|s| !s.contains(&hidden)));
        lens.operation = 2;
        assert!(!lens.accepts(a, &refs));
        assert!(lens.accepts(b, &refs));
        assert!(lens.clear());
        assert!(!lens.clear());
    }

    #[test]
    fn root_collection_stays_in_legend_while_partial_collections_get_the_outlines() {
        let home = Group::Home(Id::from_u128(20));
        let root = Group::Collection(Id::from_u128(21));
        let checks = Group::Collection(Id::from_u128(22));
        let bundle = Group::Collection(Id::from_u128(23));
        let members = |ids: &[u128]| ids.iter().copied().map(Id::from_u128).collect();
        let groups = Groups::from([
            (home, members(&[1, 2, 4, 5, 6])),
            (root, members(&[1, 2, 3, 4, 5, 6])),
            (checks, members(&[2, 3, 4])),
            (bundle, members(&[5, 6])),
            (Group::Today, members(&[1, 2, 3])),
        ]);
        let mut lens = Lens::default();
        let (legend, painted) = group_order(&groups, &lens, 6);
        assert!(legend.contains(&root));
        assert_eq!(painted, [checks, bundle, Group::Today]);
        lens.toggle(root);
        lens.toggle(home);
        let (_, painted) = group_order(&groups, &lens, 6);
        assert!(painted.contains(&root) && painted.contains(&home));
    }

    #[test]
    fn terminal_pair_stacks_without_reversing_any_arrows() {
        let rows = fixture(6, &[(0, 1), (0, 2), (1, 3), (2, 3), (3, 4), (4, 5)]);
        let flow = Flow::new(&rows, &rows[3], 850.);
        assert_eq!(flow.columns, 4);
        let n = &flow.layout.nodes;
        assert_eq!(n.len(), 6);
        assert_eq!(n[4].x, n[5].x);
        assert!(n[4].y + HEIGHT < n[5].y);
        assert!(n[1].y < n[3].y && n[3].y < n[2].y);
        let joined = fixture(6, &[(0, 1), (0, 2), (1, 3), (2, 3), (3, 4), (4, 5), (2, 5)]);
        assert_eq!(Flow::new(&joined, &joined[3], 1120.).columns, 5);
    }

    #[test]
    fn focused_card_survives_bounded_high_degree_and_unconnected_views() {
        for edges in [vec![], (0..99).map(|i| (i, 99)).collect()] {
            let rows = fixture(100, &edges);
            for w in [320., 485., 800., 1210.] {
                let f = Flow::new(&rows, &rows[99], w);
                assert!(f.local && f.layout.nodes.len() <= LIMIT);
                assert!(f.layout.nodes.iter().any(|n| n.index == 99));
                assert!(f.layout.width <= w);
            }
        }
    }
}
