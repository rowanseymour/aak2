//! The banner over each organization: a plate in its owner's colour showing
//! what the organization is and the badge of the HQ it's attached to, with
//! crossed rifles behind it while it's engaged, brackets around it while
//! the cursor is on it, a border while it's out of supply or its side
//! can't pay its upkeep, a mark while it's entrenched and its rank.

use std::collections::{HashMap, HashSet};

use bevy::ecs::query::QueryFilter;
use bevy::image::CompressedImageFormatSupport;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use tgdata::{GameData, Id};
use tgmap::Division;
use tgrender::camera::RtsCamera;
use tgrender::overlay::{BannerImages, mark_material};
use tgrender::space::world;
use tgrender::stored::stored;
use tgsim::Moved;

use crate::marks::tint;
use crate::pointing::InFocus;
use crate::selection::Thing;
use crate::ui::visible;
use crate::{Drawn, Focus, Leaders, Loaded, Local, Screen, Sim, TINTS};

/// How high over the ground under its organization a banner floats, in world
/// units.
const HEIGHT: f32 = 4.0;

/// A banner's size, square, as a share of the view's height; the same
/// however far away its organization is.
const SIZE: f32 = 0.075;

/// How far towards the camera each of a banner's layers stands from the one
/// under it, as a share of the banner's size: enough for depth to keep them
/// in order, too little to put one banner's over another's
/// ([object-display](../../../docs/spec/object-display.toml#map-banner-overlap)).
const LAYER_GAP: f32 = 0.005;

/// The banner of the organization at this index into the sim's organizations.
#[derive(Component)]
pub struct Banner {
    organization: usize,
    plate: Entity,
    engaged: Entity,
    focus: Entity,
    out_of_supply: Entity,
    shortage: Entity,
    entrenched: Entity,
    rank: Entity,
    frame: Entity,
    badge: Entity,
    wears: Option<Worn>,
    /// The experience level its rank shows, once shown: none for one that
    /// earns no experience.
    ranked: Option<Option<usize>>,
    /// The side whose faction's banner it shows, drawn again on a change.
    owner: u32,
}

/// Where a shown banner is on the view: its rect in the window's logical
/// pixels and how near the camera it stands, larger nearer.
#[derive(Component, Default, Clone, Copy, PartialEq)]
pub struct OnScreen {
    rect: Rect,
    near: f32,
}

/// The HQ whose badge a banner shows, by its id, and the side that HQ
/// picked it for: a banner is drawn again when either changes.
pub type Worn = (u32, Option<u32>);

/// The side the HQ with this id drew its badge for.
pub fn badge_side(sim: &tgsim::World, hq: u32) -> Option<u32> {
    sim.badge(hq)?.side
}

/// The badge an organization of `template` wears when it's attached to, or
/// is, the HQ with this id. Any of a nation's templates finds its badges.
pub fn badge(
    sim: &tgsim::World,
    banners: &mut BannerImages,
    game: &GameData,
    images: &mut Assets<Image>,
    template: &str,
    hq: u32,
) -> Option<Handle<Image>> {
    let held = sim.badge(hq)?;
    let badge = held.badge?;
    match &held.nation {
        Some(nation) => banners.nation_badge(game, images, nation, badge),
        None => {
            let template = Id::from(template);
            banners.badge(game, images, &Division { template, badge })
        }
    }
}

/// The HQ whose badge the organization at `r` wears: the one it's attached to,
/// or the one it is.
pub fn wears(sim: &tgsim::World, hqs: &[tgsim::Hq], r: usize) -> Option<u32> {
    let organization = &sim.organizations[r];
    let is_hq = hqs.iter().any(|h| h.id == organization.id);
    organization.hq.or(is_hq.then_some(organization.id))
}

/// How long the upkeep shortage's border shows for, and then doesn't, in
/// seconds.
const FLASH: f32 = 0.5;

/// The templates of organizations that fly no banner and that players can't
/// focus or select, such as animal herds.
#[derive(Resource, Default)]
pub struct Scenery(HashSet<Id>);

