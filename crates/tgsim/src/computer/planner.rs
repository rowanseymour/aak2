//! A computer player that plays by a profile: it keeps goals, weighs
//! them each time it plans, and carries out those that come out best.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use tgdata::sai::{Ego, Filter, Profile};
use tgdata::{Id, Statistic};

use super::picture::{Known, Picture, Strength};
use super::{
    Batch, ComputerPlayer, Turns, air, bombarding, choosing, delivering, economy, fighting, flares,
    giving, keeping, learning, liking, operations,
};
use crate::{Command, Piece, World};

/// How near a unit already sent somewhere has to be headed to the place a
/// goal wants it for the order not to be given again.
pub(super) const STILL_HEADED: f32 = 10.0;

/// The game seconds between thinks `seconds` apart, at least a tenth.
fn period(seconds: f32) -> f32 {
    seconds.max(0.1)
}

/// What a goal is about, which it keeps from think to think.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Key {
    /// The nth recruit of a kind this think.
    Recruit(Id, u32),
    Research(Id),
    Unpack(usize),
    Attach(usize),
    Construct(usize),
    Attack(usize),
    Defend(usize),
    /// Attacking a thing an ally flared.
    AttackThing(Piece),
    /// Defending a unit an ally flared.
    DefendThing(Piece),
    Explore(u32),
    /// The nth air recon goal.
    AirRecon(u32),
    Recover(usize),
    AirAttack(Piece),
    Bombard(Piece),
    GeneralPower,
    Repair(usize),
    Pack(usize),
    Destroy(Piece),
    /// Giving money to the side with this id.
    Give(u32),
    /// Giving the side with this id the thing it asked for, as that was
    /// when it asked.
    GiveThing(u32, Piece),
}

impl Key {
    /// The goal id its mood goes by, such as `RECRUIT`.
    pub(super) fn kind(&self) -> &'static str {
        match self {
            Key::Recruit(..) => "RECRUIT",
            Key::Research(_) => "RESEARCH",
            Key::Unpack(_) => "UNPACK",
            Key::Attach(_) => "ATTACH",
            Key::Construct(_) => "CONSTRUCT",
            Key::Attack(_) => "ATTACK_REGION",
            Key::Defend(_) => "DEFEND_REGION",
            Key::AttackThing(_) => "ATTACK_ACTOR",
            Key::DefendThing(_) => "DEFEND_ACTOR",
            Key::Explore(_) | Key::AirRecon(_) => "EXPLORE",
            Key::Recover(_) => "RECOVER",
            Key::AirAttack(_) => "AIR_ATTACK",
            Key::Bombard(_) => "BOMBARD",
            Key::GeneralPower => "GENERAL_POWER",
            Key::Repair(_) => "REPAIR",
            Key::Pack(_) => "PACK",
            Key::Destroy(_) => "DESTROY",
            Key::Give(_) => "GIVE_RESOURCES",
            Key::GiveThing(..) => "GIVE_ACTOR",
        }
    }

    /// Whether a goal carried out last think keeps its random amount and
    /// gets the inertia: all but a destroy goal, weighed afresh each think.
    fn keeps_inertia(&self) -> bool {
        !matches!(self, Key::Destroy(_))
    }

    /// Whether the goal's orders end the mark of a unit retreating
    /// ([computer-players#retreat-mark]).
    ///
    /// [computer-players#retreat-mark]: ../../../../docs/spec/computer-players.toml
    pub(super) fn unmarks(&self) -> bool {
        matches!(
            self,
            Key::Attack(_) | Key::AttackThing(_) | Key::Construct(_) | Key::Unpack(_)
        )
    }

    /// Whether a change of mood replaces the goal with a new one, made
    /// from the new mood's numbers ([computer-players#mood-change]).
    ///
    /// [computer-players#mood-change]: ../../../../docs/spec/computer-players.toml
    fn remade_by_mood(&self) -> bool {
        matches!(self, Key::Explore(_) | Key::AirRecon(_) | Key::GeneralPower)
    }
}

