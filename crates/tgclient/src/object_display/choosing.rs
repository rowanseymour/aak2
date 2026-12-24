//! Working out what the display shows: its mode for what's selected, and
//! what each part of that says.

use bevy::prelude::*;
use tgdata::{GUARDING, Id};
use tgsim::{Piece, Relation, Target, World};

use super::cards::{captain, lone};
use super::ledger::ours;
use super::parts::shows_stockpile;
use super::{
    Actor, Detail, Looks, MAX_SELECTED, MAX_SLOTS, Mode, Place, Recruiter, Showing, ShownAlone,
    Tint, owning,
};
use crate::{Local, Selection, Sim, banners};

/// The mode the selection calls for the display to show in.
fn wanted(
    sim: &World,
    hqs: &[tgsim::Hq],
    selection: &Selection,
    alone: Option<(usize, Target)>,
) -> Option<Mode> {
    let building = Actor::Building;
    let actor = match *selection {
        // A Division HQ's building, selected, shows on its own once asked.
        Selection::Building(b) if alone.is_some_and(|(_, of)| of == Target::Building(b)) => {
            return Some(Mode::SimpleActor(building(b)));
        }
        Selection::Building(b) => building(b),
        Selection::Nothing => return None,
        Selection::Flare(id) => return Some(Mode::SimpleActor(Actor::Flare(id))),
        Selection::Organizations(ref rs) => match (&rs[..], alone) {
            (&[r], Some((of, Target::Unit(u)))) if of == r => {
                return Some(Mode::SimpleActor(Actor::Unit(of, u)));
            }
            (&[r], _) => Actor::Organization(r),
            (rs, _) => {
                return Some(Mode::Group(rs.iter().take(MAX_SELECTED).copied().collect()));
            }
        },
    };
    let company = match actor {
        Actor::Organization(r) => !lone(sim, r) || hq(sim, hqs, &actor).is_some(),
        Actor::Building(..) => hq(sim, hqs, &actor).is_some(),
        Actor::Unit(..) | Actor::Flare(_) => false,
    };
    Some(match company {
        true => Mode::Company(actor),
        false => Mode::SimpleActor(actor),
    })
}

/// The HQ `actor` is, if it's one: a Division HQ's building, or its truck.
fn hq<'a>(sim: &World, hqs: &'a [tgsim::Hq], actor: &Actor) -> Option<&'a tgsim::Hq> {
    let id = match *actor {
        Actor::Building(b) => sim.hq_of(b)?,
        Actor::Organization(r) => sim.organizations[r].id,
        Actor::Unit(..) | Actor::Flare(_) => return None,
    };
    hqs.iter().find(|h| h.id == id)
}

/// The HQ the display shows, if it shows one.
fn shown_hq<'a>(sim: &World, hqs: &'a [tgsim::Hq], mode: &Mode) -> Option<&'a tgsim::Hq> {
    match mode {
        Mode::Company(actor) => hq(sim, hqs, actor),
        _ => None,
    }
}

/// The id that stands for the `n`th property of a formation, which the
/// data gives none: one no property of the data's own can have.
pub(super) fn formation_property(formation: &Id, n: usize) -> Id {
    Id::from(format!("{formation}/{n}"))
}

/// Whose properties show.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Holder {
    Piece(Piece),
    /// A unit shown on its own, by its index.
    Unit(usize),
}

/// Whose properties show: the organization selected alone, the one that
/// unpacked into the building, or else the building itself; or the unit
/// shown on its own.
fn holder(sim: &World, mode: &Mode) -> Option<Holder> {
    Some(match *mode.actor()? {
        Actor::Organization(r) => Holder::Piece(Piece::Organization(r)),
        Actor::Building(b) => building_holder(sim, b),
        Actor::Unit(_, u) => Holder::Unit(u),
        Actor::Flare(_) => return None,
    })
}

/// Whose properties show for building `b`: the organization that unpacked
/// into it, or else the building itself.
pub(super) fn building_holder(sim: &World, b: usize) -> Holder {
    let unpacked = (sim.organizations.iter()).position(|r| r.unpacked_into == Some(b));
    Holder::Piece(unpacked.map_or(Piece::Building(b), Piece::Organization))
}

