//! How one planning think shares its units out among its goals, and
//! which goals it carries out.

use std::collections::{HashMap, HashSet};

use tgdata::AirJob;

use super::fighting::Told;
use super::picture::{Picture, combat_value};
use super::planner::{Approach, Goal, Key, Member, Planner, STILL_HEADED, Work, weighted};
use super::{air, economy, fighting, giving, liking, route};
use crate::{Command, Order, Piece, Shelled};

/// How many times one think settles a goal: once, and once more if units
/// taken from it drop it below goals not yet settled.
const MOST_VISITS: u8 = 2;

/// How near an attack's target a unit gives it no direction to come from.
const ON_TARGET: f32 = 0.0001;

/// What the goals of one think come to.
pub(super) struct Chosen {
    pub orders: Vec<Command>,
    /// The goal each unit serves.
    pub serving: HashMap<Member, Key>,
    /// The goals that count as carried out.
    pub carried: Vec<Key>,
    /// What it sent air attacks at, each with how many orders go out up
    /// to its own.
    pub struck: Vec<(Piece, usize)>,
    /// The region blocking the way to an attack, once for each unit kept
    /// off one by it.
    pub blocked: Vec<usize>,
    /// Gifts to allies, sent apart from the orders.
    pub gifts: Vec<Command>,
    /// The requests for money, by the side asking, there was none left for.
    pub unpaid: Vec<(u32, f32)>,
    /// What each goal carried out set its units to.
    pub works: HashMap<Key, Work>,
    /// The region each explore goal carried out chose.
    pub explored: HashMap<Key, usize>,
    /// The units sent to recover, in turn.
    pub recover: Vec<Recovery>,
    /// What each organization has had on its goal once these orders are
    /// given.
    pub told: HashMap<usize, Told>,
    /// The goals reacting may look at again, each with its stored worth.
    pub settled: Vec<(Goal, f32)>,
}

/// An organization sent to recover, whose place is yet to be chosen.
pub(super) struct Recovery {
    pub organization: usize,
    /// The middle of the region of the goal that sends it while it stays on
    /// it, or `None` on its recover goal.
    pub from: Option<[f32; 2]>,
    /// How many of the think's other orders go before its own.
    pub after: usize,
}

/// The units a goal sends to recover before it gives its orders.
#[derive(Default)]
struct SentBack {
    units: Vec<usize>,
    /// Whether that's the whole goal called back, which gives no orders.
    whole: bool,
}

/// Shares the units out among `goals`, highest first, and carries out
/// those that come out worth anything, paying for them in turn.
pub(super) fn choose(planner: &Planner, picture: &Picture, goals: Vec<Goal>) -> Chosen {
    let mut board = Board::new(planner, picture, goals);
    board.settle_all();
    board.carry_out()
}

/// The units a goal calls back to recover between plans.
pub(super) struct Recall {
    pub key: Key,
    pub units: Vec<usize>,
    /// Whether that's the whole goal called back.
    pub whole: bool,
    /// The middle of the goal's region.
    pub from: Option<[f32; 2]>,
}

/// What those of the last plan's goals in `looking` still carried out call
/// back, by the rules a plan goes by
/// ([computer-players#recover-while-reacting]).
///
/// [computer-players#recover-while-reacting]: ../../../../docs/spec/computer-players.toml
pub(super) fn recalls(planner: &Planner, picture: &Picture, looking: &HashSet<Key>) -> Vec<Recall> {
    let (goals, stored) = planner.settled().iter().cloned().unzip();
    let mut board = Board::new(planner, picture, goals);
    // Losses are measured from what the plan stored.
    board.stored = stored;
    (0..board.goals.len())
        .filter_map(|g| {
            let key = board.goals[g].key.clone();
            if !looking.contains(&key) || !planner.carried_out(&key) {
                return None;
            }
            let place = board.place(g);
            let SentBack { units, whole } = board.sent_back(g, place);
            Some(Recall {
                key,
                units,
                whole,
                from: place.map(|region| picture.centre(region)),
            })
        })
        .collect()
}

/// What goal `g` of `goals` is worth with the units `set` on it.
#[cfg(test)]
pub(super) fn worth_with(
    planner: &Planner,
    picture: &Picture,
    goals: Vec<Goal>,
    g: usize,
    set: &[Member],
) -> f32 {
    Board::new(planner, picture, goals).worth(g, set)
}

/// The goals of one think and the units each holds as they're settled.
struct Board<'a> {
    planner: &'a Planner,
    picture: &'a Picture<'a>,
    goals: Vec<Goal>,
    /// Where each goal stands in the order: its priority until it's
    /// settled, then its worth with the units it has.
    rank: Vec<f32>,
    members: Vec<Vec<Member>>,
    /// The goal holding each unit.
    holder: HashMap<Member, usize>,
    /// The units on the goal they served before the think all through it.
    kept: HashSet<Member>,
    /// Each goal's stored worth: with the units it held at the start of
    /// the think, then with those it ends up with once it's settled.
    stored: Vec<f32>,
    /// For each fight, the steps from its region to every other.
    steps: Vec<Option<Vec<Option<u32>>>>,
    /// For each fight, those of its kind near enough to share its units'
    /// strength.
    linked: Vec<Vec<usize>>,
    /// Every unit, and each one's place in it.
    all: Vec<Member>,
    slot: HashMap<Member, usize>,
    units: Vec<Facts>,
    /// For each goal that takes any unit it fits, how each unit in `units`
    /// fits it.
    fits: Vec<Vec<Fit>>,
    visits: Vec<u8>,
    /// Whether each goal is settled for now.
    settled: Vec<bool>,
    paid: Vec<bool>,
    /// The money left to pay for goals with.
    left: f32,
    /// What this think has queued at each building.
    queued: HashMap<usize, usize>,
    /// Which regions hold an enemy building that blocks a way.
    blocking: Vec<bool>,
    /// What blocks each unit's way to each attack it was checked for.
    ways: HashMap<(usize, Member), Option<usize>>,
    /// What blocks the way from region to region, as found so far.
    routes: HashMap<(usize, usize), Option<usize>>,
    blocked: Vec<usize>,
    /// Whether the side has no supply anywhere, which makes its attacks
    /// worth more.
    unsupplied: bool,
}

/// What a think needs to know of one of its units, worked out once.
struct Facts {
    /// What its strength counts for in a fight.
    strength: f32,
    builder: bool,
    region: Option<usize>,
    /// Where it stands.
    at: [f32; 2],
}

/// How a unit fits a goal.
#[derive(Clone, Copy, Default)]
struct Fit {
    serves: bool,
    /// Seconds it takes to get there, unless it can't move or the goal has
    /// no place ([computer-players#goal-places]).
    ///
    /// [computer-players#goal-places]: ../../../../docs/spec/computer-players.toml
    seconds: Option<f32>,
    /// What the goal's preferences make of it.
    preference: liking::Preference,
    /// Its combat value, for a goal whose worth grows with it.
    combat: f32,
    /// Its worth as an explore goal's explorer.
    explorer: f32,
}

