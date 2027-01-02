//! The flares a computer player heeds: its allies' team commands, those
//! its own side gave all its allies, and its own, which it places for
//! itself as the match goes and nobody else knows of.

use std::collections::{BTreeMap, HashSet};

use super::picture::{Picture, fixed};
use data::CommandId;
use data::sai::{GoalEngine, InternalFlares};

use crate::{Piece, Target, World};

/// What a flare asks for, by the order its template gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Asks {
    Attack,
    Defend,
    Explore,
    /// On a thing, mend it; on a place, build in its region.
    Build,
}

/// A flare as a computer player heeds it.
#[derive(Debug, Clone)]
pub(super) struct Heeded {
    pub asks: Asks,
    /// The thing it's on, if any.
    pub on: Option<Piece>,
    /// The region it's in: with the thing it's on, seen or not, or where it
    /// was placed for one on a place or on something gone.
    pub region: Option<usize>,
    pub priority: f32,
    /// Whether it adds to the others on a goal rather than only the
    /// strongest counting.
    pub additive: bool,
    /// Whether it makes a goal on its thing: only one placed for this side
    /// by another, since the computer player began, or its own. A defend
    /// flare on a unit no longer does once the unit has been unable to move.
    pub own_goal: bool,
    /// Whether the computer player placed it for itself.
    pub internal: bool,
}

/// The flares a computer player heeds, and those it placed for itself,
/// which it keeps from think to think.
#[derive(Debug, Default)]
pub(super) struct Flares {
    /// Those it heeds this think.
    heeded: Vec<Heeded>,
    /// Those it placed for itself, and what it last saw of the match to
    /// tell when to place more.
    own: Vec<Own>,
    watch: Watch,
    /// The standing defend flares, by id, it has found on something that
    /// can't move, which ends any goal they made on it
    /// (`computer-players#thing-defend-goal`).
    ended: HashSet<u32>,
}

impl Flares {
    /// Those it heeds this think.
    pub fn heeded(&self) -> &[Heeded] {
        &self.heeded
    }

    /// Has it heed `heeded`.
    #[cfg(test)]
    pub fn put_heeded(&mut self, heeded: Vec<Heeded>) {
        self.heeded = heeded;
    }

    /// Those it placed for itself.
    #[cfg(test)]
    pub fn own(&self) -> &[Own] {
        &self.own
    }

    /// Takes up the flares side `picture.player` heeds this think, by a
    /// computer player that began at game time `since`, others' at `priority`,
    /// and its own.
    pub fn heed(&mut self, picture: &Picture, since: f32, priority: f32) {
        let world = picture.world;
        self.ended.retain(|&id| world.flare(id).is_some());
        for flare in &world.flares {
            let stuck = match world.flare_anchor(flare) {
                Some(Piece::Organization(r)) => fixed(world, r),
                Some(Piece::Building(_)) => true,
                None => false,
            };
            if stuck && asks(world, flare) == Some(Asks::Defend) {
                self.ended.insert(flare.id);
            }
        }
        self.heeded = heeded(picture, since, priority, &self.ended);
        self.heeded.extend(heeded_own(picture, &self.own));
    }

    /// Places the flares side `player`, in a mood flaring as `numbers`
    /// say, places for itself for what's happened in `world` since it
    /// last looked.
    pub fn watch(&mut self, world: &World, player: u32, numbers: &Numbers) {
        let flares = self.watch.look(world, player, numbers);
        self.place_all(world, player, flares);
    }

    /// Places the flares side `player`, in a mood flaring as `numbers`
    /// say, places for itself on what's bombarding it as it reacts.
    pub fn answer_bombarders(&mut self, world: &World, player: u32, numbers: &Numbers) {
        self.place_all(world, player, bombarders(world, player, numbers));
    }

    fn place_all(&mut self, world: &World, player: u32, flares: Vec<Own>) {
        for flare in flares {
            log::debug!(
                "{player}: flares {:?} on {:?} at {:?}",
                flare.asks,
                flare.on,
                flare.at
            );
            self.place(world, player, flare);
        }
    }

