//! Whether things are on screen, which their models and particle systems
//! are updated only while they are
//! ([models](../../../docs/spec/models.toml#on-screen-test)).

use bevy::camera::primitives::{Frustum, Sphere};
use bevy::prelude::*;
use tgmap::Ground;

use crate::space::{map_point, world};

/// How a model's root is tested for being on screen. Roots without one
/// always count as on screen.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
#[require(OnScreen)]
pub enum ScreenTest {
    /// By a sphere about its root of radius `reach`, or from the ground up
    /// to it for one higher above the ground than that; `radius` is its
    /// model's, which decides the blocks it's in.
    Sphere { radius: f32, reach: f32 },
    /// With another root, such as the thing an effect is attached to.
    As(Entity),
}

impl ScreenTest {
    /// By a sphere of its model's radius alone.
    pub fn sphere(radius: f32) -> Self {
        ScreenTest::Sphere {
            radius,
            reach: radius,
        }
    }
}

/// Whether a root with a [`ScreenTest`] was on screen this frame.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct OnScreen(pub bool);

impl Default for OnScreen {
    fn default() -> Self {
        OnScreen(true)
    }
}

/// How a block of the map stands for the camera, which decides whether
/// what's in it is tested at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    InView,
    /// Under the camera's view of the ground but not reaching into its
    /// view volume, so what stands in it is still tested.
    Near,
    Out,
}

impl Standing {
    fn tested(self) -> bool {
        self != Standing::Out
    }
}

/// The map cut into square blocks, each judged for the camera every frame
/// before anything in it is.
#[derive(Resource)]
pub struct Blocks {
    /// World units across a block.
    size: f32,
    /// Blocks along each side of the map.
    across: usize,
    /// Each block's sphere, row-major from the map's corner.
    spheres: Vec<Sphere>,
    standing: Vec<Standing>,
    /// As each stood the frame before.
    before: Vec<Standing>,
    /// The lowest and highest the ground can be.
    levels: [f32; 2],
    /// The camera's view of the ground, in blocks, as last found.
    outline: [Vec2; 6],
    ground: Ground,
}

impl Blocks {
    /// The blocks of `size` world units that `ground` is cut into, which
    /// lies between the heights of `levels`; all in view until first
    /// judged.
    pub fn new(ground: &Ground, size: f32, levels: [f32; 2]) -> Self {
        let across = ((ground.size() / size).ceil() as usize).max(1);
        let spheres = (0..across * across)
            .map(|i| block_sphere(ground, size, i % across, i / across))
            .collect();
        Blocks {
            size,
            across,
            spheres,
            standing: vec![Standing::InView; across * across],
            before: vec![Standing::InView; across * across],
            levels,
            outline: [Vec2::ZERO; 6],
            ground: ground.clone(),
        }
    }

    /// How the block a spot is in stood at the last test; one off the map
    /// is out.
    pub fn standing(&self, at: Vec3) -> Standing {
        let [x, y] = map_point(at).map(|w| (w / self.size).floor());
        let on = |w: f32| (0.0..self.across as f32).contains(&w);
        match on(x) && on(y) {
            true => self.standing[y as usize * self.across + x as usize],
            false => Standing::Out,
        }
    }

    /// World units across a block.
    pub fn size(&self) -> f32 {
        self.size
    }

    /// The corner nearest the map's of each block in view or near at the
    /// last test, in game space.
    pub fn seen(&self) -> Vec<[f32; 2]> {
        (self.standing.iter().enumerate())
            .filter(|(_, s)| s.tested())
            .map(|(i, _)| {
                [(i % self.across) as f32, (i / self.across) as f32].map(|b| b * self.size)
            })
            .collect()
    }

    /// Whether any block a square `radius` either side of `at` touches
    /// stood to be tested this frame or the one before; the square is kept
    /// to the map.
    fn tested(&self, at: Vec3, radius: f32) -> bool {
        let last = self.across as f32 - 1.0;
        let block = |w: f32| (w / self.size).floor().clamp(0.0, last) as usize;
        let [x, y] = map_point(at);
        (block(y - radius)..=block(y + radius)).any(|by| {
            (block(x - radius)..=block(x + radius)).any(|bx| {
                let i = by * self.across + bx;
                self.standing[i].tested() || self.before[i].tested()
            })
        })
    }

