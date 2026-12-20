//! What the cursor is over: the ground, a unit or a building.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui::{CalculatedClip, RelativeCursorPosition, UiGlobalTransform};
use bevy::window::PrimaryWindow;
use tgmap::Ground;
use tgrender::camera::RtsCamera;
use tgrender::space::map_point;
use tgsim::World;

use crate::deliveries::Flights;
use crate::{Focus, Loaded, Sim, banners, fog, minimap, ui};

/// A place on the map the driver has put the cursor, in world units, for
/// a run with no window to have one.
#[derive(Resource, Default)]
pub struct Placed(pub Option<[f32; 2]>);

/// What the driver's cursor on the map is over, by name rather than by
/// what's drawn nearest [`Placed`]: a thing, or the ground itself. The
/// interface takes it as it would what a mouse there points at, if the
/// player could point at it: it's to be seen and picked.
#[derive(Resource, Default)]
pub struct Named(pub Option<Focus>);

/// Where across the minimap the driver has put the cursor, -0.5 to
/// 0.5 from its centre each way, for a run with no window to have one.
#[derive(Resource, Default)]
pub struct OnMinimap(pub Option<Vec2>);

/// Has the interface find the cursor where [`OnMinimap`] puts it, as it
/// would a mouse there: over the minimap, and over whatever else is drawn
/// at that point of the screen.
pub(crate) fn hold_on_minimap(
    on: Res<OnMinimap>,
    mut held: Local<bool>,
    views: Query<
        (&ComputedNode, &UiGlobalTransform, &InheritedVisibility),
        With<minimap::MinimapView>,
    >,
    mut nodes: Query<(
        &mut RelativeCursorPosition,
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
        Option<&CalculatedClip>,
    )>,
) {
    let Some(across) = on.0 else {
        // The interface leaves what it doesn't show as it was, so what
        // this held the cursor over is let go of here.
        if std::mem::take(&mut *held) {
            for (mut cursor, ..) in &mut nodes {
                cursor.set_if_neq(RelativeCursorPosition::default());
            }
        }
        return;
    };
    *held = true;
    let shown = views.iter().find(|(.., shown)| shown.get());
    let point = shown.map(|(node, at, _)| at.transform_point2(across * node.size));
    for (mut cursor, node, at, shown, clip) in &mut nodes {
        let over = point.is_some_and(|p| {
            shown.get() && node.contains_point(*at, p) && clip.is_none_or(|c| c.contains_point(p))
        });
        cursor.set_if_neq(RelativeCursorPosition {
            cursor_over: over,
            normalized: point.and_then(|p| node.normalize_point(*at, p)),
        });
    }
}

/// The cursor's point on the ground: the window's, or the driver's.
#[derive(SystemParam)]
pub(crate) struct GroundCursor<'w, 's> {
    pub(crate) windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    pub(crate) cameras: Query<
        'w,
        's,
        (
            &'static Camera,
            &'static GlobalTransform,
            &'static RtsCamera,
        ),
    >,
    placed: Option<Res<'w, Placed>>,
}

impl GroundCursor<'_, '_> {
    /// Whether the driver has put the cursor on the map, which then
    /// reaches anywhere on it, as scrolling there first would.
    pub(crate) fn driven(&self) -> bool {
        self.placed.as_ref().is_some_and(|p| p.0.is_some())
    }

    /// The point on the ground under the cursor, in world units.
    pub(crate) fn at(&self, ground: &Ground) -> Option<[f32; 2]> {
        match self.placed.as_ref().and_then(|p| p.0) {
            Some(p) => Some(p),
            None => pick_ground(ground, self.ray()?),
        }
    }

    /// Where the cursor is in the window, in logical pixels: the window's
    /// own, or where the driver's point on the map is drawn.
    pub(crate) fn on_screen(&self, ground: &Ground) -> Option<Vec2> {
        let Some([x, y]) = self.placed.as_ref().and_then(|p| p.0) else {
            return self.windows.single().ok()?.cursor_position();
        };
        let (camera, transform, _) = self.cameras.single().ok()?;
        let at = tgrender::space::world(x, y, ground.float_at([x, y]));
        camera.world_to_viewport(transform, at).ok()
    }

