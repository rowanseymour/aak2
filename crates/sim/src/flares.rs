//! Flares: what a side places with a team command to ask its allies to
//! attack, defend, build or explore somewhere, or at something.

use data::{CommandId, Id};
use map::Relation;
use serde::{Deserialize, Serialize};

use crate::{Command, Notice, Order, Piece, Refused, Target, World};

/// The orders flares ask for, by the team command that places them.
pub const TEAM_FLARES: [(CommandId, CommandId); 4] = [
    (CommandId::TeamAttack, CommandId::Kill),
    (CommandId::TeamDefend, CommandId::Guard),
    (CommandId::TeamBuild, CommandId::Construct),
    (CommandId::TeamExplore, CommandId::Explore),
];

/// A flare a side has placed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Flare {
    /// What tells it from every other flare in the match.
    pub id: u32,
    pub template: Id,
    /// The side that placed it.
    pub owner: u32,
    /// The ally it's for, or none for all of them.
    pub to: Option<u32>,
    /// What it's on, or none for one on a place.
    pub on: Option<Piece>,
    /// The flare it's on, by its id, for one on another flare.
    #[serde(default)]
    pub over: Option<u32>,
    /// Where it was placed; one on a thing is drawn where that is.
    pub at: [f32; 2],
    /// The game time it was placed.
    pub placed: f32,
    /// The game time it goes.
    pub ends: f32,
    /// Whether a trigger placed it, which a computer player takes as less
    /// pressing than a person's.
    #[serde(default)]
    pub scripted: bool,
    /// Whether it asks for the thing it's on to be mended, as a build flare
    /// on one that was damaged does.
    #[serde(default)]
    pub mends: bool,
}

/// What a flare is placed on: a place, a thing, or another flare by its
/// id.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum FlareAim {
    Place([f32; 2]),
    Thing(Piece),
    Flare(u32),
}

impl World {
    /// The flare template that asks for `order` on what `aimed` is.
    fn flare_template(&self, order: &CommandId, on_thing: bool) -> Option<Id> {
        let mut found: Vec<_> = (self.rules.flares.iter())
            .filter(|(_, f)| f.command == *order && f.on_thing == on_thing)
            .map(|(id, _)| id.clone())
            .collect();
        // Whichever the data lists, the same on every machine.
        found.sort();
        found.into_iter().next()
    }

    /// Whether `player` may place the flare the team command `command`
    /// places on what `aimed` is, for the ally `to` or all of them: the
    /// template it places.
    pub fn may_flare(
        &self,
        player: u32,
        command: &CommandId,
        to: Option<u32>,
        aimed: FlareAim,
    ) -> Result<Id, Refused> {
        let (_, order) = TEAM_FLARES
            .into_iter()
            .find(|(c, _)| c == command)
            .ok_or(Refused::Unable)?;
        if to.is_some_and(|ally| ally == player || !self.is_ally(player, ally)) {
            return Err(Refused::Unable);
        }
        let there = match aimed {
            FlareAim::Place(_) => true,
            FlareAim::Thing(piece) => self.piece_exists(piece) && !self.left(piece),
            // Only one it sees can be clicked.
            FlareAim::Flare(id) => self.flare(id).is_some_and(|f| self.sees_flare(player, f)),
        };
        if !there {
            return Err(Refused::InvalidTarget);
        }
        // Explore takes the place under what it's aimed at.
        let aimed = match (&order, aimed) {
            (CommandId::Explore, FlareAim::Thing(_) | FlareAim::Flare(_)) => {
                FlareAim::Place(self.flare_aim_at(aimed))
            }
            _ => aimed,
        };
        let suits = match aimed {
            FlareAim::Place(_) => true,
            FlareAim::Thing(piece) => {
                self.team_command_takes(piece)
                    && self.flare_suits(player, &order, self.piece_owner(piece))
            }
            FlareAim::Flare(id) => self
                .flare(id)
                .is_some_and(|f| self.flare_suits(player, &order, f.owner)),
        };
        if !suits {
            return Err(Refused::InvalidTarget);
        }
        let on_thing = !matches!(aimed, FlareAim::Place(_));
        self.flare_template(&order, on_thing).ok_or(Refused::Unable)
    }

