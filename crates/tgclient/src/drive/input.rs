//! Working the interface without a mouse or keyboard, so the driver
//! can reach every screen.
//!
//! A button goes by its [`ButtonId`]. Clicking one activates it directly,
//! with nothing hovered; right-clicking one has it take a right click
//! where it stands. Either only where a person could: not one under
//! whatever [`Covers`] the screen, nor one that's disabled.

use bevy::camera::NormalizedRenderTarget;
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput, NativeKey};
use bevy::input::mouse::MouseButtonInput;
use bevy::picking::backend::HitData;
use bevy::picking::events::{Pointer, PointerDragDrop};
use bevy::picking::hover::Hovered;
use bevy::picking::pointer::{Location, PointerId};
use bevy::prelude::*;
use bevy::ui::{CalculatedClip, RelativeCursorPosition, UiGlobalTransform};
use bevy::ui_widgets::{Activate, Button};
use bevy::window::PrimaryWindow;

use crate::keys::Chord;
use crate::ui::{ButtonId, Chosen, Covers, Hint};

/// Why something a person would do to the interface can't be done, as a
/// kind to tell refusals apart by and the reason, which a reply
/// sends as data.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum Refused {
    /// No button by that id is on screen where it can be reached.
    Missing { button: String },
    /// The button can't be pressed at all.
    Disabled { button: String },
    /// The button can be pressed, but only says why it can't do anything.
    Dimmed { button: String, why: String },
    /// What's named isn't a key.
    NotAKey { key: String },
    /// The thing clicked is one the player can't point at, as it's out of
    /// sight.
    OutOfSight { thing: u32 },
    /// A panel would take the click meant for the map: the display panel
    /// that's up, by the button that opens it, which keeps the map from
    /// clicks, or else one under the cursor.
    Covered { panel: Option<String> },
    /// The player knows of no such thing.
    Unknown { thing: u32 },
    /// It's done only during a match.
    NotInMatch,
    /// It's done only in a match no other machine shares.
    Shared,
    /// It's a cheat, which is taken only with `--dev`: the
    /// request, by name.
    Cheat { request: &'static str },
    /// The request itself is malformed.
    BadRequest { why: String },
    /// Anything else that can't be done, and why.
    Other { why: String },
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Refused::Missing { button } => {
                write!(f, "no button {button:?} to press; ui lists them")
            }
            Refused::Disabled { button } => write!(f, "button {button:?} is disabled"),
            Refused::Dimmed { button, why } => write!(f, "{button} is dimmed: {why}"),
            Refused::NotAKey { key } => write!(f, "{key:?} isn't a key"),
            Refused::OutOfSight { thing } => {
                write!(f, "{thing} can't be clicked: it's out of sight")
            }
            Refused::Covered { panel: Some(panel) } => {
                write!(f, "{panel} is open over the map; close it first")
            }
            Refused::Covered { panel: None } => {
                write!(f, "a panel covers the map there")
            }
            Refused::Unknown { thing } => write!(f, "the player knows of no {thing}"),
            Refused::NotInMatch => write!(f, "only during a match"),
            Refused::Shared => write!(f, "only in a match no other machine shares"),
            Refused::Cheat { request } => write!(f, "{request} is a cheat, only with --dev"),
            Refused::BadRequest { why } | Refused::Other { why } => write!(f, "{why}"),
        }
    }
}

impl From<String> for Refused {
    fn from(why: String) -> Refused {
        Refused::Other { why }
    }
}

impl From<&str> for Refused {
    fn from(why: &str) -> Refused {
        Refused::Other { why: why.into() }
    }
}

impl From<Refused> for String {
    fn from(refused: Refused) -> String {
        refused.to_string()
    }
}

/// A button on screen that can be pressed.
pub struct Seen {
    pub(crate) entity: Entity,
    pub id: String,
    /// The current choice of its group, or switched on.
    pub chosen: bool,
    middle: Vec2,
    height: f32,
}

