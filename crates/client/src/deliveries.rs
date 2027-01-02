//! The aircraft bringing organizations in, flying over the map or diving
//! to the ground shot down, and what they've dropped coming down under
//! its parachute; and the aircraft airfields send out.

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;
use data::Footing;
use render::MapAssets;
use render::models::{ModelAssets, ModelClock, Models, pose};
use sim::{Attitude, Descent, Moved, Seen, Stage};
use tgck::map::Thing;

use crate::views::thing_at;
use crate::{Drawn, Loaded, Local, Screen, Sim, fog};

/// What's drawn of the sim's deliveries: each one's aircraft, by its
/// index, and the falling model of each unit coming down, by its index.
#[derive(Resource, Default)]
pub struct Flights {
    /// `None` for one with no model to draw.
    planes: HashMap<usize, Option<Entity>>,
    falling: HashMap<usize, Option<Entity>>,
    /// The falling model of each building coming down, by its index.
    crates: HashMap<usize, Option<Entity>>,
    /// Each airfield's plane out, by its sortie's index.
    sorties: HashMap<usize, Option<Entity>>,
    /// How far each plane is drawn banked, left wing down.
    banks: HashMap<Entity, f32>,
    /// The scale each of those is drawn at in full.
    full_size: HashMap<Entity, Vec3>,
    /// The radius of each delivery's plane's model, as modelled.
    radii: HashMap<Entity, f32>,
    /// How many of the sim's deliveries, from the first, are over: gone,
    /// with all they brought on the ground.
    over: usize,
}

impl Flights {
    /// The model the unit at `u` is drawn as instead of its own, if it's
    /// one: the aircraft it flies as, or what it falls on.
    pub(crate) fn model_of(&self, sim: &sim::World, u: usize) -> Option<Entity> {
        let planes = |by: &HashMap<usize, Option<Entity>>, of: &dyn Fn(usize) -> bool| {
            by.iter().find(|&(&i, _)| of(i)).and_then(|(_, e)| *e)
        };
        let flying = |d: usize| sim.deliveries.get(d).is_some_and(|d| d.plane == Some(u));
        let sortie = |s: usize| sim.sorties.get(s).is_some_and(|s| s.plane == Some(u));
        (self.falling.get(&u).copied().flatten())
            .or_else(|| planes(&self.planes, &flying))
            .or_else(|| planes(&self.sorties, &sortie))
    }

    /// Each delivery's plane in the air and shown, as the organization it
    /// flies as, with where it's drawn and how far round that its picture
    /// reaches, for picking it where it's drawn
    /// ([deliveries#plane-picked-in-the-air]).
    ///
    /// [deliveries#plane-picked-in-the-air]: ../../../docs/spec/deliveries.toml
    pub(crate) fn planes_shown(
        &self,
        sim: &sim::World,
        placed: &Query<(&GlobalTransform, &InheritedVisibility)>,
    ) -> Vec<(usize, Vec3, f32)> {
        let flying = |d: usize| {
            let delivery = sim.deliveries.get(d)?;
            let u = delivery.plane?;
            (delivery.left.is_none() && delivery.down.is_none() && sim.units[u].alive())
                .then_some(sim.units[u].organization)
        };
        (self.planes.iter())
            .filter_map(|(&d, &e)| {
                let (r, e) = flying(d).zip(e)?;
                let (at, shown) = placed.get(e).ok()?;
                let radius = self.radii.get(&e).copied().unwrap_or(1.0);
                let reach = radius * at.scale().max_element();
                shown.get().then(|| (r, at.translation(), reach))
            })
            .collect()
    }
}

/// Whether the organization at `r` is the plane a delivery flies.
pub(crate) fn delivery_plane(sim: &sim::World, r: usize) -> bool {
    let flies = |d: &sim::Delivery| d.plane.is_some_and(|u| sim.units[u].organization == r);
    sim.flown(r) && sim.deliveries.iter().any(flies)
}

