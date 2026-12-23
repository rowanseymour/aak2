//! The chat bar: where the player types to everyone, to their allies or
//! to one other person, while the match goes on. It's hidden until opened.
//! What's said travels as an order, and the message log shows it.

use bevy::ecs::system::SystemParam;
use bevy::input::keyboard::KeyboardInput;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui_widgets::{Activate, Button};
use tgrender::camera::{self, RtsCamera};
use tgsim::{Action, Channel, Relation, World};

use crate::cheats::Sent;
use crate::fields::type_into;
use crate::keys::Bindings;
use crate::messages::MessageLog;
use crate::ui::{self, Font};
use crate::{Leaders, Local, Orders, Screen, Sim};

/// Where the bar is and how wide, as its layout places it on a screen
/// 1024 by 768.
const AT: Vec2 = Vec2::new(318.0, 496.0);
const WIDTH: f32 = 461.0;
/// What opens the bar, as the hotkey files name it.
pub(crate) const ACTIVATE: &str = "ChatActivate";
/// What the button that opens the bar is called, in either interface.
pub(crate) const BUTTON: &str = "control.chat";
/// What either interface's buttons that send what's typed, and open the
/// filter's list, are called.
pub(crate) const SEND: &str = "chat.send";
pub(crate) const FILTER: &str = "chat.filter";
/// What the box that's typed in is called.
pub(crate) const BOX: &str = "chat.box";

/// What the bar says.
#[derive(Resource, Clone)]
pub struct Words {
    all: String,
    allies: String,
    observers: String,
    send: String,
}

impl Words {
    pub fn of(strings: &tgdata::Strings) -> Self {
        let said = ui::said(strings);
        Words {
            all: said("ui_game_chat_filter_all", "All"),
            allies: said("ui_game_chat_filter_allies", "Allies"),
            observers: said("ui_game_chat_filter_observers", "Observers"),
            send: said("chat_panel_SendChatButton_Client_Label_text", "Send"),
        }
    }
}

words_default!(Words);

/// Who the bar sends to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    /// The player's allies.
    Allies,
    /// Those watching, for one who watches.
    Observers,
    /// The person playing this side.
    To(u32),
}

impl Filter {
    fn channel(self) -> Channel {
        match self {
            Filter::All => Channel::All,
            Filter::Allies | Filter::Observers => Channel::Team,
            Filter::To(side) => Channel::To(side),
        }
    }
}

/// Whether the bar is open, what's being typed in it and who it's for,
/// and what was sent before.
#[derive(Resource, Default)]
pub struct Chat {
    open: bool,
    input: String,
    filter: Option<Filter>,
    sent: Vec<String>,
    /// Which of those is being looked at again, if one is.
    recall: Option<usize>,
    /// Who it's to be opened to, as soon as it can take the keyboard.
    asked: Option<Filter>,
    /// Whether the filter's list of who it can be for is open.
    listing: bool,
    /// Whether the filter has taken the keyboard from the edit box, which
    /// outlasts its list: multiplayer#chat-filter-dropdown.
    away: bool,
    /// Whether all that's typed is highlighted, so the next key typed
    /// replaces it.
    selected: bool,
}

#[derive(Component)]
struct Bar;
/// The words in the edit box.
#[derive(Component)]
struct Typed;
#[derive(Component)]
struct Shown;
/// Where the bar's filter dropdown goes.
#[derive(Component)]
struct FilterHolder;

pub struct ChatPlugin;

impl Plugin for ChatPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Chat>()
            .add_systems(OnEnter(Screen::Match), |mut chat: ResMut<Chat>| {
                // What was sent before is kept, as in a console.
                chat.shut();
                chat.input.clear();
                chat.filter = None;
            })
            // Up already where it was open in the interface before.
            .add_systems(
                OnEnter(crate::hud::modern::DRAWN),
                (draw, fill_in).chain().run_if(resource_exists::<Orders>),
            )
            .add_systems(
                Update,
                (
                    (draw, fill_in)
                        .chain()
                        .run_if(resource_exists::<Orders>)
                        .run_if(resource_changed::<Chat>)
                        .run_if(in_state(crate::hud::modern::DRAWN)),
                    close_list,
                    draw_filter
                        .after(draw)
                        .after(close_list)
                        .run_if(resource_exists::<Orders>)
                        .run_if(in_state(crate::hud::modern::DRAWN)),
                    (give_way, hold_camera_keys)
                        .chain()
                        .before(camera::Controls),
                )
                    .run_if(in_state(Screen::Match)),
            );
    }
}