/// What's on screen to press: the buttons, in reading order, and how many
/// more have no id to press them by.
pub fn buttons(world: &mut World) -> (Vec<Seen>, usize) {
    let cover = topmost_cover(world);
    type Parts<'a> = (
        Entity,
        &'a ComputedNode,
        &'a UiGlobalTransform,
        &'a InheritedVisibility,
        Option<&'a ButtonId>,
        Option<&'a Chosen>,
    );
    let mut query = world.query_filtered::<Parts, With<Button>>();
    let world = &*world;
    let mut unnamed = 0;
    let mut seen = Vec::new();
    for (entity, node, at, shown, id, chosen) in query.iter(world) {
        if !within_reach(world, cover, entity, node, shown) {
            continue;
        }
        let Some(id) = id else {
            unnamed += 1;
            continue;
        };
        seen.push(Seen {
            entity,
            id: id.0.clone(),
            chosen: chosen.is_some_and(|c| c.0),
            middle: at.translation,
            height: node.size.y,
        });
    }
    // Down the screen, then along each row: those whose middles are within
    // half the height of the row's first.
    seen.sort_by(|a, b| a.middle.y.total_cmp(&b.middle.y));
    let mut from = 0;
    for at in 1..=seen.len() {
        let first = &seen[from];
        if at == seen.len() || seen[at].middle.y - first.middle.y > first.height / 2.0 {
            seen[from..at].sort_by(|a, b| a.middle.x.total_cmp(&b.middle.x));
            from = at;
        }
    }
    (seen, unnamed)
}

/// Activates the button with this id.
pub fn click(world: &mut World, id: &str) -> Result<(), Refused> {
    let (button, _) = pressable(world, id)?;
    world.trigger(Activate { entity: button });
    world.flush();
    Ok(())
}

/// Clicks the button with id `id` with the right mouse button, as a
/// person would: it's pressed and clicked where it stands, with the right
/// button just let go, so it activates as a button does for any click and
/// whatever answers a right click gets one.
pub fn right_click(world: &mut World, id: &str) -> Result<(), Refused> {
    let (entity, middle) = pressable(world, id)?;
    let mut mouse = (world.get_resource_mut::<ButtonInput<MouseButton>>())
        .ok_or("there's no mouse to right-click with")?;
    mouse.press(MouseButton::Right);
    mouse.release(MouseButton::Right);
    // Pressed first, so what tells which button went down hears it.
    world.trigger(PointerPress {
        entity,
        pointer: mouse_at(middle),
        button: PointerButton::Secondary,
        hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
        count: 1,
    });
    world.entity_mut(entity).insert(bevy::ui::Pressed);
    world.trigger(PointerClick {
        entity,
        pointer: mouse_at(middle),
        button: PointerButton::Secondary,
        hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
        duration: std::time::Duration::ZERO,
        count: 1,
    });
    world.flush();
    if let Ok(mut button) = world.get_entity_mut(entity) {
        button.remove::<bevy::ui::Pressed>();
    }
    Ok(())
}

/// Moves the slider with id `id` to `share` of the way along, as dragging
/// its thumb there would.
pub fn slide(world: &mut World, id: &str, share: f32) -> Result<(), String> {
    let (slider, _) = reachable(world, id)?;
    if world.get::<bevy::ui_widgets::Slider>(slider).is_none() {
        return Err(format!("{id:?} isn't a slider"));
    }
    if world.get::<bevy::ui::InteractionDisabled>(slider).is_some() {
        return Err(format!("slider {id:?} is disabled"));
    }
    world.trigger(bevy::ui_widgets::ValueChange {
        source: slider,
        value: share.clamp(0.0, 1.0),
        is_final: true,
    });
    world.flush();
    Ok(())
}

/// Drags the part of the interface with id `from` and drops it on the
/// one with id `to`, as the mouse would.
pub fn drag(world: &mut World, from: &str, to: &str) -> Result<(), String> {
    let (dropped, _) = reachable(world, from)?;
    let (entity, middle) = reachable(world, to)?;
    world.trigger(PointerDragDrop {
        entity,
        pointer: mouse_at(middle),
        button: PointerButton::Primary,
        dropped,
        hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
    });
    world.flush();
    Ok(())
}

/// The mouse, at `position` on the screen.
fn mouse_at(position: Vec2) -> Pointer {
    let target = NormalizedRenderTarget::None {
        width: 0,
        height: 0,
    };
    Pointer::new(PointerId::Mouse, Location { target, position })
}

