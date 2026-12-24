//! Keeping effects with what they're on, by night only where they're
//! for the night, and fading them in and out.

use bevy::prelude::*;
use tgdata::Decal;
use tgrender::Playing as Rigged;
use tgrender::decals::{DecalMaterial, decal_colour, drape};
use tgrender::screen::{OnScreen, ScreenTest};
use tgrender::space::map_point;
use tgsim::{Seen, Target};

use crate::fog::{Fog, Look};
use crate::ui::visible;
use crate::views::BuildingView;
use crate::{Loaded, Sim};

use super::{
    Effect, Effects, Follow, InSight, NightOnly, NotInFilm, OnThing, Stopped, Subject, Tied,
};

/// A picture laid on the ground that takes time to show or to go.
#[derive(Component)]
pub(super) struct Fading {
    pub(super) decal: Decal,
    pub(super) made: f64,
    /// Seconds it lasts before it starts to go, for one that does.
    pub(super) life: Option<f32>,
    /// It's shown in full and stays so, with nothing left to change.
    pub(super) settled: bool,
    /// `made` and `life` are on the wall clock rather than the game's.
    pub(super) real: bool,
}

/// The most game seconds a picture spins by in one frame.
const LONGEST_SPIN: f32 = 0.2;

/// A picture laid on the ground that's laid again as it moves with what
/// it's on, or spins
/// ([effects](../../../../docs/spec/effects.toml#decal-spin)).
#[derive(Component)]
pub(super) struct Lying {
    pub(super) decal: Decal,
    /// What it moves with, and where on that it is, until it's stopped.
    pub(super) on: Option<(Entity, OnThing)>,
    /// It keeps the way it was turned when made, however its thing turns.
    pub(super) own_way: bool,
    /// Where it lies, turned as it is but for its spin.
    pub(super) at: Transform,
    /// Degrees it's spun, clockwise from above.
    pub(super) spun: f32,
}

impl Lying {
    /// Takes it on by a frame of `secs`, its thing now placed at `root` if
    /// it's on one; whether it's to be laid again. Following a thing's
    /// facing as it moves undoes the spin.
    pub(super) fn step(&mut self, root: Option<&Transform>, secs: f32) -> bool {
        let was = self.at;
        if let (Some((_, on)), Some(root)) = (&self.on, root) {
            let placed = on.place(root);
            self.at.translation = placed.translation;
            if !self.own_way {
                self.at.rotation = placed.rotation;
            }
        }
        let moved = self.at != was;
        if moved && !self.own_way {
            self.spun = 0.0;
            return true;
        }
        let spin = self.decal.spin * secs.min(LONGEST_SPIN);
        self.spun = (self.spun + spin) % 360.0;
        moved || spin != 0.0
    }

    /// Where it lies, spin and all.
    pub(super) fn placed(&self) -> Transform {
        let spin = Quat::from_rotation_y(-self.spun.to_radians());
        self.at.with_rotation(spin * self.at.rotation)
    }
}

/// Seconds a picture laid on the ground takes to show, given its own time
/// to: none for one whose effect starts the moment the match does.
pub(super) fn fade_in(own: f32, time: f32, delay: f32) -> f32 {
    match time == 0.0 && delay <= 0.0 {
        true => 0.0,
        false => own,
    }
}

/// How much of a picture laid on the ground shows `age` seconds after it
/// was made: it comes in over `fade`'s first time, and once `life` is up
/// goes over its second, from however far it had come.
pub(super) fn opacity([rise, fall]: [f32; 2], age: f32, life: Option<f32>) -> f32 {
    let risen = |age: f32| match rise > 0.0 {
        true => (age / rise).clamp(0.0, 1.0),
        false => 1.0,
    };
    match life.filter(|l| age > *l) {
        Some(life) if fall > 0.0 => risen(life) * (1.0 - (age - life) / fall).max(0.0),
        Some(_) => 0.0,
        None => risen(age),
    }
}

/// Whether a picture that ends fades out rather than going at once: not
/// off screen ([effects](../../../../docs/spec/effects.toml#decal-end)),
/// nor hidden, as in the fog, where it would give away what it was on.
pub(super) fn goes_slowly(fade: [f32; 2], shown: Visibility, on_screen: Option<bool>) -> bool {
    fade[1] > 0.0 && shown != Visibility::Hidden && on_screen != Some(false)
}

