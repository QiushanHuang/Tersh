//! One worker per active job with a coalesced, constant-size progress snapshot.
use crate::{fs_ops, trash};
use anyhow::{Context, Result, bail};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Copy { replace: bool, skip_conflicts: bool },
    Move { skip_conflicts: bool },
    Trash,
    Delete,
    Restore,
}

impl JobKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy { .. } => "Copy",
            Self::Move { .. } => "Move",
            Self::Trash => "Trash",
            Self::Delete => "Delete",
            Self::Restore => "Restore",
        }
    }
}

#[derive(Debug, Clone)]
pub struct JobRequest {
    pub kind: JobKind,
    pub sources: Vec<PathBuf>,
    pub destination: Option<PathBuf>,
    pub work_root: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct JobProgress {
    pub label: String,
    pub current_path: Option<PathBuf>,
    pub copied_bytes: u64,
    pub completed: usize,
    pub total: usize,
    pub cancelling: bool,
}

#[derive(Debug, Clone)]
pub struct JobFailure {
    pub path: PathBuf,
    pub error: String,
}

#[derive(Debug, Clone, Default)]
pub struct JobResult {
    pub succeeded: Vec<PathBuf>,
    pub failed: Vec<JobFailure>,
    pub skipped: Vec<PathBuf>,
    pub unprocessed: Vec<PathBuf>,
    pub cancelled: bool,
}

#[derive(Debug)]
struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("operation cancelled")
    }
}
impl std::error::Error for Cancelled {}

#[derive(Debug)]
pub struct JobHandle {
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<JobProgress>>,
    result: Arc<Mutex<Option<JobResult>>>,
    worker: Option<JoinHandle<()>>,
}

/// A replacement is authorized for an individual observed object, never
/// implicitly for all names in a batch.
#[derive(Debug, Clone)]
pub(crate) struct ItemIdentities {
    pub(crate) source: fs_ops::FileIdentity,
    pub(crate) replacement: Option<fs_ops::FileIdentity>,
}

impl JobHandle {
    pub fn spawn(request: JobRequest) -> Result<Self> {
        let replacing = matches!(request.kind, JobKind::Copy { replace: true, .. });
        let directory = request
            .destination
            .as_deref()
            .map(fs_ops::capture_path_identity)
            .transpose()?;
        let mut identities: Vec<_> = request
            .sources
            .iter()
            .map(|path| {
                (
                    path.clone(),
                    fs_ops::capture_path_identity(path)
                        .map(|source| {
                            let replacement = if replacing {
                                request
                                    .destination
                                    .as_ref()
                                    .and_then(|dir| fs_ops::destination_for_paste(path, dir).ok())
                                    .and_then(|target| fs_ops::capture_path_identity(&target).ok())
                            } else {
                                None
                            };
                            ItemIdentities {
                                source,
                                replacement,
                            }
                        })
                        .map_err(|error| format!("{error:#}")),
                )
            })
            .collect();
        identities.sort_by(|a, b| a.0.cmp(&b.0));
        Self::spawn_validated(
            Arc::new(request),
            Default::default(),
            directory,
            move |source, _| {
                let index = identities.partition_point(|(path, _)| path.as_path() < source);
                let (_, identity) = identities
                    .get(index)
                    .filter(|(path, _)| path == source)
                    .context("source identity unavailable")?;
                match identity {
                    Ok(identity) => Ok(identity.clone()),
                    Err(error) => bail!("{error}"),
                }
            },
        )
    }

