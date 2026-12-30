# Cajonera 0.8.3

Cajonera 0.8.3 focuses on memory efficiency and Windows file-operation and
directory-listing throughput, building on the v0.8.2 pre-alpha release.

## Memory and responsiveness

- **On-demand PC index release:** Quick Open (`Ctrl+P`) loads the mapped PC
  search index on demand and releases its mappings 10 seconds after closing
  (waiting for any in-flight save while preserving incremental updates).
- **Bounded thumbnail and view caches:** off-viewport decoded thumbnails are
  capped at 16 MiB during active scrolling, released after 10 seconds idle or
  when the window is hidden, and per-folder view caches (`Photos` dimensions
  and `Details` text cache) are cleared on directory change, tab suspend and
  view mode switch.
- **Rune memory-trimming hooks:** wired `on_active_trim`, `on_rest` and
  `on_memory_warning` across windows so idle caches and background workers
  release memory promptly.
- **Interned listing strings:** `FileEntry` MIME and icon strings use bounded
  `SharedStr` interning, cutting memory in large directories.

## Windows file operations and large folders

- **Parallel directory copy:** new directory trees copy in parallel via
  `CopyFile2` with per-folder round-robin scheduling to avoid NTFS folder lock
  contention, `COPY_FILE_NO_BUFFERING` for large files and SMB compression
  requests on network shares.
- **Fast Recycle Bin:** local fixed NTFS/ReFS volumes write standard Windows
  v2 `$I` metadata records and rename folders/files into `$Recycle.Bin` in a
  single step, with transparent fallback for cloud placeholders, links and
  unsupported drives.
- **Parallel permanent delete and fast same-volume move:** bottom-up parallel
  deletion without redundant per-file `stat` calls, plus single-pass batch
  validation, counting and conflict pre-scan for same-drive moves.
- **Single-pass directory listing and parallel sorting:** Windows directory
  enumeration reads names and metadata in a single `NtQueryDirectoryFile` pass,
  and directories with 4,096 or more entries sort in parallel with `rayon`.

[Download Cajonera 0.8.3 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.8.3)
