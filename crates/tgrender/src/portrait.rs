//! The picture of what's selected: a face seen through the camera its
//! model holds, or a thing's whole model fitted to the picture, drawn to an
//! image of its own, apart from the map.

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ClearColorConfig, RenderTarget};
use bevy::light::AmbientLight;
use bevy::prelude::*;
use nif::Nif;
use tgdata::{AnimationKind, Id};

use crate::Playing;
use crate::light::light_unit;
use crate::models::{ModelAssets, ModelClock, Models, Plays, idle, root};
use crate::particles::Frames;
use crate::shot;
use crate::space::{bevy_transform, column, world};

/// The layer sitters are drawn in, which the map's camera and lights
/// leave alone; a stage [apart](Stage::apart) has the one after.
const LAYER: usize = 1;

/// Where sitters stand, well under any map, so that nothing of theirs that
/// misses the layer shows over one.
const AT: Vec3 = Vec3::new(0.0, -5000.0, 0.0);

/// The name of the camera a face's model holds.
const CAMERA: &str = "PortraitCamera";

/// A fitted model's picture: how many times as wide as it's high, and how
/// far across it the eye sees, as the game's camera on the map does.
pub const FIT_ASPECT: f32 = 4.0 / 3.0;
const FIT_ACROSS: f32 = 15.0;
/// The way a fitted model is seen from, in model space: ahead of it, to
/// one side and above.
const FIT_FROM: [f32; 3] = [1.0, -1.0, 1.0];

/// What a portrait shows.
#[derive(Clone, PartialEq, Debug)]
pub enum Sitter {
    /// A face, by its portrait's id.
    Face(Id),
    /// A template's own model, whole, in its owner's colour.
    Model {
        template: String,
        owner: Option<u32>,
    },
}

/// Where the portrait's sitter is drawn, and the images it's drawn to.
#[derive(Resource)]
pub struct Stage {
    /// A face's picture: square, as its model's camera sees, to be shown
    /// stretched over wherever it goes.
    face: Handle<Image>,
    /// A fitted model's picture, [`FIT_ASPECT`] times as wide as high.
    fitted: Handle<Image>,
    camera: Entity,
    /// The layer its sitter, camera and light are in.
    layer: usize,
    /// What shines on the sitter, from the first to sit.
    light: Option<Entity>,
    /// The map's sun as it shows now, its diffuse and ambient colours.
    sun: [[f32; 3]; 2],
    /// Whether the sitter is lit by [`Stage::sun`] rather than the stage's
    /// own white light.
    sunlit: bool,
    /// Who's on it, and the root of their model.
    sitter: Option<(Sitter, Entity)>,
    /// How many have sat, so that no two fidget alike.
    sat: u32,
}

/// How a sitter is seen: from where, and how wide.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    /// The eye, from the model's origin.
    transform: Transform,
    /// The angle from the bottom of the picture to its top.
    fov: f32,
    near: f32,
    far: f32,
}

impl Stage {
    /// A stage whose pictures are `width` pixels across, with nobody on
    /// it. Its [`Stage::camera`] lasts until it's despawned.
    pub fn new(commands: &mut Commands, images: &mut Assets<Image>, width: u32) -> Stage {
        Stage::on_layer(commands, images, width, LAYER)
    }

    /// A stage like [`Stage::new`]'s that neither sees nor is seen by the
    /// one that makes, for a second portrait on screen at once.
    pub fn apart(commands: &mut Commands, images: &mut Assets<Image>, width: u32) -> Stage {
        Stage::on_layer(commands, images, width, LAYER + 1)
    }

    fn on_layer(
        commands: &mut Commands,
        images: &mut Assets<Image>,
        width: u32,
        layer: usize,
    ) -> Stage {
        let high = (width as f32 / FIT_ASPECT).round() as u32;
        let face = images.add(shot::target(UVec2::splat(width)));
        let fitted = images.add(shot::target(UVec2::new(width, high)));
        let camera = commands
            .spawn((
                crate::stored::world_camera(),
                Camera {
                    // Before the map's, so the picture is ready for the
                    // interface drawn over that.
                    order: -1,
                    is_active: false,
                    clear_color: ClearColorConfig::Custom(Color::BLACK),
                    ..default()
                },
                RenderTarget::from(face.clone()),
                RenderLayers::layer(layer),
            ))
            .id();
        Stage {
            face,
            fitted,
            camera,
            layer,
            light: None,
            sun: [[1.0; 3]; 2],
            sunlit: false,
            sitter: None,
            sat: 0,
        }
    }

