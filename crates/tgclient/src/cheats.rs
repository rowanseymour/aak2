//! The cheats, the only commands this project runs, from the chat bar:
//! script-commands#chat-runs-cheats. A line's first word is the cheat's
//! word in this game, matched ignoring case, and the rest its arguments.

use bevy::prelude::*;

use tgsim::Cheat;

use crate::{Local, Orders, Screen, Sim};

/// Runs the cheats lines sent from the chat bar give.
pub struct CheatsPlugin;

impl Plugin for CheatsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sent>()
            .add_systems(Update, run_sent.run_if(resource_exists::<Sent>));
    }
}

/// Lines sent from the chat bar, each as its words, waiting to be run.
#[derive(Resource, Default)]
pub(crate) struct Sent(Vec<Vec<String>>);

impl Sent {
    /// Has the cheat a line sent from the chat bar gives run, if it gives
    /// one: script-commands#chat-runs-cheats.
    pub(crate) fn line(&mut self, line: &str) {
        let words: Vec<String> = line.split_whitespace().map(String::from).collect();
        if !words.is_empty() {
            self.0.push(words);
        }
    }
}

/// Runs the cheats sent since last run, logging what each says.
fn run_sent(world: &mut World) {
    for words in std::mem::take(&mut world.resource_mut::<Sent>().0) {
        let said = run(world, &words);
        if !said.is_empty() {
            info!("cheat: {said}");
        }
    }
}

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

