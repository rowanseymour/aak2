//! Leaving a match for its debriefing, and putting the match away behind
//! it so the menus, and another match, can follow. `docs/spec/outcome.toml` and
//! `docs/spec/objectives.toml` say what the debriefing shows.

use std::collections::HashSet;

use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use bevy::ui_widgets::Activate;
use tgsim::{Objective, Outcome, Standing};

use crate::campaigns::{Campaigns, Playing, Progress};
use crate::hud::original::laid;
use crate::lan::Staged;
use crate::orders::Orders;
use crate::ui::{Font, Ink, SpawnButton, Surface, label, panel};
use crate::{Loaded, Local, Screen, Sim, confirm};

mod original;

pub struct LeavingPlugin;

impl Plugin for LeavingPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(OnExit(Screen::Match), put_away)
            .add_systems(Update, note_people.run_if(resource_added::<Sim>))
            .add_systems(OnEnter(Screen::Debriefing), spawn)
            .add_systems(OnExit(Screen::Debriefing), original::leave)
            .add_systems(
                PostUpdate,
                (
                    original::fit,
                    (laid::lay, crate::hud::original::lettering::scale)
                        .run_if(resource_exists::<crate::hud::original::lettering::LayoutScale>),
                )
                    .chain()
                    .before(bevy::ui::UiSystems::Prepare)
                    .run_if(in_state(Screen::Debriefing))
                    .run_if(any_with_component::<laid::Stage>),
            )
            .add_systems(
                Update,
                (
                    laid::show_buttons,
                    (laid::whole_rows, laid::show_bars).chain(),
                    laid::let_go,
                )
                    .run_if(in_state(Screen::Debriefing))
                    .run_if(resource_exists::<crate::hud::original::lettering::LayoutScale>),
            );
        // A match can also be left, or fail to load, before it's begun.
        for entered in [
            Screen::MainMenu,
            Screen::Lobby,
            Screen::Lan,
            Screen::Campaign,
        ] {
            let left = OnTransition {
                exited: Screen::Loading,
                entered,
            };
            app.add_systems(left, put_away);
        }
    }
}

/// What's being played, as the menus launched it.
#[derive(Resource, Clone, Debug, Default)]
pub(crate) struct Mission {
    /// What the loading screen called it.
    pub(crate) title: String,
}

/// How the match came out for the player's side, as it stood when they
/// left, for the debriefing.
#[derive(Resource, Clone, Debug)]
pub(crate) struct Debrief {
    /// The match's own name, its mission's or else its map's.
    title: String,
    /// Lost, or still playing when left, is a defeat.
    pub(crate) won: bool,
    pub(crate) objectives: Vec<Objective>,
    /// The boxes a completed objective and any other are drawn behind.
    icons: [Option<String>; 2],
    /// The campaign mission it was, if one.
    campaign: Option<Debriefed>,
    /// Whether it was a match between machines, which goes back to the
    /// game's lobby, or else to the LAN screen for one no longer in it.
    multiplayer: bool,
}

impl Debrief {
    /// What it's headed with: a campaign mission's by its campaign's name
    /// (campaigns#debriefing-title), any other match by its own.
    fn heading(&self) -> &str {
        self.campaign.as_ref().map_or(&self.title, |c| &c.name)
    }
}

/// What the debriefing of a campaign mission adds.
#[derive(Clone, Debug)]
struct Debriefed {
    playing: Playing,
    /// The campaign's name.
    name: String,
    /// What the campaign says of it, won or not.
    said: String,
    /// Whether there's a mission after it to go on to: there is once it's
    /// complete, unless it's the campaign's last.
    next: bool,
}

/// The entities that were there before the match began loading, which
/// putting it away leaves.
#[derive(Resource)]
pub(crate) struct Kept(HashSet<Entity>);

/// What's drawn or laid out, the entities a match can leave behind. Not
/// the app's own, such as its observers and systems.
type Shown = Or<(With<Transform>, With<Node>)>;

/// Notes what's there as a match begins loading. Many of the things a
/// match spawns aren't tied to its screen, so this is how they're found
/// once it's left.
pub(crate) fn note_kept(world: &mut World) {
    let mut shown = world.query_filtered::<Entity, Shown>();
    let kept = shown.iter(world).collect();
    world.insert_resource(Kept(kept));
}

