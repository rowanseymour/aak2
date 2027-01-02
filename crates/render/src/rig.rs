//! Models whose nodes are spawned as entities, so that a `.kf` animation can
//! move them and skinned meshes bend with them: units, playing their idle
//! animation, or their moving one while they move, and once through an
//! attack or their death when told to.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::math::Affine3A;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::mesh::{Mesh, VertexAttributeValues};
use bevy::prelude::*;
use nif::{Billboard, Controller, ControllerKind, Keyframes, Keys, Nif, Object};

use crate::models::{Animated, ModelAssets, Pace, Part, PartMaterial, controllers};
use crate::particles::{Anchor, Frames};
use crate::space::{affine, bevy_transform, column, world};

/// A model's node tree, its meshes and the animations it plays.
pub struct Rig {
    /// Parents come before their children.
    nodes: Vec<RigNode>,
    /// Node indices by nif object index.
    index: HashMap<usize, usize>,
    meshes: Vec<RigMesh>,
    /// What it plays in its plain look.
    own: ClipSet,
    /// It plays the animation in its model's own file rather than clips.
    own_file: bool,
    /// What it plays in each look that has its own, by the look's ids.
    looks: Vec<(String, ClipSet)>,
    /// What it plays over the rest when told to, by the animation's ids.
    over: Vec<(String, Clip)>,
}

/// The animations a rig plays in one look.
struct ClipSet {
    idle: Clip,
    /// What it can idle with instead, by the animation's ids.
    idles: Vec<(String, Clip)>,
    /// Its move animations in the order its set lists them, each with its
    /// `walk_distance` and timed per play rather than per second.
    moving: Vec<(f32, Clip)>,
    /// What it plays once to use an ability, by the animation's ids.
    abilities: Vec<(String, Clip)>,
    /// Ways it can die, each held at its end, by the animation's ids.
    deaths: Vec<(String, Clip)>,
}

struct RigNode {
    name: String,
    parent: Option<usize>,
    rest: nif::Transform,
    /// It's turned square-on to the camera, whatever its file and
    /// animation turn it to.
    faces_camera: bool,
    /// It's turned about its parent's up axis towards the camera.
    turns_to_camera: bool,
}

struct RigMesh {
    part: Part,
    /// The node a rigid mesh is built relative to.
    node: Option<usize>,
    skin: Option<Skin>,
    /// Where a skinned mesh sits as modelled. Skinning places the vertices
    /// by their bones instead, so this only matters for culling.
    transform: Transform,
}

/// A mesh's hold on the nodes that bend it.
struct Skin {
    /// The node index of each of its bones.
    bones: Vec<usize>,
    poses: Handle<SkinnedMeshInverseBindposes>,
    /// Set where the mesh isn't drawn at its bones.
    apart: Option<Apart>,
}

/// How a skinned mesh is carried away from its bones: what its bones make
/// of it is measured from its skeleton's root, moved by the skin's own
/// transform, and then placed where the mesh itself is in the model.
struct Apart {
    /// The node index of the skeleton's root.
    root: usize,
    /// The node the mesh hangs from.
    node: usize,
    /// The mesh's own transform under that node, after the skin's.
    below: Affine3A,
}

/// The transform left between a skinned mesh and its bones as modelled,
/// from where the mesh and its skeleton's root are in the model and the
/// skin's own transform; `None` where they cancel out, as in most skins.
fn left_over(
    shape: &nif::Transform,
    skin: &nif::Transform,
    root: &nif::Transform,
) -> Option<nif::Transform> {
    let left = shape.then(skin).then(&root.inverse());
    let moved = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .into_iter()
        .any(|p| {
            let q = left.apply(p);
            (0..3).any(|i| (q[i] - p[i]).abs() > 1e-3)
        });
    moved.then_some(left)
}

/// One `.kf` sequence, bound to a rig's nodes by name.
struct Clip {
    channels: Vec<Channel>,
    /// Key time per second of playing.
    speed: f32,
    /// Seconds one play takes.
    length: f32,
}

struct Channel {
    node: usize,
    controller: Controller,
    keys: Moves,
    /// The translation the accumulation root is held at, so the animation's
    /// own travel doesn't carry the model away from where it is placed.
    hold: Option<[f32; 3]>,
}

/// What a channel plays on its node.
enum Moves {
    Keys(Keyframes),
    Path(nif::Path),
}

impl Moves {
    fn apply(&self, rest: &nif::Transform, time: f32) -> nif::Transform {
        match self {
            Moves::Keys(keys) => keys.apply(rest, time),
            Moves::Path(path) => path.apply(rest, time),
        }
    }
}

/// The `.kf` files a rig plays, each with how long one play takes: its
/// `walk_distance` for those in `moving`, else in seconds. With no `idle`
/// it idles with the keyframes the model's own nodes carry.
#[derive(Default)]
pub struct Clips {
    pub idle: Option<(Arc<Nif>, f32)>,
    /// What it can idle with instead, by the animation's ids.
    pub idles: Vec<(String, Arc<Nif>, f32)>,
    /// Its move animations, in the order its set lists them.
    pub moving: Vec<(Arc<Nif>, f32)>,
    /// What it plays once to use an ability, by the animation's ids.
    pub abilities: Vec<(String, Arc<Nif>, f32)>,
    /// Its deaths, by the animation's ids.
    pub deaths: Vec<(String, Arc<Nif>, f32)>,
    /// What it plays in each look that has its own, by the look's ids.
    pub looks: Vec<(String, Clips)>,
    /// What it plays over the rest when told to, whatever its look, by the
    /// animation's ids.
    pub over: Vec<(String, Arc<Nif>, f32)>,
    /// Its nodes are turned, as turrets are, so it's a rig even if it
    /// plays nothing.
    pub turned: bool,
}

/// A rig's nodes as nif indices and the meshes hanging from them.
pub struct Nodes {
    nodes: Vec<RigNode>,
    /// By nif object index.
    index: HashMap<usize, usize>,
    pub shapes: Vec<RigShape>,
    /// Where every scene object is, hidden ones included, as particle
    /// emitters may be placed by hidden helpers.
    pub frames: Frames,
}

/// A visible shape among a rig's nodes.
pub struct RigShape {
    /// Its nif index.
    pub shape: usize,
    /// The rig node above it.
    pub node: usize,
    /// From the shape to the model.
    pub transform: nif::Transform,
    /// The properties in effect for it, nearest first.
    pub properties: Vec<nif::Ref>,
    /// Whether it shows its owner's colour.
    pub team: bool,
}

/// Which bones hold each of a mesh's `n` vertices, and how strongly: the
/// four strongest.
fn held(bones: &[nif::Bone], n: usize) -> (Vec<[u16; 4]>, Vec<[f32; 4]>) {
    let mut influences = vec![Vec::new(); n];
    for (j, bone) in bones.iter().enumerate() {
        // K2's menu has weights that aren't numbers, which hold nothing.
        for &(v, w) in bone.weights.iter().filter(|(_, w)| w.is_finite()) {
            if let Some(list) = influences.get_mut(v as usize) {
                list.push((j as u16, w));
            }
        }
    }
    influences
        .into_iter()
        .map(|mut list| {
            list.sort_by(|a, b| b.1.total_cmp(&a.1));
            list.truncate(4);
            let total: f32 = list.iter().map(|(_, w)| w).sum();
            let (mut i, mut w) = ([0; 4], [0.0; 4]);
            for (k, (j, weight)) in list.into_iter().enumerate() {
                i[k] = j;
                w[k] = if total > 0.0 { weight / total } else { 0.0 };
            }
            // A vertex no bone holds follows the first.
            if total <= 0.0 {
                w[0] = 1.0;
            }
            (i, w)
        })
        .unzip()
}

impl Nodes {
    /// The scene tree under the model's roots.
    pub fn new(nif: &Nif) -> Nodes {
        let mut nodes = Nodes {
            nodes: Vec::new(),
            index: HashMap::new(),
            shapes: Vec::new(),
            frames: Frames::default(),
        };
        nif.visit(&nif.roots, true, |v| nodes.add(nif, v));
        nodes
    }

    fn add(&mut self, nif: &Nif, v: &nif::Visit) {
        // Only nodes have children, so what's above is a node already added.
        let above = v.path.iter().rev().nth(1).copied();
        let parent = above.and_then(|a| self.index.get(&a).copied());
        let anchor = match (v.object, above) {
            (Object::Node(_), _) => Some(Anchor {
                node: v.index,
                below: nif::Transform::IDENTITY,
                model: v.transform,
            }),
            (_, Some(node)) => Some(Anchor {
                node,
                below: v.av.transform,
                model: v.transform,
            }),
            _ => None,
        };
        if let Some(anchor) = anchor {
            self.frames.0.entry(v.index).or_insert(anchor);
        }
        match v.object {
            Object::Node(node) => {
                self.index.insert(v.index, self.nodes.len());
                self.nodes.push(RigNode {
                    name: v.av.name.clone(),
                    parent,
                    rest: v.av.transform,
                    faces_camera: node.facing() == Some(Billboard::FacesCamera),
                    turns_to_camera: node.facing() == Some(Billboard::TurnsToCamera),
                });
            }
            Object::Shape(_) if !v.hidden() && !nif.casts_shadow_only(v.path) => {
                if let Some(node) = parent {
                    self.shapes.push(RigShape {
                        shape: v.index,
                        node,
                        transform: v.transform,
                        properties: v.properties.to_vec(),
                        team: nif.shows_side_colour(v.path),
                    });
                }
            }
            _ => {}
        }
    }

    /// Where each node is in the model, by its name; the first of a name,
    /// each node before its children, wins. As the game loads a model, its
    /// top node becomes `base`, under a new top node with no offset that
    /// takes the old one's name.
    pub fn points(&self) -> HashMap<String, nif::Transform> {
        let mut model: Vec<nif::Transform> = Vec::with_capacity(self.nodes.len());
        let mut out = HashMap::new();
        if let Some(top) = self.nodes.first() {
            out.insert(top.name.clone(), nif::Transform::IDENTITY);
            out.insert("base".to_string(), top.rest);
        }
        for (i, n) in self.nodes.iter().enumerate() {
            let t = match n.parent {
                Some(p) => model[p].then(&n.rest),
                None => n.rest,
            };
            model.push(t);
            if i > 0 {
                out.entry(n.name.clone()).or_insert(t);
            }
        }
        out
    }

