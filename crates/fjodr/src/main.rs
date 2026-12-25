mod agent;
mod catalog;
mod cli;
mod config;
mod desktop;
mod drives;
mod integrations;
mod monitor;
mod policy;
mod server;
mod watch;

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
    let command = args.next().unwrap_or_else(|| "--help".into());
    if command == "service" {
        // Each thread would keep its own freed memory: every client and every scan adds one.
        unsafe { libc::mallopt(libc::M_ARENA_MAX, 1) };
    }
    if command != "service" && command != "scan" {
        // End quietly when the reader of a pipe goes away, as in `fjodr status | head`.
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    }
    let home = || {
        env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("set HOME to an absolute path")
    };
    let strings = |args: std::env::ArgsOs| {
        args.map(|s| s.into_string().map_err(|_| "invalid UTF-8 argument"))
            .collect::<Result<Vec<_>, _>>()
    };
    match command.to_str() {
        Some("--version" | "-V") => println!("fjodr {}", env!("CARGO_PKG_VERSION")),
        Some("--help" | "-h") => {
            println!(
                "fjodr {}\nUsage: fjodr COMMAND\n  service\n  find [words...] [--limit 1..100] [--json]\n  status\n  rescan [root]\n  shortcut [args...]\n  doctor\n  scan ROOT SEGMENT  (internal)",
                env!("CARGO_PKG_VERSION")
            )
        }
        Some("service") if args.len() == 0 => server::run(home()?).map_err(|e| e.to_string())?,
        Some("find") => cli::find(strings(args)?)?,
        Some("status") if args.len() == 0 => cli::status(None)?,
        Some("rescan") if args.len() <= 1 => cli::status(Some(strings(args)?.pop()))?,
        Some("doctor") if args.len() == 0 => cli::doctor(&home()?)?,
        Some("shortcut") => std::process::exit(desktop::shortcut::command(&strings(args)?)),
        Some("scan") => {
            let root = args.next().ok_or("scan requires a root and segment")?;
            let segment = args.next().ok_or("scan requires a root and segment")?;
            if args.next().is_some() {
                return Err("unexpected scan argument".into());
            }
            let home = home()?;
            if !Path::new(&root).is_absolute()
                || Path::new(&root)
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err("scan requires an absolute root with no parent components".into());
            }
            let mut options = policy::scan_options(
                Path::new(&home),
                Path::new(&root),
                &config::Config::load(Path::new(&home)).map_err(|e| e.to_string())?,
            );
            options.threads = drives::scan_threads(Path::new(&root));
            unsafe {
                if libc::setpriority(libc::PRIO_PROCESS, 0, 19) != 0
                    || libc::syscall(libc::SYS_ioprio_set, 1, 0, 3 << 13) != 0
                {
                    return Err(format!(
                        "scan priority: {}",
                        std::io::Error::last_os_error()
                    ));
                }
            }
            let rotational = drives::rotational(Path::new(&root));
            if !Path::new(&segment).exists() {
                fjodr_index::scan_mode(
                    Path::new(&root),
                    Path::new(&segment),
                    &options,
                    fjodr_index::ScanMode {
                        names_only: true,
                        rotational: false,
                        reuse: false,
                    },
                )
                .map_err(|e| format!("scan failed: {e}"))?;
            }
            let slow = drives::slow_stat(Path::new(&root));
            let full = Path::new(&segment).with_extension("full");
            let reuse = slow && drives::recent(&full, drives::FULL_READ);
            let stats = fjodr_index::scan_mode(
                Path::new(&root),
                Path::new(&segment),
                &options,
                fjodr_index::ScanMode {
                    names_only: false,
                    rotational,
                    reuse,
                },
            )
            .map_err(|e| format!("scan failed: {e}"))?;
            if slow && !reuse {
                std::fs::write(full, b"").map_err(|e| format!("scan failed: {e}"))?;
            }
            println!("{} entries, {} skipped", stats.entries, stats.skipped);
        }
        Some(command) => return Err(format!("unknown command: {command}")),
        None => return Err("command is not valid UTF-8".into()),
    }
    Ok(())
}
