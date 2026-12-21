//! "Throw to Trash": a transparent, full-screen desktop overlay with a paper
//! throw mini-game. The file operation is queued only when the throw scores;
//! cancelling leaves the selection untouched, and a miss lets the player pick
//! the ball up again.
//!
//! The overlay is a Wayland layer-shell surface (Rune's `OverlaySpec`), not a
//! normal application window: it has no decorations, no taskbar entry and
//! lets the desktop show through everywhere it does not draw.

use std::cell::Cell;
use std::time::Duration;

use rune::{
    AppHandle, Availability, Cx, Drag, El, Key, KeyEvent, OverlayHandle, OverlayInput,
    OverlayOptions, OverlayPlacement, OverlaySpec, Phase, Pixels, PointerPress, SurfaceFit, Tx,
    WaylandLayer, col, el, row,
};

use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, Appearance};
use crate::views::icons;
use crate::views::{Ink, glyph, txt};

/// Realistic crumpled paper ball illustration used for the throw game.
static CRUMPLED_BALL: rune::Icon = rune::Icon {
    name: "cajonera-crumpled-ball",
    view: 120.0,
    body: r##"<defs><radialGradient id="ballShade" cx="33%" cy="27%" r="80%"><stop offset="0" stop-color="#FFFFFF" stop-opacity="0.46"/><stop offset="0.46" stop-color="#FFFFFF" stop-opacity="0.05"/><stop offset="0.78" stop-color="#4A3B2A" stop-opacity="0.12"/><stop offset="1" stop-color="#2B2117" stop-opacity="0.42"/></radialGradient></defs><polygon points="63.4,3.5 78.2,12.8 91.7,17.6 101.3,30.2 109.8,41.4 113.1,57.9 109.1,72.4 101.9,92.4 92.3,104.7 76.5,107.6 57.9,114.1 42.1,111.3 26.4,100.4 16.4,89.3 7.9,76.4 9.4,61.3 7.6,43.2 17.4,28.2 30.7,17.9 41.6,11.1" fill="#847054"/><g stroke="#6D5A43" stroke-opacity="0.34" stroke-width="0.42" stroke-linejoin="round"><polygon points="62.3,40.8 63.7,4.8 77.4,13.4" fill="#FCF7EE"/><polygon points="62.4,42.0 77.5,14.6 68.0,44.8" fill="#E2D9CA"/><polygon points="68.8,44.1 78.3,13.9 90.6,18.2" fill="#FCF6ED"/><polygon points="69.5,44.6 91.3,18.7 100.1,30.3" fill="#E2D8CA"/><polygon points="69.0,45.6 99.7,31.3 76.9,51.1" fill="#CFC5B5"/><polygon points="78.0,50.9 100.8,31.2 108.6,41.4" fill="#E9E2D6"/><polygon points="78.4,51.7 108.9,42.2 112.0,57.3" fill="#CABFAE"/><polygon points="77.6,52.5 111.3,58.0 84.1,67.5" fill="#D3C9B8"/><polygon points="85.0,68.1 112.2,58.6 108.4,71.9" fill="#C4B8A7"/><polygon points="84.7,69.0 108.1,72.8 101.6,91.1" fill="#CCBFAC"/><polygon points="83.7,69.1 100.5,91.2 73.4,75.4" fill="#BDB09D"/><polygon points="74.2,77.0 100.3,92.2 91.9,103.0" fill="#9C8B74"/><polygon points="73.2,77.6 90.9,103.6 77.0,106.2" fill="#A3937D"/><polygon points="72.1,76.1 76.0,105.9 62.0,79.3" fill="#C4B8A3"/><polygon points="61.6,80.4 75.6,107.0 58.5,112.9" fill="#CFC3B0"/><polygon points="60.6,80.5 57.5,113.0 43.1,110.5" fill="#BFB2A0"/><polygon points="60.3,79.5 42.7,109.4 46.1,77.3" fill="#D1C7B7"/><polygon points="45.2,77.9 41.7,110.0 27.4,100.0" fill="#C7BAA6"/><polygon points="44.4,77.3 26.7,99.4 17.5,89.3" fill="#E5DDD0"/><polygon points="45.0,76.4 18.0,88.3 44.2,67.2" fill="#F3EADE"/><polygon points="43.1,67.2 16.9,88.3 9.2,76.4" fill="#F7F0E3"/><polygon points="42.9,66.4 9.0,75.6 10.4,61.9" fill="#FCF7EE"/><polygon points="43.8,65.6 11.2,61.2 37.8,51.5" fill="#E3DBCE"/><polygon points="36.7,50.8 10.2,60.5 8.5,43.9" fill="#FCF7EE"/><polygon points="36.9,49.9 8.8,43.0 17.7,29.3" fill="#FAF3E9"/><polygon points="38.2,49.9 19.0,29.3 49.8,44.2" fill="#F7F0E4"/><polygon points="49.5,43.3 18.7,28.4 30.9,19.0" fill="#FCF7EE"/><polygon points="50.2,42.8 31.6,18.5 41.6,12.2" fill="#FAF4E9"/><polygon points="51.1,43.5 42.5,12.9 60.9,41.9" fill="#F0E9DE"/><polygon points="61.2,40.7 42.8,11.8 62.7,4.8" fill="#FCF7EE"/><polygon points="60.5,61.5 61.9,43.4 67.4,46.2" fill="#F0E9DE"/><polygon points="60.9,61.7 67.9,46.5 75.7,52.0" fill="#D7CEBF"/><polygon points="61.4,62.4 76.1,52.6 82.6,67.6" fill="#C9BEAD"/><polygon points="61.3,63.0 82.5,68.3 72.2,74.5" fill="#E2DACD"/><polygon points="60.6,63.3 71.6,74.8 61.5,78.1" fill="#BEB19E"/><polygon points="59.9,63.4 60.8,78.1 46.7,75.9" fill="#D2C8B9"/><polygon points="59.4,63.0 46.2,75.6 45.4,66.4" fill="#DDD2C2"/><polygon points="59.2,62.3 45.2,65.7 39.2,51.5" fill="#E5DBCD"/><polygon points="59.4,61.7 39.4,50.9 51.0,45.2" fill="#FCF7EE"/><polygon points="60.1,61.4 51.6,45.0 61.4,43.4" fill="#F9F4EA"/></g><path d="M62.3 40.8 Q70.2 26.8 77.4 13.4 M68.0 44.8 Q65.3 44.9 62.4 42.0 M69.5 44.6 Q81.7 30.8 91.3 18.7 M76.9 51.1 Q72.2 48.1 69.0 45.6 M100.8 31.2 Q90.6 41.6 78.0 50.9 M84.1 67.5 Q81.8 58.8 77.6 52.5 M101.6 91.1 Q92.3 80.3 84.7 69.0 M77.0 106.2 Q74.1 91.7 73.2 77.6 M62.0 79.3 Q67.1 77.1 72.1 76.1 M42.7 109.4 Q43.8 94.6 46.1 77.3 M17.5 89.3 Q30.6 84.5 44.4 77.3 M43.1 67.2 Q30.9 76.6 16.9 88.3 M9.0 75.6 Q25.3 70.6 42.9 66.4 M37.8 51.5 Q24.8 55.9 11.2 61.2 M49.5 43.3 Q40.5 31.4 30.9 19.0 M60.9 41.9 Q56.1 43.8 51.1 43.5 M67.4 46.2 Q63.6 55.3 60.5 61.5 M67.9 46.5 Q65.2 54.2 60.9 61.7 M76.1 52.6 Q79.3 59.1 82.6 67.6 M59.9 63.4 Q61.3 69.8 60.8 78.1 M39.2 51.5 Q49.0 56.5 59.2 62.3 M60.1 61.4 Q56.0 52.1 51.6 45.0" fill="none" stroke="#66523D" stroke-opacity="0.36" stroke-width="0.72" stroke-linecap="round"/><polygon points="63.4,3.5 78.2,12.8 91.7,17.6 101.3,30.2 109.8,41.4 113.1,57.9 109.1,72.4 101.9,92.4 92.3,104.7 76.5,107.6 57.9,114.1 42.1,111.3 26.4,100.4 16.4,89.3 7.9,76.4 9.4,61.3 7.6,43.2 17.4,28.2 30.7,17.9 41.6,11.1" fill="url(#ballShade)"/><polygon points="63.4,3.5 78.2,12.8 91.7,17.6 101.3,30.2 109.8,41.4 113.1,57.9 109.1,72.4 101.9,92.4 92.3,104.7 76.5,107.6 57.9,114.1 42.1,111.3 26.4,100.4 16.4,89.3 7.9,76.4 9.4,61.3 7.6,43.2 17.4,28.2 30.7,17.9 41.6,11.1" fill="none" stroke="#6E5A42" stroke-opacity="0.58" stroke-width="1.25" stroke-linejoin="round"/><path d="M21 44 C27 27 43 16 61 14 C43 19 31 30 26 47 Z" fill="#FFFFFF" fill-opacity="0.42"/><path d="M84 104 C95 100 103 92 108 82 C104 95 95 103 85 107 Z" fill="#3B2E20" fill-opacity="0.22"/>"##,
};

