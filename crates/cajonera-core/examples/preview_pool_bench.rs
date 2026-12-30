//! Compares one preview process per request with reused ones.
//!
//! `cargo run --release -p cajonera-core --example preview_pool_bench -- <cajonera> <file>
//! [requests] [threads]`. `<cajonera>` is a build of the app from this same source. Nothing
//! is written; the file is rendered at 256 px every time.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cajonera_core::worker_pool::{Pool, PoolLimits};

/// The 256 px class in `crates/cajonera/src/preview_worker.rs`.
const PX_256: u8 = 2;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [program, file, rest @ ..] = args.as_slice() else {
        eprintln!("usage: preview_pool_bench <cajonera> <file> [requests] [threads]");
        std::process::exit(2);
    };
    let number = |index: usize, default: usize| {
        rest.get(index)
            .and_then(|it| it.parse().ok())
            .unwrap_or(default)
    };
    let (requests, threads) = (number(0, 200), number(1, 2));
    // Alternated, so a change in the machine's load reaches both.
    for _ in 0..3 {
        for (name, kept) in [("one per request", 0), ("reused", 4)] {
            run(name, kept, program, Path::new(file), requests, threads);
        }
    }
}

fn run(name: &str, kept: usize, program: &str, file: &Path, requests: usize, threads: usize) {
    let pool = Pool::new(
        PathBuf::from(program),
        vec!["--cajonera-preview-worker".into(), "2".into()],
        PoolLimits {
            request: Duration::from_secs(8),
            cancel_grace: Duration::from_millis(50),
            idle: Duration::from_secs(30),
            kept,
            processes: 12,
        },
    );
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    let mut times: Vec<Duration> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut times = Vec::new();
                    while next.fetch_add(1, Ordering::Relaxed) < requests {
                        let start = Instant::now();
                        let reply = pool.request(PX_256, file, &|| false);
                        assert!(reply.is_ok_and(|it| it.status == 0), "the request failed");
                        times.push(start.elapsed());
                    }
                    times
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|it| it.join().expect("a request failed"))
            .collect()
    });
    let total = start.elapsed();
    times.sort_unstable();
    let at = |percent: usize| times[(times.len() - 1) * percent / 100];
    println!(
        "{name:>16}: {requests} in {total:.0?}, p50 {:.1?}, p95 {:.1?}, max {:.1?}",
        at(50),
        at(95),
        at(100),
    );
}
