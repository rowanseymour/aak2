//! What the interface looks like: its colours, by the part each plays.

use bevy::prelude::*;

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

    /// A [`Meter`](super::Meter) `share` full.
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

/// How much of a [`list_item`](super::list_item)'s fill shows over what's behind it.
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
    /// A [`list_item`](super::list_item) under the pointer: a [`Surface::Hovered`] that lets
    /// what's behind the list, such as a video, show through.
    ItemHovered,
    /// A [`list_item`](super::list_item) that's the current choice, as see-through.
    ItemChosen,
    /// Stands out from the surfaces, such as a [`checkbox`](super::checkbox)'s tick.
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
    /// Frames a [`Card`](super::Card) button, idle: fainter than a [`Edge::Border`], as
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

/// How our interface draws a choice among a [`well`](super::well)'s others, by how far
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

/// What a [`Meter`](super::Meter) measures.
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

pub(super) fn paint(theme: Res<Theme>, mut nodes: Query<(Ref<Surface>, &mut BackgroundColor)>) {
    for (surface, mut colour) in &mut nodes {
        if theme.is_changed() || surface.is_changed() {
            colour.set_if_neq(BackgroundColor(theme.surface(*surface)));
        }
    }
}

pub(super) fn ink(theme: Res<Theme>, mut texts: Query<(Ref<Ink>, &mut TextColor)>) {
    for (ink, mut colour) in &mut texts {
        if theme.is_changed() || ink.is_changed() {
            colour.set_if_neq(TextColor(theme.ink(*ink)));
        }
    }
}

/// The colour of [`Surface::Flash`], whatever the theme: it's to catch the
/// eye.
const FLASH: Color = Color::srgb(1.0, 0.78, 0.1);

pub(super) fn edge(theme: Res<Theme>, mut nodes: Query<(Ref<Edge>, &mut BorderColor)>) {
    for (edge, mut colour) in &mut nodes {
        if theme.is_changed() || edge.is_changed() {
            colour.set_if_neq(BorderColor::all(theme.edge(*edge)));
        }
    }
}

pub(super) fn shade(theme: Res<Theme>, mut pictures: Query<(Ref<Shade>, &mut ImageNode)>) {
    for (shade, mut image) in &mut pictures {
        let colour = theme.shade(*shade);
        if (theme.is_changed() || shade.is_changed()) && image.color != colour {
            image.color = colour;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::panels::framed;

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
}
