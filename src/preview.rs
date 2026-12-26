use crate::fs_core::{display_path, escape_display, escaped_text, format_size};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::borrow::Cow;
use std::fmt::Write as _;
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};
use unicode_width::UnicodeWidthStr;

const DETECT_LIMIT: usize = 64 * 1024;
const PREVIEW_LIMIT: usize = 2 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 4_096;
const MAX_PREVIEW_LINES: usize = 20_000;
const STRUCTURED_BYTES: usize = 256 * 1024;
const STRUCTURED_LINES: usize = 2_000;
const STRUCTURED_WIDTH: usize = 512;
const CSV_COLUMNS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewKind {
    Text,
    Binary,
    Symlink,
    Directory,
    Empty,
    Unsupported,
    Error,
}

#[derive(Debug, Clone)]
pub struct Preview {
    pub path: PathBuf,
    pub kind: PreviewKind,
    pub lines: Vec<String>,
    pub truncated: bool,
}

impl Preview {
    pub fn message(path: PathBuf, kind: PreviewKind, message: impl Into<String>) -> Self {
        Self {
            path,
            kind,
            lines: vec![message.into()],
            truncated: false,
        }
    }
}

pub fn preview_file_structured(path: &Path) -> Result<Preview> {
    PreviewSource::read(path, true, None)?.render(path)
}

fn render_structured(
    path: &Path,
    extension: &str,
    bytes: &[u8],
    oversized: bool,
) -> Result<Preview> {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => text,
        _ => {
            return Ok(structured_fallback(
                path,
                bytes,
                "invalid UTF-8 or binary data",
                oversized,
            ));
        }
    };
    if oversized {
        return Ok(structured_fallback(
            path,
            bytes,
            "256 KiB input limit exceeded",
            true,
        ));
    }
    match extension {
        "json" => {
            let mut parser = serde_json::Deserializer::from_str(text);
            if serde::de::IgnoredAny::deserialize(&mut parser).is_err() || parser.end().is_err() {
                return Ok(structured_fallback(
                    path,
                    bytes,
                    "invalid JSON or validator limit exceeded",
                    false,
                ));
            }
            let (formatted, truncated) = format_json_tokens(text);
            Ok(structured_lines(
                path,
                "JSON · formatted view; raw view available",
                formatted.lines().map(escape_display),
                truncated,
            ))
        }
        "csv" => match parse_csv(text) {
            Ok((mut rows, mut truncated)) => {
                let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
                let mut widths = vec![1; columns];
                for row in &mut rows {
                    for (column, cell) in row.iter_mut().enumerate() {
                        if let Cow::Owned(escaped) = escaped_text(cell) {
                            *cell = Cow::Owned(escaped);
                        }
                        if cell.width() > 48 {
                            truncated |= clip_display(cell.to_mut(), 48);
                        }
                        widths[column] = widths[column].max(cell.width());
                    }
                }
                let label = format!(
                    "CSV · {} rows · {columns} columns; raw view available",
                    rows.len()
                );
                // Consume rows as needed. Stop constructing padded strings as
                // soon as the shared byte/row budget is full.
                let row_len = widths.iter().sum::<usize>() + 3 * columns.saturating_sub(1);
                let lines = rows.into_iter().map(|row| {
                    let mut line = String::with_capacity(row_len);
                    for (column, &width) in widths.iter().enumerate() {
                        if column > 0 {
                            line.push_str(" | ");
                        }
                        let cell = row.get(column).map(Cow::as_ref).unwrap_or("");
                        line.push_str(cell);
                        line.extend(std::iter::repeat_n(' ', width.saturating_sub(cell.width())));
                    }
                    line
                });
                Ok(structured_lines(path, &label, lines, truncated))
            }
            Err(reason) => Ok(structured_fallback(path, bytes, reason, false)),
        },
        _ => Ok(structured_lines(
            path,
            "Diff · unified text; raw view available",
            text.lines().map(escape_display),
            false,
        )),
    }
}