/// Realistic wire mesh trash bin illustration used for the throw game.
static MESH_BIN: rune::Icon = rune::Icon {
    name: "cajonera-mesh-bin",
    view: 200.0,
    body: r##"<defs><linearGradient id="binBody" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#111317" stop-opacity="0.72"/><stop offset="0.24" stop-color="#333842" stop-opacity="0.38"/><stop offset="0.55" stop-color="#1A1D22" stop-opacity="0.46"/><stop offset="0.82" stop-color="#3A404A" stop-opacity="0.34"/><stop offset="1" stop-color="#0E1014" stop-opacity="0.74"/></linearGradient><linearGradient id="binRim" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#7C8490"/><stop offset="0.28" stop-color="#2B2F36"/><stop offset="0.68" stop-color="#14161A"/><stop offset="1" stop-color="#4F5661"/></linearGradient><radialGradient id="binShadow" cx="50%" cy="50%" r="50%"><stop offset="0" stop-color="#000000" stop-opacity="0.45"/><stop offset="0.62" stop-color="#000000" stop-opacity="0.22"/><stop offset="1" stop-color="#000000" stop-opacity="0"/></radialGradient><clipPath id="binClip"><path d="M30 30 L46 165 A54 10 0 0 0 154 165 L170 30 Z"/></clipPath></defs><ellipse cx="100" cy="181" rx="72" ry="12" fill="url(#binShadow)"/><path d="M30 30 L46 165 A54 10 0 0 0 154 165 L170 30 Z" fill="url(#binBody)"/><g clip-path="url(#binClip)"><path d="M194.5 10.0 L200.0 15.5 M189.0 10.0 L200.0 21.0 M183.5 10.0 L200.0 26.5 M178.0 10.0 L200.0 32.0 M172.5 10.0 L200.0 37.5 M167.0 10.0 L200.0 43.0 M161.5 10.0 L200.0 48.5 M156.0 10.0 L200.0 54.0 M150.5 10.0 L200.0 59.5 M145.0 10.0 L200.0 65.0 M139.5 10.0 L200.0 70.5 M134.0 10.0 L200.0 76.0 M128.5 10.0 L200.0 81.5 M123.0 10.0 L200.0 87.0 M117.5 10.0 L200.0 92.5 M112.0 10.0 L200.0 98.0 M106.5 10.0 L200.0 103.5 M101.0 10.0 L200.0 109.0 M95.5 10.0 L200.0 114.5 M90.0 10.0 L200.0 120.0 M84.5 10.0 L200.0 125.5 M79.0 10.0 L200.0 131.0 M73.5 10.0 L200.0 136.5 M68.0 10.0 L200.0 142.0 M62.5 10.0 L200.0 147.5 M57.0 10.0 L200.0 153.0 M51.5 10.0 L200.0 158.5 M46.0 10.0 L200.0 164.0 M40.5 10.0 L200.0 169.5 M35.0 10.0 L200.0 175.0 M29.5 10.0 L200.0 180.5 M24.0 10.0 L199.0 185.0 M18.5 10.0 L193.5 185.0 M13.0 10.0 L188.0 185.0 M7.5 10.0 L182.5 185.0 M2.0 10.0 L177.0 185.0 M0.0 13.5 L171.5 185.0 M0.0 13.5 L3.5 10.0 M0.0 19.0 L166.0 185.0 M0.0 19.0 L9.0 10.0 M0.0 24.5 L160.5 185.0 M0.0 24.5 L14.5 10.0 M0.0 30.0 L155.0 185.0 M0.0 30.0 L20.0 10.0 M0.0 35.5 L149.5 185.0 M0.0 35.5 L25.5 10.0 M0.0 41.0 L144.0 185.0 M0.0 41.0 L31.0 10.0 M0.0 46.5 L138.5 185.0 M0.0 46.5 L36.5 10.0 M0.0 52.0 L133.0 185.0 M0.0 52.0 L42.0 10.0 M0.0 57.5 L127.5 185.0 M0.0 57.5 L47.5 10.0 M0.0 63.0 L122.0 185.0 M0.0 63.0 L53.0 10.0 M0.0 68.5 L116.5 185.0 M0.0 68.5 L58.5 10.0 M0.0 74.0 L111.0 185.0 M0.0 74.0 L64.0 10.0 M0.0 79.5 L105.5 185.0 M0.0 79.5 L69.5 10.0 M0.0 85.0 L100.0 185.0 M0.0 85.0 L75.0 10.0 M0.0 90.5 L94.5 185.0 M0.0 90.5 L80.5 10.0 M0.0 96.0 L89.0 185.0 M0.0 96.0 L86.0 10.0 M0.0 101.5 L83.5 185.0 M0.0 101.5 L91.5 10.0 M0.0 107.0 L78.0 185.0 M0.0 107.0 L97.0 10.0 M0.0 112.5 L72.5 185.0 M0.0 112.5 L102.5 10.0 M0.0 118.0 L67.0 185.0 M0.0 118.0 L108.0 10.0 M0.0 123.5 L61.5 185.0 M0.0 123.5 L113.5 10.0 M0.0 129.0 L56.0 185.0 M0.0 129.0 L119.0 10.0 M0.0 134.5 L50.5 185.0 M0.0 134.5 L124.5 10.0 M0.0 140.0 L45.0 185.0 M0.0 140.0 L130.0 10.0 M0.0 145.5 L39.5 185.0 M0.0 145.5 L135.5 10.0 M0.0 151.0 L34.0 185.0 M0.0 151.0 L141.0 10.0 M0.0 156.5 L28.5 185.0 M0.0 156.5 L146.5 10.0 M0.0 162.0 L23.0 185.0 M0.0 162.0 L152.0 10.0 M0.0 167.5 L17.5 185.0 M0.0 167.5 L157.5 10.0 M0.0 173.0 L12.0 185.0 M0.0 173.0 L163.0 10.0 M0.0 178.5 L6.5 185.0 M0.0 178.5 L168.5 10.0 M0.0 184.0 L1.0 185.0 M0.0 184.0 L174.0 10.0 M4.5 185.0 L179.5 10.0 M10.0 185.0 L185.0 10.0" fill="none" stroke="#0C0E11" stroke-opacity="0.88" stroke-width="1.15"/><path d="M194.5 10.0 L200.0 15.5 M189.0 10.0 L200.0 21.0 M183.5 10.0 L200.0 26.5 M178.0 10.0 L200.0 32.0 M172.5 10.0 L200.0 37.5 M167.0 10.0 L200.0 43.0 M161.5 10.0 L200.0 48.5 M156.0 10.0 L200.0 54.0 M150.5 10.0 L200.0 59.5 M145.0 10.0 L200.0 65.0 M139.5 10.0 L200.0 70.5 M134.0 10.0 L200.0 76.0 M128.5 10.0 L200.0 81.5 M123.0 10.0 L200.0 87.0 M117.5 10.0 L200.0 92.5 M112.0 10.0 L200.0 98.0 M106.5 10.0 L200.0 103.5 M101.0 10.0 L200.0 109.0 M95.5 10.0 L200.0 114.5 M90.0 10.0 L200.0 120.0 M84.5 10.0 L200.0 125.5 M79.0 10.0 L200.0 131.0 M73.5 10.0 L200.0 136.5 M68.0 10.0 L200.0 142.0 M62.5 10.0 L200.0 147.5 M57.0 10.0 L200.0 153.0 M51.5 10.0 L200.0 158.5 M46.0 10.0 L200.0 164.0 M40.5 10.0 L200.0 169.5 M35.0 10.0 L200.0 175.0 M29.5 10.0 L200.0 180.5 M24.0 10.0 L199.0 185.0 M18.5 10.0 L193.5 185.0 M13.0 10.0 L188.0 185.0 M7.5 10.0 L182.5 185.0 M2.0 10.0 L177.0 185.0 M0.0 13.5 L171.5 185.0 M0.0 13.5 L3.5 10.0 M0.0 19.0 L166.0 185.0 M0.0 19.0 L9.0 10.0 M0.0 24.5 L160.5 185.0 M0.0 24.5 L14.5 10.0 M0.0 30.0 L155.0 185.0 M0.0 30.0 L20.0 10.0 M0.0 35.5 L149.5 185.0 M0.0 35.5 L25.5 10.0 M0.0 41.0 L144.0 185.0 M0.0 41.0 L31.0 10.0 M0.0 46.5 L138.5 185.0 M0.0 46.5 L36.5 10.0 M0.0 52.0 L133.0 185.0 M0.0 52.0 L42.0 10.0 M0.0 57.5 L127.5 185.0 M0.0 57.5 L47.5 10.0 M0.0 63.0 L122.0 185.0 M0.0 63.0 L53.0 10.0 M0.0 68.5 L116.5 185.0 M0.0 68.5 L58.5 10.0 M0.0 74.0 L111.0 185.0 M0.0 74.0 L64.0 10.0 M0.0 79.5 L105.5 185.0 M0.0 79.5 L69.5 10.0 M0.0 85.0 L100.0 185.0 M0.0 85.0 L75.0 10.0 M0.0 90.5 L94.5 185.0 M0.0 90.5 L80.5 10.0 M0.0 96.0 L89.0 185.0 M0.0 96.0 L86.0 10.0 M0.0 101.5 L83.5 185.0 M0.0 101.5 L91.5 10.0 M0.0 107.0 L78.0 185.0 M0.0 107.0 L97.0 10.0 M0.0 112.5 L72.5 185.0 M0.0 112.5 L102.5 10.0 M0.0 118.0 L67.0 185.0 M0.0 118.0 L108.0 10.0 M0.0 123.5 L61.5 185.0 M0.0 123.5 L113.5 10.0 M0.0 129.0 L56.0 185.0 M0.0 129.0 L119.0 10.0 M0.0 134.5 L50.5 185.0 M0.0 134.5 L124.5 10.0 M0.0 140.0 L45.0 185.0 M0.0 140.0 L130.0 10.0 M0.0 145.5 L39.5 185.0 M0.0 145.5 L135.5 10.0 M0.0 151.0 L34.0 185.0 M0.0 151.0 L141.0 10.0 M0.0 156.5 L28.5 185.0 M0.0 156.5 L146.5 10.0 M0.0 162.0 L23.0 185.0 M0.0 162.0 L152.0 10.0 M0.0 167.5 L17.5 185.0 M0.0 167.5 L157.5 10.0 M0.0 173.0 L12.0 185.0 M0.0 173.0 L163.0 10.0 M0.0 178.5 L6.5 185.0 M0.0 178.5 L168.5 10.0 M0.0 184.0 L1.0 185.0 M0.0 184.0 L174.0 10.0 M4.5 185.0 L179.5 10.0 M10.0 185.0 L185.0 10.0" fill="none" stroke="#AEB6C3" stroke-opacity="0.22" stroke-width="0.42" transform="translate(0.8 0.8)"/><ellipse cx="100" cy="166" rx="54" ry="11" fill="#0B0C0F" fill-opacity="0.78"/><path d="M47 32 L58 164 L68 166 L57 32 Z" fill="#FFFFFF" fill-opacity="0.10"/><path d="M142 32 L131 164 L121 166 L132 32 Z" fill="#FFFFFF" fill-opacity="0.06"/></g><ellipse cx="100" cy="30" rx="65" ry="8" fill="#0E1013" fill-opacity="0.94"/><ellipse cx="100" cy="31" rx="58" ry="5.5" fill="#07080A" fill-opacity="0.92"/><ellipse cx="100" cy="30" rx="68" ry="8.8" fill="none" stroke="url(#binRim)" stroke-width="5.6"/><path d="M35 27 C44 21 66 18 92 18 C116 18 137 20 154 25" fill="none" stroke="#C7CED8" stroke-opacity="0.55" stroke-width="1.15" stroke-linecap="round"/><path d="M39 34 C52 39 74 41 100 41 C126 41 148 38 161 33" fill="none" stroke="#050608" stroke-opacity="0.62" stroke-width="1.25" stroke-linecap="round"/><path d="M46 165 A54 10 0 0 0 154 165" fill="none" stroke="url(#binRim)" stroke-width="4.6"/><path d="M47 170 A54 10 0 0 0 153 170" fill="none" stroke="#07080A" stroke-opacity="0.65" stroke-width="1.2" stroke-linecap="round"/>"##,
};

