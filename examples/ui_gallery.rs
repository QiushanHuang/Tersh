//! Export the real ratatui cell buffers with synthetic, offline fixtures.
//! cargo run --example ui_gallery -- target/ui-gallery
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};
use tersh::{
    app::{App, Command},
    cluster::{ClusterApp, ClusterCommand, ClusterInventory, HostSnapshot, ProbeReport},
};

fn export(name: &str, width: u16, height: u16, out: &Path, draw: impl FnOnce(&mut ratatui::Frame)) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(draw).unwrap();
    let cells = terminal.backend().buffer().content().iter().map(|cell| serde_json::json!({
        "text": cell.symbol(), "fg": format!("{:?}", cell.fg), "bg": format!("{:?}", cell.bg),
        "bold": cell.modifier.contains(ratatui::style::Modifier::BOLD),
        "reverse": cell.modifier.contains(ratatui::style::Modifier::REVERSED),
        "underline": cell.modifier.contains(ratatui::style::Modifier::UNDERLINED),
    })).collect::<Vec<_>>();
    fs::write(
        out.join(format!("{name}.json")),
        serde_json::to_vec(&serde_json::json!({"width":width,"height":height,"cells":cells}))
            .unwrap(),
    )
    .unwrap();
}

fn export_topology(out: &Path) {
    let inventory = out.join("topology-demo-inventory.json");
    fs::write(
        &inventory,
        r#"{
            "main_machine": {"alias":"workstation","role":"Local workstation"},
            "jump_host": {"alias":"campus-jump","device_name":"jump.invalid","role":"Campus gateway"},
            "servers": [
                {"alias":"compute-1","campus_ip":"hpc1.invalid","proxy_jump":"campus-jump","role":"HPC login"},
                {"alias":"compute-2","campus_ip":"hpc2.invalid","proxy_jump":"campus-jump","role":"HPC login"},
                {"alias":"studio","campus_ip":"studio.invalid","proxy_jump":"campus-jump","role":"Mac Studio"},
                {"alias":"nas","campus_ip":"nas.invalid","role":"Direct storage"},
                {"alias":"lab-desktop","campus_ip":"lab.invalid","role":"Direct workstation"}
            ]
        }"#,
    )
    .unwrap();
    let mut app = ClusterApp::from_inventory(ClusterInventory::from_path(&inventory).unwrap());
    for (alias, cpu, mem, disk, ms) in [
        ("workstation", 12, 33, 41, 8),
        ("campus-jump", 6, 21, 19, 54),
        ("studio", 74, 59, 38, 162),
        ("nas", 9, 32, 78, 41),
    ] {
        let report = ProbeReport::parse(&format!(
            "cpu_usage={cpu}\nmemory={mem}% used\nstorage={disk}% used"
        ));
        app.apply_snapshot(HostSnapshot::online(alias, report, ms));
    }
    let now = SystemTime::now();
    for (n, cpu) in [24, 38, 29, 45, 67, 58, 74, 62].into_iter().enumerate() {
        let report = ProbeReport::parse(&format!(
            "hostname=compute-1\nsystem=Linux x86_64\ncpu_usage={cpu}\nload={:.2}\nmemory={}% used\nstorage=46% used",
            f64::from(cpu) / 10.0,
            45 + n,
        ));
        let mut snapshot = HostSnapshot::online("compute-1", report, 135 + n as u128 * 3);
        snapshot.refreshed_at = Some(now - Duration::from_secs((7 - n as u64) * 15));
        app.apply_snapshot(snapshot);
    }
    app.apply_snapshot(HostSnapshot::offline(
        "lab-desktop",
        "Synthetic offline example",
    ));
    // Mark an in-flight probe in the model. The gallery never starts a worker.
    app.begin_refresh(&["compute-2".into()]);
    app.apply(ClusterCommand::Down);
    app.apply(ClusterCommand::Down);
    assert_eq!(app.selected_host().unwrap().alias(), "compute-1");
    export("topology-overview", 144, 36, out, |f| {
        tersh::cluster_ui::draw(f, &app)
    });
    app.apply(ClusterCommand::OpenTopology);
    export("topology-desktop", 144, 36, out, |f| {
        tersh::cluster_ui::draw(f, &app)
    });
    export("topology-phone", 40, 18, out, |f| {
        tersh::cluster_ui::draw(f, &app)
    });
    for frame in 1..4 {
        assert!(app.animate(Duration::from_millis(frame * 250), true));
        export(&format!("topology-pulse-{frame}"), 144, 36, out, |f| {
            tersh::cluster_ui::draw(f, &app)
        });
    }
    app.apply(ClusterCommand::Down);
    app.apply(ClusterCommand::Down);
    assert_eq!(app.selected_host().unwrap().alias(), "studio");
    export("topology-studio", 144, 36, out, |f| {
        tersh::cluster_ui::draw(f, &app)
    });
}

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or("target/ui-gallery".into());
    let out = Path::new(&out);
    fs::create_dir_all(out).unwrap();
    export_topology(out);
    let fixture = tempfile::Builder::new()
        .prefix("tersh-demo-")
        .tempdir_in("/tmp")
        .unwrap();
    for name in ["analysis", "logs", "results"] {
        fs::create_dir(fixture.path().join(name)).unwrap();
    }
    for (name, content) in [
        (
            "README.md",
            "# Tersh workspace\n\nLocal and SSH file work, in one terminal.\n\n- Inspect files\n- Preview before opening\n- Select, copy, and move safely\n",
        ),
        ("experiment-results-2026.csv", "time,value\n0,1.2\n1,1.4\n"),
        ("config.json", "{\n  \"refresh_seconds\": 15\n}\n"),
        ("run.sh", "#!/bin/sh\nprintf 'ready\\n'\n"),
    ] {
        fs::write(fixture.path().join(name), content).unwrap();
    }
    let mut app = App::new(fixture.path().into()).unwrap();
    app.handle_command(Command::Last);
    app.handle_command(Command::ToggleSelect);
    app.handle_command(Command::Copy);
    for (name, w, h) in [
        ("readme-workbench", 120, 28),
        ("workbench-wide", 160, 38),
        ("workbench-tablet", 100, 28),
        ("workbench-phone", 40, 18),
    ] {
        export(name, w, h, out, |f| tersh::ui::draw(f, &app));
    }
    app.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE));
    export("actions", 100, 28, out, |f| tersh::ui::draw(f, &app));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    app.handle_command(Command::Trash);
    for ch in "trash".chars() {
        app.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while app.job_active() {
        app.poll_job();
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    app.handle_command(Command::OpenJobs);
    export("file-jobs", 100, 28, out, |f| tersh::ui::draw(f, &app));
    app.handle_command(Command::Cancel);
    app.handle_command(Command::OpenTrash);
    export("trash-recovery", 100, 28, out, |f| tersh::ui::draw(f, &app));
    app.handle_command(Command::RestoreTrash);
    export("restore-confirmation", 60, 20, out, |f| {
        tersh::ui::draw(f, &app)
    });
    app.handle_command(Command::Cancel);
    app.handle_command(Command::Cancel);
    app.set_keymap(
        tersh::keymap::Keymap::from_json(
            r#"{"files":{"copy":["Ctrl+y"],"open_jobs":["F5","J"],"open_trash":["F6","u"]}}"#,
        )
        .unwrap(),
    );
    app.handle_command(Command::OpenActions);
    export("custom-keys", 100, 28, out, |f| tersh::ui::draw(f, &app));
    let inventory = ClusterInventory::from_json(r#"{"servers":[
        {"alias":"compute-a","ssh_user":"demo","campus_ip":"compute-a.invalid","role":"Synthetic compute host"},
        {"alias":"compute-b","ssh_user":"demo","campus_ip":"compute-b.invalid","role":"Synthetic compute host"},
        {"alias":"archive","ssh_user":"demo","campus_ip":"archive.invalid","role":"Synthetic storage host"}
    ]}"#).unwrap();
    let mut cluster = ClusterApp::new(inventory.hosts().to_vec());
    let base = SystemTime::now();
    for n in 0..30 {
        let load = 1.5 + (n as f64 / 4.0).sin() * 0.7;
        let report = ProbeReport::parse(&format!(
            "hostname=compute-a\nsystem=Linux x86_64\nuptime=up 4 days\nload={load:.2} 1.5 1.4\nmemory={} % used\nstorage=40% used\ntasks=72 processes\ngpu=A100, 24%, 2048 MiB\n",
            45 + n
        ));
        let mut snapshot = if n == 18 {
            HostSnapshot::failed("compute-a", "synthetic probe timed out")
        } else {
            HostSnapshot::online("compute-a", report, 20 + n)
        };
        snapshot.refreshed_at = Some(base - Duration::from_secs((29 - n) as u64 * 15));
        cluster.apply_snapshot(snapshot);
    }
    cluster.apply_snapshot(HostSnapshot::online(
        "compute-b",
        ProbeReport::parse("load=0.8\nmemory=31% used\nstorage=66% used\n"),
        35,
    ));
    cluster.apply_snapshot(HostSnapshot::failed(
        "archive",
        "synthetic probe timed out; no connection attempted",
    ));
    export("cluster-wide", 160, 38, out, |f| {
        tersh::cluster_ui::draw(f, &cluster)
    });
    export("cluster-phone", 40, 18, out, |f| {
        tersh::cluster_ui::draw(f, &cluster)
    });
    cluster.apply(ClusterCommand::OpenDetail);
    export("readme-cluster", 100, 34, out, |f| {
        tersh::cluster_ui::draw(f, &cluster)
    });
    export("cluster-trends", 100, 38, out, |f| {
        tersh::cluster_ui::draw(f, &cluster)
    });
    export("cluster-detail-phone", 40, 24, out, |f| {
        tersh::cluster_ui::draw(f, &cluster)
    });
    let mut hardware = ClusterApp::new(cluster.hosts().to_vec());
    hardware.apply_snapshot(HostSnapshot::online("compute-a", ProbeReport::parse(
        "hostname=compute-a\nsystem=Linux x86_64\nhardware_model=Demo workstation\narchitecture=x86_64\n\
        cpu_model=Example 32-core CPU\ncpu_cores=32\ncpu_threads=64\ncpu_usage=55\nload=6.25 5.10 4.80\n\
        memory_total_bytes=137438953472\nmemory_used_bytes=68719476736\n\
        memory_basis=Linux MemTotal - MemAvailable (reclaimable cache excluded)\n\
        hardware_gpu=0|NVIDIA GPU A|72|6442450944|25769803776|58|dedicated\n\
        hardware_gpu=1|NVIDIA GPU B|18|10737418240|25769803776|40|dedicated\n\
        storage=128G/1T 13% used\nuptime=up 8 days\n"
    ), 1200));
    hardware.apply_snapshot(HostSnapshot::online("compute-b", ProbeReport::parse(
        "cpu_usage=15\nmemory_total_bytes=68719476736\nmemory_used_bytes=17179869184\nhardware_gpu=0|Apple Demo|22|2147483648|||shared\n"
    ), 1500));
    hardware.apply_snapshot(HostSnapshot::failed(
        "compute-b",
        "synthetic timeout; retaining readings",
    ));
    hardware.apply(ClusterCommand::OpenHardware);
    export("hardware-wide", 130, 38, out, |f| {
        tersh::cluster_ui::draw(f, &hardware)
    });
    export("hardware-phone", 40, 24, out, |f| {
        tersh::cluster_ui::draw(f, &hardware)
    });
    hardware.apply(ClusterCommand::DetailDown);
    export("hardware-phone-gpus", 40, 24, out, |f| {
        tersh::cluster_ui::draw(f, &hardware)
    });
    cluster.apply(ClusterCommand::Cancel);
    cluster.apply(ClusterCommand::OpenFilter);
    for ch in "compute".chars() {
        cluster.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    cluster.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    cluster.apply(ClusterCommand::CycleSort);
    export("cluster-filtered", 100, 28, out, |f| {
        tersh::cluster_ui::draw(f, &cluster)
    });
    cluster.apply(ClusterCommand::ClearFilter);
    cluster.apply(ClusterCommand::ToggleAttention);
    export("cluster-attention", 120, 30, out, |f| {
        tersh::cluster_ui::draw(f, &cluster)
    });
    cluster.apply(ClusterCommand::OpenEvents);
    export("cluster-events", 100, 28, out, |f| {
        tersh::cluster_ui::draw(f, &cluster)
    });

    let mut files = App::new(fixture.path().into()).unwrap();
    let mut places = tersh::places::Places::memory();
    places
        .visit("local", "local", &fixture.path().join("analysis"))
        .unwrap();
    places
        .toggle_pin("local", "local", &fixture.path().join("results"))
        .unwrap();
    files.set_places(places);
    files.handle_command(Command::OpenPlaces);
    export("places", 100, 28, out, |f| tersh::ui::draw(f, &files));

    let mut structured = App::new(fixture.path().join("config.json")).unwrap();
    structured.handle_command(Command::ToggleStructured);
    export("structured-json", 100, 28, out, |f| {
        tersh::ui::draw(f, &structured)
    });
    let log_path = fixture.path().join("build.log");
    fs::write(
        &log_path,
        (0..45)
            .map(|n| format!("12:30:{n:02} INFO  Completed item {n}; local demo data\n"))
            .collect::<String>(),
    )
    .unwrap();
    let mut logs = App::new(log_path).unwrap();
    logs.handle_command(Command::OpenLog);
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while logs.log_snapshot().is_none() {
        logs.poll_readers();
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    export("log-follow", 120, 30, out, |f| tersh::ui::draw(f, &logs));
    logs.handle_command(Command::ToggleLogPause);
    export("log-paused-phone", 40, 18, out, |f| {
        tersh::ui::draw(f, &logs)
    });
    logs.handle_command(Command::Cancel);
    export_file_flow(out, fixture.path());
    println!("Offline synthetic UI cell buffers: {}", out.display());
}

fn export_file_flow(out: &Path, root: &Path) {
    let path = root.join("field-survey");
    fs::create_dir(&path).unwrap();
    for subdir in [
        "archive",
        "calibration",
        "figures",
        "notebooks",
        "raw-data",
        "reports",
        "scripts",
    ] {
        fs::create_dir(path.join(subdir)).unwrap();
    }
    for (name, body) in [
        ("channels.toml", "[channels]\nwind = 'm/s'\n"),
        ("logger-2026-12-02.log", "08:30 station online\n"),
        (
            "observations.md",
            "# North ridge\n\nMorning observations and calibration notes.\n",
        ),
        ("README.md", "# Field survey\n\nHourly weather readings.\n"),
        ("stations.json", "{\"stations\": [\"north\",\"south\"]}\n"),
        ("summary.txt", "24 samples per station\n"),
        ("weather-2026-12-01.csv", "time,wind,rain\n07:00,1,0\n"),
        ("weather-2026-12-03.csv", "time,wind,rain\n07:00,4,0\n"),
        ("weather-notes.txt", "Wind speed in meters per second\n"),
    ] {
        fs::write(path.join(name), body).unwrap();
    }
    let mut csv = "Time,Site,Wind (m/s),Rain (mm),Temp (C)\n".to_owned();
    for (hour, wind, rain, temp) in [
        (6, 2.3, 0.0, 11.2),
        (7, 2.8, 0.0, 11.4),
        (8, 3.0, 0.0, 11.8),
        (9, 3.1, 0.2, 12.6),
        (10, 4.2, 0.5, 13.0),
        (11, 5.1, 0.3, 13.6),
        (12, 4.7, 0.0, 14.2),
        (13, 3.3, 0.0, 14.8),
        (14, 2.6, 0.0, 15.1),
        (15, 2.7, 0.0, 15.3),
        (16, 1.9, 0.0, 14.7),
        (17, 1.3, 0.0, 14.5),
        (18, 0.8, 0.0, 13.1),
        (19, 0.5, 0.0, 12.0),
    ] {
        csv.push_str(&format!(
            "{hour:02}:00,North,{wind:.1},{rain:.1},{temp:.1}\n"
        ));
    }
    fs::write(path.join("weather-2026-12-02.csv"), csv).unwrap();
    let mut app = App::new(path.clone()).unwrap();
    app.set_place_scope("station-07".into(), "synthetic".into());
    for i in 0..app.entries().len() {
        let name = &app.entries()[i].name;
        if name.starts_with("weather-2026") {
            let stop = name.ends_with("02.csv");
            app.handle_command(Command::ToggleSelect);
            if stop {
                break;
            }
        }
        app.handle_command(Command::Down);
    }
    app.handle_command(Command::ToggleStructured);
    export("workbench-survey", 128, 25, out, |f| {
        tersh::ui::draw(f, &app)
    });
    export("survey-phone", 40, 18, out, |f| tersh::ui::draw(f, &app));
    app.handle_command(Command::OpenFilter);
    for c in "weather".chars() {
        app.handle_command(Command::Input(c));
    }
    export("filter-phone", 40, 12, out, |f| tersh::ui::draw(f, &app));
    app.handle_command(Command::Cancel);
    app.handle_command(Command::OpenActions);
    export("picker", 92, 21, out, |f| tersh::ui::draw(f, &app));
    for c in "copy path".chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    export("picker-search", 40, 10, out, |f| tersh::ui::draw(f, &app));
    app.handle_key(KeyEvent::from(KeyCode::Esc));
    app.handle_command(Command::PermanentDelete);
    for c in "del".chars() {
        app.handle_command(Command::Input(c));
    }
    export("delete-phone", 40, 10, out, |f| tersh::ui::draw(f, &app));
    app.handle_command(Command::Cancel);
    app.handle_command(Command::ClearSelection);
    app.handle_command(Command::Rename);
    for _ in 0..4 {
        app.handle_key(KeyEvent::from(KeyCode::Left));
    }
    export("rename", 80, 14, out, |f| tersh::ui::draw(f, &app));
    app.handle_command(Command::Cancel);
    for n in 1..=12 {
        fs::write(
            path.join("archive")
                .join(format!("weather-2026-{n:02}.csv")),
            "",
        )
        .unwrap();
    }
    app.handle_command(Command::First);
    export("folder-preview", 96, 21, out, |f| tersh::ui::draw(f, &app));

    let recordings = path.join("raw-data");
    for sample in 1..=96 {
        fs::write(
            recordings.join(format!("station-07-sample-{sample:03}.csv")),
            "wind,rain,temp\n6.2,0.2,14.7\n",
        )
        .unwrap();
    }
    let mut batch = App::new_async(recordings).unwrap();
    batch.set_place_scope("station-07".into(), "synthetic".into());
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while batch.directory_loading() || batch.preview_loading() {
        batch.poll_readers();
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    batch.handle_command(Command::SelectAll);
    batch.handle_command(Command::CopyTo);
    for c in "../archive".chars() {
        batch.handle_command(Command::Input(c));
    }
    batch.handle_command(Command::Submit);
    // The UI alone can accept a finished check and start a copy. Draw the
    // actual first frame synchronously and cancel without accepting it.
    assert_eq!(batch.mode(), tersh::app::Mode::CheckingTransfer);
    for (name, width, height) in [("checking-copy", 94, 18), ("checking-phone", 40, 12)] {
        export(name, width, height, out, |f| tersh::ui::draw(f, &batch));
    }
    batch.handle_command(Command::Cancel);
    assert!(!batch.job_active());
}
