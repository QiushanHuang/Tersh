//! Offline host selection, status and viewport regressions. No probes.
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{Terminal, backend::TestBackend};
use tersh::{
    cluster::{ClusterApp, ClusterCommand, ClusterInventory, HostSnapshot, ProbeReport},
    cluster_ui,
};

fn fleet(count: usize) -> ClusterApp {
    let servers = (0..count)
        .map(|n| {
            serde_json::json!({
                "alias": format!("worker-{n:02}"),
                "campus_ip": format!("node-{n:02}.invalid"),
                "ssh_user": "ops",
                "role": "Compute node"
            })
        })
        .collect::<Vec<_>>();
    ClusterApp::from_inventory(
        ClusterInventory::from_json(&serde_json::json!({"servers": servers}).to_string()).unwrap(),
    )
}

fn render(app: &ClusterApp, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| cluster_ui::draw(frame, app)).unwrap();
    terminal
        .backend()
        .buffer()
        .content()
        .chunks(width.into())
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

fn reading(alias: &str) -> HostSnapshot {
    HostSnapshot::online(
        alias,
        ProbeReport::parse(
            "load=3.25 4.02 1.22\ncpu_usage=0\nmemory_used_bytes=75\nmemory_total_bytes=100\nstorage=51% used\nhardware_gpu=0|Example GPU|82|1024|2048|42|dedicated",
        ),
        12_500,
    )
}

#[test]
fn short_windows_keep_host_rows_and_tall_phones_use_only_spare_rows_for_the_target() {
    let mut app = fleet(3);
    app.apply_snapshot(reading("worker-00"));
    for width in [40, 72, 80, 99, 100, 120] {
        let short = render(&app, width, 12);
        assert!(
            short
                .iter()
                .any(|r| r.contains("> ok") && r.contains("worker-00")),
            "selected row missing at {width}x12: {short:?}"
        );
    }
    let phone = render(&app, 40, 18).join("\n");
    assert!(
        phone.contains("ops@node-00.invalid") && phone.contains("worker-02"),
        "{phone}"
    );
    app.apply(ClusterCommand::Down);
    let other = render(&app, 40, 18).join("\n");
    assert!(
        other.contains("ops@node-01.invalid") && !other.contains("ops@node-00.invalid"),
        "{other}"
    );
    let crowded = render(&fleet(20), 40, 18);
    assert_eq!(
        crowded
            .iter()
            .filter(|line| line.contains("worker-"))
            .count(),
        9
    );
}

#[test]
fn moving_up_from_end_retains_the_viewport_while_the_target_is_visible() {
    let mut app = fleet(40);
    for (width, height, mode) in [
        (40, 18, ClusterCommand::ShowOverview),
        (110, 24, ClusterCommand::OpenHardware),
    ] {
        app.apply(mode);
        app.apply(ClusterCommand::Last);
        let last = render(&app, width, height);
        app.apply(ClusterCommand::Up);
        let up = render(&app, width, height);
        // A sticky title can also contain the alias. Compare the table row.
        let row = |rows: &[String]| {
            rows.iter()
                .position(|r| r.contains("worker-39") && !r.contains("Hardware"))
        };
        assert!(row(&last).is_some());
        assert_eq!(row(&last), row(&up), "{up:?}");
        assert!(
            up.iter()
                .any(|r| r.contains('>') && r.contains("worker-38"))
        );
    }
}

#[test]
fn a_metric_sort_keeps_the_sort_value_readable_and_long_probes_are_not_clipped() {
    let mut app = fleet(2);
    app.apply_snapshot(reading("worker-00"));
    let rows = render(&app, 40, 15);
    assert!(
        rows.iter()
            .any(|r| r.contains("worker-00") && r.contains("12.5s")),
        "{rows:?}"
    );
    for _ in 0..3 {
        app.apply(ClusterCommand::CycleSort);
    }
    for width in [32, 40, 80, 110, 160] {
        let rows = render(&app, width, 18);
        assert!(
            rows.iter()
                .any(|r| r.contains("alias") && r.contains("load")),
            "{rows:?}"
        );
        assert!(
            rows.iter()
                .any(|r| r.contains("worker-00") && r.contains("3.25")),
            "{rows:?}"
        );
    }
}

