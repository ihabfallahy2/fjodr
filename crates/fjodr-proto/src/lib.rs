//! Protocol between the bar (QML) and the service: one JSON object per line over a Unix socket.
//! `docs/ARCHITECTURE.md` explains it; these types are the source of truth.

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
/// A longer line closes the connection.
pub const MAX_LINE: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

/// How hard a question is. Auto mode never lowers it inside one conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Light,
    Standard,
    Strong,
}

/// What the user picked for this conversation. `Fixed` is a model named in the configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    Auto,
    Light,
    Standard,
    Strong,
    Fixed,
}

/// Answer to a pending project question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectAnswer {
    /// Start a T3 Code thread with the message.
    T3,
    /// Send the message here, at the strong tier.
    Here,
    /// Dismiss the panel; the text stays in the bar.
    Back,
}

/// From the bar to the service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum Request {
    /// First message. Answered with `hello`, and `ai.snapshot` when a conversation is open.
    #[serde(rename = "hello")]
    Hello { v: u32 },
    /// Empty `q` lists recent items. The newest `id` wins; older answers are ignored by the bar.
    #[serde(rename = "query")]
    Query {
        id: u64,
        q: String,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    /// Runs an action on an item of a recent `results`, named by its opaque id.
    #[serde(rename = "act")]
    Act {
        id: u64,
        item: String,
        action: Action,
    },
    #[serde(rename = "ide.query")]
    IdeQuery { id: u64, command: String },
    #[serde(rename = "ide.start")]
    IdeStart {
        id: u64,
        command: String,
        text: String,
    },
    #[serde(rename = "ide.open")]
    IdeOpen { id: u64, query: u64, item: usize },
    #[serde(rename = "status")]
    Status,
    /// Starts the agent ahead of the first question. `None` keeps the current or default one.
    /// Changing agent starts a new conversation.
    #[serde(rename = "ai.open")]
    AiOpen { agent: Option<Agent> },
    /// `context` holds item ids of files the question is about.
    #[serde(rename = "ai.send")]
    AiSend {
        text: String,
        #[serde(default)]
        context: Vec<String>,
    },
    /// Answers one `ai.confirm`. Each request accepts a single answer.
    #[serde(rename = "ai.decide")]
    AiDecide { request: String, allow: bool },
    /// Interrupts the current turn; pending confirmations are denied.
    #[serde(rename = "ai.stop")]
    AiStop,
    /// Forgets the conversation.
    #[serde(rename = "ai.new")]
    AiNew,
    /// Model choice for this conversation. Ignored when the configuration names a fixed model.
    #[serde(rename = "ai.choose")]
    AiChoose { choice: Choice },
    /// Answers a pending project question. Only the bar may send this.
    #[serde(rename = "ai.project")]
    AiProject {
        request: String,
        answer: ProjectAnswer,
    },
}

fn default_limit() -> usize {
    12
}

