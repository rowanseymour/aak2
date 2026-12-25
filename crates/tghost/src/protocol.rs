//! What a host and its clients say to each other, as `postcard` encodes
//! it: one message to a [`Link`](crate::Link) message.
//!
//! Every copy of a match plays it for itself. A client asks the host for
//! what it wants done; the host alone decides what's done and when, and
//! tells every client the same, so they all play the same match.

use std::net::SocketAddr;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tgdata::Install;
use tgsim::Action;

use crate::lobby::{Choice, Staging, Told};
use crate::sending::Part;
use crate::{Refusal, Setup};

/// The version of all this that this build speaks: a host lets in only
/// clients that speak its own.
pub const PROTOCOL: u32 = 50;

/// The longest message taken from a client, in bytes, which is well over
/// what anything it has to say comes to. A longer one is taken as
/// nonsense, so that what every copy of the match keeps of it is small.
pub(crate) const LONGEST_HEARD: usize = 1024;

/// The longest message taken from a client in a game being set up, in
/// bytes: a new choice of what's played carries what's chosen for every
/// side.
pub(crate) const LONGEST_CHOSEN: usize = 8 * 1024;

/// What a client first says to a host: that it wants in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Join {
    /// The [`PROTOCOL`] the client speaks.
    pub protocol: u32,
    /// The players it wants to give the orders of; none to only watch.
    pub players: Vec<u32>,
    /// What the person at it goes by.
    pub name: String,
    /// The game's password, if it has one.
    pub password: String,
    /// The machine's install, which must match the host's.
    pub install: Install,
    /// Set by a machine already in the game whose host is gone, offering
    /// to follow this one in its place.
    pub follow: Option<Follow>,
}

/// What a machine whose host is gone offers the one it would follow in
/// its place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Follow {
    /// What the old host knew it as.
    pub client: u32,
    /// How many actions it had asked for.
    pub asked: u64,
    /// How many bundles it has had.
    pub received: u64,
    /// Whether it heard the old host leave on purpose.
    pub left: bool,
}

/// A machine in the game, as the host tells everyone of it, so that they
/// can reach each other should the host go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    /// What the host knows it as, which ranks it: the lower, the earlier
    /// it came in.
    pub client: u32,
    /// Where the host hears it from.
    pub at: SocketAddr,
    /// The sides whose computer players it runs.
    pub computers: Vec<u32>,
}

/// From a client to the host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToHost {
    /// Asks for an action to be carried out.
    Ask(Action),
    /// The client has set its copy of the match up, and plays it as soon
    /// as the host says to.
    Ready,
    /// The client couldn't set its copy of the match up, so the match
    /// can't begin anywhere.
    Failed,
    /// How the client's copy of the match stood once it had played
    /// `step` ticks.
    Check { step: u64, hash: u64 },
    /// The client is leaving the match, and nothing more follows.
    Leave,
    /// How the client's keeping up, which also tells the host the client
    /// is still there.
    Played(Progress),
    /// Whether the client is for dropping those holding the match.
    Vote(bool),
    /// Whether the client is for kicking `client` out of the match.
    Kick { client: u32, vote: bool },
    /// Words for everyone, to pass on at once, outside the steps.
    Say(String),
    /// Words in a game being set up for those `to` names.
    Tell { to: Hearers, words: String },
    /// Asks for a change to what a game being set up has chosen.
    Choose(Choice),
    /// A bundle the old host gave, the `at`th, to one now in charge that
    /// lacks it.
    Bundle { at: u64, bundle: Bundle },
    /// All the bundles a follower had that the one it follows lacked have
    /// been sent.
    Handed,
    /// The client has the first `upto` bytes of the file being sent it
    /// whose sum is `sum`.
    Got { sum: u64, upto: u64 },
}

/// From the host to a client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToClient {
    /// The match to set up, and what the client is in it.
    Start(Welcome),
    /// The client isn't let in, and nothing more follows.
    Refused(Refusal),
    /// What every copy of the match does next.
    Step(Bundle),
    /// A client's copy of the match stopped standing as the host's does.
    Diverged { client: u32, step: u64 },
    /// How many of the actions this client has asked for the host has
    /// dealt with: every step before this has those it carried out, and
    /// the rest it never will.
    Answered(u64),
    /// A client has gone. The one kicked out hears it too, and then
    /// nothing more.
    Left(Gone),
    /// A client is for kicking another out, or no longer is.
    Kicking(KickVote),
    /// The host has ended the match for everyone, saying so if it was
    /// over; then nothing more of the match.
    Ended { said: bool },
    /// How everyone stands.
    Status(Status),
    /// Nothing but that the host is still there.
    Alive,
    /// Words a client said for everyone, passed on at once, held match or
    /// not, and so in no step.
    Said(Said),
    /// The client is let in to a game being set up, as what the host
    /// knows it as and what the person at it goes by there.
    Entered { client: u32, name: String },
    /// What a game being set up has chosen so far.
    Staging(Staging),
    /// Something to tell of a game being set up.
    Told(Told),
    /// Where every other machine is.
    Machines(Vec<Machine>),
    /// The machine offering to follow is taken on, by one that has had
    /// `received` bundles.
    Leading { received: u64 },
    /// The client in charge has taken over as host from the one that's
    /// gone.
    Succeeded(u32),
    /// A part of the file chosen in a game being set up, which the client
    /// is without.
    Part(Part),
}

