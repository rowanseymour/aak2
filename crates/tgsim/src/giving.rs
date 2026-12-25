//! Sides giving money and buildings to their allies, and asking them for
//! them: [team commands](../../../docs/spec/team-commands.toml).

use crate::economy::Ledger;
use crate::notices::Notice;
use crate::targets::Thing;
use crate::{Outcome, Piece, Refused, World};
use serde::{Deserialize, Serialize};

/// The limit on what a side can field, which its HQs provide.
const UNIT_LIMIT: &str = "unit_limit_consumed";

/// What a side asks an ally for: a thing, or a flare by its id.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Asked {
    Thing(Piece),
    Flare(u32),
}

/// A side's request to an ally for money.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Request {
    /// Its place among all the match's requests, counting from 1.
    pub number: u64,
    pub amount: f32,
}

impl World {
    /// Whether `player` may give `amount` money to `to`: an ally, and
    /// one that hasn't lost.
    pub(crate) fn may_give_resources(
        &self,
        player: u32,
        to: u32,
        amount: f32,
    ) -> Result<(), Refused> {
        if !self.is_ally(player, to) {
            return Err(Refused::InvalidTarget);
        }
        // team-commands#give-resources: nothing is given to a side that has lost.
        if self.outcome(to) == Outcome::Lost || amount.is_nan() || amount <= 0.0 {
            return Err(Refused::Unable);
        }
        Ok(())
    }

    /// Gives `to` up to `amount` of `player`'s money, cut to what it has,
    /// and tells them both.
    pub(crate) fn give_resources(
        &mut self,
        player: u32,
        to: u32,
        amount: f32,
    ) -> Result<(), Refused> {
        self.may_give_resources(player, to, amount)?;
        let amount = amount.min(self.stockpile(player)).floor();
        if amount <= 0.0 {
            return Err(Refused::Unaffordable);
        }
        self.spend(player, amount);
        let theirs = self.stockpile(to) + amount;
        self.set_stockpile(to, theirs);
        self.notices.push(Notice::Given { player, to, amount });
        Ok(())
    }

    /// Whether `player` may ask `to` for `amount` money: an ally, still
    /// playing or not.
    pub(crate) fn may_request_resources(
        &self,
        player: u32,
        to: u32,
        amount: f32,
    ) -> Result<(), Refused> {
        if !self.is_ally(player, to) {
            return Err(Refused::InvalidTarget);
        }
        if amount.is_nan() || amount <= 0.0 {
            return Err(Refused::Unable);
        }
        Ok(())
    }

    /// Notes that `player` asked `to` for `amount` money and tells them
    /// both, moving none ([team-commands#request-resources]).
    ///
    /// [team-commands#request-resources]: ../../../docs/spec/team-commands.toml
    pub(crate) fn request_resources(
        &mut self,
        player: u32,
        to: u32,
        amount: f32,
    ) -> Result<(), Refused> {
        self.may_request_resources(player, to, amount)?;
        let number = self.last_request() + 1;
        (self.requests).insert((to, player), Request { number, amount });
        (self.notices).push(Notice::Requested { player, to, amount });
        Ok(())
    }

    /// Whether `player` may give the ally `to` the building at `b`
    /// ([team-commands#give-building-tributable]): `NotTributable` for what
    /// it could never give, `Unable` for what it can't give now, and
    /// `OverLimit` where that would leave either side over its unit limit.
    ///
    /// [team-commands#give-building-tributable]: ../../../docs/spec/team-commands.toml
    pub fn may_give_building(&self, player: u32, to: u32, b: usize) -> Result<(), Refused> {
        if !self.is_ally(player, to) {
            return Err(Refused::InvalidTarget);
        }
        // A regiment's building stands for its regiment, which is judged in
        // its place ([team-commands#thing-clicked]).
        let regiments = |b| (self.regiment_of(Thing::Building(b))).is_some_and(|r| !self.lone(r));
        let tributable = |b: usize| {
            let building = &self.buildings[b];
            building.owner == player
                && self.rules.tributable.contains(&building.template)
                && !regiments(b)
        };
        let building = (self.buildings.get(b))
            .filter(|building| building.fighter.targetable && tributable(b))
            .ok_or(Refused::NotTributable)?;
        let last = || {
            let left =
                (0..self.buildings.len()).filter(|&b| !self.buildings[b].gone() && tributable(b));
            left.count() <= 1
        };
        if building.besieged.is_some() || building.constructing || building.gone() || last() {
            return Err(Refused::Unable);
        }
        self.within_limit_given(player, to, b)
    }

