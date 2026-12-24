//! Giving an ally a building, and asking one for theirs, clicked with Give
//! Building or Request Building armed
//! ([team-commands#giving-and-asking-for-buildings]).
//!
//! [team-commands#giving-and-asking-for-buildings]: ../../../../docs/spec/team-commands.toml

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui_widgets::Activate;

use super::tips::fill;
use crate::confirm;
use crate::messages::{About, By, Failed, MessageLog, Refused, not_given};
use crate::{Focus, Leaders, Orders, Screen, Sim};

/// What asking before giving a building takes.
#[derive(SystemParam)]
pub struct Tributes<'w, 's> {
    commands: Commands<'w, 's>,
    words: Res<'w, confirm::Words>,
    confirming: Res<'w, confirm::Confirming>,
    leaders: Res<'w, Leaders>,
}

impl Tributes<'_, '_> {
    /// Has `player` give the ally `to` the thing at `focus`, once they've
    /// said they're sure where Confirmation Dialogs has them asked; a
    /// thing that can't be given it refuses, telling them so.
    pub(super) fn give(
        &mut self,
        (sim, orders): (&tgsim::World, &mut Orders),
        (refused, failed): (&mut MessageWriter<Refused>, &mut MessageWriter<Failed>),
        log: Option<&MessageLog>,
        (player, to): (u32, u32),
        focus: Focus,
    ) {
        let building = match focus {
            Focus::Building(building) => building,
            // Only buildings are ever given.
            Focus::Organization(r) => {
                refused.write(Refused {
                    about: About::Organization(r),
                    by: Some(By::GiveBuilding(tgsim::Refused::NotTributable)),
                });
                return;
            }
            Focus::Flare(id) => {
                if let (Some(flare), Some(log)) = (sim.flare(id), log) {
                    let said = not_given(&log.look, tgsim::Refused::NotTributable);
                    let name = log.look.name(flare.template.as_str());
                    failed.write(Failed {
                        text: fill(&said, &[&name]),
                        about: None,
                        at: Some(sim.flare_position(flare)),
                    });
                }
                return;
            }
            Focus::Nothing => return,
        };
        let give = tgsim::Command::GiveBuilding { to, building };
        match sim.check(player, &give) {
            Ok(()) => {}
            // The ally is one no longer.
            Err(tgsim::Refused::InvalidTarget) => {
                debug!("{to} can't be given anything");
                return;
            }
            Err(why) => {
                refused.write(Refused {
                    about: About::Building(building),
                    by: Some(By::GiveBuilding(why)),
                });
                return;
            }
        }
        let (true, Some(log)) = (self.confirming.0, log) else {
            send(orders, sim, player, give);
            return;
        };
        let look = &log.look;
        let said = look.said("ui_message_tribute_actor_to_kingdom|ss", "Tribute %s to %s");
        let ally = (sim.sides.player(to))
            .map(|p| self.leaders.owner(p, &sim.sides, &look.map))
            .unwrap_or_default();
        let question = fill(&said, &[&look.building(sim, building), &ally]);
        let ok = move |_: On<Activate>, mut orders: ResMut<Orders>, sim: Res<Sim>| {
            send(&mut orders, &sim.0, player, give.clone());
        };
        confirm::confirm(&mut self.commands, &self.words, Screen::Match, question, ok);
    }
}

/// What a team command clicked on `focus` is about: what a selecting click
/// would pick, so the city one of its buildings is of, and nothing where
/// that can't be picked ([team-commands#thing-clicked]).
///
/// [team-commands#thing-clicked]: ../../../../docs/spec/team-commands.toml
pub(super) fn picked(sim: &tgsim::World, focus: Focus) -> Focus {
    match focus {
        Focus::Building(b) if !sim.buildings[b].fighter.targetable => Focus::Nothing,
        Focus::Building(b) => Focus::Building(sim.city_of(b).unwrap_or(b)),
        _ => focus,
    }
}