#[test]
fn scrolling_never_detaches_readings_from_their_host_or_last_good_state() {
    let mut app = fleet(2);
    app.apply_snapshot(reading("worker-00"));
    app.apply_snapshot(HostSnapshot::failed("worker-00", "probe timed out"));
    for view in [ClusterCommand::OpenDetail, ClusterCommand::OpenHardware] {
        app.apply(view);
        let mut seen = String::new();
        for _ in 0..30 {
            let screen = render(&app, 40, 12).join("\n");
            assert!(
                screen.contains("worker-00") && screen.contains("stale"),
                "{screen}"
            );
            seen.push_str(&screen);
            app.apply(ClusterCommand::DetailDown);
        }
        if view == ClusterCommand::OpenHardware {
            assert!(
                seen.contains("Example GPU") && seen.contains("42 C"),
                "{seen}"
            );
        } else {
            assert!(seen.contains("ops@node-00.invalid"), "{seen}");
        }
        app.apply(ClusterCommand::Cancel);
        let summary = render(&app, 110, 24).join("\n");
        assert!(summary.contains("Connection: stale"), "{summary}");
    }
}

#[test]
fn narrow_hardware_distinguishes_zero_from_missing_on_the_first_page() {
    let mut app = fleet(2);
    app.apply_snapshot(reading("worker-00"));
    app.apply(ClusterCommand::OpenHardware);
    let first = render(&app, 40, 12).join("\n");
    for value in ["0%", "75%", "82%"] {
        assert!(first.contains(value), "missing {value} in {first}");
    }
    app.apply(ClusterCommand::Down);
    let missing = render(&app, 40, 12).join("\n");
    assert!(
        missing.contains("unknown") && !missing.contains("0%"),
        "{missing}"
    );
}

#[test]
fn long_failure_details_can_be_read_in_the_shortest_supported_panel() {
    let mut app = fleet(1);
    let diagnostics = (0..30).map(|n| format!("error-{n:02}")).collect::<Vec<_>>();
    app.apply_snapshot(HostSnapshot::failed("worker-00", diagnostics.join(" ")));
    app.apply(ClusterCommand::OpenDetail);
    let mut screens = Vec::new();
    for _ in 0..40 {
        screens.extend(render(&app, 40, 10));
        app.handle_key(KeyEvent::from(KeyCode::PageDown));
    }
    for message in diagnostics {
        assert!(
            screens.iter().any(|row| row.contains(&message)),
            "missing {message}"
        );
    }
}

#[test]
fn empty_filter_exposes_the_actual_recovery_key_even_at_phone_width() {
    let mut app = fleet(1);
    app.set_keymap(
        tersh::keymap::Keymap::from_json(r#"{"cluster":{"clear_filter":["F8"]}}"#).unwrap(),
    );
    for key in [KeyCode::Char('/'), KeyCode::Char('x'), KeyCode::Enter] {
        app.handle_key(KeyEvent::from(key));
    }
    let text = render(&app, 40, 12).join("\n");
    assert!(
        text.contains("F8") && text.contains("clear") && !text.contains("t tersh"),
        "{text}"
    );
    app.handle_key(KeyEvent::from(KeyCode::F(8)));
    assert_eq!(app.selected_host().unwrap().alias(), "worker-00");
}

#[test]
fn old_readings_are_labeled_across_pages_without_faking_a_failed_connection() {
    use std::time::{Duration, SystemTime};
    use tersh::cluster::ConnectionState;
    let mut app = fleet(1);
    let mut aged = reading("worker-00");
    aged.refreshed_at = Some(SystemTime::now() - Duration::from_secs(48));
    app.apply_snapshot(aged);
    let overview = render(&app, 40, 18).join("\n");
    assert!(
        overview.contains("OLD 1")
            && overview.contains("> old")
            && overview.contains("online / old"),
        "{overview}"
    );
    app.apply(ClusterCommand::ShowTopologyMeters);
    let meters = render(&app, 120, 30).join("\n");
    assert!(
        meters.contains("old data") && meters.contains("last readings"),
        "{meters}"
    );
    app.apply(ClusterCommand::OpenHardware);
    let hardware = render(&app, 120, 28).join("\n");
    assert!(
        hardware.contains("online / old") && hardware.contains("> OLD"),
        "{hardware}"
    );
    assert_eq!(
        app.selected_snapshot().unwrap().connection,
        ConnectionState::Online
    );
    assert_eq!(app.events().len(), 1);
    app.apply_snapshot(reading("worker-00"));
    let fresh = render(&app, 120, 28).join("\n");
    assert!(
        fresh.contains("OK 1") && !fresh.contains("online / old") && fresh.contains("> OK"),
        "{fresh}"
    );
}

#[test]
fn long_machine_names_keep_distinguishing_suffixes_and_percentages_are_not_duplicated() {
    let first = "computational-node-east-001";
    let second = "computational-node-east-002";
    let inventory = ClusterInventory::from_json(
        &serde_json::json!({"servers": [{"alias": first}, {"alias": second}]}).to_string(),
    )
    .unwrap();
    let mut app = ClusterApp::from_inventory(inventory);
    app.apply_snapshot(HostSnapshot::online(
        first,
        ProbeReport::parse("memory=46 % used\nstorage=7G/10G 70% used\ngpu=RTX, NaN, 0, 8192"),
        8,
    ));
    let phone = render(&app, 40, 13).join("\n");
    assert!(phone.contains("001") && phone.contains("002"), "{phone}");
    let wide = render(&app, 150, 35).join("\n");
    let memory = wide.lines().find(|l| l.contains("Memory: [")).unwrap();
    assert_eq!(memory.matches("46").count(), 1, "{memory}");
    assert!(wide.contains("7G/10G 70% used"), "{wide}");
    let gpu = wide.lines().find(|l| l.contains("GPU: [")).unwrap();
    assert!(gpu.contains("NaN") && !gpu.contains("0%"), "{gpu}");
}

#[test]
fn cluster_menu_does_not_offer_to_run_missing_or_disabled_actions() {
    let mut app = fleet(1);
    app.apply(ClusterCommand::OpenTopology);
    app.apply(ClusterCommand::OpenActions);
    for ch in "parent device".chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(ch)));
    }
    assert!(app.actions().unwrap().has_matches());
    assert!(!app.actions().unwrap().can_run());
    assert!(!render(&app, 80, 24).join("\n").contains("Enter run"));
    app.handle_key(KeyEvent::from(KeyCode::Char('z')));
    assert!(!app.actions().unwrap().has_matches());
    let empty = render(&app, 80, 24).join("\n");
    assert!(
        !empty.contains("Enter run") && empty.contains("Backspace"),
        "{empty}"
    );
}