/// What serves a goal: an organization, a building, or a plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Member {
    Organization(usize),
    /// The building at this index itself, as a bombarder or to give away.
    Building(usize),
    /// The plane in this place in the stock of this airfield or carrier.
    Plane {
        base: crate::Target,
        berth: usize,
    },
}

/// A goal as one planning think weighs it.
#[derive(Debug, Clone)]
pub(super) struct Goal {
    pub key: Key,
    pub priority: f32,
    /// The money it takes.
    pub cost: f32,
    pub work: Work,
}

/// How a fighting goal's units are sent to its place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Approach {
    /// Taking on every enemy they come across on the way.
    Attack,
    /// A plain move.
    Move,
    /// Onto the thing there, attacking it if they can.
    Onto(Piece),
}

/// What carrying a goal out takes.
#[derive(Debug, Clone)]
pub(super) enum Work {
    /// An order for no unit of its own, such as to recruit.
    Order(Command),
    /// Orders for no unit of its own, such as to use operations.
    Orders(Vec<Command>),
    /// One particular organization, given its recover orders. Its priority
    /// is no part of its worth ([computer-players#recover-worth]).
    ///
    /// [computer-players#recover-worth]: ../../../../docs/spec/computer-players.toml
    Recover { organization: usize },
    /// The builder or truck `organization` sent to `region` with this order,
    /// or left at the work it's already on, which adds `bonus` to the goal's
    /// worth.
    Sent {
        organization: usize,
        region: usize,
        order: Option<Command>,
        bonus: f32,
    },
    /// One particular organization disbanded to make room for what
    /// `recruit` recruits, which is ordered with it.
    Replace {
        organization: usize,
        recruit: Command,
    },
    /// Fighting units gathered at `to` in `region`, as many as `strength`
    /// asks for, each sent there as `approach` has it.
    Force {
        region: usize,
        to: [f32; 2],
        attack: bool,
        approach: Approach,
        strength: Wanted,
    },
    /// Money given to the ally `to`: `amount`, as much as is left once
    /// the goals above it are paid for. `requested` if `to` asked for it.
    Gift {
        to: u32,
        amount: f32,
        requested: bool,
    },
    /// One particular building, packed up.
    Pack { building: usize },
    /// What the ally `to` asked for, given if it's a building that can be.
    /// It takes `member`, the thing itself, where that's something the
    /// player puts to work.
    GiveThing {
        to: u32,
        piece: Piece,
        member: Option<Member>,
    },
    /// The explore goal's explorer, sent to explore the best of `places`
    /// for it: an organization, or `by_air` a plane its recon groups fly.
    Explore {
        by_air: bool,
        places: fighting::Places,
    },
    /// An airfield's attack group, sent at `target`, aimed at `at`: the
    /// target itself when it's seen, else where it was last.
    AirAttack {
        target: Piece,
        at: [f32; 2],
        seen: bool,
    },
    /// A bombarder already in reach of `target`, given the bombard order on
    /// it, or where it was last seen when it isn't.
    Bombard {
        target: Piece,
        at: [f32; 2],
        seen: bool,
    },
    /// A builder that can repair `piece`, which stands at `at`, given the
    /// repair order on it.
    Repair { piece: Piece, at: [f32; 2] },
}

impl Work {
    /// The one thing the goal concerns and takes, where it's worth its
    /// priority with it and nothing without
    /// ([computer-players#unit-specific-goals]).
    ///
    /// [computer-players#unit-specific-goals]: ../../../../docs/spec/computer-players.toml
    pub fn own(&self) -> Option<Member> {
        match *self {
            Work::Pack { building } => Some(Member::Building(building)),
            Work::GiveThing { member, .. } => member,
            _ => None,
        }
    }
}

