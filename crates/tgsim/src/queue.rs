//! Orders queued behind what a regiment is doing.

use tgdata::CommandId;

use crate::commands::steered;
use crate::morale::Mind;
use crate::{Command, Order, Piece, Refused, Shelled, World};

/// Where an order is aimed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Aimed {
    Place([f32; 2]),
    Thing(Piece),
}

/// An order as the map marks it: the command it is in the data, such as
/// `move` or `kill`, and where it's aimed.
#[derive(Debug, Clone, PartialEq)]
pub struct Marked {
    pub command: CommandId,
    pub at: Aimed,
}

/// How `command` is marked, for one aimed anywhere.
pub(crate) fn marked(command: &Command) -> Option<Marked> {
    let (command, at) = match *command {
        Command::Move { to, .. } => (CommandId::Move, Aimed::Place(to)),
        Command::Attack { to, .. } => (CommandId::Kill, Aimed::Place(to)),
        Command::Run { to, .. } => (CommandId::Retreat, Aimed::Place(to)),
        Command::Pursue { enemy, .. } => (CommandId::Kill, Aimed::Thing(enemy)),
        Command::Guard { to, .. } => (CommandId::Guard, Aimed::Place(to)),
        Command::GuardPiece { piece, .. } => (CommandId::Guard, Aimed::Thing(piece)),
        Command::MoveOnto { piece, .. } => (CommandId::Move, Aimed::Thing(piece)),
        Command::Bombard { target, .. } => (CommandId::Bombard, shelled(target)?),
        Command::Explore { to, .. } => (CommandId::Explore, Aimed::Place(to)),
        Command::Unpack { at, .. } => (CommandId::Unpack, Aimed::Place(at)),
        Command::Build { at, .. } => (CommandId::Construct, Aimed::Place(at)),
        Command::Repair { piece, .. } => (CommandId::Repair, Aimed::Thing(piece)),
        _ => return None,
    };
    Some(Marked { command, at })
}

fn shelled(target: Shelled) -> Option<Aimed> {
    match target {
        Shelled::Thing(piece) => Some(Aimed::Thing(piece)),
        Shelled::Place(at) => Some(Aimed::Place(at)),
        // No Bombard command is on one unit.
        Shelled::Unit(_) => None,
    }
}

/// The regiment `command` would go on the queue of: one with a target.
/// Stop and Disband have none, and nothing else is a regiment's.
fn queued_for(command: &Command) -> Option<usize> {
    match command {
        Command::Stop { .. } | Command::Disband { .. } => None,
        _ => steered(command),
    }
}

impl World {
    /// The orders the regiment at `r` has, as the map marks them: the one
    /// it's carrying out, if it's aimed anywhere, then those waiting in its
    /// queue, then, for its group's lead, those waiting in its group's.
    pub fn marked_orders(&self, r: usize) -> Vec<Marked> {
        let organization = &self.organizations[r];
        let mut out: Vec<Marked> = self.current_marked(r).into_iter().collect();
        out.extend(organization.queue.iter().filter_map(marked));
        let group = organization.group.and_then(|id| self.find_group(id));
        if let Some(g) = group.filter(|g| g.organizations.first() == Some(&r)) {
            for orders in &g.queue {
                let own = orders.iter().find(|o| steered(o) == Some(r));
                out.extend(own.or(orders.first()).and_then(marked));
            }
        }
        out
    }

    /// Where the regiment at `r` is headed under its current order, if
    /// it's aimed anywhere: for one in a group, the group's order as it
    /// was given, the same for all of the group.
    pub fn heading(&self, r: usize) -> Option<Aimed> {
        let current = self.current_marked(r)?;
        let group = self.organizations[r]
            .group
            .and_then(|id| self.find_group(id));
        let given = group
            .filter(|g| !g.orders.is_empty())
            .and_then(|g| g.given.as_ref());
        Some(given.and_then(marked).map_or(current.at, |m| m.at))
    }

