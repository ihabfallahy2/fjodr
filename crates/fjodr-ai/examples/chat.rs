use fjodr_ai::{Conversation, Options};
use fjodr_proto::{Agent, Event};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

fn main() {
    let mut agents = Vec::new();
    if let Some(p) = which("claude") {
        agents.push((Agent::Claude, p));
    }
    if let Some(p) = which("codex") {
        agents.push((Agent::Codex, p));
    }
    let agent = std::env::args().nth(1).unwrap_or_else(|| "claude".into());
    let chosen = if agent == "codex" {
        Agent::Codex
    } else {
        Agent::Claude
    };
    let workdir = std::env::var_os("FJODR_WORKDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("fjodr-ai-chat"));
    let (tx, rx) = mpsc::channel();
    let conv = Conversation::new(
        Options {
            agents,
            claude: fjodr_ai::ModelSet::claude_defaults(),
            codex: fjodr_ai::ModelSet::codex_defaults(),
            workdir,
            idle_timeout: 120,
            confirm_timeout: 60,
            project_folder: None,
            t3: None,
        },
        Box::new(move |ev| {
            let _ = tx.send(ev);
        }),
    );
    conv.open(Some(chosen));
    let stdin = io::stdin();
    loop {
        while let Ok(ev) = rx.recv_timeout(Duration::from_millis(50)) {
            print_event(&ev);
            if let Event::AiConfirm(c) = ev {
                eprint!("allow? [y/N] ");
                let _ = io::stderr().flush();
                let mut ans = String::new();
                let _ = stdin.read_line(&mut ans);
                conv.decide(&c.request, ans.trim() == "y");
            }
        }
        eprint!("> ");
        let _ = io::stderr().flush();
        let mut line = String::new();
        match stdin.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) if line.trim() == "/quit" => break,
            Ok(_) if !line.trim().is_empty() => conv.send(line.trim().to_string(), vec![]),
            Ok(_) => {}
            Err(_) => break,
        }
        let mut deadline = std::time::Instant::now() + Duration::from_secs(90);
        let mut done = false;
        while std::time::Instant::now() < deadline && !done {
            if let Ok(ev) = rx.recv_timeout(Duration::from_millis(200)) {
                print_event(&ev);
                if let Event::AiConfirm(c) = &ev {
                    eprint!("allow? [y/N] ");
                    let _ = io::stderr().flush();
                    let mut ans = String::new();
                    let _ = stdin.read_line(&mut ans);
                    conv.decide(&c.request, ans.trim() == "y");
                    deadline = std::time::Instant::now() + Duration::from_secs(90);
                }
                if matches!(
                    ev,
                    Event::AiDone { .. }
                        | Event::AiState {
                            state: fjodr_proto::AiState::Failed,
                            ..
                        }
                ) {
                    done = true;
                }
            }
        }
        println!();
    }
}

fn print_event(ev: &Event) {
    match ev {
        Event::AiText { delta } => {
            print!("{delta}");
            let _ = io::stdout().flush();
        }
        Event::AiConfirm(c) => {
            eprintln!("\nCONFIRM danger={} {}\n{}", c.danger, c.request, c.detail);
            let _ = io::stderr().flush();
        }
        Event::AiResolved { request, allow } => {
            eprintln!("RESOLVED {request} {allow}");
            let _ = io::stderr().flush();
        }
        Event::AiStep(s) => {
            eprintln!("STEP {:?} {:?} {}", s.kind, s.status, s.detail);
            let _ = io::stderr().flush();
        }
        Event::AiState { state, error, .. } => {
            eprintln!("STATE {state:?} {}", error.clone().unwrap_or_default());
            let _ = io::stderr().flush();
        }
        Event::Error { message } => {
            eprintln!("ERROR {message}");
            let _ = io::stderr().flush();
        }
        Event::AiDone { stopped } => {
            eprintln!("DONE stopped={stopped}");
            let _ = io::stderr().flush();
        }
        _ => {}
    }
}

fn which(name: &str) -> Option<PathBuf> {
    let out = Command::new("sh")
        .args(["-c", &format!("command -v {name}")])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}
