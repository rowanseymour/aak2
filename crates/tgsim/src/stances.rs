//! The stances units take: the last of their template's stances whose
//! health and states they meet, which gives them its property while it's
//! held.

use tgdata::{AnimationSet, Id};

use crate::{Piece, Target, World};

/// The states a unit can be in, as stances and effects name them.
const ENGAGED: &str = "mind_engaged";
const UNDER_SIEGE: &str = "under_siege";
const FALLING: &str = "falling";
const DEAD: &str = "dead";

/// The states a unit's stance can turn on, in the order its stance is
/// decided by them.
const STATES: [&str; 4] = [DEAD, FALLING, ENGAGED, UNDER_SIEGE];

impl crate::Unit {
    /// Takes up the stance it's waiting to, once what it's playing ends by
    /// game time `now`.
    pub(crate) fn take_due_stance(&mut self, now: f32) {
        if now >= self.playing
            && let Some(due) = self.stance_due.take()
        {
            self.stance = due;
        }
    }
}

impl World {
    /// The states the unit at `u` is in that its stance can turn on: dead,
    /// falling under its parachute, attacking a target of its own other
    /// than by bombardment, and under siege.
    pub fn stance_states(&self, u: usize) -> Vec<&'static str> {
        STATES.into_iter().filter(|s| self.in_state(u, s)).collect()
    }

    /// Whether the unit at `u` is attacking a target of its own, as
    /// [`World::stance_states`] has it.
    pub fn unit_engaged(&self, u: usize) -> bool {
        self.in_state(u, ENGAGED)
    }

    /// Whether the unit at `u` is in `state`, as [`World::stance_states`]
    /// has them. A dead one is in no other but falling, which it is until
    /// it's down: under its parachute, or shot out of the sky.
    fn in_state(&self, u: usize, state: &str) -> bool {
        let unit = &self.units[u];
        // Not one that left the map by unpacking, which is no death.
        let dead = unit.died.is_some();
        let is = |s: &str| state.eq_ignore_ascii_case(s);
        if is(DEAD) {
            return dead;
        }
        if dead {
            return is(FALLING) && unit.in_air();
        }
        let bombarding = self.organizations[unit.organization].task.bombarding;
        let attacking =
            self.units[u].target.is_some() && !bombarding && self.mending_with(u).is_none();
        (is(FALLING) && unit.descent.is_some())
            || (is(ENGAGED) && unit.alive() && attacking)
            || (is(UNDER_SIEGE) && unit.besieged.is_some())
    }

    /// Where `s`'s last shot was aimed as it went off, whatever its orders
    /// since: at the thing, or the spot.
    pub fn shots_at(&self, s: Target) -> Option<[f32; 2]> {
        let shot_at = match s {
            Target::Unit(u) => self.units[u].shot_at,
            Target::Building(b) => self.buildings[b].shot_at,
        };
        Some(self.spot_shot_at(shot_at?))
    }

    /// As [`shots_at`](Self::shots_at), for the last shot of the unit at
    /// `u`'s defender weapons.
    pub fn defender_shots_at(&self, u: usize) -> Option<[f32; 2]> {
        Some(self.spot_shot_at(self.units[u].defender.as_ref()?.shot_at?))
    }

    fn spot_shot_at(&self, shot_at: crate::ShotAt) -> [f32; 2] {
        match shot_at {
            crate::ShotAt::Thing(t) => self.position(t),
            crate::ShotAt::Ground(at) => at,
        }
    }

    /// What the unit at `u` is doing on its own account, as the data's
    /// actor state id for it: going back to its regiment; its part in what
    /// its organization bombards, unpacks, repairs or raises, which reads
    /// moving while it's still on its way there; else moving or resting.
    /// Its organization's other activities aren't its own, and being
    /// engaged takes this one's place ([`World::unit_states`]).
    pub fn unit_activity(&self, u: usize) -> &'static str {
        let unit = &self.units[u];
        if unit.errand == Some(crate::astray::Errand::Rejoin) {
            return "mind_reattaching";
        }
        let organization = &self.organizations[unit.organization];
        let work = match self.mending_with(u) {
            Some(Piece::Building(b)) if self.buildings[b].constructing => Some("mind_building"),
            Some(_) => Some("mind_repairing"),
            None if organization.task.bombarding && self.can_bombard(u) => Some("mind_bombard"),
            None if organization.task.unpack_at.is_some() => Some("mind_unpacking"),
            None => None,
        };
        match work {
            _ if unit.moving() => "mind_moving",
            Some(work) => work,
            None => "mind_resting",
        }
    }

    /// What the unit at `u` is repairing or raising for its organization,
    /// while what it's after is that or part of it.
    fn mending_with(&self, u: usize) -> Option<Piece> {
        let unit = &self.units[u];
        let organization = &self.organizations[unit.organization];
        let piece = organization
            .task
            .mending
            .filter(|_| organization.engaged.is_empty())?;
        let on = match (piece, unit.target?) {
            (Piece::Building(b), Target::Building(t)) => b == t,
            (Piece::Organization(g), Target::Unit(t)) => self.units[t].organization == g,
            _ => false,
        };
        on.then_some(piece)
    }

    /// The health share and states the unit at `u`'s stance is decided by.
    fn stance_heard(&self, u: usize) -> (u32, u8) {
        let share = self.health_share(Target::Unit(u)).unwrap_or(f32::NAN);
        let states = STATES.into_iter().enumerate();
        let mask = states.fold(0, |m, (i, s)| m | (u8::from(self.in_state(u, s)) << i));
        (share.to_bits(), mask)
    }

    /// The stance that applies to the unit at `u` as it is now: the last
    /// of its template's whose health and states it meets.
    fn applying_stance(&self, u: usize) -> Option<Id> {
        let unit = &self.units[u];
        let stances = self.rules.stances.get(&unit.template)?;
        let share = self.health_share(Target::Unit(u))?;
        let applies = |s: &&tgdata::Stance| {
            share <= s.health && s.states.iter().all(|n| self.in_state(u, n.as_str()))
        };
        stances.iter().rfind(applies).map(|s| s.ids.clone())
    }

    /// Decides each living unit's stance afresh whenever its health or
    /// states change, and has one whose change was waiting take it once
    /// the animation it was playing ends. A waiting change isn't taken
    /// back by another decision in the meantime: that one is lost.
    pub(crate) fn keep_stances(&mut self) {
        for u in 0..self.units.len() {
            let unit = &self.units[u];
            // Its death settles its last.
            if unit.died.is_some() || !self.rules.stances.contains_key(&unit.template) {
                continue;
            }
            let now = self.time;
            let heard = self.stance_heard(u);
            let unit = &mut self.units[u];
            unit.take_due_stance(now);
            if unit.stance_heard.replace(heard) == Some(heard) || unit.stance_due.is_some() {
                continue;
            }
            let stance = self.applying_stance(u);
            self.change_stance(u, stance);
        }
    }

    /// Has the unit at `u` take `stance`, at once if it can, else once
    /// the animation it's playing ends.
    fn change_stance(&mut self, u: usize, stance: Option<Id>) {
        let unit = &self.units[u];
        if unit.stance == stance {
            return;
        }
        let now = self.changes_at_once(u, stance.as_ref());
        let unit = &mut self.units[u];
        match now {
            true => unit.stance = stance,
            false => unit.stance_due = Some(stance),
        }
    }

    /// Whether the unit at `u` can change from its stance to `stance` at
    /// once: it has no animations, both are played from the same set,
    /// or what it's playing loops.
    fn changes_at_once(&self, u: usize, stance: Option<&Id>) -> bool {
        let unit = &self.units[u];
        let held = self.animation_set(u, unit.stance.as_ref());
        held.is_none() || self.time >= unit.playing || held == self.animation_set(u, stance)
    }

    /// The index among the unit at `u`'s animation sets of the one it
    /// plays while it holds `stance`: its own for its plain look, else
    /// the look's, else its last. `None` for one without animations.
    fn animation_set(&self, u: usize, stance: Option<&Id>) -> Option<usize> {
        let template = &self.units[u].template;
        let sets = self.rules.animation_sets.get(template)?;
        let look = stance.and_then(|ids| self.stance(template, ids)?.look.as_ref());
        Some(match look {
            None => 0,
            Some(look) => {
                (sets.iter().position(|s| s.look.as_ref() == Some(look))).unwrap_or(sets.len() - 1)
            }
        })
    }

    /// The animations the unit at `u` plays while it holds `stance`.
    pub(crate) fn animations_in(&self, u: usize, stance: Option<&Id>) -> Option<&AnimationSet> {
        let sets = self.rules.animation_sets.get(&self.units[u].template)?;
        sets.get(self.animation_set(u, stance)?)
    }

    /// Has the unit at `u` start playing the animation `ids` once, as it
    /// uses an ability, in the set of the stance it holds.
    pub(crate) fn play_once(&mut self, u: usize, ids: Option<&str>) {
        // A change waiting for the last one to end comes as this starts.
        self.units[u].take_due_stance(self.time);
        let unit = &self.units[u];
        let set = self.animations_in(u, unit.stance.as_ref());
        let length = ids.and_then(|ids| set?.lengths.get(&Id::from(ids)));
        if let Some(&length) = length {
            self.units[u].playing = self.time + (length.max(0.0));
        }
    }

    /// Has each living character standing idle play its idle for a
    /// number of loops drawn at random, then a fidget picked by weight,
    /// then idle again. One moving, playing something once, or between
    /// shots of a fight it's fired in, which it idles to attack through,
    /// doesn't fidget, and starts its loops afresh once it's done.
    pub(crate) fn keep_idling(&mut self) {
        for u in 0..self.units.len() {
            let unit = &self.units[u];
            // The rest of a use is his reload, whatever's become of the fight.
            let in_fight = unit.target.is_some()
                || self.organizations[unit.organization].task.bombarding
                || self.time < unit.used_till;
            if !in_fight {
                self.units[u].fired_in_fight = false;
            }
            let unit = &self.units[u];
            let fighting = unit.fired_in_fight && in_fight;
            if !unit.alive() || unit.moving() || self.time < unit.playing || fighting {
                self.units[u].idle_until = None;
                continue;
            }
            let Some(set) = self.animations_in(u, unit.stance.as_ref()) else {
                continue;
            };
            let ([least, most], idle) = (set.idle_loops, set.idle);
            let total: f32 = set.fidgets.iter().map(|(_, w)| w.max(0.0)).sum();
            if total <= 0.0 {
                continue;
            }
            match unit.idle_until {
                None => {
                    let more = most.saturating_sub(least);
                    let loops =
                        least + crate::pick_index(self.chance(), more as usize).unwrap_or(0) as u32;
                    let seconds = loops as f32 * idle;
                    self.units[u].idle_until = Some(self.time + seconds);
                }
                Some(until) if self.time >= until => {
                    let chance = self.chance();
                    let unit = &self.units[u];
                    let set = self
                        .animations_in(u, unit.stance.as_ref())
                        .expect("looked at above");
                    let picked = crate::pick_weighted(&set.fidgets, |&(_, w)| w, chance)
                        .map(|(ids, _)| ids.clone())
                        .expect("it has fidgets");
                    self.play_once(u, Some(picked.as_str()));
                    let unit = &mut self.units[u];
                    unit.fidget = Some((self.time, picked));
                    unit.idle_until = None;
                }
                Some(_) => {}
            }
        }
    }

    /// The ids of the animation the unit at `u` idles with instead of its
    /// idle, for the weapon it last fired in the fight it's in
    /// ([stances](../../../docs/spec/stances.toml#attack-idle)).
    pub fn attack_idle(&self, u: usize) -> Option<&str> {
        let unit = &self.units[u];
        let (_, w) = unit.shot.filter(|_| unit.fired_in_fight)?;
        let weapon = unit.fighter.as_ref()?.weapons.get(w)?;
        weapon.idle_animation.as_deref()
    }

    /// The stance the unit at `u` dies into, and whether it changes to
    /// it at once; any change it was waiting on is forgotten.
    pub(crate) fn dying_stance(&mut self, u: usize) -> (Option<Id>, bool) {
        self.units[u].stance_due = None;
        let into = self.applying_stance(u);
        let now = self.changes_at_once(u, into.as_ref());
        (into, now)
    }

    /// The look the unit at `u` is drawn with, by its `[Aspect]`'s ids:
    /// its stance's; `None` for its plain look.
    pub fn stance_look(&self, u: usize) -> Option<&Id> {
        let unit = &self.units[u];
        self.stance(&unit.template, unit.stance.as_ref()?)?
            .look
            .as_ref()
    }

    /// The stance of `template` that goes by `ids`.
    fn stance(&self, template: &Id, ids: &Id) -> Option<&tgdata::Stance> {
        let stances = self.rules.stances.get(template)?;
        stances.iter().find(|s| &s.ids == ids)
    }

    /// The property the unit at `u`'s stance gives it, if it holds one that
    /// gives one it has what it needs for.
    pub fn stance_property(&self, u: usize) -> Option<&Id> {
        let unit = &self.units[u];
        let stance = self.stance(&unit.template, unit.stance.as_ref()?)?;
        let property = stance.property.as_ref()?;
        let needs = self.rules.combat_effects.get(property).map(|e| &e.requires);
        (needs.is_none_or(|n| self.qualifies(&unit.template, n))).then_some(property)
    }
}

