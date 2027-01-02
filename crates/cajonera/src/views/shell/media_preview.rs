//! Inline audio and video playback inside Quick Look, backed by Rune's native [`rune::Player`].
//!
//! Uses each platform's native media stack without adding external dependencies:
//! - Windows: Media Foundation + WASAPI (`windows-media`).
//! - Linux: runtime-loaded (`dlopen`) GStreamer 1.0 (`playbin3`/`playbin` + `appsink`).
//! - macOS: AVFoundation + CoreMedia (`macos-media`).
//!
//! Probing and decoding happen off the UI thread, online-only cloud files are never opened, and
//! closing Quick Look or stepping to another file drops the player immediately.

use std::path::{Path, PathBuf};
use std::time::Duration;

use cajonera_core::FileEntry;
use cajonera_core::thumb::{DocumentKind, is_video_path};
use rune::{Cursor, El, Key, KeyEvent, Phase, Player, PlayerState, SurfaceFit, Tx, col, el, row};

use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, TYPE_MICRO, TYPE_SMALL};
use crate::views::files::FilesHost;
use crate::views::{Ink, files, glyph, icons, mono, txt};

/// Keyboard seek step in seconds.
const SEEK_STEP_SECS: f64 = 5.0;
/// Polling interval while actively playing so the scrubber and elapsed time stay current.
const PROGRESS_TICK: Duration = Duration::from_millis(120);

/// Package family that Rune names in a [`PlayerState::Failed`] message when GStreamer itself or one
/// of its plugins is not installed.
const GSTREAMER_PLUGINS_HINT: &str = "gst-plugins-";

/// Why a clip cannot be played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unavailable {
    /// Linux without the GStreamer plugins for this file: installing them fixes it.
    MissingCodecs,
    /// Unsupported or damaged file.
    Format,
}

impl Unavailable {
    fn of(state: &PlayerState) -> Option<Self> {
        match state {
            PlayerState::Failed(error) if error.contains(GSTREAMER_PLUGINS_HINT) => {
                Some(Self::MissingCodecs)
            }
            PlayerState::Failed(_) => Some(Self::Format),
            _ => None,
        }
    }
}

/// Playable media category for Quick Look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Video,
    Audio,
}

impl MediaKind {
    /// Classifies `path` by extension for inline Quick Look playback.
    pub fn of(path: &Path) -> Option<Self> {
        if is_video_path(path) {
            Some(Self::Video)
        } else if DocumentKind::of(path) == Some(DocumentKind::Audio) {
            Some(Self::Audio)
        } else {
            None
        }
    }
}

/// Active media player owned by Quick Look. Dropping it stops playback and releases OS handles.
pub struct QuickMedia {
    path: PathBuf,
    kind: MediaKind,
    player: Player,
    /// Position (seconds) being dragged on the seek bar, until pointer release.
    scrubbing: Option<f64>,
    last_time_tenths: u64,
    last_state: PlayerState,
}

impl QuickMedia {
    /// Opens a native player for `path` and starts playing it, refusing non-files and online-only
    /// cloud placeholders.
    pub fn open(
        path: &Path,
        kind: MediaKind,
        muted: bool,
        waker: Option<rune::Waker>,
    ) -> Option<Self> {
        let meta = std::fs::symlink_metadata(path).ok()?;
        if !meta.is_file() || cajonera_core::platform::is_online_only(&meta) {
            return None;
        }
        let player = match kind {
            MediaKind::Video => Player::file(path),
            MediaKind::Audio => Player::audio(path),
        };
        player.set_muted(muted);
        if let Some(waker) = waker {
            player.set_waker(waker);
        }
        if kind == MediaKind::Video {
            player.preload();
        }
        player.play();
        let last_state = player.state();
        Some(Self {
            path: path.to_path_buf(),
            kind,
            player,
            scrubbing: None,
            last_time_tenths: 0,
            last_state,
        })
    }

    /// Toggles between playing and paused.
    pub fn toggle_play(&self) {
        if self.player.is_playing() {
            self.player.pause();
        } else {
            self.player.play();
        }
    }

    /// Seeks relative to the current playback position, clamped to `[0, duration]`.
    pub fn seek_by(&self, delta_secs: f64) {
        let Some(duration) = self.duration() else {
            return;
        };
        let target = (self.shown_time() + delta_secs).clamp(0.0, duration);
        self.player.seek(target);
    }

