//! Meters, sliders, checkboxes and dropdowns.

use bevy::ecs::observer::IntoEntityObserver;
use bevy::prelude::*;
use bevy::ui_widgets::{Slider, SliderRange, SliderStep, SliderThumb, SliderValue, TrackClick};

use super::buttons::{
    Card, Chosen, called, card, choice_called, clickable, opener, padded, switch,
};
use super::fonts::{Font, label, text};
use super::hints::Hint;
use super::panels::layer;
use super::theme::{Edge, Gauge, Ink, Surface, Theme};

/// A bar on a [`Surface::Track`], filled to a share of its width in a
/// colour that says how that share reads.
#[derive(Component, Clone, Copy, PartialEq, Debug)]
#[require(Surface = Surface::Track)]
pub struct Meter {
    pub gauge: Gauge,
    /// From 0, empty, to 1, full.
    pub share: f32,
}

#[derive(Component)]
pub(super) struct MeterFill;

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
pub(super) fn place_thumbs(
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
pub(super) struct Tick;

/// Fills each [`checkbox`]'s box while it's on, and dims it and mutes its
/// words while it can't be pressed.
pub(super) fn tick(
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

pub(super) fn fill(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::buttons::highlight;
    use bevy::picking::hover::Hovered;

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
}
