//! A question asked over everything else and answered Ok or Cancel, as the
//! game asks before doing what can't be undone, such as quitting. Over the
//! match it's a [message box](../../../docs/spec/message-boxes.toml#not-modal),
//! which leaves the rest of the match playable while it's up.

use bevy::ecs::observer::IntoEntityObserver;
use bevy::input::InputSystems;
use bevy::prelude::*;
use bevy::ui_widgets::Activate;

use crate::Screen;
use crate::drawn::{self, Drawn, Picture};
use crate::keys::Chord;
use crate::ui::{self, Font, layer};

/// What the dialog's buttons say, and the game's question.
#[derive(Resource, Clone)]
pub struct Words {
    pub ok: String,
    cancel: String,
    /// The game's question before what can't be undone.
    pub sure: String,
}

impl Words {
    pub fn of(strings: &tgdata::Strings) -> Self {
        let said = crate::ui::said(strings);
        Words {
            ok: said("button_ok", "Ok"),
            cancel: said("button_cancel", "Cancel"),
            sure: said("important_command_confirm", "Are you sure?"),
        }
    }
}

impl Words {
    pub fn cancel(&self) -> String {
        self.cancel.clone()
    }
}

words_default!(Words);

/// The scrim a question, or a dialog asked like one, is up on, which
/// Escape takes down unless it has an answer of its own for Escape.
#[derive(Component)]
pub(crate) struct Question;

/// A [`Question`] asked over the match, which holds nothing to itself
/// and goes as soon as another is asked
/// ([message-boxes](../../../docs/spec/message-boxes.toml#one-at-a-time)).
#[derive(Component)]
pub(crate) struct MessageBox;

/// The keys that press a question's accept and cancel answers, as the
/// hotkey files bind them
/// ([message-boxes](../../../docs/spec/message-boxes.toml#keys)).
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct Keys {
    accept: Vec<Chord>,
    cancel: Vec<Chord>,
}

impl Keys {
    /// The keys `hotkeys` bind to the box's accept and cancel, Enter and
    /// Escape where they bind none.
    pub fn of(hotkeys: &[tgdata::Hotkey]) -> Self {
        let bound = |action: &str, or: KeyCode| {
            let chords: Vec<Chord> = (hotkeys.iter())
                .filter(|h| h.command.is_none() && h.target == action)
                .filter_map(|h| Chord::parse(&h.chord))
                .collect();
            match chords.is_empty() {
                true => vec![alone(or)],
                false => chords,
            }
        };
        Keys {
            accept: bound("MessageBoxAccept", KeyCode::Enter),
            cancel: bound("MessageBoxCancel", KeyCode::Escape),
        }
    }
}

impl Default for Keys {
    fn default() -> Self {
        Keys::of(&[])
    }
}

/// `key` pressed with nothing held.
fn alone(key: KeyCode) -> Chord {
    Chord {
        ctrl: false,
        alt: false,
        shift: false,
        key,
    }
}

/// What a [`Question`] asks, and what's put in its box with it, such as a
/// field to type in. Its [`Answers`] are what it can be answered with.
/// Either interface draws it ([`drawn`](crate::drawn)), and it goes when
/// answered.
#[derive(Component)]
pub(crate) struct Asking {
    pub words: String,
    pub body: Entity,
}

/// One of a [`Question`]'s answers: its words, what it's
/// [`called`](ui::called), and whether the accept or cancel key presses
/// it, the cancel one being marked as the default. Pressing it is
/// triggering [`Activate`] on it.
#[derive(Component)]
pub(crate) struct Answer {
    pub words: String,
    pub id: String,
    pub accepts: bool,
    pub cancels: bool,
}

/// The [`Question`] an [`Answer`] answers.
#[derive(Component)]
#[relationship(relationship_target = Answers)]
pub(crate) struct AnswerTo(pub Entity);

/// A [`Question`]'s answers, in the order they're offered.
#[derive(Component)]
#[relationship_target(relationship = AnswerTo, linked_spawn)]
pub(crate) struct Answers(Vec<Entity>);

impl Answers {
    pub(crate) fn iter(&self) -> impl Iterator<Item = Entity> + '_ {
        self.0.iter().copied()
    }
}

/// Where questions are drawn, after the original's interface has drawn
/// those it draws.
#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Draw;

pub struct ConfirmPlugin;

