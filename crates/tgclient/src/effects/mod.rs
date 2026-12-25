//! Plays the visual effects the game data gives objects as things happen to
//! them: dust while buildings pack and unpack, flashes and hit puffs as
//! they fire, explosions where shells land, and smoke, fire and debris as
//! they're hurt. Which of an object's effect commands an event runs, where
//! the effect goes and how long it lasts are the data's; this notices the
//! events in the sim and plays the effects drawn by a model and those that
//! are pictures laid on the ground.

mod follow;
mod notice;
mod numbers;
mod place;
mod play;
mod projectiles;
mod text;
mod tint;
mod tracers;

use follow::{fade, follow, lay, show_by_time};
use notice::{
    AT_WORK, Attacked, DEAD, Now, Seen, Shot, When, absolute, by_state, changes, crossed, notice,
    on_shot, recrossed,
};
pub(crate) use numbers::DamageNumbers;
pub(crate) use play::Lowers;
use play::play;
pub(crate) use projectiles::ProjectileView;
pub(crate) use text::ObjectNames;
use tint::tint_things;

use std::collections::HashMap;
use std::sync::Arc;

use bevy::prelude::*;
use tgck::map::CELL_SIZE;
use tgdata::{GameData, Id, ObjectEffects, OperationCues, Vfx, VfxCue, Weapon};
use tgmap::Map;
use tgrender::Playing;
use tgrender::decals::DecalCache;
use tgrender::lines::LineCache;
use tgsim::states::CONSTRUCTION;
use tgsim::{Landing, Operated, ShotAt as Aim, Target};

use crate::Screen;
use crate::random::Random;

#[derive(Resource)]
pub struct Effects {
    vfx: Arc<HashMap<Id, Vfx>>,
    /// Shared, so a thing's can be read while the queue changes.
    objects: Arc<HashMap<Id, ObjectEffects>>,
    /// What plays as each special operation is used, by id.
    operations: HashMap<Id, OperationCues>,
    /// What each property shows on what gains it, by id.
    properties: HashMap<Id, Vec<VfxCue>>,
    /// The node names of the model points commands name, by id.
    bones: HashMap<Id, String>,
    /// What the pictures laid on the ground so far are drawn with.
    decals: DecalCache,
    /// And what tracers so far are.
    lines: LineCache,
    /// Each map tile's terrain group, row-major, `side` tiles a row.
    groups: Vec<Option<Id>>,
    side: usize,
    /// Commands waiting to play, with when.
    queued: Vec<(f64, Play)>,
    /// Shots each weapon has fired, by who fired it and the weapon's index.
    shots: HashMap<(Target, usize), u32>,
    /// As `shots`, the attacks started, whether or not they fired.
    attacks: HashMap<(Target, usize), u32>,
    /// The game time of the last projectile landing seen.
    landed: Option<f32>,
    /// The projectiles drawn in flight, and those landed while their
    /// landings are kept.
    flying: HashMap<projectiles::Key, projectiles::Flying>,
    /// How far from where it's aimed each projectile template is drawn
    /// landing.
    spreads: HashMap<Id, f32>,
    /// How hard a lobbed projectile is pulled down.
    gravity: f32,
    /// The game time of the last special operation seen carried out.
    operated: Option<f32>,
    /// How damage and heal numbers show.
    numbers: tgdata::DamageNumbers,
    /// The number of the last hit or heal seen dealt.
    dealt: u64,
    /// The row of damage numbers the last hit was laid in.
    row: Option<numbers::Row>,
    /// How many of what the triggers have shown have been seen.
    shown: usize,
    /// How far up an attacker a hit on its target lands, as a share of
    /// the attacker's height.
    aim: f32,
    /// The effects detail setting, from 0 for none to 1 for all, which
    /// effects that aren't critical play by.
    detail: f32,
    /// The map's sun is dark enough that effects for the night show.
    night: bool,
    /// A scripted scene plays, which some effects aren't shown in.
    film: bool,
    /// Seconds since a site's health last changed that it's still being
    /// worked on, if the game says.
    at_work: Option<f32>,
    rng: Random,
}

/// An effect command set off, waiting to play.
struct Play {
    cue: VfxCue,
    source: Source,
    /// What the event was aimed at, if anything.
    target: Option<Aim>,
    /// Where that was as the event happened, in the game's space.
    aimed: Option<[f32; 3]>,
    /// The game time it happened at.
    time: f32,
    /// For a projectile, where it landed; for a special operation, its
    /// centre.
    landed: Option<[f32; 2]>,
    /// For an attack, the index of the weapon among its attacker's.
    weapon: Option<usize>,
    /// What of its thing's started it, so that what ends that stops only
    /// what it started.
    cause: Option<Cause>,
    /// The game stops it by itself, with no command to.
    passes: bool,
    /// For a text effect, what it says in place of its own text.
    words: Option<numbers::Words>,
}

impl Play {
    /// Whether the effect, which `lasts` until stopped or not, still shows
    /// on a thing that's only remembered
    /// ([effects](../../../../docs/spec/effects.toml#remembered-thing-effects)).
    fn outlasts_sight(&self, lasts: bool) -> bool {
        lasts && !self.passes && !matches!(self.cause, Some(Cause::Holding(_)))
    }
}

/// What of a thing's own an effect shows, for one that ends with it.
#[derive(Clone, Debug, PartialEq)]
enum Cause {
    /// A property it holds.
    Holding(Id),
    /// Its health being below or above the threshold of its `WhenHealth`
    /// command of this index.
    Health(usize),
}

/// What set off an effect command.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Thing(Target),
    /// The projectile of a shot fired by this, if it's known, which has
    /// reached its target.
    Projectile(Option<Target>),
    /// A piece of the map's scenery, by its view.
    Scenery(Entity),
    /// A special operation, on the ground at its centre.
    Operation,
}

/// Something an effect plays on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Subject {
    Thing(Target),
    Scenery(Entity),
}

/// Scenery whose effects for being created are queued.
#[derive(Component)]
struct Scenery;

/// One of the effects playing.
#[derive(Component)]
struct Effect {
    vfx: Id,
    /// Whose command created it, for a stop command to find it by.
    by: Option<Subject>,
    /// What of its thing's it shows, for one that ends with that.
    cause: Option<Cause>,
    /// When it ends, unless it lasts until stopped.
    ends: Option<f64>,
    /// It's timed by the wall clock, which `ends` is then on, rather than
    /// the game's.
    real: bool,
    /// It goes once its spot is off screen.
    discard: bool,
}

/// An effect that stays where it was put for something that stays put,
/// which goes when that does and is hidden while it is.
#[derive(Component)]
struct Tied(Entity);

/// An effect for the night, hidden while the sun's too bright for it.
#[derive(Component)]
struct NightOnly;

/// An effect hidden while a scripted scene plays.
#[derive(Component)]
struct NotInFilm;

/// An effect hidden while this, the thing it's on, isn't seen but only
/// remembered, or is scenery on ground explored.
#[derive(Component)]
struct InSight(Subject);

/// An effect a command stopped that's still to go as it does.
#[derive(Component)]
struct Stopped;

/// What an effect that stays where it's put goes with: the building that
/// made it, by its view, for one that lasts until stopped; else what it's
/// attached to.
fn tie(view: Option<Entity>, attached: Option<Entity>, permanent: bool) -> Option<Entity> {
    view.filter(|_| permanent).or(attached)
}

/// An attached effect's place on what it's attached to.
#[derive(Component)]
struct Follow {
    anchor: Entity,
    on: OnThing,
    /// It keeps the way it faced when it began.
    gyroscope: bool,
}

/// Where on a thing an effect goes.
#[derive(Clone)]
struct OnThing {
    /// The model's node it's at, if it's at one.
    node: Option<String>,
    /// Where that was last, from the model's origin in model units.
    point: Transform,
    /// Moved this far, in world units, along the point's axes.
    offset: Vec3,
    /// And turned this way from it.
    turn: Quat,
}

impl OnThing {
    /// Where it is, on a thing placed at `root`; drawn at its own size,
    /// whatever the thing's.
    fn place(&self, root: &Transform) -> Transform {
        let rotation = root.rotation * self.point.rotation;
        Transform {
            translation: root.transform_point(self.point.translation) + rotation * self.offset,
            rotation: rotation * self.turn,
            scale: Vec3::ONE,
        }
    }

    /// Moves it to where its node is as `playing` poses the model now.
    fn keep_up(&mut self, playing: Option<&Playing>) {
        let node = self.node.as_deref();
        if let Some(point) = node.zip(playing).and_then(|(n, p)| p.point(n)) {
            self.point = point;
        }
    }

    /// Turns it as an effect placed by it facing `was` was turned, to
    /// face `now`, so it goes on facing that way from its thing.
    fn turned(mut self, was: Quat, now: Quat) -> OnThing {
        self.turn = self.turn * was.inverse() * now;
        self
    }
}

impl Effects {
    pub fn new(game: &GameData, map: &Map) -> Effects {
        let vfx = game.vfx();
        let objects = game.object_effects();
        let operations = game.operation_cues();
        let properties = game.property_cues();
        let bones = game.bones();
        let variations = game.terrain_variations();
        let terrain = &map.terrain;
        let groups = terrain
            .tiles
            .iter()
            .map(|t| {
                let name = terrain.name_of(t);
                variations.get(&Id::from(name))?.group.clone()
            })
            .collect();
        let night = game.night(map.sun.diffuse);
        debug!(
            "{} effects shown by {} object templates, at {} named points, by {}",
            vfx.len(),
            objects.len(),
            bones.len(),
            if night { "night" } else { "day" }
        );
        Effects {
            vfx,
            objects: Arc::new(objects),
            operations,
            properties,
            bones,
            decals: DecalCache::default(),
            lines: LineCache::default(),
            groups,
            side: terrain.side,
            queued: Vec::new(),
            shots: HashMap::new(),
            attacks: HashMap::new(),
            landed: None,
            flying: HashMap::new(),
            spreads: game.projectile_spreads(),
            gravity: game.gravity().unwrap_or(0.0),
            operated: None,
            numbers: game.damage_numbers(),
            dealt: 0,
            row: None,
            shown: 0,
            aim: game.aim_heights().straight,
            detail: 1.0,
            night,
            film: false,
            at_work: game.active_construction_seconds(),
            rng: Random::new(0x9e37_79b9_7f4a_7c15),
        }
    }

    /// Has effects for the night show, or not.
    pub(crate) fn set_night(&mut self, night: bool) {
        self.night = night;
    }

