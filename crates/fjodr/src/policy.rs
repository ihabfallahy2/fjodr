pub use fjodr_ai::secrets::secret_file;
use fjodr_ai::secrets::{SECRET_HOME_PATHS, SECRET_NAMES, secret_place};
use std::path::{Path, PathBuf};

// Names are excluded everywhere, including when a sensitive folder is moved outside home.
const EXCLUDED_NAMES: &[&str] = &[
    "node_modules",
    ".git",
    "__pycache__",
    ".cache",
    ".Trash",
    ".Trash-1000",
    "$RECYCLE.BIN",
    "System Volume Information",
    ".snapshots",
    ".Trash-0",
    ".Trash-1001",
    "RECYCLER",
    "RECYCLED",
    "$Recycle.Bin",
];

const EXCLUDED_HOME_PATHS: &[&str] = &[
    ".local/share/Trash",
    ".local/share/containers",
    ".local/share/docker",
];
const EXCLUDED_ROOT_PATHS: &[&str] = &[
    "/proc",
    "/sys",
    "/dev",
    "/tmp",
    "/efi",
    "/var/tmp",
    "/var/lib/containerd",
    "/var/lib/docker",
    "/var/lib/containers",
    "/var/lib/snapd",
    "/snap",
    "/boot/efi",
];

pub fn scan_options(
    home: &Path,
    root: &Path,
    config: &crate::config::Config,
) -> fjodr_index::ScanOptions {
    let mut paths: Vec<PathBuf> = EXCLUDED_ROOT_PATHS.iter().map(PathBuf::from).collect();
    if root.starts_with("/tmp") {
        paths.retain(|path| path != Path::new("/tmp"));
    }
    paths.extend(
        EXCLUDED_HOME_PATHS
            .iter()
            .chain(SECRET_HOME_PATHS)
            .map(|p| home.join(p)),
    );
    // Keep /run/media available as a separately mounted drive; never scan /run itself.
    if !root.starts_with("/run/media") {
        paths.push(PathBuf::from("/run"));
    }
    let mut names: Vec<_> = EXCLUDED_NAMES
        .iter()
        .chain(SECRET_NAMES)
        .map(|s| (*s).to_owned())
        .collect();
    names.push(format!(".Trash-{}", unsafe { libc::geteuid() }));
    for path in &config.exclusions {
        if path.is_absolute() {
            paths.push(path.clone())
        } else if path.components().count() == 1 {
            names.push(path.to_string_lossy().into_owned())
        } else {
            paths.push(home.join(path))
        }
    }
    paths.push(home.join(".local/state/fjodr"));
    paths.push(home.join(".config/fjodr"));
    if root
        .components()
        .any(|c| names.iter().any(|n| c.as_os_str() == n.as_str()))
    {
        paths.push(root.into())
    }
    fjodr_index::ScanOptions {
        exclude_names: names,
        exclude_paths: paths,
        home: Some(home.to_owned()),
        threads: 1,
    }
}

pub fn allowed(opt: &fjodr_index::ScanOptions, path: &Path, is_dir: bool) -> bool {
    !opt.home
        .as_ref()
        .is_some_and(|home| secret_place(path, home))
        && !opt.exclude_paths.iter().any(|p| path.starts_with(p))
        && !path.components().any(|c| {
            opt.exclude_names
                .iter()
                .any(|n| c.as_os_str() == n.as_str())
        })
        && (is_dir || !secret_file(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_names_are_filtered() {
        use std::os::unix::ffi::OsStrExt;
        assert!(!secret_file(Path::new(std::ffi::OsStr::from_bytes(
            b"file\xff"
        ))));
        assert!(secret_file(Path::new(std::ffi::OsStr::from_bytes(
            b"file\xff.key"
        ))));
        for name in [
            ".env",
            ".env.local",
            "id_ed25519",
            "private.pem",
            "credentials.json",
        ] {
            assert!(secret_file(Path::new(name)), "{name}");
        }
        for name in ["environment.txt", "public.txt", "keyboard.txt"] {
            assert!(!secret_file(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn scan_never_enters_denied_folders() {
        use std::{
            fs,
            sync::atomic::{AtomicU32, Ordering},
        };
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let temp =
            std::env::temp_dir().join(format!("fjodr-policy-{}-{unique}", std::process::id()));
        let root = temp.join("tree");
        fs::create_dir_all(root.join(".ssh")).unwrap();
        fs::create_dir_all(root.join("visible")).unwrap();
        fs::write(root.join(".ssh/private-document"), b"").unwrap();
        fs::write(root.join("visible/public-document"), b"").unwrap();
        let segment = temp.join("index.seg");
        fjodr_index::scan(
            &root,
            &segment,
            &scan_options(&root, &root, &Default::default()),
        )
        .unwrap();
        let index = fjodr_index::Index::open(&segment, &root).unwrap();
        assert!(index.search("private-document", 10).is_empty());
        assert_eq!(index.search("public-document", 10).len(), 1);
        drop(index);
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn external_root_is_not_denied_by_run_exclusion() {
        let options = scan_options(
            Path::new("/home/example"),
            Path::new("/run/media/example/drive"),
            &Default::default(),
        );
        assert!(!options.exclude_paths.contains(&PathBuf::from("/run")));
    }

    #[test]
    fn sensitive_directories_are_excluded() {
        let options = scan_options(
            Path::new("/home/example"),
            Path::new("/"),
            &Default::default(),
        );
        for name in [".ssh", ".gnupg", ".aws", ".kube", ".docker", ".mozilla"] {
            assert!(options.exclude_names.iter().any(|n| n == name));
        }
        assert!(
            options
                .exclude_paths
                .contains(&PathBuf::from("/home/example/.config/chromium"))
        );
    }
}