    /// Adds `new` to the flares side `player` placed for itself, as
    /// [`place`] does.
    pub fn place(&mut self, world: &World, player: u32, new: Own) {
        place(&mut self.own, new, world.time, |f| suits(world, player, f));
    }
}

/// What `flare` asks for, if anything a computer player heeds.
fn asks(world: &World, flare: &crate::Flare) -> Option<Asks> {
    match &world.rules.flares.get(&flare.template)?.command {
        CommandId::Kill => Some(Asks::Attack),
        CommandId::Guard => Some(Asks::Defend),
        CommandId::Explore => Some(Asks::Explore),
        CommandId::Construct => Some(Asks::Build),
        _ => None,
    }
}

/// The flares side `picture.player` heeds, by a computer player that
/// began at game time `since`, each at `priority`, those in `ended` making
/// no goal of their own any more.
pub(super) fn heeded(
    picture: &Picture,
    since: f32,
    priority: f32,
    ended: &HashSet<u32>,
) -> Vec<Heeded> {
    let world = picture.world;
    let player = picture.player;
    let mut out = Vec::new();
    for flare in &world.flares {
        let Some(asks) = asks(world, flare) else {
            continue;
        };
        let for_it = world.flare_for(flare).contains(&player);
        let own = flare.owner == player && flare.to.is_none();
        if !for_it && !own {
            continue;
        }
        out.push(Heeded {
            asks,
            on: world.flare_anchor(flare),
            region: picture.region(world.flare_position(flare)),
            priority: match flare.scripted {
                true => world.rules.trigger_flare_priority,
                false => priority,
            },
            additive: false,
            own_goal: for_it && flare.placed >= since && !ended.contains(&flare.id),
            internal: false,
        });
    }
    out
}

/// What the attack flares on `piece` add to a goal aimed at it.
pub(super) fn attack_on(flares: &[Heeded], piece: Piece) -> f32 {
    strongest((flares.iter()).filter(|f| f.asks == Asks::Attack && f.on == Some(piece)))
}

/// What the build flares on `piece`, each asking for it to be mended, add
/// to a goal mending it.
pub(super) fn mend_on(flares: &[Heeded], piece: Piece) -> f32 {
    strongest((flares.iter()).filter(|f| f.asks == Asks::Build && f.on == Some(piece)))
}

/// What `flares` add to a goal, 0 with none: the strongest of them that
/// aren't additive, and every additive one.
pub(super) fn strongest<'a>(flares: impl IntoIterator<Item = &'a Heeded>) -> f32 {
    let (mut most, mut added) = (0.0f32, 0.0);
    for f in flares {
        match f.additive {
            true => added += f.priority,
            false => most = most.max(f.priority),
        }
    }
    most + added
}

/// The thing that `flares`, a region's for defence in the order they were
/// put up, have its units guard where it has nothing to defend, if any
/// ([computer-players#region-defend-orders]).
///
/// [computer-players#region-defend-orders]: ../../../../docs/spec/computer-players.toml
pub(super) fn guarded(flares: &[&Heeded]) -> Option<Piece> {
    let mut most = f32::NEG_INFINITY;
    for f in flares.iter().filter(|f| !f.internal) {
        if f.priority > most {
            if f.on.is_some() {
                return f.on;
            }
            most = f.priority;
        }
    }
    None
}

/// A flare a computer player placed for itself.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Own {
    pub asks: Asks,
    pub on: Option<Piece>,
    /// Where it was placed.
    pub at: [f32; 2],
    pub priority: f32,
    pub additive: bool,
    /// The game time its time is up.
    pub ends: f32,
}

/// The numbers a mood has for its own flares.
#[derive(Debug, Clone)]
pub(super) struct Numbers {
    pub kinds: InternalFlares,
    /// The priority of a flare with none of its own.
    pub obey: f32,
}

impl Numbers {
    pub fn of(engine: &GoalEngine) -> Numbers {
        Numbers {
            kinds: engine.internal_flares.clone(),
            obey: engine.team_commands.obey_flare_priority,
        }
    }

