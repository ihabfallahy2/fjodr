use crate::Options;
use crate::classify::{self, Kind};
use crate::claude;
use crate::codex::{self, FileChanges};
use crate::models::{self, display_name};
use crate::policy::{self, Attachment, Ctx, Verdict};
use crate::process::AgentProcess;
use fjodr_proto::{
    Agent, AiState, Choice, Confirm, Entry, Event, ProjectAnswer, Step, StepKind, StepStatus, Tier,
};
use serde_json::Value;
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// The light model replies with only this when it cannot answer well.
pub const STEP_MARKER: &str = "FJODR_NEED_STANDARD";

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
    Choose(Choice),
    Project(ProjectAnswer),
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
    light_prompt: bool,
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
    choice: Choice,
    floor: Tier,
    tier: Tier,
    model: String,
    cli_default: bool,
    pending_project: Option<String>,
    last_text: String,
    last_context: Vec<Attachment>,
    hold: String,
    holding: bool,
    stepped: bool,
    step_started: bool,
    quota_tried: bool,
    quota_reset: Option<String>,
    quota_hit: bool,
    retry: Option<Retry>,
}

#[derive(Clone, Copy)]
enum Retry {
    StepUp,
    Quota,
    DefaultModel,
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
    model: String,
    tier: Tier,
    choice: Choice,
    project: Option<String>,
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
            model: String::new(),
            tier: Tier::Light,
            choice: Choice::Auto,
            project: None,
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
    pub fn choose(&self, choice: Choice) {
        let _ = self.tx.send(Cmd::Choose(choice));
    }
    pub fn project(&self, answer: ProjectAnswer) {
        let _ = self.tx.send(Cmd::Project(answer));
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
            model: nonempty(&s.model),
            tier: Some(s.tier),
            choice: Some(s.choice),
            project: s.project.clone(),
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
    let choice = initial_choice(&options);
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
        choice,
        floor: Tier::Light,
        tier: Tier::Light,
        model: String::new(),
        cli_default: false,
        pending_project: None,
        last_text: String::new(),
        last_context: Vec::new(),
        hold: String::new(),
        holding: false,
        stepped: false,
        step_started: false,
        quota_tried: false,
        quota_reset: None,
        quota_hit: false,
        retry: None,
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
        if let Some(retry) = st.retry.take() {
            apply_retry(&mut st, retry);
        }
        publish(&st, &shared);
    }
}

fn initial_choice(options: &Options) -> Choice {
    if options
        .agents
        .first()
        .is_some_and(|(a, _)| options.models(*a).is_fixed())
    {
        Choice::Fixed
    } else {
        Choice::Auto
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
            refresh_choice(st);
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
            refresh_choice(st);
            if omitted {
                (st.emit)(Event::Error {
                    message: "Attachment unavailable or contains secrets. It was left out.".into(),
                });
            }
            if st.working || st.pending.is_some() || st.pending_project.is_some() {
                st.queue.push_back((text, context));
                return;
            }
            consider_turn(st, text, context);
        }
        Cmd::Decide { request, allow } => {
            st.last_use = Instant::now();
            pump_agent(st);
            answer(st, &request, allow);
        }
        Cmd::Choose(choice) => {
            st.last_use = Instant::now();
            if st.choice == Choice::Fixed || choice == Choice::Fixed {
                return;
            }
            st.choice = choice;
            set_state(st, st.ai_state, None);
        }
        Cmd::Project(answer) => {
            st.last_use = Instant::now();
            answer_project(st, answer);
        }
        Cmd::Stop => {
            st.last_use = Instant::now();
            deny_all(st);
            interrupt(st);
            st.queue.clear();
            st.pending_project = None;
            finish_turn(st, true);
        }
        Cmd::Reset => {
            reset_conversation(st);
        }
        Cmd::Shutdown => {}
    }
}

fn refresh_choice(st: &mut State) {
    if let Some(agent) = st.agent
        && st.options.models(agent).is_fixed()
    {
        st.choice = Choice::Fixed;
    } else if st.choice == Choice::Fixed {
        st.choice = Choice::Auto;
    }
}

fn consider_turn(st: &mut State, text: String, context: Vec<Attachment>) {
    let kind = classify::classify(&text, !context.is_empty());
    if kind == Kind::Project && project_panel(st) {
        st.pending_project = Some(text.clone());
        (st.emit)(Event::AiProject { text });
        set_state(st, AiState::Ready, None);
        return;
    }
    let mut tier = chosen_tier(st, kind);
    if kind == Kind::Project {
        tier = tier.max(Tier::Strong);
    }
    st.floor = st.floor.max(tier);
    st.tier = tier;
    start_turn(st, text, context, false);
}

