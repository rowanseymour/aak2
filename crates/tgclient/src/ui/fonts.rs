//! The interface's fonts, and text in them.

use bevy::asset::uuid_handle;
use bevy::prelude::*;
use bevy::text::{Font as Face, FontSource};
use tgdata::GameData;

use super::theme::Ink;

/// How big a run of text is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Font {
    /// The small print in the interface over the map.
    Small,
    /// The interface over the map.
    Hud,
    /// What heads the interface over the map.
    HudTitle,
    /// The menus.
    Body,
    /// What heads a part of a menu.
    Heading,
    /// A question a dialog asks.
    Question,
    /// The menus' main buttons.
    Large,
    /// What heads a whole screen.
    Title,
}

impl Font {
    pub const fn px(self) -> f32 {
        match self {
            Font::Small => 13.0,
            Font::Hud => 14.0,
            Font::HudTitle => 15.0,
            Font::Body => 16.0,
            Font::Heading => 18.0,
            Font::Question => 20.0,
            Font::Large => 24.0,
            Font::Title => 26.0,
        }
    }

    /// The face it's set in: the logo's lettering, its stencil where it's
    /// big enough to keep its letters whole, a face drawn to stay readable
    /// at the small sizes of the interface over the map and of hints, and
    /// the same family's plain cut elsewhere.
    fn source(self) -> FontSource {
        match self {
            Font::Heading | Font::Large | Font::Title => FontSource::Handle(STENCIL),
            Font::Small | Font::Hud | Font::HudTitle => FontSource::Handle(HUD),
            _ => FontSource::Handle(PLAIN),
        }
    }
}

const STENCIL: Handle<Face> = uuid_handle!("8ce28202-5c4b-41aa-b4eb-656a8714c917");
const PLAIN: Handle<Face> = uuid_handle!("f5c773eb-4ca7-4c04-80e4-2f691862ea4e");
/// The face of small text: the interface over the map's, which an interface
/// may set in another in place of, and hints'.
pub const HUD: Handle<Face> = uuid_handle!("c36b3287-1c7b-4378-b32a-61c4bce2710a");

/// The faces [`STENCIL`], [`PLAIN`] and [`HUD`] are, from this project's
/// own data, as the `[Font]`s of these `ids`.
const STENCIL_IDS: &str = "modern_stencil";
const PLAIN_IDS: &str = "modern_plain";
const HUD_IDS: &str = "modern_hud";

/// The interface's faces, as their files' bytes.
#[derive(Resource)]
pub struct Faces {
    stencil: Vec<u8>,
    plain: Vec<u8>,
    hud: Vec<u8>,
}

impl Faces {
    /// Reads the faces from `game`, or says which isn't there.
    pub fn read(game: &GameData) -> Result<Faces, String> {
        let face = |ids: &str| {
            let file = game.font(ids).and_then(|f| f.face?.file);
            file.and_then(|f| game.read(&f))
                .ok_or_else(|| format!("no font {ids} in this project's data"))
        };
        Ok(Faces {
            stencil: face(STENCIL_IDS)?,
            plain: face(PLAIN_IDS)?,
            hud: face(HUD_IDS)?,
        })
    }
}

pub(super) fn faces(faces: Res<Faces>, mut fonts: ResMut<Assets<Face>>) {
    let faces = [
        (STENCIL, &faces.stencil),
        (PLAIN, &faces.plain),
        (HUD, &faces.hud),
    ];
    for (handle, bytes) in faces {
        // Never fails for a fixed handle.
        let _ = fonts.insert(handle.id(), Face::from_bytes(bytes.clone()));
    }
}

pub fn font(font: Font) -> TextFont {
    TextFont {
        font: font.source(),
        font_size: FontSize::Px(font.px()),
        ..default()
    }
}

/// Text that the pointer passes through, coloured by what's added to it.
fn words(words: impl Into<String>, size: Font) -> impl Bundle {
    (Text::new(words), font(size), Pickable::IGNORE)
}

/// Looks up the game's text by key, falling back to the given words where
/// its strings lack that key.
pub fn said(strings: &tgdata::Strings) -> impl Fn(&str, &str) -> String + Copy + '_ {
    |key, or| strings.or(key, or)
}

/// Text in one of the theme's [`Ink`]s.
pub fn label(words: impl Into<String>, size: Font, ink: Ink) -> impl Bundle {
    (self::words(words, size), ink)
}

/// Text in a colour of its own, which the theme leaves alone, such as a
/// side's.
pub fn coloured(words: impl Into<String>, size: Font, colour: Color) -> impl Bundle {
    (self::words(words, size), TextColor(colour))
}

/// A name with the key that gives what it names marked in it: what
/// comes before the key, the key, and what comes after.
#[derive(Component, Clone, PartialEq, Eq, Default, Debug)]
pub struct Marked {
    pub before: String,
    pub key: String,
    pub after: String,
}

impl Marked {
    /// A name with no key to mark.
    pub fn plain(name: impl Into<String>) -> Self {
        Marked {
            before: name.into(),
            ..default()
        }
    }
}

/// A [`label`] of a name with its key marked.
pub fn marked(parent: &mut ChildSpawnerCommands, name: &Marked, size: Font, ink: Ink) {
    let line = label(name.before.clone(), size, ink);
    parent.spawn(line).with_children(|line| {
        line.spawn((TextSpan::new(name.key.clone()), font(size), Ink::Key));
        line.spawn((TextSpan::new(name.after.clone()), font(size), ink));
    });
}

/// A [`label`] in [`Ink::Body`].
pub fn text(words: impl Into<String>, size: Font) -> impl Bundle {
    label(words, size, Ink::Body)
}
