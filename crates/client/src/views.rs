//! What the sim's units and buildings are drawn as, kept in step with
//! it: where they stand, what they're doing, and what's left of them.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use data::Footing;
use data::Shape;
use map::Ground;
use render::MapObject;
use render::camera::{self, RtsCamera};
use render::models::{ModelAssets, ModelClock, Models, SideColour, pose};
use render::screen::OnScreen;
use render::space::world;
use render::{MapAssets, Playing};
use sim::{Moved, State, Target};
use tgck::map::{Detail, Thing};

use crate::{Drawn, Loaded, Local, Screen, Sim, effects, fog, sound, ui};

/// How many of the sim's units and buildings are drawn, so those it adds
/// mid-match get drawn too, and how much of the scenery it has cleared is
/// gone from view.
#[derive(Resource, Default)]
pub(crate) struct Viewed {
    units: usize,
    /// Each of the sim's buildings' views, by index: `None` for one with no
    /// model.
    buildings: Vec<Option<Entity>>,
    cleared: usize,
    props: usize,
    /// The ids of the markers with buildings on them, which aren't drawn.
    covered: HashSet<u32>,
    /// The map's objects by id, for clearing scenery without searching.
    objects: HashMap<u32, Entity>,
}

impl Viewed {
    /// The view of the sim's building at this index, if it has one.
    pub(crate) fn building(&self, b: usize) -> Option<Entity> {
        self.buildings.get(b).copied().flatten()
    }
}

/// Draws one of the simulation's units.
#[derive(Component)]
pub(crate) struct UnitView {
    /// Index into the sim's units.
    pub(crate) unit: usize,
    /// The last of its shots shown.
    shot: Option<(f32, usize)>,
    /// The game time the last of its attacks shown started.
    attacked: Option<f32>,
    /// The last of its defender weapons' shots shown.
    defended: Option<(f32, usize)>,
    /// The last of its repairs shown healing.
    mended: Option<(f32, usize)>,
    /// The last of its repairs shown starting.
    mend_started: Option<(f32, usize)>,
    /// The last of its fidgets shown.
    fidget: Option<(f32, data::Id)>,
    dead: bool,
    moving: bool,
    /// The outline its model tilts on to follow the ground, if it does.
    conform: Option<Shape>,
    pub(crate) footing: Footing,
    /// How far its remains sink.
    depth: f32,
    turrets: TurretYaws,
}

/// Draws the trailer one of the sim's units tows.
#[derive(Component)]
pub(crate) struct TrailerView {
    /// Index into the sim's units.
    unit: usize,
    /// How many trailers along it is from the unit: 0 for the one the unit
    /// tows itself.
    along: usize,
    conform: Option<Shape>,
    footing: Footing,
}

/// Spawns the model of the sim's `unit`, placed as `thing`, moving at up to
/// `speed`, and of any `trailer` it tows, with what that tows in turn, all
/// timed by `clock`; false if the unit has none.
#[allow(clippy::too_many_arguments)]
fn spawn_unit_view(
    commands: &mut Commands,
    models: &mut Models,
    assets: &mut ModelAssets,
    ground: &Ground,
    thing: &Thing,
    trailer: Option<&sim::Trailer>,
    owner: u32,
    unit: usize,
    clock: ModelClock,
) -> bool {
    let towed = std::iter::successors(trailer, |t| t.trailer.as_deref());
    for (along, t) in towed.enumerate() {
        let footing = models.footing(t.template.as_str());
        let towed = thing_at(
            ground,
            footing,
            thing.head.id,
            t.template.as_str(),
            t.position,
            t.facing,
        );
        if let Some(e) = models.spawn_object(commands, assets, &towed, Some(owner)) {
            let conform = models.conform(t.template.as_str());
            commands.entity(e).insert((
                TrailerView {
                    unit,
                    along,
                    conform,
                    footing,
                },
                clock,
            ));
        }
    }
    let Some(e) = models.spawn_unit(commands, assets, thing, owner) else {
        return false;
    };
    let depth = models.remains_depth(thing, false);
    commands.entity(e).insert(clock);
    commands.entity(e).insert(UnitView {
        unit,
        shot: None,
        attacked: None,
        defended: None,
        mended: None,
        mend_started: None,
        fidget: None,
        dead: false,
        moving: false,
        conform: models.conform(&thing.head.template),
        footing: models.footing(&thing.head.template),
        depth,
        turrets: TurretYaws::default(),
    });
    true
}

/// Places trailers between where the last two ticks left them, hiding
/// them along with what towed them.
pub(crate) fn show_trailers(
    sim: Res<Sim>,
    loaded: Res<Loaded>,
    fog: Res<fog::Fog>,
    fixed: Res<Time<Fixed>>,
    mut views: Query<(&TrailerView, &mut Transform, &mut Visibility)>,
) {
    let t = fixed.overstep_fraction();
    for (view, mut transform, mut visibility) in &mut views {
        let unit = &sim.0.units[view.unit];
        let mut towed = std::iter::successors(unit.trailer.as_ref(), |t| t.trailer.as_deref());
        let Some(trailer) = towed.nth(view.along).filter(|_| unit.alive()) else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        visibility.set_if_neq(ui::visible(fog.shows_unit(view.unit)));
        (transform.translation, transform.rotation) = pose(
            &loaded.map.ground,
            trailer.drawn_at(t),
            trailer.facing,
            view.conform,
            view.footing,
        );
    }
}

/// Draws one of the simulation's props.
#[derive(Component)]
pub(crate) struct PropView {
    /// Index into the sim's props.
    prop: usize,
}

/// Draws one of the simulation's buildings.
#[derive(Component)]
pub(crate) struct BuildingView {
    /// Index into the sim's buildings.
    pub(crate) building: usize,
    /// Where the map placed it.
    pub(crate) placed: Vec3,
    /// The last of its shots shown.
    shot: Option<(f32, usize)>,
    destroyed: bool,
    /// How far its remains sink.
    depth: f32,
    turrets: TurretYaws,
    /// The look its model is drawn in, if it's in another skin than its
    /// plain one's.
    look: Option<data::Name>,
    /// The model it plays while it packs or unpacks, shown in its place,
    /// and whether it's unpacking.
    pub(crate) packing: Option<(Entity, bool)>,
}

