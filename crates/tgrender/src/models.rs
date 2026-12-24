//! Placed objects drawn with the game's models, where their templates name
//! models this crate can read.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::ecs::system::SystemParam;
use bevy::image::CompressedImageFormats;
use bevy::light::NotShadowCaster;
use bevy::math::Affine2;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use nif::{
    Controller, ControllerKind, Keyframes, Keys, Nif, Object, TextureChange, TexturePlacement,
};
use tgck::map::Thing;
use tgdata::{AnimationKind, Footing, GameData, Id, Portrait, Shape, View};
use tgmap::{Ground, Player, owner};

use crate::MapObject;
use crate::cache::cached;
use crate::glow::GlowMaterial;
use crate::lit::LitMaterial;
use crate::loader::{Loader, Textures};
use crate::measures::Measures;
use crate::particles::{self, Frames, System};
use crate::rig::{Clips, Nodes, Rig};
use crate::screen::ScreenTest;
use crate::space::{bevy_transform, facing_turn, heading, in_world, world};
use crate::team::{Team, TeamMaterial};

/// Where and how turned to draw an object at `position` facing `facing`: at
/// the height its `footing` stands at and turned only about the vertical, or
/// tilted to rest on the ground under `conform`'s outline.
pub fn pose(
    ground: &Ground,
    position: [f32; 2],
    facing: [f32; 2],
    conform: Option<Shape>,
    footing: Footing,
) -> (Vec3, Quat) {
    let [x, y] = position;
    let Some(footprint) = conform else {
        let translation = world(x, y, ground.stand_at(footing, [x, y]));
        return (translation, facing_turn(facing));
    };
    let tilt = ground.tilt(position, heading(facing).to_array(), footprint);
    let forward = in_world(tilt.forward);
    // The model's -y points ahead and its z up, kept square to it.
    let right = (-forward).cross(in_world(tilt.up)).normalize();
    let up = right.cross(-forward);
    let rotation = Quat::from_mat3(&Mat3::from_cols(right, up, forward));
    (world(x, y, tilt.height), rotation)
}

/// The archive path of the one of its view's models a thing is drawn with:
/// things with no variation set pick one by id, so neighbours differ.
fn variation<'v>(thing: &Thing, view: &'v View) -> Option<&'v str> {
    let pick = usize::try_from(thing.placement.variation).unwrap_or(thing.head.id as usize);
    let models = &view.models;
    (!models.is_empty()).then(|| models[pick % models.len()].as_str())
}

/// The root a model's meshes are spawned under.
pub(crate) fn root(name: impl Into<String>, transform: Transform) -> impl Bundle {
    (Name::new(name.into()), transform, Visibility::default())
}

/// Where a placed object's model goes and how it's turned and sized.
fn placed(thing: &Thing, view: &View) -> Transform {
    // Models face their -y axis, which turns to the object's facing:
    // roads run along it and waves roll back against it to shore.
    let [fx, fy, _] = thing.head.facing;
    // Maps store each object's height as the game places it: on the
    // ground, the seabed or the waterline.
    Transform::from_translation(in_world(thing.head.position))
        .with_rotation(facing_turn([fx, fy]))
        .with_scale(Vec3::splat(view.scale * thing.placement.scale))
}

/// Draws one of a model's meshes in `material` instead of what it was
/// drawn in, as a placement preview's are.
pub fn repaint(mesh: &mut EntityCommands, material: Handle<StandardMaterial>) {
    PartMaterial::remove(mesh);
    mesh.insert(MeshMaterial3d(material));
}

/// One mesh of a model, in Bevy axes, ready to instance.
#[derive(Clone)]
pub(crate) struct Part {
    pub mesh: Handle<Mesh>,
    pub material: PartMaterial,
    pub animation: Option<Arc<Animation>>,
    /// Bevy's shadows ignore alpha blending, so a faded or see-through mesh
    /// would cast a solid one.
    pub blended: bool,
    /// Its owner's colour shows where its texture is see-through.
    pub team: bool,
}

impl Part {
    /// Whether its animation changes its material, so each copy of it
    /// needs one of its own.
    pub(crate) fn paints(&self) -> bool {
        self.animation.as_ref().is_some_and(|a| a.paints())
    }

    /// Makes `entity` draw it in `material`.
    pub(crate) fn draw(&self, entity: &mut EntityCommands, material: &PartMaterial) {
        entity.insert(Mesh3d(self.mesh.clone()));
        material.insert(entity);
        if self.blended {
            entity.insert(NotShadowCaster);
        }
    }
}

/// A part's material: most are just lit, those that add to what's behind
/// them, or take their owner's colour, need their own.
#[derive(Clone)]
pub(crate) enum PartMaterial {
    Lit(Handle<LitMaterial>),
    Glow(Handle<GlowMaterial>),
    Team(Handle<TeamMaterial>),
}

impl PartMaterial {
    pub fn insert(&self, entity: &mut EntityCommands) {
        match self {
            PartMaterial::Lit(m) => entity.insert(MeshMaterial3d(m.clone())),
            PartMaterial::Glow(m) => entity.insert(MeshMaterial3d(m.clone())),
            PartMaterial::Team(m) => entity.insert(MeshMaterial3d(m.clone())),
        };
    }

    /// Takes whichever kind of part material `entity` has off it.
    pub fn remove(entity: &mut EntityCommands) {
        entity.remove::<(
            MeshMaterial3d<LitMaterial>,
            MeshMaterial3d<GlowMaterial>,
            MeshMaterial3d<TeamMaterial>,
        )>();
    }
}

/// The stores a model part's material can be in, one for each kind.
pub struct PartMaterials<'a> {
    pub lit: &'a mut Assets<LitMaterial>,
    pub glow: &'a mut Assets<GlowMaterial>,
    pub team: &'a mut Assets<TeamMaterial>,
}

impl PartMaterials<'_> {
    /// A copy of `material` of its own, to animate.
    pub(crate) fn copy(&mut self, material: &PartMaterial) -> PartMaterial {
        fn copy<M: Asset + Clone>(store: &mut Assets<M>, h: &Handle<M>) -> Handle<M> {
            store.get(h).cloned().map_or(h.clone(), |m| store.add(m))
        }
        match material {
            PartMaterial::Lit(h) => PartMaterial::Lit(copy(self.lit, h)),
            PartMaterial::Glow(h) => PartMaterial::Glow(copy(self.glow, h)),
            PartMaterial::Team(h) => PartMaterial::Team(copy(self.team, h)),
        }
    }

    /// Gives the standard material `material` is built on this alpha and
    /// UV transform, touching it only if either differs, since a changed
    /// material is uploaded again.
    fn set_base(&mut self, material: &PartMaterial, alpha: Option<f32>, uv: Option<Affine2>) {
        fn set<E: MaterialExtension>(
            store: &mut Assets<ExtendedMaterial<StandardMaterial, E>>,
            h: &Handle<ExtendedMaterial<StandardMaterial, E>>,
            alpha: Option<f32>,
            uv: Option<Affine2>,
        ) {
            let Some(mut m) = store.get_mut(h) else {
                return;
            };
            if let Some(a) = alpha.filter(|&a| m.base.base_color.alpha() != a) {
                m.base.base_color.set_alpha(a);
            }
            if let Some(uv) = uv.filter(|&uv| m.base.uv_transform != uv) {
                m.base.uv_transform = uv;
            }
        }
        match material {
            PartMaterial::Lit(h) => set(self.lit, h, alpha, uv),
            PartMaterial::Glow(h) => set(self.glow, h, alpha, uv),
            PartMaterial::Team(h) => set(self.team, h, alpha, uv),
        }
    }
}

/// The stores a model part's material can be in, for a system.
#[derive(SystemParam)]
pub struct MaterialStores<'w> {
    pub(crate) standard: ResMut<'w, Assets<StandardMaterial>>,
    lit: ResMut<'w, Assets<LitMaterial>>,
    glow: ResMut<'w, Assets<GlowMaterial>>,
    team: ResMut<'w, Assets<TeamMaterial>>,
}

impl MaterialStores<'_> {
    pub fn parts(&mut self) -> PartMaterials<'_> {
        PartMaterials {
            lit: &mut self.lit,
            glow: &mut self.glow,
            team: &mut self.team,
        }
    }
}

/// A loaded model.
#[derive(Clone)]
pub(crate) struct Model {
    pub(crate) meshes: Meshes,
    particles: Vec<Arc<System>>,
    /// Its selection box's width and length, in model units.
    selection: Option<Vec2>,
}

/// A model's meshes placed in the model, or a rig of its nodes for one that
/// plays a `.kf` animation.
#[derive(Clone)]
pub(crate) enum Meshes {
    Parts(Vec<Part>),
    Rig(Arc<Rig>),
}

/// The ground an object's model marks as its own, in world units: width
/// across its facing and length along it. On the root of objects whose
/// models have one.
#[derive(Component, Clone, Copy, Debug)]
pub struct Footprint(pub Vec2);

/// Twice how far an object's look reaches over the ground across its
/// facing and along it, as its view sets it or else as its model's foot
/// reaches, whatever its scale: what its selection and focus marks are
/// sized from ([effects](../../../docs/spec/effects.toml#decal-oval)).
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct GroundSize(pub Vec2);

/// On a model's root, the colour its parts that take their owner's are
/// drawn in; [`recolour`] repaints them as it changes.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
pub struct SideColour(pub [f32; 3]);

