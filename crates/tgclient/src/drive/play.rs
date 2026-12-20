//! The match itself: its kingdoms and outcome, what's on the map, and the
//! orders and cheats given there.

use bevy::prelude::*;
use tgrender::camera::RtsCamera;
use tgrender::space::map_point;

use crate::lobby::Lineup;
use crate::{Loaded, Local, Orders, Raising, Selection, Sim};
use tgdata::Id;
use tgsim::Action;

use super::cheats::{Reply, number, usage};

/// Turns the sun's colours to the preset `preset` names at once, as a
/// trigger would.
pub(super) fn sun(world: &mut World, preset: &str) -> Result<(), String> {
    let game = world.resource::<Loaded>().game.clone();
    let presets = game.sun_presets();
    let id = Id::from(preset);
    if presets.iter().all(|p| p.ids.as_ref() != Some(&id)) {
        let ids = presets.iter().filter_map(|p| p.ids.as_ref());
        let ids = ids.map(Id::to_string).collect::<Vec<_>>().join(" ");
        return Err(format!("no lighting preset \"{id}\"; there are {ids}"));
    }
    let sim = &mut world.resource_mut::<Sim>().0;
    let at = sim.time;
    (sim.triggers.suns).push(tgsim::SunChange {
        sun: id,
        at,
        seconds: 0.0,
    });
    Ok(())
}

/// How far a match has played, and its hash, which copies of a match
/// share while they've played out the same way.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct Recorded {
    pub(crate) steps: u64,
    pub(crate) orders: usize,
    pub(crate) hash: String,
}

/// How far the match has played; given a file, keeps the match so far
/// there as a film, for tgserver to play again.
pub(crate) fn recorded(world: &World, file: Option<&str>) -> Result<Recorded, String> {
    let sim = &world.resource::<Sim>().0;
    let given = world.resource::<Orders>();
    let record = given.record();
    let orders = (record.given.iter())
        .filter(|g| matches!(g.action, Action::Order { .. }))
        .count();
    if let Some(file) = file {
        let film = tghost::Film {
            setup: given.setup().clone(),
            record: record.clone(),
        };
        film.write(std::path::Path::new(file))?;
    }
    Ok(Recorded {
        steps: sim.steps,
        orders,
        hash: format!("{:016x}", sim.hash()),
    })
}

/// The player a word names, by name or id.
pub(crate) fn kingdom(sim: &tgsim::World, word: &str) -> Result<u32, String> {
    let players = &sim.sides.players;
    players
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(word) || word.parse() == Ok(p.id))
        .map(|p| p.id)
        .ok_or_else(|| format!("no kingdom {word:?}; {}", kingdoms(sim)))
}

/// The map's kingdoms.
fn kingdoms(sim: &tgsim::World) -> String {
    let names: Vec<String> = (sim.sides.players.iter())
        .map(|p| format!("\"{}\" ({})", p.name, p.id))
        .collect();
    format!("kingdoms: {}", names.join(", "))
}

/// Whether the match is over, and how it's come out for each side.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct Outcome {
    pub(crate) over: bool,
    pub(crate) kingdoms: Vec<Came>,
}

/// How the match has come out for a kingdom.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct Came {
    pub(crate) name: String,
    pub(crate) id: u32,
    /// playing, won or lost.
    pub(crate) outcome: &'static str,
}

impl Outcome {
    pub(crate) fn of(sim: &tgsim::World) -> Outcome {
        let kingdoms = sim.sides.players.iter().map(|p| Came {
            name: p.name.clone(),
            id: p.id,
            outcome: match sim.outcome(p.id) {
                tgsim::Outcome::Playing => "playing",
                tgsim::Outcome::Won => "won",
                tgsim::Outcome::Lost => "lost",
            },
        });
        Outcome {
            over: sim.over,
            kingdoms: kingdoms.collect(),
        }
    }
}

/// Saves the match to `file`, as the game menu's Save would.
pub(super) fn save(world: &World, file: &str) -> Result<(), String> {
    let file = std::path::Path::new(file);
    crate::saves::game_menu::save_as(world, file).map_err(|e| format!("{}: {e}", file.display()))
}

/// What a kingdom has: money, each resource's net a minute, experience
/// for special operations if it gathers any, and the same after what the
/// button hovered buys.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct Resources {
    #[serde(flatten)]
    pub(crate) economy: Economy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) experience: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) after: Option<Economy>,
}

