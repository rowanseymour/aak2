//! Plain lines in the world, one pixel thick however near or far, in one
//! flat colour.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;

use crate::MapAssets;

/// What lines so far are drawn with.
#[derive(Default)]
pub struct LineCache {
    line: Option<Handle<Mesh>>,
    /// By their colours' bits.
    materials: HashMap<[u32; 3], Handle<StandardMaterial>>,
}

impl MapAssets<'_> {
    /// What draws a line of `colour`, placed by [`along`].
    pub fn line(&mut self, cache: &mut LineCache, colour: [f32; 3]) -> impl Bundle + use<> {
        let line = cache.line.get_or_insert_with(|| {
            let ends = vec![[0.0; 3], [0.0, 0.0, -1.0]];
            let mesh = Mesh::new(PrimitiveTopology::LineList, RenderAssetUsages::all());
            self.meshes
                .add(mesh.with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, ends))
        });
        let material = cache
            .materials
            .entry(colour.map(f32::to_bits))
            .or_insert_with(|| {
                self.materials.standard.add(StandardMaterial {
                    base_color: crate::stored::rgb(colour),
                    unlit: true,
                    fog_enabled: false,
                    ..default()
                })
            });
        (
            Mesh3d(line.clone()),
            MeshMaterial3d(material.clone()),
            NotShadowCaster,
            NotShadowReceiver,
            Pickable::IGNORE,
        )
    }
}

/// Places a line with its head at `head`, the rest of it `length` back
/// from there along `heading`.
pub fn along(head: Vec3, heading: Vec3, length: f32) -> Transform {
    Transform {
        translation: head,
        rotation: Quat::from_rotation_arc(Vec3::Z, heading.normalize_or(Vec3::Z)),
        // Not quite none, which would leave it with no inverse.
        scale: Vec3::new(1.0, 1.0, length.max(1e-4)),
    }
}
