//! Sides giving money to their allies, and asking them for it: [team
//! commands](../../../docs/spec/team-commands.toml#giving-and-asking-for-money).

use crate::notices::Notice;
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
    use crate::testing::{at_war, battle, rifle, soldier};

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
}
