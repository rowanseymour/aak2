//! The `look` request: what the screen tells the person playing, and
//! nothing the fog hides from them, its sections always in the same
//! order, so two looks compare part by part; and what the screen says as
//! it says it.

use std::collections::{BTreeMap, HashMap};

use bevy::prelude::*;
use serde::Serialize;

use crate::fog::{Fog, Look as Shows};
use crate::messages::{About, MessageLog};
use crate::object_display::Glance;
use crate::{Local, Orders, Selection, Sim};

use super::camera::View;
use super::interface::UiButton;
use super::play::Resources;
use super::{Remote, interface};

/// Heard lines kept for MCP clients, so a run that never serves one
/// doesn't keep them all.
const KEPT: usize = 500;

/// What the screen has said, kept to send MCP clients.
#[derive(Resource, Default)]
pub(crate) struct Said {
    /// Not yet sent.
    unsent: Vec<Heard>,
    /// The message log's next line not yet heard.
    next: u64,
    /// Where each objective stood when last heard, by its name.
    standings: HashMap<String, (tgsim::Standing, String)>,
}

impl Said {
    fn hear(&mut self, heard: Heard) {
        if self.unsent.len() >= KEPT {
            self.unsent.remove(0);
        }
        self.unsent.push(heard);
    }
}

/// Something the screen said, and when, in game seconds.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(crate) enum Heard {
    /// A line of the message log, with the id of what it's about, which
    /// clicking it in the log goes to.
    Message {
        at: f32,
        kind: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        about: Option<u32>,
        text: String,
    },
    /// A subtitle shown only in its own panel.
    Subtitle { at: f32, text: String },
    /// An objective that's come, or changed where it stands.
    Objective {
        at: f32,
        #[serde(flatten)]
        objective: Objective,
    },
}

/// An objective of the side played.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
pub(crate) struct Objective {
    pub(crate) name: String,
    /// active, completed or failed.
    pub(crate) standing: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) secondary: bool,
    pub(crate) text: String,
}

/// Hears the message log's new lines, as they're posted, subtitles shown
/// only in their panel, and objectives as they come and change, and sends
/// MCP clients what's been heard.
pub(super) fn hear(
    mut said: ResMut<Said>,
    mut subtitles: MessageReader<crate::subtitles::PanelOnly>,
    log: Option<Res<MessageLog>>,
    sim: Option<Res<Sim>>,
    local: Option<Res<Local>>,
    remote: Option<Res<Remote>>,
) {
    for crate::subtitles::PanelOnly { at, text } in subtitles.read().cloned() {
        said.hear(Heard::Subtitle { at, text });
    }
    if let (Some(log), Some(sim)) = (&log, &sim) {
        let next = said.next;
        for line in log.lines.iter().filter(|l| l.serial >= next) {
            let about = line.place.and_then(|p| p.about);
            said.hear(heard(&sim.0, line.kind.as_str(), &line.text, about));
            said.next = line.serial + 1;
        }
    }
    if let (Some(sim), Some(player)) = (&sim, local.and_then(|l| l.0)) {
        let at = sim.0.time;
        for (standing, objective) in objectives(&sim.0, player) {
            let now = (standing, objective.text.clone());
            if said.standings.get(&objective.name) != Some(&now) {
                said.standings.insert(objective.name.clone(), now);
                said.hear(Heard::Objective { at, objective });
            }
        }
    }
    if let Some(remote) = remote {
        for heard in std::mem::take(&mut said.unsent) {
            remote.tell(serde_json::to_value(&heard).expect("serializes"));
        }
    }
}

/// A message as `look` says it, with the id of what it's about.
fn heard(sim: &tgsim::World, kind: &str, text: &str, about: Option<About>) -> Heard {
    let about = about.map(|about| match about {
        About::Organization(r) => sim.organizations[r].id,
        About::Building(b) => sim.buildings[b].id,
    });
    Heard::Message {
        at: sim.time,
        kind: kind.to_lowercase(),
        about,
        text: text.to_string(),
    }
}

