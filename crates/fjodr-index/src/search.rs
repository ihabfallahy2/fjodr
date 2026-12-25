use super::{
    Fresh, Hit, Index,
    segment::{List, ROOT, Segment, score},
    text::{fold, key, start},
};
use std::{
    collections::HashMap,
    ffi::OsStr,
    hash::{BuildHasherDefault, Hasher},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

// Multiword searches check each anchor once after exact matches. A folder
// constraint may otherwise force a full traversal at each match level.
const ANY: i32 = -1;
const TIER: i32 = 350_000_000;
fn grade(name: &str, w: &str) -> i32 {
    if name == w {
        4
    } else if name.starts_with(w) {
        3
    } else {
        let mut result = 0;
        for (i, _) in name.match_indices(w) {
            if !name[..i].ends_with(char::is_alphanumeric) {
                return 2;
            }
            result = 1;
        }
        result
    }
}
fn ranges(raw: &str, words: &[&str]) -> Vec<(u32, u32)> {
    let name = fold(raw);
    let mut ranges = Vec::new();
    for w in words {
        let w = w.rsplit('/').next().unwrap();
        if w.is_empty() {
            continue;
        }
        if let Some(i) = name.find(w) {
            let mut a = i;
            let mut b = i + w.len();
            if !raw.is_ascii() {
                let mut n = 0;
                for (pos, c) in raw.char_indices() {
                    let len = fold(c.encode_utf8(&mut [0; 4])).len();
                    if n <= i && i < n + len {
                        a = pos
                    }
                    if n < i + w.len() || (len == 0 && n == i + w.len()) {
                        b = pos + c.len_utf8()
                    }
                    n += len;
                }
            }
            ranges.push((a as u32, b as u32));
        }
    }
    ranges.sort_unstable();
    ranges.dedup();
    ranges
}

struct Query<'a> {
    index: &'a Index,
    words: Vec<&'a str>,
    root: String,
    limit: usize,
    hits: Vec<Hit>,
    folders: HashMap<(u32, usize), bool, BuildHasherDefault<IdHash>>,
    prefix_done: bool,
}
impl Query<'_> {
    fn path(&self, mut id: u32) -> PathBuf {
        let mut names = Vec::new();
        let s = &self.index.segment;
        while id != ROOT {
            names.push(OsStr::from_bytes(s.raw(id)));
            id = s.parent(id);
        }
        let mut path = self.index.root.clone();
        path.extend(names.into_iter().rev());
        path
    }
    /// True when the folder or one above it contains the word.
    fn folder(&mut self, first: u32, k: usize) -> bool {
        let s = &self.index.segment;
        let w = self.words[k];
        let mut id = first;
        let found = loop {
            if id == ROOT {
                break self.root.contains(w);
            }
            if let Some(&v) = self.folders.get(&(id, k)) {
                break v;
            }
            if s.name(id).contains(w) {
                break true;
            }
            id = s.parent(id);
        };
        // Everything on the way has the same answer.
        let end = id;
        id = first;
        while id != end {
            self.folders.insert((id, k), found);
            id = s.parent(id);
        }
        if end != ROOT {
            self.folders.insert((end, k), found);
        }
        found
    }
    fn full(&self, value: i32) -> bool {
        self.hits.len() == self.limit && self.hits.last().unwrap().score >= value
    }
    fn insert(&mut self, path: PathBuf, (is_dir, size, modified): (bool, u64, i64), score: i32) {
        if self.full(score) || self.hits.iter().any(|h| h.path == path) {
            return;
        }
        let matches = ranges(
            &path.file_name().unwrap_or_default().to_string_lossy(),
            &self.words,
        );
        let i = self.hits.partition_point(|h| h.score >= score);
        self.hits.insert(
            i,
            Hit {
                path,
                is_dir,
                size,
                modified,
                score,
                matches,
            },
        );
        if self.hits.len() > self.limit {
            self.hits.pop();
        }
    }
    fn check(&mut self, id: u32, anchor: usize, tier: i32) {
        let s = &self.index.segment;
        let name = s.name(id);
        let mut best = 0;
        let mut path = None;
        if tier != 0 {
            for k in (anchor..self.words.len()).chain(0..anchor) {
                let w = self.words[k];
                let g = if w.contains('/') {
                    let p = path.get_or_insert_with(|| self.path(id));
                    if !fold(&p.to_string_lossy()).contains(w) {
                        return;
                    }
                    1
                } else {
                    grade(name, w)
                };
                if k == anchor && (g == 0 || (tier != ANY && g != tier)) {
                    return;
                }
                if g == 0 && !self.folder(s.parent(id), k) {
                    return;
                }
                best = best.max(g);
            }
            if tier != ANY && best != tier {
                return;
            }
        }
        let path = path.unwrap_or_else(|| self.path(id));
        if self.index.updated.contains_key(&path)
            || (!self.index.removed.is_empty()
                && path.ancestors().any(|p| self.index.removed.contains(p)))
        {
            return;
        }
        self.insert(
            path,
            (s.is_dir(id), s.size(id), s.modified(id)),
            best * TIER + s.rank(id),
        )
    }
    fn candidates(&mut self, k: usize, tier: i32) {
        let s = &self.index.segment;
        let w = self.words[k];
        let ceiling = if tier == ANY { 3 } else { tier };
        let stop = |q: &Self, id| q.full(ceiling * TIER + s.rank(id));
        if w.contains('/') && tier > 1 {
            return;
        }
        let suffix = w.rsplit('/').next().unwrap();
        if suffix.is_empty() {
            for id in 0..s.n {
                if stop(self, id) {
                    break;
                }
                self.check(id, k, tier)
            }
            return;
        }
        if tier == 4 {
            let mut lo = 0;
            let mut hi = s.n;
            while lo < hi {
                let mid = (lo + hi) / 2;
                if s.name(s.sorted(mid)) < w {
                    lo = mid + 1
                } else {
                    hi = mid
                }
            }
            // Small prefix ranges fit in one pass. Broad prefixes use
            // the start postings in rank order instead.
            let mut end = lo;
            while end < s.n && s.name(s.sorted(end)) == w {
                let id = s.sorted(end);
                if stop(self, id) {
                    return;
                }
                self.check(id, k, 4);
                end += 1;
            }
            if self.words.len() == 1 {
                let probe = end.saturating_add(32);
                if probe >= s.n || !s.name(s.sorted(probe)).starts_with(w) {
                    self.prefix_done = true;
                    for i in end..probe.min(s.n) {
                        let id = s.sorted(i);
                        if !s.name(id).starts_with(w) {
                            break;
                        }
                        self.check(id, k, 3);
                    }
                }
            }
            return;
        }
        let Some(mut lists) = lists(s, suffix, tier.max(1)) else {
            return;
        };
        let Some((first, others)) = lists.split_first_mut() else {
            return;
        };
        let mut target = 0;
        let mut current = [None; 2];
        'outer: while let Some(id) = first.seek(target) {
            if stop(self, id) {
                break;
            }
            for (other, cursor) in others.iter_mut().zip(&mut current) {
                if cursor.is_none_or(|v| v < id) {
                    *cursor = other.seek(id)
                }
                let Some(next) = *cursor else { break 'outer };
                if next > id {
                    target = next;
                    continue 'outer;
                }
            }
            self.check(id, k, tier);
            target = id + 1;
        }
    }
    fn overlay(&mut self, typo: bool) {
        for (p, fresh) in &self.index.updated {
            let (parent, name) = fresh.folded.rsplit_once('/').unwrap_or(("", &fresh.folded));
            let mut best = 0;
            if typo {
                if !similar(name, self.words[0]) {
                    continue;
                }
            } else {
                let mut valid = true;
                for &w in &self.words {
                    let g = if w.contains('/') {
                        fresh.folded.contains(w) as i32
                    } else {
                        grade(name, w)
                    };
                    if g == 0 && (self.words.len() == 1 || w.contains('/') || !parent.contains(w)) {
                        valid = false;
                        break;
                    }
                    best = best.max(g);
                }
                if !valid || best == 0 {
                    continue;
                }
            }
            let quality = if fresh.hidden { 3000 } else { 5000 };
            self.insert(
                p.clone(),
                fresh.meta,
                best * TIER + score(quality, fresh.meta.2, name.len()),
            );
        }
    }
}
/// The keys are entry numbers: SipHash would cost more than the lookup it protects.
#[derive(Default)]
struct IdHash(u64);
impl Hasher for IdHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(u64::from(*b))
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n))
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64)
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x517c_c1b7_2722_0a95)
    }
}
fn lists<'a>(s: &'a Segment, w: &str, tier: i32) -> Option<Vec<List<'a>>> {
    let b = w.as_bytes();
    let mut v = Vec::new();
    if tier >= 2 {
        v.push(s.lookup(start(b, tier == 2))?)
    }
    if b.len() >= 3 || tier == 1 {
        for gram in b.windows(b.len().min(3)) {
            v.push(s.lookup(key(gram))?)
        }
    }
    v.sort_unstable_by_key(|l| l.left);
    v.truncate(3);
    Some(v)
}
fn similar(name: &str, w: &str) -> bool {
    let mut a = name.chars().peekable();
    let mut b = w.chars().peekable();
    while a.peek() == b.peek() && a.peek().is_some() {
        a.next();
        b.next();
    }
    let mut skip_a = a.clone();
    skip_a.next();
    let mut skip_b = b.clone();
    skip_b.next();
    fn prefix(mut a: impl Iterator<Item = char>, mut b: impl Iterator<Item = char>) -> bool {
        b.all(|c| a.next() == Some(c))
    }
    prefix(skip_a.clone(), skip_b.clone())
        || prefix(a.clone(), skip_b.clone())
        || prefix(skip_a.clone(), b.clone())
        || (a.next() == skip_b.next() && b.next() == skip_a.next() && prefix(skip_a, skip_b))
}
fn entry_path(index: &Index, mut id: u32) -> PathBuf {
    let mut names = Vec::new();
    let s = &index.segment;
    while id != ROOT {
        names.push(OsStr::from_bytes(s.raw(id)));
        id = s.parent(id);
    }
    let mut path = index.root.clone();
    path.extend(names.into_iter().rev());
    path
}
/// Kind, size and date of every scanned entry.
pub fn known(index: &Index) -> std::collections::HashMap<PathBuf, (bool, u64, i64)> {
    let s = &index.segment;
    (0..s.n)
        .map(|id| {
            (
                entry_path(index, id),
                (s.is_dir(id), s.size(id), s.modified(id)),
            )
        })
        .collect()
}
pub fn lookup(index: &Index, path: &Path) -> Option<Hit> {
    if !path.starts_with(&index.root) {
        return None;
    }
    if let Some(&Fresh {
        meta: (is_dir, size, modified),
        ..
    }) = index.updated.get(path)
    {
        return Some(Hit {
            path: path.into(),
            is_dir,
            size,
            modified,
            score: 0,
            matches: vec![],
        });
    }
    if path
        .ancestors()
        .any(|ancestor| index.removed.contains(ancestor))
    {
        return None;
    }
    let name = fold(&path.file_name()?.to_string_lossy());
    let s = &index.segment;
    let mut lo = 0;
    let mut hi = s.n;
    while lo < hi {
        let mid = (lo + hi) / 2;
        if s.name(s.sorted(mid)) < name.as_str() {
            lo = mid + 1
        } else {
            hi = mid
        }
    }
    while lo < s.n {
        let id = s.sorted(lo);
        if s.name(id) != name {
            break;
        }
        let found = entry_path(index, id);
        if found == path {
            if index.updated.contains_key(&found)
                || found
                    .ancestors()
                    .any(|ancestor| index.removed.contains(ancestor))
            {
                return None;
            }
            return Some(Hit {
                path: found,
                is_dir: s.is_dir(id),
                size: s.size(id),
                modified: s.modified(id),
                score: s.rank(id),
                matches: vec![],
            });
        }
        lo += 1;
    }
    None
}
pub fn run(index: &Index, query: &str, limit: usize) -> Vec<Hit> {
    let folded = fold(query);
    let words: Vec<_> = folded.split_whitespace().collect();
    if words.is_empty() || limit == 0 || folded.contains('\0') {
        return vec![];
    }
    let mut q = Query {
        index,
        words,
        root: fold(&index.root.to_string_lossy()),
        limit,
        hits: vec![],
        folders: HashMap::default(),
        prefix_done: false,
    };
    q.overlay(false);
    if q.words.len() > 1
        && q.words.iter().any(|w| {
            !w.contains('/') && !q.root.contains(w) && lists(&index.segment, w, 1).is_none()
        })
    {
        return q.hits;
    }
    let tiers: &[i32] = if q.words.len() > 1 {
        &[4, ANY]
    } else {
        &[4, 3, 2, 1]
    };
    for &tier in tiers {
        if tier == 3 && q.prefix_done {
            continue;
        }
        if tier != ANY && q.full(tier * TIER + 310000000) {
            break;
        }
        for k in 0..q.words.len() {
            q.candidates(k, tier)
        }
    }
    let w = q.words[0];
    if q.hits.is_empty() && q.words.len() == 1 && !w.contains('/') && w.chars().count() >= 3 {
        q.overlay(true);
        let mid = w.char_indices().nth(w.chars().count() / 2).unwrap().0;
        for part in [&w[..mid], &w[mid..]] {
            if let Some(mut l) = lists(&index.segment, part, 1) {
                for _ in 0..128 {
                    let Some(id) = l[0].next_id() else { break };
                    if similar(index.segment.name(id), w) {
                        q.check(id, 0, 0)
                    }
                }
            }
        }
    }
    q.hits
}
