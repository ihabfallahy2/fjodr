//! T3 Code's local CLI and desktop link, shared by the bar and the project prompt.

use serde::Deserialize;
use std::{
    ffi::OsStr,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const HOSTED_THREAD: &str = "https://app.t3.codes/threads/";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Started {
    thread_id: String,
    link: Option<String>,
}

#[derive(Deserialize)]
struct Shown {
    thread: ShownThread,
}

#[derive(Deserialize)]
struct ShownThread {
    link: Option<String>,
}

/// A thread of `t3 thread list`, newest first.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    created_by: Option<String>,
    provider_instance_id: Option<String>,
    model: Option<String>,
}

struct Model {
    provider: String,
    name: String,
}

enum CliError {
    Offline,
    /// The project has no default model. Rejected before a thread is made.
    NoModel,
    Failed(String),
}

impl CliError {
    fn message(self) -> String {
        match self {
            Self::Offline => "T3 Code is closed".into(),
            Self::NoModel => {
                "This project has no default model. Set one in T3 Code, or start its first thread there"
                    .into()
            }
            Self::Failed(message) => message,
        }
    }
}

/// Run a read-only CLI command and give its JSON.
fn query<T: serde::de::DeserializeOwned>(t3: &Path, args: &[&OsStr]) -> Option<T> {
    let out = Command::new("/usr/bin/timeout")
        .args(["--kill-after=2s", "10s"])
        .arg(t3)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())?;
    serde_json::from_slice(&out.stdout).ok()
}

fn shown_link(t3: &Path, thread: &str) -> Option<String> {
    if !valid_id(thread, true) {
        return None;
    }
    let args = ["thread", "show", "--json", thread].map(OsStr::new);
    query::<Shown>(t3, &args)?.thread.link
}

/// The model of the project's latest thread, preferring threads the user started.
fn last_model(t3: &Path, folder: &Path) -> Option<Model> {
    let args = ["thread", "list", "--json", "--project"].map(OsStr::new);
    let threads: Vec<Listed> = query(t3, &[&args[..], &[folder.as_os_str()]].concat())?;
    let (user, other): (Vec<_>, Vec<_>) = threads
        .into_iter()
        .partition(|thread| thread.created_by.as_deref() == Some("user"));
    user.into_iter().chain(other).find_map(|thread| {
        Some(Model {
            provider: thread.provider_instance_id?,
            name: thread.model?,
        })
    })
}

fn submit(
    t3: &Path,
    folder: &Path,
    text: &str,
    model: Option<&Model>,
) -> Result<Vec<u8>, CliError> {
    let mut command = Command::new("/usr/bin/timeout");
    command
        .args(["--kill-after=2s", "20s"])
        .arg(t3)
        .args(["thread", "start", "--json"]);
    if let Some(model) = model {
        command.args(["--provider", &model.provider, "--model", &model.name]);
    }
    let mut child = command
        .arg(folder)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| CliError::Failed(e.to_string()))?;
    // Drain both outputs while providing stdin, including when the CLI exits early.
    let mut stdin = child.stdin.take();
    let out = thread::scope(|scope| {
        scope.spawn(move || {
            if let Some(stdin) = stdin.as_mut() {
                let _ = stdin.write_all(text.as_bytes());
            }
        });
        child.wait_with_output()
    })
    .map_err(|e| CliError::Failed(e.to_string()))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let message = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    if message.contains("No running T3 Code server uses") {
        return Err(CliError::Offline);
    }
    if message.contains("the project has no default model") {
        return Err(CliError::NoModel);
    }
    Err(CliError::Failed(if message.is_empty() {
        format!("T3 Code CLI exited with {}", out.status)
    } else {
        message.chars().take(500).collect()
    }))
}

fn valid_id(id: &str, allow_colon: bool) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'-' | b'_')
                || (allow_colon && byte == b':')
        })
}

pub fn thread_link(environment: &str, thread: &str) -> Option<String> {
    (valid_id(environment, false) && valid_id(thread, true)).then(|| {
        format!(
            "{HOSTED_THREAD}{environment}/{}",
            thread.replace(':', "%3A")
        )
    })
}

/// Convert the local server's share link to the desktop protocol. No network request is made.
pub fn desktop_link(link: &str) -> Option<String> {
    let (environment, thread) = link.strip_prefix(HOSTED_THREAD)?.split_once('/')?;
    let thread = thread.replace("%3A", ":").replace("%3a", ":");
    (valid_id(environment, false) && valid_id(&thread, true)).then(|| {
        format!(
            "t3code://threads/{environment}/{}",
            thread.replace(':', "%3A")
        )
    })
}

