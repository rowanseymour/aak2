//! Reading the game's pictures and glyphs.

use std::collections::HashMap;

use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use tgdata::{GameData, Id};
use tgrender::textures;

/// The glyph that marks a side wherever it's named, as the game's font
/// draws it: a grey image, drawn in the side's colour.
#[derive(Resource, Clone, Default)]
pub struct Gem(pub Option<Handle<Image>>);

/// How big the font draws the [`Gem`].
pub const GEM: f32 = 17.0;

/// Loads the [`Gem`].
pub fn load_gem(
    data: Res<crate::Data>,
    formats: Option<Res<bevy::image::CompressedImageFormatSupport>>,
    mut images: ResMut<Assets<Image>>,
    mut gem: ResMut<Gem>,
) {
    let formats = formats.map(|f| f.0).unwrap_or_default();
    let image = data.0.side_glyph().and_then(|name| {
        let path = format!("{}/{name}.png", GLYPH_DIR);
        read_image(&data.0, &path, formats)
    });
    gem.0 = image.map(|i| images.add(i));
}

/// A side's mark: the [`Gem`] in its colour, laid out as `node`, or a
/// block of the colour where the game has no gem.
pub fn side_mark(gem: &Gem, rgb: [f32; 3], node: Node) -> impl Bundle {
    (
        node,
        ImageNode {
            image: gem.0.clone().unwrap_or_default(),
            color: Color::srgb_from_array(rgb),
            ..default()
        },
        Pickable::IGNORE,
    )
}

/// Where the game's font keeps the images of the glyphs it draws
/// resources with.
pub(crate) const GLYPH_DIR: &str = "Fonts/medium/1280";

/// The image at `path` in the game's data, decoded.
pub fn read_image(
    game: &GameData,
    path: &str,
    formats: bevy::image::CompressedImageFormats,
) -> Option<Image> {
    textures::read(game, path, formats, true)
}

/// The pictures read from the game's data for a match, each decoded once,
/// by path, so whatever shows the same picture, in either interface,
/// shares it.
#[derive(Resource)]
pub struct ImageCache {
    formats: bevy::image::CompressedImageFormats,
    known: HashMap<String, Option<Handle<Image>>>,
}

impl ImageCache {
    pub fn setup(mut commands: Commands, formats: Res<CompressedImageFormatSupport>) {
        commands.insert_resource(ImageCache {
            formats: formats.0,
            known: HashMap::new(),
        });
    }

    /// Lets go of the pictures once a match is over, rather than keep them
    /// on the menus.
    pub fn forget(mut cache: ResMut<ImageCache>) {
        cache.known.clear();
    }

    /// The picture at `path` in the game's data, if it's there to decode.
    pub fn get(
        &mut self,
        game: &GameData,
        images: &mut Assets<Image>,
        path: &str,
    ) -> Option<Handle<Image>> {
        if let Some(known) = self.known.get(path) {
            return known.clone();
        }
        let image = read_image(game, path, self.formats).map(|i| images.add(i));
        self.known.insert(path.to_string(), image.clone());
        image
    }
}

/// `image` as eight-bit RGBA, for reading or changing its pixels.
pub(crate) fn rgba8(image: &Image) -> Option<Image> {
    match image.texture_descriptor.format {
        TextureFormat::Rgba8UnormSrgb | TextureFormat::Rgba8Unorm => Some(image.clone()),
        _ => image.convert(TextureFormat::Rgba8UnormSrgb),
    }
}

/// Whether every pixel of `image` is see-through, as some of the data's
/// pictures are where there's nothing to show.
pub(crate) fn clear(image: &Image) -> bool {
    let pixels = rgba8(image).and_then(|i| i.data);
    pixels.is_some_and(|p| p.as_chunks::<4>().0.iter().all(|p| p[3] == 0))
}

/// Each resource's glyph, by the resource's id.
pub(crate) fn glyphs(
    game: &GameData,
    images: &mut Assets<Image>,
    cache: &mut ImageCache,
) -> HashMap<Id, Handle<Image>> {
    let resources = game.resources();
    let glyphs = resources.iter().filter_map(|r| {
        let path = format!("{GLYPH_DIR}/{}.png", r.glyph.as_ref()?);
        Some((r.id.clone(), cache.get(game, images, &path)?))
    });
    glyphs.collect()
}

/// The paths of our own interface's icons for resources, by the
/// resource's id: those the data names that are there to draw.
pub(crate) fn resource_icons(game: &GameData) -> HashMap<Id, String> {
    let mut icons = game.resource_icons();
    icons.retain(|resource, path| {
        let there = game.exists(path);
        if !there {
            warn!("{resource}'s icon: no {path} in the data");
        }
        there
    });
    icons
}
