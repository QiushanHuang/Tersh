use anyhow::{Context, Result, anyhow, bail};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteDecision {
    MovedToTrash { from: PathBuf, to: PathBuf },
}

/// The observer is called at recursive boundaries and after at most 128 KiB.
/// Returning an error aborts the current root copy and removes its incomplete output.
pub fn copy_path_cancellable(
    source: &Path,
    target: &Path,
    replace: bool,
    observer: &mut dyn FnMut(&Path, u64) -> Result<()>,
) -> Result<()> {
    // Public callers approve only the item present when they request the copy.
    let expected_source = capture_path_identity(source)?;
    let approved_target = if replace {
        match fs::symlink_metadata(target) {
            Ok(metadata) => Some(FileIdentity::from_metadata(&metadata)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => {
                return Err(err).with_context(|| format!("failed to inspect {}", target.display()));
            }
        }
    } else {
        None
    };
    // Only the standalone API may create missing parent directories. Job
    // destinations and recursive parents were explicitly checked already.
    // Recreating a vanished parent there would bypass the user's choice.
    if approved_target.is_none() && (expected_source.is_file || expected_source.is_symlink) {
        observer(source, 0)?;
        ensure_path_identity(source, &expected_source)?;
        create_parent_dir(target)?;
    }
    copy_checked(
        source,
        target,
        &expected_source,
        approved_target.as_ref(),
        observer,
    )
}

pub fn copy_path(source: &Path, target: &Path, replace: bool) -> Result<()> {
    copy_path_cancellable(source, target, replace, &mut |_, _| Ok(()))
}

/// The caller supplies the observed source and the exact object, if any,
/// whose replacement the user approved. A new conflict cannot inherit consent.
pub(crate) fn copy_checked(
    source: &Path,
    target: &Path,
    expected_source: &FileIdentity,
    approved_target: Option<&FileIdentity>,
    observer: &mut dyn FnMut(&Path, u64) -> Result<()>,
) -> Result<()> {
    observer(source, 0)?;
    if let Some(approved) = approved_target {
        ensure_path_identity(target, approved)?;
        if approved.is_dir {
            bail!("refusing to replace directory: {}", target.display());
        }
        #[cfg(unix)]
        let same_file = expected_source.same_path_object(approved);
        #[cfg(not(unix))]
        let same_file = source == target;
        if same_file {
            bail!(
                "source and destination are the same file: {}",
                target.display()
            );
        }
        return replace_path(source, target, expected_source, approved, observer);
    }
    if path_exists_no_follow(target)? {
        bail!("target already exists: {}", target.display());
    }
    copy_path_no_replace(source, target, Some(expected_source), observer)?;
    Ok(())
}

// Keep only names relative to their parent and the identity of each created
// object, for the lifetime of one top-level copy. A directory is not proof
// of ownership of arbitrary entries that later appear below it.
type CopiedChild = (std::ffi::OsString, CopyOutput);
struct CopyOutput {
    identity: FileIdentity,
    children: Vec<CopiedChild>,
}

impl CopyOutput {
    fn new(identity: FileIdentity) -> Self {
        Self {
            identity,
            children: Vec::new(),
        }
    }

    // A directory can acquire an extra entry before its final metadata is
    // captured. Match both the entry count and the identities before using
    // this tree to replace an existing file. This pass is still cancellable.
    fn verify_staging(&self, path: &Path, cancel: &mut dyn FnMut() -> Result<()>) -> Result<()> {
        ensure_path_identity(path, &self.identity)?;
        if !self.identity.is_dir {
            return Ok(());
        }
        let mut count = 0;
        for entry in fs::read_dir(path)? {
            entry?;
            count += 1;
            if count > self.children.len() {
                break;
            }
            if count % 128 == 0 {
                cancel()?;
            }
        }
        if count != self.children.len() {
            bail!("staging directory changed during copy: {}", path.display());
        }
        for (name, child) in &self.children {
            cancel()?;
            child.verify_staging(&path.join(name), cancel)?;
        }
        ensure_path_identity(path, &self.identity)
    }
}

// Return the identity of the output we actually created. Reopening a staging
// path to establish ownership could silently adopt a concurrent replacement.
fn copy_path_no_replace(
    source: &Path,
    target: &Path,
    expected: Option<&FileIdentity>,
    observer: &mut dyn FnMut(&Path, u64) -> Result<()>,
) -> Result<CopyOutput> {
    observer(source, 0)?;
    let metadata = fs::symlink_metadata(source)
        .with_context(|| format!("failed to inspect {}", source.display()))?;
    let identity = FileIdentity::from_metadata(&metadata);
    if expected.is_some_and(|expected| &identity != expected) {
        bail!("source changed during operation: {}", source.display());
    }
    if metadata.is_dir() {
        reject_copy_into_self(source, target)?;
    }
    if metadata.file_type().is_symlink() {
        ensure_path_identity(source, &identity)?;
        let link_target = fs::read_link(source)
            .with_context(|| format!("failed to read symlink {}", source.display()))?;
        ensure_path_identity(source, &identity)?;
        let is_dir = symlink_target_is_dir_for_creation(source, &link_target)?;
        create_symlink(&link_target, target, is_dir)?;
        let created = capture_path_identity(target)?;
        if !created.is_symlink || fs::read_link(target)? != link_target {
            bail!("output changed during copy: {}", target.display());
        }
        Ok(CopyOutput::new(created))
    } else if metadata.is_dir() {
        copy_dir_recursive(source, target, &metadata, &identity, observer)
    } else if metadata.is_file() {
        copy_regular_file(source, target, &metadata, &identity, observer).map(CopyOutput::new)
    } else {
        bail!("unsupported file type: {}", source.display());
    }
}

fn replace_path(
    source: &Path,
    target: &Path,
    expected_source: &FileIdentity,
    approved_target: &FileIdentity,
    observer: &mut dyn FnMut(&Path, u64) -> Result<()>,
) -> Result<()> {
    let temp = temp_sibling_path(target)?;
    // Failed copies already clean only their own output. A second unconditional
    // cleanup here could remove an unrelated replacement at the staging path.
    let staging = copy_path_no_replace(source, &temp, Some(expected_source), observer)?;
    let staged: Result<PathBuf> = (|| {
        observer(source, 0)?;
        let backup = temp_sibling_path(target)?;
        staging.verify_staging(&temp, &mut || observer(source, 0))?;
        ensure_path_identity(source, expected_source)?;
        ensure_path_identity(target, approved_target)?;
        Ok(backup)
    })();
    let backup = staged.inspect_err(|_| {
        remove_copy_output_if_identity_matches(&temp, &staging);
    })?;
    install_replacement(target, approved_target, &temp, &staging, &backup)
}

// Commit is one non-cancellable section. Keep the old target until the new
// complete copy is installed, with a no-clobber rollback if installation fails.
fn install_replacement(
    target: &Path,
    approved_target: &FileIdentity,
    temp: &Path,
    staging: &CopyOutput,
    backup: &Path,
) -> Result<()> {
    if let Err(err) = rename_no_replace(target, backup) {
        remove_copy_output_if_identity_matches(temp, staging);
        return Err(err).context("failed to preserve replacement target");
    }
    // Verify what the rename actually preserved. A swap in the narrow window
    // after the last stat must be rolled back, not installed over or removed.
    let install = ensure_path_identity(backup, approved_target)
        .and_then(|()| ensure_path_identity(temp, &staging.identity))
        .and_then(|()| rename_no_replace(temp, target).map_err(Into::into));
    if let Err(err) = install {
        let rollback = rename_no_replace(backup, target);
        remove_copy_output_if_identity_matches(temp, staging);
        return match rollback {
            Ok(()) => Err(err).context("failed to install replacement; original restored"),
            Err(rollback) => Err(anyhow!(
                "failed to install replacement: {err}; original retained at {} (rollback: {rollback})",
                backup.display()
            )),
        };
    }
    ensure_path_identity(target, &staging.identity)
        .and_then(|()| ensure_path_identity(backup, approved_target))
        .and_then(|()| fs::remove_file(backup).map_err(Into::into))
        .with_context(|| {
            format!(
                "replacement installed; failed to remove old backup {}",
                backup.display()
            )
        })?;
    Ok(())
}

pub fn rename_path(source: &Path, target: &Path) -> Result<()> {
    if path_exists_no_follow(target)? {
        bail!("target already exists: {}", target.display());
    }
    rename_no_replace(source, target).with_context(|| {
        format!(
            "failed to rename {} to {}",
            source.display(),
            target.display()
        )
    })
}

pub fn trash_path(path: &Path, work_root: &Path) -> Result<DeleteDecision> {
    crate::trash::trash_path(path, work_root)
}

pub(crate) fn prepare_trash_dir(work_root: &Path) -> Result<PathBuf> {
    let trash_dir = work_root.join(".tersh-trash");
    match fs::symlink_metadata(&trash_dir) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                bail!("refusing to use symlinked .tersh-trash");
            }
            if !metadata.is_dir() {
                bail!(".tersh-trash exists and is not a directory");
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&trash_dir)
                .with_context(|| format!("failed to create trash {}", trash_dir.display()))?;
        }
        Err(err) => {
            return Err(err)
                .with_context(|| format!("failed to inspect trash {}", trash_dir.display()));
        }
    }
    let metadata = fs::symlink_metadata(&trash_dir)
        .with_context(|| format!("failed to inspect trash {}", trash_dir.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        bail!("refusing to use unsafe .tersh-trash");
    }
    Ok(trash_dir)
}

