use crate::{
    catalog::{Catalog, Results},
    config::Config,
};
use fjodr_proto::{Agent, Event, MAX_LINE, Request};
use std::{
    env, fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
};
pub type Sender = mpsc::SyncSender<Arc<Vec<u8>>>;
pub fn error(message: impl Into<String>) -> Event {
    Event::Error {
        message: message.into(),
    }
}
pub fn encode(event: &Event) -> Option<Arc<Vec<u8>>> {
    let mut bytes = serde_json::to_vec(event).ok()?;
    if bytes.len() > MAX_LINE {
        return None;
    }
    bytes.push(10);
    Some(Arc::new(bytes))
}
pub fn executable(home: &Path, name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .chain(
            [
                ".local/bin",
                ".cargo/bin",
                ".local/share/mise/shims",
                ".npm-global/bin",
                ".bun/bin",
                "bin",
            ]
            .map(|p| home.join(p)),
        )
        .filter(|d| d.is_absolute())
        .map(|p| p.join(name))
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}
pub fn options(home: &Path, c: &Config) -> fjodr_ai::Options {
    let mut agents: Vec<_> = [(Agent::Claude, "claude"), (Agent::Codex, "codex")]
        .into_iter()
        .filter_map(|(a, n)| Some((a, executable(home, n)?)))
        .collect();
    agents.sort_by_key(|(a, _)| Some(*a) != c.agent);
    fjodr_ai::Options {
        agents,
        claude: c.claude.clone(),
        codex: c.codex.clone(),
        workdir: home.join(".local/state/fjodr/agent"),
        idle_timeout: 900,
        confirm_timeout: 120,
        project_folder: c.project_folder.clone(),
        t3: executable(home, "t3"),
    }
}
fn process(pid: u32) -> Option<(u32, u64)> {
    let data = fs::read(format!("/proc/{pid}/stat")).ok()?;
    let end = data.iter().rposition(|b| *b == b')')?;
    let mut parts = std::str::from_utf8(&data[end + 1..])
        .ok()?
        .split_ascii_whitespace();
    Some((parts.nth(1)?.parse().ok()?, parts.nth(17)?.parse().ok()?))
}
fn cgroup(pid: u32) -> Option<PathBuf> {
    let data = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    data.lines().find_map(|line| {
        line.strip_prefix("0::/")
            .map(|group| Path::new("/").join(group))
    })
}

fn in_service(unit: &Path, peer: &Path) -> bool {
    unit.extension().is_some_and(|ext| ext == "service") && peer.starts_with(unit)
}