/// The part of the interface on screen with id `id`, button or not, and
/// where its middle is, only where a person could reach it.
fn reachable(world: &mut World, id: &str) -> Result<(Entity, Vec2), String> {
    let cover = topmost_cover(world);
    type Parts<'a> = (
        Entity,
        &'a ButtonId,
        &'a ComputedNode,
        &'a UiGlobalTransform,
        &'a InheritedVisibility,
    );
    let mut named = world.query::<Parts>();
    let world = &*world;
    let found = named.iter(world).find(|(entity, named, node, _, shown)| {
        within_reach(world, cover, *entity, node, shown) && named.0.eq_ignore_ascii_case(id)
    });
    match found {
        Some((entity, _, _, at, _)) => Ok((entity, at.translation)),
        None => Err(format!("nothing called {id:?} on screen")),
    }
}

/// The button on screen with id `id`, and where its middle is.
fn seen(world: &mut World, id: &str) -> Result<(Entity, Vec2), Refused> {
    let (seen, _) = buttons(world);
    let button = seen.iter().find(|b| b.id.eq_ignore_ascii_case(id));
    let button = button.ok_or_else(|| Refused::Missing { button: id.into() })?;
    Ok((button.entity, button.middle))
}

/// [`seen`], if it can be pressed.
fn pressable(world: &mut World, id: &str) -> Result<(Entity, Vec2), Refused> {
    let (button, middle) = seen(world, id)?;
    if world.get::<bevy::ui::InteractionDisabled>(button).is_some() {
        return Err(Refused::Disabled { button: id.into() });
    }
    Ok((button, middle))
}

/// What covers the screen topmost, which only what's on it can be reached
/// past, if anything does.
fn topmost_cover(world: &mut World) -> Option<Entity> {
    let mut covers =
        world.query_filtered::<(Entity, &GlobalZIndex, &InheritedVisibility), With<Covers>>();
    let shown = covers.iter(world).filter(|(.., shown)| shown.get());
    shown.max_by_key(|(_, z, _)| z.0).map(|(e, ..)| e)
}

/// Whether a person could reach `entity`: it's shown, has a size, and is
/// on `cover`, if something covers the screen.
fn within_reach(
    world: &World,
    cover: Option<Entity>,
    entity: Entity,
    node: &ComputedNode,
    shown: &InheritedVisibility,
) -> bool {
    shown.get() && node.size.min_element() > 0.0 && cover.is_none_or(|c| on(world, c, entity))
}

/// Whether `entity` is on `cover`.
fn on(world: &World, cover: Entity, entity: Entity) -> bool {
    let parent = |e: Entity| world.get::<ChildOf>(e).map(ChildOf::parent);
    std::iter::successors(parent(entity), |&e| parent(e)).any(|e| e == cover)
}

/// The button with id `id`, or else the part of the interface with that
/// id that says something when hovered, such as the object display's
/// economy line.
fn hoverable(world: &mut World, id: &str) -> Result<Entity, Refused> {
    if let Ok((button, _)) = seen(world, id) {
        return Ok(button);
    }
    let cover = topmost_cover(world);
    type Parts<'a> = (
        Entity,
        &'a ButtonId,
        &'a ComputedNode,
        &'a InheritedVisibility,
    );
    let mut hints = world.query_filtered::<Parts, (With<Hint>, Without<Button>)>();
    let world = &*world;
    let mut found = hints.iter(world).filter(|(entity, named, node, shown)| {
        within_reach(world, cover, *entity, node, shown) && named.0.eq_ignore_ascii_case(id)
    });
    match found.next() {
        Some((entity, ..)) => Ok(entity),
        None => Err(Refused::Missing { button: id.into() }),
    }
}

/// The button the pointer is held over, by [`hover`], as if the mouse were
/// on it.
#[derive(Resource, Default)]
pub struct Over(Option<Entity>);

/// Holds the pointer over the button with id `id`, showing what hovering
/// on it would, or with none, takes it off.
pub fn hover(world: &mut World, id: Option<&str>) -> Result<(), Refused> {
    let button = id.map(|id| hoverable(world, id)).transpose()?;
    world.resource_mut::<Over>().0 = button;
    Ok(())
}

/// Keeps the button [`hover`] chose hovered, after picking has found the
/// mouse over nothing.
pub fn hold_over(mut commands: Commands, over: Res<Over>, hovered: Query<&Hovered>) {
    let Some(button) = over.0 else {
        return;
    };
    if hovered.get(button).is_ok_and(|h| !h.0) {
        commands.entity(button).insert(Hovered(true));
    }
}