pub fn permanent_delete(path: &Path, work_root: &Path) -> Result<()> {
    let guarded = guard_delete_target(path, work_root)?;
    ensure_path_identity(path, &guarded.identity)?;
    if guarded.identity.is_dir && !guarded.identity.is_symlink {
        fs::remove_dir_all(path)
            .with_context(|| format!("failed to delete directory {}", path.display()))
    } else {
        fs::remove_file(path).with_context(|| format!("failed to delete {}", path.display()))
    }
}

pub fn destination_for_paste(source: &Path, target_dir: &Path) -> Result<PathBuf> {
    let name = source
        .file_name()
        .ok_or_else(|| anyhow!("cannot paste path without file name: {}", source.display()))?;
    Ok(target_dir.join(name))
}

pub fn validate_file_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("file name cannot be empty");
    }
    if name.chars().any(char::is_control) {
        bail!("file name must not contain control characters");
    }
    let path = Path::new(name);
    if path.is_absolute() {
        bail!("file name must not be an absolute path");
    }
    let mut components = path.components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => bail!("file name must be a single path component"),
    }
}

fn copy_regular_file(
    source: &Path,
    target: &Path,
    metadata: &fs::Metadata,
    identity: &FileIdentity,
    observer: &mut dyn FnMut(&Path, u64) -> Result<()>,
) -> Result<FileIdentity> {
    // The caller has just checked the no-follow metadata. Validate the
    // opened descriptor itself before creating any output.
    let mut input = open_regular_source(source)
        .with_context(|| format!("failed to open {}", source.display()))?;
    let opened_metadata = input
        .metadata()
        .with_context(|| format!("failed to inspect opened {}", source.display()))?;
    if FileIdentity::from_metadata(&opened_metadata) != *identity {
        bail!("source changed during copy: {}", source.display());
    }
    let mut output_options = OpenOptions::new();
    output_options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        output_options.mode(metadata.permissions().mode() & 0o7777);
    }
    let mut output = output_options
        .open(target)
        .with_context(|| format!("failed to create {}", target.display()))?;
    let copied = (|| {
        // Small files do not need a zeroed 128 KiB buffer each. Some
        // pseudo-files report zero length but still yield data, so always
        // read until EOF and keep the same maximum cancellation interval.
        let mut buffer = vec![0_u8; metadata.len().clamp(4 * 1024, 128 * 1024) as usize];
        loop {
            observer(source, 0)?;
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            output.write_all(&buffer[..count])?;
            observer(source, count as u64)?;
        }
        ensure_path_identity(source, identity)?;
        output.set_permissions(metadata.permissions()).ok();
        let completed = FileIdentity::from_metadata(&output.metadata()?);
        ensure_path_identity(target, &completed)?;
        Ok(completed)
    })();
    if copied.is_err()
        && let Ok(partial) = output.metadata()
    {
        // Pin the descriptor until cleanup finishes. The name may no longer
        // refer to our file, even if another file has the same size.
        let created = CopyOutput::new(FileIdentity::from_metadata(&partial));
        remove_copy_output_if_identity_matches(target, &created);
    }
    copied
}

