//! Fog of war: which tiles each side sees now, and which it has ever
//! seen.

use std::collections::{BTreeMap, BTreeSet};

use tgdata::{FogSetting, Id};
use tgmap::{Relation, Tile};

use crate::{Picture, Piece, World, within};

/// How a tile stands for a side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Seen {
    /// Never seen.
    Unexplored,
    /// Seen before, not now.
    Explored,
    /// Seen now.
    Visible,
}

/// Each side's view of the map, kept by tile.
#[derive(Debug, Clone)]
pub struct Fog {
    pub setting: FogSetting,
    /// Tiles per side of the map.
    side: usize,
    /// By player id.
    sides: BTreeMap<u32, SideFog>,
}

#[derive(Debug, Clone)]
struct SideFog {
    /// Row-major, whether something of the side sees each tile.
    now: Vec<bool>,
    /// Whether the side has ever seen each tile.
    ever: Vec<bool>,
    /// Whether the side sees each tile through what it fights, which
    /// doesn't explore it.
    remote: Vec<bool>,
}

impl SideFog {
    fn new(tiles: usize, explored: bool) -> Self {
        SideFog {
            now: vec![false; tiles],
            ever: vec![explored; tiles],
            remote: vec![false; tiles],
        }
    }

    fn seen(&self, i: usize) -> Seen {
        match (self.now[i] || self.remote[i], self.ever[i]) {
            (true, _) => Seen::Visible,
            (false, true) => Seen::Explored,
            (false, false) => Seen::Unexplored,
        }
    }
}

const TILE: f32 = tgmap::pathing::CELL_SIZE;

/// A radius pushed out to a quarter tile past the whole tiles it spans,
/// unless it's already that far past them.
fn padded(radius: f32) -> f32 {
    let tiles = radius / TILE;
    match tiles.fract() < 0.25 {
        true => (tiles.floor() + 0.25) * TILE,
        false => radius,
    }
}

impl Fog {
    pub(crate) fn new(side: usize, setting: FogSetting) -> Self {
        Fog {
            setting,
            side,
            sides: BTreeMap::new(),
        }
    }

    fn side_mut(&mut self, player: u32) -> &mut SideFog {
        let tiles = self.side * self.side;
        let explored = self.setting == FogSetting::Explored;
        (self.sides)
            .entry(player)
            .or_insert_with(|| SideFog::new(tiles, explored))
    }

    /// Marks the tiles whose centres lie within `radius` of the centre of
    /// the tile under `at`, in `layer` of `player`'s view.
    fn stamp(&mut self, player: u32, at: [f32; 2], radius: f32, remote: bool) {
        let reach = padded(radius) / TILE;
        let centre = Tile::at(at);
        let n = reach.floor() as i32;
        let side = self.side as i32;
        let fog = self.side_mut(player);
        for dy in -n..=n {
            let y = centre.y + dy;
            if !(0..side).contains(&y) {
                continue;
            }
            let across = (reach * reach - (dy * dy) as f32).max(0.0).sqrt().floor() as i32;
            for x in (centre.x - across).max(0)..=(centre.x + across).min(side - 1) {
                let i = y as usize * side as usize + x as usize;
                match remote {
                    true => fog.remote[i] = true,
                    false => {
                        fog.now[i] = true;
                        fog.ever[i] = true;
                    }
                }
            }
        }
    }

    /// Has `player` see the tiles within `radius` of `at`, as a test sets
    /// up what a side has explored.
    #[cfg(test)]
    pub(crate) fn see(&mut self, player: u32, at: [f32; 2], radius: f32) {
        self.stamp(player, at, radius, false);
    }

    /// How a tile stands for `player` and the sides it shares sight with,
    /// out of `allies`.
    fn seen_by(&self, allies: &[u32], i: usize) -> Seen {
        if self.setting == FogSetting::None {
            return Seen::Visible;
        }
        let explored = self.setting == FogSetting::Explored;
        let seen = allies
            .iter()
            .filter_map(|p| self.sides.get(p))
            .map(|f| f.seen(i));
        let floor = match explored {
            true => Seen::Explored,
            false => Seen::Unexplored,
        };
        seen.max().unwrap_or(floor).max(floor)
    }
}