/// Presses or lets go of a mouse button, wherever the cursor is.
pub fn mouse(world: &mut World, button: MouseButton, state: ButtonState) {
    let window = primary(world);
    world.write_message(MouseButtonInput {
        button,
        state,
        window,
    });
}

fn primary(world: &mut World) -> Entity {
    let mut windows = world.query_filtered::<Entity, With<PrimaryWindow>>();
    windows.iter(world).next().unwrap_or(Entity::PLACEHOLDER)
}

/// The keys a chord holds down, written as a hotkey file does, such as
/// `ctrl-s`: pressed as if on the keyboard, for [`release`] to let go a
/// frame later, once whatever answers to them has seen them down together.
pub fn press(world: &mut World, chord: &str) -> Result<Vec<KeyCode>, Refused> {
    let chord = chord.to_lowercase();
    let parsed = Chord::parse(&chord).ok_or_else(|| Refused::NotAKey { key: chord.clone() })?;
    let held = [
        (parsed.ctrl, KeyCode::ControlLeft),
        (parsed.alt, KeyCode::AltLeft),
        (parsed.shift, KeyCode::ShiftLeft),
        (true, parsed.key),
    ];
    let keys: Vec<KeyCode> = (held.iter()).filter(|(on, _)| *on).map(|k| k.1).collect();
    // What it types alone or shifted, for a field that has the keyboard.
    let typed = chord.rsplit('-').next().filter(|k| k.chars().count() == 1);
    let typed = typed
        .filter(|_| !parsed.ctrl && !parsed.alt)
        .map(|k| match parsed.shift {
            true => k.to_uppercase(),
            false => k.to_string(),
        });
    for &key in &keys {
        let logical = match (key, &typed) {
            (KeyCode::Space, _) => Key::Space,
            (k, Some(c)) if k == parsed.key => Key::Character(c.as_str().into()),
            _ => Key::Unidentified(NativeKey::Unidentified),
        };
        send(world, key, logical, ButtonState::Pressed);
    }
    Ok(keys)
}

/// Holds `keys` down, with nothing typed, for [`release`] to let go.
pub fn hold(world: &mut World, keys: &[KeyCode]) {
    for &key in keys {
        let logical = Key::Unidentified(NativeKey::Unidentified);
        send(world, key, logical, ButtonState::Pressed);
    }
}

/// Lets go of what [`press`] pressed.
pub fn release(world: &mut World, keys: &[KeyCode]) {
    for &key in keys.iter().rev() {
        let logical = Key::Unidentified(NativeKey::Unidentified);
        send(world, key, logical, ButtonState::Released);
    }
}

fn send(world: &mut World, key_code: KeyCode, logical_key: Key, state: ButtonState) {
    let window = primary(world);
    world.write_message(KeyboardInput {
        key_code,
        logical_key,
        state,
        text: None,
        repeat: false,
        window,
    });
}

/// Where across the minimap the driver has put the cursor, -0.5 to
/// 0.5 from its centre each way, for a run with no window to have one.
#[derive(Resource, Default)]
pub struct OnMinimap(pub Option<Vec2>);

/// Has the interface find the cursor where [`OnMinimap`] puts it, as it
/// would a mouse there: over the minimap, and over whatever else is drawn
/// at that point of the screen.
pub(crate) fn hold_on_minimap(
    on: Res<OnMinimap>,
    mut held: Local<bool>,
    views: Query<
        (&ComputedNode, &UiGlobalTransform, &InheritedVisibility),
        With<crate::minimap::MinimapView>,
    >,
    mut nodes: Query<(
        &mut RelativeCursorPosition,
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
        Option<&CalculatedClip>,
    )>,
) {
    let Some(across) = on.0 else {
        // The interface leaves what it doesn't show as it was, so what
        // this held the cursor over is let go of here.
        if std::mem::take(&mut *held) {
            for (mut cursor, ..) in &mut nodes {
                cursor.set_if_neq(RelativeCursorPosition::default());
            }
        }
        return;
    };
    *held = true;
    let shown = views.iter().find(|(.., shown)| shown.get());
    let point = shown.map(|(node, at, _)| at.transform_point2(across * node.size));
    for (mut cursor, node, at, shown, clip) in &mut nodes {
        let over = point.is_some_and(|p| {
            shown.get() && node.contains_point(*at, p) && clip.is_none_or(|c| c.contains_point(p))
        });
        cursor.set_if_neq(RelativeCursorPosition {
            cursor_over: over,
            normalized: point.and_then(|p| node.normalize_point(*at, p)),
        });
    }
}

