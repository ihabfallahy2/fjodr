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
    collections::HashSet,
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
const MAX_SCANS: usize = 3;
struct Scan {
    child: Child,
    pidfd: OwnedFd,
    id: u64,
    disk: String,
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
        disk: v.disk.clone(),
    })
}
fn failure(v: &mut Volume) {
    v.busy = false;
    v.opening = false;
    v.failures = (v.failures + 1).min(7);
    v.due = Some(Instant::now() + Duration::from_secs(60 << (v.failures - 1)))
}
/// How often a volume is scanned while some of its folders have no watch.
fn uncovered_period(external: bool) -> Duration {
    #[cfg(debug_assertions)]
    if let Ok(secs) = std::env::var("FJODR_TEST_UNCOVERED_PERIOD")
        && let Ok(n) = secs.parse::<u64>()
    {
        return Duration::from_secs(n.max(1));
    }
    Duration::from_secs(if external { 86400 } else { 1800 })
}
#[derive(Clone, Copy)]
enum OpenKind {
    Initial,
    Partial,
    Final,
}
type Opened = (u64, OpenKind, io::Result<(Index, i64)>);
struct Monitor {
    cat: Arc<Catalog>,
    send: mpsc::Sender<Opened>,
    wake: Arc<UnixDatagram>,
    next: u64,
    starting: bool,
}
impl Monitor {
    fn open(&self, v: &Volume, kind: OpenKind) {
        let (path, root, id) = (v.segment.clone(), v.mount.root.clone(), v.generation);
        let tx = self.send.clone();
        let wake = self.wake.clone();
        thread::spawn(move || {
            let result = Index::open(&path, &root).and_then(|i| Ok((i, path.metadata()?.mtime())));
            let _ = tx.send((id, kind, result));
            let _ = wake.send(&[1]);
        });
    }
    /// True when a volume came or went.
    fn reconcile(&mut self, reset: bool) -> io::Result<bool> {
        let c = self.cat.config.read().unwrap();
        let mounts = drives::list(&c)?;
        let mut vs = self.cat.volumes.lock().unwrap();
        let before = vs.len();
        vs.retain(|v| !reset && mounts.contains(&v.mount));
        let mut changed = vs.len() != before;
        for m in mounts {
            if vs.iter().any(|v| v.mount == m) {
                continue;
            }
            changed = true;
            self.next += 1;
            let policy = policy::scan_options(&self.cat.home, &m.root, &c);
            let name = format!(
                "{}-{}.seg",
                m.id,
                drives::hash((&policy.exclude_names, &policy.exclude_paths))
            );
            let disk = drives::disk_id(&m.root);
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
                gap: self.starting,
                failures: 0,
                changes: vec![],
                generation: self.next,
                disk,
            };
            self.open(&v, OpenKind::Initial);
            vs.push(v);
        }
        Ok(changed)
    }
    fn finish(&self, (id, kind, result): Opened) {
        let mut vs = self.cat.volumes.lock().unwrap();
        let Some(v) = vs.iter_mut().find(|v| v.generation == id) else {
            return;
        };
        if matches!(kind, OpenKind::Partial) && !v.busy {
            // The finished index arrived first.
            return;
        }
        v.opening = false;
        match result {
            Ok((mut index, time)) => {
                // The overlay is in memory. A restart must repair a segment that had edits.
                let marker = v.segment.with_extension("dirty");
                if matches!(kind, OpenKind::Initial) && marker.exists() {
                    v.due = Some(Instant::now());
                    v.dirty = true
                }
                if matches!(kind, OpenKind::Final) && v.changes.is_empty() {
                    let _ = fs::remove_file(marker);
                    v.dirty = false
                }
                for change in &v.changes {
                    index.apply(change.clone())
                }
                // The scan may have passed before these changes: its final result needs them too.
                if !matches!(kind, OpenKind::Partial) {
                    v.changes.clear()
                }
                v.index = Some(Arc::new(RwLock::new(index)));
                v.scanned = Some(time);
                let seen = v.segment.with_extension("mount");
                let mounted = drives::mounted_since(&v.mount.root);
                if matches!(kind, OpenKind::Final) {
                    v.busy = false;
                    v.failures = 0;
                    v.gap = false;
                    let _ = match &mounted {
                        Some(id) => fs::write(&seen, id),
                        None => fs::remove_file(&seen),
                    };
                }
                if matches!(kind, OpenKind::Initial) {
                    v.failures = 0;
                    if v.due.is_none() {
                        // Another computer may have changed a drive that was away. One that stayed
                        // mounted while the service restarted can wait, like an internal one.
                        let stayed =
                            v.gap && mounted.is_some() && fs::read_to_string(seen).ok() == mounted;
                        v.gap = v.mount.external && stayed;
                        if v.mount.external && !stayed {
                            v.due = Some(Instant::now())
                        } else {
                            let age = now().saturating_sub(time).max(0) as u64;
                            v.due = Some(
                                Instant::now() + Duration::from_secs(PERIOD.saturating_sub(age)),
                            )
                        }
                    }
                } else if matches!(kind, OpenKind::Final) && v.due.is_none() && !v.mount.external {
                    let age = now().saturating_sub(time).max(0) as u64;
                    v.due = Some(Instant::now() + Duration::from_secs(PERIOD.saturating_sub(age)))
                }
            }
            Err(_) if matches!(kind, OpenKind::Partial) => {}
            Err(_) if matches!(kind, OpenKind::Initial) => v.due = Some(Instant::now()),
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
fn settled(v: &Volume) -> bool {
    !v.busy
        && !v.opening
        && v.index.is_some()
        && v.failures == 0
        && v.due.is_none_or(|t| t > Instant::now())
}
fn schedule_uncovered(vs: &mut [Volume], watch: &Watch) {
    let now = Instant::now();
    for v in vs.iter_mut() {
        if !settled(v) {
            continue;
        }
        let period = uncovered_period(v.mount.external);
        if !watch.covers(&v.mount.root) {
            // Never later than one period from now, and an earlier date stays.
            v.due = Some(v.due.map_or(now + period, |due| due.min(now + period)))
        } else if v.mount.external && !v.gap {
            v.due = None
        }
    }
}
pub fn run(cat: Arc<Catalog>, rx: UnixDatagram, wake: Arc<UnixDatagram>) -> io::Result<()> {
    // Reading the folders of a large drive takes minutes: only this thread gives way to all others.
    // Searches run in the threads of their clients. For Linux, 0 is the calling thread.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 19);
        libc::syscall(libc::SYS_ioprio_set, 1, 0, (2 << 13) | 7);
    }
    let (send, done) = mpsc::channel();
    let mut monitor = Monitor {
        cat: cat.clone(),
        send,
        wake,
        next: 0,
        starting: true,
    };
    monitor.reconcile(false)?;
    monitor.starting = false;
    let mut watch = Watch::new(&cat)?;
    let mut mounts = fs::File::open("/proc/self/mountinfo")?;
    let mut scans: Vec<Scan> = vec![];
    let mut expanding = true;
    loop {
        while let Ok(result) = done.try_recv() {
            monitor.finish(result)
        }
        let mut timeout = -1;
        {
            let mut vs = cat.volumes.lock().unwrap();
            scans.retain(|s| vs.iter().any(|v| v.generation == s.id));
            let now = Instant::now();
            for v in vs.iter_mut() {
                if v.busy && !v.opening && v.segment.exists() {
                    let mtime = v.segment.metadata().ok().map(|m| m.mtime());
                    if v.index.is_none() || mtime.is_some_and(|t| v.scanned != Some(t)) {
                        v.opening = true;
                        monitor.open(v, OpenKind::Partial);
                    }
                }
            }
            let busy_disks: HashSet<_> = scans.iter().map(|s| s.disk.clone()).collect();
            while scans.len() < MAX_SCANS {
                let Some(i) = vs
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| {
                        !v.opening
                            && !v.busy
                            && v.due.is_some_and(|d| d <= now)
                            && !busy_disks.contains(&v.disk)
                            && !scans.iter().any(|s| s.disk == v.disk)
                    })
                    .min_by_key(|(_, v)| {
                        let root = &v.mount.root;
                        let near = if cat.home.starts_with(root) {
                            root.as_os_str().len()
                        } else {
                            0
                        };
                        (v.due.max(Some(now)), v.mount.external, Reverse(near))
                    })
                    .map(|(i, _)| i)
                else {
                    break;
                };
                let v = &mut vs[i];
                v.due = None;
                v.changes.clear();
                match start(v) {
                    Ok(child) => {
                        scans.push(child);
                        v.busy = true
                    }
                    Err(e) => {
                        eprintln!("scan launch failed: {e}");
                        failure(v);
                    }
                }
            }
        }
        let ready: Vec<_> = {
            let vs = cat.volumes.lock().unwrap();
            vs.iter()
                .filter(|v| v.mount.external && settled(v))
                .map(|v| v.mount.root.clone())
                .collect()
        };
        for root in ready {
            watch.follow(&cat, root)
        }
        let more = watch.expand(&cat);
        if expanding && !more {
            // Walking the folders leaves much freed memory behind. Give it back once, at the end.
            unsafe { libc::malloc_trim(0) };
        }
        expanding = more;
        if !more {
            schedule_uncovered(&mut cat.volumes.lock().unwrap(), &watch);
        }
        {
            let vs = cat.volumes.lock().unwrap();
            // A volume that waits for its disk starts when that scan ends, which wakes this loop.
            let waits = |v: &&Volume| {
                v.opening
                    || v.busy
                    || scans.len() >= MAX_SCANS
                    || scans.iter().any(|s| s.disk == v.disk)
            };
            let due = vs.iter().filter(|v| !waits(v)).filter_map(|v| v.due).min();
            if let Some(due) = due {
                let left = due.saturating_duration_since(Instant::now());
                timeout = if left.is_zero() {
                    0
                } else {
                    left.as_millis().max(1) as i32
                };
            }
            if !scans.is_empty() {
                timeout = if timeout < 0 { 200 } else { timeout.min(200) };
            }
            if more {
                timeout = 0
            }
        }
        let mut fds = vec![
            pollfd(rx.as_raw_fd(), libc::POLLIN),
            pollfd(watch.file.as_raw_fd(), libc::POLLIN),
            pollfd(mounts.as_raw_fd(), libc::POLLPRI),
        ];
        fds.extend(
            scans
                .iter()
                .map(|s| pollfd(s.pidfd.as_raw_fd(), libc::POLLIN)),
        );
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) } < 0 {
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
            // Other programs mount things all day. New watches are only worth it for our volumes.
            if monitor.reconcile(reset)? || events.rebuild {
                watch = Watch::new(&cat)?
            }
        }
        let mut finished = vec![];
        for (i, fd) in fds.iter().enumerate().skip(3) {
            if fd.revents != 0 {
                finished.push(i - 3)
            }
        }
        for scan_i in finished.into_iter().rev() {
            if scan_i >= scans.len() {
                continue;
            }
            let mut s = scans.remove(scan_i);
            let success = s.child.wait()?.success();
            let mut vs = cat.volumes.lock().unwrap();
            if let Some(v) = vs.iter_mut().find(|v| v.generation == s.id) {
                if success {
                    v.busy = true;
                    v.opening = true;
                    monitor.open(v, OpenKind::Final)
                } else {
                    failure(v)
                }
            }
        }
    }
}
