//! The pool against real processes: this program is also the worker.

use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use cajonera_core::worker_pool::{MAX_REPLY, Pool, PoolError, PoolLimits, WorkerLimits, serve};

const WORKER: &str = "--worker";

/// Answers with the process id and the path.
const ECHO: u8 = 0;
/// Never answers.
const HANG: u8 = 1;
const CRASH: u8 = 2;
/// Crashes unless it is the first request of its process.
const CRASH_IF_REUSED: u8 = 3;
/// Answers with the status 7.
const FAIL: u8 = 4;
/// Keeps 48 MiB.
const LEAK: u8 = 5;
/// Prints before it answers.
const PRINT: u8 = 6;
/// Answers after 20 ms.
const SLOW: u8 = 7;
/// Answers with one byte too many.
const TOO_LONG: u8 = 8;
const PANIC: u8 = 9;
/// Answers once the given path exists.
const GATED: u8 = 10;

const REQUESTS: u32 = 20;
const LIMITS: PoolLimits = PoolLimits {
    request: Duration::from_secs(20),
    cancel_grace: Duration::from_millis(50),
    idle: Duration::from_secs(60),
    kept: 4,
    processes: 12,
};

fn worker() {
    let served = Cell::new(0);
    let mut kept = Vec::new();
    let limits = WorkerLimits {
        requests: REQUESTS,
        memory: 40 * 1024 * 1024,
    };
    let result = serve(limits, |kind, path| {
        served.set(served.get() + 1);
        match kind {
            HANG => loop {
                std::thread::sleep(Duration::from_secs(60));
            },
            CRASH => std::process::abort(),
            CRASH_IF_REUSED if served.get() > 1 => std::process::abort(),
            FAIL => return Err(7),
            LEAK => kept.push(std::hint::black_box(vec![1_u8; 48 * 1024 * 1024])),
            PRINT => println!("a library says hello"),
            SLOW => std::thread::sleep(Duration::from_millis(20)),
            TOO_LONG => return Ok(vec![0; MAX_REPLY + 1]),
            PANIC => panic!("expected by the test"),
            GATED => {
                let deadline = Instant::now() + Duration::from_secs(10);
                while !path.exists() {
                    if Instant::now() >= deadline {
                        return Err(1);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            _ => {}
        }
        let path = path.as_os_str().as_encoded_bytes();
        Ok([&std::process::id().to_le_bytes(), path].concat())
    });
    std::process::exit(i32::from(result.is_err()));
}

fn pool(limits: PoolLimits) -> Pool {
    let program = std::env::current_exe().expect("own path");
    Pool::new(program, vec![WORKER.into()], limits)
}

/// The process that answered.
fn ask(pool: &Pool, kind: u8) -> Result<u32, PoolError> {
    let reply = pool.request(kind, Path::new("x"), &|| false)?;
    assert_eq!(reply.status, 0);
    let (pid, path) = reply.bytes.split_at(4);
    assert_eq!(path, b"x");
    Ok(u32::from_le_bytes(pid.try_into().expect("four bytes")))
}

#[track_caller]
fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn a_worker_is_started_on_demand_and_reused() {
    let pool = pool(LIMITS);
    assert_eq!(pool.processes(), 0);
    let first = ask(&pool, ECHO).unwrap();
    assert_eq!(ask(&pool, ECHO).unwrap(), first);
    // An error the handler reports is an answer like any other.
    let reply = pool.request(FAIL, Path::new("x"), &|| false).unwrap();
    assert_eq!((reply.status, reply.bytes.len()), (7, 0));
    assert_eq!(ask(&pool, ECHO).unwrap(), first);
    assert_eq!(pool.processes(), 1);
}

fn names_arrive_whole() {
    let pool = pool(LIMITS);
    let mut names = vec!["/a/página 1\n.pdf".into(), "x".repeat(20_000).into()];
    #[cfg(unix)]
    names.push(std::os::unix::ffi::OsStringExt::from_vec(vec![b'a', 0xff]));
    #[cfg(windows)]
    names.push(std::os::windows::ffi::OsStringExt::from_wide(&[
        0x61, 0xd800,
    ]));
    for name in names {
        let name: std::ffi::OsString = name;
        let reply = pool.request(ECHO, Path::new(&name), &|| false).unwrap();
        assert_eq!(&reply.bytes[4..], name.as_encoded_bytes());
    }
}

fn a_blocked_request_stops_only_itself() {
    let pool = pool(LIMITS);
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let blocked: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| pool.request(HANG, Path::new("x"), &|| stop.load(Ordering::Relaxed)))
            })
            .collect();
        until("two blocked", || pool.processes() == 2);
        let other = ask(&pool, ECHO).unwrap();
        assert_eq!(ask(&pool, ECHO).unwrap(), other);
        assert!(blocked.iter().all(|it| !it.is_finished()));
        stop.store(true, Ordering::Relaxed);
        for it in blocked {
            assert!(matches!(it.join().unwrap(), Err(PoolError::Cancelled)));
        }
    });
    until("the blocked ones end", || pool.processes() == 1);
}