impl Scenery {
    /// Whether the organization at this index into the sim's organizations is
    /// scenery.
    pub fn has(&self, sim: &tgsim::World, organization: usize) -> bool {
        self.0.contains(&sim.organizations[organization].template)
    }

    /// Whether the organization at `r` can't be picked on the map: scenery,
    /// unless it's a boat on its trip or a delivery's plane, which fly no
    /// banner but are picked like anything else
    /// ([deliveries#selecting-a-boat], [deliveries#plane-picked-in-the-air]).
    ///
    /// [deliveries#selecting-a-boat]: ../../../docs/spec/deliveries.toml
    /// [deliveries#plane-picked-in-the-air]: ../../../docs/spec/deliveries.toml
    pub fn unpickable(&self, sim: &tgsim::World, r: usize) -> bool {
        let carrier = || sim.ferrying(r) || crate::deliveries::delivery_plane(sim, r);
        self.has(sim, r) && !(sim.lone(r) && carrier())
    }
}

/// What banners over the map are drawn with: their images in the world's
/// colours, each on a square facing the camera.
#[derive(Resource)]
pub struct MapBanners {
    images: BannerImages,
    square: Handle<Mesh>,
}

/// Loads what banners are drawn with, over the map and in the interface.
pub fn setup_banners(
    mut commands: Commands,
    loaded: Res<Loaded>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    formats: Res<CompressedImageFormatSupport>,
) {
    let game = &loaded.game;
    commands.insert_resource(BannerImages::load(game, &mut images, formats.0, true));
    commands.insert_resource(MapBanners {
        images: BannerImages::load(game, &mut images, formats.0, false),
        square: meshes.add(Rectangle::new(1.0, 1.0)),
    });
    commands.insert_resource(Scenery(game.scenery()));
}

/// Spawns a banner's layers, each drawn over those before it.
struct Layers<'a, 'w, 's> {
    commands: &'a mut Commands<'w, 's>,
    materials: &'a mut Assets<StandardMaterial>,
    square: Handle<Mesh>,
    spawned: Vec<Entity>,
}

impl Layers<'_, '_, '_> {
    /// A layer showing `image` in `colour`, filling the banner; clear where
    /// there's none, as for a banner with no frame.
    fn add(&mut self, image: &Option<Handle<Image>>, colour: Color, shown: bool) -> Entity {
        let colour = if image.is_some() { colour } else { Color::NONE };
        // Solid where it shows, like any model, so what's nearer covers it
        // ([object-display](../../../docs/spec/object-display.toml#map-banner-in-scene)).
        let material = StandardMaterial {
            alpha_mode: AlphaMode::Mask(0.5),
            depth_bias: 0.0,
            ..mark_material(image.clone(), colour)
        };
        let gap = self.spawned.len() as f32 * LAYER_GAP;
        let layer = self.commands.spawn((
            Mesh3d(self.square.clone()),
            MeshMaterial3d(self.materials.add(material)),
            Transform::from_xyz(0.0, 0.0, gap),
            visible(shown),
            NotShadowCaster,
            Pickable::IGNORE,
        ));
        let layer = layer.id();
        self.spawned.push(layer);
        layer
    }
}

/// A banner, hidden until it's placed, to hold its layers.
fn root() -> impl Bundle {
    (
        Transform::default(),
        Visibility::Hidden,
        OnScreen::default(),
        DespawnOnExit(Screen::Match),
    )
}

/// Shows `image` in `colour` on the layer drawn with `material`, clear where
/// there's none.
fn paint(
    materials: &mut Assets<StandardMaterial>,
    material: &MeshMaterial3d<StandardMaterial>,
    image: Option<Handle<Image>>,
    colour: Color,
) {
    let colour = stored(if image.is_some() { colour } else { Color::NONE });
    let Some(drawn) = materials.get(&material.0) else {
        return;
    };
    if drawn.base_color == colour && drawn.base_color_texture == image {
        return;
    }
    if let Some(mut drawn) = materials.get_mut(&material.0) {
        drawn.base_color = colour;
        drawn.base_color_texture = image;
    }
}

