use crate::{
    fs_core::{FileEntry, FileKind},
    fs_ops::{
        FileIdentity, capture_path_identity, destination_for_paste, ensure_path_identity,
        ensure_same_object, rename_path, validate_file_name,
    },
    input::Input,
    listing::{Listing, MarkMetadata, Selection, read_listing},
    preview::{Preview, PreviewKind, PreviewSignature, PreviewSource},
    viewport::{Anchor, Viewport},
};
use anyhow::{Context, Result};
use crossterm::{
    event::{self, Event, KeyCode, KeyEvent},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    collections::{BTreeSet, VecDeque},
    ffi::{CStr, CString, OsStr, OsString},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command as ProcessCommand,
    sync::Arc,
    time::{Duration, Instant},
};

mod transfer_check;

const PREVIEW_CACHE_LIMIT: usize = 32;
const PREVIEW_CACHE_BYTES_LIMIT: usize = 4 * 1024 * 1024;
const PREVIEW_CACHE_ENTRY_BYTES_LIMIT: usize = 512 * 1024;
const DIRECTORY_MEMORY_LIMIT: usize = 64;
const PREVIEW_SETTLE: Duration = Duration::from_millis(80);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Filter,
    Goto,
    Help,
    Preview,
    PreviewSearch,
    Rename,
    CopyTo,
    MoveTo,
    ConfirmTrash,
    ConfirmDelete,
    CheckingTransfer,
    Conflict,
    Message,
    Jobs,
    Trash,
    ConfirmRestore,
    Places,
    ExportJob,
    Log,
    LogSearch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Down,
    Up,
    HalfDown,
    HalfUp,
    First,
    Last,
    Parent,
    Open,
    OpenFilter,
    OpenGoto,
    OpenPreviewSearch,
    ToggleHidden,
    ToggleSelect,
    SelectAll,
    ClearSelection,
    Copy,
    Cut,
    Paste,
    CopyName,
    CopyRelativePath,
    CopyAbsolutePath,
    CopyTo,
    MoveTo,
    Rename,
    Trash,
    PermanentDelete,
    Refresh,
    OpenHelp,
    PreviewSearchNext,
    PreviewSearchPrev,
    CycleSort,
    ReverseSort,
    Cancel,
    Quit,
    ForceQuit,
    Input(char),
    CursorLeft,
    CursorRight,
    LineStart,
    LineEnd,
    DeleteForward,
    ClearBeforeCursor,
    Edit,
    Backspace,
    Submit,
    OpenActions,
    OpenJobs,
    CancelJob,
    OpenTrash,
    RestoreTrash,
    RefreshTrash,
    OpenPlaces,
    PinPlace,
    RemovePlace,
    ClearRecent,
    PreviousJob,
    NextJob,
    ToggleJobFilter,
    RetryJob,
    ExportJob,
    OpenLog,
    ToggleLogPause,
    ToggleStructured,
    ToggleInspector,
}

macro_rules! command_actions {
    ($($variant:ident => $id:literal),* $(,)?) => {
        impl Command {
            pub fn action_id(&self) -> &'static str { match self { $(Self::$variant => $id,)* Self::Input(_) => "input" } }
            pub fn from_action(id: &str) -> Option<Self> { match id { $($id => Some(Self::$variant),)* _ => None } }
        }
    }
}
command_actions! {
    Down=>"down", Up=>"up", HalfDown=>"half_down", HalfUp=>"half_up", First=>"first", Last=>"last",
    Parent=>"parent", Open=>"open", OpenFilter=>"open_filter", OpenGoto=>"open_goto", OpenPreviewSearch=>"open_preview_search",
    ToggleHidden=>"toggle_hidden", ToggleSelect=>"toggle_select", SelectAll=>"select_all", ClearSelection=>"clear_selection",
    Copy=>"copy", Cut=>"cut", Paste=>"paste", CopyName=>"copy_name", CopyRelativePath=>"copy_relative_path", CopyAbsolutePath=>"copy_absolute_path",
    CopyTo=>"copy_to", MoveTo=>"move_to", Rename=>"rename", Trash=>"trash", PermanentDelete=>"permanent_delete", Refresh=>"refresh",
    OpenHelp=>"open_help", PreviewSearchNext=>"preview_search_next", PreviewSearchPrev=>"preview_search_prev",
    CycleSort=>"cycle_sort", ReverseSort=>"reverse_sort", Cancel=>"cancel", Quit=>"quit", ForceQuit=>"force_quit",
    Edit=>"edit", Backspace=>"backspace", Submit=>"submit",
    CursorLeft=>"cursor_left", CursorRight=>"cursor_right", LineStart=>"line_start", LineEnd=>"line_end",
    DeleteForward=>"delete_forward", ClearBeforeCursor=>"clear_before_cursor", OpenActions=>"open_actions", OpenJobs=>"open_jobs",
    CancelJob=>"cancel_job", OpenTrash=>"open_trash", RestoreTrash=>"restore", RefreshTrash=>"refresh_trash",
    OpenPlaces=>"open_places", PinPlace=>"pin_place", RemovePlace=>"remove_place", ClearRecent=>"clear_recent",
    PreviousJob=>"previous_job", NextJob=>"next_job", ToggleJobFilter=>"toggle_job_filter", RetryJob=>"retry_job", ExportJob=>"export_job",
    OpenLog=>"open_log", ToggleLogPause=>"toggle_log_pause", ToggleStructured=>"toggle_structured", ToggleInspector=>"toggle_inspector",
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Kind,
    Size,
    Modified,
}

#[derive(Debug)]
pub struct App {
    keymap: std::sync::Arc<crate::keymap::Keymap>,
    key_state: crate::bindings::KeyState,
    pub(crate) page_layout: std::cell::RefCell<crate::ui::PageLayout>,
    help_offset: std::cell::Cell<usize>,
    overlay_max: std::cell::Cell<usize>,
    help_context: String,
    active_job: Option<crate::jobs::JobHandle>,
    job_progress: Option<crate::jobs::JobProgress>,
    last_job: Option<crate::jobs::JobResult>,
    job_cut_revision: Option<u64>,
    transfer_revision: u64,
    exit_after_job: bool,
    trash_entries: Vec<crate::trash::TrashEntry>,
    trash_cursor: usize,
    trash_error: Option<String>,
    restore_pending: Option<PathBuf>,
    actions: Option<crate::actions::ActionMenu<Command>>,
    cwd: PathBuf,
    work_root: PathBuf,
    entries: Listing,
    cursor: usize,
    file_page_rows: std::cell::Cell<usize>,
    file_first_row: std::cell::Cell<usize>,
    filter_origin: Option<OsString>,
    selected: Selection,
    transfer_buffer: Option<TransferBuffer>,
    preview: Arc<Preview>,
    inline_preview: bool,
    preview_anchor: Anchor,
    viewport: std::cell::Cell<Viewport>,
    preview_search_query: String,
    preview_search_matches: Vec<usize>,
    preview_search_index: Option<usize>,
    mode: Mode,
    should_quit: bool,
    terminal_output: TerminalOutput,
    show_hidden: bool,
    filter: String,
    input: Input,
    logs: Vec<String>,
    pending_g: bool,
    pending_y: bool,
    clipboard_text: Option<String>,
    last_clipboard_text: Option<String>,
    sort_key: SortKey,
    sort_reverse: bool,
    preview_cache: VecDeque<CachedPreview>,
    readers: Option<AsyncReads>,
    directory_memory: VecDeque<(PathBuf, OsString)>,
    navigation_error: Option<String>,
    places: crate::places::Places,
    places_cursor: usize,
    places_query: String,
    place_scope: (String, String),
    job_history: crate::job_history::JobHistory,
    history_index: usize,
    job_failures_only: bool,
    active_request: Option<Arc<crate::jobs::JobRequest>>,
    wake: crate::wakeup::Wake,
    active_started: Option<Instant>,
    structured_preview: bool,
    inspector_visible: bool,
    log_session: Option<crate::log_session::LogSession>,
    log_return_mode: Mode,
    log_view_lines: std::cell::Cell<usize>,
    place_navigation: bool,
    export_job_id: Option<u64>,
    pending_file_operation: Option<PendingFileOperation>,
    checks: transfer_check::Checks,
    pending_rename: Option<BufferedPath>,
    pending_direct_targets: Option<Vec<BufferedPath>>,
    pending_destructive_targets: Option<Vec<BufferedPath>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunOptions {
    pub print_cwd: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransferKind {
    Copy,
    Cut,
}

#[derive(Debug, Clone)]
struct TransferBuffer {
    kind: TransferKind,
    paths: Arc<Vec<BufferedPath>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileOperationSource {
    TransferBuffer,
    Direct,
}

#[derive(Debug, Clone)]
struct PendingFileOperation {
    kind: TransferKind,
    paths: Arc<Vec<BufferedPath>>,
    destination: PathBuf,
    directory: FileIdentity,
    source: FileOperationSource,
    allow_replace: bool,
    approved_conflicts: Vec<BufferedPath>,
}

#[derive(Debug, Clone)]
struct BufferedPath {
    path: PathBuf,
    identity: Option<FileIdentity>,
}

impl BufferedPath {
    fn new(path: PathBuf) -> Result<Self> {
        let identity = capture_path_identity(&path)?;
        Ok(Self {
            path,
            identity: Some(identity),
        })
    }

    fn observed(path: &Path, item: MarkMetadata) -> Self {
        // Non-Unix listings and synthetic fixtures have no device/inode.
        // Preserve the direct capture path there, failing closed if it fails.
        let identity = FileIdentity::from_mark(item).or_else(|| capture_path_identity(path).ok());
        Self {
            path: path.to_owned(),
            identity,
        }
    }

    fn find<'a>(ordered: &'a [Self], path: &Path) -> Option<&'a Self> {
        let i = ordered.partition_point(|item| item.path.as_path() < path);
        ordered.get(i).filter(|item| item.path == path)
    }

    fn ensure_current(&self) -> Result<()> {
        ensure_path_identity(
            &self.path,
            self.identity
                .as_ref()
                .context("source identity unavailable")?,
        )
    }
}

#[derive(Debug, Clone)]
struct CachedPreview {
    structured: bool,
    path: PathBuf,
    signature: PreviewSignature,
    preview: Arc<Preview>,
    estimated_bytes: usize,
}

struct InitialLocation {
    cwd: PathBuf,
    focus_name: Option<OsString>,
    open_preview: bool,
    show_hidden: bool,
}

enum DirectoryRead {
    Location {
        path: PathBuf,
        initial: bool,
        show_hidden: bool,
        goto_input: Option<String>,
    },
    Trash(PathBuf),
}

struct LoadedDirectory {
    location: InitialLocation,
    listing: Listing,
    skipped: usize,
}

enum DirectoryResult {
    Location(std::result::Result<LoadedDirectory, String>),
    Trash(std::result::Result<crate::trash::TrashScan, String>),
}

struct PreviewRead {
    structured: bool,
    path: PathBuf,
    signature: Option<PreviewSignature>,
    cached: Option<Arc<Preview>>,
    show_hidden: bool,
}

struct LoadedPreview {
    structured: bool,
    path: PathBuf,
    signature: Option<PreviewSignature>,
    preview: Arc<Preview>,
}

#[derive(Debug, Clone)]
struct PendingDirectory {
    generation: u64,
    path: PathBuf,
    initial: bool,
    navigation: bool,
    focus: Option<OsString>,
    goto_input: Option<String>,
    applied_filter: Option<String>,
}

#[derive(Debug)]
struct AsyncReads {
    directory: crate::reader::LatestReader<DirectoryRead, DirectoryResult>,
    preview: crate::reader::LatestReader<PreviewRead, LoadedPreview>,
    directory_generation: u64,
    preview_generation: u64,
    pending_directory: Option<PendingDirectory>,
    pending_preview: Option<(Instant, PathBuf)>,
    preview_loading: bool,
    last_read_started: Instant,
    trash_loading: bool,
    root_initialized: bool,
    trash_after_directory: bool,
}

impl AsyncReads {
    fn in_flight(&self) -> bool {
        self.pending_directory.is_some()
            || self.trash_loading
            || (self.preview_loading && self.pending_preview.is_none())
    }

    fn new() -> Result<Self> {
        Self::with_handlers(read_directory, read_preview)
    }

    fn with_handlers(
        directory: impl FnMut(DirectoryRead) -> DirectoryResult + Send + 'static,
        preview: impl FnMut(PreviewRead) -> LoadedPreview + Send + 'static,
    ) -> Result<Self> {
        Ok(Self {
            directory: crate::reader::LatestReader::new("tersh-directory-reader", directory)?,
            preview: crate::reader::LatestReader::new("tersh-preview-reader", preview)?,
            directory_generation: 0,
            preview_generation: 0,
            pending_directory: None,
            pending_preview: None,
            preview_loading: false,
            last_read_started: Instant::now(),
            trash_loading: false,
            root_initialized: false,
            trash_after_directory: false,
        })
    }
}

fn read_directory(request: DirectoryRead) -> DirectoryResult {
    match request {
        DirectoryRead::Trash(root) => DirectoryResult::Trash(
            crate::trash::scan_trash(&root).map_err(|error| format!("{error:#}")),
        ),
        DirectoryRead::Location {
            path,
            initial,
            show_hidden,
            goto_input,
        } => {
            let result = (|| -> Result<LoadedDirectory> {
                let location = if initial {
                    resolve_initial_location(&path)?
                } else {
                    let path = if let Some(input) = goto_input {
                        let expanded = expand_path(&input);
                        if expanded.is_absolute() {
                            expanded
                        } else {
                            path.join(expanded)
                        }
                    } else {
                        path
                    };
                    let cwd = path
                        .canonicalize()
                        .with_context(|| format!("failed to resolve {}", path.display()))?;
                    if !cwd.is_dir() {
                        anyhow::bail!("not a directory: {}", cwd.display());
                    }
                    InitialLocation {
                        cwd,
                        focus_name: None,
                        open_preview: false,
                        show_hidden,
                    }
                };
                let (listing, skipped) = read_listing(&location.cwd, location.show_hidden)?;
                Ok(LoadedDirectory {
                    location,
                    listing,
                    skipped,
                })
            })();
            DirectoryResult::Location(result.map_err(|error| format!("{error:#}")))
        }
    }
}

fn read_preview(request: PreviewRead) -> LoadedPreview {
    let source = PreviewSource::read(&request.path, request.structured, Some(request.show_hidden));
    let signature = source.as_ref().ok().and_then(PreviewSource::signature);
    let preview = if signature.is_some()
        && signature == request.signature
        && let Some(cached) = request.cached
    {
        cached
    } else {
        Arc::new(
            source
                .and_then(|source| source.render(&request.path))
                .unwrap_or_else(|error| {
                    Preview::message(
                        request.path.clone(),
                        PreviewKind::Error,
                        crate::fs_core::escape_display(&error.to_string()),
                    )
                }),
        )
    };
    LoadedPreview {
        structured: request.structured,
        path: request.path,
        signature,
        preview,
    }
}

fn resolve_initial_location(path: &Path) -> Result<InitialLocation> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("failed to resolve {}", path.display()))?;
    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        return Ok(InitialLocation {
            cwd: path
                .canonicalize()
                .with_context(|| format!("failed to resolve {}", path.display()))?,
            focus_name: None,
            open_preview: false,
            show_hidden: false,
        });
    }

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let focus_name = path
        .file_name()
        .map(OsStr::to_os_string)
        .ok_or_else(|| anyhow::anyhow!("path has no file name: {}", path.display()))?;
    let show_hidden = focus_name
        .to_string_lossy()
        .chars()
        .next()
        .map(|ch| ch == '.')
        .unwrap_or(false);

    Ok(InitialLocation {
        cwd: parent
            .canonicalize()
            .with_context(|| format!("failed to resolve {}", parent.display()))?,
        focus_name: Some(focus_name),
        open_preview: metadata.file_type().is_file(),
        show_hidden,
    })
}

/// Whether another already-buffered key may share this frame. The event
/// order is unchanged, and actions and confirmation screens form boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyFrame {
    Unchanged,
    Batch,
    Boundary,
}

impl App {
    /// Starts directory and preview readers without waiting for filesystem I/O.
    pub fn new_async(path: PathBuf) -> Result<Self> {
        Self::new_async_with_output(path, TerminalOutput::Stdout)
    }

    fn new_async_with_output(path: PathBuf, output: TerminalOutput) -> Result<Self> {
        Self::new_async_with_readers(path, output, AsyncReads::new()?)
    }

    fn new_async_with_readers(
        path: PathBuf,
        output: TerminalOutput,
        readers: AsyncReads,
    ) -> Result<Self> {
        let path = if path.is_absolute() {
            path
        } else {
            std::env::current_dir()?.join(path)
        };
        let initial = InitialLocation {
            cwd: path.clone(),
            focus_name: None,
            open_preview: false,
            show_hidden: false,
        };
        let mut app = Self::empty_with_location(initial, output);
        app.readers = Some(readers);
        app.request_directory(path, true, false, None, None);
        Ok(app)
    }

    pub fn directory_loading(&self) -> bool {
        self.readers
            .as_ref()
            .is_some_and(|readers| readers.pending_directory.is_some())
    }

    pub fn preview_loading(&self) -> bool {
        self.readers
            .as_ref()
            .is_some_and(|readers| readers.preview_loading)
    }

    pub fn trash_loading(&self) -> bool {
        self.readers
            .as_ref()
            .is_some_and(|readers| readers.trash_loading)
    }

    pub fn loading_message(&self) -> Option<&str> {
        if self.directory_loading() {
            Some("Loading directory; navigation remains available")
        } else if self.trash_loading() {
            Some("Loading recovery entries")
        } else if self.preview_loading() {
            Some("Loading or verifying preview")
        } else {
            None
        }
    }