    /// Has effects kept out of scripted scenes hide, or show.
    pub(crate) fn set_film(&mut self, film: bool) {
        self.film = film;
    }

    /// Whether an effect shows now, as it's `nightly` and `unfilmed`.
    fn shows(&self, nightly: bool, unfilmed: bool) -> bool {
        (!nightly || self.night) && (!unfilmed || !self.film)
    }

    /// The terrain group of the tile at a map point.
    fn group_at(&self, [x, y]: [f32; 2]) -> Option<&Id> {
        if self.side == 0 {
            return None;
        }
        let tile = |w: f32| ((w / CELL_SIZE).floor().max(0.0) as usize).min(self.side - 1);
        self.groups.get(tile(y) * self.side + tile(x))?.as_ref()
    }

    /// A number in `0..1`.
    fn random(&mut self) -> f32 {
        self.rng.next()
    }

    fn queue(&mut self, when: When, cues: &[VfxCue], source: Source, target: Option<Aim>) {
        self.queue_for(when, cues, source, target, None);
    }

    fn queue_for(
        &mut self,
        when: When,
        cues: &[VfxCue],
        source: Source,
        target: Option<Aim>,
        cause: Option<&Cause>,
    ) {
        for cue in cues {
            let play = Play {
                cue: cue.clone(),
                source,
                target,
                aimed: None,
                time: when.time,
                landed: when.landed,
                weapon: when.weapon,
                cause: cause.cloned(),
                passes: false,
                words: None,
            };
            self.queued.push((when.at + f64::from(cue.delay), play));
        }
    }

    /// Queues commands whose effects the game stops by itself, for those
    /// `lasting` picks out.
    fn queue_passing(
        &mut self,
        when: When,
        cues: &[VfxCue],
        source: Source,
        cause: Option<&Cause>,
        lasting: impl Fn(&VfxCue) -> bool,
    ) {
        let from = self.queued.len();
        self.queue_for(when, cues, source, None, cause);
        for (_, play) in &mut self.queued[from..] {
            play.passes = lasting(&play.cue);
        }
    }

    /// Queues the commands of a projectile's landing: those of its
    /// template's for landing, and its weapon's for each target it lands
    /// on.
    fn land(&mut self, landing: &Landing, weapon: &Weapon, at: f64) {
        let when = When {
            at,
            time: landing.time,
            weapon: landing.weapon,
            landed: Some(self.drawn_landing(landing)),
        };
        let target = Some(landing.target);
        let landed = (weapon.projectile.as_ref())
            .and_then(|p| self.objects.get(p))
            .map(|o| o.destroyed.clone())
            .unwrap_or_default();
        self.queue(when, &landed, Source::Projectile(landing.from), target);
        let per_target = weapon.effects.per_target.clone();
        let when = When {
            landed: None,
            ..when
        };
        for on in per_target_on(weapon, &landing.applied, target) {
            // With no shooter they play where it landed, as its own do.
            let source = landing.from.map_or(Source::Projectile(None), Source::Thing);
            self.queue(when, &per_target, source, on);
        }
    }

    /// Queues what plays as a special operation is used, on the ground at
    /// its centre.
    fn operate(&mut self, operated: &Operated, at: f64) {
        let when = When {
            at,
            time: operated.time,
            weapon: None,
            landed: operated.at,
        };
        let visuals = (self.operations.get(&operated.operation))
            .map(|c| c.visuals.clone())
            .unwrap_or_default();
        self.queue(when, &visuals, Source::Operation, None);
    }

    /// Queues the effect `vfx` a trigger plays on the ground at `landed`,
    /// turned `degrees` about the vertical, at game time `time`.
    fn scripted(&mut self, vfx: &Id, landed: [f32; 2], degrees: f32, time: f32, at: f64) {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let cue = VfxCue {
            // Turned from the way the game's models face, -y.
            orientation: [sin, -cos, 0.0],
            ..bare_cue(vfx.clone(), "SELF")
        };
        let when = When {
            at,
            time,
            weapon: None,
            landed: Some(landed),
        };
        self.queue(when, &[cue], Source::Operation, None);
    }

    /// Queues the commands a thing of `template` has for being created.
    fn create(&mut self, source: Source, template: &str, at: When) {
        let all = Arc::clone(&self.objects);
        if let Some(o) = all.get(&Id::from(template)) {
            self.queue(at, &o.created, source, None);
        }
    }

    /// Queues the commands of what `me`, of `template`, did since it was
    /// `seen`, and notes what it's doing `now`.
    fn witness(&mut self, me: Target, template: &str, seen: &mut Seen, now: Now, at: When) {
        let all = Arc::clone(&self.objects);
        let objects = all.get(&Id::from(template));
        let mut now = now;
        let site = now.states.contains(&Id::from(CONSTRUCTION));
        if site {
            if now.health != seen.health {
                seen.worked = Some(at.time);
            }
            let second = at.time as u64;
            if seen.looked != Some(second) {
                seen.looked = Some(second);
                let ago = |t: f32| at.time - t;
                let within = |s: f32| seen.worked.is_some_and(|t| ago(t) <= s);
                seen.at_work = self.at_work.is_some_and(within);
            }
            if seen.at_work {
                now.states.push(Id::from(AT_WORK));
            }
        }
        if let Some(o) = objects {
            let (entered, left) = changes(&seen.states, &now.states);
            let on_it = |c: &VfxCue| c.attached && matches!(c.at.as_str(), "SELF" | "TARGET_THING");
            let vfx = Arc::clone(&self.vfx);
            let lasting = |c: &VfxCue| {
                c.duration.is_none() && on_it(c) && vfx.get(&c.vfx).is_some_and(|v| v.permanent)
            };
            let ending = |c: &VfxCue| VfxCue {
                stop: true,
                delay: 0.0,
                ..c.clone()
            };
            for state in entered {
                let cues = by_state(&o.entered, state.as_str());
                self.queue_passing(at, &cues, Source::Thing(me), None, lasting);
                if *state == DEAD {
                    // What lasts on it from being complete ends as it's
                    // destroyed ([effects](../../../../docs/spec/effects.toml#game-stopped-effects)).
                    let ended: Vec<VfxCue> = (o.constructed.iter())
                        .filter(|c| !c.stop && c.stop_on_destructed && lasting(c))
                        .map(ending)
                        .collect();
                    self.queue(at, &ended, Source::Thing(me), None);
                    self.queue(at, &o.destroyed, Source::Thing(me), None);
                }
            }
            for state in left {
                // What lasts on the thing that entering it started ends
                // with it.
                let ended: Vec<VfxCue> = (by_state(&o.entered, state.as_str()).iter())
                    .filter(|c| !c.stop && lasting(c))
                    .map(ending)
                    .collect();
                self.queue(at, &ended, Source::Thing(me), None);
                let cues = by_state(&o.left, state.as_str());
                self.queue(at, &cues, Source::Thing(me), None);
            }
            // A site's health going up and down sets nothing off, finishing
            // included.
            let was_site = seen.states.contains(&Id::from(CONSTRUCTION));
            if now.health != seen.health && !site && !was_site {
                let source = Source::Thing(me);
                for i in recrossed(&o.health, seen.health, now.health) {
                    let cause = Cause::Health(i);
                    // What hasn't started yet never will.
                    (self.queued)
                        .retain(|(_, q)| q.source != source || q.cause != Some(cause.clone()));
                    let cue = &o.health[i].cue;
                    if !cue.stop && lasting(cue) {
                        self.queue_for(at, &[ending(cue)], source, None, Some(&cause));
                    }
                }
                for i in crossed(&o.health, seen.health, now.health) {
                    let h = &o.health[i];
                    // A stop in the data is any command's, as it always is.
                    let tagged = absolute(h) && !h.cue.stop;
                    let cause = tagged.then_some(Cause::Health(i));
                    let cues = std::slice::from_ref(&h.cue);
                    let passes = |c: &VfxCue| absolute(h) && lasting(c);
                    self.queue_passing(at, cues, source, cause.as_ref(), passes);
                }
            }
            if now.finished && !seen.finished {
                let passes = |c: &VfxCue| c.stop_on_destructed && lasting(c);
                self.queue_passing(at, &o.constructed, Source::Thing(me), None, passes);
            }
        }
        let own = Shot {
            shot: now.shot,
            weapon: now.weapon,
            target: now.target,
            applied: now.applied,
        };
        // An attack of its own starts and ends apart from its shot; the
        // rest do it all at once.
        let apart = now.attack.last.is_some();
        self.witness_attack_start(me, seen, now.attack, at);
        self.witness_shot(me, seen.shot, own, apart, at);
        self.witness_attack_end(me, seen, now.attack, at);
        self.witness_shot(me, seen.defended, now.defended, false, at);
        // A property's effects are on what holds it, and go with it.
        let source = Source::Thing(me);
        for p in now.held.iter().filter(|p| !seen.held.contains(p)) {
            let cues = self.properties.get(p).cloned().unwrap_or_default();
            let cause = Cause::Holding(p.clone());
            self.queue_for(at, &cues, source, Some(Aim::Thing(me)), Some(&cause));
        }
        for p in seen.held.iter().filter(|p| !now.held.contains(p)) {
            // What hasn't started yet never will.
            let cause = Cause::Holding(p.clone());
            (self.queued).retain(|(_, q)| q.source != source || q.cause.as_ref() != Some(&cause));
            let stops: Vec<VfxCue> = (self.properties.get(p).into_iter().flatten())
                .filter(|c| !c.stop)
                .map(|c| VfxCue {
                    stop: true,
                    delay: 0.0,
                    ..c.clone()
                })
                .collect();
            self.queue_for(at, &stops, source, Some(Aim::Thing(me)), Some(&cause));
        }
        seen.held = now.held;
        seen.shot = now.shot;
        seen.defended = now.defended.shot;
        seen.health = now.health;
        seen.states = now.states;
        seen.finished |= now.finished;
    }

    /// Queues what `me`'s last attack `now` plays as it starts, if it
    /// isn't the one last `seen`, whose end comes first if it's still due.
    fn witness_attack_start(&mut self, me: Target, seen: &mut Seen, now: Attacked, at: When) {
        let Some(attack) = now.last else {
            seen.attack = None;
            return;
        };
        match seen.attack {
            Some((last, _)) if last.started == attack.started => return,
            Some((last, false)) if last.ends <= attack.started => {
                self.play_attack(me, last, now.weapons, |e| &e.end, at);
            }
            _ => {}
        }
        seen.attack = Some((attack, false));
        *self.attacks.entry((me, attack.weapon)).or_default() += 1;
        self.play_attack(me, attack, now.weapons, |e| &e.start, at);
    }