/// Puts the layer drawn with `material` in `colour`, unless it has no image
/// and so stays clear.
fn recolour(
    materials: &mut Assets<StandardMaterial>,
    material: &MeshMaterial3d<StandardMaterial>,
    colour: Color,
) {
    let colour = stored(colour);
    let Some(drawn) = materials.get(&material.0) else {
        return;
    };
    if drawn.base_color_texture.is_none() || drawn.base_color == colour {
        return;
    }
    if let Some(mut drawn) = materials.get_mut(&material.0) {
        drawn.base_color = colour;
    }
}

/// The colour of the side with this id's banners.
fn owner_colour(sim: &tgsim::World, owner: u32) -> Color {
    Color::srgb_from_array(sim.sides.rgb(owner))
}

/// How a banner over `at` stands as `camera`, at `view`, sees it: square to
/// the view and `side` logical pixels across wherever it is
/// ([object-display](../../../docs/spec/object-display.toml#map-banner-size)),
/// and where that is on the view; none when none of it is on screen.
fn place(camera: &Camera, view: &Transform, side: f32, at: Vec3) -> Option<(Transform, OnScreen)> {
    let p = camera
        .world_to_viewport(&GlobalTransform::from(*view), at)
        .ok()?;
    let rect = Rect::from_center_size(p, Vec2::splat(side));
    if !crate::ui_scale::overlaps_view(camera, rect) {
        return None;
    }
    // How many times its half-height the view is away, unset until the
    // camera has first been drawn.
    let focal = camera.clip_from_view().y_axis.y;
    if !(focal.is_finite() && focal > 0.0) {
        return None;
    }
    let depth = depth(view, at);
    // The view's height in world units at that depth.
    let height = 2.0 * depth / focal;
    let transform = Transform {
        translation: at,
        rotation: view.rotation,
        scale: Vec3::splat(SIZE * height),
    };
    Some((transform, OnScreen { rect, near: -depth }))
}

/// How far ahead of the camera at `view` `at` is.
fn depth(view: &Transform, at: Vec3) -> f32 {
    (at - view.translation).dot(*view.forward())
}

/// The layers every banner has, shown as they apply to `owner`: the plate
/// in its colour, the shortage border flashing while it can't pay its
/// upkeep and the brackets, tinted by how it stands toward the local
/// player, while it's in focus. `short` holds whether each owner met so far
/// can't pay.
#[allow(clippy::too_many_arguments)]
fn show_layers<F: QueryFilter>(
    layers: &mut Query<(&MeshMaterial3d<StandardMaterial>, &mut Visibility), F>,
    materials: &mut Assets<StandardMaterial>,
    [plate, shortage, focus]: [Entity; 3],
    sim: &tgsim::World,
    local: Option<u32>,
    owner: u32,
    focused: bool,
    short: &mut HashMap<u32, bool>,
    time: &Time<Real>,
) {
    if let Ok((material, _)) = layers.get(plate) {
        recolour(materials, material, owner_colour(sim, owner));
    }
    if let Ok((_, mut v)) = layers.get_mut(shortage) {
        let short = *(short.entry(owner)).or_insert_with(|| sim.short(owner).is_some());
        v.set_if_neq(visible(
            short && time.elapsed_secs() % (2.0 * FLASH) < FLASH,
        ));
    }
    if let Ok((material, mut v)) = layers.get_mut(focus) {
        v.set_if_neq(visible(focused));
        if focused {
            recolour(materials, material, TINTS[tint(sim, local, owner)]);
        }
    }
}

/// The banner over an unpacked HQ, by the building's index into the sim's
/// and the HQ's id.
#[derive(Component)]
pub struct HqBanner {
    building: usize,
    hq: u32,
    /// The side it was made for, whose badge and frame it shows.
    owner: u32,
    plate: Entity,
    focus: Entity,
    shortage: Entity,
}

