//! Lone units that recruit, such as a battleship from its
//! `[RecruitComponent]` list: their queues, which work as a building's
//! ([recruiting#battleship-queue]), and what they send ashore by boat.
//!
//! [recruiting#battleship-queue]: ../../../docs/spec/recruiting.toml

use std::collections::VecDeque;

use tgdata::Id;

use crate::{Commission, Ledger, Notice, Pause, Refused, Target, Work, World};

/// A lone unit's queue of what it recruits.
#[derive(Debug, Clone)]
pub struct Yard {
    /// The unit, by index into [`World::units`].
    pub unit: usize,
    pub queue: VecDeque<Commission>,
    /// Game seconds spent on the first of the queue.
    pub progress: f32,
    /// Why its queue is held up, once its owner's been told.
    pub paused: Option<Pause>,
}

crate::hash::digest!(Yard {
    unit,
    queue,
    progress,
    paused
});

impl World {
    /// The unit of the organization at `r` that recruits from its own
    /// list, by index into [`World::units`]: a lone unit, such as a
    /// battleship, whose template lists what it recruits.
    pub fn recruiting_unit(&self, r: usize) -> Option<usize> {
        if !self.lone(r) {
            return None;
        }
        let &u = self.organizations.get(r)?.units.first()?;
        let unit = &self.units[u];
        (unit.alive() && self.rules.recruit_lists.contains_key(&unit.template)).then_some(u)
    }

    /// The queue of the unit at `u`, if it's ever been given one.
    pub fn yard(&self, u: usize) -> Option<&Yard> {
        self.yards.iter().find(|y| y.unit == u)
    }

    /// What `player` would raise ordering the organization at `r`, a lone
    /// unit that recruits, to deliver `template` to `to`. Whether its own
    /// list names the template isn't asked, only whether it could raise
    /// it ([commands#deploy-to-location-several-selected]); it holds no
    /// place at any HQ ([deliveries#boat-recruited-and-hq]).
    ///
    /// [commands#deploy-to-location-several-selected]: ../../../docs/spec/commands.toml
    /// [deliveries#boat-recruited-and-hq]: ../../../docs/spec/deliveries.toml
    pub(crate) fn may_deliver_from(
        &self,
        player: u32,
        r: usize,
        template: &Id,
        to: [f32; 2],
    ) -> Result<&tgmap::Organization, Refused> {
        if !self.commands(player, r) {
            return Err(Refused::NotYours);
        }
        let u = self.recruiting_unit(r).ok_or(Refused::Unable)?;
        let organization = self.rules.raisable.get(template).ok_or(Refused::Unable)?;
        if !self.rules.sealifts.contains_key(template) {
            return Err(Refused::Unable);
        }
        if !self
            .lacks_at(player, Target::Unit(u), organization)
            .is_empty()
        {
            return Err(Refused::Lacking);
        }
        if self.cost_at(Target::Unit(u), organization) > self.stockpile(player) {
            return Err(Refused::Unaffordable);
        }
        match self.room_to_land(player, template, to) {
            true => Ok(organization),
            false => Err(Refused::NoRoom),
        }
    }

    /// Has the organization at `r` queue `template` to deliver to `to`,
    /// paid for now.
    pub(crate) fn deliver_from(
        &mut self,
        player: u32,
        r: usize,
        template: &Id,
        to: [f32; 2],
    ) -> Result<(), Refused> {
        let organization = self.may_deliver_from(player, r, template, to)?;
        let u = self.organizations[r].units[0];
        let paid = self.cost_at(Target::Unit(u), organization);
        let seconds = self.rules.recruit_times.get(template).copied();
        let work = Work::Raise(Box::new(organization.clone()));
        let mut commission = Commission::of(work, seconds.unwrap_or(0.0), self.step());
        (commission.paid, commission.to) = (paid, Some(to));
        commission.id = self.next_commission;
        self.next_commission += 1;
        self.spend(player, paid);
        let y = match self.yards.iter().position(|y| y.unit == u) {
            Some(y) => y,
            None => {
                self.yards.push(Yard {
                    unit: u,
                    queue: VecDeque::new(),
                    progress: 0.0,
                    paused: None,
                });
                self.yards.len() - 1
            }
        };
        self.yards[y].queue.push_back(commission);
        Ok(())
    }

