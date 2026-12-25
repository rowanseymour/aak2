//! Keeping what the display shows up to date: its bars, figures, tooltips
//! and what things are doing.

use std::cmp::Ordering;

use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use tgdata::Id;
use tgsim::{Target, World};

use super::parts::shows_stockpile;
use super::tips::{Teller, weapon_tip};
use super::{
    Armed, Defends, Fill, Looks, Marker, Recruiter, Says, Shield, Status, Strikes, UnitPicture,
    seen_now,
};
use crate::ui::{self, Hint, Ink, Meter, Shade, visible};
use crate::{Drawn, Leaders, Local, Sim};

/// The game's colours for a figure that's above or below its plain one.
const RAISED: Color = Color::srgb(0.0, 1.0, 0.0);
const LOWERED: Color = Color::srgb(1.0, 0.0, 0.0);

/// How far along its bar `marker` stands, its right edge there.
pub(crate) fn marked(sim: &World, marker: Marker) -> Val {
    let share = match marker {
        Marker::Efficiency(r) => sim.efficiency_target(r),
        Marker::Breakpoint(r) => {
            let max = sim.organizations[r].morale_max;
            match max > 0.0 {
                true => sim.breakpoint(r) / max,
                false => 0.0,
            }
        }
    };
    percent(100.0 * share.clamp(0.0, 1.0))
}

/// Where the display's bars, pictures, tooltips and status are brought up
/// to date.
#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub struct Refresh;

/// Keeps the display's bars filled and their markers placed.
pub fn fill_bars(
    sim: Res<Sim>,
    mut bars: Query<(&Fill, &mut Meter)>,
    mut markers: Query<(&Marker, &mut Node)>,
) {
    let sim = &sim.0;
    for (fill, mut meter) in &mut bars {
        let share = share(sim, *fill);
        if meter.share != share {
            meter.share = share;
        }
    }
    for (&marker, mut node) in &mut markers {
        let at = marked(sim, marker);
        if node.left != at {
            node.left = at;
        }
    }
}

/// Keeps the tooltip of what the pointer's on up to date.
pub fn tell(
    sim: Res<Sim>,
    looks: Res<Looks>,
    drawn: Res<Drawn>,
    leaders: Res<Leaders>,
    local: Res<Local>,
    fog: Option<Res<crate::fog::Fog>>,
    mut tips: Query<(&Says, &mut Hint, &Hovered)>,
) {
    let teller = Teller {
        sim: &sim.0,
        looks: &looks,
        drawn: &drawn,
        leaders: &leaders,
        local: local.0,
        fog: fog.as_deref(),
    };
    // Only what the pointer's on has anyone to tell.
    for (says, mut hint, _) in tips.iter_mut().filter(|(.., on)| on.get()) {
        let words = teller.tip(*says).join("\n");
        hint.set_if_neq(Hint(words));
    }
}

/// Keeps the defence's figure and the shield's tooltip up to date.
pub fn defend(
    sim: Res<Sim>,
    looks: Res<Looks>,
    fog: Option<Res<crate::fog::Fog>>,
    theme: Res<ui::Theme>,
    mut defenses: Query<(&Defends, &mut Text, &mut TextColor)>,
    mut shields: Query<(&Shield, &mut Hint, &Hovered, &mut Visibility)>,
) {
    let sim = &sim.0;
    for (of, mut text, mut colour) in &mut defenses {
        let (figure, against) = defense(sim, of.0);
        text.set_if_neq(Text(figure));
        colour.set_if_neq(TextColor(figure_colour(&theme, against, of.1)));
    }
    for (of, mut hint, on, mut shown) in &mut shields {
        // None shows for a thing only remembered.
        shown.set_if_neq(visible(seen_now(sim, fog.as_deref(), of.0)));
        if !on.get() {
            continue;
        }
        let title = looks.said("ui_tooltip_defense_value");
        let explains = looks.said("template_game_DefenseValues_ToolTip");
        let mut words = vec![title, defense(sim, of.0).0, explains];
        words.retain(|line| !line.is_empty());
        let words = words.join("\n");
        hint.set_if_neq(Hint(words));
    }
}

