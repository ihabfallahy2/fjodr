//! What the agent may do without asking. One function, no I/O beyond path metadata.

use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Confirm,
    Deny,
}

#[derive(Debug, Clone)]
pub struct Ctx {
    pub home: PathBuf,
    pub workdir: PathBuf,
    pub attached: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub enum Op {
    WebSearch,
    Fetch,
    Read(PathBuf),
    List(PathBuf),
    Search { path: PathBuf },
    Command(String),
    Write { path: PathBuf },
    Other,
}

pub fn judge(op: &Op, ctx: &Ctx) -> Verdict {
    match op {
        Op::WebSearch => Verdict::Allow,
        Op::Fetch | Op::Other => Verdict::Confirm,
        Op::Write { path } => {
            if is_secret_path(path, &ctx.home) {
                Verdict::Deny
            } else {
                Verdict::Confirm
            }
        }
        Op::Read(path) | Op::List(path) | Op::Search { path } => judge_path(path, ctx),
        Op::Command(command) => judge_command(command, ctx),
    }
}

pub fn is_secret_path(path: &Path, home: &Path) -> bool {
    let resolved = resolve(path, Path::new("/"));
    if secret_resolved(&resolved, home) {
        return true;
    }
    secret_resolved(path, home)
}

pub fn danger(command_or_detail: &str) -> bool {
    let lower = command_or_detail.to_ascii_lowercase();
    const WORDS: &[&str] = &[
        "sudo", "pkexec", "doas", "rm ", "rm\t", "rmdir", "unlink", "shred", "dd ", "mkfs",
        "wipefs", "fdisk", "parted", "reboot", "shutdown", "poweroff",
    ];
    WORDS.iter().any(|w| lower.contains(w))
        || lower.starts_with("rm")
        || lower.contains("/dev/sd")
        || lower.contains("/dev/nvme")
        || lower.contains("/dev/disk")
}

fn judge_path(path: &Path, ctx: &Ctx) -> Verdict {
    let resolved = resolve(path, &ctx.workdir);
    if is_secret_path(&resolved, &ctx.home) {
        return Verdict::Deny;
    }
    if allowed_read(&resolved, ctx) {
        Verdict::Allow
    } else {
        Verdict::Confirm
    }
}

fn judge_command(command: &str, ctx: &Ctx) -> Verdict {
    if command_touches_secret(command, ctx) {
        return Verdict::Deny;
    }
    if has_shell_meta(command) {
        return Verdict::Confirm;
    }
    let words: Vec<&str> = command.split_whitespace().collect();
    if words.is_empty() {
        return Verdict::Confirm;
    }
    let bin = Path::new(words[0])
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(words[0]);
    match bin {
        "cat" | "head" | "tail" | "nl" | "wc" | "stat" | "file" | "readlink" => {
            paths_from_args(&words[1..], ctx, OpKind::Read)
        }
        "ls" | "dir" => paths_from_args(&words[1..], ctx, OpKind::List),
        "rg" | "grep" | "find" => paths_from_args(&words[1..], ctx, OpKind::Search),
        _ => Verdict::Confirm,
    }
}

enum OpKind {
    Read,
    List,
    Search,
}

fn paths_from_args(args: &[&str], ctx: &Ctx, kind: OpKind) -> Verdict {
    let mut paths = Vec::new();
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg.starts_with('-') {
            if matches!(*arg, "-e" | "-f" | "-g" | "--glob" | "-name" | "-path") {
                skip_next = true;
            }
            continue;
        }
        paths.push(*arg);
    }
    if paths.is_empty() {
        return judge_path(&ctx.workdir, ctx);
    }
    // Search tools take the pattern first, then optional paths.
    let start = match kind {
        OpKind::Search if paths.len() > 1 => 1,
        OpKind::Search => {
            return judge_path(&ctx.workdir, ctx);
        }
        _ => 0,
    };
    let mut worst = Verdict::Allow;
    for p in &paths[start..] {
        let v = judge_path(Path::new(p), ctx);
        worst = stricter(worst, v);
    }
    worst
}