/// How much strength a fight wants, and how much its worth grows with it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Wanted {
    pub target: f32,
    pub enough: f32,
    pub exponent: f32,
    pub over: f32,
    /// Strength of its own it has there without units on the goal.
    pub given: f32,
    /// Its allies' strength there, which adds to the fight's worth but
    /// never fills it.
    pub allied: f32,
}

impl Wanted {
    /// Whether a fight with strength `c` of its units on it wants more.
    pub fn short(&self, c: f32) -> bool {
        c + self.given < self.target
    }

    /// What a goal's priority is multiplied by with strength `c` of its
    /// units on it.
    pub fn factor(&self, c: f32) -> f32 {
        let c = c + self.given + self.allied;
        if c < self.target {
            libm::powf(c / self.target, self.exponent)
        } else if c >= self.enough || self.enough <= self.target {
            self.over
        } else {
            1.0 + (self.over - 1.0) * (c - self.target) / (self.enough - self.target)
        }
    }
}

/// `priority` as `ego` weights goals of `kind`: 0 if that's below their
/// minimum.
pub(super) fn weighted(ego: &Ego, kind: &str, priority: f32) -> f32 {
    let Some(w) = ego.goal_engine.weights(kind) else {
        return priority;
    };
    match priority * w.multiplier + w.bonus {
        p if p < w.minimum => 0.0,
        p => p,
    }
}

/// What `filter`'s statistic stands at for the side `picture` is of, or
/// `None` for one it doesn't keep, which doesn't rule a mood out.
// computer-players#filter-stat
fn statistic(picture: &Picture, filter: &Filter) -> Option<f32> {
    match filter.statistic.as_ref()? {
        Statistic::Rate(resource) => Some(picture.rate(resource.as_str())),
        Statistic::Favorite => {
            let stat = filter.stat.as_ref().map_or("", Id::as_str);
            log::error!("a mood filter's statistic {stat} is a favourite, with no number");
            Some(-1.0)
        }
        Statistic::Count | Statistic::Production(_) | Statistic::Score => None,
    }
}

/// A planner's mood, from [`Planner::held_ego`].
pub(super) struct HeldEgo {
    profile: Arc<Profile>,
    mood: usize,
}

impl std::ops::Deref for HeldEgo {
    type Target = Ego;

    fn deref(&self) -> &Ego {
        &self.profile.moods[self.mood]
    }
}

/// A computer player that plays by a profile from the data.
pub struct Planner {
    profile: Arc<Profile>,
    /// Its current mood, by index into the profile's.
    mood: usize,
    rng: u64,
    /// The game time of its next plan and reaction.
    next_plan: f32,
    next_react: f32,
    /// The share of a period early its second plan comes.
    stagger: f32,
    planned: u32,
    reacted: bool,
    /// The game time it first thought.
    since: Option<f32>,
    /// The random amount each goal carried out last think had.
    carried: HashMap<Key, f32>,
    /// The random amount each goal weighed at its last planning think has.
    pending: HashMap<Key, f32>,
    /// The goal each unit served last think.
    serving: HashMap<Member, Key>,
    /// What each goal carried out last planning think set its units to.
    works: HashMap<Key, Work>,
    /// The last plan's goals that reacting may look at again, each with its
    /// stored worth.
    settled: Vec<(Goal, f32)>,
    /// The enemy things it saw.
    known: Vec<Known>,
    /// Its picture of strength, and which of the machine's refreshes it's
    /// from.
    strength: Option<(u64, Strength)>,
    /// What each kind of goal keeps from think to think, which only its
    /// own module changes.
    pub(super) flares: flares::Flares,
    pub(super) economy: economy::Memory,
    pub(super) delivering: delivering::Memory,
    pub(super) fighting: fighting::Memory,
    pub(super) air: air::Memory,
    pub(super) operations: operations::Memory,
    pub(super) keeping: keeping::Memory,
    pub(super) learning: learning::Memory,
    pub(super) giving: giving::Memory,
    news: News,
    /// Whether its last choice of mood found none whose filters hold.
    no_mood: bool,
}

