use crate::policy::{self, Op};
use crate::visible::visible;
use fjodr_proto::StepKind;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub fn args(model: Option<&str>, resume: Option<&str>, home: &Path, instructions: &str) -> Vec<String> {
    let mut args = vec![
        "-p".into(),
        "--verbose".into(),
        "--input-format".into(),
        "stream-json".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--include-partial-messages".into(),
        "--permission-prompt-tool".into(),
        "stdio".into(),
        "--setting-sources".into(),
        "".into(),
        "--strict-mcp-config".into(),
        "--permission-mode".into(),
        "default".into(),
        "--settings".into(),
        settings_json(home),
        "--append-system-prompt".into(),
        instructions.into(),
    ];
    if let Some(model) = model {
        args.push("--model".into());
        args.push(model.into());
    }
    if let Some(id) = resume {
        args.push("--resume".into());
        args.push(id.into());
    }
    args
}

fn settings_json(home: &Path) -> String {
    let deny = secret_deny_rules(home);
    json!({
        "permissions": {
            "ask": [
                "Bash", "Read", "Glob", "Grep", "Edit", "Write", "NotebookEdit",
                "WebFetch", "WebSearch", "Task", "Skill", "Agent"
            ],
            "deny": deny
        }
    })
    .to_string()
}

fn secret_deny_rules(home: &Path) -> Vec<String> {
    let h = home.display();
    vec![
        format!("Read({h}/.ssh/**)"),
        format!("Read({h}/.gnupg/**)"),
        format!("Read({h}/.aws/**)"),
        format!("Read({h}/.local/share/keyrings/**)"),
        format!("Read({h}/.password-store/**)"),
        format!("Read({h}/.claude/**)"),
        format!("Read({h}/.codex/**)"),
        format!("Read({h}/.claude.json)"),
        "Read(**/.env)".into(),
        "Read(**/.env.*)".into(),
        "Read(/etc/shadow)".into(),
        "Read(/etc/gshadow)".into(),
        "Read(/etc/ssl/private/**)".into(),
    ]
}

pub fn user_message(text: &str) -> String {
    json!({
        "type": "user",
        "message": {"role": "user", "content": text},
        "parent_tool_use_id": null
    })
    .to_string()
}

pub fn control_response(request_id: &str, allow: bool) -> String {
    let response = if allow {
        json!({"behavior": "allow"})
    } else {
        json!({"behavior": "deny", "message": "denied"})
    };
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": response
        }
    })
    .to_string()
}

pub fn interrupt(request_id: &str) -> String {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": {"subtype": "interrupt"}
    })
    .to_string()
}

pub struct ToolAsk {
    pub request_id: String,
    pub kind: StepKind,
    pub detail: String,
    pub op: Op,
}

pub fn parse_ask(msg: &Value, cwd: &Path) -> Option<ToolAsk> {
    if msg.get("type")?.as_str()? != "control_request" {
        return None;
    }
    let request_id = msg.get("request_id")?.as_str()?.to_string();
    let req = msg.get("request")?;
    if req.get("subtype")?.as_str()? != "can_use_tool" {
        return None;
    }
    let tool = req.get("tool_name")?.as_str()?.to_string();
    let input = req.get("input").cloned().unwrap_or(Value::Null);
    let (kind, detail, op) = classify(&tool, &input, cwd);
    Some(ToolAsk {
        request_id,
        kind,
        detail: visible(&detail),
        op,
    })
}

fn classify(tool: &str, input: &Value, cwd: &Path) -> (StepKind, String, Op) {
    match tool {
        "WebSearch" => {
            let q = input.get("query").and_then(Value::as_str).unwrap_or("");
            (StepKind::Web, q.to_string(), Op::WebSearch)
        }
        "WebFetch" => {
            let url = input.get("url").and_then(Value::as_str).unwrap_or("");
            (StepKind::Web, url.to_string(), Op::Fetch)
        }
        "Read" => {
            let path = path_field(input, cwd);
            (
                StepKind::Read,
                path.display().to_string(),
                Op::Read(path),
            )
        }
        "Glob" | "Grep" => {
            let path = input
                .get("path")
                .and_then(Value::as_str)
                .map(PathBuf::from)
                .unwrap_or_else(|| cwd.to_path_buf());
            let detail = format!(
                "{} {}",
                path.display(),
                input
                    .get("pattern")
                    .or_else(|| input.get("glob"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
            );
            (StepKind::Search, detail, Op::Search { path })
        }
        "Bash" => {
            let command = input
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            (StepKind::Command, command.clone(), Op::Command(command))
        }
        "Write" | "Edit" | "NotebookEdit" => {
            let path = path_field(input, cwd);
            let body = input
                .get("content")
                .or_else(|| input.get("new_string"))
                .or_else(|| input.get("new_source"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let old = input
                .get("old_string")
                .and_then(Value::as_str)
                .unwrap_or("");
            let detail = if old.is_empty() {
                format!("{}\n{}", path.display(), body)
            } else {
                format!("{}\n-{}\n+{}", path.display(), old, body)
            };
            (StepKind::Edit, detail, Op::Write { path })
        }
        _ => (
            StepKind::Other,
            format!("{tool} {input}"),
            Op::Other,
        ),
    }
}

fn path_field(input: &Value, cwd: &Path) -> PathBuf {
    let raw = input
        .get("file_path")
        .or_else(|| input.get("path"))
        .and_then(Value::as_str)
        .unwrap_or("");
    policy::resolve(Path::new(raw), cwd)
}

pub fn text_delta(msg: &Value) -> Option<String> {
    if msg.get("type")?.as_str()? != "stream_event" {
        return None;
    }
    let event = msg.get("event")?;
    if event.get("type")?.as_str()? != "content_block_delta" {
        return None;
    }
    let delta = event.get("delta")?;
    if delta.get("type")?.as_str()? != "text_delta" {
        return None;
    }
    delta.get("text")?.as_str().map(str::to_string)
}

pub fn session_id(msg: &Value) -> Option<String> {
    if msg.get("type")?.as_str()? == "system" && msg.get("subtype")?.as_str()? == "init" {
        return msg.get("session_id")?.as_str().map(str::to_string);
    }
    None
}

pub fn result_done(msg: &Value) -> Option<Result<(), String>> {
    if msg.get("type")?.as_str()? != "result" {
        return None;
    }
    if msg.get("is_error").and_then(Value::as_bool) == Some(true)
        || msg.get("subtype").and_then(Value::as_str) != Some("success")
    {
        let text = msg
            .get("result")
            .and_then(Value::as_str)
            .unwrap_or("the agent failed");
        return Some(Err(classify_error(text)));
    }
    Some(Ok(()))
}

pub fn classify_error(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    if lower.contains("not logged")
        || lower.contains("sign in")
        || lower.contains("login")
        || lower.contains("unauthorized")
        || lower.contains("authentication")
    {
        "Claude is signed out".into()
    } else if lower.contains("rate") || lower.contains("limit") || lower.contains("quota") {
        "Claude is over its limit".into()
    } else {
        text.to_string()
    }
}