/// Repaints the parts that take their owner's colour under each model whose
/// [`SideColour`] has changed. Parts animated in a material of their own
/// are repainted in place; others, sharing theirs, take the shared one of
/// the new colour, as do the plain materials of tinted ones.
#[allow(clippy::type_complexity)]
pub fn recolour<R>(
    mut models: ResMut<R>,
    roots: Query<(Entity, &SideColour), Changed<SideColour>>,
    children: Query<&Children>,
    mut parts: Query<(
        &mut MeshMaterial3d<TeamMaterial>,
        Option<&Animated>,
        Option<&mut crate::team::Tinted<TeamMaterial>>,
    )>,
    mut materials: ResMut<Assets<TeamMaterial>>,
) where
    R: Resource<Mutability = bevy::ecs::component::Mutable> + std::ops::DerefMut<Target = Models>,
{
    let models = &mut **models;
    for (root, &SideColour(colour)) in &roots {
        let wanted = colour_vec(colour);
        for e in children.iter_descendants(root) {
            let Ok((mut material, animated, tinted)) = parts.get_mut(e) else {
                continue;
            };
            if animated.is_some_and(Animated::paints) {
                if let Some(mut own) =
                    (materials.get_mut(&material.0)).filter(|m| m.extension.colour != wanted)
                {
                    own.extension.colour = wanted;
                }
                continue;
            }
            match tinted {
                Some(mut tinted) => {
                    let Some(plain) = models.repainted(&mut materials, &tinted.1, colour) else {
                        continue;
                    };
                    if plain == tinted.1 {
                        continue;
                    }
                    let copy = materials
                        .get(&plain)
                        .map(|m| crate::team::tinted(m, tinted.0));
                    if let (Some(copy), Some(mut drawn)) = (copy, materials.get_mut(&tinted.2)) {
                        *drawn = copy;
                    }
                    tinted.1 = plain;
                }
                None => {
                    if let Some(painted) = models.repainted(&mut materials, &material.0, colour)
                        && painted != material.0
                    {
                        material.0 = painted;
                    }
                }
            }
        }
    }
}

/// A colour as [`Team::colour`] holds it.
fn colour_vec(colour: [f32; 3]) -> Vec4 {
    Team::new(colour, Vec3::ZERO).colour
}

/// On the root of an object with a death model, which
/// [`Models::show_wreck`] draws in place of its model while it's dead.
#[derive(Component, Clone, Copy, Debug)]
pub struct Wreck {
    /// The child it's drawn under, while it's shown.
    model: Option<Entity>,
}

/// Hides the children an object was spawned with, or shows them again.
fn hide_model(
    children: &Children,
    hidden: bool,
    visibilities: &mut Query<&mut Visibility, Without<Wreck>>,
) {
    let visibility = match hidden {
        true => Visibility::Hidden,
        false => Visibility::Inherited,
    };
    for &child in children {
        if let Ok(mut v) = visibilities.get_mut(child) {
            v.set_if_neq(visibility);
        }
    }
}

/// What a model's controllers do to one of its meshes.
pub struct Animation {
    /// The animated objects above the mesh, or the mesh itself, from the
    /// model's root down; the mesh is built relative to the last.
    motion: Vec<Moved>,
    /// Fades the material's alpha; each instance gets its own material.
    fade: Option<(Controller, Keys<f32>)>,
    /// Moves, turns or stretches the material's texture, as fades do.
    texture: Option<TextureMotion>,
}

/// An object its keyframes move.
pub(crate) struct Moved {
    /// From the animated object above it, or the model's root, down to its
    /// parent.
    above: nif::Transform,
    controller: Controller,
    keys: Keyframes,
    /// Its own transform, which the keys change.
    base: nif::Transform,
}

/// Changes to where a texture lies, from where its slot puts it.
struct TextureMotion {
    rest: TexturePlacement,
    changes: Vec<(Controller, TextureChange, Keys<f32>)>,
}

impl TextureMotion {
    /// Where the texture lies at `t`, read with `phase` as [`nif::Controller::key_time`].
    fn at(&self, t: f32, phase: Option<f32>) -> TexturePlacement {
        let mut p = self.rest;
        for (c, change, keys) in &self.changes {
            let Some(v) = keys.sample(c.key_time(t, phase)) else {
                continue;
            };
            match change {
                TextureChange::OffsetU => p.offset[0] = v,
                TextureChange::OffsetV => p.offset[1] = v,
                TextureChange::Turn => p.turn = v,
                TextureChange::ScaleU => p.scale[0] = v,
                TextureChange::ScaleV => p.scale[1] = v,
            }
        }
        p
    }
}

/// Where a texture lies when its slot doesn't say: unmoved, about the
/// centre every slot in the game's models that does say turns about.
const UNPLACED: TexturePlacement = TexturePlacement {
    offset: [0.0, 0.0],
    scale: [1.0, 1.0],
    turn: 0.0,
    order: 0,
    centre: [0.5, 0.5],
};

/// The UV transform that lays a texture as `p` places it: stretched and
/// turned about its centre, then moved.
pub(crate) fn uv_transform(p: &TexturePlacement) -> Affine2 {
    let centre = Vec2::from(p.centre);
    Affine2::from_translation(centre + Vec2::from(p.offset))
        * Affine2::from_angle(p.turn)
        * Affine2::from_scale(Vec2::from(p.scale))
        * Affine2::from_translation(-centre)
}

/// What a mesh's material and texture controllers do to it, for meshes
/// that don't move.
pub(crate) fn painting(nif: &Nif, props: &[nif::Ref]) -> Option<Animation> {
    let fade = nif
        .property::<nif::Material>(props)
        .and_then(|m| controller(nif, m.controller, ControllerKind::Alpha))
        .and_then(|c| Some((c.clone(), nif.get_as::<Keys<f32>>(c.data)?.clone())));
    let texturing = nif.property::<nif::Texturing>(props);
    let changes: Vec<_> = texturing
        .into_iter()
        .flat_map(|t| controllers(nif, t.controller))
        .filter_map(|c| match c.kind {
            // Only the base texture is drawn.
            ControllerKind::Texture { slot: 0, change } => {
                Some((c.clone(), change, nif.get_as::<Keys<f32>>(c.data)?.clone()))
            }
            _ => None,
        })
        .collect();
    let texture = (!changes.is_empty()).then(|| TextureMotion {
        rest: texturing
            .and_then(|t| t.base.as_ref()?.placement)
            .unwrap_or(UNPLACED),
        changes,
    });
    (fade.is_some() || texture.is_some()).then_some(Animation {
        motion: Vec::new(),
        fade,
        texture,
    })
}

impl Animation {
    /// `painting`, if there is one, moved by `motion` as well.
    pub(crate) fn moved(motion: Vec<Moved>, painting: Option<Animation>) -> Animation {
        let (fade, texture) = painting.map_or((None, None), |p| (p.fade, p.texture));
        Animation {
            motion,
            fade,
            texture,
        }
    }

    /// Whether instances need their own material to animate.
    pub(crate) fn paints(&self) -> bool {
        self.fade.is_some() || self.texture.is_some()
    }

    fn transform(&self, t: f32, phase: Option<f32>) -> Transform {
        let placed = self.motion.iter().fold(nif::Transform::IDENTITY, |at, m| {
            let own = m.keys.apply(&m.base, m.controller.key_time(t, phase));
            at.then(&m.above).then(&own)
        });
        bevy_transform(&placed)
    }
}

/// Plays a part's animation from when it's spawned, `offset` seconds in so
/// neighbouring objects don't move in step.
#[derive(Component)]
pub struct Animated {
    animation: Arc<Animation>,
    /// Seconds into the animation.
    time: f32,
    pace: Pace,
    /// Replaces its controllers' own phases, as [`nif::Controller::key_time`] takes it.
    phase: Option<f32>,
    material: PartMaterial,
}

/// How fast, and on which clock, an animation plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pace {
    /// Seconds of animation per second played.
    pub rate: f32,
    /// It plays on the wall clock rather than the game's.
    pub real: bool,
}

impl Default for Pace {
    fn default() -> Self {
        Pace {
            rate: 1.0,
            real: false,
        }
    }
}

impl Pace {
    /// Seconds its clock moved on this frame.
    pub(crate) fn seconds(self, time: &Time, real: &Time<Real>) -> f32 {
        match self.real {
            true => real.delta_secs(),
            false => time.delta_secs(),
        }
    }

    /// Seconds of animation played this frame.
    pub(crate) fn dt(self, time: &Time, real: &Time<Real>) -> f32 {
        self.seconds(time, real) * self.rate
    }
}

impl Animated {
    pub(crate) fn new(animation: Arc<Animation>, offset: f32, material: PartMaterial) -> Self {
        Animated {
            animation,
            time: offset,
            pace: Pace::default(),
            phase: None,
            material,
        }
    }

    /// One played at `pace` from `offset`, its keys read with `phase` as
    /// [`nif::Controller::key_time`] takes it.
    pub(crate) fn paced(
        animation: Arc<Animation>,
        offset: f32,
        pace: Pace,
        phase: Option<f32>,
        material: PartMaterial,
    ) -> Self {
        Animated {
            pace,
            phase,
            ..Animated::new(animation, offset, material)
        }
    }

    /// Seconds into its animation.
    #[cfg(test)]
    pub(crate) fn time(&self) -> f32 {
        self.time
    }

    /// Whether it changes its part's material, rather than only moving it.
    pub(crate) fn paints(&self) -> bool {
        self.animation.paints()
    }

    /// Paints its part at its time, and gives the part's transform then if
    /// it moves.
    pub(crate) fn pose(&self, materials: &mut PartMaterials) -> Option<Transform> {
        self.paint(materials);
        self.moved()
    }

    /// The part's transform at its time, if it moves.
    fn moved(&self) -> Option<Transform> {
        (!self.animation.motion.is_empty()).then(|| self.animation.transform(self.time, self.phase))
    }

    /// Gives the part's material its fade and texture placement at its time.
    fn paint(&self, materials: &mut PartMaterials) {
        let (t, phase) = (self.time, self.phase);
        let alpha = self
            .animation
            .fade
            .as_ref()
            .and_then(|(c, keys)| keys.sample(c.key_time(t, phase)))
            .map(|a| a.clamp(0.0, 1.0));
        let uv = self
            .animation
            .texture
            .as_ref()
            .map(|m| uv_transform(&m.at(t, phase)));
        materials.set_base(&self.material, alpha, uv);
    }
}