#[test]
fn an_open_action_cannot_follow_the_cursor_to_a_different_device_during_refresh() {
    let mut app = fleet(2);
    app.apply(ClusterCommand::ToggleAttention);
    let find_workbench = |app: &mut ClusterApp| {
        app.apply(ClusterCommand::OpenActions);
        for ch in "open tersh workbench".chars() {
            app.handle_key(KeyEvent::from(KeyCode::Char(ch)));
        }
        assert!(app.actions().unwrap().can_run());
    };
    find_workbench(&mut app);
    // A healthy response removes the selected host from the attention filter.
    app.apply_snapshot(reading("worker-00"));
    assert_eq!(app.selected_host().unwrap().alias(), "worker-01");
    assert_eq!(app.handle_key(KeyEvent::from(KeyCode::Enter)), None);
    let menu = app.actions().expect("keep typing in the menu");
    assert!(!menu.can_run());
    assert!(menu.matches()[0].disabled_reason.is_some());
    let screen = render(&app, 40, 15).join("\n");
    assert!(
        screen.contains("open tersh workbench")
            && screen.contains("Host changed")
            && !screen.contains("Enter run"),
        "{screen}"
    );
    app.handle_key(KeyEvent::from(KeyCode::Esc));
    find_workbench(&mut app);
    assert_eq!(
        app.handle_key(KeyEvent::from(KeyCode::Enter)),
        Some(ClusterCommand::OpenWorkbench)
    );
}

#[test]
fn cancelling_a_host_search_restores_the_table_and_hardware_reading_positions() {
    let mut app = fleet(30);
    app.apply(ClusterCommand::Last);
    render(&app, 40, 18);
    app.apply(ClusterCommand::Up);
    app.apply(ClusterCommand::Up);
    let before = render(&app, 40, 18);
    let cancel_search = |app: &mut ClusterApp| {
        app.apply(ClusterCommand::OpenFilter);
        app.handle_key(KeyEvent::from(KeyCode::Char('x')));
        render(app, 40, 18);
        app.handle_key(KeyEvent::from(KeyCode::Esc));
    };
    cancel_search(&mut app);
    assert_eq!(render(&app, 40, 18), before);
    app.apply(ClusterCommand::OpenHardware);
    render(&app, 40, 18);
    app.apply(ClusterCommand::DetailDown);
    let before = render(&app, 40, 18);
    cancel_search(&mut app);
    assert_eq!(render(&app, 40, 18), before);
}