/// The campaign mission being played, if one, and the campaigns' state.
type InCampaign<'w> = (
    Option<Res<'w, Playing>>,
    Option<Res<'w, Campaigns>>,
    Option<ResMut<'w, Progress>>,
);

/// Leaves the match for its debriefing, or for the menus with none if
/// it hasn't begun.
pub(crate) fn end_mission(_: On<Activate>, mut commands: Commands) {
    commands.run_system_cached(leave_match);
}

/// Leaves the match for its debriefing, or for the menus with none if
/// it hasn't begun. A campaign mission won is complete from here, and
/// a match hosted here for others that's over ends for everyone.
#[allow(clippy::too_many_arguments)]
pub(crate) fn leave_match(
    mut commands: Commands,
    sim: Option<Res<Sim>>,
    local: Res<Local>,
    loaded: Option<Res<Loaded>>,
    mission: Option<Res<Mission>>,
    opposed: Option<Res<PeopleOpposed>>,
    campaign: InCampaign<'_>,
    mut orders: Option<ResMut<Orders>>,
    mut next: ResMut<NextState<Screen>>,
) {
    let (Some(sim), Some(loaded)) = (sim, loaded) else {
        next.set(Screen::MainMenu);
        return;
    };
    let multiplayer = orders.as_ref().is_some_and(|o| o.multiplayer());
    let side = local.0;
    let opposed = opposed.is_some_and(|o| o.0);
    // Leaving one that isn't over, as an observer or with people still
    // against it, leaves it to the rest.
    if let Some(orders) = orders.as_deref_mut()
        && (sim.0.over || aborts(&sim.0, side, orders, opposed))
    {
        crate::returning::close(&mut commands, orders, false);
    }
    let won = side.is_some_and(|s| sim.0.outcome(s) == Outcome::Won);
    let held = side.and_then(|s| sim.0.objectives.get(&s));
    let looks = loaded.game.objective_looks();
    let debriefed = match campaign {
        (Some(playing), Some(campaigns), Some(mut progress)) => {
            debrief(&playing, &campaigns, &mut progress, won)
        }
        _ => None,
    };
    commands.insert_resource(Debrief {
        title: mission.map_or_else(|| loaded.map.title.clone(), |m| m.title.clone()),
        won,
        objectives: held.map(|h| h.0.clone()).unwrap_or_default(),
        icons: [looks.completed.icon, looks.failed.icon],
        campaign: debriefed,
        multiplayer,
    });
    next.set(Screen::Debriefing);
}

/// Whether the people in the match started it on opposing sides, noted
/// as it begins ([game-menu#leave-words]).
///
/// [game-menu#leave-words]: ../../../docs/spec/game-menu.toml
#[derive(Resource, Clone, Copy, Default)]
pub(crate) struct PeopleOpposed(pub(crate) bool);

/// Notes whether the people in the match the game has just been given
/// start it opposed.
pub(crate) fn note_people(mut commands: Commands, sim: Res<Sim>) {
    let opposed = any_opposed(&sim.0, &people(&sim.0));
    commands.insert_resource(PeopleOpposed(opposed));
}

/// The sides people play that are still in the match: held, and neither
/// lost nor won.
pub(crate) fn people(world: &tgsim::World) -> Vec<u32> {
    let still = |&p: &u32| world.held(p) && world.outcome(p) == Outcome::Playing;
    world.sides.names.keys().copied().filter(still).collect()
}

/// Whether the people playing `a` and `b` oppose each other: they're on
/// different teams, or either is on none.
fn oppose(world: &tgsim::World, a: u32, b: u32) -> bool {
    let team = |p: u32| world.sides.player(p).and_then(|p| p.team);
    match (team(a), team(b)) {
        (Some(a), Some(b)) => a != b,
        _ => true,
    }
}

/// Whether any two of `sides` oppose each other.
fn any_opposed(world: &tgsim::World, sides: &[u32]) -> bool {
    let mut pairs =
        (sides.iter().enumerate()).flat_map(|(i, &a)| sides[i + 1..].iter().map(move |&b| (a, b)));
    pairs.any(|(a, b)| oppose(world, a, b))
}