pub(crate) fn setup(
    mut commands: Commands,
    loaded: Res<Loaded>,
    sim: Res<Sim>,
    local: Res<Local>,
    mut assets: MapAssets,
    mut sounds: ResMut<sound::Sounds>,
) {
    let Loaded { game, map } = &*loaded;
    // The sim's units and buildings are drawn below, trailers with what
    // tows them; what else a Division HQ holds would be left standing when
    // it packs.
    let leave_out: HashSet<u32> = (map.roles())
        .filter(|(_, role)| *role != map::Role::Other)
        .map(|(t, _)| t.head.id)
        .collect();
    let mut models = render::spawn_map(&mut commands, &mut assets, game, map, false, |t| {
        leave_out.contains(&t.head.id)
    });
    // Only the match's camera is judged block by block: the editor's
    // can look past the horizon, and the menu's backdrop is another map.
    let levels = game.elevations();
    let blocks = render::screen::Blocks::new(&map.ground, game.terrain_block_size(), levels);
    commands.insert_resource(blocks);
    // Units are drawn as the map stores them, with its variations and
    // scales; members an organization has lost aren't stored, so stand on the
    // ground.
    let stored: HashMap<u32, &Thing> = map.standing().map(|t| (t.head.id, t)).collect();
    let members = map.organizations.iter().flat_map(|r| &r.members);
    let mut missing = 0;
    for (i, m) in members.enumerate() {
        debug_assert_eq!(sim.0.units[i].id, m.id);
        let owner = sim.0.organizations[sim.0.units[i].organization].owner;
        let thing = match stored.get(&m.id) {
            Some(&t) => Cow::Borrowed(t),
            None => {
                let template = m.template.as_str();
                let at = standing(&models, &map.ground, m.id, template, m.position, m.facing);
                Cow::Owned(at)
            }
        };
        let mut model_assets = assets.models();
        if !spawn_unit_view(
            &mut commands,
            &mut models,
            &mut model_assets,
            &map.ground,
            &thing,
            sim.0.units[i].trailer.as_ref(),
            owner,
            i,
            ModelClock::default(),
        ) {
            missing += 1;
        }
    }
    info!(
        "{} organizations of {} units, {missing} without a model",
        sim.0.organizations.len(),
        sim.0.units.len()
    );
    let mut missing = 0;
    let mut buildings = Vec::with_capacity(map.buildings.len());
    for (i, b) in map.buildings.iter().enumerate() {
        debug_assert_eq!(sim.0.buildings[i].id, b.id);
        let thing = stored[&b.id];
        let (models, parts) = (&mut models, &mut assets.models());
        let owner = map::owner(thing);
        let clock = ModelClock::default();
        let view = spawn_building_view(&mut commands, models, parts, thing, owner, i, clock);
        missing += usize::from(view.is_none());
        buildings.push(view);
    }
    // Any the sim has beyond the map's go without a view.
    buildings.resize(sim.0.buildings.len().max(buildings.len()), None);
    info!(
        "{} buildings, {missing} without a model",
        sim.0.buildings.len()
    );
    // Looking at the person's side: an organization of theirs, else a building,
    // else where they start.
    let own = |owner: u32| local.0 == Some(owner);
    let organization = (0..sim.0.organizations.len())
        .find(|&r| local.0.is_some_and(|p| sim.0.commands(p, r)))
        .map(|r| sim.0.centre(r));
    let building = || {
        let mut buildings = sim.0.buildings.iter();
        buildings.find(|b| own(b.owner)).map(|b| b.position)
    };
    let start = || {
        let mut things = map.things.iter();
        let start = things
            .find(|t| t.head.template == map::START_LOCATION && map::owner(t).is_some_and(own));
        start.map(|t| [t.head.position[0], t.head.position[1]])
    };
    let cam = match organization.or_else(building).or_else(start) {
        Some([x, y]) => RtsCamera::new(world(x, y, map.ground.height_at([x, y]))),
        None => RtsCamera::centred(&map.ground),
    };
    // The letters are the game's hotkeys.
    let cam = RtsCamera {
        letter_keys: false,
        planes: game.camera_planes(),
        scroll: Some(game.camera_scroll()),
        bounds: Some(RtsCamera::map_bounds(
            &map.ground,
            game.camera_edge_padding(),
        )),
        ..cam
    };
    // Where the match's camera will be looking, behind the loading screen.
    render::warm::warm(&mut commands, &mut assets, cam.focus);
    let camera = camera::spawn(&mut commands, cam);
    commands
        .entity(camera)
        .insert(crate::scripted_camera::Scripted::default());
    commands.insert_resource(Viewed {
        units: sim.0.units.len(),
        buildings,
        cleared: sim.0.cleared.len(),
        // The map's own are drawn with its scenery.
        props: sim.0.props.len(),
        covered: (sim.0.props.iter())
            .filter(|p| p.covered())
            .map(|p| p.id)
            .collect(),
        objects: HashMap::new(),
    });
    commands.insert_resource(Drawn(models));
    sounds.load_objects(game, &map.ground);
}

/// Spawns the model of the sim's `building`, placed as `thing`; `None` if it
/// has none.
fn spawn_building_view(
    commands: &mut Commands,
    models: &mut Models,
    assets: &mut ModelAssets,
    thing: &Thing,
    owner: Option<u32>,
    building: usize,
    clock: ModelClock,
) -> Option<Entity> {
    let e = models.spawn_object(commands, assets, thing, owner)?;
    commands.entity(e).insert(clock);
    let [x, y, z] = thing.head.position;
    let depth = models.remains_depth(thing, true);
    commands.entity(e).insert(BuildingView {
        building,
        placed: world(x, y, z),
        shot: None,
        destroyed: false,
        depth,
        turrets: TurretYaws::default(),
        look: None,
        packing: None,
    });
    Some(e)
}

