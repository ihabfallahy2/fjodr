use crate::{agent, config::Config, desktop, server};
use fjodr_proto::{Event, MAX_LINE, Request};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};
fn call(request: impl serde::Serialize) -> Result<Event, String> {
    fn exchange(mut line: Vec<u8>) -> io::Result<Event> {
        if line.len() > MAX_LINE {
            return Err(io::Error::other("request too long"));
        }
        let mut s = UnixStream::connect(server::socket()?)
            .map_err(|e| io::Error::other(format!("cannot reach fjodr service: {e}")))?;
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        s.set_write_timeout(Some(Duration::from_secs(3)))?;
        line.push(10);
        s.write_all(&line)?;
        line.clear();
        BufReader::new(s)
            .take(MAX_LINE as u64 + 1)
            .read_until(10, &mut line)?;
        if line.last() != Some(&10) {
            return Err(io::Error::other("incomplete response"));
        }
        Ok(serde_json::from_slice(&line)?)
    }
    match exchange(serde_json::to_vec(&request).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?
    {
        Event::Error { message } => Err(message),
        e => Ok(e),
    }
}
pub fn find(args: Vec<String>) -> Result<(), String> {
    let mut args = args.into_iter();
    let mut limit = 12;
    let mut json = false;
    let mut words = vec![];
    while let Some(word) = args.next() {
        match word.as_str() {
            "--json" => json = true,
            "--limit" => {
                limit = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| (1..=100).contains(n))
                    .ok_or("expected --limit 1..100")?
            }
            "--" => {
                words.extend(args);
                break;
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option: {flag}")),
            _ => words.push(word),
        }
    }
    let e = call(Request::Query {
        id: 1,
        q: words.join(" "),
        limit,
    })?;
    if json {
        println!("{}", serde_json::to_string(&e).unwrap())
    } else if let Event::Results { items, .. } = e {
        for i in items {
            println!("{}\t{}", i.title, i.subtitle)
        }
    }
    Ok(())
}
pub fn status(root: Option<Option<String>>) -> Result<(), String> {
    let response = match root {
        Some(path) => call(serde_json::json!({"op":"rescan","root":path}))?,
        None => call(Request::Status)?,
    };
    if let Event::Status { drives, memory } = response {
        println!("Service running, {:.1} MB of memory", memory as f64 / 1e6);
        for d in drives {
            println!(
                "{}  {:?}  {} entries  scanned {}",
                d.root,
                d.state,
                d.files,
                d.scanned.map_or_else(|| "never".into(), |s| s.to_string())
            )
        }
    }
    Ok(())
}
pub fn doctor(home: &Path) -> Result<(), String> {
    let result = status(None);
    if let Err(e) = &result {
        println!("{e}")
    }
    for name in [
        "claude",
        "codex",
        "wl-copy",
        "wl-paste",
        "xdg-open",
        "gio",
        "xdg-terminal-exec",
    ] {
        println!(
            "{name}: {}",
            if agent::executable(home, name).is_some() {
                "found"
            } else {
                "missing"
            }
        )
    }
    Config::load(home).map_err(|e| e.to_string())?;
    match desktop::shortcut::current(home) {
        Some(keys) => println!("shortcut: {keys}"),
        None => println!("shortcut: not set. Set it with: fjodr shortcut"),
    }
    result
}
