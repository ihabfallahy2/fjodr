mod desktop;
mod policy;

use std::{env, path::Path, process::ExitCode};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fjodr: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args_os();
    let _ = args.next();
    let command = args.next();
    if command.is_none() {
        println!("Usage: fjodr scan ROOT SEGMENT");
        return Ok(());
    }
    match command.as_deref().and_then(|s| s.to_str()) {
        Some("--version" | "-V") => println!("fjodr {}", env!("CARGO_PKG_VERSION")),
        Some("--help" | "-h") => println!(
            "fjodr {}\n\nUsage: fjodr scan ROOT SEGMENT\n\nscan is an internal command for building one index segment.",
            env!("CARGO_PKG_VERSION")
        ),
        Some("scan") => {
            let root = args.next().ok_or("scan requires a root and segment")?;
            let segment = args.next().ok_or("scan requires a root and segment")?;
            if args.next().is_some() {
                return Err("unexpected scan argument".into());
            }
            let home = env::var_os("HOME").ok_or("HOME is not set")?;
            let options = policy::scan_options(Path::new(&home), Path::new(&root));
            let stats = fjodr_index::scan(Path::new(&root), Path::new(&segment), &options)
                .map_err(|e| format!("scan failed: {e}"))?;
            println!("{} entries, {} skipped", stats.entries, stats.skipped);
        }
        Some(command) => return Err(format!("unknown command: {command}")),
        None => return Err("command is not valid UTF-8".into()),
    }
    Ok(())
}
