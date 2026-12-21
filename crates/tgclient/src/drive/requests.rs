//! What a script driving the game asks, and what it's answered: only what a person
//! playing has, so a script can't skip the interface or see through the
//! fog by mistake, unless the game runs with `--dev`, when it also takes
//! cheats for setting a scenario up, such as raising things anywhere.
//! Without it, a cheat is refused as one, so a pure test can't use one by
//! mistake. A request is a JSON object naming it, such as
//! `{"request": "press", "button": "action.recruit"}`, and is answered with
//! what it found, or with a refusal, whose `error` is its kind, such as
//! `{"error": "dimmed", "button": ..., "why": ...}`.
//!
//! [`Request`] lists the requests, each named in snake case. What they
//! answer with is data, such as a [`look::Look`], and a refusal is a
//! [`Refused`]. What the screen says is heard as [`look::Heard`] events,
//! such as
//! `{"event": "message", "at": 10.3, "kind": ..., "about": 13399, "text": ...}`.
//!
//! Requests run in turn, each answered once the screen has settled after
//! it.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Refused;
use crate::{Orders, Screen};

use super::interface::{self, Click, Lands};
use super::{Driver, SETTLE_FRAMES, look, overhead, play, wake};

/// A request, by what it's named in its `request`.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(tag = "request", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Request {
    /// Presses a button on screen, by its id, as `ui` lists them, refusing
    /// one that's dimmed.
    Press {
        button: String,
        #[serde(default)]
        mouse: Mouse,
    },
    /// Holds the pointer over a button, or takes it off without one.
    Hover {
        #[serde(default)]
        button: Option<String>,
    },
    /// Clicks the map, on a thing the player knows of or the ground at a
    /// place, or the minimap at a place, with keys held; on the minimap,
    /// with `to`, drags across it to there before letting go. A click on
    /// the map names what it lands on rather than finding it where it's
    /// drawn, so it reaches anywhere, as scrolling there first would, and
    /// on the ground whatever stands there; it's refused on a thing out of
    /// sight.
    Click {
        #[serde(default)]
        mouse: Mouse,
        #[serde(default)]
        held: Vec<Held>,
        on: Target,
        #[serde(default)]
        to: Option<[f32; 2]>,
    },
    /// Presses a key as a hotkey file writes it, such as `esc`.
    Key { key: String },
    /// Hurries on the scripted scene playing, as Escape does, replying once
    /// it's ended.
    SkipScene {},
    /// Points the camera at a place, zoomed from 0, all the way out, to 1,
    /// all the way in, and tilted a pitch in degrees down, as the minimap,
    /// the mouse wheel and the keys can; what's left out stays as it is.
    Camera {
        #[serde(default)]
        at: Option<[f32; 2]>,
        #[serde(default)]
        zoom: Option<f32>,
        #[serde(default)]
        pitch: Option<f32>,
    },
    /// What the screen shows; with `hidden`, a cheat, also what the fog
    /// hides.
    Look {
        #[serde(default)]
        hidden: bool,
        /// Leaves out what each of the player's things can be ordered to
        /// do, for a client only checking how things stand.
        #[serde(default)]
        brief: bool,
    },
    /// The buttons on screen.
    Ui {},
    /// Drags a part of the interface onto another, by their ids, such as a
    /// lobby's slot onto a team's header.
    Drag { from: String, to: String },
    /// Moves a slider, by its id, from 0 at its start to 1 at its end.
    Slide { slider: String, share: f32 },
    /// Pauses the match, or plays it on.
    Pause { paused: bool },
    /// Plays the match on at once, for game seconds.
    Advance { seconds: f32 },
    /// Plays the match on, a slice of game time at a time, until something
    /// needs the player, answering with a [`wake::PlayedOn`] saying why it
    /// stopped: what the player would turn to, such as something said, one
    /// of their things attacked, lost, come out or stopped, or an enemy's
    /// coming into sight; or, given `until`, only what it names. It stops
    /// once the match is over or `at_most` game seconds are gone in any
    /// case. Paused, the match plays on only while this waits; in real
    /// time, it watches it play.
    PlayOn {
        #[serde(default = "a_minute")]
        at_most: f32,
        /// What to wait for instead: `objective NAME
        /// active|completed|failed`, `gone THING`, `exists THING`, `idle
        /// THING`, `time SECONDS`, `money AMOUNT` or `end`, a thing by its
        /// id or one of the player's by its template.
        #[serde(default)]
        until: Option<String>,
    },
    /// Whether the match is over, and how it's come out.
    Outcome {},
    /// How far the match has played and its hash, as a
    /// [`play::Recorded`]; given a file, also keeps the match so far there
    /// as a film.
    Record {
        #[serde(default)]
        file: Option<String>,
    },
    /// Saves the match to a file, as the game menu's Save would.
    Save { file: String },
    /// Saves what the screen shows to a PNG file, replying once it's written.
    /// It comes back as a picture too, kept in no file unless given one.
    Screenshot {
        #[serde(default)]
        file: Option<String>,
    },
    /// Saves a picture of the whole map to a PNG file, x running right
    /// and y up, under a grid labelled in metres, answering with a
    /// [`Minimap`]. It's a plan in flat colours, as `overhead` draws, unless
    /// `style` asks for the minimap as the player sees it.
    Minimap {
        file: String,
        #[serde(default)]
        style: overhead::Style,
    },
    /// Saves a picture of what's around where the camera looks, `across`
    /// metres wide, with no interface over it, to a PNG file under a grid
    /// labelled in metres, x running right and y up, answering with an
    /// [`overhead::Taking`] once it's written. It's a plan in flat colours
    /// unless `style` asks for the world rendered straight down.
    Overhead {
        file: String,
        #[serde(default = "overhead_across")]
        across: f32,
        #[serde(default)]
        style: overhead::Style,
    },
    /// Ends the program, as the game menu's Quit would.
    Quit {},

    // Cheats, taken only with --dev.
    /// Raises an organization of a template for a kingdom, or the one
    /// played, at a place, or where the camera points, answering with a
    /// [`play::Raised`].
    Create {
        template: String,
        #[serde(default)]
        at: Option<[f32; 2]>,
        #[serde(default)]
        kingdom: Option<Kingdom>,
    },
    /// Everything on the map, fog or not, as [`play::Object`]s.
    Objects {},
    /// The map's triggers, or one in full, as [`play::Trigger`]s.
    Triggers {
        #[serde(default)]
        id: Option<u32>,
    },
    /// Plays as another kingdom from here on.
    PlayAs { kingdom: Kingdom },
    /// Has a kingdom win the match, or lose it, answering with how it's
    /// come out.
    Decide { kingdom: Kingdom, won: bool },
    /// The units that have had a route for a while without leaving where
    /// they stand, as [`crate::watch::Stuck`]s.
    Stuck {},
    /// Destroys the organizations selected.
    DestroySelected {},
    /// Logs a line each tick on a unit, by its id, or on each member of an
    /// organization, by its id; without one, stops.
    Trace {
        #[serde(default)]
        id: Option<u32>,
    },
    /// The units standing where they'd have no room if the match were saved
    /// and loaded: off the map or on ground they can't cross.
    Stranded {},
    /// Lights the map with a lighting preset's colours at once, by its id,
    /// such as `sun_dusk`, as a trigger setting them would.
    Sun { preset: String },
}

