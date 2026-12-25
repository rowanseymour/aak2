//! How the match comes out for each side: what defeats one, what wins it,
//! and how either settles the rest.

use std::collections::BTreeSet;

use crate::{Command, Notice, Outcome, State, World};

/// Game seconds played before sides are first judged, which gives them
/// time to be given what they start with.
const GRACE: f32 = 1.0;

/// Where a side stands in the match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fate {
    pub outcome: Outcome,
    /// Whether having nothing left that keeps it in the match defeats it,
    /// which a map can turn off to decide the side's outcome itself.
    pub default_defeat: bool,
    /// Whether it won by the share of the map's cities its team held.
    pub by_cities: bool,
    /// Whether it resigned, which leaves nobody playing it and has its
    /// things go.
    pub resigned: bool,
    /// Whether whoever plays it has voted for its team to resign.
    pub resigning: bool,
}

impl World {
    /// How the match has come out for a side; still playing for one the
    /// match doesn't have.
    pub fn outcome(&self, player: u32) -> Outcome {
        self.fates
            .get(&player)
            .map_or(Outcome::Playing, |f| f.outcome)
    }

    /// Has a side win the match, as a map's triggers can; nothing for one
    /// whose outcome is decided.
    pub fn win(&mut self, player: u32) {
        self.decide_spreading(player, true);
    }

    /// Has a side lose the match, as a map's triggers can; nothing for one
    /// whose outcome is decided.
    pub fn lose(&mut self, player: u32) {
        self.decide_spreading(player, false);
    }

    /// Whether a side has resigned.
    pub fn resigned(&self, player: u32) -> bool {
        self.fates.get(&player).is_some_and(|f| f.resigned)
    }

    /// Whether a person plays a side: one named after them that hasn't
    /// resigned.
    pub fn held(&self, player: u32) -> bool {
        self.sides.names.contains_key(&player) && !self.resigned(player)
    }

    /// Whether every side still playing against `player`, not on its team,
    /// is a computer player's, as for a host to abort the match
    /// ([outcome#end-mission]); also where none is left.
    ///
    /// [outcome#end-mission]: ../../../docs/spec/outcome.toml
    pub fn only_computers_against(&self, player: u32) -> bool {
        let against = (self.contenders().into_iter()).filter(|&p| !self.team_mates(p, player));
        let left = against.filter(|&p| self.outcome(p) == Outcome::Playing);
        left.into_iter().all(|p| !self.held(p))
    }

    /// Has a new computer player going by `name`, playing by the profile
    /// called `by`, take over side `player` from whoever played it, as
    /// when they leave; nothing for a side the match doesn't have.
    pub fn take_over(&mut self, player: u32, name: String, by: String) {
        if self.sides.player(player).is_none() {
            return;
        }
        self.sides.names.remove(&player);
        self.sides.computers.insert(player, name.clone());
        self.notices.push(Notice::TakenOver {
            player,
            computer: name,
            by,
        });
        // The side had a vote the rest of its team may have been waiting
        // on.
        if let Some(team) = self.shared_team(player) {
            self.settle_resigning(team);
        }
    }

    /// Has the person playing a side resign it while the match goes on:
    /// at once if it stands alone, or else as their vote for its team to,
    /// which it does once everyone playing one of its sides has voted.
    pub fn resign(&mut self, player: u32) {
        let voted = self.fates.get(&player).map(|f| f.resigning);
        if self.over || !self.held(player) || voted.is_none_or(|v| v) {
            return;
        }
        let Some(team) = self.shared_team(player) else {
            self.notices.push(Notice::Resigned { player });
            self.concede(player);
            return;
        };
        self.fates.get_mut(&player).expect("voted").resigning = true;
        if !self.settle_resigning(team) {
            self.notices.push(Notice::ResignVote { player, team });
        }
    }

    /// Has the team at this index into [`Sides::teams`] resign if everyone
    /// playing one of its sides has voted to, as votes stand for the rest
    /// of the match. Whether it did.
    fn settle_resigning(&mut self, team: usize) -> bool {
        let members = self.team_members(team);
        let held: Vec<u32> = members.map(|p| p.id).filter(|&p| self.held(p)).collect();
        let voted = |p: &u32| self.fates.get(p).is_some_and(|f| f.resigning);
        if self.over || held.is_empty() || !held.iter().all(voted) {
            return false;
        }
        self.notices.push(Notice::TeamResigned { team });
        for player in held {
            self.concede(player);
        }
        true
    }