/// Keeps the weapons' figures and tooltips up to date.
pub fn arm(
    sim: Res<Sim>,
    looks: Res<Looks>,
    fog: Option<Res<crate::fog::Fog>>,
    theme: Res<ui::Theme>,
    mut strikes: Query<(&Strikes, &mut Text, &mut TextColor)>,
    mut armed: Query<(&Armed, &mut Hint, &Hovered, &mut Visibility)>,
) {
    let sim = &sim.0;
    for (of, mut text, mut colour) in &mut strikes {
        let Some((figure, against)) = attack(sim, of.0, of.1) else {
            continue;
        };
        text.set_if_neq(Text(figure));
        colour.set_if_neq(TextColor(figure_colour(&theme, against, of.2)));
    }
    for (of, mut hint, on, mut shown) in &mut armed {
        // None shows for a thing only remembered.
        shown.set_if_neq(visible(seen_now(sim, fog.as_deref(), of.0)));
        if !on.get() {
            continue;
        }
        let weapon = sim.weapons(of.0).get(of.1);
        let (Some(weapon), Some((figure, _))) = (weapon, attack(sim, of.0, of.1)) else {
            continue;
        };
        let words = weapon_tip(&looks, weapon, figure).join("\n");
        hint.set_if_neq(Hint(words));
    }
}

/// Keeps the status lines and the dead's darkened pictures up to date.
pub fn state(
    sim: Res<Sim>,
    looks: Res<Looks>,
    fog: Option<Res<crate::fog::Fog>>,
    mut pictures: Query<(&UnitPicture, &mut Shade)>,
    mut statuses: Query<(&Status, &mut Text)>,
) {
    let sim = &sim.0;
    for (picture, mut shade) in &mut pictures {
        shade.set_if_neq(match sim.units[picture.0].alive() {
            true => Shade::Full,
            false => Shade::Dark,
        });
    }
    for (status, mut text) in &mut statuses {
        let ids = match *status {
            Status::Organization(r) => organization_state(sim, r),
            // Blank for a building only remembered under the fog.
            Status::Building(b) | Status::Structure(b)
                if !seen_now(sim, fog.as_deref(), Target::Building(b)) =>
            {
                None
            }
            Status::Building(b) => hq_state(sim, b).or_else(|| building_state(sim, b)),
            Status::Structure(b) => building_state(sim, b),
            Status::Unit(u) => unit_state(sim, u),
        };
        let words = ids.map(|i| looks.state(i.as_str())).unwrap_or_default();
        text.set_if_neq(Text(words));
    }
}

/// `of`'s defence as the display writes it, and how it stands to its plain
/// one.
fn defense(sim: &World, of: Target) -> (String, Option<Ordering>) {
    let (now, plain) = sim.defense(of).unwrap_or_default();
    (figure(now), now.partial_cmp(&plain))
}

/// The main damage of `of`'s `i`th weapon as the display writes it, and
/// how it stands to its plain one.
fn attack(sim: &World, of: Target, i: usize) -> Option<(String, Option<Ordering>)> {
    let (now, plain) = sim.attack(of, i)?;
    // A weapon whose plain main damage is nothing shows no figure.
    let figure = if plain == 0.0 {
        String::new()
    } else {
        figure(now)
    };
    Some((figure, now.partial_cmp(&plain)))
}

/// The colour of a figure that stands `against` its plain value, `plain`
/// while level, the theme's if none.
fn figure_colour(theme: &ui::Theme, against: Option<Ordering>, plain: Option<Color>) -> Color {
    match against {
        Some(Ordering::Greater) => RAISED,
        Some(Ordering::Less) => LOWERED,
        _ => plain.unwrap_or_else(|| theme.ink(Ink::Body)),
    }
}

/// A defense or attack value as the display writes it, whole.
fn figure(value: f32) -> String {
    // Adding nothing keeps what rounds up to nothing from reading "-0".
    format!("{:.0}", value.round() + 0.0)
}

/// What a unit of an organization is doing on its own account, as the
/// game's actor state id: the weightiest of its states, and nothing once
/// it's off the map.
fn unit_state(sim: &World, u: usize) -> Option<Id> {
    let alive = sim.units[u].alive();
    alive.then(|| sim.weightiest(&sim.unit_states(u)).cloned())?
}

/// What an organization's doing, as the game's actor state id: the
/// weightiest of its states.
fn organization_state(sim: &World, r: usize) -> Option<Id> {
    (!sim.destroyed(r)).then(|| doing(sim, r))?
}

/// As [`organization_state`], whether or not it has members standing, as
/// an HQ unpacked into its building has none.
fn doing(sim: &World, r: usize) -> Option<Id> {
    sim.weightiest(&sim.organization_states(r)).cloned()
}

/// What an HQ's building is doing, where that's its organization's state:
/// all but packing and unpacking, which are the building's own, and not
/// once another side has taken the building from it.
fn hq_state(sim: &World, b: usize) -> Option<Id> {
    let building = &sim.buildings[b];
    let r = building.unpacked_from?;
    let moving = building.packing.is_some() || building.unpacking.is_some();
    let held = sim.organizations[r].owner == building.owner;
    (held && !moving).then(|| doing(sim, r))?
}

/// What a building's doing, as the game's actor state id: the weightiest
/// of its states.
fn building_state(sim: &World, b: usize) -> Option<Id> {
    sim.weightiest(&sim.building_states(b)).cloned()
}