    /// Carries the UI's captured source and approved-conflict identities into
    /// the worker; do not recapture them when a delayed prompt is accepted.
    pub(crate) fn spawn_validated(
        request: Arc<JobRequest>,
        wake: crate::wakeup::Wake,
        directory: Option<fs_ops::FileIdentity>,
        validate: impl Fn(&Path, Option<&Path>) -> Result<ItemIdentities> + Send + 'static,
    ) -> Result<Self> {
        if request.sources.is_empty() {
            bail!("file job has no sources");
        }
        if matches!(request.kind, JobKind::Copy { .. } | JobKind::Move { .. }) {
            let destination = request
                .destination
                .as_ref()
                .context("copy/move job requires a destination")?;
            fs_ops::ensure_same_object(
                destination,
                directory
                    .as_ref()
                    .context("destination identity unavailable")?,
            )?;
            if !destination.is_dir() {
                bail!("job destination is not a directory");
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(JobProgress {
            label: request.kind.label().into(),
            total: request.sources.len(),
            ..JobProgress::default()
        }));
        let result = Arc::new(Mutex::new(None));
        let worker_cancel = cancel.clone();
        let worker_progress = progress.clone();
        let worker_result = result.clone();
        let worker = thread::Builder::new()
            .name("tersh-file-job".into())
            .spawn(move || {
                let output = run(
                    &request,
                    &worker_cancel,
                    &worker_progress,
                    directory.as_ref(),
                    &validate,
                );
                drop(validate);
                drop(request);
                *worker_result.lock().unwrap_or_else(|p| p.into_inner()) = Some(output);
                wake.notify();
            })
            .context("failed to start file worker")?;
        Ok(Self {
            cancel,
            progress,
            result,
            worker: Some(worker),
        })
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
        self.progress
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .cancelling = true;
    }

    pub fn progress(&self) -> JobProgress {
        self.progress
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Consumes the result once. Never blocks waiting for filesystem I/O.
    pub fn try_result(&mut self) -> Option<JobResult> {
        self.result.lock().unwrap_or_else(|p| p.into_inner()).take()
    }

    pub fn is_finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
            || self
                .result
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_some()
    }
}

impl Drop for JobHandle {
    fn drop(&mut self) {
        self.cancel();
        // Do not detach a writer on quit; the caller keeps rendering cancellation
        // progress until is_finished before dropping its active handle.
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run(
    request: &JobRequest,
    cancel: &AtomicBool,
    progress: &Mutex<JobProgress>,
    directory: Option<&fs_ops::FileIdentity>,
    validate: &dyn Fn(&Path, Option<&Path>) -> Result<ItemIdentities>,
) -> JobResult {
    let mut result = JobResult::default();
    for (index, source) in request.sources.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            result.cancelled = true;
            result
                .unprocessed
                .extend_from_slice(&request.sources[index..]);
            break;
        }
        {
            let mut snapshot = progress.lock().unwrap_or_else(|p| p.into_inner());
            snapshot.current_path = Some(source.clone());
        }
        let mut observe = |path: &Path, bytes: u64| -> Result<()> {
            {
                let mut snapshot = progress.lock().unwrap_or_else(|p| p.into_inner());
                if snapshot.current_path.as_deref() != Some(path) {
                    snapshot.current_path = Some(path.to_owned());
                }
                snapshot.copied_bytes = snapshot.copied_bytes.saturating_add(bytes);
            }
            if cancel.load(Ordering::Acquire) {
                return Err(Cancelled.into());
            }
            Ok(())
        };
        let operation = perform(request, source, &mut observe, directory, validate);
        match operation {
            Ok(true) => result.succeeded.push(source.clone()),
            Ok(false) => result.skipped.push(source.clone()),
            Err(err) if err.downcast_ref::<Cancelled>().is_some() => {
                result.cancelled = true;
                // A delete can be partial; preserve its root in failed with that
                // explicit warning. Other aborted current items remain unresolved.
                if request.kind == JobKind::Delete {
                    result.failed.push(JobFailure {
                        path: source.clone(),
                        error: "cancelled; this directory may be partially deleted".into(),
                    });
                } else {
                    result.unprocessed.push(source.clone());
                }
                result
                    .unprocessed
                    .extend_from_slice(&request.sources[index + 1..]);
                break;
            }
            Err(err) => result.failed.push(JobFailure {
                path: source.clone(),
                error: format!("{err:#}"),
            }),
        }
        progress.lock().unwrap_or_else(|p| p.into_inner()).completed = index + 1;
    }
    result
}

fn perform(
    request: &JobRequest,
    source: &Path,
    observe: &mut dyn FnMut(&Path, u64) -> Result<()>,
    directory: Option<&fs_ops::FileIdentity>,
    validate: &dyn Fn(&Path, Option<&Path>) -> Result<ItemIdentities>,
) -> Result<bool> {
    observe(source, 0)?;
    let target = request
        .destination
        .as_ref()
        .map(|destination| fs_ops::destination_for_paste(source, destination))
        .transpose()?;
    let identities = validate(source, target.as_deref())?;
    fs_ops::ensure_path_identity(source, &identities.source).map_err(|error| {
        anyhow::anyhow!("{error:#}. Refresh the directory before trying again.")
    })?;
    if let Some(parent) = request.destination.as_deref() {
        fs_ops::ensure_same_object(
            parent,
            directory.context("destination identity unavailable")?,
        )?;
    }
    match request.kind {
        JobKind::Copy {
            replace,
            skip_conflicts,
        } => {
            let target = target.context("missing transfer destination")?;
            if skip_conflicts && fs_ops::path_exists_no_follow(&target)? {
                return Ok(false);
            }
            let approved = identities.replacement.as_ref().filter(|_| replace);
            fs_ops::copy_checked(source, &target, &identities.source, approved, observe)?;
        }
        JobKind::Move { skip_conflicts } => {
            let target = target.context("missing transfer destination")?;
            if skip_conflicts && fs_ops::path_exists_no_follow(&target)? {
                return Ok(false);
            }
            fs_ops::rename_path(source, &target)?;
        }
        JobKind::Trash => {
            fs_ops::trash_path(source, &request.work_root)?;
        }
        JobKind::Delete => {
            fs_ops::permanent_delete_cancellable(source, &request.work_root, observe)?
        }
        JobKind::Restore => {
            trash::restore_entry(source, &request.work_root)?;
        }
    }
    Ok(true)
}
