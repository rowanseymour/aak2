//! How organizations' units stand on cards: which leads, which go
//! together, and where each goes.

use bevy::prelude::*;
use tgdata::Id;
use tgsim::World;

use super::Looks;

/// The group display's cards' organizations, left to right: each that
/// joins the selection goes first, pushing the rest along.
pub(crate) fn newest_first(rs: &[usize]) -> impl Iterator<Item = usize> + '_ {
    rs.iter().rev().copied()
}

/// Whether an organization is a unit on its own, such as a truck.
pub(crate) fn lone(sim: &World, r: usize) -> bool {
    let organization = &sim.organizations[r];
    matches!(&organization.units[..], [u] if sim.units[*u].template == organization.template)
}

/// An organization's captain, whose portrait stands for it: the unit in its
/// primary slot, else its leader.
pub(crate) fn captain(sim: &World, looks: &Looks, r: usize) -> usize {
    in_primary(sim, looks, r).unwrap_or_else(|| leader(sim, r))
}

/// The member of the organization at `r` in its primary position, if it
/// has one and he can be found.
fn in_primary(sim: &World, looks: &Looks, r: usize) -> Option<usize> {
    let organization = &sim.organizations[r];
    let primary = looks.primaries.get(&organization.template);
    let place = primary_member(looks, organization);
    let template = |u: usize| &sim.units[u].template;
    primary_unit(
        &organization.units,
        place,
        primary.and_then(Option::as_ref),
        template,
    )
}

/// Which of `units` holds the primary position: the one at `place`, where
/// that's known, else the first of the `primary` slot's template, whatever
/// it's called.
fn primary_unit<'a>(
    units: &[usize],
    place: Option<usize>,
    primary: Option<&Id>,
    template: impl Fn(usize) -> &'a Id,
) -> Option<usize> {
    if let Some(p) = place {
        return units.get(p).copied();
    }
    let primary = primary?;
    units.iter().copied().find(|&u| template(u) == primary)
}

/// The organization at `r`'s units that have cards, among its first nine
/// positions: all but the one in its primary position, who has the
/// portrait, grouped by their slots' property, the groups in the order
/// the layout first has them.
pub(crate) fn card_groups(sim: &World, looks: &Looks, r: usize) -> Vec<Vec<usize>> {
    let organization = &sim.organizations[r];
    let units = &organization.units[..organization.units.len().min(MOST_SMALL_BARS)];
    let kinds = looks.kinds.get(&organization.template);
    let kinds = kinds.map(|k| &k[..k.len().min(MOST_SMALL_BARS)]);
    grouped(units, kinds, in_primary(sim, looks, r))
}

/// `units` but `without`, grouped by their `kinds`, given in the same
/// order; all in one group where the kinds don't account for them.
fn grouped(units: &[usize], kinds: Option<&[Id]>, without: Option<usize>) -> Vec<Vec<usize>> {
    let kinds = kinds.filter(|k| k.len() == units.len());
    let mut groups: Vec<(Option<&Id>, Vec<usize>)> = Vec::new();
    for (n, &u) in units.iter().enumerate() {
        if without == Some(u) {
            continue;
        }
        let kind = kinds.map(|k| &k[n]);
        match groups.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, group)) => group.push(u),
            None => groups.push((kind, vec![u])),
        }
    }
    groups.into_iter().map(|(_, g)| g).collect()
}

/// Where each card of `groups` goes from the corner of the space they
/// share, `size` big: each group a block as many cards high as fit,
/// filled across then down, `gap` apart, and the blocks side by side
/// `separation` further apart. Blocks too wide for it all go in one,
/// wrapping across.
pub(crate) fn card_places(
    groups: &[Vec<usize>],
    card: Vec2,
    gap: Vec2,
    separation: f32,
    size: Vec2,
) -> Vec<(usize, Vec2)> {
    let step = card + gap;
    let rows = (((size.y + gap.y) / step.y).floor() as usize).max(1);
    let fits = (((size.x + gap.x) / step.x).floor() as usize).max(1);
    let blocks: Vec<usize> = groups.iter().map(|g| g.len().div_ceil(rows)).collect();
    let wide = blocks
        .iter()
        .map(|&a| a as f32 * step.x + separation)
        .sum::<f32>();
    let all;
    let (groups, blocks) = match wide - gap.x - separation <= size.x {
        true => (groups, blocks),
        false => {
            all = [groups.concat()];
            (&all[..], vec![fits])
        }
    };
    let mut left = 0.0;
    let mut places = Vec::new();
    for (group, across) in groups.iter().zip(blocks) {
        for (n, &u) in group.iter().enumerate() {
            let (column, row) = (n % across, n / across);
            places.push((
                u,
                Vec2::new(left + column as f32 * step.x, row as f32 * step.y),
            ));
        }
        left += across as f32 * step.x + separation;
    }
    places
}

