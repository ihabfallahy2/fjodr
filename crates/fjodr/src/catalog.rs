use crate::{
    config::Config,
    desktop::{
        actions,
        apps::Apps,
        history::{History, Key},
    },
    drives::Mount,
    policy,
};
use fjodr_index::{Change, Index, ScanOptions};
use fjodr_proto::{Action, Drive, DriveState, Event, Item, Kind};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

pub struct Volume {
    pub mount: Mount,
    pub segment: PathBuf,
    pub policy: Arc<ScanOptions>,
    pub index: Option<Arc<RwLock<Index>>>,
    pub scanned: Option<i64>,
    pub due: Option<Instant>,
    pub opening: bool,
    pub busy: bool,
    pub dirty: bool,
    /// Not scanned since the service started: changes made while it was off may be missing.
    pub gap: bool,
    pub failures: u32,
    pub changes: Vec<Change>,
    pub generation: u64,
    pub disk: String,
}
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
impl Volume {
    pub fn status(&self) -> Drive {
        Drive {
            root: self.mount.root.to_string_lossy().into_owned(),
            label: self.mount.label.clone(),
            external: self.mount.external,
            state: if self.busy || self.opening {
                DriveState::Scanning
            } else if self.failures > 0 {
                DriveState::Failed
            } else if self.due.is_some_and(|t| t <= Instant::now()) {
                DriveState::Scanning
            } else {
                DriveState::Ready
            },
            files: self.index.as_ref().map_or(0, |i| i.read().unwrap().len()),
            scanned: self.scanned,
        }
    }
}
pub struct Catalog {
    pub home: PathBuf,
    pub config: RwLock<Config>,
    pub volumes: Mutex<Vec<Volume>>,
    pub apps: RwLock<Apps>,
    pub history: Mutex<History>,
}
pub struct Target {
    key: Key,
    dir: bool,
    generation: Option<u64>,
}
pub type Results = HashMap<String, Target>;
fn ranges(text: &str, bytes: Vec<(u32, u32)>) -> Vec<[u32; 2]> {
    bytes
        .into_iter()
        .filter_map(|(a, b)| {
            Some([
                text.get(..a as usize)?.encode_utf16().count() as u32,
                text.get(a as usize..b as usize)?.encode_utf16().count() as u32,
            ])
        })
        .collect()
}
fn subtitle(home: &Path, p: &Path) -> String {
    let dir = p.parent().unwrap_or(p);
    dir.strip_prefix(home).map_or_else(
        |_| dir.to_string_lossy().into_owned(),
        |s| Path::new("~").join(s).to_string_lossy().into_owned(),
    )
}
fn file_item(home: &Path, hit: &fjodr_index::Hit, drive: Option<String>) -> Item {
    let title = hit
        .path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Item {
        id: String::new(),
        kind: if hit.is_dir { Kind::Folder } else { Kind::File },
        subtitle: subtitle(home, &hit.path),
        icon: None,
        matches: ranges(&title, hit.matches.clone()),
        title,
        actions: vec![
            Action::Open,
            Action::Reveal,
            Action::CopyPath,
            Action::CopyFile,
            Action::Terminal,
        ],
        // The first pass of a scan knows names only.
        size: (!hit.is_dir && hit.size != 0).then_some(hit.size),
        modified: (hit.modified != 0).then_some(hit.modified),
        drive,
    }
}
impl Catalog {
    pub fn history(home: &Path, c: &Config) -> History {
        History::open(
            &home.join(".local/state/fjodr/history"),
            c.history.unwrap_or(true),
        )
    }
    pub fn query(&self, id: u64, q: &str, limit: usize, last: &mut Results) -> Event {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let start = Instant::now();
        last.clear();
        let limit = limit.min(100);
        let volumes = self.volumes.lock().unwrap();
        let indexing = volumes
            .iter()
            .any(|v| v.status().state == DriveState::Scanning);
        let sources: Vec<_> = volumes
            .iter()
            .filter_map(|v| {
                Some((
                    v.index.clone()?,
                    v.policy.clone(),
                    v.mount.external.then(|| v.mount.label.clone()),
                    v.generation,
                ))
            })
            .collect();
        drop(volumes);
        let recent = q.trim().is_empty();
        let keys = if recent {
            self.history.lock().unwrap().recent(100)
        } else {
            vec![]
        };
        let mut candidates = vec![];
        if recent {
            let volumes = self.volumes.lock().unwrap();
            for key in &keys {
                match key {
                    Key::Path(p) => {
                        let Some(v) = volumes
                            .iter()
                            .filter(|v| p.starts_with(&v.mount.root))
                            .max_by_key(|v| v.mount.root.as_os_str().len())
                        else {
                            continue;
                        };
                        let Some(index) = &v.index else { continue };
                        let Some(hit) = index.read().unwrap().lookup(p) else {
                            continue;
                        };
                        if !policy::allowed(&v.policy, &hit.path, hit.is_dir) {
                            continue;
                        }
                        let label = v.mount.external.then(|| v.mount.label.clone());
                        candidates.push((
                            hit.score,
                            file_item(&self.home, &hit, label),
                            Target {
                                key: Key::Path(hit.path),
                                dir: hit.is_dir,
                                generation: Some(v.generation),
                            },
                        ));
                    }
                    Key::App(id) => {
                        for hit in self.apps.read().unwrap().search(id, 256) {
                            if hit.id != *id {
                                continue;
                            }
                            candidates.push((
                                hit.score,
                                Item {
                                    id: String::new(),
                                    kind: Kind::App,
                                    subtitle: hit.comment,
                                    icon: hit.icon,
                                    matches: vec![],
                                    title: hit.name,
                                    actions: vec![Action::Open],
                                    size: None,
                                    modified: None,
                                    drive: None,
                                },
                                Target {
                                    key: Key::App(hit.id),
                                    dir: false,
                                    generation: None,
                                },
                            ));
                        }
                    }
                }
                if candidates.len() >= limit {
                    break;
                }
            }
            drop(volumes);
        } else {
            enum Found {
                File(usize, fjodr_index::Hit),
                App(crate::desktop::apps::AppHit),
            }
            let count = limit + 16;
            // One word takes microseconds. Several can take milliseconds on a large drive.
            let search = |i: usize| sources[i].0.read().unwrap().search(q, count);
            let hits: Vec<_> = if q.split_whitespace().nth(1).is_some() {
                std::thread::scope(|scope| {
                    let jobs: Vec<_> = (0..sources.len())
                        .map(|i| scope.spawn(move || search(i)))
                        .collect();
                    jobs.into_iter()
                        .map(|job| job.join().unwrap_or_default())
                        .collect()
                })
            } else {
                (0..sources.len()).map(search).collect()
            };
            let mut found = vec![];
            {
                let history = self.history.lock().unwrap();
                for (i, hits) in hits.into_iter().enumerate() {
                    for hit in hits {
                        let boost = history.boost(&Key::Path(hit.path.clone()));
                        found.push((hit.score.saturating_add(boost), Found::File(i, hit)))
                    }
                }
                for hit in self.apps.read().unwrap().search(q, count) {
                    let boost = history.boost(&Key::App(hit.id.clone()));
                    found.push((hit.score.saturating_add(boost), Found::App(hit)))
                }
            }
            found.sort_by_key(|f| std::cmp::Reverse(f.0));
            for (score, found) in found {
                if candidates.len() == limit {
                    break;
                }
                candidates.push(match found {
                    Found::File(i, hit) => {
                        let (_, opt, label, generation) = &sources[i];
                        if !policy::allowed(opt, &hit.path, hit.is_dir) {
                            continue;
                        }
                        (
                            score,
                            file_item(&self.home, &hit, label.clone()),
                            Target {
                                key: Key::Path(hit.path),
                                dir: hit.is_dir,
                                generation: Some(*generation),
                            },
                        )
                    }
                    Found::App(hit) => (
                        score,
                        Item {
                            id: String::new(),
                            kind: Kind::App,
                            subtitle: hit.comment,
                            icon: hit.icon,
                            matches: ranges(&hit.name, hit.matches),
                            title: hit.name,
                            actions: vec![Action::Open],
                            size: None,
                            modified: None,
                            drive: None,
                        },
                        Target {
                            key: Key::App(hit.id),
                            dir: false,
                            generation: None,
                        },
                    ),
                });
            }
        }
        // A mount or exclusion can change while a search is in progress.
        let volumes = self.volumes.lock().unwrap();
        candidates.retain(|(_, _, target)| {
            target
                .generation
                .is_none_or(|id| volumes.iter().any(|v| v.generation == id))
        });
        drop(volumes);
        let items = candidates
            .into_iter()
            .take(limit)
            .map(|(_, mut item, target)| {
                item.id = NEXT.fetch_add(1, Ordering::Relaxed).to_string();
                last.insert(item.id.clone(), target);
                item
            })
            .collect();
        Event::Results {
            id,
            items,
            micros: start.elapsed().as_micros() as u64,
            indexing,
        }
    }
    fn path<'a>(&self, target: &'a Target) -> Result<&'a Path, String> {
        if let Key::Path(p) = &target.key
            && self.volumes.lock().unwrap().iter().any(|v| {
                Some(v.generation) == target.generation && policy::allowed(&v.policy, p, target.dir)
            })
        {
            return Ok(p);
        }
        Err("invalid or stale path".into())
    }
    pub fn context(&self, last: &Results, ids: Vec<String>) -> Result<Vec<PathBuf>, String> {
        if ids.len() > 100 {
            return Err("too many context items".into());
        }
        ids.into_iter()
            .map(|id| {
                let t = last.get(&id).ok_or("unknown item")?;
                let p = self.path(t)?;
                if t.dir
                    || policy::secret_file(p)
                    || p.canonicalize().as_deref().ok() != Some(p)
                    || !p.is_file()
                {
                    return Err("unsafe context".into());
                }
                Ok(p.to_owned())
            })
            .collect()
    }
    pub fn act(&self, last: &Results, item: String, action: Action) -> Result<(), String> {
        let t = last.get(&item).ok_or("unknown item")?;
        match &t.key {
            Key::App(id) if action == Action::Open => self.apps.read().unwrap().launch(id)?,
            Key::App(_) => return Err("invalid application action".into()),
            Key::Path(_) => actions::run(action, self.path(t)?, t.dir)?,
        }
        self.history.lock().unwrap().record(&t.key);
        Ok(())
    }
}
#[test]
fn utf16() {
    assert_eq!(ranges("🙂mañana", vec![(4, 8)]), [[2, 3]])
}