#[cfg(test)]
mod tests {
    use crate::Target;
    use crate::testing::*;

    use tgdata::{AnimationSet, CombatEffect, Death, Id, Stance};

    /// A soldier of player 1's that kneels while fighting back under fire,
    /// and goes prone at half health or less, slowed as AA's are. Its
    /// shot takes a second standing; kneeling, half that. It dies in
    /// one of two ways standing, by fire or anything, and in one way
    /// kneeling, by anything but fire.
    fn kneeling() -> crate::World {
        let mut w = battle(
            &[1, 2],
            vec![soldier(Vec::new()), soldier(Vec::new())],
            at_war(),
        );
        let stance = |ids: &str, health, property: &str| Stance {
            ids: ids.into(),
            health,
            states: vec!["mind_engaged".into(), "under_siege".into()],
            property: Some(property.into()),
            look: Some(ids.into()),
        };
        let template = w.units[0].template.clone();
        (w.rules.stances).insert(
            template.clone(),
            vec![
                stance("kneel", 1.0, "infantry_kneel"),
                stance("prone", 0.5, "infantry_prone"),
            ],
        );
        for (p, speed) in [("infantry_kneel", -0.2), ("infantry_prone", -0.6)] {
            let effect = CombatEffect {
                speed,
                ..CombatEffect::default()
            };
            w.rules.combat_effects.insert(Id::from(p), effect);
        }
        w.rules.damage_filters.insert("fire".into(), 3);
        let death = |ids: &str, filter, length| Death {
            ids: ids.into(),
            filter,
            threshold: 0.0,
            weight: 1.0,
            length,
        };
        let set = |look: Option<&str>, attack: f32, deaths| AnimationSet {
            look: look.map(Id::from),
            deaths,
            lengths: [(Id::from("attack1"), attack)].into(),
            ..AnimationSet::default()
        };
        let sets = vec![
            set(
                None,
                1.0,
                vec![
                    death("burn", 3, 3.0),
                    death("die1", 0, 1.0),
                    death("die9", 0, 1.0),
                ],
            ),
            set(Some("kneel"), 0.5, vec![death("die9", 0, 2.0)]),
        ];
        w.rules.animation_sets.insert(template, sets);
        w
    }

