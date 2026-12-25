//! A client of a match: a copy that asks its host for what it wants done
//! and plays what the host tells every copy.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use tgdata::Install;
use tgsim::{Action, Refused, Schedule, World};

use crate::host::Charge;

use crate::protocol::{
    Bundle, Gone, Join, KickVote, Machine, PROTOCOL, Progress, Said, Status, ToClient, ToHost,
    Welcome, decode, encode,
};
use crate::{Clock, Link, Lost, Refusal, Setup, unheard};

/// Why a client hasn't joined a match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotJoined {
    /// The host said nothing for as long as it was waited on.
    Unanswered,
    /// The link to the host was lost, or it sent what isn't a welcome.
    Lost,
    /// The host wouldn't let it in.
    Refused(Refusal),
}

/// Asks the host at the other end of `link` to be let in to give the
/// orders of `players`, or only to watch if there are none, for a person
/// going by `name` on a machine with `install`. Its answer is its
/// [`welcome`].
pub fn join(
    link: &mut impl Link,
    players: Vec<u32>,
    name: String,
    install: Install,
) -> Result<(), Lost> {
    ask_in(link, players, name, String::new(), install)
}

/// Asks the host at the other end of `link` to let in a person going by
/// `name`, to give the orders of `players`, with the game's `password`,
/// from a machine with `install`.
pub(crate) fn ask_in(
    link: &mut impl Link,
    players: Vec<u32>,
    name: String,
    password: String,
    install: Install,
) -> Result<(), Lost> {
    link.send(encode(&Join {
        protocol: PROTOCOL,
        players,
        name,
        password,
        install,
        follow: None,
    }))
}

/// What the host at the other end of `link` first answers one who asked
/// to come in, once it has; an error if it's a refusal or nonsense.
pub(crate) fn first_answer(link: &mut impl Link) -> Result<Option<ToClient>, NotJoined> {
    let Some(message) = link.receive().map_err(|_| NotJoined::Lost)? else {
        return Ok(None);
    };
    match decode(&message) {
        Some(ToClient::Refused(refusal)) => Err(NotJoined::Refused(refusal)),
        Some(answer) => Ok(Some(answer)),
        None => Err(NotJoined::Lost),
    }
}

/// What the host first tells a client at the other end of `link`, which
/// is what to set its copy of the match up from; `None` until it comes.
pub fn welcome(link: &mut impl Link) -> Result<Option<Welcome>, NotJoined> {
    match first_answer(link)? {
        None => Ok(None),
        Some(ToClient::Start(welcome)) => Ok(Some(welcome)),
        Some(_) => Err(NotJoined::Lost),
    }
}

/// The most the host has said and its copy has yet to do that a client
/// takes in, leaving the rest to its link, which holds the host up in the
/// end rather than keep ever more.
const TAKEN_IN: usize = 256;

/// The most of what's been said for everyone kept until it's asked for.
const SAID_KEPT: usize = 64;

/// The most bundles a machine keeps once it has had them, to hand on to
/// one that takes over as host lacking them; a host keeps as many to
/// hand on to its clients.
pub(crate) const KEPT: usize = 1000;

/// How long the host goes unheard from before it's taken as lost
/// ([multiplayer#disconnect-timeout]): longer than it takes the host to
/// find a client lost, so that it's the host that holds the match for one
/// cut off rather than the client giving up. A running host says
/// something every tenth of a second, and its link keeps saying it's
/// there however long its game goes without, so only one that has gone
/// goes this long unheard; the time this copy spends playing doesn't
/// count.
///
/// [multiplayer#disconnect-timeout]: ../../../docs/spec/multiplayer.toml
pub(crate) const UNHEARD: Duration = Duration::from_secs(3);

/// The longest the host goes without hearing from a client, so that it
/// knows the client is there.
const QUIET: Duration = Duration::from_millis(100);

/// How often [`enter`] looks for the host's answer.
const LOOKS: Duration = Duration::from_millis(10);

/// [`join`]s the match of the host at the other end of `link`, waiting no
/// longer than `wait` for its [`welcome`].
pub fn enter(
    link: &mut impl Link,
    players: Vec<u32>,
    name: String,
    install: Install,
    wait: Duration,
) -> Result<Welcome, NotJoined> {
    join(link, players, name, install).map_err(|_| NotJoined::Lost)?;
    let asked = Instant::now();
    loop {
        match welcome(link)? {
            Some(welcome) => return Ok(welcome),
            None if asked.elapsed() < wait => std::thread::sleep(LOOKS),
            None => return Err(NotJoined::Unanswered),
        }
    }
}

