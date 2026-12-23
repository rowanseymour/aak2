//! Plays a match with no window: alone as fast as it will go, as the host
//! of one for clients elsewhere, or as such a client.

use std::net::SocketAddr;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use tgdata::GameData;
use tghost::{Client, Event, Film, Host, Link, Naming, Reach, Refusal, Setup, Succession};
use tgnet::quic;
use tgsim::timings::{PerfFile, Timings};
use tgsim::{Record, Schedule, World};

const USAGE: &str = "\
usage:
  tgserver <game dir> <map> [options]    play a map, by its name in the
                                         game's data
  tgserver <game dir> --replay <file>    play a film again, checking that it
                                         plays out as it did
  tgserver <game dir> --join <address>   play a copy of the match hosted at
                                         an address, e.g. 127.0.0.1:4000,
                                         taking part in settling on a new
                                         host should its host be lost

options:
  --seed <number>     what the match's chances are drawn from, rather than
                      a new one
  --seconds <number>  how long to play it for, 0 to 36000, which is also the
                      longest film it plays again; 60 unless given. With
                      --join, a host lost after that ends the run
  --fog <setting>     none, explored or full: how much of the map the fog of
                      war hides, rather than the game's default
  --film <file>       where to keep the match as a film
  --host <address>    host the match at an address, e.g. 0.0.0.0:4000, for
                      clients that join, playing it at its own speed
  --clients <number>  how many clients a hosted match waits for, each to join
                      and be ready to play, before it begins; 1 unless given
  --speed <times>     how many times as fast a hosted match is played, within
                      the game's speeds, e.g. 2; 1 unless given
  --players <ids>     with --join, the players to give the orders of, by id,
                      e.g. 1,2; none unless given
  --name <name>       with --join, what the others know this player as
  --perf <file>       keep how long each tick takes in a file as the match
                      plays, for finding what's slow; not with --replay";

/// The most game seconds of a match it plays, so that a film whose length
/// was damaged doesn't keep it playing for good.
const LONGEST: f32 = 36000.0;

/// What to do with the game in a folder.
#[derive(Debug)]
enum Asked {
    /// Play the match for this many seconds, keeping it as a film in a
    /// file if one's named, and hosting it if it's to be.
    Play(Box<Setup>, f32, Option<String>, Option<Hosting>),
    /// Play a copy of the match hosted at this address, asking for these
    /// players, going by this name if one's given, for this many seconds
    /// should it come to host it.
    Join(SocketAddr, Vec<u32>, Option<String>, f32),
    /// Play the film in this file again.
    Replay(String),
}

/// Where a match is hosted, and how many clients it waits for.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hosting {
    at: SocketAddr,
    clients: usize,
    /// How many times as fast it's played, if not as fast as the game's
    /// own time.
    speed: Option<f32>,
}

/// How many seconds `args` ask for a match to be played for, 60 unless
/// they say.
fn played_for(args: &mut Vec<String>) -> Result<f32, ()> {
    match take_option(args, "--seconds")? {
        Some(s) => s
            .parse()
            .ok()
            .filter(|s| (0.0..=LONGEST).contains(s))
            .ok_or(()),
        None => Ok(60.0),
    }
}

/// Removes `flag` and the value after it from `args`; an error if the
/// value is missing.
fn take_option(args: &mut Vec<String>, flag: &str) -> Result<Option<String>, ()> {
    match args.iter().position(|a| a == flag) {
        Some(i) if i + 1 < args.len() => {
            let value = args.remove(i + 1);
            args.remove(i);
            Ok(Some(value))
        }
        Some(_) => Err(()),
        None => Ok(None),
    }
}

/// Where `args` ask for how long ticks take to be kept, if anywhere.
fn perf_asked(args: &mut Vec<String>) -> Result<Option<String>, ()> {
    let perf = take_option(args, "--perf")?;
    // A film plays again in one go, with nowhere to keep it as it goes.
    match perf.is_some() && args.iter().any(|a| a == "--replay") {
        true => Err(()),
        false => Ok(perf),
    }
}

/// Where how long ticks take is kept, if anywhere.
struct Perf(Option<PerfFile>);

