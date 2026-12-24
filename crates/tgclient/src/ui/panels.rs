//! The boxes screens are laid out in, how they stack, and whether the
//! pointer's on one.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui::{ComputedStackIndex, RelativeCursorPosition};

use super::theme::{Edge, Surface};

/// The raised box our interface sets clickable [`choice`](super::choice)s in, so they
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
    /// An open [`Dropdown`](crate::ui::Dropdown)'s list.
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

/// Covers the screen, so that what's under it can't be pressed.
#[derive(Component)]
pub struct Covers;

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
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn a_panel_blocking_the_map_knows_where_the_cursor_is() {
        let mut world = World::new();
        let panel = world.spawn(Blocks).id();
        assert!(world.get::<RelativeCursorPosition>(panel).is_some());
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
