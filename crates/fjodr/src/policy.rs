use std::path::{Path, PathBuf};

// Names are excluded everywhere, including when a sensitive folder is moved outside home.
const EXCLUDED_NAMES: &[&str] = &[
    "node_modules",
    ".git",
    "target",
    "__pycache__",
    ".cache",
    ".Trash",
    ".Trash-1000",
    "$RECYCLE.BIN",
    "System Volume Information",
    ".snapshots",
    "snapshots",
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
    "credentials",
    ".codex",
    ".claude",
    ".gemini",
];

const EXCLUDED_HOME_PATHS: &[&str] = &[
    ".config/google-chrome",
    ".config/chromium",
    ".config/BraveSoftware",
    ".config/microsoft-edge",
    ".config/BraveSoftware/Brave-Browser",
    ".local/share/keyrings",
    ".local/share/flatpak/app/org.mozilla.firefox",
    ".config/1Password",
    ".config/Bitwarden",
];

const EXCLUDED_ROOT_PATHS: &[&str] = &[
    "/proc",
    "/sys",
    "/dev",
    "/tmp",
    "/var/lib/docker",
    "/var/lib/containers",
    "/var/lib/snapd",
    "/snap",
    "/boot/efi",
];

pub fn scan_options(home: &Path, root: &Path) -> fjodr_index::ScanOptions {
    let mut paths: Vec<PathBuf> = EXCLUDED_ROOT_PATHS.iter().map(PathBuf::from).collect();
    if root.starts_with("/tmp") {
        paths.retain(|path| path != Path::new("/tmp"));
    }
    paths.extend(EXCLUDED_HOME_PATHS.iter().map(|p| home.join(p)));
    // Keep /run/media available as a separately mounted drive; never scan /run itself.
    if !root.starts_with("/run/media") {
        paths.push(PathBuf::from("/run"));
    }
    fjodr_index::ScanOptions {
        exclude_names: EXCLUDED_NAMES.iter().map(|s| (*s).to_owned()).collect(),
        exclude_paths: paths,
        home: Some(home.to_owned()),
        threads: 1,
    }
}

/// Results and action contexts must both pass this check.
#[allow(dead_code)]
pub fn secret_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        // A non-UTF-8 name may conceal a secret suffix; do not expose it.
        return true;
    };
    let name = name.to_ascii_lowercase();
    name == ".env"
        || name.starts_with(".env.")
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
        || [".pem", ".key", ".p12", ".pfx", ".keystore"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_names_are_filtered() {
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
        fjodr_index::scan(&root, &segment, &scan_options(&root, &root)).unwrap();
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
        );
        assert!(!options.exclude_paths.contains(&PathBuf::from("/run")));
    }

    #[test]
    fn sensitive_directories_are_excluded() {
        let options = scan_options(Path::new("/home/example"), Path::new("/"));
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