/// A placed object of `template` standing as its model does.
fn standing(
    models: &Models,
    ground: &Ground,
    id: u32,
    template: &str,
    position: [f32; 2],
    facing: [f32; 2],
) -> Thing {
    thing_at(
        ground,
        models.footing(template),
        id,
        template,
        position,
        facing,
    )
}

/// A placed object standing on the ground, for drawing what the sim adds.
pub(crate) fn thing_at(
    ground: &Ground,
    footing: Footing,
    id: u32,
    template: &str,
    [x, y]: [f32; 2],
    [fx, fy]: [f32; 2],
) -> Thing {
    Thing {
        head: tgck::map::Head {
            template: template.to_string(),
            class: tgck::map::ACTOR,
            id,
            name: String::new(),
            created: 0.0,
            position: [x, y, ground.stand_at(footing, [x, y])],
            facing: [fx, fy, 0.0],
            flags: 0,
        },
        placement: tgck::map::Placement {
            scale: 1.0,
            variation: -1,
            actor: 0,
            seen_by: 0,
            remembered: Vec::new(),
        },
        detail: Detail::None,
    }
}

/// Draws the units and buildings the sim has added since last time, such
/// as those commissioned or unpacked; a building still unpacking plays
/// its unpacking model in its place.
pub(crate) fn spawn_views(
    mut commands: Commands,
    sim: Res<Sim>,
    loaded: Res<Loaded>,
    mut drawn: ResMut<Drawn>,
    mut viewed: ResMut<Viewed>,
    mut assets: MapAssets,
) {
    let map = &loaded.map;
    let now = sim.0.time;
    for u in viewed.units..sim.0.units.len() {
        let unit = &sim.0.units[u];
        let organization = &sim.0.organizations[unit.organization];
        let template = unit.template.as_str();
        let thing = standing(
            &drawn.0,
            &map.ground,
            unit.id,
            template,
            unit.position,
            unit.facing,
        );
        let mut models = assets.models();
        spawn_unit_view(
            &mut commands,
            &mut drawn.0,
            &mut models,
            &map.ground,
            &thing,
            unit.trailer.as_ref(),
            organization.owner,
            u,
            made_at(now, now),
        );
    }
    viewed.units = sim.0.units.len();
    for (b, building) in sim
        .0
        .buildings
        .iter()
        .enumerate()
        .skip(viewed.buildings.len())
    {
        let (template, at) = (building.template.as_str(), building.position);
        let thing = standing(
            &drawn.0,
            &map.ground,
            building.id,
            template,
            at,
            building.facing,
        );
        let (models, parts) = (&mut drawn.0, &mut assets.models());
        let owner = Some(building.owner);
        let clock = made_at(building.created, now);
        let view = spawn_building_view(&mut commands, models, parts, &thing, owner, b, clock);
        if let Some(e) = view {
            commands.entity(e).insert(DespawnOnExit(Screen::Match));
        }
        viewed.buildings.push(view);
    }
    // Drawn as scenery is, so each plays its effects as it's first seen. A
    // marker is drawn again once what stood on it has gone.
    let covered: HashSet<u32> = (sim.0.props.iter())
        .filter(|p| p.covered())
        .map(|p| p.id)
        .collect();
    let was = std::mem::replace(&mut viewed.covered, covered);
    let made = sim.0.props.iter().skip(viewed.props);
    let freed = (sim.0.props.iter().take(viewed.props)).filter(|p| was.contains(&p.id));
    for prop in made.chain(freed.filter(|p| p.there())) {
        if prop.covered() {
            continue;
        }
        let (template, at) = (prop.template.as_str(), prop.position);
        let thing = standing(&drawn.0, &map.ground, prop.id, template, at, prop.facing);
        let mut models = assets.models();
        if let Some(e) = drawn
            .0
            .spawn_object(&mut commands, &mut models, &thing, prop.owner)
        {
            commands.entity(e).insert(DespawnOnExit(Screen::Match));
        }
    }
    viewed.props = sim.0.props.len();
}

/// The clock of a model spawned at game time `now` for what was made at
/// game time `made`.
fn made_at(made: f32, now: f32) -> ModelClock {
    ModelClock {
        made,
        now,
        ..default()
    }
}

/// The model a building plays in its place as it packs or unpacks.
#[derive(Component)]
#[require(render::shade::Shade)]
pub(crate) struct PackingView;

/// Map objects newly drawn, other than projectiles in flight and what
/// stands at wall places.
type NewObject = (
    Added<MapObject>,
    Without<effects::ProjectileView>,
    Without<crate::wall_places::WallPlaceView>,
);

/// Takes away the scenery the sim has cleared from under new buildings,
/// and the props it's taken off the map or put a building on.
pub(crate) fn clear_scenery(
    mut commands: Commands,
    sim: Res<Sim>,
    mut viewed: ResMut<Viewed>,
    added: Query<(Entity, &MapObject), NewObject>,
) {
    let viewed = &mut *viewed;
    // Props come both with the map's scenery and as the sim makes them.
    let props: HashMap<u32, usize> = match added.is_empty() {
        true => HashMap::new(),
        false => (sim.0.props.iter().enumerate())
            .map(|(i, p)| (p.id, i))
            .collect(),
    };
    for (e, object) in &added {
        let id = object.0.head.id;
        viewed.objects.insert(id, e);
        if let Some(&prop) = props.get(&id) {
            commands.entity(e).insert(PropView { prop });
        }
    }
    for id in &sim.0.cleared[viewed.cleared..] {
        if let Some(e) = viewed.objects.remove(id) {
            commands.entity(e).despawn();
        }
    }
    viewed.cleared = sim.0.cleared.len();
    // A prop goes only as the sim steps, but may be drawn after it went.
    if !sim.is_changed() && added.is_empty() {
        return;
    }
    for prop in (sim.0.props.iter()).filter(|p| p.gone || p.covered()) {
        if let Some(e) = viewed.objects.remove(&prop.id) {
            commands.entity(e).despawn();
        }
    }
}

