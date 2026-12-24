//! What's drawn on the map over what's selected or focused: the marks and
//! health bars each thing's template names, and the selection box.

use std::collections::{HashMap, HashSet};

use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use tgdata::{Fitted, Footing, Id, ThingMarks};
use tgrender::camera::RtsCamera;
use tgrender::decals::DecalMaterial;
use tgrender::models::GroundSize;
use tgrender::overlay::{self, Bars, Mark};
use tgrender::space::world;
use tgrender::{MapAssets, MapObject, Tint};
use tgsim::{Moved, Relation, World};

use crate::pointing::InFocus;
use crate::selection::Thing;
use crate::ui_scale::{OnMap, overlaps_view, place_on_map, within_view};
use crate::views::{BuildingView, UnitView, Viewed};
use crate::{Drawn, Loaded, Local, Screen, Selection, Sim, flares, ui};

/// What things are marked with and how each mark is drawn.
#[derive(Resource)]
pub(crate) struct Marks {
    /// How marks round their things are sized to them.
    ovals: tgdata::OvalMarks,
    /// The flat square marks on the ground are drawn on.
    square: Handle<Mesh>,
    /// What marks each template's things.
    of: HashMap<Id, ThingMarks>,
    /// How each effect that marks things is drawn.
    looks: HashMap<Id, MarkLook>,
    /// The bar showing a relay's supply stockpile.
    stockpile: Option<Id>,
}

/// How an effect that marks things is drawn.
enum MarkLook {
    /// A picture on the ground round the thing, in one material for each
    /// of [`TINTS`], and how many world units across it is for a thing too
    /// small to size it by.
    Ground([Handle<DecalMaterial>; 3], f32),
    /// A model where the thing is.
    Model {
        path: String,
        texture_dirs: Vec<String>,
    },
}

impl Marks {
    /// The bar showing the health of `template`'s things.
    fn health_bar(&self, template: &Id) -> Option<&Id> {
        self.of.get(template)?.health_bar.as_ref()
    }

    /// The effects marking one of `template`'s things, by whether it's
    /// `selected` and `focused`.
    fn on(&self, template: &Id, selected: bool, focused: bool) -> impl Iterator<Item = &Id> {
        let of = self.of.get(template);
        of.into_iter()
            .flat_map(move |m| marking(m, selected, focused))
    }
}

/// Which of `marks` show on a thing by whether it's `selected` and
/// `focused`: one whose health bar shows it's selected has no other mark for
/// that ([selection](../../../docs/spec/selection.toml#selected-mark)).
fn marking(marks: &ThingMarks, selected: bool, focused: bool) -> impl Iterator<Item = &Id> {
    let selected = (marks.selected.as_ref()).filter(|_| selected && marks.health_bar.is_none());
    let focused = marks.focused.as_ref().filter(|_| focused);
    selected.into_iter().chain(focused)
}

/// A thing that's marked, a flare by its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Marked {
    Unit(usize),
    Building(usize),
    Flare(u32),
}

/// A mark to draw on `thing`: the effect it is, where it goes and which of
/// [`TINTS`] it's in.
struct Wanted<'a> {
    thing: Marked,
    vfx: &'a Id,
    position: [f32; 2],
    facing: [f32; 2],
    /// Twice how far the thing reaches across and along the ground.
    reach: [f32; 2],
    /// Where a mark that's a model stands.
    stands: Vec3,
    tint: usize,
}

/// The marks that are models: those wanted this frame, each with where it
/// stands and its tint, and those drawn; `None` for one that can't be.
#[derive(Resource, Default)]
pub(crate) struct ModelMarks {
    wanted: Vec<((Marked, Id), Vec3, usize)>,
    drawn: HashMap<(Marked, Id), Option<Entity>>,
}

/// The box drawn while dragging to select organizations.
#[derive(Component)]
pub(crate) struct SelectionBox;

/// A mark round a building, draped over the ground in a mesh of its own:
/// which building, how big, and the effect it is.
#[derive(Component, Clone, PartialEq)]
pub(crate) struct DrapedMark(usize, Vec2, Id);

