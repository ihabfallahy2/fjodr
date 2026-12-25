// STUB: replaced by the desktop implementation.
pub mod apps {
    use std::path::{Path, PathBuf};
    pub struct Apps;
    pub struct AppHit {
        pub id: String,
        pub name: String,
        pub comment: String,
        pub icon: Option<String>,
        pub score: i32,
        pub matches: Vec<(u32, u32)>,
    }
    impl Apps {
        pub fn load(_: &Path) -> Self {
            Self
        }
        pub fn search(&self, _: &str, _: usize) -> Vec<AppHit> {
            vec![]
        }
        pub fn launch(&self, _: &str) -> Result<(), String> {
            Err("applications unavailable".into())
        }
    }
    pub fn watch_dirs(_: &Path) -> Vec<PathBuf> {
        vec![]
    }
}
pub mod actions {
    pub fn run(_: fjodr_proto::Action, _: &std::path::Path, _: bool) -> Result<(), String> {
        Err("actions unavailable".into())
    }
}
pub mod history {
    use std::path::{Path, PathBuf};
    pub enum Key {
        Path(PathBuf),
        App(String),
    }
    pub struct History;
    impl History {
        pub fn open(_: &Path, _: bool) -> Self {
            Self
        }
        pub fn record(&mut self, _: &Key) {}
        pub fn boost(&self, _: &Key) -> i32 {
            0
        }
        pub fn recent(&self, _: usize) -> Vec<Key> {
            vec![]
        }
    }
}
pub mod shortcut {
    pub fn command(_: &[String]) -> i32 {
        eprintln!("shortcut unavailable");
        1
    }
}