pub fn animate(
    time: Res<Time>,
    real: Res<Time<Real>>,
    mut parts: Query<(&mut Animated, &mut Transform)>,
) {
    for (mut a, mut transform) in &mut parts {
        a.time += a.pace.dt(&time, &real);
        if let Some(moved) = a.moved() {
            *transform = moved;
        }
    }
}

/// Paints the animated parts some view sees this frame. A changed material
/// is prepared for drawing again, and coasts lined with waves would have
/// hundreds changed every frame; one painted only once it's seen, from its
/// own time, is just as it would have been.
pub fn paint(parts: Query<(&Animated, Option<&ViewVisibility>)>, mut stores: MaterialStores) {
    let mut materials = stores.parts();
    for (a, seen) in &parts {
        if a.paints() && seen.is_none_or(|s| s.get()) {
            a.paint(&mut materials);
        }
    }
}

/// How a newly spawned model's own animations, particle systems included,
/// are timed ([models](../../../docs/spec/models.toml#thing-model-clock),
/// [effects](../../../docs/spec/effects.toml#effect-clock)). On the game
/// clock, each reads its keys at its own speed × `rate` × the game clock,
/// less `made`; on the wall clock, at its speed × `rate` × the seconds since
/// it was spawned, plus its file's phase. A rig playing clips of its own
/// keeps its own pace.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct ModelClock {
    /// Seconds of its animation per second played, as an effect stretched
    /// or squeezed to a duration is.
    pub rate: f32,
    /// The game clock, in seconds since the match began, when what it shows
    /// was made.
    pub made: f32,
    /// The game clock as it's spawned.
    pub now: f32,
    /// It plays on the wall clock rather than the game's.
    pub real: bool,
}

impl Default for ModelClock {
    /// Made as it's spawned, at the start of the game clock.
    fn default() -> Self {
        ModelClock {
            rate: 1.0,
            made: 0.0,
            now: 0.0,
            real: false,
        }
    }
}

impl ModelClock {
    fn pace(self) -> Pace {
        Pace {
            rate: self.rate,
            real: self.real,
        }
    }

    /// Where an animation played from 0 starts, and the phase its keys are
    /// read with.
    fn start(self) -> (f32, Option<f32>) {
        match self.real {
            true => (0.0, None),
            false => (self.rate * self.now, Some(-self.made)),
        }
    }
}

/// Sets the clocks of the animations and particle systems under a newly
/// spawned model by its [`ModelClock`].
pub fn pace(
    clocked: Query<(Entity, &ModelClock), Added<ModelClock>>,
    children: Query<&Children>,
    mut animated: Query<&mut Animated>,
    mut rigs: Query<&mut crate::rig::Playing>,
    mut systems: Query<&mut particles::Particles>,
) {
    for (root, &clock) in &clocked {
        let (start, phase) = clock.start();
        let pace = clock.pace();
        for e in std::iter::once(root).chain(children.iter_descendants(root)) {
            if let Ok(mut a) = animated.get_mut(e) {
                (a.pace, a.phase, a.time) = (pace, phase, start);
            }
            if let Ok(mut p) = rigs.get_mut(e) {
                p.set_clock(pace, start, phase);
            }
            if let Ok(mut s) = systems.get_mut(e) {
                s.set_clock(pace, start, phase);
            }
        }
    }
}

/// What became of an object, best first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Placed {
    Drawn,
    Missing,
    NoModel,
}

/// Loads models and textures once each, however many objects use them.
pub struct Models {
    /// What every model, texture and clip is read from.
    game: Arc<GameData>,
    pub(crate) views: HashMap<Id, Option<View>>,
    /// The faces the object display shows, by id.
    pub(crate) portraits: HashMap<Id, Portrait>,
    /// By path, what they're loaded to play and where their textures are
    /// found.
    models: HashMap<ModelKey, Option<Model>>,
    textures: Textures,
    /// Each player's colour, by id.
    pub(crate) colours: HashMap<u32, [f32; 3]>,
    /// The colour of what has no owner, or one without a colour.
    default_colour: [f32; 3],
    /// Team-coloured copies of materials, by the material and the colour's
    /// bits.
    painted: HashMap<(AssetId<LitMaterial>, [u32; 3]), Handle<TeamMaterial>>,
    /// The material each team-coloured copy was painted from, to paint it
    /// again in another colour.
    unpainted: HashMap<AssetId<TeamMaterial>, Handle<LitMaterial>>,
    /// What's measured of each model, by path.
    measures: HashMap<String, Option<Arc<Measures>>>,
    /// `.kf` files by path, each shared by every model that plays it.
    clips: HashMap<String, Option<Arc<Nif>>>,
    /// The model file read last, by path, for whatever asks for it next:
    /// a model's measures and its meshes are often wanted one after the
    /// other.
    last: Option<(String, Arc<Nif>)>,
    /// The folder, beside a model or texture, that holds the map's
    /// biome's own version of it, if the biome has one.
    subfolder: Option<String>,
    /// Whether meshes stay readable off the GPU, for mesh picking.
    pickable: bool,
}

/// How a model's parts are painted as it's spawned.
#[derive(Clone, Copy, Default)]
pub(crate) struct Paint {
    /// Its owner's colour, for the parts that take it.
    pub colour: Option<[f32; 3]>,
}

/// Which of its view's animations a model is loaded to play.
#[derive(Clone, Copy)]
pub(crate) struct Plays<'a> {
    /// What it idles with, as a rig; without one it stands as modelled.
    pub idle: Option<&'a tgdata::Animation>,
    /// Whether it plays its move animations as it moves.
    pub moves: bool,
    /// Picks those it plays once when told to.
    pub once: fn(&tgdata::Animation) -> bool,
}

impl<'a> Plays<'a> {
    /// A unit's: idling, moving, and using its abilities and dying once
    /// each.
    pub fn unit(view: &'a View) -> Self {
        Plays {
            idle: idle(view),
            moves: true,
            once,
        }
    }

    /// The move animations of `view`'s it plays, in the order it lists them.
    fn moving_in<'v>(&self, view: &'v View) -> Vec<&'v tgdata::Animation> {
        match self.moves {
            true => moving_in(&view.animations).collect(),
            false => Vec::new(),
        }
    }

    /// The animations of `list` it can idle with besides `idle`, as it does
    /// between an attack's shots: none for a model that never moves.
    fn other_idles<'v>(
        &self,
        list: &'v [tgdata::Animation],
        idle: Option<&tgdata::Animation>,
    ) -> Vec<&'v tgdata::Animation> {
        let moves = self.moves;
        let other = |a: &&tgdata::Animation| {
            moves
                && a.kind == AnimationKind::Idle
                && idle.is_none_or(|i| !a.ids.eq_ignore_ascii_case(&i.ids))
        };
        list.iter().filter(other).collect()
    }

    /// The animations of `view`'s it plays once: what a model's cache key
    /// and the clips it loads are both made from.
    fn once_in<'v>(&self, view: &'v View) -> impl Iterator<Item = &'v tgdata::Animation> {
        let once = self.once;
        view.animations.iter().filter(move |a| once(a))
    }

    /// What it plays in each of `view`'s looks that has its own
    /// animations, by the look's ids: the look's own, and of its plain
    /// look's those the look has none of its name for, after the look's own
    /// ([stances](../../../docs/spec/stances.toml#move-animation-by-speed)).
    /// It idles with the look's own idle if it has one.
    fn looks(&self, view: &'a View) -> Vec<(&'a str, LookPlays<'a>)> {
        let same = |a: &tgdata::Animation, b: &tgdata::Animation| {
            a.kind == b.kind && a.ids.eq_ignore_ascii_case(&b.ids)
        };
        let named = |list: &[tgdata::Animation], a| list.iter().any(|b| same(a, b));
        let once = self.once;
        (view.looks.iter())
            .map(|(look, list)| {
                let plain = self.moving_in(view).into_iter().filter(|a| !named(list, a));
                let moving = match self.moves {
                    true => moving_in(list).chain(plain).collect(),
                    false => Vec::new(),
                };
                let own = self.once_in(view).filter(|a| !named(list, a));
                let idle = idle_in(list).or(self.idle);
                let plain = self.other_idles(&view.animations, idle);
                let mut idles = self.other_idles(list, idle);
                idles.extend(plain.into_iter().filter(|a| !named(list, a)));
                let plays = LookPlays {
                    idle,
                    idles,
                    moving,
                    once: list.iter().filter(|a| once(a)).chain(own).collect(),
                };
                (look.as_str(), plays)
            })
            .collect()
    }
}

/// What a model plays in one of its looks.
struct LookPlays<'a> {
    idle: Option<&'a tgdata::Animation>,
    /// The others it can idle with.
    idles: Vec<&'a tgdata::Animation>,
    moving: Vec<&'a tgdata::Animation>,
    once: Vec<&'a tgdata::Animation>,
}

/// How an effect's model plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectTiming {
    /// The model's length ([models](../../../docs/spec/models.toml#model-length)).
    pub length: f32,
    /// Some of it plays over and over rather than holding its end.
    pub loops: bool,
}

impl EffectTiming {
    /// The timing of a model's controllers; none if nothing in it is
    /// animated.
    pub fn of(nif: &Nif) -> Option<EffectTiming> {
        let mut out: Option<EffectTiming> = None;
        for object in &nif.objects {
            let Object::Controller(c) = object else {
                continue;
            };
            let loops = c.stop > c.start && c.cycle() != nif::Cycle::Clamp;
            let length = c.stop;
            let t = out.get_or_insert(EffectTiming {
                length: 0.0,
                loops: false,
            });
            t.length = t.length.max(length);
            t.loops |= loops;
        }
        out
    }
}

