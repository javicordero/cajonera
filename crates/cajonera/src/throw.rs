//! "Throw to Trash": a transparent, full-screen desktop overlay with a paper
//! throw mini-game. The file operation is queued only when the throw scores;
//! cancelling or missing leaves the selection untouched.
//!
//! The overlay is a Wayland layer-shell surface (Rune's `OverlaySpec`), not a
//! normal application window: it has no decorations, no taskbar entry and
//! lets the desktop show through everywhere it does not draw.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::{
    AppHandle, Availability, Cx, Drag, El, Key, KeyEvent, OverlayHandle, OverlayInput,
    OverlayOptions, OverlayPlacement, OverlaySpec, Phase, PointerPress, Tx, WaylandLayer, col, el,
    row,
};

use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, Appearance};
use crate::views::icons;
use crate::views::{Ink, glyph, txt};

/// How long the scored message stays visible before the overlay hides and the
/// Trash operation starts.
pub const SCORE_HOLD: f64 = 0.65;
/// How long the missed message stays visible before the overlay hides.
pub const MISS_HOLD: f64 = 0.95;

/// Normalised start position of the paper ball (x right, y down).
pub const BALL_START: [f32; 2] = [0.5, 0.84];
/// Normalised y of the bin mouth.
pub const BIN_MOUTH_Y: f32 = 0.32;
/// Half the mouth width, normalised by the viewport width.
pub const BIN_HALF_W: f32 = 0.058;
/// Bin body height, normalised by the viewport height.
pub const BIN_BODY_H: f32 = 0.20;
/// Gravity in normalised viewport units per second squared.
const GRAVITY: f32 = 5.4;
/// Swipe distance to launch velocity conversion.
const SWIPE_GAIN: f32 = 6.5;
/// Minimum upward swipe (normalised height) that actually throws the ball.
const MIN_UP: f32 = 0.035;
/// Clamps on drag components so flicks cannot produce unbounded speeds.
const MAX_SIDE: f32 = 0.35;
const MAX_UP: f32 = 0.55;
/// Ball leaving the top of the screen is a miss (too strong).
const TOP_LIMIT: f32 = -0.08;
/// Fraction of the mouth half-width that still counts as a score.
const SCORE_MARGIN: f32 = 0.92;
/// Safety timeout for a flight that never lands.
const MAX_FLIGHT: f32 = 1.8;

/// What the throw overlay reports back to the file manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThrowOutcome {
    /// The ball went into the bin: move the pending selection to the Trash.
    Scored,
    /// The ball missed: leave the selection untouched.
    Missed,
    /// The user cancelled with Esc, right-click or the Cancel button.
    Cancelled,
}

/// Phase of the mini-game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThrowPhase {
    /// Waiting for a swipe.
    Ready,
    /// The pointer is down and the trajectory preview is visible.
    Aiming,
    /// The ball is in flight and physics is stepping.
    Flying,
    /// The ball went into the bin; showing the result before reporting.
    Scored,
    /// The ball missed; showing the result before reporting.
    Missed,
    /// The attempt was cancelled or reported; ignores further input.
    Done,
}

/// Pure, testable physics and state machine for one throw attempt.
#[derive(Clone, Debug)]
pub struct ThrowEngine {
    /// Current phase.
    pub phase: ThrowPhase,
    /// Normalised x of the bin mouth centre.
    pub bin_x: f32,
    /// Ball position in normalised viewport coordinates.
    pub ball: [f32; 2],
    /// Ball velocity in normalised viewport coordinates per second.
    pub velocity: [f32; 2],
    /// Ball rotation in radians.
    pub spin: f32,
    spin_speed: f32,
    /// Recent flight positions for the faint trail.
    pub trail: Vec<[f32; 2]>,
    drag_start: Option<[f32; 2]>,
    drag_end: [f32; 2],
    /// Seconds since launch.
    pub flight_time: f32,
    /// Set once the attempt is final.
    pub outcome: Option<ThrowOutcome>,
}

impl ThrowEngine {
    /// Start a new attempt with a deterministic bin offset from `seed`.
    pub fn new(seed: u64) -> Self {
        Self::with_bin(bin_x_for_seed(seed))
    }

    /// Start a new attempt with an explicit normalised bin centre (tests).
    pub fn with_bin(bin_x: f32) -> Self {
        Self {
            phase: ThrowPhase::Ready,
            bin_x: bin_x.clamp(0.1, 0.9),
            ball: BALL_START,
            velocity: [0.0, 0.0],
            spin: 0.0,
            spin_speed: 0.0,
            trail: Vec::new(),
            drag_start: None,
            drag_end: BALL_START,
            flight_time: 0.0,
            outcome: None,
        }
    }

