//! What keeps movers off the ground under it: an object's shapes, where
//! it stands and the way it faces.

use tgdata::Shape;

use crate::pathing::{covered, span, spanned, spans_meet};
use crate::tile::Tile;

/// An object that keeps movers off the ground under it.
#[derive(Debug, Clone, PartialEq)]
pub struct Obstacle {
    /// In world units.
    pub position: [f32; 2],
    /// The direction its model's -y axis points, a unit vector.
    pub facing: [f32; 2],
    /// Its blocking shape.
    pub shape: Shape,
    /// Its soft shape, which bounds the tiles it blocks.
    pub soft: Shape,
}

/// How little shared ground or room doesn't count, for rounding's sake.
const HAIR: f32 = 0.0001;

impl Obstacle {
    /// One of `shape` standing at `position` facing `facing`, its soft shape
    /// the same.
    pub fn new(position: [f32; 2], facing: [f32; 2], shape: Shape) -> Obstacle {
        Obstacle {
            position,
            facing,
            shape,
            soft: shape,
        }
    }

    /// How far a point is from the shape's edge; 0 within it.
    pub fn distance(&self, [x, y]: [f32; 2]) -> f32 {
        // The shape's y axis runs along the facing.
        let [across, along] = crate::to_local(self.position, self.facing, [x, y]);
        match self.shape {
            Shape::Point => libm::hypotf(across, along),
            Shape::Circle { radius } => (libm::hypotf(across, along) - radius).max(0.0),
            Shape::Rect { width, height } => {
                let across = across.abs() - width / 2.0;
                let along = along.abs() - height / 2.0;
                libm::hypotf(across.max(0.0), along.max(0.0))
            }
        }
    }

    /// The point of a rectangle, as turned, nearest `point`: `point` itself
    /// when within it. Any other shape is taken as its middle.
    pub fn nearest(&self, point: [f32; 2]) -> [f32; 2] {
        let Shape::Rect { width, height } = self.shape else {
            return self.position;
        };
        let [across, along] = crate::to_local(self.position, self.facing, point);
        let local = [
            across.clamp(-width / 2.0, width / 2.0),
            along.clamp(-height / 2.0, height / 2.0),
        ];
        crate::from_local(self.position, self.facing, local)
    }

    /// Where something at `from` going to it is aimed
    /// ([movement#move-to-thing-aim]): the point of a rectangle nearest
    /// `from` when that lies along a side, and its position when that's
    /// a corner, `from` being beyond two sides' lines or within a hair of
    /// it, as for any other shape.
    ///
    /// [movement#move-to-thing-aim]: ../../../docs/spec/movement.toml
    pub fn aim_from(&self, from: [f32; 2]) -> [f32; 2] {
        let Shape::Rect { width, height } = self.shape else {
            return self.position;
        };
        let [across, along] = crate::to_local(self.position, self.facing, from);
        let beyond = |at: f32, size: f32| at.abs() >= size / 2.0 - HAIR;
        match beyond(across, width) && beyond(along, height) {
            true => self.position,
            false => self.nearest(from),
        }
    }

    /// Whether it and `other` are in each other's way, by the pair of
    /// shapes they are: "Shapes overlapping" in `docs/spec/objects.toml`.
    pub fn overlaps(&self, other: &Obstacle) -> bool {
        match (self.shape, other.shape) {
            (Shape::Rect { .. }, Shape::Rect { .. }) if self.facing == other.facing => {
                self.shares_more_than_a_sliver(other)
            }
            (Shape::Rect { .. }, Shape::Rect { .. }) => !self.apart(other),
            (Shape::Rect { .. }, Shape::Point) => self.distance(other.position) == 0.0,
            (Shape::Rect { .. }, Shape::Circle { radius }) => {
                let gap = self.distance(other.position);
                gap == 0.0 || gap < radius
            }
            (_, Shape::Rect { .. }) => other.overlaps(self),
            (Shape::Point, Shape::Point) => self.position == other.position,
            _ => {
                let reach = self.radius() + other.radius();
                let [dx, dy] = [0, 1].map(|i| other.position[i] - self.position[i]);
                dx * dx + dy * dy + HAIR <= reach * reach
            }
        }
    }

    /// Whether, standing, it's in the way of `o` being placed: it overlaps
    /// `o` and shares a tile with it, its soft shape's box against `o`'s
    /// blocking shape's, so contact along a tile line can go unnoticed.
    pub fn blocks(&self, o: &Obstacle) -> bool {
        let shares = spans_meet(span(o.bounds(o.shape)), span(self.bounds(self.soft)));
        shares && self.overlaps(o)
    }