impl<'a> Board<'a> {
    fn new(planner: &'a Planner, picture: &'a Picture<'a>, goals: Vec<Goal>) -> Self {
        let n = goals.len();
        let world = picture.world;
        let combat = &planner.ego().goal_engine.combat;
        let steps: Vec<Option<Vec<Option<u32>>>> = (goals.iter())
            .map(|goal| match goal.work {
                Work::Force { region, .. } => Some(world.regions.steps(region)),
                _ => None,
            })
            .collect();
        let linked = linked_goals(&goals, &steps, combat);
        let planes = air::planes(picture, &[AirJob::Offensive, AirJob::Recon]);
        let reaches = bombard_reaches(picture);
        let owned: HashSet<Member> = goals.iter().filter_map(|g| g.work.own()).collect();
        let all: Vec<Member> = (picture.organizations.iter())
            .map(|&r| Member::Organization(r))
            .chain(
                (picture.buildings.iter().map(|&b| Member::Building(b)))
                    .filter(|m| reaches.contains_key(m) || owned.contains(m)),
            )
            .chain(
                planes
                    .iter()
                    .map(|&(base, berth)| Member::Plane { base, berth }),
            )
            .collect();
        let units = member_facts(picture, combat, &all);
        let slot = (all.iter().enumerate()).map(|(i, &m)| (m, i)).collect();
        let fits = goal_fits(planner, picture, &goals, &all, &reaches);
        let mut board = Board {
            planner,
            picture,
            rank: goals.iter().map(|g| g.priority).collect(),
            members: vec![Vec::new(); n],
            holder: HashMap::new(),
            kept: HashSet::new(),
            stored: vec![0.0; n],
            steps,
            linked,
            all,
            slot,
            units,
            fits,
            visits: vec![0; n],
            settled: vec![false; n],
            paid: vec![false; n],
            left: world.stockpile(picture.player),
            queued: HashMap::new(),
            blocking: route::blocking(picture),
            ways: HashMap::new(),
            routes: HashMap::new(),
            blocked: Vec::new(),
            unsupplied: !world.supply_somewhere(picture.player),
            goals,
        };
        // Each goal starts the think with the units it held at the end of
        // the last.
        let index: HashMap<Key, usize> = (board.goals.iter().enumerate())
            .map(|(g, goal)| (goal.key.clone(), g))
            .collect();
        for m in board.all.clone() {
            let held = planner.served(m).and_then(|k| index.get(k));
            if let Some(&g) = held
                && board.serves(g, m)
            {
                board.take(g, m);
            }
        }
        board.kept = board.holder.keys().copied().collect();
        for g in 0..n {
            board.stored[g] = board.worth(g, &board.members[g]);
        }
        board
    }

    /// Whether unit `r` could serve goal `g` at all.
    fn serves(&self, g: usize, r: Member) -> bool {
        match &self.goals[g].work {
            Work::Order(_) | Work::Orders(_) | Work::Gift { .. } => false,
            Work::Recover { organization } | Work::Replace { organization, .. } => {
                Member::Organization(*organization) == r
            }
            work @ (Work::Pack { .. } | Work::GiveThing { .. }) => work.own() == Some(r),
            Work::Force { .. }
            | Work::Sent { .. }
            | Work::Explore { .. }
            | Work::AirAttack { .. }
            | Work::Bombard { .. }
            | Work::Repair { .. } => self.fit(g, r).serves,
        }
    }

    fn fit(&self, g: usize, r: Member) -> Fit {
        self.fits[g][self.slot[&r]]
    }

    fn strength(&self, r: Member) -> f32 {
        self.units[self.slot[&r]].strength
    }

    /// Goal `g`'s worth carried out by the best one of `set`, each starting
    /// from what `base` makes of how it fits.
    fn best_single(&self, g: usize, set: &[Member], base: impl Fn(&Fit) -> f32) -> f32 {
        let ego = self.planner.ego();
        let weights = ego.goal_engine.weights(self.goals[g].key.kind());
        (set.iter())
            .map(|&r| {
                let fit = self.fit(g, r);
                let travel = liking::travel_factor(ego, fit.seconds.unwrap_or(0.0));
                let p = fit.preference;
                let multiplier = p.multiplier * liking::goal_multiplier(weights, p.once);
                (base(&fit) + p.value) * multiplier * travel
            })
            .fold(0.0, f32::max)
    }

    /// Goal `g`'s worth with the units `set` on it.
    fn worth(&self, g: usize, set: &[Member]) -> f32 {
        let goal = &self.goals[g];
        let ego = self.planner.ego();
        match &goal.work {
            Work::Order(_) | Work::Orders(_) | Work::Gift { .. } => goal.priority,
            Work::GiveThing { member: None, .. } => goal.priority,
            Work::Pack { .. } | Work::GiveThing { .. } => {
                self.best_single(g, set, |_| goal.priority)
            }
            Work::Recover { .. } => self.best_single(g, set, |_| 0.0),
            Work::Replace { organization, .. } => {
                match set.contains(&Member::Organization(*organization)) {
                    true => goal.priority,
                    false => 0.0,
                }
            }
            // [computer-players#construct-in-progress] adds the bonus before
            // preferences and travel.
            //
            // [computer-players#construct-in-progress]: ../../../../docs/spec/computer-players.toml
            Work::Sent { bonus, .. } => {
                let factor = match goal.key {
                    // Its builder counts again once the goal holds it.
                    Key::Construct(_) => {
                        let most = ego.goal_engine.construction.construct_max_multiplier;
                        let held = self.holder.values().filter(|&&h| h == g).count();
                        builder_factor(most, held + 1)
                    }
                    _ => 1.0,
                };
                self.best_single(g, set, |_| goal.priority * factor + bonus)
            }
            // Its one bombarder's worth grows with its strength.
            Work::Bombard { .. } => {
                let balancing = ego.goal_engine.combat.bombardement.balancing_constant;
                self.best_single(g, set, |fit| {
                    goal.priority * fit.combat / balancing.max(f32::MIN_POSITIVE)
                })
            }
            // An explore goal is worth what its explorer is to it, nothing
            // with none ([computer-players#explore-worth]).
            //
            // [computer-players#explore-worth]: ../../../../docs/spec/computer-players.toml
            Work::Explore { .. } => self.best_single(g, set, |fit| fit.explorer),
            // What one unit alone carries out is worth what the best on it
            // makes it.
            Work::AirAttack { .. } | Work::Repair { .. } => {
                self.best_single(g, set, |_| goal.priority)
            }
            Work::Force {
                strength,
                attack,
                to,
                ..
            } => {
                // An attack with no units holds the bonus in full, which
                // keeps far units off it ([computer-players#supply-bonus-holds-units-off]).
                //
                // [computer-players#supply-bonus-holds-units-off]: ../../../../docs/spec/computer-players.toml
                let bonus = match *attack && self.unsupplied && goal.priority > 0.0 {
                    true => ego.goal_engine.offensive_cv.no_primary_supply_bonus,
                    false => 0.0,
                };
                if set.is_empty() {
                    return bonus;
                }
                let congruency = match attack {
                    true => self.congruency(set, *to),
                    false => 1.0,
                };
                let (mut on, mut value, mut multiplier) = (0.0, 0.0, 1.0);
                let (mut seconds, mut movers) = (0.0, 0);
                let mut once = 0;
                for &r in set {
                    let fit = self.fit(g, r);
                    on += self.strength(r);
                    value += fit.preference.value;
                    multiplier *= fit.preference.multiplier;
                    once |= fit.preference.once;
                    seconds += fit.seconds.unwrap_or(0.0);
                    movers += fit.seconds.is_some() as usize;
                }
                multiplier *=
                    liking::goal_multiplier(ego.goal_engine.weights(goal.key.kind()), once);
                let travel = liking::travel_factor(ego, seconds / movers.max(1) as f32);
                let linked = self.linked_strength(g, set);
                let curve = strength.factor(on + linked);
                (goal.priority * curve * congruency + bonus + value) * multiplier * travel
            }
        }
    }

