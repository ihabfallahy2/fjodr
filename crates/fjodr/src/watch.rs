use crate::{
    catalog::{Catalog, Volume},
    config,
    desktop::apps,
    drives, policy,
};
use fjodr_index::Change;
use std::{
    collections::{HashMap, HashSet, VecDeque, hash_map::Entry},
    ffi::{CString, OsStr},
    fs,
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Path, PathBuf},
    time::Instant,
};
/// Above this, a scan is cheaper than single changes. The overlay takes 4096 before a scan.
const WALK_LIMIT: usize = 4000;
/// Each watch costs about 1 KiB of kernel memory.
const WATCH_LIMIT: usize = 200_000;
pub struct Watch {
    pub file: fs::File,
    dirs: HashMap<i32, PathBuf>,
    todo: VecDeque<PathBuf>,
    budget: usize,
    /// Volumes with every folder watched, or on the way to it.
    roots: HashSet<PathBuf>,
    /// Volumes where some folder has no watch.
    gaps: HashSet<PathBuf>,
    apps: Vec<PathBuf>,
    control: HashSet<PathBuf>,
}
#[derive(Default)]
pub struct Events {
    pub rebuild: bool,
    pub reload: bool,
    pub apps: bool,
}
fn watch_cap() -> usize {
    let max = fs::read_to_string("/proc/sys/fs/inotify/max_user_watches")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(8192);
    (max / 2).clamp(1, WATCH_LIMIT)
}
impl Watch {
    pub fn new(cat: &Catalog) -> io::Result<Self> {
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let half = watch_cap();
        let mut w = Self {
            file: unsafe { fs::File::from_raw_fd(fd) },
            dirs: HashMap::new(),
            todo: VecDeque::new(),
            budget: cat
                .config
                .read()
                .unwrap()
                .watch_budget
                .unwrap_or(half)
                .min(half),
            roots: HashSet::new(),
            gaps: HashSet::new(),
            apps: apps::watch_dirs(&cat.home),
            control: HashSet::new(),
        };
        for p in [config::file(&cat.home), drives::source()] {
            if p.starts_with("/proc") {
                continue;
            }
            for ancestor in p.ancestors().skip(1) {
                w.control.insert(ancestor.into());
                if w.add(ancestor).is_some() {
                    break;
                }
            }
        }
        for p in w.apps.clone() {
            w.add(&p);
        }
        w.budget += w.dirs.len();
        // External volumes follow after their scan (`follow`): their folders are then in the
        // kernel's cache and the disk does not seek for two readers at once.
        let vs = cat.volumes.lock().unwrap();
        let mut seeds: Vec<_> = vs
            .iter()
            .filter(|v| !v.mount.external)
            .map(|v| v.mount.root.clone())
            .collect();
        drop(vs);
        seeds.sort();
        w.seed(cat, cat.home.clone());
        for root in seeds {
            w.follow(cat, root)
        }
        Ok(w)
    }
    /// Starts to watch a volume, if it is not watched yet.
    pub fn follow(&mut self, cat: &Catalog, root: PathBuf) {
        if self.roots.insert(root.clone()) {
            self.seed(cat, root)
        }
    }
    fn seed(&mut self, cat: &Catalog, dir: PathBuf) {
        if let Some(root) = eligible(&cat.volumes.lock().unwrap(), &dir, true) {
            self.watch_dir(dir, &root)
        }
    }
    fn watch_dir(&mut self, dir: PathBuf, root: &Path) {
        if self.dirs.len() >= self.budget {
            self.gaps.insert(root.into());
            return;
        }
        match self.add(&dir) {
            Some(true) => self.todo.push_back(dir),
            Some(false) => {}
            None => {
                // A folder that is already gone leaves no gap.
                if dir.is_dir() {
                    self.gaps.insert(root.into());
                }
            }
        }
    }
    /// `Some(true)` for a new watch, `Some(false)` for a folder that already had one.
    fn add(&mut self, p: &Path) -> Option<bool> {
        let s = CString::new(p.as_os_str().as_bytes()).ok()?;
        let mask = libc::IN_CREATE
            | libc::IN_DELETE
            | libc::IN_MOVED_FROM
            | libc::IN_MOVED_TO
            | libc::IN_CLOSE_WRITE
            | libc::IN_ATTRIB
            | libc::IN_DELETE_SELF
            | libc::IN_MOVE_SELF
            | libc::IN_ONLYDIR
            | libc::IN_DONT_FOLLOW;
        let wd = unsafe { libc::inotify_add_watch(self.file.as_raw_fd(), s.as_ptr(), mask) };
        if wd < 0 {
            return None;
        }
        match self.dirs.entry(wd) {
            Entry::Vacant(e) => {
                e.insert(p.to_owned());
                Some(true)
            }
            Entry::Occupied(_) => Some(false),
        }
    }
    /// A folder moved away: its watches would report old paths.
    fn forget(&mut self, dir: &Path) {
        let fd = self.file.as_raw_fd();
        self.dirs.retain(|wd, p| {
            let keep = !p.starts_with(dir);
            if !keep {
                unsafe { libc::inotify_rm_watch(fd, *wd) };
            }
            keep
        });
        self.todo.retain(|p| !p.starts_with(dir));
    }
    /// Watches some more folders. True while there are more to do.
    pub fn expand(&mut self, cat: &Catalog) -> bool {
        for _ in 0..16 {
            let Some(dir) = self.todo.pop_front() else {
                break;
            };
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let children: Vec<_> = entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path())
                .collect();
            for path in children {
                self.seed(cat, path)
            }
        }
        !self.todo.is_empty()
    }
    /// True when every eligible folder of the volume has a watch.
    pub fn covers(&self, root: &Path) -> bool {
        self.todo.is_empty() && self.roots.contains(root) && !self.gaps.contains(root)
    }
    pub fn drain(&mut self, cat: &Catalog) -> io::Result<Events> {
        let mut out = Events::default();
        let mut changes = HashMap::new();
        let mut buf = [0u8; 65536];
        for _ in 0..8 {
            let n = match self.file.read(&mut buf) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            };
            let mut pos = 0;
            while pos < n {
                // Linux returns complete, padded inotify records.
                let e = unsafe {
                    buf.as_ptr()
                        .add(pos)
                        .cast::<libc::inotify_event>()
                        .read_unaligned()
                };
                pos += size_of::<libc::inotify_event>();
                let raw = &buf[pos..pos + e.len as usize];
                pos += raw.len();
                if e.mask & libc::IN_Q_OVERFLOW != 0 {
                    out.rebuild = true;
                    out.reload = true;
                    out.apps = true;
                    for v in cat.volumes.lock().unwrap().iter_mut() {
                        v.due = Some(Instant::now())
                    }
                    continue;
                }
                let Some(dir) = self.dirs.get(&e.wd) else {
                    continue;
                };
                if e.mask
                    & (libc::IN_MOVE_SELF
                        | libc::IN_DELETE_SELF
                        | libc::IN_IGNORED
                        | libc::IN_UNMOUNT)
                    != 0
                {
                    // Only the few folders we depend on need a new start. The rest of a
                    // deleted or moved folder is handled by the event of its parent.
                    let (control, app) = (self.control.contains(dir), self.apps.contains(dir));
                    out.reload |= control;
                    out.apps |= app;
                    out.rebuild |= control || app || self.roots.contains(dir);
                    if e.mask & libc::IN_IGNORED != 0 {
                        self.dirs.remove(&e.wd);
                    }
                    continue;
                }
                let name = OsStr::from_bytes(raw.split(|b| *b == 0).next().unwrap());
                let path = dir.join(name);
                if self.apps.contains(dir) {
                    out.apps = true
                }
                if (e.mask & libc::IN_CREATE == 0 || e.mask & libc::IN_ISDIR != 0)
                    && self.control.contains(dir)
                    && (path == drives::source() || config::file(&cat.home).starts_with(&path))
                {
                    out.reload = true;
                    out.rebuild = true;
                }
                if e.mask & libc::IN_ISDIR != 0 && e.mask & libc::IN_MOVED_FROM != 0 {
                    self.forget(&path)
                }
                *changes.entry(path).or_insert(0) |= e.mask;
            }
        }
        for (path, mask) in changes {
            let dir = mask & libc::IN_ISDIR != 0;
            let Some(root) = eligible(&cat.volumes.lock().unwrap(), &path, dir) else {
                continue;
            };
            let change = if let Ok(m) = path.symlink_metadata() {
                if m.is_dir() {
                    self.watch_dir(path.clone(), &root)
                }
                Change::Upsert {
                    path: path.clone(),
                    is_dir: m.is_dir(),
                    size: m.len(),
                    modified: m.mtime(),
                }
            } else {
                Change::Remove { path: path.clone() }
            };
            let moved_in = dir && mask & (libc::IN_MOVED_TO | libc::IN_CREATE) != 0;
            // Read the disk without the lock: searches must not wait for it.
            let below = if moved_in {
                let policy =
                    owner(&mut cat.volumes.lock().unwrap(), &path).map(|v| v.policy.clone());
                policy.map(|policy| tree(&policy, &path))
            } else {
                None
            };
            let mut vs = cat.volumes.lock().unwrap();
            if let Some(v) = owner(&mut vs, &path) {
                apply_change(v, change);
                match below {
                    Some(Some(changes)) => {
                        for change in changes {
                            apply_change(v, change)
                        }
                    }
                    Some(None) if v.failures == 0 => v.due = Some(Instant::now()),
                    _ => {}
                }
            }
        }
        Ok(out)
    }
}
fn apply_change(v: &mut Volume, change: Change) {
    if !v.dirty {
        v.dirty = fs::File::create_new(v.segment.with_extension("dirty")).is_ok()
            || v.segment.with_extension("dirty").exists();
    }
    if v.busy || v.opening {
        if v.changes.len() < 4096 {
            v.changes.push(change.clone())
        } else {
            v.due = Some(Instant::now())
        }
    }
    if let Some(index) = &v.index {
        let mut index = index.write().unwrap();
        if index.pending() < 8192 {
            index.apply(change)
        }
        if index.pending() >= 4096 && !v.busy && v.failures == 0 {
            v.due = Some(Instant::now())
        }
    }
}
/// Everything below a folder that just arrived, or `None` when it is too much.
fn tree(policy: &fjodr_index::ScanOptions, root: &Path) -> Option<Vec<Change>> {
    let mut out = vec![];
    let Ok(dev) = root.symlink_metadata().map(|m| m.dev()) else {
        return Some(out);
    };
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(m) = path.symlink_metadata() else {
                continue;
            };
            if m.dev() != dev || !policy::allowed(policy, &path, m.is_dir()) {
                continue;
            }
            if out.len() == WALK_LIMIT {
                return None;
            }
            if m.is_dir() {
                todo.push(path.clone())
            }
            out.push(Change::Upsert {
                path,
                is_dir: m.is_dir(),
                size: m.len(),
                modified: m.mtime(),
            })
        }
    }
    Some(out)
}
fn owner<'a>(vs: &'a mut [Volume], p: &Path) -> Option<&'a mut Volume> {
    vs.iter_mut()
        .filter(|v| p.starts_with(&v.mount.root))
        .max_by_key(|v| v.mount.root.as_os_str().len())
}
/// The volume that indexes this path, or `None` when it is left out.
fn eligible(vs: &[Volume], p: &Path, dir: bool) -> Option<PathBuf> {
    vs.iter()
        .filter(|v| p.starts_with(&v.mount.root))
        .max_by_key(|v| v.mount.root.as_os_str().len())
        .filter(|v| policy::allowed(&v.policy, p, dir))
        .map(|v| v.mount.root.clone())
}
