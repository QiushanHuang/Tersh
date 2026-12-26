use super::*;
use tempfile::{TempDir, tempdir};

fn store() -> (TempDir, PathBuf, Places) {
    let root = tempdir().unwrap();
    let file = root.path().join("places.json");
    let mut store = Places::load(file.clone()).unwrap();
    store.enable_visit_batching();
    (root, file, store)
}

fn local(name: &str) -> PathBuf {
    Path::new("/synthetic").join(name)
}

#[test]
fn a_visit_is_visible_immediately_and_saved_once_after_settling() {
    let (_root, file, mut places) = store();
    let now = Instant::now();
    assert_eq!(places.next_save(now), None);
    places.visit("local", "local", &local("one")).unwrap();
    assert!(
        !file.exists(),
        "ordinary navigation should not wait on disk"
    );
    assert_eq!(places.recent("local", "local")[0].path, local("one"));
    let due = now
        + places
            .next_save(now)
            .expect("pending history must have a deadline");
    places.flush_if_due(due - Duration::from_nanos(1)).unwrap();
    assert!(!file.exists());
    places.flush_if_due(due).unwrap();
    assert_eq!(
        Places::load(file.clone()).unwrap().entries(),
        places.entries()
    );
    assert_eq!(places.next_save(due), None);
    let _held = lock_state(&file.with_extension("json.lock")).unwrap();
    places.flush().unwrap();
    places.flush_if_due(due + Duration::from_secs(10)).unwrap();
}

