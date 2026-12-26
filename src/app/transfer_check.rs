//! A single, lazily started reader checks bulk destinations. It cannot launch
//! jobs. Only the UI can accept a result and hand its identities to a writer.
use super::{BufferedPath, PendingFileOperation, TransferKind, destination_for_paste};
use crate::{reader::LatestReader, wakeup::Wake};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

pub(super) const ASYNC_THRESHOLD: usize = 64;

#[derive(Debug, Default)]
struct Control {
    cancelled: AtomicBool,
    completed: AtomicUsize,
}

#[derive(Debug)]
pub(crate) struct Progress {
    control: Arc<Control>,
    pub(crate) total: usize,
    pub(crate) checked: usize,
    pub(crate) destination: PathBuf,
    pub(crate) action: &'static str,
}

#[derive(Debug)]
struct Request {
    operation: PendingFileOperation,
    control: Arc<Control>,
}

pub(super) enum Update {
    Waiting(bool),
    Ready(PendingFileOperation),
}

#[derive(Debug, Default)]
pub(super) struct Checks {
    worker: Option<LatestReader<Request, Option<PendingFileOperation>>>,
    generation: u64,
    progress: Option<Progress>,
}

impl Checks {
    pub(super) fn progress(&self) -> Option<&Progress> {
        self.progress.as_ref()
    }
    pub(super) fn begin(
        &mut self,
        operation: PendingFileOperation,
        wake: Wake,
    ) -> std::io::Result<()> {
        if self.worker.is_none() {
            let reader = LatestReader::new("tersh-destination-reader", |request: Request| {
                inspect(request.operation, Some(&request.control))
            })?;
            reader.set_wake(wake);
            self.worker = Some(reader);
        }
        self.generation = self.generation.wrapping_add(1);
        let control = Arc::new(Control::default());
        self.progress = Some(Progress {
            control: Arc::clone(&control),
            total: operation.paths.len(),
            checked: 0,
            destination: operation.destination.clone(),
            action: match operation.kind {
                TransferKind::Copy => "Copy",
                TransferKind::Cut => "Move",
            },
        });
        self.worker
            .as_ref()
            .expect("destination reader")
            .submit(self.generation, Request { operation, control });
        Ok(())
    }
    pub(super) fn poll(&mut self) -> Update {
        let Some(progress) = &mut self.progress else {
            return Update::Waiting(false);
        };
        if let Some((generation, Some(operation))) =
            self.worker.as_ref().and_then(LatestReader::take_result)
            && generation == self.generation
        {
            self.progress = None;
            return Update::Ready(operation);
        }
        let last = progress.checked;
        progress.checked = progress.control.completed.load(Ordering::Relaxed);
        Update::Waiting(last != progress.checked)
    }
    pub(super) fn cancel(&mut self) {
        if let Some(progress) = self.progress.take() {
            progress.control.cancelled.store(true, Ordering::Release);
            if let Some(reader) = &self.worker {
                reader.clear_pending();
            }
        }
    }
}

impl Drop for Checks {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub(super) fn check_now(operation: PendingFileOperation) -> PendingFileOperation {
    inspect(operation, None).expect("synchronous checks have no cancellation token")
}

fn inspect(
    mut operation: PendingFileOperation,
    control: Option<&Control>,
) -> Option<PendingFileOperation> {
    for (index, source) in operation.paths.iter().enumerate() {
        if let Some(state) = control {
            if state.cancelled.load(Ordering::Acquire) {
                return None;
            }
            if index % 128 == 0 {
                state.completed.store(index, Ordering::Relaxed);
            }
        }
        // The same no-follow stat detects a conflict and binds its identity.
        // An unseen or unreadable path never acquires replacement permission.
        if let Ok(path) = destination_for_paste(&source.path, &operation.destination)
            && let Ok(existing) = BufferedPath::new(path)
        {
            operation.approved_conflicts.push(existing);
            if !operation.allow_replace {
                // Move jobs skip existing paths and do not offer replacement.
                break;
            }
        }
    }
    Some(operation)
}