/// Money, and each resource's net a minute, by its id.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct Economy {
    pub(crate) money: f32,
    pub(crate) net: Vec<Net>,
}

/// What a resource gains, or loses, a minute.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct Net {
    pub(crate) resource: String,
    pub(crate) per_minute: f32,
}

impl Economy {
    fn of(stockpile: f32, balance: &tgsim::Balance) -> Economy {
        let net = balance.net.iter().map(|(id, net)| Net {
            resource: id.to_string(),
            per_minute: net,
        });
        Economy {
            money: stockpile,
            net: net.collect(),
        }
    }
}

impl Resources {
    /// What `player` has, with what the hovered button would leave only
    /// for the kingdom played.
    pub(crate) fn of(world: &World, player: u32) -> Resources {
        let sim = &world.resource::<Sim>().0;
        let preview = world.get_resource::<crate::resource_bar::Preview>();
        let after = preview.filter(|_| playing(world).ok() == Some(player));
        Resources {
            economy: Economy::of(sim.stockpile(player), &sim.balance(player)),
            experience: sim.experience(player),
            after: (after.and_then(|p| p.after(sim, player)))
                .map(|(stockpile, balance)| Economy::of(stockpile, &balance)),
        }
    }
}

/// A trigger of the map, and where it stands.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct Trigger {
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) active: bool,
    pub(crate) repeats: bool,
    /// How many times it's run.
    pub(crate) runs: u32,
    /// The game time it last ran at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) last_ran: Option<f32>,
    /// Its events, conditions and effects, a line each, when asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) lines: Option<Vec<String>>,
}

/// The map's triggers, or given one's id, that one with its events,
/// conditions and effects.
pub(crate) fn triggers(sim: &tgsim::World, id: Option<u32>) -> Result<Vec<Trigger>, String> {
    let triggers = &sim.triggers;
    let of = |t: usize, full: bool| {
        let (trigger, switch) = (&triggers.list()[t], &triggers.switches[t]);
        Trigger {
            id: trigger.id,
            name: trigger.name.clone(),
            active: switch.active,
            repeats: trigger.repeats,
            runs: switch.runs,
            last_ran: switch.last_ran,
            lines: full.then(|| trigger.lines().collect()),
        }
    };
    let all = 0..triggers.list().len();
    match id {
        None => Ok(all.map(|t| of(t, false)).collect()),
        Some(id) => {
            let t = (triggers.list().iter())
                .position(|t| t.id == id)
                .ok_or_else(|| format!("no trigger {id}"))?;
            Ok(vec![of(t, true)])
        }
    }
}

/// A building, organization or flare on the map, whether the player can
/// see it or not.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct Object {
    /// building, organization or flare.
    pub(crate) kind: &'static str,
    pub(crate) template: String,
    pub(crate) id: u32,
    pub(crate) kingdom: u32,
    pub(crate) at: [f32; 2],
    /// Whether any of an organization's members is moving.
    pub(crate) moving: bool,
}

/// The buildings, organizations and flares still on the map.
pub(crate) fn objects(sim: &tgsim::World) -> Vec<Object> {
    let object = |kind, template: &tgdata::Id, id, kingdom, at| Object {
        kind,
        template: template.to_string(),
        id,
        kingdom,
        at,
        moving: false,
    };
    let buildings = (sim.buildings.iter())
        .filter(|b| !b.gone())
        .map(|b| object("building", &b.template, b.id, b.owner, b.position));
    let organizations = (0..sim.organizations.len())
        .filter(|&r| !sim.destroyed(r))
        .map(|r| {
            let o = &sim.organizations[r];
            Object {
                moving: sim.survivors(r).any(|u| sim.units[u].moving()),
                ..object("organization", &o.template, o.id, o.owner, sim.centre(r))
            }
        });
    let flares = (sim.flares.iter()).map(|f| {
        let at = sim.flare_position(f);
        object("flare", &f.template, f.id, f.owner, at)
    });
    buildings.chain(organizations).chain(flares).collect()
}

/// Where to point at the thing with `id` for a click on it to land on it:
/// a building's place, or for an organization the place of its member
/// nearest its centre.
pub(super) fn thing_at(sim: &tgsim::World, id: u32) -> Result<[f32; 2], String> {
    piece(sim, id)
        .map(|piece| match piece {
            tgsim::Piece::Building(b) => sim.buildings[b].position,
            tgsim::Piece::Organization(r) => {
                let centre = sim.centre(r);
                let away = |u: &usize| {
                    let [x, y] = sim.units[*u].position;
                    (x - centre[0]).powi(2) + (y - centre[1]).powi(2)
                };
                let nearest = sim.survivors(r).min_by(|a, b| away(a).total_cmp(&away(b)));
                nearest.map_or(centre, |u| sim.units[u].position)
            }
        })
        .ok_or_else(|| format!("nothing on the map is {id}"))
}

