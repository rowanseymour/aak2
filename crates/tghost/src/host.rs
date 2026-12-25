//! The host of a match: the one copy that decides what the match is
//! given and when, and tells every client.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use log::debug;
use tgdata::Install;
use tgsim::{Action, ComputerPlayer, Outcome, Pacing, Record, Schedule, World};

use crate::client::KEPT;
use crate::door::{Door, Refusal, other_data, other_version, refuse};
use crate::pausing::{Pauses, Person};
use crate::protocol::{
    Bundle, Follow, Gone, Hearers, KickVote, LONGEST_HEARD, Machine, Said, Seated, Standing,
    Status, ToClient, ToHost, Welcome, decode, encode,
};
use crate::{Clock, Link, Naming, Setup, majority, packet_loss, ping, typeable, unheard};

/// Makes the computer player for a side of the match set up as given, by
/// the side's player id.
type MakeComputer = dyn Fn(&Setup, u32) -> Box<dyn ComputerPlayer> + Send + Sync;

/// What names the profile a side's computer player draws at launch, as it
/// is given how the match was set up and the side's player id.
type NameDrawn = dyn Fn(&Setup, u32) -> Option<String> + Send + Sync;

/// What makes the computer player taking a side over mid-match, with the
/// name of the profile it plays by, where it has one.
type MakeTaker = dyn Fn(&Setup, u32) -> (Box<dyn ComputerPlayer>, Option<String>) + Send + Sync;

/// The most messages taken from a client in one turn, so that one sending
/// without end holds nobody else up and puts only so much in a turn; the
/// rest wait for the next.
const HEARD_A_TURN: usize = 64;

/// The most bytes of actions a client may have waiting while the match is
/// held, well over what a person gives in a hold; what it asks beyond
/// that is dropped, so that one asking without end doesn't mount up.
const HELD_LONGEST: usize = 64 * 1024;

/// The most bytes of actions sent in one step, well under the longest
/// message a link takes: more go over several, all but the last playing
/// no tick, which comes to the same.
const STEP_LONGEST: usize = 256 * 1024;

/// The longest message taken from a follower handing on the bundles the
/// host lacks, each of which may be as long as a step.
const HANDED_LONGEST: usize = STEP_LONGEST + 1024;

/// The most characters in what a client names its machine's computer
/// player, well over any profile's name, numbered.
const COMPUTER_NAME_LONGEST: usize = 64;

/// How long a client playing the match goes unheard from before it holds
/// the match.
const UNHEARD: Duration = Duration::from_secs(2);

/// How long what a client's sent may go without it saying it has it,
/// before that holds the match: as long as the original's limit of 32
/// steps takes to give at any speed
/// ([multiplayer](../../../docs/spec/multiplayer.toml#player-status)).
const UNACKNOWLEDGED: Duration = Duration::from_secs(2);

/// The longest a client goes without hearing anything, so that it knows
/// the host is there.
const QUIET: Duration = Duration::from_millis(100);

/// How often every client is told how everyone stands.
const TOLD: Duration = Duration::from_secs(1);

/// How long each client may hold the match before it can be dropped. It
/// drains while the client holds it and refills by a tenth as fast while
/// it doesn't, so one that keeps holding it gets less grace each time.
pub(crate) const ALLOWANCE: Duration = Duration::from_secs(15);
const REFILLED: u32 = 10;

/// What's left of an allowance when it counts as run out.
const RUN_OUT: Duration = Duration::from_millis(100);

/// A match and the clients playing and watching it.
pub struct Host<L> {
    setup: Setup,
    world: World,
    schedule: Schedule,
    clients: Vec<Seat<L>>,
    /// Those that have yet to ask to be let in.
    door: Door<L>,
    /// What the next client let in is known as.
    next: u32,
    /// How many clients it's to have before the match begins, and the
    /// most it lets in, if that's been said.
    wanted: Option<usize>,
    /// What a joiner's install must match.
    install: Install,
    /// Whether it has yet to have had them all at once. One that leaves
    /// before then is waited on to be replaced; one that leaves after
    /// isn't.
    gathering: bool,
    /// Whether its copy of the match is set up, which it has to be before
    /// the match begins.
    built: bool,
    begun: bool,
    clock: Clock,
    /// The time at this turn, and at the last that drained or refilled
    /// the allowances.
    now: Instant,
    counted: Option<Instant>,
    /// When the clients were last told how everyone stands.
    told: Option<Instant>,
    /// Whether the match is held for everyone, and the actions asked while
    /// it is, which wait for it to go on, each with the client that asked,
    /// if one did.
    held: bool,
    put_off: Vec<(Option<u32>, Action)>,
    /// How many ticks it's had every copy of the match play.
    issued: u64,
    /// Whether anyone has left since the kick votes were last counted,
    /// which can bring the count needed down to the votes already cast.
    parted: bool,
    naming: Naming,
    /// The sides of those who left once all had been let in but before the
    /// match began, by whom: they're taken over as it begins.
    departed: Vec<(u32, String)>,
    /// What it has every copy of the match carry out next, whether or not
    /// the match is held: computer players taking sides over, which
    /// shouldn't wait on a hold that may be long to end.
    taking_over: Vec<Action>,
    /// Who has paused the match and who's for unpausing it, where the match
    /// is played between machines and so pausing has rules.
    pauses: Option<Pauses>,
    computer: Box<MakeComputer>,
    taker: Box<MakeTaker>,
    drawn_name: Box<NameDrawn>,
    /// What the profile each computer player the host makes at launch
    /// plays by goes by, by player id, where it's known, until it's named
    /// so.
    profile_names: BTreeMap<u32, String>,
    /// The computer player of each side still in the match that no client
    /// plays, by player id, once the match has begun.
    computers: BTreeMap<u32, Box<dyn ComputerPlayer>>,
    /// Their thinks' turns and the orders waiting to go.
    pacing: Pacing,
    /// The bundles it's given every copy, the last [`KEPT`] of them, and
    /// how many it's given, those of a host it took over from included.
    kept: VecDeque<Bundle>,
    bundles: u64,
    /// How long the match has gone on for, leaving out time it was held,
    /// and how long it had as each of the bundles kept was given.
    going: Duration,
    given_at: VecDeque<Duration>,
    /// Whether every client is to be told where every other is.
    machines_changed: bool,
    /// Whether it took over from the host that made the game, which lets
    /// nobody new in.
    successor: bool,
    /// Whether it's yet to say it's taken over as host, and the old host's
    /// client while that's yet to go.
    succeeding: bool,
    old_host: Option<u32>,
}

/// How a match stood when its host went, as a machine it left behind has
/// it: what that machine needs to take charge of the match.
pub struct Charge {
    pub setup: Setup,
    /// What the old host knew the machine's client as.
    pub me: u32,
    /// The machine's copy of the match, if it's set up yet, and its
    /// schedule, having played `played` bundles.
    pub world: Option<World>,
    pub schedule: Schedule,
    pub played: u64,
    /// The bundles the machine kept, by which they were, and how many it
    /// had in all.
    pub kept: Vec<(u64, Bundle)>,
    pub received: u64,
    /// How many actions its client had asked for.
    pub asked: u64,
    /// How everyone stood, as the old host last said.
    pub status: Option<Status>,
    /// Where every other machine is.
    pub machines: Vec<Machine>,
    /// The old host's own client, if it had one, and whether it left on
    /// purpose rather than being lost.
    pub host: Option<u32>,
    pub host_left: bool,
}

/// A client as the host has it.
struct Seat<L> {
    id: u32,
    /// None for one yet to follow a host that's taken over, or the old
    /// host itself.
    link: Option<L>,
    /// How many bundles it holds.
    received: u64,
    /// Whether it's following a host that's taken over, and has yet to
    /// hand on the bundles that host lacks.
    handing: bool,
    /// Whether it's the old host, which left on purpose: it holds nothing
    /// up, and goes once the match is let go.
    departing: bool,
    players: Vec<u32>,
    /// The sides whose computer players its machine runs, giving their
    /// orders as it does its person's.
    computers: Vec<u32>,
    /// What the person at it goes by, unlike anyone else in the match.
    name: String,
    /// Whether it's let do anything.
    trusted: bool,
    diverged: bool,
    lost: bool,
    /// Whether it's said its copy of the match is set up, or that it
    /// couldn't be.
    ready: bool,
    failed: bool,
    /// How many actions it's asked for, and how many of those it's been
    /// told are dealt with.
    asked: u64,
    answered: u64,
    /// When it was last heard from, if it has been since it was let in,
    /// and when it was last sent anything.
    heard: Option<Instant>,
    sent: Instant,
    /// How many ticks it's said its copy has played.
    played: u64,
    /// Whether it's said its machine is short of time.
    short: bool,
    /// Whether it's behind on saying it has what it's been sent.
    lagging: bool,
    /// How much longer it may hold the match before it can be dropped.
    allowance: Duration,
    /// Whether it's for dropping those holding the match.
    vote: bool,
    /// How many it had asked for before the first of its actions put off
    /// while the match is held, and how many bytes those put off come to.
    put_off_from: Option<u64>,
    put_off_bytes: usize,
    /// The clients it's for kicking out.
    kicking: Vec<u32>,
    /// Whether it's been kicked out, and is to be told so as it goes.
    kicked: bool,
}

/// What a host's turn plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// Nothing, the match not having begun.
    Wait,
    /// A tick, unless the match is held still.
    Play,
    /// No tick, only carrying out what's asked.
    Relay,
    /// A tick, whether or not the match is held still.
    Tick,
}

/// What a turn hears from the clients.
#[derive(Default)]
struct Heard {
    /// The actions asked that the askers may have carried out, each with
    /// who asked.
    actions: Vec<(Option<u32>, Action)>,
    /// Each client's first action taken, by how many it had asked for
    /// before it.
    first_taken: BTreeMap<u32, u64>,
    /// Whether any vote for dropping those holding the match changed.
    votes_changed: bool,
    /// Each kick vote cast or taken back: by whom, against whom, and which.
    kicks: Vec<(u32, u32, bool)>,
    /// What's said for everyone, to pass on at once.
    said: Vec<Said>,
    /// The clients whose copies stopped standing as the host's does, with
    /// the step each was found at.
    diverged: Vec<(u32, u64)>,
    /// Bundles of the old host's that followers handed on, in order.
    handed: Vec<Bundle>,
}

/// Something a turn brought that those running the host may want to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A client left, its link was lost, or it sent what isn't a
    /// message.
    Left(u32),
    /// A client's copy of the match stopped standing as the host's does.
    Diverged { client: u32, step: u64 },
    /// The match is held for everyone, or let go.
    Held(bool),
}

/// Whether `words` are fit to pass on as chat: no longer than a chat
/// line holds, and nothing but what can be typed.
fn sayable(words: &str) -> bool {
    typeable(words, tgsim::CHAT_LONGEST)
}

/// Whether `words` are worth passing on as chat: [sayable](sayable), and
/// not blank.
pub(crate) fn worth_saying(words: &str) -> bool {
    sayable(words) && !words.trim().is_empty()
}

/// Whether a host carries out `action` for a client it doesn't trust
/// that gives the orders of `players`.
pub fn allows(players: &[u32], action: &Action) -> bool {
    match action {
        // A multiplayer match takes no cheats: script-commands#cheats-allowed.
        Action::Order {
            command: tgsim::Command::Cheat(_),
            ..
        } => false,
        Action::Order { player, .. } => players.contains(player),
        Action::Pause(_) => !players.is_empty(),
        Action::Resign(player) => players.contains(player),
        // Anyone may rename themselves, the host filling in who they are.
        Action::Rename { .. } => true,
        // Chat is from the client's own side, or from none if it only
        // watches.
        Action::Chat { from, words, .. } => {
            let speaker = match from {
                Some(player) => players.contains(player),
                None => players.is_empty(),
            };
            speaker && sayable(words)
        }
        // The speed, and hurrying a scripted scene on, are the host's to
        // set, and names and what pausing came to its to give.
        Action::Speed(_)
        | Action::Skip(_)
        | Action::Win(_)
        | Action::Lose(_)
        | Action::Raise { .. }
        | Action::Destroy(_)
        | Action::Name { .. }
        | Action::NameComputer { .. }
        | Action::TakeOver { .. }
        | Action::Pausing(_) => false,
    }
}

impl<L> Seat<L> {
    /// Whether the host carries out `action` for it.
    fn may(&self, action: &Action) -> bool {
        let computer = match action {
            Action::Order { player, .. } | Action::NameComputer { player, .. } => {
                self.computers.contains(player)
            }
            _ => false,
        };
        self.trusted || computer || allows(&self.players, action)
    }

    /// Whether it gives side `player`'s orders, for its person or a
    /// computer player.
    fn plays(&self, player: u32) -> bool {
        self.players.contains(&player) || self.computers.contains(&player)
    }

    /// Whether it's staying with a side, and so has a say in kicking out.
    fn sided(&self) -> bool {
        !self.lost && !self.players.is_empty()
    }
}

impl<L: Link> Host<L> {
    /// A host of the match `world`, which `setup` set up and which has
    /// yet to be played.
    pub fn new(setup: Setup, world: World) -> Host<L> {
        let clock = Clock::default();
        Host {
            now: clock.now(),
            clock,
            counted: None,
            told: None,
            held: false,
            put_off: Vec::new(),
            issued: 0,
            parted: false,
            setup,
            world,
            schedule: Schedule::default(),
            clients: Vec::new(),
            door: Door::default(),
            next: 1,
            wanted: None,
            gathering: false,
            built: true,
            begun: false,
            naming: Naming::default(),
            install: Install::default(),
            departed: Vec::new(),
            taking_over: Vec::new(),
            pauses: None,
            computer: Box::new(|_, _| Box::new(tgsim::Idle)),
            taker: Box::new(|_, _| (Box::new(tgsim::Idle), None)),
            drawn_name: Box::new(|_, _| None),
            profile_names: BTreeMap::new(),
            computers: BTreeMap::new(),
            pacing: Pacing::default(),
            kept: VecDeque::new(),
            bundles: 0,
            going: Duration::ZERO,
            given_at: VecDeque::new(),
            machines_changed: false,
            successor: false,
            succeeding: false,
            old_host: None,
        }
    }

    /// A host of the match `charge` has, taking charge of it in place of
    /// one that's gone, for a machine whose client is at the other end of
    /// `own`. Everyone else it knew of is lost to it until they follow,
    /// holding the match: the old host too, unless it left on purpose. It
    /// issues nothing until they've followed or been dropped, and the old
    /// host has gone, when it says it's taken over.
    pub fn take_charge(charge: Charge, own: L) -> Host<L> {
        let Charge {
            setup,
            me,
            world,
            schedule,
            played,
            kept,
            received,
            asked,
            status,
            machines,
            host,
            host_left,
        } = charge;
        // A copy still being set up is given it once it is, with Host::build.
        let built = world.is_some();
        let world = world.unwrap_or_else(|| {
            let pathing = tgmap::Pathing::uniform(1, tgmap::Domain::Land);
            World::from_organizations(Default::default(), pathing, &[])
        });
        let mut taken = Host::new(setup, world);
        // Before the match begins, each tells this one afresh as it
        // follows whether its copy is set up.
        let given = schedule.record().steps > 0 || !schedule.record().given.is_empty();
        let begun = given || !kept.is_empty();
        taken.schedule = schedule;
        // Ticks, as its client tells them.
        let ticks = taken.schedule.record().steps;
        taken.issued = ticks;
        let first = kept.first().map_or(received, |&(at, _)| at);
        taken.bundles = first;
        for (at, bundle) in kept {
            match at < played {
                true => taken.keep(bundle),
                false => taken.catch_up(bundle),
            }
        }
        let now = taken.now;
        for seated in status.into_iter().flat_map(|s| s.seats) {
            let computers = (machines.iter())
                .find(|m| m.client == seated.client)
                .map_or_else(Vec::new, |m| m.computers.clone());
            let ours = seated.client == me;
            let old = Some(seated.client) == host;
            taken.clients.push(Seat {
                id: seated.client,
                link: None,
                received: 0,
                handing: false,
                departing: old && host_left,
                players: seated.players,
                computers,
                name: seated.name,
                trusted: ours,
                diverged: false,
                lost: false,
                ready: begun,
                failed: false,
                asked: 0,
                answered: 0,
                heard: None,
                sent: now,
                played: 0,
                short: false,
                lagging: false,
                allowance: ALLOWANCE,
                vote: false,
                put_off_from: None,
                put_off_bytes: 0,
                kicking: Vec::new(),
                kicked: false,
            });
        }
        let found = taken.clients.iter_mut().find(|c| c.id == me);
        let Some(seat) = found else {
            // Unknown to the old host: it has only itself to take charge of.
            return taken;
        };
        seat.link = Some(own);
        seat.received = received;
        seat.heard = Some(now);
        seat.played = ticks;
        (seat.asked, seat.answered) = (asked, asked);
        let paused = taken.schedule.paused();
        let pauser = taken
            .schedule
            .record()
            .given
            .iter()
            .rev()
            .find_map(|g| match g.action {
                Action::Pausing(tgsim::Pausing::Paused { by }) => Some(by),
                _ => None,
            });
        let pauser = pauser.filter(|_| paused);
        let pauser =
            pauser.and_then(|side| taken.clients.iter().find(|c| c.players.contains(&side)));
        taken.pauses = Some(Pauses::paused_by(pauser.map(|c| c.id)));
        taken.next = taken.clients.iter().map(|c| c.id + 1).max().unwrap_or(1);
        taken.wanted = Some(taken.clients.len());
        (taken.begun, taken.built, taken.held) = (begun, built, true);
        (taken.successor, taken.succeeding) = (true, true);
        taken.old_host = host.filter(|h| taken.clients.iter().any(|c| c.id == *h));
        taken.machines_changed = true;
        taken
    }

    /// Whether it's in charge of the match in place of a host that's gone
    /// and has yet to take over as host.
    pub fn backup(&self) -> bool {
        self.succeeding
    }