    /// Whether something of `owner`'s is what a flare for `order` placed
    /// by `player` may be on.
    fn flare_suits(&self, player: u32, order: &CommandId, owner: u32) -> bool {
        let relation = self.sides.relation(player, owner);
        match order {
            CommandId::Kill => relation == Relation::Enemy,
            CommandId::Guard => crate::friendly(relation),
            CommandId::Construct => owner == player || self.sides.player(owner).is_none(),
            _ => false,
        }
    }

    /// Whether `other` is a side of the match `player` counts as an
    /// ally, not an independent one.
    pub(crate) fn is_ally(&self, player: u32, other: u32) -> bool {
        self.sides.player(other).is_some_and(|p| !p.independent)
            && self.sides.relation(player, other) == Relation::Ally
    }

    /// Places the flare `command` places for `player`, taking away its
    /// oldest when it has as many as a side keeps.
    pub(crate) fn place_flare(
        &mut self,
        player: u32,
        command: &CommandId,
        to: Option<u32>,
        aimed: FlareAim,
    ) -> Result<(), Refused> {
        let template = self.may_flare(player, command, to, aimed)?;
        let seconds = self.rules.flares[&template].duration;
        self.put_flare(player, template, to, aimed, seconds, false);
        Ok(())
    }

    /// Places the flare `template` for `player`, for all its allies, on
    /// what `aimed` is for `seconds`, or the template's own time for less
    /// than 0, as a trigger does. False for a template that names nothing
    /// or is for the other kind of aim.
    pub(crate) fn flare_by_trigger(
        &mut self,
        player: u32,
        template: &Id,
        aimed: FlareAim,
        seconds: f32,
    ) -> bool {
        let Some(kind) = self.rules.flares.get(template) else {
            return false;
        };
        if kind.on_thing != matches!(aimed, FlareAim::Thing(_))
            || self.sides.player(player).is_none()
        {
            return false;
        }
        let seconds = match seconds < 0.0 {
            true => kind.duration,
            false => seconds,
        };
        self.put_flare(player, template.clone(), None, aimed, seconds, true);
        true
    }

    /// Puts out a flare of `template`'s for `player`, taking away its
    /// oldest when it has as many as a side keeps.
    fn put_flare(
        &mut self,
        player: u32,
        template: Id,
        to: Option<u32>,
        aimed: FlareAim,
        seconds: f32,
        scripted: bool,
    ) {
        let at = self.flare_aim_at(aimed);
        let (on, over) = match aimed {
            _ if !self.rules.flares[&template].on_thing => (None, None),
            FlareAim::Place(_) => (None, None),
            FlareAim::Thing(piece) => (Some(piece), None),
            FlareAim::Flare(id) => (None, Some(id)),
        };
        let most = self.rules.most_flares.max(1);
        while self.flares.iter().filter(|f| f.owner == player).count() >= most {
            let oldest = self.flares.iter().position(|f| f.owner == player);
            oldest.map(|i| self.flares.remove(i));
        }
        let id = self.next_id;
        self.next_id += 1;
        self.flares.push(Flare {
            id,
            template,
            owner: player,
            to,
            on,
            over,
            at,
            placed: self.time,
            ends: self.time + seconds,
            scripted,
            mends: on.is_some_and(|piece| self.wants_mending(piece)),
        });
        self.notices.push(Notice::Flared { flare: id });
    }

    /// The order `command`, a Move or Guard on the flare `id`, comes to
    /// for `organization`: on the thing the flare's on, or at its spot.
    pub(crate) fn on_flare(
        &self,
        player: u32,
        organization: usize,
        id: u32,
        command: &Command,
    ) -> Result<Command, Refused> {
        let flare = (self.flare(id))
            .filter(|f| self.sees_flare(player, f))
            .ok_or(Refused::InvalidTarget)?;
        let to = self.flare_position(flare);
        let guard = matches!(command, Command::GuardFlare { .. });
        Ok(match (self.flare_anchor(flare), guard) {
            (Some(piece), false) => Command::MoveOnto {
                organization,
                piece,
            },
            (Some(piece), true) => Command::GuardPiece {
                organization,
                piece,
            },
            (None, false) => Command::Move {
                organization,
                to,
                facing: None,
            },
            (None, true) => Command::Guard {
                organization,
                to,
                facing: None,
            },
        })
    }