    /// Like [`overlaps`](Self::overlaps), except that two rectangles only
    /// touching always meet.
    pub fn meets(&self, other: &Obstacle) -> bool {
        match (self.shape, other.shape) {
            (Shape::Rect { .. }, Shape::Rect { .. }) => !self.apart(other),
            _ => self.overlaps(other),
        }
    }

    /// A circle's radius, 0 for any other shape.
    fn radius(&self) -> f32 {
        match self.shape {
            Shape::Circle { radius } => radius,
            _ => 0.0,
        }
    }

    /// Whether this rectangle and `other`, facing the same way, share at
    /// least a hair along both of this one's axes.
    fn shares_more_than_a_sliver(&self, other: &Obstacle) -> bool {
        let (Shape::Rect { width, height }, Some(corners)) = (self.shape, other.corners()) else {
            return false;
        };
        let local = corners.map(|c| crate::to_local(self.position, self.facing, c));
        let shared = |axis: usize, half: f32| {
            let lo = local.iter().map(|c| c[axis]).fold(f32::INFINITY, f32::min);
            let hi = local
                .iter()
                .map(|c| c[axis])
                .fold(f32::NEG_INFINITY, f32::max);
            hi.min(half) - lo.max(-half) >= HAIR
        };
        shared(0, width / 2.0) && shared(1, height / 2.0)
    }

    /// Whether an axis of either rectangle keeps the other clear of it.
    fn apart(&self, other: &Obstacle) -> bool {
        self.separated_from(other) || other.separated_from(self)
    }

    /// Whether one of this rectangle's axes keeps `other`'s corners clear
    /// of it.
    fn separated_from(&self, other: &Obstacle) -> bool {
        let (Shape::Rect { width, height }, Some(corners)) = (self.shape, other.corners()) else {
            return false;
        };
        let local = corners.map(|c| crate::to_local(self.position, self.facing, c));
        let clear = |axis: usize, half: f32| {
            local.iter().all(|c| c[axis] > half) || local.iter().all(|c| c[axis] < -half)
        };
        clear(0, width / 2.0) || clear(1, height / 2.0)
    }

    /// A rectangle's corners in world units.
    fn corners(&self) -> Option<[[f32; 2]; 4]> {
        let Shape::Rect { width, height } = self.shape else {
            return None;
        };
        let (w, h) = (width / 2.0, height / 2.0);
        Some(
            [[-w, -h], [w, -h], [w, h], [-w, h]]
                .map(|c| crate::from_local(self.position, self.facing, c)),
        )
    }

    /// Whether it keeps movers off a tile.
    pub fn covers(&self, tile: Tile) -> bool {
        covered(self).contains(&tile)
    }

    /// The tiles under its soft shape's box, some perhaps off the map.
    pub fn footprint(&self) -> impl Iterator<Item = Tile> + use<> {
        spanned(self.bounds(self.soft))
    }