    /// What an attack on `to` by the units `set` is multiplied by: less the
    /// more sides they'd come at it from ([computer-players#attack-congruency]).
    ///
    /// [computer-players#attack-congruency]: ../../../../docs/spec/computer-players.toml
    fn congruency(&self, set: &[Member], to: [f32; 2]) -> f32 {
        let combat = &self.planner.ego().goal_engine.combat;
        let least = combat.congruency_min_multiplier;
        let mut sum = [0.0f32; 2];
        for &r in set {
            let at = self.units[self.slot[&r]].at;
            let (dx, dy) = (to[0] - at[0], to[1] - at[1]);
            let far = libm::hypotf(dx, dy);
            if far > ON_TARGET {
                sum[0] += dx / far;
                sum[1] += dy / far;
            }
        }
        let together = libm::hypotf(sum[0], sum[1]) / set.len().max(1) as f32;
        least + (1.0 - least) * libm::powf(together, combat.congruency_power)
    }

    /// The strength of the units on the fights linked to `g`, leaving out
    /// those in `set`.
    fn linked_strength(&self, g: usize, set: &[Member]) -> f32 {
        (self.linked[g].iter())
            .flat_map(|&h| &self.members[h])
            .filter(|r| !set.contains(r))
            .map(|&r| self.strength(r))
            .sum()
    }

    /// How far goal `g`, and the fights linked to it, which share its
    /// units' strength, are worth more than their stored worth.
    fn above_stored(&self, g: usize) -> f32 {
        (std::iter::once(g).chain(self.linked[g].iter().copied()))
            .map(|k| self.worth(k, &self.members[k]) - self.stored[k])
            .sum()
    }

    /// What moving unit `r` to goal `g` gains it over its stored worth,
    /// across the fights linked to it, among which a fight it's taken from
    /// counts its loss.
    fn gain(&mut self, g: usize, r: Member) -> f32 {
        let from = self.holder.get(&r).copied().filter(|&h| h != g);
        let at = from.and_then(|h| self.lift(h, r).map(|i| (h, i)));
        self.members[g].push(r);
        let gain = self.above_stored(g);
        self.members[g].pop();
        if let Some((h, i)) = at {
            self.members[h].insert(i, r);
        }
        gain
    }

    /// What taking unit `r` from goal `h` loses it from its stored worth,
    /// across the fights linked to it.
    fn loss(&mut self, h: usize, r: Member) -> f32 {
        let at = self.lift(h, r);
        let loss = -self.above_stored(h);
        if let Some(i) = at {
            self.members[h].insert(i, r);
        }
        loss
    }

    /// Takes unit `r` off goal `h`'s members for a moment: where it was
    /// among them, to put it back.
    fn lift(&mut self, h: usize, r: Member) -> Option<usize> {
        let i = self.members[h].iter().position(|&m| m == r)?;
        self.members[h].remove(i);
        Some(i)
    }

    /// Whether no other goal can take unit `r` from goal `h`: it has locked
    /// on to it, or it's its recover goal
    /// ([computer-players#recover-worth]).
    ///
    /// [computer-players#recover-worth]: ../../../../docs/spec/computer-players.toml
    fn held_to(&self, h: usize, r: Member) -> bool {
        matches!(self.goals[h].work, Work::Recover { .. }) || self.locked(h, r)
    }

    /// Whether goal `h` is an attack unit `r` is near enough to have locked
    /// on to.
    fn locked(&self, h: usize, r: Member) -> bool {
        let Work::Force { attack: true, .. } = self.goals[h].work else {
            return false;
        };
        let unit = &self.units[self.slot[&r]];
        if unit.builder {
            return false;
        }
        let commit = self.planner.ego().goal_engine.combat.attack_commit_distance;
        let steps = self.steps[h].as_ref();
        (unit.region.zip(steps)).is_some_and(|(at, steps)| steps[at].is_some_and(|s| s <= commit))
    }

    /// Whether unit `r`'s way to goal `g` is clear: always, but for an
    /// attack, whose way it checks once a think.
    fn way_clear(&mut self, g: usize, r: Member) -> bool {
        let Work::Force {
            region,
            attack: true,
            ..
        } = self.goals[g].work
        else {
            return true;
        };
        if let Some(blocker) = self.ways.get(&(g, r)) {
            return blocker.is_none();
        }
        let depth = (self.planner.ego().goal_engine.internal_flares).occluded_target_search_depth;
        let regions = &self.picture.world.regions;
        let blocker = (self.units[self.slot[&r]].region).and_then(|from| {
            *(self.routes.entry((from, region)))
                .or_insert_with(|| route::blocker(regions, &self.blocking, from, region, depth))
        });
        self.ways.insert((g, r), blocker);
        self.blocked.extend(blocker);
        blocker.is_none()
    }

    /// Whether goal `g` wants more units than it has.
    fn wants_more(&self, g: usize) -> bool {
        match &self.goals[g].work {
            Work::Order(_) | Work::Orders(_) | Work::Gift { .. } => false,
            work @ (Work::Pack { .. } | Work::GiveThing { .. }) => {
                work.own().is_some() && self.members[g].is_empty()
            }
            Work::Recover { .. }
            | Work::Sent { .. }
            | Work::Replace { .. }
            | Work::Explore { .. }
            | Work::AirAttack { .. }
            | Work::Bombard { .. }
            | Work::Repair { .. } => self.members[g].is_empty(),
            Work::Force { strength, .. } => {
                let on: f32 = self.members[g].iter().map(|&r| self.strength(r)).sum();
                strength.short(on + self.linked_strength(g, &[]))
            }
        }
    }

    /// Moves unit `r` to goal `g`, from the goal holding it, which is met
    /// again if it was settled.
    fn take(&mut self, g: usize, r: Member) {
        self.kept.remove(&r);
        let Some(h) = self.holder.insert(r, g) else {
            self.members[g].push(r);
            return;
        };
        self.members[h].retain(|&m| m != r);
        self.members[g].push(r);
        if self.settled[h] {
            self.rank[h] = self.worth(h, &self.members[h]);
            if self.rank[h] <= 0.0 {
                self.refund(h);
            }
            if self.visits[h] < MOST_VISITS {
                self.settled[h] = false;
            } else if self.rank[h] <= 0.0 {
                // Not met again, it isn't carried out, and what's left on
                // it is free for the rest.
                self.release(h);
            }
        }
    }

    /// Gives back what goal `g` was paid, once it's no longer carried out.
    fn refund(&mut self, g: usize) {
        if !std::mem::take(&mut self.paid[g]) {
            return;
        }
        self.left += self.goals[g].cost;
        if let Some(b) = queue_at(&self.goals[g]) {
            *self.queued.entry(b).or_default() -= 1;
        }
    }

    fn release(&mut self, g: usize) {
        for r in std::mem::take(&mut self.members[g]) {
            self.holder.remove(&r);
            self.kept.remove(&r);
        }
    }