#[test]
fn pinning_a_place_keeps_the_same_directory_as_the_launch_target() {
    let mut app = fleet(1);
    let (host, identity) = app.hosts()[0].place_scope();
    let mut places = tersh::places::Places::memory();
    for path in ["/projects/alpha", "/projects/beta", "/projects/gamma"] {
        places
            .visit(&host, &identity, std::path::Path::new(path))
            .unwrap();
    }
    app.set_places(places);
    app.apply(ClusterCommand::OpenPlaces);
    app.handle_key(KeyEvent::from(KeyCode::Down));
    let wanted = app.place_choices()[app.place_cursor()].path.clone();
    app.handle_key(KeyEvent::new(
        KeyCode::Char('b'),
        crossterm::event::KeyModifiers::CONTROL,
    ));
    assert_eq!(app.place_choices()[app.place_cursor()].path, wanted);
    assert!(app.place_choices()[app.place_cursor()].pinned);
    assert_eq!(
        app.handle_key(KeyEvent::from(KeyCode::Enter)),
        Some(ClusterCommand::OpenWorkbench)
    );
    assert_eq!(app.pending_workbench().unwrap().workdir(), wanted.to_str());
}

#[test]
fn long_host_place_search_and_directory_suffix_are_visible_on_a_phone() {
    let path = format!("/{}output-17", "project/".repeat(10));
    let inventory = ClusterInventory::from_json(
        &serde_json::json!({
            "servers":[{"alias":"station01","campus_ip":"station01.invalid","workdir":path}]
        })
        .to_string(),
    )
    .unwrap();
    let mut app = ClusterApp::from_inventory(inventory);
    app.apply(ClusterCommand::OpenPlaces);
    for ch in path.chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(ch)));
    }
    let view = render(&app, 40, 12);
    assert!(
        view.iter()
            .any(|s| s.contains("Find host/path:") && s.contains("output-17")),
        "{view:?}"
    );
    assert!(
        view.iter()
            .any(|s| s.contains("station01") && s.contains("output-17")),
        "{view:?}"
    );
}

#[test]
fn saved_and_configured_places_merge_only_on_exact_host_identity_and_path() {
    let inventory=ClusterInventory::from_json(r#"{"servers":[{"alias":"primary","campus_ip":"one.invalid","workdir":"/app"},{"alias":"other","campus_ip":"other.invalid","workdir":"/app"}]}"#).unwrap();
    let mut app = ClusterApp::from_inventory(inventory);
    let mut places = tersh::places::Places::memory();
    let (scope, id) = app.hosts()[0].place_scope();
    places
        .visit(&scope, &id, std::path::Path::new("/app"))
        .unwrap();
    places
        .visit(&scope, &id, std::path::Path::new("/app/logs"))
        .unwrap();
    places
        .visit(&scope, "no-longer-valid", std::path::Path::new("/app"))
        .unwrap();
    app.set_places(places);
    app.apply(ClusterCommand::OpenPlaces);
    assert_eq!(app.place_choices().len(), 4);
    assert_eq!(
        app.place_choices().iter().filter(|p| p.configured).count(),
        2
    );
    assert_eq!(app.place_choices().iter().filter(|p| !p.valid).count(), 1);
    assert!(app.place_choices().iter().all(|p| !p.configured || p.valid));
}

#[test]
fn hidden_probe_animation_cannot_redraw_places_or_relabel_the_selected_row() {
    let mut app = fleet(2);
    let mut history = tersh::places::Places::memory();
    for host in app.hosts() {
        let (scope, identity) = host.place_scope();
        history
            .visit(&scope, &identity, std::path::Path::new("/output"))
            .unwrap();
    }
    app.set_places(history);
    app.begin_refresh(&["worker-00".into()]);
    app.apply(ClusterCommand::OpenPlaces);
    let row = app.place_choices()[app.place_cursor()].host.clone();
    assert!(!app.animate(std::time::Duration::from_secs(1), true));
    assert_eq!(app.place_choices()[app.place_cursor()].host, row);
    app.apply(ClusterCommand::Cancel);
    assert!(app.animate(std::time::Duration::from_secs(2), true));
}

#[test]
fn a_place_error_stays_with_the_original_query() {
    let mut app = fleet(2);
    let mut history = tersh::places::Places::memory();
    history
        .visit("previous", "old-identity", std::path::Path::new("/former"))
        .unwrap();
    let (name, id) = app.hosts()[1].place_scope();
    history
        .visit(&name, &id, std::path::Path::new("/new"))
        .unwrap();
    app.set_places(history);
    app.apply(ClusterCommand::OpenPlaces);
    for c in "former".chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    assert!(app.handle_key(KeyEvent::from(KeyCode::Enter)).is_none());
    assert!(app.place_message().is_some());
    for _ in 0..6 {
        app.handle_key(KeyEvent::from(KeyCode::Backspace));
    }
    for c in "new".chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    assert_eq!(app.place_choices()[0].host, name);
    assert!(
        app.place_message().is_none(),
        "another saved path must not inherit the failed one’s warning"
    );
    assert_eq!(
        app.handle_key(KeyEvent::from(KeyCode::Enter)),
        Some(ClusterCommand::OpenWorkbench)
    );
    assert_eq!(app.pending_workbench().unwrap().place_scope(), (name, id));
}

#[test]
fn opening_places_again_groups_the_current_host_without_losing_other_pins() {
    let inventory = ClusterInventory::from_json(
        r#"{"servers":[
       {"alias":"first","campus_ip":"first.invalid","workdir":"/srv/current"},
       {"alias":"second","campus_ip":"second.invalid","workdir":"/srv/other"}
    ]}"#,
    )
    .unwrap();
    let mut app = ClusterApp::from_inventory(inventory);
    let mut places = tersh::places::Places::memory();
    for host in app.hosts() {
        let (name, id) = host.place_scope();
        places
            .toggle_pin(&name, &id, std::path::Path::new("/srv/pinned"))
            .unwrap();
    }
    app.set_places(places);
    for n in 0..2 {
        app.apply(ClusterCommand::OpenPlaces);
        assert!(app.place_choices()[0].pinned);
        assert_eq!(app.place_choices()[0].host, app.hosts()[n].alias());
        assert_eq!(app.place_choices()[1].host, app.hosts()[n].alias());
        for c in "/srv/pi".chars() {
            app.handle_key(KeyEvent::from(KeyCode::Char(c)));
        }
        assert_eq!(app.place_choices().len(), 2);
        assert!(app.place_choices().iter().all(|p| p.pinned));
        for _ in 0..7 {
            app.handle_key(KeyEvent::from(KeyCode::Backspace));
        }
        assert_eq!(app.place_choices().len(), 4);
        app.handle_key(KeyEvent::from(KeyCode::Esc));
        app.apply(ClusterCommand::Down);
    }
}

