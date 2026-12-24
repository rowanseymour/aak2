//! Projectiles drawn in flight: each its own model, on a path of its own
//! over the flight time the sim gives it
//! ([combat](../../../../docs/spec/combat.toml#projectile-drawn-path)),
//! pointing the way it moves, and landing within its spread of where the
//! sim has it strike.

use std::collections::HashMap;

use bevy::prelude::*;
use tgdata::{FlightKind, Footing, Id};
use tgrender::MapObject;
use tgrender::Playing;
use tgrender::space::{map_point, world};
use tgsim::{Landing, Projectile, Target};

use crate::views::{BuildingView, UnitView, thing_at};
use crate::{Drawn, Loaded, Sim};

use super::Effects;

/// A projectile's model, which is no part of the map's scenery.
#[derive(Component)]
pub(crate) struct ProjectileView;

/// The object id a projectile's model is drawn under, which no object on
/// the map has.
const NO_OBJECT: u32 = u32::MAX;

/// What tells a projectile in flight from the others: who fired it, with
/// which weapon, when it lands and where.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Key {
    from: Option<Target>,
    weapon: Option<usize>,
    lands: u32,
    at: [u32; 2],
}

impl Key {
    fn of(p: &Projectile) -> Key {
        Key {
            from: p.from,
            weapon: p.weapon,
            lands: p.lands.to_bits(),
            at: p.at.map(f32::to_bits),
        }
    }

    fn landed(l: &Landing) -> Key {
        Key {
            from: l.from,
            weapon: l.weapon,
            lands: l.lands.to_bits(),
            at: l.at.map(f32::to_bits),
        }
    }
}

/// A projectile drawn in flight.
pub(super) struct Flying {
    /// Its model, if it has one to draw.
    model: Option<Entity>,
    kind: FlightKind,
    /// Where it set off from, in Bevy's space.
    from: Vec3,
    /// The game times it set off and lands at.
    left: f32,
    lands: f32,
    /// How far from where the sim has it land it's drawn landing, in the
    /// game's axes.
    offset: [f32; 3],
}

/// Where a projectile is drawn, `s` of the way through a flight of
/// `seconds` from `from` to `to`, both in Bevy's space, pulled down by
/// `gravity` if it's lobbed.
pub(super) fn along(
    kind: FlightKind,
    from: Vec3,
    to: Vec3,
    s: f32,
    seconds: f32,
    gravity: f32,
) -> Vec3 {
    let s = s.clamp(0.0, 1.0);
    let mut at = from.lerp(to, s);
    match kind {
        FlightKind::Straight => {}
        // Thrown up, so that it comes down on its end as time runs out.
        FlightKind::Lob => {
            let t = s * seconds;
            at.y += 0.5 * gravity * t * (seconds - t);
        }
        // Down from rest, ever faster, to reach the end's height in time.
        FlightKind::Bomb => at.y = from.y + (to.y - from.y) * s * s,
    }
    at
}

impl Effects {
    /// Where the projectile that's made `landing` is drawn landing: within
    /// its spread of where the sim has it strike.
    pub(super) fn drawn_landing(&self, landing: &Landing) -> [f32; 2] {
        match self.flying.get(&Key::landed(landing)) {
            Some(f) => [landing.at[0] + f.offset[0], landing.at[1] + f.offset[1]],
            None => landing.at,
        }
    }

    /// The offset from where it strikes that a projectile of `template`
    /// flying as `kind` is drawn landing at, drawn from the display's own
    /// numbers.
    fn spread(&mut self, template: Option<&Id>, kind: FlightKind) -> [f32; 3] {
        let spread = template.and_then(|t| self.spreads.get(t)).copied();
        let Some(spread) = spread.filter(|s| *s > 0.0) else {
            return [0.0; 3];
        };
        let mut within = || (self.rng.next() * 2.0 - 1.0) * spread;
        match kind {
            FlightKind::Bomb => [within(), within(), 0.0],
            FlightKind::Straight | FlightKind::Lob => [0.0, 0.0, within()],
        }
    }
}