    /// Fills goal `g` with units: free ones first, then those of goals
    /// ranked below it from the lowest up, then those of goals ranked above
    /// it from the nearest up while it gains more than they lose.
    fn fill(&mut self, g: usize) {
        // It takes its one unit only when it's worth something with it,
        // then by its priority ([computer-players#unit-specific-goals]).
        //
        // [computer-players#unit-specific-goals]: ../../../../docs/spec/computer-players.toml
        if let Work::Recover { organization } = self.goals[g].work {
            let r = Member::Organization(organization);
            let take = self.worth(g, &[r]) > 0.0
                && match self.holder.get(&r) {
                    None => true,
                    Some(&h) => h != g && self.goals[g].priority > self.loss(h, r),
                };
            if take {
                self.take(g, r);
            }
            return;
        }
        if let Some(r) = self.goals[g].work.own() {
            let take = self.worth(g, &[r]) > 0.0
                && match self.holder.get(&r) {
                    None => true,
                    Some(&h) if h == g || self.held_to(h, r) => false,
                    Some(&h) => self.goals[g].priority > self.loss(h, r),
                };
            if take {
                self.take(g, r);
            }
            return;
        }
        // What it makes room by disbanding it holds whatever it served.
        if let Work::Replace { organization, .. } = self.goals[g].work {
            let r = Member::Organization(organization);
            if self.holder.get(&r) != Some(&g) {
                self.take(g, r);
            }
            return;
        }
        // Nothing to look for when nothing could serve it.
        if !self.wants_more(g) || !self.all.iter().any(|&m| self.serves(g, m)) {
            return;
        }
        let free: Vec<Member> = (self.all.iter().copied())
            .filter(|r| !self.holder.contains_key(r) && self.serves(g, *r))
            .collect();
        self.take_any(g, free);
        let others = |board: &Self, above: bool| {
            let mut out: Vec<usize> = (0..board.goals.len())
                .filter(|&h| h != g && (board.rank[h] >= board.rank[g]) == above)
                .collect();
            out.sort_by(|&a, &b| board.rank[a].total_cmp(&board.rank[b]));
            out
        };
        for h in others(self, false) {
            if !self.wants_more(g) {
                return;
            }
            let theirs: Vec<Member> = (self.members[h].iter().copied())
                .filter(|&r| self.serves(g, r) && !self.held_to(h, r))
                .collect();
            self.take_any(g, theirs);
        }
        for h in others(self, true) {
            // A linked fight's loss is already counted in the gain.
            let linked = self.linked[g].contains(&h);
            for r in self.members[h].clone() {
                if !self.wants_more(g) {
                    return;
                }
                if !self.serves(g, r) || self.held_to(h, r) {
                    continue;
                }
                let loss = match linked {
                    true => 0.0,
                    false => self.loss(h, r),
                };
                if self.gain(g, r) <= loss {
                    break;
                }
                if !self.way_clear(g, r) {
                    continue;
                }
                self.take(g, r);
            }
        }
    }

    /// Takes units from `candidates` that gain goal `g` anything, while it
    /// wants more.
    fn take_any(&mut self, g: usize, candidates: Vec<Member>) {
        for r in candidates {
            if !self.wants_more(g) {
                return;
            }
            if self.gain(g, r) > 0.0 && self.way_clear(g, r) {
                self.take(g, r);
            }
        }
    }

    /// Settles each goal in turn, highest-ranked first, paying for those
    /// worth carrying out.
    fn settle_all(&mut self) {
        let world = self.picture.world;
        let engine = &self.planner.ego().goal_engine;
        // What it can count on coming in, or going out while income is
        // negative.
        let saving_for =
            self.picture.money_rate() * engine.resource_management.saving_time_limit / 60.0;
        let mut saving = false;
        let most_queued = engine.build_queue_max_items.max(1) as usize;
        loop {
            let next = (0..self.goals.len())
                .filter(|&g| !self.settled[g])
                .max_by(|&a, &b| self.rank[a].total_cmp(&self.rank[b]));
            let Some(g) = next else { break };
            self.visits[g] += 1;
            self.settled[g] = true;
            self.fill(g);
            let mut worth = self.worth(g, &self.members[g]);
            let goal = &self.goals[g];
            if worth > 0.0 && !self.paid[g] {
                let queue = queue_at(goal);
                let full = queue.is_some_and(|b| {
                    let had = world.buildings[b].queue.len();
                    had + self.queued.get(&b).copied().unwrap_or(0) >= most_queued
                });
                // An order the match would refuse isn't carried out, nor
                // paid for.
                let refused = match &goal.work {
                    Work::Order(command)
                    | Work::Replace {
                        recruit: command, ..
                    } => world.check(self.picture.player, command).is_err(),
                    Work::Pack { building } => {
                        let pack = Command::Pack {
                            building: *building,
                        };
                        world.check(self.picture.player, &pack).is_err()
                    }
                    _ => false,
                };
                if full || refused {
                    worth = 0.0;
                } else if goal.cost > 0.0 {
                    if saving || goal.cost > self.left + saving_for {
                        worth = 0.0;
                    } else if goal.cost > self.left {
                        // Saves for it, paying for nothing below it.
                        saving = true;
                        worth = 0.0;
                    }
                }
                if worth > 0.0 {
                    self.left -= goal.cost;
                    self.paid[g] = true;
                    if let Some(b) = queue {
                        *self.queued.entry(b).or_default() += 1;
                    }
                }
            }
            self.stored[g] = worth;
            if worth <= 0.0 {
                self.release(g);
                self.refund(g);
            }
            self.rank[g] = worth;
        }
    }

    /// What organization `r` has had on the goal that holds it, nothing if
    /// it was put on it this think.
    fn had(&self, r: usize) -> Option<&Told> {
        let kept = self.kept.contains(&Member::Organization(r));
        self.planner.fighting.had(r).filter(|_| kept)
    }

    /// The priority of organization `r`'s recover goal as goal `g` goes by
    /// it ([computer-players#recover-priority-compared]).
    ///
    /// [computer-players#recover-priority-compared]: ../../../../docs/spec/computer-players.toml
    fn recover_priority(&self, g: usize, r: usize) -> f32 {
        let key = Key::Recover(r);
        if !self.goals[g].key.unmarks() {
            return (self.goals.iter())
                .find(|goal| goal.key == key)
                .map_or(0.0, |goal| goal.priority);
        }
        let marked = matches!(self.had(r), Some(Told::Recover(_)));
        let priority = fighting::recover_priority(self.planner, self.picture, r, marked);
        if priority <= 0.0 {
            return 0.0;
        }
        match weighted(self.planner.ego(), key.kind(), priority) {
            p if p > 0.0 => p + self.planner.random(&key),
            _ => 0.0,
        }
    }

    /// The region goal `g`'s place is in, but for an explore goal's, chosen
    /// as it's carried out.
    fn place(&self, g: usize) -> Option<usize> {
        match self.goals[g].work {
            Work::Force { region, .. } | Work::Sent { region, .. } => Some(region),
            Work::Repair { at, .. } => self.picture.region(at),
            _ => None,
        }
    }

