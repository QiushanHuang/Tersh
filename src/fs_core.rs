use anyhow::{Context, Result};
use std::fmt::Write as _;
use std::{
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Directory,
    File,
    Symlink,
    Other,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub path: PathBuf,
    pub raw_name: OsString,
    pub name: String,
    pub name_lower: String,
    pub kind: FileKind,
    pub size: u64,
    pub readonly: bool,
    pub modified: Option<SystemTime>,
    pub symlink_target: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct DirectoryEntries {
    pub entries: Vec<FileEntry>,
    pub skipped: usize,
}

impl FileEntry {
    pub fn from_path(path: PathBuf) -> Result<Self> {
        let metadata = fs::symlink_metadata(&path)
            .with_context(|| format!("failed to read metadata for {}", path.display()))?;
        let raw_name = path
            .file_name()
            .map(OsStr::to_os_string)
            .unwrap_or_else(|| path.as_os_str().to_os_string());
        let name = display_os_str(&raw_name);
        let name_lower = name.to_lowercase();

        Ok(Self::from_parts(
            path, raw_name, name, name_lower, &metadata,
        ))
    }

    fn from_parts(
        path: PathBuf,
        raw_name: OsString,
        name: String,
        name_lower: String,
        metadata: &fs::Metadata,
    ) -> Self {
        let file_type = metadata.file_type();
        let kind = if file_type.is_dir() {
            FileKind::Directory
        } else if file_type.is_file() {
            FileKind::File
        } else if file_type.is_symlink() {
            FileKind::Symlink
        } else {
            FileKind::Other
        };
        let symlink_target = if kind == FileKind::Symlink {
            fs::read_link(&path).ok()
        } else {
            None
        };
        Self {
            path,
            raw_name,
            name,
            name_lower,
            kind,
            size: metadata.len(),
            readonly: metadata.permissions().readonly(),
            modified: metadata.modified().ok(),
            symlink_target,
        }
    }

    pub(crate) fn by_kind_name(a: &Self, b: &Self) -> std::cmp::Ordering {
        fn rank(kind: FileKind) -> usize {
            match kind {
                FileKind::Directory => 0,
                FileKind::Symlink => 1,
                FileKind::File => 2,
                FileKind::Other => 3,
            }
        }
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then_with(|| a.name_lower.cmp(&b.name_lower))
    }

    pub fn kind_marker(&self) -> &'static str {
        match self.kind {
            FileKind::Directory => "dir",
            FileKind::File => "file",
            FileKind::Symlink => "link",
            FileKind::Other => "other",
        }
    }
}

pub fn read_dir_entries(path: &Path, show_hidden: bool, filter: &str) -> Result<Vec<FileEntry>> {
    Ok(read_dir_entries_with_diagnostics(path, show_hidden, filter)?.entries)
}

pub fn read_dir_entries_with_diagnostics(
    path: &Path,
    show_hidden: bool,
    filter: &str,
) -> Result<DirectoryEntries> {
    let mut snapshot = scan_directory(path, show_hidden, filter, |_| {})?;
    snapshot.entries.sort_by(FileEntry::by_kind_name);
    Ok(snapshot)
}

/// Emit metadata in the exact order of successful rows. The interactive
/// reader can retain device/inode without reopening or restatting a path.
pub(crate) fn scan_directory(
    path: &Path,
    show_hidden: bool,
    filter: &str,
    mut capture: impl FnMut(&fs::Metadata),
) -> Result<DirectoryEntries> {
    let mut entries = Vec::new();
    let mut skipped = 0;
    let filter = filter.to_lowercase();
    for entry in fs::read_dir(path).with_context(|| format!("failed to read {}", path.display()))? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        let raw_name = entry.file_name();
        if !show_hidden && raw_name.as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let name = display_os_str(&raw_name);
        let name_lower = name.to_lowercase();
        if !filter.is_empty() && !name_lower.contains(&filter) {
            continue;
        }
        let mut file_path = PathBuf::with_capacity(path.as_os_str().len() + 1 + raw_name.len());
        file_path.push(path);
        file_path.push(&raw_name);
        let Ok(metadata) = fs::symlink_metadata(&file_path) else {
            skipped += 1;
            continue;
        };
        capture(&metadata);
        entries.push(FileEntry::from_parts(
            file_path, raw_name, name, name_lower, &metadata,
        ));
    }
    Ok(DirectoryEntries { entries, skipped })
}

pub fn display_os_str(value: &OsStr) -> String {
    escape_display(&value.to_string_lossy())
}

pub fn display_path(path: &Path) -> String {
    display_os_str(path.as_os_str())
}

pub fn escape_display(value: &str) -> String {
    escaped_text(value).into_owned()
}

/// Borrow ordinary content so callers can compose a numbered line without
/// allocating a second String. Cc controls are ASCII or C1 (U+0080..U+009F),
/// whose UTF-8 leading byte is 0xc2. A possible hit still uses is_control().
pub(crate) fn escaped_text(value: &str) -> std::borrow::Cow<'_, str> {
    if !value.bytes().any(|b| b.is_ascii_control() || b == 0xc2) {
        return std::borrow::Cow::Borrowed(value);
    }
    let mut output = String::with_capacity(value.len());
    let mut start = 0;
    for (i, ch) in value.char_indices() {
        if !ch.is_control() {
            continue;
        }
        output.push_str(&value[start..i]);
        match ch {
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            _ => write!(output, "\\u{{{:x}}}", ch as u32).expect("writing to a String"),
        }
        start = i + ch.len_utf8();
    }
    output.push_str(&value[start..]);
    std::borrow::Cow::Owned(output)
}

pub fn format_size(size: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if size < 1024 {
        return format!("{size} B");
    }
    let mut value = size as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

pub fn is_hidden_name(name: &str) -> bool {
    name.starts_with('.')
}
