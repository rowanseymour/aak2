//! A short-range route: the way round what's near a unit, worked out over
//! a fine grid round it by its real shape ([movement#short-range-route]).
//!
//! [movement#short-range-route]: ../../../docs/spec/movement.toml

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

use tgmap::pathing::CELL_SIZE;
use tgmap::{Obstacle, Tile};

use crate::bumping::{Others, Surroundings};
use crate::geometry::{distance, within};
use crate::{World, displacement};

/// A cell's side: four to a tile's.
const CELL: f32 = CELL_SIZE / 4.0;

/// A cell of the grid, by its column and row.
type Cell = (i32, i32);

/// How many cells the grid has to a side: 16 tiles.
const CELLS: i32 = 64;

/// How near its next point a unit with no short-range route has to be to
/// count it passed rather than fail.
const PASSED_WITHIN: f32 = 3.0;

/// How long a unit that wants another short-range route too soon stands
/// before it looks again.
const TOO_SOON_WAIT: f32 = 1.0;

/// The limits a short-range route search keeps to, from the data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShortRoutes {
    /// The fewest seconds between a unit's routes.
    pub wait: f32,
    /// The most cells looked at before settling for the nearest.
    pub examined: u32,
    /// How many steps out moving units count as obstacles.
    pub moving_depth: u32,
    /// How many steps out each step is swept rather than tested where it
    /// ends.
    pub swept_depth: u32,
}

impl Default for ShortRoutes {
    fn default() -> Self {
        ShortRoutes {
            wait: 2.0,
            examined: 512,
            moving_depth: 3,
            swept_depth: 5,
        }
    }
}

#[derive(PartialEq)]
struct Open {
    estimate: f32,
    cell: (i32, i32),
}

impl Eq for Open {}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        (other.estimate.total_cmp(&self.estimate)).then_with(|| other.cell.cmp(&self.cell))
    }
}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// How near a spot is to the goal: the shorter of its distances along
/// the axes times 1.414, plus their difference.
fn nearness(at: [f32; 2], goal: [f32; 2]) -> f32 {
    let (dx, dy) = ((at[0] - goal[0]).abs(), (at[1] - goal[1]).abs());
    dx.min(dy) * 1.414 + (dx - dy).abs()
}

impl World {
    /// Has the unit at `u` work out a short-range route round what's near
    /// it to its next point, and drive it ahead of its own route; with
    /// none to be had, it stops, passing the point if it's near or else
    /// failing its move.
    pub(crate) fn short_route(&mut self, around: &Surroundings, u: usize) {
        let limits = self.rules.short_routes;
        let unit = &self.units[u];
        let Some(goal) = unit.course.path.last().copied().or(unit.course.goal) else {
            return;
        };
        if (unit.short_route_at).is_some_and(|t| self.time - t < limits.wait) {
            let unit = &mut self.units[u];
            (unit.course.wait, unit.speed) = (TOO_SOON_WAIT, 0.0);
            return;
        }
        self.units[u].short_route_at = Some(self.time);
        match self.short_way(around, u, goal) {
            Some(points) => self.detour_by(u, &points),
            None => {
                self.drop_detours(u);
                let unit = &mut self.units[u];
                unit.speed = 0.0;
                let next = unit.course.path.last().copied();
                if next.is_some_and(|p| within(unit.position, p, PASSED_WITHIN)) {
                    self.give_up_next(u);
                } else {
                    self.fail_move(u);
                }
            }
        }
    }

