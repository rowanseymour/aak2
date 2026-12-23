//! The command line a game's program is run with.

use std::net::SocketAddr;

use bevy::prelude::*;

use crate::Program;

pub(crate) fn usage(program: &Program) -> String {
    let Program {
        name, example_map, ..
    } = program;
    format!(
        "\
usage:
  {name} <game dir> [options]
      set up a game from the menus
  {name} <game dir> <map> [options]
      play a map, e.g. \"{example_map}\"
  {name} <game dir> --random <type>[:<metres>] [options]
      play a random map of a type, e.g. rmc_france:448, at its first size
      unless given one, with as few sides as that size suits
  {name} <game dir> --load <file> [options]
      carry on a saved game from where it was saved
  {name} <game dir> --join <address> [options]
      play in the match hosted at an address, e.g. 127.0.0.1:4000

options:
  --players <ids>           with --join, the players to give the orders of, by
                            id, e.g. 1,2, playing the first; none, to watch,
                            unless given
  --name <name>             what others in the match know this player as
  --side <n>                play the map's nth player instead of the first one
                            a person may play; 0 to watch computer players play
                            every side
  --mcp [<port>]            take requests of what a player does and sees as MCP
                            tools, on stdin and stdout, or over HTTP on a port
                            of this machine, at /mcp, or /playtest for only what
                            a playtester needs, in a match no other machine
                            shares
  --mcp-log <dir>           with --mcp, keep how the match was played in a
                            folder: each command and survey with its answer,
                            and each survey's pictures of the map and screen
  --mcp-tools               print the MCP tools as JSON and exit, for a client
                            that serves them on
  --screenshot <file.png>   save a frame to a file and exit, without a window
                            or sound
  --shot-after <seconds>    with --screenshot, play that long into the match first
  --headless                run without a window or sound, for a script to
                            drive and take screenshots of
  --options <file.toml>     keep the options chosen in this file, with campaign
                            progress and saves beside it, rather than in the
                            usual folder; runs for testing, e.g. with --mcp,
                            otherwise keep them in a folder of their own that
                            goes when they end
  --fog <setting>           none, explored or full: how much of the map the fog
                            of war hides, rather than the game's default
  --seed <number>           what the match's chances are drawn from, to play one
                            out the same way again, rather than a new one
  --perf <file>             keep how long each frame and tick takes in a file
                            as the match plays, for finding what's slow
  --quit-at-end             quit once the match is over, asking nothing
  --log <filter>            what to log, as for RUST_LOG, e.g. \"debug\" or
                            \"tgclient=debug\"; RUST_LOG still applies on top
  --dev                     let the hotkeys for developing the game run, and
                            MCP take cheats, in a match no other machine
                            shares
  <name>=<value>            a user setting, over the one User/UVars.tgi or the
                            data gives, e.g. ViewShowSubtitles=false"
    )
}

/// Removes `flag` and the value after it from `args`; `None` if the value is
/// missing.
fn take_option(args: &mut Vec<String>, flag: &str) -> Option<Option<String>> {
    match args.iter().position(|a| a == flag) {
        Some(i) if i + 1 < args.len() => {
            let value = args.remove(i + 1);
            args.remove(i);
            Some(Some(value))
        }
        Some(_) => None,
        None => Some(None),
    }
}

/// Removes `flag` from `args`, saying whether it was there.
fn take_flag(args: &mut Vec<String>, flag: &str) -> bool {
    let at = args.iter().position(|a| a == flag);
    at.map(|at| args.remove(at)).is_some()
}

/// Removes the user settings, each written `<name>=<value>`, from `args`.
fn take_settings(args: &mut Vec<String>) -> Vec<(String, String)> {
    let setting = |a: &String| {
        let (name, value) = a.split_once('=')?;
        let named = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        named.then(|| (name.to_string(), value.to_string()))
    };
    let settings = args.iter().filter_map(setting).collect();
    args.retain(|a| setting(a).is_none());
    settings
}

/// How MCP clients reach the game.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Mcp {
    Stdio,
    Http(u16),
}

/// Removes `--mcp` from `args`, with the port after it if one is.
fn take_mcp(args: &mut Vec<String>) -> Option<Mcp> {
    let at = args.iter().position(|a| a == "--mcp")?;
    args.remove(at);
    let port = args.get(at).and_then(|p| p.parse().ok());
    if port.is_some() {
        args.remove(at);
    }
    Some(port.map_or(Mcp::Stdio, Mcp::Http))
}

