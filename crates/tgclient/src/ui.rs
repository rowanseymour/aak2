//! The interface's look, and the pieces screens are built from. Screens say
//! what part each colour plays, as a [`Surface`], [`Ink`] or [`Edge`], and
//! [`Theme`] says what that looks like, so changing the theme restyles the
//! whole interface, even while it's up. [`Shade`] and [`Meter`] do the same
//! for pictures and bars.

use std::collections::HashMap;

use bevy::asset::uuid_handle;
use bevy::ecs::observer::IntoEntityObserver;
use bevy::ecs::system::SystemParam;
use bevy::image::CompressedImageFormatSupport;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::text::{Font as Face, FontSource};
use bevy::ui::{ComputedStackIndex, RelativeCursorPosition};
use bevy::ui_widgets::{
    Button, Slider, SliderRange, SliderStep, SliderThumb, SliderValue, TrackClick,
};

use tgdata::{GameData, Id};
use tgrender::textures;

use crate::sound::Sounds;

pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Theme>()
            .init_resource::<Hinted>()
            .init_resource::<Tooltips>()
            .add_systems(Startup, (faces, spawn_hint))
            .add_systems(Update, hint)
            // Before layout, which a meter's fill width and a slider's
            // thumb feed, so that what's spawned in Update is drawn right
            // from its first frame.
            .add_systems(
                PostUpdate,
                (
                    // After Update, where switches are set, so a box is
                    // ticked from the frame its switch is.
                    tick.before(paint).before(ink).before(edge),
                    // So a button laid out again is drawn as chosen from
                    // its first frame, not as idle for one.
                    highlight.before(tick).before(paint).before(edge),
                    paint,
                    ink,
                    edge,
                    shade,
                    fill,
                    place_thumbs,
                )
                    .before(bevy::ui::UiSystems::Prepare),
            )
            .add_observer(click);
    }
}

/// What the interface looks like.
#[derive(Resource, Clone, Debug)]
pub struct Theme {
    /// What every surface is shaded from.
    pub tint: Color,
    /// What surfaces are lit toward, and the colour of plain text.
    pub light: Color,
    /// What stands out from the surfaces: a chosen button, a frame to read
    /// inside.
    pub accent: Color,
    /// What marks something as switched on, such as the order being aimed.
    pub lit: Color,
    /// The data's colour for a figure that's gone short; [`Ink::Warn`]'s
    /// without one.
    pub short: Option<Color>,
    /// The data's colour for the key that gives what a name names.
    pub key: Option<Color>,
}

impl Default for Theme {
    fn default() -> Self {
        Theme::from(Palette {
            tint: Color::srgb_u8(0x14, 0x14, 0x14),
            light: Color::srgb_u8(0xdc, 0xdc, 0xdc),
            accent: Color::srgb(0.6, 0.6, 0.6),
        })
    }
}

impl Theme {
    /// The theme `look` gives, with the default's colours where it gives
    /// none.
    pub fn of(look: &tgdata::defs::ModernInterface) -> Theme {
        let default = Theme::default();
        let colour = |c: Option<[f32; 3]>, or: Color| c.map_or(or, Color::srgb_from_array);
        Theme::from(Palette {
            tint: colour(look.tint, default.tint),
            light: colour(look.light, default.light),
            accent: colour(look.accent, default.accent),
        })
    }
}

/// The colours a [`Theme`] is made from that the data chooses.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// The theme's [`Theme::tint`].
    pub tint: Color,
    /// The theme's [`Theme::light`].
    pub light: Color,
    /// The theme's [`Theme::accent`].
    pub accent: Color,
}

impl From<Palette> for Theme {
    fn from(
        Palette {
            tint,
            light,
            accent,
        }: Palette,
    ) -> Self {
        Theme {
            tint,
            light,
            accent,
            lit: crate::marks::OWN,
            short: None,
            key: None,
        }
    }
}

impl Theme {
    pub fn surface(&self, surface: Surface) -> Color {
        let see_through = |alpha: f32| self.tint.with_alpha(alpha);
        let lit = |by: f32| mix(self.tint, self.light, by);
        match surface {
            Surface::Solid => self.tint,
            Surface::Hud => see_through(0.92),
            Surface::Popup => see_through(0.7),
            Surface::Slot => see_through(0.75),
            Surface::Scrim => see_through(0.7),
            Surface::Panel => lit(0.07),
            Surface::Track => lit(0.1),
            Surface::Button => lit(0.12),
            Surface::Hovered => lit(0.3),
            Surface::Chosen => mix(self.tint, self.accent, 1.0 / 3.0),
            Surface::ItemHovered => self.surface(Surface::Hovered).with_alpha(ITEM_ALPHA),
            Surface::ItemChosen => self.surface(Surface::Chosen).with_alpha(ITEM_ALPHA),
            Surface::Accent => self.accent,
            Surface::Inert => lit(0.12).with_alpha(0.5),
            Surface::Flash => FLASH.with_alpha(0.6),
            Surface::Clear => Color::NONE,
        }
    }

    pub fn ink(&self, ink: Ink) -> Color {
        match ink {
            Ink::Body => self.light,
            Ink::Help => mix(self.tint, self.light, 0.8),
            Ink::Muted => mix(self.tint, self.light, 0.45),
            Ink::Warn => Color::srgb(1.0, 0.75, 0.3),
            Ink::Short => self.short.unwrap_or_else(|| self.ink(Ink::Warn)),
            Ink::Gain => Color::srgb(0.62, 0.75, 0.42),
            Ink::Key => self.key.unwrap_or(Color::srgb(1.0, 1.0, 0.0)),
        }
    }

    pub fn edge(&self, edge: Edge) -> Color {
        match edge {
            Edge::Border => mix(self.tint, self.light, 0.45),
            Edge::Card => mix(self.tint, self.light, 0.25),
            Edge::Accent => self.accent,
            Edge::Clear => Color::NONE,
            Edge::Hovered => self.light,
            Edge::Lit => self.lit,
        }
    }

    pub fn shade(&self, shade: Shade) -> Color {
        match shade {
            Shade::Full => Color::WHITE,
            Shade::Dimmed => Color::srgb(0.35, 0.35, 0.35),
            Shade::Dark => Color::srgb(0.2, 0.2, 0.2),
            Shade::Faint => Color::srgb(0.6, 0.6, 0.6),
            // Over full brightness, to wash the picture out towards the
            // flash's colour.
            Shade::Flash => Color::srgb(1.8, 1.5, 0.6),
        }
    }

    /// A [`Meter`] `share` full.
    pub fn gauge(&self, gauge: Gauge, share: f32) -> Color {
        match (gauge, share) {
            (Gauge::Progress, _) => Color::srgb(0.95, 0.45, 0.1),
            (Gauge::Stockpile, _) => Color::srgb(0.1, 0.85, 0.9),
            (Gauge::Recharge | Gauge::Efficiency, _) => Color::srgb(1.0, 0.0, 0.0),
            (Gauge::Morale, _) => Color::srgb(0.3, 0.3, 0.8),
            (Gauge::Health, s) if s > 0.66 => Color::srgb(0.1, 0.85, 0.1),
            (Gauge::Health, s) if s > 0.33 => Color::srgb(0.9, 0.85, 0.1),
            (Gauge::Health, _) => Color::srgb(0.9, 0.15, 0.1),
        }
    }
}

/// How much of a [`list_item`]'s fill shows over what's behind it.
const ITEM_ALPHA: f32 = 0.6;

/// Part way from `a` to `b`, in sRGB as the theme's greys are given.
fn mix(a: Color, b: Color, by: f32) -> Color {
    a.to_srgba().mix(&b.to_srgba(), by).into()
}

/// What a node's background is for.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
#[require(BackgroundColor)]
pub enum Surface {
    /// Hides what's behind it, such as the loading screen.
    Solid,
    /// Behind the interface over the map, letting a little of it show.
    Hud,
    /// Behind text that comes and goes over the map, such as a tooltip.
    Popup,
    /// Darkens a place in the [`Surface::Hud`] for something to go.
    Slot,
    /// Dims what's under a menu opened over it.
    Scrim,
    /// Behind the menus' contents.
    Panel,
    /// The empty part of a bar.
    Track,
    /// A button, idle.
    Button,
    /// A button under the pointer.
    Hovered,
    /// A button that's the current choice.
    Chosen,
    /// A [`list_item`] under the pointer: a [`Surface::Hovered`] that lets
    /// what's behind the list, such as a video, show through.
    ItemHovered,
    /// A [`list_item`] that's the current choice, as see-through.
    ItemChosen,
    /// Stands out from the surfaces, such as a [`checkbox`]'s tick.
    Accent,
    /// Laid out like a button, but for something not there yet.
    Inert,
    /// A button a trigger flashes to point the player at it.
    Flash,
    /// Nothing, over a backdrop drawn with what's around it so the two
    /// don't darken each other.
    Clear,
}