    /// The priority of a flare its mood gives `priority`
    /// ([computer-players#own-flares]).
    ///
    /// [computer-players#own-flares]: ../../../../docs/spec/computer-players.toml
    pub fn priority(&self, priority: f32) -> f32 {
        match priority > 0.0 {
            true => priority,
            false => self.obey,
        }
    }

    /// A flare placed now on `on`, lasting `seconds` at `priority`.
    fn flare(&self, world: &World, asks: Asks, on: Piece, (seconds, priority): (f32, f32)) -> Own {
        Own {
            asks,
            on: Some(on),
            at: world.middle(on),
            priority: self.priority(priority),
            additive: false,
            ends: world.time + seconds,
        }
    }
}

/// What a computer player last saw of the match, to tell what's happened
/// since.
#[derive(Debug, Default)]
struct Watch {
    /// The game time it last looked, once it has.
    looked: Option<f32>,
    buildings: Vec<BuildingSeen>,
    /// The number of the last death it saw.
    deaths: u64,
    /// The regiments that have lost someone while others of theirs were
    /// still to come, who may yet be lost with their transport.
    arriving: Vec<usize>,
}

/// What a computer player last saw of a building.
#[derive(Debug, Clone, Copy)]
struct BuildingSeen {
    owner: u32,
    /// Whether it was a site still going up.
    site: bool,
    stood: bool,
}

impl Watch {
    /// The flares side `player`, in a mood flaring as `numbers` say,
    /// places for itself for what's happened in `world` since it last
    /// looked.
    fn look(&mut self, world: &World, player: u32, numbers: &Numbers) -> Vec<Own> {
        let n = &numbers.kinds;
        let ally = |side: u32| world.sides.relation(player, side) == map::Relation::Ally;
        let enemy = |side: u32| world.sides.relation(player, side) == map::Relation::Enemy;
        let flare = |asks, on, kind| numbers.flare(world, asks, on, kind);
        let mut out = Vec::new();
        if let Some(looked) = self.looked {
            for (b, building) in world.buildings.iter().enumerate() {
                let Some(&BuildingSeen { owner, site, stood }) = self.buildings.get(b) else {
                    continue;
                };
                let piece = Piece::Building(b);
                let stands = building.standing();
                // One it gave an ally wasn't taken.
                if owner == player && building.owner != player && !ally(building.owner) && stands {
                    let retake = (
                        n.counter_attack_captured_actor_flare_duration,
                        n.counter_attack_captured_actor_flare_priority,
                    );
                    out.push(flare(Asks::Attack, piece, retake));
                }
                if building.owner != player || !stands {
                    continue;
                }
                let settlement = world.settlement_of(b).is_some();
                // One an ally gave it wasn't taken.
                if owner != player && !ally(owner) && stood && !building.constructing {
                    let taken = match settlement {
                        true => (
                            n.defend_captured_settlement_flare_duration,
                            n.defend_captured_settlement_flare_priority,
                        ),
                        false => (
                            n.defend_captured_structure_flare_duration,
                            n.defend_captured_structure_flare_priority,
                        ),
                    };
                    out.push(flare(Asks::Defend, piece, taken));
                } else if site && !building.constructing {
                    let finished = match settlement {
                        true => (
                            n.defend_new_settlement_flare_duration,
                            n.defend_new_settlement_flare_priority,
                        ),
                        false => (
                            n.defend_new_structure_flare_duration,
                            n.defend_new_structure_flare_priority,
                        ),
                    };
                    out.push(flare(Asks::Defend, piece, finished));
                }
                // A tick's hits are timed as it begins, when it last looked.
                let hit = (building.struck).is_some_and(|s| s.at >= looked && enemy(s.by));
                if hit {
                    let attacked = (
                        n.defend_attacked_target_flare_duration,
                        n.defend_attacked_target_flare_priority,
                    );
                    out.push(flare(Asks::Defend, piece, attacked));
                }
            }
            for (r, at) in self.beaten(world, player) {
                let beaten = (
                    n.attack_region_on_organization_defeated_flare_duration,
                    n.attack_region_on_organization_defeated_flare_priority,
                );
                out.push(Own {
                    additive: n.attack_region_on_organization_defeated_flare_is_additive,
                    at,
                    on: None,
                    ..flare(Asks::Attack, Piece::Organization(r), beaten)
                });
            }
        }
        self.looked = Some(world.time);
        self.buildings = (world.buildings.iter())
            .map(|b| BuildingSeen {
                owner: b.owner,
                site: b.constructing,
                stood: b.standing(),
            })
            .collect();
        if let Some(last) = world.recent_deaths().last() {
            self.deaths = last.number;
        }
        out
    }