#[test]
fn flush_on_exit_keeps_all_recent_visits_and_respects_identity_and_limits() {
    let (_root, file, mut places) = store();
    places.toggle_pin("work", "one", &local("pinned")).unwrap();
    for i in 0..160 {
        places
            .visit("work", "one", &local(&format!("item-{i}")))
            .unwrap();
    }
    places.visit("work", "two", &local("elsewhere")).unwrap();
    assert_eq!(Places::load(file.clone()).unwrap().entries().len(), 1);
    assert_eq!(places.entries().len(), PLACE_LIMIT);
    places.flush().unwrap();
    drop(places);
    let reopened = Places::load(file.clone()).unwrap();
    assert_eq!(reopened.entries().len(), PLACE_LIMIT);
    assert!(reopened.recent("work", "one")[0].pinned);
    assert_eq!(reopened.recent("work", "one")[1].path, local("item-159"));
    assert_eq!(reopened.recent("work", "two")[0].path, local("elsewhere"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn explicit_pin_forget_and_clear_commit_current_state_without_a_stale_timer() {
    let (_root, file, mut places) = store();
    let pinned = local("pinned");
    let other = local("another");
    let now = Instant::now();
    places.visit("a", "A", &pinned).unwrap();
    places.visit("b", "B", &other).unwrap();
    assert!(!file.exists());
    places.toggle_pin("a", "A", &pinned).unwrap();
    let reloaded = Places::load(file.clone()).unwrap();
    assert_eq!(reloaded.entries(), places.entries());
    assert!(reloaded.entries()[0].pinned);
    assert_eq!(places.next_save(now), None);

    places.visit("a", "A", &local("forgotten")).unwrap();
    places.remove("a", "A", &local("forgotten")).unwrap();
    assert_eq!(places.next_save(now), None);
    assert_eq!(
        Places::load(file.clone()).unwrap().entries(),
        places.entries()
    );
    places.visit("a", "A", &local("cleared")).unwrap();
    places.clear_recent("a", "A").unwrap();
    assert_eq!(places.next_save(now), None);
    places.flush_if_due(now + Duration::from_secs(5)).unwrap();
    let durable = Places::load(file).unwrap();
    assert_eq!(durable.entries().len(), 2);
    assert_eq!(durable.recent("b", "B")[0].path, other);
    assert_eq!(durable.recent("a", "A")[0].path, pinned);
}

#[test]
fn concurrent_session_wins_over_a_pending_batch_or_a_pin() {
    for explicit in [false, true] {
        let (_root, file, mut places) = store();
        places.toggle_pin("a", "A", &local("committed")).unwrap();
        let original = places.entries().to_vec();
        let mut other = Places::load(file.clone()).unwrap();
        places.visit("a", "A", &local("pending")).unwrap();
        other.visit("b", "B", &local("outside")).unwrap();
        let result = if explicit {
            places.toggle_pin("a", "A", &local("pending"))
        } else {
            places.flush()
        };
        assert!(result.unwrap_err().to_string().contains("another session"));
        assert_eq!(places.entries(), original);
        assert_eq!(places.next_save(Instant::now()), None);
        places.flush().unwrap();
        assert_eq!(Places::load(file).unwrap().entries(), other.entries());
    }
}

#[cfg(unix)]
#[test]
fn delayed_write_never_follows_a_replaced_file_or_bypasses_the_lock() {
    let (root, file, mut places) = store();
    places.visit("local", "local", &local("one")).unwrap();
    let lock = lock_state(&file.with_extension("json.lock")).unwrap();
    assert!(places.flush().is_err());
    assert!(places.entries().is_empty());
    assert_eq!(places.next_save(Instant::now()), None);
    drop(lock);
    places.visit("local", "local", &local("two")).unwrap();
    let target = root.path().join("unrelated.json");
    fs::write(&target, b"[]").unwrap();
    std::os::unix::fs::symlink(&target, &file).unwrap();
    assert!(places.flush().is_err());
    assert!(places.entries().is_empty());
    assert_eq!(fs::read(&target).unwrap(), b"[]");
    assert!(fs::symlink_metadata(file).unwrap().file_type().is_symlink());
}

#[test]
fn disabled_and_memory_only_stores_never_request_a_timer() {
    let mut off = Places::disabled();
    let mut memory = Places::memory();
    for place in [&mut off, &mut memory] {
        place.enable_visit_batching();
        place.visit("a", "A", &local("one")).unwrap();
        assert_eq!(place.next_save(Instant::now()), None);
        place.flush().unwrap();
    }
    assert!(off.entries().is_empty());
    assert_eq!(memory.entries().len(), 1);
}

#[test]
fn invalid_input_cannot_erase_valid_pending_entries() {
    let (_root, file, mut places) = store();
    places.visit("a", "A", &local("initial")).unwrap();
    assert!(places.visit("a", "A", Path::new("relative")).is_err());
    assert!(places.toggle_pin("a", "A", Path::new("relative")).is_err());
    assert!(!file.exists());
    places.flush().unwrap();
    let restored = Places::load(file).unwrap();
    assert_eq!(restored.entries().len(), 1);
    assert_eq!(restored.entries()[0].path, local("initial"));
}

#[test]
fn rapid_visits_extend_only_until_the_first_visits_deadline() {
    let start = Instant::now();
    let mut batch = VisitBatch::new(Vec::new(), start);
    assert_eq!(batch.due, start + Duration::from_millis(250));
    for milliseconds in (100..=1200).step_by(100) {
        batch.extend(start + Duration::from_millis(milliseconds));
        assert_eq!(
            batch.due,
            start + Duration::from_millis((milliseconds + 250).min(1000))
        );
    }
    let mut late = VisitBatch::new(Vec::new(), start);
    late.extend(start + Duration::from_millis(500));
    assert_eq!(late.due, start + Duration::from_millis(250));
}

#[test]
fn deferred_entries_respect_the_byte_budget_before_flushing() {
    let (_root, file, mut places) = store();
    let suffix = "x".repeat(3900);
    for i in 0..28 {
        places
            .visit("local", "local", &local(&format!("{i}-{suffix}")))
            .unwrap();
        assert!(serde_json::to_vec(places.entries()).unwrap().len() <= BYTE_LIMIT);
    }
    assert!(!file.exists());
    places.flush().unwrap();
    assert!(fs::metadata(&file).unwrap().len() <= BYTE_LIMIT as u64);
    assert_eq!(Places::load(file).unwrap().entries(), places.entries());
}

#[test]
fn the_default_api_still_commits_before_returning() {
    let root = tempdir().unwrap();
    let file = root.path().join("places.json");
    let mut regular = Places::load(file.clone()).unwrap();
    regular.visit("host", "id", &local("immediate")).unwrap();
    assert_eq!(Places::load(file).unwrap().entries(), regular.entries());
    assert_eq!(regular.next_save(Instant::now()), None);
}