/// Whether leaving the match, not yet over, aborts it for everyone
/// ([game-menu#leave-words]): it's hosted here, and either no other
/// person with a side still in it is in the game, or the people started
/// out `opposed` and those still in it no longer oppose each other.
/// `side` is the side played here, if any.
///
/// [game-menu#leave-words]: ../../../docs/spec/game-menu.toml
pub(crate) fn aborts(
    world: &tgsim::World,
    side: Option<u32>,
    orders: &Orders,
    opposed: bool,
) -> bool {
    let hosting = orders.hosts() && !orders.backup();
    if world.over || !hosting {
        return false;
    }
    let people = people(world);
    let others = people.iter().filter(|&&p| Some(p) != side).count();
    others == 0 || opposed && !any_opposed(world, &people)
}

/// What the debriefing of a campaign mission says, marking it complete
/// if it was `won`.
fn debrief(
    playing: &Playing,
    campaigns: &Campaigns,
    progress: &mut Progress,
    won: bool,
) -> Option<Debriefed> {
    let c = campaigns.list.get(playing.campaign)?;
    let m = c.missions.get(playing.mission)?;
    if won {
        progress.completed(&c.id, playing.mission);
    }
    let complete = progress.state(&c.id, playing.mission) == crate::campaigns::COMPLETE;
    Some(Debriefed {
        name: c.name.clone(),
        said: if won { &m.success } else { &m.failure }.clone(),
        next: complete && playing.mission + 1 < c.missions.len(),
        playing: playing.clone(),
    })
}

/// Asks whether to end the mission, and leaves for the debriefing if so.
pub(crate) fn ask_end(_: On<Activate>, mut commands: Commands, words: Res<confirm::Words>) {
    let question = words.sure.clone();
    confirm::confirm(&mut commands, &words, Screen::Match, question, end_mission);
}

/// Takes down everything the match spawned and the state it was played
/// from, leaving its host if there's one here, and lets the clock run
/// again for the menus.
fn put_away(world: &mut World) {
    let kept = world
        .remove_resource::<Kept>()
        .map(|k| k.0)
        .unwrap_or_default();
    let mut shown = world.query_filtered::<Entity, (Shown, Without<ChildOf>)>();
    let spawned: Vec<Entity> = shown.iter(world).filter(|e| !kept.contains(e)).collect();
    for entity in spawned {
        world.despawn(entity);
    }
    // Dropping the orders leaves the match.
    world.remove_resource::<crate::Orders>();
    world.remove_resource::<Sim>();
    world.remove_resource::<Loaded>();
    world.remove_resource::<crate::Drawn>();
    world.remove_resource::<crate::views::Viewed>();
    world.remove_resource::<crate::Leaders>();
    world.remove_resource::<crate::lobby::Lineup>();
    world.remove_resource::<crate::lobby::Computers>();
    world.remove_resource::<crate::Raising>();
    world.remove_resource::<crate::effects::Effects>();
    world.remove_resource::<crate::sunlight::Sunlight>();
    world.remove_resource::<crate::fog::Fog>();
    world.remove_resource::<Mission>();
    // Its thread is left to finish on its own.
    world.remove_resource::<crate::loading::Preparing>();
    world.insert_resource(Local(None));
    let mut time = world.resource_mut::<Time<Virtual>>();
    time.unpause();
    time.set_relative_speed(1.0);
}

/// The objectives the debriefing lists: not those taken away, which the
/// side no longer holds, nor the line a side with none is shown.
fn debriefed(objectives: &[Objective], primary: bool) -> impl Iterator<Item = &Objective> {
    objectives.iter().filter(move |o| o.primary == primary)
}