/// What the display says at a glance of a thing of the player's.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub(crate) struct Glance {
    /// What it's doing, in the words of the display's status line.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) doing: String,
    /// As a share of its most, from 0 to 1, for what has any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) morale: Option<f32>,
    /// Whether it needs supply and is going without.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) out_of_supply: bool,
    /// How much of its supply stockpile is left, from 0 to 1, for a
    /// building that passes supply on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) stockpile: Option<f32>,
    /// The id of the HQ it's attached to: its building's, while unpacked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hq: Option<u32>,
    /// What it's recruiting or researching, first the one under way, as
    /// orders name them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) queue: Vec<String>,
}

impl Glance {
    pub(crate) fn organization(sim: &World, looks: Option<&Looks>, r: usize) -> Glance {
        let organization = &sim.organizations[r];
        // An unpacked HQ goes by its building's id, as it's clicked by.
        let hq = organization.hq.map(|hq| {
            let building = (0..sim.buildings.len())
                .find(|&b| !sim.buildings[b].gone() && sim.hq_of(b) == Some(hq));
            building.map_or(hq, |b| sim.buildings[b].id)
        });
        Glance {
            doing: worded(looks, organization_state(sim, r)),
            morale: (organization.morale_max > 0.0).then(|| share(sim, Fill::Morale(r))),
            out_of_supply: sim.lacks_supply(r),
            stockpile: None,
            hq,
            queue: (sim.recruiting_unit(r))
                .map_or(Vec::new(), |u| waiting(sim, Recruiter::Unit(u))),
        }
    }

    pub(crate) fn building(sim: &World, looks: Option<&Looks>, b: usize) -> Glance {
        Glance {
            doing: worded(looks, hq_state(sim, b).or_else(|| building_state(sim, b))),
            morale: None,
            out_of_supply: sim.out_of_supply(b),
            stockpile: shows_stockpile(sim, b).then(|| share(sim, Fill::Stockpile(b))),
            hq: None,
            queue: waiting(sim, Recruiter::Building(b)),
        }
    }
}

/// The display's words for an actor state.
fn worded(looks: Option<&Looks>, state: Option<Id>) -> String {
    (looks.zip(state)).map_or(String::new(), |(looks, id)| looks.state(id.as_str()))
}

/// What's in `of`'s queue, as orders name it.
fn waiting(sim: &World, of: Recruiter) -> Vec<String> {
    (of.queue(sim).iter())
        .map(|c| ui::slug(c.template().as_str()))
        .collect()
}

/// How full a bar filled as `fill` says is, from 0 to 1.
pub(crate) fn share(sim: &World, fill: Fill) -> f32 {
    let (now, full) = measure(sim, fill);
    match (fill, full > 0.0) {
        (_, true) => (now / full).clamp(0.0, 1.0),
        // What has no health to lose shows whole.
        (Fill::Unit(_) | Fill::Organization(_) | Fill::Building(_) | Fill::Flight, false) => 1.0,
        (
            Fill::Progress(_)
            | Fill::Stockpile(_)
            | Fill::Efficiency(_)
            | Fill::Morale(_)
            | Fill::Vacant,
            false,
        ) => 0.0,
    }
}

