use fjodr_ai::{Conversation, ModelSet, Options};
use fjodr_proto::{Agent, AiState, Choice, Entry, Event, ProjectAnswer, ProjectAsk};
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
        Self::start_models(
            agents,
            project_folder,
            t3,
            claude,
            ModelSet::codex_defaults(),
        )
    }

    fn start_models(
        agents: Vec<(Agent, PathBuf)>,
        project_folder: Option<PathBuf>,
        t3: Option<PathBuf>,
        claude: ModelSet,
        codex: ModelSet,
    ) -> Self {
        let dir = tmp();
        let (tx, rx) = mpsc::channel();
        let conv = Conversation::new(
            Options {
                agents,
                claude,
                codex,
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

    fn project(&self) -> ProjectAsk {
        match self.wait(|e| matches!(e, Event::AiProject(_))) {
            Event::AiProject(ask) => ask,
            _ => unreachable!(),
        }
    }

    /// Notices until the next answer ends, each as its code and values.
    fn notices(&self) -> Vec<(String, Vec<String>)> {
        self.collect_until_done()
            .1
            .into_iter()
            .filter_map(|e| match e {
                Event::AiNotice { code, values } => Some((code, values)),
                _ => None,
            })
            .collect()
    }

    fn with_projects() -> (Self, PathBuf) {
        let folder = tmp();
        let h = Self::start_opts(
            vec![(Agent::Claude, fake("claude-plain"))],
            Some(folder.clone()),
            Some(fake("t3")),
            ModelSet::claude_defaults(),
        );
        (h, folder)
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
fn the_marker_after_a_read_steps_up_and_stays_hidden() {
    let h = Harness::start(vec![(Agent::Claude, fake("claude-plain"))]);
    fs::create_dir_all(h.dir.join("work")).unwrap();
    fs::write(h.dir.join("work/note.txt"), "x").unwrap();
    h.conv.send("STEP_THEN_MARKER".into(), vec![]);
    let (text, events) = h.collect_until_done();
    assert!(
        events.iter().any(|e| matches!(e, Event::AiStep(_))),
        "{events:?}"
    );
    assert!(!text.contains("FJODR_NEED_STANDARD"), "{text}");
    let log = log(&h.dir);
    assert_eq!(log.matches("prompt STEP_THEN_MARKER").count(), 2, "{log}");
}

#[test]
fn nothing_starts_over_after_a_step_of_the_user() {
    let h = Harness::start(vec![(Agent::Claude, fake("claude-plain"))]);
    // Without the file the policy says no: that counts as a decision.
    h.conv.send("STEP_THEN_MARKER".into(), vec![]);
    let (text, events) = h.collect_until_done();
    assert_eq!(text, "");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::AiNotice { code, .. } if code == "model.short")),
        "{events:?}"
    );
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
    let ask = h.project();
    assert_eq!(ask.text, message);
    h.conv.project(&ask.request, ProjectAnswer::T3);
    h.wait(|e| {
        matches!(e, Event::AiNotice { code, values } if code == "project.failed"
        && values.iter().any(|value| value.contains("Thread thread-fake-1 was created")))
    });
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

#[test]
fn queued_files_do_not_follow_to_the_other_agent() {
    let h = Harness::start(vec![
        (Agent::Claude, fake("claude-plain")),
        (Agent::Codex, fake("codex-read")),
    ]);
    let file = h.dir.join("note.txt");
    fs::write(&file, "hello").unwrap();
    h.conv.open(Some(Agent::Claude));
    h.conv.send("QUOTA_LATER".into(), vec![]);
    h.conv.send("about this file".into(), vec![file]);
    h.wait(|e| matches!(e, Event::AiNotice { code, .. } if code == "quota.switch"));
    loop {
        match h.wait(|_| true) {
            Event::AiConfirm(c) => h.conv.decide(&c.request, false),
            Event::AiNotice { code, values } if code == "queue.unsent" => {
                assert_eq!(values, vec!["about this file"]);
                break;
            }
            _ => {}
        }
    }
    let log = log(&h.dir);
    assert_eq!(log.matches("turn ").count(), 1, "{log}");
}

#[test]
fn a_stopped_turn_never_comes_back() {
    let h = Harness::start(vec![
        (Agent::Claude, fake("claude-plain")),
        (Agent::Codex, fake("codex-read")),
    ]);
    h.conv.open(Some(Agent::Claude));
    h.conv.send("UNTIL_STOPPED".into(), vec![]);
    h.wait(|e| {
        matches!(
            e,
            Event::AiState {
                state: AiState::Working,
                ..
            }
        )
    });
    h.conv.stop();
    h.wait(|e| matches!(e, Event::AiDone { stopped: true }));
    // The next message waits for the end of the stopped turn and gets its own answer.
    h.conv.send("hello".into(), vec![]);
    let (text, events) = h.collect_until_done();
    assert!(!text.is_empty());
    assert!(
        !events.iter().any(|e| matches!(e, Event::AiNotice { .. })),
        "{events:?}"
    );
    let log = log(&h.dir);
    assert_eq!(log.matches("UNTIL_STOPPED").count(), 1, "{log}");
    assert!(!log.contains("turn "), "Codex got a message: {log}");
}

#[test]
fn a_late_project_answer_does_not_start_another_project() {
    let (h, folder) = Harness::with_projects();
    h.conv.send("Create a new project A".into(), vec![]);
    let first = h.project();
    h.conv.reset();
    h.conv.send("Create a new project B".into(), vec![]);
    let second = h.project();
    assert_ne!(first.request, second.request);
    h.conv.project(&first.request, ProjectAnswer::T3);
    h.conv.project(&second.request, ProjectAnswer::Back);
    h.wait(|e| {
        matches!(
            e,
            Event::AiState {
                state: AiState::Ready,
                ..
            }
        )
    });
    h.conv.send("hello".into(), vec![]);
    h.collect_until_done();
    assert!(!folder.join("t3.log").exists());
    assert!(!log(&h.dir).contains("project"));
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn messages_behind_a_project_keep_their_order() {
    let (h, folder) = Harness::with_projects();
    h.conv.send("Create a new project".into(), vec![]);
    h.conv.send("second".into(), vec![]);
    let ask = h.project();
    h.conv.project(&ask.request, ProjectAnswer::Back);
    h.collect_until_done();
    h.conv.send("third".into(), vec![]);
    h.collect_until_done();
    let log = log(&h.dir);
    let at = |s: &str| log.find(s).unwrap_or_else(|| panic!("{s} not sent: {log}"));
    assert!(at("prompt second") < at("prompt third"));
    let _ = fs::remove_dir_all(folder);
}

#[test]
fn quota_returns_the_messages_that_wait() {
    let h = Harness::start(vec![(Agent::Claude, fake("claude-plain"))]);
    h.conv.send("QUOTA_LATER".into(), vec![]);
    h.conv.send("and then this".into(), vec![]);
    let notices = h.notices();
    assert!(
        notices.contains(&("queue.unsent".into(), vec!["and then this".into()])),
        "{notices:?}"
    );
}

#[test]
fn a_limit_that_comes_only_as_text_changes_agent() {
    let h = Harness::start(vec![
        (Agent::Claude, fake("claude-plain")),
        (Agent::Codex, fake("codex-read")),
    ]);
    h.conv.open(Some(Agent::Claude));
    h.conv.send("TEXT_QUOTA".into(), vec![]);
    h.wait(|e| matches!(e, Event::AiNotice { code, .. } if code == "quota.switch"));
}

fn missing(mut set: ModelSet) -> ModelSet {
    set.light = "no-such-model".into();
    set
}

#[test]
fn claude_really_leaves_a_missing_model() {
    let h = Harness::start_opts(
        vec![(Agent::Claude, fake("claude-plain"))],
        None,
        None,
        missing(ModelSet::claude_defaults()),
    );
    h.conv.send("hello".into(), vec![]);
    h.collect_until_done();
    h.conv.send("hello again".into(), vec![]);
    assert_eq!(h.notices(), vec![], "it says so once");
    let log = log(&h.dir);
    assert_eq!(log.matches("set no-such-model").count(), 1, "{log}");
    assert_eq!(
        log.matches("boot").count(),
        2,
        "started again without a model: {log}"
    );
}

#[test]
fn codex_names_its_default_after_a_missing_model() {
    let h = Harness::start_models(
        vec![(Agent::Codex, fake("codex-read"))],
        None,
        None,
        ModelSet::claude_defaults(),
        missing(ModelSet::codex_defaults()),
    );
    h.conv.send("MARKER_ONLY".into(), vec![]);
    let (_, events) = h.collect_until_done();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::AiNotice { code, .. } if code == "model.default"))
    );
    let log = log(&h.dir);
    assert!(log.contains("thread/start None"), "{log}");
    assert!(log.contains("turn the-default None"), "{log}");
}

#[test]
fn a_missing_model_after_a_step_is_an_error() {
    let h = Harness::start(vec![(Agent::Codex, fake("codex-read"))]);
    h.conv.send("STEP_THEN_MISSING".into(), vec![]);
    h.wait(|e| {
        matches!(
            e,
            Event::AiState {
                state: AiState::Failed,
                ..
            }
        )
    });
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(log(&h.dir).matches("turn ").count(), 1);
}

#[test]
fn a_project_sent_to_t3_stays_in_the_conversation() {
    let (h, folder) = Harness::with_projects();
    h.conv.send("Create a new project".into(), vec![]);
    let ask = h.project();
    h.conv.project(&ask.request, ProjectAnswer::T3);
    h.wait(|e| {
        matches!(
            e,
            Event::AiState {
                state: AiState::Ready,
                ..
            }
        )
    });
    std::thread::sleep(Duration::from_millis(200));
    let Some(Event::AiSnapshot {
        entries, project, ..
    }) = h.conv.snapshot()
    else {
        panic!()
    };
    assert_eq!(project, None);
    assert!(
        matches!(&entries[0], Entry::User { text } if text == "Create a new project"),
        "{entries:?}"
    );
    let _ = fs::remove_dir_all(folder);
}
