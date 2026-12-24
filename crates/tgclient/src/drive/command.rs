//! Orders, such as moving or recruiting, and a command giving a list of
//! them: what a person playing gives in a few presses, each made of ordinary
//! [requests](super::requests) asked in turn, and reading only what `look`
//! says, so an order can do nothing a player couldn't and meets the same
//! refusals. They're asked from the MCP side, as a client would ask them,
//! and some look between their steps, such as for the menu a press opens.
//!
//! An order is done once its last press or click is taken. None waits to see
//! what comes of it: a later look shows how they went. A command plays a
//! paused match on before pressing anything, unless asked not to, as a
//! mission's triggers only follow presses made while it plays
//! ([triggers#script-heard-by-press]).
//!
//! [triggers#script-heard-by-press]: ../../../../docs/spec/triggers.toml

use serde::Deserialize;
use serde_json::{Value, json};

use super::requests::{Held, Mouse};
use crate::ui::slug;

/// The button that shows the formation buttons, where they're kept behind
/// one.
const PICKER: &str = "formation.picker";

/// A thing by its id, or the player's first of a template.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub(super) enum Thing {
    Id(u32),
    Template(String),
}

impl std::fmt::Display for Thing {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Thing::Id(id) => write!(f, "{id}"),
            Thing::Template(t) => write!(f, "{t}"),
        }
    }
}

/// Where an order goes: a place `[x, y]` in metres, a thing, or
/// `{"beside": thing}`, clear ground next to it.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub(super) enum Place {
    At([f32; 2]),
    Beside { beside: Thing },
    Thing(Thing),
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Place::At([x, y]) => write!(f, "{x} {y}"),
            Place::Beside { beside } => write!(f, "beside {beside}"),
            Place::Thing(thing) => write!(f, "{thing}"),
        }
    }
}

/// An order, as a [`Given`] says it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Order {
    /// Clicks the first thing and shift-clicks the rest, answering with the
    /// ids selected.
    Select { things: Vec<Thing> },
    /// Selects things and right-clicks a place or thing.
    Move { things: Vec<Thing>, to: Place },
    /// Selects things and presses an order's action button by its command,
    /// such as `guard` for `action.guard`, then clicks the target if given,
    /// for a button that waits for one.
    Action {
        action: String,
        things: Vec<Thing>,
        target: Option<Place>,
    },
    /// Has a building recruit a template from its menu, or deliver one to a
    /// place: a later look shows it out, with its id.
    Recruit {
        template: String,
        building: Thing,
        at: Option<Place>,
    },
    /// Has a builder put up a template at a place: a later look shows the
    /// site, with its id.
    Build {
        template: String,
        builder: Thing,
        at: Place,
    },
    /// Has a building research a technology from its menu.
    Research { technology: String, building: Thing },
    /// Selects organizations and presses the formation button for one of
    /// the formations they offer.
    Formation {
        formation: String,
        things: Vec<Thing>,
    },
}

/// Orders to give, and the rest a player can ask for beside them. The
/// camera is pointed, a scene skipped, the orders given in turn, a special
/// operation called in and what's asked explained, each as asked; a refused
/// one doesn't stop the rest. Each order may take a `why`, as the command
/// does, for a log.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Command {
    /// Plays a paused match on before anything's pressed, and leaves it
    /// playing. With false, a paused match stays paused: orders are taken
    /// and paid for, but your things only act on them once it plays on, and
    /// a mission sees only what's selected then: to select what one asks
    /// for, make that the last order and play on.
    #[serde(default = "resumes")]
    pub(super) resume: bool,
    #[serde(default)]
    pub(super) orders: Vec<Given>,
    /// A special operation to call in.
    #[serde(default)]
    pub(super) special: Option<Special>,
    /// Where to point the camera.
    #[serde(default)]
    pub(super) camera: Option<View>,
    /// Hurries on the scripted scene playing, as Escape does.
    #[serde(default)]
    pub(super) skip_scene: bool,
    /// Orders or special operations to read the tooltips of, such as what
    /// they cost, rather than give.
    #[serde(default)]
    pub(super) explain: Vec<Explained>,
    /// What the command is meant to do, for a log.
    #[serde(default)]
    pub(super) why: Option<String>,
}

fn resumes() -> bool {
    true
}

