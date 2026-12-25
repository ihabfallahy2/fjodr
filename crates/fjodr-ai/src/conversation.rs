use crate::Options;
use crate::claude;
use crate::codex::{self, FileChanges};
use crate::policy::{self, Attachment, Ctx, Verdict};
use crate::process::AgentProcess;
use fjodr_proto::{Agent, AiState, Confirm, Entry, Event, Step, StepKind, StepStatus};
use serde_json::Value;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

enum Cmd {
    Open(Option<Agent>),
    Send {
        text: String,
        context: Vec<Attachment>,
        omitted: bool,
    },
    Decide {
        request: String,
        allow: bool,
    },
    Stop,
    Reset,
    Shutdown,
}

struct Pending {
    request: String,
    step: String,
    confirm: Confirm,
    proposal: Value,
    since: Instant,
}

struct Live {
    agent: Agent,
    proc: AgentProcess,
    session: Option<String>,
    thread: Option<String>,
    turn: Option<String>,
    next_rpc: u64,
    files: FileChanges,
    started: bool,
}

struct State {
    options: Options,
    emit: Arc<dyn Fn(Event) + Send + Sync>,
    agent: Option<Agent>,
    ai_state: AiState,
    entries: Vec<Entry>,
    pending: Option<Pending>,
    live: Option<Live>,
    waiting: VecDeque<Value>,
    queue: VecDeque<(String, Vec<Attachment>)>,
    attached: Vec<Attachment>,
    assistant: String,
    last_use: Instant,
    working: bool,
    req_seq: u64,
    interrupt_seq: u64,
    saved_session: Option<String>,
    saved_thread: Option<String>,
}

pub struct Handle {
    tx: Sender<Cmd>,
    shared: Arc<Mutex<Shared>>,
}

struct Shared {
    agent: Option<Agent>,
    state: AiState,
    entries: Vec<Entry>,
    pending: Vec<Confirm>,
    pid: Option<u32>,
}

impl Handle {
    pub fn start(options: Options, emit: Box<dyn Fn(Event) + Send + Sync>) -> Self {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Mutex::new(Shared {
            agent: None,
            state: AiState::Idle,
            entries: Vec::new(),
            pending: Vec::new(),
            pid: None,
        }));
        let shared2 = shared.clone();
        let emit: Arc<dyn Fn(Event) + Send + Sync> = Arc::from(emit);
        thread::spawn(move || worker(options, emit, rx, shared2));
        Self { tx, shared }
    }

    pub fn open(&self, agent: Option<Agent>) {
        let _ = self.tx.send(Cmd::Open(agent));
    }
    pub fn send_text(&self, text: String, context: Vec<PathBuf>) {
        let n = context.len();
        let home = home_dir();
        let context: Vec<_> = context
            .iter()
            .filter_map(|path| Attachment::pin(path, &home))
            .collect();
        let _ = self.tx.send(Cmd::Send {
            text,
            omitted: n != context.len(),
            context,
        });
    }
    pub fn decide(&self, request: String, allow: bool) {
        let _ = self.tx.send(Cmd::Decide { request, allow });
    }
    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }
    pub fn reset(&self) {
        let _ = self.tx.send(Cmd::Reset);
    }
    pub fn snapshot(&self) -> Option<Event> {
        let s = self.shared.lock().ok()?;
        let agent = s.agent?;
        Some(Event::AiSnapshot {
            agent,
            state: s.state,
            entries: s.entries.clone(),
            pending: s.pending.clone(),
        })
    }
    pub fn pid(&self) -> Option<u32> {
        self.shared.lock().ok()?.pid
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
    }
}

fn worker(
    options: Options,
    emit: Arc<dyn Fn(Event) + Send + Sync>,
    rx: mpsc::Receiver<Cmd>,
    shared: Arc<Mutex<Shared>>,
) {
    let mut st = State {
        options,
        emit,
        agent: None,
        ai_state: AiState::Idle,
        entries: Vec::new(),
        pending: None,
        live: None,
        queue: VecDeque::new(),
        waiting: VecDeque::new(),
        attached: Vec::new(),
        assistant: String::new(),
        last_use: Instant::now(),
        working: false,
        req_seq: 1,
        interrupt_seq: 1,
        saved_session: None,
        saved_thread: None,
    };
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Cmd::Shutdown) => {
                stop_live(&mut st);
                break;
            }
            Ok(cmd) => handle_cmd(&mut st, cmd),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                stop_live(&mut st);
                break;
            }
        }
        pump_agent(&mut st);
        check_timeouts(&mut st);
        next_ask(&mut st);
        publish(&st, &shared);
    }
}

