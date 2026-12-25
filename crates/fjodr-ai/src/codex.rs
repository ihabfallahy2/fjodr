use crate::policy::Op;
use crate::visible::visible;
use fjodr_proto::StepKind;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub fn args() -> Vec<String> {
    vec![
        "app-server".into(),
        "--stdio".into(),
        "--disable".into(),
        "hooks".into(),
        "--disable".into(),
        "apps".into(),
    ]
}

pub fn initialize(id: u64) -> String {
    json!({
        "id": id,
        "method": "initialize",
        "params": {
            "clientInfo": {"name": "fjodr", "title": "fjodr", "version": "0.1.0"},
            "capabilities": {
                "experimentalApi": true,
                "requestAttestation": false,
                "requiredHumanApproval": true
            }
        }
    })
    .to_string()
}

pub fn initialized() -> String {
    json!({"method": "initialized"}).to_string()
}

pub fn thread_start(id: u64, cwd: &Path, model: Option<&str>, instructions: &str) -> String {
    let mut params = json!({
        "cwd": cwd,
        "approvalPolicy": "untrusted",
        "approvalsReviewer": "user",
        // workspace-write is required so a confirmed write can succeed; untrusted still asks.
        "sandbox": "workspace-write",
        "developerInstructions": instructions,
        "ephemeral": false
    });
    if let Some(model) = model {
        params["model"] = json!(model);
    }
    json!({"id": id, "method": "thread/start", "params": params}).to_string()
}

pub fn thread_resume(
    id: u64,
    thread_id: &str,
    cwd: &Path,
    model: Option<&str>,
    instructions: &str,
) -> String {
    let mut params = json!({
        "threadId": thread_id,
        "cwd": cwd,
        "approvalPolicy": "untrusted",
        "approvalsReviewer": "user",
        "sandbox": "workspace-write",
        "developerInstructions": instructions
    });
    if let Some(model) = model {
        params["model"] = json!(model);
    }
    json!({"id": id, "method": "thread/resume", "params": params}).to_string()
}

pub fn turn_start(id: u64, thread_id: &str, text: &str) -> String {
    json!({
        "id": id,
        "method": "turn/start",
        "params": {
            "threadId": thread_id,
            "input": [{"type": "text", "text": text, "text_elements": []}]
        }
    })
    .to_string()
}

pub fn turn_interrupt(id: u64, thread_id: &str, turn_id: &str) -> String {
    json!({
        "id": id,
        "method": "turn/interrupt",
        "params": {"threadId": thread_id, "turnId": turn_id}
    })
    .to_string()
}

pub fn approval_reply(id: &Value, method: &str, allow: bool) -> String {
    let result = match method {
        "item/commandExecution/requestApproval" => {
            json!({"decision": if allow { "accept" } else { "decline" }})
        }
        "item/fileChange/requestApproval" => {
            json!({"decision": if allow { "accept" } else { "decline" }})
        }
        "item/permissions/requestApproval" => {
            json!({"permissions": {}, "scope": "turn"})
        }
        "execCommandApproval" | "applyPatchApproval" => {
            json!({"decision": if allow { "approved" } else { "denied" }})
        }
        _ => json!({"decision": if allow { "accept" } else { "decline" }}),
    };
    json!({"id": id, "result": result}).to_string()
}

#[derive(Default)]
pub struct FileChanges {
    by_item: HashMap<String, Value>,
}

impl FileChanges {
    pub fn remember(&mut self, msg: &Value) {
        let params = &msg["params"];
        match msg["method"].as_str() {
            Some("item/started" | "item/completed") => {
                let item = &params["item"];
                if let Some(id) = item["id"].as_str() {
                    self.by_item.remove(id);
                    if msg["method"] == "item/started" && item["type"] == "fileChange" {
                        self.by_item.insert(id.into(), item["changes"].clone());
                    }
                }
            }
            Some("item/fileChange/patchUpdated") => {
                if let Some(id) = params["itemId"].as_str() {
                    self.by_item.insert(id.into(), params["changes"].clone());
                } else {
                    self.by_item.clear();
                }
            }
            Some("turn/started" | "turn/completed") => self.by_item.clear(),
            _ => {}
        }
    }

