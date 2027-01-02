//! Starting an effect: what of its command fits, where it goes and for
//! how long, as a model or a picture on the ground.

use std::collections::HashMap;
use std::f32::consts::TAU;

use bevy::prelude::*;
use data::{Decal, Id, Shape, Targets, Vfx, VfxCue};
use render::Playing;
use render::models::{Footprint, ModelClock};
use render::screen::{Blocks, OnScreen, ScreenTest, Standing};
use render::space::{map_point, world};
use render::{MapAssets, MapObject};
use sim::{State, Target, World};

use crate::ui::visible;
use crate::views::{BuildingView, UnitView};
use crate::{Drawn, Loaded, Screen, Sim};

use super::follow::{Fading, Lying, fade_in, opacity};
use super::notice::{RAISE, fighter};
use super::place::{Place, upright};
use super::tracers::Tracer;
use super::{
    Aim, Cause, Effect, Effects, Follow, InSight, Lone, NightOnly, NotInFilm, Source, Stopped,
    Subject, Tied, tie,
};

/// On an effect that sinks a building's view, the view, for as long as the
/// effect lasts.
#[derive(Component)]
pub struct Lowers(pub Entity);

/// Whether an effect plays at the effects detail setting `detail`, given
/// `roll`, a number in `0..1`: critical ones always do.
pub(super) fn detail_allows(critical: bool, detail: f32, roll: f32) -> bool {
    critical || roll < detail
}

/// Whether a command for the terrain group `filter` plays on ground of
/// `group`.
pub(super) fn terrain_allows(filter: Option<&Id>, group: Option<&Id>) -> bool {
    match filter {
        None => true,
        Some(f) => group == Some(f),
    }
}

/// Seconds an effect lasts, or `None` for one that lasts until stopped: a
/// duration of its command's or its own, else its model's animation once
/// through, which may be no time at all.
pub(super) fn lifetime(vfx: &Vfx, cue: &VfxCue, animation: Option<f32>) -> Option<f32> {
    if let Some(d) = cue.duration {
        return Some(d);
    }
    if vfx.permanent {
        return None;
    }
    Some(vfx.duration.or(animation).unwrap_or(0.0))
}

/// Whether an effect counts as on screen as it's made: with its thing if
/// it's attached to one by its `anchor`, else as the block of the map its
/// spot `at` is in stands
/// ([effects](../../../../docs/spec/effects.toml#effects-off-screen)).
pub(super) fn starts_on_screen(
    blocks: Option<&Blocks>,
    screens: &Query<&OnScreen>,
    anchor: Option<Entity>,
    at: Vec3,
) -> bool {
    match anchor {
        Some(a) => screens.get(a).map_or(true, |on| on.0),
        None => blocks.is_none_or(|b| b.standing(at) == Standing::InView),
    }
}

/// A thing's view as effects find it.
pub(super) struct Placed<'a> {
    /// What an effect on it follows.
    pub(super) anchor: Entity,
    /// Where it is.
    pub(super) root: Transform,
    pub(super) thing: &'a tgck::map::Thing,
    /// The model it's drawn with: while it packs or unpacks, its packing
    /// model, unpacking if this is true.
    pub(super) packing: Option<bool>,
    /// What poses that model, if it moves.
    pub(super) playing: Option<&'a Playing>,
    /// The way it faces across the ground, a unit vector.
    pub(super) facing: Vec2,
    /// What it covers of the ground.
    pub(super) footprint: Shape,
    /// It was alive when the event happened.
    pub(super) living: bool,
    /// What it's armed with, if it fights.
    pub(super) fighter: Option<&'a data::Fighter>,
}

/// What's read of how a thing is drawn.
type Drawing = (
    &'static Transform,
    &'static MapObject,
    Option<&'static Footprint>,
);