/// What a run of text is for.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
#[require(TextColor)]
pub enum Ink {
    Body,
    /// Explains what's above it.
    Help,
    /// What can't be changed or chosen.
    Muted,
    /// What's in the way, or needs the player's attention.
    Warn,
    /// A figure that's gone short, such as a negative rate.
    Short,
    /// A figure that's growing, such as a positive rate.
    Gain,
    /// The key for what a name names, marked in it.
    Key,
}

/// What a node's border is for.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
#[require(BorderColor)]
pub enum Edge {
    /// Frames a box, such as a card.
    Border,
    /// Frames a [`Card`] button, idle: fainter than a [`Edge::Border`], as
    /// it sits in a panel rather than over the map.
    Card,
    /// Frames what's there to be read.
    Accent,
    /// Leaves room for a frame, but draws none.
    Clear,
    /// Frames what's under the pointer.
    Hovered,
    /// Frames what's switched on.
    Lit,
}

impl Edge {
    /// Frames a button that switches something on: lit while it's on, else
    /// hovered while it's under the pointer, else `idle`.
    pub fn lit(on: bool, hovered: bool, idle: Edge) -> Edge {
        match (on, hovered) {
            (true, _) => Edge::Lit,
            (false, true) => Edge::Hovered,
            (false, false) => idle,
        }
    }
}

/// How our interface draws a choice among a [`well`]'s others, by how far
/// it's the current one and whether it's under the pointer: its fill, its
/// frame and how brightly its picture shows. Every choice is clickable, so
/// none is just shown; the current one is filled and framed as lit.
pub fn choice(choice: Choice, hovered: bool) -> (Surface, Edge, Shade) {
    match (choice, hovered) {
        (Choice::Current, _) => (Surface::Chosen, Edge::Lit, Shade::Full),
        (_, true) => (Surface::Hovered, Edge::Clear, Shade::Full),
        (Choice::Partly, false) => (Surface::Clear, Edge::Card, Shade::Full),
        (Choice::Other, false) => (Surface::Clear, Edge::Clear, Shade::Faint),
    }
}

/// How far a [`choice`] is the current one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Current,
    /// The current one for some of what it's chosen for, but not all.
    Partly,
    Other,
}

/// The raised box our interface sets clickable [`choice`]s in, so they
/// stand apart from what's only shown, laid out as `node`.
pub fn well(node: Node) -> impl Bundle {
    (
        Node {
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(WELL_CORNER)),
            ..node
        },
        Surface::Button,
        Edge::Card,
    )
}

/// The corners of a [`well`] and of the choices in it.
pub const WELL_CORNER: f32 = 4.0;

/// How brightly a picture is drawn.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
#[require(ImageNode)]
pub enum Shade {
    Full,
    /// What can't be used yet.
    Dimmed,
    /// What's gone, such as a dead unit.
    Dark,
    /// A choice that isn't the current one.
    Faint,
    /// A button's picture that covers it, while a trigger flashes it.
    Flash,
}

/// A bar on a [`Surface::Track`], filled to a share of its width in a
/// colour that says how that share reads.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
#[require(Surface = Surface::Track)]
pub struct Meter {
    pub gauge: Gauge,
    /// From 0, empty, to 1, full.
    pub share: f32,
}

/// What a [`Meter`] measures.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gauge {
    /// Green when full, then yellow and red as it drops.
    Health,
    Progress,
    /// A relay's supply stockpile.
    Stockpile,
    /// How far something used has come back.
    Recharge,
    /// How hard a regiment hits at the moment.
    Efficiency,
    /// A regiment's morale.
    Morale,
}

#[derive(Component)]
struct MeterFill;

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

fn faces(faces: Res<Faces>, mut fonts: ResMut<Assets<Face>>) {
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

/// Drawn or hidden with what it's in.
pub fn visible(on: bool) -> Visibility {
    match on {
        true => Visibility::Inherited,
        false => Visibility::Hidden,
    }
}

/// How a node's displayed, shown or not.
pub fn display(on: bool) -> Display {
    match on {
        true => Display::Flex,
        false => Display::None,
    }
}

/// Lays `node` out or takes it out of the layout, touching it only when
/// that changes.
pub fn show(node: &mut Mut<Node>, on: bool) {
    let display = display(on);
    if node.display != display {
        node.display = display;
    }
}

/// A [`label`] in [`Ink::Body`].
pub fn text(words: impl Into<String>, size: Font) -> impl Bundle {
    label(words, size, Ink::Body)
}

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

/// A [`panel`]'s corners.
pub const CORNER: f32 = 12.0;

/// The box the interface's boxes are built on: a background for what it's
/// for, laid out and shaped as `node`, such as the minimap's disc or a strip
/// along the screen's edge.
pub fn backed(surface: Surface, node: Node) -> impl Bundle {
    (node, surface)
}

/// A [`backed`] box with the interface's rounded corners.
pub fn panel(surface: Surface, node: Node) -> impl Bundle {
    rounded(surface, node, BorderRadius::all)
}

/// A [`panel`] that sits on the window's lower edge, so rounded only at
/// the top.
pub fn shelf(surface: Surface, node: Node) -> impl Bundle {
    rounded(surface, node, BorderRadius::top)
}

/// A [`panel`] that sits on the window's left edge, so rounded only on
/// the right.
pub fn ledge(surface: Surface, node: Node) -> impl Bundle {
    rounded(surface, node, BorderRadius::right)
}

/// A [`panel`] hung from the window's top edge, so rounded only at the
/// bottom.
pub fn hanging(surface: Surface, node: Node) -> impl Bundle {
    rounded(surface, node, BorderRadius::bottom)
}

/// A [`backed`] box with the interface's corner rounded where `radius`
/// puts it.
fn rounded(surface: Surface, node: Node, radius: fn(Val) -> BorderRadius) -> impl Bundle {
    let border_radius = radius(px(CORNER));
    backed(
        surface,
        Node {
            border_radius,
            ..node
        },
    )
}

/// A [`tooltip`] box.
#[derive(Component)]
pub struct TooltipBox;

/// A [`panel`] of text over the map, which the pointer passes through.
pub fn tooltip(node: Node) -> impl Bundle {
    (
        TooltipBox,
        panel(
            Surface::Popup,
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(8),
                padding: UiRect::all(px(CORNER)),
                ..node
            },
        ),
        Pickable::IGNORE,
    )
}

/// What's said of the part of the interface the pointer's on; under its
/// name, for a part that also has a [`Marked`] one. It's said in the box
/// its pane [`Docks`] hints in, or else in one by the pointer.
#[derive(Component, Clone, PartialEq, Debug)]
#[require(Hovered, Pickable)]
pub struct Hint(pub String);

/// Starts a stretch of a [`Hint`] in a colour of its own, given after it
/// as six hex digits of red, green and blue; [`TINT_END`] ends it.
const TINT: char = '\u{E000}';
const TINT_END: char = '\u{E001}';

/// `words` in `colour`, for a [`Hint`].
pub fn tinted(words: &str, colour: Color) -> String {
    let [r, g, b, _] = colour.to_srgba().to_u8_array();
    format!("{TINT}{r:02x}{g:02x}{b:02x}{words}{TINT_END}")
}

/// Stands for a resource's glyph in a [`Hint`], the resource's id
/// following it up to [`GLYPH_END`].
const GLYPH: char = '\u{E002}';
const GLYPH_END: char = '\u{E003}';

/// The glyph of the resource `id`, for a [`Hint`], drawn by a box that
/// draws glyphs and left out by one that doesn't.
pub fn glyph(id: &str) -> String {
    format!("{GLYPH}{id}{GLYPH_END}")
}

/// A piece of a [`Hint`]: words in their own colour where [`tinted`] gave
/// them one, or a resource's [`glyph`].
#[derive(Clone, PartialEq, Debug)]
pub enum Piece {
    Words(String, Option<Color>),
    Glyph(tgdata::Id),
}

/// A [`Hint`]'s pieces, in order.
pub fn pieces(hint: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut rest = hint;
    loop {
        let (words, glyph) = match rest.split_once(GLYPH) {
            Some((words, after)) => (words, Some(after)),
            None => (rest, None),
        };
        let words = stretches(words).into_iter();
        out.extend(words.map(|(words, colour)| Piece::Words(words, colour)));
        let Some(after) = glyph else {
            return out;
        };
        let (id, after) = after.split_once(GLYPH_END).unwrap_or((after, ""));
        out.push(Piece::Glyph(tgdata::Id::from(id)));
        rest = after;
    }
}

/// A [`Hint`]'s stretches of words, each with its own colour where
/// [`tinted`] gave it one, its glyphs left out.
pub fn stretches(hint: &str) -> Vec<(String, Option<Color>)> {
    if hint.contains(GLYPH) {
        let words = pieces(hint).into_iter().filter_map(|p| match p {
            Piece::Words(words, colour) => Some((words, colour)),
            Piece::Glyph(_) => None,
        });
        return words.collect();
    }
    let mut out: Vec<(String, Option<Color>)> = Vec::new();
    let mut rest = hint;
    while !rest.is_empty() {
        let Some(at) = rest.find(TINT) else {
            out.push((rest.to_string(), None));
            break;
        };
        if at > 0 {
            out.push((rest[..at].to_string(), None));
        }
        let tinted = &rest[at + TINT.len_utf8()..];
        let colour = tinted.get(..6).and_then(|hex| Srgba::hex(hex).ok());
        let words = tinted.get(6..).unwrap_or_default();
        let end = words.find(TINT_END).unwrap_or(words.len());
        out.push((words[..end].to_string(), colour.map(Color::from)));
        rest = words.get(end + TINT_END.len_utf8()..).unwrap_or_default();
    }
    out
}