fn handle_cmd(st: &mut State, cmd: Cmd) {
    match cmd {
        Cmd::Open(agent) => {
            st.last_use = Instant::now();
            let chosen = agent
                .or(st.agent)
                .or_else(|| st.options.agents.first().map(|a| a.0));
            if chosen != st.agent && st.agent.is_some() {
                reset_conversation(st);
            }
            st.agent = chosen;
            if let Err(e) = ensure_process(st) {
                fail(st, e);
            } else {
                set_state(st, AiState::Ready, None);
            }
        }
        Cmd::Send {
            text,
            context,
            omitted,
        } => {
            st.last_use = Instant::now();
            if st.agent.is_none() {
                st.agent = st.options.agents.first().map(|a| a.0);
            }
            if omitted {
                (st.emit)(Event::Error {
                    message: "Attachment unavailable or contains secrets. It was left out.".into(),
                });
            }
            if st.working || st.pending.is_some() {
                st.queue.push_back((text, context));
                return;
            }
            start_turn(st, text, context);
        }
        Cmd::Decide { request, allow } => {
            st.last_use = Instant::now();
            pump_agent(st);
            answer(st, &request, allow);
        }
        Cmd::Stop => {
            st.last_use = Instant::now();
            deny_all(st);
            interrupt(st);
            st.queue.clear();
            finish_turn(st, true);
        }
        Cmd::Reset => {
            reset_conversation(st);
        }
        Cmd::Shutdown => {}
    }
}

fn start_turn(st: &mut State, text: String, mut context: Vec<Attachment>) {
    st.entries.push(Entry::User { text: text.clone() });
    st.assistant.clear();
    if let Err(e) = ensure_process(st) {
        fail(st, e);
        return;
    }
    let home = home_dir();
    context.retain(|a| {
        if a.valid(&home) {
            return true;
        }
        (st.emit)(Event::Error {
            message: "Attachment changed or now points to secrets. It was left out.".into(),
        });
        false
    });
    st.attached = context;
    let mut prompt = text;
    if !st.attached.is_empty() {
        prompt.push_str("\n\nAttached files:\n");
        for p in &st.attached {
            prompt.push_str(&p.path.display().to_string());
            prompt.push('\n');
        }
    }
    set_state(st, AiState::Working, None);
    st.working = true;
    let send_result = match st.live.as_mut() {
        Some(live) if live.agent == Agent::Claude => {
            live.proc.write_line(&claude::user_message(&prompt))
        }
        Some(live) if live.agent == Agent::Codex => {
            if live.thread.is_none() {
                Err(std::io::Error::other("Codex thread is missing"))
            } else {
                let id = live.next_rpc;
                live.next_rpc += 1;
                let thread = live.thread.clone().unwrap();
                live.proc
                    .write_line(&codex::turn_start(id, &thread, &prompt))
            }
        }
        _ => Err(std::io::Error::other("no agent")),
    };
    if let Err(e) = send_result {
        fail(st, format!("Could not send to the agent: {e}"));
    }
}

