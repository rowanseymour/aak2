//! Tinting units and buildings for the properties they hold and the
//! states they're in, as the data's effect commands for those say.

use std::collections::HashMap;

use bevy::prelude::*;
use tgdata::{Id, VfxCue, VfxTint};
use tgrender::Tint;
use tgsim::{Target, World};

use crate::Sim;
use crate::fog::{Fog, Look};
use crate::views::{BuildingView, UnitView};

use super::notice::Seen;
use super::play::fits;
use super::{Aim, Effects};

/// A tint a property or state shows: its effect, its pulse, and whether it
/// runs on the wall clock rather than game time.
pub(super) type Shown<'a> = (&'a Id, VfxTint, bool);

/// The steps a tint's strength moves in, so that a pulsing one recolours
/// its materials a few times a second rather than every frame.
const STEPS: f32 = 16.0;

impl Effects {
    /// The tints `me`, of `template`, shows as last `seen`, in order: those
    /// of the properties it holds, then those that entering each of its
    /// states started, which last until it leaves it.
    pub(super) fn tints(
        &self,
        sim: &World,
        me: Target,
        template: &Id,
        seen: &Seen,
    ) -> Vec<Shown<'_>> {
        let held = (seen.held.iter())
            .flat_map(|p| self.properties.get(p).into_iter().flatten())
            .filter(|c| fits(sim, &c.targets, Some(me), Some(Aim::Thing(me))));
        let entered = (self.objects.get(template).into_iter())
            .flat_map(|o| &o.entered)
            .filter(|(state, _)| seen.states.contains(state))
            .map(|(_, c)| c);
        (held.chain(entered))
            .filter(|c: &&VfxCue| !c.stop)
            .filter_map(|c| {
                let v = self.vfx.get(&c.vfx)?;
                Some((&c.vfx, v.tint?, v.real_time))
            })
            .collect()
    }
}

/// On a thing tinted: when each of its tints began, on the clock it runs
/// on, so that one a stronger tint hid carries on its pulse once that goes.
#[derive(Component, Default)]
pub(super) struct Tinting {
    pub(super) since: HashMap<Id, f64>,
}

impl Tinting {
    /// The colour of the first of `tints` with the highest priority, at
    /// `clocks`' game and real times.
    pub(super) fn colour(&mut self, tints: &[Shown], [game, real]: [f64; 2]) -> Option<[f32; 3]> {
        let now = |real_time| if real_time { real } else { game };
        (self.since).retain(|id, _| tints.iter().any(|(t, ..)| *t == id));
        for &(id, _, real_time) in tints {
            self.since.entry(id.clone()).or_insert(now(real_time));
        }
        let &(id, pulse, real_time) = (tints.iter().rev()).max_by_key(|(_, t, _)| t.priority)?;
        let age = (now(real_time) - self.since[id]) as f32;
        let level = (pulse.level(age) * STEPS).round() / STEPS;
        Some(pulse.colour(level))
    }
}

/// Tints each unit and building for what it holds and the states it's in,
/// and plain again at once when none of those tint.
#[allow(clippy::type_complexity)]
pub(super) fn tint_things(
    mut commands: Commands,
    sim: Res<Sim>,
    effects: Res<Effects>,
    fog: Res<Fog>,
    real: Res<Time<Real>>,
    mut views: Query<(
        Entity,
        AnyOf<(&UnitView, &BuildingView)>,
        &Seen,
        Option<&mut Tinting>,
        Option<&Tint>,
    )>,
) {
    let sim = &sim.0;
    let clocks = [f64::from(sim.time), real.elapsed_secs_f64()];
    for (e, view, seen, tinting, tint) in &mut views {
        let (me, template) = match view {
            (Some(u), _) => (Target::Unit(u.unit), &sim.units[u.unit].template),
            (None, Some(b)) => (
                Target::Building(b.building),
                &sim.buildings[b.building].template,
            ),
            (None, None) => continue,
        };
        // One out of sight shows none, and starts them again once seen
        // ([effects](../../../../docs/spec/effects.toml#tint-start-stop)).
        let tints = match me {
            Target::Building(b) if fog.building(b) != Look::Shown => Vec::new(),
            _ => effects.tints(sim, me, template, seen),
        };
        let tinted = tinting.is_some() || tint.is_some();
        let colour = match tinting {
            Some(mut t) => t.colour(&tints, clocks),
            None => {
                let mut t = Tinting::default();
                let colour = t.colour(&tints, clocks);
                if colour.is_some() {
                    commands.entity(e).insert(t);
                }
                colour
            }
        };
        match colour.map(Tint) {
            Some(colour) if tint != Some(&colour) => drop(commands.entity(e).insert(colour)),
            Some(_) => {}
            None if tinted => drop(commands.entity(e).remove::<(Tinting, Tint)>()),
            None => {}
        }
    }
}
