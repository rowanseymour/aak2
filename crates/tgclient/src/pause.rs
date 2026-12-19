//! The menu Escape opens over a match, which holds the match still while
//! it's up.

use bevy::ecs::observer::IntoEntityObserver;
use bevy::prelude::*;
use bevy::ui_widgets::Activate;

use crate::actions::Page;
use crate::drawn::{self, Drawn, Picture};
use crate::intent::Intent;
use crate::loading::LoadingScreen;
use crate::marks::SelectionBox;
use crate::options::Options;
use crate::ui::{self, Font};
use crate::{Focus, Local, Orders, Screen, Sim};
use crate::{confirm, menu};
use tgsim::Action;

/// Whether the menu is up, and whether the match was already paused
/// before it went up, as the driver can leave it.
#[derive(Resource, Default)]
pub struct PauseMenu {
    open: bool,
    was_paused: bool,
}

/// What the menu is put up on, which goes when it closes. Its
/// [`Entries`] are what it offers; either interface draws it
/// ([`drawn`](crate::drawn)).
#[derive(Component)]
pub(crate) struct Overlay;

/// What one of the menu's entries does, in the order the menu lists them.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Role {
    Options,
    Load,
    Save,
    Connection,
    /// Leaving the match, or resigning from it ([`Leave`]).
    Leave,
    Quit,
    Return,
}

impl Role {
    /// What the entry is [`called`](ui::called), to press it by.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Role::Options => "pause.options",
            Role::Load => "pause.load",
            Role::Save => "pause.save",
            Role::Connection => "pause.connection",
            Role::Leave => "pause.leave",
            Role::Quit => "pause.quit",
            Role::Return => "pause.return",
        }
    }
}

/// One of the menu's entries: what it does, its words, and whether it's
/// greyed, so does nothing. Pressing it is triggering [`Activate`] on it.
#[derive(Component, Clone, Debug)]
pub(crate) struct Entry {
    pub role: Role,
    pub words: String,
    pub greyed: bool,
}

/// The menu an [`Entry`] is in.
#[derive(Component)]
#[relationship(relationship_target = Entries)]
pub(crate) struct EntryOf(pub Entity);

/// The menu's entries.
#[derive(Component)]
#[relationship_target(relationship = EntryOf, linked_spawn)]
pub(crate) struct Entries(Vec<Entity>);

impl Entries {
    /// The entries, in the order the menu lists them.
    pub(crate) fn listed<'q>(&self, entries: &'q Query<&Entry>) -> Vec<(Entity, &'q Entry)> {
        let mut listed: Vec<_> = (self.0.iter())
            .filter_map(|&e| Some((e, entries.get(e).ok()?)))
            .collect();
        listed.sort_by_key(|(_, entry)| entry.role);
        listed
    }
}

/// Adds an entry to the menu on `overlay` that does `then` when pressed.
pub(crate) fn offer<M>(
    commands: &mut Commands,
    overlay: Entity,
    role: Role,
    words: impl Into<String>,
    then: impl IntoEntityObserver<M>,
) {
    let entry = Entry {
        role,
        words: words.into(),
        greyed: false,
    };
    commands.spawn((entry, EntryOf(overlay))).observe(then);
}

/// Adds a greyed entry to the menu on `overlay`.
pub(crate) fn grey(commands: &mut Commands, overlay: Entity, role: Role, words: impl Into<String>) {
    let entry = Entry {
        role,
        words: words.into(),
        greyed: true,
    };
    commands.spawn((entry, EntryOf(overlay)));
}

/// What the menu says that the game's data has words for.
#[derive(Resource)]
pub struct Words {
    options: String,
    connection: String,
    quit: String,
    back: String,
    /// The leave entry's words for each [`Leave`], the host's then
    /// another's.
    end: String,
    abort: String,
    host_leave: String,
    leave: String,
    host_resign: String,
    resign: String,
    /// What the leave entry asks first, in a campaign mission and
    /// otherwise.
    to_debriefing: String,
    to_score: String,
    /// The resign dialog's buttons.
    resign_button: String,
    vote_button: String,
    leave_button: String,
    cancel_button: String,
}

