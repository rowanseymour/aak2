//! Models painted in their owner's colour where the model marks a mesh for
//! it: the texture's see-through texels show the colour instead. They're
//! lit as [`crate::lit`] lights them.

use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;

use crate::models::Animated;

pub type TeamMaterial = ExtendedMaterial<StandardMaterial, Team>;

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct Team {
    /// Stored rgb (see [`crate::stored`]); w unused.
    #[uniform(100)]
    pub colour: Vec4,
    /// As [`crate::lit::Lit::ambient`].
    #[uniform(101)]
    pub ambient: Vec4,
}

impl Team {
    pub fn new([r, g, b]: [f32; 3], ambient: Vec3) -> Self {
        Team {
            colour: Vec4::new(r, g, b, 1.0),
            ambient: ambient.extend(0.0),
        }
    }
}

impl MaterialExtension for Team {
    fn fragment_shader() -> ShaderRef {
        "embedded://tgrender/team.wesl".into()
    }
}

/// Whether a shape is one the owner's colour shows through.
pub(crate) fn marked(nif: &nif::Nif, shape: &nif::SceneObject) -> bool {
    nif.extra_flag(shape, "RepColor")
}

/// Draws the meshes of the model under the entity this is on in their own
/// colours multiplied by this one, for as long as it's there.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
pub struct Tint(pub [f32; 3]);

/// On a mesh drawn tinted: the tint, the material it's drawn in without
/// it, and the mesh's own copy, recoloured as the tint changes.
#[derive(Component)]
pub struct Tinted<M: Material>(pub(crate) Tint, pub(crate) Handle<M>, pub(crate) Handle<M>);

/// A material whose colour a [`Tint`] can multiply.
pub(crate) trait Tintable: Material + Clone {
    /// Multiplies each of its colours' channels by `by`'s.
    fn multiply(&mut self, by: [f32; 3]);
}

/// `colour` with its channels multiplied by `by`'s.
fn times(colour: Color, [r, g, b]: [f32; 3]) -> Color {
    let c = colour.to_linear();
    LinearRgba::new(c.red * r, c.green * g, c.blue * b, c.alpha).into()
}

impl Tintable for StandardMaterial {
    fn multiply(&mut self, by: [f32; 3]) {
        self.base_color = times(self.base_color, by);
        self.emissive = times(self.emissive.into(), by).to_linear();
    }
}

impl Tintable for TeamMaterial {
    fn multiply(&mut self, by: [f32; 3]) {
        self.base.multiply(by);
        // The owner's colour shows where the texture doesn't, so it's
        // tinted too.
        self.extension.colour *= Vec3::from(by).extend(1.0);
    }
}

impl Tintable for crate::lit::LitMaterial {
    fn multiply(&mut self, by: [f32; 3]) {
        self.base.multiply(by);
    }
}

/// A copy of a material with its colour multiplied by a tint.
pub(crate) fn tinted<M: Tintable>(plain: &M, Tint(by): Tint) -> M {
    let mut copy = plain.clone();
    copy.multiply(by);
    copy
}

