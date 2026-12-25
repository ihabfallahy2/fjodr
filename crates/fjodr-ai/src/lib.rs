//! Conversation with an agent CLI.

mod claude;
mod codex;
mod conversation;
mod policy;
mod process;
mod visible;

use conversation::Handle;
use fjodr_proto::{Agent, Event};
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone)]
pub struct Options {
    /// Agent CLIs found on this machine, with their absolute path. The first is the default.
    pub agents: Vec<(Agent, PathBuf)>,
    /// Model per agent; `None` uses the CLI's default.
    pub claude_model: Option<String>,
    pub codex_model: Option<String>,
    /// Private, empty working folder for the agent (mode 0700).
    pub workdir: PathBuf,
    /// Seconds without use before the agent process ends. The conversation can still resume.
    pub idle_timeout: u64,
    /// Seconds a confirmation waits before it counts as a no.
    pub confirm_timeout: u64,
    /// Absolute path of the `fjodr` command, which the agent may use to find files.
    pub fjodr: PathBuf,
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
    /// `Event::AiSnapshot`, or `None` without a conversation.
    pub fn snapshot(&self) -> Option<Event> {
        self.handle.lock().ok()?.snapshot()
    }
    /// Process id of the running agent. The service refuses `ai.decide` from its descendants.
    pub fn pid(&self) -> Option<u32> {
        self.handle.lock().ok()?.pid()
    }
}