/// Draws a building anew once it's upgraded into another, as it's next in
/// sight; one under the fog stays as it was last seen.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_upgrades(
    mut commands: Commands,
    sim: Res<Sim>,
    loaded: Res<Loaded>,
    fog: Res<fog::Fog>,
    mut drawn: ResMut<Drawn>,
    mut viewed: ResMut<Viewed>,
    mut assets: MapAssets,
    mut views: Query<(
        Entity,
        &BuildingView,
        &MapObject,
        Option<&mut effects::Seen>,
    )>,
) {
    let now = sim.0.time;
    for (old, view, object, seen) in &mut views {
        let b = view.building;
        let building = &sim.0.buildings[b];
        let template = building.template.as_str();
        if object.0.head.template == template || fog.building(b) != fog::Look::Shown {
            continue;
        }
        let (at, facing) = (building.position, building.facing);
        let ground = &loaded.map.ground;
        let thing = standing(&drawn.0, ground, building.id, template, at, facing);
        let (models, parts) = (&mut drawn.0, &mut assets.models());
        let owner = Some(building.owner);
        let clock = made_at(now, now);
        let new = spawn_building_view(&mut commands, models, parts, &thing, owner, b, clock);
        // Without a model of its own it keeps the one it had.
        let Some(new) = new else {
            continue;
        };
        commands.entity(new).insert(DespawnOnExit(Screen::Match));
        if let Some(mut seen) = seen {
            commands
                .entity(new)
                .insert(std::mem::take(&mut *seen).upgraded());
        }
        if let Some((packing, _)) = view.packing {
            commands.entity(packing).despawn();
        }
        commands.entity(old).despawn();
        viewed.buildings[b] = Some(new);
    }
}

/// On a building's root, put on afresh each time its model is.
#[derive(Component)]
pub(crate) struct Redressed;

/// Draws each building in the skin its stance gives it, changed as it's next
/// on screen; one under the fog stays as it was last seen.
#[allow(clippy::type_complexity)]
pub(crate) fn show_looks(
    mut commands: Commands,
    sim: Res<Sim>,
    fog: Res<fog::Fog>,
    mut drawn: ResMut<Drawn>,
    mut assets: MapAssets,
    mut views: Query<(
        Entity,
        &mut BuildingView,
        &MapObject,
        &SideColour,
        &Children,
        &OnScreen,
    )>,
) {
    let mut assets = assets.models();
    for (root, mut view, object, &colour, children, on_screen) in &mut views {
        let building = &sim.0.buildings[view.building];
        let seen = on_screen.0 && fog.building(view.building) == fog::Look::Shown;
        if !seen || building.gone() {
            continue;
        }
        let template = building.template.as_str();
        let look =
            (sim.0.building_look(view.building)).filter(|look| drawn.0.has_dress(template, look));
        if look == view.look.as_ref() {
            continue;
        }
        let made = (sim.0.unpacking_look_began(view.building)).unwrap_or(sim.0.time);
        drawn.0.redress(
            &mut commands,
            &mut assets,
            root,
            &object.0,
            look,
            colour,
            children,
            made_at(made, sim.0.time),
        );
        commands.entity(root).insert(Redressed);
        view.look = look.cloned();
    }
}

/// Plays a building's packing or unpacking model in its place while it
/// packs or unpacks, and hides it once it's packed up.
pub(crate) fn show_packing(
    mut commands: Commands,
    sim: Res<Sim>,
    mut drawn: ResMut<Drawn>,
    mut assets: MapAssets,
    mut views: Query<(&mut BuildingView, &MapObject, &mut Visibility)>,
    fog: Res<fog::Fog>,
) {
    for (mut view, object, mut visibility) in &mut views {
        if fog.building(view.building) != fog::Look::Shown {
            continue;
        }
        let building = &sim.0.buildings[view.building];
        let destroyed = matches!(building.state, State::Destroyed(_));
        // A building destroyed mid-way shows only its ruin, and one badly
        // damaged its skin for that.
        let unpacking = sim.0.unpacking_look_began(view.building);
        let wanted = match (unpacking, building.packing) {
            _ if destroyed || view.look.is_some() => None,
            (Some(began), _) => Some((began, true)),
            (None, Some((start, _))) => Some((start, false)),
            _ => None,
        };
        if view.packing.map(|(_, u)| u) != wanted.map(|(_, u)| u)
            && let Some((e, _)) = view.packing.take()
        {
            commands.entity(e).despawn();
        }
        let gone = matches!(building.state, State::Packed(..) | State::Sold(_));
        if let (Some((start, unpacking)), None) = (wanted, view.packing) {
            let into = (sim.0.time - start).max(0.0);
            let mut models = assets.models();
            let spawned = drawn.0.spawn_packing(
                &mut commands,
                &mut models,
                &object.0,
                building.owner,
                unpacking,
                into,
            );
            if let Some(e) = spawned {
                commands
                    .entity(e)
                    .insert((PackingView, DespawnOnExit(Screen::Match)));
                view.packing = Some((e, unpacking));
            }
        }
        let falling = building.descent.is_some();
        let shown = ui::visible(view.packing.is_none() && !gone && !falling);
        if !destroyed {
            visibility.set_if_neq(shown);
        }
    }
}

/// Queues the sounds `unit`'s last attack, by `owner`, starts with, heard
/// from `from`.
fn sound_attack(
    sounds: &mut sound::Sounds,
    time: &Time,
    sim: &sim::World,
    ground: &Ground,
    unit: &sim::Unit,
    from: sound::Spot,
    owner: u32,
) {
    let Some(attack) = unit.attack else {
        return;
    };
    let fighter = unit.fighter.as_ref();
    if let Some(w) = fighter.and_then(|f| f.weapons.get(attack.weapon)) {
        let to = sound::Spot::aimed(sim, ground, attack.on);
        sounds.shot(time, &w.effects.start_sounds, from, to, owner);
    }
}

