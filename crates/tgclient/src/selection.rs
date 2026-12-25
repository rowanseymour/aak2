//! What a selection may hold: things of any side, but only of one standing
//! towards the player and one kind at a time, ranked so that what's picked
//! either joins the selection, replaces it or is passed over. Only a
//! selection of the player's own things takes orders.

use bevy::math::Vec2;
use bevy::prelude::Resource;
use tgsim::{Relation, World};

use crate::object_display::MAX_SELECTED;

/// How a thing's owner stands towards the player, lowest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Standing {
    Neutral,
    Ally,
    Enemy,
    Own,
}

/// What sort of thing it is, lowest first ([selection#kinds]). Many
/// organizations go together, and many movers, but only one building.
///
/// [selection#kinds]: ../../../docs/spec/selection.toml
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    /// What no player commands, such as a tank in no regiment or a supply
    /// drop's crate.
    Uncommanded,
    /// A building, or a truck becoming one.
    Building,
    /// A regiment, or a lone unit that ranks with them, such as a supply
    /// truck.
    Organization,
}

impl Kind {
    /// Whether more than one of it may be selected at once.
    fn many(self) -> bool {
        self != Kind::Building
    }
}

/// Something that can be selected.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Thing {
    Organization(usize),
    Building(usize),
    /// By its id.
    Flare(u32),
}

/// What's selected: organizations, or a building or a flare on its own.
#[derive(Resource, Clone, Default, PartialEq, Eq, Debug)]
pub enum Selection {
    #[default]
    Nothing,
    /// Never none, in the order they were picked.
    Organizations(Vec<usize>),
    /// The building orders go to.
    Building(usize),
    /// By its id.
    Flare(u32),
}

pub fn standing(sim: &World, local: Option<u32>, owner: u32) -> Standing {
    let Some(player) = local else {
        return Standing::Neutral;
    };
    match sim.sides.relation(player, owner) {
        Relation::Itself => Standing::Own,
        Relation::Enemy => Standing::Enemy,
        Relation::Ally => Standing::Ally,
        Relation::Neutral => Standing::Neutral,
    }
}

/// Where a thing ranks in a selection: by standing, then by kind.
pub type Rank = (Standing, Kind);

pub fn rank(sim: &World, local: Option<u32>, thing: Thing) -> Rank {
    match thing {
        Thing::Organization(r) => (
            standing(sim, local, sim.organizations[r].owner),
            organization_kind(sim, r),
        ),
        Thing::Building(b) => (
            standing(sim, local, sim.buildings[b].owner),
            match sim.uncommanded(b) {
                true => Kind::Uncommanded,
                false => Kind::Building,
            },
        ),
        // Ranked with buildings, one at a time.
        Thing::Flare(id) => (
            sim.flare(id)
                .map_or(Standing::Neutral, |f| standing(sim, local, f.owner)),
            Kind::Building,
        ),
    }
}

fn organization_kind(sim: &World, r: usize) -> Kind {
    if sim.unpacking(r) {
        Kind::Building
    } else if sim.ranks_with_regiments(r) {
        Kind::Organization
    } else {
        Kind::Uncommanded
    }
}

/// What a click on `thing` selects: a city's building stands for its city.
pub fn picked(sim: &World, thing: Thing) -> Thing {
    match thing {
        Thing::Building(b) => sim.city_of(b).map_or(thing, Thing::Building),
        Thing::Organization(_) | Thing::Flare(_) => thing,
    }
}

/// Whether the player may give the selection orders: some of it is their
/// own to command, which takes them whatever's selected with it.
pub fn commanded(sim: &World, local: Option<u32>, selection: &Selection) -> bool {
    let Some(player) = local else {
        return false;
    };
    match *selection {
        Selection::Organizations(ref rs) => (rs.iter())
            .any(|&r| sim.organizations[r].owner == player && !sim.uncommanded_organization(r)),
        Selection::Building(b) => sim.buildings[b].owner == player && !sim.uncommanded(b),
        Selection::Nothing | Selection::Flare(_) => false,
    }
}

impl Selection {
    /// The `organizations` selected, or nothing where there are none.
    pub fn of(organizations: Vec<usize>) -> Self {
        match organizations.is_empty() {
            true => Selection::Nothing,
            false => Selection::Organizations(organizations),
        }
    }

