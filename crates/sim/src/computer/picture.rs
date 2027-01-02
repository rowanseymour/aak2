//! What a computer player makes of the match when it plans: its own
//! things, the enemy things it knows of, and how strong each side is in
//! each region.

use std::collections::{BTreeMap, HashMap};

use data::sai::MapAnalysis;
use map::Relation;

use crate::targets::Thing;
use crate::{Piece, Target, World};

/// How a thing's strength weakens out to the edge of its reach: the share
/// left at the edge, before `exponent` ([computer-players#influence-spread]).
#[derive(Debug, Clone, Copy)]
struct Weakening {
    edge: f32,
    exponent: f32,
}

/// An enemy thing a computer player knows of: one it sees, or a building
/// it saw ([computer-players#follows-side-fog]).
///
/// [computer-players#follows-side-fog]: ../../../../docs/spec/computer-players.toml
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Known {
    pub piece: Piece,
    /// Where it is, or was last seen.
    pub at: [f32; 2],
    pub seen: bool,
}

/// How strong each side is in each region, as `player` weighs it: what
/// [`Picture`] holds of it, kept between refreshes.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Strength {
    friendly: Vec<f32>,
    enemy: Vec<f32>,
    friendly_static: Vec<f32>,
    enemy_static: Vec<f32>,
    friendly_border: Vec<f32>,
    enemy_border: Vec<f32>,
    owned: Vec<f32>,
    others: BTreeMap<u32, Vec<f32>>,
    owned_static: Vec<f32>,
    allied: Vec<f32>,
    allied_static: Vec<f32>,
}

impl Strength {
    /// The influence in `region` of its own side's alone, and of its
    /// enemies, that of units and buildings together.
    pub fn owned_and_enemy(&self, region: usize) -> Option<(f32, f32)> {
        let owned = *self.owned.get(region)?;
        Some((owned, self.enemy[region] + self.enemy_static[region]))
    }

    /// Each region's strength as `player` sees it now, weighed by
    /// `analysis`, each enemy thing's multiplied by what `learnt` gives for
    /// it.
    pub fn weigh(
        world: &World,
        player: u32,
        analysis: MapAnalysis,
        learnt: &dyn Fn(Piece) -> f32,
    ) -> Strength {
        let mut picture = Picture::blank(world, player, analysis);
        picture.weigh(learnt);
        Strength {
            friendly: picture.friendly,
            enemy: picture.enemy,
            friendly_static: picture.friendly_static,
            enemy_static: picture.enemy_static,
            friendly_border: picture.friendly_border,
            enemy_border: picture.enemy_border,
            owned: picture.owned,
            others: picture.others,
            owned_static: picture.owned_static,
            allied: picture.allied,
            allied_static: picture.allied_static,
        }
    }
}