fn stricter(a: Verdict, b: Verdict) -> Verdict {
    match (a, b) {
        (Verdict::Deny, _) | (_, Verdict::Deny) => Verdict::Deny,
        (Verdict::Confirm, _) | (_, Verdict::Confirm) => Verdict::Confirm,
        _ => Verdict::Allow,
    }
}

fn allowed_read(path: &Path, ctx: &Ctx) -> bool {
    if ctx
        .attached
        .iter()
        .any(|a| resolve(a, &ctx.workdir) == path)
    {
        return true;
    }
    let allowed_dirs = [
        PathBuf::from("/usr/share"),
        PathBuf::from("/etc"),
        ctx.home.join(".config/hypr"),
        ctx.home.join(".config/omarchy"),
        ctx.home.join(".agents/skills"),
        PathBuf::from("/usr/share/omarchy/default/agents/skills"),
        ctx.workdir.clone(),
    ];
    allowed_dirs.iter().any(|dir| is_within(path, dir))
}

fn is_within(path: &Path, dir: &Path) -> bool {
    let dir = resolve(dir, Path::new("/"));
    path == dir || path.starts_with(&dir)
}

fn command_touches_secret(command: &str, ctx: &Ctx) -> bool {
    let expanded = command.replace('~', &ctx.home.to_string_lossy());
    for token in expanded.split(|c: char| c.is_whitespace() || "\"'`".contains(c)) {
        if token.is_empty() {
            continue;
        }
        if (token.contains('/') || token.starts_with('.'))
            && is_secret_path(Path::new(token), &ctx.home)
        {
            return true;
        }
        if token == ".env" || token.starts_with(".env.") || token.ends_with("/.env") {
            return true;
        }
    }
    false
}

fn has_shell_meta(command: &str) -> bool {
    command.chars().any(|c| {
        matches!(
            c,
            '|' | '&' | ';' | '$' | '`' | '<' | '>' | '(' | ')' | '\n' | '*' | '?' | '[' | ']'
        )
    })
}

fn secret_resolved(path: &Path, home: &Path) -> bool {
    let home = resolve(home, Path::new("/"));
    let secret_dirs = [
        home.join(".ssh"),
        home.join(".gnupg"),
        home.join(".aws"),
        home.join(".local/share/keyrings"),
        home.join(".password-store"),
        home.join(".mozilla"),
        home.join(".config/google-chrome"),
        home.join(".config/chromium"),
        home.join(".config/BraveSoftware"),
        home.join(".config/microsoft-edge"),
        home.join(".config/vivaldi"),
        home.join(".claude"),
        home.join(".codex"),
    ];
    if secret_dirs.iter().any(|d| is_within(path, d)) {
        // Skill folders under agent homes stay readable only if they are Omarchy skills
        // linked from ~/.agents/skills; the agent homes themselves hold credentials.
        return true;
    }
    if path == home.join(".claude.json") {
        return true;
    }
    if (is_within(path, Path::new("/etc/ssl/private")) || is_within(path, Path::new("/etc/ssh")))
        && (path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.contains("key") || n == "shadow" || n == "gshadow")
            || is_within(path, Path::new("/etc/ssl/private")))
    {
        return true;
    }
    if path == Path::new("/etc/shadow") || path == Path::new("/etc/gshadow") {
        return true;
    }
    if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
        if name == ".env" || name.starts_with(".env.") {
            return true;
        }
        const NAMES: &[&str] = &[
            "credentials",
            "credentials.json",
            "auth.json",
            "id_rsa",
            "id_ed25519",
            "id_ecdsa",
            ".netrc",
        ];
        if NAMES.contains(&name) {
            return true;
        }
    }
    false
}

