//! Release benchmark from Command::Search to UiEvent (no window).
use cajonera_core::{
    Command, Config, CoreHandle, Generation, SearchId, SearchQuery, UiEvent, Wake,
};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

struct Silent;
impl Wake for Silent {
    fn wake(&self) {}
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let root = PathBuf::from(args.next().expect("root directory"));
    let core = CoreHandle::start(Config::default(), Arc::new(Silent)).unwrap();
    for (i, arg) in args.enumerate() {
        let text = arg.into_string().unwrap();
        let id = SearchId(i as u64);
        let mut first = None;
        let mut results = Vec::new();
        let start = Instant::now();
        core.commands
            .send(Command::Search {
                id,
                root: root.clone(),
                query: SearchQuery {
                    text: text.clone(),
                    ..Default::default()
                },
                generation: Generation(i as u64),
            })
            .unwrap();
        loop {
            match core.events.recv_timeout(Duration::from_secs(60)).unwrap() {
                UiEvent::SearchBatch { id: got, hits, .. } if got == id => {
                    first.get_or_insert_with(|| start.elapsed());
                    results.extend(hits);
                }
                UiEvent::SearchDone {
                    id: got, outcome, ..
                } if got == id => {
                    let elapsed = start.elapsed();
                    // Early batches may have different boundaries; compare the complete set.
                    results.sort_unstable_by(|a, b| a.path.cmp(&b.path));
                    let mut hash = DefaultHasher::new();
                    for hit in &results {
                        (
                            &hit.path,
                            &hit.name,
                            hit.score,
                            std::mem::discriminant(&hit.kind),
                        )
                            .hash(&mut hash);
                    }
                    println!(
                        "{text} {} {} {} {:x} {outcome:?}",
                        first.unwrap_or_default().as_micros(),
                        elapsed.as_micros(),
                        results.len(),
                        hash.finish()
                    );
                    break;
                }
                _ => {}
            }
        }
    }
}