    /// The organizations selected, if that's what is.
    pub fn organizations(&self) -> &[usize] {
        match self {
            Selection::Organizations(rs) => rs,
            _ => &[],
        }
    }

    /// The organizations that orders for them go to: those selected, or
    /// the HQ regiment standing unpacked as the building selected.
    pub fn ordered(&self, sim: &World) -> Vec<usize> {
        match *self {
            Selection::Organizations(ref rs) => rs.clone(),
            Selection::Building(b) => sim.hq_unpacked_as(b).into_iter().collect(),
            Selection::Nothing | Selection::Flare(_) => Vec::new(),
        }
    }

    /// The building selected, if that's what is.
    pub fn building(&self) -> Option<usize> {
        match *self {
            Selection::Building(b) => Some(b),
            _ => None,
        }
    }

    /// The flare selected, by its id, if that's what is.
    pub fn flare(&self) -> Option<u32> {
        match *self {
            Selection::Flare(id) => Some(id),
            _ => None,
        }
    }

    /// Keeps only the organizations selected that `keep` says to, leaving
    /// nothing selected once none are.
    pub fn retain_organizations(&mut self, keep: impl FnMut(&usize) -> bool) {
        if let Selection::Organizations(rs) = self {
            rs.retain(keep);
            if rs.is_empty() {
                *self = Selection::Nothing;
            }
        }
    }

    fn first(&self) -> Option<Thing> {
        match *self {
            Selection::Nothing => None,
            Selection::Organizations(ref rs) => rs.first().map(|&r| Thing::Organization(r)),
            Selection::Building(b) => Some(Thing::Building(b)),
            Selection::Flare(id) => Some(Thing::Flare(id)),
        }
    }

    fn holds(&self, thing: Thing) -> bool {
        match thing {
            Thing::Organization(r) => self.organizations().contains(&r),
            Thing::Building(b) => self.building() == Some(b),
            Thing::Flare(id) => self.flare() == Some(id),
        }
    }

    pub fn clear(&mut self) {
        *self = Selection::Nothing;
    }

    /// Selects `thing` alone.
    pub fn replace(&mut self, thing: Thing) {
        *self = match thing {
            Thing::Organization(r) => Selection::Organizations(vec![r]),
            Thing::Building(b) => Selection::Building(b),
            Thing::Flare(id) => Selection::Flare(id),
        };
    }

    /// Adds `thing` if it ranks with what's selected and there's room,
    /// selects it alone if it outranks it, and else leaves things be.
    pub fn add(&mut self, rank: impl Fn(Thing) -> Rank, thing: Thing) {
        let theirs = rank(thing);
        // One that starts to unpack while selected doesn't change what may
        // join it.
        let ours = self.first().map(|held| match (held, rank(held)) {
            (Thing::Organization(_), (standing, Kind::Building)) => (standing, Kind::Organization),
            (_, ranked) => ranked,
        });
        match ours {
            Some(ours) if ours > theirs => {}
            Some(ours) if ours == theirs => {
                let room = self.organizations().len() < MAX_SELECTED;
                if let (Selection::Organizations(rs), Thing::Organization(r)) = (&mut *self, thing)
                    && theirs.1.many()
                    && room
                    && !rs.contains(&r)
                {
                    rs.push(r);
                }
            }
            _ => self.replace(thing),
        }
    }

    /// Takes `thing` back out if it's selected, else adds it.
    pub fn toggle(&mut self, rank: impl Fn(Thing) -> Rank, thing: Thing) {
        match thing {
            Thing::Organization(r) if self.holds(thing) => self.retain_organizations(|&s| s != r),
            Thing::Building(_) | Thing::Flare(_) if self.holds(thing) => self.clear(),
            _ => self.add(rank, thing),
        }
    }

    /// Takes in what a dragged box covers, each with where it's drawn: only
    /// the highest-ranked of them, and while there's no room for all, those
    /// nearest `middle`.
    pub fn boxed(
        &mut self,
        rank: impl Fn(Thing) -> Rank,
        mut inside: Vec<(Thing, Vec2)>,
        middle: Vec2,
    ) {
        let Some(top) = inside.iter().map(|&(t, _)| rank(t)).max() else {
            return;
        };
        inside.retain(|&(t, _)| rank(t) == top && !self.holds(t));
        inside.sort_by(|a, b| a.1.distance(middle).total_cmp(&b.1.distance(middle)));
        for (thing, _) in inside {
            self.add(&rank, thing);
        }
    }

