# Linux platform layer

Scope: `mime/`, `desktop/`, `mounts/`, `terminal/`, `platform/` in `crates/cajonera-core`. No Rune, no GUI toolkit, no shelling out with filenames.

## Modules and integration points

| Module | Files | Consumes | Produces |
|---|---|---|---|
| `mime` | `mime/mod.rs`, `mime/shared_mime.rs` | `mime_guess`, `infer`, `$XDG_DATA_{HOME,DIRS}/mime/globs2` | `MimeClassifier::classify(path)` / `classify_bytes(...)` → `model::MimeInfo` with `MimeSource` provenance |
| `desktop` | `desktop/mod.rs`, `entries.rs`, `icons.rs`, `launch.rs`, `mimeapps.rs` | `freedesktop-desktop-entry`, `freedesktop-icons`, `mimeapps.list`, `open`, `zbus` (portal), `terminal` | `DesktopApps` (handlers, default, open-with), `expand_exec`, `resolve_icon`, `open_path`, `open_url`, `launch_entry`, `mimeapps::set_default_application` |
| `mounts` | `mounts/mod.rs`, `mountinfo.rs`, `udisks2.rs` | `sysinfo::Disks`, `/proc/self/mountinfo`, `statvfs`, `zbus` (udisks2) | `snapshot() -> Vec<events::Volume>`, filtered `MountRecord`s, `spawn_listener`, `mount`, `unmount`, `eject` |
| `terminal` | `terminal/mod.rs` | `$TERMINAL`, `PATH` | `detect(...)`, `Terminal::argv(dir)` / `argv_for_command(...)`, `spawn(...)` |
| `platform` | `platform/mod.rs`, `unix.rs`, `windows.rs` | `xdg`, `directories`, `dunce`, `trash`, `open` | XDG/base dirs, user dirs, volume list, hidden attribute, trash availability, long-path display, default open |

`lib.rs` (owned by the core workstream) declares `pub mod mime; pub mod desktop; pub mod mounts; pub mod terminal; pub mod platform;`, so all of these files are part of the crate and their tests run in `cargo test -p cajonera-core`.

## Behaviour notes

- **MIME precedence:** specific magic > shared-mime-info > generic magic (zip, tar, gzip) > extension > `application/octet-stream`. Unknown reports `MimeSource::Extension` because `MimeSource` has no "unknown" variant. `xdg-mime` is not a workspace dependency, so shared-mime-info is read directly from `mime/globs2`/`globs` (filename globs only, no XML magic rules).
- **Desktop entries:** `Application` type, `Hidden` dropped, `NoDisplay` parsed but not offered, `TryExec` must be on `PATH`, `OnlyShowIn`/`NotShowIn` matched against `XDG_CURRENT_DESKTOP`. `Exec` is expanded by the crate's spec-compliant splitter into argv; it is never concatenated into a shell line.
- **Default app:** `[Default Applications]` → `[Added Associations]` → first handler. Writing goes through `mimeapps::set_default_application`, which backs up `mimeapps.list` to `mimeapps.list.bak`, writes atomically and only touches `$XDG_CONFIG_HOME/mimeapps.list`. The UI must confirm first; this layer never prompts.
- **Portal:** availability is a zbus `NameHasOwner` check for `org.freedesktop.portal.Desktop` on the session bus. `ashpd` is not a dependency, so the OpenURI portal is called directly over zbus. Files go through `OpenFile` with a file descriptor, because `OpenURI` rejects `file://` URIs. The result arrives in the `Response` signal, so the call waits for it on a thread of its own. The `open` (xdg-open) chain is used when the portal is missing or fails; cancelling the application chooser does nothing. Web links (bookmarks) go through `OpenURI` the same way, but the wait is bounded: a link counts as handed over after 5 seconds without an answer from the portal, or 2 seconds after starting a launcher that has not failed, because `xdg-open` can last as long as the browser.
- **Mounts:** Linux reads `/proc/self/mountinfo` and sysfs. Devices includes local block mounts and user-facing tmpfs. Network lists mounted SMB/CIFS, NFS, SSHFS and WebDAV shares and configured network automounts. A missing autofs trigger leaves a disabled row until the trigger or filesystem appears. An active trigger is opened on demand. Only eligible local filesystems receive `statvfs` capacity queries. The monitor checks mount notifications every five seconds and refreshes configuration and free space at least once a minute.
- **udisks2:** zbus 6 has no blocking API, so the listener thread drives the async ObjectManager signal stream with `zbus::block_on` and sends coalesced ticks over a channel. `mount`, `unmount` and `eject` call udisks2 methods on the system bus and may trigger a polkit prompt. Cajonera never edits `/etc/fstab` or mounts by itself.
- **Terminal:** configured template (`%d`) → `$TERMINAL` → `xdg-terminal-exec` → `konsole` → `gnome-terminal` → `kitty` → `alacritty` → `xterm`; each uses its documented form, generic ones run `sh -c 'cd <dir> && exec $SHELL'` with the directory shell-quoted. Spawn sets `current_dir` and a new process group.

## Verification status (2026-12-12)

The platform modules are part of the full core suite (`cargo test -p cajonera-core`):

- **Windows dev host:** 445 core tests pass (the UI suite is 118; the workspace total is 563, with 0 failed and 1 ignored doc-test). The Unix-only modules (`desktop`, most of `platform::unix`) are `cfg`-gated and do not run here.
- **WSL2 Arch Linux:** 480 core tests pass (the UI suite is 118; the workspace total is 598, with 0 failed and 1 ignored doc-test). This adds desktop entries, icon/launch stubs, Unix platform and udisks2 object-path tests.
- **Pending on the Pavilion (KDE Plasma + Wayland) or another real desktop:** Breeze icon lookup, actual terminal launch (`konsole`), udisks2 hotplug signals and polkit `mount`/`unmount`/`eject` prompts, portal `OpenFile`, trash, real mount table with USB drives, `statvfs` on network/automount points, inotify behaviour, and Wayland/CSD rendering. These runtime pieces are written but only compile-checked; no runtime claim is made here, and WSL2 is not target hardware.