/// Queues the sounds of `unit`'s last shot, by `owner`, heard from `from`.
fn sound_shot(
    sounds: &mut sound::Sounds,
    time: &Time,
    sim: &sim::World,
    ground: &Ground,
    unit: &sim::Unit,
    from: sound::Spot,
    owner: u32,
) {
    let weapon = (unit.shot).and_then(|(_, w)| unit.fighter.as_ref()?.weapons.get(w));
    let to = (unit.shot_at).map(|a| sound::Spot::aimed(sim, ground, a));
    let (Some(w), Some(to)) = (weapon, to) else {
        return;
    };
    sounds.shot(time, &w.sounds, from, to, owner);
    // A projectile's play as it lands.
    if w.flight.is_none() {
        let (applied, aimed) = (&unit.applied, unit.shot_at);
        effects::per_target_sounds(sounds, time, sim, ground, w, applied, aimed, from, owner);
    }
}

/// Places units between where the last two ticks left them, playing their
/// moving animation while they move, their attack as they fire and their
/// death as they die, each from the animations of the look their stance
/// gives them; the dead without one are hidden.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_units(
    sim: Res<Sim>,
    loaded: Res<Loaded>,
    fog: Res<fog::Fog>,
    fixed: Res<Time<Fixed>>,
    time: Res<Time>,
    mut sounds: ResMut<sound::Sounds>,
    mut views: Query<(
        &mut UnitView,
        &mut Transform,
        &mut Visibility,
        Option<&mut Playing>,
    )>,
    mut scripted: bevy::prelude::Local<usize>,
) {
    let t = fixed.overstep_fraction();
    let performs = performed(&sim.0, &mut scripted);
    for (mut view, mut transform, mut visibility, mut playing) in &mut views {
        let unit = &sim.0.units[view.unit];
        let owner = sim.0.organizations[unit.organization].owner;
        // Neither seen nor heard in the fog.
        let seen = fog.shows_unit(view.unit);
        let me = Target::Unit(view.unit);
        let heard_at = || sound::Spot::of(&sim.0, &loaded.map.ground, me);
        if unit.left.is_some() || unit.awaited || unit.in_air() {
            // What's in the air is drawn with its delivery.
            visibility.set_if_neq(Visibility::Hidden);
            let attacked = unit.attack.map(|a| a.started);
            // What flies sounds its attacks all the same, a bomber's drop
            // among them.
            if unit.in_air() && seen && attacked != view.attacked {
                let ground = &loaded.map.ground;
                sound_attack(&mut sounds, &time, &sim.0, ground, unit, heard_at(), owner);
            }
            view.attacked = attacked;
            if unit.in_air() && unit.shot != view.shot {
                view.shot = unit.shot;
                if seen {
                    let ground = &loaded.map.ground;
                    sound_shot(&mut sounds, &time, &sim.0, ground, unit, heard_at(), owner);
                }
            }
            continue;
        }
        // A truck that packed back up from its building is seen again, as
        // is a member that's arrived or been replaced.
        if unit.alive() {
            visibility.set_if_neq(ui::visible(seen));
            if view.dead {
                view.dead = false;
                if let Some(p) = playing.as_mut() {
                    p.revive();
                }
            }
        }
        // Its stance's look, before a death that starts in it.
        if let Some(p) = playing.as_mut() {
            p.set_look(sim.0.stance_look(view.unit).map(|l| l.as_str()));
        }
        if !unit.alive() && !view.dead {
            view.dead = true;
            // One who died in the air did so before he's drawn here.
            if seen && unit.landed.is_none() {
                sounds.cue(
                    &time,
                    unit.template.as_str(),
                    |a| &a.destroyed,
                    heard_at(),
                    owner,
                );
            }
            // As the simulation picked it; with none, it lies as it stood.
            // It started as he died, which for one killed in the air was
            // before he's drawn here.
            if let Some(p) = playing.as_mut() {
                let died = unit.died.unwrap_or(sim.0.time);
                let into = (sim.0.time - died).max(0.0);
                p.die(unit.death.as_ref().map(|d| d.as_str()), into);
            }
        }
        if let (Some(p), Some((_, ids)), true) = (
            playing.as_mut(),
            performs
                .iter()
                .rfind(|(on, _)| *on == Target::Unit(view.unit)),
            unit.alive(),
        ) {
            p.use_ability(ids.as_str());
        }
        // Its remains, till they're taken off.
        let sunk = match (unit.alive(), sim.0.unit_remains(view.unit)) {
            (false, Some(r)) => sunk(r, sim.time_at(t)),
            _ => Some(0.0),
        };
        if !unit.alive() {
            visibility.set_if_neq(ui::visible(seen && sunk.is_some()));
        }
        // Its animation starts ahead of the shot, which may never come.
        let attacked = unit.attack.map(|a| a.started);
        if attacked != view.attacked {
            view.attacked = attacked;
            if seen {
                let ground = &loaded.map.ground;
                sound_attack(&mut sounds, &time, &sim.0, ground, unit, heard_at(), owner);
            }
            let weapon = (unit.attack).and_then(|a| unit.fighter.as_ref()?.weapons.get(a.weapon));
            if let (Some(p), Some(ids)) = (
                playing.as_mut(),
                weapon.and_then(|w| w.animation.as_deref()),
            ) {
                p.use_ability(ids);
            }
        }
        if unit.shot != view.shot {
            view.shot = unit.shot;
            if seen {
                let ground = &loaded.map.ground;
                sound_shot(&mut sounds, &time, &sim.0, ground, unit, heard_at(), owner);
            }
        }
        // Its defender weapons sound as a building's do, and play no
        // attack of its own.
        let defender = unit.defender.as_ref();
        if let Some(d) = defender.filter(|d| d.shot != view.defended) {
            view.defended = d.shot;
            let weapon = (d.shot).and_then(|(_, w)| unit.fighter.as_ref()?.weapons.get(w));
            let ground = &loaded.map.ground;
            let to = (d.shot_at).map(|a| sound::Spot::aimed(&sim.0, ground, a));
            if let (Some(w), Some(to), true) = (weapon, to, seen) {
                // Its attack starts as it fires.
                sounds.shot(&time, &w.effects.start_sounds, heard_at(), to, owner);
                sounds.shot(&time, &w.sounds, heard_at(), to, owner);
                // A projectile's play as it lands.
                if w.flight.is_none() {
                    let from = heard_at();
                    effects::per_target_sounds(
                        &mut sounds,
                        &time,
                        &sim.0,
                        ground,
                        w,
                        &d.applied,
                        d.shot_at,
                        from,
                        owner,
                    );
                }
            }
        }
        if unit.fidget != view.fidget {
            view.fidget = unit.fidget.clone();
            if let (Some(p), Some((_, ids))) = (playing.as_mut(), unit.fidget.as_ref()) {
                p.use_ability(ids.as_str());
            }
        }
        if unit.mend_started != view.mend_started {
            view.mend_started = unit.mend_started;
            let repair =
                (unit.mend_started).and_then(|(_, i)| unit.fighter.as_ref()?.repairs.get(i));
            if let (Some(r), Some(target), true) = (repair, unit.target, seen) {
                let to = sound::Spot::of(&sim.0, &loaded.map.ground, target);
                sounds.shot(&time, &r.start_sounds, heard_at(), to, owner);
            }
            if let (Some(p), Some(ids)) = (
                playing.as_mut(),
                repair.and_then(|r| r.animation.as_deref()),
            ) {
                p.use_ability(ids);
            }
        }
        if unit.mended != view.mended {
            view.mended = unit.mended;
            let repair = unit
                .mended
                .and_then(|(_, i)| unit.fighter.as_ref()?.repairs.get(i));
            if let (Some(r), Some(target), true) = (repair, unit.target, seen) {
                let to = sound::Spot::of(&sim.0, &loaded.map.ground, target);
                sounds.shot(&time, &r.sounds, heard_at(), to, owner);
            }
        }
        // Set only as it changes, so units standing still aren't moved anew.
        let mut placed = *transform;
        (placed.translation, placed.rotation) = pose(
            &loaded.map.ground,
            unit.drawn_at(t),
            unit.facing,
            view.conform,
            view.footing,
        );
        // Shot down from the air, it lies as it hit: its taxi height over
        // the ground, under any water, and nosed down as it dived.
        if let Some((taxi, dive)) = sim.0.crashed(view.unit) {
            let ground = &loaded.map.ground;
            let at = unit.drawn_at(t);
            let (over, turned) = pose(ground, at, unit.facing, None, Footing::Ground);
            placed.translation = over + Vec3::Y * taxi;
            placed.rotation = crate::deliveries::nose_down(unit.facing, dive) * turned;
        }
        placed.translation.y -= view.depth * sunk.unwrap_or(1.0);
        transform.set_if_neq(placed);
        if unit.alive() && unit.moving() != view.moving {
            view.moving = unit.moving();
            let event: fn(&data::ObjectAudio) -> &Vec<_> = match view.moving {
                true => |a| &a.start_moving,
                false => |a| &a.stop_moving,
            };
            if seen {
                sounds.cue(&time, unit.template.as_str(), event, heard_at(), owner);
            }
        }
        if let (Some(p), Some(fighter)) = (playing.as_mut(), &unit.fighter) {
            turn_turrets(p, fighter, &unit.turrets, &mut view.turrets, sim.0.steps, t);
        }
        if let Some(mut playing) = playing.filter(|_| unit.alive()) {
            playing.set_moving(unit.walking().then(|| unit.travel_speed()));
            playing.set_idle(sim.0.attack_idle(view.unit));
        }
    }
}

