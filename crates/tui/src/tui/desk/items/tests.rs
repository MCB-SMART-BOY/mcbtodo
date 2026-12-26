use super::*;
use crate::tui::desk::tests::board;
use mcbtodo_domain::workspace::TimeBlock;
use ratatui::{Terminal, backend::TestBackend};
use std::sync::Arc;

fn render(ui: &Ui, draw: fn(&mut Frame<'_>, Rect, &Ui, Theme), width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let buffer = terminal
        .draw(|frame| draw(frame, frame.area(), ui, Theme::workstation(true)))
        .unwrap()
        .buffer;
    let mut out = String::new();
    for y in 0..height {
        let mut x = 0;
        while x < width {
            let symbol = buffer[(x, y)].symbol();
            out.push_str(symbol);
            x += Span::raw(symbol).width().max(1) as u16;
        }
        out.push('\n');
    }
    out
}

#[test]
fn item_table_tracks_the_focused_row_without_treating_finished_work_as_blocked() {
    let mut ui = board();
    let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
    rows[1].item.status = WorkItemStatus::Completed;
    rows[1].ready = false;
    rows[1].item.title = "提交 report".into();
    rows[1].item.execution.assignment.executor = Some(Performer::Me);
    rows[1].item.execution.assigned_by = Some(Id::from_u128(0xabcd));
    ui.items = vec![0, 1];
    ui.item_index = 1;
    let wide = render(&ui, list, 92, 14);
    for needle in ["提交 report", "✓", "已完成", "账号 #00abcd"] {
        assert!(wide.contains(needle), "{needle}\n{wide}");
    }
    assert!(!wide.contains("等待前置"));
    for (w, h) in [(28, 6), (24, 5), (24, 1)] {
        let small = render(&ui, list, w, h);
        assert!(
            small
                .lines()
                .any(|line| line.contains('›') && line.contains("提交 report")),
            "{small}"
        );
    }
}

#[test]
fn dependency_graph_shows_both_branches_and_scrolls_to_an_unscheduled_prerequisite() {
    let mut ui = board();
    let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
    let mut second = rows[1].clone();
    second.item.title = "准备附录".into();
    second.item.id = Id::new_v4();
    let mut later = second.clone();
    later.item.title = "等待审核".into();
    later.item.id = Id::new_v4();
    rows[0].ready = false;
    rows[0].requires = vec![rows[1].item.id, second.item.id];
    rows[0].blocked_by = rows[0].requires.clone();
    rows[0].outside_blockers = Some(2);
    rows[0].dependents = vec![later.item.id];
    rows[1].item.block = Some(TimeBlock {
        start: "2026-12-19T01:00:00Z".parse().unwrap(),
        end: "2026-12-19T02:00:00Z".parse().unwrap(),
    });
    rows.extend([second, later]);
    ui.neighbor = 1;
    let wide = render(&ui, graph, 90, 20);
    for needle in [
        "前置 2/2",
        "范围外受阻 2",
        "提交报告",
        "09:00–10:00",
        "准备附录",
        "待安排",
        "整理资料",
        "等待审核",
        "─→",
    ] {
        assert!(wide.contains(needle), "{needle}\n{wide}");
    }
    for (w, h) in [(28, 6), (24, 5), (24, 3), (60, 6)] {
        let small = render(&ui, graph, w, h);
        assert!(
            small.contains("整理资料") && small.contains("准备附录"),
            "{small}"
        );
    }
    ui.successors = true;
    ui.neighbor = 0;
    let small = render(&ui, graph, 24, 3);
    assert!(
        small.contains("等待审核") && !small.contains("准备附录"),
        "{small}"
    );
    let detail = render(&ui, inspect, 35, 22);
    for label in ["前置工作", "提交报告", "准备附录", "后续工作", "等待审核"] {
        assert!(detail.contains(label), "{label}\n{detail}");
    }
}

#[test]
fn graph_preview_requires_opening_the_center_item_to_edit_it() {
    use crate::tui::desk::tests::key;
    use crossterm::event::KeyCode::F;
    let mut ui = board();
    key(&mut ui, F(9));
    let preview = render(&ui, inspect, 34, 18);
    assert!(preview.contains("F4 打开中心工作"), "{preview}");
    assert!(!preview.contains("t 安排时间") && !preview.contains("e 改名"));
    key(&mut ui, F(4));
    let detail = render(&ui, inspect, 36, 11);
    for label in ["Esc 返回", "t 安排时间", "e 改名", "x 完成"] {
        assert!(detail.contains(label), "{label}\n{detail}");
    }
}

#[test]
fn unavailable_neighbor_is_not_reconstructed_from_its_identifier() {
    let mut ui = board();
    let missing = Id::from_u128(0xabcd);
    Arc::make_mut(&mut ui.desk.view).rows[0]
        .requires
        .push(missing);
    for (w, h) in [(92, 20), (24, 5)] {
        let text = render(&ui, graph, w, h);
        assert!(
            text.contains("当前不可见") && !text.contains("abcd"),
            "{text}"
        );
    }
}

#[test]
fn detail_preserves_offsets_during_fall_back_and_the_author_of_a_self_assignment() {
    let mut ui = board();
    ui.desk.zone = chrono_tz::America::New_York;
    ui.inspect = true;
    let row = &mut Arc::make_mut(&mut ui.desk.view).rows[0];
    row.item.execution.assignment.executor = Some(Performer::Me);
    row.item.execution.assigned_by = Some(Id::from_u128(0x123456));
    row.item.block = Some(TimeBlock {
        start: "2026-11-01T05:55:00Z".parse().unwrap(),
        end: "2026-11-01T06:05:00Z".parse().unwrap(),
    });
    let id = row.item.id;
    let text = render(&ui, inspect, 70, 22);
    for label in ["01:55 -04:00–01:05 -05:00", "账号 #123456", &id.to_string()] {
        assert!(text.contains(label), "{label}\n{text}");
    }
    let small = render(&ui, inspect, 36, 11);
    assert!(
        small.contains("m 移动") && small.contains("n 取消安排"),
        "{small}"
    );
}

#[test]
fn task_center_can_page_through_each_escaped_result_without_switching_assignees() {
    use crate::tui::desk::{
        Action,
        tests::{key, screen},
    };
    use crossterm::event::KeyCode::{Char, Enter, Esc, PageDown, Right};
    use mcbtodo_domain::workspace::{Run, RunStatus};

    let mut ui = board();
    ui.items.clear();
    assert!(render(&ui, center, 24, 3).contains("暂无执行记录"));
    assert!(render(&ui, history, 24, 3).contains("暂无操作记录"));

    let author = Id::from_u128(0xabc123);
    let mut run = Run {
        id: Id::new_v4(),
        executor: Performer::Me,
        planned: None,
        assignment: Default::default(),
        assigned_by: author,
        started: "2026-12-19T01:30:00Z".parse().unwrap(),
        started_by: author,
        ended: Some("2026-12-19T02:00:00Z".parse().unwrap()),
        ended_by: Some(author),
        status: RunStatus::Returned,
        result: "初版".into(),
        feedback: "请补充依据".into(),
        reviewed_by: Some(author),
        reviewed_with: None,
        agent_delivery: None,
        review_assigned_by: None,
    };
    let row = &mut Arc::make_mut(&mut ui.desk.view).rows[0];
    row.item.execution.assignment.executor = Some(Performer::Agent("新指派".into()));
    row.item.execution.runs.push(run.clone());
    run.id = Id::new_v4();
    run.status = RunStatus::Approved;
    run.result = format!("{}\n正文末端\x1b[0m", "很长的执行记录\n".repeat(15));
    run.feedback = "通过复核".into();
    row.item.execution.runs.push(run);
    assert_eq!(key(&mut ui, Char('T')), Action::Draw);
    let wide = screen(&ui, 128, 20);
    for label in ["整理资料", "已通过", "账号 #abc123", "执行结果"] {
        assert!(wide.contains(label), "{label}\n{wide}");
    }
    assert!(!wide.contains("新指派"));
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(ui.inspect);
    let mut pages = String::new();
    for _ in 0..50 {
        pages.push_str(&screen(&ui, 24, 5));
        let (start, _) = ui.run_window.get();
        if start < ui.run_scroll {
            break;
        }
        assert_eq!(key(&mut ui, PageDown), Action::Draw);
    }
    assert!(
        pages.contains("正文末端\\u{1b}[0m") && pages.contains("通过复核"),
        "{pages}"
    );
    assert_eq!(key(&mut ui, Right), Action::Draw);
    let earlier = screen(&ui, 64, 20);
    for label in ["已退回", "初版", "请补充依据"] {
        assert!(earlier.contains(label), "{label}\n{earlier}");
    }
    assert!(!earlier.contains("通过复核"));
    assert_eq!(key(&mut ui, Esc), Action::Draw);
    assert!(!ui.inspect);
}

#[test]
fn following_a_prerequisite_tracks_identity_when_both_rows_and_edges_reorder() {
    use crate::tui::desk::{
        Action, Update,
        tests::{key, screen},
    };
    use crossterm::event::KeyCode::{Char, Down, Enter, Esc};
    let mut ui = board();
    let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
    let original = rows[0].item.id;
    let mut second = rows[1].clone();
    second.item.id = Id::new_v4();
    second.item.title = "确认附件".into();
    let target = second.item.id;
    rows[0].requires = vec![rows[1].item.id, target];
    rows[0].blocked_by = rows[0].requires.clone();
    rows[0].ready = false;
    rows.push(second);
    for code in [Char('g'), Char('d'), Down] {
        assert_eq!(key(&mut ui, code), Action::Draw);
    }
    assert!(ui.composer.is_none());
    assert_eq!(ui.relative(), Some(target));
    let mut desk = ui.desk.clone();
    let view = Arc::make_mut(&mut desk.view);
    view.rows[0].requires.reverse();
    view.rows.reverse();
    view.cursor.seq += 1;
    ui.receive(Update {
        version: 1,
        desk,
        feedback: None,
        reply: None,
        error: None,
    });
    assert_eq!(ui.focus(), Some(original));
    assert_eq!(ui.relative(), Some(target));
    assert!(screen(&ui, 24, 5).contains("确认附件"));
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert_eq!(ui.focus(), Some(target));
    assert_eq!(key(&mut ui, Esc), Action::Draw);
    assert_eq!(ui.focus(), Some(original));
    assert_eq!(ui.relative(), Some(target));
}