/// What the host has said that waits for its copy to do all it said
/// before.
enum Queued {
    Step(Bundle),
    Diverged { client: u32, step: u64 },
    Answered(u64),
    Left(Gone),
    Kicking(KickVote),
    Ended(bool),
    Status(Status),
    Succeeded(u32),
}

/// What plays a copy of a match as its host says.
pub struct Client<L> {
    link: L,
    /// What the host has said that its copy has yet to do, in order.
    heard: VecDeque<Queued>,
    /// How many of those play a tick.
    behind: usize,
    /// Whether nothing more will come from the host, and whether that's
    /// because this one left.
    lost: bool,
    quit: bool,
    /// The bundles it's had, the last [`KEPT`] of them, and how many it's
    /// had and played.
    kept: VecDeque<Bundle>,
    received: u64,
    done: u64,
    /// Where every other machine is, as the host last said.
    machines: Vec<Machine>,
    /// What the host's own client is known as, as far as it's heard, and
    /// whether it's heard the host leave.
    host: Option<u32>,
    host_left: bool,
    /// Whether the host has said it ended the match, before its copy has
    /// got that far: nobody takes over a match that's over.
    ending: bool,
    /// The clients its copy has heard take over as host since this was
    /// last asked.
    succeeded: Vec<u32>,
    /// What it's told the host of setting its copy up, to tell any host
    /// that takes over before the match begins.
    set_up: Option<ToHost>,
    schedule: Schedule,
    /// How many of its record's hashes the host has been sent.
    checked: usize,
    diverged: Vec<(u32, u64)>,
    /// The other clients its copy has heard have gone, with the players
    /// each gave the orders of, since this was last asked.
    left: Vec<Gone>,
    /// The kick votes its copy has heard cast or taken back since this
    /// was last asked.
    kicking: Vec<KickVote>,
    /// What's been said for everyone since it was last asked.
    said: VecDeque<Said>,
    /// Whether its copy has heard the host end the match, and if so
    /// whether the host said so.
    ended: Option<bool>,
    refused: Vec<(u32, Refused)>,
    /// How many actions it's asked the host for, and how many of those
    /// its copy has done all that will come of.
    asked: u64,
    answered: u64,
    clock: Clock,
    /// When the host was last heard from, and last told how it's keeping
    /// up, which was this.
    heard_at: Instant,
    sent: Instant,
    told: Progress,
    /// Whether its machine is short of time.
    short: bool,
    /// Whether it's taken in all its link had for it.
    emptied: bool,
    /// When its copy last finished playing a step. A host in the same
    /// program can't say anything while its copy plays, however long a
    /// step takes, so the host goes unheard only from then.
    played_at: Instant,
    status: Option<Status>,
}

impl<L: Link> Client<L> {
    /// A client with its host at the other end of `link`, to play a copy
    /// of the match its [`welcome`] set up.
    pub fn new(link: L) -> Client<L> {
        let clock = Clock::default();
        let now = clock.now();
        Client {
            clock,
            heard_at: now,
            sent: now,
            told: Progress::default(),
            short: false,
            emptied: true,
            played_at: now,
            status: None,
            link,
            heard: VecDeque::new(),
            behind: 0,
            lost: false,
            quit: false,
            kept: VecDeque::new(),
            received: 0,
            done: 0,
            machines: Vec::new(),
            host: None,
            host_left: false,
            ending: false,
            succeeded: Vec::new(),
            schedule: Schedule::default(),
            checked: 0,
            diverged: Vec::new(),
            left: Vec::new(),
            kicking: Vec::new(),
            said: VecDeque::new(),
            ended: None,
            set_up: None,
            refused: Vec::new(),
            asked: 0,
            answered: 0,
        }
    }

    /// Has it tell the time by `clock`.
    pub fn clock(&mut self, clock: Clock) {
        let now = clock.now();
        (self.heard_at, self.sent, self.played_at) = (now, now, now);
        self.clock = clock;
    }

    /// The time by its clock.
    pub fn now(&self) -> std::time::Instant {
        self.clock.now()
    }

    /// How everyone stood when the host last said, once it has.
    pub fn status(&self) -> Option<&Status> {
        self.status.as_ref()
    }

    /// Tells the host whether it's for dropping those holding the match.
    pub fn vote(&mut self, drop: bool) -> Result<(), Lost> {
        self.send(ToHost::Vote(drop))
    }

    /// Notes whether its machine is too short of time to play the ticks it
    /// has due, which the host is told.
    pub fn short_of_time(&mut self, short: bool) {
        self.short = short;
    }

    /// What its copy of the match has been given, and the pause and speed
    /// that's left it at.
    pub fn schedule(&self) -> &Schedule {
        &self.schedule
    }

