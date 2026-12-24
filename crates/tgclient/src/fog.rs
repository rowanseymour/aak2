//! The fog of war as the person playing sees it: the ground darkened where
//! their side doesn't see, other sides' things hidden there, and buildings
//! once seen left as they were last seen until seen again.

use std::collections::HashSet;

use bevy::prelude::*;
use tgdata::Id;
use tgrender::GroundFog;
use tgrender::blend::{self, GroundMaterial};
use tgsim::{Seen, World};

use crate::views::{BuildingView, UnitView};
use crate::{Loaded, Local, Sim};

/// How bright ground explored but not seen now looks, of its full
/// brightness.
const EXPLORED_LIGHT: f32 = 0.5;
/// How bright ground never seen looks.
const UNEXPLORED_LIGHT: f32 = 0.0;

/// How bright ground looks under the fog, of its full brightness.
pub fn brightness(seen: Seen) -> f32 {
    match seen {
        Seen::Visible => 1.0,
        Seen::Explored => EXPLORED_LIGHT,
        Seen::Unexplored => UNEXPLORED_LIGHT,
    }
}

/// How a building shows to the person playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// As it is.
    Shown,
    /// As it was last seen.
    Remembered,
    Hidden,
}

/// What the person playing sees of the match, taken afresh each step.
#[derive(Resource, Default)]
pub struct Fog {
    /// Whether the cheat has lifted the fog from the screen.
    pub lifted: bool,
    /// How each tile stands, row-major from the south-west corner; empty
    /// while nothing's hidden.
    tiles: Vec<Seen>,
    side: usize,
    /// Whether each of the sim's units shows.
    units: Vec<bool>,
    /// How each of the sim's buildings shows.
    buildings: Vec<Look>,
    /// Which buildings the person's side has a picture of.
    known: Vec<bool>,
    /// Each building's health and most health when last seen, for those
    /// seen since the start.
    healths: Vec<Option<(f32, f32)>>,
    /// Each building's owner when last seen, for those the person has a
    /// picture of.
    owners: Vec<Option<u32>>,
    /// When, in game seconds, each building was last seen, for those seen
    /// since the start.
    seen_at: Vec<Option<f32>>,
    /// The step and lifting it was taken for.
    taken: Option<(u64, bool)>,
    /// Whether it was taken afresh this frame.
    fresh: bool,
}

impl Fog {
    /// The fog where every tile stands as `seen` and the first building
    /// shows as `look`.
    #[cfg(test)]
    pub(crate) fn of(seen: Seen, look: Look) -> Fog {
        Fog {
            tiles: vec![seen],
            side: 1,
            buildings: vec![look],
            ..default()
        }
    }

    /// How the tile under `at` stands, all visible while nothing's hidden.
    pub fn at(&self, at: [f32; 2]) -> Seen {
        if self.tiles.is_empty() {
            return Seen::Visible;
        }
        let index = tgmap::Tile::at(at).index(self.side);
        index.map_or(Seen::Unexplored, |i| self.tiles[i])
    }

    pub fn shows_unit(&self, u: usize) -> bool {
        self.units.get(u).copied().unwrap_or(true)
    }

    /// Whether any member of an organization shows.
    pub fn shows_organization(&self, sim: &World, r: usize) -> bool {
        sim.organizations[r]
            .units
            .iter()
            .any(|&u| self.shows_unit(u))
    }

    pub fn building(&self, b: usize) -> Look {
        self.buildings.get(b).copied().unwrap_or(Look::Shown)
    }

    /// The health and most health the building at `b` had when last seen,
    /// if it's been seen and isn't now.
    pub fn remembered_health(&self, b: usize) -> Option<(f32, f32)> {
        match self.building(b) {
            Look::Shown => None,
            _ => self.healths.get(b).copied().flatten(),
        }
    }

    /// When, in game seconds, the building at `b` was last seen, if it's
    /// been seen since the start.
    pub fn last_seen(&self, b: usize) -> Option<f32> {
        self.seen_at.get(b).copied().flatten()
    }

    /// Who the person knows the building at `b` as owned by: its owner
    /// when last seen while it's out of sight, if it's been seen.
    pub fn owner(&self, sim: &World, b: usize) -> Option<u32> {
        match self.building(b) {
            Look::Remembered => self.owners.get(b).copied().flatten(),
            _ => Some(sim.buildings[b].owner),
        }
    }