/// What some of the player's things are to do, in the words their
/// `orders` in `survey` give.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Given {
    /// What it's for: things by id, or one of yours by template.
    pub(super) things: Vec<Thing>,
    /// What they're to do: `select`, or one of their `orders`, such as
    /// `move`, `kill`, `unpack`, `recruit`, `research`, `build` or
    /// `formation`.
    #[serde(rename = "do")]
    pub(super) act: String,
    /// What it takes, for `recruit`, `research`, `build` and `formation`:
    /// the template, technology or formation.
    #[serde(default)]
    pub(super) what: Option<String>,
    /// Where it goes, for what takes a place or a thing, such as `move`,
    /// `unpack` or `build`; and for `recruit`, where what's in
    /// `recruit_at` is delivered.
    #[serde(default)]
    pub(super) at: Option<Place>,
}

impl Given {
    /// The order it gives.
    pub(super) fn order(&self) -> Result<Order, Value> {
        let things = self.things.clone();
        let act = &self.act;
        let what = || (self.what.clone()).ok_or_else(|| bad(format!("{act} takes a `what`")));
        let at = || (self.at.clone()).ok_or_else(|| bad(format!("{act} takes an `at`")));
        let one = || match things.as_slice() {
            [one] => Ok(one.clone()),
            _ => Err(bad(format!("{act} is for one thing"))),
        };
        Ok(match act.as_str() {
            "select" => Order::Select { things },
            "move" => Order::Move { to: at()?, things },
            "kill" => Order::Action {
                action: "kill".into(),
                target: Some(at()?),
                things,
            },
            "recruit" => Order::Recruit {
                template: what()?,
                building: one()?,
                at: self.at.clone(),
            },
            "research" => Order::Research {
                technology: what()?,
                building: one()?,
            },
            "build" => Order::Build {
                template: what()?,
                builder: one()?,
                at: at()?,
            },
            "formation" => Order::Formation {
                formation: what()?,
                things,
            },
            action => Order::Action {
                action: action.into(),
                things,
                target: self.at.clone(),
            },
        })
    }
}

/// A special operation the side calls in, by its id as `survey`'s
/// `special` lists it, on a thing or place where it takes one.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Special {
    pub(super) op: String,
    #[serde(default)]
    pub(super) at: Option<Place>,
}

/// Where to point the camera: at a place or thing, zoomed from 0, all the
/// way out, to 1, all the way in, and tilted a pitch in degrees down.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct View {
    #[serde(default)]
    pub(super) at: Option<Place>,
    #[serde(default)]
    pub(super) zoom: Option<f32>,
    #[serde(default)]
    pub(super) pitch: Option<f32>,
}

/// What to explain: an order as a command gives it, or a special operation.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub(super) enum Explained {
    Order(Given),
    Special { special: String },
}

impl Command {
    /// A command from a call's arguments, which may give each order a `why`.
    pub(super) fn read(mut arguments: Value) -> Result<Command, Value> {
        if let Some(Value::Array(orders)) = arguments.get_mut("orders") {
            for order in orders.iter_mut().filter_map(Value::as_object_mut) {
                order.remove("why");
            }
        }
        let command: Command = serde_json::from_value(arguments).map_err(|e| bad(e.to_string()))?;
        for command in &command.orders {
            command.order()?;
        }
        Ok(command)
    }
}

fn bad(why: String) -> Value {
    json!({"error": "bad_request", "why": why})
}

/// A refusal of the order's own, not the game's: what it did didn't show.
fn failed(why: impl Into<String>) -> Value {
    json!({"error": "not_done", "why": why.into()})
}

/// What asks the game's requests: an `ok`'s value, or the refusal.
pub(super) trait Asks {
    fn ask(&self, request: Value) -> Result<Value, Value>;
}

/// Carries orders out by asking for what a player would do.
pub(super) struct Player<'a> {
    pub(super) game: &'a dyn Asks,
}

