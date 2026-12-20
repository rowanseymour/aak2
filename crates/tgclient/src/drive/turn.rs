//! Orders, such as moving or recruiting, and a turn of them: what a person
//! playing gives in a few presses, each made of ordinary
//! [requests](super::requests) asked in turn, and reading only what `look`
//! says, so an order can do nothing a player couldn't and meets the same
//! refusals. They're asked from the MCP side, as a client would ask them,
//! and some look between their steps, such as for the menu a press opens.
//!
//! A [`Turn`] gives its orders, plays the match on until something needs
//! the player, then looks.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::requests::{Held, Mouse};
use super::wake;

/// Game seconds played at a time while an order waits for what it did to
/// show.
const STEP: f32 = 0.5;
/// The least `advance` is asked for, which plays at least a tick.
const MIN_STEP: f32 = 0.1;
/// Game seconds an order waits for what it did to show.
const SHOWN_WITHIN: f32 = 5.0;
/// Game seconds played after a click that changes what's selected, as a
/// person takes at least that before their next click: a map's triggers
/// see the selection only once a tick has passed.
const CLICK_GAP: f32 = MIN_STEP;
/// The button that shows the formation buttons, where they're kept behind
/// one.
const PICKER: &str = "formation.picker";
/// The button that closes the panel that's up.
const CLOSE: &str = "panel.close";
/// Real time waited between looks at a match playing in real time.
const REAL_WAIT: Duration = Duration::from_millis(50);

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

/// An order, by what it's named in its `order`.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(tag = "order", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Order {
    /// Clicks the first thing and shift-clicks the rest, answering with the
    /// ids selected.
    Select { things: Vec<Thing> },
    /// Selects things and right-clicks a place or thing, answering once
    /// they're moving.
    Move { things: Vec<Thing>, to: Place },
    /// Selects things, presses Attack and clicks a place or thing,
    /// answering once they're moving.
    Attack { things: Vec<Thing>, target: Place },
    /// Selects things and presses an order's action button by its command,
    /// such as `guard` for `action.guard`, then clicks the target if given,
    /// for a button that waits for one. Answers once the order shows: with
    /// a target, once they're moving; without, once they've stopped,
    /// started or gone, or the action buttons have changed.
    #[serde(rename = "order")]
    Action {
        action: String,
        things: Vec<Thing>,
        #[serde(default)]
        target: Option<Place>,
    },
    /// Has a building recruit a template from its menu, or deliver one to a
    /// place, answering once it's paid for: a later look shows it out, with
    /// its id.
    Recruit {
        template: String,
        building: Thing,
        #[serde(default)]
        at: Option<Place>,
    },
    /// Has a builder put up a template at a place, answering with the
    /// site's id once it's laid, or none while the builder goes to lay it.
    Build {
        template: String,
        builder: Thing,
        at: Place,
    },
    /// Has a building research a technology from its menu.
    Research { technology: String, building: Thing },
    /// Selects organizations and presses the formation button for one of
    /// the formations they offer, answering once they're all in it.
    Formation {
        formation: String,
        things: Vec<Thing>,
    },
    /// Holds the pointer over each button, by its id, answering with what
    /// its tooltip says, such as what it costs and what it's for.
    Explain { buttons: Vec<String> },
    /// Presses a button on screen by its id.
    Press {
        button: String,
        #[serde(default)]
        mouse: Mouse,
    },
    /// Clicks the map at a place or thing, or with `minimap` the minimap
    /// where it draws one, which moves the view there, or gives the order
    /// being aimed there. While aiming, such as where to unpack, a left
    /// click is refused if it isn't taken.
    Click {
        at: Place,
        #[serde(default)]
        mouse: Mouse,
        #[serde(default)]
        held: Option<Held>,
        #[serde(default)]
        minimap: bool,
    },
    /// Presses a key as a hotkey file writes it, such as `esc`.
    Key { key: String },
    /// Points the camera at a place or thing, zoomed from 0, all the way
    /// out, to 1, all the way in, and tilted a pitch in degrees down.
    Camera {
        #[serde(default)]
        at: Option<Place>,
        #[serde(default)]
        zoom: Option<f32>,
        #[serde(default)]
        pitch: Option<f32>,
    },
    /// Hurries on the scripted scene playing, as Escape does.
    SkipScene {},
}