/// One planning think's view of the match for side `player`.
pub(super) struct Picture<'w> {
    pub world: &'w World,
    pub player: u32,
    /// How far its mood weighs strength as felt, while weighing it.
    analysis: MapAnalysis,
    /// Its own organizations still in the match that it may order.
    pub organizations: Vec<usize>,
    /// Its own buildings standing.
    pub buildings: Vec<usize>,
    /// The enemy things it knows of.
    pub known: Vec<Known>,
    /// Each region's strength as last refreshed, of its side and allies,
    /// and of its enemies:
    /// that of units, and of buildings.
    pub friendly: Vec<f32>,
    pub enemy: Vec<f32>,
    pub friendly_static: Vec<f32>,
    pub enemy_static: Vec<f32>,
    /// Each region's strength of buildings felt further off, which marks
    /// borders: that of its side and allies, and of its enemies.
    pub friendly_border: Vec<f32>,
    pub enemy_border: Vec<f32>,
    /// Each region's strength of its own side's alone, units and buildings.
    pub owned: Vec<f32>,
    /// The same of each other side's alone, for those with any.
    others: BTreeMap<u32, Vec<f32>>,
    /// Each region's strength of its own side's buildings alone.
    pub owned_static: Vec<f32>,
    /// Each region's strength of its allies' alone: that of units, and of
    /// buildings.
    pub allied: Vec<f32>,
    pub allied_static: Vec<f32>,
    /// Where the side's economy stands.
    pub balance: crate::Balance,
    /// Its side's centre, which its things' worth falls away from, if it
    /// has one.
    pub side_centre: Option<[f32; 2]>,
    /// How many notes it has of enemy things leaving each region.
    pub departed: Vec<usize>,
    /// Where the markers nothing stands on are, by region.
    pub free_markers: Vec<Vec<[f32; 2]>>,
    /// Which units the side sees, by index into [`World::units`].
    pub seen_units: Vec<bool>,
    /// Region-to-region travel, worked out as it's asked for, and that over
    /// land alone.
    travel: std::cell::RefCell<HashMap<usize, std::rc::Rc<Vec<f32>>>>,
    land: std::cell::RefCell<HashMap<usize, std::rc::Rc<Vec<f32>>>>,
    /// Other sides' economies, worked out as they're asked for.
    balances: std::cell::RefCell<HashMap<u32, std::rc::Rc<crate::Balance>>>,
}

impl<'w> Picture<'w> {
    /// The match as `player` sees it, with `memory` the enemy things it saw
    /// before, which this brings up to date.
    #[cfg(test)]
    pub fn new(world: &'w World, player: u32, memory: &mut Vec<Known>) -> Picture<'w> {
        Picture::learnt(world, player, memory, MapAnalysis::default(), &|_| 1.0)
    }

    /// The match as [`Picture::new`] has it, with strength weighed by
    /// `analysis` and each enemy thing's multiplied by what `learnt` gives
    /// for it.
    #[cfg(test)]
    pub fn learnt(
        world: &'w World,
        player: u32,
        memory: &mut Vec<Known>,
        analysis: MapAnalysis,
        learnt: &dyn Fn(Piece) -> f32,
    ) -> Picture<'w> {
        let strength = Strength::weigh(world, player, analysis, learnt);
        Picture::with(world, player, memory, strength)
    }

