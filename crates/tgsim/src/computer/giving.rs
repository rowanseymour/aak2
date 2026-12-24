//! The goals that give money to allies, whether they asked for it or not,
//! and the buildings they ask for
//! ([team-commands#computer-allies-giving]).
//!
//! [team-commands#computer-allies-giving]: ../../../../docs/spec/team-commands.toml

use std::collections::BTreeMap;

use tgmap::Relation;

use super::picture::Picture;
use super::planner::{Goal, Key, Member, Planner, Work};
use crate::economy::money;
use crate::{Command, Piece, World};

/// The requests for money a computer player has yet to weigh
/// ([team-commands#gift-requests]), and those for things it goes on
/// weighing ([team-commands#building-goal]).
///
/// [team-commands#building-goal]: ../../../../docs/spec/team-commands.toml
/// [team-commands#gift-requests]: ../../../../docs/spec/team-commands.toml
#[derive(Debug, Default)]
pub(super) struct Memory {
    /// The number of the last request it read, once it's first looked.
    read: Option<u64>,
    /// How much each side asked for.
    asked: BTreeMap<u32, f32>,
    /// What's become of each thing asked for, by the side asking and what
    /// it was when asked for.
    things: BTreeMap<(u32, Piece), Piece>,
}

impl World {
    /// How many buildings `player` counts as owning
    /// ([scoring#owned-counts]).
    ///
    /// [scoring#owned-counts]: ../../../../docs/spec/scoring.toml
    fn buildings_counted(&self, player: u32) -> usize {
        (self.buildings.iter())
            .filter(|b| b.owner == player && !b.gone() && !b.constructing)
            .filter(|b| self.rules.counted_buildings.contains(&b.template))
            .count()
    }
}

impl Memory {
    /// Notes what `player` has been asked for since it last looked, in
    /// place of what the same side asked before.
    pub fn watch(&mut self, world: &World, player: u32) {
        // What was asked before it began was asked of someone else.
        let last = world.last_request();
        let read = self.read.replace(last).unwrap_or(last);
        let new = (world.requests_of(player)).filter(|(_, r)| r.number > read);
        self.asked.extend(new.map(|(from, r)| (from, r.amount)));
        self.things.retain(|_, piece| {
            *piece = world.become_of(*piece);
            !world.left(*piece) && world.piece_owner(*piece) == player
        });
        for (from, asked, number) in world.things_asked_of(player) {
            let piece = world.become_of(asked);
            let known = (self.things.iter()).any(|(&(f, _), &p)| f == from && p == piece);
            let there = !world.left(piece) && world.piece_owner(piece) == player;
            if number > read && !known && there {
                self.things.insert((from, asked), piece);
            }
        }
    }

    /// Holds over to the next think the requests, by the side asking, that
    /// it had no money left for.
    pub fn hold(&mut self, requests: impl IntoIterator<Item = (u32, f32)>) {
        self.asked.extend(requests);
    }
}

pub(super) fn goals(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let give = planner.ego().goal_engine.give.clone();
    let (world, me) = (picture.world, picture.player);
    let mine = world.stockpile(me);
    let my_income = picture.money_rate();
    // Weighed this once, whatever comes of them.
    let asked = std::mem::take(&mut planner.giving.asked);
    let mut out = Vec::new();
    for side in &world.sides.players {
        let to = side.id;
        if to == me || side.independent {
            continue;
        }
        // team-commands#money-goal-priority: 0 unless that side counts this one an ally.
        // Give Resources also asks it to count them one, or it's refused.
        if world.sides.relation(to, me) != Relation::Ally || !world.is_ally(me, to) {
            continue;
        }
        let theirs = world.stockpile(to);
        let their_income = picture.balance_of(to).net.get(money(&world.rules.economy));
        let shared = mine * give.resource_without_request_my_stockpile_mult
            + theirs * give.resource_without_request_their_stockpile_mult
            + my_income * give.resource_without_request_my_income_mult
            + their_income * give.resource_without_request_their_income_mult;
        let least = give.resource_without_request_give_amount_base_mult;
        let fuzzy = give.resource_without_request_give_amount_fuzzy_factor;
        let requested = asked.get(&to).copied();
        let (base, amount) = match requested {
            // team-commands#requested-money-priority: the stockpiles are the
            // other way round from an unasked gift's.
            Some(amount) => {
                let term = (theirs - mine) * (least + fuzzy / 2.0) - amount;
                let base = give.resource_with_request_base_priority
                    + term * give.resource_with_request_amount_mult;
                (base, amount)
            }
            // team-commands#unasked-gift-amount
            None => {
                let share = least + planner.fuzz(fuzzy);
                let amount = ((mine - theirs) * share).ceil().max(0.0);
                (give.resource_without_request_base_priority, amount)
            }
        };
        out.push(Goal {
            key: Key::Give(to),
            priority: base + shared,
            cost: 0.0,
            work: Work::Gift {
                to,
                amount,
                requested: requested.is_some(),
            },
        });
    }
    out.extend(things(planner, picture));
    out
}

/// The goals to give allies what they asked for
/// ([team-commands#building-goal-priority]).
///
/// [team-commands#building-goal-priority]: ../../../../docs/spec/team-commands.toml
fn things<'a>(planner: &'a Planner, picture: &'a Picture) -> impl Iterator<Item = Goal> + 'a {
    let give = &planner.ego().goal_engine.give;
    let (world, me) = (picture.world, picture.player);
    let money = money(&world.rules.economy);
    let income = |side| picture.balance_of(side).net.get(money);
    (planner.giving.things.iter())
        .filter(move |((to, _), _)| world.sides.relation(*to, me) == Relation::Ally)
        .map(move |(&(to, asked), &piece)| {
            let priority = give.actor_base_priority
                + world.stockpile(me) * give.actor_my_stockpile_mult
                + world.stockpile(to) * give.actor_their_stockpile_mult
                + income(me) * give.actor_my_income_mult
                + income(to) * give.actor_their_income_mult
                + world.buildings_counted(me) as f32 * give.actor_my_building_count_mult
                + world.buildings_counted(to) as f32 * give.actor_their_building_count_mult;
            let member = match piece {
                Piece::Organization(r) => {
                    (picture.organizations.contains(&r)).then_some(Member::Organization(r))
                }
                Piece::Building(b) => {
                    (picture.buildings.contains(&b)).then_some(Member::Building(b))
                }
            };
            Goal {
                key: Key::GiveThing(to, asked),
                priority,
                cost: 0.0,
                work: Work::GiveThing { to, piece, member },
            }
        })
}

/// The gift a goal carried out gives, with `left` the money not paid
/// for the goals above it ([team-commands#gift-payment]): its amount
/// cut to that, or none when there's nothing left.
///
/// [team-commands#gift-payment]: ../../../../docs/spec/team-commands.toml
pub(super) fn gift(to: u32, amount: f32, left: f32) -> Option<Command> {
    let amount = amount.min(left.floor());
    (amount > 0.0).then_some(Command::GiveResources { to, amount })
}