impl Words {
    pub fn of(strings: &tgdata::Strings) -> Self {
        let said = ui::said(strings);
        Words {
            options: said("game_menu_ButtonOptions_Client_View_text", "Options"),
            connection: crate::connection::Words::menu_entry(strings),
            quit: said("game_menu_ButtonQuit_Client_View_text", "Quit to Desktop"),
            back: said(
                "game_menu_ButtonReturnToGame_Client_View_text",
                "Return to Game",
            ),
            end: said("ui_game_menu_leave_game_host_game_over", "End Mission"),
            abort: said(
                "ui_game_menu_leave_game_host_game_not_over_only_ai_left",
                "Abort Mission",
            ),
            host_leave: said(
                "ui_game_menu_leave_game_host_game_not_over_observer",
                "Leave Game",
            ),
            leave: said("ui_game_menu_leave_game_non_host_observing", "Leave Game"),
            host_resign: said("ui_game_menu_leave_game_host_game_not_over", "Resign"),
            resign: said(
                "ui_game_menu_leave_game_non_host_non_film_not_over",
                "Resign",
            ),
            to_debriefing: said("campaign_end_confirm", "Exit to Debriefing?"),
            to_score: said("score_screen_confirm", "Exit to Score Screen?"),
            resign_button: said("ui_game_menu_resign_resign", "Resign"),
            vote_button: said("ui_game_menu_resign_vote_to_resign", "Vote To Resign"),
            leave_button: said("game_menu_ButtonLeaveGame_Client_View_text", "Leave Game"),
            cancel_button: said("game_menu_ButtonCancel_Client_View_text", "Cancel"),
        }
    }

    /// What the leave entry reads, doing `leave`, for the host or another
    /// ([game-menu#leave-words]).
    ///
    /// [game-menu#leave-words]: ../../../docs/spec/game-menu.toml
    fn leaving(&self, leave: Leave, host: bool) -> &str {
        match (leave, host) {
            (Leave::End, _) => &self.end,
            (Leave::Abort, _) => &self.abort,
            (Leave::Game, true) => &self.host_leave,
            (Leave::Game, false) => &self.leave,
            (Leave::Resign, true) => &self.host_resign,
            (Leave::Resign, false) => &self.resign,
        }
    }
}

/// What the menu's leave entry does ([game-menu#leave-does]).
///
/// [game-menu#leave-does]: ../../../docs/spec/game-menu.toml
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Leave {
    /// Ends the match, over, for everyone.
    End,
    /// Ends the match, not over, for everyone.
    Abort,
    /// Leaves the game to the rest, with no resigning.
    Game,
    /// Opens the resign dialog.
    Resign,
}

/// How the match stands for the player as the menu opens, which decides
/// its leave entry.
#[derive(Clone, Copy, Debug, Default)]
struct Standing {
    /// Whether the match is hosted here, alone or for others.
    host: bool,
    over: bool,
    /// Whether the player has a side still in it.
    side: bool,
    /// Whether leaving would end the match for everyone.
    aborts: bool,
    /// Whether another person with a side still in it is in the game.
    others: bool,
}

impl Standing {
    /// What the leave entry does ([game-menu#leave-words]).
    ///
    /// [game-menu#leave-words]: ../../../docs/spec/game-menu.toml
    fn leave(self) -> Leave {
        match self.host {
            true if self.over => Leave::End,
            true if self.aborts => Leave::Abort,
            true if !self.side => Leave::Game,
            true => Leave::Resign,
            false if !self.over && self.side => Leave::Resign,
            false => Leave::Game,
        }
    }

    /// Whether doing `leave` asks first ([game-menu#leave-asks]).
    ///
    /// [game-menu#leave-asks]: ../../../docs/spec/game-menu.toml
    fn asks(self, leave: Leave) -> bool {
        match leave {
            Leave::Resign => false,
            Leave::Game => self.host || self.over,
            Leave::Abort => !(self.side && self.others),
            Leave::End => true,
        }
    }
}

words_default!(Words);

/// The control panel's button that opens the menu, which the hotkey files
/// bind Escape to.
pub(crate) const MENU: &str = "ButtonMenu";

/// Opening and closing the menu on Escape, which what else Escape closes
/// goes after, so as not to have the same press open the menu.
#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub struct Toggle;

pub struct PausePlugin;

