//! The flares a computer player heeds: its allies' team commands, those
//! its own side gave all its allies, and its own, which it places for
//! itself as the match goes and nobody else knows of.

use std::collections::HashSet;

use super::picture::{Picture, fixed};
use tgdata::CommandId;
use tgdata::sai::InternalFlares;

use crate::{Piece, World};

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
    /// Where it is: on the thing it's on while its side sees the flare,
    /// else where it was placed.
    pub at: [f32; 2],
    pub region: Option<usize>,
    pub priority: f32,
    /// Whether it adds to the others on a goal rather than only the
    /// strongest counting.
    pub additive: bool,
    /// Whether it makes a goal on its thing: only one placed for this side
    /// by another, since the computer player began, or its own. A defend
    /// flare on a unit no longer does once the unit has been unable to move.
    pub own_goal: bool,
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
    pub fn watch(&mut self, world: &World, player: u32, numbers: &InternalFlares) {
        for flare in self.watch.look(world, player, numbers) {
            log::debug!(
                "{player}: flares {:?} on {:?} at {:?}",
                flare.asks,
                flare.on,
                flare.at
            );
            place(&mut self.own, flare, world.time);
        }
    }

    /// Adds `new` to its own flares, as [`place`] does.
    pub fn place(&mut self, new: Own, now: f32) {
        place(&mut self.own, new, now);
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
        let at = match world.sees_flare(player, flare) {
            true => world.flare_position(flare),
            false => flare.at,
        };
        out.push(Heeded {
            asks,
            on: world.flare_anchor(flare),
            at,
            region: picture.region(at),
            priority: match flare.scripted {
                true => world.rules.trigger_flare_priority,
                false => priority,
            },
            additive: false,
            own_goal: for_it && world.flare_placed(flare) >= since && !ended.contains(&flare.id),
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

/// What a computer player last saw of the match, to tell what's happened
/// since.
#[derive(Debug, Default)]
struct Watch {
    /// The game time it last looked, once it has.
    looked: Option<f32>,
    buildings: Vec<BuildingSeen>,
    /// Whether each organization was still in the match.
    organizations: Vec<bool>,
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
    ///
    /// [computer-players#answering-bombardment]: ../../../../docs/spec/computer-players.toml
    fn look(&mut self, world: &World, player: u32, numbers: &InternalFlares) -> Vec<Own> {
        let n = numbers;
        let now = world.time;
        let ally = |side: u32| world.sides.relation(player, side) == tgmap::Relation::Ally;
        let enemy = |side: u32| world.sides.relation(player, side) == tgmap::Relation::Enemy;
        let flare = |asks, on: Piece, (seconds, priority): (f32, f32)| Own {
            asks,
            on: Some(on),
            at: world.middle(on),
            priority,
            additive: false,
            ends: now + seconds,
        };
        let mut out = Vec::new();
        if let Some(looked) = self.looked {
            for (b, building) in world.buildings.iter().enumerate() {
                let Some(&BuildingSeen { owner, site, stood }) = self.buildings.get(b) else {
                    continue;
                };
                let piece = Piece::Building(b);
                let stands = building.standing();
                if owner == player && building.owner != player && stands {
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
            for (e, o) in world.organizations.iter().enumerate() {
                let was = self.organizations.get(e).copied().unwrap_or(false);
                let beaten = o.struck.is_some_and(|s| s.by == player);
                if was && world.destroyed(e) && enemy(o.owner) && beaten {
                    let beaten = (
                        n.attack_region_on_organization_defeated_flare_duration,
                        n.attack_region_on_organization_defeated_flare_priority,
                    );
                    out.push(Own {
                        additive: n.attack_region_on_organization_defeated_flare_is_additive,
                        at: fell(world, e),
                        on: None,
                        ..flare(Asks::Attack, Piece::Organization(e), beaten)
                    });
                }
            }
            // For as long as they're remembered
            // ([computer-players#answering-bombardment]). An unpacked HQ's
            // are its regiment's.
            let regiments = (world.organizations.iter())
                .filter(|o| o.owner == player)
                .flat_map(|o| &o.bombarded);
            let buildings = (world.buildings.iter())
                .filter(|b| b.owner == player)
                .flat_map(|b| &b.bombarded);
            for by in regiments.chain(buildings) {
                let there = by.remembered(now) && !world.left(by.by);
                if there && enemy(world.piece_owner(by.by)) {
                    let bombarders = (
                        n.attack_bombarder_flare_duration,
                        n.attack_bombarder_flare_default_priority,
                    );
                    out.push(flare(Asks::Attack, by.by, bombarders));
                }
            }
        }
        self.looked = Some(now);
        self.buildings = (world.buildings.iter())
            .map(|b| BuildingSeen {
                owner: b.owner,
                site: b.constructing,
                stood: b.standing(),
            })
            .collect();
        self.organizations = (0..world.organizations.len())
            .map(|r| !world.destroyed(r))
            .collect();
        out
    }
}

/// Where the organization at `e`, all of whose members are dead, fell:
/// among them.
fn fell(world: &World, e: usize) -> [f32; 2] {
    let members = &world.organizations[e].units;
    match members.is_empty() {
        true => world.centre(e),
        false => world.average(members),
    }
}

/// Adds `new` to its own flares. One that isn't additive first tidies
/// those that aren't: it takes out those whose time is up and those it
/// outlasts at no less priority, and isn't added if one outlasts it at
/// no less priority.
fn place(own: &mut Vec<Own>, new: Own, now: f32) {
    if new.additive {
        own.push(new);
        return;
    }
    let mut kept = true;
    own.retain(|f| {
        if f.additive || !kept {
            return true;
        }
        if f.ends <= now || (f.ends <= new.ends && f.priority <= new.priority) {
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
            // Its own buildings it always sees; others where it saw them.
            let at = match f.on {
                Some(Piece::Building(b)) if world.buildings[b].owner == picture.player => {
                    world.buildings[b].position
                }
                _ => f.at,
            };
            Heeded {
                asks: f.asks,
                on: f.on,
                at,
                region: picture.region(at),
                priority: f.priority,
                additive: f.additive,
                own_goal: true,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bombarder;
    use crate::testing::{building, skirmish, struck, with_buildings};

    /// Player 1's rifleman and house, and player 2's rifleman.
    fn world() -> World {
        with_buildings(skirmish(), &[building(9, 1, [60.0, 60.0])])
    }

    /// What player 1 flares for itself after `happen` changes `w`.
    fn flared(w: &mut World, happen: impl FnOnce(&mut World)) -> Vec<Own> {
        let numbers = InternalFlares::default();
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
        let fell = w.centre(1);
        let beaten = flared(&mut w, |w| {
            w.organizations[1].struck = Some(struck(1, None, w.time));
            w.destroy(1);
        });
        assert_eq!(one(&beaten), (Asks::Attack, None, 200.0, true));
        assert_eq!(beaten[0].at, fell);
    }

    #[test]
    fn it_flares_what_bombards_it_for_attack() {
        let mut w = world();
        let shelled = flared(&mut w, |w| {
            w.organizations[0].bombarded.push(Bombarder {
                by: Piece::Organization(1),
                time: w.time,
                length: 10.0,
            })
        });
        let bombarder = Some(Piece::Organization(1));
        assert_eq!(one(&shelled), (Asks::Attack, bombarder, 1000.0, false));
        // As it does what bombards its building.
        let mut w = world();
        let shelled = flared(&mut w, |w| {
            w.buildings[0].bombarded.push(Bombarder {
                by: Piece::Organization(1),
                time: w.time,
                length: 10.0,
            })
        });
        assert_eq!(one(&shelled), (Asks::Attack, bombarder, 1000.0, false));
    }

    #[test]
    fn it_flares_what_bombards_it_as_the_match_plays() {
        let mut w = world();
        let numbers = InternalFlares::default();
        let mut watch = Watch::default();
        watch.look(&w, 1, &numbers);
        // A hit lands during the tick after a look, at the time of the look.
        let gun = crate::Target::Unit(w.organizations[1].units[0]);
        w.shell(Piece::Building(0), gun, 4.0);
        w.buildings[0].struck = Some(struck(2, None, w.time));
        w.tick();
        let flares = watch.look(&w, 1, &numbers);
        let asked: Vec<_> = flares.iter().map(|f| (f.asks, f.on)).collect();
        let on = [Piece::Building(0), Piece::Organization(1)].map(Some);
        assert_eq!(asked, [(Asks::Defend, on[0]), (Asks::Attack, on[1])]);
        // Until the bombarder is forgotten.
        w.time += 10.0;
        assert!(watch.look(&w, 1, &numbers).is_empty());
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
        place(&mut flares, own(500.0, 60.0, false), 10.0);
        let left: Vec<_> = flares.iter().map(|f| (f.priority, f.ends)).collect();
        assert_eq!(left, [(900.0, 20.0), (10.0, 5.0), (500.0, 60.0)]);
        // One as strong that lasts as long keeps the next out.
        place(&mut flares, own(500.0, 60.0, false), 10.0);
        assert_eq!(flares.len(), 3);
    }

    #[test]
    fn additive_flares_add_up_on_top_of_the_strongest_other() {
        let heeded = |priority, additive| Heeded {
            asks: Asks::Attack,
            on: None,
            at: [0.0; 2],
            region: None,
            priority,
            additive,
            own_goal: true,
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