/// Draws each aircraft where it flies, until it leaves the map, and each
/// unit it's dropped where it's fallen to, until it lands.
#[allow(clippy::too_many_arguments)]
pub fn show(
    mut commands: Commands,
    sim: Res<Sim>,
    loaded: Res<Loaded>,
    local: Res<Local>,
    fog: Res<fog::Fog>,
    fixed: Res<Time<Fixed>>,
    mut drawn: ResMut<Drawn>,
    mut assets: MapAssets,
    mut flights: ResMut<Flights>,
    mut placed: Query<(&mut Transform, &mut Visibility)>,
    time: Res<Time>,
    mut sounds: ResMut<crate::sound::Sounds>,
) {
    let map = &loaded.map;
    let ground = &map.ground;
    let t = fixed.overstep_fraction();
    let flights = &mut *flights;
    // A side sees its own and its allies' wherever they are.
    let friends = local.0.map(|p| sim.0.sharing_sight(p));
    let seen = |owner: u32, at: [f32; 2]| {
        let ours = friends.as_ref().is_none_or(|f| f.contains(&owner));
        crate::ui::visible(ours || fog.at(at) == Seen::Visible)
    };
    let full_size = &mut flights.full_size;
    let radii = &mut flights.radii;
    let banks = &mut flights.banks;
    let dt = time.delta_secs();
    // `size` is of the size it was first drawn at.
    let mut place = |e: Entity, at: Vec3, turned: Quat, shown: Visibility, size: f32| {
        if let Ok((mut transform, mut visibility)) = placed.get_mut(e) {
            (transform.translation, transform.rotation) = (at, turned);
            visibility.set_if_neq(shown);
            if size != 1.0 || full_size.contains_key(&e) {
                let full = *full_size.entry(e).or_insert(transform.scale);
                transform.scale = full * size;
            }
        }
    };
    let stands = |id, template: &str, at, facing| {
        thing_at(ground, Footing::Ground, id, template, at, facing)
    };
    let done = |d: &sim::Delivery| {
        (d.left.is_some() || d.down.is_some())
            && d.organization()
                .is_none_or(|r| !sim.0.organizations[r].arriving)
            && d.building()
                .is_none_or(|b| sim.0.buildings[b].descent.is_none())
    };
    let mut forgotten = Vec::new();
    for (d, delivery) in sim.0.deliveries.iter().enumerate().skip(flights.over) {
        // Down, its unit's remains are drawn instead.
        if delivery.left.is_some() || delivery.down.is_some() {
            forgotten.extend(take_down(&mut commands, &mut flights.planes, d));
        } else {
            let at = delivery.drawn_at(t);
            let height = drawn_altitude(&delivery.attitude, t);
            let new = !flights.planes.contains_key(&d);
            if new {
                let [x, y] = at;
                let heard = crate::sound::Spot::At([x, y, height]);
                sounds.cue(
                    &time,
                    delivery.template.as_str(),
                    |a| &a.created,
                    heard,
                    delivery.owner,
                );
            }
            let plane = *flights.planes.entry(d).or_insert_with(|| {
                let thing = stands(delivery.id, delivery.template.as_str(), at, delivery.facing);
                spawn_model(
                    &mut commands,
                    &mut drawn.0,
                    &mut assets,
                    &thing,
                    |m, c, a, t| m.spawn_unit(c, a, t, delivery.owner),
                )
            });
            if let Some(e) = plane.filter(|_| new) {
                let thing = stands(delivery.id, delivery.template.as_str(), at, delivery.facing);
                let path = drawn.0.model_path(&thing, None).map(str::to_string);
                radii.insert(e, path.map_or(1.0, |p| drawn.0.radius(&p)));
            }
            if let Some(e) = plane {
                let plane = sim.0.aircraft(&delivery.template);
                let flying = Flying {
                    attitude: &delivery.attitude,
                    dive: delivery.falling().then(|| delivery.dive()),
                    altitude: height,
                    plane: &plane,
                    step: sim.0.step(),
                };
                let bank = banks.entry(e).or_default();
                let (over, turned) = flying.pose(ground, at, delivery.facing, bank, dt, t);
                place(e, over, turned, seen(delivery.owner, at), 1.0);
            }
        }
        if let Some(b) = delivery.building() {
            let building = &sim.0.buildings[b];
            // Destroyed or not, it comes down.
            let Some(descent) = building.descent else {
                take_down(&mut commands, &mut flights.crates, b);
                continue;
            };
            let at = descent.over(t);
            let clock = falling_clock(&sim, &descent, t);
            let falling = *flights.crates.entry(b).or_insert_with(|| {
                let thing = stands(building.id, building.template.as_str(), at, building.facing);
                spawn_model(
                    &mut commands,
                    &mut drawn.0,
                    &mut assets,
                    &thing,
                    |m, c, a, t| m.spawn_falling(c, a, t, delivery.owner, clock),
                )
            });
            let (mut over, turned) = pose(ground, at, building.facing, None, Footing::Ground);
            over.y = falling_height(ground, &descent, delivery.level, t);
            if let Some(e) = falling {
                place(e, over, turned, seen(delivery.owner, at), 1.0);
            }
        }
        let Some(r) = delivery.organization() else {
            continue;
        };
        for &u in &sim.0.organizations[r].units {
            let unit = &sim.0.units[u];
            let Some(descent) = unit.descent else {
                take_down(&mut commands, &mut flights.falling, u);
                continue;
            };
            let at = unit.drawn_at(t);
            let clock = falling_clock(&sim, &descent, t);
            let falling = *flights.falling.entry(u).or_insert_with(|| {
                let thing = stands(unit.id, unit.template.as_str(), at, unit.facing);
                spawn_model(
                    &mut commands,
                    &mut drawn.0,
                    &mut assets,
                    &thing,
                    |m, c, a, t| m.spawn_falling(c, a, t, delivery.owner, clock),
                )
            });
            let (mut over, turned) = pose(ground, at, unit.facing, None, Footing::Ground);
            over.y = falling_height(ground, &descent, delivery.level, t);
            if let Some(e) = falling {
                place(e, over, turned, seen(delivery.owner, at), 1.0);
            }
        }
    }
    // Those over, from the first, are passed over from here on.
    let rest = sim.0.deliveries.iter().skip(flights.over);
    flights.over += rest.take_while(|d| done(d)).count();
    for (s, sortie) in sim.0.sorties.iter().enumerate() {
        let Some(u) = sortie.plane.filter(|_| !sortie.stage.over()) else {
            forgotten.extend(take_down(&mut commands, &mut flights.sorties, s));
            continue;
        };
        let unit = &sim.0.units[u];
        let at = unit.drawn_at(t);
        let height = drawn_altitude(&sortie.attitude, t);
        // Its engines start up as it appears at the hangar, each sortie;
        // one first seen already off on its job started them long since.
        let appearing = matches!(sortie.stage, Stage::Waiting | Stage::TakingOff);
        if appearing && !flights.sorties.contains_key(&s) {
            let [x, y] = at;
            let heard = crate::sound::Spot::At([x, y, height]);
            sounds.cue(
                &time,
                unit.template.as_str(),
                |a| &a.created,
                heard,
                sortie.owner,
            );
        }
        let plane = *flights.sorties.entry(s).or_insert_with(|| {
            let thing = stands(unit.id, unit.template.as_str(), at, unit.facing);
            spawn_model(
                &mut commands,
                &mut drawn.0,
                &mut assets,
                &thing,
                |m, c, a, t| m.spawn_unit(c, a, t, sortie.owner),
            )
        });
        if let Some(e) = plane {
            let plane = sim.0.aircraft(&sortie.template);
            let flying = Flying {
                attitude: &sortie.attitude,
                dive: matches!(sortie.stage, Stage::Falling).then(|| sim.0.sortie_dive(s)),
                altitude: height,
                plane: &plane,
                step: sim.0.step(),
            };
            let bank = banks.entry(e).or_default();
            let (over, turned) = flying.pose(ground, at, unit.facing, bank, dt, t);
            // Smaller near the ground.
            let size = sim.0.flight_scale(s);
            place(e, over, turned, seen(sortie.owner, at), size);
        }
    }
    for e in forgotten {
        flights.full_size.remove(&e);
        flights.banks.remove(&e);
        flights.radii.remove(&e);
    }
}