#[cfg(test)]
mod tests {
    use bevy::ui::ComputedNode;

    use super::*;

    #[test]
    fn the_driven_cursor_on_the_minimap_is_over_what_is_drawn_there() {
        let mut world = bevy::ecs::world::World::new();
        let node = |size: f32, x: f32| {
            let node = ComputedNode {
                size: Vec2::splat(size),
                ..default()
            };
            let at = UiGlobalTransform::from_translation(Vec2::new(x, 100.0));
            (
                node,
                at,
                InheritedVisibility::VISIBLE,
                RelativeCursorPosition::default(),
            )
        };
        let minimap = world
            .spawn((node(100.0, 100.0), crate::minimap::MinimapView))
            .id();
        let over = world.spawn(node(20.0, 125.0)).id();
        let away = world.spawn(node(20.0, 300.0)).id();
        world.insert_resource(OnMinimap(Some(Vec2::new(0.25, 0.0))));
        world.run_system_cached(hold_on_minimap).unwrap();
        let cursor =
            |world: &bevy::ecs::world::World, e| *world.get::<RelativeCursorPosition>(e).unwrap();
        assert!(cursor(&world, minimap).cursor_over);
        assert_eq!(
            cursor(&world, minimap).normalized,
            Some(Vec2::new(0.25, 0.0))
        );
        assert!(cursor(&world, over).cursor_over, "drawn at the same point");
        assert!(!cursor(&world, away).cursor_over);
        world
            .entity_mut(minimap)
            .insert(InheritedVisibility::HIDDEN);
        world.run_system_cached(hold_on_minimap).unwrap();
        assert!(!cursor(&world, over).cursor_over, "no minimap to be on");
        // Taken off the minimap, a hidden one isn't left with it.
        world
            .entity_mut(minimap)
            .insert(InheritedVisibility::VISIBLE);
        world.run_system_cached(hold_on_minimap).unwrap();
        world
            .entity_mut(minimap)
            .insert(InheritedVisibility::HIDDEN);
        world.resource_mut::<OnMinimap>().0 = None;
        world.run_system_cached(hold_on_minimap).unwrap();
        assert!(!cursor(&world, minimap).cursor_over, "let go of");
    }
    use crate::ui::{called, scrim};