impl Perf {
    /// Keeps the ticks a copy of the match played since it was last
    /// asked, and has it record those to come. Should the file fail, the
    /// match plays on without it.
    fn keep(&mut self, copy: &str, timings: &mut Timings) {
        // With nothing to take them, ticks kept would only pile up.
        timings.recording = self.0.is_some();
        let Some(file) = &mut self.0 else {
            return;
        };
        file.ticks(copy, None, &timings.take());
        if let Err(e) = file.now_and_then() {
            self.failed(e);
            timings.recording = false;
        }
    }

    fn flush(&mut self) {
        if let Some(Err(e)) = self.0.as_mut().map(|f| f.flush()) {
            self.failed(e);
        }
    }

    fn failed(&mut self, e: std::io::Error) {
        eprintln!("couldn't keep the perf file: {e}");
        self.0 = None;
    }
}

/// The game's folder and what to do with it, as `args` ask.
fn asked(mut args: Vec<String>) -> Result<(String, Asked), ()> {
    if let Some(film) = take_option(&mut args, "--replay")? {
        let [dir] = <[String; 1]>::try_from(args).map_err(|_| ())?;
        return Ok((dir, Asked::Replay(film)));
    }
    if let Some(at) = take_option(&mut args, "--join")? {
        let players = (take_option(&mut args, "--players")?)
            .map(|ids| ids.split(',').map(str::parse).collect::<Result<_, _>>())
            .transpose()
            .map_err(|_| ())?
            .unwrap_or_default();
        let name = (take_option(&mut args, "--name")?)
            .map(|typed| tghost::name(&typed).ok_or(()))
            .transpose()?;
        let seconds = played_for(&mut args)?;
        let [dir] = <[String; 1]>::try_from(args).map_err(|_| ())?;
        let at = at.parse().map_err(|_| ())?;
        return Ok((dir, Asked::Join(at, players, name, seconds)));
    }
    let clients = (take_option(&mut args, "--clients")?)
        .map(|n| n.parse().ok().filter(|&n| n > 0).ok_or(()))
        .transpose()?;
    let speed = (take_option(&mut args, "--speed")?)
        .map(|n| {
            n.parse()
                .ok()
                .filter(|n| tgsim::SPEEDS.contains(n))
                .ok_or(())
        })
        .transpose()?;
    let hosting = match (take_option(&mut args, "--host")?, clients, speed) {
        (Some(at), clients, speed) => Some(Hosting {
            at: at.parse().map_err(|_| ())?,
            clients: clients.unwrap_or(1),
            speed,
        }),
        (None, None, None) => None,
        (None, ..) => return Err(()),
    };
    let seed = (take_option(&mut args, "--seed")?)
        .map(|n| n.parse().map_err(|_| ()))
        .transpose()?
        .unwrap_or_else(tghost::fresh_seed);
    let seconds = played_for(&mut args)?;
    let fog = (take_option(&mut args, "--fog")?)
        .map(|f| tgdata::FogSetting::named(&f).ok_or(()))
        .transpose()?;
    let rules = fog.map(|f| (tgdata::Id::from(tgdata::FOG_OF_WAR), f.id().to_string()));
    let film = take_option(&mut args, "--film")?;
    let [dir, map] = <[String; 2]>::try_from(args).map_err(|_| ())?;
    let setup = Setup {
        map,
        seed,
        rules: rules.into_iter().collect(),
        ..Default::default()
    };
    Ok((dir, Asked::Play(Box::new(setup), seconds, film, hosting)))
}

/// How long the host of a match to join is waited on to say whether
/// it's let in.
const ANSWERED: Duration = Duration::from_secs(10);

/// How long it sleeps between looks at what's come over a link, with
/// nothing else to do.
const IDLE: Duration = Duration::from_millis(10);