    /// Takes the map's sun as it shows now, its `diffuse` and `ambient`
    /// colours undimmed, for faces to be lit by.
    pub fn sun(&mut self, commands: &mut Commands, diffuse: [f32; 3], ambient: [f32; 3]) {
        self.sun = [diffuse, ambient];
        if self.sunlit {
            self.shine(commands);
        }
    }

    /// Lights the sitter: a face by the map's sun, as skinned units on the
    /// map are, and a fitted model by the stage's own white light.
    ///
    /// The light falls on everything the camera sees, so a face's few
    /// unskinned shapes take the sun too, and a fitted model's skinned
    /// ones the white light; see `portrait-lighting` in `docs/divergences.toml`.
    fn shine(&self, commands: &mut Commands) {
        let Some(light) = self.light else { return };
        let [diffuse, ambient] = match self.sunlit {
            true => self.sun,
            false => [[1.0; 3]; 2],
        };
        commands.entity(light).insert(DirectionalLight {
            illuminance: std::f32::consts::PI * light_unit(),
            color: crate::stored::rgb(diffuse),
            ..default()
        });
        // See [`crate::light::color_lights`].
        commands.entity(self.camera).insert(AmbientLight {
            color: crate::stored::rgb(ambient),
            brightness: light_unit(),
            ..default()
        });
    }

    /// The image the sitter is drawn to, and whether it's a fitted model's
    /// picture, which keeps its shape, rather than a face's, which
    /// stretches; `None` with nobody on the stage.
    pub fn picture(&self) -> Option<(Handle<Image>, bool)> {
        Some(self.picture_of(self.sitter()?))
    }

    /// The image `sitter` is drawn to, and whether it keeps its shape.
    fn picture_of(&self, sitter: &Sitter) -> (Handle<Image>, bool) {
        match sitter {
            Sitter::Face(_) => (self.face.clone(), false),
            Sitter::Model { .. } => (self.fitted.clone(), true),
        }
    }

    pub fn camera(&self) -> Entity {
        self.camera
    }

    /// Who's on it.
    pub fn sitter(&self) -> Option<&Sitter> {
        self.sitter.as_ref().map(|(sitter, _)| sitter)
    }

    /// What it has spawned besides its camera: the model of whoever's on
    /// it and its light.
    pub fn spawned(&self) -> impl Iterator<Item = Entity> {
        let root = self.sitter.as_ref().map(|(_, root)| *root);
        root.into_iter().chain(self.light)
    }

    /// Takes whoever's on it off.
    pub fn clear(&mut self, commands: &mut Commands) {
        if let Some((_, root)) = self.sitter.take() {
            commands.entity(root).despawn();
            commands
                .entity(self.camera)
                .entry::<Camera>()
                .and_modify(|mut c| c.is_active = false);
        }
    }
}

/// A sitter's root: everything under it is drawn in its stage's layer.
#[derive(Component)]
pub struct Sitting(usize);

/// A sitter's root, named `name`, drawn in `layer`; it plays on the wall
/// clock, so carries on while the game is paused
/// ([object display](../../../docs/spec/object-display.toml#real-time-update)).
fn sitter(name: impl Into<String>, layer: usize) -> impl Bundle {
    (
        root(name, Transform::from_translation(AT)),
        Sitting(layer),
        ModelClock {
            real: true,
            ..default()
        },
    )
}

/// Breaks a face's idling up with its fidgets.
#[derive(Component)]
pub struct Fidgets {
    /// What it can play, by their animations' ids.
    ids: Vec<String>,
    /// How many times it idles between them: at least the first, and
    /// fewer than the second.
    idle_loops: [u32; 2],
    /// Seconds of idling left before the next.
    left: f32,
    /// What picks the next and how long till it.
    seed: u32,
}

impl Fidgets {
    fn roll(&mut self) -> u32 {
        // Xorshift: any run of numbers that looks unplanned does.
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed
    }

    /// How many idle loops come before the next fidget.
    fn loops(&mut self) -> u32 {
        let [least, under] = self.idle_loops;
        match under > least {
            true => least + self.roll() % (under - least),
            false => least,
        }
    }
}

impl Models {
    /// The portrait a template's things show, by id, if it names one.
    pub fn portrait(&self, template: &str) -> Option<&Id> {
        self.view(template)?.portrait.as_ref()
    }