    /// Whether it has a node named one of `names`, as [`Playing::turn`]
    /// finds them.
    pub fn has_any(&self, names: &[data::Id]) -> bool {
        let named = |n: &RigNode| {
            names
                .iter()
                .any(|t| n.name.eq_ignore_ascii_case(t.as_str()))
        };
        self.nodes.iter().any(named)
    }

    /// Whether any node is turned to face the camera, which only a rig
    /// can do.
    pub fn face_camera(&self) -> bool {
        self.nodes
            .iter()
            .any(|n| n.faces_camera || n.turns_to_camera)
    }

    /// The rig for these nodes, with parts for [`Nodes::shapes`] by index:
    /// built in its own space for a skinned shape, else in its node's,
    /// playing `clips`.
    pub fn rig(
        self,
        nif: &Nif,
        meshes: Vec<(Part, usize)>,
        clips: &Clips,
        assets: &mut ModelAssets,
    ) -> Option<Rig> {
        let own = self.clip_set(nif, clips)?;
        let looks = (clips.looks.iter())
            .filter_map(|(look, clips)| Some((look.clone(), self.clip_set(nif, clips)?)))
            .collect();
        let over = self.bound(&clips.over);
        let meshes = meshes
            .into_iter()
            .filter_map(|(part, i)| {
                let RigShape {
                    shape,
                    node,
                    transform: model,
                    ..
                } = *self.shapes.get(i)?;
                let skinned = nif
                    .get_as::<nif::Shape>(Some(shape))
                    .is_some_and(|s| s.skin.is_some());
                let skin = self.skin(nif, shape, node, &model, &part.mesh, assets);
                // A skin that can't be bound stands as it was modelled.
                let (node, transform) = match skinned {
                    true => (None, bevy_transform(&model)),
                    false => (Some(node), Transform::IDENTITY),
                };
                Some(RigMesh {
                    part,
                    node,
                    skin,
                    transform,
                })
            })
            .collect();
        Some(Rig {
            nodes: self.nodes,
            index: self.index,
            meshes,
            own,
            own_file: clips.idle.is_none(),
            looks,
            over,
        })
    }

    /// The clips of one look bound to these nodes; `None` without an
    /// idle one.
    fn clip_set(&self, nif: &Nif, clips: &Clips) -> Option<ClipSet> {
        // Its length plays no part
        // ([stances](../../../docs/spec/stances.toml#move-animation-speed-changes)).
        let moving = (clips.moving.iter())
            .filter_map(|(kf, walk)| Some((*walk, self.clip(kf, 1.0)?)))
            .collect();
        let idle = match &clips.idle {
            Some((kf, length)) => self.clip(kf, *length)?,
            None => self.own_clip(nif, clips.turned)?,
        };
        Some(ClipSet {
            idle,
            idles: self.bound(&clips.idles),
            moving,
            abilities: self.bound(&clips.abilities),
            deaths: self.bound(&clips.deaths),
        })
    }

    /// Those of `list` that move any of these nodes, bound to them.
    fn bound(&self, list: &[(String, Arc<Nif>, f32)]) -> Vec<(String, Clip)> {
        (list.iter())
            .filter_map(|(ids, kf, length)| Some((ids.clone(), self.clip(kf, *length)?)))
            .collect()
    }

    /// Binds the mesh of a skinned shape under rig node `node`, at `model`
    /// in the model, to its bones: their nodes and inverse bind poses, with
    /// each vertex's four strongest weights added to the mesh.
    fn skin(
        &self,
        nif: &Nif,
        shape: usize,
        node: usize,
        model: &nif::Transform,
        mesh: &Handle<Mesh>,
        assets: &mut ModelAssets,
    ) -> Option<Skin> {
        let shape = nif.get_as::<nif::Shape>(Some(shape))?;
        let instance = nif.get_as::<nif::SkinInstance>(shape.skin)?;
        let data = nif.get_as::<nif::SkinData>(instance.data)?;
        let joints = instance
            .bones
            .iter()
            .map(|b| self.index.get(&(*b)?).copied())
            .collect::<Option<Vec<_>>>()?;
        if joints.len() != data.bones.len() || joints.len() > 256 {
            return None;
        }
        let mut mesh = assets.meshes.get_mut(mesh)?;
        let n = mesh.count_vertices();
        let (indices, weights) = held(&data.bones, n);
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_JOINT_INDEX,
            VertexAttributeValues::Uint16x4(indices),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights);
        let poses: Vec<Mat4> = data
            .bones
            .iter()
            .map(|b| bevy_transform(&b.transform).to_matrix())
            .collect();
        // Skins that name a root outside the rig are drawn at their bones.
        let apart = instance.skeleton_root.and_then(|r| {
            let root = *self.index.get(&r)?;
            left_over(model, &data.transform, &self.frames.0.get(&r)?.model)?;
            Some(Apart {
                root,
                node,
                below: affine(&shape.av.transform) * affine(&data.transform),
            })
        });
        Some(Skin {
            bones: joints,
            poses: assets.skins.add(SkinnedMeshInverseBindposes::from(poses)),
            apart,
        })
    }

    /// The keyframes and paths on the model's own nodes, looping as each
    /// controller says; a node with several plays them in its chain's
    /// order, each on top of the last. `None` if none are and it isn't
    /// `turned` either.
    fn own_clip(&self, nif: &Nif, turned: bool) -> Option<Clip> {
        let channels: Vec<Channel> = self
            .index
            .iter()
            .flat_map(|(&i, &node)| {
                let av = nif.get(Some(i)).and_then(Object::scene);
                let chain = av.map(|av| controllers(nif, av.controller));
                chain.into_iter().flatten().filter_map(move |c| {
                    let keys = match c.kind {
                        ControllerKind::Keyframe => {
                            Moves::Keys(nif.get_as::<Keyframes>(c.data)?.clone())
                        }
                        ControllerKind::Path(settings) => Moves::Path(nif::Path::new(
                            settings,
                            nif.get_as::<Keys<[f32; 3]>>(settings.positions)?.clone(),
                            nif.get_as::<Keys<f32>>(c.data)?.clone(),
                        )),
                        _ => return None,
                    };
                    Some(Channel {
                        node,
                        controller: c.clone(),
                        keys,
                        hold: None,
                    })
                })
            })
            .collect();
        let length = span(&channels);
        // A node that faces the camera moves with it, even in a model
        // that's otherwise still.
        (!channels.is_empty() || turned || self.face_camera()).then_some(Clip {
            channels,
            speed: 1.0,
            length,
        })
    }

    /// Binds a `.kf` sequence's controllers to the nodes they name, timed so
    /// that one play from its `start` to `end` text keys takes `length`
    /// seconds.
    fn clip(&self, kf: &Nif, length: f32) -> Option<Clip> {
        let sequence = kf
            .roots
            .iter()
            .find_map(|&r| kf.get_as::<nif::Sequence>(r))?;
        // The first of a name wins, as for [`Nodes::points`].
        let mut by_name: HashMap<&str, usize> = HashMap::new();
        for (i, n) in self.nodes.iter().enumerate() {
            by_name.entry(n.name.as_str()).or_insert(i);
        }
        let channels: Vec<Channel> = sequence
            .blocks
            .iter()
            .filter_map(|b| {
                let node = *by_name.get(b.target.as_str())?;
                let controller = kf.get_as::<Controller>(b.controller)?;
                if controller.kind != ControllerKind::Keyframe {
                    return None;
                }
                let keys = kf.get_as::<Keyframes>(controller.data)?;
                let hold = (b.target == sequence.accumulation_root).then(|| {
                    keys.translation
                        .sample(controller.start)
                        .unwrap_or(self.nodes[node].rest.translation)
                });
                Some(Channel {
                    node,
                    controller: controller.clone(),
                    keys: Moves::Keys(keys.clone()),
                    hold,
                })
            })
            .collect();
        if channels.is_empty() {
            return None;
        }
        let keys = kf.get_as::<nif::TextKeys>(sequence.text_keys);
        // Some files pad the key's text with a trailing space.
        let time = |text: &str| {
            let key = keys?.keys.iter().find(|k| k.text.trim() == text);
            key.map(|k| k.time)
        };
        let span = match (time("start"), time("end")) {
            (Some(start), Some(end)) if end > start => end - start,
            _ => span(&channels),
        };
        Some(Clip {
            channels,
            speed: if length > 0.0 && span > 0.0 {
                span / length
            } else {
                1.0
            },
            length,
        })
    }
}

impl Rig {
    /// Its meshes' parts, in the order [`Rig::spawn`] takes their materials.
    pub fn parts(&self) -> impl Iterator<Item = &Part> {
        self.meshes.iter().map(|m| &m.part)
    }

    /// The node a nif object index is, if it's one of the rig's.
    pub fn joint(&self, nif_index: usize) -> Option<usize> {
        self.index.get(&nif_index).copied()
    }

