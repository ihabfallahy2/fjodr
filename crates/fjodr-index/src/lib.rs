//! File index and search.
mod segment;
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
    let (rows, stats) = walk::walk(root, out, options)?;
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
    /// Matched byte ranges of the file name (lossy UTF-8 form).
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
pub struct Index {}

impl Index {
    /// Opens a segment written by `scan`. A damaged or old one is an error, never a panic or
    /// undefined behaviour. `root` is where the drive is mounted now, which can differ from
    /// where it was when scanned.
    pub fn open(_segment: &Path, _root: &Path) -> std::io::Result<Index> {
        todo!()
    }

    pub fn len(&self) -> u64 {
        todo!()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Best `limit` hits, best first. Words are separated by spaces and all must match: at least
    /// one in the name, the others in the name or any folder above. Case and accents are ignored.
    pub fn search(&self, _query: &str, _limit: usize) -> Vec<Hit> {
        todo!()
    }

    pub fn apply(&mut self, _change: Change) {
        todo!()
    }

    /// Changes held in memory; past a few thousand the caller rescans.
    pub fn pending(&self) -> usize {
        todo!()
    }
}