    /// Whether a template's things show their owner's faction's portrait
    /// rather than their own.
    pub fn shows_faction_portrait(&self, template: &str) -> bool {
        self.view(template).is_some_and(|v| v.faction_portrait)
    }

    /// Puts `sitter` on the stage in place of whoever was there, a face
    /// that's `greeting` playing first what it plays on being selected.
    /// The first to sit is lit from `sun`, the way the map's sun shines,
    /// and so are all after; see [`Stage::shine`] for the light's colour.
    /// False if it has no model that can be drawn, which leaves the stage
    /// empty.
    pub fn sit(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        stage: &mut Stage,
        sitter: &Sitter,
        greeting: bool,
        sun: Dir3,
    ) -> bool {
        stage.clear(commands);
        stage.sat = stage.sat.wrapping_add(1);
        stage.light.get_or_insert_with(|| {
            let shining = Transform::default().looking_to(sun, Vec3::Y);
            let layer = RenderLayers::layer(stage.layer);
            commands.spawn((shining, layer)).id()
        });
        stage.sunlit = matches!(sitter, Sitter::Face(_));
        stage.shine(commands);
        let placed = match sitter {
            Sitter::Face(id) => self.sit_face(commands, assets, stage, id, greeting),
            Sitter::Model { template, owner } => {
                self.sit_model(commands, assets, stage.layer, template, *owner)
            }
        };
        let Some((root, seen)) = placed else {
            return false;
        };
        let (image, _) = stage.picture_of(sitter);
        let mut eye = seen.transform;
        eye.translation += AT;
        commands.entity(stage.camera).insert((
            eye,
            RenderTarget::from(image),
            Projection::Perspective(PerspectiveProjection {
                fov: seen.fov,
                near: seen.near,
                far: seen.far,
                ..default()
            }),
        ));
        commands
            .entity(stage.camera)
            .entry::<Camera>()
            .and_modify(|mut c| c.is_active = true);
        stage.sitter = Some((sitter.clone(), root));
        true
    }

    /// Spawns a face, idling and fidgeting, seen by its model's camera.
    fn sit_face(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        stage: &mut Stage,
        id: &Id,
        greeting: bool,
    ) -> Option<(Entity, Seen)> {
        let portrait = self.portraits.get(id)?.clone();
        let path = portrait.view.models.first()?.clone();
        let seen = self.measures(&path)?.camera?;
        let view = &portrait.view;
        let plays = Plays {
            idle: idle(view),
            moves: false,
            once: |a| a.kind != AnimationKind::Idle,
        };
        let model = self.model(assets, &path, view, plays)?;
        let root = commands.spawn(sitter(path, stage.layer)).id();
        // Lit by the sun as on the map.
        self.spawn_meshes(commands, assets, root, model, None, 0.0);
        let of_kind = |kind: AnimationKind| -> Vec<String> {
            let animations = portrait.view.animations.iter();
            animations
                .filter(|a| a.kind == kind)
                .map(|a| a.ids.clone())
                .collect()
        };
        // Any number will do to start from, as long as sittings differ.
        let seed = stage.sat.wrapping_mul(0x9e37_79b9);
        let mut fidgets = Fidgets {
            ids: of_kind(AnimationKind::Fidget),
            idle_loops: portrait.idle_loops,
            left: f32::NAN,
            seed: seed | 1,
        };
        let greetings = of_kind(AnimationKind::Selected);
        if greeting && !greetings.is_empty() {
            let pick = fidgets.roll() as usize % greetings.len();
            commands.entity(root).insert(Greeting(Greeted {
                portrait: id.clone(),
                ids: greetings[pick].clone(),
            }));
        }
        if !fidgets.ids.is_empty() {
            commands.entity(root).insert(fidgets);
        }
        Some((root, seen))
    }

    /// Spawns a template's first model as its file has it, in its owner's
    /// colour, seen from far enough for all of it to fit the picture.
    fn sit_model(
        &mut self,
        commands: &mut Commands,
        assets: &mut ModelAssets,
        layer: usize,
        template: &str,
        owner: Option<u32>,
    ) -> Option<(Entity, Seen)> {
        let view = self.view(template)?.clone();
        let path = view.models.first()?.clone();
        let extent = self.measures(&path)?.extent?;
        let model = self.model(assets, &path, &view, Plays::unit(&view, false))?;
        let root = commands.spawn(sitter(path, layer)).id();
        let colour = self.colour_of(owner);
        self.spawn_meshes(commands, assets, root, model, Some(colour), 0.0);
        let reach = view.ground_reach.unwrap_or(extent.foot());
        Some((root, fitted(extent.height(), reach, extent.furthest)))
    }
}