    /// The sphere a thing at `at` reaching `reach` is tested by: about it,
    /// or for one higher above the ground than that, from the ground up.
    fn sphere(&self, at: Vec3, reach: f32) -> Sphere {
        let above = at.y - self.ground.height_at(map_point(at));
        match above > reach {
            true => Sphere {
                center: (at - Vec3::Y * above / 2.0).into(),
                radius: above / 2.0,
            },
            false => Sphere {
                center: at.into(),
                radius: reach,
            },
        }
    }

    /// Finds the camera's view of the ground from the lines through the
    /// screen's corners, bottom left, bottom right, top right and top
    /// left ([models](../../../docs/spec/models.toml#view-of-the-ground)).
    fn find_outline(&mut self, [bl, br, tr, tl]: [Ray3d; 4]) {
        let [low, high] = self.levels;
        let points = [
            (bl, high),
            (br, high),
            (br, low),
            (tr, low),
            (tl, low),
            (bl, low),
        ];
        for (point, (ray, level)) in self.outline.iter_mut().zip(points) {
            // One looking up is followed backwards; one level with it
            // stays where it was.
            if ray.direction.y != 0.0 {
                let t = (level - ray.origin.y) / ray.direction.y;
                *point = Vec2::from(map_point(ray.get_point(t))) / self.size;
            }
        }
    }

    /// The blocks the outline covers
    /// ([models](../../../docs/spec/models.toml#covered-blocks)).
    fn covered(&self) -> Vec<bool> {
        let n = self.across;
        let mut covered = vec![false; n * n];
        let o = &self.outline;
        for r in 0..n {
            let line = r as f32;
            let crossings = (0..o.len()).filter_map(|i| {
                let (a, b) = (o[i], o[(i + 1) % o.len()]);
                match a.y == b.y {
                    true => (a.y == line).then_some(a.x),
                    false => {
                        let t = (line - a.y) / (b.y - a.y);
                        (0.0..1.0).contains(&t).then_some(a.x + t * (b.x - a.x))
                    }
                }
            });
            let Some((xl, xr)) = crossings.fold(None, |span: Option<(f32, f32)>, x| {
                Some(span.map_or((x, x), |(l, r)| (l.min(x), r.max(x))))
            }) else {
                continue;
            };
            let (from, to) = (xl.floor().max(0.0), xr.ceil().min(n as f32 - 1.0));
            if from <= to {
                for x in from as usize..=to as usize {
                    covered[r * n + x] = true;
                }
            }
        }
        covered
    }

    /// Judges every block for a camera seeing `frustum`, by the outline
    /// last found
    /// ([models](../../../docs/spec/models.toml#view-edge)).
    fn judge(&mut self, frustum: &Frustum) {
        let mut covered = self.covered();
        std::mem::swap(&mut self.before, &mut self.standing);
        let n = self.across as isize;
        for (s, c) in self.standing.iter_mut().zip(&covered) {
            *s = match c {
                true => Standing::InView,
                false => Standing::Out,
            };
        }
        let reaches = |i: usize| frustum.intersects_sphere(&self.spheres[i], true);
        let [x0, y0, x1, y1] = self.area();
        let on = |x: isize, y: isize| (0..n).contains(&x) && (0..n).contains(&y);
        let index = |x: isize, y: isize| (y * n + x) as usize;
        let rising: Vec<_> = (y0..=y1)
            .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
            .collect();
        let falling = rising.iter().rev().copied().collect();
        let sweeps = [(rising, [(0, -1), (-1, 0)]), (falling, [(0, 1), (1, 0)])];
        for (blocks, sides) in sweeps {
            for (x, y) in blocks {
                let i = index(x, y);
                for (dx, dy) in sides {
                    if !covered[i] {
                        break;
                    }
                    let (nx, ny) = (x + dx, y + dy);
                    if on(nx, ny) && covered[index(nx, ny)] {
                        continue;
                    }
                    if !reaches(i) {
                        self.standing[i] = Standing::Near;
                        covered[i] = false;
                        continue;
                    }
                    let (mut bx, mut by) = (nx, ny);
                    while (x0..=x1).contains(&bx) && (y0..=y1).contains(&by) {
                        let j = index(bx, by);
                        if reaches(j) {
                            self.standing[j] = Standing::InView;
                            covered[j] = true;
                        }
                        (bx, by) = (bx + dx, by + dy);
                    }
                }
            }
        }
    }

