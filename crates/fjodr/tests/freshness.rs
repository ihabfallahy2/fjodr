#![cfg(debug_assertions)]
use fjodr_index::{Index, ScanMode, ScanOptions, scan_mode};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::atomic::{AtomicUsize, Ordering},
    thread::sleep,
    time::{Duration, Instant},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique(prefix: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()))
}

struct Temp {
    home: PathBuf,
    vols: Vec<PathBuf>,
    child: Option<Child>,
}
impl Drop for Temp {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.home);
        for v in &self.vols {
            let _ = fs::remove_dir_all(v);
        }
    }
}
impl Temp {
    fn new() -> Self {
        let home = unique("fjodr-fresh-home");
        fs::create_dir(&home).unwrap();
        fs::create_dir_all(home.join(".config/fjodr")).unwrap();
        fs::create_dir_all(home.join(".local/state/fjodr")).unwrap();
        fs::write(home.join("mountinfo"), "").unwrap();
        Self {
            home,
            vols: vec![],
            child: None,
        }
    }
    fn volume(&mut self, name: &str) -> PathBuf {
        let path = unique(&format!("fjodr-fresh-{name}"));
        fs::create_dir(&path).unwrap();
        self.vols.push(path.clone());
        path
    }
    fn mountinfo(&self, mounts: &[(&Path, &str)]) {
        let mut text = String::new();
        for (i, (root, source)) in mounts.iter().enumerate() {
            text.push_str(&format!(
                "{} 0 0:{} / {} rw - ext4 {source} rw\n",
                i + 1,
                i + 1,
                root.display()
            ));
        }
        fs::write(self.home.join("mountinfo"), text).unwrap();
    }
    fn config(&self, extra: &str) {
        fs::write(self.home.join(".config/fjodr/config.toml"), extra).unwrap();
    }
    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_fjodr"));
        c.env_clear()
            .env("PATH", "/usr/bin")
            .env("HOME", &self.home)
            .env("XDG_RUNTIME_DIR", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("XDG_STATE_HOME", self.home.join(".local/state"))
            .env("XDG_CACHE_HOME", self.home.join(".cache"))
            .env("FJODR_TEST_SAME_UNIT", "1")
            .env("FJODR_TEST_MOUNTINFO", self.home.join("mountinfo"));
        c
    }
    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    fn start(&mut self) -> Client {
        self.child = Some(self.cmd().arg("service").spawn().unwrap());
        self.connect()
    }
    fn connect(&self) -> Client {
        for _ in 0..400 {
            if let Ok(s) = UnixStream::connect(self.home.join("fjodr.sock")) {
                s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                return Client(BufReader::new(s));
            }
            sleep(Duration::from_millis(10))
        }
        panic!("no socket")
    }
}
struct Client(BufReader<UnixStream>);
impl Client {
    fn ask(&mut self, v: Value) -> Value {
        self.0
            .get_mut()
            .write_all(format!("{v}\n").as_bytes())
            .unwrap();
        let mut line = String::new();
        self.0.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    fn query(&mut self, q: &str) -> Value {
        self.ask(json!({"op":"query","id":1,"q":q,"limit":20}))
    }
    fn status(&mut self) -> Value {
        self.ask(json!({"op":"status"}))
    }
    fn wait_hits(&mut self, q: &str, count: usize, secs: u64) {
        let start = Instant::now();
        loop {
            let r = self.query(q);
            if r["items"].as_array().unwrap().len() == count {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(secs),
                "timed out {q}: {r}"
            );
            sleep(Duration::from_millis(20))
        }
    }
    fn wait_ready(&mut self, secs: u64) {
        let start = Instant::now();
        loop {
            let s = self.status();
            let drives = s["drives"].as_array().cloned().unwrap_or_default();
            if !drives.is_empty()
                && drives
                    .iter()
                    .all(|d| d["state"] == "ready" && d["files"].as_u64() > Some(0))
            {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(secs),
                "not ready: {s}"
            );
            sleep(Duration::from_millis(20))
        }
    }
}

fn history_line(path: &Path, count: u64, time: u64) -> String {
    let hex: String = path
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("p\t{hex}\t{count}\t{time}\n")
}

#[test]
fn watches_nested_folders_on_another_volume() {
    let mut t = Temp::new();
    let vol = t.volume("other");
    fs::create_dir_all(vol.join("deep/nest")).unwrap();
    fs::write(vol.join("deep/nest/seed.txt"), b"x").unwrap();
    t.mountinfo(&[(&vol, "synthetic-other")]);
    t.config("");
    let mut c = t.start();
    c.wait_ready(8);
    fs::write(vol.join("deep/nest/fresh-nested.txt"), b"y").unwrap();
    c.wait_hits("fresh-nested", 1, 3);
}

#[test]
fn watches_hidden_folders_admitted_by_policy() {
    let mut t = Temp::new();
    let vol = t.volume("hidden");
    fs::create_dir(vol.join(".notes")).unwrap();
    fs::write(vol.join(".notes/seed.txt"), b"x").unwrap();
    t.mountinfo(&[(&vol, "synthetic-hidden")]);
    t.config("");
    let mut c = t.start();
    c.wait_ready(8);
    fs::write(vol.join(".notes/hidden-fresh.txt"), b"y").unwrap();
    c.wait_hits("hidden-fresh", 1, 3);
}

#[test]
fn external_rescans_when_watches_are_incomplete() {
    let mut t = Temp::new();
    let vol = t.volume("ext-incomplete");
    fs::create_dir_all(vol.join("a/b/c")).unwrap();
    fs::write(vol.join("a/b/c/seed.txt"), b"x").unwrap();
    t.mountinfo(&[(&vol, "synthetic-inc")]);
    t.config("watch_budget=1");
    let mut child_cmd = t.cmd();
    child_cmd.env("FJODR_TEST_UNCOVERED_PERIOD", "1");
    t.child = Some(child_cmd.arg("service").spawn().unwrap());
    let mut c = t.connect();
    c.wait_ready(8);
    let first = c.status()["drives"][0]["scanned"].clone();
    fs::write(vol.join("a/b/c/later.txt"), b"y").unwrap();
    let start = Instant::now();
    loop {
        let s = c.status();
        if s["drives"][0]["scanned"] != first
            && c.query("later")["items"].as_array().unwrap().len() == 1
        {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(8), "no rescan: {s}");
        sleep(Duration::from_millis(50));
    }
}

#[test]
fn internal_rescans_when_watches_are_incomplete() {
    let mut t = Temp::new();
    let vol = t.volume("int-incomplete");
    fs::create_dir_all(vol.join("a/b/c")).unwrap();
    t.config(&format!("roots=['{}']\nwatch_budget=1", vol.display()));
    let mut child_cmd = t.cmd();
    child_cmd.env("FJODR_TEST_UNCOVERED_PERIOD", "1");
    t.child = Some(child_cmd.arg("service").spawn().unwrap());
    let mut c = t.connect();
    c.wait_ready(8);
    fs::write(vol.join("a/b/c/later.txt"), b"y").unwrap();
    c.wait_hits("later", 1, 8);
}

#[test]
fn external_complete_watches_skip_periodic_scan() {
    let mut t = Temp::new();
    let vol = t.volume("ext-complete");
    fs::write(vol.join("seed.txt"), b"x").unwrap();
    t.mountinfo(&[(&vol, "synthetic-comp")]);
    t.config("");
    let mut child_cmd = t.cmd();
    child_cmd.env("FJODR_TEST_UNCOVERED_PERIOD", "1");
    t.child = Some(child_cmd.arg("service").spawn().unwrap());
    let mut c = t.connect();
    c.wait_ready(8);
    let first = c.status()["drives"][0]["scanned"].clone();
    sleep(Duration::from_secs(3));
    let later = c.status();
    assert_eq!(later["drives"][0]["scanned"], first, "{later}");
    assert_eq!(later["drives"][0]["state"], "ready");
}

#[test]
fn rename_folder_indexes_children() {
    let mut t = Temp::new();
    let vol = t.volume("rename");
    fs::create_dir_all(vol.join("oldname/sub")).unwrap();
    fs::write(vol.join("oldname/sub/moved-child.txt"), b"x").unwrap();
    t.mountinfo(&[(&vol, "synthetic-ren")]);
    t.config("");
    let mut c = t.start();
    c.wait_ready(8);
    c.wait_hits("moved-child", 1, 3);
    fs::rename(vol.join("oldname"), vol.join("newname")).unwrap();
    let start = Instant::now();
    loop {
        let result = c.query("moved-child");
        let items = result["items"].as_array().unwrap();
        let at = |i: usize| items[i]["subtitle"].as_str().unwrap();
        if items.len() == 1 && at(0).contains("newname") && !at(0).contains("oldname") {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(3), "{result}");
        sleep(Duration::from_millis(10));
    }
}

#[test]
fn empty_query_looks_up_history_paths() {
    let mut t = Temp::new();
    let vol = t.volume("hist");
    let live = vol.join("remembered.txt");
    fs::write(&live, b"x").unwrap();
    t.mountinfo(&[(&vol, "synthetic-hist")]);
    t.config("");
    let mut hist = history_line(&live, 3, 9_000);
    for i in 0..100 {
        hist.push_str(&history_line(
            &vol.join(format!("missing-{i}.txt")),
            1,
            1000 + i,
        ));
    }
    fs::write(t.home.join(".local/state/fjodr/history"), hist).unwrap();
    let mut c = t.start();
    c.wait_ready(8);
    let start = Instant::now();
    let r = c.query("");
    let elapsed = start.elapsed();
    let titles: Vec<_> = r["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["title"].as_str().unwrap().to_string())
        .collect();
    assert!(titles.iter().any(|t| t == "remembered.txt"), "{r}");
    assert!(
        elapsed < Duration::from_millis(200),
        "empty query took {elapsed:?}: {r}"
    );
}

#[test]
fn names_only_pass_publishes_unknown_size_and_date() {
    let root = unique("fjodr-fresh-names");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("folder")).unwrap();
    fs::write(root.join("folder/alpha.txt"), b"hello").unwrap();
    let seg = root.join("index.seg");
    scan_mode(
        &root,
        &seg,
        &ScanOptions {
            threads: 1,
            ..Default::default()
        },
        ScanMode {
            names_only: true,
            rotational: false,
            reuse: false,
        },
    )
    .unwrap();
    let index = Index::open(&seg, &root).unwrap();
    let hit = index.lookup(&root.join("folder/alpha.txt")).unwrap();
    assert_eq!(hit.size, 0);
    assert_eq!(hit.modified, 0);
    assert_eq!(index.search("alpha", 5).len(), 1);
    scan_mode(
        &root,
        &seg,
        &ScanOptions {
            threads: 1,
            ..Default::default()
        },
        ScanMode {
            names_only: false,
            rotational: true,
            reuse: false,
        },
    )
    .unwrap();
    let full = Index::open(&seg, &root).unwrap();
    let hit = full.lookup(&root.join("folder/alpha.txt")).unwrap();
    assert_eq!(hit.size, 5);
    assert!(hit.modified > 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn first_scan_makes_names_searchable_quickly() {
    let mut t = Temp::new();
    let vol = t.volume("quick");
    for i in 0..400 {
        fs::create_dir(vol.join(format!("d{i}"))).unwrap();
        fs::write(vol.join(format!("d{i}/quick-find.txt")), b"abc").unwrap();
    }
    t.mountinfo(&[(&vol, "synthetic-quick")]);
    t.config("");
    let mut c = t.start();
    let start = Instant::now();
    loop {
        let r = c.query("quick-find");
        if !r["items"].as_array().unwrap().is_empty() {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "no early hit: {r}"
        );
        sleep(Duration::from_millis(10));
    }
}

#[test]
fn scans_different_disks_together() {
    let mut t = Temp::new();
    let a = t.volume("diska");
    let b = t.volume("diskb");
    for i in 0..300 {
        fs::write(a.join(format!("a{i}.txt")), b"a").unwrap();
        fs::write(b.join(format!("b{i}.txt")), b"b").unwrap();
    }
    t.mountinfo(&[(&a, "synthetic-disk-a"), (&b, "synthetic-disk-b")]);
    t.config("");
    let mut c = t.start();
    let start = Instant::now();
    let mut saw_parallel = false;
    loop {
        let s = c.status();
        let scanning = s["drives"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["state"] == "scanning")
            .count();
        if scanning >= 2 {
            saw_parallel = true;
            break;
        }
        if s["drives"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["state"] == "ready")
            && s["drives"].as_array().unwrap().len() == 2
        {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(8), "{s}");
        sleep(Duration::from_millis(5));
    }
    c.wait_ready(8);
    assert!(
        saw_parallel,
        "expected two volumes on unknown disks to scan together"
    );
}

#[test]
fn idle_service_uses_no_cpu() {
    let mut t = Temp::new();
    let vol = t.volume("idle");
    fs::write(vol.join("idle.txt"), b"x").unwrap();
    t.mountinfo(&[(&vol, "synthetic-idle")]);
    t.config("");
    let mut c = t.start();
    c.wait_ready(8);
    let pid = t.child.as_ref().unwrap().id();
    let sample = || {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let rest = stat.rsplit(')').next().unwrap();
        let f: Vec<_> = rest.split_whitespace().collect();
        f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
    };
    let before = sample();
    sleep(Duration::from_secs(2));
    let after = sample();
    assert!(
        after.saturating_sub(before) <= 1,
        "idle ticks {}",
        after - before
    );
}

#[test]
fn lookup_exact_path() {
    let root = unique("fjodr-fresh-lookup");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("exact-name.txt"), b"z").unwrap();
    let seg = root.join("i.seg");
    scan_mode(&root, &seg, &ScanOptions::default(), ScanMode::default()).unwrap();
    let index = Index::open(&seg, &root).unwrap();
    assert!(index.lookup(&root.join("exact-name.txt")).is_some());
    assert!(index.lookup(&root.join("nope.txt")).is_none());
    let _ = fs::metadata(&seg).unwrap().mtime();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn scan_reuses_what_the_earlier_segment_knows() {
    use fjodr_index::{Index, ScanMode, ScanOptions, scan_mode};
    let mut t = Temp::new();
    let root = t.volume("reuse");
    let seg = t.home.join("reuse.seg");
    let scan = |reuse| {
        let mode = ScanMode {
            reuse,
            ..ScanMode::default()
        };
        scan_mode(&root, &seg, &ScanOptions::default(), mode).unwrap();
        Index::open(&seg, &root).unwrap()
    };
    fs::write(root.join("old.txt"), b"x").unwrap();
    fs::write(root.join("gone.txt"), b"x").unwrap();
    scan(false);
    fs::write(root.join("old.txt"), b"longer").unwrap();
    fs::write(root.join("new.txt"), b"abc").unwrap();
    fs::remove_file(root.join("gone.txt")).unwrap();
    let index = scan(true);
    let size = |name: &str| index.lookup(&root.join(name)).map(|h| h.size);
    assert_eq!(size("old.txt"), Some(1), "read again instead of reused");
    assert_eq!(size("new.txt"), Some(3));
    assert_eq!(size("gone.txt"), None);
    fs::remove_file(root.join("old.txt")).unwrap();
    fs::create_dir(root.join("old.txt")).unwrap();
    assert!(scan(true).lookup(&root.join("old.txt")).unwrap().is_dir);
}

#[test]
fn external_that_stayed_mounted_is_not_scanned_on_restart() {
    let mut t = Temp::new();
    let vol = t.volume("ext-stayed");
    fs::write(vol.join("seed.txt"), b"x").unwrap();
    t.mountinfo(&[(&vol, "synthetic-stayed")]);
    t.config("");
    let mut c = t.start();
    c.wait_ready(8);
    let first = c.status()["drives"][0]["scanned"].clone();
    drop(c);
    let restart = |t: &mut Temp| {
        let mut child = t.child.take().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        sleep(Duration::from_millis(1100));
        let mut c = t.start();
        c.wait_ready(8);
        sleep(Duration::from_millis(1500));
        c.status()["drives"][0]["scanned"].clone()
    };
    assert_eq!(restart(&mut t), first);
    // Mounted again since then: it may come back changed.
    for entry in fs::read_dir(t.home.join(".cache/fjodr")).unwrap().flatten() {
        if entry.path().extension().is_some_and(|e| e == "mount") {
            fs::write(entry.path(), "earlier").unwrap();
        }
    }
    assert_ne!(restart(&mut t), first);
}
