//! Geometry of the Photos wall: lanes of equal width where every picture keeps its proportions.
//!
//! Each picture goes to the shortest lane, the leftmost one on a tie. That makes the tops of the
//! tiles non-decreasing in listing order, which every query below relies on: what shows between
//! two heights is found by bisecting the tiles themselves, without a per-lane index.

use std::ops::RangeInclusive;

use super::super::grid::MarqueeRect;

/// Width over height a tile may have. Pictures beyond it are letterboxed in their tile.
pub const SHAPES: RangeInclusive<f32> = 0.4..=3.2;
/// Shape of a picture whose size is not known yet.
const UNKNOWN_SHAPE: f32 = 1.5;
/// Space around the wall.
const MARGIN: f32 = 12.0;

/// Where a picture goes, from the top left corner of the wall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    lane: usize,
}

impl Tile {
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// How much of the vertical extent of both tiles coincides (negative when apart).
    fn shared_height(&self, other: &Self) -> f32 {
        self.bottom().min(other.bottom()) - self.y.max(other.y)
    }
}

/// An arrow key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Left,
    Right,
    Up,
    Down,
}

/// Every picture of a listing placed on the wall; tile `i` is entry `i`.
#[derive(Clone, Debug, Default)]
pub struct Wall {
    pub tiles: Vec<Tile>,
    pub lanes: usize,
    pub height: f32,
    /// Height of the tallest tile: how far above a point a tile reaching it can start.
    tallest: f32,
    gap: f32,
}

/// How many lanes as close to `lane_width` as fills it a wall `width` wide has.
pub fn lanes(width: f32, lane_width: f32, gap: f32) -> usize {
    let inner = (width - 2.0 * MARGIN).max(1.0);
    ((inner + gap) / (lane_width + gap)).round().max(1.0) as usize
}

impl Wall {
    /// Places pictures of the given `shapes` (width over height) on a wall `width` wide, in
    /// lanes as close to `lane_width` as fills it.
    pub fn build(
        shapes: impl IntoIterator<Item = Option<f32>>,
        width: f32,
        lane_width: f32,
        gap: f32,
    ) -> Self {
        let inner = (width - 2.0 * MARGIN).max(1.0);
        let lanes = lanes(width, lane_width, gap);
        let w = ((inner + gap) / lanes as f32 - gap).max(1.0);
        let mut ends = vec![MARGIN; lanes];
        let mut wall = Self {
            lanes,
            gap,
            ..Self::default()
        };
        for shape in shapes {
            let shape = shape
                .filter(|s| s.is_normal() && s.is_sign_positive())
                .unwrap_or(UNKNOWN_SHAPE)
                .clamp(*SHAPES.start(), *SHAPES.end());
            // `min_by` keeps the first of equal lanes, the leftmost.
            let (lane, y) = ends
                .iter()
                .copied()
                .enumerate()
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap_or((0, MARGIN));
            let tile = Tile {
                x: MARGIN + lane as f32 * (w + gap),
                y,
                w,
                h: w / shape,
                lane,
            };
            ends[lane] = tile.bottom() + gap;
            wall.tallest = wall.tallest.max(tile.h);
            wall.tiles.push(tile);
        }
        wall.height = ends.into_iter().fold(0.0, f32::max) - gap + MARGIN;
        wall
    }

    /// Tiles that overlap the heights `top..bottom`, in listing order.
    pub fn between(&self, top: f32, bottom: f32) -> impl Iterator<Item = (usize, &Tile)> {
        let from = self.tiles.partition_point(|t| t.y + self.tallest <= top);
        self.tiles[from..]
            .iter()
            .enumerate()
            .map(move |(i, t)| (from + i, t))
            .take_while(move |(_, t)| t.y < bottom)
            .filter(move |(_, t)| t.bottom() > top)
    }

    /// The first picture that shows when the wall is scrolled to `top`.
    pub fn first_from(&self, top: f32) -> usize {
        self.between(top, f32::INFINITY)
            .next()
            .map_or(0, |(i, _)| i)
    }

    /// Pictures under a rubber band.
    pub fn under(&self, band: MarqueeRect) -> impl Iterator<Item = usize> {
        self.between(band.y, band.y + band.h)
            .filter(move |(_, t)| band.intersects(t.x, t.y, t.w, t.h))
            .map(|(i, _)| i)
    }

    /// Whether a point falls on a picture rather than on the wall.
    pub fn covers(&self, x: f32, y: f32) -> bool {
        self.between(y, y + 1.0)
            .any(|(_, t)| (t.x..t.x + t.w).contains(&x) && (t.y..t.bottom()).contains(&y))
    }

