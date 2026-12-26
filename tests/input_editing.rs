use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};
use std::{
    fs,
    time::{Duration, Instant},
};
use tersh::{
    app::{App, Command, Mode},
    keymap::{KeyMatch, Keymap},
};

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::from(code));
}
fn text(app: &mut App, value: &str) {
    for ch in value.chars() {
        key(app, KeyCode::Char(ch));
    }
}
fn clear_left(app: &mut App) {
    app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
}

#[test]
fn rename_can_change_just_the_stem_and_preserves_the_extension() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("old.csv"), "data").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    text(&mut app, "n");
    for _ in 0..4 {
        key(&mut app, KeyCode::Left);
    }
    clear_left(&mut app);
    assert_eq!(app.input(), ".csv");
    text(&mut app, "new");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(fs::read(root.path().join("new.csv")).unwrap(), b"data");
}

#[test]
fn name_collision_keeps_text_focus_and_no_clobber_protection() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("a"), "A").unwrap();
    fs::write(root.path().join("b"), "B").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    app.handle_command(Command::Rename);
    key(&mut app, KeyCode::Backspace);
    text(&mut app, "b");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.mode(), Mode::Rename);
    assert_eq!(app.input(), "b");
    assert!(app.navigation_error().is_some());
    text(&mut app, "2");
    assert!(app.navigation_error().is_none());
    key(&mut app, KeyCode::Enter);
    assert_eq!(fs::read(root.path().join("b2")).unwrap(), b"A");
    assert_eq!(fs::read(root.path().join("b")).unwrap(), b"B");
    assert_eq!(app.entries()[app.cursor()].name, "b2");
}

#[test]
fn fixing_a_destination_reuses_the_original_source_identity() {
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let file = root.path().join("source");
    fs::write(&file, "before").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    app.handle_command(Command::CopyTo);
    let wrong = dest.path().join("typo");
    text(&mut app, wrong.to_str().unwrap());
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.mode(), Mode::CopyTo);
    assert_eq!(app.input(), wrong.to_str().unwrap());
    assert!(app.navigation_error().is_some());
    fs::write(&file, "unrelated replacement").unwrap();
    for _ in 0..5 {
        key(&mut app, KeyCode::Backspace);
    }
    assert!(app.navigation_error().is_none());
    key(&mut app, KeyCode::Enter);
    let limit = Instant::now() + Duration::from_secs(2);
    while app.job_active() {
        app.poll_job();
        assert!(Instant::now() < limit);
        std::thread::yield_now();
    }
    assert_eq!(app.last_job().unwrap().failed.len(), 1);
    assert!(!dest.path().join("source").exists());
}

#[test]
fn editing_unicode_moves_and_deletes_whole_graphemes() {
    let mut app = App::for_test();
    app.handle_command(Command::OpenGoto);
    text(&mut app, "家e\u{301}👩‍🔬.txt");
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Delete);
    assert_eq!(app.input(), "家👩‍🔬.txt");
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Backspace);
    assert_eq!(app.input(), "家.txt");
    key(&mut app, KeyCode::End);
    text(&mut app, "!");
    assert_eq!(app.input(), "家.txt!");
}

#[test]
fn scrolling_a_long_field_keeps_the_caret_and_neighbor_visible() {
    let mut app = App::for_test();
    app.handle_command(Command::OpenGoto);
    text(&mut app, &format!("{}name.csv", "example/".repeat(16)));
    for _ in 0..4 {
        key(&mut app, KeyCode::Left);
    }
    for w in [30, 40, 80] {
        let mut term = Terminal::new(TestBackend::new(w, 10)).unwrap();
        term.draw(|f| tersh::ui::draw(f, &app)).unwrap();
        let pos = term.get_cursor_position().unwrap();
        let buffer = term.backend().buffer();
        assert_eq!(buffer[(pos.x, pos.y)].symbol(), ".");
        assert_eq!(buffer[(pos.x - 1, pos.y)].symbol(), "e");
    }
    key(&mut app, KeyCode::Home);
    let mut term = Terminal::new(TestBackend::new(40, 10)).unwrap();
    term.draw(|f| tersh::ui::draw(f, &app)).unwrap();
    let pos = term.get_cursor_position().unwrap();
    assert_eq!(term.backend().buffer()[(pos.x, pos.y)].symbol(), "e");
}

#[test]
fn editing_a_filter_updates_live_matches_and_escape_restores_marks() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("alpha"), "").unwrap();
    fs::write(root.path().join("other"), "").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    app.handle_command(Command::SelectAll);
    text(&mut app, "/alxha");
    assert!(app.entries().is_empty());
    key(&mut app, KeyCode::Home);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Delete);
    text(&mut app, "p");
    assert_eq!(app.entries()[0].name, "alpha");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.entries().len(), 2);
    assert_eq!(app.selected_len(), 2);
}

#[test]
fn new_edit_defaults_yield_to_preexisting_bindings_including_chords() {
    let overrides =
        Keymap::from_json(r#"{"input":{"submit":["Left"],"cancel":["Home End","Ctrl+u"]}}"#)
            .unwrap();
    assert_eq!(
        overrides.resolve("input", &[KeyEvent::from(KeyCode::Left)]),
        KeyMatch::Action("submit".into())
    );
    assert_eq!(
        overrides.resolve("input", &[KeyEvent::from(KeyCode::Home)]),
        KeyMatch::Pending
    );
    assert!(overrides.label("input", "cursor_left").is_none());
    assert!(overrides.label("input", "clear_before_cursor").is_none());
    let custom = Keymap::from_json(r#"{"input":{"cursor_left":["F5"]}}"#).unwrap();
    let mut app = App::for_test();
    app.set_keymap(custom);
    app.handle_command(Command::OpenGoto);
    text(&mut app, "ac");
    key(&mut app, KeyCode::F(5));
    text(&mut app, "b");
    assert_eq!(app.input(), "abc");
    assert!(Keymap::from_json(r#"{"input":{"submit":["F5"],"cursor_left":["F5"]}}"#).is_err());
}
