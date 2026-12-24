//! The tooltips of the things the display shows.

use bevy::prelude::*;
use tgdata::Id;
use tgsim::{Pause, Piece, World};

use super::cards::lone;
use super::choosing::{Holder, building_holder, holding};
use super::ledger::{counted, economy_rows, ours};
use super::names::template_name;
use super::refresh::measure;
use super::{Fill, Looks, Recruiter, Says, Status, Tint};
use crate::ui;
use crate::{Drawn, Leaders};

/// A weapon's tooltip: its name, its damage now as `figure`, the game's
/// words for its rate and area, and what kind of weapon it is.
pub(super) fn weapon_tip(looks: &Looks, weapon: &tgdata::Weapon, figure: String) -> Vec<String> {
    let shown = &weapon.shown;
    let row = |key: &str, value: &Option<String>| {
        value.as_ref().map(|v| format!("{} {v}", looks.said(key)))
    };
    // The glyph for its damage's type has nowhere to go in a tooltip.
    let damage = looks.said("ability_effect_desc_main_damage_glyph_long|cf");
    let damage = (!figure.is_empty()).then(|| damage.replace("%lc", "").replacen("%g", &figure, 1));
    let kinds = [
        (weapon.bombard, "ui_tooltip_bombard"),
        (weapon.vorpal, "ui_tooltip_vorpal"),
    ];
    let mut lines = vec![shown.name.clone(), damage];
    lines.push(row("ui_tooltip_item_title_recharge_rate", &shown.rate));
    lines.push(row("ui_tooltip_item_title_area", &shown.area));
    lines.extend(
        kinds
            .iter()
            .filter(|(is, _)| *is)
            .map(|(_, key)| Some(looks.said(key))),
    );
    lines
        .into_iter()
        .flatten()
        .filter(|l| !l.is_empty())
        .collect()
}

/// What the tooltips of the display's things read.
pub(super) struct Teller<'a> {
    pub(super) sim: &'a World,
    pub(super) looks: &'a Looks,
    pub(super) drawn: &'a Drawn,
    pub(super) leaders: &'a Leaders,
    pub(super) local: Option<u32>,
    pub(super) fog: Option<&'a crate::fog::Fog>,
}

