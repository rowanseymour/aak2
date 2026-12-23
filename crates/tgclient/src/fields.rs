//! Boxes to type in on the screens around a match: one has the keyboard
//! at a time, taken by pressing it, and Enter in it tells whatever
//! listens.

use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::ui_widgets::Activate;

use crate::ui::{Font, Surface, Theme, card, clickable, padded, text};

pub struct FieldsPlugin;

/// The blue the original lights a box's selected text with
/// ([file-dialogs#name-box]).
///
/// [file-dialogs#name-box]: ../../../docs/spec/file-dialogs.toml
pub(crate) const ORIGINAL_LIT: Color = Color::srgb(0.2, 0.3, 0.75);

impl Plugin for FieldsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Focused>()
            .add_observer(focus)
            .add_systems(Update, (type_in, show).chain());
    }
}

/// A box to type in.
#[derive(Component, Debug, Clone, Default)]
pub struct Field {
    pub text: String,
    /// The most characters it takes.
    pub longest: usize,
    /// Whether it takes digits alone.
    pub digits: bool,
    /// Whether what's typed is hidden, as for a password.
    pub masked: bool,
    /// Whether all of its text is selected, so the first key typed
    /// replaces it. Pressing the field lets it go.
    pub selected: bool,
    /// Whether it's drawn as the original's boxes are: an upright caret,
    /// and its text lit blue while selected.
    pub original: bool,
}

/// The field that has the keyboard, if one has.
#[derive(Resource, Default)]
pub struct Focused(pub Option<Entity>);

/// Told of a field as Enter is pressed in it.
#[derive(EntityEvent)]
pub struct Entered {
    pub entity: Entity,
}

impl Field {
    /// A field holding `text`, taking up to `longest` characters.
    pub fn new(text: impl Into<String>, longest: usize) -> Self {
        Field {
            text: text.into(),
            longest,
            ..default()
        }
    }
}

/// `field` laid out `width` wide.
pub fn field(field: Field, width: Val) -> impl Bundle {
    (
        field,
        clickable(card(Node { width, ..padded() })),
        children![(text("", Font::Body), TextBackgroundColor(Color::NONE))],
    )
}

/// Gives the keyboard to the field pressed.
fn focus(pressed: On<Activate>, mut fields: Query<&mut Field>, mut focused: ResMut<Focused>) {
    if let Ok(mut field) = fields.get_mut(pressed.entity) {
        focused.0 = Some(pressed.entity);
        if field.selected {
            field.selected = false;
        }
    }
}

/// Types what's pressed into the field that has the keyboard.
fn type_in(
    mut commands: Commands,
    mut presses: MessageReader<KeyboardInput>,
    keys: Res<ButtonInput<KeyCode>>,
    mut focused: ResMut<Focused>,
    mut fields: Query<&mut Field>,
) {
    let field = focused.0;
    let Some(mut typed) = field.and_then(|f| fields.get_mut(f).ok()) else {
        // Gone with its screen.
        if focused.0.is_some_and(|f| !fields.contains(f)) {
            focused.0 = None;
        }
        presses.clear();
        return;
    };
    let entity = field.expect("a field has the keyboard");
    if keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter]) {
        presses.clear();
        commands.trigger(Entered { entity });
        return;
    }
    let mut now = match typed.selected {
        true => String::new(),
        false => typed.text.clone(),
    };
    let took = type_into(&mut now, typed.longest, &mut presses);
    if typed.selected && !took {
        return;
    }
    if typed.digits {
        now.retain(|c| c.is_ascii_digit());
    }
    if typed.selected {
        typed.selected = false;
    }
    if now != typed.text {
        typed.text = now;
    }
}

/// Shows what's in each field, with a caret in the one that has the
/// keyboard, or its text lit while selected.
fn show(
    focused: Res<Focused>,
    theme: Option<Res<Theme>>,
    fields: Query<(Entity, &Field, &Children, Ref<Field>)>,
    mut texts: Query<(&mut Text, &mut TextBackgroundColor)>,
) {
    for (entity, field, children, changed) in &fields {
        let restyled = theme.as_ref().is_some_and(|t| t.is_changed());
        if !changed.is_changed() && !focused.is_changed() && !restyled {
            continue;
        }
        let mut shown = match field.masked {
            true => "*".repeat(field.text.chars().count()),
            false => field.text.clone(),
        };
        if focused.0 == Some(entity) && !field.selected {
            shown.push(if field.original { '|' } else { '_' });
        }
        let lit = match (field.selected, &theme) {
            (true, _) if field.original => ORIGINAL_LIT,
            (true, Some(theme)) => theme.surface(Surface::Accent),
            _ => Color::NONE,
        };
        if let Some(Ok((mut text, mut back))) = texts.iter_many_mut(children).fetch_next() {
            text.0 = shown;
            back.0 = lit;
        }
    }
}

/// Types what's been pressed into `input`, as far as `longest`
/// characters; Backspace takes the last character back. Says whether any
/// key pressed was one it types or takes back with.
pub(crate) fn type_into(
    input: &mut String,
    longest: usize,
    presses: &mut MessageReader<KeyboardInput>,
) -> bool {
    let mut took = false;
    for press in presses.read() {
        if press.state != ButtonState::Pressed {
            continue;
        }
        if press.key_code == KeyCode::Backspace {
            took = true;
            input.pop();
            continue;
        }
        let typed = match &press.logical_key {
            Key::Character(c) => c.as_str(),
            Key::Space => " ",
            _ => continue,
        };
        took = true;
        let room = longest.saturating_sub(input.chars().count());
        let typed: String = typed
            .chars()
            .filter(|c| !c.is_control())
            .take(room)
            .collect();
        input.push_str(&typed);
    }
    took
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(field: Field, keys: &[(KeyCode, Key)]) -> Field {
        let mut app = App::new();
        app.add_message::<KeyboardInput>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, type_in);
        let entity = app.world_mut().spawn(field).id();
        app.insert_resource(Focused(Some(entity)));
        for (key_code, logical_key) in keys {
            app.world_mut().write_message(KeyboardInput {
                key_code: *key_code,
                logical_key: logical_key.clone(),
                state: ButtonState::Pressed,
                text: None,
                repeat: false,
                window: Entity::PLACEHOLDER,
            });
        }
        app.update();
        app.world().get::<Field>(entity).unwrap().clone()
    }

    #[test]
    fn typing_over_a_selected_name_replaces_it() {
        let selected = Field {
            selected: true,
            ..Field::new("Tutorial: Mission 2", 20)
        };
        let a = (KeyCode::KeyA, Key::Character("a".into()));
        let after = typed(selected.clone(), std::slice::from_ref(&a));
        assert_eq!((after.text.as_str(), after.selected), ("a", false));
        let backspace = (KeyCode::Backspace, Key::Backspace);
        let after = typed(selected.clone(), &[backspace]);
        assert_eq!((after.text.as_str(), after.selected), ("", false));
        // A key that types nothing leaves it selected.
        let after = typed(selected, &[(KeyCode::ShiftLeft, Key::Shift)]);
        assert_eq!(
            (after.text.as_str(), after.selected),
            ("Tutorial: Mission 2", true)
        );
        let after = typed(Field::new("ab", 20), &[a]);
        assert_eq!(after.text, "aba");
    }
}