    /// Those of `things` that are selected.
    pub fn held_of(&self, mut things: Vec<Thing>) -> Vec<Thing> {
        things.retain(|&t| self.holds(t));
        things
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unpacked_hq_stands_for_its_regiment() {
        let mut w = crate::orders::testing::with_hq(1);
        assert!(Selection::Building(0).ordered(&w).is_empty());
        w.organizations[0].unpacked_into = Some(0);
        w.buildings[0].unpacked_from = Some(0);
        w.buildings[0].state = tgsim::State::Standing;
        assert_eq!(Selection::Building(0).ordered(&w), [0]);
        assert_eq!(Selection::Organizations(vec![1]).ordered(&w), [1]);
        assert!(Selection::Nothing.ordered(&w).is_empty());
    }

    #[test]
    fn a_held_box_would_take_only_the_highest_ranked_of_what_it_covers() {
        let covered = [
            Thing::Building(0),
            Thing::Organization(1),
            Thing::Organization(2),
        ];
        let inside = covered.map(|t| (t, Vec2::ZERO)).to_vec();
        let mut s = Selection::default();
        s.boxed(ranked, inside.clone(), Vec2::ZERO);
        assert_eq!(s.held_of(covered.to_vec()), covered[1..]);
        // What's selected already but outside the box isn't among them.
        let mut s = Selection::Organizations(vec![0]);
        s.boxed(ranked, inside, Vec2::ZERO);
        assert_eq!(s.held_of(covered.to_vec()), []);
    }

    #[test]
    fn a_crate_ranks_below_everything_and_takes_no_orders() {
        // `selection#uncommanded-things`
        let mut w = crate::orders::testing::with_hq(1);
        let crate_ = Thing::Building(0);
        let selected = Selection::Building(0);
        assert_eq!(rank(&w, Some(1), crate_).1, Kind::Building);
        assert!(commanded(&w, Some(1), &selected));
        w.buildings[0].uncommanded = true;
        assert_eq!(rank(&w, Some(1), crate_).1, Kind::Uncommanded);
        assert!(!commanded(&w, Some(1), &selected));
        // So does a company marked the same.
        let (company, selected) = (Thing::Organization(0), Selection::Organizations(vec![0]));
        let owner = Some(w.organizations[0].owner);
        assert!(commanded(&w, owner, &selected));
        w.organizations[0].uncommanded = true;
        assert_eq!(rank(&w, owner, company).1, Kind::Uncommanded);
        assert!(!commanded(&w, owner, &selected));
        // Another selected with it takes the orders.
        let r = w.organizations.len();
        let mut other = w.organizations[0].clone();
        other.uncommanded = false;
        w.organizations.push(other);
        assert!(commanded(&w, owner, &Selection::Organizations(vec![0, r])));
    }

    #[test]
    fn a_lone_truck_ranks_with_regiments_and_other_lone_units_below() {
        let kind = |w: &World, r| rank(w, None, Thing::Organization(r)).1;
        let with = |ranked: &[&str]| {
            let mut w = crate::orders::testing::with_hq_by(
                1,
                tgsim::Rules {
                    ranked_with_regiments: ranked.iter().map(|&t| t.into()).collect(),
                    ..Default::default()
                },
            );
            assert_eq!(kind(&w, 1), Kind::Organization);
            // Alone, it's a unit of its organization's own template.
            w.organizations[1].units.truncate(1);
            let u = w.organizations[1].units[0];
            w.units[u].template = "truck".into();
            w.organizations[1].template = "truck".into();
            assert!(w.lone(1));
            w
        };
        assert_eq!(kind(&with(&[]), 1), Kind::Uncommanded);
        let mut w = with(&["truck"]);
        assert_eq!(kind(&w, 1), Kind::Organization);
        // So it joins a regiment, and a regiment it.
        let of = |t| rank(&w, None, t);
        let mut s = Selection::default();
        s.add(of, Thing::Organization(1));
        s.add(of, Thing::Organization(0));
        assert_eq!(s.organizations(), [1, 0]);
        // At its spot and unpacking, it's one at a time.
        w.organizations[1].unpacked_into = Some(0);
        w.buildings[0].unpacking = Some((0.0, 1.0));
        assert_eq!(kind(&w, 1), Kind::Building);
        // Selected already, it still takes in regiments.
        let of = |t| rank(&w, None, t);
        let mut s = Selection::Organizations(vec![1]);
        s.add(of, Thing::Organization(0));
        assert_eq!(s.organizations(), [1, 0]);
    }

    /// Organization 0 is the player's, organizations 1 and 2 and building 0 an
    /// enemy's, building 1 an ally's; organizations 10 and up are the
    /// player's movers.
    fn ranked(thing: Thing) -> Rank {
        match thing {
            Thing::Organization(0) => (Standing::Own, Kind::Organization),
            Thing::Organization(10..) => (Standing::Own, Kind::Uncommanded),
            Thing::Organization(_) => (Standing::Enemy, Kind::Organization),
            Thing::Building(0) => (Standing::Enemy, Kind::Building),
            Thing::Building(_) => (Standing::Ally, Kind::Building),
            Thing::Flare(_) => (Standing::Own, Kind::Building),
        }
    }

    #[test]
    fn a_selection_holds_one_standing_and_kind() {
        let mut s = Selection::default();
        s.replace(Thing::Organization(1));
        s.add(ranked, Thing::Organization(2));
        assert_eq!(s.organizations(), [1, 2]);
        // An enemy's building ranks below its organizations.
        s.add(ranked, Thing::Building(0));
        assert_eq!(s, Selection::Organizations(vec![1, 2]));
        // One's own outranks them all, and nothing of others joins it.
        s.add(ranked, Thing::Organization(0));
        assert_eq!(s, Selection::Organizations(vec![0]));
        s.add(ranked, Thing::Organization(1));
        assert_eq!(s, Selection::Organizations(vec![0]));
        s.toggle(ranked, Thing::Organization(0));
        assert_eq!(s, Selection::Nothing);
        // Only one building at a time, and an enemy's outranks an ally's.
        s.add(ranked, Thing::Building(1));
        s.add(ranked, Thing::Building(0));
        assert_eq!(s, Selection::Building(0));
        s.add(ranked, Thing::Building(1));
        assert_eq!(s, Selection::Building(0));
    }

    #[test]
    fn a_flare_is_selected_alone_and_regiments_outrank_it() {
        let mut s = Selection::default();
        s.replace(Thing::Flare(7));
        assert_eq!(s, Selection::Flare(7));
        // Nothing joins it, not even another flare.
        s.add(ranked, Thing::Flare(8));
        assert_eq!(s, Selection::Flare(7));
        // The player's own regiment outranks it, and it doesn't join one.
        s.add(ranked, Thing::Organization(0));
        assert_eq!(s, Selection::Organizations(vec![0]));
        s.add(ranked, Thing::Flare(7));
        assert_eq!(s, Selection::Organizations(vec![0]));
        let inside = vec![
            (Thing::Flare(7), Vec2::ZERO),
            (Thing::Organization(0), Vec2::new(5.0, 0.0)),
        ];
        s.clear();
        s.boxed(ranked, inside, Vec2::ZERO);
        assert_eq!(s, Selection::Organizations(vec![0]));
    }

    #[test]
    fn movers_go_together_but_never_with_regiments() {
        let mut s = Selection::default();
        s.replace(Thing::Organization(10));
        s.add(ranked, Thing::Organization(11));
        assert_eq!(s.organizations(), [10, 11]);
        // A regiment outranks them, and they don't join it.
        s.add(ranked, Thing::Organization(0));
        assert_eq!(s, Selection::Organizations(vec![0]));
        s.add(ranked, Thing::Organization(10));
        assert_eq!(s, Selection::Organizations(vec![0]));
    }

    #[test]
    fn a_selection_takes_no_more_than_it_can_show() {
        let mut s = Selection::default();
        for r in 1..=MAX_SELECTED + 1 {
            s.add(ranked, Thing::Organization(r));
        }
        assert_eq!(s.organizations().len(), MAX_SELECTED);
    }

    #[test]
    fn a_box_takes_only_its_highest_ranked_things_nearest_first() {
        let mut s = Selection::default();
        let inside = vec![
            (Thing::Building(0), Vec2::ZERO),
            (Thing::Organization(2), Vec2::new(5.0, 0.0)),
            (Thing::Organization(1), Vec2::new(1.0, 0.0)),
        ];
        s.boxed(ranked, inside, Vec2::ZERO);
        assert_eq!(s, Selection::Organizations(vec![1, 2]));
    }
}
