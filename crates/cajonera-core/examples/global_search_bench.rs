//! Benchmark for the PC-wide global search index (`GlobalIndex`): cold indexing,
//! disk cache, warm open, query latency and memory.
//!
//! `cargo run --release -p cajonera-core --example global_search_bench -- build <cache> [root]`
//! indexes `root` (the whole PC without it) and writes `<cache>`; `-- warm <cache>` opens
//! that cache in a fresh process, so its memory is not mixed with the build's.

use std::path::{Path, PathBuf};
use std::time::Instant;

use cajonera_core::ids::CancelToken;
use cajonera_core::search::{GlobalFilter, GlobalIndex, GlobalSearchQuery, IndexRoots, IndexStore};

const QUERIES: [(&str, GlobalFilter); 6] = [
    ("cargo", GlobalFilter::All),
    ("readme", GlobalFilter::Documents),
    ("src/main", GlobalFilter::All),
    ("png", GlobalFilter::Images),
    ("budget 2026", GlobalFilter::All),
    ("cajonera", GlobalFilter::Folders),
];

/// Private and mapped memory of this process, as the system reports it.
fn memory(label: &str) {
    #[cfg(target_os = "linux")]
    let text = std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .filter(|line| {
            ["VmHWM", "VmRSS", "RssAnon", "RssFile"]
                .iter()
                .any(|key| line.starts_with(key))
        })
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(" | ");
    #[cfg(windows)]
    let text = {
        let script = format!(
            "$p = Get-Process -Id {}; 'private {{0:N1}} MiB | working set {{1:N1}} MiB | \
             peak private {{2:N1}} MiB' -f ($p.PrivateMemorySize64/1MB), ($p.WorkingSet64/1MB), \
             ($p.PeakPagedMemorySize64/1MB)",
            std::process::id()
        );
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .unwrap_or_default()
    };
    #[cfg(not(any(windows, target_os = "linux")))]
    let text = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .map(|out| format!("RSS {} KiB", String::from_utf8_lossy(&out.stdout).trim()))
        .unwrap_or_default();
    println!("Memory {label}: {text}");
}

fn queries(index: &GlobalIndex, cancel: &CancelToken) {
    for (text, filter) in QUERIES {
        let query = GlobalSearchQuery {
            text: text.to_owned(),
            filter,
            ..Default::default()
        };
        let mut times: Vec<u64> = Vec::new();
        let mut matches = 0;
        for _ in 0..21 {
            let result = index.query(&query, cancel);
            times.push(result.elapsed_us);
            matches = result.total_matches;
        }
        let first = times[0];
        times.sort_unstable();
        println!(
            "  query={text:<12} filter={filter:<10?} {matches:>7} matches | first {:>7.2} ms | \
             p50 {:>6.2} ms | max {:>6.2} ms",
            first as f64 / 1000.0,
            times[times.len() / 2] as f64 / 1000.0,
            times[times.len() - 1] as f64 / 1000.0,
        );
    }
}

fn disk_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.metadata().ok())
        .map(|meta| meta.len())
        .sum()
}

fn build(cache: &Path, root: Option<PathBuf>) {
    let index = GlobalIndex::new();
    let cancel = CancelToken::default();
    memory("before");
    let started = Instant::now();
    let roots = match root {
        Some(root) => IndexRoots {
            hot: vec![root],
            ..Default::default()
        },
        None => IndexRoots::discover(),
    };
    let store = IndexStore::new(cache);
    let update = store.begin_update().expect("cache directory in use");
    index.build(roots, Some(&update), &cancel, |_| {});
    println!(
        "Cold index: {} entries in {:.2?}",
        index.status().indexed_entries,
        started.elapsed()
    );
    let started = Instant::now();
    index.save(&update).expect("save cache");
    println!(
        "Save: {:.2?} | {:.1} MiB on disk",
        started.elapsed(),
        disk_size(cache) as f64 / 1048576.0
    );
    memory("after build");
}

fn warm(cache: &Path) {
    let cancel = CancelToken::default();
    memory("before");
    let index = GlobalIndex::new();
    let store = IndexStore::new(cache);
    let started = Instant::now();
    let entries = index.load(&store).expect("load cache");
    println!("Warm open: {entries} entries in {:.2?}", started.elapsed());
    memory("after open");
    queries(&index, &cancel);
    memory("after queries");
    let started = Instant::now();
    assert!(index.verify(&store, &cancel));
    println!("Verify: {:.2?}", started.elapsed());
}

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    match args.as_slice() {
        [mode, cache] if mode == "warm" => warm(cache),
        [mode, cache] if mode == "build" => build(cache, None),
        [mode, cache, root] if mode == "build" => build(cache, Some(root.clone())),
        _ => eprintln!("usage: global_search_bench build <cache> [root] | warm <cache>"),
    }
}