#[allow(clippy::too_many_arguments)]
fn spawn(
    mut commands: Commands,
    debrief: Res<Debrief>,
    data: Res<crate::Data>,
    outcome: Res<crate::outcome::Words>,
    hud: Res<crate::hud::Hud>,
    mut images: ResMut<Assets<Image>>,
    mut faces: ResMut<Assets<bevy::text::Font>>,
    formats: Res<CompressedImageFormatSupport>,
) {
    let game = &data.0;
    // The original's is drawn from its layout, which is only a campaign's.
    if *hud == crate::hud::Hud::Original
        && let Some(debriefed) = &debrief.campaign
    {
        let (images, faces) = (&mut *images, &mut *faces);
        original::spawn(
            &mut commands,
            &debrief,
            debriefed,
            game,
            images,
            faces,
            formats.0,
        );
        return;
    }
    let strings = game.strings();
    let said = crate::ui::said(&strings);
    let [completed, failed] = debrief.icons.clone().map(|path| {
        let image = path.and_then(|p| crate::ui::read_image(game, &p, formats.0));
        image.map(|i| images.add(i)).unwrap_or_default()
    });
    commands.spawn((Camera2d, DespawnOnExit(Screen::Debriefing)));
    let root = commands
        .spawn((
            DespawnOnExit(Screen::Debriefing),
            Node {
                width: percent(100),
                height: percent(100),
                padding: UiRect::all(px(16)),
                column_gap: px(16),
                ..default()
            },
        ))
        .id();
    let left = commands
        .spawn((
            ChildOf(root),
            Node {
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: px(12),
                ..default()
            },
        ))
        .id();
    let block = |commands: &mut Commands, heading: String| {
        commands.spawn((label(heading, Font::Heading, Ink::Body), ChildOf(left)));
        commands
            .spawn((
                ChildOf(left),
                panel(
                    Surface::Panel,
                    Node {
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::all(px(12)),
                        row_gap: px(4),
                        ..default()
                    },
                ),
            ))
            .id()
    };
    let name = block(&mut commands, said("debriefing_Label_text", "Mission Name"));
    commands.spawn((
        label(debrief.heading().to_owned(), Font::Body, Ink::Body),
        ChildOf(name),
    ));
    let status = block(
        &mut commands,
        said(
            "debriefing_MissionStatusViewport_ItemPanel_MissionStatusLabel_Label_text",
            "Mission Status",
        ),
    );
    let result = if debrief.won {
        &outcome.won
    } else {
        &outcome.lost
    };
    commands.spawn((
        label(result.clone(), Font::Body, Ink::Body),
        ChildOf(status),
    ));
    if let Some(debriefed) = &debrief.campaign
        && !debriefed.said.is_empty()
    {
        commands.spawn((
            label(debriefed.said.clone(), Font::Body, Ink::Body),
            ChildOf(status),
        ));
    }
    let headings = [
        (said("debriefing_Label_text_2", "Primary Objectives"), true),
        (
            said("debriefing_Label_text_3", "Secondary Objectives"),
            false,
        ),
    ];
    for (heading, primary) in headings {
        let list = block(&mut commands, heading);
        for objective in debriefed(&debrief.objectives, primary) {
            // One still active at the end counts as failed.
            let done = objective.standing == Standing::Completed;
            let icon = if done { &completed } else { &failed };
            commands.spawn((
                ChildOf(list),
                Node {
                    column_gap: px(4),
                    align_items: AlignItems::Center,
                    ..default()
                },
                children![
                    (
                        ImageNode::new(icon.clone()),
                        Node {
                            width: px(20),
                            height: px(20),
                            flex_shrink: 0.0,
                            ..default()
                        },
                    ),
                    label(objective.text.clone(), Font::Body, Ink::Body),
                ],
            ));
        }
    }
    let right = commands
        .spawn((
            ChildOf(root),
            Node {
                width: px(320),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::End,
                row_gap: px(12),
                ..default()
            },
        ))
        .id();
    let mut exit = Screen::MainMenu;
    if let Some(Debriefed { playing, next, .. }) = &debrief.campaign {
        exit = Screen::Campaign;
        let Playing { campaign, mission } = *playing;
        if *next {
            commands.spawn_button(
                right,
                said("debriefing_Client_View_text_4", "Next Mission"),
                Font::Large,
                "debriefing.next",
                move |_: On<Activate>, mut commands: Commands| {
                    commands.queue(move |world: &mut World| {
                        crate::campaigns::play(world, campaign, mission + 1, false)
                    });
                },
            );
        }
        commands.spawn_button(
            right,
            said("debriefing_Client_View_text_3", "Replay Mission"),
            Font::Large,
            "debriefing.replay",
            move |_: On<Activate>, mut commands: Commands| {
                commands.queue(move |world: &mut World| {
                    crate::campaigns::play(world, campaign, mission, true)
                });
            },
        );
    }
    if debrief.multiplayer {
        commands.spawn_button(
            right,
            said("debriefing_Client_View_text_5", "Exit"),
            Font::Large,
            "debriefing.exit",
            back_to_lobby,
        );
        return;
    }
    commands.spawn_button(
        right,
        said("debriefing_Client_View_text_5", "Exit"),
        Font::Large,
        "debriefing.exit",
        crate::menu::go(exit),
    );
}