/// Whether a thing shows without being seen: a building as it's
/// remembered, or scenery on explored ground, `place` being where
/// scenery is.
pub(super) fn only_recalled(
    fog: &Fog,
    thing: Subject,
    place: impl Fn(Entity) -> Option<Vec3>,
) -> bool {
    match thing {
        Subject::Thing(Target::Building(b)) => fog.building(b) == Look::Remembered,
        // Units are never remembered.
        Subject::Thing(Target::Unit(_)) => false,
        Subject::Scenery(e) => place(e).is_some_and(|at| fog.at(map_point(at)) == Seen::Explored),
    }
}

/// What [`follow`] reads and moves of an effect.
pub(super) type Playing<'a> = (
    Entity,
    &'a mut Effect,
    Option<&'a mut Follow>,
    Option<&'a Tied>,
    Option<&'a InSight>,
    Option<&'a mut Fading>,
    Option<&'a mut Lying>,
    Has<Stopped>,
    Has<NightOnly>,
    Has<NotInFilm>,
    &'a mut Transform,
    &'a mut Visibility,
);

/// Moves attached effects with what they're on, and ends those whose time
/// is up, whose thing has gone, or that went off screen.
pub(super) fn follow(
    mut commands: Commands,
    (time, real): (Res<Time>, Res<Time<Real>>),
    sim: Res<Sim>,
    mut effects: Query<Playing>,
    (lit, fog): (Res<Effects>, Res<Fog>),
    anchors: Query<(&Transform, &Visibility, Option<&BuildingView>), Without<Effect>>,
    (rigs, screens): (Query<&Rigged>, Query<&OnScreen>),
) {
    let now = time.elapsed_secs_f64();
    // A building's view stays once it's gone, and fog hides one that's
    // still there, so that's asked of the sim.
    let stays = |anchor: Entity| {
        (anchors.get(anchor).ok())
            .filter(|(_, _, b)| b.is_none_or(|v| !sim.0.buildings[v.building].gone()))
    };
    for (
        e,
        mut effect,
        follow,
        tied,
        in_sight,
        fading,
        lying,
        stopped,
        nightly,
        unfilmed,
        mut transform,
        mut visibility,
    ) in &mut effects
    {
        let place = |e| anchors.get(e).ok().map(|(t, ..)| t.translation);
        let recalled = in_sight.is_some_and(|s| only_recalled(&fog, s.0, place));
        let shows = lit.shows(nightly, unfilmed) && !recalled;
        let with = |shown: &Visibility| shown_with(*shown, shows);
        let clock = if effect.real {
            real.elapsed_secs_f64()
        } else {
            now
        };
        if effect.ends.is_some_and(|t| t <= clock) {
            commands.entity(e).despawn();
            continue;
        }
        let orphaned = tied.is_some_and(|t| stays(t.0).is_none());
        if stopped || orphaned {
            // A picture with a time to go in goes over it, from however
            // much of it shows, left where it lies.
            let on_screen = screens.get(e).map(|on| on.0);
            match fading.filter(|f| goes_slowly(f.decal.fade, *visibility, on_screen.ok())) {
                Some(mut f) => {
                    (f.life, f.settled) = (Some((clock - f.made) as f32), false);
                    effect.ends = Some(clock + f64::from(f.decal.fade[1]));
                    commands.entity(e).remove::<(Tied, Stopped)>();
                    if let Some(mut lying) = lying {
                        lying.on = None;
                    }
                    if on_screen.is_ok() {
                        effect.discard = true;
                        let reach = f.decal.size * std::f32::consts::FRAC_1_SQRT_2;
                        commands.entity(e).insert(ScreenTest::sphere(reach));
                    }
                }
                None => commands.entity(e).despawn(),
            }
            continue;
        }
        if let Some((_, shown, _)) = tied.and_then(|t| stays(t.0)) {
            visibility.set_if_neq(with(shown));
        }
        // Scenery's effects go when it's cleared, and are hidden with it
        // on ground never seen.
        if let Some(Subject::Scenery(s)) = effect.by {
            let Ok((_, shown, _)) = anchors.get(s) else {
                commands.entity(e).despawn();
                continue;
            };
            visibility.set_if_neq(with(shown));
        }
        if let Some(mut f) = follow {
            let Some((root, shown, building)) = stays(f.anchor) else {
                commands.entity(e).despawn();
                continue;
            };
            // Hidden with what it's on, as in the fog.
            visibility.set_if_neq(with(shown));
            // What's on a site stays on the ground as its model's sunk.
            let standing = building.filter(|v| sim.0.buildings[v.building].constructing);
            let root = match standing {
                Some(v) => &Transform {
                    translation: v.placed,
                    ..*root
                },
                None => root,
            };
            let rig = rigs.get(f.anchor).ok();
            f.on.keep_up(rig);
            let placed = f.on.place(root);
            transform.translation = placed.translation;
            if !f.gyroscope {
                transform.rotation = placed.rotation;
            }
        }
        if effect.discard && screens.get(e).is_ok_and(|on| !on.0) {
            trace!("{}: off screen", effect.vfx);
            commands.entity(e).despawn();
        }
    }
}

