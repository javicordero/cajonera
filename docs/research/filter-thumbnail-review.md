# Local folder filtering and thumbnail reuse

Review: 2026-12-20, Linux, Rune `45c195d2`. The filter benchmark covers the local model. Separate measurements below cover peak RSS of a single preview process.

## Findings and choices

- [Graft](https://github.com/anomalyco/graft/blob/b451434/apps/desktop/src/changes.rs)
  builds a filtered row index for a virtual list. Cajonera's `FilesHost`
  currently exposes contiguous entry slices, so converting every view to
  indexed access would change selection, navigation and metadata handling.
  Instead, `FilesPane::set_filter` retains existing matches in place when
  the new lowercase query contains the old one. On widening, it keeps the
  shared prefix and rebuilds from the first additional match. Unrelated
  edits still use a fresh scan. The first implementation cloned matches on every initial query. The second pass below avoids that copy for all-match queries.
- [Crypt](https://github.com/anomalyco/crypt/blob/1664397/apps/desktop/src/mail/dir.rs)
  separates row metadata revisions from general updates. In Cajonera, a
  change in text case alone leaves row keys intact. An insertion before
  existing rows changes the row version, while pure appends retain Rune's
  append-only path. See Rune's [key contract](https://github.com/anomalyco/rune/blob/45c195d24a0bd86f388a9f17d3a4446b45262c8f/crates/rune/src/el/virtual_rows/builders.rs).
  Filter changes also trigger a thumbnail scan even if the numeric viewport
  stays the same.
- [Strata](https://github.com/lgse/strata/blob/ec418e0ddc66f4c340c1471a5f7f1651f3b7e3a0/crates/strata-fs/src/app/browser/loading.rs)
  stages native batches and accumulates the remote tail. Cajonera already
  filters incoming batches separately and applies worker sort permutations
  in place. Keep that behavior. Profile frame times during bursty listings
  before adding a second staging buffer.
- `FilesState::accept_thumb` now uses the PNG cache eviction to release
  decoded pixels and all path associations for that key. Previously the
  65th distinct decode cleared all 64 decoded entries. The regression test
  inserts and decodes 256 distinct thumbnails and checks both maps after
  each insertion. Hard links can share a key: 64 is a limit on images,
  not a limit on distinct paths. Keeping hot pixels can use more memory
  immediately after eviction than clearing the entire cache.

## Reproduction

Run in a quiet environment with one build job:

```sh
CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test --locked --offline -j1 \
  -p cajonera filter_typing_timings -- --ignored --nocapture --test-threads=1
```

The baseline used the same test inserted before modifying the filter
(`90d49f8` file implementation). Each cell is the median of seven runs
in milliseconds for the **whole sequence**. `Photo` prefixes occur in 10%
of the synthetic entries; the other 90% start with `Report`. All end in
`.jpg`. Initial listing construction and clearing between runs are excluded.
The test profile is unoptimized, with the same CPU and memory limits before
and after. No timing threshold is enforced.

| Sequence | 10k before | 10k after | 100k before | 100k after |
| --- | ---: | ---: | ---: | ---: |
| Type `photo-0` from `p` | 11.77 | 2.80 | 108.89 | 26.44 |
| `.j` → `.jp` → `.jpg` | 7.96 | 5.14 | 83.55 | 51.08 |
| `photo` → `phot` → `pho` → `ph` → `p` | 6.99 | 6.63 | 79.95 | 66.23 |

Small differences can be noise. The first prototype only optimized
narrowing; deletion took 93.78 ms at 100k in that run. Reusing the prefix
was measured separately. See [the application measurement protocol](../performance.md)
for windowed and release measurements. These results do not explain past
system memory exhaustion during compilation.

## Second pass: bounded work

- Reuse the listing until the first excluded row, including when a streaming
  batch breaks an all-match filter. Widening can also return to the original
  listing. The source order, selection and cursor remain the reference.
- Resize RGB8 images before expanding to RGBA. Keep alpha-bearing images on
  the RGBA path. Codec version 2 separates the new output and limits from
  existing disk entries. Recheck the file key after rendering and drop path
  associations on a fresh listing. A truncated PNG missing its end marker
  is regenerated. Framing checks do not validate every compressed pixel.
- Linux runs text and thumbnail decoding in resource-limited processes.
  See [architecture §9](../architecture.md#9-thumbnails) for bounds. The
  parent uses a memfd so waiting for completion cannot fill a pipe.
- Collapse oversized watcher batches after suppression, consuming the tail
  for overflow. The unit test covers 10,000 mutations. A rescan still costs
  a directory read.
- Warm only the OS directory cache on stable selection. Cancellation and
  the time budget apply between operations; a blocking syscall can overrun.
  No navigation latency benefit has been established.

### Local observations before the subsequent UI changes

Using the same seven-run procedure above, the second pass at 100k took
12.77 ms for typing, 43.55 ms for extensions and 70.00 ms for deletion.
Deletion was slower than the first pass in this sample.

After integrating the UI changes and the widening fix, the same test gave
15.26, 51.33 and 70.83 ms at 100k (1.40, 5.01 and 6.95 ms at 10k). The
extension result is close to the first pass. System load varied across
runs, so differences between passes cannot be attributed to UI changes.

For synthetic opaque RGB PNGs, launch the dev executable with
`--cajonera-preview-worker 128 /absolute/path.png` and capture the Linux
child peak with `os.wait4` (redirect stdout to a file). One observation per
size and implementation, in KiB:

| Input | Expand first | Resize first |
| --- | ---: | ---: |
| 4000 × 3000 | 137288 | 77716 |
| 6000 × 4000 | 231012 | 113652 |

8192 × 4097 exceeded the pixel budget and returned status 3. These are
diagnostic samples, not release or whole-application measurements.

### Repeatable Linux smoke test

Build with `CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo build --locked -j1 -p cajonera`.
Run this Python 3 snippet from the repository root. It creates solid-color
fixtures in a temporary directory, prints width, height, exit code and peak
RSS (KiB), and checks the pixel boundary. Compression and pixel values may
differ from the original observations; compare identical fixtures across builds.

```python
import os, pathlib, struct, tempfile, zlib
exe = str(pathlib.Path("target/debug/cajonera").resolve())
def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
with tempfile.TemporaryDirectory() as root:
    source = pathlib.Path(root) / "rgb.png"
    for w, h in [(4000, 3000), (6000, 4000), (8192, 4097)]:
        header = struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)
        row = b"\0" + b"\x19\x57\xe3" * w
        compressor = zlib.compressobj(1)
        data = b"".join(compressor.compress(row) for _ in range(h)) + compressor.flush()
        source.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) +
                           chunk(b"IDAT", data) + chunk(b"IEND", b""))
        with tempfile.TemporaryFile() as output:
            pid = os.posix_spawn(exe, [exe, "--cajonera-preview-worker", "128", str(source)],
                                 os.environ, file_actions=[(os.POSIX_SPAWN_DUP2, output.fileno(), 1)])
            _, status, usage = os.wait4(pid, 0)
            code = os.waitstatus_to_exitcode(status)
            output.seek(0)
            print(w, h, code, usage.ru_maxrss)
            assert code == (3 if w * h > 32 * 1024**2 else 0)
            assert output.read(8) == (b"" if code else b"\x89PNG\r\n\x1a\n")
```

On the updated dev binary the snippet reported 73,656 and 108,748 KiB for
the two accepted sizes. The third exited with status 3.

### Window smoke test (2026-12-20)

Run a virtual KWin Wayland compositor with a private session bus without
service activation and separate HOME and XDG directories. Start the debug
binary with `CAJONERA_LAUNCH_MARKS=1` on a directory holding 12 distinct
copies of the 256 px product PNG and one invalid PNG. At six-second intervals
create 1,000 text files, remove them, then overwrite one image with the
128 px icon at the same path.

Rune reported `frame.first.on_display`. Cache counts were 12, 12, 12 and 13.
The final cache entry reflects the changed source key. All cached PNGs passed
chunk CRC and IDAT decompression checks. Inotify recorded a directory open
after each burst; the pane's exact visible row count was not sampled.
All 14 observed preview child PIDs had exited by the end. The isolated bus
lacked the accessibility service. This test does not cover desktop portals,
accessibility, normal session shutdown or performance on an unlocked desktop.