/// How much a bar has of how much it could: health, a commission's
/// progress out of 100, or supply. Nothing of nothing for what has no
/// such measure.
pub(super) fn measure(sim: &World, fill: Fill) -> (f32, f32) {
    // An empty position shows its replacement's progress as its health.
    let unit = |u: usize| {
        let unit = &sim.units[u];
        let full = sim.max_health(u);
        let organization = &sim.organizations[unit.organization];
        let place = organization.units.iter().position(|&m| m == u);
        let replaced = place.and_then(|p| organization.replacing.get(p).copied());
        match unit.alive() {
            true => (unit.health, full),
            false => (replaced.unwrap_or(0.0), full),
        }
    };
    match fill {
        Fill::Unit(u) => unit(u),
        Fill::Organization(r) => {
            let units = sim.organizations[r].units.iter().map(|&u| unit(u));
            let shares: Vec<f32> = units
                .filter(|&(_, full)| full > 0.0)
                .map(|(now, full)| now / full)
                .collect();
            match shares.len() {
                0 => (0.0, 0.0),
                n => (shares.iter().sum::<f32>() / n as f32, 1.0),
            }
        }
        Fill::Building(b) => {
            let b = &sim.buildings[b];
            (b.health, b.max_health())
        }
        Fill::Progress(of) => (of.queue(sim).front()).map_or((0.0, 0.0), |c| {
            (100.0 * of.progress(sim) / c.seconds, 100.0)
        }),
        Fill::Stockpile(b) => {
            let max = sim.supply_of(b).map_or(0.0, |s| s.stockpile_max);
            (sim.buildings[b].supply.stockpile, max)
        }
        Fill::Flight => (1.0, 1.0),
        Fill::Vacant => (0.0, 1.0),
        Fill::Efficiency(r) => (sim.organizations[r].efficiency, 1.0),
        Fill::Morale(r) => {
            let organization = &sim.organizations[r];
            (organization.morale, organization.morale_max)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object_display::tests::{hq_by, unpacked_hq};
    use tgsim::State;

    #[test]
    fn an_empty_position_shows_its_replacements_progress_as_health() {
        let mut w = crate::orders::testing::fresh();
        w.units[0].died = Some(0.0);
        w.organizations[0].replacing[0] = 0.25;
        assert_eq!(measure(&w, Fill::Unit(0)).0, 0.25);
    }

    /// Rules giving the states a building reads as the data does.
    fn ranked() -> tgsim::Rules {
        let priorities = [
            ("under_siege", 12),
            ("construction", 10),
            ("mind_resting", 4),
            ("disabled", 4),
        ];
        tgsim::Rules {
            state_priorities: (priorities.into_iter())
                .map(|(s, p)| (Id::from(s), p))
                .collect(),
            ..Default::default()
        }
    }

    fn reads(sim: &World, b: usize) -> String {
        building_state(sim, b).unwrap().to_string()
    }

    #[test]
    fn a_building_that_packs_rests_and_any_other_is_normal() {
        let mut sim = hq_by(ranked());
        sim.buildings[0].state = State::Standing;
        assert_eq!(reads(&sim, 0), "structure_normal");
        let truck = tgmap::Organization {
            id: 0,
            template: "truck".into(),
            owner: 0,
            position: None,
            facing: [1.0, 0.0],
            members: Vec::new(),
            formations: Vec::new(),
            formation: 0,
            combat: None,
            retreat: None,
            leader: None,
            operational_range: None,
            control_range: None,
            primary: None,
            slots: Vec::new(),
            unpacks: None,
            hq: None,
            morale: 1.0,
            experience: 0.0,
            efficiency: None,
            locked_bombard: false,
            uncommanded: false,
        };
        let packs = tgmap::Packs {
            truck,
            offset: [0.0, 0.0],
            facing: [1.0, 0.0],
            seconds: 7.0,
            health_min: 0.5,
        };
        let mut rules = ranked();
        rules.packing.insert(Id::from("hq"), packs);
        let mut sim = hq_by(rules);
        sim.buildings[0].state = State::Standing;
        assert_eq!(reads(&sim, 0), "mind_resting");
        sim.buildings[0].state = State::Disabled;
        assert_eq!(reads(&sim, 0), "mind_resting", "ties, and wins");
    }

    #[test]
    fn a_building_under_siege_says_so_over_going_up() {
        let mut sim = hq_by(ranked());
        sim.buildings[0].state = State::Standing;
        sim.buildings[0].constructing = true;
        assert_eq!(reads(&sim, 0), "construction");
        sim.buildings[0].besieged = Some(f32::INFINITY);
        assert_eq!(reads(&sim, 0), "under_siege");
    }

    #[test]
    fn a_regiment_and_its_unit_read_their_weightiest_states() {
        let priorities = [("mind_resting", 4), ("organization_entrenched", 6)];
        let mut sim = crate::orders::testing::fresh_by(tgsim::Rules {
            state_priorities: (priorities.into_iter())
                .map(|(s, p)| (Id::from(s), p))
                .collect(),
            ..Default::default()
        });
        let read = |sim: &World| organization_state(sim, 0).unwrap().to_string();
        assert_eq!(read(&sim), "mind_resting");
        sim.organizations[0].entrenched = Some(Vec::new());
        assert_eq!(read(&sim), "organization_entrenched");
        assert_eq!(unit_state(&sim, 0), Some(Id::from("mind_resting")));
        sim.units[0].died = Some(0.0);
        assert_eq!(unit_state(&sim, 0), None);
        assert_eq!(organization_state(&sim, 0), None);
    }

    #[test]
    fn an_hq_says_what_its_organization_is_doing_but_while_it_moves_in_or_out() {
        let mut sim = unpacked_hq();
        assert_eq!(hq_state(&sim, 0), Some(Id::from("mind_resting")));
        sim.buildings[0].unpacking = Some((0.0, 10.0));
        assert_eq!(hq_state(&sim, 0), None);
        sim.buildings[0].unpacking = None;
        sim.buildings[0].packing = Some((0.0, 10.0));
        assert_eq!(hq_state(&sim, 0), None);
        // Once taken, it's the building's own.
        sim.buildings[0].packing = None;
        sim.buildings[0].owner = 2;
        assert_eq!(hq_state(&sim, 0), None);
    }
}
