//! The game's [MCP](crate::mcp) tools: one for each [request](super::requests)
//! and each [order](super::turn), taking its fields and answering in turn
//! with everything else asked, and `turn`, which gives orders, plays on and
//! looks in one. A result's structured content is the reply, as `ok` or,
//! refused, `refused`, with `heard`: what the screen has said since the
//! call before. The same comes as JSON text for a client that reads only
//! that, and a screenshot as a picture too.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use base64::Engine;
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool};
use serde_json::{Value, json};

use super::remote::Asked;
use super::requests::{Request, answer_schema};
use super::turn::{Asks, Order, Player, Turn};
use super::{Remote, look};
use crate::mcp::{Tools, schema, variants};

const INSTRUCTIONS: &str = "Plays a match as a person playing would. `turn` is the way to \
    play: it gives orders to your things in the words `look` lists for each, and calls in \
    special operations and opens panels, then plays the match on until something needs you, \
    and says what the screen shows then. `look` says what the screen shows, with the ids of \
    what can be clicked. The other tools are single orders and the presses, clicks and keys \
    they're made of, for testing the interface itself. Each result also says what the screen has said since the call before. Cheats are \
    refused unless the game runs with --dev.";

const TURN: &str = "Plays a turn: closes a panel left open, gives the orders in turn, each \
    with what one of the things' `orders` in `look` lists, and does the rest of what's asked, \
    then plays the match on until something needs you, and answers with each order's result, why play stopped and what the \
    screen shows then. A refused order doesn't stop the rest. Play stops for what you'd turn \
    to (something said, one of yours attacked, lost, come out or stopped, an enemy's thing \
    first in sight), or with `until` only for what it names, and in any case once the match is \
    over or `at_most` game seconds are gone. With no orders it's a wait; with `at_most` 0 it \
    plays no time, which makes it a look.";

pub(crate) struct Game {
    name: String,
    tools: Vec<Tool>,
    asking: Sender<Asked>,
    heard: Mutex<Receiver<String>>,
    /// Screenshots taken to no file of the client's, numbering the files
    /// they're kept in meanwhile.
    shots: AtomicU32,
}

impl Game {
    /// The tools of the game called `name`, asking what `remote` takes.
    pub(crate) fn new(name: &str, remote: &Remote) -> Arc<Game> {
        let (asking, heard) = remote.client();
        Arc::new(Game {
            name: name.to_string(),
            tools: tools(),
            asking,
            heard: Mutex::new(heard),
            shots: AtomicU32::new(0),
        })
    }

    /// What the screen has said since it was last asked.
    fn heard(&self) -> Vec<Value> {
        let heard = self.heard.lock().expect("not poisoned");
        (heard.try_iter())
            .filter_map(|line| serde_json::from_str(&line).ok())
            .collect()
    }

    /// Plays a turn, as [`TURN`] says.
    fn turn(&self, arguments: JsonObject) -> CallToolResult {
        let turn = match Turn::read(Value::Object(arguments)) {
            Ok(turn) => turn,
            Err(refused) => return refused_with(refused, self.heard()),
        };
        let mut taken = Player { game: self }.take(&turn);
        let played = match turn.at_most > 0.0 {
            true => {
                let asked = json!({"request": "play_on", "at_most": turn.at_most,
                                   "until": turn.until});
                self.ask(asked)
                    .unwrap_or_else(|refused| json!({"refused": refused}))
            }
            false => Value::Null,
        };
        let seen = self.ask(json!({"request": "look"}));
        if seen.as_ref().is_err_and(|e| e["error"] == "ended") {
            return CallToolResult::error(vec![ContentBlock::text("the game has ended")]);
        }
        let mut seen = seen.unwrap_or(Value::Null);
        // A turn is played by what's to be done, not by what's pressed.
        if let Some(seen) = seen.as_object_mut() {
            seen.remove("buttons");
            seen.remove("tip");
        }
        taken["played"] = played;
        taken["look"] = seen;
        taken["heard"] = Value::Array(self.heard());
        let structured = taken;
        let mut called = CallToolResult::success(vec![ContentBlock::text(structured.to_string())]);
        called.structured_content = Some(structured);
        called
    }

    /// Gives one order, as a turn would without playing on.
    fn order(&self, order: Order) -> CallToolResult {
        let given = Player { game: self }.give(&order);
        let heard = self.heard();
        match given {
            Ok(ok) => {
                let structured = json!({"ok": ok, "heard": heard});
                let mut called =
                    CallToolResult::success(vec![ContentBlock::text(structured.to_string())]);
                called.structured_content = Some(structured);
                called
            }
            Err(refused) => refused_with(refused, heard),
        }
    }
}

