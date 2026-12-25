use crate::policy::Op;
use crate::visible::{describe, visible};
use fjodr_proto::StepKind;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

// Unlike exec, app-server has no --ignore-user-config or --ignore-rules.
// An empty mcp_servers override merges with configured servers. Mask settings
// in a private mount namespace while leaving CLI login handling unchanged.
pub fn command(bin: &Path, home: &Path, cwd: &Path) -> std::io::Result<Command> {
    let root = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    isolated(bin, &root, cwd)
}

fn isolated(bin: &Path, root: &Path, cwd: &Path) -> std::io::Result<Command> {
    let mut cmd = Command::new("/usr/bin/bwrap");
    cmd.args([
        "--die-with-parent",
        "--bind",
        "/",
        "/",
        "--dev-bind",
        "/dev",
        "/dev",
    ])
    .env("CODEX_HOME", root);
    // The user's settings and general instructions are for their projects, not for a small bar.
    // These are often links, and bwrap only mounts over the real file.
    for name in ["config.toml", "AGENTS.md", "AGENTS.override.md"] {
        let Ok(path) = root.join(name).canonicalize() else {
            continue;
        };
        let empty = std::fs::File::open("/dev/null")?;
        cmd.arg("--ro-bind-data")
            .arg(empty.as_raw_fd().to_string())
            .arg(path);
        // Keep only these empty inputs open for bwrap across exec.
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(empty.as_raw_fd(), libc::F_SETFD, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let real_root = root.canonicalize().ok();
    let project = cwd.ancestors().map(|dir| dir.join(".codex"));
    for path in [root.join("rules"), root.join("skills")]
        .into_iter()
        .chain(project)
    {
        if let Ok(path) = path.canonicalize()
            && Some(&path) != real_root.as_ref()
        {
            cmd.arg("--tmpfs").arg(path);
        }
    }
    cmd.arg("--")
        .arg(bin)
        .args(["app-server", "--stdio", "-c", "web_search=disabled"]);
    for feature in [
        "hooks",
        "apps",
        "plugins",
        "multi_agent",
        "multi_agent_v2",
        "shell_snapshot",
        "skill_mcp_dependency_install",
        "remote_plugin",
    ] {
        cmd.args(["--disable", feature]);
    }
    Ok(cmd)
}

pub fn initialize(id: u64) -> String {
    json!({
        "id": id,
        "method": "initialize",
        "params": {
            "clientInfo": {"name": "fjodr", "title": "fjodr", "version": env!("CARGO_PKG_VERSION")},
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
        "config":{"web_search":"disabled"},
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
        "config":{"web_search":"disabled"},
        "approvalsReviewer": "user",
        "sandbox": "workspace-write",
        "developerInstructions": instructions
    });
    if let Some(model) = model {
        params["model"] = json!(model);
    }
    json!({"id": id, "method": "thread/resume", "params": params}).to_string()
}

pub fn turn_start(
    id: u64,
    thread_id: &str,
    text: &str,
    model: Option<&str>,
    effort: Option<&str>,
) -> String {
    let mut params = json!({
        "threadId": thread_id,
        "input": [{"type": "text", "text": text, "text_elements": []}]
    });
    if let Some(model) = model {
        params["model"] = json!(model);
    }
    if let Some(effort) = effort {
        params["effort"] = json!(effort);
    }
    json!({"id": id, "method": "turn/start", "params": params}).to_string()
}

pub fn model_list(id: u64) -> String {
    json!({"id": id, "method": "model/list", "params": {}}).to_string()
}

pub fn default_model(msg: &Value) -> Option<String> {
    msg.pointer("/result/data")?
        .as_array()?
        .iter()
        .find(|m| m["isDefault"] == true)?["model"]
        .as_str()
        .map(str::to_owned)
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

    fn current(&self, id: &str) -> Option<&Value> {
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
            let mut shown = json!({"command": command, "cwd": params["cwd"]});
            if let Some(reason) = params["reason"].as_str() {
                shown["reason"] = json!(reason);
            }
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
                describe(&shown),
                if valid { Op::Command } else { Op::Invalid },
            )
        }
        "item/fileChange/requestApproval" if params["grantRoot"].is_null() => {
            let changes = item
                .and_then(|id| files.current(id))
                .unwrap_or(&Value::Null);
            (
                StepKind::Edit,
                describe(&json!({"cwd": cwd, "changes": changes})),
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

pub fn error_info(msg: &Value) -> Option<String> {
    msg.pointer("/params/turn/error/codexErrorInfo")
        .or_else(|| msg.pointer("/error/codexErrorInfo"))
        .or_else(|| msg.pointer("/params/error/codexErrorInfo"))
        .and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| v.get("type").and_then(Value::as_str).map(str::to_string))
        })
}

pub fn is_usage_limit(info: &str) -> bool {
    matches!(info, "usageLimitExceeded" | "rateLimitExceeded")
}

pub fn is_missing_model(info: &str) -> bool {
    info == "modelNotFound"
}

pub fn reset_hint(msg: &Value) -> Option<String> {
    msg.pointer("/params/turn/error/resetsAt")
        .or_else(|| msg.pointer("/error/resetsAt"))
        .and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| v.as_i64().map(|n| n.to_string()))
                .or_else(|| v.as_u64().map(|n| n.to_string()))
        })
}

pub fn rpc_error(msg: &Value) -> Option<(u64, String, Option<String>)> {
    let id = msg.get("id")?.as_u64()?;
    let err = msg.get("error")?;
    let text = err
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Codex failed")
        .to_string();
    let info = err
        .get("codexErrorInfo")
        .and_then(Value::as_str)
        .map(str::to_string);
    Some((id, text, info))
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

#[test]
fn cli_ignores_user_and_project_tools() {
    use std::{
        fs,
        sync::atomic::{AtomicU32, Ordering},
    };
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let base = std::env::temp_dir().join(format!("fjodr-isolation-{}-{id}", std::process::id()));
    let root = base.join("settings");
    let cwd = base.join("work");
    fs::create_dir(&base).unwrap();
    fs::create_dir_all(root.join("rules")).unwrap();
    fs::create_dir_all(cwd.join(".codex")).unwrap();
    for path in [
        root.join("config.toml"),
        root.join("rules/decoy.rules"),
        cwd.join(".codex/config.toml"),
        cwd.join("sample"),
    ] {
        fs::write(path, "decoy").unwrap();
    }
    fs::write(base.join("shared.md"), "decoy").unwrap();
    std::os::unix::fs::symlink(base.join("shared.md"), root.join("AGENTS.md")).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fakes/codex-isolated");
    let mut cmd = isolated(&bin, &root, &cwd).unwrap();
    let args: Vec<_> = cmd.get_args().collect();
    for feature in ["apps", "plugins", "hooks", "multi_agent"] {
        assert!(args.windows(2).any(|p| p == ["--disable", feature]));
    }
    assert!(args.iter().any(|a| *a == "web_search=disabled"));
    let out = cmd.current_dir(&cwd).output().unwrap();
    assert_eq!(
        fs::read_to_string(root.join("config.toml")).unwrap(),
        "decoy"
    );
    fs::remove_dir_all(&base).unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout, b"decoy");
}