/// What the screen tells the person playing.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Look {
    pub(crate) time: f32,
    pub(crate) paused: bool,
    /// How many times as fast as normal the match plays.
    pub(crate) speed: f32,
    /// The kingdom played.
    pub(crate) kingdom: u32,
    /// How the match came out for each side, once it's over.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) outcome: Option<Vec<super::play::Came>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) camera: Option<View>,
    pub(crate) resources: Resources,
    pub(crate) objectives: Vec<Objective>,
    /// The ids of what's selected.
    pub(crate) selected: Vec<u32>,
    pub(crate) buttons: Vec<UiButton>,
    /// The special operations the side can call in now, as a command's
    /// `special` takes them, and why any it can't can't.
    pub(crate) special: Offered,
    /// What the tooltip of what's under the pointer says: an action grid
    /// button's, or any other part's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tip: Option<Tooltip>,
    /// Whether a button pressed is waiting for a click on the map, as the
    /// cursor shows.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) aiming: bool,
    /// Whether what's being aimed fits where the pointer is, as its preview
    /// shows; `None` for what has no preview.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) fits: Option<bool>,
    pub(crate) things: Vec<Thing>,
}

/// A tooltip's words: the button's name, what it does, rows such as its
/// cost, the lines under them and why it can't be pressed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Tooltip {
    pub(crate) title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) help: Option<String>,
    /// Each row as its label and amounts, such as `Cost: 300 Money`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) rows: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) notes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) why: Option<String>,
}

impl Tooltip {
    fn of(tip: &crate::actions::Tip) -> Tooltip {
        let title = &tip.title;
        let rows = tip.table.iter().map(|row| {
            let amounts: Vec<String> = (row.amounts.iter())
                .map(|q| format!("{} {}", q.number(), q.resource))
                .collect();
            format!(
                "{}: {}",
                row.label.trim_end_matches(':'),
                amounts.join(", ")
            )
        });
        Tooltip {
            title: format!("{}{}{}", title.before, title.key, title.after),
            help: tip.help.clone(),
            rows: rows.collect(),
            notes: tip.notes.clone(),
            why: tip.why.clone(),
        }
    }

    /// A hint's: its part's name, or else its first line, then its lines.
    fn hinted((name, mut lines): (Option<String>, Vec<String>)) -> Option<Tooltip> {
        let title = match name {
            Some(name) => name,
            None if lines.is_empty() => return None,
            None => lines.remove(0),
        };
        Some(Tooltip {
            title,
            help: None,
            rows: Vec::new(),
            notes: lines,
            why: None,
        })
    }
}

impl Look {
    /// What the screen shows, with `orders` saying what each of the
    /// player's things can be ordered to do.
    pub(crate) fn of(world: &mut World, orders: bool) -> Result<Look, String> {
        let player = (world.resource::<Local>().0).ok_or("nobody to play")?;
        let sim = &world.resource::<Sim>().0;
        let time = sim.time;
        let outcome = sim.over.then(|| super::play::outcome(sim));
        let paused = world.get_resource::<Orders>().is_some_and(Orders::pausing);
        let speed = world.get_resource::<Orders>().map_or(1.0, Orders::speeding);
        let camera = super::camera::view(world);
        let resources = Resources::of(world, player);
        let objectives = objectives(&world.resource::<Sim>().0, player);
        let selected = selected(world);
        let buttons = interface::ui(world).buttons;
        let grid = (world.get_resource::<crate::actions::Said>()).and_then(|said| said.0.clone());
        let tip = match grid {
            Some(tip) => Some(Tooltip::of(&tip)),
            None => (crate::ui::hinted_words(world))
                .or_else(|| Some((None, crate::ui::tooltip_words(world)?)))
                .and_then(Tooltip::hinted),
        };
        let page = world.get_resource::<crate::actions::Page>().copied();
        let armed =
            (world.get_resource::<crate::special_ops::Armed>()).is_some_and(|a| a.0.is_some());
        let aiming = armed || page.is_some_and(crate::actions::Page::aiming);
        Ok(Look {
            time,
            paused,
            speed,
            kingdom: player,
            outcome,
            camera,
            resources,
            objectives: objectives.into_iter().map(|(_, o)| o).collect(),
            selected,
            special: Offered::of(crate::special_ops::readiness(world)),
            buttons,
            tip,
            aiming,
            fits: crate::ghost::fits(world).filter(|_| aiming),
            things: ordered(world, things(world), orders),
        })
    }
}

