//! "Throw to Trash": a transparent, full-screen desktop overlay with a paper
//! throw mini-game. The file operation is queued only when the throw scores;
//! cancelling leaves the selection untouched, and a miss lets the player pick
//! the ball up again.
//!
//! The overlay is a Wayland layer-shell surface (Rune's `OverlaySpec`), not a
//! normal application window: it has no decorations, no taskbar entry and
//! lets the desktop show through everywhere it does not draw.

mod crumple;
pub(crate) use crumple::{PaperKind, Sheet};

use std::cell::{Cell, RefCell};
use std::sync::OnceLock;
use std::time::Duration;

use rune::{
    AppHandle, AudioClip, AudioClipPlayer, Availability, Cx, Drag, El, Key, KeyEvent,
    OverlayHandle, OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec, Phase, Pixels,
    PointerPress, SurfaceFit, Tx, WaylandLayer, col, el, row,
};

use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, Appearance};
use crate::views::icons;
use crate::views::{Ink, glyph, txt};

// Only the finished ball and basket layers are assets. The source stays in its file view.
thread_local! {
    static BALL: Pixels = artwork(include_bytes!("../../../assets/throw/paper.png"));
    static BALL_BY_KIND: RefCell<[Option<Pixels>; PaperKind::COUNT]> =
        const { RefCell::new([const { None }; PaperKind::COUNT]) };
    static INTERIOR: Pixels = artwork(include_bytes!("../../../assets/throw/interior.png"));
    static BIN: Pixels = artwork(include_bytes!("../../../assets/throw/basket.png"));
    static BIN_PAPERS: [Pixels; BIN_PAPER_COLORS.len()] = decorative_papers();
}

fn base_paper_rgba() -> &'static (u32, u32, Vec<u8>) {
    static BASE: OnceLock<(u32, u32, Vec<u8>)> = OnceLock::new();
    BASE.get_or_init(|| {
        rune::image::png_rgba_bytes(include_bytes!("../../../assets/throw/paper.png"))
            .expect("bundled throw artwork")
    })
}

/// Tints for the crumpled paper balls already lying at the bottom of the bin.
const BIN_PAPER_COLORS: [[f32; 3]; 8] = [
    [1.00, 0.53, 0.46], // coral
    [0.42, 0.90, 0.74], // mint
    [1.00, 0.80, 0.38], // butter
    [0.66, 0.56, 1.00], // lavender
    [0.42, 0.70, 1.00], // sky
    [1.00, 0.54, 0.76], // rose
    [0.72, 0.92, 0.42], // lime
    [1.00, 0.94, 0.79], // cream
];

fn artwork(bytes: &[u8]) -> Pixels {
    let (w, h, rgba) = rune::image::png_rgba_bytes(bytes).expect("bundled throw artwork");
    Pixels::from_rgba(w, h, rgba)
}

/// Recolour the paper texture while keeping its creases and highlights.
fn tinted_paper(width: u32, height: u32, rgba: &[u8], color: [f32; 3]) -> Pixels {
    let mut tinted = Vec::with_capacity(rgba.len());
    for pixel in rgba.as_chunks::<4>().0 {
        let r = f32::from(pixel[0]) / 255.0;
        let g = f32::from(pixel[1]) / 255.0;
        let b = f32::from(pixel[2]) / 255.0;
        let lum = 0.299 * r + 0.587 * g + 0.114 * b;
        // Keep the shadows cool and let the raised folds catch white light.
        let shade = 0.13 + 0.94 * lum;
        let highlight = 0.38 * smoothstep(0.74, 1.0, lum);
        let channel = |c: f32| ((c * shade + (1.0 - c) * highlight).min(1.0) * 255.0).round() as u8;
        tinted.extend_from_slice(&[
            channel(color[0]),
            channel(color[1]),
            channel(color[2]),
            pixel[3],
        ]);
    }
    Pixels::from_rgba(width, height, tinted)
}

/// The paper ball artwork tinted for the file family being thrown away (cached per kind).
pub(crate) fn ball_artwork(kind: PaperKind) -> Pixels {
    BALL_BY_KIND.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(pixels) = &cache[kind.index()] {
            return pixels.clone();
        }
        let pixels = match crumple::paper_tint(kind) {
            Some(tint) => {
                let (w, h, rgba) = base_paper_rgba();
                tinted_paper(*w, *h, rgba, tint)
            }
            None => BALL.with(Pixels::clone),
        };
        cache[kind.index()] = Some(pixels.clone());
        pixels
    })
}

fn decorative_papers() -> [Pixels; BIN_PAPER_COLORS.len()] {
    let textures = [
        &include_bytes!("../../../assets/throw/fold.png")[..],
        &include_bytes!("../../../assets/throw/scrap.png")[..],
    ]
    .map(|bytes| rune::image::png_rgba_bytes(bytes).expect("bundled throw artwork"));
    std::array::from_fn(|index| {
        let (w, h, rgba) = &textures[index % textures.len()];
        tinted_paper(*w, *h, rgba, BIN_PAPER_COLORS[index])
    })
}

/// How long the ball rests on the bin bottom before the overlay hides and the
/// Trash operation starts.
pub const SCORE_HOLD: f64 = 0.22;

/// Minimum impact speed (points per second) that plays a bounce sound.
const BOUNCE_CUE_MIN_SPEED: f32 = 110.0;
/// How long the target file takes to crumple into the paper ball.
pub const INTRO_DURATION: f32 = 1.32;
/// Rotation the ball starts with after the crumple animation.
const INTRO_BALL_SPIN: f32 = 1.15;
/// Diameter of the crumpled sphere relative to the flat icon sheet.
pub(crate) const CRUMPLE_BALL_RATIO: f32 = 0.77;
/// Visible ball diameter relative to the bundled `paper.png` canvas.
const BALL_ART_COVERAGE: f32 = 0.96;
/// Seconds into the intro when the textured ball fades in and the sheet clears.
const BALL_FADE: (f32, f32) = (0.72, 0.82);
const SHEET_FADE: (f32, f32) = (0.80, 0.92);

/// Reference layout for previews and physics tests.
pub const BALL_START: [f32; 2] = [0.5, 0.84];
/// Normalised x of the bin centre: the bin sits on the right side of the screen.
pub const BIN_X: f32 = 0.78;
/// Normalised y of the bin mouth.
pub const BIN_MOUTH_Y: f32 = 0.32;
/// Half the outer rim width, normalised by the viewport width.
pub const BIN_HALF_W: f32 = 0.058;
/// Bin body height relative to the outer rim width (matches the basket artwork).
const BIN_BODY_ASPECT: f32 = 135.0 / 140.0;
/// Gravity in normalised viewport units per second squared.
const GRAVITY: f32 = 2.15;
/// Linear air drag per second. Gravity and drag give a terminal fall speed.
const AIR_DRAG: f32 = 0.82;
const FLIGHT_SPIN: f32 = 0.36;

// Discrete distances and heights let us test every shot with the actual solver.
const BIN_COLUMNS: [f32; 4] = [0.65, 0.72, 0.79, 0.85];
const BIN_HEIGHTS: [f32; 4] = [0.32, 0.38, 0.44, 0.50];
const BALL_HEIGHTS: [f32; 4] = [0.69, 0.75, 0.81, 0.87];
const DISTANCES: [f32; 4] = [0.25, 0.34, 0.43, 0.52];

/// Swipe distance to launch velocity conversion.
const SWIPE_GAIN: f32 = 5.0;
/// Minimum upward swipe (normalised height) that actually throws the ball.
const MIN_UP: f32 = 0.035;
/// Clamps on drag components so flicks cannot produce unbounded speeds.
const MAX_SIDE: f32 = 0.35;
const MAX_UP: f32 = 0.55;
/// Ball size relative to the viewport height, in logical points.
const BALL_HEIGHT_FRACTION: f32 = 0.075;
/// Fraction of the rim width that stays open for the ball.
const OPENING_WIDTH_RATIO: f32 = 0.82;
/// Relative width of the bin body (matches the basket artwork).
const BODY_WIDTH_RATIO: f32 = 108.0 / 140.0;
/// Bounciness and friction of the ball against the screen and the bin.
const WALL_RESTITUTION: f32 = 0.45;
const FLOOR_RESTITUTION: f32 = 0.32;
const BIN_RESTITUTION: f32 = 0.36;
const FLOOR_FRICTION: f32 = 0.71;
const BIN_FRICTION: f32 = 0.86;
/// Below this speed, while touching a surface, the ball settles.
const REST_SPEED: f32 = 55.0;
const REST_TIME: f32 = 0.22;
/// Inset of the playable area from the screen edges, in points.
const EDGE_MARGIN: f32 = 6.0;

/// What the throw overlay reports back to the file manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThrowOutcome {
    /// The ball went into the bin: move the pending selection to the Trash.
    Scored,
    /// The user cancelled with Esc, right-click or the Cancel button.
    Cancelled,
}

/// Phase of the mini-game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThrowPhase {
    /// The document is crumpling into the paper ball.
    Intro,
    /// Waiting for a swipe; the ball may be resting wherever it last stopped.
    Ready,
    /// The pointer is down and the trajectory preview is visible.
    Aiming,
    /// The ball is in flight and physics is stepping.
    Flying,
    /// The ball went into the bin; showing the result before reporting.
    Scored,
    /// The attempt was cancelled or reported; ignores further input.
    Done,
}

/// Sound cue emitted by one physics step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThrowCueKind {
    /// Floor or screen-edge bounce.
    Surface,
    /// Bin rim bar.
    Rim,
    /// Bin body wall inside the mesh.
    BinWall,
    /// Ball passed down through the open bin mouth.
    BinEntry,
    /// Ball reached the bin bottom.
    BinBottom,
}

/// One sound cue and its impact speed in points per second.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ThrowCue {
    kind: ThrowCueKind,
    speed: f32,
}