    /// The units goal `g`, whose place is `region`, sends to recover before
    /// it gives its orders ([computer-players#recover-before-defence],
    /// [computer-players#recover-whole-goal]).
    ///
    /// [computer-players#recover-before-defence]: ../../../../docs/spec/computer-players.toml
    /// [computer-players#recover-whole-goal]: ../../../../docs/spec/computer-players.toml
    fn sent_back(&mut self, g: usize, region: Option<usize>) -> SentBack {
        let (picture, world) = (self.picture, self.picture.world);
        let key = self.goals[g].key.clone();
        let sends = matches!(
            key,
            Key::Defend(_) | Key::DefendThing(_) | Key::Explore(_) | Key::Repair(_)
        );
        if !sends && !key.unmarks() {
            return SentBack::default();
        }
        // The builder of a site already placed.
        let placed = match &self.goals[g].work {
            Work::Sent {
                organization,
                order,
                ..
            } => match key {
                // One it was sent to place may have been since.
                Key::Construct(region)
                    if !matches!(order, Some(Command::Build { .. }))
                        || economy::site_placed(self.planner, picture, region) =>
                {
                    Some(*organization)
                }
                _ => None,
            },
            _ => None,
        };
        let on: Vec<(Member, usize)> = organizations(&self.members[g]).collect();
        let mut held = false;
        let mut units = Vec::new();
        for &(m, r) in &on {
            // Only one it has given orders is locked on
            // ([computer-players#attack-commit-distance]).
            //
            // [computer-players#attack-commit-distance]: ../../../../docs/spec/computer-players.toml
            let ordered = matches!(self.had(r), Some(Told::Orders | Told::Target));
            if placed == Some(r) || (ordered && self.locked(g, m)) {
                held = true;
                continue;
            }
            let priority = self.recover_priority(g, r);
            if priority <= 0.0 || !fighting::can_recover(self.planner, world, picture.player, r) {
                continue;
            }
            let sent = match self.had(r) {
                None | Some(Told::Recover(_)) => true,
                // Its order there again straight after would undo it.
                Some(Told::Orders) if matches!(key, Key::Defend(_)) => false,
                Some(_) => {
                    priority
                        > match key {
                            Key::Explore(_) | Key::Repair(_) => self.worth(g, &self.members[g]),
                            _ => self.loss(g, m),
                        }
                }
            };
            if sent {
                units.push(r);
            }
        }
        if units.is_empty() || held || !key.unmarks() {
            return SentBack {
                units,
                whole: false,
            };
        }
        let able = |r: usize| fighting::recovers(world, r);
        let left: f32 = (on.iter())
            .filter(|&&(_, r)| able(r) && !units.contains(&r))
            .map(|&(_, r)| combat_value(world, Piece::Organization(r)))
            .sum();
        let enemy = region.map_or(0.0, |at| picture.enemy[at] + picture.enemy_static[at]);
        let advantage = (self.planner.ego().goal_engine.offensive_cv).cv_advantage_target;
        let whole = left < enemy * advantage;
        if whole {
            units = on.iter().map(|&(_, r)| r).filter(|&r| able(r)).collect();
        }
        SentBack { units, whole }
    }

    /// What each organization on goal `g` has had on it, once it has sent
    /// `back` those units and given the rest its orders.
    fn told(&self, g: usize, back: &SentBack) -> Vec<(usize, Told)> {
        let world = self.picture.world;
        let key = &self.goals[g].key;
        let told = |r: usize| {
            let had = self.had(r).cloned();
            let sent = back.units.contains(&r) || matches!(key, Key::Recover(_));
            match (had, key) {
                (None, _) if sent => Some(fighting::recovering(world, r)),
                (had, _) if sent || back.whole => had,
                (None, Key::Defend(_)) => Some(Told::Orders),
                (_, key) if key.unmarks() => Some(Told::Orders),
                (had, _) => had,
            }
        };
        organizations(&self.members[g])
            .filter_map(|(_, r)| Some((r, told(r)?)))
            .collect()
    }

    /// The orders that carry out goal `g`, an explore goal's at `explore`,
    /// those the match would take, and what it sends an air attack on, if
    /// it does. Those it sends `back` to recover are given theirs apart.
    fn orders_for(
        &self,
        g: usize,
        explore: Option<usize>,
        back: &SentBack,
    ) -> (Vec<Command>, Option<Piece>) {
        if back.whole {
            return (Vec::new(), None);
        }
        let (picture, goal) = (self.picture, &self.goals[g]);
        let world = picture.world;
        let mut given: Vec<Command> = Vec::new();
        let mut sent_at = None;
        match &goal.work {
            Work::Order(command) => given.push(command.clone()),
            Work::Orders(commands) => given.extend(commands.iter().cloned()),
            Work::Pack { building } => given.push(Command::Pack {
                building: *building,
            }),
            // Sent apart, a gift once what's left for it is known.
            Work::Gift { .. } | Work::Recover { .. } | Work::GiveThing { .. } => {}
            Work::Sent {
                organization,
                order,
                ..
            } => {
                let order = (order.iter()).filter(|_| !back.units.contains(organization));
                given.extend(order.cloned());
            }
            Work::Replace {
                organization,
                recruit,
            } => {
                given.push(Command::Disband {
                    organization: *organization,
                });
                given.push(recruit.clone());
            }
            Work::Force { .. } | Work::Bombard { .. } | Work::Repair { .. } => {
                for (_, r) in organizations(&self.members[g]) {
                    // A region's defence orders neither one marked as
                    // retreating nor one reacting gave a target.
                    let otherwise = matches!(goal.key, Key::Defend(_))
                        && matches!(self.had(r), Some(Told::Recover(_) | Told::Target));
                    if otherwise || back.units.contains(&r) {
                        continue;
                    }
                    given.extend(unit_orders(
                        self.planner,
                        world,
                        &goal.key,
                        &goal.work,
                        r,
                        None,
                    ));
                }
            }
            Work::Explore { .. } => {
                let to = &picture.centre(explore.expect("an explore goal's region"));
                // A plane's airfield sends recon while the plane is home and
                // the recon group ready ([computer-players#air-recon-orders]).
                //
                // [computer-players#air-recon-orders]: ../../../../docs/spec/computer-players.toml
                for &m in &self.members[g] {
                    let Member::Plane { base, berth } = m else {
                        continue;
                    };
                    if !air::plane_out(world, base, berth)
                        && world.planes_ready(base, AirJob::Recon)
                    {
                        given.push(Command::AirRecon { base, at: *to });
                    }
                }
                for (_, r) in organizations(&self.members[g]) {
                    if back.units.contains(&r) {
                        continue;
                    }
                    let to = Some(*to);
                    given.extend(unit_orders(
                        self.planner,
                        world,
                        &goal.key,
                        &goal.work,
                        r,
                        to,
                    ));
                }
            }
            Work::AirAttack { target, at, seen } => {
                // It waits to strike again whether or not the airfield
                // sends anything.
                sent_at = Some(*target);
                for &m in &self.members[g] {
                    let Member::Plane { base, .. } = m else {
                        continue;
                    };
                    if !world.airbase(base).escort {
                        given.push(Command::Escort { base, on: true });
                    }
                    given.push(Command::AirAttack {
                        base,
                        at: *at,
                        on: seen.then_some(*target),
                    });
                }
            }
        }
        // Orders the match would refuse, such as to a unit routing, are
        // left out.
        given.retain(|c| world.check(picture.player, c).is_ok());
        // Several of its regiments are ordered as a group, as a person
        // would with Group Behavior on.
        let mut ordered: Vec<usize> = given.iter().filter_map(crate::commands::ordered).collect();
        ordered.sort_unstable();
        ordered.dedup();
        if ordered.len() >= 2 {
            given = vec![Command::Group {
                orders: given,
                selection: None,
            }];
        }
        (given, sent_at)
    }