    /// The match as `player` sees it, with `memory` the enemy things it saw
    /// before, which this brings up to date, and `strength` as it was last
    /// weighed.
    pub fn with(
        world: &'w World,
        player: u32,
        memory: &mut Vec<Known>,
        strength: Strength,
    ) -> Picture<'w> {
        let mut picture = Picture::blank(world, player, MapAnalysis::default());
        let Strength {
            friendly,
            enemy,
            friendly_static,
            enemy_static,
            friendly_border,
            enemy_border,
            owned,
            others,
            owned_static,
            allied,
            allied_static,
        } = strength;
        picture.friendly = friendly;
        picture.enemy = enemy;
        picture.friendly_static = friendly_static;
        picture.enemy_static = enemy_static;
        picture.friendly_border = friendly_border;
        picture.enemy_border = enemy_border;
        picture.owned = owned;
        picture.others = others;
        picture.owned_static = owned_static;
        picture.allied = allied;
        picture.allied_static = allied_static;
        for prop in &world.props {
            let free = prop.marker.as_ref().is_some_and(|m| m.under.is_none());
            let region = picture.region(prop.position);
            if let Some(region) = region.filter(|_| free && prop.standing()) {
                picture.free_markers[region].push(prop.position);
            }
        }
        picture.know(memory);
        picture
    }

    /// `player`'s picture with no strength weighed and no enemy things
    /// known.
    fn blank(world: &'w World, player: u32, analysis: MapAnalysis) -> Picture<'w> {
        let organizations: Vec<usize> = (0..world.organizations.len())
            .filter(|&r| ours(world, player, r))
            .collect();
        let buildings: Vec<usize> = (0..world.buildings.len())
            .filter(|&b| {
                let building = &world.buildings[b];
                building.owner == player && building.standing() && world.computer_may_use(b)
            })
            .collect();
        let regions = world.regions.regions.len();
        let picture = Picture {
            world,
            player,
            analysis,
            organizations,
            buildings,
            known: Vec::new(),
            friendly: vec![0.0; regions],
            enemy: vec![0.0; regions],
            friendly_static: vec![0.0; regions],
            enemy_static: vec![0.0; regions],
            friendly_border: vec![0.0; regions],
            enemy_border: vec![0.0; regions],
            owned: vec![0.0; regions],
            others: BTreeMap::new(),
            owned_static: vec![0.0; regions],
            allied: vec![0.0; regions],
            allied_static: vec![0.0; regions],
            balance: world.balance(player),
            side_centre: None,
            departed: vec![0; regions],
            free_markers: vec![Vec::new(); regions],
            seen_units: world.sees_units(player),
            travel: Default::default(),
            land: Default::default(),
            balances: Default::default(),
        };
        let own = picture.balance.clone().into();
        picture.balances.borrow_mut().insert(player, own);
        picture
    }

    pub fn enemy_of(&self, other: u32) -> bool {
        self.world.sides.relation(self.player, other) == Relation::Enemy
    }

    fn friend_of(&self, other: u32) -> bool {
        self.world.sides.friendly(self.player, other)
    }

    /// Spreads every unit's and building's strength over the regions
    /// around it, seen or not, an enemy's by what it's `learnt` of it.
    fn weigh(&mut self, learnt: &dyn Fn(Piece) -> f32) {
        let world = self.world;
        for r in 0..world.organizations.len() {
            if !counted(world, r) {
                continue;
            }
            let o = &world.organizations[r];
            let (friend, enemy) = (self.friend_of(o.owner), self.enemy_of(o.owner));
            let mut value = combat_value(world, Piece::Organization(r));
            if enemy {
                value *= learnt(Piece::Organization(r));
            }
            let region = self.region_of(r);
            let (Some(region), true, true) = (region, friend || enemy, value > 0.0) else {
                continue;
            };
            let travel = self.land_travel(region);
            if fixed(world, r) {
                let owner = o.owner;
                self.spread_static(owner, &travel, value, o.control_range);
                continue;
            }
            let reach = o.speed.min(world.rules.map_analysis_rules.speed_cap)
                * self.analysis.cv_influence_max_travel_time;
            let weakening = self.weakening();
            let into = if friend {
                &mut self.friendly
            } else {
                &mut self.enemy
            };
            spread(into, &travel, value, reach, reach, weakening);
            let alone = self.alone(o.owner);
            spread(alone, &travel, value, reach, reach, weakening);
            if friend && o.owner != self.player {
                spread(&mut self.allied, &travel, value, reach, reach, weakening);
            }
        }
        // A city's or settlement's buildings spread from its centre.
        let mut centres = HashMap::new();
        for (c, centre) in world.buildings.iter().enumerate() {
            if centre.zone.is_some() && !centre.gone() {
                centres.extend(centre.members.iter().map(|&id| (id, c)));
            }
        }
        for (s, settlement) in world.settlements.iter().enumerate() {
            if let Some(c) = world.centre_there(s) {
                centres.extend(settlement.town().map(|id| (id, c)));
            }
        }
        for b in 0..world.buildings.len() {
            let building = &world.buildings[b];
            if !building.standing() {
                continue;
            }
            let owner = building.owner;
            let mut value = combat_value(world, Piece::Building(b));
            if self.enemy_of(owner) {
                value *= learnt(Piece::Building(b));
            }
            let from = centres.get(&building.id).copied().unwrap_or(b);
            let region = world.regions.at(world.buildings[from].position);
            let sided = self.friend_of(owner) || self.enemy_of(owner);
            let (Some(region), true, true) = (region, sided, value > 0.0) else {
                continue;
            };
            let range = static_reach(world, b);
            let travel = self.land_travel(region);
            self.spread_static(owner, &travel, value, range);
        }
    }

    /// How strength weakens out to the edge of its reach.
    fn weakening(&self) -> Weakening {
        Weakening {
            edge: self.world.rules.map_analysis_rules.influence_edge,
            exponent: self.analysis.cv_influence_exponent,
        }
    }

    /// Spreads `value` of static strength, of `owner`'s, reaching `range`
    /// out over regions as far as `travel` has them.
    fn spread_static(&mut self, owner: u32, travel: &[f32], value: f32, range: f32) {
        let weighed = range * self.world.rules.map_analysis_rules.range_fudge_factor;
        let friend = self.friend_of(owner);
        let weakening = self.weakening();
        let into = match friend {
            true => &mut self.friendly_static,
            false => &mut self.enemy_static,
        };
        spread(into, travel, value, range, weighed, weakening);
        let alone = self.alone(owner);
        spread(alone, travel, value, range, weighed, weakening);
        if owner == self.player {
            let into = &mut self.owned_static;
            spread(into, travel, value, range, weighed, weakening);
        } else if friend {
            spread(
                &mut self.allied_static,
                travel,
                value,
                range,
                weighed,
                weakening,
            );
        }
        let border = match friend {
            true => &mut self.friendly_border,
            false => &mut self.enemy_border,
        };
        let reach = self.analysis.border_influence_range;
        spread(border, travel, value, reach, reach, weakening);
    }

    /// Each region's strength of `side`'s alone.
    fn alone(&mut self, side: u32) -> &mut Vec<f32> {
        if side == self.player {
            return &mut self.owned;
        }
        let regions = self.owned.len();
        (self.others.entry(side)).or_insert_with(|| vec![0.0; regions])
    }

    /// The strength in `region` of `side`'s alone, units and buildings.
    pub fn strength_of(&self, side: u32, region: usize) -> f32 {
        match side == self.player {
            true => self.owned[region],
            false => self.others.get(&side).map_or(0.0, |s| s[region]),
        }
    }

    /// Where `side`'s economy stands.
    pub fn balance_of(&self, side: u32) -> std::rc::Rc<crate::Balance> {
        let mut cache = self.balances.borrow_mut();
        let out = cache.entry(side);
        out.or_insert_with(|| self.world.balance(side).into())
            .clone()
    }

    /// What `weigh` comes to with its side's economy at `balance` instead.
    pub fn as_though<T>(&self, balance: crate::Balance, weigh: impl FnOnce() -> T) -> T {
        let own = self.balance_of(self.player);
        self.balances
            .borrow_mut()
            .insert(self.player, balance.into());
        let out = weigh();
        self.balances.borrow_mut().insert(self.player, own);
        out
    }

    /// Travel from region `from` over land only, which strength spreads
    /// across.
    fn land_travel(&self, from: usize) -> std::rc::Rc<Vec<f32>> {
        let mut cache = self.land.borrow_mut();
        let regions = &self.world.regions;
        let out = cache.entry(from).or_insert_with(|| {
            let land = |r: usize| regions.kind(r) == map::RegionKind::Land;
            regions.travel_through(from, land).into()
        });
        out.clone()
    }

    /// Brings `memory` up to date with what the side sees now, and takes
    /// what it knows from it.
    fn know(&mut self, memory: &mut Vec<Known>) {
        let now = known(self.world, self.player, &self.seen_units, memory);
        *memory = now.clone();
        self.known = now;
    }

    /// Whether its side sees or remembers `piece`, whoever's it is.
    pub fn knows(&self, piece: Piece) -> bool {
        let world = self.world;
        let shown = match piece {
            Piece::Organization(r) => world.survivors(r).any(|u| self.seen_units[u]),
            Piece::Building(b) => {
                world.sees_building(self.player, b)
                    || world.buildings[b].pictured.contains_key(&self.player)
            }
        };
        shown || self.known.iter().any(|k| k.piece == piece)
    }

    /// The picture its side has of the building at `b`, if that's all it has
    /// to go by: one it doesn't see, of a kind that can be packed up, packed
    /// or destroyed since or not ([computer-players#region-attack-remembered]).
    ///
    /// [computer-players#region-attack-remembered]: ../../../../docs/spec/computer-players.toml
    pub fn only_pictured(&self, b: usize) -> Option<&'w crate::Picture> {
        let world = self.world;
        (world.buildings[b].pictured.get(&self.player))
            .filter(|p| world.rules.packing.contains_key(&p.template))
            .filter(|_| !world.sees_building(self.player, b))
    }

    /// Travel from region `from` to each region, by way of regions of its
    /// kind alone ([computer-players#travel-distance]).
    ///
    /// [computer-players#travel-distance]: ../../../../docs/spec/computer-players.toml
    pub fn travel(&self, from: usize) -> std::rc::Rc<Vec<f32>> {
        let mut cache = self.travel.borrow_mut();
        let out = cache.entry(from).or_insert_with(|| {
            let regions = &self.world.regions;
            let open = |r| regions.kind(r) == regions.kind(from);
            regions.travel_through(from, open).into()
        });
        out.clone()
    }

    /// The region `at` is in.
    pub fn region(&self, at: [f32; 2]) -> Option<usize> {
        self.world.regions.at(at)
    }

    /// The region the organization at `r` is in, by its centre.
    pub fn region_of(&self, r: usize) -> Option<usize> {
        self.region(self.world.centre(r))
    }

    /// The centre of region `region`.
    pub fn centre(&self, region: usize) -> [f32; 2] {
        self.world.regions.regions[region].centre
    }

    /// Whether an organization fights: it has strength and isn't a packed
    /// building.
    pub fn fights(&self, r: usize) -> bool {
        let o = &self.world.organizations[r];
        o.unpacks.is_none() && self.world.full_value(r) > 0.0
    }

    /// Whether an organization can escort a builder or truck
    /// ([computer-players#escort-units]).
    ///
    /// [computer-players#escort-units]: ../../../../docs/spec/computer-players.toml
    pub fn escorts(&self, r: usize) -> bool {
        let world = self.world;
        let units = || world.survivors(r).map(|u| &world.units[u]);
        units().any(|u| u.speed_max > 0.0)
            && units().all(|u| u.domain == map::Domain::Land)
            && world.full_value(r) > 0.0
    }

    /// An organization's share of its health left, over its survivors.
    pub fn health(&self, r: usize) -> f32 {
        health_share(self.world, r)
    }

    /// The side's net money a minute.
    pub fn money_rate(&self) -> f32 {
        let money = crate::economy::money(&self.world.rules.economy);
        self.balance.net.get(money)
    }

    /// The side's net amount of `resource` a minute, as the resource bar
    /// counts it: room for a limited resource no more than the most there
    /// can be.
    // computer-players#filter-stat
    pub fn rate(&self, resource: &str) -> f32 {
        let rules = &self.world.rules.economy;
        let net = self.balance.net.get(resource);
        let capped = (self.balance.limits.iter())
            .zip(rules.limits())
            .any(|(limit, (_, by))| by == resource && limit.provided >= rules.limited_max);
        // Only room at its most is cut back, and only then is what's
        // produced worth working out.
        if !capped {
            return net;
        }
        let produced = self.world.ledger(self.player).production.get(resource);
        net - (produced - rules.limited_max).max(0.0)
    }
}

