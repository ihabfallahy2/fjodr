//! Conversation with an agent CLI.

pub mod classify;
mod claude;
mod codex;
mod conversation;
pub mod models;
mod policy;
mod process;
pub mod secrets;
pub mod t3;
mod visible;

use conversation::Handle;
use fjodr_proto::{Agent, Choice, Event, ProjectAnswer};
pub use models::ModelSet;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone)]
pub struct Options {
    /// Agent CLIs found on this machine, with their absolute path. The first is the default.
    pub agents: Vec<(Agent, PathBuf)>,
    pub claude: ModelSet,
    pub codex: ModelSet,
    /// Private, empty working folder for the agent (mode 0700).
    pub workdir: PathBuf,
    /// Seconds without use before the agent process ends. The conversation can still resume.
    pub idle_timeout: u64,
    /// Seconds a confirmation waits before it counts as a no.
    pub confirm_timeout: u64,
    /// Folder passed to `t3 thread start`. Without it, project questions go to the strong tier.
    pub project_folder: Option<PathBuf>,
    /// Absolute path of the `t3` CLI, if it is installed.
    pub t3: Option<PathBuf>,
}

impl Options {
    pub fn models(&self, agent: Agent) -> &ModelSet {
        match agent {
            Agent::Claude => &self.claude,
            Agent::Codex => &self.codex,
        }
    }
}

/// One conversation at a time. Methods return at once; everything that happens arrives through
/// the `emit` function given to `new`, already as protocol events, from a background thread.
pub struct Conversation {
    handle: Mutex<Handle>,
}

impl Conversation {
    pub fn new(options: Options, emit: Box<dyn Fn(Event) + Send + Sync>) -> Conversation {
        Conversation {
            handle: Mutex::new(Handle::start(options, emit)),
        }
    }
    pub fn open(&self, agent: Option<Agent>) {
        if let Ok(h) = self.handle.lock() {
            h.open(agent);
        }
    }
    pub fn send(&self, text: String, context: Vec<PathBuf>) {
        if let Ok(h) = self.handle.lock() {
            h.send_text(text, context);
        }
    }
    /// Unknown, answered or expired requests are ignored.
    pub fn decide(&self, request: &str, allow: bool) {
        if let Ok(h) = self.handle.lock() {
            h.decide(request.to_string(), allow);
        }
    }
    pub fn stop(&self) {
        if let Ok(h) = self.handle.lock() {
            h.stop();
        }
    }
    pub fn reset(&self) {
        if let Ok(h) = self.handle.lock() {
            h.reset();
        }
    }
    pub fn choose(&self, choice: Choice) {
        if let Ok(h) = self.handle.lock() {
            h.choose(choice);
        }
    }
    /// Only the question that is on screen can be answered.
    pub fn project(&self, request: &str, answer: ProjectAnswer) {
        if let Ok(h) = self.handle.lock() {
            h.project(request.to_string(), answer);
        }
    }
    /// `Event::AiSnapshot`, or `None` without a conversation.
    pub fn snapshot(&self) -> Option<Event> {
        self.handle.lock().ok()?.snapshot()
    }
    /// Process id of the running agent. The service refuses `ai.decide` from its descendants.
    pub fn pid(&self) -> Option<u32> {
        self.handle.lock().ok()?.pid()
    }
}