/// How high over the ground under an HQ its banner floats, clear of its
/// roof.
const HQ_HEIGHT: f32 = 6.0;

/// Spawns a banner for each HQ building that has none yet, in its
/// division's badge.
#[allow(clippy::too_many_arguments)]
pub fn add_hq_banners(
    mut commands: Commands,
    loaded: Res<Loaded>,
    sim: Res<Sim>,
    leaders: Res<Leaders>,
    mut drawn: (ResMut<MapBanners>, ResMut<Assets<Image>>),
    mut materials: ResMut<Assets<StandardMaterial>>,
    flying: Query<&HqBanner>,
    mut bare: bevy::prelude::Local<HashSet<usize>>,
) {
    if sim.is_added() {
        bare.clear();
    }
    if !sim.is_changed() {
        return;
    }
    for b in 0..sim.0.buildings.len() {
        if bare.contains(&b) {
            continue;
        }
        let hq = sim.0.hq_of(b).filter(|_| !sim.0.buildings[b].gone());
        let (Some(hq), Some(template)) = (hq, sim.0.hq_template(b)) else {
            continue;
        };
        let owner = sim.0.buildings[b].owner;
        let flies = |f: &HqBanner| f.building == b && f.hq == hq && f.owner == owner;
        if flying.iter().any(flies) {
            continue;
        }
        let (banners, assets) = (&mut drawn.0.images, &mut *drawn.1);
        let icon = banners.icon(&loaded.game, assets, template);
        let looks = banners.layers(&loaded.game, assets, template, leaders.banner(owner));
        let badge = badge(&sim.0, banners, &loaded.game, assets, template, hq);
        // Its template names none, and never will.
        if icon.is_none() {
            bare.insert(b);
            continue;
        }
        let root = commands.spawn(root()).id();
        let mut layers = Layers {
            commands: &mut commands,
            materials: &mut materials,
            square: drawn.0.square.clone(),
            spawned: Vec::new(),
        };
        let plate = layers.add(&looks.plate, Color::WHITE, true);
        layers.add(&icon, Color::WHITE, true);
        layers.add(&looks.frame, Color::WHITE, true);
        layers.add(&badge, Color::WHITE, true);
        let shortage = layers.add(&looks.shortage, Color::WHITE, false);
        let focus = layers.add(&drawn.0.images.focus, Color::WHITE, false);
        let spawned = layers.spawned;
        commands
            .entity(root)
            .add_children(&spawned)
            .insert(HqBanner {
                building: b,
                hq,
                owner,
                plate,
                focus,
                shortage,
            });
    }
}

/// Places each standing HQ's banner over it, in its owner's colour, and
/// takes down those of HQs that are gone or have changed side, which fly
/// another.
#[allow(clippy::too_many_arguments)]
pub fn show_hq_banners(
    mut commands: Commands,
    sim: Res<Sim>,
    loaded: Res<Loaded>,
    local: Res<Local>,
    focus: InFocus,
    fixed: Res<Time<Fixed>>,
    time: Res<Time<Real>>,
    cameras: Query<(&Camera, &Transform), With<RtsCamera>>,
    mut banners: Query<
        (
            Entity,
            &HqBanner,
            &mut Transform,
            &mut OnScreen,
            &mut Visibility,
        ),
        Without<RtsCamera>,
    >,
    mut layers: Query<(&MeshMaterial3d<StandardMaterial>, &mut Visibility), Without<HqBanner>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    fog: Res<crate::fog::Fog>,
    mut short: bevy::prelude::Local<HashMap<u32, bool>>,
) {
    let Ok((camera, view)) = cameras.single() else {
        return;
    };
    let side = camera.logical_viewport_size().map_or(0.0, |s| s.y * SIZE);
    // Whether each owner met since the sim last changed can't pay its
    // upkeep.
    if sim.is_changed() {
        short.clear();
    }
    for (entity, banner, mut transform, mut on_screen, mut visibility) in &mut banners {
        let b = banner.building;
        let building = &sim.0.buildings[b];
        let stale = sim.0.hq_of(b) != Some(banner.hq) || building.owner != banner.owner;
        if building.gone() || stale {
            commands.entity(entity).despawn();
            continue;
        }
        let [x, y] = building.position;
        let over = world(x, y, loaded.map.ground.height_at([x, y]) + HQ_HEIGHT);
        // The letterbox hides them with the interface, as it does
        // regiments' banners.
        let seen = fog.building(b) == crate::fog::Look::Shown
            && !crate::curtains::hides_interface(&sim, &fixed);
        let Some((placed, mut shown)) = seen
            .then_some(over)
            .and_then(|over| place(camera, view, side, over))
        else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        visibility.set_if_neq(Visibility::Inherited);
        transform.set_if_neq(placed);
        // For the cursor, as near as an organization's banner there, flying
        // lower, would be.
        shown.near = -depth(view, over - Vec3::Y * (HQ_HEIGHT - HEIGHT));
        on_screen.set_if_neq(shown);
        let shown = [banner.plate, banner.shortage, banner.focus];
        let focused = focus.holds(Thing::Building(b));
        let owner = building.owner;
        show_layers(
            &mut layers,
            &mut materials,
            shown,
            &sim.0,
            local.0,
            owner,
            focused,
            &mut short,
            &time,
        );
    }
}