/// Adds `value` to its own region, the one at no distance, and to each
/// region less than `reach` away weakened as if its reach were `weighed`,
/// by `weakening`.
fn spread(
    into: &mut [f32],
    travel: &[f32],
    value: f32,
    reach: f32,
    weighed: f32,
    weakening: Weakening,
) {
    let Weakening { edge, exponent } = weakening;
    for (region, &d) in travel.iter().enumerate() {
        let share = match d {
            0.0 => 1.0,
            d if d < reach && weighed > 0.0 => {
                libm::powf(1.0 - (1.0 - edge) * d / weighed, exponent)
            }
            _ => continue,
        };
        into[region] += value * share;
    }
}

/// The share of its full health the organization at `r` has left.
pub(super) fn health_share(world: &World, r: usize) -> f32 {
    let (have, most) = world.survivors(r).fold((0.0, 0.0), |(h, m), u| {
        (h + world.units[u].health, m + world.max_health(u))
    });
    if most > 0.0 { have / most } else { 1.0 }
}

/// The average of the shares of their full health the members of the
/// organization at `r` have left, one missing counting as having none.
pub(super) fn average_health(world: &World, r: usize) -> f32 {
    let places = world.organizations[r].units.len();
    let have: f32 = (world.survivors(r))
        .map(|u| world.health_share(Target::Unit(u)).unwrap_or(1.0))
        .sum();
    if places > 0 {
        have / places as f32
    } else {
        1.0
    }
}