fn copy_dir_recursive(
    source: &Path,
    target: &Path,
    metadata: &fs::Metadata,
    identity: &FileIdentity,
    observer: &mut dyn FnMut(&Path, u64) -> Result<()>,
) -> Result<CopyOutput> {
    fs::create_dir(target)
        .with_context(|| format!("failed to create directory {}", target.display()))?;
    let mut output = CopyOutput::new(capture_path_identity(target)?);
    if !output.identity.is_dir {
        bail!("output changed during copy: {}", target.display());
    }
    let result = (|| {
        ensure_path_identity(source, identity)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let child_source = entry.path();
            let name = entry.file_name();
            let child_target = target.join(&name);
            observer(source, 0)?;
            ensure_same_object(source, identity)?;
            ensure_same_object(target, &output.identity)?;
            let child = copy_path_no_replace(&child_source, &child_target, None, observer)?;
            output.children.push((name, child));
        }
        ensure_path_identity(source, identity)?;
        let completed = capture_path_identity(target)?;
        if !output.identity.same_path_object(&completed) {
            bail!("output changed during copy: {}", target.display());
        }
        fs::set_permissions(target, metadata.permissions()).ok();
        output.identity = completed;
        Ok(())
    })();
    result.inspect_err(|_| remove_copy_output_if_identity_matches(target, &output))?;
    Ok(output)
}