/// Draws the dead and destroyed with their death models, those that have
/// one, from the moment they die; a building under the fog stays as it was
/// last seen.
#[allow(clippy::type_complexity)]
pub(crate) fn show_wrecks(
    mut commands: Commands,
    sim: Res<Sim>,
    fog: Res<fog::Fog>,
    mut drawn: ResMut<Drawn>,
    mut assets: MapAssets,
    mut wrecks: Query<(
        Entity,
        &mut render::models::Wreck,
        &MapObject,
        &SideColour,
        &Children,
        Option<&UnitView>,
        Option<&BuildingView>,
        Option<&PropView>,
    )>,
    mut visibilities: Query<&mut Visibility, Without<render::models::Wreck>>,
) {
    let mut models = assets.models();
    for (root, mut wreck, object, &colour, children, unit, building, prop) in &mut wrecks {
        let dead = match (unit, building, prop) {
            (Some(view), _, _) => sim.0.units[view.unit].died.is_some(),
            (_, Some(view), _) if fog.building(view.building) == fog::Look::Shown => {
                matches!(sim.0.buildings[view.building].state, State::Destroyed(_))
            }
            (_, _, Some(view)) => sim.0.props[view.prop].died.is_some(),
            _ => continue,
        };
        drawn.0.show_wreck(
            &mut commands,
            &mut models,
            root,
            &object.0,
            &mut wreck,
            colour,
            children,
            dead,
            &mut visibilities,
        );
    }
}

/// Paints each thing in its owner's colour as the person playing knows it:
/// a building out of sight in its owner's when last seen.
#[allow(clippy::type_complexity)]
pub(crate) fn follow_owners(
    sim: Res<Sim>,
    fog: Res<fog::Fog>,
    drawn: Res<Drawn>,
    mut views: Query<(
        &mut SideColour,
        AnyOf<(&UnitView, &TrailerView, &BuildingView, &PropView)>,
    )>,
) {
    let sim = &sim.0;
    let unit_owner = |u: usize| sim.organizations[sim.units[u].organization].owner;
    for (mut colour, view) in &mut views {
        let owner = match view {
            (Some(view), ..) => Some(unit_owner(view.unit)),
            (_, Some(view), ..) => Some(unit_owner(view.unit)),
            (_, _, Some(view), _) => fog.owner(sim, view.building),
            (_, _, _, Some(view)) => sim.props[view.prop].owner,
            _ => continue,
        };
        colour.set_if_neq(SideColour(drawn.0.colour_of(owner)));
    }
}

