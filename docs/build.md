# Building Cajonera

## Prerequisites

**All platforms**

- [rustup](https://rustup.rs/). The repository pins Rust **1.100.1** in `rust-toolchain.toml`, so rustup installs and selects it automatically.
- Git, to fetch the Rune dependency at its pinned rev.

**Linux (primary target)**

- libxkbcommon and Wayland client libraries (development packages).
- A working Vulkan graphics driver (Rune renders through wgpu).
- On Arch Linux the package declares `libxkbcommon` and `wayland` as dependencies (verified by real library load); install those packages.

**Windows x64 (build and packaging target)**

- rustup with the MSVC toolchain, the Visual Studio C++ build tools and the Windows SDK (its `rc.exe` embeds the executable icon when present).
- A native Perl such as [Strawberry Perl](https://strawberryperl.com/), which builds the static OpenSSL behind the Secret Folders database. The Perl of Git Bash does not work; if it comes first in `PATH`, set `OPENSSL_SRC_PERL` to the native `perl.exe`. Linux also needs `perl`; macOS uses its Security framework instead of OpenSSL. The first build takes several minutes longer on Windows.
- Inno Setup 6 for the per-user installer (`packaging/build-installer.ps1`).
- Windows x64 build/package support exists alongside the Linux target, and native Windows validation is done; the primary product target remains Linux.

## Clone

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
```

## Toolchain setup

```sh
rustup show
```

It should report `1.100.1` from `rust-toolchain.toml`. Rune is a git dependency pinned to one dev rev in the workspace `Cargo.toml`, and every `[patch.crates-io]` entry must use the same URL and rev.

## Build

```sh
cargo build --release -p cajonera
```

The binary is written to `target/release/cajonera` (`target\release\cajonera.exe` on Windows). For a debug build use `cargo build -p cajonera`; `cargo run -p cajonera` builds and runs.

## Packaging

Release packaging for both platforms follows the suite pattern (see [packaging/README.md](../packaging/README.md)):

```sh
# Linux, after cargo build --release --locked -p cajonera
bash packaging/linux/build-tarball.sh --skip-build
bash packaging/linux/build-deb.sh --skip-build
bash packaging/linux/build-rpm.sh --skip-build
bash packaging/linux/build-appimage.sh --skip-build   # needs linuxdeploy + appimagetool
```

```powershell
# Windows, after cargo build --release --locked -p cajonera
.\packaging\build-installer.ps1 -SkipBuild
```

Linux artifacts land in `packaging/linux/out/` and the Windows installer and portable ZIP in `packaging/out/`. The version comes from `[workspace.package]` in `Cargo.toml`; the workflow also checks `AppVersion` in `packaging/cajonera.iss`.

On Linux, with Nix flakes enabled:

```sh
nix build
nix run
nix develop
```

See [install.md](install.md#nix-flake).

## Rune dev loop

From `crates/cajonera` (where `rune.toml` lives):

- `rune dev` starts the dev loop. On Windows it is **watch-and-restart** (rebuild and relaunch on change). On Linux it can **hot patch** function bodies when Dioxus CLI `dx` 0.7.10 is installed; otherwise it falls back to restart. `--mode hot` / `--mode restart` force one.
- `rune check` verifies the Rune git/`[patch.crates-io]` pins and runs `cargo check`. It is part of the merge gate.
- `rune doctor` checks toolchain, platform and `dx`.

Note: an installed `rune` CLI older than the pinned rev may scaffold with older pins. Do not let it rewrite pins; keep the pins in version control.

## Tests

```sh
cargo test --workspace
```

All tests are inline `#[cfg(test)]` modules (there is no separate `tests/` directory yet). Last verified on 2026-12-12:

| Suite | Windows (this host) | WSL2 Arch Linux |
|---|---|---|
| `cargo test -p cajonera-core` (core) | 445 passed | 480 passed |
| `cargo test -p cajonera` (UI, Rune headless runtime) | 118 passed | 118 passed |
| `cargo test --workspace` (total) | 563 passed | 598 passed |

Both runs end with 0 failed and 1 ignored doc-test. The platform/integration modules (`mime`, `desktop`, `mounts`, `terminal`, `platform`) are part of the core totals. The Linux-only difference is expected: Unix permission, symlink, trash, desktop-entry and mount tests are `cfg`-gated and do not exist on Windows. The core suite uses real temporary directories; destructive tests never touch personal files.

Quality gates on 2026-12-12: `cargo fmt --check` is clean, `cargo check --workspace --all-targets` reports no warnings, and `cargo clippy --workspace --all-targets` reports 0 warnings on Windows; the workspace check is also OK on WSL2 Arch Linux.

### WSL2 note

Windows does not have Linux filesystem semantics. Before claiming Linux support, run the core tests under WSL2 with Arch Linux (permissions, symlinks, rename behavior, Trash). Keep a separate target directory: the Windows `target/` lives on `/mnt/c` (DrvFs) and mixing the two toolchains' artifacts is slow and error-prone.

```sh
wsl -d <distro>            # this dev host: archlinux
cd /mnt/c/Users/<you>/Desktop/cajonera
CARGO_TARGET_DIR=~/.cache/cajonera-wsl-target cargo test -p cajonera-core
```

## Headless Rune runs

Rune's headless flags need its `tooling` feature, in debug and release builds alike (it is not on by default). Without it the binary ignores them and opens a real window. They render with the real layout engine on a virtual clock, with no display server. The deterministic scenes are `empty`, `files`, `large` (10,000 entries), `error`, `files-light` and `home` (`--list-scenes` names them all):

```sh
# List the scenes
cargo run -p cajonera --features rune/tooling -- --list-scenes

# PNG snapshot of one scene
cargo run -p cajonera --features rune/tooling -- --snap out.png --scene files --size 1180x760 --scale 1

# The same scene in another language (scenes are in English otherwise)
CAJONERA_LANG=ja cargo run -p cajonera --features rune/tooling -- --snap out.png --scene files

# PNG snapshot of the shell
cargo run -p cajonera --features rune/tooling -- --snap out.png --size 1180x760 --scale 1

# Element/layout/accessibility tree as JSON
cargo run -p cajonera --features rune/tooling -- --tree tree.json --settle

# Scripted input, exporting every N frames
cargo run -p cajonera --features rune/tooling -- --script script.json --frames 24 --every 3 --strip strip.png

# The same in a release build
cargo run -p cajonera --release --features rune/tooling -- --snap out.png
```

## Troubleshooting

- **GPU/Vulkan:** if the window fails to open or renders black, update the Vulkan driver first. Rune renders through wgpu, which may pick a different adapter; the exact fallback behavior and environment variables are **unverified (TODO)**.
- **Headless stack overflow on Windows (debug):** the debug binary can overflow the stack in headless runs on Windows; raise the stack reserve of the built executable with `editbin /STACK:<bytes>` as a workaround, or use a release build.
- **Headless flags ignored:** `--snap`, `--tree` and `--script` only exist in builds compiled with `--features rune/tooling`.
- **Pin drift:** errors about conflicting Rune versions mean the `rune` dependency and the `[patch.crates-io]` entries disagree. Align every Rune line to one URL and one rev; `rune pins sync` is the intended tool, and `rune check` verifies the result.
- **Toolchain mismatch:** run `rustup show`; if 1.100.1 is missing, `rustup toolchain install 1.100.1`.
- **Cargo lock waits:** another build may hold the target lock. Let it finish instead of deleting `target/`.