/// The building or organization with `id`, if it's still there.
pub(super) fn piece(sim: &tgsim::World, id: u32) -> Option<tgsim::Piece> {
    let building = (0..sim.buildings.len())
        .find(|&b| !sim.buildings[b].gone() && sim.buildings[b].id == id)
        .map(tgsim::Piece::Building);
    let organization = || {
        (0..sim.organizations.len())
            .find(|&r| !sim.destroyed(r) && sim.organizations[r].id == id)
            .map(tgsim::Piece::Organization)
    };
    building.or_else(organization)
}

/// The units standing where they'd have no room were the match saved and
/// loaded: off the map or over ground closed to them. Nothing standing on
/// the map keeps a unit out ([objects#units-load-past-things]).
///
/// [objects#units-load-past-things]: ../../../../docs/spec/objects.toml
pub(super) fn stranded(sim: &tgsim::World) -> Vec<Stranded> {
    (sim.stranded().into_iter())
        .filter_map(|(u, blocker)| {
            let tgsim::Blocker::Ground(tile) = blocker else {
                return None;
            };
            let unit = &sim.units[u];
            Some(Stranded {
                unit: unit.id,
                template: unit.template.to_string(),
                organization: sim.organizations[unit.organization].id,
                at: unit.position,
                tile: [tile.x, tile.y],
            })
        })
        .collect()
}

/// A unit standing on ground it can't cross.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(super) struct Stranded {
    unit: u32,
    template: String,
    organization: u32,
    at: [f32; 2],
    /// The tile it's closed out of.
    tile: [i32; 2],
}

/// Has a kingdom win or lose the match, as a map's triggers can.
pub(crate) fn decide(world: &mut World, kingdom: u32, won: bool) -> Result<Outcome, String> {
    act(
        world,
        match won {
            true => Action::Win(kingdom),
            false => Action::Lose(kingdom),
        },
    )?;
    Ok(Outcome::of(&world.resource::<Sim>().0))
}

/// Plays as the kingdom with id `kingdom` from here on, with nothing of
/// the last one's selected.
pub(crate) fn play_as(world: &mut World, kingdom: u32) {
    world.resource_mut::<Local>().0 = Some(kingdom);
    if let Some(mut lineup) = world.get_resource_mut::<Lineup>() {
        lineup.seat(Some(kingdom));
    }
    (world.resource_mut::<Selection>()).retain_organizations(|_| false);
}

/// An organization [`raise`] raised.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct Raised {
    pub(crate) template: String,
    pub(crate) id: u32,
    pub(crate) units: usize,
    pub(crate) at: [f32; 2],
}

/// Raises an organization of `template` at `at`, or where the camera
/// points, for `owner`, or the kingdom played, facing the way the camera
/// looks so it's seen from behind.
pub(crate) fn raise(
    world: &mut World,
    template: &str,
    at: Option<[f32; 2]>,
    owner: Option<u32>,
) -> Result<Raised, String> {
    let (focus, yaw) = {
        let cam = world
            .query::<&RtsCamera>()
            .single(world)
            .map_err(|_| "no camera")?;
        (map_point(cam.focus), cam.yaw)
    };
    let position = at.unwrap_or(focus);
    let owner = owner
        .or(world.resource::<Local>().0)
        .ok_or("nobody to raise it for")?;
    let facing = [-yaw.sin(), yaw.cos()];
    // Only for what it says of a template that can't be raised.
    let raising = &world.resource::<Raising>().0;
    raising.raise(template, 0, owner, position, facing)?;
    let template = Id::from(template);
    let before = world.resource::<Sim>().0.organizations.len();
    let raise = Action::Raise {
        template: template.clone(),
        owner,
        at: position,
        facing,
    };
    act(world, raise)?;
    let sim = &world.resource::<Sim>().0;
    let raised = sim.organizations.get(before..).and_then(<[_]>::last);
    let organization = raised.ok_or_else(|| format!("{template} can't be raised"))?;
    Ok(Raised {
        template: organization.template.to_string(),
        id: organization.id,
        units: organization.units.len(),
        at: position,
    })
}

