# scripts/ - fixtures and measurements

Reproducible tooling for Cajonera tests and benchmarks (W15). Both fixture
generators create the same layout, so a run on this Windows host and a run in
WSL2/Linux can be compared.

```
scripts/
├── gen-fixtures.ps1   Windows host (Windows PowerShell 5.1+ / pwsh)
├── gen-fixtures.sh    Linux / WSL2 (bash)
├── measure.sh         measurement runner for the real target machine
└── README.md          this file
```

## Fixture layout

| Set | Contents |
|---|---|
| `empty/` | empty directory |
| `small-100/` | 100 files (count parameterized) |
| `medium-10k/` | 10,000 files |
| `large-100k/` | 100,000 files |
| `deep/` | ~50 nested levels, a file per level plus one at the bottom |
| `mixed/` | Unicode names, spaces, hidden dotfiles/dirs, two large files (10 MB), symlinks and a read-only file (Unix), junction/read-only on Windows when permitted |
| `photos/` | 200 small PNGs when an image tool exists, otherwise plain files plus `NOTE.txt` |

Directory names embed the actual count (`small-10` when `-SmallCount 10`),
using `k`/`m` suffixes for round thousands.

## Safety

Both scripts only write inside the target directory you pass and refuse
dangerous roots:

- drive roots (`C:\`, `/`), `$HOME` / `%USERPROFILE%`, or any parent of them;
- system directories (`C:\Windows`, `Program Files`, `ProgramData`, `/usr`,
  `/etc`, `/var`, `/mnt`, ...), including Windows dirs under WSL `/mnt/<drive>`.

The target is always an explicit argument; nothing defaults to a personal
folder.

## Idempotency

Each run records what it generated in `<target>/.cajonera-fixtures.json`
(Windows) or `<target>/.cajonera-fixtures/manifest` (Linux). Re-running with
the same parameters skips finished sets; changing a size or passing
`-Recreate` / `--recreate` regenerates the affected set.

## Examples

Windows (PowerShell):

```powershell
# full default tree (slow for large-100k on NTFS)
.\scripts\gen-fixtures.ps1 -Target D:\fixtures\cajonera

# quick run for tests
.\scripts\gen-fixtures.ps1 -Target D:\fixtures\quick -Sets small,deep,mixed `
    -SmallCount 10 -DeepLevels 5 -LargeFileMb 1

# force regeneration
.\scripts\gen-fixtures.ps1 -Target D:\fixtures\quick -Sets small -SmallCount 10 -Recreate
```

Linux / WSL2:

```bash
# full default tree
scripts/gen-fixtures.sh --target /var/tmp/cajonera-fixtures

# quick run
scripts/gen-fixtures.sh --target /var/tmp/cajonera-quick \
    --sets "small deep mixed" --small 10 --deep-levels 5 --large-file-mb 1

# force regeneration
scripts/gen-fixtures.sh --target /var/tmp/cajonera-quick --sets small --small 10 --recreate
```

Verification:

```bash
find /var/tmp/cajonera-quick -maxdepth 1 -mindepth 1 | sort
find /var/tmp/cajonera-quick/small-10 -type f | wc -l
```

## Search comparison (`compare-search.py`)

It takes two release builds of the `search_latency` example, the baseline
and the candidate, and compares time to first batch and to completion for the
same queries. Run the comparison from
the filesystem to be measured; it creates and removes 50,000 empty files
under a temporary directory there.

## Measuring (`measure.sh`)

A reproducible measurement runner for the real target machine
(Arch Linux + KDE Plasma + Wayland). It records the environment (kernel, CPU,
RAM, GPU driver, session, git state), builds the release binary, runs the app
against a fixture with `RUST_LOG` tracing, samples process RSS, thread count
and CPU from `/proc/<pid>/status` and `/proc/<pid>/stat`, and writes a
timestamped markdown report plus raw `.app.log` and `.samples.tsv` sidecars.

```bash
# environment/tool check (works on WSL2, no target numbers)
scripts/measure.sh --check

# measure against a fixture, explicit output path
scripts/measure.sh --fixture /var/tmp/cajonera-fixtures/medium-10k --out /var/tmp/cajonera-report.md

# write the report under docs/ (only when explicitly asked)
scripts/measure.sh --fixture /var/tmp/cajonera-fixtures/large-100k --report-docs

# reuse an already built binary
scripts/measure.sh --fixture /var/tmp/cajonera-fixtures/small-100 --out /tmp/r.md --bin target/release/cajonera --no-build --duration 10
```

**Status: skeleton.** The app does not emit tracing spans yet
(`docs/architecture.md` §14), so the startup/first-listing section is a
placeholder. Scroll/search/copy scenarios need Wayland input automation and are
marked TODO in the report. WSL2 numbers are never reported as target
performance.