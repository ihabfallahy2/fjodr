use crate::policy::{self, Op};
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

pub fn thread_start(
    id: u64,
    cwd: &Path,
    model: Option<&str>,
    instructions: &str,
) -> String {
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
    pub by_item: HashMap<String, String>,
}

impl FileChanges {
    pub fn remember(&mut self, msg: &Value) {
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        if method == "item/started" || method == "item/fileChange/patchUpdated" {
            let item = msg
                .pointer("/params/item")
                .or_else(|| msg.get("params"))
                .cloned()
                .unwrap_or(Value::Null);
            let id = item
                .get("id")
                .or_else(|| msg.pointer("/params/itemId"))
                .and_then(Value::as_str);
            let changes = item
                .get("changes")
                .or_else(|| msg.pointer("/params/changes"));
            if let (Some(id), Some(changes)) = (id, changes) {
                self.by_item.insert(id.to_string(), format_changes(changes));
            }
        }
        if method == "turn/diff/updated"
            && let Some(diff) = msg.pointer("/params/diff").and_then(Value::as_str)
        {
            self.by_item.insert("_turn".into(), diff.to_string());
        }
    }
}

fn format_changes(changes: &Value) -> String {
    let mut out = String::new();
    if let Some(arr) = changes.as_array() {
        for c in arr {
            let path = c.get("path").and_then(Value::as_str).unwrap_or("");
            let diff = c.get("diff").and_then(Value::as_str).unwrap_or("");
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(path);
            out.push('\n');
            out.push_str(diff);
        }
    }
    out
}

pub struct ToolAsk {
    pub rpc_id: Value,
    pub method: String,
    pub kind: StepKind,
    pub detail: String,
    pub op: Op,
}

pub fn parse_ask(msg: &Value, cwd: &Path, files: &FileChanges) -> Option<ToolAsk> {
    let method = msg.get("method")?.as_str()?.to_string();
    let id = msg.get("id")?.clone();
    let params = msg.get("params")?;
    match method.as_str() {
        "item/commandExecution/requestApproval" | "execCommandApproval" => {
            let command = if let Some(s) = params.get("command").and_then(Value::as_str) {
                s.to_string()
            } else if let Some(arr) = params.get("command").and_then(Value::as_array) {
                arr.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                String::new()
            };
            let op = command_op(&command, params, cwd);
            let kind = match &op {
                Op::Read(_) => StepKind::Read,
                Op::List(_) | Op::Search { .. } => StepKind::Search,
                _ => StepKind::Command,
            };
            Some(ToolAsk {
                rpc_id: id,
                method,
                kind,
                detail: visible(&command),
                op,
            })
        }
        "item/fileChange/requestApproval" | "applyPatchApproval" => {
            let item_id = params
                .get("itemId")
                .or_else(|| params.get("callId"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let detail = files
                .by_item
                .get(item_id)
                .cloned()
                .or_else(|| files.by_item.get("_turn").cloned())
                .unwrap_or_else(|| "file change".into());
            let path = detail
                .lines()
                .next()
                .map(PathBuf::from)
                .unwrap_or_else(|| cwd.to_path_buf());
            Some(ToolAsk {
                rpc_id: id,
                method,
                kind: StepKind::Edit,
                detail: visible(&detail),
                op: Op::Write { path },
            })
        }
        "item/permissions/requestApproval" => Some(ToolAsk {
            rpc_id: id,
            method,
            kind: StepKind::Other,
            detail: visible(&params.to_string()),
            op: Op::Other,
        }),
        _ => None,
    }
}

fn command_op(command: &str, params: &Value, cwd: &Path) -> Op {
    if let Some(actions) = params.get("commandActions").and_then(Value::as_array)
        && actions.len() == 1
    {
        let a = &actions[0];
        match a.get("type").and_then(Value::as_str) {
            Some("read") => {
                let path = a
                    .get("path")
                    .and_then(Value::as_str)
                    .map(|p| policy::resolve(Path::new(p), cwd))
                    .unwrap_or_else(|| cwd.to_path_buf());
                return Op::Read(path);
            }
            Some("listFiles") => {
                let path = a
                    .get("path")
                    .and_then(Value::as_str)
                    .map(|p| policy::resolve(Path::new(p), cwd))
                    .unwrap_or_else(|| cwd.to_path_buf());
                return Op::List(path);
            }
            Some("search") => {
                let path = a
                    .get("path")
                    .and_then(Value::as_str)
                    .map(|p| policy::resolve(Path::new(p), cwd))
                    .unwrap_or_else(|| cwd.to_path_buf());
                return Op::Search { path };
            }
            _ => {}
        }
    }
    Op::Command(command.to_string())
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
