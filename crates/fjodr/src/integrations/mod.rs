mod t3;

use crate::config::Config;
use fjodr_proto::{IdeSession, IdeState, Integration};
use std::path::Path;

pub const MAX_SESSIONS: usize = 5;

pub struct Session {
    pub summary: IdeSession,
    /// Kept by the service. The bar only sees a row number tied to the latest query.
    pub target: String,
}

pub trait Ide: Sync {
    fn command(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn available(&self, home: &Path) -> bool;
    fn sessions(&self, home: &Path, config: &Config) -> Result<Vec<Session>, IdeState>;
    fn start(&self, home: &Path, config: &Config, text: &str) -> Result<(), String>;
    fn open(&self, target: &str) -> Result<(), String>;
}

const ADAPTERS: &[&dyn Ide] = &[&t3::T3];

pub fn list(home: &Path) -> Vec<Integration> {
    ADAPTERS
        .iter()
        .filter(|ide| ide.available(home))
        .map(|ide| Integration {
            command: ide.command().into(),
            name: ide.name().into(),
        })
        .collect()
}

pub fn find(command: &str) -> Option<&'static dyn Ide> {
    ADAPTERS
        .iter()
        .copied()
        .find(|ide| ide.command() == command)
}
