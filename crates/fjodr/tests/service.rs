#![cfg(debug_assertions)]
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::PathBuf,
    process::{Child, Command},
    thread::sleep,
    time::{Duration, Instant},
};
struct Temp {
    home: PathBuf,
    child: Option<Child>,
}
impl Drop for Temp {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.home);
    }
}
impl Temp {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("fjodr-{}-{name}", std::process::id()));
        fs::create_dir(&home).unwrap();
        fs::create_dir_all(home.join(".config/fjodr")).unwrap();
        fs::create_dir(home.join("tree")).unwrap();
        fs::write(home.join("mountinfo"), "").unwrap();
        Self { home, child: None }
    }
    fn config(&self, extra: &str) {
        fs::write(
            self.home.join("next"),
            format!("roots=['{}/tree']\n{extra}", self.home.display()),
        )
        .unwrap();
        fs::rename(
            self.home.join("next"),
            self.home.join(".config/fjodr/config.toml"),
        )
        .unwrap()
    }
    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_fjodr"));
        c.env_clear()
            .env("PATH", "/usr/bin")
            .env("HOME", &self.home)
            .env("XDG_RUNTIME_DIR", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("XDG_STATE_HOME", self.home.join(".local/state"))
            .env("XDG_CACHE_HOME", self.home.join(".cache"))
            .env("FJODR_TEST_SAME_UNIT", "1")
            .env("FJODR_TEST_MOUNTINFO", self.home.join("mountinfo"));
        c
    }
    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            c.wait().unwrap();
        }
    }
    fn start(&mut self) -> Client {
        self.child = Some(self.cmd().arg("service").spawn().unwrap());
        self.connect()
    }
    fn connect(&self) -> Client {
        for _ in 0..200 {
            if let Ok(s) = UnixStream::connect(self.home.join("fjodr.sock")) {
                s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                return Client(BufReader::new(s));
            }
            sleep(Duration::from_millis(10))
        }
        panic!("no socket")
    }
}
struct Client(BufReader<UnixStream>);
impl Client {
    fn send(&mut self, b: &[u8]) {
        self.0.get_mut().write_all(b).unwrap()
    }
    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.0.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    fn ask(&mut self, v: Value) -> Value {
        self.send(format!("{v}\n").as_bytes());
        self.read()
    }
    fn query(&mut self, q: &str) -> Value {
        self.ask(json!({"op":"query","id":1,"q":q}))
    }
    fn wait(&mut self, q: &str, count: usize) {
        let start = Instant::now();
        loop {
            let r = self.query(q);
            if r["items"].as_array().unwrap().len() == count && r["indexing"] == false {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(1),
                "timed out {q}: {r}"
            );
            sleep(Duration::from_millis(10))
        }
    }
}
#[test]
fn lifecycle() {
    let mut t = Temp::new("life");
    t.config("unknown_setting=true");
    let root = t.home.join("tree");
    for folder in [
        "target",
        "credentials",
        "snapshots",
        ".ssh",
        ".gnupg",
        ".aws",
        ".kube",
        ".docker",
        ".git",
        "node_modules",
        ".cache",
        ".snapshots",
    ] {
        fs::create_dir(root.join(folder)).unwrap();
        fs::File::create(root.join(folder).join("sample")).unwrap();
    }
    for name in [".env.local", "private.key", "credentials.json", "apple"] {
        fs::File::create(root.join(name)).unwrap();
    }
    let mut c = t.start();
    c.wait("sample", 3);
    for q in ["env", "key", "json"] {
        c.wait(q, 0)
    }
    assert_eq!(
        t.home
            .join("fjodr.sock")
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        t.home
            .join(".cache/fjodr")
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert!(!t.cmd().arg("service").output().unwrap().status.success());
    let out = t
        .cmd()
        .args(["find", "apple", "--json", "--limit", "1"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["items"][0]["title"],
        "apple"
    );
    fs::File::create(root.join("banana")).unwrap();
    c.wait("banana", 1);
    fs::rename(root.join("banana"), root.join("cherry")).unwrap();
    c.wait("banana", 0);
    c.wait("cherry", 1);
    t.stop();
    let mut c = t.start();
    c.wait("cherry", 1);
    fs::remove_file(root.join("cherry")).unwrap();
    c.wait("cherry", 0);
    t.config("exclusions=['target']");
    c.wait("sample", 2);
    assert!(
        t.cmd()
            .arg("rescan")
            .arg(&root)
            .output()
            .unwrap()
            .status
            .success()
    );
    c.wait("apple", 1);
    t.stop();
    for entry in fs::read_dir(t.home.join(".cache/fjodr")).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().is_some_and(|s| s == "seg") {
            fs::write(p, b"corrupt").unwrap()
        }
    }
    let mut c = t.start();
    c.wait("sample", 2);
}
#[test]
fn hostile_and_slow_clients() {
    let mut t = Temp::new("socket");
    t.config("");
    fs::File::create(t.home.join("tree/orange")).unwrap();
    let mut c = t.start();
    c.wait("orange", 1);
    assert_eq!(c.ask(json!({"op":"hello","v":1}))["ev"], "hello");
    for v in [
        json!({"op":"ai.send","text":"hello"}),
        json!({"op":"ai.decide","request":"x","allow":true}),
        json!({"op":"ai.project","request":"a","answer":"t3"}),
        json!({"op":"ai.choose","choice":"light"}),
    ] {
        assert_eq!(c.ask(v)["message"], "untrusted agent peer");
    }
    c.send(b"\xff\n");
    assert_eq!(c.read()["ev"], "error");
    c.send(
        b"{\"op\":\"query\",\"id\":2,\"q\":\"or\"}\n{\"op\":\"query\",\"id\":3,\"q\":\"orange\"}\n",
    );
    let r = c.read();
    assert_eq!(r["id"], 3);
    let id = &r["items"][0]["id"];
    let act = json!({"op":"act","action":"open","id":9,"item":id});
    assert_eq!(t.connect().ask(act.clone())["error"], "unknown item");
    c.query("other");
    assert_eq!(c.ask(act)["error"], "unknown item");
    let mut huge = t.connect();
    huge.send(&vec![b'a'; fjodr_proto::MAX_LINE + 1]);
    match huge.0.read(&mut [0]) {
        Ok(0) => {}
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
        other => panic!("oversized client still connected: {other:?}"),
    }
    let mut slow = t.connect();
    slow.send(b"{\"op\":\"status\"}\n".repeat(800).as_slice());
    c.wait("orange", 1);
}
#[test]
fn mount_returns() {
    let mut t = Temp::new("mount");
    let file = t.home.join("mountinfo");
    let row = format!(
        "1 0 0:1 / {}/tree rw - ext4 synthetic rw\n",
        t.home.display()
    );
    fs::write(&file, &row).unwrap();
    fs::File::create(t.home.join("tree/plum")).unwrap();
    let mut c = t.start();
    c.wait("plum", 1);
    fs::write(&file, "").unwrap();
    c.wait("plum", 0);
    fs::File::create(t.home.join("tree/peach")).unwrap();
    fs::write(&file, row).unwrap();
    c.wait("plum", 1);
    c.wait("peach", 1);
    assert_eq!(c.query("peach")["items"][0]["drive"], "tree");
}

#[test]
fn context_and_agent_reload() {
    use std::os::unix::fs::symlink;
    let mut t = Temp::new("context");
    t.config("agent='claude'\n[models]\nclaude='one'\ncodex='two'");
    let bin = t.home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    for agent in ["claude", "codex"] {
        let path = bin.join(agent);
        symlink(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fjodr-ai/tests/fakes/codex-dies"),
            path,
        )
        .unwrap();
    }
    fs::File::create(t.home.join("tree/normal")).unwrap();
    symlink("normal", t.home.join("tree/alias")).unwrap();
    t.child = Some(
        t.cmd()
            .env("FJODR_TEST_BAR_PID", std::process::id().to_string())
            .arg("service")
            .spawn()
            .unwrap(),
    );
    let mut c = t.connect();
    c.wait("normal", 1);
    let hello = json!({"op":"hello","v":1});
    assert_eq!(c.ask(hello.clone())["agent"], "claude");
    let mut attach = |q: &str| {
        let r = c.query(q);
        let id = r["items"][0]["id"].as_str().unwrap();
        c.ask(json!({"op":"ai.send","text":"question","context":[id]}))
    };
    assert_eq!(attach("alias")["message"], "unsafe context");
    assert_eq!(attach("normal")["ev"], "ai.state");
    t.config("agent='codex'\nhistory=false\nwatch_budget=32");
    let start = Instant::now();
    while c.ask(hello.clone())["agent"] != "codex" {
        assert!(start.elapsed() < Duration::from_secs(1));
        sleep(Duration::from_millis(10))
    }
}

#[test]
fn agent_has_no_socket_operations_even_with_bar_override() {
    let mut t = Temp::new("agent");
    t.config("");
    let pid = std::process::id().to_string();
    t.child = Some(
        t.cmd()
            .env("FJODR_TEST_AGENT_PID", &pid)
            .env("FJODR_TEST_BAR_PID", &pid)
            .arg("service")
            .spawn()
            .unwrap(),
    );
    for req in [
        json!({"op":"hello","v":1}),
        json!({"op":"status"}),
        json!({"op":"rescan"}),
        json!({"op":"query","id":1,"q":"fake"}),
        json!({"op":"act","action":"open","id":1,"item":"fake"}),
        json!({"op":"ai.open"}),
        json!({"op":"ai.stop"}),
        json!({"op":"ai.new"}),
        json!({"op":"ai.send","text":"fake"}),
        json!({"op":"ai.decide","request":"fake","allow":true}),
        json!({"op":"ai.project","request":"a","answer":"here"}),
        json!({"op":"ai.choose","choice":"strong"}),
    ] {
        assert_eq!(t.connect().ask(req)["message"], "untrusted agent peer");
    }
}

#[test]
fn ide_sessions_are_bound_to_the_trusted_bars_latest_query() {
    let mut t = Temp::new("ide");
    t.config("");
    let bin = t.home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let cli = bin.join("t3");
    fs::write(
        &cli,
        r#"#!/bin/sh
set -eu
[ "$1 $2" = "auth session" ]
case "$3" in
    issue)
        [ "$4 $5 $6 $7" = "--scope orchestration:read --ttl 1m" ]
        echo '{"sessionId":"fixture-session","token":"fixture-token"}'
        ;;
    revoke)
        [ "$4" = "fixture-session" ]
        touch "$HOME/revoked"
        ;;
    *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let data = t.home.join(".t3/userdata");
    fs::create_dir_all(&data).unwrap();
    fs::write(
        data.join("server-runtime.json"),
        json!({
            "pid": std::process::id(),
            "origin": format!("http://{}", listener.local_addr().unwrap())
        })
        .to_string(),
    )
    .unwrap();

    let query = json!({"op":"ide.query", "id":7, "command":"t3"});
    {
        let mut untrusted_service = Temp::new("ide-untrusted");
        let mut untrusted = untrusted_service.start();
        assert_eq!(untrusted.ask(query.clone())["state"], "unavailable");
        assert_eq!(
            untrusted.ask(json!({"op":"ide.start","id":9,"command":"t3","text":"Never sent"}))["ok"],
            false
        );
    }

    t.child = Some(
        t.cmd()
            .env("FJODR_TEST_BAR_PID", std::process::id().to_string())
            .arg("service")
            .spawn()
            .unwrap(),
    );
    let mut bar = t.connect();
    let hello = bar.ask(json!({"op":"hello","v":1}));
    assert_eq!(
        hello["integrations"],
        json!([{"command":"t3","name":"T3 Code"}])
    );
    let mock = std::thread::spawn(move || {
        let answer = |route: &str, body: &str, authorized: bool| {
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut connection = loop {
                match listener.accept() {
                    Ok((connection, _)) => break connection,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("No snapshot request: {e}"),
                }
            };
            connection
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let lines: Vec<_> = BufReader::new(&mut connection)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .collect();
            assert!(lines[0].starts_with(route));
            assert_eq!(
                lines
                    .iter()
                    .any(|line| line == "Authorization: Bearer fixture-token"),
                authorized
            );
            assert!(
                lines
                    .iter()
                    .any(|line| line == "x-t3-orchestration-protocol: 2")
            );
            write!(
                connection,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        };
        answer(
            "GET /.well-known/t3/environment ",
            r#"{"environmentId":"demo","orchestrationProtocolVersion":2}"#,
            false,
        );
        let thread = |id, project, title, status, updated: String, pending, relationship| {
            json!({
                "id": id, "projectId": project, "title": title, "status": status, "updatedAt": updated,
                "pendingRuntimeRequest": if pending { json!({"blocking": true}) } else { Value::Null },
                "lineage": {"relationshipToParent": relationship},
            })
        };
        let mut threads = vec![
            thread(
                "mcp:launch:older",
                "two",
                "Waiting",
                "completed",
                "2026-01-01T10:00:00.000Z".into(),
                true,
                None,
            ),
            thread(
                "hidden",
                "one",
                "Subagent",
                "running",
                "2026-01-01T23:59:00.000Z".into(),
                false,
                Some("subagent"),
            ),
            thread(
                "done",
                "two",
                "Finished",
                "completed",
                "2026-01-01T23:59:00.000Z".into(),
                false,
                None,
            ),
        ];
        for id in ["01", "06", "03", "04", "02", "05"] {
            threads.push(thread(
                id,
                "one",
                id,
                "running",
                format!("2026-01-01T11:{id}:00.000Z"),
                false,
                None,
            ));
        }
        let body = json!({
            "projects":[{"id":"one","title":"First"}, {"id":"two","title":"Second"}],
            "threads":threads
        })
        .to_string();
        answer("GET /api/orchestration/shell?", &body, true);
    });
    let rows = bar.ask(query);
    mock.join().unwrap();
    assert!(t.home.join("revoked").is_file());
    assert_eq!(
        rows["sessions"],
        json!([
            {"title":"Waiting","project":"Second","state":"needs_input"},
            {"title":"06","project":"First","state":"active"},
            {"title":"05","project":"First","state":"active"},
            {"title":"04","project":"First","state":"active"},
            {"title":"03","project":"First","state":"active"}
        ])
    );
    bar.query("normal search");
    assert_eq!(
        bar.ask(json!({"op":"ide.open","id":10,"query":7,"item":0}))["error"],
        "IDE session is no longer available"
    );
}