    /// How the order the regiment at `r` is carrying out is marked, if
    /// it's aimed anywhere.
    fn current_marked(&self, r: usize) -> Option<Marked> {
        let organization = &self.organizations[r];
        let (command, at) = if let Some(piece) = organization.task.mending {
            (CommandId::Repair, Aimed::Thing(piece))
        } else if let Some(build) = &organization.task.build {
            (CommandId::Construct, Aimed::Place(build.at))
        } else if let Some((at, _)) = organization.task.unpack_at {
            (CommandId::Unpack, Aimed::Place(at))
        } else if let Some(b) = &organization.task.bombard {
            let at = match b.target {
                // A unit standing alone ordered after one unit shells that.
                Shelled::Unit(u) => Aimed::Thing(Piece::Organization(self.units[u].organization)),
                target => shelled(target)?,
            };
            (CommandId::Bombard, at)
        } else if let Some(e) = &organization.task.explore {
            (CommandId::Explore, Aimed::Place(e.point))
        } else if let Some(g) = &organization.task.guard {
            (
                CommandId::Guard,
                g.of.map_or(Aimed::Place(g.post), Aimed::Thing),
            )
        } else if let Some(piece) = organization.task.follow {
            (CommandId::Move, Aimed::Thing(piece))
        } else if let Order::Pursue(e) = organization.order {
            (CommandId::Kill, Aimed::Thing(e))
        } else if self.underway(r) {
            let command = match organization.order {
                Order::Run => CommandId::Retreat,
                Order::Attack => CommandId::Kill,
                _ => CommandId::Move,
            };
            (command, Aimed::Place(self.destination(r)))
        } else {
            return None;
        };
        Some(Marked { command, at })
    }

    /// Whether `player` may queue `command`, as [`Command::Queued`] has it.
    pub(crate) fn may_queue(&self, player: u32, command: &Command) -> Result<(), Refused> {
        match command {
            Command::Queued { .. } => Err(Refused::Unable),
            // A boat on its trip takes its orders at once, never queued.
            _ if command.organization().is_some_and(|r| self.ferrying(r)) => Err(Refused::Unable),
            _ => self.check(player, command),
        }
    }

    /// Carries out [`Command::Queued`] for `player`, once checked: what
    /// each regiment it's to may be given goes on its queue, or its
    /// group's.
    pub(crate) fn order_queued(&mut self, player: u32, command: Command) -> Result<(), Refused> {
        match command {
            Command::Queued { .. } => Err(Refused::Unable),
            Command::Group { orders, selection } => {
                match self.selections_group(player, selection) {
                    Some(id) => {
                        let orders = self.group_orders(id, &orders);
                        // None of the group taking it, it's refused.
                        if !self.given_to_group(player, &orders) {
                            return Err(Refused::Unable);
                        }
                        // One with no order takes it up at once.
                        let g = self.groups.iter().position(|g| g.id == id).expect("found");
                        let group = &self.groups[g];
                        match group.orders.is_empty()
                            && group.queue.is_empty()
                            && !self.group_locked(g)
                        {
                            true => self.take_up_queued(id, orders),
                            false => {
                                self.groups[g].queue.push(orders);
                                Ok(())
                            }
                        }
                    }
                    // With that group gone, two or more make a fresh one,
                    // ordered now; fewer each queue their own.
                    None if self.group_sized(player, &orders) => {
                        self.order_group(player, orders, selection)
                    }
                    None => {
                        let done: Vec<_> = (orders.into_iter())
                            .map(|o| {
                                self.give_order(
                                    player,
                                    Command::Queued { command: o.into() },
                                    false,
                                )
                            })
                            .collect();
                        match done.iter().any(Result::is_ok) {
                            true => Ok(()),
                            false => done.into_iter().next().unwrap_or(Err(Refused::Unable)),
                        }
                    }
                }
            }
            command => match queued_for(&command) {
                Some(r) if !self.takes_queued(r) || !self.organizations[r].queue.is_empty() => {
                    let organization = &mut self.organizations[r];
                    organization.queue.push(command);
                    organization.looks.bring_on();
                    Ok(())
                }
                _ => self.try_order(player, command, false),
            },
        }
    }

    /// Whether a group's regiments take any of `orders` from `player`,
    /// each as [`World::stand_in`] has it.
    fn given_to_group(&self, player: u32, orders: &[Command]) -> bool {
        (orders.iter()).any(|o| self.stand_in(player, o.clone()).is_some())
    }

    /// Whether the regiment at `r` has run out of orders and would take
    /// the next on its queue: still there to order, steady and doing
    /// nothing, not exploring, and not locked by a trigger.
    fn takes_queued(&self, r: usize) -> bool {
        let organization = &self.organizations[r];
        // A unit standing alone fights with no order, so its fight, like
        // a regiment's engagement, holds the queue till it's over.
        let fighting = self.lone(r) && self.units[organization.units[0]].target.is_some();
        // What's queued for one no player commands came from a trigger.
        self.orderable(r)
            && organization.mind == Mind::Steady
            && organization.task.explore.is_none()
            && !self.locked(organization.id)
            && !fighting
            && self.doing_nothing(r)
    }

