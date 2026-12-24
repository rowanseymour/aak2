//! Giving an ally a building, clicked with Give Building armed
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
            // The ally has lost, or is one no longer.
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
}