fn create_parent_dir(target: &Path) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create parent {}", parent.display()))?;
    }
    Ok(())
}

fn reject_copy_into_self(source: &Path, target: &Path) -> Result<()> {
    let source = source.canonicalize()?;
    let target_parent = target
        .parent()
        .ok_or_else(|| anyhow!("target has no parent: {}", target.display()))?
        .canonicalize()?;
    let target_name = target
        .file_name()
        .ok_or_else(|| anyhow!("target has no file name: {}", target.display()))?;
    let target = target_parent.join(target_name);
    if target.starts_with(&source) {
        bail!("refusing to copy directory inside itself");
    }
    Ok(())
}

pub(crate) fn path_exists_no_follow(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err).with_context(|| format!("failed to inspect {}", path.display())),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileIdentity {
    is_dir: bool,
    is_file: bool,
    is_symlink: bool,
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl FileIdentity {
    pub(crate) fn from_metadata(metadata: &fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        Self {
            is_dir: metadata.is_dir(),
            is_file: metadata.is_file(),
            is_symlink: metadata.file_type().is_symlink(),
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            dev: metadata.dev(),
            #[cfg(unix)]
            ino: metadata.ino(),
        }
    }

    #[cfg(unix)]
    pub(crate) fn from_mark(item: crate::listing::MarkMetadata) -> Option<Self> {
        use crate::fs_core::FileKind;
        let (dev, ino) = item.identity?;
        Some(Self {
            is_dir: item.kind == FileKind::Directory,
            is_file: item.kind == FileKind::File,
            is_symlink: item.kind == FileKind::Symlink,
            len: item.size,
            modified: item.modified,
            dev,
            ino,
        })
    }

    #[cfg(not(unix))]
    pub(crate) fn from_mark(_item: crate::listing::MarkMetadata) -> Option<Self> {
        None
    }

    fn same_path_object(&self, other: &Self) -> bool {
        let same_kind = self.is_dir == other.is_dir
            && self.is_file == other.is_file
            && self.is_symlink == other.is_symlink;
        #[cfg(unix)]
        {
            same_kind && self.dev == other.dev && self.ino == other.ino
        }
        #[cfg(not(unix))]
        {
            same_kind
        }
    }
}

pub(crate) fn capture_path_identity(path: &Path) -> Result<FileIdentity> {
    fs::symlink_metadata(path)
        .map(|metadata| FileIdentity::from_metadata(&metadata))
        .with_context(|| format!("failed to inspect {}", path.display()))
}

pub(crate) fn ensure_path_identity(path: &Path, expected: &FileIdentity) -> Result<()> {
    let actual = capture_path_identity(path)?;
    if &actual != expected {
        bail!("path changed during operation: {}", path.display());
    }
    Ok(())
}

pub(crate) fn ensure_same_object(path: &Path, expected: &FileIdentity) -> Result<()> {
    let actual = capture_path_identity(path)?;
    if !expected.same_path_object(&actual) {
        bail!("path changed during operation: {}", path.display());
    }
    Ok(())
}

/// Cancellation of a directory deletion can leave a partially deleted tree.
/// Symlinks are removed as links and never traversed.
pub fn permanent_delete_cancellable(
    path: &Path,
    work_root: &Path,
    observer: &mut dyn FnMut(&Path, u64) -> Result<()>,
) -> Result<()> {
    let guarded = guard_delete_target(path, work_root)?;
    ensure_path_identity(path, &guarded.identity)?;
    #[cfg(unix)]
    {
        delete_unix_cancellable(path, &guarded.identity, observer, None)
    }
    #[cfg(not(unix))]
    {
        delete_recursive_cancellable(path, observer)
    }
}

#[cfg(not(unix))]
fn delete_recursive_cancellable(
    path: &Path,
    observer: &mut dyn FnMut(&Path, u64) -> Result<()>,
) -> Result<()> {
    observer(path, 0)?;
    let metadata = fs::symlink_metadata(path)?;
    let identity = FileIdentity::from_metadata(&metadata);
    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        ensure_path_identity(path, &identity)?;
        for child in fs::read_dir(path)? {
            observer(path, 0)?;
            ensure_same_object(path, &identity)?;
            delete_recursive_cancellable(&child?.path(), observer)?;
        }
        observer(path, 0)?;
        ensure_same_object(path, &identity)?;
        fs::remove_dir(path)?;
    } else {
        ensure_path_identity(path, &identity)?;
        fs::remove_file(path)?;
    }
    Ok(())
}

