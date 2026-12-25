use fjodr_ai::{Conversation, Options};
use fjodr_proto::{Agent, AiState, Event};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn tmp() -> PathBuf {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let p = std::env::temp_dir().join(format!("fjodr-ai-test-{n}"));
    fs::create_dir_all(&p).unwrap();
    p
}

fn python() -> PathBuf {
    PathBuf::from("/usr/bin/python3")
}

fn script(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fakes")
        .join(name)
}

fn wrapper(dir: &Path, name: &str, fake: &str, mode: &str) -> PathBuf {
    let path = dir.join(name);
    let body = format!(
        "#!/bin/sh\nexport FJODR_FAKE_MODE={mode}\nexec {} {}\n",
        python().display(),
        script(fake).display()
    );
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

struct Harness {
    conv: Conversation,
    rx: mpsc::Receiver<Event>,
    events: Arc<Mutex<Vec<Event>>>,
    dir: PathBuf,
}

impl Harness {
    fn start(agent: Agent, fake: &str, mode: &str) -> Self {
        let dir = tmp();
        let bin = wrapper(&dir, "agent", fake, mode);
        let (tx, rx) = mpsc::channel();
        let events = Arc::new(Mutex::new(Vec::new()));
        let events2 = events.clone();
        let conv = Conversation::new(
            Options {
                agents: vec![(agent, bin)],
                claude_model: None,
                codex_model: None,
                workdir: dir.join("work"),
                idle_timeout: 30,
                confirm_timeout: 5,
                fjodr: PathBuf::from("/usr/bin/fjodr"),
            },
            Box::new(move |ev| {
                events2.lock().unwrap().push(ev.clone());
                let _ = tx.send(ev);
            }),
        );
        Self {
            conv,
            rx,
            events,
            dir,
        }
    }

    fn wait<F: Fn(&Event) -> bool>(&self, pred: F) -> Event {
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Ok(ev) = self.rx.recv_timeout(Duration::from_millis(100))
                && pred(&ev)
            {
                return ev;
            }
        }
        panic!("timeout; events: {:?}", self.events.lock().unwrap());
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.conv.reset();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn claude_plain_answer() {
    let h = Harness::start(Agent::Claude, "claude.py", "plain");
    h.conv.open(Some(Agent::Claude));
    h.conv.send("hello".into(), vec![]);
    let mut text = String::new();
    loop {
        match h.wait(|_| true) {
            Event::AiText { delta } => text.push_str(&delta),
            Event::AiDone { .. } => break,
            Event::AiState {
                state: AiState::Failed,
                error,
                ..
            } => panic!("failed {error:?}"),
            _ => {}
        }
    }
    assert!(text.contains("pong"), "{text}");
}

#[test]
fn claude_write_asks_and_deny_leaves_no_file() {
    let h = Harness::start(Agent::Claude, "claude.py", "write");
    h.conv.send("create x".into(), vec![]);
    let confirm = loop {
        match h.wait(|_| true) {
            Event::AiConfirm(c) => break c,
            Event::AiState {
                state: AiState::Failed,
                error,
                ..
            } => panic!("failed {error:?}"),
            _ => {}
        }
    };
    assert!(confirm.detail.contains('x'), "{}", confirm.detail);
    assert!(confirm.detail.contains("hi"), "{}", confirm.detail);
    h.conv.decide(&confirm.request, false);
    h.wait(|e| matches!(e, Event::AiDone { .. }));
    assert!(!h.dir.join("work/x").exists());
}

#[test]
fn claude_write_allow_creates_file() {
    let h = Harness::start(Agent::Claude, "claude.py", "write");
    h.conv.send("create x".into(), vec![]);
    let confirm = loop {
        if let Event::AiConfirm(c) = h.wait(|_| true) {
            break c;
        }
    };
    h.conv.decide(&confirm.request, true);
    h.wait(|e| matches!(e, Event::AiDone { .. }));
    assert_eq!(fs::read_to_string(h.dir.join("work/x")).unwrap(), "hi");
}

#[test]
fn secret_context_is_omitted() {
    let h = Harness::start(Agent::Claude, "claude.py", "plain");
    let secret = h.dir.join("work/.env");
    fs::create_dir_all(h.dir.join("work")).unwrap();
    fs::write(&secret, "TOKEN=fake").unwrap();
    h.conv.send("hello".into(), vec![secret]);
    let err = h.wait(|e| matches!(e, Event::Error { .. }));
    match err {
        Event::Error { message } => assert!(message.contains("secrets")),
        _ => unreachable!(),
    }
}

#[test]
fn missing_agent_is_a_clear_error() {
    let dir = tmp();
    let (tx, rx) = mpsc::channel();
    let conv = Conversation::new(
        Options {
            agents: vec![(Agent::Claude, dir.join("no-such-claude"))],
            claude_model: None,
            codex_model: None,
            workdir: dir.join("work"),
            idle_timeout: 30,
            confirm_timeout: 5,
            fjodr: PathBuf::from("/usr/bin/fjodr"),
        },
        Box::new(move |ev| {
            let _ = tx.send(ev);
        }),
    );
    conv.send("hello".into(), vec![]);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw = false;
    while Instant::now() < deadline {
        if let Ok(Event::AiState {
            state: AiState::Failed,
            error: Some(msg),
            ..
        }) = rx.recv_timeout(Duration::from_millis(100))
        {
            assert!(msg.contains("not installed"), "{msg}");
            saw = true;
            break;
        }
    }
    conv.reset();
    let _ = fs::remove_dir_all(&dir);
    assert!(saw);
}

#[test]
fn codex_read_in_workdir_is_automatic() {
    let h = Harness::start(Agent::Codex, "codex.py", "read");
    fs::create_dir_all(h.dir.join("work")).unwrap();
    fs::write(h.dir.join("work/note.txt"), "hello-from-temp\n").unwrap();
    h.conv.send("read note".into(), vec![]);
    let mut text = String::new();
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        match h.rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Event::AiConfirm(_)) => panic!("workdir read should be automatic"),
            Ok(Event::AiText { delta }) => text.push_str(&delta),
            Ok(Event::AiDone { .. }) => break,
            Ok(Event::AiState {
                state: AiState::Failed,
                error,
                ..
            }) => panic!("failed {error:?}"),
            _ => {}
        }
    }
    assert!(text.contains("hello-from-temp"), "{text}");
}

#[test]
fn codex_write_asks() {
    let h = Harness::start(Agent::Codex, "codex.py", "write");
    h.conv.send("create x".into(), vec![]);
    let confirm = loop {
        match h.wait(|_| true) {
            Event::AiConfirm(c) => break c,
            Event::AiState {
                state: AiState::Failed,
                error,
                ..
            } => panic!("failed {error:?}"),
            _ => {}
        }
    };
    assert!(confirm.detail.contains('x'), "{}", confirm.detail);
    assert!(confirm.detail.contains("hi"), "{}", confirm.detail);
    h.conv.decide(&confirm.request, false);
    h.wait(|e| matches!(e, Event::AiDone { .. }));
    assert!(!h.dir.join("work/x").exists());
}