/// Whether an attack's effect, placed `at` a spot, is lost with its
/// attacker, who's now `dead`: only those on the attacker itself are
/// ([effects](../../../../docs/spec/effects.toml#missing-source-or-target)).
pub(super) fn lost_with_attacker(at: &str, weapon: Option<usize>, dead: bool) -> bool {
    dead && weapon.is_some() && at == "SELF"
}

/// Plays the queued commands that are due.
#[allow(clippy::too_many_arguments)]
pub(super) fn play(
    mut commands: Commands,
    time: Res<Time>,
    real: Res<Time<Real>>,
    sim: Res<Sim>,
    mut effects: ResMut<Effects>,
    loaded: Res<Loaded>,
    mut drawn: ResMut<Drawn>,
    mut assets: MapAssets,
    units: Query<(Entity, &UnitView, Option<&Footprint>)>,
    buildings: Query<(Entity, &BuildingView, Option<&Footprint>)>,
    (things, rigs): (Query<Drawing>, Query<&Playing>),
    playing: Query<(Entity, &Effect, Has<Fading>)>,
    texts: Query<(Entity, &super::text::Standing)>,
    (blocks, screens): (Option<Res<Blocks>>, Query<&OnScreen>),
    fog: Res<crate::fog::Fog>,
    flights: Res<crate::deliveries::Flights>,
) {
    let now = time.elapsed_secs_f64();
    let due = crate::sound::take_due(&mut effects.queued, now);
    if due.is_empty() {
        return;
    }
    let sim = &sim.0;
    // Each view's anchor, root, packing model and footprint.
    let mut views = HashMap::new();
    for (e, v, footprint) in &units {
        let unit = &sim.units[v.unit];
        let shape = unit.shape.unwrap_or_else(|| rect(footprint));
        // In the air it's drawn as another model, which is what its effects
        // then play on.
        let drawn = flights.model_of(sim, v.unit).unwrap_or(e);
        views.insert(Target::Unit(v.unit), (drawn, drawn, None, shape));
    }
    for (e, v, footprint) in &buildings {
        // While it packs or unpacks it's drawn as its packing model, which
        // is what its effects then play on.
        let (anchor, packing) = match v.packing {
            Some((p, unpacking)) => (p, Some(unpacking)),
            None => (e, None),
        };
        views.insert(
            Target::Building(v.building),
            (anchor, e, packing, rect(footprint)),
        );
    }
    let placed = |s: Subject, time: f32| {
        let t = match s {
            Subject::Thing(t) => t,
            Subject::Scenery(e) => {
                let (transform, object, footprint) = things.get(e).ok()?;
                let [x, y, _] = object.0.head.facing;
                return Some(Placed {
                    anchor: e,
                    root: *transform,
                    thing: &object.0,
                    packing: None,
                    playing: rigs.get(e).ok(),
                    facing: Vec2::new(x, y).try_normalize().unwrap_or(Vec2::NEG_Y),
                    footprint: rect(footprint),
                    living: true,
                    fighter: None,
                });
            }
        };
        let &(anchor, root, packing, footprint) = views.get(&t)?;
        let (transform, object, _) = things.get(root).ok()?;
        let (facing, living) = match t {
            Target::Unit(u) => {
                let u = &sim.units[u];
                (u.facing, u.alive() || u.died.is_some_and(|d| d >= time))
            }
            Target::Building(b) => {
                let b = &sim.buildings[b];
                let fell = matches!(b.state, State::Destroyed(f) if f >= time);
                (b.facing, b.standing() || fell)
            }
        };
        Some(Placed {
            anchor,
            root: *transform,
            thing: &object.0,
            packing,
            playing: rigs.get(anchor).ok(),
            facing: Vec2::from(facing).try_normalize().unwrap_or(Vec2::NEG_Y),
            footprint,
            living,
            fighter: fighter(sim, t),
        })
    };
    let Loaded { game, map } = &*loaded;
    for (_, p) in due {
        let cue = &p.cue;
        let (by, fired_by) = match p.source {
            Source::Thing(t) => (Some(Subject::Thing(t)), Some(t)),
            Source::Projectile(t) => (None, t),
            Source::Scenery(e) => (Some(Subject::Scenery(e)), None),
            Source::Operation => (None, None),
        };
        if cue.stop {
            // A stop the data gives reaches what health started too.
            let reaches = |cause: &Option<Cause>| {
                *cause == p.cause || (p.cause.is_none() && matches!(cause, Some(Cause::Health(_))))
            };
            for (e, effect, fades) in &playing {
                let ours = effect.by == by && reaches(&effect.cause);
                if ours && by.is_some() && effect.vfx == cue.vfx {
                    // One that fades goes in its own time.
                    match fades {
                        true => drop(commands.entity(e).insert(Stopped)),
                        // Each of several alike, such as a building's
                        // windows, has a stop that reaches them all.
                        false => commands.entity(e).try_despawn(),
                    }
                }
            }
            for (e, text) in &texts {
                let (vfx, from, cause) = &text.stops;
                if by.is_some() && *from == by && reaches(cause) && *vfx == cue.vfx {
                    commands.entity(e).try_despawn();
                }
            }
            continue;
        }
        let dead = match p.source {
            Source::Thing(Target::Unit(u)) => !sim.units[u].alive(),
            Source::Thing(Target::Building(b)) => !sim.buildings[b].standing(),
            _ => false,
        };
        if lost_with_attacker(&cue.at, p.weapon, dead) {
            continue;
        }
        let Some(vfx) = effects.vfx.get(&cue.vfx).cloned() else {
            continue;
        };
        let effect = |ends, real, discard| {
            let cause = p.cause.clone();
            let vfx = cue.vfx.clone();
            let effect = Effect {
                vfx,
                by,
                cause,
                ends,
                real,
                discard,
            };
            (effect, DespawnOnExit(Screen::Match))
        };
        if vfx.category == RAISE && fits(sim, &cue.targets, fired_by, p.target) {
            let view = match by {
                Some(Subject::Thing(t @ Target::Building(_))) => views.get(&t).map(|v| v.1),
                _ => None,
            };
            if let Some(view) = view {
                commands.spawn((Lowers(view), effect(None, false, false)));
            }
            continue;
        }
        let path = vfx.model.as_deref().filter(|_| vfx.category == "VFXMODEL");
        if path.is_none() && vfx.decal.is_none() && vfx.text.is_none() && vfx.tracer.is_none() {
            continue;
        }
        // One for the night is still made by day, hidden, so as to show
        // if the sun goes down; and one kept out of scripted scenes is
        // made during one, to show once it's over.
        let shows = effects.shows(vfx.night_only, !vfx.in_cutscenes);
        let gate = |entity: &mut EntityCommands| {
            if vfx.night_only {
                entity.insert(NightOnly);
            }
            if !vfx.in_cutscenes {
                entity.insert(NotInFilm);
            }
            if vfx.night_only || !vfx.in_cutscenes {
                entity.insert(visible(shows));
            }
        };
        if !fits(sim, &cue.targets, fired_by, p.target) {
            continue;
        }
        let place = Place {
            placed: &|t| placed(t, p.time),
            ground: &map.ground,
            bones: &effects.bones,
            aim: effects.aim,
        };
        let spotted = place.spot(&p, &mut drawn.0);
        let Some((mut transform, attach)) = spotted else {
            debug!(
                "{}: nowhere to play at {} {:?}",
                cue.vfx, cue.at, cue.location
            );
            continue;
        };
        let group = effects.group_at(map_point(transform.translation)).cloned();
        if !terrain_allows(cue.terrain.as_ref(), group.as_ref()) {
            continue;
        }
        // What it's on, for one that shows only while that's in sight.
        // A temporary one on its own goes by its spot instead.
        let in_sight = |anchor: Option<Entity>, lasts: bool| {
            if anchor.is_none() && !lasts {
                return None;
            }
            let on = |a| views.iter().find(|(_, v)| v.0 == a);
            let on = anchor.and_then(on).map(|(t, _)| Subject::Thing(*t));
            (on.or(by)).filter(|_| !p.outlasts_sight(lasts))
        };
        // Words show however much detail is asked for.
        if let Some(text) = &vfx.text {
            let lasts = lifetime(&vfx, cue, None);
            let anchor = attach.as_ref().map(|(anchor, _)| *anchor);
            // A temporary one is held back off screen or in the fog, as a
            // model would be.
            if lasts.is_some() {
                let at = transform.translation;
                let seen = starts_on_screen(blocks.as_deref(), &screens, anchor, at);
                let fogged = fog.at(map_point(at)) != sim::Seen::Visible;
                if fogged || (!vfx.never_discard && !seen) {
                    continue;
                }
            }
            let mut text = text.clone();
            let building = match (by, &p.words) {
                (Some(Subject::Thing(Target::Building(b))), None) => Some(b),
                _ => None,
            };
            let mut right = 0.0;
            if let Some(words) = &p.words {
                text.text = words.says.clone();
                text.format = None;
                text.colour = words.colour.unwrap_or(text.colour);
                right = words.right;
            }
            let now = time.elapsed_secs();
            let standing = super::text::Standing {
                stops: (cue.vfx.clone(), by, p.cause.clone()),
                from: transform.translation,
                right,
                rise: text.rise,
                made: now,
                rising: super::text::rising(lasts),
                ends: lasts.map(|s| now + s),
                anchor,
                in_sight: in_sight(anchor, lasts.is_none()),
                lone: Lone::of(&vfx, transform.translation, anchor, lasts),
                building,
                in_films: vfx.in_cutscenes,
                names: text.format.is_some(),
            };
            commands.spawn(super::text::made(text, building, standing));
            continue;
        }
        let roll = effects.random();
        if !detail_allows(vfx.critical, effects.detail, roll) {
            continue;
        }
        let length = path.and_then(|p| drawn.0.effect_timing(p).map(|t| t.length));
        let lasts = lifetime(&vfx, cue, length);
        let discard = lasts.is_some() && !vfx.never_discard;
        let anchor = attach.as_ref().map(|(anchor, _)| *anchor);
        let seen = starts_on_screen(blocks.as_deref(), &screens, anchor, transform.translation);
        if discard && !seen {
            continue;
        }
        let fogged = fog.at(map_point(transform.translation)) != sim::Seen::Visible;
        if lasts.is_some() && fogged {
            continue;
        }
        if let Some(tracer) = &vfx.tracer {
            // An attached one starts at its offset as a place on the map
            // ([effects](../../../../docs/spec/effects.toml#tracer-attached)).
            let [x, y, z] = cue.translation;
            let from = match anchor {
                Some(_) => world(x, y, z),
                None => transform.translation,
            };
            let mut rolls = [0.0; 3].map(|_: f32| effects.random()).into_iter();
            // It goes for where its target is by now.
            let place = Place {
                placed: &|t| placed(t, sim.time),
                ground: &map.ground,
                bones: &effects.bones,
                aim: effects.aim,
            };
            let random = || rolls.next().unwrap_or(0.5);
            let Some(to) = place.tracer_end(&p, &mut drawn.0, tracer, from, random) else {
                continue;
            };
            let flying = Tracer {
                from,
                to,
                speed: tracer.speed,
                length: tracer.length,
                made: now,
                anchor,
            };
            let Some(at) = flying.placed(0.0) else {
                continue;
            };
            debug!("{}: from {from} to {to}", cue.vfx);
            let test = anchor.map_or(ScreenTest::sphere(0.0), ScreenTest::As);
            let line = assets.line(&mut effects.lines, tracer.colour);
            let mut entity = commands.spawn((line, at, flying, effect(None, false, true)));
            entity.insert((test, OnScreen(seen)));
            gate(&mut entity);
            continue;
        }
        let lone = Lone::of(&vfx, transform.translation, anchor, lasts);
        let turn = match vfx.random_orientation {
            true => Quat::from_rotation_y(effects.random() * TAU),
            false => Quat::IDENTITY,
        };
        let unturned = transform.rotation;
        // A model takes only a heading from where it's put, unless it
        // hangs off what it's attached to.
        let hangs = attach.is_some() && !vfx.gyroscope;
        let stood = match path.is_some() && !hangs {
            true => upright(unturned * Vec3::Z),
            false => unturned,
        };
        transform.rotation = turn * stood;
        // The building that made it, if that's still there.
        let view = match by {
            Some(Subject::Thing(t @ Target::Building(b))) if !sim.buildings[b].gone() => {
                views.get(&t).map(|v| v.1)
            }
            _ => None,
        };
        let Some(path) = path else {
            let Some(decal) = vfx.decal.as_ref() else {
                continue;
            };
            // One made as the match begins is there in full at once.
            let decal = &Decal {
                fade: [fade_in(decal.fade[0], p.time, cue.delay), decal.fade[1]],
                ..decal.clone()
            };
            let shown = opacity(decal.fade, 0.0, lasts);
            let cache = &mut effects.decals;
            let laid = assets.decal(game, cache, &map.ground, decal, &transform, shown);
            let Some(laid) = laid else {
                continue;
            };
            debug!(
                "{}: {} at {}",
                cue.vfx, decal.texture, transform.translation
            );
            // One on the wall clock lasts and fades by it.
            let from = match vfx.real_time {
                true => real.elapsed_secs_f64(),
                false => now,
            };
            let ends = lasts.map(|s| from + f64::from(s + decal.fade[1]));
            let mut entity = commands.spawn((laid, effect(ends, vfx.real_time, false)));
            gate(&mut entity);
            if decal.fade != [0.0; 2] {
                entity.insert(Fading {
                    decal: decal.clone(),
                    made: from,
                    life: lasts,
                    settled: false,
                    real: vfx.real_time,
                });
            }
            // Only units move; what's on anything else stays where it's laid.
            let on_unit = |anchor: Entity| {
                (views.iter()).any(|(t, v)| matches!(t, Target::Unit(_)) && v.0 == anchor)
            };
            let on = (attach.clone()).filter(|(anchor, _)| on_unit(*anchor));
            // One facing as a point of its thing does is put back to that
            // each frame, so never spins
            // ([effects](../../../../docs/spec/effects.toml#decal-at-location)).
            let held = attach.is_some() && cue.location.is_some() && !vfx.random_orientation;
            let spin = if held { 0.0 } else { decal.spin };
            if on.is_some() || spin != 0.0 {
                entity.insert(Lying {
                    decal: Decal {
                        spin,
                        ..decal.clone()
                    },
                    on,
                    own_way: vfx.random_orientation,
                    at: transform,
                    spun: 0.0,
                });
            }
            if let Some(lone) = lone {
                entity.insert(lone);
            }
            if let Some(anchor) = anchor {
                entity.insert((ScreenTest::As(anchor), OnScreen(seen)));
            }
            if let Some(anchor) = tie(view, anchor, lasts.is_none()) {
                entity.insert(Tied(anchor));
            }
            if let Some(on) = in_sight(anchor, lasts.is_none()) {
                entity.insert(InSight(on));
            }
            continue;
        };
        let mut models = assets.models();
        let Some(e) = drawn.0.spawn_effect(
            &mut commands,
            &mut models,
            path,
            &vfx.texture_dirs,
            transform,
        ) else {
            continue;
        };
        debug!("{}: {path} at {}", cue.vfx, transform.translation);
        // A permanent one's systems stop while off screen, as its thing's
        // do if it's on one, and one to be discarded goes once it's off.
        if lasts.is_none() || discard {
            let test = match anchor {
                Some(anchor) => ScreenTest::As(anchor),
                // Its model's radius as is, whatever size it's drawn.
                None => ScreenTest::sphere(drawn.0.radius(path)),
            };
            commands.entity(e).insert((test, OnScreen(seen)));
        }
        let mut entity = commands.entity(e);
        // One on the wall clock lasts by it from now.
        let from = if vfx.real_time {
            real.elapsed_secs_f64()
        } else {
            now
        };
        let ends = lasts.map(|s| from + f64::from(s));
        entity.insert(effect(ends, vfx.real_time, discard));
        gate(&mut entity);
        if let Some(on) = in_sight(anchor, lasts.is_none()) {
            entity.insert(InSight(on));
        }
        if let Some(lone) = lone {
            entity.insert(lone);
        }
        let made = p.time + cue.delay;
        entity.insert(ModelClock {
            rate: rate(&vfx, cue, length).unwrap_or(1.0),
            made,
            now: made,
            real: vfx.real_time,
        });
        if attach.is_none()
            && let Some(anchor) = tie(view, None, lasts.is_none())
        {
            entity.insert(Tied(anchor));
        }
        if let Some((anchor, on)) = attach {
            entity.insert(Follow {
                anchor,
                on: on.turned(unturned, transform.rotation),
                gyroscope: vfx.gyroscope,
            });
        }
    }
}