impl Chat {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the filter's list is open, over the bar.
    pub(crate) fn is_listing(&self) -> bool {
        self.open && self.listing
    }

    /// Whether Escape is the bar's to take, rather than the game menu's.
    pub(crate) fn holds_escape(&self) -> bool {
        self.open && (self.listing || !self.away)
    }

    /// Whether what's typed is drawn highlighted.
    pub(crate) fn is_lit(&self) -> bool {
        self.selected && !self.away
    }

    /// Closes the bar, and its list with it.
    fn shut(&mut self) {
        self.open = false;
        self.recall = None;
        self.listing = false;
    }

    /// Asks for the bar to open to `filter`, which it does once it takes
    /// the keyboard, so the key that asked isn't typed into it.
    pub(crate) fn ask(&mut self, filter: Filter) {
        self.asked = Some(filter);
    }

    /// What's typed, with the cursor after it while the box has the
    /// keyboard and nothing's highlighted.
    pub(crate) fn typed(&self) -> String {
        match self.away || self.selected {
            true => self.input.clone(),
            false => format!("{}_", self.input),
        }
    }

    /// Who the bar's for, as it names them.
    pub(crate) fn shown(
        &self,
        words: &Words,
        sim: &World,
        leaders: &Leaders,
        log: &MessageLog,
    ) -> String {
        name(self.filter.unwrap_or(Filter::All), words, sim, leaders, log)
    }

    /// The bar, opened with nothing typed.
    #[cfg(test)]
    pub(crate) fn opened() -> Chat {
        Chat {
            open: true,
            ..default()
        }
    }

    /// The bar, opened with its filter's list open, or not.
    #[cfg(test)]
    pub(crate) fn listing(listing: bool) -> Chat {
        Chat {
            listing,
            ..Chat::opened()
        }
    }
}

/// What the bar names `filter` as.
fn name(filter: Filter, words: &Words, sim: &World, leaders: &Leaders, log: &MessageLog) -> String {
    match filter {
        Filter::All => words.all.clone(),
        Filter::Allies => words.allies.clone(),
        Filter::Observers => words.observers.clone(),
        Filter::To(side) => match sim.sides.player(side) {
            Some(player) => leaders.owner(player, &sim.sides, &log.map_strings()),
            None => String::new(),
        },
    }
}

/// What the filter's list offers, each with its name and what it's
/// [`called`](ui::called) after the filter's own id.
pub(crate) type Listed = Vec<(Filter, String, String)>;

/// What [`Listed`] is read from.
#[derive(SystemParam)]
pub(crate) struct Choices<'w> {
    words: Res<'w, Words>,
    orders: Res<'w, Orders>,
    sim: Res<'w, Sim>,
    local: Res<'w, Local>,
    leaders: Res<'w, Leaders>,
    log: Res<'w, MessageLog>,
}

impl Choices<'_> {
    pub(crate) fn listed(&self) -> Listed {
        let local = speaker(&self.sim.0, &self.local);
        let named = |f| name(f, &self.words, &self.sim.0, &self.leaders, &self.log);
        (offered(&self.orders, local).into_iter())
            .map(|f| {
                let key = match f {
                    Filter::To(side) => format!("side{side}"),
                    _ => ui::slug(&named(f)),
                };
                (f, named(f), key)
            })
            .collect()
    }
}

/// Whether the bar is closed, so that the keyboard is the match's; it is
/// where there's none.
pub fn closed(chat: Option<Res<Chat>>) -> bool {
    chat.is_none_or(|c| !c.is_open())
}

/// The people other than the player here who play sides, by side: those
/// the bar can whisper to.
pub(crate) fn people(orders: &Orders, local: Option<u32>) -> Vec<u32> {
    let seats = orders.status().into_iter().flat_map(|s| &s.seats);
    let sides = seats.flat_map(|s| s.players.iter().copied());
    sides.filter(|&side| Some(side) != local).collect()
}

