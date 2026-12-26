//! Interrupt the TUI's wait for background completions. Events still come
//! exclusively from Crossterm on the UI thread, including after an editor.
use crossterm::event;
use std::{io, time::Duration};

#[derive(Clone, Debug, Default)]
pub(crate) struct Wake {
    #[cfg(unix)]
    waker: std::sync::Weak<mio::Waker>,
    #[cfg(target_os = "macos")]
    log: std::sync::Weak<mac::LogEvents>,
}

#[cfg(target_os = "macos")]
pub(crate) use mac::FileWatch;

#[cfg(not(target_os = "macos"))]
#[derive(Debug)]
pub(crate) struct FileWatch;

impl Wake {
    pub(crate) fn watch(&self, _file: &std::fs::File) -> Option<FileWatch> {
        #[cfg(target_os = "macos")]
        if let Some(log) = self.log.upgrade() {
            return log.arm(_file).ok();
        }
        None
    }

    pub(crate) fn file_changed(&self) -> bool {
        #[cfg(target_os = "macos")]
        if let Some(log) = self.log.upgrade() {
            return log.take();
        }
        false
    }

    pub(crate) fn notify(&self) {
        #[cfg(unix)]
        if let Some(waker) = self.waker.upgrade() {
            // The result is already published. A wakeup is only a hint and
            // may coalesce with other completions or race terminal shutdown.
            let _ = waker.wake();
        }
    }

    pub(crate) fn completion_timeout(&self, fallback: Duration) -> Duration {
        #[cfg(unix)]
        if self.waker.strong_count() > 0 {
            // A watchdog only while work is outstanding. Idle has no timer.
            return Duration::from_secs(1);
        }
        fallback
    }
}

pub(crate) struct TerminalWait {
    check_buffer: bool,
    #[cfg(unix)]
    bridge: Option<unix::Bridge>,
}

impl TerminalWait {
    pub(crate) fn new() -> Self {
        Self {
            check_buffer: true,
            #[cfg(unix)]
            bridge: unix::Bridge::new().ok(),
        }
    }

    pub(crate) fn wake(&self) -> Wake {
        #[cfg(unix)]
        if let Some(bridge) = &self.bridge {
            return bridge.wake.clone();
        }
        Wake::default()
    }

    pub(crate) fn read(&mut self) -> io::Result<event::Event> {
        self.check_buffer = true;
        event::read()
    }

    pub(crate) fn more_keys(&mut self) -> io::Result<bool> {
        // A true poll stores the next event inside Crossterm. Even when the
        // batch stops here, the OS may have no more bytes left to report.
        self.check_buffer = event::poll(Duration::ZERO)?;
        Ok(self.check_buffer)
    }