/// What it watches for early in a match, to plan out of turn when it
/// changes (computer-players#early-immediate-thinks).
#[derive(Debug, Default)]
struct News {
    /// The ids of its buildings going up.
    going_up: BTreeSet<u32>,
    /// How many tiles it had explored.
    explored: Option<usize>,
}

impl News {
    /// Whether one of `player`'s buildings has been finished, or its units
    /// have seen ground they hadn't, since it last looked.
    fn came(&mut self, world: &World, player: u32) -> bool {
        let mine = (world.buildings.iter()).filter(|b| b.owner == player && !b.gone());
        let (going_up, up): (Vec<_>, Vec<_>) = mine.partition(|b| b.constructing);
        let finished = up.iter().any(|b| self.going_up.contains(&b.id));
        self.going_up = going_up.iter().map(|b| b.id).collect();
        let explored = world.explored_tiles(player);
        let seen = self.explored.is_some_and(|before| explored > before);
        self.explored = Some(explored);
        finished || seen
    }
}

impl Planner {
    /// A computer player playing by `profile`, drawing its chances from
    /// `seed`, its plans after the first coming `stagger` of a period
    /// early so that several don't plan together.
    pub fn new(profile: Arc<Profile>, seed: u64, stagger: f32) -> Planner {
        Planner {
            profile,
            mood: 0,
            rng: seed | 1,
            next_plan: 0.0,
            next_react: 0.0,
            stagger: stagger.clamp(0.0, 1.0),
            planned: 0,
            reacted: false,
            since: None,
            carried: HashMap::new(),
            pending: HashMap::new(),
            serving: HashMap::new(),
            works: HashMap::new(),
            settled: Vec::new(),
            known: Vec::new(),
            strength: None,
            flares: Default::default(),
            economy: Default::default(),
            delivering: Default::default(),
            fighting: Default::default(),
            air: Default::default(),
            operations: Default::default(),
            keeping: Default::default(),
            learning: Default::default(),
            giving: Default::default(),
            news: Default::default(),
            no_mood: false,
        }
    }

    /// The goal `m` served last think.
    pub(super) fn served(&self, m: Member) -> Option<&Key> {
        self.serving.get(&m)
    }

    /// The enemy things it knew of at its last planning think.
    pub(super) fn known(&self) -> &[Known] {
        &self.known
    }

    /// The goal the organization at `r` served last think.
    pub(super) fn serving_of(&self, r: usize) -> Option<&Key> {
        self.served(Member::Organization(r))
    }