    /// The points of a short-range route from the unit at `u` towards
    /// `goal`, first the nearest; `None` where none gets it nearer.
    fn short_way(&self, around: &Surroundings, u: usize, goal: [f32; 2]) -> Option<Vec<[f32; 2]>> {
        let limits = self.rules.short_routes;
        let unit = &self.units[u];
        let at = unit.position;
        let span = CELLS as f32 * CELL;
        let size = self.pathing.size();
        let origin = at.map(|c| (c - span / 2.0).clamp(0.0, (size - span).max(0.0)));
        let goal = into_grid(at, goal, origin, span);
        let shape = unit.shape?;
        let here = Obstacle::new(at, unit.facing, shape);
        let units = |v: usize| (v != u).then(|| &self.units[v]);
        let room = |p: [f32; 2], facing: [f32; 2], others: Others| {
            (around.blocker(&self.pathing, units, unit, (p, facing), Some(&here), others)).is_none()
        };
        // Back towards it till it would have room there.
        let mut goal = goal;
        while !room(goal, unit.facing, Others::All) {
            let left = distance(goal, at);
            if left <= CELL / 2.0 {
                return None;
            }
            goal = crate::lerp(goal, at, (CELL / 2.0) / left);
        }
        if self.drives_clear(around, u, (at, goal), Others::All) {
            return Some(vec![goal]);
        }
        let cell_of = |p: [f32; 2]| {
            let [x, y] = [0, 1].map(|i| ((p[i] - origin[i]) / CELL).floor() as i32);
            (x.clamp(0, CELLS - 1), y.clamp(0, CELLS - 1))
        };
        let centre = |(x, y): Cell| {
            [
                origin[0] + (x as f32 + 0.5) * CELL,
                origin[1] + (y as f32 + 0.5) * CELL,
            ]
        };
        let (start, end) = (cell_of(at), cell_of(goal));
        // Each cell is stood on as far off its centre as the unit is off
        // its own, so that its first leg is the line that was tested.
        let shift = displacement(centre(start), at);
        let spot = |c: Cell| match c {
            c if c == start => at,
            c if c == end => goal,
            c => {
                let [x, y] = centre(c);
                [x + shift[0], y + shift[1]]
            }
        };
        let mut came: BTreeMap<Cell, (Cell, u32, f32)> = BTreeMap::new();
        came.insert(start, (start, 0, 0.0));
        let mut open = BinaryHeap::from([Open {
            estimate: nearness(at, goal),
            cell: start,
        }]);
        let (mut best, mut best_near) = (start, nearness(at, goal));
        let mut examined = 0;
        while let Some(Open { cell, .. }) = open.pop() {
            if cell == end {
                best = end;
                break;
            }
            examined += 1;
            if examined > limits.examined {
                break;
            }
            let (_, depth, cost) = came[&cell];
            let from = spot(cell);
            for (dx, dy) in [
                (-1, -1),
                (0, -1),
                (1, -1),
                (-1, 0),
                (1, 0),
                (-1, 1),
                (0, 1),
                (1, 1),
            ] {
                let to = (cell.0 + dx, cell.1 + dy);
                if !(0..CELLS).contains(&to.0) || !(0..CELLS).contains(&to.1) {
                    continue;
                }
                let step = if dx != 0 && dy != 0 { 1.414 } else { 1.0 } * CELL;
                let cost = cost + step;
                if came.get(&to).is_some_and(|&(_, _, c)| c <= cost) {
                    continue;
                }
                if !self.pathing.crossable(Tile::at(centre(to)), unit.domain) {
                    continue;
                }
                let p = spot(to);
                let facing = crate::geometry::heading(from, p).unwrap_or(unit.facing);
                let others = match depth < limits.moving_depth {
                    true => Others::All,
                    false => Others::Still,
                };
                let clear = match depth < limits.swept_depth {
                    true => {
                        room(crate::lerp(from, p, 0.5), facing, others) && room(p, facing, others)
                    }
                    false => room(p, facing, others),
                };
                if !clear {
                    continue;
                }
                came.insert(to, (cell, depth + 1, cost));
                let near = nearness(p, goal);
                if near < best_near {
                    (best, best_near) = (to, near);
                }
                open.push(Open {
                    estimate: cost + near,
                    cell: to,
                });
            }
        }
        if best == start {
            return None;
        }
        let mut cells = vec![best];
        let mut cell = best;
        while cell != start {
            cell = came[&cell].0;
            cells.push(cell);
        }
        cells.reverse();
        // Where its direction changes, and its end. The goal is seldom
        // where its cell is stood on, so the way turns to it from the
        // cell before.
        let mut points: Vec<[f32; 2]> = cells
            .windows(3)
            .filter(|w| {
                let turns =
                    (w[1].0 - w[0].0, w[1].1 - w[0].1) != (w[2].0 - w[1].0, w[2].1 - w[1].1);
                turns || w[2] == end
            })
            .map(|w| spot(w[1]))
            .collect();
        points.push(spot(best));
        Some(points)
    }
}

/// `goal`, or where the line to it from `at` leaves the grid of side
/// `span` from `origin`.
fn into_grid(at: [f32; 2], goal: [f32; 2], origin: [f32; 2], span: f32) -> [f32; 2] {
    let inside = |p: [f32; 2]| (0..2).all(|i| p[i] >= origin[i] && p[i] < origin[i] + span);
    if inside(goal) {
        return goal;
    }
    let mut t: f32 = 1.0;
    for i in 0..2 {
        let d = goal[i] - at[i];
        let limit = match d > 0.0 {
            true => origin[i] + span - CELL / 4.0,
            false => origin[i] + CELL / 4.0,
        };
        if d != 0.0 && !(origin[i]..origin[i] + span).contains(&goal[i]) {
            t = t.min(((limit - at[i]) / d).max(0.0));
        }
    }
    crate::lerp(at, goal, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_goal_beyond_the_grid_is_brought_in_along_the_line_to_it() {
        let p = into_grid([16.0, 16.0], [100.0, 16.0], [0.0, 0.0], 32.0);
        assert!(p[0] < 32.0 && p[0] > 31.0 && p[1] == 16.0);
        assert_eq!(
            into_grid([16.0, 16.0], [20.0, 10.0], [0.0, 0.0], 32.0),
            [20.0, 10.0]
        );
    }

    #[test]
    fn nearness_counts_diagonals_at_1_414() {
        assert!((nearness([0.0, 0.0], [3.0, 1.0]) - (1.414 + 2.0)).abs() < 1e-5);
    }
}
