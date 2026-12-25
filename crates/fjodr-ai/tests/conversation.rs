use fjodr_ai::{Conversation, Options};
use fjodr_proto::{Agent, AiState, Event, StepStatus};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp() -> PathBuf {
    // The clock alone repeats on machines with a coarse clock source.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!("fjodr-ai-test-{}-{n}", std::process::id()));
    fs::create_dir(&p).unwrap();
    p
}

/// The fakes are files of the repository: writing an executable while another
/// test forks makes the kernel refuse to run it ("Text file busy").
fn fake(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fakes")
        .join(name)
}

struct Harness {
    conv: Conversation,
    rx: mpsc::Receiver<Event>,
    events: Arc<Mutex<Vec<Event>>>,
    dir: PathBuf,
}

impl Harness {
    fn start(agent: Agent, name: &str) -> Self {
        let dir = tmp();
        let bin = fake(name);
        let (tx, rx) = mpsc::channel();
        let events = Arc::new(Mutex::new(Vec::new()));
        let events2 = events.clone();
        let conv = Conversation::new(
            Options {
                agents: vec![(agent, bin)],
                claude: fjodr_ai::ModelSet::claude_defaults(),
                codex: fjodr_ai::ModelSet::codex_defaults(),
                workdir: dir.join("work"),
                idle_timeout: 30,
                confirm_timeout: 5,
                project_folder: None,
                t3: None,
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

    /// Every status each step went through, in order.
    fn steps(&self) -> Vec<(String, StepStatus)> {
        let events = self.events.lock().unwrap();
        events
            .iter()
            .filter_map(|e| match e {
                Event::AiStep(s) => Some((s.id.clone(), s.status)),
                _ => None,
            })
            .collect()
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
    let h = Harness::start(Agent::Claude, "claude-plain");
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
    let h = Harness::start(Agent::Claude, "claude-write");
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
    assert_eq!(h.steps().last().unwrap().1, StepStatus::Denied);
    assert!(!h.dir.join("work/x").exists());
}

#[test]
fn claude_write_allow_creates_file() {
    let h = Harness::start(Agent::Claude, "claude-write");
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
    let h = Harness::start(Agent::Claude, "claude-plain");
    let secret = h.dir.join("work/.env");
    fs::create_dir_all(h.dir.join("work")).unwrap();
    fs::write(&secret, "TOKEN=fake").unwrap();
    h.conv.send("hello".into(), vec![secret]);
    let err = h.wait(|e| matches!(e, Event::Error { .. }));
    match err {
        Event::Error { message } => assert!(message.contains("secrets")),
        _ => unreachable!(),
    }
    h.wait(|e| matches!(e, Event::AiDone { .. }));
}

#[test]
fn missing_agent_is_a_clear_error() {
    let dir = tmp();
    let (tx, rx) = mpsc::channel();
    let conv = Conversation::new(
        Options {
            agents: vec![(Agent::Claude, dir.join("no-such-claude"))],
            claude: fjodr_ai::ModelSet::claude_defaults(),
            codex: fjodr_ai::ModelSet::codex_defaults(),
            workdir: dir.join("work"),
            idle_timeout: 30,
            confirm_timeout: 5,
            project_folder: None,
            t3: None,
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
fn codex_read_in_workdir_still_asks() {
    let h = Harness::start(Agent::Codex, "codex-read");
    fs::create_dir_all(h.dir.join("work")).unwrap();
    fs::write(h.dir.join("work/note.txt"), "hello-from-temp\n").unwrap();
    h.conv.send("read note".into(), vec![]);
    let mut text = String::new();
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        match h.rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Event::AiConfirm(c)) => h.conv.decide(&c.request, true),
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
    assert!(
        text.contains("hello-from-temp"),
        "{text}; events: {:?}",
        h.events.lock().unwrap()
    );
    assert_eq!(h.steps().last().unwrap().1, StepStatus::Done);
}

#[test]
fn codex_that_dies_at_start_fails_at_once() {
    let h = Harness::start(Agent::Codex, "codex-dies");
    let start = Instant::now();
    h.conv.send("hello".into(), vec![]);
    h.wait(|e| {
        matches!(
            e,
            Event::AiState {
                state: AiState::Failed,
                ..
            }
        )
    });
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn codex_write_asks() {
    let h = Harness::start(Agent::Codex, "codex-write");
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
    assert_eq!(h.steps().last().unwrap().1, StepStatus::Denied);
    assert!(!h.dir.join("work/x").exists());
}

#[test]
fn queued_attachments_are_rechecked_before_use() {
    let h = Harness::start(Agent::Claude, "claude-write");
    h.conv.send("first".into(), vec![]);
    let Event::AiConfirm(c) = h.wait(|e| matches!(e, Event::AiConfirm(_))) else {
        unreachable!()
    };
    let a = h.dir.join("one");
    let b = h.dir.join("two");
    for path in [&a, &b] {
        fs::write(path, "fake").unwrap();
    }
    h.conv.send("second".into(), vec![a.clone(), b.clone()]);
    fs::rename(&a, h.dir.join(".ENV")).unwrap();
    std::os::unix::fs::symlink(".ENV", a).unwrap();
    fs::rename(&b, h.dir.join("old")).unwrap();
    fs::write(b, "replacement").unwrap();
    h.conv.decide(&c.request, false);
    for _ in 0..2 {
        h.wait(|e| matches!(e,Event::Error{message} if message.contains("Attachment changed")));
    }
    h.wait(|e| matches!(e, Event::AiConfirm(_)));
}

#[test]
fn changed_or_withdrawn_asks_are_refused() {
    for (agent, name, prompt) in [
        (Agent::Codex, "codex-write", "change"),
        (Agent::Codex, "codex-write", "withdraw"),
        (Agent::Claude, "claude-write", "withdraw"),
    ] {
        let h = Harness::start(agent, name);
        h.conv.send(prompt.into(), vec![]);
        let Event::AiConfirm(c) = h.wait(|e| matches!(e, Event::AiConfirm(_))) else {
            unreachable!()
        };
        h.wait(|e| matches!(e,Event::AiResolved{request,allow:false} if request==&c.request));
        h.conv.decide(&c.request, true);
        h.wait(|e| matches!(e, Event::AiDone { .. }));
        assert!(!h.dir.join("work/x").exists());
    }
}

#[test]
fn old_approval_does_not_apply_to_another_backend() {
    let mut previous = None;
    for _ in 0..2 {
        let h = Harness::start(Agent::Claude, "claude-write");
        h.conv.send("write".into(), vec![]);
        let Event::AiConfirm(c) = h.wait(|e| matches!(e, Event::AiConfirm(_))) else {
            unreachable!()
        };
        if let Some(old) = previous.as_deref() {
            assert_ne!(old, c.request);
            h.conv.decide(old, true);
        }
        h.conv.decide(&c.request, false);
        h.wait(|e| matches!(e, Event::AiDone { .. }));
        assert!(!h.dir.join("work/x").exists());
        previous = Some(c.request);
    }
}

#[test]
fn two_requests_at_once_are_asked_one_by_one() {
    let h = Harness::start(Agent::Claude, "claude-pair");
    h.conv.send("both".into(), vec![]);
    let ask = || loop {
        if let Event::AiConfirm(c) = h.wait(|_| true) {
            break c;
        }
    };
    let first = ask();
    assert!(first.detail.contains("touch first"), "{}", first.detail);
    h.conv.decide(&first.request, true);
    let second = ask();
    assert!(second.detail.contains("touch second"), "{}", second.detail);
    h.conv.decide(&second.request, false);
    h.wait(|e| matches!(e, Event::AiText { delta } if delta == "allowed denied"));
    h.wait(|e| matches!(e, Event::AiDone { .. }));
}