    /// Whether giving the building at `b` to `to` keeps `player` within its
    /// unit limit, if the building provides some, and `to` within its own,
    /// if the building uses some. The most the limit can come to doesn't
    /// count.
    fn within_limit_given(&self, player: u32, to: u32, b: usize) -> Result<(), Refused> {
        let mut limits = self.rules.economy.limits();
        let Some((used, by)) = limits.find(|(used, _)| **used == *UNIT_LIMIT) else {
            return Ok(());
        };
        let mut given = self.city_ledger(b);
        if let Some(r) = self.regiment_of(Thing::Building(b)) {
            given += self.organization_ledger(r);
        }
        // What it's recruiting is no use of its own.
        let own = self.economy_of(&self.buildings[b].template);
        let uses = own.upkeep.get(used.as_str());
        let over = |l: &Ledger| l.upkeep.get(used.as_str()) > l.production.get(by.as_str());
        let mine = || self.ledger(player).without(&given);
        let theirs = || {
            let mut theirs = self.ledger(to);
            theirs += given.clone();
            theirs
        };
        if (given.production.get(by.as_str()) > 0.0 && over(&mine()))
            || (uses > 0.0 && over(&theirs()))
        {
            return Err(Refused::OverLimit);
        }
        Ok(())
    }

    /// Gives `to` the building at `b`, and tells them both.
    pub(crate) fn give_building(&mut self, player: u32, to: u32, b: usize) -> Result<(), Refused> {
        self.may_give_building(player, to, b)?;
        // team-commands#building-given: a side that has lost gets nothing,
        // though both are told it did.
        if self.outcome(to) != Outcome::Lost {
            self.transfer(Thing::Building(b), to);
        }
        self.notices.push(Notice::GivenBuilding {
            player,
            to,
            building: b,
        });
        Ok(())
    }

    /// Whether `player` may ask `to` for `asked`: anything of that ally's
    /// a click can take ([team-commands#request-building]).
    ///
    /// [team-commands#request-building]: ../../../docs/spec/team-commands.toml
    pub fn may_request_building(&self, player: u32, to: u32, asked: Asked) -> Result<(), Refused> {
        let theirs = match asked {
            Asked::Thing(piece) => {
                self.piece_exists(piece)
                    && !self.left(piece)
                    && self.piece_owner(piece) == to
                    && self.team_command_takes(piece)
            }
            Asked::Flare(id) => self
                .flare(id)
                .is_some_and(|f| f.owner == to && self.sees_flare(player, f)),
        };
        match self.is_ally(player, to) && theirs {
            true => Ok(()),
            false => Err(Refused::InvalidTarget),
        }
    }

    /// Whether a team command can be about `piece`, whoever has it
    /// ([team-commands#thing-clicked]).
    ///
    /// [team-commands#thing-clicked]: ../../../docs/spec/team-commands.toml
    pub(crate) fn team_command_takes(&self, piece: Piece) -> bool {
        let r = match piece {
            Piece::Building(b) => {
                return self.buildings[b].fighter.targetable && !self.uncommanded(b);
            }
            Piece::Organization(r) => r,
        };
        let organization = &self.organizations[r];
        let carrier = self.ferrying(r)
            || (self.deliveries.iter())
                .any(|d| d.plane.is_some_and(|u| self.units[u].organization == r));
        let works = || {
            organization.unpacks.is_some()
                || self.recruiting_unit(r).is_some()
                || (organization.units.iter()).any(|&u| !self.units[u].airbase.hangar.is_empty())
        };
        !carrier && !self.uncommanded_organization(r) && (!self.lone(r) || works())
    }