    /// The picture an arrow key leads to: the next one in the same lane, or the one in the
    /// lane beside it that shares the most height with this one.
    pub fn step(&self, from: usize, step: Step) -> Option<usize> {
        let tile = self.tiles.get(from)?;
        let in_lane = |lane: usize| move |(_, t): &(usize, &Tile)| t.lane == lane;
        let beside = |lane: usize| {
            self.between(tile.y - self.gap, tile.bottom() + self.gap)
                .filter(in_lane(lane))
                .max_by(|a, b| tile.shared_height(a.1).total_cmp(&tile.shared_height(b.1)))
        };
        let found = match step {
            Step::Up => self.tiles[..from]
                .iter()
                .enumerate()
                .rev()
                .find(in_lane(tile.lane)),
            Step::Down => self
                .tiles
                .iter()
                .enumerate()
                .skip(from + 1)
                .find(in_lane(tile.lane)),
            Step::Left => beside(tile.lane.checked_sub(1)?),
            Step::Right => beside(tile.lane + 1),
        };
        found.map(|(i, _)| i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(shapes: &[f32], width: f32) -> Wall {
        Wall::build(shapes.iter().copied().map(Some), width, 200.0, 8.0)
    }

    /// A few hundred uneven shapes.
    fn uneven() -> Wall {
        let shapes: Vec<f32> = (0..300).map(|i| 0.5 + (i * 7 % 11) as f32 * 0.2).collect();
        wall(&shapes, 900.0)
    }

    #[test]
    fn tiles_keep_the_shape_of_their_picture() {
        let wall = wall(&[1.5, 0.75, 1.0, 9.0, 0.1], 660.0);
        let shapes: Vec<f32> = wall.tiles.iter().map(|t| t.w / t.h).collect();
        for (shape, expected) in shapes.iter().zip([1.5, 0.75, 1.0, 3.2, 0.4]) {
            assert!((shape - expected).abs() < 0.01, "{shape} is not {expected}");
        }
    }

    #[test]
    fn lanes_fill_the_width_and_tiles_never_overlap() {
        let wall = uneven();
        let right = wall.tiles.iter().map(|t| t.x + t.w).fold(0.0, f32::max);
        assert!((right - (900.0 - MARGIN)).abs() < 0.1);
        for (i, a) in wall.tiles.iter().enumerate() {
            assert!(a.bottom() <= wall.height);
            for b in &wall.tiles[i + 1..] {
                assert!(a.lane != b.lane || b.y >= a.bottom());
            }
        }
    }

    #[test]
    fn between_finds_the_same_tiles_as_a_full_scan() {
        let wall = uneven();
        assert!(wall.tiles.is_sorted_by(|a, b| a.y <= b.y));
        for top in [0.0, 333.0, 2_000.0, wall.height] {
            let bottom = top + 500.0;
            let found: Vec<usize> = wall.between(top, bottom).map(|(i, _)| i).collect();
            let scan: Vec<usize> = (0..wall.tiles.len())
                .filter(|&i| wall.tiles[i].y < bottom && wall.tiles[i].bottom() > top)
                .collect();
            assert_eq!(found, scan);
        }
    }

    #[test]
    fn covers_tells_pictures_from_the_wall() {
        let wall = wall(&[1.0; 6], 660.0);
        let t = wall.tiles[4];
        assert!(wall.covers(t.x + 5.0, t.y + 5.0));
        assert!(!wall.covers(t.x - wall.gap / 2.0, t.y + 5.0));
        assert!(!wall.covers(t.x + 5.0, t.bottom() + 1.0));
    }

    #[test]
    fn arrows_lead_to_the_neighbours() {
        let wall = wall(&[1.0; 6], 660.0);
        assert_eq!(wall.lanes, 3);
        assert_eq!(wall.step(0, Step::Right), Some(1));
        assert_eq!(wall.step(1, Step::Left), Some(0));
        assert_eq!(wall.step(0, Step::Down), Some(3));
        assert_eq!(wall.step(3, Step::Up), Some(0));
        assert_eq!(wall.step(0, Step::Left), None);
        assert_eq!(wall.step(2, Step::Right), None);
        assert_eq!(wall.step(5, Step::Down), None);
    }

    #[test]
    fn an_empty_wall_answers_every_question() {
        let wall = wall(&[], 660.0);
        assert_eq!(wall.first_from(0.0), 0);
        assert_eq!(wall.between(0.0, 100.0).count(), 0);
        assert_eq!(wall.step(0, Step::Down), None);
    }
}