    /// True guarantees a subsequent Crossterm read can run. A false wake
    /// returns to the outer loop to check *all* worker slots and deadlines.
    pub(crate) fn poll(&mut self, timeout: Duration) -> io::Result<bool> {
        #[cfg(unix)]
        if let Some(bridge) = &mut self.bridge {
            // Crossterm may have buffered a pasted sequence after a read.
            // A timer or worker completion alone cannot add buffered keys.
            if std::mem::take(&mut self.check_buffer) && event::poll(Duration::ZERO)? {
                return Ok(true);
            }
            if timeout.is_zero() {
                return Ok(false);
            }
            match bridge.wait(timeout) {
                Ok(true) => return event::poll(Duration::ZERO),
                Ok(false) => return Ok(false),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(false),
                Err(_) => {
                    // A descriptor was revoked or cannot be monitored here.
                    // Let the ordinary input backend report its own errors.
                    self.bridge = None;
                    return Ok(false);
                }
            }
        }
        event::poll(timeout)
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use mio::{Events, Interest, Poll, Token, Waker, unix::SourceFd};
    use signal_hook_mio::v1_0::Signals;
    use std::{io::IsTerminal, os::fd::AsRawFd, sync::Arc};

    const INPUT: Token = Token(0);
    const RESIZE: Token = Token(1);
    const WORKER: Token = Token(2);

    pub(super) struct Bridge {
        queue: Poll,
        signals: Signals,
        events: Events,
        pub(super) wake: Wake,
        _waker: Arc<Waker>,
        #[cfg(target_os = "macos")]
        log: Option<Arc<mac::LogEvents>>,
    }

    impl Bridge {
        pub(super) fn new() -> io::Result<Self> {
            let stdin = io::stdin();
            if !stdin.is_terminal() {
                // Crossterm can instead open /dev/tty for redirected input.
                return Err(io::ErrorKind::Unsupported.into());
            }
            // Install Crossterm's signal handler before our wake listener.
            // event::poll only buffers input; it never consumes a user key.
            event::poll(Duration::ZERO)?;
            Self::register(&stdin)
        }

        fn register(input: &impl AsRawFd) -> io::Result<Self> {
            let queue = Poll::new()?;
            let registry = queue.registry();
            registry.register(&mut SourceFd(&input.as_raw_fd()), INPUT, Interest::READABLE)?;
            let mut signals = Signals::new([libc::SIGWINCH])?;
            registry.register(&mut signals, RESIZE, Interest::READABLE)?;
            let waker = Arc::new(Waker::new(registry, WORKER)?);
            #[cfg(target_os = "macos")]
            let log = registry
                .try_clone()
                .ok()
                .map(mac::LogEvents::new)
                .map(Arc::new);
            let wake = Wake {
                waker: Arc::downgrade(&waker),
                #[cfg(target_os = "macos")]
                log: log.as_ref().map(Arc::downgrade).unwrap_or_default(),
            };
            Ok(Self {
                queue,
                signals,
                wake,
                _waker: waker,
                #[cfg(target_os = "macos")]
                log,
                events: Events::with_capacity(3),
            })
        }

        pub(super) fn wait(&mut self, timeout: Duration) -> io::Result<bool> {
            self.queue.poll(&mut self.events, Some(timeout))?;
            #[cfg(target_os = "macos")]
            if let Some(log) = &self.log
                && self.events.iter().any(|e| e.token() == mac::LOG)
            {
                log.mark();
            }
            if self.events.iter().any(|e| e.token() == RESIZE) {
                self.signals.pending().for_each(drop);
            }
            Ok(self
                .events
                .iter()
                .any(|e| matches!(e.token(), INPUT | RESIZE)))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            io::{Read, Write},
            os::unix::net::UnixStream,
        };

        #[test]
        fn a_worker_can_finish_before_wait_without_losing_input() {
            let (mut input, mut writer) = UnixStream::pair().unwrap();
            let mut bridge = Bridge::register(&input).unwrap();
            for _ in 0..10 {
                bridge.wake.notify();
            }
            assert!(!bridge.wait(Duration::from_secs(2)).unwrap());
            assert!(bridge.events.iter().any(|e| e.token() == WORKER));
            writer.write_all(b"j").unwrap();
            assert!(bridge.wait(Duration::from_secs(2)).unwrap());
            assert!(bridge.events.iter().any(|e| e.token() == INPUT));
            let mut key = [0];
            input.read_exact(&mut key).unwrap();
            assert_eq!(key, *b"j");
        }

        #[cfg(target_os = "macos")]
        #[test]
        fn changes_wake_the_loop_only_while_an_idle_file_is_watched() {
            let (input, _other) = UnixStream::pair().unwrap();
            let mut bridge = Bridge::register(&input).unwrap();
            let mut file = tempfile::NamedTempFile::new().unwrap();
            let guard = bridge.wake.watch(file.as_file()).expect("local test watch");
            file.write_all(b"first").unwrap();
            assert!(!bridge.wait(Duration::from_secs(1)).unwrap());
            assert!(bridge.wake.file_changed());
            assert!(!bridge.wake.file_changed());
            drop(guard);
            file.write_all(b"second").unwrap();
            bridge.wait(Duration::ZERO).unwrap();
            assert!(!bridge.wake.file_changed());
        }

        #[test]
        fn notification_follows_publication_and_survives_late_registration() {
            use crate::reader::LatestReader;
            let (input, _other) = UnixStream::pair().unwrap();
            let mut bridge = Bridge::register(&input).unwrap();
            let reader = LatestReader::new("test-completion", |q| q).unwrap();
            reader.set_wake(bridge.wake.clone());
            reader.submit(1, "current");
            assert!(!bridge.wait(Duration::from_secs(2)).unwrap());
            assert!(bridge.events.iter().any(|e| e.token() == WORKER));
            reader.set_wake(bridge.wake.clone());
            assert!(!bridge.wait(Duration::from_secs(2)).unwrap());
            assert!(bridge.events.iter().any(|e| e.token() == WORKER));
            assert_eq!(reader.take_result(), Some((1, "current")));
        }
    }
}

// The guard owns its watch descriptor independently of the reader. Closing
// it on pause, rotation or exit removes the OS watch without a helper thread.
#[cfg(target_os = "macos")]
mod mac {
    use mio::{Interest, Registry, Token, unix::SourceFd};
    use rustix::event::kqueue::{self, Event, EventFilter, EventFlags, VnodeEvents};
    use std::{
        fs::File,
        io,
        os::fd::{AsRawFd, OwnedFd},
        sync::atomic::{AtomicBool, Ordering},
        time::Duration,
    };