/// A plane in the air, as it's drawn.
struct Flying<'a> {
    attitude: &'a Attitude,
    /// How steeply it's diving, shot down.
    dive: Option<f32>,
    /// How high it's drawn, over the level the map's heights are from.
    altitude: f32,
    plane: &'a data::Aircraft,
    /// The game seconds of the step its attitude turned over.
    step: f32,
}

impl Flying<'_> {
    /// Where it's drawn at `at` and how it's turned, a fraction `t` of a
    /// tick on: shot down, nose down along `facing` as steeply as it's
    /// diving; otherwise pointing its nose along its path and banking
    /// into its turns, its `bank` eased on over a frame of `dt` seconds.
    fn pose(
        &self,
        ground: &map::Ground,
        at: [f32; 2],
        facing: [f32; 2],
        bank: &mut f32,
        dt: f32,
        t: f32,
    ) -> (Vec3, Quat) {
        if let Some(dive) = self.dive {
            let (mut over, turned) = pose(ground, at, facing, None, Footing::Ground);
            over.y = self.altitude;
            return (over, nose_down(facing, dive) * turned);
        }
        let nose = drawn_nose(self.attitude, t);
        let (mut over, turned) = pose(ground, at, [nose[0], nose[1]], None, Footing::Ground);
        // From the drawn ground under it, over water the bed.
        let above = self.altitude - over.y;
        *bank = banked(*bank, self.attitude.nose, self.step, above, self.plane, dt);
        over.y = self.altitude;
        (over, attitude(nose, *bank) * turned)
    }
}

