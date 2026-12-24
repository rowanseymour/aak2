//! What things are called, to players and to scripts.

use std::collections::HashMap;

use tgdata::Id;
use tgsim::World;

use crate::ui;

/// What scripts call the buttons of things shown in a row, by `of` and
/// each one's template: the first of a template by it alone, and those
/// after it by `:2`, `:3` and so on, so a name stays put as more are
/// added behind it. One with no template goes without.
pub(crate) fn named<'a>(
    of: &str,
    templates: impl IntoIterator<Item = Option<&'a str>>,
) -> Vec<Option<String>> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    (templates.into_iter())
        .map(|template| {
            let template = ui::slug(template?);
            let n = seen.entry(template.clone()).or_default();
            *n += 1;
            Some(match *n {
                1 => format!("{of}.{template}"),
                n => format!("{of}.{template}:{n}"),
            })
        })
        .collect()
}

/// What scripts call the portrait's button, in either interface.
pub(crate) const PORTRAIT_CALLED: &str = "object.portrait";

/// What scripts call the card of the unit at `u`, in either interface.
pub(crate) fn unit_called(sim: &tgsim::World, u: usize) -> String {
    format!("object.unit.{}", sim.units[u].id)
}

/// What scripts call the card of the organization at `r`.
pub(crate) fn organization_called(sim: &tgsim::World, r: usize) -> String {
    format!("object.organization.{}", sim.organizations[r].id)
}

/// What scripts call the button under the card of the organization at `r`,
/// in either interface.
pub(crate) fn card_button_called(sim: &tgsim::World, r: usize) -> String {
    format!("{}.retreat", organization_called(sim, r))
}

/// What scripts call the buttons of a queue of `templates`, in either
/// interface, as [`named`] tells them apart.
pub(crate) fn queue_called(templates: &[String]) -> Vec<Option<String>> {
    named("object.queued", templates.iter().map(|t| Some(t.as_str())))
}

/// An organization's name as the game gives it: the one its map gives it, else
/// its template's, numbered if it's one its side numbers. `names` are the
/// templates' names, by template, `strings` the game's text, for the
/// numbering, and `map` the map's own.
pub(crate) fn organization_name(
    sim: &World,
    names: &HashMap<Id, String>,
    strings: &tgdata::Strings,
    map: &tgdata::Strings,
    r: usize,
) -> String {
    let organization = &sim.organizations[r];
    if let Some(name) = map_name(map, organization.id) {
        return name;
    }
    numbered(
        strings,
        organization.number,
        template_name(names, organization.template.as_str()),
    )
}

/// A building's name, as [`organization_name`]: numbered as the organization
/// it stands in is. A city's buildings go by the name the map gives the
/// city.
pub(crate) fn building_name(
    sim: &World,
    names: &HashMap<Id, String>,
    strings: &tgdata::Strings,
    map: &tgdata::Strings,
    b: usize,
) -> String {
    // A city's name is the map's, where it gives one.
    let city = sim.city_of(b).map(|c| sim.buildings[c].id);
    if let Some(name) = city.and_then(|c| map_name(map, c)) {
        return name;
    }
    let building = &sim.buildings[b];
    if let Some(name) = map_name(map, building.id) {
        return name;
    }
    numbered(
        strings,
        building.number,
        template_name(names, building.template.as_str()),
    )
}

/// The name a map gives the thing with an id, if it gives it one.
fn map_name(map: &tgdata::Strings, id: u32) -> Option<String> {
    map.get(&format!("name_{id}")).cloned()
}

pub(crate) fn template_name(names: &HashMap<Id, String>, template: &str) -> String {
    (names.get(&Id::from(template)).cloned()).unwrap_or_else(|| template.to_string())
}

/// `name` with `number` before it, as "1st Infantry Regiment", in the
/// game's words for each ending where it has them.
pub(crate) fn numbered(strings: &tgdata::Strings, number: Option<u32>, name: String) -> String {
    let Some(n) = number else {
        return name;
    };
    let key = match (n % 100, n % 10) {
        (11..=20, _) => "actor_name_numbered|ds",
        (_, 1) => "actor_name_numbered_st|ds",
        (_, 2) => "actor_name_numbered_nd|ds",
        (_, 3) => "actor_name_numbered_rd|ds",
        _ => "actor_name_numbered|ds",
    };
    match strings.get(key) {
        Some(said) => said
            .replacen("%d", &n.to_string(), 1)
            .replacen("%s", &name, 1),
        None => format!("{} {name}", ordinal(n)),
    }
}

fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_in_a_row_are_named_by_template_and_number_among_their_kind() {
        let names = named(
            "object.queued",
            [
                Some("usa_truck_supply"),
                Some("usa_truck_ammo"),
                None,
                Some("usa_truck_supply"),
            ],
        );
        let names: Vec<_> = names.iter().map(|n| n.as_deref()).collect();
        assert_eq!(
            names,
            [
                Some("object.queued.usa-truck-supply"),
                Some("object.queued.usa-truck-ammo"),
                None,
                Some("object.queued.usa-truck-supply:2"),
            ]
        );
    }

    #[test]
    fn names_are_numbered_in_the_games_words() {
        let strings = tgdata::Strings::from_iter([
            ("actor_name_numbered|ds".to_string(), "%dth %s".to_string()),
            (
                "actor_name_numbered_st|ds".to_string(),
                "%dst %s".to_string(),
            ),
        ]);
        let name = |n| numbered(&strings, n, "Regiment".into());
        assert_eq!(name(None), "Regiment");
        assert_eq!(name(Some(21)), "21st Regiment");
        assert_eq!(name(Some(11)), "11th Regiment");
        assert_eq!(name(Some(14)), "14th Regiment");
        // Where the game has no words for the ending, English.
        assert_eq!(name(Some(2)), "2nd Regiment");
    }

    #[test]
    fn organizations_are_numbered_in_english() {
        let words: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 101].map(ordinal).into();
        assert_eq!(
            words,
            [
                "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "101st"
            ]
        );
    }
}