// Format validated tokens without reserializing a Value: converting numbers to
// f64 or objects to maps would change numeric precision and erase duplicate keys.
// Only insignificant whitespace outside strings changes; emitted bytes are capped
// during formatting, including expansion from deeply nested input.
fn format_json_tokens(text: &str) -> (String, bool) {
    let mut output = String::with_capacity(text.len().next_power_of_two().min(STRUCTURED_BYTES));
    let mut newlines = STRUCTURED_LINES - 1;
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    let mut depth = 0usize;
    let mut previous = None;
    while let Some(ch) = chars.next() {
        if in_string {
            if !push_json_char(&mut output, ch) {
                return (output, true);
            }
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
                previous = Some('"');
            }
            continue;
        }
        if ch.is_ascii_whitespace() {
            continue;
        }
        let written = match ch {
            '"' => {
                in_string = true;
                push_json_char(&mut output, ch)
            }
            '{' | '[' => {
                depth += 1;
                let closing = if ch == '{' { '}' } else { ']' };
                let empty = chars.clone().find(|ch| !ch.is_ascii_whitespace()) == Some(closing);
                push_json_char(&mut output, ch)
                    && (empty || push_json_indent(&mut output, depth, &mut newlines))
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                let opening = if ch == '}' { '{' } else { '[' };
                (previous == Some(opening) || push_json_indent(&mut output, depth, &mut newlines))
                    && push_json_char(&mut output, ch)
            }
            ',' => {
                push_json_piece(&mut output, ",")
                    && push_json_indent(&mut output, depth, &mut newlines)
            }
            ':' => push_json_piece(&mut output, ": "),
            _ => push_json_char(&mut output, ch),
        };
        if !written {
            return (output, true);
        }
        previous = Some(ch);
    }
    (output, false)
}

fn push_json_indent(output: &mut String, depth: usize, newlines: &mut usize) -> bool {
    if *newlines == 0 {
        return false;
    }
    *newlines -= 1;
    push_json_piece(output, "\n") && (0..depth).all(|_| push_json_piece(output, "  "))
}

fn push_json_char(output: &mut String, ch: char) -> bool {
    push_json_piece(output, ch.encode_utf8(&mut [0; 4]))
}

fn push_json_piece(output: &mut String, piece: &str) -> bool {
    if output.len() + piece.len() > STRUCTURED_BYTES {
        return false;
    }
    output.push_str(piece);
    true
}

fn structured_fallback(path: &Path, bytes: &[u8], reason: &str, truncated: bool) -> Preview {
    let text = String::from_utf8_lossy(bytes);
    structured_lines(
        path,
        &format!("Structured preview unavailable: {reason}; raw text follows"),
        text.lines().map(escape_display),
        truncated,
    )
}

fn structured_lines(
    path: &Path,
    label: &str,
    source: impl Iterator<Item = String>,
    mut truncated: bool,
) -> Preview {
    let mut lines = vec![format!("[{label}]")];
    let mut byte_count = lines[0].len();
    for mut line in source {
        if lines.len() > STRUCTURED_LINES {
            truncated = true;
            break;
        }
        truncated |= clip_display(&mut line, STRUCTURED_WIDTH);
        if byte_count + line.len() > STRUCTURED_BYTES - 64 {
            truncated = true;
            break;
        }
        byte_count += line.len();
        lines.push(line);
    }
    if truncated {
        lines.push("[structured preview truncated; raw view available]".to_string());
    }
    Preview {
        path: path.to_path_buf(),
        kind: PreviewKind::Text,
        lines,
        truncated,
    }
}

fn clip_display(value: &mut String, maximum: usize) -> bool {
    use unicode_segmentation::UnicodeSegmentation;
    if value.len() <= maximum || value.width() <= maximum {
        return false;
    }
    let limit = maximum.saturating_sub(3);
    let end = if value.is_ascii() {
        limit
    } else {
        let mut used = 0;
        let mut end = 0;
        for grapheme in value.graphemes(true) {
            used += grapheme.width();
            if used > limit {
                break;
            }
            end += grapheme.len();
        }
        end
    };
    value.truncate(end);
    value.push_str("...");
    // A clipped cell should not keep a full raw row's allocation alive.
    if value.capacity() > value.len() * 2 {
        value.shrink_to_fit();
    }
    true
}