/// The organization at `r`'s share of its morale left, for one that has
/// any.
pub(super) fn morale_share(world: &World, r: usize) -> f32 {
    (world.morale_share(Thing::Organization(r))).unwrap_or(1.0)
}

/// Whether the organization at `r` counts in its own right, towards its
/// side's strength and as a thing to fight: on the map and not destroyed,
/// whether or not computer control is on for it. One being delivered counts
/// from when it appears, by those of it down or coming down so far
/// (`computer-players#counted-as-wholes`). One unpacked counts as its
/// building does, the building now its member. One out of a base's stock
/// counts with that (`computer-players#stock-counted-with-home`).
pub(super) fn counted(world: &World, r: usize) -> bool {
    !world.destroyed(r) && !world.out_of_stock(r)
}

/// Whether `player`'s computer player has the organization at `r` to
/// give goals and orders to.
pub(super) fn ours(world: &World, player: u32, r: usize) -> bool {
    let organization = &world.organizations[r];
    organization.owner == player
        && !world.uncommanded_organization(r)
        && counted(world, r)
        && world.computer_may_order(r)
}

/// Whether the organization at `r` stands as a building does: one of its
/// members can't move, or it's unpacking or packing up.
pub(super) fn fixed(world: &World, r: usize) -> bool {
    let packing = (world.organizations[r].unpacked_into)
        .is_some_and(|b| world.buildings[b].packing.is_some());
    world.unpacking(r) || packing || world.survivors(r).any(|u| world.units[u].speed_max <= 0.0)
}

