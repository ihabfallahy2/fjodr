use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
    },
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum Key {
    Path(PathBuf),
    App(String),
}

pub struct History {
    file: PathBuf,
    enabled: bool,
    entries: HashMap<Key, (u64, u64)>,
}

fn encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    s.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| {
            let t = std::str::from_utf8(p).ok()?;
            u8::from_str_radix(t, 16).ok()
        })
        .collect()
}
impl History {
    pub fn open(file: &Path, enabled: bool) -> Self {
        let mut h = Self {
            file: file.into(),
            enabled,
            entries: HashMap::new(),
        };
        if enabled && let Ok(text) = fs::read_to_string(file) {
            for line in text.lines().take(2000) {
                let mut fields = line.split('\t');
                let (Some(kind), Some(bytes), Some(count), Some(time), None) = (
                    fields.next(),
                    fields.next(),
                    fields.next(),
                    fields.next(),
                    fields.next(),
                ) else {
                    continue;
                };
                let (Some(bytes), Ok(count), Ok(time)) =
                    (decode(bytes), count.parse(), time.parse())
                else {
                    continue;
                };
                let key = match kind {
                    "p" => Key::Path(PathBuf::from(std::ffi::OsString::from_vec(bytes))),
                    "a" => match String::from_utf8(bytes) {
                        Ok(s) => Key::App(s),
                        Err(_) => continue,
                    },
                    _ => continue,
                };
                h.entries.insert(key, (count, time));
            }
        }
        h
    }
    pub fn record(&mut self, key: &Key) {
        if !self.enabled {
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(u64::MAX as u128) as u64;
        let value = self.entries.entry(key.clone()).or_default();
        value.0 = value.0.saturating_add(1);
        value.1 = now;
        if self.entries.len() > 2000
            && let Some(old) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.1)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&old);
        }
        let _ = self.save();
    }
    pub fn boost(&self, key: &Key) -> i32 {
        self.entries
            .get(key)
            .map_or(0, |(count, _)| (count.min(&100) * 10) as i32)
    }
    pub fn recent(&self, limit: usize) -> Vec<Key> {
        let mut rows: Vec<_> = self.entries.iter().collect();
        rows.sort_by(|a, b| b.1.1.cmp(&a.1.1).then_with(|| b.1.0.cmp(&a.1.0)));
        rows.into_iter()
            .take(limit)
            .map(|(k, _)| k.clone())
            .collect()
    }
    fn save(&self) -> std::io::Result<()> {
        let parent = self
            .file
            .parent()
            .ok_or_else(|| std::io::Error::other("history has no parent"))?;
        fs::create_dir_all(parent)?;
        let tmp = parent.join(format!(".fjodr-history-{}", std::process::id()));
        let result = (|| {
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            for (key, (count, time)) in &self.entries {
                let (kind, bytes) = match key {
                    Key::Path(p) => ("p", p.as_os_str().as_bytes()),
                    Key::App(s) => ("a", s.as_bytes()),
                };
                writeln!(f, "{kind}\t{}\t{count}\t{time}", encode(bytes))?;
            }
            f.sync_all()?;
            fs::rename(&tmp, &self.file)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_raw_path_and_private_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("fjodr-history-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("history");
        let key = Key::Path(PathBuf::from(std::ffi::OsString::from_vec(
            b"-a \n\xff".to_vec(),
        )));
        let mut h = History::open(&file, true);
        h.record(&key);
        drop(h);
        assert_eq!(History::open(&file, true).recent(1), vec![key]);
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