impl World {
    /// Starts the fog over with `setting`, every side seeing what its
    /// things see now.
    pub fn set_fog(&mut self, setting: FogSetting) {
        self.fog = Fog::new(self.pathing.side, setting);
        self.look();
    }

    /// Gives each side back the ground it had explored when the game was
    /// saved, by player id, row-major from the south-west corner
    /// ([saved-games#seen-masks]); what it sees now follows from its
    /// things.
    ///
    /// [saved-games#seen-masks]: ../../../docs/spec/saved-games.toml
    pub fn explore_as_saved(&mut self, explored: &BTreeMap<u32, Vec<bool>>) {
        if self.fog.setting == FogSetting::None {
            return;
        }
        for (&player, tiles) in explored {
            let side = self.fog.side_mut(player);
            for (ever, &saved) in side.ever.iter_mut().zip(tiles) {
                *ever |= saved;
            }
        }
        self.look();
    }

    /// The players whose sight `player` shares: itself and its allies.
    pub fn sharing_sight(&self, player: u32) -> Vec<u32> {
        let mut sharing = vec![player];
        let players = self.sides.players.iter().map(|p| p.id);
        sharing.extend(
            players.filter(|&p| p != player && self.sides.relation(player, p) == Relation::Ally),
        );
        sharing
    }

    /// How the tile under `at` stands for `player`.
    pub fn seen(&self, player: u32, at: [f32; 2]) -> Seen {
        self.seen_with(&self.sharing_sight(player), at)
    }

    /// How the tile under `at` stands for the sides `allies`, sharing sight.
    pub(crate) fn seen_with(&self, allies: &[u32], at: [f32; 2]) -> Seen {
        let index = Tile::at(at).index(self.fog.side);
        index.map_or(Seen::Unexplored, |i| self.fog.seen_by(allies, i))
    }

    /// Which tiles `player` itself has explored, row-major from the
    /// south-west corner.
    pub fn explored(&self, player: u32) -> Vec<bool> {
        match self.fog.sides.get(&player) {
            Some(side) => side.ever.clone(),
            None => {
                let tiles = self.fog.side * self.fog.side;
                vec![self.fog.setting == FogSetting::Explored; tiles]
            }
        }
    }

    /// How many tiles `player` itself has explored.
    pub fn explored_tiles(&self, player: u32) -> usize {
        match self.fog.sides.get(&player) {
            Some(side) => side.ever.iter().filter(|&&e| e).count(),
            None if self.fog.setting == FogSetting::Explored => self.fog.side * self.fog.side,
            None => 0,
        }
    }

    /// How every tile stands for `player`, row-major from the south-west
    /// corner.
    pub fn view(&self, player: u32) -> Vec<Seen> {
        let allies = self.sharing_sight(player);
        let tiles = self.fog.side * self.fog.side;
        (0..tiles).map(|i| self.fog.seen_by(&allies, i)).collect()
    }

    /// Whether `player` sees the unit at `u`: its own and its allies'
    /// always, others' while it's, or its organization is, on ground it sees.
    pub fn sees_unit(&self, player: u32, u: usize) -> bool {
        let r = self.units[u].organization;
        let members = self.members_seen(&self.sharing_sight(player), r);
        let place = self.organizations[r].slot_of(u);
        place.is_some_and(|i| members[i])
    }

    /// Whether `player` sees each unit, as [`World::sees_unit`] has it.
    pub fn sees_units(&self, player: u32) -> Vec<bool> {
        let allies = self.sharing_sight(player);
        let mut seen = vec![false; self.units.len()];
        for r in 0..self.organizations.len() {
            let members = self.members_seen(&allies, r);
            for (&u, shown) in self.organizations[r].units.iter().zip(members) {
                seen[u] = shown;
            }
        }
        seen
    }