/// The unit template that stands for an organization made as `component`
/// says: that of its first locked slot with one, else its primary slot's,
/// else its first slot's with one.
pub(super) fn standing_for(
    layout: &tgdata::Layout,
    component: &tgdata::OrganizationComponent,
) -> Option<Id> {
    let filled = |i: usize| component.slots.get(i).cloned().flatten();
    let locked = (0..component.slots.len()).filter(|&i| layout.locked.get(i) == Some(&true));
    (locked.filter_map(filled).next())
        .or_else(|| layout.primary.and_then(filled))
        .or_else(|| component.slots.iter().flatten().next().cloned())
}

/// Which member, in member order, of a whole organization made as
/// `component` says holds `layout`'s primary position: the last of its
/// primary slot's, after those of the filled slots before it.
pub(super) fn primary_member_of(
    layout: &tgdata::Layout,
    component: &tgdata::OrganizationComponent,
) -> Option<usize> {
    let (primary, start) = (layout.primary?, layout.formations.get(layout.default)?);
    component.slots.get(primary)?.as_ref()?;
    let count = |i: usize| start.slots.get(i).map_or(1, Vec::len);
    let through = (component.slots.iter().enumerate().take(primary + 1))
        .filter(|(_, e)| e.is_some())
        .map(|(i, _)| count(i));
    through.sum::<usize>().checked_sub(1)
}

/// Every position of `layout`, in order, with the unit template
/// `component` names for it, and which is the primary one: the last of
/// the primary slot's.
pub(super) fn positions_of(
    layout: &tgdata::Layout,
    component: &tgdata::OrganizationComponent,
) -> Option<(Vec<Option<Id>>, Option<usize>)> {
    let start = layout.formations.get(layout.default)?;
    let mut positions = Vec::new();
    let mut primary = None;
    for (i, slot) in start.slots.iter().enumerate() {
        let template = component.slots.get(i).cloned().flatten();
        positions.extend(std::iter::repeat_n(template, slot.len()));
        if layout.primary == Some(i) {
            primary = positions.len().checked_sub(1);
        }
    }
    Some((positions, primary))
}

/// Which of `organization`'s members holds its primary position, where
/// its members can be told apart by position.
fn primary_member(looks: &Looks, organization: &tgsim::Organization) -> Option<usize> {
    let kinds = looks.kinds.get(&organization.template)?;
    let p = *looks.primary_members.get(&organization.template)?;
    (kinds.len() == organization.units.len()).then_some(p)
}

/// The small bars on the organization at `r`'s card in the group display,
/// in order: one for each of its first nine positions that its template
/// names a unit for, but the primary one, whose unit has the wide bar.
/// Each has the unit standing in that position, or none while it's empty.
pub(crate) fn small_bars(sim: &World, looks: &Looks, r: usize) -> Vec<Option<usize>> {
    let organization = &sim.organizations[r];
    let wide = in_primary(sim, looks, r);
    let Some((positions, primary)) = looks.positions.get(&organization.template) else {
        // Without its layout, a bar for each of its units but the one in
        // its primary position.
        let units = organization.units.iter().copied().take(MOST_SMALL_BARS);
        return units.filter(|&u| Some(u) != wide).map(Some).collect();
    };
    // The one in the primary position has the wide bar, whatever his
    // template.
    let mut open = positions.clone();
    if let Some(p) = *primary {
        open[p] = None;
    }
    let units = (organization.units.iter())
        .filter(|&&u| primary.is_none() || Some(u) != wide)
        .map(|&u| (u, &sim.units[u].template));
    small(positions, &standing(&open, units), *primary)
}

/// Which of `units`, each with its template, stands in each of
/// `positions`: the first not yet placed of the position's template, then
/// any left over in the positions still empty, as one whose template has
/// since changed.
fn standing<'a>(
    positions: &[Option<Id>],
    units: impl Iterator<Item = (usize, &'a Id)>,
) -> Vec<Option<usize>> {
    let mut left: Vec<_> = units.collect();
    let mut held: Vec<Option<usize>> = (positions.iter())
        .map(|template| {
            let at = left
                .iter()
                .position(|(_, t)| Some(*t) == template.as_ref())?;
            Some(left.remove(at).0)
        })
        .collect();
    let mut left = left.into_iter();
    for (place, template) in held.iter_mut().zip(positions) {
        if place.is_none() && template.is_some() {
            *place = left.next().map(|(u, _)| u);
        }
    }
    held
}