/// The properties an organization or building holds that have an icon,
/// each with its tint: its template's own, its side's technologies, then
/// for an organization its formation's (or its broken formation's), its
/// terrain's, its activity's, its fight's and its entrenchment's, for a
/// building its siege's, then those it has for a time. Those in `shown`
/// come first, as they stand there, so that icons keep the order their
/// properties came in while their holder stays selected.
fn held(sim: &World, looks: &Looks, holder: Holder, shown: &[(Id, Tint)]) -> Vec<(Id, Tint)> {
    ordered(holding(sim, looks, holder), shown, |(p, _)| p)
}

/// What [`held`] gives before what's shown has its say: each property
/// once, at its first copy's place, with that copy's tint.
pub(super) fn holding(sim: &World, looks: &Looks, holder: Holder) -> Vec<(Id, Tint)> {
    // A thing is made with its template's properties last listed first,
    // so its own before those it inherits.
    let own = |template: &Id| {
        let kind = sim.rules().kinds.get(template);
        kind.into_iter()
            .flat_map(|k| k.properties.iter().rev())
            .cloned()
    };
    let side = match holder {
        Holder::Piece(on) => sim.technologies_on(on),
        Holder::Unit(u) => sim.unit_technologies(u),
    };
    let side = side.into_iter().map(|(p, source)| {
        let tint = match source {
            tgsim::Source::Building(_) => Tint::Support,
            _ => Tint::Side,
        };
        (p.clone(), tint)
    });
    // Research a building does for itself counts as its side's, so it's
    // tinted as a technology is.
    let timed = |held: &[tgsim::Held]| -> Vec<(Id, Tint)> {
        let tint = |p: &Id| match looks.technologies.contains_key(p) {
            true => Tint::Side,
            false => Tint::Plain,
        };
        (held.iter())
            .map(|h| (h.property.clone(), tint(&h.property)))
            .collect()
    };
    let plain = |p: Id| (p, Tint::Plain);
    let all: Vec<(Id, Tint)> = match holder {
        Holder::Piece(Piece::Organization(r)) => {
            let organization = &sim.organizations[r];
            // One that's unpacked stands in no formation, and guards nothing.
            let afield = organization.unpacked_into.is_none();
            let formation = (organization
                .formations
                .get(organization.current_formation()))
            .filter(|_| afield)
            .and_then(|f| looks.formations.get(&Id::from(f.id.as_str())));
            let broken = looks.broken.get(&organization.template);
            let formation: Vec<Id> = match (afield && organization.broken(), broken) {
                (true, Some(b)) => vec![b.clone()],
                (true, None) => Vec::new(),
                (false, _) => formation.into_iter().flatten().cloned().collect(),
            };
            let fight = sim.fight_state(r);
            // It does one thing at a time, so engaging stops its guarding.
            let guards = afield && organization.guarding() && fight != Some(tgdata::ENGAGED);
            let guarding = guards.then(|| Id::from(GUARDING));
            let mind = [sim.state(r), sim.spent_state(r)]
                .into_iter()
                .flatten()
                .map(Id::from);
            let entrenched = organization.entrenched.iter().flatten().cloned();
            let level = sim.level_property(r).cloned();
            (own(&organization.template).chain(level).map(plain))
                .chain(side)
                .chain(formation.into_iter().map(plain))
                .chain(organization.terrain_properties.iter().cloned().map(plain))
                .chain(guarding.map(plain))
                .chain(mind.map(plain))
                .chain(fight.map(Id::from).map(plain))
                .chain(entrenched.map(plain))
                .chain(timed(&organization.properties))
                .collect()
        }
        Holder::Piece(Piece::Building(b)) => {
            let building = &sim.buildings[b];
            let besieged = (looks.besieged.iter())
                .filter(|_| building.besieged.is_some())
                .filter(|p| sim.may_hold(Piece::Building(b), p))
                .cloned();
            (own(&building.template).map(plain))
                .chain(side)
                .chain(besieged.map(plain))
                .chain(timed(&building.properties))
                .collect()
        }
        Holder::Unit(u) => {
            let unit = &sim.units[u];
            let r = unit.organization;
            // It has what its organization hands down that fits it, with
            // the tint it has there.
            let kept = &sim.rules().kept_from_members;
            let handed = holding(sim, looks, Holder::Piece(Piece::Organization(r)))
                .into_iter()
                .filter(|(p, _)| !kept.contains(p) && sim.unit_may_hold(u, p));
            let engaged = sim.unit_engaged(u).then(|| Id::from(tgdata::ENGAGED));
            let stance = sim.stance_property(u).cloned();
            // An ability's by how its holder's side stands towards the
            // side that used it.
            let owner = sim.organizations[r].owner;
            let given = (unit.properties.iter()).map(|h| {
                let tint = match h.by.map(|by| sim.sides.relation(owner, by)) {
                    Some(Relation::Itself | Relation::Ally) => Tint::Friendly,
                    Some(Relation::Enemy) => Tint::Enemy,
                    _ => Tint::Neutral,
                };
                (h.property.clone(), tint)
            });
            (own(&unit.template).map(plain))
                .chain(side)
                .chain(handed)
                .chain(engaged.map(plain))
                .chain(stance.map(plain))
                .chain(given)
                .collect()
        }
    };
    let mut now: Vec<(Id, Tint)> = Vec::new();
    for (p, tint) in all {
        if looks.properties.contains_key(&p) && !now.iter().any(|(q, _)| *q == p) {
            now.push((p, tint));
        }
    }
    now
}

