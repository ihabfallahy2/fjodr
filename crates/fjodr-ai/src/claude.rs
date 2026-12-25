use crate::policy::Op;
use crate::visible::{describe, visible};
use fjodr_proto::StepKind;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const TOOLS: &[&str] = &[
    "Read",
    "Edit",
    "Write",
    "Bash",
    "Grep",
    "Glob",
    "WebSearch",
    "WebFetch",
];

pub fn args(model: Option<&str>, resume: Option<&str>, instructions: &str) -> Vec<String> {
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
        "--safe-mode".into(),
        "--disable-slash-commands".into(),
        "--tools".into(),
        TOOLS.join(","),
        "--disallowedTools".into(),
        "ToolSearch,Skill,Agent,Task".into(),
        "--permission-mode".into(),
        "default".into(),
        "--settings".into(),
        json!({"permissions":{"ask":TOOLS}}).to_string(),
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

pub fn set_model(request_id: &str, model: &str) -> String {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": {"subtype": "set_model", "model": model}
    })
    .to_string()
}

pub fn init_model(msg: &Value) -> Option<String> {
    if msg.get("type")?.as_str()? == "system" && msg.get("subtype")?.as_str()? == "init" {
        return msg.get("model")?.as_str().map(str::to_string);
    }
    None
}

pub fn set_model_result(msg: &Value) -> Option<(String, Result<String, String>)> {
    if msg.get("type")?.as_str()? != "control_response" {
        return None;
    }
    let response = msg.get("response")?;
    let id = response.get("request_id")?.as_str()?.to_string();
    if response.get("subtype").and_then(Value::as_str) == Some("success") {
        let model = response
            .pointer("/response/model")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Some((id, Ok(model)))
    } else {
        let err = response
            .get("error")
            .and_then(Value::as_str)
            .or_else(|| response.pointer("/response/error").and_then(Value::as_str))
            .unwrap_or("model refused")
            .to_string();
        Some((id, Err(err)))
    }
}

/// `allowed_warning` is still allowed. Only `rejected` is a usage limit.
pub fn rate_limit_rejected(msg: &Value) -> Option<Option<String>> {
    if msg.get("type")?.as_str()? != "rate_limit_event" {
        return None;
    }
    let info = msg.get("rate_limit_info")?;
    if info.get("status")?.as_str()? != "rejected" {
        return None;
    }
    Some(reset_value(info.get("resetsAt")))
}

fn reset_value(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

pub fn looks_like_limit(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "usage limit",
        "rate limit",
        "limit reached",
        "hit your limit",
        "quota",
    ]
    .iter()
    .any(|s| lower.contains(s))
}

pub fn looks_like_missing_model(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    (lower.contains("model")
        && (lower.contains("not found")
            || lower.contains("unknown")
            || lower.contains("invalid")
            || lower.contains("does not exist")))
        || lower.contains("modelnotfound")
}

pub struct ToolAsk {
    pub kind: StepKind,
    pub detail: String,
    pub op: Op,
}

pub fn parse_ask(msg: &Value, cwd: &Path) -> Option<ToolAsk> {
    if msg.get("type")?.as_str()? != "control_request" {
        return None;
    }
    msg.get("request_id")?.as_str().filter(|s| !s.is_empty())?;
    let req = msg.get("request")?;
    if req.get("subtype")?.as_str()? != "can_use_tool" {
        return None;
    }
    let tool = req.get("tool_name")?.as_str()?.to_string();
    let input = req.get("input").cloned().unwrap_or(Value::Null);
    let (kind, detail, op) = classify(&tool, &input, cwd);
    Some(ToolAsk {
        kind,
        detail: visible(&detail),
        op,
    })
}