    /// Queues what `me`'s last attack `now` plays as it ends, once it has.
    fn witness_attack_end(&mut self, me: Target, seen: &mut Seen, now: Attacked, at: When) {
        if let (Some(attack), Some((_, ended @ false))) = (now.last, &mut seen.attack)
            && at.time >= attack.ends
        {
            *ended = true;
            self.play_attack(me, attack, now.weapons, |e| &e.end, at);
        }
    }

    /// Queues the commands `of` the effects of `me`'s `attack`, the last it
    /// started with that weapon, among `weapons`.
    fn play_attack(
        &mut self,
        me: Target,
        attack: tgsim::Attack,
        weapons: &[Weapon],
        of: fn(&tgdata::WeaponEffects) -> &Vec<VfxCue>,
        at: When,
    ) {
        let w = attack.weapon;
        let Some(weapon) = weapons.get(w) else {
            return;
        };
        let started = self.attacks.get(&(me, w)).copied().unwrap_or(1);
        let cues: Vec<VfxCue> = (of(&weapon.effects).iter())
            .filter(|c| on_shot(c.every, started - 1))
            .cloned()
            .collect();
        let at = When {
            weapon: Some(w),
            ..at
        };
        self.queue(at, &cues, Source::Thing(me), Some(attack.on));
    }

    /// Queues the commands of `me`'s shot `now`, if it isn't the one it
    /// was `seen` to fire last, but for those of its start and end when
    /// they come `apart` from it.
    fn witness_shot(
        &mut self,
        me: Target,
        seen: Option<(f32, usize)>,
        now: Shot,
        apart: bool,
        at: When,
    ) {
        if now.shot != seen
            && let (Some((_, w)), Some(weapon)) = (now.shot, now.weapon)
        {
            let fired = self.shots.entry((me, w)).or_default();
            let n = *fired;
            *fired += 1;
            let e = &weapon.effects;
            let this_shot = |cues: &[&Vec<VfxCue>]| -> Vec<VfxCue> {
                (cues.iter().copied().flatten())
                    .filter(|c| on_shot(c.every, n))
                    .cloned()
                    .collect()
            };
            let (started, fired, per_target, ended) = (
                this_shot(&[&e.start]),
                this_shot(&[&e.shot]),
                this_shot(&[&e.per_target]),
                this_shot(&[&e.end]),
            );
            let at = When {
                weapon: Some(w),
                ..at
            };
            if !apart {
                self.queue(at, &started, Source::Thing(me), now.target);
            }
            self.queue(at, &fired, Source::Thing(me), now.target);
            // A projectile's are played as it lands.
            if weapon.flight.is_none() {
                for on in per_target_on(weapon, now.applied, now.target) {
                    self.queue(at, &per_target, Source::Thing(me), on);
                }
            }
            if !apart {
                self.queue(at, &ended, Source::Thing(me), now.target);
            }
        }
    }
}

/// A command that plays `vfx` `at` a place, as it is, each time.
fn bare_cue(vfx: Id, at: &str) -> VfxCue {
    VfxCue {
        vfx,
        stop: false,
        at: at.into(),
        location: None,
        attached: false,
        translation: [0.0; 3],
        orientation: [0.0, -1.0, 0.0],
        duration: None,
        delay: 0.0,
        every: 1,
        terrain: None,
        targets: tgdata::Targets::default(),
        stop_on_destructed: false,
        chain: Vec::new(),
        chain_immediate: Vec::new(),
    }
}

/// Keeps up with whether a scripted scene plays, which some effects
/// aren't shown in.
fn follow_film(sim: Res<crate::Sim>, mut effects: ResMut<Effects>) {
    let film = sim.0.triggers.cutscene;
    if effects.film != film {
        effects.set_film(film);
    }
}

pub struct EffectsPlugin;

impl Plugin for EffectsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                follow_film,
                projectiles::fly,
                notice,
                play,
                text::letter,
                text::stand,
                follow,
                tracers::fly_on,
                lay,
                show_by_time,
                fade,
                tint_things,
            )
                .chain()
                // So a model's clock is set before it first plays.
                .before(tgrender::models::pace)
                .after(crate::views::show_packing)
                .after(crate::views::show_units)
                .after(crate::views::show_buildings)
                .after(crate::fog::hide_buildings)
                .after(crate::deliveries::show)
                .run_if(in_state(Screen::Match))
                .run_if(resource_exists::<Effects>),
        );
        app.add_systems(Update, numbers::flip.run_if(in_state(Screen::Match)));
    }
}

/// Queues the audio `weapon`'s per-target commands play for a shot from
/// `from`, by `owner`, aimed at `aimed`: once for each target its visual
/// commands are played on, as heard from it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn per_target_sounds(
    sounds: &mut crate::sound::Sounds,
    time: &Time,
    sim: &tgsim::World,
    ground: &tgmap::Ground,
    weapon: &Weapon,
    applied: &[Target],
    aimed: Option<Aim>,
    from: crate::sound::Spot,
    owner: u32,
) {
    let cues = &weapon.effects.per_target_sounds;
    if cues.is_empty() {
        return;
    }
    for on in per_target_on(weapon, applied, aimed) {
        let to = match on {
            Some(on) => crate::sound::Spot::aimed(sim, ground, on),
            None => from,
        };
        sounds.shot(time, cues, from, to, owner);
    }
}