/// The side played here.
fn playing(world: &World) -> Result<u32, String> {
    (world.resource::<Local>().0).ok_or_else(|| "nobody to play".into())
}

/// What's said of a cheat tried in a match hosted elsewhere.
const HOSTED_HERE: &str = "only in a match hosted here";

/// Why the match's host wouldn't carry out `action` if asked from here,
/// if it wouldn't.
pub(super) fn barred(orders: &Orders, action: &Action) -> Result<(), String> {
    if orders.may(action) {
        return Ok(());
    }
    let watching = "the match's host takes nothing from those who only watch";
    Err(match (orders.players(), action) {
        _ if orders.gone() => "the match's host has gone".into(),
        _ if orders.waiting() => "the match's host has yet to begin it".into(),
        (Some([]), Action::Order { .. } | Action::Pause(_) | Action::Speed(_)) => watching.into(),
        (Some(players), Action::Order { .. }) => {
            let ids: Vec<String> = players.iter().map(u32::to_string).collect();
            let ids = ids.join(", ");
            format!("the match's host takes only the orders of kingdom {ids} from here")
        }
        _ => HOSTED_HERE.into(),
    })
}

/// Has the match do `action` at once, so that what follows finds it done,
/// which only a match hosted here does for what's outside its rules.
pub(crate) fn act(world: &mut World, action: Action) -> Result<(), String> {
    world.resource_scope(|world, mut orders: Mut<Orders>| {
        barred(&orders, &action)?;
        orders.act(action);
        crate::ticking::log_refused(orders.carry_out(&mut world.resource_mut::<Sim>().0));
        Ok(())
    })
}

/// Queues `command` from `player` for the next tick, as a click would.
pub(crate) fn give(world: &mut World, player: u32, command: tgsim::Command) -> Result<(), String> {
    world.resource_scope(|world, mut orders: Mut<Orders>| {
        let sim = &world.resource::<Sim>().0;
        let refused = |e| format!("refused: {e:?}");
        sim.check(player, &command).map_err(refused)?;
        let action = Action::Order { player, command };
        barred(&orders, &action)?;
        orders.act(action);
        Ok(())
    })
}

/// Gives the cheat `cheat` makes of its amount, the first of `args` (100
/// if not given) where `amount` says it takes one, as the player's own
/// order, after checking the kingdom the rest names:
/// script-commands#cheat-kingdom-argument.
pub(super) fn cheat(
    world: &mut World,
    name: &str,
    args: &[&str],
    amount: bool,
    cheat: fn(f32) -> tgsim::Cheat,
) -> Reply {
    let (given, rest) = match (amount, args) {
        (true, [amount, rest @ ..]) => (number(amount)?, rest),
        (true, []) => (100.0, args),
        (false, _) => (0.0, args),
    };
    let named = match rest {
        [] => None,
        [kingdom] => Some(*kingdom),
        _ => return Err(usage(name)),
    };
    let player = playing(world)?;
    if let Some(word) = named {
        let sim = &world.resource::<Sim>().0;
        let side = (sim.sides.players.iter())
            .find(|p| p.name.eq_ignore_ascii_case(word))
            .ok_or_else(|| format!("no kingdom {word:?}"))?;
        if side.independent {
            return Err(format!("{word} is independent"));
        }
    }
    // The kingdom named is only checked: the cheat is always the player's.
    give(world, player, tgsim::Command::Cheat(cheat(given)))?;
    Ok(String::new())
}

/// Plays the game on at once for `seconds` of game time, however far the
/// match's speed has each step go, answering with the game time reached.
pub(super) fn play_for(world: &mut World, seconds: f32) -> Result<f32, String> {
    if !(0.0..=super::wake::MOST).contains(&seconds) {
        return Err(format!("takes 0 to {} seconds", super::wake::MOST));
    }
    let mut orders = world.remove_resource::<Orders>().ok_or("no match")?;
    let mut selection = world.resource::<Selection>().clone();
    let mut watch = world.remove_resource::<super::watch::Watch>();
    let sim = &mut world.resource_mut::<Sim>().0;
    let until = sim.time + seconds - sim.step() / 2.0;
    while sim.time < until {
        let steps = sim.steps;
        crate::ticking::step_world(sim, &mut orders, &mut selection);
        // A host elsewhere that's sent no step holds it.
        if sim.steps == steps {
            break;
        }
        if let Some(watch) = &mut watch {
            watch.look(sim);
        }
    }
    if let Some(watch) = watch {
        world.insert_resource(watch);
    }
    world.insert_resource(orders);
    world.resource_mut::<Selection>().set_if_neq(selection);
    // A frame for the screen to catch up with the ticks, such as camera
    // moves they made, before a request after it.
    if let Some(mut driver) = world.get_resource_mut::<super::Driver>() {
        driver.settling = 1;
    }
    Ok(world.resource::<Sim>().0.time)
}