/// How far the building at `b` spreads its static strength: its
/// defence's control range, its regiment's if it stands as one, else its
/// guard zone's (`computer-players#influence-reach`).
fn static_reach(world: &World, b: usize) -> f32 {
    let building = &world.buildings[b];
    (world
        .stood_as(b)
        .map(|r| world.organizations[r].control_range))
    .or(building.fighter.notice)
    .or_else(|| world.rules.guard_zones.get(&building.template).copied())
    .unwrap_or(0.0)
}

/// The enemy things `player`'s side knows of now, with `seen_units` the
/// units it sees: those it sees, and the buildings of `memory`, what it saw
/// before, as [`Known`] has them.
pub(super) fn known(
    world: &World,
    player: u32,
    seen_units: &[bool],
    memory: &[Known],
) -> Vec<Known> {
    let enemy_of = |other: u32| world.sides.relation(player, other) == Relation::Enemy;
    let sees = |r: usize| world.survivors(r).any(|u| seen_units[u]);
    // Units move, so one out of sight isn't remembered.
    let remembered = |piece: Piece| match piece {
        Piece::Organization(_) => false,
        Piece::Building(b) => {
            let building = &world.buildings[b];
            building.standing() && enemy_of(building.owner)
        }
    };
    let mut now = Vec::new();
    for r in 0..world.organizations.len() {
        if !counted(world, r) || !enemy_of(world.organizations[r].owner) {
            continue;
        }
        if sees(r) {
            now.push(Known {
                piece: Piece::Organization(r),
                at: world.centre(r),
                seen: true,
            });
        }
    }
    let sharing = world.sharing_sight(player);
    for b in 0..world.buildings.len() {
        let building = &world.buildings[b];
        if !building.standing() || !enemy_of(building.owner) {
            continue;
        }
        // One seen before is remembered below, as its side's map has
        // it.
        if world.sees_building_with(&sharing, b) {
            now.push(Known {
                piece: Piece::Building(b),
                at: building.position,
                seen: true,
            });
        }
    }
    // The buildings it saw before and doesn't now, while they're still
    // there and still an enemy's.
    for old in memory.iter() {
        if now.iter().any(|k| k.piece == old.piece) || !remembered(old.piece) {
            continue;
        }
        now.push(Known {
            seen: false,
            ..old.clone()
        });
    }
    // Its side's pictures of buildings, such as a saved game gives
    // back, count as seen before too.
    for (b, building) in world.buildings.iter().enumerate() {
        let piece = Piece::Building(b);
        let pictured = building.pictured.contains_key(&player);
        if !pictured || !remembered(piece) || now.iter().any(|k| k.piece == piece) {
            continue;
        }
        now.push(Known {
            piece,
            at: building.position,
            seen: false,
        });
    }
    now
}