impl Player<'_> {
    fn ask(&self, request: &str, mut fields: Value) -> Result<Value, Value> {
        fields["request"] = request.into();
        self.game.ask(fields)
    }

    /// What the screen shows, without what each thing can be ordered to
    /// do, which an order checking how things stand doesn't need.
    fn look(&self) -> Result<Value, Value> {
        self.ask("look", json!({"brief": true}))
    }

    /// The order carried out, answering with what it found, if anything.
    /// One refused is left aiming nothing.
    pub(super) fn give(&self, order: &Order) -> Result<Value, Value> {
        self.carry_out(order).inspect_err(|_| self.call_off())
    }

    /// Calls off what's still being aimed, as a player would, by a right
    /// click ([commands#click-ends-command]): the next order's first click
    /// would go to it otherwise. What was refused matters more than whether
    /// this is, so it says nothing.
    ///
    /// [commands#click-ends-command]: ../../../../docs/spec/commands.toml
    fn call_off(&self) {
        let Ok(seen) = self.look() else { return };
        if seen["aiming"] == true {
            // Anywhere on the map does.
            let on = json!({"map": seen["camera"]["at"]});
            let _ = self.ask(
                "click",
                json!({"mouse": Mouse::Right, "held": [], "on": on}),
            );
        }
    }

    fn carry_out(&self, order: &Order) -> Result<Value, Value> {
        match order {
            Order::Select { things } => Ok(json!(self.select(things)?)),
            Order::Move { things, to } => {
                let selected = self.select(things)?;
                self.click_on(Mouse::Right, to, &[])?;
                Ok(json!(selected))
            }
            Order::Action {
                action,
                things,
                target,
            } => self.order(action, things, target.as_ref()),
            Order::Recruit {
                template,
                building,
                at,
            } => self.recruit(template, building, at.as_ref()),
            Order::Build {
                template,
                builder,
                at,
            } => self.build(template, builder, at),
            Order::Research {
                technology,
                building,
            } => {
                self.select(std::slice::from_ref(building))?;
                self.choose("action.research", &slug(technology))?;
                Ok(Value::Null)
            }
            Order::Formation { formation, things } => self.formation(formation, things),
        }
    }

    /// Carries out a command, answering with how each part went, each `ok`
    /// with what it found or `refused`.
    pub(super) fn take(&self, command: &Command) -> Value {
        let result = |done: Result<Value, Value>| match done {
            Ok(ok) => json!({"ok": ok}),
            Err(refused) => json!({"refused": refused}),
        };
        let mut out = serde_json::Map::new();
        if command.resume
            && let Err(refused) = self.ask("pause", json!({"state": false}))
        {
            out.insert("resume".into(), json!({"refused": refused}));
        }
        if let Some(view) = &command.camera {
            out.insert("camera".into(), result(self.camera(view)));
        }
        if command.skip_scene {
            let skipped = self.ask("skip_scene", json!({}));
            out.insert("skip_scene".into(), result(skipped));
        }
        let orders = (command.orders.iter()).map(|given| {
            let mut done = result(given.order().and_then(|o| self.give(&o)));
            done["do"] = json!(given.act);
            done
        });
        out.insert("orders".into(), orders.collect());
        if let Some(special) = &command.special {
            let called_in = self.special(special).inspect_err(|_| self.call_off());
            out.insert("special".into(), result(called_in));
        }
        if !command.explain.is_empty() {
            let tips = command.explain.iter().map(|e| result(self.explain(e)));
            out.insert("explained".into(), tips.collect());
        }
        Value::Object(out)
    }

    fn camera(&self, View { at, zoom, pitch }: &View) -> Result<Value, Value> {
        let at = at.as_ref().map(|at| self.place(at)).transpose()?;
        let mut fields = json!({});
        for (key, value) in [
            ("at", json!(at)),
            ("zoom", json!(zoom)),
            ("pitch", json!(pitch)),
        ] {
            if !value.is_null() {
                fields[key] = value;
            }
        }
        self.ask("camera", fields)
    }

    /// Calls in a special operation, on its target if it takes one.
    fn special(&self, special: &Special) -> Result<Value, Value> {
        let op = slug(&special.op);
        if let Some(why) = self.look()?["special"]["cannot"][&op].as_str() {
            return Err(json!({"error": "dimmed", "why": why}));
        }
        self.press(&crate::special_ops::called(&op), Mouse::Left)?;
        // One used at once, with no target to aim at, takes no click.
        let aiming = self.look()?["aiming"] == true;
        match &special.at {
            Some(at) if aiming => self.aim_at(at),
            None if aiming => Err(failed(format!("{} takes an `at`", special.op))),
            _ => Ok(Value::Null),
        }
    }

    /// What the tooltip of the button for an order or special operation
    /// says, such as what it costs, with what the order's for selected.
    fn explain(&self, explained: &Explained) -> Result<Value, Value> {
        let button = match explained {
            Explained::Special { special } => crate::special_ops::called(special),
            Explained::Order(command) => {
                self.select(&command.things)?;
                self.shown(command)?
            }
        };
        self.ask("hover", json!({"button": button}))?;
        let tip = self.look()?["tip"].take();
        self.ask("hover", json!({}))?;
        Ok(tip)
    }

    /// The button that gives `command` to what's selected, put on screen:
    /// its menu opened, or the formations shown, where it's in one.
    fn shown(&self, command: &Given) -> Result<String, Value> {
        let act = &command.act;
        let what = || {
            let what = command.what.as_deref();
            what.map(slug)
                .ok_or_else(|| bad(format!("{act} takes a `what`")))
        };
        let entry = |menu: &str| -> Result<String, Value> {
            let button = format!("{menu}.{}", what()?);
            if !self.buttons()?.contains(&button) {
                self.back_out(menu)?;
                self.press(menu, Mouse::Left)?;
            }
            Ok(button)
        };
        match act.as_str() {
            "recruit" if command.at.is_some() => entry("action.recruit-location"),
            "recruit" => entry("action.recruit"),
            "research" => entry("action.research"),
            "build" => entry("action.construct"),
            "formation" => self.formations_shown(&what()?),
            act => {
                let button = format!("action.{}", slug(act));
                self.back_out(&button)?;
                Ok(button)
            }
        }
    }

    /// The button for `formation`, shown where the formations are kept
    /// behind a button of their own.
    fn formations_shown(&self, formation: &str) -> Result<String, Value> {
        let button = format!("formation.{formation}");
        let buttons = self.buttons()?;
        if !buttons.contains(&button) && buttons.iter().any(|b| b == PICKER) {
            self.press(PICKER, Mouse::Left)?;
        }
        Ok(button)
    }

    fn select(&self, things: &[Thing]) -> Result<Vec<u32>, Value> {
        let (first, rest) = things.split_first().ok_or_else(|| failed("select what?"))?;
        self.click_on(Mouse::Left, &Place::Thing(first.clone()), &[])?;
        for other in rest {
            self.click_on(Mouse::Left, &Place::Thing(other.clone()), &[Held::Shift])?;
        }
        let selected = self.look()?["selected"].take();
        let selected: Vec<u32> = serde_json::from_value(selected).unwrap_or_default();
        if selected.is_empty() {
            return Err(failed(format!(
                "clicking {} selected nothing",
                words(things)
            )));
        }
        let missed: Vec<&Thing> = (things.iter())
            .filter(|t| matches!(t, Thing::Id(id) if !selected.contains(id)))
            .collect();
        if !missed.is_empty() {
            let missed: Vec<String> = missed.iter().map(|t| t.to_string()).collect();
            let selected: Vec<String> = selected.iter().map(u32::to_string).collect();
            return Err(failed(format!(
                "{} not selected; selected {}",
                missed.join(" "),
                selected.join(" ")
            )));
        }
        Ok(selected)
    }

    fn order(
        &self,
        action: &str,
        things: &[Thing],
        target: Option<&Place>,
    ) -> Result<Value, Value> {
        let selected = self.select(things)?;
        let button = format!("action.{}", slug(action));
        self.back_out(&button)?;
        self.press(&button, Mouse::Left)?;
        let aiming = self.look()?["aiming"] == true;
        match target {
            Some(target) if !aiming => {
                return Err(failed(format!(
                    "{button} takes no target: it was given at once, and {target} wasn't clicked"
                )));
            }
            Some(target) => self.aim_at(target)?,
            None if aiming => return Err(failed(format!("{action} takes an `at`"))),
            None => Value::Null,
        };
        Ok(json!(selected))
    }

    fn formation(&self, formation: &str, things: &[Thing]) -> Result<Value, Value> {
        let selected = self.select(things)?;
        let formation = slug(formation);
        if self.in_formation(&selected, &formation)? {
            return Err(failed(format!("they're in {formation} already")));
        }
        let button = self.formations_shown(&formation)?;
        self.press(&button, Mouse::Left)?;
        Ok(json!(selected))
    }

    /// Whether each of the things with `ids` is in `formation`, as `look`
    /// says it.
    fn in_formation(&self, ids: &[u32], formation: &str) -> Result<bool, Value> {
        let seen = self.look()?;
        let things = seen["things"].as_array().into_iter().flatten();
        let mut of = things.filter(|t| {
            t["id"]
                .as_u64()
                .is_some_and(|id| ids.contains(&(id as u32)))
        });
        Ok(of.all(|t| t["formation"].as_str() == Some(formation)))
    }

    fn recruit(
        &self,
        template: &str,
        building: &Thing,
        at: Option<&Place>,
    ) -> Result<Value, Value> {
        self.select(std::slice::from_ref(building))?;
        let menu = if at.is_some() {
            "recruit-location"
        } else {
            "recruit"
        };
        self.choose(&format!("action.{menu}"), &slug(template))?;
        match at {
            Some(at) => self.aim_at(at),
            None => Ok(Value::Null),
        }
    }

    fn build(&self, template: &str, builder: &Thing, at: &Place) -> Result<Value, Value> {
        self.select(std::slice::from_ref(builder))?;
        self.choose("action.construct", &slug(template))?;
        self.aim_at(at)
    }

    fn press(&self, button: &str, mouse: Mouse) -> Result<Value, Value> {
        self.ask("press", json!({"button": button, "mouse": mouse}))
    }

    /// Clicks where what's being aimed goes, refusing a click that isn't
    /// taken.
    fn aim_at(&self, at: &Place) -> Result<Value, Value> {
        let seen = self.look()?;
        self.click_on(Mouse::Left, at, &[])?;
        self.taken(at, &seen)?;
        Ok(Value::Null)
    }

    /// Clicks on a place: the ground there, whatever stands on it; the
    /// ground beside a thing; a thing itself, which the click names
    /// rather than finds where it's drawn; or a marker's place.
    fn click_on(&self, mouse: Mouse, at: &Place, held: &[Held]) -> Result<Value, Value> {
        let click = |on: Value| {
            let fields = json!({"mouse": mouse, "held": held, "on": on});
            self.ask("click", fields)
        };
        match at {
            Place::At(at) => click(json!({"map": at})),
            Place::Beside { beside } => {
                let (found, _) = self.found(beside)?;
                click(json!({"beside": found["id"]}))
            }
            Place::Thing(thing) => {
                let (found, place) = self.found(thing)?;
                // A minimap marker has nothing on the map to click but its place.
                if found["kind"] == "marker" {
                    return click(json!({"map": place}));
                }
                click(json!({"object": found["id"]}))
            }
        }
    }

    /// Refuses a click that aimed something, such as where to unpack, that
    /// wasn't taken: the screen is still aiming it, as it is where the game
    /// won't have it. Where that's for the place, which its preview shows,
    /// the refusal says so.
    fn taken(&self, at: &Place, aimed: &Value) -> Result<(), Value> {
        let after = self.look()?;
        if after["aiming"] != true {
            return Ok(());
        }
        if after["fits"] == false {
            return Err(json!({
                "error": "invalid_place",
                "why": format!("it can't go at {at}: its preview shows red there"),
            }));
        }
        let tip = (after["tip"]["title"].as_str()).or(aimed["tip"]["title"].as_str());
        let tip = tip.map(|t| format!(" ({t})")).unwrap_or_default();
        Err(failed(format!(
            "the click at {at} wasn't taken: still aiming{tip}"
        )))
    }

    /// The thing the player knows of that `thing` names, as `look` says
    /// it, and where it is.
    fn found(&self, thing: &Thing) -> Result<(Value, [f32; 2]), Value> {
        let mut seen = self.look()?;
        let things = seen["things"]
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        let found = things.into_iter().find(|t| match thing {
            Thing::Id(id) => t["id"] == *id,
            Thing::Template(template) => mine_of(t, template),
        });
        let found = found.ok_or_else(|| match thing {
            Thing::Id(id) => json!({"error": "unknown", "thing": id}),
            Thing::Template(t) => failed(format!("you have no {t}")),
        })?;
        let at = serde_json::from_value(found["at"].clone()).map_err(|e| failed(e.to_string()))?;
        Ok((found, at))
    }

    fn place(&self, at: &Place) -> Result<[f32; 2], Value> {
        match at {
            Place::At(at) => Ok(*at),
            Place::Beside { beside: thing } | Place::Thing(thing) => Ok(self.found(thing)?.1),
        }
    }

    fn buttons(&self) -> Result<Vec<String>, Value> {
        let ui = self.ask("ui", json!({}))?;
        let buttons = ui["buttons"].as_array().into_iter().flatten();
        Ok(buttons
            .filter_map(|b| b["id"].as_str().map(String::from))
            .collect())
    }

    /// Presses an entry of a menu, opening the menu first unless it's open
    /// already. It's hovered first, as a player would, to see what it
    /// costs, and refused if the money's short.
    fn choose(&self, menu: &str, entry: &str) -> Result<(), Value> {
        let prefix = format!("{menu}.");
        let buttons = self.buttons()?;
        let offered: Vec<&str> = (buttons.iter())
            .filter_map(|b| b.strip_prefix(&prefix))
            .collect();
        if !offered.is_empty() && !offered.contains(&entry) {
            return Err(failed(format!(
                "{menu} offers no {entry}; it offers {}",
                offered.join(", ")
            )));
        }
        if offered.is_empty() {
            self.back_out(menu)?;
            self.press(menu, Mouse::Left)?;
        }
        let button = format!("{prefix}{entry}");
        match self.ask("hover", json!({"button": button})) {
            Err(e) if e["error"] == "missing" => {}
            Err(e) => return Err(e),
            Ok(_) => {
                let after = self.look()?["resources"]["after"]["money"].as_f64();
                self.ask("hover", json!({}))?;
                if let Some(after) = after.filter(|a| *a < 0.0) {
                    return Err(failed(format!(
                        "{button} costs {:.0} more money than there is",
                        -after
                    )));
                }
            }
        }
        self.press(&button, Mouse::Left)?;
        Ok(())
    }

    /// Backs out of a menu left open, as a player would, when the button
    /// wanted isn't on the page shown.
    fn back_out(&self, button: &str) -> Result<(), Value> {
        let buttons = self.buttons()?;
        if !buttons.iter().any(|b| b == button) && buttons.iter().any(|b| b == "action.cancel") {
            self.press("action.cancel", Mouse::Left)?;
        }
        Ok(())
    }
}