/// `things` with how each of the player's stands, the formation each of
/// their organizations is in, and with `orders`, what each of the player's
/// things can be ordered to do.
fn ordered(world: &mut World, mut things: Vec<Thing>, orders: bool) -> Vec<Thing> {
    for thing in things.iter_mut().filter(|t| t.section == "mine") {
        let sim = &world.resource::<Sim>().0;
        let looks = world.get_resource::<crate::object_display::Looks>();
        let selection = match thing.kind {
            "building" => {
                let b = thing.index;
                thing.glance = Some(Glance::building(sim, looks, b));
                Some(Selection::Building(b))
            }
            "organization" => {
                let r = thing.index;
                let o = &sim.organizations[r];
                thing.formation = (Some(o).filter(|o| !o.broken()))
                    .and_then(|o| o.formations.get(o.current_formation()))
                    .map(|f| crate::ui::slug(&f.id));
                thing.glance = Some(Glance::organization(sim, looks, r));
                Some(Selection::Organizations(vec![r]))
            }
            _ => None,
        };
        if let Some(selection) = selection.filter(|_| orders) {
            thing.orders = Some(Offers::of(world, selection));
        }
    }
    things
}

/// The objectives the side played holds, in the order they show, each with
/// where it stands.
pub(super) fn objectives(sim: &tgsim::World, player: u32) -> Vec<(tgsim::Standing, Objective)> {
    let held = sim.objectives.get(&player).map_or(&[][..], |o| &o.0);
    held.iter()
        .map(|o| (o.standing, Objective::of(o)))
        .collect()
}

impl Objective {
    fn of(o: &tgsim::Objective) -> Objective {
        Objective {
            name: o.name.clone(),
            standing: match o.standing {
                tgsim::Standing::Active => "active",
                tgsim::Standing::Completed => "completed",
                tgsim::Standing::Failed => "failed",
            },
            secondary: !o.primary,
            text: o.text.clone(),
        }
    }
}

/// What the debriefing of a match that's been left says of it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Debriefing {
    debriefing: Debriefed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Debriefed {
    won: bool,
    objectives: Vec<Objective>,
}

impl Debriefing {
    /// What the debriefing on screen says, if one is.
    pub(crate) fn of(world: &World) -> Option<Debriefing> {
        let screen = world.get_resource::<State<crate::Screen>>()?;
        let shown = *screen.get() == crate::Screen::Debriefing;
        let debrief = (world.get_resource::<crate::leaving::Debrief>()).filter(|_| shown)?;
        Some(Debriefing {
            debriefing: Debriefed {
                won: debrief.won,
                objectives: debrief.objectives.iter().map(Objective::of).collect(),
            },
        })
    }
}

fn selected(world: &World) -> Vec<u32> {
    let sim = &world.resource::<Sim>().0;
    match *world.resource::<Selection>() {
        Selection::Nothing => Vec::new(),
        Selection::Organizations(ref rs) => rs.iter().map(|&r| sim.organizations[r].id).collect(),
        Selection::Building(b) => vec![sim.buildings[b].id],
        Selection::Flare(id) => vec![id],
    }
}

/// A building, organization or minimap marker the player knows of.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Thing {
    /// mine, seen or known (as the fog shows it, last seen).
    pub(crate) section: &'static str,
    /// building, organization or marker: a mark on the minimap with
    /// nothing on the map to click, such as an objective's.
    pub(crate) kind: &'static str,
    pub(crate) template: String,
    pub(crate) id: u32,
    /// Where the sim keeps it, among others of its kind: what packs or
    /// unpacks hands its id on, so what's gone can have the same one.
    #[serde(skip)]
    pub(crate) index: usize,
    pub(crate) kingdom: u32,
    pub(crate) at: [f32; 2],
    /// Of its members, for an organization.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) units: Option<usize>,
    /// As a share of its most, from 0 to 1.
    pub(crate) health: f32,
    pub(crate) moving: bool,
    /// When the fog last showed it as it is now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) last_seen: Option<f32>,
    /// ally, enemy or neutral, for another's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) relation: Option<&'static str>,
    /// The formation an organization of the player's is in, as the
    /// `formation` order takes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) formation: Option<String>,
    /// How it stands, for one of the player's.
    #[serde(flatten)]
    pub(crate) glance: Option<Glance>,
    /// What the player can order it to do, for one of theirs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) orders: Option<Offers>,
    /// Whether a survey lists it and a click can name it, unlike something
    /// that only stands in the way.
    #[serde(skip)]
    pub(crate) selectable: bool,
}