/// Whether [`Hint`]s are said at all, as the options have it.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct Tooltips(pub bool);

impl Default for Tooltips {
    fn default() -> Self {
        Tooltips(true)
    }
}

/// On a part with a [`Hint`], that it's said just under the part, its left
/// edge at the part's, rather than by the pointer.
#[derive(Component)]
pub struct HintBeneath;

/// On a pane, the [`hint_box`] that the [`Hint`]s inside it are said in.
#[derive(Component)]
pub struct Docks(pub Entity);

/// The [`Hint`] under the pointer, for a box drawn elsewhere: one its pane
/// [`Docks`] to something that's not a [`hint_box`] shows it.
#[derive(Resource, Default, Clone, PartialEq, Debug)]
pub struct Hinted(pub Option<Docked>);

/// A [`Hint`] said in the box a pane docks it to.
#[derive(Clone, PartialEq, Debug)]
pub struct Docked {
    pub dock: Entity,
    pub name: Option<Marked>,
    pub hint: String,
}

/// The widest a hint by the pointer is before its words wrap.
const HINT_WIDTH: f32 = 320.0;

/// A box [`Hint`]s are said in.
#[derive(Component)]
struct HintBox;

/// The box for the hints of what no pane docks.
#[derive(Component)]
struct ByPointer;

/// The parts of the hint's text after the first: a name's key, then the
/// rest of the name.
#[derive(Component)]
struct HintSpan(usize);

/// The stretches of a hint's own words, after its name's, as last said.
#[derive(Component, Default)]
struct HintWords(Vec<(String, Option<Color>)>);

/// One of the stretches [`HintWords`] says.
#[derive(Component)]
struct HintWord;

/// A box, laid out as `node`, that shows while a [`Hint`] is said in it,
/// its words wrapping at `wrap_at`.
pub fn hint_box(node: Node, wrap_at: Val) -> impl Bundle {
    let node = Node {
        display: Display::None,
        ..node
    };
    let span = |n: usize, ink: Ink| (HintSpan(n), TextSpan::default(), font(Font::Small), ink);
    (
        HintBox,
        tooltip(node),
        children![(
            label("", Font::Small, Ink::Body),
            // On the text rather than the box, which would otherwise be
            // sized for the words wrapped wider than its padding leaves them.
            Node {
                max_width: wrap_at,
                ..default()
            },
            HintWords::default(),
            children![span(0, Ink::Key), span(1, Ink::Body)],
        )],
    )
}

fn spawn_hint(mut commands: Commands) {
    let node = Node {
        position_type: PositionType::Absolute,
        ..default()
    };
    let wrap_at = px(HINT_WIDTH - 2.0 * CORNER);
    commands.spawn((
        ByPointer,
        hint_box(node, wrap_at),
        GlobalZIndex(layer::HINT),
    ));
}

/// A part with a [`Hint`], as [`hint_said`] picks among them.
pub(crate) type Hinting<'a> = (
    Entity,
    &'a Hint,
    Option<&'a Marked>,
    &'a Hovered,
    &'a InheritedVisibility,
);

/// The hint that's said, of those of the parts given: a part counts as
/// hovered with everything it's in, so of those hovered with something to
/// say, the innermost's.
pub(crate) fn hint_said<'a>(
    hints: impl Iterator<Item = Hinting<'a>>,
    parents: &Query<&ChildOf>,
    tooltips: Tooltips,
) -> Option<Hinting<'a>> {
    hints
        .filter(|_| tooltips.0)
        .filter(|(_, h, name, on, shown)| {
            on.get() && shown.get() && !(h.0.is_empty() && name.is_none())
        })
        .max_by_key(|(entity, ..)| parents.iter_ancestors(*entity).count())
}

/// The words of the hint that's said, as [`hint_said`] picks it: its part's
/// name, if it has one, then its lines, with each resource's glyph as its
/// id, as words alone, without glyphs or colours.
pub(crate) fn hinted_words(world: &mut World) -> Option<(Option<String>, Vec<String>)> {
    use bevy::ecs::system::RunSystemOnce;
    let words = |hints: Query<Hinting>, parents: Query<&ChildOf>, tooltips: Res<Tooltips>| {
        let (_, hint, name, ..) = hint_said(hints.iter(), &parents, *tooltips)?;
        let text: String = (pieces(&hint.0).into_iter())
            .map(|piece| match piece {
                Piece::Words(words, _) => words,
                Piece::Glyph(id) => id.to_string(),
            })
            .collect();
        let name = name.map(|m| format!("{}{}{}", m.before, m.key, m.after));
        let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        Some((name, lines.map(String::from).collect()))
    };
    world.run_system_once(words).ok().flatten()
}

