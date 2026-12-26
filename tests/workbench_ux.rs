//! File workbench acceptance through normal commands and rendered terminal cells.
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{Terminal, backend::TestBackend};
use std::{
    fs,
    time::{Duration, Instant},
};
use tersh::{
    app::{App, Command, Mode},
    keymap::Keymap,
    ui,
};

fn screen(app: &App, width: u16, height: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|frame| ui::draw(frame, app)).unwrap();
    term.backend()
        .buffer()
        .content()
        .chunks(usize::from(width))
        .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn type_text(app: &mut App, text: &str) {
    for ch in text.chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(ch)));
    }
}

fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while app.directory_loading() || app.preview_loading() || app.trash_loading() {
        app.poll_readers();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn applying_a_filter_keeps_the_result_available_for_the_next_key() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("a.md"), "other").unwrap();
    fs::write(root.path().join("beta.csv"), "target").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    settle(&mut app);
    type_text(&mut app, "/csv");
    assert_eq!(app.entries().len(), 1);
    app.handle_key(KeyEvent::from(KeyCode::Enter));
    assert!(
        !app.directory_loading(),
        "accepting the live results started a second directory read"
    );
    app.handle_key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(app.mode(), Mode::Preview);
    settle(&mut app);
    assert!(app.preview().lines[0].contains("target"));
}

#[test]
fn filter_edit_and_sort_follow_the_same_file_while_it_remains_visible() {
    let root = tempfile::tempdir().unwrap();
    for (name, text) in [("a.md", "abc"), ("beta.CSV", "ab"), ("zeta.csv", "a")] {
        fs::write(root.path().join(name), text).unwrap();
    }
    let mut app = App::new(root.path().into()).unwrap();
    app.handle_command(Command::Down);
    type_text(&mut app, "/.c");
    assert_eq!(app.entries()[app.cursor()].name, "beta.CSV");
    app.handle_command(Command::Submit);
    for command in [Command::CycleSort, Command::ReverseSort, Command::CycleSort] {
        app.handle_command(command);
        assert_eq!(app.entries()[app.cursor()].name, "beta.CSV");
        assert!(app.preview().path.ends_with("beta.CSV"));
    }
    type_text(&mut app, "/");
    app.handle_command(Command::Backspace);
    app.handle_command(Command::Backspace);
    assert_eq!(app.entries().len(), 3);
    assert_eq!(app.entries()[app.cursor()].name, "beta.CSV");
}

#[test]
fn menu_explains_empty_paste_and_does_not_offer_to_run_it() {
    let mut app = App::for_test();
    type_text(&mut app, "opaste");
    let text = screen(&app, 100, 24);
    assert!(text.contains("Paste buffer"), "{text}");
    assert!(!text.contains("Enter run"), "{text}");
    app.handle_command(Command::ForceQuit);
    let mut app = App::for_test();
    type_text(&mut app, "ozzz-no-matches");
    let text = screen(&app, 100, 24);
    assert!(!text.contains("Enter run"), "{text}");
    assert!(text.contains("Backspace"), "{text}");
}

#[test]
fn narrow_names_distinguish_the_extension_and_end_of_the_filename() {
    let root = tempfile::tempdir().unwrap();
    for suffix in ["-01.csv", "-02.json"] {
        fs::write(
            root.path()
                .join(format!("group-{}{suffix}", "长".repeat(24))),
            "",
        )
        .unwrap();
    }
    let app = App::new(root.path().into()).unwrap();
    for width in [40, 80, 100, 120] {
        let text = screen(&app, width, 14);
        assert!(
            text.contains("-01.csv") && text.contains("-02.json"),
            "{text}"
        );
        assert!(text.contains("group-"), "{text}");
    }
}

#[test]
fn a_short_file_screen_keeps_space_for_the_cursor_even_with_a_filter() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("keep.txt"), "data").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    type_text(&mut app, "/keep");
    app.handle_command(Command::Submit);
    for (w, h) in [(40, 8), (40, 10), (70, 12), (100, 9)] {
        let text = screen(&app, w, h);
        assert!(text.contains(">   keep.txt"), "{w}x{h}\n{text}");
    }
}