    /// The enemy regiments that side `player` has beaten since it last
    /// looked, each with where it stood
    /// ([computer-players#beaten-regiment-flare]). A lone unit is no
    /// regiment, and one that unpacks or is disbanded isn't beaten.
    ///
    /// [computer-players#beaten-regiment-flare]: ../../../../docs/spec/computer-players.toml
    fn beaten(&mut self, world: &World, player: u32) -> Vec<(usize, [f32; 2])> {
        let mut out = Vec::new();
        // Those that have lost someone, each with when it last did, if since
        // the last look.
        let mut thinned: BTreeMap<usize, Option<f32>> = (std::mem::take(&mut self.arriving))
            .into_iter()
            .map(|r| (r, None))
            .collect();
        for death in world.recent_deaths() {
            if death.number <= self.deaths {
                continue;
            }
            match death.what {
                Target::Unit(u) => {
                    thinned.insert(world.units[u].organization, Some(death.at));
                }
                // An unpacked HQ is all there is of its regiment.
                Target::Building(b) => {
                    let building = &world.buildings[b];
                    let hq = building.unpacked_from.filter(|&r| !world.lone(r));
                    let won = || won(world, player, building.struck, death.owner, death.at);
                    if let Some(r) = hq.filter(|_| won()) {
                        out.push((r, building.position));
                    }
                }
            }
        }
        for (r, last) in thinned {
            let o = &world.organizations[r];
            if !world.destroyed(r) {
                if o.arriving {
                    self.arriving.push(r);
                }
                continue;
            }
            let disbanded =
                |&u: &usize| matches!(world.units[u].left, Some(crate::Left::Disbanded(_)));
            let died = o.unpacked_into.is_none() && !o.units.iter().any(disbanded);
            // One that died with its transport did so just now.
            let at = last.unwrap_or(world.time);
            if died && !world.lone(r) && won(world, player, o.struck, o.owner, at) {
                out.push((r, world.regiment_position(r)));
            }
        }
        out
    }
}

/// Whether the death at `at` of a regiment of `owner`'s, whose last enemy
/// hit was `struck`, is a win of a thing of side `player`'s
/// ([computer-players#beaten-regiment-flare]).
///
/// [computer-players#beaten-regiment-flare]: ../../../../docs/spec/computer-players.toml
fn won(world: &World, player: u32, struck: Option<crate::Struck>, owner: u32, at: f32) -> bool {
    let Some(hit) = struck.filter(|s| s.by == player) else {
        return false;
    };
    let there = match hit.from {
        // The side's alone, as a strike's is.
        None => false,
        Some(Target::Unit(u)) if world.lone(world.units[u].organization) => world.unit_on_map(u),
        Some(Target::Unit(u)) => {
            let unit = &world.units[u];
            unit.left.is_none() && unit.died.is_none_or(|died| died > at)
        }
        Some(Target::Building(b)) => match world.buildings[b].gone() {
            true => (world.remains_gone_at(b)).is_some_and(|gone| world.time < gone),
            false => true,
        },
    };
    let enemy = world.sides.relation(player, owner) == map::Relation::Enemy;
    there && enemy && at - hit.at <= world.rules.kill_credit_seconds
}

