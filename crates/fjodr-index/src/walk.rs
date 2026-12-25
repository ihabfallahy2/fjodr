use super::{
    ScanOptions, ScanStats,
    segment::{ROOT, Row},
};
use rustix::fs::{self, AtFlags, Dir, FileType, Mode, OFlags, ResolveFlags};
use std::{
    ffi::OsStr,
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex},
};

struct Job {
    path: PathBuf,
    id: u32,
    penalty: u16,
    depth: u16,
}
#[derive(Default)]
struct State {
    jobs: Vec<Job>,
    active: usize,
    rows: Vec<Row>,
    stats: ScanStats,
}

const FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);
pub fn walk(
    root: &Path,
    out: &Path,
    opt: &ScanOptions,
    mode: crate::ScanMode,
) -> io::Result<(Vec<Row>, ScanStats)> {
    use std::os::unix::fs::MetadataExt;
    let denied: std::collections::HashSet<_> = opt
        .exclude_paths
        .iter()
        .filter_map(|p| p.symlink_metadata().ok())
        .map(|m| (m.dev(), m.ino()))
        .collect();
    let fd = fs::openat2(
        fs::CWD,
        root,
        FLAGS,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )?;
    let root_stat = fs::fstat(&fd)?;
    let dev = root_stat.st_dev;
    if denied.contains(&(dev, root_stat.st_ino))
        || opt.exclude_paths.iter().any(|p| root.starts_with(p))
    {
        return Ok((vec![], ScanStats::default()));
    }
    let state = Mutex::new(State {
        jobs: vec![Job {
            path: root.into(),
            id: ROOT,
            penalty: 0,
            depth: 0,
        }],
        ..State::default()
    });
    let wake = Condvar::new();
    let earlier = if mode.reuse {
        crate::Index::open(out, root)
            .map(|i| crate::search::known(&i))
            .unwrap_or_default()
    } else {
        Default::default()
    };
    let worker = || loop {
        let job = {
            let mut st = state.lock().unwrap();
            loop {
                if let Some(job) = st.jobs.pop() {
                    st.active += 1;
                    break job;
                }
                if st.active == 0 {
                    return;
                }
                st = wake.wait(st).unwrap();
            }
        };
        let mut rows = Vec::new();
        let mut jobs = Vec::new();
        let mut skipped = 0;
        let mut read = || -> io::Result<()> {
            let path = job.path.strip_prefix(root).unwrap();
            let dir = if path.as_os_str().is_empty() {
                Dir::read_from(&fd)?
            } else {
                Dir::new(fs::openat2(
                    &fd,
                    path,
                    FLAGS,
                    Mode::empty(),
                    ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV | ResolveFlags::BENEATH,
                )?)?
            };
            let handle = if mode.names_only {
                None
            } else {
                Some(rustix::io::dup(dir.fd()?)?)
            };
            let mut entries = Vec::new();
            for entry in dir {
                entries.push(entry?);
            }
            if mode.rotational {
                entries.sort_unstable_by_key(|e| e.ino());
            }
            for entry in entries {
                let name = OsStr::from_bytes(entry.file_name().to_bytes());
                if name == "."
                    || name == ".."
                    || opt.exclude_names.iter().any(|n| name == n.as_str())
                {
                    continue;
                }
                let path = job.path.join(name);
                if path == out || opt.exclude_paths.contains(&path) {
                    continue;
                }
                let (is_dir, size, modified) = if mode.names_only {
                    let kind = entry.file_type();
                    let is_dir = if kind == FileType::Directory {
                        true
                    } else if kind == FileType::Unknown {
                        fs::openat2(
                            &fd,
                            path.strip_prefix(root).unwrap_or(&path),
                            FLAGS,
                            Mode::empty(),
                            ResolveFlags::NO_SYMLINKS
                                | ResolveFlags::NO_XDEV
                                | ResolveFlags::BENEATH,
                        )
                        .is_ok()
                    } else if kind == FileType::RegularFile || kind == FileType::Symlink {
                        false
                    } else {
                        continue;
                    };
                    (is_dir, 0, 0)
                } else if let Some(&known) = earlier.get(&path).filter(|(is_dir, _, modified)| {
                    let kind = entry.file_type();
                    *modified != 0
                        && kind != FileType::Unknown
                        && *is_dir == (kind == FileType::Directory)
                }) {
                    known
                } else {
                    let Ok(st) = fs::statat(
                        handle.as_ref().unwrap(),
                        entry.file_name(),
                        AtFlags::SYMLINK_NOFOLLOW,
                    ) else {
                        skipped += 1;
                        continue;
                    };
                    if st.st_dev != dev || denied.contains(&(st.st_dev, st.st_ino)) {
                        continue;
                    }
                    (
                        FileType::from_raw_mode(st.st_mode) == FileType::Directory,
                        st.st_size as u64,
                        st.st_mtime,
                    )
                };
                let penalty = job.penalty.max(match name.to_str().unwrap_or("") {
                    ".cache"
                    | "node_modules"
                    | "Windows"
                    | "Program Files"
                    | "Program Files (x86)"
                    | "AppData"
                    | "System Volume Information"
                    | "usr"
                    | "proc"
                    | "sys"
                    | "var" => 4000,
                    _ if name.as_bytes().starts_with(b".") => 2000,
                    _ => 0,
                });
                let depth = job.depth + 1;
                let home = opt.home.as_ref().is_some_and(|p| path.starts_with(p));
                if is_dir {
                    jobs.push(Job {
                        path,
                        id: rows.len() as u32,
                        penalty,
                        depth,
                    })
                }
                rows.push(Row {
                    name: name.as_bytes().to_vec(),
                    parent: job.id,
                    size,
                    modified,
                    is_dir,
                    depth,
                    quality: 6000 - penalty - if home { 0 } else { 1000 } - depth.min(100) * 5,
                });
            }
            Ok(())
        };
        if read().is_err() {
            skipped += 1
        }
        let mut st = state.lock().unwrap();
        let base = st.rows.len() as u32;
        for mut j in jobs {
            j.id += base;
            st.jobs.push(j)
        }
        st.rows.extend(rows);
        st.stats.skipped += skipped;
        st.active -= 1;
        wake.notify_all();
    };
    let n = if opt.threads == 0 {
        std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(4)
    } else {
        opt.threads.min(32)
    };
    std::thread::scope(|s| {
        for _ in 1..n {
            s.spawn(worker);
        }
        worker()
    });
    let mut st = state.into_inner().unwrap();
    st.stats.entries = st.rows.len() as u64;
    Ok((st.rows, st.stats))
}
