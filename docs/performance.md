# Performance baseline

Measured: 2026-12-11, on the Windows development machine.
Scope: a reproducible baseline, not a target-machine validation.

> **This is not the target machine's performance.** The development machine is a
> Ryzen 7 7800X3D with an RTX 4080 SUPER. The target is an HP Pavilion with an
> i7-1255U and Iris Xe, which was not available here. None of the numbers below
> validate the target. They exist to catch regressions and to show where time
> goes before the target machine can be measured.

## Windows figures shown in the READMEs (2026-12-31)

Cajonera 0.11.0 (default settings), RustyFiles 1.3.5, Arke 0.15.2 and Windows
File Explorer on Windows 11 x64, Ryzen 7 7800X3D, RTX 4080 SUPER, NVMe SSD,
Microsoft Defender on. The READMEs show a selection of the tests, not a full
ranking: memory use, for example, is not in the charts. The chart rows with an
asterisk do not show the 0.11.0 figures below but those of the
[engine in development](#windows-engine-in-development-2026-12-31-preliminary).

### Time until the window appears (3-run median)

From starting the process until its main window is visible, with the folder
already in the file cache. One run with 1,000,000 files.

| folder | Cajonera | RustyFiles | Arke | File Explorer |
|---|---|---|---|---|
| empty | 40 ms | 53 ms | 165 ms | 357 ms |
| 1,000 files | 44 ms | 59 ms | 167 ms | 375 ms |
| 10,000 files | 44 ms | 57 ms | 168 ms | 398 ms |
| 100,000 files | 46 ms | 54 ms | 171 ms | 615 ms |
| 1,000,000 files | 42 ms | 61 ms | 173 ms | 2,692 ms |
| 2,000 photos | 40 ms | 62 ms | 167 ms | 428 ms |

This is not the time until the folder is complete on screen. An earlier version
of this section gave 66 ms and 64 ms for that; the new session did not reproduce
them. Cajonera's window keeps changing until about 290 ms, when drawing passes
from the CPU to the GPU.

### File operations

| operation | Cajonera | RustyFiles | Arke | File Explorer |
|---|---|---|---|---|
| move 20,000 empty files (same drive) | 4.02 s | 8.95 s | 14.63 s | 70.06 s |
| permanent delete (20,011 files) | 0.66 s | 0.88 s | 0.77 s | 7.46 s |
| Recycle Bin (folder of 20,011 files) | 0.24 s | 0.25 s | 0.35 s | 3.02 s |
| copy one 2 GB file | 0.50 s | 0.46 s | not comparable | 0.45 s |
| copy 10,001 small files (40 MB) | 1.69 s | 1.41 s | not comparable | 18.98 s |
| copy 20,011 small files (154 MB) | 3.52 s | 3.15 s | 3.57 s | 43.69 s |

### Archives and listing

| operation | Cajonera | RustyFiles | Arke | File Explorer |
|---|---|---|---|---|
| extract ZIP (10,019 files, 25 MB to 128 MB) | 1.28 s | 1.62 s | 7.11 s | 28.62 s |
| extract 7z (10,000 files) | 2.03 s | 2.24 s | not measured | not measured |
| list and sort 100,000 files | 49.2 ms | 44.8 ms | 51.7 ms | not measured |
| list and sort 1,000,000 files | 521 ms | 532 ms | not measured | not measured |

- Cajonera and RustyFiles were timed through their file engines, without a
  window; File Explorer through the Windows shell; Arke through its own window.
- The Cajonera and RustyFiles operations are medians of 3 to 7 runs with a warm
  file cache. RustyFiles alternated the order with Cajonera, so neither always
  went first. Single runs: the RustyFiles move, the list of 1,000,000 files, and
  everything from Arke and File Explorer except the 2 GB copy (7 runs).
- The two listing rows for Cajonera come from a build made shortly before 0.11.0.
- The 2 GB copy depends on the state of the SSD's write cache. In sessions with
  other writes just before it, Cajonera took between 0.40 s and 7.9 s.
- Arke sets the final size of the 2 GB copy before it finishes writing, so its
  time cannot be compared. Its 10,001-file copy has no reliable measurement.

## Windows engine in development (2026-12-31, preliminary)

Not in any release. These are the rows with an asterisk in the README charts.
They come from the optimized file engine on top of `aed17916`, on the same
Windows computer as the section above. The copy series are short (three runs
each), so they can still change.

In those rows, the Arke figures and the File Explorer times for small files are
still the ones from the 0.11.0 session above. The two sessions are different, so
do not subtract one from the other.

Both programs were timed through their file engines, without a window, with a
warm file cache, new destinations on the same drive and default options. The
RustyFiles engine is a local build whose exact version was not recorded.

| operation | Cajonera | RustyFiles | runs |
|---|---|---|---|
| list and sort 100,000 files | 29.10 ms | 34.105 ms | 12 rounds, Cajonera first in all 12 |
| copy 10,001 small files | 1.292 s | 1.433 s | 3 pairs, Cajonera first in all 3 |
| copy 20,011 small files | 2.724 s | 3.097 s | 3 pairs, Cajonera first in all 3 |
| copy one 2 GiB file | 453.57 ms | 430.54 ms | 3 rounds; File Explorer 483.56 ms |

The 2 GiB copy has no stable winner between Cajonera and RustyFiles. The chart
uses the series where the three programs were timed together. Adding the next
series (six runs per engine), the medians were 427.87 ms and 429.14 ms, and
earlier runs had peaks above one second in both engines, still unexplained.

### Disk writes when copying a 2 GiB file

A separate series of three pairs, not in the README charts, where Cajonera took
422.73 ms and RustyFiles 412.57 ms. Medians of the bytes written according to
the Windows counter of the physical disk.

| engine | during the copy | in the 5 seconds after it |
|---|---|---|
| Cajonera | 2,048.1 MiB | 0.3 MiB |
| RustyFiles | 382.8 MiB | 407.2 MiB |

- Cajonera copies large files without the Windows file cache, which fits with the
  whole size being counted before the copy returns. With the cache, a copy can
  return while Windows still has writes to do.
- The counter covers the whole disk: it does not say which program wrote. The
  copy window also includes starting the test program and reading the counter.
- It is not a durability test. It does not show that the drive has emptied its
  own cache or that the data would survive a power cut.

### What changes in the engine

- **Listing:** one thread reads the next block of the folder while the previous
  one is turned into entries, and the entry numbers are only corrected when a
  hidden file was skipped.
- **Small files:** local files up to 64 KiB are copied without reserving their
  space first. If Windows rejects the option, the previous path is used.
- **Undo:** the check that later detects edited copies still reads every copied
  file's metadata, now in parallel.
- **Large files:** a single file is copied in blocks of 8 MiB.

The 30,013 copied files matched their originals by SHA-256, and a secondary NTFS
stream was preserved.

## Arch Linux target-machine check (2026-12-30)

Measured on the target Arch Linux laptop: kernel `7.3.8-arch1-1`, KDE Plasma on
Wayland, Intel Core i7-1255U (12 threads), Intel Iris Xe (`i915`), 15.3 GiB
RAM, ext4 on NVMe, `transparent_hugepage=always`. Release build (`c3f8238`,
Rune `36b98c2d`), isolated `XDG_CONFIG_HOME`/`XDG_DATA_HOME`, warm Mesa shader
cache unless noted.

### Wayland startup (3-run median, `WAYLAND_DEBUG=client` first `wl_surface.attach + commit`)

| scenario | `Auto`/GPU | `--renderer cpu` |
|---|---|---|
| empty folder — first Wayland frame | 43.3 ms | 55.1 ms |
| 100,000 files — first Wayland frame | 54.6 ms | 51.1 ms |
| 100,000 files — open until CPU idle | 202 ms | 151 ms |

### Memory and threads (before vs after Linux heap/THP tuning)

`PR_SET_THP_DISABLE`, `mallopt` (`M_ARENA_MAX=4`, `M_TRIM_THRESHOLD=128 KiB`,
`M_MMAP_THRESHOLD=128 KiB`), and `malloc_trim(0)` on `on_rest`,
`on_active_trim`, `on_memory_warning` and large listing transitions:

| scenario | before (`f47e8ef`) `RssAnon` / `VmRSS` | after (`c3f8238`) `RssAnon` / `VmRSS` / `Pss` | `AnonHugePages` | threads |
|---|---|---|---|---|
| empty GPU (cold Mesa shader cache) | 100.5 / 175.0 MiB | 52.7 / 127.6 MiB | 12.0 → 0.0 MiB | 35–36 |
| empty GPU (warm cache) | 16.9 / 85.6 MiB | 15.2 / 82.8 / 78.0 MiB | 0.0 MiB | 36 |
| empty `--renderer cpu` | 9.6 / 66.7 MiB | 9.6 / 66.7 / 63.9 MiB | 0.0 MiB | 30 |
| 20,000 files GPU | 22.8 / 91.6 MiB | 18.7 / 87.1 / 82.3 MiB | 0.0 MiB | 40 |
| 20,000 files `--renderer cpu` | 14.5 / 72.3 MiB | 13.5 / 69.8 / 66.9 MiB | 0.0 MiB | 35 |
| 100,000 files GPU | 35.6 / 104.9 MiB | 31.5 / 99.7 / 94.9 MiB | 0.0 MiB | 40 |
| 100,000 files `--renderer cpu` | 27.5 / 84.8 MiB | 26.1 / 82.5 / 79.7 MiB | 0.0 MiB | 34 |

### File operations on ext4 NVMe (`cajonera-core` release)

After adding safe Linux fast paths (`ioctl_ficlone` CoW reflink +
`copy_file_range` in 16 MiB chunks + parallel directory copy on
`crate::batch::pool()`):

| operation | before (`f47e8ef`) | after (`c3f8238`) |
|---|---|---|
| copy 10,000 small files (40 MB) | 24.326 s | 0.068 s |
| copy 20,000 files (150 MB) | 50.095 s | 0.151 s |
| copy 1×2 GiB file | 2.931 s | 2.705 s |
| permanent delete (20,000 files) | 0.135 s | 0.117 s |
| move 20,000 empty files (same disk) | 0.193 s | 0.214 s |
| extract ZIP (10,000 files, 25 MB) | 0.040 s | 0.036 s |
| list + sort 100,000 files (warm) | 39.9 ms | 41.5 ms (24.3 ms list + 17.3 ms sort) |
| unindexed disk search `*.so` in `/usr/lib` (6,417 hits) | — | 25.4 ms (first batch 1.6 ms) |

## 0.3.0 check (2026-12-24)

Same Windows development machine, release build with `rune/tooling`, real
window on a demo scene, 6 launches per scene, idle sampled over 15 s after the
sixth launch. Not the target machine.

| scene | first frame p50 (range) | RSS idle | private | CPU idle |
|---|---|---|---|---|
| `files` | 235 ms (226-290) | 115.5 MiB | 105.1 MiB | 0.10% |
| `large` (10k entries) | 228 ms (221-246) | 121.2 MiB | 109.4 MiB | 0.10% |

The first frame is much slower than the 32-42 ms of the 2026-12-11 baseline
below and exceeds its 100 ms budget. The cause has not been investigated.

## PC index in mapped segments (2026-12-29)

Same Windows development machine, `global_search_bench` in release, whole PC
(4.16 million entries), warm file cache. Each `warm` run is a new process. Not
Linux and not the target machine.

| | single file read into memory (`v1`) | mapped segments (`v2`) |
|---|---|---|
| size on disk | 220.9 MiB | 151.6 MiB |
| open the saved index | 233-236 ms | 5.8-6.7 ms |
| private memory once open | 238.5 MiB | 1.8 MiB |
| private memory after the queries | 241.1 MiB | 1.9-2.0 MiB |
| working set after the queries | 246.3 MiB | 145.7 MiB |
| peak private memory of a full scan | 400.9-402.5 MiB | 101.3-102.5 MiB |
| full scan | 10.1-10.8 s | 10.7-11.7 s |

The working set of `v2` is almost all mapped file pages, which the system can
drop without writing them anywhere. A refresh of a saved index used to hold the
old and the new one in private memory; now both are mapped files.

Query time stayed in the same range. Median of 21 runs, both measured in the
same minute:

| query | `v1` | `v2` |
|---|---|---|
| `cargo` | 12.8 ms | 12.6-13.3 ms |
| `readme`, documents | 10.9 ms | 10.2-10.6 ms |
| `src/main` | 16.9 ms | 13.2-13.5 ms |
| `png`, images (581k matches) | 32.9 ms | 20.3-20.7 ms |
| `budget 2026` | 4.6 ms | 5.7-6.0 ms |
| `cajonera`, folders | 3.4 ms | 4.4-4.7 ms |

The first query after opening `v2` took 20-21 ms, because it also brings the
pages in. Checking every checksum in the background took 36-39 ms. Not measured:
a cold file cache, a hard disk, Linux and macOS.

    cargo run --release -p cajonera-core --example global_search_bench -- build <cache>
    cargo run --release -p cajonera-core --example global_search_bench -- warm <cache>

### Refreshing it

Same machine, day and method, with 4.2 million entries. Before, a saved index
older than 180 s was replaced by a full scan (10-11 s, about 150 MiB written).

| | time | segments written |
|---|---|---|
| check of the personal folders | 209-263 ms | 0 of 88 |
| check of the other tiers of the home folder and drives | 62-74 ms | 0 of 88 |
| check of system, hidden and dependency folders | 5.1-6.2 s | 6 of 88 (14 MiB) |
| one new file that Cajonera knows about | 33 ms | 1 of 88 (1.2 MiB) |

Private memory after all of it was 5.3 MiB, with a peak of 29.5 MiB. The
folders that changed between checks were those of whatever else was running.
Saving a stamp per directory adds about 5 MiB on disk. The machine was in use,
so times vary between runs.

    cargo run --release -p cajonera-core --example global_search_bench -- refresh <cache>

## 0.5.4 startup investigation and core pool check (2026-12-25)

Same Windows development machine (Ryzen 7 7800X3D, RTX 4080 SUPER, Windows 11),
release build with `rune/tooling`, `CAJONERA_LAUNCH_MARKS=1` +
`RUNE_STARTUP_SPANS=1`, 6 warm windowed launches per scene via direct
`Process.Start` (`UseShellExecute = false`) after one warm-up launch. Not the
target HP Pavilion machine.

### First-frame regression root cause

Instrumenting `main()` before `app.run()` showed that launching a freshly built
58 MiB binary through PowerShell `Start-Process` spent **213-340 ms before the
first line of `main()` ran** (Windows AV/loader overhead on a new executable),
which accounted for the 228-235 ms numbers recorded on 2026-12-24. Once warm
and launched directly, `main()` enters at 8-9 ms and the first frame lands well
within the 100 ms budget.

Inside Cajonera's own pre-`run()` path, `crate::throw::create(&mut app)` took
3.1-3.8 ms warm (6-21 ms cold), >80% of pre-`run()` app code, because it
eagerly constructed an `OverlayHost` on every launch. Deferring it to lazy
creation via `AppHandle::overlay(...)` on first use reduced `loop.built` from
~16.2 ms to 12.0-12.1 ms warm. `report_launch_marks()` was also fixed to
snapshot `Instant::now()` once instead of calling `at.elapsed()` inside the
`println!` loop, eliminating backwards timestamp drift between printed marks.

### Warm windowed startup (before vs after lazy throw overlay + shell `memo()`)

| scene | `loop.built` p50 (range) | `frame.first.presented` p50 (range) | `input.ready` p50 (range) |
|---|---|---|---|
| `files` (before) | ~16.2 ms (15.6-16.4) | 46.4 ms (42.4-50.4) | 49.5 ms (46.7-54.3) |
| `files` (after) | 12.1 ms (11.4-13.9) | 50.8 ms (50.2-52.2) | 53.3 ms (52.6-54.5) |
| `large` (before) | ~16.2 ms | 44.9 ms (42.8-51.2) | 48.2 ms (45.8-54.9) |
| `large` (after) | 12.0 ms (11.4-13.9) | 56.0 ms (53.5-70.3) | 58.7 ms (55.9-72.6) |

### Real session thread count (bounded metadata Rayon pool)

Replacing Rayon's global `available_parallelism()` pool in
`crates/cajonera-core/src/fs/metadata.rs` (`fill_batch`) with a lazy bounded
pool (2-4 threads, `cajonera-meta-*`) reduced idle real-session threads on this
16-thread CPU from **49** (baseline) to **41** (RSS 129.0 MiB, private 123.6 MiB
after 5 s settle).

## Archives (2026-12-29)

`archive_bench` compresses a folder and extracts the result, for each format and level:

```bash
cargo run --release -p cajonera-core --example archive_bench -- <folder> <scratch dir> zip,rar normal
```

Data: 3336 files, 313 MB (source code, binaries, images and one 30 MB log). Same machine as
below, warm file cache, level Normal, time in seconds. "Before" is the same example with one
thread per operation.

| Format | Compress before | now | Extract before | now | Size, MB |
|---|---:|---:|---:|---:|---:|
| ZIP | 4.17 | 0.57 | 3.62 | 0.84 | 109.3 |
| tar.gz | 4.03 | 0.65 | 3.44 | 1.12 | 107.7 |
| tar.zst | 1.20 | 0.42 | 3.76 | 1.00 | 98.9 |
| tar.xz | 143.76 | 12.66 | 6.95 | 0.86 | 75.5 |
| 7z | 143.83 | 11.85 | 7.28 | 0.91 | 75.4 |
| RAR | – | 7.13 | – | 1.06 | 85.6 |

- Extracting is limited by how fast the file system creates files, not by decoding. On
  Windows the antivirus is most of that, and its cost depends on where the executable is: the
  same binary took twice as long from `target\release\examples` as from the temporary folder.
  Compare two builds from the same folder.
- The first run over files that are not in the cache took 42 s instead of 0.6 s for ZIP.
- "Before" for tar.xz and 7z was measured with both running at once.
- Peak memory: about 1.9 GB for tar.xz and 7z at Normal, 2.1 GB for 7z at Maximum and under
  600 MB for the other formats at any level.

## Reused preview processes (2026-12-29)

Time to render one file at 256 px, from request to PNG, with two requests at a time.
"Before" is the release build of `main` at `c49eed0`, which starts a process per request;
"new process" is the pool told to keep none, which separates the cost of the process from
the rest of the change. Medians; "after" is the range of three alternated runs.

| system | file | before | new process | after |
|---|---|---|---|---|
| Windows 11 | PDF, one text page | 13.5 ms | 13.3-13.8 ms | 4.3-4.4 ms |
| WSL2 (Arch) | PDF, the same | 9.1 ms | 8.9-9.3 ms | 2.9-4.1 ms |
| WSL2 (Arch) | PNG, 256 x 256 | 5.4 ms | 5.0-5.7 ms | 0.7-1.0 ms |
| WSL2 (Arch) | PNG, 6000 x 5000 | 105 ms | 87-99 ms | 78-92 ms |

A process waiting for its next request holds little: on Windows 2.0 MiB of private memory
when it starts, 3.7 MiB after 25 PDF pages and 7.5 MiB after 25 images of 30 megapixels
(94.7 MiB at the peak of one). In WSL2, 2.2, 6.8 and 7.2 MiB of private resident memory, and
its address space stayed under 171 MiB. The first request after 30 s without previews still pays
for a new process.

The Windows figures come from one development machine. WSL2 shares it and only compares
before and after; neither says how the target Linux machine performs. macOS was not measured.

```sh
cargo build --release -p cajonera
cargo run --release -p cajonera-core --example preview_pool_bench -- target/release/cajonera file.pdf
```

## What was measured

| Question | Measurement | Unit |
|---|---|---|
| Headless render of each scene | wall time of one process, `--snap --scene NAME --settle`, 20 reps | ms |
| Where startup time goes | Rune launch marks and startup spans | ms since process start |
| First usable window | marks `frame.first.presented`, `text.complete`, `input.ready` | ms since process start |
| Memory at rest | working set / private bytes while the window is idle | MiB |
| CPU at rest | process CPU time over a 15 s idle window | % of one core |
| Binary size | debug and release executables | MiB |
| Test cost | `cargo test -p cajonera` wall time and test-binary time | s |

## Machine, build and date

| | Development machine (measured) | Target machine (not measured) |
|---|---|---|
| CPU | AMD Ryzen 7 7800X3D, 8 cores / 16 threads | Intel i7-1255U (2P + 8E, 12 threads) |
| RAM | 31.2 GiB | unknown |
| GPU | NVIDIA GeForce RTX 4080 SUPER, driver 32.0.16.1088 | Intel Iris Xe (integrated) |
| OS | Windows 11 Pro 10.0.26300 | Arch Linux + KDE Plasma + Wayland |
| Rust | rustc 1.100.1, cargo 1.100.1 | same toolchain file |

- Repo state: no commits; all files untracked. Nothing was committed by the
  measurement.
- Release binary for headless runs: `cargo build --release -p cajonera --features rune/tooling`
  (release builds only accept `--snap`/`--tree`/... with Rune's `tooling` feature).
- Debug binary for tests and the debug size: `cargo build -p cajonera`.
- WSL2 (Arch, kernel 6.6.87.1, WSLg) was only used to syntax-check
  `scripts/measure.sh` and run `--check`. No WSL timing is reported: a
  virtualized CPU without the target GPU would not be target data.

## How to reproduce

Linux/WSL2/target, through the measurement runner:

```bash
scripts/measure.sh --check                       # environment and tools
scripts/measure.sh --scenes all --reps 20 --no-window --out /tmp/scenes.md
scripts/measure.sh --scenes large,files --scene large --tests --out /tmp/run.md
```

Windows (PowerShell), the commands the tables were built from:

```powershell
cargo build --release -p cajonera --features rune/tooling

# Headless scene wall time, repeated:
$exe = '.\target\release\cajonera.exe'
foreach ($scene in 'empty','files','large','error','files-light') {
    $ms = 1..20 | ForEach-Object {
        $sw = [Diagnostics.Stopwatch]::StartNew()
        & $exe --snap "$env:TEMP\snap.png" --scene $scene --settle --size 1100x720 --scale 1 2>$null | Out-Null
        $sw.Stop(); $sw.Elapsed.TotalMilliseconds
    }
    $s = $ms | Sort-Object
    '{0}: min {1:N1} p50 {2:N1} p95 {3:N1} max {4:N1}' -f $scene,$s[0],$s[9],$s[18],$s[-1]
}

# Launch marks for one run (windowed or headless):
$env:CAJONERA_LAUNCH_MARKS='1'; $env:RUNE_STARTUP_SPANS='1'
& $exe --snap "$env:TEMP\snap.png" --scene large --settle --size 1100x720 --scale 1

# RSS and CPU of a live window (close it afterwards):
$p = Start-Process -FilePath $exe -ArgumentList '--scene','large' -PassThru
Start-Sleep 10
$p.Refresh(); '{0:N1} MiB RSS, {1} threads' -f ($p.WorkingSet64/1MB), $p.Threads.Count
$p.CloseMainWindow() | Out-Null; $p.WaitForExit(10000) | Out-Null

# Sizes and tests:
Get-Item target\debug\cajonera.exe,target\release\cajonera.exe | ForEach-Object { '{0} {1:N1} MiB' -f $_.Name,($_.Length/1MB) }
Measure-Command { cargo test -p cajonera | Out-Host }
```

## Reading launch marks

`crates/cajonera/src/main.rs` gained a small, environment-gated reporter
(`CAJONERA_LAUNCH_MARKS=1`). It prints Rune's marks on the first presented frame
and again when the app exits:

```text
cajonera-mark frame.first.presented 32.929   # ms since process start
cajonera-span startup.hooks 8.816            # duration of an opt-in span
cajonera-note adapter NVIDIA GeForce RTX 4080 SUPER
```

- Marks come from `rune::marks::marks()`; spans pair `<step>.begin`/`.end`
  marks and come from `rune::marks::spans()`. `rune::process_age()` places them
  from the process's real start, so time before `main` is included.
- Spans are only recorded with `RUNE_STARTUP_SPANS=1` (or
  `rune::marks::record_spans()`); marks are always recorded.
- `--realtime` prints script marks (`rune-mark NAME T`), not launch marks, so
  it is not the way to read startup.
- With the variable unset the reporter does nothing.

## Results

### Headless scene wall time

One process per rep: startup, GPU init, scene build, layout, render, readback,
PNG write. `--size 1100x720 --scale 1`, `--settle`, n = 20.

| scene | min | p50 | p95 | max | mean |
|---|---|---|---|---|---|
| empty | 242.5 | 247.3 | 275.2 | 289.0 | 252.3 |
| files | 251.0 | 256.2 | 290.3 | 292.5 | 261.0 |
| large (10,000 entries) | 269.6 | 280.0 | 300.5 | 306.9 | 282.1 |
| error | 263.3 | 271.3 | 304.0 | 324.7 | 277.1 |
| files-light | 252.9 | 263.3 | 280.7 | 299.2 | 264.5 |

Rune's own summary from one marked run per scene (same binary):

| scene | GPU init | first frame (CPU) | layout nodes | glyphs |
|---|---|---|---|---|
| empty | 283.6 ms | 30.3 ms | 90 | 120 |
| files | 252.6 ms | 39.9 ms | 148 | 155 |
| large | 255.3 ms | 36.6 ms | 628 | 470 |
| error | 222.9 ms | 19.9 ms | 96 | 197 |
| files-light | 227.3 ms | 24.8 ms | 148 | 155 |

The app's own setup is tiny: `app.setup` -> `app.setup.done` was 0.03-0.05 ms
in the scene runs (1.98 ms in the real session). From process start to
`app.setup.done` - Rune's runtime startup, the scene/state build and fonts -
is 12.7-38.4 ms headless. GPU adapter and device setup was 223-314 ms: it
dominates the wall time, and it is framework/OS cost, not app code. The `large` scene costs about 24 ms of wall p50 over `files`
(280.0 vs 256.2), which is roughly the extra layout work (628 vs 148 nodes).

### Windowed startup (real window)

Five runs per scene, release binary. Values are ms since process start.
`files` run 0 was the first launch after the build (cold driver/shader caches);
the other runs are warm. `large` had no true cold run, so all five are shown.

| mark | files, cold | files, warm p50 (range) | large p50 (range) |
|---|---|---|---|
| window.created | 56.1 | 20.3 (20.1-21.1) | 26.5 (25.8-52.8) |
| frame.first.presented | 76.4 | 32.0 (31.8-37.9) | 41.7 (40.8-80.7) |
| text.complete | 76.4 | 32.0 (31.8-37.9) | 41.7 (40.8-80.7) |
| input.ready | 80.0 | 34.5 (34.3-40.5) | 44.0 (43.4-84.2) |
| gpu.adapter | 409.6 | 207.9 (205.3-218.3) | 226.6 (221.4-334.0) |
| gpu.device | 448.3 | 239.7 (237.1-251.1) | 255.9 (253.4-375.0) |
| frame.first.build | 720.2 | 508.3 (501.4-516.8) | 524.9 (522.7-643.3) |
| frame.first.on_display | 734.5 | 520.9 (511.4-531.7) | 537.6 (535.4-656.4) |

One real-session run (no scene, real config/session/home): first frame
presented at 37.1 ms, `input.ready` at 39.5 ms, GPU device at 303.2 ms, first
GPU frame built at 318.0 ms, on display at 333.9 ms.

Reading this:

- The first frame is presented in ~32 ms (files) / ~42 ms (large) warm, before
  the GPU is ready: Rune presents a CPU-first frame, then hands over to the GPU.
  `gpu.adapter`/`gpu.device` do **not** gate the first usable frame.
- The first GPU-built frame lands around 0.5 s. The gap between `gpu.device`
  and `frame.first.build` (~270 ms in these scene runs) is not covered by any
  span; no cause is proven here, so do not attribute it to app code.
- A cold first launch was about 2.4x slower to first frame (76.4 vs 32.0 ms)
  and about 1.9x slower to `gpu.device`. A true cold start (after reboot, cold
  file cache) could not be produced without admin rights.

### Memory and CPU at rest

Window held idle for 15 s after a 5 s settle, sampled every 500 ms. CPU is
percent of one core, from process CPU time, not per-sample noise.

| scenario | RSS | private | threads | CPU over 15 s |
|---|---|---|---|---|
| `--scene files` | 110.0 MiB | 102.2 MiB | 22 | 0.10% (15.6 ms) |
| `--scene large` (10k entries) | 123.6-124.5 MiB | 116.2-117.5 MiB | 22 | 0.21% (31.2 ms) |
| real session/home | 117.1-118.2 MiB | 109.4-110.6 MiB | 49 | 0.0% (0.0 ms) |

The scene runs skip the core (scenes mark startup Ready), hence 22 threads;
the real session starts the core's workers (49 threads). CPU at rest is
effectively zero: the scene runs spent 16-31 ms of CPU in 15 s, the real
session none in the sampled window.

### Binary size

| build | size |
|---|---|
| debug (`cargo build -p cajonera`) | 126.4 MiB (132,496,896 bytes) |
| release + `rune/tooling` (measured binary) | 57.9 MiB (60,737,024 bytes) |
| release without tooling (before the final marks patch) | 52.5 MiB (55,006,720 bytes) |

### Tests

`cargo test -p cajonera` on the final code: 118 passed, 0 failed, 0 ignored on both Windows and WSL2 (the full workspace is 563 passed on Windows and 598 on WSL2).
The test binary itself reports `finished in 0.36s`; the full cargo invocation
(including linking) took 20.8 s wall on a warm debug build.

## What could not be measured

- **Target hardware.** The HP Pavilion (i7-1255U, Iris Xe) was not available.
  No number here says anything about it.
- **Real GPU frame times at 60/120 Hz under interaction.** This needs input
  automation plus `--trace`/`--video` on the target; headless `--snap` is one
  offscreen frame, not a frame-rate measurement.
- **Real directory I/O.** The `large` scene is 10,000 synthetic entries in
  memory; it does not scan or stat a filesystem. No path argument exists yet to
  open a real 100k directory in the app, so that scenario is unmeasured.
- **True cold start.** Flushing the OS file cache and GPU shader caches needs
  admin rights or a reboot; the "cold" column is only the first run after a
  build.
- **Power/energy consumption.** No counters were available.
- **Wayland/KDE Plasma behavior.** Not measurable on Windows; WSLg is not a
  full Plasma session.
- **WSL2 timing.** Not reported: virtualized CPU, no target GPU.

## Observations backed by the numbers

1. GPU adapter/device setup is the dominant cost of a headless run
   (223-314 ms measured), and it happens after the first frame in windowed
   runs. That is Rune/OS cost, not Cajonera work.
2. The app's startup work is small: `app.setup` -> `app.setup.done` is
   0.03-0.05 ms in scene runs (1.98 ms real), process start to
   `app.setup.done` is 12.7-38.4 ms headless, and the 10k-entry scene adds
   ~24 ms of wall p50 over `files`.
3. Idle is quiet: 0-0.21% of one core over 15 s, and no growth of RSS while idle.
4. 10,000 entries cost ~14 MiB of RSS over the small scene (110 -> 124 MiB).
5. No obvious unnecessary work was found in Cajonera's startup or idle path,
   so no optimization was applied. The only unaccounted time is between GPU
   device ready and the first GPU frame, which is in Rune's handover, not in
   app code that these marks can see.

## Proposed budgets

Only regression guards justified by the measurements above, on this machine;
they are not target-machine budgets:

| budget | measured | proposed |
|---|---|---|
| warm first frame (`frame.first.presented`) | p50 32-42 ms | <= 100 ms |
| warm `input.ready` | p50 34-44 ms | <= 120 ms |
| idle CPU | <= 0.21% of one core | <= 0.5% |
| RSS with 10k entries | 124.5 MiB | <= 175 MiB |
| headless scene p95 | <= 324.7 ms | <= 400 ms |

A Pavilion-specific budget cannot be justified from these numbers; it needs a
measurement on that machine first.