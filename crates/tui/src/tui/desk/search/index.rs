use super::*;
use mcbtodo_domain::{
    planning::PlanStatus,
    workspace::{Performer, RunStatus},
};

fn folded(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '！'..='～' => char::from_u32(ch as u32 - 0xfee0).unwrap(),
            '　' => ' ',
            _ => ch,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn score(q: &str, id: Id, title: &str) -> Option<u8> {
    if q.is_empty() {
        return Some(5);
    }
    let key = id.to_string();
    let number = q.strip_prefix('#').unwrap_or(q);
    if number == key
        || (number.len() == 4 && key.ends_with(number))
        || (number.len() == 8 && key.starts_with(number))
    {
        return Some(0);
    }
    let title = folded(title);
    if title == q {
        return Some(1);
    }
    if title.starts_with(q) || (q.starts_with('#') && !number.is_empty() && key.starts_with(number))
    {
        return Some(2);
    }
    if title.contains(q) {
        return Some(3);
    }
    let mut chars = title.chars();
    q.chars().all(|ch| chars.any(|v| v == ch)).then_some(4)
}

fn hit(query: &str, target: Target, title: &str, note: String, fields: &[&str]) -> Option<Hit> {
    let rank = score(query, target.id(), title);
    let mut summary = note;
    if rank.is_none() {
        let (field, offset) = fields.iter().find_map(|field| {
            let normalized = folded(field);
            let start = normalized.find(query)?;
            Some((
                *field,
                normalized[..start].chars().count().saturating_sub(10),
            ))
        })?;
        let fragment = field.chars().skip(offset).take(72).collect::<String>();
        if !summary.contains(&fragment) {
            summary.push_str(" · ");
            summary.push_str(&fragment);
        }
    }
    Some(Hit {
        target,
        title: escaped(title),
        note: escaped(&summary),
        score: rank.unwrap_or(5),
    })
}

impl Search {
    fn actor(&self, ui: &Ui, actor: Option<&Performer>, by: Option<Id>) -> String {
        let user = match actor {
            Some(Performer::Member(id)) => Some(*id),
            Some(Performer::Me) => by,
            Some(Performer::Agent(name)) => return format!("Agent {name}"),
            Some(Performer::Person(name)) => return format!("标签 {name}"),
            None => return "未指派".into(),
        };
        match user {
            Some(id) if id == ui.desk.user_id() => format!("我 · {}", ui.desk.user_name()),
            Some(id) => format!(
                "{} · #{:06x}",
                self.names.get(&id).map_or("账号", String::as_str),
                id.as_u128() & 0xffffff
            ),
            None => "指派人".into(),
        }
    }

    pub(super) fn scan(&mut self, ui: &Ui) {
        self.index = 0;
        self.more = false;
        self.hits.clear();
        let q = folded(self.query.trim());
        let mut hits = vec![];
        let mut add = |target, title: &str, note, fields: &[&str]| {
            if let Some(h) = hit(&q, target, title, note, fields) {
                hits.push(h);
            }
        };
        for row in &ui.desk.view.rows {
            let work = &row.item;
            if work.inbox {
                continue;
            }
            let e = &work.execution;
            if super::super::calendar::visible(row) {
                let actor = self.actor(ui, e.assignment.executor.as_ref(), e.assigned_by);
                let scope = ui
                    .desk
                    .scopes
                    .iter()
                    .find(|s| s.id == work.home)
                    .map_or("关联范围", |s| s.name.as_str());
                let status = match work.status {
                    mcbtodo_domain::WorkItemStatus::Completed => "已完成",
                    _ if row.ready => "可执行",
                    _ => "等待",
                };
                add(
                    Target::Work(work.id),
                    &work.title,
                    format!("{scope} / {status} · {actor}"),
                    &[&actor, scope],
                );
            }
            if q.is_empty() {
                continue;
            }
            for (index, run) in e.runs.iter().enumerate() {
                let actor = self.actor(ui, Some(&run.executor), Some(run.assigned_by));
                let phase = match run.status {
                    RunStatus::Running => "执行中",
                    RunStatus::PendingReview => "待复核",
                    RunStatus::Returned => "已退回",
                    RunStatus::Approved => "已通过",
                    RunStatus::Stopped => "已停止",
                    RunStatus::Failed => "失败",
                };
                add(
                    Target::Run(work.id, run.id),
                    &work.title,
                    format!(
                        "第 {} 次 · {phase} · {actor} · 工作 {}",
                        index + 1,
                        items::code(work.id)
                    ),
                    &[&run.result, &run.feedback, &actor],
                );
            }
        }
        for plan in &ui.desk.plans {
            let title = plan
                .first_selected
                .as_ref()
                .map(|h| h.title.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&plan.source);
            let state = match plan.status {
                PlanStatus::Draft => "待审阅",
                PlanStatus::Applied => "已采纳",
                PlanStatus::Undone => "已撤回",
            };
            let label = format!("{state} · 已选 {}/{}", plan.selected, plan.total);
            add(
                Target::Plan(plan.id),
                title,
                label.clone(),
                &[&plan.source, &label],
            );
        }
        let inbox = ui.inbox.current(&ui.desk);
        if inbox {
            for (id, title) in ui.inbox.titles() {
                add(Target::Inbox(id), title, "待整理".into(), &[]);
            }
        }
        let docs = if let Some((env, opened)) = library::searchable(ui) {
            for scope in &env.scopes {
                add(Target::Resource(scope.id), &scope.name, "目录".into(), &[]);
            }
            let mut read = 0;
            let mut missing = 0;
            for resource in &env.resources {
                if !env.labels.contains_key(&resource.id) {
                    missing += 1;
                }
                let title = env
                    .labels
                    .get(&resource.id)
                    .map_or(resource.media.as_str(), String::as_str);
                let target = Target::Resource(resource.id);
                if let Some(text) = ui.documents.body(resource.id, resource.revision) {
                    add(target, title, "已读修订".into(), &[text]);
                    read += 1;
                } else {
                    add(target, title, "仅标题与编号".into(), &[]);
                }
            }
            let excluded = if opened.is_some_and(|(_, text)| text.len() > BODY_LIMIT) {
                " · 当前正文超过 1 MiB"
            } else {
                ""
            };
            format!(
                "资料 {} · 已读正文 {read}（上限 1 MiB）· 无标题 {missing}{excluded}",
                env.resources.len()
            )
        } else {
            "目录未载入".to_owned()
        };
        let work = ui
            .desk
            .view
            .rows
            .iter()
            .filter(|r| super::super::calendar::visible(r))
            .count();
        let runs = ui
            .desk
            .view
            .rows
            .iter()
            .filter(|r| !r.item.inbox)
            .map(|r| r.item.execution.runs.len())
            .sum::<usize>();
        self.coverage = format!(
            "工作 {work} · 执行 {runs}（执行者/结果/意见） · 计划摘要 {} · {} · {docs}",
            ui.desk.plans.len(),
            if inbox {
                format!("收件 {}", ui.inbox.titles().count())
            } else {
                "收件未载入".into()
            }
        );
        hits.sort_unstable_by(|a, b| {
            (a.score, &a.title, a.target).cmp(&(b.score, &b.title, b.target))
        });
        let mut counts = HashMap::<_, usize>::new();
        for h in hits {
            let n = counts.entry(h.target.label()).or_default();
            if *n < self.limit {
                self.hits.push(h);
                *n += 1;
            } else {
                self.more = true;
            }
        }
    }
}