/// How long the scored message stays visible before the overlay hides and the
/// Trash operation starts.
pub const SCORE_HOLD: f64 = 0.65;
/// How long the target file takes to crumple into the paper ball.
pub const INTRO_DURATION: f32 = 0.95;
/// Rotation the ball starts with after the crumple animation.
const INTRO_BALL_SPIN: f32 = 4.2;

/// Normalised start position of the paper ball (x right, y down).
pub const BALL_START: [f32; 2] = [0.5, 0.84];
/// Normalised x of the bin centre: the bin sits on the right side of the screen.
pub const BIN_X: f32 = 0.78;
/// Normalised y of the bin mouth.
pub const BIN_MOUTH_Y: f32 = 0.32;
/// Half the outer rim width, normalised by the viewport width.
pub const BIN_HALF_W: f32 = 0.058;
/// Bin body height relative to the outer rim width (matches the SVG mesh bin).
const BIN_BODY_ASPECT: f32 = 135.0 / 140.0;
/// Gravity in normalised viewport units per second squared.
const GRAVITY: f32 = 5.4;
/// Swipe distance to launch velocity conversion.
const SWIPE_GAIN: f32 = 6.5;
/// Minimum upward swipe (normalised height) that actually throws the ball.
const MIN_UP: f32 = 0.035;
/// Clamps on drag components so flicks cannot produce unbounded speeds.
const MAX_SIDE: f32 = 0.35;
const MAX_UP: f32 = 0.55;
/// Ball size relative to the viewport height, in logical points.
const BALL_HEIGHT_FRACTION: f32 = 0.075;
/// Fraction of the rim width that stays open for the ball.
const OPENING_WIDTH_RATIO: f32 = 0.82;
/// Relative width of the bin body (matches the SVG mesh bin).
const BODY_WIDTH_RATIO: f32 = 108.0 / 140.0;
/// Bounciness and friction of the ball against the screen and the bin.
const WALL_RESTITUTION: f32 = 0.68;
const FLOOR_RESTITUTION: f32 = 0.55;
const BIN_RESTITUTION: f32 = 0.46;
const FLOOR_FRICTION: f32 = 0.84;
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