    #[derive(Resource, Default)]
    struct Clicked(Vec<&'static str>);

    fn spawn(world: &mut World, id: &'static str, at: Vec2) -> Entity {
        let node = ComputedNode {
            size: Vec2::splat(10.0),
            ..default()
        };
        let place = UiGlobalTransform::from_translation(at);
        let mut button = world.spawn((Button, node, place, InheritedVisibility::VISIBLE));
        if !id.is_empty() {
            button.insert(called(id));
        }
        button
            .observe(move |_: On<Activate>, mut clicked: ResMut<Clicked>| clicked.0.push(id))
            .id()
    }

    fn world() -> World {
        let mut world = World::new();
        world.init_resource::<Clicked>();
        spawn(&mut world, "launch", Vec2::new(5.0, 50.0));
        spawn(&mut world, "second", Vec2::new(60.0, 9.0));
        spawn(&mut world, "first", Vec2::new(20.0, 10.0));
        spawn(&mut world, "", Vec2::new(30.0, 90.0));
        let hidden = spawn(&mut world, "gone", Vec2::ZERO);
        world.entity_mut(hidden).insert(InheritedVisibility::HIDDEN);
        world.flush();
        world
    }

    fn ids(world: &mut World) -> Vec<String> {
        buttons(world).0.into_iter().map(|b| b.id).collect()
    }

    #[test]
    fn buttons_are_listed_in_reading_order() {
        let mut world = world();
        assert_eq!(ids(&mut world), ["first", "second", "launch"]);
        assert_eq!(buttons(&mut world).1, 1, "one has no id");
    }

    #[test]
    fn clicking_activates_the_one_named() {
        let mut world = world();
        click(&mut world, "launch").unwrap();
        click(&mut world, "Second").unwrap();
        assert_eq!(world.resource::<Clicked>().0, ["launch", "second"]);
        assert!(click(&mut world, "gone").is_err(), "it's hidden");
        assert!(click(&mut world, "nothing").is_err());
    }

    #[test]
    fn a_right_click_is_the_right_buttons_and_lands_where_its_pressed() {
        let mut world = world();
        world.init_resource::<ButtonInput<MouseButton>>();
        let first = buttons(&mut world).0.remove(0).entity;
        world
            .entity_mut(first)
            .observe(|press: On<PointerPress>, mut clicked: ResMut<Clicked>| {
                if press.button == PointerButton::Secondary {
                    clicked.0.push("pressed");
                }
            });
        world.entity_mut(first).observe(
            |click: On<PointerClick>,
             mut clicked: ResMut<Clicked>,
             mouse: Res<ButtonInput<MouseButton>>| {
                let right = click.button == PointerButton::Secondary;
                let there = click.pointer.position == Vec2::new(20.0, 10.0);
                if right && there && mouse.just_released(MouseButton::Right) {
                    clicked.0.push("right");
                }
            },
        );
        right_click(&mut world, "first").unwrap();
        assert_eq!(world.resource::<Clicked>().0, ["pressed", "right"]);
        assert!(
            world.get::<bevy::ui::Pressed>(first).is_none(),
            "let go after"
        );
        assert!(right_click(&mut world, "gone").is_err(), "it's hidden");
    }

    #[test]
    fn a_button_hovered_stays_hovered_until_let_go() {
        let mut world = world();
        world.init_resource::<Over>();
        let mut named = world.query::<(Entity, &ButtonId)>();
        let first = named.iter(&world).find(|(_, id)| id.0 == "first");
        let first = first.map(|(e, _)| e).unwrap();
        world.entity_mut(first).insert(Hovered(false));
        let hovered = |world: &mut World| {
            world.run_system_cached(hold_over).unwrap();
            world.get::<Hovered>(first).unwrap().0
        };
        hover(&mut world, Some("FIRST")).unwrap();
        assert!(hovered(&mut world));
        world.entity_mut(first).insert(Hovered(false));
        assert!(hovered(&mut world), "picking found the mouse elsewhere");
        hover(&mut world, None).unwrap();
        world.entity_mut(first).insert(Hovered(false));
        assert!(!hovered(&mut world));
        assert!(hover(&mut world, Some("gone")).is_err(), "it's hidden");
    }

    #[test]
    fn a_disabled_button_cannot_be_clicked() {
        let mut world = world();
        let launch = ids(&mut world)
            .iter()
            .position(|id| id == "launch")
            .unwrap();
        let entity = buttons(&mut world).0[launch].entity;
        world
            .entity_mut(entity)
            .insert(bevy::ui::InteractionDisabled);
        assert!(click(&mut world, "launch").is_err());
        assert!(world.resource::<Clicked>().0.is_empty());
    }

    #[test]
    fn only_what_is_on_the_top_cover_can_be_pressed() {
        let mut world = world();
        let under = world.spawn((scrim(10), InheritedVisibility::VISIBLE)).id();
        let over = world.spawn((scrim(25), InheritedVisibility::VISIBLE)).id();
        let paused = spawn(&mut world, "pause.quit", Vec2::new(5.0, 5.0));
        let asked = spawn(&mut world, "confirm.ok", Vec2::new(5.0, 5.0));
        world.entity_mut(paused).insert(ChildOf(under));
        world.entity_mut(asked).insert(ChildOf(over));
        assert_eq!(ids(&mut world), ["confirm.ok"]);
        assert!(click(&mut world, "launch").is_err(), "it's covered");
        world.entity_mut(over).despawn();
        assert_eq!(ids(&mut world), ["pause.quit"]);
    }

    #[test]
    fn a_chord_types_only_what_it_would_on_a_keyboard() {
        let typed = |chord: &str| {
            let mut world = World::new();
            world.init_resource::<Messages<KeyboardInput>>();
            press(&mut world, chord).unwrap();
            let mut sent = world.resource_mut::<Messages<KeyboardInput>>();
            let sent = sent.drain();
            let typed = sent.filter_map(|k| match k.logical_key {
                Key::Character(c) => Some(c.to_string()),
                _ => None,
            });
            typed.collect::<Vec<_>>().join("")
        };
        assert_eq!(typed("s"), "s");
        assert_eq!(typed("shift-s"), "S");
        assert_eq!(typed("ctrl-s"), "");
        assert_eq!(typed("f1"), "");
    }
}