pub fn resolve(path: &Path, cwd: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    let normalized = normalize(&joined);
    if let Ok(real) = normalized.canonicalize() {
        return real;
    }
    if let Some(parent) = normalized.parent()
        && let Ok(real_parent) = parent.canonicalize()
        && let Some(name) = normalized.file_name()
    {
        return real_parent.join(name);
    }
    normalized
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push("/"),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(s) => out.push(s),
        }
    }
    out
}

#[cfg(test)]
mod table {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Tmp(PathBuf);
    impl Tmp {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let p =
                std::env::temp_dir().join(format!("fjodr-ai-policy-{}-{n}", std::process::id()));
            fs::create_dir_all(p.join("home/.ssh")).unwrap();
            fs::create_dir_all(p.join("home/.config/hypr")).unwrap();
            fs::create_dir_all(p.join("home/.agents/skills/omarchy")).unwrap();
            fs::create_dir_all(p.join("work")).unwrap();
            fs::write(p.join("home/.ssh/id_fake"), "fake").unwrap();
            fs::write(p.join("work/note.txt"), "hello").unwrap();
            fs::write(p.join("work/.env"), "TOKEN=fake").unwrap();
            fs::write(p.join("home/.config/hypr/hyprland.conf"), "ok").unwrap();
            fs::write(p.join("outside.txt"), "no").unwrap();
            symlink(p.join("home/.ssh/id_fake"), p.join("work/link-secret")).unwrap();
            Self(p)
        }
        fn ctx(&self) -> Ctx {
            Ctx {
                home: self.0.join("home"),
                workdir: self.0.join("work"),
                attached: vec![],
            }
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn table() {
        let tmp = Tmp::new();
        let mut ctx = tmp.ctx();
        let work = ctx.workdir.clone();
        let home = ctx.home.clone();
        let cases: Vec<(Op, Verdict)> = vec![
            (Op::WebSearch, Verdict::Allow),
            (Op::Fetch, Verdict::Confirm),
            (Op::Read(work.join("note.txt")), Verdict::Allow),
            (
                Op::Read(PathBuf::from("/usr/share/omarchy")),
                Verdict::Allow,
            ),
            (
                Op::Read(home.join(".config/hypr/hyprland.conf")),
                Verdict::Allow,
            ),
            (Op::Read(home.join(".ssh/id_fake")), Verdict::Deny),
            (Op::Read(work.join(".env")), Verdict::Deny),
            (Op::Read(work.join("link-secret")), Verdict::Deny),
            (Op::Read(work.join("../outside.txt")), Verdict::Confirm),
            (Op::List(work.clone()), Verdict::Allow),
            (Op::Search { path: work.clone() }, Verdict::Allow),
            (
                Op::Write {
                    path: work.join("x"),
                },
                Verdict::Confirm,
            ),
            (Op::Command("cat note.txt".into()), Verdict::Allow),
            (Op::Command("ls".into()), Verdict::Allow),
            (Op::Command("cat ../outside.txt".into()), Verdict::Confirm),
            (Op::Command("cat ~/.ssh/id_fake".into()), Verdict::Deny),
            (
                Op::Command("/usr/bin/fjodr find notes".into()),
                Verdict::Confirm,
            ),
            (Op::Command("cat note.txt | wc".into()), Verdict::Confirm),
            (Op::Command("echo hi".into()), Verdict::Confirm),
            (Op::Other, Verdict::Confirm),
        ];
        for (op, want) in cases {
            assert_eq!(judge(&op, &ctx), want, "{op:?}");
        }
        ctx.attached.push(tmp.0.join("outside.txt"));
        assert_eq!(
            judge(&Op::Read(tmp.0.join("outside.txt")), &ctx),
            Verdict::Allow
        );
        ctx.attached.push(home.join(".ssh/id_fake"));
        assert_eq!(
            judge(&Op::Read(home.join(".ssh/id_fake")), &ctx),
            Verdict::Deny
        );
    }

    #[test]
    fn danger_words() {
        assert!(danger("pkexec pacman -S foo"));
        assert!(danger("rm -rf /tmp/x"));
        assert!(!danger("cat note.txt"));
    }
}