type CsvRows<'a> = Vec<Vec<Cow<'a, str>>>;

// A cell containing an escaped quotation mark must be decoded. All other
// cells can borrow the original bytes until formatting, including quoted
// commas and embedded line breaks.
fn csv_cell(text: &str, escaped_quote: bool) -> Cow<'_, str> {
    if escaped_quote {
        Cow::Owned(text.replace("\"\"", "\""))
    } else {
        Cow::Borrowed(text)
    }
}

fn parse_csv(text: &str) -> std::result::Result<(CsvRows<'_>, bool), &'static str> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut quoted = false;
    let mut closed_quote = false;
    let mut escaped_quote = false;
    let mut start = 0;
    while let Some((i, ch)) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek().is_some_and(|(_, ch)| *ch == '"') {
                    chars.next();
                    escaped_quote = true;
                } else {
                    quoted = false;
                    closed_quote = true;
                }
            }
            continue;
        }
        if closed_quote && !matches!(ch, ',' | '\n' | '\r') {
            return Err("invalid CSV after closing quote");
        }
        match ch {
            '"' if i == start && !closed_quote => {
                quoted = true;
                start = i + 1;
            }
            '"' => return Err("invalid quote in CSV cell"),
            ',' | '\n' | '\r' => {
                let end = i - usize::from(closed_quote);
                row.push(csv_cell(&text[start..end], escaped_quote));
                closed_quote = false;
                escaped_quote = false;
                start = i + 1;
                if ch == ',' {
                    if row.len() >= CSV_COLUMNS {
                        return Err("CSV exceeds 32 column limit");
                    }
                    continue;
                }
                if ch == '\r' && chars.peek().is_some_and(|(_, ch)| *ch == '\n') {
                    chars.next();
                    start += 1;
                }
                rows.push(std::mem::take(&mut row));
                if rows.len() >= STRUCTURED_LINES {
                    return Ok((rows, chars.peek().is_some()));
                }
            }
            _ => {}
        }
    }
    if quoted {
        return Err("unterminated quoted CSV cell");
    }
    if start < text.len() || !row.is_empty() {
        let end = text.len() - usize::from(closed_quote);
        row.push(csv_cell(&text[start..end], escaped_quote));
        rows.push(row);
    }
    Ok((rows, false))
}