    /// The organizations that served a goal last think, in no order.
    pub(super) fn serving_organizations(&self) -> impl Iterator<Item = usize> + '_ {
        self.serving.keys().filter_map(|m| match *m {
            Member::Organization(r) => Some(r),
            Member::Building(_) | Member::Plane { .. } => None,
        })
    }

    /// Has `m` serve `key`, as though it had last think.
    pub(super) fn serve(&mut self, m: Member, key: Key) {
        if self.served(m) != Some(&key)
            && let Member::Organization(r) = m
        {
            self.fighting.forget(r);
        }
        self.serving.insert(m, key);
    }

    /// Takes `m` off the goal it serves, if any.
    pub(super) fn release(&mut self, m: Member) {
        self.serving.remove(&m);
    }

    /// Has goal `key` count as carried out at its last planning think.
    #[cfg(test)]
    pub(super) fn carry(&mut self, key: Key) {
        self.carried.insert(key, 0.0);
    }

    /// Whether goal `key` was carried out at its last planning think.
    pub(super) fn carried_out(&self, key: &Key) -> bool {
        self.carried.contains_key(key)
    }

    /// Has goal `key` count as carried out from now on, keeping its random
    /// amount if it was already.
    pub(super) fn keep_carried(&mut self, key: Key) {
        self.carried.entry(key).or_insert(0.0);
    }

    /// What goal `key`, carried out at its last planning think, set its
    /// units to.
    pub(super) fn carried_work(&self, key: &Key) -> Option<&Work> {
        self.works.get(key)
    }

    /// The last plan's goals that reacting may look at again, each with its
    /// stored worth.
    pub(super) fn settled(&self) -> &[(Goal, f32)] {
        &self.settled
    }

    /// The match as it stands between plans, with strength as last
    /// refreshed, if it has been.
    pub(super) fn picture_between<'w>(&self, world: &'w World, player: u32) -> Option<Picture<'w>> {
        let (_, strength) = self.strength.as_ref()?;
        let mut known = self.known.clone();
        Some(Picture::with(world, player, &mut known, strength.clone()))
    }

    /// Weighs its strength as `world` stands.
    #[cfg(test)]
    pub(super) fn refresh_strength(&mut self, world: &World, player: u32) {
        let strength = Strength::weigh(world, player, Default::default(), &|_| 1.0);
        self.strength = Some((0, strength));
    }

    /// Every mood of its profile.
    pub(super) fn moods(&self) -> &[Ego] {
        &self.profile.moods
    }

    pub(super) fn explored_share(&self) -> f32 {
        self.profile.explored_share
    }

    pub(super) fn sends_air_attacks(&self) -> bool {
        self.profile.sends_air_attacks
    }

    /// The mood it's in.
    pub(super) fn ego(&self) -> &Ego {
        &self.profile.moods[self.mood]
    }

    /// The mood it's in, held apart from it so it can change while that's
    /// read.
    pub(super) fn held_ego(&self) -> HeldEgo {
        HeldEgo {
            profile: self.profile.clone(),
            mood: self.mood,
        }
    }

    /// The id of the mood it's in.
    pub fn mood(&self) -> Option<&Id> {
        self.profile.moods.get(self.mood)?.ids.as_ref()
    }

    /// A number from 0 up to 1.
    pub(super) fn chance(&mut self) -> f32 {
        // xorshift64*
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 40) as f32 / (1u64 << 24) as f32
    }

    /// A random amount from 0 up to `most`.
    pub(super) fn fuzz(&mut self, most: f32) -> f32 {
        self.chance() * most.max(0.0)
    }

    /// Keeps its mood while the mood's filters hold, else picks another
    /// whose filters do.
    // computer-players#mood-filters
    fn choose_mood(&mut self, picture: &Picture) {
        let fits = |ego: &Ego| {
            ego.filters.item.iter().all(|f| {
                let Some(value) = statistic(picture, f) else {
                    return true;
                };
                f.min <= value && value <= f.max
            })
        };
        self.no_mood = false;
        if fits(self.ego()) {
            return;
        }
        let profile = self.profile.clone();
        let mut best: Option<(usize, f32)> = None;
        for (i, ego) in profile.moods.iter().enumerate() {
            if !fits(ego) {
                continue;
            }
            let score = ego.priority + self.fuzz(profile.ego_fuzziness);
            if best.is_none_or(|(_, b)| score > b) {
                best = Some((i, score));
            }
        }
        match best {
            Some((i, _)) => self.mood = i,
            None => {
                self.mood = 0;
                self.no_mood = true;
            }
        }
    }

    /// Replaces the goals a change of mood remakes: they start with no
    /// units, no region explored last and no inertia.
    fn new_mood(&mut self) {
        for (m, _) in self.serving.extract_if(|_, k| k.remade_by_mood()) {
            if let Member::Organization(r) = m {
                self.fighting.forget(r);
            }
        }
        self.carried.retain(|k, _| !k.remade_by_mood());
        self.fighting.new_mood();
    }

    /// One planning think's orders, and its gifts to allies, which go
    /// apart from them.
    fn plan(
        &mut self,
        world: &World,
        player: u32,
        strength: Strength,
    ) -> (Vec<Command>, Vec<Command>) {
        let mut picture = Picture::with(world, player, &mut self.known, strength);
        let was = self.mood;
        self.choose_mood(&picture);
        if self.mood != was {
            self.new_mood();
        }
        picture.side_centre = fighting::side_centre(self, &picture);
        let since = self.since.unwrap_or(world.time);
        let obey = self.ego().goal_engine.team_commands.obey_flare_priority;
        self.flares.heed(&picture, since, obey);
        self.fighting.keep_told(&picture.organizations);
        self.fighting.remember_strength(&picture);
        log::debug!(
            "{player}: plans in {:?}, with {:.0} and {:.0} a minute",
            self.mood(),
            world.stockpile(player),
            picture.money_rate()
        );
        operations::keep_explored(self, &picture);
        let mut goals = Vec::new();
        goals.extend(economy::goals(self, &picture));
        goals.extend(fighting::goals(self, &picture));
        goals.extend(air::goals(self, &picture));
        goals.extend(bombarding::goals(self, &picture));
        goals.extend(operations::goals(self, &picture));
        goals.extend(keeping::goals(self, &picture));
        goals.extend(giving::goals(self, &picture));
        self.fighting.keep_looking(&picture, &goals);
        self.weigh(&mut goals);
        self.delivering.remember(&goals);
        let (mut orders, gifts) = self.choose(&picture, goals);
        orders.truncate(self.profile.max_ge_commands);
        (orders, gifts)
    }

    /// Changes each goal's priority by its mood's weights and adds its
    /// random amount, dropping the idle, highest first.
    fn weigh(&mut self, goals: &mut Vec<Goal>) {
        let ego = self.held_ego();
        let (engine, settings) = (&ego.goal_engine, &ego.goal_engine.general_settings);
        goals.retain(|g| g.priority > 0.0);
        self.pending.clear();
        for goal in goals.iter_mut() {
            let (mut fuzziness, mut inertia) = (settings.fuzziness, settings.goal_inertia);
            goal.priority = weighted(&ego, goal.key.kind(), goal.priority);
            if let Some(w) = engine.weights(goal.key.kind()) {
                if w.fuzziness >= 0.0 {
                    fuzziness = w.fuzziness;
                }
                if w.inertia >= 0.0 {
                    inertia = w.inertia;
                }
            }
            if goal.priority <= 0.0 {
                continue;
            }
            // A goal carried out last think keeps its random amount, with
            // the inertia on top.
            let carried = (self.carried.get(&goal.key)).filter(|_| goal.key.keeps_inertia());
            let (random, kept) = match carried {
                Some(&kept) => (kept, inertia),
                None => (self.fuzz(fuzziness), 0.0),
            };
            goal.priority += random + kept;
            self.pending.insert(goal.key.clone(), random);
        }
        goals.retain(|g| g.priority > 0.0);
        goals.sort_by(|a, b| b.priority.total_cmp(&a.priority));
    }

    /// Shares units out among the goals and carries out those that come
    /// out best: the orders they give.
    pub(super) fn choose(
        &mut self,
        picture: &Picture,
        goals: Vec<Goal>,
    ) -> (Vec<Command>, Vec<Command>) {
        let chosen = choosing::choose(self, picture, goals);
        self.carried = (chosen.carried.into_iter())
            .filter_map(|k| Some((k.clone(), *self.pending.get(&k)?)))
            .collect();
        self.serving = chosen.serving;
        self.works = chosen.works;
        self.settled = chosen.settled;
        self.fighting.explored(chosen.explored);
        self.fighting.told(chosen.told);
        self.giving.hold(chosen.unpaid);
        // computer-players#recover-orders-held
        let mut orders = self.fighting.take_held();
        orders.retain(|c| picture.world.check(picture.player, c).is_ok());
        // Where each unit recovers is chosen as its orders come up, those of
        // the goals above having gone first.
        let mut recover = chosen.recover.into_iter().peekable();
        // How many orders go out up to each of those chosen.
        let mut up_to = vec![orders.len()];
        for (i, order) in chosen.orders.into_iter().enumerate() {
            while let Some(recovery) = recover.next_if(|r| r.after <= i) {
                orders.extend(self.recovery_order(picture, &recovery));
            }
            orders.push(order);
            up_to.push(orders.len());
        }
        for recovery in recover {
            orders.extend(self.recovery_order(picture, &recovery));
        }
        // What's cut from the orders given wasn't sent.
        let given = self.profile.max_ge_commands;
        let struck = (chosen.struck.into_iter()).filter(|&(_, n)| up_to[n] <= given);
        let ego = self.held_ego();
        (self.air).sent(&ego, picture.world.time, struck.map(|(p, _)| p));
        for region in chosen.blocked {
            let flare = self.way_blocked(picture, region);
            log::debug!("{}: way blocked at region {region}", picture.player);
            self.flares.place(flare, picture.world.time);
        }
        (orders, chosen.gifts)
    }

    /// The order carrying out `recovery`, if it takes one the match would
    /// accept.
    fn recovery_order(
        &mut self,
        picture: &Picture,
        recovery: &choosing::Recovery,
    ) -> Option<Command> {
        let (world, player) = (picture.world, picture.player);
        let r = recovery.organization;
        fighting::recover_order(self, world, player, r, false, recovery.from)
            .filter(|c| world.check(player, c).is_ok())
    }

    /// The random amount goal `key` has in the plan under way, or had in
    /// the last.
    pub(super) fn random(&self, key: &Key) -> f32 {
        self.pending.get(key).copied().unwrap_or(0.0)
    }

    /// Its own flare to attack `region`, which blocks a way to an attack:
    /// at a share of what the best target it knows there is worth.
    fn way_blocked(&self, picture: &Picture, region: usize) -> flares::Own {
        let engine = &self.ego().goal_engine;
        let n = &engine.internal_flares;
        let best = (picture.known.iter())
            .filter(|k| picture.region(k.at) == Some(region))
            .map(|k| fighting::piece_worth(self.ego(), picture, k.piece, liking::Parts::TARGET))
            .fold(0.0f32, f32::max);
        let priority = match best * n.occluded_target_flare_priority_mult {
            p if p > 0.0 => p,
            _ => engine.team_commands.obey_flare_priority,
        };
        let world = picture.world;
        flares::Own {
            asks: flares::Asks::Attack,
            on: None,
            at: picture.centre(region),
            priority,
            additive: false,
            ends: world.time + n.occluded_target_flare_duration,
        }
    }

    /// Whether it's early enough in the match for `player` to plan out of
    /// turn on news (computer-players#early-immediate-thinks): if not, it
    /// forgets what it watched, so it starts afresh should that change.
    /// `window` is the most settlements it may hold and the game time it
    /// must be under.
    fn early(&mut self, world: &World, player: u32, (most, until): (usize, f32)) -> bool {
        // A settlement is held by whoever holds its centre now.
        let held =
            |id| (world.buildings.iter()).any(|b| b.id == id && b.owner == player && !b.gone());
        let settlements = (world.settlements.iter())
            .filter(|s| held(s.centre))
            .count();
        let early = settlements <= most && world.time < until;
        if !early {
            self.news = News::default();
        }
        early
    }

    /// The period between plans, in game seconds.
    fn plan_period(&self) -> f32 {
        period(self.ego().goal_engine.general_settings.think_frequency)
    }

    fn react_period(&self) -> f32 {
        period(self.ego().reactive_ai.think_frequency)
    }

    /// A think's `orders`, to begin going `wait` seconds after it.
    fn batch(&self, orders: Vec<Command>, wait: f32) -> Batch {
        Batch {
            orders,
            wait,
            step: self.profile.command_max_delay,
            most: self.profile.command_max_total_delay,
        }
    }
}

