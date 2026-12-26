//! One sorted directory snapshot. Filtering changes row indices, never file identities.
use crate::fs_core::{FileEntry, FileKind, scan_directory};
use std::{
    cell::OnceCell,
    path::{Path, PathBuf},
    sync::Arc,
};

type FileIdentity = (u64, u64);

pub(crate) fn read_listing(path: &Path, show_hidden: bool) -> anyhow::Result<(Listing, usize)> {
    let mut listing = Listing::default();
    let snapshot = scan_directory(path, show_hidden, "", |_metadata| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            listing.identities.push((_metadata.dev(), _metadata.ino()));
        }
    })?;
    listing.files = snapshot.entries;
    listing.sort_by(FileEntry::by_kind_name);
    Ok((listing, snapshot.skipped))
}

#[derive(Debug, Default)]
pub(crate) struct Listing {
    files: Vec<FileEntry>,
    // Empty for public FileEntry fixtures and platforms without Unix identities.
    identities: Vec<FileIdentity>,
    // New directory data, including a refresh of the same path, gets a new
    // token. Reordering/filtering the same data keeps it.
    snapshot: Arc<()>,
    matches: Option<Matches>,
    // One undo step for editing a filter, local to this directory and order.
    // Never retain the borrowed API's materialized copies of directory rows.
    previous: Option<Matches>,
    // Only App::entries() requires a contiguous slice of the current view.
    // Rendering, navigation and operations use indexed references directly.
    slice: OnceCell<Vec<FileEntry>>,
}

#[derive(Debug)]
struct Matches {
    query: String,
    rows: Vec<usize>,
}

/// Apply a destination-to-source permutation in place. The consumed
/// order vector ends up as 0..len, ready to reuse as a dense index.
fn apply_order(order: &mut [usize], mut swap: impl FnMut(usize, usize)) {
    for first in 0..order.len() {
        let mut row = first;
        while order[row] != first {
            let next = order[row];
            swap(row, next);
            order[row] = row;
            row = next;
        }
        order[row] = row;
    }
}

impl Listing {
    pub fn new(files: Vec<FileEntry>) -> Self {
        Self {
            files,
            ..Self::default()
        }
    }

    pub fn sort_by(
        &mut self,
        mut compare: impl FnMut(&FileEntry, &FileEntry) -> std::cmp::Ordering,
    ) {
        self.matches = None;
        self.previous = None;
        self.slice.take();
        if self.identities.is_empty() {
            self.files.sort_by(compare);
            return;
        }
        debug_assert_eq!(self.files.len(), self.identities.len());
        // Sort compact indices, then apply each cycle to both arrays. Equal
        // keys keep their input order, including distinct non-UTF-8 names.
        let mut order: Vec<_> = (0..self.files.len()).collect();
        order.sort_by(|&a, &b| compare(&self.files[a], &self.files[b]));
        apply_order(&mut order, |a, b| {
            self.files.swap(a, b);
            self.identities.swap(a, b);
        });
    }

    pub fn filter(&mut self, query: &str) {
        let query = query.to_lowercase();
        if self.matches.as_ref().map_or("", |m| m.query.as_str()) == query {
            return;
        }
        self.slice.take();
        let current = self.matches.take();
        let previous = self.previous.take();
        self.matches = if query.is_empty() {
            None
        } else if previous.as_ref().is_some_and(|m| m.query == query) {
            previous
        } else {
            let mut rows = previous.map(|m| m.rows).unwrap_or_default();
            rows.clear();
            self.matching_rows(&query, current.as_ref(), &mut rows);
            Some(Matches { query, rows })
        };
        // Never keep unbounded history or a second large entry slice. The
        // active filter can still display directories larger than this cap.
        self.previous = current.filter(|m| {
            m.rows.capacity() * std::mem::size_of::<usize>() <= 1024 * 1024
                && m.query.capacity() <= 4096
        });
    }

    fn matching_rows(&self, query: &str, current: Option<&Matches>, rows: &mut Vec<usize>) {
        // Both strings are valid lowercased UTF-8. Compile the same literal
        // search once per edit rather than rebuilding it for every filename.
        let finder = memchr::memmem::Finder::new(query.as_bytes());
        let matches = |entry: &FileEntry| finder.find(entry.name_lower.as_bytes()).is_some();
        if let Some(prefix) = current.filter(|m| query.starts_with(&m.query)) {
            // Typing a suffix can only narrow the existing results.
            rows.extend(
                prefix
                    .rows
                    .iter()
                    .copied()
                    .filter(|&i| matches(&self.files[i])),
            );
        } else {
            rows.extend(
                self.files
                    .iter()
                    .enumerate()
                    .filter_map(|(i, entry)| matches(entry).then_some(i)),
            );
        }
    }

