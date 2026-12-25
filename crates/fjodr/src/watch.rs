use crate::{
    catalog::{Catalog, Volume},
    config,
    desktop::apps,
    drives, policy,
};
use fjodr_index::Change;
use std::{
    collections::{HashMap, HashSet, VecDeque},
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
pub struct Watch {
    pub file: fs::File,
    dirs: HashMap<i32, PathBuf>,
    todo: VecDeque<PathBuf>,
    seen: HashSet<PathBuf>,
    budget: usize,
    apps: Vec<PathBuf>,
    control: HashSet<PathBuf>,
}
#[derive(Default)]
pub struct Events {
    pub rebuild: bool,
    pub reload: bool,
    pub apps: bool,
}
impl Watch {
    pub fn new(cat: &Catalog) -> io::Result<Self> {
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let cap = fs::read_to_string("/proc/sys/fs/inotify/max_user_watches")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(8192)
            / 8;
        let mut w = Self {
            file: unsafe { fs::File::from_raw_fd(fd) },
            dirs: HashMap::new(),
            seen: HashSet::new(),
            todo: VecDeque::new(),
            budget: cat
                .config
                .read()
                .unwrap()
                .watch_budget
                .unwrap_or(4096)
                .min(cap),
            apps: apps::watch_dirs(&cat.home),
            control: HashSet::new(),
        };
        for p in [config::file(&cat.home), drives::source()] {
            if p.starts_with("/proc") {
                continue;
            }
            for ancestor in p.ancestors().skip(1) {
                w.control.insert(ancestor.into());
                if w.add(ancestor) {
                    break;
                }
            }
        }
        for p in w.apps.clone() {
            w.add(&p);
        }
        w.budget += w.dirs.len();
        let vs = cat.volumes.lock().unwrap();
        for p in std::iter::once(&cat.home).chain(vs.iter().map(|v| &v.mount.root)) {
            if eligible(&vs, p, true) && w.dirs.len() < w.budget && w.add(p) {
                w.todo.push_back(p.clone())
            }
        }
        Ok(w)
    }
    fn add(&mut self, p: &Path) -> bool {
        if !self.seen.insert(p.into()) {
            return true;
        }
        let Ok(s) = CString::new(p.as_os_str().as_bytes()) else {
            return false;
        };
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
            self.seen.remove(p);
            return false;
        }
        self.dirs.insert(wd, p.to_owned());
        true
    }
    pub fn expand(&mut self, cat: &Catalog) -> bool {
        for _ in 0..16 {
            if self.dirs.len() >= self.budget {
                self.todo.clear();
                return false;
            }
            let Some(p) = self.todo.pop_front() else {
                return false;
            };
            if p == Path::new("/")
                || (!p.starts_with(&cat.home)
                    && !cat
                        .config
                        .read()
                        .unwrap()
                        .roots
                        .iter()
                        .any(|r| p.starts_with(r)))
            {
                continue;
            }
            let Ok(entries) = fs::read_dir(&p) else {
                continue;
            };
            let mut children = vec![];
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|t| t.is_dir())
                    && !entry.file_name().as_bytes().starts_with(b".")
                {
                    children.push(entry.path())
                }
                if children.len() >= self.budget {
                    break;
                }
            }
            for path in children {
                if self.dirs.len() >= self.budget {
                    break;
                }
                if eligible(&cat.volumes.lock().unwrap(), &path, true) && self.add(&path) {
                    self.todo.push_back(path)
                }
            }
        }
        !self.todo.is_empty()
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
                    out.rebuild = true;
                    out.reload |= self.control.contains(dir);
                    out.apps |= self.apps.contains(dir);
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
                if e.mask & libc::IN_ISDIR != 0
                    && e.mask & (libc::IN_MOVED_FROM | libc::IN_DELETE) != 0
                {
                    out.rebuild = true
                }
                changes.insert(path, e.mask);
            }
        }
        for (path, mask) in changes {
            let dir = mask & libc::IN_ISDIR != 0;
            if !eligible(&cat.volumes.lock().unwrap(), &path, dir) {
                continue;
            }
            let change = if let Ok(m) = path.symlink_metadata() {
                if m.is_dir() && self.dirs.len() < self.budget && self.add(&path) {
                    self.todo.push_front(path.clone())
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
            let mut vs = cat.volumes.lock().unwrap();
            if let Some(v) = owner(&mut vs, &path) {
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
                if dir && v.failures == 0 && mask & (libc::IN_MOVED_TO | libc::IN_CREATE) != 0 {
                    v.due = Some(Instant::now())
                }
            }
        }
        Ok(out)
    }
}
fn owner<'a>(vs: &'a mut [Volume], p: &Path) -> Option<&'a mut Volume> {
    vs.iter_mut()
        .filter(|v| p.starts_with(&v.mount.root))
        .max_by_key(|v| v.mount.root.as_os_str().len())
}
fn eligible(vs: &[Volume], p: &Path, dir: bool) -> bool {
    vs.iter()
        .filter(|v| p.starts_with(&v.mount.root))
        .max_by_key(|v| v.mount.root.as_os_str().len())
        .is_some_and(|v| policy::allowed(&v.policy, p, dir))
}
