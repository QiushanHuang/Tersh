//! Scrolling and row-reuse regressions, using only freshly created local paths.
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{Terminal, backend::TestBackend};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use tersh::{
    app::{App, Command},
    keymap::Keymap,
    ui,
};

fn screen(app: &App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| ui::draw(f, app)).unwrap();
    terminal
        .backend()
        .buffer()
        .content()
        .chunks(usize::from(width))
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn finish_copy(app: &mut App, destination: &Path, replace: Option<&Path>) {
    app.handle_command(Command::SelectAll);
    app.handle_command(Command::CopyTo);
    if let Some(path) = replace {
        fs::write(path, "changed after opening the prompt").unwrap();
    }
    for c in destination.to_str().unwrap().chars() {
        app.handle_command(Command::Input(c));
    }
    app.handle_command(Command::Submit);
    let end = Instant::now() + Duration::from_secs(5);
    while app.job_active() {
        app.poll_job();
        assert!(Instant::now() < end, "fixture copy stalled");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn job_scroll_keeps_the_selected_task_and_counts_visible_through_resize() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    for n in 0..36 {
        let name = format!("piece-{n:02}-{}-tail{n:02}.csv", "x".repeat(72));
        fs::write(source.path().join(name), "fixture").unwrap();
    }
    let mut app = App::new(source.path().into()).unwrap();
    finish_copy(&mut app, destination.path(), None);
    app.handle_command(Command::OpenJobs);
    for (w, h) in [(40, 12), (100, 20), (40, 10), (160, 25)] {
        screen(&app, w, h);
        app.handle_command(Command::Last);
        let end = screen(&app, w, h);
        assert!(
            end.contains("RECENT TASK 1/1") && end.contains("36 done"),
            "{end}"
        );
        // Wrapped paths remain fully visible, including the last component.
        assert!(
            end.replace(['|', ' ', '\n', '│'], "")
                .contains("tail35.csv"),
            "{end}"
        );
        app.handle_command(Command::Up);
        assert_ne!(end, screen(&app, w, h));
    }
}

#[test]
fn recent_result_and_failure_rows_are_bound_to_the_selected_receipt_and_filter() {
    let source = tempfile::tempdir().unwrap();
    let d1 = tempfile::tempdir().unwrap();
    let d2 = tempfile::tempdir().unwrap();
    let failed = source.path().join("unavailable.txt");
    fs::write(&failed, "one").unwrap();
    for n in 0..19 {
        fs::write(source.path().join(format!("saved-{n:02}.txt")), "two").unwrap();
    }
    let mut app = App::new(source.path().into()).unwrap();
    finish_copy(&mut app, d1.path(), None);
    app.handle_command(Command::OpenJobs);
    let first = screen(&app, 100, 20);
    assert!(first.contains("20 done"), "{first}");
    app.handle_command(Command::Cancel);
    finish_copy(&mut app, d2.path(), Some(&failed));
    app.handle_command(Command::OpenJobs);
    let second = screen(&app, 100, 20);
    assert!(
        second.contains("1 failed") && second.contains("19 done"),
        "{second}"
    );
    app.handle_command(Command::ToggleJobFilter);
    let filtered = screen(&app, 100, 20);
    assert!(
        filtered.contains("FAILED") && filtered.contains("unavailable.txt"),
        "{filtered}"
    );
    assert!(!filtered.contains("saved-00.txt"), "{filtered}");
    app.handle_command(Command::NextJob);
    let previous = screen(&app, 100, 20);
    assert!(
        previous.contains("20 done") && previous.contains("No failed"),
        "{previous}"
    );
    assert!(!previous.contains("unavailable.txt"), "{previous}");
    app.handle_command(Command::PreviousJob);
    app.handle_command(Command::ToggleJobFilter);
    app.handle_command(Command::Last);
    let bottom = screen(&app, 40, 10);
    assert!(
        bottom.contains("1 failed") && bottom.contains("19 done"),
        "{bottom}"
    );
}

#[test]
fn help_uses_current_bindings_and_keeps_chords_on_screen_in_ascii_mode() {
    let mut app = App::for_test();
    app.handle_command(Command::OpenHelp);
    let initial = screen(&app, 40, 12);
    assert!(initial.contains("copy"), "{initial}");
    let changed =
        Keymap::from_json(r#"{"files":{"copy":["F10"]},"help":{"cancel":["F12"]}}"#).unwrap();
    app.set_keymap(changed);
    let wide = screen(&app, 120, 28);
    assert!(
        wide.contains("F10: copy") && wide.contains("F12 close"),
        "{wide}"
    );
    assert!(!wide.contains("y y: copy "), "stale key help: {wide}");
    let small = screen(&app, 40, 12);
    assert!(
        small.contains("F10: copy") && small.contains("F12 close"),
        "{small}"
    );
    assert!(
        !small.contains('—'),
        "non-ASCII separator in keyboard instructions: {small}"
    );
    app.handle_key(KeyEvent::from(KeyCode::End));
    let end = screen(&app, 40, 12);
    assert!(end.contains("up"), "{end}");
    app.handle_key(KeyEvent::from(KeyCode::Up));
    assert_ne!(end, screen(&app, 40, 12));
}

#[test]
fn no_task_really_shows_no_scroll_or_export_hint() {
    let mut app = App::for_test();
    app.handle_command(Command::OpenJobs);
    let empty = screen(&app, 40, 12);
    assert!(empty.contains("No file jobs"), "{empty}");
    assert!(
        !empty.contains("j scroll") && !empty.contains("e export"),
        "{empty}"
    );
}

#[test]
fn narrowing_a_scrolled_result_preserves_the_reading_position_and_last_page() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    for n in 0..40 {
        fs::write(
            source
                .path()
                .join(format!("part-{n:02}-{}-last{n:02}.log", "word".repeat(22))),
            "ok",
        )
        .unwrap();
    }
    let mut app = App::new(source.path().into()).unwrap();
    finish_copy(&mut app, destination.path(), None);
    app.handle_command(Command::OpenJobs);
    let initial = screen(&app, 160, 20);
    assert!(
        initial
            .replace(['|', ' ', '\n', '│'], "")
            .contains("part-00"),
        "{initial}"
    );
    for _ in 0..26 {
        app.handle_command(Command::Down);
    }
    let wide = screen(&app, 160, 20);
    let joined = wide.replace(['|', ' ', '\n', '│'], "");
    let first = joined
        .split_once("part-")
        .and_then(|(_, s)| s.get(..2))
        .unwrap();
    let narrow = screen(&app, 40, 18);
    assert!(
        narrow
            .replace(['|', ' ', '\n', '│'], "")
            .contains(&format!("part-{first}")),
        "{wide}\n{narrow}"
    );
    screen(&app, 160, 20);
    app.handle_command(Command::Last);
    let end = screen(&app, 160, 20);
    assert!(
        end.replace(['|', ' ', '\n', '│'], "")
            .contains("last39.log"),
        "{end}"
    );
    let end = screen(&app, 40, 12);
    assert!(
        end.replace(['|', ' ', '\n', '│'], "")
            .contains("last39.log"),
        "{end}"
    );
}

#[test]
fn the_last_page_of_help_stays_pinned_when_narrowed() {
    let mut app = App::for_test();
    app.handle_command(Command::OpenHelp);
    screen(&app, 120, 20);
    app.handle_command(Command::Last);
    let wide = screen(&app, 120, 20);
    assert!(wide.contains("Up: up"), "{wide}");
    let phone = screen(&app, 40, 10);
    assert!(phone.contains("Up: up"), "{phone}");
}

#[test]
fn single_short_task_does_not_advertise_nonexistent_scroll() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    fs::write(source.path().join("first.txt"), "ok").unwrap();
    let mut app = App::new(source.path().into()).unwrap();
    finish_copy(&mut app, destination.path(), None);
    app.handle_command(Command::OpenJobs);
    let full = screen(&app, 100, 30);
    assert!(!full.contains("j scroll"), "{full}");
    assert!(full.contains("e export"));
}