/// The flares side `player` places on what's bombarding its things, one
/// for each thing each bombarder is remembered for
/// ([computer-players#answering-bombardment]). An unpacked HQ's are its
/// regiment's.
///
/// [computer-players#answering-bombardment]: ../../../../docs/spec/computer-players.toml
fn bombarders(world: &World, player: u32, numbers: &Numbers) -> Vec<Own> {
    let kind = (
        numbers.kinds.attack_bombarder_flare_duration,
        numbers.kinds.attack_bombarder_flare_default_priority,
    );
    let regiments = (world.organizations.iter())
        .filter(|o| o.owner == player)
        .flat_map(|o| &o.bombarded);
    let buildings = (world.buildings.iter())
        .filter(|b| b.owner == player)
        .flat_map(|b| &b.bombarded);
    (regiments.chain(buildings))
        .filter(|by| by.remembered(world.time) && !world.left(by.by))
        .map(|by| numbers.flare(world, Asks::Attack, by.by, kind))
        .collect()
}

/// Whether what side `player`'s own `flare` is on, if anything, is still
/// there and still of the kind it's for: an enemy's to attack, its own or an
/// ally's to defend.
fn suits(world: &World, player: u32, flare: &Own) -> bool {
    let Some(piece) = flare.on.map(|piece| world.standing_as(piece)) else {
        return true;
    };
    let owner = world.piece_owner(piece);
    !world.left(piece)
        && match flare.asks {
            Asks::Attack => world.sides.relation(player, owner) == map::Relation::Enemy,
            Asks::Defend => world.sides.friendly(player, owner),
            Asks::Explore | Asks::Build => true,
        }
}

/// Adds `new` to its own flares. One that isn't additive first tidies those
/// that aren't, up to the first that keeps it out
/// ([computer-players#flare-replacement]); `suits` says whether what one is
/// on still suits it.
///
/// [computer-players#flare-replacement]: ../../../../docs/spec/computer-players.toml
fn place(own: &mut Vec<Own>, new: Own, now: f32, suits: impl Fn(&Own) -> bool) {
    if new.additive {
        own.push(new);
        return;
    }
    let mut kept = true;
    own.retain(|f| {
        if f.additive || !kept {
            return true;
        }
        if f.ends <= now || !suits(f) || (f.ends <= new.ends && f.priority <= new.priority) {
            return false;
        }
        if f.ends >= new.ends && f.priority >= new.priority {
            kept = false;
        }
        true
    });
    if kept {
        own.push(new);
    }
}