    /// Whether the sides `allies` see each member of the organization at `r`,
    /// in its order.
    pub(crate) fn members_seen(&self, allies: &[u32], r: usize) -> Vec<bool> {
        let organization = &self.organizations[r];
        if self.fog.setting == FogSetting::None || allies.contains(&organization.owner) {
            return vec![true; organization.units.len()];
        }
        let from = self.leader_position(r);
        let strayed: Vec<bool> = (organization.units.iter())
            .map(|&u| self.strays(r, u, from))
            .collect();
        let visible: Vec<bool> = (organization.units.iter())
            .map(|&u| {
                let unit = &self.units[u];
                unit.alive() && self.seen_with(allies, unit.position) == Seen::Visible
            })
            .collect();
        // Those with the organization show while any of them does.
        let with = (strayed.iter().zip(&visible)).any(|(&strayed, &visible)| !strayed && visible);
        (strayed.iter().zip(&visible))
            .map(|(&strayed, &visible)| visible || (!strayed && with))
            .collect()
    }

    /// Whether `player` sees the building at `b`: its own and its allies'
    /// always, others' while any ground under it is seen.
    pub fn sees_building(&self, player: u32, b: usize) -> bool {
        self.sees_building_with(&self.sharing_sight(player), b)
    }

    /// As [`World::sees_building`], for the side sharing sight with
    /// `allies`.
    pub(crate) fn sees_building_with(&self, allies: &[u32], b: usize) -> bool {
        let building = &self.buildings[b];
        if self.fog.setting == FogSetting::None || allies.contains(&building.owner) {
            return true;
        }
        self.building_seen_with(allies, b) == Seen::Visible
    }

    /// How the best-seen tile under the building at `b` stands for
    /// `player`.
    pub fn building_seen(&self, player: u32, b: usize) -> Seen {
        self.building_seen_with(&self.sharing_sight(player), b)
    }

    fn building_seen_with(&self, allies: &[u32], b: usize) -> Seen {
        let building = &self.buildings[b];
        let tiles: Vec<Tile> = match &building.obstacle {
            Some(o) => o.footprint().collect(),
            None => vec![Tile::at(building.position)],
        };
        let seen = tiles.into_iter().filter_map(|t| t.index(self.fog.side));
        seen.map(|i| self.fog.seen_by(allies, i))
            .max()
            .unwrap_or(Seen::Unexplored)
    }

    fn sight_of(&self, template: &Id) -> Option<&tgdata::Sight> {
        self.rules.sights.get(template)
    }

    /// Whether the unit at `u` has left the zone of control of its
    /// organization, at `r` and led `from`, and so sees, and is seen, on its
    /// own. Without a zone there's nothing to stray from.
    pub(crate) fn strays(&self, r: usize, u: usize, from: [f32; 2]) -> bool {
        let organization = &self.organizations[r];
        let control = organization.control(&self.rules.guard_rules);
        if organization.units.len() < 2 || organization.leader_unit() == Some(u) || control <= 0.0 {
            return false;
        }
        !within(self.units[u].position, from, control)
    }