/// The effects shown only at times, apart from those [`follow`] shows with
/// what they're on.
type AtTimes = (
    Or<(With<NightOnly>, With<NotInFilm>)>,
    Without<Tied>,
    Without<Follow>,
);

/// What [`show_by_time`] looks at of an effect shown only at times.
type Gated = (
    &'static Effect,
    &'static mut Visibility,
    Has<NightOnly>,
    Has<NotInFilm>,
);

/// Shows effects for the night only while it's night, and those kept out
/// of scripted scenes only while none plays. Those shown with what
/// they're on are left to `follow`.
pub(super) fn show_by_time(effects: Res<Effects>, mut gated: Query<Gated, AtTimes>) {
    for (effect, mut visibility, nightly, unfilmed) in &mut gated {
        if matches!(effect.by, Some(Subject::Scenery(_))) {
            continue;
        }
        visibility.set_if_neq(visible(effects.shows(nightly, unfilmed)));
    }
}

/// How an effect shows with what it's on, `shown` as that is: hidden with
/// it, and while it isn't to show `now`, as at this time of day.
pub(super) fn shown_with(shown: Visibility, now: bool) -> Visibility {
    match shown {
        Visibility::Hidden => Visibility::Hidden,
        _ if !now => Visibility::Hidden,
        _ => Visibility::Inherited,
    }
}

/// Lays pictures on the ground again as they move or spin. One that isn't
/// seen waits as it was.
pub(super) fn lay(
    time: Res<Time>,
    loaded: Res<Loaded>,
    anchors: Query<&Transform, Without<Lying>>,
    rigs: Query<&Rigged>,
    mut laid: Query<(
        &mut Lying,
        &Mesh3d,
        &mut Transform,
        &Visibility,
        Option<&OnScreen>,
    )>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    for (mut lying, mesh, mut transform, visibility, on_screen) in &mut laid {
        if *visibility == Visibility::Hidden || on_screen.is_some_and(|on| !on.0) {
            continue;
        }
        if let Some((anchor, on)) = &mut lying.on {
            on.keep_up(rigs.get(*anchor).ok());
        }
        let root = lying.on.as_ref().and_then(|(a, _)| anchors.get(*a).ok());
        if !lying.step(root, time.delta_secs()) {
            continue;
        }
        let (shape, at) = drape(&loaded.map.ground, &lying.decal, &lying.placed());
        if let Some(mut mesh) = meshes.get_mut(&mesh.0) {
            *mesh = shape;
        }
        *transform = at;
    }
}

/// Shows pictures laid on the ground as far as they've come in or gone.
pub(super) fn fade(
    (time, real): (Res<Time>, Res<Time<Real>>),
    mut laid: Query<(&mut Fading, &MeshMaterial3d<DecalMaterial>)>,
    mut materials: ResMut<Assets<DecalMaterial>>,
) {
    for (mut fading, material) in &mut laid {
        if fading.settled {
            continue;
        }
        let now = match fading.real {
            true => real.elapsed_secs_f64(),
            false => time.elapsed_secs_f64(),
        };
        let age = (now - fading.made) as f32;
        let shown = opacity(fading.decal.fade, age, fading.life);
        if fading.life.is_none() && age >= fading.decal.fade[0] {
            fading.settled = true;
        }
        let colour = decal_colour(&fading.decal, shown);
        if materials
            .get(&material.0)
            .is_some_and(|m| m.base.base_color != colour)
            && let Some(mut m) = materials.get_mut(&material.0)
        {
            m.base.base_color = colour;
        }
    }
}
