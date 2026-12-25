use fjodr_ai::{Conversation, ModelSet, Options};
use fjodr_proto::{Agent, Choice, Event, ProjectAnswer};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn tmp() -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!("fjodr-route-{}-{n}", std::process::id()));
    fs::create_dir(&p).unwrap();
    p
}

fn fake(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fakes")
        .join(name)
}

struct Harness {
    conv: Conversation,
    rx: mpsc::Receiver<Event>,
    dir: PathBuf,
}

impl Harness {
    fn start(agents: Vec<(Agent, PathBuf)>) -> Self {
        Self::start_opts(agents, None, None, ModelSet::claude_defaults())
    }

    fn start_opts(
        agents: Vec<(Agent, PathBuf)>,
        project_folder: Option<PathBuf>,
        t3: Option<PathBuf>,
        claude: ModelSet,
    ) -> Self {
        let dir = tmp();
        let (tx, rx) = mpsc::channel();
        let conv = Conversation::new(
            Options {
                agents,
                claude,
                codex: ModelSet::codex_defaults(),
                workdir: dir.join("work"),
                idle_timeout: 30,
                confirm_timeout: 5,
                project_folder,
                t3,
            },
            Box::new(move |ev| {
                let _ = tx.send(ev);
            }),
        );
        Self { conv, rx, dir }
    }

