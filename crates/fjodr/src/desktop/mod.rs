#![allow(dead_code)]
pub mod actions;
pub mod apps;
pub mod history;
pub mod shortcut;

use std::{
    ffi::OsStr,
    path::Path,
    process::{Command, Stdio},
    thread,
};

/// Starts a program in a systemd scope of its own, so it outlives a restart of the service. A
/// scope also outlives its first process (many programs hand over to another one and exit) and
/// passes arguments as they are, while a transient service would expand `$` in them.
fn launch<S: AsRef<OsStr>>(argv: &[S], cwd: Option<&Path>) -> Result<(), String> {
    let program = argv.first().ok_or("nothing to launch")?.as_ref();
    if !apps::executable(program) {
        return Err(format!("{} is not installed", program.display()));
    }
    let mut command = Command::new("systemd-run");
    command
        .args(["--user", "--scope", "--quiet", "--collect", "--"])
        .args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("cannot launch {}: {e}", program.display()))?;
    thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(move || child.wait())
        .map(drop)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        env,
        ffi::OsString,
        fs,
        os::unix::{ffi::OsStringExt, fs::PermissionsExt},
        path::PathBuf,
        process::Command,
        thread,
        time::{Duration, Instant},
    };
    fn wait_file(path: &std::path::Path) -> Vec<u8> {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(data) = fs::read(path)
                && !data.is_empty()
            {
                return data;
            }
            assert!(Instant::now() < until, "timed out waiting for fake program");
            thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn isolated_desktop_calls() {
        let root = env::temp_dir().join(format!("fjodr-desktop-test-{}", std::process::id()));
        let bin = root.join("bin");
        let home = root.join("home");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&home).unwrap();
        for name in ["xdg-open", "wl-copy", "xdg-terminal-exec"] {
            fs::write(bin.join(name), "#!/bin/sh\n").unwrap();
            fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let runner = bin.join("systemd-run");
        fs::write(
            &runner,
            "#!/bin/sh\nprintf '%s\\0' \"$@\" > \"$FJODR_TEST_ROOT/argv\"\n",
        )
        .unwrap();
        fs::set_permissions(&runner, fs::Permissions::from_mode(0o755)).unwrap();
        let hyprctl = bin.join("hyprctl");
        fs::write(&hyprctl, "#!/bin/sh\n/bin/cat \"$FJODR_TEST_ROOT/binds\"\n").unwrap();
        fs::set_permissions(&hyprctl, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(root.join("binds"), "[]").unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "desktop::tests::subprocess", "--nocapture"])
            .env("FJODR_TEST_ROOT", &root)
            .env("HOME", &home)
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_DATA_DIRS", home.join("empty"))
            .env("XDG_CURRENT_DESKTOP", "Hyprland")
            .env("LANG", "es_ES.UTF-8")
            .env("LC_ALL", "es_ES.UTF-8")
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .status()
            .unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert!(status.success());
    }
    #[test]
    fn subprocess() {
        let Some(root) = env::var_os("FJODR_TEST_ROOT").map(PathBuf::from) else {
            return;
        };
        let home = PathBuf::from(env::var_os("HOME").unwrap());
        let path = PathBuf::from(OsString::from_vec(b"/tmp/-a b\n\xff".to_vec()));
        actions::run(fjodr_proto::Action::Open, &path, false).unwrap();
        let data = wait_file(&root.join("argv"));
        assert_eq!(
            data.split(|b| *b == 0).collect::<Vec<_>>(),
            vec![
                b"--user".as_slice(),
                b"--scope",
                b"--quiet",
                b"--collect",
                b"--",
                b"xdg-open",
                b"/tmp/-a b\n\xff",
                b""
            ]
        );

        fs::remove_file(root.join("argv")).unwrap();
        actions::run(fjodr_proto::Action::CopyFile, &path, false).unwrap();
        assert!(wait_file(&root.join("argv")).ends_with(
            b"\0wl-copy\0--foreground\0--type\0text/uri-list\0--\0file:///tmp/-a%20b%0A%FF\r\n\0"
        ));
        assert_eq!(shortcut::command(&[]), 0);
        assert_eq!(shortcut::command(&[]), 0);
        let binds = fs::read_to_string(home.join(".config/hypr/bindings.lua")).unwrap();
        assert_eq!(binds.lines().count(), 1);
        fs::write(
            root.join("binds"),
            r#"[{"modmask":8,"key":"SPACE","description":"fjodr","dispatcher":"HL.Dispatcher(global)","arg":"357"}]"#,
        )
        .unwrap();
        assert_eq!(shortcut::command(&[]), 0);
        fs::write(
            root.join("binds"),
            r#"[{"modmask":8,"key":"SPACE","dispatcher":"exec","arg":"else"}]"#,
        )
        .unwrap();
        assert_eq!(shortcut::command(&[]), 1);
        assert_eq!(shortcut::command(&["ALT + SPACE;bad".into()]), 1);
        let appdir = home.join("data/applications");
        fs::create_dir_all(&appdir).unwrap();
        fs::write(appdir.join("sample.desktop"),"[Desktop Entry]\nType=Application\nName=Coffee\nName[es]=Café\nExec=viewer \"two words\" %c %F\nKeywords=drink;\nTerminal=true\n").unwrap();
        let apps = apps::Apps::load(&home);
        let hits = apps.search("cafe drink", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "Café");
        fs::remove_file(root.join("argv")).unwrap();
        apps.launch(&hits[0].id).unwrap();
        let data = wait_file(&root.join("argv"));
        assert!(data.split(|b| *b == 0).any(|s| s == b"two words"));
    }
}