/// The way a plane's nose is drawn pointing, a fraction `t` of a tick on:
/// turning evenly from the last tick's to this one's.
fn drawn_nose(attitude: &Attitude, t: f32) -> [f32; 3] {
    let [from, to] = attitude.nose.map(Vec3::from);
    from.lerp(to, t).try_normalize().unwrap_or(to).to_array()
}

/// How high a plane is drawn, a fraction `t` of a tick on.
fn drawn_altitude(attitude: &Attitude, t: f32) -> f32 {
    let [from, to] = attitude.altitude;
    from + (to - from) * t
}

/// Heading turns slower than this in a step count as none.
const STILL: f32 = 0.1;

/// Most a plane banks, in radians.
const MOST_BANK: f32 = FRAC_PI_2;

/// A plane's bank, eased on from `bank` over a frame of `dt` seconds of
/// game time towards what its turning from the last step's `nose` to this
/// one's, `step` seconds on, asks, and less the nearer it is to the drawn
/// ground, `height` above it.
fn banked(
    bank: f32,
    nose: [[f32; 3]; 2],
    step: f32,
    height: f32,
    plane: &data::Aircraft,
    dt: f32,
) -> f32 {
    // Paused, it holds its bank.
    if dt <= 0.0 {
        return bank;
    }
    let [from, to] = nose.map(|n| Vec2::new(n[0], n[1]));
    let turn = from.angle_to(to);
    let turn = if turn.is_finite() && turn.abs() >= STILL.to_radians() {
        turn
    } else {
        0.0
    };
    let want = (plane.bank_factor * 0.2 * turn / step).clamp(-MOST_BANK, MOST_BANK);
    let eased = bank + (want - bank) * (1.0 - 0.5f32.powf(dt / 2.0));
    let low = match plane.height > 0.0 {
        true => ((height - plane.taxi_height) / plane.height).clamp(0.0, 1.0),
        false => 0.0,
    };
    eased * low
}

/// The turn that pitches a plane level and facing across the map along
/// `nose` to point along it, then banks it `bank` radians, its left wing
/// down for more than 0.
fn attitude(nose: [f32; 3], bank: f32) -> Quat {
    let [x, y, z] = nose;
    let across = Vec2::new(x, y).length();
    let pitched = match across > 1e-6 {
        true => nose_down([x, y], -z / across),
        // Straight up or down, it keeps its heading and doesn't pitch.
        false => Quat::IDENTITY,
    };
    let forward = render::space::world(x, y, z).normalize_or_zero();
    let left = render::space::world(-y, x, 0.0);
    // About the way it points, turning its top towards its left.
    let axis = forward * Vec3::Y.cross(left).dot(forward).signum();
    Quat::from_axis_angle(axis, bank) * pitched
}