/// What can be done now, of what the buttons under a name offer, and why
/// any of the rest can't be.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct Offered {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) can: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) cannot: BTreeMap<String, String>,
}

impl Offered {
    /// Of each name, with why it can't be done now if it can't.
    fn of(names: Vec<(String, Option<String>)>) -> Offered {
        let mut offered = Offered::default();
        for (name, why) in names {
            match why {
                Some(why) => _ = offered.cannot.insert(name, why),
                None => offered.can.push(name),
            }
        }
        offered
    }
}

/// What one of the player's things can be ordered to do, selected alone,
/// by what each of `turn`'s orders takes. What it can't do now is left out
/// of the lists and said with why in `cannot`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct Offers {
    /// For `order`'s `action`, such as `move` or `unpack`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) action: Vec<String>,
    /// For `recruit`'s `template`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) recruit: Vec<String>,
    /// For `recruit`'s `template` with an `at`, delivered there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) recruit_at: Vec<String>,
    /// For `research`'s `technology`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) research: Vec<String>,
    /// For `build`'s `template`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) build: Vec<String>,
    /// For `formation`'s `formation`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) formation: Vec<String>,
    /// Each order it can't be given now, as the order and what it takes,
    /// such as `recruit rus-truck-ammo`, or the order alone where none of
    /// it can be, with why.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) cannot: BTreeMap<String, String>,
}

impl Offers {
    /// What the player's thing `selection` alone can be ordered to do.
    fn of(world: &mut World, selection: Selection) -> Offers {
        let mut offers = Offers::default();
        let offered = crate::actions::offered_to(world, selection.clone());
        for offer in offered.into_iter().filter_map(given) {
            let list = match offer.order {
                "recruit" => &mut offers.recruit,
                "recruit_at" => &mut offers.recruit_at,
                "research" => &mut offers.research,
                "build" => &mut offers.build,
                _ => &mut offers.action,
            };
            match (offer.why, offer.what) {
                (None, Some(what)) => list.push(what),
                (None, None) => {}
                (Some(why), Some(what)) if offer.order == "order" => {
                    _ = offers.cannot.insert(format!("order {what}"), why);
                }
                (Some(why), Some(what)) => {
                    _ = offers.cannot.insert(format!("{} {what}", offer.order), why);
                }
                (Some(why), None) => _ = offers.cannot.insert(offer.order.to_string(), why),
            }
        }
        let sim = &world.resource::<Sim>().0;
        let player = world.resource::<Local>().0;
        let formations = crate::formations::offered(sim, player, selection.organizations());
        offers.formation = formations
            .iter()
            .map(|f| crate::ui::slug(f.as_str()))
            .collect();
        offers
    }
}

/// Whether the player knows of the thing with id `id`, as `look` lists it.
pub(super) fn knows(world: &World, id: u32) -> bool {
    things(world).iter().any(|t| t.id == id)
}

/// What [`shown`] gives that the player can select: something else, such as
/// a windmill or a supply drop's smoke, is only there to look at
/// (selection#targetable-only).
fn things(world: &World) -> Vec<Thing> {
    let mut things = shown(world);
    things.retain(|t| t.selectable);
    things
}

