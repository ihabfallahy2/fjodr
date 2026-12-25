mod snapshot;

use super::{Ide, MAX_SESSIONS, Session};
use crate::{agent, config::Config};
use fjodr_ai::t3;
use fjodr_proto::{IdeSession, IdeSessionState, IdeState};
use std::{collections::HashMap, path::Path};

pub struct T3;

impl Ide for T3 {
    fn command(&self) -> &'static str {
        "t3"
    }

    fn name(&self) -> &'static str {
        "T3 Code"
    }

    fn available(&self, home: &Path) -> bool {
        agent::executable(home, "t3").is_some()
    }

    fn sessions(&self, home: &Path, _config: &Config) -> Result<Vec<Session>, IdeState> {
        let cli = agent::executable(home, "t3").ok_or(IdeState::Unavailable)?;
        let (environment, snapshot) = snapshot::read(&cli, home)?;
        Ok(useful_sessions(&environment, snapshot))
    }

    fn start(&self, home: &Path, config: &Config, text: &str) -> Result<(), String> {
        let folder = config
            .project_folder
            .as_deref()
            .ok_or("Set project_folder in Fjodr's configuration")?;
        let cli = agent::executable(home, "t3").ok_or("T3 Code's t3 CLI is unavailable")?;
        t3::start(&cli, folder, text)
    }

    fn open(&self, target: &str) -> Result<(), String> {
        t3::open(target)
    }
}

fn useful_sessions(environment: &str, snapshot: snapshot::Snapshot) -> Vec<Session> {
    let projects: HashMap<_, _> = snapshot
        .projects
        .into_iter()
        .map(|p| (p.id, p.title))
        .collect();
    let mut eligible: Vec<_> = snapshot
        .threads
        .into_iter()
        .filter_map(|thread| {
            if thread.archived_at.is_some()
                || thread.deleted_at.is_some()
                || thread.lineage.relationship_to_parent.as_deref() == Some("subagent")
            {
                return None;
            }
            let status = thread
                .activity_run_status
                .as_deref()
                .unwrap_or(&thread.status);
            let state = if thread.pending_runtime_request.is_some() {
                IdeSessionState::NeedsInput
            } else if matches!(status, "preparing" | "queued" | "starting" | "running") {
                IdeSessionState::Active
            } else {
                return None;
            };
            let target = t3::thread_link(environment, &thread.id)?;
            Some((thread, state, target))
        })
        .collect();
    eligible.sort_by(|(a, a_state, _), (b, b_state, _)| {
        (*a_state != IdeSessionState::NeedsInput)
            .cmp(&(*b_state != IdeSessionState::NeedsInput))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    eligible
        .into_iter()
        .take(MAX_SESSIONS)
        .map(|(thread, state, target)| Session {
            summary: IdeSession {
                title: thread.title.chars().take(200).collect(),
                project: projects
                    .get(&thread.project_id)
                    .map(|title| title.chars().take(80).collect()),
                state,
            },
            target,
        })
        .collect()
}