/// Geometry of the bin for one viewport, shared by the physics and the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BinLayout {
    /// Horizontal centre in points.
    pub cx: f32,
    /// Centre of the rim opening in points.
    pub mouth_y: f32,
    /// Outer rim width in points.
    pub bin_w: f32,
    /// Body width in points.
    pub body_w: f32,
    /// Body height in points.
    pub body_h: f32,
    /// Rim thickness in points.
    pub rim_h: f32,
    /// Open gap between the two rim bars in points.
    pub opening_w: f32,
}

/// Diameter of the paper ball in logical points with space to clear the rim on narrow screens.
pub fn ball_diameter(width: f32, height: f32) -> f32 {
    (height * BALL_HEIGHT_FRACTION)
        .clamp(34.0, 72.0)
        .min(width * 0.064)
}

/// Bin layout for the current viewport.
pub fn bin_layout(bin_x: f32, bin_y: f32, width: f32, height: f32) -> BinLayout {
    let unit = width.min(height * 1.6);
    // Keep the opening playable on portrait screens too.
    let bin_w = (BIN_HALF_W * 2.0 * unit)
        .max(2.5 * ball_diameter(width, height))
        .max((width * 0.072).min(height * 0.28));
    BinLayout {
        cx: bin_x * width,
        mouth_y: bin_y * height,
        bin_w,
        body_w: bin_w * BODY_WIDTH_RATIO,
        body_h: bin_w * BIN_BODY_ASPECT,
        rim_h: (bin_w * 0.14).clamp(10.0, 24.0),
        opening_w: bin_w * OPENING_WIDTH_RATIO,
    }
}

/// Pure, testable physics and state machine for one throw attempt.
#[derive(Clone, Debug)]
pub struct ThrowEngine {
    /// Current phase.
    pub phase: ThrowPhase,
    /// Normalised x of the bin mouth centre.
    pub bin_x: f32,
    pub bin_y: f32,
    start: [f32; 2],
    /// Ball position in normalised viewport coordinates.
    pub ball: [f32; 2],
    /// Ball velocity in normalised viewport coordinates per second.
    pub velocity: [f32; 2],
    /// Ball rotation in radians.
    pub spin: f32,
    /// Recent flight positions for the faint trail.
    pub trail: Vec<[f32; 2]>,
    drag_start: Option<[f32; 2]>,
    drag_end: [f32; 2],
    /// Seconds since the last launch.
    pub flight_time: f32,
    /// Progress of the document-to-ball animation in seconds.
    pub intro_t: f32,
    /// Throws that came to rest without scoring.
    pub misses: u32,
    /// Set once the attempt is final (only a scored throw finishes an attempt).
    pub outcome: Option<ThrowOutcome>,
    /// True after the ball passed down through the open bin mouth; it keeps
    /// falling inside the bin until it touches the bottom.
    pub inside_bin: bool,
    /// Bounce and bin cues produced by the most recent physics step.
    cues: Vec<ThrowCue>,
    rest_time: f32,
}

impl ThrowEngine {
    /// Start with the bin on the right side, waiting for the first throw.
    pub fn new() -> Self {
        Self::with_bin(BIN_X)
    }

    /// Start with an explicit normalised bin centre (tests).
    pub fn with_bin(bin_x: f32) -> Self {
        Self {
            phase: ThrowPhase::Ready,
            bin_x: bin_x.clamp(0.1, 0.9),
            bin_y: BIN_MOUTH_Y,
            start: BALL_START,
            ball: BALL_START,
            velocity: [0.0, 0.0],
            spin: 0.0,
            trail: Vec::new(),
            drag_start: None,
            drag_end: BALL_START,
            flight_time: 0.0,
            intro_t: 0.0,
            misses: 0,
            outcome: None,
            inside_bin: false,
            cues: Vec::new(),
            rest_time: 0.0,
        }
    }

    /// Only a new menu action changes the layout. Excluding the previous
    /// heights guarantees that neither object can repeat its last position.
    fn next_layout(&mut self) {
        let different = |mut heights: [f32; 4], previous: f32| {
            fastrand::shuffle(&mut heights);
            if heights[0] == previous {
                heights[1]
            } else {
                heights[0]
            }
        };
        self.bin_x = BIN_COLUMNS[fastrand::usize(..BIN_COLUMNS.len())];
        self.bin_y = different(BIN_HEIGHTS, self.bin_y);
        self.start = [
            self.bin_x - DISTANCES[fastrand::usize(..DISTANCES.len())],
            different(BALL_HEIGHTS, self.start[1]),
        ];
    }

    /// Restart the attempt at the intro animation.
    pub fn start_intro(&mut self) {
        self.phase = ThrowPhase::Intro;
        self.ball = self.start;
        self.velocity = [0.0, 0.0];
        self.spin = 0.0;
        self.trail.clear();
        self.drag_start = None;
        self.drag_end = self.ball;
        self.flight_time = 0.0;
        self.intro_t = 0.0;
        self.misses = 0;
        self.outcome = None;
        self.inside_bin = false;
        self.cues.clear();
        self.rest_time = 0.0;
    }