fn ensure_process(st: &mut State) -> Result<(), String> {
    if st.live.is_some() {
        return Ok(());
    }
    let agent = st
        .agent
        .ok_or_else(|| "No agent is configured".to_string())?;
    let bin = st
        .options
        .agents
        .iter()
        .find(|(a, _)| *a == agent)
        .map(|(_, p)| p.clone())
        .ok_or_else(|| missing_tool(agent))?;
    if !bin.exists() {
        return Err(missing_tool(agent));
    }
    ensure_workdir(&st.options.workdir).map_err(|e| e.to_string())?;
    set_state(st, AiState::Starting, None);
    let instructions = instructions();
    match agent {
        Agent::Claude => {
            let args = claude::args(
                st.options.claude_model.as_deref(),
                st.saved_session.as_deref(),
                instructions,
            );
            let proc = AgentProcess::spawn(
                std::process::Command::new(&bin).args(args),
                &st.options.workdir,
            )
            .map_err(|e| format!("Could not start Claude: {e}"))?;
            st.live = Some(Live {
                agent,
                proc,
                session: None,
                thread: None,
                turn: None,
                next_rpc: 1,
                files: FileChanges::default(),
                started: true,
            });
        }
        Agent::Codex => {
            let mut proc = codex::command(&bin, &home_dir(), &st.options.workdir)
                .and_then(|mut cmd| AgentProcess::spawn(&mut cmd, &st.options.workdir))
                .map_err(|e| format!("Could not start Codex: {e}"))?;
            proc.write_line(&codex::initialize(1))
                .map_err(|e| format!("Could not start Codex: {e}"))?;
            st.live = Some(Live {
                agent,
                proc,
                session: None,
                thread: st.saved_thread.clone(),
                turn: None,
                next_rpc: 2,
                files: FileChanges::default(),
                started: false,
            });
            wait_codex_ready(st, instructions)?;
        }
    }
    Ok(())
}

fn wait_codex_ready(st: &mut State, instructions: &str) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut initialized = false;
    while Instant::now() < deadline {
        let live = st.live.as_mut().ok_or("Codex stopped")?;
        let line = match live.proc.lines.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err("Codex crashed".into()),
        };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            return Err("Codex sent a malformed message".into());
        };
        if msg.get("id") == Some(&Value::from(1)) {
            if msg.get("error").is_some() {
                return Err(codex::classify_error(&msg["error"].to_string()));
            }
            if let Some(live) = st.live.as_mut() {
                live.proc
                    .write_line(&codex::initialized())
                    .map_err(|e| e.to_string())?;
                let id = live.next_rpc;
                live.next_rpc += 1;
                let start = if let Some(thread) = live.thread.clone() {
                    codex::thread_resume(
                        id,
                        &thread,
                        &st.options.workdir,
                        st.options.codex_model.as_deref(),
                        instructions,
                    )
                } else {
                    codex::thread_start(
                        id,
                        &st.options.workdir,
                        st.options.codex_model.as_deref(),
                        instructions,
                    )
                };
                live.proc.write_line(&start).map_err(|e| e.to_string())?;
                initialized = true;
            }
        } else if initialized {
            if let Some(tid) = codex::thread_id_from_start(&msg) {
                if let Some(live) = st.live.as_mut() {
                    live.thread = Some(tid.clone());
                    live.started = true;
                }
                st.saved_thread = Some(tid);
                return Ok(());
            }
            if msg.get("error").is_some() {
                return Err(codex::classify_error(&msg["error"].to_string()));
            }
        }
    }
    Err("Codex did not start".into())
}

fn pump_agent(st: &mut State) {
    loop {
        let line = match st.live.as_mut() {
            Some(live) => live.proc.lines.try_recv().ok(),
            None => None,
        };
        let Some(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            deny_pending(st);
            continue;
        };
        handle_msg(st, msg);
    }
    if let Some(live) = st.live.as_mut()
        && let Ok(Some(_)) = live.proc.try_wait()
    {
        let agent = live.agent;
        st.live = None;
        if st.working {
            fail(st, format!("{} crashed", agent_name(agent)));
        } else if st.ai_state != AiState::Failed {
            set_state(st, AiState::Idle, None);
        }
    }
}

fn handle_msg(st: &mut State, msg: Value) {
    let agent = st.live.as_ref().map(|l| l.agent);
    match agent {
        Some(Agent::Claude) => handle_claude(st, msg),
        Some(Agent::Codex) => handle_codex(st, msg),
        None => {}
    }
}