    #[test]
    fn a_stances_property_counts_toward_what_an_ability_requires() {
        let mut w = kneeling();
        let mut grenade = rifle(12.0, 30.0);
        grenade.choice.requires = vec![Id::from("infantry_kneel")];
        assert!(!w.has(0, &grenade));
        w.units[0].stance = Some(Id::from("kneel"));
        assert!(w.has(0, &grenade));
    }

    /// Has the soldier at 0 fire on the one at 1 and be fired on.
    fn under_fire(w: &mut crate::World) {
        w.units[0].target = Some(Target::Unit(1));
        w.units[0].besieged = Some(w.time + 7.0);
    }

    fn shoot(w: &mut crate::World) {
        w.play_once(0, Some("attack1"));
    }

    fn speed(w: &crate::World) -> f32 {
        w.boost(0).speed
    }

    #[test]
    fn infantry_kneel_only_while_fighting_back_under_fire_and_go_prone_when_hurt() {
        let mut w = kneeling();
        let held = |w: &mut crate::World| {
            w.keep_stances();
            w.stance_property(0).cloned()
        };
        assert_eq!(held(&mut w), None);
        // Firing without being hit, or hit without firing, it stands.
        w.units[0].target = Some(Target::Unit(1));
        assert_eq!(held(&mut w), None);
        w.units[0].target = None;
        w.units[0].besieged = Some(w.time + 7.0);
        assert_eq!(held(&mut w), None);
        w.units[0].target = Some(Target::Unit(1));
        assert_eq!(held(&mut w), Some(Id::from("infantry_kneel")));
        assert_eq!(w.stance_look(0), Some(&Id::from("kneel")));
        assert!((speed(&w) + 0.2).abs() < 1e-6);
        w.units[0].health = 0.5 * w.max_health(0);
        assert_eq!(held(&mut w), Some(Id::from("infantry_prone")));
        assert!((speed(&w) + 0.6).abs() < 1e-6);
        // Bombarding is no fight of its own.
        w.organizations[0].task.bombarding = true;
        assert_eq!(held(&mut w), None);
    }

