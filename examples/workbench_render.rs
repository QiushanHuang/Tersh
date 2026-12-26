//! Offline scrolling benchmark. Only synthetic data in a temporary directory.
//! cargo run --locked --release --example workbench_render
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{Terminal, backend::TestBackend};
use std::{
    fs,
    time::{Duration, Instant},
};
use tersh::app::{App, Command};

fn make_history(root: &std::path::Path, unicode: bool) -> App {
    let source = root.join("files");
    let destination = root.join("exports");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&destination).unwrap();
    let stem = if unicode {
        "界".repeat(48)
    } else {
        "a".repeat(144)
    };
    let paths = (0..256)
        .map(|n| source.join(format!("row-{n:03}-{stem}.txt")))
        .collect::<Vec<_>>();
    for path in &paths {
        fs::write(path, "a").unwrap();
    }
    let mut app = App::new(source).unwrap();
    app.handle_command(Command::SelectAll);
    for round in 0..20 {
        // Alternate source sizes after capture, causing one full receipt of
        // failures without writing into the target. Last round succeeds.
        app.handle_command(Command::CopyTo);
        if round < 19 {
            for path in &paths {
                fs::write(path, if round % 2 == 0 { "bb" } else { "a" }).unwrap();
            }
        }
        for c in destination.to_str().unwrap().chars() {
            app.handle_command(Command::Input(c));
        }
        app.handle_command(Command::Submit);
        let end = Instant::now() + Duration::from_secs(15);
        while app.job_active() {
            app.poll_job();
            assert!(Instant::now() < end, "fixture job stalled");
            std::thread::sleep(Duration::from_millis(1));
        }
        let counts = app.selected_job().unwrap().counts;
        assert_eq!(counts.total, paths.len());
        assert_eq!(
            if round < 19 {
                counts.failed
            } else {
                counts.succeeded
            },
            paths.len()
        );
    }
    assert_eq!(app.job_history().entries().len(), 20);
    app
}

fn measure(app: &mut App, label: &str, unicode_names: bool) -> Vec<serde_json::Value> {
    let mut results = Vec::new();
    for (width, height) in [(40, 12), (100, 28), (160, 40)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let draw = |terminal: &mut Terminal<TestBackend>, app: &App| {
            terminal.draw(|f| tersh::ui::draw(f, app)).unwrap();
        };
        let keys = if label == "actions" {
            [KeyCode::Down, KeyCode::Up]
        } else {
            [KeyCode::Char('j'), KeyCode::Char('k')]
        };
        app.handle_key(KeyEvent::from(KeyCode::Home));
        let start = Instant::now();
        draw(&mut terminal, app);
        let first_us = start.elapsed().as_secs_f64() * 1e6;
        let mut times = Vec::new();
        for i in 0..110 {
            let start = Instant::now();
            app.handle_key(KeyEvent::from(keys[usize::from(i % 32 >= 16)]));
            draw(&mut terminal, app);
            if i >= 10 {
                times.push(start.elapsed().as_secs_f64() * 1e6);
            }
        }
        times.sort_by(f64::total_cmp);
        results.push(serde_json::json!({
            "page":label,"width":width,"height":height,"unicode_names":unicode_names,
            "runs":times.len(),"first_draw_us":first_us,"p50_us":times[49],"p95_us":times[94],
            "history_bytes":app.job_history().retained_bytes(),
            "entry_bytes":app.selected_job().map(|e|e.retained_bytes()),
        }));
    }
    results
}

fn main() {
    let mut cases = Vec::new();
    for unicode in [false, true] {
        let temp = tempfile::Builder::new()
            .prefix("tersh-render-")
            .tempdir()
            .unwrap();
        let mut app = make_history(temp.path(), unicode);
        if !unicode {
            app.handle_command(Command::OpenHelp);
            cases.extend(measure(&mut app, "help", unicode));
            app.handle_command(Command::Cancel);
            app.handle_command(Command::OpenActions);
            cases.extend(measure(&mut app, "actions", unicode));
            app.handle_key(KeyEvent::from(KeyCode::Esc));
        }
        app.handle_command(Command::OpenJobs);
        cases.extend(measure(&mut app, "jobs", unicode));
        app.handle_command(Command::NextJob);
        app.handle_command(Command::ToggleJobFilter);
        cases.extend(measure(&mut app, "failures", unicode));
    }
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({
        "scope":"TestBackend key and draw time only, excluding setup, transport and I/O. Temporary inputs, 20 jobs of 256 files each.",
        "cases":cases,
    })).unwrap());
}