/// A footprint of `size`, width across the facing and length along it, as
/// a shape; a point without one.
pub(super) fn rect(size: Option<&Footprint>) -> Shape {
    match size {
        Some(&Footprint(Vec2 { x, y })) => Shape::Rect {
            width: x,
            height: y,
        },
        None => Shape::Point,
    }
}

/// How fast an effect given a duration plays its model, so that its
/// animation plays once over it; `None` for its own pace.
pub(super) fn rate(vfx: &Vfx, cue: &VfxCue, length: Option<f32>) -> Option<f32> {
    let duration = cue.duration.or(vfx.duration)?;
    let length = length.filter(|l| *l > 0.0)?;
    (duration > 0.0).then_some(length / duration)
}

/// How far out from its centre a footprint's edge is, going in `dir` from
/// it, for one facing `facing`; both unit vectors across the ground.
pub(super) fn edge(footprint: Shape, facing: Vec2, dir: Vec2) -> f32 {
    match footprint {
        Shape::Point => 0.0,
        Shape::Circle { radius } => radius,
        Shape::Rect { width, height } => {
            let along = dir.dot(facing).abs();
            let across = dir.perp_dot(facing).abs();
            let reach = |half: f32, part: f32| match part > 1e-6 {
                true => half / part,
                false => f32::INFINITY,
            };
            reach(width / 2.0, across).min(reach(height / 2.0, along))
        }
    }
}

/// How high above where its target stands a hit lands: `ratio` of the way
/// up the attacker's model, held within the target's; with no attacker,
/// that far up the target's. Each model's extent is its bottom and top.
pub(super) fn hit_height(ratio: f32, attacker: Option<[f32; 2]>, target: [f32; 2]) -> f32 {
    let up = |[bottom, top]: [f32; 2]| bottom + ratio * (top - bottom);
    let [bottom, top] = target;
    attacker
        .map_or(up(target), up)
        .clamp(bottom, top.max(bottom))
}

/// Whether a command naming `targets` plays when `by` sets it off on `on`:
/// any does that names no flags.
pub(super) fn fits(sim: &World, targets: &Targets, by: Option<Target>, on: Option<Aim>) -> bool {
    match (by, on) {
        _ if targets.required.is_empty() && targets.excluded.is_empty() => true,
        (Some(by), Some(Aim::Thing(on))) => sim.matches(by, targets, on),
        _ => false,
    }
}