/// Hosts the match `world`, which `setup` set up, as `hosting` says: once
/// its clients have joined, plays `seconds` of game time of it in step with
/// them at the speed it's given, or until they've all gone. Returns its copy as it
/// ends up and what it was given.
#[allow(clippy::too_many_arguments)]
fn host(
    setup: Setup,
    world: World,
    profiles: tghost::Profiles,
    seconds: f32,
    hosting: Hosting,
    naming: Naming,
    install: tgdata::Install,
    perf: &mut Perf,
) -> Result<(World, Record), String> {
    let mut listener = quic::listen(hosting.at)?;
    eprintln!("hosting at {}", listener.at()?);
    let mut host = Host::new(setup, world);
    host.computers_from(profiles);
    host.name_by(naming);
    host.installed(install);
    host.multiplayer();
    if let Some(speed) = hosting.speed {
        host.speed(speed);
    }
    host.want(hosting.clients);
    perf.keep("host", host.timings());
    let mut greet = |host: &mut Host<quic::Remote>| {
        while let Some(link) = listener.accept() {
            host.greet(link);
        }
        for seated in host.seat() {
            match seated {
                Ok(client) => eprintln!("client {client} joined"),
                Err(refusal) => eprintln!("a client wasn't let in: {refusal:?}"),
            }
        }
    };
    let said = |event| match event {
        Event::Left(client) => eprintln!("client {client} left"),
        Event::Diverged { client, step } => {
            eprintln!("client {client}'s copy stopped matching by step {step}")
        }
        Event::Held(true) => eprintln!("the match is held"),
        Event::Held(false) => eprintln!("the match goes on"),
    };
    while host.waiting() {
        greet(&mut host);
        host.wait().into_iter().for_each(said);
        if host.failed() {
            // With no lobby to go back to, everyone is let go.
            host.close();
            return Err("a client couldn't set the match up".into());
        }
        std::thread::sleep(IDLE);
    }
    let (mut began, mut due) = (Instant::now(), Duration::ZERO);
    while host.world().time < seconds && host.clients() > 0 {
        host.turn().into_iter().for_each(said);
        perf.keep("host", host.timings());
        // With no message log of its own, it says them here.
        host.warnings().iter().for_each(|w| eprintln!("{w}"));
        // Only to tell those that come now that they're too late.
        greet(&mut host);
        if host.held() {
            // The steps a hold put off aren't made up for.
            (began, due) = (Instant::now(), Duration::ZERO);
        }
        due += Duration::from_secs_f32(host.world().step() / host.schedule().speed());
        std::thread::sleep(due.saturating_sub(began.elapsed()));
    }
    // Its links go before what carries them, which sees that what they
    // were sent gets there.
    let finished = host.finish();
    drop(listener);
    Ok(finished)
}

/// Does what's `asked` with the game in `dir`, returning the match as it
/// ends up and the seed it was played from.
fn run(dir: &str, asked: Asked, perf: &mut Perf) -> Result<(World, u64), String> {
    let game = GameData::open(Path::new(dir))?;
    match asked {
        Asked::Play(setup, seconds, film, hosting) => {
            let found = game.find_map(&setup.map);
            let map = found.ok_or_else(|| format!("no map \"{}\"", setup.map))?;
            let setup = Setup { map, ..*setup };
            let started = tghost::start(&game, &setup, |_| {}, || {})?;
            let (world, record) = match hosting {
                Some(hosting) => {
                    let speeds = game.game_speeds();
                    let (slowest, fastest) = (speeds.start().exp2(), speeds.end().exp2());
                    if let Some(speed) = hosting.speed.filter(|s| !(slowest..=fastest).contains(s))
                    {
                        return Err(format!(
                            "speed {speed}: the game plays from {slowest} to {fastest}"
                        ));
                    }
                    let naming = Naming::of(&game.strings(), &started.factions);
                    host(
                        setup.clone(),
                        started.world,
                        started.profiles,
                        seconds,
                        hosting,
                        naming,
                        game.install(),
                        perf,
                    )?
                }
                None => {
                    let (mut world, mut schedule) = (started.world, Schedule::default());
                    perf.keep("game", &mut world.timings);
                    while world.time < seconds {
                        schedule.step(&mut world);
                        perf.keep("game", &mut world.timings);
                    }
                    (world, schedule.record().clone())
                }
            };
            let seed = setup.seed;
            if let Some(path) = film {
                Film { setup, record }.write(Path::new(&path))?;
            }
            Ok((world, seed))
        }
        Asked::Join(at, players, name, seconds) => join(game, (at, players, name), seconds, perf),
        Asked::Replay(path) => {
            let film = Film::read(Path::new(&path))?;
            let mut world = tghost::start(&game, &film.setup, |_| {}, || {})?.world;
            let steps = film.record.steps;
            if steps > (LONGEST / world.step()) as u64 {
                return Err(format!("{path}: {steps} steps is too long a film"));
            }
            let replayed = film.record.replay(&mut world);
            replayed.map_err(|d| format!("{path}: plays out another way from step {}", d.step))?;
            Ok((world, film.setup.seed))
        }
    }
}