    /// Advance the crumple animation; it ends in `Ready` at the ball start.
    pub fn advance_intro(&mut self, dt: f32) {
        if self.phase != ThrowPhase::Intro || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.intro_t = (self.intro_t + dt).min(INTRO_DURATION);
        if self.intro_t >= INTRO_DURATION {
            self.phase = ThrowPhase::Ready;
            self.spin = INTRO_BALL_SPIN;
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
            self.drag_end = self.ball;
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

    /// Launch on release from the ball's current position. Returns whether the
    /// ball actually started flying.
    pub fn end_drag(&mut self) -> bool {
        if self.phase != ThrowPhase::Aiming {
            return false;
        }
        let velocity = self.aim_velocity();
        self.drag_start = None;
        self.drag_end = self.ball;
        let Some(velocity) = velocity else {
            self.phase = ThrowPhase::Ready;
            return false;
        };
        self.velocity = velocity;
        self.flight_time = 0.0;
        self.rest_time = 0.0;
        self.trail.clear();
        self.outcome = None;
        self.phase = ThrowPhase::Flying;
        true
    }

    /// Current pointer point of the aim gesture, if aiming.
    pub fn drag_point(&self) -> Option<[f32; 2]> {
        (self.phase == ThrowPhase::Aiming).then_some(self.drag_end)
    }

    /// Dotted trajectory preview for the current drag, including bounces.
    pub fn preview_path(&self, viewport: (f32, f32)) -> Vec<[f32; 2]> {
        let Some(velocity) = self.aim_velocity() else {
            return Vec::new();
        };
        let mut sim = self.clone();
        sim.velocity = velocity;
        sim.phase = ThrowPhase::Flying;
        sim.flight_time = 0.0;
        sim.rest_time = 0.0;
        sim.outcome = None;
        sim.inside_bin = false;
        sim.cues.clear();
        sim.trail.clear();
        let mut points = Vec::new();
        for _ in 0..44 {
            sim.step(0.04, viewport);
            if sim.phase != ThrowPhase::Flying {
                if sim.phase == ThrowPhase::Scored {
                    points.push(sim.ball);
                }
                break;
            }
            points.push(sim.ball);
        }
        points
    }

    /// Advance the flight by `dt` seconds and resolve all bounces.
    pub fn step(&mut self, dt: f32, viewport: (f32, f32)) {
        if self.phase != ThrowPhase::Flying || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.cues.clear();
        let dt = dt.min(0.05);
        let width = viewport.0.max(1.0);
        let height = viewport.1.max(1.0);
        self.flight_time += dt;
        let substeps = (dt * 300.0).ceil().max(1.0) as usize;
        let h = dt / substeps as f32;
        let radius = ball_diameter(width, height) * 0.5;
        let bin = bin_layout(self.bin_x, self.bin_y, width, height);
        let opening_half = bin.opening_w * 0.5;
        let max_score_offset = (opening_half - radius).max(0.0);
        // Exact integration of dv/dt = gravity - drag * v between impacts.
        // The dotted preview and real frames can use different step lengths.
        let terminal = GRAVITY * height / AIR_DRAG;
        let travel = -(-AIR_DRAG * h).exp_m1() / AIR_DRAG;
        let decay = 1. - AIR_DRAG * travel;
        let left = EDGE_MARGIN + radius;
        let right = width - EDGE_MARGIN - radius;
        let top = EDGE_MARGIN + radius;
        let floor = height - EDGE_MARGIN - radius;

        let mut pos = [self.ball[0] * width, self.ball[1] * height];
        let mut vel = [self.velocity[0] * width, self.velocity[1] * height];
        let mut spin = self.spin;

        for _ in 0..substeps {
            let prev = pos;
            pos[0] += vel[0] * travel;
            pos[1] += terminal * h + (vel[1] - terminal) * travel;
            vel[0] *= decay;
            vel[1] = terminal + (vel[1] - terminal) * decay;

            // The ball enters the bin only while descending through the open
            // mouth. It then keeps falling inside until it touches the bottom.
            if !self.inside_bin && prev[1] <= bin.mouth_y && pos[1] > bin.mouth_y && vel[1] > 0.0 {
                let frac = ((bin.mouth_y - prev[1]) / (pos[1] - prev[1])).clamp(0.0, 1.0);
                let x_at = prev[0] + (pos[0] - prev[0]) * frac;
                if (x_at - bin.cx).abs() <= max_score_offset {
                    self.inside_bin = true;
                    self.outcome = Some(ThrowOutcome::Scored);
                    self.trail.clear();
                    self.cues.push(ThrowCue {
                        kind: ThrowCueKind::BinEntry,
                        speed: vel[1],
                    });
                }
            }

            let mut contacted = false;
            let mut bottom_hit = false;
            let mut bottom_speed = 0.0;
            for (index, rect) in bin_colliders(&bin).into_iter().enumerate() {
                if let Some(impact) = collide_rect(
                    &mut pos,
                    &mut vel,
                    radius,
                    rect,
                    BIN_RESTITUTION,
                    BIN_FRICTION,
                ) {
                    contacted = true;
                    match index {
                        0 | 1 if impact > BOUNCE_CUE_MIN_SPEED => {
                            self.cues.push(ThrowCue {
                                kind: ThrowCueKind::Rim,
                                speed: impact,
                            });
                        }
                        2 | 3 if impact > BOUNCE_CUE_MIN_SPEED => {
                            self.cues.push(ThrowCue {
                                kind: ThrowCueKind::BinWall,
                                speed: impact,
                            });
                        }
                        4 if self.inside_bin => {
                            bottom_hit = true;
                            bottom_speed = impact;
                        }
                        4 if impact > BOUNCE_CUE_MIN_SPEED => {
                            self.cues.push(ThrowCue {
                                kind: ThrowCueKind::Surface,
                                speed: impact,
                            });
                        }
                        _ => {}
                    }
                }
            }
            if bottom_hit {
                self.cues.push(ThrowCue {
                    kind: ThrowCueKind::BinBottom,
                    speed: bottom_speed,
                });
                self.phase = ThrowPhase::Scored;
                self.outcome = Some(ThrowOutcome::Scored);
                self.ball = [pos[0] / width, pos[1] / height];
                self.velocity = [0.0, 0.0];
                self.spin = spin + FLIGHT_SPIN * (vel[0] / radius) * h;
                self.rest_time = 0.0;
                self.trail.clear();
                return;
            }
            if pos[0] < left {
                pos[0] = left;
                if vel[0] < 0.0 {
                    let impact = -vel[0];
                    vel[0] = -vel[0] * WALL_RESTITUTION;
                    contacted = true;
                    if impact > BOUNCE_CUE_MIN_SPEED {
                        self.cues.push(ThrowCue {
                            kind: ThrowCueKind::Surface,
                            speed: impact,
                        });
                    }
                }
            } else if pos[0] > right {
                pos[0] = right;
                if vel[0] > 0.0 {
                    let impact = vel[0];
                    vel[0] = -vel[0] * WALL_RESTITUTION;
                    contacted = true;
                    if impact > BOUNCE_CUE_MIN_SPEED {
                        self.cues.push(ThrowCue {
                            kind: ThrowCueKind::Surface,
                            speed: impact,
                        });
                    }
                }
            }
            if pos[1] < top {
                pos[1] = top;
                if vel[1] < 0.0 {
                    let impact = -vel[1];
                    vel[1] = -vel[1] * WALL_RESTITUTION;
                    contacted = true;
                    if impact > BOUNCE_CUE_MIN_SPEED {
                        self.cues.push(ThrowCue {
                            kind: ThrowCueKind::Surface,
                            speed: impact,
                        });
                    }
                }
            }
            if pos[1] > floor {
                pos[1] = floor;
                if vel[1] > 0.0 {
                    let impact = vel[1];
                    vel[1] = -vel[1] * FLOOR_RESTITUTION;
                    vel[0] *= FLOOR_FRICTION;
                    contacted = true;
                    if impact > BOUNCE_CUE_MIN_SPEED {
                        self.cues.push(ThrowCue {
                            kind: ThrowCueKind::Surface,
                            speed: impact,
                        });
                    }
                }
            }
            spin += FLIGHT_SPIN * (vel[0] / radius) * h;

            if contacted {
                let speed = (vel[0] * vel[0] + vel[1] * vel[1]).sqrt();
                if speed < REST_SPEED {
                    self.rest_time += h;
                    if self.rest_time >= REST_TIME {
                        self.phase = ThrowPhase::Ready;
                        self.ball = [pos[0] / width, pos[1] / height];
                        self.velocity = [0.0, 0.0];
                        self.spin = spin;
                        self.misses = self.misses.saturating_add(1);
                        self.rest_time = 0.0;
                        self.trail.clear();
                        return;
                    }
                } else {
                    self.rest_time = 0.0;
                }
            } else {
                self.rest_time = 0.0;
            }
        }

        self.ball = [pos[0] / width, pos[1] / height];
        self.velocity = [vel[0] / width, vel[1] / height];
        self.spin = spin;
        if !self.inside_bin {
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
    }

    fn take_cues(&mut self) -> Vec<ThrowCue> {
        std::mem::take(&mut self.cues)
    }
}

fn bin_colliders(bin: &BinLayout) -> [[f32; 4]; 5] {
    let rim_top = bin.mouth_y - bin.rim_h * 0.5;
    let rim_left = bin.cx - bin.bin_w * 0.5;
    let rim_right = bin.cx + bin.bin_w * 0.5;
    let opening_half = bin.opening_w * 0.5;
    let body_left = bin.cx - bin.body_w * 0.5;
    let body_right = bin.cx + bin.body_w * 0.5;
    let body_bottom = bin.mouth_y + bin.body_h;
    let wall = (bin.body_w * 0.14).clamp(6.0, 16.0);
    [
        // Left and right rim bars around the open mouth.
        [
            rim_left,
            rim_top,
            (bin.cx - opening_half) - rim_left,
            bin.rim_h,
        ],
        [
            bin.cx + opening_half,
            rim_top,
            rim_right - (bin.cx + opening_half),
            bin.rim_h,
        ],
        // Hollow body: left wall, right wall and bottom.
        [body_left, bin.mouth_y, wall, bin.body_h],
        [body_right - wall, bin.mouth_y, wall, bin.body_h],
        [body_left, body_bottom - wall, bin.body_w, wall],
    ]
}

fn collide_rect(
    pos: &mut [f32; 2],
    vel: &mut [f32; 2],
    radius: f32,
    rect: [f32; 4],
    restitution: f32,
    friction: f32,
) -> Option<f32> {
    let [rx, ry, rw, rh] = rect;
    let closest_x = pos[0].clamp(rx, rx + rw);
    let closest_y = pos[1].clamp(ry, ry + rh);
    let dx = pos[0] - closest_x;
    let dy = pos[1] - closest_y;
    let dist2 = dx * dx + dy * dy;
    if dist2 >= radius * radius {
        return None;
    }
    let (nx, ny, penetration) = if dist2 > 1e-6 {
        let dist = dist2.sqrt();
        (dx / dist, dy / dist, radius - dist)
    } else {
        let left = pos[0] - rx;
        let right = rx + rw - pos[0];
        let top = pos[1] - ry;
        let bottom = ry + rh - pos[1];
        let min = left.min(right).min(top).min(bottom);
        if min == left {
            (-1.0, 0.0, left + radius)
        } else if min == right {
            (1.0, 0.0, right + radius)
        } else if min == top {
            (0.0, -1.0, top + radius)
        } else {
            (0.0, 1.0, bottom + radius)
        }
    };
    pos[0] += nx * penetration;
    pos[1] += ny * penetration;
    let vn = vel[0] * nx + vel[1] * ny;
    let mut impact = 0.0;
    if vn < 0.0 {
        impact = -vn;
        vel[0] -= (1.0 + restitution) * vn * nx;
        vel[1] -= (1.0 + restitution) * vn * ny;
        let tx = -ny;
        let ty = nx;
        let vt = vel[0] * tx + vel[1] * ty;
        vel[0] -= vt * tx * (1.0 - friction);
        vel[1] -= vt * ty * (1.0 - friction);
    }
    Some(impact)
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
    pub source: Option<std::path::PathBuf>,
    pub fold: f32,
    /// Shared crumpled-sheet pixels updated by the overlay during the intro.
    pub sheet_image: Option<Pixels>,
    /// Tinted paper ball artwork for the active throw.
    pub ball_art: Option<Pixels>,
    /// App handle used to lazily attach the overlay on first use.
    pub app: Option<AppHandle<AppState>>,
    /// Long-lived overlay handle, created lazily the first time Throw to Trash runs.
    pub overlay: Option<OverlayHandle<ThrowGame>>,
    /// Selection waiting for the throw outcome.
    pub pending: Option<PendingThrow>,
}

fn load_sound_player(bytes: &[u8]) -> Option<AudioClipPlayer> {
    let clip = match AudioClip::from_wav_bytes(bytes) {
        Ok(clip) => clip,
        Err(error) => {
            tracing::debug!("throw sound decode failed: {error}");
            return None;
        }
    };
    match AudioClipPlayer::open(clip) {
        Ok(player) => Some(player),
        Err(error) => {
            tracing::debug!("throw audio unavailable: {error}");
            None
        }
    }
}

fn base_crumple_clip() -> Option<&'static AudioClip> {
    static CLIP: OnceLock<Option<AudioClip>> = OnceLock::new();
    CLIP.get_or_init(|| {
        let bytes = &include_bytes!("../../../assets/throw/crumple.wav")[..];
        match AudioClip::from_wav_bytes(bytes) {
            Ok(clip) => Some(clip),
            Err(error) => {
                tracing::debug!("throw sound decode failed: {error}");
                None
            }
        }
    })
    .as_ref()
}

/// The crumple sound, played `rate` times faster and therefore higher.
fn load_crumple(rate: f32) -> Option<AudioClipPlayer> {
    let clip = base_crumple_clip()?;
    let pitched = pitched(clip, rate)?;
    match AudioClipPlayer::open(pitched) {
        Ok(player) => Some(player),
        Err(error) => {
            tracing::debug!("throw audio unavailable: {error}");
            None
        }
    }
}

fn pitched(clip: &AudioClip, rate: f32) -> Option<AudioClip> {
    if (rate - 1.0).abs() < 1e-6 {
        return AudioClip::from_pcm_f32(
            clip.sample_rate(),
            clip.channels(),
            clip.samples().to_vec(),
        )
        .ok();
    }
    let channels = usize::from(clip.channels());
    let samples = clip.samples();
    let last = (samples.len() / channels).checked_sub(1)?;
    let frames = (last as f32 / rate) as usize + 1;
    let mut out = Vec::with_capacity(frames * channels);
    for frame in 0..frames {
        let at = frame as f64 * f64::from(rate);
        let from = (at as usize).min(last);
        let to = (from + 1).min(last);
        let part = at.fract() as f32;
        for channel in 0..channels {
            let (a, b) = (
                samples[from * channels + channel],
                samples[to * channels + channel],
            );
            out.push(a + (b - a) * part);
        }
    }
    AudioClip::from_pcm_f32(clip.sample_rate(), clip.channels(), out).ok()
}

/// One-shot players for the paper throw sound effects.
struct SfxPlayers {
    crumple_kind: PaperKind,
    crumple: Option<AudioClipPlayer>,
    whoosh: Option<AudioClipPlayer>,
    bounce: Option<AudioClipPlayer>,
    rim: Option<AudioClipPlayer>,
    bin_entry: Option<AudioClipPlayer>,
    bin_bottom: Option<AudioClipPlayer>,
}

impl SfxPlayers {
    fn open(kind: PaperKind) -> Self {
        Self {
            crumple_kind: kind,
            crumple: load_crumple(crumple::crumple_pitch(kind)),
            whoosh: load_sound_player(&include_bytes!("../../../assets/throw/whoosh.wav")[..]),
            bounce: load_sound_player(&include_bytes!("../../../assets/throw/bounce.wav")[..]),
            rim: load_sound_player(&include_bytes!("../../../assets/throw/rim.wav")[..]),
            bin_entry: load_sound_player(
                &include_bytes!("../../../assets/throw/bin-entry.wav")[..],
            ),
            bin_bottom: load_sound_player(
                &include_bytes!("../../../assets/throw/bin-bottom.wav")[..],
            ),
        }
    }

    fn players(&self) -> [&Option<AudioClipPlayer>; 6] {
        [
            &self.crumple,
            &self.whoosh,
            &self.bounce,
            &self.rim,
            &self.bin_entry,
            &self.bin_bottom,
        ]
    }

    fn stop_all(&self) {
        for player in self.players().into_iter().flatten() {
            player.stop();
        }
    }

    fn replay(player: &Option<AudioClipPlayer>, volume: f32) {
        if let Some(player) = player {
            player.stop();
            const MASTER_GAIN: f32 = 0.8;
            player.set_volume(MASTER_GAIN * volume.clamp(0.0, 1.0));
            player.play();
        }
    }

    fn play_cues(&self, cues: Vec<ThrowCue>) {
        for cue in cues {
            match cue.kind {
                ThrowCueKind::Surface => {
                    Self::replay(&self.bounce, (cue.speed / 900.0).clamp(0.28, 1.0));
                }
                ThrowCueKind::Rim => {
                    Self::replay(&self.rim, (cue.speed / 700.0).clamp(0.55, 1.0));
                }
                ThrowCueKind::BinWall => {
                    Self::replay(&self.rim, (cue.speed / 1100.0).clamp(0.25, 0.62));
                }
                ThrowCueKind::BinEntry => Self::replay(&self.bin_entry, 1.0),
                ThrowCueKind::BinBottom => Self::replay(&self.bin_bottom, 1.0),
            }
        }
    }
}

/// Lazily opened overlay sound effects; previews and tests keep it absent.
#[derive(Default)]
struct ThrowSfx {
    players: Option<SfxPlayers>,
}

impl ThrowSfx {
    fn start_intro(&mut self, kind: PaperKind) {
        let players = self.players.get_or_insert_with(|| SfxPlayers::open(kind));
        if players.crumple_kind != kind {
            players.crumple = load_crumple(crumple::crumple_pitch(kind));
            players.crumple_kind = kind;
        }
        players.stop_all();
        SfxPlayers::replay(&players.crumple, 1.0);
    }

    fn play_whoosh(&self) {
        if let Some(players) = &self.players {
            SfxPlayers::replay(&players.whoosh, 1.0);
        }
    }

    fn play_cues(&self, cues: Vec<ThrowCue>) {
        if let Some(players) = &self.players {
            players.play_cues(cues);
        }
    }

    fn stop_all(&self) {
        if let Some(players) = &self.players {
            players.stop_all();
        }
    }
}

/// Icon bounds and menu activation in the same window-local point space.
#[derive(Clone, Copy)]
pub(crate) struct Launch {
    pub center: [f32; 2],
    pub press: Option<[f32; 2]>,
    pub size: f32,
}

/// Live state of the overlay surface.
pub struct ThrowGame {
    engine: ThrowEngine,
    appearance: Appearance,
    launch: Option<Launch>,
    origin: Option<[f32; 2]>,
    sheet: Option<Sheet>,
    ball_art: Pixels,
    app: Option<AppHandle<AppState>>,
    clock: Option<f64>,
    result_since: Option<f64>,
    result_age: f32,
    reported: bool,
    last_outcome: Option<ThrowOutcome>,
    sfx: Option<ThrowSfx>,
    viewport: Cell<(f32, f32)>,
}

impl ThrowGame {
    fn new(app: AppHandle<AppState>) -> Self {
        Self {
            engine: ThrowEngine::new(),
            appearance: Appearance::Dark,
            launch: None,
            origin: None,
            sheet: None,
            ball_art: ball_artwork(PaperKind::Other),
            app: Some(app),
            clock: None,
            result_since: None,
            result_age: 0.0,
            reported: false,
            last_outcome: None,
            sfx: Some(ThrowSfx::default()),
            viewport: Cell::new((1200.0, 800.0)),
        }
    }

    pub(crate) fn begin(
        &mut self,
        appearance: Appearance,
        launch: Option<Launch>,
        kind: PaperKind,
        sheet: Option<Sheet>,
        ball_art: Pixels,
    ) {
        self.engine.next_layout();
        self.engine.start_intro();
        self.appearance = appearance;
        self.launch = launch;
        self.origin = None;
        self.sheet = sheet;
        self.ball_art = ball_art;
        self.clock = None;
        self.result_since = None;
        self.result_age = 0.0;
        self.reported = false;
        self.last_outcome = None;
        if let Some(sfx) = &mut self.sfx {
            sfx.start_intro(kind);
        }
    }

    /// Redraw the shared crumpled sheet for the current moment of the intro.
    fn crumple_sheet(&mut self) {
        let t = self.engine.intro_t;
        if t > SHEET_FADE.1 {
            return;
        }
        if let Some(sheet) = &mut self.sheet {
            sheet.draw(crumple::progress(t), CRUMPLE_BALL_RATIO);
        }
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
        if let Some(sfx) = &self.sfx {
            sfx.stop_all();
        }
        self.engine.phase = ThrowPhase::Done;
        self.report(ThrowOutcome::Cancelled);
    }

    #[cfg(test)]
    fn preview(appearance: Appearance, bin_x: f32) -> Self {
        Self {
            engine: ThrowEngine::with_bin(bin_x),
            appearance,
            launch: None,
            origin: None,
            sheet: None,
            ball_art: ball_artwork(PaperKind::Other),
            app: None,
            clock: None,
            result_since: None,
            result_age: 0.0,
            reported: false,
            last_outcome: None,
            sfx: None,
            viewport: Cell::new((1200.0, 800.0)),
        }
    }
}

/// Attach the overlay lazily on demand through the running app handle.
pub fn create(app: &AppHandle<AppState>) -> OverlayHandle<ThrowGame> {
    let app_for_game = app.clone();
    app.overlay(move || (overlay_spec(), ThrowGame::new(app_for_game)))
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
                    if let Some(sfx) = &game.sfx {
                        sfx.play_whoosh();
                    }
                    game.clock = None;
                    tx.wake_after(Duration::ZERO);
                }
            }
        }
    }
}

