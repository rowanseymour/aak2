//! Where on a thing an effect goes, and which way it faces.

use std::collections::HashMap;

use bevy::prelude::*;
use tgdata::{Id, VfxTracer};
use tgmap::Ground;
use tgrender::models::Models;
use tgrender::space::{map_point, world};
use tgsim::Target;

use super::play::{Placed, edge, hit_height};
use super::{Aim, OnThing, Play, Source, Subject, tracers};

/// What placing an effect needs to know.
pub(super) struct Place<'a, 'b> {
    pub(super) placed: &'b dyn Fn(Subject) -> Option<Placed<'a>>,
    pub(super) ground: &'b Ground,
    pub(super) bones: &'b HashMap<Id, String>,
    /// How far up an attacker a hit lands.
    pub(super) aim: f32,
}

impl Place<'_, '_> {
    /// Where a command's effect goes, and for an attached one, what it
    /// follows and where on it; `None` if what it's on is gone, or it's
    /// attached to a point the model doesn't have.
    pub(super) fn spot(
        &self,
        play: &Play,
        models: &mut Models,
    ) -> Option<(Transform, Option<(Entity, OnThing)>)> {
        let Play {
            cue,
            source,
            target,
            landed,
            ..
        } = play;
        let at = cue.at.as_str();
        let offset = world(cue.translation[0], cue.translation[1], cue.translation[2]);
        let turn = Quat::from_rotation_arc(Vec3::Z, facing(cue.orientation));
        let on_ground = |[x, y]: [f32; 2]| {
            let mut t = Transform::from_translation(world(x, y, self.ground.height_at([x, y])));
            t.translation += offset;
            t.rotation = turn;
            t
        };
        let (attacker, own) = match *source {
            Source::Thing(t) => (Some(Subject::Thing(t)), Some(Subject::Thing(t))),
            Source::Projectile(t) => (t.map(Subject::Thing), None),
            Source::Scenery(e) => (None, Some(Subject::Scenery(e))),
            Source::Operation => (None, None),
        };
        match at {
            "MAP_CENTER" => {
                let c = self.ground.size() / 2.0;
                return Some((on_ground([c, c]), None));
            }
            // A projectile is where it landed, on its own.
            "SELF" | "SOURCE_GROUND" if own.is_none() => {
                return Some((on_ground((*landed)?), None));
            }
            // An operation's others are on the ground at its centre.
            _ if *source == Source::Operation => return Some((on_ground((*landed)?), None)),
            _ => {}
        }
        let subject = match at {
            "TARGET_THING" | "TARGET_GROUND" | "TARGET_HIT_POSITION" => {
                match on_target(at, (*target)?)? {
                    OnTarget::Thing(t) => Subject::Thing(t),
                    OnTarget::Ground(spot) => return Some((on_ground(spot), None)),
                }
            }
            "SOURCE_ABILITY_POSITION" => attacker?,
            _ => own?,
        };
        let thing = (self.placed)(subject)?;
        let here = map_point(thing.root.translation);
        match at {
            "SOURCE_GROUND" | "TARGET_GROUND" => Some((on_ground(here), None)),
            "TARGET_HIT_POSITION" => {
                let hit = self.hit(models, attacker, &thing)?;
                let mut t = Transform::from_translation(hit + offset);
                t.rotation = turn;
                Some((t, None))
            }
            "SOURCE_ABILITY_POSITION" => {
                let base = thing.root.translation.y;
                let weapons = thing.fighter.map_or(&[][..], |f| &f.weapons[..]);
                let weapon = weapons.get(play.weapon.unwrap_or(0));
                let turret = weapon.and_then(|w| w.turret_point.as_ref());
                if let Some(point) = turret.and_then(|id| self.point(models, &thing, id.as_str())) {
                    let on = OnThing {
                        node: None,
                        point,
                        offset,
                        turn,
                    };
                    return Some((on.place(&thing.root), None));
                }
                let on_thing = |at: Vec3| {
                    let at = thing.root.translation + thing.root.rotation * (at + offset);
                    Transform::from_translation(at).with_rotation(thing.root.rotation * turn)
                };
                match weapon {
                    Some(w) if w.projectile.is_some() => {
                        let [x, y, z] = w.spawn_position;
                        Some((on_thing(world(x, y, z)), None))
                    }
                    Some(_) => {
                        let ahead = thing.facing;
                        let reach = edge(thing.footprint, thing.facing, ahead);
                        let front = Vec2::from(here) + ahead * reach;
                        let height = thing.fighter.map_or(0.0, |f| f.attack_height);
                        let at = world(front.x, front.y, base + height);
                        let mut t = Transform::from_translation(at + offset);
                        t.rotation = turn;
                        Some((t, None))
                    }
                    None => Some((on_thing(Vec3::ZERO), None)),
                }
            }
            _ => {
                let point = match &cue.location {
                    Some(id) => match (self.point(models, &thing, id), cue.attached) {
                        (Some(p), _) => p,
                        // Detached, it plays as though it had no location.
                        (None, false) => Transform::IDENTITY,
                        (None, true) => return None,
                    },
                    None => Transform::IDENTITY,
                };
                let on = OnThing {
                    node: cue.location.as_deref().map(|id| self.node(id).to_string()),
                    point,
                    offset,
                    turn,
                };
                let transform = on.place(&thing.root);
                let attach = cue.attached.then_some((thing.anchor, on));
                Some((transform, attach))
            }
        }
    }

