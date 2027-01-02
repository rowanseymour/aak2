//! A computer player that plays by a profile: it keeps goals, weighs
//! them each time it plans, and carries out those that come out best.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use data::sai::{Ego, Filter, Filters, GoalEngine, Profile};
use data::{FogSetting, Id, Statistic};

use super::picture::{Known, Picture, Strength};
use super::{
    Batch, ComputerPlayer, Turns, air, bombarding, choosing, delivering, economy, fighting, flares,
    giving, heroes, keeping, learning, operations, structures, upgrading,
};
use crate::{Command, Piece, Seen, Target, World};

/// How near a unit already sent somewhere has to be headed to the place a
/// goal wants it for the order not to be given again.
pub(super) const STILL_HEADED: f32 = 10.0;

/// The least strength a goal's worth is reckoned with.
const LEAST_STRENGTH: f32 = 0.01;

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
    /// A structure for the settlement of this id.
    Build(u32, Id),
    /// Upgrading the building at this index into one of this template.
    Upgrade(usize, Id),
    /// A company for a hero that leads none, and a better one for one that
    /// does.
    AttachHero(Id),
    MoveHero(Id),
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
            Key::Build(..) => "BUILD",
            Key::Upgrade(..) => "UPGRADE",
            Key::AttachHero(_) => "ATTACH_HERO",
            Key::MoveHero(_) => "MOVE_HERO",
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
    /// A plain move.
    Move,
    /// Onto the thing there, attacking it if they can.
    Onto(Piece),
    /// To guard the place.
    Guard,
    /// To guard the thing there.
    GuardPiece(Piece),
}