/// The camera a face's model holds, which also frames banner plates, and
/// where it's placed in the model, `frames` being the model's; `None` if it
/// holds none.
pub(crate) fn camera<'a>(
    nif: &'a Nif,
    frames: &Frames,
) -> Option<(&'a nif::Camera, nif::Transform)> {
    let (at, camera) = nif.objects.iter().enumerate().find_map(|(i, o)| match o {
        nif::Object::Camera(c) if c.av.name.eq_ignore_ascii_case(CAMERA) => Some((i, c)),
        _ => None,
    })?;
    let placed = frames.placed(at, &camera.av);
    Some((camera, placed))
}

/// How the camera a face's model holds sees it; `None` if it holds none.
pub(crate) fn seen_by(nif: &Nif, frames: &Frames) -> Option<Seen> {
    let (camera, placed) = camera(nif, frames)?;
    Some(Seen {
        transform: eye(&placed),
        fov: camera.top.atan() - camera.bottom.atan(),
        near: camera.near,
        far: camera.far,
    })
}

/// Where a model's camera placed at `placed` in the model looks from, as a
/// Bevy camera: the model's looks along its own +x with its +y up.
fn eye(placed: &nif::Transform) -> Transform {
    let axis = |c| column(&placed.rotation, c);
    let rotation = Quat::from_mat3(&Mat3::from_cols(axis(2), axis(1), -axis(0)));
    Transform {
        rotation: rotation.normalize(),
        scale: Vec3::ONE,
        ..bevy_transform(placed)
    }
}

/// The view of a model `height` high whose foot reaches `reach` from its
/// origin: looking at the point half its height above its origin, from far
/// enough that the near edge of its foot sits on the picture's bottom edge.
/// `furthest` is how far from its origin any of it is.
fn fitted(height: f32, reach: f32, furthest: f32) -> Seen {
    let across = (FIT_ACROSS.to_radians() / 2.0).tan();
    let fov = 2.0 * (across / FIT_ASPECT).atan();
    let [x, y, z] = FIT_FROM;
    let from = world(x, y, z).normalize();
    let elevation = from.y.asin();
    let half = height / 2.0;
    // Half the picture's height as an angle, as the game reckons it.
    let below = (FIT_ACROSS * 0.375).to_radians();
    let to_foot = half.atan2(reach);
    let back = reach.hypot(half) * (std::f32::consts::PI - to_foot - below - elevation).sin()
        / below.sin();
    // A model with no size still needs somewhere to be seen from.
    let back = back.max(1.0);
    let middle = Vec3::Y * half;
    let transform = Transform::from_translation(middle + from * back).looking_at(middle, Vec3::Y);
    let around = furthest + half;
    Seen {
        transform,
        fov,
        near: (back - around).max(back * 0.01),
        far: back + around,
    }
}

/// Draws everything under a sitter in its stage's layer, as it's
/// spawned. Runs before what's visible is worked out.
pub fn layer(
    mut commands: Commands,
    sitters: Query<(Entity, &Sitting)>,
    children: Query<&Children>,
    layered: Query<(), With<RenderLayers>>,
) {
    for (root, &Sitting(layer)) in &sitters {
        for entity in children.iter_descendants(root) {
            if !layered.contains(entity) {
                commands.entity(entity).insert(RenderLayers::layer(layer));
            }
        }
    }
}

/// What a face plays once as it's put up.
#[derive(Component)]
pub struct Greeting(Greeted);

/// A face's greeting starting, for whatever plays with it, such as the
/// line its animation says.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct Greeted {
    /// The portrait's template.
    pub portrait: Id,
    /// The animation's.
    pub ids: String,
}