    /// Spawns its nodes and meshes under `root`, each mesh with its own of
    /// `materials`, returning the nodes' entities.
    pub fn spawn(
        self: &Arc<Rig>,
        commands: &mut Commands,
        root: Entity,
        offset: f32,
        materials: Vec<PartMaterial>,
    ) -> Vec<Entity> {
        let mut joints: Vec<Entity> = Vec::with_capacity(self.nodes.len());
        for (i, node) in self.nodes.iter().enumerate() {
            let parent = node.parent.map_or(root, |p| joints[p]);
            let transform = bevy_transform(&self.pose(i, offset));
            let id = commands
                .spawn((
                    Name::new(node.name.clone()),
                    transform,
                    Visibility::default(),
                    ChildOf(parent),
                ))
                .id();
            if node.faces_camera {
                commands.entity(id).insert(FacesCamera);
            }
            if node.turns_to_camera {
                commands.entity(id).insert(TurnsToCamera);
            }
            joints.push(id);
        }
        for (mesh, material) in self.meshes.iter().zip(materials) {
            let parent = mesh.node.map_or(root, |n| joints[n]);
            let mut child = commands.spawn((mesh.transform, ChildOf(parent)));
            mesh.part.draw(&mut child, &material);
            if let Some(animation) = &mesh.part.animation {
                child.insert(Animated::new(animation.clone(), offset, material));
            }
            let Some(skin) = &mesh.skin else { continue };
            let bones: Vec<Entity> = skin.bones.iter().map(|&b| joints[b]).collect();
            let Some(apart) = &skin.apart else {
                child.insert(SkinnedMesh {
                    inverse_bindposes: skin.poses.clone(),
                    joints: bones,
                });
                continue;
            };
            // The mesh follows stand-ins for its bones, which
            // [`carry_skins`] places; with no transform of their own, they
            // aren't placed by their parent.
            let child = child.id();
            let stand_ins: Vec<Entity> = bones
                .iter()
                .map(|_| {
                    commands
                        .spawn((GlobalTransform::default(), ChildOf(root)))
                        .id()
                })
                .collect();
            commands.entity(child).insert((
                SkinnedMesh {
                    inverse_bindposes: skin.poses.clone(),
                    joints: stand_ins.clone(),
                },
                Carried {
                    root: joints[apart.root],
                    node: joints[apart.node],
                    below: apart.below,
                    bones,
                    stand_ins,
                },
            ));
        }
        commands
            .entity(root)
            .insert(Playing::new(self.clone(), joints.clone(), offset));
        joints
    }

    /// Node `i`'s transform below its parent, `t` seconds into idling.
    fn pose(&self, i: usize, t: f32) -> nif::Transform {
        let idle = &self.own.idle;
        let channels = idle.channels.iter().filter(|c| c.node == i);
        pose(channels, self.nodes[i].rest, t * idle.speed, None)
    }
}

impl Channel {
    fn pose(&self, rest: &nif::Transform, time: f32, phase: Option<f32>) -> nif::Transform {
        let mut t = self.keys.apply(rest, self.controller.key_time(time, phase));
        if let Some(hold) = self.hold {
            t.translation = hold;
        }
        t
    }
}

/// A node's channels played in turn on its rest pose.
fn pose<'a>(
    channels: impl IntoIterator<Item = &'a Channel>,
    rest: nif::Transform,
    t: f32,
    phase: Option<f32>,
) -> nif::Transform {
    channels
        .into_iter()
        .fold(rest, |pose, c| c.pose(&pose, t, phase))
}

/// A skinned mesh drawn away from its bones, on the mesh.
#[derive(Component)]
pub struct Carried {
    root: Entity,
    node: Entity,
    below: Affine3A,
    bones: Vec<Entity>,
    /// What the mesh is bound to instead of each bone.
    stand_ins: Vec<Entity>,
}

/// Puts the stand-ins for each [`Carried`] mesh's bones where its bones
/// are, carried from its skeleton's root to where the mesh itself is. Runs
/// once transforms are propagated.
pub fn carry_skins(skins: Query<&Carried>, mut places: Query<&mut GlobalTransform>) {
    for skin in &skins {
        let (Ok(node), Ok(root)) = (places.get(skin.node), places.get(skin.root)) else {
            continue;
        };
        let carry = node.affine() * skin.below * root.affine().inverse();
        for (&bone, &stand_in) in skin.bones.iter().zip(&skin.stand_ins) {
            let Ok(bone) = places.get(bone).map(|b| b.affine()) else {
                continue;
            };
            if let Ok(mut place) = places.get_mut(stand_in) {
                place.set_if_neq(GlobalTransform::from(carry * bone));
            }
        }
    }
}

/// Squashes `transform` onto the one axis `pose` has left, where a path has
/// it travelling straight up or down; such a rotation has no Bevy rotation.
fn squash(transform: &mut Transform, pose: &nif::Transform) {
    let Some(kept) = pose.squashed_axis() else {
        return;
    };
    let along = column(&pose.rotation, kept);
    let mut local = [0.0; 3];
    local[kept] = 1.0;
    let local = world(local[0], local[1], local[2]);
    transform.rotation = Quat::from_rotation_arc(local, along.normalize_or(local));
    // Not quite zero, which would leave the node's children with no
    // inverse.
    transform.scale = (local.abs() * (along.length() - 1e-4) + Vec3::splat(1e-4)) * pose.scale;
}

/// Plays a rig's animation on the node entities spawned for it.
#[derive(Component)]
pub struct Playing {
    rig: Arc<Rig>,
    joints: Vec<Entity>,
    /// Into the current animation, in seconds, or in plays of it while
    /// moving.
    time: f32,
    /// The ids of what it idles with instead of its idle, if its set has
    /// them.
    idling: Option<String>,
    /// Speed in world units a second while moving.
    moving: Option<f32>,
    /// The model's scale, which its strides are made longer by.
    scale: f32,
    /// An animation it's playing once instead.
    once: Option<Once>,
    /// What it's been told to play over the rest.
    over: Vec<Over>,
    pace: Pace,
    /// Replaces its controllers' own phases, as [`nif::Controller::key_time`] takes it.
    phase: Option<f32>,
    /// It's dead with no death of its own to play, so holds whatever it
    /// was showing.
    held: bool,
    /// The look it plays the animations of, as an index into
    /// [`Rig::looks`]; `None` for its plain look.
    look: Option<usize>,
    /// Nodes turned about the model's up by radians, counter-clockwise
    /// seen from above, on top of their animation: its turrets.
    turned: Vec<(usize, f32)>,
    /// Its nodes show what it's playing now, so need posing again only
    /// once that changes.
    posed: bool,
}

struct Once {
    clip: OnceClip,
    /// Seconds into it.
    time: f32,
}

impl Once {
    /// `clip` from its start.
    fn start(clip: OnceClip) -> Once {
        Once { clip, time: 0.0 }
    }
}

/// An animation of [`Rig::over`] it's been told to play
/// ([effects](../../../docs/spec/effects.toml#object-animation-command)).
struct Over {
    /// Index into [`Rig::over`].
    clip: usize,
    /// Seconds into it, while it plays.
    time: Option<f32>,
    /// It's to play once from the start, after any play it's in.
    asked: bool,
}

