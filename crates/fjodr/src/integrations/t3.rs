use super::{Ide, MAX_SESSIONS, Session};
use crate::{agent, config::Config};
use fjodr_ai::t3;
use fjodr_proto::{IdeSession, IdeSessionState, IdeState};
use std::path::Path;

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

    fn sessions(&self, home: &Path, config: &Config) -> Result<Vec<Session>, IdeState> {
        let folder = config
            .project_folder
            .as_deref()
            .ok_or(IdeState::NeedsProject)?;
        let cli = agent::executable(home, "t3").ok_or(IdeState::Unavailable)?;
        let sessions = t3::sessions(&cli, folder)
            .map_err(|_| IdeState::Unavailable)?
            .ok_or(IdeState::Closed)?;
        Ok(useful_sessions(sessions))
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

fn useful_sessions(sessions: Vec<t3::Session>) -> Vec<Session> {
    let mut rows: Vec<_> = sessions
        .into_iter()
        .filter_map(|session| {
            let state = if session.waiting_for_input {
                IdeSessionState::NeedsInput
            } else if matches!(
                session.status.as_deref(),
                Some("preparing" | "queued" | "starting" | "running")
            ) {
                IdeSessionState::Active
            } else {
                return None;
            };
            let target = session.link?;
            t3::desktop_link(&target)?;
            let title: String = session.title.chars().take(200).collect();
            Some(Session {
                summary: IdeSession { title, state },
                target,
            })
        })
        .collect();
    // Stable sort preserves the CLI's newest-first order inside each state.
    rows.sort_by_key(|row| row.summary.state != IdeSessionState::NeedsInput);
    rows.truncate(MAX_SESSIONS);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_prioritizes_input_and_stays_short() {
        let session = |title: &str, status: &str, waiting_for_input| t3::Session {
            title: title.into(),
            status: Some(status.into()),
            waiting_for_input,
            link: Some(format!("https://app.t3.codes/threads/env/{title}")),
        };
        let mut sessions = vec![
            session("finished", "completed", false),
            session("waiting-on-a-child", "waiting", false),
            session("most-recent", "running", false),
            session("approval", "waiting", true),
        ];
        for id in ["one", "two", "three", "four", "five"] {
            sessions.push(session(id, "queued", false));
        }
        let rows = useful_sessions(sessions);
        let titles: Vec<_> = rows.iter().map(|row| row.summary.title.as_str()).collect();
        assert_eq!(titles, ["approval", "most-recent", "one", "two", "three"]);
        assert_eq!(rows[0].summary.state, IdeSessionState::NeedsInput);
    }
}