    fn duration(&self) -> Option<f64> {
        self.player.duration().filter(|d| d.is_finite() && *d > 0.0)
    }

    fn shown_time(&self) -> f64 {
        let raw = self.scrubbing.unwrap_or_else(|| self.player.time());
        if raw.is_finite() && raw >= 0.0 {
            match self.duration() {
                Some(duration) => raw.min(duration),
                None => raw,
            }
        } else {
            0.0
        }
    }

    fn fraction(&self) -> f32 {
        match self.duration() {
            Some(duration) if duration > 0.0 => {
                (self.shown_time() / duration).clamp(0.0, 1.0) as f32
            }
            _ => 0.0,
        }
    }
}

/// Toggles mute when the clip has an audio track. The files opened next keep the choice.
fn toggle_mute(state: &mut AppState) {
    let Some(media) = state.quick_media.as_ref() else {
        return;
    };
    if media.player.has_sound() == Some(false) {
        return;
    }
    state.quick_media_muted = !media.player.muted();
    media.player.set_muted(state.quick_media_muted);
}

/// Synchronizes `state.quick_media` with `state.quick_preview` and drives progress updates.
pub(crate) fn poll(state: &mut AppState, tx: &mut Tx) -> bool {
    let Some(target) = state.quick_preview.clone() else {
        state.quick_media_muted = false;
        return state.quick_media.take().is_some();
    };
    let mut changed = false;
    let matches_target = state
        .quick_media
        .as_ref()
        .is_some_and(|media| media.path == target);
    if !matches_target {
        if state.quick_media.take().is_some() {
            changed = true;
        }
        if let Some(kind) = MediaKind::of(&target) {
            state.quick_media =
                QuickMedia::open(&target, kind, state.quick_media_muted, state.wake.clone());
            if state.quick_media.is_some() {
                changed = true;
            }
        }
    }
    if let Some(media) = state.quick_media.as_mut() {
        let current_state = media.player.state();
        let failed = matches!(current_state, PlayerState::Failed(_));
        let time_tenths = (media.shown_time() * 10.0).floor().max(0.0) as u64;
        if current_state != media.last_state || time_tenths != media.last_time_tenths {
            media.last_state = current_state;
            media.last_time_tenths = time_tenths;
            changed = true;
        }
        if media.player.is_playing() && !failed {
            tx.wake_after(PROGRESS_TICK);
        }
    }
    changed
}

/// Keyboard shortcuts active while Quick Look shows a playable audio or video file.
///
/// `Space` still closes Quick Look and arrow keys still step between files.
pub(crate) fn handle_key(state: &mut AppState, ev: &KeyEvent) -> bool {
    let Some(media) = state.quick_media.as_ref() else {
        return false;
    };
    if matches!(media.player.state(), PlayerState::Failed(_))
        || ev.mods.ctrl
        || ev.mods.alt
        || ev.mods.cmd
    {
        return false;
    }
    match &ev.key {
        Key::Text(ch) if ch.eq_ignore_ascii_case("k") || ch.eq_ignore_ascii_case("p") => {
            media.toggle_play();
            true
        }
        Key::Text(ch) if ch.eq_ignore_ascii_case("m") => {
            toggle_mute(state);
            true
        }
        Key::Text(ch) if ch.eq_ignore_ascii_case("j") => {
            media.seek_by(-SEEK_STEP_SECS);
            true
        }
        Key::Text(ch) if ch.eq_ignore_ascii_case("l") => {
            media.seek_by(SEEK_STEP_SECS);
            true
        }
        _ => false,
    }
}

/// Renders the Quick Look media stage and transport bar when `entry` has an active player.
pub(super) fn view(s: &AppState, entry: &FileEntry, appearance: theme::Appearance) -> Option<El> {
    let media = s.quick_media.as_ref()?;
    if media.path != entry.path() {
        return None;
    }
    let p = appearance.palette();
    let unavailable = Unavailable::of(&media.player.state());

    let stage = if unavailable.is_some() {
        fallback_stage(s, entry, media.kind, appearance, unavailable)
    } else {
        match media.kind {
            MediaKind::Video => el()
                .key("quick-preview/media-video")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .radius(theme::RADIUS_MD)
                .fill(p.surface_inset.ink())
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut AppState, _tx: &mut Tx| {
                    if let Some(media) = s.quick_media.as_ref() {
                        media.toggle_play();
                    }
                })
                .video(&media.player, SurfaceFit::Fit),
            MediaKind::Audio => fallback_stage(s, entry, MediaKind::Audio, appearance, None),
        }
    };

    let mut body = col().grow(1.0).min_h(0.0).w_full().gap(10.0).child(stage);
    if unavailable.is_none() {
        body = body.child(transport_bar(media, appearance));
    }
    Some(body)
}