impl Approach {
    /// The order sending the organization at `r` to `to`.
    pub fn order(self, r: usize, to: [f32; 2]) -> Command {
        match self {
            Approach::Move => Command::Move {
                organization: r,
                to,
                facing: None,
            },
            Approach::Onto(piece) => Command::MoveOnto {
                organization: r,
                piece,
            },
            Approach::Guard => Command::Guard {
                organization: r,
                to,
                facing: None,
            },
            Approach::GuardPiece(piece) => Command::GuardPiece {
                organization: r,
                piece,
            },
        }
    }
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
    /// Building or unpacking in `region`, by any of the builders or the
    /// truck in `workers` and what escorts them, all given `order`
    /// ([computer-players#escort-orders]).
    ///
    /// [computer-players#escort-orders]: ../../../../docs/spec/computer-players.toml
    Sent {
        workers: Vec<usize>,
        region: usize,
        order: Command,
        /// Those of `workers` carrying the order out already.
        busy: Vec<usize>,
        /// What having one of `busy` on it adds to the goal's worth.
        bonus: f32,
        /// The strength it wants on it, if any
        /// ([computer-players#construct-escorts]).
        ///
        /// [computer-players#construct-escorts]: ../../../../docs/spec/computer-players.toml
        strength: Option<Wanted>,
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
        /// Whether it's an attack on a settlement with places for walls.
        walled: bool,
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
    /// it.
    Bombard { target: Piece },
    /// A builder that can repair `piece`, which stands at `at`, given the
    /// repair order on it.
    Repair { piece: Piece, at: [f32; 2] },
}

impl Work {
    /// The one thing the goal concerns and takes, but for a recover goal's
    /// ([computer-players#unit-specific-goals]).
    ///
    /// [computer-players#unit-specific-goals]: ../../../../docs/spec/computer-players.toml
    pub fn own(&self) -> Option<Member> {
        match *self {
            Work::Pack { building } => Some(Member::Building(building)),
            Work::GiveThing { member, .. } => member,
            Work::Replace { organization, .. } => Some(Member::Organization(organization)),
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
    /// units on it ([computer-players#strength-worth-curve]), whose `mix`
    /// multiplies its own strength ([computer-players#mixed-forces]).
    ///
    /// [computer-players#strength-worth-curve]: ../../../../docs/spec/computer-players.toml
    /// [computer-players#mixed-forces]: ../../../../docs/spec/computer-players.toml
    pub fn factor(&self, c: f32, mix: f32) -> f32 {
        let c = ((c + self.given) * mix + self.allied).max(LEAST_STRENGTH);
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
        Statistic::Favorite(_) => {
            let stat = filter.stat.as_ref().map_or("", Id::as_str);
            log::error!("a filter's statistic {stat} is a favourite, with no number");
            Some(-1.0)
        }
        kept => picture.world.statistic(picture.player, kept),
    }
}

/// Whether the side's statistics lie within all of `filters`' items.
pub(super) fn within(picture: &Picture, filters: &Filters) -> bool {
    filters.item.iter().all(|f| {
        let value = statistic(picture, f);
        value.is_none_or(|value| f.min <= value && value <= f.max)
    })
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
    /// The share of a period early its second plan and reaction come.
    stagger: f32,
    planned: u32,
    reacted: bool,
    /// The game time it first thought.
    since: Option<f32>,
    /// The random amount each goal carried out last think had.
    carried: HashMap<Key, f32>,
    /// The goals its last plan carried out, the lowest-ranked first.
    order: Vec<Key>,
    /// The random amount each goal weighed at its last planning think has.
    pending: HashMap<Key, f32>,
    /// The goal each unit served last think.
    serving: HashMap<Member, Key>,
    /// What each goal carried out last planning think set its units to.
    works: HashMap<Key, Work>,
    /// The last plan's goals that reacting may look at again, each with its
    /// stored worth.
    settled: Vec<(Goal, f32)>,
    /// The strength its last plan's fights have.
    fights: choosing::Fights,
    /// The enemy things it knew of at its last planning think.
    known: Vec<Known>,
    /// The things its last plan could have had goals about, each with the
    /// side it was then.
    met: HashSet<(Piece, u32)>,
    /// Its picture of strength, and which of the machine's refreshes it's
    /// from.
    strength: Option<(u64, Strength)>,
    /// What each kind of goal keeps from think to think, which only its
    /// own module changes.
    pub(super) flares: flares::Flares,
    pub(super) economy: economy::Memory,
    pub(super) structures: structures::Memory,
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
    /// Whether it took its side over mid-match.
    took_over: bool,
}

/// What it watches for, to plan out of turn on early in a match
/// (computer-players#early-immediate-thinks).
#[derive(Debug, Default)]
struct News {
    /// The ids of its buildings going up.
    going_up: BTreeSet<u32>,
    /// The ids of the settlement markers its side has seen, once it has
    /// looked.
    sighted: Option<BTreeSet<u32>>,
}

impl News {
    /// Whether one of `player`'s buildings has been finished, or its side
    /// has first seen a settlement marker with nothing on it, since it last
    /// looked.
    fn came(&mut self, world: &World, player: u32) -> bool {
        let finished = self.finished(world, player);
        self.sighted(world, player) || finished
    }

    fn finished(&mut self, world: &World, player: u32) -> bool {
        let mine = (world.buildings.iter()).filter(|b| b.owner == player && !b.gone());
        let (going_up, up): (Vec<_>, Vec<_>) = mine.partition(|b| b.constructing);
        let finished = up.iter().any(|b| self.going_up.contains(&b.id));
        self.going_up = going_up.iter().map(|b| b.id).collect();
        finished
    }

    fn sighted(&mut self, world: &World, player: u32) -> bool {
        // A side may have explored ground before this player first looks, in
        // a saved game: what's there isn't new to it. Where all the map
        // starts explored that says nothing of what it has seen.
        let first = self.sighted.is_none();
        let enough = match first && world.fog.setting == FogSetting::Full {
            true => Seen::Explored,
            false => Seen::Visible,
        };
        let sighted = self.sighted.get_or_insert_default();
        let allies = world.sharing_sight(player);
        let mut news = false;
        for p in world.settlement_markers() {
            let prop = &world.props[p];
            if !sighted.contains(&prop.id) && world.prop_seen_with(&allies, p) >= enough {
                sighted.insert(prop.id);
                news |= !first && !prop.covered();
            }
        }
        news
    }
}

/// Whether it's early enough in the match for `player` to plan out of turn
/// on news (computer-players#early-immediate-thinks): `most` is the most
/// settlements it may hold and `until` the last game time.
fn early(world: &World, player: u32, most: usize, until: f32) -> bool {
    world.time <= until && settlements_held(world, player) <= most
}

/// How many settlements `player` has: a settlement is held by whoever holds
/// its centre now.
pub(super) fn settlements_held(world: &World, player: u32) -> usize {
    let held = |id| (world.buildings.iter()).any(|b| b.id == id && b.owner == player && !b.gone());
    (world.settlements.iter())
        .filter(|s| held(s.centre))
        .count()
}

impl Planner {
    /// A computer player playing by `profile`, drawing its chances from
    /// `seed`, its plans and reactions after the first coming `stagger` of
    /// a period early so that several don't think together.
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
            order: Vec::new(),
            pending: HashMap::new(),
            serving: HashMap::new(),
            works: HashMap::new(),
            settled: Vec::new(),
            fights: Default::default(),
            known: Vec::new(),
            met: HashSet::new(),
            strength: None,
            flares: Default::default(),
            economy: Default::default(),
            structures: Default::default(),
            delivering: Default::default(),
            fighting: Default::default(),
            air: Default::default(),
            operations: Default::default(),
            keeping: Default::default(),
            learning: Default::default(),
            giving: Default::default(),
            news: Default::default(),
            no_mood: false,
            took_over: false,
        }
    }