    /// Where a hit by `attacker` lands on `thing`, if it's living
    /// ([effects](../../../../docs/spec/effects.toml#target-hit-position)).
    fn hit(&self, models: &mut Models, attacker: Option<Subject>, thing: &Placed) -> Option<Vec3> {
        if !thing.living {
            return None;
        }
        let extent = |models: &mut Models, p: &Placed| {
            let path = models.model_path(p.thing, p.packing)?.to_string();
            let [bottom, top] = models.extent(&path)?;
            let scale = p.root.scale.y;
            Some([bottom * scale, top * scale])
        };
        let target_extent = extent(models, thing)?;
        let here = Vec2::from(map_point(thing.root.translation));
        let by = attacker.and_then(self.placed);
        let across = match &by {
            Some(a) => {
                let dir = -a.facing;
                here + dir * edge(thing.footprint, thing.facing, dir)
            }
            None => here,
        };
        let height = match by {
            Some(a) => hit_height(self.aim, extent(models, &a), target_extent),
            None => hit_height(self.aim, None, target_extent),
        };
        let base = thing.root.translation.y;
        Some(world(across.x, across.y, base + height))
    }

    /// Where a tracer `play` makes at `from` ends, if it was fired at
    /// anything ([effects](../../../../docs/spec/effects.toml#tracer-ends)).
    pub(super) fn tracer_end(
        &self,
        play: &Play,
        models: &mut Models,
        tracer: &VfxTracer,
        from: Vec3,
        random: impl FnMut() -> f32,
    ) -> Option<Vec3> {
        let [x, y, z] = play.aimed?;
        let aimed = world(x, y, z);
        let attacker = match play.source {
            Source::Thing(t) => Some(Subject::Thing(t)),
            Source::Projectile(t) => t.map(Subject::Thing),
            Source::Scenery(_) | Source::Operation => None,
        };
        if tracer.match_orientation {
            let source = attacker.and_then(self.placed)?;
            let heading = source.root.rotation * Vec3::Z;
            return Some(tracers::ahead(tracer, from, heading, aimed));
        }
        let hit = match play.target? {
            Aim::Thing(t) => (self.placed)(Subject::Thing(t))
                .and_then(|thing| self.hit(models, attacker, &thing)),
            Aim::Ground(_) => None,
        };
        Some(tracers::spread(tracer, hit.unwrap_or(aimed), random))
    }

    /// The model node a command's point `id` names.
    fn node<'i>(&'i self, id: &'i str) -> &'i str {
        self.bones.get(&Id::from(id)).map_or(id, |n| n)
    }

    /// Where the point a command names by `id` is in the model `thing` is
    /// drawn with now, as that's posed, if it has it
    /// ([effects](../../../../docs/spec/effects.toml#heading)).
    fn point(&self, models: &mut Models, thing: &Placed, id: &str) -> Option<Transform> {
        let name = self.node(id);
        if let Some(point) = thing.playing.and_then(|p| p.point(name)) {
            return Some(point);
        }
        let path = models.model_path(thing.thing, thing.packing)?.to_string();
        models.point(&path, name)
    }
}

/// Where a command played at the target end of an event goes.
#[derive(Debug, PartialEq)]
pub(super) enum OnTarget {
    Thing(Target),
    Ground([f32; 2]),
}

/// Where a command `at` the target end of an event aimed at `target`
/// goes, if it's made at all
/// ([effects](../../../../docs/spec/effects.toml#at-spot)).
pub(super) fn on_target(at: &str, target: Aim) -> Option<OnTarget> {
    match target {
        Aim::Thing(t) => Some(OnTarget::Thing(t)),
        // With no target thing, only the ground's left.
        Aim::Ground(spot) => (at == "TARGET_GROUND").then_some(OnTarget::Ground(spot)),
    }
}

/// The way a command's orientation, in the game's axes, points an effect:
/// the default, the -y its models face along, leaves it as it is.
pub(super) fn facing([x, y, z]: [f32; 3]) -> Vec3 {
    // The game's -y is Bevy's +z.
    world(x, y, z).try_normalize().unwrap_or(Vec3::Z)
}

/// The turn that points a model along `heading` the right way up; none
/// for a heading straight up or down, which says nothing of which way.
pub(super) fn upright(heading: Vec3) -> Quat {
    match heading.cross(Vec3::Y).length_squared() > 1e-6 {
        // A model's forward is +z, where looking is along -z.
        true => Transform::IDENTITY.looking_to(-heading, Vec3::Y).rotation,
        false => Quat::IDENTITY,
    }
}