impl Plugin for ConfirmPlugin {
    fn build(&self, app: &mut App) {
        // Ahead of everything else that reads Escape, so the press that
        // cancels a question doesn't also close what it was asked over.
        app.init_resource::<Confirming>()
            .init_resource::<Keys>()
            .add_systems(PreUpdate, answer_keys.after(InputSystems))
            .add_systems(
                PostUpdate,
                draw.in_set(Draw).before(bevy::ui::UiSystems::Prepare),
            );
    }
}

/// Whether the commands that can't be undone ask first, as the options
/// have it.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct Confirming(pub bool);

impl Default for Confirming {
    fn default() -> Self {
        Confirming(true)
    }
}

/// Asks `question` on `screen`, running `ok` if it's answered Ok; either
/// answer, Escape, or leaving the screen takes the question down.
pub fn confirm<M>(
    commands: &mut Commands,
    words: &Words,
    screen: Screen,
    question: impl Into<String>,
    ok: impl IntoEntityObserver<M>,
) {
    let asked = ask(commands, screen, question);
    let ok = offer(commands, asked, words.ok.clone(), "confirm.ok", ok);
    accepts(commands, ok);
    let cancel = offer(
        commands,
        asked,
        words.cancel.clone(),
        "confirm.cancel",
        nothing,
    );
    cancels(commands, cancel);
}

/// Has the accept key press `answer`, as Enter presses a box's Ok.
pub fn accepts(commands: &mut Commands, answer: Entity) {
    (commands.entity(answer).entry::<Answer>()).and_modify(|mut a| a.accepts = true);
}

/// Has the cancel key press `answer`, as Escape presses a box's Cancel,
/// and marks it as the default.
pub fn cancels(commands: &mut Commands, answer: Entity) {
    (commands.entity(answer).entry::<Answer>()).and_modify(|mut a| a.cancels = true);
}

/// What an answer that only takes its question down does.
pub fn nothing(_: On<Activate>) {}

/// A question put up.
#[derive(Clone, Copy)]
pub struct Asked {
    root: Entity,
    body: Entity,
}

impl Asked {
    /// Where to put more in the question's box, under the question.
    pub fn dialog(&self) -> Entity {
        self.body
    }

    /// What takes the question down when despawned.
    pub fn root(&self) -> Entity {
        self.root
    }

    /// Has the question hold the screen to itself, though it's asked over
    /// the match, as a window asked like one does.
    pub fn modal(self, commands: &mut Commands) -> Self {
        commands
            .entity(self.root)
            .remove::<(MessageBox, Pickable)>()
            .insert((ui::Covers, ui::Surface::Scrim));
        self
    }
}

/// Puts `question` up on `screen` with no answers yet: [`offer`] adds
/// them. Escape or leaving the screen takes it down. Over the match it's
/// a [`MessageBox`], taking down any other there.
pub fn ask(commands: &mut Commands, screen: Screen, question: impl Into<String>) -> Asked {
    let root = commands
        .spawn((Question, DespawnOnExit(screen), ui::scrim(layer::QUESTION)))
        .id();
    if screen == Screen::Match {
        commands.entity(root).remove::<ui::Covers>().insert((
            MessageBox,
            Pickable::IGNORE,
            ui::Surface::Clear,
        ));
        commands.queue(move |world: &mut World| {
            let mut boxes = world.query_filtered::<Entity, With<MessageBox>>();
            let up: Vec<Entity> = boxes.iter(world).filter(|&b| b != root).collect();
            up.into_iter().for_each(|b| _ = world.try_despawn(b));
        });
    }
    // What's put in the box goes between the question and the answers.
    let body = commands
        .spawn((
            ChildOf(root),
            Node {
                width: percent(100),
                flex_direction: FlexDirection::Column,
                row_gap: px(8),
                ..default()
            },
        ))
        .id();
    commands.entity(root).insert(Asking {
        words: question.into(),
        body,
    });
    Asked { root, body }
}

/// Adds an answer saying `words` to a question, called `id` for the
/// driver: giving it runs `then`, and takes the question down.
pub fn offer<M>(
    commands: &mut Commands,
    asked: Asked,
    words: String,
    id: &str,
    then: impl IntoEntityObserver<M>,
) -> Entity {
    let root = asked.root;
    // Already gone if Escape or another answer took it down this frame.
    let dismiss = move |_: On<Activate>, mut commands: Commands| {
        commands.entity(root).try_despawn();
    };
    let answer = Answer {
        words,
        id: id.to_string(),
        accepts: false,
        cancels: false,
    };
    commands
        .spawn((answer, AnswerTo(root)))
        .observe(then)
        .observe(dismiss)
        .id()
}