    /// Begin aiming from a normalised press point.
    pub fn begin_drag(&mut self, x: f32, y: f32) {
        if self.phase != ThrowPhase::Ready || !x.is_finite() || !y.is_finite() {
            return;
        }
        self.phase = ThrowPhase::Aiming;
        self.drag_start = Some([x, y]);
        self.drag_end = [x, y];
    }

    /// Move the aim point.
    pub fn update_drag(&mut self, x: f32, y: f32) {
        if self.phase == ThrowPhase::Aiming && x.is_finite() && y.is_finite() {
            self.drag_end = [x, y];
        }
    }

    /// Abort the current drag without throwing.
    pub fn abort_drag(&mut self) {
        if self.phase == ThrowPhase::Aiming {
            self.phase = ThrowPhase::Ready;
            self.drag_start = None;
            self.drag_end = BALL_START;
        }
    }

    /// Velocity that releasing now would launch, if the swipe is upward enough.
    pub fn aim_velocity(&self) -> Option<[f32; 2]> {
        if self.phase != ThrowPhase::Aiming {
            return None;
        }
        let start = self.drag_start?;
        let dx = (self.drag_end[0] - start[0]).clamp(-MAX_SIDE, MAX_SIDE);
        let dy = (self.drag_end[1] - start[1]).clamp(-MAX_UP, MAX_SIDE);
        (dy <= -MIN_UP).then_some([dx * SWIPE_GAIN, dy * SWIPE_GAIN])
    }

    /// Launch on release. Returns whether the ball actually started flying.
    pub fn end_drag(&mut self) -> bool {
        if self.phase != ThrowPhase::Aiming {
            return false;
        }
        let velocity = self.aim_velocity();
        self.drag_start = None;
        self.drag_end = BALL_START;
        let Some(velocity) = velocity else {
            self.phase = ThrowPhase::Ready;
            return false;
        };
        self.velocity = velocity;
        self.spin_speed = velocity[0] * 16.0;
        self.ball = BALL_START;
        self.spin = 0.0;
        self.trail.clear();
        self.flight_time = 0.0;
        self.outcome = None;
        self.phase = ThrowPhase::Flying;
        true
    }

    /// Current pointer point of the aim gesture, if aiming.
    pub fn drag_point(&self) -> Option<[f32; 2]> {
        (self.phase == ThrowPhase::Aiming).then_some(self.drag_end)
    }

    /// Dotted trajectory preview for the current drag.
    pub fn preview_path(&self) -> Vec<[f32; 2]> {
        let Some(velocity) = self.aim_velocity() else {
            return Vec::new();
        };
        let mut pos = BALL_START;
        let mut vel = velocity;
        let mut points = Vec::new();
        let h = 0.035_f32;
        for _ in 0..24 {
            vel[1] += GRAVITY * h;
            pos[0] += vel[0] * h;
            pos[1] += vel[1] * h;
            if pos[1] > 1.06 || pos[1] < TOP_LIMIT - 0.05 || pos[0] < -0.08 || pos[0] > 1.08 {
                break;
            }
            points.push(pos);
        }
        points
    }

    /// Advance the flight by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        if self.phase != ThrowPhase::Flying || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(0.05);
        self.flight_time += dt;
        if self.flight_time > MAX_FLIGHT {
            self.miss();
            return;
        }
        let substeps = (dt * 240.0).ceil().max(1.0) as usize;
        let h = dt / substeps as f32;
        for _ in 0..substeps {
            let prev = self.ball;
            self.velocity[1] += GRAVITY * h;
            let next = [
                self.ball[0] + self.velocity[0] * h,
                self.ball[1] + self.velocity[1] * h,
            ];
            // The ball enters the bin only while descending through its mouth.
            if prev[1] <= BIN_MOUTH_Y && next[1] > BIN_MOUTH_Y && self.velocity[1] > 0.0 {
                let frac = ((BIN_MOUTH_Y - prev[1]) / (next[1] - prev[1])).clamp(0.0, 1.0);
                let x_at = prev[0] + (next[0] - prev[0]) * frac;
                if (x_at - self.bin_x).abs() <= BIN_HALF_W * SCORE_MARGIN {
                    self.ball = next;
                    self.spin += self.spin_speed * h;
                    self.phase = ThrowPhase::Scored;
                    self.outcome = Some(ThrowOutcome::Scored);
                    self.trail.clear();
                    return;
                }
            }
            self.ball = next;
            self.spin += self.spin_speed * h;
            if self.ball[1] < TOP_LIMIT
                || self.ball[1] > 1.04
                || self.ball[0] < -0.06
                || self.ball[0] > 1.06
            {
                self.miss();
                return;
            }
        }
        let current = self.ball;
        let push = self.trail.last().is_none_or(|last| {
            ((last[0] - current[0]).powi(2) + (last[1] - current[1]).powi(2)).sqrt() > 0.018
        });
        if push {
            if self.trail.len() >= 14 {
                self.trail.remove(0);
            }
            self.trail.push(current);
        }
    }

    fn miss(&mut self) {
        self.phase = ThrowPhase::Missed;
        self.outcome = Some(ThrowOutcome::Missed);
    }
}

