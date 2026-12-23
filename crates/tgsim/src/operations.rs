//! Special operations: carrying out what one does, and where a click
//! gives it.

use tgdata::{Id, Operation};

use crate::delivery::Cargo;
use crate::targets::{Thing, User};
use crate::{Piece, Refused, Target, World};

impl World {
    /// Carries out the special operation `operation` for `player`, aimed
    /// at `at`, or given on `on` there. What using one takes is left to
    /// whoever asks.
    pub fn operate(
        &mut self,
        player: u32,
        operation: &Id,
        at: [f32; 2],
        on: Option<Piece>,
    ) -> Result<(), Refused> {
        self.operate_unmarked(player, operation, at, on)?;
        self.mark(player, operation, at);
        Ok(())
    }

    /// Puts down what `operation` marks where it's used with, each at the
    /// clear spot nearest `at`, for `player`.
    fn mark(&mut self, player: u32, operation: &Id, at: [f32; 2]) {
        let markers = self
            .rules
            .markers
            .get(operation)
            .cloned()
            .unwrap_or_default();
        let (facing, blocking) = (crate::summons::FACING, self.blocking());
        for mut marker in markers {
            let shape = marker.obstacle.as_ref().map(|o| o.shape);
            let spots = crate::summons::rings(at, facing, 1.0, crate::summons::RINGS);
            let Some(to) = self.first_clear(spots, facing, shape, &blocking) else {
                continue;
            };
            marker.id = self.take_ids(1);
            marker.owner = player;
            self.set_down(&mut marker, to, facing);
            self.add_buildings(&[marker]);
        }
    }

    /// Carries out `operation`, leaving its markers to [`World::operate`].
    fn operate_unmarked(
        &mut self,
        player: u32,
        operation: &Id,
        at: [f32; 2],
        on: Option<Piece>,
    ) -> Result<(), Refused> {
        match self.rules.operations.get(operation).cloned() {
            Some(Operation::Enchant(e)) => self.enchant(player, operation, &e, at, on)?,
            Some(Operation::Drop(template)) => {
                let mut dropped = self
                    .rules
                    .drops
                    .get(&template)
                    .cloned()
                    .ok_or(Refused::Unable)?;
                // With no room, all it took is spent and nothing comes.
                let Some(to) = self.drop_spot(&template, at) else {
                    self.notices
                        .push(crate::Notice::SummonFailed { player, template });
                    return Ok(());
                };
                dropped.id = self.take_ids(1);
                dropped.owner = player;
                dropped.facing = crate::summons::FACING;
                if self.rules.airlifts.contains_key(&template) {
                    self.fly_in(player, Cargo::Building(Box::new(dropped)), to);
                } else {
                    // Put down at once, for one nothing flies.
                    self.set_down(&mut dropped, to, crate::summons::FACING);
                    let b = self.buildings.len();
                    self.add_buildings(&[dropped]);
                    // Its zone waits for its own beat.
                    self.buildings[b].supply.judged = true;
                }
            }
            Some(Operation::Reveal { seconds }) => {
                let until = self.time + seconds;
                self.reveals.insert(player, until);
            }
            Some(Operation::Strike(strike)) => {
                let on = on.filter(|&on| self.piece_exists(on));
                if on.is_some_and(|on| !self.strikes_piece(player, &strike.targets, on)) {
                    return Err(Refused::Unable);
                }
                self.launch_strike(player, operation, &strike, at, on);
            }
            Some(Operation::Summon(summon)) => self.summon(player, operation, &summon, at)?,
            None => return Err(Refused::Unable),
        }
        Ok(())
    }

    /// Where a crate of `template` dropped at `at` is sent: the clear
    /// spot nearest it with room for the crate, if there's one.
    pub(crate) fn drop_spot(&self, template: &Id, at: [f32; 2]) -> Option<[f32; 2]> {
        let dropped = self.rules.drops.get(template)?;
        let shape = dropped.obstacle.as_ref().map(|o| o.shape);
        let (facing, blocking) = (crate::summons::FACING, self.blocking());
        let spots = crate::summons::rings(at, facing, 1.0, crate::summons::RINGS);
        self.first_clear(spots, facing, shape, &blocking)
    }

    /// What of `on`, what's under the cursor, a click gives `player`'s
    /// faction's `i`th operation on: it, if the operation works on it, else
    /// nothing, as the click goes through to the ground
    /// ([special-ops#target-click]).
    ///
    /// [special-ops#target-click]: ../../../docs/spec/special-ops.toml
    pub fn operation_catches(&self, player: u32, i: usize, on: Option<Piece>) -> Option<Piece> {
        let op = self.special_op(player, i)?;
        let operation = self.rules.operations.get(&op.id)?;
        if let Operation::Drop(_) | Operation::Summon(_) = operation {
            return self.summon_catches(player, &op.id, on?);
        }
        on.filter(|&on| match operation {
            Operation::Enchant(e) => match on {
                Piece::Organization(r) => !self.destroyed(r) && self.enchantable(player, e, on),
                Piece::Building(_) => self.enchantable(player, e, on),
            },
            Operation::Strike(s) => self.strikes_piece(player, &s.targets, on),
            Operation::Reveal { .. } | Operation::Drop(_) | Operation::Summon(_) => false,
        })
    }

    /// What of `on` `player`'s summoning `operation` can be given on: a
    /// thing its targets match. A regiment is matched as itself, not by its
    /// units, but for an unpacked HQ's, which counts as its building
    /// ([special-ops#null-targets-accept-all]).
    ///
    /// [special-ops#null-targets-accept-all]: ../../../docs/spec/special-ops.toml
    fn summon_catches(&self, player: u32, operation: &Id, on: Piece) -> Option<Piece> {
        let targets = self.rules.operation_targets.get(operation)?;
        let on = match on {
            Piece::Organization(r) => {
                (self.organizations[r].unpacked_into).map_or(on, Piece::Building)
            }
            Piece::Building(_) => on,
        };
        let able = |t: Target| self.fighter(t).is_some_and(|f| f.targetable);
        let (thing, there) = match on {
            Piece::Organization(r) if self.lone(r) => {
                let u = self.survivors(r).next()?;
                (Thing::Unit(u), able(Target::Unit(u)))
            }
            Piece::Organization(r) => (Thing::Organization(r), !self.destroyed(r)),
            Piece::Building(b) => (Thing::Building(b), able(Target::Building(b))),
        };
        (there && self.reaches(User::side(player), targets, thing)).then_some(on)
    }

    /// Where a click gives `player`'s faction's `i`th operation, if
    /// anywhere: on what [catches](World::operation_catches) it of `on`,
    /// else at `at` on the ground for one that's aimed at a place.
    pub fn operation_aim(
        &self,
        player: u32,
        i: usize,
        on: Option<Piece>,
        at: [f32; 2],
    ) -> Option<[f32; 2]> {
        let op = self.special_op(player, i)?;
        let operation = self.rules.operations.get(&op.id)?;
        match self.operation_catches(player, i, on) {
            Some(Piece::Organization(r)) => Some(self.leader_position(r)),
            Some(Piece::Building(b)) => Some(self.buildings[b].position),
            None => match operation {
                Operation::Enchant(e) => (e.area > 0.0).then_some(at),
                Operation::Strike(_) | Operation::Drop(_) | Operation::Summon(_) => Some(at),
                Operation::Reveal { .. } => None,
            },
        }
    }
}