/// A thing's combat value as a computer player weighs it: as it stands
/// (`computer-players#weighed-by-current-value`).
pub(super) fn combat_value(world: &World, piece: Piece) -> f32 {
    match piece {
        Piece::Organization(r) => world.current_value(r),
        Piece::Building(b) => world.current_target_value(Target::Building(b)),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_plane_out_of_its_airfield_counts_with_it_but_still_as_engaging() {
        // `computer-players#stock-counted-with-home`
        use crate::{Command, Piece, Target};
        let (mut w, carrier) = crate::airfields::tests::fleet();
        let house = Piece::Building(2);
        let strike = Command::AirAttack {
            base: Target::Unit(carrier),
            at: [80.0, 50.0],
            on: Some(house),
        };
        w.apply(1, strike).unwrap();
        let out = w.units[w.sorties[0].plane.unwrap()].organization;
        w.organizations[out].engaged = vec![house];
        assert!(!super::counted(&w, out) && !w.destroyed(out));
        assert!(crate::computer::fighting::engaging(&w, house).contains(&Piece::Organization(out)));
    }

    #[test]
    fn buildings_switched_off_are_left_out() {
        let mut w = crate::testing::headquarters();
        let seen = |w: &crate::World| super::Picture::new(w, 1, &mut Vec::new()).buildings;
        assert_eq!(seen(&w), [0]);
        let id = w.buildings[0].id;
        w.triggers.computer.off_for_things.insert(id);
        assert!(seen(&w).is_empty());
    }

    const STOCK: super::Weakening = super::Weakening {
        edge: 0.2,
        exponent: 1.5,
    };

    #[test]
    fn strength_weakens_to_the_edge_of_its_reach() {
        let mut into = [0.0; 4];
        super::spread(
            &mut into,
            &[0.0, 50.0, 100.0, f32::INFINITY],
            100.0,
            100.0,
            100.0,
            STOCK,
        );
        assert_eq!(into[0], 100.0);
        assert!((into[1] - 100.0 * libm::powf(0.6, 1.5)).abs() < 1e-3);
        assert_eq!(&into[2..], [0.0, 0.0]);
        // A building's is weighed as reaching further than it does.
        let mut into = [0.0; 2];
        super::spread(&mut into, &[0.0, 10.0], 100.0, 10.0, 17.0, STOCK);
        assert_eq!(into[1], 0.0);
        // A higher edge leaves more there.
        let mut into = [0.0; 2];
        let edge = super::Weakening { edge: 0.5, ..STOCK };
        super::spread(&mut into, &[0.0, 50.0], 100.0, 100.0, 100.0, edge);
        assert!((into[1] - 100.0 * libm::powf(0.75, 1.5)).abs() < 1e-3);
    }
}