/// Has `player` ask the ally `to` for the thing at `focus`; one that isn't
/// that ally's it refuses, telling them so.
pub(super) fn request(
    (sim, orders): (&tgsim::World, &mut Orders),
    writers: (&mut MessageWriter<Refused>, &mut MessageWriter<Failed>),
    log: Option<&MessageLog>,
    (player, to): (u32, u32),
    focus: Focus,
) {
    let asked = match (focus, focus.piece()) {
        (_, Some(piece)) => tgsim::Asked::Thing(piece),
        (Focus::Flare(id), _) => tgsim::Asked::Flare(id),
        _ => return,
    };
    let request = tgsim::Command::RequestBuilding { to, asked };
    match orders.give(sim, player, request) {
        Ok(()) => {}
        Err(tgsim::Refused::InvalidTarget) => refuse_target(sim, writers, log, focus),
        Err(e) => debug!("can't ask {to} for {asked:?}: {e:?}"),
    }
}

/// Tells the player that the thing at `focus` isn't one the team command
/// it was clicked for takes.
pub(super) fn refuse_target(
    sim: &tgsim::World,
    (refused, failed): (&mut MessageWriter<Refused>, &mut MessageWriter<Failed>),
    log: Option<&MessageLog>,
    focus: Focus,
) {
    if let Some(piece) = focus.piece() {
        refused.write(Refused {
            about: About::from(piece),
            by: Some(By::Team),
        });
        return;
    }
    let Focus::Flare(id) = focus else { return };
    if let (Some(flare), Some(log)) = (sim.flare(id), log) {
        let said = log.look.said(
            "ui_error_team_command_target_invalid|s",
            "%s is not a valid target",
        );
        failed.write(Failed {
            text: fill(&said, &[&log.look.name(flare.template.as_str())]),
            about: None,
            at: Some(sim.flare_position(flare)),
        });
    }
}

fn send(orders: &mut Orders, sim: &tgsim::World, player: u32, give: tgsim::Command) {
    if let Err(e) = orders.give(sim, player, give.clone()) {
        debug!("can't {give:?}: {e:?}");
    }
}

#[cfg(test)]
mod tests {
    use bevy::state::app::StatesPlugin;
    use tgsim::Action;

    use super::*;
    use crate::orders::testing::{fresh_by, house};

    /// What Give Building refused, by why.
    #[derive(Resource, Default)]
    struct Told(Vec<By>);