impl Plugin for PausePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PauseMenu>()
            .init_resource::<Pressed>()
            .init_resource::<Words>()
            .init_resource::<crate::connection::Dialog>()
            .add_systems(OnEnter(Screen::Match), reset)
            .add_systems(
                PostUpdate,
                draw.in_set(Draw).before(bevy::ui::UiSystems::Prepare),
            )
            .add_systems(
                Update,
                (
                    // Every frame, as what's asked while the menu can't
                    // open isn't for later; and after the keys, so that
                    // Escape's own asking comes with its press.
                    note_press.after(crate::keys::send),
                    toggle
                        .run_if(crate::keys_free)
                        .run_if(crate::displays::closed)
                        // It goes over the menu, which would open unseen.
                        .run_if(crate::connection::closed),
                )
                    .chain()
                    .in_set(Toggle)
                    .before(crate::actions::back_out)
                    .run_if(in_state(Screen::Match)),
            );
    }
}

/// Whether the menu's button was pressed this frame.
#[derive(Resource, Default)]
struct Pressed(bool);

/// Notes whether the menu's button was pressed, rather than Escape, which
/// the hotkey files bind to it but which backs out of what's up first.
fn note_press(
    keys: Res<ButtonInput<KeyCode>>,
    mut intents: MessageReader<Intent>,
    mut pressed: ResMut<Pressed>,
) {
    let asked = crate::intent::asked(&mut intents, MENU);
    pressed.0 = asked && !keys.just_pressed(KeyCode::Escape);
}

impl PauseMenu {
    pub fn is_open(&self) -> bool {
        self.open
    }
}

/// Whether the menu is down, so the match takes input.
pub fn closed(menu: Res<PauseMenu>) -> bool {
    !menu.open
}

fn reset(mut menu: ResMut<PauseMenu>) {
    *menu = PauseMenu::default();
}

/// Opens or closes the menu on Escape, unless Escape is backing out of an
/// action page or an armed special operation, or the loading screen is
/// still up, and opens it when its button is pressed.
#[allow(clippy::too_many_arguments)]
fn toggle(
    words: Res<Words>,
    keys: Res<ButtonInput<KeyCode>>,
    button: Res<Pressed>,
    page: Res<Page>,
    mut armed: ResMut<crate::special_ops::Armed>,
    loading: Query<(), With<LoadingScreen>>,
    mut commands: Commands,
    menu: ResMut<PauseMenu>,
    orders: ResMut<Orders>,
    overlays: Query<Entity, With<Overlay>>,
    mut focus: ResMut<Focus>,
    mut boxes: Query<&mut Visibility, With<SelectionBox>>,
    sim: Option<Res<Sim>>,
    local: Option<Res<Local>>,
    opposed: Option<Res<crate::leaving::PeopleOpposed>>,
) {
    let escape = keys.just_pressed(KeyCode::Escape);
    let button = button.0;
    if !(escape || button) || !loading.is_empty() {
        return;
    }
    // While a scripted scene plays, Escape hurries it on or stops
    // hurrying it, and the menu doesn't open.
    let film = sim.as_ref().is_some_and(|s| s.0.triggers.cutscene);
    if film && !menu.open {
        if escape {
            let skip = !orders.skipping();
            orders.into_inner().act(Action::Skip(skip));
        }
        return;
    }
    if menu.open {
        // The menu covers its button.
        if escape {
            close(&mut commands, menu, orders, &overlays);
        }
    } else if escape && armed.0.is_some() {
        armed.0 = None;
    } else if button || *page == Page::Orders {
        // What the map was showing of the cursor would otherwise stay up
        // under the menu, as nothing updates it while it's open.
        focus.set_if_neq(Focus::Nothing);
        boxes.iter_mut().for_each(|mut v| *v = Visibility::Hidden);
        let local = local.and_then(|l| l.0);
        let opposed = opposed.is_some_and(|o| o.0);
        let leaving = sim.map(|s| leaving(&s.0, local, &orders, opposed));
        open(&mut commands, &words, menu, orders, leaving);
    }
}

/// How the player leaves the match in `world`, played here as `local`:
/// how it stands, the side they'd resign, and whether resigning is a vote
/// as the resign dialog words it.
fn leaving(
    world: &tgsim::World,
    local: Option<u32>,
    orders: &Orders,
    opposed: bool,
) -> (Standing, Option<u32>, bool) {
    let people = crate::leaving::people(world);
    let side = local.filter(|s| people.contains(s) && orders.allowed(&Action::Resign(*s)));
    let others: Vec<u32> = people.into_iter().filter(|&p| Some(p) != side).collect();
    let standing = Standing {
        host: !orders.multiplayer() || orders.hosts() && !orders.backup(),
        over: world.over,
        side: side.is_some(),
        aborts: crate::leaving::aborts(world, local, orders, opposed),
        others: !others.is_empty(),
    };
    // Two people on no team count as team-mates here
    // ([game-menu#resign-dialog-buttons]).
    let team = |p: u32| world.sides.player(p).map(|p| p.team);
    let vote = side.is_some_and(|s| others.iter().any(|&o| team(o) == team(s)));
    (standing, side, vote)
}