    /// Lays each side's sight afresh from what its things see now.
    pub(crate) fn look(&mut self) {
        if self.fog.setting == FogSetting::None {
            return;
        }
        for p in self.sides.players.iter().map(|p| p.id) {
            self.fog.side_mut(p);
        }
        for fog in self.fog.sides.values_mut() {
            fog.now.fill(false);
            fog.remote.fill(false);
        }
        let mut discs: Vec<(u32, [f32; 2], f32)> = Vec::new();
        let mut remote: Vec<(u32, [f32; 2], f32)> = Vec::new();
        for r in 0..self.organizations.len() {
            if self.destroyed(r) {
                continue;
            }
            let organization = &self.organizations[r];
            let owner = organization.owner;
            let at = self.leader_position(r);
            if self.survivors(r).next().is_none() {
                continue;
            }
            let sight = self.sight_of(&organization.template);
            if let Some(s) = sight {
                discs.push((owner, at, s.range));
            }
            // Those that have strayed from it see for themselves.
            for u in self.survivors(r) {
                if self.strays(r, u, at)
                    && let Some(s) = self.sight_of(&self.units[u].template)
                {
                    discs.push((owner, self.units[u].position, s.range));
                }
            }
            if let Some(s) = sight.filter(|s| s.remote > 0.0) {
                for p in self.organization_shown_to(r) {
                    remote.push((p, at, s.remote));
                }
            }
        }
        for b in 0..self.buildings.len() {
            let building = &self.buildings[b];
            if building.gone() || building.unpacking.is_some() {
                continue;
            }
            let Some(s) = self.sight_of(&building.template) else {
                continue;
            };
            discs.push((building.owner, building.position, s.range));
            if s.remote > 0.0 {
                for p in self.building_shown_to(b) {
                    remote.push((p, building.position, s.remote));
                }
            }
        }
        // A prop fights no one, so is shown to no one by its remote sight.
        for prop in self.props.iter().filter(|p| p.standing()) {
            let (Some(owner), Some(s)) = (prop.owner, self.sight_of(&prop.template)) else {
                continue;
            };
            discs.push((owner, prop.position, s.range));
        }
        discs.extend(self.watches.iter().map(|w| (w.player, w.at, w.range)));
        for (p, at, radius) in discs {
            self.fog.stamp(p, at, radius, false);
        }
        for (p, at, radius) in remote {
            self.fog.stamp(p, at, radius, true);
        }
        self.keep_pictures();
    }

    /// Has each side that sees a building take a picture of it standing,
    /// or drop the one it had of it gone or dead.
    fn keep_pictures(&mut self) {
        let players: Vec<(u32, Vec<u32>)> = (self.sides.players.iter())
            .map(|p| (p.id, self.sharing_sight(p.id)))
            .collect();
        for b in 0..self.buildings.len() {
            let building = &self.buildings[b];
            let standing = !building.gone();
            if !standing && building.pictured.is_empty() {
                continue;
            }
            let seeing: Vec<u32> = (players.iter())
                .filter(|(_, allies)| self.sees_building_with(allies, b))
                .map(|&(p, _)| p)
                .collect();
            let picture = Picture {
                time: self.time,
                owner: building.owner,
                health: building.health,
                max_health: self.building_max_health(b),
            };
            let pictured = &mut self.buildings[b].pictured;
            for p in seeing {
                match standing {
                    true => pictured.insert(p, picture),
                    false => pictured.remove(&p),
                };
            }
        }
    }

    /// The sides other than its own fighting the organization at `r`: those
    /// engaging or bombarding it, and, as
    /// [`reveal_attacker`](crate::Rules::reveal_attacker) has it, those it
    /// engages or fires on ([fog#remote-detection-range]).
    fn organization_shown_to(&self, r: usize) -> BTreeSet<u32> {
        let organization = &self.organizations[r];
        let mut sides = BTreeSet::new();
        let engaging = self
            .organizations
            .iter()
            .filter(|o| o.engaged.contains(&Piece::Organization(r)));
        sides.extend(engaging.map(|o| o.owner));
        let bombarding = organization
            .bombarded
            .iter()
            .filter(|b| b.time + b.length >= self.time);
        sides.extend(bombarding.map(|b| self.piece_owner(b.by)));
        if self.rules.reveal_attacker {
            sides.extend(organization.engaged.iter().map(|&e| self.piece_owner(e)));
            let targets = organization
                .units
                .iter()
                .filter_map(|&u| self.units[u].target);
            sides.extend(targets.map(|t| self.owner(t)));
        }
        sides.remove(&organization.owner);
        sides
    }

    /// The sides other than its own fighting the building at `b`: those
    /// engaging it, and those it's aimed at.
    fn building_shown_to(&self, b: usize) -> BTreeSet<u32> {
        let building = &self.buildings[b];
        let mut sides = BTreeSet::new();
        let engaging = self
            .organizations
            .iter()
            .filter(|o| o.engaged.contains(&Piece::Building(b)));
        sides.extend(engaging.map(|o| o.owner));
        let bombarding = (self.bombarders_of(b).iter()).filter(|b| b.time + b.length >= self.time);
        sides.extend(bombarding.map(|b| self.piece_owner(b.by)));
        sides.extend(building.target.map(|t| self.owner(t)));
        sides.remove(&building.owner);
        sides
    }
}

