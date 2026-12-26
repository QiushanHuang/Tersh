//! User-visible batch operations on disposable directories.
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use tersh::app::{App, Command, Mode};

fn ready(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while app.job_active()
        || app.directory_loading()
        || app.preview_loading()
        || app.trash_loading()
    {
        app.poll_job();
        app.poll_readers();
        assert!(
            Instant::now() < deadline,
            "unfinished request in {:?}",
            app.mode()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn type_path(app: &mut App, path: &Path) {
    for ch in path.to_str().unwrap().chars() {
        app.handle_command(Command::Input(ch));
    }
}
fn change_identity(path: &Path, saved: &Path) {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    fs::rename(path, saved).unwrap();
    fs::write(path, "new").unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
}

#[cfg(unix)]
#[test]
fn submitting_a_marked_batch_never_silently_captures_a_replacement() {
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let a = root.path().join("a.txt");
    fs::write(&a, "old").unwrap();
    fs::write(root.path().join("b.txt"), "ok").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    ready(&mut app);
    app.handle_command(Command::SelectAll);
    app.handle_command(Command::ReverseSort);
    change_identity(&a, &root.path().join("saved"));
    app.handle_command(Command::CopyTo);
    type_path(&mut app, dest.path());
    app.handle_command(Command::Submit);
    ready(&mut app);
    assert!(
        !dest.path().join("a.txt").exists(),
        "a newly substituted file was copied"
    );
    assert_eq!(fs::read(dest.path().join("b.txt")).unwrap(), b"ok");
    assert_eq!(app.selected_job().unwrap().counts.failed, 1);
    assert_eq!(app.selected_job().unwrap().counts.succeeded, 1);
    assert_eq!(fs::read(a).unwrap(), b"new");
}

#[cfg(unix)]
#[test]
fn trash_confirmation_targets_the_observed_file_even_before_pressing_trash() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.txt");
    fs::write(&a, "old").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    ready(&mut app);
    change_identity(&a, &root.path().join("saved"));
    app.handle_command(Command::Trash);
    assert_eq!(app.mode(), Mode::ConfirmTrash);
    for c in "trash".chars() {
        app.handle_command(Command::Input(c));
    }
    app.handle_command(Command::Submit);
    ready(&mut app);
    assert!(a.exists(), "trashed a different object at the same path");
    assert_eq!(app.last_job().unwrap().failed.len(), 1);
}

#[test]
fn an_explicit_refresh_accepts_the_new_identity() {
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let a = root.path().join("a.txt");
    fs::write(&a, "old").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    ready(&mut app);
    app.handle_command(Command::ToggleSelect);
    change_identity(&a, &root.path().join("saved"));
    app.handle_command(Command::Refresh);
    ready(&mut app);
    app.handle_command(Command::CopyTo);
    type_path(&mut app, dest.path());
    app.handle_command(Command::Submit);
    ready(&mut app);
    assert_eq!(fs::read(dest.path().join("a.txt")).unwrap(), b"new");
    assert_eq!(app.selected_job().unwrap().counts.failed, 0);
}

fn populate(dir: &Path, count: usize, content: &str) {
    for i in 0..count {
        fs::write(dir.join(format!("row-{i:03}.txt")), content).unwrap();
    }
}
fn start_copy_to(app: &mut App, destination: &Path) {
    app.handle_command(Command::SelectAll);
    app.handle_command(Command::CopyTo);
    type_path(app, destination);
    app.handle_command(Command::Submit);
}

#[test]
fn cancelling_the_initial_directory_check_cannot_start_a_writer() {
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    populate(root.path(), 160, "keep");
    let mut app = App::new_async(root.path().into()).unwrap();
    ready(&mut app);
    start_copy_to(&mut app, dest.path());
    assert!(app.job_active());
    assert!(
        app.job_progress().is_none(),
        "copy began before the check result was accepted"
    );
    app.handle_command(Command::Cancel);
    assert_eq!(app.mode(), Mode::Normal);
    assert!(!app.job_active());
    // A stale success may still arrive. A new check must be independent.
    let second = tempfile::tempdir().unwrap();
    start_copy_to(&mut app, second.path());
    ready(&mut app);
    assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 0);
    assert_eq!(fs::read_dir(second.path()).unwrap().count(), 160);
    assert_eq!(app.job_history().entries().len(), 1);
}

#[test]
fn checking_all_conflicts_is_cancellable_and_never_offers_submit() {
    use crossterm::event::{KeyCode, KeyEvent};
    use ratatui::{Terminal, backend::TestBackend};
    let root = tempfile::tempdir().unwrap();
    populate(root.path(), 160, "original");
    let mut app = App::new_async(root.path().into()).unwrap();
    ready(&mut app);
    app.set_keymap(tersh::keymap::Keymap::from_json(r#"{"input":{"cancel":["F8"]}}"#).unwrap());
    app.handle_command(Command::SelectAll);
    app.handle_command(Command::Copy);
    app.handle_command(Command::Paste);
    for (width, height) in [(40, 10), (112, 26)] {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| tersh::ui::draw(f, &app)).unwrap();
        let body = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(
            body.contains("Checking") && body.contains("160") && body.contains("F8"),
            "{body}"
        );
        assert!(
            body.contains("Tersh") && body.contains("No files changed yet"),
            "Keep the source location and the read-only state visible: {body}"
        );
        assert!(body.contains("row-000.txt"), "{body}");
        assert!(
            !body.contains("Enter confirm") && !body.contains("type replace"),
            "{body}"
        );
    }
    for c in "replace".chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    app.handle_key(KeyEvent::from(KeyCode::Enter));
    assert!(app.input().is_empty());
    app.handle_key(KeyEvent::from(KeyCode::F(8)));
    assert_eq!(app.mode(), Mode::Normal);
    assert!(app.job_history().entries().is_empty());
    assert_eq!(app.copy_buffer_len(), 160);
    assert_eq!(
        fs::read(root.path().join("row-000.txt")).unwrap(),
        b"original"
    );
}

#[test]
fn completed_check_does_not_authorize_a_target_replaced_during_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    populate(root.path(), 80, "source");
    populate(dest.path(), 80, "old");
    let mut app = App::new_async(root.path().into()).unwrap();
    ready(&mut app);
    start_copy_to(&mut app, dest.path());
    ready(&mut app);
    assert_eq!(app.mode(), Mode::Conflict);
    assert_eq!(app.conflict_count(), 80);
    let replaced = dest.path().join("row-070.txt");
    change_identity(&replaced, &dest.path().join("saved"));
    for c in "replace".chars() {
        app.handle_command(Command::Input(c));
    }
    app.handle_command(Command::Submit);
    ready(&mut app);
    assert_eq!(fs::read(replaced).unwrap(), b"new");
    assert_eq!(
        fs::read(dest.path().join("row-069.txt")).unwrap(),
        b"source"
    );
    assert_eq!(app.selected_job().unwrap().counts.failed, 1);
    assert_eq!(app.selected_job().unwrap().counts.succeeded, 79);
}

#[test]
fn cannot_move_the_batch_into_a_different_directory_at_the_same_path() {
    let root = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("destination");
    fs::create_dir(&dest).unwrap();
    populate(root.path(), 80, "kept");
    let mut app = App::new_async(root.path().into()).unwrap();
    ready(&mut app);
    app.handle_command(Command::SelectAll);
    app.handle_command(Command::MoveTo);
    type_path(&mut app, &dest);
    app.handle_command(Command::Submit);
    fs::rename(&dest, out.path().join("old")).unwrap();
    fs::create_dir(&dest).unwrap();
    ready(&mut app);
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 80);
    assert_eq!(fs::read_dir(dest).unwrap().count(), 0);
    assert!(app.logs().iter().any(|line| line.contains("changed")));
}

