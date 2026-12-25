use fjodr_index::{Index, ScanOptions, scan};
use std::{fs, hint::black_box, io, path::Path, time::Instant};

#[allow(dead_code)]
#[path = "../src/segment.rs"]
mod segment;
#[path = "../src/text.rs"]
mod text;

fn synthetic(out: &Path) -> io::Result<()> {
    let mut rows = Vec::with_capacity(3_000_000);
    let mut seed = 42u32;
    let names = [
        "report", "notes", "photo", "backup", "readme", "document", "archive", "project", "summer",
        "music", "drawing", "draft", "meeting", "video", "data", "design",
    ];
    for id in 0..3_000_000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let dir = id % 1000 == 0;
        let a = names[(seed >> 28) as usize];
        let b = names[((seed >> 16) & 15) as usize];
        rows.push(segment::Row {
            name: if dir {
                format!("{a}-{id}")
            } else {
                format!("{a}_{b}_{seed:08x}.txt")
            }
            .into_bytes(),
            parent: if dir { segment::ROOT } else { id - id % 1000 },
            is_dir: dir,
            modified: 1600000000 + (seed % 200000000) as i64,
            size: seed as u64,
            quality: if seed.is_multiple_of(10) { 3000 } else { 5990 },
            depth: if dir { 1 } else { 2 },
        });
    }
    segment::write(out, rows)
}
fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 {
        return Err(io::Error::other(
            "usage: bench ROOT|--synthetic NEW_SEGMENT",
        ));
    }
    let root = Path::new(&args[1]);
    let out = Path::new(&args[2]);
    if out.try_exists()? {
        return Err(io::Error::other("output already exists"));
    }
    let start = Instant::now();
    if root == Path::new("--synthetic") {
        synthetic(out)?
    } else {
        let stats = scan(
            root,
            out,
            &ScanOptions {
                home: std::env::var_os("HOME").map(Into::into),
                ..Default::default()
            },
        )?;
        println!("skipped {}", stats.skipped);
    }
    let status = fs::read_to_string("/proc/self/status")?;
    println!(
        "build {:.3}s {} bytes {}",
        start.elapsed().as_secs_f64(),
        out.metadata()?.len(),
        status
            .lines()
            .find(|line| line.starts_with("VmHWM"))
            .unwrap_or_default()
    );
    let t = Instant::now();
    let index = Index::open(out, root)?;
    println!(
        "{} entries, open {:.3}s",
        index.len(),
        t.elapsed().as_secs_f64()
    );
    let queries = [
        "a",
        "s",
        "re",
        "ph",
        "doc",
        "report",
        "readme",
        "notes",
        "photo",
        "music",
        "txt",
        "archive",
        "project",
        "summer",
        "design",
        "data",
        "project report",
        "photo summer",
        "qzxvbnm",
        "documemt",
    ];
    let mut times = vec![];
    for q in queries {
        let hits = index.search(q, 20).len();
        let mut samples = vec![];
        for _ in 0..100 {
            let now = Instant::now();
            black_box(index.search(black_box(q), 20));
            samples.push(now.elapsed().as_nanos());
        }
        samples.sort_unstable();
        println!(
            "{q} {hits} p50 {:.1} p95 {:.1} us",
            samples[50] as f64 / 1000.,
            samples[95] as f64 / 1000.
        );
        times.extend(samples);
    }
    times.sort_unstable();
    println!(
        "warm p50 {:.2} p95 {:.2} max {:.2} us",
        times[times.len() / 2] as f64 / 1000.,
        times[times.len() * 95 / 100] as f64 / 1000.,
        *times.last().unwrap() as f64 / 1000.
    );
    Ok(())
}
