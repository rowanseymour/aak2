//! The box Give Resources and Request Resources ask their amount in
//! ([team-commands#resource-amount-dialog]): a number to type or step,
//! sent to the ally on Ok.
//!
//! [team-commands#resource-amount-dialog]: ../../../docs/spec/team-commands.toml

use bevy::prelude::*;
use bevy::ui_widgets::Activate;

use crate::actions::Page;
use crate::confirm;
use crate::fields::{Field, Focused, field};
use crate::ui::{self, Font};
use crate::{Orders, Screen, Sim};

/// The most characters the amount takes.
const LONGEST: usize = 10;

/// What the box says, and what its buttons step the amount by.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(test, derive(Default))]
pub(crate) struct Words {
    title: String,
    step: u32,
}

impl Words {
    pub(crate) fn of(game: &tgdata::GameData) -> Self {
        let strings = game.strings();
        Words {
            title: ui::said(&strings)("resource_transfer_dialog_name", "Resource Amount"),
            step: game.transfer_step(),
        }
    }
}

/// Whether the box gives the amount or asks for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    Give,
    Request,
}

/// The box's amount field, and whose stockpile caps its step up: for
/// Give the player's own, for Request the ally's.
#[derive(Component)]
struct Amount {
    capped_by: u32,
}

/// Puts the box up for `player` to give `ally` money or ask it for some.
pub(crate) fn open(
    commands: &mut Commands,
    words: &Words,
    confirm: &confirm::Words,
    (player, ally): (u32, u32),
    way: Way,
) {
    let asked = confirm::ask(commands, Screen::Match, words.title.clone());
    let capped_by = match way {
        Way::Give => player,
        Way::Request => ally,
    };
    let typing = Field {
        digits: true,
        ..Field::new("0", LONGEST)
    };
    let amount = commands
        .spawn((
            ChildOf(asked.dialog()),
            field(typing, percent(100)),
            Amount { capped_by },
            ui::called("transfer.amount"),
        ))
        .id();
    commands.insert_resource(Focused(Some(amount)));
    let row = commands
        .spawn((
            ChildOf(asked.dialog()),
            Node {
                width: percent(100),
                column_gap: px(16),
                ..default()
            },
        ))
        .id();
    let step = words.step as i64;
    for (by, id) in [(step, "transfer.more"), (-step, "transfer.less")] {
        let node = Node {
            flex_grow: 1.0,
            flex_basis: px(0),
            ..ui::padded()
        };
        let words = format!("{by:+}");
        commands
            .spawn((
                ChildOf(row),
                ui::shaped_button(words, Font::Large, node),
                ui::called(id),
            ))
            .observe(
                move |_: On<Activate>, mut fields: Query<(&mut Field, &Amount)>, sim: Res<Sim>| {
                    for (mut field, amount) in &mut fields {
                        let cap = sim.0.stockpile(amount.capped_by).floor() as i64;
                        field.text = stepped(&field.text, by, cap).to_string();
                        field.selected = false;
                    }
                },
            );
    }
    let ok = move |_: On<Activate>,
                   fields: Query<&Field, With<Amount>>,
                   mut orders: ResMut<Orders>,
                   sim: Res<Sim>,
                   mut page: ResMut<Page>| {
        let Some(amount) = fields.iter().next().map(|f| typed(&f.text)) else {
            return;
        };
        // team-commands#back-after-use: nothing above 0 leaves the menu up.
        if amount <= 0 {
            return;
        }
        let (to, amount) = (ally, amount as f32);
        let command = match way {
            Way::Give => tgsim::Command::GiveResources { to, amount },
            Way::Request => tgsim::Command::RequestResources { to, amount },
        };
        if let Err(e) = orders.give(&sim.0, player, command) {
            debug!("can't send {amount} to {to}: {e:?}");
        }
        *page = Page::Orders;
    };
    let ok = confirm::offer(commands, asked, confirm.ok.clone(), "transfer.ok", ok);
    confirm::accepts(commands, ok);
    let cancel = confirm::offer(
        commands,
        asked,
        confirm.cancel(),
        "transfer.cancel",
        confirm::nothing,
    );
    confirm::cancels(commands, cancel);
}

/// The amount typed: digits alone, too few to overflow.
fn typed(text: &str) -> i64 {
    text.parse().unwrap_or(0)
}

/// `text`'s amount stepped `by`, never below 0, nor up past `cap`.
fn stepped(text: &str, by: i64, cap: i64) -> i64 {
    let next = typed(text) + by;
    match by > 0 {
        true => next.min(cap),
        false => next.max(0),
    }
}

#[cfg(test)]
mod tests {
    use bevy::state::app::StatesPlugin;
    use tgsim::Action;

    use super::*;
    use crate::actions::Target;