/// What a shot of `weapon` aimed at `aimed` plays its per-target commands
/// on, once each: every thing it was applied to; failing any, only one
/// without an area aimed at the ground plays them, once there, which shows
/// only those placed there.
fn per_target_on(weapon: &Weapon, applied: &[Target], aimed: Option<Aim>) -> Vec<Option<Aim>> {
    if !applied.is_empty() {
        return applied.iter().map(|&t| Some(Aim::Thing(t))).collect();
    }
    let area = weapon.area > 0.0 || weapon.volley_area > 0.0;
    match aimed {
        Some(Aim::Ground(_)) if !area => vec![aimed],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use tgdata::{
        HealthCue, HealthTrigger, Id, ObjectEffects, Shape, Targets, Vfx, VfxCue, VfxTint, Weapon,
    };

    use tgsim::{Landing, Target};

    use super::follow::*;
    use super::notice::*;
    use super::place::*;
    use super::play::*;
    use super::tint::*;
    use super::*;
    use crate::sound::Spot;
    use crate::ui::visible;

    fn cue(vfx: &str) -> VfxCue {
        VfxCue {
            vfx: Id::from(vfx),
            stop: false,
            at: "SELF".into(),
            location: None,
            attached: true,
            translation: [0.0; 3],
            orientation: [0.0, -1.0, 0.0],
            duration: None,
            delay: 0.0,
            every: 1,
            terrain: None,
            targets: Targets::default(),
            stop_on_destructed: true,
            chain: Vec::new(),
            chain_immediate: Vec::new(),
        }
    }

    fn health(trigger: HealthTrigger, health: f32, vfx: &str) -> HealthCue {
        HealthCue {
            health,
            trigger,
            cue: cue(vfx),
        }
    }

    fn ids(cues: &[HealthCue], run: Vec<usize>) -> Vec<&str> {
        run.into_iter().map(|i| cues[i].cue.vfx.as_str()).collect()
    }

    #[test]
    fn health_effects_play_on_crossing_their_thresholds() {
        let cues = [
            health(HealthTrigger::Below, 0.4, "smoke"),
            health(HealthTrigger::Below, 0.0, "debris"),
            health(HealthTrigger::Above, 0.5, "mended"),
        ];
        assert!(crossed(&cues, 1.0, 0.6).is_empty());
        assert_eq!(ids(&cues, crossed(&cues, 0.6, 0.4)), ["smoke"]);
        assert_eq!(ids(&cues, crossed(&cues, 1.0, 0.0)), ["smoke", "debris"]);
        // Below one already, it doesn't play again until it's back above.
        assert!(crossed(&cues, 0.4, 0.3).is_empty());
        assert_eq!(ids(&cues, crossed(&cues, 0.3, 0.6)), ["mended"]);
        assert_eq!(ids(&cues, crossed(&cues, 0.6, 0.3)), ["smoke"]);
    }

    #[test]
    fn relative_health_effects_play_on_big_changes_and_with_the_rest() {
        let cues = [
            health(HealthTrigger::Below, 0.5, "smoke"),
            health(HealthTrigger::Decrease, 0.3, "jolt"),
            health(HealthTrigger::Increase, 0.3, "patched"),
        ];
        assert_eq!(ids(&cues, crossed(&cues, 1.0, 0.6)), ["jolt"]);
        assert!(crossed(&cues, 1.0, 0.8).is_empty());
        assert_eq!(
            ids(&cues, crossed(&cues, 0.6, 0.5)),
            ["smoke", "jolt", "patched"]
        );
        assert_eq!(ids(&cues, crossed(&cues, 0.2, 0.6)), ["patched"]);
    }

    /// Witnesses a tank, last `seen` at the health it notes, at `health`.
    fn look(effects: &mut Effects, seen: &mut Seen, health: f32) {
        let now = Now {
            states: Vec::new(),
            health,
            shot: None,
            weapon: None,
            target: None,
            applied: &[],
            finished: true,
            held: Vec::new(),
            attack: Attacked::default(),
            defended: Shot::default(),
        };
        effects.witness(Target::Unit(0), "tank", seen, now, at(0.0));
    }

    /// The health commands a tank seen at each of `healths` in turn plays,
    /// each played before the next look.
    fn smoking_after(effects: &mut Effects, healths: &[f32]) -> Vec<(String, bool, Option<Cause>)> {
        let mut seen = Seen {
            health: healths[0],
            ..Seen::default()
        };
        let mut queued = Vec::new();
        for &health in &healths[1..] {
            look(effects, &mut seen, health);
            queued.extend(std::mem::take(&mut effects.queued));
        }
        (queued.into_iter())
            .map(|(_, p)| (p.cue.vfx.to_string(), p.cue.stop, p.cause))
            .collect()
    }

    /// A tank that starts `smoke_tank` at 40% health, `delay` seconds on.
    fn smoking_tank(delay: f32) -> Effects {
        let smoke = VfxCue {
            delay,
            ..cue("smoke_tank")
        };
        let tank = ObjectEffects {
            health: vec![HealthCue {
                health: 0.4,
                trigger: HealthTrigger::Below,
                cue: smoke,
            }],
            ..ObjectEffects::default()
        };
        let mut effects = effects(HashMap::from([(Id::from("tank"), tank)]));
        effects.vfx = Arc::new(HashMap::from([(Id::from("smoke_tank"), vfx(true, None))]));
        effects
    }

    #[test]
    fn health_smoke_stops_as_health_comes_back_above_its_threshold() {
        // As in [effects](../../../../docs/spec/effects.toml#health-effects-last).
        let smoke = |stop| ("smoke_tank".to_string(), stop, Some(Cause::Health(0)));
        let cases: [(&[f32], Vec<_>); 4] = [
            (&[1.0, 0.3, 1.0], vec![smoke(false), smoke(true)]),
            (&[1.0, 0.3, 0.35], vec![smoke(false)]),
            (&[1.0, 0.3, 0.4, 0.2], vec![smoke(false)]),
            (
                &[1.0, 0.3, 0.5, 0.4],
                vec![smoke(false), smoke(true), smoke(false)],
            ),
        ];
        for (healths, played) in cases {
            assert_eq!(
                smoking_after(&mut smoking_tank(0.0), healths),
                played,
                "{healths:?}"
            );
        }
    }

    #[test]
    fn a_buildings_flames_go_out_threshold_by_threshold() {
        let depot = ObjectEffects {
            health: vec![
                health(HealthTrigger::Below, 0.8, "rising_flame"),
                health(HealthTrigger::Below, 0.6, "rising_flame"),
                health(HealthTrigger::Below, 0.0, "boom"),
            ],
            ..ObjectEffects::default()
        };
        let mut effects = effects(HashMap::from([(Id::from("tank"), depot)]));
        effects.vfx = Arc::new(HashMap::from([(Id::from("rising_flame"), vfx(true, None))]));
        let played = smoking_after(&mut effects, &[1.0, 0.3, 0.7]);
        let flame = |stop, i| ("rising_flame".to_string(), stop, Some(Cause::Health(i)));
        // Only the 60% flame goes out at 70%, and one that plays once has
        // nothing to stop.
        assert_eq!(played, [flame(false, 0), flame(false, 1), flame(true, 1)]);
        let played = smoking_after(&mut effects, &[0.0, 1.0]);
        assert_eq!(played, [flame(true, 0), flame(true, 1)]);
    }

    #[test]
    fn a_stop_a_health_command_gives_is_left_to_reach_any() {
        let stop = VfxCue {
            stop: true,
            ..cue("smoke_tank")
        };
        let mut effects = smoking_tank(0.0);
        Arc::make_mut(&mut effects.objects)
            .entry(Id::from("tank"))
            .and_modify(|t| {
                t.health.push(HealthCue {
                    health: 0.9,
                    trigger: HealthTrigger::Above,
                    cue: stop,
                })
            });
        let played = smoking_after(&mut effects, &[1.0, 0.3, 1.0]);
        let smoke = |stop, cause| ("smoke_tank".to_string(), stop, cause);
        let ours = Some(Cause::Health(0));
        assert_eq!(
            played,
            [
                smoke(false, ours.clone()),
                smoke(true, ours),
                smoke(true, None)
            ]
        );
    }

    #[test]
    fn a_health_effect_still_waiting_to_start_never_does_once_healed() {
        let mut effects = smoking_tank(5.0);
        let mut seen = Seen {
            health: 1.0,
            ..Seen::default()
        };
        look(&mut effects, &mut seen, 0.3);
        look(&mut effects, &mut seen, 1.0);
        let left: Vec<_> = (effects.queued.iter()).map(|(_, p)| p.cue.stop).collect();
        assert_eq!(left, [true]);
    }

    #[test]
    fn a_thing_the_map_placed_damaged_plays_what_its_damage_would_have() {
        let depot = ObjectEffects {
            health: vec![
                health(HealthTrigger::Below, 0.8, "flame80"),
                health(HealthTrigger::Below, 0.5, "flame50"),
                health(HealthTrigger::Below, 0.4, "explosion"),
            ],
            ..ObjectEffects::default()
        };
        let mut effects = effects(HashMap::from([(Id::from("depot"), depot)]));
        let now = || Now {
            states: Vec::new(),
            health: 0.5,
            shot: None,
            weapon: None,
            target: None,
            applied: &[],
            finished: true,
            held: Vec::new(),
            attack: Attacked::default(),
            defended: Shot::default(),
        };
        let mut played = |placed| {
            let mut seen = notice::first_seen(&now(), placed);
            effects.witness(Target::Building(0), "depot", &mut seen, now(), at(0.0));
            let queued = std::mem::take(&mut effects.queued);
            (queued.iter().map(|(_, p)| p.cue.vfx.to_string())).collect::<Vec<_>>()
        };
        assert_eq!(played(true), ["flame80", "flame50"]);
        // Made in play at that health, it's no change.
        assert!(played(false).is_empty());
    }

    #[test]
    fn a_sites_lasting_effects_end_with_it_and_work_on_it_puffs_dust() {
        let site = ObjectEffects {
            entered: vec![
                (Id::from("construction"), cue("scaffold")),
                (Id::from(AT_WORK), cue("dust")),
            ],
            left: vec![(Id::from("construction"), cue("teardown"))],
            ..ObjectEffects::default()
        };
        let mut effects = effects(HashMap::from([(Id::from("bunker"), site)]));
        effects.vfx = Arc::new(HashMap::from([(Id::from("scaffold"), vfx(true, None))]));
        let mut seen = Seen {
            health: 0.1,
            ..Seen::default()
        };
        let me = Target::Building(0);
        // Healed in its first second, left alone for three, then finished.
        let looks = [
            (0.0, 0.1, true),
            (tgsim::TICK, 0.2, true),
            (1.0, 0.2, true),
            (4.0, 0.2, true),
            (5.0, 1.0, false),
        ];
        let mut played = Vec::new();
        for (tick, health, site) in looks {
            let now = Now {
                states: if site {
                    vec![Id::from("construction")]
                } else {
                    Vec::new()
                },
                health,
                shot: None,
                weapon: None,
                target: None,
                applied: &[],
                finished: !site,
                held: Vec::new(),
                attack: Attacked::default(),
                defended: Shot::default(),
            };
            effects.witness(me, "bunker", &mut seen, now, at(tick));
            let queued = std::mem::take(&mut effects.queued);
            let cues = queued
                .iter()
                .map(|(_, p)| (p.cue.vfx.to_string(), p.cue.stop));
            played.push(cues.collect::<Vec<_>>());
        }
        let s = |v: &str, stop| (v.to_string(), stop);
        assert_eq!(played[0], [s("scaffold", false)]);
        assert_eq!(played[2], [s("dust", false)]);
        assert_eq!(played[3], []);
        assert_eq!(played[4], [s("scaffold", true), s("teardown", false)]);
    }

    #[test]
    fn states_entered_and_left() {
        let (unpacking, dead) = (Id::from("structure_unpacking"), Id::from("dead"));
        let (before, after) = ([unpacking.clone()], [dead.clone()]);
        let (entered, left) = changes(&before, &after);
        assert_eq!((entered, left), (vec![&dead], vec![&unpacking]));
        let (entered, left) = changes(&after, &after);
        assert!(entered.is_empty() && left.is_empty());
    }

    #[test]
    fn a_frequency_plays_on_the_first_shot_and_every_nth_after() {
        let plays: Vec<u32> = (0..7).filter(|&n| on_shot(3, n)).collect();
        assert_eq!(plays, [0, 3, 6]);
        assert!((0..4).all(|n| on_shot(1, n)));
    }

    #[test]
    fn detail_thins_out_effects_that_arent_critical() {
        assert!(detail_allows(false, 1.0, 0.999));
        assert!(!detail_allows(false, 0.0, 0.0));
        assert!(detail_allows(false, 0.6, 0.5));
        assert!(!detail_allows(false, 0.6, 0.7));
        assert!(detail_allows(true, 0.0, 0.7));
    }

    #[test]
    fn effects_that_last_go_with_the_building_that_made_them() {
        let mut world = bevy::ecs::world::World::new();
        let (view, model) = (world.spawn_empty().id(), world.spawn_empty().id());
        // One that lasts goes with its building, attached to it or not.
        assert_eq!(tie(Some(view), None, true), Some(view));
        assert_eq!(tie(Some(view), Some(model), true), Some(view));
        // One with its own time is left to it, unless it's attached.
        assert_eq!(tie(Some(view), None, false), None);
        assert_eq!(tie(Some(view), Some(model), false), Some(model));
        // With no building still there, only what it's attached to.
        assert_eq!(tie(None, Some(model), true), Some(model));
        assert_eq!(tie(None, None, true), None);
    }

    #[test]
    fn pictures_on_the_ground_come_in_and_go_over_their_fade_times() {
        // In over 10 seconds, staying for good.
        assert_eq!(opacity([10.0, 1.0], 0.0, None), 0.0);
        assert_eq!(opacity([10.0, 1.0], 5.0, None), 0.5);
        assert_eq!(opacity([10.0, 1.0], 60.0, None), 1.0);
        // There at once for 15 seconds, then gone over 5 more.
        assert_eq!(opacity([0.0, 5.0], 15.0, Some(15.0)), 1.0);
        assert_eq!(opacity([0.0, 5.0], 17.5, Some(15.0)), 0.5);
        assert_eq!(opacity([0.0, 5.0], 21.0, Some(15.0)), 0.0);
        // Ended half way in, it goes from there.
        assert_eq!(opacity([10.0, 4.0], 6.0, Some(5.0)), 0.375);
        // With no time to go in, it's gone when its time's up.
        assert_eq!(opacity([0.0, 0.0], 3.0, Some(2.0)), 0.0);
        assert_eq!(opacity([0.0, 0.0], 3.0, None), 1.0);
        // Only what starts with the match skips coming in.
        assert_eq!(fade_in(10.0, 0.0, 0.0), 0.0);
        assert_eq!(fade_in(10.0, 0.0, 0.5), 10.0);
        assert_eq!(fade_in(10.0, 3.0, 0.0), 10.0);
    }

    #[test]
    fn real_time_pictures_on_the_ground_fade_while_the_game_is_paused() {
        use std::time::Duration;
        use tgrender::decals::DecalMaterial;
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(Time::<Real>::default());
        let mut materials = Assets::<DecalMaterial>::default();
        let decal = tgdata::Decal {
            texture: String::new(),
            size: 1.0,
            colour: [1.0; 3],
            lit: false,
            additive: false,
            fade: [2.0, 2.0],
            spin: 0.0,
            layer: 0,
        };
        let mut lay = |real| {
            let material = materials.add(DecalMaterial::default());
            let fading = Fading {
                decal: decal.clone(),
                made: 0.0,
                life: Some(1.0),
                settled: false,
                real,
            };
            (fading, MeshMaterial3d(material))
        };
        let (on_wall, on_game) = (lay(true), lay(false));
        let (wall, game) = (on_wall.1.0.clone(), on_game.1.0.clone());
        world.spawn(on_wall);
        world.spawn(on_game);
        world.insert_resource(materials);
        let alpha = |world: &World, m: &Handle<DecalMaterial>| {
            let materials = world.resource::<Assets<DecalMaterial>>();
            materials.get(m).unwrap().base.base_color.alpha()
        };
        // A second on the wall clock with the game standing still.
        (world.resource_mut::<Time<Real>>()).advance_by(Duration::from_secs(1));
        world.run_system_cached(fade).unwrap();
        assert_eq!(alpha(&world, &wall), 0.5);
        assert_eq!(alpha(&world, &game), 0.0);
        // Its life over, it goes from how far it had come in.
        (world.resource_mut::<Time<Real>>()).advance_by(Duration::from_secs(1));
        world.run_system_cached(fade).unwrap();
        assert_eq!(alpha(&world, &wall), 0.25);
        assert_eq!(alpha(&world, &game), 0.0);
    }

    #[test]
    fn pictures_on_the_ground_move_with_their_thing_and_spin() {
        use std::f32::consts::{FRAC_PI_2, PI};
        let root =
            |x, turn| Transform::from_xyz(x, 0.0, 0.0).with_rotation(Quat::from_rotation_y(turn));
        let lying = |spin, own_way| Lying {
            decal: tgdata::Decal {
                texture: String::new(),
                size: 1.0,
                colour: [1.0; 3],
                lit: false,
                additive: false,
                fade: [0.0; 2],
                spin,
                layer: 0,
            },
            on: Some((
                Entity::PLACEHOLDER,
                OnThing {
                    node: None,
                    point: Transform::IDENTITY,
                    offset: Vec3::ZERO,
                    turn: Quat::IDENTITY,
                },
            )),
            own_way,
            at: root(0.0, 0.0),
            spun: 0.0,
        };
        let placed = |lying: &Lying, x, turn| {
            let (a, b) = (lying.placed(), root(x, turn));
            a.translation.abs_diff_eq(b.translation, 1e-5)
                && a.rotation.angle_between(b.rotation) < 1e-3
        };
        // It turns with its thing, unless it was turned its own way.
        let there = root(5.0, FRAC_PI_2);
        let (mut with, mut own) = (lying(0.0, false), lying(0.0, true));
        assert!(!with.step(Some(&root(0.0, 0.0)), 0.1));
        assert!(with.step(Some(&there), 0.1) && own.step(Some(&there), 0.1));
        assert!(placed(&with, 5.0, FRAC_PI_2));
        assert!(placed(&own, 5.0, 0.0));
        // Clockwise from above, 90 degrees in a tenth of a second here,
        // while its thing is still, and back to its facing as it moves.
        let mut spun = lying(900.0, false);
        assert!(spun.step(Some(&root(0.0, 0.0)), 0.1));
        assert!(placed(&spun, 0.0, -FRAC_PI_2));
        assert!(spun.step(Some(&there), 0.1));
        assert!(placed(&spun, 5.0, FRAC_PI_2));
        // One turned its own way spins on as it moves.
        let mut own = lying(900.0, true);
        own.step(Some(&there), 0.1);
        assert!(placed(&own, 5.0, -FRAC_PI_2));
        // Left behind, it spins on where it was; a paused game stops it.
        own.on = None;
        own.step(None, 0.1);
        assert!(placed(&own, 5.0, PI));
        assert!(!own.step(None, 0.0));
        // A long frame spins it no more than a fifth of a second would.
        let mut slow = lying(450.0, false);
        slow.step(None, 9.0);
        assert!(placed(&slow, 0.0, -FRAC_PI_2));
    }

    #[test]
    fn pictures_that_end_unseen_go_at_once() {
        let shown = Visibility::Inherited;
        assert!(goes_slowly([2.0, 2.0], shown, Some(true)));
        assert!(goes_slowly([2.0, 2.0], shown, None));
        assert!(!goes_slowly([2.0, 0.0], shown, Some(true)));
        assert!(!goes_slowly([2.0, 2.0], shown, Some(false)));
        // One hidden in the fog with an enemy doesn't show as it goes.
        assert!(!goes_slowly([2.0, 2.0], Visibility::Hidden, Some(true)));
    }

    #[test]
    fn terrain_filters_match_their_group() {
        let snow = Id::from("snow");
        assert!(terrain_allows(None, None));
        assert!(terrain_allows(Some(&snow), Some(&Id::from("Snow"))));
        assert!(!terrain_allows(Some(&snow), Some(&Id::from("dirt"))));
        assert!(!terrain_allows(Some(&snow), None));
    }

    fn vfx(permanent: bool, duration: Option<f32>) -> Vfx {
        Vfx {
            category: "VFXMODEL".into(),
            model: None,
            texture_dirs: Vec::new(),
            permanent,
            critical: false,
            duration,
            attached_scale: 0.0,
            never_discard: false,
            night_only: false,
            in_cutscenes: true,
            constant_screen_size: false,
            real_time: false,
            random_orientation: false,
            gyroscope: true,
            tint: None,
            decal: None,
            fitted: None,
            text: None,
            tracer: None,
        }
    }

    #[test]
    fn a_dead_attacker_fires_no_more_but_what_it_hit_still_shows() {
        assert!(play::lost_with_attacker("SELF", Some(0), true));
        assert!(!play::lost_with_attacker("SELF", Some(0), false));
        assert!(!play::lost_with_attacker("TARGET_THING", Some(0), true));
        // Nor is the ground it stood on lost with it.
        assert!(!play::lost_with_attacker("SOURCE_GROUND", Some(0), true));
        // Its own death's effects aren't an attack's.
        assert!(!play::lost_with_attacker("SELF", None, true));
    }

    #[test]
    fn effects_last_their_duration_else_their_animation() {
        let flash = cue("flash");
        assert_eq!(lifetime(&vfx(false, None), &flash, Some(0.5)), Some(0.5));
        assert_eq!(lifetime(&vfx(false, None), &flash, None), Some(0.0));
        assert_eq!(
            lifetime(&vfx(false, Some(2.0)), &flash, Some(0.5)),
            Some(2.0)
        );
        assert_eq!(lifetime(&vfx(true, None), &flash, Some(0.5)), None);
        let timed = VfxCue {
            duration: Some(3.0),
            ..flash
        };
        assert_eq!(lifetime(&vfx(true, Some(2.0)), &timed, None), Some(3.0));
    }

    #[test]
    fn effects_play_on_a_things_point_at_their_own_size() {
        let root = Transform::from_xyz(10.0, 0.0, -5.0)
            .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::splat(2.0));
        let on = OnThing {
            node: None,
            point: Transform::from_xyz(0.0, 1.0, 1.0),
            offset: Vec3::ZERO,
            turn: Quat::IDENTITY,
        };
        let t = on.place(&root);
        assert!(t.translation.distance(Vec3::new(12.0, 2.0, -5.0)) < 1e-5);
        assert_eq!(t.scale, Vec3::ONE);
        assert_eq!(facing([0.0, -1.0, 0.0]), Vec3::Z);
    }

    #[test]
    fn a_turned_effect_keeps_its_turn_from_a_thing_that_turns() {
        let root = Transform::from_rotation(Quat::from_rotation_y(1.0));
        let on = OnThing {
            node: None,
            point: Transform::from_rotation(Quat::from_rotation_x(0.3)),
            offset: Vec3::ZERO,
            turn: Quat::from_rotation_z(0.2),
        };
        let was = on.place(&root).rotation;
        let now = Quat::from_rotation_y(2.0) * was;
        let on = on.turned(was, now);
        let same = |a: Quat, b: Quat| {
            [Vec3::X, Vec3::Y]
                .iter()
                .all(|&v| (a * v).distance(b * v) < 1e-5)
        };
        assert!(same(on.place(&root).rotation, now));
        assert!(!same(was, now));
        // Its thing turning turns it as far.
        let further = Quat::from_rotation_y(0.5);
        let root = Transform::from_rotation(further * root.rotation);
        assert!(same(on.place(&root).rotation, further * now));
    }

    #[test]
    fn models_stand_upright_along_their_heading() {
        // On a point lying on its side, turned a quarter turn about.
        use std::f32::consts::FRAC_PI_2;
        let lying = Quat::from_rotation_y(FRAC_PI_2) * Quat::from_rotation_z(FRAC_PI_2);
        let stood = upright(lying * Vec3::Z);
        assert!((stood * Vec3::Z).distance(Vec3::X) < 1e-5);
        assert!((stood * Vec3::Y).distance(Vec3::Y) < 1e-5);
        // Pitched with a heading up a slope, but not rolled.
        let up = Vec3::new(0.0, 1.0, 1.0).normalize();
        let stood = upright(up);
        assert!((stood * Vec3::Z).distance(up) < 1e-5);
        assert!((stood * Vec3::X).y.abs() < 1e-5);
        assert_eq!(upright(Vec3::Y), Quat::IDENTITY);
    }

    #[test]
    fn effects_for_the_night_show_only_while_it_is_night() {
        let mut app = App::new();
        app.insert_resource(effects(HashMap::new()))
            .add_systems(Update, show_by_time);
        let effect = || Effect {
            vfx: Id::from("lit_window"),
            by: None,
            cause: None,
            ends: None,
            real: false,
            discard: false,
        };
        let world = app.world_mut();
        let nightly = world.spawn((effect(), NightOnly, visible(false))).id();
        let always = world.spawn((effect(), Visibility::Inherited)).id();
        let shown = |app: &App, e| *app.world().get::<Visibility>(e).unwrap();
        app.world_mut().resource_mut::<Effects>().set_night(true);
        app.update();
        assert_eq!(shown(&app, nightly), Visibility::Inherited);
        app.world_mut().resource_mut::<Effects>().set_night(false);
        app.update();
        assert_eq!(shown(&app, nightly), Visibility::Hidden);
        assert_eq!(shown(&app, always), Visibility::Inherited);
    }

    #[test]
    fn lights_hidden_with_their_vehicle_stay_hidden_at_night() {
        let mut app = App::new();
        app.insert_resource(effects(HashMap::new()))
            .insert_resource(crate::Sim(crate::orders::testing::fresh()))
            .init_resource::<crate::fog::Fog>()
            .init_resource::<Time>()
            .init_resource::<Time<Real>>()
            .add_systems(Update, (follow, show_by_time).chain());
        app.world_mut().resource_mut::<Effects>().set_night(true);
        let world = app.world_mut();
        let vehicle = world.spawn((Transform::default(), visible(false))).id();
        let effect = || Effect {
            vfx: Id::from("headlight_01"),
            by: None,
            cause: None,
            ends: None,
            real: false,
            discard: false,
        };
        let on = OnThing {
            node: None,
            point: Transform::IDENTITY,
            offset: Vec3::ZERO,
            turn: Quat::IDENTITY,
        };
        let light = Follow {
            anchor: vehicle,
            on,
            gyroscope: false,
        };
        let spot = (Transform::default(), visible(true));
        let light = world.spawn((effect(), NightOnly, light, spot)).id();
        let pool = (effect(), NightOnly, Tied(vehicle), spot);
        let pool = world.spawn(pool).id();
        let shown = |app: &App| [light, pool].map(|e| *app.world().get::<Visibility>(e).unwrap());
        app.update();
        assert_eq!(shown(&app), [Visibility::Hidden; 2]);
        app.world_mut().entity_mut(vehicle).insert(visible(true));
        app.update();
        assert_eq!(shown(&app), [Visibility::Inherited; 2]);
        app.world_mut().resource_mut::<Effects>().set_night(false);
        app.update();
        assert_eq!(shown(&app), [Visibility::Hidden; 2]);
    }

    #[test]
    fn remembered_things_show_only_the_effects_that_outlast_sight() {
        use crate::fog::{Fog, Look};
        use tgsim::Seen;
        let mut app = App::new();
        app.insert_resource(effects(HashMap::new()))
            .insert_resource(crate::Sim(crate::orders::testing::fresh()))
            .insert_resource(Fog::of(Seen::Explored, Look::Remembered))
            .init_resource::<Time>()
            .init_resource::<Time<Real>>()
            .add_systems(Update, follow);
        let world = app.world_mut();
        let spot = (Transform::default(), visible(true));
        let tree = world.spawn(spot).id();
        let town = world.spawn(spot).id();
        let mut on = |by, view| {
            let effect = || Effect {
                vfx: Id::from("lit_window"),
                by: Some(by),
                cause: None,
                ends: None,
                real: false,
                discard: false,
            };
            let kept = world.spawn((effect(), Tied(view), spot)).id();
            let hidden = (effect(), Tied(view), InSight(by), spot);
            [kept, world.spawn(hidden).id()]
        };
        let building = on(Subject::Thing(Target::Building(0)), town);
        let scenery = on(Subject::Scenery(tree), tree);
        let shown = |app: &App, on: [Entity; 2]| {
            on.map(|e| *app.world().get::<Visibility>(e).unwrap() != Visibility::Hidden)
        };
        app.update();
        assert_eq!(shown(&app, building), [true, false]);
        assert_eq!(shown(&app, scenery), [true, false]);
        // All are back in the frame it comes into sight.
        app.insert_resource(Fog::of(Seen::Visible, Look::Shown));
        app.update();
        assert_eq!(shown(&app, building), [true, true]);
        assert_eq!(shown(&app, scenery), [true, true]);
    }

    #[test]
    fn effects_the_game_or_a_property_ends_dont_outlast_sight() {
        let detached = |vfx| VfxCue {
            attached: false,
            ..cue(vfx)
        };
        let kept = VfxCue {
            stop_on_destructed: false,
            ..cue("lamp")
        };
        let template = ObjectEffects {
            created: vec![cue("name")],
            constructed: vec![cue("window"), kept, detached("dirt")],
            entered: vec![(Id::from("idle"), cue("flag"))],
            health: vec![
                health(HealthTrigger::Below, 0.5, "smoke"),
                health(HealthTrigger::Decrease, 0.3, "crack"),
            ],
            ..ObjectEffects::default()
        };
        let mut effects = effects(HashMap::from([(Id::from("town"), template)]));
        let lasting = ["name", "window", "lamp", "dirt", "flag", "smoke", "crack"];
        effects.vfx = Arc::new(lasting.map(|v| (Id::from(v), vfx(true, None))).into());
        let held = Id::from("burning");
        (effects.properties).insert(held.clone(), vec![cue("sparks")]);
        let me = Target::Building(0);
        effects.create(Source::Thing(me), "town", at(0.0));
        let mut seen = Seen {
            health: 1.0,
            ..Seen::default()
        };
        let now = Now {
            states: vec![Id::from("idle")],
            health: 0.4,
            shot: None,
            weapon: None,
            target: None,
            applied: &[],
            finished: true,
            held: vec![held],
            attack: Attacked::default(),
            defended: Shot::default(),
        };
        effects.witness(me, "town", &mut seen, now, at(0.0));
        let outlasting = |lasts| -> Vec<&str> {
            (effects.queued.iter())
                .filter(|(_, p)| p.outlasts_sight(lasts))
                .map(|(_, p)| p.cue.vfx.as_str())
                .collect()
        };
        assert_eq!(effects.queued.len(), 8);
        assert_eq!(outlasting(true), ["name", "crack", "lamp", "dirt"]);
        assert!(outlasting(false).is_empty());
    }

    #[test]
    fn effects_kept_out_of_scripted_scenes_hide_while_one_plays() {
        let mut app = App::new();
        app.insert_resource(effects(HashMap::new()))
            .add_systems(Update, show_by_time);
        let effect = Effect {
            vfx: Id::from("speed_decal"),
            by: None,
            cause: None,
            ends: None,
            real: false,
            discard: false,
        };
        let unfilmed = app
            .world_mut()
            .spawn((effect, NotInFilm, visible(true)))
            .id();
        let shown = |app: &App| *app.world().get::<Visibility>(unfilmed).unwrap();
        app.world_mut().resource_mut::<Effects>().set_film(true);
        app.update();
        assert_eq!(shown(&app), Visibility::Hidden);
        app.world_mut().resource_mut::<Effects>().set_film(false);
        app.update();
        assert_eq!(shown(&app), Visibility::Inherited);
    }

    #[test]
    fn effects_on_things_show_with_them_and_for_the_night_only_at_night() {
        use Visibility::{Hidden, Inherited, Visible};
        assert_eq!(shown_with(Visible, true), Inherited);
        assert_eq!(shown_with(Inherited, true), Inherited);
        assert_eq!(shown_with(Visible, false), Hidden);
        assert_eq!(shown_with(Hidden, true), Hidden);
    }

    fn effects(objects: HashMap<Id, ObjectEffects>) -> Effects {
        Effects {
            vfx: Arc::default(),
            objects: Arc::new(objects),
            operations: HashMap::new(),
            properties: HashMap::new(),
            bones: HashMap::new(),
            decals: DecalCache::default(),
            lines: LineCache::default(),
            groups: Vec::new(),
            side: 0,
            queued: Vec::new(),
            shots: HashMap::new(),
            attacks: HashMap::new(),
            landed: None,
            flying: HashMap::new(),
            spreads: HashMap::new(),
            gravity: 0.0,
            operated: None,
            numbers: tgdata::DamageNumbers::default(),
            dealt: 0,
            row: None,
            shown: 0,
            aim: 0.65,
            detail: 1.0,
            night: false,
            film: false,
            at_work: Some(2.5),
            rng: Random::new(1),
        }
    }

    fn at(time: f32) -> When {
        When {
            at: f64::from(time),
            time,
            weapon: None,
            landed: None,
        }
    }

    fn gun(effects: tgdata::WeaponEffects, flight: bool) -> Weapon {
        Weapon {
            definition: None,
            id: None,
            performed: false,
            defends: false,
            range: 10.0,
            min_range: 0.0,
            recharge: 1.0,
            mana_cost: 0.0,
            area: 0.0,
            max_targets: 0,
            full_within: 0.0,
            edge_damage: 1.0,
            volley_area: 0.0,
            target_location: false,
            targets: Targets::default(),
            hits: Vec::new(),
            centred_on_user: false,
            animation: None,
            idle_animation: None,
            turret_point: None,
            aimed_by: None,
            spawn_position: [0.0; 3],
            spawn_point: None,
            sounds: Vec::new(),
            effects,
            projectile: Some(Id::from("shell")),
            flight: flight.then_some(tgdata::Flight {
                kind: tgdata::FlightKind::Straight,
                speed: 50.0,
                life: 0.0,
            }),
            bombard: false,
            vorpal: false,
            spell: false,
            enchanting: false,
            choice: Default::default(),
            shown: Default::default(),
        }
    }

    #[test]
    fn per_target_audio_is_heard_from_each_thing_a_shot_is_applied_to() {
        let sim = crate::orders::testing::fresh();
        let mut weapon_effects = tgdata::WeaponEffects::default();
        weapon_effects.per_target_sounds.push(tgdata::Cue {
            audio: Id::from("thud"),
            at: "TARGET_THING".into(),
            delay: 0.0,
            looping: false,
            every: 1,
        });
        let shot = gun(weapon_effects, false);
        let ground = tgmap::Ground::from_heights(vec![0.0; 4]);
        let heard = |applied: &[Target], aimed: Aim| {
            let mut sounds = crate::sound::Sounds::of(Arc::default(), &[]);
            let time = Time::<()>::default();
            let from = [0.0, 0.0].into();
            per_target_sounds(
                &mut sounds,
                &time,
                &sim,
                &ground,
                &shot,
                applied,
                Some(aimed),
                from,
                1,
            );
            sounds.heard_from()
        };
        let (one, two) = (Target::Unit(0), Target::Unit(1));
        let [at_one, at_two] = [one, two].map(|t| Some(Spot::Ground(sim.position(t))));
        assert_eq!(heard(&[one, two], Aim::Thing(one)), [at_one, at_two]);
        assert_eq!(heard(&[], Aim::Thing(one)), []);
        let spot = [5.0, 6.0];
        assert_eq!(heard(&[], Aim::Ground(spot)), [Some(Spot::Ground(spot))]);
    }

    #[test]
    fn per_target_effects_play_once_for_each_thing_a_shot_is_applied_to() {
        let mut effects = effects(HashMap::new());
        let mut weapon_effects = tgdata::WeaponEffects::default();
        weapon_effects.per_target.push(cue("spark"));
        let shell = Weapon {
            area: 4.0,
            ..gun(weapon_effects.clone(), true)
        };
        let me = Target::Unit(0);
        let (one, two) = (Target::Unit(1), Target::Unit(2));
        let mut land = |weapon: &Weapon, target, applied: Vec<Target>| {
            effects.queued.clear();
            let landing = Landing {
                time: 9.0,
                lands: 9.0,
                from: Some(me),
                by: 1,
                weapon: Some(0),
                shot: Default::default(),
                target,
                at: [5.0, 6.0],
                applied,
            };
            effects.land(&landing, weapon, 9.0);
            (effects.queued.iter())
                .map(|(_, p)| p.target)
                .collect::<Vec<_>>()
        };
        let ground = Aim::Ground([5.0, 6.0]);
        // An area shot on each thing it catches, never on the spot.
        let things = [Some(Aim::Thing(one)), Some(Aim::Thing(two))];
        assert_eq!(land(&shell, ground, vec![one, two]), things);
        assert_eq!(land(&shell, ground, Vec::new()), []);
        // One without an area, at the ground, once there.
        let shot = gun(weapon_effects, true);
        assert_eq!(land(&shot, ground, Vec::new()), [Some(ground)]);
        // At a thing gone by the time it lands, none.
        assert_eq!(land(&shot, Aim::Thing(one), Vec::new()), []);
        assert_eq!(
            land(&shot, Aim::Thing(one), vec![one]),
            [Some(Aim::Thing(one))]
        );
    }

    #[test]
    fn a_units_defender_shots_play_apart_from_its_own() {
        // `combat#defender-on-a-unit`
        let mut effects = effects(HashMap::new());
        let mut own = tgdata::WeaponEffects::default();
        own.start.push(cue("muzzle"));
        let mut flak = tgdata::WeaponEffects::default();
        flak.start.push(cue("flak"));
        let (cannon, guns) = (gun(own, false), gun(flak, false));
        let mut seen = Seen {
            health: 1.0,
            ..Seen::default()
        };
        for tick in [1.0, 2.0] {
            let now = Now {
                states: Vec::new(),
                health: 1.0,
                shot: Some((1.0, 0)),
                weapon: Some(&cannon),
                target: None,
                applied: &[],
                finished: false,
                held: Vec::new(),
                attack: Attacked::default(),
                defended: Shot {
                    shot: Some((tick, 1)),
                    weapon: Some(&guns),
                    target: Some(Aim::Thing(Target::Unit(1))),
                    applied: &[],
                },
            };
            effects.witness(Target::Unit(0), "ship", &mut seen, now, at(tick));
        }
        let queued: Vec<String> = (effects.queued.iter())
            .map(|(_, p)| p.cue.vfx.to_string())
            .collect();
        assert_eq!(queued, ["muzzle", "flak", "flak"]);
    }

    #[test]
    fn shots_queue_attacks_by_frequency_and_projectiles_on_landing() {
        let shell = ObjectEffects {
            destroyed: vec![cue("boom")],
            ..ObjectEffects::default()
        };
        let mut effects = effects(HashMap::from([(Id::from("shell"), shell)]));
        let mut weapon_effects = tgdata::WeaponEffects::default();
        weapon_effects.start.push(cue("muzzle"));
        weapon_effects.shot.push(VfxCue {
            every: 2,
            delay: 0.5,
            ..cue("tracer")
        });
        weapon_effects.per_target.push(cue("spark"));
        let me = Target::Unit(0);
        let mut seen = Seen {
            health: 1.0,
            ..Seen::default()
        };
        let shooting = |weapon: &Weapon, effects: &mut Effects, seen: &mut Seen, tick| {
            let now = Now {
                states: Vec::new(),
                health: 1.0,
                shot: Some((tick, 0)),
                weapon: Some(weapon),
                target: Some(Aim::Thing(Target::Unit(1))),
                applied: &[Target::Unit(1)],
                finished: false,
                held: Vec::new(),
                attack: Attacked::default(),
                defended: Shot::default(),
            };
            effects.witness(me, "tank", seen, now, at(tick));
        };
        // Fired directly, its per-target effects play with the shot.
        let direct = gun(weapon_effects.clone(), false);
        for tick in [1.0, 2.0, 3.0] {
            shooting(&direct, &mut effects, &mut seen, tick);
        }
        let queued = |effects: &Effects| -> Vec<(f64, String, Source)> {
            (effects.queued.iter())
                .map(|(t, p)| (*t, p.cue.vfx.to_string(), p.source))
                .collect()
        };
        let thing = Source::Thing(me);
        let q = |t: f64, v: &str, s| (t, v.to_string(), s);
        assert_eq!(
            queued(&effects),
            [
                q(1.0, "muzzle", thing),
                q(1.5, "tracer", thing),
                q(1.0, "spark", thing),
                q(2.0, "muzzle", thing),
                q(2.0, "spark", thing),
                q(3.0, "muzzle", thing),
                q(3.5, "tracer", thing),
                q(3.0, "spark", thing),
            ]
        );
        // A projectile's land with it, where it landed.
        effects.queued.clear();
        let shelled = gun(weapon_effects, true);
        shooting(&shelled, &mut effects, &mut seen, 4.0);
        assert_eq!(queued(&effects), [q(4.0, "muzzle", thing)]);
        let landing = Landing {
            time: 9.0,
            lands: 9.0,
            from: Some(me),
            by: 1,
            weapon: Some(0),
            shot: Default::default(),
            target: Aim::Thing(Target::Unit(1)),
            at: [5.0, 6.0],
            applied: vec![Target::Unit(1)],
        };
        effects.land(&landing, &shelled, 9.0);
        let landed: Vec<_> = (effects.queued[1..].iter())
            .map(|(_, p)| (p.cue.vfx.as_str(), p.source, p.time, p.landed))
            .collect();
        assert_eq!(
            landed,
            [
                ("boom", Source::Projectile(Some(me)), 9.0, Some([5.0, 6.0])),
                ("spark", thing, 9.0, None),
            ]
        );
    }

    #[test]
    fn entering_a_state_or_being_finished_plays_its_effects_once() {
        let depot = ObjectEffects {
            entered: vec![(Id::from("structure_unpacking"), cue("dust"))],
            constructed: vec![cue("lights")],
            destroyed: vec![cue("collapse")],
            ..ObjectEffects::default()
        };
        let mut effects = effects(HashMap::from([(Id::from("depot"), depot)]));
        let mut seen = Seen {
            health: 1.0,
            ..Seen::default()
        };
        let me = Target::Building(0);
        let states = [
            vec!["structure_unpacking"],
            vec!["structure_unpacking"],
            vec![],
            vec![],
            vec![DEAD],
        ];
        for states in states {
            let states: Vec<Id> = states.into_iter().map(Id::from).collect();
            let now = Now {
                finished: states.is_empty(),
                states,
                health: 1.0,
                shot: None,
                weapon: None,
                target: None,
                applied: &[],
                held: Vec::new(),
                attack: Attacked::default(),
                defended: Shot::default(),
            };
            effects.witness(me, "depot", &mut seen, now, at(0.0));
        }
        let queued: Vec<&str> = (effects.queued.iter())
            .map(|(_, p)| p.cue.vfx.as_str())
            .collect();
        assert_eq!(queued, ["dust", "lights", "collapse"]);
    }

    #[test]
    fn a_unit_plays_its_complete_effects_at_once_and_ends_them_as_it_dies() {
        let kept = VfxCue {
            stop_on_destructed: false,
            ..cue("lamp")
        };
        let ship = ObjectEffects {
            constructed: vec![cue("flag"), kept],
            destroyed: vec![cue("sinking")],
            ..ObjectEffects::default()
        };
        let mut effects = effects(HashMap::from([(Id::from("ship"), ship)]));
        effects.vfx = Arc::new(HashMap::from([
            (Id::from("flag"), vfx(true, None)),
            (Id::from("lamp"), vfx(true, None)),
        ]));
        let mut seen = Seen {
            health: 1.0,
            ..Seen::default()
        };
        for states in [vec![], vec![Id::from(DEAD)]] {
            let now = Now {
                states,
                health: 1.0,
                shot: None,
                weapon: None,
                target: None,
                applied: &[],
                finished: true,
                held: Vec::new(),
                attack: Attacked::default(),
                defended: Shot::default(),
            };
            effects.witness(Target::Unit(0), "ship", &mut seen, now, at(0.0));
        }
        let queued: Vec<(&str, bool)> = (effects.queued.iter())
            .map(|(_, p)| (p.cue.vfx.as_str(), p.cue.stop))
            .collect();
        let played = [("flag", false), ("lamp", false)];
        let ended = [("flag", true), ("sinking", false)];
        assert_eq!(queued, [played, ended].concat());
    }

    #[test]
    fn a_property_shows_its_effects_on_what_holds_it_until_it_goes() {
        let mut effects = effects(HashMap::new());
        let radiation = Id::from("radiation");
        (effects.properties).insert(radiation.clone(), vec![cue("sparks")]);
        let me = Target::Unit(0);
        let mut seen = Seen {
            health: 1.0,
            ..Seen::default()
        };
        let mut witness = |effects: &mut Effects, held| {
            let now = Now {
                states: Vec::new(),
                health: 1.0,
                shot: None,
                weapon: None,
                target: None,
                applied: &[],
                finished: false,
                held,
                attack: Attacked::default(),
                defended: Shot::default(),
            };
            effects.witness(me, "tank", &mut seen, now, at(0.0));
            (effects.queued.iter())
                .map(|(_, p)| (p.cue.vfx.to_string(), p.cue.stop, p.target, p.cause.clone()))
                .collect::<Vec<_>>()
        };
        let held = Some(Cause::Holding(radiation.clone()));
        let start = (
            "sparks".to_string(),
            false,
            Some(Aim::Thing(me)),
            held.clone(),
        );
        let stop = ("sparks".to_string(), true, Some(Aim::Thing(me)), held);
        assert_eq!(
            witness(&mut effects, vec![radiation.clone()]),
            std::slice::from_ref(&start)
        );
        assert_eq!(witness(&mut effects, vec![radiation]), [start]);
        // Gone before its effects began, they never do.
        assert_eq!(witness(&mut effects, vec![]), [stop]);
    }

    #[test]
    fn the_strongest_tint_shows_and_one_it_hid_carries_on_after() {
        let tint = |colour, rise, priority| VfxTint {
            colour,
            max: 1.0,
            rise,
            fall: 0.0,
            repeating: false,
            priority,
        };
        let (weak, strong, other) = (Id::from("weak"), Id::from("strong"), Id::from("other"));
        let weak = (&weak, tint([0.0; 3], 2.0, 0), false);
        let strong = (&strong, tint([0.5; 3], 0.0, 1), true);
        let other = (&other, tint([0.25; 3], 0.0, 0), false);
        let mut t = Tinting::default();
        assert_eq!(t.colour(&[weak], [0.0, 50.0]), Some([1.0; 3]));
        // The strong one runs on the wall clock, the weak on game time.
        assert_eq!(t.colour(&[weak, strong], [1.0, 60.0]), Some([0.5; 3]));
        assert_eq!(t.colour(&[weak], [1.5, 70.0]), Some([0.25; 3]));
        assert_eq!(t.colour(&[], [2.0, 80.0]), None);
        assert!(t.since.is_empty());
        // Of equal ones, the first.
        assert_eq!(t.colour(&[other, weak], [3.0, 90.0]), Some([0.25; 3]));
    }

    #[test]
    fn a_building_shows_the_tints_its_states_start_the_weightiest_over() {
        let tinted = |rgb, priority| Vfx {
            category: "VFXTINTMODIFIER".into(),
            real_time: true,
            tint: Some(VfxTint {
                colour: [rgb; 3],
                max: 1.0,
                rise: 0.0,
                fall: 0.0,
                repeating: true,
                priority,
            }),
            ..vfx(true, None)
        };
        let building = ObjectEffects {
            entered: vec![
                (Id::from("out_of_supply"), cue("grey")),
                (Id::from("under_siege"), cue("red")),
                (Id::from("construction"), cue("scaffold")),
            ],
            left: vec![(
                Id::from("out_of_supply"),
                VfxCue {
                    stop: true,
                    ..cue("grey")
                },
            )],
            ..ObjectEffects::default()
        };
        let mut effects = effects(HashMap::from([(Id::from("depot"), building)]));
        effects.vfx = Arc::new(HashMap::from([
            (Id::from("grey"), tinted(0.5, 0)),
            (Id::from("red"), tinted(0.25, 1)),
            (Id::from("scaffold"), vfx(true, None)),
        ]));
        let sim = crate::orders::testing::fresh();
        let me = Target::Building(0);
        let shown = |states: &[&str]| {
            let seen = Seen {
                states: states.iter().map(|&s| Id::from(s)).collect(),
                ..Seen::default()
            };
            let tints = effects.tints(&sim, me, &Id::from("depot"), &seen);
            let ids: Vec<String> = tints.iter().map(|(id, ..)| id.to_string()).collect();
            (ids, Tinting::default().colour(&tints, [0.0, 0.0]))
        };
        assert_eq!(shown(&["structure_normal", "construction"]), (vec![], None));
        let grey = shown(&["structure_normal", "out_of_supply"]);
        assert_eq!(grey, (vec!["grey".into()], Some([0.5; 3])));
        let both = shown(&["out_of_supply", "UNDER_SIEGE"]);
        assert_eq!(both, (vec!["grey".into(), "red".into()], Some([0.25; 3])));
        // Another template's states start nothing.
        let seen = Seen {
            states: vec![Id::from("under_siege")],
            ..Seen::default()
        };
        assert!(
            effects
                .tints(&sim, me, &Id::from("bunker"), &seen)
                .is_empty()
        );
    }

    #[test]
    fn being_created_plays_a_templates_effects_for_it() {
        let wreck = ObjectEffects {
            created: vec![cue("smoke")],
            ..ObjectEffects::default()
        };
        let mut effects = effects(HashMap::from([(Id::from("wreck"), wreck)]));
        let scenery = Source::Scenery(Entity::PLACEHOLDER);
        effects.create(scenery, "wreck", at(0.0));
        effects.create(scenery, "rock", at(0.0));
        let queued: Vec<(&str, Source)> = (effects.queued.iter())
            .map(|(_, p)| (p.cue.vfx.as_str(), p.source))
            .collect();
        assert_eq!(queued, [("smoke", scenery)]);
    }

    #[test]
    fn hits_land_on_the_edge_facing_the_attacker() {
        let circle = Shape::Circle { radius: 2.0 };
        let rect = Shape::Rect {
            width: 2.0,
            height: 6.0,
        };
        let north = Vec2::Y;
        assert_eq!(edge(circle, north, Vec2::X), 2.0);
        assert_eq!(edge(Shape::Point, north, Vec2::X), 0.0);
        // Across a target facing north, half its width; along, half its
        // length; corner-on, as far as the nearer side.
        assert!((edge(rect, north, Vec2::X) - 1.0).abs() < 1e-5);
        assert!((edge(rect, north, -Vec2::Y) - 3.0).abs() < 1e-5);
        let diagonal = Vec2::ONE.normalize();
        assert!((edge(rect, north, diagonal) - 2f32.sqrt()).abs() < 1e-5);
    }

    #[test]
    fn hits_land_at_the_attackers_aim_height_within_the_target() {
        let tank = [0.0, 3.0];
        // A tank's hit on a tall building, at two thirds of the tank.
        assert!((hit_height(0.65, Some(tank), [0.0, 12.0]) - 1.95).abs() < 1e-5);
        // A tall ship's on a low jeep, on the jeep's top.
        assert_eq!(hit_height(0.65, Some([0.0, 20.0]), [0.0, 1.5]), 1.5);
        assert!((hit_height(0.5, None, [0.0, 4.0]) - 2.0).abs() < 1e-5);
    }

    #[test]
    fn target_effects_of_a_shot_at_the_ground_play_only_on_the_ground() {
        let spot = Aim::Ground([5.0, 6.0]);
        let on = |at: &str| on_target(at, spot);
        assert_eq!(on("TARGET_GROUND"), Some(OnTarget::Ground([5.0, 6.0])));
        assert_eq!(on("TARGET_THING"), None);
        assert_eq!(on("TARGET_HIT_POSITION"), None);
    }

    #[test]
    fn target_effects_of_a_shot_at_a_thing_play_on_it() {
        let tank = Target::Unit(2);
        for at in ["TARGET_THING", "TARGET_GROUND", "TARGET_HIT_POSITION"] {
            assert_eq!(on_target(at, Aim::Thing(tank)), Some(OnTarget::Thing(tank)));
        }
    }

    #[test]
    fn an_attack_plays_its_start_and_end_apart_from_its_shot() {
        let mut effects = effects(HashMap::new());
        let weapons = [gun(
            tgdata::WeaponEffects {
                start: vec![cue("draw")],
                shot: vec![cue("flash")],
                end: vec![cue("lower")],
                ..tgdata::WeaponEffects::default()
            },
            false,
        )];
        let on = Aim::Thing(Target::Unit(1));
        let mut seen = Seen::default();
        let mut look = |tick, started, ends, shot: Option<f32>| {
            let now = Now {
                states: Vec::new(),
                health: 0.0,
                shot: shot.map(|t| (t, 0)),
                weapon: Some(&weapons[0]),
                target: Some(on),
                applied: &[],
                finished: false,
                held: Vec::new(),
                attack: Attacked {
                    last: Some(tgsim::Attack {
                        started,
                        ends,
                        weapon: 0,
                        on,
                    }),
                    weapons: &weapons,
                },
                defended: Shot::default(),
            };
            effects.witness(Target::Unit(0), "mortar", &mut seen, now, at(tick));
            (std::mem::take(&mut effects.queued).iter())
                .map(|(_, p)| p.cue.vfx.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(look(0.0, 0.0, 3.0, None), ["draw"]);
        assert_eq!(look(1.0, 0.0, 3.0, None), [""; 0]);
        assert_eq!(look(2.0, 0.0, 3.0, Some(1.5)), ["flash"]);
        assert_eq!(look(3.0, 0.0, 3.0, Some(1.5)), ["lower"]);
        assert_eq!(look(4.0, 0.0, 3.0, Some(1.5)), [""; 0]);
        // Over by the time the next is seen, one still ends first.
        assert_eq!(look(5.0, 5.0, 6.0, Some(1.5)), ["draw"]);
        assert_eq!(look(6.5, 6.0, 7.0, Some(1.5)), ["lower", "draw"]);
        // Cut short, it never does.
        assert_eq!(look(9.0, 6.0, f32::INFINITY, Some(1.5)), [""; 0]);
    }

    #[test]
    fn shots_queue_their_effects_on_what_they_were_aimed_at() {
        let mut effects = effects(HashMap::new());
        let mut weapon_effects = tgdata::WeaponEffects::default();
        weapon_effects.shot.push(cue("impact"));
        let rifle = gun(weapon_effects.clone(), false);
        let me = Target::Unit(0);
        let mut seen = Seen::default();
        let aims = [Aim::Ground([1.0, 2.0]), Aim::Thing(Target::Unit(1))];
        for (tick, aim) in aims.into_iter().enumerate() {
            let now = Now {
                states: Vec::new(),
                health: 0.0,
                shot: Some((tick as f32, 0)),
                weapon: Some(&rifle),
                target: Some(aim),
                applied: &[],
                finished: false,
                held: Vec::new(),
                attack: Attacked::default(),
                defended: Shot::default(),
            };
            effects.witness(me, "rifleman", &mut seen, now, at(tick as f32));
        }
        let targets: Vec<_> = effects.queued.iter().map(|(_, p)| p.target).collect();
        assert_eq!(targets, aims.map(Some));
        // A projectile fired at no thing lands on the spot it was fired at.
        effects.queued.clear();
        let shell = gun(weapon_effects, true);
        let landing = Landing {
            time: 9.0,
            lands: 9.0,
            from: Some(me),
            by: 1,
            weapon: Some(0),
            shot: Default::default(),
            target: Aim::Ground([5.0, 6.0]),
            at: [5.0, 6.0],
            applied: Vec::new(),
        };
        Arc::make_mut(&mut effects.objects).insert(
            Id::from("shell"),
            ObjectEffects {
                destroyed: vec![cue("boom")],
                ..ObjectEffects::default()
            },
        );
        effects.land(&landing, &shell, 9.0);
        let targets: Vec<_> = effects.queued.iter().map(|(_, p)| p.target).collect();
        assert_eq!(targets, [Some(Aim::Ground([5.0, 6.0]))]);
    }

    #[test]
    fn a_duration_stretches_the_models_animation_to_it() {
        let stretched = VfxCue {
            duration: Some(4.0),
            ..cue("smoke")
        };
        assert_eq!(rate(&vfx(false, None), &stretched, Some(2.0)), Some(0.5));
        assert_eq!(
            rate(&vfx(false, Some(1.0)), &cue("smoke"), Some(2.0)),
            Some(2.0)
        );
        assert_eq!(rate(&vfx(false, None), &cue("smoke"), Some(2.0)), None);
        assert_eq!(rate(&vfx(false, None), &stretched, None), None);
    }
}