    #[test]
    fn a_man_mid_shot_finishes_it_in_his_old_stance() {
        let mut w = kneeling();
        shoot(&mut w);
        under_fire(&mut w);
        w.keep_stances();
        w.time += 1.0 - crate::TICK;
        w.keep_stances();
        assert_eq!(w.units[0].stance, None);
        assert_eq!(speed(&w), 0.0);
        w.time += crate::TICK;
        w.keep_stances();
        assert_eq!(w.units[0].stance, Some(Id::from("kneel")));
        // Kneeling, his shot is the kneeling one's.
        shoot(&mut w);
        assert_eq!(w.units[0].playing, w.time + 0.5);
    }

    #[test]
    fn a_waiting_change_comes_as_the_next_shot_starts() {
        let mut w = kneeling();
        shoot(&mut w);
        under_fire(&mut w);
        w.keep_stances();
        // Firing again the moment the last shot ends, as the fight runs
        // before stances are looked at.
        w.time += 1.0;
        shoot(&mut w);
        assert_eq!(w.units[0].stance, Some(Id::from("kneel")));
        assert_eq!(w.units[0].playing, w.time + 0.5);
    }

    #[test]
    fn idle_men_fidget_after_their_idle_loops_and_change_stance_once_its_over() {
        let mut w = kneeling();
        for set in w.rules.animation_sets.values_mut().flatten() {
            set.idle = 1.5;
            set.idle_loops = [2, 3];
            set.fidgets = vec![("scratch".into(), 1.0)];
            set.lengths.insert("scratch".into(), 4.0);
        }
        // Two loops of a second and a half, then the fidget.
        w.keep_idling();
        w.time += 3.0 - crate::TICK;
        w.keep_idling();
        assert_eq!(w.units[0].fidget, None);
        w.time += crate::TICK;
        w.keep_idling();
        let scratched = w.time;
        assert_eq!(w.units[0].fidget, Some((scratched, Id::from("scratch"))));
        assert_eq!(w.units[0].playing, scratched + 4.0);
        // Drawn into a fight, he scratches on standing.
        under_fire(&mut w);
        w.keep_stances();
        assert_eq!(w.units[0].stance, None);
        w.time += 4.0;
        w.keep_stances();
        assert_eq!(w.units[0].stance, Some(Id::from("kneel")));
        // Once he's fired, he idles to attack and never fidgets.
        w.units[0].fired_in_fight = true;
        w.time += 60.0;
        w.keep_idling();
        w.keep_idling();
        assert_eq!(w.units[0].fidget.as_ref().map(|f| f.0), Some(scratched));
    }