#[test]
fn path_fields_show_the_editable_end_and_caret_even_on_a_phone() {
    let mut app = App::for_test();
    app.handle_command(Command::OpenGoto);
    type_text(&mut app, &format!("/{}folder-END", "long/".repeat(30)));
    for (w, h) in [(40, 10), (80, 14), (100, 24)] {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| ui::draw(f, &app)).unwrap();
        let caret = term.get_cursor_position().unwrap();
        let idx = (caret.y * w + caret.x) as usize;
        let cells = term.backend().buffer().content();
        assert!(
            idx >= 3
                && cells[idx - 3..idx]
                    .iter()
                    .map(|c| c.symbol())
                    .collect::<String>()
                    == "END",
            "end of input missing at {w}x{h}, caret {caret:?}"
        );
        assert!(caret.x < w - 1);
    }
}

#[test]
fn short_destructive_dialog_shows_identity_decision_and_remapped_escape() {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("deep-".repeat(28));
    fs::create_dir(&parent).unwrap();
    fs::write(parent.join("important.csv"), "keep").unwrap();
    let mut app = App::new(parent.clone()).unwrap();
    app.set_keymap(Keymap::from_json(r#"{"input":{"submit":["F3"],"cancel":["F8"]}}"#).unwrap());
    app.handle_command(Command::PermanentDelete);
    type_text(&mut app, "dele");
    for (w, h) in [(40, 10), (80, 14), (100, 24)] {
        let text = screen(&app, w, h);
        for part in [
            "DANGER",
            "important.csv",
            "type delete",
            "typed: dele",
            "F3",
            "F8",
        ] {
            assert!(text.contains(part), "missing {part} at {w}x{h}\n{text}");
        }
    }
    app.handle_key(KeyEvent::from(KeyCode::F(8)));
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(fs::read(parent.join("important.csv")).unwrap(), b"keep");
}

#[test]
fn conflict_display_stays_bound_to_the_original_decision() {
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    fs::write(root.path().join("copy.txt"), "source").unwrap();
    let old = dest.path().join("copy.txt");
    fs::write(&old, "existing").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    app.handle_command(Command::CopyTo);
    type_text(&mut app, dest.path().to_str().unwrap());
    app.handle_command(Command::Submit);
    assert_eq!(app.mode(), Mode::Conflict);
    fs::rename(&old, dest.path().join("elsewhere")).unwrap();
    assert_eq!(app.conflict_count(), 1);
    type_text(&mut app, "rep");
    let text = screen(&app, 40, 10);
    for part in ["copy.txt", "type skip", "type replace", "rep"] {
        assert!(text.contains(part), "missing {part}\n{text}");
    }
    app.handle_command(Command::Cancel);
    assert!(!old.exists());
}

#[test]
fn preview_end_fills_the_last_page_and_search_input_keeps_context() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("story.log");
    fs::write(
        &file,
        (0..60).map(|i| format!("row-{i:02}\n")).collect::<String>(),
    )
    .unwrap();
    let mut app = App::new(file).unwrap();
    let initial = screen(&app, 40, 14);
    let rows = initial.matches("row-").count();
    assert!(rows >= 5, "{initial}");
    app.handle_command(Command::Last);
    let end = screen(&app, 40, 14);
    assert_eq!(end.matches("row-").count(), rows, "{end}");
    assert!(end.contains("row-59") && end.contains("story.log"), "{end}");
    type_text(&mut app, "/row-58");
    let finding = screen(&app, 40, 14);
    assert!(
        finding.contains("row-59") && finding.contains("row-58"),
        "{finding}"
    );
    app.handle_command(Command::Submit);
    let found = screen(&app, 40, 14);
    assert!(found.contains("row-58") && found.contains("1/1"), "{found}");
}

#[test]
fn scroll_on_the_last_row_does_not_restart_a_verified_preview() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("only.txt"), "data").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    settle(&mut app);
    app.handle_command(Command::Down);
    assert!(!app.preview_loading());
}