/// Deterministic bin centre a little left or right of the middle, so a flat
/// vertical throw is not a guaranteed score.
pub fn bin_x_for_seed(seed: u64) -> f32 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    let frac = (z >> 40) as f32 / 16_777_216.0_f32;
    let sign = if z & 1 == 0 { -1.0 } else { 1.0 };
    0.5 + sign * (0.035 + frac * 0.055)
}

/// Pending selection snapshot owned by `AppState` while the overlay is open.
#[derive(Clone, Debug)]
pub struct PendingThrow {
    /// Paths to move to the Trash only if the throw scores.
    pub sources: Vec<std::path::PathBuf>,
    /// Active pane directory at the time the overlay started.
    pub directory: std::path::PathBuf,
}

/// `AppState`-owned handle and pending selection for the throw overlay.
#[derive(Default)]
pub struct ThrowUi {
    /// Long-lived overlay handle, created alongside the main window.
    pub overlay: Option<OverlayHandle<ThrowGame>>,
    /// Selection waiting for the throw outcome.
    pub pending: Option<PendingThrow>,
}

/// Live state of the overlay surface.
pub struct ThrowGame {
    engine: ThrowEngine,
    appearance: Appearance,
    target: String,
    app: Option<AppHandle<AppState>>,
    flight_clock: Option<f64>,
    result_since: Option<f64>,
    result_age: f32,
    reported: bool,
    last_outcome: Option<ThrowOutcome>,
}

impl ThrowGame {
    fn new(app: AppHandle<AppState>) -> Self {
        Self {
            engine: ThrowEngine::new(0),
            appearance: Appearance::Dark,
            target: String::new(),
            app: Some(app),
            flight_clock: None,
            result_since: None,
            result_age: 0.0,
            reported: false,
            last_outcome: None,
        }
    }

    pub(crate) fn begin(&mut self, appearance: Appearance, seed: u64, target: String) {
        self.engine = ThrowEngine::new(seed);
        self.appearance = appearance;
        self.target = target;
        self.flight_clock = None;
        self.result_since = None;
        self.result_age = 0.0;
        self.reported = false;
        self.last_outcome = None;
    }

    fn report(&mut self, outcome: ThrowOutcome) {
        if self.reported {
            return;
        }
        self.reported = true;
        self.last_outcome = Some(outcome);
        if let Some(app) = self.app.clone() {
            app.update(move |state, _| state.finish_throw(outcome));
        }
    }

    fn cancel(&mut self) {
        if self.engine.outcome.is_some() || self.reported {
            return;
        }
        self.engine.phase = ThrowPhase::Done;
        self.report(ThrowOutcome::Cancelled);
    }

    #[cfg(test)]
    fn preview(appearance: Appearance, bin_x: f32) -> Self {
        Self {
            engine: ThrowEngine::with_bin(bin_x),
            appearance,
            target: "demo.txt".into(),
            app: None,
            flight_clock: None,
            result_since: None,
            result_age: 0.0,
            reported: false,
            last_outcome: None,
        }
    }
}

/// Create the overlay before `App::run` and return its handle.
pub fn create(app: &mut rune::App<AppState>) -> OverlayHandle<ThrowGame> {
    let state = ThrowGame::new(app.handle());
    app.overlay(overlay_spec(), state)
}

/// Seed for the bin offset; the overlay is only started by a deliberate user
/// action, so a wall-clock seed is enough to vary attempts.
pub fn next_seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or(0);
    nanos ^ 0xA5A5_5A5A_C3C3_3C3C
}