/// Who `held` has in each of the first [`MOST_SMALL_BARS`] of
/// `positions`, but `primary` and any with no unit template.
fn small(
    positions: &[Option<Id>],
    held: &[Option<usize>],
    primary: Option<usize>,
) -> Vec<Option<usize>> {
    (positions.iter().zip(held).take(MOST_SMALL_BARS).enumerate())
        .filter(|&(i, (template, _))| template.is_some() && Some(i) != primary)
        .map(|(_, (_, &u))| u)
        .collect()
}

/// How many of an organization's positions the group display's card
/// looks at for its small bars.
const MOST_SMALL_BARS: usize = 9;

/// The unit leading an organization, else its first unit.
fn leader(sim: &World, r: usize) -> usize {
    let organization = &sim.organizations[r];
    (organization.leader_unit()).unwrap_or(organization.units[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_card_has_a_block_of_its_own() {
        let groups = [(0..6).collect(), vec![6, 7]];
        let (card, gap) = (Vec2::new(42.0, 47.0), Vec2::splat(2.0));
        let places = card_places(&groups, card, gap, 5.0, Vec2::new(203.0, 101.0));
        let at = |u: usize| places.iter().find(|p| p.0 == u).unwrap().1;
        // Three across and two down, then the other two in a column.
        assert_eq!(at(2), Vec2::new(88.0, 0.0));
        assert_eq!(at(3), Vec2::new(0.0, 49.0));
        assert_eq!(at(6), Vec2::new(137.0, 0.0));
        assert_eq!(at(7), Vec2::new(137.0, 49.0));
    }

    #[test]
    fn too_many_cards_for_blocks_wrap_across_in_one() {
        let groups = [(0..8).collect(), vec![8, 9]];
        // Wider than the space, as one group of ten would be too.
        let (card, gap) = (Vec2::new(42.0, 47.0), Vec2::splat(2.0));
        let places = card_places(&groups, card, gap, 5.0, Vec2::new(203.0, 101.0));
        let at = |u: usize| places.iter().find(|p| p.0 == u).unwrap().1;
        assert_eq!(at(3), Vec2::new(132.0, 0.0));
        assert_eq!(at(4), Vec2::new(0.0, 49.0));
        assert!(places.iter().all(|(_, p)| p.x + card.x <= 203.0));
    }

    #[test]
    fn the_primary_position_is_found_by_place_else_by_its_template() {
        let templates = [Id::from("tank"), Id::from("tank"), Id::from("commander")];
        let template = |u: usize| &templates[u - 5];
        let units = [5, 6, 7];
        let commander = Id::from("commander");
        assert_eq!(primary_unit(&units, Some(2), None, template), Some(7));
        // Not named `..._co`, yet the primary slot's template.
        assert_eq!(
            primary_unit(&units, None, Some(&commander), template),
            Some(7)
        );
        // Missing, so no one else stands in for him.
        assert_eq!(
            primary_unit(&units[..2], None, Some(&commander), template),
            None
        );
        assert_eq!(primary_unit(&units, None, None, template), None);
    }

    #[test]
    fn cards_are_grouped_by_slot_unless_the_slots_dont_fit() {
        let (front, support) = (Id::from("front"), Id::from("support"));
        let kinds = [
            front.clone(),
            support.clone(),
            front.clone(),
            Id::from("captain"),
        ];
        assert_eq!(
            grouped(&[5, 6, 7, 8], Some(&kinds), Some(8)),
            [vec![5, 7], vec![6]]
        );
        // One lost, so the slots no longer say which is which.
        assert_eq!(grouped(&[5, 6, 7], Some(&kinds), None), [vec![5, 6, 7]]);
    }

    #[test]
    fn the_primary_member_is_the_last_of_its_slot_after_the_filled_ones() {
        let positions = |n: usize| vec![[0.0, 0.0]; n];
        let layout = tgdata::Layout {
            formations: vec![tgdata::Formation {
                id: Id::from("line"),
                slots: vec![positions(3), positions(1), positions(2)],
                aggressive: false,
                organized: true,
                herding: false,
                effect: Default::default(),
                types: Vec::new(),
            }],
            default: 0,
            combat: None,
            retreat: None,
            primary: Some(2),
            locked: Vec::new(),
            kinds: Vec::new(),
            broken: Default::default(),
            broken_types: Vec::new(),
        };
        let component = |slots: [Option<&str>; 3]| tgdata::OrganizationComponent {
            layout: Id::from("squad"),
            slots: slots.map(|s| s.map(Id::from)).to_vec(),
        };
        let whole = component([Some("rifle"), Some("rifle"), Some("captain")]);
        assert_eq!(primary_member_of(&layout, &whole), Some(5));
        // An empty slot before it has no members.
        let short = component([Some("rifle"), None, Some("captain")]);
        assert_eq!(primary_member_of(&layout, &short), Some(4));
        let leaderless = component([Some("rifle"), Some("rifle"), None]);
        assert_eq!(primary_member_of(&layout, &leaderless), None);
    }

    #[test]
    fn a_regiment_is_stood_for_by_its_first_locked_slot_else_its_leader() {
        let layout = |locked: Vec<bool>| tgdata::Layout {
            formations: Vec::new(),
            default: 0,
            combat: None,
            retreat: None,
            primary: Some(2),
            locked,
            kinds: Vec::new(),
            broken: Default::default(),
            broken_types: Vec::new(),
        };
        let component = |slots: [Option<&str>; 3]| tgdata::OrganizationComponent {
            layout: Id::from("squad"),
            slots: slots.map(|s| s.map(Id::from)).to_vec(),
        };
        let whole = component([Some("rifle"), Some("mortar"), Some("captain")]);
        let locked = layout(vec![false, true, true]);
        assert_eq!(standing_for(&locked, &whole), Some(Id::from("mortar")));
        // A locked slot with no unit type is passed over.
        let gapped = component([Some("rifle"), None, Some("captain")]);
        assert_eq!(standing_for(&locked, &gapped), Some(Id::from("captain")));
        let unlocked = layout(vec![false; 3]);
        assert_eq!(standing_for(&unlocked, &whole), Some(Id::from("captain")));
        // Without a leader either, the first slot with a unit type.
        let leaderless = component([None, Some("mortar"), None]);
        assert_eq!(
            standing_for(&unlocked, &leaderless),
            Some(Id::from("mortar"))
        );
    }

    #[test]
    fn an_organization_is_led_by_its_leader_whatever_its_template() {
        let mut sim = crate::orders::testing::fresh();
        let mut officer = sim.units[sim.organizations[0].units[0]].clone();
        officer.template = Id::from("lieutenant");
        sim.organizations[0].units.push(sim.units.len());
        sim.units.push(officer);
        assert_eq!(leader(&sim, 0), sim.organizations[0].units[0]);
        sim.organizations[0].leader = Some(1);
        assert_eq!(leader(&sim, 0), sim.organizations[0].units[1]);
    }

    #[test]
    fn small_bars_are_the_first_nine_positions_but_the_primary() {
        let named = |slots: [(Option<&str>, usize); 6]| -> Vec<Option<Id>> {
            (slots.into_iter())
                .flat_map(|(t, n)| std::iter::repeat_n(t.map(Id::from), n))
                .collect()
        };
        // AA's infantry: eight soldiers, then the captain, all named.
        let infantry = named([
            (Some("rifle"), 3),
            (Some("mg"), 1),
            (Some("mortar"), 1),
            (Some("at"), 1),
            (Some("sniper"), 2),
            (Some("captain"), 1),
        ]);
        let held: Vec<_> = (10..19).map(Some).collect();
        let bars = small(&infantry, &held, Some(8));
        assert_eq!(bars, (10..18).map(Some).collect::<Vec<_>>());
        // Its recon regiment names no unit for three slots.
        let recon = named([
            (Some("rifle"), 3),
            (None, 1),
            (Some("mortar"), 1),
            (None, 1),
            (None, 2),
            (Some("captain"), 1),
        ]);
        assert_eq!(small(&recon, &held, Some(8)).len(), 4);
        // The primary one first, as a tank regiment's lead tank.
        let tanks = vec![Some(Id::from("tank")); 4];
        let held = [Some(4), Some(5), Some(6), Some(7)];
        assert_eq!(small(&tanks, &held, Some(0)), [Some(5), Some(6), Some(7)]);
        // No primary position: one each, nine at most.
        let herd = vec![Some(Id::from("cow")); 10];
        assert_eq!(small(&herd, &[None; 10], None).len(), 9);
    }

    #[test]
    fn units_stand_in_the_positions_of_their_templates() {
        let (rifle, captain) = (Id::from("rifle"), Id::from("captain"));
        let positions = [
            Some(rifle.clone()),
            Some(rifle.clone()),
            None,
            Some(captain.clone()),
        ];
        // An organization that's arrived as its captain and one rifleman.
        let units = [(7, &captain), (8, &rifle)];
        let held = standing(&positions, units.into_iter());
        assert_eq!(held, [Some(8), None, None, Some(7)]);
        // One whose template no position names takes the first empty one.
        let other = Id::from("other");
        let units = [(7, &captain), (9, &other)];
        let held = standing(&positions, units.into_iter());
        assert_eq!(held, [Some(9), None, None, Some(7)]);
    }
}