    /// Ends where they are the moves and guards still under way on flares
    /// that have gone.
    fn end_orders_on_gone_flares(&mut self) {
        for r in 0..self.organizations.len() {
            let Some(id) = self.organizations[r].task.on_flare else {
                continue;
            };
            if self.flare(id).is_some() {
                continue;
            }
            let organization = &self.organizations[r];
            let under_way = organization.task.follow.is_some()
                || organization.task.guard.is_some()
                || self.underway(r);
            self.organizations[r].task.on_flare = None;
            if !under_way || self.destroyed(r) {
                continue;
            }
            let here = self.standing_point(r);
            let organization = &mut self.organizations[r];
            organization.take_order(Order::Move);
            if organization.engaged.is_empty() {
                let facing = organization.facing;
                self.send(r, here, facing);
            }
        }
    }

    /// Whether `player` may take away the flare `id`: only its owner may.
    pub(crate) fn may_cancel_flare(&self, player: u32, id: u32) -> Result<(), Refused> {
        match self.flares.iter().find(|f| f.id == id) {
            Some(f) if f.owner == player => Ok(()),
            Some(_) => Err(Refused::NotYours),
            None => Err(Refused::Unable),
        }
    }

    pub(crate) fn cancel_flare(&mut self, player: u32, id: u32) -> Result<(), Refused> {
        self.may_cancel_flare(player, id)?;
        self.flares.retain(|f| f.id != id);
        self.end_orders_on_gone_flares();
        Ok(())
    }

    /// The flare `id`, while it's there.
    pub fn flare(&self, id: u32) -> Option<&Flare> {
        self.flares.iter().find(|f| f.id == id)
    }

    /// Where a flare is: on what it's on, or where it was placed.
    pub fn flare_position(&self, flare: &Flare) -> [f32; 2] {
        match (flare.on, flare.over.and_then(|id| self.flare(id))) {
            (Some(piece), _) => self.middle(self.standing_as(piece)),
            // One under it is always older, so this ends.
            (None, Some(under)) => self.flare_position(under),
            (None, None) => flare.at,
        }
    }

    /// What `piece` is on the map as: an organization that has unpacked is
    /// its building until it packs again.
    pub(crate) fn standing_as(&self, piece: Piece) -> Piece {
        match piece {
            Piece::Organization(r) => {
                (self.organizations[r].unpacked_into).map_or(piece, Piece::Building)
            }
            Piece::Building(_) => piece,
        }
    }

    /// The thing a flare is on, through any flares under it: the building
    /// of an organization that has unpacked.
    pub fn flare_anchor(&self, flare: &Flare) -> Option<Piece> {
        match (flare.on, flare.over.and_then(|id| self.flare(id))) {
            (Some(piece), _) => Some(self.standing_as(piece)),
            (None, Some(under)) => self.flare_anchor(under),
            (None, None) => None,
        }
    }

    /// Where `aimed` is now.
    fn flare_aim_at(&self, aimed: FlareAim) -> [f32; 2] {
        match aimed {
            FlareAim::Place(at) => at,
            FlareAim::Thing(piece) => self.middle(piece),
            FlareAim::Flare(id) => self.flare(id).map_or([0.0; 2], |f| self.flare_position(f)),
        }
    }

    /// The sides a flare is for.
    pub fn flare_for(&self, flare: &Flare) -> Vec<u32> {
        match flare.to {
            Some(ally) => vec![ally],
            None => (self.sides.players.iter())
                .map(|p| p.id)
                .filter(|&p| p != flare.owner && self.is_ally(flare.owner, p))
                .collect(),
        }
    }