/// The things flashing as targets, each with when it began on the real
/// clock, and how many of the sim's scripted shows have been looked at.
#[derive(Resource)]
pub(crate) struct Flashes {
    look: tgdata::TargetFlash,
    things: Vec<(Flashed, f32)>,
    seen: usize,
}

/// What flashes: an organization's banner, or a unit's or building's mark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Flashed {
    Organization(usize),
    Unit(usize),
    Building(usize),
}

impl Flashes {
    fn new(look: tgdata::TargetFlash) -> Self {
        Flashes {
            look,
            things: Vec::new(),
            seen: 0,
        }
    }

    /// Starts `thing` flashing at `now`, again if it already was.
    fn start(&mut self, thing: Flashed, now: f32) {
        self.things.retain(|(t, _)| *t != thing);
        self.things.push((thing, now));
    }

    /// Ends the flashes run out at `now`, but for those still focused,
    /// which blink on the same beat until they aren't.
    fn end(&mut self, now: f32, focused: impl Fn(Flashed) -> bool) {
        let length = self.look.toggle * self.look.toggles as f32;
        self.things
            .retain(|&(t, began)| now - began < length || focused(t));
    }

    /// Whether `thing`'s mark shows at `now`: on the flash's beat while
    /// it flashes, otherwise while it's `focused`.
    pub(crate) fn marked(&self, thing: Flashed, focused: bool, now: f32) -> bool {
        match self.things.iter().find(|(t, _)| *t == thing) {
            Some(&(_, began)) => (((now - began) / self.look.toggle) as u64).is_multiple_of(2),
            None => focused,
        }
    }

    fn flashing(&self) -> impl Iterator<Item = Flashed> + '_ {
        self.things.iter().map(|&(t, _)| t)
    }
}

/// Starts what triggers flash, and ends flashes that have run out.
pub(crate) fn flash(
    sim: Res<Sim>,
    focus: InFocus,
    time: Res<Time<Real>>,
    mut flashes: ResMut<Flashes>,
    orders: Option<ResMut<crate::orders::Orders>>,
) {
    let now = time.elapsed_secs();
    // What an order's aimed at flashes once it's asked for.
    for aimed in orders.map(|mut o| o.take_aimed()).unwrap_or_default() {
        for thing in aimed_things(&sim.0, aimed) {
            flashes.start(thing, now);
        }
    }
    let shown = &sim.0.triggers.shown;
    for s in shown.get(flashes.seen..).unwrap_or_default() {
        if let tgsim::Scripted::Flash {
            organization,
            things,
        } = &s.scripted
        {
            let things = things.iter().map(|t| match *t {
                tgsim::Target::Unit(u) => Flashed::Unit(u),
                tgsim::Target::Building(b) => Flashed::Building(b),
            });
            for thing in organization
                .map(Flashed::Organization)
                .into_iter()
                .chain(things)
            {
                flashes.start(thing, now);
            }
        }
    }
    flashes.seen = shown.len();
    flashes.end(now, |thing| focuses(&sim.0, &focus, thing));
}

/// What flashes for an order aimed at `aimed`: a regiment's banner with
/// its units, or the one thing.
fn aimed_things(sim: &World, aimed: tgsim::Shelled) -> Vec<Flashed> {
    match aimed {
        tgsim::Shelled::Thing(tgsim::Piece::Organization(r)) if r < sim.organizations.len() => {
            let units = sim.survivors(r).map(Flashed::Unit);
            std::iter::once(Flashed::Organization(r))
                .chain(units)
                .collect()
        }
        tgsim::Shelled::Thing(tgsim::Piece::Building(b)) => vec![Flashed::Building(b)],
        tgsim::Shelled::Unit(u) => vec![Flashed::Unit(u)],
        _ => Vec::new(),
    }
}

/// Whether `focus` is on `thing`, a unit counting as its organization and a
/// city's building as its city.
fn focuses(sim: &World, focus: &InFocus, thing: Flashed) -> bool {
    match thing {
        Flashed::Organization(r) => focus.holds(Thing::Organization(r)),
        Flashed::Unit(u) => focus.holds(Thing::Organization(sim.units[u].organization)),
        Flashed::Building(b) => focus.things().any(|t| match t {
            Thing::Building(f) => f == b || sim.city_buildings(f).contains(&b),
            _ => false,
        }),
    }
}