    pub(super) const LOG: Token = Token(3);

    #[derive(Debug)]
    pub(crate) struct FileWatch {
        // Drop order is significant. The vnode must outlive its kqueue.
        _queue: OwnedFd,
        _file: File,
    }

    #[derive(Debug)]
    pub(super) struct LogEvents {
        registry: Registry,
        changed: AtomicBool,
    }
    impl LogEvents {
        pub(super) fn new(registry: Registry) -> Self {
            Self {
                registry,
                changed: AtomicBool::new(false),
            }
        }
        pub(super) fn mark(&self) {
            self.changed.store(true, Ordering::Release);
        }
        pub(super) fn take(&self) -> bool {
            self.changed.swap(false, Ordering::AcqRel)
        }

        pub(super) fn arm(&self, file: &File) -> io::Result<FileWatch> {
            if rustix::fs::fstatfs(file)?.f_flags & libc::MNT_LOCAL as u32 == 0 {
                return Err(io::ErrorKind::Unsupported.into());
            }
            let file = file.try_clone()?;
            let queue = kqueue::kqueue()?;
            rustix::io::fcntl_setfd(&queue, rustix::io::FdFlags::CLOEXEC)?;
            let change = Event::new(
                EventFilter::Vnode {
                    vnode: file.as_raw_fd(),
                    flags: VnodeEvents::WRITE
                        | VnodeEvents::EXTEND
                        | VnodeEvents::RENAME
                        | VnodeEvents::DELETE
                        | VnodeEvents::REVOKE
                        | VnodeEvents::ATTRIBUTES
                        | VnodeEvents::LINK,
                },
                EventFlags::ADD | EventFlags::CLEAR | EventFlags::ONESHOT,
                std::ptr::null_mut(),
            );
            // SAFETY: the watched descriptor is a private clone. In both the
            // error path and FileWatch, queue is dropped before file.
            unsafe {
                kqueue::kevent(
                    &queue,
                    &[change],
                    &mut [change; 0][..],
                    Some(Duration::ZERO),
                )?;
            }
            self.registry
                .register(&mut SourceFd(&queue.as_raw_fd()), LOG, Interest::READABLE)?;
            Ok(FileWatch {
                _queue: queue,
                _file: file,
            })
        }
    }
}
