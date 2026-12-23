//! What a playtester plays with: `command`, which gives
//! [orders](super::command), `survey`, which says what the screen shows and
//! has said, and `pause` and `speed`. None waits for the match, which plays
//! on in real time between calls unless it's paused, so a playtester pauses
//! it to think, and waits by itself for what it ordered to come about. A
//! playtester's command plays a paused match on before pressing anything, as
//! a mission's triggers only follow presses made while it plays
//! ([triggers#script-heard-by-press]).
//!
//! Given a folder to keep a log in, each survey is numbered and saves
//! pictures there, the `minimap`'s, the `overhead`'s and a screenshot, which
//! its answer names in `pictures`. Each call of these tools adds a line to
//! `calls.jsonl` there with the last survey's number, what was asked and its
//! answer, so a run can be gone over once it's played.
//!
//! [triggers#script-heard-by-press]: ../../../../docs/spec/triggers.toml

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rmcp::model::{CallToolResult, JsonObject, Tool};
use serde_json::{Value, json};

use super::command::{Asks, Command, Player};
use super::mcp::{Game, answered};
use super::server::{Tools, schema};

/// The tools a playtester has.
pub(super) const TOOLS: [&str; 4] = ["command", "survey", "pause", "speed"];

const INSTRUCTIONS: &str = "Plays a match as a person playing would. `survey` says what the \
    screen shows and has said, and `command` gives orders to your things in the words `survey` \
    lists for each, calls in special operations and opens panels. The match plays on in real \
    time between calls: `pause` it while you survey and think. A `command` plays it on, then \
    wait for what you ordered to come about. `speed` makes waits shorter.";

/// What a playtester is told besides [`COMMAND`].
const PLAYS_ON: &str = " A paused match is played on before anything's pressed, and left playing.";

/// What a script, whose commands leave a paused match paused, is told
/// besides [`COMMAND`].
const STAYS_PAUSED: &str = " Orders given while the match is paused are taken and paid for, but \
    your things only act on them once it plays on, and a mission sees only what's selected then: \
    to select what one asks for, make that the last order and play on.";

const COMMAND: &str = "Gives orders, each to some of your things with what one of their `orders` \
    in `survey` lists, and does the rest of what's asked, answering with whether each was \
    accepted. A refused one doesn't stop the rest. It doesn't wait to see what comes of \
    them: a later `survey` shows how they went. A panel left open is closed first.";

const SURVEY: &str = "What the screen shows now: the time, what you have, your objectives, the \
    things you know of, with what yours can be ordered to do, and how the match came out once \
    it's over, by its `outcome`, or its `debriefing` if it's gone on to that; and in `heard`, all the screen has said since the last survey.";

/// Where the calls made are kept, and the surveys taken so far.
pub(super) struct Kept {
    dir: PathBuf,
    log: std::sync::Mutex<std::fs::File>,
    surveys: AtomicU32,
}

/// The pictures each survey kept saves, by the request that takes each.
const PICTURES: [&str; 3] = ["minimap", "overhead", "screenshot"];

impl Kept {
    pub(super) fn new(dir: PathBuf) -> Result<Kept, String> {
        let opened = std::fs::create_dir_all(&dir).and_then(|_| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("calls.jsonl"))
        });
        let log = opened.map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Kept {
            dir,
            log: std::sync::Mutex::new(log),
            surveys: AtomicU32::new(0),
        })
    }

    pub(super) fn keep(&self, tool: &str, asked: Value, called: &CallToolResult) {
        let line = json!({"survey": self.surveys.load(Ordering::Relaxed), "tool": tool,
                          "asked": asked, "answer": called.structured_content});
        let mut log = self.log.lock().expect("not poisoned");
        if let Err(e) = writeln!(log, "{line}") {
            bevy::log::error!("mcp log: {e}");
        }
    }

    /// Saves the next survey's pictures, answering with its number and with
    /// what each request said of its own and its file; one the game couldn't
    /// take is left out.
    fn pictures(&self, game: &Game) -> (u32, Value) {
        let n = self.surveys.fetch_add(1, Ordering::Relaxed) + 1;
        let mut pictures = serde_json::Map::new();
        for request in PICTURES {
            let file = self.dir.join(format!("{n:03}-{request}.png"));
            let file = file.display().to_string();
            let Ok(ok) = game.ask(json!({"request": request, "file": file})) else {
                continue;
            };
            let mut picture = match ok {
                Value::Object(said) => said,
                _ => serde_json::Map::new(),
            };
            picture.insert("file".into(), file.into());
            pictures.insert(request.into(), Value::Object(picture));
        }
        (n, Value::Object(pictures))
    }
}

/// The two of the tools that aren't requests of their own.
pub(super) fn tools() -> Vec<Tool> {
    let mut nothing = JsonObject::new();
    nothing.insert("type".into(), "object".into());
    nothing.insert("additionalProperties".into(), false.into());
    vec![
        Tool::new(
            "command",
            format!("{COMMAND}{STAYS_PAUSED}"),
            schema::<Command>(),
        ),
        Tool::new("survey", SURVEY, nothing),
    ]
}

/// Gives a command, as [`COMMAND`] says.
pub(super) fn command(game: &Game, arguments: JsonObject) -> Result<Value, Value> {
    let command = Command::read(Value::Object(arguments))?;
    Ok(Player { game }.take(&command))
}

/// Takes a survey, as [`SURVEY`] says. A refused one leaves what's been
/// said for the next.
pub(super) fn survey(game: &Game, arguments: JsonObject) -> Result<Value, Value> {
    if !arguments.is_empty() {
        return Err(json!({"error": "bad_request", "why": "survey takes nothing"}));
    }
    let mut seen = game.ask(json!({"request": "look"}))?;
    let fields = seen.as_object_mut().expect("a look is an object");
    // A match is played by what's to be done, not by what's pressed.
    fields.remove("buttons");
    fields.remove("tip");
    fields.insert("heard".into(), Value::Array(game.heard()));
    if let Some(kept) = &game.kept {
        let (n, pictures) = kept.pictures(game);
        fields.insert("survey".into(), n.into());
        fields.insert("pictures".into(), pictures);
    }
    Ok(seen)
}

/// The game as a playtester plays it: with [`TOOLS`] alone.
pub(crate) struct Playtester(pub(crate) Arc<Game>);

impl Tools for Playtester {
    fn name(&self) -> &str {
        &self.0.name
    }

    fn instructions(&self) -> &str {
        INSTRUCTIONS
    }

    fn tools(&self) -> Vec<Tool> {
        let tools = super::mcp::tools().into_iter();
        let mut tools: Vec<Tool> = tools.filter(|t| TOOLS.contains(&t.name.as_ref())).collect();
        for tool in tools.iter_mut().filter(|t| t.name == "command") {
            tool.description = Some(format!("{COMMAND}{PLAYS_ON}").into());
        }
        tools
    }

    fn call(&self, tool: &str, arguments: JsonObject) -> CallToolResult {
        if !TOOLS.contains(&tool) {
            return answered(Err(json!({"error": "bad_request", "why": "no such tool"})));
        }
        if tool == "command" && Command::read(Value::Object(arguments.clone())).is_ok() {
            // Refused where there's no match to play on, which the command's
            // own answer shows.
            let _ = self.0.ask(json!({"request": "pause", "state": false}));
        }
        self.0.call(tool, arguments)
    }
}
