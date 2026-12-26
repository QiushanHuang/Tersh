//! One reusable, on-demand log worker per workbench. Inactive sessions schedule
//! no filesystem I/O; closing a view clears visible data and queues handle release.
use crate::{
    log_reader::{LogReader, LogSnapshot},
    reader::LatestReader,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const POLL_INTERVAL: Duration = Duration::from_millis(250);
// Recheck the path as well as the vnode (e.g. an ancestor was renamed).
const IDLE_RECHECK: Duration = Duration::from_secs(2);
const WAIT_FOR_READ: Duration = Duration::from_millis(20);

#[derive(Debug)]
enum LogRequest {
    Read {
        path: Arc<Path>,
        seen: Option<u64>,
        wake: crate::wakeup::Wake,
    },
    Close,
}

#[derive(Default)]
struct LogReply {
    update: Option<LogUpdate>,
    watch: Option<crate::wakeup::FileWatch>,
}

#[derive(Debug)]
struct LogUpdate {
    revision: u64,
    snapshot: LogSnapshot,
}

// Worker-owned state. A paused UI can be behind the stream by one read.
struct LogStream {
    path: Arc<Path>,
    reader: Option<LogReader>,
    revision: u64,
    last_error: Option<String>,
}

impl LogStream {
    fn new(path: Arc<Path>) -> Self {
        Self {
            path,
            reader: None,
            revision: 0,
            last_error: None,
        }
    }

    fn poll(
        &mut self,
        open: &mut impl FnMut(&Path) -> anyhow::Result<LogReader>,
        seen: Option<u64>,
    ) -> Option<LogUpdate> {
        let result = if let Some(reader) = &mut self.reader {
            reader.poll().map(|poll| poll.changed)
        } else {
            open(&self.path).map(|opened| {
                self.reader = Some(opened);
                true
            })
        };
        let changed = match result {
            Ok(changed) => {
                self.last_error = None;
                changed
            }
            Err(error) => {
                let message = format!("{error:#}");
                let changed = self.last_error.as_ref() != Some(&message);
                self.last_error = Some(message);
                changed
            }
        };
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        // A read may finish after pause and never reach the UI. Compare
        // with the last *accepted* revision so resume catches up at EOF.
        if seen == Some(self.revision) {
            return None;
        }
        let snapshot = match &self.reader {
            Some(reader) => reader.snapshot(),
            None => LogSnapshot {
                lines: Vec::new(),
                status: format!(
                    "Read error: {}",
                    crate::fs_core::escape_display(
                        self.last_error.as_deref().expect("open failed")
                    )
                ),
                paused: false,
                truncated: false,
                byte_count: 0,
                omitted_lines: 0,
                offset: 0,
            },
        };
        Some(LogUpdate {
            revision: self.revision,
            snapshot,
        })
    }
}

#[derive(Debug)]
pub(crate) struct LogSession {
    path: Arc<Path>,
    worker: LatestReader<LogRequest, LogReply>,
    watch: Option<crate::wakeup::FileWatch>,
    generation: u64,
    active: bool,
    in_flight: bool,
    next_poll: Instant,
    paused: bool,
    current: Option<LogUpdate>,
    wake: crate::wakeup::Wake,
}

impl LogSession {
    pub(crate) fn new(path: PathBuf) -> std::io::Result<Self> {
        Self::new_with_opener(path, LogReader::open)
    }

    pub(crate) fn new_with_opener(
        path: PathBuf,
        mut open: impl FnMut(&Path) -> anyhow::Result<LogReader> + Send + 'static,
    ) -> std::io::Result<Self> {
        let mut stream: Option<LogStream> = None;
        let worker = LatestReader::new("tersh-log-reader", move |request| {
            let LogRequest::Read { path, seen, wake } = request else {
                stream = None;
                return LogReply::default();
            };
            // Each open gets its own handle, even for the same pathname. A
            // queued Close can be superseded while this worker is blocked.
            if stream
                .as_ref()
                .is_some_and(|old| !Arc::ptr_eq(&old.path, &path))
            {
                stream = None;
            }
            let stream = stream.get_or_insert_with(|| LogStream::new(path));
            let update = stream.poll(&mut open, seen);
            // A busy log keeps the original bounded cadence. Only quiet local
            // files occupy a single one-shot watch, never one per write.
            let watch = if update.is_none() && stream.last_error.is_none() {
                stream.reader.as_ref().and_then(|r| r.watch_idle(&wake))
            } else {
                None
            };
            LogReply { update, watch }
        })?;
        let mut session = Self {
            path: path.into(),
            worker,
            watch: None,
            generation: 0,
            active: true,
            in_flight: false,
            next_poll: Instant::now(),
            paused: false,
            current: None,
            wake: Default::default(),
        };
        session.request_read();
        Ok(session)
    }

    pub(crate) fn set_wake(&mut self, wake: crate::wakeup::Wake) {
        self.worker.set_wake(wake.clone());
        self.wake = wake;
    }

    pub(crate) fn reopen(&mut self, path: PathBuf) {
        self.path = path.into();
        self.generation = self.generation.wrapping_add(1);
        self.active = true;
        self.paused = false;
        self.current = None;
        self.request_read();
    }

    fn request_read(&mut self) {
        self.watch = None;
        self.in_flight = true;
        self.next_poll = Instant::now() + POLL_INTERVAL;
        self.worker.submit(
            self.generation,
            LogRequest::Read {
                path: Arc::clone(&self.path),
                seen: self.current.as_ref().map(|update| update.revision),
                wake: self.wake.clone(),
            },
        );
    }

    pub(crate) fn deactivate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.active = false;
        self.watch = None;
        self.in_flight = false;
        self.paused = false;
        self.current = None;
        // Close supersedes queued reads. A currently blocked read is allowed to
        // return on this same worker; it cannot publish into the inactive view.
        self.worker.submit(self.generation, LogRequest::Close);
    }

    pub(crate) fn active(&self) -> bool {
        self.active
    }
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
    pub(crate) fn snapshot(&self) -> Option<&LogSnapshot> {
        self.current.as_ref().map(|update| &update.snapshot)
    }
    pub(crate) fn paused(&self) -> bool {
        self.paused
    }

    pub(crate) fn set_paused(&mut self, paused: bool) {
        if !self.active || self.paused == paused {
            return;
        }
        self.paused = paused;
        self.watch = None;
        // Before the first response the only visible content is a placeholder.
        // Accept that one explicit open, then freeze it without scheduling polls.
        if paused && self.current.is_none() && self.in_flight {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.worker.clear_pending();
        self.in_flight = false;
        self.next_poll = Instant::now();
        if let Some(current) = &mut self.current {
            current.snapshot.paused = paused;
        }
    }

    pub(crate) fn next_wake(&self, now: Instant) -> Option<Duration> {
        if !self.active {
            None
        } else if self.in_flight {
            Some(self.wake.completion_timeout(if now >= self.next_poll {
                Duration::from_millis(100)
            } else {
                WAIT_FOR_READ
            }))
        } else if self.paused {
            None
        } else if self.watch.is_some() {
            Some((self.next_poll + IDLE_RECHECK - POLL_INTERVAL).saturating_duration_since(now))
        } else {
            Some(self.next_poll.saturating_duration_since(now))
        }
    }

    pub(crate) fn poll(&mut self) -> bool {
        if !self.active || (self.paused && !self.in_flight) {
            return false;
        }
        let mut changed = false;
        if self.in_flight
            && let Some((generation, result)) = self.worker.take_result()
            && generation == self.generation
        {
            self.in_flight = false;
            if !self.paused {
                self.watch = result.watch;
            }
            if let Some(mut update) = result.update {
                update.snapshot.paused = self.paused;
                self.current = Some(update);
                changed = true;
            }
        }
        if self.watch.is_some() && self.wake.file_changed() {
            self.watch = None;
        }
        if self.next_wake(Instant::now()) == Some(Duration::ZERO) {
            self.request_read();
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    fn settle(session: &mut LogSession) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        session.next_poll = deadline;
        let mut changed = false;
        while session.in_flight {
            assert!(Instant::now() < deadline, "log worker did not finish");
            changed |= session.poll();
            std::thread::yield_now();
        }
        changed
    }

    // Consume a worker reply without publishing it, as happens when a pause
    // cancels a result after the reader has already advanced its offset.
    fn discarded_snapshot(session: &mut LogSession) -> bool {
        session.next_poll = Instant::now();
        assert!(!session.poll());
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some((generation, update)) = session.worker.take_result() {
                assert_eq!(generation, session.generation);
                return update.update.is_some();
            }
            assert!(Instant::now() < deadline, "log worker did not reply");
            std::thread::yield_now();
        }
    }

    #[test]
    fn quiet_log_needs_no_replacement_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("quiet.log");
        let mut stream = LogStream::new(path.clone().into());
        let mut open = LogReader::open;
        let missing = stream.poll(&mut open, None).unwrap();
        assert!(missing.snapshot.status.contains("error"));
        assert!(stream.poll(&mut open, Some(missing.revision)).is_none());
        fs::write(&path, "line\n".repeat(2_000)).unwrap();
        let loaded = stream.poll(&mut open, Some(missing.revision)).unwrap();
        assert_eq!(loaded.snapshot.lines.len(), 2_000);
        assert!(stream.poll(&mut open, Some(loaded.revision)).is_none());
    }

    #[test]
    fn wake_deadline_only_tracks_work_the_log_view_can_use() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut session = LogSession::new(file.path().into()).unwrap();
        assert_eq!(session.next_wake(Instant::now()), Some(WAIT_FOR_READ));
        assert!(settle(&mut session));
        let due = session.next_poll;
        assert_eq!(session.next_wake(due - POLL_INTERVAL), Some(POLL_INTERVAL));
        assert_eq!(session.next_wake(due + POLL_INTERVAL), Some(Duration::ZERO));
        session.set_paused(true);
        assert_eq!(session.next_wake(Instant::now()), None);
        session.set_paused(false);
        assert_eq!(session.next_wake(Instant::now()), Some(Duration::ZERO));
        session.deactivate();
        assert_eq!(session.next_wake(Instant::now()), None);
    }

    #[test]
    fn reopening_the_same_path_supersedes_an_unpublished_open_even_after_pause() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("output.log");
        fs::write(&path, "old\n").unwrap();
        let (started, wait) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let mut first = true;
        let mut session = LogSession::new_with_opener(path.clone(), move |path| {
            let reader = LogReader::open(path)?;
            if first {
                first = false;
                started.send(()).unwrap();
                blocked.recv_timeout(Duration::from_secs(2)).unwrap();
            }
            Ok(reader)
        })
        .unwrap();
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        session.deactivate();
        fs::write(&path, "new\n").unwrap();
        session.reopen(path);
        session.set_paused(true);
        session.set_paused(false);
        assert!(!session.poll());
        release.send(()).unwrap();
        assert!(settle(&mut session));
        assert_eq!(session.snapshot().unwrap().lines, ["new"]);
    }

    #[test]
    fn resume_publishes_bytes_consumed_by_a_cancelled_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stream.log");
        fs::write(&path, "original\n").unwrap();
        let mut session = LogSession::new(path.clone()).unwrap();
        assert!(settle(&mut session));
        writeln!(
            fs::OpenOptions::new().append(true).open(&path).unwrap(),
            "next"
        )
        .unwrap();
        assert!(discarded_snapshot(&mut session));
        session.set_paused(true);
        assert!(!session.poll());
        assert_eq!(session.snapshot().unwrap().lines, ["original"]);
        session.set_paused(false);
        assert!(!session.poll());
        assert!(settle(&mut session));
        assert_eq!(session.snapshot().unwrap().lines, ["original", "next"]);
        assert!(!discarded_snapshot(&mut session));
    }

    #[test]
    fn a_repeated_error_is_quiet_but_recovery_at_the_same_offset_is_published() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("service.log");
        let moved = dir.path().join("moved.log");
        fs::write(&path, "retained\n").unwrap();
        let mut stream = LogStream::new(path.clone().into());
        let mut open = LogReader::open;
        let loaded = stream.poll(&mut open, None).unwrap();
        fs::rename(&path, &moved).unwrap();
        let failed = stream.poll(&mut open, Some(loaded.revision)).unwrap();
        assert!(failed.snapshot.status.contains("error"));
        assert_eq!(failed.snapshot.lines, ["retained"]);
        assert!(stream.poll(&mut open, Some(failed.revision)).is_none());
        fs::rename(&moved, &path).unwrap();
        let recovered = stream.poll(&mut open, Some(failed.revision)).unwrap();
        assert!(recovered.snapshot.status.contains("recovered"));
        assert_eq!(recovered.snapshot.lines, ["retained"]);
    }
}