/// Puts the menu up, its leave entry as `leaving` says, if there's a
/// match to leave.
fn open(
    commands: &mut Commands,
    words: &Words,
    mut menu: ResMut<PauseMenu>,
    mut orders: ResMut<Orders>,
    leaving: Option<(Standing, Option<u32>, bool)>,
) {
    menu.open = true;
    // A multiplayer match, even one hosted here, is other people's too,
    // and plays on.
    menu.was_paused = orders.pausing() || orders.multiplayer();
    if !orders.multiplayer() {
        orders.act(Action::Pause(true));
    }

    let overlay = commands
        .spawn((
            Overlay,
            DespawnOnExit(Screen::Match),
            ui::scrim(ui::layer::DIALOG),
        ))
        .id();
    offer(commands, overlay, Role::Options, &words.options, options);
    commands.queue(move |world: &mut World| crate::saves::game_menu::add_entries(world, overlay));
    let connection = &words.connection;
    // Greyed where there's nobody else to be connected to.
    match crate::connection::openable(&orders) {
        true => offer(
            commands,
            overlay,
            Role::Connection,
            connection,
            connection_status,
        ),
        false => grey(commands, overlay, Role::Connection, connection),
    }
    if let Some((standing, side, vote)) = leaving {
        let leave = standing.leave();
        let said = words.leaving(leave, standing.host);
        let asks = standing.asks(Leave::Game);
        match (leave, side) {
            (Leave::Resign, Some(side)) => {
                let then = offer_resign(side, vote, asks);
                offer(commands, overlay, Role::Leave, said, then);
            }
            _ => {
                let then = offer_leave(standing.asks(leave));
                offer(commands, overlay, Role::Leave, said, then);
            }
        }
    }
    offer(commands, overlay, Role::Quit, &words.quit, ask_quit);
    offer(commands, overlay, Role::Return, &words.back, resume);
}

/// A menu that's up and not drawn yet.
pub(crate) type Undrawn = (With<Overlay>, Without<Drawn>);

/// Draws in our look each menu that's up and not drawn yet: a column of
/// its entries.
fn draw(mut commands: Commands, menus: Query<(Entity, &Entries), Undrawn>, entries: Query<&Entry>) {
    for (overlay, offered) in &menus {
        let column = (commands.spawn((ChildOf(overlay), ui::dialog(), Picture))).id();
        for (pressed, entry) in offered.listed(&entries) {
            let words = entry.words.clone();
            if entry.greyed {
                commands.spawn((ui::disabled(words, Font::Large), ChildOf(column)));
            } else {
                let button = (ui::button(words, Font::Large), ui::called(entry.role.id()));
                (commands.spawn((button, ChildOf(column)))).observe(drawn::presses(pressed));
            }
        }
        commands.entity(overlay).insert((Drawn, ui::Surface::Scrim));
    }
}

/// Takes down how each menu that's up is drawn, for the interface up next
/// to draw it.
pub(crate) fn redraw(mut commands: Commands) {
    commands.run_system_cached(drawn::redraw::<Overlay>);
}

/// Where menus are drawn, after the original's interface has drawn those
/// it draws.
#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Draw;

/// Opens the connection dialog over the menu.
fn connection_status(_: On<Activate>, mut dialog: ResMut<crate::connection::Dialog>) {
    crate::connection::open(&mut dialog);
}

/// Whether a campaign mission is being played, which leaving goes to the
/// debriefing of.
type InCampaign<'w> = Option<Res<'w, crate::campaigns::Playing>>;

/// Leaves the match, asking first if it `asks` ([game-menu#leave-asks]).
///
/// [game-menu#leave-asks]: ../../../docs/spec/game-menu.toml
fn offer_leave(
    asks: bool,
) -> impl Fn(On<Activate>, Commands, Res<confirm::Words>, Res<Words>, InCampaign) {
    move |_, mut commands, confirm_words, words, campaign| {
        leave(
            &mut commands,
            asks,
            &confirm_words,
            &words,
            campaign.is_some(),
        );
    }
}