fn a_request_has_a_time_limit() {
    let limit = Duration::from_millis(400);
    let pool = pool(PoolLimits {
        request: limit,
        ..LIMITS
    });
    let first = ask(&pool, ECHO).unwrap();
    let start = Instant::now();
    assert!(matches!(ask(&pool, HANG), Err(PoolError::TimedOut)));
    assert!(start.elapsed() >= limit);
    until("the late one ends", || pool.processes() == 0);
    assert_ne!(ask(&pool, ECHO).unwrap(), first);
}

fn a_cancelled_request_that_ends_soon_keeps_its_worker() {
    let pool = pool(PoolLimits {
        cancel_grace: Duration::from_secs(2),
        ..LIMITS
    });
    let first = ask(&pool, ECHO).unwrap();
    let gate = std::env::temp_dir().join(format!("cajonera-worker-gate-{}", std::process::id()));
    let _ = std::fs::remove_file(&gate);
    let calls = Cell::new(0);
    // Not cancelled when it starts, cancelled the next time it is asked. The worker waits
    // for the gate file, so cancellation is observed while waiting regardless of timing.
    let reply = pool
        .request(GATED, &gate, &|| {
            let observed = calls.replace(calls.get() + 1) > 0;
            if observed {
                std::fs::write(&gate, b"go").expect("write the gate");
            }
            observed
        })
        .expect("ends within cancel_grace");
    let _ = std::fs::remove_file(&gate);
    assert_eq!(reply.status, 0);
    assert!(
        calls.get() >= 2,
        "cancellation must be observed while waiting"
    );
    assert_eq!(ask(&pool, ECHO).unwrap(), first);
    assert!(matches!(
        pool.request(ECHO, Path::new("x"), &|| true),
        Err(PoolError::Cancelled)
    ));
}

fn a_crash_costs_one_answer() {
    let pool = pool(LIMITS);
    for kind in [CRASH, PANIC, PRINT, TOO_LONG] {
        let first = ask(&pool, ECHO).unwrap();
        assert!(matches!(ask(&pool, kind), Err(PoolError::Died)), "{kind}");
        assert_ne!(ask(&pool, ECHO).unwrap(), first);
    }
    // What an earlier request left behind is not the fault of this one.
    let first = ask(&pool, ECHO).unwrap();
    assert_ne!(ask(&pool, CRASH_IF_REUSED).unwrap(), first);
}

fn a_worker_is_replaced_after_its_share_or_when_it_keeps_memory() {
    let pool = pool(LIMITS);
    let first = ask(&pool, ECHO).unwrap();
    for _ in 1..REQUESTS {
        assert_eq!(ask(&pool, ECHO).unwrap(), first);
    }
    let second = ask(&pool, ECHO).unwrap();
    assert_ne!(second, first);
    assert_eq!(ask(&pool, LEAK).unwrap(), second);
    assert_ne!(ask(&pool, ECHO).unwrap(), second);
}

