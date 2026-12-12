# Anomaly organization: Rune apps and tools survey

Research date: 2026-12-11. Host: Windows 11, x86_64-pc-windows-msvc.
Scope: every public repository of the Anomaly GitHub organization as published on
https://github.com/anomalyco?tab=repositories, with a deep dive into the repos built with or
around **Rune** (https://github.com/anomalyco/rune), the Rust UI framework.

Method: the org listing and repository metadata were read from
https://github.com/anomalyco?tab=repositories and the public GitHub REST listing
(`api.github.com/orgs/anomalyco/repos`, pages 1-2, 101 repos at survey time). Every Rust
repository that could plausibly use Rune was shallow-cloned (`git clone --depth 1`) into a
temporary directory outside the Cajonera repo, then `Cargo.toml` manifests were searched for
Rune dependencies. Rune-based repos were read at the file level. No third-party repo was modified
and no build was run; test counts below are grep counts of `#[test]`-style attributes over `*.rs`
files and are approximate, not `cargo test` results. Commit hashes and dates are the shallow
clone HEAD at survey time.

Related Cajonera research already in this repo: `docs/research/rune.md` (framework API survey)
and `docs/research/file-managers.md`. OpenCode's Rune desktop client (`opencode-rune`) is covered
by a separate agent and is only classified here, not analyzed again.

---

## 1. Repository inventory

All 101 public repositories at survey time, alphabetical. "Rune" marks repositories that
depend on Rune (verified in a `Cargo.toml`). "Class" is this survey's best-effort label from the
repository's own description and contents: framework, app, tool, library, demo, docs,
template, or other.

| Repo | Lang | Archived | Rune | Class | What it is (GitHub description, shortened) |
|---|---|---|---|---|---|
| [agents-benchmark](https://github.com/anomalyco/agents-benchmark) | TypeScript | archived | - | tool | - |
| [anomaly-rune-ui](https://github.com/anomalyco/anomaly-rune-ui) | Rust | - | **yes** | library | Alpha shared Anomaly UI components and showcase built on Rune |
| [astro-sst](https://github.com/anomalyco/astro-sst) | TypeScript | - | - | library | - |
| [bank](https://github.com/anomalyco/bank) | TypeScript | - | - | app | A tiny currency for your Slack |
| [bellhop](https://github.com/anomalyco/bellhop) | TypeScript | - | - | app | Bellhop: realtime support sites where people report issues and agents answer them (blhp.ap |
| [blackout](https://github.com/anomalyco/blackout) | TypeScript | - | - | app | BLACKOUT — a top-down multiplayer stealth/office shooter in the browser. WebGPU, TypeScrip |
| [browse](https://github.com/anomalyco/browse) | TypeScript | - | - | tool | Let your AI agents use your real browser: an MCP server and a Chromium extension |
| [browser-control](https://github.com/anomalyco/browser-control) | TypeScript | archived | - | tool | Local browser driver for trusted agents: control your existing Chromium browser through a  |
| [bun-ffi-structs](https://github.com/anomalyco/bun-ffi-structs) | TypeScript | - | - | library | Define and pack/unpack C-style structs with memory layout control for FFI calls. |
| [bun-yoga](https://github.com/anomalyco/bun-yoga) | TypeScript | - | - | library | - |
| [cef-builds](https://github.com/anomalyco/cef-builds) | Shell | - | - | infra | CEF built from source with the proprietary codecs (H.264, AAC) |
| [clip](https://github.com/anomalyco/clip) | Rust | - | **yes** | app | Clip: double-tap ⌃ to record your screen, trim, crop and paste. A Rune app for macOS. |
| [crypt](https://github.com/anomalyco/crypt) | Rust | - | **yes** | app | A local-first mail client: a server on each of your machines, any app as a window onto it. |
| [deadbolt](https://github.com/anomalyco/deadbolt) | Rust | - | **yes** | app | - |
| [demo-ai-app](https://github.com/anomalyco/demo-ai-app) | TypeScript | - | - | demo | Sample AI movies app built with ❍ Ion |
| [demo-notes-app](https://github.com/anomalyco/demo-notes-app) | TypeScript | - | - | demo | Source for the demo notes app in the SST Guide |
| [effect-http-recorder](https://github.com/anomalyco/effect-http-recorder) | TypeScript | archived | - | library | Record and replay Effect HTTP and WebSocket traffic with deterministic cassettes |
| [extension](https://github.com/anomalyco/extension) | Go | archived | - | tool | - |
| [fiend](https://github.com/anomalyco/fiend) | TypeScript | - | - | other | - |
| [flicks](https://github.com/anomalyco/flicks) | Rust | - | **yes** | app | A lightweight Plex alternative in Rust: Flicks servers own your folders, the Flicks app me |
| [freenextjsforjim.biz](https://github.com/anomalyco/freenextjsforjim.biz) | TypeScript | - | - | app | It's free Next.js Jim! |
| [furiten](https://github.com/anomalyco/furiten) | Rust | - | **yes** | app | Spaced repetition flascards |
| [ghostty-web](https://github.com/anomalyco/ghostty-web) | TypeScript | - | - | library | Ghostty for the web with xterm.js API compatibility |
| [graft](https://github.com/anomalyco/graft) | Rust | - | **yes** | app | Graft — GitHub Desktop rebuilt 1:1 in Rust with Rune |
| [grim](https://github.com/anomalyco/grim) | TypeScript | - | - | other | Don't think for yourself |
| [guide](https://github.com/anomalyco/guide) | SCSS | - | - | docs | Repo for guide.sst.dev |
| [harbor](https://github.com/anomalyco/harbor) | Python | - | - | framework | Framework for evaluating and improving agents  |
| [haunt-archive](https://github.com/anomalyco/haunt-archive) | Zig | archived | - | library | - |
| [hex](https://github.com/anomalyco/hex) | Rust | - | **yes** | app | Local voice dictation for mac, windows and linux |
| [hokum](https://github.com/anomalyco/hokum) | Rust | - | **yes** | app | Notifications for Wayland that look like they belong on a computer from this decade. Drawn |
| [homebrew-tap](https://github.com/anomalyco/homebrew-tap) | Ruby | - | - | packaging | - |
| [ideal-stack-preview](https://github.com/anomalyco/ideal-stack-preview) | TypeScript | archived | - | demo | - |
| [identity](https://github.com/anomalyco/identity) | - | archived | - | docs | SST logo and brand guidelines |
| [ion](https://github.com/anomalyco/ion) | TypeScript | archived | - | framework | Moved to https://github.com/sst/sst |
| [isocast](https://github.com/anomalyco/isocast) | Rust | - | - | app | Free, open-source OBS alternative for Mac: scenes and sources, every source recorded as it |
| [isserverlessready](https://github.com/anomalyco/isserverlessready) | Astro | - | - | app | Source for isserverlessready.com |
| [jobmail](https://github.com/anomalyco/jobmail) | TypeScript | - | - | app | File job applications into Git: Cloudflare Email Routing + Worker commits each email and i |
| [justice](https://github.com/anomalyco/justice) | TypeScript | - | - | library | A small paragraph justification engine and typography playground |
| [knobs](https://github.com/anomalyco/knobs) | TypeScript | - | - | library | Keyboard-first tuning panels for React, Solid, DOM and remote values |
| [kysely-data-api](https://github.com/anomalyco/kysely-data-api) | TypeScript | - | - | library | - |
| [lerna-yarn-starter](https://github.com/anomalyco/lerna-yarn-starter) | JavaScript | archived | - | template | SST monorepo starter that uses Lerna and Yarn Workspaces. |
| [models.dev](https://github.com/anomalyco/models.dev) | TypeScript | - | - | library | An open-source database of AI models. |
| [monorepo-template](https://github.com/anomalyco/monorepo-template) | TypeScript | archived | - | template | SST v3 monorepo template |
| [net-tools](https://github.com/anomalyco/net-tools) | - | - | - | library | Cross platform, networking utilties in Rust |
| [nightmail](https://github.com/anomalyco/nightmail) | TypeScript | - | - | app | Nightmail: email, finally fixed. |
| [niri](https://github.com/anomalyco/niri) | - | - | - | app | A scrollable-tiling Wayland compositor. |
| [oc-plugin-rainbow](https://github.com/anomalyco/oc-plugin-rainbow) | TypeScript | archived | - | plugin | Theme-aware rainbow post-processing for the OpenCode TUI. |
| [openauth](https://github.com/anomalyco/openauth) | TypeScript | - | - | library | ▦ Universal, standards-based auth provider. |
| [opencode](https://github.com/anomalyco/opencode) | TypeScript | - | - | app | The open source coding agent. |
| [opencode-ai-sdk-provider](https://github.com/anomalyco/opencode-ai-sdk-provider) | TypeScript | - | - | library | OpenCode inference provider for the AI SDK |
| [opencode-android](https://github.com/anomalyco/opencode-android) | Kotlin | archived | - | app | OpenCode for Android. |
| [opencode-bench](https://github.com/anomalyco/opencode-bench) | TypeScript | archived | - | tool | - |
| [opencode-beta](https://github.com/anomalyco/opencode-beta) | - | - | - | app | - |
| [opencode-console-cli](https://github.com/anomalyco/opencode-console-cli) | TypeScript | - | - | tool | Connect Claude Code, Codex, Pi, DeepSeek Harness and Hermes Agent to an OpenCode Console w |
| [opencode-drive](https://github.com/anomalyco/opencode-drive) | TypeScript | - | - | tool | - |
| [opencode-github-copilot](https://github.com/anomalyco/opencode-github-copilot) | TypeScript | archived | - | plugin | - |
| [opencode-mobile](https://github.com/anomalyco/opencode-mobile) | Swift | - | - | app | OpenCode for iOS and Android, the notification relay and shared packages |
| [opencode-plugin-lane](https://github.com/anomalyco/opencode-plugin-lane) | TypeScript | - | - | plugin | Lane copy-on-write worktree strategy for OpenCode V2 |
| [opencode-pty](https://github.com/anomalyco/opencode-pty) | Rust | - | - | tool | - |
| [opencode-rune](https://github.com/anomalyco/opencode-rune) | Rust | - | **yes** | app | OpenCode (Rune) desktop client and embeddable Rune session crates |
| [opencode-sdk-go](https://github.com/anomalyco/opencode-sdk-go) | Go | archived | - | library | - |
| [opencode-voice](https://github.com/anomalyco/opencode-voice) | TypeScript | archived | - | plugin | OpenCode plugin for text-to-speech using ElevenLabs v3 with expressive audio tags |
| [opencode-zed-extension](https://github.com/anomalyco/opencode-zed-extension) | - | archived | - | tool | OpenCode Zed Extension (powered by OpenCode's ACP support) |
| [openmono](https://github.com/anomalyco/openmono) | TypeScript | - | - | design | OpenMono, a monospace family for code and terminals. 90 styles, code ligatures, SIL OFL 1. |
| [opentui](https://github.com/anomalyco/opentui) | TypeScript | - | - | framework | OpenTUI is a library to build terminal user interfaces (TUI) |
| [opentui-index](https://github.com/anomalyco/opentui-index) | MDX | - | - | docs | OpenTUI packages |
| [opentunnel](https://github.com/anomalyco/opentunnel) | Rust | - | - | tool | - |
| [phonecall](https://github.com/anomalyco/phonecall) | TypeScript | - | - | app | Let your agent make phone calls: Grok Voice + Twilio on Cloudflare, with mid-call question |
| [provider](https://github.com/anomalyco/provider) | TypeScript | archived | - | library | - |
| [psychoscript](https://github.com/anomalyco/psychoscript) | Rust | - | - | library | A confined JavaScript runtime for programs that call schema-described tools |
| [pulumi-namecheap](https://github.com/anomalyco/pulumi-namecheap) | TypeScript | archived | - | library | - |
| [pulumi-planetscale](https://github.com/anomalyco/pulumi-planetscale) | Go | archived | - | library | - |
| [pulumi-railway](https://github.com/anomalyco/pulumi-railway) | Go | - | - | library | A library allowing providers built with the Terraform Plugin SDK to be bridged into Pulumi |
| [pulumi-sst](https://github.com/anomalyco/pulumi-sst) | Go | archived | - | other | Boilerplate showing how to create a native Pulumi provider |
| [pulumi-supabase](https://github.com/anomalyco/pulumi-supabase) | Go | archived | - | library | - |
| [radiant](https://github.com/anomalyco/radiant) | TypeScript | - | - | app | Agent-native financial data hub with Plaid sync, non-destructive overlays, rules, SQL quer |
| [rift](https://github.com/anomalyco/rift) | Rust | - | - | tool | - |
| [rune](https://github.com/anomalyco/rune) | Rust | - | **yes** | framework | Rune: Native UI framework |
| [scoop-bucket](https://github.com/anomalyco/scoop-bucket) | - | archived | - | packaging | - |
| [serverless-stack-resources-sample](https://github.com/anomalyco/serverless-stack-resources-sample) | JavaScript | archived | - | demo | A sample SST app deploying the notes app resources from the Serverless Stack guide. |
| [slack-support](https://github.com/anomalyco/slack-support) | JavaScript | archived | - | tool | A Slack bot built with SST to help the SST team answer questions in Slack. |
| [social-cards](https://github.com/anomalyco/social-cards) | HTML | - | - | app | An SST app that dynamically generates social cards. |
| [spaceman](https://github.com/anomalyco/spaceman) | Rust | - | **yes** | app | A macOS tiling window manager with stable logical windows |
| [sqr](https://github.com/anomalyco/sqr) | TypeScript | archived | - | app | Spotify Quarterly Report |
| [sst](https://github.com/anomalyco/sst) | TypeScript | - | - | framework | Build full-stack apps on your own infrastructure. |
| [sst-start-demo](https://github.com/anomalyco/sst-start-demo) | JavaScript | archived | - | demo | A simple SST app to demo the new `sst start` command |
| [sst-weekly-repos](https://github.com/anomalyco/sst-weekly-repos) | TypeScript | archived | - | demo | Repos from the SST Weekly streams |
| [strobe](https://github.com/anomalyco/strobe) | Rust | - | - | tool | Measure and explain performance: web pages, Electron apps, Bun/Node, any process. Agent-na |
| [tear](https://github.com/anomalyco/tear) | TypeScript | - | - | library | Deterministic simulation and model-based testing. Verify your code. |
| [telemetry](https://github.com/anomalyco/telemetry) | TypeScript | - | - | app | An SST app that stores the telemetry data collected by the SST CLI. |
| [terminal-control](https://github.com/anomalyco/terminal-control) | Rust | - | - | tool | - |
| [textjs](https://github.com/anomalyco/textjs) | TypeScript | - | - | framework | A React framework for apps that render in the browser console. |
| [torpedo](https://github.com/anomalyco/torpedo) | Go | - | - | tool | Connect to databases in private VPCs securely the easy way - no VPN required |
| [totem](https://github.com/anomalyco/totem) | Rust | - | **yes** | app | Research for a Rust home automation platform where everything is a plugin. |
| [transcribe.cpp](https://github.com/anomalyco/transcribe.cpp) | - | - | - | library |  ggml speech-to-text inference for 16+ model families |
| [tree-sitter-clojure](https://github.com/anomalyco/tree-sitter-clojure) | C | - | - | library | Clojure(Script) grammar for tree-sitter |
| [tree-sitter-vue](https://github.com/anomalyco/tree-sitter-vue) | Tree-sitter Query | - | - | library | Vue.js grammar for tree-sitter |
| [tutorial-links-app](https://github.com/anomalyco/tutorial-links-app) | TypeScript | archived | - | demo | Source for the links app that we build in the SST tutorial. |
| [v1-conf](https://github.com/anomalyco/v1-conf) | HTML | - | - | app | An SST app powering the SST 1.0 Conf website. |
| [v2](https://github.com/anomalyco/v2) | TypeScript | - | - | framework | SST v2 |
| [zed-extensions](https://github.com/anomalyco/zed-extensions) | JavaScript | archived | - | tool | Extensions for the Zed editor |

Counts: 101 public repos, 13 of them Rune-based (`rune`, `opencode-rune`, `anomaly-rune-ui`,
`clip`, `crypt`, `deadbolt`, `flicks`, `furiten`, `graft`, `hex`, `hokum`, `spaceman`, `totem`).
The org is dominated by the OpenCode ecosystem, the older SST/serverless projects, and a large
Rust product cluster (Rune, Deadbolt, Flicks, Hex, Hokum, Spaceman, Totem, Crypt, Graft, Clip,
Furiten).

---

## 2. The Rune ecosystem map

Rune is the framework; the apps consume it as a **git dependency pinned to a `dev` revision**
(there are no releases; `README.md` in `anomalyco/rune` says "Rune is pre-release. Pin a rev of
`dev`"). Every app repeats Rune's `[patch.crates-io]` block (winit, wgpu-hal, naga,
sctk-adwaita, parley_engine, and sometimes the AccessKit adapters) at the same revision, because
Cargo does not inherit patches from a dependency (`crates/rune/README.md`, "Depending on Rune").

Rune revision pinned by each repo at survey time (from the repo's root or app `Cargo.toml`):

| Repo | Rune rev | Evidence |
|---|---|---|
| `rune` (HEAD) | `e96b0bc6d50835276eb0370464ccffea7d7f8d3b` | `git ls-remote` / clone HEAD |
| `anomaly-rune-ui` | `70a8c662286cc929b531cfde0514b4a1c1649c43` | root `Cargo.toml` |
| `clip` | `563be4feacd80ab4b507a6deaef93afe1879321a` | `Cargo.toml` |
| `crypt` | `bc05f817ed19488a10a6f1a928cc0521c1c70c75` | root `Cargo.toml` |
| `deadbolt` | `bf6616fc3af46630df484c61aa16000740ae1e15` | root `Cargo.toml` |
| `flicks` | `e450c92b26a6bf4a85304f6ee4a2fe5d55db617b` | root `Cargo.toml` |
| `furiten` | `77dd9132` (vendored, patched) | `apps/desktop/Cargo.toml`, `vendor/rune/README.md` |
| `graft` | `1f3a963069563315d5488fd8d3c26270d870f40c` | root `Cargo.toml` |
| `hex` | `ba5908636fc9d4dae6a3fd40ba67d495bb36c260` (patch block) | root `Cargo.toml` |
| `hokum` | `49acd141a7839c30f9fed5b18499547b71c70887` | `Cargo.toml` |
| `spaceman` | `dbe04be337a7072e7ed16dee5e01a266c13c2b87` | root `Cargo.toml` |
| `totem` | `bf7682489c4a43f17a3208f6a2523d1848565ab3` | `apps/totem-ui/Cargo.toml` |
| `opencode-rune` | pinned in its manifests | not analyzed here (separate agent) |

The spread (12+ different revs) is itself a lesson: there is no shared "Rune version" across the
org. Each app bumps deliberately and carries its own patch block. `anomaly-rune-ui`'s
`Cargo.toml` states it plainly: "Rune is git-pinned and bumped deliberately. Every Rune crate
comes from the same rev, and the `[patch.crates-io]` block below must move with it."

Vertical stack visible across the org:

- **Framework:** `rune` (with `rune-kit`, `rune-headless`, `rune-i18n`, `rune-motion`,
  `rune-taffy`, `rune-present`, `procwatch`, ... inside its workspace).
- **Shared UI layer:** `anomaly-rune-ui` (alpha, internal, git-pinned only), built on `rune`,
  `rune-headless` and `rune-kit`, using `rune-theme-opencode` as its palette.
- **Apps:** `opencode-rune`, `crypt`, `deadbolt`, `flicks`, `furiten`, `graft`, `hex`, `hokum`,
  `clip`, `spaceman` (Rune for its agent HUD/settings), `totem` (Rune for its UI crate).
- **Companion infrastructure:** `procwatch` (process footprint/CPU, inside the Rune repo),
  `strobe` (performance measurement, not Rune-based), `transcribe.cpp` (speech inference used by
  Hex), `cef-builds` (CEF builds, used where an embedded browser is needed).

---

## 3. Per-repo notes

### 3.1 `rune` - framework
https://github.com/anomalyco/rune · MIT (`LICENSE`) · Rust · HEAD `e96b0bc`, 2026-12-12.

- **Purpose:** native GPU-rendered Rust UI framework with its own renderer, text, layout and
  springs; targets macOS, Windows, Linux, iOS, Android and web.
- **Layout:** root workspace with 37 crates under `crates/` (`rune`, `rune-core`, `rune-gpu`,
  `rune-text`, `rune-taffy`, `rune-present`, `rune-motion`, `rune-kit-core`, `rune-kit`,
  `rune-headless`, `rune-i18n`, `rune-cli`, `procwatch`, ...), ~40 examples under `examples/`,
  research notes under `research/` (38 documents), performance notes under `perf/`, a `vendor/`
  directory for patched crates (winit, wgpu-hal, naga, sctk-adwaita, parley_engine), plus
  `site/`, `www/`, `themes/`, `tools/`, `scripts/`, `ios/`.
- **Architecture:** documented in `ARCHITECTURE.md`. Single-thread frame model today: input,
  `poll`, views, Taffy layout, animation sampling and painting run on the caller's thread;
  three narrower paths run on worker threads (Android Vulkan submit, macOS overlay present,
  opt-in retained-layer presentation). Background work uses `rune::task::spawn` (shared worker
  pool), `rune::task::serve` (long-lived services) and `rune::Latest` (latest-wins debounced
  requests, `crates/rune-core/src/latest.rs`). Views never run just to animate.
- **Performance-relevant findings:** `research/33-real-bottlenecks.md` measured four real Rune
  apps and found the frames that miss the 8.3 ms budget "come from rebuilding too much, not from
  Taffy or Parley": shaping was 0-3.5% of main-thread busy time and Taffy 0-7.4%. The worst
  frames re-run a whole view after a small change; a virtual-window shift re-runs the whole
  view; paint re-emits every visible glyph each frame (21-37% of a scroll frame); a blocking
  read on the main thread "looks like a fast frame unless wall time is logged next to CPU
  time". `perf/streaming-commit.md` documents a 3,000-row virtual list with 25 mounted rows:
  retaining mounted keys and preserving row key allocations cut a commit from 169 to 118
  allocations. `research/09-agent-native-and-perf-targets.md` proposes deterministic headless
  verification and 120 Hz budgets (8.333 ms per frame, one million virtualized rows as a
  benchmark).
- **Testing:** extensive (grep found ~20,985 test attributes across 7,333 `.rs` files - a
  rough count, not a test run), plus `rune-ref` (a scalar CPU reference renderer for
  differential testing) and headless tooling (`--snap`, `--tree`, `--script`, `--trace`,
  `--video`, `--html`).
- **Maintenance:** very active (HEAD a day after the survey date), pre-release, no PRs
  ("We don't take pull requests" - `README.md`).

### 3.2 `anomaly-rune-ui` - shared component kit
https://github.com/anomalyco/anomaly-rune-ui · MIT declared in `Cargo.toml`
(`[workspace.package] license = "MIT"`; no `LICENSE` file at survey time) · Rust · HEAD
`9c7545e`, 2026-12-11 · 77 `.rs` files, ~340 test attributes.

- **Purpose:** Anomaly's shared UI layer on Rune: settings rows, keycaps, shortcut recorder,
  modals, ⌘K palette, permission rows, About pane, one theme. README: "Alpha, internal.
  Git-pinned only and never published to crates.io."
- **Layout:** workspace with `crates/anomaly-rune-ui` and `apps/showcase` (Anomaly Studio, a
  fake desktop utility that exercises every component). No token files, exporters or code
  generation - plain Rust.
- **Rune usage:** depends on `rune`, `rune-headless`, `rune-kit`, `rune-theme-opencode`, all at
  one rev. `Paint::from_cx(cx, dark, density)` is the per-view painting context;
  `SettingsRow::new(id, title).icon(..).switch(..).build(p)` is the component style.
- **Performance-relevant patterns:** `memo` (13 hits) and `Signal`/`Store` usage in the
  showcase; components are small functions returning `El`, not a widget tree. The showcase has
  named scenes and headless snapshots (`--list-scenes`, `--snap palette.png --scene palette
  --settle`).
- **Testing:** one `*_tests.rs` file beside each component (`button_tests.rs`,
  `settings_tests.rs`, `palette_tests.rs`, ...), which keeps tests next to the view code.
- **Maintenance:** alpha, internal, no CI workflows in the repo, APIs break freely between revs.

### 3.3 `clip` - screen recorder (macOS-first)
https://github.com/anomalyco/clip · **no license declared** (no `LICENSE` file; `Cargo.toml`
has no `license` field) · Rust · HEAD `c7e1d9b`, 2026-11-11 · 41 `.rs` files, 0 test attributes.

- **Purpose:** double-tap Control to record the screen, then trim/crop/zoom/export as video or
  GIF. A Rune app for macOS, with Linux and Windows capture backends.
- **Layout:** single crate, `src/` with one file per platform concern and matching names/signatures
  across platforms: `capture.rs` + `capture_linux.rs` / `capture_windows.rs`, `hotkey*`,
  `pipeline*`, `thumbs*`, `menubar*`, `permissions*`, `gif*`, `track*`, plus `app.rs`, `home.rs`,
  `review.rs`, `render.rs`, `ui.rs`, `view.rs`, `updater/`.
- **Rune usage:** `App`, `AppSpec`, `OverlayHandle`, `OverlaySpec`, `ImageCache`, and overlays
  for the HUD and the picker (`app.rs`). It uses Rune for the whole UI while native code does
  capture/encode.
- **Performance-relevant patterns:** `CLIP_TRACE=1` timing instrumentation (`trace()` in
  `app.rs` prints per-step milliseconds from the stop); recording runs on a worker fed by
  `mpsc`; image handles cached in `ImageCache`; capture is platform-native (ScreenCaptureKit,
  Windows.Graphics.Capture, PipeWire portal) rather than done on the UI thread.
- **Testing:** none visible (no tests, no scenes).
- **Maintenance:** active-ish (last commit 2026-11-11), release workflow only.

### 3.4 `crypt` - mail client (Inbox)
https://github.com/anomalyco/crypt · MIT declared in `Cargo.toml` (`[workspace.package]
license = "MIT"`; no `LICENSE` file) · Rust · HEAD `1664397`, 2026-12-11 · 514 `.rs` files,
~471 test attributes.

- **Purpose:** universal inbox client on synthetic mail: a native desktop app built with Rune,
  plus an earlier web prototype.
- **Layout:** 20-crate workspace: `crates/inbox-core` (mail model, layout presets, actions),
  `inbox-api`, `inbox-engine`, `inbox-server`, `inbox-client`, `inbox-store`, `inbox-html`,
  `inbox-html-rune`, `inbox-mac`, `inbox-platform`, sources (`source-imap`, `source-gmail`,
  `source-synthetic`), `apps/desktop`, `apps/web`, `apps/inboxctl`.
- **Rune usage:** `apps/desktop` (the Rune app) and `crates/inbox-html-rune` (HTML rendering into
  Rune elements), pinned to `bc05f817` with a patched `blitz-dom` and Rune's winit/wgpu-hal/
  parley/accesskit patches.
- **Performance-relevant patterns:** virtual list with an explicit version
  (`.virtual_rows_version(version)`; `apps/desktop/src/mail/dir.rs` has `row_meta_rev` that
  "bumps only when row-visible account metadata ... changes, so list rows and virtual-row memos
  don't rebuild on count/sync/revision churn"); 100-row pages (`apps/desktop/src/mail/mod.rs`
  notes the version exists "so Rune doesn't rebuild every virtual row key on every 100-row
  page"); heavy use of `Latest`, `memo`, `region`, `task::spawn`; `docs/rune-notes.md` is a
  detailed field report with measurements (keystroke cost grows with the edited paragraph's
  length; a headless run carried ~430 MB of graphics footprint; HTML tiles are held twice on
  the CPU).
- **Testing:** headless scenes and stills/recordings (`--snap`, `--script`, `--video`), with
  `docs/progress` holding the outputs; plus unit tests across the workspace.
- **Maintenance:** very active. Caution: `apps/desktop/src/app.rs` is 7,202 lines - a view file
  this size is the main organizational smell in the ecosystem.

### 3.5 `deadbolt` - password manager
https://github.com/anomalyco/deadbolt · MIT (`LICENSE`, "Copyright (c) 2026 Anomaly
Innovations, Inc.") · Rust · HEAD `d337f66`, 2026-12-11 · 618 `.rs` files, ~2,018 test
attributes.

- **Purpose:** decentralized password manager: CLI, desktop app and browser extension; devices
  sync over iroh, no accounts or servers.
- **Layout:** workspace with `crates/*`: app UI at `crates/app`, plus core, protocol, client,
  server, daemon, browser extension and shared crates.
- **Rune usage:** `crates/app/src/lib.rs` defines `spec() -> AppSpec<App>` with `init`, `view`,
  `scenes`, `fonts`, `families`, `setup`, `poll`, `on_key`. Two windows: the main window and a
  quick panel overlay. Headless runs never get a daemon or real clipboard, so snapshots can't
  hold vault data.
- **Performance-relevant patterns:** `crates/app/src/worker.rs` - `Inbox<T>`/`Poster<T>` with a
  `Waker`: background threads send typed messages and wake the window; `enqueue_disk_op` runs
  small preference writes on one FIFO worker thread "so Defender / antivirus scans never stall
  frames and rapid updates never race each other on disk". `crates/app/src/cache.rs` - a
  32-page item cache that prefetches around the selection (`Job::Peek`), holds no secret values,
  wipes every entry on eviction/replacement/lock/vault change, and uses an `epoch` to drop
  stale peeks. `procwatch::watch` records memory/CPU in live runs.
- **Testing:** scenes through Rune's headless tooling (`--snap`, `--tree`, `--scene`,
  `--window`), plus a large unit test suite.
- **Maintenance:** very active, alpha, every push to `dev` ships a build.

### 3.6 `flicks` - Plex alternative
https://github.com/anomalyco/flicks · **UNLICENSED** (`[workspace.package] license =
"UNLICENSED"`) · Rust · HEAD `91f9b0f`, 2026-11-30 · 331 `.rs` files, ~715 test attributes.

- **Purpose:** lightweight Plex alternative: a server pointed at folders, and an app that
  merges any number of servers into one library.
- **Layout:** workspace `members = ["crates/*", "apps/desktop"]`; `apps/apple` and
  `apps/android` are Xcode/Gradle projects and `apps/web` is a TypeScript app, so none are
  workspace members. `crates/ui` holds every Rune screen, shared by the desktop app and the web
  app.
- **Rune usage:** `crates/ui` (library, Home, title, search, Add Server, player, server admin)
  and `apps/desktop`. The UI crate exposes `Request` enums and takes a `network` closure, so the
  app supplies networking and the same screens run on desktop and web.
- **Performance-relevant patterns:** bounded artwork cache (`MAX_ARTWORK: usize = 400`, decoded
  images evicted oldest-first with a `VecDeque`, `ImageCache`); `docs/perf.md` documents
  measured playback with explicit methodology and limits (not just headline numbers); a custom
  media stack (no FFmpeg/libmpv).
- **Testing:** `crates/ui/src/tests.rs`, `apps/desktop/tests`, documented perf methodology.
- **Maintenance:** active, proprietary. The code is **not reusable**; the architecture ideas
  (shared UI crate, bounded image cache) are.

### 3.7 `furiten` - spaced-repetition flashcards
https://github.com/anomalyco/furiten · MIT declared in `Cargo.toml` (no `LICENSE` file) ·
Rust · HEAD `455c79b`, 2026-12-08 · 663 `.rs` files, ~1,741 test attributes.

- **Purpose:** Markdown flashcards with spaced repetition, offline-first sync, CLI/HTTP/MCP for
  agents.
- **Layout:** root workspace `crates/cli`, `crates/core`, `crates/ffi`, `crates/hub`,
  `crates/srs`; `apps/desktop` is **its own workspace** that excludes `vendor`, so fmt/clippy/
  tests leave the vendored Rune alone (`apps/desktop/Cargo.toml`).
- **Rune usage:** `apps/desktop/vendor/rune` - Rune vendored from rev `77dd9132` with a caret
  blink patch applied (`vendor/rune/README.md`), consumed by path:
  `rune = { path = "vendor/rune/crates/rune", ... }`. The comment says: "Go back to a git `rev`
  once that PR lands."
- **Performance-relevant patterns:** `Latest`-heavy sync/search, prewarming, `memo` and
  `virtual` usage (counts are noisy because the vendored Rune is inside the tree); scenes with
  `--snap`.
- **Testing:** headless snapshot scenes plus the core/srs test suites.
- **Maintenance:** active. Vendoring is a deliberate exception, not the norm.

### 3.8 `graft` - GitHub Desktop rebuilt in Rune
https://github.com/anomalyco/graft · MIT (`LICENSE`, "Copyright (c) 2026 Anomaly") · Rust ·
HEAD `b451434`, 2026-12-02 · 22 `.rs` files, 0 test attributes.

- **Purpose:** an Agent Swarm experiment that rebuilt GitHub Desktop 1:1 in Rune "in a single
  night"; README says it is "not polished at all" but it is the most complete small Rune app
  to read.
- **Layout:** `crates/git-core` (pure Rust git subprocess engine: `git_exec`, `status`, `diff`,
  `history`, `branch_ops`, `commit_ops`, `remote_ops`, `github`, `persist`, `model`) and
  `apps/desktop` (Rune UI: `main`, `state`, `theme`, `icons`, `toolbar`, `foldouts`, `changes`,
  `history`, `diff_view`, `dialogs`, `worker`).
- **Rune usage:** `rune` with accessibility, dbus, embedded-fonts, metal-backend,
  native-file-dialog, png and svg features; `rune-kit` with `syntax`; `rune-theme-opencode`.
  `main.rs` declares `SCENES` (named demo fixtures) and an `AppCommand` enum shared by the menu
  bar and shortcuts.
- **Performance-relevant patterns:** `worker.rs` runs "Background Git & GitHub worker thread +
  debounced filesystem watcher (`notify`). Keeps all I/O completely off the Rune 120 Hz render
  thread": a named `graft-worker` thread with `mpsc` command/event channels and Rune `Waker`;
  `FS_DEBOUNCE = 400 ms`, `FS_TICK = 50 ms`, `COMMIT_PAGE = 100` commits per History page.
  `drain_events` applies events inside `poll` and only returns `true` when visible state
  changed. Virtual rows in `changes.rs:498`, `diff_view.rs:1134-1135`, `history.rs:82,1196`.
  README claims ~31 MB stripped binary, ~6-11 ms first frame, ~0.58 ms median frame CPU and
  0 ms idle draw (author's measurements, not independently verified here).
- **Testing:** headless scenes only (`--snap --scene changes-dark --size 1280x820 --scale 2
  --settle`), plus in-app demo fixtures. No unit tests.
- **Maintenance:** a one-night experiment, last commit 2026-12-02, README updated only.

### 3.9 `hex` - voice dictation
https://github.com/anomalyco/hex · MIT (`LICENSE`, "Copyright (c) 2026 Christopher Langton") ·
Rust · HEAD `1c821a5`, 2026-12-11 · 1,127 `.rs` files, ~5,905 test attributes.

- **Purpose:** local voice dictation for Mac, Windows and Linux: hold a key, speak, paste.
- **Layout:** single root package plus `crates/console` and `crates/router`; `crates/capture`
  and `crates/capture-core` are excluded from the workspace (they only build for Annotate).
  `src/` mixes domain modules (`audio`, `transcription`, `history`, `meeting`, `paste`,
  `recognition`, `updater`, `windows`, `macos_rune`, `linux`) with `src/rune_ui/` (the Rune
  window) and `src/rune_hud.rs`.
- **Rune usage:** `src/rune_ui.rs` declares a feature-folder tree (`activity`, `calls`,
  `captures`, `history`, `meetings`, `models`, `onboarding`, `output`, `settings`, `sidebar`,
  `vocabulary`, ...) with `AppSpec`, `Cx`, `El`, `ScrollSpec`, `TextEdit`, `Tx`, `Waker`. The
  window talks to a host in the same process; `host.rs` is selected per OS
  (`linux_host.rs`, `windows_host.rs`, `macos_host.rs`), so the UI code is platform-independent
  and the host owns settings, shortcuts, models and updates.
- **Performance-relevant patterns:** `Latest` for live transcription, `virtual_rows` in
  `rune_ui/captures.rs:619` with a test that large capture lists virtualize rows outside the
  viewport (`captures.rs:889`), debouncing (81 hits), prewarm, and `ImageCache`. Release builds
  strip symbols; dev debug is `line-tables-only`.
- **Testing:** inline unit tests throughout (including UI behavior tests), plus headless
  snapshots. This is the strongest test culture among the Rune apps.
- **i18n:** `src/desktop/i18n` with `tr` / `tr_fill` wrappers used throughout `rune_ui`.
- **Maintenance:** very active, large and mature app (v3.8.1).

### 3.10 `hokum` - Wayland control center
https://github.com/anomalyco/hokum · MIT (`LICENSE`, "Copyright (c) 2026 Anomaly") · Rust ·
HEAD `e2e31b1`, 2026-11-09 · 52 `.rs` files, ~132 test attributes.

- **Purpose:** one app for `zwlr_layer_shell_v1` compositors (niri, sway, Hyprland, river):
  freedesktop notification daemon, PipeWire sound, BlueZ Bluetooth, tray panel.
- **Layout:** single crate; `src/` with `cards`, `panel`, `bluetooth/`, `sound/`, `modules.rs`,
  `bus.rs`, `theme.rs`, `config.rs`, `settings.rs`, `watch.rs`; `packaging/` contains
  `app.hokum.Notifications.service` (D-Bus activation), `hokum.desktop`, `hokum.service`
  (systemd user unit), plus `aur/` and `linux/` packaging; install docs cover AUR, deb, rpm,
  Nix.
- **Rune usage:** `AppHandle`, `OverlayHandle`, `Tray`, `TrayIcon`, `TrayItem`, `TraySpec`.
  One process: the service owns the notification name, draws cards on a click-through
  layer-shell overlay, hosts the settings window, and keeps one tray icon whose click opens a
  panel overlay (`src/main.rs`, `src/modules.rs`). Headless scenes documented in `--help`
  (`hokum --snap /tmp/settings.png --scene hokum`, `--scene demo`, `--scene sound`, `--scene
  panel`).
- **Performance-relevant patterns:** "Each backend runs on its own threads" (`modules.rs`) -
  Sound and Bluetooth backends post snapshots to the window; `async-channel`, `zbus`,
  `pipewire`; a failing backend leaves a quiet line and notifications never notice.
- **Testing:** headless scenes over mocked modules (`src/mock.rs`), small unit test set.
- **Maintenance:** active, AUR check workflow, release workflow.

### 3.11 `spaceman` - macOS tiling window manager
https://github.com/anomalyco/spaceman · MIT (`LICENSE`, "Copyright (c) 2026 Kit Langton") ·
Rust · HEAD `6efe249`, 2026-12-11 · 500 `.rs` files, ~2,276 test attributes.

- **Purpose:** native macOS tiling WM around stable logical windows.
- **Layout:** root crate plus `agent/` (the Rune UI process: settings window, HUD, overlays,
  playground), and other support crates.
- **Rune usage:** `agent/` depends on `rune`, `rune-kit`, `rune-theme-opencode`; `agent/src/`
  has `overlay.rs`, `hud.rs`, `panes/`, `switcher/`, `window_overlay/`, `ghost_overlay/`,
  `playground.rs`. The main WM is AppKit/objc2; Rune draws the settings and overlay surfaces on
  the same event loop.
- **Performance-relevant patterns:** overlay drivers, `memo`, and a **virtual clock** for
  animation tests (`agent/src/motion_tests.rs`: "120 Hz on a virtual clock and read back as
  presented rects, opacity and scale"); `procwatch::alloc::Counting` global allocator in the
  agent.
- **Testing:** heavy unit tests, including animation tests driven by the virtual clock.
- **Maintenance:** very active. Mostly macOS-specific; the overlay/testing ideas transfer, the
  platform code does not.

### 3.12 `totem` - smart-home hub and app
https://github.com/anomalyco/totem · MIT OR Apache-2.0 (`LICENSE-MIT` and `LICENSE-APACHE`) ·
Rust · HEAD `3b7290a`, 2026-12-11 · 1,206 `.rs` files, ~8,297 test attributes.

- **Purpose:** local smart-home hub (`totemd`), web and macOS app, CLI, MCP server.
- **Layout:** large root workspace (~70 crates: adapters, protocol, server, daemon, registry,
  relay, routines, MCP, CLI) plus `apps/totem-ui`, which is its own workspace and builds as
  `cdylib` + `rlib` with a `totem-ui` binary and a `totem-ui-snap` snapshot binary.
- **Rune usage:** `apps/totem-ui` on `rune`, `rune-kit`, `rune-theme-opencode`; on `wasm32` it
  adds Rune's `webgl` feature because "a hub opened over plain http on the home network is not
  a secure context, so the browser offers none, and without this the app draws every frame on
  the CPU" (`apps/totem-ui/Cargo.toml`) - a concrete web-target performance note.
- **Performance-relevant patterns:** same UI for desktop and web; `virtual` clock in snapshot
  tests (`routine_snaps.rs`); large state files (`src/state.rs` 8,650 lines, `lib.rs` 2,552,
  `model.rs` 2,227) - a caution about state growth.
- **Testing:** unit tests across the workspace, snapshot tests, `verify-adapter.yml` workflow.
- **Maintenance:** very active, experimental 0.1.0.

### 3.13 `opencode-rune` - OpenCode desktop client
https://github.com/anomalyco/opencode-rune · MIT (`LICENSE`) · Rust · active.

Classified as an **app**: "OpenCode (Rune) desktop client and embeddable Rune session crates"
(workspace includes `apps/desktop`, `apps/web`, `crates/session-view`, `crates/rune-parts`).
Another agent is deep-diving it; this survey does not duplicate that analysis.

---

## 4. Cross-cutting lessons for Cajonera

Each lesson is tagged with a priority for Cajonera (P0 = do now, P1 = next, P2 = later) and
the file-level evidence behind it.

### 4.1 Keep all filesystem I/O off the UI thread - P0

Both list-heavy apps that touch the disk use the same shape: a dedicated worker thread, typed
command/event enums, `mpsc` channels, and Rune's `Waker` to wake the UI.

- `graft/apps/desktop/src/worker.rs`: `start_worker` spawns a named thread; `drain_events` is
  called from `poll`; only visible-state changes return `true`; `FS_DEBOUNCE = 400 ms` and
  `FS_TICK = 50 ms` quiet a burst of filesystem events; `COMMIT_PAGE = 100`.
- `deadbolt/crates/app/src/worker.rs`: `Inbox<T>`/`Poster<T>` with an `Arc<Mutex<Option<Waker>>>`;
  `send` wakes the window; `enqueue_disk_op` serializes small writes on one FIFO thread.
- `hokum/src/modules.rs`: each backend (Sound, Bluetooth) runs on its own threads and posts
  snapshots; a backend failure never blocks notifications.
- Rune's own guidance (`research/33-real-bottlenecks.md`): a blocking read on the main thread
  looks like a fast frame unless wall time is logged next to CPU time.

Cajonera is a file manager: directory scans, metadata reads, thumbnails, watchers, copy/move
and trash all belong on workers. The `graft` worker is the smallest complete reference.

### 4.2 Virtualize the file list, and make row identity/version explicit - P0

Rune provides `El::virtual_rows(count, estimated_height, key, build)` (plus
`virtual_rows_version`, `virtual_row_heights`, `virtual_cols`, sticky headers, and 2D virtual
grids in recent changelogs).

- `graft/apps/desktop/src/changes.rs:498`, `diff_view.rs:1134-1135`, `history.rs:82,1196` use
  `.virtual_rows(...)` for changed files, diff lines and commit history.
- `crypt/apps/desktop/src/mail/dir.rs`: `row_meta_rev` bumps only when row-visible metadata
  changes, "so list rows and virtual-row memos don't rebuild on count/sync/revision churn";
  `mail/mod.rs` uses `.virtual_rows_version` so keys are not rebuilt on every 100-row page.
- `hex/src/rune_ui/captures.rs:619` virtualizes captures, with a test at line 889 that rows
  outside the viewport are not built.
- Rune's `perf/streaming-commit.md`: with 3,000 rows and 25 mounted, retaining mounted keys cut
  commits from 169 to 118 allocations.
- `flicks/crates/ui/src/catalog.rs:54` notes a limitation: "The most tiles in one Home row,
  until Rune virtualizes horizontal scrolling" - check the current Rune for `virtual_cols`
  before assuming horizontal lists are covered.

For a file manager this is the single most important performance decision: rows must be built
from a flat, keyed model (path + entry generation), with a version that changes only when the
visible row content changes.

### 4.3 Pin exactly one Rune rev and copy the full `[patch.crates-io]` block - P0

- Every app repeats the patch block at the same rev as its `rune` dependency (`crypt`,
  `graft`, `hokum`, `totem`, `anomaly-rune-ui` all have the comment explaining why).
- `crypt/docs/rune-notes.md` documents the failure mode: "Cargo does not inherit a dependency's
  patches", and an app must repeat winit/wgpu-hal/parley/accesskit patches.
- `rune/crates/rune/README.md` also says to patch `winit` and `sctk-adwaita` together, and that
  every Rune line must share one URL and one rev.
- The org has 12+ different revs, so there is no compatibility guarantee between apps; each
  app owns its pin. For Cajonera: one pin in the workspace root, one comment with the rev, and a
  check script (`rune check` / `scripts/check_rune_pins.py` in the Rune repo).

### 4.4 Use Rune's `Latest`, `task::spawn` and memo/region instead of ad-hoc concurrency - P0/P1

- `rune-core/src/latest.rs`: `Latest` runs debounced queries (search) on a bounded pool,
  drops stale results and wakes the UI.
- `rune-core/src/task.rs`: `task::spawn` for off-UI work, `task::serve` for services.
- `memo(id, version, || el)` and `region` with `Tracked<T>` are the documented reactive
  primitives (`crypt/docs/rune-notes.md` summarizes them; Rune's `crates/rune/src/memo.rs`,
  `tracked.rs`).
- Apps use them heavily: `crypt` (`Latest` 107 hits, `memo` 86), `hex` (`Latest` 212, `memo`
  386), `spaceman` (`memo` 511), `totem` (`Latest` 621, `memo` 864) - grep counts at survey
  time, noisy but directionally clear.

For Cajonera: a single `Latest` for search/filter typing, `task::spawn` for thumbnail decode,
and `memo` per row keeps the frame cheap.

### 4.5 Bound every cache and decide when it is wiped - P1

- `deadbolt/crates/app/src/cache.rs`: `CAP = 32` pages, prefetch around the selection,
  `epoch` fencing, and every value wiped on eviction/replacement/lock/vault change.
- `flicks/crates/ui/src/lib.rs`: `MAX_ARTWORK = 400` decoded images, `VecDeque` oldest-first
  eviction, `ImageCache`.
- `clip/src/app.rs`: `ImageCache` for recent clips.
- Rune's image atlas (`rune-image`) is content-addressed and shelf-packed; apps still bound
  their decoded-image maps.

Cajonera will cache thumbnails, icons, and maybe directory listings. Bound them, evict by
age/visibility, and make invalidation explicit (a file manager's cache must react to file
changes).

### 4.6 Debounce filesystem watchers - P1

`graft` is the reference: `notify` watcher -> 400 ms quiet period -> one refresh, checked every
50 ms. A file manager watching a busy directory needs the same, plus a way to ignore its own
writes.

### 4.7 Organize UI by feature modules; avoid mega-files - P1

Good: `hex/src/rune_ui/` (one module per feature), `hokum/src/` (one per subsystem),
`graft/apps/desktop/src/` (one per screen/concern). Caution: `crypt/apps/desktop/src/app.rs`
(7,202 lines), `totem/apps/totem-ui/src/state.rs` (8,650 lines). Keep views, state and
workers separate; a 7,000-line view file is costly to review and to compile.

### 4.8 Headless scene snapshots are the standard UI test - P0/P1

Every mature Rune app defines named scenes and runs `--snap`/`--tree`/`--script` in CI or by
hand: `graft` (`SCENES` in `main.rs`), `deadbolt` (`SCENES`, `--window main|panel`), `hokum`
(scenes documented in `--help`), `anomaly-rune-ui` (`--list-scenes`, `--snap ... --settle`),
`crypt` (stills and recordings under `docs/progress`), `hex` (headless captures). Debug builds
always include the tooling; release builds need the `tooling` feature.

Pair snapshots with semantic checks: Rune's `--tree` dumps the element and accessibility tree,
and `--script` replays input on a virtual clock. Rune's own `research/09` argues for recording
framework rev, backend, fonts, locale, seed and clock policy with every artifact.

### 4.9 Tune Cargo profiles for Rune - P0

Rune's renderer/text are heavy in debug. The org's convention:

- dependencies optimized, own crates fast: `[profile.dev.package."*"] debug = false,
  opt-level = 2` (`anomaly-rune-ui`, `graft`, `furiten`) or `opt-level = 3` (`crypt`, `totem`);
- `[profile.dev] debug = "line-tables-only"` (`anomaly-rune-ui`, `hex`, `totem`);
- release: `lto = true, codegen-units = 1, strip = true` (`flicks`, `deadbolt` - deadbolt also
  `overflow-checks = true`), or `codegen-units = 16` where build time matters (`graft`,
  `hokum`, `spaceman`);
- targeted `opt-level = 3` for hot dependencies (`flicks` codecs, `crypt` invitation parser).

### 4.10 Testing culture varies enormously - adapt the strongest parts

Test-attribute counts (grep, approximate): `totem` ~8,297, `hex` ~5,905, `spaceman` ~2,276,
`deadbolt` ~2,018, `furiten` ~1,741, `flicks` ~715, `crypt` ~471, `anomaly-rune-ui` ~340,
`hokum` ~132, `rune` ~20,985; `graft` and `clip` have none. The strongest patterns:

- inline `*_tests.rs` beside components (`anomaly-rune-ui`);
- behavior tests at the UI layer (`hex`'s `large_captures_list_virtualizes_rows_outside_viewport`);
- virtual-clock animation tests (`spaceman/agent/src/motion_tests.rs`);
- documented performance methodology with limits (`flicks/docs/perf.md`);
- headless scene snapshots (`graft`, `deadbolt`, `hokum`, `crypt`, `totem`).

### 4.11 i18n and theming - P1

- `rune-i18n` exists in the Rune workspace (`crates/rune-i18n`: compile-time-checked catalogs,
  CLDR plurals/numbers/lists, system locale) but is excluded from default workspace members.
- `hex/src/desktop/i18n` wraps messages in `tr` / `tr_fill` and is used throughout its UI.
- Theming is centralized: `rune-theme-opencode` (inside the Rune repo at `themes/opencode`)
  is the shared palette; `anomaly-rune-ui` layers one theme on top; apps pass `fonts` and
  `families` in their `AppSpec`.

Cajonera already has `locales/` and `docs/i18n.md`; keep message lookup behind one function so
views never format strings inline.

### 4.12 Platform abstraction: host split and per-platform module twins - P1

- `hex`: `rune_ui/host.rs` selects `linux_host.rs` / `windows_host.rs` / `macos_host.rs`; the UI
  is platform-agnostic and the host owns OS services.
- `clip`: one file per platform concern with identical names and signatures.
- `hokum`: Wayland-specific (`layer-shell` overlays, D-Bus activation, systemd unit) - the
  closest model for Cajonera's Arch Linux + KDE Plasma target.
- Known Rune gaps from `crypt/docs/rune-notes.md`: no HTML/CSS engine (Crypt embeds CEF through
  a sidecar), native popup menus only on macOS/Windows, Linux keeps the native frame (Wayland
  gets an Adwaita-style CSD), no command palette or density setting in `rune-kit` at that rev.

### 4.13 Sharing UI between desktop and web - P2

- `flicks`: `crates/ui` holds every screen; the app supplies a `Request` enum and a network
  closure; desktop and web (wasm) reuse it.
- `totem`: `apps/totem-ui` builds as `cdylib` + `rlib` and compiles for `wasm32`, with Rune's
  `webgl` feature as a fallback when WebGPU is unavailable (insecure context).

If Cajonera ever targets the web, isolate pure UI in a crate with no native dependencies.

### 4.14 Packaging and release infrastructure - P2

- `hokum`: `packaging/` with a systemd user unit, D-Bus activation file, desktop entry, AUR
  directory, plus deb/rpm/Nix docs and a release workflow.
- `clip`: `scripts/bundle.sh`, `.dmg` release, built-in updater.
- `spaceman` / `furiten` / `hex`: self-updaters with signed manifests and SHA-256 checks.
- `deadbolt`: install script, Homebrew tap, GitHub releases, npm/bun package.
- CI: `crypt`, `deadbolt`, `spaceman`, `totem` have separate release workflows; `hex` has 15
  workflows (per-OS checks, installers, AUR, releases); `anomaly-rune-ui` has none.

For Cajonera on Arch Linux + KDE, copy `hokum`'s packaging layout (desktop file, systemd user
unit if a daemon is needed, AUR recipe) rather than inventing one.

### 4.15 Avoid - specific anti-patterns observed

- **Blocking I/O on the UI thread** (`research/33-real-bottlenecks.md`).
- **Mega view/state files** (`crypt/apps/desktop/src/app.rs`, 7,202 lines;
  `totem/apps/totem-ui/src/state.rs`, 8,650 lines).
- **Vendoring Rune by default**: `furiten` does it only because of an unmerged caret-blink
  patch, and keeps `vendor` out of its workspace.
- **Reusing unlicensed code**: `clip` declares no license and `flicks` is `UNLICENSED`. Ideas
  and facts are fine; code and assets are not.
- **Unstable row keys/versions in virtual lists** (`crypt`'s `row_meta_rev` and
  `virtual_rows_version` exist precisely to avoid this).
- **Assuming horizontal virtualization**: `flicks` had a comment that Rune did not yet
  virtualize horizontal scrolling; verify against the pinned Rune rev.

---

## 5. Adopt / adapt / avoid summary

| Decision | Item | Priority | Source |
|---|---|---|---|
| Adopt | Worker thread + typed command/event + `Waker` for all FS work | P0 | `graft/apps/desktop/src/worker.rs`, `deadbolt/crates/app/src/worker.rs` |
| Adopt | `virtual_rows` with stable keys and an explicit version | P0 | `graft` (`changes.rs:498`, `diff_view.rs:1134`), `crypt` (`mail/mod.rs`, `mail/dir.rs`) |
| Adopt | One Rune rev + full `[patch.crates-io]` block in the workspace root | P0 | all Rune apps; `rune/crates/rune/README.md` |
| Adopt | Headless scenes (`--snap`, `--tree`, `--script`) as UI tests | P0 | `graft/main.rs`, `deadbolt/lib.rs`, `hokum/main.rs`, `anomaly-rune-ui` |
| Adopt | Dev deps optimized (`opt-level = 2/3`, `debug = false`), tuned release | P0 | all app `Cargo.toml`s |
| Adopt | `Latest` for search/filter, `task::spawn` for decode | P0 | `rune-core/src/latest.rs`, `task.rs` |
| Adapt | Bounded caches with prefetch and explicit invalidation | P1 | `deadbolt/crates/app/src/cache.rs`, `flicks/crates/ui/src/lib.rs` |
| Adapt | Debounced watcher (400 ms quiet period) | P1 | `graft/worker.rs` |
| Adapt | Feature-folder UI modules + host split per OS | P1 | `hex/src/rune_ui/`, `clip/src/` |
| Adapt | Shared component kit/theme | P1 | `anomaly-rune-ui`, `rune-theme-opencode` |
| Adapt | i18n wrapper around every user-facing string | P1 | `hex/src/desktop/i18n`, `rune-i18n` |
| Adapt | Shared UI crate for desktop/web | P2 | `flicks/crates/ui`, `totem/apps/totem-ui` |
| Adapt | Packaging assets for Linux (desktop file, systemd/D-Bus, AUR) | P2 | `hokum/packaging/` |
| Avoid | UI-thread file I/O | - | `research/33-real-bottlenecks.md` |
| Avoid | Multi-thousand-line view/state files | - | `crypt/apps/desktop/src/app.rs` (7,202), `totem/apps/totem-ui/src/state.rs` (8,650) |
| Avoid | Vendoring Rune unless blocked | - | `furiten/apps/desktop/Cargo.toml` |
| Avoid | Copying unlicensed code | - | `clip` (no license), `flicks` (`UNLICENSED`) |

---

## 6. Attribution and licenses

| Repo | License | Evidence | What Cajonera may reuse | Obligation |
|---|---|---|---|---|
| `rune` | MIT | `LICENSE` ("MIT License, Copyright (c) 2026 Anomaly") | Framework APIs, architecture patterns, virtual-list and worker patterns | Keep the copyright and permission notice in copied source; see `THIRD_PARTY_NOTICES.md` for bundled assets |
| `anomaly-rune-ui` | MIT (declared) | `Cargo.toml` `[workspace.package] license = "MIT"`; **no `LICENSE` file at survey time** | Component structure, `Paint`/settings-row patterns | Include the MIT notice and attribute Anomaly; ask the owner for the missing license file before copying substantial code |
| `clip` | **None declared** | No `LICENSE`; no `license` field in `Cargo.toml` | Ideas only (platform module twins, trace instrumentation) | Do **not** copy code; all rights reserved by default |
| `crypt` | MIT (declared) | `Cargo.toml` `[workspace.package] license = "MIT"`; no `LICENSE` file | Virtual-list versioning, `docs/rune-notes.md` findings, HTML-to-Rune approach | Keep the MIT notice; same missing-file caveat |
| `deadbolt` | MIT | `LICENSE` ("Copyright (c) 2026 Anomaly Innovations, Inc.") | `Inbox`/`Poster` worker bridge, bounded cache with wipe | Keep the notice |
| `flicks` | **UNLICENSED** | `Cargo.toml` `[workspace.package] license = "UNLICENSED"` | Ideas only (shared UI crate, bounded artwork cache) | Do **not** copy code or assets |
| `furiten` | MIT (declared) | `Cargo.toml` `[workspace.package] license = "MIT"`; no `LICENSE` file | Vendoring approach when blocked on an upstream patch | Keep the notice if code is copied |
| `graft` | MIT | `LICENSE` ("Copyright (c) 2026 Anomaly") | Worker pattern, virtualized views, scene fixtures | Keep the notice |
| `hex` | MIT | `LICENSE` ("Copyright (c) 2026 Christopher Langton") | Feature-folder UI organization, host split, i18n wrapper, virtual-list test style | Keep the notice |
| `hokum` | MIT | `LICENSE` ("Copyright (c) 2026 Anomaly") | Wayland/overlay/tray integration, packaging layout | Keep the notice |
| `spaceman` | MIT | `LICENSE` ("Copyright (c) 2026 Kit Langton") | Virtual-clock animation testing, overlay drivers | Keep the notice |
| `totem` | MIT OR Apache-2.0 | `LICENSE-MIT` + `LICENSE-APACHE` | Desktop/wasm shared UI crate, snapshot binary | Choose one license and keep its notice |
| `opencode-rune` | MIT | `LICENSE` | Not surveyed here | Keep the notice |

Note on the MIT-declared repos without a `LICENSE` file: the manifest is the only evidence. A
conservative practice is to attribute the project and its author, and to prefer re-implementing
the idea over copying the code until the license file is published.

Rune itself bundles third-party assets and vendored crates; its `THIRD_PARTY_NOTICES.md` and
`vendor/` licenses apply to anything copied from those parts, not only to Rune's own MIT code.

---

## 7. Limitations

- Shallow clones only; no repository was built or tested. API/behavior claims come from source
  and README text, not from running the apps.
- Test counts are grep counts of test attributes, not executed tests.
- Commit hashes/dates are the clone HEAD at survey time; the org moves fast (several repos had
  commits on the survey date).
- The org listing may include repositories created or archived after 2026-12-11; 101 public
  repos were listed at survey time.
- `flicks`, `clip` and other proprietary/unlicensed code was read for architecture only and is
  not reused.