fn fallback_stage(
    s: &AppState,
    entry: &FileEntry,
    kind: MediaKind,
    appearance: theme::Appearance,
    unavailable: Option<Unavailable>,
) -> El {
    let p = appearance.palette();
    let visual = if let Some(files::Thumbnail(pixels)) = s.thumbnail(entry) {
        el().key("quick-preview/media-art")
            .size(220.0, 220.0)
            .radius(theme::RADIUS_MD)
            .pixels_fit(&pixels, SurfaceFit::Fit)
    } else {
        let icon = match kind {
            MediaKind::Audio => &icons::MUSIC,
            MediaKind::Video => &icons::PHOTO,
        };
        el().key("quick-preview/media-icon")
            .size(112.0, 112.0)
            .radius(theme::RADIUS_XL)
            .fill(p.surface_inset.ink())
            .border(1.0, p.border_subtle.ink())
            .center()
            .child(glyph(icon, 44.0, p.accent.ink()))
    };
    let mut stage = col()
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .center()
        .gap(12.0)
        .child(visual);
    if let Some(reason) = unavailable {
        stage = stage.child(unavailable_notice(reason, appearance));
    }
    stage
}

fn unavailable_notice(reason: Unavailable, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let (key, hint) = match reason {
        Unavailable::MissingCodecs => (
            "preview.media.codecs_missing",
            Some("preview.media.codecs_hint"),
        ),
        Unavailable::Format => ("preview.media.unavailable", None),
    };
    let line = |message, ink| {
        txt(message, TYPE_SMALL, ink)
            .align(rune::Align::Center)
            .wrap()
    };
    let mut notice = col()
        .key("quick-preview/media-unavailable")
        .max_w(440.0)
        .center()
        .gap(4.0)
        .px(10.0)
        .py(5.0)
        .radius(theme::RADIUS_SM)
        .fill(p.surface_inset.ink())
        .border(1.0, p.border_subtle.ink())
        .child(line(t(key), p.text_secondary.ink()));
    if let Some(hint) = hint {
        notice =
            notice.child(line(t(hint), p.text_muted.ink()).key("quick-preview/media-codecs-hint"));
    }
    notice
}

fn transport_bar(media: &QuickMedia, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let playing = media.player.is_playing();
    let muted = media.player.muted();
    let has_sound = media.player.has_sound() != Some(false);
    let duration = media.duration();
    let shown = media.shown_time();
    let frac = media.fraction();

    let play_btn = row()
        .key("quick-preview/media-play")
        .size(30.0, 30.0)
        .center()
        .radius(theme::RADIUS_MD)
        .fill(p.accent_muted.ink())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focusable(true)
        .role("button")
        .label(t(if playing {
            "preview.media.pause"
        } else {
            "preview.media.play"
        }))
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .cursor(Cursor::Pointer)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            if let Some(media) = s.quick_media.as_ref() {
                media.toggle_play();
                tx.request_poll();
            }
        })
        .child(glyph(
            if playing { &icons::PAUSE } else { &icons::PLAY },
            14.0,
            p.accent.ink(),
        ));

    let elapsed_label = mono(format_time(shown), TYPE_MICRO, p.text_secondary.ink());
    let total_label = mono(
        duration.map(format_time).unwrap_or_else(|| "--:--".into()),
        TYPE_MICRO,
        p.text_muted.ink(),
    );

    let seek_bar = seek_slider(frac, duration.is_some(), appearance);

    let mut bar = row()
        .key("quick-preview/media-controls")
        .w_full()
        .h(44.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(theme::RADIUS_MD)
        .fill(p.surface.ink())
        .border(1.0, p.border_subtle.ink())
        .child(play_btn)
        .child(elapsed_label)
        .child(seek_bar)
        .child(total_label);

    if has_sound {
        let mute_btn = row()
            .key("quick-preview/media-mute")
            .size(28.0, 28.0)
            .center()
            .radius(theme::RADIUS_SM)
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink())
            .focusable(true)
            .role("button")
            .label(t(if muted {
                "preview.media.unmute"
            } else {
                "preview.media.mute"
            }))
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .cursor(Cursor::Pointer)
            .on_press(|s: &mut AppState, tx: &mut Tx| {
                toggle_mute(s);
                tx.request_poll();
            })
            .child(glyph(
                if muted {
                    &icons::VOLUME_OFF
                } else {
                    &icons::VOLUME_ON
                },
                14.0,
                p.text_secondary.ink(),
            ));
        bar = bar.child(mute_btn);
    }
    bar
}

