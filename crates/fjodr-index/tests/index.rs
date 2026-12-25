use fjodr_index::{Change, Index, ScanOptions, scan};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Tree(PathBuf);
impl Tree {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "fjodr-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn add(&self, name: impl AsRef<Path>) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"123").unwrap();
        path
    }
    fn scan(&self) -> Index {
        let out = self.0.join("index");
        scan(&self.0, &out, &ScanOptions::default()).unwrap();
        assert_eq!(out.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        Index::open(&out, &self.0).unwrap()
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
#[test]
fn remount_fold_ranges_and_unusual_bytes() {
    let t = Tree::new();
    t.add("Música/EN VIVO/Canción.mp3");
    t.add(std::ffi::OsStr::from_bytes(b"bad\xff\nname"));
    let old = t.scan();
    let new = Index::open(&t.0.join("index"), Path::new("/new")).unwrap();
    fs::remove_dir_all(t.0.join("Música")).unwrap();
    let hits = new.search("MUSICA vivo cancion", 5);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, Path::new("/new/Música/EN VIVO/Canción.mp3"));
    assert_eq!(hits[0].matches, vec![(0, 8)]);
    assert_eq!(hits[0].size, 3);
    assert_eq!(old.search("vivo/canci", 5).len(), 1);
    assert_eq!(old.search("cancoin", 5).len(), 1);
    assert_eq!(old.search("cancian", 5).len(), 1);
    assert_eq!(
        new.search("bad", 1)[0].path.as_os_str().as_bytes(),
        b"/new/bad\xff\nname"
    );
    assert!(new.search("   ", 1).is_empty());
    assert!(new.search("bad", 0).is_empty());
}
#[test]
fn quality_and_match_class() {
    let t = Tree::new();
    for f in [".cache/cat", "cat.txt", "a_cat", "acat", ".hidden/cat.txt"] {
        t.add(f);
    }
    let i = t.scan();
    let names: Vec<_> = i
        .search("cat", 5)
        .into_iter()
        .map(|h| h.path.strip_prefix(&t.0).unwrap().to_owned())
        .collect();
    assert_eq!(
        names,
        [".cache/cat", "cat.txt", ".hidden/cat.txt", "a_cat", "acat"].map(PathBuf::from)
    );
    assert_eq!(i.search("cat", 1)[0].path, t.0.join(".cache/cat"));
}
#[test]
fn exclusions_and_symlinks() {
    let t = Tree::new();
    t.add("omit/nested/file");
    t.add("ignored/file");
    t.add("visible");
    symlink(t.0.join("omit"), t.0.join("link")).unwrap();
    symlink(&t.0, t.0.join("loop")).unwrap();
    let out = t.0.join("index");
    let opts = ScanOptions {
        exclude_paths: vec![t.0.join("omit/")],
        exclude_names: vec!["ignored".into()],
        threads: 1,
        ..Default::default()
    };
    assert_eq!(scan(&t.0, &out, &opts).unwrap().entries, 3);
    let index = Index::open(&out, &t.0).unwrap();
    assert!(index.search("file", 10).is_empty());
    assert!(!index.search("link", 1)[0].is_dir);
    assert!(scan(&t.0.join("link"), &out, &opts).is_err());
    assert_eq!(scan(&t.0.join("omit"), &out, &opts).unwrap().entries, 0);
    assert!(Index::open(&out, &t.0).unwrap().is_empty());
    assert_eq!(index.search("visible", 1).len(), 1);
}
#[test]
fn subtree_remains_removed_after_partial_recreation() {
    let t = Tree::new();
    let path = t.add("folder/child/a.txt");
    t.add("folder/b.txt");
    t.add("other/b.txt");
    let mut index = t.scan();
    let update = Change::Upsert {
        path: path.clone(),
        size: 9,
        modified: 42,
        is_dir: false,
    };
    index.apply(update.clone());
    assert_eq!(index.search("txt", 20).len(), 3);
    index.apply(Change::Remove {
        path: t.0.join("folder"),
    });
    assert_eq!(index.search("txt", 20).len(), 1);
    index.apply(update);
    assert_eq!(index.pending(), 2);
    assert_eq!(index.search("folder txt", 20)[0].size, 9);
    assert_eq!(index.search("txt", 20).len(), 2);
}
#[test]
fn corrupt_or_truncated() {
    let t = Tree::new();
    t.add("a/b");
    let _ = t.scan();
    let file = t.0.join("index");
    let mut bytes = fs::read(&file).unwrap();
    for i in 0..bytes.len() {
        fs::write(&file, &bytes[..i]).unwrap();
        assert!(Index::open(&file, &t.0).is_err());
        bytes[i] ^= 1 << (i % 8);
        fs::write(&file, &bytes).unwrap();
        assert!(Index::open(&file, &t.0).is_err());
        bytes[i] ^= 1 << (i % 8);
    }
}
#[test]
fn randomized_against_naive() {
    let t = Tree::new();
    let mut seed = 17u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 16
    };
    let mut names = BTreeSet::new();
    for i in 0..1600 {
        let folder = format!("dir{}", next() % 13);
        let name: String = (0..12)
            .map(|_| b"abcd-_"[(next() % 6) as usize] as char)
            .collect();
        let file = format!("{folder}/{name}{i}");
        t.add(&file);
        names.insert(folder);
        names.insert(file);
    }
    drop(t.scan());
    let index = Index::open(&t.0.join("index"), Path::new("/zzz")).unwrap();
    for _ in 0..120 {
        let n = 1 + next() % 6;
        let mut q: String = (0..n)
            .map(|_| b"abcd-_"[(next() % 6) as usize] as char)
            .collect();
        if next() % 2 == 0 {
            q.push_str(&format!(" dir{}", next() % 13))
        }
        let expected: BTreeSet<_> = names
            .iter()
            .filter(|p| {
                let name = p.rsplit('/').next().unwrap();
                q.split_whitespace().any(|w| name.contains(w))
                    && q.split_whitespace().all(|w| p.contains(w))
            })
            .map(|p| Path::new("/zzz").join(p))
            .collect();
        if expected.is_empty() {
            continue;
        }
        let hits = index.search(&q, usize::MAX);
        assert!(hits.windows(2).all(|p| p[0].score >= p[1].score));
        let actual = hits.into_iter().map(|h| h.path).collect::<BTreeSet<_>>();
        assert_eq!(expected, actual, "{q}");
    }
}