impl Models {
    pub fn new(
        game: Arc<GameData>,
        formats: CompressedImageFormats,
        players: &[Player],
        pickable: bool,
        biome: &str,
    ) -> Self {
        Models {
            subfolder: game.biome_subfolders().get(&Id::from(biome)).cloned(),
            views: game.views(),
            portraits: game.portraits(),
            models: HashMap::new(),
            textures: Textures::new(formats),
            colours: players.iter().map(|p| (p.id, p.rgb)).collect(),
            default_colour: game.default_colour(),
            painted: HashMap::new(),
            unpainted: HashMap::new(),
            measures: HashMap::new(),
            clips: HashMap::new(),
            last: None,
            pickable,
            game,
        }
    }

    /// Paints what's owned by `owner` in `rgb`, for owners that aren't a
    /// match's players.
    pub fn set_colour(&mut self, owner: u32, rgb: [f32; 3]) {
        self.colours.insert(owner, rgb);
    }

    /// The view a template's things are drawn with, if it has one.
    pub(crate) fn view(&self, template: &str) -> Option<&View> {
        self.views.get(&Id::from(template))?.as_ref()
    }

    /// The archive path of the model `thing` is drawn with, or with
    /// `packing` its packing model, unpacking if that's true.
    pub fn model_path(&self, thing: &Thing, packing: Option<bool>) -> Option<&str> {
        let view = self.view(&thing.head.template)?;
        match packing {
            Some(true) => view.unpacking.as_deref(),
            Some(false) => view.packing.as_deref(),
            None => variation(thing, view),
        }
    }

    /// Where the node named `name`, exactly, is in the model at `path`,
    /// from its origin in its own units; `None` if it has no such node.
    pub fn point(&mut self, path: &str, name: &str) -> Option<Transform> {
        self.measures(path)?.points.get(name).map(bevy_transform)
    }

    /// How far `thing`'s remains sink before they're taken off: the top of
    /// its model for a `building`, else the diagonal of its ground size or,
    /// where the data sets none, the top of its model.
    pub fn remains_depth(&mut self, thing: &Thing, building: bool) -> f32 {
        let Some(view) = self.view(&thing.head.template) else {
            return 0.0;
        };
        if let Some([across, along]) = view.ground_size.filter(|_| !building) {
            return across.hypot(along);
        }
        let scale = view.scale * thing.placement.scale;
        let Some(path) = self.model_path(thing, None).map(str::to_string) else {
            return 0.0;
        };
        self.extent(&path)
            .map_or(0.0, |[_, high]| high.max(0.0) * scale)
    }

    /// The heights of the lowest and highest of the meshes of the model at
    /// `path`, as modelled, in its own units.
    pub fn extent(&mut self, path: &str) -> Option<[f32; 2]> {
        let extent = self.measures(path)?.extent?;
        Some([extent.low, extent.high])
    }

    /// The radius of the model at `path`
    /// ([models](../../../docs/spec/models.toml#model-radius)); 1 if it
    /// can't be read.
    pub fn radius(&mut self, path: &str) -> f32 {
        self.measures(path).map_or(1.0, |m| m.radius)
    }

    /// How a thing drawn with the model at `path`, at `scale`, is tested
    /// for being on screen: by the larger of its radius and its height.
    fn screen_test(&mut self, path: &str, scale: f32) -> ScreenTest {
        let measures = self.measures(path);
        let radius = measures.as_ref().map_or(1.0, |m| m.radius);
        let height = (measures.and_then(|m| m.extent)).map_or(0.0, |e| e.height());
        ScreenTest::Sphere {
            radius: radius * scale,
            reach: radius.max(height) * scale,
        }
    }

    /// How the effect model at `path` plays; `None` if it can't be read or
    /// doesn't animate.
    pub fn effect_timing(&mut self, path: &str) -> Option<EffectTiming> {
        self.measures(path)?.timing
    }

    /// What's measured of the model at `path`; `None` if it can't be read.
    pub(crate) fn measures(&mut self, path: &str) -> Option<Arc<Measures>> {
        if let Some(measures) = self.measures.get(path) {
            return measures.clone();
        }
        let measures =
            (self.parse(path)).map(|nif| Arc::new(Measures::of(&nif, &Nodes::new(&nif))));
        self.measures.insert(path.to_string(), measures.clone());
        measures
    }

    /// The model file at `path`, read from the biome's folder where it has
    /// its own; warns if it's there but can't be read.
    fn parse(&mut self, path: &str) -> Option<Arc<Nif>> {
        if let Some((last, nif)) = &self.last
            && last == path
        {
            return Some(nif.clone());
        }
        let nif = Nif::parse(&self.game.read_in(self.subfolder.as_deref(), path)?)
            .map_err(|e| warn!("{path}: {e}"))
            .ok()?;
        if let Some(kind) = &nif.incomplete {
            debug!("{path}: stops at {kind}");
        }
        let nif = Arc::new(nif);
        self.last = Some((path.to_string(), nif.clone()));
        Some(nif)
    }

    /// The `.kf` file at `path`.
    fn clip(&mut self, path: &str) -> Option<Arc<Nif>> {
        cached(&mut self.clips, path, || {
            let kf = Nif::parse(&self.game.read(path)?).map_err(|e| warn!("{path}: {e}"));
            kf.ok().map(Arc::new)
        })
    }