// Pin each directory by descriptor. Path-based recursion can traverse an
// unrelated directory if another process swaps an ancestor for a symlink.
#[cfg(unix)]
fn delete_unix_cancellable(
    path: &Path,
    identity: &FileIdentity,
    observer: &mut dyn FnMut(&Path, u64) -> Result<()>,
    cleanup: Option<&[CopiedChild]>,
) -> Result<()> {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("delete target has no parent"))?;
    let parent_identity = capture_path_identity(parent)?;
    let parent_handle = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(parent)?;
    if FileIdentity::from_metadata(&parent_handle.metadata()?) != parent_identity {
        bail!("delete parent changed while opening");
    }
    let name = cstring_path(Path::new(
        path.file_name()
            .ok_or_else(|| anyhow!("missing file name"))?,
    ))?;
    delete_at(
        parent_handle.as_raw_fd(),
        &name,
        path,
        Some(identity),
        observer,
        cleanup,
    )
}

#[cfg(unix)]
fn delete_at(
    parent: std::os::fd::RawFd,
    name: &std::ffi::CStr,
    display: &Path,
    expected: Option<&FileIdentity>,
    observer: &mut dyn FnMut(&Path, u64) -> Result<()>,
    cleanup: Option<&[CopiedChild]>,
) -> Result<()> {
    use std::os::fd::{AsRawFd, FromRawFd};
    observer(display, 0)?;
    let before = stat_at(parent, name)?;
    #[cfg(test)]
    if cleanup.is_some() {
        cleanup_race_hook(display);
    }
    if let Some(expected) = expected
        && (before.st_dev as u64 != expected.dev || before.st_ino != expected.ino)
    {
        bail!("delete target changed while opening");
    }
    if before.st_mode & libc::S_IFMT == libc::S_IFDIR {
        let raw = unsafe {
            libc::openat(
                parent,
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if raw < 0 {
            return Err(io::Error::last_os_error().into());
        }
        let directory = unsafe { File::from_raw_fd(raw) };
        let opened = FileIdentity::from_metadata(&directory.metadata()?);
        if opened.dev != before.st_dev as u64
            || opened.ino != before.st_ino
            || expected.is_some_and(|identity| !identity.same_path_object(&opened))
        {
            bail!("directory changed while opening: {}", display.display());
        }
        if let Some(children) = cleanup {
            // Never enumerate the current contents for rollback. Foreign
            // children stay in place and prevent the final empty-dir unlink.
            let mode = before.st_mode & 0o7777;
            let restore = mode & 0o700 != 0o700;
            if restore && unsafe { libc::fchmod(directory.as_raw_fd(), mode | 0o700) } != 0 {
                return Err(io::Error::last_os_error().into());
            }
            for (child_name, child) in children.iter().rev() {
                let Ok(name) = cstring_path(Path::new(child_name)) else {
                    continue;
                };
                // An unrelated replacement must not prevent cleanup of
                // other independently verified entries.
                let _ = delete_at(
                    directory.as_raw_fd(),
                    &name,
                    &display.join(child_name),
                    Some(&child.identity),
                    observer,
                    Some(&child.children),
                );
            }
            if restore && unsafe { libc::fchmod(directory.as_raw_fd(), mode) } != 0 {
                return Err(io::Error::last_os_error().into());
            }
        } else {
            delete_all_children(&directory, display, observer)?;
        }
        observer(display, 0)?;
        ensure_stat_at(parent, name, &before)?;
        if unsafe { libc::unlinkat(parent, name.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
    } else {
        if cleanup.is_some()
            && let Some(identity) = expected
        {
            ensure_path_identity(display, identity)?;
        }
        ensure_stat_at(parent, name, &before)?;
        if unsafe { libc::unlinkat(parent, name.as_ptr(), 0) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok(())
}

#[cfg(unix)]
fn delete_all_children(
    directory: &File,
    display: &Path,
    observer: &mut dyn FnMut(&Path, u64) -> Result<()>,
) -> Result<()> {
    use std::os::{fd::AsRawFd, unix::ffi::OsStrExt};
    let duplicate = unsafe { libc::dup(directory.as_raw_fd()) };
    if duplicate < 0 {
        return Err(io::Error::last_os_error().into());
    }
    let stream = unsafe { libc::fdopendir(duplicate) };
    if stream.is_null() {
        let error = io::Error::last_os_error();
        unsafe {
            libc::close(duplicate);
        }
        return Err(error.into());
    }
    struct DirectoryStream(*mut libc::DIR);
    impl Drop for DirectoryStream {
        fn drop(&mut self) {
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
    let stream = DirectoryStream(stream);
    loop {
        // A readdir error is treated as an error; it must not look like EOF.
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        unsafe {
            *libc::__error() = 0;
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        unsafe {
            *libc::__errno_location() = 0;
        }
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            let error = io::Error::last_os_error();
            if error.raw_os_error().unwrap_or_default() != 0 {
                return Err(error.into());
            }
            break;
        }
        let child = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) }.to_owned();
        if child.to_bytes() == b"." || child.to_bytes() == b".." {
            continue;
        }
        observer(display, 0)?;
        let child_display = display.join(std::ffi::OsStr::from_bytes(child.to_bytes()));
        delete_at(
            directory.as_raw_fd(),
            &child,
            &child_display,
            None,
            observer,
            None,
        )?;
    }
    Ok(())
}

#[cfg(unix)]
fn stat_at(parent: std::os::fd::RawFd, name: &std::ffi::CStr) -> Result<libc::stat> {
    let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe {
        libc::fstatat(
            parent,
            name.as_ptr(),
            metadata.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { metadata.assume_init() })
}

#[cfg(unix)]
fn ensure_stat_at(
    parent: std::os::fd::RawFd,
    name: &std::ffi::CStr,
    expected: &libc::stat,
) -> Result<()> {
    let actual = stat_at(parent, name)?;
    if actual.st_dev != expected.st_dev
        || actual.st_ino != expected.st_ino
        || actual.st_mode & libc::S_IFMT != expected.st_mode & libc::S_IFMT
    {
        bail!("path changed during deletion");
    }
    Ok(())
}

fn temp_sibling_path(target: &Path) -> Result<PathBuf> {
    let parent = target
        .parent()
        .ok_or_else(|| anyhow!("target has no parent: {}", target.display()))?;
    let name = target
        .file_name()
        .ok_or_else(|| anyhow!("target has no file name: {}", target.display()))?
        .to_string_lossy();
    for _ in 0..100 {
        let candidate = parent.join(format!(".{name}.tersh-copy-{}", unique_suffix()));
        if !path_exists_no_follow(&candidate)? {
            return Ok(candidate);
        }
    }
    bail!(
        "failed to allocate temporary copy target for {}",
        target.display()
    );
}

#[cfg(unix)]
fn open_regular_source(path: &Path) -> Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .with_context(|| format!("failed to open {}", path.display()))
}

#[cfg(not(unix))]
fn open_regular_source(path: &Path) -> Result<File> {
    File::open(path).with_context(|| format!("failed to open {}", path.display()))
}

#[cfg(unix)]
fn symlink_target_is_dir_for_creation(_source: &Path, _link_target: &Path) -> Result<bool> {
    Ok(false)
}

#[cfg(windows)]
fn symlink_target_is_dir_for_creation(source: &Path, link_target: &Path) -> Result<bool> {
    let target_path = if link_target.is_absolute() {
        link_target.to_path_buf()
    } else {
        source.parent().unwrap_or(Path::new(".")).join(link_target)
    };
    match fs::metadata(&target_path) {
        Ok(metadata) => Ok(metadata.is_dir()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err)
            .with_context(|| format!("failed to inspect symlink target {}", target_path.display())),
    }
}

fn remove_copy_output_if_identity_matches(path: &Path, created: &CopyOutput) {
    #[cfg(unix)]
    let _ = delete_unix_cancellable(
        path,
        &created.identity,
        &mut |_, _| Ok(()),
        Some(&created.children),
    );
    #[cfg(not(unix))]
    if ensure_same_object(path, &created.identity).is_ok() {
        if created.identity.is_dir {
            for (name, child) in created.children.iter().rev() {
                remove_copy_output_if_identity_matches(&path.join(name), child);
            }
            let _ = fs::remove_dir(path);
        } else if ensure_path_identity(path, &created.identity).is_ok() {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) struct GuardedDeleteTarget {
    pub(crate) identity: FileIdentity,
}

pub(crate) fn guard_delete_target(path: &Path, work_root: &Path) -> Result<GuardedDeleteTarget> {
    if path.as_os_str().is_empty() || !path.is_absolute() {
        bail!("refusing to delete non-absolute path: {}", path.display());
    }
    let input_trash_root = work_root.join(".tersh-trash");
    if path == input_trash_root || path.starts_with(&input_trash_root) {
        bail!("refusing to delete .tersh-trash");
    }
    let target = delete_identity(path)?;
    if target.parent().is_none() {
        bail!("refusing to delete filesystem root");
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .and_then(|home| home.canonicalize().ok());
    if home.as_deref() == Some(target.as_path()) {
        bail!("refusing to delete home directory");
    }
    let work_root = work_root
        .canonicalize()
        .with_context(|| format!("failed to resolve work root {}", work_root.display()))?;
    if target == work_root {
        bail!("refusing to delete active work root");
    }
    if work_root.starts_with(&target) {
        bail!("refusing to delete ancestor of active work root");
    }
    let trash_root = work_root.join(".tersh-trash");
    if path == trash_root || path.starts_with(&trash_root) {
        bail!("refusing to delete .tersh-trash");
    }
    if target == trash_root || target.starts_with(&trash_root) {
        bail!("refusing to delete .tersh-trash");
    }
    Ok(GuardedDeleteTarget {
        identity: capture_path_identity(path)?,
    })
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(crate) fn rename_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    let source = cstring_path(source)?;
    let target = cstring_path(target)?;
    let result = unsafe { libc::renamex_np(source.as_ptr(), target.as_ptr(), libc::RENAME_EXCL) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn rename_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    let source = cstring_path(source)?;
    let target = cstring_path(target)?;
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "linux"))
))]
pub(crate) fn rename_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    fs::rename(source, target)
}

#[cfg(windows)]
pub(crate) fn rename_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    fs::rename(source, target)
}

#[cfg(unix)]
fn cstring_path(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;

    std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))
}

pub(crate) fn delete_identity(path: &Path) -> Result<PathBuf> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("failed to inspect delete target {}", path.display()))?;
    if metadata.file_type().is_symlink() {
        let parent = path
            .parent()
            .ok_or_else(|| anyhow!("delete target has no parent: {}", path.display()))?
            .canonicalize()
            .with_context(|| format!("failed to resolve parent for {}", path.display()))?;
        let name = path
            .file_name()
            .ok_or_else(|| anyhow!("delete target has no file name: {}", path.display()))?;
        return Ok(parent.join(name));
    }
    path.canonicalize()
        .with_context(|| format!("failed to resolve delete target {}", path.display()))
}