    /// Says it's taken over as host.
    fn succeed(&mut self) {
        self.succeeding = false;
        let own = self.clients.iter().find(|c| c.trusted).map(|c| c.id);
        if let Some(own) = own {
            self.tell(&ToClient::Succeeded(own));
        }
    }

    /// A host of the match `setup` sets up, between the sides `sides`,
    /// before its own copy is: it lets clients in and hears from them, but
    /// waits for [`Host::build`] before the match begins.
    pub fn awaiting(setup: Setup, sides: tgsim::Sides) -> Host<L> {
        let pathing = tgmap::Pathing::uniform(1, tgmap::Domain::Land);
        let mut host = Host::new(setup, World::from_organizations(sides, pathing, &[]));
        host.built = false;
        host
    }

    /// Gives it its copy of the match, which `setup` set up and which has
    /// yet to be played, for one made [awaiting](Host::awaiting) it.
    pub fn build(&mut self, world: World) {
        self.world = world;
        self.built = true;
    }

    /// Has it play the match as one between machines, where only a person
    /// with a side pauses it, and others unpause it only by vote.
    pub fn multiplayer(&mut self) {
        self.pauses.get_or_insert_default();
    }

    /// Has it play the match `speed` times as fast from its next turn on,
    /// as only whoever hosts may have it.
    pub fn speed(&mut self, speed: f32) {
        self.put_off.push((None, Action::Speed(speed)));
    }

    /// Has it name those in the match by `naming`, rather than by
    /// [`Naming::default`].
    pub fn name_by(&mut self, naming: Naming) {
        self.naming = naming;
    }

    /// Lets in only those whose install matches `install`, this machine's.
    pub fn installed(&mut self, install: Install) {
        self.install = install;
    }

    /// Has computer players that `computer` makes play the sides nobody
    /// else does, rather than ones that give no orders. It's given how the
    /// match was set up and the side's player id.
    fn computers_by(
        &mut self,
        computer: impl Fn(&Setup, u32) -> Box<dyn ComputerPlayer> + Send + Sync + 'static,
    ) {
        self.computer = Box::new(computer);
    }

    /// The warnings its computer players have for the message log of the
    /// machine it runs on since last asked.
    pub fn warnings(&mut self) -> Vec<String> {
        self.pacing.warnings()
    }

    /// Has computer players playing by `profiles` play the sides nobody
    /// else does.
    pub fn computers_from(&mut self, profiles: crate::Profiles) {
        self.profile_names.clone_from(profiles.names());
        let named = profiles.clone();
        self.drawn_name = Box::new(move |setup, player| named.name(setup, player));
        let takers = profiles.clone();
        self.takers_by(move |setup, player| takers.taker(setup, player));
        self.computers_by(move |setup, player| profiles.player(setup, player));
    }

    /// Has computer players that `taker` makes take sides over mid-match,
    /// rather than ones that give no orders. It's given how the match was
    /// set up and the side's player id, and gives the name of the profile
    /// the one it makes plays by, if there is one.
    fn takers_by(
        &mut self,
        taker: impl Fn(&Setup, u32) -> (Box<dyn ComputerPlayer>, Option<String>) + Send + Sync + 'static,
    ) {
        self.taker = Box::new(taker);
    }

    /// Has it tell the time by `clock`.
    pub fn clock(&mut self, clock: Clock) {
        self.now = clock.now();
        self.clock = clock;
    }

    /// Whether the match is held for everyone, waiting on those whose
    /// standing holds it or then on the rest catching up.
    pub fn held(&self) -> bool {
        self.held
    }

    /// Has it let in `clients` clients and no more, and be
    /// [`Host::waiting`] until it has them.
    pub fn want(&mut self, clients: usize) {
        self.wanted = Some(clients);
        self.gathering = self.clients.len() < clients;
    }

    /// Whether those running it should hold off beginning the match:
    /// until it has had as many clients as it [wants](Host::want), and
    /// while any of those left has yet to say, as far as it's heard, that
    /// its copy of the match is set up. A match begun before then leaves
    /// those clients behind from the start.
    pub fn waiting(&self) -> bool {
        let failed = self.clients.iter().any(|c| c.failed);
        !self.built || self.gathering || failed || self.clients.iter().any(|c| !c.ready)
    }

    /// Whether the match can't begin, as one of those in it couldn't set
    /// its copy up, now that every other has said how it went
    /// ([multiplayer#load-failure]). Those running it then
    /// [close](Host::close) it.
    ///
    /// [multiplayer#load-failure]: ../../../docs/spec/multiplayer.toml
    pub fn failed(&self) -> bool {
        !self.begun
            && !self.gathering
            && self.clients.iter().any(|c| c.failed)
            && self.clients.iter().all(|c| c.ready)
    }

    /// Has it carry out whatever `client` asks from here on: any player's
    /// orders, and what changes a match outside its rules, such as
    /// [`Action::Win`]. For the client of whoever runs the host.
    pub fn trust(&mut self, client: u32) {
        for seat in &mut self.clients {
            seat.trusted |= seat.id == client;
        }
    }

