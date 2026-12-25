use crate::{
    catalog::{Catalog, Volume, now},
    config::Config,
    desktop::apps,
    drives, policy,
    watch::Watch,
};
use fjodr_index::Index;
use std::{
    cmp::Reverse,
    fs, io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{fs::MetadataExt, net::UnixDatagram, process::CommandExt},
    },
    process::{Child, Command, Stdio},
    sync::{Arc, RwLock, mpsc},
    thread,
    time::{Duration, Instant},
};
const PERIOD: u64 = 21600;
struct Scan {
    child: Child,
    pidfd: OwnedFd,
    id: u64,
}
impl Drop for Scan {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn start(v: &Volume) -> io::Result<Scan> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("scan")
        .arg(&v.mount.root)
        .arg(&v.segment)
        .stdout(Stdio::null());
    let parent = std::process::id();
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
                || libc::getppid() as u32 != parent
            {
                return Err(io::Error::other("scan parent gone"));
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id(), 0) as i32 };
    if fd < 0 {
        let err = io::Error::last_os_error();
        let _ = child.kill();
        let _ = child.wait();
        return Err(err);
    }
    Ok(Scan {
        child,
        pidfd: unsafe { OwnedFd::from_raw_fd(fd) },
        id: v.generation,
    })
}
fn failure(v: &mut Volume) {
    v.busy = false;
    v.opening = false;
    v.failures = (v.failures + 1).min(7);
    v.due = Some(Instant::now() + Duration::from_secs(60 << (v.failures - 1)))
}
type Opened = (u64, bool, io::Result<(Index, i64)>);
struct Monitor {
    cat: Arc<Catalog>,
    send: mpsc::Sender<Opened>,
    wake: Arc<UnixDatagram>,
    next: u64,
}
impl Monitor {
    fn open(&self, v: &Volume, initial: bool) {
        let (path, root, id) = (v.segment.clone(), v.mount.root.clone(), v.generation);
        let tx = self.send.clone();
        let wake = self.wake.clone();
        thread::spawn(move || {
            let result = Index::open(&path, &root).and_then(|i| Ok((i, path.metadata()?.mtime())));
            let _ = tx.send((id, initial, result));
            let _ = wake.send(&[1]);
        });
    }
    fn reconcile(&mut self, reset: bool) -> io::Result<()> {
        let c = self.cat.config.read().unwrap();
        let mounts = drives::list(&c)?;
        let mut vs = self.cat.volumes.lock().unwrap();
        vs.retain(|v| !reset && mounts.contains(&v.mount));
        for m in mounts {
            if vs.iter().any(|v| v.mount == m) {
                continue;
            }
            self.next += 1;
            let policy = policy::scan_options(&self.cat.home, &m.root, &c);
            let name = format!(
                "{}-{}.seg",
                m.id,
                drives::hash((&policy.exclude_names, &policy.exclude_paths))
            );
            let v = Volume {
                mount: m,
                segment: self.cat.home.join(".cache/fjodr").join(name),
                policy: Arc::new(policy),
                index: None,
                scanned: None,
                due: None,
                opening: true,
                busy: false,
                dirty: false,
                failures: 0,
                changes: vec![],
                generation: self.next,
            };
            self.open(&v, true);
            vs.push(v);
        }
        Ok(())
    }
    fn finish(&self, (id, initial, result): Opened) {
        let mut vs = self.cat.volumes.lock().unwrap();
        let Some(v) = vs.iter_mut().find(|v| v.generation == id) else {
            return;
        };
        v.busy = false;
        v.opening = false;
        match result {
            Ok((mut index, time)) => {
                // The overlay is in memory. A restart must repair a segment that had edits.
                let marker = v.segment.with_extension("dirty");
                if initial && marker.exists() {
                    v.due = Some(Instant::now());
                    v.dirty = true
                }
                if !initial && v.changes.is_empty() {
                    let _ = fs::remove_file(marker);
                    v.dirty = false
                }
                for change in v.changes.drain(..) {
                    index.apply(change)
                }
                v.index = Some(Arc::new(RwLock::new(index)));
                v.scanned = Some(time);
                v.failures = 0;
                if v.due.is_none() {
                    if initial && v.mount.external {
                        v.due = Some(Instant::now())
                    } else if !v.mount.external {
                        let age = now().saturating_sub(time).max(0) as u64;
                        v.due =
                            Some(Instant::now() + Duration::from_secs(PERIOD.saturating_sub(age)))
                    }
                }
            }
            Err(_) if initial => v.due = Some(Instant::now()),
            Err(_) => failure(v),
        }
    }
}
fn pollfd(fd: i32, events: i16) -> libc::pollfd {
    libc::pollfd {
        fd,
        events,
        revents: 0,
    }
}
pub fn run(cat: Arc<Catalog>, rx: UnixDatagram, wake: Arc<UnixDatagram>) -> io::Result<()> {
    let (send, done) = mpsc::channel();
    let mut monitor = Monitor {
        cat: cat.clone(),
        send,
        wake,
        next: 0,
    };
    monitor.reconcile(false)?;
    let mut watch = Watch::new(&cat)?;
    let mut mounts = fs::File::open("/proc/self/mountinfo")?;
    let mut scan: Option<Scan> = None;
    loop {
        while let Ok(result) = done.try_recv() {
            monitor.finish(result)
        }
        let mut timeout = -1;
        {
            let mut vs = cat.volumes.lock().unwrap();
            if scan
                .as_ref()
                .is_some_and(|s| !vs.iter().any(|v| v.generation == s.id))
            {
                scan = None
            }
            let now = Instant::now();
            if scan.is_none()
                && !vs.iter().any(|v| v.busy)
                && let Some(v) = vs
                    .iter_mut()
                    .filter(|v| !v.opening && v.due.is_some())
                    // Of those already due, the drive that holds home goes first, external ones last.
                    .min_by_key(|v| {
                        let root = &v.mount.root;
                        let near = if cat.home.starts_with(root) {
                            root.as_os_str().len()
                        } else {
                            0
                        };
                        (v.due.max(Some(now)), v.mount.external, Reverse(near))
                    })
            {
                let left = v.due.unwrap().saturating_duration_since(Instant::now());
                if left.is_zero() {
                    v.due = None;
                    v.changes.clear();
                    match start(v) {
                        Ok(child) => {
                            scan = Some(child);
                            v.busy = true
                        }
                        Err(e) => {
                            eprintln!("scan launch failed: {e}");
                            failure(v);
                            continue;
                        }
                    }
                } else {
                    timeout = left.as_millis().max(1) as i32
                }
            }
        }
        if watch.expand(&cat) {
            timeout = 0
        }
        let mut fds = [
            pollfd(rx.as_raw_fd(), libc::POLLIN),
            pollfd(watch.file.as_raw_fd(), libc::POLLIN),
            pollfd(mounts.as_raw_fd(), libc::POLLPRI),
            pollfd(
                scan.as_ref().map_or(-1, |s| s.pidfd.as_raw_fd()),
                libc::POLLIN,
            ),
        ];
        if unsafe { libc::poll(fds.as_mut_ptr(), 4, timeout) } < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        if fds[0].revents != 0 {
            rx.recv(&mut [0; 1])?;
        }
        let events = if fds[1].revents != 0 {
            watch.drain(&cat)?
        } else {
            Default::default()
        };
        let mut reset = false;
        if events.reload {
            match Config::load(&cat.home) {
                Ok(c) if c != *cat.config.read().unwrap() => {
                    let previous = cat.config.read().unwrap();
                    reset = c.exclusions != previous.exclusions;
                    drop(previous);
                    *cat.history.lock().unwrap() = Catalog::history(&cat.home, &c);
                    *cat.config.write().unwrap() = c;
                }
                Err(e) => eprintln!("configuration ignored: {e}"),
                _ => {}
            }
        }
        if events.apps {
            let apps = apps::Apps::load(&cat.home);
            *cat.apps.write().unwrap() = apps
        }
        if fds[2].revents != 0 || events.rebuild {
            mounts = fs::File::open("/proc/self/mountinfo")?;
            monitor.reconcile(reset)?;
            watch = Watch::new(&cat)?;
        }
        if fds[3].revents != 0
            && let Some(mut s) = scan.take()
        {
            let success = s.child.wait()?.success();
            let mut vs = cat.volumes.lock().unwrap();
            if let Some(v) = vs.iter_mut().find(|v| v.generation == s.id) {
                if success {
                    monitor.open(v, false)
                } else {
                    failure(v)
                }
            }
        }
    }
}