    /// The low and high corners of the box `shape` takes up standing as it
    /// does.
    pub fn bounds(&self, shape: Shape) -> ([f32; 2], [f32; 2]) {
        let [x, y] = self.position;
        let (half_x, half_y) = match shape {
            Shape::Point => (0.0, 0.0),
            Shape::Circle { radius } => (radius, radius),
            Shape::Rect { width, height } => {
                let [fx, fy] = self.facing;
                let (w, h) = (width / 2.0, height / 2.0);
                (w * fy.abs() + h * fx.abs(), w * fx.abs() + h * fy.abs())
            }
        };
        ([x - half_x, y - half_y], [x + half_x, y + half_y])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn something_going_to_a_rectangle_is_aimed_at_a_side_or_from_off_a_corner_its_position() {
        let shape = Shape::Rect {
            width: 10.0,
            height: 6.0,
        };
        let block = Obstacle::new([40.0, 50.0], [0.0, 1.0], shape);
        // Level with a side, the point of it nearest.
        assert_eq!(block.aim_from([20.0, 51.0]), [35.0, 51.0]);
        assert_eq!(block.aim_from([41.0, 70.0]), [41.0, 53.0]);
        // Beyond two sides' lines, or within a hair of it, its position.
        assert_eq!(block.aim_from([20.0, 60.0]), [40.0, 50.0]);
        assert_eq!(block.aim_from([20.0, 52.99995]), [40.0, 50.0]);
        assert_eq!(block.aim_from([20.0, 52.99]), [35.0, 52.99]);
        // Any other shape, its position.
        let round = Obstacle::new([40.0, 50.0], [0.0, 1.0], Shape::Circle { radius: 3.0 });
        assert_eq!(round.aim_from([20.0, 51.0]), [40.0, 50.0]);
    }

    #[test]
    fn overlaps() {
        let at = Obstacle::new;
        let square = Shape::Rect {
            width: 2.0,
            height: 2.0,
        };
        let a = at([0.0, 0.0], [0.0, 1.0], square);
        let circle = |x| at([x, 0.0], [0.0, 1.0], Shape::Circle { radius: 1.0 });
        assert!(a.overlaps(&circle(1.9)) && circle(1.9).overlaps(&a));
        assert!(!a.overlaps(&circle(2.0)));
        // A square turned 45° reaches √2 from its middle along the axes.
        let turned = |x| at([x, 0.0], [0.70710677, 0.70710677], square);
        assert!(a.overlaps(&turned(2.3)) && turned(2.3).overlaps(&a));
        assert!(!a.overlaps(&turned(2.5)));
        let point = |x| at([x, 0.0], [0.0, 1.0], Shape::Point);
        assert!(point(0.5).overlaps(&a) && a.overlaps(&point(0.5)));
        assert!(!point(1.5).overlaps(&a));
    }

    #[test]
    fn touching_overlaps_only_where_the_spec_says() {
        let at = Obstacle::new;
        let north = [0.0, 1.0];
        let square = Shape::Rect {
            width: 4.0,
            height: 4.0,
        };
        let block = at([2.5, 2.5], north, square);
        let point = |x: f32, y: f32| at([x, y], north, Shape::Point);
        let circle = |x: f32, r: f32| at([x, 0.0], north, Shape::Circle { radius: r });
        // A point on a rectangle's outline is in its way, either way round.
        assert!(point(4.5, 3.0).overlaps(&block) && block.overlaps(&point(4.5, 3.0)));
        // One on a circle's outline, or a hair inside, isn't.
        let round = circle(0.0, 5.0);
        assert!(!point(5.0, 0.0).overlaps(&round) && !round.overlaps(&point(5.0, 0.0)));
        assert!(!point(4.999995, 0.0).overlaps(&round));
        assert!(point(4.9, 0.0).overlaps(&round));
        // Nor are touching circles, nor a circle touching a rectangle.
        assert!(!circle(0.0, 1.0).overlaps(&circle(3.0, 2.0)));
        let touching = at([5.5, 2.5], north, Shape::Circle { radius: 1.0 });
        assert!(!touching.overlaps(&block) && !block.overlaps(&touching));
        // Two points block each other only on the same spot.
        assert!(point(1.0, 1.0).overlaps(&point(1.0, 1.0)));
        assert!(!point(1.0, 1.0).overlaps(&point(1.0, 1.5)));
        // Rectangles facing the same way that only touch don't overlap...
        let beside = at([6.5, 2.5], north, square);
        assert!(!block.overlaps(&beside) && !beside.overlaps(&block));
        assert!(block.overlaps(&at([6.4, 2.5], north, square)));
        // ...but turned, even a half turn, they do.
        let turned = at([6.5, 2.5], [0.0, -1.0], square);
        assert!(block.overlaps(&turned) && turned.overlaps(&block));
        let quarter = at([6.5, 2.5], [1.0, 0.0], square);
        assert!(block.overlaps(&quarter));
        assert!(!block.overlaps(&at([6.6, 2.5], [1.0, 0.0], square)));
    }

    #[test]
    fn contact_along_a_tile_line_can_go_unnoticed() {
        let at = Obstacle::new;
        let north = [0.0, 1.0];
        let square = Shape::Rect {
            width: 4.0,
            height: 4.0,
        };
        // Its high-x edge on the tile line at 4, its low-x one at 0.
        let block = at([2.0, 2.0], north, square);
        let point = |x: f32| at([x, 1.0], north, Shape::Point);
        assert!(block.overlaps(&point(4.0)) && !block.blocks(&point(4.0)));
        assert!(block.blocks(&point(0.0)));
        // Off a tile line, the high-x edge is in the way too.
        let off_line = at([2.5, 2.0], north, square);
        assert!(off_line.blocks(&point(4.5)));
    }
}