fn leave(
    commands: &mut Commands,
    asks: bool,
    confirm_words: &confirm::Words,
    words: &Words,
    campaign: bool,
) {
    if !asks {
        commands.run_system_cached(crate::leaving::leave_match);
        return;
    }
    let question = match campaign {
        true => words.to_debriefing.clone(),
        false => words.to_score.clone(),
    };
    let end = crate::leaving::end_mission;
    confirm::confirm(commands, confirm_words, Screen::Match, question, end);
}

/// The resign dialog, asked as a question is ([game-menu#the-resign-dialog]).
///
/// [game-menu#the-resign-dialog]: ../../../docs/spec/game-menu.toml
#[derive(Component)]
pub(crate) struct Resigning;

/// What each of the resign dialog's buttons is [`called`](ui::called), top
/// to bottom.
pub(crate) const RESIGN_BUTTONS: [&str; 3] = ["resign.resign", "resign.leave", "resign.cancel"];

/// Closes the menu and opens the resign dialog for `side`, its resign
/// button a `vote`, its Leave Game asking first if `asks`
/// ([game-menu#leave-does]).
///
/// [game-menu#leave-does]: ../../../docs/spec/game-menu.toml
fn offer_resign(side: u32, vote: bool, asks: bool) -> impl Fn(On<Activate>, Commands, Res<Words>) {
    move |_, mut commands, words| {
        commands.run_system_cached(close_menu);
        // A window over the match, not a message box.
        let asked = confirm::ask(&mut commands, Screen::Match, "").modal(&mut commands);
        commands.entity(asked.root()).insert(Resigning);
        let said = match vote {
            true => words.vote_button.clone(),
            false => words.resign_button.clone(),
        };
        let [resign, leaves, cancel] = RESIGN_BUTTONS;
        let resigns = move |_: On<Activate>, mut orders: ResMut<Orders>| {
            orders.act(Action::Resign(side));
        };
        confirm::offer(&mut commands, asked, said, resign, resigns);
        let leaving = move |_: On<Activate>,
                            mut commands: Commands,
                            confirm_words: Res<confirm::Words>,
                            words: Res<Words>,
                            campaign: InCampaign| {
            leave(
                &mut commands,
                asks,
                &confirm_words,
                &words,
                campaign.is_some(),
            );
        };
        let said = words.leave_button.clone();
        confirm::offer(&mut commands, asked, said, leaves, leaving);
        let said = words.cancel_button.clone();
        let cancel = confirm::offer(&mut commands, asked, said, cancel, confirm::nothing);
        confirm::cancels(&mut commands, cancel);
    }
}

/// Closes the menu, if it's up.
fn close_menu(
    mut commands: Commands,
    menu: ResMut<PauseMenu>,
    orders: ResMut<Orders>,
    overlays: Query<Entity, With<Overlay>>,
) {
    if menu.open {
        close(&mut commands, menu, orders, &overlays);
    }
}

/// Asks whether to exit the game, and does if so.
fn ask_quit(_: On<Activate>, mut commands: Commands, words: Res<confirm::Words>) {
    let question = words.sure.clone();
    confirm::confirm(&mut commands, &words, Screen::Match, question, menu::quit);
}

/// Shows the options over the menu, to go with it when it closes.
fn options(
    _: On<Activate>,
    mut commands: Commands,
    options: Res<Options>,
    overlay: Single<Entity, With<Overlay>>,
) {
    let page = crate::options::page(&mut commands, &options);
    commands.entity(page).insert(ChildOf(*overlay));
}

fn close(
    commands: &mut Commands,
    mut menu: ResMut<PauseMenu>,
    mut orders: ResMut<Orders>,
    overlays: &Query<Entity, With<Overlay>>,
) {
    menu.open = false;
    if !menu.was_paused {
        orders.act(Action::Pause(false));
    }
    overlays.iter().for_each(|e| commands.entity(e).despawn());
}

fn resume(
    _: On<Activate>,
    mut commands: Commands,
    menu: ResMut<PauseMenu>,
    orders: ResMut<Orders>,
    overlays: Query<Entity, With<Overlay>>,
) {
    close(&mut commands, menu, orders, &overlays);
}

#[cfg(test)]
mod tests {

    use bevy::state::app::StatesPlugin;

    use super::*;