#[test]
fn escape_clears_marks_before_the_applied_filter_preserving_focus() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("a.md"), "").unwrap();
    fs::write(root.path().join("z.csv"), "").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    type_text(&mut app, "/csv");
    app.handle_command(Command::Submit);
    app.handle_command(Command::ToggleSelect);
    app.handle_command(Command::Cancel);
    assert_eq!(app.filter(), "csv");
    assert_eq!(app.selected_len(), 0);
    app.handle_command(Command::Cancel);
    assert_eq!(app.filter(), "");
    assert_eq!(app.entries().len(), 2);
    assert_eq!(app.entries()[app.cursor()].name, "z.csv");
}

#[test]
fn directory_preview_lists_a_bounded_sample_and_respects_hidden_files() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("exports");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("result.csv"), "secret data").unwrap();
    fs::write(folder.join(".hidden"), "private").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    settle(&mut app);
    let text = screen(&app, 100, 24);
    assert!(text.contains("result.csv"), "{text}");
    assert!(!text.contains("secret data") && !text.contains(".hidden"));
    app.handle_command(Command::ToggleHidden);
    settle(&mut app);
    assert!(screen(&app, 100, 24).contains(".hidden"));
    for i in 0..200 {
        fs::write(folder.join(format!("file-{i:03}")), "").unwrap();
    }
    app.handle_command(Command::Refresh);
    settle(&mut app);
    assert!(app.preview().truncated);
    assert!(app.preview().lines.len() < 100);
}

#[test]
fn applying_a_search_while_loading_lands_on_the_real_first_match() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("a.log"), "first").unwrap();
    fs::write(root.path().join("b.log"), "before\n".repeat(70) + "needle").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    settle(&mut app);
    app.handle_command(Command::Down);
    app.handle_command(Command::Open);
    type_text(&mut app, "/needle");
    app.handle_command(Command::Submit);
    settle(&mut app);
    assert_eq!(app.preview_matches(), &[70]);
    let view = screen(&app, 80, 18);
    assert!(view.contains("  71  needle"), "{view}");
}

#[test]
fn search_and_filtered_marks_do_not_mix_after_cancel_and_refresh() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("alpha.txt"), "abcd").unwrap();
    fs::write(root.path().join("beta.txt"), "xyz").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    app.handle_command(Command::SelectAll);
    type_text(&mut app, "/beta");
    assert_eq!(app.entries().len(), 1);
    app.handle_command(Command::Cancel);
    assert_eq!(app.selected_len(), 2);
    assert!(screen(&app, 160, 28).contains("sel 2 7 B"));
    fs::write(root.path().join("beta.txt"), "123456").unwrap();
    app.handle_command(Command::Refresh);
    assert!(screen(&app, 160, 28).contains("sel 2 10 B"));
    app.handle_command(Command::ToggleSelect);
    assert!(screen(&app, 160, 28).contains("sel 1 6 B"));
}

#[test]
fn preview_paging_reaches_wrapped_fragments_without_skipping_the_middle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("line.txt");
    let body = (0..100)
        .map(|n| format!("chunk{n:02} "))
        .collect::<String>();
    fs::write(&path, format!("{body}\nnext-line\n")).unwrap();
    let mut app = App::new(path).unwrap();
    let mut pages = vec![screen(&app, 40, 12)];
    for _ in 0..12 {
        app.handle_command(Command::HalfDown);
        pages.push(screen(&app, 40, 12));
    }
    assert!(
        pages.iter().any(|view| view.contains("chunk50")),
        "skipped middle of long line"
    );
    assert!(pages.last().unwrap().contains("next-line"));
    app.handle_command(Command::First);
    assert_eq!(pages[0], screen(&app, 40, 12));
}

#[test]
fn complete_utf8_characters_split_by_detection_limit_are_still_text() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("utf8.txt");
    let text = "a\n".repeat(32767) + "中\n";
    fs::write(&path, text).unwrap();
    assert_eq!(
        tersh::preview::preview_file(&path).unwrap().kind,
        tersh::preview::PreviewKind::Text
    );
}