fn overlay_spec() -> OverlaySpec<ThrowGame> {
    OverlaySpec::new("cajonera-throw", (1.0, 1.0), view)
        .options(OverlayOptions {
            placement: Some(OverlayPlacement::FullScreen),
            display: rune::DisplayTarget::UnderPointer,
            input: OverlayInput::All,
            keys: rune::KeyPolicy::OnDemand,
            ..Default::default()
        })
        .wayland_layer(WaylandLayer::Overlay)
        .on_key(on_key)
        .poll(poll)
        .on_availability(on_availability)
}

fn on_availability(game: &mut ThrowGame, availability: Availability, _tx: &mut Tx) {
    if availability == Availability::Unavailable
        && let Some(app) = game.app.clone()
    {
        app.update(|state, _| state.throw_unavailable());
    }
}

fn on_key(game: &mut ThrowGame, event: &KeyEvent, _tx: &mut Tx) -> bool {
    if event.key == Key::Escape {
        game.cancel();
        true
    } else {
        false
    }
}

fn on_secondary(game: &mut ThrowGame, _press: PointerPress, _tx: &mut Tx) {
    game.cancel();
}

fn on_drag(game: &mut ThrowGame, drag: &mut Drag, tx: &mut Tx) {
    if drag.cancelled() {
        if drag.escaped() {
            game.cancel();
        } else {
            game.engine.abort_drag();
        }
        return;
    }
    if drag.w <= 0.0 || drag.h <= 0.0 {
        return;
    }
    let x = drag.x / drag.w;
    let y = drag.y / drag.h;
    match drag.phase {
        Phase::Down => {
            if game.engine.phase == ThrowPhase::Ready {
                game.engine.begin_drag(x, y);
            }
        }
        Phase::Move => game.engine.update_drag(x, y),
        Phase::Up => {
            if game.engine.phase == ThrowPhase::Aiming {
                game.engine.update_drag(x, y);
                if game.engine.end_drag() {
                    game.flight_clock = None;
                    tx.wake_after(Duration::ZERO);
                }
            }
        }
    }
}

fn poll(game: &mut ThrowGame, now: f64, tx: &mut Tx) -> bool {
    match game.engine.phase {
        ThrowPhase::Flying => {
            let dt = game
                .flight_clock
                .map(|previous| (now - previous).clamp(0.0, 0.05) as f32)
                .unwrap_or(0.0);
            game.flight_clock = Some(now);
            if dt > 0.0 {
                game.engine.step(dt);
            }
            if game.engine.outcome.is_some() {
                game.result_since = Some(now);
                game.result_age = 0.0;
                game.flight_clock = None;
            }
            tx.instant();
            tx.wake_after(Duration::ZERO);
            true
        }
        ThrowPhase::Scored | ThrowPhase::Missed => {
            let Some(since) = game.result_since else {
                game.result_since = Some(now);
                game.result_age = 0.0;
                tx.instant();
                tx.wake_after(Duration::ZERO);
                return true;
            };
            game.result_age = (now - since).max(0.0) as f32;
            let scored = game.engine.phase == ThrowPhase::Scored;
            let hold = if scored { SCORE_HOLD } else { MISS_HOLD };
            if now - since >= hold {
                if !game.reported {
                    game.report(if scored {
                        ThrowOutcome::Scored
                    } else {
                        ThrowOutcome::Missed
                    });
                }
                false
            } else {
                tx.instant();
                tx.wake_after(Duration::ZERO);
                true
            }
        }
        _ => false,
    }
}