    /// Notes that `player` asked `to` for `asked` and tells them both.
    pub(crate) fn request_building(
        &mut self,
        player: u32,
        to: u32,
        asked: Asked,
    ) -> Result<(), Refused> {
        self.may_request_building(player, to, asked)?;
        // Nothing ever comes of asking for a flare.
        if let Asked::Thing(piece) = asked {
            let number = self.last_request() + 1;
            self.things_asked.insert((to, player, piece), number);
        }
        (self.notices).push(Notice::RequestedBuilding { player, to, asked });
        Ok(())
    }

    /// The number of the last request any side made, or 0 before the first.
    pub(crate) fn last_request(&self) -> u64 {
        let money = self.requests.values().map(|r| r.number);
        (money.chain(self.things_asked.values().copied()))
            .max()
            .unwrap_or(0)
    }

    /// The last request each side made of `player`, with the side that
    /// made it.
    pub(crate) fn requests_of(&self, player: u32) -> impl Iterator<Item = (u32, Request)> + '_ {
        (self.requests.range((player, 0)..=(player, u32::MAX))).map(|(&(_, from), &r)| (from, r))
    }

    /// The things `player` has been asked for, each with the side asking
    /// and the number of its last request for it.
    pub(crate) fn things_asked_of(
        &self,
        player: u32,
    ) -> impl Iterator<Item = (u32, Piece, u64)> + '_ {
        (self.things_asked.iter())
            .filter(move |((to, ..), _)| *to == player)
            .map(|(&(_, from, piece), &number)| (from, piece, number))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Command;
    use crate::testing::*;

    /// Players 1, 2 its enemy, and 3 its ally, with room to stockpile.
    fn two_allies() -> World {
        let fighters = (0..3).map(|_| soldier(vec![rifle(1.0, 1.0)])).collect();
        let mut w = battle(&[1, 2, 3], fighters, at_war());
        w.rules.economy.stockpile_max = 1000.0;
        w
    }

    #[test]
    fn money_given_moves_to_the_ally_cut_to_what_it_has() {
        let mut w = two_allies();
        w.set_stockpile(1, 300.5);
        w.set_stockpile(3, 50.0);
        let give = |amount| Command::GiveResources { to: 3, amount };
        assert_eq!(w.apply(1, give(100.0)), Ok(()));
        assert_eq!((w.stockpile(1), w.stockpile(3)), (200.5, 150.0));
        // Cut to what it has, rounded down.
        assert_eq!(w.apply(1, give(500.0)), Ok(()));
        assert_eq!((w.stockpile(1), w.stockpile(3)), (0.5, 350.0));
        assert_eq!(w.apply(1, give(10.0)), Err(Refused::Unaffordable));
        let given: Vec<_> = (w.notices().iter())
            .filter_map(|n| match *n {
                Notice::Given {
                    player: 1,
                    to: 3,
                    amount,
                } => Some(amount),
                _ => None,
            })
            .collect();
        assert_eq!(given, [100.0, 200.0]);
    }

    #[test]
    fn money_given_is_kept_within_the_most_a_side_holds() {
        let mut w = two_allies();
        w.set_stockpile(1, 300.0);
        w.set_stockpile(3, 900.0);
        let give = Command::GiveResources {
            to: 3,
            amount: 300.0,
        };
        assert_eq!(w.apply(1, give), Ok(()));
        assert_eq!((w.stockpile(1), w.stockpile(3)), (0.0, 1000.0));
    }

    #[test]
    fn money_goes_only_to_an_ally_still_playing() {
        let mut w = two_allies();
        w.set_stockpile(1, 300.0);
        let give = |to, amount| Command::GiveResources { to, amount };
        assert_eq!(w.check(1, &give(1, 10.0)), Err(Refused::InvalidTarget));
        assert_eq!(w.check(1, &give(2, 10.0)), Err(Refused::InvalidTarget));
        assert_eq!(w.check(1, &give(9, 10.0)), Err(Refused::InvalidTarget));
        assert_eq!(w.check(1, &give(3, 0.0)), Err(Refused::Unable));
        assert_eq!(w.check(1, &give(3, f32::NAN)), Err(Refused::Unable));
        assert_eq!(w.check(1, &give(3, 10.0)), Ok(()));
        w.lose(3);
        assert_eq!(w.outcome(3), Outcome::Lost);
        assert_eq!(w.check(1, &give(3, 10.0)), Err(Refused::Unable));
    }

    #[test]
    fn money_asked_for_moves_nothing_and_tells_them_both() {
        let mut w = two_allies();
        w.set_stockpile(1, 100.0);
        w.set_stockpile(3, 500.0);
        let ask = |to, amount| Command::RequestResources { to, amount };
        assert_eq!(w.apply(1, ask(3, 250.0)), Ok(()));
        assert_eq!((w.stockpile(1), w.stockpile(3)), (100.0, 500.0));
        let asked: Vec<_> = (w.notices().iter())
            .filter_map(|n| match *n {
                Notice::Requested { player, to, amount } => Some((player, to, amount)),
                _ => None,
            })
            .collect();
        assert_eq!(asked, [(1, 3, 250.0)]);
        // Only the last request each side makes of an ally is kept.
        assert_eq!(w.apply(1, ask(3, 40.0)), Ok(()));
        let kept: Vec<_> = w.requests_of(3).collect();
        let last = Request {
            number: 2,
            amount: 40.0,
        };
        assert_eq!(kept, [(1, last)]);
        assert_eq!(w.requests_of(1).count(), 0);
        // More than the ally has is still asked.
        assert_eq!(w.check(1, &ask(3, 5000.0)), Ok(()));
        assert_eq!(w.check(1, &ask(2, 10.0)), Err(Refused::InvalidTarget));
        assert_eq!(w.check(1, &ask(1, 10.0)), Err(Refused::InvalidTarget));
        assert_eq!(w.check(1, &ask(3, 0.0)), Err(Refused::Unable));
        assert_eq!(w.check(1, &ask(3, f32::NAN)), Err(Refused::Unable));
        // team-commands#allies-offered: whether an ally is still playing isn't checked.
        w.lose(3);
        assert_eq!(w.check(1, &ask(3, 10.0)), Ok(()));
    }

    fn give(building: usize) -> Command {
        Command::GiveBuilding { to: 3, building }
    }

    /// Player 1 with two houses to give, player 2, its enemy, with
    /// another, and player 3, its ally.
    fn houses() -> World {
        let houses = [(20, 1, 10.0), (21, 1, 20.0), (22, 2, 30.0)];
        let mut w = siege(&houses.map(|(id, owner, x)| building(id, owner, [x, 30.0])));
        w.rules.tributable.insert("house".into());
        for b in &mut w.buildings {
            b.fighter.targetable = true;
        }
        w
    }

    #[test]
    fn a_building_given_becomes_the_allys_and_tells_them_both() {
        let mut w = houses();
        assert_eq!(w.apply(1, give(0)), Ok(()));
        assert_eq!(w.buildings[0].owner, 3);
        let given = Notice::GivenBuilding {
            player: 1,
            to: 3,
            building: 0,
        };
        assert_eq!(w.notices(), [given]);
        // The last it has to give it keeps.
        assert_eq!(w.check(1, &give(1)), Err(Refused::Unable));
    }

    #[test]
    fn only_its_own_tributable_buildings_are_given() {
        let mut w = houses();
        assert_eq!(w.check(1, &give(2)), Err(Refused::NotTributable));
        assert_eq!(w.check(1, &give(9)), Err(Refused::NotTributable));
        w.buildings[0].fighter.targetable = false;
        assert_eq!(w.check(1, &give(0)), Err(Refused::NotTributable));
        assert_eq!(w.check(1, &give(1)), Ok(()));
        w.rules.tributable.clear();
        assert_eq!(w.check(1, &give(1)), Err(Refused::NotTributable));
    }

    #[test]
    fn a_building_under_siege_going_up_or_dead_cant_be_given_now() {
        let changes: [fn(&mut crate::Building); 3] = [
            |b| b.besieged = Some(0.0),
            |b| b.constructing = true,
            |b| b.state = crate::State::Destroyed(0.0),
        ];
        for change in changes {
            let mut w = houses();
            assert_eq!(w.check(1, &give(0)), Ok(()));
            change(&mut w.buildings[0]);
            assert_eq!(w.check(1, &give(0)), Err(Refused::Unable));
        }
    }

    #[test]
    fn buildings_go_only_to_an_ally() {
        let w = houses();
        for to in [1, 2, 9] {
            let give = Command::GiveBuilding { to, building: 0 };
            assert_eq!(w.check(1, &give), Err(Refused::InvalidTarget));
        }
    }

    #[test]
    fn a_side_that_has_lost_is_told_of_a_building_it_doesnt_get() {
        let mut w = houses();
        w.lose(3);
        w.notices.clear();
        assert_eq!(w.apply(1, give(0)), Ok(()));
        assert_eq!(w.buildings[0].owner, 1);
        let given = Notice::GivenBuilding {
            player: 1,
            to: 3,
            building: 0,
        };
        assert_eq!(w.notices(), [given]);
    }

    #[test]
    fn a_city_centre_given_takes_its_city_with_it() {
        let mut city = city();
        for b in &mut city {
            b.owner = 1;
        }
        city[0].template = "centre".into();
        city[0].fighter.targetable = true;
        let mut w = siege(&city);
        w.add_buildings(&[building_of("centre", 40, 1, [10.0, 30.0])]);
        w.rules.tributable.insert("centre".into());
        assert_eq!(w.apply(1, give(0)), Ok(()));
        let owners: Vec<u32> = w.buildings.iter().map(|b| b.owner).collect();
        assert_eq!(owners, [3, 3, 1]);
    }

    /// The unit limit a house `provides` and `uses`.
    fn limit(w: &mut World, provides: f32, uses: f32) {
        let house = tgdata::Economy {
            production: amounts(&[("unit_limit_provided", provides)]),
            upkeep: amounts(&[
                ("unit_limit_consumed", uses),
                ("building_limit_consumed", 1.0),
            ]),
            ..Default::default()
        };
        w.rules.economies.insert("house".into(), house);
    }

    #[test]
    fn a_building_providing_unit_limit_its_side_needs_is_kept() {
        let mut w = houses();
        w.rules.economy = economy().rules.economy;
        limit(&mut w, 1.0, 0.0);
        // One regiment needs one of its two houses, two both.
        company(&mut w, 1);
        assert_eq!(w.check(1, &give(0)), Ok(()));
        company(&mut w, 1);
        assert_eq!(w.check(1, &give(0)), Err(Refused::OverLimit));
        // One that provides none goes however far over it is.
        limit(&mut w, 0.0, 0.0);
        assert_eq!(w.check(1, &give(0)), Ok(()));
        // How far the ally is over doesn't matter.
        limit(&mut w, 1.0, 0.0);
        w.organizations.truncate(1);
        for _ in 0..3 {
            company(&mut w, 3);
        }
        assert_eq!(w.check(1, &give(0)), Ok(()));
    }

    #[test]
    fn what_a_side_provides_past_the_most_there_can_be_still_counts() {
        let mut w = houses();
        w.rules.economy = economy().rules.economy;
        w.rules.economy.limited_max = 1.0;
        limit(&mut w, 2.0, 0.0);
        company(&mut w, 1);
        company(&mut w, 1);
        assert_eq!(w.check(1, &give(0)), Ok(()));
    }

    #[test]
    fn a_building_using_unit_limit_the_ally_lacks_is_kept() {
        let mut w = houses();
        w.rules.economy = economy().rules.economy;
        limit(&mut w, 0.0, 1.0);
        assert_eq!(w.check(1, &give(0)), Err(Refused::OverLimit));
    }

    fn ask_for(to: u32, asked: Asked) -> Command {
        Command::RequestBuilding { to, asked }
    }

    #[test]
    fn a_building_asked_for_stays_and_they_are_both_told() {
        let mut w = houses();
        w.buildings[2].owner = 3;
        // Whatever state it's in, and whether it could be given or not.
        w.buildings[2].besieged = Some(f32::INFINITY);
        w.buildings[2].constructing = true;
        w.rules.tributable.clear();
        w.lose(3);
        w.notices.clear();
        let asked = Asked::Thing(Piece::Building(2));
        assert_eq!(w.apply(1, ask_for(3, asked)), Ok(()));
        assert_eq!(w.buildings[2].owner, 3);
        let told = Notice::RequestedBuilding {
            player: 1,
            to: 3,
            asked,
        };
        assert_eq!(w.notices(), [told]);
        let noted: Vec<_> = w.things_asked_of(3).collect();
        assert_eq!(noted, [(1, Piece::Building(2), 1)]);
        assert_eq!(w.things_asked_of(1).count(), 0);
    }

    #[test]
    fn only_what_the_ally_has_can_be_asked_of_it() {
        let mut w = houses();
        let check = |w: &World, to, piece| w.check(1, &ask_for(to, Asked::Thing(piece)));
        let refused = Err(Refused::InvalidTarget);
        // Its own, an enemy's, and what isn't there.
        for b in [0, 2, 9] {
            assert_eq!(check(&w, 3, Piece::Building(b)), refused);
        }
        assert_eq!(check(&w, 2, Piece::Building(2)), refused, "of an enemy");
        let r = company(&mut w, 3);
        assert_eq!(check(&w, 3, Piece::Organization(r)), Ok(()));
        w.buildings[2].owner = 3;
        assert_eq!(check(&w, 3, Piece::Building(2)), Ok(()));
        w.buildings[2].state = crate::State::Destroyed(0.0);
        assert_eq!(check(&w, 3, Piece::Building(2)), refused);
    }

    #[test]
    fn a_regiments_building_isnt_given() {
        let mut w = houses();
        let r = company(&mut w, 1);
        w.organizations[r].unpacked_into = Some(0);
        assert_eq!(w.check(1, &give(0)), Err(Refused::NotTributable));
        // Nor is it left to give: the other is the last.
        assert_eq!(w.check(1, &give(1)), Err(Refused::Unable));
    }

    #[test]
    fn a_lone_mover_is_asked_for_only_if_it_does_some_work() {
        let mut w = houses();
        let r = company(&mut w, 3);
        let piece = Piece::Organization(r);
        assert!(w.team_command_takes(piece));
        // Alone, and of no organization's template, it can only move.
        w.organizations[r].units.truncate(1);
        let u = w.organizations[r].units[0];
        w.organizations[r].template = w.units[u].template.clone();
        assert!(w.lone(r) && !w.team_command_takes(piece));
        // Nor a company nobody commands.
        let mut summoned = houses();
        let r = company(&mut summoned, 3);
        summoned.organizations[r].uncommanded = true;
        assert!(!summoned.team_command_takes(Piece::Organization(r)));
        // A battleship recruits, though it's yet to be asked to.
        let ship = w.units[u].template.clone();
        w.rules.recruit_lists.insert(ship.clone(), Vec::new());
        assert!(w.team_command_takes(piece));
        w.rules.recruit_lists.remove(&ship);
        w.units[u].airbase.hangar.push(crate::airfields::Berth {
            template: "zero".into(),
            health: 1.0,
            out: None,
        });
        assert!(w.team_command_takes(piece));
        // Nor a crate, which no player commands.
        assert!(w.team_command_takes(Piece::Building(1)));
        w.buildings[1].uncommanded = true;
        assert!(!w.team_command_takes(Piece::Building(1)));
        w.buildings[2].fighter.targetable = false;
        assert!(!w.team_command_takes(Piece::Building(2)));
    }
}