    #[test]
    fn a_man_idles_to_attack_from_his_shot_till_his_fight_and_reload_are_over() {
        let mut w = kneeling();
        let mut gun = rifle(12.0, 30.0);
        gun.idle_animation = Some("idleattack".into());
        w.units[0].fighter.as_mut().unwrap().weapons = vec![gun];
        // Engaged, but yet to fire.
        w.units[0].target = Some(Target::Unit(1));
        w.keep_idling();
        assert_eq!(w.attack_idle(0), None);
        w.units[0].shot = Some((w.time, 0));
        w.units[0].fired_in_fight = true;
        w.units[0].used_till = w.time + 2.0;
        w.keep_idling();
        assert_eq!(w.attack_idle(0), Some("idleattack"));
        // His target's gone, but he's still reloading.
        w.units[0].target = None;
        w.time += 1.0;
        w.keep_idling();
        assert_eq!(w.attack_idle(0), Some("idleattack"));
        w.time += 1.0;
        w.keep_idling();
        assert_eq!(w.attack_idle(0), None);
    }

    #[test]
    fn setting_off_ends_what_he_plays_and_takes_a_waiting_change() {
        let mut w = kneeling();
        shoot(&mut w);
        under_fire(&mut w);
        w.keep_stances();
        assert_eq!(w.units[0].stance, None);
        // Ordered off, he's still playing his shot till his first step.
        let [x, y] = w.units[0].position;
        w.units[0].take(vec![[x + 10.0, y]], false);
        assert!(!w.units[0].walking());
        let step = w.units[0].drive((2.0, 2.0), 0.1, crate::TICK, |_, _, _| None);
        assert!(step.is_ok());
        assert!(w.units[0].walking());
        assert_eq!(w.units[0].stance, Some(Id::from("kneel")));
        assert!(w.units[0].playing <= w.time);
        // Stopped, he idles afresh.
        w.units[0].halt();
        assert!(!w.units[0].walking());
    }