pub(crate) fn unique_suffix() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .to_string()
}

#[cfg(unix)]
fn create_symlink(source: &Path, target: &Path, _is_dir: bool) -> Result<()> {
    std::os::unix::fs::symlink(source, target)
        .with_context(|| format!("failed to create symlink {}", target.display()))
}

#[cfg(windows)]
fn create_symlink(source: &Path, target: &Path, is_dir: bool) -> Result<()> {
    if is_dir {
        std::os::windows::fs::symlink_dir(source, target)
    } else {
        std::os::windows::fs::symlink_file(source, target)
    }
    .with_context(|| format!("failed to create symlink {}", target.display()))
}

#[cfg(test)]
type CleanupRaceHook = Box<dyn FnMut(&Path)>;

#[cfg(test)]
thread_local! {
    static CLEANUP_RACE_HOOK: std::cell::RefCell<Option<CleanupRaceHook>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn cleanup_race_hook(path: &Path) {
    CLEANUP_RACE_HOOK.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook(path);
        }
    });
}

#[cfg(all(test, unix))]
mod cleanup_tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn cleanup_never_follows_staging_child_swapped_after_inspection() {
        let root = tempfile::tempdir().unwrap();
        let staging = root.path().join("staging");
        let child = staging.join("child");
        let displaced = root.path().join("displaced");
        let outside = root.path().join("outside");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(child.join("copied"), "discard").unwrap();
        let sentinel = outside.join("sentinel");
        fs::write(&sentinel, "external precious bytes").unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o500)).unwrap();
        fs::set_permissions(&sentinel, fs::Permissions::from_mode(0o400)).unwrap();
        let mut created = CopyOutput::new(capture_path_identity(&staging).unwrap());
        let mut owned_child = CopyOutput::new(capture_path_identity(&child).unwrap());
        owned_child.children.push((
            "copied".into(),
            CopyOutput::new(capture_path_identity(&child.join("copied")).unwrap()),
        ));
        created.children.push(("child".into(), owned_child));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let attack_child = child.clone();
        let attack_outside = outside.clone();
        let attacker = std::thread::spawn(move || {
            ready_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            fs::rename(&attack_child, &displaced).unwrap();
            symlink(attack_outside, attack_child).unwrap();
            done_tx.send(()).unwrap();
        });
        CLEANUP_RACE_HOOK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |path| {
                if path == child {
                    ready_tx.send(()).unwrap();
                    done_rx
                        .recv_timeout(std::time::Duration::from_secs(5))
                        .unwrap();
                }
            }));
        });
        remove_copy_output_if_identity_matches(&staging, &created);
        CLEANUP_RACE_HOOK.with(|hook| *hook.borrow_mut() = None);
        attacker.join().unwrap();
        let contents = fs::read_to_string(&sentinel);
        let directory_mode = fs::metadata(&outside).unwrap().permissions().mode() & 0o777;
        let file_mode = fs::metadata(&sentinel).map(|m| m.permissions().mode() & 0o777);
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(contents.ok().as_deref(), Some("external precious bytes"));
        assert_eq!(directory_mode, 0o500);
        assert_eq!(file_mode.unwrap(), 0o400);
    }
}

