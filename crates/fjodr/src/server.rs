use crate::{
    agent::{self, Hub, Peer, Sender, error},
    catalog::{Catalog, Results},
    config::{self, Config},
    desktop::apps::Apps,
    integrations, monitor,
};
use fjodr_proto::{Event, IdeState, MAX_LINE, Request, VERSION};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
            net::{UnixDatagram, UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock, mpsc},
    thread,
    time::{Duration, Instant},
};
pub fn socket() -> io::Result<PathBuf> {
    env::var_os("FJODR_SOCKET")
        .map(PathBuf::from)
        .or_else(|| env::var_os("XDG_RUNTIME_DIR").map(|d| Path::new(&d).join("fjodr.sock")))
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("set XDG_RUNTIME_DIR or FJODR_SOCKET to an absolute path"))
}
fn bind() -> io::Result<(UnixListener, fs::File)> {
    let path = socket()?;
    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    let file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(lock)?;
    file.try_lock()
        .map_err(|_| io::Error::other("service already running"))?;
    if let Ok(m) = path.symlink_metadata() {
        if !m.file_type().is_socket()
            || m.uid() != unsafe { libc::geteuid() }
            || !matches!(UnixStream::connect(&path),Err(e) if e.kind()==io::ErrorKind::ConnectionRefused)
        {
            return Err(io::Error::other("socket already in use"));
        }
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok((listener, file))
}
fn peer(s: &UnixStream) -> Option<Peer> {
    let mut cred = libc::ucred {
        uid: 0,
        gid: 0,
        pid: 0,
    };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    unsafe {
        if libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &mut len,
        ) != 0
            || cred.uid != libc::geteuid()
        {
            return None;
        }
    }
    Some(Peer::new(cred.pid as u32))
}
/// Memory only this process holds. The mapped index is not in it: the kernel can drop it any time.
fn memory() -> u64 {
    fs::read_to_string("/proc/self/smaps_rollup")
        .unwrap_or_default()
        .lines()
        .filter(|s| s.starts_with("Anonymous:"))
        .filter_map(|s| s.split_ascii_whitespace().nth(1)?.parse::<u64>().ok())
        .sum::<u64>()
        * 1024
}
struct Service {
    cat: Arc<Catalog>,
    hub: Arc<Hub>,
    wake: Arc<UnixDatagram>,
}
fn send(tx: &Sender, e: Event) -> io::Result<()> {
    let bytes = agent::encode(&e)
        .unwrap_or_else(|| agent::encode(&error("response exceeds line limit")).unwrap());
    tx.try_send(bytes)
        .map_err(|_| io::Error::other("client too slow"))
}
fn acted(id: u64, result: Result<(), String>) -> Event {
    Event::Acted {
        id,
        ok: result.is_ok(),
        error: result.err(),
    }
}
#[derive(serde::Deserialize)]
#[serde(tag = "op")]
enum Admin {
    #[serde(rename = "rescan")]
    Rescan { root: Option<PathBuf> },
}
impl Service {
    fn status(&self) -> Event {
        Event::Status {
            drives: self
                .cat
                .volumes
                .lock()
                .unwrap()
                .iter()
                .map(|v| v.status())
                .collect(),
            memory: memory(),
        }
    }
    fn admin(&self, line: &[u8]) -> Event {
        let Ok(Admin::Rescan { root }) = serde_json::from_slice(line) else {
            return error("invalid request");
        };
        let mut found = false;
        for v in self.cat.volumes.lock().unwrap().iter_mut() {
            if root.as_ref().is_none_or(|p| *p == v.mount.root) {
                found = true;
                v.due = Some(Instant::now())
            }
        }
        if !found {
            return error("no matching drive");
        }
        let _ = self.wake.send(&[1]);
        self.status()
    }
    fn client(&self, stream: UnixStream, peer: Peer, id: u64) -> io::Result<()> {
        let (tx, rx) = mpsc::sync_channel::<Arc<Vec<u8>>>(1024);
        let mut output = stream.try_clone()?;
        output.set_write_timeout(Some(Duration::from_secs(3)))?;
        thread::Builder::new().spawn(move || {
            for bytes in rx {
                if output.write_all(&bytes).is_err() {
                    break;
                }
            }
            let _ = output.shutdown(std::net::Shutdown::Both);
        })?;
        let mut reader = BufReader::with_capacity(MAX_LINE + 1, stream);
        let mut line = vec![];
        let mut pending = None;
        let mut last = Results::new();
        let mut subscribed = false;
        let mut ide_results = None;
        loop {
            line.clear();
            let n = reader
                .by_ref()
                .take(MAX_LINE as u64 + 1)
                .read_until(10, &mut line)?;
            if n == 0 || line.last() != Some(&10) {
                break;
            }
            if !self.hub.trusted(&peer) {
                send(&tx, error("untrusted agent peer"))?;
                break;
            }
            line.pop();
            let request = serde_json::from_slice::<Request>(&line);
            if let Ok(Request::Query { id, q, limit }) = &request {
                pending = Some((*id, q.clone(), *limit));
                if reader.buffer().contains(&10) {
                    continue;
                }
            }
            if let Some((id, q, limit)) = pending.take() {
                if q.len() > 4096 || q.split_whitespace().count() > 64 {
                    last.clear();
                    send(&tx, error("query too long"))?
                } else {
                    let results = self.cat.query(id, &q, limit, &mut last);
                    if let Some(bytes) = agent::encode(&results) {
                        tx.try_send(bytes)
                            .map_err(|_| io::Error::other("client too slow"))?;
                    } else {
                        last.clear();
                        send(&tx, error("results exceed line limit"))?;
                    }
                }
            }
            match request {
                Ok(Request::Query { .. }) => {
                    ide_results = None;
                }
                Ok(Request::IdeQuery { id, command }) => {
                    let result = if peer.bar() {
                        integrations::find(&command).map(|ide| {
                            let config = self.cat.config.read().unwrap().clone();
                            (ide, ide.sessions(&self.cat.home, &config))
                        })
                    } else {
                        None
                    };
                    let (sessions, state) = match result {
                        Some((ide, Ok(mut rows))) => {
                            rows.truncate(integrations::MAX_SESSIONS);
                            let summaries = rows.iter().map(|row| row.summary.clone()).collect();
                            ide_results = Some((id, ide, rows));
                            (summaries, IdeState::Ready)
                        }
                        failure => {
                            ide_results = None;
                            (
                                vec![],
                                failure
                                    .and_then(|(_, result)| result.err())
                                    .unwrap_or(IdeState::Unavailable),
                            )
                        }
                    };
                    send(
                        &tx,
                        Event::IdeResults {
                            id,
                            sessions,
                            state,
                        },
                    )?;
                }
                Ok(Request::IdeStart { id, command, text }) => {
                    let text = text.trim();
                    let result = if !peer.bar() || text.is_empty() || text.len() > 64 * 1024 {
                        Err("Invalid IDE task".into())
                    } else {
                        integrations::find(&command)
                            .ok_or("Unknown IDE command".into())
                            .and_then(|ide| {
                                let config = self.cat.config.read().unwrap().clone();
                                ide.start(&self.cat.home, &config, text)
                            })
                    };
                    send(&tx, acted(id, result))?;
                }
                Ok(Request::IdeOpen { id, query, item }) => {
                    let result = if peer.bar()
                        && let Some((current, ide, rows)) = &ide_results
                        && query == *current
                        && let Some(row) = rows.get(item)
                    {
                        ide.open(&row.target)
                    } else {
                        Err("IDE session is no longer available".into())
                    };
                    send(&tx, acted(id, result))?;
                }
                Ok(Request::Hello { v }) => {
                    if v != VERSION {
                        send(&tx, error("unsupported protocol version"))?;
                        break;
                    }
                    let opts = agent::options(&self.cat.home, &self.cat.config.read().unwrap());
                    let agents: Vec<_> = opts.agents.into_iter().map(|a| a.0).collect();
                    send(
                        &tx,
                        Event::Hello {
                            v: VERSION,
                            version: env!("CARGO_PKG_VERSION").into(),
                            agent: agents.first().copied(),
                            agents,
                            integrations: integrations::list(&self.cat.home),
                        },
                    )?;
                    if !subscribed {
                        self.hub.subscribe(id, peer.clone(), tx.clone());
                        subscribed = true
                    }
                    if let Some(e) = self.hub.snapshot(&self.cat) {
                        send(&tx, e)?
                    }
                }
                Ok(Request::Status) => send(&tx, self.status())?,
                Ok(Request::Act { id, item, action }) => {
                    let result = self.cat.act(&last, item, action);
                    send(&tx, acted(id, result))?
                }
                Ok(r) => {
                    if let Err(e) = self.hub.request(&self.cat, &peer, &last, r) {
                        send(&tx, error(e))?
                    }
                }
                Err(_) => send(&tx, self.admin(&line))?,
            }
        }
        Ok(())
    }
}
pub fn run(home: PathBuf) -> io::Result<()> {
    unsafe {
        libc::umask(0o077);
    }
    // A caller may have launched the service from a removable drive.
    env::set_current_dir("/")?;
    let (listener, _lock) = bind()?;
    let c = Config::load(&home)?;
    for p in [
        ".cache/fjodr",
        ".local/state/fjodr",
        ".local/state/fjodr/agent",
    ] {
        config::private(&home.join(p))?
    }
    // A scan that was killed, at shutdown for example, leaves its unfinished file.
    for entry in std::fs::read_dir(home.join(".cache/fjodr"))?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(".fjodr-") && name.ends_with(".tmp") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let cat = Arc::new(Catalog {
        apps: RwLock::new(Apps::load(&home)),
        history: Mutex::new(Catalog::history(&home, &c)),
        config: RwLock::new(c),
        home,
        volumes: Mutex::default(),
    });
    let (rx, tx) = UnixDatagram::pair()?;
    tx.set_nonblocking(true)?;
    let wake = Arc::new(tx);
    let svc = Arc::new(Service {
        cat: cat.clone(),
        hub: Arc::default(),
        wake: wake.clone(),
    });
    thread::spawn(move || {
        for (id, stream) in listener.incoming().enumerate() {
            let Ok(stream) = stream else { continue };
            if Arc::strong_count(&svc) > 64 {
                continue;
            }
            let Some(peer) = peer(&stream) else { continue };
            let service = svc.clone();
            let _ = thread::Builder::new().spawn(move || {
                let _ = service.client(stream, peer, id as u64);
                service.hub.remove(id as u64);
            });
        }
    });
    monitor::run(cat, rx, wake)
}