    /// Spawns every object whose template has a readable model, returning
    /// their roots and the rest, each with whether it should have had one:
    /// false for templates that name no model, such as sound emitters, and
    /// for organizations drawn as their members, such as herds and those in
    /// `holding`: ones a building stands in, by id.
    pub fn spawn<'a>(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        things: impl IntoIterator<Item = &'a Thing>,
        holding: &HashSet<u32>,
    ) -> (Vec<Entity>, Vec<(&'a Thing, bool)>) {
        let (mut roots, mut rest) = (Vec::new(), Vec::new());
        let (mut drawn, mut modelless) = (0, 0);
        for t in things {
            let placed = self.place(commands, assets, t, None, holding, &mut roots);
            match placed {
                Placed::Drawn if self.by_members(t, holding) => rest.push((t, false)),
                Placed::Drawn => {}
                Placed::Missing => rest.push((t, true)),
                Placed::NoModel => {
                    rest.push((t, false));
                    modelless += 1;
                }
            }
            drawn += usize::from(placed == Placed::Drawn);
        }
        let mut missing: HashMap<&str, usize> = HashMap::new();
        for (t, _) in rest.iter().filter(|(_, should)| *should) {
            *missing.entry(t.head.template.as_str()).or_default() += 1;
        }
        info!(
            "{drawn} objects drawn with models, {} missing, {modelless} with no model",
            missing.values().sum::<usize>(),
        );
        debug!("templates without a readable model: {missing:?}");
        (roots, rest)
    }

    /// The archive path of a template's picture in the interface, if it
    /// has one.
    pub fn icon(&self, template: &str) -> Option<&str> {
        self.view(template)?.icon.as_deref()
    }

    /// The outline under which a template's models tilt to follow the
    /// ground, for [`pose`]; `None` for models that stay upright.
    pub fn conform(&self, template: &str) -> Option<Shape> {
        self.view(template)?.conform
    }

    /// The templates that raise an organization.
    pub(crate) fn organization_templates(&self) -> HashSet<Id> {
        self.game.organization_components().into_keys().collect()
    }

    /// What height a template's objects stand at, for [`pose`]; on the
    /// ground for templates without a view.
    pub fn footing(&self, template: &str) -> Footing {
        self.view(template).map_or(Footing::Ground, |v| v.footing)
    }

    /// Spawns a unit of the player `owner`, its model playing a move
    /// animation while [`crate::Playing::set_moving`] says it's moving.
    /// `None` if its model can't be drawn.
    pub fn spawn_unit(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        thing: &Thing,
        owner: u32,
    ) -> Option<Entity> {
        let view = self.view(&thing.head.template)?.clone();
        self.spawn_model(commands, assets, thing, Some(owner), &view, true)
    }

    /// Spawns an object that stands still, such as a building, painted in
    /// `owner`'s colour. `None` if its model can't be drawn.
    pub fn spawn_object(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        thing: &Thing,
        owner: Option<u32>,
    ) -> Option<Entity> {
        let view = self.view(&thing.head.template)?.clone();
        self.spawn_model(commands, assets, thing, owner, &view, false)
    }

    /// Spawns the model a building plays once as it packs, or unpacks,
    /// `into` seconds in, painted in its owner's colour. `None` if it has
    /// none that can be drawn.
    pub fn spawn_packing(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        thing: &Thing,
        owner: u32,
        unpacking: bool,
        into: f32,
    ) -> Option<Entity> {
        let view = self.view(&thing.head.template)?.clone();
        let path = match unpacking {
            true => view.unpacking.clone()?,
            false => view.packing.clone()?,
        };
        let model = self.own_animation(assets, &path, &view)?;
        if !matches!(model.meshes, Meshes::Rig(_)) {
            return None;
        }
        let test = self.screen_test(&path, view.scale * thing.placement.scale);
        let root = commands
            .spawn((root(&path, placed(thing, &view)), test))
            .id();
        let paint = self.owners_paint(Some(owner));
        self.spawn_meshes(commands, assets, root, model, paint, into);
        Some(root)
    }

    /// Spawns the model a unit of the player `owner` is drawn with as it
    /// falls, under its parachute, standing still. `None` if it has none
    /// that can be drawn.
    pub fn spawn_falling(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        thing: &Thing,
        owner: u32,
    ) -> Option<Entity> {
        let falling = self.view(&thing.head.template)?.falling_view()?;
        self.spawn_model(commands, assets, thing, Some(owner), &falling, false)
    }

    /// Whether `thing` is an organization drawn as its members: one whose
    /// template names no model, such as a herd, or one in `holding`, whose
    /// own model is the truck it packs into.
    fn by_members(&self, thing: &Thing, holding: &HashSet<u32>) -> bool {
        let invisible = matches!(
            self.views.get(&Id::from(thing.head.template.as_str())),
            Some(None)
        );
        invisible || holding.contains(&thing.head.id)
    }

    /// Spawns one object, or, for an organization drawn as its members, the
    /// members where the map has them standing. Members belong to their
    /// organization's owner, `within`, unless they name their own.
    fn place(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        thing: &Thing,
        within: Option<u32>,
        holding: &HashSet<u32>,
        roots: &mut Vec<Entity>,
    ) -> Placed {
        let owner = owner(thing).or(within);
        if self.by_members(thing, holding) {
            // One member drawn shows the organization, as an HQ's crates
            // can lack a model its building has.
            let members = thing.members();
            return members
                .iter()
                .map(|m| self.place(commands, assets, m, owner, holding, roots))
                .min()
                .unwrap_or(Placed::NoModel);
        }
        let Some(view) = self.view(&thing.head.template).cloned() else {
            return Placed::Missing;
        };
        match self.spawn_model(commands, assets, thing, owner, &view, false) {
            Some(root) => {
                roots.push(root);
                Placed::Drawn
            }
            None => Placed::Missing,
        }
    }

    /// Spawns an object with one of its view's models, painted in its
    /// owner's colour, returning its root.
    fn spawn_model(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        thing: &Thing,
        owner: Option<u32>,
        view: &View,
        moves: bool,
    ) -> Option<Entity> {
        let path = variation(thing, view)?;
        let plays = Plays {
            moves,
            ..Plays::unit(view)
        };
        let model = self.model(assets, path, view, plays)?;
        let paint = self.owners_paint(owner);
        let test = self.screen_test(path, view.scale * thing.placement.scale);
        let mut root = commands.spawn((
            root(thing.head.template.clone(), placed(thing, view)),
            MapObject(thing.clone()),
            ModelClock::default(),
            SideColour(self.colour_of(owner)),
            test,
        ));
        if let Some(size) = model.selection {
            root.insert(Footprint(size * view.scale * thing.placement.scale));
        }
        let foot = (self.measures(path).and_then(|m| m.extent))
            .map_or([0.0; 2], |e| [e.foot_across, e.foot_along]);
        root.insert(GroundSize(ground_size(view.ground_size, foot)));
        // Clips of its own spread over a minute by the golden ratio, so any
        // run of ids lands well apart.
        let offset = (thing.head.id as f32 * 0.618_034).fract() * 60.0;
        let root = root.id();
        self.spawn_meshes(commands, assets, root, model, paint, offset);
        let death = view.death.as_deref();
        if death.is_some_and(|path| self.own_animation(assets, path, view).is_some()) {
            commands.entity(root).insert(Wreck { model: None });
        }
        Some(root)
    }

    /// Draws the object at `root` with its death model in place of its
    /// model while it's `dead`, its model again otherwise.
    #[allow(clippy::too_many_arguments)]
    pub fn show_wreck(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        root: Entity,
        thing: &Thing,
        wreck: &mut Wreck,
        colour: SideColour,
        children: &Children,
        dead: bool,
        visibilities: &mut Query<&mut Visibility, Without<Wreck>>,
    ) {
        if wreck.model.is_some() == dead {
            return;
        }
        // Spawned only as it dies, so its animations and particles start
        // then rather than playing unseen from the start of the match.
        match wreck.model.take() {
            Some(holder) => commands.entity(holder).despawn(),
            None => {
                let Some(view) = self.view(&thing.head.template).cloned() else {
                    return;
                };
                let path = view.death.as_deref();
                let Some(model) = path.and_then(|p| self.own_animation(assets, p, &view)) else {
                    return;
                };
                let holder = commands
                    .spawn((
                        Transform::IDENTITY,
                        Visibility::default(),
                        ScreenTest::As(root),
                        ChildOf(root),
                    ))
                    .id();
                let paint = Paint {
                    colour: Some(colour.0),
                };
                self.spawn_meshes(commands, assets, holder, model, paint, 0.0);
                wreck.model = Some(holder);
            }
        }
        hide_model(children, dead, visibilities);
    }

    /// Spawns an effect's model, such as the flag marking where an order
    /// was given, playing the animation its own nodes carry, its textures
    /// found beside it or in `texture_dirs`. `None` if it can't be drawn.
    pub fn spawn_effect(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        path: &str,
        texture_dirs: &[String],
        transform: Transform,
    ) -> Option<Entity> {
        let view = View::of_models(vec![path.to_string()], texture_dirs.to_vec());
        let model = self.own_animation(assets, path, &view)?;
        let root = commands.spawn(root(path, transform)).id();
        self.spawn_meshes(commands, assets, root, model, Paint::default(), 0.0);
        Some(root)
    }

    /// A model that plays the animation its own nodes carry, as a rig if
    /// they're animated, its textures found as `view` finds them. Its
    /// turrets, if it has any, are never turned.
    fn own_animation(
        &mut self,
        assets: &mut ModelAssets,
        path: &str,
        view: &View,
    ) -> Option<Model> {
        let key = ModelKey::own(path, view);
        if let Some(model) = self.models.get(&key) {
            return model.clone();
        }
        let view = &View {
            turrets: Vec::new(),
            ..view.clone()
        };
        let model = self
            .parse(path)
            .and_then(|nif| self.build(assets, &nif, path, view, Some(Clips::default())));
        self.models.insert(key, model.clone());
        model
    }

    /// Spawns a model's meshes and particle systems under `root`, painted
    /// as `paint` says, animations `offset` seconds in.
    pub(crate) fn spawn_meshes(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        root: Entity,
        model: Model,
        paint: Paint,
        offset: f32,
    ) {
        // A rig's nodes, for particle systems that hang from them.
        let rigged = match model.meshes {
            Meshes::Parts(parts) => {
                self.spawn_parts(commands, assets, root, parts, paint, offset);
                None
            }
            Meshes::Rig(rig) => {
                let materials = rig
                    .parts()
                    .map(|p| self.own_paint(assets, p, paint))
                    .collect();
                let joints = rig.spawn(commands, root, offset, materials);
                Some((rig, joints))
            }
        };
        let node = |i| {
            let (rig, joints) = rigged.as_ref()?;
            rig.joint(i).map(|j| joints[j])
        };
        particles::spawn(commands, &model.particles, root, node, offset);
    }

    /// Spawns a model's meshes that stand as modelled under `root`,
    /// painted as `paint` says, animations `offset` seconds in.
    fn spawn_parts(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        root: Entity,
        parts: Vec<Part>,
        paint: Paint,
        offset: f32,
    ) {
        let materials: Vec<_> = parts
            .iter()
            .map(|p| self.own_paint(assets, p, paint))
            .collect();
        commands.entity(root).with_children(|parent| {
            for (part, material) in parts.into_iter().zip(materials) {
                let mut child = parent.spawn_empty();
                part.draw(&mut child, &material);
                if let Some(animation) = part.animation {
                    child.insert((
                        animation.transform(offset, None),
                        Animated::new(animation, offset, material),
                    ));
                }
            }
        });
    }

    /// The colour things of the player `owner` are drawn in: the default
    /// for no owner, or one the match doesn't have.
    pub fn colour_of(&self, owner: Option<u32>) -> [f32; 3] {
        let colour = owner.and_then(|o| self.colours.get(&o));
        colour.copied().unwrap_or(self.default_colour)
    }

    /// How a model of the player `owner`'s is painted on the map.
    fn owners_paint(&self, owner: Option<u32>) -> Paint {
        Paint {
            colour: Some(self.colour_of(owner)),
        }
    }

    /// `material`, a team-coloured copy, painted in `colour` instead;
    /// `None` for one this didn't paint.
    fn repainted(
        &mut self,
        materials: &mut Assets<TeamMaterial>,
        material: &Handle<TeamMaterial>,
        colour: [f32; 3],
    ) -> Option<Handle<TeamMaterial>> {
        let plain = self.unpainted.get(&material.id())?.clone();
        let key = (plain.id(), colour.map(f32::to_bits));
        if let Some(painted) = self.painted.get(&key) {
            return Some(painted.clone());
        }
        let mut copy = materials.get(material)?.clone();
        copy.extension.colour = colour_vec(colour);
        let painted = materials.add(copy);
        self.painted.insert(key, painted.clone());
        self.unpainted.insert(painted.id(), plain);
        Some(painted)
    }

    /// A part's material as [`Self::paint`] gives it, copied if the part's
    /// animation changes it.
    fn own_paint(&mut self, assets: &mut ModelAssets, part: &Part, paint: Paint) -> PartMaterial {
        let material = self.paint(assets, part, paint.colour);
        match part.paints() {
            true => assets.materials.copy(&material),
            false => material,
        }
    }

    /// A part's material, painted in `colour` if the part takes its owner's.
    fn paint(
        &mut self,
        assets: &mut ModelAssets,
        part: &Part,
        colour: Option<[f32; 3]>,
    ) -> PartMaterial {
        let (PartMaterial::Lit(h), true, Some(colour)) = (&part.material, part.team, colour) else {
            return part.material.clone();
        };
        let materials = &mut assets.materials;
        match self.team_painted(materials.team, materials.lit, h, colour) {
            Some(painted) => PartMaterial::Team(painted),
            None => part.material.clone(),
        }
    }

    /// The standard material `h` painted in `colour` where its texture is
    /// see-through, shared by all painted alike; `None` for one that
    /// can't be.
    fn team_painted(
        &mut self,
        team: &mut Assets<TeamMaterial>,
        lit: &Assets<LitMaterial>,
        h: &Handle<LitMaterial>,
        colour: [f32; 3],
    ) -> Option<Handle<TeamMaterial>> {
        let key = (h.id(), colour.map(f32::to_bits));
        if let Some(painted) = self.painted.get(&key) {
            return Some(painted.clone());
        }
        // Masked texels would be cut out before the colour shows.
        let base = (lit.get(h)).filter(|m| m.base.alpha_mode == AlphaMode::Opaque)?;
        let painted = team.add(TeamMaterial {
            base: base.base.clone(),
            extension: Team::new(colour, base.extension.ambient.truncate()),
        });
        self.painted.insert(key, painted.clone());
        self.unpainted.insert(painted.id(), h.clone());
        Some(painted)
    }

    /// The model at `path`, its textures found as `view` finds them,
    /// loaded to play what `plays` picks.
    pub(crate) fn model(
        &mut self,
        assets: &mut ModelAssets,
        path: &str,
        view: &View,
        plays: Plays,
    ) -> Option<Model> {
        let once = plays.once_in(view);
        let looks = plays.looks(view);
        // Each look's clips under its name, so they can't be taken for
        // another's.
        let in_looks = looks.iter().flat_map(|(look, l)| {
            let clips = (l
                .idle
                .into_iter()
                .chain(l.idles.iter().copied())
                .chain(l.moving.iter().copied())
                .chain(l.once.iter().copied()))
            .map(clip_key);
            std::iter::once(format!("look {look}")).chain(clips)
        });
        let moving = plays.moving_in(view);
        let idles = plays.other_idles(&view.animations, plays.idle);
        let own = (plays
            .idle
            .into_iter()
            .chain(idles)
            .chain(moving)
            .chain(once))
        .map(clip_key);
        let key = ModelKey::playing(path, own.chain(in_looks), view);
        if let Some(model) = self.models.get(&key) {
            return model.clone();
        }
        let model = self.parse(path).and_then(|nif| {
            let clips = self.clips(view, plays);
            self.build(assets, &nif, path, view, clips)
        });
        self.models.insert(key, model.clone());
        model
    }

    /// The clips a rig plays, as `plays` picks them from `view`; `None`
    /// without an idle clip that can be read.
    fn clips(&mut self, view: &View, plays: Plays) -> Option<Clips> {
        let own = LookPlays {
            idle: plays.idle,
            idles: plays.other_idles(&view.animations, plays.idle),
            moving: plays.moving_in(view),
            once: plays.once_in(view).collect(),
        };
        let mut clips = self.look_clips(&own)?;
        clips.looks = (plays.looks(view).into_iter())
            .filter_map(|(look, l)| Some((look.to_string(), self.look_clips(&l)?)))
            .collect();
        Some(clips)
    }

    /// The clips of what a model plays in one look; `None` without an
    /// idle clip that can be read.
    fn look_clips(&mut self, plays: &LookPlays) -> Option<Clips> {
        let idle = plays.idle?;
        let mut clips = Clips {
            idle: Some((self.clip(&idle.kf)?, idle.length)),
            ..Clips::default()
        };
        clips.idles = (plays.idles.iter())
            .filter_map(|a| Some((a.ids.clone(), self.clip(&a.kf)?, a.length)))
            .collect();
        clips.moving = (plays.moving.iter())
            .filter_map(|a| Some((self.clip(&a.kf)?, a.walk_distance?)))
            .collect();
        for a in &plays.once {
            let Some(kf) = self.clip(&a.kf) else {
                continue;
            };
            match a.kind {
                AnimationKind::Die => clips.deaths.push((a.ids.clone(), kf, a.length)),
                _ => clips.abilities.push((a.ids.clone(), kf, a.length)),
            }
        }
        Some(clips)
    }

    /// A model from its file, as a rig playing `clips` if it has them and
    /// they animate any of its nodes, else standing as modelled.
    fn build(
        &mut self,
        assets: &mut ModelAssets,
        nif: &Nif,
        path: &str,
        view: &View,
        clips: Option<Clips>,
    ) -> Option<Model> {
        let nodes = Nodes::new(nif);
        let selection = selection_box(nif, &nodes.frames);
        let mut loader = self.loader(assets, nif, path, view);
        let particles = loader.particles(&nodes.frames);
        // A model that plays nothing still needs a rig to turn its
        // billboards or turrets.
        let turned = nodes.has_any(&view.turrets);
        let clips = (clips.or_else(|| (turned || nodes.face_camera()).then(Clips::default)))
            .map(|clips| Clips { turned, ..clips });
        if let Some(clips) = clips {
            let meshes = loader.rig_meshes(&nodes);
            if let Some(rig) = nodes.rig(nif, meshes, &clips, assets) {
                return Some(Model {
                    meshes: Meshes::Rig(Arc::new(rig)),
                    particles,
                    selection,
                });
            }
        }
        // Skinned shapes are drawn in the pose they were modelled in.
        let mut loader = self.loader(assets, nif, path, view);
        let parts = loader.scene_parts(nif.shapes(), true);
        (!parts.is_empty() || !particles.is_empty()).then_some(Model {
            meshes: Meshes::Parts(parts),
            particles,
            selection,
        })
    }

    /// What builds the parts of the model file `nif`, at `path`, with its
    /// textures found as `view` finds them.
    fn loader<'a, 'w>(
        &'a mut self,
        assets: &'a mut ModelAssets<'w>,
        nif: &'a Nif,
        path: &'a str,
        view: &'a View,
    ) -> Loader<'a, 'w> {
        Loader {
            game: &self.game,
            assets,
            textures: &mut self.textures,
            subfolder: self.subfolder.as_deref(),
            pickable: self.pickable,
            nif,
            path,
            view,
        }
    }
}