/// From the service to the bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ev")]
pub enum Event {
    #[serde(rename = "hello")]
    Hello {
        v: u32,
        version: String,
        agents: Vec<Agent>,
        agent: Option<Agent>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        integrations: Vec<Integration>,
    },
    #[serde(rename = "ide.results")]
    IdeResults {
        id: u64,
        sessions: Vec<IdeSession>,
        state: IdeState,
    },
    #[serde(rename = "results")]
    Results {
        id: u64,
        items: Vec<Item>,
        /// Time spent searching inside the service, in microseconds.
        micros: u64,
        /// A drive is still being indexed, so results may be incomplete.
        indexing: bool,
    },
    #[serde(rename = "acted")]
    Acted {
        id: u64,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    #[serde(rename = "status")]
    Status { drives: Vec<Drive>, memory: u64 },
    #[serde(rename = "error")]
    Error { message: String },

    #[serde(rename = "ai.state")]
    AiState {
        state: AiState,
        agent: Option<Agent>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tier: Option<Tier>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        choice: Option<Choice>,
    },
    /// The whole conversation, for a bar that connects late.
    #[serde(rename = "ai.snapshot")]
    AiSnapshot {
        agent: Agent,
        state: AiState,
        entries: Vec<Entry>,
        pending: Vec<Confirm>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tier: Option<Tier>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        choice: Option<Choice>,
        /// A project question that is waiting for the user.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<ProjectAsk>,
    },
    /// Text to append to the current answer. Markdown.
    #[serde(rename = "ai.text")]
    AiText { delta: String },
    /// A tool the agent uses. The same id is sent again when its status changes.
    #[serde(rename = "ai.step")]
    AiStep(Step),
    /// Something the agent may not do without the user. The turn waits.
    #[serde(rename = "ai.confirm")]
    AiConfirm(Confirm),
    /// A confirmation was answered, here or elsewhere, or expired (`allow: false`).
    #[serde(rename = "ai.resolved")]
    AiResolved { request: String, allow: bool },
    #[serde(rename = "ai.done")]
    AiDone { stopped: bool },
    /// A notice the bar translates from `code` and `values`.
    #[serde(rename = "ai.notice")]
    AiNotice {
        code: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        values: Vec<String>,
    },
    /// A project question is waiting. The message was not sent.
    #[serde(rename = "ai.project")]
    AiProject(ProjectAsk),
}

/// Command advertised by a built-in IDE integration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Integration {
    pub command: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IdeSession {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub state: IdeSessionState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdeSessionState {
    NeedsInput,
    Active,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdeState {
    Ready,
    Closed,
    NeedsProject,
    Unavailable,
}

/// The answer names the same `request`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectAsk {
    pub request: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Opaque; valid while it is in one of the last results the service sent.
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// Folder with `~` for home, or an app's description.
    pub subtitle: String,
    /// Icon name or absolute path; apps only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Matched ranges of `title`: `[start, length]` in UTF-16 units, as QML counts them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<[u32; 2]>,
    /// The first one is what Enter does.
    pub actions: Vec<Action>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<i64>,
    /// Name of the external drive that holds it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drive: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    File,
    Folder,
    App,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    Open,
    /// Show in the file manager.
    Reveal,
    CopyPath,
    /// Copy the file itself, to paste in a file manager or a chat.
    CopyFile,
    /// Open a terminal in its folder.
    Terminal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drive {
    pub root: String,
    pub label: String,
    pub external: bool,
    pub state: DriveState,
    pub files: u64,
    /// Unix seconds of the last complete scan.
    pub scanned: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DriveState {
    Ready,
    Scanning,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiState {
    /// No agent process.
    Idle,
    Starting,
    /// Waiting for the user's next message.
    Ready,
    Working,
    /// Waiting for a confirmation.
    Waiting,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Entry {
    User {
        text: String,
    },
    Assistant {
        text: String,
    },
    Step(Step),
    Notice {
        code: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        values: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub id: String,
    pub kind: StepKind,
    /// Plain text: the command, path or search words. Not translated.
    pub detail: String,
    pub status: StepStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepKind {
    Read,
    Search,
    Web,
    Command,
    Edit,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    Running,
    Done,
    Failed,
    Denied,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Confirm {
    pub request: String,
    pub kind: StepKind,
    /// Exactly what will run or change: the whole command, or the path and the diff. Never
    /// shortened or summarised by the agent. Untrusted: show as plain text.
    pub detail: String,
    /// The agent's own reason, if it gave one. Untrusted: show as plain text, labelled as such.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Administrator rights, deletion, or something that cannot be undone.
    pub danger: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_names() {
        let r: Request = serde_json::from_str(r#"{"op":"query","id":3,"q":"añil"}"#).unwrap();
        assert_eq!(
            r,
            Request::Query {
                id: 3,
                q: "añil".into(),
                limit: 12
            }
        );
        let r: Request =
            serde_json::from_str(r#"{"op":"act","id":1,"item":"4.2","action":"copy-path"}"#)
                .unwrap();
        assert!(matches!(
            r,
            Request::Act {
                action: Action::CopyPath,
                ..
            }
        ));
        let step = Step {
            id: "1".into(),
            kind: StepKind::Command,
            detail: "ls".into(),
            status: StepStatus::Running,
        };
        assert_eq!(
            serde_json::to_string(&Event::AiStep(step)).unwrap(),
            r#"{"ev":"ai.step","id":"1","kind":"command","detail":"ls","status":"running"}"#
        );
        let old: Event = serde_json::from_str(
            r#"{"ev":"ai.snapshot","agent":"claude","state":"ready","entries":[],"pending":[]}"#,
        )
        .unwrap();
        assert!(matches!(
            old,
            Event::AiSnapshot {
                model: None,
                project: None,
                ..
            }
        ));
        let r: Request = serde_json::from_str(r#"{"op":"ai.choose","choice":"auto"}"#).unwrap();
        assert_eq!(
            r,
            Request::AiChoose {
                choice: Choice::Auto
            }
        );
        let r: Request =
            serde_json::from_str(r#"{"op":"ai.project","request":"a","answer":"here"}"#).unwrap();
        assert_eq!(
            r,
            Request::AiProject {
                request: "a".into(),
                answer: ProjectAnswer::Here
            }
        );
        assert_eq!(
            serde_json::to_string(&Entry::Notice {
                code: "quota.switch".into(),
                values: vec!["Claude".into(), "Codex".into()],
            })
            .unwrap(),
            r#"{"type":"notice","code":"quota.switch","values":["Claude","Codex"]}"#
        );
    }
}