fn seek_slider(fraction: f32, seekable: bool, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let frac = fraction.clamp(0.0, 1.0);
    let pct = (frac * 100.0).round() as u32;
    let mut track = row()
        .w_full()
        .h(4.0)
        .radius(theme::RADIUS_PILL)
        .fill(p.border_subtle.ink());
    if frac > 0.0 {
        track = track.child(
            el().h(4.0)
                .grow(frac)
                .min_w(0.0)
                .radius(theme::RADIUS_PILL)
                .fill(p.accent.ink()),
        );
    }
    if frac < 1.0 {
        track = track.child(el().h(4.0).grow(1.0 - frac).min_w(0.0));
    }

    let mut slider = row()
        .key("quick-preview/media-seek")
        .grow(1.0)
        .min_w(48.0)
        .h(24.0)
        .center_y()
        .focusable(seekable)
        .role("slider")
        .label(format!("{} ({pct}%)", t("preview.media.seek")))
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .child(track);

    if seekable {
        slider = slider
            .cursor(Cursor::Pointer)
            .on_drag(|s: &mut AppState, d, tx: &mut Tx| {
                let Some(media) = s.quick_media.as_mut() else {
                    return;
                };
                let Some(duration) = media.duration() else {
                    return;
                };
                let ratio = seek_fraction(d.x, d.w);
                let target = f64::from(ratio) * duration;
                match d.phase {
                    Phase::Down | Phase::Move => {
                        media.scrubbing = Some(target);
                        media.player.seek_fast(target);
                        tx.instant();
                    }
                    Phase::Up => {
                        media.scrubbing = None;
                        if !d.cancelled() {
                            media.player.seek(target);
                        }
                        tx.request_poll();
                    }
                }
            })
            .on_key(|s: &mut AppState, ev: &KeyEvent, tx: &mut Tx| {
                let Some(media) = s.quick_media.as_ref() else {
                    return false;
                };
                match ev.key {
                    Key::Left => {
                        media.seek_by(-SEEK_STEP_SECS);
                        tx.request_poll();
                        true
                    }
                    Key::Right => {
                        media.seek_by(SEEK_STEP_SECS);
                        tx.request_poll();
                        true
                    }
                    Key::Home => {
                        media.player.seek(0.0);
                        tx.request_poll();
                        true
                    }
                    Key::End => {
                        if let Some(duration) = media.duration() {
                            media.player.seek(duration);
                            tx.request_poll();
                        }
                        true
                    }
                    _ => false,
                }
            });
    }
    slider
}

/// Converts a pointer X coordinate inside a track of width `width` to `[0.0, 1.0]`.
pub(crate) fn seek_fraction(x: f32, width: f32) -> f32 {
    if !x.is_finite() || !width.is_finite() || width <= 0.0 {
        return 0.0;
    }
    (x / width).clamp(0.0, 1.0)
}