fn handle_claude(st: &mut State, msg: Value) {
    if msg["type"] == "control_cancel_request" {
        withdraw(st, "request_id", &msg["request_id"]);
        return;
    }
    if msg["type"] == "control_request" && st.pending.is_some() {
        st.waiting.push_back(msg);
        return;
    }
    if let Some(id) = claude::session_id(&msg) {
        if let Some(live) = st.live.as_mut() {
            live.session = Some(id.clone());
        }
        st.saved_session = Some(id);
    }
    if let Some(delta) = claude::text_delta(&msg) {
        push_text(st, &delta);
    }
    if let Some(ask) = claude::parse_ask(&msg, &st.options.workdir) {
        on_ask(st, msg, ask.kind, ask.detail, ask.op);
        return;
    }
    if msg.get("type").and_then(Value::as_str) == Some("control_request") {
        // Unknown control request: refuse.
        if let Some(id) = msg.get("request_id").and_then(Value::as_str)
            && let Some(live) = st.live.as_mut()
        {
            let _ = live.proc.write_line(&claude::control_response(id, false));
        }
    }
    if let Some(done) = claude::result_done(&msg) {
        match done {
            Ok(()) => finish_turn(st, false),
            Err(e) => fail(st, e),
        }
    }
}

fn handle_codex(st: &mut State, msg: Value) {
    if let Some(live) = st.live.as_mut() {
        live.files.remember(&msg);
    }
    if let Some(tid) = codex::turn_id_from_start(&msg)
        && let Some(live) = st.live.as_mut()
    {
        live.turn = Some(tid);
    }
    if let Some(delta) = codex::text_delta(&msg) {
        push_text(st, &delta);
    }
    if msg["method"] == "serverRequest/resolved" {
        withdraw(st, "id", &msg["params"]["requestId"]);
        return;
    }
    if let Some(p) = &st.pending {
        let item = p.proposal.pointer("/params/itemId");
        let withdrawn = match msg["method"].as_str() {
            Some("item/completed" | "item/started") => msg.pointer("/params/item/id") == item,
            Some("item/fileChange/patchUpdated") => !unchanged(st, p),
            _ => false,
        };
        if withdrawn {
            deny_pending(st);
        }
    }
    let Some(live) = &st.live else { return };
    if let Some(ask) = codex::parse_ask(&msg, &st.options.workdir, &live.files) {
        if st.pending.is_some() {
            st.waiting.push_back(msg);
            return;
        }
        on_ask(st, msg, ask.kind, ask.detail, ask.op);
        return;
    }
    if let Some(done) = codex::turn_done(&msg) {
        match done {
            Ok(()) => finish_turn(st, false),
            Err(e) => fail(st, e),
        }
    }
}

fn on_ask(st: &mut State, proposal: Value, kind: StepKind, detail: String, op: policy::Op) {
    if !st.working || matches!(op, policy::Op::Invalid) {
        reply_ask(st, &proposal, false);
        return;
    }
    let ctx = Ctx {
        home: home_dir(),
        workdir: st.options.workdir.clone(),
        attached: st.attached.clone(),
    };
    let verdict = policy::judge(&op, &ctx);
    let seq = st.req_seq;
    st.req_seq += 1;
    let step_id = format!("s{seq}");
    (st.emit)(Event::AiStep(Step {
        id: step_id.clone(),
        kind,
        detail: detail.clone(),
        status: StepStatus::Running,
    }));
    st.entries.push(Entry::Step(Step {
        id: step_id.clone(),
        kind,
        detail: detail.clone(),
        status: StepStatus::Running,
    }));
    match verdict {
        Verdict::Allow => reply_ask(st, &proposal, true),
        Verdict::Deny => {
            reply_ask(st, &proposal, false);
            set_step(st, &step_id, StepStatus::Denied);
        }
        Verdict::Confirm => {
            let Ok(uuid) = std::fs::read_to_string("/proc/sys/kernel/random/uuid") else {
                reply_ask(st, &proposal, false);
                set_step(st, &step_id, StepStatus::Denied);
                return;
            };
            let request = uuid.trim().to_owned();
            let confirm = Confirm {
                request: request.clone(),
                kind,
                detail: detail.clone(),
                reason: None,
                danger: policy::danger(&detail),
            };
            st.pending = Some(Pending {
                request: request.clone(),
                step: step_id,
                confirm: confirm.clone(),
                proposal,
                since: Instant::now(),
            });
            set_state(st, AiState::Waiting, None);
            (st.emit)(Event::AiConfirm(confirm));
        }
    }
}