pub(super) fn destroy_selected(world: &mut World) -> Result<(), String> {
    let selected = world.resource::<Selection>().organizations().to_vec();
    if selected.is_empty() {
        return Err("nothing selected".into());
    }
    for r in selected {
        act(world, Action::Destroy(r))?;
    }
    world.resource_mut::<Selection>().clear();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triggers_lists_where_each_stands_and_shows_one_in_full() {
        use tgmap::triggers::{Element, Trigger};
        let mut sim = crate::orders::testing::fresh();
        assert_eq!(triggers(&sim, None), Ok(Vec::new()));
        let trigger = |id, name: &str, effects| Trigger {
            id,
            all_conditions: true,
            active: true,
            repeats: false,
            activation_time: 0.0,
            name: name.into(),
            comment: String::new(),
            next_element: 0,
            events: Vec::new(),
            conditions: Vec::new(),
            effects,
        };
        let init = Element {
            version: 4,
            name: "map_init".into(),
            id: 0,
            parameters: Vec::new(),
        };
        let map = tgmap::Triggers {
            version: 5,
            next_id: 9,
            triggers: vec![
                trigger(7, "Start", vec![init]),
                trigger(8, "Later", Vec::new()),
            ],
            variables: Vec::new(),
            legacy: None,
            unused_strings: Some(Vec::new()),
        };
        sim.triggers = tgsim::Triggers::new(Some(&map));
        sim.triggers.switches[0].active = false;
        sim.triggers.switches[0].runs = 1;
        sim.triggers.switches[0].last_ran = Some(0.0625);
        let listed = triggers(&sim, None).unwrap();
        let said: Vec<_> = (listed.iter())
            .map(|t| (t.id, t.name.as_str(), t.active, t.runs, t.last_ran))
            .collect();
        assert_eq!(
            said,
            [
                (7, "Start", false, 1, Some(0.0625)),
                (8, "Later", true, 0, None)
            ]
        );
        assert!(listed.iter().all(|t| t.lines.is_none()));
        let start = triggers(&sim, Some(7)).unwrap();
        assert_eq!(start.len(), 1);
        assert_eq!(start[0].lines, Some(vec!["effect map_init()".to_string()]));
        assert_eq!(triggers(&sim, Some(6)), Err("no trigger 6".into()));
    }

    /// A match of [`crate::orders::testing::fresh`] played as player 1, with
    /// a trigger, 7, that runs every 5 seconds.
    fn playing_on() -> World {
        use tgmap::triggers::{Element, Parameter, Trigger, Value};
        let parameter = |kind: &str, source: &str, value| Parameter {
            kind: kind.into(),
            source: source.into(),
            set: true,
            value,
            text: None,
        };
        let after = Element {
            version: 4,
            name: "activation_time".into(),
            id: 0,
            parameters: vec![
                parameter("ma_compare", "mi_compare", Value::Int(3)),
                parameter("ma_value", "mi_int", Value::Int(5)),
            ],
        };
        let every = Trigger {
            id: 7,
            all_conditions: true,
            active: true,
            repeats: true,
            activation_time: 0.0,
            name: "Every".into(),
            comment: String::new(),
            next_element: 0,
            events: Vec::new(),
            conditions: vec![after],
            effects: Vec::new(),
        };
        let map = tgmap::Triggers {
            version: 5,
            next_id: 8,
            triggers: vec![every],
            variables: Vec::new(),
            legacy: None,
            unused_strings: Some(Vec::new()),
        };
        let mut sim = crate::orders::testing::fresh();
        sim.triggers = tgsim::Triggers::new(Some(&map));
        let mut world = World::new();
        world.insert_resource(Sim(sim));
        world.insert_resource(Orders::default());
        world.insert_resource(Selection::default());
        world.insert_resource(Local(Some(1)));
        world
    }

    /// The cheats given in a match played as `kingdom_1`, of
    /// `kingdom_1` and `kingdom_2` and an independent `kingdom_9`.
    fn cheated(args: &[&str], amount: bool) -> Result<Vec<Action>, String> {
        let mut world = playing_on();
        let orders = Orders::hosting(
            Default::default(),
            world.resource::<Sim>().0.clone(),
            Some(1),
            "Player",
        );
        world.insert_resource(orders);
        let sim = &mut world.resource_mut::<Sim>().0;
        for (i, p) in sim.sides.players.iter_mut().enumerate() {
            p.name = format!("kingdom_{}", i + 1);
        }
        let mut independent = sim.sides.players[0].clone();
        (independent.id, independent.independent) = (9, true);
        independent.name = "kingdom_9".into();
        sim.sides.players.push(independent);
        cheat(&mut world, "money", args, amount, tgsim::Cheat::Money)?;
        let mut sim = world.remove_resource::<Sim>().unwrap();
        world.resource_mut::<Orders>().carry_out(&mut sim.0);
        Ok(crate::orders::testing::asked(
            world.resource::<Orders>().record(),
        ))
    }

    #[test]
    fn a_cheat_reads_its_amount_then_checks_the_kingdom_and_is_the_players() {
        let money = |amount| Action::Order {
            player: 1,
            command: tgsim::Command::Cheat(tgsim::Cheat::Money(amount)),
        };
        assert_eq!(cheated(&[], true), Ok(vec![money(100.0)]));
        assert_eq!(cheated(&["-2.5"], true), Ok(vec![money(-2.5)]));
        assert_eq!(cheated(&["500", "KINGDOM_2"], true), Ok(vec![money(500.0)]));
        assert_eq!(cheated(&["kingdom_2"], false), Ok(vec![money(0.0)]));
        assert!(
            cheated(&["kingdom_1"], true).is_err(),
            "the amount comes first"
        );
        assert!(
            cheated(&["5", "2"], true).is_err(),
            "a number names no kingdom"
        );
        assert!(
            cheated(&["5", "kingdom_9"], true).is_err(),
            "nor an independent one"
        );
        assert!(cheated(&["5", "kingdom_1", "x"], true).is_err());
    }

    #[test]
    fn advance_plays_on_and_says_when_it_has_got_to() {
        let mut world = playing_on();
        assert_eq!(play_for(&mut world, 5.0), Ok(5.0));
        assert_eq!(play_for(&mut world, 0.0), Ok(5.0));
        assert!(play_for(&mut world, 601.0).is_err());
        world.init_resource::<super::super::Driver>();
        play_for(&mut world, 1.0).unwrap();
        let driver = world.resource::<super::super::Driver>();
        assert!(driver.waiting(), "the next request waits a frame");
    }

    #[test]
    fn save_says_why_it_cant_write_a_file() {
        let world = playing_on();
        let dir = std::env::temp_dir().join("tgclient-drive-save");
        let file = dir.join("a.RSG");
        let said = save(&world, file.to_str().unwrap()).unwrap_err();
        assert!(said.starts_with(&format!("{}: ", file.display())), "{said}");
        assert!(!file.exists());
    }

    #[test]
    fn objects_lists_every_organization_and_whether_it_is_moving() {
        let mut sim = crate::orders::testing::fresh();
        let command = tgsim::Command::Move {
            organization: 0,
            to: [40.0, 10.0],
            facing: None,
        };
        sim.apply(1, command).unwrap();
        for _ in 0..4 {
            sim.tick();
        }
        let listed: Vec<_> = (objects(&sim).into_iter())
            .map(|o| (o.kind, o.template, o.id, o.kingdom, o.moving))
            .collect();
        assert_eq!(
            listed,
            [
                ("organization", "squad".into(), 1, 1, true),
                ("organization", "squad".into(), 3, 2, false)
            ]
        );
    }

    #[test]
    fn thing_at_finds_a_member_by_id() {
        let sim = crate::orders::testing::fresh();
        assert_eq!(thing_at(&sim, 3), Ok([10.0, 20.0]));
        assert_eq!(thing_at(&sim, 1), Ok([10.0, 10.0]));
        assert!(thing_at(&sim, 99).is_err());
    }

    #[test]
    fn stranded_lists_units_on_ground_they_cant_stand_on() {
        let mut sim = crate::orders::testing::fresh();
        assert_eq!(stranded(&sim), []);
        sim.units[0].shape = Some(tgdata::Shape::Circle { radius: 0.35 });
        let at = sim.units[0].position;
        sim.pathing.close(tgmap::Tile::at(at));
        let stranded = stranded(&sim);
        assert_eq!(stranded.len(), 1);
        assert_eq!(stranded[0].tile, [5, 5]);
    }
}