#[cfg(test)]
mod checked_copy_tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn observed_identity_matches_file_directory_and_link_without_following() {
        use crate::{fs_core::FileEntry, listing::MarkMetadata};
        use std::os::unix::fs::{MetadataExt, symlink};
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("file");
        let link = root.path().join("link");
        fs::write(&file, "payload").unwrap();
        symlink(&file, &link).unwrap();
        for path in [file.as_path(), root.path(), link.as_path()] {
            let entry = FileEntry::from_path(path.into()).unwrap();
            let observed = fs::symlink_metadata(path).unwrap();
            let mark = MarkMetadata::new(&entry, Some((observed.dev(), observed.ino())));
            assert_eq!(
                FileIdentity::from_mark(mark),
                Some(capture_path_identity(path).unwrap())
            );
            assert!(FileIdentity::from_mark(MarkMetadata::new(&entry, None)).is_none());
        }
    }

    #[test]
    fn checked_copy_never_recreates_a_vanished_destination() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        let parent = root.path().join("approved");
        let target = parent.join("file");
        fs::write(&source, b"contents").unwrap();
        fs::create_dir(&parent).unwrap();
        let selected = capture_path_identity(&source).unwrap();
        let mut vanished = false;
        let result = copy_checked(&source, &target, &selected, None, &mut |_, _| {
            if !vanished {
                fs::rename(&parent, root.path().join("moved"))?;
                vanished = true;
            }
            Ok(())
        });
        assert!(vanished && result.is_err() && !parent.exists());
        // The standalone API still creates explicitly requested parent paths.
        copy_path(&source, &target, false).unwrap();
        assert_eq!(fs::read(target).unwrap(), b"contents");
    }

    #[test]
    fn checked_copy_only_authorizes_the_approved_file() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        let target = root.path().join("target");
        let saved = root.path().join("saved");
        fs::write(&source, "data").unwrap();
        fs::write(&target, "old").unwrap();
        let selected = capture_path_identity(&source).unwrap();
        let approved = capture_path_identity(&target).unwrap();
        fs::rename(&target, &saved).unwrap();
        let mut observe = |_: &Path, _: u64| Ok(());
        assert!(copy_checked(&source, &target, &selected, Some(&approved), &mut observe).is_err());
        assert!(!target.exists());
        fs::write(&target, "unexpected").unwrap();
        for approval in [None, Some(&approved)] {
            assert!(copy_checked(&source, &target, &selected, approval, &mut observe).is_err());
            assert_eq!(fs::read(&target).unwrap(), b"unexpected");
        }
        let current = capture_path_identity(&target).unwrap();
        copy_checked(&source, &target, &selected, Some(&current), &mut observe).unwrap();
        assert_eq!(fs::read(target).unwrap(), b"data");
        assert_eq!(fs::read(saved).unwrap(), b"old");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 3);
    }

    #[test]
    fn an_unexpected_target_at_the_commit_boundary_is_restored() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        let temp = root.path().join("temp");
        let saved = root.path().join("saved");
        let backup = root.path().join("backup");
        fs::write(&target, "old").unwrap();
        fs::write(&temp, "staged copy").unwrap();
        let approved = capture_path_identity(&target).unwrap();
        let stage = CopyOutput::new(capture_path_identity(&temp).unwrap());
        // Model a change between the final observer check and the first rename.
        fs::rename(&target, &saved).unwrap();
        fs::write(&target, "unrelated").unwrap();
        assert!(install_replacement(&target, &approved, &temp, &stage, &backup).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"unrelated");
        assert_eq!(fs::read(&saved).unwrap(), b"old");
        assert!(!temp.exists() && !backup.exists());
    }
}
