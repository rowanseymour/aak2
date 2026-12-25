//! The states a thing is in, by the data's ids, and which of them weighs
//! most.

use std::cmp::Reverse;

use tgdata::Id;

use crate::{State, Work, World};

pub const STRUCTURE_NORMAL: &str = "structure_normal";
pub const STRUCTURE_PACKING: &str = "structure_packing";
pub const STRUCTURE_UNPACKING: &str = "structure_unpacking";
pub const STRUCTURE_RESEARCHING: &str = "structure_researching";
pub const STRUCTURE_RECRUITING: &str = "structure_recruiting";
pub const UNDER_SIEGE: &str = "under_siege";
pub const CONSTRUCTION: &str = "construction";
pub const OUT_OF_SUPPLY: &str = "out_of_supply";
pub const RESTING: &str = "mind_resting";
pub const GUARDING: &str = "mind_guarding";
pub const MOVING: &str = "mind_moving";
pub const DISABLED: &str = "disabled";
pub const DEAD: &str = "dead";
pub const EXHAUSTED: &str = "mind_exhausted";
pub const UNPACKED: &str = "unpacked";
pub const TARGETED: &str = "targeted";
pub const MISSING_PRIMARY: &str = "missing_primary";
pub const HQ_ATTACHED: &str = "hq_attached";
pub const UNLOADING: &str = "unloading";

