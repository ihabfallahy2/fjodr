use std::{
    env,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};

/// First line of the file fjodr owns. uninstall.sh looks for the same text.
const MARK: &str = "-- Written by fjodr. Change it with: fjodr shortcut";
const LINE: &str = "pcall(dofile, os.getenv(\"HOME\") .. \"/.config/hypr/fjodr.lua\")";

fn keys(input: &str) -> Result<(String, String, u64), String> {
    let parts: Vec<_> = input.split('+').map(str::trim).collect();
    if parts.len() < 2 || parts.iter().any(|s| s.is_empty()) {
        return Err("use modifiers and one key, for example ALT + SPACE".into());
    }
    let mut mask = 0;
    let mut modifiers = Vec::new();
    for p in &parts[..parts.len() - 1] {
        let upper = p.to_ascii_uppercase();
        let bit = match upper.as_str() {
            "SHIFT" => 1,
            "CTRL" | "CONTROL" => 4,
            "ALT" => 8,
            "SUPER" => 64,
            _ => return Err(format!("unknown modifier: {p}")),
        };
        if mask & bit != 0 {
            return Err("duplicate modifier".into());
        }
        mask |= bit;
        modifiers.push(match bit {
            4 => "CTRL",
            _ => match upper.as_str() {
                "SHIFT" => "SHIFT",
                "ALT" => "ALT",
                _ => "SUPER",
            },
        });
    }
    let key = parts.last().unwrap().to_ascii_uppercase();
    if !(key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric()
        || matches!(
            key.as_str(),
            "SPACE"
                | "RETURN"
                | "TAB"
                | "ESCAPE"
                | "BACKSPACE"
                | "DELETE"
                | "INSERT"
                | "HOME"
                | "END"
                | "PAGE_UP"
                | "PAGE_DOWN"
                | "LEFT"
                | "RIGHT"
                | "UP"
                | "DOWN"
                | "F1"
                | "F2"
                | "F3"
                | "F4"
                | "F5"
                | "F6"
                | "F7"
                | "F8"
                | "F9"
                | "F10"
                | "F11"
                | "F12"
        ))
    {
        return Err("invalid key".into());
    }
    Ok((format!("{} + {key}", modifiers.join(" + ")), key, mask))
}
fn conflict(key: &str, mask: u64) -> Result<bool, String> {
    let out = Command::new("hyprctl")
        .args(["binds", "-j"])
        .output()
        .map_err(|e| format!("cannot check Hyprland bindings: {e}"))?;
    if !out.status.success() {
        return Err("hyprctl could not list bindings".into());
    }
    let value: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|_| "invalid hyprctl response")?;
    let binds = value.as_array().ok_or("invalid hyprctl response")?;
    Ok(binds.iter().any(|v| {
        v.get("modmask").and_then(|v| v.as_u64()) == Some(mask)
            && v.get("key")
                .and_then(|v| v.as_str())
                .is_some_and(|k| k.eq_ignore_ascii_case(key))
            // Hyprland does not report what a Lua bind does, only its description.
            && v.get("description").and_then(|v| v.as_str()) != Some("fjodr")
    }))
}
fn atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // Dotfiles are often links: write through them, and keep the file's mode.
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let mode = fs::metadata(path).map_or(0o644, |m| m.permissions().mode() & 0o777);
    let parent = path.parent().ok_or("missing parent")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = parent.join(format!(
        ".fjodr-{}-{}.tmp",
        std::process::id(),
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    let result = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result.map_err(|e: std::io::Error| e.to_string())
}
/// Copies the file beside itself under a new name. Never writes over an existing file or through a link.
fn backup(path: &Path) -> Result<(), String> {
    let path = match fs::canonicalize(path) {
        Ok(path) => path,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    let mode = fs::metadata(&path).map_or(0o600, |m| m.permissions().mode() & 0o777);
    for n in 0..1000 {
        let name = PathBuf::from(format!("{}.bak.fjodr{n}", path.display()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(name)
        {
            Ok(mut f) => return f.write_all(&bytes).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("too many backups of bindings.lua".into())
}
fn execute(args: &[String], home: &Path) -> Result<(), String> {
    let print = args.iter().any(|s| s == "--print");
    if args.iter().any(|s| s.starts_with('-') && s != "--print") {
        return Err("unknown shortcut option".into());
    }
    let key_text = args
        .iter()
        .filter(|s| s.as_str() != "--print")
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    let (keys, key, mask) = keys(if key_text.is_empty() {
        "ALT + SPACE"
    } else {
        &key_text
    })?;
    let lua = format!("o.bind(\"{keys}\", \"fjodr\", hl.dsp.global(\"fjodr:toggle\"))\n");
    if print {
        print!("{lua}");
        return Ok(());
    }
    if conflict(&key, mask)? {
        return Err(format!("{keys} is already bound"));
    }
    write(home, &lua)
}
fn write(home: &Path, bind: &str) -> Result<(), String> {
    let dir = home.join(".config/hypr");
    let own = dir.join("fjodr.lua");
    match fs::read_to_string(&own) {
        Ok(text) if text.lines().next() != Some(MARK) => {
            return Err(format!("{} was not written by fjodr", own.display()));
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
        _ => {}
    }
    let bindings = dir.join("bindings.lua");
    let current = match fs::read_to_string(&bindings) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let updated = if current.lines().any(|l| l.trim() == LINE) {
        None
    } else {
        Some(format!(
            "{}{}{LINE}\n",
            current,
            if current.is_empty() || current.ends_with('\n') {
                ""
            } else {
                "\n"
            }
        ))
    };
    if let Some(updated) = updated {
        // Bindings first: their line does nothing while our own file is missing.
        backup(&bindings)?;
        atomic(&bindings, updated.as_bytes())?
    }
    atomic(&own, format!("{MARK}\n{bind}").as_bytes())
}
/// The keys in our own file, if it is in use.
pub fn current(home: &Path) -> Option<String> {
    let dir = home.join(".config/hypr");
    let text = fs::read_to_string(dir.join("fjodr.lua")).ok()?;
    let bindings = fs::read_to_string(dir.join("bindings.lua")).ok()?;
    if text.lines().next() != Some(MARK) || !bindings.lines().any(|l| l.trim() == LINE) {
        return None;
    }
    let (keys, _) = text
        .lines()
        .find_map(|l| l.strip_prefix("o.bind(\""))?
        .split_once('"')?;
    Some(keys.to_owned())
}
pub fn command(args: &[String]) -> i32 {
    let result = env::var_os("HOME")
        .ok_or_else(|| "HOME is not set".to_owned())
        .and_then(|h| execute(args, Path::new(&h)));
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("fjodr: {e}");
            1
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_keys() {
        assert_eq!(keys("ALT + SPACE").unwrap().2, 8);
        for bad in [
            "ALT + SPACE'); evil()",
            "ALT + CTRL +",
            "ALT + ALT + SPACE",
            "ALT + `x`",
            "SPACE",
        ] {
            assert!(keys(bad).is_err());
        }
    }
    #[test]
    fn keeps_what_the_user_wrote() {
        let home = env::temp_dir().join(format!("fjodr-shortcut-test-{}", std::process::id()));
        let dir = home.join(".config/hypr");
        fs::create_dir_all(&dir).unwrap();
        fs::write(home.join("precious"), "precious").unwrap();
        fs::write(dir.join("bindings.lua"), "-- mine").unwrap();
        std::os::unix::fs::symlink(home.join("precious"), dir.join("bindings.lua.bak.fjodr0"))
            .unwrap();
        write(&home, "bind()\n").unwrap();
        write(&home, "other()\n").unwrap();
        let read = |p: &str| fs::read_to_string(home.join(p)).unwrap();
        assert_eq!(read("precious"), "precious");
        assert_eq!(read(".config/hypr/bindings.lua.bak.fjodr1"), "-- mine");
        assert_eq!(
            read(".config/hypr/bindings.lua"),
            format!("-- mine\n{LINE}\n")
        );
        assert_eq!(read(".config/hypr/fjodr.lua"), format!("{MARK}\nother()\n"));
        write(&home, "o.bind(\"ALT + SPACE\", 1)\n").unwrap();
        assert_eq!(current(&home).as_deref(), Some("ALT + SPACE"));
        fs::write(dir.join("fjodr.lua"), "o.bind(\"ALT + F1\", 1)\n").unwrap();
        assert_eq!(current(&home), None);
        fs::write(dir.join("fjodr.lua"), "-- my own\n").unwrap();
        assert!(write(&home, "bind()\n").is_err());
        assert_eq!(read(".config/hypr/fjodr.lua"), "-- my own\n");
        fs::remove_dir_all(home).unwrap();
    }
}