/// What the bar can send to, in the order it offers them.
fn offered(orders: &Orders, local: Option<u32>) -> Vec<Filter> {
    match local {
        Some(_) => {
            let whispers = people(orders, local).into_iter().map(Filter::To);
            [Filter::All, Filter::Allies]
                .into_iter()
                .chain(whispers)
                .collect()
        }
        None => vec![Filter::All, Filter::Observers],
    }
}

/// What the bar starts on: to allies where the player has any.
fn first(sim: &World, local: Option<u32>) -> Filter {
    let allied = |me: u32| {
        let others = sim.sides.players.iter().filter(|p| p.id != me);
        others
            .map(|p| sim.sides.relation(me, p.id))
            .any(|r| r == Relation::Ally)
    };
    match local {
        Some(me) if allied(me) => Filter::Allies,
        _ => Filter::All,
    }
}

/// Takes the keyboard while the bar is open: what's typed, sending, and
/// stepping through who it's for and what was sent before. Opens it when
/// asked, as its key does while the match has the keyboard.
#[allow(clippy::too_many_arguments)]
pub fn keys(
    mut presses: MessageReader<KeyboardInput>,
    mut intents: MessageReader<crate::intent::Intent>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    bindings: Res<Bindings>,
    mut chat: ResMut<Chat>,
    mut orders: ResMut<Orders>,
    sim: Res<Sim>,
    local: Res<Local>,
    leaders: Res<Leaders>,
    mut log: ResMut<MessageLog>,
    time: Res<Time>,
    mut sent: ResMut<Sent>,
) {
    let local = speaker(&sim.0, &local);
    let activate = crate::intent::asked(&mut intents, ACTIVATE);
    if !chat.open {
        presses.clear();
        if let Some(filter) = chat.asked.take() {
            chat.filter = Some(filter);
            open(&mut chat, &orders, &sim.0, local);
        } else if activate {
            open(&mut chat, &orders, &sim.0, local);
        }
        return;
    }
    // Only the chat button asks while the bar is open, as the bar holds
    // the keys, and it switches the bar off as it switched it on.
    if activate {
        presses.clear();
        chat.shut();
        return;
    }
    // Without the keyboard, what's typed goes nowhere, Enter closes the bar
    // as on the map and Escape the list: multiplayer#chat-filter-dropdown.
    if chat.away {
        presses.clear();
        if bindings.pressed(&keys, "ChatSend") {
            chat.shut();
        } else if chat.listing && keys.just_pressed(KeyCode::Escape) {
            chat.listing = false;
            // Used up, so the same press doesn't open the game menu.
            keys.clear_just_pressed(KeyCode::Escape);
        }
        return;
    }
    let step = |chat: &mut Chat, by: isize| {
        chat.filter = stepped(&offered(&orders, local), chat.filter, by);
    };
    if bindings.pressed(&keys, "ChatSend") {
        presses.clear();
        send(
            &mut chat,
            &mut orders,
            &sim.0,
            local,
            &leaders,
            &mut log,
            &time,
            &mut sent,
        );
        return;
    }
    if bindings.pressed(&keys, "GameChatPrevFilter") {
        step(&mut chat, -1);
    }
    if bindings.pressed(&keys, "GameChatNextFilter") {
        step(&mut chat, 1);
    }
    if bindings.pressed(&keys, "PreviousText") {
        let back = match chat.recall {
            Some(at) => Some(at.saturating_sub(1)),
            None => chat.sent.len().checked_sub(1),
        };
        if let Some(back) = back {
            chat.recall = Some(back);
            chat.input = chat.sent[back].clone();
            chat.selected = false;
        }
    }
    if bindings.pressed(&keys, "NextText")
        && let Some(at) = chat.recall
    {
        match chat.sent.get(at + 1).cloned() {
            Some(line) => {
                chat.input = line;
                chat.recall = Some(at + 1);
            }
            None => {
                chat.input.clear();
                chat.recall = None;
            }
        }
    }
    if chat.selected {
        let mut over = String::new();
        if type_into(&mut over, tgsim::CHAT_LONGEST, &mut presses) {
            chat.input = over;
            chat.selected = false;
        }
    } else {
        type_into(&mut chat.input, tgsim::CHAT_LONGEST, &mut presses);
    }
}

