//! Broad file families and software-rendered icon crumpling for the throw overlay.
//!
//! The file icon buckles along straight creases and wraps around a sphere in sync
//! with the three bursts of `crumple.wav`, tinted and pitched by file family.

use std::path::Path;

use rune::Pixels;

/// What a selection looks like to a person, not its exact format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaperKind {
    Folder,
    Text,
    Document,
    Pdf,
    Sheet,
    Slides,
    Image,
    Video,
    Audio,
    Archive,
    Code,
    App,
    /// Unknown formats and mixed selections.
    Other,
}

impl PaperKind {
    pub const COUNT: usize = 13;

    #[cfg(test)]
    pub const ALL: [Self; Self::COUNT] = [
        Self::Folder,
        Self::Text,
        Self::Document,
        Self::Pdf,
        Self::Sheet,
        Self::Slides,
        Self::Image,
        Self::Video,
        Self::Audio,
        Self::Archive,
        Self::Code,
        Self::App,
        Self::Other,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    /// Classify by extension only; the file is never opened.
    pub fn from_path(path: &Path) -> Self {
        let Some(extension) = path.extension().and_then(|e| e.to_str()) else {
            return Self::Other;
        };
        match extension.to_ascii_lowercase().as_str() {
            "txt" | "md" | "markdown" | "log" | "rtf" | "nfo" => Self::Text,
            "doc" | "docx" | "odt" | "pages" | "epub" => Self::Document,
            "pdf" => Self::Pdf,
            "xls" | "xlsx" | "xlsm" | "ods" | "csv" | "tsv" | "numbers" => Self::Sheet,
            "ppt" | "pptx" | "odp" | "key" => Self::Slides,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "heic" | "avif" | "tif"
            | "tiff" | "ico" | "psd" | "raw" => Self::Image,
            "mp4" | "mov" | "mkv" | "avi" | "webm" | "wmv" | "m4v" => Self::Video,
            "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "wma" => Self::Audio,
            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" => Self::Archive,
            "rs" | "js" | "jsx" | "ts" | "tsx" | "py" | "c" | "h" | "cpp" | "cs" | "java"
            | "go" | "rb" | "php" | "swift" | "kt" | "html" | "css" | "json" | "toml" | "yaml"
            | "yml" | "xml" | "sql" | "sh" | "ps1" | "bat" => Self::Code,
            "exe" | "msi" | "msix" | "app" | "dmg" | "pkg" | "deb" | "rpm" | "appimage" | "apk"
            | "lnk" | "iso" => Self::App,
            _ => Self::Other,
        }
    }

    /// The shared kind of a selection, or `Other` when it mixes several.
    pub fn of_selection(mut kinds: impl Iterator<Item = Self>) -> Self {
        let Some(first) = kinds.next() else {
            return Self::Other;
        };
        if kinds.all(|kind| kind == first) {
            first
        } else {
            Self::Other
        }
    }
}

/// The three squeezes sit on the three bursts of `crumple.wav`: (start, end, share).
const SQUEEZES: [(f32, f32, f32); 3] = [(0.15, 0.34, 0.36), (0.38, 0.55, 0.36), (0.64, 0.84, 0.28)];

/// Side of the rendered sheet relative to the icon: creases may stick out a little.
pub const CANVAS: f32 = 1.24;
const OUT: usize = 256;
/// Samples per output pixel and axis.
const SS: usize = 2;
const RASTER: usize = OUT * SS;
/// Cells per side of the sheet.
const GRID: usize = 22;
/// Direction towards the light: up, left and in front (y points down).
const LIGHT: [f32; 3] = [-0.42, -0.56, 0.714];
/// Straight fold lines: direction, frequency, phase and depth.
const CREASES: [(f32, f32, f32, f32); 5] = [
    (0.35, 1.15, 0.10, 0.150),
    (1.95, 1.45, 0.43, 0.120),
    (1.20, 2.10, 0.71, 0.080),
    (2.75, 2.60, 0.27, 0.060),
    (0.80, 3.70, 0.58, 0.035),
];

/// Paper colour for each kind, or `None` for the plain white ball.
pub fn paper_tint(kind: PaperKind) -> Option<[f32; 3]> {
    Some(match kind {
        PaperKind::Folder => [1.00, 0.84, 0.45],
        PaperKind::Text => [1.00, 0.96, 0.84],
        PaperKind::Document => [0.58, 0.77, 1.00],
        PaperKind::Pdf => [1.00, 0.56, 0.51],
        PaperKind::Sheet => [0.56, 0.89, 0.66],
        PaperKind::Slides => [1.00, 0.70, 0.46],
        PaperKind::Image => [1.00, 0.66, 0.83],
        PaperKind::Video => [0.76, 0.66, 1.00],
        PaperKind::Audio => [0.49, 0.89, 0.89],
        // Kraft paper, like a cardboard box.
        PaperKind::Archive => [0.85, 0.67, 0.46],
        PaperKind::Code => [0.60, 0.66, 0.94],
        PaperKind::App => [0.69, 0.75, 0.83],
        PaperKind::Other => return None,
    })
}

/// Playback rate of the crumple sound: thin paper crackles higher, a box lower.
pub fn crumple_pitch(kind: PaperKind) -> f32 {
    match kind {
        PaperKind::Folder => 0.88,
        PaperKind::Archive => 0.82,
        PaperKind::App => 0.85,
        PaperKind::Video => 0.92,
        PaperKind::Document | PaperKind::Pdf | PaperKind::Slides => 0.96,
        PaperKind::Text | PaperKind::Code => 1.08,
        PaperKind::Image => 1.15,
        PaperKind::Audio => 1.12,
        PaperKind::Sheet | PaperKind::Other => 1.0,
    }
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// How crumpled the sheet is `t` seconds into the intro, from 0 to 1.
pub fn progress(t: f32) -> f32 {
    SQUEEZES
        .iter()
        .map(|&(start, end, share)| share * smoothstep(start, end, t))
        .sum()
}

/// Icon used when no raster icon is available: a page or a folder in the paper colour.
fn fallback_icon(is_dir: bool, tint: [f32; 3]) -> Option<(u32, u32, Vec<u8>)> {
    let hex = |shade: f32| {
        let [r, g, b] = tint.map(|c| (c * shade * 255.0).round() as u8);
        format!("#{r:02x}{g:02x}{b:02x}")
    };
    let (face, dark, line) = (hex(1.0), hex(0.78), hex(0.58));
    let body = if is_dir {
        format!(
            r##"<path fill="{dark}" d="M.8 4q0-1.6 1.6-1.6h3q.7 0 1.2.5l.8.8q.4.4 1 .4h5.2q1.6 0 1.6 1.6v6H.8Z"/><rect x="2" y="4.9" width="12" height="6" rx=".6" fill="#f8f8fc"/><path fill="{face}" d="M.6 7.5q0-1.3 1.3-1.3h12.2q1.3 0 1.3 1.3v5q0 1.5-1.5 1.5H2.1q-1.5 0-1.5-1.5Z"/>"##
        )
    } else {
        format!(
            r##"<path fill="{face}" d="M2.6 1.8q0-1 1-1h5.8l4 4v9.4q0 1-1 1H3.6q-1 0-1-1Z"/><path fill="{dark}" d="M9.4.8v3q0 1 1 1h3Z"/><path d="M4.8 7.4h6.4M4.8 9.6h6.4M4.8 11.8h4" stroke="{line}" stroke-width=".7" stroke-linecap="round"/>"##
        )
    };
    let svg =
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">{body}</svg>"#);
    rune::image::svg_rgba(svg.as_bytes(), 256).ok()
}

/// Premultiplied square texture holding the icon, centred.
struct Texture {
    side: usize,
    pixels: Vec<[f32; 4]>,
}

impl Texture {
    fn new(width: u32, height: u32, rgba: &[u8]) -> Self {
        let (w, h) = (width as usize, height as usize);
        let side = w.max(h);
        let (left, top) = ((side - w) / 2, (side - h) / 2);
        let mut pixels = vec![[0.0; 4]; side * side];
        for (index, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
            let a = f32::from(px[3]) / 255.0;
            pixels[(top + index / w) * side + left + index % w] = [
                f32::from(px[0]) / 255.0 * a,
                f32::from(px[1]) / 255.0 * a,
                f32::from(px[2]) / 255.0 * a,
                a,
            ];
        }
        Self { side, pixels }
    }

    /// Opaque bounds in sheet coordinates (-1 to 1): centre and half size.
    fn bounds(&self) -> ([f32; 2], [f32; 2]) {
        let (mut lo, mut hi) = ([self.side; 2], [0; 2]);
        for (index, px) in self.pixels.iter().enumerate() {
            if px[3] > 0.3 {
                for (axis, at) in [index % self.side, index / self.side]
                    .into_iter()
                    .enumerate()
                {
                    lo[axis] = lo[axis].min(at);
                    hi[axis] = hi[axis].max(at + 1);
                }
            }
        }
        if lo[0] >= hi[0] || lo[1] >= hi[1] {
            return ([0.0; 2], [1.0; 2]);
        }
        let unit = 2.0 / self.side as f32;
        let (lo, hi) = (
            lo.map(|v| v as f32 * unit - 1.0),
            hi.map(|v| v as f32 * unit - 1.0),
        );
        (
            [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0],
            [(hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0],
        )
    }

    /// Bilinear sample; `u` and `v` go from 0 to 1.
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let max = self.side - 1;
        let x = (u * self.side as f32 - 0.5).clamp(0.0, max as f32);
        let y = (v * self.side as f32 - 0.5).clamp(0.0, max as f32);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(max), (y0 + 1).min(max));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |x: usize, y: usize| self.pixels[y * self.side + x];
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        std::array::from_fn(|i| mix(mix(a[i], b[i], fx), mix(c[i], d[i], fx), fy))
    }
}

#[derive(Clone, Copy)]
struct Vertex {
    /// Position on the flat sheet, from -1 to 1.
    flat: [f32; 2],
    /// Place on the finished ball, for a ball of radius 1.
    ball: [f32; 3],
    /// Depth of the fold at this point, before scaling.
    crease: f32,
    /// Outer paper folds first.
    lead: f32,
}

/// The file icon as a sheet of paper that can be drawn at any point of the crumple.
pub struct Sheet {
    texture: Texture,
    tint: [f32; 3],
    vertices: Vec<Vertex>,
    /// Reusable per-frame scratch buffers (avoids ~5 MiB of allocations every frame).
    points: Vec<[f32; 3]>,
    color: Vec<[f32; 4]>,
    depth: Vec<f32>,
    image: Pixels,
    /// What `image` shows now, so the pauses between squeezes cost nothing.
    drawn: Option<(f32, f32)>,
}

impl Sheet {
    pub fn new(icon: Option<(u32, u32, Vec<u8>)>, is_dir: bool, kind: PaperKind) -> Self {
        let tint = paper_tint(kind).unwrap_or([0.95, 0.95, 0.96]);
        let (w, h, rgba) = icon
            .filter(|(w, h, rgba)| *w > 0 && *h > 0 && rgba.len() == *w as usize * *h as usize * 4)
            .or_else(|| fallback_icon(is_dir, tint))
            .unwrap_or((1, 1, vec![245, 245, 248, 255]));
        let texture = Texture::new(w, h, &rgba);
        let vertices = mesh(&texture);
        let vertex_count = vertices.len();
        let mut sheet = Self {
            texture,
            tint,
            vertices,
            points: Vec::with_capacity(vertex_count),
            color: vec![[0.0_f32; 4]; RASTER * RASTER],
            depth: vec![f32::NEG_INFINITY; RASTER * RASTER],
            image: Pixels::new(),
            drawn: None,
        };
        sheet.draw(0.0, super::CRUMPLE_BALL_RATIO);
        sheet
    }