    /// The orders of the goals carried out, highest-ranked first.
    fn carry_out(mut self) -> Chosen {
        let picture = self.picture;
        let mut order: Vec<usize> = (0..self.goals.len())
            .filter(|&g| self.rank[g] > 0.0)
            .collect();
        order.sort_by(|&a, &b| self.rank[b].total_cmp(&self.rank[a]));
        let mut orders = Vec::new();
        let mut serving = HashMap::new();
        let mut carried = Vec::new();
        let mut struck = Vec::new();
        let mut gifts = Vec::new();
        let mut unpaid = Vec::new();
        let mut explored = HashMap::new();
        let mut works = HashMap::new();
        let mut recover = Vec::new();
        let mut told = HashMap::new();
        // What the goals carried out so far were paid, which a gift
        // can't give away.
        let mut paid = 0.0;
        for g in order {
            let goal = &self.goals[g];
            let mut counts = true;
            if let Work::Gift {
                to,
                amount,
                requested,
            } = goal.work
            {
                let left = picture.world.stockpile(picture.player) - paid;
                let gift = giving::gift(to, amount, left);
                // team-commands#no-goal-inertia: only a request held over
                // counts as carried out.
                counts = requested && gift.is_none();
                if counts {
                    unpaid.push((to, amount));
                }
                gifts.extend(gift);
            }
            // team-commands#computer-gives-building: what can't be given
            // now is tried again next think.
            if let Work::GiveThing {
                to,
                piece: Piece::Building(building),
                ..
            } = goal.work
            {
                let give = Command::GiveBuilding { to, building };
                gifts.extend((picture.world.check(picture.player, &give).is_ok()).then_some(give));
            }
            // An explore goal finding nowhere gives no orders, lets its
            // explorer go and doesn't count as carried out
            // ([computer-players#explore-no-region]).
            //
            // [computer-players#explore-no-region]: ../../../../docs/spec/computer-players.toml
            let explore = match &goal.work {
                Work::Explore { by_air, places, .. } => {
                    let world = picture.world;
                    let explorer = (self.members[g].iter()).find_map(|&m| match m {
                        Member::Organization(r) => Some(world.centre(r)),
                        Member::Plane { base, berth } => Some(air::plane_at(world, base, berth)),
                        Member::Building(_) => None,
                    });
                    let key = &goal.key;
                    let region = fighting::explore_region(
                        self.planner,
                        picture,
                        key,
                        *by_air,
                        places,
                        explorer,
                    );
                    let Some(region) = region else { continue };
                    explored.insert(key.clone(), region);
                    Some(region)
                }
                _ => None,
            };
            paid += goal.cost;
            for &r in &self.members[g] {
                serving.insert(r, goal.key.clone());
            }
            let place = self.place(g).or(explore);
            let back = self.sent_back(g, place);
            let from = place.map(|region| picture.centre(region));
            let goal = &self.goals[g];
            recover.extend(back.units.iter().map(|&organization| Recovery {
                organization,
                from,
                after: orders.len(),
            }));
            if let Work::Recover { organization } = goal.work {
                recover.push(Recovery {
                    organization,
                    from: None,
                    after: orders.len(),
                });
            }
            told.extend(self.told(g, &back));
            let (given, sent_at) = self.orders_for(g, explore, &back);
            log::debug!(
                "{}: {} {:?} at {:.0}, costing {:.0}, units {:?}, {} orders, recovering {:?}",
                picture.player,
                goal.key.kind(),
                goal.key,
                self.rank[g],
                goal.cost,
                self.members[g],
                given.len(),
                back.units
            );
            if counts {
                carried.push(goal.key.clone());
            }
            works.insert(goal.key.clone(), goal.work.clone());
            orders.extend(given);
            struck.extend(sent_at.map(|p| (p, orders.len())));
        }
        let settled = (self.goals.into_iter().zip(self.stored))
            .filter(|(goal, _)| goal.key.unmarks())
            .collect();
        Chosen {
            orders,
            serving,
            carried,
            struck,
            blocked: self.blocked,
            gifts,
            unpaid,
            works,
            explored,
            recover,
            told,
            settled,
        }
    }
}

/// The building a goal queues something at.
fn queue_at(goal: &Goal) -> Option<usize> {
    match &goal.work {
        Work::Order(
            Command::Commission { building, .. }
            | Command::Deliver { building, .. }
            | Command::Research { building, .. },
        )
        | Work::Replace {
            recruit: Command::Commission { building, .. } | Command::Deliver { building, .. },
            ..
        } => Some(*building),
        _ => None,
    }
}

/// The orders goal `key`, set to `work`, gives the organization at `r`
/// among its units, an explore goal's sending it to `explore` or else
/// stopping it.
pub(super) fn unit_orders(
    planner: &Planner,
    world: &crate::World,
    key: &Key,
    work: &Work,
    r: usize,
    explore: Option<[f32; 2]>,
) -> Vec<Command> {
    let organization = &world.organizations[r];
    // What it's already doing needn't be ordered again, unless a recover
    // order held for it goes out first.
    let goes_on = !planner.fighting.holds(r);
    let served = goes_on && planner.served(Member::Organization(r)) == Some(key);
    let order = match work {
        Work::Sent {
            organization: o,
            order,
            ..
        } if *o == r => order.clone(),
        Work::Force { to, approach, .. } => {
            let headed = match *approach {
                Approach::Onto(piece) => {
                    organization.order == Order::Pursue(piece)
                        || organization.task.follow == Some(piece)
                }
                _ => crate::within(world.destination(r), *to, STILL_HEADED),
            };
            (!(headed && served)).then_some(match *approach {
                Approach::Attack => Command::Attack {
                    organization: r,
                    to: *to,
                },
                Approach::Move => Command::Move {
                    organization: r,
                    to: *to,
                    facing: None,
                },
                Approach::Onto(piece) => Command::MoveOnto {
                    organization: r,
                    piece,
                },
            })
        }
        Work::Explore { .. } => match explore {
            Some(to) => {
                let again = served && crate::within(world.destination(r), to, STILL_HEADED * 4.0);
                (!again).then_some(Command::Explore {
                    organization: r,
                    to,
                })
            }
            None => Some(Command::Stop { organization: r }),
        },
        Work::Bombard { target, at, seen } => {
            let target = shelled(*target, *at, *seen);
            // A building on it would refuse the order, as it refuses a
            // person's, so it's left unordered and only holds the goal
            // ([computer-players#building-bombard-refused]).
            //
            // [computer-players#building-bombard-refused]: ../../../../docs/spec/computer-players.toml
            let already = organization.task.bombard;
            (!(goes_on && already.is_some_and(|b| b.target == target))).then_some(
                Command::Bombard {
                    organization: r,
                    target,
                },
            )
        }
        Work::Repair { piece, .. } => (!goes_on || organization.task.mending != Some(*piece))
            .then_some(Command::Repair {
                organization: r,
                piece: *piece,
            }),
        _ => None,
    };
    order.into_iter().collect()
}

/// What `n` builders, as [computer-players#builder-factor] counts them,
/// multiply a goal's worth by: 1 for one, nearing `most` with each more.
///
/// [computer-players#builder-factor]: ../../../../docs/spec/computer-players.toml
fn builder_factor(most: f32, n: usize) -> f32 {
    most - (most - 1.0) * libm::powf(0.5, n as f32 - 1.0)
}

/// The organizations among `members`, each with it as a member.
fn organizations(members: &[Member]) -> impl Iterator<Item = (Member, usize)> + '_ {
    members.iter().filter_map(|&m| match m {
        Member::Organization(r) => Some((m, r)),
        Member::Building(_) | Member::Plane { .. } => None,
    })
}

