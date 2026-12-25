//! Conversation with an agent CLI. This is the agreed public API; the implementation is pending.

use fjodr_proto::{Agent, Event};
use std::path::PathBuf;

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
pub struct Conversation {}

impl Conversation {
    pub fn new(_options: Options, _emit: Box<dyn Fn(Event) + Send + Sync>) -> Conversation {
        todo!()
    }
    pub fn open(&self, _agent: Option<Agent>) {
        todo!()
    }
    pub fn send(&self, _text: String, _context: Vec<PathBuf>) {
        todo!()
    }
    /// Unknown, answered or expired requests are ignored.
    pub fn decide(&self, _request: &str, _allow: bool) {
        todo!()
    }
    pub fn stop(&self) {
        todo!()
    }
    pub fn reset(&self) {
        todo!()
    }
    /// `Event::AiSnapshot`, or `None` without a conversation.
    pub fn snapshot(&self) -> Option<Event> {
        todo!()
    }
    /// Process id of the running agent. The service refuses `ai.decide` from its descendants.
    pub fn pid(&self) -> Option<u32> {
        todo!()
    }
}