/// A question not drawn yet: what it asks and is answered with, and
/// whether it's a [`MessageBox`].
type Undrawn = (
    Entity,
    &'static Asking,
    Option<&'static Answers>,
    Has<MessageBox>,
);

/// Draws in our look each question that's up and not drawn yet: a box
/// with the question, what's put in with it, and a row of its answers.
pub(crate) fn draw(
    mut commands: Commands,
    questions: Query<Undrawn, Without<Drawn>>,
    answers: Query<&Answer>,
) {
    for (root, question, offered, message_box) in &questions {
        let dialog = commands
            .spawn((
                ChildOf(root),
                Picture,
                ui::Blocks,
                ui::panel(
                    ui::Surface::Panel,
                    Node {
                        width: px(480),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        padding: UiRect::all(px(32)),
                        row_gap: px(32),
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                ),
                ui::Edge::Card,
            ))
            .id();
        let words = ui::text(question.words.clone(), Font::Question);
        commands.spawn((words, ChildOf(dialog)));
        commands.entity(dialog).add_child(question.body);
        let row = commands
            .spawn((
                ChildOf(dialog),
                Node {
                    width: percent(100),
                    column_gap: px(32),
                    ..default()
                },
            ))
            .id();
        for entity in offered.into_iter().flat_map(Answers::iter) {
            let Ok(said) = answers.get(entity) else {
                continue;
            };
            let button = (answer(said.words.clone()), ui::called(&said.id));
            let mut button = commands.spawn((button, ChildOf(row)));
            if said.cancels {
                button.insert(ui::Chosen(true));
            }
            button.observe(drawn::presses(entity));
        }
        // A message box leaves the match behind it undimmed, being
        // played.
        let behind = match message_box {
            true => ui::Surface::Clear,
            false => ui::Surface::Scrim,
        };
        commands.entity(root).insert((Drawn, behind));
    }
}

/// Takes down how each question that's up is drawn, for the interface up
/// next to draw it, keeping what was put in its box.
pub(crate) fn redraw(mut commands: Commands, questions: Query<(Entity, &Asking), With<Drawn>>) {
    for (root, question) in &questions {
        commands.entity(question.body).try_insert(ChildOf(root));
    }
    commands.run_system_cached(drawn::redraw::<Asking>);
}

/// A [`ui::button`] sharing its row equally with the other answers.
fn answer(words: String) -> impl Bundle {
    let node = Node {
        flex_grow: 1.0,
        flex_basis: px(0),
        ..ui::padded()
    };
    ui::shaped_button(words, Font::Large, node)
}

/// A question that's up, its answers, and whether it's a [`MessageBox`].
type Up = (Entity, Option<&'static Answers>, Has<MessageBox>);

/// Answers the questions that are up from the keys: the accept key
/// presses an answer that [`accepts`], and the cancel key one that
/// [`cancels`]. A message box takes both keys for itself, so neither also
/// opens the chat line or the game menu, and the cancel key does nothing
/// to a box that has no answer for it, such as a notice with only Ok
/// ([message-boxes](../../../docs/spec/message-boxes.toml#keys-go-to-the-box)).
/// Any other question the cancel key takes down.
fn answer_keys(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    chords: Res<Keys>,
    questions: Query<Up, With<Question>>,
    answers: Query<&Answer>,
    mut commands: Commands,
) {
    if questions.is_empty() {
        return;
    }
    let pressed = |chords: &[Chord], keys: &ButtonInput<KeyCode>| {
        chords.iter().find(|c| c.pressed(keys)).map(|c| c.key)
    };
    let accept = pressed(&chords.accept, &keys);
    let cancel = pressed(&chords.cancel, &keys);
    if accept.is_none() && cancel.is_none() {
        return;
    }
    let mut used = (false, false);
    for (question, offered, message_box) in &questions {
        let answer = |wanted: fn(&Answer) -> bool| {
            (offered.into_iter().flat_map(Answers::iter))
                .find(|&a| answers.get(a).is_ok_and(wanted))
        };
        if accept.is_some() {
            if let Some(entity) = answer(|a| a.accepts) {
                commands.trigger(Activate { entity });
                used.0 = true;
            }
            used.0 |= message_box;
        }
        if cancel.is_some() {
            match answer(|a| a.cancels) {
                Some(entity) => commands.trigger(Activate { entity }),
                None if message_box => {}
                None => {
                    commands.entity(question).try_despawn();
                }
            }
            used.1 = true;
        }
    }
    if let (Some(key), true) = (accept, used.0) {
        keys.clear_just_pressed(key);
    }
    if let (Some(key), true) = (cancel, used.1) {
        keys.clear_just_pressed(key);
    }
}

/// Takes down every question that's up.
pub fn take_down(commands: &mut Commands, questions: &Query<Entity, With<Question>>) {
    questions
        .iter()
        .for_each(|q| commands.entity(q).try_despawn());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Resource, Default)]
    struct Answered(bool);

    fn app() -> App {
        app_on(Screen::MainMenu)
    }

    fn bare() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, ConfirmPlugin))
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<crate::drive::Driver>()
            .init_resource::<Answered>();
        app.update();
        app
    }

    fn app_on(screen: Screen) -> App {
        let mut app = bare();
        put_up(&mut app, screen, |commands, asked| {
            let ok = |_: On<Activate>, mut a: ResMut<Answered>| a.0 = true;
            let words = Words::default();
            let ok = offer(commands, asked, words.ok.clone(), "confirm.ok", ok);
            accepts(commands, ok);
            let cancel = offer(commands, asked, words.cancel(), "confirm.cancel", nothing);
            cancels(commands, cancel);
        });
        app
    }

    /// Asks a question on `screen`, `answers` offering its answers.
    fn put_up(app: &mut App, screen: Screen, answers: impl FnOnce(&mut Commands, Asked)) {
        let world = app.world_mut();
        let mut commands = world.commands();
        let asked = ask(&mut commands, screen, "Sure?");
        answers(&mut commands, asked);
        world.flush();
        app.update();
    }

    /// Puts up a notice on `screen` whose only answer is Ok.
    fn notice(app: &mut App, screen: Screen) {
        put_up(app, screen, |commands, asked| {
            let ok = |_: On<Activate>, mut a: ResMut<Answered>| a.0 = true;
            let ok = offer(commands, asked, "Ok".into(), "notice.ok", ok);
            accepts(commands, ok);
        });
    }

    fn key(app: &mut App, key: KeyCode) -> bool {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release_all();
        keys.clear();
        keys.press(key);
        app.update();
        app.world()
            .resource::<ButtonInput<KeyCode>>()
            .just_pressed(key)
    }

    fn press(app: &mut App, words: &str) {
        let world = app.world_mut();
        let mut labels = world.query::<(&Text, &ChildOf)>();
        let found = labels.iter(world).find(|(text, _)| text.0 == words);
        let entity = found.expect("no such button").1.parent();
        world.trigger(Activate { entity });
        app.update();
    }

    fn asking(app: &mut App) -> bool {
        let world = app.world_mut();
        world.query::<&Question>().iter(world).count() > 0
    }

    fn answered(app: &App) -> bool {
        app.world().resource::<Answered>().0
    }

    #[test]
    fn ok_does_it_and_takes_the_question_down() {
        let mut app = app();
        assert!(asking(&mut app));
        press(&mut app, "Ok");
        assert!(answered(&app) && !asking(&mut app));
    }

    #[test]
    fn cancel_takes_the_question_down_without_doing_it() {
        let mut app = app();
        press(&mut app, "Cancel");
        assert!(!answered(&app) && !asking(&mut app));
    }

    #[test]
    fn escape_cancels_and_is_used_up() {
        let mut app = app();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Escape);
        app.update();
        assert!(!answered(&app) && !asking(&mut app));
        let keys = app.world().resource::<ButtonInput<KeyCode>>();
        assert!(!keys.just_pressed(KeyCode::Escape));
    }

    #[test]
    fn enter_accepts_and_is_used_up() {
        let mut app = app();
        let left = key(&mut app, KeyCode::Enter);
        assert!(answered(&app) && !asking(&mut app) && !left);
    }

    #[test]
    fn a_confirmation_in_the_match_answers_its_keys_too() {
        let mut app = app_on(Screen::Match);
        assert!(!key(&mut app, KeyCode::Escape));
        assert!(!answered(&app) && !asking(&mut app));
        let mut app = app_on(Screen::Match);
        assert!(!key(&mut app, KeyCode::Enter));
        assert!(answered(&app) && !asking(&mut app));
    }

    #[test]
    fn escape_leaves_a_notice_up_and_goes_nowhere_else() {
        let mut app = bare();
        notice(&mut app, Screen::Match);
        assert!(!key(&mut app, KeyCode::Escape), "used up");
        assert!(asking(&mut app) && !answered(&app));
        assert!(!key(&mut app, KeyCode::Enter));
        assert!(answered(&app) && !asking(&mut app));
    }

    #[test]
    fn a_box_over_the_match_holds_nothing_to_itself() {
        let mut app = app_on(Screen::Match);
        let world = app.world_mut();
        let mut boxes = world.query_filtered::<
            (Has<ui::Covers>, &Pickable, &ui::Surface),
            (With<MessageBox>, With<Drawn>),
        >();
        let (covers, pickable, surface) = boxes.single(world).unwrap();
        assert!(!covers && *pickable == Pickable::IGNORE && *surface == ui::Surface::Clear);
        // Its box keeps the clicks on it off the map.
        let mut blocking = world.query_filtered::<(), (With<Picture>, With<ui::Blocks>)>();
        assert_eq!(blocking.iter(world).count(), 1);
    }

    #[test]
    fn a_box_elsewhere_still_covers_the_screen() {
        let mut app = app();
        let world = app.world_mut();
        let mut covering = world.query_filtered::<(), (With<Question>, With<ui::Covers>)>();
        assert_eq!(covering.iter(world).count(), 1);
    }

    #[test]
    fn a_window_asked_over_the_match_can_still_hold_the_screen() {
        let mut app = bare();
        put_up(&mut app, Screen::Match, |commands, asked| {
            asked.modal(commands);
        });
        let world = app.world_mut();
        let mut held = world.query_filtered::<(), (With<ui::Covers>, Without<MessageBox>)>();
        assert_eq!(held.iter(world).count(), 1);
    }

    #[test]
    fn a_box_over_the_match_takes_down_the_one_already_up() {
        let mut app = app_on(Screen::Match);
        let world = app.world_mut();
        let first = world
            .query_filtered::<Entity, With<MessageBox>>()
            .single(world)
            .unwrap();
        notice(&mut app, Screen::Match);
        let world = app.world_mut();
        assert!(world.get_entity(first).is_err());
        assert_eq!(world.query::<&MessageBox>().iter(world).count(), 1);
    }

    #[test]
    fn escape_takes_down_a_dialog_with_no_answer_for_it() {
        let mut app = bare();
        put_up(&mut app, Screen::MainMenu, |commands, asked| {
            offer(commands, asked, "Join".into(), "join", nothing);
        });
        assert!(!key(&mut app, KeyCode::Escape));
        assert!(!asking(&mut app));
        // Nor does Enter answer it, for a field in it to have.
        put_up(&mut app, Screen::MainMenu, |commands, asked| {
            offer(commands, asked, "Join".into(), "join", nothing);
        });
        assert!(key(&mut app, KeyCode::Enter) && asking(&mut app));
    }

    #[test]
    fn the_keys_are_the_hotkey_files_own() {
        let bound = |chord: &str, target: &str| tgdata::Hotkey {
            chord: chord.into(),
            target: target.into(),
            command: None,
        };
        let keys = Keys::of(&[bound("space", "MessageBoxAccept")]);
        assert_eq!(keys.accept, [alone(KeyCode::Space)]);
        assert_eq!(
            keys.cancel,
            [alone(KeyCode::Escape)],
            "Escape where none is bound"
        );
    }

    #[test]
    fn drawing_it_afresh_keeps_what_was_put_in_its_box() {
        let mut app = app();
        let world = app.world_mut();
        let mut asked = world.query_filtered::<&Asking, With<Drawn>>();
        let body = asked.single(world).unwrap().body;
        let field = world.spawn(ChildOf(body)).id();
        world.run_system_cached(redraw).unwrap();
        app.update();
        let world = app.world_mut();
        assert!(world.get_entity(field).is_ok());
        let mut pictures = world.query_filtered::<&Children, With<Picture>>();
        let pictures: Vec<_> = pictures.iter(world).collect();
        assert_eq!(pictures.len(), 1, "drawn again, once");
        assert!(pictures[0].contains(&body));
        press(&mut app, "Ok");
        assert!(answered(&app) && !asking(&mut app));
    }
}
