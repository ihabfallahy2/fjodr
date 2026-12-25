use crate::secrets::{secret_file, secret_place};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub path: PathBuf,
    dev: u64,
    ino: u64,
}

impl Attachment {
    pub fn pin(path: &Path, home: &Path) -> Option<Self> {
        let real = resolve(path, home, false)?;
        if real != path || real.to_str().is_none() {
            return None;
        }
        let m = real.symlink_metadata().ok()?;
        m.is_file().then_some(Self {
            path: real,
            dev: m.dev(),
            ino: m.ino(),
        })
    }
    pub fn valid(&self, home: &Path) -> bool {
        Self::pin(&self.path, home).as_ref() == Some(self)
    }
}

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
    pub attached: Vec<Attachment>,
}

#[derive(Debug, Clone)]
pub enum Op {
    Read(PathBuf),
    Search(PathBuf),
    Command,
    Write(Vec<PathBuf>),
    Other,
    Invalid,
}

fn resolve(path: &Path, home: &Path, write: bool) -> Option<PathBuf> {
    let secret = |p: &Path| secret_file(p) || secret_place(p, home);
    if !path.is_absolute() || secret(path) {
        return None;
    }
    // The kernel must follow symlinks before interpreting any subsequent "..".
    let real = match path.canonicalize() {
        Ok(p) => p,
        Err(_) if write => new_target(path)?,
        Err(_) => return None,
    };
    (!secret(&real)).then_some(real)
}

pub fn judge(op: &Op, ctx: &Ctx) -> Verdict {
    use Verdict::*;
    let target = |p: &Path, write| resolve(&ctx.workdir.join(p), &ctx.home, write);
    match op {
        Op::Invalid => Deny,
        Op::Command | Op::Other => Confirm,
        Op::Write(paths)
            if !paths.is_empty() && paths.iter().all(|p| target(p, true).is_some()) =>
        {
            Confirm
        }
        Op::Search(p) if target(p, false).is_some() => Confirm,
        Op::Write(_) | Op::Search(_) => Deny,
        Op::Read(p) => {
            let Some(real) = target(p, false) else {
                return Deny;
            };
            if !real.is_file() {
                return Deny;
            }
            if let Some(a) = ctx
                .attached
                .iter()
                .find(|a| a.path == ctx.workdir.join(p) || a.path == real)
            {
                return if a.valid(&ctx.home) { Allow } else { Deny };
            }
            if [
                PathBuf::from("/usr/share"),
                PathBuf::from("/etc"),
                ctx.home.join(".config/hypr"),
                ctx.home.join(".config/omarchy"),
                ctx.home.join(".agents/skills"),
                ctx.workdir.clone(),
            ]
            .iter()
            .any(|dir| dir.canonicalize().is_ok_and(|base| real.starts_with(base)))
            {
                Allow
            } else {
                Confirm
            }
        }
    }
}

pub fn danger(command_or_detail: &str) -> bool {
    let lower = command_or_detail.to_ascii_lowercase();
    const WORDS: &[&str] = &[
        "sudo",
        "pkexec",
        "run0",
        "systemd-run",
        "doas",
        "rm ",
        "rm\t",
        "rmdir",
        "unlink",
        "shred",
        "dd ",
        "mkfs",
        "wipefs",
        "fdisk",
        "parted",
        "reboot",
        "shutdown",
        "poweroff",
    ];
    WORDS.iter().any(|w| lower.contains(w))
        || names_secret(command_or_detail)
        || lower.starts_with("rm")
        || lower.contains("/dev/sd")
        || lower.contains("/dev/nvme")
        || lower.contains("/dev/disk")
}

/// The user may still approve it, but must see that it touches a place with secrets.
fn names_secret(text: &str) -> bool {
    text.split(|c: char| c.is_whitespace() || "'\"`;|&<>()={},:".contains(c))
        .filter(|word| !word.is_empty())
        .any(|word| {
            let path = Path::new(word);
            secret_file(path) || secret_place(path, Path::new("~"))
        })
}

/// Where a file that does not exist yet would be: its folders may be missing too. A link to nowhere
/// or a ".." after a missing folder says nothing certain about the place.
fn new_target(path: &Path) -> Option<PathBuf> {
    let mut missing = vec![];
    let mut at = path;
    while let Err(e) = at.symlink_metadata() {
        if e.kind() != std::io::ErrorKind::NotFound {
            return None;
        }
        missing.push(at.file_name()?);
        at = at.parent()?;
    }
    let base = at.canonicalize().ok().filter(|p| p.is_dir())?;
    Some(missing.iter().rev().fold(base, |p, name| p.join(name)))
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

        symlink(home.join(".config"), work.join("link")).unwrap();
        fs::write(home.join("outside"), "fake").unwrap();
        symlink(home.join("missing"), work.join("dangling")).unwrap();
        for name in [
            ".ENV",
            "FAKE.PEM",
            "Token.JSON",
            "private.KEY",
            ".KUBE/config",
        ] {
            let path = work.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "fake").unwrap();
            assert_eq!(judge(&Op::Read(path.clone()), &ctx), Verdict::Deny);
            assert_eq!(judge(&Op::Write(vec![path]), &ctx), Verdict::Deny);
        }
        for (name, want) in [
            ("note.txt", Verdict::Allow),
            ("link/../outside", Verdict::Confirm),
            ("link/../.ssh/id_fake", Verdict::Deny),
            ("link-secret", Verdict::Deny),
            (".", Verdict::Deny),
            ("missing", Verdict::Deny),
        ] {
            assert_eq!(judge(&Op::Read(name.into()), &ctx), want);
        }
        for name in [
            "dangling",
            "dangling/new",
            "link/../.ssh/new",
            "link/../.ssh/deep/new",
            "missing/../new",
            "missing/.ssh/new",
            "note.txt/new",
        ] {
            assert_eq!(
                judge(&Op::Write(vec![name.into()]), &ctx),
                Verdict::Deny,
                "{name}"
            );
        }
        for name in ["new", "missing/deep/new"] {
            assert_eq!(
                judge(&Op::Write(vec![name.into()]), &ctx),
                Verdict::Confirm,
                "{name}"
            );
        }
        let outside = tmp.0.join("outside.txt");
        ctx.attached.push(Attachment::pin(&outside, &home).unwrap());
        assert_eq!(judge(&Op::Read(outside.clone()), &ctx), Verdict::Allow);
        fs::rename(&outside, home.join("old")).unwrap();
        fs::write(&outside, "replacement").unwrap();
        assert_eq!(judge(&Op::Read(outside), &ctx), Verdict::Deny);
    }

    #[test]
    fn danger_words() {
        assert!(danger("command: base64 <\"/srv/app/.env\""));
        assert!(danger("run0 pacman -Syu"));
        assert!(!danger("command: ls -la /usr/share"));
        assert!(danger("pkexec pacman -S foo"));
        assert!(danger("rm -rf /tmp/x"));
        assert!(!danger("cat note.txt"));
    }
}