/// Each building and organization the player knows of: theirs, then
/// others' in sight with what the minimap marks, then the buildings the
/// fog shows as they were last seen. Those that can't be selected are among
/// them if they block the ground.
pub(super) fn shown(world: &World) -> Vec<Thing> {
    let sim = &world.resource::<Sim>().0;
    let player = world.resource::<Local>().0;
    let fog = world.get_resource::<Fog>();
    let scenery = world.get_resource::<crate::banners::Scenery>();
    let relation = |owner: u32| match player.map(|p| sim.sides.relation(p, owner)) {
        Some(tgsim::Relation::Ally) => Some("ally"),
        Some(tgsim::Relation::Enemy) => Some("enemy"),
        Some(tgsim::Relation::Neutral) => Some("neutral"),
        _ => None,
    };
    let (mut mine, mut seen, mut known) = (vec![], vec![], vec![]);
    for (b, building) in sim.buildings.iter().enumerate() {
        let look = fog.map_or(Shows::Shown, |f| f.building(b));
        // The fog keeps a picture of what's gone until it's seen gone.
        if building.gone() && look != Shows::Remembered {
            continue;
        }
        let selectable = building.fighter.targetable;
        // Of what can't be selected, only what's in the way matters.
        if !selectable && building.obstacle.is_none() {
            continue;
        }
        let health = building.health / sim.building_max_health(b).max(f32::EPSILON);
        let thing = |section, health, owner: u32| Thing {
            section,
            kind: "building",
            template: building.template.to_string(),
            id: building.id,
            index: b,
            kingdom: owner,
            at: building.position,
            units: None,
            health,
            moving: false,
            last_seen: None,
            relation: relation(owner).filter(|_| section != "mine"),
            formation: None,
            glance: None,
            orders: None,
            selectable,
        };
        match look {
            _ if Some(building.owner) == player => {
                mine.push(thing("mine", health, building.owner));
            }
            Shows::Shown => seen.push(thing("seen", health, building.owner)),
            Shows::Remembered => {
                let fog = fog.expect("a building's remembered only under the fog");
                let health = fog
                    .remembered_health(b)
                    .map_or(health, |(h, most)| h / most.max(f32::EPSILON));
                let owner = fog.owner(sim, b).unwrap_or(building.owner);
                known.push(Thing {
                    last_seen: fog.last_seen(b),
                    ..thing("known", health, owner)
                });
            }
            Shows::Hidden => {}
        }
    }
    // What the minimap marks of the rest is in sight as it's drawn there.
    let minimap = world.get_resource::<crate::minimap::Minimap>();
    for p in minimap.into_iter().flat_map(|m| m.marked_props(sim)) {
        let prop = &sim.props[p];
        seen.push(Thing {
            section: "seen",
            kind: "marker",
            template: prop.template.to_string(),
            id: prop.id,
            index: p,
            kingdom: prop.owner.unwrap_or_default(),
            at: prop.position,
            units: None,
            health: 1.0,
            moving: false,
            last_seen: None,
            relation: None,
            formation: None,
            glance: None,
            orders: None,
            selectable: true,
        });
    }
    for r in 0..sim.organizations.len() {
        if sim.destroyed(r) || scenery.is_some_and(|s| s.unpickable(sim, r)) {
            continue;
        }
        let o = &sim.organizations[r];
        let survivors: Vec<usize> = sim.survivors(r).collect();
        let health: f32 = (survivors.iter())
            .map(|&u| match sim.max_health(u) {
                // One that can't be hurt is whole.
                most if most > 0.0 => sim.units[u].health / most,
                _ => 1.0,
            })
            .sum::<f32>()
            / survivors.len().max(1) as f32;
        let thing = |section| Thing {
            section,
            kind: "organization",
            template: o.template.to_string(),
            id: o.id,
            index: r,
            kingdom: o.owner,
            at: sim.centre(r),
            units: Some(survivors.len()),
            health,
            moving: survivors.iter().any(|&u| sim.units[u].moving()),
            last_seen: None,
            relation: relation(o.owner).filter(|_| section != "mine"),
            formation: None,
            glance: None,
            orders: None,
            selectable: true,
        };
        let shows = fog.is_none_or(|f| f.shows_organization(sim, r));
        if Some(o.owner) == player {
            mine.push(thing("mine"));
        } else if shows {
            seen.push(thing("seen"));
        }
    }
    [mine, seen, known].concat()
}