/// The properties held `now` as their icons show: those already `shown`
/// as they stand there, then the rest, each matched by its `key`. What a
/// match carries comes from `now`, so a technology whose tint changes, as
/// when one of the side's grants of it goes, keeps its place.
fn ordered<T, K: PartialEq>(mut now: Vec<T>, shown: &[T], key: impl Fn(&T) -> &K) -> Vec<T> {
    let mut out = Vec::with_capacity(now.len());
    for s in shown {
        if let Some(i) = now.iter().position(|p| key(p) == key(s)) {
            out.push(now.remove(i));
        }
    }
    out.extend(now);
    out
}

fn detail(
    sim: &World,
    hqs: &[tgsim::Hq],
    looks: &Looks,
    local: Option<u32>,
    mode: &Mode,
    shown: &[(Id, Tint)],
) -> Detail {
    let (recruiter, queued) = queue_shown(sim, local, mode);
    let slots: Vec<Place> = shown_hq(sim, hqs, mode).map_or(Vec::new(), |hq| {
        let attached = sim.attached(hq.id).map(Place::Organization);
        let places = (hq.places as usize).min(MAX_SLOTS);
        attached
            .chain(sim.bound_for(hq.id).map(Place::Flown))
            .chain((0..queued.len()).map(Place::Queued))
            .chain(std::iter::repeat(Place::Empty))
            .take(places)
            .collect()
    });
    let own: &[usize] = match mode {
        Mode::Group(rs) => rs,
        _ => match mode.actor() {
            Some(Actor::Organization(r)) => std::slice::from_ref(r),
            _ => &[],
        },
    };
    let attached = slots.iter().filter_map(|place| match place {
        Place::Organization(r) => Some(*r),
        _ => None,
    });
    let members = (own.iter()).flat_map(|&r| sim.organizations[r].units.iter().copied());
    let members = members.collect();
    // An HQ's building shows the banner of the organization it unpacked
    // from.
    let unpacked = match mode.actor() {
        Some(Actor::Building(b)) => sim.buildings[*b].unpacked_from,
        _ => None,
    };
    let flying = own.iter().copied().chain(unpacked).chain(attached);
    let wears = |r| banners::wears(sim, hqs, r).map(|hq| (hq, banners::badge_side(sim, hq)));
    let banners = flying.map(|r| (r, wears(r), sim.lacks_supply(r))).collect();
    let properties = holder(sim, mode).map_or(Vec::new(), |of| held(sim, looks, of, shown));
    let stockpile = match mode.actor() {
        Some(&Actor::Building(b)) => shows_stockpile(sim, b),
        _ => false,
    };
    let seen_as = match mode.actor() {
        Some(&Actor::Organization(r)) => Some(Target::Unit(captain(sim, looks, r))),
        Some(&Actor::Building(b)) => Some(Target::Building(b)),
        Some(&Actor::Unit(_, u)) => Some(Target::Unit(u)),
        Some(&Actor::Flare(_)) | None => None,
    };
    let owners = match mode.actor() {
        Some(&Actor::Building(b)) => vec![sim.buildings[b].owner],
        Some(&Actor::Unit(r, _)) => vec![sim.organizations[r].owner],
        _ => own.iter().map(|&r| sim.organizations[r].owner).collect(),
    };
    Detail {
        slots,
        banners,
        properties,
        members,
        stockpile,
        seen_as,
        owners,
        recruiter,
        queued,
    }
}