    /// The line of sight through the cursor, while it's over the view;
    /// none while the driver has put it on the map.
    pub(crate) fn ray(&self) -> Option<Ray3d> {
        if self.placed.as_ref().is_some_and(|p| p.0.is_some()) {
            return None;
        }
        let (Ok(window), Ok((camera, transform, _))) =
            (self.windows.single(), self.cameras.single())
        else {
            return None;
        };
        let cursor = window.cursor_position()?;
        // Not beside the view, where it's cut narrower than the window.
        if !camera.logical_viewport_rect()?.contains(cursor) {
            return None;
        }
        camera.viewport_to_world(transform, cursor).ok()
    }
}

/// What the cursor points at on the map, on the ground or through the
/// minimap, and not through the action grid.
#[derive(SystemParam)]
pub(crate) struct Pointer<'w, 's> {
    cursor: GroundCursor<'w, 's>,
    panels: ui::Panels<'w, 's>,
    pub(crate) minimap: Res<'w, minimap::Minimap>,
    views: Query<'w, 's, &'static RelativeCursorPosition, With<minimap::MinimapView>>,
}

/// A point on the map the cursor's at, in world units.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Pointing {
    Ground([f32; 2]),
    Minimap([f32; 2]),
}

impl Pointing {
    pub(crate) fn point(self) -> [f32; 2] {
        match self {
            Pointing::Ground(p) | Pointing::Minimap(p) => p,
        }
    }

    /// The point, if it's on the map itself rather than the minimap.
    pub(crate) fn ground(self) -> Option<[f32; 2]> {
        match self {
            Pointing::Ground(p) => Some(p),
            Pointing::Minimap(_) => None,
        }
    }
}

impl Pointer<'_, '_> {
    pub(crate) fn at(&self, ground: &Ground) -> Option<Pointing> {
        if self.panels.under_cursor() {
            return None;
        }
        match self.minimap.spot(&self.views) {
            minimap::Spot::Off => self.cursor.at(ground).map(Pointing::Ground),
            minimap::Spot::OffMap => None,
            minimap::Spot::At(p) => Some(Pointing::Minimap(p)),
        }
    }
}

/// The organization with the living unit nearest `point`, of the units and
/// organizations `taking` takes, if one's within `reach`.
pub(crate) fn nearest_organization(
    sim: &World,
    point: [f32; 2],
    reach: f32,
    taking: impl Fn(usize, usize) -> bool,
) -> Option<usize> {
    nearest(
        (sim.units.iter().enumerate())
            .filter(|&(i, u)| u.alive() && taking(i, u.organization))
            .map(|(_, u)| (u.organization, u.position)),
        point,
        reach,
    )
}

pub(crate) fn nearest(
    units: impl Iterator<Item = (usize, [f32; 2])>,
    point: [f32; 2],
    reach: f32,
) -> Option<usize> {
    let near = |p: [f32; 2]| (p[0] - point[0]).hypot(p[1] - point[1]);
    units
        .map(|(r, p)| (r, near(p)))
        .filter(|(_, d)| *d < reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(r, _)| r)
}