/// Overlay root view.
fn view(game: &ThrowGame, cx: &mut Cx<ThrowGame>) -> El {
    let p = game.appearance.palette();
    let (width, height) = cx.window_size();
    let width = width.max(1.0);
    let height = height.max(1.0);
    let paper = match game.appearance {
        Appearance::Dark => p.text_primary,
        Appearance::Light => p.surface_overlay,
    };

    let mut root = el()
        .key("throw/root")
        .w_full()
        .h_full()
        .hit()
        .role("group")
        .label(t("throw.title"))
        .on_drag(on_drag)
        .touch_drags_at_once()
        .on_secondary_press(on_secondary);

    root = root.child(hud(game, width, p));

    if matches!(game.engine.phase, ThrowPhase::Scored | ThrowPhase::Missed) {
        root = root.child(result_card(game, width, height, p));
    }

    root = root.child(bin_view(game, width, height, p));

    let ball_d = (height * 0.065).clamp(34.0, 58.0);
    let trail_len = game.engine.trail.len();
    for (index, point) in game.engine.trail.iter().enumerate() {
        let frac = (index + 1) as f32 / trail_len.max(1) as f32;
        let d = ball_d * (0.16 + 0.16 * frac);
        root = root.child(
            el().key(format!("throw/trail-{index}"))
                .pin(
                    Some(point[0] * width - d / 2.0),
                    Some(point[1] * height - d / 2.0),
                    None,
                    None,
                )
                .size(d, d)
                .radius(d / 2.0)
                .fill(paper.ink().alpha(0.08 + 0.22 * frac)),
        );
    }

    if game.engine.phase == ThrowPhase::Aiming {
        let points = game.engine.preview_path();
        let count = points.len();
        for (index, point) in points.iter().enumerate() {
            let frac = (index + 1) as f32 / count.max(1) as f32;
            let d = 4.0 + 4.0 * frac;
            root = root.child(
                el().key(format!("throw/aim-{index}"))
                    .pin(
                        Some(point[0] * width - d / 2.0),
                        Some(point[1] * height - d / 2.0),
                        None,
                        None,
                    )
                    .size(d, d)
                    .radius(d / 2.0)
                    .fill(p.accent.ink().alpha(0.22 + 0.55 * frac)),
            );
        }
        if let Some(point) = game.engine.drag_point() {
            let px = point[0] * width;
            let py = point[1] * height;
            root = root.child(
                el().key("throw/aim-point")
                    .pin(Some(px - 9.0), Some(py - 9.0), None, None)
                    .size(18.0, 18.0)
                    .radius(9.0)
                    .border(2.0, p.accent.ink().alpha(0.7)),
            );
        }
    }

    if matches!(game.engine.phase, ThrowPhase::Ready | ThrowPhase::Aiming) {
        let start_x = BALL_START[0] * width;
        let start_y = BALL_START[1] * height;
        let shadow_w = ball_d * 0.95;
        root = root.child(
            el().key("throw/ball-shadow")
                .pin(
                    Some(start_x - shadow_w / 2.0),
                    Some(start_y + ball_d * 0.42),
                    None,
                    None,
                )
                .size(shadow_w, ball_d * 0.2)
                .radius(ball_d * 0.1)
                .fill(p.shadow.ink().alpha(0.32)),
        );
    }

    if should_draw_ball(game) {
        let ball = ball_view(game, width, height, ball_d, paper, p);
        root = root.child(ball);
    }

    root
}

fn should_draw_ball(game: &ThrowGame) -> bool {
    match game.engine.phase {
        ThrowPhase::Ready | ThrowPhase::Aiming | ThrowPhase::Flying => true,
        ThrowPhase::Missed => {
            let [x, y] = game.engine.ball;
            (-0.02..=1.02).contains(&x) && (-0.02..=1.02).contains(&y)
        }
        ThrowPhase::Scored | ThrowPhase::Done => false,
    }
}