fn unchanged(st: &State, p: &Pending) -> bool {
    let Some(live) = &st.live else { return false };
    let cwd = &st.options.workdir;
    let current = match live.agent {
        Agent::Claude => claude::parse_ask(&p.proposal, cwd).map(|a| (a.detail, a.op)),
        Agent::Codex => codex::parse_ask(&p.proposal, cwd, &live.files).map(|a| (a.detail, a.op)),
    };
    current.is_some_and(|(detail, op)| {
        detail == p.confirm.detail
            && policy::judge(
                &op,
                &Ctx {
                    home: home_dir(),
                    workdir: cwd.clone(),
                    attached: st.attached.clone(),
                },
            ) == Verdict::Confirm
    })
}

fn answer(st: &mut State, request: &str, allow: bool) {
    let Some(pending) = st.pending.take() else {
        return;
    };
    if pending.request != request {
        st.pending = Some(pending);
        return;
    }
    // Approve exactly the input that was shown.
    let allow = allow
        && pending.since.elapsed() < Duration::from_secs(st.options.confirm_timeout.max(1))
        && unchanged(st, &pending);
    reply_pending(st, &pending, allow);
    (st.emit)(Event::AiResolved {
        request: pending.request,
        allow,
    });
    set_state(st, AiState::Working, None);
}

fn reply_pending(st: &mut State, pending: &Pending, allow: bool) {
    reply_ask(st, &pending.proposal, allow);
    if !allow {
        set_step(st, &pending.step, StepStatus::Denied);
    }
}

fn set_step(st: &mut State, id: &str, status: StepStatus) {
    let found = st.entries.iter_mut().rev().find_map(|e| match e {
        Entry::Step(s) if s.id == id => Some(s),
        _ => None,
    });
    if let Some(step) = found {
        step.status = status;
        (st.emit)(Event::AiStep(step.clone()));
    }
}

/// The agents do not report each approved step, so the end of the turn settles them.
fn settle_steps(st: &mut State, status: StepStatus) {
    let running: Vec<String> = st
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Step(s) if s.status == StepStatus::Running => Some(s.id.clone()),
            _ => None,
        })
        .collect();
    for id in running {
        set_step(st, &id, status);
    }
}

fn reply_ask(st: &mut State, msg: &Value, allow: bool) {
    let Some(live) = &mut st.live else { return };
    let line = match live.agent {
        Agent::Claude => msg["request_id"]
            .as_str()
            .map(|id| claude::control_response(id, allow)),
        Agent::Codex => msg["method"]
            .as_str()
            .map(|method| codex::approval_reply(&msg["id"], method, allow)),
    };
    if let Some(line) = line {
        let _ = live.proc.write_line(&line);
    }
}

/// The agent took a request back: nobody may answer it any more.
fn withdraw(st: &mut State, key: &str, id: &Value) {
    st.waiting.retain(|msg| &msg[key] != id);
    if st.pending.as_ref().is_some_and(|p| &p.proposal[key] == id) {
        deny_pending(st);
    }
}

/// Requests that arrived while another one was on screen are shown one by one.
fn next_ask(st: &mut State) {
    while st.pending.is_none()
        && let Some(msg) = st.waiting.pop_front()
    {
        handle_msg(st, msg);
    }
}

fn deny_all(st: &mut State) {
    deny_pending(st);
    while let Some(msg) = st.waiting.pop_front() {
        reply_ask(st, &msg, false);
    }
}

fn deny_pending(st: &mut State) {
    if let Some(p) = st.pending.take() {
        reply_pending(st, &p, false);
        (st.emit)(Event::AiResolved {
            request: p.request,
            allow: false,
        });
    }
}

fn push_text(st: &mut State, delta: &str) {
    st.assistant.push_str(delta);
    (st.emit)(Event::AiText {
        delta: delta.to_string(),
    });
}