#[test]
fn remapped_job_controls_and_escaped_paths_survive_reflow() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let filename = "row\n\u{1b}end.txt";
    fs::write(source.path().join(filename), "data").unwrap();
    let mut app = App::new(source.path().into()).unwrap();
    app.set_keymap(Keymap::from_json(r#"{"jobs":{"export_job":["F11"],"toggle_job_filter":["F8"],"down":["F7"],"cancel":["F5"]}}"#).unwrap());
    finish_copy(&mut app, destination.path(), None);
    app.handle_command(Command::OpenJobs);
    for (w, h) in [(100, 20), (40, 16), (160, 28)] {
        app.handle_command(Command::First);
        let text = screen(&app, w, h);
        let joined = text.replace(['|', ' ', '\n', '│'], "");
        assert!(joined.contains("row\\n\\u{1b}end.txt"), "{text}");
        assert!(!text.contains('\u{1b}'));
        assert!(
            text.contains("F11 export") && text.contains("F8 failures") && text.contains("F5"),
            "{text}"
        );
        app.handle_key(KeyEvent::from(KeyCode::F(8)));
        let filtered = screen(&app, w, h);
        assert!(
            filtered.contains("F8 all") && !filtered.contains("end.txt"),
            "{filtered}"
        );
        app.handle_key(KeyEvent::from(KeyCode::F(8)));
    }
}