    pub fn len(&self) -> usize {
        self.matches
            .as_ref()
            .map_or(self.files.len(), |m| m.rows.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn source_index(&self, row: usize) -> Option<usize> {
        match &self.matches {
            Some(m) => m.rows.get(row).copied(),
            None => (row < self.files.len()).then_some(row),
        }
    }

    pub fn visible_index(&self, index: usize) -> Option<usize> {
        match &self.matches {
            Some(m) => m.rows.binary_search(&index).ok(),
            None => (index < self.files.len()).then_some(index),
        }
    }

    pub fn get_with_identity(&self, row: usize) -> Option<(&FileEntry, Option<FileIdentity>)> {
        let index = self.source_index(row)?;
        Some((self.files.get(index)?, self.identities.get(index).copied()))
    }

    pub fn get(&self, row: usize) -> Option<&FileEntry> {
        self.files.get(self.source_index(row)?)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &FileEntry> + DoubleEndedIterator {
        (0..self.len()).map(|i| self.get(i).expect("visible file row"))
    }

    pub fn as_slice(&self) -> &[FileEntry] {
        match &self.matches {
            Some(m) if m.rows.len() != self.files.len() => {
                self.slice.get_or_init(|| self.iter().cloned().collect())
            }
            _ => &self.files,
        }
    }
}

/// A mark captures the visible entry, including the identity read alongside
/// its metadata. A filter or a re-sort must never attach a mark to a row number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MarkMetadata {
    pub kind: FileKind,
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
    pub identity: Option<FileIdentity>,
}

impl MarkMetadata {
    pub(crate) fn new(entry: &FileEntry, identity: Option<FileIdentity>) -> Self {
        Self {
            kind: entry.kind,
            size: entry.size,
            modified: entry.modified,
            identity,
        }
    }
}

/// Preserve the previous path order for confirmations and worker requests.
/// Totals are maintained here so cursor motion never walks the marks.
#[derive(Debug, Default)]
pub(crate) struct Selection {
    // Dense rows own identities. Ordered positions hold only indices, so
    // toggling a mark shifts integers instead of whole path + metadata rows.
    paths: Vec<(PathBuf, MarkMetadata)>,
    order: std::collections::VecDeque<usize>,
    snapshot: Option<Arc<()>>,
    file_bytes: u128,
    directories: usize,
}

impl Selection {
    fn recount(&mut self) {
        self.file_bytes = 0;
        self.directories = 0;
        for (_, item) in &self.paths {
            if item.kind == FileKind::Directory {
                self.directories += 1;
            } else {
                self.file_bytes += u128::from(item.size);
            }
        }
    }

    fn marked_rows(listing: &Listing) -> impl ExactSizeIterator<Item = (&Path, MarkMetadata)> {
        (0..listing.len()).map(|row| {
            let (entry, identity) = listing.get_with_identity(row).expect("visible row");
            (entry.path.as_path(), MarkMetadata::new(entry, identity))
        })
    }

    fn same_snapshot(&self, listing: &Listing) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|id| Arc::ptr_eq(id, &listing.snapshot))
    }

    pub fn select_all(&mut self, listing: &Listing) {
        let full = listing.len() == listing.files.len();
        if full && self.len() == listing.len() && self.same_snapshot(listing) {
            return;
        }
        let mut visible = Vec::with_capacity(listing.len());
        if !full && self.same_snapshot(listing) {
            visible.append(&mut self.paths);
        }
        visible.extend(Self::marked_rows(listing).map(|(path, id)| (path.to_owned(), id)));
        self.replace(visible);
        self.snapshot = Some(Arc::clone(&listing.snapshot));
        self.recount();
    }

    pub fn toggle_row(&mut self, listing: &Listing, row: usize) {
        if let Some((entry, identity)) = listing.get_with_identity(row) {
            if !self.same_snapshot(listing) {
                self.retain_visible(listing);
                self.snapshot = Some(Arc::clone(&listing.snapshot));
            }
            self.toggle_mark(entry, identity);
        }
    }