    /// Takes a side from whoever plays it, losing it the match.
    fn concede(&mut self, player: u32) {
        if let Some(fate) = self.fates.get_mut(&player) {
            fate.resigned = true;
        }
        self.decide_spreading(player, false);
    }

    /// Has what resigned sides still have go: each organization disbanded
    /// once it can be, as it looks every so often, and each building sold
    /// once it can be, looked at once a second. What can be neither stays
    /// ([outcome#resigned-things-disband]).
    ///
    /// [outcome#resigned-things-disband]: ../../../docs/spec/outcome.toml
    pub(crate) fn clear_out_resigned(&mut self) {
        if !self.fates.values().any(|f| f.resigned) {
            return;
        }
        for r in 0..self.organizations.len() {
            if !self.resigned(self.organizations[r].owner) {
                continue;
            }
            let every = match self.doing_nothing(r) {
                true => 2.0 * crate::BEAT,
                false => crate::BEAT,
            };
            if !crate::staggered(self.time, self.step(), r, every) || !self.goes_resigned(r) {
                continue;
            }
            match self.ferrying(r) {
                true => self.order_boat(r, &Command::Disband { organization: r }),
                false => self.disband(r),
            }
        }
        if !crate::staggered(self.time, self.step(), 0, crate::BEAT) {
            return;
        }
        for b in 0..self.buildings.len() {
            let owner = self.buildings[b].owner;
            if self.resigned(owner) && self.may_sell(owner, b).is_ok() {
                self.sell(b);
            }
        }
    }

    /// Whether nothing about the organization at `r`, its side having
    /// resigned, keeps it from disbanding, whether or not a player could
    /// order it to. A ship's boat stays while its ship does
    /// ([deliveries#delivery-side-resigns]).
    ///
    /// [deliveries#delivery-side-resigns]: ../../../docs/spec/deliveries.toml
    fn goes_resigned(&self, r: usize) -> bool {
        if self.unpacked_hq(r).is_some() {
            return self.may_disband(self.organizations[r].owner, r).is_ok();
        }
        let boat = self.ferrying(r) && !self.destroyed(r);
        (boat && !self.has_ship(r) || self.orderable(r))
            && !self.organizations[r].routing()
            && self.disposable(r)
    }

    /// Sets whether having nothing left defeats a side.
    pub fn set_default_defeat(&mut self, player: u32, on: bool) {
        if let Some(fate) = self.fates.get_mut(&player) {
            fate.default_defeat = on;
        }
    }

    /// Whether a side has nothing that keeps it in the match, whatever
    /// its outcome and whether or not that defeats it.
    pub fn has_nothing_left(&self, player: u32) -> bool {
        !self.kept_in(player, &self.sustained())
    }

    /// Defeats the sides with nothing left and has those holding enough
    /// cities win, one after another in side order, each seeing what the
    /// earlier ones left: of the last two sides losing everything on one
    /// tick, the earlier is defeated and the later wins.
    pub(crate) fn settle_outcomes(&mut self) {
        // Once it's over every outcome is decided, for good.
        if self.over || self.time < GRACE {
            return;
        }
        let ids = self.contenders();
        let sustained = self.sustained();
        for &player in &ids {
            if self.over {
                break;
            }
            let Some(&fate) = self.fates.get(&player) else {
                continue;
            };
            let playing = fate.outcome == Outcome::Playing;
            if playing && fate.default_defeat && !self.kept_in(player, &sustained) {
                self.lose(player);
            }
        }
        let ratio = self.rules.city_victory_ratio as usize;
        let centres = (self.buildings.iter()).filter(|b| b.zone.is_some() && !b.gone());
        let cities: Vec<u32> = centres.map(|b| b.owner).collect();
        if ratio == 0 || cities.is_empty() {
            return;
        }
        for &player in &ids {
            if self.outcome(player) != Outcome::Playing {
                continue;
            }
            // Its team's count however the team's sides have fared, and
            // whether or not teams win together.
            let held = cities.iter().filter(|&&o| self.team_mates(o, player));
            let held = held.count();
            if held * 100 < ratio * cities.len() {
                continue;
            }
            self.notices.push(Notice::CitiesHeld {
                player,
                cities: held,
            });
            for &mate in &ids {
                let mates = self.team_mates(mate, player);
                if let Some(fate) = self.fates.get_mut(&mate).filter(|_| mates) {
                    fate.by_cities = true;
                }
            }
            self.win(player);
        }
    }