    /// A match hosted here with the player, 1, allied to 2, holding the
    /// first two of three houses, asked first where `confirming`.
    fn app(confirming: bool) -> App {
        let mut rules = tgsim::Rules::default();
        rules.tributable.insert("house".into());
        let mut world = fresh_by(rules);
        world.sides.players[0].relations = vec![tgmap::Relation::Ally; 2];
        world.add_buildings(&[house(20, 1), house(21, 1), house(22, 3)]);
        for b in &mut world.buildings {
            b.fighter.targetable = true;
        }
        let orders = Orders::hosting(Default::default(), world.clone(), Some(1), "Player");
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin, confirm::ConfirmPlugin))
            .insert_state(Screen::Match)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Leaders>()
            .init_resource::<confirm::Words>()
            .init_resource::<Told>()
            .insert_resource(crate::messages::testing::log())
            .add_message::<Refused>()
            .add_message::<Failed>()
            .insert_resource(confirm::Confirming(confirming))
            .insert_resource(orders)
            .insert_resource(Sim(world))
            .add_systems(Update, hear);
        app.update();
        app
    }

    fn hear(mut refused: MessageReader<Refused>, mut told: ResMut<Told>) {
        told.0.extend(refused.read().filter_map(|r| r.by));
    }

    /// Clicks `focus` with Give Building armed for player 2.
    fn click(app: &mut App, focus: Focus) {
        let clicked = move |mut tributes: Tributes,
                            sim: Res<Sim>,
                            mut orders: ResMut<Orders>,
                            log: Res<MessageLog>,
                            (mut refused, mut failed): (
            MessageWriter<Refused>,
            MessageWriter<Failed>,
        )| {
            let writers = (&mut refused, &mut failed);
            tributes.give((&sim.0, &mut orders), writers, Some(&log), (1, 2), focus);
        };
        let clicked = app.world_mut().register_system(clicked);
        app.world_mut().run_system(clicked).unwrap();
        app.update();
    }

    fn asked(app: &mut App) -> Vec<Action> {
        let world = app.world_mut();
        let mut sim = world.remove_resource::<Sim>().unwrap();
        world.resource_mut::<Orders>().carry_out(&mut sim.0);
        world.insert_resource(sim);
        crate::orders::testing::asked(world.resource::<Orders>().record())
    }

    fn given(building: usize) -> Action {
        let command = tgsim::Command::GiveBuilding { to: 2, building };
        Action::Order { player: 1, command }
    }

    #[test]
    fn a_building_clicked_is_given_at_once_with_confirmations_off() {
        let mut app = app(false);
        click(&mut app, Focus::Building(0));
        assert_eq!(asked(&mut app), [given(0)]);
        assert_eq!(app.world().resource::<Sim>().0.buildings[0].owner, 2);
    }

    #[test]
    fn a_building_clicked_is_given_once_the_player_is_sure() {
        let mut app = app(true);
        click(&mut app, Focus::Building(0));
        assert!(asked(&mut app).is_empty());
        let world = app.world_mut();
        let mut answers = world.query::<(Entity, &confirm::Answer)>();
        let ok = (answers.iter(world)).find(|(_, a)| a.id == "confirm.ok");
        let entity = ok.expect("it asks").0;
        world.trigger(Activate { entity });
        app.update();
        assert_eq!(asked(&mut app), [given(0)]);
    }

    #[test]
    fn what_cant_be_given_is_refused_without_asking() {
        use tgsim::Refused::{NotTributable, Unable};
        let mut app = app(true);
        let mut sim = app.world_mut().resource_mut::<Sim>();
        sim.0.buildings[1].constructing = true;
        for focus in [
            Focus::Building(2),
            Focus::Building(1),
            Focus::Organization(0),
        ] {
            click(&mut app, focus);
        }
        let told = &app.world().resource::<Told>().0;
        assert_eq!(
            told[..],
            [NotTributable, Unable, NotTributable].map(By::GiveBuilding)
        );
        assert!(asked(&mut app).is_empty());
        let world = app.world_mut();
        assert_eq!(world.query::<&confirm::Answer>().iter(world).count(), 0);
    }

    #[test]
    fn a_click_on_a_citys_building_is_on_the_city() {
        let mut app = app(false);
        let sim = &mut app.world_mut().resource_mut::<Sim>().0;
        sim.buildings[0].zone = Some(20.0);
        sim.buildings[0].members = vec![sim.buildings[1].id];
        sim.buildings[2].fighter.targetable = false;
        let on = |b| picked(sim, Focus::Building(b));
        assert_eq!(on(0), Focus::Building(0));
        assert_eq!(on(1), Focus::Building(0));
        assert_eq!(on(2), Focus::Nothing);
    }

    /// Clicks `focus` with Request Building armed for player 2.
    fn click_to_ask(app: &mut App, focus: Focus) {
        let clicked = move |sim: Res<Sim>,
                            mut orders: ResMut<Orders>,
                            log: Res<MessageLog>,
                            (mut refused, mut failed): (
            MessageWriter<Refused>,
            MessageWriter<Failed>,
        )| {
            let writers = (&mut refused, &mut failed);
            request((&sim.0, &mut orders), writers, Some(&log), (1, 2), focus);
        };
        let clicked = app.world_mut().register_system(clicked);
        app.world_mut().run_system(clicked).unwrap();
        app.update();
    }

    #[test]
    fn an_allys_building_clicked_is_asked_for_without_confirming() {
        let mut app = app(true);
        app.world_mut().resource_mut::<Sim>().0.buildings[1].owner = 2;
        click_to_ask(&mut app, Focus::Building(1));
        let command = tgsim::Command::RequestBuilding {
            to: 2,
            asked: tgsim::Asked::Thing(tgsim::Piece::Building(1)),
        };
        assert_eq!(asked(&mut app), [Action::Order { player: 1, command }]);
        assert!(app.world().resource::<Told>().0.is_empty());
    }

    #[test]
    fn what_isnt_the_allys_cant_be_asked_for() {
        let mut app = app(false);
        // The player's own, and another side's.
        click_to_ask(&mut app, Focus::Building(0));
        click_to_ask(&mut app, Focus::Building(2));
        assert_eq!(app.world().resource::<Told>().0, [By::Team; 2]);
        assert!(asked(&mut app).is_empty());
    }
}