/// A link to another machine, whichever kind.
type Line = Box<dyn Link + Send + Sync>;

/// Where a copy that joined a match listens, which is where its host hears
/// it from, and the connections it's making to the others, so that it can
/// take over as host or follow another that does.
struct Reachable {
    listener: quic::Listener,
    dialling: Vec<quic::Dialling>,
}

impl Reach<Line> for Reachable {
    fn dial(&mut self, at: SocketAddr) {
        self.dialling.push(self.listener.dial(at));
    }

    fn dialled(&mut self) -> Vec<(SocketAddr, Line)> {
        let mut dialled = Vec::new();
        self.dialling.retain_mut(|d| match d.dialled() {
            None => true,
            Some(Ok(link)) => {
                dialled.push((d.to(), Box::new(link) as Line));
                false
            }
            Some(Err(e)) => {
                eprintln!("couldn't reach {}: {e}", d.to());
                false
            }
        });
        dialled
    }
}

/// Plays a copy of the match hosted at `at`, giving the orders of
/// `players` as `name`. Should its host be lost before `seconds` of the
/// match have been played, it takes charge, and settles with the others
/// who takes over ([multiplayer#host-lost-timeout]): following another,
/// or hosting the rest of the match itself until then or until nobody
/// else is in it. A host gone after that, as one that's played its time
/// is, ends the run.
///
/// [multiplayer#host-lost-timeout]: ../../../docs/spec/multiplayer.toml
fn join(
    game: GameData,
    (at, players, name): (SocketAddr, Vec<u32>, Option<String>),
    seconds: f32,
    perf: &mut Perf,
) -> Result<(World, u64), String> {
    let gone = |_| format!("{at}: the host has gone");
    let listener = quic::listen(([0, 0, 0, 0], 0).into())?;
    let mut link: Line = Box::new(listener.dial(at).wait(ANSWERED)?);
    let mut reach = Reachable {
        listener,
        dialling: Vec::new(),
    };
    let name = name.unwrap_or_else(|| tghost::default_name(&game.strings()));
    let welcome = tghost::enter(&mut link, players, name, game.install(), ANSWERED)
        .map_err(|e| format!("{at}: not let in: {e:?}"))?;
    let me = welcome.client;
    eprintln!("joined as client {me}");
    let mut client = Client::new(link);
    // Kept in touch with the host while it's set up, which would
    // otherwise take the client for lost.
    let setup = welcome.setup.clone();
    let starting = std::thread::spawn(move || {
        let started = tghost::start(&game, &setup, |_| {}, || {});
        (game, started)
    });
    while !starting.is_finished() {
        client.wait().map_err(gone)?;
        std::thread::sleep(IDLE);
    }
    let (game, started) =
        (starting.join()).unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    let started = started?;
    let naming = Naming::of(&game.strings(), &started.factions);
    let (mut world, profiles) = (started.world, started.profiles);
    perf.keep("game", &mut world.timings);
    client.ready().map_err(gone)?;
    let mut host: Option<Host<Line>> = None;
    let mut succession: Option<Succession<Line>> = None;
    let (mut began, mut due) = (Instant::now(), Duration::ZERO);
    loop {
        let played = client.advance(&mut world, usize::MAX);
        perf.keep("game", &mut world.timings);
        for gone in client.take_left() {
            let (id, players) = (gone.client, gone.players);
            let how = if gone.kicked { "was kicked" } else { "left" };
            eprintln!("client {id} {how}, giving the orders of {players:?}");
        }
        while let Some(link) = reach.listener.accept() {
            let mut link: Line = Box::new(link);
            match host.as_mut() {
                Some(host) => host.greet(link),
                None => tghost::refuse(&mut link, Refusal::NotOriginal),
            }
        }
        // Only once all the host said is played, and within the run.
        let within = world.time < seconds;
        let lost = client.behind() == 0 && client.host_lost() && within;
        if played.is_err() && !lost {
            break;
        }
        if lost && succession.is_none() {
            eprintln!("the host has gone, and this copy has taken charge");
            let charge = client.charge(welcome.setup.clone(), me, Some(world.clone()));
            let received = charge.received;
            let (ours, theirs) = tghost::pair();
            let mut taken = Host::take_charge(charge, Box::new(ours) as Line);
            taken.name_by(naming.clone());
            taken.computers_from(profiles.clone());
            perf.keep("host", taken.timings());
            client.follow(Box::new(theirs), received);
            host = Some(taken);
            succession = Some(Succession::begin(me, &client, Instant::now()));
            (began, due) = (Instant::now(), Duration::ZERO);
        }
        if let Some(settling) = succession.as_mut() {
            if settling.turn(Instant::now(), &mut client, &mut reach) {
                host = None;
                eprintln!("following the new host at {:?}", settling.leader_at());
            }
            if settling.settled() && host.is_none() {
                // Should the new host go too, it's settled again.
                succession = None;
            }
        }
        let Some(hosting) = host.as_mut() else {
            std::thread::sleep(IDLE);
            continue;
        };
        for client in hosting.seat().into_iter().flatten() {
            eprintln!("client {client} followed");
        }
        // Played at the game's own speed, as a host plays it.
        let events = match began.elapsed() >= due {
            true => {
                due += Duration::from_secs_f32(hosting.world().step() / hosting.schedule().speed());
                hosting.turn()
            }
            false => hosting.relay(),
        };
        perf.keep("host", hosting.timings());
        for event in events {
            match event {
                Event::Left(client) => eprintln!("client {client} left"),
                Event::Diverged { client, step } => {
                    eprintln!("client {client}'s copy stopped matching by step {step}")
                }
                Event::Held(_) => {}
            }
        }
        if hosting.held() {
            (began, due) = (Instant::now(), Duration::ZERO);
        }
        // Once nobody else is in it, or its time is up, it's done.
        let done = hosting.clients() <= 1 || hosting.world().time >= seconds;
        if !hosting.backup() && done {
            let host = host.take().expect("hosting");
            let _ = host.finish();
            while client.advance(&mut world, usize::MAX).is_ok() {}
            eprintln!("done hosting the match");
            return Ok((world, welcome.setup.seed));
        }
        // No longer than till the next step, which a fast match has sooner.
        std::thread::sleep(due.saturating_sub(began.elapsed()).min(IDLE));
    }
    match client.ended() {
        true => eprintln!("the host ended the match"),
        false => eprintln!("the host has gone"),
    }
    for (client, step) in client.diverged() {
        eprintln!("client {client}'s copy stopped matching the host's by step {step}");
    }
    Ok((world, welcome.setup.seed))
}