/// How unit `m` fits fight `goal` in `region`.
fn fight_fit(planner: &Planner, picture: &Picture, goal: &Goal, region: usize, m: Member) -> Fit {
    let Member::Organization(r) = m else {
        return Fit::default();
    };
    let held = planner.served(m) == Some(&goal.key);
    let distance = liking::distance_to(picture, r, region, held);
    let preference = liking::preference(planner.ego(), picture.world, goal.key.kind(), r);
    Fit {
        serves: picture.fights(r) && distance.is_some(),
        seconds: distance.and_then(|d| liking::travel_time(picture.world, r, d)),
        preference,
        combat: 0.0,
        explorer: 0.0,
    }
}

/// How unit `m` fits explore `goal`, which has no place yet, so travel
/// doesn't count ([computer-players#explorer-choice]): an organization
/// that explores, or for an air recon goal a plane its recon group flies
/// ([computer-players#air-recon-explorers]). A plane that's out stays with
/// the goal it's on.
///
/// [computer-players#explorer-choice]: ../../../../docs/spec/computer-players.toml
/// [computer-players#air-recon-explorers]: ../../../../docs/spec/computer-players.toml
fn explore_fit(planner: &Planner, picture: &Picture, goal: &Goal, by_air: bool, m: Member) -> Fit {
    let world = picture.world;
    let kept = planner.served(m) == Some(&goal.key);
    let (serves, scout, preference) = match (m, by_air) {
        (Member::Organization(r), false) => {
            let o = &world.organizations[r];
            let sight = world.rules.sights.get(&o.template).map_or(0.0, |s| s.range);
            (
                world.explores(r) && o.unpacks.is_none(),
                [o.speed, sight, world.full_value(r)],
                liking::preference(planner.ego(), world, goal.key.kind(), r),
            )
        }
        (Member::Plane { base, berth }, true) => (
            air::flies(world, base, berth, AirJob::Recon)
                && (kept || !air::plane_out(world, base, berth)),
            air::plane_scout(world, base, berth),
            liking::Preference::default(),
        ),
        _ => return Fit::default(),
    };
    let kind = fighting::explore_settings(planner.ego(), by_air);
    Fit {
        serves,
        seconds: None,
        preference,
        combat: 0.0,
        explorer: explorer_worth(kind, goal.priority, kept, scout),
    }
}

/// What an explorer with `scout`'s speed, sight radius and combat value is
/// worth to an explore goal of `priority`, `kept` from last think: nothing
/// when it can't move or see ([computer-players#explore-worth]).
///
/// [computer-players#explore-worth]: ../../../../docs/spec/computer-players.toml
fn explorer_worth(kind: &tgdata::sai::Explore, priority: f32, kept: bool, scout: [f32; 3]) -> f32 {
    let [speed, sight, combat] = scout;
    if speed <= 0.0 || sight <= 0.0 {
        return 0.0;
    }
    let term = |x: f32, mult: f32, exp: f32| libm::powf(x * mult, exp);
    let cv = term(combat, kind.cv_mult, kind.cv_exp);
    let inertia = if kept { kind.unit_inertia } else { 0.0 };
    priority
        + inertia
        + term(speed, kind.move_rate_mult, kind.move_rate_exp)
        + term(sight, kind.sight_mult, kind.sight_exp)
        + if kind.subtract_cv { -cv } else { cv }
}

/// How unit `m` fits air attack `goal`: a plane its attack group flies,
/// however far it has to go ([computer-players#air-attack-worth]). A plane
/// that's out stays with the goal it's on
/// ([computer-players#airfield-attack-group]).
///
/// [computer-players#air-attack-worth]: ../../../../docs/spec/computer-players.toml
/// [computer-players#airfield-attack-group]: ../../../../docs/spec/computer-players.toml
fn air_fit(planner: &Planner, picture: &Picture, goal: &Goal, m: Member) -> Fit {
    let Member::Plane { base, berth } = m else {
        return Fit::default();
    };
    let world = picture.world;
    if !air::flies(world, base, berth, AirJob::Offensive) {
        return Fit::default();
    }
    let kept = planner.served(m) == Some(&goal.key);
    Fit {
        serves: kept || !air::plane_out(world, base, berth),
        seconds: None,
        preference: liking::Preference::default(),
        combat: 0.0,
        explorer: 0.0,
    }
}

/// What a bombard order on `target` shells: the thing itself when it's
/// seen, else where it was last. A building is shelled where it stood
/// while it's out of sight, by the order itself.
fn shelled(target: Piece, at: [f32; 2], seen: bool) -> Shelled {
    match (target, seen) {
        (_, true) | (Piece::Building(_), false) => Shelled::Thing(target),
        (Piece::Organization(_), false) => Shelled::Place(at),
    }
}
/// For each goal, the others its fight is linked to: those on the same
/// side of an attack whose regions are near enough its own, by `steps`.
fn linked_goals(
    goals: &[Goal],
    steps: &[Option<Vec<Option<u32>>>],
    combat: &tgdata::sai::Combat,
) -> Vec<Vec<usize>> {
    let n = goals.len();
    (0..n)
        .map(|g| {
            let (Work::Force { attack, .. }, Some(steps)) = (&goals[g].work, &steps[g]) else {
                return Vec::new();
            };
            let near = |h: usize| match goals[h].work {
                Work::Force {
                    region, attack: a, ..
                } => {
                    a == *attack
                        && steps[region].is_some_and(|s| s <= combat.linked_region_distance)
                }
                _ => false,
            };
            (0..n).filter(|&h| h != g && near(h)).collect()
        })
        .collect()
}

/// What each of `all` brings to a goal.
fn member_facts(picture: &Picture, combat: &tgdata::sai::Combat, all: &[Member]) -> Vec<Facts> {
    let world = picture.world;
    (all.iter())
        .map(|&m| match m {
            Member::Organization(r) => {
                let builder = !world.buildable(r).is_empty();
                // Builders count for little in a fight.
                let share = match builder {
                    true => combat.penalty_to_builder_cv,
                    false => 1.0,
                };
                Facts {
                    strength: combat_value(world, Piece::Organization(r)) * share,
                    builder,
                    region: picture.region_of(r),
                    at: world.centre(r),
                }
            }
            Member::Plane { base, berth } => Facts {
                strength: 0.0,
                builder: false,
                region: picture.region(air::plane_at(world, base, berth)),
                at: air::plane_at(world, base, berth),
            },
            Member::Building(b) => Facts {
                strength: 0.0,
                builder: false,
                region: picture.region(world.buildings[b].position),
                at: world.buildings[b].position,
            },
        })
        .collect()
}

/// How well each of `all` fits each goal.
fn goal_fits(
    planner: &Planner,
    picture: &Picture,
    goals: &[Goal],
    all: &[Member],
    reaches: &HashMap<Member, f32>,
) -> Vec<Vec<Fit>> {
    (goals.iter())
        .map(|goal| match &goal.work {
            Work::Force { region, .. } => (all.iter())
                .map(|&m| fight_fit(planner, picture, goal, *region, m))
                .collect(),
            Work::Explore { by_air, .. } => (all.iter())
                .map(|&m| explore_fit(planner, picture, goal, *by_air, m))
                .collect(),
            Work::AirAttack { .. } => (all.iter())
                .map(|&m| air_fit(planner, picture, goal, m))
                .collect(),
            Work::Bombard { target, at, seen } => (all.iter())
                .map(|&m| bombard_fit(planner, picture, goal, (*target, *at, *seen), reaches, m))
                .collect(),
            Work::Repair { piece, at } => (all.iter())
                .map(|&m| repair_fit(planner, picture, goal, *piece, *at, m))
                .collect(),
            Work::Recover { organization } => (all.iter())
                .map(|&m| recover_fit(planner, picture, goal, *organization, m))
                .collect(),
            Work::Sent {
                organization,
                region,
                ..
            } => (all.iter())
                .map(|&m| sent_fit(planner, picture, goal, (*organization, *region), m))
                .collect(),
            work @ (Work::Pack { .. } | Work::GiveThing { .. }) => (all.iter())
                .map(|&m| match work.own() == Some(m) {
                    true => own_fit(planner, picture, goal, m),
                    false => Fit::default(),
                })
                .collect(),
            _ => Vec::new(),
        })
        .collect()
}