/// Draws the meshes under a [`Tint`] in copies of their materials,
/// recoloured as the tint changes, and in their own again once it's gone.
/// Meshes whose animations change their materials keep them, as a copy
/// would stand still.
#[allow(clippy::type_complexity)]
pub(crate) fn tint<M: Tintable>(
    mut commands: Commands,
    roots: Query<(Entity, &Tint)>,
    children: Query<&Children>,
    plain: Query<(&MeshMaterial3d<M>, Option<&Animated>), Without<Tinted<M>>>,
    mut drawn: Query<(Entity, &mut Tinted<M>, &MeshMaterial3d<M>)>,
    parents: Query<&ChildOf>,
    mut materials: ResMut<Assets<M>>,
) {
    for (root, &tint) in &roots {
        for e in children.iter_descendants(root) {
            let Ok((material, animated)) = plain.get(e) else {
                continue;
            };
            if animated.is_some_and(Animated::paints) {
                continue;
            }
            let Some(copy) = materials.get(&material.0).map(|m| tinted(m, tint)) else {
                continue;
            };
            let copy = materials.add(copy);
            let marker = Tinted(tint, material.0.clone(), copy.clone());
            commands.entity(e).insert((MeshMaterial3d(copy), marker));
        }
    }
    for (e, mut marker, now) in &mut drawn {
        // Given another material since, it keeps that one, to be tinted
        // afresh if it's still to be.
        if now.0 != marker.2 {
            commands.entity(e).remove::<Tinted<M>>();
            continue;
        }
        let under = parents.iter_ancestors(e).find_map(|a| roots.get(a).ok());
        let recoloured = match under {
            Some((_, &t)) if t == marker.0 => continue,
            Some((_, &t)) => materials.get(&marker.1).map(|m| (t, tinted(m, t))),
            None => None,
        };
        match recoloured {
            Some((t, copy)) => {
                if let Some(mut drawn) = materials.get_mut(&marker.2) {
                    *drawn = copy;
                }
                marker.0 = t;
            }
            None => {
                let plain = MeshMaterial3d(marker.1.clone());
                commands.entity(e).insert(plain).remove::<Tinted<M>>();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn tinted_meshes_are_recoloured_in_place_and_untinted_at_once() {
        let mut world = World::new();
        let mut materials = Assets::<StandardMaterial>::default();
        let plain = materials.add(StandardMaterial::from_color(LinearRgba::WHITE));
        world.insert_resource(materials);
        let root = world.spawn(Tint([0.5, 0.5, 0.5])).id();
        let mesh = world
            .spawn((MeshMaterial3d(plain.clone()), ChildOf(root)))
            .id();
        let run = |world: &mut World| {
            world
                .run_system_once(tint::<StandardMaterial>)
                .expect("runs");
        };
        let drawn = |world: &World| {
            let handle = &world
                .get::<MeshMaterial3d<StandardMaterial>>(mesh)
                .unwrap()
                .0;
            let materials = world.resource::<Assets<StandardMaterial>>();
            (
                handle.clone(),
                materials.get(handle).unwrap().base_color.to_linear().red,
            )
        };

        run(&mut world);
        let (copy, red) = drawn(&world);
        assert_ne!(copy, plain);
        assert_eq!(red, 0.5);

        // A new strength recolours the same copy, never showing the plain
        // material between.
        world.entity_mut(root).insert(Tint([0.25, 0.25, 0.25]));
        run(&mut world);
        assert_eq!(drawn(&world), (copy.clone(), 0.25));

        world.entity_mut(root).remove::<Tint>();
        run(&mut world);
        assert_eq!(drawn(&world), (plain, 1.0));
        assert!(world.get::<Tinted<StandardMaterial>>(mesh).is_none());
    }

    #[test]
    fn a_tint_reaches_the_owners_colour() {
        let plain = TeamMaterial {
            base: StandardMaterial::from_color(LinearRgba::WHITE),
            extension: Team::new([0.8, 0.4, 1.0], Vec3::ONE),
        };
        let copy = tinted(&plain, Tint([0.5, 1.0, 0.25]));
        assert_eq!(copy.extension.colour, Vec4::new(0.4, 0.4, 0.25, 1.0));
        assert_eq!(copy.base.base_color.to_linear().blue, 0.25);
    }

    #[test]
    fn a_tint_colours_what_glows() {
        let plain = StandardMaterial {
            emissive: LinearRgba::new(1.0, 1.0, 1.0, 0.0),
            ..default()
        };
        let copy = tinted(&plain, Tint([0.5, 1.0, 0.25]));
        assert_eq!(copy.emissive, LinearRgba::new(0.5, 1.0, 0.25, 0.0));
    }
}