fn frame_dt(game: &mut ThrowGame, now: f64) -> f32 {
    let dt = game
        .clock
        .map(|previous| (now - previous).clamp(0.0, 0.05) as f32)
        .unwrap_or(0.0);
    game.clock = Some(now);
    dt
}

fn poll(game: &mut ThrowGame, now: f64, tx: &mut Tx) -> bool {
    match game.engine.phase {
        ThrowPhase::Intro => {
            let dt = frame_dt(game, now);
            if dt > 0.0 {
                let previous = game.engine.intro_t / INTRO_DURATION;
                game.engine.advance_intro(dt);
                game.crumple_sheet();
                if previous < 0.45
                    && let Some(app) = &game.app
                {
                    let fold = smoothstep(0.04, 0.45, game.engine.intro_t / INTRO_DURATION);
                    let collapsed = game.engine.intro_t >= INTRO_DURATION * 0.45;
                    app.update(move |s, tx| {
                        s.throw.fold = fold;
                        if collapsed {
                            s.collapse_throw_sources();
                        }
                        tx.instant();
                    });
                }
            }
            tx.instant();
            if game.engine.phase == ThrowPhase::Intro {
                tx.wake_after(Duration::ZERO);
            } else {
                game.clock = None;
            }
            true
        }
        ThrowPhase::Flying => {
            let dt = frame_dt(game, now);
            let viewport = game.viewport.get();
            let viewport = if viewport.0 > 1.0 && viewport.1 > 1.0 {
                viewport
            } else {
                (1200.0, 800.0)
            };
            if dt > 0.0 {
                game.engine.step(dt, viewport);
                let cues = game.engine.take_cues();
                if let Some(sfx) = &game.sfx {
                    sfx.play_cues(cues);
                }
            }
            tx.instant();
            match game.engine.phase {
                ThrowPhase::Flying => {
                    tx.wake_after(Duration::ZERO);
                }
                ThrowPhase::Scored => {
                    game.result_since = Some(now);
                    game.result_age = 0.0;
                    game.clock = None;
                    tx.wake_after(Duration::ZERO);
                }
                ThrowPhase::Ready => {
                    // The ball settled after a miss; it stays on screen and can be
                    // thrown again. No frame is needed until the next input.
                    game.clock = None;
                }
                _ => game.clock = None,
            }
            true
        }
        ThrowPhase::Scored => {
            let Some(since) = game.result_since else {
                game.result_since = Some(now);
                game.result_age = 0.0;
                tx.instant();
                tx.wake_after(Duration::ZERO);
                return true;
            };
            game.result_age = (now - since).max(0.0) as f32;
            if now - since >= SCORE_HOLD {
                if !game.reported {
                    game.report(ThrowOutcome::Scored);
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

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Overlay root view.
fn view(game: &ThrowGame, cx: &mut Cx<ThrowGame>) -> El {
    let p = game.appearance.palette();
    let (width, height) = cx.window_size();
    let width = width.max(1.0);
    let height = height.max(1.0);
    game.viewport.set((width, height));
    let paper = match game.appearance {
        Appearance::Dark | Appearance::DarkGray | Appearance::DarkLegacy => p.text_primary,
        Appearance::Light | Appearance::LightRose => p.surface_overlay,
    };
    let ball_d = ball_diameter(width, height);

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

    if game.engine.phase == ThrowPhase::Intro && game.origin.is_none() {
        root = root.on_pointer_move(locate_source);
    }
    let bin_in_front = game.engine.inside_bin || game.engine.phase == ThrowPhase::Scored;
    root = root.child(bin_papers_view(game, width, height));
    if !bin_in_front {
        root = root.child(bin_view(game, width, height));
    }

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
        let points = game.engine.preview_path((width, height));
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
        let shadow_w = ball_d * 0.95;
        root = root.child(
            el().key("throw/ball-shadow")
                .pin(
                    Some(game.engine.ball[0] * width - shadow_w / 2.0),
                    Some(game.engine.ball[1] * height + ball_d * 0.38),
                    None,
                    None,
                )
                .size(shadow_w, ball_d * 0.2)
                .radius(ball_d * 0.1)
                .fill(p.shadow.ink().alpha(0.32)),
        );
    }

    if game.engine.phase == ThrowPhase::Intro {
        root = root.child(intro_scene(game, width, height, ball_d));
    } else if matches!(
        game.engine.phase,
        ThrowPhase::Ready | ThrowPhase::Aiming | ThrowPhase::Flying | ThrowPhase::Scored
    ) {
        root = root.child(ball_shape(
            &game.ball_art,
            game.engine.ball,
            (width, height),
            ball_d,
            game.engine.spin,
            1.0,
        ));
    }

    // Once the ball passes the rim, the mesh basket is drawn in front of it so
    // the paper ball visibly falls to the bottom inside the bin.
    if bin_in_front {
        root = root.child(bin_view(game, width, height));
    }

    // Chrome stays above the playfield so a bouncing ball never covers it.
    // Only the exit control and its Esc hint are drawn; all other state is playfield.
    if matches!(
        game.engine.phase,
        ThrowPhase::Intro | ThrowPhase::Ready | ThrowPhase::Aiming | ThrowPhase::Flying
    ) && !game.engine.inside_bin
    {
        root = root.child(exit_controls(width, &p));
    }

    root
}

/// Wayland gives each surface local points. Its enter event on the newly
/// mapped layer gives the other end of the same menu click. Freeze it once;
/// subsequent pointer motion must never steer the intro.
fn locate_source(game: &mut ThrowGame, p: PointerPress) {
    if game.engine.phase == ThrowPhase::Intro
        && game.engine.intro_t < INTRO_DURATION * 0.44
        && game.origin.is_none()
        && let Some(Launch {
            center,
            press: Some(click),
            ..
        }) = game.launch
    {
        game.origin = Some([p.x + center[0] - click[0], p.y + center[1] - click[1]]);
    }
}

/// Fold the clicked entry in place: when the throw started with a crumpled
/// sheet, paint that shared image so the creases stay synced with `crumple.wav`;
/// otherwise fall back to accordion-folded slices of the row artwork.
pub(crate) fn fold_icon(
    art: impl Fn() -> El,
    size: f32,
    f: f32,
    visual: Option<(&Pixels, &Pixels)>,
) -> El {
    if f <= 0. {
        return art();
    }
    let mut slot = el().size(size, size);
    if f >= 1. {
        return slot;
    }
    if let Some((sheet_img, _)) = visual {
        let side = size * crumple::CANVAS;
        let offset = (size - side) * 0.5;
        return slot.child(
            el().key("throw/folds")
                .pin(Some(offset), Some(offset), None, None)
                .size(side, side)
                .pixels_fit(sheet_img, SurfaceFit::Fit),
        );
    }
    let mut folds = el().key("throw/folds").size(size, size);
    let strip = size / 6.;
    let squeeze = 1. - 0.68 * f;
    let lift = (std::f32::consts::PI * f).sin();
    for i in 0..6 {
        let side = if i % 2 == 0 { 1. } else { -1. };
        let left = i as f32 * strip;
        let x = (size - strip) * 0.5 + (left - (size - strip) * 0.5) * squeeze;
        let y = side * lift * size * 0.055;
        folds = folds.child(
            el().pin(Some(x), Some(y), None, None)
                .size(strip + 0.3, size)
                .clip_soft(0.)
                .child(art().pin(Some(-left), Some(0.), None, None))
                .scale_xy(squeeze, 1. - 0.58 * f)
                .skew_xy(0., side * 0.48 * lift)
                .opacity(1. - (1. + side) * 0.15 * lift),
        );
    }
    slot = slot.child(
        folds
            .rotate(-0.3 * lift)
            .scale(1. + 0.48 * lift)
            .opacity(1. - smoothstep(0.58, 0.90, f)),
    );
    // Form the ball inside the original slot, even without a pointer anchor.
    if f > 0.52 {
        slot = slot.child(BALL.with(|img| {
            ball_shape(
                img,
                [0.5, 0.5],
                (size, size),
                size,
                0.,
                CRUMPLE_BALL_RATIO * smoothstep(0.52, 0.92, f),
            )
        }));
    }
    slot
}

fn intro_scene(game: &ThrowGame, width: f32, height: f32, d: f32) -> El {
    let t = game.engine.intro_t / INTRO_DURATION;
    let mut scene = el()
        .key("throw/intro")
        .pin(Some(0.), Some(0.), None, None)
        .size(width, height);
    if t < 0.44 {
        return scene;
    }
    let [x, y] = game
        .origin
        .or(game.launch.map(|l| l.center))
        .unwrap_or([width * 0.5, height * 0.5]);
    let travel = smoothstep(0.46, 1., t);
    let arc = (std::f32::consts::PI * travel).sin();
    let center = [
        x / width * (1. - travel) + game.engine.ball[0] * travel,
        y / height * (1. - travel) + game.engine.ball[1] * travel
            - arc * (y / height * 0.45).clamp(0., 0.12),
    ];
    let seed = game.launch.map_or(0.4, |l| {
        l.size / d * (CRUMPLE_BALL_RATIO / BALL_ART_COVERAGE)
    });
    let scale = seed + (1. - seed) * smoothstep(0.46, 0.74, t) + 0.08 * arc;
    let ball_alpha = if game.sheet.is_some() {
        smoothstep(BALL_FADE.0, BALL_FADE.1, game.engine.intro_t)
    } else {
        1.0
    };
    scene = scene.child(
        ball_shape(
            &game.ball_art,
            center,
            (width, height),
            d,
            INTRO_BALL_SPIN * travel,
            scale,
        )
        .opacity(ball_alpha),
    );
    if let Some(sheet) = &game.sheet {
        let sheet_alpha = 1.0 - smoothstep(SHEET_FADE.0, SHEET_FADE.1, game.engine.intro_t);
        if sheet_alpha > 0.01 {
            let icon_d = d * scale * (BALL_ART_COVERAGE / CRUMPLE_BALL_RATIO);
            let side = icon_d * crumple::CANVAS;
            scene = scene.child(
                el().size(side, side)
                    .pixels_fit(sheet.image(), SurfaceFit::Fit)
                    .key("throw/source-icon")
                    .pin(
                        Some(center[0] * width - side / 2.0),
                        Some(center[1] * height - side / 2.0),
                        None,
                        None,
                    )
                    .rotate(INTRO_BALL_SPIN * travel)
                    .origin(0.5, 0.5)
                    .opacity(sheet_alpha),
            );
        }
    }
    scene
}

fn exit_controls(width: f32, p: &theme::Palette) -> El {
    let controls_w = 260.0_f32.min((width - 16.0).max(140.0));
    let left = ((width - controls_w) / 2.0).max(0.0);
    col()
        .key("throw/exit-controls")
        .pin(Some(left), Some(20.0), None, None)
        .w(controls_w)
        .items_center()
        .gap(6.0)
        .child(
            row()
                .key("throw/exit")
                .size(34.0, 34.0)
                .center()
                .radius(theme::RADIUS_PILL)
                .focusable(true)
                .role("button")
                .label(t("throw.exit"))
                .fill(p.surface_overlay.ink().alpha(0.92))
                .border(1.0, p.border.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .on_press(|game: &mut ThrowGame, _: &mut Tx| game.cancel())
                .child(glyph(&icons::CLOSE, 14.0, p.text_primary.ink())),
        )
        .child(
            row()
                .h(22.0)
                .px(9.0)
                .center()
                .radius(theme::RADIUS_PILL)
                .fill(p.surface_overlay.ink().alpha(0.86))
                .border(1.0, p.border.ink())
                .child(
                    txt(
                        t("throw.exit_hint"),
                        theme::TYPE_MICRO,
                        p.text_secondary.ink(),
                    )
                    .key("throw/exit-hint"),
                ),
        )
}

fn bin_wobble(game: &ThrowGame) -> f32 {
    if game.engine.phase == ThrowPhase::Scored {
        (game.result_age * 28.0).sin() * (-game.result_age * 4.5).exp() * 0.14
    } else {
        0.0
    }
}

fn bin_view(game: &ThrowGame, width: f32, height: f32) -> El {
    let layout = bin_layout(game.engine.bin_x, game.engine.bin_y, width, height);
    let scale = layout.bin_w / 140.0;
    let side = 200.0 * scale;
    let left = layout.cx - 100.0 * scale;
    let top = layout.mouth_y - 30.0 * scale;
    BIN.with(|img| el().size(side, side).pixels_fit(img, SurfaceFit::Fit))
        .key("throw/bin")
        .pin(Some(left), Some(top), None, None)
        .rotate(bin_wobble(game))
        .origin(0.5, 0.84)
}

// Positions in the 200 x 200 artwork, with the mouth at (100, 30).
// The bottom row follows the curved base. Overlap the transparent margins
// of the crumpled sprites so the visible folds touch at every scale.
// (tint, centre x, centre y, diameter, rotation)
const BIN_PILE: [(usize, f32, f32, f32, f32); BIN_PAPER_COLORS.len()] = [
    (0, 63.0, 156.0, 32.0, -0.28),
    (4, 88.0, 159.0, 30.0, 0.38),
    (1, 113.0, 157.0, 34.0, -0.10),
    (3, 138.0, 157.0, 28.0, 0.49),
    (2, 75.0, 137.0, 31.0, -0.45),
    (5, 100.0, 137.0, 29.0, 0.26),
    (6, 125.0, 137.0, 27.0, -0.62),
    (7, 88.0, 117.0, 26.0, 0.55),
];

fn bin_papers_view(game: &ThrowGame, width: f32, height: f32) -> El {
    let layout = bin_layout(game.engine.bin_x, game.engine.bin_y, width, height);
    let scale = layout.bin_w / 140.0;
    let side = 200.0 * scale;
    let left = layout.cx - 100.0 * scale;
    let top = layout.mouth_y - 30.0 * scale;
    let mut stack = el()
        .key("throw/bin-papers")
        .size(side, side)
        .pin(Some(left), Some(top), None, None)
        .rotate(bin_wobble(game))
        .origin(0.5, 0.84);
    // The rear rim stays behind the descending ball, even as the front
    // mesh moves above it in paint order.
    stack = stack.child(INTERIOR.with(|img| {
        el().key("throw/interior")
            .size(side, side)
            .pin(Some(0.0), Some(0.0), None, None)
            .pixels_fit(img, SurfaceFit::Fit)
    }));
    for (index, (tint, x, y, diameter, spin)) in BIN_PILE.into_iter().enumerate() {
        let local_left = (x - diameter * 0.5) * scale;
        let local_top = (y - diameter * 0.5) * scale;
        let diameter = diameter * scale;
        let paper = BIN_PAPERS
            .with(|papers| {
                el().size(diameter, diameter)
                    .pixels_fit(&papers[tint], SurfaceFit::Fit)
            })
            .key(format!("throw/bin-paper-{index}"))
            .pin(Some(local_left), Some(local_top), None, None)
            .rotate(spin)
            .origin(0.5, 0.5);
        stack = stack.child(paper);
    }
    stack
}

fn ball_shape(
    art: &Pixels,
    center: [f32; 2],
    viewport: (f32, f32),
    ball_d: f32,
    spin: f32,
    scale: f32,
) -> El {
    let (width, height) = viewport;
    let left = center[0] * width - ball_d / 2.0;
    let top = center[1] * height - ball_d / 2.0;
    el().size(ball_d, ball_d)
        .pixels_fit(art, SurfaceFit::Fit)
        .key("throw/ball")
        .pin(Some(left), Some(top), None, None)
        .rotate(spin)
        .origin(0.5, 0.5)
        .scale(scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    const VIEWPORT: (f32, f32) = (1200.0, 800.0);

    fn swipe(engine: &mut ThrowEngine, dx: f32, dy: f32) -> bool {
        engine.begin_drag(0.5, 0.6);
        engine.update_drag(0.5 + dx, 0.6 + dy);
        engine.end_drag()
    }

    fn fly_until_settled(engine: &mut ThrowEngine, viewport: (f32, f32)) -> Option<ThrowOutcome> {
        for _ in 0..800 {
            if engine.phase != ThrowPhase::Flying {
                return engine.outcome;
            }
            engine.step(293.0 / 1000.0, viewport);
        }
        engine.outcome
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
    fn intro_plays_before_the_ball_is_ready() {
        let mut engine = ThrowEngine::new();
        assert_eq!(engine.phase, ThrowPhase::Ready);
        engine.start_intro();
        assert_eq!(engine.phase, ThrowPhase::Intro);
        engine.advance_intro(0.4);
        assert_eq!(engine.phase, ThrowPhase::Intro);
        engine.advance_intro(INTRO_DURATION);
        assert_eq!(engine.phase, ThrowPhase::Ready);
        assert_eq!(engine.spin, INTRO_BALL_SPIN);
        assert_eq!(engine.ball, BALL_START);
        assert_eq!(engine.misses, 0);
    }

    #[test]
    fn aiming_during_intro_is_ignored() {
        let mut engine = ThrowEngine::new();
        engine.start_intro();
        engine.begin_drag(0.5, 0.6);
        assert_eq!(engine.phase, ThrowPhase::Intro);
        assert!(engine.aim_velocity().is_none());
    }

    #[test]
    fn bin_sits_on_the_right_side_of_the_viewport() {
        let width = 1200.6567_f32;
        let layout = bin_layout(BIN_X, BIN_MOUTH_Y, width, 800.0);
        assert!(layout.cx > width * 0.7);
        assert!(layout.mouth_y == BIN_MOUTH_Y * 800.0);
        assert!(layout.opening_w < layout.bin_w);
    }

    #[test]
    fn every_layout_has_a_direct_scoring_swipe() {
        for viewport in [
            (1200., 800.),
            (1920., 1080.),
            (3440., 1440.),
            (720., 1280.),
            (800., 600.),
            (2560., 720.),
            (1080., 1920.),
            (1366., 768.),
        ] {
            for x in BIN_COLUMNS {
                for y in BIN_HEIGHTS {
                    for start_y in BALL_HEIGHTS {
                        for distance in DISTANCES {
                            let mut engine = ThrowEngine::with_bin(x);
                            engine.bin_y = y;
                            engine.start = [x - distance, start_y];
                            engine.start_intro();
                            engine.advance_intro(INTRO_DURATION);
                            let bin = bin_layout(x, y, viewport.0, viewport.1);
                            assert!(
                                bin.cx - bin.bin_w / 2.
                                    > engine.ball[0] * viewport.0
                                        + ball_diameter(viewport.0, viewport.1) / 2.
                            );
                            assert!(bin.cx + bin.bin_w / 2. < viewport.0);
                            // Invert the drag equation for a high arc and check the
                            // actual gesture, rim collisions and scoring at 60 Hz.
                            let time = 1.12 + (start_y - 0.69) * 0.5 + (y - 0.32) * 1.1;
                            let travel = (1. - (-AIR_DRAG * time).exp()) / AIR_DRAG;
                            let terminal = GRAVITY / AIR_DRAG;
                            let dy =
                                ((y - start_y - terminal * time) / travel + terminal) / SWIPE_GAIN;
                            let dx = distance / travel / SWIPE_GAIN;
                            assert!(dx < MAX_SIDE && -dy < MAX_UP && start_y + dy > 0.);
                            engine.begin_drag(engine.ball[0], start_y);
                            engine.update_drag(engine.ball[0] + dx, start_y + dy);
                            assert!(engine.end_drag());
                            for _ in 0..95 {
                                engine.step(1. / 60., viewport);
                            }
                            assert_eq!(
                                engine.outcome,
                                Some(ThrowOutcome::Scored),
                                "{viewport:?} {x} {y} {start_y} {distance} {dx} {dy}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn new_round_moves_both_objects_but_a_miss_keeps_the_target() {
        let mut engine = ThrowEngine::new();
        for _ in 0..32 {
            let old = (engine.start, engine.bin_y);
            engine.next_layout();
            engine.start_intro();
            assert_ne!(engine.ball, old.0);
            assert_ne!(engine.bin_y, old.1);
            let bin = (engine.bin_x, engine.bin_y);
            engine.advance_intro(INTRO_DURATION);
            assert!(swipe(&mut engine, 0., -0.1));
            assert_eq!(fly_until_settled(&mut engine, VIEWPORT), None);
            assert_eq!((engine.bin_x, engine.bin_y), bin);
            assert_eq!(engine.phase, ThrowPhase::Ready);
        }
    }

    #[test]
    fn paper_slows_in_flight_and_the_preview_matches_the_throw() {
        let mut engine = ThrowEngine::new();
        engine.begin_drag(0.5, 0.84);
        engine.update_drag(0.575, 0.413);
        let path = engine.preview_path(VIEWPORT);
        assert!(engine.end_drag());
        let initial = engine.velocity[0];
        for point in path.iter().take(25) {
            for _ in 0..4 {
                engine.step(0.01, VIEWPORT);
            }
            assert!((engine.ball[0] - point[0]).abs() < 0.001);
            assert!((engine.ball[1] - point[1]).abs() < 0.001);
        }
        assert_eq!(engine.phase, ThrowPhase::Flying);
        assert!(engine.velocity[0] > 0. && engine.velocity[0] < initial * 0.5);
        assert_eq!(
            fly_until_settled(&mut engine, VIEWPORT),
            Some(ThrowOutcome::Scored)
        );
    }

    #[test]
    fn aimed_throw_scores_in_the_right_side_bin() {
        let mut engine = ThrowEngine::with_bin(BIN_X);
        assert!(swipe(&mut engine, 0.075, -0.427));
        assert_eq!(
            fly_until_settled(&mut engine, VIEWPORT),
            Some(ThrowOutcome::Scored)
        );
        assert_eq!(engine.phase, ThrowPhase::Scored);
        assert_eq!(engine.misses, 0);
    }

    #[test]
    fn weak_throw_settles_on_screen_and_can_be_thrown_again() {
        let mut engine = ThrowEngine::with_bin(BIN_X);
        assert!(swipe(&mut engine, 0.0, -0.18));
        assert_eq!(fly_until_settled(&mut engine, VIEWPORT), None);
        assert_eq!(engine.phase, ThrowPhase::Ready);
        assert_eq!(engine.misses, 1);
        assert_eq!(engine.outcome, None);
        assert_ne!(engine.ball, BALL_START, "the ball stays where it bounced");
        let rest = engine.ball;
        assert!(
            rest[1] > 0.8,
            "the miss should rest near the bottom: {rest:?}"
        );

        assert!(swipe(&mut engine, 0.0725, -0.47));
        assert_eq!(engine.phase, ThrowPhase::Flying);
        assert_eq!(
            fly_until_settled(&mut engine, VIEWPORT),
            Some(ThrowOutcome::Scored)
        );
        assert_eq!(engine.phase, ThrowPhase::Scored);
        assert_eq!(engine.misses, 1, "the earlier miss is remembered");
    }

    #[test]
    fn ball_bounces_off_the_screen_edges() {
        let mut engine = ThrowEngine::with_bin(BIN_X);
        assert!(swipe(&mut engine, 0.3, -0.42));
        let (width, height) = VIEWPORT;
        let radius = ball_diameter(width, height) * 0.5;
        let mut bounced_x = false;
        for _ in 0..50 {
            if engine.phase != ThrowPhase::Flying {
                break;
            }
            engine.step(0.01, VIEWPORT);
            let x = engine.ball[0] * width;
            let y = engine.ball[1] * height;
            assert!(
                (EDGE_MARGIN + radius - 0.5..=width - EDGE_MARGIN - radius + 0.5).contains(&x),
                "ball left the horizontal screen bounds: {x}"
            );
            assert!(
                (EDGE_MARGIN + radius - 0.5..=height - EDGE_MARGIN - radius + 0.5).contains(&y),
                "ball left the vertical screen bounds: {y}"
            );
            if engine.velocity[0] < -0.01 {
                bounced_x = true;
            }
        }
        assert!(bounced_x, "the ball should bounce off the right wall");
    }

    #[test]
    fn ball_bounces_on_a_bin_rim_edge() {
        let mut engine = ThrowEngine::with_bin(0.5);
        let (width, height) = VIEWPORT;
        let layout = bin_layout(0.5, BIN_MOUTH_Y, width, height);
        let radius = ball_diameter(width, height) * 0.5;
        let rim_left_center =
            ((layout.cx - layout.bin_w * 0.5) + (layout.cx - layout.opening_w * 0.5)) * 0.5;
        let rim_top = layout.mouth_y - layout.rim_h * 0.5;
        engine.phase = ThrowPhase::Flying;
        engine.ball = [rim_left_center / width, (rim_top - radius - 3.0) / height];
        engine.velocity = [0.0, 0.3];
        let mut bounced_up = false;
        for _ in 0..60 {
            engine.step(0.01, VIEWPORT);
            if engine.velocity[1] < -0.05 {
                bounced_up = true;
                break;
            }
        }
        assert!(bounced_up, "the ball should bounce upward off the rim");
    }

    #[test]
    fn ball_bounces_on_the_bin_body_wall() {
        let mut engine = ThrowEngine::with_bin(0.5);
        let (width, height) = VIEWPORT;
        let layout = bin_layout(0.5, BIN_MOUTH_Y, width, height);
        let radius = ball_diameter(width, height) * 0.5;
        let body_left = layout.cx - layout.body_w * 0.5;
        engine.phase = ThrowPhase::Flying;
        engine.ball = [
            (body_left - radius - 2.0) / width,
            (layout.mouth_y + layout.body_h * 0.35) / height,
        ];
        engine.velocity = [0.4, 0.0];
        let mut bounced_back = false;
        for _ in 0..30 {
            engine.step(0.01, VIEWPORT);
            if engine.velocity[0] < -0.01 {
                bounced_back = true;
                break;
            }
        }
        assert!(bounced_back, "the ball should bounce off the bin wall");
    }

    #[test]
    fn circle_rect_collision_reflects_and_pushes_out() {
        let mut pos = [15.0, 0.0];
        let mut vel = [100.0, 0.0];
        let hit = collide_rect(
            &mut pos,
            &mut vel,
            6.0,
            [20.0, -50.0, 40.0, 100.0],
            0.5,
            1.0,
        );
        assert!(hit.is_some());
        assert!(pos[0] <= 14.0 + 1e-4, "pushed out: {}", pos[0]);
        assert!(vel[0] < 0.0, "normal velocity reversed: {}", vel[0]);
    }

    #[test]
    fn aiming_shows_a_preview_and_abort_returns_to_ready() {
        let mut engine = ThrowEngine::with_bin(BIN_X);
        assert!(engine.preview_path(VIEWPORT).is_empty());
        engine.begin_drag(0.5, 0.6);
        assert_eq!(engine.phase, ThrowPhase::Aiming);
        engine.update_drag(0.53, 0.2);
        assert!(engine.aim_velocity().is_some());
        assert!(!engine.preview_path(VIEWPORT).is_empty());
        assert_eq!(engine.drag_point(), Some([0.53, 0.2]));
        engine.abort_drag();
        assert_eq!(engine.phase, ThrowPhase::Ready);
        assert!(engine.preview_path(VIEWPORT).is_empty());
    }

    #[test]
    fn cancelling_reports_cancelled_once_without_touching_the_engine_outcome() {
        let mut game = ThrowGame::preview(Appearance::Dark, BIN_X);
        game.cancel();
        assert_eq!(game.last_outcome, Some(ThrowOutcome::Cancelled));
        assert_eq!(game.engine.phase, ThrowPhase::Done);
        game.cancel();
        assert_eq!(game.last_outcome, Some(ThrowOutcome::Cancelled));
    }

    #[test]
    fn escape_key_cancels_the_attempt() {
        let mut game = ThrowGame::preview(Appearance::Dark, BIN_X);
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
    fn overlay_chrome_is_only_the_centered_exit_button_and_esc_hint() {
        let game = ThrowGame::preview(Appearance::Dark, BIN_X);
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        for key in [
            "throw/root",
            "throw/exit-controls",
            "throw/exit",
            "throw/exit-hint",
            "throw/bin",
            "throw/ball",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        for key in [
            "throw/hud",
            "throw/title",
            "throw/target",
            "throw/hint",
            "throw/cancel",
            "throw/cancel-hint",
            "throw/retry",
            "throw/result",
        ] {
            assert!(rt.find(key).is_none(), "unexpected chrome {key}");
        }
        let (bx, by) = element_center(&rt, "throw/exit");
        let (hx, hy) = element_center(&rt, "throw/exit-hint");
        assert!((bx - 600.0).abs() < 1.0, "exit button centered: {bx}");
        assert!((hx - 600.0).abs() < 1.0, "hint centered: {hx}");
        assert!(hy > by, "hint sits below the button: {by} -> {hy}");
        let bin = rt.find("throw/bin").expect("bin mounted");
        assert!(bin.0 > 1200.0 * 0.7, "bin is on the right: {bin:?}");
    }

    #[test]
    fn intro_joins_the_scrolled_icon_to_the_desktop_and_ignores_later_motion() {
        let mut game = ThrowGame::preview(Appearance::Light, BIN_X);
        game.begin(
            Appearance::Light,
            Some(Launch {
                center: [85., 65.],
                press: Some([309., 410.]),
                size: 20.,
            }),
            PaperKind::Text,
            Some(Sheet::new(None, false, PaperKind::Text)),
            ball_artwork(PaperKind::Text),
        );
        let mut rt = Runtime::new(game, view, (1200., 800.), Env::new(false, 1.));
        let _ = rt.frame(0.);
        rt.pointer_move(509., 510.);
        let _ = rt.frame(0.01);
        rt.pointer_move(940., 710.);
        let _ = rt.frame(0.02);
        assert_eq!(rt.state.origin, Some([285., 165.]));
        rt.update(|s, tx| {
            s.engine.intro_t = 0.45 * INTRO_DURATION;
            tx.instant();
        });
        let _ = rt.frame(0.1);
        let (x, y) = rt.find("throw/ball").unwrap();
        assert!((x - 285.).abs() < 1. && (y - 165.).abs() < 1., "{x} {y}");
        rt.update(|s, tx| {
            s.engine.intro_t = INTRO_DURATION;
            tx.instant();
        });
        let _ = rt.frame(1.);
        let (x, y) = rt.find("throw/ball").unwrap();
        let [bx, by] = rt.state.engine.ball;
        assert!(
            (x - bx * 1200.).abs() < 1. && (y - by * 800.).abs() < 1.,
            "{x} {y}"
        );
    }

    #[test]
    fn a_miss_keeps_only_the_exit_controls_and_no_retry_alert() {
        let mut game = ThrowGame::preview(Appearance::Dark, BIN_X);
        game.engine.misses = 2;
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        assert!(rt.find("throw/exit").is_some());
        assert!(rt.find("throw/exit-hint").is_some());
        assert!(rt.find("throw/retry").is_none());
        assert!(rt.find("throw/result").is_none());
        assert!(rt.find("throw/hud").is_none());
        rt.pointer_move(600.0, 640.0);
        rt.pointer_down(600.0, 640.0);
        let _ = rt.frame(0.016);
        rt.pointer_move(640.0, 560.0);
        let _ = rt.frame(0.032);
        assert_eq!(rt.state.engine.phase, ThrowPhase::Aiming);
        assert!(rt.find("throw/aim-0").is_some());
        assert!(rt.find("throw/retry").is_none());
    }

    #[test]
    fn overlay_view_renders_aim_preview_and_no_result_card_when_scored() {
        let mut game = ThrowGame::preview(Appearance::Light, BIN_X);
        game.engine.begin_drag(0.5, 0.6);
        game.engine.update_drag(0.53, 0.2);
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        assert!(rt.find("throw/aim-0").is_some());
        assert!(rt.find("throw/aim-point").is_some());

        let mut game = ThrowGame::preview(Appearance::Dark, BIN_X);
        game.engine.phase = ThrowPhase::Scored;
        game.engine.outcome = Some(ThrowOutcome::Scored);
        game.result_age = 0.1;
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        assert!(rt.find("throw/result").is_none());
        assert!(rt.find("throw/hud").is_none());
        assert!(rt.find("throw/ball").is_some());
        assert!(rt.find("throw/bin").is_some());
        assert!(rt.find("throw/exit").is_none());
    }

    #[test]
    fn headless_drag_launches_the_ball() {
        let game = ThrowGame::preview(Appearance::Dark, BIN_X);
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        rt.pointer_move(600.0, 640.0);
        rt.pointer_down(600.0, 640.0);
        let _ = rt.frame(0.016);
        rt.pointer_move(640.0, 560.0);
        let _ = rt.frame(0.032);
        rt.pointer_move(700.0, 304.0);
        let _ = rt.frame(0.048);
        rt.pointer_up(700.0, 304.0);
        let _ = rt.frame(0.064);
        assert_eq!(rt.state.engine.phase, ThrowPhase::Flying);
        assert!(rt.state.engine.velocity[1] < 0.0);
    }

    #[test]
    fn headless_cancel_button_reports_cancelled() {
        let game = ThrowGame::preview(Appearance::Dark, BIN_X);
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        let (x, y) = element_center(&rt, "throw/exit");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        let _ = rt.frame(0.016);
        rt.pointer_up(x, y);
        let _ = rt.frame(0.032);
        assert_eq!(rt.state.last_outcome, Some(ThrowOutcome::Cancelled));
        assert_eq!(rt.state.engine.phase, ThrowPhase::Done);
    }

    #[test]
    fn scored_ball_falls_to_the_bin_bottom_before_finishing() {
        let (width, height) = VIEWPORT;
        let mut engine = ThrowEngine::with_bin(BIN_X);
        engine.bin_y = 0.5;
        engine.phase = ThrowPhase::Flying;
        let layout = bin_layout(engine.bin_x, engine.bin_y, width, height);
        engine.ball = [layout.cx / width, (layout.mouth_y - 2.0) / height];
        engine.velocity = [0.0, 0.6];
        let radius = ball_diameter(width, height) * 0.5;
        let wall = (layout.body_w * 0.14).clamp(6.0, 16.0);
        let bottom_y = layout.mouth_y + layout.body_h - wall - radius;
        let mut entered_at = None;
        let mut scored_at = None;
        for frame in 0..120 {
            engine.step(1.0 / 60.0, VIEWPORT);
            let cues = engine.take_cues();
            if entered_at.is_none() && cues.iter().any(|cue| cue.kind == ThrowCueKind::BinEntry) {
                entered_at = Some(frame);
                assert_eq!(
                    engine.phase,
                    ThrowPhase::Flying,
                    "still falling inside the bin"
                );
                assert_eq!(engine.outcome, Some(ThrowOutcome::Scored));
                assert!(
                    engine.ball[1] * height > layout.mouth_y
                        && engine.ball[1] * height < bottom_y - 5.0,
                    "ball is between the mouth and bottom: {}",
                    engine.ball[1] * height
                );
            }
            if engine.phase == ThrowPhase::Scored {
                scored_at = Some(frame);
                assert_eq!(engine.outcome, Some(ThrowOutcome::Scored));
                assert!(
                    cues.iter().any(|cue| cue.kind == ThrowCueKind::BinBottom),
                    "bottom impact cue"
                );
                assert!(
                    (engine.ball[1] * height - bottom_y).abs() < 1.5,
                    "ball at bottom: {} vs {bottom_y}",
                    engine.ball[1] * height
                );
                assert_eq!(engine.velocity, [0.0, 0.0]);
                break;
            }
        }
        let entered_at = entered_at.expect("the ball entered the bin");
        let scored_at = scored_at.expect("the ball reached the bin bottom");
        assert!(
            scored_at > entered_at + 1,
            "ball falls before finishing ({entered_at} -> {scored_at})"
        );
    }

    #[test]
    fn cancelling_cannot_stop_a_ball_already_inside_the_bin() {
        let mut game = ThrowGame::preview(Appearance::Dark, BIN_X);
        game.engine.phase = ThrowPhase::Flying;
        game.engine.inside_bin = true;
        game.engine.outcome = Some(ThrowOutcome::Scored);
        game.cancel();
        assert_eq!(game.last_outcome, None);
        assert_eq!(game.engine.phase, ThrowPhase::Flying);
    }

    #[test]
    fn missed_throw_emits_surface_bounce_cues() {
        let mut engine = ThrowEngine::with_bin(BIN_X);
        assert!(swipe(&mut engine, 0.0, -0.18));
        let mut bounces = 0;
        for _ in 0..400 {
            if engine.phase != ThrowPhase::Flying {
                break;
            }
            engine.step(1.0 / 60.0, VIEWPORT);
            bounces += engine
                .take_cues()
                .iter()
                .filter(|cue| cue.kind == ThrowCueKind::Surface)
                .count();
        }
        assert_eq!(engine.phase, ThrowPhase::Ready);
        assert!(bounces >= 1, "the settling miss bounced {bounces} times");
    }

    #[test]
    fn papers_reach_the_base_or_rest_on_two_neighbours() {
        for (i, &(_, x, y, d, _)) in BIN_PILE.iter().enumerate() {
            if i < 4 {
                // Front edge of the elliptical floor inside the lower band.
                let floor = 165.0 + 10.0 * (1.0 - ((x - 100.0) / 53.0).powi(2)).sqrt();
                assert!((y + d / 2.0 - floor).abs() < 2.0, "floor contact: {i}");
            } else {
                for direction in [-1.0, 1.0] {
                    assert!(
                        BIN_PILE[..i].iter().any(|&(_, px, py, pd, _)| {
                            py > y
                                && (px - x) * direction > 0.0
                                && (px - x).hypot(py - y) <= 0.44 * (d + pd)
                        }),
                        "missing support: {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn bin_starts_with_a_pile_of_colourful_paper_balls() {
        let game = ThrowGame::preview(Appearance::Dark, BIN_X);
        let mut rt = Runtime::new(game, view, VIEWPORT, Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        let layout = bin_layout(BIN_X, BIN_MOUTH_Y, VIEWPORT.0, VIEWPORT.1);
        let mut sizes = Vec::new();
        for index in 0..BIN_PILE.len() {
            let key = format!("throw/bin-paper-{index}");
            let element = rt
                .elements()
                .into_iter()
                .find(|element| element.key.as_deref() == Some(key.as_str()))
                .unwrap_or_else(|| panic!("missing {key}"));
            let [_, _, width, _] = element.target;
            sizes.push(width);
            let (x, y) = element_center(&rt, &key);
            assert!(
                (x - layout.cx).abs() < layout.body_w * 0.5,
                "{key} inside bin horizontally: {x}"
            );
            assert!(
                y > layout.mouth_y && y < layout.mouth_y + layout.body_h,
                "{key} inside bin body: {y}"
            );
        }
        sizes.sort_by(f32::total_cmp);
        for pair in sizes.windows(2) {
            assert!(pair[1] > pair[0], "varied sizes: {sizes:?}");
        }
        for (index, color) in BIN_PAPER_COLORS.iter().enumerate() {
            for other in BIN_PAPER_COLORS.iter().skip(index + 1) {
                assert_ne!(color, other);
            }
        }
        let keys: Vec<_> = rt
            .elements()
            .into_iter()
            .filter_map(|element| element.key)
            .collect();
        let papers = keys
            .iter()
            .position(|key| key == "throw/bin-papers")
            .expect("paper pile mounted");
        let bin = keys
            .iter()
            .position(|key| key == "throw/bin")
            .expect("bin mounted");
        assert!(papers < bin, "papers sit behind the mesh: {keys:?}");
    }

    #[test]
    fn falling_ball_is_between_the_rear_rim_and_front_mesh() {
        let mut game = ThrowGame::preview(Appearance::Dark, BIN_X);
        game.engine.phase = ThrowPhase::Flying;
        game.engine.inside_bin = true;
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        let elements = rt.elements();
        let depth = |key: &str| {
            elements
                .iter()
                .position(|el| el.key.as_deref() == Some(key))
                .unwrap()
        };
        assert!(depth("throw/interior") < depth("throw/bin-paper-0"));
        assert!(depth("throw/bin-paper-0") < depth("throw/ball"));
        assert!(depth("throw/ball") < depth("throw/bin"));
    }

    #[test]
    fn pitching_the_crumple_changes_its_length_but_not_its_format() {
        let bytes = &include_bytes!("../../../assets/throw/crumple.wav")[..];
        let clip = AudioClip::from_wav_bytes(bytes).unwrap();
        assert_eq!(pitched(&clip, 1.0).unwrap().samples(), clip.samples());
        let low = pitched(&clip, 0.8).unwrap();
        assert_eq!(low.sample_rate(), clip.sample_rate());
        let ratio = low.total_frames() as f32 / clip.total_frames() as f32;
        assert!((ratio - 1.25).abs() < 0.001, "{ratio}");
    }

    #[test]
    fn intro_hands_off_the_crumpled_sheet_and_crossfades_to_the_tinted_ball() {
        let mut game = ThrowGame::preview(Appearance::Dark, BIN_X);
        game.origin = Some([260.0, 220.0]);
        game.launch = Some(Launch {
            center: [260.0, 220.0],
            press: None,
            size: 64.0,
        });
        game.sheet = Some(Sheet::new(None, false, PaperKind::Pdf));
        game.ball_art = ball_artwork(PaperKind::Pdf);
        game.engine.start_intro();
        game.engine.intro_t = 0.65;
        game.crumple_sheet();
        let mut rt = Runtime::new(game, view, VIEWPORT, Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        assert!(
            rt.find("throw/source-icon").is_some(),
            "crumpled sheet stays visible after handoff"
        );
        assert!(rt.find("throw/ball").is_some());
        rt.update(|g, tx| {
            g.engine.intro_t = 1.0;
            g.crumple_sheet();
            tx.instant();
        });
        let _ = rt.frame(0.35);
        assert!(
            rt.find("throw/source-icon").is_none(),
            "sheet clears after fading into the tinted ball"
        );
        assert!(rt.find("throw/ball").is_some());
    }

    #[test]
    fn bundled_throw_sounds_decode() {
        for bytes in [
            &include_bytes!("../../../assets/throw/crumple.wav")[..],
            &include_bytes!("../../../assets/throw/whoosh.wav")[..],
            &include_bytes!("../../../assets/throw/bounce.wav")[..],
            &include_bytes!("../../../assets/throw/rim.wav")[..],
            &include_bytes!("../../../assets/throw/bin-entry.wav")[..],
            &include_bytes!("../../../assets/throw/bin-bottom.wav")[..],
        ] {
            let clip = AudioClip::from_wav_bytes(bytes).expect("bundled throw sound");
            assert_eq!(clip.sample_rate(), 48_000);
            assert_eq!(clip.channels(), 2);
            assert!(clip.duration().as_millis() >= 150);
        }
    }
}