/// The turn that pitches what's heading `facing` nose down as steeply as
/// `dive`, how far it sinks for each unit it goes along the ground:
/// turning the way it's heading back about this axis takes it down towards
/// the ground.
pub(crate) fn nose_down(facing: [f32; 2], dive: f32) -> Quat {
    let [fx, fy] = facing;
    let axis = render::space::world(fx, fy, 0.0).cross(Vec3::Y);
    Quat::from_axis_angle(axis.normalize_or_zero(), -dive.atan())
}

/// Draws `thing` as `spawn` does, for as long as the match lasts; `None`
/// where it has no model to draw.
pub(crate) fn spawn_model(
    commands: &mut Commands,
    models: &mut Models,
    assets: &mut MapAssets,
    thing: &Thing,
    spawn: impl FnOnce(&mut Models, &mut Commands, &mut ModelAssets, &Thing) -> Option<Entity>,
) -> Option<Entity> {
    let e = spawn(models, commands, &mut assets.models(), thing)?;
    commands.entity(e).insert(DespawnOnExit(Screen::Match));
    Some(e)
}

/// Takes away what's drawn under `key`, giving what was despawned.
fn take_down(
    commands: &mut Commands,
    drawn: &mut HashMap<usize, Option<Entity>>,
    key: usize,
) -> Option<Entity> {
    let e = drawn.remove(&key).flatten()?;
    commands.entity(e).despawn();
    Some(e)
}

/// How high the unit at `u` is while it's in the air, a fraction `t` of a
/// tick on: as the aircraft it flies as, or falling under its parachute;
/// `None` for one on the ground.
pub(crate) fn height_aloft(
    sim: &sim::World,
    ground: &map::Ground,
    u: usize,
    t: f32,
) -> Option<f32> {
    let unit = &sim.units[u];
    let flying = |s: &&sim::Sortie| s.plane == Some(u) && !s.stage.over();
    if let Some(sortie) = sim.sorties.iter().find(flying) {
        return Some(drawn_altitude(&sortie.attitude, t));
    }
    let bringing = |d: &&sim::Delivery| d.plane == Some(u) && d.left.is_none();
    if let Some(d) = sim.deliveries.iter().find(bringing).filter(|_| unit.aloft) {
        return Some(drawn_altitude(&d.attitude, t));
    }
    let descent = unit.descent?;
    let dropped = |d: &&sim::Delivery| d.organization() == Some(unit.organization);
    let delivery = sim.deliveries.iter().find(dropped)?;
    Some(falling_height(ground, &descent, delivery.level, t))
}

/// The clock of the model drawn for what's falling, a fraction `t` of a tick
/// on: made as it was let go, however long ago that was, as in a game loaded
/// while it fell. Its death, if it's killed on the way down, changes nothing:
/// its clips are off as it falls ([deliveries#parachute-opens]).
///
/// [deliveries#parachute-opens]: ../../../docs/spec/deliveries.toml
fn falling_clock(sim: &Sim, descent: &Descent, t: f32) -> ModelClock {
    let now = sim.time_at(t);
    ModelClock {
        made: now - sim.0.falling_for(descent, t),
        now,
        ..default()
    }
}