/// Turns the node each of `fighter`'s turrets names to where `aims`
/// points it after `steps` from the thing's facing, which each is modelled
/// pointing along, blended from the step before by `t`. One no weapon
/// aims, or not yet turned, is drawn at its start.
fn turn_turrets(
    playing: &mut Playing,
    fighter: &data::Fighter,
    aims: &[sim::TurretAim],
    drawn: &mut TurretYaws,
    steps: u64,
    t: f32,
) {
    if drawn.steps != Some(steps) {
        let aims: Vec<f32> = aims.iter().map(|aim| aim.yaw).collect();
        drawn.update(steps, turret_yaws(fighter, &aims));
    }
    for (node, yaw) in turret_turns(fighter, drawn, t) {
        playing.turn(node.as_str(), yaw);
    }
}

/// Where each of `fighter`'s turrets points, as `aims` has them; one not
/// yet turned is at its start.
fn turret_yaws(fighter: &data::Fighter, aims: &[f32]) -> Vec<f32> {
    (fighter.turrets.iter().enumerate())
        .map(|(i, turret)| aims.get(i).copied().unwrap_or(turret.start))
        .collect()
}

/// Each of `fighter`'s turrets' nodes with the yaw it's `drawn` at, a
/// fraction `t` into the tick.
fn turret_turns<'a>(
    fighter: &'a data::Fighter,
    drawn: &TurretYaws,
    t: f32,
) -> Vec<(&'a data::Id, f32)> {
    (fighter.turrets.iter().enumerate())
        .filter_map(|(i, turret)| Some((turret.node.as_ref()?, drawn.at(i, t)?)))
        .collect()
}

/// A thing's turrets' directions over the last two ticks it was drawn
/// in, to be blended between as its other movement is.
#[derive(Default)]
struct TurretYaws {
    steps: Option<u64>,
    was: Vec<f32>,
    now: Vec<f32>,
}

impl TurretYaws {
    /// Takes `yaws` as the directions after `steps`, once a step.
    fn update(&mut self, steps: u64, yaws: Vec<f32>) {
        if self.steps == Some(steps) {
            return;
        }
        // First drawn, it was where it is.
        let was = match self.steps {
            Some(_) => std::mem::take(&mut self.now),
            None => yaws.clone(),
        };
        (self.was, self.now, self.steps) = (was, yaws, Some(steps));
    }

    /// Turret `i`'s direction a fraction `t` of the way from the tick
    /// before to the last, the shorter way round.
    fn at(&self, i: usize, t: f32) -> Option<f32> {
        let now = *self.now.get(i)?;
        let was = self.was.get(i).copied().unwrap_or(now);
        let turn = (now - was + PI).rem_euclid(TAU) - PI;
        Some(was + turn * t)
    }
}

/// How far into its sinking `remains` are, from 0 while they rot to 1 as
/// they go, at game time `now`; `None` once taken off.
pub(crate) fn sunk(remains: sim::Remains, now: f32) -> Option<f32> {
    let [sinking, gone] = [remains.sinking, remains.gone];
    match now < gone {
        true => Some(((now - sinking) / (gone - sinking)).clamp(0.0, 1.0)),
        false => None,
    }
}

