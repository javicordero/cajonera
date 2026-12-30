//! Parallel Windows recursive search backed by `cajonera_winshare::fast_fs::search_tree_nt`.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use crossbeam_channel::bounded;

use crate::model::EntryKind;
use crate::search::matcher::NameMatcher;

use super::{Scan, SearchMatch};

const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

enum Msg {
    Hit(SearchMatch),
    EarlyFlush(crossbeam_channel::Sender<bool>),
}

pub(super) fn walk(scan: &mut Scan<'_>, root: &Path) {
    scan.summary.scanned += 1;
    let options = scan.job.options();
    if options.max_depth == Some(0) {
        return;
    }
    let query = options.text.clone();
    let smart_case = options.smart_case;
    let max_depth = options.max_depth;
    let show_hidden = options.show_hidden;
    let cancel_flag = scan.job.cancel.flag();
    let stop_local = AtomicBool::new(false);
    let scanned_live = AtomicU64::new(0);
    let early_at = if matches!(scan.sink, super::Sink::Ui(..)) {
        1024
    } else {
        0
    };

    let (tx, rx) = bounded::<Msg>(512);

    let stats = std::thread::scope(|scope| {
        let cancel_ref = &cancel_flag;
        let stop_ref = &stop_local;
        let scanned_ref = &scanned_live;
        let worker = scope.spawn(move || {
            let tx = tx;
            cajonera_winshare::fast_fs::search_tree_nt(
                root,
                cajonera_winshare::fast_fs::SearchNtOptions {
                    max_depth,
                    show_hidden,
                    early_flush_at: early_at,
                },
                cancel_ref,
                scanned_ref,
                || {
                    let mut m = NameMatcher::new(&query, smart_case);
                    move |name: &str| {
                        if stop_ref.load(Ordering::Relaxed) {
                            return None;
                        }
                        m.score(name)
                    }
                },
                |maybe_hit| {
                    if stop_ref.load(Ordering::Relaxed) {
                        return false;
                    }
                    let Some(hit) = maybe_hit else {
                        let (ack_tx, ack_rx) = bounded::<bool>(1);
                        if tx.send(Msg::EarlyFlush(ack_tx)).is_err() {
                            return false;
                        }
                        return ack_rx.recv().unwrap_or(false);
                    };
                    let is_dir = (hit.attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
                    let is_reparse = (hit.attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
                    let kind = if is_reparse {
                        EntryKind::Symlink
                    } else if is_dir {
                        EntryKind::Dir
                    } else {
                        EntryKind::File
                    };
                    let hidden = (hit.attrs & FILE_ATTRIBUTE_HIDDEN) != 0
                        || hit
                            .name
                            .as_encoded_bytes()
                            .first()
                            .is_some_and(|&b| b == b'.');
                    let readonly = Some((hit.attrs & FILE_ATTRIBUTE_READONLY) != 0);
                    let size = (!is_dir).then_some(hit.size);
                    let modified = (hit.mtime_100ns >= UNIX_EPOCH_TICKS).then(|| {
                        let since = hit.mtime_100ns - UNIX_EPOCH_TICKS;
                        UNIX_EPOCH
                            + Duration::new(since / 10_000_000, ((since % 10_000_000) * 100) as u32)
                    });

                    let matched = SearchMatch {
                        hidden,
                        readonly,
                        path: hit.path,
                        name: hit.name,
                        parent: hit.parent,
                        kind,
                        size,
                        modified,
                        score: hit.score,
                    };
                    tx.send(Msg::Hit(matched)).is_ok()
                },
            )
        });

        for item in rx {
            scan.summary.scanned = scan
                .summary
                .scanned
                .max(1 + scanned_live.load(Ordering::Relaxed));
            match item {
                Msg::Hit(matched) => {
                    if !scan.push_match(matched) {
                        stop_local.store(true, Ordering::Relaxed);
                        break;
                    }
                }
                Msg::EarlyFlush(ack_tx) => {
                    let keep_going =
                        scan.summary.delivered > 0 || (scan.flush() && !scan.cancelled());
                    let _ = ack_tx.send(keep_going);
                    if !keep_going {
                        stop_local.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            }
        }
        worker.join().unwrap_or_default()
    });

    scan.summary.scanned = 1 + stats.scanned;
    scan.summary.errors = scan.summary.errors.saturating_add(stats.errors);
    if scan.job.is_cancelled() {
        scan.summary.cancelled = true;
    }
}
