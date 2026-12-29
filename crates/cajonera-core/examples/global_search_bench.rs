//! Benchmark for the PC-wide global search index (`GlobalIndex`):
//! cold indexing, binary disk cache save/load, and parallel query latency.
//!
//! Run with:
//! `cargo run --release -p cajonera-core --example global_search_bench`

use std::path::PathBuf;
use std::time::Instant;

use cajonera_core::ids::CancelToken;
use cajonera_core::search::{GlobalFilter, GlobalIndex, GlobalSearchQuery};

fn main() {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(cajonera_core::platform::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));

    println!("Benchmarking GlobalIndex on: {}", root.display());
    let index = GlobalIndex::new();
    let cancel = CancelToken::default();

    let t0 = Instant::now();
    index.build_from_roots(vec![root], vec![], vec![], vec![], &cancel, |_| {});
    let index_elapsed = t0.elapsed();
    let status = index.status();
    let rate = status.indexed_entries as f64 / index_elapsed.as_secs_f64().max(1e-6);
    println!(
        "Cold index: {} entries in {:.2?} ({:.0} entries/sec)",
        status.indexed_entries, index_elapsed, rate
    );

    // Measure binary cache save & warm load latency.
    let cache_path = std::env::temp_dir().join("cajonera-bench-index.bin");
    let ts = Instant::now();
    index.save_to_file(&cache_path).expect("save cache");
    let save_elapsed = ts.elapsed();
    let cache_mb = std::fs::metadata(&cache_path)
        .map(|m| m.len() as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0);

    let warm = GlobalIndex::new();
    let tl = Instant::now();
    let loaded = warm.load_from_file(&cache_path).expect("load cache");
    let load_elapsed = tl.elapsed();
    let _ = std::fs::remove_file(&cache_path);
    println!(
        "Disk cache: {:.1} MiB | save {:.2?} | warm load {} entries in {:.2?}",
        cache_mb, save_elapsed, loaded, load_elapsed
    );

    let queries = [
        ("cargo", GlobalFilter::All),
        ("readme", GlobalFilter::Documents),
        ("src/main", GlobalFilter::All),
        ("png", GlobalFilter::Images),
        ("budget 2026", GlobalFilter::All),
        ("cajonera", GlobalFilter::Folders),
    ];

    for (q, filter) in queries {
        let query = GlobalSearchQuery {
            text: q.to_owned(),
            filter,
            ..Default::default()
        };
        let res = warm.query(&query, &cancel);
        println!(
            "  query={q:<14} filter={filter:<10?} -> {:>6} matches (top {:>3}) in {:>5} us ({:.2} ms)",
            res.total_matches,
            res.hits.len(),
            res.elapsed_us,
            res.elapsed_us as f64 / 1000.0
        );
    }
}