    /// The blocks the view's edges are settled within: one beyond the
    /// outline each way, kept to the map, as lowest x and y then highest.
    fn area(&self) -> [isize; 4] {
        let (min, max) = (self.outline.iter())
            .fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(min, max), p| {
                (min.min(*p), max.max(*p))
            });
        let last = self.across as f32 - 1.0;
        let keep = |w: f32| w.clamp(0.0, last) as isize;
        [
            keep(min.x.floor() - 1.0),
            keep(min.y.floor() - 1.0),
            keep(max.x.ceil() + 1.0),
            keep(max.y.ceil() + 1.0),
        ]
    }
}

/// The sphere of block (`bx`, `by`), of `size` across: about the heights
/// at its four corners, of both the ground and whatever floats on it
/// ([models](../../../docs/spec/models.toml#block-spheres)).
fn block_sphere(ground: &Ground, size: f32, bx: usize, by: usize) -> Sphere {
    let edge = ground.size();
    let corners = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| {
        let x = ((bx + dx) as f32 * size).min(edge);
        let y = ((by + dy) as f32 * size).min(edge);
        [x, y]
    });
    let points: Vec<Vec3> = (corners.iter())
        .flat_map(|&at| {
            let [x, y] = at;
            [
                world(x, y, ground.height_at(at)),
                world(x, y, ground.float_at(at)),
            ]
        })
        .collect();
    let center = points.iter().sum::<Vec3>() / points.len() as f32;
    let radius = (points.iter()).fold(0.0f32, |r, p| r.max(p.distance(center)));
    Sphere {
        center: center.into(),
        radius,
    }
}

/// The lines from `camera` through its view's corners, bottom left,
/// bottom right, top right and top left; `None` for a camera with
/// nowhere to draw.
fn corner_rays(camera: &Camera, global: &GlobalTransform) -> Option<[Ray3d; 4]> {
    // Where the view is in the window, not only its size: the original
    // interface's has bars beside it.
    let Rect { min, max } = camera.logical_viewport_rect()?;
    let corners = [Vec2::new(min.x, max.y), max, Vec2::new(max.x, min.y), min];
    let rays = corners.map(|c| camera.viewport_to_world(global, c).ok());
    Some([rays[0]?, rays[1]?, rays[2]?, rays[3]?])
}