fn unused_workers_are_closed() {
    let pool = pool(PoolLimits {
        idle: Duration::from_millis(300),
        kept: 2,
        ..LIMITS
    });
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| ask(&pool, SLOW).unwrap());
        }
    });
    until("only two are kept", || pool.processes() <= 2);
    until("all closed", || pool.processes() == 0);
    ask(&pool, ECHO).unwrap();
    until("closed again", || pool.processes() == 0);
}

fn processes_are_bounded() {
    let pool = pool(PoolLimits {
        processes: 1,
        ..LIMITS
    });
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let blocked =
            scope.spawn(|| pool.request(HANG, Path::new("x"), &|| stop.load(Ordering::Relaxed)));
        until("one blocked", || pool.processes() == 1);
        assert!(matches!(ask(&pool, ECHO), Err(PoolError::Spawn(_))));
        stop.store(true, Ordering::Relaxed);
        assert!(blocked.join().unwrap().is_err());
    });
    until("it ends", || pool.processes() == 0);
    ask(&pool, ECHO).unwrap();
}

fn a_missing_program_is_an_error() {
    let pool = Pool::new("/no/such/program".into(), Vec::new(), LIMITS);
    assert!(matches!(ask(&pool, ECHO), Err(PoolError::Spawn(_))));
    assert_eq!(pool.processes(), 0);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some(WORKER) {
        worker();
    }
    let tests: &[(&str, fn())] = &[
        (
            "a_worker_is_started_on_demand_and_reused",
            a_worker_is_started_on_demand_and_reused,
        ),
        ("names_arrive_whole", names_arrive_whole),
        (
            "a_blocked_request_stops_only_itself",
            a_blocked_request_stops_only_itself,
        ),
        ("a_request_has_a_time_limit", a_request_has_a_time_limit),
        (
            "a_cancelled_request_that_ends_soon_keeps_its_worker",
            a_cancelled_request_that_ends_soon_keeps_its_worker,
        ),
        ("a_crash_costs_one_answer", a_crash_costs_one_answer),
        (
            "a_worker_is_replaced_after_its_share_or_when_it_keeps_memory",
            a_worker_is_replaced_after_its_share_or_when_it_keeps_memory,
        ),
        ("unused_workers_are_closed", unused_workers_are_closed),
        ("processes_are_bounded", processes_are_bounded),
        (
            "a_missing_program_is_an_error",
            a_missing_program_is_an_error,
        ),
    ];
    let list = args.iter().any(|a| a == "--list");
    let ignored = args.iter().any(|a| a == "--ignored");
    let exact = args.iter().any(|a| a == "--exact");
    let mut filters: Vec<&str> = Vec::new();
    let mut after_dashdash = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if after_dashdash {
            filters.push(arg);
            i += 1;
            continue;
        }
        if arg == "--" {
            after_dashdash = true;
            i += 1;
            continue;
        }
        if matches!(
            arg,
            "--color"
                | "--format"
                | "--skip"
                | "--test-threads"
                | "--logfile"
                | "--shuffle-seed"
                | "-Z"
        ) {
            i += 2;
            continue;
        }
        if !arg.starts_with('-') {
            filters.push(arg);
        }
        i += 1;
    }
    let matches = |name: &str| {
        filters.is_empty()
            || filters
                .iter()
                .any(|f| if exact { name == *f } else { name.contains(f) })
    };
    if list {
        if !ignored {
            for (name, _) in tests {
                if matches(name) {
                    println!("{name}: test");
                }
            }
        }
        return;
    }
    for (name, func) in tests {
        if matches(name) {
            let start = Instant::now();
            func();
            println!("test {name} ... ok ({:.0?})", start.elapsed());
        }
    }
}