impl Teller<'_> {
    /// The lines of a thing's tooltip, in the game's order: its template's
    /// name and health, then, for one the player sees now, its stockpile,
    /// efficiency and morale, experience, speed, cargo, economy and lists;
    /// then its faction, and its template's description. An organization
    /// has no health of its own to give.
    pub(super) fn tip(&self, says: Says) -> Vec<String> {
        match says {
            Says::Unit(u) => self.unit_tip(u),
            Says::Building(b) => self.building_tip(b),
            Says::Organization(r) => self.organization_tip(r),
            Says::Flare(id) => self.flare_tip(id),
            Says::Delivery(d) => self.delivery_tip(d),
            Says::Queued { of, place, held } => self.queued_tip(of, place, held),
        }
    }

    /// A unit's tooltip.
    fn unit_tip(&self, u: usize) -> Vec<String> {
        let sim = self.sim;
        let unit = &sim.units[u];
        let r = unit.organization;
        let mut lines = vec![self.name(&unit.template)];
        if let Some(plain) = unit.fighter.as_ref().map(|f| f.health) {
            let (now, full) = measure(sim, Fill::Unit(u));
            lines.push(self.health(now, full, plain));
        }
        // One that's dead says only what its template would.
        if !unit.alive() {
            lines.extend(self.speed(unit.speed_max, unit.speed_max));
            lines.extend(self.given(&unit.template));
        } else if self.fog.is_none_or(|f| f.lifted || f.shows_unit(u)) {
            // Its regiment's, as units keep none of their own.
            lines.extend(self.experience(r));
            lines.extend(self.speed(sim.unit_speed(u), unit.speed_max));
            lines.extend(self.economy(Status::Organization(r)));
            lines.extend(self.given(&unit.template));
            lines.extend(self.properties(Holder::Unit(u)));
        }
        if unit.alive() {
            lines.extend(self.faction(&unit.template, sim.organizations[r].owner));
        }
        // A regiment's unit has no description; a lone one's is its own.
        if lone(sim, r) {
            lines.extend(self.described(&unit.template));
        }
        lines
    }

    /// A building's tooltip.
    fn building_tip(&self, b: usize) -> Vec<String> {
        let sim = self.sim;
        let building = &sim.buildings[b];
        let remembered = self.fog.and_then(|f| f.remembered_health(b));
        let (now, full) = remembered.unwrap_or_else(|| measure(sim, Fill::Building(b)));
        let mut lines = vec![
            self.name(&building.template),
            self.health(now, full, building.fighter.health),
        ];
        let seen = self
            .fog
            .is_none_or(|f| f.building(b) == crate::fog::Look::Shown);
        if seen {
            if sim.supply_of(b).is_some_and(|s| s.relay) {
                let (now, full) = measure(sim, Fill::Stockpile(b));
                let stockpile = format!("{now:.0}/{full:.0}");
                lines.push(self.row("ui_tooltip_item_title_supply_stockpile", stockpile));
            }
            lines.extend(self.economy(Status::Building(b)));
            lines.extend(self.recruits(b));
            let upgrades = self.looks.upgrades.get(&building.template);
            let upgrades = upgrades.into_iter().flatten().rev();
            lines.extend(self.list("ui_tooltip_item_title_upgrades", upgrades));
            lines.extend(self.researches(b));
            lines.extend(self.given(&building.template));
            lines.extend(self.properties(building_holder(sim, b)));
        }
        lines.extend(self.faction(&building.template, building.owner));
        lines.extend(self.described(&building.template));
        lines
    }

    /// An organization's tooltip.
    fn organization_tip(&self, r: usize) -> Vec<String> {
        let (sim, looks) = (self.sim, self.looks);
        let organization = &sim.organizations[r];
        let mut lines = vec![self.name(&organization.template)];
        // What it's like now is told only of one in sight.
        if self.sees(r) {
            let percent = (100.0 * organization.efficiency).round() as i32;
            let efficiency = match looks.said("ui_tooltip_attack_efficiency|d") {
                said if said.is_empty() => format!("{percent}%"),
                said => crate::messages::filled(&said, &[percent.to_string()]),
            };
            lines.push(self.row("ui_tooltip_item_title_attack_efficiency", efficiency));
            if organization.morale_max > 0.0 {
                let morale = format!("{:.0}/{:.0}", organization.morale, organization.morale_max);
                lines.push(self.row("ui_tooltip_item_title_morale", morale));
            }
            lines.extend(self.experience(r));
            if organization.unpacked_into.is_none() {
                let plain = (organization.units.iter())
                    .map(|&u| sim.units[u].speed_max)
                    .fold(f32::INFINITY, f32::min);
                lines.extend(self.speed(sim.unhurried_speed(r), plain));
            }
            lines.extend(self.economy(Status::Organization(r)));
            lines.extend(self.given(&organization.template));
            lines.extend(self.properties(Holder::Piece(Piece::Organization(r))));
        }
        lines.extend(self.described(&organization.template));
        lines
    }

    /// A flare's tooltip, empty once it's gone.
    fn flare_tip(&self, id: u32) -> Vec<String> {
        let Some(flare) = self.sim.flare(id) else {
            return Vec::new();
        };
        let mut lines = vec![self.name(&flare.template)];
        lines.extend(self.described(&flare.template));
        lines
    }

    /// A delivery's tooltip, empty once it's gone.
    fn delivery_tip(&self, d: usize) -> Vec<String> {
        let sim = self.sim;
        let Some(delivery) = sim.deliveries.get(d) else {
            return Vec::new();
        };
        let mut lines = vec![self.name(&delivery.template)];
        let dropping = || Some(&sim.organizations[delivery.organization()?].template);
        if let Some(cargo) = delivery.cargo().or_else(dropping) {
            lines.push(self.row("ui_tooltip_item_title_transport_cargo", self.name(cargo)));
        }
        lines.extend(self.described(&delivery.template));
        lines
    }

    /// The tooltip of what's at `place` in `of`'s queue, which gives no
    /// description.
    fn queued_tip(&self, of: Recruiter, place: usize, held: bool) -> Vec<String> {
        let (sim, looks) = (self.sim, self.looks);
        let Some(commission) = of.queue(sim).get(place) else {
            return Vec::new();
        };
        let mut lines = vec![self.name(commission.template())];
        // Only the first is under way.
        let (now, _) = match place {
            0 => measure(sim, Fill::Progress(of)),
            _ => (0.0, 100.0),
        };
        if place == 0 || held {
            let done = format!("{}%", now as u32);
            lines.push(self.row("ui_tooltip_item_title_production_percentage", done));
        }
        if let (0, Some(pause)) = (place, of.paused(sim)) {
            let why = match pause {
                Pause::Limit(_) => "ui_tooltip_queue_paused_unit_limit",
                Pause::Disabled => "ui_tooltip_queue_paused_disabled",
                Pause::Supply => "ui_tooltip_queue_paused_oos",
            };
            lines.push(String::new());
            lines.push(self.row("ui_tooltip_item_title_queue_paused", looks.said(why)));
        }
        lines.push(looks.said("ui_tooltip_production_queue_item_cancel"));
        lines
    }

    /// A template's name in the game's words.
    fn name(&self, template: &Id) -> String {
        template_name(&self.looks.names, template.as_str())
    }

    /// `figure` in the colour for how `now` stands to its `plain` value:
    /// above, below or level.
    fn modified(&self, figure: String, now: f32, plain: f32) -> String {
        let [up, down, level] = self.looks.modifiers;
        let colour = match now - plain {
            d if d > 0.001 => up,
            d if d < -0.001 => down,
            _ => level,
        };
        ui::tinted(&figure, colour)
    }

    /// The Health row: `now` over `full`, tinted by `full` against the
    /// template's `plain` most.
    fn health(&self, now: f32, full: f32, plain: f32) -> String {
        let figure = self.modified(format!("{now:.0}/{full:.0}"), full, plain);
        self.row("ui_tooltip_item_title_health", figure)
    }

    /// The Speed row of what goes at `speed` now, in the game's word for
    /// it, tinted by it against its `plain` speed; none for what can't
    /// move at all.
    fn speed(&self, speed: f32, plain: f32) -> Option<String> {
        if !(plain > 0.0 && plain.is_finite()) {
            return None;
        }
        let paces = self.looks.speeds.iter();
        let (_, word) = paces
            .into_iter()
            .find(|(r, _)| (r[0]..r[1]).contains(&speed))?;
        let word = self.modified(word.clone(), speed, plain);
        Some(self.row("ui_tooltip_item_title_speed", word))
    }

    /// The [`economy_rows`] of what `status`'s thing counts for in its
    /// side's economy.
    fn economy(&self, status: Status) -> Vec<String> {
        let Some(now) = counted(self.sim, self.local, status) else {
            return Vec::new();
        };
        // Only a building ever counts for less than it would, and a city
        // is taken to count for all it could.
        let full = match status {
            Status::Building(b) | Status::Structure(b) if self.sim.buildings[b].zone.is_some() => {
                now.clone()
            }
            Status::Building(b) | Status::Structure(b) => self.sim.building_full_ledger(b),
            Status::Organization(r) => match self.sim.organizations[r].unpacked_into {
                Some(b) => self.sim.building_full_ledger(b),
                None => now.clone(),
            },
            Status::Unit(_) => now.clone(),
        };
        let rows = economy_rows(&now, &full, &self.sim.rules().economy.resources);
        (rows.into_iter())
            .map(|(title, said)| self.row(title, said))
            .collect()
    }

    /// A list row: its title and the names of `ids`, those with names,
    /// joined by ", "; none when there are none.
    fn list<'i>(&self, key: &str, ids: impl Iterator<Item = &'i Id>) -> Option<String> {
        let names: Vec<String> = ids.filter_map(|id| self.named(id)).collect();
        (!names.is_empty()).then(|| self.row(key, names.join(", ")))
    }

    /// What the game calls a template, technology or property.
    fn named(&self, id: &Id) -> Option<String> {
        let looks = self.looks;
        (looks.names.get(id).cloned())
            .or_else(|| looks.properties.get(id).map(|l| l.name.clone()))
            .filter(|n| !n.is_empty())
    }

    /// The Recruits row of the building at `b`: the recruitable templates
    /// that need it, those its side may make by its technologies, each
    /// with the other buildings it needs.
    fn recruits(&self, b: usize) -> Option<String> {
        let (sim, looks) = (self.sim, self.looks);
        let building = &sim.buildings[b];
        let owner = building.owner;
        let needs_it = |group: &Vec<Id>| group.contains(&building.template);
        let names: Vec<String> = (looks.recruitables.iter())
            .filter_map(|template| {
                let requires = sim.rules().requires.get(template)?;
                let allowed = !sim.barred(owner, template)
                    && requires.properties.iter().all(|p| sim.holds(owner, p));
                if !requires.structures.iter().any(needs_it) || !allowed {
                    return None;
                }
                let name = self.named(template)?;
                let others: Vec<String> = (requires.structures.iter())
                    .filter(|g| !needs_it(g))
                    .filter_map(|g| self.named(g.first()?))
                    .collect();
                if others.is_empty() {
                    return Some(name);
                }
                let with = looks.said("ui_tooltip_other_requirements|s");
                Some(name + &crate::messages::filled(&with, &[others.join(", ")]))
            })
            .collect();
        (!names.is_empty()).then(|| self.row("ui_tooltip_item_title_recruits", names.join(", ")))
    }

    /// The Researches row of the building at `b`: what its research menu
    /// offers its side, done or under way included.
    fn researches(&self, b: usize) -> Option<String> {
        let sim = self.sim;
        let owner = sim.buildings[b].owner;
        let offered = (sim.research_list(b).iter())
            .zip(sim.researchables(owner, b))
            .filter(|(_, r)| *r != tgsim::Researchable::Hidden)
            .map(|(item, _)| &item.technology);
        self.list("ui_tooltip_item_title_researches", offered)
    }

    /// The Provides and Technology rows of `template`: what it gives
    /// others, and, for a building, the technologies it gives its side.
    fn given(&self, template: &Id) -> Vec<String> {
        let supports = self.looks.supports.get(template).into_iter().flatten();
        let granted = self.sim.rules().granted.get(template).into_iter().flatten();
        [
            self.list("ui_tooltip_item_title_properties_provided", supports),
            self.list("ui_tooltip_item_title_properties_technology", granted),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The Properties row: the names of the properties `holder` holds from
    /// its side, a building or an ability, in its row of icons' order,
    /// each in its icon's tint, as is the comma after it.
    fn properties(&self, holder: Holder) -> Option<String> {
        let looks = self.looks;
        let held = holding(self.sim, looks, holder);
        let mut seen: Vec<&Id> = Vec::new();
        let mut named: Vec<(String, Color)> = Vec::new();
        for (id, tint) in held.iter().filter(|(_, tint)| *tint != Tint::Plain) {
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            if let Some(look) = looks.properties.get(id) {
                named.push((look.name.clone(), looks.tint(*tint)));
            }
        }
        let last = named.len().checked_sub(1)?;
        let said: String = (named.iter().enumerate())
            .map(|(i, (name, colour))| match i == last {
                true => ui::tinted(name, *colour),
                false => ui::tinted(&format!("{name}, "), *colour),
            })
            .collect();
        Some(self.row("ui_tooltip_item_title_properties", said))
    }

    /// What `template` says of itself, if anything.
    fn described(&self, template: &Id) -> Option<String> {
        let listing = self.looks.listings.get(template)?;
        listing.description.clone().filter(|d| !d.is_empty())
    }

    /// The experience the organization at `r` has, if it earns any: its
    /// level's name, then its points over the next level's.
    fn experience(&self, r: usize) -> Option<String> {
        let sim = self.sim;
        let level = sim.level_property(r)?;
        let points = sim.organizations[r].experience;
        let held = match sim.next_level(r) {
            Some(next) => format!("{points:.0}/{next:.0}"),
            None => format!("{points:.0}"),
        };
        let said = match self.looks.levels.get(level) {
            Some(name) => format!("{name} {held}"),
            None => held,
        };
        Some(self.row("ui_tooltip_item_title_experience", said))
    }

    /// What a template that shows its owner's faction says of them: who,
    /// and to their own side and its allies, their experience.
    fn faction(&self, template: &Id, owner: u32) -> Vec<String> {
        let faction = (self.drawn.0.shows_faction_portrait(template.as_str()))
            .then(|| self.leaders.0.get(&owner))
            .flatten();
        let Some(faction) = faction else {
            return Vec::new();
        };
        let mut lines = vec![self.row("ui_tooltip_item_general", faction.name.clone())];
        if let (true, Some(experience)) = (
            ours(self.sim, self.local, owner),
            self.sim.experience(owner),
        ) {
            lines.push(self.row("ui_tooltip_item_experience", format!("{experience:.0}")));
        }
        lines
    }

    /// Whether the player sees the organization at `r` now.
    fn sees(&self, r: usize) -> bool {
        self.fog
            .is_none_or(|f| f.lifted || f.shows_organization(self.sim, r))
    }

    /// A line of a tooltip: the game's words for what it tells, then that.
    fn row(&self, key: &str, value: String) -> String {
        format!("{} {value}", self.looks.said(key))
    }
}