#[derive(Clone)]
pub struct Peer(u32, Option<u64>);
impl Peer {
    pub fn new(pid: u32) -> Self {
        Self(pid, process(pid).map(|p| p.1))
    }
    pub(crate) fn bar(&self) -> bool {
        #[cfg(debug_assertions)]
        if env::var("FJODR_TEST_BAR_PID")
            .ok()
            .and_then(|s| s.parse().ok())
            == Some(self.0)
        {
            return true;
        }
        let exe = format!("/proc/{}/exe", self.0);
        // Anyone can name a program "quickshell". Only root can have installed this one.
        fs::metadata(&exe).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0)
            && fs::read_link(exe).is_ok_and(|p| {
                matches!(
                    p.file_name().and_then(|n| n.to_str()),
                    Some("quickshell" | "qs")
                )
            })
    }
    fn trusted(&self, agent: Option<u32>) -> bool {
        let (Some(unit), Some(peer)) = (cgroup(std::process::id()), cgroup(self.0)) else {
            return false;
        };
        // Tests start the service and its clients in the unit that runs the tests.
        let shared = cfg!(debug_assertions) && env::var_os("FJODR_TEST_SAME_UNIT").is_some();
        if !shared && in_service(&unit, &peer) {
            return false;
        }
        let mut pid = self.0;
        for _ in 0..256 {
            if pid == 0 || Some(pid) == agent {
                return false;
            }
            let Some((parent, start)) = process(pid) else {
                return false;
            };
            if pid == self.0 && Some(start) != self.1 {
                return false;
            }
            if pid == 1 || agent.is_none() {
                return true;
            }
            pid = parent;
        }
        false
    }
}
trait Backend: Send + Sync {
    fn pid(&self) -> Option<u32>;
    fn snapshot(&self) -> Option<Event>;
    fn handle(&self, r: Request, paths: Vec<PathBuf>) -> Result<(), String>;
}
impl Backend for fjodr_ai::Conversation {
    fn pid(&self) -> Option<u32> {
        self.pid()
    }
    fn snapshot(&self) -> Option<Event> {
        self.snapshot()
    }
    fn handle(&self, r: Request, paths: Vec<PathBuf>) -> Result<(), String> {
        match r {
            Request::AiOpen { agent } => self.open(agent),
            Request::AiSend { text, .. } => self.send(text, paths),
            Request::AiDecide { request, allow } => self.decide(&request, allow),
            Request::AiChoose { choice } => self.choose(choice),
            Request::AiProject { request, answer } => self.project(&request, answer),
            Request::AiStop => self.stop(),
            Request::AiNew => self.reset(),
            _ => unreachable!(),
        }
        Ok(())
    }
}
type Runtime = (Config, Arc<dyn Backend>);
#[derive(Default)]
pub struct Hub {
    runtime: Mutex<Option<Runtime>>,
    clients: Mutex<Vec<(u64, Peer, Sender)>>,
}
impl Hub {
    pub fn trusted(&self, peer: &Peer) -> bool {
        #[cfg(debug_assertions)]
        if let Ok(value) = env::var("FJODR_TEST_AGENT_PID") {
            return peer.trusted(value.parse().ok());
        }
        let pid = self
            .runtime
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|(_, b)| b.pid());
        peer.trusted(pid)
    }
    pub fn subscribe(&self, id: u64, peer: Peer, tx: Sender) {
        self.clients.lock().unwrap().push((id, peer, tx))
    }
    pub fn remove(&self, id: u64) {
        self.clients.lock().unwrap().retain(|(i, _, _)| *i != id)
    }
    fn backend(self: &Arc<Self>, cat: &Catalog) -> Arc<dyn Backend> {
        let mut current = self.runtime.lock().unwrap();
        let config = cat.config.read().unwrap().clone();
        if let Some((c, b)) = &*current
            && c.agent == config.agent
            && c.claude == config.claude
            && c.codex == config.codex
            && c.project_folder == config.project_folder
        {
            return b.clone();
        }
        if let Some((_, b)) = current.take() {
            let _ = b.handle(Request::AiNew, vec![]);
        }
        let (tx, rx) = mpsc::channel();
        let backend: Arc<dyn Backend> = Arc::new(fjodr_ai::Conversation::new(
            options(&cat.home, &config),
            Box::new(move |event| {
                let _ = tx.send(event);
            }),
        ));
        let weak = Arc::downgrade(&backend);
        let hub = Arc::downgrade(self);
        thread::spawn(move || {
            while let Ok(event) = rx.recv() {
                let (Some(b), Some(h)) = (weak.upgrade(), hub.upgrade()) else {
                    break;
                };
                let bytes = forward(&*b, event);
                h.clients
                    .lock()
                    .unwrap()
                    .retain(|(_, peer, tx)| h.trusted(peer) && tx.try_send(bytes.clone()).is_ok());
            }
        });
        *current = Some((config, backend.clone()));
        backend
    }
    pub fn snapshot(self: &Arc<Self>, cat: &Catalog) -> Option<Event> {
        self.backend(cat).snapshot()
    }
    pub fn request(
        self: &Arc<Self>,
        cat: &Catalog,
        peer: &Peer,
        last: &Results,
        r: Request,
    ) -> Result<(), String> {
        let b = self.backend(cat);
        if matches!(
            r,
            Request::AiDecide { .. }
                | Request::AiSend { .. }
                | Request::AiChoose { .. }
                | Request::AiProject { .. }
        ) && !peer.bar()
        {
            return Err("untrusted agent peer".into());
        }
        let paths = if let Request::AiSend { context, .. } = &r {
            cat.context(last, context.clone())?
        } else {
            vec![]
        };
        b.handle(r, paths)
    }
}
fn forward(b: &dyn Backend, event: Event) -> Arc<Vec<u8>> {
    if let Some(line) = encode(&event) {
        return line;
    }
    if let Event::AiConfirm(c) = event {
        let _ = b.handle(
            Request::AiDecide {
                request: c.request,
                allow: false,
            },
            vec![],
        );
    }
    encode(&error("agent event exceeds line limit")).unwrap()
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Fake(Mutex<Vec<Request>>);
    impl Backend for Fake {
        fn pid(&self) -> Option<u32> {
            Some(std::process::id())
        }
        fn snapshot(&self) -> Option<Event> {
            None
        }
        fn handle(&self, r: Request, _: Vec<PathBuf>) -> Result<(), String> {
            self.0.lock().unwrap().push(r);
            Ok(())
        }
    }
    #[test]
    fn reparenting_does_not_escape_service() {
        let unit = Path::new("/user.slice/fjodr.service");
        assert!(in_service(unit, unit));
        assert!(in_service(unit, &unit.join("child")));
        assert!(!in_service(
            unit,
            Path::new("/user.slice/fjodr.service-other")
        ));
        assert!(!in_service(Path::new("/user.slice"), unit));
    }
    #[test]
    fn deny_long_confirmation() {
        let b = Fake(Mutex::default());
        assert!(!Peer::new(std::process::id()).trusted(b.pid()));
        assert!(!Peer::new(0).trusted(None));
        assert!(!Peer::new(std::process::id()).trusted(Some(unsafe { libc::getppid() } as u32)));
        let line = forward(
            &b,
            Event::AiConfirm(fjodr_proto::Confirm {
                request: "a".into(),
                kind: fjodr_proto::StepKind::Command,
                detail: "x".repeat(MAX_LINE),
                reason: None,
                danger: false,
            }),
        );
        assert!(matches!(
            serde_json::from_slice::<Event>(&line),
            Ok(Event::Error { .. })
        ));
        assert_eq!(
            *b.0.lock().unwrap(),
            [Request::AiDecide {
                request: "a".into(),
                allow: false
            }]
        )
    }
}