/// A side-pane sample, not a recursive scan or a count of all children.
/// Opening the directory by descriptor avoids following a swapped final link.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn directory_sample(path: &Path, show_hidden: bool) -> Result<Preview> {
    use rustix::fs::{Dir, FileType, Mode, OFlags, open};
    use std::os::unix::ffi::OsStrExt;
    const SCAN_LIMIT: usize = 128;
    const ROW_LIMIT: usize = 48;

    let fd = open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .with_context(|| format!("cannot preview directory {}", display_path(path)))?;
    let mut children = Vec::new();
    let mut truncated = false;
    for (i, result) in Dir::new(fd)?.enumerate() {
        if i >= SCAN_LIMIT {
            truncated = true;
            break;
        }
        let entry = result?;
        let raw = entry.file_name().to_bytes();
        if raw == b"." || raw == b".." || (!show_hidden && raw.starts_with(b".")) {
            continue;
        }
        if children.len() >= ROW_LIMIT {
            truncated = true;
            break;
        }
        let mut name = crate::fs_core::display_os_str(std::ffi::OsStr::from_bytes(raw));
        let rank = match entry.file_type() {
            FileType::Directory => {
                name.push('/');
                0
            }
            FileType::Symlink => {
                name.push('@');
                1
            }
            _ => 2,
        };
        children.push((rank, name.to_lowercase(), name));
    }
    children.sort_unstable();
    let mut lines: Vec<_> = children.into_iter().map(|(_, _, name)| name).collect();
    if lines.is_empty() {
        lines.push(
            if truncated {
                "No visible items in sample"
            } else if show_hidden {
                "Empty directory"
            } else {
                "No visible items"
            }
            .to_string(),
        );
    }
    Ok(Preview {
        path: path.to_path_buf(),
        kind: PreviewKind::Directory,
        lines,
        truncated,
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn directory_sample(path: &Path, _show_hidden: bool) -> Result<Preview> {
    preview_file(path)
}

/// Bytes used to validate the cache and bytes used to render a miss must
/// describe the same read. Never reopen the path between those two steps.
pub(crate) enum PreviewSource {
    Ready(Preview),
    Regular {
        bytes: Vec<u8>,
        metadata: fs::Metadata,
        extension: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewSignature {
    len: u64,
    modified: Option<std::time::SystemTime>,
    content: u64,
}

impl PreviewSource {
    pub(crate) fn read(path: &Path, structured: bool, directory: Option<bool>) -> Result<Self> {
        let metadata = fs::symlink_metadata(path)
            .with_context(|| format!("failed to preview {}", display_path(path)))?;
        let file_type = metadata.file_type();
        if file_type.is_symlink() {
            let target = fs::read_link(path)
                .map(|target| display_path(&target))
                .unwrap_or_else(|_| "unreadable target".to_string());
            return Ok(Self::Ready(Preview {
                path: path.to_path_buf(),
                kind: PreviewKind::Symlink,
                lines: vec![
                    format!("Symlink - {}", format_size(metadata.len())),
                    format!("Target: {target}"),
                    "Preview does not follow symlinks.".to_string(),
                ],
                truncated: false,
            }));
        }
        if file_type.is_dir() {
            return Ok(Self::Ready(match directory {
                Some(show_hidden) => directory_sample(path, show_hidden)?,
                None => Preview::message(
                    path.to_path_buf(),
                    PreviewKind::Directory,
                    "Directory selected",
                ),
            }));
        }
        if !file_type.is_file() {
            return Ok(Self::Ready(Preview::message(
                path.to_path_buf(),
                PreviewKind::Unsupported,
                "Unsupported file type for preview",
            )));
        }
        let extension = structured
            .then(|| {
                path.extension()
                    .and_then(|value| value.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase()
            })
            .filter(|ext| matches!(ext.as_str(), "json" | "csv" | "diff" | "patch"));
        let (mut file, metadata) = open_regular_file(path)?;
        let limit = if extension.is_some() {
            STRUCTURED_BYTES
        } else {
            PREVIEW_LIMIT
        };
        let mut bytes = Vec::with_capacity(metadata.len().min(DETECT_LIMIT as u64) as usize);
        file.by_ref()
            .take(DETECT_LIMIT as u64)
            .read_to_end(&mut bytes)?;
        // A valid character can span the detection boundary. A null or a
        // definitively invalid prefix suffices for the bounded hex preview.
        let binary = extension.is_none()
            && (bytes.contains(&0)
                || std::str::from_utf8(&bytes).is_err_and(|e| e.error_len().is_some()));
        if !binary && bytes.len() == DETECT_LIMIT {
            let capacity = metadata.len().min((limit + 1) as u64) as usize;
            bytes.reserve_exact(capacity.saturating_sub(bytes.len()));
            file.take((limit + 1 - bytes.len()) as u64)
                .read_to_end(&mut bytes)?;
        }
        Ok(Self::Regular {
            bytes,
            metadata,
            extension,
        })
    }

    pub(crate) fn signature(&self) -> Option<PreviewSignature> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let Self::Regular {
            bytes, metadata, ..
        } = self
        else {
            return None;
        };
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        Some(PreviewSignature {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            content: hasher.finish(),
        })
    }

    pub(crate) fn render(self, path: &Path) -> Result<Preview> {
        let (mut bytes, metadata, extension) = match self {
            Self::Ready(preview) => return Ok(preview),
            Self::Regular {
                bytes,
                metadata,
                extension,
            } => (bytes, metadata, extension),
        };
        let limit = if extension.is_some() {
            STRUCTURED_BYTES
        } else {
            PREVIEW_LIMIT
        };
        let mut truncated = bytes.len() > limit;
        if truncated {
            bytes.truncate(limit);
            if let Err(e) = std::str::from_utf8(&bytes)
                && e.error_len().is_none()
            {
                bytes.truncate(e.valid_up_to());
            }
        }
        if let Some(extension) = extension {
            return render_structured(path, &extension, &bytes, truncated);
        }
        if bytes.is_empty() {
            return Ok(Preview::message(
                path.to_path_buf(),
                PreviewKind::Empty,
                "Empty file",
            ));
        }
        let Some(text) = std::str::from_utf8(&bytes)
            .ok()
            .filter(|_| !bytes.contains(&0))
        else {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            let mut hex = String::with_capacity(12 + 3 * bytes.len().min(256));
            hex.push_str("Hex preview:");
            for &byte in bytes.iter().take(256) {
                hex.push(' ');
                hex.push(HEX[usize::from(byte >> 4)] as char);
                hex.push(HEX[usize::from(byte & 15)] as char);
            }
            return Ok(Preview {
                path: path.to_path_buf(),
                kind: PreviewKind::Binary,
                lines: vec![
                    format!("Binary file - {}", format_size(metadata.len())),
                    hex,
                ],
                truncated: bytes.len() > 256 || metadata.len() > 256,
            });
        };
        let mut lines = Vec::new();
        for (index, line) in text.lines().enumerate() {
            if index >= MAX_PREVIEW_LINES {
                truncated = true;
                break;
            }
            let clipped = line.len() > MAX_LINE_BYTES;
            truncated |= clipped;
            let mut end = line.len().min(MAX_LINE_BYTES);
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            let suffix = if clipped { " ... [truncated]" } else { "" };
            let visible = escaped_text(&line[..end]);
            let prefix_bytes = 6 + usize::from(index >= 9_999);
            let mut row = String::with_capacity(visible.len() + prefix_bytes + suffix.len());
            write!(row, "{:>4}  ", index + 1).expect("writing to a String");
            row.push_str(&visible);
            row.push_str(suffix);
            if lines.len() == lines.capacity() && lines.capacity() * 2 > MAX_PREVIEW_LINES {
                lines.reserve_exact(MAX_PREVIEW_LINES + 1 - lines.len());
            }
            lines.push(row);
        }
        if truncated {
            lines.push("[preview truncated]".to_string());
        }
        Ok(Preview {
            path: path.to_path_buf(),
            kind: PreviewKind::Text,
            lines,
            truncated,
        })
    }
}

pub fn preview_file(path: &Path) -> Result<Preview> {
    PreviewSource::read(path, false, None)?.render(path)
}

fn open_regular_file(path: &Path) -> Result<(File, fs::Metadata)> {
    let file = open_no_follow(path)?;
    let metadata = file
        .metadata()
        .with_context(|| format!("failed to inspect opened file {}", display_path(path)))?;
    if !metadata.file_type().is_file() {
        anyhow::bail!("unsupported file type for preview: {}", display_path(path));
    }
    Ok((file, metadata))
}

#[cfg(unix)]
fn open_no_follow(path: &Path) -> Result<File> {
    use std::fs::OpenOptions;
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .with_context(|| format!("failed to open {}", display_path(path)))
}

#[cfg(not(unix))]
fn open_no_follow(path: &Path) -> Result<File> {
    File::open(path).with_context(|| format!("failed to open {}", display_path(path)))
}

#[cfg(test)]
mod source_tests {
    use super::*;
    #[test]
    fn render_and_signature_belong_to_the_same_bounded_read() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("example.txt");
        fs::write(&path, "old").unwrap();
        let input = PreviewSource::read(&path, false, None).unwrap();
        let signature = input.signature().unwrap();
        fs::write(&path, "new").unwrap();
        let later = PreviewSource::read(&path, false, None).unwrap();
        assert_ne!(later.signature().unwrap().content, signature.content);
        assert!(input.render(&path).unwrap().lines[0].contains("old"));
        assert!(later.render(&path).unwrap().lines[0].contains("new"));
    }
}
