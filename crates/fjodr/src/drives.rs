use crate::config::Config;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub root: PathBuf,
    pub label: String,
    pub external: bool,
    pub id: String,
    pub instance: String,
}
/// File system type and source of a mounted folder.
fn mounted(root: &Path) -> Option<(Vec<u8>, PathBuf)> {
    let info = fs::read(source()).ok()?;
    info.split(|b| *b == b'\n').rev().find_map(|line| {
        let mut fields = line.split(|b| *b == b' ');
        let mounted = fields.nth(4).is_some_and(|p| path(p) == root);
        let mut fields = fields.skip_while(|f| *f != b"-").skip(1);
        let (kind, source) = (fields.next()?, fields.next()?);
        mounted.then(|| (kind.to_vec(), path(source)))
    })
}
fn sys_block(device: &Path) -> Option<PathBuf> {
    fs::canonicalize(Path::new("/sys/class/block").join(device.file_name()?)).ok()
}
fn parent_disk(sys: &Path) -> PathBuf {
    let mut current = sys.to_path_buf();
    for _ in 0..8 {
        if let Ok(entries) = fs::read_dir(current.join("slaves")) {
            let mut slaves: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            slaves.sort();
            if let Some(slave) = slaves.first()
                && let Ok(next) = fs::canonicalize(slave)
            {
                current = next;
                continue;
            }
        }
        if current.join("partition").exists()
            && let Some(parent) = current.parent()
        {
            current = parent.to_path_buf();
            continue;
        }
        break;
    }
    current
}
/// Physical disk that holds `root`. Device mapper and partitions resolve to the parent.
/// Unknown devices form their own group, named after the mount.
pub fn disk_id(root: &Path) -> String {
    let resolved = mounted(root)
        .map(|m| m.1)
        .and_then(|source| fs::canonicalize(source).ok())
        .and_then(|device| sys_block(&device))
        .map(|sys| parent_disk(&sys));
    resolved
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| format!("unknown:{}", root.display()))
}
pub fn rotational(root: &Path) -> bool {
    let spinning = || {
        let source = mounted(root)?.1;
        let device = fs::canonicalize(source).ok()?;
        let sys = sys_block(&device)?;
        let disk = parent_disk(&sys);
        [disk.as_path(), sys.as_path(), sys.parent()?]
            .iter()
            .find_map(|p| fs::read_to_string(p.join("queue/rotational")).ok())
            .map(|s| s.trim() == "1")
    };
    spinning().unwrap_or(true)
}
/// Several threads help a lot on solid state drives and make a spinning one slower.
/// Names this mount, and no other one until the next start of the computer. None on a kernel that
/// cannot tell (before 6.8).
pub fn mounted_since(root: &Path) -> Option<String> {
    const STATX_MNT_ID_UNIQUE: u32 = 0x4000;
    use std::os::unix::ffi::OsStrExt;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let path = std::ffi::CString::new(root.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statx = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::statx(
            libc::AT_FDCWD,
            path.as_ptr(),
            0,
            STATX_MNT_ID_UNIQUE,
            &mut st,
        )
    };
    (result == 0 && st.stx_mask & STATX_MNT_ID_UNIQUE != 0)
        .then(|| format!("{} {}", boot.trim(), st.stx_mnt_id))
}
/// How long the sizes and dates of a `slow_stat` drive may be reused. Names are always read again, and
/// changes made on this computer arrive by themselves: only another computer can make them wrong.
pub const FULL_READ: std::time::Duration = std::time::Duration::from_secs(30 * 86400);
/// Whether `path` was written less than `limit` ago.
pub fn recent(path: &Path, limit: std::time::Duration) -> bool {
    let written = path.metadata().and_then(|m| m.modified());
    written.is_ok_and(|t| t.elapsed().is_ok_and(|age| age < limit))
}
/// Linux finds a name in an exFAT folder by reading it from the start, under one lock for the whole
/// drive. More threads only wait for each other there, with the processor busy.
pub fn slow_stat(root: &Path) -> bool {
    mounted(root).is_some_and(|(kind, _)| kind == b"exfat")
}
pub fn scan_threads(root: &Path) -> usize {
    if rotational(root) || slow_stat(root) {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 6))
}
pub fn hash(key: impl Hash) -> String {
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    format!("{:016x}", h.finish())
}
fn path(raw: &[u8]) -> PathBuf {
    let mut bytes = vec![];
    let mut s = raw;
    while !s.is_empty() {
        if s[0] == b'\\'
            && s.len() >= 4
            && s[1] <= b'3'
            && s[1..4].iter().all(|c| (b'0'..=b'7').contains(c))
        {
            bytes.push((s[1] - 48) * 64 + (s[2] - 48) * 8 + s[3] - 48);
            s = &s[4..]
        } else {
            bytes.push(s[0]);
            s = &s[1..]
        }
    }
    Path::new(OsStr::from_bytes(&bytes)).to_owned()
}
pub fn source() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(p) = std::env::var_os("FJODR_TEST_MOUNTINFO") {
        return p.into();
    }
    "/proc/self/mountinfo".into()
}
pub fn list(c: &Config) -> io::Result<Vec<Mount>> {
    if !c.roots.is_empty() {
        let mut seen = HashSet::new();
        return Ok(c
            .roots
            .iter()
            .filter_map(|p| {
                let m = p.symlink_metadata().ok()?;
                if !m.is_dir() || !seen.insert((m.dev(), m.ino())) {
                    return None;
                }
                Some(mount(p.clone(), hash((p, m.dev(), m.ino())), String::new()))
            })
            .collect());
    }
    let mut uuid = HashMap::new();
    for entry in fs::read_dir("/dev/disk/by-uuid")
        .into_iter()
        .flatten()
        .flatten()
    {
        if let Ok(dev) = entry.path().canonicalize() {
            uuid.insert(dev, entry.file_name());
        }
    }
    let mounts = parse(&fs::read(source())?, c.network, &uuid);
    #[cfg(debug_assertions)]
    if std::env::var_os("FJODR_TEST_MOUNTINFO").is_some() {
        return Ok(mounts
            .into_iter()
            .map(|m| Mount {
                external: true,
                ..m
            })
            .collect());
    }
    Ok(mounts)
}
fn mount(root: PathBuf, id: String, instance: String) -> Mount {
    let external = ["/run/media", "/media", "/mnt"]
        .iter()
        .any(|prefix| root.starts_with(prefix));
    let label = root
        .file_name()
        .unwrap_or(OsStr::new("/"))
        .to_string_lossy()
        .into_owned();
    Mount {
        root,
        label,
        external,
        id,
        instance,
    }
}
fn parse(raw: &[u8], network: bool, uuid: &HashMap<PathBuf, std::ffi::OsString>) -> Vec<Mount> {
    let mut rows = vec![];
    for line in raw.split(|b| *b == 10) {
        let f: Vec<_> = line.split(|b| *b == 32).collect();
        let Some(i) = f.iter().position(|v| *v == b"-") else {
            continue;
        };
        if i < 6 || i + 3 >= f.len() {
            continue;
        }
        let fs = f[i + 1];
        let dev = path(f[i + 2]);
        let root = path(f[4]);
        let sub = path(f[3]);
        let local = matches!(
            fs,
            b"ext2"
                | b"ext3"
                | b"ext4"
                | b"xfs"
                | b"btrfs"
                | b"zfs"
                | b"f2fs"
                | b"vfat"
                | b"exfat"
                | b"ntfs"
                | b"ntfs3"
                | b"hfsplus"
                | b"bcachefs"
                | b"iso9660"
                | b"udf"
        ) || (fs == b"fuseblk" && dev.starts_with("/dev"));
        if !(local || network && matches!(fs, b"nfs" | b"nfs4" | b"cifs" | b"smb3" | b"fuse.sshfs"))
            || [
                "/efi",
                "/boot/efi",
                "/proc",
                "/sys",
                "/dev",
                "/var/lib/docker",
                "/var/lib/containers",
            ]
            .iter()
            .any(|p| root.starts_with(p))
            || root.starts_with("/tmp") && source().starts_with("/proc")
            || root.starts_with("/run") && !root.starts_with("/run/media")
            || root == Path::new("/boot") && fs == b"vfat"
        {
            continue;
        }
        let volume = uuid
            .get(&dev)
            .map(|p| p.as_os_str())
            .unwrap_or(dev.as_os_str());
        let subid = f[i + 3]
            .split(|v| *v == 44)
            .find(|v| v.starts_with(b"subvolid="));
        let id = hash((
            fs,
            volume,
            subid,
            if subid.is_none() { Some(&sub) } else { None },
        ));
        rows.push((
            f[2],
            sub,
            mount(root, id, String::from_utf8_lossy(f[0]).into_owned()),
        ));
    }
    rows.sort_by_key(|(_, sub, m)| (sub.components().count(), m.root.components().count()));
    let mut result: Vec<(&[u8], PathBuf, Mount)> = vec![];
    for (device, sub, m) in rows {
        if !result.iter().any(|(d, s, v)| {
            v.id == m.id || v.root == m.root || (*d == device && sub.starts_with(s))
        }) {
            result.push((device, sub, m))
        }
    }
    result.into_iter().map(|(_, _, m)| m).collect()
}
#[test]
fn mount_selection() {
    let mounts = parse(
        br"1 0 0:1 /@ / rw - btrfs disk rw,subvolid=1
2 0 0:2 /@home /home rw - btrfs disk rw,subvolid=2
3 0 0:2 /@home/a /bind rw - btrfs disk rw,subvolid=2
4 0 0:3 / /run/media/test/My\040Disk rw - exfat other rw
5 0 0:4 / /net rw - nfs remote rw
6 0 0:5 / /overlay rw - overlay overlay rw
",
        false,
        &HashMap::new(),
    );
    assert_eq!(mounts.len(), 3);
    assert!(mounts.iter().any(|m| m.external && m.label == "My Disk"));
}

#[test]
fn a_full_read_expires() {
    use std::time::{Duration, SystemTime};
    let path = std::env::temp_dir().join(format!("fjodr-full-{}", std::process::id()));
    assert!(!recent(&path, FULL_READ), "never read");
    fs::write(&path, b"").unwrap();
    assert!(recent(&path, FULL_READ));
    let file = fs::File::options().write(true).open(&path).unwrap();
    for wrong in [
        SystemTime::now() - FULL_READ,
        SystemTime::now() + Duration::from_secs(3600),
    ] {
        file.set_modified(wrong).unwrap();
        assert!(!recent(&path, FULL_READ));
    }
    fs::remove_file(path).unwrap();
}