/// The point on the ground under the window's cursor, in world units.
/// Finds what the cursor is over: the organization or HQ whose banner it's on,
/// else the organization of the nearest unit within reach of the ground it
/// points at, else the building standing there; nothing while it's on the
/// minimap or the interface's panels, which cover the map.
#[allow(clippy::too_many_arguments)]
pub(crate) fn focus(
    cursor: GroundCursor,
    banners: Query<banners::Pointed<banners::Banner>>,
    hq_banners: Query<banners::Pointed<banners::HqBanner>>,
    minimap: Query<&RelativeCursorPosition, With<minimap::MinimapView>>,
    panels: ui::Panels,
    loaded: Res<Loaded>,
    sim: Res<Sim>,
    local: Res<crate::Local>,
    scenery: Res<banners::Scenery>,
    fog: Res<fog::Fog>,
    (flights, placed): (
        Res<Flights>,
        Query<(&GlobalTransform, &InheritedVisibility)>,
    ),
    named: Option<Res<Named>>,
    mut focus: ResMut<Focus>,
) {
    const REACH: f32 = 2.0;
    // Beside the view, where it's cut narrower than the window, a banner
    // at its edge reaches out of sight.
    let at = (cursor.windows.single().ok()).and_then(Window::cursor_position);
    let beside = at
        .zip(cursor.cameras.single().ok())
        .is_some_and(|(at, (c, ..))| c.logical_viewport_rect().is_some_and(|r| !r.contains(at)));
    if !minimap::pointer_away(minimap) || panels.under_cursor() || beside {
        focus.set_if_neq(Focus::Nothing);
        return;
    }
    // Named by the driver, the cursor is on that thing; on the ground, it
    // takes a flare within reach of the point, as a flare has no id to name.
    let named = (named.and_then(|n| n.0)).filter(|_| cursor.driven());
    if let Some(named) = named.filter(|&n| n != Focus::Nothing) {
        let seen = pickable(&sim.0, &fog, &scenery, local.0, named);
        focus.set_if_neq(if seen { named } else { Focus::Nothing });
        return;
    }
    // An HQ's banner may outlast it by a frame.
    let flying = |found: &Focus| match *found {
        Focus::Building(b) => !sim.0.buildings[b].gone() && sim.0.hq_of(b).is_some(),
        _ => true,
    };
    // A flare stands over what it's on, so it's met first.
    let ray = cursor.ray();
    if let Some(id) = ray.and_then(|r| crate::flares::under(&sim.0, &loaded.map.ground, local.0, r))
    {
        focus.set_if_neq(Focus::Flare(id));
        return;
    }
    // Up in the air, a plane is in front of any banner.
    let planes = flights.planes_shown(&sim.0, &placed);
    if let Some(r) = ray.and_then(|ray| plane_under(&planes, ray)) {
        focus.set_if_neq(Focus::Organization(r));
        return;
    }
    let banner = banners::under_cursor(at, &banners, &hq_banners).filter(flying);
    if let Some(found) = banner.filter(|_| named.is_none()) {
        focus.set_if_neq(found);
        return;
    }
    let Some(point) = cursor.at(&loaded.map.ground) else {
        focus.set_if_neq(Focus::Nothing);
        return;
    };
    // Put on the map by the driver, the cursor takes a flare within reach
    // of the point.
    let flare = match ray {
        Some(_) => None,
        None => (sim.0.flares.iter())
            .filter(|f| local.0.is_none_or(|p| sim.0.sees_flare(p, f)))
            .map(|f| (f.id, sim.0.flare_position(f)))
            .map(|(id, [x, y])| (id, (x - point[0]).hypot(y - point[1])))
            .filter(|&(_, d)| d < crate::flares::REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id),
    };
    if let Some(id) = flare {
        focus.set_if_neq(Focus::Flare(id));
        return;
    }
    if named.is_some() {
        focus.set_if_neq(Focus::Nothing);
        return;
    }
    let unit = nearest(
        (sim.0.units.iter().enumerate())
            .filter(|&(u, unit)| unit.alive() && fog.shows_unit(u))
            .filter(|(_, unit)| !scenery.unpickable(&sim.0, unit.organization))
            // A plane is picked where it's drawn, up in the air, not at the
            // ground under it; with no ray to find it by, it is.
            .filter(|(_, unit)| ray.is_none() || !sim.0.flown(unit.organization))
            .map(|(_, unit)| (unit.organization, unit.position)),
        point,
        REACH,
    );
    let building = || {
        sim.0.buildings.iter().enumerate().position(|(i, b)| {
            !b.gone()
                && fog.building(i) == fog::Look::Shown
                && b.obstacle
                    .as_ref()
                    .is_some_and(|o| o.distance(point) == 0.0)
        })
    };
    // Nor can it point at a banner: a regiment's centre, where the driver
    // lists it, stands in for one.
    let unit = unit.or_else(|| {
        ray.is_none().then(|| {
            nearest(
                (0..sim.0.organizations.len())
                    .filter(|&r| !sim.0.destroyed(r) && fog.shows_organization(&sim.0, r))
                    .filter(|&r| !scenery.unpickable(&sim.0, r))
                    .map(|r| (r, sim.0.centre(r))),
                point,
                REACH,
            )
        })?
    });
    let found = match unit {
        Some(r) => Focus::Organization(r),
        None => building().map_or(Focus::Nothing, Focus::Building),
    };
    focus.set_if_neq(found);
}