/// Formats seconds as `M:SS` or `H:MM:SS`.
pub(crate) fn format_time(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 {
        seconds.floor() as u64
    } else {
        0
    };
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// Generates a minimal silent PCM WAV file (16-bit mono, 8 kHz) of `duration_secs` seconds.
#[cfg(any(test, feature = "smoke"))]
pub(crate) fn silent_wav_bytes(duration_secs: u16) -> Vec<u8> {
    let sample_rate: u32 = 8_000;
    let num_samples = sample_rate * u32::from(duration_secs.max(1));
    let data_bytes = num_samples * 2;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    out.resize(44 + data_bytes as usize, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::view as app_view;
    use cajonera_core::session::Workspace;
    use cajonera_core::{EntryKind, MetaState, ViewMode};
    use rune::{Env, Mods, Runtime};

    fn on_big_stack(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn classifies_audio_and_video_extensions() {
        assert_eq!(MediaKind::of(Path::new("clip.mp4")), Some(MediaKind::Video));
        assert_eq!(MediaKind::of(Path::new("CLIP.MKV")), Some(MediaKind::Video));
        assert_eq!(MediaKind::of(Path::new("song.mp3")), Some(MediaKind::Audio));
        assert_eq!(MediaKind::of(Path::new("tone.WAV")), Some(MediaKind::Audio));
        assert_eq!(
            MediaKind::of(Path::new("song.flac")),
            Some(MediaKind::Audio)
        );
        assert_eq!(MediaKind::of(Path::new("app.ts")), None);
        assert_eq!(MediaKind::of(Path::new("notes.md")), None);
    }

    #[test]
    fn formats_timestamps_and_clamps_seek_fractions() {
        assert_eq!(format_time(-3.0), "0:00");
        assert_eq!(format_time(f64::NAN), "0:00");
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(5.9), "0:05");
        assert_eq!(format_time(125.0), "2:05");
        assert_eq!(format_time(3661.0), "1:01:01");

        assert_eq!(seek_fraction(-10.0, 200.0), 0.0);
        assert_eq!(seek_fraction(100.0, 200.0), 0.5);
        assert_eq!(seek_fraction(300.0, 200.0), 1.0);
        assert_eq!(seek_fraction(10.0, 0.0), 0.0);
        assert_eq!(seek_fraction(f32::NAN, 200.0), 0.0);
    }

    #[test]
    fn tells_missing_codecs_from_unsupported_formats() {
        let failed = |error: &str| Unavailable::of(&PlayerState::Failed(error.into()));
        let hint = "install GStreamer 1.0 runtime libraries (libgstreamer-1.0) and plugins \
                    (gst-plugins-base, gst-plugins-good, gst-plugins-bad, gst-libav)";
        for error in [
            format!("No streams to output (missing GStreamer plugin: H.264 decoder; {hint})"),
            format!("GStreamer element 'playbin' is not installed; {hint}"),
            format!("GStreamer runtime library libgstreamer-1.0.so.0 is unavailable ({hint})"),
        ] {
            assert_eq!(failed(&error), Some(Unavailable::MissingCodecs), "{error}");
        }
        assert_eq!(
            failed("Could not determine type of stream."),
            Some(Unavailable::Format)
        );
        assert_eq!(Unavailable::of(&PlayerState::Loading), None);
        assert_eq!(Unavailable::of(&PlayerState::Ready), None);
    }

    #[test]
    fn only_missing_codecs_explain_what_to_install() {
        on_big_stack(|| {
            for (reason, explained) in [
                (Unavailable::MissingCodecs, true),
                (Unavailable::Format, false),
            ] {
                let mut rt = Runtime::new(
                    reason,
                    |reason: &Unavailable, _| unavailable_notice(*reason, theme::Appearance::Dark),
                    (600.0, 400.0),
                    Env::new(true, 1.0),
                );
                let _ = rt.frame(0.0);
                assert!(rt.find("quick-preview/media-unavailable").is_some());
                assert_eq!(
                    rt.find("quick-preview/media-codecs-hint").is_some(),
                    explained
                );
            }
        });
    }

    #[test]
    fn refuses_missing_or_directory_paths() {
        let dir = tempfile::tempdir().unwrap();
        assert!(QuickMedia::open(dir.path(), MediaKind::Audio, false, None).is_none());
        assert!(
            QuickMedia::open(
                &dir.path().join("missing.wav"),
                MediaKind::Audio,
                false,
                None
            )
            .is_none()
        );
    }

    #[test]
    fn files_start_playing_and_stay_muted_until_quick_look_closes() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let songs = ["a.wav", "b.wav"].map(|name| dir.path().join(name));
            for song in &songs {
                std::fs::write(song, silent_wav_bytes(2)).unwrap();
            }
            let photo = dir.path().join("photo.png");
            std::fs::write(&photo, b"").unwrap();
            let mut rt = Runtime::new(
                AppState::default(),
                |_: &AppState, _| el(),
                (100.0, 100.0),
                Env::new(true, 1.0),
            );
            let mut show = |path: Option<&Path>, mute: bool| {
                let mut seen = None;
                rt.update(|s, tx| {
                    s.quick_preview = path.map(Path::to_path_buf);
                    poll(s, tx);
                    if mute {
                        toggle_mute(s);
                    }
                    seen = s
                        .quick_media
                        .as_ref()
                        .map(|media| (media.player.is_playing(), media.player.muted()));
                });
                seen
            };
            let Some((playing, muted)) = show(Some(&songs[0]), false) else {
                panic!("the first song has no player");
            };
            assert!(!muted);
            // Without media codecs (minimal Linux runners) nothing plays.
            if !playing {
                return;
            }
            assert_eq!(show(Some(&songs[0]), true), Some((true, true)));
            assert_eq!(show(Some(&songs[1]), false), Some((true, true)));
            assert_eq!(show(Some(&photo), false), None);
            assert_eq!(show(Some(&songs[0]), false), Some((true, true)));
            assert_eq!(show(None, false), None);
            assert_eq!(show(Some(&songs[0]), false), Some((true, false)));
        });
    }

    #[test]
    fn quick_look_audio_renders_controls_and_stops_on_close() {
        on_big_stack(|| {
            let dir = tempfile::tempdir().unwrap();
            let wav = dir.path().join("sample.wav");
            std::fs::write(&wav, silent_wav_bytes(2)).unwrap();

            let mut workspace = Workspace::new();
            workspace.open_tab(dir.path().to_path_buf(), ViewMode::Details);
            let pane = workspace.active_pane().unwrap().id;
            let mut state = AppState {
                workspace,
                startup: crate::state::Startup::Ready,
                ..AppState::default()
            };
            let mut files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
            let (parent, name) = FileEntry::split_path(&wav);
            files.change_directory(
                dir.path().to_path_buf(),
                vec![FileEntry {
                    id: 0,
                    parent,
                    name,
                    kind: EntryKind::File,
                    hidden: false,
                    readonly: false,
                    size: Some(32_044),
                    modified: None,
                    mime: None,
                    icon: Default::default(),
                    meta: MetaState::Ready,
                    extra: None,
                }],
            );
            files.files_mut().selection.select_only(&wav);
            state.files.insert(pane, files);
            state.window_size.set((1180.0, 760.0));
            state.quick_preview = Some(wav.clone());
            state.quick_media = QuickMedia::open(&wav, MediaKind::Audio, false, None);
            assert!(state.quick_media.is_some());
            state.sync_shell();

            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);

            let failed = matches!(
                rt.state.quick_media.as_ref().unwrap().player.state(),
                PlayerState::Failed(_)
            );
            if failed {
                // Environments without runtime media codecs (e.g. minimal Linux runners without
                // GStreamer) fall back cleanly to the unavailable notice.
                assert!(rt.find("quick-preview/media-unavailable").is_some());
            } else {
                assert!(rt.find("quick-preview/media-controls").is_some());
                assert!(rt.find("quick-preview/media-play").is_some());
                assert!(rt.find("quick-preview/media-seek").is_some());
                assert!(rt.find("quick-preview/media-mute").is_some());

                // It starts playing on its own, and the button pauses and resumes it.
                assert!(rt.state.quick_media.as_ref().unwrap().player.is_playing());
                let (px, py) = rt.find("quick-preview/media-play").unwrap();
                rt.pointer_down(px, py);
                rt.pointer_up(px, py);
                let _ = rt.frame(0.1);
                assert!(!rt.state.quick_media.as_ref().unwrap().player.is_playing());
                rt.pointer_down(px, py);
                rt.pointer_up(px, py);
                let _ = rt.frame(0.15);
                assert!(rt.state.quick_media.as_ref().unwrap().player.is_playing());

                // Pressing 'm' toggles mute.
                rt.key(KeyEvent {
                    key: Key::Text("m".into()),
                    mods: Mods::NONE,
                });
                let _ = rt.frame(0.2);
                assert!(rt.state.quick_media.as_ref().unwrap().player.muted());
                assert!(rt.state.quick_media_muted);
            }

            // Pressing Escape closes Quick Look and drops the player.
            rt.key(KeyEvent {
                key: Key::Escape,
                mods: Mods::NONE,
            });
            let _ = rt.frame(0.3);
            assert!(rt.state.quick_preview.is_none());
            assert!(rt.state.quick_media.is_none());
        });
    }
}