type Reply = Result<String, String>;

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
/// is only chat. Answers with what it says, if anything.
fn run(world: &mut World, words: &[String]) -> String {
    let Some(word) = words.first() else {
        return String::new();
    };
    let Some(long) = cheat_word(world, word) else {
        return String::new();
    };
    let playing =
        (world.get_resource::<State<Screen>>()).is_some_and(|s| *s.get() == Screen::Match);
    let kind = KINDS.iter().find(|k| k.name == long);
    match kind {
        Some(kind) if playing && cheating(world) => {
            let args: Vec<&str> = words[1..].iter().map(String::as_str).collect();
            match (kind.run)(world, &args) {
                Ok(text) => text,
                Err(e) => format!("{}: {e}", word.to_ascii_lowercase()),
            }
        }
        _ => format!("{UNKNOWN}: {word}"),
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
fn usage(name: &str) -> String {
    let kind = KINDS.iter().find(|k| k.name == name).expect("a cheat");
    format!("usage: {} {}", kind.name, kind.args)
}

fn no_args(args: &[&str]) -> Result<(), String> {
    match args {
        [] => Ok(()),
        _ => Err("takes no words".into()),
    }
}

fn number(word: &str) -> Result<f32, String> {
    word.parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("{word:?} isn't a number"))
}

/// Gives the cheat `cheat` makes of its amount, the first of `args` (100
/// if not given) where `amount` says it takes one, as the player's own
/// order, after checking the kingdom the rest names:
/// script-commands#cheat-kingdom-argument.
fn cheat(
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
    let player = (world.resource::<Local>().0).ok_or("nobody to play")?;
    let sim = &world.resource::<Sim>().0;
    if let Some(word) = named {
        let side = (sim.sides.players.iter())
            .find(|p| p.name.eq_ignore_ascii_case(word))
            .ok_or_else(|| format!("no kingdom {word:?}"))?;
        if side.independent {
            return Err(format!("{word} is independent"));
        }
    }
    // The kingdom named is only checked: the cheat is always the player's.
    let command = tgsim::Command::Cheat(cheat(given));
    sim.check(player, &command)
        .map_err(|e| format!("refused: {e:?}"))?;
    world
        .resource_mut::<Orders>()
        .act(tgsim::Action::Order { player, command });
    Ok(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A match whose settings allow cheats, played here alone.
    fn cheatable() -> World {
        let mut world = World::new();
        world.insert_resource(State::new(Screen::Match));
        world.init_resource::<crate::fog::Fog>();
        world.insert_resource(Cheats {
            words: &[("enigma", "fog")],
            allowed: true,
        });
        world
    }

    fn lifted(world: &World) -> bool {
        world.resource::<crate::fog::Fog>().lifted
    }

    /// What sending `line` from the chat bar says.
    fn chat(world: &mut World, line: &str) -> String {
        let words: Vec<String> = line.split_whitespace().map(String::from).collect();
        run(world, &words)
    }

    #[test]
    fn a_cheat_word_runs_only_in_a_single_player_match_that_allows_cheats() {
        let mut world = cheatable();
        chat(&mut world, "ENIGMA");
        assert!(lifted(&world));
        world.resource_mut::<Cheats>().allowed = false;
        assert_eq!(chat(&mut world, "enigma"), "Unknown command: enigma");
        assert!(lifted(&world), "AllowCheats is off");
        world.resource_mut::<Cheats>().allowed = true;
        let (_host, joined, _) = crate::orders::testing::joined(&[1]);
        world.insert_resource(joined);
        chat(&mut world, "enigma");
        assert!(lifted(&world), "a multiplayer match takes no cheats");
    }

    #[test]
    fn a_cheat_word_is_unknown_outside_a_match() {
        let mut world = cheatable();
        world.insert_resource(State::new(Screen::MainMenu));
        assert_eq!(chat(&mut world, "enigma"), "Unknown command: enigma");
        assert!(!lifted(&world));
    }

    #[test]
    fn the_chat_bar_runs_cheats_and_nothing_else() {
        let mut world = cheatable();
        world.insert_resource(crate::Dev(true));
        for line in ["fog", "echo hi", "quit", "help"] {
            assert_eq!(chat(&mut world, line), "");
        }
        assert!(!lifted(&world), "a cheat's long name is only chat");
        chat(&mut world, "enigma");
        assert!(lifted(&world));
    }

    #[test]
    fn a_cheat_given_the_wrong_words_says_how_it_is_given() {
        let mut world = cheatable();
        assert_eq!(chat(&mut world, "enigma now"), "enigma: takes no words");
        assert!(!lifted(&world));
    }

    #[test]
    fn a_line_sent_runs_once_its_turn_comes() {
        let mut world = cheatable();
        world.init_resource::<Sent>();
        world.resource_mut::<Sent>().line("enigma");
        world.resource_mut::<Sent>().line("   ");
        run_sent(&mut world);
        assert!(lifted(&world));
        assert!(world.resource::<Sent>().0.is_empty());
    }

    /// The cheats given in a match played as `kingdom_1`, of
    /// `kingdom_1` and `kingdom_2` and an independent `kingdom_9`.
    fn cheated(args: &[&str], amount: bool) -> Result<Vec<tgsim::Action>, String> {
        let mut sim = crate::orders::testing::fresh();
        for (i, p) in sim.sides.players.iter_mut().enumerate() {
            p.name = format!("kingdom_{}", i + 1);
        }
        let mut independent = sim.sides.players[0].clone();
        (independent.id, independent.independent) = (9, true);
        independent.name = "kingdom_9".into();
        sim.sides.players.push(independent);
        let mut world = World::new();
        world.insert_resource(Orders::hosting(
            Default::default(),
            sim.clone(),
            Some(1),
            "Player",
        ));
        world.insert_resource(Sim(sim));
        world.insert_resource(Local(Some(1)));
        cheat(&mut world, "money", args, amount, Cheat::Money)?;
        let mut sim = world.remove_resource::<Sim>().unwrap();
        world.resource_mut::<Orders>().carry_out(&mut sim.0);
        Ok(crate::orders::testing::asked(
            world.resource::<Orders>().record(),
        ))
    }

    #[test]
    fn a_cheat_reads_its_amount_then_checks_the_kingdom_and_is_the_players() {
        let money = |amount| tgsim::Action::Order {
            player: 1,
            command: tgsim::Command::Cheat(Cheat::Money(amount)),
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
}