#[test]
fn long_preview_search_highlights_the_matching_fragment() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("wide.txt");
    fs::write(&path, "x".repeat(800) + "MATCH HERE\n").unwrap();
    let mut app = App::new(path).unwrap();
    screen(&app, 40, 12);
    type_text(&mut app, "/match");
    app.handle_command(Command::Submit);
    let text = screen(&app, 40, 12);
    assert!(text.contains("MATCH HERE"), "{text}");
}

#[test]
fn a_menu_open_during_job_completion_cannot_silently_switch_file_targets() {
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let first = root.path().join("a.txt");
    let second = root.path().join("b.txt");
    fs::write(&first, "one").unwrap();
    fs::write(&second, "two").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    settle(&mut app);
    app.handle_command(Command::MoveTo);
    type_text(&mut app, dest.path().to_str().unwrap());
    app.handle_command(Command::Submit);
    assert!(app.job_active());
    type_text(&mut app, "orename");
    assert!(app.actions().is_some());
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.job_active() {
        app.poll_job();
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    settle(&mut app);
    assert!(dest.path().join("a.txt").exists());
    assert_eq!(app.entries()[0].name, "b.txt");
    app.handle_key(KeyEvent::from(KeyCode::Enter));
    assert!(
        app.actions().is_some(),
        "stale menu was dispatched to the next row"
    );
    assert!(!app.actions().unwrap().can_run());
    assert_eq!(app.mode(), Mode::Normal);
    assert_eq!(fs::read(&second).unwrap(), b"two");
}

#[test]
fn places_field_shows_the_end_of_a_long_query_and_not_a_stale_previous_path() {
    let mut app = App::for_test();
    app.handle_command(Command::OpenPlaces);
    type_text(&mut app, &format!("{}-END", "long/".repeat(20)));
    let text = screen(&app, 40, 12);
    assert!(text.contains("Find: ") && text.contains("-END"), "{text}");
    assert!(text.contains("No matching"), "{text}");
}

#[test]
fn empty_jobs_do_not_advertise_retry_export_or_history_navigation() {
    let mut app = App::for_test();
    type_text(&mut app, "J");
    let text = screen(&app, 100, 18);
    for part in ["r retry", "e export", "[ newer", "] older"] {
        assert!(!text.contains(part), "{text}");
    }
    assert!(text.contains("No file jobs") && text.contains("back"));
}

#[test]
fn help_end_shows_the_full_last_page_and_one_up_moves_immediately() {
    let mut app = App::for_test();
    app.handle_command(Command::OpenHelp);
    screen(&app, 40, 10);
    app.handle_command(Command::Last);
    let bottom = screen(&app, 40, 10);
    app.handle_command(Command::Up);
    let previous = screen(&app, 40, 10);
    assert_ne!(bottom, previous);
    assert!(
        bottom.contains("up") && bottom.contains("toggle"),
        "{bottom}"
    );
}

#[test]
fn command_picker_shows_the_target_and_one_set_of_keyboard_hints() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("chosen.csv"), "abc").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    type_text(&mut app, "ocopy path");
    for (w, h) in [(100, 28), (120, 30), (40, 12)] {
        let text = screen(&app, w, h);
        assert!(text.contains("chosen.csv"), "{text}");
        assert_eq!(text.matches("Enter run").count(), 1, "{text}");
    }
}