crate::hash::digest!(Fog { setting, sides } skip {
    // The map's.
    side,
});

impl crate::hash::Digest for SideFog {
    fn digest(&self, h: &mut crate::hash::Hasher) {
        // What it sees now follows from where things stand.
        let SideFog {
            ever,
            remote,
            now: _,
        } = self;
        h.bits(ever);
        h.bits(remote);
    }
}

crate::hash::digest_fieldless!(FogSetting);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;

    use tgdata::Fighter;
    use tgmap::{Domain, Pathing};

    /// Two unarmed soldiers, [`sighted`] 6 round and 3 remotely.
    fn pair(fog: tgdata::FogSetting) -> World {
        sighted(vec![soldier(vec![]), soldier(vec![])], 6.0, 3.0, fog)
    }

    /// Players 1 and 2 at war, as `battle` has them, seeing `range` round
    /// themselves and showing those fighting them `remote` round them.
    fn sighted(fighters: Vec<Fighter>, range: f32, remote: f32, fog: tgdata::FogSetting) -> World {
        let mut w = battle(&[1, 2], fighters, at_war());
        w.rules
            .sights
            .insert(Id::from("squad"), tgdata::Sight { range, remote });
        w.set_fog(fog);
        w
    }

    fn put(w: &mut World, u: usize, at: [f32; 2]) {
        w.units[u].position = at;
        w.units[u].previous = at;
    }

    #[test]
    fn radii_reach_a_quarter_tile_past_whole_tiles() {
        assert_eq!(padded(18.0), 18.5);
        assert_eq!(padded(26.0), 26.5);
        assert_eq!(padded(65.0), 65.0);
        assert_eq!(padded(18.4), 18.5);
        assert_eq!(padded(18.6), 18.6);
    }

    #[test]
    fn sides_and_their_allies_see_round_their_things_and_remember_it() {
        let mut w = pair(tgdata::FogSetting::Full);
        put(&mut w, 1, [70.0, 70.0]);
        w.tick();
        // Tile centres within 6.5 of the centre of the tile under it.
        assert_eq!(w.seen(1, [10.0, 10.0]), Seen::Visible);
        assert_eq!(w.seen(1, [10.0, 17.0]), Seen::Visible);
        assert_eq!(w.seen(1, [10.0, 19.0]), Seen::Unexplored);
        assert_eq!(w.seen(3, [10.0, 10.0]), Seen::Visible);
        assert_eq!(w.seen(2, [10.0, 10.0]), Seen::Unexplored);
        assert!(w.sees_unit(1, 0) && w.sees_unit(3, 0) && !w.sees_unit(2, 0));
        assert!(!w.sees_unit(1, 1));

        put(&mut w, 0, [40.0, 10.0]);
        w.tick();
        assert_eq!(w.seen(1, [10.0, 10.0]), Seen::Explored);
        assert_eq!(w.seen(1, [40.0, 10.0]), Seen::Visible);
        // Until the second comes near enough to be seen.
        put(&mut w, 1, [44.0, 10.0]);
        w.tick();
        assert!(w.sees_unit(1, 1) && w.sees_unit(2, 0));
    }

    #[test]
    fn the_setting_decides_what_starts_explored_or_is_never_hidden() {
        let w = pair(tgdata::FogSetting::Explored);
        assert_eq!(w.seen(1, [10.0, 10.0]), Seen::Visible);
        assert_eq!(w.seen(1, [70.0, 70.0]), Seen::Explored);
        let w = pair(tgdata::FogSetting::None);
        assert_eq!(w.seen(2, [70.0, 70.0]), Seen::Visible);
        assert!(w.sees_unit(2, 0));
    }

    #[test]
    fn what_a_side_has_explored_is_its_own_and_all_under_explored() {
        let w = pair(tgdata::FogSetting::Full);
        let tile = |at: [f32; 2]| tgmap::Tile::at(at);
        let index = |at| {
            let t = tile(at);
            t.y as usize * w.fog.side + t.x as usize
        };
        let explored = w.explored(1);
        assert!(explored[index([10.0, 10.0])] && !explored[index([70.0, 70.0])]);
        // A side nothing of which has looked yet.
        assert!(w.explored(9).iter().all(|&e| !e));
        let w = pair(tgdata::FogSetting::Explored);
        assert!(w.explored(9).iter().all(|&e| e));
    }

    #[test]
    fn a_saved_game_gives_each_side_back_what_it_had_explored() {
        let mut w = pair(tgdata::FogSetting::Full);
        let far = [70.0, 70.0];
        let mut saved = w.explored(1);
        saved[tgmap::Tile::at(far).index(w.fog.side).unwrap()] = true;
        assert_eq!(w.seen(1, far), Seen::Unexplored);
        w.explore_as_saved(&BTreeMap::from([(1, saved.clone())]));
        assert_eq!(w.explored(1), saved);
        assert_eq!(w.seen(1, far), Seen::Explored);
        // What it sees now is as its things see.
        assert_eq!(w.seen(1, [10.0, 10.0]), Seen::Visible);
        assert_eq!(w.seen(2, far), Seen::Unexplored);
    }

    #[test]
    fn a_picture_keeps_the_owner_and_health_last_seen() {
        let house = building(9, 2, [40.0, 10.0]);
        let mut w = with_buildings(pair(tgdata::FogSetting::Full), &[house]);
        w.rules.sights.insert(
            Id::from("squad"),
            tgdata::Sight {
                range: 40.0,
                remote: 0.0,
            },
        );
        w.buildings[0].health /= 2.0;
        w.tick();
        let picture = w.buildings[0].pictured[&1];
        assert_eq!(picture.owner, 2);
        assert_eq!(picture.health, w.buildings[0].health);
        // Out of sight, it's kept as it was.
        w.rules.sights.insert(
            Id::from("squad"),
            tgdata::Sight {
                range: 5.0,
                remote: 0.0,
            },
        );
        w.tick();
        w.buildings[0].health = 1.0;
        w.tick();
        assert_eq!(w.buildings[0].pictured[&1], picture);
    }

    #[test]
    fn what_fights_a_side_is_shown_it_without_exploring() {
        // Too short-sighted to see each other 10 apart, but firing on each
        // other shows each to the other.
        let mut w = sighted(
            vec![
                soldier(vec![rifle(12.0, 1.0)]),
                soldier(vec![rifle(12.0, 1.0)]),
            ],
            2.0,
            3.0,
            tgdata::FogSetting::Full,
        );
        assert!(!w.sees_unit(2, 0));
        w.tick();
        assert!(w.sees_unit(2, 0) && w.sees_unit(1, 1));
        // Once they stop, it's as if never seen.
        for u in &mut w.units {
            u.fighter = None;
            u.target = None;
        }
        w.organizations.iter_mut().for_each(|r| r.engaged.clear());
        w.tick();
        assert_eq!(w.seen(2, [10.0, 10.0]), Seen::Unexplored);
    }

    #[test]
    fn an_attacker_is_shown_its_victim_only_where_the_data_says() {
        // Only the first can fire.
        let firing = |reveal| {
            let mut w = sighted(
                vec![soldier(vec![rifle(12.0, 1.0)]), soldier(Vec::new())],
                2.0,
                3.0,
                tgdata::FogSetting::Full,
            );
            w.rules.reveal_attacker = reveal;
            w.tick();
            assert!(w.sees_unit(1, 1));
            w.sees_unit(2, 0)
        };
        assert!(firing(true));
        assert!(!firing(false));
    }

    #[test]
    fn units_stray_only_from_a_zone_of_control() {
        let mut w = world(Pathing::uniform(40, Domain::Land));
        put(&mut w, 1, [60.0, 60.0]);
        let from = w.units[0].position;
        assert!(!w.strays(0, 1, from));
        w.organizations[0].control_range = 10.0;
        assert!(w.strays(0, 1, from) && !w.strays(0, 0, from));
    }
}
