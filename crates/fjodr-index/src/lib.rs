//! File index and search.
mod search;
mod segment;
use std::collections::{HashMap, HashSet};
mod text;
mod walk;

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct ScanOptions {
    /// Directory names never entered, such as `node_modules`.
    pub exclude_names: Vec<String>,
    /// Absolute paths never entered.
    pub exclude_paths: Vec<PathBuf>,
    /// Home folder, whose visible files rank above the rest.
    pub home: Option<PathBuf>,
    /// Scanning threads; 0 chooses. Rotational drives should use 1 or 2.
    pub threads: usize,
}

/// Extra scan behaviour that does not belong in the stored policy.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScanMode {
    /// Names and kinds from directory entries only; size and date stay 0 (unknown).
    pub names_only: bool,
    /// Sort each folder's `stat` calls by inode number.
    pub rotational: bool,
    /// Take size and date from the earlier segment for entries it already has. For file systems
    /// that search the whole folder again for each `stat`.
    pub reuse: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ScanStats {
    pub entries: u64,
    /// Entries or folders that could not be read.
    pub skipped: u64,
}

/// Walks one file system, without crossing into others, and writes a segment to `out`
/// atomically (temporary file, then rename). Meant to run in its own short-lived process, so
/// its memory goes back to the system.
pub fn scan(root: &Path, out: &Path, options: &ScanOptions) -> std::io::Result<ScanStats> {
    scan_mode(root, out, options, ScanMode::default())
}

/// Like [`scan`], with a names-only first pass or rotational `stat` order.
pub fn scan_mode(
    root: &Path,
    out: &Path,
    options: &ScanOptions,
    mode: ScanMode,
) -> std::io::Result<ScanStats> {
    let (rows, stats) = walk::walk(root, out, options, mode)?;
    segment::write(out, rows)?;
    Ok(stats)
}

/// One hit, ready to show. Search never touches the indexed drive, which may be asleep.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: i64,
    /// Comparable between segments; higher is better.
    pub score: i32,
    /// Matched half-open byte ranges of the file name (lossy UTF-8 form).
    pub matches: Vec<(u32, u32)>,
}

/// A change seen after the scan. Paths are absolute.
#[derive(Debug, Clone)]
pub enum Change {
    /// Created, moved in or modified.
    Upsert {
        path: PathBuf,
        is_dir: bool,
        size: u64,
        modified: i64,
    },
    /// Removed or moved away, with everything below it.
    Remove { path: PathBuf },
}

/// A memory-mapped segment plus the changes since its scan. `search` takes `&self` and may run
/// from several threads.
pub struct Index {
    segment: segment::Segment,
    root: PathBuf,
    removed: HashSet<PathBuf>,
    updated: HashMap<PathBuf, Fresh>,
}

/// A changed entry, prepared once so that a search does not fold it again.
struct Fresh {
    /// Kind, size and date.
    meta: (bool, u64, i64),
    folded: String,
    hidden: bool,
}

impl Index {
    /// Opens a segment written by `scan`. A damaged or old one is an error, never a panic or
    /// undefined behaviour. `root` is where the drive is mounted now, which can differ from
    /// where it was when scanned.
    pub fn open(segment: &Path, root: &Path) -> std::io::Result<Index> {
        Ok(Self {
            segment: segment::Segment::open(segment)?,
            root: root.into(),
            removed: HashSet::new(),
            updated: HashMap::new(),
        })
    }

    /// Entries in the immutable scan, before pending changes.
    pub fn len(&self) -> u64 {
        self.segment.n as u64
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Best `limit` hits, best first. Words are separated by spaces and all must match: at least
    /// one in the name, the others in the name or any folder above. Case and accents are ignored.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        search::run(self, query, limit)
    }

    /// Exact path, including overlay changes. Search never touches the indexed drive.
    pub fn lookup(&self, path: &Path) -> Option<Hit> {
        search::lookup(self, path)
    }

    pub fn apply(&mut self, change: Change) {
        match change {
            Change::Remove { path } if path.starts_with(&self.root) => {
                self.updated.retain(|p, _| !p.starts_with(&path));
                self.removed.retain(|p| !p.starts_with(&path));
                self.removed.insert(path);
            }
            Change::Upsert {
                path,
                is_dir,
                size,
                modified,
            } if path.starts_with(&self.root) => {
                let fresh = Fresh {
                    meta: (is_dir, size, modified),
                    folded: text::fold(&path.to_string_lossy()),
                    hidden: path
                        .components()
                        .any(|c| c.as_os_str().as_encoded_bytes().starts_with(b".")),
                };
                self.updated.insert(path, fresh);
            }
            _ => {}
        }
    }

    /// Changes held in memory; past a few thousand the caller rescans.
    pub fn pending(&self) -> usize {
        self.removed.len() + self.updated.len()
    }
}
