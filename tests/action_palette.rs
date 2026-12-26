use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend, buffer::Buffer, style::Modifier};
use tersh::{
    actions::{Action, ActionMenu, MenuResult, draw},
    app::{App, Command},
    keymap::Keymap,
    theme::Theme,
};

fn search<C: Clone>(menu: &mut ActionMenu<C>, query: &str) {
    for ch in query.chars() {
        menu.input_char(ch);
    }
}

fn render<C: Clone>(menu: &ActionMenu<C>, width: u16, height: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|f| draw(f, f.area(), menu, Theme::Mono))
        .unwrap();
    terminal.backend().buffer().clone()
}

fn rows(buffer: &Buffer) -> Vec<String> {
    buffer
        .content()
        .chunks(buffer.area.width as usize)
        .map(|cells| cells.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

#[test]
fn paste_and_cut_never_select_a_different_transfer_command() {
    for (query, expected) in [
        ("paste", Command::Paste),
        ("粘贴", Command::Paste),
        ("剪切", Command::Cut),
        ("移动", Command::MoveTo),
    ] {
        let mut menu = ActionMenu::new(vec![
            Action::new("Copy items", "yy", Command::Copy).with_metadata("copy"),
            Action::new("Cut items", "x", Command::Cut).with_metadata("cut"),
            Action::new("Move to directory", "m", Command::MoveTo).with_metadata("move_to"),
            Action::new("Paste buffer", "p", Command::Paste).with_metadata("paste"),
        ]);
        search(&mut menu, query);
        assert_eq!(menu.matches().len(), 1, "{query}");
        assert!(matches!(menu.handle_action("submit"), MenuResult::Run(c) if c == expected));
    }
}

#[test]
fn all_words_must_match_but_order_case_spacing_and_field_do_not_matter() {
    for query in ["copy path", " PATH  Copy  ", "复制 路径", "path 复制"] {
        let mut app = App::for_test();
        app.handle_command(Command::OpenActions);
        for ch in query.chars() {
            app.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        let matches = app.actions().unwrap().matches();
        assert_eq!(
            matches.iter().map(|a| &a.command).collect::<Vec<_>>(),
            [&Command::CopyRelativePath, &Command::CopyAbsolutePath],
            "{query}"
        );
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.actions().is_none());
        assert_eq!(app.filter(), "");
    }
}

#[test]
fn matched_words_stay_underlined_without_color() {
    let mut menu = ActionMenu::new(vec![Action::new("Copy relative path", "yr", ())]);
    search(&mut menu, "path copy");
    let buffer = render(&menu, 40, 12);
    let marked: String = buffer
        .content()
        .iter()
        .filter(|c| c.modifier.contains(Modifier::UNDERLINED))
        .map(|c| c.symbol())
        .collect();
    assert_eq!(marked, "Copypath");
}

#[test]
fn disabled_and_empty_results_do_not_offer_run_and_edits_restore_the_action() {
    let map =
        Keymap::from_json(r#"{"actions":{"submit":["F7"],"cancel":["F8"],"backspace":["F9"]}}"#)
            .unwrap();
    let mut menu = ActionMenu::new(vec![
        Action::new("Copy", "yy", 1),
        Action::new("Paste", "p", 2).disabled("Copy or cut items first"),
    ])
    .with_bindings(&map);
    search(&mut menu, "Paste");
    let disabled = rows(&render(&menu, 40, 12)).join("\n");
    assert!(disabled.contains("Copy or cut items first"), "{disabled}");
    assert!(!disabled.contains("F7 run"), "{disabled}");
    assert!(matches!(menu.handle_action("submit"), MenuResult::Pending));
    menu.input_char('z');
    let empty = rows(&render(&menu, 40, 12)).join("\n");
    assert!(empty.contains("No matches"), "{empty}");
    assert!(empty.contains("F9") && empty.contains("F8"), "{empty}");
    assert!(!empty.contains("F7 run"), "{empty}");
    assert!(matches!(menu.handle_action("submit"), MenuResult::Pending));
    for _ in 0..6 {
        menu.handle_action("backspace");
    }
    assert!(rows(&render(&menu, 40, 12)).join("\n").contains("F7 run"));
    assert!(matches!(menu.handle_action("submit"), MenuResult::Run(1)));
}

#[test]
fn moving_through_results_keeps_both_neighbors_visible() {
    let mut menu = ActionMenu::new(
        (0..30)
            .map(|i| Action::new("Item", format!("F{i}"), i))
            .collect(),
    );
    for _ in 0..15 {
        menu.handle_action("down");
    }
    for (w, h) in [(40, 12), (80, 14)] {
        let screen = rows(&render(&menu, w, h)).join("\n");
        assert!(screen.contains("F14") && screen.contains("F16"), "{screen}");
        assert!(screen.contains("F15"), "{screen}");
    }
    assert!(matches!(menu.handle_action("submit"), MenuResult::Run(15)));
}

#[test]
fn filtering_keeps_input_anchored_and_disabled_reason_beside_the_result() {
    let mut menu = ActionMenu::new(vec![
        Action::new("Paste buffer", "p", 1).disabled("Copy or cut items first"),
        Action::new("Copy", "yy", 2),
        Action::new("Cut", "x", 3),
    ]);
    let initial = rows(&render(&menu, 100, 30));
    assert!(menu.has_multiple_matches());
    search(&mut menu, "paste");
    assert!(menu.has_matches() && !menu.has_multiple_matches() && !menu.can_run());
    let filtered = rows(&render(&menu, 100, 30));
    let find = |lines: &[String], part: &str| lines.iter().position(|s| s.contains(part)).unwrap();
    assert_eq!(find(&initial, "Find:"), find(&filtered, "Find:"));
    assert_eq!(
        find(&filtered, "Paste buffer") + 1,
        find(&filtered, "Copy or cut items first")
    );
    assert!(!filtered.join("\n").contains("Up/Down"));
}

#[test]
fn narrow_rows_never_advertise_part_of_a_chord_or_an_unbound_key() {
    let key = "Ctrl+Alt+x Ctrl+Alt+y";
    let map = Keymap::from_json(r#"{"actions":{"submit":[],"down":[],"up":[]}}"#).unwrap();
    let menu = ActionMenu::new(vec![
        Action::new("Copy", key, 1),
        Action::new("Cut", "unbound", 2),
    ])
    .with_bindings(&map);
    let wide = rows(&render(&menu, 40, 8)).join("\n");
    assert!(wide.contains(key), "{wide}");
    let short = rows(&render(&menu, 22, 8)).join("\n");
    assert!(short.contains("Copy") && !short.contains("Ctrl"), "{short}");
    for screen in [wide, short] {
        assert!(
            !screen.contains("unbound") && !screen.contains("Enter run"),
            "{screen}"
        );
    }
}