impl Over {
    /// Moves it on by `dt` seconds, it taking `length` to play. It starts
    /// only while `drawn`.
    fn advance(&mut self, dt: f32, length: f32, drawn: bool) {
        self.time = self.time.map(|t| t + dt).filter(|t| *t < length);
        if self.time.is_none() && self.asked && drawn {
            (self.time, self.asked) = (Some(0.0), false);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum OnceClip {
    /// Index into [`ClipSet::abilities`].
    Ability(usize),
    /// Index into [`ClipSet::deaths`].
    Death(usize),
}

impl ClipSet {
    /// The move animation it plays at `speed`, with its `walk_distance`.
    fn moving_at(&self, speed: f32) -> Option<&(f32, Clip)> {
        self.moving
            .get(move_at(self.moving.iter().map(|(w, _)| *w), speed)?)
    }

    /// The animation it idles with when told to with `ids`: its idle for
    /// none, or ones it doesn't have.
    fn idling(&self, ids: Option<&str>) -> &Clip {
        let other = ids.and_then(|ids| named(&self.idles, ids));
        other.map_or(&self.idle, |i| &self.idles[i].1)
    }

    fn once(&self, clip: OnceClip) -> &Clip {
        match clip {
            OnceClip::Ability(i) => &self.abilities[i].1,
            OnceClip::Death(i) => &self.deaths[i].1,
        }
    }

    /// The ids of what `clip` plays.
    fn ids(&self, clip: OnceClip) -> &str {
        match clip {
            OnceClip::Ability(i) => &self.abilities[i].0,
            OnceClip::Death(i) => &self.deaths[i].0,
        }
    }

    /// What plays the animation of this kind and these ids here.
    fn find(&self, like: OnceClip, ids: &str) -> Option<OnceClip> {
        match like {
            OnceClip::Ability(_) => self.ability(ids),
            OnceClip::Death(_) => self.death(ids),
        }
    }

    /// What plays the ability animation with these ids.
    fn ability(&self, ids: &str) -> Option<OnceClip> {
        named(&self.abilities, ids).map(OnceClip::Ability)
    }

    /// What plays the death with these ids.
    fn death(&self, ids: &str) -> Option<OnceClip> {
        named(&self.deaths, ids).map(OnceClip::Death)
    }
}

/// Which of the move animations with these `walk_distance`s, in their
/// set's order, plays at `speed`: each covers speeds up to halfway to the
/// next's, and the last any above
/// ([stances](../../../docs/spec/stances.toml#move-animation-by-speed)).
fn move_at(walks: impl Iterator<Item = f32> + Clone, speed: f32) -> Option<usize> {
    let last = walks.clone().count().checked_sub(1)?;
    let mut limits = walks.clone().zip(walks.skip(1)).map(|(a, b)| (a + b) / 2.0);
    Some(limits.position(|limit| speed <= limit).unwrap_or(last))
}

/// Seconds the longest of `channels`' controllers runs.
fn span(channels: &[Channel]) -> f32 {
    (channels.iter())
        .map(|c| c.controller.stop - c.controller.start)
        .fold(0.0, f32::max)
}

/// Where the clip with these ids is in `list`.
fn named(list: &[(String, Clip)], ids: &str) -> Option<usize> {
    list.iter().position(|(a, _)| a.eq_ignore_ascii_case(ids))
}

/// What `rig` plays in the look at `look`, as [`Playing::look`] has it.
fn set_of(rig: &Rig, look: Option<usize>) -> &ClipSet {
    look.map_or(&rig.own, |i| &rig.looks[i].1)
}

impl Playing {
    /// `rig` idling, `time` seconds in, its nodes the entities `joints`.
    fn new(rig: Arc<Rig>, joints: Vec<Entity>, time: f32) -> Playing {
        Playing {
            rig,
            joints,
            time,
            idling: None,
            moving: None,
            scale: 1.0,
            once: None,
            over: Vec::new(),
            pace: Pace::default(),
            phase: None,
            held: false,
            look: None,
            turned: Vec::new(),
            posed: false,
        }
    }

    /// Plays its own file's animation at `pace` from `start` on, reading
    /// keys with `phase` as [`nif::Controller::key_time`] takes it; clips
    /// keep their own pace.
    pub(crate) fn set_clock(&mut self, pace: Pace, start: f32, phase: Option<f32>) {
        self.pace = pace;
        if self.rig.own_file {
            (self.time, self.phase) = (start, phase);
            self.posed = false;
        }
    }

    /// Plays the ability animation with these ids once from the start,
    /// unless it's dying or has none. True if it started.
    pub fn use_ability(&mut self, ids: &str) -> bool {
        let Some(clip) = set_of(&self.rig, self.look).ability(ids) else {
            return false;
        };
        if self.dying() || self.held {
            return false;
        }
        self.once = Some(Once::start(clip));
        self.posed = false;
        true
    }

    /// Plays the animation with these ids once over whatever else it's
    /// playing, if it has it: from when it's next drawn, or once it ends if
    /// it's playing it already.
    pub fn play_over(&mut self, ids: &str) {
        let Some(clip) = named(&self.rig.over, ids) else {
            return;
        };
        match self.over.iter_mut().find(|o| o.clip == clip) {
            Some(over) => over.asked = true,
            None => self.over.push(Over {
                clip,
                time: None,
                asked: true,
            }),
        }
    }

    /// Plays the death with these ids, from `into` seconds into it, and
    /// stays at its end; without one it can play, it stops where it is.
    pub fn die(&mut self, ids: Option<&str>, into: f32) {
        if self.dying() || self.held {
            return;
        }
        let set = set_of(&self.rig, self.look);
        match ids.and_then(|ids| set.death(ids)) {
            Some(clip) => self.once = Some(Once { clip, time: into }),
            None => self.held = true,
        }
        self.posed = false;
    }

    /// Back from its death to idling, for one that's been replaced.
    pub fn revive(&mut self) {
        if self.dying() || self.held {
            (self.once, self.moving, self.idling) = (None, None, None);
            for over in &mut self.over {
                (over.time, over.asked) = (None, false);
            }
            self.time = 0.0;
            self.held = false;
            self.posed = false;
        }
    }

    /// Whether it's playing something once rather than idling or moving.
    pub fn busy(&self) -> bool {
        self.once.is_some()
    }

    /// Seconds one play of its idle animation takes.
    pub(crate) fn idle_length(&self) -> f32 {
        set_of(&self.rig, self.look).idle.length
    }

    /// Plays the animations of the look with these ids from now on, its
    /// plain one's for `None` or a look without its own: what it was
    /// playing starts over from the new set.
    pub fn set_look(&mut self, look: Option<&str>) {
        let look = look.and_then(|l| (self.rig.looks.iter()).position(|(a, _)| a == l));
        // The dead keep the look they fell in.
        if look == self.look || self.held || self.dying() {
            return;
        }
        let (from, to) = (set_of(&self.rig, self.look), set_of(&self.rig, look));
        let once = (self.once.as_ref()).and_then(|o| to.find(o.clip, from.ids(o.clip)));
        self.once = once.map(Once::start);
        self.time = 0.0;
        self.look = look;
        self.posed = false;
    }

    fn dying(&self) -> bool {
        matches!(&self.once, Some(o) if matches!(o.clip, OnceClip::Death(_)))
    }

    /// Turns its node named `name`, if it has one, `yaw` radians from
    /// where it's modelled about the model's up, counter-clockwise seen
    /// from above.
    pub fn turn(&mut self, name: &str, yaw: f32) {
        let nodes = &self.rig.nodes;
        let Some(node) = nodes.iter().position(|n| n.name.eq_ignore_ascii_case(name)) else {
            return;
        };
        match self.turned.iter_mut().find(|(n, _)| *n == node) {
            Some(turned) if turned.1 == yaw => return,
            Some(turned) => turned.1 = yaw,
            None => self.turned.push((node, yaw)),
        }
        self.posed = false;
    }

    /// Switches between idling and moving at `speed`, for rigs with a
    /// moving animation. Setting off ends what it was playing once
    /// ([stances](../../../docs/spec/stances.toml#move-ends-animation));
    /// a new speed while moving carries on from where it was in whichever
    /// move animation suits it
    /// ([stances](../../../docs/spec/stances.toml#move-animation-speed-changes)).
    pub fn set_moving(&mut self, speed: Option<f32>) {
        if self.held || self.dying() {
            return;
        }
        let speed = speed.filter(|_| !set_of(&self.rig, self.look).moving.is_empty());
        if speed.is_some() != self.moving.is_some() {
            self.time = 0.0;
            self.posed = false;
            if speed.is_some() {
                self.once = None;
            }
        }
        self.moving = speed;
    }

    /// Idles with the animation with these ids from now on, or with its
    /// idle for `None` or ones it doesn't have, from the start if that's
    /// a change.
    pub fn set_idle(&mut self, ids: Option<&str>) {
        if self.held || self.dying() || self.idling.as_deref() == ids {
            return;
        }
        let set = set_of(&self.rig, self.look);
        let same = std::ptr::eq(set.idling(self.idling.as_deref()), set.idling(ids));
        self.idling = ids.map(str::to_string);
        if !same && self.moving.is_none() {
            self.time = 0.0;
            self.posed = false;
        }
    }

    /// Moves its clocks on by `dt` seconds, while it's `drawn` or not.
    fn advance(&mut self, dt: f32, drawn: bool) {
        for over in &mut self.over {
            over.advance(dt, self.rig.over[over.clip].1.length, drawn);
        }
        let set = set_of(&self.rig, self.look);
        if let Some(once) = self.once.as_mut().filter(|_| !self.held) {
            once.time += dt;
            let ended = once.time >= set.once(once.clip).length;
            if ended && matches!(once.clip, OnceClip::Ability(_)) {
                self.once = None;
                // It idles afresh.
                if self.moving.is_none() {
                    self.time = 0.0;
                }
            }
        }
        if self.once.is_none() && !self.held {
            // Plays a second: its speed over the length of its stride.
            let rate = match self.moving.and_then(|v| Some((v, set.moving_at(v)?))) {
                Some((speed, (walk, _))) if self.scale * walk > 0.0 => speed / (self.scale * walk),
                Some(_) => 0.0,
                None => 1.0,
            };
            self.time += dt * rate;
        }
    }

    /// The clip it's playing, and how far into its keys.
    fn clip(&self) -> (&Clip, f32) {
        let set = set_of(&self.rig, self.look);
        let (clip, time) = match &self.once {
            Some(once) => {
                let clip = set.once(once.clip);
                // Short of the end, which looping clips would wrap around.
                (clip, once.time.min(clip.length * 0.999))
            }
            None => {
                let moving = self.moving.and_then(|v| set.moving_at(v));
                let idle = set.idling(self.idling.as_deref());
                let clip = moving.map_or(idle, |(_, clip)| clip);
                (clip, self.time)
            }
        };
        (clip, time * clip.speed)
    }

    /// Where the node named `name`, exactly, is in the model as it's posed
    /// now, its turrets' turns included, as [`Nodes::points`] has it at
    /// rest; `None` if it has no such node.
    pub fn point(&self, name: &str) -> Option<Transform> {
        let nodes = &self.rig.nodes;
        if nodes.first()?.name == name {
            return Some(Transform::IDENTITY);
        }
        let node = match name {
            "base" => 0,
            _ => nodes.iter().position(|n| n.name == name)?,
        };
        let (clip, t) = self.clip();
        let mut placed = Transform::IDENTITY;
        let mut next = Some(node);
        while let Some(n) = next {
            let turned = self.turned.iter().find(|(on, _)| *on == n);
            let here = match turned {
                Some(&(_, yaw)) => self.turned_node(clip, t, n, yaw),
                None => self.posed_node(clip, t, n),
            };
            placed = here * placed;
            next = nodes[n].parent;
        }
        Some(placed)
    }

    /// Node `node`'s transform below its parent, `t` into `clip`'s keys, or
    /// as what's playing over that has it.
    fn posed_node(&self, clip: &Clip, t: f32, node: usize) -> Transform {
        let over = self.over.iter().find_map(|o| {
            let clip = &self.rig.over[o.clip].1;
            let moves = clip.channels.iter().any(|c| c.node == node);
            let time = o.time?;
            moves.then_some((clip, time * clip.speed, None))
        });
        // The phase is the model's own keyframes', not a clip's.
        let (clip, t, phase) = over.unwrap_or((clip, t, self.phase));
        let channels = clip.channels.iter().filter(|c| c.node == node);
        bevy_transform(&pose(channels, self.rig.nodes[node].rest, t, phase))
    }

    /// The same, turned by `yaw` about the model's up.
    fn turned_node(&self, clip: &Clip, t: f32, node: usize, yaw: f32) -> Transform {
        // The model's up as the node's parent has it.
        let mut above = Quat::IDENTITY;
        let mut parent = self.rig.nodes[node].parent;
        while let Some(n) = parent {
            above = self.posed_node(clip, t, n).rotation * above;
            parent = self.rig.nodes[n].parent;
        }
        let up = above.inverse() * Vec3::Y;
        let mut transform = self.posed_node(clip, t, node);
        transform.rotation = Quat::from_axis_angle(up, yaw) * transform.rotation;
        transform
    }

    /// Gives `put` each of its nodes' transforms for where its clocks are,
    /// some more than once, the last to be kept.
    fn pose(&self, mut put: impl FnMut(Entity, Transform)) {
        let (clip, t) = self.clip();
        // Each node's channels are next to each other.
        for channels in clip.channels.chunk_by(|a, b| a.node == b.node) {
            let node = channels[0].node;
            let pose = pose(channels, self.rig.nodes[node].rest, t, self.phase);
            let mut transform = bevy_transform(&pose);
            if channels.iter().any(|c| matches!(c.keys, Moves::Path(_))) {
                squash(&mut transform, &pose);
            }
            put(self.joints[node], transform);
        }
        // Those of one that's ended go back to how the rest has them.
        for over in &self.over {
            let channels = &self.rig.over[over.clip].1.channels;
            for channels in channels.chunk_by(|a, b| a.node == b.node) {
                let node = channels[0].node;
                put(self.joints[node], self.posed_node(clip, t, node));
            }
        }
        for &(node, yaw) in &self.turned {
            put(self.joints[node], self.turned_node(clip, t, node, yaw));
        }
    }
}

/// Moves every rig's clocks on and poses its nodes, but only for models on
/// screen ([models](../../../docs/spec/models.toml#models-off-screen)), as
/// [`crate::screen::judge_on_screen`] last found, and only when something
/// has changed. [`catch_up`] poses those that come back on screen.
pub fn play(
    time: Res<Time>,
    real: Res<Time<Real>>,
    mut rigs: Query<(
        &mut Playing,
        Option<&GlobalTransform>,
        Option<&crate::screen::OnScreen>,
    )>,
    mut transforms: Query<&mut Transform>,
) {
    for (mut p, placed, on) in &mut rigs {
        let dt = p.pace.dt(&time, &real);
        if let Some(scale) = placed.map(|g| g.scale().x) {
            p.bypass_change_detection().scale = scale;
        }
        if dt == 0.0 && p.posed {
            continue;
        }
        let p = &mut *p;
        let drawn = on.is_none_or(|on| on.0);
        p.advance(dt, drawn);
        if !drawn {
            p.posed = false;
            continue;
        }
        p.pose(|e, t| {
            if let Ok(mut transform) = transforms.get_mut(e) {
                *transform = t;
            }
        });
        p.posed = true;
    }
}

/// What [`catch_up`] poses and places of a rig's nodes and what's below
/// them.
type Placing = (
    &'static mut Transform,
    &'static mut GlobalTransform,
    Option<&'static ChildOf>,
    Option<&'static Children>,
    Has<FacesCamera>,
    Has<TurnsToCamera>,
);

/// Poses each rig that came back on screen this frame, which [`play`] had
/// left as it was, and places its nodes and all below them in the world,
/// so it never shows an old pose. Runs once
/// [`crate::screen::judge_on_screen`] has, before anything reads where
/// the nodes are.
pub fn catch_up(
    cameras: Query<&Transform, With<crate::camera::RtsCamera>>,
    mut rigs: Query<(Entity, &mut Playing, &crate::screen::OnScreen)>,
    mut nodes: Query<Placing, NotCamera>,
) {
    let camera = cameras.iter().next();
    for (root, mut p, on) in &mut rigs {
        if !on.0 || p.posed {
            continue;
        }
        p.pose(|e, t| {
            if let Ok((mut transform, ..)) = nodes.get_mut(e) {
                *transform = t;
            }
        });
        p.posed = true;
        if let Some(camera) = camera {
            let facing = camera_facing(camera);
            for &e in &p.joints {
                let Ok((_, _, parent, _, true, _)) = nodes.get(e) else {
                    continue;
                };
                let turn = facing_turn(facing, parent.map(ChildOf::parent), |a| {
                    let (transform, _, parent, _, faces, _) = nodes.get(a).ok()?;
                    Some((transform.rotation, parent.map(ChildOf::parent), faces))
                });
                if let Ok((mut transform, ..)) = nodes.get_mut(e) {
                    transform.rotation = turn;
                }
            }
        }
        let Ok(&above) = nodes.get(root).map(|(_, global, ..)| global) else {
            continue;
        };
        let mut below: Vec<(Entity, GlobalTransform)> = (p.rig.nodes.iter())
            .zip(&p.joints)
            .filter(|(n, _)| n.parent.is_none())
            .map(|(_, &e)| (e, above))
            .collect();
        while let Some((e, above)) = below.pop() {
            let Ok((mut transform, mut global, _, children, _, turns)) = nodes.get_mut(e) else {
                continue;
            };
            if turns && let Some(camera) = camera {
                let at = transform.translation;
                if let Some(turn) = turn_towards(camera.translation, &above, at) {
                    transform.rotation = turn;
                }
            }
            *global = above.mul_transform(*transform);
            let here = *global;
            below.extend(children.into_iter().flatten().map(|&c| (c, here)));
        }
    }
}

/// A node turned square-on to the world's camera every frame.
#[derive(Component)]
pub struct FacesCamera;

/// A node turned every frame about its parent's up axis towards where the
/// world's camera is.
#[derive(Component)]
pub struct TurnsToCamera;

/// Turns every [`TurnsToCamera`] node about its parent's game y axis so
/// that its game z axis points at the camera's position as seen across
/// that axis. Each is aimed from where it stands, by where its parent was
/// last frame.
pub fn turn_to_camera(
    cameras: Query<&Transform, With<crate::camera::RtsCamera>>,
    mut nodes: Query<(&mut Transform, &ChildOf), (With<TurnsToCamera>, NotCamera)>,
    parents: Query<&GlobalTransform>,
) {
    let Some(camera) = cameras.iter().next() else {
        return;
    };
    for (mut transform, parent) in &mut nodes {
        let Ok(above) = parents.get(parent.parent()) else {
            continue;
        };
        if let Some(turn) = turn_towards(camera.translation, above, transform.translation)
            && transform.rotation != turn
        {
            transform.rotation = turn;
        }
    }
}

/// How a [`TurnsToCamera`] node at `at` below `above` turns towards a
/// camera at `camera`; `None` straight above or below it.
fn turn_towards(camera: Vec3, above: &GlobalTransform, at: Vec3) -> Option<Quat> {
    let seen = above.affine().inverse().transform_point3(camera);
    // Game y is Bevy's -z, so its x–z plane is Bevy's x–y.
    let d = seen - at;
    if d.x == 0.0 && d.y == 0.0 {
        return None;
    }
    Some(Quat::from_rotation_z((-d.x).atan2(d.y)))
}

/// What [`face_camera`] reads of a node and the nodes above it.
type Above = (
    &'static Transform,
    Option<&'static ChildOf>,
    Has<FacesCamera>,
);

/// How a [`FacesCamera`] node is turned in the world for `camera`.
fn camera_facing(camera: &Transform) -> Quat {
    // The node's game axes as Bevy's: x stays, z is Bevy's y, -y its z.
    camera.rotation * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)
}

/// The turn that leaves a [`FacesCamera`] node below `parent` turned as
/// `facing` in the world, `above` giving each node's own rotation, its
/// parent and whether it faces the camera too.
fn facing_turn(
    facing: Quat,
    mut parent: Option<Entity>,
    above: impl Fn(Entity) -> Option<(Quat, Option<Entity>, bool)>,
) -> Quat {
    // How everything above it turns it, up to a node that faces the
    // camera itself.
    let mut parents = Quat::IDENTITY;
    while let Some((rotation, next, faces)) = parent.and_then(&above) {
        if faces {
            parents = facing * parents;
            break;
        }
        parents = rotation * parents;
        parent = next;
    }
    parents.inverse() * facing
}

/// What [`face_camera`] turns.
type Facing = (Entity, &'static mut Transform);

type NotCamera = Without<crate::camera::RtsCamera>;

/// Turns every [`FacesCamera`] node so that, in the world, its own z axis
/// points back at the viewer, its y along the camera's up and its x to the
/// right: the same turn for all of them, from the camera's direction alone.
/// Runs once the frame's animation and following are done, before
/// transforms are propagated.
#[allow(clippy::type_complexity)]
pub fn face_camera(
    cameras: Query<&Transform, With<crate::camera::RtsCamera>>,
    mut nodes: ParamSet<(
        Query<Above, NotCamera>,
        Query<Facing, (With<FacesCamera>, NotCamera)>,
    )>,
) {
    let Some(camera) = cameras.iter().next() else {
        return;
    };
    let facing = camera_facing(camera);
    let ids: Vec<Entity> = nodes.p1().iter().map(|(e, _)| e).collect();
    let above = nodes.p0();
    let turns: Vec<(Entity, Quat)> = ids
        .into_iter()
        .map(|e| {
            let parent = above.get(e).ok().and_then(|(_, p, _)| p);
            let turn = facing_turn(facing, parent.map(ChildOf::parent), |a| {
                let (transform, parent, faces) = above.get(a).ok()?;
                Some((transform.rotation, parent.map(ChildOf::parent), faces))
            });
            (e, turn)
        })
        .collect();
    let mut nodes = nodes.p1();
    for (e, turn) in turns {
        // Left alone if it's turned already, so what's still isn't placed
        // in the world again.
        if let Ok((_, mut transform)) = nodes.get_mut(e)
            && transform.rotation != turn
        {
            transform.rotation = turn;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use nif::{Interpolation, Key, PathSettings, SceneObject};
    use std::f32::consts::FRAC_PI_2;

    fn node(name: &str, controller: nif::Ref, children: Vec<nif::Ref>) -> Object {
        Object::Node(nif::Node {
            av: SceneObject {
                name: name.into(),
                extra_data: Vec::new(),
                controller,
                flags: 0,
                transform: nif::Transform::IDENTITY,
                properties: Vec::new(),
            },
            children,
            billboard: None,
        })
    }

    /// A clip `length` seconds long that moves nothing.
    fn still(length: f32) -> Clip {
        Clip {
            channels: Vec::new(),
            speed: 1.0,
            length,
        }
    }

    /// Only idling, with `idle`.
    fn idling(idle: Clip) -> ClipSet {
        ClipSet {
            idle,
            idles: Vec::new(),
            moving: Vec::new(),
            abilities: Vec::new(),
            deaths: Vec::new(),
        }
    }

    /// A rig of `nodes` without meshes, playing `own` in its only look.
    fn rig(nodes: Vec<RigNode>, own: ClipSet) -> Rig {
        Rig {
            nodes,
            index: HashMap::new(),
            meshes: Vec::new(),
            own,
            own_file: false,
            looks: Vec::new(),
            over: Vec::new(),
        }
    }

    fn linear<T>(keys: &[(f32, T)]) -> Keys<T>
    where
        T: Copy,
    {
        Keys {
            interpolation: Interpolation::Linear,
            keys: keys
                .iter()
                .map(|&(time, value)| Key {
                    time,
                    value,
                    tangents: None,
                })
                .collect(),
        }
    }

    /// A streamer node moved 4 along the game's +x over its path's first
    /// second, the path followed by `axis` with `flags`, and after it in
    /// its chain, with `scale`, keyframes doubling its size.
    fn path_model(flags: u16, axis: i16, scale: bool) -> Nif {
        let timing = |next, data| Controller {
            kind: ControllerKind::Keyframe,
            next,
            flags: 0x28,
            frequency: 1.0,
            phase: 0.0,
            start: 0.0,
            stop: 2.0,
            target: Some(1),
            data,
        };
        Nif {
            objects: vec![
                node("root", None, vec![Some(1)]),
                node("streamer", Some(2), Vec::new()),
                Object::Controller(Controller {
                    kind: ControllerKind::Path(PathSettings {
                        flags,
                        bank_direction: 1,
                        max_bank: 0.5,
                        smoothing: 0.02,
                        follow_axis: axis,
                        positions: Some(3),
                    }),
                    ..timing(scale.then_some(5), Some(4))
                }),
                Object::Positions(linear(&[(0.0, [0.0; 3]), (1.0, [4.0, 0.0, 0.0])])),
                Object::Floats(linear(&[(0.0, 0.0), (2.0, 1.0)])),
                Object::Controller(timing(None, Some(6))),
                Object::Keyframes(Keyframes {
                    scale: linear(&[(0.0, 2.0)]),
                    ..Default::default()
                }),
            ],
            roots: vec![Some(0)],
            incomplete: None,
        }
    }

    /// The streamer's pose `t` seconds in.
    fn streamer_pose(nif: &Nif, t: f32) -> nif::Transform {
        let nodes = Nodes::new(nif);
        let clip = nodes
            .own_clip(nif, false)
            .expect("a path alone makes a clip");
        assert_eq!(clip.length, 2.0);
        let streamer = nodes.index[&1];
        let channels = clip.channels.iter().filter(|c| c.node == streamer);
        pose(channels, nif::Transform::IDENTITY, t, None)
    }

    #[test]
    fn a_still_model_is_a_rig_only_if_something_turns_it() {
        let mut nif = path_model(0x32, 2, false);
        nif.objects.truncate(1);
        let nodes = Nodes::new(&nif);
        assert!(nodes.own_clip(&nif, false).is_none());
        assert!(nodes.own_clip(&nif, true).is_some());
        let name = nodes.nodes[0].name.to_uppercase();
        assert!(nodes.has_any(&[data::Id::from(name.as_str())]));
        assert!(!nodes.has_any(&[]) && !nodes.has_any(&[data::Id::from("other")]));
    }

    #[test]
    fn plays_paths_on_their_own() {
        let nif = path_model(0x32, 2, false);
        assert_eq!(streamer_pose(&nif, 0.5).translation, [1.0, 0.0, 0.0]);
        let t = streamer_pose(&nif, 1.0);
        assert_eq!(t.translation, [2.0, 0.0, 0.0]);
        // Facing along +x.
        assert_eq!(t.rotation.map(|r| r[2]), [1.0, 0.0, 0.0]);
    }

    #[test]
    fn plays_keyframes_after_paths() {
        let t = streamer_pose(&path_model(0x32, 2, true), 1.0);
        assert_eq!((t.translation, t.scale), ([2.0, 0.0, 0.0], 2.0));
    }

    #[test]
    fn turns_flipped_x_followers_in_bevy() {
        // The lily fish's flags: its -x leads, its z stays up.
        let t = bevy_transform(&streamer_pose(&path_model(0x70, 0, false), 1.0));
        assert!((t.rotation * Vec3::X).distance(Vec3::NEG_X) < 1e-4);
        assert!((t.rotation * Vec3::Y).distance(Vec3::Y) < 1e-4);
    }

    #[test]
    fn squashes_nodes_onto_their_line() {
        // Only the z axis left, along the game's +x.
        let pose = nif::Transform {
            rotation: [[0.0, 0.0, 1.0], [0.0; 3], [0.0; 3]],
            ..nif::Transform::IDENTITY
        };
        let mut t = bevy_transform(&pose);
        squash(&mut t, &pose);
        let onto = |v: Vec3| t.transform_point(v);
        // The game's z is Bevy's y, and lands on the game's x, Bevy's x.
        assert!(onto(Vec3::Y).distance(Vec3::X) < 1e-3);
        assert!(onto(Vec3::X).length() < 1e-3 && onto(Vec3::Z).length() < 1e-3);
        let turned = nif::Transform::IDENTITY;
        let mut t = bevy_transform(&turned);
        squash(&mut t, &turned);
        assert_eq!(t, bevy_transform(&turned));
    }

    fn rig_node(name: &str, parent: Option<usize>, at: [f32; 3]) -> RigNode {
        RigNode {
            name: name.into(),
            parent,
            rest: nif::Transform {
                translation: at,
                ..nif::Transform::IDENTITY
            },
            faces_camera: false,
            turns_to_camera: false,
        }
    }

    #[test]
    fn a_vertex_whose_weights_arent_numbers_follows_the_first_bone() {
        let bone = |weights: &[(u16, f32)]| nif::Bone {
            transform: nif::Transform::IDENTITY,
            bound: [0.0; 4],
            weights: weights.to_vec(),
        };
        let bones = [bone(&[(0, 1.0)]), bone(&[(0, 3.0), (1, f32::NAN)])];
        let (indices, weights) = held(&bones, 2);
        assert_eq!(
            (indices[0][..2].to_vec(), weights[0]),
            (vec![1, 0], [0.75, 0.25, 0.0, 0.0])
        );
        assert_eq!((indices[1][0], weights[1]), (0, [1.0, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn skins_are_apart_from_their_bones_only_by_what_is_left_over() {
        let at = |translation: [f32; 3]| nif::Transform {
            translation,
            ..nif::Transform::IDENTITY
        };
        // Bound where it is: the skin's transform undoes the mesh's place.
        let (shape, skin) = (at([1.0, 2.0, 3.0]), at([-1.0, -2.0, -3.0]));
        assert_eq!(left_over(&shape, &skin, &nif::Transform::IDENTITY), None);
        // An owl modelled 10 up, bound at its bones.
        let up = at([0.0, 0.0, 10.0]);
        let left = left_over(&up, &nif::Transform::IDENTITY, &nif::Transform::IDENTITY);
        assert_eq!(left.map(|t| t.translation), Some([0.0, 0.0, 10.0]));
        // Measured from the skeleton's root, wherever that is.
        assert_eq!(left_over(&up, &nif::Transform::IDENTITY, &up), None);
    }

    #[test]
    fn nodes_facing_the_camera_turn_to_it_whatever_is_above_them() {
        let mut world = World::new();
        let camera = Transform::from_xyz(0.0, 50.0, 50.0).looking_at(Vec3::ZERO, Vec3::Y);
        world.spawn((camera, crate::camera::RtsCamera::new(Vec3::ZERO)));
        // A model turned about its up and tilted, its node 2 along x.
        let turned = Quat::from_rotation_y(1.0) * Quat::from_rotation_x(0.3);
        let root = world.spawn(Transform::from_rotation(turned)).id();
        let start = Transform::from_xyz(2.0, 0.0, 0.0).with_rotation(Quat::from_rotation_z(0.7));
        let node = world.spawn((start, FacesCamera, ChildOf(root))).id();
        world.run_system_once(face_camera).expect("runs");
        let local = *world.get::<Transform>(node).expect("node");
        assert_eq!(local.translation, start.translation);
        // In the world its game z (Bevy's y) points at the viewer, its game
        // y (Bevy's -z) up the screen and its x to the right.
        let rotation = turned * local.rotation;
        let close = |a: Vec3, b: Vec3| assert!(a.abs_diff_eq(b, 1e-5), "{a} vs {b}");
        close(rotation * Vec3::Y, camera.back().into());
        close(rotation * Vec3::NEG_Z, camera.up().into());
        close(rotation * Vec3::X, camera.right().into());
    }

    #[test]
    fn nodes_turning_to_the_camera_turn_only_about_their_parents_up() {
        let mut world = World::new();
        let camera = Transform::from_xyz(30.0, 50.0, 40.0).looking_at(Vec3::ZERO, Vec3::Y);
        world.spawn((camera, crate::camera::RtsCamera::new(Vec3::ZERO)));
        // A parent lying in the world as models do: its game y is Bevy's -z.
        let parent = Transform::from_xyz(2.0, 0.0, 0.0);
        let root = world.spawn((parent, GlobalTransform::from(parent))).id();
        let start = Transform::from_xyz(0.0, 0.0, 1.0).with_rotation(Quat::from_rotation_x(0.4));
        let node = world.spawn((start, TurnsToCamera, ChildOf(root))).id();
        world.run_system_once(turn_to_camera).expect("runs");
        let local = *world.get::<Transform>(node).expect("node");
        let close = |a: Vec3, b: Vec3| assert!(a.abs_diff_eq(b, 1e-5), "{a} vs {b}");
        // Its game y (Bevy's -z) is left where its parent's is.
        close(local.rotation * Vec3::NEG_Z, Vec3::NEG_Z);
        // Its game z (Bevy's y) points at the camera across that axis.
        let to = camera.translation - parent.translation - start.translation;
        close(
            local.rotation * Vec3::Y,
            Vec3::new(to.x, to.y, 0.0).normalize(),
        );
    }

    #[test]
    fn carried_skins_follow_their_bones_from_where_the_mesh_is() {
        let mut world = World::new();
        let at = |v: Vec3| GlobalTransform::from(Transform::from_translation(v));
        // The whole model stands at x = 100; the mesh's node is 10 above
        // the skeleton's root and a bone is 2 ahead of it.
        let root = world.spawn(at(Vec3::new(100.0, 0.0, 0.0))).id();
        let node = world.spawn(at(Vec3::new(100.0, 10.0, 0.0))).id();
        let bone = world.spawn(at(Vec3::new(100.0, 0.0, 2.0))).id();
        let stand_in = world.spawn(GlobalTransform::default()).id();
        world.spawn(Carried {
            root,
            node,
            below: Affine3A::IDENTITY,
            bones: vec![bone],
            stand_ins: vec![stand_in],
        });
        world.run_system_once(carry_skins).expect("runs");
        let placed = world.get::<GlobalTransform>(stand_in).expect("placed");
        assert!(
            placed
                .translation()
                .abs_diff_eq(Vec3::new(100.0, 10.0, 2.0), 1e-5)
        );
    }

    #[test]
    fn a_new_look_starts_what_was_playing_over_from_its_own_set() {
        let set = |attack| ClipSet {
            abilities: vec![("attack1".into(), still(attack))],
            ..idling(still(3.0))
        };
        let rig = Rig {
            looks: vec![("kneel".into(), set(0.5))],
            ..rig(Vec::new(), set(1.0))
        };
        let mut p = Playing::new(Arc::new(rig), Vec::new(), 2.0);
        p.use_ability("attack1");
        p.once.as_mut().unwrap().time = 0.4;
        p.set_look(Some("kneel"));
        assert_eq!(p.look, Some(0));
        assert_eq!(p.once.as_ref().map(|o| o.time), Some(0.0));
        assert_eq!(
            set_of(&p.rig, p.look)
                .once(p.once.as_ref().unwrap().clip)
                .length,
            0.5
        );
        // A look without its own set plays the plain one's, as does one
        // written in another case.
        for other in ["prone", "KNEEL"] {
            p.set_look(Some("kneel"));
            p.set_look(Some(other));
            assert_eq!((p.look, p.time), (None, 0.0), "{other}");
        }
    }

    #[test]
    fn it_idles_to_attack_from_the_start_after_each_shot() {
        let set = |idle| ClipSet {
            idles: vec![("idleattack".into(), still(idle))],
            abilities: vec![("attack1".into(), still(1.0))],
            ..idling(still(3.0))
        };
        let rig = Rig {
            looks: vec![("kneel".into(), set(0.25))],
            ..rig(Vec::new(), set(0.5))
        };
        let mut p = Playing::new(Arc::new(rig), Vec::new(), 2.0);
        let idling = |p: &Playing| {
            let set = set_of(&p.rig, p.look);
            set.idling(p.idling.as_deref()).length
        };
        p.use_ability("attack1");
        p.set_idle(Some("IdleAttack"));
        p.advance(1.0, true);
        assert!(!p.busy());
        assert_eq!((idling(&p), p.time), (0.5, 1.0));
        // Told the same again, it goes on.
        p.set_idle(Some("IdleAttack"));
        assert_eq!(p.time, 1.0);
        // The next shot starts it over.
        p.use_ability("attack1");
        p.advance(0.5, true);
        p.advance(0.5, true);
        assert!(p.time <= 0.5);
        // A new look has its own.
        p.set_look(Some("kneel"));
        assert_eq!(idling(&p), 0.25);
        // One it doesn't have is its idle, as is none.
        p.set_idle(Some("idlemeleeattack"));
        assert_eq!((idling(&p), p.time), (3.0, 0.0));
        p.advance(1.0, true);
        p.set_idle(None);
        assert_eq!((idling(&p), p.time), (3.0, 1.0));
    }

    #[test]
    fn move_animations_share_out_speeds_at_their_strides_midpoints() {
        // Walk then jog, as AA's infantry list them.
        assert_eq!(move_at([1.5, 2.5].into_iter(), 1.0), Some(0));
        assert_eq!(move_at([1.5, 2.5].into_iter(), 2.0), Some(0));
        assert_eq!(move_at([1.5, 2.5].into_iter(), 2.01), Some(1));
        assert_eq!(move_at([1.5, 2.5].into_iter(), 9.0), Some(1));
        // Set order, not sorted.
        assert_eq!(move_at([2.5, 1.5].into_iter(), 1.0), Some(0));
        // The same stride: the first up to it, the second above.
        assert_eq!(move_at([2.0, 2.0].into_iter(), 2.0), Some(0));
        assert_eq!(move_at([2.0, 2.0].into_iter(), 2.1), Some(1));
        assert_eq!(move_at([0.6].into_iter(), 5.0), Some(0));
        assert_eq!(move_at(std::iter::empty(), 1.0), None);
    }

    #[test]
    fn a_new_speed_changes_the_move_animation_without_restarting_it() {
        let own = ClipSet {
            moving: vec![(1.5, still(1.0)), (2.5, still(1.0))],
            ..idling(still(3.0))
        };
        let rig = rig(Vec::new(), own);
        let mut p = Playing::new(Arc::new(rig), Vec::new(), 0.0);
        p.scale = 2.0;
        // Walking at 1.5 a second, twice the size: half a stride a second.
        p.set_moving(Some(1.5));
        p.advance(1.0, true);
        assert_eq!(p.time, 0.5);
        // Jogging at 5 carries on from there, a stride a second.
        p.set_moving(Some(5.0));
        assert_eq!(p.time, 0.5);
        p.advance(0.5, true);
        assert_eq!(p.time, 1.0);
    }

    #[test]
    fn setting_off_ends_a_fidget_for_the_move_animation() {
        let own = ClipSet {
            moving: vec![(1.0, still(1.0))],
            abilities: vec![("fidget5".into(), still(10.0))],
            deaths: vec![("die1".into(), still(2.0))],
            ..idling(still(3.0))
        };
        let rig = rig(Vec::new(), own);
        let mut p = Playing::new(Arc::new(rig), Vec::new(), 2.0);
        assert!(p.use_ability("fidget5"));
        p.advance(1.0, true);
        p.set_moving(Some(4.0));
        assert!(!p.busy());
        assert_eq!(p.time, 0.0);
        // Nothing of it comes back once he stops.
        p.advance(0.5, true);
        p.set_moving(None);
        assert!(!p.busy());
        assert_eq!(p.time, 0.0);
        // A death isn't cut short.
        p.die(Some("die1"), 0.0);
        p.set_moving(Some(4.0));
        assert!(p.busy());
    }

    #[test]
    fn a_death_begun_before_its_drawn_is_as_far_through_as_the_time_since() {
        // `combat#paratrooper-dead-look`
        let own = ClipSet {
            deaths: vec![("die1".into(), still(3.0))],
            ..idling(still(3.0))
        };
        let rig = Arc::new(rig(Vec::new(), own));
        for (into, later) in [(0.9, 1.4), (3.9, 3.0)] {
            let mut p = Playing::new(rig.clone(), Vec::new(), 0.0);
            p.die(Some("die1"), into);
            p.advance(0.5, true);
            let time = p.once.as_ref().expect("still dying").time;
            assert!((time.min(3.0) - later).abs() < 1e-5, "{time}");
        }
    }

    #[test]
    fn what_plays_over_the_rest_plays_once_and_once_more_if_asked_meanwhile() {
        // `effects#object-animation-command`
        let ramp = Clip {
            channels: vec![Channel {
                node: 1,
                controller: Controller {
                    kind: ControllerKind::Keyframe,
                    next: None,
                    flags: 0,
                    frequency: 1.0,
                    phase: 0.0,
                    start: 0.0,
                    stop: 4.0,
                    target: None,
                    data: None,
                },
                keys: Moves::Keys(Keyframes {
                    translation: linear(&[(0.0, [0.0; 3]), (4.0, [4.0, 0.0, 0.0])]),
                    ..Default::default()
                }),
                hold: None,
            }],
            // Four seconds of keys in two.
            speed: 2.0,
            length: 2.0,
        };
        let nodes = vec![
            rig_node("Scene Root", None, [0.0; 3]),
            rig_node("Ramp", Some(0), [0.0; 3]),
        ];
        let own = ClipSet {
            moving: vec![(1.0, still(1.0))],
            ..idling(still(3.0))
        };
        let rig = Rig {
            own_file: true,
            over: vec![("Unload".into(), ramp)],
            ..rig(nodes, own)
        };
        let mut p = Playing::new(Arc::new(rig), Vec::new(), 0.0);
        let at = |p: &Playing| p.point("Ramp").unwrap().translation.x;
        // Where the model's own keyframes are is nothing to it.
        p.set_clock(Pace::default(), 0.0, Some(-50.0));
        p.play_over("Recoil1");
        assert!(p.over.is_empty());
        // Off screen it waits to be drawn.
        p.play_over("unload");
        p.advance(1.0, false);
        assert_eq!(p.over[0].time, None);
        p.advance(1.0, true);
        assert_eq!((p.over[0].time, at(&p)), (Some(0.0), 0.0));
        // Setting off doesn't cut it short, nor being asked again, however
        // often, start it over.
        p.set_moving(Some(1.0));
        p.play_over("Unload");
        p.play_over("Unload");
        p.advance(1.0, true);
        assert_eq!((p.over[0].time, at(&p)), (Some(1.0), 2.0));
        p.advance(1.0, true);
        assert_eq!(p.over[0].time, Some(0.0));
        // Once started it goes on off screen.
        p.advance(1.5, false);
        assert_eq!(p.over[0].time, Some(1.5));
        p.advance(1.0, true);
        assert_eq!((p.over[0].time, at(&p)), (None, 0.0));
        p.advance(1.0, true);
        assert_eq!(p.over[0].time, None);
    }

    #[test]
    fn turrets_turn_about_the_models_up_whatever_their_parents_lean() {
        let mut root = rig_node("Scene Root", None, [0.0; 3]);
        // Leaning over, as a node modelled on its side is.
        root.rest.rotation = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]];
        let rig = rig(
            vec![
                root,
                rig_node("Turret", Some(0), [0.0, 0.0, 1.0]),
                rig_node("Gun", Some(1), [2.0, 0.0, 0.0]),
            ],
            idling(still(1.0)),
        );
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<Time<Real>>();
        let joints: Vec<Entity> = (rig.nodes.iter())
            .map(|n| world.spawn(bevy_transform(&n.rest)).id())
            .collect();
        let mut p = Playing::new(Arc::new(rig), joints.clone(), 0.0);
        let gun = p.point("Gun").expect("has a gun");
        p.turn("turret", FRAC_PI_2);
        let aimed = p.point("Gun").expect("has a gun");
        let base = p.point("base").expect("always has one");
        let about = Transform::from_rotation(Quat::from_rotation_y(FRAC_PI_2));
        let pivot = p.point("Turret").expect("has a turret").translation;
        assert!(p.point("Scene Root") == Some(Transform::IDENTITY) && p.point("gun").is_none());
        world.spawn(p);
        world.run_system_once(play).expect("runs");
        let rotation = |e: Entity| world.get::<Transform>(e).expect("posed").rotation;
        let lean = rotation(joints[0]);
        let turned = lean * rotation(joints[1]);
        // The game's counter-clockwise from above is Bevy's about +y.
        let want = Quat::from_rotation_y(FRAC_PI_2) * lean;
        assert!(turned.abs_diff_eq(want, 1e-5));
        // What's on the turret goes round with it.
        assert!(base.rotation.abs_diff_eq(lean, 1e-5));
        assert!(aimed.rotation.abs_diff_eq(want, 1e-5));
        let swung = pivot + about.rotation * (gun.translation - pivot);
        assert!(aimed.translation.abs_diff_eq(swung, 1e-5));
        assert!(!aimed.translation.abs_diff_eq(gun.translation, 0.1));
    }

    #[test]
    fn rigs_off_screen_keep_their_time_and_are_posed_once_back_on() {
        use crate::screen::OnScreen;
        use std::time::Duration;
        // Its one node moves 2 along the game's x a second.
        let idle = Clip {
            channels: vec![Channel {
                node: 0,
                controller: Controller {
                    kind: ControllerKind::Keyframe,
                    next: None,
                    flags: 0,
                    frequency: 1.0,
                    phase: 0.0,
                    start: 0.0,
                    stop: 2.0,
                    target: None,
                    data: None,
                },
                keys: Moves::Keys(Keyframes {
                    translation: linear(&[(0.0, [0.0; 3]), (2.0, [4.0, 0.0, 0.0])]),
                    ..Default::default()
                }),
                hold: None,
            }],
            speed: 1.0,
            length: 2.0,
        };
        let rig = rig(vec![rig_node("Scene Root", None, [0.0; 3])], idling(idle));
        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<Time<Real>>();
        let placed = Transform::from_xyz(10.0, 0.0, 0.0);
        let root = (world.spawn((placed, GlobalTransform::from(placed), OnScreen(false)))).id();
        let joint = (world.spawn((
            Transform::IDENTITY,
            GlobalTransform::IDENTITY,
            ChildOf(root),
        )))
        .id();
        world
            .entity_mut(root)
            .insert(Playing::new(Arc::new(rig), vec![joint], 0.0));
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs(1));
        world.run_system_once(play).expect("runs");
        let local = |world: &World| *world.get::<Transform>(joint).expect("joint");
        assert_eq!(local(&world), Transform::IDENTITY);
        assert_eq!(world.get::<Playing>(root).map(|p| p.time), Some(1.0));
        // Back on screen, it shows where its clock has got to, placed in
        // the world in the same frame.
        world.entity_mut(root).insert(OnScreen(true));
        world.run_system_once(catch_up).expect("runs");
        let want = bevy_transform(&nif::Transform {
            translation: [2.0, 0.0, 0.0],
            ..nif::Transform::IDENTITY
        });
        assert_eq!(local(&world), want);
        let global = world.get::<GlobalTransform>(joint).expect("placed");
        assert_eq!(global.translation(), placed.translation + want.translation);
        // With no time passing, it's left as it is.
        world.resource_mut::<Time>().advance_by(Duration::ZERO);
        world.entity_mut(joint).insert(Transform::IDENTITY);
        world.run_system_once(play).expect("runs");
        assert_eq!(local(&world), Transform::IDENTITY);
    }

    #[test]
    fn rigs_back_on_screen_face_the_camera_as_every_frame() {
        use crate::screen::OnScreen;
        let mut lean = rig_node("Scene Root", None, [0.0; 3]);
        lean.rest.rotation = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]];
        let rig = rig(
            vec![lean, rig_node("Plane01", Some(0), [2.0, 0.0, 0.0])],
            idling(still(1.0)),
        );
        let mut world = World::new();
        let camera = Transform::from_xyz(0.0, 50.0, 50.0).looking_at(Vec3::ZERO, Vec3::Y);
        world.spawn((camera, crate::camera::RtsCamera::new(Vec3::ZERO)));
        let placed = Transform::from_rotation(Quat::from_rotation_y(1.0));
        let root = (world.spawn((placed, GlobalTransform::from(placed), OnScreen(true)))).id();
        let top = (world.spawn((
            Transform::IDENTITY,
            GlobalTransform::IDENTITY,
            ChildOf(root),
        )))
        .id();
        let plane = world
            .spawn((
                Transform::IDENTITY,
                GlobalTransform::IDENTITY,
                FacesCamera,
                ChildOf(top),
            ))
            .id();
        world
            .entity_mut(root)
            .insert(Playing::new(Arc::new(rig), vec![top, plane], 0.0));
        world.run_system_once(catch_up).expect("runs");
        let caught = *world.get::<Transform>(plane).expect("plane");
        world.run_system_once(face_camera).expect("runs");
        let faced = *world.get::<Transform>(plane).expect("plane");
        assert!(caught.rotation.abs_diff_eq(faced.rotation, 1e-6));
        assert_eq!(caught.translation, faced.translation);
        // Placed in the world as it now stands.
        let global = world.get::<GlobalTransform>(plane).expect("placed");
        let top = *world.get::<Transform>(top).expect("top");
        let want = placed.mul_transform(top).mul_transform(caught);
        assert!(global.translation().abs_diff_eq(want.translation, 1e-5));
    }

    #[test]
    fn clips_move_the_first_node_of_a_name() {
        let nodes = Nodes {
            nodes: vec![
                rig_node("Scene Root", None, [0.0; 3]),
                rig_node("Gun", Some(0), [0.0; 3]),
                rig_node("Gun", Some(1), [0.0; 3]),
            ],
            index: HashMap::new(),
            shapes: Vec::new(),
            frames: Frames::default(),
        };
        let kf = Nif {
            objects: vec![
                Object::Sequence(nif::Sequence {
                    name: "idle".into(),
                    accumulation_root: String::new(),
                    text_keys: None,
                    blocks: vec![nif::ControlledBlock {
                        target: "Gun".into(),
                        controller: Some(1),
                    }],
                }),
                Object::Controller(Controller {
                    kind: ControllerKind::Keyframe,
                    next: None,
                    flags: 8,
                    frequency: 1.0,
                    phase: 0.0,
                    start: 0.0,
                    stop: 1.0,
                    target: None,
                    data: Some(2),
                }),
                Object::Keyframes(Keyframes::default()),
            ],
            roots: vec![Some(0)],
            incomplete: None,
        };
        let clip = nodes.clip(&kf, 1.0).expect("a clip");
        assert_eq!(
            clip.channels.iter().map(|c| c.node).collect::<Vec<_>>(),
            [1]
        );
    }

    #[test]
    fn points_are_found_first_from_the_top_with_the_top_as_base() {
        let nodes = Nodes {
            nodes: vec![
                rig_node("Scene Root", None, [0.0, 0.0, 1.0]),
                rig_node("Gun", Some(0), [2.0, 0.0, 0.0]),
                rig_node("base", Some(1), [0.0, 3.0, 0.0]),
                rig_node("Gun", Some(0), [9.0, 0.0, 0.0]),
            ],
            index: HashMap::new(),
            shapes: Vec::new(),
            frames: Frames::default(),
        };
        let points = nodes.points();
        let at = |name: &str| points.get(name).map(|t| t.translation);
        assert_eq!(at("Scene Root"), Some([0.0; 3]));
        assert_eq!(at("base"), Some([0.0, 0.0, 1.0]));
        assert_eq!(at("Gun"), Some([2.0, 0.0, 1.0]));
        assert_eq!(at("gun"), None);
    }

    /// The corners of the box round the skinned shape `name` of a model
    /// playing its own file's animation, `t` seconds in, in game space.
    fn skinned_box(nif: &Nif, name: &str, t: f32) -> [Vec3; 2] {
        let nodes = Nodes::new(nif);
        let clip = nodes.own_clip(nif, false).expect("animated");
        let mut placed: Vec<nif::Transform> = Vec::new();
        for (i, n) in nodes.nodes.iter().enumerate() {
            let channels = clip.channels.iter().filter(|c| c.node == i);
            let own = pose(channels, n.rest, t, Some(0.0));
            placed.push(n.parent.map_or(own, |p| placed[p].then(&own)));
        }
        let (drawn, shape) = (nodes.shapes.iter())
            .filter_map(|s| Some((s, nif.get_as::<nif::Shape>(Some(s.shape))?)))
            .find(|(_, s)| s.av.name == name)
            .expect("has the shape");
        let skin = nif.get_as::<nif::SkinInstance>(shape.skin).unwrap();
        let data = nif.get_as::<nif::SkinData>(skin.data).unwrap();
        let positions = &nif.get_as::<nif::Geometry>(shape.data).unwrap().positions;
        let at = |r: nif::Ref| placed[nodes.index[&r.unwrap()]];
        // From the skeleton's root to where the mesh is, as [`carry_skins`].
        let carry = (placed[drawn.node].then(&shape.av.transform))
            .then(&data.transform)
            .then(&at(skin.skeleton_root).inverse());
        let mut points = vec![Vec3::ZERO; positions.len()];
        for (bone, &node) in data.bones.iter().zip(&skin.bones) {
            let bound = carry.then(&at(node)).then(&bone.transform);
            for &(v, w) in &bone.weights {
                points[v as usize] += w * Vec3::from(bound.apply(positions[v as usize]));
            }
        }
        let low = points.iter().copied().fold(Vec3::MAX, Vec3::min);
        [low, points.iter().copied().fold(Vec3::MIN, Vec3::max)]
    }

    /// `deliveries#parachute-opens`. Needs AA in the folder `AA_INSTALL`
    /// names; without it, it passes having checked nothing.
    #[test]
    fn a_parachute_starts_packed_and_opens_in_a_second() {
        let Some(install) = std::env::var_os("AA_INSTALL") else {
            eprintln!("skipped: set AA_INSTALL");
            return;
        };
        let game = data::GameData::open(std::path::Path::new(&install)).expect("opens");
        let path = "Units/GER/GERParatrooper/GERParatrooperFalling.nif";
        let nif = Nif::parse(&game.read(path).expect("there")).expect("reads");
        for (t, width, top) in [(0.3, 0.3, 2.2), (1.0, 2.7, 4.8)] {
            let [low, high] = skinned_box(&nif, "Parachute", t);
            let across = high.x - low.x;
            assert!((across - width).abs() < 0.1, "{across} across at {t}");
            assert!((high.z - top).abs() < 0.1, "top at {} at {t}", high.z);
        }
        // Once it has played, it holds its last pose.
        let end = skinned_box(&nif, "Parachute", 6.67);
        let after = skinned_box(&nif, "Parachute", 60.0);
        assert!((end[1] - after[1]).length() < 0.01, "{end:?} {after:?}");
    }
}