#[test]
fn a_completed_job_never_paints_buffer_text_with_its_own_background_color() {
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    fs::write(root.path().join("copy.txt"), "one").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    app.handle_command(Command::Copy);
    app.handle_command(Command::CopyTo);
    type_text(&mut app, dest.path().to_str().unwrap());
    app.handle_command(Command::Submit);
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.job_active() {
        app.poll_job();
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let mut term = Terminal::new(TestBackend::new(128, 24)).unwrap();
    term.draw(|f| ui::draw(f, &app)).unwrap();
    for c in term.backend().buffer().content() {
        if !c.symbol().trim().is_empty() && c.bg != ratatui::style::Color::Reset {
            assert_ne!(c.fg, c.bg, "invisible text for {c:?}");
        }
    }
}

#[test]
fn a_status_interaction_cannot_obscure_a_partial_result_on_a_phone() {
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let file = root.path().join("data.txt");
    fs::write(&file, "before").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    app.handle_command(Command::CopyTo);
    fs::write(&file, "updated after opening the prompt").unwrap();
    type_text(&mut app, dest.path().to_str().unwrap());
    app.handle_command(Command::Submit);
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.job_active() {
        app.poll_job();
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let view = screen(&app, 40, 12);
    assert!(
        view.contains("1 failed") && view.contains("J jobs"),
        "{view}"
    );
    assert!(!dest.path().join("data.txt").exists());
}

#[test]
fn binary_preview_reports_when_only_the_first_bytes_are_displayed() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("blob.bin");
    fs::write(&path, vec![0; 8192]).unwrap();
    let preview = tersh::preview::preview_file(&path).unwrap();
    assert_eq!(preview.kind, tersh::preview::PreviewKind::Binary);
    assert!(
        preview.truncated,
        "showing 256 bytes is only a sample of the 8 KiB file"
    );
}

#[test]
fn structured_preview_reports_the_input_limit_at_a_utf8_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.json");
    let data = String::from("\"") + &"a".repeat(256 * 1024 - 2) + "好\"";
    fs::write(&path, data).unwrap();
    let preview = tersh::preview::preview_file_structured(&path).unwrap();
    assert!(preview.truncated);
    assert!(preview.lines[0].contains("256 KiB"), "{}", preview.lines[0]);
}

#[test]
fn text_line_clipping_sets_the_preview_truncation_flag() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("long.txt");
    fs::write(&path, "abcde".repeat(1200)).unwrap();
    let preview = tersh::preview::preview_file(&path).unwrap();
    assert!(preview.truncated);
    assert!(preview.lines[0].contains("[truncated]"));
}

#[test]
fn listing_an_empty_folder_does_not_offer_it_as_a_file() {
    let root = tempfile::tempdir().unwrap();
    let app = App::new(root.path().into()).unwrap();
    let view = screen(&app, 100, 20);
    assert!(
        !view.contains("Enter inspect") && !view.contains("Enter open"),
        "{view}"
    );
}

#[test]
fn typing_during_the_first_directory_read_cannot_leave_a_loading_preview() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("alpha.txt"), "already here").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    type_text(&mut app, "/alp");
    settle(&mut app);
    assert_eq!(app.filter(), "alp");
    assert!(
        app.preview().lines[0].contains("already here"),
        "{:?}",
        app.preview()
    );
}

#[test]
fn end_on_a_single_file_is_idle_and_preview_cache_tracks_updated_content() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("a.txt"), "original").unwrap();
    let mut app = App::new_async(root.path().into()).unwrap();
    settle(&mut app);
    app.handle_command(Command::Last);
    assert!(!app.preview_loading());
    app.handle_command(Command::First);
    assert!(!app.preview_loading());
    fs::write(root.path().join("a.txt"), "modified").unwrap();
    app.handle_command(Command::Refresh);
    settle(&mut app);
    assert!(app.preview().lines[0].contains("modified"));
}

#[test]
fn compact_sort_always_shows_the_metric_being_compared() {
    use std::time::SystemTime;
    let root = tempfile::tempdir().unwrap();
    for (name, hours) in [("new.txt", 1), ("old.txt", 24 * 3)] {
        let path = root.path().join(name);
        fs::write(&path, "data").unwrap();
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_modified(SystemTime::now() - Duration::from_secs(3600 * hours)),
            )
            .unwrap();
    }
    let mut app = App::new(root.path().into()).unwrap();
    app.handle_command(Command::CycleSort);
    let size = screen(&app, 40, 16);
    assert!(size.contains("SIZE") && size.contains("4 B"), "{size}");
    app.handle_command(Command::CycleSort);
    for width in [40, 80, 120, 180] {
        let age = screen(&app, width, 16);
        assert!(
            age.contains("AGE") && age.contains("1h") && age.contains("3d"),
            "{age}"
        );
        assert!(
            age.lines()
                .any(|s| s.contains("old.txt") && s.contains("3d"))
        );
    }
}