/// Draws each of the sim's projectiles in flight where it is on its path,
/// and takes away those that have landed.
#[allow(clippy::too_many_arguments)]
pub(super) fn fly(
    mut commands: Commands,
    sim: Res<Sim>,
    loaded: Res<Loaded>,
    fixed: Res<Time<Fixed>>,
    fog: Res<crate::fog::Fog>,
    flights: Res<crate::deliveries::Flights>,
    mut effects: ResMut<Effects>,
    mut drawn: ResMut<Drawn>,
    mut assets: tgrender::MapAssets,
    units: Query<(Entity, &UnitView)>,
    (buildings, rigs): (Query<(Entity, &BuildingView)>, Query<&Playing>),
    mut things: Query<(&mut Transform, Option<&MapObject>)>,
    mut visibilities: Query<&mut Visibility>,
) {
    let sim = &sim.0;
    let ground = &loaded.map.ground;
    let t = fixed.overstep_fraction();
    // The game time things are drawn at: a fraction of the way from where
    // they were a step ago to where they are.
    let now = sim.time - sim.step() + t * sim.step();
    let mut views: HashMap<Target, Entity> = HashMap::new();
    for (e, v) in &units {
        let drawn = flights.model_of(sim, v.unit).unwrap_or(e);
        views.insert(Target::Unit(v.unit), drawn);
    }
    for (e, v) in &buildings {
        views.insert(Target::Building(v.building), e);
    }
    let effects = &mut *effects;
    let flying: HashMap<Key, &Projectile> = sim.flying.iter().map(|p| (Key::of(p), p)).collect();
    // Those landed are kept as long as their landings are, for their
    // effects to be placed by.
    let time = sim.time;
    effects.flying.retain(|k, f| {
        if !flying.contains_key(k)
            && let Some(e) = f.model.take()
        {
            commands.entity(e).despawn();
        }
        flying.contains_key(k) || f32::from_bits(k.lands) + tgsim::LANDINGS_KEPT > time
    });
    let mut moves = Vec::new();
    for (key, p) in flying {
        let root = |t: Target| {
            let e = views.get(&t)?;
            let (transform, object) = things.get(*e).ok()?;
            Some((*transform, object.map(|o| &o.0)))
        };
        let Some(f) = effects.flying.get(&key) else {
            let weapon = p.shot();
            let kind = weapon.flight.map_or(FlightKind::Straight, |f| f.kind);
            let from = match p.from.and_then(root) {
                Some((transform, object)) => {
                    let point = (weapon.spawn_point.as_ref())
                        .zip(object)
                        .and_then(|(id, o)| {
                            let name = effects.bones.get(id).map_or(id.as_str(), |n| n);
                            let rig = p.from.and_then(|t| rigs.get(*views.get(&t)?).ok());
                            if let Some(point) = rig.and_then(|r| r.point(name)) {
                                return Some(point);
                            }
                            let path = drawn.0.model_path(o, None)?.to_string();
                            drawn.0.point(&path, name)
                        });
                    match point {
                        Some(point) => transform.mul_transform(point).translation,
                        None => {
                            let [x, y, z] = weapon.spawn_position;
                            transform.translation + transform.rotation * world(x, y, z)
                        }
                    }
                }
                None => {
                    let [x, y] = p.set_off;
                    world(x, y, ground.height_at([x, y]))
                }
            };
            let offset = effects.spread(weapon.projectile.as_ref(), kind);
            let model = weapon.projectile.as_ref().and_then(|template| {
                let at = map_point(from);
                let thing = thing_at(
                    ground,
                    Footing::Ground,
                    NO_OBJECT,
                    template.as_str(),
                    at,
                    [0.0, -1.0],
                );
                let owner = p.from.map_or(p.by, |f| sim.owner(f));
                crate::deliveries::spawn_model(
                    &mut commands,
                    &mut drawn.0,
                    &mut assets,
                    &thing,
                    |m, c, a, t| m.spawn_object(c, a, t, Some(owner)),
                )
            });
            // Shown once it's placed on its path, from the next frame.
            if let Some(e) = model {
                commands
                    .entity(e)
                    .insert((ProjectileView, Visibility::Hidden));
            }
            let flying = Flying {
                model,
                kind,
                from,
                left: now.min(p.lands),
                lands: p.lands,
                offset,
            };
            effects.flying.insert(key, flying);
            continue;
        };
        let Some(e) = f.model else {
            continue;
        };
        // It ends on what it was fired at, as that stands now, or on the
        // ground.
        let [x, y] = p.at;
        let height = match p.target.and_then(|t| Some((t, root(t)?))) {
            Some((Target::Unit(u), _)) if sim.units[u].in_air() => {
                crate::deliveries::height_aloft(sim, ground, u, t)
            }
            Some((_, (transform, Some(object)))) => {
                let path = drawn.0.model_path(object, None).map(str::to_string);
                let top = path
                    .and_then(|p| drawn.0.extent(&p))
                    .map_or(0.0, |[_, top]| top);
                Some(transform.translation.y + effects.aim * top * transform.scale.y)
            }
            _ => None,
        };
        let height = height.unwrap_or_else(|| ground.height_at([x, y]));
        let [dx, dy, dz] = f.offset;
        let to = world(x + dx, y + dy, height + dz);
        let flight = f.lands - f.left;
        let seconds = flight.max(0.0);
        let s = match flight > 0.0 {
            true => (now - f.left) / flight,
            false => 1.0,
        };
        let path = |s: f32| along(f.kind, f.from, to, s, seconds, effects.gravity);
        let at = path(s);
        // Pointing the way it's moving, and at the end the way it came in.
        let step = 0.01;
        let ahead = s.clamp(0.0, 1.0 - step);
        let heading = (path(ahead + step) - path(ahead)).try_normalize();
        let seen = fog.at(map_point(at)) == tgsim::Seen::Visible;
        moves.push((e, at, heading, crate::ui::visible(seen)));
    }
    for (e, at, heading, shown) in moves {
        if let Ok((mut transform, _)) = things.get_mut(e) {
            transform.translation = at;
            if let Some(heading) = heading {
                transform.rotation = super::place::upright(heading);
            }
        }
        if let Ok(mut visibility) = visibilities.get_mut(e) {
            visibility.set_if_neq(shown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bombs_keep_pace_and_fall_ever_faster() {
        let (from, to) = (Vec3::new(0.0, 20.0, 0.0), Vec3::new(10.0, 0.0, 0.0));
        let at = |s| along(FlightKind::Bomb, from, to, s, 2.0, 49.05);
        // Even across the ground.
        assert_eq!(at(0.5).x, 5.0);
        // Down from rest: a quarter of the drop by halfway.
        assert_eq!(at(0.5).y, 15.0);
        assert_eq!(at(0.0), from);
        assert_eq!(at(1.0), to);
        // Past its end, it stays there.
        assert_eq!(at(1.5), to);
    }

    #[test]
    fn lobbed_shells_arc_to_their_end_and_others_fly_straight() {
        let (from, to) = (Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0));
        let lob = |s| along(FlightKind::Lob, from, to, s, 2.0, 49.05);
        // Highest halfway, at a half of g times a second squared.
        assert_eq!(lob(0.5).y, 0.5 * 49.05);
        assert_eq!(lob(1.0), to);
        let straight = along(FlightKind::Straight, from, to, 0.5, 2.0, 49.05);
        assert_eq!(straight, Vec3::new(5.0, 0.0, 0.0));
    }
}