/// Spawns a banner, hidden until [`show_banners`] places it, for each
/// organization that has none yet: those the map starts with and any raised
/// since.
#[allow(clippy::too_many_arguments)]
pub fn add_banners(
    mut commands: Commands,
    loaded: Res<Loaded>,
    sim: Res<Sim>,
    scenery: Res<Scenery>,
    leaders: Res<Leaders>,
    mut drawn: ResMut<MapBanners>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut have: bevy::prelude::Local<usize>,
) {
    // Organizations are only ever added, at the end, until another match.
    if sim.is_added() {
        *have = 0;
    }
    let new = sim.0.organizations.iter().enumerate().skip(*have);
    *have = sim.0.organizations.len();
    for (r, organization) in new {
        if scenery.has(&sim.0, r) {
            continue;
        }
        let banners = &mut drawn.images;
        let icon = banners.icon(&loaded.game, &mut images, organization.template.as_str());
        let faction = leaders.banner(organization.owner);
        let template = organization.template.as_str();
        let looks = banners.layers(&loaded.game, &mut images, template, faction);
        // Only organization templates name a banner icon, so a unit outside
        // one, such as a supply truck, flies no banner.
        if icon.is_none() {
            continue;
        }
        let root = commands.spawn(root()).id();
        let mut layers = Layers {
            commands: &mut commands,
            materials: &mut materials,
            square: drawn.square.clone(),
            spawned: Vec::new(),
        };
        let white = Color::WHITE;
        let engaged = layers.add(&looks.engaged, white, false);
        let colour = owner_colour(&sim.0, organization.owner);
        let plate = layers.add(&looks.plate, colour, true);
        layers.add(&icon, white, true);
        let frame = layers.add(&looks.frame, white, true);
        let out_of_supply = layers.add(&looks.out_of_supply, white, false);
        let shortage = layers.add(&looks.shortage, white, false);
        let entrenched = layers.add(&looks.entrenched, white, false);
        let rank = layers.add(&None, white, false);
        // Over the frame's lower edge.
        let badge = layers.add(&None, white, false);
        let focus = layers.add(&drawn.images.focus, white, false);
        let spawned = layers.spawned;
        commands.entity(root).add_children(&spawned).insert(Banner {
            organization: r,
            plate,
            engaged,
            focus,
            out_of_supply,
            shortage,
            entrenched,
            rank,
            frame,
            badge,
            wears: None,
            ranked: None,
            owner: organization.owner,
        });
    }
}