    /// Whether `player` sees `flare`: its owner and those it's for do,
    /// one on a thing while they see that thing; nobody else ever does.
    pub fn sees_flare(&self, player: u32, flare: &Flare) -> bool {
        if player != flare.owner && !self.flare_for(flare).contains(&player) {
            return false;
        }
        if let Some(under) = flare.over {
            return self
                .flare(under)
                .is_some_and(|f| self.sees_flare(player, f));
        }
        match flare.on.map(|piece| self.standing_as(piece)) {
            None => true,
            Some(Piece::Organization(r)) => {
                (self.organizations[r].units.iter()).any(|&u| self.sees_unit(player, u))
            }
            Some(Piece::Building(b)) => self.sees_building(player, b),
        }
    }

    /// Takes away the flares whose time is up, or whose thing has gone or
    /// no longer suits them; nothing that happens to a side ends one.
    pub(crate) fn keep_flares(&mut self) {
        let now = self.time;
        let keep: Vec<bool> = (self.flares.iter())
            .map(|f| {
                let order = self.rules.flares.get(&f.template).map(|t| &t.command);
                let thing = f.on.is_none_or(|piece| {
                    let there = !self.left(self.standing_as(piece));
                    there && order.is_none_or(|o| self.still_suits(f, o, piece))
                });
                // A flare is never damaged, so a build flare on one asks
                // for nothing.
                let under = f.over.is_none_or(|id| {
                    self.flare(id).is_some() && order != Some(&CommandId::Construct)
                });
                now < f.ends && thing && under
            })
            .collect();
        let mut keep = keep.into_iter();
        self.flares.retain(|_| keep.next().unwrap_or(false));
        self.end_orders_on_gone_flares();
    }

    /// Whether what a flare is on still suits it: an attack flare's thing
    /// is still an enemy's, a defend flare's still its side's or an ally's,
    /// both of them so for the one ally it's for too, and a build flare's
    /// still friendly, and either not yet mended or, if it was whole, one
    /// there's something to build on
    /// ([team-commands#build-flare-on-thing]).
    ///
    /// [team-commands#build-flare-on-thing]: ../../../docs/spec/team-commands.toml
    fn still_suits(&self, flare: &Flare, order: &CommandId, piece: Piece) -> bool {
        let player = flare.owner;
        match order {
            CommandId::Kill | CommandId::Guard => {
                let owner = self.piece_owner(piece);
                let mut sides = std::iter::once(player).chain(flare.to);
                sides.all(|side| self.flare_suits(side, order, owner))
            }
            CommandId::Construct => {
                let owner = self.piece_owner(piece);
                let friendly = owner == player
                    || self.is_ally(player, owner)
                    || self.sides.player(owner).is_none();
                let wanted = match flare.mends {
                    true => self.wants_mending(piece),
                    false => self.wants_building(piece),
                };
                friendly && wanted
            }
            _ => true,
        }
    }

    /// Whether there's something to build on a finished thing: it can be
    /// upgraded, or it's the centre of a settlement with room for another
    /// structure.
    fn wants_building(&self, piece: Piece) -> bool {
        let Piece::Building(b) = piece else {
            return false;
        };
        let building = &self.buildings[b];
        !building.constructing
            && (self.rules.upgrades.contains_key(&building.template)
                || self.settlement_of(b).is_some_and(|s| self.has_places(s)))
    }

    /// Whether a finished thing is below its full health.
    fn wants_mending(&self, piece: Piece) -> bool {
        match piece {
            Piece::Organization(r) => (self.survivors(r)).any(|u| self.damaged(Target::Unit(u))),
            Piece::Building(b) => {
                !self.buildings[b].constructing && self.damaged(Target::Building(b))
            }
        }
    }
}