/// An order a grid button gives, as a command's orders name it: the order,
/// such as `recruit`, or `order` for an action of its own, what it takes,
/// such as the template, if anything, and why it can't be given now, if it
/// can't.
struct Given {
    order: &'static str,
    what: Option<String>,
    why: Option<String>,
}

/// The order the grid's `offer` gives; none for what orders nothing. A
/// recruit that's delivered to a place is `recruit_at`, as `recruit` with
/// an `at`.
fn given(offer: crate::actions::Offered) -> Option<Given> {
    use crate::actions::{Entry, Menu};
    let crate::actions::Offered {
        entry,
        name,
        why,
        delivered,
    } = offer;
    // What follows `action.` and the menu's command.
    let what = name.splitn(3, '.').nth(2).map(String::from);
    let order = match entry {
        Entry::Open(Menu::Research) | Entry::Research(_) => "research",
        Entry::Open(Menu::Build) | Entry::Build(_) => "build",
        Entry::Open(Menu::Location) => "recruit_at",
        Entry::Recruit(_) if delivered => "recruit_at",
        Entry::Open(_) | Entry::Recruit(_) => "recruit",
        // Neither orders anything.
        Entry::Cancel | Entry::CommandAll => return None,
        // The allies' are the side's, whatever is selected.
        Entry::TeamCommands
        | Entry::AllAllies
        | Entry::Ally(_)
        | Entry::Team(_)
        | Entry::TeamCancel => return None,
        _ => {
            let what = name.strip_prefix("action.").map(String::from);
            return Some(Given {
                order: "order",
                what,
                why,
            });
        }
    };
    Some(Given { order, what, why })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_buttons_are_given_as_a_turn_s_orders() {
        use crate::actions::{Entry, Menu, Offered};
        let given = |entry, name: &str, why: Option<&str>| {
            let delivered = name.starts_with("action.recruit-location.");
            let g = given(Offered {
                entry,
                name: name.into(),
                why: why.map(String::from),
                delivered,
            })?;
            Some((g.order, g.what, g.why))
        };
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            given(Entry::Order(0), "action.hq-attach", None),
            Some(("order", some("hq-attach"), None))
        );
        assert_eq!(
            given(
                Entry::Recruit(0),
                "action.recruit-location.usa-truck-supply",
                Some("Need 150")
            ),
            Some(("recruit_at", some("usa-truck-supply"), some("Need 150")))
        );
        assert_eq!(
            given(Entry::Build(0), "action.construct.usa-bunker", None),
            Some(("build", some("usa-bunker"), None))
        );
        // A menu that can't be opened stands for all of it.
        assert_eq!(
            given(Entry::Open(Menu::Deploy), "action.recruit", Some("Packing")),
            Some(("recruit", None, some("Packing")))
        );
        assert!(given(Entry::Cancel, "action.cancel", None).is_none());
        assert!(given(Entry::TeamCommands, "action.team", None).is_none());
    }

    fn playing() -> World {
        let mut world = World::new();
        world.insert_resource(Sim(crate::orders::testing::fresh()));
        world.insert_resource(Local(Some(1)));
        world.init_resource::<Said>();
        world
    }

    #[test]
    fn a_tooltip_says_its_rows_as_words() {
        let tip = crate::actions::Tip {
            title: crate::ui::Marked {
                before: "Supply ".into(),
                key: "T".into(),
                after: "ruck".into(),
            },
            table: vec![crate::actions::Row {
                label: "Cost:".into(),
                amounts: vec![crate::actions::Quantity {
                    glyph: None,
                    icon: None,
                    amount: 300.0,
                    sign: Default::default(),
                    resource: "Money".into(),
                }],
            }],
            notes: vec!["Resupplies regiments.".into()],
            ..Default::default()
        };
        let told = Tooltip::of(&tip);
        assert_eq!(told.title, "Supply Truck");
        assert_eq!(told.rows, ["Cost: 300 Money"]);
        assert_eq!(told.notes, ["Resupplies regiments."]);
    }

    #[test]
    fn the_players_things_come_before_others_in_sight() {
        let seen = things(&playing());
        let seen: Vec<_> = (seen.iter())
            .map(|t| (t.section, t.id, t.kingdom, t.at))
            .collect();
        assert_eq!(
            seen,
            [("mine", 1, 1, [10.0, 10.0]), ("seen", 3, 2, [10.0, 20.0])]
        );
    }

    #[test]
    fn what_cant_be_selected_isnt_surveyed() {
        const HQ: u32 = 51;
        let mut world = playing();
        world.insert_resource(Sim(crate::orders::testing::with_hq(1)));
        for (targetable, section) in [(true, "mine"), (true, "seen"), (false, "")] {
            let building = &mut world.resource_mut::<Sim>().0.buildings[0];
            building.fighter.targetable = targetable;
            building.owner = if section == "seen" { 2 } else { 1 };
            let listed = things(&world).into_iter().find(|t| t.id == HQ);
            assert_eq!(listed.map_or("", |t| t.section), section);
            assert_eq!(knows(&world, HQ), targetable);
        }
        assert!(shown(&world).iter().all(|t| t.id != HQ));
        // One that's in the way is still shown on the plans.
        world.resource_mut::<Sim>().0.buildings[0].obstacle = Some(tgmap::Obstacle {
            position: [20.0, 20.0],
            facing: [0.0, -1.0],
            shape: tgdata::Shape::Circle { radius: 2.0 },
            soft: tgdata::Shape::Circle { radius: 2.0 },
        });
        assert!(shown(&world).iter().any(|t| t.id == HQ));
        assert!(!knows(&world, HQ));
    }

    /// What the player's organization 0 can be ordered to do.
    fn ordered_to(world: &mut World) -> Offers {
        let things = things(world);
        let mine = ordered(world, things, true).swap_remove(0);
        mine.orders.expect("the player's")
    }

    #[test]
    fn a_builder_says_what_it_can_build_with_no_menu_open() {
        let mut world = playing();
        let mut rules = tgsim::Rules::default();
        let bunker = tgmap::Building {
            id: 0,
            template: "usa_bunker".into(),
            owner: 0,
            position: [0.0, 0.0],
            facing: [0.0, -1.0],
            fighter: Default::default(),
            health: 1.0,
            zone: None,
            members: Vec::new(),
            obstacle: None,
            deploy: None,
            organization: None,
            awake: false,
            stockpile: 0.0,
            states: Vec::new(),
            uncommanded: false,
        };
        rules.buildable.insert("usa_bunker".into(), bunker);
        let mut sim = crate::orders::testing::fresh_by(rules);
        sim.units[0].fighter = Some(Default::default());
        world.insert_resource(Sim(sim));
        world.insert_resource(crate::actions::Looks::bare());
        world.init_resource::<crate::control_groups::ControlGroups>();
        world.init_resource::<crate::keys::Bindings>();
        world.init_resource::<Orders>();
        let construct = "construct".to_string();
        let offers = ordered_to(&mut world);
        assert!(offers.action.contains(&"move".to_string()));
        assert!(offers.build.is_empty() && !offers.action.contains(&construct));
        let unit = &mut world.resource_mut::<Sim>().0.units[0];
        unit.fighter.as_mut().unwrap().builds = vec!["usa_bunker".into()];
        let offers = ordered_to(&mut world);
        assert_eq!(offers.build, ["usa-bunker"]);
        assert!(!offers.action.contains(&construct));
    }

    #[test]
    fn the_players_things_say_how_they_stand() {
        const HQ: u32 = 51;
        let mut world = playing();
        let mut sim = crate::orders::testing::with_hq(1);
        sim.organizations[0].hq = sim.hq_of(0);
        sim.organizations[0].morale_max = 4.0;
        sim.organizations[0].morale = 1.0;
        sim.organizations[0].in_supply = false;
        sim.buildings[0].fighter.targetable = true;
        world.insert_resource(Sim(sim));
        world.insert_resource(crate::object_display::Looks {
            state_names: [("mind_resting".into(), "Resting".to_string())].into(),
            ..Default::default()
        });
        let all = things(&world);
        let all = ordered(&mut world, all, false);
        let glance = |id| all.iter().find(|t| t.id == id).unwrap().glance.clone();
        let squad = glance(1).unwrap();
        assert_eq!(squad.doing, "Resting");
        assert_eq!(squad.morale, Some(0.25));
        assert!(squad.out_of_supply);
        // By the building's id, which is what a survey lists.
        assert_eq!(squad.hq, Some(HQ));
        assert!(glance(HQ).is_some());
        // Another side's says nothing of the kind.
        assert_eq!(glance(3), None);
    }

    #[test]
    fn a_building_unpacked_again_says_how_it_stands_now() {
        const HQ: u32 = 51;
        let mut world = playing();
        let mut sim = crate::orders::testing::with_hq(1);
        sim.buildings[0].fighter.targetable = true;
        // What packed is kept, and what unpacks takes its id.
        let mut again = sim.buildings[0].clone();
        again.unpacked_from = Some(0);
        sim.buildings[0].state = tgsim::State::Packed(0.0, 0);
        sim.buildings.push(again);
        world.insert_resource(Sim(sim));
        world.insert_resource(crate::object_display::Looks {
            state_names: [("mind_resting".into(), "Resting".to_string())].into(),
            ..Default::default()
        });
        let all: Vec<_> = things(&world).into_iter().filter(|t| t.id == HQ).collect();
        assert_eq!(all.len(), 1);
        let now = ordered(&mut world, all, false).remove(0).glance;
        assert_eq!(now.unwrap().doing, "Resting");
    }

    #[test]
    fn a_look_says_how_the_match_came_out_only_once_its_over() {
        let mut world = playing();
        world.insert_resource(Selection::Nothing);
        let look = Look::of(&mut world, false).unwrap();
        assert_eq!(look.outcome, None);
        world.resource_mut::<Sim>().0.over = true;
        let look = Look::of(&mut world, false).unwrap();
        let ids: Vec<u32> = look.outcome.unwrap().iter().map(|k| k.id).collect();
        let players = &world.resource::<Sim>().0.sides.players;
        assert_eq!(ids, players.iter().map(|p| p.id).collect::<Vec<_>>());
    }

    #[test]
    fn an_objective_is_heard_as_it_comes_and_as_it_changes() {
        let mut app = App::new();
        app.insert_resource(Sim(crate::orders::testing::fresh()));
        app.insert_resource(Local(Some(1)));
        app.init_resource::<Said>();
        app.add_message::<crate::subtitles::PanelOnly>();
        app.add_systems(Update, hear);
        let heard = |app: &mut App| {
            app.update();
            let said = &mut app.world_mut().resource_mut::<Said>().unsent;
            std::mem::take(said)
                .iter()
                .map(|h| serde_json::to_string(h).unwrap())
                .collect::<Vec<_>>()
        };
        let objectives = |app: &mut App, f: &dyn Fn(&mut tgsim::Objectives)| {
            let mut sim = app.world_mut().resource_mut::<Sim>();
            f(sim.0.objectives.entry(1).or_default());
        };
        objectives(&mut app, &|o| o.give("take", "Take the town", true, true));
        assert_eq!(
            heard(&mut app),
            [
                r#"{"event":"objective","at":0.0,"name":"take","standing":"active","text":"Take the town"}"#
            ]
        );
        assert!(heard(&mut app).is_empty());
        objectives(&mut app, &|o| {
            o.settle("take", tgsim::Standing::Completed);
        });
        assert_eq!(
            heard(&mut app),
            [
                r#"{"event":"objective","at":0.0,"name":"take","standing":"completed","text":"Take the town"}"#
            ]
        );
    }

    #[test]
    fn a_message_says_what_it_is_about() {
        let sim = crate::orders::testing::fresh();
        let message = heard(
            &sim,
            "COMPANY_RECRUITED",
            "Squad recruited",
            Some(About::Organization(0)),
        );
        assert_eq!(
            serde_json::to_string(&message).unwrap(),
            r#"{"event":"message","at":0.0,"kind":"company_recruited","about":1,"text":"Squad recruited"}"#
        );
        assert_eq!(
            serde_json::to_string(&heard(&sim, "TUTORIAL", "Welcome", None)).unwrap(),
            r#"{"event":"message","at":0.0,"kind":"tutorial","text":"Welcome"}"#
        );
    }
}