/// Has each face play its greeting as it's put up, and one of its fidgets
/// after idling a while.
pub fn fidget(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut greeted: Query<(Entity, &Greeting, &mut Playing)>,
    mut faces: Query<(&mut Fidgets, &mut Playing), Without<Greeting>>,
    mut greetings: MessageWriter<Greeted>,
) {
    // Tried once only: a greeting that can't play as the face is put up
    // isn't heard either, and isn't tried again.
    for (face, Greeting(greeting), mut playing) in &mut greeted {
        if playing.use_ability(&greeting.ids) {
            greetings.write(greeting.clone());
        }
        commands.entity(face).remove::<Greeting>();
    }
    for (mut fidgets, mut playing) in &mut faces {
        if playing.busy() {
            continue;
        }
        let length = playing.idle_length();
        if fidgets.left.is_nan() {
            fidgets.left = length * fidgets.loops() as f32;
        }
        fidgets.left -= time.delta_secs();
        if fidgets.left > 0.0 {
            continue;
        }
        let pick = fidgets.roll() as usize % fidgets.ids.len();
        playing.use_ability(&fidgets.ids[pick]);
        fidgets.left = length * fidgets.loops() as f32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glow::GlowMaterial;
    use crate::lit::LitMaterial;
    use crate::models::{Animated, Animation, PartMaterial, animate, pace};
    use crate::team::TeamMaterial;
    use bevy::ecs::system::RunSystemOnce;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn a_sitters_parts_play_on_while_the_game_is_paused() {
        let mut world = World::new();
        // The game's clock stands still while the wall clock moves on.
        world.init_resource::<Time>();
        let mut real = Time::<Real>::default();
        real.update_with_duration(Duration::ZERO);
        real.update_with_duration(Duration::from_millis(250));
        world.insert_resource(real);
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<LitMaterial>>();
        world.init_resource::<Assets<GlowMaterial>>();
        world.init_resource::<Assets<TeamMaterial>>();
        let root = world.spawn(sitter("face.nif", 1)).id();
        let animation = Arc::new(Animation::moved(Vec::new(), None));
        let material = PartMaterial::Lit(Handle::default());
        let part = world
            .spawn((
                Animated::new(animation, 0.0, material),
                Transform::default(),
                ChildOf(root),
            ))
            .id();
        world.run_system_once(pace).expect("runs");
        world.run_system_once(animate).expect("runs");
        let played = world.get::<Animated>(part).expect("animated").time();
        assert!((played - 0.25).abs() < 1e-6, "played {played}");
    }

    #[test]
    fn a_models_camera_looks_along_its_x_with_its_y_up() {
        // Ahead of the model, which faces -y, looking back at it.
        let placed = nif::Transform {
            translation: [0.0, -10.0, 2.0],
            rotation: [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            scale: 1.0,
        };
        let eye = eye(&placed);
        assert!(eye.translation.distance(world(0.0, -10.0, 2.0)) < 1e-5);
        assert!(eye.forward().distance(world(0.0, 1.0, 0.0)) < 1e-5);
        assert!(eye.up().distance(world(0.0, 0.0, 1.0)) < 1e-5);
        assert!(eye.right().distance(world(1.0, 0.0, 0.0)) < 1e-5);
    }

    #[test]
    fn a_fitted_model_stands_on_the_pictures_bottom_edge() {
        let (height, reach) = (4.0, 3.0);
        let seen = fitted(height, reach, 5.0);
        let eye = seen.transform;
        // From ahead, to one side and above, looking at half its height.
        let from = world(1.0, -1.0, 1.0).normalize();
        let middle = Vec3::Y * height / 2.0;
        assert!((eye.translation - middle).normalize().distance(from) < 1e-5);
        assert!(eye.forward().distance(-from) < 1e-5);
        // The nearest point of its foot is as far below the middle of the
        // picture as the game takes half its height to be.
        let level = Vec3::new(from.x, 0.0, from.z).normalize();
        let foot = level * reach - eye.translation;
        let below = foot.angle_between(*eye.forward());
        assert!((below - (FIT_ACROSS * 0.375).to_radians()).abs() < 1e-4);
        let back = eye.translation.distance(middle);
        assert!(seen.near < back - 5.0 && seen.far > back + 5.0);
    }

    #[test]
    fn fidgets_come_after_as_many_idle_loops_as_the_data_allows() {
        let mut fidgets = Fidgets {
            ids: vec!["fidget1".into()],
            idle_loops: [1, 3],
            left: 0.0,
            seed: 12345,
        };
        // Fewer than the most it names.
        let loops: Vec<u32> = (0..200).map(|_| fidgets.loops()).collect();
        assert!(loops.iter().all(|n| (1..=2).contains(n)));
        assert!((1..=2).all(|n| loops.contains(&n)));
        fidgets.idle_loops = [2, 2];
        assert_eq!(fidgets.loops(), 2);
    }
}