fn chosen_tier(st: &State, kind: Kind) -> Tier {
    if st.choice == Choice::Fixed {
        return Tier::Standard;
    }
    if let Some(tier) = models::choice_tier(st.choice) {
        return tier;
    }
    classify::raise(st.floor, kind)
}

fn project_panel(st: &State) -> bool {
    st.options.project_folder.is_some() && st.options.t3.as_ref().is_some_and(|p| p.exists())
}

fn answer_project(st: &mut State, answer: ProjectAnswer) {
    let Some(text) = st.pending_project.take() else {
        return;
    };
    match answer {
        ProjectAnswer::Back => {
            set_state(st, AiState::Ready, None);
        }
        ProjectAnswer::Here => {
            st.floor = Tier::Strong;
            st.tier = Tier::Strong;
            start_turn(st, text, Vec::new(), false);
        }
        ProjectAnswer::T3 => {
            let notice = open_in_t3(st, &text);
            push_notice(st, notice.0, notice.1);
            set_state(st, AiState::Ready, None);
        }
    }
}

fn open_in_t3(st: &State, text: &str) -> (&'static str, Vec<String>) {
    let (Some(t3), Some(folder)) = (&st.options.t3, &st.options.project_folder) else {
        return ("project.failed", vec!["T3 Code is not available".into()]);
    };
    match run_t3(t3, folder, text) {
        Ok(id) => ("project.opened", vec![id]),
        Err(e) => ("project.failed", vec![e]),
    }
}

fn run_t3(t3: &Path, folder: &Path, text: &str) -> Result<String, String> {
    let mut child = Command::new(t3)
        .args(["thread", "start"])
        .arg(folder)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(if err.trim().is_empty() {
            "t3 thread start failed".into()
        } else {
            err.trim().to_string()
        });
    }
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let app = Command::new(t3)
        .args(["app"])
        .arg(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .status()
        .map_err(|e| e.to_string())?;
    if !app.success() {
        return Err("t3 app failed".into());
    }
    Ok(id)
}

fn start_turn(st: &mut State, text: String, mut context: Vec<Attachment>, resume: bool) {
    if !resume {
        st.entries.push(Entry::User { text: text.clone() });
        st.stepped = false;
        st.quota_tried = false;
        st.cli_default = false;
    }
    st.assistant.clear();
    st.hold.clear();
    st.holding = st.tier == Tier::Light && st.choice != Choice::Fixed && !st.stepped;
    st.step_started = false;
    st.quota_reset = None;
    st.quota_hit = false;
    st.last_text = text.clone();
    st.last_context = context.clone();
    if let Err(e) = ensure_process(st) {
        fail(st, e);
        return;
    }
    if let Err(e) = prepare_model(st) {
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
    if st.holding {
        prompt.push_str(
            "\n\nIf you cannot answer this well, reply with only FJODR_NEED_STANDARD and nothing else.",
        );
    }
    if !st.attached.is_empty() {
        prompt.push_str("\n\nAttached files:\n");
        for p in &st.attached {
            prompt.push_str(&p.path.display().to_string());
            prompt.push('\n');
        }
    }
    set_state(st, AiState::Working, None);
    st.working = true;
    let send_result = write_prompt(st, &prompt);
    if let Err(e) = send_result {
        fail(st, format!("Could not send to the agent: {e}"));
    }
}

fn write_prompt(st: &mut State, prompt: &str) -> std::io::Result<()> {
    match st.live.as_mut() {
        Some(live) if live.agent == Agent::Claude => {
            live.proc.write_line(&claude::user_message(prompt))
        }
        Some(live) if live.agent == Agent::Codex => {
            if live.thread.is_none() {
                Err(std::io::Error::other("Codex thread is missing"))
            } else {
                let id = live.next_rpc;
                live.next_rpc += 1;
                let thread = live.thread.clone().unwrap();
                let model = if st.cli_default {
                    None
                } else {
                    Some(st.model.as_str())
                };
                let effort = if st.cli_default {
                    None
                } else {
                    Some(models::effort_for(st.tier))
                };
                live.proc
                    .write_line(&codex::turn_start(id, &thread, prompt, model, effort))
            }
        }
        _ => Err(std::io::Error::other("no agent")),
    }
}

fn prepare_model(st: &mut State) -> Result<(), String> {
    let agent = st
        .agent
        .ok_or_else(|| "No agent is configured".to_string())?;
    if st.cli_default {
        st.model.clear();
        return Ok(());
    }
    let name = st.options.models(agent).name(st.tier).to_string();
    st.model = name.clone();
    if st.live.as_ref().is_some_and(|l| l.agent == Agent::Claude) {
        set_claude_model(st, &name)?;
    }
    Ok(())
}

fn set_claude_model(st: &mut State, model: &str) -> Result<(), String> {
    let id = format!("m{}", st.req_seq);
    st.req_seq += 1;
    {
        let live = st.live.as_mut().ok_or("Claude stopped")?;
        live.proc
            .write_line(&claude::set_model(&id, model))
            .map_err(|e| e.to_string())?;
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        let line = {
            let live = st.live.as_mut().ok_or("Claude stopped")?;
            match live.proc.lines.recv_timeout(Duration::from_millis(200)) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err("Claude crashed".into()),
            }
        };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(full) = claude::init_model(&msg) {
            st.model = full;
        }
        if let Some((rid, result)) = claude::set_model_result(&msg)
            && rid == id
        {
            match result {
                Ok(full) => {
                    if !full.is_empty() {
                        st.model = full;
                    }
                    return Ok(());
                }
                Err(err) => {
                    if claude::looks_like_missing_model(&err) || !err.is_empty() {
                        notice_default(st, model);
                        return Ok(());
                    }
                    return Err(err);
                }
            }
        }
        handle_msg(st, msg);
    }
    notice_default(st, model);
    Ok(())
}

