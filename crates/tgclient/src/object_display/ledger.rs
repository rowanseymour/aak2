//! What things count for in their side's economy, as the display writes it.

use tgdata::Id;
use tgsim::{Ledger, Relation, World};

use super::Status;

/// Whether `owner` is the player's own side or an ally of it.
pub(super) fn ours(sim: &World, local: Option<u32>, owner: u32) -> bool {
    local.is_some_and(|p| {
        matches!(
            sim.sides.relation(p, owner),
            Relation::Itself | Relation::Ally
        )
    })
}

/// What the thing a status line is of counts for in its side's economy
/// now, which only the player's own side's and its allies' say.
pub(crate) fn counted(sim: &World, local: Option<u32>, status: Status) -> Option<Ledger> {
    let (owner, ledger) = match status {
        Status::Unit(_) => return None,
        Status::Building(b) | Status::Structure(b) => {
            let building = &sim.buildings[b];
            let ledger = match building.zone {
                Some(_) => sim.city_ledger(b),
                None => sim.building_ledger(b),
            };
            (building.owner, ledger)
        }
        Status::Organization(r) => {
            let organization = &sim.organizations[r];
            let ledger = match organization.unpacked_into {
                Some(b) => sim.building_ledger(b),
                None => sim.organization_ledger(r),
            };
            (organization.owner, ledger)
        }
    };
    ours(sim, local, owner).then_some(ledger)
}

/// The tooltip's economy rows, by title, for a thing that counts for `now`
/// and would in full for `full`: Production and Upkeep, each with what it
/// would be under it where that differs.
pub(super) fn economy_rows(
    now: &Ledger,
    full: &Ledger,
    resources: &[tgdata::ResourceKind],
) -> Vec<(&'static str, String)> {
    // Each resource's production less its upkeep, in resource order.
    let net = |l: &Ledger| -> Vec<f32> {
        (resources.iter())
            .map(|r| l.production.get(r.id.as_str()) - l.upkeep.get(r.id.as_str()))
            .collect()
    };
    let (now, full) = (net(now), net(full));
    let listed = |nets: &[f32], made: bool| {
        let each = resources.iter().zip(nets).filter_map(|(r, &n)| {
            let n = (n * 1000.0).round() / 1000.0;
            if n == 0.0 || (n > 0.0) != made {
                return None;
            }
            Some(match r.role == tgdata::ResourceRole::LimitedConsumed {
                true => format!("{} {}", n.abs().round(), r.name),
                false => format!("{n:+} {}", r.name),
            })
        });
        each.collect::<Vec<_>>().join(" ")
    };
    let sides = [
        (
            true,
            "ui_tooltip_item_title_production",
            "ui_tooltip_item_title_production_potential",
        ),
        (
            false,
            "ui_tooltip_item_title_upkeep",
            "ui_tooltip_item_title_upkeep_potential",
        ),
    ];
    let mut rows = Vec::new();
    for (made, title, maximum) in sides {
        let (said, most) = (listed(&now, made), listed(&full, made));
        if !said.is_empty() || said != most {
            rows.push((title, said.clone()));
        }
        if said != most {
            rows.push((maximum, most));
        }
    }
    rows
}

/// The economy line's figures for the thing a status line is of: none
/// for what [`counted`] doesn't say.
pub(crate) fn economy_line(sim: &World, local: Option<u32>, status: Status) -> Vec<(Id, String)> {
    let resources = &sim.rules().economy.resources;
    counted(sim, local, status).map_or_else(Vec::new, |l| economy(&l, resources))
}