    pub fn current(&self, id: &str) -> Option<&Value> {
        self.by_item.get(id)
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    path: PathBuf,
    kind: ChangeKind,
    diff: String,
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum ChangeKind {
    Add {},
    Delete {},
    Update {
        #[serde(alias = "movePath")]
        move_path: Option<PathBuf>,
    },
}

fn patch(changes: &Value) -> Option<Op> {
    let changes: Vec<Change> = serde_json::from_value(changes.clone()).ok()?;
    let mut paths = Vec::new();
    for change in changes {
        paths.push(change.path);
        if let ChangeKind::Update { move_path } = change.kind {
            if change.diff.is_empty() && move_path.is_none() {
                return None;
            }
            paths.extend(move_path);
        }
    }
    (!paths.is_empty() && paths.iter().all(|p| !p.as_os_str().is_empty()))
        .then_some(Op::Write(paths))
}

pub struct ToolAsk {
    pub kind: StepKind,
    pub detail: String,
    pub op: Op,
}

pub fn parse_ask(msg: &Value, cwd: &Path, files: &FileChanges) -> Option<ToolAsk> {
    let method = msg["method"].as_str()?;
    msg.get("id").filter(|v| v.is_number() || v.is_string())?;
    let params = &msg["params"];
    let item = params["itemId"].as_str().filter(|s| !s.is_empty());
    let (kind, detail, op) = match method {
        "item/commandExecution/requestApproval" | "execCommandApproval" => {
            let kind = match params
                .pointer("/commandActions/0/type")
                .and_then(Value::as_str)
            {
                Some("read") => StepKind::Read,
                Some("search" | "listFiles") => StepKind::Search,
                _ => StepKind::Command,
            };
            let command = &params["command"];
            let dir = &params["cwd"];
            let valid = (command.as_str().is_some_and(|s| !s.trim().is_empty())
                || command
                    .as_array()
                    .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string)))
                && dir.as_str().is_some_and(|d| Path::new(d).is_absolute())
                && params["networkApprovalContext"].is_null()
                && params["additionalPermissions"].is_null();
            (
                kind,
                format!("cwd: {dir}\ncommand: {command}"),
                if valid { Op::Command } else { Op::Invalid },
            )
        }
        "item/fileChange/requestApproval" if params["grantRoot"].is_null() => {
            let changes = item
                .and_then(|id| files.current(id))
                .unwrap_or(&Value::Null);
            (
                StepKind::Edit,
                format!("cwd: {}\n{changes}", cwd.display()),
                patch(changes).unwrap_or(Op::Invalid),
            )
        }
        _ => (StepKind::Other, String::new(), Op::Invalid),
    };
    Some(ToolAsk {
        kind,
        detail: visible(&detail),
        op,
    })
}

pub fn text_delta(msg: &Value) -> Option<String> {
    if msg.get("method")?.as_str()? != "item/agentMessage/delta" {
        return None;
    }
    msg.pointer("/params/delta")?.as_str().map(str::to_string)
}

pub fn thread_id_from_start(msg: &Value) -> Option<String> {
    msg.pointer("/result/thread/id")?
        .as_str()
        .map(str::to_string)
}

pub fn turn_id_from_start(msg: &Value) -> Option<String> {
    if let Some(id) = msg.pointer("/result/turn/id").and_then(Value::as_str) {
        return Some(id.to_string());
    }
    if msg.get("method").and_then(Value::as_str) == Some("turn/started") {
        return msg
            .pointer("/params/turn/id")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    None
}

pub fn turn_done(msg: &Value) -> Option<Result<(), String>> {
    if msg.get("method")?.as_str()? != "turn/completed" {
        return None;
    }
    let status = msg
        .pointer("/params/turn/status")
        .and_then(Value::as_str)
        .unwrap_or("");
    if status == "failed" {
        let err = msg
            .pointer("/params/turn/error/message")
            .and_then(Value::as_str)
            .unwrap_or("Codex failed");
        return Some(Err(classify_error(err)));
    }
    Some(Ok(()))
}

pub fn classify_error(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    if lower.contains("login") || lower.contains("sign") || lower.contains("auth") {
        "Codex is signed out".into()
    } else if lower.contains("rate") || lower.contains("limit") || lower.contains("quota") {
        "Codex is over its limit".into()
    } else {
        text.to_string()
    }
}

#[test]
fn command_actions_never_grant_permission() {
    for (action, command) in [
        ("read", "cat sample | tee x"),
        ("listFiles", "find sample -fprint x"),
        ("search", "rg A sample | tee x"),
    ] {
        let msg = json!({"id":1,"method":"item/commandExecution/requestApproval","params":{"itemId":"1","cwd":"/","command":command,"commandActions":[{"type":action,"path":"sample"}]}});
        let ask = parse_ask(&msg, Path::new("/"), &FileChanges::default()).unwrap();
        assert!(matches!(ask.op, Op::Command));
        assert!(ask.detail.contains(command));
    }
}

#[test]
fn complete_patch_required_and_all_targets_checked() {
    use crate::policy::{Ctx, Verdict, judge};
    let ctx = Ctx {
        home: "/".into(),
        workdir: "/".into(),
        attached: vec![],
    };
    let mut files = FileChanges::default();
    let msg = json!({"id":1,"method":"item/fileChange/requestApproval","params":{"itemId":"x"}});
    let parse = |files: &FileChanges| parse_ask(&msg, &ctx.workdir, files).unwrap();
    assert!(matches!(parse(&files).op, Op::Invalid));
    for malformed in [
        json!([]),
        json!([{"path":"file","kind":{"type":"delete"}}]),
        json!([{"path":"file","diff":"fake","kind":{"type":"unknown"}}]),
    ] {
        files.by_item.insert("x".into(), malformed);
        assert!(matches!(parse(&files).op, Op::Invalid));
    }
    for (second, dest, expected) in [
        ("b", "c", Verdict::Confirm),
        (".ENV", "c", Verdict::Deny),
        ("b", "fake.KEY", Verdict::Deny),
    ] {
        files.by_item.insert("x".into(),json!([{"path":"a","kind":{"type":"add"},"diff":"fake"},{"path":second,"kind":{"type":"update","move_path":dest},"diff":"new"}]));
        let ask = parse(&files);
        assert_eq!(judge(&ask.op, &ctx), expected);
        for text in ["add", "update", "fake", "new", "move_path", dest, second] {
            assert!(ask.detail.contains(text));
        }
    }
}