    /// The same, but taking its side over mid-match from whoever had it
    /// ([computer-players#takeover-mid-match]).
    ///
    /// [computer-players#takeover-mid-match]: ../../../../docs/spec/computer-players.toml
    pub fn taking_over(self) -> Planner {
        Planner {
            took_over: true,
            ..self
        }
    }

    /// Whether it took its side over mid-match.
    pub(super) fn took_over(&self) -> bool {
        self.took_over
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

    /// Takes each thing with computer control switched off off its goal,
    /// forgetting what it was having it do
    /// ([computer-players#thing-control-off]).
    ///
    /// [computer-players#thing-control-off]: ../../../../docs/spec/computer-players.toml
    fn let_go(&mut self, world: &World) {
        let off = |m: Member| {
            world.switched_off(match m {
                Member::Organization(r) => Piece::Organization(r),
                Member::Building(b) => Piece::Building(b),
                // A plane is its base's to send.
                Member::Plane { base, .. } => match base {
                    Target::Building(b) => Piece::Building(b),
                    Target::Unit(u) => Piece::Organization(world.units[u].organization),
                },
            })
        };
        let gone: Vec<(Member, Key)> = self.serving.extract_if(|&m, _| off(m)).collect();
        for (m, key) in gone {
            if let Member::Organization(r) = m {
                let strength = choosing::strength(world, &self.ego().goal_engine.combat, r);
                self.fights.count(&key, -strength);
            }
        }
        self.fighting.let_go(|r| off(Member::Organization(r)));
    }

    /// Has the organization at `r` go over to goal `key` between plans.
    pub(super) fn go_over(&mut self, world: &World, r: usize, key: Key) {
        let m = Member::Organization(r);
        let strength = choosing::strength(world, &self.ego().goal_engine.combat, r);
        if let Some(left) = self.served(m).cloned() {
            self.fights.count(&left, -strength);
        }
        self.fights.count(&key, strength);
        self.serve(m, key);
    }

    /// Has goal `key` count as carried out at its last planning think.
    #[cfg(test)]
    pub(super) fn carry(&mut self, key: Key) {
        self.carried.insert(key, 0.0);
    }

    /// Has its last plan have carried out `goals`, the lowest-ranked first.
    #[cfg(test)]
    pub(super) fn rank_last(&mut self, goals: &[Key]) {
        self.order = goals.to_vec();
        for key in goals {
            self.carry(key.clone());
        }
    }

    /// Has goal `key`'s last orders have been for `work`.
    #[cfg(test)]
    pub(super) fn work_on(&mut self, key: Key, work: Work) {
        self.works.insert(key, work);
    }

    /// Has it have known of `known` at its last planning think.
    #[cfg(test)]
    pub(super) fn know(&mut self, known: Known) {
        self.known.push(known);
    }

    /// Whether goal `key` was carried out at its last planning think.
    pub(super) fn carried_out(&self, key: &Key) -> bool {
        self.carried.contains_key(key)
    }

    /// When a region's fight `key` is worked out at the start of a think:
    /// first those not carried out, then those carried out only since the
    /// last plan, then the rest as that ranked them, lowest first
    /// ([computer-players#idle-goal-strength]).
    ///
    /// [computer-players#idle-goal-strength]: ../../../../docs/spec/computer-players.toml
    pub(super) fn place_in_order(&self, key: &Key) -> usize {
        match self.order.iter().position(|k| k == key) {
            _ if !self.carried_out(key) => 0,
            None => 1,
            Some(place) => 2 + place,
        }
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

    /// The strength its last plan's fights have.
    pub(super) fn fights(&self) -> &choosing::Fights {
        &self.fights
    }

    /// The match as it stands between plans, with strength as last
    /// refreshed, if it has been.
    pub(super) fn picture_between<'w>(&self, world: &'w World, player: u32) -> Option<Picture<'w>> {
        let (_, strength) = self.strength.as_ref()?;
        let mut known = self.known.clone();
        let mut picture = Picture::with(world, player, &mut known, strength.clone());
        picture.departed = self.learning.enemy_departures(&picture);
        Some(picture)
    }

