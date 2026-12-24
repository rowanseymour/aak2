//! The portrait of what the display shows, drawn from a model.

use bevy::prelude::*;
use tgrender::MapAssets;
use tgrender::portrait::{Sitter, Stage};
use tgsim::World;

use super::{Actor, Looks, Mode, Showing};
use crate::{Drawn, Leaders, Screen, Sim};

/// How much brighter a banner's plate shows in a portrait than its owner's
/// colour: each channel times this, held to 1, then times the plate's
/// image. Measured from the game's screens, where blue (0, 0.3, 1) shows
/// as (0, 0.6, 1) and green (0, 0.73, 0.1) as (0, 1, 0.2) over the image.
pub(super) const PORTRAIT_LIGHT: f32 = 2.0;

/// The game's layout's box for the portrait, and how far in from its
/// left, top, right and bottom the portrait itself is.
pub(crate) const PORTRAIT_BOX: [f32; 4] = [9.0, 47.0, 129.0, 124.0];
pub(crate) const PORTRAIT_IN: [f32; 4] = [2.0, 2.0, 2.0, 7.0];
/// The portrait's size within its box, in the game's interface units.
pub(crate) const PORTRAIT: Vec2 = Vec2::new(
    PORTRAIT_BOX[2] - PORTRAIT_IN[0] - PORTRAIT_IN[2],
    PORTRAIT_BOX[3] - PORTRAIT_IN[1] - PORTRAIT_IN[3],
);
/// How many pixels the portrait is drawn with for each of the game's
/// interface units it spans: enough for either interface's box to show it
/// sharply on the densest screens.
pub(super) const PORTRAIT_DENSITY: f32 = 2.1;

/// The template whose portrait stands for what the display shows, and
/// its owner: a building's own, or an organization's primary slot's, which for
/// an HQ is the building once it's unpacked. None for an organization with no
/// such slot, and for several things.
fn portrayed<'a>(sim: &'a World, looks: &'a Looks, mode: &Mode) -> Option<(&'a str, u32)> {
    match mode.actor()? {
        Actor::Building(b) => {
            let building = &sim.buildings[*b];
            Some((building.template.as_str(), building.owner))
        }
        Actor::Unit(r, u) => Some((sim.units[*u].template.as_str(), sim.organizations[*r].owner)),
        Actor::Flare(id) => sim.flare(*id).map(|f| (f.template.as_str(), f.owner)),
        Actor::Organization(r) => {
            let organization = &sim.organizations[*r];
            let template = match organization.unpacked_into {
                Some(b) => sim.buildings[b].template.as_str(),
                // A unit on its own is no organization.
                None => match looks.primaries.get(&organization.template) {
                    Some(primary) => primary.as_ref()?.as_str(),
                    None => organization.template.as_str(),
                },
            };
            Some((template, organization.owner))
        }
    }
}

/// Who the portrait of `template`, owned by `owner`, is of: its owner's
/// faction where it says so and there is one, else the face it names, and
/// failing either its own model.
fn sitter(drawn: &Drawn, leaders: &Leaders, template: &str, owner: u32) -> Sitter {
    let faction = (drawn.0.shows_faction_portrait(template))
        .then(|| leaders.0.get(&owner))
        .flatten();
    let face = match faction {
        Some(faction) => faction.portrait.clone(),
        None => drawn.0.portrait(template).cloned(),
    };
    face.map_or_else(
        || Sitter::Model {
            template: template.to_string(),
            owner: Some(owner),
        },
        Sitter::Face,
    )
}

/// What kind of thing a display of a thing on its own shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Lone {
    Building,
    Organization,
    Unit,
}

/// The one thing a display of a thing on its own shows: its kind, and
/// its index.
type Alone = Option<(Lone, usize)>;

/// The match's sun: not the menu backdrop's, still up as the match starts.
type MatchSun = (
    With<tgrender::light::MapSun>,
    Without<crate::backdrop::Backdrop>,
);

/// Draws the portrait of what the display shows, for either interface to
/// show once it's there.
#[allow(clippy::too_many_arguments)]
pub fn portray(
    mut commands: Commands,
    showing: Res<Showing>,
    sim: Res<Sim>,
    leaders: Res<Leaders>,
    looks: Res<Looks>,
    mut drawn: ResMut<Drawn>,
    mut assets: MapAssets,
    mut stage: ResMut<Stage>,
    mut asked: bevy::ecs::system::Local<Option<(Sitter, Alone)>>,
    suns: Query<&Transform, MatchSun>,
) {
    let mode = showing.now.as_ref().map(|(mode, _)| mode);
    let wanted = mode.and_then(|mode| {
        let (template, owner) = portrayed(&sim.0, &looks, mode)?;
        // Each thing shown on its own gets a portrait afresh, where a
        // organization keeps one that's already up.
        let alone = match mode {
            Mode::SimpleActor(Actor::Building(b)) => Some((Lone::Building, *b)),
            Mode::SimpleActor(Actor::Organization(r)) => Some((Lone::Organization, *r)),
            Mode::SimpleActor(Actor::Unit(_, u)) => Some((Lone::Unit, *u)),
            _ => None,
        };
        Some((sitter(&drawn, &leaders, template, owner), alone))
    });
    // Asked once, as one that can't be drawn still can't the next time.
    if *asked != wanted {
        match &wanted {
            Some((sitter, alone)) => {
                let models = &mut drawn.0;
                let assets = &mut assets.models();
                let greeting = alone.is_some();
                let sun = suns.iter().next().map_or(Dir3::NEG_Y, |sun| sun.forward());
                models.sit(&mut commands, assets, &mut stage, sitter, greeting, sun);
                for spawned in stage.spawned() {
                    commands
                        .entity(spawned)
                        .insert(DespawnOnExit(Screen::Match));
                }
            }
            None => stage.clear(&mut commands),
        }
        *asked = wanted;
    }
}

/// Where either interface shows the portrait: a picture filling the width
/// of a box that centres it, holding the flat picture until there's a
/// portrait drawn to show.
#[derive(Component)]
pub struct Portrait;

/// Shows the portrait, once it's drawn, in each [`Portrait`]: a face
/// filling the box whatever shape that is, a fitted model keeping its
/// shape, in a band across it.
pub fn show_portrait(
    stage: Res<Stage>,
    mut boxes: Query<(&mut ImageNode, &mut Node), With<Portrait>>,
) {
    let Some((portrait, fitted)) = stage.picture() else {
        return;
    };
    for (mut shown, mut node) in &mut boxes {
        if shown.image == portrait {
            continue;
        }
        shown.image = portrait.clone();
        shown.image_mode = bevy::ui::widget::NodeImageMode::Stretch;
        let (height, aspect) = match fitted {
            true => (Val::Auto, Some(tgrender::portrait::FIT_ASPECT)),
            false => (percent(100), None),
        };
        node.height = height;
        node.aspect_ratio = aspect;
    }
}