/// The lines of a [`tooltip`] box that's showing what no [`Hint`] says,
/// such as an operation's: a line per text in it, or per row of texts
/// laid side by side.
pub(crate) fn tooltip_words(world: &mut World) -> Option<Vec<String>> {
    let mut boxes = world.query_filtered::<(Entity, &Node, &InheritedVisibility), (
        With<TooltipBox>,
        Without<HintBox>,
    )>();
    let shown = (boxes.iter(world))
        .find(|(_, node, seen)| node.display != Display::None && seen.get())
        .map(|(entity, ..)| entity)?;
    let mut lines: Vec<String> = Vec::new();
    // The row the last line was in, if its texts are laid side by side.
    let mut row = None;
    let descendants: Vec<Entity> = match world.get::<Children>(shown) {
        Some(_) => {
            let mut children = world.query::<&Children>();
            let children = children.query(world);
            children.iter_descendants_depth_first(shown).collect()
        }
        None => Vec::new(),
    };
    for entity in descendants {
        let Some(text) = world.get::<Text>(entity) else {
            continue;
        };
        // Visibility doesn't follow a node laid out as none, so each of
        // the text's nodes up to the box is asked too.
        let mut up = std::iter::successors(Some(entity), |&e| {
            Some(world.get::<ChildOf>(e)?.parent()).filter(|&p| p != shown)
        });
        let laid = up.all(|e| (world.get::<Node>(e)).is_none_or(|n| n.display != Display::None));
        let shows = laid
            && world
                .get::<InheritedVisibility>(entity)
                .is_none_or(|v| v.get());
        if !shows {
            continue;
        }
        let mut line = text.0.clone();
        for &span in world.get::<Children>(entity).into_iter().flatten() {
            if let Some(span) = world.get::<TextSpan>(span) {
                line += &span.0;
            }
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parent = world.get::<ChildOf>(entity).map(ChildOf::parent);
        let across = parent.filter(|&p| {
            (world.get::<Node>(p)).is_some_and(|n| n.flex_direction == FlexDirection::Row)
        });
        match lines.last_mut() {
            Some(last) if across.is_some() && across == row => {
                *last += " ";
                *last += line;
            }
            _ => lines.push(line.to_string()),
        }
        row = across;
    }
    (!lines.is_empty()).then_some(lines)
}

/// Shows the hint under the pointer: in its pane's box, or beside the
/// pointer, on the side with more room.
#[allow(clippy::too_many_arguments)]
fn hint(
    hints: Query<(
        Entity,
        &Hint,
        Option<&Marked>,
        &Hovered,
        &InheritedVisibility,
    )>,
    parents: Query<&ChildOf>,
    docks: Query<&Docks>,
    beneath: Query<(&ComputedNode, &bevy::ui::UiGlobalTransform), With<HintBeneath>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    scale: Res<UiScale>,
    mut boxes: Query<(Entity, &mut Node, &Children, Has<ByPointer>), With<HintBox>>,
    mut texts: Query<(Entity, &mut Text, &Children, &mut HintWords)>,
    mut spans: Query<(&HintSpan, &mut TextSpan)>,
    words: Query<(), With<HintWord>>,
    mut hinted: ResMut<Hinted>,
    tooltips: Res<Tooltips>,
    mut commands: Commands,
) {
    let hovered = hint_said(hints.iter(), &parents, *tooltips);
    let dock = hovered.and_then(|(entity, ..)| {
        let mut panes = parents.iter_ancestors(entity);
        panes.find_map(|pane| Some(docks.get(pane).ok()?.0))
    });
    let docked = (hovered.zip(dock)).map(|((_, hint, name, ..), dock)| Docked {
        dock,
        name: name.cloned(),
        hint: hint.0.clone(),
    });
    if hinted.0 != docked {
        hinted.0 = docked;
    }
    let at = windows
        .single()
        .ok()
        .and_then(|w| Some((w.cursor_position()?, w.size())));
    let under = hovered.and_then(|(entity, ..)| beneath.get(entity).ok());
    for (entity, mut node, children, by_pointer) in &mut boxes {
        let here = match dock {
            Some(dock) => dock == entity,
            None => by_pointer && (at.is_some() || under.is_some()),
        };
        let (Some((_, hint, name, ..)), true) = (hovered, here) else {
            if node.display != Display::None {
                node.display = Display::None;
            }
            continue;
        };
        if node.display != Display::Flex {
            node.display = Display::Flex;
        }
        if let (true, Some((part, place))) = (by_pointer, under) {
            let corner = place.translation - part.size / 2.0;
            let scale = part.inverse_scale_factor;
            (node.left, node.right) = (px(corner.x * scale), Val::Auto);
            let bottom = corner.y + part.size.y;
            (node.top, node.bottom) = (px(bottom * scale), Val::Auto);
        } else if let (true, Some((cursor, window))) = (by_pointer, at) {
            const GAP: f32 = 16.0;
            // Each way, on the side of the pointer with more of the window.
            let beside = |at: f32, across: f32| match at > across / 2.0 {
                true => (Val::Auto, px((across - at + GAP) / scale.0)),
                false => (px((at + GAP) / scale.0), Val::Auto),
            };
            (node.left, node.right) = beside(cursor.x, window.x);
            (node.top, node.bottom) = beside(cursor.y, window.y);
        }
        let parts = match name {
            Some(name) => [
                name.before.clone(),
                name.key.clone(),
                format!("{}\n", name.after),
            ],
            None => [String::new(), String::new(), String::new()],
        };
        let said = stretches(&hint.0);
        for child in children.iter() {
            let Ok((text_entity, mut text, parts_after, mut was)) = texts.get_mut(child) else {
                continue;
            };
            if text.0 != parts[0] {
                text.0.clone_from(&parts[0]);
            }
            for part in parts_after.iter() {
                if let Ok((span, mut text)) = spans.get_mut(part)
                    && text.0 != parts[span.0 + 1]
                {
                    text.0.clone_from(&parts[span.0 + 1]);
                }
            }
            if was.0 != said {
                for part in parts_after.iter().filter(|&p| words.contains(p)) {
                    commands.entity(part).despawn();
                }
                commands.entity(text_entity).with_children(|text| {
                    for (words, colour) in &said {
                        let span = (HintWord, TextSpan::new(words.clone()), font(Font::Small));
                        match colour {
                            Some(colour) => text.spawn((span, TextColor(*colour))),
                            None => text.spawn((span, Ink::Body)),
                        };
                    }
                });
                was.0 = said.clone();
            }
        }
    }
}

/// A solid box with a thin border, such as a card.
pub fn framed(node: Node) -> impl Bundle {
    (
        Node {
            border: UiRect::all(px(1)),
            ..node
        },
        Edge::Border,
        Surface::Solid,
    )
}

/// A [`Meter`] laid out as `node`, empty until it's given a share.
pub fn meter(node: Node, gauge: Gauge) -> impl Bundle {
    (
        node,
        Meter { gauge, share: 0.0 },
        Pickable::IGNORE,
        children![(
            MeterFill,
            Node {
                height: percent(100),
                width: percent(0),
                ..default()
            },
            BackgroundColor(Color::NONE),
            Pickable::IGNORE,
        )],
    )
}

/// How wide a [`slider`]'s thumb is.
const THUMB: f32 = 12.0;

/// A bar to drag along, laid out as `node`, choosing a share from 0 to 1
/// that starts at `value`. What it chooses is told by
/// [`ValueChange`](bevy::ui_widgets::ValueChange), and only shown once
/// it's put back as its [`SliderValue`].
pub fn slider(node: Node, value: f32) -> impl Bundle {
    let fill = |node: Node| Node {
        position_type: PositionType::Absolute,
        left: px(0),
        ..node
    };
    (
        Slider {
            track_click: TrackClick::Snap,
            ..default()
        },
        SliderValue(value),
        SliderRange::new(0.0, 1.0),
        SliderStep(0.01),
        Node {
            height: px(20),
            align_items: AlignItems::Center,
            ..node
        },
        children![
            (
                fill(Node {
                    right: px(0),
                    height: px(4),
                    border_radius: BorderRadius::all(px(2)),
                    ..default()
                }),
                Surface::Track,
            ),
            // The thumb travels the width less its own.
            (
                fill(Node {
                    right: px(THUMB),
                    height: percent(100),
                    ..default()
                }),
                children![(
                    SliderThumb,
                    fill(Node {
                        width: px(THUMB),
                        height: percent(100),
                        border_radius: BorderRadius::all(px(3)),
                        ..default()
                    }),
                    Surface::Chosen,
                )],
            ),
        ],
    )
}

/// Puts each slider's thumb where its value is.
fn place_thumbs(
    sliders: Query<(Entity, &SliderValue, &SliderRange), Changed<SliderValue>>,
    children: Query<&Children>,
    mut thumbs: Query<&mut Node, With<SliderThumb>>,
) {
    for (slider, value, range) in &sliders {
        let at = percent(range.thumb_position(value.0) * 100.0);
        for e in children.iter_descendants(slider) {
            if let Ok(mut thumb) = thumbs.get_mut(e) {
                thumb.left = at;
            }
        }
    }
}

/// A list that drops below what opens it, over what's there, as wide as
/// it.
pub fn dropdown() -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            top: percent(100),
            // As wide as its opener, or its longest choice where that's
            // wider.
            min_width: percent(100),
            // A long list scrolls rather than running off the screen.
            max_height: vh(50),
            overflow: Overflow::scroll_y(),
            flex_direction: FlexDirection::Column,
            margin: UiRect::top(px(4)),
            padding: UiRect::all(px(4)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(8)),
            ..default()
        },
        bevy::ui_widgets::ScrollArea,
        Edge::Border,
        Surface::Panel,
        // Lifts it off what it's drawn over, which is often more of the
        // same panel.
        BoxShadow::new(Color::BLACK.with_alpha(0.5), px(0), px(4), px(0), px(12)),
    )
}

/// What opens a [`dropdown`], laid out as `node`: a [`Card`] with an
/// arrow at its right end saying which way the list goes from it, so it's
/// put after the opener's other children.
pub fn dropdown_opener(node: Node) -> impl Bundle {
    (opener(card(node)), Card)
}

/// A [`dropdown_opener`]'s arrow, pointing down, or up while its list is
/// `open`, at the opener's right end and in its middle.
pub fn arrow(open: bool) -> impl Bundle {
    // A square's corner, its right and bottom sides, turned to point.
    let (turn, lift) = match open {
        false => (45.0, -2.0),
        true => (225.0, 2.0),
    };
    let point = (
        Node {
            width: px(7),
            height: px(7),
            border: UiRect {
                right: px(2),
                bottom: px(2),
                ..default()
            },
            ..default()
        },
        UiTransform {
            translation: Val2::px(0.0, lift),
            rotation: Rot2::degrees(turn),
            ..default()
        },
        Edge::Border,
        Pickable::IGNORE,
    );
    // Held apart from what's beside it however tight the opener is.
    let holder = Node {
        margin: UiRect::left(auto()),
        padding: UiRect {
            left: px(8),
            right: px(2),
            ..default()
        },
        align_self: AlignSelf::Center,
        flex_shrink: 0.0,
        ..default()
    };
    (holder, Pickable::IGNORE, children![point])
}

/// A choice in a [`dropdown`], laid out as `node`, which shows its ground
/// only while hovered or chosen, and its frame only while chosen, so the
/// list reads as one surface.
pub fn list_item(node: Node) -> impl Bundle {
    let rounded = Node {
        border: UiRect::all(px(1)),
        border_radius: BorderRadius::all(px(4)),
        ..node
    };
    (clickable(rounded), ListItem, Edge::Clear)
}

/// A [`list_item`].
#[derive(Component)]
pub struct ListItem;

/// Where what's drawn stacks, lowest first, spaced so one can go
/// between two. A node given none is at 0 with a screen's own content,
/// such as a menu's.
pub mod layer {
    /// What a menu's screen shows behind its content.
    pub const BACKDROP: i32 = -10;
    /// Part of a screen raised over the rest of it, as the lobby's presets
    /// are for their list to open over the sides.
    pub const RAISED: i32 = 5;
    /// Names standing in the world, such as cities'.
    pub const NAMES: i32 = 8;
    /// Health bars over the map, over its banners.
    pub const HEALTH_BARS: i32 = 20;
    /// What's drawn over the map but on no one thing, such as the box
    /// dragged to select.
    pub const SELECTING: i32 = 30;
    /// The letterbox and screen fade, over the map and all that's drawn on
    /// it, under the interface.
    pub const CURTAINS: i32 = 40;
    /// The subtitles of speech, over the letterbox, which the letterbox
    /// doesn't hide.
    pub const SUBTITLES: i32 = 45;
    /// The interface over the match, in either style: its panels and what's
    /// written over the map, such as messages.
    pub const HUD: i32 = 50;
    /// What sits on the edges of the interface's panels, such as the clock
    /// and the panels' buttons.
    pub const HUD_TOP: i32 = 60;
    /// What takes the clicks meant for the interface while a scripted
    /// scene plays.
    pub const FILM: i32 = 90;
    /// A video a map's triggers play, over the match's interface but under
    /// the menus and questions that open over it.
    pub const MATCH_VIDEO: i32 = 95;
    /// The chat bar, which stays open behind a menu that opens over it.
    pub const CHAT: i32 = 97;
    /// A menu over the match, on a [`scrim`](super::scrim).
    pub const DIALOG: i32 = 100;
    /// A dialog that opens over a menu, such as the Save dialog over the
    /// game menu.
    pub const FILE_DIALOG: i32 = 110;
    /// A page over the whole screen, such as the options or the loading
    /// screen.
    pub const PAGE: i32 = 150;
    /// An open [`Dropdown`](super::Dropdown)'s list.
    pub const LIST: i32 = 200;
    /// A question that wants an answer before anything else.
    pub const QUESTION: i32 = 250;
    /// The box that says what the cursor is over.
    pub const HINT: i32 = 300;
    /// A video playing outside a match, over everything.
    pub const VIDEO: i32 = 400;
}