#[test]
fn structural_validation_even_with_correct_checksum() {
    let t = Tree::new();
    t.add("folder/child");
    drop(t.scan());
    let file = t.0.join("index");
    let bytes = fs::read(&file).unwrap();
    let offset = |section: usize| {
        let start = 12 + section * 8;
        u64::from_le_bytes(bytes[start..start + 8].try_into().unwrap()) as usize
    };
    for (pos, value) in [
        (12, 0),
        (offset(0), 0),
        (offset(5), u32::MAX),
        (offset(8), u32::MAX),
        (offset(9), u32::MAX),
        (offset(10) + 4, u32::MAX),
    ] {
        let mut damaged = bytes.clone();
        damaged[pos..pos + 4].copy_from_slice(&value.to_le_bytes());
        damaged[108..112].fill(0);
        let crc = crc32fast::hash(&damaged);
        damaged[108..112].copy_from_slice(&crc.to_le_bytes());
        fs::write(&file, damaged).unwrap();
        assert!(Index::open(&file, &t.0).is_err());
    }
}

#[test]
fn exclusions_follow_file_identity_and_search_is_shared() {
    let t = Tree::new();
    let original = t.add("original");
    fs::hard_link(&original, t.0.join("alias")).unwrap();
    t.add("keep");
    let out = t.0.join("index");
    let stats = scan(
        &t.0,
        &out,
        &ScanOptions {
            exclude_paths: vec![original],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(stats.entries, 1);
    let index = Index::open(&out, &t.0).unwrap();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| assert_eq!(index.search("keep", 1).len(), 1));
        }
    });
}