fn refused_with(refused: Value, heard: Vec<Value>) -> CallToolResult {
    let structured = json!({"refused": refused, "heard": heard});
    let mut called = CallToolResult::error(vec![ContentBlock::text(structured.to_string())]);
    called.structured_content = Some(structured);
    called
}

impl Asks for Game {
    fn ask(&self, request: Value) -> Result<Value, Value> {
        let Some(mut replied) = self.asked(&request) else {
            return Err(json!({"error": "ended"}));
        };
        match replied.get("error") {
            Some(_) => Err(replied),
            None => Ok(replied["ok"].take()),
        }
    }
}

impl Game {
    /// What the game replies to `request`, if it's still running.
    fn asked(&self, request: &Value) -> Option<Value> {
        let (out, reply) = channel();
        self.asking.send((request.to_string(), out)).ok()?;
        serde_json::from_str(&reply.recv().ok()?).ok()
    }
}

/// The names of the requests, which an order of the same name, such as
/// `press`, doesn't take as a tool of its own.
fn requests() -> Vec<String> {
    let requests = variants::<Request>("request").into_iter();
    requests.map(|t| t.name.to_string()).collect()
}

pub(crate) fn tools() -> Vec<Tool> {
    let heard = Value::Object(schema::<Vec<look::Heard>>());
    let refused = json!({
        "type": "object",
        "description": "Why it was refused: its `error` is its kind, such as `dimmed`, \
            the rest says why.",
    });
    let tools = (variants::<Request>("request").into_iter())
        .map(|tool| {
            let output = json!({
                "type": "object",
                "properties": {
                    "ok": answer_schema(&tool.name),
                    "refused": refused,
                    "heard": heard,
                },
                "required": ["heard"],
            });
            let Value::Object(output) = output else {
                unreachable!()
            };
            tool.with_raw_output_schema(Arc::new(output))
        })
        .collect::<Vec<_>>();
    let names = requests();
    let orders = variants::<Order>("order").into_iter();
    let orders = orders.filter(|t| !names.iter().any(|r| *r == t.name));
    let turn = Tool::new("turn", TURN, schema::<Turn>());
    [vec![turn], orders.collect(), tools].concat()
}

impl Tools for Game {
    fn name(&self) -> &str {
        &self.name
    }

    fn instructions(&self) -> &str {
        INSTRUCTIONS
    }

    fn tools(&self) -> &[Tool] {
        &self.tools
    }

    fn call(&self, tool: &str, mut arguments: JsonObject) -> CallToolResult {
        if tool == "turn" {
            return self.turn(arguments);
        }
        if !requests().iter().any(|r| r == tool) {
            arguments.insert("order".into(), tool.into());
            return match serde_json::from_value::<Order>(Value::Object(arguments)) {
                Ok(order) => self.order(order),
                Err(e) => refused_with(
                    json!({"error": "bad_request", "why": e.to_string()}),
                    self.heard(),
                ),
            };
        }
        let shot = tool == "screenshot";
        let kept = arguments
            .get("file")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        let file = shot.then(|| {
            kept.clone().unwrap_or_else(|| {
                let n = self.shots.fetch_add(1, Ordering::Relaxed);
                let name = format!("{}-mcp-{}-{n}.png", self.name, std::process::id());
                let file = std::env::temp_dir().join(name);
                arguments.insert("file".into(), file.display().to_string().into());
                file
            })
        });
        arguments.insert("request".into(), tool.into());
        let Some(mut replied) = self.asked(&Value::Object(arguments)) else {
            return CallToolResult::error(vec![ContentBlock::text("the game has ended")]);
        };
        let heard = self.heard();
        let failed = replied.get("error").is_some();
        let structured = match failed {
            true => json!({"refused": replied, "heard": heard}),
            false => json!({"ok": replied["ok"].take(), "heard": heard}),
        };
        let mut content = vec![ContentBlock::text(structured.to_string())];
        if let Some(file) = &file {
            if let (false, Ok(png)) = (failed, std::fs::read(file)) {
                let png = base64::engine::general_purpose::STANDARD.encode(png);
                content.push(ContentBlock::image(png, "image/png"));
            }
            if kept.is_none() {
                let _ = std::fs::remove_file(file);
            }
        }
        let mut called = match failed {
            true => CallToolResult::error(content),
            false => CallToolResult::success(content),
        };
        called.structured_content = Some(structured);
        called
    }