crate::hash::digest!(Flare {
    id,
    template,
    owner,
    to,
    on,
    over,
    at,
    placed,
    ends,
    scripted,
    mends
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Command;
    use crate::testing::{at_war, battle, rifle, run, soldier};

    /// Player 1's rifleman, player 2's, its enemy, and player 3's, its
    /// ally, with the game's flare templates.
    fn sides() -> World {
        let fighters = (0..3).map(|_| soldier(vec![rifle(1.0, 1.0)])).collect();
        let mut w = battle(&[1, 2, 3], fighters, at_war());
        let flare = |command: &str, on_thing| data::Flare {
            command: command.into(),
            on_thing,
            duration: 180.0,
            offset: [0.0, 0.0, 7.0],
            all_allies: [1.0; 3],
        };
        for (id, command, on_thing) in [
            ("attack_actor_flare", "kill", true),
            ("attack_location_flare", "kill", false),
            ("defend_actor_flare", "guard", true),
            ("defend_location_flare", "guard", false),
            ("explore_flare", "explore", false),
            ("build_actor_flare", "construct", true),
            ("build_location_flare", "construct", false),
        ] {
            w.rules.flares.insert(id.into(), flare(command, on_thing));
        }
        w
    }

    fn flare(command: &str, aimed: FlareAim) -> Command {
        Command::Flare {
            command: command.into(),
            to: None,
            aimed,
        }
    }

    fn on(r: usize) -> FlareAim {
        FlareAim::Thing(Piece::Organization(r))
    }

    #[test]
    fn a_trigger_places_a_flare_of_the_right_kind_for_as_long_as_it_says() {
        let mut w = sides();
        let attack = Id::from("attack_location_flare");
        assert!(!w.flare_by_trigger(1, &Id::from("nothing"), FlareAim::Place([5.0, 5.0]), 1.0));
        assert!(!w.flare_by_trigger(1, &attack, on(1), 300.0));
        assert!(w.flare_by_trigger(1, &attack, FlareAim::Place([5.0, 5.0]), 300.0));
        let flare = w.flares.last().unwrap();
        assert!(flare.scripted && flare.to.is_none());
        assert_eq!((flare.placed, flare.ends), (w.time, w.time + 300.0));
        // Below 0 it lasts the template's own time.
        let defend = Id::from("defend_actor_flare");
        assert!(w.flare_by_trigger(1, &defend, on(0), -1.0));
        assert_eq!(w.flares.last().unwrap().ends, w.time + 180.0);
    }

    #[test]
    fn a_flare_on_a_thing_is_only_where_its_order_suits_the_thing() {
        let mut w = sides();
        let refused = |w: &mut World, c| w.apply(1, c).unwrap_err();
        assert_eq!(
            refused(&mut w, flare("team_attack", on(2))),
            Refused::InvalidTarget
        );
        assert_eq!(
            refused(&mut w, flare("team_defend", on(1))),
            Refused::InvalidTarget
        );
        w.apply(1, flare("team_attack", on(1))).unwrap();
        w.apply(1, flare("team_defend", on(2))).unwrap();
        let templates: Vec<_> = w.flares.iter().map(|f| f.template.as_str()).collect();
        assert_eq!(templates, ["attack_actor_flare", "defend_actor_flare"]);
        assert_eq!(w.flares[0].on, Some(Piece::Organization(1)));
    }

    #[test]
    fn a_flare_on_a_truck_stays_on_it_as_it_unpacks() {
        let mut w = sides();
        let r = crate::testing::owned_truck(&mut w, 1, [50.0, 50.0]);
        w.apply(1, flare("team_defend", on(r))).unwrap();
        let unpack = Command::Unpack {
            organization: r,
            at: [50.0, 60.0],
            facing: [0.0, 1.0],
        };
        w.apply(1, unpack).unwrap();
        crate::testing::run_until(&mut w, 60.0, |w| w.organizations[r].unpacked_into.is_some());
        run(&mut w, 1.0);
        let b = w.organizations[r].unpacked_into.unwrap();
        assert_eq!(w.flares.len(), 1);
        assert_eq!(w.flare_position(&w.flares[0]), w.buildings[b].position);
        assert_eq!(w.flare_anchor(&w.flares[0]), Some(Piece::Building(b)));
        assert!(w.sees_flare(1, &w.flares[0]));
        // It goes with the building.
        w.buildings[b].state = crate::State::Destroyed(w.time);
        run(&mut w, 1.0);
        assert!(w.flares.is_empty());
    }

    #[test]
    fn explore_takes_the_place_under_a_thing() {
        let mut w = sides();
        w.apply(1, flare("team_explore", on(1))).unwrap();
        let f = &w.flares[0];
        assert_eq!((f.template.as_str(), f.on), ("explore_flare", None));
        assert_eq!(f.at, w.middle(Piece::Organization(1)));
    }

    #[test]
    fn a_flare_on_what_isnt_there_is_refused() {
        let mut w = sides();
        for command in ["team_explore", "team_attack"] {
            let refused = w.apply(1, flare(command, on(99))).unwrap_err();
            assert_eq!(refused, Refused::InvalidTarget);
        }
    }

    #[test]
    fn defend_goes_on_an_own_flare_and_attack_doesnt_and_it_goes_with_it() {
        let mut w = sides();
        w.apply(1, flare("team_attack", FlareAim::Place([5.0, 5.0])))
            .unwrap();
        let under = w.flares[0].id;
        let on_flare = FlareAim::Flare(under);
        assert_eq!(
            w.apply(1, flare("team_attack", on_flare)).unwrap_err(),
            Refused::InvalidTarget
        );
        // The enemy never sees it, so can't aim at it.
        assert_eq!(
            w.apply(2, flare("team_defend", on_flare)).unwrap_err(),
            Refused::InvalidTarget
        );
        w.apply(1, flare("team_defend", on_flare)).unwrap();
        let over = w.flares[1].clone();
        assert_eq!(over.template.as_str(), "defend_actor_flare");
        assert_eq!((over.on, over.over), (None, Some(under)));
        assert_eq!(w.flare_position(&over), [5.0, 5.0]);
        w.apply(1, Command::CancelFlare { flare: under }).unwrap();
        run(&mut w, 0.1);
        assert!(w.flares.is_empty());
    }

    #[test]
    fn a_move_onto_a_flare_follows_its_thing_until_the_flare_goes() {
        let mut w = sides();
        w.apply(1, flare("team_defend", on(2))).unwrap();
        let id = w.flares[0].id;
        let onto = Command::MoveOntoFlare {
            organization: 0,
            flare: id,
        };
        w.apply(1, onto).unwrap();
        let r = &w.organizations[0];
        assert_eq!(
            (r.task.follow, r.task.on_flare),
            (Some(Piece::Organization(2)), Some(id))
        );
        w.apply(1, Command::CancelFlare { flare: id }).unwrap();
        let r = &w.organizations[0];
        assert_eq!((r.task.follow, r.task.on_flare), (None, None));
    }

    #[test]
    fn a_guard_on_a_flare_on_a_place_ends_when_its_time_is_up() {
        let mut w = sides();
        w.rules
            .flares
            .get_mut(&Id::from("defend_location_flare"))
            .unwrap()
            .duration = 1.0;
        w.apply(1, flare("team_defend", FlareAim::Place([30.0, 30.0])))
            .unwrap();
        let id = w.flares[0].id;
        let guard = Command::GuardFlare {
            organization: 0,
            flare: id,
        };
        w.apply(1, guard).unwrap();
        assert!(w.organizations[0].task.guard.is_some());
        run(&mut w, 1.5);
        assert!(w.flares.is_empty());
        assert_eq!(w.organizations[0].task.guard, None);
    }

    #[test]
    fn an_enemy_can_t_move_onto_a_flare_it_doesn_t_see() {
        let mut w = sides();
        w.apply(1, flare("team_attack", FlareAim::Place([5.0, 5.0])))
            .unwrap();
        let onto = Command::MoveOntoFlare {
            organization: 1,
            flare: w.flares[0].id,
        };
        assert_eq!(w.apply(2, onto).unwrap_err(), Refused::InvalidTarget);
    }

    #[test]
    fn a_flare_outlives_its_side() {
        let mut w = sides();
        w.apply(1, flare("team_attack", FlareAim::Place([5.0, 5.0])))
            .unwrap();
        w.fates.get_mut(&1).unwrap().resigned = true;
        w.fates.get_mut(&3).unwrap().outcome = map::Outcome::Lost;
        run(&mut w, 0.1);
        assert_eq!(w.flares.len(), 1);
    }

    #[test]
    fn a_flare_is_for_an_ally_only() {
        let mut w = sides();
        let to = |ally| Command::Flare {
            command: "team_attack".into(),
            to: Some(ally),
            aimed: FlareAim::Place([5.0, 5.0]),
        };
        assert_eq!(w.apply(1, to(2)).unwrap_err(), Refused::Unable);
        assert_eq!(w.apply(1, to(1)).unwrap_err(), Refused::Unable);
        w.apply(1, to(3)).unwrap();
        assert_eq!(w.flare_for(&w.flares[0]), [3]);
    }

    #[test]
    fn a_side_keeps_its_newest_flares_up_to_the_most() {
        let mut w = sides();
        for x in 0..7 {
            let at = FlareAim::Place([x as f32, 1.0]);
            w.apply(1, flare("team_attack", at)).unwrap();
        }
        let kept: Vec<_> = w.flares.iter().map(|f| f.at[0]).collect();
        assert_eq!(kept, [2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(w.notices().len(), 7);
    }

    #[test]
    fn a_build_flare_on_a_thing_lasts_only_until_its_mended() {
        let mut w = sides();
        // On a whole thing, it goes at once.
        w.apply(1, flare("team_build", on(0))).unwrap();
        assert_eq!(w.flares.len(), 1);
        run(&mut w, 0.1);
        assert!(w.flares.is_empty());
        // On a hurt one, it stays until it's whole again.
        w.units[0].health *= 0.5;
        w.apply(1, flare("team_build", on(0))).unwrap();
        run(&mut w, 1.0);
        assert_eq!(w.flares.len(), 1);
        w.units[0].health = w.max_health(0);
        run(&mut w, 0.1);
        assert!(w.flares.is_empty());
        // On a place, it lasts its time.
        w.apply(1, flare("team_build", FlareAim::Place([5.0, 5.0])))
            .unwrap();
        run(&mut w, 1.0);
        assert_eq!(w.flares.len(), 1);
        // On a flare, it goes at once.
        let under = w.flares[0].id;
        w.apply(1, flare("team_build", FlareAim::Flare(under)))
            .unwrap();
        assert_eq!(w.flares.len(), 2);
        run(&mut w, 0.1);
        assert_eq!(w.flares.len(), 1);
    }

    #[test]
    fn a_flare_goes_when_its_time_is_up() {
        let mut w = sides();
        w.rules
            .flares
            .get_mut(&Id::from("attack_location_flare"))
            .unwrap()
            .duration = 2.0;
        w.apply(1, flare("team_attack", FlareAim::Place([5.0, 5.0])))
            .unwrap();
        run(&mut w, 1.5);
        assert_eq!(w.flares.len(), 1);
        run(&mut w, 1.0);
        assert!(w.flares.is_empty());
    }

    #[test]
    fn a_flare_goes_when_its_thing_no_longer_suits_it() {
        let mut w = sides();
        w.apply(1, flare("team_defend", on(2))).unwrap();
        w.organizations[2].owner = 2;
        run(&mut w, 0.1);
        assert!(w.flares.is_empty());
    }

    // team-commands#flare-duration
    #[test]
    fn a_flare_for_one_ally_goes_when_its_thing_no_longer_suits_that_ally() {
        for to in [None, Some(3)] {
            let mut w = sides();
            let attack = Command::Flare {
                command: "team_attack".into(),
                to,
                aimed: on(1),
            };
            w.apply(1, attack).unwrap();
            w.sides.players[2].relations[1] = Relation::Neutral;
            run(&mut w, 0.1);
            assert_eq!(w.flares.is_empty(), to.is_some());
        }
    }

    #[test]
    fn only_its_owner_and_those_its_for_see_a_flare_and_only_its_owner_cancels_it() {
        let mut w = sides();
        w.apply(1, flare("team_attack", FlareAim::Place([5.0, 5.0])))
            .unwrap();
        let f = w.flares[0].clone();
        assert!(w.sees_flare(1, &f) && w.sees_flare(3, &f));
        assert!(!w.sees_flare(2, &f));
        let cancel = Command::CancelFlare { flare: f.id };
        assert_eq!(w.apply(3, cancel.clone()).unwrap_err(), Refused::NotYours);
        w.apply(1, cancel).unwrap();
        assert!(w.flares.is_empty());
    }
}