/// Dims the whole screen under a [`dialog`] on top of it, drawn at
/// `layer`.
pub fn scrim(layer: i32) -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        Surface::Scrim,
        GlobalZIndex(layer),
        Covers,
    )
}

/// A column of buttons in a [`panel`], such as a menu over the match.
pub fn dialog() -> impl Bundle {
    panel(
        Surface::Panel,
        Node {
            width: px(320),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(px(32)),
            row_gap: px(12),
            ..default()
        },
    )
}

/// A button, lit while hovered or [`Chosen`].
#[derive(Component)]
pub struct MenuButton;

/// What scripts call a button, to press it by: the only one so called on
/// screen, its parts split by `.` from the screen it's on down to itself.
#[derive(Component, Clone, PartialEq, Eq, Debug)]
pub struct ButtonId(pub String);

/// A [`ButtonId`].
pub fn called(id: impl Into<String>) -> ButtonId {
    ButtonId(id.into())
}

/// What a choice of the list opened by the button called `id` is called, by
/// its `key`.
pub fn choice_called(id: &str, key: &str) -> ButtonId {
    called(format!("{id}.{key}"))
}

/// A part of a [`ButtonId`] from a name or an id in the data: lower case,
/// with `-` for whatever isn't a letter or a digit.
pub fn slug(name: &str) -> String {
    let dashed = |c: char| match c.is_alphanumeric() {
        true => c.to_ascii_lowercase(),
        false => '-',
    };
    let slug: String = name.chars().map(dashed).collect();
    let parts: Vec<&str> = slug.split('-').filter(|p| !p.is_empty()).collect();
    parts.join("-")
}

/// Covers the screen, so that what's under it can't be pressed.
#[derive(Component)]
pub struct Covers;

/// Marks a [`MenuButton`] as the current choice.
#[derive(Component, Default, PartialEq)]
pub struct Chosen(pub bool);

/// The interface audio a button plays as it's pressed, as the game's
/// widget templates give each kind of widget, and whether a right press
/// sounds it as well as a left.
#[derive(Component, Clone, Copy)]
pub struct Click {
    audio: &'static str,
    right: bool,
}

impl Click {
    /// The game's plain button press.
    pub const PUSH: Click = Click {
        audio: PUSH,
        right: true,
    };
    /// The game's press of a button that opens a list.
    pub const OPEN: Click = Click {
        audio: OPEN,
        right: false,
    };
    /// The game's press of a button that stays on or off.
    pub const TOGGLE: Click = Click {
        audio: TOGGLE,
        right: false,
    };
    /// The command panel's: toggle buttons that are pressed like push
    /// buttons.
    pub const COMMAND: Click = Click {
        audio: TOGGLE,
        right: true,
    };

    /// The game's press of a slider's grip or its track.
    pub const SLIDER: Click = Click {
        audio: SLIDER,
        right: false,
    };

    /// This click for a widget whose layout names its sound `named`, if it
    /// names one: that sound in place of its kind's own, and none where
    /// it's silence
    /// ([sounds](../../../docs/spec/sounds.toml#interface-sounds)).
    pub fn named(self, named: Option<&str>) -> Option<Click> {
        match named.map(str::trim) {
            None | Some("") => Some(self),
            Some(named) if named.eq_ignore_ascii_case("null") => None,
            Some(named) => Some(Click {
                audio: kept(named),
                ..self
            }),
        }
    }

    pub fn play(&self, sounds: &mut Sounds, time: &Time) {
        sounds.interface(time, self.audio);
    }
}

const PUSH: &str = "push_button";
const OPEN: &str = "tiled_button";
const TOGGLE: &str = "toggle_button";
const SLIDER: &str = "slider_bar";

/// `name` for as long as the game runs, each name kept once: layouts name
/// few sounds, and a [`Click`] is copied about freely.
fn kept(name: &str) -> &'static str {
    static NAMES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(kept) = names.iter().find(|kept| **kept == name) {
        return kept;
    }
    let kept: &'static str = Box::leak(name.to_owned().into_boxed_str());
    names.push(kept);
    kept
}

/// Every [`Click`], for [`Sounds`] to have ready.
pub const CLICKS: [&str; 4] = [PUSH, OPEN, TOGGLE, SLIDER];

/// A button laid out as `node`, that does something when
/// [`Activate`](bevy::ui_widgets::Activate)d, given an observer.
pub fn clickable(node: Node) -> impl Bundle {
    sounding(node, Click::PUSH)
}

/// A [`clickable`] that opens a list to choose from.
pub fn opener(node: Node) -> impl Bundle {
    sounding(node, Click::OPEN)
}

/// A [`clickable`] that's switched on or off, alone or as one of a group
/// to choose from.
pub fn switch(node: Node) -> impl Bundle {
    sounding(node, Click::TOGGLE)
}

fn sounding(node: Node, click: Click) -> impl Bundle {
    (
        MenuButton,
        click,
        Button,
        Hovered::default(),
        Chosen::default(),
        node,
        Surface::Button,
    )
}

/// Laid out like a button, but for something not there yet.
pub fn inert(node: Node) -> impl Bundle {
    (node, Surface::Inert)
}

/// A button's padding around its label.
pub fn padded() -> Node {
    Node {
        padding: UiRect::axes(px(12), px(6)),
        justify_content: JustifyContent::Center,
        // In its middle, however tall what it's in makes it.
        align_items: AlignItems::Center,
        ..default()
    }
}

/// A button that stands alone, framed and rounded like a card, rather than
/// one of a list or table's cells; its frame lights as it's hovered or
/// chosen.
#[derive(Component, Default)]
#[require(Edge = Edge::Card)]
pub struct Card;

/// The shape of a [`Card`] laid out as `node`.
pub fn card(node: Node) -> Node {
    Node {
        border: UiRect::all(px(1)),
        border_radius: BorderRadius::all(px(8)),
        ..node
    }
}

pub fn button(words: impl Into<String>, size: Font) -> impl Bundle {
    shaped_button(words, size, padded())
}

/// Spawns a [`button`] [`called`] `id` in `parent`, and has `on` see it
/// pressed.
pub trait SpawnButton {
    fn spawn_button<M>(
        &mut self,
        parent: Entity,
        words: impl Into<String>,
        size: Font,
        id: impl Into<String>,
        on: impl bevy::ecs::observer::IntoEntityObserver<M>,
    ) -> EntityCommands<'_>;
}

impl SpawnButton for Commands<'_, '_> {
    fn spawn_button<M>(
        &mut self,
        parent: Entity,
        words: impl Into<String>,
        size: Font,
        id: impl Into<String>,
        on: impl bevy::ecs::observer::IntoEntityObserver<M>,
    ) -> EntityCommands<'_> {
        let mut spawned = self.spawn((button(words, size), called(id), ChildOf(parent)));
        spawned.observe(on);
        spawned
    }
}

/// A [`button`] laid out as `node`, which should keep [`padded`]'s padding.
pub fn shaped_button(words: impl Into<String>, size: Font, node: Node) -> impl Bundle {
    (clickable(card(node)), Card, children![text(words, size)])
}

/// A [`switch`] with words on it.
pub fn toggle(words: impl Into<String>, size: Font) -> impl Bundle {
    (switch(card(padded())), Card, children![text(words, size)])
}

/// How far a [`checkbox`]'s box is in from its left, which its hover
/// lights.
pub const CHECKBOX_PAD: f32 = 8.0;

/// A [`switch`] laid out as `node`: a box, ticked while the switch is
/// [`Chosen`], with `words` beside it. While it can't be pressed, its words
/// are muted.
pub fn checkbox(node: Node, words: impl Into<String>, size: Font) -> impl Bundle {
    let row = Node {
        align_items: AlignItems::Center,
        column_gap: px(10),
        padding: UiRect::axes(px(CHECKBOX_PAD), px(4)),
        border_radius: BorderRadius::all(px(4)),
        ..node
    };
    let square = Node {
        width: px(18),
        height: px(18),
        padding: UiRect::all(px(4)),
        border: UiRect::all(px(1)),
        border_radius: BorderRadius::all(px(3)),
        ..default()
    };
    let tick = Node {
        flex_grow: 1.0,
        border_radius: BorderRadius::all(px(1)),
        ..default()
    };
    (
        switch(row),
        Checkbox,
        children![
            (
                square,
                Surface::Track,
                Edge::Border,
                Pickable::IGNORE,
                children![(Tick, tick, Surface::Clear, Pickable::IGNORE)],
            ),
            text(words, size),
        ],
    )
}

