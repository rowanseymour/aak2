//! The game's [MCP](super::server) tools: the [playtester's](super::playtest),
//! and for scripts, one for each [request](super::requests) but those only a
//! command or a survey makes, taking its fields. A result's structured
//! content is the answer, as `ok` or, refused, `refused`. The same comes as
//! JSON text for a client that reads only that, and a screenshot as a picture
//! too.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use base64::Engine;
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool};
use serde_json::{Value, json};

use super::command::Asks;
use super::playtest::{self, Kept};
use super::remote::{Asked, Client};
use super::requests::{Request, answer_schema, data};
use super::server::{Tools, variants};

const INSTRUCTIONS: &str = "Drives a match as a person playing would. `survey` says what the \
    screen shows, and `command` gives orders to your things. The rest are for scripts, such as \
    `press` for getting through the menus. `advance`, which plays game time at once, and \
    `create` are cheats, refused unless the game runs with --dev.";

/// A game being driven, by whichever of its tools.
pub(crate) struct Game {
    pub(super) name: String,
    asking: Sender<Asked>,
    heard: Mutex<Receiver<Value>>,
    /// Held while a playtester's tool runs, as one makes several requests
    /// that another's mustn't come between.
    calling: Mutex<()>,
    /// Screenshots taken to no file of the client's, numbering the files
    /// they're kept in meanwhile.
    shots: AtomicU32,
    /// Where the playtester's calls are kept.
    pub(super) kept: Option<Kept>,
}

impl Game {
    /// The game called `name`, asking what `client` sends, keeping the
    /// playtester's calls in `log` if given.
    pub(crate) fn new(
        name: &str,
        client: Client,
        log: Option<PathBuf>,
    ) -> Result<Arc<Game>, String> {
        Ok(Arc::new(Game {
            name: name.to_string(),
            asking: client.asking,
            heard: Mutex::new(client.heard),
            calling: Mutex::new(()),
            shots: AtomicU32::new(0),
            kept: log.map(Kept::new).transpose()?,
        }))
    }

    /// What the screen has said since it was last asked.
    pub(super) fn heard(&self) -> Vec<Value> {
        let heard = self.heard.lock().expect("not poisoned");
        heard.try_iter().collect()
    }

    /// What the game answers `request` with, or the refusal, if it's still
    /// running.
    fn asked(&self, request: Value) -> Option<Result<Value, Value>> {
        let request = match Request::read(request) {
            Ok(request) => request,
            Err(refused) => return Some(Err(data(&refused))),
        };
        let (out, answer) = channel();
        self.asking.send((request, out)).ok()?;
        Some(answer.recv().ok()?.map_err(|refused| data(&refused)))
    }

    /// Calls any of the [`tools`].
    pub(super) fn call(&self, tool: &str, arguments: JsonObject) -> CallToolResult {
        if !playtest::TOOLS.contains(&tool) {
            return self.request(tool, arguments);
        }
        let _calling = self.calling.lock().unwrap_or_else(|e| e.into_inner());
        let asked = Value::Object(arguments.clone());
        let called = match tool {
            "command" => answered(playtest::command(self, arguments)),
            "survey" => answered(playtest::survey(self, arguments)),
            _ => self.request(tool, arguments),
        };
        if let Some(kept) = &self.kept {
            kept.keep(tool, asked, &called);
        }
        called
    }

    /// Makes the request `tool` names.
    fn request(&self, tool: &str, mut arguments: JsonObject) -> CallToolResult {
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
        let answer = self.ask(Value::Object(arguments));
        let failed = answer.is_err();
        let mut called = answered(answer);
        if let Some(file) = &file {
            if let (false, Ok(png)) = (failed, std::fs::read(file)) {
                let png = base64::engine::general_purpose::STANDARD.encode(png);
                called.content.push(ContentBlock::image(png, "image/png"));
            }
            if kept.is_none() {
                let _ = std::fs::remove_file(file);
            }
        }
        called
    }
}

impl Asks for Game {
    fn ask(&self, request: Value) -> Result<Value, Value> {
        self.asked(request)
            .unwrap_or_else(|| Err(json!({"error": "ended"})))
    }
}

/// An answer as a tool's result.
pub(super) fn answered(answer: Result<Value, Value>) -> CallToolResult {
    let (structured, failed) = match answer {
        Ok(ok) => (json!({"ok": ok}), false),
        Err(refused) => (json!({"refused": refused}), true),
    };
    let content = vec![ContentBlock::text(structured.to_string())];
    let mut called = match failed {
        true => CallToolResult::error(content),
        false => CallToolResult::success(content),
    };
    called.structured_content = Some(structured);
    called
}

/// The requests that aren't tools, since only a command or a survey makes
/// them.
const INNER: [&str; 8] = [
    "camera",
    "hover",
    "click",
    "key",
    "skip_scene",
    "look",
    "minimap",
    "overhead",
];