/// How high what's dropped is drawn, a fraction `t` of a tick on: from where
/// it was let go, `dropped_from` over `base`, however high the ground is
/// there, down to the ground where it lands.
fn falling_height(ground: &map::Ground, descent: &Descent, base: f32, t: f32) -> f32 {
    let lands = ground.stand_at(Footing::Ground, descent.lands());
    let let_go = base + descent.dropped_from();
    lands + (let_go - lands) * descent.left(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::TICK;

    #[test]
    fn a_plane_banks_into_its_turns_easing_there_and_less_low_down() {
        // `airfields#plane-bank`
        let plane = data::Aircraft {
            height: 15.0,
            taxi_height: 1.0,
            taxi_speed: 3.0,
            taxi_scale: 0.4,
            turn_radius: 8.0,
            bank_factor: 5.0,
        };
        let turn = 0.05f32;
        let left = [[1.0, 0.0, 0.0], [turn.cos(), turn.sin(), 0.0]];
        let want = 5.0 * 0.2 * turn / TICK;
        // Half the gap closed in 2 seconds, high up.
        let bank = banked(0.0, left, TICK, 100.0, &plane, 2.0);
        assert!((bank - want / 2.0).abs() < 1e-4, "{bank}");
        // The other way to the right, and not at all on the runway.
        let right = [left[1], left[0]];
        assert!(banked(0.0, right, TICK, 100.0, &plane, 2.0) < 0.0);
        assert_eq!(banked(0.5, left, TICK, 1.0, &plane, 0.1), 0.0);
        assert_eq!(banked(0.5, left, TICK, 1.0, &plane, 0.0), 0.5);
        // Turning not at all, it eases back level.
        let straight = [[1.0, 0.0, 0.0]; 2];
        assert!((banked(0.4, straight, TICK, 100.0, &plane, 2.0) - 0.2).abs() < 1e-4);
    }

    #[test]
    fn a_plane_at_cruise_banks_fully_over_deep_water_but_little_over_land() {
        // `airfields#plane-bank`
        let plane = data::Aircraft {
            height: 17.0,
            taxi_height: 1.0,
            taxi_speed: 3.0,
            taxi_scale: 0.4,
            turn_radius: 18.0,
            bank_factor: 14.0,
        };
        // Its tightest turn: 7 ÷ 18 radians a second.
        let turn = 7.0 / 18.0 * TICK;
        let attitude = Attitude {
            altitude: [plane.height; 2],
            nose: [[1.0, 0.0, 0.0], [turn.cos(), turn.sin(), 0.0]],
        };
        let want = 14.0 * 0.2 * 7.0 / 18.0;
        // A minute at 60 frames a second, at cruise over the surface.
        let settled = |ground: &map::Ground| {
            let flying = Flying {
                attitude: &attitude,
                dive: None,
                altitude: plane.height,
                plane: &plane,
                step: TICK,
            };
            let mut bank = 0.0;
            for _ in 0..3600 {
                let (over, _) =
                    flying.pose(ground, [8.0, 8.0], [1.0, 0.0], &mut bank, 1.0 / 60.0, 0.0);
                assert_eq!(over.y, plane.height);
            }
            bank
        };
        let sea = map::Ground::sea(vec![0.0; 9], 30.0);
        let bank = settled(&sea);
        assert!(
            (bank - want).abs() < 0.01,
            "{} of {}",
            bank.to_degrees(),
            want.to_degrees()
        );
        let land = map::Ground::from_heights(vec![0.0; 9]);
        let bank = settled(&land).to_degrees();
        assert!((4.0..6.0).contains(&bank), "{bank}");
    }

    #[test]
    fn a_plane_banked_left_tips_its_left_wing_down_and_noses_up_climbing() {
        // `airfields#plane-bank`, `airfields#plane-attitude`
        let up = attitude([1.0, 0.0, 0.0], 0.3) * Vec3::Y;
        let left = render::space::world(0.0, 1.0, 0.0);
        assert!(up.dot(left) > 0.2, "{up}");
        let climbing = [0.8, 0.0, 0.6];
        let ahead = render::space::world(1.0, 0.0, 0.0);
        let turned = attitude(climbing, 0.0) * ahead;
        assert!(turned.y > 0.5, "{turned}");
    }

    #[test]
    fn a_unit_drawn_as_another_model_is_found_as_it() {
        let sim = crate::orders::testing::fresh();
        let mut world = World::new();
        let falling = world.spawn_empty().id();
        let mut flights = Flights::default();
        assert_eq!(flights.model_of(&sim, 0), None);
        flights.falling.insert(0, Some(falling));
        assert_eq!(flights.model_of(&sim, 0), Some(falling));
        assert_eq!(flights.model_of(&sim, 1), None);
        // One with no model to fall as is drawn as its own.
        flights.falling.insert(0, None);
        assert_eq!(flights.model_of(&sim, 0), None);
    }
}