/// What a thing counts for in its side's economy, as the display's line
/// has it, by resource in the order `resources` are defined: of each what
/// it earns less what it takes to keep, signed, but for a limited
/// resource taken up, which is bare. Nothing for what comes to nothing.
pub(crate) fn economy(ledger: &Ledger, resources: &[tgdata::ResourceKind]) -> Vec<(Id, String)> {
    let entries = resources.iter().filter_map(|r| {
        let kind = r.id.as_str();
        let net = ledger.production.get(kind) - ledger.upkeep.get(kind);
        // To few enough figures that sums' rounding doesn't show.
        let (net, figure) = match r.role == tgdata::ResourceRole::LimitedConsumed {
            true => (net.abs().round(), format!("{}", net.abs().round())),
            false => {
                let net = (net * 1000.0).round() / 1000.0;
                (net, format!("{net:+}"))
            }
        };
        (net != 0.0).then(|| (r.id.clone(), figure))
    });
    entries.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_economy_line_signs_all_but_the_limits_taken_up() {
        // AA's, in its order: a limit made room in before one taken up.
        use tgdata::ResourceKind as R;
        let resources = [
            R::stockpiled("money"),
            R::upkeep("ammo", Default::default()),
            R::upkeep("oil", Default::default()),
            R::upkeep("unit_limit_provided", Default::default()),
            R::limited("unit_limit_consumed", "unit_limit_provided"),
            R::upkeep("building_limit_provided", Default::default()),
            R::limited("building_limit_consumed", "building_limit_provided"),
        ];
        let ledger = |earned: &[(&str, f32)], kept: &[(&str, f32)]| {
            let mut ledger = Ledger::default();
            earned
                .iter()
                .for_each(|&(k, a)| ledger.production.set(k, a));
            kept.iter().for_each(|&(k, a)| ledger.upkeep.set(k, a));
            ledger
        };
        let line = |ledger: Ledger| -> Vec<String> {
            let line = economy(&ledger, &resources).into_iter();
            line.map(|(kind, figure)| format!("{kind} {figure}"))
                .collect()
        };
        // An HQ's truck: what it earns, the organizations it makes room for,
        // and the building it counts as.
        let truck = ledger(
            &[("money", 12.0), ("ammo", 5.0), ("unit_limit_provided", 6.0)],
            &[("building_limit_consumed", 1.0)],
        );
        assert_eq!(
            line(truck),
            [
                "money +12",
                "ammo +5",
                "unit_limit_provided +6",
                "building_limit_consumed 1"
            ]
        );
        // An organization: what it takes to keep, and the one it counts as.
        let tanks = ledger(
            &[("ammo", 2.5)],
            &[("ammo", 22.5), ("oil", 20.0), ("unit_limit_consumed", 1.0)],
        );
        assert_eq!(
            line(tanks),
            ["ammo -20", "oil -20", "unit_limit_consumed 1"]
        );
        // One that both makes room and takes it up says each.
        let both = ledger(
            &[("unit_limit_provided", 3.0)],
            &[("unit_limit_consumed", 1.0)],
        );
        assert_eq!(
            line(both),
            ["unit_limit_provided +3", "unit_limit_consumed 1"]
        );
        // What sums leave over doesn't show, nor a limit barely taken up.
        let residue = ledger(
            &[("money", 0.1 + 0.2), ("ammo", 12.000001)],
            &[("money", 0.3), ("unit_limit_consumed", 0.4)],
        );
        assert_eq!(line(residue), ["ammo +12"]);
        assert!(line(Ledger::default()).is_empty());
    }

    #[test]
    fn a_tooltip_gives_the_maximum_under_what_counts_for_less() {
        use tgdata::ResourceKind as R;
        let resources = [
            R::upkeep("oil", Default::default()),
            R::limited("building_limit_consumed", "building_limit_provided"),
        ];
        let ledger = |oil: f32| {
            let mut ledger = Ledger::default();
            ledger.production.set("oil", oil);
            ledger.upkeep.set("building_limit_consumed", 1.0);
            ledger
        };
        let rows = |now: f32, full: f32| -> Vec<String> {
            let rows = economy_rows(&ledger(now), &ledger(full), &resources).into_iter();
            rows.map(|(title, said)| format!("{title}: {said}"))
                .collect()
        };
        // A relay cut off from supply earns only what its truck would.
        assert_eq!(
            rows(10.0, 20.0),
            [
                "ui_tooltip_item_title_production: +10 oil",
                "ui_tooltip_item_title_production_potential: +20 oil",
                "ui_tooltip_item_title_upkeep: 1 building_limit_consumed",
            ]
        );
        // One that earns nothing still says so, over what it would.
        assert_eq!(
            rows(0.0, 20.0)[..2],
            [
                "ui_tooltip_item_title_production: ",
                "ui_tooltip_item_title_production_potential: +20 oil",
            ]
        );
        // In full, no Maximum.
        assert_eq!(rows(20.0, 20.0).len(), 2);
    }
}