/// Says on stderr what the game's data and the match warn of.
struct Warnings;

impl log::Log for Warnings {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("{}: {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let Ok((perf, (dir, asked))) = perf_asked(&mut args).and_then(|p| Ok((p, asked(args)?))) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let perf =
        perf.map(|path| PerfFile::create(Path::new(&path)).map_err(|e| format!("{path}: {e}")));
    let mut perf = match perf.transpose() {
        Ok(file) => Perf(file),
        Err(e) => {
            eprintln!("tgserver: {e}");
            return ExitCode::FAILURE;
        }
    };
    if log::set_logger(&Warnings).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
    let played = run(&dir, asked, &mut perf);
    perf.flush();
    let (world, seed) = match played {
        Ok(played) => played,
        Err(e) => {
            eprintln!("tgserver: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!("seed {seed}");
    println!("{} steps, hash {:016x}", world.steps, world.hash());
    for player in &world.sides.players {
        println!(
            "{} ({}): {:?}",
            player.name,
            player.id,
            world.outcome(player.id)
        );
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn options_come_out_of_the_arguments_in_any_place() {
        let asked = asked(args(&[
            "--seed",
            "7",
            "game",
            "--seconds",
            "5",
            "berlin",
            "--film",
            "out.film",
        ]));
        let (dir, Asked::Play(setup, seconds, film, hosting)) = asked.unwrap() else {
            panic!("not a match to play");
        };
        assert_eq!((dir.as_str(), setup.map.as_str()), ("game", "berlin"));
        assert_eq!((setup.seed, seconds), (7, 5.0));
        assert_eq!(film.as_deref(), Some("out.film"));
        assert_eq!(hosting, None);
        let (_, Asked::Play(setup, seconds, film, hosting)) =
            super::asked(args(&["game", "berlin"])).unwrap()
        else {
            panic!("not a match to play");
        };
        assert!(setup.rules.is_empty() && film.is_none() && hosting.is_none());
        assert_eq!(seconds, 60.0);
    }

    #[test]
    fn a_perf_file_is_kept_for_a_match_played_but_not_a_film_played_again() {
        let mut words = args(&["game", "--perf", "out.jsonl", "berlin"]);
        assert_eq!(perf_asked(&mut words), Ok(Some("out.jsonl".into())));
        assert_eq!(words, args(&["game", "berlin"]));
        assert_eq!(perf_asked(&mut words), Ok(None));
        let mut words = args(&["--replay", "out.film", "game", "--perf", "out.jsonl"]);
        assert_eq!(perf_asked(&mut words), Err(()));
    }

    #[test]
    fn a_film_to_play_again_takes_the_place_of_a_map() {
        let (dir, asked) = asked(args(&["--replay", "out.film", "game"])).unwrap();
        assert!(matches!(asked, Asked::Replay(film) if film == "out.film"));
        assert_eq!(dir, "game");
    }

    #[test]
    fn a_match_is_hosted_at_an_address_or_joined_at_one() {
        let hosted = |words: &[&str]| match asked(args(words)) {
            Ok((_, Asked::Play(_, _, _, hosting))) => hosting,
            _ => panic!("not a match to play"),
        };
        let at: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        let hosting = hosted(&["game", "berlin", "--host", "127.0.0.1:4000"]);
        let hosted_at = |clients, speed| Some(Hosting { at, clients, speed });
        assert_eq!(hosting, hosted_at(1, None));
        let words = [
            "game",
            "--clients",
            "3",
            "berlin",
            "--host",
            "127.0.0.1:4000",
        ];
        assert_eq!(hosted(&words), hosted_at(3, None));
        let words = ["game", "berlin", "--host", "127.0.0.1:4000", "--speed", "2"];
        assert_eq!(hosted(&words), hosted_at(1, Some(2.0)));
        let joined = |words: &[&str]| match asked(args(words)) {
            Ok((_, Asked::Join(at, players, name, seconds))) => (at, players, name, seconds),
            _ => panic!("not a match to join"),
        };
        let words = ["game", "--join", "127.0.0.1:4000"];
        assert_eq!(joined(&words), (at, vec![], None, 60.0));
        let words = ["--players", "1,12", "game", "--join", "127.0.0.1:4000"];
        assert_eq!(joined(&words), (at, vec![1, 12], None, 60.0));
        let words = ["game", "--join", "127.0.0.1:4000", "--name", " Bob "];
        assert_eq!(joined(&words), (at, vec![], Some("Bob".into()), 60.0));
        let words = ["game", "--join", "127.0.0.1:4000", "--seconds", "90"];
        assert_eq!(joined(&words), (at, vec![], None, 90.0));
    }

    #[test]
    fn what_is_missing_or_malformed_is_refused() {
        for words in [
            &["game"][..],
            &["game", "berlin", "extra"],
            &["game", "berlin", "--seed"],
            &["game", "berlin", "--seed", "many"],
            &["game", "berlin", "--seconds", "-1"],
            &["game", "berlin", "--fog", "thick"],
            &["game", "berlin", "--film"],
            &["game", "berlin", "--replay", "out.film"],
            &["--replay", "out.film"],
            &["game", "berlin", "--host", "nowhere"],
            &["game", "berlin", "--clients", "2"],
            &["game", "berlin", "--speed", "2"],
            &["game", "berlin", "--host", "127.0.0.1:4000", "--speed", "0"],
            &[
                "game",
                "berlin",
                "--host",
                "127.0.0.1:4000",
                "--clients",
                "0",
            ],
            &["game", "berlin", "--join", "127.0.0.1:4000"],
            &["game", "--join", "127.0.0.1:4000", "--players", "1,two"],
            &["game", "--join", "127.0.0.1:4000", "--seed", "3"],
            &["game", "--join", "127.0.0.1:4000", "--name", "  "],
            &["game", "berlin", "--name", "Bob"],
        ] {
            assert!(asked(args(words)).is_err(), "{words:?}");
        }
    }
}