/// A [`checkbox`], which lights only as it's hovered: its box says whether
/// it's on.
#[derive(Component)]
pub struct Checkbox;

/// What fills a [`checkbox`]'s box while it's on.
#[derive(Component)]
struct Tick;

/// Fills each [`checkbox`]'s box while it's on, and dims it and mutes its
/// words while it can't be pressed.
fn tick(
    checkboxes: Query<(&Chosen, Has<bevy::ui::InteractionDisabled>, &Children), With<Checkbox>>,
    mut squares: Query<(&Children, &mut Surface, &mut Edge), Without<Tick>>,
    mut ticks: Query<&mut Surface, With<Tick>>,
    mut inks: Query<&mut Ink>,
) {
    for (chosen, disabled, children) in &checkboxes {
        let fill = match (chosen.0, disabled) {
            (false, _) => Surface::Clear,
            (true, false) => Surface::Accent,
            (true, true) => Surface::Inert,
        };
        let (ground, frame) = match disabled {
            false => (Surface::Track, Edge::Border),
            true => (Surface::Inert, Edge::Card),
        };
        let mut squares = squares.iter_many_mut(children);
        while let Some(square) = squares.fetch_next() {
            let Ok((square, mut surface, mut edge)) = square else {
                continue;
            };
            surface.set_if_neq(ground);
            edge.set_if_neq(frame);
            let mut ticks = ticks.iter_many_mut(square);
            while let Some(each) = ticks.fetch_next() {
                each.map(|mut each| each.set_if_neq(fill)).ok();
            }
        }
        let ink = if disabled { Ink::Muted } else { Ink::Body };
        // Past its box, which has none.
        let mut inks = inks.iter_many_mut(children);
        while let Some(each) = inks.fetch_next() {
            each.map(|mut each| each.set_if_neq(ink)).ok();
        }
    }
}

/// Laid out like a [`button`], but for something not there yet.
pub fn disabled(words: impl Into<String>, size: Font) -> impl Bundle {
    (
        inert(card(padded())),
        Card,
        children![label(words, size, Ink::Muted)],
    )
}

/// A button in a row saying what's chosen, over the list of choices while
/// it's open, which is drawn over everything else.
pub struct Dropdown {
    /// What its button is [`called`], and its choices after it.
    pub id: String,
    pub row: Entity,
    pub width: Val,
    pub label: Shown,
    pub open: bool,
}

/// What a [`Dropdown`] shows for a choice: words, after a picture if it has
/// one, and a [`Hint`] if it has one.
#[derive(Default)]
pub struct Shown {
    pub icon: Option<Handle<Image>>,
    pub words: String,
    pub hint: Option<String>,
    /// What the words are drawn in, where it isn't [`Ink::Body`].
    pub ink: Option<Ink>,
}

impl From<String> for Shown {
    fn from(words: String) -> Self {
        Shown { words, ..default() }
    }
}

impl From<&str> for Shown {
    fn from(words: &str) -> Self {
        words.to_string().into()
    }
}

impl Shown {
    pub fn spawn(self, commands: &mut Commands, cell: Entity) {
        if let Some(hint) = self.hint {
            commands.entity(cell).insert(Hint(hint));
        }
        if let Some(icon) = self.icon {
            let gap = match self.words.is_empty() {
                true => 0.0,
                false => 6.0,
            };
            let size = Node {
                margin: UiRect::right(px(gap)),
                ..default()
            };
            commands.spawn((ChildOf(cell), size, ImageNode::new(icon)));
        }
        if !self.words.is_empty() {
            // Unwrapped, so a list as wide as its longest choice is as tall
            // as its choices.
            let words = (
                label(self.words, Font::Body, self.ink.unwrap_or(Ink::Body)),
                TextLayout::new(Justify::Left, LineBreak::NoWrap),
            );
            commands.spawn((ChildOf(cell), words));
        }
    }
}

impl Dropdown {
    /// Spawns it, giving its list if it's open.
    pub fn spawn<B: Bundle, C: Bundle, S: Into<Shown>, M1, M2>(
        self,
        commands: &mut Commands,
        opener_marker: B,
        on_open: impl IntoEntityObserver<M1>,
        choices: impl Iterator<Item = (String, C, S)>,
        on_choose: impl IntoEntityObserver<M2> + Copy,
    ) -> Option<Entity> {
        let cell = Node {
            width: percent(100),
            justify_content: JustifyContent::Start,
            align_items: AlignItems::Center,
            ..padded()
        };
        let holder = Node {
            width: self.width,
            ..default()
        };
        let holder = commands.spawn((ChildOf(self.row), holder)).id();
        let label = commands
            .spawn((
                ChildOf(holder),
                dropdown_opener(cell.clone()),
                opener_marker,
                called(self.id.clone()),
            ))
            .observe(on_open)
            .id();
        self.label.spawn(commands, label);
        commands.spawn((ChildOf(label), arrow(self.open)));
        if !self.open {
            return None;
        }
        let list = commands
            .spawn((ChildOf(holder), dropdown(), GlobalZIndex(layer::LIST)))
            .id();
        for (key, choice, shown) in choices {
            let id = choice_called(&self.id, &key);
            let item = commands
                .spawn((ChildOf(list), list_item(cell.clone()), choice, id))
                .observe(on_choose)
                .id();
            shown.into().spawn(commands, item);
        }
        Some(list)
    }
}

/// Has a [`dropdown`] rise above what opens it rather than drop below,
/// for an opener near the bottom of the screen.
pub fn rise(commands: &mut Commands, list: Entity) {
    commands
        .entity(list)
        .entry::<Node>()
        .and_modify(|mut node| {
            node.top = auto();
            node.bottom = percent(100);
            node.margin = UiRect::bottom(px(4));
        });
}

type Lighting<'a> = (
    &'a Hovered,
    &'a Chosen,
    &'a mut Surface,
    Option<&'a mut Edge>,
    Has<Card>,
    Has<bevy::ui::InteractionDisabled>,
    Has<Checkbox>,
    Has<ListItem>,
);

/// Lights buttons, and the frames of [`Card`]s and [`ListItem`]s only,
/// leaving any other button's frame to whatever sets it.
fn highlight(mut buttons: Query<Lighting, With<MenuButton>>) {
    for (hovered, chosen, mut surface, edge, card, disabled, checkbox, item) in &mut buttons {
        let idle = match item {
            true => (Surface::Clear, Edge::Clear),
            false => (Surface::Button, Edge::Card),
        };
        let (fill, frame) = match (hovered.get(), chosen.0) {
            _ if checkbox && (disabled || !hovered.get()) => (Surface::Clear, Edge::Card),
            _ if disabled => (Surface::Inert, idle.1),
            // Hovering the current one of a set to choose from leaves it
            // as it is, so the pointer passing over is never taken for a
            // change of choice.
            (_, true) if item => (Surface::ItemChosen, Edge::Accent),
            (true, false) if item => (Surface::ItemHovered, Edge::Clear),
            (_, true) if card => (Surface::Chosen, Edge::Accent),
            (true, false) if card => (Surface::Hovered, Edge::Card),
            (true, _) => (Surface::Hovered, Edge::Hovered),
            (false, true) => (Surface::Chosen, Edge::Accent),
            (false, false) => idle,
        };
        surface.set_if_neq(fill);
        if let (Some(mut edge), true) = (edge, card || item) {
            edge.set_if_neq(frame);
        }
    }
}

/// Plays a button's [`Click`] as it's pressed, not once it's let go and
/// activates, unless it can't be.
fn click(
    press: On<PointerPress>,
    buttons: Query<&Click, Without<bevy::ui::InteractionDisabled>>,
    mut sounds: ResMut<Sounds>,
    time: Res<Time>,
) {
    let Ok(click) = buttons.get(press.entity) else {
        return;
    };
    let sounds_it = match press.button {
        PointerButton::Primary => true,
        PointerButton::Secondary => click.right,
        PointerButton::Middle => false,
    };
    if sounds_it {
        click.play(&mut sounds, &time);
    }
}

fn paint(theme: Res<Theme>, mut nodes: Query<(Ref<Surface>, &mut BackgroundColor)>) {
    for (surface, mut colour) in &mut nodes {
        if theme.is_changed() || surface.is_changed() {
            colour.set_if_neq(BackgroundColor(theme.surface(*surface)));
        }
    }
}

fn ink(theme: Res<Theme>, mut texts: Query<(Ref<Ink>, &mut TextColor)>) {
    for (ink, mut colour) in &mut texts {
        if theme.is_changed() || ink.is_changed() {
            colour.set_if_neq(TextColor(theme.ink(*ink)));
        }
    }
}