/// An animation as a rig plays it: templates sharing a `.kf` can time it
/// differently or know it by other ids.
fn clip_key(a: &tgdata::Animation) -> String {
    let walk = a.walk_distance.map(f32::to_bits);
    format!(
        "{:?} {} {} {} {walk:?}",
        a.kind,
        a.ids,
        a.kf,
        a.length.to_bits()
    )
}

/// What a model is loaded once for: the same file is another model when
/// it plays other clips or finds its textures elsewhere.
#[derive(PartialEq, Eq, Hash)]
struct ModelKey {
    path: String,
    /// The clips it plays, by [`clip_key`], or none if it plays its own
    /// nodes' animation.
    clips: Option<Vec<String>>,
    /// The nodes it's turned at.
    turrets: Vec<Id>,
    lookup: Lookup,
}

impl ModelKey {
    /// The model at `path` playing its own nodes' animation, its textures
    /// found as `view` finds them.
    fn own(path: &str, view: &View) -> ModelKey {
        ModelKey {
            path: path.to_string(),
            clips: None,
            turrets: Vec::new(),
            lookup: Lookup::of(path, view),
        }
    }

    /// The model at `path` playing `clips`, its textures found as `view`
    /// finds them.
    fn playing(path: &str, clips: impl IntoIterator<Item = String>, view: &View) -> ModelKey {
        ModelKey {
            path: path.to_string(),
            clips: Some(clips.into_iter().collect()),
            turrets: view.turrets.clone(),
            lookup: Lookup::of(path, view),
        }
    }
}

/// Where a view finds a model's textures.
#[derive(PartialEq, Eq, Hash, Debug)]
struct Lookup {
    dirs: Vec<String>,
    renames: Option<Vec<(String, String)>>,
}

impl Lookup {
    /// Where `view` finds the textures of the model at `path`.
    fn of(path: &str, view: &View) -> Lookup {
        Lookup {
            dirs: view.texture_dirs.clone(),
            renames: view.texture_renames.get(path).cloned(),
        }
    }
}

/// [`GroundSize`]'s size: twice the view's `ground_size` on each axis it
/// sets, or else twice the model's foot reach `foot` there.
fn ground_size(set: Option<[f32; 2]>, foot: [f32; 2]) -> Vec2 {
    let [across, along] = set.unwrap_or_default();
    let either = |set: f32, reach: f32| 2.0 * if set == 0.0 { reach } else { set };
    Vec2::new(either(across, foot[0]), either(along, foot[1]))
}

/// The size of the hidden box a model marks its selectable extent with:
/// width across its -y facing and length along it.
fn selection_box(nif: &Nif, frames: &Frames) -> Option<Vec2> {
    let (at, shape) = nif.objects.iter().enumerate().find_map(|(i, o)| match o {
        Object::Shape(s) if s.av.name.eq_ignore_ascii_case("SelectionBox") => Some((i, s)),
        _ => None,
    })?;
    let g = nif.get_as::<nif::Geometry>(shape.data)?;
    // Where the nodes above it put it, which may turn it.
    let placed = frames.0.get(&at).map_or(shape.av.transform, |a| a.model);
    let (mut min, mut max) = (Vec2::MAX, Vec2::MIN);
    for &p in &g.positions {
        let [x, y, _] = placed.apply(p);
        (min, max) = (min.min(Vec2::new(x, y)), max.max(Vec2::new(x, y)));
    }
    let size = max - min;
    (size.min_element() > 0.0).then_some(size)
}

/// The first controller of `kind` in the chain starting at `first`.
pub(crate) fn controller(nif: &Nif, first: nif::Ref, kind: ControllerKind) -> Option<&Controller> {
    controllers(nif, first).find(|c| c.kind == kind)
}

/// The controllers in the chain starting at `first`, those switched off in
/// the file too ([models](../../../docs/spec/models.toml#switched-off-animation-plays)).
pub(crate) fn controllers(nif: &Nif, first: nif::Ref) -> impl Iterator<Item = &Controller> {
    nif.chain(first)
}

/// The keyframes moving the shape at the end of `path`, on it or any
/// object above it, from the root down, and the transform from the last of
/// them down to the shape; `None` if nothing on the path is animated. The
/// first object's own transform is left out unless `root_placed`.
pub(crate) fn motion(
    nif: &Nif,
    path: &[usize],
    root_placed: bool,
) -> Option<(Vec<Moved>, nif::Transform)> {
    let scene = |i: usize| nif.get(Some(i)).and_then(Object::scene);
    let transform = |i: usize| match path.first() {
        Some(&root) if i == root && !root_placed => Some(nif::Transform::IDENTITY),
        _ => scene(i).map(|av| av.transform),
    };
    let chain = |range: &[usize]| {
        range
            .iter()
            .filter_map(|&i| transform(i))
            .fold(nif::Transform::IDENTITY, |t, av| t.then(&av))
    };
    let mut moved = Vec::new();
    // The first object below the last animated one.
    let mut from = 0;
    for (at, &i) in path.iter().enumerate() {
        let keyed = scene(i)
            .and_then(|av| controller(nif, av.controller, ControllerKind::Keyframe))
            .and_then(|c| Some((c, nif.get_as::<Keyframes>(c.data)?, transform(i)?)));
        let Some((controller, keys, base)) = keyed else {
            continue;
        };
        moved.push(Moved {
            above: chain(&path[from..at]),
            controller: controller.clone(),
            keys: keys.clone(),
            base,
        });
        from = at + 1;
    }
    (!moved.is_empty()).then(|| (moved, chain(&path[from..])))
}