/// Leaves a multiplayer match's debriefing for the game's lobby, if the
/// game is back in it, or else the LAN screen
/// ([multiplayer#left-before-end]).
///
/// [multiplayer#left-before-end]: ../../../docs/spec/multiplayer.toml
fn back_to_lobby(
    _: On<Activate>,
    staged: Option<Res<Staged>>,
    mut next: ResMut<NextState<Screen>>,
) {
    next.set(match staged {
        Some(_) => Screen::Lobby,
        None => Screen::Lan,
    });
}

#[cfg(test)]
mod tests {
    use bevy::state::app::StatesPlugin;

    use super::*;

    fn objective(text: &str, primary: bool, standing: Standing) -> Objective {
        Objective {
            name: text.into(),
            text: text.into(),
            primary,
            standing,
        }
    }

    #[test]
    fn the_debriefing_splits_objectives_into_primary_and_secondary() {
        let all = [
            objective("Take the bridge", true, Standing::Completed),
            objective("Save the tanks", false, Standing::Active),
            objective("Hold the town", true, Standing::Failed),
        ];
        let texts =
            |primary| -> Vec<_> { debriefed(&all, primary).map(|o| o.text.as_str()).collect() };
        assert_eq!(texts(true), ["Take the bridge", "Hold the town"]);
        assert_eq!(texts(false), ["Save the tanks"]);
    }

    #[test]
    fn the_debriefing_is_headed_with_the_campaign_s_name() {
        let mut debrief = Debrief {
            title: "Battle of Stalingrad".into(),
            won: true,
            objectives: Vec::new(),
            icons: [None, None],
            campaign: None,
            multiplayer: false,
        };
        assert_eq!(debrief.heading(), "Battle of Stalingrad");
        debrief.campaign = Some(Debriefed {
            playing: Playing {
                campaign: 0,
                mission: 2,
            },
            name: "Axis Campaign".into(),
            said: String::new(),
            next: false,
        });
        assert_eq!(debrief.heading(), "Axis Campaign");
    }

    #[derive(Component)]
    struct FromMatch;

    #[test]
    fn leaving_before_the_match_has_begun_goes_to_the_menus() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .insert_state(Screen::Loading)
            .insert_resource(Local(None))
            .add_plugins(LeavingPlugin);
        app.world_mut().run_system_cached(note_kept).unwrap();
        let world = app.world_mut();
        let screen = world.spawn(Node::default()).id();
        world.insert_resource(Mission::default());
        let entity = world.spawn_empty().observe(end_mission).id();
        world.trigger(Activate { entity });
        app.update();
        let world = app.world();
        assert_eq!(*world.resource::<State<Screen>>().get(), Screen::MainMenu);
        assert!(world.get_entity(screen).is_err());
        assert!(!world.contains_resource::<Mission>());
        assert!(!world.contains_resource::<Kept>());
    }

    #[test]
    fn putting_a_match_away_takes_what_it_spawned_and_leaves_the_rest() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .insert_state(Screen::Match)
            .add_systems(OnExit(Screen::Match), put_away);
        let before = app.world_mut().spawn(Transform::default()).id();
        app.world_mut().run_system_cached(note_kept).unwrap();
        let world = app.world_mut();
        let spawned = world.spawn((FromMatch, Transform::default())).id();
        let child = world.spawn((Node::default(), ChildOf(spawned))).id();
        world.insert_resource(Sim(crate::orders::testing::fresh()));
        world.insert_resource(Local(Some(1)));
        world.insert_resource(Mission::default());
        world.resource_mut::<Time<Virtual>>().pause();
        app.update();
        let world = app.world_mut();
        world
            .resource_mut::<NextState<Screen>>()
            .set(Screen::MainMenu);
        app.update();
        let world = app.world();
        assert!(world.get_entity(before).is_ok());
        assert!(world.get_entity(spawned).is_err());
        assert!(world.get_entity(child).is_err());
        assert!(!world.contains_resource::<Sim>());
        assert!(!world.contains_resource::<Mission>());
        assert_eq!(world.resource::<Local>().0, None);
        assert!(!world.resource::<Time<Virtual>>().is_paused());
    }
}