    /// None allows a blocking event read: keyboard input and terminal resizes
    /// wake it directly. Only pending background work needs a timeout.
    fn next_wake(&self, now: Instant, updating: bool) -> Option<Duration> {
        let read = self.readers.as_ref().and_then(|r| {
            if r.in_flight() {
                // Short local work typically finishes on the first wait. Do not
                // spin at interactive rates while a mounted filesystem stalls.
                let elapsed = now.saturating_duration_since(r.last_read_started);
                Some(self.wake.completion_timeout(Duration::from_millis(
                    match elapsed.as_millis() {
                        0..=30 => 8,
                        31..=250 => 16,
                        251..=1000 => 32,
                        _ => 100,
                    },
                )))
            } else {
                r.pending_preview
                    .as_ref()
                    .map(|(at, _)| at.saturating_duration_since(now))
            }
        });
        [
            read,
            self.log_session.as_ref().and_then(|log| log.next_wake(now)),
            self.places.next_save(now),
            self.job_active().then_some(Duration::from_millis(100)),
            updating.then(|| self.wake.completion_timeout(Duration::from_millis(250))),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    pub fn navigation_error(&self) -> Option<&str> {
        self.navigation_error.as_deref()
    }

    /// Applies only current generations; worker results never mutate UI state.
    pub fn poll_readers(&mut self) -> bool {
        let log_changed = self.poll_log();
        let Some(readers) = self.readers.as_mut() else {
            return log_changed;
        };
        let directory = readers.directory.take_result();
        let preview = readers.preview.take_result();
        let mut changed = log_changed;
        if let Some((generation, result)) = directory
            && generation == self.readers.as_ref().unwrap().directory_generation
        {
            match result {
                DirectoryResult::Location(result) => {
                    let pending = self.readers.as_mut().unwrap().pending_directory.take();
                    if let Some(pending) =
                        pending.filter(|pending| pending.generation == generation)
                    {
                        match result {
                            Ok(loaded) => {
                                if !self.readers.as_ref().unwrap().root_initialized {
                                    self.work_root = loaded.location.cwd.clone();
                                    self.readers.as_mut().unwrap().root_initialized = true;
                                }
                                self.cwd = loaded.location.cwd;
                                self.show_hidden = loaded.location.show_hidden;
                                if pending.navigation {
                                    self.filter.clear();
                                    self.selected.clear();
                                    self.cursor = 0;
                                    self.file_first_row.set(0);
                                }
                                let filtered = pending.applied_filter.is_some();
                                if let Some(query) = pending.applied_filter {
                                    self.filter = query;
                                }
                                self.accept_listing(loaded.listing);
                                let focus = pending
                                    .focus
                                    .or(loaded.location.focus_name)
                                    .or_else(|| self.remembered_focus(&self.cwd));
                                if let Some(name) = focus {
                                    self.focus_raw_name(&name);
                                }
                                if pending.goto_input.is_some() {
                                    self.mode = Mode::Normal;
                                    self.input.clear();
                                }
                                if loaded.location.open_preview
                                    && !filtered
                                    && self.mode == Mode::Normal
                                    && self
                                        .focused()
                                        .is_some_and(|entry| entry.kind == FileKind::File)
                                {
                                    self.mode = Mode::Preview;
                                    self.update_preview();
                                }
                                if !self.log_active() {
                                    self.preview_anchor = Anchor::default();
                                }
                                self.navigation_error = None;
                                if pending.navigation || pending.initial {
                                    self.record_place();
                                }
                                self.place_navigation = false;
                                if loaded.skipped > 0 {
                                    self.log(format!(
                                        "skipped {} unreadable item(s)",
                                        loaded.skipped
                                    ));
                                }
                            }
                            Err(error) => {
                                let message = format!(
                                    "{} failed: {error}",
                                    if pending.goto_input.is_some() {
                                        "goto"
                                    } else {
                                        "directory load"
                                    }
                                );
                                self.navigation_error = Some(message.clone());
                                self.log(message);
                                if let Some(input) = pending.goto_input {
                                    if self.place_navigation {
                                        self.mode = Mode::Places;
                                        self.input.clear();
                                    } else {
                                        self.mode = Mode::Goto;
                                        if self.input.text() != input {
                                            self.input.set(input);
                                        }
                                    }
                                }
                                self.place_navigation = false;
                                if self.mode == Mode::Filter {
                                    // The active query was entered while rows were hidden.
                                    // Reapply it to this directory if navigation failed.
                                    self.refresh_visible_entries();
                                }
                                self.update_preview();
                            }
                        }
                        changed = true;
                        if self.readers.as_ref().unwrap().trash_after_directory {
                            self.readers.as_mut().unwrap().trash_after_directory = false;
                            if self.mode == Mode::Trash {
                                self.load_trash();
                            }
                        }
                    }
                }
                DirectoryResult::Trash(result) => {
                    self.readers.as_mut().unwrap().trash_loading = false;
                    self.apply_trash_result(result);
                    changed = true;
                }
            }
        }
        if let Some((generation, loaded)) = preview
            && !matches!(self.mode, Mode::Log | Mode::LogSearch)
            && generation == self.readers.as_ref().unwrap().preview_generation
            && self
                .focused()
                .is_some_and(|entry| entry.path == loaded.path)
        {
            self.readers.as_mut().unwrap().preview_loading = false;
            self.cache_loaded_preview(&loaded);
            self.preview = loaded.preview;
            // preview_top fits the anchor to the current viewport. Retain End
            // across a late response so a subsequent resize stays at the tail.
            self.reindex_search(true);
            changed = true;
        }
        let ready = self
            .readers
            .as_ref()
            .unwrap()
            .pending_preview
            .as_ref()
            .is_some_and(|(deadline, _)| Instant::now() >= *deadline);
        if ready {
            let readers = self.readers.as_mut().unwrap();
            let (_, path) = readers.pending_preview.take().unwrap();
            let cached = self
                .preview_cache
                .iter()
                .find(|cached| cached.path == path && cached.structured == self.structured_preview);
            readers.last_read_started = Instant::now();
            readers.preview.submit(
                readers.preview_generation,
                PreviewRead {
                    structured: self.structured_preview,
                    path,
                    signature: cached.map(|cached| cached.signature.clone()),
                    cached: cached.map(|cached| Arc::clone(&cached.preview)),
                    show_hidden: self.show_hidden,
                },
            );
        }
        changed
    }

    fn cache_loaded_preview(&mut self, loaded: &LoadedPreview) {
        self.preview_cache
            .retain(|cached| cached.path != loaded.path);
        if let Some(signature) = &loaded.signature
            && !matches!(
                loaded.preview.kind,
                PreviewKind::Error | PreviewKind::Directory
            )
        {
            let estimated_bytes = preview_cache_bytes(&loaded.preview);
            if estimated_bytes <= PREVIEW_CACHE_ENTRY_BYTES_LIMIT {
                self.preview_cache.push_back(CachedPreview {
                    structured: loaded.structured,
                    path: loaded.path.clone(),
                    signature: signature.clone(),
                    preview: loaded.preview.clone(),
                    estimated_bytes,
                });
                self.trim_preview_cache();
            }
        }
    }

    fn remember_cursor(&mut self) {
        if let Some(name) = self.focused().map(|entry| entry.raw_name.clone()) {
            self.directory_memory.retain(|(path, _)| path != &self.cwd);
            self.directory_memory.push_back((self.cwd.clone(), name));
            while self.directory_memory.len() > DIRECTORY_MEMORY_LIMIT {
                self.directory_memory.pop_front();
            }
        }
    }

    fn remembered_focus(&self, directory: &Path) -> Option<OsString> {
        self.directory_memory
            .iter()
            .rev()
            .find(|(path, _)| path == directory)
            .map(|(_, name)| name.clone())
    }

    fn request_directory(
        &mut self,
        path: PathBuf,
        initial: bool,
        navigation: bool,
        focus: Option<OsString>,
        goto_input: Option<String>,
    ) {
        if navigation {
            self.remember_cursor();
        }
        self.invalidate_file_actions();
        let readers = self.readers.as_mut().expect("asynchronous readers");
        readers.directory_generation = readers.directory_generation.wrapping_add(1);
        readers.preview_generation = readers.preview_generation.wrapping_add(1);
        readers.preview.clear_pending();
        readers.pending_preview = None;
        readers.preview_loading = false;
        readers.trash_loading = false;
        // A completed job can resubmit the in-flight read. Carry the new
        // filter only for that same destination, never back to the old rows.
        let applied_filter = readers
            .pending_directory
            .as_mut()
            .filter(|old| {
                old.path == path && old.goto_input == goto_input && old.navigation == navigation
            })
            .and_then(|old| old.applied_filter.take());
        readers.pending_directory = Some(PendingDirectory {
            applied_filter,
            generation: readers.directory_generation,
            path: path.clone(),
            initial,
            navigation,
            focus,
            goto_input: goto_input.clone(),
        });
        readers.last_read_started = Instant::now();
        readers.directory.submit(
            readers.directory_generation,
            DirectoryRead::Location {
                path,
                initial,
                show_hidden: self.show_hidden,
                goto_input,
            },
        );
        if !self.log_active() {
            self.invalidate_matches();
            self.preview = Arc::new(Preview::message(
                self.cwd.clone(),
                PreviewKind::Empty,
                "Loading directory",
            ));
        }
        self.navigation_error = None;
    }

    fn apply_trash_result(&mut self, result: std::result::Result<crate::trash::TrashScan, String>) {
        match result {
            Ok(scan) => {
                self.trash_entries = scan.entries;
                self.trash_error = (scan.warning_count > 0).then(|| {
                    format!(
                        "{} invalid receipts skipped: {}",
                        scan.warning_count,
                        scan.warnings
                            .first()
                            .map(String::as_str)
                            .unwrap_or("inspect metadata")
                    )
                });
            }
            Err(error) => {
                self.trash_entries.clear();
                self.trash_error = Some(error);
            }
        }
        self.trash_cursor = self
            .trash_cursor
            .min(self.trash_entries.len().saturating_sub(1));
    }

    pub fn places_entries(&self) -> Vec<crate::places::Place> {
        let query = self.places_query.to_lowercase();
        self.places
            .recent(&self.place_scope.0, &self.place_scope.1)
            .into_iter()
            .filter(|place| place.path.to_string_lossy().to_lowercase().contains(&query))
            .cloned()
            .collect()
    }
    pub fn places_cursor(&self) -> usize {
        self.places_cursor
    }
    pub fn places_query(&self) -> &str {
        &self.places_query
    }
    pub fn place_host(&self) -> &str {
        &self.place_scope.0
    }

    pub fn places_enabled(&self) -> bool {
        self.places.is_enabled()
    }
    pub fn set_places(&mut self, places: crate::places::Places) {
        self.save_recent_places();
        self.places = places;
    }
    pub fn set_place_scope(&mut self, host: String, identity: String) {
        self.place_scope = (host, identity);
    }
    pub fn job_history(&self) -> &crate::job_history::JobHistory {
        &self.job_history
    }
    pub fn history_index(&self) -> usize {
        self.history_index
    }
    pub fn selected_job(&self) -> Option<&crate::job_history::HistoryEntry> {
        self.job_history.entries().get(self.history_index)
    }
    pub fn job_failures_only(&self) -> bool {
        self.job_failures_only
    }
    pub fn log_snapshot(&self) -> Option<&crate::log_reader::LogSnapshot> {
        self.log_session
            .as_ref()
            .and_then(|session| session.snapshot())
    }
    fn log_active(&self) -> bool {
        self.log_session
            .as_ref()
            .is_some_and(|session| session.active())
    }

    pub fn log_paused(&self) -> bool {
        self.log_session
            .as_ref()
            .is_some_and(|session| session.paused())
    }
    /// Keep the focused row in view without moving the list while it is already visible.
    pub(crate) fn file_view_start(&self, rows: usize) -> usize {
        let rows = rows.max(1);
        self.file_page_rows.set(rows);
        let first = self
            .file_first_row
            .get()
            .clamp(self.cursor.saturating_sub(rows - 1), self.cursor)
            .min(self.entries.len().saturating_sub(rows));
        self.file_first_row.set(first);
        first
    }

    fn page_files(&mut self, down: bool) {
        let rows = self.file_page_rows.get() as isize;
        let delta = if down { rows } else { -rows };
        self.file_first_row
            .set(self.file_first_row.get().saturating_add_signed(delta));
        self.move_cursor(delta);
    }

    pub fn set_log_view_lines(&self, lines: usize) {
        self.log_view_lines.set(lines.max(1));
    }

    pub fn structured_preview(&self) -> bool {
        self.structured_preview
    }
    pub fn inspector_visible(&self) -> bool {
        self.inspector_visible
    }
    pub fn chord_hint(&self) -> Option<String> {
        self.key_state.hint(self.keymap(), self.key_context())
    }
    pub fn job_elapsed(&self) -> Option<Duration> {
        self.active_started.map(|at| at.elapsed())
    }

    fn place_error(&mut self, message: String) {
        if self.mode == Mode::Places {
            self.navigation_error = Some(message.clone());
        }
        self.log(message);
    }

    fn save_recent_places(&mut self) {
        if let Err(error) = self.places.flush() {
            self.place_error(format!("Place not saved: {error:#}"));
        }
    }

    fn record_place(&mut self) {
        // A directory can arrive after the user has opened Places and moved
        // the cursor. Keep Enter attached to that path across a reorder or a
        // failed commit, even though it may now occupy a different row.
        let active = self.mode == Mode::Places;
        let focus = if active {
            self.places_entries()
                .get(self.places_cursor)
                .map(|p| p.path.clone())
        } else {
            None
        };
        if let Err(error) = self
            .places
            .visit(&self.place_scope.0, &self.place_scope.1, &self.cwd)
        {
            self.place_error(format!("Place not saved: {error:#}"));
        }
        if active {
            self.save_recent_places();
            if let Some(path) = focus {
                self.places_cursor = self
                    .places_entries()
                    .iter()
                    .position(|p| p.path == path)
                    .unwrap_or(0);
            }
        }
    }

    fn pin_place(&mut self) {
        let path = if self.mode == Mode::Places {
            self.places_entries()
                .get(self.places_cursor)
                .map(|place| place.path.clone())
        } else {
            Some(self.cwd.clone())
        };
        if let Some(path) = path {
            match self
                .places
                .toggle_pin(&self.place_scope.0, &self.place_scope.1, &path)
            {
                Ok(()) => self.log(if self.places.is_enabled() {
                    "place pin updated"
                } else {
                    "saved places are disabled"
                }),
                Err(error) => self.place_error(format!("pin failed: {error:#}")),
            }
            if self.mode == Mode::Places {
                self.places_cursor = self
                    .places_entries()
                    .iter()
                    .position(|place| place.path == path)
                    .unwrap_or(0);
            }
        }
        self.places_cursor = self
            .places_cursor
            .min(self.places_entries().len().saturating_sub(1));
    }

    fn remove_place(&mut self) {
        if let Some(place) = self.places_entries().get(self.places_cursor) {
            if let Err(error) =
                self.places
                    .remove(&self.place_scope.0, &self.place_scope.1, &place.path)
            {
                self.place_error(format!("remove place failed: {error:#}"));
            } else {
                self.log("saved location removed; files unchanged");
            }
        }
        self.places_cursor = self
            .places_cursor
            .min(self.places_entries().len().saturating_sub(1));
    }

    fn clear_recent_places(&mut self) {
        if let Err(error) = self
            .places
            .clear_recent(&self.place_scope.0, &self.place_scope.1)
        {
            self.place_error(format!("clear recent failed: {error:#}"));
        } else {
            self.log("recent locations cleared; pinned locations retained");
        }
        self.places_cursor = self
            .places_cursor
            .min(self.places_entries().len().saturating_sub(1));
    }

    fn open_place(&mut self) {
        let Some(place) = self.places_entries().get(self.places_cursor).cloned() else {
            return;
        };
        self.place_navigation = true;
        self.input.set(place.path.to_string_lossy().into_owned());
        self.mode = Mode::Goto;
        self.submit_goto();
        if self.readers.is_none() && self.navigation_error.is_some() {
            self.mode = Mode::Places;
        }
    }

    fn open_log(&mut self) {
        self.open_log_with(crate::log_session::LogSession::new);
    }

    fn open_log_with(
        &mut self,
        create: impl FnOnce(PathBuf) -> std::io::Result<crate::log_session::LogSession>,
    ) {
        if self.log_active() {
            return;
        }
        let Some(path) = self
            .focused()
            .filter(|entry| entry.kind == FileKind::File)
            .map(|entry| entry.path.clone())
        else {
            self.log("select a regular file to follow a log");
            return;
        };
        let opened = if let Some(session) = &mut self.log_session {
            session.reopen(path.clone());
            Ok(())
        } else {
            create(path.clone()).map(|mut session| {
                session.set_wake(self.wake.clone());
                self.log_session = Some(session);
            })
        };
        match opened {
            Ok(()) => {
                self.log_return_mode = if matches!(self.mode, Mode::Preview | Mode::PreviewSearch) {
                    Mode::Preview
                } else {
                    Mode::Normal
                };
                if let Some(readers) = &mut self.readers {
                    readers.preview_generation = readers.preview_generation.wrapping_add(1);
                    readers.preview.clear_pending();
                    readers.pending_preview = None;
                    readers.preview_loading = false;
                }
                self.mode = Mode::Log;
                self.preview = Arc::new(Preview::message(
                    path,
                    PreviewKind::Text,
                    "Loading bounded log tail",
                ));
                self.clear_preview_search();
                self.preview_anchor = Anchor::default();
            }
            Err(error) => self.log(format!("cannot start log reader: {error}")),
        }
    }

    fn close_log(&mut self) {
        if let Some(session) = &mut self.log_session {
            session.deactivate();
        }
        self.mode = self.log_return_mode;
        self.clear_preview_search();
        self.preview_anchor = Anchor::default();
        self.update_preview();
    }

    fn pause_log(&mut self) {
        self.preview_anchor = Anchor::line(self.preview_offset());
        if let Some(session) = &mut self.log_session {
            session.set_paused(true);
        }
    }

    fn toggle_log_pause(&mut self) {
        if !self.log_active() {
            return;
        }
        self.preview_anchor = Anchor::line(self.preview_offset());
        if let Some(session) = &mut self.log_session {
            let paused = !session.paused();
            session.set_paused(paused);
            if !paused {
                self.scroll_preview_to_bottom();
            }
        }
    }

    fn poll_log(&mut self) -> bool {
        let Some(session) = &mut self.log_session else {
            return false;
        };
        let first = session.snapshot().is_none();
        let changed = session.poll();
        if changed && let Some(snapshot) = session.snapshot() {
            let preview = Arc::make_mut(&mut self.preview);
            debug_assert_eq!(preview.path, session.path());
            preview.lines.clone_from(&snapshot.lines);
            preview.truncated = snapshot.truncated;
            if first || !session.paused() {
                self.preview_anchor = Anchor::line(usize::MAX);
            }
            let seek = first && session.paused();
            self.reindex_search(seek);
        }
        changed
    }

    fn retry_job(&mut self) {
        if self.active_job.is_some() {
            self.log("wait for or cancel the active task before retrying");
            return;
        }
        let Some(entry) = self.selected_job() else {
            self.log("no completed task selected");
            return;
        };
        let request = match entry.retry_request() {
            Ok(request) => request,
            Err(error) => {
                self.log(format!("retry unavailable: {error:#}"));
                return;
            }
        };
        if request.work_root != self.work_root {
            self.log("retry work root differs from this workbench; reopen the original location");
            return;
        }
        let sources = match request
            .sources
            .iter()
            .map(|path| BufferedPath::new(path.clone()))
            .collect::<Result<Vec<_>>>()
        {
            Ok(sources) => sources,
            Err(error) => {
                self.log(format!("retry source unavailable: {error:#}"));
                return;
            }
        };
        match request.kind {
            crate::jobs::JobKind::Copy { .. } | crate::jobs::JobKind::Move { .. } => {
                let Some(destination) = request.destination else {
                    self.log("retry destination unavailable");
                    return;
                };
                let kind = if matches!(request.kind, crate::jobs::JobKind::Copy { .. }) {
                    TransferKind::Copy
                } else {
                    TransferKind::Cut
                };
                self.start_file_operation(
                    kind,
                    Arc::new(sources),
                    destination,
                    FileOperationSource::Direct,
                );
            }
            crate::jobs::JobKind::Delete | crate::jobs::JobKind::Trash => {
                self.pending_destructive_targets = Some(sources);
                self.mode = if request.kind == crate::jobs::JobKind::Delete {
                    Mode::ConfirmDelete
                } else {
                    Mode::ConfirmTrash
                };
                self.input.clear();
            }
            crate::jobs::JobKind::Restore => {
                // Every receipt remains checked by the existing Restore job engine.
                self.start_checked_job(request, sources, Vec::new(), None);
            }
        }
    }

    fn submit_export_job(&mut self) {
        let Some(id) = self.export_job_id else {
            return;
        };
        let path = expand_path(self.input.text());
        let path = if path.is_absolute() {
            path
        } else {
            self.cwd.join(path)
        };
        let Some(entry) = self.job_history.get(id) else {
            self.navigation_error = Some("selected task is no longer retained".into());
            return;
        };
        match entry.export(&path) {
            Ok(()) => {
                self.mode = Mode::Jobs;
                self.input.clear();
                self.export_job_id = None;
                self.navigation_error = None;
                self.log(format!(
                    "task summary exported: {}",
                    crate::fs_core::display_path(&path)
                ));
            }
            Err(error) => {
                let message = format!("export failed: {error:#}");
                self.navigation_error = Some(message.clone());
                self.log(message);
            }
        }
    }

    pub fn new(path: PathBuf) -> Result<Self> {
        Self::new_with_output(path, TerminalOutput::Stdout)
    }

    fn new_with_output(path: PathBuf, terminal_output: TerminalOutput) -> Result<Self> {
        let initial = resolve_initial_location(&path)?;
        let focus = initial.focus_name.clone();
        let open_preview = initial.open_preview;
        let mut app = Self::empty_with_location(initial, terminal_output);
        app.reload();
        if let Some(name) = focus {
            app.focus_raw_name(&name);
            if open_preview
                && app
                    .focused()
                    .is_some_and(|entry| entry.kind == FileKind::File)
            {
                app.mode = Mode::Preview;
            }
        }
        app.record_place();
        Ok(app)
    }

    fn empty_with_location(initial: InitialLocation, terminal_output: TerminalOutput) -> Self {
        Self {
            keymap: std::sync::Arc::new(crate::keymap::Keymap::default()),
            key_state: crate::bindings::KeyState::default(),
            page_layout: Default::default(),
            help_offset: std::cell::Cell::new(0),
            overlay_max: std::cell::Cell::new(usize::MAX),
            help_context: "files".into(),
            active_job: None,
            job_progress: None,
            last_job: None,
            job_cut_revision: None,
            transfer_revision: 0,
            exit_after_job: false,
            trash_entries: Vec::new(),
            trash_cursor: 0,
            trash_error: None,
            restore_pending: None,
            actions: None,
            work_root: initial.cwd.clone(),
            cwd: initial.cwd,
            entries: Listing::default(),
            cursor: 0,
            file_page_rows: std::cell::Cell::new(10),
            file_first_row: std::cell::Cell::new(0),
            filter_origin: None,
            selected: Selection::default(),
            transfer_buffer: None,
            preview: Arc::new(Preview::message(
                PathBuf::new(),
                PreviewKind::Empty,
                "No file selected",
            )),
            inline_preview: true,
            preview_anchor: Anchor::default(),
            viewport: std::cell::Cell::default(),
            preview_search_query: String::new(),
            preview_search_matches: Vec::new(),
            preview_search_index: None,
            mode: Mode::Normal,
            should_quit: false,
            terminal_output,
            show_hidden: initial.show_hidden,
            filter: String::new(),
            input: Input::default(),
            logs: Vec::new(),
            pending_g: false,
            pending_y: false,
            clipboard_text: None,
            last_clipboard_text: None,
            sort_key: SortKey::Kind,
            sort_reverse: false,
            preview_cache: VecDeque::new(),
            readers: None,
            directory_memory: VecDeque::new(),
            navigation_error: None,
            places: crate::places::Places::memory(),
            places_cursor: 0,
            places_query: String::new(),
            place_scope: ("local".into(), "local".into()),
            job_history: crate::job_history::JobHistory::default(),
            history_index: 0,
            job_failures_only: false,
            active_request: None,
            wake: Default::default(),
            active_started: None,
            structured_preview: false,
            inspector_visible: true,
            log_session: None,
            log_return_mode: Mode::Normal,
            log_view_lines: std::cell::Cell::new(20),
            place_navigation: false,
            export_job_id: None,
            pending_file_operation: None,
            checks: Default::default(),
            pending_rename: None,
            pending_direct_targets: None,
            pending_destructive_targets: None,
        }
    }

    pub fn for_test() -> Self {
        let cwd = PathBuf::from("/tmp/tersh-test");
        let entries = vec![
            FileEntry {
                path: PathBuf::from("/tmp/tersh-test/src"),
                raw_name: "src".into(),
                name: "src".to_string(),
                kind: FileKind::Directory,
                size: 0,
                readonly: false,
                modified: None,
                symlink_target: None,
                name_lower: "src".to_string(),
            },
            FileEntry {
                path: PathBuf::from("/tmp/tersh-test/README.md"),
                raw_name: "README.md".into(),
                name: "README.md".to_string(),
                name_lower: "readme.md".to_string(),
                kind: FileKind::File,
                size: 128,
                readonly: false,
                modified: None,
                symlink_target: None,
            },
        ];
        Self {
            work_root: cwd.clone(),
            keymap: std::sync::Arc::new(crate::keymap::Keymap::default()),
            key_state: crate::bindings::KeyState::default(),
            page_layout: Default::default(),
            help_offset: std::cell::Cell::new(0),
            overlay_max: std::cell::Cell::new(usize::MAX),
            help_context: "files".into(),
            active_job: None,
            job_progress: None,
            last_job: None,
            job_cut_revision: None,
            transfer_revision: 0,
            exit_after_job: false,
            trash_entries: Vec::new(),
            trash_cursor: 0,
            trash_error: None,
            restore_pending: None,
            actions: None,
            cwd,
            entries: Listing::new(entries),
            cursor: 0,
            file_page_rows: std::cell::Cell::new(10),
            file_first_row: std::cell::Cell::new(0),
            filter_origin: None,
            selected: Selection::default(),
            transfer_buffer: None,
            preview: Arc::new(Preview {
                path: PathBuf::from("/tmp/tersh-test/README.md"),
                kind: PreviewKind::Text,
                lines: vec!["   1  # tersh".to_string(), "   2  preview".to_string()],
                truncated: false,
            }),
            inline_preview: true,
            preview_anchor: Anchor::default(),
            viewport: std::cell::Cell::default(),
            preview_search_query: String::new(),
            preview_search_matches: Vec::new(),
            preview_search_index: None,
            mode: Mode::Normal,
            should_quit: false,
            terminal_output: TerminalOutput::Stdout,
            show_hidden: false,
            filter: String::new(),
            input: Input::default(),
            logs: vec!["ready".to_string()],
            pending_g: false,
            pending_y: false,
            clipboard_text: None,
            last_clipboard_text: None,
            sort_key: SortKey::Kind,
            sort_reverse: false,
            preview_cache: VecDeque::new(),
            readers: None,
            directory_memory: VecDeque::new(),
            navigation_error: None,
            places: crate::places::Places::memory(),
            places_cursor: 0,
            places_query: String::new(),
            place_scope: ("local".into(), "local".into()),
            job_history: crate::job_history::JobHistory::default(),
            history_index: 0,
            job_failures_only: false,
            active_request: None,
            wake: Default::default(),
            active_started: None,
            structured_preview: false,
            inspector_visible: true,
            log_session: None,
            log_return_mode: Mode::Normal,
            log_view_lines: std::cell::Cell::new(20),
            place_navigation: false,
            export_job_id: None,
            pending_file_operation: None,
            checks: Default::default(),
            pending_rename: None,
            pending_direct_targets: None,
            pending_destructive_targets: None,
        }
    }

    pub fn apply(&mut self, command: Command) {
        if self.mode == Mode::CheckingTransfer {
            self.handle_command(command);
            return;
        }
        if self.directory_loading() && matches!(command, Command::Trash | Command::PermanentDelete)
        {
            return;
        }

        match command {
            Command::Cancel => self.cancel(),
            Command::Quit => {
                if self.mode == Mode::Normal {
                    self.request_quit();
                } else {
                    self.cancel();
                }
            }
            Command::ForceQuit => self.request_quit(),
            Command::OpenFilter => {
                self.filter_origin = self.focused().map(|entry| entry.raw_name.clone());
                self.input.set(self.filter().to_owned());
                self.mode = Mode::Filter;
            }
            Command::OpenGoto => {
                self.cancel_pending_goto();
                self.place_navigation = false;
                self.mode = Mode::Goto;
                self.input.clear();
            }
            Command::OpenHelp => {
                self.help_context = self.key_context().into();
                self.help_offset.set(0);
                self.mode = Mode::Help;
            }
            Command::Trash => {
                self.begin_destructive_confirmation(Mode::ConfirmTrash);
            }
            Command::PermanentDelete => {
                self.begin_destructive_confirmation(Mode::ConfirmDelete);
            }
            _ => {}
        }
    }

    pub fn handle_command(&mut self, command: Command) {
        if self.mode == Mode::CheckingTransfer {
            if matches!(
                command,
                Command::Cancel | Command::CancelJob | Command::Quit | Command::ForceQuit
            ) {
                self.checks.cancel();
                self.reset_check_input();
                self.mode = Mode::Normal;
                self.input.clear();
                self.log("Check cancelled. No files changed.");
                if matches!(command, Command::ForceQuit) {
                    self.request_quit();
                }
            }
            return;
        }
        if self.log_active()
            && matches!(
                command,
                Command::OpenPlaces
                    | Command::OpenJobs
                    | Command::OpenTrash
                    | Command::OpenGoto
                    | Command::OpenHelp
                    | Command::Parent
                    | Command::Refresh
                    | Command::Edit
                    | Command::ToggleStructured
            )
        {
            self.close_log();
        }
        if self.directory_loading() {
            let initial = self
                .readers
                .as_ref()
                .and_then(|readers| readers.pending_directory.as_ref())
                .is_some_and(|pending| pending.initial);
            if matches!(
                command,
                Command::Open
                    | Command::Paste
                    | Command::CopyTo
                    | Command::MoveTo
                    | Command::Rename
                    | Command::Trash
                    | Command::PermanentDelete
                    | Command::Edit
                    | Command::RestoreTrash
                    | Command::Copy
                    | Command::Cut
                    | Command::ToggleSelect
                    | Command::SelectAll
            ) || (initial && command == Command::Submit && self.mode != Mode::Filter)
                || (initial
                    && matches!(
                        command,
                        Command::Parent
                            | Command::PinPlace
                            | Command::OpenTrash
                            | Command::RefreshTrash
                    ))
            {
                self.log(
                    "directory loading; wait for current rows before selecting or changing files",
                );
                return;
            }
        }

        if self.mode == Mode::Places {
            let count = self.places_entries().len();
            match command {
                Command::Down | Command::HalfDown => {
                    self.places_cursor = (self.places_cursor + 1).min(count.saturating_sub(1));
                    return;
                }
                Command::Up | Command::HalfUp => {
                    self.places_cursor = self.places_cursor.saturating_sub(1);
                    return;
                }
                Command::First => {
                    self.places_cursor = 0;
                    return;
                }
                Command::Last => {
                    self.places_cursor = count.saturating_sub(1);
                    return;
                }
                Command::Backspace => {
                    self.places_query.pop();
                    self.places_cursor = 0;
                    return;
                }
                _ => {}
            }
        }
        if matches!(self.mode, Mode::Log | Mode::LogSearch)
            && matches!(
                command,
                Command::Down
                    | Command::Up
                    | Command::HalfDown
                    | Command::HalfUp
                    | Command::First
                    | Command::Last
                    | Command::PreviewSearchNext
                    | Command::PreviewSearchPrev
                    | Command::OpenPreviewSearch
            )
        {
            self.pause_log();
        }
        if self.active_job.is_some()
            && matches!(
                command,
                Command::Paste
                    | Command::CopyTo
                    | Command::MoveTo
                    | Command::Rename
                    | Command::Trash
                    | Command::PermanentDelete
                    | Command::Edit
                    | Command::RestoreTrash
            )
        {
            self.log("file job active; inspect jobs or cancel before another write");
            return;
        }
        if matches!(self.mode, Mode::Help | Mode::Jobs) {
            match command {
                Command::Down | Command::HalfDown => {
                    self.help_offset.set(
                        self.help_offset()
                            .saturating_add(1)
                            .min(self.overlay_max.get()),
                    );
                    return;
                }
                Command::Up | Command::HalfUp => {
                    self.help_offset.set(self.help_offset().saturating_sub(1));
                    return;
                }
                Command::First => {
                    self.help_offset.set(0);
                    return;
                }
                Command::Last => {
                    self.help_offset.set(self.overlay_max.get());
                    return;
                }
                _ => {}
            }
        }
        if self.mode == Mode::Trash {
            match command {
                Command::Down => {
                    self.trash_cursor = self
                        .trash_cursor
                        .saturating_add(1)
                        .min(self.trash_entries.len().saturating_sub(1));
                    return;
                }
                Command::Up => {
                    self.trash_cursor = self.trash_cursor.saturating_sub(1);
                    return;
                }
                Command::First => {
                    self.trash_cursor = 0;
                    return;
                }
                Command::Last => {
                    self.trash_cursor = self.trash_entries.len().saturating_sub(1);
                    return;
                }
                _ => {}
            }
        }
        match command {
            Command::OpenPlaces => {
                self.places_cursor = 0;
                self.places_query.clear();
                self.mode = Mode::Places;
                self.save_recent_places();
            }
            Command::PinPlace => self.pin_place(),
            Command::RemovePlace => self.remove_place(),
            Command::ClearRecent => self.clear_recent_places(),
            Command::PreviousJob => {
                self.history_index = self.history_index.saturating_sub(1);
                self.help_offset.set(0);
            }
            Command::NextJob => {
                self.history_index = (self.history_index + 1)
                    .min(self.job_history.entries().len().saturating_sub(1));
                self.help_offset.set(0);
            }
            Command::ToggleJobFilter => {
                self.job_failures_only = !self.job_failures_only;
                self.help_offset.set(0);
            }
            Command::RetryJob => self.retry_job(),
            Command::ExportJob => {
                if let Some(entry) = self.selected_job() {
                    self.export_job_id = Some(entry.id);
                    self.mode = Mode::ExportJob;
                    self.input.clear();
                    self.navigation_error = None;
                } else {
                    self.log("no completed task to export");
                }
            }
            Command::OpenLog => self.open_log(),
            Command::ToggleLogPause => self.toggle_log_pause(),
            Command::ToggleStructured => {
                if self
                    .focused()
                    .is_some_and(|entry| entry.kind == FileKind::File)
                {
                    self.structured_preview = !self.structured_preview;
                    self.preview_anchor = Anchor::default();
                    self.update_preview();
                } else {
                    self.log("select a regular file for structured preview");
                }
            }
            Command::ToggleInspector => self.inspector_visible = !self.inspector_visible,
            Command::OpenActions => self.open_actions(),
            Command::OpenJobs => {
                self.help_offset.set(0);
                self.mode = Mode::Jobs;
            }
            Command::CancelJob => {
                if let Some(job) = &self.active_job {
                    job.cancel();
                    self.log("cancellation requested; completed items are retained");
                }
            }
            Command::OpenTrash => {
                self.mode = Mode::Trash;
                self.load_trash();
            }
            Command::RefreshTrash => self.load_trash(),
            Command::RestoreTrash => {
                if let Some(entry) = self.trash_entries.get(self.trash_cursor) {
                    self.restore_pending = Some(entry.receipt_path.clone());
                    self.mode = Mode::ConfirmRestore;
                    self.input.clear();
                }
            }
            Command::Down => {
                if self.mode == Mode::Preview || self.mode == Mode::Log {
                    self.scroll_preview(1);
                } else {
                    self.move_cursor(1);
                }
            }
            Command::Up => {
                if self.mode == Mode::Preview || self.mode == Mode::Log {
                    self.scroll_preview(-1);
                } else {
                    self.move_cursor(-1);
                }
            }
            Command::HalfDown => {
                if self.mode == Mode::Preview || self.mode == Mode::Log {
                    self.scroll_preview(self.preview_page_size());
                } else {
                    self.page_files(true);
                }
            }
            Command::HalfUp => {
                if self.mode == Mode::Preview || self.mode == Mode::Log {
                    self.scroll_preview(-self.preview_page_size());
                } else {
                    self.page_files(false);
                }
            }
            Command::First => {
                if self.mode == Mode::Preview || self.mode == Mode::Log {
                    self.scroll_preview_to_top();
                } else if self.cursor != 0 {
                    self.cursor = 0;
                    self.update_preview();
                }
            }
            Command::Last => {
                if self.mode == Mode::Preview || self.mode == Mode::Log {
                    self.scroll_preview_to_bottom();
                } else if self.cursor != self.entries.len().saturating_sub(1) {
                    self.cursor = self.entries.len().saturating_sub(1);
                    self.update_preview();
                }
            }
            Command::Parent => self.go_parent(),
            Command::Open => self.open_focused(),
            Command::OpenFilter => self.apply(command),
            Command::OpenGoto => self.apply(command),
            Command::OpenPreviewSearch => self.enter_preview_search(),
            Command::ToggleHidden => {
                self.show_hidden = !self.show_hidden;
                self.reload();
            }
            Command::ToggleSelect => self.toggle_selected(),
            Command::SelectAll => {
                self.selected.select_all(&self.entries);
                self.log(format!("selected {}", self.selected.len()));
            }
            Command::ClearSelection => {
                self.selected.clear();
                self.log("selection cleared");
            }
            Command::Copy => self.copy_selection(),
            Command::Cut => self.cut_selection(),
            Command::Paste => self.paste_buffer(),
            Command::CopyName => self.copy_focused_name(),
            Command::CopyRelativePath => self.copy_focused_relative_path(),
            Command::CopyAbsolutePath => self.copy_focused_absolute_path(),
            Command::CopyTo | Command::MoveTo => {
                let copy = command == Command::CopyTo;
                let targets = self.capture_operation_targets();
                if targets.is_empty() {
                    self.log("No file selected");
                    return;
                }
                self.pending_direct_targets = Some(targets);
                self.mode = if copy { Mode::CopyTo } else { Mode::MoveTo };
                self.navigation_error = None;
                self.input.clear();
                self.pending_rename = None;
                self.pending_destructive_targets = None;
            }
            Command::PreviewSearchNext => self.preview_search_next(),
            Command::PreviewSearchPrev => self.preview_search_prev(),
            Command::CycleSort => self.cycle_sort(),
            Command::ReverseSort => self.reverse_sort(),
            Command::Rename => {
                if let Some((entry, identity)) = self.entries.get_with_identity(self.cursor) {
                    let Some(name) = entry.raw_name.to_str() else {
                        self.log("rename unsupported for non-UTF-8 file name");
                        return;
                    };
                    self.pending_rename = Some(BufferedPath::observed(
                        &entry.path,
                        MarkMetadata::new(entry, identity),
                    ));
                    self.pending_direct_targets = None;
                    self.pending_destructive_targets = None;
                    self.input.set(name.to_owned());
                    self.mode = Mode::Rename;
                    self.navigation_error = None;
                }
            }
            Command::Trash => {
                self.begin_destructive_confirmation(Mode::ConfirmTrash);
            }
            Command::PermanentDelete => {
                self.begin_destructive_confirmation(Mode::ConfirmDelete);
            }
            Command::Refresh => self.reload(),
            Command::OpenHelp | Command::Cancel | Command::Quit | Command::ForceQuit => {
                self.apply(command)
            }
            Command::Edit => self.open_in_editor(),
            Command::Input(ch) => self.handle_input(ch),
            Command::CursorLeft => self.input.left(),
            Command::CursorRight => self.input.right(),
            Command::LineStart => self.input.home(),
            Command::LineEnd => self.input.end(),
            Command::Backspace | Command::DeleteForward | Command::ClearBeforeCursor => {
                self.cancel_pending_goto();
                match command {
                    Command::Backspace => self.input.backspace(),
                    Command::DeleteForward => self.input.delete(),
                    _ => self.input.clear_before_cursor(),
                }
                self.input_changed();
            }
            Command::Submit => self.submit(),
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        self.dispatch_key(key);
    }

    fn dispatch_key(&mut self, key: KeyEvent) -> KeyFrame {
        if key.kind == crossterm::event::KeyEventKind::Release {
            return KeyFrame::Unchanged;
        }
        let had_chord = !self.key_state.pending.is_empty();
        let context = self.key_context();
        let matched = self.key_state.feed(&self.keymap, context, key);
        self.pending_y = self
            .key_state
            .pending
            .first()
            .is_some_and(|key| key.code == KeyCode::Char('y'));
        self.pending_g = self
            .key_state
            .pending
            .first()
            .is_some_and(|key| key.code == KeyCode::Char('g'));
        for ch in std::mem::take(&mut self.key_state.replay) {
            self.input_text(ch);
        }
        let frame = match matched {
            crate::keymap::KeyMatch::Action(action) => {
                if action == "force_quit" {
                    self.handle_command(Command::ForceQuit);
                    return KeyFrame::Boundary;
                }
                if let Some(menu) = self.actions.as_mut() {
                    match menu.handle_action(&action) {
                        crate::actions::MenuResult::Pending => KeyFrame::Batch,
                        crate::actions::MenuResult::Cancel => {
                            self.actions = None;
                            KeyFrame::Boundary
                        }
                        crate::actions::MenuResult::Run(command) => {
                            self.actions = None;
                            self.handle_command(command);
                            KeyFrame::Boundary
                        }
                    }
                } else if self.mode == Mode::Trash && action == "refresh" {
                    self.load_trash();
                    KeyFrame::Boundary
                } else if let Some(command) = Command::from_action(&action) {
                    self.dispatch_command(command)
                } else {
                    KeyFrame::Unchanged
                }
            }
            crate::keymap::KeyMatch::Pending => KeyFrame::Boundary,
            crate::keymap::KeyMatch::Unbound => {
                if self.mode == Mode::CheckingTransfer {
                    if matches!(self.keymap.resolve("files",&[key]),
                        crate::keymap::KeyMatch::Action(id) if id=="cancel_job")
                    {
                        self.handle_command(Command::CancelJob);
                        return KeyFrame::Boundary;
                    }
                    return KeyFrame::Unchanged;
                }
                if matches!(context, "actions" | "input" | "places")
                    && let Some(ch) = crate::bindings::printable(key)
                {
                    self.input_text(ch);
                    if self.confirming() {
                        KeyFrame::Boundary
                    } else {
                        KeyFrame::Batch
                    }
                } else {
                    KeyFrame::Unchanged
                }
            }
        };
        if had_chord { KeyFrame::Boundary } else { frame }
    }

    fn confirming(&self) -> bool {
        matches!(
            self.mode,
            Mode::ConfirmTrash | Mode::ConfirmDelete | Mode::ConfirmRestore | Mode::Conflict
        )
    }

    fn dispatch_command(&mut self, command: Command) -> KeyFrame {
        let movement = matches!(
            command,
            Command::Up
                | Command::Down
                | Command::HalfUp
                | Command::HalfDown
                | Command::First
                | Command::Last
        );
        let edit = matches!(
            command,
            Command::Backspace
                | Command::DeleteForward
                | Command::CursorLeft
                | Command::CursorRight
                | Command::LineStart
                | Command::LineEnd
                | Command::ClearBeforeCursor
        );
        let state = (
            self.mode,
            self.cursor,
            self.preview_anchor,
            self.log_paused(),
        );
        self.handle_command(command);
        if self.mode != state.0 || self.confirming() {
            return KeyFrame::Boundary;
        }
        if movement
            && matches!(self.mode, Mode::Normal | Mode::Preview | Mode::Log)
            && state
                == (
                    self.mode,
                    self.cursor,
                    self.preview_anchor,
                    self.log_paused(),
                )
        {
            KeyFrame::Unchanged
        } else if movement || edit {
            KeyFrame::Batch
        } else {
            KeyFrame::Boundary
        }
    }

    fn input_text(&mut self, ch: char) {
        if let Some(menu) = self.actions.as_mut() {
            menu.input_char(ch);
        } else {
            self.handle_input(ch);
        }
    }

    pub fn set_keymap(&mut self, map: crate::keymap::Keymap) {
        self.page_layout.take();
        self.keymap = std::sync::Arc::new(map);
        self.key_state.clear();
        self.actions = None;
    }
    pub fn keymap(&self) -> &crate::keymap::Keymap {
        &self.keymap
    }
    pub fn key_context(&self) -> &'static str {
        if self.actions.is_some() {
            return "actions";
        }
        match self.mode {
            Mode::Places => "places",
            Mode::ExportJob => "input",
            Mode::Log => "log",
            Mode::LogSearch => "input",
            Mode::Normal => "files",
            Mode::Preview => "preview",
            Mode::Help | Mode::Message => "help",
            Mode::Jobs => "jobs",
            Mode::Trash => "trash",
            _ => "input",
        }
    }
    pub fn help_context(&self) -> &str {
        &self.help_context
    }
    pub fn help_offset(&self) -> usize {
        self.help_offset.get()
    }

    pub(crate) fn set_overlay_offset(&self, offset: usize) {
        self.help_offset.set(offset);
    }

    pub(crate) fn fit_overlay(&self, total: usize, capacity: usize) -> usize {
        let last = total.saturating_sub(capacity);
        self.overlay_max.set(last);
        self.help_offset.set(self.help_offset().min(last));
        self.help_offset()
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn should_quit(&self) -> bool {
        self.should_quit
    }

    pub fn actions(&self) -> Option<&crate::actions::ActionMenu<Command>> {
        self.actions.as_ref()
    }

    // Never re-target an already open command after background work replaced
    // its rows. Keep the query and cursor, including when a user is mid-chord.
    fn invalidate_file_actions(&mut self) {
        if let Some(menu) = &mut self.actions {
            menu.disable_where(
                |command| {
                    matches!(
                        command,
                        Command::Open
                            | Command::ToggleSelect
                            | Command::SelectAll
                            | Command::Copy
                            | Command::Cut
                            | Command::Paste
                            | Command::CopyName
                            | Command::CopyRelativePath
                            | Command::CopyAbsolutePath
                            | Command::CopyTo
                            | Command::MoveTo
                            | Command::Rename
                            | Command::Trash
                            | Command::PermanentDelete
                            | Command::Edit
                            | Command::OpenLog
                            | Command::ToggleStructured
                            | Command::CancelJob
                            | Command::RetryJob
                            | Command::ExportJob
                    )
                },
                "Files changed. Reopen actions.",
            );
        }
    }

    fn open_actions(&mut self) {
        use crate::actions::{Action, ActionMenu};
        let mut actions = vec![Action::new("Trash recovery", "u", Command::OpenTrash)];
        actions.push(Action::new("File jobs and results", "J", Command::OpenJobs));
        if self.active_job.is_some() {
            actions.push(Action::new(
                "Cancel active file job",
                "^X",
                Command::CancelJob,
            ));
        }
        if matches!(self.mode, Mode::Preview | Mode::Log) {
            actions.extend([
                Action::new("Find in preview", "/", Command::OpenPreviewSearch),
                Action::new("Next match", "n", Command::PreviewSearchNext),
                Action::new("Previous match", "N", Command::PreviewSearchPrev),
                Action::new("Top of preview", "gg", Command::First),
                Action::new("Bottom of preview", "G", Command::Last),
                Action::new("Close preview", "q", Command::Cancel),
            ]);
        } else if self.mode == Mode::Normal {
            let paste = Action::new("Paste buffer", "p", Command::Paste);
            actions.push(if self.copy_buffer_len() > 0 {
                paste
            } else {
                paste.disabled("Copy or cut items first")
            });
            if let Some(entry) = self.focused() {
                actions.push(Action::new(
                    if entry.kind == FileKind::Directory {
                        "Open directory"
                    } else {
                        "Preview item"
                    },
                    "Enter",
                    Command::Open,
                ));
                actions.extend([
                    Action::new("Mark / unmark item", "Space", Command::ToggleSelect),
                    Action::new("Copy items", "yy", Command::Copy),
                    Action::new("Cut items", "x", Command::Cut),
                    Action::new("Copy to directory", "c", Command::CopyTo),
                    Action::new("Move to directory", "m", Command::MoveTo),
                    Action::new("Rename item", "n", Command::Rename),
                    Action::new("Copy name", "yf", Command::CopyName),
                    Action::new("Copy relative path", "yr", Command::CopyRelativePath),
                    Action::new("Copy absolute path", "ya", Command::CopyAbsolutePath),
                ]);
            }
            actions.extend([
                Action::new("Filter files", "/", Command::OpenFilter),
                Action::new("Go to directory", ":", Command::OpenGoto),
                Action::new("Parent directory", "h", Command::Parent),
                Action::new("Cycle sort", "s", Command::CycleSort),
                Action::new("Reverse sort", "S", Command::ReverseSort),
                Action::new("Toggle hidden files", ".", Command::ToggleHidden),
                Action::new("Select all visible", "a", Command::SelectAll),
                Action::new("Clear selection", "A", Command::ClearSelection),
                Action::new("Refresh directory", "r", Command::Refresh),
                Action::new("Help", "?", Command::OpenHelp),
            ]);
            if self.operation_target_count() > 0 {
                actions.push(Action::new("Trash items (confirm)", "d", Command::Trash).dangerous());
                actions.push(
                    Action::new(
                        "Permanently delete (confirm)",
                        "D",
                        Command::PermanentDelete,
                    )
                    .dangerous(),
                );
            }
        }
        if matches!(self.mode, Mode::Normal | Mode::Preview)
            && self.focused().is_some_and(|e| e.kind == FileKind::File)
        {
            actions.push(Action::new("Edit file", "e", Command::Edit));
        }
        actions.extend([
            Action::new("Recent and pinned places", "b", Command::OpenPlaces),
            Action::new("Pin / unpin place", "B", Command::PinPlace),
            Action::new("Toggle context inspector", "I", Command::ToggleInspector),
        ]);
        let file_available = matches!(self.mode, Mode::Normal | Mode::Preview | Mode::Log)
            && self
                .focused()
                .is_some_and(|entry| entry.kind == FileKind::File);
        for action in [
            Action::new("Follow log file", "L", Command::OpenLog),
            Action::new(
                "Toggle raw / structured preview",
                "f",
                Command::ToggleStructured,
            ),
        ] {
            actions.push(if file_available {
                action
            } else {
                action.disabled("Select a regular file first")
            });
        }
        if self.log_active() {
            actions.push(Action::new(
                "Pause / resume log",
                "Space",
                Command::ToggleLogPause,
            ));
        }
        if self.mode == Mode::Jobs {
            let retry = Action::new("Retry unresolved task items", "r", Command::RetryJob);
            actions.push(if self.active_job.is_some() {
                retry.disabled("A file task is still running")
            } else if self
                .selected_job()
                .is_some_and(|entry| entry.retry_request().is_ok())
            {
                retry
            } else {
                retry.disabled("No complete unresolved-item context is retained")
            });
            let export = Action::new("Export selected task summary", "e", Command::ExportJob);
            actions.push(if self.selected_job().is_some() {
                export
            } else {
                export.disabled("No completed task selected")
            });
            actions.push(Action::new(
                "Show failures / all task details",
                "f",
                Command::ToggleJobFilter,
            ));
        }
        if self.mode == Mode::Places {
            actions.extend([
                Action::new("Remove saved location", "^D", Command::RemovePlace),
                Action::new(
                    "Clear recent locations (keep pins)",
                    "^L",
                    Command::ClearRecent,
                ),
            ]);
        }
        let context = self.key_context();
        for action in &mut actions {
            *action = action.clone().with_metadata(action.command.action_id());
            action.key = crate::bindings::label(&self.keymap, context, action.command.action_id())
                .unwrap_or_else(|| "unbound".into());
        }
        let mut menu = ActionMenu::new(actions).with_bindings(&self.keymap);
        if self.job_active() {
            menu.disable_where(
                |command| {
                    matches!(
                        command,
                        Command::Paste
                            | Command::CopyTo
                            | Command::MoveTo
                            | Command::Rename
                            | Command::Trash
                            | Command::PermanentDelete
                            | Command::Edit
                            | Command::RetryJob
                            | Command::ExportJob
                    )
                },
                "A file task is still running",
            );
        }
        self.actions = Some(menu);
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn entries(&self) -> &[FileEntry] {
        if self.directory_loading() {
            &[]
        } else {
            self.entries.as_slice()
        }
    }

    pub(crate) fn visible_count(&self) -> usize {
        if self.directory_loading() {
            0
        } else {
            self.entries.len()
        }
    }

    pub(crate) fn visible_rows(&self) -> impl ExactSizeIterator<Item = &FileEntry> {
        self.entries.iter().take(self.visible_count())
    }

    pub(crate) fn selection_summary(&self) -> (u64, usize) {
        self.selected.summary()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_selected(&self, path: &Path) -> bool {
        self.selected.contains(path)
    }

    pub fn preview(&self) -> &Preview {
        &self.preview
    }

    pub fn copy_buffer_len(&self) -> usize {
        self.transfer_buffer
            .as_ref()
            .map(|buffer| buffer.paths.len())
            .unwrap_or(0)
    }

    pub(crate) fn buffer_paths(&self) -> impl Iterator<Item = &Path> {
        self.transfer_buffer
            .iter()
            .flat_map(|buffer| buffer.paths.iter().map(|item| item.path.as_path()))
    }

    pub fn transfer_marker_for(&self, path: &Path) -> &'static str {
        let Some(buffer) = &self.transfer_buffer else {
            return " ";
        };
        // Buffer sources come from the ordered marks or a single focused path.
        // Removing successful cuts retains that order.
        if BufferedPath::find(&buffer.paths, path).is_none() {
            return " ";
        }
        match buffer.kind {
            TransferKind::Copy => "C",
            TransferKind::Cut => "X",
        }
    }

    pub fn copy_buffer_label(&self) -> String {
        self.transfer_buffer
            .as_ref()
            .map(|buffer| {
                let kind = match buffer.kind {
                    TransferKind::Copy => "COPY",
                    TransferKind::Cut => "CUT",
                };
                format!("{kind} {}", buffer.paths.len())
            })
            .unwrap_or_else(|| "EMPTY 0".to_string())
    }

    pub(crate) fn sort_key(&self) -> SortKey {
        self.sort_key
    }

    pub fn sort_label(&self) -> String {
        let key = match self.sort_key {
            SortKey::Kind => "kind",
            SortKey::Size => "size",
            SortKey::Modified => "mtime",
        };
        let direction = if self.sort_reverse { "desc" } else { "asc" };
        format!("{key} {direction}")
    }

    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    pub fn pending_y(&self) -> bool {
        self.pending_y
    }

    pub fn pending_g(&self) -> bool {
        self.pending_g
    }

    pub fn selected_total_size(&self) -> u64 {
        self.entries
            .iter()
            .filter(|entry| self.selected.contains(&entry.path))
            .map(|entry| entry.size)
            .sum()
    }

    pub fn selected_len(&self) -> usize {
        self.selected.len()
    }

    pub fn logs(&self) -> &[String] {
        &self.logs
    }

    pub fn filter(&self) -> &str {
        if self.mode == Mode::Filter {
            self.input.text()
        } else if let Some(pending) = self
            .readers
            .as_ref()
            .and_then(|reads| reads.pending_directory.as_ref())
        {
            pending
                .applied_filter
                .as_deref()
                .unwrap_or(if pending.navigation { "" } else { &self.filter })
        } else {
            &self.filter
        }
    }

    pub fn input(&self) -> &str {
        self.input.text()
    }

    pub(crate) fn input_parts(&self) -> (&str, &str) {
        self.input.split()
    }

    fn preview_window(&self) -> Viewport {
        if self.log_active() {
            Viewport {
                columns: 0,
                rows: self.log_view_lines.get(),
            }
        } else {
            self.viewport.get()
        }
    }

    fn preview_page_size(&self) -> isize {
        self.preview_window().page_size()
    }

    fn preview_top(&self) -> Anchor {
        let view = self.preview_window();
        if self.log_active() && !self.log_paused() {
            Anchor::line(self.preview.lines.len().saturating_sub(view.rows))
        } else {
            view.fit(&self.preview.lines, self.preview_anchor)
        }
    }

    pub fn preview_offset(&self) -> usize {
        self.preview_top().line
    }

    pub(crate) fn preview_rows(
        &self,
        width: usize,
        rows: usize,
    ) -> impl Iterator<Item = (usize, &str)> {
        if self.log_active() {
            self.set_log_view_lines(rows);
        } else {
            self.viewport.set(Viewport {
                columns: width,
                rows,
            });
        }
        self.preview_window()
            .from(&self.preview.lines, self.preview_top())
            .take(rows)
            .map(|(anchor, part)| (anchor.line, part))
    }

    pub fn preview_search_query(&self) -> &str {
        &self.preview_search_query
    }

    pub fn preview_matches(&self) -> &[usize] {
        &self.preview_search_matches
    }

    pub fn preview_active_match(&self) -> Option<usize> {
        self.preview_search_index
    }

    pub fn last_clipboard_text(&self) -> Option<&str> {
        self.last_clipboard_text.as_deref()
    }

    pub fn operation_target_count(&self) -> usize {
        self.pending_destructive_targets.as_ref().map_or_else(
            || {
                self.selected_len()
                    .max(usize::from(self.focused().is_some()))
            },
            Vec::len,
        )
    }

    pub fn operation_target_first(&self) -> Option<PathBuf> {
        self.operation_target_paths_for_display().next().cloned()
    }

    pub fn operation_target_source(&self) -> &'static str {
        if self.selected.is_empty() {
            "focused"
        } else {
            "selected"
        }
    }

    pub fn operation_target_labels(&self, limit: usize) -> Vec<String> {
        self.operation_target_paths_for_display()
            .take(limit)
            .map(|path| crate::fs_core::display_path(path))
            .collect()
    }

    pub fn conflict_count(&self) -> usize {
        self.pending_file_operation
            .as_ref()
            .map(|operation| operation.approved_conflicts.len())
            .unwrap_or(0)
    }

    pub fn conflict_allows_replace(&self) -> bool {
        self.pending_file_operation
            .as_ref()
            .map(|operation| operation.allow_replace)
            .unwrap_or(false)
    }

    pub fn conflict_destination(&self) -> Option<&Path> {
        self.pending_file_operation
            .as_ref()
            .map(|operation| operation.destination.as_path())
    }

    pub fn conflict_target_labels(&self, limit: usize) -> Vec<String> {
        self.pending_file_operation
            .as_ref()
            .map(|operation| {
                operation
                    .approved_conflicts
                    .iter()
                    .take(limit)
                    .map(|item| crate::fs_core::display_path(&item.path))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn take_clipboard_text(&mut self) -> Option<String> {
        self.clipboard_text.take()
    }

    pub fn force_cwd_for_test(&mut self, cwd: PathBuf) {
        self.cwd = cwd;
        self.reload();
    }

    fn reload(&mut self) {
        if self.readers.is_some() {
            let focus = self.focused().map(|entry| entry.raw_name.clone());
            self.request_directory(self.cwd.clone(), false, false, focus, None);
            return;
        }
        match read_listing(&self.cwd, self.show_hidden) {
            Ok((listing, skipped)) => {
                self.accept_listing(listing);
                if !self.log_active() {
                    self.preview_anchor = Anchor::default();
                }
                if skipped > 0 {
                    self.log(format!("skipped {skipped} unreadable item(s)"));
                }
            }
            Err(err) => {
                self.log(format!("error: {err}"));
                self.entries = Listing::default();
                self.selected.clear();
                self.update_preview();
                if !self.log_active() {
                    self.preview_anchor = Anchor::default();
                }
            }
        }
    }

    fn set_inline_preview(&mut self, visible: bool) {
        if self.inline_preview != visible {
            self.inline_preview = visible;
            if !self.directory_loading()
                && !matches!(self.mode, Mode::Preview | Mode::PreviewSearch)
            {
                self.update_preview();
            }
        }
    }

    fn update_preview(&mut self) {
        if self.log_active() {
            return;
        }
        let fullscreen = matches!(self.mode, Mode::Preview | Mode::PreviewSearch);
        let path = self
            .focused()
            .filter(|_| self.inline_preview || fullscreen)
            .map(|entry| entry.path.clone());
        let cached = path
            .as_ref()
            .and_then(|path| {
                self.preview_cache.iter().find(|cached| {
                    &cached.path == path && cached.structured == self.structured_preview
                })
            })
            .map(|cached| cached.preview.clone());
        if let Some(readers) = self.readers.as_mut() {
            readers.preview_generation = readers.preview_generation.wrapping_add(1);
            readers.preview.clear_pending();
            readers.preview_loading = path.is_some();
            readers.pending_preview = path.as_ref().map(|path| {
                (
                    Instant::now()
                        + if fullscreen {
                            Duration::ZERO
                        } else {
                            PREVIEW_SETTLE
                        },
                    path.clone(),
                )
            });
            self.preview = cached.unwrap_or_else(|| {
                Arc::new(Preview::message(
                    path.unwrap_or_else(|| self.cwd.clone()),
                    PreviewKind::Empty,
                    if readers.preview_loading {
                        "Loading preview"
                    } else {
                        "No file selected"
                    },
                ))
            });
            self.invalidate_matches();
            return;
        }
        if let Some(path) = self.focused().map(|entry| entry.path.clone()) {
            self.preview = self.preview_for_path(&path);
        } else {
            self.preview = Arc::new(Preview::message(
                self.cwd.clone(),
                PreviewKind::Empty,
                "No file selected",
            ));
        }
        self.reindex_search(true);
    }

    fn preview_for_path(&mut self, path: &Path) -> Arc<Preview> {
        let cached = self
            .preview_cache
            .iter()
            .find(|piece| piece.path == path && piece.structured == self.structured_preview);
        let loaded = read_preview(PreviewRead {
            path: path.to_path_buf(),
            structured: self.structured_preview,
            show_hidden: self.show_hidden,
            signature: cached.map(|piece| piece.signature.clone()),
            cached: cached.map(|piece| Arc::clone(&piece.preview)),
        });
        self.cache_loaded_preview(&loaded);
        loaded.preview
    }

    fn trim_preview_cache(&mut self) {
        while self.preview_cache.len() > PREVIEW_CACHE_LIMIT
            || self.preview_cache_bytes() > PREVIEW_CACHE_BYTES_LIMIT
        {
            if self.preview_cache.pop_front().is_none() {
                break;
            }
        }
    }

    fn preview_cache_bytes(&self) -> usize {
        self.preview_cache
            .iter()
            .map(|cache| cache.estimated_bytes)
            .sum()
    }

    fn scroll_preview(&mut self, delta: isize) {
        self.preview_anchor =
            self.preview_window()
                .scroll(&self.preview.lines, self.preview_top(), delta);
    }

    fn scroll_preview_to_top(&mut self) {
        self.preview_anchor = Anchor::default();
        self.pending_g = false;
    }

    fn scroll_preview_to_bottom(&mut self) {
        // Keep End pinned when the search field appears or the terminal resizes.
        self.preview_anchor = Anchor::line(usize::MAX);
        self.pending_g = false;
    }

    fn focus_match(&mut self, line: usize) {
        if let Some(text) = self.preview.lines.get(line) {
            self.preview_anchor = Anchor::at_match(line, text, &self.preview_search_query);
        } else {
            self.invalidate_matches();
        }
    }

    fn invalidate_matches(&mut self) {
        self.preview_search_matches.clear();
        self.preview_search_index = None;
    }

    pub(crate) fn search_pending(&self) -> bool {
        if self.log_active() {
            self.log_snapshot().is_none()
        } else {
            self.directory_loading() || self.preview_loading()
        }
    }

    /// Match indices belong to exactly one snapshot. Never index a loading
    /// message or a cached preview still awaiting verification.
    fn reindex_search(&mut self, seek: bool) {
        let prior = self.preview_search_index.unwrap_or(0);
        self.invalidate_matches();
        if self.preview_search_query.is_empty()
            || self.search_pending()
            || !matches!(
                self.mode,
                Mode::Preview | Mode::PreviewSearch | Mode::Log | Mode::LogSearch
            )
        {
            return;
        }
        let query = self.preview_search_query.to_lowercase();
        self.preview_search_matches.extend(
            self.preview
                .lines
                .iter()
                .enumerate()
                .filter_map(|(i, line)| line.to_lowercase().contains(&query).then_some(i)),
        );
        if let Some(&first) = self.preview_search_matches.first() {
            if seek {
                self.preview_search_index = Some(0);
                self.focus_match(first);
            } else {
                self.preview_search_index = Some(prior.min(self.preview_search_matches.len() - 1));
            }
        }
    }

    fn clear_preview_search(&mut self) {
        self.preview_search_query.clear();
        self.invalidate_matches();
        self.input.clear();
    }

    fn enter_preview_search(&mut self) {
        if self.mode != Mode::Preview && self.mode != Mode::Log {
            return;
        }
        self.input.set(self.preview_search_query.clone());
        self.mode = if self.mode == Mode::Log {
            self.pause_log();
            Mode::LogSearch
        } else {
            Mode::PreviewSearch
        };
    }

    fn execute_preview_search(&mut self) {
        self.preview_search_query = self.input.text().trim().to_owned();
        self.input.clear();
        self.mode = if self.log_active() {
            Mode::Log
        } else {
            Mode::Preview
        };
        self.reindex_search(true);
        if !self.preview_search_query.is_empty() && !self.search_pending() {
            let outcome = if self.preview_search_matches.is_empty() {
                "no match"
            } else {
                "search"
            };
            self.log(format!("{outcome}: {}", self.preview_search_query));
        }
    }

    fn preview_search_next(&mut self) {
        if self.preview_search_matches.is_empty() {
            return;
        }
        let next = match self.preview_search_index {
            Some(current) => (current + 1) % self.preview_search_matches.len(),
            None => 0,
        };
        self.preview_search_index = Some(next);
        self.focus_match(self.preview_search_matches[next]);
    }

    fn preview_search_prev(&mut self) {
        if self.preview_search_matches.is_empty() {
            return;
        }
        let prev = match self.preview_search_index {
            Some(current) if current > 0 => current - 1,
            Some(_) => self.preview_search_matches.len().saturating_sub(1),
            None => 0,
        };
        self.preview_search_index = Some(prev);
        self.focus_match(self.preview_search_matches[prev]);
    }

    fn open_in_editor(&mut self) {
        let Some(entry) = self.focused() else {
            self.log("no file selected");
            return;
        };
        if entry.kind != FileKind::File {
            self.log("can only edit regular files");
            return;
        }
        let path = entry.path.clone();
        let identity = match capture_path_identity(&path) {
            Ok(identity) => identity,
            Err(err) => {
                self.log(format!("can only edit regular files: {err}"));
                return;
            }
        };
        if let Err(err) = validate_editor_target(&path) {
            self.log(format!("can only edit regular files: {err}"));
            return;
        }
        if let Err(err) = ensure_path_identity(&path, &identity) {
            self.log(format!("edit failed: {err}"));
            return;
        }
        match self.launch_editor(&path) {
            Ok(()) => {
                self.log(format!(
                    "saved in editor: {}",
                    crate::fs_core::display_path(&path)
                ));
            }
            Err(err) => {
                self.log(format!("edit failed: {err}"));
                return;
            }
        }
        self.update_preview();
        self.scroll_preview_to_top();
    }

    fn launch_editor(&self, path: &Path) -> Result<()> {
        let editor_parts = editor_command_parts()?;
        let Some((editor, args)) = editor_parts.split_first() else {
            return Err(anyhow::anyhow!("no editor command resolved"));
        };

        let mut suspension = TerminalSuspension::suspend(self.terminal_output)?;
        let status = ProcessCommand::new(editor).args(args).arg(path).status();
        suspension.restore()?;
        let status = status?;
        if !status.success() {
            return Err(anyhow::anyhow!("editor exited with {status}"));
        }
        Ok(())
    }

    fn move_cursor(&mut self, delta: isize) {
        if self.entries.is_empty() {
            self.cursor = 0;
            return;
        }
        let next = self
            .cursor
            .saturating_add_signed(delta)
            .min(self.entries.len() - 1);
        if next != self.cursor {
            self.cursor = next;
            self.update_preview();
        }
    }

    fn cycle_sort(&mut self) {
        self.sort_key = match self.sort_key {
            SortKey::Kind => SortKey::Size,
            SortKey::Size => SortKey::Modified,
            SortKey::Modified => SortKey::Kind,
        };
        self.sort_reverse = false;
        self.sort_entries();
        self.log(format!("sort {}", self.sort_label()));
    }

    fn reverse_sort(&mut self) {
        self.sort_reverse = !self.sort_reverse;
        self.sort_entries();
        self.log(format!("sort {}", self.sort_label()));
    }

    fn accept_listing(&mut self, listing: Listing) {
        self.entries = listing;
        // The directory worker already returns kind/name ascending.
        if self.sort_key != SortKey::Kind || self.sort_reverse {
            self.sort_all_entries();
        }
        self.entries.filter(if self.mode == Mode::Filter {
            self.input.text()
        } else {
            &self.filter
        });
        if self.mode != Mode::Filter {
            self.selected.retain_visible(&self.entries);
        }
        self.cursor = self.cursor.min(self.entries.len().saturating_sub(1));
        // Even when the same path stays focused a new listing can have new data.
        self.update_preview();
    }

    fn sort_entries(&mut self) {
        let focus = self.focused().map(|entry| entry.raw_name.clone());
        self.sort_all_entries();
        self.entries.filter(&self.filter);
        if let Some(name) = focus {
            self.restore_row(&name);
        }
    }

    fn sort_all_entries(&mut self) {
        let key = self.sort_key;
        self.entries.sort_by(|a, b| {
            let ordering = match key {
                SortKey::Kind => kind_rank(a.kind)
                    .cmp(&kind_rank(b.kind))
                    .then_with(|| a.name_lower.cmp(&b.name_lower)),
                SortKey::Size => a
                    .size
                    .cmp(&b.size)
                    .then_with(|| a.name_lower.cmp(&b.name_lower)),
                SortKey::Modified => a
                    .modified
                    .cmp(&b.modified)
                    .then_with(|| a.name_lower.cmp(&b.name_lower)),
            };
            if self.sort_reverse {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }

    fn refresh_visible_entries(&mut self) {
        if self.directory_loading() {
            return;
        }
        let previous = self.entries.source_index(self.cursor);
        self.entries.filter(if self.mode == Mode::Filter {
            self.input.text()
        } else {
            &self.filter
        });
        if self.mode != Mode::Filter {
            self.selected.retain_visible(&self.entries);
        }
        if let Some(row) = previous.and_then(|index| self.entries.visible_index(index)) {
            self.cursor = row;
        } else {
            self.cursor = self.cursor.min(self.entries.len().saturating_sub(1));
            self.update_preview();
        }
    }

    fn restore_row(&mut self, name: &OsStr) -> bool {
        let row = self.entries.iter().position(|e| e.raw_name == name);
        if let Some(index) = row {
            self.cursor = index;
            true
        } else {
            false
        }
    }

    fn go_parent(&mut self) {
        let current = self
            .readers
            .as_ref()
            .and_then(|readers| readers.pending_directory.as_ref())
            .filter(|pending| pending.goto_input.is_none())
            .map(|pending| pending.path.clone())
            .unwrap_or_else(|| self.cwd.clone());
        if let Some(parent) = current.parent() {
            let parent = parent.to_path_buf();
            let focus = current.file_name().map(OsStr::to_os_string);
            if self.readers.is_some() {
                self.request_directory(parent, false, true, focus, None);
            } else {
                self.remember_cursor();
                self.cwd = parent;
                self.selected.clear();
                self.filter.clear();
                self.reload();
                self.record_place();
                if let Some(name) = focus {
                    self.focus_raw_name(&name);
                }
            }
        }
    }

    fn open_focused(&mut self) {
        if self.mode != Mode::Normal {
            self.submit();
            return;
        }
        if let Some(entry) = self.focused() {
            if entry.kind == FileKind::Directory {
                let path = entry.path.clone();
                if self.readers.is_some() {
                    self.request_directory(path, false, true, None, None);
                } else {
                    self.remember_cursor();
                    self.cwd = path;
                    self.selected.clear();
                    self.filter.clear();
                    self.cursor = 0;
                    self.reload();
                    self.record_place();
                    if let Some(name) = self.remembered_focus(&self.cwd) {
                        self.focus_raw_name(&name);
                    }
                }
            } else {
                self.mode = Mode::Preview;
                self.update_preview();
                self.clear_preview_search();
                self.preview_anchor = Anchor::default();
            }
        }
    }

    fn toggle_selected(&mut self) {
        if !self.directory_loading() {
            self.selected.toggle_row(&self.entries, self.cursor);
        }
    }

    fn begin_destructive_confirmation(&mut self, mode: Mode) {
        let targets = self.capture_operation_targets();
        if targets.is_empty() {
            self.log("No file selected");
            return;
        }
        self.pending_destructive_targets = Some(targets);
        self.pending_rename = None;
        self.pending_direct_targets = None;
        self.mode = mode;
        self.input.clear();
    }

    fn copy_selection(&mut self) {
        let paths = self.capture_operation_targets();
        if paths.is_empty() {
            self.log("No file selected");
            return;
        }
        self.transfer_revision = self.transfer_revision.wrapping_add(1);
        let len = paths.len();
        self.transfer_buffer = Some(TransferBuffer {
            kind: TransferKind::Copy,
            paths: Arc::new(paths),
        });
        self.log(format!("copied {len} item(s)"));
    }

    fn cut_selection(&mut self) {
        let paths = self.capture_operation_targets();
        if paths.is_empty() {
            self.log("No file selected");
            return;
        }
        self.transfer_revision = self.transfer_revision.wrapping_add(1);
        let len = paths.len();
        self.transfer_buffer = Some(TransferBuffer {
            kind: TransferKind::Cut,
            paths: Arc::new(paths),
        });
        self.log(format!("cut {len} item(s)"));
    }

    fn paste_buffer(&mut self) {
        let Some(buffer) = self.transfer_buffer.clone() else {
            self.log("transfer buffer empty");
            return;
        };
        self.start_file_operation(
            buffer.kind,
            buffer.paths,
            self.cwd.clone(),
            FileOperationSource::TransferBuffer,
        );
    }

    fn copy_to_destination(&mut self, move_items: bool) {
        let destination = match self.resolve_dir_input() {
            Ok(path) => path,
            Err(err) => {
                let message = format!("destination rejected: {err}");
                self.navigation_error = Some(message.clone());
                self.log(message);
                return;
            }
        };
        let kind = if move_items {
            TransferKind::Cut
        } else {
            TransferKind::Copy
        };
        let paths = self
            .pending_direct_targets
            .take()
            .unwrap_or_else(|| self.capture_operation_targets());
        self.start_file_operation(
            kind,
            Arc::new(paths),
            destination,
            FileOperationSource::Direct,
        );
    }

    pub(crate) fn transfer_progress(&self) -> Option<&transfer_check::Progress> {
        self.checks.progress()
    }

    fn start_file_operation(
        &mut self,
        kind: TransferKind,
        paths: Arc<Vec<BufferedPath>>,
        destination: PathBuf,
        source: FileOperationSource,
    ) {
        // Bind this directory object before any background inspection. Its
        // timestamp/length may change as the job creates or moves children.
        let directory = match fs::symlink_metadata(&destination) {
            Ok(metadata) if metadata.is_dir() => FileIdentity::from_metadata(&metadata),
            _ => {
                let message = format!(
                    "Destination unavailable: {}",
                    crate::fs_core::display_path(&destination)
                );
                if matches!(self.mode, Mode::CopyTo | Mode::MoveTo) {
                    self.pending_direct_targets = Some(Arc::unwrap_or_clone(paths));
                    self.navigation_error = Some(message.clone());
                }
                self.log(message);
                return;
            }
        };
        let operation = PendingFileOperation {
            kind,
            paths,
            destination,
            directory,
            source,
            allow_replace: kind == TransferKind::Copy,
            approved_conflicts: Vec::new(),
        };

        if self.readers.is_some() && operation.paths.len() >= transfer_check::ASYNC_THRESHOLD {
            self.input.clear();
            match self.checks.begin(operation, self.wake.clone()) {
                Ok(()) => self.mode = Mode::CheckingTransfer,
                Err(err) => {
                    self.mode = Mode::Normal;
                    self.log(format!("Cannot check destination: {err}"));
                }
            }
        } else {
            self.accept_checked_transfer(transfer_check::check_now(operation));
        }
    }

    fn reset_check_input(&mut self) {
        // The check and confirmation use the same input keymap. A partially
        // typed chord must never be replayed into a replacement decision.
        self.key_state = Default::default();
        self.pending_g = false;
        self.pending_y = false;
        self.input.clear();
    }

    fn accept_checked_transfer(&mut self, operation: PendingFileOperation) {
        self.reset_check_input();
        if !self.check_transfer_directory(&operation) {
            return;
        }
        let conflicts = operation.approved_conflicts.len();
        if conflicts > 0 && operation.allow_replace {
            self.log(format!("{conflicts} conflict(s)"));
            self.pending_file_operation = Some(operation);
            self.mode = Mode::Conflict;
            self.input.clear();
        } else {
            self.execute_file_operation(operation, false, conflicts > 0);
        }
    }

    fn check_transfer_directory(&mut self, operation: &PendingFileOperation) -> bool {
        if ensure_same_object(&operation.destination, &operation.directory).is_ok() {
            return true;
        }
        self.mode = Mode::Normal;
        self.input.clear();
        self.log("Destination changed. Choose the directory again.");
        false
    }

    fn submit_conflict(&mut self) {
        let Some(prompt) = self.pending_file_operation.take() else {
            self.mode = Mode::Normal;
            self.input.clear();
            return;
        };
        if !self.check_transfer_directory(&prompt) {
            return;
        }
        let decision = self.input.text().trim().to_ascii_lowercase();
        match decision.as_str() {
            "replace" if prompt.allow_replace => {
                self.execute_file_operation(prompt, true, false);
            }
            "replace" => {
                self.pending_file_operation = Some(prompt);
                self.log("replace is only available for copy operations");
            }
            "skip" => {
                self.execute_file_operation(prompt, false, true);
            }
            _ => {
                self.pending_file_operation = Some(prompt);
                self.log("type replace or skip to resolve conflict");
            }
        }
        if self.mode == Mode::Conflict {
            self.input.clear();
        }
    }

    fn execute_file_operation(
        &mut self,
        operation: PendingFileOperation,
        replace_existing: bool,
        skip_conflicts: bool,
    ) {
        let kind = match operation.kind {
            TransferKind::Copy => crate::jobs::JobKind::Copy {
                replace: replace_existing,
                skip_conflicts,
            },
            TransferKind::Cut => crate::jobs::JobKind::Move { skip_conflicts },
        };
        let cut_revision = if operation.kind == TransferKind::Cut
            && operation.source == FileOperationSource::TransferBuffer
        {
            Some(self.transfer_revision)
        } else {
            None
        };
        let sources = operation.paths;
        if self.start_checked_job(
            crate::jobs::JobRequest {
                kind,
                sources: sources.iter().map(|source| source.path.clone()).collect(),
                destination: Some(operation.destination),
                work_root: self.work_root.clone(),
            },
            sources,
            operation.approved_conflicts,
            Some(operation.directory),
        ) {
            self.job_cut_revision = cut_revision;
        }
    }

    fn start_job(&mut self, request: crate::jobs::JobRequest) -> bool {
        let sources = request
            .sources
            .iter()
            .filter_map(|path| BufferedPath::new(path.clone()).ok())
            .collect::<Vec<_>>();
        self.start_checked_job(request, sources, Vec::new(), None)
    }

    fn start_checked_job(
        &mut self,
        request: crate::jobs::JobRequest,
        sources: impl Into<Arc<Vec<BufferedPath>>>,
        mut conflicts: Vec<BufferedPath>,
        directory: Option<FileIdentity>,
    ) -> bool {
        if self.active_job.is_some() {
            self.log("file job already active");
            return false;
        }
        let replacing = matches!(
            request.kind,
            crate::jobs::JobKind::Copy { replace: true, .. }
        );
        // Only order the identity lookups. Request order, including retries,
        // is also the execution order and must not be changed.
        let mut sources = sources.into();
        if !sources.is_sorted_by(|a, b| a.path <= b.path) {
            Arc::make_mut(&mut sources).sort_by(|a, b| a.path.cmp(&b.path));
        }
        if replacing {
            conflicts.sort_by(|a, b| a.path.cmp(&b.path));
        } else {
            conflicts = Vec::new();
        }
        let remembered_request = Arc::new(request);
        match crate::jobs::JobHandle::spawn_validated(
            Arc::clone(&remembered_request),
            self.wake.clone(),
            directory,
            move |source, target| {
                let source = BufferedPath::find(&sources, source)
                    .and_then(|entry| entry.identity.clone())
                    .context("source identity unavailable")?;
                // Only a matching item from the reviewed set can confer replacement
                // permission. A late arrival must always take the no-clobber path.
                let replacement = target
                    .and_then(|path| BufferedPath::find(&conflicts, path))
                    .and_then(|entry| entry.identity.clone());
                Ok(crate::jobs::ItemIdentities {
                    source,
                    replacement,
                })
            },
        ) {
            Ok(job) => {
                self.job_progress = Some(job.progress());
                self.active_request = Some(remembered_request);
                self.active_started = Some(Instant::now());
                self.active_job = Some(job);
                self.mode = Mode::Normal;
                self.input.clear();
                self.log("file job started; browsing remains available");
                true
            }
            Err(error) => {
                self.log(format!("job rejected: {error:#}"));
                false
            }
        }
    }

    fn request_quit(&mut self) {
        if let Some(job) = &self.active_job {
            job.cancel();
            self.exit_after_job = true;
            self.mode = Mode::Jobs;
            self.log("waiting for cancellation and cleanup before exit");
        } else {
            self.should_quit = true;
        }
    }

    pub fn job_active(&self) -> bool {
        self.active_job.is_some() || self.checks.progress().is_some()
    }
    pub fn job_progress(&self) -> Option<&crate::jobs::JobProgress> {
        if self.checks.progress().is_some() {
            None
        } else {
            self.job_progress.as_ref()
        }
    }
    /// Compatibility details from the latest task, bounded to 64 KiB including
    /// vector/path/error capacities. Exact outcome counts live in `job_history`.
    pub fn last_job(&self) -> Option<&crate::jobs::JobResult> {
        self.last_job.as_ref()
    }
    pub fn exit_after_job(&self) -> bool {
        self.exit_after_job
    }
    pub fn trash_entries(&self) -> &[crate::trash::TrashEntry] {
        &self.trash_entries
    }
    pub fn trash_cursor(&self) -> usize {
        self.trash_cursor
    }
    pub fn trash_error(&self) -> Option<&str> {
        self.trash_error.as_deref()
    }
    pub fn restore_target(&self) -> Option<&Path> {
        let receipt = self.restore_pending.as_ref()?;
        self.trash_entries
            .iter()
            .find(|entry| &entry.receipt_path == receipt)
            .map(|entry| entry.original_path.as_path())
    }
    pub fn overlay_line_count(&self) -> usize {
        if self.mode == Mode::Help {
            self.keymap.bindings(&self.help_context).len() + 2
        } else {
            20 + self
                .selected_job()
                .map(|entry| {
                    if self.job_failures_only {
                        entry.failures.len() + entry.unprocessed.len()
                    } else {
                        entry.details.len()
                    }
                })
                .unwrap_or(0)
        }
    }

    fn load_trash(&mut self) {
        if let Some(readers) = &mut self.readers {
            // One directory worker also owns recovery scans. Only the newest
            // requested screen may publish rows; abandoned navigation keeps cwd.
            readers.directory_generation = readers.directory_generation.wrapping_add(1);
            readers.pending_directory = None;
            readers.trash_loading = true;
            self.trash_entries.clear();
            self.trash_error = None;
            readers.last_read_started = Instant::now();
            readers.directory.submit(
                readers.directory_generation,
                DirectoryRead::Trash(self.work_root.clone()),
            );
            return;
        }
        match crate::trash::scan_trash(&self.work_root) {
            Ok(scan) => {
                self.trash_entries = scan.entries;
                self.trash_error = if scan.warning_count > 0 {
                    Some(format!(
                        "{} invalid receipts skipped: {}",
                        scan.warning_count,
                        scan.warnings
                            .first()
                            .map(String::as_str)
                            .unwrap_or("inspect metadata")
                    ))
                } else {
                    None
                };
            }
            Err(error) => {
                self.trash_entries.clear();
                self.trash_error = Some(format!("{error:#}"));
            }
        }
        self.trash_cursor = self
            .trash_cursor
            .min(self.trash_entries.len().saturating_sub(1));
    }

    /// Consume coalesced progress and a completion receipt without waiting on I/O.
    pub fn poll_job(&mut self) -> bool {
        if self.mode == Mode::CheckingTransfer {
            return match self.checks.poll() {
                transfer_check::Update::Waiting(changed) => changed,
                transfer_check::Update::Ready(operation) => {
                    self.mode = Mode::Normal;
                    self.accept_checked_transfer(operation);
                    true
                }
            };
        }
        let Some(job) = self.active_job.as_mut() else {
            return false;
        };
        let progress = job.progress();
        let changed = self.job_progress.as_ref().is_none_or(|old| {
            old.current_path != progress.current_path
                || old.copied_bytes != progress.copied_bytes
                || old.completed != progress.completed
                || old.cancelling != progress.cancelling
        });
        self.job_progress = Some(progress);
        if !job.is_finished() {
            return changed;
        }
        // The completion may race the earlier live-progress sample. Once the
        // worker finished, capture its final byte count for history and export.
        self.job_progress = Some(job.progress());
        let result = job.try_result().unwrap_or_else(|| crate::jobs::JobResult {
            failed: vec![crate::jobs::JobFailure {
                path: self.cwd.clone(),
                error: "worker stopped without a receipt; inspect targets before retry".into(),
            }],
            ..Default::default()
        });
        self.active_job = None;
        self.invalidate_file_actions();
        if self.job_cut_revision.take() == Some(self.transfer_revision)
            && let Some(buffer) = &mut self.transfer_buffer
            && buffer.kind == TransferKind::Cut
        {
            let completed: BTreeSet<_> = result.succeeded.iter().collect();
            Arc::make_mut(&mut buffer.paths).retain(|path| !completed.contains(&path.path));
            if buffer.paths.is_empty() {
                self.transfer_buffer = None;
            }
        }
        self.log(format!(
            "{}{}: {} completed, {} failed, {} skipped, {} remaining",
            self.job_progress
                .as_ref()
                .map(|p| p.label.as_str())
                .unwrap_or("Job"),
            if result.cancelled {
                " cancelled"
            } else {
                " finished"
            },
            result.succeeded.len(),
            result.failed.len(),
            result.skipped.len(),
            result.unprocessed.len()
        ));
        for error in result.failed.iter().take(3) {
            self.log(format!(
                "job failed: {}: {}",
                error.path.display(),
                error.error
            ));
        }
        if let Some(request) = self.active_request.take() {
            let elapsed = self
                .active_started
                .take()
                .map(|at| at.elapsed())
                .unwrap_or_default();
            self.job_history.push(
                &request,
                &result,
                self.job_progress
                    .as_ref()
                    .unwrap_or(&crate::jobs::JobProgress::default()),
                elapsed,
            );
            self.history_index = 0;
        }
        self.last_job = Some(retain_last_job_result(result));
        if let Some(pending) = self
            .readers
            .as_ref()
            .and_then(|readers| readers.pending_directory.clone())
        {
            // Refresh the requested destination after the mutation, preserving
            // the user's pending navigation instead of reloading the old cwd.
            self.request_directory(
                pending.path,
                pending.initial,
                pending.navigation,
                pending.focus,
                pending.goto_input,
            );
        } else {
            self.reload();
        }
        if self.mode == Mode::Trash {
            if let Some(readers) = &mut self.readers {
                readers.trash_after_directory = true;
            } else {
                self.load_trash();
            }
        }
        if self.exit_after_job {
            self.should_quit = true;
        }
        true
    }

    fn submit(&mut self) {
        match self.mode {
            Mode::Filter => {
                let query = self.input.take();
                self.filter_origin = None;
                self.mode = Mode::Normal;
                if let Some(pending) = self
                    .readers
                    .as_mut()
                    .and_then(|r| r.pending_directory.as_mut())
                {
                    pending.applied_filter = Some(query);
                    return;
                }
                self.filter = query;
                // The displayed rows already represent the accepted filter. Keep
                // them interactive; a refresh or completed job updates the snapshot.
                self.selected.retain_visible(&self.entries);
            }
            Mode::PreviewSearch | Mode::LogSearch => self.execute_preview_search(),
            Mode::Preview | Mode::Jobs | Mode::Trash => {}
            Mode::Goto => self.submit_goto(),
            Mode::Rename => self.submit_rename(),
            Mode::CopyTo => self.copy_to_destination(false),
            Mode::MoveTo => self.copy_to_destination(true),
            Mode::ConfirmTrash => {
                if self.input.text() == "trash" {
                    self.submit_trash();
                } else {
                    self.log("type trash then submit to move to .tersh-trash");
                }
            }
            Mode::ConfirmDelete => {
                if self.input.text() == "delete" {
                    self.submit_delete();
                } else {
                    self.log("type delete then submit for permanent delete");
                }
            }
            Mode::Conflict => self.submit_conflict(),
            Mode::ConfirmRestore => {
                if let Some(receipt) = self.restore_pending.take() {
                    self.start_job(crate::jobs::JobRequest {
                        kind: crate::jobs::JobKind::Restore,
                        sources: vec![receipt],
                        destination: None,
                        work_root: self.work_root.clone(),
                    });
                    self.mode = Mode::Trash;
                }
            }
            Mode::Help | Mode::Message => self.mode = Mode::Normal,
            Mode::Places => self.open_place(),
            Mode::ExportJob => self.submit_export_job(),
            Mode::Normal | Mode::Log | Mode::CheckingTransfer => {}
        }
    }

    fn submit_rename(&mut self) {
        let Some(source) = self.pending_rename.take().or_else(|| {
            self.focused()
                .and_then(|entry| BufferedPath::new(entry.path.clone()).ok())
        }) else {
            self.mode = Mode::Normal;
            return;
        };
        let new_name = self.input.text().to_owned();
        if let Err(err) = source.ensure_current() {
            self.log(format!("rename failed: {err}"));
            self.mode = Mode::Normal;
            self.input.clear();
            self.reload();
            return;
        }
        let target = self.cwd.join(&new_name);
        if let Err(err) = validate_file_name(&new_name).and_then(|()| {
            if source.path == target {
                Ok(())
            } else {
                rename_path(&source.path, &target)
            }
        }) {
            let message = format!("rename rejected: {err}");
            self.navigation_error = Some(message.clone());
            self.log(message);
            self.pending_rename = Some(source);
            return;
        }
        self.mode = Mode::Normal;
        self.navigation_error = None;
        self.input.clear();
        if source.path != target {
            self.log("renamed item");
            let focus = OsString::from(new_name);
            if self.readers.is_some() {
                self.request_directory(self.cwd.clone(), false, false, Some(focus), None);
            } else {
                self.reload();
                self.focus_raw_name(&focus);
            }
        }
    }

    fn submit_goto(&mut self) {
        if self.readers.is_some() {
            self.request_directory(
                self.cwd.clone(),
                false,
                true,
                None,
                Some(self.input.text().to_owned()),
            );
            return;
        }
        match self.resolve_dir_input() {
            Ok(path) => {
                self.remember_cursor();
                self.cwd = path;
                self.selected.clear();
                self.filter.clear();
                self.mode = Mode::Normal;
                self.input.clear();
                self.navigation_error = None;
                self.reload();
                self.record_place();
                if let Some(name) = self.remembered_focus(&self.cwd) {
                    self.focus_raw_name(&name);
                }
            }
            Err(err) => {
                let message = format!("goto failed: {err}");
                self.navigation_error = Some(message.clone());
                self.log(message);
            }
        }
    }

    fn submit_trash(&mut self) {
        self.submit_destructive_job(crate::jobs::JobKind::Trash);
    }

    fn submit_delete(&mut self) {
        self.submit_destructive_job(crate::jobs::JobKind::Delete);
    }

    fn submit_destructive_job(&mut self, kind: crate::jobs::JobKind) {
        let sources = self
            .pending_destructive_targets
            .take()
            .unwrap_or_else(|| self.capture_operation_targets());
        self.start_checked_job(
            crate::jobs::JobRequest {
                kind,
                sources: sources.iter().map(|source| source.path.clone()).collect(),
                destination: None,
                work_root: self.work_root.clone(),
            },
            sources,
            Vec::new(),
            None,
        );
    }

    fn handle_input(&mut self, ch: char) {
        if self.mode == Mode::Places {
            self.places_query.push(ch);
            self.places_cursor = 0;
            return;
        }
        self.cancel_pending_goto();
        match self.mode {
            Mode::Filter
            | Mode::Goto
            | Mode::PreviewSearch
            | Mode::LogSearch
            | Mode::ExportJob
            | Mode::Rename
            | Mode::CopyTo
            | Mode::MoveTo
            | Mode::ConfirmTrash
            | Mode::ConfirmDelete
            | Mode::Conflict => {
                self.input.insert(ch);
                self.input_changed();
            }
            _ => {}
        }
    }

    fn input_changed(&mut self) {
        if self.mode == Mode::Filter {
            self.refresh_visible_entries();
            self.preview_anchor = Anchor::default();
        } else if matches!(
            self.mode,
            Mode::Goto | Mode::CopyTo | Mode::MoveTo | Mode::Rename | Mode::ExportJob
        ) {
            self.navigation_error = None;
        }
    }
    fn cancel(&mut self) {
        if matches!(self.mode, Mode::CopyTo | Mode::MoveTo | Mode::Rename) {
            self.navigation_error = None;
        }
        if self.mode == Mode::Filter {
            self.mode = Mode::Normal;
            self.input.clear();
            self.refresh_visible_entries();
            if let Some(name) = self.filter_origin.take() {
                self.focus_raw_name(&name);
            }
            return;
        }
        if self.mode == Mode::LogSearch {
            self.mode = Mode::Log;
            self.input.clear();
            return;
        }
        if self.mode == Mode::Log {
            self.close_log();
            return;
        }
        if self.mode == Mode::ExportJob {
            self.mode = Mode::Jobs;
            self.input.clear();
            self.export_job_id = None;
            self.navigation_error = None;
            return;
        }
        let abandoned_directory = self.directory_loading();
        if let Some(readers) = &mut self.readers {
            // Initial root resolution must complete before any filesystem action.
            // Escape may close a modal, but cannot leave an unbound runtime root.
            if !readers
                .pending_directory
                .as_ref()
                .is_some_and(|pending| pending.initial)
            {
                readers.directory_generation = readers.directory_generation.wrapping_add(1);
                readers.directory.clear_pending();
                readers.pending_directory = None;
                readers.trash_loading = false;
            }
        }
        if abandoned_directory || self.mode == Mode::Trash {
            self.update_preview();
        }

        if self.mode == Mode::ConfirmRestore {
            self.restore_pending = None;
            self.mode = Mode::Trash;
            self.input.clear();
            return;
        }
        self.pending_g = false;
        self.pending_y = false;
        self.pending_rename = None;
        self.pending_direct_targets = None;
        self.pending_destructive_targets = None;
        self.pending_file_operation = None;
        match self.mode {
            Mode::Normal => {
                if self.selected.is_empty() && !self.filter.is_empty() && !abandoned_directory {
                    let focused = self.focused().map(|entry| entry.raw_name.clone());
                    self.filter.clear();
                    self.entries.filter("");
                    if let Some(name) = focused {
                        self.restore_row(&name);
                    } else {
                        self.cursor = 0;
                        self.update_preview();
                    }
                } else if !abandoned_directory {
                    self.selected.clear();
                }
                self.input.clear();
            }
            Mode::PreviewSearch => {
                self.mode = Mode::Preview;
                self.input.clear();
            }
            _ => {
                self.mode = Mode::Normal;
                self.input.clear();
            }
        }
    }

    fn cancel_pending_goto(&mut self) {
        let pending = self
            .readers
            .as_ref()
            .and_then(|readers| readers.pending_directory.as_ref())
            .is_some_and(|pending| pending.goto_input.is_some());
        if pending {
            let readers = self.readers.as_mut().unwrap();
            readers.directory_generation = readers.directory_generation.wrapping_add(1);
            readers.directory.clear_pending();
            readers.pending_directory = None;
            self.update_preview();
        }
        if self.mode == Mode::Goto {
            self.navigation_error = None;
        }
    }

    fn operation_target_paths_for_display(&self) -> Box<dyn Iterator<Item = &PathBuf> + '_> {
        if let Some(targets) = &self.pending_destructive_targets {
            Box::new(targets.iter().map(|target| &target.path))
        } else if !self.selected.is_empty() {
            Box::new(self.selected.iter())
        } else {
            Box::new(self.focused().map(|entry| &entry.path).into_iter())
        }
    }

    /// Use identities obtained with the rows the user actually saw. The job
    /// validates them again before any mutation. No second directory walk is
    /// needed on the interactive thread when thousands of items are marked.
    fn capture_operation_targets(&self) -> Vec<BufferedPath> {
        if !self.selected.is_empty() {
            return self
                .selected
                .iter_with_identity()
                .map(|(path, item)| BufferedPath::observed(path, item))
                .collect();
        }
        if self.directory_loading() {
            return Vec::new();
        }
        self.entries
            .get_with_identity(self.cursor)
            .map(|(entry, identity)| {
                BufferedPath::observed(&entry.path, MarkMetadata::new(entry, identity))
            })
            .into_iter()
            .collect()
    }

    pub(crate) fn focused(&self) -> Option<&FileEntry> {
        if self.directory_loading() {
            None
        } else {
            self.entries.get(self.cursor)
        }
    }

    fn focus_raw_name(&mut self, name: &OsStr) {
        if self.restore_row(name) {
            self.update_preview();
            if !self.log_active() {
                self.preview_anchor = Anchor::default();
            }
        }
    }

    fn copy_focused_name(&mut self) {
        if let Some(entry) = self.focused() {
            self.copy_text(entry.name.clone(), "copied file name");
        }
    }

    fn copy_focused_relative_path(&mut self) {
        if let Some(entry) = self.focused() {
            let text = entry
                .path
                .strip_prefix(&self.cwd)
                .unwrap_or(&entry.path)
                .display()
                .to_string();
            self.copy_text(text, "copied relative path");
        }
    }

    fn copy_focused_absolute_path(&mut self) {
        if let Some(entry) = self.focused() {
            self.copy_text(entry.path.display().to_string(), "copied absolute path");
        }
    }

    fn copy_text(&mut self, text: String, log: &'static str) {
        self.clipboard_text = Some(text.clone());
        self.last_clipboard_text = Some(text);
        self.log(log);
    }

    fn resolve_dir_input(&self) -> Result<PathBuf> {
        let path = expand_path(self.input.text());
        let path = if path.is_absolute() {
            path
        } else {
            self.cwd.join(path)
        };
        let canonical = path.canonicalize()?;
        if canonical.is_dir() {
            Ok(canonical)
        } else {
            anyhow::bail!("not a directory: {}", canonical.display())
        }
    }

    fn log(&mut self, message: impl Into<String>) {
        self.logs.push(message.into());
        if self.logs.len() > 6 {
            self.logs.remove(0);
        }
    }
}

const LAST_JOB_BYTES_LIMIT: usize = 64 * 1024;

fn retain_last_job_result(result: crate::jobs::JobResult) -> crate::jobs::JobResult {
    if retained_job_result_bytes(&result) <= LAST_JOB_BYTES_LIMIT {
        return result;
    }
    let mut kept = crate::jobs::JobResult {
        cancelled: result.cancelled,
        ..Default::default()
    };
    let mut used = std::mem::size_of_val(&kept);
    for failure in result.failed {
        if LAST_JOB_BYTES_LIMIT - used < std::mem::size_of::<crate::jobs::JobFailure>() {
            break;
        }
        let mut path = failure.path;
        path.shrink_to_fit();
        let mut error = failure.error;
        if error.len() > 1024 {
            let mut end = 1000;
            while !error.is_char_boundary(end) {
                end -= 1;
            }
            error.truncate(end);
            error.push_str(" [detail truncated]");
        }
        error.shrink_to_fit();
        let bytes =
            std::mem::size_of::<crate::jobs::JobFailure>() + path.capacity() + error.capacity();
        if used.saturating_add(bytes) <= LAST_JOB_BYTES_LIMIT {
            used += bytes;
            kept.failed.push(crate::jobs::JobFailure { path, error });
        }
    }
    for (paths, output) in [
        (result.unprocessed, &mut kept.unprocessed),
        (result.skipped, &mut kept.skipped),
        (result.succeeded, &mut kept.succeeded),
    ] {
        for mut path in paths {
            // Don't allocate a second copy of every filename when a large
            // result has already filled its compatibility budget.
            let available = LAST_JOB_BYTES_LIMIT - used;
            if available < std::mem::size_of::<PathBuf>() {
                break;
            }
            if path.as_os_str().len() > available - std::mem::size_of::<PathBuf>() {
                continue;
            }
            path.shrink_to_fit();
            let bytes = std::mem::size_of::<PathBuf>() + path.capacity();
            if used.saturating_add(bytes) <= LAST_JOB_BYTES_LIMIT {
                used += bytes;
                output.push(path);
            }
        }
        output.shrink_to_fit();
    }
    kept.failed.shrink_to_fit();
    debug_assert!(retained_job_result_bytes(&kept) <= LAST_JOB_BYTES_LIMIT);
    kept
}

fn retained_job_result_bytes(result: &crate::jobs::JobResult) -> usize {
    std::mem::size_of_val(result)
        + result.failed.capacity() * std::mem::size_of::<crate::jobs::JobFailure>()
        + result
            .failed
            .iter()
            .map(|failure| failure.path.capacity() + failure.error.capacity())
            .sum::<usize>()
        + [&result.succeeded, &result.skipped, &result.unprocessed]
            .into_iter()
            .map(|paths| {
                paths.capacity() * std::mem::size_of::<PathBuf>()
                    + paths.iter().map(PathBuf::capacity).sum::<usize>()
            })
            .sum::<usize>()
}

pub fn run(path: PathBuf) -> Result<()> {
    run_with_options(path, RunOptions::default())
}

pub fn run_with_options(path: PathBuf, options: RunOptions) -> Result<()> {
    run_with_keymap(path, options, crate::keymap::Keymap::default())
}

pub fn run_with_keymap(
    path: PathBuf,
    options: RunOptions,
    keymap: crate::keymap::Keymap,
) -> Result<()> {
    let output = if options.print_cwd {
        TerminalOutput::Stderr
    } else {
        TerminalOutput::Stdout
    };
    let final_cwd = run_tui(path, output, keymap)?;
    if options.print_cwd {
        println!("{}", final_cwd.display());
    }
    Ok(())
}

fn run_tui(
    path: PathBuf,
    output: TerminalOutput,
    keymap: crate::keymap::Keymap,
) -> Result<PathBuf> {
    let _guard = TerminalGuard::enter(output)?;
    let backend = CrosstermBackend::new(output.writer());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;
    let mut app = App::new_async_with_output(path, output)?;
    let mut wait_for_input = crate::wakeup::TerminalWait::new();
    app.wake = wait_for_input.wake();
    if let Some(readers) = &app.readers {
        readers.directory.set_wake(app.wake.clone());
        readers.preview.set_wake(app.wake.clone());
    }
    app.set_inline_preview(terminal.size()?.width >= crate::ui::INLINE_PREVIEW_WIDTH);
    app.set_place_scope(
        std::env::var("TERSH_HOST_ALIAS").unwrap_or_else(|_| "local".into()),
        std::env::var("TERSH_HOST_ID").unwrap_or_else(|_| "local".into()),
    );
    match crate::places::Places::load_default() {
        Ok(mut places) => {
            places.enable_visit_batching();
            app.set_places(places);
        }
        Err(error) => {
            app.set_places(crate::places::Places::disabled());
            app.log(format!("places unavailable: {error:#}"));
        }
    }
    app.set_keymap(keymap);
    let mut updates = crate::update_prompt::StartupCheck::start_with_wake(app.wake.clone());
    let mut dirty = true;

    while !app.should_quit() {
        dirty |= updates.poll();
        // Give an already-queued cancel priority over accepting a finished
        // read-only check. No write may race ahead of a buffered cancellation.
        let before_transfer = app.mode() == Mode::CheckingTransfer && event::poll(Duration::ZERO)?;
        if !before_transfer {
            dirty |= app.poll_job();
        }
        if app.should_quit() {
            break;
        }
        dirty |= app.poll_readers();
        if let Err(error) = app.places.flush_if_due(Instant::now()) {
            app.place_error(format!("Place not saved: {error:#}"));
            dirty = true;
        }
        if dirty {
            terminal.draw(|frame| {
                let body = updates.draw_notice(frame);
                crate::ui::draw_in(frame, body, &app)
            })?;
            dirty = false;
        }
        if !before_transfer && let Some(wait) = app.next_wake(Instant::now(), updates.is_pending())
        {
            // A preview debounce or a deferred history save alone only needs
            // the terminal. Avoid a trip through the worker poller per key.
            let workers = updates.is_pending()
                || app.job_active()
                || app.readers.as_ref().is_some_and(AsyncReads::in_flight)
                || matches!(app.mode(), Mode::Log | Mode::LogSearch);
            let input = if workers {
                wait_for_input.poll(wait)?
            } else {
                event::poll(wait)?
            };
            if !input {
                continue;
            }
        }
        // Never wait to fill a batch. Repaint before consuming input for a
        // new mode, especially when a command has just raised a confirmation.
        const MAX_BATCH: usize = 32;
        let mut started = None;
        for index in 0..MAX_BATCH {
            match wait_for_input.read()? {
                Event::Key(key) if key.kind != event::KeyEventKind::Release => {
                    started.get_or_insert_with(Instant::now);
                    let frame = app.dispatch_key(key);
                    if let Some(text) = app.take_clipboard_text() {
                        crate::clipboard::write_clipboard(&mut output.writer(), &text)?;
                    }
                    dirty |= frame != KeyFrame::Unchanged;
                    if frame == KeyFrame::Boundary
                        || index + 1 == MAX_BATCH
                        || app.should_quit()
                        || started.is_some_and(|at| at.elapsed() >= Duration::from_millis(8))
                        || !wait_for_input.more_keys()?
                    {
                        break;
                    }
                }
                Event::Resize(width, _) => {
                    app.set_inline_preview(width >= crate::ui::INLINE_PREVIEW_WIDTH);
                    terminal.clear()?;
                    dirty = true;
                    break;
                }
                _ => break,
            }
        }
    }
    drop(terminal);
    drop(_guard);
    if let Err(error) = app.places.flush() {
        eprintln!("Tersh: recent directories were not saved: {error:#}");
    }
    updates.offer_on_exit();
    Ok(app.cwd().to_path_buf())
}

fn preview_cache_bytes(preview: &Preview) -> usize {
    // Include Vec/String capacity: thousands of empty lines still own
    // allocation space, even when the displayed payload is tiny.
    std::mem::size_of::<Preview>()
        + std::mem::size_of::<CachedPreview>()
        + preview.path.capacity()
        + preview.path.as_os_str().len()
        + preview.lines.capacity() * std::mem::size_of::<String>()
        + preview.lines.iter().map(String::capacity).sum::<usize>()
}

fn validate_editor_target(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("failed to inspect {}", crate::fs_core::display_path(path)))?;
    if !metadata.file_type().is_file() {
        anyhow::bail!("not a regular file");
    }
    let file = open_editor_target_no_follow(path)?;
    let metadata = file.metadata().with_context(|| {
        format!(
            "failed to inspect opened {}",
            crate::fs_core::display_path(path)
        )
    })?;
    if !metadata.file_type().is_file() {
        anyhow::bail!("not a regular file");
    }
    Ok(())
}

#[cfg(unix)]
fn open_editor_target_no_follow(path: &Path) -> Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;

    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .with_context(|| format!("failed to open {}", crate::fs_core::display_path(path)))
}

#[cfg(not(unix))]
fn open_editor_target_no_follow(path: &Path) -> Result<fs::File> {
    fs::File::open(path)
        .with_context(|| format!("failed to open {}", crate::fs_core::display_path(path)))
}

fn kind_rank(kind: FileKind) -> u8 {
    match kind {
        FileKind::Directory => 0,
        FileKind::Symlink => 1,
        FileKind::File => 2,
        FileKind::Other => 3,
    }
}

fn expand_path(input: &str) -> PathBuf {
    if input == "~" {
        return expand_user_home("~").unwrap_or_else(|| PathBuf::from(input));
    }
    if let Some(rest) = input.strip_prefix("~/") {
        return expand_user_home("~")
            .unwrap_or_else(|| PathBuf::from("~"))
            .join(rest);
    }
    if let Some((user, rest)) = input.split_once('/')
        && user.starts_with('~')
        && user.len() > 1
        && let Some(home) = expand_user_home(user)
    {
        return home.join(rest);
    }
    if input.starts_with('~')
        && input.len() > 1
        && let Some(home) = expand_user_home(input)
    {
        return home;
    }
    PathBuf::from(input)
}

#[cfg(unix)]
fn expand_user_home(user: &str) -> Option<PathBuf> {
    let name = user.strip_prefix('~')?;
    let (c_name, is_current) = if name.is_empty() {
        (None, true)
    } else {
        (Some(CString::new(name).ok()?), false)
    };

    // SAFETY: `libc::getpwuid` and `libc::getpwnam` return pointers that are valid until next call.
    unsafe {
        let entry = if is_current {
            libc::getpwuid(libc::geteuid())
        } else {
            libc::getpwnam(
                c_name
                    .as_ref()
                    .map_or(std::ptr::null(), |value| value.as_ptr()),
            )
        };
        if entry.is_null() {
            return None;
        }
        let home = CStr::from_ptr((*entry).pw_dir);
        Some(PathBuf::from(home.to_string_lossy().to_string()))
    }
}

#[cfg(not(unix))]
fn expand_user_home(user: &str) -> Option<PathBuf> {
    if user != "~" {
        return None;
    }
    std::env::var_os("HOME").map(PathBuf::from)
}

fn parse_command(input: String) -> Option<Vec<String>> {
    enum State {
        Normal,
        Single,
        Double,
    }
    let mut state = State::Normal;
    let mut args = Vec::new();
    let mut current = String::new();
    let mut arg_started = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        match state {
            State::Normal => match ch {
                '\'' => {
                    arg_started = true;
                    state = State::Single;
                }
                '"' => {
                    arg_started = true;
                    state = State::Double;
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        arg_started = true;
                        current.push(next);
                    }
                }
                c if c.is_whitespace() => {
                    if arg_started {
                        args.push(std::mem::take(&mut current));
                        arg_started = false;
                    }
                }
                c => {
                    arg_started = true;
                    current.push(c);
                }
            },
            State::Single => match ch {
                '\'' => state = State::Normal,
                _ => {
                    arg_started = true;
                    current.push(ch);
                }
            },
            State::Double => match ch {
                '"' => state = State::Normal,
                '\\' => {
                    if let Some(next) = chars.next() {
                        arg_started = true;
                        match next {
                            '\n' => current.push('\n'),
                            '"' | '\\' => current.push(next),
                            _ => {
                                current.push('\\');
                                current.push(next);
                            }
                        }
                    }
                }
                _ => {
                    arg_started = true;
                    current.push(ch);
                }
            },
        }
    }

    if arg_started {
        args.push(current);
    }

    match state {
        State::Normal if !args.is_empty() => Some(args),
        _ => None,
    }
}

fn editor_command_parts() -> Result<Vec<String>> {
    let Some(command) = std::env::var_os("VISUAL").or_else(|| std::env::var_os("EDITOR")) else {
        return Ok(vec!["nano".to_string()]);
    };
    let command = command.to_string_lossy().to_string();
    parse_command(command).ok_or_else(|| anyhow::anyhow!("invalid editor command"))
}

#[derive(Debug, Clone, Copy)]
enum TerminalOutput {
    Stdout,
    Stderr,
}

impl TerminalOutput {
    fn writer(self) -> Box<dyn Write> {
        match self {
            Self::Stdout => Box::new(io::stdout()),
            Self::Stderr => Box::new(io::stderr()),
        }
    }
}

struct TerminalGuard {
    output: TerminalOutput,
}

impl TerminalGuard {
    fn enter(output: TerminalOutput) -> Result<Self> {
        enable_raw_mode()?;
        if let Err(err) = execute!(output.writer(), EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(err.into());
        }
        Ok(Self { output })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(self.output.writer(), LeaveAlternateScreen);
    }
}

struct TerminalSuspension {
    output: TerminalOutput,
    restored: bool,
}

impl TerminalSuspension {
    fn suspend(output: TerminalOutput) -> Result<Self> {
        execute!(output.writer(), LeaveAlternateScreen)?;
        if let Err(err) = disable_raw_mode() {
            let _ = execute!(output.writer(), EnterAlternateScreen);
            return Err(err.into());
        }
        Ok(Self {
            output,
            restored: false,
        })
    }

    fn restore(&mut self) -> Result<()> {
        enable_raw_mode()?;
        if let Err(err) = execute!(self.output.writer(), EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(err.into());
        }
        self.restored = true;
        Ok(())
    }
}

impl Drop for TerminalSuspension {
    fn drop(&mut self) {
        if !self.restored && enable_raw_mode().is_ok() {
            let _ = execute!(self.output.writer(), EnterAlternateScreen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom, Write};

    #[test]
    fn idle_files_and_paused_logs_do_not_require_periodic_wakeups() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("app.log"), "line").unwrap();
        let mut app = App::new_async(root.path().into()).unwrap();
        let now = Instant::now();
        assert!(app.next_wake(now, false).unwrap() <= Duration::from_millis(20));
        assert!(
            app.next_wake(now + Duration::from_secs(5), false).unwrap()
                >= Duration::from_millis(50),
            "blocked reads must not force continuous high frequency polling"
        );
        settle_async(&mut app);
        assert_eq!(app.next_wake(Instant::now(), false), None);
        assert!(app.next_wake(Instant::now(), true).is_some());
        app.handle_command(Command::OpenLog);
        assert!(app.next_wake(Instant::now(), false).is_some());
        app.handle_command(Command::ToggleLogPause);
        // An immediately paused initial open still returns its first snapshot.
        let deadline = Instant::now() + Duration::from_secs(2);
        while app.log_snapshot().is_none() {
            assert!(Instant::now() < deadline);
            assert!(app.next_wake(Instant::now(), false).is_some());
            app.poll_readers();
            std::thread::yield_now();
        }
        assert_eq!(app.next_wake(Instant::now(), false), None);
        app.handle_command(Command::ToggleLogPause);
        assert_eq!(app.next_wake(Instant::now(), false), Some(Duration::ZERO));
    }

    #[test]
    fn hidden_inline_previews_defer_io_until_open_or_resize() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a.txt"), "original").unwrap();
        fs::write(root.path().join("b.txt"), "second").unwrap();
        let requests = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker = requests.clone();
        let readers = AsyncReads::with_handlers(read_directory, move |request| {
            worker.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            read_preview(request)
        })
        .unwrap();
        let mut app =
            App::new_async_with_readers(root.path().into(), TerminalOutput::Stdout, readers)
                .unwrap();
        app.set_inline_preview(false);
        settle_async(&mut app);
        app.handle_command(Command::Down);
        settle_async(&mut app);
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 0);
        app.handle_command(Command::Open);
        settle_async(&mut app);
        assert!(app.preview().lines[0].contains("second"));
        app.handle_command(Command::Cancel);
        app.handle_command(Command::Up);
        settle_async(&mut app);
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 1);
        app.set_inline_preview(true);
        settle_async(&mut app);
        assert!(app.preview().lines[0].contains("original"));
        assert_eq!(requests.load(std::sync::atomic::Ordering::Relaxed), 2);
    }

    #[test]
    fn preview_hash_covers_bytes_after_first_four_kib() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("body.txt");
        let body = vec![b'a'; 8 * 1024];
        fs::write(&path, body).unwrap();
        let fingerprint = || {
            PreviewSource::read(&path, false, None)
                .unwrap()
                .signature()
                .unwrap()
        };
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        let first = fingerprint();

        let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.seek(SeekFrom::Start(5 * 1024)).unwrap();
        file.write_all(b"b").unwrap();

        file.set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert_ne!(first, fingerprint());
    }