fn hud(game: &ThrowGame, width: f32, p: &theme::Palette) -> El {
    let card_w = 460.0_f32.min((width - 32.0).max(260.0));
    let left = ((width - card_w) / 2.0).max(0.0);
    let show_cancel = matches!(
        game.engine.phase,
        ThrowPhase::Ready | ThrowPhase::Aiming | ThrowPhase::Flying
    );
    let mut title_row = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(glyph(&icons::TRASH, 16.0, p.accent.ink()))
        .child(
            txt(
                t("throw.title"),
                theme::TYPE_BODY_MEDIUM,
                p.text_primary.ink(),
            )
            .key("throw/title")
            .grow(1.0)
            .shrink()
            .truncate(),
        );
    if show_cancel {
        title_row = title_row.child(
            row()
                .key("throw/cancel")
                .h(26.0)
                .px(10.0)
                .center_y()
                .radius(theme::RADIUS_SM)
                .focusable(true)
                .role("button")
                .label(t("common.cancel"))
                .fill(p.surface_active.ink())
                .border(1.0, p.border.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .on_press(|game: &mut ThrowGame, _: &mut Tx| game.cancel())
                .child(txt(
                    t("common.cancel"),
                    theme::TYPE_SMALL_MEDIUM,
                    p.text_primary.ink(),
                )),
        );
    }
    let mut card = col()
        .key("throw/hud")
        .pin(Some(left), Some(24.0), None, None)
        .w(card_w)
        .padding(14.0)
        .gap(4.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink().alpha(0.95))
        .border(1.0, p.border.ink())
        .child(title_row);
    if !game.target.is_empty() {
        card = card.child(
            txt(
                game.target.clone(),
                theme::TYPE_SMALL,
                p.text_secondary.ink(),
            )
            .key("throw/target")
            .w_full()
            .truncate(),
        );
    }
    card = card.child(
        txt(t("throw.hint"), theme::TYPE_SMALL, p.text_muted.ink())
            .key("throw/hint")
            .w_full()
            .wrap(),
    );
    if show_cancel {
        card = card.child(
            txt(
                t("throw.cancel_hint"),
                theme::TYPE_MICRO,
                p.text_muted.ink(),
            )
            .key("throw/cancel-hint")
            .w_full()
            .wrap(),
        );
    }
    card
}

fn result_card(game: &ThrowGame, width: f32, height: f32, p: &theme::Palette) -> El {
    let scored = game.engine.phase == ThrowPhase::Scored;
    let (bg, border, fg, message) = if scored {
        (
            p.success_muted,
            p.success,
            p.success,
            t("throw.result.scored"),
        )
    } else {
        (p.danger_muted, p.danger, p.danger, t("throw.result.missed"))
    };
    let card_w = 380.0_f32.min((width - 32.0).max(240.0));
    let left = ((width - card_w) / 2.0).max(0.0);
    let top = (BIN_MOUTH_Y * height - 78.0).max(150.0);
    row()
        .key("throw/result")
        .pin(Some(left), Some(top), None, None)
        .w(card_w)
        .padding(12.0)
        .center()
        .gap(8.0)
        .radius(theme::RADIUS_LG)
        .fill(bg.ink().alpha(0.96))
        .border(1.0, border.ink())
        .child(txt(
            if scored { "✓" } else { "✕" },
            theme::TYPE_BODY_MEDIUM,
            fg.ink(),
        ))
        .child(
            txt(message, theme::TYPE_BODY_MEDIUM, fg.ink())
                .grow(1.0)
                .shrink()
                .truncate(),
        )
}

fn bin_view(game: &ThrowGame, width: f32, height: f32, p: &theme::Palette) -> El {
    let bin_w = BIN_HALF_W * 2.0 * width;
    let mouth_y = BIN_MOUTH_Y * height;
    let body_h = (BIN_BODY_H * height).clamp(96.0, 220.0);
    let rim_h = (height * 0.014).clamp(10.0, 18.0);
    let total_w = bin_w * 1.4;
    let total_h = body_h + rim_h * 2.0 + 14.0;
    let left = game.engine.bin_x * width - total_w / 2.0;
    let top = mouth_y - rim_h;
    let cx = total_w / 2.0;
    let wobble = if game.engine.phase == ThrowPhase::Scored {
        (game.result_age * 28.0).sin() * (-game.result_age * 4.5).exp() * 0.14
    } else {
        0.0
    };
    let body_w = bin_w * 0.78;
    let mut body = el()
        .key("throw/bin-body")
        .pin(Some(cx - body_w / 2.0), Some(rim_h * 0.45), None, None)
        .size(body_w, body_h)
        .radius(theme::RADIUS_LG)
        .fill(p.accent.ink())
        .border(2.0, p.accent_hover.ink());
    for index in 0..3 {
        let x = body_w * (0.25 + 0.25 * index as f32);
        body = body.child(
            el().pin(Some(x - 2.0), Some(14.0), None, Some(14.0))
                .w(4.0)
                .radius(2.0)
                .fill(p.accent_active.ink().alpha(0.65)),
        );
    }
    el().key("throw/bin")
        .pin(Some(left), Some(top), None, None)
        .size(total_w, total_h)
        .rotate(wobble)
        .origin(0.5, 0.9)
        .child(
            el().key("throw/bin-shadow")
                .pin(
                    Some(cx - bin_w * 0.68),
                    Some(rim_h + body_h - 2.0),
                    None,
                    None,
                )
                .size(bin_w * 1.36, 18.0)
                .radius(9.0)
                .fill(p.shadow.ink().alpha(0.35)),
        )
        .child(body)
        .child(
            el().key("throw/bin-rim")
                .pin(Some(cx - bin_w / 2.0), Some(0.0), None, None)
                .size(bin_w, rim_h)
                .radius(rim_h / 2.0)
                .fill(p.accent_hover.ink())
                .border(2.0, p.accent_active.ink()),
        )
        .child(
            el().key("throw/bin-opening")
                .pin(Some(cx - bin_w * 0.36), Some(rim_h * 0.28), None, None)
                .size(bin_w * 0.72, rim_h * 0.44)
                .radius(rim_h * 0.22)
                .fill(p.surface_inset.ink().alpha(0.92)),
        )
}

fn ball_view(
    game: &ThrowGame,
    width: f32,
    height: f32,
    ball_d: f32,
    paper: theme::Color,
    p: &theme::Palette,
) -> El {
    let left = game.engine.ball[0] * width - ball_d / 2.0;
    let top = game.engine.ball[1] * height - ball_d / 2.0;
    let crease_color = p.shadow.ink().alpha(0.3);
    el().key("throw/ball")
        .pin(Some(left), Some(top), None, None)
        .size(ball_d, ball_d)
        .radius(ball_d / 2.0)
        .fill(paper.ink())
        .border(2.0, p.border.ink())
        .rotate(game.engine.spin)
        .origin(0.5, 0.5)
        .child(
            el().pin(Some(ball_d * 0.22), Some(ball_d * 0.3), None, None)
                .size(ball_d * 0.4, (ball_d * 0.05).max(2.0))
                .radius(2.0)
                .rotate(-0.55)
                .fill(crease_color),
        )
        .child(
            el().pin(Some(ball_d * 0.42), Some(ball_d * 0.52), None, None)
                .size(ball_d * 0.36, (ball_d * 0.05).max(2.0))
                .radius(2.0)
                .rotate(0.72)
                .fill(crease_color),
        )
        .child(
            el().pin(Some(ball_d * 0.54), Some(ball_d * 0.22), None, None)
                .size(ball_d * 0.26, (ball_d * 0.05).max(2.0))
                .radius(2.0)
                .rotate(1.1)
                .fill(crease_color),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn fly_until_done(engine: &mut ThrowEngine) -> Option<ThrowOutcome> {
        for _ in 0..120 {
            if let Some(outcome) = engine.outcome {
                return Some(outcome);
            }
            engine.step(0.02);
        }
        engine.outcome
    }

    fn swipe(engine: &mut ThrowEngine, start: [f32; 2], end: [f32; 2]) -> bool {
        engine.begin_drag(start[0], start[1]);
        engine.update_drag(end[0], end[1]);
        engine.end_drag()
    }

    #[test]
    fn bin_offset_is_deterministic_and_never_centred() {
        for seed in 0..500 {
            let x = bin_x_for_seed(seed);
            assert_eq!(x, bin_x_for_seed(seed));
            let offset = (x - 0.5).abs();
            assert!(
                (0.034..=0.091).contains(&offset),
                "offset {offset} for seed {seed}"
            );
        }
    }

    #[test]
    fn straight_up_swipe_scores_when_the_bin_is_centred() {
        let mut engine = ThrowEngine::with_bin(0.5);
        assert!(swipe(&mut engine, [0.5, 0.8], [0.5, 0.38]));
        assert_eq!(engine.phase, ThrowPhase::Flying);
        assert_eq!(fly_until_done(&mut engine), Some(ThrowOutcome::Scored));
        assert_eq!(engine.phase, ThrowPhase::Scored);
    }

    #[test]
    fn weak_throw_falls_short_and_misses() {
        let mut engine = ThrowEngine::with_bin(0.5);
        assert!(swipe(&mut engine, [0.5, 0.8], [0.5, 0.6]));
        assert_eq!(fly_until_done(&mut engine), Some(ThrowOutcome::Missed));
        assert_eq!(engine.phase, ThrowPhase::Missed);
    }

    #[test]
    fn overstrong_throw_exits_the_top_and_misses() {
        let mut engine = ThrowEngine::with_bin(0.5);
        assert!(swipe(&mut engine, [0.5, 0.8], [0.5, 0.3]));
        assert_eq!(fly_until_done(&mut engine), Some(ThrowOutcome::Missed));
    }

    #[test]
    fn straight_throw_misses_an_offset_bin_but_sideways_aim_scores() {
        let mut straight = ThrowEngine::with_bin(0.58);
        assert!(swipe(&mut straight, [0.5, 0.8], [0.5, 0.38]));
        assert_eq!(fly_until_done(&mut straight), Some(ThrowOutcome::Missed));

        let mut aimed = ThrowEngine::with_bin(0.58);
        assert!(swipe(&mut aimed, [0.5, 0.8], [0.515, 0.38]));
        assert_eq!(fly_until_done(&mut aimed), Some(ThrowOutcome::Scored));
    }

    #[test]
    fn downward_or_tiny_drags_do_not_launch() {
        let mut engine = ThrowEngine::with_bin(0.5);
        assert!(!swipe(&mut engine, [0.5, 0.8], [0.5, 0.79]));
        assert_eq!(engine.phase, ThrowPhase::Ready);
        assert!(!swipe(&mut engine, [0.5, 0.8], [0.5, 0.85]));
        assert_eq!(engine.phase, ThrowPhase::Ready);
    }

    #[test]
    fn aiming_shows_a_preview_and_abort_returns_to_ready() {
        let mut engine = ThrowEngine::with_bin(0.5);
        assert!(engine.preview_path().is_empty());
        engine.begin_drag(0.5, 0.8);
        assert_eq!(engine.phase, ThrowPhase::Aiming);
        engine.update_drag(0.5, 0.38);
        assert!(engine.aim_velocity().is_some());
        assert!(!engine.preview_path().is_empty());
        assert_eq!(engine.drag_point(), Some([0.5, 0.38]));
        engine.abort_drag();
        assert_eq!(engine.phase, ThrowPhase::Ready);
        assert!(engine.preview_path().is_empty());
    }

    #[test]
    fn cancelling_reports_cancelled_once_without_touching_the_engine_outcome() {
        let mut game = ThrowGame::preview(Appearance::Dark, 0.5);
        game.cancel();
        assert_eq!(game.last_outcome, Some(ThrowOutcome::Cancelled));
        assert_eq!(game.engine.phase, ThrowPhase::Done);
        game.cancel();
        assert_eq!(game.last_outcome, Some(ThrowOutcome::Cancelled));
    }

    #[test]
    fn overlay_view_renders_the_stage_hud_bin_and_ball() {
        let game = ThrowGame::preview(Appearance::Dark, 0.5);
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        for key in [
            "throw/root",
            "throw/hud",
            "throw/title",
            "throw/target",
            "throw/hint",
            "throw/cancel",
            "throw/cancel-hint",
            "throw/bin",
            "throw/bin-body",
            "throw/bin-rim",
            "throw/bin-opening",
            "throw/ball",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
    }

    fn element_center(rt: &Runtime<ThrowGame>, key: &str) -> (f32, f32) {
        let element = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"));
        let [x, y, w, h] = element.target;
        (x + w / 2.0, y + h / 2.0)
    }

    #[test]
    fn headless_drag_launches_the_ball() {
        let game = ThrowGame::preview(Appearance::Dark, 0.5);
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        rt.pointer_move(600.0, 640.0);
        rt.pointer_down(600.0, 640.0);
        let _ = rt.frame(0.016);
        rt.pointer_move(600.0, 560.0);
        let _ = rt.frame(0.032);
        rt.pointer_move(600.0, 304.0);
        let _ = rt.frame(0.048);
        rt.pointer_up(600.0, 304.0);
        let _ = rt.frame(0.064);
        assert_eq!(rt.state.engine.phase, ThrowPhase::Flying);
        assert!(rt.state.engine.velocity[1] < 0.0);
    }

    #[test]
    fn headless_cancel_button_reports_cancelled() {
        let game = ThrowGame::preview(Appearance::Dark, 0.5);
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        let (x, y) = element_center(&rt, "throw/cancel");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        let _ = rt.frame(0.016);
        rt.pointer_up(x, y);
        let _ = rt.frame(0.032);
        assert_eq!(rt.state.last_outcome, Some(ThrowOutcome::Cancelled));
        assert_eq!(rt.state.engine.phase, ThrowPhase::Done);
    }

    #[test]
    fn escape_key_cancels_the_attempt() {
        let mut game = ThrowGame::preview(Appearance::Dark, 0.5);
        let mut tx = Tx::default();
        let event = KeyEvent {
            key: Key::Escape,
            mods: rune::Mods::NONE,
        };
        assert!(on_key(&mut game, &event, &mut tx));
        assert_eq!(game.last_outcome, Some(ThrowOutcome::Cancelled));
        assert_eq!(game.engine.phase, ThrowPhase::Done);
    }

    #[test]
    fn overlay_view_renders_aim_preview_and_result_card() {
        let mut game = ThrowGame::preview(Appearance::Light, 0.5);
        game.engine.begin_drag(0.5, 0.8);
        game.engine.update_drag(0.5, 0.38);
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        assert!(rt.find("throw/aim-0").is_some());
        assert!(rt.find("throw/aim-point").is_some());

        let mut game = ThrowGame::preview(Appearance::Dark, 0.5);
        game.engine.phase = ThrowPhase::Scored;
        game.engine.outcome = Some(ThrowOutcome::Scored);
        game.result_age = 0.1;
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        assert!(rt.find("throw/result").is_some());
        assert!(rt.find("throw/ball").is_none());
        assert!(rt.find("throw/cancel").is_none());
    }
}
