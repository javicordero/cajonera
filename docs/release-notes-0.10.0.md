# Cajonera 0.10.0

Cajonera 0.10.0 brings a major performance and memory overhaul on Windows and Linux,
adds type-ahead selection, renderer selection, SMB server browsing, and sidebar tab
pinning. It is a pre-alpha.

## Performance and memory

- **Faster startup and large folders:** compact `FileEntry` layout with shared parent
  paths (`<= 96` bytes), inline 22-byte virtual list keys, contiguous sort-key arena,
  wave-streamed listings, startup prefetch, and bounded background worker pools cut
  working memory and cold/warm launch times across empty and 100,000-file folders.
- **Faster file operations on Windows:** memory-mapped per-directory ZIP extraction,
  parallel `CopyFile2` large-file copies, parallel NT-native folder search, SegmentHeap
  and delay-loaded DLLs, and `HeapOptimizeResources` trimming at rest.
- **Faster file operations and lower memory on Linux:** parallel `copy_file_range` /
  `FICLONE` reflink directory copies, `PR_SET_THP_DISABLE` with tuned `mallopt`
  thresholds, and `malloc_trim(0)` at rest.
- **Renderer preference:** choose between `Auto`, `GPU` and `CPU` rendering in
  Settings → Appearance or pass `--renderer auto|gpu|cpu` on the command line.

## Navigation and UI

- **Type-ahead selection:** type a name prefix in the file list, icons or columns view
  to jump directly to matching files and folders.
- **Pin tabs to the sidebar:** drag a tab onto a sidebar section to pin its folder.

## Network

- **SMB server browsing:** browse SMB servers directly and open share subfolders.

## Fixes

- Opening web links from bookmarks on Linux no longer blocks waiting for the browser,
  and the Arch `PKGBUILD` lists `xdg-utils`.

[Download Cajonera 0.10.0 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.10.0)