/// Plays buildings' attacks as they fire, sinks the destroyed into the
/// ground, and sinks a site an effect lowers by the share of its health
/// it's yet to gain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_buildings(
    sim: Res<Sim>,
    loaded: Res<Loaded>,
    fog: Res<fog::Fog>,
    fixed: Res<Time<Fixed>>,
    time: Res<Time>,
    mut sounds: ResMut<sound::Sounds>,
    lowering: Query<&effects::Lowers>,
    mut views: Query<(
        Entity,
        &mut BuildingView,
        &mut Transform,
        &mut Visibility,
        Option<&mut Playing>,
    )>,
    mut scripted: bevy::prelude::Local<usize>,
) {
    // The sound of a fall is for one seen to fall, not first seen fallen.
    const FRESH: f32 = 3.0;
    let lowered: Vec<Entity> = lowering.iter().map(|l| l.0).collect();
    let performs = performed(&sim.0, &mut scripted);
    for (e, mut view, mut transform, mut visibility, mut playing) in &mut views {
        // Left as last seen until seen again.
        if fog.building(view.building) != fog::Look::Shown {
            continue;
        }
        let building = &sim.0.buildings[view.building];
        if let (State::Destroyed(fell), false) = (building.state, view.destroyed) {
            view.destroyed = true;
            // Not for one that fell out of sight, first seen fallen now.
            let since = sim.0.time - fell;
            if since < FRESH {
                let (at, owner) = (building.position, building.owner);
                sounds.cue(
                    &time,
                    building.template.as_str(),
                    |a| &a.destroyed,
                    at,
                    owner,
                );
            }
        }
        // What's in the air is drawn with its delivery.
        if building.descent.is_some() {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        // One that came down somewhere other than where it was let go.
        let [x, y] = building.position;
        let here = world(x, y, view.placed.y);
        if here != view.placed {
            let height = loaded
                .map
                .ground
                .stand_at(Footing::Ground, building.position);
            view.placed = world(x, y, height);
        }
        if let Some(remains) = sim.0.building_remains(view.building) {
            match sunk(remains, sim.time_at(fixed.overstep_fraction())) {
                // Shown even to a side that never saw it standing.
                Some(sunk) => {
                    transform.translation = view.placed - Vec3::Y * view.depth * sunk;
                    visibility.set_if_neq(Visibility::Inherited);
                }
                None => *visibility = Visibility::Hidden,
            }
            continue;
        }
        let missing = match lowered.contains(&e) {
            true => {
                1.0 - (building.health / sim.0.building_max_health(view.building)).clamp(0.0, 1.0)
            }
            false => 0.0,
        };
        let at = view.placed - Vec3::Y * view.depth * missing;
        if transform.translation != at {
            transform.translation = at;
        }
        let performing = performs
            .iter()
            .rfind(|(on, _)| *on == Target::Building(view.building));
        if let (Some(p), Some((_, ids))) = (playing.as_mut(), performing) {
            p.use_ability(ids.as_str());
        }
        if let Some(p) = playing.as_mut() {
            let t = fixed.overstep_fraction();
            let drawn = &mut view.turrets;
            turn_turrets(
                p,
                &building.fighter,
                &building.turrets,
                drawn,
                sim.0.steps,
                t,
            );
        }
        if building.shot != view.shot {
            view.shot = building.shot;
            let weapon = building
                .shot
                .and_then(|(_, w)| building.fighter.weapons.get(w));
            let ground = &loaded.map.ground;
            let to = (building.shot_at).map(|a| sound::Spot::aimed(&sim.0, ground, a));
            if let (Some(w), Some(to)) = (weapon, to) {
                let (from, owner) = (building.position, building.owner);
                // Its attack starts as it fires.
                sounds.shot(&time, &w.effects.start_sounds, from, to, owner);
                sounds.shot(&time, &w.sounds, from, to, owner);
                // A projectile's play as it lands.
                if w.flight.is_none() {
                    let (applied, aimed) = (&building.applied, building.shot_at);
                    effects::per_target_sounds(
                        &mut sounds,
                        &time,
                        &sim.0,
                        ground,
                        w,
                        applied,
                        aimed,
                        from.into(),
                        owner,
                    );
                }
            }
            if let (Some(p), Some(ids)) = (
                playing.as_mut(),
                weapon.and_then(|w| w.animation.as_deref()),
            ) {
                p.use_ability(ids);
            }
        }
    }
}

/// The animations triggers have had things play since `seen` of what
/// they've shown, which it's moved past.
fn performed(sim: &sim::World, seen: &mut usize) -> Vec<(Target, data::Id)> {
    let shown = &sim.triggers.shown;
    let fresh = shown.get(*seen..).unwrap_or_default();
    *seen = shown.len();
    (fresh.iter())
        .filter_map(|s| match &s.scripted {
            sim::Scripted::Animation { thing, animation } => Some((*thing, animation.clone())),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attack_sounds_as_it_starts_before_its_shot() {
        let mut sim = crate::orders::testing::fresh();
        let cue = |audio: &str, at: &str| data::Cue {
            audio: audio.into(),
            at: at.into(),
            delay: 0.0,
            looping: false,
            every: 1,
        };
        let effects = data::WeaponEffects {
            start_sounds: vec![cue("swing", "SELF"), cue("cast", "TARGET_GROUND")],
            ..Default::default()
        };
        sim.units[0].fighter = Some(data::Fighter {
            weapons: vec![data::Weapon {
                effects,
                sounds: vec![cue("shot", "SELF")],
                ..Default::default()
            }],
            ..Default::default()
        });
        let ground = Ground::from_heights(vec![0.0; 4]);
        let from = sound::Spot::Ground([1.0, 2.0]);
        let heard = |sim: &sim::World| {
            let mut sounds = sound::Sounds::of(Default::default(), &[]);
            let time = Time::<()>::default();
            sound_attack(&mut sounds, &time, sim, &ground, &sim.units[0], from, 1);
            sounds.heard_from()
        };
        assert_eq!(heard(&sim), []);
        // Nothing has been fired yet.
        let spot = [5.0, 6.0];
        sim.units[0].attack = Some(sim::Attack {
            started: 1.0,
            ends: 2.0,
            weapon: 0,
            on: sim::ShotAt::Ground(spot),
        });
        assert_eq!(heard(&sim), [Some(from), Some(sound::Spot::Ground(spot))]);
    }

    #[test]
    fn every_turret_is_drawn_from_its_start_whether_a_weapon_aims_it_or_not() {
        let turret = |node: &str, start: f32| data::Turret {
            turn_rate: 1.0,
            sweep: TAU,
            start,
            reset: None,
            offset: [0.0; 2],
            node: Some(data::Id::from(node)),
        };
        let fighter = data::Fighter {
            turrets: vec![turret("gun", 0.5), turret("light", 1.5)],
            ..Default::default()
        };
        let mut drawn = TurretYaws::default();
        // Neither turned yet, the gun turned later.
        drawn.update(1, turret_yaws(&fighter, &[]));
        let turns = turret_turns(&fighter, &drawn, 0.5);
        assert_eq!(turns, [(&"gun".into(), 0.5), (&"light".into(), 1.5)]);
        drawn.update(2, turret_yaws(&fighter, &[1.0]));
        let turns = turret_turns(&fighter, &drawn, 1.0);
        assert_eq!(turns, [(&"gun".into(), 1.0), (&"light".into(), 1.5)]);
    }

    #[test]
    fn turrets_are_drawn_blended_between_their_last_two_ticks_the_short_way_round() {
        let mut drawn = TurretYaws::default();
        let at = |drawn: &TurretYaws, t: f32, yaw: f32| {
            let at = drawn.at(0, t).unwrap();
            assert!((at - yaw).abs() < 1e-5, "{at} at {t}, not {yaw}");
        };
        // First drawn where it is, its start included.
        drawn.update(5, vec![1.0]);
        at(&drawn, 0.5, 1.0);
        assert_eq!(drawn.at(1, 0.5), None);
        // Drawn again within the tick, nothing changes.
        drawn.update(5, vec![9.0]);
        at(&drawn, 0.5, 1.0);
        drawn.update(6, vec![2.0]);
        at(&drawn, 0.0, 1.0);
        at(&drawn, 0.5, 1.5);
        at(&drawn, 1.0, 2.0);
        // Across the half turn, through it rather than round the rest.
        drawn.update(7, vec![-PI + 0.1]);
        at(&drawn, 0.5, 2.0 + (PI - 1.9) / 2.0);
    }
}