#[test]
fn empty_directory_never_opens_a_zero_target_destruction_prompt() {
    let root = tempfile::tempdir().unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    for cmd in [
        Command::Trash,
        Command::PermanentDelete,
        Command::CopyTo,
        Command::MoveTo,
    ] {
        app.handle_command(cmd);
        assert_eq!(app.mode(), Mode::Normal);
        assert!(!app.job_active());
    }
}

#[test]
fn current_path_in_a_picker_does_not_displace_the_matching_shortcut() {
    let root = tempfile::tempdir().unwrap();
    let name = format!("{}-11.csv", "experiment".repeat(8));
    fs::write(root.path().join(&name), "data").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    type_text(&mut app, "orename");
    let phone = screen(&app, 40, 14);
    assert!(
        phone.contains("-11.csv") && phone.contains("Rename item") && phone.contains("Enter run"),
        "{phone}"
    );
}

#[test]
fn jobs_preserve_request_order_while_validating_many_paths() {
    let root = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    for n in 0..40 {
        fs::write(
            root.path().join(format!("source-{n:02}")),
            format!("item-{n}"),
        )
        .unwrap();
    }
    let mut app = App::new(root.path().into()).unwrap();
    app.handle_command(Command::ReverseSort);
    app.handle_command(Command::SelectAll);
    app.handle_command(Command::Copy);
    for entry in app.entries() {
        assert_eq!(app.transfer_marker_for(&entry.path), "C");
    }
    app.force_cwd_for_test(destination.path().into());
    app.handle_command(Command::Paste);
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.job_active() {
        app.poll_job();
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let result = app.last_job().unwrap();
    assert_eq!(result.succeeded.len(), 40);
    assert!(result.succeeded.windows(2).all(|p| p[0] < p[1]));
    assert_eq!(
        fs::read(destination.path().join("source-13")).unwrap(),
        b"item-13"
    );
}

#[test]
fn key_hints_prioritize_the_safe_next_step_once() {
    let mut app = App::for_test();
    type_text(&mut app, "o");
    let view = screen(&app, 100, 28);
    let footer = view.lines().rev().nth(1).unwrap();
    assert!(footer.starts_with("Enter run"), "{view}");
    app.handle_key(KeyEvent::from(KeyCode::Esc));
    app.handle_command(Command::OpenGoto);
    let view = screen(&app, 120, 20);
    assert!(
        !view.contains("Left left") && !view.contains("End end"),
        "{view}"
    );
    assert!(
        view.contains("Left/Right") && view.contains("Home/End"),
        "{view}"
    );
}

#[test]
fn every_workbench_layer_tolerates_very_short_and_narrow_frames() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("a🌙.txt"), "e\u{301}界\n\n第二行\n").unwrap();
    let check = |app: &App| {
        for (width, height) in [
            (1, 1),
            (1, 3),
            (3, 6),
            (8, 3),
            (12, 7),
            (24, 8),
            (40, 9),
            (80, 5),
            (120, 6),
        ] {
            let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
            term.draw(|f| ui::draw(f, app)).unwrap();
        }
    };
    let mut app = App::new(root.path().into()).unwrap();
    check(&app);
    for command in [
        Command::OpenGoto,
        Command::OpenFilter,
        Command::PermanentDelete,
        Command::OpenJobs,
        Command::OpenTrash,
        Command::OpenHelp,
        Command::OpenPlaces,
        Command::Rename,
        Command::CopyTo,
    ] {
        app.handle_command(command);
        check(&app);
        app.handle_command(Command::Cancel);
    }
    app.handle_command(Command::Open);
    check(&app);
    app.handle_command(Command::OpenPreviewSearch);
    check(&app);
    app.handle_command(Command::Cancel);
    app.handle_command(Command::OpenActions);
    check(&app);
}

#[test]
fn refreshing_under_an_open_preview_invalidates_old_matches_until_verified() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("notes.log");
    fs::write(&file, "one\ntwo\nhit\n").unwrap();
    let mut app = App::new_async(file.clone()).unwrap();
    settle(&mut app);
    type_text(&mut app, "/hit");
    app.handle_command(Command::Submit);
    assert_eq!(app.preview_matches(), &[2]);
    fs::write(&file, "x\nhit\n").unwrap();
    app.handle_command(Command::Refresh);
    assert!(app.directory_loading());
    type_text(&mut app, "nN");
    assert!(app.preview_matches().is_empty());
    assert_eq!(app.preview_search_query(), "hit");
    settle(&mut app);
    assert_eq!(app.preview_matches(), &[1]);
    assert!(screen(&app, 40, 12).contains("hit"));
}

