use super::*;
use crate::tui::desk::tests::{board, key, screen};
use crossterm::event::KeyCode::*;
use std::sync::Arc;

const DARK: &str = "appearance=dark\nctrl_enter=true\nexpand_tools=true\nshow_context=false\n";

#[test]
fn shared_desktop_preferences_are_saved_only_on_enter_and_keep_other_fields() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = || WorkspacePaths::from_home(home.path().to_owned());
    let mut ui = board();
    let original = r#"{"ctrl_enter":false,"show_context":true,"expand_tools":null,"schedule_hours":{"start":600,"end":1200}}"#;
    let pref = vault(&ui.desk);
    pref.save(&paths(), None, original)?;
    DEVICE.save(&paths(), None, DARK)?;
    let store = Store::read(paths(), &ui.desk);
    let values = store.values();
    assert_eq!(ZOOMS[values.zoom], 8);
    ui.accounts.show = true;
    ui.mouse.settings.values = values;
    ui.mouse.settings.panel = Some(Box::new(Panel::new(Ok(store), values)));
    for (w, h) in [(24, 5), (28, 6), (100, 25)] {
        let text = screen(&ui, w, h);
        assert!(
            text.contains("10:00") && text.contains("20:00") && text.contains("约 8 小时"),
            "{text}"
        );
    }
    for code in [
        Right,
        Tab,
        Char('2'),
        Char('4'),
        Char(':'),
        Char('0'),
        Char('0'),
        Tab,
        Left,
    ] {
        assert_eq!(key(&mut ui, code), Action::Draw);
    }
    assert_eq!(pref.read(&paths())?.as_deref(), Some(original));
    assert_eq!(DEVICE.read(&paths())?.as_deref(), Some(DARK));
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    let text = screen(&ui, 80, 20);
    assert!(
        text.contains("已保存") && text.contains("10:15") && text.contains("24:00"),
        "{text}"
    );
    let updated: Vault = serde_json::from_str(&pref.read(&paths())?.unwrap())?;
    assert_eq!(updated.ctrl_enter, Some(false));
    assert_eq!(updated.show_context, Some(true));
    assert_eq!(
        updated.schedule_hours,
        Some(Hours {
            start: 615,
            end: 1440
        })
    );
    assert_eq!(
        DEVICE.read(&paths())?.unwrap(),
        format!("{DARK}week_hours=7\n")
    );
    key(&mut ui, Char('d'));
    key(&mut ui, Esc);
    assert!(!setting_open(&ui) && ui.accounts.show);
    let again = Store::read(paths(), &ui.desk);
    assert_eq!(again.values().hours.start, 615);
    assert_eq!(ZOOMS[again.values().zoom], 7);
    assert_eq!(ui.mouse.settings.zoom(), 7);
    Arc::make_mut(&mut ui.desk.view).cursor.epoch = Id::new_v4();
    let other = Store::read(paths(), &ui.desk);
    assert_eq!(other.values().hours, Hours::default());
    assert_eq!(ZOOMS[other.values().zoom], 7);
    Ok(())
}

#[test]
fn standard_and_all_explicit_levels_round_trip_through_the_desktop_format() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = || WorkspacePaths::from_home(home.path().to_owned());
    let desk = board().desk;
    let mut store = Store::read(paths(), &desk);
    assert_eq!(store.values().zoom, 0);
    for zoom in (1..ZOOMS.len()).chain([0]) {
        store.save(
            &desk,
            Values {
                hours: Hours::default(),
                zoom,
            },
        )?;
        let actual = DEVICE.read(&paths())?.unwrap();
        assert_eq!(device(&actual)?, zoom);
        if ZOOMS[zoom] == 8 {
            assert_eq!(actual, FRESH);
        }
        if zoom == 0 {
            assert_eq!(actual, format!("{FRESH}week_hours=standard\n"));
        }
        assert!(vault(&desk).read(&paths())?.is_none());
    }
    Ok(())
}