#[test]
fn partial_chords_from_the_check_must_never_complete_a_replace_confirmation() {
    use crossterm::event::{KeyCode, KeyEvent};
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    populate(root.path(), 80, "new");
    populate(dest.path(), 80, "old");
    let mut app = App::new_async(root.path().into()).unwrap();
    ready(&mut app);
    app.set_keymap(
        tersh::keymap::Keymap::from_json(r#"{"input":{"submit":["Enter","r a"]}}"#).unwrap(),
    );
    start_copy_to(&mut app, dest.path());
    app.handle_key(KeyEvent::from(KeyCode::Char('r')));
    ready(&mut app);
    assert_eq!(app.mode(), Mode::Conflict);
    for c in "eplace".chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    assert_eq!(app.input(), "eplace");
    app.handle_key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(app.mode(), Mode::Conflict);
    assert_eq!(fs::read(dest.path().join("row-000.txt")).unwrap(), b"old");
}

#[test]
fn mixed_replace_decisions_are_limited_to_previously_seen_targets() {
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    populate(root.path(), 80, "source");
    fs::write(dest.path().join("row-000.txt"), "old").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    ready(&mut app);
    start_copy_to(&mut app, dest.path());
    ready(&mut app);
    assert_eq!(app.conflict_count(), 1);
    let added = dest.path().join("row-001.txt");
    fs::write(&added, "unexpected").unwrap();
    for c in "replace".chars() {
        app.handle_command(Command::Input(c));
    }
    app.handle_command(Command::Submit);
    ready(&mut app);
    assert_eq!(fs::read(added).unwrap(), b"unexpected");
    assert_eq!(
        fs::read(dest.path().join("row-000.txt")).unwrap(),
        b"source"
    );
    assert_eq!(app.selected_job().unwrap().counts.failed, 1);
    assert_eq!(app.selected_job().unwrap().counts.succeeded, 79);
}

#[test]
fn a_directory_replaced_during_the_conflict_prompt_cannot_receive_files() {
    let root = tempfile::tempdir().unwrap();
    let parent = tempfile::tempdir().unwrap();
    let dest = parent.path().join("out");
    fs::create_dir(&dest).unwrap();
    populate(root.path(), 80, "source");
    fs::write(dest.join("row-000.txt"), "old").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    ready(&mut app);
    start_copy_to(&mut app, &dest);
    ready(&mut app);
    assert_eq!(app.conflict_count(), 1);
    fs::rename(&dest, parent.path().join("preserved")).unwrap();
    fs::create_dir(&dest).unwrap();
    for c in "skip".chars() {
        app.handle_command(Command::Input(c));
    }
    app.handle_command(Command::Submit);
    ready(&mut app);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    assert_eq!(
        fs::read(parent.path().join("preserved/row-000.txt")).unwrap(),
        b"old"
    );
    assert_eq!(app.mode(), Mode::Normal);
}