    /// Has each regiment that's run out of orders take those it has
    /// queued, in the order given, carrying out the first it can and
    /// dropping any before it that it can't. Each is only tried: whether
    /// it could be given now isn't asked.
    pub(crate) fn take_queued(&mut self) {
        self.take_group_queued();
        for r in 0..self.organizations.len() {
            if self.organizations[r].queue.is_empty() || !self.takes_queued(r) {
                continue;
            }
            let mut queue = std::mem::take(&mut self.organizations[r].queue);
            let owner = self.organizations[r].owner;
            while !queue.is_empty() {
                let next = queue.remove(0);
                if self.try_order(owner, next, false).is_ok() {
                    break;
                }
            }
            self.organizations[r].queue = queue;
        }
    }

    /// Has each group done with its order take up the next it has queued
    /// at its next look, carried out together and timed as one; what's
    /// left queued stays the group's.
    fn take_group_queued(&mut self) {
        for g in 0..self.groups.len() {
            let group = &self.groups[g];
            let look = self.on_beat(group.id as usize);
            if group.queue.is_empty() || !group.orders.is_empty() || !look || self.group_locked(g) {
                continue;
            }
            let (id, members) = (group.id, group.organizations.clone());
            // Tried from the group's own queue, so one none can take
            // doesn't send them to their places while more wait.
            while let Some(g) = self.groups.iter().position(|g| g.id == id)
                && !self.groups[g].queue.is_empty()
            {
                let orders: Vec<Command> = (self.groups[g].queue.remove(0).into_iter())
                    .filter(|o| queued_for(o).is_some_and(|r| members.contains(&r)))
                    .collect();
                if self.take_up_queued(id, orders).is_ok() {
                    break;
                }
            }
        }
    }

    /// Whether a trigger has locked any of the group at `g`'s regiments,
    /// which holds what it has queued.
    fn group_locked(&self, g: usize) -> bool {
        (self.groups[g].organizations.iter()).any(|&r| self.locked(self.organizations[r].id))
    }
}

/// Only ever holds orders as given, whose debug form is exact, floats
/// included.
impl crate::hash::Digest for Command {
    fn digest(&self, h: &mut crate::hash::Hasher) {
        format!("{self:?}").digest(h);
    }
}

#[cfg(test)]
mod tests {
    use tgmap::{Domain, Pathing};

    use crate::testing::*;
    use crate::{Command, Piece, World, distance};

    fn to(at: [f32; 2]) -> Command {
        Command::Move {
            organization: 0,
            to: at,
            facing: None,
        }
    }

    fn queued(command: Command) -> Command {
        Command::Queued {
            command: Box::new(command),
        }
    }

    fn reaches(w: &mut World, at: [f32; 2]) -> bool {
        (0..400).any(|_| {
            w.tick();
            distance(w.centre(0), at) < 1.0 && !w.underway(0)
        })
    }