/// Diameter of the paper ball in logical points for a viewport height.
pub fn ball_diameter(height: f32) -> f32 {
    (height * BALL_HEIGHT_FRACTION).clamp(34.0, 58.0)
}

/// Bin layout for the current viewport.
pub fn bin_layout(bin_x: f32, width: f32, height: f32) -> BinLayout {
    let unit = width.min(height * 1.6);
    let bin_w = BIN_HALF_W * 2.0 * unit;
    BinLayout {
        cx: bin_x * width,
        mouth_y: BIN_MOUTH_Y * height,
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
            rest_time: 0.0,
        }
    }

    /// Restart the attempt at the intro animation.
    pub fn start_intro(&mut self) {
        self.phase = ThrowPhase::Intro;
        self.ball = BALL_START;
        self.velocity = [0.0, 0.0];
        self.spin = 0.0;
        self.trail.clear();
        self.drag_start = None;
        self.drag_end = BALL_START;
        self.flight_time = 0.0;
        self.intro_t = 0.0;
        self.misses = 0;
        self.outcome = None;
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

    /// Launch on release from the ball's current position. Returns whether the
    /// ball actually started flying.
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
        sim.trail.clear();
        let mut points = Vec::new();
        for _ in 0..34 {
            sim.step(0.03, viewport);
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
        let dt = dt.min(0.05);
        let width = viewport.0.max(1.0);
        let height = viewport.1.max(1.0);
        self.flight_time += dt;
        let substeps = (dt * 300.0).ceil().max(1.0) as usize;
        let h = dt / substeps as f32;
        let radius = ball_diameter(height) * 0.5;
        let bin = bin_layout(self.bin_x, width, height);
        let opening_half = bin.opening_w * 0.5;
        let max_score_offset = (opening_half - radius).max(0.0);
        let colliders = bin_colliders(&bin);
        let gravity = GRAVITY * height;
        let left = EDGE_MARGIN + radius;
        let right = width - EDGE_MARGIN - radius;
        let top = EDGE_MARGIN + radius;
        let floor = height - EDGE_MARGIN - radius;

        let mut pos = [self.ball[0] * width, self.ball[1] * height];
        let mut vel = [self.velocity[0] * width, self.velocity[1] * height];
        let mut spin = self.spin;

        for _ in 0..substeps {
            let prev = pos;
            vel[1] += gravity * h;
            pos[0] += vel[0] * h;
            pos[1] += vel[1] * h;

            // The ball scores only while descending through the open mouth.
            if prev[1] <= bin.mouth_y && pos[1] > bin.mouth_y && vel[1] > 0.0 {
                let frac = ((bin.mouth_y - prev[1]) / (pos[1] - prev[1])).clamp(0.0, 1.0);
                let x_at = prev[0] + (pos[0] - prev[0]) * frac;
                if (x_at - bin.cx).abs() <= max_score_offset {
                    self.phase = ThrowPhase::Scored;
                    self.outcome = Some(ThrowOutcome::Scored);
                    self.ball = [x_at / width, bin.mouth_y / height];
                    self.velocity = [0.0, 0.0];
                    self.spin = spin + (vel[0] / radius) * h;
                    self.trail.clear();
                    return;
                }
            }

            let mut contacted = false;
            for rect in colliders {
                if collide_rect(
                    &mut pos,
                    &mut vel,
                    radius,
                    rect,
                    BIN_RESTITUTION,
                    BIN_FRICTION,
                ) {
                    contacted = true;
                }
            }
            if pos[0] < left {
                pos[0] = left;
                if vel[0] < 0.0 {
                    vel[0] = -vel[0] * WALL_RESTITUTION;
                    contacted = true;
                }
            } else if pos[0] > right {
                pos[0] = right;
                if vel[0] > 0.0 {
                    vel[0] = -vel[0] * WALL_RESTITUTION;
                    contacted = true;
                }
            }
            if pos[1] < top {
                pos[1] = top;
                if vel[1] < 0.0 {
                    vel[1] = -vel[1] * WALL_RESTITUTION;
                    contacted = true;
                }
            }
            if pos[1] > floor {
                pos[1] = floor;
                if vel[1] > 0.0 {
                    vel[1] = -vel[1] * FLOOR_RESTITUTION;
                    vel[0] *= FLOOR_FRICTION;
                    contacted = true;
                }
            }
            spin += (vel[0] / radius) * h;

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
) -> bool {
    let [rx, ry, rw, rh] = rect;
    let closest_x = pos[0].clamp(rx, rx + rw);
    let closest_y = pos[1].clamp(ry, ry + rh);
    let dx = pos[0] - closest_x;
    let dy = pos[1] - closest_y;
    let dist2 = dx * dx + dy * dy;
    if dist2 >= radius * radius {
        return false;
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
    if vn < 0.0 {
        vel[0] -= (1.0 + restitution) * vn * nx;
        vel[1] -= (1.0 + restitution) * vn * ny;
        let tx = -ny;
        let ty = nx;
        let vt = vel[0] * tx + vel[1] * ty;
        vel[0] -= vt * tx * (1.0 - friction);
        vel[1] -= vt * ty * (1.0 - friction);
    }
    true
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
    sheet_label: String,
    file_icon: Option<Pixels>,
    target_is_dir: bool,
    app: Option<AppHandle<AppState>>,
    clock: Option<f64>,
    result_since: Option<f64>,
    result_age: f32,
    reported: bool,
    last_outcome: Option<ThrowOutcome>,
    viewport: Cell<(f32, f32)>,
}

impl ThrowGame {
    fn new(app: AppHandle<AppState>) -> Self {
        Self {
            engine: ThrowEngine::new(),
            appearance: Appearance::Dark,
            target: String::new(),
            sheet_label: String::new(),
            file_icon: None,
            target_is_dir: false,
            app: Some(app),
            clock: None,
            result_since: None,
            result_age: 0.0,
            reported: false,
            last_outcome: None,
            viewport: Cell::new((1200.0, 800.0)),
        }
    }

    pub(crate) fn begin(
        &mut self,
        appearance: Appearance,
        target: String,
        sheet_label: String,
        file_icon: Option<Pixels>,
        target_is_dir: bool,
    ) {
        self.engine.start_intro();
        self.appearance = appearance;
        self.target = target;
        self.sheet_label = sheet_label;
        self.file_icon = file_icon;
        self.target_is_dir = target_is_dir;
        self.clock = None;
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
            target: "Objetivo: demo.txt".into(),
            sheet_label: "demo.txt".into(),
            file_icon: None,
            target_is_dir: false,
            app: None,
            clock: None,
            result_since: None,
            result_age: 0.0,
            reported: false,
            last_outcome: None,
            viewport: Cell::new((1200.0, 800.0)),
        }
    }
}

/// Create the overlay before App::run and return its handle.
pub fn create(app: &mut rune::App<AppState>) -> OverlayHandle<ThrowGame> {
    let state = ThrowGame::new(app.handle());
    app.overlay(overlay_spec(), state)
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
                game.engine.advance_intro(dt);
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

fn ease_in_cubic(t: f32) -> f32 {
    t * t * t
}

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn ease_out_back(t: f32) -> f32 {
    let c1 = 1.70158_f32;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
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
        Appearance::Dark => p.text_primary,
        Appearance::Light => p.surface_overlay,
    };
    let paper_ink = match game.appearance {
        Appearance::Dark => p.surface_inset,
        Appearance::Light => p.text_primary,
    };
    let ball_d = ball_diameter(height);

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

    root = root.child(bin_view(game, width, height));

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
        root = root.child(intro_scene(
            game, width, height, p, paper, paper_ink, ball_d,
        ));
    } else if matches!(
        game.engine.phase,
        ThrowPhase::Ready | ThrowPhase::Aiming | ThrowPhase::Flying
    ) {
        root = root.child(ball_shape(
            game.engine.ball,
            (width, height),
            ball_d,
            game.engine.spin,
            1.0,
        ));
    }

    // Chrome stays above the playfield so a bouncing ball never covers it.
    root = root.child(hud(game, width, p));
    if game.engine.phase == ThrowPhase::Scored {
        root = root.child(result_card(width, height, p));
    }

    root
}

fn intro_scene(
    game: &ThrowGame,
    width: f32,
    height: f32,
    p: &theme::Palette,
    paper: theme::Color,
    paper_ink: theme::Color,
    ball_d: f32,
) -> El {
    let t = (game.engine.intro_t / INTRO_DURATION).clamp(0.0, 1.0);
    let cx = BALL_START[0] * width;
    let cy = BALL_START[1] * height;
    let mut scene = el()
        .key("throw/intro")
        .pin(Some(0.0), Some(0.0), None, None)
        .size(width, height);

    let burst = ((t - 0.28) / 0.55).clamp(0.0, 1.0);
    if burst > 0.0 && burst < 1.0 {
        let ease = ease_out_cubic(burst);
        for index in 0..7 {
            let angle = -2.6 + index as f32 * 0.78;
            let dist = (24.0 + 92.0 * ease) * if index % 2 == 0 { 1.0 } else { 0.7 };
            let size = (6.0 + (index % 3) as f32 * 2.2) * (1.0 - burst * 0.4);
            let x = cx + angle.cos() * dist - size / 2.0;
            let y = cy + angle.sin() * dist - 24.0 * ease - size / 2.0;
            scene = scene.child(
                el().key(format!("throw/scrap-{index}"))
                    .pin(Some(x), Some(y), None, None)
                    .size(size, size * 0.72)
                    .radius(1.6)
                    .rotate(angle + burst * 5.5)
                    .opacity((1.0 - burst).clamp(0.0, 1.0) * 0.85)
                    .fill(if index % 3 == 0 {
                        paper.ink()
                    } else {
                        paper_ink.ink().alpha(0.75)
                    }),
            );
        }
    }

    let appear = ease_out_cubic((t / 0.18).min(1.0));
    let crush = ease_in_cubic(((t - 0.18) / 0.58).clamp(0.0, 1.0));
    let squash = (t * 38.0).sin() * crush * (1.0 - crush);
    let file_scale_x = (0.78 + 0.22 * appear) * (1.0 - 0.88 * crush) * (1.0 + 0.18 * squash);
    let file_scale_y = (0.78 + 0.22 * appear) * (1.0 - 0.88 * crush) * (1.0 - 0.12 * squash);
    let file_alpha = if t > 0.76 {
        (1.0 - smoothstep(0.76, 0.92, t)).clamp(0.0, 1.0)
    } else {
        appear
    };
    if file_alpha > 0.01 && file_scale_x > 0.02 {
        let icon_size = (height * 0.15).clamp(80.0, 140.0);
        let total_w = (icon_size + 52.0).max(200.0);
        let total_h = icon_size + 8.0 + 28.0;
        let left = cx - total_w / 2.0;
        let top = cy - icon_size / 2.0;
        let origin_y = (icon_size / 2.0) / total_h;
        let art = if let Some(pixels) = &game.file_icon {
            el().size(icon_size, icon_size)
                .radius(theme::RADIUS_MD)
                .pixels_fit(pixels, SurfaceFit::Fit)
        } else if game.target_is_dir {
            el().size(icon_size, icon_size).center().child(glyph(
                &icons::FOLDER_SOLID,
                icon_size,
                p.accent.ink(),
            ))
        } else {
            el().size(icon_size, icon_size)
                .center()
                .radius(theme::RADIUS_LG)
                .fill(paper.ink())
                .border(2.0, p.border.ink())
                .child(glyph(&icons::DOCUMENT, icon_size * 0.62, paper_ink.ink()))
        };
        let rotation = crush * std::f32::consts::TAU * 1.55 + squash * 0.25;
        let card = el()
            .key("throw/sheet")
            .pin(Some(left), Some(top), None, None)
            .size(total_w, total_h)
            .rotate(rotation)
            .origin(0.5, origin_y)
            .scale_xy(file_scale_x, file_scale_y)
            .opacity(file_alpha)
            .child(
                el().key("throw/file-art")
                    .pin(Some((total_w - icon_size) / 2.0), Some(0.0), None, None)
                    .size(icon_size, icon_size)
                    .center()
                    .child(art),
            )
            .child(
                row()
                    .key("throw/file-name-pill")
                    .pin(Some(0.0), Some(icon_size + 8.0), None, None)
                    .w(total_w)
                    .h(28.0)
                    .center()
                    .px(10.0)
                    .radius(theme::RADIUS_PILL)
                    .fill(p.surface_overlay.ink().alpha(0.94))
                    .border(1.0, p.border.ink())
                    .child(
                        txt(
                            game.sheet_label.clone(),
                            theme::TYPE_SMALL_MEDIUM,
                            p.text_primary.ink(),
                        )
                        .key("throw/sheet-name")
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                    ),
            );
        scene = scene.child(card);
    }

    if t > 0.42 {
        let ball_t = ((t - 0.42) / 0.58).clamp(0.0, 1.0);
        let scale = ease_out_back(ball_t);
        scene = scene.child(ball_shape(
            BALL_START,
            (width, height),
            ball_d,
            t * INTRO_BALL_SPIN,
            scale,
        ));
    }
    scene
}

fn hud(game: &ThrowGame, width: f32, p: &theme::Palette) -> El {
    let card_w = 460.0_f32.min((width - 32.0).max(260.0));
    let left = ((width - card_w) / 2.0).max(0.0);
    let show_cancel = matches!(
        game.engine.phase,
        ThrowPhase::Intro | ThrowPhase::Ready | ThrowPhase::Aiming | ThrowPhase::Flying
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
    if game.engine.phase == ThrowPhase::Ready
        && game.engine.misses > 0
        && game.engine.outcome.is_none()
    {
        card = card.child(
            txt(t("throw.retry"), theme::TYPE_SMALL_MEDIUM, p.warning.ink())
                .key("throw/retry")
                .w_full()
                .wrap(),
        );
    }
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

fn result_card(width: f32, height: f32, p: &theme::Palette) -> El {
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
        .fill(p.success_muted.ink().alpha(0.96))
        .border(1.0, p.success.ink())
        .child(txt("✓", theme::TYPE_BODY_MEDIUM, p.success.ink()))
        .child(
            txt(
                t("throw.result.scored"),
                theme::TYPE_BODY_MEDIUM,
                p.success.ink(),
            )
            .grow(1.0)
            .shrink()
            .truncate(),
        )
}

fn bin_view(game: &ThrowGame, width: f32, height: f32) -> El {
    let layout = bin_layout(game.engine.bin_x, width, height);
    let scale = layout.bin_w / 140.0;
    let side = 200.0 * scale;
    let left = layout.cx - 100.0 * scale;
    let top = layout.mouth_y - 30.0 * scale;
    let wobble = if game.engine.phase == ThrowPhase::Scored {
        (game.result_age * 28.0).sin() * (-game.result_age * 4.5).exp() * 0.14
    } else {
        0.0
    };
    rune::icon(&MESH_BIN, side)
        .key("throw/bin")
        .pin(Some(left), Some(top), None, None)
        .rotate(wobble)
        .origin(0.5, 0.84)
}

fn ball_shape(center: [f32; 2], viewport: (f32, f32), ball_d: f32, spin: f32, scale: f32) -> El {
    let (width, height) = viewport;
    let left = center[0] * width - ball_d / 2.0;
    let top = center[1] * height - ball_d / 2.0;
    rune::icon(&CRUMPLED_BALL, ball_d)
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
        engine.advance_intro(0.6);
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
        let layout = bin_layout(BIN_X, width, 800.0);
        assert!(layout.cx > width * 0.7);
        assert!(layout.mouth_y == BIN_MOUTH_Y * 800.0);
        assert!(layout.opening_w < layout.bin_w);
    }

    #[test]
    fn aimed_throw_scores_in_the_right_side_bin() {
        let mut engine = ThrowEngine::with_bin(BIN_X);
        assert!(swipe(&mut engine, 0.0569, -0.42));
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

        assert!(swipe(&mut engine, 0.0485, -0.48));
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
        let radius = ball_diameter(height) * 0.5;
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
        let layout = bin_layout(0.5, width, height);
        let radius = ball_diameter(height) * 0.5;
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
        let layout = bin_layout(0.5, width, height);
        let radius = ball_diameter(height) * 0.5;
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
        assert!(hit);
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
    fn overlay_view_renders_the_stage_hud_bin_and_ball() {
        let game = ThrowGame::preview(Appearance::Dark, BIN_X);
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
            "throw/ball",
        ] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        let bin = rt.find("throw/bin").expect("bin mounted");
        assert!(bin.0 > 1200.0 * 0.7, "bin is on the right: {bin:?}");
    }

    #[test]
    fn intro_view_animates_the_file_sheet_into_the_ball() {
        let mut game = ThrowGame::preview(Appearance::Light, BIN_X);
        game.engine.start_intro();
        game.engine.intro_t = 0.25;
        let mut rt = Runtime::new(game, view, (2400.0 / 2.0, 450.0), Env::new(false, 1.0));
        let _ = rt.frame(0.0);
        // Viewport is 1200x450; the sheet and target name are visible during the intro.
        assert!(rt.find("throw/sheet").is_some());
        assert!(rt.find("throw/sheet-name").is_some());
        assert!(rt.find("throw/intro").is_some());
    }

    #[test]
    fn retry_hint_appears_after_a_miss_and_disappears_while_aiming() {
        let mut game = ThrowGame::preview(Appearance::Dark, BIN_X);
        game.engine.misses = 1;
        let mut rt = Runtime::new(game, view, (1200.0, 800.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        assert!(rt.find("throw/retry").is_some());
        rt.pointer_move(600.0, 640.0);
        rt.pointer_down(600.0, 640.0);
        let _ = rt.frame(0.016);
        rt.pointer_move(640.0, 560.0);
        let _ = rt.frame(0.032);
        assert_eq!(rt.state.engine.phase, ThrowPhase::Aiming);
        assert!(rt.find("throw/retry").is_none());
    }

    #[test]
    fn overlay_view_renders_aim_preview_and_result_card() {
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
        assert!(rt.find("throw/result").is_some());
        assert!(rt.find("throw/ball").is_none());
        assert!(rt.find("throw/cancel").is_none());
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
        let (x, y) = element_center(&rt, "throw/cancel");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        let _ = rt.frame(0.016);
        rt.pointer_up(x, y);
        let _ = rt.frame(0.032);
        assert_eq!(rt.state.last_outcome, Some(ThrowOutcome::Cancelled));
        assert_eq!(rt.state.engine.phase, ThrowPhase::Done);
    }
}
