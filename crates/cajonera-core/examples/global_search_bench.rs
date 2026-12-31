//! Benchmark for the PC-wide global search index (`GlobalIndex`): cold indexing,
//! disk cache, warm open, query latency and memory.
//!
//! `cargo run --release -p cajonera-core --example global_search_bench -- build <cache> [root]`
//! indexes `root` (the whole PC without it) and writes `<cache>`; `-- warm <cache>` opens
//! that cache in a fresh process, so its memory is not mixed with the build's.
//! `-- used <cache>` compares every query without and with a full log of used files.
//! `-- refresh <cache>` checks the whole PC against it twice and applies one known change.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use cajonera_core::ids::CancelToken;
use cajonera_core::search::{
    GlobalFilter, GlobalIndex, GlobalSearchQuery, IndexChanges, IndexRoots, IndexStore, IndexTier,
};
use cajonera_core::usage::{MAX_USED, UsageLog, unix_now};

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
    index.build(&roots, Some(&update), &cancel, |_| {});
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

/// As many used files and folders as the log holds, taken from what common letters find.
fn full_log(index: &GlobalIndex, cancel: &CancelToken) -> Arc<UsageLog> {
    let mut log = UsageLog::default();
    let now = unix_now();
    for text in ["a", "e", "in", "re", "cargo", "readme", "png", "budget"] {
        let query = GlobalSearchQuery {
            text: text.to_owned(),
            limit: 500,
            ..Default::default()
        };
        for hit in index.query(&query, cancel).hits {
            if log.len() < MAX_USED {
                log.record(&hit.path, hit.kind.is_dir(), now);
            }
        }
    }
    Arc::new(log)
}

/// The same queries without and with used files, one after the other so that whatever else
/// the machine does weighs the same on both.
fn used(cache: &Path) {
    let cancel = CancelToken::default();
    let index = GlobalIndex::new();
    index.load(&IndexStore::new(cache)).expect("load cache");
    let log = full_log(&index, &cancel);
    println!(
        "{} used of {} entries",
        log.len(),
        index.status().indexed_entries
    );
    let run = |text: &str, filter, usage: &Arc<UsageLog>| {
        let query = GlobalSearchQuery {
            text: text.to_owned(),
            filter,
            usage: Arc::clone(usage),
            ..Default::default()
        };
        index.query(&query, &cancel).elapsed_us as f64 / 1000.0
    };
    // A log that changed is looked up again: this is its first query after opening a file.
    let mut first: Vec<f64> = (0..21)
        .map(|_| run("", GlobalFilter::All, &Arc::new((*log).clone())))
        .collect();
    first.sort_by(f64::total_cmp);
    println!(
        "Look up a new log: p50 {:.2} ms | max {:.2} ms",
        first[10], first[20]
    );
    let none = Arc::default();
    let letters = [("a", GlobalFilter::All), ("in", GlobalFilter::All)];
    for (text, filter) in letters.into_iter().chain(QUERIES) {
        let mut times = [Vec::new(), Vec::new()];
        run(text, filter, &log);
        for _ in 0..101 {
            times[0].push(run(text, filter, &none));
            times[1].push(run(text, filter, &log));
        }
        let [without, with] = times.map(|mut times| {
            times.sort_by(f64::total_cmp);
            (times[50], times[95])
        });
        println!(
            "  query={text:<12} filter={filter:<10?} without p50 {:>6.2} p95 {:>6.2} ms | \
             with p50 {:>6.2} p95 {:>6.2} ms",
            without.0, without.1, with.0, with.1
        );
    }
    memory("after queries");
}

/// Files of the cache and the bytes in those that are not in `before`.
fn written_since(cache: &Path, before: &[PathBuf]) -> (Vec<PathBuf>, u64, usize) {
    let mut files = Vec::new();
    let (mut bytes, mut count) = (0, 0);
    for entry in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "bin") {
            if !before.contains(&path) {
                bytes += entry.metadata().map_or(0, |meta| meta.len());
                count += 1;
            }
            files.push(path);
        }
    }
    (files, bytes, count)
}

fn refresh(cache: &Path) {
    let cancel = CancelToken::default();
    let store = IndexStore::new(cache);
    let index = GlobalIndex::new();
    index.load(&store).expect("load cache");
    let roots = IndexRoots::discover();
    let (mut files, ..) = written_since(cache, &[]);
    let mut report = |label: &str, started: Instant, changed: bool| {
        let elapsed = started.elapsed();
        let (now, bytes, count) = written_since(cache, &files);
        println!(
            "{label:<14} {elapsed:>9.2?} | changed {changed:<5} | {count:>3} of {} segments \
             written, {:.1} MiB",
            now.len(),
            bytes as f64 / 1048576.0
        );
        files = now;
    };
    for round in 1..=2 {
        for tier in [IndexTier::Hot, IndexTier::Normal, IndexTier::Cold] {
            let update = store.begin_update().expect("cache directory in use");
            let started = Instant::now();
            let changed = index
                .refresh_tier(tier, &roots, Some(&update), &cancel)
                .expect("check");
            index.save(&update).expect("save cache");
            drop(update);
            report(&format!("{round}: {tier:?}"), started, changed);
        }
    }
    let probe = std::env::temp_dir().join("cajonera-index-probe.txt");
    std::fs::write(&probe, b"").expect("write probe");
    let mut changes = IndexChanges::default();
    changes.entry(&probe);
    let update = store.begin_update().expect("cache directory in use");
    let started = Instant::now();
    let changed = index
        .apply_changes(&changes, &roots, Some(&update), &cancel)
        .expect("apply");
    index.save(&update).expect("save cache");
    drop(update);
    report("one new file", started, changed);
    let _ = std::fs::remove_file(&probe);
    memory("after refresh");
}

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    match args.as_slice() {
        [mode, cache] if mode == "warm" => warm(cache),
        [mode, cache] if mode == "used" => used(cache),
        [mode, cache] if mode == "refresh" => refresh(cache),
        [mode, cache] if mode == "build" => build(cache, None),
        [mode, cache, root] if mode == "build" => build(cache, Some(root.clone())),
        _ => eprintln!(
            "usage: global_search_bench build <cache> [root] | warm <cache> | \
             used <cache> | refresh <cache>"
        ),
    }
}