/// The choice `by` along from `from` in `offered`, wrapping round; the
/// first if `from` isn't among them.
fn stepped(offered: &[Filter], from: Option<Filter>, by: isize) -> Option<Filter> {
    let at = offered.iter().position(|&f| Some(f) == from);
    let n = offered.len() as isize;
    let next = at.map_or(0, |at| (at as isize + by).rem_euclid(n.max(1)));
    offered.get(next as usize).copied()
}

/// Opens the bar on what it last sent to while that's still on offer,
/// highlighting any line left in it.
fn open(chat: &mut Chat, orders: &Orders, sim: &World, local: Option<u32>) {
    chat.open = true;
    chat.recall = None;
    chat.listing = false;
    chat.away = false;
    chat.selected = !chat.input.is_empty();
    let offered = offered(orders, local);
    if chat.filter.is_none_or(|f| !offered.contains(&f)) {
        chat.filter = Some(first(sim, local));
    }
}

/// Sends what's typed, if anything, and closes the bar, first running the
/// cheat it gives, if it gives one; a line starting `/` isn't sent:
/// script-commands#chat-runs-cheats. A whisper to one no longer there to
/// hear it is warned of instead.
#[allow(clippy::too_many_arguments)]
fn send(
    chat: &mut Chat,
    orders: &mut Orders,
    sim: &World,
    local: Option<u32>,
    leaders: &Leaders,
    log: &mut MessageLog,
    time: &Time,
    sent: &mut Sent,
) {
    chat.shut();
    let words = std::mem::take(&mut chat.input);
    let Some(filter) = chat.filter.filter(|_| !words.trim().is_empty()) else {
        return;
    };
    if chat.sent.last() != Some(&words) {
        chat.sent.push(words.clone());
    }
    sent.line(&words);
    if words.starts_with('/') {
        return;
    }
    let now = time.elapsed_secs();
    if let Filter::To(side) = filter {
        let Some(player) = sim.sides.player(side) else {
            log.warn(
                "private_chat_warning_unrecognized_chat_target",
                "The person you were attempting to chat with was not found",
                &[],
                now,
            );
            return;
        };
        let name = leaders.owner(player, &sim.sides, &log.map_strings());
        if !people(orders, local).contains(&side) {
            log.warn(
                "private_chat_warning_bad_kingdom|s",
                "%s is not a valid chat target",
                &[name],
                now,
            );
            return;
        }
        log.whispering(name, words.clone(), now);
    }
    orders.act(Action::Chat {
        from: local,
        to: filter.channel(),
        words,
    });
}

/// Closes the bar, keeping what's typed, once the connection dialog
/// opens, whose own chat then has the keyboard.
fn give_way(mut chat: ResMut<Chat>, dialog: Option<Res<crate::connection::Dialog>>) {
    if chat.open && dialog.is_some_and(|d| !crate::connection::closed(d)) {
        chat.shut();
    }
}

/// Keeps the camera off the keyboard while the bar, the connection
/// dialog's chat or a field has it; the mouse still moves it.
fn hold_camera_keys(
    chat: Option<Res<Chat>>,
    dialog: Option<Res<crate::connection::Dialog>>,
    typing: crate::Typing,
    mut cameras: Query<&mut RtsCamera>,
) {
    let keys = crate::keys_free(chat, dialog, typing);
    for mut camera in &mut cameras {
        if camera.keys != keys {
            camera.keys = keys;
        }
    }
}