    /// The sides that own something that keeps a side in the match: a
    /// organization, or a building, holding or settlement of a
    /// [sustaining](crate::Rules::sustaining) template.
    fn sustained(&self) -> BTreeSet<u32> {
        let sustaining = &self.rules.sustaining;
        let organizations = (self.remaining_organizations())
            .filter(|&r| !self.lone(r) || sustaining.contains(&self.organizations[r].template))
            .map(|r| self.organizations[r].owner);
        let buildings = (self.buildings.iter())
            .filter(|b| {
                b.state == State::Standing && !b.constructing && sustaining.contains(&b.template)
            })
            .map(|b| b.owner);
        // What's neither is never lost, so keeps its side in for good.
        let held = (self.holdings.iter())
            .filter(|(_, template)| sustaining.contains(template))
            .map(|&(owner, _)| owner);
        let standing = |id| self.buildings.iter().any(|b| b.id == id && !b.gone());
        let settled = (self.settlements.iter())
            .filter(|s| sustaining.contains(&s.template) && standing(s.centre))
            .map(|s| s.owner);
        organizations
            .chain(buildings)
            .chain(held)
            .chain(settled)
            .collect()
    }

    /// Whether a side is kept in the match by what the `sustained` sides
    /// own: its own things, or where teams win together its team-mates',
    /// so that no side of a team falls before the rest.
    fn kept_in(&self, player: u32, sustained: &BTreeSet<u32>) -> bool {
        let shared = self.rules.team_victory;
        (sustained.iter()).any(|&s| s == player || shared && self.team_mates(s, player))
    }

    /// The players on `team`.
    fn team_members(&self, team: usize) -> impl Iterator<Item = &tgmap::Player> + '_ {
        (self.sides.players.iter()).filter(move |p| p.team == Some(team))
    }

    /// Whether a side is one of the match's and not an independent one,
    /// which take no part in its outcome but through triggers.
    pub(crate) fn contends(&self, player: u32) -> bool {
        self.sides.player(player).is_some_and(|p| !p.independent)
    }

    /// The sides that [contend](Self::contends), in side order.
    fn contenders(&self) -> Vec<u32> {
        tgmap::sides(&self.sides.players).map(|p| p.id).collect()
    }

    fn team(&self, player: u32) -> Option<usize> {
        self.sides.player(player)?.team
    }

    /// Whether two sides are one, or on one team. How they stand toward
    /// each other doesn't come into a match's outcome.
    fn team_mates(&self, a: u32, b: u32) -> bool {
        a == b || self.team(a).is_some() && self.team(a) == self.team(b)
    }

    /// The team a side wins and loses with: its own, where teams win
    /// together and it has others on it. A side without one stands alone.
    fn shared_team(&self, player: u32) -> Option<usize> {
        let team = self.team(player).filter(|_| self.rules.team_victory)?;
        let members = self.team_members(team);
        (members.count() > 1).then_some(team)
    }

    /// As [`World::decide`], then settling what it means for the rest. An
    /// independent side's outcome is nobody else's.
    fn decide_spreading(&mut self, player: u32, won: bool) {
        if !self.decide(player, won) || !self.contends(player) {
            return;
        }
        match won {
            true => self.spread_win(player),
            false => self.spread_loss(player),
        }
    }

    /// Decides the outcome of a side still playing, telling of it if the
    /// side stands alone. Returns whether it was still playing.
    fn decide(&mut self, player: u32, won: bool) -> bool {
        let Some(fate) = self.fates.get_mut(&player) else {
            return false;
        };
        if fate.outcome != Outcome::Playing {
            return false;
        }
        fate.outcome = if won { Outcome::Won } else { Outcome::Lost };
        let resigned = fate.resigned;
        if self.shared_team(player).is_none() {
            match won {
                true => self.notices.push(Notice::Victorious { player }),
                // Those who lose to another's win aren't told of one by
                // one, nor is one that resigned told of again.
                false if !self.over && !resigned => self.notices.push(Notice::Defeated { player }),
                false => {}
            }
        }
        true
    }

    /// Ends the match on a side's win: its team wins with it where teams
    /// win together, and everyone else but the independent sides loses.
    fn spread_win(&mut self, player: u32) {
        self.over = true;
        let team = self.shared_team(player);
        if let Some(team) = team {
            self.notices.push(Notice::TeamVictorious { team });
        }
        for other in self.contenders() {
            let with = team.is_some() && self.team(other) == team;
            self.decide(other, with);
        }
    }

    /// Ends the match on a side's loss if that leaves nobody, one side or
    /// the sides of one team, who then win whether or not teams win
    /// together. Otherwise the match goes on. Independent sides don't
    /// count.
    fn spread_loss(&mut self, player: u32) {
        let ids = self.contenders().into_iter();
        let left: Vec<u32> = ids.filter(|&p| self.outcome(p) != Outcome::Lost).collect();
        if left.iter().any(|&p| !self.team_mates(p, left[0])) {
            let Some(team) = self.shared_team(player) else {
                return;
            };
            let defeated = !self.resigned(player)
                && (self.team_members(team)).all(|p| self.outcome(p.id) == Outcome::Lost);
            if defeated {
                self.notices.push(Notice::TeamDefeated { team });
            }
            return;
        }
        if let Some(&first) = left.first() {
            self.decide(first, true);
            if let Some(team) = self.shared_team(first) {
                self.notices.push(Notice::TeamVictorious { team });
            }
            for &mate in &left[1..] {
                self.decide(mate, true);
            }
        }
        self.over = true;
    }
}