/// Whether `thing`, as `look` says it, is one of the player's of
/// `template`.
fn mine_of(thing: &Value, template: &str) -> bool {
    thing["section"] == "mine"
        && (thing["template"].as_str()).is_some_and(|t| slug(t) == slug(template))
}

fn words(things: &[Thing]) -> String {
    things
        .iter()
        .map(Thing::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn a_command_reads_its_orders() {
        let command = Command::read(json!({
            "orders": [
                {"things": [13399, "usa_truck_supply"], "do": "move", "at": [60, 380],
                 "why": "to the depot"},
                {"things": [13392], "do": "recruit", "what": "usa-truck-supply",
                 "at": {"beside": 13392}},
                {"things": [1], "do": "kill", "at": 1475},
                {"things": [1], "do": "hq-attach"},
            ],
            "special": {"op": "supply-drop", "at": 2146},
            "why": "set up",
        }))
        .unwrap();
        let orders: Vec<Order> = command.orders.iter().map(|c| c.order().unwrap()).collect();
        assert_eq!(
            orders[0],
            Order::Move {
                things: vec![Thing::Id(13399), Thing::Template("usa_truck_supply".into())],
                to: Place::At([60.0, 380.0]),
            }
        );
        let Order::Recruit { at, building, .. } = &orders[1] else {
            panic!("a recruit")
        };
        assert_eq!(*building, Thing::Id(13392));
        assert_eq!(
            *at,
            Some(Place::Beside {
                beside: Thing::Id(13392)
            })
        );
        let Order::Action { action, target, .. } = &orders[2] else {
            panic!("an attack")
        };
        assert_eq!(
            (action.as_str(), target),
            ("kill", &Some(Place::Thing(Thing::Id(1475))))
        );
        assert_eq!(
            orders[3],
            Order::Action {
                action: "hq-attach".into(),
                things: vec![Thing::Id(1)],
                target: None,
            }
        );
        assert_eq!(command.special.unwrap().op, "supply-drop");
        let wrong = |asked| Command::read(asked).unwrap_err()["error"].clone();
        assert_eq!(wrong(json!({"orders": [{"order": "move"}]})), "bad_request");
        // What it takes, and who it's for, are checked before anything's given.
        assert_eq!(
            wrong(json!({"orders": [{"things": [1], "do": "move"}]})),
            "bad_request"
        );
        let two = json!({"orders": [{"things": [1, 2], "do": "recruit", "what": "x"}]});
        assert_eq!(wrong(two), "bad_request");
        assert_eq!(wrong(json!({"press": "action.move"})), "bad_request");
    }

    #[test]
    fn a_command_says_how_each_part_went() {
        let fake = Fake::new(json!({"time": 0.0, "paused": true, "selected": [],
            "buttons": [], "resources": {"money": 100.0}, "things": []}));
        let player = Player { game: &fake };
        let command = Command::read(json!({
            "orders": [{"things": [9], "do": "select"}],
            "camera": {"zoom": 0.5},
        }))
        .unwrap();
        let taken = player.take(&command);
        assert_eq!(taken["orders"][0]["do"], "select");
        assert_eq!(taken["orders"][0]["refused"]["error"], "unknown");
        assert_eq!(taken["camera"], json!({"ok": null}));
    }

    #[test]
    fn a_special_operation_the_side_cannot_call_in_is_refused_with_why() {
        let fake = Fake::new(
            json!({"time": 0.0, "paused": true, "selected": [], "buttons": [],
            "special": {"cannot": {"drop": "Insufficient experience"}}, "things": []}),
        );
        let player = Player { game: &fake };
        let command = Command::read(json!({"special": {"op": "drop", "at": 7}})).unwrap();
        let taken = player.take(&command);
        assert_eq!(
            taken["special"]["refused"]["why"],
            "Insufficient experience"
        );
        assert!(!fake.asked.borrow().iter().any(|r| r["request"] == "press"));
    }

    /// A game of one paused match, whose look is what's given, keeping
    /// what's asked of it. Pressing an action in `aims` aims it, which only
    /// a right click ends: a left click goes to it, and selects nothing.
    struct Fake {
        asked: RefCell<Vec<Value>>,
        seen: RefCell<Value>,
    }

    impl Fake {
        fn new(seen: Value) -> Fake {
            Fake {
                asked: RefCell::new(Vec::new()),
                seen: RefCell::new(seen),
            }
        }

        fn clicks(&self) -> Vec<Value> {
            (self.asked.borrow().iter())
                .filter(|r| r["request"] == "click")
                .map(|r| r["on"].clone())
                .collect()
        }
    }

    impl Asks for Fake {
        fn ask(&self, request: Value) -> Result<Value, Value> {
            self.asked.borrow_mut().push(request.clone());
            let mut seen = self.seen.borrow_mut();
            match request["request"].as_str() {
                Some("look") => Ok(seen.clone()),
                Some("ui") => Ok(json!({"buttons": seen["buttons"]})),
                Some("press") if is_in(&seen["aims"], &request["button"]) => {
                    seen["aiming"] = json!(true);
                    Ok(Value::Null)
                }
                Some("click") if seen["aiming"] == true => {
                    if request["mouse"] == json!(Mouse::Right) {
                        seen["aiming"] = json!(false);
                    }
                    Ok(Value::Null)
                }
                Some("click") if request["on"]["object"].is_number() => {
                    seen["selected"] = json!([request["on"]["object"]]);
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }
        }
    }

    fn is_in(list: &Value, item: &Value) -> bool {
        list.as_array().is_some_and(|l| l.contains(item))
    }

    fn match_of(things: Value) -> Value {
        json!({"time": 0.0, "paused": true, "selected": [], "buttons": [],
               "camera": {"at": [50.0, 60.0]},
               "resources": {"money": 100.0}, "things": things})
    }

    #[test]
    fn a_place_is_clicked_on_the_ground_there_or_beside_a_thing() {
        let things = json!([{"section": "mine", "kind": "building", "template": "usa_corps",
                             "id": 7, "at": [10.0, 20.0], "moving": false}]);
        let fake = Fake::new(match_of(things));
        let player = Player { game: &fake };
        player
            .click_on(Mouse::Right, &Place::At([10.0, 20.0]), &[])
            .unwrap();
        let beside = Place::Beside {
            beside: Thing::Template("usa-corps".into()),
        };
        player.click_on(Mouse::Left, &beside, &[]).unwrap();
        player
            .click_on(Mouse::Left, &Place::Thing(Thing::Id(7)), &[])
            .unwrap();
        assert_eq!(
            fake.clicks(),
            [
                json!({"map": [10.0, 20.0]}),
                json!({"beside": 7}),
                json!({"object": 7})
            ]
        );
    }

    #[test]
    fn an_order_is_given_without_playing_the_match_on() {
        let things = json!([{"section": "mine", "kind": "organization", "template": "squad",
                             "id": 1, "at": [10.0, 10.0], "moving": false}]);
        let fake = Fake::new(match_of(things));
        let player = Player { game: &fake };
        let order = Order::Move {
            things: vec![Thing::Id(1)],
            to: Place::At([30.0, 30.0]),
        };
        assert_eq!(player.give(&order), Ok(json!([1])));
        assert_eq!(
            fake.clicks(),
            [json!({"object": 1}), json!({"map": [30.0, 30.0]})]
        );
        assert!(!(fake.asked.borrow().iter()).any(|r| r["request"] == "advance"));
    }

    /// Two trucks, with `aims` the buttons that aim something.
    fn trucks(aims: Value) -> Fake {
        let truck = |id: u32| {
            json!({"section": "mine", "kind": "organization", "template": "truck",
                   "id": id, "at": [10.0, 10.0], "moving": false})
        };
        let mut seen = match_of(json!([truck(1), truck(2)]));
        seen["aims"] = aims;
        Fake::new(seen)
    }

    /// The right clicks asked for, by what they were on.
    fn called_off(fake: &Fake) -> Vec<Value> {
        (fake.asked.borrow().iter())
            .filter(|r| r["request"] == "click" && r["mouse"] == json!(Mouse::Right))
            .map(|r| r["on"].clone())
            .collect()
    }

    #[test]
    fn an_action_that_waits_for_a_target_given_none_is_called_off() {
        let fake = trucks(json!(["action.unpack"]));
        let order = Order::Action {
            action: "unpack".into(),
            things: vec![Thing::Id(1)],
            target: None,
        };
        let refused = Player { game: &fake }.give(&order);
        assert_eq!(refused, Err(failed("unpack takes an `at`")));
        assert_eq!(called_off(&fake), [json!({"map": [50.0, 60.0]})]);
        // Escape would open the game menu.
        assert!(!fake.asked.borrow().iter().any(|r| r["request"] == "key"));
    }

    #[test]
    fn an_order_after_one_refused_while_aiming_is_given() {
        // A place it can't go, and a target that's gone.
        for refused in [
            json!({"things": [1], "do": "unpack", "at": [30, 30]}),
            json!({"things": [1], "do": "kill", "at": 99}),
        ] {
            let fake = trucks(json!(["action.unpack", "action.kill"]));
            let command = Command::read(json!({
                "orders": [refused, {"things": [2], "do": "move", "at": [40, 40]}],
            }))
            .unwrap();
            let taken = Player { game: &fake }.take(&command);
            assert!(taken["orders"][0]["refused"].is_object(), "{taken}");
            assert_eq!(taken["orders"][1]["ok"], json!([2]), "{taken}");
            assert_eq!(fake.seen.borrow()["aiming"], false);
        }
    }

    #[test]
    fn a_refused_special_operation_is_called_off() {
        for special in [json!({"op": "drop"}), json!({"op": "drop", "at": 99})] {
            let button = crate::special_ops::called("drop");
            let fake = trucks(json!([button]));
            let command = Command::read(json!({"special": special})).unwrap();
            let taken = Player { game: &fake }.take(&command);
            assert!(taken["special"]["refused"].is_object(), "{taken}");
            assert_eq!(fake.seen.borrow()["aiming"], false);
        }
    }

    #[test]
    fn an_order_refused_with_nothing_aimed_right_clicks_nothing() {
        let fake = trucks(json!([]));
        let order = Order::Select {
            things: vec![Thing::Id(9)],
        };
        Player { game: &fake }.give(&order).unwrap_err();
        assert!(called_off(&fake).is_empty());
    }

    #[test]
    fn a_delivery_refused_for_its_place_says_so_apart_from_a_click_not_taken() {
        let mut seen = match_of(json!([{"section": "mine", "kind": "building",
            "template": "usa_hq_airborne", "id": 7, "at": [10.0, 10.0], "moving": false}]));
        seen["buttons"] = json!([{"id": "action.recruit-location.squad"}]);
        seen["aims"] = json!(["action.recruit-location.squad"]);
        let refused = |fits: Value| {
            let mut seen = seen.clone();
            seen["fits"] = fits;
            let fake = Fake::new(seen);
            let order = Order::Recruit {
                template: "squad".into(),
                building: Thing::Id(7),
                at: Some(Place::At([30.0, 30.0])),
            };
            let refused = Player { game: &fake }.give(&order);
            refused.unwrap_err()["error"].clone()
        };
        assert_eq!(refused(json!(false)), "invalid_place");
        assert_eq!(refused(json!(true)), "not_done");
        assert_eq!(refused(Value::Null), "not_done");
    }

    #[test]
    fn selecting_what_the_player_knows_nothing_of_is_refused() {
        let fake = Fake::new(match_of(json!([])));
        let player = Player { game: &fake };
        let refused = player.give(&Order::Select {
            things: vec![Thing::Id(9)],
        });
        assert_eq!(refused, Err(json!({"error": "unknown", "thing": 9})));
    }
}