    /// Its side's own influence in `region` and its enemies', as last
    /// refreshed, if it has been.
    pub(super) fn influence(&self, region: usize) -> Option<(f32, f32)> {
        let (_, strength) = self.strength.as_ref()?;
        strength.owned_and_enemy(region)
    }

    /// Weighs its strength as `world` stands.
    #[cfg(test)]
    pub(super) fn refresh_strength(&mut self, world: &World, player: u32) {
        let strength = Strength::weigh(world, player, Default::default(), &|_| 1.0);
        self.strength = Some((0, strength));
    }

    /// Has it play by `moods` from now on, in the first.
    #[cfg(test)]
    pub(super) fn set_moods(&mut self, moods: Vec<Ego>) {
        Arc::make_mut(&mut self.profile).moods = moods;
        self.mood = 0;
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
        let fits = |ego: &Ego| within(picture, &ego.filters);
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
    /// units, no region explored last, no inertia and no order drawn.
    fn new_mood(&mut self) {
        for (m, _) in self.serving.extract_if(|_, k| k.remade_by_mood()) {
            if let Member::Organization(r) = m {
                self.fighting.forget(r);
            }
        }
        self.carried.retain(|k, _| !k.remade_by_mood());
        self.fighting.new_mood();
        self.operations.new_mood();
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
        picture.departed = self.learning.enemy_departures(&picture);
        let since = self.since.unwrap_or(world.time);
        let obey = self.ego().goal_engine.team_commands.obey_flare_priority;
        self.flares.heed(&picture, since, obey);
        self.fighting.keep_told(&picture.organizations);
        log::debug!(
            "{player}: plans in {:?}, with {:.0} and {:.0} a minute",
            self.mood(),
            world.stockpile(player),
            picture.money_rate()
        );
        let mut goals = Vec::new();
        structures::give_out(self, &picture);
        goals.extend(economy::goals(self, &picture));
        goals.extend(structures::goals(self, &picture));
        goals.extend(upgrading::goals(self, &picture));
        goals.extend(fighting::goals(self, &picture));
        goals.extend(air::goals(self, &picture));
        goals.extend(bombarding::goals(self, &picture));
        goals.extend(operations::goals(self, &picture));
        goals.extend(keeping::goals(self, &picture));
        goals.extend(giving::goals(self, &picture));
        self.fighting.keep_looking(&picture, &goals);
        self.weigh(world, &mut goals);
        heroes::add(self, &picture, &mut goals);
        self.meet(&picture);
        self.delivering.remember(&goals);
        let (mut orders, gifts) = self.choose(&picture, goals);
        orders.truncate(self.profile.max_ge_commands);
        (orders, gifts)
    }

    /// Changes each goal's priority by its mood's weights and adds its
    /// random amount, dropping the idle, highest first.
    pub(super) fn weigh(&mut self, world: &World, goals: &mut Vec<Goal>) {
        let ego = self.held_ego();
        goals.retain(|g| g.priority > 0.0 || g.priority.is_nan() && self.goes_on(world, &g.key));
        self.pending.clear();
        for goal in goals.iter_mut() {
            goal.priority = self.weigh_one(&ego, &goal.key, goal.priority);
        }
        goals.retain(|g| g.priority > 0.0 || g.priority.is_nan());
        goals.sort_by(|a, b| b.priority.total_cmp(&a.priority));
    }

    /// What `priority` comes to for goal `key` by the weights of `ego`, its
    /// mood, with its random amount: 0 or less for one left idle.
    pub(super) fn weigh_one(&mut self, ego: &Ego, key: &Key, priority: f32) -> f32 {
        let settings = &ego.goal_engine.general_settings;
        let (mut fuzziness, mut inertia) = (settings.fuzziness, settings.goal_inertia);
        let priority = weighted(ego, key.kind(), priority);
        if let Some(w) = ego.goal_engine.weights(key.kind()) {
            if w.fuzziness >= 0.0 {
                fuzziness = w.fuzziness;
            }
            if w.inertia >= 0.0 {
                inertia = w.inertia;
            }
        }
        if priority <= 0.0 {
            return priority;
        }
        // A goal carried out last think keeps its random amount, with the
        // inertia on top.
        let carried = (self.carried.get(key)).filter(|_| key.keeps_inertia());
        let (random, kept) = match carried {
            Some(&kept) => (kept, inertia),
            None => (self.fuzz(fuzziness), 0.0),
        };
        self.pending.insert(key.clone(), random);
        priority + random + kept
    }

    /// Whether goal `key`, whose priority has no value, is carried out: if
    /// it was at the last plan, or this is its first
    /// (`computer-players#priority-without-value`).
    fn goes_on(&self, world: &World, key: &Key) -> bool {
        let new = |piece| !self.met.contains(&(piece, world.piece_owner(piece)));
        self.carried_out(key)
            || match *key {
                Key::Destroy(piece) | Key::AirAttack(piece) | Key::Bombard(piece) => new(piece),
                Key::Repair(b) => new(Piece::Building(b)),
                // What's flared is attacked from the first, and what has no
                // value isn't chosen to be built, only kept.
                Key::AttackThing(_) | Key::Construct(_) => true,
                _ => false,
            }
    }

    /// Notes what a plan by `picture` could have had goals about.
    pub(super) fn meet(&mut self, picture: &Picture) {
        let world = picture.world;
        let buildings = (world.buildings.iter().enumerate())
            .filter(|(_, b)| !b.gone() && world.sides.friendly(picture.player, b.owner))
            .map(|(b, _)| Piece::Building(b));
        let organizations = (picture.organizations.iter()).map(|&r| Piece::Organization(r));
        let known = picture.known.iter().map(|k| k.piece);
        self.met = (buildings.chain(organizations).chain(known))
            .map(|piece| (piece, world.piece_owner(piece)))
            .collect();
    }

    /// Shares units out among the goals and carries out those that come
    /// out best: the orders they give.
    pub(super) fn choose(
        &mut self,
        picture: &Picture,
        goals: Vec<Goal>,
    ) -> (Vec<Command>, Vec<Command>) {
        let chosen = choosing::choose(self, picture, goals);
        self.order = chosen.carried.iter().rev().cloned().collect();
        self.carried = (chosen.carried.into_iter())
            .filter_map(|k| Some((k.clone(), *self.pending.get(&k)?)))
            .collect();
        self.serving = chosen.serving;
        self.works = chosen.works;
        self.settled = chosen.settled;
        self.fights = chosen.fights;
        self.fighting.explored(chosen.explored);
        self.fighting.told(chosen.told);
        self.giving.hold(chosen.unpaid);
        // computer-players#recover-orders-held
        let mut orders = self.fighting.take_held();
        let held = orders.len();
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
        self.fighting.given(&orders[held..]);
        // What's cut from the orders given wasn't sent.
        let given = self.profile.max_ge_commands;
        let struck = (chosen.struck.into_iter()).filter(|&(_, n)| up_to[n] <= given);
        let ego = self.held_ego();
        (self.air).sent(&ego, picture.world.time, struck.map(|(p, _)| p));
        for region in chosen.blocked {
            let flare = self.way_blocked(picture, region);
            log::debug!("{}: way blocked at region {region}", picture.player);
            self.flares.place(picture.world, picture.player, flare);
        }
        (orders, chosen.gifts)
    }

    /// The order carrying out `recovery`, if it takes one.
    fn recovery_order(
        &mut self,
        picture: &Picture,
        recovery: &choosing::Recovery,
    ) -> Option<Command> {
        let (world, player) = (picture.world, picture.player);
        let r = recovery.organization;
        fighting::recover_order(self, world, player, r, recovery.from)
    }

    /// The random amount goal `key` has in the plan under way, or had in
    /// the last.
    pub(super) fn random(&self, key: &Key) -> f32 {
        self.pending.get(key).copied().unwrap_or(0.0)
    }

    /// Its own flare to attack `region`, which blocks a way to an attack:
    /// at a share of what the best target it knows there is worth.
    pub(super) fn way_blocked(&self, picture: &Picture, region: usize) -> flares::Own {
        let numbers = flares::Numbers::of(&self.ego().goal_engine);
        let n = &numbers.kinds;
        let best = (fighting::aims(self.ego(), picture).iter())
            .filter(|a| a.region == region)
            .map(|a| a.worth)
            .fold(0.0f32, f32::max);
        let priority = numbers.priority(best * n.occluded_target_flare_priority_mult);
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
        operations::watch(self, world, player);
        // With no moods it has no numbers, so watches with the defaults.
        let ego = self.profile.moods.get(self.mood);
        let numbers = match ego {
            Some(ego) => flares::Numbers::of(&ego.goal_engine),
            None => flares::Numbers::of(&GoalEngine::default()),
        };
        self.flares.watch(world, player, &numbers);
        self.keeping.watch(world, player);
        self.giving.watch(world, player);
        if let Some(ego) = ego {
            self.learning.watch(world, player, &ego.learning);
        }
        // It's news only as it happens: not once it's early again, or back on.
        let news = self.news.came(world, player)
            && ego.is_some_and(|e| {
                let settings = &e.goal_engine.general_settings;
                let most = settings.immediate_think_on_build_max_settlements;
                let until = settings.immediate_think_on_build_max_time;
                early(world, player, most as usize, until)
            });
        // Switched off, it forgets nothing, and carries on once it's back.
        // computer-players#defeated-keeps-thinking
        let done = self.profile.stops_when_lost
            && (world.outcome(player) == crate::Outcome::Lost || world.has_nothing_left(player));
        let off = !world.computer_may_play(player) || done;
        if self.profile.moods.is_empty() || world.regions.regions.is_empty() {
            return Vec::new();
        }
        for order in &turns.sent {
            self.fighting.sent(order);
        }
        fighting::watch(self, world, player);
        // At every turn, not only when it thinks, so that one switched off
        // and on again in between is let go too.
        self.let_go(world);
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
            return Vec::new();
        }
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
            // computer-players#think-staggering
            if first {
                self.next_plan -= period * self.stagger;
            }
            turns.plans.came(player, now, self.next_plan, gap);
            self.planned += 1;
        }
        let gap = self.profile.react_gap;
        let first = !self.reacted;
        if turns.reactions.may(player, self.next_react, now, first) {
            let numbers = flares::Numbers::of(&self.ego().goal_engine);
            self.flares.answer_bombarders(world, player, &numbers);
            let mut orders = fighting::react(self, world, player);
            orders.truncate(self.profile.max_rai_commands);
            let wait = self.ego().reactive_ai.reaction_time;
            batches.push(self.batch(orders, wait));
            let period = self.react_period();
            self.next_react = now + period;
            if first {
                self.next_react -= period * self.stagger;
            }
            turns.reactions.came(player, now, self.next_react, gap);
            self.reacted = true;
        }
        batches
    }
}