    /// Where the commission `commission` is in the queue of the
    /// organization at `r`, if it's `player`'s and there.
    pub(crate) fn may_cancel_from(
        &self,
        player: u32,
        r: usize,
        commission: u32,
    ) -> Result<(usize, usize), Refused> {
        if !self.commands(player, r) {
            return Err(Refused::NotYours);
        }
        let u = self.recruiting_unit(r).ok_or(Refused::Unable)?;
        let y = (self.yards.iter().position(|y| y.unit == u)).ok_or(Refused::Unable)?;
        let at = self.yards[y].queue.iter().position(|c| c.id == commission);
        Ok((y, at.ok_or(Refused::Unable)?))
    }

    /// Calls off a commission in a lone unit's queue, giving back what it
    /// cost and starting the next over if it was under way.
    pub(crate) fn cancel_from(
        &mut self,
        player: u32,
        r: usize,
        commission: u32,
    ) -> Result<(), Refused> {
        let (y, at) = self.may_cancel_from(player, r, commission)?;
        let yard = &mut self.yards[y];
        let paid = yard.queue.remove(at).map_or(0.0, |c| c.paid);
        if at == 0 {
            (yard.progress, yard.paused) = (0.0, None);
        }
        self.refund(player, paid);
        Ok(())
    }

    /// Moves lone units on with what they recruit, launching what's done.
    /// A sunk unit's queue builds no more, and is paid back once its
    /// wreck is off the map ([recruiting#battleship-queue]).
    ///
    /// [recruiting#battleship-queue]: ../../../docs/spec/recruiting.toml
    pub(crate) fn produce_from_units(&mut self) {
        for y in 0..self.yards.len() {
            let u = self.yards[y].unit;
            let owner = self.organizations[self.units[u].organization].owner;
            if !self.units[u].alive() {
                if !self.unit_on_map(u) {
                    let yard = &mut self.yards[y];
                    let paid: f32 = yard.queue.drain(..).map(|c| c.paid).sum();
                    (yard.progress, yard.paused) = (0.0, None);
                    self.refund(owner, paid);
                }
                continue;
            }
            if self.yard_held_up(y, owner) {
                continue;
            }
            let step = self.step();
            let no_wait = self.no_wait;
            let yard = &mut self.yards[y];
            let starting = yard.progress == 0.0;
            let Some(first) = yard.queue.front_mut() else {
                continue;
            };
            // Its time is fixed as it starts: script-commands#no-wait-cheat.
            if starting && no_wait {
                first.seconds = crate::cheats::NO_WAIT_SECONDS;
            }
            yard.progress += step;
            if yard.progress < first.seconds {
                continue;
            }
            yard.progress = 0.0;
            let Some(done) = yard.queue.pop_front() else {
                continue;
            };
            match (done.work, done.to) {
                (Work::Raise(organization), Some(to)) => {
                    self.launch_boat(u, *organization, to, done.paid);
                }
                // Nothing else is ever queued here.
                _ => self.refund(owner, done.paid),
            }
        }
    }

    /// Whether the queue at `y` can't move on this tick: there's nothing
    /// in it, or its owner lacks room under a limit for the first of it,
    /// which tells the owner once. Otherwise the first takes its share of
    /// the limits.
    fn yard_held_up(&mut self, y: usize, owner: u32) -> bool {
        let Some(first) = self.yards[y].queue.front() else {
            return true;
        };
        let why = match first.held {
            true => None,
            false => (first.organization())
                .and_then(|r| self.over_limit(owner, r))
                .map(Pause::Limit),
        };
        let template = first.template().to_string();
        let organization = self.units[self.yards[y].unit].organization;
        let yard = &mut self.yards[y];
        let told = std::mem::replace(&mut yard.paused, why.clone());
        match why {
            Some(why) if told.as_ref() != Some(&why) => {
                self.notices.push(Notice::UnitPaused {
                    player: owner,
                    organization,
                    template,
                    why,
                });
                true
            }
            Some(_) => true,
            None => {
                if let Some(first) = yard.queue.front_mut() {
                    first.held = true;
                }
                false
            }
        }
    }

    /// The share of its owner's limits the queue at `y` has taken.
    pub(crate) fn yard_ledger(&self, y: usize) -> Ledger {
        let yard = &self.yards[y];
        if !self.units[yard.unit].alive() {
            return Ledger::default();
        }
        let held = yard.queue.iter().filter(|c| c.held);
        self.held_ledger(held)
    }
}