/// Every tool there is, the playtester's first.
pub(crate) fn tools() -> Vec<Tool> {
    let refused = json!({
        "type": "object",
        "description": "Why it was refused: its `error` is its kind, such as `dimmed`, \
            the rest says why.",
    });
    let requests = (variants::<Request>("request").into_iter())
        .filter(|tool| !INNER.contains(&tool.name.as_ref()))
        .map(|tool| {
            let output = json!({
                "type": "object",
                "properties": {"ok": answer_schema(&tool.name), "refused": refused},
            });
            let Value::Object(output) = output else {
                unreachable!()
            };
            tool.with_raw_output_schema(Arc::new(output))
        });
    let mut tools = playtest::tools();
    tools.extend(requests);
    tools.sort_by_key(|t| !playtest::TOOLS.contains(&t.name.as_ref()));
    tools
}

/// The game as a script drives it: with every tool.
pub(crate) struct Scripts(pub(crate) Arc<Game>);

impl Tools for Scripts {
    fn name(&self) -> &str {
        &self.0.name
    }

    fn instructions(&self) -> &str {
        INSTRUCTIONS
    }

    fn tools(&self) -> Vec<Tool> {
        tools()
    }

    fn call(&self, tool: &str, arguments: JsonObject) -> CallToolResult {
        self.0.call(tool, arguments)
    }