/// Puts the bar up as it opens and takes it down as it closes.
fn draw(
    mut commands: Commands,
    chat: Res<Chat>,
    words: Res<Words>,
    bars: Query<Entity, With<Bar>>,
) {
    if chat.open != bars.is_empty() {
        return;
    }
    bars.iter().for_each(|e| commands.entity(e).despawn());
    if !chat.open {
        return;
    }
    let bar = commands
        .spawn((
            Bar,
            DespawnOnExit(crate::hud::modern::DRAWN),
            ui::panel(
                ui::Surface::Panel,
                Node {
                    position_type: PositionType::Absolute,
                    left: px(AT.x),
                    top: px(AT.y),
                    width: px(WIDTH),
                    align_items: AlignItems::Center,
                    column_gap: px(6),
                    padding: UiRect::axes(px(6), px(3)),
                    ..default()
                },
            ),
            GlobalZIndex(ui::layer::CHAT),
        ))
        .id();
    commands.spawn((ChildOf(bar), Node::default(), FilterHolder));
    let edit = commands
        .spawn((
            ChildOf(bar),
            Button,
            Hovered::default(),
            ui::called(BOX),
            Node {
                flex_grow: 1.0,
                align_self: AlignSelf::Stretch,
                align_items: AlignItems::Center,
                overflow: Overflow::clip(),
                ..default()
            },
        ))
        .observe(take_keyboard)
        .id();
    commands.spawn((
        ChildOf(edit),
        ui::text("", Font::Body),
        TextBackgroundColor(Color::NONE),
        Typed,
    ));
    commands
        .spawn((
            ChildOf(bar),
            ui::button(words.send.clone(), Font::Body),
            ui::called(SEND),
        ))
        .observe(send_pressed);
}

/// Keeps what the bar shows as it stands: what's typed, and who it's for.
#[allow(clippy::too_many_arguments)]
fn fill_in(
    chat: Res<Chat>,
    words: Res<Words>,
    sim: Res<Sim>,
    leaders: Res<Leaders>,
    log: Res<MessageLog>,
    theme: Res<ui::Theme>,
    mut typed: Query<(&mut Text, &mut TextBackgroundColor), With<Typed>>,
    shown: Query<&Children, With<Shown>>,
    mut texts: Query<&mut Text, Without<Typed>>,
) {
    if !chat.open {
        return;
    }
    let input = chat.typed();
    let lit = match chat.is_lit() {
        true => theme.surface(ui::Surface::Accent),
        false => Color::NONE,
    };
    for (mut text, mut back) in &mut typed {
        if text.0 != input {
            text.0 = input.clone();
        }
        back.set_if_neq(TextBackgroundColor(lit));
    }
    let said = chat.shown(&words, &sim.0, &leaders, &log);
    for children in &shown {
        for &child in children {
            if let Ok(mut text) = texts.get_mut(child)
                && text.0 != said
            {
                text.0 = said.clone();
            }
        }
    }
}

/// What the filter dropdown was last drawn showing: whether its list was
/// open, who the bar was for and what the list offered.
type DrawnFilter = (bool, Option<Filter>, Listed);

/// Draws the bar's filter as a dropdown, its list open while it's
/// listing, afresh whenever what it shows changes.
fn draw_filter(
    mut commands: Commands,
    chat: Res<Chat>,
    choices: Choices,
    holders: Query<(Entity, Ref<FilterHolder>)>,
    mut drawn: bevy::ecs::system::Local<Option<DrawnFilter>>,
) {
    let Ok((holder, added)) = holders.single() else {
        return;
    };
    let now = (chat.is_listing(), chat.filter, choices.listed());
    if !added.is_added() && drawn.as_ref() == Some(&now) {
        return;
    }
    commands.entity(holder).despawn_children();
    let (listing, filter, listed) = now.clone();
    let shown = (listed.iter())
        .find(|(f, ..)| Some(*f) == filter)
        .map_or_else(String::new, |(_, name, _)| name.clone());
    let list = ui::Dropdown {
        id: FILTER.into(),
        row: holder,
        width: Val::Auto,
        label: shown.into(),
        open: listing,
    };
    let choices = (listed.into_iter()).map(|(f, name, key)| (key, (Pick(f), InList), name));
    list.spawn(&mut commands, (Shown, InList), toggle_list, choices, pick);
    *drawn = Some(now);
}

/// Opens the filter's list, or closes it if it's open, taking the keyboard
/// from the edit box either way:
/// [interface](../../../docs/spec/interface.toml#dropdown-one-control).
pub(crate) fn toggle_list(_: On<Activate>, mut chat: ResMut<Chat>) {
    chat.listing = !chat.listing;
    chat.away = true;
}

/// Gives the keyboard back to the edit box as it's clicked, letting go of
/// what's highlighted in it.
pub(crate) fn take_keyboard(_: On<Activate>, mut chat: ResMut<Chat>) {
    chat.listing = false;
    chat.away = false;
    chat.selected = false;
}