/// One of the health bars drawn over the screen.
#[derive(Component)]
pub(crate) struct HealthBar;

/// Loads what [`show_focus`] and [`show_health`] draw with, and the box
/// [`select`] draws.
pub(crate) fn setup_overlays(
    mut commands: Commands,
    loaded: Res<Loaded>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<DecalMaterial>>,
    mut images: ResMut<Assets<Image>>,
    formats: Res<CompressedImageFormatSupport>,
) {
    let game = &loaded.game;
    let vfx = game.vfx();
    let of = game.thing_marks();
    let stockpile = game.stockpile_bar();
    let bars: HashSet<Id> = (of.values().filter_map(|m| m.health_bar.clone()))
        .chain(stockpile.clone())
        .collect();
    commands.insert_resource(Bars::load(game, &vfx, bars, &mut images, formats.0));
    let mut looks = HashMap::new();
    for id in of
        .values()
        .flat_map(|m| [&m.selected, &m.focused])
        .flatten()
    {
        if looks.contains_key(id) {
            continue;
        }
        let Some(v) = vfx.get(id) else {
            continue;
        };
        let look = match (&v.fitted, &v.model) {
            (Some(Fitted { texture, size }), _) => {
                let image = overlay::mark_image(game, texture, formats.0).map(|i| images.add(i));
                let tinted =
                    TINTS.map(|c| materials.add(overlay::ground_mark_material(image.clone(), c)));
                MarkLook::Ground(tinted, *size)
            }
            (None, Some(path)) => MarkLook::Model {
                path: path.clone(),
                texture_dirs: v.texture_dirs.clone(),
            },
            // Such as the world map's, which tint their territory.
            (None, None) => continue,
        };
        looks.insert(id.clone(), look);
    }
    commands.insert_resource(Marks {
        ovals: game.oval_marks(),
        square: meshes.add(overlay::flat_square()),
        of,
        looks,
        stockpile,
    });
    commands.insert_resource(ModelMarks::default());
    commands.insert_resource(Flashes::new(loaded.game.target_flash()));
    commands.spawn((
        SelectionBox,
        Node {
            position_type: PositionType::Absolute,
            border: UiRect::all(px(1)),
            ..default()
        },
        BorderColor::all(OWN),
        BackgroundColor(OWN.with_alpha(0.1)),
        Visibility::Hidden,
        GlobalZIndex(ui::layer::SELECTING),
        Pickable::IGNORE,
        DespawnOnExit(Screen::Match),
    ));
}

pub(crate) const OWN: Color = Color::srgb(0.1, 0.9, 0.1);
const FRIEND: Color = Color::srgb(0.2, 0.55, 1.0);
const OTHER: Color = Color::srgb(0.95, 0.15, 0.1);
/// What marks things by how their owner stands toward the player, by
/// [`tint`].
pub(crate) const TINTS: [Color; 3] = [OWN, FRIEND, OTHER];

/// Which of [`Marks`]' tints suits what `owner` owns.
pub(crate) fn tint(sim: &World, local: Option<u32>, owner: u32) -> usize {
    match local.map(|p| sim.sides.relation(p, owner)) {
        Some(Relation::Itself) => 0,
        Some(Relation::Ally) => 1,
        _ => 2,
    }
}

type ShownMark = (
    &'static mut Transform,
    &'static mut MeshMaterial3d<DecalMaterial>,
    &'static mut Visibility,
);