    fn replace(&mut self, mut paths: Vec<(PathBuf, MarkMetadata)>) {
        // All marks belong to one directory. Raw native ordering of names
        // agrees with Path::cmp among distinct entries under this parent.
        let mut order: Vec<_> = (0..paths.len()).collect();
        order.sort_by(|&a, &b| paths[a].0.as_os_str().cmp(paths[b].0.as_os_str()));
        apply_order(&mut order, |a, b| paths.swap(a, b));
        paths.dedup_by(|later, earlier| {
            if earlier.0.as_os_str() == later.0.as_os_str() {
                earlier.1 = later.1;
                true
            } else {
                false
            }
        });
        order.truncate(paths.len());
        self.order = order.into();
        self.paths = paths;
    }

    fn find(&self, path: &Path) -> Result<usize, usize> {
        self.order
            .binary_search_by(|&i| self.paths[i].0.as_os_str().cmp(path.as_os_str()))
    }

    fn toggle_mark(&mut self, entry: &FileEntry, identity: Option<FileIdentity>) {
        match self.find(&entry.path) {
            Ok(i) => {
                // swap_remove keeps storage dense. Redirect the last row's
                // index before moving it into the vacated slot.
                let slot = self.order.remove(i).expect("matched ordered slot");
                if slot != self.paths.len() - 1 {
                    let moved = self
                        .find(&self.paths.last().expect("nonempty marks").0)
                        .expect("last mark has a position");
                    self.order[moved] = slot;
                }
                let (_, old) = self.paths.swap_remove(slot);
                if old.kind == FileKind::Directory {
                    self.directories -= 1;
                } else {
                    self.file_bytes -= u128::from(old.size);
                }
            }
            Err(i) => {
                self.order.insert(i, self.paths.len());
                self.paths
                    .push((entry.path.clone(), MarkMetadata::new(entry, identity)));
                if entry.kind == FileKind::Directory {
                    self.directories += 1;
                } else {
                    self.file_bytes += u128::from(entry.size);
                }
            }
        }
    }