    /// Ends the game, as nobody's left to play it: as Quit would, or at
    /// once where that's refused, in a match another machine shares. Left
    /// unanswered, the game is already ending.
    fn closed(&self) {
        let quit = self.asked(&json!({"request": "quit"}));
        if quit.is_some_and(|q| q.get("error").is_some()) {
            std::process::exit(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;

    use super::*;
    use crate::Screen;

    /// Calls `tool` from another thread while the game runs what's asked,
    /// for what it came to.
    fn call(world: &mut World, game: Arc<Game>, tool: &str, arguments: Value) -> Value {
        let Value::Object(arguments) = arguments else {
            panic!("arguments are an object")
        };
        let tool = tool.to_string();
        let calling = std::thread::spawn(move || game.call(&tool, arguments));
        while !calling.is_finished() {
            super::super::run(world);
            std::thread::yield_now();
        }
        serde_json::to_value(calling.join().unwrap()).unwrap()
    }

    fn playing() -> World {
        let mut world = World::new();
        world.init_resource::<super::super::Driver>();
        world.init_resource::<bevy::time::Time<bevy::time::Real>>();
        world.insert_resource(State::new(Screen::Match));
        world.insert_resource(crate::Sim(crate::orders::testing::fresh()));
        world.insert_resource(Remote::new());
        world
    }

    #[test]
    fn every_request_is_a_tool_answering_with_its_reply() {
        let tools = tools();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        for name in [
            "turn",
            "move",
            "explain",
            "press",
            "click",
            "look",
            "advance",
            "play_on",
            "screenshot",
            "create",
            "sun",
        ] {
            assert!(names.contains(&name), "{name}: {names:?}");
        }
        assert_eq!(names.iter().filter(|n| **n == "press").count(), 1);
        let turn = tools.iter().find(|t| t.name == "turn").unwrap();
        let orders = &turn.input_schema["properties"]["orders"]["items"];
        assert!(orders.to_string().contains("\"do\""), "{orders}");
        let press = tools.iter().find(|t| t.name == "press").unwrap();
        let input = Value::Object((*press.input_schema).clone());
        assert_eq!(input["required"], json!(["button"]));
        assert!(
            press
                .description
                .as_deref()
                .unwrap()
                .starts_with("Presses a button")
        );
        let look = tools.iter().find(|t| t.name == "look").unwrap();
        let output = Value::Object((**look.output_schema.as_ref().unwrap()).clone());
        let ok = &output["properties"]["ok"];
        assert!(ok["properties"]["things"].is_object(), "{ok}");
        let heard = &output["properties"]["heard"]["items"];
        assert!(heard.get("oneOf").is_some(), "{heard}");
    }

    #[test]
    fn a_call_is_answered_with_what_was_heard_since_the_last() {
        let mut world = playing();
        let game = Game::new("aa", world.resource::<Remote>());
        world
            .resource::<Remote>()
            .tell(r#"{"event":"subtitle","at":1.0,"text":"Hi"}"#);
        let called = call(&mut world, game.clone(), "outcome", json!({}));
        assert_eq!(called["isError"], false);
        let structured = &called["structuredContent"];
        assert_eq!(structured["ok"]["over"], false);
        assert_eq!(
            structured["heard"],
            json!([{"event": "subtitle", "at": 1.0, "text": "Hi"}])
        );
        let called = call(&mut world, game, "outcome", json!({}));
        assert_eq!(called["structuredContent"]["heard"], json!([]));
    }

    #[test]
    fn a_cheat_is_refused_without_dev() {
        let mut world = playing();
        let game = Game::new("aa", world.resource::<Remote>());
        let called = call(&mut world, game.clone(), "objects", json!({}));
        assert_eq!(called["isError"], true);
        let refused = &called["structuredContent"]["refused"];
        assert_eq!(*refused, json!({"error": "cheat", "request": "objects"}));
        world.insert_resource(crate::Dev(true));
        let called = call(&mut world, game, "objects", json!({}));
        assert_eq!(called["isError"], false);
        assert!(called["structuredContent"]["ok"].is_array());
    }

    #[test]
    fn arguments_it_does_not_take_are_refused() {
        let mut world = playing();
        let game = Game::new("aa", world.resource::<Remote>());
        let called = call(
            &mut world,
            game,
            "outcome",
            json!({"request": "quit", "x": 1}),
        );
        let refused = &called["structuredContent"]["refused"];
        assert_eq!(refused["error"], "bad_request", "{called}");
    }
}