    /// The clients whose copies of the match stopped standing as the
    /// host's does, with the ticks each had played when it was found.
    pub fn diverged(&self) -> &[(u32, u64)] {
        &self.diverged
    }

    /// The clients its copy of the match has heard have gone since this
    /// was last asked: this one too, if it's been kicked out.
    pub fn take_left(&mut self) -> Vec<Gone> {
        std::mem::take(&mut self.left)
    }

    /// The kick votes its copy of the match has heard cast or taken back
    /// since this was last asked.
    pub fn take_kicking(&mut self) -> Vec<KickVote> {
        std::mem::take(&mut self.kicking)
    }

    /// What's been said for everyone since this was last asked, as soon as
    /// it's heard: it waits for no step.
    pub fn take_said(&mut self) -> Vec<Said> {
        self.said.drain(..).collect()
    }

    /// Asks the host to pass `words` on to everyone at once.
    pub fn say(&mut self, words: String) -> Result<(), Lost> {
        self.send(ToHost::Say(words))
    }

    /// Tells the host whether it's for kicking `client` out.
    pub fn kick(&mut self, client: u32, vote: bool) -> Result<(), Lost> {
        self.send(ToHost::Kick { client, vote })
    }

    /// Whether its copy of the match has heard the host end it, rather
    /// than only finding the host gone.
    pub fn ended(&self) -> bool {
        self.ended.is_some()
    }

    /// Whether the host said it ended the match, as it does one that's
    /// over.
    pub fn ended_saying(&self) -> bool {
        self.ended == Some(true)
    }

    /// Puts `link` in place of the one to the host, handing that back
    /// once the host has ended the match: whatever of the match comes
    /// before the end is passed over, so what comes next is the game's
    /// lobby.
    pub fn swap_link(&mut self, link: L) -> L {
        while !self.ending {
            let Ok(Some(message)) = self.link.receive() else {
                break;
            };
            if let Some(ToClient::Ended { said }) = decode(&message) {
                (self.ending, self.ended) = (true, Some(said));
            }
        }
        std::mem::replace(&mut self.link, link)
    }

    /// Tells the host it's leaving the match, which it should then do.
    pub fn leave(&mut self) -> Result<(), Lost> {
        (self.lost, self.quit) = (true, true);
        self.send(ToHost::Leave)
    }

    /// Whether the host has been found gone, rather than this one having
    /// left: once all it said is done, someone else has to take over.
    pub fn host_lost(&mut self) -> bool {
        self.hear();
        self.lost && !self.quit && !self.ending
    }

    /// Whether the host left on purpose, saying so, rather than being lost.
    pub fn host_left(&self) -> bool {
        self.host_left
    }

    /// What the host's own client is known as, if the host has one.
    pub fn host(&self) -> Option<u32> {
        self.host
    }

    /// Where every other machine in the match is, as the host last said.
    pub fn machines(&self) -> &[Machine] {
        &self.machines
    }

    /// How many bundles it's had.
    pub fn received(&self) -> u64 {
        self.received
    }

    /// The bundles it's had from the `from`th on, as far as it keeps them.
    pub fn kept_from(&self, from: u64) -> impl Iterator<Item = (u64, &Bundle)> {
        let first = self.received - self.kept.len() as u64;
        let skip = from.saturating_sub(first) as usize;
        (first..).zip(&self.kept).skip(skip)
    }

    /// How the match stood as the host went, for this machine, known to
    /// the host as `me`, to take charge of it with `world`, its copy,
    /// which the host set up as `setup`.
    /// None for a copy not yet set up, given the host once it is.
    pub fn charge(&self, setup: Setup, me: u32, world: Option<World>) -> Charge {
        Charge {
            setup,
            me,
            world,
            schedule: self.schedule.clone(),
            played: self.done,
            kept: self.kept_from(0).map(|(at, b)| (at, b.clone())).collect(),
            received: self.received,
            asked: self.asked,
            status: self.status.clone(),
            machines: self.machines.clone(),
            host: self.host,
            host_left: self.host_left,
        }
    }

