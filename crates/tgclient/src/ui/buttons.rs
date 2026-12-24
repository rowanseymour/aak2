//! Buttons: what they're called, how they light, and their sounds.

use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui_widgets::Button;

use super::controls::{Checkbox, ListItem};
use super::fonts::{Font, label, text};
use super::theme::{Edge, Ink, Surface};
use crate::sound::Sounds;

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
    /// ([sounds](../../../../docs/spec/sounds.toml#interface-sounds)).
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

/// Laid out like a [`button`], but for something not there yet.
pub fn disabled(words: impl Into<String>, size: Font) -> impl Bundle {
    (
        inert(card(padded())),
        Card,
        children![label(words, size, Ink::Muted)],
    )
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
pub(super) fn highlight(mut buttons: Query<Lighting, With<MenuButton>>) {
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
pub(super) fn click(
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
