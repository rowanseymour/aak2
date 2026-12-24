//! What's said of the part of the interface the pointer's on.

use bevy::picking::hover::Hovered;
use bevy::prelude::*;

use super::fonts::{Font, Marked, font, label};
use super::panels::{CORNER, layer, panel};
use super::theme::{Ink, Surface};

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
pub(super) struct HintBox;

/// The box for the hints of what no pane docks.
#[derive(Component)]
pub(super) struct ByPointer;

/// The parts of the hint's text after the first: a name's key, then the
/// rest of the name.
#[derive(Component)]
pub(super) struct HintSpan(usize);

/// The stretches of a hint's own words, after its name's, as last said.
#[derive(Component, Default)]
pub(super) struct HintWords(Vec<(String, Option<Color>)>);

/// One of the stretches [`HintWords`] says.
#[derive(Component)]
pub(super) struct HintWord;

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

pub(super) fn spawn_hint(mut commands: Commands) {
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
pub(super) fn hint(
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

#[cfg(test)]
mod tests {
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
}