/// The colour of [`Surface::Flash`], whatever the theme: it's to catch the
/// eye.
const FLASH: Color = Color::srgb(1.0, 0.78, 0.1);

fn edge(theme: Res<Theme>, mut nodes: Query<(Ref<Edge>, &mut BorderColor)>) {
    for (edge, mut colour) in &mut nodes {
        if theme.is_changed() || edge.is_changed() {
            colour.set_if_neq(BorderColor::all(theme.edge(*edge)));
        }
    }
}

fn shade(theme: Res<Theme>, mut pictures: Query<(Ref<Shade>, &mut ImageNode)>) {
    for (shade, mut image) in &mut pictures {
        let colour = theme.shade(*shade);
        if (theme.is_changed() || shade.is_changed()) && image.color != colour {
            image.color = colour;
        }
    }
}

fn fill(
    theme: Res<Theme>,
    meters: Query<(Ref<Meter>, &Children)>,
    mut fills: Query<(&mut Node, &mut BackgroundColor), With<MeterFill>>,
) {
    for (meter, children) in &meters {
        if !theme.is_changed() && !meter.is_changed() {
            continue;
        }
        let share = meter.share.clamp(0.0, 1.0);
        for &child in children {
            let Ok((mut node, mut colour)) = fills.get_mut(child) else {
                continue;
            };
            let width = percent(share * 100.0);
            if node.width != width {
                node.width = width;
            }
            colour.set_if_neq(BackgroundColor(theme.gauge(meter.gauge, share)));
        }
    }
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

/// Part of the interface that takes clicks, so they don't go to the map
/// under it, which it can only tell while it knows where the cursor is.
#[derive(Component)]
#[require(RelativeCursorPosition)]
pub struct Blocks;

/// Part of the interface whose clicks are the map's, even drawn over a
/// panel that [`Blocks`] them, such as the minimap.
#[derive(Component)]
pub struct OfMap;

/// What's under the cursor of what takes clicks from the map and what
/// gives them back.
#[derive(SystemParam)]
pub struct Panels<'w, 's> {
    blocking: Query<'w, 's, Pointed, With<Blocks>>,
    giving: Query<'w, 's, Pointed, With<OfMap>>,
}

type Pointed = (
    &'static RelativeCursorPosition,
    &'static InheritedVisibility,
    &'static ComputedStackIndex,
);

impl Panels<'_, '_> {
    /// Whether the cursor is on a panel, with nothing of the map's drawn
    /// over it there.
    pub fn under_cursor(&self) -> bool {
        fn top<F: bevy::ecs::query::QueryFilter>(q: &Query<Pointed, F>) -> Option<u32> {
            (q.iter())
                .filter(|(p, shown, _)| shown.get() && p.cursor_over)
                .map(|(.., stack)| stack.0)
                .max()
        }
        top(&self.blocking) > top(&self.giving)
    }
}

/// Whether the cursor is off every panel, so clicks go to the map.
pub fn pointer_away(panels: Panels) -> bool {
    !panels.under_cursor()
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    #[test]
    fn a_tooltip_boxs_words_are_its_texts_with_a_row_on_one_line() {
        let mut world = World::new();
        let shown = || (Node::default(), InheritedVisibility::VISIBLE);
        world.spawn((TooltipBox, shown())).with_children(|tip| {
            tip.spawn((Text::new("Supply "), shown()))
                .with_child(TextSpan::new("Drop"));
            let row = Node {
                flex_direction: FlexDirection::Row,
                ..default()
            };
            tip.spawn((row, InheritedVisibility::VISIBLE))
                .with_children(|row| {
                    row.spawn((Text::new("Cost"), shown()));
                    row.spawn((Text::new("400"), shown()));
                });
            let hidden = Node {
                display: Display::None,
                ..default()
            };
            tip.spawn((Text::new("Recharging"), hidden.clone()));
            tip.spawn((hidden, InheritedVisibility::VISIBLE))
                .with_child((Text::new("Within"), shown()));
        });
        let hidden = Node {
            display: Display::None,
            ..default()
        };
        world
            .spawn((TooltipBox, hidden, InheritedVisibility::VISIBLE))
            .with_child((Text::new("Other"), shown()));
        assert_eq!(
            tooltip_words(&mut world),
            Some(vec!["Supply Drop".to_string(), "Cost 400".to_string()])
        );
    }

    #[test]
    fn a_widget_plays_the_sound_its_layout_names() {
        let audio = |click: Click, named| click.named(named).map(|c| (c.audio, c.right));
        // Its kind's own where the layout names none.
        assert_eq!(audio(Click::SLIDER, None), Some(("slider_bar", false)));
        assert_eq!(audio(Click::PUSH, Some("")), Some(("push_button", true)));
        // The layout's in its place, pressed as its kind is.
        assert_eq!(audio(Click::SLIDER, Some("popup")), Some(("popup", false)));
        assert_eq!(audio(Click::PUSH, Some("popup")), Some(("popup", true)));
        // None where that's silence.
        assert_eq!(audio(Click::SLIDER, Some("null")), None);
        assert_eq!(audio(Click::PUSH, Some("NULL")), None);
        assert!(CLICKS.contains(&"slider_bar"));
    }

    #[test]
    fn a_sound_named_twice_is_kept_once() {
        assert!(std::ptr::eq(kept("radio_button"), kept("radio_button")));
    }

    #[test]
    fn a_hint_splits_into_its_glyphs_and_words() {
        let red = Color::srgb(1.0, 0.0, 0.0);
        let hint = format!(
            "{}+25  {}{}",
            glyph("money"),
            glyph("ammo"),
            tinted("-20", red)
        );
        assert_eq!(
            pieces(&hint),
            [
                Piece::Glyph("money".into()),
                Piece::Words("+25  ".into(), None),
                Piece::Glyph("ammo".into()),
                Piece::Words("-20".into(), Some(red)),
            ]
        );
        // Where glyphs aren't drawn, only the words are said.
        assert_eq!(
            stretches(&hint),
            [("+25  ".to_string(), None), ("-20".to_string(), Some(red))]
        );
    }

    #[test]
    fn a_hint_splits_into_its_tinted_stretches() {
        let red = Color::srgb(1.0, 0.0, 0.0);
        let hint = format!("Health {} now", tinted("45/60", red));
        let said = stretches(&hint);
        assert_eq!(said.len(), 3);
        assert_eq!(said[0], ("Health ".to_string(), None));
        assert_eq!(said[1].0, "45/60");
        assert_eq!(
            said[1].1.map(|c| c.to_srgba().to_u8_array()),
            Some([255, 0, 0, 255])
        );
        assert_eq!(said[2], (" now".to_string(), None));
        assert_eq!(stretches("plain"), [("plain".to_string(), None)]);
    }

    #[test]
    fn black_and_white_give_greys() {
        let theme = Theme {
            tint: Color::BLACK,
            light: Color::WHITE,
            ..default()
        };
        let grey = |s| theme.surface(s).to_srgba();
        assert!((grey(Surface::Panel).red - 0.07).abs() < 1e-5);
        assert!((grey(Surface::Hovered).green - 0.3).abs() < 1e-5);
        assert_eq!(grey(Surface::Hud).alpha, 0.92);
    }

    #[test]
    fn a_panel_blocking_the_map_knows_where_the_cursor_is() {
        let mut world = World::new();
        let panel = world.spawn(Blocks).id();
        assert!(world.get::<RelativeCursorPosition>(panel).is_some());
    }

    #[test]
    fn a_panel_is_its_tint_lit_a_little() {
        let theme = Theme::from(Palette {
            tint: Color::srgb_u8(0x0f, 0x14, 0x0c),
            light: Color::srgb_u8(0xdc, 0xd9, 0xc6),
            accent: Color::WHITE,
        });
        let [r, g, b, _] = theme.surface(Surface::Panel).to_srgba().to_u8_array();
        // AA's logo's ground, from its tint, give or take rounding.
        assert!(r.abs_diff(0x1d) <= 1 && g.abs_diff(0x22) <= 1 && b.abs_diff(0x19) <= 1);
    }

    #[test]
    fn a_hint_is_said_in_the_box_its_pane_docks() {
        let mut app = App::new();
        app.init_resource::<UiScale>()
            .init_resource::<Hinted>()
            .init_resource::<Tooltips>()
            .add_systems(Startup, spawn_hint)
            .add_systems(Update, hint);
        let world = app.world_mut();
        let docked = world.spawn(hint_box(Node::default(), Val::Auto)).id();
        let other = world.spawn(hint_box(Node::default(), Val::Auto)).id();
        let pane = world.spawn(Docks(docked)).id();
        world.spawn(Docks(other));
        let on = (Hint("Entrenched".into()), Hovered(true));
        world.spawn((on, InheritedVisibility::VISIBLE, ChildOf(pane)));
        app.update();
        let world = app.world_mut();
        let by_pointer = world
            .query_filtered::<Entity, With<ByPointer>>()
            .single(world)
            .unwrap();
        let shown = |e: Entity| world.get::<Node>(e).map(|n| n.display);
        assert_eq!(shown(docked), Some(Display::Flex));
        assert_eq!(shown(other), Some(Display::None));
        assert_eq!(shown(by_pointer), Some(Display::None));
        let text = world.get::<Children>(docked).unwrap()[0];
        let words: String = (world.get::<Children>(text).unwrap().iter())
            .filter(|&w| world.get::<HintWord>(w).is_some())
            .map(|w| world.get::<TextSpan>(w).unwrap().0.clone())
            .collect();
        assert_eq!(words, "Entrenched");
        let hinted = world.resource::<Hinted>().0.clone();
        assert_eq!(
            hinted.map(|h| (h.dock, h.hint)),
            Some((docked, "Entrenched".into()))
        );
    }

    #[test]
    fn a_hint_beneath_its_part_is_said_under_it() {
        let mut app = App::new();
        app.init_resource::<UiScale>()
            .init_resource::<Hinted>()
            .init_resource::<Tooltips>()
            .add_systems(Startup, spawn_hint)
            .add_systems(Update, hint);
        let world = app.world_mut();
        let part = ComputedNode {
            size: Vec2::new(200.0, 20.0),
            inverse_scale_factor: 0.5,
            ..default()
        };
        let place = bevy::ui::UiGlobalTransform::from_translation(Vec2::new(300.0, 110.0));
        let on = (Hint("Ping 80ms".into()), Hovered(true), HintBeneath);
        world.spawn((on, part, place, InheritedVisibility::VISIBLE));
        app.update();
        let world = app.world_mut();
        let by_pointer = world
            .query_filtered::<&Node, With<ByPointer>>()
            .single(world)
            .unwrap();
        assert_eq!(by_pointer.display, Display::Flex);
        // Its left edge at the part's, its top at the part's foot, in the
        // interface's own units.
        assert_eq!((by_pointer.left, by_pointer.top), (px(100.0), px(60.0)));
    }

    #[test]
    fn no_hint_is_said_while_tooltips_are_off() {
        let mut app = App::new();
        app.init_resource::<UiScale>()
            .init_resource::<Hinted>()
            .insert_resource(Tooltips(false))
            .add_systems(Startup, spawn_hint)
            .add_systems(Update, hint);
        let world = app.world_mut();
        let docked = world.spawn(hint_box(Node::default(), Val::Auto)).id();
        let pane = world.spawn(Docks(docked)).id();
        let on = (Hint("Entrenched".into()), Hovered(true));
        world.spawn((on, InheritedVisibility::VISIBLE, ChildOf(pane)));
        app.update();
        let world = app.world();
        assert_eq!(
            world.get::<Node>(docked).map(|n| n.display),
            Some(Display::None)
        );
        assert_eq!(world.resource::<Hinted>().0, None);
        app.world_mut().resource_mut::<Tooltips>().0 = true;
        app.update();
        let world = app.world();
        assert_eq!(
            world.get::<Node>(docked).map(|n| n.display),
            Some(Display::Flex)
        );
    }

    fn lit(hovered: bool, chosen: bool, card: bool) -> Edge {
        let mut app = App::new();
        app.add_systems(Update, highlight);
        let mut button = app.world_mut().spawn((
            MenuButton,
            Hovered(hovered),
            Chosen(chosen),
            Surface::Button,
            Edge::Lit,
        ));
        if card {
            button.insert(Card);
        }
        let button = button.id();
        app.update();
        *app.world().get::<Edge>(button).unwrap()
    }

    #[test]
    fn a_checkbox_is_ticked_while_on_and_muted_while_it_cant_be_pressed() {
        let mut app = App::new();
        app.add_systems(Update, (highlight, tick).chain());
        let checkbox = (app.world_mut())
            .spawn(checkbox(Node::default(), "Names", Font::Body))
            .id();
        let seen = |app: &mut App| {
            let world = app.world_mut();
            let fill = *world
                .query_filtered::<&Surface, With<Tick>>()
                .single(world)
                .unwrap();
            let ink = *world.query::<&Ink>().single(world).unwrap();
            (fill, ink, *world.get::<Surface>(checkbox).unwrap())
        };
        app.update();
        assert_eq!(seen(&mut app), (Surface::Clear, Ink::Body, Surface::Clear));
        app.world_mut().entity_mut(checkbox).insert(Chosen(true));
        app.update();
        assert_eq!(seen(&mut app), (Surface::Accent, Ink::Body, Surface::Clear));
        let disabled = bevy::ui::InteractionDisabled;
        app.world_mut().entity_mut(checkbox).insert(disabled);
        app.update();
        assert_eq!(seen(&mut app), (Surface::Inert, Ink::Muted, Surface::Clear));
        let world = app.world_mut();
        let square = world.get::<Children>(checkbox).unwrap()[0];
        assert_eq!(world.get::<Edge>(square), Some(&Edge::Card));
    }

    #[test]
    fn a_list_item_is_framed_only_while_chosen_and_unchanged_by_hovering_then() {
        let seen = |hovered: bool, chosen: bool| {
            let mut app = App::new();
            app.add_systems(Update, highlight);
            let world = app.world_mut();
            let item = world.spawn(list_item(Node::default())).id();
            world
                .entity_mut(item)
                .insert((Hovered(hovered), Chosen(chosen)));
            app.update();
            let world = app.world();
            (
                *world.get::<Surface>(item).unwrap(),
                *world.get::<Edge>(item).unwrap(),
            )
        };
        assert_eq!(seen(false, false), (Surface::Clear, Edge::Clear));
        assert_eq!(seen(true, false), (Surface::ItemHovered, Edge::Clear));
        assert_eq!(seen(false, true), (Surface::ItemChosen, Edge::Accent));
        assert_eq!(seen(true, true), (Surface::ItemChosen, Edge::Accent));
    }

    #[test]
    fn a_cards_frame_lights_only_while_chosen() {
        assert_eq!(lit(true, false, true), Edge::Card);
        assert_eq!(lit(false, true, true), Edge::Accent);
        assert_eq!(lit(true, true, true), Edge::Accent);
        assert_eq!(lit(false, false, true), Edge::Card);
    }

    #[test]
    fn a_card_is_filled_faintly_while_hovered_unless_chosen() {
        let mut app = App::new();
        app.add_systems(Update, highlight);
        let world = app.world_mut();
        let card = world.spawn(toggle("Tutorial", Font::Large)).id();
        world.entity_mut(card).insert(Hovered(true));
        app.update();
        assert_eq!(app.world().get::<Surface>(card), Some(&Surface::Hovered));
        app.world_mut().entity_mut(card).insert(Chosen(true));
        app.update();
        assert_eq!(app.world().get::<Surface>(card), Some(&Surface::Chosen));
    }

    #[test]
    fn other_buttons_keep_their_own_frames() {
        assert_eq!(lit(true, false, false), Edge::Lit);
    }

    #[test]
    fn a_meter_fills_to_its_share() {
        let mut app = App::new();
        app.init_resource::<Theme>().add_systems(Update, fill);
        let bar = app
            .world_mut()
            .spawn(meter(Node::default(), Gauge::Health))
            .id();
        app.world_mut().get_mut::<Meter>(bar).unwrap().share = 0.25;
        app.update();
        let child = app.world().get::<Children>(bar).unwrap()[0];
        let node = app.world().get::<Node>(child).unwrap();
        assert_eq!(node.width, percent(25));
        let colour = app.world().get::<BackgroundColor>(child).unwrap().0;
        assert_eq!(colour, Theme::default().gauge(Gauge::Health, 0.25));
    }

    #[test]
    fn retinting_repaints_what_is_up() {
        let mut app = App::new();
        app.init_resource::<Theme>()
            .add_systems(Update, (paint, ink, edge));
        let card = app.world_mut().spawn(framed(Node::default())).id();
        app.update();
        let tint = Color::srgb(0.0, 0.1, 0.2);
        app.world_mut().resource_mut::<Theme>().tint = tint;
        app.update();
        let background = app.world().get::<BackgroundColor>(card).unwrap();
        assert_eq!(background.0, tint);
    }

    /// Spawns a node the cursor is on, `stack` deep in the UI.
    fn pointed(world: &mut World, stack: u32, marker: impl Bundle) {
        let cursor = RelativeCursorPosition {
            cursor_over: true,
            normalized: Some(Vec2::ZERO),
        };
        world.spawn((
            cursor,
            InheritedVisibility::VISIBLE,
            ComputedStackIndex(stack),
            marker,
        ));
    }

    fn on_panel(world: &mut World) -> bool {
        world
            .run_system_once(|panels: Panels| panels.under_cursor())
            .unwrap()
    }

    #[test]
    fn the_map_over_a_panel_takes_the_click() {
        let mut world = World::new();
        assert!(!on_panel(&mut world));
        pointed(&mut world, 3, Blocks);
        assert!(on_panel(&mut world));
        pointed(&mut world, 5, OfMap);
        assert!(!on_panel(&mut world));
        pointed(&mut world, 7, Blocks);
        assert!(on_panel(&mut world));
    }
}
