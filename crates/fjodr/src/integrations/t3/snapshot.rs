use fjodr_proto::IdeState;
use serde::Deserialize;
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Deserialize)]
pub struct Snapshot {
    pub projects: Vec<Project>,
    pub threads: Vec<Thread>,
}

#[derive(Deserialize)]
pub struct Project {
    pub id: String,
    pub title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub status: String,
    pub activity_run_status: Option<String>,
    // Only presence matters. The contents of requests never reach the bar.
    pub pending_runtime_request: Option<serde::de::IgnoredAny>,
    pub lineage: Lineage,
    pub archived_at: Option<serde::de::IgnoredAny>,
    pub deleted_at: Option<serde::de::IgnoredAny>,
    pub updated_at: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lineage {
    pub relationship_to_parent: Option<String>,
}

#[derive(Deserialize)]
struct Runtime {
    pid: u32,
    origin: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Descriptor {
    environment_id: String,
    orchestration_protocol_version: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    session_id: String,
    token: String,
}

fn loopback_origin(origin: &str) -> Option<String> {
    let (host, port) = origin.rsplit_once(':')?;
    let port = port.parse::<u16>().ok().filter(|&p| p > 0)?;
    let host = match host {
        "http://127.0.0.1" | "http://localhost" => "127.0.0.1",
        "http://[::1]" => "[::1]",
        _ => return None,
    };
    Some(format!("http://{host}:{port}"))
}

fn t3_home(home: &Path) -> PathBuf {
    env::var_os("T3CODE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".t3"))
}

pub fn read(cli: &Path, home: &Path) -> Result<(String, Snapshot), IdeState> {
    let base = t3_home(home);
    let data = base.join("userdata");
    let runtime = match fs::read(data.join("server-runtime.json")) {
        Ok(runtime) => runtime,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(IdeState::Closed),
        Err(_) => return Err(IdeState::Unavailable),
    };
    let runtime: Runtime = serde_json::from_slice(&runtime).map_err(|_| IdeState::Unavailable)?;
    if runtime.pid == 0 || !Path::new("/proc").join(runtime.pid.to_string()).is_dir() {
        return Err(IdeState::Closed);
    }
    let origin = loopback_origin(&runtime.origin).ok_or(IdeState::Unavailable)?;
    let descriptor: Descriptor = get(&origin, "/.well-known/t3/environment", None)?;
    if descriptor.orchestration_protocol_version != 2 {
        return Err(IdeState::Unavailable);
    }
    let snapshot = with_read_session(cli, &base, |token| {
        get(
            &origin,
            "/api/orchestration/shell?omitIdleSubagents=1&omitOlderSettled=1",
            Some(token),
        )
    })?;
    Ok((descriptor.environment_id, snapshot))
}

fn local_auth(cli: &Path, base: &Path) -> Command {
    let mut command = Command::new("/usr/bin/timeout");
    command
        .args(["--kill-after=1s", "4s"])
        .arg(cli)
        .args(["auth", "session"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .env("T3CODE_HOME", base);
    command
}

fn with_read_session<T>(
    cli: &Path,
    base: &Path,
    read: impl FnOnce(&str) -> Result<T, IdeState>,
) -> Result<T, IdeState> {
    let issued = local_auth(cli, base)
        .args([
            "issue",
            "--scope",
            "orchestration:read",
            "--ttl",
            "1m",
            "--label",
            "Fjodr session list",
            "--json",
        ])
        .output()
        .map_err(|_| IdeState::Unavailable)?;
    if !issued.status.success() {
        return Err(IdeState::Unavailable);
    }
    let session: Session =
        serde_json::from_slice(&issued.stdout).map_err(|_| IdeState::Unavailable)?;
    let result = read(&session.token);
    // Revoke on HTTP errors too. The one-minute TTL bounds lifetime if fjodr is stopped mid-query.
    let _ = local_auth(cli, base)
        .args(["revoke", &session.session_id])
        .stdout(Stdio::null())
        .status();
    result
}

fn get<T: serde::de::DeserializeOwned>(
    origin: &str,
    path: &str,
    token: Option<&str>,
) -> Result<T, IdeState> {
    if token.is_some_and(|s| s.is_empty() || s.bytes().any(|b| b.is_ascii_control() || b == b' ')) {
        return Err(IdeState::Unavailable);
    }
    let url = format!("{origin}{path}");
    // curl reads the bearer header on stdin. The request stays on loopback with no redirects.
    let mut child = Command::new("/usr/bin/curl")
        .args([
            "-q",
            "--silent",
            "--fail",
            "--noproxy",
            "*",
            "--connect-timeout",
            "1",
            "--max-time",
            "3",
            "--max-filesize",
            "16777216",
            "--header",
            "x-t3-orchestration-protocol: 2",
            "--header",
            "@-",
            "--url",
            &url,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| IdeState::Unavailable)?;
    let mut pipe = child.stdin.take().expect("piped curl stdin");
    let header = token
        .map(|token| writeln!(pipe, "Authorization: Bearer {token}"))
        .transpose();
    drop(pipe);
    let out = child
        .wait_with_output()
        .map_err(|_| IdeState::Unavailable)?;
    if out.status.code() == Some(7) {
        return Err(IdeState::Closed);
    }
    if !out.status.success() {
        return Err(IdeState::Unavailable);
    }
    header.map_err(|_| IdeState::Unavailable)?;
    serde_json::from_slice(&out.stdout).map_err(|_| IdeState::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_loopback_origin_can_receive_the_bearer() {
        assert_eq!(
            loopback_origin("http://127.0.0.1:3912").as_deref(),
            Some("http://127.0.0.1:3912")
        );
        assert_eq!(
            loopback_origin("http://localhost:3912").as_deref(),
            Some("http://127.0.0.1:3912")
        );
        assert_eq!(
            loopback_origin("http://[::1]:3912").as_deref(),
            Some("http://[::1]:3912")
        );
        for url in [
            "http://127.0.0.1.example.org:3912",
            "http://127.0.0.1:3912/",
            "http://127.0.0.1@other:3912",
            "http://0.0.0.0:3912",
            "http://127.0.0.1:0",
        ] {
            assert!(loopback_origin(url).is_none());
        }
    }
}
