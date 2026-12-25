use fjodr_ai::ModelSet;
use fjodr_proto::Agent;
use serde::Deserialize;
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub roots: Vec<PathBuf>,
    pub exclusions: Vec<PathBuf>,
    pub network: bool,
    pub watch_budget: Option<usize>,
    pub agent: Option<Agent>,
    pub claude: ModelSet,
    pub codex: ModelSet,
    pub history: Option<bool>,
    pub project_folder: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            exclusions: Vec::new(),
            network: false,
            watch_budget: None,
            agent: None,
            claude: ModelSet::claude_defaults(),
            codex: ModelSet::codex_defaults(),
            history: None,
            project_folder: None,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Raw {
    roots: Vec<PathBuf>,
    #[serde(alias = "exclude")]
    exclusions: Vec<PathBuf>,
    #[serde(alias = "network_drives")]
    network: bool,
    watch_budget: Option<usize>,
    agent: Option<Agent>,
    history: Option<bool>,
    project_folder: Option<PathBuf>,
    models: Option<toml::Value>,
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
        let raw: Raw =
            toml::from_str(&text).map_err(|_| io::Error::other("invalid config.toml"))?;
        let mut config = Self {
            roots: raw.roots,
            exclusions: raw.exclusions,
            network: raw.network,
            watch_budget: raw.watch_budget,
            agent: raw.agent,
            history: raw.history,
            project_folder: raw.project_folder,
            ..Self::default()
        };
        if let Some(models) = raw.models {
            parse_models(&models, &mut config)?;
        }
        for key in raw.unknown.keys() {
            eprintln!("unknown config key {key:?}")
        }
        for p in config
            .roots
            .iter_mut()
            .chain(&mut config.exclusions)
            .chain(config.project_folder.iter_mut())
        {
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
        if config
            .project_folder
            .as_ref()
            .is_some_and(|p| !p.is_absolute())
        {
            return Err(io::Error::other("project_folder must be absolute"));
        }
        Ok(config)
    }
}

fn parse_models(models: &toml::Value, config: &mut Config) -> io::Result<()> {
    let Some(table) = models.as_table() else {
        return Err(io::Error::other("expected a model name"));
    };
    for (name, dest) in [("claude", &mut config.claude), ("codex", &mut config.codex)] {
        let Some(value) = table.get(name) else {
            continue;
        };
        if let Some(model) = value.as_str() {
            dest.fixed = Some(model.to_owned());
            continue;
        }
        let Some(tiers) = value.as_table() else {
            return Err(io::Error::other("expected a model name"));
        };
        for (key, slot) in [
            ("light", &mut dest.light),
            ("standard", &mut dest.standard),
            ("strong", &mut dest.strong),
        ] {
            if let Some(model) = tiers.get(key) {
                *slot = model
                    .as_str()
                    .ok_or_else(|| io::Error::other("expected a model name"))?
                    .to_owned();
            }
        }
        for key in tiers.keys() {
            if !matches!(key.as_str(), "light" | "standard" | "strong") {
                eprintln!("unknown model key {key:?}")
            }
        }
    }
    for key in table.keys() {
        if !matches!(key.as_str(), "claude" | "codex") {
            eprintln!("unknown model key {key:?}")
        }
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn load_text(text: &str) -> Config {
        let home = std::env::temp_dir().join(format!("fjodr-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join(".config/fjodr")).unwrap();
        fs::write(file(&home), text).unwrap();
        let config = Config::load(&home).unwrap();
        let _ = fs::remove_dir_all(&home);
        config
    }

    #[test]
    fn old_fixed_model_and_new_tiers() {
        let old = load_text("[models]\nclaude = \"one\"\ncodex = \"two\"\n");
        assert_eq!(old.claude.fixed.as_deref(), Some("one"));
        assert_eq!(old.codex.fixed.as_deref(), Some("two"));
        let new = load_text(
            "project_folder = \"/tmp/p\"\n[models.claude]\nlight = \"h\"\nstandard = \"s\"\nstrong = \"o\"\n",
        );
        assert_eq!(new.claude.light, "h");
        assert_eq!(new.claude.standard, "s");
        assert_eq!(new.claude.strong, "o");
        assert!(new.claude.fixed.is_none());
        assert_eq!(new.codex.light, "gpt-6-luna");
        assert_eq!(new.project_folder.as_deref(), Some(Path::new("/tmp/p")));
    }
}