/// How unit `m` fits `goal`, which concerns it alone and has no place.
fn own_fit(planner: &Planner, picture: &Picture, goal: &Goal, m: Member) -> Fit {
    let (ego, world, kind) = (planner.ego(), picture.world, goal.key.kind());
    let preference = match m {
        Member::Organization(r) => liking::preference(ego, world, kind, r),
        Member::Building(b) => liking::building_preference(ego, world, kind, b),
        Member::Plane { .. } => return Fit::default(),
    };
    Fit {
        serves: true,
        preference,
        ..Fit::default()
    }
}

/// How unit `m` fits `goal`, which sends the organization at `sent` to
/// `region` and takes no other: by how long it takes to get there.
fn sent_fit(
    planner: &Planner,
    picture: &Picture,
    goal: &Goal,
    (sent, region): (usize, usize),
    m: Member,
) -> Fit {
    if m != Member::Organization(sent) {
        return Fit::default();
    }
    let world = picture.world;
    let held = planner.served(m) == Some(&goal.key);
    let Some(distance) = liking::distance_to(picture, sent, region, held) else {
        return Fit::default();
    };
    Fit {
        serves: true,
        seconds: liking::travel_time(world, sent, distance),
        preference: liking::preference(planner.ego(), world, goal.key.kind(), sent),
        combat: 0.0,
        explorer: 0.0,
    }
}

/// How unit `m` fits recover `goal`, which takes the organization at `sent`
/// alone.
fn recover_fit(planner: &Planner, picture: &Picture, goal: &Goal, sent: usize, m: Member) -> Fit {
    if m != Member::Organization(sent) {
        return Fit::default();
    }
    let world = picture.world;
    let distance = (planner.fighting.recovering_at(sent))
        .and_then(|at| picture.region(at))
        .and_then(|region| liking::distance_to(picture, sent, region, true));
    Fit {
        serves: true,
        seconds: distance.and_then(|d| liking::travel_time(world, sent, d)),
        preference: liking::preference(planner.ego(), world, goal.key.kind(), sent),
        combat: 0.0,
        explorer: 0.0,
    }
}

/// How unit `m` fits repair `goal` on `piece`, at `at`: a builder that can
/// repair it, by how long it takes to get there.
fn repair_fit(
    planner: &Planner,
    picture: &Picture,
    goal: &Goal,
    piece: Piece,
    at: [f32; 2],
    m: Member,
) -> Fit {
    let Member::Organization(r) = m else {
        return Fit::default();
    };
    let world = picture.world;
    let o = &world.organizations[r];
    if o.unpacks.is_some() || world.mend_target(r, piece).is_none() {
        return Fit::default();
    }
    let held = planner.served(m) == Some(&goal.key);
    let distance = match picture.region(at) {
        Some(region) => liking::distance_to(picture, r, region, held),
        None => Some(0.0),
    };
    let Some(distance) = distance else {
        return Fit::default();
    };
    let preference = liking::preference(planner.ego(), world, goal.key.kind(), r);
    Fit {
        serves: true,
        seconds: liking::travel_time(world, r, distance),
        preference,
        combat: 0.0,
        explorer: 0.0,
    }
}

/// How far a thing can be from each of its side's bombarders and still
/// perhaps be in reach. For an organization: its members' longest
/// bombarding reach, from the farthest of them, with room for the thing's
/// size. For a building: [`building_bombard_reach`]
/// ([computer-players#bombarder-reach]).
///
/// [computer-players#bombarder-reach]: ../../../../docs/spec/computer-players.toml
fn bombard_reaches(picture: &Picture) -> HashMap<Member, f32> {
    /// Room for the size of what's shelled, which ranges are measured to
    /// the edge of.
    const SIZE: f32 = 30.0;
    let world = picture.world;
    let organizations = (picture.organizations.iter().copied())
        .filter(|&r| world.bombards_at_all(r))
        .map(|r| {
            let centre = world.centre(r);
            let reach = (world.survivors(r))
                .filter_map(|u| {
                    let fighter = world.units[u].fighter.as_ref()?;
                    let ranges = world.ranges(u);
                    let longest = (fighter.weapons.iter().zip(ranges))
                        .filter(|(w, _)| w.bombard && !w.defends)
                        .map(|(_, range)| range)
                        .fold(0.0, f32::max);
                    Some(longest + crate::distance(centre, world.units[u].position))
                })
                .fold(0.0, f32::max);
            (Member::Organization(r), reach + SIZE)
        });
    let buildings = (picture.buildings.iter().copied())
        .filter_map(|b| Some((Member::Building(b), building_bombard_reach(world, b)?)));
    organizations.chain(buildings).collect()
}

/// How far the building at `b` reaches to bombard, centre to centre: its
/// first bombarding weapon's range, none when that's 0, as a weapon that
/// fires only on its own counts.
pub(super) fn building_bombard_reach(world: &crate::World, b: usize) -> Option<f32> {
    let t = crate::Target::Building(b);
    let weapon = (world.weapons(t).iter()).find(|w| w.bombard)?;
    if weapon.defends {
        return None;
    }
    let projectile = weapon.projectile.is_some() || weapon.flight.is_some();
    let range = crate::value::boosted_range(weapon.range, projectile, true, &world.effect(t));
    (range > 0.0).then_some(range)
}

/// How unit `m` fits bombard `goal` on a thing, at `at` and `seen` or not: an organization
/// already in reach of it, by its combat value, or a building in reach of
/// where it really is. A building stays on the goal once on it, however
/// far the target goes ([computer-players#bombarders]).
///
/// [computer-players#bombarders]: ../../../../docs/spec/computer-players.toml
fn bombard_fit(
    planner: &Planner,
    picture: &Picture,
    goal: &Goal,
    (piece, at, seen): (Piece, [f32; 2], bool),
    reaches: &HashMap<Member, f32>,
    m: Member,
) -> Fit {
    let world = picture.world;
    let target = shelled(piece, at, seen);
    let Some(&reach) = reaches.get(&m) else {
        return Fit::default();
    };
    let kind = goal.key.kind();
    match m {
        Member::Organization(r) => {
            let serves =
                crate::within(world.centre(r), at, reach) && world.bombards_from_here(r, target);
            if !serves {
                return Fit::default();
            }
            Fit {
                serves,
                seconds: None,
                preference: liking::preference(planner.ego(), world, kind, r),
                combat: combat_value(world, Piece::Organization(r)),
                explorer: 0.0,
            }
        }
        Member::Building(b) => {
            let now = world.middle(piece);
            let held = planner.served(m) == Some(&goal.key);
            if !held && !crate::within(world.buildings[b].position, now, reach) {
                return Fit::default();
            }
            Fit {
                serves: true,
                seconds: None,
                preference: liking::building_preference(planner.ego(), world, kind, b),
                combat: combat_value(world, Piece::Building(b)),
                explorer: 0.0,
            }
        }
        Member::Plane { .. } => Fit::default(),
    }
}