    #[test]
    fn the_menu_keeps_the_scale_setting_over_the_original_interface() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .insert_state(Screen::Match)
            .insert_resource(crate::hud::Hud::Original)
            .insert_resource(crate::ui_scale::UiScaleSetting(1.0))
            .init_resource::<UiScale>()
            .init_resource::<PauseMenu>()
            .add_systems(Update, crate::ui_scale::fit_ui);
        crate::hud::add_states(&mut app);
        let scale = |app: &mut App, open| {
            app.world_mut().resource_mut::<PauseMenu>().open = open;
            app.update();
            app.world().resource::<UiScale>().0
        };
        let size = crate::shot::SIZE.as_vec2();
        let original = crate::hud::original::layout_scale(size);
        let setting = crate::ui_scale::fitted(1.0, size, None);
        assert_ne!(original, setting);
        assert_eq!(scale(&mut app, false), original);
        assert_eq!(scale(&mut app, true), setting);
        assert_eq!(scale(&mut app, false), original);
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            StatesPlugin,
            PausePlugin,
            crate::confirm::ConfirmPlugin,
        ))
        .insert_state(Screen::Match)
        .insert_resource(crate::confirm::Words::default())
        .add_message::<Intent>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<crate::drive::Driver>()
        .init_resource::<Page>()
        .init_resource::<crate::special_ops::Armed>()
        .init_resource::<Focus>()
        .init_resource::<Orders>()
        .insert_resource(Options::of(Vec::new(), None, &tgdata::Strings::default()));
        app.update();
        app
    }

    /// Presses the button that says `words`.
    fn press(app: &mut App, words: &str) {
        let world = app.world_mut();
        let mut labels = world.query::<(&Text, &ChildOf)>();
        let found = labels.iter(world).find(|(text, _)| text.0 == words);
        let entity = found.expect("no such button").1.parent();
        world.trigger(Activate { entity });
        app.update();
    }

    fn pages(app: &mut App) -> usize {
        let world = app.world_mut();
        let mut pages = world.query::<&crate::options::Page>();
        pages.iter(world).count()
    }

    fn escape(app: &mut App) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Escape);
        app.update();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(KeyCode::Escape);
        keys.clear();
    }

    fn open(app: &App) -> bool {
        app.world().resource::<PauseMenu>().open
    }

    fn paused(app: &App) -> bool {
        app.world().resource::<Orders>().pausing()
    }

    #[test]
    fn escape_opens_and_closes_it_pausing_the_match() {
        let mut app = app();
        escape(&mut app);
        assert!(open(&app) && paused(&app));
        escape(&mut app);
        assert!(!open(&app) && !paused(&app));
    }

    #[test]
    fn closing_it_leaves_a_match_paused_before_it_paused() {
        let mut app = app();
        (app.world_mut().resource_mut::<Orders>()).act(Action::Pause(true));
        escape(&mut app);
        escape(&mut app);
        assert!(!open(&app) && paused(&app));
    }

    #[test]
    fn escape_backs_out_of_an_action_page_first() {
        let mut app = app();
        app.insert_resource(Page::Rally);
        escape(&mut app);
        assert!(!open(&app));
    }

    #[test]
    fn its_button_opens_it_from_an_action_page_and_escape_alone_does_not_twice() {
        let mut app = app();
        app.insert_resource(Page::Rally);
        app.world_mut().write_message(Intent::from(MENU));
        app.update();
        assert!(open(&app) && paused(&app));
        // Escape asks for the button as it closes the menu.
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Escape);
        app.world_mut().write_message(Intent::from(MENU));
        app.update();
        assert!(!open(&app));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        app.update();
        assert!(!open(&app));
    }

    #[test]
    fn escape_disarms_a_special_operation_first() {
        let mut app = app();
        app.insert_resource(crate::special_ops::Armed(Some(1)));
        escape(&mut app);
        assert!(!open(&app));
        let armed = app.world().resource::<crate::special_ops::Armed>();
        assert_eq!(armed, &crate::special_ops::Armed(None));
    }

    #[test]
    fn the_options_go_over_the_menu_and_leave_it_up() {
        let mut app = app();
        escape(&mut app);
        press(&mut app, "Options");
        assert_eq!(pages(&mut app), 1);
        press(&mut app, "Ok");
        assert_eq!(pages(&mut app), 0);
        assert!(open(&app));
    }

    fn asking(app: &mut App) -> bool {
        let world = app.world_mut();
        let mut root = world.query::<&GlobalZIndex>();
        root.iter(world).any(|z| z.0 == ui::layer::QUESTION)
    }

    #[test]
    fn quitting_asks_first_and_escape_cancels_only_the_question() {
        let mut app = app();
        escape(&mut app);
        press(&mut app, "Quit to Desktop");
        assert!(asking(&mut app));
        let world = app.world_mut();
        let mut texts = world.query::<&Text>();
        assert!(texts.iter(world).any(|t| t.0 == "Are you sure?"));
        assert!(app.world_mut().resource::<Messages<AppExit>>().is_empty());
        escape(&mut app);
        assert!(!asking(&mut app));
        assert!(open(&app) && paused(&app));
    }

    #[test]
    fn escape_closes_the_options_with_the_menu() {
        let mut app = app();
        escape(&mut app);
        press(&mut app, "Options");
        escape(&mut app);
        assert_eq!(pages(&mut app), 0);
        assert!(!open(&app) && !paused(&app));
    }

    /// [`app`] with a match hosted here, played as side 1 if `local`
    /// says so, past its first step.
    fn playing(local: Option<u32>) -> App {
        let mut app = app();
        let mut world = crate::orders::testing::fresh();
        let mut orders = Orders::hosting(Default::default(), world.clone(), local, "Player");
        // Until its first step the side goes by nobody's name, and so
        // isn't one a person can resign.
        orders.carry_out(&mut world);
        app.insert_resource(orders)
            .insert_resource(Sim(world))
            .insert_resource(Local(local));
        app
    }

    /// [`app`] with a match hosted here for others, side 1 played here
    /// and side 2 by a person who joined, and that person's end of their
    /// link.
    fn hosting_for_others() -> (App, crate::orders::Line) {
        let mut app = app();
        let mut host = tghost::Host::new(Default::default(), crate::orders::testing::fresh());
        let mut join = |players: Vec<u32>, name: &str| {
            let (ours, mut theirs) = tghost::pair();
            tghost::join(&mut theirs, players, name.into(), Default::default()).unwrap();
            host.greet(Box::new(ours) as crate::orders::Line);
            assert!(matches!(host.seat()[..], [Ok(_)]));
            let welcome = tghost::welcome(&mut theirs).unwrap().unwrap();
            (Box::new(theirs) as crate::orders::Line, welcome)
        };
        let (own, welcome) = join(vec![1], "Hosty");
        let (theirs, _) = join(vec![2], "Ann");
        let orders = Orders::sharing(host, own, welcome);
        let mut world = crate::orders::testing::fresh();
        for (side, name) in [(1, "Hosty"), (2, "Ann")] {
            world.sides.names.insert(side, name.into());
        }
        app.insert_resource(orders)
            .insert_resource(Sim(world))
            .insert_resource(Local(Some(1)));
        (app, theirs)
    }

    #[test]
    fn a_host_aborts_a_shared_match_once_only_computer_players_are_against_it() {
        let (mut app, _theirs) = hosting_for_others();
        escape(&mut app);
        let texts = labels(&mut app);
        assert!(!texts.contains(&"Abort Mission".to_string()));
        assert!(!texts.contains(&"Leave Game".to_string()));
        escape(&mut app);
        // Ann leaves, and a computer player takes her side over.
        let mut sim = app.world_mut().resource_mut::<Sim>();
        sim.0.take_over(2, "Ann AI".into(), "Rommel AI".into());
        escape(&mut app);
        assert!(labels(&mut app).contains(&"Abort Mission".to_string()));
    }

    fn labels(app: &mut App) -> Vec<String> {
        let world = app.world_mut();
        let mut texts = world.query::<&Text>();
        texts.iter(world).map(|t| t.0.clone()).collect()
    }

    #[test]
    fn save_and_load_are_greyed_with_nowhere_to_keep_saves() {
        let mut app = playing(Some(1));
        escape(&mut app);
        let texts = labels(&mut app);
        assert!(texts.contains(&"Save".to_string()) && texts.contains(&"Load".to_string()));
        let world = app.world_mut();
        let mut ids = world.query::<&crate::ui::ButtonId>();
        let ids: Vec<_> = ids.iter(world).map(|id| id.0.clone()).collect();
        assert!(ids.contains(&"pause.options".to_string()));
        assert!(
            !ids.iter()
                .any(|id| id == "pause.save" || id == "pause.load")
        );
    }

    #[test]
    fn ours_lists_the_entries_in_the_menu_s_order_and_draws_it_afresh() {
        let mut app = playing(Some(1));
        escape(&mut app);
        let listed = |app: &mut App| {
            let world = app.world_mut();
            let mut columns = world.query_filtered::<&Children, With<Picture>>();
            let columns: Vec<Vec<Entity>> = columns.iter(world).map(|c| c.to_vec()).collect();
            let mut texts = world.query::<(&Text, &ChildOf)>();
            let texts: Vec<(String, Entity)> = (texts.iter(world))
                .map(|(t, of)| (t.0.clone(), of.parent()))
                .collect();
            let said = |entry: &Entity| {
                let text = texts.iter().find(|(_, of)| of == entry);
                text.map(|(t, _)| t.clone())
            };
            (columns.iter())
                .map(|c| c.iter().filter_map(said).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        };
        let menu = [
            "Options",
            "Load",
            "Save",
            "Connection Status",
            "Abort Mission",
            "Quit to Desktop",
            "Return to Game",
        ]
        .map(String::from);
        assert_eq!(listed(&mut app), vec![menu.clone()]);
        app.world_mut().run_system_cached(redraw).unwrap();
        app.update();
        assert_eq!(listed(&mut app), [menu], "drawn again, once");
    }

    #[test]
    fn the_leave_entry_suits_how_the_match_stands() {
        // `game-menu#leave-words`
        let host = Standing {
            host: true,
            side: true,
            ..Default::default()
        };
        let guest = Standing {
            host: false,
            ..host
        };
        let over = |s: Standing| Standing { over: true, ..s };
        let watching = |s: Standing| Standing { side: false, ..s };
        let aborts = Standing {
            aborts: true,
            ..host
        };
        assert_eq!(over(host).leave(), Leave::End);
        assert_eq!(aborts.leave(), Leave::Abort);
        assert_eq!(watching(host).leave(), Leave::Game);
        assert_eq!(host.leave(), Leave::Resign);
        assert_eq!(guest.leave(), Leave::Resign);
        assert_eq!(over(guest).leave(), Leave::Game);
        assert_eq!(watching(guest).leave(), Leave::Game);
        let words = Words::default();
        assert_eq!(words.leaving(Leave::End, true), "End Mission");
        assert_eq!(words.leaving(Leave::Abort, true), "Abort Mission");
    }

    #[test]
    fn some_ways_out_ask_first_and_some_dont() {
        // `game-menu#leave-asks`
        let host = Standing {
            host: true,
            side: true,
            ..Default::default()
        };
        let guest = Standing {
            host: false,
            ..host
        };
        assert!(!host.asks(Leave::Resign));
        assert!(!guest.asks(Leave::Game));
        assert!(
            Standing {
                over: true,
                ..guest
            }
            .asks(Leave::Game)
        );
        assert!(host.asks(Leave::Game));
        assert!(host.asks(Leave::End));
        // Aborting with another person still in, as team-mates, goes at once.
        assert!(
            !Standing {
                others: true,
                ..host
            }
            .asks(Leave::Abort)
        );
        assert!(host.asks(Leave::Abort));
        assert!(
            Standing {
                side: false,
                ..host
            }
            .asks(Leave::Abort)
        );
    }

    #[test]
    fn a_single_player_aborts_after_asking_where_they_ll_go() {
        let mut app = playing(Some(1));
        escape(&mut app);
        assert!(!labels(&mut app).contains(&"Resign".to_string()));
        press(&mut app, "Abort Mission");
        assert!(asking(&mut app) && open(&app));
        assert!(labels(&mut app).contains(&"Exit to Score Screen?".to_string()));
    }

    #[test]
    fn resigning_opens_the_resign_dialog_in_place_of_the_menu() {
        // `game-menu#resign-dialog-when`, `game-menu#resign-dialog-buttons`
        let (mut app, _theirs) = hosting_for_others();
        app.insert_resource(crate::leaving::PeopleOpposed(true));
        escape(&mut app);
        press(&mut app, "Resign");
        assert!(!open(&app) && asking(&mut app));
        let texts = labels(&mut app);
        // Two people on no team count as team-mates.
        for said in ["Vote To Resign", "Leave Game", "Cancel"] {
            assert!(texts.contains(&said.to_string()), "{texts:?}");
        }
        // Its match yet to begin, the host takes no resigning, but the
        // dialog closes all the same.
        press(&mut app, "Vote To Resign");
        assert!(!asking(&mut app) && !open(&app));
        // Cancel leaves neither it nor the menu up.
        escape(&mut app);
        press(&mut app, "Resign");
        press(&mut app, "Cancel");
        assert!(!asking(&mut app) && !open(&app));
    }
}
