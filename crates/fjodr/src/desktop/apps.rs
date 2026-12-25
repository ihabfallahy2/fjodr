use std::{
    collections::{HashMap, HashSet},
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

#[derive(Clone, Debug)]
pub struct AppHit {
    pub id: String,
    pub name: String,
    pub comment: String,
    pub icon: Option<String>,
    pub score: i32,
    pub matches: Vec<(u32, u32)>,
}
#[derive(Clone)]
struct App {
    id: String,
    name: String,
    base_name: String,
    comment: String,
    keywords: String,
    icon: Option<String>,
    exec: String,
    file: PathBuf,
    terminal: bool,
}
pub struct Apps {
    apps: Vec<App>,
}
fn fold(s: &str) -> String {
    s.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}
fn executable(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let good = |p: &Path| {
        fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if name.contains('/') {
        return good(Path::new(name));
    }
    env::var_os("PATH")
        .map(|p| env::split_paths(&p).any(|p| good(&p.join(name))))
        .unwrap_or(false)
}
pub fn watch_dirs(home: &Path) -> Vec<PathBuf> {
    let user = env::var_os("XDG_DATA_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    let system = env::var_os("XDG_DATA_DIRS")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    std::iter::once(user)
        .chain(env::split_paths(&system))
        .map(|d| d.join("applications"))
        .collect()
}
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(x) => {
                    out.push('\\');
                    out.push(x)
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c)
        }
    }
    out
}
fn locales() -> Vec<String> {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|k| env::var(k).ok().filter(|s| !s.is_empty()))
        .unwrap_or_default();
    let locale = locale.split('.').next().unwrap_or("");
    let mut variants = vec![locale.to_owned()];
    if let Some((lang, _)) = locale.split_once('_') {
        variants.push(lang.to_owned());
    }
    variants
}
fn parse(file: &Path, id: String, locale: &[String], desktop: &[String]) -> Option<App> {
    let text = fs::read_to_string(file).ok()?;
    let mut section = false;
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            section = line == "[Desktop Entry]";
            continue;
        }
        if section && let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }
    let get = |key: &str| map.get(key).map(|s| unescape(s));
    if get("Type").as_deref() != Some("Application")
        || get("Hidden").as_deref() == Some("true")
        || get("NoDisplay").as_deref() == Some("true")
    {
        return None;
    }
    if let Some(only) = get("OnlyShowIn")
        && !only.split(';').any(|s| desktop.iter().any(|d| d == s))
    {
        return None;
    }
    if let Some(not) = get("NotShowIn")
        && not.split(';').any(|s| desktop.iter().any(|d| d == s))
    {
        return None;
    }
    if let Some(try_exec) = get("TryExec")
        && !executable(&try_exec)
    {
        return None;
    }
    let base_name = get("Name")?;
    let name = locale
        .iter()
        .find_map(|l| get(&format!("Name[{l}]")))
        .unwrap_or_else(|| base_name.clone());
    let comment = locale
        .iter()
        .find_map(|l| get(&format!("Comment[{l}]")))
        .or_else(|| get("Comment"))
        .unwrap_or_default();
    let keywords = locale
        .iter()
        .find_map(|l| get(&format!("Keywords[{l}]")))
        .or_else(|| get("Keywords"))
        .unwrap_or_default();
    let exec = map.get("Exec")?.clone();
    if tokenize(&exec).is_err() {
        return None;
    }
    Some(App {
        id,
        name,
        base_name,
        comment,
        keywords,
        icon: get("Icon"),
        exec,
        file: file.into(),
        terminal: get("Terminal").as_deref() == Some("true"),
    })
}
fn collect(
    dir: &Path,
    prefix: &str,
    seen: &mut HashSet<String>,
    apps: &mut Vec<App>,
    locale: &[String],
    desktop: &[String],
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let id = format!("{prefix}{name}");
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            collect(&path, &format!("{id}-"), seen, apps, locale, desktop);
        } else if name.ends_with(".desktop")
            && seen.insert(id.clone())
            && let Some(app) = parse(&path, id, locale, desktop)
        {
            apps.push(app)
        }
    }
}
// Desktop Exec has its own quoting rules; it is never interpreted by a shell.
fn tokenize(s: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' => {
                cur.push(chars.next().ok_or("trailing escape")?);
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    tokens.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            c => {
                cur.push(c);
                started = true;
            }
        }
    }
    if quoted {
        return Err("unclosed quote".into());
    }
    if started {
        tokens.push(cur)
    }
    if tokens.is_empty() {
        return Err("empty Exec".into());
    }
    Ok(tokens)
}
fn argv(app: &App) -> Result<Vec<OsString>, String> {
    let mut result = Vec::new();
    for arg in tokenize(&app.exec)? {
        if arg == "%i" {
            if let Some(icon) = &app.icon {
                result.push("--icon".into());
                result.push(icon.into());
            }
            continue;
        }
        if ["%f", "%F", "%u", "%U"].contains(&arg.as_str()) {
            continue;
        }
        let mut out = OsString::new();
        let mut literal = String::new();
        let mut c = arg.chars();
        while let Some(ch) = c.next() {
            if ch != '%' {
                literal.push(ch);
                continue;
            }
            match c.next().ok_or("incomplete field code")? {
                '%' => literal.push('%'),
                'c' => literal.push_str(&app.name),
                'k' => {
                    out.push(&literal);
                    literal.clear();
                    out.push(&app.file);
                }
                'f' | 'F' | 'u' | 'U' | 'i' => {
                    return Err("field code must be a separate argument".into());
                }
                _ => return Err("unsupported field code".into()),
            }
        }
        out.push(literal);
        result.push(out);
    }
    if result.is_empty() || result[0].is_empty() {
        return Err("empty executable".into());
    }
    if app.terminal {
        result.insert(0, "xdg-terminal-exec".into());
    }
    Ok(result)
}
impl Apps {
    pub fn load(home: &Path) -> Apps {
        let mut apps = Vec::new();
        let mut seen = HashSet::new();
        let locale = locales();
        let desktop = env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .split(':')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        for d in watch_dirs(home) {
            collect(&d, "", &mut seen, &mut apps, &locale, &desktop)
        }
        Apps { apps }
    }
    pub fn search(&self, query: &str, limit: usize) -> Vec<AppHit> {
        let q = fold(query);
        let words: Vec<_> = q.split_whitespace().collect();
        if words.is_empty() {
            return vec![];
        }
        let mut hits = Vec::new();
        for app in &self.apps {
            let name = fold(&app.name);
            let base = fold(&app.base_name);
            let keys = fold(&app.keywords);
            if !words
                .iter()
                .all(|w| name.contains(w) || base.contains(w) || keys.contains(w))
            {
                continue;
            }
            let grade = if name == q {
                4
            } else if name.starts_with(&q) {
                3
            } else if words.iter().any(|w| name.contains(w)) {
                2
            } else {
                1
            };
            let mut ranges = Vec::new();
            for word in &words {
                if let Some(pos) = name.find(word) {
                    let mut start = 0;
                    let mut end = app.name.len();
                    let mut offset = 0;
                    for (i, c) in app.name.char_indices() {
                        let len = fold(&c.to_string()).len();
                        if offset <= pos && pos < offset + len {
                            start = i
                        }
                        if offset < pos + word.len() {
                            end = i + c.len_utf8()
                        }
                        offset += len;
                    }
                    ranges.push((start as u32, end as u32));
                }
            }
            hits.push(AppHit {
                id: app.id.clone(),
                name: app.name.clone(),
                comment: app.comment.clone(),
                icon: app.icon.clone(),
                score: grade * 350_000_000 + 310_000_000,
                matches: ranges,
            });
        }
        hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
        hits.truncate(limit);
        hits
    }
    pub fn launch(&self, id: &str) -> Result<(), String> {
        let app = self.apps.iter().find(|a| a.id == id).ok_or("unknown app")?;
        let args = argv(app)?;
        Command::new("systemd-run")
            .args(["--user", "--quiet", "--collect", "--"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|mut child| {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            })
            .map_err(|e| e.to_string())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_desktop_and_field_codes() {
        let d = std::env::temp_dir().join(format!("fjodr-app-test-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let p = d.join("a.desktop");
        fs::write(&p,"[Desktop Entry]\nType=Application\nName=Coffee\nName[es]=Café\nExec=viewer \"two words\" %c %k %i %F %%\nIcon=coffee\nTerminal=true\nOnlyShowIn=Hyprland;\nKeywords=drink;\n").unwrap();
        let a = parse(&p, "a.desktop".into(), &["es".into()], &["Hyprland".into()]).unwrap();
        let args = argv(&a).unwrap();
        assert_eq!(
            &args[..5],
            &[
                OsString::from("xdg-terminal-exec"),
                "viewer".into(),
                "two words".into(),
                "Café".into(),
                p.clone().into_os_string()
            ]
        );
        assert!(parse(&p, "a".into(), &[], &["Other".into()]).is_none());
        for flag in [
            "Hidden=true",
            "NoDisplay=true",
            "TryExec=/nonexistent-fjodr-test-executable",
        ] {
            fs::write(
                &p,
                format!("[Desktop Entry]\nType=Application\nName=Hidden\nExec=viewer\n{flag}\n"),
            )
            .unwrap();
            assert!(parse(&p, "hidden".into(), &[], &[]).is_none());
        }
        fs::remove_dir_all(d).unwrap();
    }
}