    /// What the match was set up from.
    pub fn setup(&self) -> &Setup {
        &self.setup
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    /// How long the host's copy of the match, and its computer players,
    /// have taken.
    pub fn timings(&mut self) -> &mut tgsim::timings::Timings {
        &mut self.world.timings
    }

    pub fn schedule(&self) -> &Schedule {
        &self.schedule
    }

    /// How many clients it has.
    pub fn clients(&self) -> usize {
        self.clients.len()
    }

    /// Leaves the match, letting its clients go once they've had what it
    /// sent: that the clients it [trusts](Host::trust), those of whoever
    /// runs it, have left, as any other that quits, for the rest to carry
    /// on without it.
    pub fn end(&mut self) {
        for seat in &mut self.clients {
            seat.lost |= seat.trusted;
        }
        self.part();
        self.clients.clear();
    }

    /// Ends the match for everyone in it, telling each so, and saying it
    /// if the match is [over](World::over): nobody quits, and each still
    /// in it is handed back, by what it knows them as, at the other end of
    /// their link.
    pub fn close(&mut self) -> Vec<(u32, L)> {
        self.tell(&ToClient::Ended {
            said: self.world.over,
        });
        (self.clients.drain(..))
            .filter(|seat| !seat.lost && !seat.departing)
            .filter_map(|seat| Some((seat.id, seat.link?)))
            .collect()
    }

    /// [Closes](Host::close) the match, leaving its copy as it stands and
    /// the record of what it was given.
    pub fn finish(mut self) -> (World, Record) {
        self.close();
        (self.world, self.schedule.record().clone())
    }

    /// Lets in a client at the other end of `link` to give the orders of
    /// `players`, or only to watch if there are none, for a person going
    /// by `name`, numbered if anyone in the match does already. Returns
    /// what it's known as; one that isn't let in is told why.
    pub fn admit(&mut self, link: L, players: Vec<u32>, name: &str) -> Result<u32, Refusal> {
        self.admit_running(link, players, Vec::new(), name)
    }

    /// As [`Host::admit`], the client's machine also running the computer
    /// players of `computers`, which the host then leaves to it until it
    /// goes.
    pub fn admit_running(
        &mut self,
        link: L,
        mut players: Vec<u32>,
        mut computers: Vec<u32>,
        name: &str,
    ) -> Result<u32, Refusal> {
        players.sort_unstable();
        players.dedup();
        computers.sort_unstable();
        computers.dedup();
        computers.retain(|p| !players.contains(p));
        self.admit_named(link, players, computers, crate::name(name))
    }

    /// As [`Host::admit_named`], known as `id`, which no client is yet.
    pub(crate) fn admit_as(
        &mut self,
        id: u32,
        link: L,
        players: Vec<u32>,
        computers: Vec<u32>,
        name: Option<String>,
    ) -> Result<u32, Refusal> {
        let next = self.next.max(id + 1);
        self.next = id;
        let admitted = self.admit_named(link, players, computers, name);
        self.next = next;
        admitted
    }

    /// As [`Host::admit_running`], for a person going by `name`, made
    /// already: as a lobby has it, numbered perhaps past what's typed, so
    /// not cut again. None for one with no name.
    pub(crate) fn admit_named(
        &mut self,
        mut link: L,
        players: Vec<u32>,
        computers: Vec<u32>,
        name: Option<String>,
    ) -> Result<u32, Refusal> {
        let taken = |name: &str| self.client_named(name);
        let name = name.map(|n| crate::unique(&n, &self.naming.numbered, taken));
        // Its name is what it asked with, so it didn't ask with a message.
        let refused = (self.refuses(&players, &computers))
            .or_else(|| name.is_none().then_some(Refusal::Lost))
            .or_else(|| {
                let welcome = Welcome {
                    client: self.next,
                    setup: self.setup.clone(),
                    players: players.clone(),
                    computers: computers.clone(),
                    name: name.clone().unwrap_or_default(),
                };
                let sent = link.send(encode(&ToClient::Start(welcome)));
                sent.err().map(|_| Refusal::Lost)
            });
        if let Some(refusal) = refused {
            refuse(&mut link, refusal);
            return Err(refusal);
        }
        let id = self.next;
        self.next += 1;
        let name = name.expect("a client is let in with a name");
        self.clients.push(Seat {
            id,
            link: Some(link),
            received: self.bundles,
            handing: false,
            departing: false,
            players,
            computers,
            name,
            trusted: false,
            diverged: false,
            lost: false,
            ready: false,
            failed: false,
            asked: 0,
            answered: 0,
            heard: None,
            sent: self.now,
            played: 0,
            short: false,
            lagging: false,
            allowance: ALLOWANCE,
            vote: false,
            put_off_from: None,
            put_off_bytes: 0,
            kicking: Vec::new(),
            kicked: false,
        });
        self.gathering &= self.wanted.is_some_and(|w| self.clients.len() < w);
        self.machines_changed = true;
        Ok(id)
    }

    /// Why a client wouldn't be let in to give the orders of `players`
    /// and run the computer players of `computers`, if it wouldn't.
    fn refuses(&self, players: &[u32], computers: &[u32]) -> Option<Refusal> {
        if self.begun {
            return Some(Refusal::Begun);
        }
        if self.wanted.is_some() && !self.gathering {
            return Some(Refusal::Full);
        }
        players.iter().chain(computers).find_map(|&p| {
            // Independent players are nobody's to play.
            if self.world.sides.player(p).is_none_or(|q| q.independent) {
                return Some(Refusal::NoPlayer(p));
            }
            let taken = self.clients.iter().any(|c| c.plays(p));
            taken.then_some(Refusal::Taken(p))
        })
    }

    /// Takes a link to a client that has yet to say what it wants, which
    /// [`Host::seat`] lets in once it has.
    pub fn greet(&mut self, link: L) {
        self.door.greet(link, self.clock.now());
    }

    /// Lets in the clients greeted that have since asked to join, each as
    /// [`Host::admit`] would, returning what became of each that asked.
    pub fn seat(&mut self) -> Vec<Result<u32, Refusal>> {
        // One that took over waits to hear from those it might be followed by.
        let late = self.begun && !self.successor;
        let asked = self.door.asked(self.clock.now(), late);
        (asked.into_iter())
            .map(|asked| {
                let (mut link, join) = asked?;
                if let Some(follow) = join.follow {
                    return self.follow(link, follow);
                }
                let own = &self.install;
                // Too late is said before what's wrong with its install.
                let refused = match self.begun {
                    _ if self.successor => Some(Refusal::NotOriginal),
                    true => Some(Refusal::Begun),
                    false => other_version(own, &join.install).or(other_data(own, &join.install)),
                };
                match refused {
                    Some(refusal) => {
                        refuse(&mut link, refusal);
                        Err(refusal)
                    }
                    None => self.admit(link, join.players, &join.name),
                }
            })
            .collect()
    }

    /// Takes on a machine the old host left behind, at the other end of
    /// `link`, that offers to `follow` this one: one it knows of, ranked
    /// below its own, telling it how many bundles there are to have.
    fn follow(&mut self, mut link: L, follow: Follow) -> Result<u32, Refusal> {
        let own = self.clients.iter().find(|c| c.trusted).map(|c| c.id);
        let seat = (self.clients.iter_mut())
            .filter(|c| own.is_some_and(|own| c.id > own) && !c.lost && !c.departing)
            .find(|c| c.id == follow.client);
        let Some(seat) = seat else {
            refuse(&mut link, Refusal::Lost);
            return Err(Refusal::Lost);
        };
        let leading = ToClient::Leading {
            received: self.bundles,
        };
        if link.send(encode(&leading)).is_err() {
            return Err(Refusal::Lost);
        }
        seat.link = Some(link);
        seat.heard = Some(self.now);
        seat.sent = self.now;
        seat.received = follow.received;
        seat.handing = true;
        (seat.asked, seat.answered) = (follow.asked, follow.asked);
        self.machines_changed = true;
        // One that heard the old host leave on purpose says so for any
        // that didn't.
        if follow.left {
            let old = (self.clients.iter_mut()).find(|c| Some(c.id) == self.old_host && !c.lost);
            if let Some(old) = old {
                old.departing = true;
            }
        }
        debug!(
            "client {} follows, having had {} bundles",
            follow.client, follow.received
        );
        Ok(follow.client)
    }

    /// Hears from the clients let in before the match has begun, without
    /// beginning it, as a turn hears them: which are ready, who's gone,
    /// who's for dropping or kicking whom, and what's said, everyone being
    /// told how they all stand. One that goes quiet holds the match, and
    /// can be dropped, as in play. What's asked of the match before it
    /// begins is dropped, as the client is told.
    pub fn wait(&mut self) -> Vec<Event> {
        self.go(Turn::Wait)
    }

    /// Lets go of the clients that have gone, telling those left of each.
    fn part(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        // Telling those left may find more gone.
        while self.clients.iter().any(|c| c.lost) {
            let lost: Vec<_> = self.clients.extract_if(.., |c| c.lost).collect();
            for mut seat in lost {
                let (client, kicked) = (seat.id, seat.kicked);
                for other in &mut self.clients {
                    other.kicking.retain(|&c| c != client);
                }
                // What it asked while the match was held goes with it,
                // rather than steer the computer player taking its side.
                self.put_off.retain(|&(asker, _)| asker != Some(client));
                if let Some(pauses) = &mut self.pauses {
                    let let_go = pauses.leave(client).into_iter().map(|a| (None, a));
                    self.put_off.extend(let_go);
                }
                // Its sides, its person's and its computer players', are
                // played on by new computer players once the match has
                // begun, but for those that have lost; before then, its
                // person's is unless another is to be let in for it.
                let mut sides: Vec<u32> = seat
                    .players
                    .iter()
                    .chain(&seat.computers)
                    .copied()
                    .collect();
                sides.sort_unstable();
                for player in sides {
                    if self.begun {
                        if self.world.outcome(player) != Outcome::Lost {
                            let stood = self.side_name(player, &seat.name);
                            let taken_over = self.take_over(player, &stood);
                            self.taking_over.push(taken_over);
                        }
                    } else if !self.gathering && seat.players.contains(&player) {
                        self.departed.push((player, seat.name.clone()));
                    }
                }
                if self.succeeding && self.old_host == Some(client) {
                    self.old_host = None;
                    self.succeed();
                }
                let left = ToClient::Left(Gone {
                    client,
                    players: seat.players,
                    name: seat.name,
                    kicked,
                });
                if kicked && let Some(link) = &mut seat.link {
                    let _ = link.send(encode(&left));
                }
                events.push(Event::Left(client));
                self.parted = true;
                self.tell(&left);
            }
        }
        events
    }

    /// Has a new computer player take over side `player`, which went by
    /// `stood`, named after it unlike anyone else in the match.
    fn take_over(&mut self, player: u32, stood: &str) -> Action {
        let name = format!("{stood}{}", self.naming.taken_over);
        let name = self.unnamed(&name);
        let (computer, by) = (self.taker)(&self.setup, player);
        self.computers.insert(player, computer);
        self.profile_names.remove(&player);
        let by = by.unwrap_or_else(|| name.clone());
        Action::TakeOver { player, name, by }
    }

    /// What side `player` goes by: its person's or computer player's name,
    /// as the match has it, or `person`'s where the match has yet to name
    /// it. A computer player is named after its profile by the machine it
    /// thinks on, which alone knows it.
    fn side_name(&self, player: u32, person: &str) -> String {
        let sides = &self.world.sides;
        let named = (sides.names.get(&player))
            .or_else(|| sides.computers.get(&player))
            .or_else(|| self.naming.computers.get(&player));
        named.map_or_else(|| person.to_string(), Clone::clone)
    }

    /// Whether anyone in the match goes by `name`: a person, a computer
    /// player that took a side over or is to, one named after its profile
    /// or to be, or one playing a side nobody else does.
    fn named(&self, name: &str) -> bool {
        self.named_but(name, None)
    }

    /// As [`Host::named`], leaving out the person at client `but`.
    fn named_but(&self, name: &str, but: Option<u32>) -> bool {
        let sides = &self.world.sides;
        let to_take_over = |a: &Action| matches!(a, Action::TakeOver { name: n, .. } if n == name);
        let played = |p: &u32| {
            sides.names.contains_key(p) || sides.computers.contains_key(p) || self.seated(*p)
        };
        let client_named = |c: &Seat<L>| Some(c.id) != but && c.name == name;
        let to_rename = |(c, a): &(Option<u32>, Action)| matches!(a, Action::Rename { name: n, .. } if n == name && *c != but);
        self.clients.iter().any(client_named)
            || self.put_off.iter().any(to_rename)
            || sides.computers.values().any(|c| c == name)
            || self.taking_over.iter().any(to_take_over)
            || self.profile_names.values().any(|c| c == name)
            || (self.naming.computers.iter()).any(|(p, c)| c == name && !played(p))
    }

    /// What a client `asked`, after `before` this turn: as asked, but for
    /// naming its machine's computer player, which is made unlike anyone
    /// else's name in the match as the host's own are, and dropped where
    /// it's been named already or the name isn't one.
    fn name_computer(
        &mut self,
        asked: (Option<u32>, Action),
        before: &[(Option<u32>, Action)],
    ) -> Option<(Option<u32>, Action)> {
        let (client, Action::NameComputer { player, name }) = asked else {
            return Some(asked);
        };
        let naming = |(_, a): &(_, Action)| matches!(a, Action::NameComputer { player: p, .. } if *p == player);
        let named = self.world.sides.computers.contains_key(&player)
            || self.put_off.iter().chain(before).any(naming);
        let fit = !name.trim().is_empty() && typeable(&name, COMPUTER_NAME_LONGEST);
        if named || !fit {
            return None;
        }
        // What the host would have named it is moot.
        self.profile_names.remove(&player);
        let name = self.unnamed(&name);
        Some((client, Action::NameComputer { player, name }))
    }

    /// What a client `asked`: as asked, but for renaming the person at it,
    /// which the host fills in with who they were and the sides they play,
    /// making the name unlike anyone else's in the match. Dropped where
    /// it isn't a name or changes nothing.
    fn rename(&mut self, asked: (Option<u32>, Action)) -> Option<(Option<u32>, Action)> {
        let (Some(client), Action::Rename { name, .. }) = &asked else {
            return Some(asked);
        };
        let name = crate::name(name)?;
        let numbered = &self.naming.numbered;
        let name = crate::unique(&name, numbered, |n| self.named_but(n, Some(*client)));
        let seat = self.clients.iter().find(|c| c.id == *client)?;
        // What they go by once any rename held up by a hold is carried out.
        let was = (self.put_off.iter().rev())
            .find_map(|(c, a)| match a {
                Action::Rename { name, .. } if *c == Some(*client) => Some(name.clone()),
                _ => None,
            })
            .unwrap_or_else(|| seat.name.clone());
        if was == name {
            return None;
        }
        let players = seat.players.clone();
        Some((asked.0, Action::Rename { players, was, name }))
    }

    /// Has the person a rename carried out is about go by the new name.
    fn renamed(&mut self, action: &Action) {
        if let Action::Rename { was, name, .. } = action
            && let Some(seat) = self.clients.iter_mut().find(|c| c.name == *was)
        {
            seat.name.clone_from(name);
        }
    }

    /// `name`, numbered if it must be to be unlike anyone's in the match.
    fn unnamed(&self, name: &str) -> String {
        crate::unique(name, &self.naming.numbered, |n| self.named(n))
    }

    /// Whether a client goes by `name`.
    fn client_named(&self, name: &str) -> bool {
        self.clients.iter().any(|c| c.name == name)
    }

    /// Whether a client gives side `player`'s orders, for a person or a
    /// computer player its machine runs.
    fn seated(&self, player: u32) -> bool {
        self.clients.iter().any(|c| c.plays(player))
    }

    /// The orders of the computer player of each side that no client
    /// plays, lost or not, making one for a side as it comes to need it.
    /// A side whose person leaves is the computer's from the turn after.
    /// One launched as a computer player is first named after its
    /// profile, the one drawn for it if none was chosen.
    fn think(&mut self) -> Vec<Action> {
        // Computer players give no orders while a scripted scene plays.
        if self.world.triggers.cutscene {
            return Vec::new();
        }
        let theirs: Vec<u32> = (tgmap::sides(&self.world.sides.players))
            .map(|p| p.id)
            .filter(|&p| !self.seated(p))
            .collect();
        let (setup, world, make) = (&self.setup, &self.world, &self.computer);
        self.computers.retain(|p, _| theirs.contains(p));
        let mut launched = Vec::new();
        for player in theirs {
            if let Entry::Vacant(made) = self.computers.entry(player) {
                made.insert(make(setup, player));
                let name = match self.profile_names.remove(&player) {
                    Some(name) => Some(name),
                    // Only one launched on "Random": one taking a side over
                    // has its own name.
                    None if setup.computers.get(&player) == Some(&None) => {
                        (self.drawn_name)(setup, player)
                    }
                    None => None,
                };
                launched.extend(name.map(|name| (player, name)));
            }
        }
        // Each unlike anyone else's, those named before it here included,
        // so two on one profile can be told apart.
        let mut named = Vec::new();
        for (player, name) in launched {
            let given = |n: &str| {
                let given =
                    |a: &Action| matches!(a, Action::NameComputer { name, .. } if name == n);
                named.iter().any(given)
            };
            let name = crate::unique(&name, &self.naming.numbered, |n| self.named(n) || given(n));
            named.push(Action::NameComputer { player, name });
        }
        for (&player, computer) in &mut self.computers {
            self.pacing
                .think(computer.as_mut(), world, player, self.now);
        }
        // What's waiting goes whatever's become of its side.
        let due = self.pacing.due(self.now).into_iter();
        let orders = due.map(|(player, command)| Action::Order { player, command });
        named.into_iter().chain(orders).collect()
    }

    /// Tells each client that's asked for more since it was last told
    /// that all it's asked for is dealt with, short of what waits for a
    /// held match to go on.
    fn answer(&mut self) {
        for seat in &mut self.clients {
            let dealt_with = seat.put_off_from.unwrap_or(seat.asked);
            if seat.answered < dealt_with {
                seat.answered = dealt_with;
                seat.sent = self.now;
                let answered = encode(&ToClient::Answered(dealt_with));
                if let Some(link) = &mut seat.link {
                    seat.lost |= link.send(answered).is_err();
                }
            }
        }
    }

    /// Takes what the clients have sent, has every copy of the match
    /// carry out what they asked that it lets them, and plays a tick
    /// unless the match is held still.
    pub fn turn(&mut self) -> Vec<Event> {
        self.go(Turn::Play)
    }

    /// As [`Host::turn`], but playing no tick: for carrying out what's
    /// asked sooner than the next tick.
    pub fn relay(&mut self) -> Vec<Event> {
        self.go(Turn::Relay)
    }

    /// As [`Host::turn`], but playing a tick whether or not the match is
    /// held still: for what keeps the match's time itself.
    pub fn tick(&mut self) -> Vec<Event> {
        self.go(Turn::Tick)
    }

    /// A turn of the kind `turn` is, first beginning the match if it's yet
    /// to begin and `turn` doesn't wait.
    fn go(&mut self, turn: Turn) -> Vec<Event> {
        let play = turn != Turn::Wait;
        assert!(
            self.built || !play,
            "a match begins once the host's copy is set up"
        );
        self.now = self.clock.now();
        let mut actions = match play && !self.begun {
            true => self.begin(),
            false => Vec::new(),
        };
        self.begun |= play;
        let mut heard = self.hear();
        for bundle in std::mem::take(&mut heard.handed) {
            self.catch_up(bundle);
        }
        self.fill();
        for asked in std::mem::take(&mut heard.actions) {
            let asked = self.name_computer(asked, &actions);
            actions.extend(asked.and_then(|asked| self.rename(asked)));
        }
        let mut events = Vec::new();
        for (client, step) in heard.diverged {
            events.push(Event::Diverged { client, step });
            self.tell(&ToClient::Diverged { client, step });
        }
        for said in heard.said {
            self.tell(&ToClient::Said(said));
        }
        let votes_changed = heard.votes_changed | self.kick(heard.kicks);
        let was_held = self.held;
        self.judge();
        // Nothing's carried out before the match begins.
        // Computer players take sides over whether or not the match is held.
        let mut given = std::mem::take(&mut self.taking_over);
        if play {
            match self.held {
                true => self.put_off(actions, &heard.first_taken),
                false => given.extend(self.let_go(actions)),
            }
            for action in &given {
                self.renamed(action);
                self.schedule.act(action.clone());
            }
        }
        let tick = match turn {
            Turn::Wait => None,
            _ if self.held => Some(false),
            Turn::Play => Some(!self.schedule.pausing()),
            Turn::Relay => Some(false),
            Turn::Tick => Some(true),
        };
        // Judged once this turn's pausing is carried out, so orders aren't
        // decided for a match standing still, which would only have them
        // pile up or land on a stale match once it goes on.
        if tick == Some(true) {
            let began = std::time::Instant::now();
            let orders = self.think();
            self.world.timings.thought(began);
            for order in &orders {
                self.schedule.act(order.clone());
            }
            given.extend(orders);
        }
        // Whether anyone's side resigned, leaving them watching.
        let resigned = match tick.filter(|&tick| tick || !given.is_empty()) {
            Some(tick) => self.carry_out(given, tick),
            None => false,
        };
        self.answer();
        if self.held != was_held {
            events.push(Event::Held(self.held));
        }
        let parted = self.part();
        // Everyone hears at once that the match is held or let go, how
        // the votes stand, which a voter sees its own by, and who's gone.
        let due = self.told.is_none_or(|t| self.now >= t + TOLD);
        let changed = votes_changed || resigned || !parted.is_empty();
        if due || self.held != was_held || changed {
            self.told = Some(self.now);
            self.tell(&ToClient::Status(self.status()));
        }
        events.extend(parted);
        events.extend(self.part());
        if std::mem::take(&mut self.machines_changed) {
            let machines = self.machines();
            self.tell(&ToClient::Machines(machines));
        }
        self.keep_up();
        events
    }

    /// Where each client is that can be reached, but for the one of
    /// whoever runs the host.
    fn machines(&self) -> Vec<Machine> {
        (self.clients.iter().filter(|c| !c.lost))
            .filter_map(|c| {
                Some(Machine {
                    client: c.id,
                    at: c.link.as_ref()?.address()?,
                    computers: c.computers.clone(),
                })
            })
            .collect()
    }

    /// Has its copy of the match play `bundle`, the next of those the old
    /// host gave, keeping it to hand on.
    fn catch_up(&mut self, bundle: Bundle) {
        // One that took over before its own copy heard the match begin
        // hears it from those that did, and doesn't begin it again.
        self.begun = true;
        for action in &bundle.actions {
            self.schedule.act(action.clone());
        }
        match bundle.tick {
            true => _ = self.schedule.step(&mut self.world),
            false => _ = self.schedule.carry_out(&mut self.world),
        }
        self.issued = self.schedule.record().steps;
        self.world.take_notices();
        for seat in &mut self.clients {
            seat.players.retain(|&p| !self.world.resigned(p));
        }
        self.keep(bundle);
    }

    /// Keeps `bundle`, the next given, to hand on.
    fn keep(&mut self, bundle: Bundle) {
        if self.kept.len() == KEPT {
            self.kept.pop_front();
            self.given_at.pop_front();
        }
        self.kept.push_back(bundle);
        self.given_at.push_back(self.going);
        self.bundles += 1;
    }

    /// Sends each client the bundles it lacks; one too far behind for
    /// what's kept is let go.
    fn fill(&mut self) {
        let first = self.bundles - self.kept.len() as u64;
        for seat in &mut self.clients {
            let Some(link) = seat.link.as_mut().filter(|_| !seat.handing) else {
                continue;
            };
            if seat.received < first {
                seat.lost = true;
                continue;
            }
            let lacking = (seat.received - first) as usize;
            for bundle in self.kept.range(lacking.min(self.kept.len())..) {
                seat.lost |= link.send(encode(&ToClient::Step(bundle.clone()))).is_err();
            }
            if lacking < self.kept.len() {
                seat.sent = self.now;
            }
            seat.received = seat.received.max(self.bundles);
        }
    }

    /// What the match is first asked as it begins: every side a person
    /// plays goes by their name from the first, and a side left before
    /// then is a computer player's from the first, unless someone let in
    /// since plays it.
    fn begin(&mut self) -> Vec<(Option<u32>, Action)> {
        let mut actions = Vec::new();
        for seat in &self.clients {
            let name = |&player| Action::Name {
                player,
                name: seat.name.clone(),
            };
            actions.extend(seat.players.iter().map(name).map(|a| (None, a)));
        }
        let departed = std::mem::take(&mut self.departed);
        let departed: Vec<_> = (departed.into_iter())
            .filter(|&(player, _)| !self.seated(player))
            .collect();
        for (player, name) in departed {
            // Named unlike those let in since, who weren't numbered by them.
            let name = crate::unique(&name, &self.naming.numbered, |n| self.client_named(n));
            let taken_over = self.take_over(player, &name);
            self.taking_over
                .extend([Action::Name { player, name }, taken_over]);
        }
        actions
    }

    /// Keeps what's `asked` while the match is held until it goes on, and
    /// so unanswered until then, but for what's more than an asker may have
    /// waiting. `first_taken` is each client's first taken this turn, by
    /// how many it had asked for before it.
    fn put_off(&mut self, asked: Vec<(Option<u32>, Action)>, first_taken: &BTreeMap<u32, u64>) {
        for (client, action) in asked {
            let seat = client.and_then(|c| self.clients.iter_mut().find(|s| s.id == c));
            if let Some(seat) = seat {
                let bytes = encode(&action).len();
                if seat.put_off_bytes + bytes > HELD_LONGEST {
                    debug!("client {}: dropped an action asked while held", seat.id);
                    continue;
                }
                seat.put_off_bytes += bytes;
            }
            self.put_off.push((client, action));
        }
        for seat in &mut self.clients {
            seat.put_off_from = seat.put_off_from.or(first_taken.get(&seat.id).copied());
        }
    }

    /// What's to be carried out of what was put off while the match was
    /// held and what's `asked` now, as the match goes on.
    fn let_go(&mut self, mut asked: Vec<(Option<u32>, Action)>) -> Vec<Action> {
        for seat in &mut self.clients {
            seat.put_off_from = None;
            seat.put_off_bytes = 0;
        }
        let mut put_off = std::mem::take(&mut self.put_off);
        put_off.append(&mut asked);
        self.rule(put_off)
    }

    /// Tells every client to carry out what's `given`, and to play a tick
    /// if `tick`, and does so here; then has whoever played a side that's
    /// resigned only watch, saying whether anyone does.
    fn carry_out(&mut self, given: Vec<Action>, tick: bool) -> bool {
        self.tell_steps(given, tick);
        self.issued += u64::from(tick);
        match tick {
            true => _ = self.schedule.step(&mut self.world),
            false => _ = self.schedule.carry_out(&mut self.world),
        }
        // Nobody reads them here, and they'd only mount up.
        self.world.take_notices();
        let mut resigned = false;
        for seat in &mut self.clients {
            let sides = seat.players.len();
            seat.players.retain(|&p| !self.world.resigned(p));
            resigned |= seat.players.len() != sides;
        }
        resigned
    }

    /// Takes what the clients have sent, as far as a turn takes from each.
    fn hear(&mut self) -> Heard {
        let mut heard = Heard::default();
        let checks = &self.schedule.record().checks;
        let steps = self.schedule.record().steps;
        let mut next = self.bundles;
        let first = self.bundles - self.given_at.len() as u64;
        for seat in &mut self.clients {
            // Taken while it's heard from, and put back after.
            let Some(mut link) = seat.link.take() else {
                continue;
            };
            // One it trusts is heard out, having nobody to hold up but
            // those it's trusted by.
            let most = if seat.trusted {
                usize::MAX
            } else {
                HEARD_A_TURN
            };
            // How many bundles it last said it's had, once all it's said
            // has been taken: what it said before then is out of date.
            let (mut had, mut all) = (None, false);
            for _ in 0..most {
                let message = match link.receive() {
                    Ok(None) => {
                        all = true;
                        break;
                    }
                    Ok(Some(m)) => {
                        seat.heard = Some(self.now);
                        let longest = match seat.handing {
                            true => HANDED_LONGEST,
                            false => LONGEST_HEARD,
                        };
                        (m.len() <= longest).then(|| decode(&m)).flatten()
                    }
                    Err(_) => None,
                };
                match message {
                    Some(ToHost::Ask(action)) => {
                        if seat.may(&action) {
                            heard.first_taken.entry(seat.id).or_insert(seat.asked);
                            heard.actions.push((Some(seat.id), action));
                        }
                        seat.asked += 1;
                    }
                    Some(ToHost::Ready) => seat.ready = true,
                    Some(ToHost::Failed) => (seat.ready, seat.failed) = (true, true),
                    Some(ToHost::Played(progress)) => {
                        seat.played = seat.played.max(progress.ticks);
                        seat.short = progress.short;
                        had = Some(progress.bundles);
                    }
                    Some(ToHost::Vote(vote)) => {
                        heard.votes_changed |= seat.vote != vote;
                        seat.vote = vote;
                    }
                    Some(ToHost::Kick { client, vote }) => {
                        heard.kicks.push((seat.id, client, vote))
                    }
                    Some(ToHost::Say(words)) => {
                        if worth_saying(&words) {
                            let from = seat.players.first().copied();
                            let name = seat.name.clone();
                            heard.said.push(Said {
                                from,
                                name,
                                words,
                                to: Hearers::All,
                            });
                        }
                    }
                    // Too late to change how the match is set up, or to talk
                    // as in one.
                    Some(ToHost::Choose(_) | ToHost::Tell { .. } | ToHost::Got { .. }) => {}
                    // One that took over may not have played what its
                    // followers did, until they've handed it on.
                    Some(ToHost::Check { step, .. }) if step > steps => {}
                    Some(ToHost::Check { step, hash }) => {
                        let stands = checks.binary_search(&(step, hash)).is_ok();
                        if !stands && !seat.diverged {
                            seat.diverged = true;
                            heard.diverged.push((seat.id, step));
                        }
                    }
                    Some(ToHost::Bundle { at, bundle }) if seat.handing => {
                        if at == next {
                            heard.handed.push(bundle);
                            next += 1;
                        }
                        seat.received = seat.received.max(at + 1);
                    }
                    Some(ToHost::Handed) => seat.handing = false,
                    // It had nothing to hand on.
                    Some(ToHost::Bundle { .. }) => {}
                    Some(ToHost::Leave) | None => {
                        seat.lost = true;
                        break;
                    }
                }
            }
            // Judged only as it says so, since one that's busy says nothing
            // however soon it gets what it's sent.
            if let Some(had) = had.filter(|_| all) {
                let next = had.and_then(|h| self.given_at.get(h.saturating_sub(first) as usize));
                let waited = next.map(|&given| self.going - given);
                seat.lagging = waited.is_some_and(|w| w > UNACKNOWLEDGED);
            }
            seat.link = Some(link);
        }
        heard
    }

    /// What `asked`, each with the client that asked if one did, has every
    /// copy of the match given, by the rules for pausing it.
    fn rule(&mut self, asked: Vec<(Option<u32>, Action)>) -> Vec<Action> {
        let pausing = |(_, a): &(_, Action)| matches!(a, Action::Pause(_));
        let Some(pauses) = (self.pauses.as_mut()).filter(|_| asked.iter().any(pausing)) else {
            return asked.into_iter().map(|(_, action)| action).collect();
        };
        let people: Vec<_> = (self.clients.iter())
            .filter(|c| !c.lost)
            .map(|c| Person {
                client: c.id,
                side: c.players.first().copied(),
            })
            .collect();
        let rule = |(client, action)| match (client, action) {
            (Some(client), Action::Pause(pause)) => pauses.ask(client, pause, self.now, &people),
            (_, action) => vec![action],
        };
        asked.into_iter().flat_map(rule).collect()
    }

    /// Casts or takes back each of `kicks`, a voter's vote for kicking a
    /// target out, telling everyone of each that changes anything; then,
    /// if any did or anyone has left since, kicks out those enough are
    /// for kicking out. Whether any vote changed.
    fn kick(&mut self, kicks: Vec<(u32, u32, bool)>) -> bool {
        let mut changed = false;
        let needed = self.kicks_needed();
        for (voter, target, vote) in kicks {
            let sided = |id| self.clients.iter().find(|c| c.id == id && c.sided());
            // Anyone may vote, but only those with a side count. Whoever
            // runs the host is there for good: kicking it would leave
            // everyone else's match with nobody to play it on.
            let can = voter != target && sided(target).is_some_and(|t| !t.trusted);
            if !can {
                continue;
            }
            let Some(seat) = self.clients.iter_mut().find(|c| c.id == voter) else {
                continue;
            };
            if seat.kicking.contains(&target) == vote {
                continue;
            }
            match vote {
                true => seat.kicking.push(target),
                false => seat.kicking.retain(|&c| c != target),
            }
            changed = true;
            let votes = self.kicks_against(target);
            self.tell(&ToClient::Kicking(KickVote {
                voter,
                target,
                vote,
                votes,
                needed,
            }));
        }
        if !changed && !std::mem::take(&mut self.parted) {
            return false;
        }
        // Those already going go as they would have.
        let out: Vec<u32> = (self.clients.iter())
            .filter(|c| !c.lost && self.kicks_against(c.id) >= needed)
            .map(|c| c.id)
            .collect();
        for seat in &mut self.clients {
            seat.kicked |= out.contains(&seat.id);
            seat.lost |= seat.kicked;
        }
        changed
    }

    /// How many of those staying with a side are for kicking `client`
    /// out: a vote cast before its voter's side resigned no longer counts.
    fn kicks_against(&self, client: u32) -> u32 {
        let voters = (self.clients.iter()).filter(|c| c.sided() && c.kicking.contains(&client));
        voters.count() as u32
    }

    /// How many it takes to kick a client out: more than half of those
    /// staying that give any player's orders, the one kicked among them.
    fn kicks_needed(&self) -> u32 {
        majority(self.clients.iter().filter(|c| c.sided()).count())
    }

    /// How `seat` stands at this turn.
    fn standing(&self, seat: &Seat<L>) -> Standing {
        let behind = self.held && !self.holding() && seat.played < self.issued;
        (self.stalled(seat)).unwrap_or(match behind {
            true => Standing::CatchingUp,
            false => Standing::Ok,
        })
    }

    /// How `seat` stands at this turn where that's of its own making,
    /// rather than the match being held for others.
    fn stalled(&self, seat: &Seat<L>) -> Option<Standing> {
        // The client of whoever runs the host is never lost to it.
        // One yet to say anything since it was let in is still starting
        // up, and is found gone only if its link is.
        let silent = seat.heard.is_some_and(|heard| match &seat.link {
            Some(link) => unheard(link, heard, self.now, UNHEARD),
            None => self.now >= heard + UNHEARD,
        });
        // One left behind by the old host is lost to one that's taken over
        // until it follows, and has handed on what it had.
        let unfollowed = seat.link.is_none() || seat.handing;
        if seat.departing {
            None
        } else if !seat.trusted && (silent || unfollowed) {
            Some(Standing::Disconnected)
        } else if seat.diverged {
            Some(Standing::OutOfSync)
        } else if seat.short {
            Some(Standing::LowCpu)
        } else if !seat.trusted && seat.lagging {
            Some(Standing::LowBandwidth)
        } else {
            None
        }
    }

    /// Whether `seat` holds the match. Whoever runs the host is never
    /// dropped, so its client holds the match only for what gets better by
    /// itself.
    fn holds(&self, seat: &Seat<L>) -> bool {
        self.stalled(seat)
            .is_some_and(|s| s.holds() && (!seat.trusted || s == Standing::LowCpu))
    }

    /// Whether any client holds the match, rather than it waiting only on
    /// the rest catching up.
    fn holding(&self) -> bool {
        self.clients.iter().any(|c| self.holds(c))
    }

    /// How many of those still heard from are for dropping those holding
    /// the match, and how many it takes: more than half of them.
    fn votes(&self) -> (u32, u32) {
        let heard: Vec<_> = (self.clients.iter())
            .filter(|c| self.standing(c) != Standing::Disconnected)
            .collect();
        let needed = majority(heard.len());
        let votes = heard.iter().filter(|c| c.vote).count() as u32;
        (votes, needed)
    }

    /// The longest any of those holding the match may yet hold it before
    /// they can be dropped, if any are.
    fn countdown(&self) -> Option<Duration> {
        let holding = self.clients.iter().filter(|c| self.holds(c));
        holding.map(|c| c.allowance).max()
    }

    /// Holds the match while any client's standing holds it, and then
    /// until every client has caught up; drains and refills the
    /// allowances; and drops those holding it once enough are for it and
    /// they've had their allowances.
    fn judge(&mut self) {
        let passed = self.counted.map_or(Duration::ZERO, |c| self.now - c);
        self.counted = Some(self.now);
        if !self.held {
            self.going += passed;
        }
        let holding: Vec<bool> = self.clients.iter().map(|c| self.holds(c)).collect();
        for (seat, &holds) in self.clients.iter_mut().zip(&holding) {
            seat.allowance = match holds {
                true => seat.allowance.saturating_sub(passed),
                false => (seat.allowance + passed / REFILLED).min(ALLOWANCE),
            };
        }
        if holding.contains(&true) {
            self.held = true;
            let (votes, needed) = self.votes();
            let run_out = self.countdown().is_some_and(|left| left <= RUN_OUT);
            let dropped = |seat: &Seat<L>, holds: bool| holds && !seat.trusted;
            let any = (self.clients.iter().zip(&holding)).any(|(c, &holds)| dropped(c, holds));
            if votes >= needed && run_out && any {
                for (seat, &holds) in self.clients.iter_mut().zip(&holding) {
                    seat.lost |= dropped(seat, holds);
                    seat.vote = false;
                }
            }
        } else if self.held {
            let issued = self.issued;
            let caught_up =
                (self.clients.iter()).all(|c| c.lost || c.departing || c.played >= issued);
            self.held = !caught_up;
        }
        // An old host that left on purpose goes once nothing holds the
        // match, so its quitting comes after everything its followers had.
        if !self.held {
            for seat in &mut self.clients {
                seat.lost |= seat.departing;
            }
            // With no old host to see go, it's taken over as the match goes on.
            if self.succeeding && self.old_host.is_none() {
                self.succeed();
            }
        }
    }

    /// How everyone stands, as every client is told.
    fn status(&self) -> Status {
        let seats = (self.clients.iter())
            .map(|c| Seated {
                client: c.id,
                players: c.players.clone(),
                name: c.name.clone(),
                host: c.trusted,
                standing: self.standing(c),
                vote: c.vote,
                kicking: c.kicking.clone(),
                ping: c.link.as_ref().and_then(ping),
                loss: c.link.as_ref().and_then(packet_loss),
            })
            .collect();
        let (votes, needed) = self.votes();
        let countdown = self
            .countdown()
            .map(|left| left.as_secs_f32().ceil() as u32);
        Status {
            seats,
            held: self.held,
            votes,
            needed,
            countdown,
            kicks_needed: self.kicks_needed(),
        }
    }

    /// Lets each client that's heard nothing for a while know the host is
    /// still there.
    fn keep_up(&mut self) {
        let alive = encode(&ToClient::Alive);
        for seat in &mut self.clients {
            if let Some(link) = &mut seat.link
                && self.now >= seat.sent + QUIET
            {
                seat.sent = self.now;
                seat.lost |= link.send(alive.clone()).is_err();
            }
        }
    }

    /// Tells every client to carry out `actions` and then play a tick or
    /// not, over as many steps as keep each to [`STEP_LONGEST`].
    fn tell_steps(&mut self, actions: Vec<Action>, tick: bool) {
        let mut step = Vec::new();
        let mut bytes = 0;
        for action in actions {
            let length = encode(&action).len();
            if !step.is_empty() && bytes + length > STEP_LONGEST {
                let actions = std::mem::take(&mut step);
                self.keep(Bundle {
                    actions,
                    tick: false,
                });
                bytes = 0;
            }
            bytes += length;
            step.push(action);
        }
        self.keep(Bundle {
            actions: step,
            tick,
        });
        self.fill();
    }

    /// Sends `message` to every client it can reach.
    fn tell(&mut self, message: &ToClient) {
        let bytes = encode(message);
        for seat in &mut self.clients {
            if let Some(link) = &mut seat.link {
                seat.sent = self.now;
                seat.lost |= link.send(bytes.clone()).is_err();
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;

    use tgmap::{Domain, Formation, Member, Organization, Pathing};
    use tgsim::{Batch, Command, Given, Pausing, Record, Refused, Sides, Turns, Votes};

    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::door::GREETED;
    use crate::protocol::Progress;
    use crate::protocol::{Join, PROTOCOL};
    use crate::testing::player;
    use crate::{Client, Link, Local, NotJoined, pair, welcome};

    /// A match of players 1 to 4, the first two each with a soldier, the
    /// first's at 10,10 and the second's 10 further along y.
    pub(crate) fn fresh() -> World {
        let organization = |i: u32| Organization {
            hq: None,
            id: i * 2 + 1,
            template: "squad".into(),
            owner: i + 1,
            position: None,
            facing: [0.0, 1.0],
            members: vec![Member {
                id: i * 2 + 2,
                template: "soldier".into(),
                position: [10.0, 10.0 + 10.0 * i as f32],
                facing: [0.0, 1.0],
                speed: 2.0,
                shape: None,
                acceleration: 0.0,
                turn_rate: 0.0,
                trailer: None,
                ethereal: false,
                fighter: None,
                health: 1.0,
                lost: None,
                awake: false,
            }],
            formations: vec![Formation {
                id: "line".into(),
                offsets: vec![[0.0, 0.0]],
                aggressive: false,
                organized: true,
                herding: false,
            }],
            formation: 0,
            combat: None,
            retreat: None,
            leader: None,
            operational_range: None,
            control_range: None,
            primary: None,
            slots: Vec::new(),
            morale: 1.0,
            experience: 0.0,
            efficiency: None,
            locked_bombard: false,
            uncommanded: false,
            unpacks: None,
        };
        let sides = Sides {
            names: Default::default(),
            computers: Default::default(),
            people: Default::default(),
            players: (1..=4).map(|id| player(id, false, true)).collect(),
            teams: Vec::new(),
        };
        let pathing = Pathing::uniform(40, Domain::Land);
        World::from_organizations(sides, pathing, &[organization(0), organization(1)])
    }

    /// A client and the copy of the match it plays.
    struct Copy {
        client: Client<Local>,
        world: World,
    }

    impl std::ops::Deref for Copy {
        type Target = Client<Local>;

        fn deref(&self) -> &Client<Local> {
            &self.client
        }
    }

    impl std::ops::DerefMut for Copy {
        fn deref_mut(&mut self) -> &mut Client<Local> {
            &mut self.client
        }
    }

    impl Copy {
        fn world(&self) -> &World {
            &self.world
        }

        fn advance(&mut self, most: usize) -> Result<(), crate::Lost> {
            self.client.advance(&mut self.world, most)
        }
    }

    pub(crate) fn setup() -> Setup {
        Setup {
            map: "field".into(),
            seed: 3,
            ..Default::default()
        }
    }

    /// A host with a client for each of `seats`, giving the orders of
    /// the players it lists.
    fn hosted(seats: &[&[u32]]) -> (Host<Local>, Vec<Copy>) {
        hosted_by(&Clock::stopped(), seats)
    }

    /// As [`hosted`], everyone telling the time by `clock`.
    fn hosted_by(clock: &Clock, seats: &[&[u32]]) -> (Host<Local>, Vec<Copy>) {
        let mut host = Host::new(setup(), fresh());
        host.clock(clock.clone());
        let clients = seats.iter().enumerate().map(|(seat, players)| {
            let (ours, mut theirs) = pair();
            let name = named(seat as u32 + 1);
            let id = host.admit(ours, players.to_vec(), &name).unwrap();
            let welcome = welcome(&mut theirs).unwrap().unwrap();
            assert_eq!((welcome.client, &welcome.setup), (id, &setup()));
            assert_eq!(welcome.players, *players);
            let mut client = Client::new(theirs);
            client.clock(clock.clone());
            Copy {
                client,
                world: fresh(),
            }
        });
        let clients = clients.collect();
        (host, clients)
    }

    /// What [`hosted`] has the person at each client go by.
    fn named(client: u32) -> String {
        format!("Player {client}")
    }

    /// What a match was given but for the names the host gives sides as
    /// it begins.
    fn asked(record: &Record) -> Vec<Given> {
        let given = record.given.iter().cloned();
        given
            .filter(|g| !matches!(g.action, Action::Name { .. }))
            .collect()
    }

    fn gone(client: u32, players: &[u32]) -> Gone {
        let players = players.to_vec();
        Gone {
            client,
            players,
            name: named(client),
            kicked: false,
        }
    }

    pub(crate) fn go(player: u32, organization: usize, to: [f32; 2]) -> Action {
        let command = Command::Move {
            organization,
            to,
            facing: None,
        };
        Action::Order { player, command }
    }

    /// Plays `turns` turns, every client keeping up.
    fn play(host: &mut Host<Local>, clients: &mut [Copy], turns: usize) {
        for _ in 0..turns {
            assert_eq!(host.turn(), []);
            for c in clients.iter_mut() {
                c.advance(usize::MAX).unwrap();
            }
        }
    }

    #[test]
    fn every_copy_plays_what_the_clients_ask_the_same_way() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[]]);
        let turns = (2.5 / tgsim::TICK) as usize;
        clients[0].ask(go(1, 0, [30.0, 12.0])).unwrap();
        play(&mut host, &mut clients, turns);
        clients[1].ask(go(2, 1, [5.0, 30.0])).unwrap();
        play(&mut host, &mut clients, turns);
        assert_eq!(host.world().steps, 2 * turns as u64);
        assert!(host.world().units[0].position[0] > 12.0);
        assert!(host.world().units[1].position[0] < 9.0);
        let record = host.schedule().record();
        assert_eq!(asked(record).len(), 2);
        assert_eq!(record.checks.len(), 5);
        for c in &clients {
            assert_eq!(c.world().hash(), host.world().hash());
            assert_eq!(c.schedule().record(), record);
            assert_eq!(c.diverged(), []);
        }
        // And is a film of the match.
        let mut again = fresh();
        assert_eq!(record.replay(&mut again), Ok(()));
        assert_eq!(again.hash(), host.world().hash());
    }

    #[test]
    fn a_client_is_only_let_do_what_is_its_to_do() {
        let (mut host, mut clients) = hosted(&[&[1], &[]]);
        // Another player's orders, and anything from one that watches.
        clients[0].ask(go(2, 1, [5.0, 30.0])).unwrap();
        clients[1].ask(go(1, 0, [30.0, 12.0])).unwrap();
        clients[1].ask(Action::Pause(true)).unwrap();
        clients[0].ask(Action::Win(1)).unwrap();
        play(&mut host, &mut clients, 3);
        assert!(asked(host.schedule().record()).is_empty());
        assert_eq!(host.world().steps, 3);
        host.trust(1);
        clients[0].ask(Action::Win(1)).unwrap();
        clients[1].ask(Action::Win(2)).unwrap();
        play(&mut host, &mut clients, 1);
        assert_eq!(asked(host.schedule().record()).len(), 1);
        // An order the match refuses is refused in every copy.
        clients[0].ask(go(1, 1, [5.0, 30.0])).unwrap();
        assert_eq!(host.turn(), []);
        assert_eq!(clients[0].advance(9), Ok(()));
        assert_eq!(clients[0].take_refused(), [(1, Refused::NotYours)]);
        assert_eq!(clients[0].take_refused(), []);
    }

    #[test]
    fn a_match_held_still_is_still_given_what_lets_it_go_on() {
        let (mut host, mut clients) = hosted(&[&[1], &[2]]);
        play(&mut host, &mut clients, 4);
        clients[0].ask(Action::Pause(true)).unwrap();
        play(&mut host, &mut clients, 10);
        assert_eq!(host.world().steps, 4);
        assert!(clients.iter().all(|c| c.schedule().paused()));
        // Only whoever runs the host sets the speed.
        clients[1].ask(Action::Speed(4.0)).unwrap();
        host.trust(2);
        clients[1].ask(Action::Speed(2.0)).unwrap();
        clients[1].ask(Action::Pause(false)).unwrap();
        play(&mut host, &mut clients, 6);
        assert_eq!(host.world().steps, 10);
        for c in &clients {
            assert_eq!(c.world().steps, 10);
            assert_eq!((c.schedule().paused(), c.schedule().speed()), (false, 2.0));
            assert_eq!(c.schedule().record(), host.schedule().record());
        }
    }

    #[test]
    fn the_speed_it_is_given_is_every_copy_s_from_its_next_turn() {
        let (mut host, mut clients) = hosted(&[&[1]]);
        host.speed(2.0);
        play(&mut host, &mut clients, 1);
        assert_eq!(host.schedule().speed(), 2.0);
        assert_eq!(clients[0].schedule().speed(), 2.0);
    }

    #[test]
    fn between_machines_a_pause_is_let_go_by_its_pauser_or_by_vote() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[3]]);
        host.multiplayer();
        play(&mut host, &mut clients, 2);
        let pausing = |host: &Host<Local>| -> Vec<Pausing> {
            let given = host.schedule().record().given.iter();
            let pausing = given.filter_map(|g| match g.action {
                Action::Pausing(p) => Some(p),
                _ => None,
            });
            pausing.collect()
        };
        // What pausing comes to is the host's to say.
        clients[0].ask(Action::Pausing(Pausing::VotedOff)).unwrap();
        clients[0].ask(Action::Pause(true)).unwrap();
        play(&mut host, &mut clients, 2);
        let needed = Pausing::Needed(Votes {
            votes: 0,
            needed: 2,
        });
        assert_eq!(pausing(&host), [Pausing::Paused { by: 1 }, needed]);
        assert!(clients.iter().all(|c| c.schedule().paused()));
        clients[1].ask(Action::Pause(false)).unwrap();
        clients[2].ask(Action::Pause(false)).unwrap();
        play(&mut host, &mut clients, 2);
        assert_eq!(pausing(&host)[4], Pausing::VotedOff);
        assert!(clients.iter().all(|c| !c.schedule().paused()));
        assert_eq!(host.world().steps, 4);
        // A pauser who goes lets the match go with them.
        clients[1].ask(Action::Pause(true)).unwrap();
        play(&mut host, &mut clients, 1);
        assert!(host.schedule().paused());
        clients[1].leave().unwrap();
        clients.remove(1);
        host.turn();
        play(&mut host, &mut clients, 1);
        assert!(!host.schedule().paused() && !clients[0].schedule().paused());
        assert_eq!(pausing(&host).len(), 7);
    }

    #[test]
    fn a_side_resigned_leaves_its_player_watching() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[3]]);
        host.multiplayer();
        play(&mut host, &mut clients, 2);
        // Only a side's own player resigns it.
        clients[0].ask(Action::Resign(2)).unwrap();
        clients[1].ask(Action::Resign(2)).unwrap();
        play(&mut host, &mut clients, 2);
        assert_eq!(asked(host.schedule().record()).len(), 1);
        assert!(clients.iter().all(|c| c.world().resigned(2)));
        let seat = |host: &Host<Local>, client| {
            let mut seats = host.status().seats.into_iter();
            seats.find(|s| s.client == client).unwrap().players
        };
        assert_eq!(seat(&host, 2), []);
        assert_eq!(clients[1].status().unwrap().seats[1].players, []);
        // Nor can they pause any more, or give orders.
        clients[1].ask(Action::Pause(true)).unwrap();
        clients[1].ask(go(2, 1, [5.0, 30.0])).unwrap();
        play(&mut host, &mut clients, 2);
        assert_eq!(asked(host.schedule().record()).len(), 1);
        assert!(!host.schedule().paused());
    }

    #[test]
    fn a_kick_vote_counts_only_while_its_voter_has_a_side() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[3]]);
        play(&mut host, &mut clients, 2);
        clients[1].kick(3, true).unwrap();
        clients[1].ask(Action::Resign(2)).unwrap();
        play(&mut host, &mut clients, 2);
        // With two sides left two votes are needed, and the first is gone.
        clients[0].kick(3, true).unwrap();
        play(&mut host, &mut clients, 2);
        assert_eq!(host.clients(), 3);
    }

    #[test]
    fn a_client_that_falls_behind_catches_up() {
        let (mut host, mut clients) = hosted(&[&[1], &[2]]);
        let (quick, slow) = clients.split_at_mut(1);
        quick[0].ask(go(1, 0, [30.0, 12.0])).unwrap();
        play(&mut host, quick, 45);
        assert_eq!(slow[0].world().steps, 0);
        // A part at a time, if that's all it's given time for.
        slow[0].advance(20).unwrap();
        assert_eq!(slow[0].world().steps, 20);
        slow[0].advance(usize::MAX).unwrap();
        assert_eq!(slow[0].world().hash(), host.world().hash());
        // What it asks for is carried out when the host hears it.
        slow[0].ask(go(2, 1, [5.0, 30.0])).unwrap();
        play(&mut host, &mut clients, 5);
        assert_eq!(asked(host.schedule().record())[1].step, 45);
        assert_eq!(clients[1].world().hash(), host.world().hash());
        assert_eq!(clients[1].diverged(), []);
    }

    #[test]
    fn a_client_is_kicked_out_once_more_than_half_those_with_players_vote_for_it() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[3], &[]]);
        play(&mut host, &mut clients, 2);
        let vote = |voter, vote, votes| KickVote {
            voter,
            target: 3,
            vote,
            votes,
            needed: 2,
        };
        // Nobody votes for kicking themselves, and anyone without a
        // player may vote, but their vote doesn't count.
        clients[3].kick(3, true).unwrap();
        clients[2].kick(3, true).unwrap();
        clients[0].kick(3, true).unwrap();
        clients[0].kick(3, true).unwrap();
        clients[0].kick(3, false).unwrap();
        play(&mut host, &mut clients, 1);
        for c in &mut clients {
            let votes = [vote(1, true, 1), vote(1, false, 0), vote(4, true, 0)];
            assert_eq!(c.take_kicking(), votes);
        }
        clients[0].kick(3, true).unwrap();
        clients[1].kick(3, true).unwrap();
        assert_eq!(host.turn(), [Event::Left(3)]);
        let kicked = Gone {
            kicked: true,
            ..gone(3, &[3])
        };
        // The one kicked out hears it, then nothing more.
        assert_eq!(clients[2].advance(usize::MAX), Err(crate::Lost));
        assert_eq!(clients[2].take_left(), std::slice::from_ref(&kicked));
        for i in [0, 1, 3] {
            clients[i].advance(usize::MAX).unwrap();
            assert_eq!(
                clients[i].take_kicking(),
                [vote(1, true, 1), vote(2, true, 2)]
            );
            assert_eq!(clients[i].take_left(), std::slice::from_ref(&kicked));
        }
        let status = host.status();
        assert!(status.seats.iter().all(|s| s.kicking.is_empty()));
        assert_eq!(status.kicks_needed, 2);
    }

    #[test]
    fn votes_cast_kick_out_once_those_leaving_bring_the_count_needed_down() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[3], &[4]]);
        clients[0].kick(4, true).unwrap();
        clients[1].kick(4, true).unwrap();
        // The third would make it, but leaves, taking its vote with it.
        clients[2].kick(4, true).unwrap();
        clients[2].leave().unwrap();
        // Two of the three left are then enough.
        assert_eq!(host.turn(), [Event::Left(3), Event::Left(4)]);
        clients[0].advance(usize::MAX).unwrap();
        let kicked: Vec<_> = clients[0].take_left().iter().map(|g| g.kicked).collect();
        assert_eq!(kicked, [false, true]);
    }

    #[test]
    fn a_client_chats_only_as_itself() {
        let chat = |from| Action::Chat {
            from,
            to: tgsim::Channel::All,
            words: "hi".into(),
        };
        assert!(allows(&[1], &chat(Some(1))));
        assert!(!allows(&[1], &chat(Some(2))));
        assert!(!allows(&[1], &chat(None)));
        // One that watches speaks as one watching.
        assert!(allows(&[], &chat(None)));
        let cheat = |player| Action::Order {
            player,
            command: tgsim::Command::Cheat(tgsim::Cheat::NoWait),
        };
        assert!(!allows(&[1], &cheat(1)), "no cheats from anyone");
        assert!(!allows(&[], &chat(Some(1))));
        let said = |words: String| Action::Chat {
            from: Some(1),
            to: tgsim::Channel::All,
            words,
        };
        assert!(allows(&[1], &said("a".repeat(tgsim::CHAT_LONGEST))));
        assert!(!allows(&[1], &said("a".repeat(tgsim::CHAT_LONGEST + 1))));
        assert!(!allows(&[1], &said("a\nb".into())));
    }

    #[test]
    fn whoever_runs_the_host_is_not_kicked_out() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[3]]);
        host.trust(1);
        clients[1].kick(1, true).unwrap();
        clients[2].kick(1, true).unwrap();
        play(&mut host, &mut clients, 1);
        assert_eq!(host.clients(), 3);
        assert_eq!(clients[0].take_kicking(), []);
    }

    #[test]
    fn a_copy_that_stops_matching_is_found_and_everyone_told() {
        let (mut host, mut clients) = hosted(&[&[1], &[2]]);
        play(&mut host, &mut clients, 12);
        // The second client's copy goes its own way.
        clients[1].schedule_mut().act(go(2, 1, [5.0, 30.0]));
        let mut events = Vec::new();
        for _ in 0..30 {
            events.extend(host.turn());
            for c in clients.iter_mut() {
                c.advance(usize::MAX).unwrap();
            }
        }
        assert_ne!(clients[1].world().hash(), host.world().hash());
        // Once, at the first hash that differed, a second in.
        let second = (1.0 / tgsim::TICK) as u64;
        let found = Event::Diverged {
            client: 2,
            step: second,
        };
        // It holds the match, which waits on it to be dropped.
        assert_eq!(events, [found, Event::Held(true)]);
        assert_eq!(host.world().steps, second);
        for c in &clients {
            assert_eq!(c.diverged(), [(2, second)]);
        }
        assert_eq!(clients[0].world().hash(), host.world().hash());
        let standing: Vec<_> = host.status().seats.iter().map(|s| s.standing).collect();
        assert_eq!(standing, [Standing::Ok, Standing::OutOfSync]);
    }

    /// Plays turns a second apart, the clients but `silent` keeping up,
    /// returning what they brought.
    fn wait_out(
        clock: &Clock,
        host: &mut Host<Local>,
        clients: &mut [Copy],
        silent: usize,
        seconds: u32,
    ) -> Vec<Event> {
        let mut events = Vec::new();
        for _ in 0..seconds {
            clock.pass(Duration::from_secs(1));
            events.extend(host.turn());
            for (i, c) in clients.iter_mut().enumerate() {
                if i != silent {
                    c.advance(usize::MAX).unwrap();
                }
            }
        }
        events
    }

    #[test]
    fn a_client_unheard_from_holds_the_match_until_it_is_heard_again() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2]]);
        play(&mut host, &mut clients, 5);
        // Two seconds from when it was last heard, the turn after it last
        // sent.
        assert_eq!(wait_out(&clock, &mut host, &mut clients, 1, 2), []);
        assert_eq!(
            wait_out(&clock, &mut host, &mut clients, 1, 1),
            [Event::Held(true)]
        );
        let ticks = host.world().steps;
        wait_out(&clock, &mut host, &mut clients, 1, 3);
        // Everyone stops at the same tick, and hears why.
        assert_eq!(host.world().steps, ticks);
        let status = clients[0].status().unwrap().clone();
        assert!(status.held);
        assert_eq!(status.seats[1].standing, Standing::Disconnected);
        assert_eq!(clients[0].world().steps, ticks);
        // Heard from again, it plays what it missed and the match goes on.
        clients[1].advance(usize::MAX).unwrap();
        assert_eq!(clients[1].world().steps, ticks);
        assert_eq!(host.turn(), [Event::Held(false)]);
        assert_eq!(host.world().steps, ticks + 1);
        play(&mut host, &mut clients, 1);
        assert!(!clients[0].status().unwrap().held);
    }

    #[test]
    fn those_holding_the_match_are_dropped_once_enough_vote_and_their_time_is_up() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2], &[]]);
        play(&mut host, &mut clients, 5);
        // The watcher goes quiet.
        wait_out(&clock, &mut host, &mut clients, 2, 3);
        assert!(host.held());
        // Two of the three, those still heard from, are enough.
        clients[0].vote(true).unwrap();
        clients[1].vote(true).unwrap();
        wait_out(&clock, &mut host, &mut clients, 2, 12);
        let status = clients[0].status().unwrap().clone();
        assert_eq!((status.votes, status.needed), (2, 2));
        assert_eq!(status.countdown, Some(2));
        assert_eq!(wait_out(&clock, &mut host, &mut clients, 2, 1), []);
        assert_eq!(host.clients(), 3);
        let events = wait_out(&clock, &mut host, &mut clients, 2, 2);
        assert_eq!(events, [Event::Left(3), Event::Held(false)]);
        assert_eq!(host.clients(), 2);
        assert_eq!(clients[0].take_left(), [gone(3, &[])]);
        // The votes go with the drop.
        let status = clients[0].status().unwrap();
        assert_eq!(status.votes, 0);
        let ticks = host.world().steps;
        wait_out(&clock, &mut host, &mut clients, 2, 1);
        assert_eq!(host.world().steps, ticks + 1);
    }

    /// Each client's standing, as the host has it.
    fn standings(host: &Host<Local>) -> Vec<Standing> {
        host.status().seats.iter().map(|s| s.standing).collect()
    }

    #[test]
    fn a_client_short_of_time_holds_the_match_until_it_no_longer_is() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2]]);
        play(&mut host, &mut clients, 5);
        clients[1].short_of_time(true);
        clients[1].advance(usize::MAX).unwrap();
        assert_eq!(host.turn(), [Event::Held(true)]);
        assert_eq!(standings(&host), [Standing::Ok, Standing::LowCpu]);
        let ticks = host.world().steps;
        play(&mut host, &mut clients, 3);
        assert_eq!(host.world().steps, ticks);
        clients[1].short_of_time(false);
        clients[1].advance(usize::MAX).unwrap();
        assert_eq!(host.turn(), [Event::Held(false)]);
        assert_eq!(host.world().steps, ticks + 1);
    }

    #[test]
    fn the_hosts_own_client_short_of_time_holds_the_match_but_is_never_dropped() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2]]);
        host.trust(1);
        play(&mut host, &mut clients, 5);
        clients[0].short_of_time(true);
        for c in &mut clients {
            c.vote(true).unwrap();
            c.advance(usize::MAX).unwrap();
        }
        assert_eq!(host.turn(), [Event::Held(true)]);
        for _ in 0..20 {
            clock.pass(Duration::from_secs(1));
            play(&mut host, &mut clients, 1);
        }
        let status = host.status();
        assert_eq!((host.clients(), status.held, status.votes), (2, true, 2));
        assert_eq!(standings(&host), [Standing::LowCpu, Standing::Ok]);
    }

    #[test]
    fn a_client_long_in_getting_what_it_is_sent_holds_the_match_until_it_has() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2]]);
        play(&mut host, &mut clients, 5);
        host.turn();
        clients[0].advance(usize::MAX).unwrap();
        // The second goes on saying it's there, but that it's had no more.
        let had = clients[1].received();
        let progress = Progress {
            ticks: 5,
            bundles: Some(had),
            short: false,
        };
        let mut events = Vec::new();
        for _ in 0..25 {
            clock.pass(Duration::from_millis(100));
            let told = encode(&ToHost::Played(progress));
            clients[1].link().send(told).unwrap();
            events.extend(host.turn());
            clients[0].advance(usize::MAX).unwrap();
        }
        assert_eq!(events, [Event::Held(true)]);
        assert_eq!(standings(&host), [Standing::Ok, Standing::LowBandwidth]);
        // It has it all at last.
        clients[1].advance(usize::MAX).unwrap();
        assert_eq!(host.turn(), [Event::Held(false)]);
        assert_eq!(standings(&host), [Standing::Ok, Standing::Ok]);
    }

    #[test]
    fn a_client_with_no_room_for_more_is_not_taken_for_a_slow_link() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2]]);
        play(&mut host, &mut clients, 5);
        // The second is given far more than it takes in at once, over
        // longer than a link may take.
        for _ in 0..600 {
            clock.pass(Duration::from_millis(10));
            host.turn();
            clients[0].advance(usize::MAX).unwrap();
            // Its link says it's there.
            clients[1]
                .link()
                .send(encode(&ToHost::Vote(false)))
                .unwrap();
        }
        clients[1].advance(1).unwrap();
        host.turn();
        assert_eq!(standings(&host), [Standing::Ok, Standing::Ok]);
        assert!(!host.held());
    }

    #[test]
    fn a_client_or_host_busy_for_a_while_is_not_taken_for_a_slow_link() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2]]);
        play(&mut host, &mut clients, 5);
        // Neither machine does anything for longer than a link may take.
        clock.pass(UNACKNOWLEDGED + Duration::from_secs(1));
        play(&mut host, &mut clients, 1);
        assert!(!host.held());
        // Then a client doesn't, while its link says it's there.
        for _ in 0..19 {
            clock.pass(Duration::from_millis(100));
            host.turn();
            clients[0].advance(usize::MAX).unwrap();
        }
        clients[1].advance(usize::MAX).unwrap();
        clock.pass(Duration::from_millis(100));
        assert_eq!(host.turn(), []);
        assert_eq!(standings(&host), [Standing::Ok, Standing::Ok]);
    }

    #[test]
    fn those_holding_the_match_stay_without_enough_votes() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2], &[]]);
        play(&mut host, &mut clients, 5);
        clients[0].vote(true).unwrap();
        // What one votes before it's lost doesn't count once it is.
        clients[2].vote(true).unwrap();
        wait_out(&clock, &mut host, &mut clients, 2, 30);
        assert!(host.held());
        assert_eq!(host.clients(), 3);
        let status = host.status();
        assert_eq!(
            (status.votes, status.needed, status.countdown),
            (1, 2, Some(0))
        );
    }

    #[test]
    fn what_is_asked_while_the_match_is_held_waits_for_it_to_go_on() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2]]);
        play(&mut host, &mut clients, 5);
        wait_out(&clock, &mut host, &mut clients, 1, 3);
        assert!(host.held());
        let (first, then) = (go(1, 0, [5.0, 5.0]), go(1, 0, [6.0, 6.0]));
        clients[0].ask(first.clone()).unwrap();
        wait_out(&clock, &mut host, &mut clients, 1, 1);
        assert!(asked(host.schedule().record()).is_empty());
        // Not dealt with until it's carried out.
        assert_eq!(clients[0].answered(), 0);
        clients[1].advance(usize::MAX).unwrap();
        clients[0].ask(then.clone()).unwrap();
        host.turn();
        let given: Vec<_> = (asked(host.schedule().record()).into_iter())
            .map(|g| g.action)
            .collect();
        assert_eq!(given, [first, then]);
        clients[0].advance(usize::MAX).unwrap();
        assert_eq!(clients[0].answered(), 2);
    }

    #[test]
    fn a_person_renames_themselves_unlike_anyone_else_once_the_match_goes_on() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2], &[]]);
        play(&mut host, &mut clients, 5);
        let rename = |name: &str| Action::Rename {
            players: Vec::new(),
            was: String::new(),
            name: name.into(),
        };
        // Who they are is the host's to fill in, and a name taken is
        // numbered.
        clients[0].ask(rename(" Player 2 ")).unwrap();
        play(&mut host, &mut clients, 1);
        let renamed = |players: Vec<u32>, was: &str, name: &str| Action::Rename {
            players,
            was: was.into(),
            name: name.into(),
        };
        let given = |host: &Host<Local>| -> Vec<Action> {
            (asked(host.schedule().record()).into_iter())
                .map(|g| g.action)
                .filter(|a| matches!(a, Action::Rename { .. }))
                .collect()
        };
        let first = renamed(vec![1], "Player 1", "Player 2 (1)");
        assert_eq!(given(&host), std::slice::from_ref(&first));
        // The side keeps the name it took; the person goes by the new one.
        let world = clients[0].world();
        assert_eq!(
            world.sides.names.get(&1).map(String::as_str),
            Some("Player 1")
        );
        assert_eq!(
            world.sides.people.get(&1).map(String::as_str),
            Some("Player 2 (1)")
        );
        assert_eq!(host.status().seats[0].name, "Player 2 (1)");
        // What isn't a name, or changes nothing, is dropped; someone
        // watching renames too, with no side to it.
        clients[0].ask(rename("  ")).unwrap();
        clients[0].ask(rename("Player 2 (1)")).unwrap();
        clients[2].ask(rename("Eve")).unwrap();
        play(&mut host, &mut clients, 1);
        let eve = renamed(vec![], "Player 3", "Eve");
        assert_eq!(given(&host), [first.clone(), eve.clone()]);
        // While the match is held it waits, and the name stays till then.
        wait_out(&clock, &mut host, &mut clients, 1, 3);
        assert!(host.held());
        clients[0].ask(rename("Ann")).unwrap();
        wait_out(&clock, &mut host, &mut clients, 1, 1);
        assert_eq!(given(&host).len(), 2);
        assert_eq!(host.status().seats[0].name, "Player 2 (1)");
        clients[1].advance(usize::MAX).unwrap();
        host.turn();
        let ann = renamed(vec![1], "Player 2 (1)", "Ann");
        assert_eq!(given(&host), [first, eve, ann]);
        assert_eq!(host.status().seats[0].name, "Ann");
    }

    #[test]
    fn what_piles_up_while_held_is_capped_and_let_go_in_steps_a_link_takes() {
        let clock = Clock::stopped();
        let mut host = Host::new(setup(), fresh());
        host.clock(clock.clone());
        let mut joined = |players: Vec<u32>| {
            let (ours, mut theirs) = pair();
            host.admit(ours, players, "Bob").unwrap();
            welcome(&mut theirs).unwrap().unwrap();
            theirs
        };
        let (mut flooding, mut quiet) = (joined(vec![1]), joined(vec![2]));
        let send = |link: &mut Local, message: &ToHost| link.send(encode(message)).unwrap();
        send(&mut quiet, &ToHost::Ready);
        host.turn();
        clock.pass(UNHEARD);
        let order = Action::Order {
            player: 1,
            command: Command::Commission {
                building: 0,
                template: "a".repeat(LONGEST_HEARD - 64).as_str().into(),
            },
        };
        for _ in 0..40 {
            for _ in 0..HEARD_A_TURN {
                send(&mut flooding, &ToHost::Ask(order.clone()));
            }
            host.turn();
        }
        assert!(host.held());
        for link in [&mut quiet, &mut flooding] {
            let progress = Progress {
                ticks: u64::MAX,
                bundles: Some(u64::MAX),
                short: false,
            };
            send(link, &ToHost::Played(progress));
        }
        host.turn();
        assert!(!host.held());
        let (mut longest, mut steps, mut orders) = (0, 0, 0);
        while let Ok(Some(message)) = flooding.receive() {
            if let Some(ToClient::Step(bundle)) = decode(&message) {
                longest = longest.max(message.len());
                steps += 1;
                orders += bundle.actions.iter().filter(|a| **a == order).count();
            }
        }
        assert!(longest <= STEP_LONGEST + LONGEST_HEARD);
        assert!(orders > 0 && orders <= HELD_LONGEST / (LONGEST_HEARD - 64));
        assert!(steps > 1);
    }

    #[test]
    fn what_someone_asks_while_the_match_is_held_goes_with_them() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2], &[3]]);
        play(&mut host, &mut clients, 2);
        wait_out(&clock, &mut host, &mut clients, 2, 3);
        assert!(host.held());
        let order = go(2, 1, [20.0, 20.0]);
        clients[1].ask(order.clone()).unwrap();
        host.turn();
        clients[1].leave().unwrap();
        host.turn();
        clients.remove(1);
        clients[1].advance(usize::MAX).unwrap();
        host.turn();
        assert!(!host.held());
        let given = host.schedule().record().given.iter();
        assert!(
            given
                .clone()
                .any(|g| matches!(g.action, Action::TakeOver { player: 2, .. }))
        );
        assert!(!given.into_iter().any(|g| g.action == order));
    }

    #[test]
    fn what_is_said_for_everyone_is_passed_on_at_once_held_or_not() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2], &[]]);
        play(&mut host, &mut clients, 5);
        wait_out(&clock, &mut host, &mut clients, 1, 3);
        assert!(host.held());
        clients[0].say("wait for me".into()).unwrap();
        clients[2].say("hi".into()).unwrap();
        // Too long, or nothing at all, isn't passed on.
        clients[0].say("a".repeat(tgsim::CHAT_LONGEST + 1)).unwrap();
        clients[0].say(" ".into()).unwrap();
        host.turn();
        clients[0].advance(usize::MAX).unwrap();
        let said = |from, name: &str, words: &str| Said {
            from,
            name: name.into(),
            words: words.into(),
            to: Hearers::All,
        };
        assert_eq!(
            clients[0].take_said(),
            [
                said(Some(1), "Player 1", "wait for me"),
                said(None, "Player 3", "hi")
            ]
        );
        // Nor is any of it in a step.
        assert!(asked(host.schedule().record()).is_empty());
    }

    #[test]
    fn a_client_unheard_from_by_the_host_finds_it_lost() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1]]);
        play(&mut host, &mut clients, 2);
        let almost = crate::client::UNHEARD - Duration::from_millis(100);
        clock.pass(almost);
        assert_eq!(clients[0].advance(usize::MAX), Ok(()));
        // A host with nothing to say still says so.
        host.turn();
        clock.pass(almost);
        assert_eq!(clients[0].advance(usize::MAX), Ok(()));
        clock.pass(crate::client::UNHEARD);
        assert_eq!(clients[0].advance(usize::MAX), Err(crate::Lost));
    }

    #[test]
    fn a_client_waits_out_a_host_silent_through_a_slow_tick() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2]]);
        play(&mut host, &mut clients, 2);
        // The host says nothing while it plays a slow tick, and its own
        // copy then plays that tick as slowly before the host turns again,
        // while the clients keep looking for what it says: all told, a
        // little less than a client waits.
        let slice = (crate::client::UNHEARD - Duration::from_millis(500)) / 10;
        for _ in 0..3 {
            host.turn();
            for _ in 0..10 {
                for client in &mut clients {
                    assert_eq!(client.advance(usize::MAX), Ok(()));
                }
                clock.pass(slice);
            }
        }
        assert_eq!(clients[0].world().steps, host.world().steps);
        // A host that never turns again is gone, once it's gone unheard
        // for that long since it last turned.
        let since = slice * 10;
        clock.pass(crate::client::UNHEARD - since - Duration::from_millis(100));
        assert_eq!(clients[0].advance(usize::MAX), Ok(()));
        clock.pass(Duration::from_millis(100));
        assert_eq!(clients[0].advance(usize::MAX), Err(crate::Lost));
    }

    /// A link on which, once, time passes after the last of what's come
    /// has been taken and before the client plays it: as long as playing
    /// it would take.
    struct Slow {
        link: Local,
        clock: Clock,
        passing: Option<Duration>,
    }

    impl Link for Slow {
        fn send(&mut self, message: Vec<u8>) -> Result<(), crate::Lost> {
            self.link.send(message)
        }

        fn receive(&mut self) -> Result<Option<Vec<u8>>, crate::Lost> {
            let received = self.link.receive();
            if let Ok(None) = received
                && let Some(time) = self.passing.take()
            {
                self.clock.pass(time);
            }
            received
        }
    }

    #[test]
    fn a_client_slow_to_play_a_step_does_not_find_its_host_lost() {
        let clock = Clock::stopped();
        let mut host = Host::new(setup(), fresh());
        host.clock(clock.clone());
        let (ours, mut theirs) = pair();
        host.admit(ours, vec![1], "Player 1").unwrap();
        welcome(&mut theirs).unwrap().unwrap();
        let link = Slow {
            link: theirs,
            clock: clock.clone(),
            passing: None,
        };
        let mut client = Client::new(link);
        client.clock(clock.clone());
        let mut world = fresh();
        host.turn();
        assert_eq!(client.advance(&mut world, usize::MAX), Ok(()));
        // The host, here, says nothing more until the client has played
        // what it said, which takes longer than the host may go unheard.
        host.turn();
        let unheard = crate::client::UNHEARD;
        client.link().passing = Some(unheard + Duration::from_secs(5));
        assert_eq!(client.advance(&mut world, usize::MAX), Ok(()));
        assert_eq!(world.steps, 2);
        // Gone for that long once the client has played, it's lost.
        clock.pass(unheard);
        assert_eq!(client.advance(&mut world, usize::MAX), Err(crate::Lost));
    }

    /// A link kept alive by a thread of its own, which goes on hearing the
    /// other end for as long as `kept` says that end's program is there.
    struct Kept {
        link: Local,
        kept: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl Link for Kept {
        fn send(&mut self, message: Vec<u8>) -> Result<(), crate::Lost> {
            self.link.send(message)
        }

        fn receive(&mut self) -> Result<Option<Vec<u8>>, crate::Lost> {
            self.link.receive()
        }

        fn silent(&self) -> Option<Duration> {
            let kept = self.kept.load(std::sync::atomic::Ordering::Relaxed);
            Some(if kept { Duration::ZERO } else { Duration::MAX })
        }
    }

    /// Both ends of a link kept alive for as long as the flag each comes
    /// with is set, which says the program at the other end is there.
    fn kept_pair() -> ((Kept, Arc<AtomicBool>), (Kept, Arc<AtomicBool>)) {
        let (a, b) = pair();
        let kept = |link| {
            let there = Arc::new(AtomicBool::new(true));
            let kept = there.clone();
            (Kept { link, kept }, there)
        };
        (kept(a), kept(b))
    }

    #[test]
    fn a_client_waits_out_a_host_stalled_for_seconds_while_its_link_hears_it() {
        let clock = Clock::stopped();
        let mut host = Host::new(setup(), fresh());
        host.clock(clock.clone());
        let ((ours, _), (mut theirs, host_there)) = kept_pair();
        host.admit(ours, vec![1], "Player 1").unwrap();
        welcome(&mut theirs).unwrap().unwrap();
        let mut client = Client::new(theirs);
        client.clock(clock.clone());
        let mut world = fresh();
        host.turn();
        assert_eq!(client.advance(&mut world, usize::MAX), Ok(()));
        // The host's game stalls, a long frame saying nothing, while its
        // link goes on being heard.
        for _ in 0..10 {
            clock.pass(Duration::from_secs(1));
            assert_eq!(client.advance(&mut world, usize::MAX), Ok(()));
        }
        assert!(!client.host_lost());
        host.turn();
        assert_eq!(client.advance(&mut world, usize::MAX), Ok(()));
        assert_eq!(world.steps, host.world().steps);
        // Once neither the game nor its link is heard, the host is lost.
        host_there.store(false, Ordering::Relaxed);
        clock.pass(crate::client::UNHEARD);
        assert_eq!(client.advance(&mut world, usize::MAX), Err(crate::Lost));
    }

    #[test]
    fn a_client_stalled_for_seconds_holds_nothing_while_its_link_is_heard() {
        let clock = Clock::stopped();
        let mut host = Host::new(setup(), fresh());
        host.clock(clock.clone());
        let ((ours, client_there), (mut theirs, _)) = kept_pair();
        host.admit(ours, vec![1], "Player 1").unwrap();
        welcome(&mut theirs).unwrap().unwrap();
        let mut client = Client::new(theirs);
        client.clock(clock.clone());
        let mut world = fresh();
        host.turn();
        assert_eq!(client.advance(&mut world, usize::MAX), Ok(()));
        for _ in 0..10 {
            clock.pass(Duration::from_secs(1));
            assert_eq!(host.turn(), []);
        }
        // Unheard by its link too, it holds the match.
        client_there.store(false, Ordering::Relaxed);
        clock.pass(Duration::from_secs(1));
        assert_eq!(host.turn(), [Event::Held(true)]);
    }

    #[test]
    fn clients_are_let_in_before_the_match_begins_to_players_it_has() {
        let (mut host, _clients) = hosted(&[&[1]]);
        let mut admit = |players: &[u32]| {
            let (ours, theirs) = pair();
            drop(theirs);
            host.admit(ours, players.to_vec(), "Bob")
        };
        assert_eq!(admit(&[1]), Err(Refusal::Taken(1)));
        assert_eq!(admit(&[2, 7]), Err(Refusal::NoPlayer(7)));
        // Nor is an independent player anyone's to play.
        host.world.sides.players.push(player(5, true, false));
        let mut admit = |players: &[u32]| host.admit(pair().0, players.to_vec(), "Bob");
        assert_eq!(admit(&[5]), Err(Refusal::NoPlayer(5)));
        let mut admit = |players: &[u32]| {
            let (ours, theirs) = pair();
            drop(theirs);
            host.admit(ours, players.to_vec(), "Bob")
        };
        // Its other end having gone already.
        assert_eq!(admit(&[2]), Err(Refusal::Lost));
        let (ours, _theirs) = pair();
        assert_eq!(host.admit(ours, vec![2], "Bob"), Ok(2));
        host.turn();
        let mut admit = |players: &[u32]| host.admit(pair().0, players.to_vec(), "Bob");
        assert_eq!(admit(&[]), Err(Refusal::Begun));
    }

    #[test]
    fn a_host_hears_which_clients_are_ready_before_the_match_begins() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[]]);
        assert!(host.waiting());
        clients[1].ready().unwrap();
        clients[1].ready().unwrap();
        clients[0].ready().unwrap();
        assert_eq!(host.wait(), []);
        assert!(host.waiting());
        // One that goes isn't waited on, unless it's one of those wanted.
        drop(clients.remove(2));
        assert_eq!(host.wait(), [Event::Left(3)]);
        assert!(!host.waiting());
        host.want(3);
        assert!(host.waiting());
        let (ours, mut theirs) = pair();
        assert_eq!(host.admit(ours, vec![], "Bob"), Ok(4));
        welcome(&mut theirs).unwrap();
        let mut fourth = Client::new(theirs);
        assert!(host.waiting());
        fourth.ready().unwrap();
        host.wait();
        assert!(!host.waiting());
        // With those it wants, it lets in no more.
        let (ours, mut late) = pair();
        assert_eq!(host.admit(ours, vec![], "Bob"), Err(Refusal::Full));
        assert_eq!(welcome(&mut late), Err(NotJoined::Refused(Refusal::Full)));
        assert_eq!((host.clients(), host.world().steps), (3, 0));
        // Nor is a match under way held up by hearing it.
        clients[0].ready().unwrap();
        play(&mut host, &mut clients, 2);
        assert_eq!(clients[1].world().steps, 2);
    }

    #[test]
    fn one_failing_to_set_up_fails_the_match_once_everyone_has_said() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[]]);
        clients[0].ready().unwrap();
        clients[1].fail().unwrap();
        host.wait();
        // Not until the last has said how it went.
        assert!(host.waiting() && !host.failed());
        clients[2].ready().unwrap();
        host.wait();
        assert!(host.waiting() && host.failed());
        // Should the one that failed go, it begins without it.
        drop(clients.remove(1));
        host.wait();
        assert!(!host.waiting() && !host.failed());
    }

    #[test]
    fn while_copies_are_set_up_the_match_is_held_and_dropped_from_as_in_play() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2], &[]]);
        host.want(3);
        clients[0].ready().unwrap();
        clients[1].ready().unwrap();
        // The watcher's copy is still being set up when it goes quiet.
        let wait_out = |host: &mut Host<Local>, clients: &mut [Copy], seconds| {
            let mut events = Vec::new();
            for _ in 0..seconds {
                clock.pass(Duration::from_secs(1));
                events.extend(host.wait());
                for c in &mut clients[..2] {
                    c.wait().unwrap();
                }
            }
            events
        };
        // One yet to say anything since it was let in is still starting
        // up, and holds nothing.
        assert_eq!(wait_out(&mut host, &mut clients, 3), []);
        clients[2].wait().unwrap();
        assert_eq!(wait_out(&mut host, &mut clients, 3), [Event::Held(true)]);
        let status = clients[0].status().unwrap().clone();
        assert!(status.held);
        assert_eq!(status.seats[2].standing, Standing::Disconnected);
        clients[1].say("hurry up".into()).unwrap();
        clients[0].vote(true).unwrap();
        clients[1].vote(true).unwrap();
        let events = wait_out(&mut host, &mut clients, 15);
        assert_eq!(events, [Event::Left(3), Event::Held(false)]);
        assert_eq!(clients[0].take_left(), [gone(3, &[])]);
        let said: Vec<_> = clients[0]
            .take_said()
            .into_iter()
            .map(|s| s.words)
            .collect();
        assert_eq!(said, ["hurry up"]);
        // It has had all it wanted, so begins without the one gone, and
        // takes nobody in its place.
        assert!(!host.waiting());
        let (ours, _theirs) = pair();
        assert_eq!(host.admit(ours, vec![], "Bob"), Err(Refusal::Full));
        assert_eq!(host.world().steps, 0);
    }

    #[test]
    fn a_client_is_told_when_what_it_asked_is_dealt_with() {
        let (mut host, mut clients) = hosted(&[&[1], &[2]]);
        // Dropped, before the match begins.
        clients[0].ask(Action::Pause(true)).unwrap();
        assert_eq!((clients[0].asked(), clients[0].answered()), (1, 0));
        assert_eq!(host.wait(), []);
        clients[0].advance(usize::MAX).unwrap();
        assert_eq!(clients[0].answered(), 1);
        assert!(!clients[0].schedule().paused());
        // Carried out or not, and only once its copy has done it.
        host.trust(2);
        clients[0].ask(Action::Win(1)).unwrap();
        clients[0].ask(Action::Speed(4.0)).unwrap();
        clients[1].ask(Action::Speed(2.0)).unwrap();
        host.turn();
        let Copy { client, world } = &mut clients[0];
        client.play(world, 0).unwrap();
        assert_eq!((client.answered(), client.schedule().speed()), (1, 1.0));
        client.play(world, 1).unwrap();
        assert_eq!((client.answered(), client.schedule().speed()), (3, 2.0));
        clients[1].advance(usize::MAX).unwrap();
        assert_eq!((clients[1].asked(), clients[1].answered()), (1, 1));
    }

    #[test]
    fn a_client_keeping_time_itself_plays_only_the_ticks_it_asks_for() {
        let (mut host, mut clients) = hosted(&[&[1], &[2]]);
        host.turn();
        host.turn();
        clients[0].ask(Action::Pause(true)).unwrap();
        host.turn();
        let Copy { client, world } = &mut clients[1];
        assert_eq!(client.behind(), 2);
        // Up to the tick after those asked for, and no further.
        client.play(world, 1).unwrap();
        assert_eq!((world.steps, client.behind()), (1, 1));
        assert!(!client.schedule().paused());
        client.play(world, 0).unwrap();
        assert_eq!(world.steps, 1);
        client.play(world, 5).unwrap();
        assert_eq!((world.steps, client.behind()), (2, 0));
        // What comes after the last tick needs none.
        assert!(client.schedule().paused());
        assert_eq!(world.hash(), host.world().hash());
        // The host is only found gone once all it sent is played.
        clients[0].ask(Action::Pause(false)).unwrap();
        host.turn();
        drop(host);
        let Copy { client, world } = &mut clients[1];
        assert_eq!(client.play(world, 0), Ok(()));
        assert_eq!(client.play(world, 1), Err(crate::Lost));
        assert_eq!(world.steps, 3);
    }

    #[test]
    fn a_client_that_goes_or_sends_nonsense_leaves_and_the_match_goes_on() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[]]);
        play(&mut host, &mut clients, 3);
        let gone = clients.remove(1);
        drop(gone);
        clients[1].link().send(vec![250, 1]).unwrap();
        assert_eq!(host.turn(), [Event::Left(2), Event::Left(3)]);
        // The one that sent nonsense is cut off.
        assert_eq!(clients[1].advance(usize::MAX), Err(crate::Lost));
        clients[0].ask(go(1, 0, [30.0, 12.0])).unwrap();
        play(&mut host, &mut clients[..1], 10);
        assert_eq!(host.world().steps, 14);
        assert_eq!(clients[0].world().hash(), host.world().hash());
        // And a client whose host has gone finds out.
        drop(host);
        assert_eq!(clients[0].advance(usize::MAX), Err(crate::Lost));
        assert_eq!(clients[0].ask(Action::Pause(true)), Err(crate::Lost));
    }

    #[test]
    fn clients_are_told_who_leaves_and_when_the_match_ends() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[]]);
        play(&mut host, &mut clients, 2);
        // One says it's going, another just goes.
        clients[1].leave().unwrap();
        drop(clients.remove(2));
        assert_eq!(host.turn(), [Event::Left(2), Event::Left(3)]);
        assert_eq!(clients[1].advance(usize::MAX), Err(crate::Lost));
        clients.remove(1);
        let left = [gone(2, &[2]), gone(3, &[])];
        // In step with what the host played before it heard.
        let Copy { client, world } = &mut clients[0];
        client.play(world, 0).unwrap();
        assert_eq!(client.take_left(), []);
        client.play(world, 1).unwrap();
        assert_eq!((world.steps, client.take_left()), (3, left.to_vec()));
        assert!(!client.ended());
        host.trust(1);
        clients[0].ask(Action::Win(1)).unwrap();
        play(&mut host, &mut clients, 1);
        assert!(host.world().over);
        let (_, record) = host.finish();
        assert_eq!(clients[0].advance(usize::MAX), Err(crate::Lost));
        assert!(clients[0].ended());
        assert_eq!(clients[0].world().steps, record.steps);
    }

    #[test]
    fn a_host_leaving_a_match_still_played_is_heard_to_leave_on_purpose() {
        // The first is whoever runs the host.
        let (mut host, mut clients) = hosted(&[&[1], &[2]]);
        host.trust(1);
        play(&mut host, &mut clients, 2);
        host.end();
        let theirs = &mut clients[1];
        assert_eq!(theirs.advance(usize::MAX), Err(crate::Lost));
        assert!(!theirs.ended());
        // Whoever takes over says the old host quit, once it has.
        assert!(theirs.client.host_left() && theirs.client.host_lost());
        assert_eq!(theirs.take_left(), []);
    }

    #[test]
    fn a_host_closing_the_match_ends_it_for_everyone_saying_so_once_it_is_over() {
        for over in [false, true] {
            let (mut host, mut clients) = hosted(&[&[1], &[2], &[]]);
            host.trust(1);
            if over {
                clients[0].ask(Action::Win(1)).unwrap();
            }
            play(&mut host, &mut clients, 1);
            // One that went first isn't handed back.
            drop(clients.remove(2));
            host.turn();
            let back: Vec<u32> = host.close().into_iter().map(|(id, _)| id).collect();
            assert_eq!(back, [1, 2]);
            for theirs in &mut clients {
                assert_eq!(theirs.advance(usize::MAX), Err(crate::Lost));
                assert!(theirs.ended() && !theirs.client.host_lost());
                assert_eq!(theirs.client.ended_saying(), over);
                // Nobody quits.
                assert_eq!(theirs.take_left(), [gone(3, &[])]);
            }
        }
    }

    #[test]
    fn a_client_is_heard_only_so_much_a_turn() {
        let (mut host, mut clients) = hosted(&[&[1], &[2]]);
        for _ in 0..HEARD_A_TURN + 5 {
            clients[0].ask(Action::Pause(false)).unwrap();
        }
        assert_eq!(host.turn(), []);
        assert_eq!(asked(host.schedule().record()).len(), HEARD_A_TURN);
        // The rest the turn after.
        assert_eq!(host.turn(), []);
        assert_eq!(asked(host.schedule().record()).len(), HEARD_A_TURN + 5);
        // But for one it trusts, which is heard out.
        host.trust(1);
        for _ in 0..HEARD_A_TURN + 5 {
            clients[0].ask(Action::Pause(false)).unwrap();
        }
        assert_eq!(host.turn(), []);
        assert_eq!(asked(host.schedule().record()).len(), 2 * HEARD_A_TURN + 10);
        // And a message too long to be anything it has to say, not at all.
        clients[1].link().send(vec![0; LONGEST_HEARD + 1]).unwrap();
        assert_eq!(host.turn(), [Event::Left(2)]);
    }

    #[test]
    fn a_trusted_client_is_let_do_anything() {
        let (mut host, mut clients) = hosted(&[&[], &[2]]);
        host.trust(1);
        clients[0].ask(go(2, 1, [5.0, 30.0])).unwrap();
        clients[0].ask(Action::Lose(1)).unwrap();
        clients[0].ask(Action::Pause(true)).unwrap();
        clients[1].ask(Action::Lose(1)).unwrap();
        play(&mut host, &mut clients, 1);
        assert_eq!(asked(host.schedule().record()).len(), 3);
    }

    #[test]
    fn a_host_that_keeps_time_itself_says_when_a_tick_is_played() {
        let (mut host, mut clients) = hosted(&[&[1]]);
        clients[0].ask(go(1, 0, [30.0, 12.0])).unwrap();
        clients[0].ask(Action::Pause(true)).unwrap();
        // What's asked is carried out without a tick going by.
        assert_eq!(host.relay(), []);
        clients[0].advance(usize::MAX).unwrap();
        assert_eq!(clients[0].world().steps, 0);
        assert_eq!(asked(clients[0].schedule().record()).len(), 2);
        assert!(clients[0].schedule().paused());
        // And a tick is played though the match is held still.
        assert_eq!(host.tick(), []);
        clients[0].advance(usize::MAX).unwrap();
        assert_eq!((host.world().steps, clients[0].world().steps), (1, 1));
        assert_eq!(clients[0].world().hash(), host.world().hash());
    }

    #[test]
    fn clients_that_ask_to_join_are_let_in_or_told_why_not() {
        let mut host = Host::new(setup(), fresh());
        let mut ends = Vec::new();
        for _ in 0..4 {
            let (ours, theirs) = pair();
            host.greet(ours);
            ends.push(theirs);
        }
        // Nothing until they ask.
        assert_eq!(host.seat(), []);
        // A player asked for twice is asked for once.
        crate::join(&mut ends[0], vec![1, 1], "Bob".into(), Install::default()).unwrap();
        crate::join(&mut ends[1], vec![1, 2], "Bob".into(), Install::default()).unwrap();
        let older = Join {
            protocol: PROTOCOL + 1,
            players: vec![2],
            name: "Bob".into(),
            password: String::new(),
            install: Install::default(),
            follow: None,
        };
        ends[2].send(encode(&older)).unwrap();
        let taken = Refusal::Taken(1);
        let spoken = Refusal::Protocol(PROTOCOL);
        assert_eq!(host.seat(), [Ok(1), Err(taken), Err(spoken)]);
        let welcomed = welcome(&mut ends[0]).unwrap().unwrap();
        assert_eq!((welcomed.client, welcomed.players), (1, vec![1]));
        assert_eq!(welcome(&mut ends[1]), Err(NotJoined::Refused(taken)));
        assert_eq!(welcome(&mut ends[2]), Err(NotJoined::Refused(spoken)));
        // One that hasn't asked by the time the match begins is too late.
        assert_eq!(welcome(&mut ends[3]), Ok(None));
        host.turn();
        assert_eq!(host.seat(), [Err(Refusal::Begun)]);
        let begun = NotJoined::Refused(Refusal::Begun);
        assert_eq!(welcome(&mut ends[3]), Err(begun));
        // As is one that comes after.
        let (ours, mut late) = pair();
        host.greet(ours);
        crate::join(&mut late, Vec::new(), "Bob".into(), Install::default()).unwrap();
        assert_eq!(host.seat(), [Err(Refusal::Begun)]);
        assert_eq!(welcome(&mut late), Err(begun));
    }

    #[test]
    fn clients_whose_install_differs_from_the_hosts_are_told_how() {
        let own = Install {
            version: "1.0.5.0".into(),
            data: 7,
            ..Install::default()
        };
        let mut host = Host::new(setup(), fresh());
        host.installed(own.clone());
        let mut asked = |install: Install| {
            let (ours, mut theirs) = pair();
            host.greet(ours);
            crate::join(&mut theirs, vec![1], "Bob".into(), install).unwrap();
            host.seat()
        };
        let older = Install {
            version: "1.0.4.0".into(),
            ..own.clone()
        };
        let edited = Install {
            data: 8,
            ..own.clone()
        };
        assert_eq!(asked(older.clone()), [Err(Refusal::Version)]);
        assert_eq!(asked(edited), [Err(Refusal::Data)]);
        assert_eq!(asked(own), [Ok(1)]);
        // Once begun, that's what anyone is told.
        host.turn();
        let (ours, mut theirs) = pair();
        host.greet(ours);
        crate::join(&mut theirs, vec![2], "Al".into(), older).unwrap();
        assert_eq!(host.seat(), [Err(Refusal::Begun)]);
    }

    #[test]
    fn a_join_laid_out_as_another_protocol_lays_it_out_is_told_the_protocol() {
        let mut host = Host::new(setup(), fresh());
        let (ours, mut theirs) = pair();
        host.greet(ours);
        let older = (PROTOCOL - 1, vec![1u32], String::from("Bob"), String::new());
        theirs.send(encode(&older)).unwrap();
        assert_eq!(host.seat(), [Err(Refusal::Protocol(PROTOCOL))]);
    }

    #[test]
    fn each_side_a_person_plays_goes_by_their_name_unlike_anyone_else() {
        let mut host = Host::new(setup(), fresh());
        host.name_by(Naming {
            numbered: "%s #%d".into(),
            ..Naming::default()
        });
        let mut admit = |players: Vec<u32>, name: &str| {
            let (ours, theirs) = pair();
            let admitted = host.admit(ours, players, name);
            admitted.map(|_| theirs)
        };
        let mut ends = [
            admit(vec![2], " Bob ").unwrap(),
            admit(vec![], "Bob").unwrap(),
            admit(vec![1, 3], "Bob").unwrap(),
        ];
        // Each is told what it goes by.
        let told = ends
            .each_mut()
            .map(|end| welcome(end).unwrap().unwrap().name);
        assert_eq!(told, ["Bob", "Bob #1", "Bob #2"]);
        // What's no name isn't let in.
        assert!(matches!(admit(vec![4], "  "), Err(Refusal::Lost)));
        let named = |seat: &Seated| (seat.players.clone(), seat.name.clone());
        let seats: Vec<_> = host.status().seats.iter().map(named).collect();
        let bobs = [(vec![2], "Bob"), (vec![], "Bob #1"), (vec![1, 3], "Bob #2")];
        assert_eq!(seats, bobs.map(|(p, n)| (p, n.to_string())));
        host.turn();
        let names = [(1, "Bob #2"), (2, "Bob"), (3, "Bob #2")];
        let names = names.map(|(p, n)| (p, n.to_string())).into();
        assert_eq!(host.world().sides.names, names);
        // Nobody asks for them, and so nobody's answered.
        assert_eq!(asked(host.schedule().record()), []);
    }

    #[test]
    fn only_so_many_are_kept_waiting_to_ask() {
        let mut host = Host::new(setup(), fresh());
        let ends = (0..GREETED + 1).map(|_| {
            let (ours, theirs) = pair();
            host.greet(ours);
            theirs
        });
        let mut ends: Vec<Local> = ends.collect();
        let full = NotJoined::Refused(Refusal::Full);
        assert_eq!(welcome(&mut ends[GREETED]), Err(full));
        assert_eq!(welcome(&mut ends[0]), Ok(None));
        // What asks with nonsense is gone.
        ends[0].send(vec![250; 40]).unwrap();
        assert_eq!(host.seat(), [Err(Refusal::Lost)]);
    }

    #[test]
    fn the_sides_of_one_who_leaves_are_taken_over_by_computer_players() {
        let (mut host, mut clients) = hosted(&[&[1], &[2, 3]]);
        play(&mut host, &mut clients, 2);
        clients[1].leave().unwrap();
        assert_eq!(host.turn(), [Event::Left(2)]);
        clients.remove(1);
        play(&mut host, &mut clients, 2);
        let computers = [(2, "Player 2 AI"), (3, "Player 2 AI (1)")];
        let computers = computers.map(|(p, n)| (p, n.to_string())).into();
        assert_eq!(host.world().sides.computers, computers);
        let names = [(1, "Player 1".to_string())].into();
        assert_eq!(host.world().sides.names, names);
        assert_eq!(clients[0].world().sides.computers, computers);
        assert_eq!(clients[0].world().hash(), host.world().hash());
    }

    /// A computer player that sends its side's organization, if it's the
    /// second, along x, noting each side it thinks for.
    struct Marcher(Thought);

    type Thought = std::sync::Arc<std::sync::Mutex<Vec<u32>>>;

    impl ComputerPlayer for Marcher {
        fn think(&mut self, _: &World, player: u32, _: &mut Turns) -> Vec<Batch> {
            self.0.lock().unwrap().push(player);
            let to = [30.0, 20.0];
            let orders = (player == 2)
                .then_some(Command::Move {
                    organization: 1,
                    to,
                    facing: None,
                })
                .into_iter()
                .collect();
            vec![Batch::at_once(orders)]
        }
    }

    /// Has `host` play the sides nobody else does, and take sides over, by
    /// [`Marcher`]s, giving what they note.
    fn marching(host: &mut Host<Local>) -> Thought {
        let thought = Thought::default();
        let noted = std::sync::Arc::clone(&thought);
        host.computers_by(move |_, _| Box::new(Marcher(noted.clone())));
        let noted = std::sync::Arc::clone(&thought);
        host.takers_by(move |_, _| (Box::new(Marcher(noted.clone())), Some("Marcher AI".into())));
        thought
    }

    #[test]
    fn computer_players_give_the_orders_of_the_sides_nobody_else_plays() {
        let (mut host, mut clients) = hosted(&[&[1], &[]]);
        let thought = marching(&mut host);
        // None thinks before the first tick.
        play(&mut host, &mut clients, 3);
        // Each side but the person's, every turn.
        assert_eq!(*thought.lock().unwrap(), [2, 3, 4, 2, 3, 4]);
        let ordered = Action::Order {
            player: 2,
            command: Command::Move {
                organization: 1,
                to: [30.0, 20.0],
                facing: None,
            },
        };
        let given: Vec<_> = asked(host.schedule().record());
        assert_eq!(
            given.iter().map(|g| &g.action).collect::<Vec<_>>(),
            [&ordered, &ordered]
        );
        play(&mut host, &mut clients, 20);
        assert!(host.world().units[1].position[0] > 10.0);
        for client in &clients {
            assert_eq!(client.world().hash(), host.world().hash());
        }
    }

    /// Lets a client into `host` giving the orders of `players` and
    /// running the computer players of `computers`.
    fn running(host: &mut Host<Local>, players: &[u32], computers: &[u32]) -> Copy {
        let (ours, mut theirs) = pair();
        let (players, computers) = (players.to_vec(), computers.to_vec());
        host.admit_running(ours, players, computers.clone(), "Bob")
            .unwrap();
        let welcome = welcome(&mut theirs).unwrap().unwrap();
        assert_eq!(welcome.computers, computers);
        Copy {
            client: Client::new(theirs),
            world: fresh(),
        }
    }

    /// A computer player that, once, orders side 2's organization to three
    /// places a second of real time apart.
    struct Spreader(bool);

    impl ComputerPlayer for Spreader {
        fn think(&mut self, _: &World, player: u32, _: &mut Turns) -> Vec<Batch> {
            if player != 2 || std::mem::replace(&mut self.0, true) {
                return Vec::new();
            }
            let to = |x| Command::Move {
                organization: 1,
                to: [x, 20.0],
                facing: None,
            };
            vec![Batch {
                orders: vec![to(30.0), to(40.0), to(50.0)],
                wait: 0.0,
                step: 1.0,
                most: 10.0,
            }]
        }
    }

    #[test]
    fn a_computer_players_orders_go_out_over_real_time() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1]]);
        host.computers_by(|_, _| Box::new(Spreader(false)));
        let given = |host: &Host<Local>| asked(host.schedule().record()).len();
        // However many ticks it plays while the clock stands still.
        play(&mut host, &mut clients, 3);
        assert_eq!(given(&host), 1);
        clock.pass(Duration::from_secs(1));
        play(&mut host, &mut clients, 1);
        assert_eq!(given(&host), 2);
        clock.pass(Duration::from_secs(5));
        play(&mut host, &mut clients, 1);
        assert_eq!(given(&host), 3);
        for client in &clients {
            assert_eq!(client.world().hash(), host.world().hash());
        }
    }

    #[test]
    fn a_client_gives_the_orders_of_the_computer_players_its_machine_runs() {
        let mut host = Host::new(setup(), fresh());
        let thought = marching(&mut host);
        let mut clients = vec![
            running(&mut host, &[1], &[]),
            running(&mut host, &[3], &[2]),
        ];
        play(&mut host, &mut clients, 2);
        // The host thinks only for the side no machine plays.
        assert_eq!(*thought.lock().unwrap(), [4]);
        let to = |x| Command::Move {
            organization: 1,
            to: [x, 20.0],
            facing: None,
        };
        let order = |x| Action::Order {
            player: 2,
            command: to(x),
        };
        clients[0].ask(order(40.0)).unwrap();
        clients[1].ask(order(30.0)).unwrap();
        play(&mut host, &mut clients, 1);
        let given: Vec<_> = asked(host.schedule().record());
        // Only the client running it gives its orders.
        assert_eq!(
            given.iter().map(|g| &g.action).collect::<Vec<_>>(),
            [&order(30.0)]
        );
    }

    #[test]
    fn the_host_runs_the_computer_players_of_a_machine_that_leaves() {
        let mut host = Host::new(setup(), fresh());
        let thought = marching(&mut host);
        let mut clients = vec![
            running(&mut host, &[1], &[]),
            running(&mut host, &[3], &[2]),
        ];
        play(&mut host, &mut clients, 1);
        clients[1].leave().unwrap();
        assert_eq!(host.turn(), [Event::Left(2)]);
        clients.remove(1);
        thought.lock().unwrap().clear();
        play(&mut host, &mut clients, 1);
        assert_eq!(*thought.lock().unwrap(), [2, 3, 4]);
    }

    /// The takeovers `host` has had every copy of the match carry out.
    fn takeovers(host: &Host<Local>) -> Vec<(u32, String, String)> {
        let given = host.schedule().record().given.iter();
        let taken_over = given.filter_map(|g| match &g.action {
            Action::TakeOver { player, name, by } => Some((*player, name.clone(), by.clone())),
            _ => None,
        });
        taken_over.collect()
    }

    #[test]
    fn every_side_of_a_machine_that_leaves_is_taken_over_in_the_map_s_order() {
        let mut host = Host::new(setup(), fresh());
        let naming = Naming {
            computers: [(2, "Kesselring AI".to_string())].into(),
            ..Naming::default()
        };
        host.name_by(naming);
        marching(&mut host);
        let mut clients = vec![
            running(&mut host, &[1], &[]),
            running(&mut host, &[3], &[2]),
        ];
        play(&mut host, &mut clients, 1);
        clients[1].leave().unwrap();
        host.turn();
        clients.remove(1);
        play(&mut host, &mut clients, 1);
        // Each named after what it went by, the computer player's side
        // after its profile.
        let taken_over = |p, name: &str| (p, name.to_string(), "Marcher AI".to_string());
        assert_eq!(
            takeovers(&host),
            [
                taken_over(2, "Kesselring AI AI"),
                taken_over(3, "Bob (1) AI")
            ]
        );
        assert_eq!(clients[0].world().hash(), host.world().hash());
    }

    #[test]
    fn a_computer_player_a_client_names_is_named_once_unlike_anyone_else() {
        let mut host = Host::new(setup(), fresh());
        marching(&mut host);
        host.profile_names.insert(4, "Kesselring AI".into());
        let (ours, mut theirs) = pair();
        host.admit_running(ours, vec![3], vec![2], "Kesselring")
            .unwrap();
        welcome(&mut theirs).unwrap().unwrap();
        let mut clients = vec![
            running(&mut host, &[1], &[]),
            Copy {
                client: Client::new(theirs),
                world: fresh(),
            },
        ];
        // What's no name is dropped, and once named, it stays so.
        let long = "a".repeat(COMPUTER_NAME_LONGEST + 1);
        for name in [" ", "Zhukov\u{7}", &long, "Kesselring AI", "Konev AI"] {
            let name = name.to_string();
            clients[1]
                .ask(Action::NameComputer { player: 2, name })
                .unwrap();
        }
        play(&mut host, &mut clients, 1);
        let named = host.world().sides.computers.get(&2);
        assert_eq!(named.map(String::as_str), Some("Kesselring AI (1)"));
    }

    #[test]
    fn computer_players_launched_on_one_profile_or_random_are_named_apart() {
        let mut launched = setup();
        launched.computers = [(1, None), (3, Some(tgdata::Id::from("kesselring_sai")))].into();
        let mut host = Host::new(launched, fresh());
        marching(&mut host);
        host.profile_names = [(3, "Kesselring AI".into()), (4, "Kesselring AI".into())].into();
        host.drawn_name = Box::new(|_, _| Some("Kesselring AI".into()));
        let mut clients = vec![running(&mut host, &[], &[])];
        play(&mut host, &mut clients, 1);
        let named = |p| host.world().sides.computers.get(&p).cloned();
        // In side order, the one on "Random" named after the profile drawn.
        assert_eq!(named(1).as_deref(), Some("Kesselring AI"));
        assert_eq!(named(3).as_deref(), Some("Kesselring AI (1)"));
        assert_eq!(named(4).as_deref(), Some("Kesselring AI (2)"));
        // Side 2 was never launched as a computer player's, so it draws no
        // name.
        assert_eq!(named(2), None);
    }

    #[test]
    fn computer_players_are_named_after_their_profiles_by_the_machine_they_think_on() {
        let mut host = Host::new(setup(), fresh());
        marching(&mut host);
        host.profile_names.insert(4, "Kesselring AI".into());
        let (ours, mut theirs) = pair();
        host.admit_running(ours, vec![3], vec![2], "Kesselring")
            .unwrap();
        welcome(&mut theirs).unwrap().unwrap();
        let mut clients = vec![
            running(&mut host, &[1], &[]),
            Copy {
                client: Client::new(theirs),
                world: fresh(),
            },
        ];
        // The guest names the one its machine runs, as it draws its own.
        let name = "Zhukov AI".to_string();
        clients[1]
            .ask(Action::NameComputer { player: 2, name })
            .unwrap();
        play(&mut host, &mut clients, 1);
        let named = |host: &Host<Local>, p| host.world().sides.computers.get(&p).cloned();
        assert_eq!(named(&host, 4).as_deref(), Some("Kesselring AI"));
        assert_eq!(named(&host, 2).as_deref(), Some("Zhukov AI"));
        // Another's computer player isn't the first's to name.
        let name = "Konev AI".to_string();
        clients[0]
            .ask(Action::NameComputer { player: 2, name })
            .unwrap();
        clients[1].leave().unwrap();
        host.turn();
        clients.remove(1);
        play(&mut host, &mut clients, 1);
        // Named after what each went by, and unlike the host's own.
        let taken_over = |p, name: &str| (p, name.to_string(), "Marcher AI".to_string());
        assert_eq!(
            takeovers(&host),
            [
                taken_over(2, "Zhukov AI AI"),
                taken_over(3, "Kesselring AI (1)")
            ]
        );
        assert_eq!(named(&host, 4).as_deref(), Some("Kesselring AI"));
    }

    #[test]
    fn a_side_that_has_lost_is_not_taken_over() {
        let mut host = Host::new(setup(), fresh());
        marching(&mut host);
        let mut clients = vec![
            running(&mut host, &[1], &[]),
            running(&mut host, &[3], &[2]),
        ];
        host.trust(1);
        clients[0].ask(Action::Lose(2)).unwrap();
        play(&mut host, &mut clients, 1);
        clients[1].leave().unwrap();
        host.turn();
        clients.remove(1);
        play(&mut host, &mut clients, 1);
        let sides: Vec<u32> = takeovers(&host).into_iter().map(|(p, ..)| p).collect();
        assert_eq!(sides, [3]);
    }

    #[test]
    fn a_side_another_machine_runs_a_computer_player_for_is_taken() {
        let mut host = Host::new(setup(), fresh());
        let _bob = running(&mut host, &[], &[2]);
        let (ours, _theirs) = pair();
        assert_eq!(host.admit(ours, vec![2], "Al"), Err(Refusal::Taken(2)));
        let (ours, _theirs) = pair();
        let refused = host.admit_running(ours, vec![1], vec![2], "Al");
        assert_eq!(refused, Err(Refusal::Taken(2)));
    }

    #[test]
    fn computer_players_think_only_while_the_match_goes_on() {
        let (mut host, mut clients) = hosted(&[&[1]]);
        let thought = marching(&mut host);
        play(&mut host, &mut clients, 2);
        // Not on the turn it's paused, nor while it is.
        clients[0].ask(Action::Pause(true)).unwrap();
        play(&mut host, &mut clients, 3);
        assert_eq!(*thought.lock().unwrap(), [2, 3, 4]);
        // But on the turn it goes on.
        clients[0].ask(Action::Pause(false)).unwrap();
        play(&mut host, &mut clients, 1);
        assert_eq!(*thought.lock().unwrap(), [2, 3, 4, 2, 3, 4]);
    }

    #[test]
    fn computer_players_think_only_while_the_match_isnt_held() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2]]);
        let thought = marching(&mut host);
        play(&mut host, &mut clients, 1);
        wait_out(&clock, &mut host, &mut clients, 1, 3);
        assert!(host.held());
        thought.lock().unwrap().clear();
        wait_out(&clock, &mut host, &mut clients, 1, 2);
        assert!(host.held());
        assert_eq!(*thought.lock().unwrap(), []);
    }

    #[test]
    fn computer_players_are_asked_to_think_for_sides_that_have_lost() {
        let (mut host, mut clients) = hosted(&[&[1]]);
        let thought = marching(&mut host);
        host.trust(1);
        clients[0].ask(Action::Lose(3)).unwrap();
        play(&mut host, &mut clients, 1);
        thought.lock().unwrap().clear();
        play(&mut host, &mut clients, 1);
        // Whether one stops is its own to decide.
        assert_eq!(*thought.lock().unwrap(), [2, 3, 4]);
    }

    #[test]
    fn a_computer_player_plays_on_for_one_who_leaves() {
        let (mut host, mut clients) = hosted(&[&[1], &[2]]);
        let thought = marching(&mut host);
        play(&mut host, &mut clients, 1);
        clients[1].leave().unwrap();
        assert_eq!(host.turn(), [Event::Left(2)]);
        clients.remove(1);
        thought.lock().unwrap().clear();
        play(&mut host, &mut clients, 1);
        assert_eq!(*thought.lock().unwrap(), [2, 3, 4]);
    }

    #[test]
    fn the_side_of_one_who_leaves_while_the_match_is_set_up_is_taken_over_as_it_begins() {
        let (mut host, mut clients) = hosted(&[&[1], &[2]]);
        host.want(2);
        assert_eq!(host.wait(), []);
        drop(clients.remove(1));
        assert_eq!(host.wait(), [Event::Left(2)]);
        assert_eq!(host.world().sides.computers, [].into());
        play(&mut host, &mut clients, 1);
        let taken_over = Action::TakeOver {
            player: 2,
            name: "Player 2 AI".into(),
            // With no profile, it goes by its own name.
            by: "Player 2 AI".into(),
        };
        let given = host.schedule().record().given.iter().map(|g| &g.action);
        let theirs: Vec<_> = given
            .filter(|a| !matches!(a, Action::Name { player: 1, .. }))
            .collect();
        let named = Action::Name {
            player: 2,
            name: "Player 2".into(),
        };
        assert_eq!(theirs, [&named, &taken_over]);
        let names = [(1, "Player 1".to_string())].into();
        assert_eq!(clients[0].world().sides.names, names);
    }

    #[test]
    fn a_side_is_taken_over_at_once_while_someone_else_holds_the_match() {
        let clock = Clock::stopped();
        let (mut host, mut clients) = hosted_by(&clock, &[&[1], &[2], &[3]]);
        play(&mut host, &mut clients, 2);
        wait_out(&clock, &mut host, &mut clients, 2, 3);
        assert!(host.held());
        clients[1].leave().unwrap();
        host.turn();
        clients.remove(1);
        wait_out(&clock, &mut host, &mut clients, 1, 1);
        assert!(host.held());
        let computers = [(2, "Player 2 AI".to_string())].into();
        assert_eq!(host.world().sides.computers, computers);
        assert_eq!(clients[0].world().sides.computers, computers);
        assert_eq!(clients[0].world().steps, host.world().steps);
    }

    #[test]
    fn a_computer_player_taking_a_side_over_is_named_unlike_anyone() {
        let (mut host, mut clients) = hosted(&[&[1], &[2], &[]]);
        // The third person goes by the name the second's computer player
        // would, and the map's computer player on side 4 by the next.
        let mut computers = BTreeMap::new();
        computers.insert(4, "Player 2 AI (1)".to_string());
        // Side 3 is played by nobody but its computer player either, but
        // has none of its faction.
        host.name_by(Naming {
            computers,
            ..Naming::default()
        });
        let (ours, _theirs) = pair();
        host.admit(ours, vec![], "Player 2 AI").unwrap();
        play(&mut host, &mut clients, 1);
        clients[1].leave().unwrap();
        host.turn();
        clients.remove(1);
        play(&mut host, &mut clients[..1], 1);
        let name = &host.world().sides.computers[&2];
        assert_eq!(name, "Player 2 AI (2)");
    }

    #[test]
    fn a_person_who_left_before_the_match_began_is_named_unlike_those_let_in_since() {
        let (mut host, mut clients) = hosted(&[&[1], &[2]]);
        assert_eq!(host.wait(), []);
        drop(clients.remove(1));
        assert_eq!(host.wait(), [Event::Left(2)]);
        // With no say how many it wants, it lets in another, who goes by
        // the name the one gone did.
        let (ours, _theirs) = pair();
        host.admit(ours, vec![3], &named(2)).unwrap();
        host.turn();
        let given = host.schedule().record().given.iter().map(|g| &g.action);
        let taken_over = Action::TakeOver {
            player: 2,
            name: "Player 2 (1) AI".into(),
            // With no profile, it goes by its own name.
            by: "Player 2 (1) AI".into(),
        };
        assert!(given.clone().any(|a| *a == taken_over));
    }

    #[test]
    fn a_client_that_goes_before_the_match_begins_leaves_its_players_free() {
        let (mut host, mut clients) = hosted(&[&[1], &[2]]);
        assert_eq!(host.wait(), []);
        // What's asked before it begins comes to nothing.
        clients[1].ask(Action::Pause(true)).unwrap();
        drop(clients.remove(0));
        assert_eq!(host.wait(), [Event::Left(1)]);
        assert_eq!(host.clients(), 1);
        let (ours, _theirs) = pair();
        assert_eq!(host.admit(ours, vec![1], "Bob"), Ok(3));
        play(&mut host, &mut clients, 2);
        assert!(asked(host.schedule().record()).is_empty());
        assert_eq!(host.world().steps, 2);
    }
}
