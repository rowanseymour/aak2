//! The cheats, the only commands this project runs, from the chat bar:
//! script-commands#chat-runs-cheats. A line's first word is the cheat's
//! word in this game, matched ignoring case, and the rest its arguments.

use bevy::prelude::*;

use crate::{Orders, Screen};

use super::Driver;
use super::play::cheat;
use tgsim::Cheat;

/// The cheats a game takes: script-commands#cheat-words.
#[derive(Resource, Default, Clone)]
pub struct Cheats {
    /// Each cheat's word in this game, with the cheat's long name, e.g.
    /// `("enigma", "fog")`.
    pub words: &'static [(&'static str, &'static str)],
    /// Whether the game's settings allow them, its `AllowCheats`.
    pub allowed: bool,
}

/// A cheat, by its long name, the arguments it takes and what it does.
struct Kind {
    name: &'static str,
    args: &'static str,
    run: fn(&mut World, &[&str]) -> Reply,
}

pub(super) type Reply = Result<String, String>;

const KINDS: &[Kind] = &[
    Kind {
        name: "fog",
        args: "",
        run: |world, args| {
            no_args(args)?;
            let mut fog = world.resource_mut::<crate::fog::Fog>();
            fog.lifted = !fog.lifted;
            Ok(String::new())
        },
    },
    Kind {
        name: "money",
        args: "[amount=100] [kingdom=user]",
        run: |world, args| cheat(world, "money", args, true, Cheat::Money),
    },
    Kind {
        name: "experience",
        args: "[amount=100] [kingdom=user]",
        run: |world, args| cheat(world, "experience", args, true, Cheat::Experience),
    },
    Kind {
        name: "win",
        args: "[kingdom=user]",
        run: |world, args| cheat(world, "win", args, false, |_| Cheat::Decide { won: true }),
    },
    Kind {
        name: "lose",
        args: "[kingdom=user]",
        run: |world, args| cheat(world, "lose", args, false, |_| Cheat::Decide { won: false }),
    },
    Kind {
        name: "nowait",
        args: "",
        run: |world, args| {
            no_args(args)?;
            cheat(world, "nowait", args, false, |_| Cheat::NoWait)
        },
    },
];

/// What's logged of a cheat's word that isn't usable now, as the original
/// logs a command it doesn't know: script-commands#refused-silently.
const UNKNOWN: &str = "Unknown command";

/// Runs the cheat `words` give, if the first is a cheat's word in this
/// game: in a match whose settings allow cheats, and never in a match
/// another machine shares, script-commands#cheats-allowed. Anything else
/// is only chat.
pub(super) fn run(world: &mut World, words: &[String]) {
    let Some(word) = words.first() else {
        return;
    };
    let Some(long) = cheat_word(world, word) else {
        return;
    };
    let playing =
        (world.get_resource::<State<Screen>>()).is_some_and(|s| *s.get() == Screen::Match);
    let kind = KINDS.iter().find(|k| k.name == long);
    let said = match kind {
        Some(kind) if playing && cheating(world) => {
            let args: Vec<&str> = words[1..].iter().map(String::as_str).collect();
            match (kind.run)(world, &args) {
                Ok(text) => text,
                Err(e) => format!("{}: {e}", word.to_ascii_lowercase()),
            }
        }
        _ => format!("{UNKNOWN}: {word}"),
    };
    if !said.is_empty() {
        world.resource_mut::<Driver>().say(&said);
    }
}

/// The long name of the cheat that `word` is this game's word for, if
/// it is one.
fn cheat_word(world: &World, word: &str) -> Option<&'static str> {
    let cheats = world.get_resource::<Cheats>()?;
    (cheats.words.iter())
        .find(|(w, _)| w.eq_ignore_ascii_case(word))
        .map(|&(_, long)| long)
}

/// Whether cheats run: where the game's settings allow them, and never in
/// a multiplayer match, script-commands#cheats-allowed.
fn cheating(world: &World) -> bool {
    world.get_resource::<Cheats>().is_some_and(|c| c.allowed)
        && !(world.get_resource::<Orders>()).is_some_and(Orders::multiplayer)
}

/// How the cheat with the long name `name` is given.
pub(super) fn usage(name: &str) -> String {
    let kind = KINDS.iter().find(|k| k.name == name).expect("a cheat");
    format!("usage: {} {}", kind.name, kind.args)
}

fn no_args(args: &[&str]) -> Result<(), String> {
    match args {
        [] => Ok(()),
        _ => Err("takes no words".into()),
    }
}

pub(super) fn number(word: &str) -> Result<f32, String> {
    word.parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("{word:?} isn't a number"))
}