/// Whether the player could point at `focus`: what's in sight of it, or
/// the ground.
pub(crate) fn pickable(
    sim: &World,
    fog: &fog::Fog,
    scenery: &banners::Scenery,
    player: Option<u32>,
    focus: Focus,
) -> bool {
    match focus {
        Focus::Nothing => true,
        Focus::Organization(r) => {
            !sim.destroyed(r) && fog.shows_organization(sim, r) && !scenery.unpickable(sim, r)
        }
        Focus::Building(b) => !sim.buildings[b].gone() && fog.building(b) == fog::Look::Shown,
        Focus::Flare(id) => sim
            .flares
            .iter()
            .any(|f| f.id == id && player.is_none_or(|p| sim.sees_flare(p, f))),
    }
}

/// The organization of the nearest of `planes`, each with where it's
/// drawn and how far round that its picture reaches, that `ray` passes
/// through ([deliveries#plane-picked-in-the-air]).
///
/// [deliveries#plane-picked-in-the-air]: ../../../docs/spec/deliveries.toml
pub(crate) fn plane_under(planes: &[(usize, Vec3, f32)], ray: Ray3d) -> Option<usize> {
    (planes.iter())
        .filter_map(|&(r, at, reach)| {
            let along = (at - ray.origin).dot(*ray.direction);
            let off = (ray.get_point(along) - at).length();
            (along > 0.0 && off <= reach).then_some((r, along))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(r, _)| r)
}

/// Lets go of what the cursor was over while a scripted scene or the
/// letterbox takes the player's input: [`focus`] doesn't run then, and the
/// player can't point at anything, so nothing stays bracketed or ringed.
pub(crate) fn unfocus(mut focus: ResMut<Focus>) {
    focus.set_if_neq(Focus::Nothing);
}

/// Where a ray from the camera first meets the ground or the water over
/// it, in world units: what floats is drawn on the water, not the seabed.
fn pick_ground(ground: &Ground, ray: Ray3d) -> Option<[f32; 2]> {
    let above = |p: Vec3| {
        let [x, y] = map_point(p);
        p.y - ground.float_at([x, y])
    };
    let step = 0.5;
    let mut t = 0.0;
    let mut was = ray.origin;
    let limit = ground.size() * 4.0;
    while t < limit {
        t += step;
        let p = ray.get_point(t);
        if above(p) <= 0.0 {
            // Halve the step down to where it crossed.
            let (mut a, mut b) = (was, p);
            for _ in 0..16 {
                let mid = (a + b) / 2.0;
                if above(mid) > 0.0 { a = mid } else { b = mid }
            }
            let size = ground.size();
            let [x, y] = map_point(b);
            return ((0.0..=size).contains(&x) && (0.0..=size).contains(&y)).then_some([x, y]);
        }
        was = p;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_driven_cursor_on_the_minimap_is_over_what_is_drawn_there() {
        let mut world = bevy::ecs::world::World::new();
        let node = |size: f32, x: f32| {
            let node = ComputedNode {
                size: Vec2::splat(size),
                ..default()
            };
            let at = UiGlobalTransform::from_translation(Vec2::new(x, 100.0));
            (
                node,
                at,
                InheritedVisibility::VISIBLE,
                RelativeCursorPosition::default(),
            )
        };
        let minimap = world.spawn((node(100.0, 100.0), minimap::MinimapView)).id();
        let over = world.spawn(node(20.0, 125.0)).id();
        let away = world.spawn(node(20.0, 300.0)).id();
        world.insert_resource(OnMinimap(Some(Vec2::new(0.25, 0.0))));
        world.run_system_cached(hold_on_minimap).unwrap();
        let cursor =
            |world: &bevy::ecs::world::World, e| *world.get::<RelativeCursorPosition>(e).unwrap();
        assert!(cursor(&world, minimap).cursor_over);
        assert_eq!(
            cursor(&world, minimap).normalized,
            Some(Vec2::new(0.25, 0.0))
        );
        assert!(cursor(&world, over).cursor_over, "drawn at the same point");
        assert!(!cursor(&world, away).cursor_over);
        world
            .entity_mut(minimap)
            .insert(InheritedVisibility::HIDDEN);
        world.run_system_cached(hold_on_minimap).unwrap();
        assert!(!cursor(&world, over).cursor_over, "no minimap to be on");
        // Taken off the minimap, a hidden one isn't left with it.
        world
            .entity_mut(minimap)
            .insert(InheritedVisibility::VISIBLE);
        world.run_system_cached(hold_on_minimap).unwrap();
        world
            .entity_mut(minimap)
            .insert(InheritedVisibility::HIDDEN);
        world.resource_mut::<OnMinimap>().0 = None;
        world.run_system_cached(hold_on_minimap).unwrap();
        assert!(!cursor(&world, minimap).cursor_over, "let go of");
    }

    #[test]
    fn a_ray_over_the_sea_meets_its_surface() {
        let sea = Ground::sea(vec![1.0; 81], 5.0);
        let middle = sea.size() / 2.0;
        // Slanting down from above the middle, toward +x.
        let from = tgrender::space::world(middle, middle, 6.0);
        let toward = tgrender::space::world(1.0, 0.0, -1.0).normalize();
        let ray = Ray3d::new(from, Dir3::new(toward).unwrap());
        let [x, _] = pick_ground(&sea, ray).unwrap();
        let drop = 6.0 - sea.float_at([middle, middle]);
        assert!((x - (middle + drop)).abs() < 0.1, "{x}");
    }

    #[test]
    fn the_nearest_unit_within_reach_is_pointed_at() {
        let units = || [(0, [0.0, 0.0]), (1, [3.0, 0.0]), (2, [1.5, 0.0])].into_iter();
        assert_eq!(nearest(units(), [2.0, 0.0], 1.0), Some(2));
        assert_eq!(nearest(units(), [2.9, 0.0], 1.0), Some(1));
        assert_eq!(nearest(units(), [0.0, 5.0], 1.0), None);
    }

    #[test]
    fn a_plane_is_pointed_at_where_its_drawn_not_over_the_ground_under_it() {
        // `deliveries#plane-picked-in-the-air`
        let down = |x: f32| Ray3d::new(Vec3::new(x, 50.0, 0.0), Dir3::NEG_Y);
        let planes = [(4, Vec3::new(0.0, 20.0, 0.0), 2.0)];
        assert_eq!(plane_under(&planes, down(1.5)), Some(4));
        assert_eq!(plane_under(&planes, down(2.5)), None);
        // Slanting past it to the ground under it misses it.
        let toward = Vec3::new(10.0, -50.0, 0.0).normalize();
        let slant = Ray3d::new(Vec3::new(-10.0, 50.0, 0.0), Dir3::new(toward).unwrap());
        assert_eq!(plane_under(&planes, slant), None);
        // The nearer of two in line is met first, and one behind the
        // camera never.
        let nearer = [
            (4, Vec3::new(0.0, 20.0, 0.0), 2.0),
            (5, Vec3::new(0.0, 30.0, 0.0), 2.0),
        ];
        assert_eq!(plane_under(&nearer, down(0.0)), Some(5));
        let behind = [(6, Vec3::new(0.0, 60.0, 0.0), 2.0)];
        assert_eq!(plane_under(&behind, down(0.0)), None);
    }
}