crate::hash::digest!(Fate {
    outcome,
    default_defeat,
    by_cities,
    resigned,
    resigning
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;
    use crate::{Command, Player, Sides};
    use Outcome::*;
    use tgdata::Id;
    use tgmap::{Domain, Pathing};

    /// A team with nothing set about it but its id.
    fn team(id: u32) -> crate::Team {
        crate::Team {
            id,
            name: format!("team_{id}"),
            relations: Vec::new(),
            team_relations: Vec::new(),
        }
    }

    /// Sides 1 and 2 on one team and 3 and 4 on another, each with a
    /// company, and an independent 9 with nothing, which takes no part.
    fn teams() -> World {
        let side = |id, team| player(id, team, &[], &[]);
        let sides = Sides {
            players: vec![
                side(1, Some(0)),
                side(2, Some(0)),
                side(3, Some(1)),
                side(4, Some(1)),
                side(9, None),
            ],
            teams: vec![team(10), team(11)],
            ..Default::default()
        };
        let mut w = World::from_organizations(sides, land(), &[]);
        for owner in 1..=4 {
            company(&mut w, owner);
        }
        w
    }

    /// Sides 1, 2 and 3, each alone and with a company.
    fn free_for_all() -> World {
        let players = (1..=3).map(|id| {
            let mut p = player(id, None, &[], &[]);
            p.independent = false;
            p
        });
        let sides = Sides {
            players: players.collect(),
            teams: Vec::new(),
            ..Default::default()
        };
        let mut w = World::from_organizations(sides, land(), &[]);
        for owner in 1..=3 {
            company(&mut w, owner);
        }
        w
    }

    fn land() -> Pathing {
        Pathing::uniform(40, Domain::Land)
    }

    fn outcomes(w: &World) -> Vec<Outcome> {
        let ids = w.sides.players.iter().map(|p| p.id);
        ids.map(|p| w.outcome(p)).collect()
    }

    /// Kills every organization of `owner`.
    fn rout(w: &mut World, owner: u32) {
        for r in 0..w.organizations.len() {
            if w.organizations[r].owner == owner {
                w.destroy(r);
            }
        }
    }

    fn told(w: &mut World) -> Vec<Notice> {
        let judged = |n: &Notice| {
            matches!(
                n,
                Notice::Defeated { .. }
                    | Notice::Victorious { .. }
                    | Notice::TeamDefeated { .. }
                    | Notice::TeamVictorious { .. }
                    | Notice::CitiesHeld { .. }
                    | Notice::Resigned { .. }
                    | Notice::ResignVote { .. }
                    | Notice::TeamResigned { .. }
            )
        };
        w.take_notices().into_iter().filter(judged).collect()
    }

    /// Has people play `sides`, named after them.
    fn played(w: &mut World, sides: &[u32]) {
        for &side in sides {
            w.sides.names.insert(side, format!("Person {side}"));
        }
    }

    #[test]
    fn a_side_faces_only_computers_once_no_person_plays_against_it() {
        let mut w = teams();
        played(&mut w, &[1, 2, 3]);
        // A person on its own team doesn't count, one against it does.
        assert!(!w.only_computers_against(1));
        assert!(!w.only_computers_against(3));
        // Nor one who's left and been taken over, or who's lost.
        w.take_over(3, "Person 3 AI".into(), "Kesselring AI".into());
        assert!(w.only_computers_against(1));
        played(&mut w, &[4]);
        assert!(!w.only_computers_against(1));
        w.lose(4);
        assert!(w.only_computers_against(1));
    }

    #[test]
    fn a_side_alone_resigns_at_once_and_is_not_told_defeated() {
        let mut w = free_for_all();
        played(&mut w, &[1, 2]);
        run(&mut w, 2.0);
        w.resign(1);
        assert_eq!(outcomes(&w), [Lost, Playing, Playing]);
        assert!(w.resigned(1) && !w.held(1));
        assert_eq!(told(&mut w), [Notice::Resigned { player: 1 }]);
        // Nothing for a side nobody plays, one resigned already, or once
        // the match is over.
        w.resign(3);
        w.resign(1);
        assert_eq!(told(&mut w), []);
        w.resign(2);
        assert!(w.over);
        assert_eq!(outcomes(&w), [Lost, Lost, Won]);
        let events = [
            Notice::Resigned { player: 2 },
            Notice::Victorious { player: 3 },
        ];
        assert_eq!(told(&mut w), events);
    }

    #[test]
    fn a_team_resigns_once_everyone_playing_it_has_voted() {
        let mut w = teams();
        // A side of its own keeps the match going once a team is out.
        w.sides.players[4].independent = false;
        company(&mut w, 9);
        played(&mut w, &[1, 2, 3]);
        w.resign(1);
        assert_eq!(outcomes(&w)[..2], [Playing, Playing]);
        let vote = Notice::ResignVote { player: 1, team: 0 };
        assert_eq!(told(&mut w), [vote]);
        // A vote stands, once.
        w.resign(1);
        assert_eq!(told(&mut w), []);
        w.resign(2);
        assert_eq!(outcomes(&w)[..2], [Lost, Lost]);
        assert!(w.resigned(1) && w.resigned(2));
        assert_eq!(told(&mut w), [Notice::TeamResigned { team: 0 }]);
        assert!(!w.over);
        // A side nobody plays has no vote, and doesn't resign with the
        // team.
        w.resign(3);
        assert_eq!(outcomes(&w), [Lost, Lost, Lost, Playing, Playing]);
        assert!(!w.resigned(4));
        assert_eq!(told(&mut w), [Notice::TeamResigned { team: 1 }]);
    }

    #[test]
    fn a_side_taken_over_by_a_computer_player_has_no_vote_to_resign() {
        let mut w = teams();
        played(&mut w, &[1, 2]);
        w.take_over(2, "Person 2 AI".into(), "Kesselring AI".into());
        assert!(!w.held(2));
        assert_eq!(w.sides.computers, [(2, "Person 2 AI".to_string())].into());
        let taken_over = Notice::TakenOver {
            player: 2,
            computer: "Person 2 AI".into(),
            by: "Kesselring AI".into(),
        };
        assert_eq!(w.take_notices(), [taken_over]);
        // A side the match doesn't have isn't taken over.
        w.take_over(7, "Nobody AI".into(), "Kesselring AI".into());
        assert_eq!(w.take_notices(), []);
        w.resign(1);
        assert_eq!(outcomes(&w)[..2], [Lost, Playing]);
        assert_eq!(told(&mut w), [Notice::TeamResigned { team: 0 }]);
    }

    #[test]
    fn a_team_waiting_only_on_a_side_taken_over_resigns_then() {
        let mut w = teams();
        played(&mut w, &[1, 2]);
        w.resign(1);
        assert_eq!(told(&mut w), [Notice::ResignVote { player: 1, team: 0 }]);
        w.take_over(2, "Person 2 AI".into(), "Kesselring AI".into());
        assert_eq!(outcomes(&w)[..2], [Lost, Playing]);
        assert_eq!(told(&mut w), [Notice::TeamResigned { team: 0 }]);
    }

    #[test]
    fn without_team_victory_a_side_on_a_team_resigns_alone() {
        let mut w = teams();
        w.rules.team_victory = false;
        played(&mut w, &[1, 2]);
        w.resign(1);
        assert_eq!(outcomes(&w)[..2], [Lost, Playing]);
        assert_eq!(told(&mut w), [Notice::Resigned { player: 1 }]);
    }

    #[test]
    fn a_resigned_side_takes_no_orders_and_its_things_go() {
        let mut w = free_for_all();
        let unsold = tgmap::Building {
            template: Id::from("bunker"),
            ..building(51, 1, [40.0, 20.0])
        };
        w = with_buildings(w, &[building(50, 1, [20.0, 20.0]), unsold]);
        w.rules.sellable.insert(Id::from("house"));
        played(&mut w, &[1]);
        run(&mut w, 2.0);
        w.tick();
        w.resign(1);
        let stop = Command::Stop { organization: 0 };
        assert_eq!(w.check(1, &stop), Err(crate::Refused::NotYours));
        assert_eq!(w.apply(1, stop), Err(crate::Refused::NotYours));
        // The building goes on the next whole second, and the company,
        // idle, at its next look.
        run(&mut w, 0.5);
        assert!(!w.destroyed(0));
        assert_eq!(w.buildings[0].state, State::Standing);
        run(&mut w, 1.0);
        assert!(matches!(w.buildings[0].state, State::Sold(_)));
        run(&mut w, 1.0);
        assert!(w.destroyed(0));
        assert_eq!(w.buildings[1].state, State::Standing);
    }

    #[test]
    fn a_resigned_sides_uncommanded_things_go_too_but_not_one_routing() {
        // `outcome#resigned-things-disband`
        let mut w = free_for_all();
        company(&mut w, 1);
        w.organizations[0].uncommanded = true;
        let routing = w.organizations.len() - 1;
        w.organizations[routing].mind = crate::Mind::Routing {
            to: None,
            until: f32::INFINITY,
            retry: f32::INFINITY,
        };
        played(&mut w, &[1]);
        run(&mut w, 2.0);
        w.resign(1);
        run(&mut w, 2.5);
        assert!(w.destroyed(0));
        assert!(!w.destroyed(routing));
        w.organizations[routing].mind = crate::Mind::Steady;
        run(&mut w, 2.5);
        assert!(w.destroyed(routing));
    }

    #[test]
    fn nobody_is_judged_in_the_first_second() {
        let mut w = free_for_all();
        rout(&mut w, 3);
        run(&mut w, 1.0 - crate::TICK);
        assert_eq!(outcomes(&w), [Playing; 3]);
        w.tick();
        assert_eq!(outcomes(&w), [Playing, Playing, Lost]);
        assert!(!w.over);
        assert_eq!(told(&mut w), [Notice::Defeated { player: 3 }]);
    }

    #[test]
    fn the_last_side_standing_wins_and_the_match_is_over() {
        let mut w = free_for_all();
        run(&mut w, 2.0);
        rout(&mut w, 1);
        w.tick();
        assert!(!w.over);
        rout(&mut w, 3);
        w.tick();
        assert!(w.over);
        assert_eq!(outcomes(&w), [Lost, Won, Lost]);
        let events = [
            Notice::Defeated { player: 1 },
            Notice::Defeated { player: 3 },
            Notice::Victorious { player: 2 },
        ];
        assert_eq!(told(&mut w), events);
    }

    #[test]
    fn of_the_last_two_falling_together_the_later_wins() {
        let mut w = free_for_all();
        run(&mut w, 2.0);
        for owner in 1..=3 {
            rout(&mut w, owner);
        }
        w.tick();
        assert_eq!(outcomes(&w), [Lost, Lost, Won]);
        // A decided outcome stays, whatever the side then has.
        run(&mut w, 2.0);
        assert_eq!(outcomes(&w), [Lost, Lost, Won]);
    }

    #[test]
    fn only_organizations_and_sustaining_templates_keep_a_side_in() {
        let mut w = free_for_all();
        let depot = building(50, 1, [20.0, 20.0]);
        let hq = tgmap::Building {
            template: Id::from("hq"),
            ..building(51, 2, [40.0, 20.0])
        };
        w = with_buildings(w, &[depot, hq]);
        w.rules.sustaining.insert(Id::from("hq"));
        rout(&mut w, 1);
        rout(&mut w, 2);
        assert!(w.has_nothing_left(1));
        assert!(!w.has_nothing_left(2));
        run(&mut w, 1.0);
        assert_eq!(outcomes(&w), [Lost, Playing, Playing]);
        // Nor does a side's holding of such a template let it fall.
        w.holdings.push((3, Id::from("hq")));
        rout(&mut w, 3);
        w.tick();
        assert_eq!(outcomes(&w), [Lost, Playing, Playing]);
    }

    #[test]
    fn a_settlement_keeps_its_side_in_until_its_centre_goes() {
        let mut w = free_for_all();
        let centre = building(50, 1, [20.0, 20.0]);
        w = with_buildings(w, &[centre]);
        w.rules.sustaining.insert(Id::from("settlement"));
        w.settlements.push(tgmap::Settlement {
            id: 60,
            template: Id::from("settlement"),
            owner: 1,
            centre: 50,
        });
        rout(&mut w, 1);
        rout(&mut w, 2);
        run(&mut w, 1.0);
        assert_eq!(outcomes(&w), [Playing, Lost, Playing]);
        let b = (w.buildings.iter()).position(|b| b.id == 50).unwrap();
        w.buildings[b].state = State::Destroyed(w.time);
        w.tick();
        assert_eq!(outcomes(&w), [Lost, Lost, Won]);
    }

    #[test]
    fn a_match_takes_up_the_outcomes_its_map_was_saved_with() {
        let side = |id, outcome| Player {
            outcome,
            ..player(id, Some(0), &[], &[])
        };
        let sides = |outcomes: [Outcome; 2]| Sides {
            players: vec![side(1, outcomes[0]), side(2, outcomes[1])],
            teams: Vec::new(),
            ..Default::default()
        };
        let world = |outcomes| World::from_organizations(sides(outcomes), land(), &[]);
        let mut w = world([Lost, Won]);
        assert!(w.over);
        run(&mut w, 2.0);
        assert_eq!(outcomes(&w), [Lost, Won]);
        assert!(w.take_notices().is_empty());
        assert!(!world([Lost, Playing]).over);
        assert!(world([Lost, Lost]).over);
        // Independent sides neither keep a match going nor end one.
        let independent = |outcome| {
            let mut sides = sides([Lost, Lost]);
            sides.players.push(Player {
                outcome,
                ..player(9, None, &[], &[])
            });
            World::from_organizations(sides, land(), &[])
        };
        assert!(independent(Playing).over);
        let mut sides = sides([Lost, Playing]);
        sides.players.push(Player {
            outcome: Won,
            ..player(9, None, &[], &[])
        });
        assert!(!World::from_organizations(sides, land(), &[]).over);
    }

    #[test]
    fn a_side_the_match_was_set_up_without_is_never_judged() {
        let mut w = free_for_all();
        w.sides.players.push(player(7, None, &[], &[]));
        run(&mut w, 2.0);
        assert_eq!(w.outcome(7), Playing);
    }

    #[test]
    fn a_team_falls_together_once_none_of_it_has_anything() {
        let mut w = teams();
        run(&mut w, 1.0);
        // The independent side has nothing, yet isn't defeated.
        assert_eq!(outcomes(&w), [Playing; 5]);
        assert_eq!(told(&mut w), []);
        rout(&mut w, 3);
        w.tick();
        assert_eq!(w.outcome(3), Playing);
        rout(&mut w, 4);
        w.tick();
        assert!(w.over);
        assert_eq!(outcomes(&w), [Won, Won, Lost, Lost, Playing]);
        assert_eq!(told(&mut w), [Notice::TeamVictorious { team: 0 }]);
    }

    #[test]
    fn without_team_victory_sides_fall_alone_but_a_team_left_still_wins() {
        let mut w = teams();
        w.rules.team_victory = false;
        run(&mut w, 1.0);
        told(&mut w);
        rout(&mut w, 3);
        w.tick();
        assert_eq!(w.outcome(3), Lost);
        assert!(!w.over);
        rout(&mut w, 4);
        w.tick();
        assert!(w.over);
        assert_eq!(outcomes(&w), [Won, Won, Lost, Lost, Playing]);
        let events = [
            Notice::Defeated { player: 3 },
            Notice::Defeated { player: 4 },
            Notice::Victorious { player: 1 },
            Notice::Victorious { player: 2 },
        ];
        assert_eq!(told(&mut w), events);
    }

    #[test]
    fn a_team_defeated_is_told_of_only_while_the_match_goes_on() {
        let mut w = teams();
        w.sides.teams.push(team(12));
        for id in [5, 6] {
            w.sides.players.push(player(id, Some(2), &[], &[]));
            let fate = w.fates[&1];
            w.fates.insert(id, fate);
            company(&mut w, id);
        }
        run(&mut w, 1.0);
        told(&mut w);
        rout(&mut w, 3);
        rout(&mut w, 4);
        w.tick();
        assert!(!w.over);
        assert_eq!(told(&mut w), [Notice::TeamDefeated { team: 1 }]);
        rout(&mut w, 5);
        rout(&mut w, 6);
        w.tick();
        assert!(w.over);
        assert_eq!(told(&mut w), [Notice::TeamVictorious { team: 0 }]);
    }

    #[test]
    fn a_side_with_default_defeat_off_stays_in_with_nothing() {
        let mut w = free_for_all();
        w.set_default_defeat(3, false);
        rout(&mut w, 3);
        rout(&mut w, 1);
        run(&mut w, 2.0);
        assert_eq!(outcomes(&w), [Lost, Playing, Playing]);
        assert!(w.has_nothing_left(3));
        w.set_default_defeat(3, true);
        w.tick();
        assert_eq!(outcomes(&w), [Lost, Won, Lost]);
    }

    #[test]
    fn a_win_by_trigger_takes_the_team_and_tells_of_no_losers() {
        let mut w = teams();
        w.win(2);
        assert!(w.over);
        assert_eq!(outcomes(&w), [Won, Won, Lost, Lost, Playing]);
        assert_eq!(told(&mut w), [Notice::TeamVictorious { team: 0 }]);
        // Decided once, for good.
        w.lose(1);
        assert_eq!(w.outcome(1), Won);
    }

    #[test]
    fn an_independent_side_neither_holds_open_nor_ends_a_match() {
        let mut w = free_for_all();
        w.sides.players[0].independent = true;
        w.lose(2);
        assert!(w.over);
        assert_eq!(outcomes(&w), [Playing, Lost, Won]);
        // A trigger can still decide one, which tells of it.
        let mut w = free_for_all();
        w.sides.players[0].independent = true;
        w.lose(1);
        assert!(!w.over);
        assert_eq!(told(&mut w), [Notice::Defeated { player: 1 }]);
        let mut w = free_for_all();
        w.sides.players[0].independent = true;
        w.win(1);
        assert!(!w.over);
        assert_eq!(outcomes(&w), [Won, Playing, Playing]);
        assert_eq!(told(&mut w), [Notice::Victorious { player: 1 }]);
        let mut w = free_for_all();
        w.sides.players.truncate(1);
        w.lose(1);
        assert!(w.over);
        assert_eq!(outcomes(&w), [Lost]);
    }

    #[test]
    fn holding_the_share_of_cities_wins_for_the_team() {
        let mut w = teams();
        let centre = |id, owner, x| tgmap::Building {
            zone: Some(10.0),
            ..building(id, owner, [x, 60.0])
        };
        let cities = [
            centre(50, 1, 10.0),
            centre(51, 2, 30.0),
            centre(52, 3, 50.0),
            centre(53, 9, 70.0),
        ];
        w = with_buildings(w, &cities);
        w.rules.city_victory_ratio = 60;
        run(&mut w, 1.0);
        assert!(!w.over);
        told(&mut w);
        // A city that's gone is nobody's, and no longer one of the map's.
        w.rules.city_victory_ratio = 50;
        w.buildings[1].state = State::Destroyed(w.time);
        w.tick();
        assert!(!w.over);
        w.buildings[1].state = State::Standing;
        w.tick();
        assert!(w.over);
        assert_eq!(outcomes(&w), [Won, Won, Lost, Lost, Playing]);
        assert!(w.fates[&1].by_cities && w.fates[&2].by_cities);
        assert!(!w.fates[&3].by_cities);
        let events = [
            Notice::CitiesHeld {
                player: 1,
                cities: 2,
            },
            Notice::TeamVictorious { team: 0 },
        ];
        assert_eq!(told(&mut w), events);
    }
}
