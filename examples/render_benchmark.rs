//! Offline renderer cost with synthetic host histories. No probes are launched.
use ratatui::{Terminal, backend::TestBackend};
use std::time::Instant;
use tersh::cluster::{ClusterApp, ClusterCommand, ClusterInventory, HostSnapshot, ProbeReport};

fn main() {
    let mut cases = Vec::new();
    let mut updates = Vec::new();
    for count in [20, 200, 1000] {
        let data = serde_json::json!({"servers": (0..count).map(|n| serde_json::json!({
            "alias": format!("node-{n:04}"), "campus_ip": format!("node-{n:04}.invalid"),
            "ssh_user": "fixture", "role": "Offline render fixture"
        })).collect::<Vec<_>>() });
        let inventory = ClusterInventory::from_json(&data.to_string()).unwrap();
        for cycles in [0, 1, 4] {
            updates.push(update_case(&inventory, cycles));
        }
        let mut app = ClusterApp::new(inventory.hosts().to_vec());
        for n in 0..count {
            for sample in 0..60 {
                app.apply_snapshot(HostSnapshot::online(
                    format!("node-{n:04}"),
                    ProbeReport::parse(&format!(
                        "load=1.2\nmemory={}% used\nstorage=42% used\n",
                        20 + sample
                    )),
                    24,
                ));
            }
        }
        for (width, height) in [(40, 18), (80, 24), (120, 36), (160, 40)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let mut times = Vec::new();
            for run in 0..35 {
                let start = Instant::now();
                terminal.draw(|f| tersh::cluster_ui::draw(f, &app)).unwrap();
                if run >= 5 {
                    times.push(start.elapsed().as_secs_f64() * 1000.0);
                }
            }
            times.sort_by(f64::total_cmp);
            cases.push(serde_json::json!({"hosts":count,"samples_per_host":60,"width":width,"height":height,
                "render_ms_p50":times[15],"render_ms_p95":times[28],"runs":times.len()}));
        }
    }
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({
        "remote_hosts_contacted":false,
        "scope":"Synthetic snapshots and ratatui TestBackend; elapsed render time includes buffer work, not terminal transport or probes.",
        "cases":cases,
        "updates":updates
    })).unwrap());
}

// Measure the burst a full set of concurrently running probes can produce.
// Construct all inputs before starting the timer and never spawn a probe.
fn update_case(inventory: &ClusterInventory, cycles: usize) -> serde_json::Value {
    let count = inventory.hosts().len();
    let mut app = ClusterApp::from_inventory(inventory.clone());
    for _ in 0..cycles {
        app.apply(ClusterCommand::CycleSort);
    }
    let sample = |i: usize| {
        HostSnapshot::online(
            format!("node-{:04}", i % count),
            ProbeReport::parse(&format!(
                "load=1.1\nmemory={}% used\nstorage=50% used\n",
                i * 7 % 100
            )),
            18,
        )
    };
    for n in 0..count {
        app.apply_snapshot(sample(n));
    }
    let mut times = Vec::new();
    for round in 0..31 {
        let batch = (0..16).map(|n| sample(n + round * 101)).collect::<Vec<_>>();
        let start = Instant::now();
        for snapshot in batch {
            app.apply_snapshot(snapshot);
        }
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(app.cursor());
        if round > 0 {
            times.push(elapsed);
        }
    }
    times.sort_by(f64::total_cmp);
    serde_json::json!({"hosts":count,"sort":app.sort_label(),"updates_per_batch":16,
        "update_ms_p50":times[15],"update_ms_p95":times[28],"runs":times.len()})
}