/// Gives orders, plays the match on until something needs the player, and
/// looks. A panel left open is closed first. Then the camera is pointed, a
/// scene skipped, the orders given in turn, a special operation called in,
/// what's asked explained and a panel opened, each as asked; a refused one
/// doesn't stop the rest. Each order may take a `why`, as the turn does,
/// for a log.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Turn {
    #[serde(default)]
    pub(super) orders: Vec<Command>,
    /// A special operation to call in.
    #[serde(default)]
    pub(super) special: Option<Special>,
    /// A panel to open, as `look`'s `panels` lists them, such as
    /// `messages`; it's closed at the start of the next turn.
    #[serde(default)]
    pub(super) open: Option<String>,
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
    /// What to play on until, rather than what the player would turn to,
    /// as `play_on` takes it.
    #[serde(default)]
    pub(super) until: Option<String>,
    /// The most game seconds played on after the orders; 0 plays none.
    #[serde(default = "a_minute")]
    pub(super) at_most: f32,
    /// What the turn is meant to do, for a log.
    #[serde(default)]
    pub(super) why: Option<String>,
}

/// What some of the player's things are to do, in the words their
/// `orders` in `look` give.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Command {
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

impl Command {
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
            "kill" => Order::Attack {
                target: at()?,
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

/// A special operation the side calls in, by its id as `look`'s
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

/// What to explain: an order as a turn gives it, or a special operation.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub(super) enum Explained {
    Order(Command),
    Special { special: String },
}

fn a_minute() -> f32 {
    60.0
}

impl Turn {
    /// A turn from a call's arguments, which may give each order a `why`.
    pub(super) fn read(mut arguments: Value) -> Result<Turn, Value> {
        if let Some(Value::Array(orders)) = arguments.get_mut("orders") {
            for order in orders.iter_mut().filter_map(Value::as_object_mut) {
                order.remove("why");
            }
        }
        let turn: Turn = serde_json::from_value(arguments).map_err(|e| bad(e.to_string()))?;
        for command in &turn.orders {
            command.order()?;
        }
        if let Some(until) = &turn.until {
            wake::Awaited::parse(until).map_err(|e| json!(e))?;
        }
        if !(0.0..=wake::MOST).contains(&turn.at_most) {
            return Err(bad(format!("at_most takes 0 to {} seconds", wake::MOST)));
        }
        Ok(turn)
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
    pub(super) fn give(&self, order: &Order) -> Result<Value, Value> {
        match order {
            Order::Select { things } => Ok(json!(self.select(things)?)),
            Order::Move { things, to } => {
                let selected = self.select(things)?;
                self.click_on(Mouse::Right, to, &[])?;
                self.until_moving(&selected)?;
                Ok(json!(selected))
            }
            Order::Attack { things, target } => self.order("kill", things, Some(target)),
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
                self.choose("action.research", &wake::slug(technology))?;
                Ok(Value::Null)
            }
            Order::Formation { formation, things } => self.formation(formation, things),
            Order::Explain { buttons } => {
                let mut tips = Vec::new();
                for button in buttons {
                    self.ask("hover", json!({"button": button}))?;
                    let tip = self.look()?["tip"].take();
                    tips.push(json!({"button": button, "tip": tip}));
                }
                self.ask("hover", json!({}))?;
                Ok(Value::Array(tips))
            }
            Order::Press { button, mouse } => self.press(button, *mouse),
            Order::Click {
                at,
                mouse,
                held,
                minimap,
            } => self.click(at, *mouse, *held, *minimap),
            Order::Key { key } => self.ask("key", json!({"key": key})),
            Order::Camera { at, zoom, pitch } => {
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
            Order::SkipScene {} => {
                let paused = self.look()?["paused"] == true;
                self.ask("skip_scene", json!({}))?;
                // Skipping plays the match on, so it's paused again.
                if paused {
                    self.ask("pause", json!({"paused": true}))?;
                }
                Ok(Value::Null)
            }
        }
    }

    /// Carries out what a turn asks before it plays on, answering with how
    /// each part went, each `ok` with what it found or `refused`.
    pub(super) fn take(&self, turn: &Turn) -> Value {
        let result = |done: Result<Value, Value>| match done {
            Ok(ok) => json!({"ok": ok}),
            Err(refused) => json!({"refused": refused}),
        };
        let mut out = serde_json::Map::new();
        if let Err(refused) = self.close_panel() {
            out.insert("closed".into(), json!({"refused": refused}));
        }
        if let Some(View { at, zoom, pitch }) = &turn.camera {
            let (at, zoom, pitch) = (at.clone(), *zoom, *pitch);
            let pointed = self.give(&Order::Camera { at, zoom, pitch });
            out.insert("camera".into(), result(pointed));
        }
        if turn.skip_scene {
            out.insert("skip_scene".into(), result(self.give(&Order::SkipScene {})));
        }
        let orders = (turn.orders.iter()).map(|command| {
            let mut done = result(command.order().and_then(|o| self.give(&o)));
            done["do"] = json!(command.act);
            done
        });
        out.insert("orders".into(), orders.collect());
        if let Some(special) = &turn.special {
            out.insert("special".into(), result(self.special(special)));
        }
        if !turn.explain.is_empty() {
            let tips = turn.explain.iter().map(|e| result(self.explain(e)));
            out.insert("explained".into(), tips.collect());
        }
        if let Some(panel) = &turn.open {
            let button = format!("panel.{}", wake::slug(panel));
            out.insert("open".into(), result(self.press(&button, Mouse::Left)));
        }
        Value::Object(out)
    }

    /// Closes the panel that's up, if one is.
    fn close_panel(&self) -> Result<(), Value> {
        if self.buttons()?.iter().any(|b| b == CLOSE) {
            self.press(CLOSE, Mouse::Left)?;
        }
        Ok(())
    }

    /// Calls in a special operation, on its target if it takes one. One
    /// that waits for a target given none is called off again.
    fn special(&self, special: &Special) -> Result<Value, Value> {
        let op = wake::slug(&special.op);
        if let Some(why) = self.look()?["special"]["cannot"][&op].as_str() {
            return Err(json!({"error": "dimmed", "why": why}));
        }
        self.press(&format!("special_op.{op}"), Mouse::Left)?;
        // One used at once, with no target to aim at, takes no click.
        let aiming = self.look()?["aiming"] == true;
        match &special.at {
            Some(at) if aiming => self.click(at, Mouse::Left, None, false),
            None if aiming => {
                self.ask("key", json!({"key": "esc"}))?;
                Err(failed(format!("{} takes an `at`", special.op)))
            }
            _ => Ok(Value::Null),
        }
    }

    /// What the tooltip of the button for an order or special operation
    /// says, such as what it costs, with what the order's for selected.
    fn explain(&self, explained: &Explained) -> Result<Value, Value> {
        let button = match explained {
            Explained::Special { special } => format!("special_op.{}", wake::slug(special)),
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
    fn shown(&self, command: &Command) -> Result<String, Value> {
        let act = &command.act;
        let what = || {
            let what = command.what.as_deref();
            what.map(wake::slug)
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
                let button = format!("action.{}", wake::slug(act));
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
        let before = self.look()?["selected"].take();
        self.click_on(Mouse::Left, &Place::Thing(first.clone()), &[])?;
        for other in rest {
            self.click_on(Mouse::Left, &Place::Thing(other.clone()), &[Held::Shift])?;
        }
        let selected = self.look()?["selected"].take();
        if selected != before {
            self.play_until(CLICK_GAP, |_| Ok(false), None)?;
        }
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
        let button = format!("action.{}", wake::slug(action));
        self.back_out(&button)?;
        let before = self.showing(&selected)?;
        self.press(&button, Mouse::Left)?;
        let changed = |p: &Player| Ok(p.showing(&selected)? != before);
        match target {
            Some(target) if self.look()?["aiming"] != true => {
                self.play_until(SHOWN_WITHIN, changed, None)?;
                Err(failed(format!(
                    "{button} takes no target: it was given at once, and {target} wasn't clicked"
                )))
            }
            None => {
                let ids: Vec<String> = selected.iter().map(u32::to_string).collect();
                let failing = format!("nothing showed of {button} on {}", ids.join(" "));
                self.play_until(SHOWN_WITHIN, changed, Some(&failing))?;
                Ok(json!(selected))
            }
            Some(target) => {
                let aimed = self.look()?;
                self.click_on(Mouse::Left, target, &[])?;
                self.taken(target, &aimed)?;
                self.until_moving(&selected)?;
                Ok(json!(selected))
            }
        }
    }

    fn formation(&self, formation: &str, things: &[Thing]) -> Result<Value, Value> {
        let selected = self.select(things)?;
        let formation = wake::slug(formation);
        if self.in_formation(&selected, &formation)? {
            return Err(failed(format!("they're in {formation} already")));
        }
        let button = self.formations_shown(&formation)?;
        self.press(&button, Mouse::Left)?;
        let failing = format!("they didn't take up {formation}");
        let taken = |p: &Player| p.in_formation(&selected, &formation);
        self.play_until(SHOWN_WITHIN, taken, Some(&failing))?;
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
        let before = self.money()?;
        let after = self.choose(&format!("action.{menu}"), &wake::slug(template))?;
        if let Some(at) = at {
            let aimed = self.look()?;
            self.click_on(Mouse::Left, at, &[])?;
            self.taken(at, &aimed)?;
        }
        // Past halfway to what the hovered entry said it would leave, so
        // neither income nor upkeep is taken for paying.
        let paid = after.map_or(before, |after| (before + after) / 2.0);
        let failing = format!("{template} wasn't paid for");
        self.play_until(SHOWN_WITHIN, |p| Ok(p.money()? < paid), Some(&failing))?;
        Ok(Value::Null)
    }

    fn build(&self, template: &str, builder: &Thing, at: &Place) -> Result<Value, Value> {
        let selected = self.select(std::slice::from_ref(builder))?;
        let before = self.mine(template)?;
        self.choose("action.construct", &wake::slug(template))?;
        let aimed = self.look()?;
        self.click_on(Mouse::Left, at, &[])?;
        self.taken(at, &aimed)?;
        let laid = std::cell::RefCell::new(Vec::<u32>::new());
        let shown = |p: &Player| {
            let mut laid = laid.borrow_mut();
            laid.extend(
                p.mine(template)?
                    .into_iter()
                    .filter(|id| !before.contains(id)),
            );
            Ok(!laid.is_empty() || p.moving(&selected)?)
        };
        let failing = format!("{builder} didn't take up building {template}");
        self.play_until(SHOWN_WITHIN, shown, Some(&failing))?;
        Ok(json!(laid.into_inner().into_iter().min()))
    }

    fn press(&self, button: &str, mouse: Mouse) -> Result<Value, Value> {
        let mouse = match mouse {
            Mouse::Left => "left",
            Mouse::Right => "right",
        };
        self.ask("press", json!({"button": button, "mouse": mouse}))
    }

    fn click(
        &self,
        at: &Place,
        mouse: Mouse,
        held: Option<Held>,
        minimap: bool,
    ) -> Result<Value, Value> {
        let held: Vec<Held> = held.into_iter().collect();
        let seen = self.look()?;
        if minimap {
            let place = self.place(at)?;
            let fields = json!({"mouse": mouse_name(mouse), "held": held_names(&held),
                "on": {"minimap": place}});
            self.ask("click", fields)?;
        } else {
            self.click_on(mouse, at, &held)?;
        }
        if seen["aiming"] == true && mouse == Mouse::Left && held.is_empty() {
            self.taken(at, &seen)?;
        }
        if !minimap && self.look()?["selected"] != seen["selected"] {
            self.play_until(CLICK_GAP, |_| Ok(false), None)?;
        }
        Ok(Value::Null)
    }

    /// Clicks on a place: the ground there, whatever stands on it; the
    /// ground beside a thing; a thing itself, which the click names
    /// rather than finds where it's drawn; or a marker's place.
    fn click_on(&self, mouse: Mouse, at: &Place, held: &[Held]) -> Result<Value, Value> {
        let click = |on: Value| {
            let fields = json!({"mouse": mouse_name(mouse), "held": held_names(held), "on": on});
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
    /// won't have it.
    fn taken(&self, at: &Place, aimed: &Value) -> Result<(), Value> {
        let after = self.look()?;
        if after["aiming"] != true {
            return Ok(());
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
            Thing::Template(template) => {
                t["section"] == "mine"
                    && t["template"]
                        .as_str()
                        .is_some_and(|t| wake::slug(t) == wake::slug(template))
            }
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
    /// already, answering with the money it said would be left if it buys
    /// something. It's hovered first, as a player would, to see what it
    /// costs, and refused if the money's short.
    fn choose(&self, menu: &str, entry: &str) -> Result<Option<f32>, Value> {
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
        let mut after = None;
        match self.ask("hover", json!({"button": button})) {
            Err(e) if e["error"] == "missing" => {}
            Err(e) => return Err(e),
            Ok(_) => {
                after = self.look()?["resources"]["after"]["money"]
                    .as_f64()
                    .map(|m| m as f32);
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
        Ok(after)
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

    fn money(&self) -> Result<f32, Value> {
        let money = self.look()?["resources"]["money"].as_f64();
        Ok(money.unwrap_or_default() as f32)
    }

    /// The ids of the player's things of a template.
    fn mine(&self, template: &str) -> Result<Vec<u32>, Value> {
        let seen = self.look()?;
        let things = seen["things"].as_array().into_iter().flatten();
        let mine = things.filter(|t| {
            t["section"] == "mine"
                && t["template"]
                    .as_str()
                    .is_some_and(|t| wake::slug(t) == wake::slug(template))
        });
        Ok(mine
            .filter_map(|t| t["id"].as_u64().map(|id| id as u32))
            .collect())
    }

    /// What an order could change of what the screen shows: whether each
    /// thing is there and moving, and the action buttons, which a dialog
    /// it opens would cover.
    fn showing(&self, ids: &[u32]) -> Result<Showing, Value> {
        let seen = self.look()?;
        let things = (seen["things"].as_array().into_iter().flatten())
            .filter_map(|t| Some((t["id"].as_u64()?, t["moving"] == true)))
            .filter(|(id, _)| ids.contains(&(*id as u32)));
        let buttons = (seen["buttons"].as_array().into_iter().flatten())
            .filter_map(|b| b["id"].as_str())
            .filter(|b| b.starts_with("action."))
            .map(String::from);
        Ok((things.collect(), buttons.collect()))
    }

    fn moving(&self, ids: &[u32]) -> Result<bool, Value> {
        Ok(self.showing(ids)?.0.iter().any(|(_, moving)| *moving))
    }

    fn until_moving(&self, ids: &[u32]) -> Result<(), Value> {
        let named: Vec<String> = ids.iter().map(u32::to_string).collect();
        let failing = format!("{} didn't move", named.join(" "));
        self.play_until(SHOWN_WITHIN, |p| p.moving(ids), Some(&failing))
    }

    /// Plays the match on until `met` holds, refusing after `limit` game
    /// seconds with `failing`, or answering then if there's none. A match
    /// played in real time is watched rather than played.
    fn play_until(
        &self,
        limit: f32,
        mut met: impl FnMut(&Player) -> Result<bool, Value>,
        failing: Option<&str>,
    ) -> Result<(), Value> {
        let start = self.look()?["time"].as_f64().unwrap_or_default() as f32;
        let until = start + limit;
        loop {
            if met(self)? {
                return Ok(());
            }
            let seen = self.look()?;
            let now = seen["time"].as_f64().unwrap_or_default() as f32;
            if now >= until - 1e-3 {
                return failing.map_or(Ok(()), |f| Err(failed(f)));
            }
            if self.ask("outcome", json!({}))?["over"] == true {
                return Err(failed("the match is over"));
            }
            if seen["paused"] == true {
                let step = (until - now).clamp(MIN_STEP, STEP);
                let got = self.ask("advance", json!({"seconds": step}))?["time"].as_f64();
                if got.is_none_or(|t| t as f32 <= now) {
                    return Err(failed(format!("the match stopped moving at {now:.1}")));
                }
            } else {
                std::thread::sleep(REAL_WAIT);
            }
        }
    }
}

/// Whether each thing an order's given is there and moving, by id, and the
/// action buttons.
type Showing = (Vec<(u64, bool)>, Vec<String>);

fn mouse_name(mouse: Mouse) -> &'static str {
    match mouse {
        Mouse::Left => "left",
        Mouse::Right => "right",
    }
}

fn held_names(held: &[Held]) -> Vec<&'static str> {
    (held.iter())
        .map(|h| match h {
            Held::Shift => "shift",
            Held::Ctrl => "ctrl",
            Held::Alt => "alt",
        })
        .collect()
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
    fn a_turn_reads_its_orders_and_what_it_waits_for() {
        let turn = Turn::read(json!({
            "orders": [
                {"things": [13399, "usa_truck_supply"], "do": "move", "at": [60, 380],
                 "why": "to the depot"},
                {"things": [13392], "do": "recruit", "what": "usa-truck-supply",
                 "at": {"beside": 13392}},
                {"things": [1], "do": "kill", "at": 1475},
                {"things": [1], "do": "hq-attach"},
            ],
            "special": {"op": "supply-drop", "at": 2146},
            "open": "messages",
            "until": "objective take active",
            "why": "set up",
        }))
        .unwrap();
        assert_eq!(turn.at_most, 60.0);
        let orders: Vec<Order> = turn.orders.iter().map(|c| c.order().unwrap()).collect();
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
        let Order::Attack { target, .. } = &orders[2] else {
            panic!("an attack")
        };
        assert_eq!(*target, Place::Thing(Thing::Id(1475)));
        assert_eq!(
            orders[3],
            Order::Action {
                action: "hq-attach".into(),
                things: vec![Thing::Id(1)],
                target: None,
            }
        );
        assert_eq!(turn.special.unwrap().op, "supply-drop");
        assert_eq!(turn.open.as_deref(), Some("messages"));
        let wrong = |turn| Turn::read(turn).unwrap_err()["error"].clone();
        assert_eq!(wrong(json!({"until": "later"})), "bad_request");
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
    fn a_turn_closes_a_panel_left_open_then_says_how_each_part_went() {
        let fake = Fake::new(json!({"time": 0.0, "paused": true, "selected": [],
            "buttons": [{"id": "panel.close"}], "resources": {"money": 100.0}, "things": []}));
        let player = Player { game: &fake };
        let turn = Turn::read(json!({
            "orders": [{"things": [9], "do": "select"}],
            "open": "objectives",
        }))
        .unwrap();
        let taken = player.take(&turn);
        let pressed: Vec<Value> = (fake.asked.borrow().iter())
            .filter(|r| r["request"] == "press")
            .map(|r| r["button"].clone())
            .collect();
        assert_eq!(pressed, [json!("panel.close"), json!("panel.objectives")]);
        assert_eq!(taken["orders"][0]["do"], "select");
        assert_eq!(taken["orders"][0]["refused"]["error"], "unknown");
        assert_eq!(taken["open"], json!({"ok": null}));
    }

    #[test]
    fn a_special_operation_the_side_cannot_call_in_is_refused_with_why() {
        let fake = Fake::new(
            json!({"time": 0.0, "paused": true, "selected": [], "buttons": [],
            "special": {"cannot": {"drop": "Insufficient experience"}}, "things": []}),
        );
        let player = Player { game: &fake };
        let turn = Turn::read(json!({"special": {"op": "drop", "at": 7}})).unwrap();
        let taken = player.take(&turn);
        assert_eq!(
            taken["special"]["refused"]["why"],
            "Insufficient experience"
        );
        assert!(!fake.asked.borrow().iter().any(|r| r["request"] == "press"));
    }

    /// A game of one paused match, whose look is what's given, keeping
    /// what's asked of it.
    struct Fake {
        asked: RefCell<Vec<Value>>,
        seen: RefCell<Value>,
        refuse: Vec<(Value, Value)>,
    }

    impl Fake {
        fn new(seen: Value) -> Fake {
            Fake {
                asked: RefCell::new(Vec::new()),
                seen: RefCell::new(seen),
                refuse: Vec::new(),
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
            for (asked, refusal) in &self.refuse {
                if request["on"] == *asked {
                    return Err(refusal.clone());
                }
            }
            let mut seen = self.seen.borrow_mut();
            match request["request"].as_str() {
                Some("look") => Ok(seen.clone()),
                Some("ui") => Ok(json!({"buttons": seen["buttons"]})),
                Some("advance") => {
                    let time =
                        seen["time"].as_f64().unwrap() + request["seconds"].as_f64().unwrap();
                    seen["time"] = json!(time);
                    Ok(json!({"time": time}))
                }
                Some("outcome") => Ok(json!({"over": false})),
                Some("click") if request["on"]["object"].is_number() => {
                    seen["selected"] = json!([request["on"]["object"]]);
                    Ok(Value::Null)
                }
                _ => Ok(Value::Null),
            }
        }
    }

    fn match_of(things: Value) -> Value {
        json!({"time": 0.0, "paused": true, "selected": [], "buttons": [],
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
    fn a_move_that_shows_nothing_is_refused_after_a_while() {
        let things = json!([{"section": "mine", "kind": "organization", "template": "squad",
                             "id": 1, "at": [10.0, 10.0], "moving": false}]);
        let fake = Fake::new(match_of(things));
        let player = Player { game: &fake };
        let order = Order::Move {
            things: vec![Thing::Id(1)],
            to: Place::At([30.0, 30.0]),
        };
        let refused = player.give(&order).unwrap_err();
        assert_eq!(refused, failed("1 didn't move"));
        let time = fake.seen.borrow()["time"].as_f64().unwrap();
        assert!(
            (SHOWN_WITHIN as f64..SHOWN_WITHIN as f64 + 1.0).contains(&time),
            "{time}"
        );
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
