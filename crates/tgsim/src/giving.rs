//! Sides giving money and buildings to their allies, and asking them for
//! money: [team commands](../../../docs/spec/team-commands.toml).

use crate::economy::Ledger;
use crate::notices::Notice;
use crate::targets::Thing;
use crate::{Outcome, Refused, World};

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
    /// `OverLimit` where that would leave either side over a limit the
    /// building provides for.
    ///
    /// [team-commands#give-building-tributable]: ../../../docs/spec/team-commands.toml
    pub fn may_give_building(&self, player: u32, to: u32, b: usize) -> Result<(), Refused> {
        if !self.is_ally(player, to) {
            return Err(Refused::InvalidTarget);
        }
        let tributable =
            |b: &crate::Building| b.owner == player && self.rules.tributable.contains(&b.template);
        let building = (self.buildings.get(b))
            .filter(|b| tributable(b) && b.fighter.targetable)
            .ok_or(Refused::NotTributable)?;
        let last = || {
            let left = self.buildings.iter().filter(|b| tributable(b) && !b.gone());
            left.count() <= 1
        };
        if building.besieged.is_some() || building.constructing || building.gone() || last() {
            return Err(Refused::Unable);
        }
        self.within_limits_given(player, to, b)?;
        // team-commands#building-given: nothing is given to a side that has lost.
        match self.outcome(to) {
            Outcome::Lost => Err(Refused::InvalidTarget),
            _ => Ok(()),
        }
    }

    /// Whether neither `player` nor `to` would be over a limit that the
    /// building at `b` provides for, once it went from one to the other
    /// with the regiments attached to it.
    fn within_limits_given(&self, player: u32, to: u32, b: usize) -> Result<(), Refused> {
        let mut given = self.city_ledger(b);
        let hq = self.hq_of(b);
        let stands_as = self.regiment_of(Thing::Building(b));
        for (r, organization) in self.organizations.iter().enumerate() {
            if stands_as == Some(r) || (hq.is_some() && organization.hq == hq) {
                given += self.organization_ledger(r);
            }
        }
        let economy = &self.rules.economy;
        let provides: Vec<bool> = (economy.limits())
            .map(|(_, by)| given.production.get(by.as_str()) > 0.0)
            .collect();
        if !provides.contains(&true) {
            return Ok(());
        }
        let over = |ledger: Ledger| {
            let limits = ledger.balance(economy).limits;
            (limits.iter().zip(&provides)).any(|(l, &p)| p && l.used > l.provided)
        };
        let mine = self.ledger(player).without(&given);
        let mut theirs = self.ledger(to);
        theirs += given;
        match over(mine) || over(theirs) {
            true => Err(Refused::OverLimit),
            false => Ok(()),
        }
    }

    /// Gives `to` the building at `b`, and tells them both.
    pub(crate) fn give_building(&mut self, player: u32, to: u32, b: usize) -> Result<(), Refused> {
        self.may_give_building(player, to, b)?;
        self.transfer(Thing::Building(b), to);
        self.notices.push(Notice::GivenBuilding {
            player,
            to,
            building: b,
        });
        Ok(())
    }

    /// The number of the last request any side made, or 0 before the first.
    pub(crate) fn last_request(&self) -> u64 {
        self.requests.values().map(|r| r.number).max().unwrap_or(0)
    }

    /// The last request each side made of `player`, with the side that
    /// made it.
    pub(crate) fn requests_of(&self, player: u32) -> impl Iterator<Item = (u32, Request)> + '_ {
        (self.requests.range((player, 0)..=(player, u32::MAX))).map(|(&(_, from), &r)| (from, r))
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
    fn buildings_go_only_to_an_ally_still_playing() {
        let mut w = houses();
        for to in [1, 2, 9] {
            let give = Command::GiveBuilding { to, building: 0 };
            assert_eq!(w.check(1, &give), Err(Refused::InvalidTarget));
        }
        w.lose(3);
        assert_eq!(w.check(1, &give(0)), Err(Refused::InvalidTarget));
        // What can't be given is still said to be why.
        assert_eq!(w.check(1, &give(2)), Err(Refused::NotTributable));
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

    #[test]
    fn a_building_providing_unit_limit_is_kept_while_either_would_be_over_it() {
        let mut w = houses();
        w.rules.economy = economy().rules.economy;
        let provides = |n| tgdata::Economy {
            production: amounts(&[("unit_limit_provided", n)]),
            ..Default::default()
        };
        w.rules.economies.insert("house".into(), provides(1.0));
        assert_eq!(w.check(1, &give(0)), Ok(()));
        // One regiment needs one of its two houses, two both.
        company(&mut w, 1);
        assert_eq!(w.check(1, &give(0)), Ok(()));
        company(&mut w, 1);
        assert_eq!(w.check(1, &give(0)), Err(Refused::OverLimit));
        // Nor to an ally still short of it once it has the house.
        w.organizations.truncate(1);
        company(&mut w, 3);
        assert_eq!(w.check(1, &give(0)), Ok(()));
        company(&mut w, 3);
        assert_eq!(w.check(1, &give(0)), Err(Refused::OverLimit));
        // One that provides none goes however far over they are.
        w.rules.economies.insert("house".into(), provides(0.0));
        assert_eq!(w.check(1, &give(0)), Ok(()));
    }
}