    pub fn retain_visible(&mut self, listing: &Listing) {
        if self.paths.is_empty() {
            return;
        }
        if self.same_snapshot(listing) {
            if listing.len() == listing.files.len() {
                return;
            }
            if self.len() == listing.files.len() {
                self.clear();
                self.select_all(listing);
                return;
            }
        }
        let keys: std::collections::HashSet<&Path> = self.iter().map(PathBuf::as_path).collect();
        self.replace(
            Self::marked_rows(listing)
                .filter(|(path, _)| keys.contains(path))
                .map(|(path, summary)| (path.to_owned(), summary))
                .collect(),
        );
        self.snapshot = Some(Arc::clone(&listing.snapshot));
        self.recount();
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn contains(&self, path: &Path) -> bool {
        self.order
            .binary_search_by(|&i| self.paths[i].0.as_path().cmp(path))
            .is_ok()
    }
    pub fn len(&self) -> usize {
        self.paths.len()
    }
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = &PathBuf> {
        self.order.iter().map(|&i| &self.paths[i].0)
    }
    pub fn iter_with_identity(&self) -> impl ExactSizeIterator<Item = (&PathBuf, MarkMetadata)> {
        self.order
            .iter()
            .map(|&i| (&self.paths[i].0, self.paths[i].1))
    }
    pub fn summary(&self) -> (u64, usize) {
        (
            self.file_bytes.min(u128::from(u64::MAX)) as u64,
            self.directories,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::fs;

    #[test]
    fn repeated_queries_and_backspaces_follow_the_current_sort_and_snapshot() {
        let root = tempfile::tempdir().unwrap();
        for name in ["alpha", "alpine", "atlas", "beta", "café", "实验.csv"] {
            fs::write(root.path().join(name), name).unwrap();
        }
        let (mut listing, _) = read_listing(root.path(), false).unwrap();
        for reversed in [false, true] {
            if reversed {
                listing.sort_by(|a, b| b.name.cmp(&a.name));
            }
            for query in [
                "a", "al", "a", "A", "", "a", "z", "a", "验", "CA", "验", "al",
            ] {
                listing.filter(query);
                let expected: Vec<_> = listing
                    .files
                    .iter()
                    .filter(|file| file.name_lower.contains(&query.to_lowercase()))
                    .map(|file| &file.name)
                    .collect();
                assert_eq!(
                    listing
                        .as_slice()
                        .iter()
                        .map(|file| &file.name)
                        .collect::<Vec<_>>(),
                    expected
                );
                for (row, file) in listing.iter().enumerate() {
                    assert_eq!(file.name, *expected[row]);
                    assert_eq!(
                        listing.visible_index(listing.source_index(row).unwrap()),
                        Some(row)
                    );
                }
            }
        }
        fs::write(root.path().join("also"), "new").unwrap();
        let (mut refreshed, _) = read_listing(root.path(), false).unwrap();
        refreshed.filter("al");
        assert_eq!(refreshed.len(), 3);
    }

    #[cfg(unix)]
    fn verify_identities(listing: &Listing) {
        use std::os::unix::fs::MetadataExt;
        for row in 0..listing.len() {
            let (file, identity) = listing.get_with_identity(row).unwrap();
            let metadata = fs::symlink_metadata(&file.path).unwrap();
            assert_eq!(
                identity,
                Some((metadata.dev(), metadata.ino())),
                "{}",
                file.name
            );
            assert_eq!(listing.get(row).unwrap().path, file.path);
            assert_eq!(listing.as_slice()[row].path, file.path);
            assert_eq!(
                listing.visible_index(listing.source_index(row).unwrap()),
                Some(row)
            );
        }
        assert!(listing.get_with_identity(listing.len()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn identity_follows_raw_name_through_sort_filter_reset_and_replacement() {
        use std::ffi::OsStr;
        use std::os::unix::{ffi::OsStrExt, fs::symlink};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let odd = if cfg!(target_os = "linux") {
            OsStr::from_bytes(b"odd\xff.txt")
        } else {
            OsStr::new("odd\n.txt")
        };
        fs::write(path.join(odd), "non utf8").unwrap();
        fs::write(path.join("visible.txt"), "text").unwrap();
        fs::write(path.join("visible.md"), "md").unwrap();
        fs::write(path.join(".hidden.txt"), "hidden").unwrap();
        fs::create_dir(path.join("subdir")).unwrap();
        symlink("visible.txt", path.join("alias.txt")).unwrap();
        let (mut entries, skipped) = read_listing(path, false).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(entries.len(), 5);
        verify_identities(&entries);
        let mut selection = Selection::default();
        selection.select_all(&entries);
        assert_eq!(
            selection.summary(),
            (
                entries
                    .iter()
                    .filter(|e| e.kind != FileKind::Directory)
                    .map(|e| e.size)
                    .sum(),
                1
            )
        );
        for reverse in [true, false] {
            entries.sort_by(|a, b| {
                if reverse {
                    b.size.cmp(&a.size)
                } else {
                    a.size.cmp(&b.size)
                }
            });
            verify_identities(&entries);
            for filter in [".TXT", "odd", "not-found", "visible", ""] {
                entries.filter(filter);
                verify_identities(&entries);
            }
            let expected: BTreeSet<_> = entries.iter().map(|e| e.path.clone()).collect();
            assert!(selection.iter().eq(expected.iter()));
        }
        entries.filter("odd");
        let (file, captured) = entries.get_with_identity(0).unwrap();
        assert_eq!(file.raw_name, odd);
        let captured = captured.unwrap();
        fs::rename(path.join(odd), path.join("original")).unwrap();
        fs::write(path.join(odd), "new data").unwrap();
        assert_eq!(entries.get_with_identity(0).unwrap().1, Some(captured));
        let (mut new, _) = read_listing(path, true).unwrap();
        assert_eq!(new.len(), 7);
        new.filter("odd");
        assert_ne!(new.get_with_identity(0).unwrap().1, Some(captured));
    }

    #[test]
    fn ordinary_listing_keeps_its_no_identity_contract() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("foo.txt");
        fs::write(&file, "abc").unwrap();
        let listing = Listing::new(vec![FileEntry::from_path(file).unwrap()]);
        assert_eq!(listing.get_with_identity(0).unwrap().1, None);
    }

    #[cfg(unix)]
    #[test]
    fn distinct_non_utf8_names_with_the_same_display_text_keep_their_own_identities() {
        use std::os::unix::ffi::OsStringExt;
        // Some Unix filesystems reject invalid UTF-8. Construct that pair
        // in memory so both macOS and Linux check the exact byte identity.
        let root = tempfile::tempdir().unwrap();
        let mut listing = Listing::default();
        for (index, byte) in [0xff, 0xfe].into_iter().enumerate() {
            let raw = std::ffi::OsString::from_vec(vec![b'x', byte]);
            let name = crate::fs_core::display_os_str(&raw);
            listing.files.push(FileEntry {
                path: root.path().join(&raw),
                raw_name: raw,
                name_lower: name.to_lowercase(),
                name,
                kind: FileKind::File,
                size: index as u64,
                readonly: false,
                modified: None,
                symlink_target: None,
            });
            listing.identities.push((7, u64::from(byte)));
        }
        listing.sort_by(FileEntry::by_kind_name);
        assert_eq!(listing.get(0).unwrap().size, 0);
        listing.sort_by(|a, b| b.size.cmp(&a.size));
        listing.filter("X");
        for row in 0..2 {
            let (entry, identity) = listing.get_with_identity(row).unwrap();
            assert_eq!(
                identity,
                Some((7, u64::from(entry.raw_name.as_encoded_bytes()[1])))
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn marks_stay_in_path_order_and_refresh_identity_and_totals_on_new_listing() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [("z.csv", "1"), ("A.txt", "22"), ("B.csv", "333")] {
            fs::write(dir.path().join(path), text).unwrap();
        }
        fs::create_dir(dir.path().join("subdir")).unwrap();
        let (mut listing, _) = read_listing(dir.path(), false).unwrap();
        let mut marked = Selection::default();
        marked.toggle_row(&listing, 0);
        marked.select_all(&listing);
        assert_eq!(marked.summary(), (6, 1));
        let before = marked
            .iter_with_identity()
            .map(|(path, identity)| (path.clone(), identity))
            .collect::<Vec<_>>();
        listing.sort_by(|a, b| b.size.cmp(&a.size));
        marked.select_all(&listing);
        assert!(
            before
                .iter()
                .map(|(path, record)| (path, *record))
                .eq(marked.iter_with_identity())
        );
        listing.filter(".csv");
        marked.retain_visible(&listing);
        assert_eq!(marked.summary(), (4, 0));
        assert_eq!(marked.len(), 2);
        let (first, old) = marked.iter_with_identity().next().unwrap();
        assert!(first.ends_with("B.csv"));
        let changed = dir.path().join("B.csv");
        fs::rename(&changed, dir.path().join("previous")).unwrap();
        fs::write(&changed, "different").unwrap();
        assert_eq!(marked.iter_with_identity().next().unwrap().1, old);
        let (fresh, _) = read_listing(dir.path(), false).unwrap();
        marked.retain_visible(&fresh);
        let (_, new) = marked.iter_with_identity().next().unwrap();
        assert_ne!(old.identity, new.identity);
        let metadata = fs::symlink_metadata(&changed).unwrap();
        assert_eq!(new.identity, Some((metadata.dev(), metadata.ino())));
        assert_eq!(new.modified, metadata.modified().ok());
        assert_eq!(new.size, 9);
        assert_eq!(marked.summary(), (10, 0));
        marked.toggle_row(
            &fresh,
            fresh.iter().position(|row| row.name == "B.csv").unwrap(),
        );
        assert_eq!(marked.summary(), (1, 0));
    }
    #[test]
    fn sparse_changes_after_full_selection_preserve_order_and_file_identity() {
        use std::collections::BTreeMap;
        let root = tempfile::tempdir().unwrap();
        for name in [
            "A.log", "o.csv", "中.csv", "✨.csv", "012.txt", "a.log-1", "beta", "42.md", "c.csv",
        ] {
            fs::write(root.path().join(name), name).unwrap();
        }
        let (mut listing, _) = read_listing(root.path(), false).unwrap();
        let mut marks = Selection::default();
        let mut expected = BTreeMap::new();
        for step in 0..120 {
            if step % 23 == 0 {
                listing.sort_by(|a, b| b.size.cmp(&a.size));
            }
            if step % 17 == 0 {
                listing.filter(if step % 34 == 0 { ".csv" } else { "" });
                marks.retain_visible(&listing);
                expected.retain(|path, _| listing.iter().any(|e| &e.path == path));
            }
            if step % 7 == 0 {
                marks.select_all(&listing);
                for row in 0..listing.len() {
                    let (entry, id) = listing.get_with_identity(row).unwrap();
                    expected.insert(entry.path.clone(), MarkMetadata::new(entry, id));
                }
            } else {
                let row = (step * 13 + 5) % listing.len();
                marks.toggle_row(&listing, row);
                let (entry, id) = listing.get_with_identity(row).unwrap();
                if expected.remove(&entry.path).is_none() {
                    expected.insert(entry.path.clone(), MarkMetadata::new(entry, id));
                }
            }
            assert!(marks.iter().eq(expected.keys()));
            assert!(
                marks
                    .iter_with_identity()
                    .eq(expected.iter().map(|(p, id)| (p, *id)))
            );
            assert_eq!(
                marks.summary(),
                (expected.values().map(|m| m.size).sum(), 0)
            );
            assert!(
                listing
                    .iter()
                    .all(|e| marks.contains(&e.path) == expected.contains_key(&e.path))
            );
        }
    }
}
