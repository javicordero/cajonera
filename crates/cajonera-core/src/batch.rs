//! One lazy pool for listing, search, image probes and cleanup. Fall back to the
//! caller on spawn failure so Rayon never implicitly starts its global pool.
use rayon::prelude::*;
use std::sync::OnceLock;

pub(crate) fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism()
            .map_or(2, |n| n.get() / 2)
            .clamp(2, 4);
        match rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|index| format!("cajonera-batch-{index}"))
            .build()
        {
            Ok(pool) => Some(pool),
            Err(error) => {
                tracing::warn!(%error, "could not start the shared thread pool");
                None
            }
        }
    })
    .as_ref()
}

pub(crate) fn for_each<T: Sync>(items: &[T], f: impl Fn(&T) + Sync + Send) {
    if items.len() > 1
        && let Some(pool) = pool()
    {
        pool.install(|| items.par_iter().for_each(f));
    } else {
        items.iter().for_each(f);
    }
}

pub(crate) fn filter_map<T: Sync, R: Send>(
    items: &[T],
    f: impl Fn(usize, &T) -> Option<R> + Sync + Send,
) -> Vec<R> {
    if items.len() > 1
        && let Some(pool) = pool()
    {
        pool.install(|| {
            items
                .par_iter()
                .enumerate()
                .filter_map(|(i, item)| f(i, item))
                .collect()
        })
    } else {
        items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| f(i, item))
            .collect()
    }
}

#[test]
fn batches_preserve_order_and_use_the_same_bounded_pool() {
    let pool = pool().unwrap();
    assert!((2..=4).contains(&pool.current_num_threads()));
    let items = [1, 2, 3, 4];
    for_each(&items, |_| assert!(pool.current_thread_index().is_some()));
    let results = filter_map(&items, |i, item| {
        assert!(pool.current_thread_index().is_some());
        (i % 2 == 0).then_some(*item)
    });
    assert_eq!(results, [1, 3]);
}