    fn wait<F: Fn(&Event) -> bool>(&self, pred: F) -> Event {
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            if let Ok(ev) = self.rx.recv_timeout(Duration::from_millis(100)) {
                let hit = pred(&ev);
                seen.push(format!("{ev:?}"));
                if hit {
                    return ev;
                }
            }
        }
        panic!("timeout; events: {seen:?}");
    }

    fn collect_until_done(&self) -> (String, Vec<Event>) {
        let mut text = String::new();
        let mut events = Vec::new();
        loop {
            let ev = self.wait(|_| true);
            match &ev {
                Event::AiText { delta } => text.push_str(delta),
                Event::AiDone { .. } => {
                    events.push(ev);
                    break;
                }
                Event::AiState {
                    state: fjodr_proto::AiState::Failed,
                    error,
                    ..
                } => panic!("failed {error:?} {events:?}"),
                _ => {}
            }
            events.push(ev);
        }
        (text, events)
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.conv.reset();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn log(dir: &Path) -> String {
    fs::read_to_string(dir.join("work/model.log")).unwrap_or_default()
}

#[test]
fn claude_switches_model_for_the_tier() {
    let h = Harness::start(vec![(Agent::Claude, fake("claude-plain"))]);
    h.conv.open(Some(Agent::Claude));
    h.conv.send("hello".into(), vec![]);
    h.collect_until_done();
    let first = log(&h.dir);
    assert!(first.contains("haiku"), "{first}");
    h.conv.send("please restart the service".into(), vec![]);
    h.collect_until_done();
    let second = log(&h.dir);
    assert!(second.contains("sonnet"), "{second}");
}

#[test]
fn codex_switches_model_and_effort() {
    let h = Harness::start(vec![(Agent::Codex, fake("codex-read"))]);
    h.conv.open(Some(Agent::Codex));
    h.conv.send("hello".into(), vec![]);
    // Codex fake asks for a read; deny it so the turn can finish.
    loop {
        match h.wait(|_| true) {
            Event::AiConfirm(c) => h.conv.decide(&c.request, false),
            Event::AiDone { .. } => break,
            Event::AiState {
                state: fjodr_proto::AiState::Failed,
                error,
                ..
            } => panic!("failed {error:?}"),
            _ => {}
        }
    }
    let first = log(&h.dir);
    assert!(first.contains("gpt-6-luna"), "{first}");
    assert!(first.contains("low"), "{first}");
    h.conv.choose(Choice::Strong);
    h.conv.send("hello again".into(), vec![]);
    loop {
        match h.wait(|_| true) {
            Event::AiConfirm(c) => h.conv.decide(&c.request, false),
            Event::AiDone { .. } => break,
            _ => {}
        }
    }
    let second = log(&h.dir);
    assert!(second.contains("gpt-6.3-astra"), "{second}");
    assert!(second.contains("medium"), "{second}");
}

#[test]
fn step_up_hides_marker_and_retries_once() {
    let h = Harness::start(vec![(Agent::Claude, fake("claude-plain"))]);
    h.conv.send("MARKER_ONLY please".into(), vec![]);
    let (text, _) = h.collect_until_done();
    assert!(!text.contains("FJODR_NEED_STANDARD"), "{text}");
    assert!(text.contains("pong-standard"), "{text}");
    let log = log(&h.dir);
    assert_eq!(log.matches("prompt MARKER_ONLY").count(), 2, "{log}");
}

#[test]
fn step_up_sees_a_marker_split_across_chunks() {
    let h = Harness::start(vec![(Agent::Claude, fake("claude-plain"))]);
    h.conv.send("MARKER_SPLIT please".into(), vec![]);
    let (text, _) = h.collect_until_done();
    assert!(!text.contains("FJODR_NEED_STANDARD"), "{text}");
    assert!(text.contains("pong-standard"), "{text}");
}

#[test]
fn marker_in_the_middle_is_plain_text() {
    let h = Harness::start(vec![(Agent::Claude, fake("claude-plain"))]);
    h.conv.send("MARKER_MID please".into(), vec![]);
    let (text, _) = h.collect_until_done();
    assert!(text.contains("FJODR_NEED_STANDARD"), "{text}");
}

#[test]
fn no_step_up_after_a_step() {
    let h = Harness::start(vec![(Agent::Claude, fake("claude-plain"))]);
    fs::create_dir_all(h.dir.join("work")).unwrap();
    fs::write(h.dir.join("work/note.txt"), "x").unwrap();
    h.conv.send("STEP_THEN_MARKER".into(), vec![]);
    let (text, events) = h.collect_until_done();
    assert!(
        events.iter().any(|e| matches!(e, Event::AiStep(_))),
        "{events:?}"
    );
    assert!(!text.contains("pong-standard"), "{text}");
    let log = log(&h.dir);
    assert_eq!(log.matches("prompt STEP_THEN_MARKER").count(), 1, "{log}");
}

#[test]
fn quota_switches_agent_without_attachments() {
    let h = Harness::start(vec![
        (Agent::Claude, fake("claude-plain")),
        (Agent::Codex, fake("codex-read")),
    ]);
    h.conv.open(Some(Agent::Claude));
    h.conv.send("QUOTA now".into(), vec![]);
    let mut notice = None;
    loop {
        match h.wait(|_| true) {
            Event::AiNotice { code, values } if code == "quota.switch" => {
                notice = Some(values);
            }
            Event::AiConfirm(c) => h.conv.decide(&c.request, false),
            Event::AiDone { .. } if notice.is_some() => break,
            Event::AiState {
                state: fjodr_proto::AiState::Failed,
                error,
                ..
            } => panic!("failed {error:?}"),
            _ => {}
        }
    }
    assert_eq!(notice.unwrap(), vec!["Claude", "Codex"]);
}

#[test]
fn quota_with_attachments_only_notifies() {
    let h = Harness::start(vec![
        (Agent::Claude, fake("claude-plain")),
        (Agent::Codex, fake("codex-read")),
    ]);
    let file = h.dir.join("note.txt");
    fs::write(&file, "hello").unwrap();
    h.conv.open(Some(Agent::Claude));
    h.conv.send("QUOTA now".into(), vec![file]);
    let mut code = None;
    loop {
        match h.wait(|_| true) {
            Event::AiNotice { code: c, .. } => code = Some(c),
            Event::AiDone { .. } => break,
            _ => {}
        }
    }
    assert_eq!(code.as_deref(), Some("quota.attached"));
}

#[test]
fn quota_after_a_step_does_not_switch() {
    let h = Harness::start(vec![
        (Agent::Claude, fake("claude-plain")),
        (Agent::Codex, fake("codex-read")),
    ]);
    fs::create_dir_all(h.dir.join("work")).unwrap();
    fs::write(h.dir.join("work/note.txt"), "x").unwrap();
    h.conv.open(Some(Agent::Claude));
    h.conv.send("STEP_THEN_QUOTA".into(), vec![]);
    let mut codes = Vec::new();
    loop {
        match h.wait(|_| true) {
            Event::AiNotice { code, .. } => codes.push(code),
            Event::AiDone { .. } => break,
            _ => {}
        }
    }
    assert!(codes.iter().any(|c| c == "quota.limit"), "{codes:?}");
    assert!(!codes.iter().any(|c| c == "quota.switch"), "{codes:?}");
    if let Some(Event::AiSnapshot { agent, .. }) = h.conv.snapshot() {
        assert_eq!(agent, Agent::Claude);
    }
}

#[test]
fn quota_when_both_are_out() {
    let h = Harness::start(vec![
        (Agent::Claude, fake("claude-plain")),
        (Agent::Codex, fake("codex-read")),
    ]);
    h.conv.open(Some(Agent::Claude));
    h.conv.send("QUOTA now".into(), vec![]);
    let mut codes = Vec::new();
    loop {
        match h.wait(|_| true) {
            Event::AiNotice { code, .. } => codes.push(code),
            Event::AiConfirm(c) => h.conv.decide(&c.request, false),
            Event::AiDone { .. } if !codes.is_empty() => break,
            _ => {}
        }
    }
    // Codex fake treats QUOTA as a limit too, so the second agent is also out.
    assert!(codes.iter().any(|c| c == "quota.switch"), "{codes:?}");
    assert!(codes.iter().any(|c| c == "quota.both"), "{codes:?}");
}

#[test]
fn unknown_model_uses_the_cli_default() {
    let mut claude = ModelSet::claude_defaults();
    claude.light = "no-such-model".into();
    let h = Harness::start_opts(
        vec![(Agent::Claude, fake("claude-plain"))],
        None,
        None,
        claude,
    );
    h.conv.send("hello".into(), vec![]);
    let mut saw = false;
    loop {
        match h.wait(|_| true) {
            Event::AiNotice { code, values } if code == "model.default" => {
                assert_eq!(values, vec!["no-such-model"]);
                saw = true;
            }
            Event::AiDone { .. } => break,
            _ => {}
        }
    }
    assert!(saw);
}

#[test]
fn t3_receives_the_message_on_stdin() {
    let dir_holder = tmp();
    let folder = dir_holder.join("project");
    fs::create_dir(&folder).unwrap();
    let t3 = fake("t3");
    let mut perms = fs::metadata(&t3).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&t3, perms).unwrap();
    let h = Harness::start_opts(
        vec![(Agent::Claude, fake("claude-plain"))],
        Some(folder.clone()),
        Some(t3),
        ModelSet::claude_defaults(),
    );
    let message = "Create a new project\nwith \"quotes\" and a second line";
    h.conv.send(message.into(), vec![]);
    let Event::AiProject { text } = h.wait(|e| matches!(e, Event::AiProject { .. })) else {
        unreachable!()
    };
    assert_eq!(text, message);
    h.conv.project(ProjectAnswer::T3);
    h.wait(|e| matches!(e, Event::AiNotice { code, .. } if code == "project.opened"));
    let recorded = fs::read_to_string(folder.join("t3.log")).unwrap();
    assert!(recorded.contains("thread"), "{recorded}");
    assert!(recorded.contains("with \"quotes\""), "{recorded}");
    assert!(recorded.contains("\\n"), "{recorded}");
    assert!(
        !recorded.contains(message),
        "message must not be an argument"
    );
    let _ = fs::remove_dir_all(&dir_holder);
}

#[test]
fn snapshot_carries_routing_state() {
    let h = Harness::start(vec![(Agent::Claude, fake("claude-plain"))]);
    h.conv.open(Some(Agent::Claude));
    h.wait(|e| {
        matches!(
            e,
            Event::AiState {
                state: fjodr_proto::AiState::Ready,
                ..
            }
        )
    });
    h.conv.choose(Choice::Standard);
    h.wait(|e| {
        matches!(
            e,
            Event::AiState {
                choice: Some(Choice::Standard),
                ..
            }
        )
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match h.conv.snapshot() {
            Some(Event::AiSnapshot {
                choice: Some(Choice::Standard),
                tier,
                ..
            }) => {
                assert!(tier.is_some());
                break;
            }
            other if Instant::now() >= deadline => panic!("{other:?}"),
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}