/// Words a client said, for everyone or those `to` names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Said {
    /// The side of the person who said them, or none for one watching.
    pub from: Option<u32>,
    /// What that person goes by.
    pub name: String,
    pub words: String,
    pub to: Hearers,
}

/// Who words said in a game being set up are for. Everyone is told them,
/// and each machine shows them only if they're for its person.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum Hearers {
    #[default]
    All,
    /// The speaker's team, or from one watching, those watching.
    Team,
    /// These people alone, by what the host knows each as.
    People(Vec<u32>),
}

/// How the match and its clients stand, as the host sees them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub seats: Vec<Seated>,
    /// Whether the match is held for everyone, its ticks waiting on those
    /// whose standing holds it and then on the rest catching up.
    pub held: bool,
    /// How many are for dropping those holding the match, and how many it
    /// takes.
    pub votes: u32,
    pub needed: u32,
    /// The seconds, rounded up, before those holding the match can be
    /// dropped, while it's held by any.
    pub countdown: Option<u32>,
    /// How many it takes to kick a client out.
    pub kicks_needed: u32,
}

/// A client as the host sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seated {
    pub client: u32,
    pub players: Vec<u32>,
    /// What the person at it goes by.
    pub name: String,
    /// Whether it's the client of whoever runs the host.
    pub host: bool,
    pub standing: Standing,
    /// Whether it's for dropping those holding the match.
    pub vote: bool,
    /// The clients it's for kicking out.
    pub kicking: Vec<u32>,
    /// How long, in whole milliseconds, a message takes the host to get to
    /// it and back, where the host measures that.
    pub ping: Option<u32>,
    /// How much of what the host sends it is lost on the way, as a
    /// percentage, where the host measures that.
    pub loss: Option<f32>,
}

/// How a client is keeping up with the match.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// How many ticks its copy has played.
    pub ticks: u64,
    /// How many bundles it's had, whether or not they've been played;
    /// `None` while it has left some on its link for want of room, which
    /// says nothing of how soon they came.
    pub bundles: Option<u64>,
    /// Whether its machine is too short of time to play the ticks it has
    /// due.
    pub short: bool,
}

/// What's become of a client's part in the match.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Standing {
    #[default]
    Ok,
    /// Unheard from for long enough to hold the match.
    Disconnected,
    /// Its copy of the match stopped standing as the host's does, which
    /// holds the match too.
    OutOfSync,
    /// Too short of time to keep up, which holds the match too.
    LowCpu,
    /// Too long in getting what the host sends it, or in saying so, which
    /// holds the match too.
    LowBandwidth,
    /// Behind on a match let go after being held, which waits for it.
    CatchingUp,
}

impl Standing {
    /// Whether it holds the match.
    pub fn holds(self) -> bool {
        !matches!(self, Standing::Ok | Standing::CatchingUp)
    }
}

/// A client that's gone, whether it left, was lost or was kicked out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gone {
    pub client: u32,
    /// The players it gave the orders of.
    pub players: Vec<u32>,
    /// What the person at it went by.
    pub name: String,
    pub kicked: bool,
}

/// A vote for kicking a client out cast or taken back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KickVote {
    pub voter: u32,
    pub target: u32,
    /// Whether it was cast, rather than taken back.
    pub vote: bool,
    /// How many are then for kicking `target` out, and how many it takes.
    pub votes: u32,
    pub needed: u32,
}

/// What a client is told as it's let in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Welcome {
    /// What the host knows the client as.
    pub client: u32,
    pub setup: Setup,
    /// The players the client gives orders for; none for one that only
    /// watches.
    pub players: Vec<u32>,
    /// The sides whose computer players the client's machine runs, giving
    /// their orders as it does its person's.
    pub computers: Vec<u32>,
    /// What the person at it goes by in the match, numbered if the name
    /// it asked with was taken.
    pub name: String,
}

/// The actions to carry out next, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    pub actions: Vec<Action>,
    /// Whether the match then plays a tick: it doesn't while it's held
    /// still, when actions still have to get through to let it go on.
    pub tick: bool,
}

/// `message` as the bytes that cross a link.
pub fn encode(message: &impl Serialize) -> Vec<u8> {
    // Writing to memory, which nothing a message holds can fail at.
    postcard::to_stdvec(message).expect("a message encodes")
}