/// Marks what's selected, under the cursor or flashing as its template says
/// ([selection](../../../docs/spec/selection.toml#selection-marks)).
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_focus(
    mut commands: Commands,
    focus: InFocus,
    selection: Res<Selection>,
    sim: Res<Sim>,
    loaded: Res<Loaded>,
    local: Res<Local>,
    marks: Res<Marks>,
    mut models: ResMut<ModelMarks>,
    (fixed, real): (Res<Time<Fixed>>, Res<Time<Real>>),
    (flashes, fog): (Res<Flashes>, Res<crate::fog::Fog>),
    units: Query<(&UnitView, Option<&GroundSize>)>,
    viewed: Res<Viewed>,
    buildings: Query<(&BuildingView, &MapObject, Option<&GroundSize>)>,
    mut shown: Query<ShownMark, (With<Mark>, Without<DrapedMark>)>,
    mut draped: Query<(Entity, &DrapedMark, &mut MeshMaterial3d<DecalMaterial>)>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let ground = &loaded.map.ground;
    let t = fixed.overstep_fraction();
    let now = real.elapsed_secs();
    let cutscene = sim.0.triggers.cutscene;
    let mut wanted = Vec::new();
    // Nothing's focused in a scripted scene (`pointing::unfocus`), nor does
    // anything show that it's selected.
    let selected = |thing: Marked| {
        !cutscene
            && match thing {
                Marked::Unit(u) => {
                    let r = sim.0.units[u].organization;
                    selection.organizations().contains(&r)
                }
                Marked::Building(b) => selection.building() == Some(b),
                Marked::Flare(id) => selection.flare() == Some(id),
            }
    };
    for flare in &sim.0.flares {
        let thing = Marked::Flare(flare.id);
        let focused = focus.holds(Thing::Flare(flare.id));
        for vfx in marks.on(&flare.template, selected(thing), focused) {
            wanted.push(Wanted {
                thing,
                vfx,
                position: sim.0.flare_position(flare),
                facing: [0.0, 1.0],
                reach: [0.0; 2],
                stands: flares::drawn_at(&sim.0, ground, flare),
                tint: tint(&sim.0, local.0, flare.owner),
            });
        }
    }
    // What's focused, and what flashes where the player can see it, each
    // marked on the flash's beat while it flashes.
    let flashed = flashes.flashing().filter(|_| !cutscene);
    let mut ringed: Vec<usize> = Vec::new();
    let mut boxed: Vec<usize> = Vec::new();
    for thing in focus.things() {
        match thing {
            Thing::Organization(r) => {
                let units = sim.0.organizations[r].units.iter().copied();
                ringed.extend(units.filter(|&u| fog.shows_unit(u)));
            }
            // With the rest of its city, as far as the player knows of it.
            Thing::Building(b) => {
                for o in sim.0.city_buildings(b) {
                    let known = o == b || fog.building(o) != crate::fog::Look::Hidden;
                    if known && !boxed.contains(&o) {
                        boxed.push(o);
                    }
                }
            }
            Thing::Flare(_) => {}
        }
    }
    for thing in flashed {
        match thing {
            Flashed::Unit(u) if fog.shows_unit(u) && !ringed.contains(&u) => ringed.push(u),
            Flashed::Building(b)
                if fog.building(b) != crate::fog::Look::Hidden && !boxed.contains(&b) =>
            {
                boxed.push(b)
            }
            _ => {}
        }
    }
    let reach = |size: Option<&GroundSize>| size.map_or([0.0; 2], |g| g.0.to_array());
    for (view, ground_size) in &units {
        let u = view.unit;
        let unit = &sim.0.units[u];
        let thing = Marked::Unit(u);
        let selected = selected(thing);
        if !(ringed.contains(&u) || selected) || !unit.alive() {
            continue;
        }
        let focused = focuses(&sim.0, &focus, Flashed::Unit(u));
        let focused = ringed.contains(&u) && flashes.marked(Flashed::Unit(u), focused, now);
        let position = unit.drawn_at(t);
        let [x, y] = position;
        let owner = sim.0.organizations[unit.organization].owner;
        for vfx in marks.on(&unit.template, selected, focused) {
            wanted.push(Wanted {
                thing,
                vfx,
                position,
                facing: unit.facing,
                reach: reach(ground_size),
                stands: world(x, y, ground.stand_at(view.footing, position)),
                tint: tint(&sim.0, local.0, owner),
            });
        }
    }
    let picked = selection.building().filter(|b| !boxed.contains(b));
    for b in boxed.iter().copied().chain(picked) {
        let thing = Marked::Building(b);
        let focused = focuses(&sim.0, &focus, Flashed::Building(b));
        let focused = boxed.contains(&b) && flashes.marked(Flashed::Building(b), focused, now);
        let building = &sim.0.buildings[b];
        let view = viewed.building(b).and_then(|e| buildings.get(e).ok());
        let Some((view, object, ground_size)) = view else {
            continue;
        };
        let [fx, fy, _] = object.0.head.facing;
        let [x, y] = building.position;
        let owner = fog.owner(&sim.0, b).unwrap_or(building.owner);
        for vfx in marks.on(&building.template, selected(thing), focused) {
            wanted.push(Wanted {
                thing,
                vfx,
                position: building.position,
                facing: [fx, fy],
                reach: reach(ground_size),
                stands: world(x, y, view.placed.y),
                tint: tint(&sim.0, local.0, owner),
            });
        }
    }
    models.wanted.clear();
    let mut flat = Vec::new();
    let mut squares = Vec::new();
    for w in wanted {
        let (tints, texture) = match marks.looks.get(w.vfx) {
            Some(MarkLook::Ground(tints, texture)) => (tints, *texture),
            Some(MarkLook::Model { .. }) => {
                let key = (w.thing, w.vfx.clone());
                models.wanted.push((key, w.stands, w.tint));
                continue;
            }
            None => continue,
        };
        let size = Vec2::from(marks.ovals.size(w.reach, texture));
        let material = tints[w.tint].clone();
        match w.thing {
            // Too wide to lie on the ground as one plane.
            Marked::Building(b) => {
                let mark = DrapedMark(b, size, w.vfx.clone());
                squares.push((mark, w.facing, material));
            }
            // On the land's height even under a ship, where the water
            // covers it.
            Marked::Unit(_) | Marked::Flare(_) => {
                let footing = Footing::Ground;
                let at = overlay::mark_transform(ground, footing, w.position, w.facing, size);
                flat.push((at, material));
            }
        }
    }
    // Each square keeps its mesh while its building, size and effect stay.
    let mut kept = vec![false; squares.len()];
    for (entity, mark, mut material) in &mut draped {
        let same = (0..squares.len()).find(|&i| !kept[i] && squares[i].0 == *mark);
        match same {
            Some(i) => {
                let m = &squares[i].2;
                if material.0 != *m {
                    material.0 = m.clone();
                }
                kept[i] = true;
            }
            None => commands.entity(entity).despawn(),
        }
    }
    let missing = squares.into_iter().zip(kept).filter(|(_, kept)| !kept);
    for ((mark, facing, material), _) in missing {
        let position = sim.0.buildings[mark.0].position;
        let mesh = overlay::draped_square(ground, position, facing, mark.1);
        commands.spawn((
            Mark,
            mark,
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(material),
            DespawnOnExit(Screen::Match),
        ));
    }
    let mut flat = flat.into_iter();
    for (mut transform, mut material, mut visibility) in &mut shown {
        match flat.next() {
            Some((t, m)) => {
                *transform = t;
                if material.0 != m {
                    material.0 = m;
                }
                visibility.set_if_neq(Visibility::Inherited);
            }
            None => {
                visibility.set_if_neq(Visibility::Hidden);
            }
        }
    }
    for (transform, material) in flat {
        commands.spawn((
            Mark,
            Mesh3d(marks.square.clone()),
            MeshMaterial3d(material),
            transform,
            DespawnOnExit(Screen::Match),
        ));
    }
}