/// What the command line asks for besides the game and map.
pub(crate) struct Options {
    pub(crate) side: Option<usize>,
    pub(crate) mcp: Option<Mcp>,
    /// Where how the match was played over MCP is kept.
    pub(crate) mcp_log: Option<std::path::PathBuf>,
    pub(crate) screenshot: Option<String>,
    pub(crate) shot_after: f64,
    pub(crate) headless: bool,
    pub(crate) dev: bool,
    /// Where the options chosen are kept, if not where they usually are.
    pub(crate) saved: Option<String>,
    pub(crate) fog: Option<tgdata::FogSetting>,
    pub(crate) seed: Option<u64>,
    pub(crate) log: Option<String>,
    /// Where to keep how long frames and ticks take.
    pub(crate) perf: Option<std::path::PathBuf>,
    pub(crate) quit_at_end: bool,
    /// Where the match to play in is hosted, and the players to ask its
    /// host for.
    pub(crate) join: Option<(SocketAddr, Vec<u32>)>,
    /// What the person goes by, if not by the game's default.
    pub(crate) name: Option<String>,
    /// The random map setup to play a map of, with any size asked for.
    pub(crate) random: Option<(String, Option<f32>)>,
    /// The saved game to carry on.
    pub(crate) load: Option<std::path::PathBuf>,
    /// The user settings given, by name.
    pub(crate) settings: Vec<(String, String)>,
}