    /// Ends the game, as nobody's left to play it: as Quit would, or at
    /// once where that's refused, in a match another machine shares. Left
    /// unanswered, the game is already ending.
    fn closed(&self) {
        let quit = self.0.asked(json!({"request": "quit"}));
        if quit.is_some_and(|q| q.is_err()) {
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
        call_on(world, Scripts(game), tool, arguments)
    }

    /// Calls `tool` of the ones `tools` serves, as [`call`] does.
    fn call_on(
        world: &mut World,
        tools: impl Tools + 'static,
        tool: &str,
        arguments: Value,
    ) -> Value {
        let Value::Object(arguments) = arguments else {
            panic!("arguments are an object")
        };
        let tool = tool.to_string();
        let calling = std::thread::spawn(move || tools.call(&tool, arguments));
        while !calling.is_finished() {
            super::super::run(world);
            std::thread::yield_now();
        }
        serde_json::to_value(calling.join().unwrap()).unwrap()
    }

    /// A match being played, and the tools that ask it.
    fn playing() -> (World, Arc<Game>) {
        playing_keeping(None)
    }

    /// A match being played, and the tools that ask it, keeping a
    /// playtester's calls in `log` if given.
    fn playing_keeping(log: Option<PathBuf>) -> (World, Arc<Game>) {
        let mut world = World::new();
        world.init_resource::<super::super::Driver>();
        world.init_resource::<bevy::time::Time<bevy::time::Real>>();
        world.insert_resource(State::new(Screen::Match));
        world.insert_resource(crate::Sim(crate::orders::testing::fresh()));
        let (remote, client) = super::super::Remote::new();
        world.insert_resource(remote);
        (world, Game::new("aa", client, log).unwrap())
    }

    /// Gives a match what a look at it takes.
    fn seen(world: &mut World) {
        world.insert_resource(crate::Local(Some(1)));
        world.init_resource::<crate::Selection>();
        world.init_resource::<crate::Orders>();
    }

    #[test]
    fn a_request_is_a_tool_unless_only_a_playtesters_make_it() {
        let tools = tools();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        let requests = variants::<Request>("request");
        for inner in INNER {
            assert!(requests.iter().any(|r| r.name == inner), "{inner}");
            assert!(!names.contains(&inner), "{inner}: {names:?}");
        }
        for name in ["press", "advance", "screenshot", "create"] {
            assert!(names.contains(&name), "{name}: {names:?}");
        }
        assert_eq!(names.iter().filter(|n| **n == "press").count(), 1);
        let tool = |name: &str| tools.iter().find(|t| t.name == name).unwrap();
        let orders = &tool("command").input_schema["properties"]["orders"]["items"];
        assert!(orders.to_string().contains("\"do\""), "{orders}");
        let press = tool("press");
        let input = Value::Object((*press.input_schema).clone());
        assert_eq!(input["required"], json!(["button"]));
        let said = press.description.as_deref().unwrap();
        assert!(said.starts_with("Presses a button"));
        // What an answer leaves out isn't required.
        let ui = tool("ui").output_schema.as_ref().unwrap();
        let button = &ui["properties"]["ok"]["properties"]["buttons"]["items"];
        assert_eq!(button["required"], json!(["id"]), "{button}");
        let output = tool("speed").output_schema.as_ref().unwrap();
        let ok = &output["properties"]["ok"];
        assert!(ok["properties"]["speed"].is_object(), "{ok}");
    }

    #[test]
    fn a_playtester_has_only_its_own_tools() {
        let (mut world, game) = playing();
        let playtester = playtest::Playtester(game);
        let tools = playtester.tools();
        let mut names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        names.sort();
        assert_eq!(names, ["command", "press", "speed", "survey"]);
        world.insert_resource(crate::Dev(true));
        let template = JsonObject::from_iter([("template".into(), json!("squad"))]);
        assert_eq!(playtester.call("create", template).is_error, Some(true));
    }

    #[test]
    fn a_survey_says_all_that_was_heard_since_the_last() {
        let (mut world, game) = playing();
        let hi = json!({"event": "subtitle", "at": 1.0, "text": "Hi"});
        world.resource::<super::super::Remote>().tell(hi.clone());
        // Neither another tool nor a refused survey takes it.
        call(&mut world, game.clone(), "ui", json!({}));
        world.insert_resource(State::new(Screen::MainMenu));
        let called = call(&mut world, game.clone(), "survey", json!({}));
        let refused = &called["structuredContent"]["refused"];
        assert_eq!(refused["error"], "not_in_match", "{called}");
        world.insert_resource(State::new(Screen::Match));
        seen(&mut world);
        let called = call(&mut world, game.clone(), "survey", json!({}));
        let ok = &called["structuredContent"]["ok"];
        assert_eq!(ok["heard"], json!([hi]), "{called}");
        assert!(ok["things"].is_array());
        assert!(ok.get("buttons").is_none());
        let called = call(&mut world, game, "survey", json!({}));
        assert_eq!(called["structuredContent"]["ok"]["heard"], json!([]));
    }

    #[test]
    fn a_pause_holds_until_the_match_is_played_on() {
        let (mut world, game) = playing();
        seen(&mut world);
        for state in [true, false] {
            let called = call(&mut world, game.clone(), "pause", json!({"state": state}));
            assert_eq!(called["isError"], false, "{called}");
            let called = call(&mut world, game.clone(), "survey", json!({}));
            assert_eq!(called["structuredContent"]["ok"]["paused"], state);
        }
    }

    #[test]
    fn a_survey_pauses_the_match_only_when_asked() {
        let (mut world, game) = playing();
        seen(&mut world);
        for asked in [json!({}), json!({"pause": false})] {
            let called = call(&mut world, game.clone(), "survey", asked);
            assert_eq!(called["structuredContent"]["ok"]["paused"], false);
        }
        // One that doesn't ask leaves a paused match paused.
        for asked in [json!({"pause": true}), json!({})] {
            let called = call(&mut world, game.clone(), "survey", asked);
            let ok = &called["structuredContent"]["ok"];
            assert_eq!(ok["paused"], true, "{called}");
            assert!(ok.get("pause").is_none(), "{called}");
        }
        let called = call(&mut world, game, "survey", json!({"paused": true}));
        let refused = &called["structuredContent"]["refused"];
        assert_eq!(refused["error"], "bad_request", "{called}");
    }

    #[test]
    fn a_command_plays_a_paused_match_on_unless_asked_not_to() {
        let (mut world, game) = playing();
        seen(&mut world);
        let paused = |world: &World| world.resource::<crate::Orders>().pausing();
        call(&mut world, game.clone(), "pause", json!({"state": true}));
        call(
            &mut world,
            game.clone(),
            "command",
            json!({"resume": false}),
        );
        assert!(paused(&world));
        call(
            &mut world,
            game.clone(),
            "command",
            json!({"orders": "none"}),
        );
        assert!(paused(&world), "a command that can't be read does nothing");
        call(&mut world, game, "command", json!({}));
        assert!(!paused(&world));
    }

    #[test]
    fn a_cheat_is_refused_without_dev() {
        let (mut world, game) = playing();
        let called = call(&mut world, game, "create", json!({"template": "squad"}));
        assert_eq!(called["isError"], true);
        let refused = &called["structuredContent"]["refused"];
        assert_eq!(*refused, json!({"error": "cheat", "request": "create"}));
    }

    #[test]
    fn arguments_it_does_not_take_are_refused() {
        let (mut world, game) = playing();
        let called = call(&mut world, game, "ui", json!({"request": "quit", "x": 1}));
        let refused = &called["structuredContent"]["refused"];
        assert_eq!(refused["error"], "bad_request", "{called}");
    }

    #[test]
    fn each_of_a_playtesters_calls_is_kept_with_its_answer() {
        let dir = std::env::temp_dir().join(format!("mcp-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (mut world, game) = playing_keeping(Some(dir.clone()));
        let asked = json!({"orders": "none", "why": "a bad command"});
        let called = call(&mut world, game.clone(), "command", asked.clone());
        call(&mut world, game.clone(), "survey", json!({"at": 1}));
        call(&mut world, game, "ui", json!({}));
        let log = std::fs::read_to_string(dir.join("calls.jsonl")).unwrap();
        let lines: Vec<Value> = log
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2, "{log}");
        assert_eq!(
            lines[0],
            json!({"survey": 0, "tool": "command", "asked": asked,
                   "answer": called["structuredContent"]})
        );
        assert_eq!(lines[0]["answer"]["refused"]["error"], "bad_request");
        assert_eq!(lines[1]["tool"], "survey");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