fn open_uri(uri: &str) -> Result<(), String> {
    // gio hands off to the registered desktop app. The scope keeps it outside fjodr.service.
    let status = Command::new("/usr/bin/timeout")
        .args([
            "--kill-after=2s",
            "5s",
            "/usr/bin/systemd-run",
            "--user",
            "--scope",
            "--quiet",
            "--collect",
            "--",
            "/usr/bin/gio",
            "open",
            uri,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Could not launch the T3 Code desktop app".into())
    }
}

pub fn open(link: &str) -> Result<(), String> {
    let uri = desktop_link(link).ok_or("T3 Code did not provide a valid thread link")?;
    open_uri(&uri)
}

pub fn start(t3: &Path, folder: &Path, text: &str) -> Result<(), String> {
    start_with(t3, folder, text, open_uri)
}

fn start_with(
    t3: &Path,
    folder: &Path,
    text: &str,
    launch: impl Fn(&str) -> Result<(), String>,
) -> Result<(), String> {
    let submit = || submit(t3, folder, text, None);
    let out = match submit() {
        Err(CliError::Offline) => {
            launch("t3code://")?;
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                // Offline is reported before dispatch. Retry only when no thread could be made.
                thread::sleep(Duration::from_millis(300));
                match submit() {
                    Err(CliError::Offline) if Instant::now() < deadline => continue,
                    result => break result,
                }
            }
        }
        result => result,
    };
    let out = match out {
        Err(CliError::NoModel) => match last_model(t3, folder) {
            Some(model) => self::submit(t3, folder, text, Some(&model)),
            None => Err(CliError::NoModel),
        },
        result => result,
    }
    .map_err(CliError::message)?;
    let started: Started = serde_json::from_slice(&out).map_err(|_| {
        "T3 Code accepted the task but returned an unreadable thread reference".to_string()
    })?;
    // Some versions of the CLI leave the link out of `thread start`.
    let link = started.link.or_else(|| shown_link(t3, &started.thread_id));
    let uri = link
        .as_deref()
        .and_then(desktop_link)
        .filter(|uri| {
            uri.rsplit('/').next() == Some(started.thread_id.replace(':', "%3A").as_str())
        })
        .ok_or_else(|| {
            format!(
                "Thread {} was created without a valid desktop link",
                started.thread_id
            )
        })?;
    launch(&uri).map_err(|e| format!("Thread {} was created. {e}", started.thread_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, fs, os::unix::fs::PermissionsExt};

    #[test]
    fn only_thread_links_on_the_hosted_app_become_desktop_links() {
        assert_eq!(
            desktop_link("https://app.t3.codes/threads/local-id/thread_2").as_deref(),
            Some("t3code://threads/local-id/thread_2")
        );
        assert_eq!(
            desktop_link(&thread_link("local-id", "mcp:launch:123").unwrap()).as_deref(),
            Some("t3code://threads/local-id/mcp%3Alaunch%3A123")
        );
        for link in [
            "https://app.t3.codes.evil/threads/env/thread",
            "https://app.t3.codes/threads/env/thread?query=1",
            "https://app.t3.codes/threads/env/thread/other",
            "https://app.t3.codes/threads/../thread",
            "https://app.t3.codes/threads/env/a%2Fb",
            "https://app.t3.codes/threads/env/a%253Ab",
        ] {
            assert!(desktop_link(link).is_none());
        }
    }

    #[test]
    fn starts_the_app_if_offline_and_opens_the_created_thread() {
        let dir = std::env::temp_dir().join(format!("fjodr-t3-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let cli = dir.join("t3");
        fs::write(
            &cli,
            r#"#!/bin/sh
set -eu
[ "$#" -eq 5 ] && [ "$1 $2 $3 $5" = "thread start --json -" ]
if [ ! -f "$4/online" ]; then
    echo "No running T3 Code server uses test. Start T3 Code, then retry." >&2
    exit 1
fi
[ ! -e "$4/task" ]
cat >"$4/task"
echo '{"threadId":"mcp:launch:new-thread","link":"https://app.t3.codes/threads/test-env/mcp%3Alaunch%3Anew-thread"}'
"#,
        )
        .unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
        let launches = RefCell::new(Vec::new());
        let prompt = "Quoted \"task\"\nwith Unicode ñ and $(literally)";
        start_with(&cli, &dir, prompt, |uri| {
            launches.borrow_mut().push(uri.to_string());
            if uri == "t3code://" {
                fs::write(dir.join("online"), "").unwrap();
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read_to_string(dir.join("task")).unwrap(), prompt);
        assert_eq!(
            launches.into_inner(),
            [
                "t3code://",
                "t3code://threads/test-env/mcp%3Alaunch%3Anew-thread"
            ]
        );
    }

    #[test]
    fn a_project_without_a_default_model_uses_the_one_of_its_last_user_thread() {
        let dir = std::env::temp_dir().join(format!("fjodr-t3-model-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let cli = dir.join("t3");
        fs::write(
            &cli,
            r#"#!/bin/sh
set -eu
if [ "$1 $2 $3 $4" = "thread list --json --project" ]; then
    cat "$5/threads"
    exit
fi
if [ "$1 $2 $3 $4" = "thread show --json new" ]; then
    echo '{"thread":{"link":"https://app.t3.codes/threads/test-env/new"}}'
    exit
fi
if [ "$#" -eq 5 ]; then
    echo "Pass modelSelection: the project has no default model. orchestrator_capabilities lists providers and models." >&2
    exit 1
fi
[ "$1 $2 $3 $4 $5 $6 $7 $9" = "thread start --json --provider claude --model opus -" ]
cat >"$8/task"
echo '{"threadId":"new"}'
"#,
        )
        .unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
        let launches = RefCell::new(Vec::new());
        let start = || {
            start_with(&cli, &dir, "task ñ", |uri| {
                launches.borrow_mut().push(uri.to_string());
                Ok(())
            })
        };

        fs::write(dir.join("threads"), "[]").unwrap();
        assert!(start().unwrap_err().contains("no default model"));
        assert!(!dir.join("task").exists());

        fs::write(
            dir.join("threads"),
            r#"[{"createdBy":"agent","providerInstanceId":"codex","model":"luna"},
                {"createdBy":"user","providerInstanceId":"claude","model":"opus"}]"#,
        )
        .unwrap();
        start().unwrap();
        assert_eq!(fs::read_to_string(dir.join("task")).unwrap(), "task ñ");
        assert_eq!(launches.into_inner(), ["t3code://threads/test-env/new"]);
    }
}