fn notice_default(st: &mut State, wanted: &str) {
    st.cli_default = true;
    st.model.clear();
    push_notice(st, "model.default", vec![wanted.to_string()]);
}

fn ensure_process(st: &mut State) -> Result<(), String> {
    let want_light = st.tier == Tier::Light && st.choice != Choice::Fixed;
    if let Some(live) = &st.live {
        if live.light_prompt == want_light {
            return Ok(());
        }
        let session = live.session.clone();
        let thread = live.thread.clone();
        stop_live(st);
        st.saved_session = session.or(st.saved_session.clone());
        st.saved_thread = thread.or(st.saved_thread.clone());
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
    let instructions = instructions(want_light);
    let start_model = if st.cli_default {
        None
    } else {
        Some(st.options.models(agent).name(st.tier).to_string())
    };
    match agent {
        Agent::Claude => {
            let args = claude::args(
                start_model.as_deref(),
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
                light_prompt: want_light,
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
                light_prompt: want_light,
            });
            wait_codex_ready(st, instructions, start_model.as_deref())?;
        }
    }
    Ok(())
}

fn wait_codex_ready(st: &mut State, instructions: &str, model: Option<&str>) -> Result<(), String> {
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
                    codex::thread_resume(id, &thread, &st.options.workdir, model, instructions)
                } else {
                    codex::thread_start(id, &st.options.workdir, model, instructions)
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
                let info = msg
                    .pointer("/error/codexErrorInfo")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if codex::is_missing_model(info) {
                    if let Some(wanted) = model {
                        notice_default(st, wanted);
                    }
                    return wait_codex_ready_default(st, instructions);
                }
                return Err(codex::classify_error(&msg["error"].to_string()));
            }
        }
    }
    Err("Codex did not start".into())
}

