# Search latency on Linux

This comparison covers filename search on the Pavilion (i7-1255U, Arch
Linux 7.3.8-arch1-1, KIOXIA NVMe, ext4, Rust 1.100.1, release profile).
The baseline is `22d7792` with the same timing example copied in. The
local filter uses the existing `filter_typing_timings` test. These are
development measurements, separate from the historical Windows baseline.

## Scope and design

- [Graft's changes list](https://github.com/anomalyco/graft/blob/b451434/apps/desktop/src/changes.rs)
  filters indices for a virtual list. Its predicate lowercases each path.
  Cajonera compares ASCII bytes directly and keeps Unicode lowercasing
  for other names. It already virtualizes results.
  The shell now checks for nested hits only as batches arrive, so choosing
  row height no longer scans the whole result set on every redraw.
- [Rune Latest](https://github.com/anomalyco/rune/blob/45c195d24a0bd86f388a9f17d3a4446b45262c8f/crates/rune-core/src/latest.rs)
  delivers the latest request's answer. Cajonera needs multiple batches per
  query. Its existing search ID, generation and cancellation token handle
  replacement. A single worker now sends both batches and completion. The
  old forwarder could see channel closure before the summary was stored.
- Linux ordinary searches borrow names from `getdents` buffers through
  `rustix`. Only directories and matches need paths. Filesystems without a
  usable entry type still need a metadata lookup. UI hits omit size and
  modification time. Detailed searches retain them.
- CPU filtering can use the bytes already in each directory buffer and
  stop at the result cap. A GPU implementation would still need filesystem
  traversal, plus packing variable-length names and reading scores back.
  No GPU implementation was benchmarked. There is no persistent index.
- The first partial batch may split a formerly larger batch. Scores are
  unchanged; the visible order may differ because ranking is per batch.

A separate parity check used 11 queries against a small tree with
accented, Greek, CJK and invalid UTF-8 filenames, mixed case, a hidden
directory and a symlink back to the parent. Both versions returned the
same counts, digests and outcomes.

## Results (2026-12-20)

Recursive search, milliseconds. The first-batch columns are empty for
a search with no hits. Both capped cases stop at 10,000 matches.

| Tree | Query | Hits | First before | First after | Total before | Total after | Total speedup |
|---|---|---:|---:|---:|---:|---:|---:|
| Fixture | `report` | 10000 | 1.358 | 0.656 | 22.141 | 9.438 | 2.35× |
| Fixture | `needle` | 200 | 25.609 | 0.979 | 25.612 | 10.193 | 2.51× |
| Fixture | `zzzzz` | 0 | — | — | 26.067 | 10.528 | 2.48× |
| Fixture | `rpt` | 10000 | 1.288 | 0.788 | 22.443 | 11.087 | 2.02× |
| /usr/include | `string` | 289 | 15.88 | 1.674 | 19.344 | 12.586 | 1.54× |
| /usr/include | `vector` | 182 | 18.576 | 1.435 | 18.578 | 9.974 | 1.86× |
| /usr/include | `hpp` | 544 | 6.499 | 1.638 | 19.026 | 11.111 | 1.71× |

All seven comparisons agreed on the result digest, hit count and outcome.
The first-batch gains include earlier delivery of a smaller batch for
sparse queries. Full completion is the comparable measure of total work.

Local filtering, milliseconds per sequence. Each test takes the median of
seven repetitions. The table reports the median of five such runs after
one warm-up, alternating binary order.

| Entries | Sequence | Before | After | Speedup |
|---:|---|---:|---:|---:|
| 10,000 | Type `p` through `photo-0` | 0.613 | 0.422 | 1.45× |
| 10,000 | Type `.j` through `.jpg` | 1.299 | 0.587 | 2.21× |
| 10,000 | Delete from `photo` through `p` | 1.975 | 0.569 | 3.47× |
| 100,000 | Type `p` through `photo-0` | 6.283 | 3.091 | 2.03× |
| 100,000 | Type `.j` through `.jpg` | 13.485 | 4.167 | 3.24× |
| 100,000 | Delete from `photo` through `p` | 21.757 | 7.138 | 3.05× |

## Reproduction

Run from the repository root on the filesystem being measured:

```sh
set -eu
bench=$(mktemp -d)
mkdir "$bench/base"
git archive 22d7792 | tar -x -C "$bench/base"
mkdir -p "$bench/base/crates/cajonera-core/examples"
cp crates/cajonera-core/examples/search_latency.rs "$bench/base/crates/cajonera-core/examples/"
(cd "$bench/base" && cargo build --locked --release -p cajonera-core --example search_latency)
cargo build --locked --release -p cajonera-core --example search_latency
python3 scripts/compare-search.py "$bench/base/target/release/examples/search_latency" \
    target/release/examples/search_latency --headers /usr/include
# Run in each checkout for local filtering:
cargo test --release -p cajonera --bin cajonera filter_typing_timings -- --ignored --nocapture
```

The script creates 200 directories with 250 empty files each, one `needle`
and 249 `report` names per directory. `rpt` exercises fuzzy matching.
The second tree is machine-dependent. Each case warms up once, then runs
21 times per binary in alternating order. Times are medians from sending
`Command::Search` until receiving the first batch and `SearchDone`.
The example hashes sorted paths, names, kinds and scores after timing.
The script checks counts, hashes, completion, errors and cap status across
runs. The final change after timing preserves cancellation status when
a receiver disconnects during delivery; it only affects failed sends.
Use a stable tree. Disk caches are warm. Timings exclude keyboard
handling, presentation and drawing. Local filter times cover entire edit
sequences on an in-memory listing, including selection and row updates.
