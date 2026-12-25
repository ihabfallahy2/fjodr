use fjodr_proto::Action;
use std::{
    ffi::OsString,
    io::Write,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

fn uri(path: &Path) -> String {
    let mut result = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            result.push(b as char);
        } else {
            result.push_str(&format!("%{b:02X}"));
        }
    }
    result
}
fn spawn(program: &str, args: &[OsString], cwd: Option<&Path>) -> Result<(), String> {
    let mut cmd = Command::new("systemd-run");
    cmd.args(["--user", "--quiet", "--collect"]);
    if let Some(dir) = cwd {
        let mut opt = OsString::from("--working-directory=");
        opt.push(dir);
        cmd.arg(opt);
    }
    cmd.arg("--")
        .arg(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot launch {program}: {e}"))?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
fn folder(path: &Path, is_dir: bool) -> PathBuf {
    if is_dir {
        path.to_owned()
    } else {
        path.parent().unwrap_or(Path::new("/")).to_owned()
    }
}
fn absolute(path: &Path) -> Result<(), String> {
    if path.is_absolute() {
        Ok(())
    } else {
        Err("path must be absolute".into())
    }
}
pub fn run(action: Action, path: &Path, is_dir: bool) -> Result<(), String> {
    absolute(path)?;
    match action {
        Action::Open => spawn("xdg-open", &[path.as_os_str().to_owned()], None),
        Action::Terminal => spawn("xdg-terminal-exec", &[], Some(&folder(path, is_dir))),
        Action::Reveal => {
            let uri = uri(path);
            let fallback = folder(path, is_dir);
            thread::spawn(move || {
                let result = Command::new("gdbus")
                    .args([
                        "call",
                        "--session",
                        "--dest",
                        "org.freedesktop.FileManager1",
                        "--object-path",
                        "/org/freedesktop/FileManager1",
                        "--method",
                        "org.freedesktop.FileManager1.ShowItems",
                        &format!("['{uri}']"),
                        "",
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                if !result.is_ok_and(|s| s.success()) {
                    let _ = spawn("xdg-open", &[fallback.into_os_string()], None);
                }
            });
            Ok(())
        }
        Action::CopyPath | Action::CopyFile => {
            let data = if action == Action::CopyFile {
                format!("{}\r\n", uri(path)).into_bytes()
            } else {
                path.as_os_str().as_bytes().to_vec()
            };
            let mime = if action == Action::CopyFile {
                "text/uri-list"
            } else {
                "text/plain;charset=utf-8"
            };
            let mut child = Command::new("systemd-run")
                .args([
                    "--user",
                    "--quiet",
                    "--collect",
                    "--pipe",
                    "--",
                    "wl-copy",
                    "--type",
                    mime,
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("cannot start clipboard: {e}"))?;
            thread::spawn(move || {
                if let Some(mut input) = child.stdin.take() {
                    let _ = input.write_all(&data);
                }
                let _ = child.wait();
            });
            Ok(())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;
    #[test]
    fn uri_encodes_raw_bytes_and_control_characters() {
        let p = PathBuf::from(OsString::from_vec(b"/a b/-\n\xff".to_vec()));
        assert_eq!(uri(&p), "file:///a%20b/-%0A%FF");
    }
}
