//! What a playtester plays with: `command`, which gives
//! [orders](super::command), `survey`, which says what the screen shows and
//! has said, `press`, for the buttons a command has no words for, and
//! `speed`. None waits for the match, which plays on in real time between
//! calls unless it's paused, so a playtester has a survey pause it to think
//! and a command play it on, and waits by itself for what it ordered to come
//! about.
//!
//! Given a folder to keep a log in, each survey is numbered and saves
//! pictures there, the `minimap`'s, the `overhead`'s and a screenshot, which
//! its answer names in `pictures`. Each call of these tools adds a line to
//! `calls.jsonl` there with the last survey's number, what was asked and its
//! answer, so a run can be gone over once it's played.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rmcp::model::{CallToolResult, JsonObject, Tool};
use serde::Deserialize;
use serde_json::{Value, json};

use super::command::{Asks, Command, Player};
use super::mcp::{Game, answered};
use super::server::{Tools, schema};

/// The tools a playtester has.
pub(super) const TOOLS: [&str; 4] = ["command", "survey", "press", "speed"];

const INSTRUCTIONS: &str = "Plays a match as a person playing would. `survey` says what the \
    screen shows and has said, and `command` gives orders to your things in the words `survey` \
    lists for each and calls in special operations. `press` is only for buttons `command` has \
    no words for, such as a panel's. The match plays on in real time between calls: \
    have a `survey` pause it while you think. A `command` plays it on, then wait for what you \
    ordered to come about. `speed` makes waits shorter.";

const COMMAND: &str = "Gives orders, each to some of your things with what one of their `orders` \
    in `survey` lists, and does the rest of what's asked, answering with whether each was \
    accepted. A refused one doesn't stop the rest. It doesn't wait to see what comes of \
    them: a later `survey` shows how they went. One that asks for nothing only \
    plays a paused match on.";

const SURVEY: &str = "What the screen shows now: the time, what you have, your objectives, the \
    things you know of, with what yours can be ordered to do, and how the match came out once \
    it's over, by its `outcome`, or its `debriefing` if it's gone on to that; and in `heard`, all the screen has said since the last survey.";

/// How to take a survey.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Survey {
    /// Pauses the match, which stays paused after: the survey says how it
    /// stands paused, with its screenshot from just before. A pause asked
    /// for during a scripted scene comes once it ends.
    #[serde(default)]
    pause: bool,
}

/// Where the calls made are kept, and the surveys taken so far.
pub(super) struct Kept {
    dir: PathBuf,
    log: std::sync::Mutex<std::fs::File>,
    surveys: AtomicU32,
}

/// The plans each survey kept saves beside its screenshot, by the request
/// that takes each.
const PLANS: [&str; 2] = ["minimap", "overhead"];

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

    /// The number of the survey being taken, which counts once it's
    /// [`Kept::taken`].
    fn next(&self) -> u32 {
        self.surveys.load(Ordering::Relaxed) + 1
    }

    fn taken(&self, n: u32) {
        self.surveys.store(n, Ordering::Relaxed);
    }

    /// Saves one of survey `n`'s pictures, answering with what its request
    /// said of it and its file, or nothing if the game couldn't take it.
    fn picture(&self, game: &Game, n: u32, request: &str) -> Option<Value> {
        let file = self.dir.join(format!("{n:03}-{request}.png"));
        let file = file.display().to_string();
        let ok = game.ask(json!({"request": request, "file": file})).ok()?;
        let mut picture = match ok {
            Value::Object(said) => said,
            _ => serde_json::Map::new(),
        };
        picture.insert("file".into(), file.into());
        Some(Value::Object(picture))
    }
}

/// The two of the tools that aren't requests of their own.
pub(super) fn tools() -> Vec<Tool> {
    vec![
        Tool::new("command", COMMAND, schema::<Command>()),
        Tool::new("survey", SURVEY, schema::<Survey>()),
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
    let asked: Survey = serde_json::from_value(Value::Object(arguments))
        .map_err(|e| json!({"error": "bad_request", "why": e.to_string()}))?;
    let kept = game.kept.as_ref().map(|kept| (kept, kept.next()));
    // Before the pause, which writes "Paused" across the screen.
    let screenshot = kept.and_then(|(kept, n)| kept.picture(game, n, "screenshot"));
    // A match that can't be paused, such as one that's over, is still seen.
    let paused = match asked.pause {
        true => game.ask(json!({"request": "pause", "state": true})),
        false => Ok(Value::Null),
    };
    let mut seen = game.ask(json!({"request": "look"}))?;
    let fields = seen.as_object_mut().expect("a look is an object");
    // A match is played by what's to be done, not by what's pressed.
    fields.remove("buttons");
    fields.remove("tip");
    fields.insert("heard".into(), Value::Array(game.heard()));
    if let Err(refused) = paused {
        fields.insert("pause".into(), json!({"refused": refused}));
    }
    if let Some((kept, n)) = kept {
        let plans = PLANS.map(|plan| (plan, kept.picture(game, n, plan)));
        let pictures: serde_json::Map<String, Value> = (plans.into_iter())
            .chain([("screenshot", screenshot)])
            .filter_map(|(name, picture)| Some((name.to_string(), picture?)))
            .collect();
        kept.taken(n);
        fields.insert("survey".into(), n.into());
        fields.insert("pictures".into(), Value::Object(pictures));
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
        tools.filter(|t| TOOLS.contains(&t.name.as_ref())).collect()
    }

    fn call(&self, tool: &str, arguments: JsonObject) -> CallToolResult {
        if !TOOLS.contains(&tool) {
            return answered(Err(json!({"error": "bad_request", "why": "no such tool"})));
        }
        self.0.call(tool, arguments)
    }
}