/// What has the queue `mode` shows, if anything, and the templates in
/// it, which only its owner's side and their allies see
/// ([object-display#description-gives-way-to-queue]).
///
/// [object-display#description-gives-way-to-queue]: ../../../docs/spec/object-display.toml
fn queue_shown(sim: &World, local: Option<u32>, mode: &Mode) -> (Option<Recruiter>, Vec<String>) {
    let recruiter = match mode.actor() {
        Some(&Actor::Building(b)) => Some(Recruiter::Building(b)),
        Some(&Actor::Organization(r)) => sim.recruiting_unit(r).map(Recruiter::Unit),
        _ => None,
    };
    let queued =
        (recruiter.filter(|of| ours(sim, local, of.owner(sim)))).map_or(Vec::new(), |of| {
            (of.queue(sim).iter())
                .map(|c| c.template().to_string())
                .collect()
        });
    (recruiter, queued)
}

/// Works out what the display should show, for either interface to draw.
#[allow(clippy::too_many_arguments)]
pub fn choose(
    selection: Res<Selection>,
    sim: Res<Sim>,
    local: Res<Local>,
    looks: Res<Looks>,
    mut alone: ResMut<ShownAlone>,
    mut showing: ResMut<Showing>,
) {
    let theirs = [
        selection.is_changed(),
        sim.is_changed(),
        local.is_changed(),
        looks.is_changed(),
    ];
    let ours = [alone.is_changed(), showing.is_changed()];
    if !theirs.contains(&true) && !ours.contains(&true) {
        return;
    }
    let hqs = sim.0.hqs();
    // Any change to the selection turns the display back, even to the
    // same organization again, as does the unit's death, or its swap for
    // the building it unpacks into or the truck it packs back into.
    if let Some((r, of)) = alone.0 {
        let in_it = owning(&sim.0, of) == Some(r);
        if selection.is_changed() || !in_it {
            alone.0 = None;
        }
    }
    let mode = wanted(&sim.0, &hqs, &selection, alone.0);
    let mode = mode.map(|m| {
        let shown = match &showing.now {
            Some((was, detail)) if holder(&sim.0, was) == holder(&sim.0, &m) => {
                detail.properties.as_slice()
            }
            _ => &[],
        };
        let detail = detail(&sim.0, &hqs, &looks, local.0, &m, shown);
        (m, detail)
    });
    // Who plays decides what owners are called.
    if showing.now == mode && !local.is_changed() {
        return;
    }
    let icons_only = !local.is_changed()
        && match (&showing.now, &mode) {
            (Some((a, was)), Some((b, now))) => {
                a == b
                    && was.slots == now.slots
                    && was.banners == now.banners
                    && was.stockpile == now.stockpile
                    && was.members == now.members
                    && was.seen_as == now.seen_as
                    && was.owners == now.owners
                    && was.queued == now.queued
            }
            _ => false,
        };
    *showing = Showing {
        now: mode,
        icons_only,
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object_display::Fill;
    use crate::object_display::refresh::measure;
    use crate::object_display::tests::unpacked_hq;

    #[test]
    fn a_unit_shows_on_its_own_only_while_its_organization_alone_is_selected() {
        let sim = crate::orders::testing::fresh();
        let u = sim.organizations[0].units[0];
        let shown = |selected: &[usize], alone| {
            let selection = Selection::of(selected.to_vec());
            wanted(&sim, &[], &selection, alone)
        };
        let alone = Some((0, Target::Unit(u)));
        assert_eq!(
            shown(&[0], alone),
            Some(Mode::SimpleActor(Actor::Unit(0, u)))
        );
        // Another organization's unit doesn't take its place.
        let other = sim.organizations[1].units[0];
        assert_eq!(
            shown(&[0], Some((1, Target::Unit(other)))),
            Some(Mode::Company(Actor::Organization(0)))
        );
        assert!(matches!(shown(&[0, 1], alone), Some(Mode::Group(_))));
    }

    #[test]
    fn a_flare_selected_shows_on_its_own_and_nothing_shows_nothing() {
        let sim = crate::orders::testing::fresh();
        assert_eq!(
            wanted(&sim, &[], &Selection::Flare(7), None),
            Some(Mode::SimpleActor(Actor::Flare(7)))
        );
        assert_eq!(wanted(&sim, &[], &Selection::Nothing, None), None);
    }

    #[test]
    fn a_division_hqs_building_shows_on_its_own_while_its_unpacked() {
        let mut sim = unpacked_hq();
        sim.organizations[0].unpacked_into = Some(0);
        assert_eq!(owning(&sim, Target::Building(0)), Some(0));
        let alone = Some((0, Target::Building(0)));
        assert!(matches!(
            wanted(&sim, &[], &Selection::Building(0), alone),
            Some(Mode::SimpleActor(Actor::Building(0)))
        ));
        // Packed back into its truck, it's the organization's no more.
        sim.organizations[0].unpacked_into = None;
        assert_eq!(owning(&sim, Target::Building(0)), None);
    }

    #[test]
    fn a_battleships_queue_shows_to_its_side_and_is_called_off_from_its_panel() {
        // `recruiting#battleship-queue`, `object-display#description-gives-way-to-queue`
        let mut rules = tgsim::Rules::default();
        (rules.recruit_lists).insert("ship".into(), vec!["marines".into()]);
        let mut sim = crate::orders::testing::fresh_by(rules);
        // Organization 0, player 1's, a lone ship.
        sim.organizations[0].template = "ship".into();
        let u = sim.organizations[0].units[0];
        sim.units[u].template = "ship".into();
        let selected = Selection::Organizations(vec![0]);
        let mode = wanted(&sim, &[], &selected, None).unwrap();
        assert!(matches!(mode, Mode::SimpleActor(Actor::Organization(0))));
        let of = Recruiter::Unit(u);
        assert_eq!(queue_shown(&sim, Some(1), &mode), (Some(of), Vec::new()));
        let research = tgdata::Research {
            technology: "marines".into(),
            grant: tgdata::Grant::Side,
            seconds: 4.0,
            cost: Default::default(),
            structures: Vec::new(),
            structures_any: false,
            properties: Vec::new(),
            properties_any: false,
        };
        let commission = tgsim::Commission {
            work: tgsim::Work::Research(research),
            seconds: 4.0,
            paid: 0.0,
            to: None,
            held: false,
            id: 7,
        };
        sim.yards.push(tgsim::Yard {
            unit: u,
            queue: [commission].into(),
            progress: 1.0,
            paused: None,
        });
        let marines = vec!["marines".to_string()];
        assert_eq!(queue_shown(&sim, Some(1), &mode), (Some(of), marines));
        assert_eq!(measure(&sim, Fill::Progress(of)), (25.0, 100.0));
        // Its enemy sees no queue, so its description stays.
        assert_eq!(queue_shown(&sim, Some(2), &mode), (Some(of), Vec::new()));
        assert!(matches!(
            of.cancel(&sim, 7),
            tgsim::Command::CancelFrom {
                organization: 0,
                commission: 7
            }
        ));
    }

    #[test]
    fn property_icons_keep_their_order_and_the_newest_come_last() {
        let ids = |of: &[&str]| -> Vec<Id> { of.iter().map(|&p| Id::from(p)).collect() };
        // What's shown stays as it stands, what's gone leaves, the rest follow.
        let now = ids(&["forest", "guarding", "supplied"]);
        let shown = ids(&["guarding", "city", "forest"]);
        assert_eq!(
            ordered(now, &shown, |p| p),
            ids(&["guarding", "forest", "supplied"])
        );
        let many = ids(&["a", "b", "c", "d", "e", "f", "g", "h"]);
        assert_eq!(ordered(many.clone(), &[], |p| p), many);
        let last = ordered(many.clone(), &many[7..], |p| p);
        assert_eq!(last.first(), many.last());
        // One whose tint changes stays where it was, in its new tint.
        let tinted = |of: &[(&str, Tint)]| -> Vec<(Id, Tint)> {
            of.iter().map(|&(p, t)| (Id::from(p), t)).collect()
        };
        let now = tinted(&[("tech", Tint::Side), ("guarding", Tint::Plain)]);
        let shown = tinted(&[("guarding", Tint::Plain), ("tech", Tint::Support)]);
        assert_eq!(
            ordered(now, &shown, |(p, _)| p),
            tinted(&[("guarding", Tint::Plain), ("tech", Tint::Side)])
        );
    }

    #[test]
    fn a_formations_properties_have_ids_of_their_own() {
        let column = Id::from("regiment_column");
        assert_ne!(formation_property(&column, 0), column);
        assert_ne!(
            formation_property(&column, 0),
            formation_property(&column, 1)
        );
    }
}
