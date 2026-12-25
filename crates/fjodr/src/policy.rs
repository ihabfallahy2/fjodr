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
    ".ssh",
    ".gnupg",
    ".aws",
    ".kube",
    ".docker",
    ".pki",
    ".password-store",
    "keyrings",
    "Keychains",
    ".mozilla",
    ".librewolf",
    ".zen",
    ".codex",
    ".claude",
    ".gemini",
    ".local-credentials",
    ".azure",
    ".gcloud",
    ".op",
    ".bitwarden",
    ".firefox",
    ".Trash-0",
    ".Trash-1001",
    "RECYCLER",
    "RECYCLED",
    "$Recycle.Bin",
    ".gpg",
    ".keepass",
    ".configstore",
    ".copilot",
    ".cursor",
    ".windsurf",
    ".thunderbird",
    ".tor-browser",
    "google-chrome",
    "google-chrome-beta",
    "chromium",
    "BraveSoftware",
    "microsoft-edge",
    "1Password",
    "Bitwarden",
    "org.mozilla.firefox",
    "com.google.Chrome",
    "com.brave.Browser",
    "org.chromium.Chromium",
    ".claude.json",
    ".opencode",
    ".aider",
    ".vault",
    ".sops",
    ".secrets",
    ".auth",
    ".keychain",
    ".ssh-agent",
];

const EXCLUDED_HOME_PATHS: &[&str] = &[
    ".config/google-chrome",
    ".config/chromium",
    ".config/BraveSoftware",
    ".config/microsoft-edge",
    ".config/Code/User/globalStorage",
    ".local/share/opencode",
    ".config/opencode",
    ".config/amp",
    ".local/share/amp",
    ".config/age",
    ".local/share/keyrings",
    ".local/share/flatpak/app/org.mozilla.firefox",
    ".local/share/Trash",
    ".local/share/containers",
    ".local/share/docker",
    ".config/gh",
    ".config/glab-cli",
    ".config/gcloud",
    ".config/op",
    ".config/vivaldi",
    ".config/opera",
    ".config/1Password",
    ".config/Bitwarden",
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
    paths.extend(EXCLUDED_HOME_PATHS.iter().map(|p| home.join(p)));
    // Keep /run/media available as a separately mounted drive; never scan /run itself.
    if !root.starts_with("/run/media") {
        paths.push(PathBuf::from("/run"));
    }
    let mut names: Vec<_> = EXCLUDED_NAMES.iter().map(|s| (*s).to_owned()).collect();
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

/// Results and action contexts must both pass this check.
pub fn secret_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    name == ".env"
        || name.starts_with(".env.")
        || [
            "credentials.",
            "credential.",
            "secrets.",
            "token.",
            "tokens.",
            "auth.json",
            "secret.yaml",
            "secret.toml",
            "id_ecdsa.",
            "id_dsa.",
            "client_secret",
            "service-account.",
            "application_default_credentials.",
            "private_key.",
            "id_rsa.",
            "id_ed25519.",
        ]
        .iter()
        .any(|p| name.starts_with(p))
        || matches!(
            name.as_str(),
            ".git-credentials"
                | ".dockercfg"
                | ".bash_history"
                | ".zsh_history"
                | ".python_history"
                | "access_token"
                | "refresh_token"
                | ".credentials"
                | "kubeconfig"
                | "private_key"
                | ".envrc"
                | ".authinfo"
                | "tokens"
                | "id_ed25519_sk"
                | "id_ecdsa_sk"
        )
        || matches!(
            name.as_str(),
            "id_rsa"
                | "id_dsa"
                | "id_ecdsa"
                | "id_ed25519"
                | "credentials"
                | "credentials.json"
                | "credential.json"
                | "secrets.json"
                | "secret.json"
                | "authorized_keys"
                | "known_hosts"
                | ".netrc"
                | ".npmrc"
                | ".pypirc"
                | "token"
                | "token.json"
        )
        || [
            ".pem",
            ".key",
            ".p12",
            ".pfx",
            ".keystore",
            ".ppk",
            ".kdbx",
            ".jks",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

pub fn allowed(opt: &fjodr_index::ScanOptions, path: &Path, is_dir: bool) -> bool {
    !opt.exclude_paths.iter().any(|p| path.starts_with(p))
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
            time::{SystemTime, UNIX_EPOCH},
        };
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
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