impl World {
    /// The one structure state the building at `b` is in: packing or
    /// unpacking, researching or recruiting while its queue's front item
    /// is under way, and otherwise normal.
    pub fn structure_state(&self, b: usize) -> &'static str {
        let building = &self.buildings[b];
        match building.queue.front().map(|c| &c.work) {
            _ if building.packing.is_some() => STRUCTURE_PACKING,
            _ if building.unpacking.is_some() => STRUCTURE_UNPACKING,
            Some(Work::Research(_)) => STRUCTURE_RESEARCHING,
            Some(Work::Raise(_)) => STRUCTURE_RECRUITING,
            None => STRUCTURE_NORMAL,
        }
    }

    /// Every state the building at `b` is in. One that's left the map is
    /// in none but dead, and that only if it was destroyed; one standing is
    /// in its structure state, and any of under siege, under construction,
    /// out of supply, disabled, resting for one that packs up as a
    /// regiment does, and unloading while what it put out walks to its
    /// place ([triggers#state-holders]).
    ///
    /// [triggers#state-holders]: ../../../docs/spec/triggers.toml
    pub fn building_states(&self, b: usize) -> Vec<Id> {
        let building = &self.buildings[b];
        if building.gone() {
            let dead = matches!(building.state, State::Destroyed(_));
            return dead.then(|| Id::from(DEAD)).into_iter().collect();
        }
        let also = [
            (UNDER_SIEGE, building.besieged.is_some()),
            (CONSTRUCTION, building.constructing),
            (OUT_OF_SUPPLY, self.out_of_supply(b)),
            (RESTING, self.rules.packing.contains_key(&building.template)),
            (DISABLED, building.state == State::Disabled),
            (UNLOADING, building.walkers.holding()),
        ];
        let also = also.into_iter().filter_map(|(s, on)| on.then_some(s));
        (std::iter::once(self.structure_state(b)).chain(also))
            .map(Id::from)
            .collect()
    }

    /// The states the building at `b` is in that it entered in play,
    /// rather than holding them since the map stored them.
    pub fn entered_building_states(&self, b: usize) -> Vec<Id> {
        let stored = &self.buildings[b].stored;
        let mut states = self.building_states(b);
        states.retain(|s| !stored.contains(s));
        states
    }

    /// Lets each building's stored states go once it's out of them, so
    /// that coming back into one is entering it.
    pub(crate) fn keep_stored_states(&mut self) {
        for b in 0..self.buildings.len() {
            if self.buildings[b].stored.is_empty() {
                continue;
            }
            let now = self.building_states(b);
            self.buildings[b].stored.retain(|s| now.contains(s));
        }
    }

    /// Every state the unit at `u` is in. One dead is in none but dead and
    /// falling ([`World::stance_states`]), and one off the map without
    /// having died, gone by unpacking or yet to arrive, in none. One standing is in its activity, or
    /// engaged in its place, and any of under siege and falling; a boat is
    /// also unloading while what it put out walks to its place, and a lone
    /// unit judged for supply may be out of it ([triggers#state-holders]).
    ///
    /// [triggers#state-holders]: ../../../docs/spec/triggers.toml
    pub fn unit_states(&self, u: usize) -> Vec<Id> {
        let unit = &self.units[u];
        if !unit.alive() && unit.died.is_none() {
            return Vec::new();
        }
        let held = self.stance_states(u);
        let engaged = self.unit_engaged(u);
        let activity = (unit.alive() && !engaged).then(|| self.unit_activity(u));
        let boat = self.boat_of(u).map(|b| &self.boats[b]);
        let unloading = unit.alive() && boat.is_some_and(|b| b.holding_unloading());
        let unloading = unloading.then_some(UNLOADING);
        let lacking = unit.alive() && self.lone_out_of_supply(unit.organization);
        let lacking = lacking.then_some(OUT_OF_SUPPLY);
        (activity
            .into_iter()
            .chain(held)
            .chain(unloading)
            .chain(lacking))
        .map(Id::from)
        .collect()
    }

    /// Every state the organization at `r` is in. One destroyed is in none
    /// but dead, though one unpacked into its building isn't destroyed
    /// but unpacked. Any other is in the one activity it's carrying out,
    /// and any of exhausted, out of supply, entrenched, unpacked,
    /// targeted, missing its primary unit, and attached to an HQ.
    pub fn organization_states(&self, r: usize) -> Vec<Id> {
        let organization = &self.organizations[r];
        let unpacked = organization.unpacked_into.is_some();
        if self.destroyed(r) && !unpacked {
            return vec![Id::from(DEAD)];
        }
        let primary = organization.primary.and_then(|p| organization.units.get(p));
        let also = [
            (EXHAUSTED, organization.mind == crate::Mind::Exhausted),
            (
                OUT_OF_SUPPLY,
                self.lacks_supply(r) || self.lone_out_of_supply(r),
            ),
            (tgdata::ENTRENCHED, self.entrenched(r)),
            (UNPACKED, unpacked),
            (TARGETED, organization.targeted),
            (
                MISSING_PRIMARY,
                primary.is_some_and(|&u| !self.units[u].alive()),
            ),
            (HQ_ATTACHED, organization.hq.is_some()),
        ];
        let also = also.into_iter().filter_map(|(s, on)| on.then_some(s));
        (std::iter::once(self.activity(r)).chain(also))
            .map(Id::from)
            .collect()
    }

    /// What the data has a regiment do while `state` is its activity, as
    /// [`World::activity`] has it. A state held alongside one, such as
    /// Exhausted, has no say ([combat#exhausted-settings-unread]).
    ///
    /// [combat#exhausted-settings-unread]: ../../../docs/spec/combat.toml
    pub(crate) fn conduct(&self, state: &str) -> tgdata::Conduct {
        let conducts = &self.rules.conducts;
        conducts.get(&Id::from(state)).copied().unwrap_or_default()
    }

    /// Of `states`, the one that shows as what their thing is doing: the
    /// highest priority, and on a tie the one the game numbers first.
    pub fn weightiest<'a>(&self, states: &'a [Id]) -> Option<&'a Id> {
        let priority = |s: &Id| self.rules.state_priorities.get(s).copied().unwrap_or(0);
        let number = |s: &Id| crate::triggers::state_number(s.as_str()).unwrap_or(usize::MAX);
        (states.iter()).max_by_key(|s| (priority(s), Reverse(number(s))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A world with one building standing, at index 0.
    fn standing() -> World {
        crate::testing::siege(&[crate::testing::building(1, 1, [20.0, 20.0])])
    }

    fn priorities(w: &mut World) {
        w.rules.state_priorities = [
            (STRUCTURE_PACKING, 14),
            (UNDER_SIEGE, 12),
            (CONSTRUCTION, 10),
            (STRUCTURE_RESEARCHING, 8),
            (OUT_OF_SUPPLY, 6),
            (RESTING, 4),
            (DISABLED, 4),
        ]
        .into_iter()
        .map(|(s, p)| (Id::from(s), p))
        .collect();
    }

    fn top(w: &World, b: usize) -> String {
        let states = w.building_states(b);
        w.weightiest(&states).unwrap().to_string()
    }

    #[test]
    fn a_standing_building_is_in_one_structure_state_and_what_else_holds() {
        let mut w = standing();
        let b = 0;
        assert_eq!(w.building_states(b), [Id::from(STRUCTURE_NORMAL)]);
        w.buildings[b].besieged = Some(0.0);
        w.buildings[b].constructing = true;
        w.buildings[b].state = State::Disabled;
        assert_eq!(
            w.building_states(b),
            [STRUCTURE_NORMAL, UNDER_SIEGE, CONSTRUCTION, DISABLED].map(Id::from)
        );
    }

    #[test]
    fn a_building_gone_is_only_dead_and_only_if_destroyed() {
        let mut w = standing();
        let b = 0;
        w.buildings[b].besieged = Some(0.0);
        w.buildings[b].state = State::Sold(0.0);
        assert!(w.building_states(b).is_empty());
        w.buildings[b].state = State::Destroyed(0.0);
        assert_eq!(w.building_states(b), [Id::from(DEAD)]);
    }

    #[test]
    fn the_highest_priority_shows_and_the_lower_number_wins_a_tie() {
        let mut w = standing();
        priorities(&mut w);
        let b = 0;
        assert_eq!(top(&w, b), STRUCTURE_NORMAL);
        w.buildings[b].state = State::Disabled;
        assert_eq!(top(&w, b), DISABLED);
        let template = w.buildings[b].template.clone();
        w.rules.packing.insert(template, crate::testing::packs());
        assert_eq!(
            top(&w, b),
            RESTING,
            "ties with disabled, and is numbered first"
        );
        w.buildings[b].constructing = true;
        assert_eq!(top(&w, b), CONSTRUCTION);
        w.buildings[b].besieged = Some(0.0);
        assert_eq!(top(&w, b), UNDER_SIEGE);
        w.buildings[b].packing = Some((0.0, 1.0));
        assert_eq!(top(&w, b), STRUCTURE_PACKING);
    }

    /// A regiment of one man resting on open ground, which uses supply,
    /// with the data's priorities for what it can be in.
    fn regiment() -> World {
        let mut w = crate::testing::world(crate::Pathing::uniform(40, crate::Domain::Land));
        let logistics = crate::testing::logistics(None);
        w.rules.logistics.insert(Id::from("squad"), logistics);
        w.rules.state_priorities = [
            ("mind_engaged", 12),
            (EXHAUSTED, 12),
            ("mind_moving", 8),
            (OUT_OF_SUPPLY, 6),
            (tgdata::ENTRENCHED, 6),
            (RESTING, 4),
            (TARGETED, 4),
            (UNDER_SIEGE, 12),
            (HQ_ATTACHED, 2),
        ]
        .into_iter()
        .map(|(s, p)| (Id::from(s), p))
        .collect();
        w
    }

    fn reads(w: &World, states: Vec<Id>) -> String {
        w.weightiest(&states).unwrap().to_string()
    }

    #[test]
    fn a_regiment_is_in_its_activity_and_what_holds_alongside() {
        let mut w = regiment();
        let r = 0;
        assert_eq!(w.organization_states(r), [Id::from(RESTING)]);
        w.organizations[r].in_supply = false;
        w.organizations[r].entrenched = Some(Vec::new());
        w.organizations[r].targeted = true;
        w.organizations[r].hq = Some(9);
        assert_eq!(
            w.organization_states(r),
            [
                RESTING,
                OUT_OF_SUPPLY,
                tgdata::ENTRENCHED,
                TARGETED,
                HQ_ATTACHED
            ]
            .map(Id::from)
        );
    }

    #[test]
    fn a_regiment_reads_out_of_supply_or_entrenched_over_resting_but_not_moving() {
        let mut w = regiment();
        let r = 0;
        assert_eq!(reads(&w, w.organization_states(r)), RESTING);
        w.organizations[r].targeted = true;
        assert_eq!(
            reads(&w, w.organization_states(r)),
            RESTING,
            "ties, and wins"
        );
        w.organizations[r].entrenched = Some(Vec::new());
        assert_eq!(reads(&w, w.organization_states(r)), tgdata::ENTRENCHED);
        w.organizations[r].in_supply = false;
        assert_eq!(
            reads(&w, w.organization_states(r)),
            OUT_OF_SUPPLY,
            "ties with entrenched, and is numbered first"
        );
        crate::testing::move_to(&mut w, 7, r, [30.0, 30.0]);
        crate::testing::run(&mut w, 0.5);
        assert_eq!(reads(&w, w.organization_states(r)), "mind_moving");
        w.organizations[r].mind = crate::Mind::Exhausted;
        assert_eq!(reads(&w, w.organization_states(r)), EXHAUSTED);
    }

    #[test]
    fn a_regiment_destroyed_is_only_dead_unless_unpacked() {
        let mut w = regiment();
        let r = 0;
        for &u in &w.organizations[r].units.clone() {
            w.units[u].died = Some(0.0);
        }
        assert_eq!(w.organization_states(r), [Id::from(DEAD)]);
        w.organizations[r].unpacked_into = Some(0);
        assert_eq!(w.organization_states(r), [RESTING, UNPACKED].map(Id::from));
    }

    #[test]
    fn a_unit_engaged_is_in_that_instead_of_its_activity() {
        let mut w = regiment();
        let u = 0;
        assert_eq!(w.unit_states(u), [Id::from(RESTING)]);
        w.units[u].besieged = Some(0.0);
        assert_eq!(w.unit_states(u), [RESTING, UNDER_SIEGE].map(Id::from));
        assert_eq!(reads(&w, w.unit_states(u)), UNDER_SIEGE);
        w.units[u].target = Some(crate::Target::Unit(1));
        assert_eq!(
            w.unit_states(u),
            ["mind_engaged", UNDER_SIEGE].map(Id::from)
        );
        assert_eq!(
            reads(&w, w.unit_states(u)),
            "mind_engaged",
            "ties with under siege, and is numbered first"
        );
        w.units[u].died = Some(0.0);
        assert_eq!(w.unit_states(u), [Id::from(DEAD)]);
    }

    #[test]
    fn a_unit_gone_by_unpacking_is_in_nothing() {
        let mut w = regiment();
        let u = 0;
        w.units[u].besieged = Some(0.0);
        w.units[u].left = Some(crate::Left::Unpacked(0.0));
        assert!(!w.units[u].alive());
        assert!(w.unit_states(u).is_empty());
    }
}