fn classify(tool: &str, input: &Value, cwd: &Path) -> (StepKind, String, Op) {
    let field = |k: &str| input.get(k).and_then(Value::as_str);
    let path = |k: &str| field(k).filter(|p| !p.is_empty()).map(PathBuf::from);
    let (kind, op) = match tool {
        "Bash" if field("command").is_some_and(|s| !s.trim().is_empty()) => {
            (StepKind::Command, Op::Command)
        }
        "Read"
            if input.as_object().is_some_and(|obj| {
                obj.keys()
                    .all(|k| matches!(k.as_str(), "file_path" | "limit" | "offset" | "pages"))
            }) =>
        {
            (
                StepKind::Read,
                path("file_path").map_or(Op::Invalid, Op::Read),
            )
        }
        "Glob" | "Grep" | "LS" if tool == "LS" || field("pattern").is_some() => {
            let root = if input.get("path").is_none() {
                Some(cwd.to_owned())
            } else {
                path("path")
            };
            (StepKind::Search, root.map_or(Op::Invalid, Op::Search))
        }
        "WebSearch" if field("query").is_some() => (StepKind::Web, Op::Other),
        "WebFetch" if field("url").is_some() && field("prompt").is_some() => {
            (StepKind::Web, Op::Other)
        }
        "Write" if field("content").is_some() => (
            StepKind::Edit,
            path("file_path").map_or(Op::Invalid, |p| Op::Write(vec![p])),
        ),
        "Edit"
            if field("old_string").is_some()
                && field("new_string").is_some()
                && input.get("replace_all").is_none_or(Value::is_boolean) =>
        {
            (
                StepKind::Edit,
                path("file_path").map_or(Op::Invalid, |p| Op::Write(vec![p])),
            )
        }
        "NotebookEdit" if field("new_source").is_some() => (
            StepKind::Edit,
            path("notebook_path").map_or(Op::Invalid, |p| Op::Write(vec![p])),
        ),
        _ => (StepKind::Other, Op::Invalid),
    };
    (kind, format!("{tool}\n{}", describe(input)), op)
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
        // The caller recognizes limits by the original words.
        return Some(Err(text.to_owned()));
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_structured_reads_can_be_automatic() {
        let cwd = Path::new("/");
        for command in [
            "find . -delete",
            "find . -fprint x",
            "rg --files ..",
            "rg -e A ../outside",
            "cat sample",
        ] {
            assert!(matches!(
                classify("Bash", &json!({"command":command}), cwd).2,
                Op::Command
            ));
        }
        for tool in ["Grep", "Glob", "LS"] {
            assert!(matches!(
                classify(tool, &json!({"pattern":"fake"}), cwd).2,
                Op::Search(_)
            ));
        }
        assert!(matches!(
            classify("Read", &json!({"file_path":"sample"}), cwd).2,
            Op::Read(_)
        ));
        for input in [json!({}), json!({"file_path":"a","path":"b"})] {
            assert!(matches!(classify("Read", &input, cwd).2, Op::Invalid));
        }
    }

    #[test]
    fn edit_details_are_complete() {
        let cwd = Path::new("/");
        let (_, detail, op) = classify(
            "NotebookEdit",
            &json!({"notebook_path":"fake.ipynb","new_source":"example","cell_id":"42"}),
            cwd,
        );
        assert!(matches!(op,Op::Write(paths) if paths==[PathBuf::from("fake.ipynb")]));
        assert!(detail.contains("cell_id") && detail.contains("example"));
        let (_, detail, _) = classify(
            "Edit",
            &json!({"file_path":"a","old_string":"fake","new_string":"example","replace_all":true}),
            cwd,
        );
        assert!(detail.contains("\nreplace_all: true"));
    }
}

#[test]
fn only_prompted_tools_are_available() {
    let args = args(None, None, "fake");
    let arg = |flag: &str| &args[args.iter().position(|a| a == flag).unwrap() + 1];
    let settings: Value = serde_json::from_str(arg("--settings")).unwrap();
    assert_eq!(
        settings["permissions"]["ask"],
        json!(arg("--tools").split(',').collect::<Vec<_>>())
    );
    assert_eq!(
        arg("--tools"),
        "Read,Edit,Write,Bash,Grep,Glob,WebSearch,WebFetch"
    );
    for flag in [
        "--strict-mcp-config",
        "--safe-mode",
        "--disable-slash-commands",
    ] {
        assert!(args.contains(&flag.to_owned()));
    }
    assert!(matches!(
        classify("ToolSearch", &json!({}), Path::new("/")).2,
        Op::Invalid
    ));
}
