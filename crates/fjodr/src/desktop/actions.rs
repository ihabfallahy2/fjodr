use super::launch;
use fjodr_proto::Action;
use std::{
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
        Action::Open => launch(&["xdg-open".as_ref(), path.as_os_str()], None),
        Action::Terminal => launch(&["xdg-terminal-exec"], Some(&folder(path, is_dir))),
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
                    let _ = launch(&["xdg-open".as_ref(), fallback.as_os_str()], None);
                }
            });
            Ok(())
        }
        Action::CopyPath | Action::CopyFile => {
            let (mime, data) = if action == Action::CopyFile {
                ("text/uri-list", format!("{}\r\n", uri(path)).into())
            } else {
                ("text/plain;charset=utf-8", path.as_os_str().to_owned())
            };
            launch(
                &[
                    "wl-copy".as_ref(),
                    "--foreground".as_ref(),
                    "--type".as_ref(),
                    mime.as_ref(),
                    "--".as_ref(),
                    data.as_os_str(),
                ],
                None,
            )
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    #[test]
    fn uri_encodes_raw_bytes_and_control_characters() {
        let p = PathBuf::from(OsString::from_vec(b"/a b/-\n\xff".to_vec()));
        assert_eq!(uri(&p), "file:///a%20b/-%0A%FF");
    }
}
