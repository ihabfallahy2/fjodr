use crate::text::{fold, grams};
use memmap2::Mmap;
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub const ROOT: u32 = u32::MAX;
const MAGIC: &[u8; 8] = b"FJODR\0\x01\0";
const HEADER: usize = 112;
const BLOCK: usize = 128;
pub struct Row {
    pub name: Vec<u8>,
    pub parent: u32,
    pub size: u64,
    pub modified: i64,
    pub is_dir: bool,
    pub depth: u16,
    pub quality: u16,
}
pub fn score(quality: u16, modified: i64, len: usize) -> i32 {
    i32::from(quality) * 50000 + (modified / 86400).clamp(0, 45000) as i32 - len.min(4096) as i32
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid fjodr segment")
}
pub fn write(out: &Path, rows: Vec<Row>) -> io::Result<()> {
    let path = out.with_file_name(format!(
        ".fjodr-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .read(true)
        .mode(0o600)
        .open(&path)?;
    let result = encode(file, rows).and_then(|_| fs::rename(&path, out));
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

fn encode(file: File, rows: Vec<Row>) -> io::Result<()> {
    let mut w = BufWriter::with_capacity(256 * 1024, file);
    w.write_all(&[0; HEADER])?;
    let n = u32::try_from(rows.len()).map_err(|_| invalid())?;
    let mut ids: Vec<_> = (0..n).collect();
    let rank = |r: &Row| score(r.quality, r.modified, r.name.len());
    ids.sort_unstable_by_key(|&id| (std::cmp::Reverse(rank(&rows[id as usize])), id));
    let mut remap = vec![0; rows.len()];
    for (i, &id) in ids.iter().enumerate() {
        remap[id as usize] = i as u32;
    }
    let mut offsets = Vec::new();
    macro_rules! column {
        ($r:ident,$v:expr) => {{
            offsets.push(w.stream_position()?);
            for &id in &ids {
                let $r = &rows[id as usize];
                w.write_all(&($v).to_le_bytes())?;
            }
        }};
    }
    column!(
        r,
        if r.parent == ROOT {
            ROOT
        } else {
            remap[r.parent as usize]
        }
    );
    drop(remap);
    column!(r, r.size);
    column!(r, r.modified);
    column!(r, u32::from(r.is_dir) | (u32::from(r.depth) << 1));
    column!(r, rank(r));
    let mut folded = String::new();
    let mut bounds = vec![0u32];
    let mut raw = 0u32;
    offsets.push(w.stream_position()?);
    for &id in &ids {
        let name = &rows[id as usize].name;
        w.write_all(&raw.to_le_bytes())?;
        w.write_all(&bounds.last().unwrap().to_le_bytes())?;
        raw = raw.checked_add(name.len() as u32).ok_or_else(invalid)?;
        folded.push_str(&fold(&String::from_utf8_lossy(name)));
        bounds.push(u32::try_from(folded.len()).map_err(|_| invalid())?);
    }
    w.write_all(&raw.to_le_bytes())?;
    w.write_all(&bounds.last().unwrap().to_le_bytes())?;
    offsets.push(w.stream_position()?);
    for &id in &ids {
        w.write_all(&rows[id as usize].name)?
    }
    drop(rows);
    offsets.push(w.stream_position()?);
    w.write_all(folded.as_bytes())?;
    let name = |i: usize| &folded[bounds[i] as usize..bounds[i + 1] as usize];
    offsets.push(w.stream_position()?);
    for (i, id) in ids.iter_mut().enumerate() {
        *id = i as u32;
    }
    ids.sort_unstable_by_key(|&id| (name(id as usize), id));
    for id in ids {
        w.write_all(&id.to_le_bytes())?
    }
    offsets.push(w.stream_position()?);
    let mut dict = Vec::new();
    let partitions = if n > 100000 { 16 } else { 1 };
    for part in 0..partitions {
        let mut lists = HashMap::<u32, Vec<u32>>::new();
        for id in 0..n {
            grams(name(id as usize), |key| {
                if (key.wrapping_mul(2654435769) >> 28) % partitions == part {
                    let list = lists.entry(key).or_default();
                    if list.last() != Some(&id) {
                        list.push(id)
                    }
                }
            });
        }
        let mut pos = w.stream_position()?;
        let mut buf = Vec::new();
        for (key, list) in lists {
            dict.push((key, list.len() as u32, pos));
            for block in list.chunks(BLOCK) {
                buf.clear();
                let mut prev = 0;
                for &id in block {
                    let mut delta = id - prev;
                    prev = id;
                    while delta >= 128 {
                        buf.push(delta as u8 | 128);
                        delta >>= 7;
                    }
                    buf.push(delta as u8);
                }
                w.write_all(&prev.to_le_bytes())?;
                w.write_all(&(buf.len() as u16).to_le_bytes())?;
                w.write_all(&buf)?;
                pos += 6 + buf.len() as u64;
            }
        }
    }
    offsets.push(w.stream_position()?);
    dict.sort_unstable();
    for (k, count, pos) in dict {
        w.write_all(&k.to_le_bytes())?;
        w.write_all(&count.to_le_bytes())?;
        w.write_all(&pos.to_le_bytes())?;
    }
    offsets.push(w.stream_position()?);
    w.rewind()?;
    w.write_all(MAGIC)?;
    w.write_all(&n.to_le_bytes())?;
    for off in offsets {
        w.write_all(&off.to_le_bytes())?;
    }
    w.rewind()?;
    let file = w.get_mut();
    let mut hash = crc32fast::Hasher::new();
    let mut buf = [0; 65536];
    loop {
        let len = file.read(&mut buf)?;
        if len == 0 {
            break;
        }
        hash.update(&buf[..len]);
    }
    file.seek(SeekFrom::Start(108))?;
    file.write_all(&hash.finalize().to_le_bytes())?;
    file.sync_all()
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}

pub struct Segment {
    map: Mmap,
    off: [usize; 12],
    pub n: u32,
}
impl Segment {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        // Corruption at open is rejected; a segment overwritten in place while in use is outside what we protect, and systemd restarts the service.
        let map = unsafe { Mmap::map(&file)? };
        if map.len() < HEADER || &map[..8] != MAGIC {
            return Err(invalid());
        }
        let mut hash = crc32fast::Hasher::new();
        hash.update(&map[..108]);
        hash.update(&[0; 4]);
        hash.update(&map[HEADER..]);
        if hash.finalize() != u32_at(&map, 108) {
            return Err(invalid());
        }
        let off = std::array::from_fn(|i| u64_at(&map, 12 + i * 8) as usize);
        let n = u32_at(&map, 8);
        if off[0] != HEADER
            || !off.is_sorted()
            || off[11] != map.len()
            || !(off[11] - off[10]).is_multiple_of(16)
        {
            return Err(invalid());
        }
        for (i, width) in [(0, 4), (1, 8), (2, 8), (3, 4), (4, 4), (5, 8), (8, 4)] {
            if off[i + 1] - off[i] != (n as usize + usize::from(i == 5)) * width {
                return Err(invalid());
            }
        }
        let s = Self { map, off, n };
        for i in 0..n {
            let parent = s.parent(i);
            if s.sorted(i) >= n
                || (parent != ROOT
                    && (parent >= n || !s.is_dir(parent) || s.depth(parent) + 1 != s.depth(i)))
                || s.rank(i) > 310000000
                || s.rank(i) < 0
            {
                return Err(invalid());
            }
            for j in 0..2 {
                let (a, b) = s.bounds(i, j);
                if a > b || b > off[7 + j] - off[6 + j] {
                    return Err(invalid());
                }
            }
            let raw = s.raw(i);
            if raw.is_empty()
                || raw == b"."
                || raw == b".."
                || raw.contains(&0)
                || raw.contains(&b'/')
                || std::str::from_utf8(s.folded(i)).is_err()
            {
                return Err(invalid());
            }
        }
        for pos in (off[10]..off[11]).step_by(16) {
            let mut list = s.list(pos)?;
            let mut last = None;
            while list.left > 0 {
                let expected = list.left.min(BLOCK as u32);
                let end = list.block()?.0;
                for _ in 0..expected {
                    let id = list.next_id().ok_or_else(invalid)?;
                    if id >= n || last.is_some_and(|l| id <= l) {
                        return Err(invalid());
                    }
                    last = Some(id);
                }
                if !list.data.is_empty() || last != Some(end) {
                    return Err(invalid());
                }
            }
        }
        Ok(s)
    }
    fn col(&self, j: usize, i: u32) -> u32 {
        u32_at(&self.map, self.off[j] + i as usize * 4)
    }
    pub fn parent(&self, i: u32) -> u32 {
        self.col(0, i)
    }
    pub fn size(&self, i: u32) -> u64 {
        u64_at(&self.map, self.off[1] + i as usize * 8)
    }
    pub fn modified(&self, i: u32) -> i64 {
        u64_at(&self.map, self.off[2] + i as usize * 8) as i64
    }
    pub fn is_dir(&self, i: u32) -> bool {
        self.col(3, i) & 1 == 1
    }
    fn depth(&self, i: u32) -> u32 {
        self.col(3, i) >> 1
    }
    pub fn rank(&self, i: u32) -> i32 {
        self.col(4, i) as i32
    }
    pub fn sorted(&self, i: u32) -> u32 {
        self.col(8, i)
    }
    fn bounds(&self, i: u32, j: usize) -> (usize, usize) {
        let pos = self.off[5] + i as usize * 8 + j * 4;
        (
            u32_at(&self.map, pos) as usize,
            u32_at(&self.map, pos + 8) as usize,
        )
    }
    fn bytes(&self, i: u32, j: usize) -> &[u8] {
        let (a, b) = self.bounds(i, j);
        let base = self.off[6 + j];
        &self.map[base + a..base + b]
    }
    pub fn raw(&self, i: u32) -> &[u8] {
        self.bytes(i, 0)
    }
    fn folded(&self, i: u32) -> &[u8] {
        self.bytes(i, 1)
    }
    pub fn name(&self, i: u32) -> &str {
        std::str::from_utf8(self.folded(i)).unwrap()
    }
    fn list(&self, pos: usize) -> io::Result<List<'_>> {
        let start = u64_at(&self.map, pos + 8) as usize;
        if start < self.off[9] || start > self.off[10] {
            return Err(invalid());
        }
        Ok(List {
            left: u32_at(&self.map, pos + 4),
            rest: &self.map[start..self.off[10]],
            data: &[],
            id: 0,
        })
    }
    pub fn lookup(&self, key: u32) -> Option<List<'_>> {
        let mut lo = 0;
        let mut hi = (self.off[11] - self.off[10]) / 16;
        while lo < hi {
            let mid = (lo + hi) / 2;
            let pos = self.off[10] + mid * 16;
            match u32_at(&self.map, pos).cmp(&key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                _ => return self.list(pos).ok(),
            }
        }
        None
    }
}
pub struct List<'a> {
    pub left: u32,
    rest: &'a [u8],
    data: &'a [u8],
    id: u32,
}
impl List<'_> {
    fn block(&self) -> io::Result<(u32, usize)> {
        if self.rest.len() < 6 {
            return Err(invalid());
        }
        let len = u16::from_le_bytes([self.rest[4], self.rest[5]]) as usize;
        if len == 0 || len + 6 > self.rest.len() {
            return Err(invalid());
        }
        Ok((u32_at(self.rest, 0), len))
    }
    pub fn next_id(&mut self) -> Option<u32> {
        if self.left == 0 {
            return None;
        }
        if self.data.is_empty() {
            let (_, len) = self.block().ok()?;
            self.data = &self.rest[6..6 + len];
            self.rest = &self.rest[6 + len..];
            self.id = 0;
        }
        self.left -= 1;
        for shift in (0..32).step_by(7) {
            let (&byte, tail) = self.data.split_first()?;
            self.data = tail;
            self.id = self.id.checked_add(((byte & 127) as u32) << shift)?;
            if byte < 128 {
                return Some(self.id);
            }
        }
        None
    }
    pub fn seek(&mut self, target: u32) -> Option<u32> {
        while self.data.is_empty() && self.left > 0 {
            let (last, len) = self.block().ok()?;
            if last >= target {
                break;
            }
            self.rest = &self.rest[6 + len..];
            self.left = self.left.saturating_sub(BLOCK as u32);
        }
        loop {
            let id = self.next_id()?;
            if id >= target {
                return Some(id);
            }
            if self.data.is_empty() {
                return self.seek(target);
            }
        }
    }
}