/// The message `bytes` are, if they're all of one.
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    match postcard::take_from_bytes(bytes) {
        Ok((message, [])) => Some(message),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use tgsim::Command;

    use super::*;

    #[test]
    fn a_new_choice_for_a_full_game_is_short_enough_to_be_taken() {
        let id = |s: &str| tgdata::Id::from(format!("{s}_with_a_long_enough_name").as_str());
        let mut slots = crate::Slots::default();
        for side in 1..=8 {
            slots.computer(side, Some(id("profile")));
            slots.nations.insert(side, id("nation"));
            slots.factions.insert(side, id("faction"));
            slots.handicaps.insert(side, id("handicap"));
            slots.owners.insert(side, side + 100);
        }
        let rules = (0..16).map(|r| {
            (
                tgdata::Id::from(format!("rule_{r}").as_str()),
                format!("value_{r}"),
            )
        });
        let choice = Choice::Map {
            map: "Save/a saved game with a long enough name.RSG".into(),
            random: None,
            saved: true,
            preset: crate::presets::Preset::Custom,
            sides: (1..=8).collect(),
            rules: rules.collect(),
            seats: (1..=8).map(|c| (c, c)).collect(),
            slots: Box::new(slots),
        };
        let bytes = encode(&ToHost::Choose(choice.clone()));
        assert!(bytes.len() > LONGEST_HEARD && bytes.len() <= LONGEST_CHOSEN);
        assert_eq!(decode(&bytes), Some(ToHost::Choose(choice)));
    }

    #[test]
    fn messages_read_back_as_they_were_written() {
        let order = Action::Order {
            player: 2,
            command: Command::Stop { organization: 3 },
        };
        let to_host = [
            ToHost::Ready,
            ToHost::Failed,
            ToHost::Leave,
            ToHost::Played(Progress {
                ticks: 12,
                bundles: Some(14),
                short: true,
            }),
            ToHost::Vote(true),
            ToHost::Kick {
                client: 3,
                vote: true,
            },
            ToHost::Say("hi".into()),
            ToHost::Ask(order.clone()),
            ToHost::Check {
                step: 10,
                hash: u64::MAX,
            },
            ToHost::Bundle {
                at: 3,
                bundle: Bundle {
                    actions: vec![order.clone()],
                    tick: true,
                },
            },
            ToHost::Handed,
            ToHost::Got { sum: 3, upto: 4 },
        ];
        for message in to_host {
            assert_eq!(decode(&encode(&message)), Some(message));
        }
        let to_client = [
            ToClient::Start(Welcome {
                client: 1,
                setup: Setup {
                    map: "berlin".into(),
                    seed: 7,
                    ..Default::default()
                },
                players: vec![1, 2],
                computers: vec![3],
                name: "Bob (1)".into(),
            }),
            ToClient::Step(Bundle {
                actions: vec![order, Action::Pause(true)],
                tick: false,
            }),
            ToClient::Diverged {
                client: 2,
                step: 30,
            },
            ToClient::Refused(Refusal::Protocol(PROTOCOL)),
            ToClient::Answered(3),
            ToClient::Left(Gone {
                client: 2,
                players: vec![1],
                name: "Bob".into(),
                kicked: true,
            }),
            ToClient::Kicking(KickVote {
                voter: 1,
                target: 2,
                vote: false,
                votes: 1,
                needed: 2,
            }),
            ToClient::Ended { said: true },
            ToClient::Alive,
            ToClient::Machines(vec![Machine {
                client: 2,
                at: ([10, 0, 0, 2], 8851).into(),
                computers: vec![4],
            }]),
            ToClient::Leading { received: 9 },
            ToClient::Succeeded(2),
            ToClient::Part(Part {
                name: "Maps/A.rmp".into(),
                sum: 1,
                size: 3,
                at: 1,
                bytes: vec![2, 3],
            }),
            ToClient::Said(Said {
                to: Hearers::People(vec![2]),
                from: Some(1),
                name: "Bob".into(),
                words: "hi".into(),
            }),
            ToClient::Status(Status {
                seats: vec![Seated {
                    client: 2,
                    players: vec![1],
                    name: "Bob".into(),
                    host: false,
                    standing: Standing::Disconnected,
                    vote: true,
                    kicking: vec![3],
                    ping: Some(80),
                    loss: Some(2.5),
                }],
                held: true,
                votes: 1,
                needed: 2,
                countdown: Some(9),
                kicks_needed: 2,
            }),
        ];
        let join = Join {
            protocol: PROTOCOL,
            players: vec![3],
            name: "Bob".into(),
            password: String::new(),
            install: tgdata::Install::default(),
            follow: Some(Follow {
                client: 2,
                asked: 5,
                received: 40,
                left: true,
            }),
        };
        assert_eq!(decode(&encode(&join)), Some(join));
        for message in to_client {
            assert_eq!(decode(&encode(&message)), Some(message));
        }
    }

    #[test]
    fn what_is_not_one_whole_message_is_none() {
        let bytes = encode(&ToHost::Check { step: 1, hash: 2 });
        assert_eq!(decode::<ToHost>(&bytes[..bytes.len() - 1]), None);
        assert_eq!(decode::<ToHost>(&[&bytes[..], &[0]].concat()), None);
        assert_eq!(decode::<ToHost>(&[200]), None);
    }
}