/// Draws the marks that are models, as [`show_focus`] wants them.
pub(crate) fn show_model_marks(
    mut commands: Commands,
    marks: Res<Marks>,
    mut models: ResMut<ModelMarks>,
    mut drawn: ResMut<Drawn>,
    mut assets: MapAssets,
    mut placed: Query<(&mut Transform, &mut Tint)>,
) {
    if models.wanted.is_empty() && models.drawn.is_empty() {
        return;
    }
    let ModelMarks {
        wanted,
        drawn: standing,
    } = &mut *models;
    standing.retain(|key, e| {
        let keep = wanted.iter().any(|(k, ..)| k == key);
        if !keep && let Some(e) = *e {
            commands.entity(e).despawn();
        }
        keep
    });
    for (key, at, tint) in wanted.drain(..) {
        let tint = Tint(TINTS[tint].to_srgba().to_f32_array_no_alpha());
        if let Some(e) = standing.get(&key) {
            if let Some((mut transform, mut tinted)) = e.and_then(|e| placed.get_mut(e).ok()) {
                transform.translation = at;
                tinted.set_if_neq(tint);
            }
            continue;
        }
        let Some(MarkLook::Model { path, texture_dirs }) = marks.looks.get(&key.1) else {
            continue;
        };
        let at = Transform::from_translation(at);
        let spawned =
            (drawn.0).spawn_effect(&mut commands, &mut assets.models(), path, texture_dirs, at);
        if let Some(e) = spawned {
            commands
                .entity(e)
                .insert((tint, DespawnOnExit(Screen::Match)));
        }
        standing.insert(key, spawned);
    }
}