#[test]
fn a_synchronous_change_of_format_cannot_reuse_raw_line_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("doc.json");
    fs::write(&path, format!("{}{{\"where\":\"found\"}}", "\n".repeat(25))).unwrap();
    let mut app = App::new(path).unwrap();
    type_text(&mut app, "/found");
    app.handle_command(Command::Submit);
    assert_eq!(app.preview_matches(), &[25]);
    app.handle_command(Command::ToggleStructured);
    app.handle_command(Command::PreviewSearchNext);
    assert_eq!(app.preview_matches().len(), 1);
    assert!(app.preview().lines[app.preview_matches()[0]].contains("found"));
}

#[test]
fn searching_a_log_immediately_waits_for_one_real_snapshot_then_stays_paused() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("build.log");
    fs::write(
        &file,
        (0..80)
            .map(|n| format!("task-{n:03}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let mut app = App::new(file).unwrap();
    app.handle_command(Command::OpenLog);
    type_text(&mut app, "/task-018");
    app.handle_command(Command::Submit);
    assert!(app.log_paused());
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.log_snapshot().is_none() {
        assert!(
            Instant::now() < deadline,
            "opening search cancelled the initial read"
        );
        app.poll_readers();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(app.log_snapshot().unwrap().paused);
    assert_eq!(app.preview_matches(), &[18]);
    assert!(screen(&app, 80, 14).contains("task-018"));
}

#[test]
fn the_action_title_identifies_the_actual_marked_or_focused_target() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("A.txt"), "one").unwrap();
    fs::write(root.path().join("B.txt"), "two").unwrap();
    let mut app = App::new(root.path().into()).unwrap();
    app.handle_command(Command::ToggleSelect);
    app.handle_command(Command::Down);
    for (word, expected, wrong) in [
        ("cut items", "A.txt", "B.txt"),
        ("copy items", "A.txt", "B.txt"),
        ("move to directory", "A.txt", "B.txt"),
        ("trash items", "A.txt", "B.txt"),
        ("rename", "B.txt", "A.txt"),
        ("copy name", "B.txt", "A.txt"),
    ] {
        type_text(&mut app, "o");
        type_text(&mut app, word);
        let view = screen(&app, 40, 14);
        let title = view.lines().find(|line| line.contains("Actions ")).unwrap();
        assert!(
            title.contains(expected) && !title.contains(wrong),
            "{word}: {view}"
        );
        app.handle_key(KeyEvent::from(KeyCode::Esc));
    }
    app.handle_command(Command::ToggleSelect);
    type_text(&mut app, "ocut items");
    let view = screen(&app, 40, 14);
    assert!(view.contains("2 marked"), "{view}");
}

#[test]
fn end_pressed_during_preview_loading_stays_at_the_end_after_resize() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("list.txt");
    fs::write(&file, "first\n".repeat(98) + "last-sentinel\n").unwrap();
    let mut app = App::new_async(dir.path().into()).unwrap();
    settle(&mut app);
    app.handle_command(Command::Open);
    assert!(app.preview_loading());
    screen(&app, 40, 20);
    app.handle_command(Command::Last);
    settle(&mut app);
    assert!(screen(&app, 40, 20).contains("last-sentinel"));
    assert!(screen(&app, 40, 12).contains("last-sentinel"));
}

#[test]
fn equal_total_utf8_length_does_not_imply_equal_match_byte_offsets() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("unicode.txt");
    fs::write(
        &file,
        format!("{}İXtailẞ\n{}", "_".repeat(30), "pad\n".repeat(30)),
    )
    .unwrap();
    let mut app = App::new(file).unwrap();
    screen(&app, 40, 10);
    type_text(&mut app, "/x");
    app.handle_command(Command::Submit);
    let view = screen(&app, 40, 10);
    assert!(view.contains("İX"), "{view}");
}