    #[test]
    fn queued_orders_are_carried_out_in_turn_once_the_last_is_done() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        // To an idle regiment it starts at once.
        w.apply(7, queued(to([10.0, 30.0]))).unwrap();
        assert!(w.organizations[0].queue.is_empty() && w.underway(0));
        w.apply(7, queued(to([30.0, 30.0]))).unwrap();
        w.apply(7, queued(to([30.0, 10.0]))).unwrap();
        assert_eq!(w.organizations[0].queue.len(), 2);
        // Marked in the order they'll be carried out.
        let places = |w: &World| -> Vec<crate::Aimed> {
            w.marked_orders(0).into_iter().map(|m| m.at).collect()
        };
        let at = crate::Aimed::Place;
        assert_eq!(
            places(&w),
            [at([10.0, 30.0]), at([30.0, 30.0]), at([30.0, 10.0])]
        );
        assert!(
            w.marked_orders(0)
                .iter()
                .all(|m| m.command == tgdata::CommandId::Move)
        );
        assert!(reaches(&mut w, [10.0, 30.0]));
        assert!(reaches(&mut w, [30.0, 30.0]));
        assert!(reaches(&mut w, [30.0, 10.0]));
        assert!(w.organizations[0].queue.is_empty());
        assert!(w.marked_orders(0).is_empty());
    }

    #[test]
    fn a_locked_regiment_holds_its_queued_orders_until_unlocked() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        w.triggers.locks.things.insert(w.organizations[0].id);
        w.apply(7, queued(to([10.0, 30.0]))).unwrap();
        w.apply(7, queued(to([30.0, 30.0]))).unwrap();
        run(&mut w, 2.0);
        assert!(!w.underway(0));
        assert_eq!(w.organizations[0].queue.len(), 2);
        w.triggers.locks.things.clear();
        assert!(reaches(&mut w, [10.0, 30.0]));
        assert!(reaches(&mut w, [30.0, 30.0]));
    }

    #[test]
    fn an_order_not_queued_throws_the_queue_away() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        w.apply(7, to([10.0, 30.0])).unwrap();
        w.apply(7, queued(to([30.0, 30.0]))).unwrap();
        // Stop has no target, so it's carried out at once even queued.
        w.apply(7, queued(Command::Stop { organization: 0 }))
            .unwrap();
        assert!(w.organizations[0].queue.is_empty());
        w.apply(7, queued(to([30.0, 30.0]))).unwrap();
        w.apply(7, to([10.0, 20.0])).unwrap();
        assert!(w.organizations[0].queue.is_empty());
        // Nor does routing keep it.
        w.apply(7, queued(to([30.0, 30.0]))).unwrap();
        w.rout(0);
        assert!(w.organizations[0].queue.is_empty());
    }

    #[test]
    fn orders_queued_for_no_regiment_or_off_the_map_are_refused() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        let nobody = Command::Move {
            organization: 99,
            to: [10.0, 10.0],
            facing: None,
        };
        assert!(w.apply(7, queued(nobody)).is_err());
        for far in [
            [1e9, 5.0],
            [f32::INFINITY, 5.0],
            [f32::NAN, 5.0],
            [-1.0, 5.0],
        ] {
            assert!(w.apply(7, to(far)).is_err(), "{far:?}");
            assert!(w.apply(7, queued(to(far))).is_err(), "{far:?}");
        }
        assert!(w.organizations[0].queue.is_empty() && !w.underway(0));
    }

    #[test]
    fn a_queued_order_is_checked_as_given_and_a_refused_one_goes_into_no_queue() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        w.apply(7, to([10.0, 30.0])).unwrap();
        // The squad doesn't explore, queued or not.
        let explore = Command::Explore {
            organization: 0,
            to: [30.0, 30.0],
        };
        assert!(w.apply(7, explore.clone()).is_err());
        assert!(w.check(7, &queued(explore.clone())).is_err());
        assert!(w.apply(7, queued(explore.clone())).is_err());
        assert!(w.organizations[0].queue.is_empty());
        // Nor is it queued from a group's orders, which go each to its own
        // regiment's queue when they aren't one group.
        let queued_group = |orders| queued(group(orders));
        assert!(w.apply(7, queued_group(vec![explore.clone()])).is_err());
        assert!(w.check(7, &queued(queued(to([1.0, 1.0])))).is_err());
        w.apply(7, queued_group(vec![explore, to([30.0, 30.0])]))
            .unwrap();
        assert_eq!(w.organizations[0].queue, [to([30.0, 30.0])]);
    }

    #[test]
    fn a_queued_order_whose_target_is_gone_by_its_turn_is_dropped_alone() {
        let mut w = battle(&[1, 1], vec![soldier(vec![]), soldier(vec![])], at_war());
        let to = |at| Command::Move {
            organization: 0,
            to: at,
            facing: None,
        };
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(1, to([30.0, 10.0])).unwrap();
        w.apply(1, queued(onto)).unwrap();
        w.apply(1, queued(to([30.0, 30.0]))).unwrap();
        w.units[1].died = Some(w.time);
        assert!(reaches(&mut w, [30.0, 10.0]));
        assert!(reaches(&mut w, [30.0, 30.0]));
        assert!(w.organizations[0].queue.is_empty());
    }

    #[test]
    fn a_destroyed_regiment_takes_none_of_its_queued_orders() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        w.apply(7, to([10.0, 30.0])).unwrap();
        w.apply(7, queued(to([30.0, 30.0]))).unwrap();
        for &u in &w.organizations[0].units.clone() {
            w.units[u].died = Some(w.time);
        }
        run(&mut w, 2.0);
        assert_eq!(w.organizations[0].queue, [to([30.0, 30.0])]);
    }

    #[test]
    fn a_queued_attack_it_can_no_longer_make_is_carried_out_as_a_move_onto() {
        let mut w = skirmish();
        let pursue = Command::Pursue {
            organization: 0,
            enemy: Piece::Organization(1),
            unit: None,
        };
        w.apply(1, to([30.0, 10.0])).unwrap();
        w.apply(1, queued(pursue)).unwrap();
        // It loses its weapons before the attack's turn comes.
        w.units[0].fighter = Some(soldier(Vec::new()));
        run_until(&mut w, 30.0, |w| w.organizations[0].queue.is_empty());
        let r = &w.organizations[0];
        assert!(r.queue.is_empty());
        assert_eq!(r.task.follow, Some(Piece::Organization(1)));
        assert_eq!(r.order, crate::Order::Move);
    }

    #[test]
    fn a_shift_order_goes_to_the_group_last_made_for_the_selection_whatever_is_selected() {
        let mut w = battle(
            &[1, 1, 1],
            vec![soldier(vec![]), soldier(vec![]), soldier(vec![])],
            at_war(),
        );
        let move_to = |r: usize, at: [f32; 2]| Command::Move {
            organization: r,
            to: at,
            facing: None,
        };
        w.apply(
            1,
            group(vec![move_to(0, [10.0, 40.0]), move_to(1, [12.0, 40.0])]),
        )
        .unwrap();
        let id = w.organizations[0].group.unwrap();
        // The second of the group and one outside it, Shift-ordered.
        w.apply(
            1,
            queued(group(vec![
                move_to(1, [30.0, 5.0]),
                move_to(2, [32.0, 5.0]),
            ])),
        )
        .unwrap();
        let g = w.groups.iter().find(|g| g.id == id).unwrap();
        let [orders] = &g.queue[..] else {
            panic!("{:?}", g.queue);
        };
        let to: Vec<usize> = orders.iter().filter_map(Command::organization).collect();
        assert_eq!(to, [0, 1]);
        // The one outside it gets nothing.
        assert!(w.organizations[2].queue.is_empty() && !w.underway(2));
        assert_eq!(w.organizations[2].group, None);
        // With no group made for a saved selection, it makes one, ordered
        // now.
        let saved = Command::Group {
            orders: vec![move_to(0, [30.0, 5.0]), move_to(2, [32.0, 5.0])],
            selection: Some(3),
        };
        w.apply(1, queued(saved)).unwrap();
        let fresh = w.organizations[2].group;
        assert!(fresh.is_some() && fresh != Some(id));
        assert_eq!(w.organizations[0].group, fresh);
        assert!(w.underway(2));
    }

    #[test]
    fn a_groups_queued_orders_wait_for_all_of_it_and_go_together() {
        let mut w = battle(&[1, 1], vec![soldier(vec![]), soldier(vec![])], at_war());
        let move_to = |r: usize, at: [f32; 2]| Command::Move {
            organization: r,
            to: at,
            facing: None,
        };
        let both = |at: [f32; 2]| vec![move_to(0, at), move_to(1, [at[0], at[1] + 10.0])];
        // The second has further to go.
        w.apply(
            1,
            group(vec![move_to(0, [10.0, 15.0]), move_to(1, [30.0, 30.0])]),
        )
        .unwrap();
        let id = w.organizations[0].group.unwrap();
        w.apply(1, queued(group(both([20.0, 5.0])))).unwrap();
        let g = |w: &World| {
            w.groups
                .iter()
                .find(|g| Some(g.id) == w.organizations[0].group)
                .cloned()
        };
        assert_eq!(g(&w).unwrap().queue.len(), 1);
        assert!(w.organizations.iter().all(|o| o.queue.is_empty()));
        // The group's waiting order is marked once, with its lead, which
        // is already at its place round the point, so has no move of its
        // own to mark.
        assert!(!w.underway(0));
        assert_eq!(w.marked_orders(0).len(), 1);
        assert_eq!(w.marked_orders(1).len(), 1);
        // Taken once both are at their places round where they were sent,
        // the nearer having waited.
        let arrived = |w: &World, r: usize, at: [f32; 2]| distance(w.centre(r), at) < 19.0;
        assert!((0..800).any(|_| {
            w.tick();
            g(&w).is_some_and(|g| g.queue.is_empty())
        }));
        assert!(arrived(&w, 0, [10.0, 15.0]) && arrived(&w, 1, [30.0, 30.0]));
        // Queued, it went to the group it already had.
        assert_eq!(w.organizations[0].group, Some(id));
        assert!((0..800).any(|_| {
            w.tick();
            arrived(&w, 0, [20.0, 5.0])
                && arrived(&w, 1, [20.0, 15.0])
                && !w.underway(0)
                && !w.underway(1)
        }));
        // Carried out as a group, queue and all.
        let after = g(&w).unwrap();
        assert!(after.queue.is_empty() && after.organizations.len() == 2);
        // An order to one alone takes it out, leaving the group's queue
        // to the rest.
        w.apply(1, group(both([30.0, 10.0]))).unwrap();
        w.apply(1, queued(group(both([10.0, 10.0])))).unwrap();
        w.apply(1, move_to(0, [5.0, 5.0])).unwrap();
        assert_eq!(w.organizations[0].group, None);
        assert_eq!(g(&w), None);
        let rest = w.groups.iter().find(|g| g.organizations == [1]).unwrap();
        assert_eq!(rest.queue.len(), 1);
    }
}