#[test]
fn malformed_preferences_or_another_windows_edit_are_never_overwritten() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = || WorkspacePaths::from_home(home.path().to_owned());
    let mut desk = board().desk;
    let mut one = Store::read(paths(), &desk);
    let mut two = Store::read(paths(), &desk);
    let hours = Hours {
        start: 540,
        end: 1080,
    };
    let values = Values { hours, zoom: 1 };
    DEVICE.save(&paths(), None, DARK)?;
    assert!(
        one.save(&desk, values)
            .unwrap_err()
            .to_string()
            .contains("已保存时段")
    );
    assert_eq!(one.values().hours, hours);
    assert_eq!(one.values().zoom, 0);
    assert_eq!(DEVICE.read(&paths())?.unwrap(), DARK);
    assert!(
        two.save(
            &desk,
            Values {
                hours: Hours {
                    start: 500,
                    ..hours
                },
                zoom: 0
            }
        )
        .is_err()
    );
    assert_eq!(Store::read(paths(), &desk).values().hours, hours);
    Arc::make_mut(&mut desk.view).cursor.epoch = Id::new_v4();
    assert!(one.save(&desk, Values::default()).is_err());
    let other = vault(&desk);
    let unknown = r#"{"new_field":true}"#;
    other.save(&paths(), None, unknown)?;
    DEVICE.save(&paths(), Some(DARK), "bad format")?;
    let mut malformed = Store::read(paths(), &desk);
    assert!(malformed.warning().is_some());
    assert!(malformed.save(&desk, values).is_err());
    assert!(
        malformed
            .save(
                &desk,
                Values {
                    zoom: 1,
                    ..Default::default()
                }
            )
            .is_err()
    );
    assert_eq!(other.read(&paths())?.as_deref(), Some(unknown));
    assert_eq!(DEVICE.read(&paths())?.as_deref(), Some("bad format"));
    Ok(())
}

#[test]
fn invalid_pairs_and_ambiguous_wall_time_boundaries_are_rejected() {
    let mut panel = Panel::new(Err(anyhow::anyhow!("device")), Default::default());
    for (start, end) in [
        ("24:00", "24:00"),
        ("0:00", "24:01"),
        ("18:00", "8:00"),
        ("09:00", "09:60"),
        ("text", "20:00"),
    ] {
        panel.text = [start.into(), end.into()];
        assert!(panel.values().is_none());
    }
    panel.text = ["0:00".into(), "24:00".into()];
    let hours = panel.values().unwrap().hours;
    let slot = TimeBlock {
        start: "2026-11-01T06:00:00Z".parse().unwrap(),
        end: "2026-11-02T05:00:00Z".parse().unwrap(),
    };
    let zone = chrono_tz::America::New_York;
    assert!(hours.contains(slot, zone));
    assert!(!Hours { start: 60, ..hours }.contains(slot, zone));
}

#[test]
fn every_scale_covers_its_selected_hours_with_no_dead_rows() {
    let mut ui = board();
    ui.open(Page::Week);
    for zoom in 1..ZOOMS.len() {
        ui.mouse.settings.values.zoom = zoom;
        for height in [19, 25, 42, 69, 108] {
            screen(&ui, 172, height);
            let Some(timeline) = ui.mouse.timeline.get() else {
                continue;
            };
            assert_eq!(timeline.minute(0), 420);
            let rows = timeline.height as usize;
            assert_eq!(timeline.minute(rows), 420 + ui.mouse.settings.zoom() * 60);
            for row in 0..rows {
                assert!(timeline.minute(row) < timeline.minute(row + 1));
            }
        }
        let axis = ui.mouse.timeline.get().unwrap();
        for _ in 0..25 {
            key(&mut ui, Char(']'));
        }
        assert_eq!(
            ui.mouse
                .timeline
                .get()
                .unwrap()
                .minute(axis.height as usize),
            1440
        );
        for _ in 0..25 {
            key(&mut ui, Char('['));
        }
        assert_eq!(ui.mouse.timeline.get().unwrap().minute(0), 0);
    }
}