    /// How much light the ground under each tile keeps, row-major from
    /// the south-west corner: the share of its brightness it looks.
    fn light(&self) -> impl Iterator<Item = u8> + '_ {
        let shade = |s: Seen| (brightness(s) * 255.0).round() as u8;
        let shades = [Seen::Unexplored, Seen::Explored, Seen::Visible].map(shade);
        self.tiles.iter().map(move |&s| shades[s as usize])
    }

    /// How each tile stands, row-major from the south-west corner, and
    /// how many tiles a side; none while nothing's hidden.
    pub fn tiles(&self) -> (&[Seen], usize) {
        (&self.tiles, self.side)
    }

    /// Whether the view was taken afresh this frame.
    pub fn fresh(&self) -> bool {
        self.fresh
    }

    /// The fog at the start of a match, where only the Explored setting
    /// gives every side a picture of the `revealed` templates' buildings.
    fn new(sim: &tgsim::World, revealed: &HashSet<Id>) -> Fog {
        let explored = sim.fog.setting == tgdata::FogSetting::Explored;
        let known: Vec<bool> = (sim.buildings.iter())
            .map(|b| explored && revealed.contains(&b.template))
            .collect();
        // What's known from the start is known as the map has it.
        let owners = (sim.buildings.iter().zip(&known))
            .map(|(b, &known)| known.then_some(b.owner))
            .collect();
        Fog {
            known,
            owners,
            ..default()
        }
    }
}

/// Starts the fog for a match.
pub fn setup(mut commands: Commands, loaded: Res<Loaded>, sim: Res<Sim>) {
    commands.insert_resource(Fog::new(&sim.0, &loaded.game.revealed()));
}

/// Takes the person's view afresh once a step, and as the cheat lifts or
/// lays the fog.
pub fn look(mut fog: ResMut<Fog>, sim: Res<Sim>, local: Res<Local>) {
    let sim = &sim.0;
    fog.fresh = fog.taken != Some((sim.steps, fog.lifted));
    if !fog.fresh {
        return;
    }
    fog.taken = Some((sim.steps, fog.lifted));
    let fog = &mut *fog;
    let player = local.0.filter(|_| !fog.lifted);
    let hidden = player.filter(|_| sim.fog.setting != tgdata::FogSetting::None);
    let Some(p) = hidden else {
        fog.tiles.clear();
        fog.units.clear();
        fog.buildings.clear();
        return;
    };
    fog.tiles = sim.view(p);
    fog.side = (fog.tiles.len() as f64).sqrt() as usize;
    fog.units = sim.sees_units(p);
    fog.known.resize(sim.buildings.len(), false);
    fog.healths.resize(sim.buildings.len(), None);
    fog.owners.resize(sim.buildings.len(), None);
    fog.seen_at.resize(sim.buildings.len(), None);
    fog.buildings = (0..sim.buildings.len())
        .map(|b| {
            if sim.sees_building(p, b) {
                // No picture's kept of the dead or gone.
                let standing = !sim.buildings[b].gone();
                fog.known[b] = standing;
                let health = (sim.buildings[b].health, sim.building_max_health(b));
                fog.healths[b] = Some(health);
                fog.owners[b] = Some(sim.buildings[b].owner);
                fog.seen_at[b] = Some(sim.time);
                return Look::Shown;
            }
            // The side's own picture, such as a saved game gives back.
            if let Some(picture) = sim.buildings[b].pictured.get(&p) {
                fog.known[b] = true;
                fog.healths[b] = Some((picture.health, picture.max_health));
                fog.owners[b] = Some(picture.owner);
            }
            // A picture outlasts its building's remains, until it's seen gone.
            match fog.known[b] && sim.building_seen(p, b) != Seen::Unexplored {
                true => Look::Remembered,
                false => Look::Hidden,
            }
        })
        .collect();
}

/// Draws the ground darkened where the person's side doesn't see.
pub fn shade_ground(
    fog: Res<Fog>,
    ground: Option<Res<GroundFog>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<GroundMaterial>>,
) {
    let Some(ground) = ground.filter(|_| fog.fresh()) else {
        return;
    };
    let (side, light) = match fog.tiles.is_empty() {
        true => (1, vec![255]),
        false => (fog.side, fog.light().collect()),
    };
    // The same texture is written over while it's the same size, which
    // keeps what the material's bound to.
    let fogged = materials.get(&ground.0).map(|m| m.extension.fog.clone());
    if let Some(mut image) = fogged.and_then(|f| images.get_mut(&f))
        && image.size() == UVec2::splat(side.max(1) as u32)
    {
        image.data = Some(light);
        return;
    }
    // One of another size can't be written over, so the material's given
    // a new one.
    let Some(mut material) = materials.get_mut(&ground.0) else {
        return;
    };
    material.extension.fog = images.add(blend::fog_image(side, light));
}

/// Hides the buildings the person has no picture of.
pub fn hide_buildings(fog: Res<Fog>, mut views: Query<(&BuildingView, &mut Visibility)>) {
    for (view, mut visibility) in &mut views {
        if fog.building(view.building) == Look::Hidden {
            visibility.set_if_neq(Visibility::Hidden);
        }
    }
}