/// Its own flares as it heeds them, all of them, their time up or not.
fn heeded_own(picture: &Picture, own: &[Own]) -> Vec<Heeded> {
    let world = picture.world;
    (own.iter())
        .map(|f| {
            let on = f.on.map(|piece| world.standing_as(piece));
            let at = match on.filter(|&piece| !world.left(piece)) {
                Some(piece) => world.middle(piece),
                None => f.at,
            };
            Heeded {
                asks: f.asks,
                on: f.on,
                region: picture.region(at),
                priority: f.priority,
                additive: f.additive,
                own_goal: true,
                internal: true,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;

    /// Player 1's rifleman and house, and player 2's rifleman.
    fn world() -> World {
        with_buildings(skirmish(), &[building(9, 1, [60.0, 60.0])])
    }

    /// What player 1 flares for itself after `happen` changes `w`.
    fn flared(w: &mut World, happen: impl FnOnce(&mut World)) -> Vec<Own> {
        let numbers = Numbers::of(&GoalEngine::default());
        let mut watch = Watch::default();
        watch.look(w, 1, &numbers);
        w.time += 10.0;
        happen(w);
        watch.look(w, 1, &numbers)
    }

    fn one(flares: &[Own]) -> (Asks, Option<Piece>, f32, bool) {
        assert_eq!(flares.len(), 1, "{flares:?}");
        let f = &flares[0];
        (f.asks, f.on, f.priority, f.additive)
    }

    #[test]
    fn it_flares_its_building_for_defence_when_an_enemy_hits_it() {
        let mut w = world();
        let hit = flared(&mut w, |w| {
            w.buildings[0].struck = Some(struck(2, None, w.time))
        });
        let house = Some(Piece::Building(0));
        assert_eq!(one(&hit), (Asks::Defend, house, 500.0, false));
        assert_eq!(hit[0].ends, w.time + 240.0);
        // An old hit, or one of its own, isn't news.
        let old = flared(&mut w, |w| {
            w.buildings[0].struck = Some(struck(2, None, 0.0))
        });
        assert!(old.is_empty());
        let own = flared(&mut w, |w| {
            w.buildings[0].struck = Some(struck(1, None, w.time))
        });
        assert!(own.is_empty());
    }

    #[test]
    fn it_flares_a_building_it_lost_for_attack_and_one_it_took_for_defence() {
        let mut w = world();
        let lost = flared(&mut w, |w| w.buildings[0].owner = 2);
        let house = Some(Piece::Building(0));
        assert_eq!(one(&lost), (Asks::Attack, house, 500.0, false));
        let taken = flared(&mut w, |w| w.buildings[0].owner = 1);
        assert_eq!(one(&taken), (Asks::Defend, house, 500.0, false));
        // One its ally gives it it didn't take.
        w.buildings[0].owner = 3;
        let given = flared(&mut w, |w| w.buildings[0].owner = 1);
        assert!(given.is_empty(), "{given:?}");
        // Nor did an ally take one it gives them.
        let gave = flared(&mut w, |w| w.buildings[0].owner = 3);
        assert!(gave.is_empty(), "{gave:?}");
    }

    #[test]
    fn it_flares_a_site_it_finishes_for_defence() {
        let mut w = world();
        w.buildings[0].constructing = true;
        let done = flared(&mut w, |w| w.buildings[0].constructing = false);
        let house = Some(Piece::Building(0));
        assert_eq!(one(&done), (Asks::Defend, house, 500.0, false));
        assert_eq!(done[0].ends, w.time + 120.0);
    }

    #[test]
    fn a_regiment_it_beats_leaves_an_additive_attack_flare_where_it_fell() {
        let mut w = world();
        // Its own position, however far its members strayed from it.
        let stood = w.regiment_position(1);
        w.units[w.organizations[1].units[0]].position = [20.0, 40.0];
        // Nor wherever it was headed.
        w.organizations[1].position = [30.0, 50.0];
        let beaten = flared(&mut w, |w| {
            w.organizations[1].struck = Some(struck(1, Some(Target::Unit(0)), w.time));
            w.destroy(1);
        });
        assert_eq!(one(&beaten), (Asks::Attack, None, 200.0, true));
        assert_eq!(beaten[0].at, stood);
    }

    // computer-players#beaten-regiment-flare
    #[test]
    fn beating_a_regiment_takes_a_recent_last_hit_by_a_thing_of_its_own() {
        let gun = Some(Target::Unit(0));
        // Whether it flares player 2's regiment dying `after` seconds from
        // side `by`'s hit from `from`, once `change` has changed the match.
        let wins = |by, from, after: f32, change: &dyn Fn(&mut World)| {
            let mut w = world();
            w.rules.kill_credit_seconds = 2.0;
            let flares = flared(&mut w, |w| {
                w.organizations[1].struck = Some(struck(by, from, w.time - after));
                change(w);
                w.destroy(1);
            });
            !flares.is_empty()
        };
        let same = |_: &mut World| {};
        assert!(wins(1, gun, 1.0, &same));
        assert!(!wins(1, gun, 3.0, &same));
        assert!(!wins(3, gun, 1.0, &same));
        // A strike's hit is no thing's.
        assert!(!wins(1, None, 1.0, &same));
        // A regiment's unit has to be alive still.
        let dead = |w: &mut World| {
            w.kill(0);
            w.units[0].died = Some(w.time - 0.5);
        };
        assert!(!wins(1, gun, 1.0, &dead));
        // A building counts while its remains lie.
        let house = Some(Target::Building(0));
        let razed = |lie: f32| {
            move |w: &mut World| {
                w.rules.remains.insert("house".into(), [lie, 0.0]);
                w.fall(0, None);
            }
        };
        assert!(wins(1, house, 1.0, &razed(5.0)));
        assert!(!wins(1, house, 1.0, &razed(0.0)));
    }

    /// What player 1 flares for itself as `r`, last hit by it, goes from the
    /// match by `go`.
    fn flared_as_it_goes(w: &mut World, r: usize, go: impl FnOnce(&mut World)) -> Vec<Own> {
        flared(w, |w| {
            w.organizations[r].struck = Some(struck(1, Some(Target::Unit(0)), w.time));
            go(w);
        })
    }

    #[test]
    fn only_a_regiment_that_dies_is_beaten() {
        // A lone truck isn't a regiment.
        let mut w = world();
        let truck = owned_truck(&mut w, 2, [50.0, 50.0]);
        assert!(w.lone(truck));
        let dead = flared_as_it_goes(&mut w, truck, |w| w.destroy(truck));
        assert!(dead.is_empty(), "{dead:?}");
        // Nothing died of a truck that unpacked, or a regiment disbanded.
        let truck = owned_truck(&mut w, 2, [50.0, 50.0]);
        let unpacked = flared_as_it_goes(&mut w, truck, |w| {
            w.apply(2, unpack(truck, [50.0, 60.0])).unwrap();
            run_until(w, 60.0, |w| w.organizations[truck].unpacked_into.is_some());
            w.organizations[truck].struck = Some(struck(1, Some(Target::Unit(0)), w.time));
        });
        assert!(unpacked.is_empty(), "{unpacked:?}");
        let disbanded = flared_as_it_goes(&mut w, 1, |w| w.disband(1));
        assert!(disbanded.is_empty(), "{disbanded:?}");
    }

    #[test]
    fn a_regiment_whose_last_members_are_lost_with_their_transport_is_beaten() {
        for disbands in [false, true] {
            let mut w = world();
            let mut aboard = w.units[w.organizations[1].units[0]].clone();
            aboard.awaited = true;
            w.units.push(aboard);
            let last = w.units.len() - 1;
            w.organizations[1].units.push(last);
            w.organizations[1].arriving = true;
            let numbers = Numbers::of(&GoalEngine::default());
            let mut watch = Watch::default();
            watch.look(&w, 1, &numbers);
            let first = w.organizations[1].units[0];
            let stood = w.regiment_position(1);
            w.organizations[1].struck = Some(struck(1, Some(Target::Unit(0)), w.time));
            w.kill(first);
            assert!(watch.look(&w, 1, &numbers).is_empty());
            match disbands {
                true => w.disband(1),
                false => w.organizations[1].arriving = false,
            }
            let flares = watch.look(&w, 1, &numbers);
            if disbands {
                assert!(flares.is_empty(), "{flares:?}");
            } else {
                assert_eq!(one(&flares), (Asks::Attack, None, 200.0, true));
                assert_eq!(flares[0].at, stood);
            }
            assert!(watch.look(&w, 1, &numbers).is_empty());
        }
    }

    #[test]
    fn an_hq_regiment_is_beaten_as_its_building_is_destroyed() {
        let mut w = with_buildings(skirmish(), &[building(9, 2, [60.0, 60.0])]);
        let r = stored_hq(&mut w);
        assert!(!w.lone(r));
        let beaten = flared(&mut w, |w| {
            w.buildings[0].struck = Some(struck(1, Some(Target::Unit(0)), w.time));
            w.fall(0, None);
        });
        assert_eq!(one(&beaten), (Asks::Attack, None, 200.0, true));
        assert_eq!(beaten[0].at, [60.0, 60.0]);
        // A building that's no regiment isn't.
        let mut w = with_buildings(skirmish(), &[building(9, 2, [60.0, 60.0])]);
        let plain = flared(&mut w, |w| {
            w.buildings[0].struck = Some(struck(1, Some(Target::Unit(0)), w.time));
            w.fall(0, None);
        });
        assert!(plain.is_empty(), "{plain:?}");
    }

    #[test]
    fn a_flare_with_no_priority_has_the_one_flares_are_obeyed_at() {
        let mut w = world();
        let mut engine = GoalEngine::default();
        engine
            .internal_flares
            .counter_attack_captured_actor_flare_priority = 0.0;
        engine.team_commands.obey_flare_priority = 7.0;
        let numbers = Numbers::of(&engine);
        let mut watch = Watch::default();
        watch.look(&w, 1, &numbers);
        w.buildings[0].owner = 2;
        let lost = watch.look(&w, 1, &numbers);
        assert_eq!(
            one(&lost),
            (Asks::Attack, Some(Piece::Building(0)), 7.0, false)
        );
    }

    #[test]
    fn it_flares_what_bombards_it_for_attack_while_its_remembered() {
        let numbers = Numbers::of(&GoalEngine::default());
        let bombarder = Some(Piece::Organization(1));
        for on in [Piece::Organization(0), Piece::Building(0)] {
            let mut w = world();
            let gun = Target::Unit(w.organizations[1].units[0]);
            w.shell(on, gun, 4.0);
            let flares = bombarders(&w, 1, &numbers);
            assert_eq!(one(&flares), (Asks::Attack, bombarder, 1000.0, false));
            assert_eq!(flares[0].ends, w.time + 90.0);
            // Whether or not it's an enemy any more.
            w.organizations[1].owner = 3;
            assert_eq!(bombarders(&w, 1, &numbers).len(), 1);
            let mut later = w.clone();
            later.time += 10.0;
            assert!(bombarders(&later, 1, &numbers).is_empty());
            w.destroy(1);
            assert!(bombarders(&w, 1, &numbers).is_empty());
        }
    }

    fn own(priority: f32, ends: f32, additive: bool) -> Own {
        Own {
            asks: Asks::Defend,
            on: None,
            at: [0.0; 2],
            priority,
            additive,
            ends,
        }
    }

    #[test]
    fn a_new_flare_pushes_out_weaker_shorter_ones_and_is_kept_out_by_stronger_longer_ones() {
        let mut flares = vec![
            own(100.0, 5.0, false),  // time up
            own(100.0, 50.0, false), // weaker and shorter
            own(900.0, 20.0, false), // stronger but shorter: stays
            own(10.0, 5.0, true),    // additive: never taken out
        ];
        place(&mut flares, own(500.0, 60.0, false), 10.0, |_| true);
        let left: Vec<_> = flares.iter().map(|f| (f.priority, f.ends)).collect();
        assert_eq!(left, [(900.0, 20.0), (10.0, 5.0), (500.0, 60.0)]);
        // One as strong that lasts as long keeps the next out.
        place(&mut flares, own(500.0, 60.0, false), 10.0, |_| true);
        assert_eq!(flares.len(), 3);
    }

    // computer-players#flare-replacement
    #[test]
    fn a_new_flare_pushes_out_those_whose_thing_no_longer_suits_them() {
        let mut w = world();
        let house = Some(Piece::Building(0));
        let strong = |asks| Own {
            asks,
            on: house,
            ..own(900.0, 90.0, false)
        };
        let kept = |w: &World, asks| {
            let mut flares = Flares {
                own: vec![strong(asks)],
                ..Default::default()
            };
            flares.place(w, 1, own(500.0, 60.0, false));
            flares.own == [strong(asks)]
        };
        for (owner, attack) in [(1, false), (3, false), (2, true)] {
            w.buildings[0].owner = owner;
            assert_eq!(kept(&w, Asks::Attack), attack, "{owner}");
            assert_eq!(kept(&w, Asks::Defend), !attack, "{owner}");
        }
        w.fall(0, None);
        assert!(!kept(&w, Asks::Attack));
        // Those after one that keeps the new one out aren't looked at.
        let mut flares = vec![own(900.0, 90.0, false), strong(Asks::Attack)];
        place(&mut flares, own(500.0, 60.0, false), 10.0, |f| {
            f.on.is_none()
        });
        assert_eq!(flares.len(), 2);
    }

    #[test]
    fn additive_flares_add_up_on_top_of_the_strongest_other() {
        let heeded = |priority, additive| Heeded {
            asks: Asks::Attack,
            on: None,
            region: None,
            priority,
            additive,
            own_goal: true,
            internal: false,
        };
        let flares = [
            heeded(500.0, false),
            heeded(300.0, false),
            heeded(200.0, true),
            heeded(200.0, true),
        ];
        assert_eq!(strongest(&flares), 900.0);
    }
}