/// Takes the options out of `args`; `None` if any is malformed.
pub(crate) fn parse(args: &mut Vec<String>) -> Option<Options> {
    let side = match take_option(args, "--side")? {
        Some(n) => Some(n.parse().ok()?),
        None => None,
    };
    let mcp_log = take_option(args, "--mcp-log")?.map(std::path::PathBuf::from);
    let mcp = take_mcp(args);
    if mcp_log.is_some() && mcp.is_none() {
        return None;
    }
    let screenshot = take_option(args, "--screenshot")?;
    let shot_after = match take_option(args, "--shot-after")? {
        Some(s) => s.parse().ok().filter(|s: &f64| (0.0..=600.0).contains(s))?,
        None => 0.0,
    };
    let headless = take_flag(args, "--headless");
    let dev = take_flag(args, "--dev");
    let saved = take_option(args, "--options")?;
    let fog = match take_option(args, "--fog")? {
        Some(f) => Some(tgdata::FogSetting::named(&f)?),
        None => None,
    };
    let seed = match take_option(args, "--seed")? {
        Some(n) => Some(n.parse().ok()?),
        None => None,
    };
    let log = take_option(args, "--log")?;
    let perf = take_option(args, "--perf")?.map(std::path::PathBuf::from);
    let quit_at_end = take_flag(args, "--quit-at-end");
    let name = match take_option(args, "--name")? {
        Some(typed) => Some(tghost::name(&typed)?),
        None => None,
    };
    let players = match take_option(args, "--players")? {
        Some(ids) => Some(
            (ids.split(',').map(str::parse))
                .collect::<Result<_, _>>()
                .ok()?,
        ),
        None => None,
    };
    let join = match (take_option(args, "--join")?, players) {
        (Some(at), players) => Some((at.parse().ok()?, players.unwrap_or_default())),
        (None, Some(_)) => return None,
        (None, None) => None,
    };
    let random = match take_option(args, "--random")? {
        Some(asked) => Some(match asked.split_once(':') {
            Some((setup, size)) => (setup.to_string(), Some(size.parse().ok()?)),
            None => (asked, None),
        }),
        None => None,
    };
    let load = take_option(args, "--load")?.map(std::path::PathBuf::from);
    // Last, so an option's value with `=` in it, such as a log filter, stays
    // the option's.
    let settings = take_settings(args);
    // Its host set the match up.
    let hosted = side.is_some() || fog.is_some() || seed.is_some() || random.is_some();
    if join.is_some() && (hosted || load.is_some() || mcp.is_some()) {
        return None;
    }
    // A saved game keeps its own map, fog and chances.
    if load.is_some() && (random.is_some() || fog.is_some() || seed.is_some()) {
        return None;
    }
    Some(Options {
        side,
        mcp,
        mcp_log,
        screenshot,
        shot_after,
        headless,
        dev,
        saved,
        fog,
        seed,
        log,
        perf,
        quit_at_end,
        join,
        name,
        random,
        load,
        settings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_settings_are_named_and_given_a_value() {
        let mut args: Vec<String> = ["game", "ViewShowSubtitles=false", "(2v2)Berlin"]
            .map(String::from)
            .to_vec();
        let options = parse(&mut args).unwrap();
        let given = [("ViewShowSubtitles".to_string(), "false".to_string())];
        assert_eq!(options.settings, given);
        assert_eq!(args, ["game", "(2v2)Berlin"]);
    }

    #[test]
    fn an_options_value_with_an_equals_sign_is_not_a_user_setting() {
        let mut args: Vec<String> = ["game", "--log", "tgclient=info", "ViewShowSubtitles=false"]
            .map(String::from)
            .to_vec();
        let options = parse(&mut args).unwrap();
        assert_eq!(options.log.as_deref(), Some("tgclient=info"));
        let given = [("ViewShowSubtitles".to_string(), "false".to_string())];
        assert_eq!(options.settings, given);
        assert_eq!(args, ["game"]);
    }

    #[test]
    fn a_match_to_join_is_asked_for_by_its_hosts_address() {
        let asked = |words: &[&str]| {
            let mut args = words.iter().map(|w| w.to_string()).collect();
            parse(&mut args).map(|o| (o.join, args))
        };
        let at: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        let (join, left) = asked(&["game", "--join", "127.0.0.1:4000"]).unwrap();
        assert_eq!((join, left), (Some((at, vec![])), vec!["game".to_string()]));
        let (join, _) = asked(&["--players", "2,1", "game", "--join", "127.0.0.1:4000"]).unwrap();
        assert_eq!(join, Some((at, vec![2, 1])));
        assert_eq!(asked(&["game", "berlin"]).unwrap().0, None);
        // Its host set the match up, and says who plays what.
        for words in [
            &["game", "--join", "nowhere"][..],
            &["game", "--join", "127.0.0.1:4000", "--players", "one"],
            &["game", "--join", "127.0.0.1:4000", "--seed", "5"],
            &["game", "--join", "127.0.0.1:4000", "--side", "2"],
            &["game", "--join", "127.0.0.1:4000", "--fog", "none"],
            &["game", "berlin", "--players", "1"],
        ] {
            assert!(asked(words).is_none(), "{words:?}");
        }
    }

    #[test]
    fn mcp_is_on_stdin_and_stdout_unless_given_a_port() {
        let asked = |words: &[&str]| {
            let mut args = words.iter().map(|w| w.to_string()).collect();
            parse(&mut args).map(|o| (o.mcp, args))
        };
        let (mcp, left) = asked(&["game", "--mcp", "tutorial02"]).unwrap();
        assert_eq!(
            (mcp, left),
            (Some(Mcp::Stdio), vec!["game".into(), "tutorial02".into()])
        );
        let (mcp, left) = asked(&["game", "--mcp", "4000"]).unwrap();
        assert_eq!(
            (mcp, left),
            (Some(Mcp::Http(4000)), vec!["game".to_string()])
        );
        assert_eq!(asked(&["game", "--mcp"]).unwrap().0, Some(Mcp::Stdio));
        assert_eq!(asked(&["game"]).unwrap().0, None);
        assert!(asked(&["game", "--join", "127.0.0.1:4000", "--mcp"]).is_none());
        assert!(asked(&["game", "--mcp-log", "/tmp/t"]).is_none());
        let mut args = vec![
            "game".to_string(),
            "--mcp".into(),
            "--mcp-log".into(),
            "t".into(),
        ];
        let options = parse(&mut args).unwrap();
        assert_eq!(
            (options.mcp, options.mcp_log),
            (Some(Mcp::Stdio), Some("t".into()))
        );
    }

    #[test]
    fn a_saved_game_is_carried_on_with_its_own_map_fog_and_chances() {
        let asked = |words: &[&str]| {
            let mut args = words.iter().map(|w| w.to_string()).collect();
            parse(&mut args).map(|o| (o.load, args))
        };
        let (load, left) = asked(&["game", "--load", "Save/Berlin.RSG", "--side", "2"]).unwrap();
        assert_eq!(load, Some("Save/Berlin.RSG".into()));
        assert_eq!(left, ["game"]);
        for words in [
            &["game", "--load"][..],
            &["game", "--load", "a.RSG", "--random", "rmc_france"],
            &["game", "--load", "a.RSG", "--fog", "none"],
            &["game", "--load", "a.RSG", "--seed", "5"],
            &["game", "--load", "a.RSG", "--join", "127.0.0.1:4000"],
        ] {
            assert!(asked(words).is_none(), "{words:?}");
        }
    }
}