    /// A match hosted here with the player, 1, allied to 2, holding 60
    /// money to the ally's 400, the team commands for 2 up and the box
    /// put up to `way`.
    fn app(way: Way) -> App {
        let mut world = crate::orders::testing::fresh();
        world.sides.players[0].relations = vec![tgmap::Relation::Ally; 2];
        world.set_stockpile(1, 60.5);
        world.set_stockpile(2, 400.0);
        let orders = Orders::hosting(Default::default(), world.clone(), Some(1), "Player");
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin, confirm::ConfirmPlugin))
            .insert_state(Screen::Match)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Focused>()
            .insert_resource(orders)
            .insert_resource(Sim(world))
            .insert_resource(Page::Team(Target::Side(2)));
        let words = Words {
            title: "Resource Amount".into(),
            step: 25,
        };
        let world = app.world_mut();
        let mut commands = world.commands();
        open(
            &mut commands,
            &words,
            &confirm::Words::default(),
            (1, 2),
            way,
        );
        world.flush();
        app.update();
        app
    }

    fn press(app: &mut App, id: &str) {
        let world = app.world_mut();
        let pressed = match id {
            "transfer.ok" | "transfer.cancel" => {
                let mut answers = world.query::<(Entity, &confirm::Answer)>();
                (answers.iter(world))
                    .find(|(_, a)| a.id == id)
                    .map(|(e, _)| e)
            }
            _ => {
                let mut buttons = world.query::<(Entity, &ui::ButtonId)>();
                (buttons.iter(world))
                    .find(|(_, b)| **b == ui::called(id))
                    .map(|(e, _)| e)
            }
        };
        world.trigger(Activate {
            entity: pressed.expect("no such button"),
        });
        app.update();
    }

    fn amount(app: &mut App) -> String {
        let world = app.world_mut();
        let mut fields = world.query_filtered::<&Field, With<Amount>>();
        fields.single(world).unwrap().text.clone()
    }

    fn asked(app: &mut App) -> Vec<Action> {
        let world = app.world_mut();
        let mut sim = world.remove_resource::<Sim>().unwrap();
        world.resource_mut::<Orders>().carry_out(&mut sim.0);
        world.insert_resource(sim);
        crate::orders::testing::asked(world.resource::<Orders>().record())
    }

    fn up(app: &mut App) -> bool {
        let world = app.world_mut();
        world.query::<&Amount>().iter(world).count() > 0
    }

    #[test]
    fn giving_steps_up_to_what_the_player_has_and_sends_it() {
        let mut app = app(Way::Give);
        assert_eq!(amount(&mut app), "0");
        press(&mut app, "transfer.more");
        press(&mut app, "transfer.more");
        press(&mut app, "transfer.more");
        assert_eq!(amount(&mut app), "60");
        press(&mut app, "transfer.less");
        assert_eq!(amount(&mut app), "35");
        press(&mut app, "transfer.ok");
        let command = tgsim::Command::GiveResources {
            to: 2,
            amount: 35.0,
        };
        assert_eq!(asked(&mut app), [Action::Order { player: 1, command }]);
        assert_eq!(*app.world().resource::<Page>(), Page::Orders);
        assert!(!up(&mut app));
    }

    #[test]
    fn requesting_steps_up_to_what_the_ally_has() {
        let mut app = app(Way::Request);
        for _ in 0..20 {
            press(&mut app, "transfer.more");
        }
        assert_eq!(amount(&mut app), "400");
        press(&mut app, "transfer.ok");
        let command = tgsim::Command::RequestResources {
            to: 2,
            amount: 400.0,
        };
        assert_eq!(asked(&mut app), [Action::Order { player: 1, command }]);
    }

    #[test]
    fn nothing_or_cancel_sends_nothing_and_leaves_the_menu_up() {
        for answer in ["transfer.ok", "transfer.cancel"] {
            let mut app = app(Way::Give);
            press(&mut app, "transfer.more");
            if answer == "transfer.ok" {
                press(&mut app, "transfer.less");
            }
            press(&mut app, answer);
            assert!(asked(&mut app).is_empty(), "{answer}");
            assert_eq!(*app.world().resource::<Page>(), Page::Team(Target::Side(2)));
            assert!(!up(&mut app));
        }
    }

    #[test]
    fn the_steps_stop_at_nothing_and_at_the_stockpile() {
        assert_eq!(stepped("0", 25, 300), 25);
        assert_eq!(stepped("290", 25, 300), 300);
        assert_eq!(stepped("10", -25, 300), 0);
        assert_eq!(stepped("", -25, 300), 0);
        assert_eq!(stepped("", 25, 10), 10);
    }

    #[test]
    fn a_step_up_brings_what_was_typed_past_the_stockpile_down_to_it() {
        assert_eq!(stepped("500", 25, 300), 300);
        assert_eq!(stepped("500", -25, 300), 475);
    }

    #[test]
    fn any_amount_typed_is_sent_as_it_is() {
        assert_eq!(typed(""), 0);
        assert_eq!(typed("0040"), 40);
        assert_eq!(typed("9999999999"), 9_999_999_999);
    }
}