    #[test]
    fn preview_cache_retains_multiple_recent_entries() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "a").unwrap();
        fs::write(dir.path().join("b.txt"), "b").unwrap();
        fs::write(dir.path().join("c.txt"), "c").unwrap();
        let mut app = App::new(dir.path().to_path_buf()).unwrap();

        app.handle_command(Command::Down);
        app.handle_command(Command::Down);

        assert!(app.preview_cache.len() >= 2);
    }

    #[test]
    fn preview_cache_replaces_stale_entry_for_same_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, "a").unwrap();
        let mut app = App::new(dir.path().to_path_buf()).unwrap();
        let cached_path = app.cwd().join("a.txt");

        fs::write(&path, "b").unwrap();
        app.handle_command(Command::Refresh);

        assert_eq!(
            app.preview_cache
                .iter()
                .filter(|cache| cache.path == cached_path)
                .count(),
            1
        );
        assert!(app.preview.lines.iter().any(|line| line.contains("b")));
    }

    #[test]
    fn cache_budget_accounts_for_capacity_of_many_short_lines() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("lines.txt"), "\n".repeat(20_000)).unwrap();
        let app = App::new(dir.path().into()).unwrap();
        assert!(app.preview.lines.len() >= 20_000);
        let allocated = app.preview.lines.capacity() * std::mem::size_of::<String>()
            + app
                .preview
                .lines
                .iter()
                .map(String::capacity)
                .sum::<usize>();
        assert!(preview_cache_bytes(app.preview()) >= allocated);
        assert!(allocated <= PREVIEW_CACHE_ENTRY_BYTES_LIMIT || app.preview_cache.is_empty());
    }

    #[test]
    fn preview_cache_enforces_lru_limit() {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..(PREVIEW_CACHE_LIMIT + 5) {
            fs::write(dir.path().join(format!("item-{index:02}.txt")), "x").unwrap();
        }
        let mut app = App::new(dir.path().to_path_buf()).unwrap();

        for _ in 0..(PREVIEW_CACHE_LIMIT + 4) {
            app.handle_command(Command::Down);
        }

        assert_eq!(app.preview_cache.len(), PREVIEW_CACHE_LIMIT);
        let newest_cached = format!("item-{:02}.txt", PREVIEW_CACHE_LIMIT + 4);
        assert!(!app.preview_cache.iter().any(|cache| {
            cache
                .path
                .file_name()
                .is_some_and(|name| name == "item-00.txt")
        }));
        assert!(app.preview_cache.iter().any(|cache| {
            cache
                .path
                .file_name()
                .is_some_and(|name| name == newest_cached.as_str())
        }));
    }

    #[test]
    fn parse_command_rejects_unclosed_quotes() {
        assert_eq!(parse_command("\"vim".to_string()), None);
    }

    #[test]
    fn parse_command_preserves_empty_quoted_arguments() {
        assert_eq!(
            parse_command("emacsclient -a \"\"".to_string()),
            Some(vec![
                "emacsclient".to_string(),
                "-a".to_string(),
                String::new()
            ])
        );
    }

    #[cfg(unix)]
    #[test]
    fn expand_path_supports_named_user_without_trailing_slash() {
        let home = expand_user_home("~").unwrap();
        let user = unsafe {
            let entry = libc::getpwuid(libc::geteuid());
            assert!(!entry.is_null());
            CStr::from_ptr((*entry).pw_name)
                .to_string_lossy()
                .to_string()
        };

        assert_eq!(expand_path(&format!("~{user}")), home);
    }

    fn settle_async(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while app.directory_loading() || app.preview_loading() || app.trash_loading() {
            assert!(
                Instant::now() < deadline,
                "asynchronous readers did not settle"
            );
            app.poll_readers();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn async_goto(app: &mut App, path: &Path) {
        app.handle_command(Command::OpenGoto);
        for ch in path.to_str().unwrap().chars() {
            app.handle_command(Command::Input(ch));
        }
        app.handle_command(Command::Submit);
    }

    #[test]
    fn slow_initial_read_is_on_worker_and_dropping_app_does_not_wait() {
        let root = tempfile::tempdir().unwrap();
        let (started, observed) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let readers = AsyncReads::with_handlers(
            move |request| {
                started.send(std::thread::current().id()).unwrap();
                blocked.recv().unwrap();
                read_directory(request)
            },
            read_preview,
        )
        .unwrap();
        let mut app =
            App::new_async_with_readers(root.path().into(), TerminalOutput::Stdout, readers)
                .unwrap();
        let worker = observed.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_ne!(worker, std::thread::current().id());
        app.handle_command(Command::OpenHelp);
        assert_eq!(app.mode(), Mode::Help);
        let started = Instant::now();
        drop(app);
        let elapsed = started.elapsed();
        release.send(()).unwrap();
        assert!(
            elapsed < Duration::from_millis(50),
            "drop waited for a blocked directory read"
        );
    }

    #[test]
    fn stale_directory_result_cannot_overwrite_newer_navigation() {
        let root = tempfile::tempdir().unwrap();
        let slow = root.path().join("slow");
        let latest = root.path().join("latest");
        fs::create_dir(&slow).unwrap();
        fs::create_dir(&latest).unwrap();
        fs::write(slow.join("old-row"), "old").unwrap();
        fs::write(latest.join("new-row"), "new").unwrap();
        let (entered, observed) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let readers = AsyncReads::with_handlers(
            move |request| {
                if matches!(
                    &request,
                    DirectoryRead::Location {
                        goto_input: Some(_),
                        ..
                    }
                ) {
                    entered.send(()).unwrap();
                    blocked.recv().unwrap();
                }
                read_directory(request)
            },
            read_preview,
        )
        .unwrap();
        let mut app =
            App::new_async_with_readers(root.path().into(), TerminalOutput::Stdout, readers)
                .unwrap();
        settle_async(&mut app);
        async_goto(&mut app, &slow);
        observed.recv_timeout(Duration::from_secs(2)).unwrap();
        async_goto(&mut app, &latest);
        release.send(()).unwrap();
        observed.recv_timeout(Duration::from_secs(2)).unwrap();
        app.poll_readers();
        assert!(app.directory_loading());
        assert_ne!(app.cwd(), slow.canonicalize().unwrap());
        assert!(app.entries().is_empty());
        release.send(()).unwrap();
        settle_async(&mut app);
        assert_eq!(app.cwd(), latest.canonicalize().unwrap());
        assert_eq!(app.entries()[0].name, "new-row");
    }

    #[test]
    fn stale_preview_is_discarded_and_fast_selection_is_debounced() {
        let root = tempfile::tempdir().unwrap();
        for name in ["a", "b", "c", "d"] {
            fs::write(root.path().join(name), name).unwrap();
        }
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_worker = seen.clone();
        let (entered, observed) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let readers = AsyncReads::with_handlers(read_directory, move |request| {
            let name = request
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_string();
            seen_worker.lock().unwrap().push(name.clone());
            if name == "b" || name == "d" {
                entered.send(name).unwrap();
                blocked.recv().unwrap();
            }
            read_preview(request)
        })
        .unwrap();
        let mut app =
            App::new_async_with_readers(root.path().into(), TerminalOutput::Stdout, readers)
                .unwrap();
        settle_async(&mut app);
        app.handle_command(Command::Down);
        std::thread::sleep(PREVIEW_SETTLE + Duration::from_millis(5));
        app.poll_readers();
        assert_eq!(observed.recv_timeout(Duration::from_secs(2)).unwrap(), "b");
        app.handle_command(Command::Down);
        app.handle_command(Command::Down);
        app.poll_readers();
        assert!(seen.lock().unwrap().iter().all(|name| name != "c"));
        std::thread::sleep(PREVIEW_SETTLE + Duration::from_millis(5));
        app.poll_readers();
        release.send(()).unwrap();
        assert_eq!(observed.recv_timeout(Duration::from_secs(2)).unwrap(), "d");
        app.poll_readers();
        assert_eq!(app.preview.path.file_name().unwrap(), "d");
        assert!(app.preview_loading());
        release.send(()).unwrap();
        settle_async(&mut app);
        assert!(app.preview.lines.iter().any(|line| line.contains('d')));
        assert_eq!(*seen.lock().unwrap(), ["a", "b", "d"]);
    }

    #[test]
    fn slow_trash_scan_keeps_input_available_and_publishes_on_poll() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("file"), "file").unwrap();
        let (entered, observed) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let readers = AsyncReads::with_handlers(
            move |request| {
                if matches!(request, DirectoryRead::Trash(_)) {
                    entered.send(()).unwrap();
                    blocked.recv().unwrap();
                }
                read_directory(request)
            },
            read_preview,
        )
        .unwrap();
        let mut app =
            App::new_async_with_readers(root.path().into(), TerminalOutput::Stdout, readers)
                .unwrap();
        settle_async(&mut app);
        app.handle_command(Command::OpenTrash);
        observed.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(app.trash_loading());
        app.handle_command(Command::OpenHelp);
        assert_eq!(app.mode(), Mode::Help);
        release.send(()).unwrap();
        settle_async(&mut app);
        assert!(!app.trash_loading());
    }

    #[test]
    fn directory_cursor_memory_is_bounded() {
        let mut app = App::for_test();
        for index in 0..(DIRECTORY_MEMORY_LIMIT + 10) {
            app.cwd = PathBuf::from(format!("/synthetic/{index}"));
            app.remember_cursor();
        }
        assert_eq!(app.directory_memory.len(), DIRECTORY_MEMORY_LIMIT);
        assert!(app.remembered_focus(Path::new("/synthetic/0")).is_none());
    }

    #[test]
    fn editing_pending_goto_keeps_new_input_and_cancels_old_destination() {
        let root = tempfile::tempdir().unwrap();
        let child = root.path().join("child");
        fs::create_dir(&child).unwrap();
        let (entered, observed) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let readers = AsyncReads::with_handlers(
            move |request| {
                if matches!(
                    &request,
                    DirectoryRead::Location {
                        goto_input: Some(_),
                        ..
                    }
                ) {
                    entered.send(()).unwrap();
                    blocked.recv().unwrap();
                }
                read_directory(request)
            },
            read_preview,
        )
        .unwrap();
        let mut app =
            App::new_async_with_readers(root.path().into(), TerminalOutput::Stdout, readers)
                .unwrap();
        settle_async(&mut app);
        async_goto(&mut app, &child);
        observed.recv_timeout(Duration::from_secs(2)).unwrap();
        app.handle_command(Command::Input('x'));
        let typed = app.input().to_owned();
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_millis(100);
        while Instant::now() < deadline {
            app.poll_readers();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(app.cwd(), root.path().canonicalize().unwrap());
        assert_eq!(app.mode(), Mode::Goto);
        assert_eq!(app.input(), typed);
    }

    #[test]
    fn repeated_log_open_close_reuses_one_worker_during_blocked_reads() {
        use std::sync::{
            Arc, Condvar, Mutex,
            atomic::{AtomicUsize, Ordering},
        };
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("slow.log");
        fs::write(&path, "line\n").unwrap();
        fs::write(root.path().join("latest.log"), "latest-only\n").unwrap();
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let started = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let factories = Arc::new(AtomicUsize::new(0));
        let mut app = App::new(path).unwrap();
        for _ in 0..12 {
            {
                let gate = gate.clone();
                let started = started.clone();
                let active = active.clone();
                let peak = peak.clone();
                let factories = factories.clone();
                app.open_log_with(move |path| {
                    factories.fetch_add(1, Ordering::SeqCst);
                    crate::log_session::LogSession::new_with_opener(path, move |path| {
                        let count = active.fetch_add(1, Ordering::SeqCst) + 1;
                        peak.fetch_max(count, Ordering::SeqCst);
                        started.fetch_add(1, Ordering::SeqCst);
                        let (lock, ready) = &*gate;
                        let mut released = lock.lock().unwrap();
                        while !*released {
                            released = ready.wait(released).unwrap();
                        }
                        active.fetch_sub(1, Ordering::SeqCst);
                        crate::log_reader::LogReader::open(path)
                    })
                });
            }
            let deadline = Instant::now() + Duration::from_secs(2);
            while started.load(Ordering::SeqCst) < factories.load(Ordering::SeqCst) {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            app.handle_command(Command::Cancel);
            assert!(app.log_snapshot().is_none());
        }
        let created = factories.load(Ordering::SeqCst);
        let concurrent = peak.load(Ordering::SeqCst);
        app.cursor = app
            .entries
            .iter()
            .position(|entry| entry.name == "latest.log")
            .unwrap();
        app.open_log_with(|_| panic!("reopening must reuse the existing worker"));
        assert!(app.log_snapshot().is_none());
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        let deadline = Instant::now() + Duration::from_secs(2);
        while app.log_snapshot().is_none() {
            assert!(Instant::now() < deadline);
            app.poll_readers();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(app.log_snapshot().unwrap().lines, ["latest-only"]);
        app.handle_command(Command::Cancel);
        for _ in 0..100 {
            assert!(!app.poll_readers(), "inactive log session published data");
        }
        assert!(app.log_snapshot().is_none());
        assert_eq!(
            created, 1,
            "one App created {created} log workers across 12 open/close cycles; peak readers={concurrent}"
        );
        assert_eq!(concurrent, 1);
    }

    #[test]
    fn completed_app_job_bounds_legacy_details_but_keeps_exact_history_counts() {
        let root = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        for index in 0..300 {
            fs::write(
                root.path()
                    .join(format!("item-{index:04}-{}.txt", "x".repeat(160))),
                "before",
            )
            .unwrap();
        }
        let mut app = App::new(root.path().into()).unwrap();
        app.handle_command(Command::SelectAll);
        app.handle_command(Command::CopyTo);
        for ch in destination.path().to_str().unwrap().chars() {
            app.handle_command(Command::Input(ch));
        }
        for entry in app.entries() {
            fs::write(&entry.path, "changed-before-submitting").unwrap();
        }
        app.handle_command(Command::Submit);
        let deadline = Instant::now() + Duration::from_secs(3);
        while app.job_active() {
            assert!(Instant::now() < deadline);
            app.poll_job();
            std::thread::sleep(Duration::from_millis(2));
        }
        let result = app.last_job().unwrap();
        assert!(
            retained_job_result_bytes(result) <= LAST_JOB_BYTES_LIMIT,
            "compatibility last_job retained {} bytes beyond {} byte detail budget",
            retained_job_result_bytes(result),
            LAST_JOB_BYTES_LIMIT
        );
        assert_eq!(app.selected_job().unwrap().counts.failed, 300);
        assert_eq!(app.selected_job().unwrap().counts.total, 300);
        assert!(result.failed.len() < 300);
        assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 0);
    }
}
