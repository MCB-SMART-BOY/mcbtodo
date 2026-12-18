//! Opt-in timing of ordinary cached redraws. See benchmarks/tui-latency.

use std::{
    cell::Cell,
    fs::{File, OpenOptions},
    io::{self, LineWriter, Write},
    time::Instant,
};

use anyhow::{Context, ensure};
use chrono_tz::Asia::Shanghai;
use ratatui::{TerminalOptions, Viewport, backend::CrosstermBackend, layout::Rect};
use serde_json::json;

use super::*;

const WARMUP: usize = 10;

struct Sink<'a> {
    writer: LineWriter<File>,
    bytes: &'a Cell<usize>,
    flushes: &'a Cell<usize>,
}

impl Write for Sink<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.writer.write(bytes)?;
        self.bytes.set(self.bytes.get() + count);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushes.set(self.flushes.get() + 1);
        self.writer.flush()
    }
}

#[test]
#[ignore = "opt-in release redraw benchmark; see benchmarks/tui-latency"]
fn release_cached_redraw() -> Result<()> {
    ensure!(!cfg!(debug_assertions), "run this benchmark with --release");
    let setting = |name| std::env::var_os(name).with_context(|| format!("missing {name}"));
    let daemon_home = setting("MCBTODO_BENCH_DAEMON_HOME")?;
    let paths = WorkspacePaths::from_home(daemon_home.into());
    let mut log = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(setting("MCBTODO_BENCH_RENDER_LOG")?)?;
    let reps = setting("MCBTODO_BENCH_RENDER_REPS")?
        .to_string_lossy()
        .parse::<usize>()?;
    let day = NaiveDate::from_ymd_opt(2022, 6, 15).unwrap();
    let theme = theme::Theme::for_session(TuiTheme::Default, false);
    for view in [View::Day, View::Outline] {
        let mut vault = session::open_workspace(&paths.vault_root(), Shanghai, day, &paths)?;
        let mut state = State::new(day);
        state.view = view;
        // Populate the production client cache before starting the clock.
        let data_count = if view == View::Outline {
            let rows = vault.outline_for_action()?;
            ensure!(rows.len() == 32_625, "unexpected Outline size");
            rows.len()
        } else {
            calendar_tests::wait_for_calendar(&mut state, &mut vault);
            let items = state.calendar_entries(&vault, view)?;
            ensure!(!items.is_empty(), "expected a populated month");
            items.len()
        };
        for (columns, rows) in [(100, 30), (28, 6)] {
            let bytes = Cell::new(0);
            let flushes = Cell::new(0);
            let sink = Sink {
                writer: LineWriter::new(OpenOptions::new().write(true).open("/dev/null")?),
                bytes: &bytes,
                flushes: &flushes,
            };
            let mut terminal = Terminal::with_options(
                CrosstermBackend::new(sink),
                TerminalOptions {
                    viewport: Viewport::Fixed(Rect::new(0, 0, columns, rows)),
                },
            )?;
            for trial in 0..WARMUP + reps {
                let alternate = trial % 2 != 0;
                state.row = usize::from(alternate);
                let load_avg = std::fs::read_to_string("/proc/loadavg")?;
                bytes.set(0);
                flushes.set(0);
                let start = Instant::now();
                let model = session::present(&state, &vault);
                let projected = Instant::now();
                let result = terminal.draw(|frame| render::draw(frame, &model, theme));
                let drawn = Instant::now();
                drop(model);
                let finished = Instant::now();
                let status = match result {
                    Ok(_) if bytes.get() > 0 && flushes.get() > 0 => "ok",
                    Ok(_) => "no_terminal_output",
                    Err(_) => "draw_error",
                };
                writeln!(
                    log,
                    "{}",
                    json!({
                        "trial": trial, "warmup": trial < WARMUP, "view": view.label(),
                        "columns": columns, "rows": rows, "input_rows": data_count,
                        "focus_index": usize::from(alternate),
                        "status": status, "error": result.err().map(|error| error.to_string()),
                        "projection_ns": (projected - start).as_nanos(),
                        "draw_ns": (drawn - projected).as_nanos(),
                        "model_drop_ns": (finished - drawn).as_nanos(),
                        "total_ns": (finished - start).as_nanos(),
                        "ansi_bytes": bytes.get(), "flush_calls": flushes.get(),
                        "load1": load_avg.split_whitespace().next().unwrap().parse::<f64>()?,
                    })
                )?;
            }
        }
    }
    Ok(())
}
