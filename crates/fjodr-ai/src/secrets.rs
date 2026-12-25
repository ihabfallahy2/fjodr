use std::path::Path;
pub const SECRET_NAMES: &[&str] = &[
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
pub const SECRET_HOME_PATHS: &[&str] = &[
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
    ".config/gh",
    ".config/glab-cli",
    ".config/gcloud",
    ".config/op",
    ".config/vivaldi",
    ".config/opera",
    ".config/1Password",
    ".config/Bitwarden",
];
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

pub fn secret_place(path: &Path, home: &Path) -> bool {
    if path.components().any(|c| {
        SECRET_NAMES.iter().any(|name| {
            c.as_os_str()
                .as_encoded_bytes()
                .eq_ignore_ascii_case(name.as_bytes())
        })
    }) {
        return true;
    }
    let lower = path.to_string_lossy().to_ascii_lowercase();
    let path = Path::new(&lower);
    path.starts_with("/etc/ssl/private")
        || path == Path::new("/etc/shadow")
        || path == Path::new("/etc/gshadow")
        || (path.starts_with("/etc/ssh") && lower.contains("key"))
        || path
            .strip_prefix(home.to_string_lossy().to_ascii_lowercase())
            .is_ok_and(|rel| {
                SECRET_HOME_PATHS
                    .iter()
                    .any(|p| rel.starts_with(p.to_ascii_lowercase()))
            })
}
