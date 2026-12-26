use super::*;

#[test]
fn week_uses_one_identity_per_work_and_exact_targets_and_civil_bounds() -> Result<()> {
    let (_dir, mut s) = setup(8)?;
    let root = s.workspace.head().root;
    let course = Id::new_v4();
    let report = Id::new_v4();
    let day = "2026-12-23".parse()?;
    submit(
        &mut s,
        vec![
            Action::Scope {
                id: course,
                home: root,
                name: "课程".into(),
                project: None,
            },
            Action::Add {
                id: report,
                home: course,
                title: "报告".into(),
                requires: vec![],
            },
            Action::Collect {
                scope: root,
                item: report,
            },
            Action::Schedule {
                id: report,
                block: Some(TimeBlock {
                    start: "2026-12-20T15:45:00Z".parse()?,
                    end: "2026-12-20T16:15:00Z".parse()?,
                }),
            },
            Action::Due {
                id: A,
                due: Some("2026-12-28".parse()?),
            },
            Action::Schedule {
                id: B,
                block: Some(TimeBlock {
                    start: "2026-12-27T16:00:00Z".parse()?,
                    end: "2026-12-27T16:15:00Z".parse()?,
                }),
            },
        ],
    )?;
    submit(&mut s, vec![Action::Done { items: vec![B] }])?;
    let read = |s: &mut Resident, scope| -> Result<Week> {
        let op = Command::Week {
            timezone: "Asia/Shanghai".into(),
            date: Some(day),
        };
        let Reply::Week(w) = s.handle(if let Some(scope) = scope {
            Command::Scoped {
                scope,
                operation: Box::new(op),
            }
        } else {
            op
        })?
        else {
            unreachable!()
        };
        Ok(*w)
    };
    let all = read(&mut s, None)?;
    assert_eq!(all.cursor, *s.workspace.head());
    assert_eq!(all.monday.to_string(), "2026-12-21");
    assert_eq!(
        all.rows.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![report, C]
    );
    let row = &all.rows[0];
    assert_eq!(row.home, course);
    assert_eq!(row.targets, vec![course, root]);
    assert!(row.can_draft && row.can_write);
    assert_eq!(read(&mut s, Some(root))?.rows[0].targets, vec![root]);
    assert_eq!(read(&mut s, Some(course))?.rows.len(), 1);
    Ok(())
}