/// A kingdom, by id or by name.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub(super) enum Kingdom {
    Id(u32),
    Name(String),
}

impl Kingdom {
    fn id(&self, world: &World) -> Result<u32, String> {
        let sim = &world.resource::<crate::Sim>().0;
        match self {
            Kingdom::Id(id) => play::kingdom(sim, &id.to_string()),
            Kingdom::Name(name) => play::kingdom(sim, name),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum Mouse {
    #[default]
    Left,
    Right,
}

impl From<Mouse> for MouseButton {
    fn from(mouse: Mouse) -> MouseButton {
        match mouse {
            Mouse::Left => MouseButton::Left,
            Mouse::Right => MouseButton::Right,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum Held {
    Shift,
    Ctrl,
    Alt,
}

/// Where a click lands: `{"object": id}`, `{"map": [x, y]}`,
/// `{"beside": id}`, the nearest ground next to a thing that nothing
/// stands on, or `{"minimap": [x, y]}`, the minimap where it draws that
/// place.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum Target {
    Object(u32),
    Map([f32; 2]),
    Beside(u32),
    Minimap([f32; 2]),
}

impl Request {
    pub(super) fn read(asked: Value) -> Result<Request, Refused> {
        serde_json::from_value(asked).map_err(|e| Refused::BadRequest { why: e.to_string() })
    }

    /// Whether it's only about what's on the screen, so runs while a match
    /// loads.
    pub(super) fn on_screen(&self) -> bool {
        matches!(
            self,
            Request::Press { .. }
                | Request::Hover { .. }
                | Request::Ui {}
                | Request::Drag { .. }
                | Request::Slide { .. }
                | Request::Screenshot { .. }
        )
    }

    /// Whether it's about a match, so is refused outside one.
    fn in_match(&self) -> bool {
        !self.on_screen() && !matches!(self, Request::Key { .. } | Request::Quit {})
    }

    /// Its name, if it's a cheat.
    fn cheat(&self) -> Option<&'static str> {
        Some(match self {
            Request::Look { hidden: true, .. } => "look",
            Request::Create { .. } => "create",
            Request::Objects {} => "objects",
            Request::Triggers { .. } => "triggers",
            Request::PlayAs { .. } => "play_as",
            Request::Decide { .. } => "decide",
            Request::Stuck {} => "stuck",
            Request::DestroySelected {} => "destroy_selected",
            Request::Trace { .. } => "trace",
            Request::Stranded {} => "stranded",
            Request::Sun { .. } => "sun",
            _ => return None,
        })
    }
}

/// Carries out a request, answering with what it found, if anything.
pub(super) fn run(world: &mut World, request: Request) -> Result<Value, Refused> {
    if (world.get_resource::<Orders>()).is_some_and(Orders::multiplayer) {
        return Err(Refused::Shared);
    }
    if let Some(request) = request.cheat()
        && !world.get_resource::<crate::Dev>().is_some_and(|d| d.0)
    {
        return Err(Refused::Cheat { request });
    }
    let playing =
        (world.get_resource::<State<Screen>>()).is_some_and(|s| *s.get() == Screen::Match);
    if request.in_match() && !playing {
        return Err(Refused::NotInMatch);
    }
    let settle = |world: &mut World| world.resource_mut::<Driver>().settling = SETTLE_FRAMES;
    match request {
        Request::Press { button, mouse } => {
            let ui = interface::ui(world);
            let shown = ui
                .buttons
                .iter()
                .find(|b| b.id.eq_ignore_ascii_case(&button));
            let shown = shown.ok_or(Refused::Missing { button })?;
            if let Some(why) = &shown.dimmed {
                return Err(Refused::Dimmed {
                    button: shown.id.clone(),
                    why: why.clone(),
                });
            }
            interface::click_ui(world, &shown.id.clone(), mouse.into(), &[])?;
        }
        Request::Hover { button } => {
            super::input::hover(world, button.as_deref())?;
            settle(world);
        }
        Request::Click {
            mouse,
            held,
            on,
            to,
        } => {
            let lands = match (on, to) {
                (Target::Minimap(at), to) => Lands::Minimap { at, to },
                (_, Some(_)) => return Err("only a click on the minimap drags".into()),
                (Target::Object(id), _) if look::knows(world, id) => Lands::On(id),
                (Target::Beside(id), _) if look::knows(world, id) => Lands::Beside(id),
                (Target::Object(id) | Target::Beside(id), _) => {
                    return Err(Refused::Unknown { thing: id });
                }
                (Target::Map(at), _) => Lands::Ground(at),
            };
            let keys = held.iter().map(|held| match held {
                Held::Shift => KeyCode::ShiftLeft,
                Held::Ctrl => KeyCode::ControlLeft,
                Held::Alt => KeyCode::AltLeft,
            });
            let click = Click {
                button: mouse.into(),
                keys: keys.collect(),
                lands,
            };
            interface::aim(world, click)?;
        }
        Request::Key { key } => interface::key(world, &key)?,
        Request::SkipScene {} => interface::skip_cutscene(world)?,
        Request::Camera { at, zoom, pitch } => super::camera::aim(world, at, zoom, pitch)?,
        Request::Look { hidden, brief } => {
            return Ok(data(&look::Look::of(world, hidden, !brief)?));
        }
        Request::Ui {} => return Ok(data(&interface::ui(world))),
        Request::Drag { from, to } => interface::drag(world, &from, &to)?,
        Request::Slide { slider, share } => interface::slide(world, &slider, share)?,
        Request::Pause { paused } => interface::game_pause(world, paused)?,
        Request::Advance { seconds } => {
            let time = play::play_for(world, seconds)?;
            return Ok(data(&Played { time }));
        }
        Request::PlayOn { at_most, until } => {
            let awaited = until.as_deref().map(wake::Awaited::parse).transpose()?;
            let losing = std::mem::take(&mut world.resource_mut::<Driver>().losing);
            let playing = wake::PlayingOn::begin(world, at_most, awaited, losing)?;
            world.resource_mut::<Driver>().playing = Some(playing);
            // Its answer comes once play stops.
            return Ok(Value::Null);
        }
        Request::Outcome {} => {
            let sim = &world.resource::<crate::Sim>().0;
            return Ok(data(&play::Outcome::of(sim)));
        }
        Request::Record { file } => {
            return Ok(data(&play::recorded(world, file.as_deref())?));
        }
        Request::Save { file } => play::save(world, &file)?,
        Request::Screenshot { file: Some(file) } => interface::screenshot(world, &file),
        Request::Screenshot { file: None } => {
            return Err(Refused::BadRequest {
                why: "a screenshot needs a file to save to".into(),
            });
        }
        Request::Minimap { file, style } => return Ok(data(&minimap(world, &file, style)?)),
        Request::Overhead {
            file,
            across,
            style,
        } => {
            return Ok(data(&overhead::take(world, &file, across, style)?));
        }
        Request::Quit {} => _ = world.write_message(AppExit::Success),
        Request::Create {
            template,
            at,
            kingdom,
        } => {
            let ground = &world.resource::<crate::Loaded>().map.ground;
            let at = at.map(|at| super::camera::on_map(ground, at)).transpose()?;
            let owner = kingdom.map(|k| k.id(world)).transpose()?;
            return Ok(data(&play::raise(world, &template, at, owner)?));
        }
        Request::Objects {} => return Ok(data(&play::objects(&world.resource::<crate::Sim>().0))),
        Request::Triggers { id } => {
            return Ok(data(&play::triggers(
                &world.resource::<crate::Sim>().0,
                id,
            )?));
        }
        Request::PlayAs { kingdom } => {
            let id = kingdom.id(world)?;
            play::play_as(world, id);
            settle(world);
        }
        Request::Decide { kingdom, won } => {
            let id = kingdom.id(world)?;
            return Ok(data(&play::decide(world, id, won)?));
        }
        Request::Stuck {} => return Ok(data(&crate::watch::stuck_units(world))),
        Request::DestroySelected {} => play::destroy_selected(world)?,
        Request::Trace { id } => crate::watch::trace(world, id)?,
        Request::Stranded {} => {
            return Ok(data(&play::stranded(&world.resource::<crate::Sim>().0)));
        }
        Request::Sun { preset } => play::sun(world, &preset)?,
    }
    Ok(Value::Null)
}

/// A picture of the whole map saved: where, how far apart its grid lines
/// are in metres, and for a schematic, what it shows.
#[derive(serde::Serialize, schemars::JsonSchema)]
struct Minimap {
    file: String,
    step: f32,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    shown: Option<super::schematic::Shown>,
}

fn minimap(world: &mut World, file: &str, style: overhead::Style) -> Result<Minimap, Refused> {
    let (step, shown) = match style {
        overhead::Style::Schematic => {
            let size = super::schematic::map_size(world);
            let (step, shown) = super::schematic::save(world, [0.0, 0.0], size, false, file)?;
            (step, Some(shown))
        }
        overhead::Style::Rendered => (
            super::gridded::save_minimap(world, std::path::Path::new(file))?,
            None,
        ),
    };
    Ok(Minimap {
        file: file.into(),
        step,
        shown,
    })
}

/// How far `advance` has played the match, in game seconds.
#[derive(serde::Serialize, schemars::JsonSchema)]
struct Played {
    time: f32,
}

/// A JSON schema of what a request, by name, answers with when it's
/// done, which is `null` unless it says.
pub(super) fn answer_schema(request: &str) -> rmcp::model::JsonObject {
    use super::server::schema;
    match request {
        "look" => schema::<look::Look>(),
        "ui" => schema::<interface::Ui>(),
        "advance" => schema::<Played>(),
        "minimap" => schema::<Minimap>(),
        "overhead" => schema::<overhead::Taking>(),
        "play_on" => schema::<wake::PlayedOn>(),
        "outcome" | "decide" => schema::<play::Outcome>(),
        "record" => schema::<play::Recorded>(),
        "create" => schema::<play::Raised>(),
        "objects" => schema::<Vec<play::Object>>(),
        "triggers" => schema::<Vec<play::Trigger>>(),
        "stuck" => schema::<Vec<crate::watch::Stuck>>(),
        "stranded" => schema::<Vec<play::Stranded>>(),
        _ => schema::<()>(),
    }
}

fn overhead_across() -> f32 {
    overhead::ACROSS
}

/// Game seconds playing on takes unless told otherwise.
pub(super) fn a_minute() -> f32 {
    60.0
}

/// What an answer holds, as JSON.
pub(super) fn data(value: &impl serde::Serialize) -> Value {
    serde_json::to_value(value).expect("answers serialize")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(asked: &str) -> Result<Request, Refused> {
        Request::read(serde_json::from_str(asked).unwrap())
    }

    fn run(world: &mut World, asked: &str) -> Result<Value, Refused> {
        super::run(world, parse(asked).unwrap())
    }

    #[test]
    fn requests_are_read_by_name() {
        assert_eq!(
            parse(r#"{"request":"click","mouse":"right","on":{"map":[10,20.5]}}"#),
            Ok(Request::Click {
                mouse: Mouse::Right,
                held: Vec::new(),
                on: Target::Map([10.0, 20.5]),
                to: None,
            })
        );
        assert_eq!(
            parse(r#"{"request":"click","held":["shift"],"on":{"object":13392}}"#),
            Ok(Request::Click {
                mouse: Mouse::Left,
                held: vec![Held::Shift],
                on: Target::Object(13392),
                to: None,
            })
        );
        assert_eq!(
            parse(r#"{"request":"click","on":{"minimap":[5,6]},"to":[7,8]}"#),
            Ok(Request::Click {
                mouse: Mouse::Left,
                held: Vec::new(),
                on: Target::Minimap([5.0, 6.0]),
                to: Some([7.0, 8.0]),
            })
        );
        assert_eq!(
            parse(r#"{"request":"look"}"#),
            Ok(Request::Look {
                hidden: false,
                brief: false
            })
        );
        for wrong in [
            r#"{"request":"move","things":[1]}"#,
            r#"{"request":"press"}"#,
            r#"{"request":"look","seen":true}"#,
            r#""look""#,
        ] {
            let refused = parse(wrong);
            assert!(
                matches!(refused, Err(Refused::BadRequest { .. })),
                "{wrong}: {refused:?}"
            );
        }
    }

    #[test]
    fn a_refusal_is_its_kind_and_reason() {
        let dimmed = Refused::Dimmed {
            button: "action.pack".into(),
            why: "Cannot pack".into(),
        };
        assert_eq!(
            data(&dimmed),
            serde_json::json!({"error": "dimmed", "button": "action.pack", "why": "Cannot pack"})
        );
        let hidden = Refused::OutOfSight { thing: 13392 };
        assert_eq!(
            data(&hidden),
            serde_json::json!({"error": "out_of_sight", "thing": 13392})
        );
    }

    #[test]
    fn a_match_another_machine_shares_is_refused() {
        let mut world = World::new();
        let (_host, joined, _) = crate::orders::testing::joined(&[1]);
        world.insert_resource(joined);
        assert_eq!(run(&mut world, r#"{"request":"ui"}"#), Err(Refused::Shared));
    }

    #[test]
    fn a_cheat_is_refused_as_one_without_dev() {
        let mut world = World::new();
        world.insert_resource(State::new(Screen::Match));
        world.insert_resource(crate::Sim(crate::orders::testing::fresh()));
        for (line, request) in [
            (r#"{"request":"objects"}"#, "objects"),
            (r#"{"request":"look","hidden":true}"#, "look"),
            (r#"{"request":"decide","kingdom":"2","won":true}"#, "decide"),
            (r#"{"request":"stuck"}"#, "stuck"),
        ] {
            assert_eq!(run(&mut world, line), Err(Refused::Cheat { request }));
        }
        world.insert_resource(crate::Dev(true));
        let objects = run(&mut world, r#"{"request":"objects"}"#).unwrap();
        assert_eq!(objects[0]["kind"], "organization");
        assert_eq!(objects[0]["template"], "squad");
    }

    #[test]
    fn a_kingdom_is_named_by_id_or_name() {
        assert_eq!(
            parse(r#"{"request":"play_as","kingdom":782}"#),
            Ok(Request::PlayAs {
                kingdom: Kingdom::Id(782)
            })
        );
        assert_eq!(
            parse(r#"{"request":"decide","kingdom":"kingdom_1","won":false}"#),
            Ok(Request::Decide {
                kingdom: Kingdom::Name("kingdom_1".into()),
                won: false
            })
        );
    }

    #[test]
    fn only_what_is_on_screen_is_asked_outside_a_match() {
        let mut world = World::new();
        world.insert_resource(State::new(Screen::MainMenu));
        assert_eq!(
            run(&mut world, r#"{"request":"outcome"}"#),
            Err(Refused::NotInMatch)
        );
    }
}