/// Bevy asset stores the models are added to.
pub struct ModelAssets<'a> {
    pub meshes: &'a mut Assets<Mesh>,
    pub materials: PartMaterials<'a>,
    pub images: &'a mut Assets<Image>,
    pub skins: &'a mut Assets<SkinnedMeshInverseBindposes>,
    pub particles: &'a mut particles::TextureArray,
}

/// The move animations of `list`, in its order.
fn moving_in(list: &[tgdata::Animation]) -> impl Iterator<Item = &tgdata::Animation> {
    list.iter().filter(|a| a.kind == AnimationKind::Move)
}

/// Whether an animation is one units play once when told to: using an
/// ability, fidgeting or dying.
fn once(a: &tgdata::Animation) -> bool {
    matches!(
        a.kind,
        AnimationKind::Ability | AnimationKind::Fidget | AnimationKind::Die
    )
}

/// The idle animation a view's models play: the one named `idle`, else the
/// first of its kind.
pub(crate) fn idle(view: &View) -> Option<&tgdata::Animation> {
    idle_in(&view.animations)
}

/// The idle animation of `list`: the one named `idle`, else the first of
/// its kind.
fn idle_in(list: &[tgdata::Animation]) -> Option<&tgdata::Animation> {
    let mut idles = list.iter().filter(|a| a.kind == AnimationKind::Idle);
    idles
        .clone()
        .find(|a| a.ids.eq_ignore_ascii_case("idle"))
        .or_else(|| idles.next())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    #[derive(Resource)]
    struct Drawn(Models);

    impl std::ops::Deref for Drawn {
        type Target = Models;
        fn deref(&self) -> &Models {
            &self.0
        }
    }

    impl std::ops::DerefMut for Drawn {
        fn deref_mut(&mut self) -> &mut Models {
            &mut self.0
        }
    }

    /// Models of game data with nothing in it.
    fn models() -> Models {
        let dir = std::env::temp_dir().join(format!("tgrender-models-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Data.rwd"), b"").unwrap();
        let game = Arc::new(GameData::open(&dir).unwrap());
        Models::new(game, CompressedImageFormats::NONE, &[], false, "")
    }

    #[test]
    fn what_has_no_owner_is_white() {
        let mut models = models();
        models.set_colour(1, [0.0, 0.3, 1.0]);
        assert_eq!(models.colour_of(Some(1)), [0.0, 0.3, 1.0]);
        assert_eq!(models.colour_of(Some(2)), [1.0; 3]);
        assert_eq!(models.colour_of(None), [1.0; 3]);
    }

    #[test]
    fn a_new_owner_repaints_its_parts_at_once() {
        let (white, blue) = ([1.0; 3], [0.0, 0.3, 1.0]);
        let mut world = World::new();
        let mut models = models();
        let mut lit = Assets::<LitMaterial>::default();
        let mut team = Assets::<TeamMaterial>::default();
        let plain = lit.add(LitMaterial {
            base: StandardMaterial::default(),
            extension: crate::lit::Lit::default(),
        });
        let mut paint = |c| (models.team_painted(&mut team, &lit, &plain, c)).unwrap();
        let (in_white, in_blue) = (paint(white), paint(blue));
        world.insert_resource(Drawn(models));
        world.insert_resource(team);
        let root = world.spawn(SideColour(white)).id();
        let part = (world.spawn((MeshMaterial3d(in_white.clone()), ChildOf(root)))).id();
        let tinted = world.spawn(ChildOf(root)).id();
        let copy = {
            let mut team = world.resource_mut::<Assets<TeamMaterial>>();
            let copy = team.get(&in_white).unwrap().clone();
            team.add(copy)
        };
        let marker =
            crate::team::Tinted(crate::team::Tint([0.5; 3]), in_white.clone(), copy.clone());
        world
            .entity_mut(tinted)
            .insert((MeshMaterial3d(copy.clone()), marker));
        let run = |world: &mut World| {
            world.run_system_once(recolour::<Drawn>).expect("runs");
        };
        let shown = |world: &World, e| {
            let h = &world.get::<MeshMaterial3d<TeamMaterial>>(e).unwrap().0;
            let team = world.resource::<Assets<TeamMaterial>>();
            (h.clone(), team.get(h).unwrap().extension.colour)
        };

        run(&mut world);
        assert_eq!(shown(&world, part).0, in_white);

        world.entity_mut(root).insert(SideColour(blue));
        run(&mut world);
        // Shares the material everything in that colour is painted in.
        assert_eq!(shown(&world, part).0, in_blue);
        // A tinted part keeps its copy, tinted from the new colour.
        let marker = world
            .get::<crate::team::Tinted<TeamMaterial>>(tinted)
            .unwrap();
        assert_eq!(marker.1, in_blue);
        assert_eq!(
            shown(&world, tinted),
            (copy, Vec4::new(0.0, 0.15, 0.5, 1.0))
        );
    }

    #[test]
    fn the_dead_hide_the_model_they_were_spawned_with() {
        type Roots = (
            Query<'static, 'static, &'static Children, With<Wreck>>,
            Query<'static, 'static, &'static mut Visibility, Without<Wreck>>,
        );
        let mut world = World::new();
        let wreck = Wreck { model: None };
        let root = world.spawn((Visibility::default(), wreck)).id();
        let part = world.spawn((Visibility::Inherited, ChildOf(root))).id();
        let hidden = |world: &mut World, dead: bool| {
            let mut state: bevy::ecs::system::SystemState<Roots> =
                bevy::ecs::system::SystemState::new(world);
            let (roots, mut visibilities) = state.get_mut(world).unwrap();
            hide_model(roots.single().unwrap(), dead, &mut visibilities);
            *world.get::<Visibility>(part).unwrap()
        };
        assert_eq!(hidden(&mut world, true), Visibility::Hidden);
        assert_eq!(hidden(&mut world, false), Visibility::Inherited);
    }

    fn linear(keys: &[(f32, f32)]) -> Keys<f32> {
        Keys {
            interpolation: nif::Interpolation::Linear,
            keys: keys
                .iter()
                .map(|&(time, value)| nif::Key {
                    time,
                    value,
                    tangents: None,
                })
                .collect(),
        }
    }

    #[test]
    fn only_parts_in_view_are_painted_and_from_their_own_time() {
        let mut world = World::new();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<GlowMaterial>>();
        world.init_resource::<Assets<TeamMaterial>>();
        let mut lit = Assets::<LitMaterial>::default();
        let mut material = || {
            let base = StandardMaterial::from_color(Color::WHITE);
            lit.add(LitMaterial {
                base,
                extension: crate::lit::Lit::default(),
            })
        };
        let (seen, unseen) = (material(), material());
        world.insert_resource(lit);
        let fade = Controller {
            kind: ControllerKind::Alpha,
            stop: 2.0,
            ..looping(TextureChange::Turn)
        };
        let animation = Arc::new(Animation {
            motion: Vec::new(),
            fade: Some((fade, linear(&[(0.0, 0.0), (2.0, 1.0)]))),
            texture: None,
        });
        for (h, view) in [
            (&seen, ViewVisibility::VISIBLE),
            (&unseen, ViewVisibility::HIDDEN),
        ] {
            let part = Animated::new(animation.clone(), 0.5, PartMaterial::Lit(h.clone()));
            world.spawn((part, view));
        }
        world.run_system_once(paint).expect("runs");
        let alpha = |world: &World, h: &Handle<LitMaterial>| {
            let lit = world.resource::<Assets<LitMaterial>>();
            lit.get(h).expect("material").base.base_color.alpha()
        };
        assert!((alpha(&world, &seen) - 0.25).abs() < 1e-6);
        assert_eq!(alpha(&world, &unseen), 1.0);
        // Come into view, it shows as it would have all along.
        let mut views = world.query::<&mut ViewVisibility>();
        for mut view in views.iter_mut(&mut world) {
            *view = ViewVisibility::VISIBLE;
        }
        world.run_system_once(paint).expect("runs");
        assert!((alpha(&world, &unseen) - 0.25).abs() < 1e-6);
    }

    fn looping(kind: TextureChange) -> Controller {
        Controller {
            kind: ControllerKind::Texture {
                slot: 0,
                change: kind,
            },
            next: None,
            flags: 8,
            frequency: 1.0,
            phase: 0.0,
            start: 0.0,
            stop: 4.0,
            target: None,
            data: None,
        }
    }

    #[test]
    fn an_effects_clock_counts_its_start_after_its_speed() {
        // Held at its first key before 0, so the clock reads as it is.
        let mut c = looping(TextureChange::Turn);
        (c.frequency, c.phase, c.start, c.stop) = (0.5, 7.0, -1000.0, 1000.0);
        c.set_cycle(nif::Cycle::Clamp);
        // Made at 300 s and played 4 s from rate × made: 0.5 × 304 − 300.
        assert_eq!(c.key_time(304.0, Some(-300.0)), -148.0);
        // At speed 1 it's the time since it was made, whenever that was.
        c.frequency = 1.0;
        assert_eq!(c.key_time(304.0, Some(-300.0)), 4.0);
        assert_eq!(c.key_time(4.0, None), 11.0, "its own phase otherwise");
    }

    #[test]
    fn a_models_length_is_its_latest_end_switched_off_or_not() {
        let mut slow = looping(TextureChange::Turn);
        (slow.flags, slow.frequency, slow.stop) = (0x5, 0.25, 1.333);
        let mut fast = looping(TextureChange::Turn);
        (fast.frequency, fast.stop) = (4.0, 1.0);
        let nif = Nif {
            objects: vec![Object::Controller(slow), Object::Controller(fast)],
            roots: Vec::new(),
            incomplete: None,
        };
        let timing = EffectTiming::of(&nif).unwrap();
        assert_eq!((timing.length, timing.loops), (1.333, true));
    }

    #[test]
    fn textures_turn_and_stretch_about_their_centre() {
        let turned = TexturePlacement {
            turn: std::f32::consts::PI,
            ..UNPLACED
        };
        let at = |p: &TexturePlacement, uv: [f32; 2]| {
            let v = uv_transform(p).transform_point2(Vec2::from(uv));
            [v.x, v.y].map(|c| (c * 1e4).round() / 1e4)
        };
        assert_eq!(at(&turned, [0.5, 0.5]), [0.5, 0.5]);
        assert_eq!(at(&turned, [0.0, 0.0]), [1.0, 1.0]);
        let stretched = TexturePlacement {
            scale: [2.0, 1.0],
            offset: [0.0, 0.25],
            ..UNPLACED
        };
        assert_eq!(at(&stretched, [0.5, 0.5]), [0.5, 0.75]);
        assert_eq!(at(&stretched, [1.0, 0.0]), [1.5, 0.25]);
    }

    #[test]
    fn texture_motion_changes_only_what_it_animates() {
        let rest = TexturePlacement {
            offset: [0.0, 1.0],
            turn: 0.5,
            ..UNPLACED
        };
        let motion = TextureMotion {
            rest,
            changes: vec![
                (
                    looping(TextureChange::OffsetV),
                    TextureChange::OffsetV,
                    linear(&[(0.0, 1.0), (4.0, -1.0)]),
                ),
                (
                    looping(TextureChange::ScaleU),
                    TextureChange::ScaleU,
                    linear(&[]),
                ),
            ],
        };
        let p = motion.at(1.0, None);
        assert_eq!(p.offset, [0.0, 0.5]);
        assert_eq!((p.turn, p.scale), (0.5, [1.0, 1.0]));
        assert_eq!(motion.at(5.0, None).offset, [0.0, 0.5]);
    }

    fn scene(name: &str, controller: nif::Ref, transform: nif::Transform) -> nif::SceneObject {
        nif::SceneObject {
            name: name.into(),
            extra_data: Vec::new(),
            controller,
            flags: 0,
            transform,
            properties: Vec::new(),
        }
    }

    fn node(av: nif::SceneObject, children: Vec<nif::Ref>) -> Object {
        Object::Node(nif::Node {
            av,
            children,
            billboard: None,
        })
    }

    fn moved_to(at: [f32; 3]) -> nif::Transform {
        nif::Transform {
            translation: at,
            ..nif::Transform::IDENTITY
        }
    }

    /// Keyframes holding an object at `at`, and the controller playing
    /// them from the object at `data`.
    fn held(at: [f32; 3], data: usize) -> [Object; 2] {
        let keys = Keys {
            interpolation: nif::Interpolation::Linear,
            keys: vec![nif::Key {
                time: 0.0,
                value: at,
                tangents: None,
            }],
        };
        [
            Object::Controller(Controller {
                kind: ControllerKind::Keyframe,
                data: Some(data),
                ..looping(TextureChange::OffsetU)
            }),
            Object::Keyframes(Keyframes {
                translation: keys,
                ..Default::default()
            }),
        ]
    }

    #[test]
    fn every_animated_object_above_a_mesh_moves_it() {
        // A mesh under an arm that its keys lift by 1, itself under a body
        // moved 5 along x that its keys move to 2 along x instead.
        let [body_c, body_k] = held([2.0, 0.0, 0.0], 5);
        let [arm_c, arm_k] = held([0.0, 0.0, 1.0], 7);
        let nif = Nif {
            objects: vec![
                node(
                    scene("root", None, moved_to([0.0, 9.0, 0.0])),
                    vec![Some(1)],
                ),
                node(
                    scene("body", Some(4), moved_to([5.0, 0.0, 0.0])),
                    vec![Some(2)],
                ),
                node(
                    scene("arm", Some(6), nif::Transform::IDENTITY),
                    vec![Some(3)],
                ),
                Object::Shape(nif::Shape {
                    av: scene("mesh", None, moved_to([0.0, 0.5, 0.0])),
                    data: None,
                    skin: None,
                }),
                body_c,
                body_k,
                arm_c,
                arm_k,
            ],
            roots: vec![Some(0)],
            incomplete: None,
        };
        let (motion, below) = motion(&nif, &[0, 1, 2, 3], true).expect("animated");
        assert_eq!(motion.len(), 2);
        assert_eq!(below.translation, [0.0, 0.5, 0.0]);
        let animation = Animation {
            motion,
            fade: None,
            texture: None,
        };
        let at = animation.transform(0.0, None).translation;
        assert!(at.abs_diff_eq(world(2.0, 9.0, 1.0), 1e-5), "{at}");
        // Unanimated, nothing moves it.
        assert!(super::motion(&nif, &[0], true).is_none());
    }

    #[test]
    fn a_ground_size_is_the_views_or_twice_the_foots_reach() {
        assert_eq!(ground_size(None, [1.32, 7.79]), Vec2::new(2.64, 15.58));
        assert_eq!(
            ground_size(Some([4.0, 0.0]), [1.0, 2.0]),
            Vec2::new(8.0, 4.0)
        );
        assert_eq!(
            ground_size(Some([4.0, 6.5]), [1.0, 2.0]),
            Vec2::new(8.0, 13.0)
        );
    }

    #[test]
    fn selection_boxes_turn_with_the_nodes_above_them() {
        // A box 4 wide and 2 long under a node turned a quarter turn.
        let turned = nif::Transform {
            rotation: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            ..nif::Transform::IDENTITY
        };
        let mut hidden = scene("SelectionBox", None, nif::Transform::IDENTITY);
        hidden.flags = 1;
        let nif = Nif {
            objects: vec![
                node(scene("root", None, turned), vec![Some(1)]),
                Object::Shape(nif::Shape {
                    av: hidden,
                    data: Some(2),
                    skin: None,
                }),
                Object::Geometry(nif::Geometry {
                    positions: vec![[-2.0, -1.0, 0.0], [2.0, 1.0, 0.0]],
                    ..Default::default()
                }),
            ],
            roots: vec![Some(0)],
            incomplete: None,
        };
        let size = selection_box(&nif, &Nodes::new(&nif).frames).expect("a box");
        assert!(size.abs_diff_eq(Vec2::new(2.0, 4.0), 1e-5), "{size}");
    }

    #[test]
    fn models_playing_their_own_animation_are_kept_apart_from_those_playing_none() {
        let view = View::of_models(Vec::new(), Vec::new());
        let own = ModelKey::own("Flag.nif", &view);
        assert!(own != ModelKey::playing("Flag.nif", [], &view));
        assert!(own == ModelKey::own("Flag.nif", &view));
        // One with a turret is a rig, where another's use of it needn't be.
        let armed = View {
            turrets: vec![Id::from("Turret")],
            ..view.clone()
        };
        let still = |view| ModelKey::playing("Flag.nif", [], view);
        assert!(still(&armed) != still(&view));
    }

    #[test]
    fn models_are_kept_apart_by_where_their_textures_are() {
        let view = |dirs: &[&str]| {
            View::of_models(Vec::new(), dirs.iter().map(|d| d.to_string()).collect())
        };
        let (unit, organization) = (view(&["Shared/SharedTextures"]), view(&[]));
        assert_ne!(
            Lookup::of("Tank.nif", &unit),
            Lookup::of("Tank.nif", &organization)
        );
        assert_eq!(
            Lookup::of("Tank.nif", &unit),
            Lookup::of("Tank.nif", &unit.clone())
        );
        let mut renamed = unit.clone();
        let renames = vec![("Base".to_string(), "Snow".to_string())];
        renamed.texture_renames.insert("Tank.nif".into(), renames);
        assert_ne!(
            Lookup::of("Tank.nif", &unit),
            Lookup::of("Tank.nif", &renamed)
        );
        assert_eq!(
            Lookup::of("Truck.nif", &unit),
            Lookup::of("Truck.nif", &renamed)
        );
    }

    fn ground(height: impl Fn(f32, f32) -> f32) -> Ground {
        let side = 9;
        let heights = (0..side * side)
            .map(|i| height((i % side) as f32 * 2.0, (i / side) as f32 * 2.0))
            .collect();
        Ground::from_heights(heights)
    }

    const TANK: Shape = Shape::Rect {
        width: 1.5,
        height: 2.5,
    };

    #[test]
    fn conforming_on_the_flat_turns_like_upright() {
        let flat = ground(|_, _| 3.0);
        for facing in [[0.0, -1.0], [1.0, 0.0], [0.6, 0.8]] {
            let upright = pose(&flat, [8.0, 8.0], facing, None, Footing::Ground);
            let conform = pose(&flat, [8.0, 8.0], facing, Some(TANK), Footing::Ground);
            assert!(upright.0.abs_diff_eq(conform.0, 1e-5));
            assert!(upright.1.abs_diff_eq(conform.1, 1e-5), "{facing:?}");
        }
    }

    #[test]
    fn climbing_points_the_nose_up_the_slope() {
        let slope = ground(|_, y| y * 0.5);
        let (_, rotation) = pose(&slope, [8.0, 8.0], [0.0, 1.0], Some(TANK), Footing::Ground);
        // The model's -y is its front, which is Bevy's +z.
        let nose = rotation * Vec3::Z;
        let ahead = world(0.0, 1.0, 0.5).normalize();
        assert!(nose.abs_diff_eq(ahead, 1e-5), "{nose}");
    }
}