fn finish_turn(st: &mut State, stopped: bool) {
    deny_pending(st);
    if !st.working && st.ai_state != AiState::Waiting {
        return;
    }
    if !st.assistant.is_empty() {
        st.entries.push(Entry::Assistant {
            text: std::mem::take(&mut st.assistant),
        });
    }
    st.working = false;
    let status = if stopped {
        StepStatus::Failed
    } else {
        StepStatus::Done
    };
    settle_steps(st, status);
    (st.emit)(Event::AiDone { stopped });
    set_state(st, AiState::Ready, None);
    if let Some((text, context)) = st.queue.pop_front() {
        start_turn(st, text, context);
    }
}

fn interrupt(st: &mut State) {
    if let Some(live) = st.live.as_mut() {
        match live.agent {
            Agent::Claude => {
                let id = format!("i{}", st.interrupt_seq);
                st.interrupt_seq += 1;
                let _ = live.proc.write_line(&claude::interrupt(&id));
            }
            Agent::Codex => {
                if let (Some(thread), Some(turn)) = (live.thread.clone(), live.turn.clone()) {
                    let id = live.next_rpc;
                    live.next_rpc += 1;
                    let _ = live
                        .proc
                        .write_line(&codex::turn_interrupt(id, &thread, &turn));
                }
            }
        }
    }
}

fn check_timeouts(st: &mut State) {
    if let Some(pending) = &st.pending
        && pending.since.elapsed() >= Duration::from_secs(st.options.confirm_timeout.max(1))
    {
        let request = pending.request.clone();
        answer(st, &request, false);
    }
    if st.live.is_some()
        && !st.working
        && st.pending.is_none()
        && st.last_use.elapsed() >= Duration::from_secs(st.options.idle_timeout.max(1))
    {
        // Keep session/thread ids so the next message can resume.
        let session = st.live.as_ref().and_then(|l| l.session.clone());
        let thread = st.live.as_ref().and_then(|l| l.thread.clone());
        stop_live(st);
        st.saved_session = session;
        st.saved_thread = thread;
        set_state(st, AiState::Idle, None);
    }
}

fn reset_conversation(st: &mut State) {
    deny_all(st);
    stop_live(st);
    st.entries.clear();
    st.queue.clear();
    st.assistant.clear();
    st.working = false;
    st.attached.clear();
    st.saved_session = None;
    st.saved_thread = None;
    set_state(st, AiState::Idle, None);
}

fn stop_live(st: &mut State) {
    if let Some(mut live) = st.live.take() {
        live.proc.kill();
    }
}

fn fail(st: &mut State, error: String) {
    deny_all(st);
    st.working = false;
    settle_steps(st, StepStatus::Failed);
    stop_live(st);
    set_state(st, AiState::Failed, Some(error));
    (st.emit)(Event::AiDone { stopped: false });
}

fn set_state(st: &mut State, state: AiState, error: Option<String>) {
    st.ai_state = state;
    (st.emit)(Event::AiState {
        state,
        agent: st.agent,
        error,
    });
}

fn publish(st: &State, shared: &Arc<Mutex<Shared>>) {
    if let Ok(mut s) = shared.lock() {
        s.agent = st.agent;
        s.state = st.ai_state;
        s.entries = st.entries.clone();
        s.pending = st.pending.iter().map(|p| p.confirm.clone()).collect();
        s.pid = st.live.as_ref().map(|l| l.proc.pid());
    }
}

fn missing_tool(agent: Agent) -> String {
    format!("{} is not installed", agent_name(agent))
}

fn agent_name(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "Claude",
        Agent::Codex => "Codex",
    }
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn ensure_workdir(path: &PathBuf) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn instructions() -> &'static str {
    "You live in a small search bar on an Omarchy desktop. Answer briefly in the user's language. \
You have no terminal, so use run0 instead of sudo. Follow the Omarchy skill files if they are present. \
You may prepare a purchase but never place an order or pay. \
You cannot search the user's files. The user can attach results from the bar. \
Do not open secrets such as keys, tokens, credential files or .env files."
}

#[test]
fn no_search_instructions() {
    assert!(!instructions().contains("fjodr find"));
    assert!(instructions().contains("attach results from the bar"));
}
