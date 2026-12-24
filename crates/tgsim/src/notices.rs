//! What the match tells its sides as it's played.

use tgdata::Id;

use crate::{Pause, Piece, World};

/// Something a side is told.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    /// Chat, as [`Action::Chat`](crate::Action::Chat) gave it: everyone's
    /// to tell, by who it reaches.
    Chat {
        from: Option<u32>,
        to: crate::Channel,
        words: String,
    },
    /// What came of someone asking to pause or unpause: everyone's to tell.
    Pausing(crate::Pausing),
    /// Someone who went by `was`, playing `players`, goes by `name`:
    /// everyone's to tell.
    Renamed {
        players: Vec<u32>,
        was: String,
        name: String,
    },
    /// The match is now played this many times as fast: everyone's to tell.
    Speed(f32),
    /// Its stockpile has run out, its income `percent` short of its costs.
    Short { player: u32, percent: f32 },
    /// It's no longer short.
    Repaired { player: u32 },
    /// A building of its, by index into [`World::buildings`], has stopped
    /// work on the organization of `template` at the front of its queue.
    Paused {
        player: u32,
        building: usize,
        template: String,
        why: Pause,
    },
    /// A lone unit of its that recruits, by index into
    /// [`World::organizations`], has stopped work on the organization of
    /// `template` at the front of its queue.
    UnitPaused {
        player: u32,
        organization: usize,
        template: String,
        why: Pause,
    },
    /// A packed building of its, by index into [`World::organizations`],
    /// couldn't unpack where it was sent.
    CannotUnpack { player: u32, organization: usize },
    /// An organization of its, by index into [`World::organizations`], was
    /// ordered to the HQ with this id.
    Attached {
        player: u32,
        hq: u32,
        organization: usize,
    },
    /// An organization of its was ordered away from the HQ with this id.
    Detached {
        player: u32,
        hq: u32,
        organization: usize,
    },
    /// A building of its, by index into [`World::buildings`], was taken by
    /// player `by`; for a city, its centre.
    Lost {
        player: u32,
        building: usize,
        by: u32,
    },
    /// It took a building, by index into [`World::buildings`]; for a city,
    /// its centre.
    Captured { player: u32, building: usize },
    /// A building of its, by index into [`World::buildings`], has put out
    /// the organization at this index into [`World::organizations`].
    PutOut {
        player: u32,
        building: usize,
        organization: usize,
    },
    /// A building of its, by index into [`World::buildings`], has sent
    /// for the delivery at this index into [`World::deliveries`].
    Recruited {
        player: u32,
        building: usize,
        delivery: usize,
    },
    /// A ship of its has launched the boat at this index into
    /// [`World::boats`] to bring ashore what it recruited.
    Launched { player: u32, boat: usize },
    /// A boat its ship was to launch had no shore of the aimed place's
    /// on its way there, so wasn't made.
    InvalidLanding { player: u32 },
    /// A boat of its got home with the whole of its cargo, of
    /// `template`, still aboard, which was paid back.
    NotUnloaded { player: u32, template: Id },
    /// A building of its, by index into [`World::buildings`], has finished
    /// researching `technology`.
    Researched {
        player: u32,
        building: usize,
        technology: Id,
    },
    /// What a special operation of its would summon, of `template`, had
    /// nowhere to go.
    SummonFailed { player: u32, template: Id },
    /// A company of `template` it recruited had nowhere to come out, so
    /// wasn't made.
    NotCreated { player: u32, template: Id },
    /// An organization of its, by index into [`World::organizations`],
    /// reached where it was to build one of `template` that it couldn't
    /// pay for, and gave up.
    CannotAfford {
        player: u32,
        organization: usize,
        template: Id,
    },
    /// A base of its, an airfield or a carrier, was ordered to send its
    /// group on `job`, an air attack or air recon, which costs `cost` in
    /// money, that it couldn't pay for.
    AirUnaffordable {
        player: u32,
        base: crate::Target,
        job: tgdata::AirJob,
        cost: f32,
    },
    /// The building of `template` an organization of its was to put up
    /// couldn't be made.
    NotBuilt {
        player: u32,
        organization: usize,
        template: Id,
    },
    /// A site of its, by index into [`World::buildings`], is finished.
    Constructed { player: u32, building: usize },
    /// A damaged building of its, by index into [`World::buildings`], is
    /// back to full health.
    Mended { player: u32, building: usize },
    /// Its hero `hero` died leading the company at this index into
    /// [`World::organizations`].
    HeroKilled {
        player: u32,
        hero: Id,
        organization: usize,
    },
    /// It holds a technology it didn't.
    Gained { player: u32, technology: Id },
    /// It no longer holds a technology it did.
    TechnologyLost { player: u32, technology: Id },
    /// A trigger's message, by the map's string, for this side's player or,
    /// with none, every player.
    Message { player: Option<u32>, text: String },
    /// One of its objectives was given or set active again, completed or
    /// failed, as `standing` says, or taken away, with none.
    Objective {
        player: u32,
        text: String,
        primary: bool,
        standing: Option<crate::Standing>,
    },
    /// An organization of its, by index into [`World::organizations`],
    /// gave up bombarding what it could no longer see.
    BombardTargetLost { player: u32, organization: usize },
    /// An organization of its, by index into [`World::organizations`], has
    /// routed.
    Routed { player: u32, organization: usize },
    /// An organization of its, by index into [`World::organizations`], has
    /// gained one or more experience levels, reaching `level` (counting
    /// from 0).
    Levelled {
        player: u32,
        organization: usize,
        level: usize,
    },
    /// Something of `owner`'s is destroyed, by whatever cause, unless its
    /// template is one of [`Rules::untold`](crate::Rules::untold).
    Destroyed { owner: u32, what: Piece },
    /// A building of its, by index into [`World::buildings`], has been
    /// sold, or destroyed when it could have been, for `paid` money.
    Sold {
        player: u32,
        building: usize,
        paid: f32,
    },
    /// It's lost the match, which goes on.
    Defeated { player: u32 },
    /// It's won the match.
    Victorious { player: u32 },
    /// It's resigned on its own, and lost the match.
    Resigned { player: u32 },
    /// A new computer player going by `computer`, playing by the profile
    /// called `by`, has taken it over: everyone's to tell.
    TakenOver {
        player: u32,
        computer: String,
        by: String,
    },
    /// Whoever plays it has voted for its team, at this index into
    /// [`Sides::teams`](crate::Sides::teams), to resign, which others
    /// playing the team's sides have yet to.
    ResignVote { player: u32, team: usize },
    /// Everyone playing a side of the team at this index into
    /// [`Sides::teams`](crate::Sides::teams) has voted to resign, and
    /// those sides resign.
    TeamResigned { team: usize },
    /// Every side of the team at this index into
    /// [`Sides::teams`](crate::Sides::teams) has lost the match, which
    /// goes on.
    TeamDefeated { team: usize },
    /// The team at this index into [`Sides::teams`](crate::Sides::teams)
    /// has won the match.
    TeamVictorious { team: usize },
    /// The flare with this [`Flare::id`](crate::Flare::id) was placed:
    /// its owner's and those it's for to tell.
    Flared { flare: u32 },
    /// It gave `amount` money to its ally `to`: theirs both to tell.
    Given { player: u32, to: u32, amount: f32 },
    /// It gave a building, by index into [`World::buildings`], to its ally
    /// `to`: theirs both to tell. It's told of though `to` has lost and so
    /// got nothing.
    GivenBuilding {
        player: u32,
        to: u32,
        building: usize,
    },
    /// It asked its ally `to` for `amount` money: theirs both to tell.
    Requested { player: u32, to: u32, amount: f32 },
    /// It asked its ally `to` for something of theirs: theirs both to
    /// tell.
    RequestedBuilding {
        player: u32,
        to: u32,
        asked: crate::Asked,
    },
    /// It holds, with its team, the share of the map's cities that wins
    /// the match: this many.
    CitiesHeld { player: u32, cities: usize },
}

impl World {
    /// What sides have been told since these were last taken.
    pub fn notices(&self) -> &[Notice] {
        &self.notices
    }

    /// Takes what sides have been told since these were last taken.
    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }
}