/// Which map objects are the map's own scenery: those the sim has no
/// thing for.
pub type IsScenery = (
    Without<UnitView>,
    Without<BuildingView>,
    Without<crate::views::TrailerView>,
    // Placeholders stay hidden as they were spawned.
    Without<tgrender::objects::Marker>,
    Without<crate::effects::ProjectileView>,
);

/// Hides the map's own scenery on ground never seen.
pub fn hide_scenery(
    fog: Res<Fog>,
    mut things: Query<(&tgrender::MapObject, &mut Visibility), IsScenery>,
) {
    if !fog.fresh() {
        return;
    }
    for (object, mut visibility) in &mut things {
        let [x, y, _] = object.0.head.position;
        let shown = match fog.at([x, y]) {
            Seen::Unexplored => Visibility::Hidden,
            _ => Visibility::Inherited,
        };
        visibility.set_if_neq(shown);
    }
}

/// Lifts or lays the fog over the screen when asked, as the developer key
/// does, with `--dev` where cheats are allowed: script-commands#dev-only.
pub fn cheat(
    mut intents: MessageReader<crate::intent::Intent>,
    orders: Res<crate::Orders>,
    dev: Option<Res<crate::Dev>>,
    cheats: Option<Res<crate::cheats::Cheats>>,
    mut fog: ResMut<Fog>,
) {
    let asked = crate::intent::asked(&mut intents, "Fog");
    let dev = dev.is_some_and(|d| d.0);
    let allowed = cheats.is_some_and(|c| c.allowed);
    if asked && dev && allowed && !orders.multiplayer() {
        fog.lifted = !fog.lifted;
    }
}

#[cfg(test)]
mod tests {
    use tgsim::State;

    use super::*;

    /// How player 3, who sees nothing but has explored the whole map, sees
    /// player 1's HQ, which it has a picture of, destroyed `ago` ticks back
    /// with remains that rot a second and sink a second.
    fn hq_destroyed(ago: Option<f32>) -> Look {
        let mut rules = tgsim::Rules::default();
        rules.remains.insert("hq".into(), [1.0, 1.0]);
        let mut world = crate::orders::testing::with_hq_by(1, rules);
        world.set_fog(tgdata::FogSetting::Explored);
        world.time = 100.0;
        if let Some(ago) = ago {
            world.buildings[0].state = State::Destroyed(world.time - ago);
        }
        let mut app = App::new();
        app.insert_resource(Sim(world))
            .insert_resource(Local(Some(3)))
            .insert_resource(Fog {
                known: vec![true],
                ..default()
            })
            .add_systems(Update, look);
        app.update();
        app.world().resource::<Fog>().building(0)
    }

    #[test]
    fn picture_outlasts_destroyed_buildings_remains() {
        assert_eq!(hq_destroyed(None), Look::Remembered);
        assert_eq!(hq_destroyed(Some(1.0)), Look::Remembered);
        assert_eq!(hq_destroyed(Some(3.0)), Look::Remembered);
    }

    #[test]
    fn only_explored_fog_starts_with_revealed_buildings_pictured() {
        let revealed = HashSet::from([Id::from("hq")]);
        let starts = |setting| {
            let mut world = crate::orders::testing::with_hq_by(1, tgsim::Rules::default());
            world.set_fog(setting);
            Fog::new(&world, &revealed).known
        };
        assert_eq!(starts(tgdata::FogSetting::Explored), [true]);
        assert_eq!(starts(tgdata::FogSetting::Full), [false]);
    }

    #[test]
    fn out_of_sight_things_keep_the_owner_last_seen() {
        let mut world = crate::orders::testing::with_hq_by(1, tgsim::Rules::default());
        world.set_fog(tgdata::FogSetting::Explored);
        let mut app = App::new();
        app.insert_resource(Sim(world))
            .insert_resource(Local(Some(1)))
            .insert_resource(Fog {
                known: vec![true],
                owners: vec![Some(1)],
                ..default()
            })
            .add_systems(Update, look);
        app.update();
        let owner = |app: &App| {
            let sim = &app.world().resource::<Sim>().0;
            app.world().resource::<Fog>().owner(sim, 0)
        };
        assert_eq!(owner(&app), Some(1));

        // Seen by its owner, then handed on out of sight of the new player.
        app.insert_resource(Local(Some(3)));
        app.world_mut().resource_mut::<Sim>().0.buildings[0].owner = 2;
        app.world_mut().resource_mut::<Sim>().0.steps += 1;
        app.update();
        assert_eq!(app.world().resource::<Fog>().building(0), Look::Remembered);
        assert_eq!(owner(&app), Some(1));
    }
}