/// One of the filter list's choices.
#[derive(Component)]
pub(crate) struct Pick(pub Filter);

/// Sends the bar to the [`Pick`] chosen, closing the list and giving the
/// keyboard back to the edit box.
pub(crate) fn pick(activate: On<Activate>, picks: Query<&Pick>, mut chat: ResMut<Chat>) {
    if let Ok(Pick(filter)) = picks.get(activate.entity) {
        chat.filter = Some(*filter);
        chat.listing = false;
        chat.away = false;
    }
}

/// What the filter's list and what opens it are made of, so a press
/// anywhere else closes it.
#[derive(Component)]
pub(crate) struct InList;

/// Closes the filter's list, choosing nothing, on a press anywhere but on
/// it or what opens it, which still does what it would have:
/// [interface](../../../docs/spec/interface.toml#dropdown-choosing-closing).
pub(crate) fn close_list(
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    mut chat: ResMut<Chat>,
    list: Query<&Hovered, With<InList>>,
) {
    let pressed = mouse.is_some_and(|m| m.just_pressed(MouseButton::Left));
    if chat.listing && pressed && !list.iter().any(|h| h.get()) {
        chat.listing = false;
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn send_pressed(
    _: On<Activate>,
    mut chat: ResMut<Chat>,
    mut orders: ResMut<Orders>,
    sim: Res<Sim>,
    local: Res<Local>,
    leaders: Res<Leaders>,
    mut log: ResMut<MessageLog>,
    time: Res<Time>,
    mut sent: ResMut<Sent>,
) {
    send(
        &mut chat,
        &mut orders,
        &sim.0,
        speaker(&sim.0, &local),
        &leaders,
        &mut log,
        &time,
        &mut sent,
    );
}

/// The side the player here speaks for: theirs, until it's resigned,
/// which leaves them watching.
fn speaker(sim: &World, local: &Local) -> Option<u32> {
    local.0.filter(|&side| !sim.resigned(side))
}

#[cfg(test)]
mod tests {
    use bevy::input::InputPlugin;
    use bevy::state::app::StatesPlugin;

    use super::*;

    /// A match hosted here of sides 1 to 3, the player as 1, with the chat
    /// bar's keys bound as the game's files bind them.
    fn app() -> App {
        let world = crate::orders::testing::fresh();
        let orders = Orders::hosting(Default::default(), world.clone(), Some(1), "Player");
        let hotkeys = [
            ("vworld", "ChatActivate"),
            ("GameChatPanel|editbox", "ChatSend"),
        ]
        .map(|(target, command)| tgdata::Hotkey {
            chord: "enter".into(),
            target: target.into(),
            command: Some(command.into()),
        });
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin, InputPlugin, ChatPlugin))
            .insert_state(Screen::Match)
            .insert_resource(Words::default())
            .insert_resource(orders)
            .insert_resource(Sim(world))
            .insert_resource(Local(Some(1)))
            .insert_resource(Bindings::new(&hotkeys, &Default::default()))
            .insert_resource(crate::messages::testing::log())
            .init_resource::<Leaders>()
            .init_resource::<ui::Theme>()
            .init_resource::<crate::displays::Displays>()
            .init_resource::<Sent>()
            .add_message::<crate::intent::Intent>()
            .add_systems(
                Update,
                (crate::keys::send.run_if(crate::keys_free), keys).chain(),
            );
        app.update();
        app
    }

    /// Presses and lets go of `chord`, a frame each.
    fn press(app: &mut App, chord: &str) {
        let keys = crate::drive::press(app.world_mut(), chord).unwrap();
        app.update();
        crate::drive::release(app.world_mut(), &keys);
        app.update();
    }

    fn asked(app: &mut App) -> Vec<Action> {
        let world = app.world_mut();
        let mut sim = world.remove_resource::<Sim>().unwrap();
        world.resource_mut::<Orders>().carry_out(&mut sim.0);
        world.insert_resource(sim);
        crate::orders::testing::asked(world.resource::<Orders>().record())
    }

    #[test]
    fn the_chat_button_closes_the_bar_it_opened_sending_nothing() {
        let mut app = app();
        let ask = |app: &mut App| {
            let activate = crate::intent::Intent::from(ACTIVATE);
            app.world_mut().write_message(activate);
            app.update();
            app.world().resource::<Chat>().is_open()
        };
        assert!(ask(&mut app));
        press(&mut app, "h");
        assert!(!ask(&mut app));
        assert!(asked(&mut app).is_empty());
    }

    #[test]
    fn enter_opens_the_bar_and_sends_what_is_typed() {
        let mut app = app();
        press(&mut app, "enter");
        assert!(app.world().resource::<Chat>().is_open());
        for key in ["h", "i", "space", "x", "backspace"] {
            press(&mut app, key);
        }
        // The match keeps nothing from what's typed.
        assert_eq!(app.world().resource::<Chat>().input, "hi ");
        press(&mut app, "enter");
        assert!(!app.world().resource::<Chat>().is_open());
        // With no allies, to everyone.
        let sent = Action::Chat {
            from: Some(1),
            to: Channel::All,
            words: "hi ".into(),
        };
        assert_eq!(asked(&mut app), [sent]);
    }

    #[test]
    fn the_camera_leaves_the_keys_to_an_open_bar() {
        let mut app = app();
        let camera = app.world_mut().spawn(RtsCamera::new(Vec3::ZERO)).id();
        let keys = |app: &App| app.world().get::<RtsCamera>(camera).unwrap().keys;
        press(&mut app, "enter");
        assert!(!keys(&app));
        press(&mut app, "a");
        press(&mut app, "enter");
        assert!(keys(&app));
    }

    #[test]
    fn the_bar_gives_way_to_the_connection_dialog_keeping_what_is_typed() {
        let mut app = app();
        app.init_resource::<crate::connection::Dialog>();
        press(&mut app, "enter");
        press(&mut app, "a");
        crate::connection::open(&mut app.world_mut().resource_mut());
        app.update();
        let chat = app.world().resource::<Chat>();
        assert!(!chat.is_open());
        assert_eq!(chat.input, "a");
    }

    #[test]
    fn nothing_typed_sends_nothing() {
        let mut app = app();
        press(&mut app, "enter");
        press(&mut app, "enter");
        assert!(!app.world().resource::<Chat>().is_open());
        assert_eq!(asked(&mut app), []);
    }

    #[test]
    fn a_whisper_to_a_side_nobody_plays_is_warned_of() {
        let mut app = app();
        press(&mut app, "enter");
        app.world_mut().resource_mut::<Chat>().filter = Some(Filter::To(2));
        press(&mut app, "a");
        press(&mut app, "enter");
        assert_eq!(asked(&mut app), []);
        let log = app.world().resource::<MessageLog>();
        assert_eq!(
            crate::messages::testing::texts(log),
            ["kingdom_2 is not a valid chat target"]
        );
    }

    /// Presses what `on` observes, as either interface's bar would.
    fn activate<M>(app: &mut App, on: impl bevy::ecs::observer::IntoEntityObserver<M>) {
        let world = app.world_mut();
        let entity = world.spawn_empty().observe(on).id();
        world.trigger(Activate { entity });
    }

    #[test]
    fn the_filter_list_takes_the_keys_while_open() {
        let mut app = app();
        press(&mut app, "enter");
        press(&mut app, "a");
        activate(&mut app, toggle_list);
        // Typing and the filter keys go nowhere.
        press(&mut app, "b");
        assert_eq!(app.world().resource::<Chat>().input, "a");
        // Escape closes the list and leaves the bar open.
        press(&mut app, "esc");
        let chat = app.world().resource::<Chat>();
        assert!(chat.is_open() && !chat.is_listing());
        // Enter closes the bar, list and all, sending nothing.
        activate(&mut app, toggle_list);
        press(&mut app, "enter");
        let chat = app.world().resource::<Chat>();
        assert!(!chat.is_open() && !chat.is_listing());
        assert_eq!(chat.input, "a");
        assert!(asked(&mut app).is_empty());
    }

    #[test]
    fn escape_from_the_filter_list_leaves_the_box_without_the_keyboard() {
        let mut app = app();
        press(&mut app, "enter");
        press(&mut app, "a");
        assert!(app.world().resource::<Chat>().holds_escape());
        activate(&mut app, toggle_list);
        assert!(app.world().resource::<Chat>().holds_escape());
        // The press that closes the list is used up.
        let keys = crate::drive::press(app.world_mut(), "esc").unwrap();
        app.update();
        let input = app.world().resource::<ButtonInput<KeyCode>>();
        assert!(!input.just_pressed(KeyCode::Escape));
        crate::drive::release(app.world_mut(), &keys);
        app.update();
        // Typing goes nowhere, and the next Escape is the game menu's.
        press(&mut app, "b");
        let chat = app.world().resource::<Chat>();
        assert!(chat.is_open() && !chat.holds_escape());
        assert_eq!(chat.typed(), "a");
        // A click on the box gives it the keyboard again.
        activate(&mut app, take_keyboard);
        press(&mut app, "b");
        let chat = app.world().resource::<Chat>();
        assert!(chat.holds_escape());
        assert_eq!(chat.typed(), "ab_");
    }

    #[test]
    fn a_line_left_in_the_box_is_highlighted_as_the_bar_opens() {
        let mut app = app();
        let reopen = |app: &mut App| {
            activate(app, toggle_list);
            press(app, "enter");
            press(app, "enter");
        };
        press(&mut app, "enter");
        press(&mut app, "a");
        assert!(!app.world().resource::<Chat>().is_lit());
        reopen(&mut app);
        let chat = app.world().resource::<Chat>();
        assert!(chat.is_open() && chat.is_lit());
        assert_eq!(chat.typed(), "a");
        // Typing replaces it.
        press(&mut app, "b");
        let chat = app.world().resource::<Chat>();
        assert!(!chat.is_lit());
        assert_eq!(chat.typed(), "b_");
        // A click lets it go, keeping it.
        reopen(&mut app);
        activate(&mut app, take_keyboard);
        press(&mut app, "c");
        assert_eq!(app.world().resource::<Chat>().typed(), "bc_");
        // Enter sends it as it stands.
        reopen(&mut app);
        press(&mut app, "enter");
        let sent = Action::Chat {
            from: Some(1),
            to: Channel::All,
            words: "bc".into(),
        };
        assert_eq!(asked(&mut app), [sent]);
    }

    #[test]
    fn the_filter_list_opens_and_closes_on_its_dropdown_and_chooses_a_row() {
        let mut app = app();
        press(&mut app, "enter");
        let world = app.world_mut();
        let dropdown = world.spawn_empty().observe(toggle_list).id();
        let row = world.spawn(Pick(Filter::Allies)).observe(pick).id();
        world.trigger(Activate { entity: dropdown });
        assert!(world.resource::<Chat>().is_listing());
        world.trigger(Activate { entity: dropdown });
        assert!(!world.resource::<Chat>().is_listing());
        world.trigger(Activate { entity: dropdown });
        world.trigger(Activate { entity: row });
        let chat = world.resource::<Chat>();
        assert!(!chat.is_listing());
        assert_eq!(chat.filter, Some(Filter::Allies));
        // The box has the keyboard again at once.
        press(&mut app, "a");
        assert_eq!(app.world().resource::<Chat>().input, "a");
    }

    #[test]
    fn a_press_off_the_filter_list_closes_it() {
        let mut app = App::new();
        let mut chat = Chat::opened();
        chat.listing = true;
        app.insert_resource(chat)
            .init_resource::<ButtonInput<MouseButton>>()
            .add_systems(Update, close_list);
        let list = app.world_mut().spawn((InList, Hovered(true))).id();
        let press = |app: &mut App| {
            let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
            mouse.release(MouseButton::Left);
            mouse.clear();
            mouse.press(MouseButton::Left);
            app.update();
            app.world().resource::<Chat>().is_listing()
        };
        assert!(press(&mut app));
        app.world_mut().entity_mut(list).insert(Hovered(false));
        assert!(!press(&mut app));
    }

    #[test]
    fn the_filter_steps_round_what_is_on_offer() {
        let offered = [Filter::All, Filter::Allies, Filter::To(2)];
        assert_eq!(stepped(&offered, Some(Filter::To(2)), 1), Some(Filter::All));
        assert_eq!(
            stepped(&offered, Some(Filter::All), -1),
            Some(Filter::To(2))
        );
        assert_eq!(stepped(&offered, None, 1), Some(Filter::All));
    }
}
