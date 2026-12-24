//! Lighting the match by the sun as the sim works it out
//! ([`tgsim::World::light`]), darker while paused.

use bevy::prelude::*;
use tgdata::GameData;
use tgsim::Colours;

use crate::{Loaded, Sim};

/// Below this the dimmer switches the light off
/// ([lighting](../../../docs/spec/lighting.toml#dimmer-scaling)).
const DARK: f32 = 0.01;

/// How the match is lit.
#[derive(Resource)]
pub(crate) struct Sunlight {
    /// What the light is multiplied by while the match is paused.
    paused: f32,
    /// What was last shown: the colours, the dimmer, and whether paused.
    shown: Option<(Colours, f32, bool)>,
}

impl Sunlight {
    pub(crate) fn new(game: &GameData) -> Sunlight {
        Sunlight {
            paused: game.paused_dimmer(),
            shown: None,
        }
    }
}

/// `colours` with all their light multiplied `by` a dimmer, or none at all
/// for one too low to light anything.
fn dimmed(colours: Colours, by: f32) -> Colours {
    let by = if by < DARK { 0.0 } else { by };
    colours.map(|c| c.map(|v| v * by))
}

/// Lights the match with the sun's colours and dimmer as its changes have
/// left them, showing night effects while it's dark enough, and darker
/// while it's paused. Portraits take the colours undimmed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn follow(
    mut commands: Commands,
    stage: Option<ResMut<tgrender::portrait::Stage>>,
    sim: Res<Sim>,
    orders: Option<Res<crate::Orders>>,
    mut loaded: ResMut<Loaded>,
    mut sunlight: ResMut<Sunlight>,
    mut effects: ResMut<crate::effects::Effects>,
    fixed: Res<Time<Fixed>>,
    mut ambient: ResMut<GlobalAmbientLight>,
    // The menu's backdrop has a sun of its own, still up as the match starts.
    mut lights: Query<
        &mut DirectionalLight,
        (
            With<tgrender::light::MapSun>,
            Without<crate::backdrop::Backdrop>,
        ),
    >,
) {
    let now = sim.time_at(fixed.overstep_fraction());
    let mut sun = loaded.map.sun.clone();
    sim.0.light(&mut sun, now);
    let shown = [sun.diffuse, sun.ambient, sun.specular];
    let dimmer = sun.dimmer;
    let paused = orders.is_some_and(|o| o.paused());
    if sunlight.shown == Some((shown, dimmer, paused)) {
        return;
    }
    sunlight.shown = Some((shown, dimmer, paused));
    loaded.map.sun = sun;
    let [diffuse, ambient_color, _] = shown;
    effects.set_night(loaded.game.night(diffuse));
    if let Some(mut stage) = stage {
        stage.sun(&mut commands, diffuse, ambient_color);
    }
    // Night effects go by the sun's colours, not by how it's dimmed.
    let by = dimmer * if paused { sunlight.paused } else { 1.0 };
    let [diffuse, ambient_color, _] = dimmed(shown, by);
    for mut light in &mut lights {
        tgrender::light::color_lights(&mut light, &mut ambient, diffuse, ambient_color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Colours = [[1.0; 3], [0.8; 3], [0.0; 3]];
    const DUSK: Colours = [[0.8; 3], [0.6; 3], [0.0; 3]];

    fn near(a: Colours, b: Colours) -> bool {
        (a.iter().flatten().zip(b.iter().flatten())).all(|(x, y)| (x - y).abs() < 1e-4)
    }

    #[test]
    fn a_dimmer_scales_every_colour() {
        assert!(near(dimmed(DAY, 0.8), [[0.8; 3], [0.64; 3], [0.0; 3]]));
        assert!(near(dimmed(DUSK, 1.0), DUSK));
    }

    #[test]
    fn a_dimmer_too_low_switches_the_light_off() {
        assert!(near(dimmed(DAY, 0.009), [[0.0; 3]; 3]));
        assert!(dimmed(DAY, 0.01)[0][0] > 0.0);
    }
}