/// Places each live organization's banner over where its units stand, nearer
/// ones over farther, and shows its rifles and brackets as they apply; takes
/// down those of organizations gone for good.
#[allow(clippy::too_many_arguments)]
pub fn show_banners(
    mut commands: Commands,
    sim: Res<Sim>,
    loaded: Res<Loaded>,
    drawn: Res<Drawn>,
    local: Res<Local>,
    focus: InFocus,
    flashes: Res<crate::marks::Flashes>,
    fixed: Res<Time<Fixed>>,
    time: Res<Time<Real>>,
    cameras: Query<(&Camera, &Transform), With<RtsCamera>>,
    mut banners: Query<
        (
            Entity,
            &Banner,
            &mut Transform,
            &mut OnScreen,
            &mut Visibility,
        ),
        Without<RtsCamera>,
    >,
    mut layers: Query<(&MeshMaterial3d<StandardMaterial>, &mut Visibility), Without<Banner>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    fog: Res<crate::fog::Fog>,
    mut short: bevy::prelude::Local<HashMap<u32, bool>>,
) {
    // This frame's camera, which moves after transforms propagate.
    let Ok((camera, view)) = cameras.single() else {
        return;
    };
    let side = camera.logical_viewport_size().map_or(0.0, |s| s.y * SIZE);
    let t = fixed.overstep_fraction();
    let ground = &loaded.map.ground;
    // The letterbox hides them with the interface.
    let letterboxed = crate::curtains::hides_interface(&sim, &fixed);
    // Whether each owner met since the sim last changed can't pay its
    // upkeep.
    if sim.is_changed() {
        short.clear();
    }
    for (entity, banner, mut transform, mut on_screen, mut visibility) in &mut banners {
        if sim.0.gone_for_good(banner.organization) {
            commands.entity(entity).despawn();
            continue;
        }
        if letterboxed {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        let organization = &sim.0.organizations[banner.organization];
        let live = || {
            organization
                .units
                .iter()
                .map(|&u| &sim.0.units[u])
                .filter(|u| u.alive())
        };
        let count = live().count();
        // Unpacked, or on its way in or out, its building flies the banner.
        let housed = organization
            .unpacked_into
            .is_some_and(|b| sim.0.hq_of(b).is_some());
        // One being dropped is where it'll form up, until all are down.
        let awaited = (organization.units.first())
            .filter(|_| organization.arriving)
            .map(|&u| &sim.0.units[u]);
        let at = awaited.or(live().next()).filter(|_| !housed).map(|first| {
            let [x, y] = match awaited {
                Some(_) => organization.position,
                None => {
                    let at = live().map(|u| Vec2::from(u.drawn_at(t)));
                    (at.sum::<Vec2>() / count as f32).to_array()
                }
            };
            let footing = drawn.0.footing(first.template.as_str());
            world(x, y, ground.stand_at(footing, [x, y]) + HEIGHT)
        });
        // With none down for the fog to show, as the ground there is.
        let dropping = awaited.is_some() && count == 0;
        let seen = fog.shows_organization(&sim.0, banner.organization)
            || dropping && fog.at(organization.position) == tgsim::Seen::Visible;
        let at = at.filter(|_| seen);
        let Some((placed, shown)) = at.and_then(|at| place(camera, view, side, at)) else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        visibility.set_if_neq(Visibility::Inherited);
        transform.set_if_neq(placed);
        on_screen.set_if_neq(shown);
        if let Ok((_, mut v)) = layers.get_mut(banner.engaged) {
            v.set_if_neq(visible(!organization.engaged.is_empty()));
        }
        if let Ok((_, mut v)) = layers.get_mut(banner.out_of_supply) {
            v.set_if_neq(visible(sim.0.lacks_supply(banner.organization)));
        }
        if let Ok((_, mut v)) = layers.get_mut(banner.entrenched) {
            v.set_if_neq(visible(sim.0.entrenched(banner.organization)));
        }
        // Its owner's colour, whoever that is now.
        let shown = [banner.plate, banner.shortage, banner.focus];
        let focused = focus.holds(Thing::Organization(banner.organization));
        let flashed = crate::marks::Flashed::Organization(banner.organization);
        let focused = flashes.marked(flashed, focused, time.elapsed_secs());
        let owner = organization.owner;
        show_layers(
            &mut layers,
            &mut materials,
            shown,
            &sim.0,
            local.0,
            owner,
            focused,
            &mut short,
            &time,
        );
    }
}

/// Shows on each banner the badge of the HQ its organization is attached
/// to, or is, and the banner of the faction of the side it's now on.
pub fn badge_banners(
    loaded: Res<Loaded>,
    sim: Res<Sim>,
    leaders: Res<Leaders>,
    mut images: (ResMut<MapBanners>, ResMut<Assets<Image>>),
    mut banners: Query<&mut Banner>,
    mut layers: Query<(&MeshMaterial3d<StandardMaterial>, &mut Visibility), Without<Banner>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // Attachments and HQs change only as the sim does, and a banner raised
    // since it last did needs its badge all the same. Reading that through
    // the one query, since a second on `Banner` would conflict with it.
    if !sim.is_changed() && !banners.iter_mut().any(|banner| banner.is_added()) {
        return;
    }
    let hqs = sim.0.hqs();
    for mut banner in &mut banners {
        let organization = &sim.0.organizations[banner.organization];
        if banner.owner != organization.owner {
            banner.owner = organization.owner;
            let (banners, assets) = (&mut images.0.images, &mut *images.1);
            let faction = leaders.banner(organization.owner);
            let looks = banners.layers(
                &loaded.game,
                assets,
                organization.template.as_str(),
                faction,
            );
            let drawn = [
                (
                    banner.plate,
                    looks.plate,
                    owner_colour(&sim.0, organization.owner),
                ),
                (banner.frame, looks.frame, Color::WHITE),
                (banner.engaged, looks.engaged, Color::WHITE),
                (banner.out_of_supply, looks.out_of_supply, Color::WHITE),
                (banner.shortage, looks.shortage, Color::WHITE),
                (banner.entrenched, looks.entrenched, Color::WHITE),
            ];
            for (layer, image, colour) in drawn {
                if let Ok((material, _)) = layers.get(layer) {
                    paint(&mut materials, material, image, colour);
                }
            }
            banner.ranked = None;
        }
        let ranked = Some(sim.0.level_reached(banner.organization));
        if banner.ranked != ranked {
            banner.ranked = ranked;
            let (banners, assets) = (&mut images.0.images, &mut *images.1);
            let flies = (
                organization.template.as_str(),
                leaders.banner(organization.owner),
            );
            let image = ranked
                .flatten()
                .and_then(|level| banners.rank(&loaded.game, assets, flies, level));
            if let Ok((material, mut visibility)) = layers.get_mut(banner.rank) {
                visibility.set_if_neq(visible(image.is_some()));
                paint(&mut materials, material, image, Color::WHITE);
            }
        }
        let wears = wears(&sim.0, &hqs, banner.organization).map(|hq| (hq, badge_side(&sim.0, hq)));
        if banner.wears == wears {
            continue;
        }
        banner.wears = wears;
        let organization = &sim.0.organizations[banner.organization];
        let template = &organization.template;
        let (banners, assets) = (&mut images.0.images, &mut *images.1);
        let Ok((material, mut visibility)) = layers.get_mut(banner.badge) else {
            continue;
        };
        let badge = wears.and_then(|(hq, _)| {
            badge(&sim.0, banners, &loaded.game, assets, template.as_str(), hq)
        });
        visibility.set_if_neq(visible(badge.is_some()));
        paint(&mut materials, material, badge, Color::WHITE);
    }
}

/// What [`under_cursor`] reads of a banner.
pub type Pointed<B> = (&'static B, &'static OnScreen, &'static Visibility);

/// The organization or HQ building whose banner `cursor`, in the window's
/// logical pixels, is on: the nearest where they overlap, and an
/// organization's over an HQ's as near.
pub fn under_cursor(
    cursor: Option<Vec2>,
    organizations: &Query<Pointed<Banner>>,
    hqs: &Query<Pointed<HqBanner>>,
) -> Option<Focus> {
    let cursor = cursor?;
    let on = |shown: &OnScreen, visibility: &Visibility| {
        shown.rect.contains(cursor) && *visibility != Visibility::Hidden
    };
    let hqs = (hqs.iter())
        .filter(|(_, shown, v)| on(shown, v))
        .map(|(banner, shown, _)| (Focus::Building(banner.building), shown.near));
    let organizations = (organizations.iter())
        .filter(|(_, shown, v)| on(shown, v))
        .map(|(banner, shown, _)| (Focus::Organization(banner.organization), shown.near));
    // Organizations come last, to win where they're as near.
    nearest(hqs.chain(organizations))
}

/// The nearest drawn of what banners fly for, each given with how near, and
/// the last of those as near.
fn nearest(banners: impl Iterator<Item = (Focus, f32)>) -> Option<Focus> {
    banners
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(focus, _)| focus)
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    #[test]
    fn badge_banners_queries_are_disjoint() {
        // Conflicting queries panic as the system is set up, before its
        // missing resources make it fail.
        let _ = World::new().run_system_once(badge_banners);
    }

    #[test]
    fn nearest_banner_wins() {
        let (organization, building) = (Focus::Organization(3), Focus::Building(1));
        assert_eq!(nearest([].into_iter()), None);
        assert_eq!(nearest([(building, 9.0)].into_iter()), Some(building));
        // Whichever kind is nearer, whatever order they come in.
        let banners = [(building, 5.0), (organization, 2.0)];
        assert_eq!(nearest(banners.into_iter()), Some(building));
        assert_eq!(nearest(banners.into_iter().rev()), Some(building));
        let banners = [(building, 2.0), (organization, 5.0)];
        assert_eq!(nearest(banners.into_iter()), Some(organization));
        // As near as each other, the later wins.
        let banners = [(building, 4.0), (organization, 4.0)];
        assert_eq!(nearest(banners.into_iter()), Some(organization));
    }

    #[test]
    fn cursor_picks_among_the_banners_it_is_on() {
        let mut world = World::new();
        let none = Entity::PLACEHOLDER;
        let cursor = Vec2::new(50.0, 50.0);
        let pointed = |over: bool, near: f32, visibility: Visibility| {
            let at = if over { cursor } else { -cursor };
            let rect = Rect::from_center_size(at, Vec2::splat(10.0));
            (OnScreen { rect, near }, visibility)
        };
        let organization = |organization: usize| Banner {
            organization,
            plate: none,
            engaged: none,
            focus: none,
            out_of_supply: none,
            shortage: none,
            entrenched: none,
            rank: none,
            frame: none,
            badge: none,
            wears: None,
            ranked: None,
            owner: 0,
        };
        let hq = |building: usize| HqBanner {
            building,
            hq: 0,
            owner: 0,
            plate: none,
            focus: none,
            shortage: none,
        };
        let picked = |world: &mut World| {
            let pick = move |organizations: Query<Pointed<Banner>>,
                             hqs: Query<Pointed<HqBanner>>| {
                under_cursor(Some(cursor), &organizations, &hqs)
            };
            world.run_system_once(pick).unwrap()
        };
        // Those the cursor is off, or that are hidden, don't count.
        world.spawn((organization(3), pointed(false, 9.0, Visibility::Inherited)));
        world.spawn((hq(4), pointed(true, 9.0, Visibility::Hidden)));
        assert_eq!(picked(&mut world), None);
        world.spawn((hq(1), pointed(true, 2.0, Visibility::Inherited)));
        assert_eq!(picked(&mut world), Some(Focus::Building(1)));
        // An organization's wins over an HQ's as near; a nearer HQ's over it.
        world.spawn((organization(7), pointed(true, 2.0, Visibility::Inherited)));
        assert_eq!(picked(&mut world), Some(Focus::Organization(7)));
        world.spawn((hq(2), pointed(true, 5.0, Visibility::Inherited)));
        assert_eq!(picked(&mut world), Some(Focus::Building(2)));
    }
}