impl ComputerPlayer for Planner {
    fn think(&mut self, world: &World, player: u32, turns: &mut Turns) -> Vec<Batch> {
        // It begins once it's first asked, switched off or not, and sees
        // what happens all the while.
        self.since.get_or_insert(world.time);
        // With no moods it has no numbers, so watches with the defaults.
        let ego = self.profile.moods.get(self.mood);
        let numbers = ego
            .map(|e| e.goal_engine.internal_flares.clone())
            .unwrap_or_default();
        self.flares.watch(world, player, &numbers);
        self.keeping.watch(world, player);
        self.giving.watch(world, player);
        if let Some(ego) = ego {
            self.learning.watch(world, player, &ego.learning);
        }
        let window = ego.map(|e| {
            let settings = &e.goal_engine.general_settings;
            let most = settings.immediate_think_on_build_max_settlements;
            (most as usize, settings.immediate_think_on_build_max_time)
        });
        // Switched off, it forgets nothing, and carries on once it's back.
        let lost = world.outcome(player) == crate::Outcome::Lost;
        let off = !world.computer_may_play(player) || (lost && self.profile.stops_when_lost);
        if self.profile.moods.is_empty() || world.regions.regions.is_empty() {
            return Vec::new();
        }
        // Switched off, its strength is still refreshed with everyone's.
        let every = self.profile.strength_refresh;
        let refreshes = turns.refreshes(world.time, every, self.profile.plan_gap);
        if self.strength.as_ref().is_none_or(|(n, _)| *n != refreshes) {
            let (learnt, settings) = (&self.learning, &self.profile.moods[self.mood].learning);
            let enemy = |p| learnt.enemy_factor(p, world.time, settings);
            let analysis = self.profile.moods[self.mood].map_analysis;
            let strength = Strength::weigh(world, player, analysis, &enemy);
            self.strength = Some((refreshes, strength));
            self.fighting.note_fixed(world);
        }
        if off {
            // What happens meanwhile isn't news once it's back.
            self.news = News::default();
            return Vec::new();
        }
        let news =
            window.is_some_and(|w| self.early(world, player, w) && self.news.came(world, player));
        let now = world.time;
        let gap = self.profile.plan_gap;
        let mut batches = Vec::new();
        let first = self.planned == 0;
        if news && !first {
            turns.plans.hurry(player, now, gap);
        }
        if turns.plans.may(player, self.next_plan, now, first) {
            let strength = self.strength.as_ref().map(|(_, s)| s.clone());
            let strength = strength.expect("strength is weighed before any plan");
            let (orders, gifts) = self.plan(world, player, strength);
            if self.no_mood {
                turns.found_no_mood(&self.profile.name);
            }
            // team-commands#gift-sent-at-once
            if !gifts.is_empty() {
                batches.push(Batch::at_once(gifts));
            }
            let wait = self.ego().goal_engine.general_settings.reaction_time;
            batches.push(self.batch(orders, wait));
            let period = self.plan_period();
            self.next_plan = now + period;
            if first {
                self.next_plan -= period * self.stagger;
            }
            turns.plans.came(player, now, self.next_plan, gap);
            self.planned += 1;
        }
        let gap = self.profile.react_gap;
        let first = !self.reacted;
        if turns.reactions.may(player, self.next_react, now, first) {
            let mut orders = fighting::react(self, world, player);
            orders.truncate(self.profile.max_rai_commands);
            let wait = self.ego().reactive_ai.reaction_time;
            batches.push(self.batch(orders, wait));
            self.next_react = now + self.react_period();
            turns.reactions.came(player, now, self.next_react, gap);
            self.reacted = true;
        }
        batches
    }
}