    #[test]
    fn a_waiting_change_isnt_taken_back() {
        let mut w = kneeling();
        shoot(&mut w);
        under_fire(&mut w);
        w.keep_stances();
        // The fight's over before his shot is.
        w.units[0].target = None;
        w.units[0].besieged = None;
        w.keep_stances();
        w.time += 1.0;
        w.keep_stances();
        assert_eq!(w.units[0].stance, Some(Id::from("kneel")));
        // Till his stance is next decided.
        w.units[0].health *= 0.9;
        w.keep_stances();
        assert_eq!(w.units[0].stance, None);
    }

    #[test]
    fn a_change_within_one_animation_set_waits_for_nothing() {
        let mut w = kneeling();
        for s in w.rules.stances.values_mut().flatten() {
            s.look = Some("kneel".into());
        }
        under_fire(&mut w);
        w.keep_stances();
        shoot(&mut w);
        w.units[0].health = 0.5 * w.max_health(0);
        w.keep_stances();
        assert_eq!(w.units[0].stance, Some(Id::from("prone")));
    }

    /// The soldier at 0 dies of `filter` damage, kneeling, mid-shot or
    /// not.
    fn dies_kneeling(mut w: crate::World, mid_shot: bool, filter: i32) -> crate::World {
        under_fire(&mut w);
        w.keep_stances();
        if mid_shot {
            shoot(&mut w);
        }
        hit_by(&mut w, 0, 1);
        w.units[0].struck.as_mut().unwrap().filter = filter;
        w.units[0].health = 0.0;
        w.units[0].die(w.time);
        w.pick_death(0);
        w
    }

    #[test]
    fn a_man_dying_between_shots_stands_and_dies_as_one_standing() {
        let w = dies_kneeling(kneeling(), false, 3);
        assert_eq!(w.units[0].stance, None);
        assert_eq!(w.units[0].death, Some(Id::from("burn")));
        assert_eq!(w.units[0].dying, 3.0);
    }

    #[test]
    fn a_man_dying_mid_shot_dies_as_one_kneeling_and_stands_as_it_starts() {
        let w = dies_kneeling(kneeling(), true, 0);
        assert_eq!(w.units[0].stance, None);
        // The standing one of that name plays, for the kneeling one's time.
        assert_eq!(w.units[0].death, Some(Id::from("die9")));
        assert_eq!(w.units[0].dying, 2.0);
        // With no namesake, the standing set's first.
        let mut w = kneeling();
        let sets = w.rules.animation_sets.values_mut().next().unwrap();
        sets[1].deaths[0].ids = "die4".into();
        let w = dies_kneeling(w, true, 0);
        assert_eq!(w.units[0].death, Some(Id::from("burn")));
    }

    #[test]
    fn a_man_with_no_kneeling_death_to_fit_stays_kneeling() {
        let w = dies_kneeling(kneeling(), true, 3);
        assert_eq!(w.units[0].stance, Some(Id::from("kneel")));
        assert_eq!((w.units[0].death.clone(), w.units[0].dying), (None, 0.0));
    }
}
