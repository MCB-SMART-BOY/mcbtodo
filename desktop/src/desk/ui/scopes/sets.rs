//! Membership only. Neither home ancestry nor dependencies imply membership.
use super::*;
use directory::label;

pub(super) fn group_inks() -> [u32; 4] {
    [colors().jade, colors().amber, colors().violet, colors().sky]
}
pub(super) const MARK: [&str; 4] = ["■", "◆", "▲", "⬟"];
const LETTER: [&str; 4] = ["A", "B", "C", "D"];
type Set = BTreeSet<Id>;
type Table = [Set; 4];
#[derive(Default)]
pub(super) struct Lens {
    scopes: [Option<Id>; 4],
    pub trial: Option<Id>,
    pub pair: (usize, usize),
    op: usize,
    exact: bool,
    grouped: bool,
    expanded: Option<u8>,
    pub detail: bool,
    pub selected: Option<Id>,
    recursive: bool,
}
fn members(env: &Environment, s: Option<Id>) -> Set {
    env.members
        .iter()
        .filter(|m| Some(m.scope) == s)
        .map(|m| m.item)
        .collect()
}
pub(in crate::desk::ui) fn reachable(
    start: Id,
    edges: &[mcbtodo_client::model::workspace::Member],
) -> Set {
    let mut links = BTreeMap::<_, Vec<_>>::new();
    for m in edges {
        links.entry(m.scope).or_default().push(m.item);
    }
    let mut out = Set::new();
    let mut next = vec![start];
    while let Some(s) = next.pop() {
        if let Some(children) = links.remove(&s) {
            for id in children {
                if out.insert(id) {
                    next.push(id)
                }
            }
        }
    }
    out
}
pub(super) fn bits(t: &Table, id: Id) -> u8 {
    t.iter()
        .enumerate()
        .fold(0, |m, (n, s)| m | ((s.contains(&id) as u8) << n))
}
fn union(t: &Table, n: usize) -> Set {
    t[..n].iter().flatten().copied().collect()
}
fn compare(t: &Table, (a, b): (usize, usize), op: usize, exact: bool) -> Set {
    match op {
        1 => &t[a] | &t[b],
        2 => &t[a] - &t[b],
        3 => &t[b] - &t[a],
        _ => t[a]
            .intersection(&t[b])
            .copied()
            .filter(|&id| !exact || bits(t, id) & 7 == (1 << a | 1 << b))
            .collect(),
    }
}
impl Lens {
    pub(super) fn bind(&mut self, env: &Environment, scope: Id) {
        if self.pair.0 == self.pair.1 {
            self.pair = (0, 1)
        }
        let mut choices = env.scopes.iter().map(|s| s.id).collect::<Vec<_>>();
        let mut counts = HashMap::<Id, usize>::new();
        let work = env.items.iter().map(|w| w.id).collect::<Set>();
        for m in &env.members {
            if work.contains(&m.item) {
                *counts.entry(m.scope).or_default() += 1;
            }
        }
        choices.sort_by_key(|id| {
            (
                std::cmp::Reverse(counts.get(id).copied().unwrap_or_default()),
                *id != scope,
            )
        });
        for n in [0, 2, 3] {
            if !self.scopes[n].is_some_and(|s| choices.contains(&s)) {
                self.scopes[n] = choices
                    .iter()
                    .find(|s| !self.scopes.contains(&Some(**s)))
                    .copied();
            }
        }
        if self
            .selected
            .is_some_and(|id| !union(&self.table(env), 4).contains(&id))
        {
            self.selected = None;
            self.detail = false
        }
    }
    pub(super) fn dense(&self, e: &Environment) -> bool {
        union(&self.table(e), 3).len() > 36
    }
    fn cycle(&mut self, n: usize, e: &Environment) {
        let len = e.scopes.len();
        if len == 0 {
            return;
        }
        let start = e
            .scopes
            .iter()
            .position(|s| Some(s.id) == self.scopes[n])
            .map_or(0, |i| i + 1);
        let next = e.scopes[start % len].id;
        if let Some(i) = self.scopes.iter().position(|s| *s == Some(next)) {
            self.scopes.swap(n, i)
        } else {
            self.scopes[n] = Some(next);
        }
        self.trial = None;
        self.detail = false;
        self.selected = None;
    }
    fn name(&self, n: usize, e: &Environment) -> String {
        if n == 1 {
            "今日待办".into()
        } else {
            self.scopes[n].map_or_else(|| "未选择".into(), |id| label(e, id))
        }
    }
    fn table(&self, e: &Environment) -> Table {
        let mut t = std::array::from_fn(|i| {
            if i == 1 {
                e.today.clone()
            } else {
                members(e, self.scopes[i])
            }
        });
        t[1].extend(self.trial);
        t
    }
    fn refs(&self, env: &Environment) -> Set {
        if self.recursive
            && let Some(s) = self.scopes[3]
        {
            reachable(s, &env.members)
        } else {
            members(env, self.scopes[3])
        }
    }
    fn ids(&self, e: &Environment, tab: Tab) -> Vec<Id> {
        let t = self.table(e);
        if tab == Tab::Boundary {
            return boundary::slots(e, &t).into_iter().flatten().collect();
        }
        if tab == Tab::References {
            return self.refs(e).into_iter().collect();
        }
        union(&t, 4).into_iter().collect()
    }
    pub(super) fn step(&mut self, e: &Environment, tab: Tab, n: isize) {
        let ids = self.ids(e, tab);
        let index = self
            .selected
            .and_then(|id| ids.iter().position(|v| *v == id))
            .map_or(0, |i| i.saturating_add_signed(n).min(ids.len() - 1));
        self.selected = ids.get(index).copied();
    }
    fn candidate(&self, env: &Environment) -> Option<Id> {
        let active = |id| {
            !env.today.contains(&id) && env.items.iter().any(|i| i.id == id && i.status.is_active())
        };
        self.trial
            .or_else(|| self.selected.filter(|id| active(*id)))
            .or_else(|| {
                [2, 0]
                    .into_iter()
                    .flat_map(|n| members(env, self.scopes[n]))
                    .find(|id| active(*id))
            })
    }
}
fn segment(id: impl Into<ElementId>, name: impl Into<String>, active: bool) -> Stateful<Div> {
    control(id)
        .rounded_sm()
        .border_1()
        .border_color(rgb(if active {
            colors().blue
        } else {
            colors().border
        }))
        .text_color(rgb(if active { colors().blue } else { colors().text }))
        .bg(rgb(if active { colors().select } else { colors().bg }))
        .child(name.into())
}
pub(super) fn moment(d: &Desk, e: &Environment, id: Id) -> String {
    if let Some(i) = e.items.iter().find(|i| i.id == id) {
        if !i.status.is_active() {
            return "已完成".into();
        }
        if let Some(b) = i.block {
            let local = b.start.with_timezone(&d.zone);
            let day = if local.date_naive() == e.date {
                "今天".into()
            } else {
                local.format("%m-%d").to_string()
            };
            return format!("{day}  {}", local.format("%H:%M"));
        }
        if let Some(day) = i.due {
            return format!("{} 截止", day.format("%m-%d"));
        }
        return "未排期".into();
    }
    if e.scopes.iter().any(|s| s.id == id) {
        "集合对象".into()
    } else {
        "资源".into()
    }
}
impl Workbench {
    pub(super) fn query_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(env) = &self.room.inventory else {
            return;
        };
        let lens = &mut self.room.sets;
        match key {
            "h" | "l" => {
                lens.op = (lens.op + if key == "h" { 3 } else { 1 }) % 4;
                lens.detail = false;
            }
            "space" if self.room.tab == Tab::References => lens.recursive = !lens.recursive,
            "space" => {
                lens.trial = if lens.trial.is_some() {
                    None
                } else {
                    lens.candidate(env)
                }
            }
            "enter" | "g" => {
                if let Some(id) = lens
                    .selected
                    .or_else(|| lens.ids(env, self.room.tab).first().copied())
                {
                    if env.items.iter().any(|i| i.id == id) {
                        self.open_item(id, key == "g", w, cx)
                    } else {
                        self.room.home();
                        self.read_object(id, w, cx);
                    }
                }
            }
            _ => {}
        }
    }
    pub(super) fn trial_control(&self, e: &Environment, cx: &mut Context<Self>) -> Div {
        let lens = &self.room.sets;
        let mut line = row();
        if self.room.tab != Tab::References
            && let Some(id) = lens.candidate(e)
        {
            line = line.child(
                outline("trial")
                    .max_w(px(300.))
                    .child(icon(
                        if lens.trial.is_some() {
                            Icon::Undo
                        } else {
                            Icon::Plus
                        },
                        colors().amber,
                    ))
                    .child(div().truncate().child(if lens.trial.is_some() {
                        "取消试排".into()
                    } else {
                        format!("试排「{}」到今天", label(e, id))
                    }))
                    .on_click(cx.listener(|a, _, w, cx| a.scope_key("space", w, cx))),
            );
        }
        line
    }
    pub(super) fn pick_member(&mut self, id: Id, cx: &mut Context<Self>) {
        self.room.sets.detail = true;
        self.room.sets.selected = Some(id);
        cx.notify();
    }
    fn side(
        &self,
        e: &Environment,
        t: &Table,
        result: &Set,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = &self.room.sets;
        let refs = self.room.tab == Tab::References;
        let mut side = column()
            .flex_1()
            .px_4()
            .py_3()
            .bg(rgb(colors().panel))
            .gap_3()
            .id("scope-inspect")
            .overflow_y_scroll();
        if p.detail
            && let Some(id) = p.selected
        {
            side = side
                .child(
                    row().flex_none().child(title("对象详情").flex_1()).child(
                        control("return-query")
                            .child("‹ 返回")
                            .on_click(cx.listener(|a, _, _, cx| {
                                a.room.sets.detail = false;
                                cx.notify()
                            })),
                    ),
                )
                .child(mono(format!("#{}", boundary::tag(id))).text_color(rgb(colors().blue)))
                .child(title(label(e, id)))
                .child(caption(moment(&self.shown, e, id)));
            if let Some(i) = e.items.iter().find(|i| i.id == id) {
                side = side
                    .child(caption("项目层级"))
                    .child(scope_caption(&self.shown, i.home));
                let pre = e
                    .relations
                    .iter()
                    .filter(|r| r.source == id && r.kind == RelationKind::Requires);
                for r in pre {
                    let target = r.target;
                    side = side.child(
                        control(format!("pre-{target}"))
                            .child(format!("前置   {}", label(e, target)))
                            .on_click(cx.listener(move |a, _, _, cx| a.pick_member(target, cx))),
                    );
                }
            }
            side = side.child(caption("直接属于"));
            for n in 0..4 {
                if t[n].contains(&id) {
                    side = side.child(div().text_color(rgb(group_inks()[n])).child(format!(
                        "{}   {}   {}",
                        MARK[n],
                        LETTER[n],
                        p.name(n, e)
                    )))
                }
            }
            return side.child(
                row()
                    .flex_wrap()
                    .child(
                        primary(control("inspect-selected").child("打开对象"))
                            .on_click(cx.listener(|a, _, w, cx| a.scope_key("enter", w, cx))),
                    )
                    .child(
                        outline("graph-selected")
                            .child("关系图")
                            .on_click(cx.listener(|a, _, w, cx| a.scope_key("g", w, cx))),
                    ),
            );
        }
        let expr = if refs {
            side = side
                .child(title("查看集合引用"))
                .child(caption("成员范围"))
                .child(
                    row().flex_none().children(
                        ["直接成员", "递归可达"]
                            .into_iter()
                            .enumerate()
                            .map(|(i, s)| {
                                segment(("reach", i), s, p.recursive == (i == 1))
                                    .flex_1()
                                    .on_click(cx.listener(move |a, _, _, cx| {
                                        a.room.sets.recursive = i == 1;
                                        cx.notify()
                                    }))
                            }),
                    ),
                );
            if p.recursive {
                "reachable(D)"
            } else {
                "members(D)"
            }
            .to_owned()
        } else {
            let (a, b) = p.pair;
            let (x, y) = (LETTER[a], LETTER[b]);
            let mut pairs = row().flex_none().flex_wrap();
            for (i, j) in [(0, 1), (0, 2), (1, 2), (2, 3), (0, 3), (1, 3)] {
                if j == 3 && self.room.tab != Tab::Matrix {
                    continue;
                }
                pairs = pairs.child(
                    segment(
                        ("pair", i * 4 + j),
                        format!("{} · {}", LETTER[i], LETTER[j]),
                        p.pair == (i, j),
                    )
                    .w(px(80.))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.room.sets.pair = (i, j);
                        app.room.sets.exact = false;
                        cx.notify()
                    })),
                );
            }
            let mut ops = row().flex_none().flex_wrap().gap_1();
            for (i, name) in [
                "交集".into(),
                "并集".into(),
                format!("{x}−{y}"),
                format!("{y}−{x}"),
            ]
            .into_iter()
            .enumerate()
            {
                ops = ops.child(segment(("op", i), name, p.op == i).flex_1().on_click(
                    cx.listener(move |app, _, _, cx| {
                        app.room.sets.op = i;
                        cx.notify()
                    }),
                ));
            }
            side = side
                .child(
                    row()
                        .flex_none()
                        .child(title("集合运算").flex_1())
                        .child(caption("按直接成员")),
                )
                .child(caption("对照集合"))
                .child(pairs)
                .child(caption("运算"))
                .child(ops);
            if b < 3 && p.op == 0 {
                side = side.child(
                    control("exclude")
                        .child(if p.exact { "☑" } else { "□" })
                        .child(format!("排除也属于 {} 的对象", LETTER[3 - a - b]))
                        .on_click(cx.listener(|a, _, _, cx| {
                            a.room.sets.exact = !a.room.sets.exact;
                            cx.notify()
                        })),
                );
            }
            match p.op {
                1 => format!("{x} ∪ {y}"),
                2 => format!("{x} ∖ {y}"),
                3 => format!("{y} ∖ {x}"),
                _ if p.exact && b < 3 => format!("({x} ∩ {y}) ∖ {}", LETTER[3 - a - b]),
                _ => format!("{x} ∩ {y}"),
            }
        };
        side = side.child(
            row()
                .flex_none()
                .border_t_1()
                .border_color(rgb(colors().border))
                .pt_3()
                .child(title(expr).text_color(rgb(colors().blue)).flex_1())
                .child(caption(format!("{} 个对象", result.len()))),
        );
        for &id in result {
            side = side.child(
                row()
                    .flex_none()
                    .id(format!("result-{id}"))
                    .min_h(px(32.))
                    .gap_1()
                    .hover(|s| s.bg(rgb(colors().hover)))
                    .cursor_pointer()
                    .child(div().truncate().flex_1().child(label(e, id)))
                    .child(caption(moment(&self.shown, e, id)))
                    .on_click(cx.listener(move |a, _, _, cx| a.pick_member(id, cx))),
            );
        }
        if refs {
            side = side.child(caption(
                "沿收录逐层展开。遇到已访问的对象停止，保留集合本身。",
            ));
        } else {
            let (a, b) = p.pair;
            let relation = if t[a] == t[b] {
                "成员相同，身份独立".into()
            } else if t[a].is_subset(&t[b]) {
                format!("{} ⊂ {}", LETTER[a], LETTER[b])
            } else if t[b].is_subset(&t[a]) {
                format!("{} ⊂ {}", LETTER[b], LETTER[a])
            } else {
                format!(
                    "共有 {} 项，并集 {} 项",
                    t[a].intersection(&t[b]).count(),
                    t[a].union(&t[b]).count()
                )
            };
            side = side.child(caption(relation));
            if p.trial.is_some() {
                side = side
                    .child(caption("试排仅用于对照，未写入日程。").text_color(rgb(colors().amber)))
            }
        }
        side
    }
    fn matrix(&self, e: &Environment, t: &Table, result: &Set, cx: &mut Context<Self>) -> Div {
        let p = &self.room.sets;
        let mut list = column().id("matrix").flex_1().overflow_y_scroll();
        let mut groups = BTreeMap::<u8, Vec<Id>>::new();
        for id in union(t, 4) {
            groups
                .entry(if p.grouped { bits(t, id) } else { 0 })
                .or_default()
                .push(id);
        }
        for (mask, ids) in groups {
            if p.grouped {
                let active = p.expanded == Some(mask);
                list = list.child(
                    segment(
                        ("mask", mask as usize),
                        format!(
                            "{}   {:04b}     {} 个对象",
                            if active { "−" } else { "+" },
                            mask.reverse_bits() >> 4,
                            ids.len()
                        ),
                        active,
                    )
                    .on_click(cx.listener(move |a, _, _, cx| {
                        a.room.sets.expanded = (!active).then_some(mask);
                        cx.notify()
                    })),
                );
                if !active {
                    continue;
                }
            }
            for id in ids {
                let mut line = row()
                    .flex_none()
                    .id(format!("member-{id}"))
                    .h(px(46.))
                    .border_b_1()
                    .border_color(rgb(colors().border))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(colors().hover)))
                    .child(div().truncate().flex_1().child(label(e, id)));
                if result.contains(&id) {
                    line = line.bg(rgb(colors().select))
                }
                for n in 0..4 {
                    line = line.child(
                        row()
                            .justify_center()
                            .w(gpui_kit::relative(0.105))
                            .child(if t[n].contains(&id) { MARK[n] } else { "·" })
                            .text_color(rgb(if t[n].contains(&id) {
                                group_inks()[n]
                            } else {
                                colors().muted
                            })),
                    );
                }
                list = list.child(
                    line.child(mono(format!("{:04b}", bits(t, id).reverse_bits() >> 4)).w(px(46.)))
                        .on_click(cx.listener(move |a, _, _, cx| a.pick_member(id, cx))),
                );
            }
        }
        column()
            .flex_1()
            .child(
                row()
                    .flex_none()
                    .py_2()
                    .child(
                        segment(
                            "group",
                            if p.grouped {
                                "逐项查看"
                            } else {
                                "归并同类"
                            },
                            p.grouped,
                        )
                        .on_click(cx.listener(|a, _, _, cx| {
                            a.room.sets.grouped = !a.room.sets.grouped;
                            cx.notify()
                        })),
                    )
                    .child(div().flex_1())
                    .children((0..4).map(|n| {
                        row()
                            .w(gpui_kit::relative(0.105))
                            .justify_center()
                            .child(LETTER[n])
                            .text_color(rgb(group_inks()[n]))
                    }))
                    .child(mono("ABCD").w(px(46.))),
            )
            .child(list)
    }
    fn references(&self, e: &Environment, t: &Table, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = &self.room.sets;
        let mut pane = column()
            .flex_1()
            .id("references")
            .overflow_y_scroll()
            .gap_3()
            .py_3();
        let mut paths = vec![(3, p.scopes[3], t[3].clone())];
        if p.recursive {
            for id in p.refs(e) {
                if Some(id) != p.scopes[3] && e.scopes.iter().any(|s| s.id == id) {
                    paths.push((2, Some(id), members(e, Some(id))))
                }
            }
        }
        for (n, scope, ids) in paths {
            let section = column()
                .flex_none()
                .p_4()
                .border_1()
                .border_color(rgb(group_inks()[n]))
                .gap_3()
                .child(
                    title(format!(
                        "{}   {}    {:02}",
                        MARK[n],
                        scope.map_or_else(|| "未选择".into(), |s| label(e, s)),
                        ids.len()
                    ))
                    .text_color(rgb(group_inks()[n])),
                );
            let mut cards = row().flex_wrap().gap_2();
            for id in ids {
                let nested = e.scopes.iter().any(|s| s.id == id);
                let mut card = column()
                    .flex_1()
                    .min_w(px(158.))
                    .min_h(px(94.))
                    .p_3()
                    .gap_1()
                    .bg(rgb(if nested {
                        colors().purple_fill
                    } else {
                        colors().panel
                    }))
                    .border_1()
                    .border_color(rgb(if nested {
                        colors().violet
                    } else {
                        colors().border
                    }))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(colors().hover)))
                    .child(caption(if nested {
                        "↳  集合引用"
                    } else {
                        "直接成员"
                    }))
                    .child(div().truncate().child(label(e, id)));
                if nested {
                    card = card.child(caption(format!(
                        "{} 个直接成员",
                        members(e, Some(id)).len()
                    )));
                }
                cards = cards.child(
                    card.id(format!("ref-{scope:?}-{id}"))
                        .on_click(cx.listener(move |a, _, _, cx| a.pick_member(id, cx))),
                );
            }
            pane = pane.child(section.child(cards));
            if n == 3 {
                pane = pane.child(
                    row().justify_center().flex_none().child(
                        outline("expand-reference")
                            .child(if p.recursive {
                                "↑  收起引用"
                            } else {
                                "↓  展开引用"
                            })
                            .on_click(cx.listener(|a, _, w, cx| a.scope_key("space", w, cx))),
                    ),
                )
            }
        }
        pane
    }
    pub(super) fn query_page(
        &self,
        e: &Environment,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = &self.room.sets;
        let t = p.table(e);
        let tab = self.room.tab;
        let result = if tab == Tab::References {
            p.refs(e)
        } else {
            compare(&t, p.pair, p.op, p.exact && p.pair.1 < 3)
        };
        let mut legend = row().flex_wrap().flex_none().py_2();
        for n in 0..4 {
            if tab == Tab::Boundary && n == 3 || tab == Tab::References && n < 2 {
                continue;
            }
            let pill = control(("set", n))
                .max_w(px(212.))
                .child(
                    div()
                        .text_color(rgb(group_inks()[n]))
                        .child(format!("{} {}", MARK[n], LETTER[n])),
                )
                .child(div().truncate().child(p.name(n, e)))
                .child(mono(format!("{:02}", t[n].len())).text_color(rgb(colors().muted)));
            legend = legend.child(if n == 1 {
                pill
            } else {
                pill.child("⌄").on_click(cx.listener(move |a, _, _, cx| {
                    if let Some(e) = &a.room.inventory {
                        a.room.sets.cycle(n, e);
                        cx.notify()
                    }
                }))
            });
        }
        legend = legend
            .child(div().flex_1())
            .child(self.trial_control(e, cx))
            .child(
                control("reset-sets")
                    .child(icon(Icon::Undo, colors().muted))
                    .child("复位")
                    .on_click(cx.listener(|a, _, w, cx| a.scope_key("r", w, cx))),
            );
        let small = width < 930.;
        let mut body = column().flex_1().px_4().child(legend);

        if tab == Tab::References {
            body = body.child(self.references(e, &t, cx))
        } else if tab == Tab::Matrix {
            body = body.child(self.matrix(e, &t, &result, cx))
        } else {
            body = body.child(self.boundary(e, &t, &result, height, cx))
        }
        let mut footer = row()
            .flex_wrap()
            .flex_none()
            .py_2()
            .border_t_1()
            .border_color(rgb(colors().border))
            .child(
                mono(if p.trial.is_some() {
                    "PREVIEW"
                } else {
                    "SCOPE"
                })
                .text_color(rgb(if p.trial.is_some() {
                    colors().amber
                } else {
                    colors().blue
                })),
            )
            .child(caption(format!("{} 个结果", result.len())));
        if tab == Tab::References {
            footer = footer.child(caption(format!(
                "C {} D     C {} D",
                if p.scopes[2].is_some_and(|id| t[3].contains(&id)) {
                    "∈"
                } else {
                    "∉"
                },
                if t[2].is_subset(&t[3]) { "⊆" } else { "⊈" }
            )))
        } else {
            footer = footer.child(caption(if t[2].is_empty() {
                "C 为空"
            } else if t[2].is_subset(&t[1]) {
                "C 全部在今天"
            } else {
                "C 包含非今日事项"
            }))
        }
        if !small {
            footer = footer.child(div().flex_1()).child(caption(
                "1 / 2 / 3  切换视图      J K  选择      H L  运算      Space  试排 / 展开",
            ))
        }
        body = body.child(footer);
        if small {
            column().flex_1().child(body).child(
                column()
                    .h(px((height * 0.31).max(110.)))
                    .child(self.side(e, &t, &result, cx)),
            )
        } else {
            row()
                .flex_1()
                .items_stretch()
                .gap_0()
                .min_h_0()
                .child(body)
                .child(
                    column()
                        .w(px(346.))
                        .border_l_1()
                        .border_color(rgb(colors().border))
                        .child(self.side(e, &t, &result, cx)),
                )
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_cycle_keeps_the_scope_and_stops_at_repeated_members() {
        use mcbtodo_client::model::workspace::Member;
        let [a, b, x] = [1, 2, 3].map(Id::from_u128);
        let edge = |scope, item| Member { scope, item };
        assert_eq!(
            reachable(a, &[edge(a, b), edge(b, x), edge(b, a), edge(a, x)]),
            Set::from([a, b, x])
        );
        assert_eq!(reachable(a, &[edge(a, b), edge(b, x)]), Set::from([b, x]));
    }
    #[test]
    fn design_example_keeps_trial_and_explicit_members_separate() {
        let set = |items: &[u128]| items.iter().copied().map(Id::from_u128).collect::<Set>();
        let mut t = [
            set(&[41, 42, 43, 47, 54, 65]),
            set(&[41, 42, 43, 44, 45, 46]),
            set(&[42, 43, 54]),
            Set::new(),
        ];
        assert_eq!(union(&t, 3).len(), 9);
        assert_eq!(compare(&t, (0, 1), 0, false).len(), 3);
        assert!(!t[2].is_subset(&t[1]));
        t[1].insert(Id::from_u128(54));
        assert_eq!(compare(&t, (0, 1), 0, false).len(), 4);
        assert_eq!(compare(&t, (0, 1), 0, true), set(&[41]));
        assert!(t[2].is_subset(&t[1]));
    }
}