#[test]
fn narrowing_and_backspacing_keep_live_metric_order_when_a_hidden_host_updates() {
    let mut app = fleet(12);
    for n in 0..12 {
        app.apply_snapshot(HostSnapshot::online(
            format!("worker-{n:02}"),
            ProbeReport::parse(&format!("memory={}% used", 30 + n * 2)),
            8,
        ));
    }
    for _ in 0..4 {
        app.apply(ClusterCommand::CycleSort);
    }
    app.apply(ClusterCommand::OpenFilter);
    for c in "worker-0".chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    assert_eq!(app.visible_count(), 10);
    app.apply_snapshot(HostSnapshot::online(
        "worker-11",
        ProbeReport::parse("memory=2% used"),
        7,
    ));
    app.apply_snapshot(HostSnapshot::online(
        "worker-05",
        ProbeReport::parse("memory=1% used"),
        7,
    ));
    assert_eq!(app.visible_hosts().next().unwrap().alias(), "worker-05");
    app.handle_key(KeyEvent::from(KeyCode::Backspace));
    let aliases: Vec<_> = app.visible_hosts().map(|h| h.alias()).collect();
    assert_eq!(aliases.len(), 12);
    assert_eq!(&aliases[..3], &["worker-05", "worker-11", "worker-00"]);
}

#[test]
fn no_right_arrow_from_a_direct_server_even_in_large_unmonitored_maps() {
    let mut app = fleet(260);
    app.apply(ClusterCommand::OpenTopology);
    app.apply(ClusterCommand::Last);
    assert_eq!(app.cursor(), 259);
    app.apply(ClusterCommand::TopologyChild);
    assert_eq!(app.cursor(), 259);
    app.apply(ClusterCommand::TopologyParent);
    assert_eq!(app.cursor(), 259);
}

#[test]
fn moving_to_another_location_clears_the_prior_identity_warning() {
    let mut app = fleet(1);
    let mut places = tersh::places::Places::memory();
    let (scope, id) = app.hosts()[0].place_scope();
    places
        .visit(&scope, &id, std::path::Path::new("/current"))
        .unwrap();
    places
        .visit(&scope, "obsolete", std::path::Path::new("/old"))
        .unwrap();
    app.set_places(places);
    app.apply(ClusterCommand::OpenPlaces);
    app.handle_key(KeyEvent::from(KeyCode::Down));
    assert!(!app.place_choices()[app.place_cursor()].valid);
    assert!(app.handle_key(KeyEvent::from(KeyCode::Enter)).is_none());
    assert!(app.place_message().is_some());
    app.handle_key(KeyEvent::from(KeyCode::Up));
    assert!(app.place_choices()[app.place_cursor()].valid);
    assert!(app.place_message().is_none());
}