    /// The clients its copy of the match has heard take over as host
    /// since this was last asked.
    pub fn take_succeeded(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.succeeded)
    }

    /// Has it follow the one at the other end of `link` in place of the
    /// host that's gone, which has had `received` bundles: it's handed
    /// those it lacks, and whatever was asked of the old host that hasn't
    /// come is no longer waited on.
    pub fn follow(&mut self, link: L, received: u64) {
        self.link = link;
        let lacking: Vec<_> = (self.kept_from(received))
            .map(|(at, bundle)| ToHost::Bundle {
                at,
                bundle: bundle.clone(),
            })
            .collect();
        for message in lacking {
            let _ = self.send(message);
        }
        let _ = self.send(ToHost::Handed);
        if let Some(set_up) = self.set_up.clone() {
            let _ = self.send(set_up);
        }
        let now = self.clock.now();
        (self.lost, self.host_left, self.host) = (false, false, None);
        (self.heard_at, self.sent) = (now, now);
        self.answered = self.asked;
    }

    /// Asks the host for `action`, which is carried out, if the host lets
    /// it be, when the host says so.
    pub fn ask(&mut self, action: Action) -> Result<(), Lost> {
        self.send(ToHost::Ask(action))?;
        self.asked += 1;
        Ok(())
    }

    /// Tells the host that its copy of the match is set up, which a host
    /// may wait for before the match begins.
    pub fn ready(&mut self) -> Result<(), Lost> {
        self.set_up = Some(ToHost::Ready);
        self.send(ToHost::Ready)
    }

    /// Tells the host that its copy of the match couldn't be set up, so
    /// the match can't begin.
    pub fn fail(&mut self) -> Result<(), Lost> {
        self.set_up = Some(ToHost::Failed);
        self.send(ToHost::Failed)
    }

    /// How many actions it's asked the host for.
    pub fn asked(&self) -> u64 {
        self.asked
    }

    /// How many of the actions it's asked for are done with: carried out
    /// in its copy if the host let them be, and never to be if not.
    pub fn answered(&self) -> u64 {
        self.answered
    }

    /// The orders the match has refused since this was last asked, each
    /// with the player whose it was.
    pub fn take_refused(&mut self) -> Vec<(u32, Refused)> {
        std::mem::take(&mut self.refused)
    }

    /// How many ticks the host has played that its copy has yet to, as
    /// far as it's taken in.
    pub fn behind(&mut self) -> usize {
        self.hear();
        self.behind
    }

    /// Has `world`, its copy of the match and nobody else's to change, do
    /// what the host has said to since it last did: up to `most` steps of
    /// it, so that one far behind catches up a part at a time. The link
    /// is only lost once all the host said has been done.
    pub fn advance(&mut self, world: &mut World, most: usize) -> Result<(), Lost> {
        self.run(Some(world), most, usize::MAX)
    }

    /// As [`Client::advance`], but stopping short of the tick after the
    /// next `ticks` of them: for a copy that keeps time itself, and plays
    /// a tick only when one is due.
    pub fn play(&mut self, world: &mut World, ticks: usize) -> Result<(), Lost> {
        self.run(Some(world), usize::MAX, ticks)
    }

    /// Takes in what the host has said while its copy of the match is
    /// still being set up, so that the host hears from it all the while:
    /// how everyone stands, who's gone and what's said, but no step,
    /// which waits for a copy to play it.
    pub fn wait(&mut self) -> Result<(), Lost> {
        self.run(None, 0, 0)
    }

    fn send(&mut self, message: ToHost) -> Result<(), Lost> {
        self.link.send(encode(&message))
    }

    /// Takes in what the host has sent.
    fn hear(&mut self) {
        let now = self.clock.now();
        self.emptied = false;
        // What follows the end is the game's lobby, left for whoever takes
        // the link back.
        while !self.lost && !self.ending && self.heard.len() < TAKEN_IN {
            let message = match self.link.receive() {
                Ok(None) => {
                    self.emptied = true;
                    let heard = self.heard_at.max(self.played_at);
                    self.lost |= unheard(&self.link, heard, now, UNHEARD);
                    break;
                }
                Ok(Some(message)) => {
                    self.heard_at = now;
                    decode(&message)
                }
                Err(Lost) => None,
            };
            let queued = match message {
                // Nothing of a game being set up means anything once it's launched.
                Some(
                    ToClient::Alive
                    | ToClient::Entered { .. }
                    | ToClient::Staging(_)
                    | ToClient::Told(_)
                    | ToClient::Part(_),
                ) => continue,
                Some(ToClient::Said(said)) => {
                    // Only the latest are kept for one that never asks.
                    if self.said.len() == SAID_KEPT {
                        self.said.pop_front();
                    }
                    self.said.push_back(said);
                    continue;
                }
                Some(ToClient::Step(bundle)) => {
                    self.behind += usize::from(bundle.tick);
                    if self.kept.len() == KEPT {
                        self.kept.pop_front();
                    }
                    self.kept.push_back(bundle.clone());
                    self.received += 1;
                    Queued::Step(bundle)
                }
                Some(ToClient::Machines(machines)) => {
                    self.machines = machines;
                    continue;
                }
                // Only one offering to follow is told it's taken on.
                Some(ToClient::Leading { .. }) => continue,
                Some(ToClient::Succeeded(client)) => Queued::Succeeded(client),
                // The one who takes over says so for it, once it has.
                Some(ToClient::Left(gone)) if Some(gone.client) == self.host && !self.ending => {
                    self.host_left = true;
                    continue;
                }
                Some(ToClient::Diverged { client, step }) => Queued::Diverged { client, step },
                Some(ToClient::Answered(asked)) => Queued::Answered(asked),
                Some(ToClient::Left(gone)) => Queued::Left(gone),
                Some(ToClient::Kicking(vote)) => Queued::Kicking(vote),
                Some(ToClient::Ended { said }) => {
                    self.ending = true;
                    Queued::Ended(said)
                }
                Some(ToClient::Status(status)) => {
                    let host = status.seats.iter().find(|s| s.host);
                    self.host = host.map(|s| s.client);
                    Queued::Status(status)
                }
                // It's already been let in.
                Some(ToClient::Start(_) | ToClient::Refused(_)) | None => {
                    self.lost = true;
                    continue;
                }
            };
            self.heard.push_back(queued);
        }
    }

    /// Has `world` do what the host has said, up to `steps` steps of it
    /// of which `ticks` play a tick; with no `world`, no steps.
    fn run(
        &mut self,
        mut world: Option<&mut World>,
        mut steps: usize,
        mut ticks: usize,
    ) -> Result<(), Lost> {
        // Taking in what's come, as far as there's room, finds what's said
        // for everyone behind steps still to play.
        self.hear();
        loop {
            if self.heard.is_empty() {
                self.hear();
            }
            let next = match self.heard.pop_front() {
                Some(Queued::Step(bundle))
                    if steps == 0 || world.is_none() || (bundle.tick && ticks == 0) =>
                {
                    self.heard.push_front(Queued::Step(bundle));
                    break;
                }
                Some(next) => next,
                // Nothing more comes of a match that's ended.
                None if self.lost || self.ended.is_some() => return Err(Lost),
                None => break,
            };
            match next {
                Queued::Step(bundle) => {
                    let world = (world.as_deref_mut()).expect("a step waits for a copy to play it");
                    steps -= 1;
                    self.done += 1;
                    for action in bundle.actions {
                        self.schedule.act(action);
                    }
                    self.refused.extend(match bundle.tick {
                        true => {
                            ticks -= 1;
                            self.behind -= 1;
                            self.schedule.step(world)
                        }
                        false => self.schedule.carry_out(world),
                    });
                    self.played_at = self.clock.now();
                    let checks = &self.schedule.record().checks;
                    for &(step, hash) in &checks[self.checked..] {
                        // A host that's gone is found so once what it
                        // said before it went has been done.
                        let _ = self.link.send(encode(&ToHost::Check { step, hash }));
                    }
                    self.checked = checks.len();
                }
                Queued::Diverged { client, step } => self.diverged.push((client, step)),
                Queued::Left(gone) => self.left.push(gone),
                Queued::Kicking(vote) => self.kicking.push(vote),
                Queued::Ended(said) => self.ended = Some(said),
                Queued::Succeeded(client) => self.succeeded.push(client),
                // As things stood once what came before it was done.
                Queued::Status(status) => self.status = Some(status),
                // Never more than it's asked, whatever the host says.
                Queued::Answered(asked) => self.answered = asked.clamp(self.answered, self.asked),
            }
        }
        self.keep_up();
        Ok(())
    }

    /// Tells the host how it's keeping up, when it's played more or its
    /// machine has become short of time or no longer is, or it's said
    /// nothing for a while.
    fn keep_up(&mut self) {
        let now = self.clock.now();
        let progress = Progress {
            ticks: self.schedule.record().steps,
            bundles: self.emptied.then_some(self.received),
            short: self.short,
        };
        let news = |p: Progress| (p.ticks, p.short);
        if news(progress) != news(self.told) || now >= self.sent + QUIET {
            (self.sent, self.told) = (now, progress);
            // A host that's gone is found so as what it said is done.
            let _ = self.send(ToHost::Played(progress));
        }
    }
}

#[cfg(test)]
impl<L> Client<L> {
    /// Its end of the link, to send what a client wouldn't.
    pub(crate) fn link(&mut self) -> &mut L {
        &mut self.link
    }

    /// Its schedule, to have its copy go its own way.
    pub(crate) fn schedule_mut(&mut self) -> &mut Schedule {
        &mut self.schedule
    }
}
