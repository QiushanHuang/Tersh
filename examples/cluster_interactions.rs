//! Offline, deterministic host dashboard interactions.
//! cargo run --offline --locked --release --example cluster_interactions
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::{Value, json};
use std::{hint::black_box, path::Path, time::Instant};
use tersh::{
    cluster::{ClusterApp, ClusterCommand, ClusterInventory, HostSnapshot, ProbeReport},
    places::Places,
};

fn dashboard(n: usize) -> ClusterApp {
    let servers = (0..n)
        .map(|i| {
            json!({
                "alias": format!("node-{i:05}"),
                "campus_ip": format!("site-{i:05}.invalid"),
                "role": "Synthetic compute node",
                "workdir": format!("/srv/runs/{i:05}/output")
            })
        })
        .collect::<Vec<_>>();
    let inventory =
        ClusterInventory::from_json(&json!({"observer_only":true, "servers": servers}).to_string())
            .unwrap();
    let mut app = ClusterApp::from_inventory(inventory);
    let mut places = Places::memory();
    for i in 0..n {
        let host = &app.hosts()[i];
        if i + 64 >= n {
            let (scope, identity) = host.place_scope();
            let workdir = Path::new(host.workdir().unwrap());
            if i % 2 == 0 {
                places.toggle_pin(&scope, &identity, workdir).unwrap();
            } else {
                places.visit(&scope, &identity, workdir).unwrap();
            }
        }
        app.apply_snapshot(HostSnapshot::online(
            host.alias(),
            ProbeReport::parse(&format!(
                "load=1.2\nmemory={}% used\nstorage=60% used\n",
                i * 79 % 101
            )),
            30,
        ));
    }
    app.set_places(places);
    assert_eq!(app.place_choices().len(), n);
    app
}

fn key(app: &mut ClusterApp, code: KeyCode) {
    assert!(app.handle_key(KeyEvent::from(code)).is_none());
}

fn measure(app: &mut ClusterApp, code: KeyCode, undo: KeyCode, count: usize, name: &str) -> Value {
    let mut terminal = Terminal::new(TestBackend::new(120, 32)).unwrap();
    let mut total = Vec::new();
    let mut events = Vec::new();
    for i in 0..33 {
        let start = Instant::now();
        key(app, code);
        let key_ms = start.elapsed().as_secs_f64() * 1000.;
        black_box(app.tick_freshness());
        terminal
            .draw(|frame| tersh::cluster_ui::draw(frame, app))
            .unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.;
        if i >= 3 {
            events.push(key_ms);
            total.push(ms);
        }
        key(app, undo);
        terminal
            .draw(|frame| tersh::cluster_ui::draw(frame, app))
            .unwrap();
    }
    total.sort_by(f64::total_cmp);
    events.sort_by(f64::total_cmp);
    json!({"hosts":count,"interaction":name,"runs":total.len(),
        "key_ms_p50":events[15],"key_ms_p95":events[28],
        "frame_ms_p50":total[15],"frame_ms_p95":total[28]})
}

fn main() {
    let mut cases = vec![];
    for n in [100, 1000, 2000] {
        let mut app = dashboard(n);
        app.apply(ClusterCommand::First);
        cases.push(measure(
            &mut app,
            KeyCode::Down,
            KeyCode::Up,
            n,
            "overview_down",
        ));
        cases.push(measure(
            &mut app,
            KeyCode::Char('b'),
            KeyCode::Esc,
            n,
            "open_places",
        ));
        key(&mut app, KeyCode::Char('b'));
        cases.push(measure(
            &mut app,
            KeyCode::Char('n'),
            KeyCode::Backspace,
            n,
            "places_broad",
        ));
        for c in "node-00".chars() {
            key(&mut app, KeyCode::Char(c));
        }
        cases.push(measure(
            &mut app,
            KeyCode::Char('0'),
            KeyCode::Backspace,
            n,
            "places_narrow",
        ));
        key(&mut app, KeyCode::Esc);
        app.apply(ClusterCommand::OpenTopology);
        app.apply(ClusterCommand::Last);
        cases.push(measure(
            &mut app,
            KeyCode::Up,
            KeyCode::Down,
            n,
            "topology_up",
        ));
        cases.push(measure(
            &mut app,
            KeyCode::Right,
            KeyCode::Right,
            n,
            "topology_leaf_right",
        ));
        app.apply(ClusterCommand::ShowOverview);
        for _ in 0..4 {
            app.apply(ClusterCommand::CycleSort);
        }
        assert_eq!(app.sort_label(), "memory asc");
        app.apply(ClusterCommand::OpenFilter);
        cases.push(measure(
            &mut app,
            KeyCode::Char('n'),
            KeyCode::Backspace,
            n,
            "sorted_filter_broad",
        ));
    }
    println!("{}", serde_json::to_string_pretty(&json!({
        "scope":"Synthetic offline inventories with 64 saved paths, 32 pinned. Key handling measured alone and with freshness checks and 120x32 TestBackend draw. Excludes scheduler, SSH, terminal transport, fixture setup and undo.",
        "cases":cases
    })).unwrap());
}