/// How far below its thing's position a bar's middle hangs: the larger
/// of its look's half-sizes over the ground, as its rings are sized from.
fn bar_drop(ground_size: Option<&GroundSize>) -> f32 {
    ground_size.map_or(0.0, |g| g.0.max_element() / 2.0)
}

/// Whether the unit at `u` is one of a selected organization's that the
/// player sees: someone else's stays selected while any of it is in sight.
fn shows_bar(sim: &World, fog: &crate::fog::Fog, selection: &Selection, u: usize) -> bool {
    let unit = &sim.units[u];
    selection.organizations().contains(&unit.organization) && unit.alive() && fog.shows_unit(u)
}

/// Draws a health bar for each unit in sight of the selected organizations,
/// and for the selected building and the rest of its city
/// ([when](../../../docs/spec/object-display.toml#health-bar-when)): at the
/// point [`bar_drop`] puts it, the width a bar has there but square to the
/// screen and over everything
/// ([where](../../../docs/spec/object-display.toml#health-bar-placement)).
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_health(
    mut commands: Commands,
    selection: Res<Selection>,
    (sim, fog): (Res<Sim>, Res<crate::fog::Fog>),
    loaded: Res<Loaded>,
    (marks, drawn_bars): (Res<Marks>, Res<Bars>),
    fixed: Res<Time<Fixed>>,
    ui: Res<UiScale>,
    cameras: Query<(&Camera, &Transform), With<RtsCamera>>,
    units: Query<(&UnitView, Option<&GroundSize>)>,
    buildings: Query<(&BuildingView, Option<&GroundSize>)>,
    mut bars: Query<(&mut Node, &mut ImageNode, &mut Visibility), With<HealthBar>>,
) {
    let mut wanted = Vec::new();
    // A scripted scene shows no bars.
    let camera = cameras.single().ok().filter(|_| !sim.0.triggers.cutscene);
    if let Some((camera, transform)) = camera {
        // This frame's camera, which moves after transforms propagate.
        let global = GlobalTransform::from(*transform);
        let ground = &loaded.map.ground;
        let t = fixed.overstep_fraction();
        // Where each bar's middle goes, the effect it is, the share it shows
        // and how many bars it's below that point.
        let mut shown = Vec::new();
        let picked = selection.building();
        let picked = picked.map_or_else(Vec::new, |b| sim.0.city_buildings(b));
        for (view, ground_size) in &units {
            let unit = &sim.0.units[view.unit];
            if !shows_bar(&sim.0, &fog, &selection, view.unit) || unit.fighter.is_none() {
                continue;
            }
            let [x, y] = unit.drawn_at(t);
            let stands = ground.stand_at(view.footing, [x, y]);
            let at = world(x, y, stands - bar_drop(ground_size));
            let bar = marks.health_bar(&unit.template);
            shown.push((at, bar, unit.health / sim.0.max_health(view.unit), 0.0));
        }
        for (view, ground_size) in &buildings {
            let b = view.building;
            let building = &sim.0.buildings[b];
            // A disabled one shows its empty bar.
            if !picked.contains(&b) || building.gone() {
                continue;
            }
            // One of a city's can be out of sight while the rest aren't, and
            // then shows no more than the player knows.
            let look = fog.building(b);
            let (health, most) = match (look, fog.remembered_health(b)) {
                (crate::fog::Look::Shown, _) => (building.health, building.max_health()),
                (crate::fog::Look::Remembered, Some(known)) => known,
                _ => continue,
            };
            let [x, y] = building.position;
            let at = world(x, y, view.placed.y - bar_drop(ground_size));
            let bar = marks.health_bar(&building.template);
            shown.push((at, bar, health / most, 0.0));
            // A relay's supply stockpile, from the same point but drawn
            // just under its health.
            if let Some(supply) = sim
                .0
                .supply_of(b)
                .filter(|s| s.relay && s.stockpile_max > 0.0)
                .filter(|_| look == crate::fog::Look::Shown)
            {
                let share = building.supply.stockpile / supply.stockpile_max;
                shown.push((at, marks.stockpile.as_ref(), share, 1.0));
            }
        }
        let half = transform.right().as_vec3() / 2.0;
        for (at, bar, share, below) in shown {
            let Some(bar) = bar.and_then(|id| drawn_bars.get(id)) else {
                continue;
            };
            let Some(image) = bar.frame(share) else {
                continue;
            };
            let size = bar.size;
            let (Ok(a), Ok(b)) = (
                camera.world_to_viewport(&global, at - half * size.x),
                camera.world_to_viewport(&global, at + half * size.x),
            ) else {
                continue;
            };
            let width = a.distance(b);
            let height = width * size.y / size.x;
            let centre = (a + b) / 2.0 + Vec2::new(0.0, height * 1.5 * below);
            let rect = Rect::from_center_size(centre, Vec2::new(width, height));
            if !overlaps_view(camera, rect) {
                continue;
            }
            wanted.push((within_view(camera, rect), image.clone()));
        }
    }
    let place = |node: &mut Node, r: Rect| place_on_map(node, r.min, r.size(), &ui);
    let mut wanted = wanted.into_iter();
    for (mut node, mut image, mut visibility) in &mut bars {
        match wanted.next() {
            Some((rect, frame)) => {
                place(&mut node, rect);
                if image.image != frame {
                    image.image = frame;
                }
                visibility.set_if_neq(Visibility::Inherited);
            }
            None => {
                visibility.set_if_neq(Visibility::Hidden);
            }
        }
    }
    for (rect, frame) in wanted {
        let mut node = Node {
            position_type: PositionType::Absolute,
            ..default()
        };
        place(&mut node, rect);
        commands.spawn((
            HealthBar,
            node,
            OnMap,
            GlobalZIndex(ui::layer::HEALTH_BARS),
            ImageNode::new(frame).with_mode(NodeImageMode::Stretch),
            Pickable::IGNORE,
            DespawnOnExit(Screen::Match),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flashes() -> Flashes {
        Flashes::new(tgdata::TargetFlash {
            toggle: 0.25,
            toggles: 8,
        })
    }

    #[test]
    fn what_a_dragged_box_would_take_is_in_focus_with_whats_pointed_at() {
        use bevy::ecs::system::RunSystemOnce;
        let sim = crate::orders::testing::with_hq(1);
        let mut world = bevy::prelude::World::new();
        world.insert_resource(crate::Focus::Building(0));
        world.insert_resource(crate::pointing::Boxed(vec![Thing::Organization(0)]));
        let on = |world: &mut bevy::prelude::World| {
            let sim = sim.clone();
            let look = move |focus: InFocus| {
                [
                    Flashed::Building(0),
                    Flashed::Organization(0),
                    Flashed::Unit(sim.organizations[0].units[0]),
                    Flashed::Organization(1),
                ]
                .map(|thing| focuses(&sim, &focus, thing))
            };
            world.run_system_once(look).unwrap()
        };
        assert_eq!(on(&mut world), [true, true, true, false]);
        world.run_system_once(crate::pointing::unbox).unwrap();
        assert_eq!(on(&mut world), [true, false, false, false]);
    }

    #[test]
    fn units_out_of_sight_show_no_bar_though_theyre_selected() {
        // Each of players 1 and 2 has a lone soldier; player 3 sees neither.
        let mut world = crate::orders::testing::fresh();
        world.set_fog(tgdata::FogSetting::Explored);
        let shown = |player| {
            let mut app = App::new();
            app.insert_resource(Sim(world.clone()))
                .insert_resource(Local(Some(player)))
                .init_resource::<crate::fog::Fog>()
                .add_systems(Update, crate::fog::look);
            app.update();
            let fog = app.world().resource::<crate::fog::Fog>();
            let bar = |selection, u| shows_bar(&world, fog, &selection, u);
            let first = || Selection::Organizations(vec![0]);
            [bar(first(), 0), bar(first(), 1), bar(Selection::Nothing, 0)]
        };
        assert_eq!(shown(1), [true, false, false]);
        assert_eq!(shown(3), [false; 3]);
    }

    #[test]
    fn only_a_thing_without_a_health_bar_is_marked_as_selected() {
        let flare = ThingMarks {
            selected: Some(Id::from("chosen")),
            focused: Some(Id::from("pointed")),
            health_bar: None,
        };
        let tank = ThingMarks {
            health_bar: Some(Id::from("bar")),
            ..flare.clone()
        };
        let on = |marks: &ThingMarks, selected, focused| -> Vec<String> {
            let ids = marking(marks, selected, focused);
            ids.map(|id| id.to_string()).collect()
        };
        assert_eq!(on(&flare, true, false), ["chosen"]);
        assert_eq!(on(&flare, true, true), ["chosen", "pointed"]);
        assert!(on(&tank, true, false).is_empty());
        assert_eq!(on(&tank, true, true), ["pointed"]);
        assert!(on(&flare, false, false).is_empty());
    }

    #[test]
    fn a_bar_hangs_by_the_larger_half_size() {
        // The USA battleship's marks: 2 × 1.32 across, 2 × 7.79 along.
        let ship = GroundSize(Vec2::new(2.64, 15.58));
        assert!((bar_drop(Some(&ship)) - 7.79).abs() < 1e-5);
        let wide = GroundSize(Vec2::new(6.0, 4.0));
        assert_eq!(bar_drop(Some(&wide)), 3.0);
        assert_eq!(bar_drop(None), 0.0);
    }

    #[test]
    fn a_flash_blinks_four_times_over_two_seconds_then_ends() {
        let mut f = flashes();
        let unit = Flashed::Unit(3);
        f.start(unit, 10.0);
        let beat: Vec<bool> = (0..8)
            .map(|i| f.marked(unit, false, 10.1 + 0.25 * i as f32))
            .collect();
        assert_eq!(beat, [true, false, true, false, true, false, true, false]);
        f.end(11.9, |_| false);
        assert!(f.marked(unit, false, 11.6));
        f.end(12.0, |_| false);
        assert!(!f.marked(unit, false, 12.1));
        // A focused thing that isn't flashing keeps its mark.
        assert!(f.marked(unit, true, 12.1));
    }

    #[test]
    fn a_new_flash_starts_again_and_a_focused_one_blinks_on_until_it_goes() {
        let mut f = flashes();
        let building = Flashed::Building(1);
        f.start(building, 0.0);
        f.start(building, 1.9);
        f.end(3.0, |_| false);
        assert!(f.marked(building, false, 3.0), "on its new beat");
        assert!(
            !f.marked(building, true, 3.2),
            "off on the beat though focused"
        );
        f.end(9.0, |t| t == building);
        // 7.1 s in, the 29th half-period: on.
        assert!(f.marked(building, true, 9.0));
        f.end(9.5, |_| false);
        assert!(!f.marked(building, false, 9.5));
    }

    #[test]
    fn an_aimed_at_regiment_flashes_its_banner_and_its_living_units() {
        let mut sim = crate::orders::testing::fresh();
        let unit = sim.organizations[0].units[0];
        let aimed = tgsim::Shelled::Thing(tgsim::Piece::Organization(0));
        let both = [Flashed::Organization(0), Flashed::Unit(unit)];
        assert_eq!(aimed_things(&sim, aimed), both);
        sim.units[unit].died = Some(1.0);
        assert_eq!(aimed_things(&sim, aimed), [Flashed::Organization(0)]);
        let building = tgsim::Shelled::Thing(tgsim::Piece::Building(5));
        assert_eq!(aimed_things(&sim, building), [Flashed::Building(5)]);
        let ground = tgsim::Shelled::Place([0.0, 0.0]);
        assert!(aimed_things(&sim, ground).is_empty());
    }
}