    pub fn image(&self) -> &Pixels {
        &self.image
    }

    /// Redraw the sheet; `ball` is the diameter of the final ball relative to the icon.
    pub fn draw(&mut self, crumple: f32, ball: f32) {
        if self.drawn == Some((crumple, ball)) {
            return;
        }
        self.drawn = Some((crumple, ball));
        let rgba = self.render(crumple, ball);
        self.image.set(OUT as u32, OUT as u32, rgba);
    }

    fn render(&mut self, crumple: f32, ball: f32) -> Vec<u8> {
        let crumple = crumple.clamp(0.0, 1.0);
        self.points.clear();
        self.points.extend(self.vertices.iter().map(|v| {
            let local = smoothstep(0.0, 1.0, (crumple * 1.35 - 0.35 * (1.0 - v.lead)).min(1.0));
            // Folds appear at once, then get absorbed into the ball.
            let buckle = smoothstep(0.0, 0.3, crumple) * (1.0 - 0.75 * local);
            let fold = v.crease * buckle;
            [
                mix(v.flat[0], v.ball[0] * ball, local) + fold * 0.45,
                mix(v.flat[1], v.ball[1] * ball, local) - fold * 0.35,
                mix(0.0, v.ball[2] * ball, local) + fold,
            ]
        }));

        self.color.fill([0.0_f32; 4]);
        self.depth.fill(f32::NEG_INFINITY);
        let stride = GRID + 1;
        for cell in 0..GRID * GRID {
            let (x, y) = (cell % GRID, cell / GRID);
            let a = y * stride + x;
            let (b, c, d) = (a + 1, a + stride, a + stride + 1);
            // Alternate the diagonal so the facets do not line up.
            let faces = if (x + y) % 2 == 0 {
                [[a, b, d], [a, d, c]]
            } else {
                [[a, b, c], [b, d, c]]
            };
            for face in faces {
                fill_face(
                    &self.texture,
                    &self.vertices,
                    self.tint,
                    face,
                    &self.points,
                    crumple,
                    &mut self.color,
                    &mut self.depth,
                );
            }
        }
        downsample(&self.color)
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_face(
    texture: &Texture,
    vertices: &[Vertex],
    tint: [f32; 3],
    face: [usize; 3],
    points: &[[f32; 3]],
    crumple: f32,
    color: &mut [[f32; 4]],
    depth: &mut [f32],
) {
    let p = face.map(|i| points[i]);
    let normal = {
        let e = |k: usize| std::array::from_fn::<f32, 3, _>(|i| p[k][i] - p[0][i]);
        let (u, v) = (e(1), e(2));
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if len < 1e-9 {
            return;
        }
        n.map(|c| c / len)
    };
    // Both sides of the paper are visible; the back is always blank.
    let back = normal[2] < 0.0;
    let facing = if back { -1.0 } else { 1.0 };
    let lit = facing * (normal[0] * LIGHT[0] + normal[1] * LIGHT[1] + normal[2] * LIGHT[2]);
    // Exactly 1 on the flat sheet, so the animation starts from the real icon.
    let shade = 1.0 + 0.72 * (lit - LIGHT[2]);
    let glow = (shade - 1.0).max(0.0) * 1.4;
    let shade = shade.clamp(0.42, 1.0);
    let blank = if back {
        1.0
    } else {
        smoothstep(0.25, 0.92, crumple)
    };

    let to_px = |v: f32| (v / CANVAS + 1.0) * 0.5 * RASTER as f32;
    let s = p.map(|v| [to_px(v[0]), to_px(v[1])]);
    let area =
        (s[1][0] - s[0][0]) * (s[2][1] - s[0][1]) - (s[2][0] - s[0][0]) * (s[1][1] - s[0][1]);
    if area.abs() < 1e-6 {
        return;
    }
    let inv_area = 1.0 / area;
    let range = |axis: usize| {
        let lo = s[0][axis].min(s[1][axis]).min(s[2][axis]);
        let hi = s[0][axis].max(s[1][axis]).max(s[2][axis]);
        (lo.floor().max(0.0) as usize)..(hi.ceil().clamp(0.0, RASTER as f32) as usize)
    };
    let uv = face.map(|i| vertices[i].flat.map(|v| (v + 1.0) * 0.5));
    for y in range(1) {
        for x in range(0) {
            let q = [x as f32 + 0.5, y as f32 + 0.5];
            let edge = |i: usize, j: usize| {
                ((s[j][0] - s[i][0]) * (q[1] - s[i][1]) - (q[0] - s[i][0]) * (s[j][1] - s[i][1]))
                    * inv_area
            };
            let w = [edge(1, 2), edge(2, 0), edge(0, 1)];
            if w.iter().any(|w| *w < 0.0) {
                continue;
            }
            let blend = |v: [f32; 3]| v[0] * w[0] + v[1] * w[1] + v[2] * w[2];
            let z = blend(p.map(|v| v[2]));
            let slot = y * RASTER + x;
            if z <= depth[slot] {
                continue;
            }
            let texel = texture.sample(blend(uv.map(|c| c[0])), blend(uv.map(|c| c[1])));
            let alpha = texel[3];
            if alpha < 0.02 {
                continue;
            }
            // Soft icon edges and shadows only make sense while it is flat.
            let solid = mix(alpha, smoothstep(0.25, 0.5, alpha), blank);
            if solid < 0.02 {
                continue;
            }
            let mut out = [0.0; 4];
            for i in 0..3 {
                let base = mix(texel[i] / alpha, tint[i], blank) * shade;
                out[i] = (base + (1.0 - base) * glow).min(1.0) * solid;
            }
            out[3] = solid;
            color[slot] = out;
            depth[slot] = z;
        }
    }
}

fn mesh(texture: &Texture) -> Vec<Vertex> {
    // A fixed seed: every crumple is the same well-behaved one.
    let mut rng = fastrand::Rng::with_seed(11);
    let (centre, half) = texture.bounds();
    let mut vertices = Vec::with_capacity((GRID + 1) * (GRID + 1));
    for y in 0..=GRID {
        for x in 0..=GRID {
            let step = 2.0 / GRID as f32;
            let mut jitter = |at: usize| {
                let noise = rng.f32() - 0.5;
                if at == 0 || at == GRID {
                    0.0
                } else {
                    noise * 0.6 * step
                }
            };
            let flat = [
                x as f32 * step - 1.0 + jitter(x),
                y as f32 * step - 1.0 + jitter(y),
            ];
            // Wrap the visible shape, not its transparent margins.
            let q = [
                (flat[0] - centre[0]) / half[0],
                (flat[1] - centre[1]) / half[1],
            ];
            let r = q[0].hypot(q[1]);
            let theta = (r * 2.0).min(3.0);
            let radius = 0.80 + 0.20 * rng.f32();
            let side = if r > 1e-4 { theta.sin() / r } else { 0.0 };
            let crease = CREASES
                .iter()
                .map(|&(angle, frequency, phase, depth)| {
                    let along = flat[0] * angle.cos() + flat[1] * angle.sin();
                    let wave = (along * frequency + phase).rem_euclid(1.0);
                    depth * (4.0 * (wave - 0.5).abs() - 1.0)
                })
                .sum();
            vertices.push(Vertex {
                flat,
                ball: [
                    q[0] * side * radius,
                    q[1] * side * radius,
                    theta.cos() * radius,
                ],
                crease,
                lead: (r / 1.41).min(1.0),
            });
        }
    }
    vertices
}

/// Average the samples and return straight-alpha RGBA8.
fn downsample(samples: &[[f32; 4]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(OUT * OUT * 4);
    for y in 0..OUT {
        for x in 0..OUT {
            let mut sum = [0.0; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = samples[(y * SS + sy) * RASTER + x * SS + sx];
                    for i in 0..4 {
                        sum[i] += px[i];
                    }
                }
            }
            let alpha = sum[3].max(1e-6);
            for channel in &sum[..3] {
                out.push((channel / alpha * 255.0).round() as u8);
            }
            out.push((sum[3] / (SS * SS) as f32 * 255.0).round() as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(rgba: &[u8]) -> usize {
        rgba.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 127)
            .count()
    }

    #[test]
    fn extensions_are_case_insensitive_and_unknown_ones_are_neutral() {
        for (name, kind) in [
            ("nota.TXT", PaperKind::Text),
            ("fotos.Zip", PaperKind::Archive),
            ("copia.tar.gz", PaperKind::Archive),
            ("informe.pdf", PaperKind::Pdf),
            ("sin_extension", PaperKind::Other),
            (".gitignore", PaperKind::Other),
            ("raro.xyz", PaperKind::Other),
        ] {
            assert_eq!(PaperKind::from_path(Path::new(name)), kind, "{name}");
        }
    }

    #[test]
    fn mixed_selections_are_neutral() {
        let of = |kinds: &[PaperKind]| PaperKind::of_selection(kinds.iter().copied());
        assert_eq!(of(&[PaperKind::Pdf, PaperKind::Pdf]), PaperKind::Pdf);
        assert_eq!(of(&[PaperKind::Pdf, PaperKind::Text]), PaperKind::Other);
        assert_eq!(of(&[]), PaperKind::Other);
    }

    #[test]
    fn crumple_only_moves_forward_and_finishes_before_the_ball_is_ready() {
        let mut last = 0.0;
        for step in 0..=132 {
            let now = progress(step as f32 / 100.0);
            assert!(now >= last);
            last = now;
        }
        assert_eq!(progress(0.1), 0.0);
        assert!((progress(super::super::INTRO_DURATION) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn sheet_starts_as_the_untouched_icon_and_ends_as_a_tinted_ball() {
        let red = [200, 30, 40, 255].repeat(64 * 64);
        let mut sheet = Sheet::new(Some((64, 64, red)), false, PaperKind::Archive);
        let flat = sheet.render(0.0, 0.6);
        let centre = (OUT / 2 * OUT + OUT / 2) * 4;
        assert_eq!(flat[centre..centre + 4], [200, 30, 40, 255]);
        let side = OUT as f32 / CANVAS;
        assert!((area(&flat) as f32 / (side * side) - 1.0).abs() < 0.02);

        let ball = sheet.render(1.0, 0.6);
        let disc = std::f32::consts::PI * (side * 0.3).powi(2);
        let ratio = area(&ball) as f32 / disc;
        assert!((0.65..1.1).contains(&ratio), "ball coverage {ratio}");
        let px = &ball[centre..centre + 4];
        assert!(px[0] > px[1] && px[1] > px[2], "kraft paper: {px:?}");
    }

    #[test]
    fn missing_icons_still_have_something_to_crumple() {
        for is_dir in [false, true] {
            let mut sheet = Sheet::new(None, is_dir, PaperKind::Other);
            assert!(area(&sheet.render(0.0, 0.6)) > OUT * OUT / 4);
        }
    }

    #[test]
    fn every_kind_has_its_own_paper_and_a_subtle_pitch() {
        for (index, kind) in PaperKind::ALL.into_iter().enumerate() {
            assert!((0.8..=1.2).contains(&crumple_pitch(kind)));
            for other in &PaperKind::ALL[index + 1..] {
                assert_ne!(paper_tint(kind), paper_tint(*other));
            }
        }
    }
}
