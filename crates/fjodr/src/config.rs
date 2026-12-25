use fjodr_proto::Agent;
use serde::Deserialize;
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub roots: Vec<PathBuf>,
    #[serde(alias = "exclude")]
    pub exclusions: Vec<PathBuf>,
    #[serde(alias = "network_drives")]
    pub network: bool,
    pub watch_budget: Option<usize>,
    pub agent: Option<Agent>,
    pub claude_model: Option<String>,
    pub codex_model: Option<String>,
    pub history: Option<bool>,
    #[serde(flatten)]
    unknown: std::collections::BTreeMap<String, toml::Value>,
}
pub fn file(home: &Path) -> PathBuf {
    home.join(".config/fjodr/config.toml")
}
impl Config {
    pub fn load(home: &Path) -> io::Result<Self> {
        let text = match fs::read_to_string(file(home)) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let mut config: Self =
            toml::from_str(&text).map_err(|_| io::Error::other("invalid config.toml"))?;
        if let Some(toml::Value::Table(mut models)) = config.unknown.remove("models") {
            for (name, dest) in [
                ("claude", &mut config.claude_model),
                ("codex", &mut config.codex_model),
            ] {
                if let Some(model) = models.remove(name) {
                    *dest = Some(
                        model
                            .as_str()
                            .ok_or_else(|| io::Error::other("expected a model name"))?
                            .to_owned(),
                    );
                }
            }
            for key in models.keys() {
                eprintln!("unknown model key {key:?}")
            }
        }
        for key in config.unknown.keys() {
            eprintln!("unknown config key {key:?}")
        }
        for p in config.roots.iter_mut().chain(&mut config.exclusions) {
            if let Ok(rel) = p.strip_prefix("~") {
                *p = home.join(rel)
            }
            if p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(io::Error::other("invalid parent path"));
            }
        }
        if config.roots.iter().any(|p| !p.is_absolute()) {
            return Err(io::Error::other("roots must be absolute"));
        }
        Ok(config)
    }
}
pub fn private(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let m = dir.symlink_metadata()?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::other("unsafe private directory"));
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}