/// Tests each root with a [`ScreenTest`] against the view volume of the
/// match's camera, those in blocks it doesn't stand to see off screen
/// without one. Without [`Blocks`], as in the editor, only the sphere is
/// tested, and with no such camera all are on screen.
pub fn judge_on_screen(
    cameras: Query<(&Camera, &GlobalTransform, &Frustum), With<crate::camera::RtsCamera>>,
    mut blocks: Option<ResMut<Blocks>>,
    mut roots: Query<(Entity, &ScreenTest, &GlobalTransform, &mut OnScreen)>,
) {
    let camera = cameras.iter().find(|(c, _, _)| c.is_active);
    if let (Some((camera, global, frustum)), Some(blocks)) = (camera, blocks.as_mut())
        && let Some(rays) = corner_rays(camera, global)
    {
        blocks.find_outline(rays);
        blocks.judge(frustum);
    }
    let blocks = blocks.as_deref();
    let mut followers = Vec::new();
    for (e, test, global, mut on) in &mut roots {
        let at = global.translation();
        let seen = match (test, camera) {
            (ScreenTest::As(other), Some(_)) => {
                followers.push((e, *other));
                continue;
            }
            (&ScreenTest::Sphere { radius, reach }, Some((_, _, frustum))) => match blocks {
                Some(b) => {
                    b.tested(at, radius) && frustum.intersects_sphere(&b.sphere(at, reach), true)
                }
                None => {
                    let sphere = Sphere {
                        center: at.into(),
                        radius: reach,
                    };
                    frustum.intersects_sphere(&sphere, true)
                }
            },
            (_, None) => true,
        };
        on.set_if_neq(OnScreen(seen));
    }
    for (e, other) in followers {
        let seen = roots.get(other).map_or(true, |(_, _, _, on)| on.0);
        if let Ok((_, _, _, mut on)) = roots.get_mut(e) {
            on.set_if_neq(OnScreen(seen));
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::camera::{CameraProjection, OrthographicProjection};
    use bevy::shape::ViewFrustum;

    use super::*;

    /// A view straight down onto the map from x0 to x1 and y0 to y1,
    /// from 100 up to the ground at 0.
    fn looking_down([x0, x1]: [f32; 2], [y0, y1]: [f32; 2]) -> Frustum {
        let eye = Transform::from_translation(world(0.0, 0.0, 100.0))
            .looking_at(world(0.0, 0.0, 0.0), world(0.0, 1.0, 0.0));
        let clip = OrthographicProjection {
            area: Rect::new(x0, y0, x1, y1),
            near: 1.0,
            far: 101.0,
            ..OrthographicProjection::default_3d()
        }
        .get_clip_from_view();
        let view = eye.to_matrix().inverse();
        Frustum(ViewFrustum::from_clip_from_world(&(clip * view)))
    }

    /// Ground 64 units square, flat at 0 but for a peak of `peak` at
    /// (36, 28).
    fn ground(peak: f32) -> Ground {
        let side = 33;
        let heights = (0..side * side)
            .map(|i| match (i % side, i / side) {
                (18, 14) => peak,
                _ => 0.0,
            })
            .collect();
        Ground::from_heights(heights)
    }

    fn blocks() -> Blocks {
        Blocks::new(&ground(0.0), 8.0, [-10.0, 14.0])
    }

    #[test]
    fn the_blocks_seen_are_those_in_view_or_near() {
        let mut blocks = blocks();
        blocks.standing.fill(Standing::Out);
        blocks.standing[3 * 8 + 1] = Standing::Near;
        blocks.standing[0] = Standing::InView;
        assert_eq!(blocks.seen(), [[0.0, 0.0], [8.0, 24.0]]);
        assert_eq!(blocks.size(), 8.0);
    }

    /// The blocks of `blocks` with each standing, as rows of `#` (in
    /// view), `+` (near) and `.` (out), from y = 0 up.
    fn picture(blocks: &Blocks) -> Vec<String> {
        (blocks.standing.chunks(blocks.across))
            .map(|row| {
                (row.iter())
                    .map(|s| match s {
                        Standing::InView => '#',
                        Standing::Near => '+',
                        Standing::Out => '.',
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn corners_are_the_views_own_wherever_it_is_in_the_window() {
        use bevy::camera::{RenderTargetInfo, Viewport};
        let rays = |window: UVec2, viewport: Option<Viewport>| {
            let mut camera = Camera {
                viewport,
                ..default()
            };
            camera.computed.target_info = Some(RenderTargetInfo {
                physical_size: window,
                scale_factor: 2.0,
            });
            camera.computed.clip_from_view = PerspectiveProjection {
                aspect_ratio: 4.0 / 3.0,
                ..default()
            }
            .get_clip_from_view();
            corner_rays(&camera, &GlobalTransform::IDENTITY).expect("somewhere to draw")
        };
        let size = UVec2::new(800, 600);
        // As the original interface has it in a window too wide for it.
        let beside_bars = Viewport {
            physical_position: UVec2::new(200, 0),
            physical_size: size,
            ..default()
        };
        let own = rays(size, None);
        let within = rays(UVec2::new(1200, 600), Some(beside_bars));
        for (a, b) in own.iter().zip(within) {
            assert!(a.direction.abs_diff_eq(*b.direction, 1e-5), "{a:?} {b:?}");
        }
    }

    #[test]
    fn the_view_of_the_ground_is_swept_between_the_lowest_and_highest_ground() {
        let mut blocks = blocks();
        // Looking north and down at 45°, from 20 up, over (32, 32).
        let down = |x: f32| {
            Ray3d::new(
                world(x, 12.0, 20.0),
                Dir3::new(world(0.0, 1.0, -1.0)).unwrap(),
            )
        };
        let up = |x: f32| {
            Ray3d::new(
                world(x, 12.0, 20.0),
                Dir3::new(world(0.0, 2.0, -1.0)).unwrap(),
            )
        };
        blocks.find_outline([down(24.0), down(40.0), up(40.0), up(24.0)]);
        // Bottom corners 6 and 30 on, top ones 60 on, in blocks.
        let at = |x: f32, y: f32| Vec2::new(x, y) / 8.0;
        let near = |a: Vec2, b: Vec2| a.distance(b) < 1e-4;
        let swept = [
            (24.0, 18.0),
            (40.0, 18.0),
            (40.0, 42.0),
            (40.0, 72.0),
            (24.0, 72.0),
            (24.0, 42.0),
        ];
        for (point, (x, y)) in blocks.outline.iter().zip(swept) {
            assert!(near(*point, at(x, y)), "{point} not at {x}, {y}");
        }
        // A corner looking above the level lands behind the camera.
        let back = Ray3d::new(
            world(0.0, 12.0, 20.0),
            Dir3::new(world(0.0, 1.0, 1.0)).unwrap(),
        );
        blocks.find_outline([back; 4]);
        assert!(near(blocks.outline[0], at(0.0, 6.0)));
        // One level with it stays where it was.
        let level = Ray3d::new(world(0.0, 0.0, 20.0), Dir3::X);
        blocks.find_outline([level; 4]);
        assert!(near(blocks.outline[0], at(0.0, 6.0)));
    }

    #[test]
    fn blocks_are_covered_from_their_rows_low_edge() {
        let mut blocks = blocks();
        // A square from (1.5, 1.5) to (4.5, 3), in blocks.
        let (a, b) = (Vec2::new(1.5, 1.5), Vec2::new(4.5, 3.0));
        blocks.outline = [
            a,
            Vec2::new(b.x, a.y),
            b,
            b,
            Vec2::new(a.x, b.y),
            Vec2::new(a.x, b.y),
        ];
        let covered = blocks.covered();
        let row = |r: usize| (0..8).filter(|&x| covered[r * 8 + x]).collect::<Vec<_>>();
        // Row 1's edge at y = 1 misses it; rows 2 and 3 run from block 1 to
        // one past 4.5.
        assert!(row(1).is_empty());
        assert_eq!(row(2), [1, 2, 3, 4, 5]);
        // The top side's line counts only from its first point.
        assert_eq!(row(3), [1, 2, 3, 4, 5]);
        assert!(row(4).is_empty());
    }

    #[test]
    fn the_view_edge_is_settled_against_each_blocks_sphere() {
        let mut blocks = blocks();
        // The view reaches the ground from (20, 20) to (44, 36), so the
        // spheres of blocks 2 to 5 across and 2 to 4 up reach into it.
        let frustum = looking_down([20.0, 44.0], [20.0, 36.0]);
        // The outline covers blocks 1 to 5 of row 3.
        let (a, b) = (Vec2::new(1.2, 3.0), Vec2::new(4.5, 3.9));
        blocks.outline = [
            a,
            Vec2::new(b.x, a.y),
            b,
            b,
            Vec2::new(a.x, b.y),
            Vec2::new(a.x, b.y),
        ];
        blocks.judge(&frustum);
        assert_eq!(
            picture(&blocks),
            [
                "........", "........",
                // Reached in straight lines from the row's edge.
                "..####..",
                // Block 1 doesn't reach the view, so is only near; block 6
                // is tested from 5 but doesn't either.
                ".+####..", "..####..", "........", "........", "........",
            ]
        );
        // The next frame remembers this one's.
        blocks.judge(&looking_down([0.0, 1.0], [0.0, 1.0]));
        assert_eq!(blocks.before[3 * 8 + 1], Standing::Near);
        assert_eq!(blocks.standing[3 * 8 + 1], Standing::Near);
        assert_eq!(blocks.standing[2 * 8 + 2], Standing::Out);
    }

    #[test]
    fn things_are_in_every_block_their_square_touches() {
        let mut blocks = blocks();
        blocks.standing.fill(Standing::Out);
        blocks.before.fill(Standing::Out);
        blocks.standing[3 * 8 + 3] = Standing::Near;
        let at = |x, y| world(x, y, 0.0);
        assert!(blocks.tested(at(28.0, 28.0), 0.5));
        assert!(!blocks.tested(at(33.0, 28.0), 0.5));
        assert!(blocks.tested(at(33.0, 28.0), 2.0));
        // Or one that stood the frame before.
        blocks.before[3 * 8 + 5] = Standing::InView;
        assert!(blocks.tested(at(44.0, 28.0), 0.5));
        // Off the map, in the edge blocks nearest.
        blocks.standing[0] = Standing::InView;
        assert!(blocks.tested(at(-20.0, -20.0), 0.5));
        // A spot off the map stands out.
        assert_eq!(blocks.standing(at(-1.0, 4.0)), Standing::Out);
        assert_eq!(blocks.standing(at(1.0, 1.0)), Standing::InView);
    }

    #[test]
    fn a_blocks_sphere_holds_only_its_corners() {
        let blocks = Blocks::new(&ground(30.0), 8.0, [-10.0, 14.0]);
        // The peak in the middle of block (4, 3) isn't at a corner.
        let s = blocks.spheres[3 * 8 + 4];
        assert!(Vec3::from(s.center).distance(world(36.0, 28.0, 0.0)) < 1e-4);
        assert!((s.radius - 32f32.sqrt()).abs() < 1e-4);
    }

    #[test]
    fn aircraft_are_tested_by_a_sphere_from_the_ground_up() {
        let blocks = blocks();
        // On the ground, or no higher than its reach, about itself.
        let low = blocks.sphere(world(10.0, 10.0, 1.5), 2.0);
        assert_eq!(
            (low.center, low.radius),
            (world(10.0, 10.0, 1.5).into(), 2.0)
        );
        // Flying 15 up, from the ground to it.
        let high = blocks.sphere(world(10.0, 10.0, 15.0), 2.0);
        assert_eq!(
            (high.center, high.radius),
            (world(10.0, 10.0, 7.5).into(), 7.5)
        );
        // Over a slope, from the ground under it.
        let blocks = Blocks::new(&ground(30.0), 8.0, [-10.0, 14.0]);
        let peak = blocks.sphere(world(36.0, 28.0, 40.0), 2.0);
        assert_eq!(
            (peak.center, peak.radius),
            (world(36.0, 28.0, 35.0).into(), 5.0)
        );
    }

    #[test]
    fn things_in_blocks_out_of_view_are_off_screen() {
        let mut world = World::new();
        // Seeing the whole map, though its blocks stand out but for the
        // corner one.
        let frustum = looking_down([0.0, 64.0], [0.0, 64.0]);
        world.spawn((
            Camera::default(),
            GlobalTransform::default(),
            frustum,
            crate::camera::RtsCamera::new(Vec3::ZERO),
        ));
        let mut blocks = blocks();
        blocks.standing.fill(Standing::Out);
        blocks.before.fill(Standing::Out);
        blocks.standing[0] = Standing::Near;
        world.insert_resource(blocks);
        let at = |x, y| GlobalTransform::from_translation(super::world(x, y, 0.0));
        let near = world.spawn((ScreenTest::sphere(1.0), at(4.0, 4.0))).id();
        let out = world.spawn((ScreenTest::sphere(1.0), at(20.0, 4.0))).id();
        world.run_system_cached(judge_on_screen).unwrap();
        let on = |e| world.get::<OnScreen>(e).unwrap().0;
        assert!(on(near));
        assert!(!on(out));
    }

    #[test]
    fn roots_are_on_screen_while_their_sphere_reaches_the_view() {
        let mut world = World::new();
        // Looking down -z at a box 2 across, from 0.1 to 10 away.
        let clip = OrthographicProjection {
            near: 0.1,
            far: 10.0,
            ..OrthographicProjection::default_3d()
        }
        .get_clip_from_view();
        let frustum = Frustum(ViewFrustum::from_clip_from_world(&clip));
        world.spawn((
            Camera::default(),
            frustum,
            GlobalTransform::default(),
            crate::camera::RtsCamera::new(Vec3::ZERO),
        ));
        let at = |x: f32| GlobalTransform::from_translation(Vec3::new(x, 0.0, -5.0));
        let inside = world.spawn((ScreenTest::sphere(0.5), at(0.0))).id();
        let reaching = world.spawn((ScreenTest::sphere(0.5), at(1.4))).id();
        let beyond = world.spawn((ScreenTest::sphere(0.5), at(1.6))).id();
        let on_it = world.spawn((ScreenTest::As(beyond), at(0.0))).id();
        let untested = world.spawn(at(5.0)).id();
        world.run_system_cached(judge_on_screen).unwrap();
        let on = |e| world.get::<OnScreen>(e).map(|o| o.0);
        assert_eq!(on(inside), Some(true));
        assert_eq!(on(reaching), Some(true));
        assert_eq!(on(beyond), Some(false));
        assert_eq!(on(on_it), Some(false));
        assert_eq!(on(untested), None);
    }
}