fn wait_codex_ready_default(st: &mut State, instructions: &str) -> Result<(), String> {
    if let Some(live) = st.live.as_mut() {
        let id = live.next_rpc;
        live.next_rpc += 1;
        let start = if let Some(thread) = live.thread.clone() {
            codex::thread_resume(id, &thread, &st.options.workdir, None, instructions)
        } else {
            codex::thread_start(id, &st.options.workdir, None, instructions)
        };
        live.proc.write_line(&start).map_err(|e| e.to_string())?;
    }
    wait_codex_ready(st, instructions, None)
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
    if let Some(reset) = claude::rate_limit_rejected(&msg) {
        st.quota_reset = reset.or(st.quota_reset.clone());
        st.quota_hit = true;
        return;
    }
    if let Some(full) = claude::init_model(&msg) {
        st.model = full;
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
    if msg.get("type").and_then(Value::as_str) == Some("control_request")
        && let Some(id) = msg.get("request_id").and_then(Value::as_str)
        && let Some(live) = st.live.as_mut()
    {
        let _ = live.proc.write_line(&claude::control_response(id, false));
    }
    if let Some(done) = claude::result_done(&msg) {
        match done {
            Ok(()) => finish_turn(st, false),
            Err(e) => {
                if st.quota_hit || claude::looks_like_limit(&e) {
                    st.retry = Some(Retry::Quota);
                } else if claude::looks_like_missing_model(&e) && !st.cli_default {
                    st.retry = Some(Retry::DefaultModel);
                } else {
                    fail(st, e);
                }
            }
        }
    }
}

fn handle_codex(st: &mut State, msg: Value) {
    if let Some(live) = st.live.as_mut() {
        live.files.remember(&msg);
    }
    if let Some((_, text, info)) = codex::rpc_error(&msg) {
        let info = info.unwrap_or_default();
        if codex::is_usage_limit(&info) {
            st.quota_reset = codex::reset_hint(&msg);
            st.quota_hit = true;
            st.retry = Some(Retry::Quota);
            return;
        }
        if codex::is_missing_model(&info) && !st.cli_default {
            st.retry = Some(Retry::DefaultModel);
            return;
        }
        fail(st, codex::classify_error(&text));
        return;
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
    if let Some(info) = codex::error_info(&msg) {
        if codex::is_usage_limit(&info) {
            st.quota_reset = codex::reset_hint(&msg);
            st.quota_hit = true;
            st.retry = Some(Retry::Quota);
            return;
        }
        if codex::is_missing_model(&info) && !st.cli_default {
            st.retry = Some(Retry::DefaultModel);
            return;
        }
    }
    if let Some(done) = codex::turn_done(&msg) {
        match done {
            Ok(()) => {
                if st.quota_hit {
                    st.retry = Some(Retry::Quota);
                } else {
                    finish_turn(st, false);
                }
            }
            Err(e) => fail(st, e),
        }
    }
}

fn on_ask(st: &mut State, proposal: Value, kind: StepKind, detail: String, op: policy::Op) {
    if !st.working || matches!(op, policy::Op::Invalid) {
        reply_ask(st, &proposal, false);
        return;
    }
    st.step_started = true;
    release_hold(st);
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

fn withdraw(st: &mut State, key: &str, id: &Value) {
    st.waiting.retain(|msg| &msg[key] != id);
    if st.pending.as_ref().is_some_and(|p| &p.proposal[key] == id) {
        deny_pending(st);
    }
}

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
    if st.holding {
        st.hold.push_str(delta);
        let trimmed = st.hold.trim();
        if trimmed == STEP_MARKER {
            return;
        }
        if STEP_MARKER.starts_with(trimmed) && !trimmed.is_empty() {
            return;
        }
        if trimmed.starts_with(STEP_MARKER) && trimmed[STEP_MARKER.len()..].trim().is_empty() {
            return;
        }
        release_hold(st);
        return;
    }
    emit_text(st, delta);
}

fn release_hold(st: &mut State) {
    if !st.holding && st.hold.is_empty() {
        return;
    }
    st.holding = false;
    let held = std::mem::take(&mut st.hold);
    if held.trim() == STEP_MARKER {
        return;
    }
    if !held.is_empty() {
        emit_text(st, &held);
    }
}

fn emit_text(st: &mut State, delta: &str) {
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
    if st.quota_hit {
        st.retry = Some(Retry::Quota);
        st.working = false;
        return;
    }
    if st.holding {
        let marker = st.hold.trim() == STEP_MARKER;
        if marker && !stopped && !st.step_started && !st.stepped && st.tier == Tier::Light {
            st.hold.clear();
            st.holding = false;
            st.retry = Some(Retry::StepUp);
            st.working = false;
            return;
        }
        release_hold(st);
    }
    if st.assistant.trim() == STEP_MARKER {
        st.assistant.clear();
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
    if st.pending_project.is_none()
        && let Some((text, context)) = st.queue.pop_front()
    {
        consider_turn(st, text, context);
    }
}

fn apply_retry(st: &mut State, retry: Retry) {
    match retry {
        Retry::StepUp => {
            st.stepped = true;
            st.tier = Tier::Standard;
            st.floor = st.floor.max(Tier::Standard);
            let text = st.last_text.clone();
            let context = st.last_context.clone();
            start_turn(st, text, context, true);
        }
        Retry::DefaultModel => {
            let wanted = st.model.clone();
            notice_default(st, &wanted);
            st.assistant.clear();
            st.hold.clear();
            let text = st.last_text.clone();
            let context = st.last_context.clone();
            start_turn(st, text, context, true);
        }
        Retry::Quota => handle_quota(st),
    }
}

fn handle_quota(st: &mut State) {
    deny_all(st);
    st.working = false;
    st.assistant.clear();
    st.hold.clear();
    st.holding = false;
    let current = st.agent.unwrap_or(Agent::Claude);
    let other = match current {
        Agent::Claude => Agent::Codex,
        Agent::Codex => Agent::Claude,
    };
    let other_installed = st
        .options
        .agents
        .iter()
        .any(|(a, p)| *a == other && p.exists());
    let attached = !st.last_context.is_empty();
    if st.step_started || st.quota_tried || attached || !other_installed {
        if attached {
            push_notice(st, "quota.attached", vec![agent_name(current).into()]);
        } else if st.step_started {
            push_notice(st, "quota.limit", vec![agent_name(current).into()]);
        } else {
            let mut values = Vec::new();
            if let Some(reset) = st.quota_reset.clone() {
                values.push(reset);
            }
            push_notice(st, "quota.both", values);
        }
        (st.emit)(Event::AiDone { stopped: false });
        set_state(st, AiState::Ready, None);
        return;
    }
    st.quota_tried = true;
    push_notice(
        st,
        "quota.switch",
        vec![agent_name(current).into(), agent_name(other).into()],
    );
    stop_live(st);
    st.saved_session = None;
    st.saved_thread = None;
    st.agent = Some(other);
    refresh_choice(st);
    let text = st.last_text.clone();
    let context = st.last_context.clone();
    start_turn(st, text, context, true);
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
    st.floor = Tier::Light;
    st.tier = Tier::Light;
    st.model.clear();
    st.cli_default = false;
    st.pending_project = None;
    st.hold.clear();
    st.holding = false;
    st.stepped = false;
    st.step_started = false;
    st.quota_tried = false;
    st.quota_hit = false;
    st.retry = None;
    refresh_choice_reset(st);
    set_state(st, AiState::Idle, None);
}

fn refresh_choice_reset(st: &mut State) {
    st.choice = initial_choice(&st.options);
    if let Some(agent) = st.agent
        && st.options.models(agent).is_fixed()
    {
        st.choice = Choice::Fixed;
    }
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
        model: shown_model(st),
        tier: Some(st.tier),
        choice: Some(st.choice),
    });
}

fn shown_model(st: &State) -> Option<String> {
    if st.cli_default || st.model.is_empty() {
        None
    } else {
        Some(display_name(&st.model))
    }
}

fn publish(st: &State, shared: &Arc<Mutex<Shared>>) {
    if let Ok(mut s) = shared.lock() {
        s.agent = st.agent;
        s.state = st.ai_state;
        s.entries = st.entries.clone();
        s.pending = st.pending.iter().map(|p| p.confirm.clone()).collect();
        s.pid = st.live.as_ref().map(|l| l.proc.pid());
        s.model = shown_model(st).unwrap_or_default();
        s.tier = st.tier;
        s.choice = st.choice;
        s.project = st.pending_project.clone();
    }
}

fn push_notice(st: &mut State, code: &str, values: Vec<String>) {
    st.entries.push(Entry::Notice {
        code: code.into(),
        values: values.clone(),
    });
    (st.emit)(Event::AiNotice {
        code: code.into(),
        values,
    });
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

fn nonempty(s: &str) -> Option<String> {
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

fn instructions(light: bool) -> &'static str {
    if light {
        "You live in a small search bar on an Omarchy desktop. Answer briefly in the user's language. \
You have no terminal, so use run0 instead of sudo. Follow the Omarchy skill files if they are present. \
You may prepare a purchase but never place an order or pay. \
You cannot search the user's files. The user can attach results from the bar. \
Do not open secrets such as keys, tokens, credential files or .env files. \
If you cannot answer well, reply with only FJODR_NEED_STANDARD and nothing else."
    } else {
        "You live in a small search bar on an Omarchy desktop. Answer briefly in the user's language. \
You have no terminal, so use run0 instead of sudo. Follow the Omarchy skill files if they are present. \
You may prepare a purchase but never place an order or pay. \
You cannot search the user's files. The user can attach results from the bar. \
Do not open secrets such as keys, tokens, credential files or .env files."
    }
}

#[test]
fn no_search_instructions() {
    assert!(!instructions(false).contains("fjodr find"));
    assert!(instructions(false).contains("attach results from the bar"));
    assert!(instructions(true).contains(STEP_MARKER));
}
