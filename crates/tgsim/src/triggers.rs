//! A map's triggers: tested every tick in the map's order, each running
//! its effects when its events and conditions allow.
//!
//! An event, condition or effect not handled here never holds, or fails.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use tgdata::{Id, Shape};
use tgmap::triggers::{Element, Parameter, Trigger, Value};

use crate::scripted::Aim;
use crate::targets::Thing;
use crate::views::{self, Pace, View};
use crate::{Notice, Piece, Refused, Standing, State, World};

pub(crate) mod elements;

use elements::{Condition, Effect, Event, Kinds};

/// Where a trigger stands in the match.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Switch {
    pub active: bool,
    /// The game time it was last switched on or, repeating, last fired.
    pub activated: f32,
    /// How many times it has run since the match was started or loaded,
    /// and the game time it last did. Neither is saved: they're for
    /// watching a match, not part of it.
    pub runs: u32,
    pub last_ran: Option<f32>,
}

crate::hash::digest!(Switch { active, activated } skip { runs, last_ran });

/// The map's triggers and where each stands, with the trigger variables.
#[derive(Debug, Clone, Default)]
pub struct Triggers {
    /// As the map has them, in its order.
    pub(crate) list: Arc<[Trigger]>,
    /// The kinds of each of `list`'s elements.
    kinds: Arc<[Kinds]>,
    /// One for each of `list`.
    pub switches: Vec<Switch>,
    pub variables: BTreeMap<String, f32>,
    /// The things given a name, with their ids: the map's in its order,
    /// then those made in play as they're made.
    pub(crate) names: Vec<(String, u32)>,
    /// The changes of the sun's colours triggers have made, oldest first.
    pub suns: Vec<SunChange>,
    /// The moves of the sun's dimmer triggers have made, oldest first.
    pub dimmers: Vec<DimmerChange>,
    /// The game speed a trigger last asked for, times normal, until the
    /// match's schedule takes it.
    pub speed: Option<f32>,
    /// The countdown a trigger has put on screen, for every side to see.
    pub counter: Option<Counter>,
    /// The moves of sides' views triggers have made, oldest first.
    pub views: Vec<crate::ViewMove>,
    /// Whether a trigger has cutscene mode on.
    pub cutscene: bool,
    /// The lines of speech triggers have asked for, oldest first.
    pub speech: Vec<Speech>,
    /// The banner text triggers have put up, oldest first.
    pub banners: Vec<BannerText>,
    /// What triggers have shown or played for the players, oldest first.
    pub shown: Vec<Shown>,
    /// The videos triggers have played that no player has yet said have
    /// ended, by path.
    pub playing: Vec<String>,
    /// What's happened that the triggers' next pass but one hears of.
    pub(crate) later: Vec<Happening>,
    /// The letterbox and screen fade, once a trigger has switched them.
    pub letterbox: Option<crate::Slide>,
    pub screenfade: Option<crate::Slide>,
    /// The objectives the map defines, for its triggers to give.
    pub(crate) objectives: Arc<[tgmap::Objective]>,
    /// The kingdoms an event's parameter and a condition's last picked,
    /// which later ones can name as `mi_kingdom_event` and
    /// `mi_kingdom_condition`, kept from one trigger and tick to the next.
    pub event_kingdom: Option<u32>,
    pub condition_kingdom: Option<u32>,
    /// The map's areas, in its order.
    pub(crate) areas: Arc<[tgmap::Area]>,
    /// The map's cameras, in its order.
    pub cameras: Arc<[tgmap::Camera]>,
    /// Who was in each of `areas` at its last check.
    pub(crate) inside: Vec<Vec<Thing>>,
    /// The soft shape of each organization template, which places a
    /// regiment in an area.
    pub(crate) organization_soft: Arc<HashMap<Id, Shape>>,
    /// What's happened since the last pass, which the pass's triggers
    /// hear of, and what happens during it, which later ones in the list
    /// do.
    pub(crate) happened: Vec<Happening>,
    /// The things whose deaths the last pass heard of as they happened
    /// during it, so the next doesn't hear of them again.
    pub(crate) dealt: Vec<Thing>,
    /// The interface commands the map listens for, in lower case.
    pub listening: BTreeSet<String>,
    /// What each side's player has selected, as their orders last said.
    pub selected: BTreeMap<u32, Vec<Piece>>,
    /// Whether any trigger tests what's selected, which players need only
    /// say then.
    pub watches_selection: bool,
    /// The thing the trigger being run is run for, and the one a condition
    /// last picked, while it's tested.
    event_thing: Option<Thing>,
    condition_thing: Option<Thing>,
    /// What computer control triggers have switched off.
    pub(crate) computer: crate::scripted::ComputerControl,
    /// What `actors_lock` has locked.
    pub(crate) locks: crate::scripted::Locks,
    /// Whether a trigger's order is being given, which goes ahead where a
    /// person's would be refused for want of room, to fail on the way.
    pub(crate) ordering: bool,
}

/// Something events hear of that the world keeps nothing of.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Happening {
    /// A side placed a building site of the template.
    Begun { player: u32, template: Id },
    /// A thing of the template was finished for a side: a site completed
    /// or a packed building unpacked.
    Finished { player: u32, template: Id },
    /// A side recruited something of the template.
    Recruited { player: u32, template: Id },
    /// A side took a building, by index into [`World::buildings`]: by
    /// damage, or a city by holding its zone.
    Captured { building: usize, player: u32 },
    /// A player ran an interface command the map listens for, in lower
    /// case.
    Heard { command: String },
    /// A thing came into the area triggers name by this id.
    Entered { area: u32, thing: Thing },
    /// A video a trigger played has ended, by its path.
    CutsceneEnded { video: String },
    /// A thing died, with what last damaged it.
    Died(Death),
}

/// A thing that died, with what last damaged it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Death {
    dead: Thing,
    killer: Option<Thing>,
}

/// A countdown from `seconds` of game time, shown at `at`. Reaching 0
/// does nothing but stop it there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Counter {
    /// The game time it was shown.
    pub at: f32,
    pub seconds: f32,
}

crate::hash::digest!(Counter { at, seconds });

impl Counter {
    /// The seconds left at game time `time`, which may fall between two
    /// steps.
    pub fn left(&self, time: f32) -> f32 {
        (self.seconds - (time - self.at)).max(0.0)
    }
}

/// A line of speech a trigger asked to play for every player.
#[derive(Debug, Clone, PartialEq)]
pub struct Speech {
    /// The line's audio, by id, e.g. `allies01_intro`.
    pub audio: Id,
    /// The game time it was asked for.
    pub at: f32,
}

crate::hash::digest!(Speech { audio, at });

/// Banner text a trigger put up for every player.
#[derive(Debug, Clone, PartialEq)]
pub struct BannerText {
    /// The map's string, by id, e.g. `trigger_63_element_2`.
    pub text: String,
    /// Seconds it stays before fading, in real time; below 0 for ever.
    pub seconds: f32,
    /// The game time it was put up.
    pub at: f32,
}

crate::hash::digest!(BannerText { text, seconds, at });

/// Something a trigger shows or plays for every player, which changes
/// nothing in the match.
#[derive(Debug, Clone, PartialEq)]
pub enum Scripted {
    /// A sound, at a place on the map or nowhere.
    Sound { audio: Id, at: Option<[f32; 2]> },
    /// A visual effect played once on the ground at a place, turned
    /// `degrees` about the vertical.
    Vfx { vfx: Id, at: [f32; 2], degrees: f32 },
    /// Things flashing as an order's target does: an organization, whose
    /// banner flashes with its units, or a unit or building.
    Flash {
        organization: Option<usize>,
        things: Vec<crate::Target>,
    },
    /// The interface button that carries this script command flashing.
    FlashButton(String),
    /// A thing's model playing one of its animations.
    Animation { thing: crate::Target, animation: Id },
    /// The map's weather turning to this.
    Weather(Id),
    /// A video played full screen over the match, by its path.
    Cutscene(String),
}

/// What a trigger showed or played, with the game time it did.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub scripted: Scripted,
    pub at: f32,
}

/// Only ever holds what triggers' parameters gave, whose debug form is
/// exact, floats included.
impl crate::hash::Digest for Shown {
    fn digest(&self, h: &mut crate::hash::Hasher) {
        format!("{self:?}").digest(h);
    }
}

/// A trigger turning the sun's colours to a sun definition's, moving from
/// whatever they show at `at` over `seconds` of game time.
#[derive(Debug, Clone, PartialEq)]
pub struct SunChange {
    /// The sun definition, by id, e.g. `sun_night`.
    pub sun: Id,
    /// The game time it was made.
    pub at: f32,
    pub seconds: f32,
}

crate::hash::digest!(SunChange { sun, at, seconds });

/// A trigger moving the sun's dimmer to `value`, from whatever it is at
/// `at`, over `seconds` of game time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DimmerChange {
    pub value: f32,
    /// The game time it was made.
    pub at: f32,
    pub seconds: f32,
}

crate::hash::digest!(DimmerChange { value, at, seconds });

impl Triggers {
    pub fn new(triggers: Option<&tgmap::Triggers>) -> Triggers {
        let Some(t) = triggers else {
            return Triggers::default();
        };
        let switch = |t: &Trigger| Switch {
            active: t.active,
            activated: t.activation_time.max(0.0),
            runs: 0,
            last_ran: None,
        };
        let kinds: Vec<Kinds> = t.triggers.iter().map(Kinds::of).collect();
        Triggers {
            watches_selection: (kinds.iter()).flat_map(|k| &k.conditions).any(|c| {
                matches!(
                    c,
                    Some(Condition::ActorSelectedByKingdom | Condition::ActorDataSelectedByKingdom)
                )
            }),
            list: t.triggers.clone().into(),
            kinds: kinds.into(),
            switches: t.triggers.iter().map(switch).collect(),
            variables: t.variables.iter().cloned().collect(),
            ..Triggers::default()
        }
    }
}

impl Triggers {
    /// The map's triggers, in its order, each standing as [`Self::switches`]'
    /// entry at the same place says.
    pub fn list(&self) -> &[Trigger] {
        &self.list
    }

    /// The lines of speech the triggers play that aren't among `sounds`.
    pub(crate) fn unheard_speech(&self, sounds: &HashSet<Id>) -> Vec<String> {
        let speech = (self.list.iter())
            .flat_map(|t| &t.effects)
            .filter(|e| Effect::parse(&e.name) == Some(Effect::PlaySpeech));
        let lines = speech.filter_map(|e| name(e.parameters.first()));
        lines
            .filter(|l| !l.is_empty() && !sounds.contains(&Id::from(*l)))
            .map(String::from)
            .collect()
    }
}

impl crate::hash::Digest for Triggers {
    fn digest(&self, h: &mut crate::hash::Hasher) {
        // The list is fixed by the map.
        self.switches.digest(h);
        self.names.digest(h);
        self.variables.digest(h);
        self.suns.digest(h);
        self.dimmers.digest(h);
        // The speed asked for is the schedule's to take, which a replay
        // has none of, and changes nothing in the match.
        self.counter.digest(h);
        self.views.digest(h);
        self.cutscene.digest(h);
        self.speech.digest(h);
        self.banners.digest(h);
        self.shown.digest(h);
        self.playing.digest(h);
        format!("{:?}", self.later).digest(h);
        self.dealt.digest(h);
        self.letterbox.digest(h);
        self.screenfade.digest(h);
        self.event_kingdom.digest(h);
        self.condition_kingdom.digest(h);
        self.listening.digest(h);
        self.selected.digest(h);
        self.inside.digest(h);
        self.computer.digest(h);
        self.locks.digest(h);
    }
}

/// How a condition compares two numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comparison {
    Less,
    AtMost,
    Equal,
    AtLeast,
    More,
    NotEqual,
}

impl Comparison {
    /// The comparison a parameter gives, equal where it gives none.
    fn of(p: Option<&Parameter>) -> Self {
        match p.map(|p| (p.source.as_str(), &p.value)) {
            Some(("mi_compare", Value::Int(how))) => Self::numbered(*how),
            _ => Self::Equal,
        }
    }

    /// The comparison the game numbers `how`, equal for a number it
    /// gives none.
    fn numbered(how: u32) -> Self {
        match how {
            0 => Self::Less,
            1 => Self::AtMost,
            3 => Self::AtLeast,
            4 => Self::More,
            5 => Self::NotEqual,
            _ => Self::Equal,
        }
    }

    fn holds(self, a: f32, b: f32) -> bool {
        match self {
            Self::Less => a < b,
            Self::AtMost => a <= b,
            Self::Equal => a == b,
            Self::AtLeast => a >= b,
            Self::More => a > b,
            Self::NotEqual => a != b,
        }
    }
}

impl World {
    /// Refused for an interface command the map doesn't listen for, so
    /// nothing else is kept.
    pub(crate) fn may_hear(&self, command: &str) -> Result<(), Refused> {
        match self.triggers.listening.contains(&command.to_lowercase()) {
            true => Ok(()),
            false => Err(Refused::Unable),
        }
    }

    /// Has the triggers hear a player ran an interface command the map
    /// listens for.
    pub(crate) fn hear(&mut self, command: &str) -> Result<(), Refused> {
        self.may_hear(command)?;
        let command = command.to_lowercase();
        self.happen(Happening::Heard { command });
        Ok(())
    }

    /// Refused for a video no trigger is playing, or one a player has
    /// already said has ended.
    pub(crate) fn may_end_cutscene(&self, video: &str) -> Result<(), Refused> {
        match self.playing_cutscene(video) {
            Some(_) => Ok(()),
            None => Err(Refused::Unable),
        }
    }

    /// Has the triggers hear a video a trigger played has ended, as the
    /// first player to finish or stop it says.
    pub(crate) fn end_cutscene(&mut self, video: &str) -> Result<(), Refused> {
        let at = self.playing_cutscene(video).ok_or(Refused::Unable)?;
        let video = self.triggers.playing.remove(at);
        self.happen(Happening::CutsceneEnded { video });
        Ok(())
    }

    fn playing_cutscene(&self, video: &str) -> Option<usize> {
        (self.triggers.playing.iter()).position(|v| v.eq_ignore_ascii_case(video))
    }

    /// Refused for a selection naming what the match doesn't have.
    pub(crate) fn may_select(&self, pieces: &[Piece]) -> Result<(), Refused> {
        match pieces.iter().all(|&p| self.piece_exists(p)) {
            true => Ok(()),
            false => Err(Refused::Unable),
        }
    }

    /// Keeps something that's happened for the triggers' next pass.
    pub(crate) fn happen(&mut self, happening: Happening) {
        self.triggers.happened.push(happening);
    }

    /// Tests each active trigger in the map's order, running those that go
    /// ahead, then forgets what its events heard of.
    pub(crate) fn run_triggers(&mut self) {
        // Deaths in the step just played, but for those the last pass
        // dealt.
        let dealt = std::mem::take(&mut self.triggers.dealt);
        let (now, step) = (self.time, self.step());
        let deaths = self.deaths(|d| d < now && d + step >= now).into_iter();
        let fresh = deaths.filter(|d| !dealt.contains(&d.dead));
        (self.triggers.happened).extend(fresh.map(Happening::Died));
        for t in 0..self.triggers.list.len() {
            if self.triggers.switches[t].active && self.test(t) {
                self.hear_dealt();
            }
        }
        self.triggers.happened.clear();
        let later = std::mem::take(&mut self.triggers.later);
        self.triggers.happened.extend(later);
    }

    /// Hears of the deaths the triggers have caused so far this pass, for
    /// the triggers after.
    fn hear_dealt(&mut self) {
        let now = self.time;
        for death in self.deaths(|d| d == now) {
            if !self.triggers.dealt.contains(&death.dead) {
                self.triggers.dealt.push(death.dead);
                self.triggers.happened.push(Happening::Died(death));
            }
        }
    }

    /// The deaths heard of this pass so far.
    fn heard_deaths(&self) -> Vec<Death> {
        let died = |h: &Happening| match h {
            Happening::Died(death) => Some(*death),
            _ => None,
        };
        self.triggers.happened.iter().filter_map(died).collect()
    }

    /// Tests the trigger at `t`, running it once for each of its event
    /// things, or once if it has none, until a run goes ahead if it doesn't
    /// repeat. Returns whether it ran.
    fn test(&mut self, t: usize) -> bool {
        let list = Arc::clone(&self.triggers.list);
        let trigger = &list[t];
        let kinds = Arc::clone(&self.triggers.kinds);
        let kinds = &kinds[t];
        let mut runs = vec![None];
        if !trigger.events.is_empty() {
            // Every event is heard, to gather all their things.
            let heard: Vec<_> = (trigger.events.iter())
                .zip(&kinds.events)
                .map(|(e, k)| k.and_then(|k| self.heard(k, e)))
                .collect();
            if heard.iter().all(Option::is_none) {
                return false;
            }
            let things: Vec<Thing> = heard.into_iter().flatten().flatten().collect();
            if !things.is_empty() {
                runs = things.into_iter().map(Some).collect();
            }
        }
        let mut ran = false;
        for thing in runs {
            self.triggers.event_thing = thing;
            self.triggers.condition_thing = None;
            let held = (trigger.conditions.iter())
                .zip(&kinds.conditions)
                .map(|(c, k)| k.is_some_and(|k| self.condition_holds(t, k, c)));
            let ahead = match trigger.all_conditions {
                // Every condition is tested, for the things they pick.
                true => held.fold(true, |all, h| all & h),
                false => trigger.conditions.is_empty() | held.fold(false, |any, h| any | h),
            };
            if !ahead {
                continue;
            }
            // Effects that fail do nothing, and the rest still run.
            for (effect, k) in trigger.effects.iter().zip(&kinds.effects) {
                if let Some(k) = k
                    && self.carry_out(*k, effect).is_none()
                {
                    log::debug!("trigger {}: {} failed", trigger.name, effect.name);
                }
            }
            log::debug!("trigger {} ran", trigger.name);
            ran = true;
            if !trigger.repeats {
                break;
            }
        }
        self.triggers.event_thing = None;
        self.triggers.condition_thing = None;
        if !ran {
            return false;
        }
        let now = self.time;
        let switch = &mut self.triggers.switches[t];
        switch.runs += 1;
        switch.last_ran = Some(now);
        match trigger.repeats {
            true => switch.activated = now,
            false => switch.active = false,
        }
        true
    }

    /// The things that died at a game time `when` holds for.
    fn deaths(&self, when: impl Fn(f32) -> bool + Copy) -> Vec<Death> {
        let from = |struck: Option<crate::Struck>| struck?.from.map(Thing::from);
        let units = (0..self.units.len())
            .filter(|&u| self.units[u].died.is_some_and(when))
            .map(|u| Death {
                dead: Thing::Unit(u),
                killer: from(self.units[u].struck),
            });
        let organizations = (0..self.organizations.len())
            .filter(|&r| {
                let members = self.organizations[r].units.iter();
                let last = members.filter_map(|&u| self.units[u].died).reduce(f32::max);
                last.is_some_and(when) && self.destroyed(r)
            })
            .map(|r| Death {
                dead: Thing::Organization(r),
                killer: from(self.organizations[r].struck),
            });
        let buildings = (0..self.buildings.len())
            .filter(|&b| matches!(self.buildings[b].state, State::Destroyed(at) if when(at)))
            .map(|b| Death {
                dead: Thing::Building(b),
                killer: from(self.buildings[b].struck),
            });
        units.chain(organizations).chain(buildings).collect()
    }

    /// Whether the event `e` happened since the last pass and, if so, the
    /// things it was run for.
    fn heard(&mut self, event: Event, e: &Element) -> Option<Vec<Thing>> {
        let p = &e.parameters;
        match event {
            Event::ActorCapturedByKingdom => {
                // Only a thing named outright.
                let named = (p.first())
                    .is_some_and(|p| matches!(p.source.as_str(), "mi_actor_id" | "mi_actor_named"));
                let thing = self.thing(p.first()).filter(|_| named);
                let k = self.pick_kingdom(p.get(1), Role::Event)?;
                let Some(Thing::Building(b)) = thing else {
                    return None;
                };
                // Only its latest capture counts.
                let latest = (self.triggers.happened.iter().rev()).find_map(|h| match *h {
                    Happening::Captured { building, player } if building == b => Some(player),
                    _ => None,
                });
                (latest == Some(k)).then(|| vec![Thing::Building(b)])
            }
            Event::ActorDestroysActor => self.destroys(p, &self.heard_deaths()),
            Event::ActorEntersArea => {
                let id = int(p.get(1))?;
                let any = any_actor(p.first());
                let named = if any {
                    None
                } else {
                    Some(self.thing(p.first())?)
                };
                let things: Vec<Thing> = (self.triggers.happened.iter())
                    .filter_map(|h| match *h {
                        Happening::Entered { area, thing } if area == id => Some(thing),
                        _ => None,
                    })
                    .filter(|&t| named.is_none_or(|n| n == t))
                    .collect();
                (!things.is_empty()).then_some(things)
            }
            Event::CutsceneComplete => {
                let video = name(p.first())?;
                let ended = |h: &Happening| matches!(h, Happening::CutsceneEnded { video: v } if v.eq_ignore_ascii_case(video));
                self.triggers.happened.iter().any(ended).then(Vec::new)
            }
            Event::EventScriptHeard => {
                let command = name(p.first())?.to_lowercase();
                let heard =
                    |h: &Happening| matches!(h, Happening::Heard { command: c } if *c == command);
                self.triggers.happened.iter().any(heard).then(Vec::new)
            }
            Event::KingdomBeginsConstructionOnActor => self.made(p, |h| match h {
                Happening::Begun { player, template } => Some((*player, template)),
                _ => None,
            }),
            Event::KingdomFinishesConstructionOnActor => self.made(p, |h| match h {
                Happening::Finished { player, template } => Some((*player, template)),
                _ => None,
            }),
            Event::KingdomRecruitsActor => self.made(p, |h| match h {
                Happening::Recruited { player, template } => Some((*player, template)),
                _ => None,
            }),
        }
    }

    /// Whether the side `p` names made something of the template it names
    /// since the last pass, as `maker` reads each happening.
    fn made(
        &mut self,
        p: &[Parameter],
        maker: fn(&Happening) -> Option<(u32, &Id)>,
    ) -> Option<Vec<Thing>> {
        let k = self.pick_kingdom(p.first(), Role::Event)?;
        let template = template(p.get(1))?;
        let matched = |h: &Happening| {
            maker(h)
                .is_some_and(|(player, t)| player == k && template.as_ref().is_none_or(|n| n == t))
        };
        self.triggers.happened.iter().any(matched).then(Vec::new)
    }

    /// Whether `actor_destroys_actor`, with the killer and the destroyed
    /// as `p` names them, happened since the last pass, and its things.
    fn destroys(&self, p: &[Parameter], deaths: &[Death]) -> Option<Vec<Thing>> {
        let (killer, destroyed) = (p.first(), p.get(1));
        let things: Vec<Thing> = match (any_actor(killer), any_actor(destroyed)) {
            (true, true) => (deaths.iter())
                .flat_map(|d| d.killer.into_iter().chain([d.dead]))
                .collect(),
            (true, false) => {
                let named = self.thing_or_gone(destroyed)?;
                let death = deaths.iter().find(|d| d.dead == named)?;
                vec![death.killer?]
            }
            (false, true) => {
                // Credited to exactly that thing.
                let named = self.thing(killer)?;
                let killed = deaths.iter().any(|d| d.killer == Some(named));
                killed.then(|| vec![named])?
            }
            (false, false) => {
                let (named, by) = (self.thing_or_gone(destroyed)?, self.thing(killer)?);
                let death = deaths.iter().find(|d| d.dead == named)?;
                let unit_of = |k: Thing| match (by, k) {
                    (Thing::Organization(r), Thing::Unit(u)) => self.units[u].organization == r,
                    _ => false,
                };
                // The thing credited, the unit where it was the regiment's.
                let credited = death.killer.filter(|&k| k == by || unit_of(k))?;
                vec![credited]
            }
        };
        (!things.is_empty()).then_some(things)
    }

    /// Whether the condition `c` of the trigger at `t` holds.
    fn condition_holds(&mut self, t: usize, condition: Condition, c: &Element) -> bool {
        let p = &c.parameters;
        let thing = |w: &mut World| w.pick_thing(p.first());
        let kingdom = |w: &mut World, i: usize| w.pick_kingdom(p.get(i), Role::Condition);
        match condition {
            Condition::True => true,
            Condition::ActivationTime => {
                let since = self.time - self.triggers.switches[t].activated;
                self.number(p.get(1))
                    .is_some_and(|v| Comparison::of(p.first()).holds(since, v))
            }
            Condition::ValueCompareValue => match (self.number(p.first()), self.number(p.get(2))) {
                (Some(a), Some(b)) => Comparison::of(p.get(1)).holds(a, b),
                _ => false,
            },
            Condition::KingdomHasTechnology => match (kingdom(self, 0), technology(p.get(1))) {
                (Some(k), Some(t)) => self.holds(k, &t),
                _ => false,
            },
            Condition::KingdomHasCompareValuePrimaryResource => {
                match (kingdom(self, 0), self.number(p.get(2))) {
                    (Some(k), Some(v)) => {
                        Comparison::of(p.get(1)).holds(self.stockpile(k).round(), v)
                    }
                    _ => false,
                }
            }
            // Naming nothing counts as dead.
            Condition::ActorIsDead => thing(self).is_none_or(|t| self.dying(t)),
            Condition::ActorOwnedByKingdom => match (thing(self), kingdom(self, 1)) {
                (Some(t), Some(k)) => self.thing_owner(t) == Some(k),
                _ => false,
            },
            Condition::ActorIsTypeActorData => match (thing(self), template(p.get(1))) {
                (Some(t), Some(Some(template))) => self.template_of(t) == &template,
                _ => false,
            },
            Condition::ActorComparisonLife | Condition::ActorComparisonMorale => {
                let life = condition == Condition::ActorComparisonLife;
                let Some(t) = thing(self) else {
                    return false;
                };
                let share = match life {
                    true => self.life(t),
                    false => self.morale_share(t),
                };
                match (share, self.number(p.get(2))) {
                    (Some(share), Some(v)) => Comparison::of(p.get(1)).holds(share * 100.0, v),
                    _ => false,
                }
            }
            Condition::ActorHasState | Condition::ActorDoesNotHaveState => {
                let has = condition == Condition::ActorHasState;
                let Some(state) = int(p.get(1)) else {
                    return false;
                };
                // Neither holds of a thing that isn't there.
                thing(self).is_some_and(|t| self.in_trigger_state(t, state) == has)
            }
            Condition::ActorInsideArea => {
                let Some(area) = self.area_in(p.get(1)) else {
                    return false;
                };
                let areas = Arc::clone(&self.triggers.areas);
                let area = &areas[area];
                if any_actor(p.first()) {
                    let found = self.first_in(area);
                    if found.is_some() {
                        self.triggers.condition_thing = found;
                    }
                    return found.is_some();
                }
                let place = thing(self).and_then(|t| self.soft_place(t));
                place.is_some_and(|o| area.touches(&o))
            }
            Condition::ActorVisibleToKingdom => match (thing(self), kingdom(self, 1)) {
                (Some(t), Some(k)) => self.sees_thing(k, t),
                _ => false,
            },
            Condition::ActorExploredToKingdom => match (thing(self), kingdom(self, 1)) {
                (Some(t), Some(k)) => self.explored_by(k, t),
                _ => false,
            },
            Condition::DifficultyCompareDifficulty => {
                match (self.difficulty(p.first()), self.difficulty(p.get(2))) {
                    (Some(a), Some(b)) => Comparison::of(p.get(1)).holds(a as f32, b as f32),
                    _ => false,
                }
            }
            Condition::ObjectiveSucceeded | Condition::ObjectiveFailed => {
                let standing = match condition == Condition::ObjectiveSucceeded {
                    true => Standing::Completed,
                    false => Standing::Failed,
                };
                let k = kingdom(self, 1);
                match (name(p.first()), k) {
                    (Some(n), Some(k)) => {
                        (self.objectives.get(&k)).is_some_and(|o| o.stands(n, standing))
                    }
                    _ => false,
                }
            }
            Condition::ActorSelectedByKingdom => match (thing(self), kingdom(self, 1)) {
                (Some(t), Some(k)) => {
                    let (piece, standing) = match t {
                        // A regiment standing as a building is selected
                        // through it.
                        Thing::Organization(r) => (
                            Piece::Organization(r),
                            (self.organizations[r].unpacked_into).map(Piece::Building),
                        ),
                        Thing::Building(b) => (Piece::Building(b), None),
                        Thing::Unit(_) | Thing::Prop(_) => return false,
                    };
                    let selection = self.selection(k);
                    selection.contains(&piece) || standing.is_some_and(|s| selection.contains(&s))
                }
                _ => false,
            },
            Condition::ActorDataSelectedByKingdom => {
                match (template(p.first()), kingdom(self, 1)) {
                    (Some(Some(template)), Some(k)) => self.selection(k).iter().any(|&p| {
                        let of = |r: usize| self.organizations[r].template == template;
                        match p {
                            Piece::Organization(r) => of(r),
                            // A building a regiment stands as selects both.
                            Piece::Building(b) => {
                                self.buildings[b].template == template
                                    || self.stood_as(b).is_some_and(of)
                            }
                        }
                    }),
                    _ => false,
                }
            }
            Condition::KingdomDefaultLose => {
                kingdom(self, 0).is_some_and(|k| self.has_nothing_left(k))
            }
            Condition::KingdomHasNoSettlements => {
                kingdom(self, 0).is_some_and(|k| !self.settlements.iter().any(|s| s.owner == k))
            }
        }
    }

    /// The template `t` was made from.
    fn template_of(&self, t: Thing) -> &Id {
        match t {
            Thing::Organization(r) => &self.organizations[r].template,
            Thing::Unit(u) => &self.units[u].template,
            Thing::Building(b) => &self.buildings[b].template,
            Thing::Prop(p) => &self.props[p].template,
        }
    }

    /// What the player of side `k` has selected.
    fn selection(&self, k: u32) -> &[Piece] {
        self.triggers.selected.get(&k).map_or(&[], Vec::as_slice)
    }

    /// Whether `t` is dying or has died.
    pub(crate) fn dying(&self, t: Thing) -> bool {
        match t {
            Thing::Unit(u) => self.units[u].died.is_some(),
            Thing::Organization(r) => self.destroyed(r),
            // Sold and still remembered, it's dead to triggers
            // (triggers#things-after-death).
            Thing::Building(b) => matches!(
                self.buildings[b].state,
                State::Destroyed(_) | State::Sold(_)
            ),
            Thing::Prop(p) => !self.props[p].standing(),
        }
    }

    /// The share of its most health `t` has; none for one with no health
    /// of its own, as a regiment has.
    fn life(&self, t: Thing) -> Option<f32> {
        let (health, most) = match t {
            Thing::Unit(u) => (self.units[u].health, self.max_health(u)),
            Thing::Building(b) => (self.buildings[b].health, self.building_max_health(b)),
            Thing::Organization(_) | Thing::Prop(_) => return None,
        };
        (most > 0.0).then_some(health.max(0.0) / most)
    }

    /// The share of its most morale a regiment has; none for anything else.
    pub(crate) fn morale_share(&self, t: Thing) -> Option<f32> {
        let Thing::Organization(r) = t else {
            return None;
        };
        let organization = &self.organizations[r];
        (organization.morale_max > 0.0).then_some(organization.morale / organization.morale_max)
    }

    /// Whether `t` is itself in the state the game numbers `state`.
    pub(crate) fn in_trigger_state(&self, t: Thing, state: u32) -> bool {
        let Some(state) = TriggerState::numbered(state) else {
            return false;
        };
        let states = match t {
            _ if state == TriggerState::Dead => return self.dying(t),
            Thing::Unit(u) => self.unit_states(u),
            Thing::Organization(r) => self.organization_states(r),
            Thing::Building(b) => self.building_states(b),
            Thing::Prop(_) => {
                log::debug!("trigger state {} isn't told of {t:?}", state.name());
                return false;
            }
        };
        states.iter().any(|s| s.as_str() == state.name())
    }

    /// Whether `player` sees `t`: a regiment, or one of its units, when it
    /// sees any of the regiment.
    fn sees_thing(&self, player: u32, t: Thing) -> bool {
        match t {
            Thing::Building(b) => self.sees_building(player, b),
            Thing::Prop(p) => self.seen(player, self.props[p].position) == crate::Seen::Visible,
            Thing::Unit(_) | Thing::Organization(_) => self.regiment_of(t).is_some_and(|r| {
                (self.members_seen(&self.sharing_sight(player), r)).contains(&true)
            }),
        }
    }

    /// Whether the ground `t` stands on has been explored by `player` or
    /// its allies: for a regiment, any of its units' ground; for a unit,
    /// its own or, as its regiment, any of theirs.
    fn explored_by(&self, player: u32, t: Thing) -> bool {
        let allies = self.sharing_sight(player);
        let explored = |at: [f32; 2]| self.seen_with(&allies, at) >= crate::Seen::Explored;
        let regiment = |r: usize| {
            let units = self.organizations[r].units.iter();
            units.map(|&u| self.units[u].position).any(explored)
        };
        match t {
            Thing::Organization(r) => regiment(r),
            Thing::Unit(u) => {
                explored(self.units[u].position) || regiment(self.units[u].organization)
            }
            Thing::Building(b) => explored(self.buildings[b].position),
            Thing::Prop(p) => explored(self.props[p].position),
        }
    }

    /// The place among the difficulty levels of the one a parameter gives:
    /// the match's, or one it names.
    fn difficulty(&self, p: Option<&Parameter>) -> Option<usize> {
        let p = p?;
        let level = match (p.source.as_str(), &p.value) {
            ("mi_difficulty_level_map", _) => self.rules.difficulty.clone()?,
            ("mi_difficulty_level_specified", Value::String(n)) => Id::from(n.as_str()),
            _ => return None,
        };
        self.rules.difficulties.iter().position(|d| *d == level)
    }

    /// Carries out the effect `e`, `None` where it did nothing.
    fn carry_out(&mut self, effect: Effect, e: &Element) -> Option<()> {
        let p = &e.parameters;
        let done = match effect {
            Effect::KingdomGainsHero => {
                let k = self.kingdom(p.first())?;
                match hero(p.get(1))? {
                    Some(hero) => self.gain_hero(k, &hero),
                    None => self.gain_random_hero(k),
                }
            }
            Effect::KingdomLosesHero => {
                let k = self.kingdom(p.first())?;
                match hero(p.get(1))? {
                    Some(hero) => self.lose_hero(k, &hero),
                    None => self.lose_random_hero(k),
                }
            }
            Effect::ActorSetExperienceMax => {
                let (k, most) = (self.kingdom(p.first())?, self.number(p.get(2))?);
                let hero = hero(p.get(1))??;
                self.set_hero_experience_max(k, &hero, most)
            }
            Effect::KingdomGainsTechnology => {
                let t = self.property(p.get(1))?;
                let all = p.first().is_some_and(|p| p.source == "mi_kingdom_all");
                let kingdoms: Vec<u32> = match all {
                    true => tgmap::sides(&self.sides.players).map(|k| k.id).collect(),
                    false => self.kingdom(p.first()).into_iter().collect(),
                };
                for &k in &kingdoms {
                    self.gain_taken_back(k, t.clone());
                }
                !kingdoms.is_empty()
            }
            Effect::KingdomLosesTechnology => {
                let (k, t) = (self.kingdom(p.first())?, self.property(p.get(1))?);
                self.lose_given(k, &t);
                true
            }
            Effect::ActorGainsTechnology => {
                let (t, tech) = (self.thing(p.first())?, self.property(p.get(1))?);
                self.gain_own(t, tech);
                true
            }
            Effect::ActorLosesTechnology => {
                let (t, tech) = (self.thing(p.first())?, self.property(p.get(1))?);
                if !self.lose_own(t, &tech) {
                    log::debug!("{t:?} has no copy of {tech} a trigger can take");
                }
                true
            }
            Effect::KingdomMissionWon => {
                self.win(self.kingdom(p.first())?);
                true
            }
            Effect::KingdomMissionLost => {
                self.lose(self.kingdom(p.first())?);
                true
            }
            Effect::SetVariable => {
                let (n, v) = (name(p.first())?, self.number(p.get(1))?);
                if n.is_empty() {
                    return None;
                }
                self.triggers.variables.insert(n.to_string(), v);
                true
            }
            Effect::IncrVariable | Effect::DecrVariable => {
                let by = self.number(p.get(1));
                let sign = if effect == Effect::IncrVariable {
                    1.0
                } else {
                    -1.0
                };
                let (n, by) = (name(p.first())?, by?);
                *self.triggers.variables.get_mut(n)? += sign * by;
                true
            }
            Effect::TriggerActive | Effect::TriggerDeactive => {
                let on = effect == Effect::TriggerActive;
                let id = int(p.first())?;
                let t = self.triggers.list.iter().position(|t| t.id == id)?;
                let now = self.time;
                let switch = &mut self.triggers.switches[t];
                if switch.active == on {
                    return None;
                }
                switch.active = on;
                if on {
                    switch.activated = now;
                }
                true
            }
            Effect::ActorModifyMorale => {
                let (t, by) = (self.thing(p.first())?, self.number(p.get(1))?);
                self.modify_morale(t, by)
            }
            Effect::ActorGainsExperience => {
                let (t, amount) = (self.thing(p.first())?, self.number(p.get(1))?);
                // Only a regiment itself takes it, though naming anything is
                // success.
                if let Thing::Organization(r) = t {
                    self.gain_experience(r, amount);
                }
                true
            }
            Effect::GlobalSetSunColors => {
                let sun =
                    name(p.first()).filter(|&sun| self.rules.suns.contains_key(&Id::from(sun)))?;
                self.triggers.suns.push(SunChange {
                    sun: Id::from(sun),
                    at: self.time,
                    seconds: self.number(p.get(1)).unwrap_or(0.0).max(0.0),
                });
                true
            }
            Effect::GlobalAdjustSunDimmer => {
                let value = self.number(p.first())?;
                let seconds = self.number(p.get(1)).unwrap_or(0.0).max(0.0);
                let at = self.time;
                (self.triggers.dimmers).push(DimmerChange { value, at, seconds });
                true
            }
            Effect::GameSpeedSet => {
                self.triggers.speed = Some(self.number(p.first()).filter(|&v| v > 0.0)?);
                true
            }
            Effect::GameCounterShow => {
                let seconds = self.number(p.first()).filter(|&s| s > 0.0)?;
                let at = self.time;
                self.triggers.counter = Some(Counter { at, seconds });
                true
            }
            Effect::GameCounterHide => {
                self.triggers.counter = None;
                true
            }
            Effect::CameraPansToCameraOverTime => {
                let pace = match int(p.get(3)) {
                    Some(eased) if eased != 0 => Pace::Eased,
                    _ => Pace::Steady,
                };
                let seconds = self.number(p.get(2)).unwrap_or(0.0);
                let (k, to) = (self.kingdom(p.first()), views::camera(p.get(1)));
                self.move_view(k, to, seconds, pace)
            }
            Effect::CameraPansToCameraOverTimeInRealtime => {
                let seconds = self.number(p.get(2)).unwrap_or(0.0);
                let (k, to) = (self.kingdom(p.first()), views::camera(p.get(1)));
                self.move_view(k, to, seconds, Pace::RealTime)
            }
            Effect::CameraReturnsToDefaultOverTime => {
                let seconds = self.number(p.get(2)).unwrap_or(0.0);
                let to = crate::making::location(p.get(1)).map(View::Default);
                self.move_view(self.kingdom(p.first()), to, seconds, Pace::Steady)
            }
            Effect::GlobalToggleLetterbox | Effect::GlobalToggleScreenfade => {
                let slide = self.slide(p.first(), self.number(p.get(1)))?;
                match effect {
                    Effect::GlobalToggleLetterbox => self.triggers.letterbox = Some(slide),
                    _ => self.triggers.screenfade = Some(slide),
                }
                true
            }
            Effect::DisplayBannerTextFade => {
                let banner = BannerText {
                    text: name(p.first())?.to_string(),
                    seconds: self.number(p.get(1)).unwrap_or(0.0),
                    at: self.time,
                };
                self.triggers.banners.push(banner);
                true
            }
            // A line naming nothing plays nothing, but is carried out.
            Effect::PlaySpeech => {
                let line = name(p.first())?;
                if !line.is_empty() {
                    let at = self.time;
                    let audio = Id::from(line);
                    self.triggers.speech.push(Speech { audio, at });
                }
                true
            }
            Effect::GlobalToggleCutsceneMode => {
                self.triggers.cutscene = int(p.first())? != 0;
                true
            }
            Effect::KingdomEnableDefaultVictoryCondition => {
                let (k, on) = (self.kingdom(p.first())?, int(p.get(1))?);
                self.set_default_defeat(k, on != 0);
                true
            }
            Effect::KingdomGainsValuePrimaryResource => {
                let (k, v) = (self.kingdom(p.first())?, self.number(p.get(1))?);
                let had = self.stockpile(k);
                self.set_stockpile(k, had + v);
                true
            }
            Effect::KingdomGainsObjective => {
                let (k, n) = (self.kingdom(p.first())?, name(p.get(1))?);
                self.give_objective(k, n)
            }
            Effect::KingdomLosesObjective => {
                let (k, n) = (self.kingdom(p.first())?, name(p.get(1))?);
                self.take_objective(k, n)
            }
            Effect::ObjectiveCompleteForKingdom
            | Effect::ObjectiveFailedForKingdom
            | Effect::ObjectiveIncompleteForKingdom => {
                let standing = match effect {
                    Effect::ObjectiveCompleteForKingdom => Standing::Completed,
                    Effect::ObjectiveFailedForKingdom => Standing::Failed,
                    _ => Standing::Active,
                };
                let (n, k) = (name(p.first())?, self.kingdom(p.get(1))?);
                self.settle_objective(k, n, standing)
            }
            Effect::EffectUiScriptListen => {
                let command = name(p.first()).filter(|c| !c.is_empty())?;
                let on = int(p.get(1))?;
                let command = command.to_lowercase();
                // Stopping fails for what wasn't listened for.
                match on != 0 {
                    true => {
                        self.triggers.listening.insert(command);
                        true
                    }
                    false => self.triggers.listening.remove(&command),
                }
            }
            Effect::ActorTransferControlToKingdom => {
                let (t, k) = (self.thing(p.first())?, self.kingdom(p.get(1))?);
                self.transfer(t, k)
            }
            Effect::ObjectDestroyed => self.destroy_thing(self.thing(p.first())?),
            Effect::ObjectRemoved => self.remove_thing(self.thing(p.first())?),
            Effect::ActorCreateNamed
            | Effect::UnitCreateNamed
            | Effect::OrganizationCreateNamed
            | Effect::BuildingCreateNamed => {
                let template = crate::making::made_template(p.first());
                let owner = self.kingdom(p.get(1));
                let at = crate::making::location(p.get(2));
                let name = name(p.get(3)).unwrap_or_default();
                self.make_named(&template?, owner?, at?, name)
            }
            Effect::ActorCreateTransportedNamed => {
                let template = crate::making::made_template(p.first())?;
                let owner = self.kingdom(p.get(1))?;
                let from = crate::making::location(p.get(2))?;
                let to = crate::making::location(p.get(3))?;
                let name = name(p.get(4)).unwrap_or_default();
                if !name.is_empty() && self.name_taken(name) {
                    return None;
                }
                let brought = match self.rules.airlifts.contains_key(&template) {
                    true => self.fly_in_named(owner, &template, from, to, name),
                    false => self.sail_in_named(owner, &template, from, to, name),
                };
                if !brought {
                    log::debug!("triggers can't bring {template} in from {from:?}");
                }
                brought
            }
            Effect::TeamCommandFlareOnPosition | Effect::TeamCommandFlareOnActor => {
                let template = Id::from(name(p.first())?);
                let k = self.kingdom(p.get(1))?;
                let aimed = match effect {
                    Effect::TeamCommandFlareOnPosition => {
                        crate::FlareAim::Place(crate::making::location(p.get(2))?)
                    }
                    _ => crate::FlareAim::Thing(self.piece_of(self.thing(p.get(2))?)?),
                };
                let seconds = self.number(p.get(3))?;
                self.flare_by_trigger(k, &template, aimed, seconds)
            }
            Effect::AbilityUsedByKingdomFromLocationAtLocation => {
                let operation = name(p.first()).filter(|o| !o.is_empty())?;
                let k = self.kingdom(p.get(1))?;
                let from = crate::making::location(p.get(2))?;
                let at = crate::making::location(p.get(3))?;
                self.operate_by_trigger(k, &Id::from(operation), from, at)
            }
            Effect::PlayCutscene => {
                let video = name(p.first()).filter(|v| !v.is_empty())?.to_string();
                self.triggers.playing.push(video.clone());
                self.show(Scripted::Cutscene(video))
            }
            Effect::PlaySound | Effect::PlaySoundAtLocation => {
                let audio = Id::from(name(p.first())?);
                if !self.rules.sounds.contains(&audio) {
                    return None;
                }
                let at = match effect {
                    Effect::PlaySound => None,
                    _ => Some(crate::making::location(p.get(1))?),
                };
                self.show(Scripted::Sound { audio, at })
            }
            Effect::VfxAtLocation | Effect::VfxAtLocationWithRotation => {
                let vfx = Id::from(name(p.first())?);
                if !self.rules.vfx.contains(&vfx) {
                    return None;
                }
                let at = crate::making::location(p.get(1))?;
                let degrees = match effect {
                    Effect::VfxAtLocation => 0.0,
                    _ => self.number(p.get(2))?,
                };
                self.show(Scripted::Vfx { vfx, at, degrees })
            }
            Effect::FlashActor => {
                let (organization, things) = match self.thing(p.first())? {
                    Thing::Organization(r) => (
                        Some(r),
                        self.survivors(r).map(crate::Target::Unit).collect(),
                    ),
                    Thing::Unit(u) => (None, vec![crate::Target::Unit(u)]),
                    Thing::Building(b) => (None, vec![crate::Target::Building(b)]),
                    Thing::Prop(_) => (None, Vec::new()),
                };
                self.show(Scripted::Flash {
                    organization,
                    things,
                })
            }
            Effect::FlashUiButton => {
                let command = name(p.first()).filter(|c| !c.is_empty())?;
                self.show(Scripted::FlashButton(command.to_string()))
            }
            Effect::ActorPerformsAnimation => {
                // A lone unit is named by its organization's id too. Only
                // men, which have characters, play animations.
                let u = match self.thing(p.first())? {
                    Thing::Unit(u) => u,
                    Thing::Organization(r) if self.lone(r) => {
                        *self.organizations[r].units.first()?
                    }
                    _ => return None,
                };
                let animation = Id::from(name(p.get(1)).filter(|a| !a.is_empty())?);
                let lengths = self.rules.animations.get(&self.units[u].template)?;
                let &length = lengths.get(&animation)?;
                self.perform(u, &animation, length);
                let thing = crate::Target::Unit(u);
                self.show(Scripted::Animation { thing, animation })
            }
            Effect::ChangeWeather => {
                let weather = Id::from(name(p.first())?);
                self.show(Scripted::Weather(weather))
            }
            Effect::KingdomDisplayMessage => {
                // Given no side, it's for everyone.
                let player = match p.first() {
                    Some(k) if k.source != "mi_kingdom_all" => Some(self.kingdom(Some(k))?),
                    _ => None,
                };
                let text = name(p.get(1)).filter(|t| !t.is_empty())?.to_string();
                self.notices.push(Notice::Message { player, text });
                true
            }
            Effect::ActorMovesToLocation => {
                let pace = self.number(p.get(2)).unwrap_or(0.0);
                let (t, to) = (self.thing(p.first())?, crate::making::location(p.get(1))?);
                self.move_by_trigger(t, to, pace)
            }
            // Carried out or refused, the order's been given.
            Effect::ActorPerformsCommandOnActor => {
                let (t, c, on) = (
                    self.thing(p.first())?,
                    name(p.get(1))?,
                    self.thing(p.get(2))?,
                );
                self.order_named_by_trigger(t, c, Aim::On(on));
                true
            }
            Effect::ActorPerformsCommandAtLocation => {
                let at = crate::making::location(p.get(2));
                let (t, c) = (self.thing(p.first())?, name(p.get(1))?);
                self.order_named_by_trigger(t, c, Aim::At(at?));
                true
            }
            Effect::KingdomActorsInAreaMoveToLocation => {
                let area = self.area_in(p.get(1));
                let to = crate::making::location(p.get(2));
                let (k, area, to) = (self.kingdom(p.first())?, area?, to?);
                let inside = self.triggers.inside.get(area).cloned().unwrap_or_default();
                self.move_all_by_trigger(k, &inside, to);
                true
            }
            Effect::ActorsLock => {
                self.lock_all();
                true
            }
            Effect::ActorsUnlock => {
                self.triggers.locks.things.clear();
                true
            }
            Effect::SaiDisabledForKingdom | Effect::SaiEnabledForKingdom => {
                let k = self.kingdom(p.first())?;
                self.set_side_computer_control(k, effect == Effect::SaiEnabledForKingdom);
                true
            }
            Effect::SaiDisabledForActor | Effect::SaiEnabledForActor => {
                let t = self.thing(p.first())?;
                self.set_thing_computer_control(t, effect == Effect::SaiEnabledForActor);
                true
            }
        };
        done.then_some(())
    }

    /// Shows or plays `scripted` for every player.
    fn show(&mut self, scripted: Scripted) -> bool {
        let at = self.time;
        self.triggers.shown.push(Shown { scripted, at });
        true
    }

    /// The property a parameter names, of those the game defines.
    fn property(&self, p: Option<&Parameter>) -> Option<Id> {
        technology(p).filter(|t| self.rules.properties.contains_key(t))
    }

    /// Gives a side the map's objective `name`, active.
    fn give_objective(&mut self, player: u32, name: &str) -> bool {
        let defined = self.triggers.objectives.iter().find(|o| o.name == name);
        let Some(objective) = defined.cloned() else {
            return false;
        };
        let sorted = self.rules.sort_objectives;
        let held = self.objectives.entry(player).or_default();
        held.give(&objective.name, &objective.text, objective.primary, sorted);
        self.tell_objective(
            player,
            objective.text,
            objective.primary,
            Some(Standing::Active),
        );
        true
    }

    /// Tells `player` of a change to its objective reading `text`: that
    /// it stands as `standing` now, or with none, that it's gone.
    fn tell_objective(
        &mut self,
        player: u32,
        text: String,
        primary: bool,
        standing: Option<Standing>,
    ) {
        (self.notices).push(Notice::Objective {
            player,
            text,
            primary,
            standing,
        });
    }

    /// Takes the objective `name` from a side that holds it.
    fn take_objective(&mut self, player: u32, name: &str) -> bool {
        let taken = self.objectives.get_mut(&player).and_then(|o| o.take(name));
        let Some(objective) = taken else {
            return false;
        };
        self.tell_objective(player, objective.text, objective.primary, None);
        true
    }

    /// Sets where an objective a side holds stands.
    fn settle_objective(&mut self, player: u32, name: &str, standing: Standing) -> bool {
        let held = self.objectives.get_mut(&player);
        let Some(objective) = held.and_then(|o| o.settle(name, standing)).cloned() else {
            return false;
        };
        self.tell_objective(player, objective.text, objective.primary, Some(standing));
        true
    }

    /// Hands `t` to side `k` as a capture would, though it isn't heard or
    /// told of as one: a unit with its regiment, and an unpacked HQ's
    /// building and regiment together, as they're one thing.
    pub(crate) fn transfer(&mut self, t: Thing, k: u32) -> bool {
        if let Thing::Prop(p) = t {
            let template = &self.props[p].template;
            if !self.rules.props.get(template).is_some_and(|t| t.ownable) {
                return false;
            }
            self.props[p].owner = Some(k);
            return true;
        }
        let r = self.regiment_of(t);
        let building = match t {
            Thing::Building(b) => Some(b),
            _ => r.and_then(|r| self.organizations[r].unpacked_into),
        };
        if r.is_none() && building.is_none() {
            return false;
        }
        if let Some(b) = building {
            self.hand_over(b, k);
        }
        if let Some(r) = r {
            self.change_side(r, k);
        }
        true
    }

    /// Has `t` die as if killed, crediting no one; false for one already
    /// dead.
    fn destroy_thing(&mut self, t: Thing) -> bool {
        if self.dying(t) {
            return false;
        }
        // Whatever last hit it keeps the credit, as for any death.
        match t {
            Thing::Unit(u) => self.kill(u),
            Thing::Organization(r) => self.destroy(r),
            // Brought down as in a fight, with no one to take it.
            Thing::Building(b) => self.fall(b, None),
            Thing::Prop(p) => return self.destroy_prop(p),
        }
        true
    }

    /// Takes `t` off the map at once, without its dying, or with its
    /// remains if it's died; false for one already gone.
    fn remove_thing(&mut self, t: Thing) -> bool {
        let now = self.time;
        let units = match t {
            Thing::Unit(u) => vec![u],
            Thing::Organization(r) => {
                if let Some(hq) = self.packed_hq(r) {
                    self.detach_all(hq);
                }
                let organization = &mut self.organizations[r];
                organization.engaged.clear();
                organization.task.guard = None;
                organization.units.clone()
            }
            Thing::Building(b) => {
                if !self.building_on_map(b) {
                    return false;
                }
                self.remove(b, State::Sold(now));
                return true;
            }
            Thing::Prop(p) => return self.remove_prop(p),
        };
        let mut removed = false;
        for u in units {
            if !self.unit_on_map(u) {
                continue;
            }
            let unit = &mut self.units[u];
            match unit.alive() {
                true => removed |= unit.disband(now),
                false => {
                    unit.left = Some(crate::Left::Disbanded(now));
                    removed = true;
                }
            }
        }
        removed
    }

    /// Adds `by` to the morale of the regiment `t` is or is in.
    fn modify_morale(&mut self, t: Thing, by: f32) -> bool {
        let regiment = self.regiment_of(t);
        // One killed during this pass can still gain, but not lose.
        let there = |r: usize| {
            self.organization_on_map(r) || (by > 0.0 && self.last_died(r) == Some(self.time))
        };
        let has = |r: usize| self.organizations[r].morale_max > 0.0 && there(r);
        let Some(r) = regiment.filter(|&r| has(r)) else {
            return false;
        };
        if by > 0.0 {
            self.gain_morale(r, by);
        } else if by < 0.0 {
            self.lose_morale(r, -by, false);
        }
        by != 0.0
    }

    /// The thing a parameter names, by its id or its name while it's on
    /// the map, or as the trigger's event thing or condition thing.
    fn thing(&self, p: Option<&Parameter>) -> Option<Thing> {
        let p = p?;
        match (p.source.as_str(), &p.value) {
            ("mi_actor_event", _) => self.triggers.event_thing,
            ("mi_actor_condition", _) => self.triggers.condition_thing,
            ("mi_actor_id", Value::Int(id)) => self.found_by_id(*id),
            // The one that came into being last, if it's still there.
            ("mi_actor_named", Value::String(n)) => (self.triggers.names.iter().rev())
                .find(|(name, _)| name.eq_ignore_ascii_case(n))
                .and_then(|&(_, id)| self.found_by_id(id)),
            _ => None,
        }
    }

    /// The thing a condition's parameter names, which becomes the
    /// condition thing.
    fn pick_thing(&mut self, p: Option<&Parameter>) -> Option<Thing> {
        let thing = self.thing(p);
        let named =
            p.is_some_and(|p| matches!(p.source.as_str(), "mi_actor_id" | "mi_actor_named"));
        if named && thing.is_some() {
            self.triggers.condition_thing = thing;
        }
        thing
    }

    /// The side a parameter names, which becomes the event or the condition
    /// kingdom when an event's or a condition's names it.
    fn pick_kingdom(&mut self, p: Option<&Parameter>, role: Role) -> Option<u32> {
        let k = self.kingdom(p);
        let named =
            p.is_some_and(|p| matches!(p.source.as_str(), "mi_kingdom_named" | "mi_kingdom_id"));
        if let (true, Some(k)) = (named, k) {
            match role {
                Role::Event => self.triggers.event_kingdom = Some(k),
                Role::Condition => self.triggers.condition_kingdom = Some(k),
            }
        }
        k
    }

    /// The thing on the map with the map id `id`, or a building taken off
    /// that a side still remembers.
    pub(crate) fn by_id(&self, id: u32) -> Option<Thing> {
        let organization = (0..self.organizations.len())
            .find(|&r| self.organizations[r].id == id && self.organization_on_map(r));
        let unit =
            || (0..self.units.len()).find(|&u| self.units[u].id == id && self.unit_on_map(u));
        let building = || {
            (0..self.buildings.len())
                .find(|&b| self.buildings[b].id == id && self.building_exists(b))
        };
        let prop =
            || (0..self.props.len()).find(|&p| self.props[p].id == id && self.props[p].there());
        (organization.map(Thing::Organization))
            .or_else(|| unit().map(Thing::Unit))
            .or_else(|| building().map(Thing::Building))
            .or_else(|| prop().map(Thing::Prop))
    }

    /// The thing triggers find by the map id `id`: one still in the world,
    /// dying or not, until it's taken off the map, or a building a side
    /// still remembers. A regiment leaves with its last unit's death, but
    /// one killed during this pass is found by the pass's later triggers;
    /// a unit standing alone is there while its unit is.
    pub(crate) fn found_by_id(&self, id: u32) -> Option<Thing> {
        self.by_id(id).or_else(|| {
            (0..self.organizations.len())
                .find(|&r| {
                    let organization = &self.organizations[r];
                    let dying_alone =
                        || self.lone(r) && organization.units.iter().any(|&u| self.unit_on_map(u));
                    organization.id == id && (self.last_died(r) == Some(self.time) || dying_alone())
                })
                .map(Thing::Organization)
        })
    }

    /// When the last of the organization at `r`'s members died, if all
    /// have.
    fn last_died(&self, r: usize) -> Option<f32> {
        let members = self.organizations[r].units.iter();
        members
            .map(|&u| self.units[u].died)
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .reduce(f32::max)
    }

    /// The thing `p` names, or else one it names that's gone, as
    /// `actor_destroys_actor` looks for what was destroyed.
    fn thing_or_gone(&self, p: Option<&Parameter>) -> Option<Thing> {
        let gone = |id: u32| {
            let organization = (0..self.organizations.len())
                .find(|&r| self.organizations[r].id == id)
                .map(Thing::Organization);
            let unit = || {
                (0..self.units.len())
                    .find(|&u| self.units[u].id == id)
                    .map(Thing::Unit)
            };
            let building = || {
                (0..self.buildings.len())
                    .find(|&b| self.buildings[b].id == id)
                    .map(Thing::Building)
            };
            organization.or_else(unit).or_else(building)
        };
        self.thing(p)
            .or_else(|| match (p?.source.as_str(), &p?.value) {
                ("mi_actor_id", Value::Int(id)) => gone(*id),
                ("mi_actor_named", Value::String(n)) => (self.triggers.names.iter().rev())
                    .filter(|(name, _)| name.eq_ignore_ascii_case(n))
                    .find_map(|&(_, id)| gone(id)),
                _ => None,
            })
    }

    /// The area a parameter names by id.
    fn area_in(&self, p: Option<&Parameter>) -> Option<usize> {
        self.area(int(p)?)
    }

    /// The number a parameter gives: stored, or a variable's.
    fn number(&self, p: Option<&Parameter>) -> Option<f32> {
        let p = p?;
        Some(match (p.source.as_str(), &p.value) {
            ("mi_int", Value::Int(n)) => *n as i32 as f32,
            ("mi_fixed", Value::Float(f)) => *f,
            ("mi_variable", Value::String(n)) => {
                self.triggers.variables.get(n).copied().unwrap_or(0.0)
            }
            _ => 0.0,
        })
    }

    /// The side a parameter names, by its kingdom's name or id.
    fn kingdom(&self, p: Option<&Parameter>) -> Option<u32> {
        let p = p?;
        let players = &self.sides.players;
        match (p.source.as_str(), &p.value) {
            ("mi_kingdom_named", Value::String(n)) => players
                .iter()
                .find(|k| k.name.eq_ignore_ascii_case(n))
                .map(|k| k.id),
            ("mi_kingdom_id", Value::Int(id)) => self.sides.player(*id).map(|k| k.id),
            ("mi_kingdom_event", _) => self.triggers.event_kingdom,
            ("mi_kingdom_condition", _) => self.triggers.condition_kingdom,
            _ => None,
        }
    }
}

/// What picked a parameter's kingdom, which decides what remembers it.
#[derive(Clone, Copy)]
enum Role {
    Event,
    Condition,
}

/// Declares the states a trigger can test, in the game's numbering, with
/// the id each has in the data.
macro_rules! states {
    ($($variant:ident = $name:literal,)*) => {
        /// A state a trigger can test a thing is in.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum TriggerState {
            $($variant),*
        }

        impl TriggerState {
            const ALL: &[TriggerState] = &[$(Self::$variant),*];

            /// The state the game numbers `n`, if it numbers one so.
            fn numbered(n: u32) -> Option<Self> {
                Self::ALL.get(n as usize).copied()
            }

            /// Its id, e.g. `mind_resting`.
            fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),*
                }
            }
        }
    };
}

states! {
    MindAttacking = "mind_attacking",
    MindBombard = "mind_bombard",
    MindBuilding = "mind_building",
    MindChasing = "mind_chasing",
    MindEngaged = "mind_engaged",
    MindExhausted = "mind_exhausted",
    MindGuarding = "mind_guarding",
    MindJoining = "mind_joining",
    MindMoving = "mind_moving",
    MindReattaching = "mind_reattaching",
    MindRegrouping = "mind_regrouping",
    MindRepairing = "mind_repairing",
    MindResting = "mind_resting",
    MindRetreating = "mind_retreating",
    MindRouting = "mind_routing",
    MindReforming = "mind_reforming",
    MindExploring = "mind_exploring",
    MindRampaging = "mind_rampaging",
    MindRazing = "mind_razing",
    OutOfSupply = "out_of_supply",
    UnderSiege = "under_siege",
    Construction = "construction",
    OrganizationEntrenched = "organization_entrenched",
    Dead = "dead",
    Falling = "falling",
    StructurePacking = "structure_packing",
    StructureUnpacking = "structure_unpacking",
    StructureNormal = "structure_normal",
    StructureResearching = "structure_researching",
    StructureUpgrading = "structure_upgrading",
    StructureRazing = "structure_razing",
    StructureRecruiting = "structure_recruiting",
    ActiveConstruction = "active_construction",
    Summoning = "summoning",
    Unpacked = "unpacked",
    MindPacking = "mind_packing",
    MindUnpacking = "mind_unpacking",
    MissingPrimary = "missing_primary",
    Unloading = "unloading",
    Disabled = "disabled",
    Targeted = "targeted",
    HqAttached = "hq_attached",
}

/// The game's number for the state `id`, as triggers name it.
pub(crate) fn state_number(id: &str) -> Option<usize> {
    (TriggerState::ALL.iter()).position(|s| s.name().eq_ignore_ascii_case(id))
}

/// The template a parameter names, or none for any.
fn template(p: Option<&Parameter>) -> Option<Option<Id>> {
    match p.map(|p| (p.source.as_str(), &p.value))? {
        ("mi_actor_data_named", Value::String(n)) => Some(Some(Id::from(n.as_str()))),
        ("mi_actor_data_any", _) => Some(None),
        _ => None,
    }
}

/// The hero a parameter names, or none for one picked at random; nothing
/// where it does neither.
fn hero(p: Option<&Parameter>) -> Option<Option<Id>> {
    match p.map(|p| (p.source.as_str(), &p.value))? {
        ("mi_hero_named", Value::String(n)) => Some(Some(Id::from(n.as_str()))),
        ("mi_hero_random", _) => Some(None),
        _ => None,
    }
}

/// The technology a parameter names.
fn technology(p: Option<&Parameter>) -> Option<Id> {
    match p.map(|p| (p.source.as_str(), &p.value))? {
        ("mi_technology", Value::String(n)) if !n.is_empty() => Some(Id::from(n.as_str())),
        _ => None,
    }
}

/// The whole number a parameter gives.
fn int(p: Option<&Parameter>) -> Option<u32> {
    match p?.value {
        Value::Int(n) => Some(n),
        _ => None,
    }
}

/// Whether a parameter stands for any actor rather than naming one.
fn any_actor(p: Option<&Parameter>) -> bool {
    p.is_some_and(|p| p.source == "mi_actor_any")
}

/// The name a parameter gives.
fn name(p: Option<&Parameter>) -> Option<&str> {
    match &p?.value {
        Value::String(n) => Some(n),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use tgmap::triggers::{Element, Parameter, Trigger, Value};

    impl World {
        /// [`World::carry_out`] for an effect read from its name.
        fn run_effect(&mut self, e: &Element) -> Option<()> {
            self.carry_out(super::Effect::parse(&e.name)?, e)
        }

        /// [`World::condition_holds`] for a condition read from its name.
        fn test_condition(&mut self, t: usize, c: &Element) -> bool {
            super::Condition::parse(&c.name).is_some_and(|k| self.condition_holds(t, k, c))
        }

        /// [`World::heard`] for an event read from its name.
        fn hear_event(&mut self, e: &Element) -> Option<Vec<Thing>> {
            self.heard(super::Event::parse(&e.name)?, e)
        }
    }

    use super::{Happening, Scripted, Triggers};
    use crate::experience::regiment_tests::veterans;
    use crate::heroes::tests::pool;
    use crate::targets::Thing;
    use crate::testing::{at_war, battle, soldier};
    use crate::testing::{move_to, run, run_until};
    use crate::{Notice, Outcome, Pace, View, World};
    use tgdata::Id;

    fn parameter(kind: &str, source: &str, value: Value) -> Parameter {
        Parameter {
            kind: kind.into(),
            source: source.into(),
            set: true,
            value,
            text: None,
        }
    }

    fn element(name: &str, parameters: Vec<Parameter>) -> Element {
        Element {
            version: 0,
            name: name.into(),
            id: 0,
            parameters,
        }
    }

    fn trigger(
        id: u32,
        active: bool,
        repeats: bool,
        conditions: Vec<Element>,
        effects: Vec<Element>,
    ) -> Trigger {
        Trigger {
            id,
            all_conditions: true,
            active,
            repeats,
            activation_time: 0.0,
            name: format!("trigger {id}"),
            comment: String::new(),
            next_element: 0,
            events: Vec::new(),
            conditions,
            effects,
        }
    }

    fn kingdom(id: u32) -> Parameter {
        parameter("ma_kingdom", "mi_kingdom_id", Value::Int(id))
    }

    fn int(n: i32) -> Parameter {
        parameter("ma_value", "mi_int", Value::Int(n as u32))
    }

    fn at_least() -> Parameter {
        parameter("ma_compare", "mi_compare", Value::Int(3))
    }

    fn variable(name: &str) -> Parameter {
        parameter("ma_variable", "mi_variable", Value::String(name.into()))
    }

    fn after(seconds: i32) -> Element {
        element("activation_time", vec![at_least(), int(seconds)])
    }

    fn incr(name: &str) -> Element {
        element("incr_variable", vec![variable(name), int(1)])
    }

    fn with(mut w: World, triggers: Vec<Trigger>, variables: &[(&str, f32)]) -> World {
        let section = tgmap::Triggers {
            version: 0,
            next_id: 0,
            triggers,
            variables: variables.iter().map(|&(n, v)| (n.to_string(), v)).collect(),
            legacy: None,
            unused_strings: None,
        };
        w.triggers = Triggers::new(Some(&section));
        w
    }

    fn count(w: &World, name: &str) -> f32 {
        w.triggers.variables.get(name).copied().unwrap_or(-1.0)
    }

    #[test]
    fn a_map_init_trigger_runs_once_on_the_first_tick() {
        let random = parameter("ma_hero", "mi_hero_random", Value::Int(0));
        let named = parameter("ma_kingdom", "mi_kingdom_named", Value::String("P2".into()));
        let gains = |k: Parameter| element("kingdom_gains_hero", vec![k, random.clone()]);
        let init = trigger(
            1,
            true,
            false,
            Vec::new(),
            vec![gains(kingdom(1)), gains(kingdom(1)), gains(named)],
        );
        let mut w = with(pool(), vec![init], &[]);
        w.sides.players[1].name = "P2".into();
        assert!(w.heroes(1).is_empty());
        w.tick();
        assert_eq!(w.heroes(1).len(), 2);
        assert_eq!(w.heroes(2).len(), 1);
        assert!(!w.triggers.switches[0].active);
        run(&mut w, 5.0);
        assert_eq!(w.heroes(1).len(), 2);
    }

    #[test]
    fn a_repeating_trigger_fires_every_so_often_from_its_last_firing() {
        let every = trigger(1, true, true, vec![after(5)], vec![incr("n")]);
        let mut w = with(pool(), vec![every], &[("n", 0.0)]);
        run(&mut w, 4.9);
        assert_eq!(count(&w, "n"), 0.0);
        run(&mut w, 0.1);
        assert_eq!(count(&w, "n"), 1.0);
        run(&mut w, 5.0);
        assert_eq!(count(&w, "n"), 2.0);
    }

    #[test]
    fn a_trigger_counts_its_runs_and_when_it_last_ran() {
        let every = trigger(1, true, true, vec![after(5)], vec![incr("n")]);
        let mut w = with(pool(), vec![every], &[("n", 0.0)]);
        run(&mut w, 4.9);
        assert_eq!(w.triggers.switches[0].runs, 0);
        assert_eq!(w.triggers.switches[0].last_ran, None);
        run(&mut w, 5.1);
        let ran = w.triggers.switches[0];
        assert_eq!(ran.runs, 2);
        assert!(
            ran.last_ran.is_some_and(|at| (at - 10.0).abs() < 0.1),
            "{ran:?}"
        );
    }

    #[test]
    fn conditions_hold_all_or_any_and_compare_variables() {
        let small = element(
            "value_compare_value",
            vec![variable("n"), at_least(), int(2)],
        );
        let never = element(
            "value_compare_value",
            vec![variable("n"), at_least(), int(99)],
        );
        let mut all = trigger(
            1,
            true,
            true,
            vec![small.clone(), never.clone()],
            vec![incr("all")],
        );
        all.all_conditions = true;
        let mut any = trigger(2, true, true, vec![small, never], vec![incr("any")]);
        any.all_conditions = false;
        let mut w = with(
            pool(),
            vec![all, any],
            &[("n", 2.0), ("all", 0.0), ("any", 0.0)],
        );
        w.tick();
        assert_eq!((count(&w, "all"), count(&w, "any")), (0.0, 1.0));
        // Incrementing a variable there isn't does nothing.
        assert_eq!(count(&w, "missing"), -1.0);
    }

    #[test]
    fn a_trigger_switched_on_later_in_the_list_is_tested_that_tick() {
        let switch_on = element(
            "trigger_active",
            vec![parameter("ma_trigger", "mi_trigger", Value::Int(2))],
        );
        let first = trigger(1, true, false, Vec::new(), vec![switch_on.clone()]);
        let second = trigger(2, false, false, Vec::new(), vec![incr("n")]);
        let mut w = with(pool(), vec![first, second], &[("n", 0.0)]);
        w.tick();
        assert_eq!(count(&w, "n"), 1.0);
        assert!(!w.triggers.switches[1].active);
    }

    #[test]
    fn triggers_give_and_take_technologies_one_grant_at_a_time() {
        let radar = || {
            parameter(
                "ma_technology",
                "mi_technology",
                Value::String("radar".into()),
            )
        };
        let all = parameter("ma_kingdom", "mi_kingdom_all", Value::Int(0));
        let gains = |k: Parameter| element("kingdom_gains_technology", vec![k, radar()]);
        let loses = |k: Parameter| element("kingdom_loses_technology", vec![k, radar()]);
        let has = |k: u32| element("kingdom_has_technology", vec![kingdom(k), radar()]);
        let start = trigger(
            1,
            true,
            false,
            Vec::new(),
            vec![gains(kingdom(1)), gains(all)],
        );
        // Each loses one grant: player 1 keeps its other, and player 2's
        // start technology is never taken.
        let once = vec![
            loses(kingdom(1)),
            loses(kingdom(2)),
            loses(kingdom(2)),
            incr("n"),
        ];
        let lose = trigger(2, true, false, vec![has(1), has(2)], once);
        let last = trigger(3, true, false, vec![after(1)], vec![loses(kingdom(1))]);
        let mut w = with(pool(), vec![start, lose, last], &[("n", 0.0)]);
        w.rules.properties.insert(Id::from("radar"), true);
        w.grant(2, Id::from("radar"));
        w.sides.players[2].barred.push(Id::from("radar"));
        w.tick();
        assert_eq!(count(&w, "n"), 1.0);
        assert!(w.holds(1, &Id::from("radar")) && w.holds(2, &Id::from("radar")));
        assert!(!w.holds(3, &Id::from("radar")), "barred");
        let told = |w: &World, lost: bool| {
            (w.notices.iter())
                .filter(|n| match n {
                    Notice::Gained { player: 1, .. } => !lost,
                    Notice::TechnologyLost { player: 1, .. } => lost,
                    Notice::Gained { .. } | Notice::TechnologyLost { .. } => panic!("{n:?}"),
                    _ => false,
                })
                .count()
        };
        assert_eq!((told(&w, false), told(&w, true)), (1, 0));
        run(&mut w, 1.0);
        assert!(!w.holds(1, &Id::from("radar")));
        assert_eq!(told(&w, true), 1);
    }

    #[test]
    fn a_condition_tests_what_template_a_thing_is() {
        let is = |t: &str| {
            let template = parameter(
                "ma_actor_data",
                "mi_actor_data_named",
                Value::String(t.into()),
            );
            element("actor_is_type_actor_data", vec![actor_id(1), template])
        };
        let mut w = foes();
        assert_eq!(w.organizations[0].id, 1);
        let squad = w.organizations[0].template.to_string();
        assert!(w.test_condition(0, &is(&squad)));
        assert!(!w.test_condition(0, &is("ger_depot_oil")));
    }

    #[test]
    fn technologies_must_name_a_property_and_restrictions_bar_only_technologies() {
        let gains = |t: &str| element("kingdom_gains_technology", vec![kingdom(1), tech(t)]);
        let mut w = with(pool(), vec![], &[]);
        w.rules.properties.insert(Id::from("radar"), true);
        w.rules.properties.insert(Id::from("veteran"), false);
        let barred = &mut w.sides.players[0].barred;
        barred.extend([Id::from("radar"), Id::from("veteran")]);
        assert!(w.run_effect(&gains("nothing")).is_none());
        assert!(!w.holds(1, &Id::from("nothing")));
        // Barred, but carried out.
        assert!(w.run_effect(&gains("radar")).is_some());
        assert!(!w.holds(1, &Id::from("radar")));
        assert!(w.run_effect(&gains("veteran")).is_some());
        assert!(w.holds(1, &Id::from("veteran")));
        let actor = element("actor_gains_technology", vec![actor_id(1), tech("nothing")]);
        assert!(w.run_effect(&actor).is_none());
    }

    #[test]
    fn a_trigger_can_win_a_side_the_match() {
        let won = element("kingdom_mission_won", vec![kingdom(2)]);
        let mut w = with(
            pool(),
            vec![trigger(1, true, false, vec![after(1)], vec![won])],
            &[],
        );
        run(&mut w, 0.5);
        assert_eq!(w.outcome(2), Outcome::Playing);
        run(&mut w, 0.5);
        assert_eq!(w.outcome(2), Outcome::Won);
    }

    #[test]
    fn variables_go_down_and_need_a_name_to_be_set() {
        let set = |n: &str| element("set_variable", vec![variable(n), int(5)]);
        let decr = element("decr_variable", vec![variable("n"), int(2)]);
        let effects = vec![set("n"), set(""), decr];
        let mut w = with(
            pool(),
            vec![trigger(1, true, false, Vec::new(), effects)],
            &[],
        );
        w.tick();
        assert_eq!(count(&w, "n"), 3.0);
        assert_eq!(count(&w, ""), -1.0);
    }

    #[test]
    fn comparisons_go_by_the_games_numbering() {
        let cases = [
            (0, 1.0, 2.0, true),
            (1, 2.0, 2.0, true),
            (2, 2.0, 3.0, false),
            (4, 2.0, 2.0, false),
            (5, 1.0, 2.0, true),
            (9, 2.0, 2.0, true),
        ];
        for (how, a, b, want) in cases {
            assert_eq!(
                super::Comparison::numbered(how).holds(a, b),
                want,
                "{how} {a} {b}"
            );
        }
    }

    #[test]
    fn a_trigger_switched_off_is_no_longer_tested() {
        let id = |n| parameter("ma_trigger", "mi_trigger", Value::Int(n));
        let off = element("trigger_deactive", vec![id(2)]);
        let first = trigger(1, true, false, vec![after(1)], vec![off]);
        let second = trigger(2, true, true, Vec::new(), vec![incr("n")]);
        let mut w = with(pool(), vec![first, second], &[("n", 0.0)]);
        run(&mut w, 2.0);
        // On every tick until the one that switched it off.
        assert_eq!(count(&w, "n"), (crate::testing::steps_in(1.0) - 1) as f32);
        assert!(!w.triggers.switches[1].active);
    }

    #[test]
    fn a_trigger_moves_the_dimmer_and_asks_for_a_game_speed() {
        let mut w = veterans();
        let dimmer = element("global_adjust_sun_dimmer", vec![fixed(0.4), fixed(3.0)]);
        assert!(w.run_effect(&dimmer).is_some());
        let at = w.time;
        let change = super::DimmerChange {
            value: 0.4,
            at,
            seconds: 3.0,
        };
        assert_eq!(w.triggers.dimmers, [change]);
        let speed = |v| element("game_speed_set", vec![fixed(v)]);
        assert!(w.run_effect(&speed(0.0)).is_none());
        assert!(w.run_effect(&speed(2.0)).is_some());
        assert_eq!(w.triggers.speed, Some(2.0));
    }

    #[test]
    fn explored_ground_is_the_sides_and_its_allies() {
        let explored = element("actor_explored_to_kingdom", vec![actor_id(3), kingdom(1)]);
        let mut w = veterans();
        let at = w.units[1].position;
        w.fog = crate::fog::Fog::new(w.pathing.side, tgdata::FogSetting::Full);
        assert!(!w.test_condition(0, &explored));
        w.fog.see(1, at, 2.0);
        assert!(w.test_condition(0, &explored));
        // Off, everything is.
        w.fog = crate::fog::Fog::new(w.pathing.side, tgdata::FogSetting::None);
        assert!(w.test_condition(0, &explored));
    }

    #[test]
    fn a_trigger_turns_the_sun_to_a_definition_over_its_seconds() {
        let sun = parameter("ma_sun", "mi_sun", Value::String("sun_night".into()));
        let set = element("global_set_sun_colors", vec![sun, int(3600)]);
        let mut w = with(
            pool(),
            vec![trigger(1, true, false, vec![after(1)], vec![set])],
            &[],
        );
        w.rules
            .suns
            .insert(Id::from("sun_night"), Default::default());
        // One naming no definition fails.
        let dawn = parameter("ma_sun", "mi_sun", Value::String("sun_dawn".into()));
        let unknown = element("global_set_sun_colors", vec![dawn, int(1)]);
        assert!(w.run_effect(&unknown).is_none());
        run(&mut w, 0.5);
        assert!(w.triggers.suns.is_empty());
        run(&mut w, 1.0);
        let [change] = w.triggers.suns.as_slice() else {
            panic!("one sun change, not {:?}", w.triggers.suns);
        };
        assert_eq!(change.sun, "sun_night");
        assert_eq!(change.seconds, 3600.0);
        assert!(change.at > 0.0 && change.at <= w.time);
    }

    #[test]
    fn a_trigger_shows_a_countdown_that_stops_at_zero_until_hidden() {
        let show = |seconds| element("game_counter_show", vec![int(seconds)]);
        let hide = element("game_counter_hide", vec![]);
        let mut w = with(
            pool(),
            vec![
                trigger(1, true, false, vec![], vec![show(0)]),
                trigger(2, true, false, vec![after(1)], vec![show(30)]),
                trigger(3, true, false, vec![after(60)], vec![hide]),
            ],
            &[],
        );
        run(&mut w, 0.5);
        assert_eq!(w.triggers.counter, None, "0 seconds fails");
        run(&mut w, 1.0);
        let counter = w.triggers.counter.expect("shown after a second");
        assert_eq!(counter.seconds, 30.0);
        let shown = counter.at;
        assert_eq!(counter.left(shown), 30.0);
        assert_eq!(counter.left(shown + 10.0), 20.0);
        assert_eq!(counter.left(shown + 100.0), 0.0);
        run(&mut w, 60.0);
        assert_eq!(w.triggers.counter, None);
    }

    #[test]
    fn a_trigger_moves_a_sides_view_to_a_camera_or_the_default() {
        let camera = |id| parameter("ma_camera", "mi_camera", Value::Int(id));
        let pan = |id, seconds, eased| {
            element(
                "camera_pans_to_camera_over_time",
                vec![kingdom(1), camera(id), int(seconds), boolean(eased)],
            )
        };
        let realtime = element(
            "camera_pans_to_camera_over_time_in_realtime",
            vec![kingdom(1), camera(7), int(4)],
        );
        let back = element(
            "camera_returns_to_default_over_time",
            vec![kingdom(1), place([30.0, 40.0]), int(6)],
        );
        let nobody = element(
            "camera_returns_to_default_over_time",
            vec![kingdom(99), place([30.0, 40.0]), int(6)],
        );
        let mut w = with(
            pool(),
            vec![trigger(
                1,
                true,
                false,
                vec![],
                vec![
                    pan(9, 3, 0),
                    nobody,
                    pan(7, 5, 1),
                    pan(7, 0, 0),
                    realtime,
                    back,
                ],
            )],
            &[],
        );
        w.triggers.cameras = vec![tgmap::Camera {
            id: 7,
            name: "Intro".into(),
            position: [10.0, 20.0, 0.0],
            facing: [0.707, -0.707, 0.839],
            zoom: 1.3,
        }]
        .into();
        run(&mut w, 0.5);
        let moves: Vec<_> = (w.triggers.views.iter())
            .map(|m| (m.player, m.to, m.seconds, m.pace))
            .collect();
        assert_eq!(
            moves,
            [
                (1, View::Camera(7), 5.0, Pace::Eased),
                (1, View::Camera(7), 0.0, Pace::Steady),
                (1, View::Camera(7), 4.0, Pace::RealTime),
                (1, View::Default([30.0, 40.0]), 6.0, Pace::Steady),
            ],
            "a side or camera the map hasn't placed is no move"
        );
    }

    #[test]
    fn the_letterbox_and_fade_restart_from_the_far_end_when_switched() {
        let toggle = |name: &str, on, seconds| element(name, vec![boolean(on), int(seconds)]);
        let bars = |on, seconds| toggle("global_toggle_letterbox", on, seconds);
        let fade = |on, seconds| toggle("global_toggle_screenfade", on, seconds);
        let mut w = with(
            pool(),
            vec![
                // Only the last in a tick counts.
                trigger(
                    1,
                    true,
                    false,
                    vec![],
                    vec![fade(0, 9), fade(1, 0), bars(1, 4)],
                ),
                trigger(2, true, false, vec![after(2)], vec![bars(0, 2), fade(0, 2)]),
            ],
            &[],
        );
        run(&mut w, 1.0);
        let ticks = w.time as f32;
        let letterbox = w.triggers.letterbox.expect("switched on");
        assert!(letterbox.on);
        assert_eq!(letterbox.shown(letterbox.at), 0.0);
        assert_eq!(letterbox.shown(letterbox.at + 2.0), 0.5);
        assert_eq!(letterbox.shown(ticks + 100.0), 1.0);
        let screenfade = w.triggers.screenfade.expect("switched on");
        assert_eq!(screenfade.shown(screenfade.at), 1.0, "at once");
        run(&mut w, 2.0);
        for slide in [w.triggers.letterbox, w.triggers.screenfade].map(Option::unwrap) {
            assert!(!slide.on);
            assert_eq!(slide.shown(slide.at), 1.0, "from fully in");
            assert_eq!(slide.shown(slide.at + 1.0), 0.5);
            assert_eq!(slide.shown(slide.at + 2.0), 0.0);
        }
    }

    #[test]
    fn a_trigger_asks_for_a_line_of_speech() {
        let line = |id: &str| {
            let id = parameter("ma_speech", "mi_speech", Value::String(id.into()));
            element("play_speech", vec![id])
        };
        let mut w = with(
            pool(),
            vec![trigger(
                1,
                true,
                false,
                vec![],
                vec![line(""), line("allies01_intro")],
            )],
            &[],
        );
        run(&mut w, 0.5);
        let asked: Vec<_> = w.triggers.speech.iter().map(|s| s.audio.as_str()).collect();
        assert_eq!(asked, ["allies01_intro"], "a line needs an id");
        // One with none is carried out all the same.
        assert!(w.run_effect(&line("")).is_some());
    }

    #[test]
    fn a_trigger_puts_up_banner_text() {
        let banner = |id: &str, seconds| {
            let id = parameter(
                "ma_localized_string",
                "mi_localized_string",
                Value::String(id.into()),
            );
            element("display_banner_text_fade", vec![id, int(seconds)])
        };
        let mut w = with(
            pool(),
            vec![trigger(
                1,
                true,
                false,
                vec![],
                vec![banner("trigger_63_element_2", 8)],
            )],
            &[],
        );
        run(&mut w, 0.5);
        let up: Vec<_> = (w.triggers.banners.iter())
            .map(|b| (b.text.as_str(), b.seconds))
            .collect();
        assert_eq!(up, [("trigger_63_element_2", 8.0)]);
    }

    #[test]
    fn a_trigger_switches_cutscene_mode() {
        let mode = |on| element("global_toggle_cutscene_mode", vec![boolean(on)]);
        let mut w = with(
            pool(),
            vec![
                trigger(1, true, false, vec![], vec![mode(1)]),
                trigger(2, true, false, vec![after(2)], vec![mode(0)]),
            ],
            &[],
        );
        run(&mut w, 1.0);
        assert!(w.triggers.cutscene);
        run(&mut w, 2.0);
        assert!(!w.triggers.cutscene);
    }

    #[test]
    fn a_side_loses_a_named_or_random_hero_from_its_pool() {
        let named = parameter("ma_hero", "mi_hero_named", Value::String("andyr".into()));
        let random = parameter("ma_hero", "mi_hero_random", Value::Int(0));
        let loses = |h: Parameter| element("kingdom_loses_hero", vec![kingdom(1), h]);
        let effects = vec![loses(named.clone()), loses(random.clone()), loses(random)];
        let mut w = with(
            pool(),
            vec![trigger(1, true, false, Vec::new(), effects)],
            &[],
        );
        for h in ["andyr", "arossa", "cutscene"] {
            w.gain_hero(1, &tgdata::Id::from(h));
        }
        w.tick();
        // The hero for scenarios alone isn't taken at random.
        let left: Vec<String> = w.heroes(1).iter().map(|h| h.hero.to_string()).collect();
        assert_eq!(left, ["cutscene"]);
    }

    #[test]
    fn a_ceiling_is_set_on_a_named_hero_the_side_holds() {
        let named = |h: &str| parameter("ma_hero", "mi_hero_named", Value::String(h.into()));
        let random = parameter("ma_hero", "mi_hero_random", Value::Int(0));
        let most = |h: Parameter, v: f32| {
            element("actor_set_experience_max", vec![kingdom(1), h, fixed(v)])
        };
        let effects = vec![
            most(named("andyr"), 50.0),
            most(named("arossa"), 50.0),
            most(random, 50.0),
            most(named("azura"), 0.0),
        ];
        let mut w = with(
            pool(),
            vec![trigger(1, true, false, Vec::new(), effects)],
            &[],
        );
        for h in ["andyr", "azura"] {
            w.gain_hero(1, &tgdata::Id::from(h));
        }
        w.pools.get_mut(&1).unwrap()[1].experience_max = Some(10.0);
        w.tick();
        let ceilings: Vec<Option<f32>> = w.heroes(1).iter().map(|h| h.experience_max).collect();
        assert_eq!(ceilings, [Some(50.0), None]);
    }

    fn actor_id(id: u32) -> Parameter {
        parameter("ma_actor", "mi_actor_id", Value::Int(id))
    }

    fn fixed(v: f32) -> Parameter {
        parameter("ma_value", "mi_fixed", Value::Float(v))
    }

    /// The veterans' world with a map init trigger running `effects`.
    fn running(effects: Vec<Element>) -> World {
        with(
            veterans(),
            vec![trigger(1, true, false, Vec::new(), effects)],
            &[],
        )
    }

    fn tech(id: &str) -> Parameter {
        parameter("ma_technology", "mi_technology", Value::String(id.into()))
    }

    #[test]
    fn things_given_a_technology_hold_their_own_copies_of_it() {
        let gains = |a: u32, t: &str| element("actor_gains_technology", vec![actor_id(a), tech(t)]);
        let loses = |a: u32, t: &str| element("actor_loses_technology", vec![actor_id(a), tech(t)]);
        let mut w = with(
            veterans(),
            vec![
                trigger(
                    1,
                    true,
                    false,
                    Vec::new(),
                    vec![gains(1, "radar"), gains(1, "radar"), gains(4, "armoured")],
                ),
                trigger(2, true, false, vec![after(1)], vec![loses(1, "radar")]),
            ],
            &[],
        );
        let templates: Vec<Id> = (w.organizations.iter().map(|o| o.template.clone()))
            .chain(w.units.iter().map(|u| u.template.clone()))
            .collect();
        for t in templates {
            w.rules.kinds.insert(t, tgdata::Kind::default());
        }
        for t in ["radar", "armoured"] {
            w.rules.properties.insert(Id::from(t), true);
        }
        (w.rules.property_requires).insert(Id::from("armoured"), vec![Id::from("tank")]);
        // Each property bears once on a member, its regiment's copies and
        // its side's grant together.
        let bears = |w: &World, u: usize| {
            let table: std::collections::HashMap<Id, Vec<Id>> = [
                (Id::from("radar"), Vec::new()),
                (Id::from("armoured"), Vec::new()),
            ]
            .into();
            (w.borne(&table, |e| e, crate::Target::Unit(u))).count()
        };
        let unit = w.organizations[0].units[0];
        w.gain_taken_back(1, Id::from("radar"));
        w.tick();
        let copies = |w: &World| {
            (w.organizations[0].properties.iter())
                .filter(|h| h.property.as_str() == "radar")
                .count()
        };
        assert_eq!(copies(&w), 2);
        assert_eq!(bears(&w, unit), 1);
        // What a thing's kind doesn't meet the needs of isn't given.
        assert!(w.organizations[1].properties.is_empty());
        assert!(w.units.iter().all(|u| u.properties.is_empty()));
        // Its side losing it leaves its own, and losing one of those the
        // other.
        w.lose_given(1, &Id::from("radar"));
        run(&mut w, 1.0);
        assert_eq!(copies(&w), 1);
        assert_eq!(bears(&w, unit), 1);
        // A member holds its own, and a building loses what it researched.
        let member = crate::targets::Thing::Unit(unit);
        w.gain_own(member, Id::from("radar"));
        assert_eq!(w.units[unit].properties.len(), 1);
        assert!(w.lose_own(member, &Id::from("radar")));
        assert!(!w.lose_own(member, &Id::from("radar")));
        // A property its template lists, its side holds and it has a copy
        // of fights once.
        let template = w.units[unit].template.clone();
        (w.rules.kinds.get_mut(&template).unwrap().properties).push(Id::from("radar"));
        let sharp = tgdata::CombatEffect {
            attack: 5.0,
            ..Default::default()
        };
        w.rules.combat_effects.insert(Id::from("radar"), sharp);
        w.gain_taken_back(1, Id::from("radar"));
        w.gain_own(member, Id::from("radar"));
        let held = w.timed_on(crate::Target::Unit(unit));
        let on = w.weighed(crate::Target::Unit(unit));
        assert_eq!(w.held_effect(1, &template, held, &on, []).attack, 5.0);
        // Nothing's given to what has no properties.
        w.rules.kinds.clear();
        w.gain_own(crate::targets::Thing::Organization(0), Id::from("radar"));
        assert_eq!(copies(&w), 1);
    }

    #[test]
    fn things_lose_the_copies_their_side_and_template_put_on_them() {
        let mut w = veterans();
        let templates: Vec<Id> = (w.organizations.iter().map(|o| o.template.clone()))
            .chain(w.units.iter().map(|u| u.template.clone()))
            .collect();
        for t in templates {
            w.rules.kinds.insert(t, tgdata::Kind::default());
        }
        for t in ["radar", "armoured"] {
            w.rules.properties.insert(Id::from(t), true);
        }
        let sharp = tgdata::CombatEffect {
            attack: 5.0,
            ..Default::default()
        };
        w.rules.combat_effects.insert(Id::from("radar"), sharp);
        let radar = Id::from("radar");
        // Both its side's.
        w.organizations[1].owner = 1;
        let [a, b] = [w.organizations[0].units[0], w.organizations[1].units[0]];
        let attack = |w: &World, u: usize| w.boost(u).attack;
        let (one, two) = (
            crate::targets::Thing::Unit(a),
            crate::targets::Thing::Unit(b),
        );
        // Its side's researched copy goes from one thing, the side keeping
        // it and its other things theirs.
        w.gain_taken_back(1, radar.clone());
        assert_eq!(attack(&w, a), 5.0);
        assert!(w.lose_own(one, &radar));
        assert!(w.holds(1, &radar));
        assert_eq!((attack(&w, a), attack(&w, b)), (0.0, 5.0));
        assert!(!w.lose_own(one, &radar));
        // A second grant puts a second copy on it.
        w.gain_taken_back(1, radar.clone());
        assert_eq!(attack(&w, a), 5.0);
        // One its side can't lose stays, the trigger taking another.
        w.grant(1, radar.clone());
        assert!(w.lose_own(two, &radar));
        assert!(w.lose_own(two, &radar));
        assert!(!w.lose_own(two, &radar));
        assert_eq!(attack(&w, b), 5.0);
        // It joins a side that has it and holds that side's copy.
        w.organizations[0].owner = 2;
        w.gain_taken_back(2, radar.clone());
        assert_eq!(attack(&w, a), 5.0);
        // Its template's copy goes too.
        w.organizations[0].owner = 1;
        w.technologies.clear();
        let template = w.units[a].template.clone();
        (w.rules.kinds.get_mut(&template).unwrap().properties).push(radar.clone());
        assert_eq!(attack(&w, a), 5.0);
        assert!(w.lose_own(one, &radar));
        assert_eq!((attack(&w, a), attack(&w, b)), (0.0, 5.0));
        assert!(!w.lose_own(one, &radar));
    }

    #[test]
    fn morale_goes_to_the_regiment_named_or_one_of_its_units() {
        let morale = |w: &World, r: usize| w.organizations[r].morale;
        let mut w = running(vec![
            element("actor_modify_morale", vec![actor_id(1), fixed(-3.0)]),
            element("actor_modify_morale", vec![actor_id(4), fixed(-2.0)]),
        ]);
        let [a, b] = [morale(&w, 0), morale(&w, 1)];
        w.tick();
        assert!((morale(&w, 0) - (a - 3.0)).abs() < 1e-4);
        assert!((morale(&w, 1) - (b - 2.0)).abs() < 1e-4);
        // Never past its most.
        let mut w = running(vec![element(
            "actor_modify_morale",
            vec![actor_id(2), fixed(1000.0)],
        )]);
        w.organizations[0].morale = 1.0;
        w.tick();
        assert_eq!(morale(&w, 0), w.organizations[0].morale_max);
    }

    #[test]
    fn a_trigger_taking_morale_can_rout_a_regiment() {
        // To just above nothing, past its breakpoint, mid-fight or not.
        let morale = veterans().organizations[0].morale;
        let mut w = running(vec![element(
            "actor_modify_morale",
            vec![actor_id(1), fixed(0.01 - morale)],
        )]);
        w.rules.morale_breakpoints.insert("squad".into(), 1.0);
        w.tick();
        assert!(w.organizations[0].routing());
    }

    #[test]
    fn a_regiment_killed_during_the_pass_still_gains_morale_but_loses_none() {
        let morale = |w: &World| w.organizations[1].morale;
        for (by, gains) in [(5.0, true), (-3.0, false)] {
            let mut w = running(vec![element(
                "actor_modify_morale",
                vec![actor_id(77), fixed(by)],
            )]);
            w.organizations[1].id = 77;
            w.organizations[1].morale = 4.0;
            // As if a trigger earlier in the pass had killed it.
            let pass = w.time + crate::TICK;
            w.units[1].die(pass);
            w.tick();
            assert!(w.destroyed(1));
            let expected = if gains { 9.0 } else { 4.0 };
            assert!((morale(&w) - expected).abs() < 1e-4, "{by}: {}", morale(&w));
            // Not once the pass is over.
            assert_eq!(w.by_id(77), None);
        }
    }

    #[test]
    fn the_dead_are_found_until_their_remains_are_taken_off() {
        let mut w = running(vec![
            element("actor_gains_experience", vec![actor_id(1), fixed(12.0)]),
            element("actor_modify_morale", vec![actor_id(2), fixed(-3.0)]),
        ]);
        // Its unit's remains lie a second; the regiment has none.
        w.rules.remains.insert("soldier".into(), [0.5, 0.5]);
        w.units[0].died = Some(0.0);
        let was = w.organizations[0].morale;
        w.tick();
        assert_eq!(w.organizations[0].experience, 0.0);
        assert_eq!(w.organizations[0].morale, was);
        assert_eq!(
            w.thing(Some(&actor_id(2))),
            Some(crate::targets::Thing::Unit(0))
        );
        w.time = 1.0;
        assert_eq!(w.thing(Some(&actor_id(2))), None);
    }

    #[test]
    fn experience_goes_only_to_a_regiment_itself() {
        let mut w = running(vec![
            element("actor_gains_experience", vec![actor_id(1), fixed(12.0)]),
            element("actor_gains_experience", vec![actor_id(4), fixed(12.0)]),
            element("actor_gains_experience", vec![actor_id(1), fixed(-5.0)]),
        ]);
        w.lead(1, 0.0, Some(5000.0), Vec::new());
        w.tick();
        assert!((w.organizations[0].experience - 12.0).abs() < 1e-4);
        assert_eq!(w.organizations[0].level, 1);
        assert_eq!(w.organizations[1].experience, 0.0);
        // The side takes its share.
        assert!((w.experience(1).unwrap() - 12.0).abs() < 1e-4);
    }

    #[test]
    fn a_named_thing_is_found_only_while_it_lives() {
        let named = named("Ivan");
        let mut w = running(vec![element(
            "actor_gains_experience",
            vec![named, fixed(12.0)],
        )]);
        w.triggers.names = vec![("ivan".to_string(), 3)];
        let mut dead = w.clone();
        w.tick();
        assert!((w.organizations[1].experience - 12.0).abs() < 1e-4);
        dead.units[1].died = Some(0.0);
        dead.tick();
        assert_eq!(dead.organizations[1].experience, 0.0);
    }

    #[test]
    fn a_name_finds_only_its_latest_bearer() {
        let mut w = veterans();
        // Regiment 1 took the name after regiment 0, and is gone.
        w.triggers.names = vec![("ivan".to_string(), 1), ("Ivan".to_string(), 3)];
        assert_eq!(w.thing(Some(&named("IVAN"))), Some(Thing::Organization(1)));
        w.units[1].died = Some(0.0);
        w.time = 5.0 * crate::TICK;
        assert_eq!(w.thing(Some(&named("Ivan"))), None);
    }

    #[test]
    fn a_dying_unit_standing_alone_still_bears_its_name() {
        let mut w = veterans();
        w.organizations[1].template = w.units[1].template.clone();
        assert!(w.lone(1));
        w.triggers.names = vec![("ivan".to_string(), 3)];
        // Its remains lie a second.
        w.rules.remains.insert("soldier".into(), [0.5, 0.5]);
        w.units[1].died = Some(0.0);
        w.time = crate::TICK;
        assert!(w.name_taken("Ivan"));
        assert_eq!(w.thing(Some(&named("ivan"))), Some(Thing::Organization(1)));
        w.time = 1.0;
        assert!(!w.name_taken("Ivan"));
    }

    fn heard(id: u32, repeats: bool, events: Vec<Element>, effects: Vec<Element>) -> Trigger {
        Trigger {
            events,
            ..trigger(id, true, repeats, Vec::new(), effects)
        }
    }

    fn any() -> Parameter {
        parameter("ma_actor", "mi_actor_any", Value::Int(0))
    }

    fn event_thing() -> Parameter {
        parameter("ma_actor", "mi_actor_event", Value::Int(0))
    }

    fn boolean(n: u32) -> Parameter {
        parameter("ma_boolean", "mi_boolean", Value::Int(n))
    }

    fn named(name: &str) -> Parameter {
        parameter("ma_actor", "mi_actor_named", Value::String(name.into()))
    }

    fn template(id: &str) -> Parameter {
        parameter(
            "ma_actor_data",
            "mi_actor_data_named",
            Value::String(id.into()),
        )
    }

    fn objective(name: &str) -> Parameter {
        parameter("ma_objective", "mi_objective", Value::String(name.into()))
    }

    #[test]
    fn a_death_is_heard_once_and_runs_the_trigger_for_its_killer() {
        // Player 2's rifleman (id 4) killed by player 1's (unit 0).
        let killed = element("actor_destroys_actor", vec![any(), actor_id(4)]);
        let by_ours = element("actor_owned_by_kingdom", vec![event_thing(), kingdom(1)]);
        let trigger = Trigger {
            conditions: vec![by_ours],
            ..heard(1, true, vec![killed], vec![incr("kills")])
        };
        let mut w = with(veterans(), vec![trigger], &[("kills", 0.0)]);
        // Named while its remains lie.
        w.rules.remains.insert("soldier".into(), [0.5, 0.5]);
        w.tick();
        assert_eq!(count(&w, "kills"), 0.0);
        crate::testing::hit_by(&mut w, 1, 0);
        let ticks = w.time;
        w.units[1].die(ticks);
        w.tick();
        assert_eq!(count(&w, "kills"), 1.0);
        w.tick();
        assert_eq!(count(&w, "kills"), 1.0);
    }

    #[test]
    fn a_destroyed_regiment_is_heard_of_by_its_id() {
        let killed = element("actor_destroys_actor", vec![any(), actor_id(77)]);
        let mut w = with(
            veterans(),
            vec![heard(1, true, vec![killed], vec![incr("kills")])],
            &[("kills", 0.0)],
        );
        w.organizations[1].id = 77;
        crate::testing::hit_by(&mut w, 1, 0);
        let ticks = w.time;
        w.units[1].die(ticks);
        w.tick();
        assert!(w.destroyed(1));
        assert_eq!(count(&w, "kills"), 1.0);
    }

    #[test]
    fn a_death_no_one_dealt_has_no_killer_to_hear_of() {
        let killed = element("actor_destroys_actor", vec![any(), actor_id(4)]);
        let all = element("actor_destroys_actor", vec![any(), any()]);
        let mut w = with(
            veterans(),
            vec![
                heard(1, true, vec![killed], vec![incr("named")]),
                heard(2, true, vec![all], vec![incr("any")]),
            ],
            &[("named", 0.0), ("any", 0.0)],
        );
        let ticks = w.time;
        w.units[1].die(ticks);
        w.tick();
        assert_eq!(count(&w, "named"), 0.0);
        // The unit and its regiment, each run for.
        assert_eq!(count(&w, "any"), 2.0);
    }

    #[test]
    fn a_named_killer_is_heard_of_for_its_kills() {
        let killer = element("actor_destroys_actor", vec![actor_id(2), any()]);
        let regiment = element("actor_destroys_actor", vec![actor_id(1), actor_id(4)]);
        let flash = element("flash_actor", vec![event_thing()]);
        let mut w = with(
            veterans(),
            vec![
                heard(1, true, vec![killer], vec![incr("unit")]),
                heard(2, true, vec![regiment], vec![incr("regiment"), flash]),
            ],
            &[("unit", 0.0), ("regiment", 0.0)],
        );
        w.rules.remains.insert("soldier".into(), [0.5, 0.5]);
        crate::testing::hit_by(&mut w, 1, 0);
        let ticks = w.time;
        w.units[1].die(ticks);
        w.tick();
        assert_eq!(count(&w, "unit"), 1.0);
        // Named both ways, a regiment stands for its units, and the unit
        // credited is the event thing.
        assert_eq!(count(&w, "regiment"), 1.0);
        let flashed = w.triggers.shown.last().map(|s| &s.scripted);
        let unit = Scripted::Flash {
            organization: None,
            things: vec![crate::Target::Unit(0)],
        };
        assert_eq!(flashed, Some(&unit));
    }

    #[test]
    fn a_named_unit_is_heard_dying_once_off_the_map() {
        let destroyed = element("actor_destroys_actor", vec![any(), actor_id(4)]);
        let mut w = with(
            veterans(),
            vec![heard(1, true, vec![destroyed], vec![incr("deaths")])],
            &[("deaths", 0.0)],
        );
        crate::testing::hit_by(&mut w, 1, 0);
        let ticks = w.time;
        w.units[1].die(ticks);
        w.units[1].left = Some(crate::Left::Disbanded(ticks));
        assert!(!w.unit_on_map(1));
        w.tick();
        assert_eq!(count(&w, "deaths"), 1.0);
    }

    #[test]
    fn an_unpacked_hq_handed_over_goes_with_its_regiment() {
        // Named by its building or its regiment, the two change side as one.
        for by_building in [true, false] {
            let mut w = crate::testing::division();
            let b = crate::testing::unpacked_hq(&mut w);
            let r = w.regiment_of(Thing::Building(b)).unwrap();
            let id = match by_building {
                true => w.buildings[b].id,
                false => w.organizations[r].id,
            };
            let commission = crate::Command::Commission {
                building: b,
                template: Id::from("company"),
            };
            assert_eq!(w.check(2, &commission), Err(crate::Refused::NotYours));
            let give = element(
                "actor_transfer_control_to_kingdom",
                vec![actor_id(id), kingdom(2)],
            );
            assert!(w.run_effect(&give).is_some());
            assert_eq!((w.buildings[b].owner, w.organizations[r].owner), (2, 2));
            assert_ne!(w.check(2, &commission), Err(crate::Refused::NotYours));
            assert_eq!(w.check(1, &commission), Err(crate::Refused::NotYours));
        }
    }

    #[test]
    fn a_division_hq_a_map_stores_is_handed_over_by_its_regiments_id() {
        let mut w = crate::testing::economy();
        let r = crate::testing::stored_hq(&mut w);
        assert_eq!(w.by_id(7000), Some(Thing::Organization(r)));
        let commission = crate::testing::commission(0, "truck");
        assert_eq!(w.check(2, &commission), Err(crate::Refused::NotYours));
        let give = element(
            "actor_transfer_control_to_kingdom",
            vec![actor_id(7000), kingdom(2)],
        );
        assert!(w.run_effect(&give).is_some());
        assert_eq!(w.buildings[0].owner, 2);
        assert_eq!(w.organizations[r].owner, 2);
        assert_ne!(w.check(2, &commission), Err(crate::Refused::NotYours));
        // Selecting its building selects it.
        let picked = element(
            "actor_selected_by_kingdom",
            vec![actor_id(7000), kingdom(2)],
        );
        let fired = trigger(1, true, true, vec![picked], vec![incr("picked")]);
        let mut w = with(w, vec![fired], &[("picked", 0.0)]);
        let select = crate::Command::Select {
            pieces: vec![crate::Piece::Building(0)],
        };
        w.apply(2, select).unwrap();
        w.tick();
        assert_eq!(count(&w, "picked"), 1.0);
        // And so does its template.
        let by_template = element(
            "actor_data_selected_by_kingdom",
            vec![template("regiment_hq_unpacked"), kingdom(2)],
        );
        let fired = trigger(2, true, true, vec![by_template], vec![incr("kind")]);
        let mut w = with(w, vec![fired], &[("kind", 0.0)]);
        let select = crate::Command::Select {
            pieces: vec![crate::Piece::Building(0)],
        };
        w.apply(2, select).unwrap();
        w.tick();
        assert_eq!(count(&w, "kind"), 1.0);
    }

    #[test]
    fn a_capture_is_heard_by_the_side_that_took_it() {
        let mut house = crate::testing::building(50, 2, [30.0, 30.0]);
        house.fighter.capturable = true;
        let w = crate::testing::with_buildings(veterans(), &[house]);
        let taken = |k| element("actor_captured_by_kingdom", vec![actor_id(50), kingdom(k)]);
        let mut w = with(
            w,
            vec![
                heard(1, true, vec![taken(1)], vec![incr("ours")]),
                heard(2, true, vec![taken(2)], vec![incr("theirs")]),
            ],
            &[("ours", 0.0), ("theirs", 0.0)],
        );
        w.fall(0, Some(1));
        w.tick();
        w.tick();
        assert_eq!((count(&w, "ours"), count(&w, "theirs")), (1.0, 0.0));
        // The event thing isn't a name it takes.
        let event = element("actor_captured_by_kingdom", vec![event_thing(), kingdom(1)]);
        w.triggers.event_thing = Some(Thing::Building(0));
        w.happen(Happening::Captured {
            building: 0,
            player: 1,
        });
        assert!(w.hear_event(&event).is_none());
        // Handed over by a trigger, it isn't heard as captured.
        let back = element(
            "actor_transfer_control_to_kingdom",
            vec![actor_id(50), kingdom(2)],
        );
        let list = vec![
            heard(1, true, vec![taken(2)], vec![incr("theirs")]),
            trigger(2, true, false, Vec::new(), vec![back]),
        ];
        w.triggers.kinds = list.iter().map(super::Kinds::of).collect();
        w.triggers.list = list.into();
        w.triggers.switches = vec![
            super::Switch {
                active: true,
                activated: 0.0,
                runs: 0,
                last_ran: None,
            };
            2
        ];
        w.notices.clear();
        w.tick();
        w.tick();
        assert_eq!(w.buildings[0].owner, 2);
        assert_eq!(count(&w, "theirs"), 0.0);
        // Nor told of as one, to either side.
        let told = |n: &Notice| matches!(n, Notice::Lost { .. } | Notice::Captured { .. });
        assert!(!w.notices.iter().any(told));
    }

    #[test]
    fn recruits_and_buildings_are_heard_by_template_and_side() {
        let recruits = |k, t: Parameter| element("kingdom_recruits_actor", vec![kingdom(k), t]);
        let any_template = parameter("ma_actor_data", "mi_actor_data_any", Value::Int(0));
        let finished = element(
            "kingdom_finishes_construction_on_actor",
            vec![kingdom(1), template("rus_depot_ammo")],
        );
        let mut w = with(
            veterans(),
            vec![
                heard(
                    1,
                    true,
                    vec![recruits(1, template("regiment_rus_infantry"))],
                    vec![incr("infantry")],
                ),
                heard(2, true, vec![recruits(1, any_template)], vec![incr("any")]),
                heard(
                    3,
                    true,
                    vec![recruits(2, template("regiment_rus_infantry"))],
                    vec![incr("theirs")],
                ),
                heard(4, true, vec![finished], vec![incr("depots")]),
            ],
            &[
                ("infantry", 0.0),
                ("any", 0.0),
                ("theirs", 0.0),
                ("depots", 0.0),
            ],
        );
        w.happen(Happening::Recruited {
            player: 1,
            template: Id::from("regiment_rus_infantry"),
        });
        w.happen(Happening::Finished {
            player: 1,
            template: Id::from("rus_depot_ammo"),
        });
        w.tick();
        w.tick();
        let counts = ["infantry", "any", "theirs", "depots"].map(|n| count(&w, n));
        assert_eq!(counts, [1.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn the_event_kingdom_is_the_last_an_event_named() {
        let recruits = element(
            "kingdom_recruits_actor",
            vec![kingdom(2), template("regiment_rus_infantry")],
        );
        let since = parameter("ma_kingdom", "mi_kingdom_event", Value::Int(0));
        let won = element("kingdom_mission_won", vec![since]);
        let mut w = with(
            veterans(),
            vec![heard(1, false, vec![recruits], vec![won])],
            &[],
        );
        w.happen(Happening::Recruited {
            player: 2,
            template: Id::from("regiment_rus_infantry"),
        });
        w.tick();
        assert_eq!(w.outcome(2), Outcome::Won);
        assert_eq!(w.triggers.event_kingdom, Some(2));
    }

    #[test]
    fn naming_nothing_is_dead_and_states_are_the_things_own() {
        let nobody = named("nobody");
        let dead = element("actor_is_dead", vec![nobody.clone()]);
        let state = |name: &str, n| {
            element(
                name,
                vec![
                    actor_id(1),
                    parameter("ma_state", "mi_state", Value::Int(n)),
                ],
            )
        };
        let w = veterans();
        let mut w = with(
            w,
            vec![
                trigger(1, true, false, vec![dead], vec![incr("dead")]),
                trigger(
                    3,
                    true,
                    false,
                    vec![state("actor_does_not_have_state", 41)],
                    vec![incr("free")],
                ),
                trigger(
                    4,
                    true,
                    false,
                    vec![state("actor_has_state", 41)],
                    vec![incr("attached")],
                ),
                // Neither of a thing that isn't there.
                trigger(
                    5,
                    true,
                    false,
                    vec![element(
                        "actor_does_not_have_state",
                        vec![nobody, parameter("ma_state", "mi_state", Value::Int(41))],
                    )],
                    vec![incr("missing")],
                ),
            ],
            &[
                ("dead", 0.0),
                ("free", 0.0),
                ("attached", 0.0),
                ("missing", 0.0),
            ],
        );
        w.tick();
        let counts = ["dead", "free", "attached", "missing"].map(|n| count(&w, n));
        assert_eq!(counts, [1.0, 1.0, 0.0, 0.0]);
        // What it's doing is one state, by the game's numbering.
        let doing = super::TriggerState::ALL
            .iter()
            .position(|s| s.name() == w.activity(0));
        let regiment = crate::targets::Thing::Organization(0);
        assert!(w.in_trigger_state(regiment, doing.unwrap() as u32));
        assert!(!w.in_trigger_state(regiment, 17));
        // Exhausted, it's still doing what it was.
        w.organizations[0].mind = crate::Mind::Exhausted;
        assert!(w.in_trigger_state(regiment, 5));
        assert!(w.in_trigger_state(regiment, doing.unwrap() as u32));
    }

    #[test]
    fn buildings_and_units_have_their_own_states() {
        let number = |name: &str| {
            super::TriggerState::ALL
                .iter()
                .position(|s| s.name() == name)
                .unwrap() as u32
        };
        let mut w = crate::testing::headquarters();
        let hq = Thing::Building(0);
        assert!(w.in_trigger_state(hq, number("structure_normal")));
        for state in [
            "under_siege",
            "disabled",
            "structure_packing",
            "structure_recruiting",
        ] {
            assert!(!w.in_trigger_state(hq, number(state)), "{state}");
        }
        w.buildings[0].besieged = Some(w.time);
        w.buildings[0].packing = Some((w.time, w.time + 10.0 * crate::TICK));
        assert!(w.in_trigger_state(hq, number("under_siege")));
        assert!(w.in_trigger_state(hq, number("structure_packing")));
        // Packing, it's no longer in its normal state.
        assert!(!w.in_trigger_state(hq, number("structure_normal")));
        w.buildings[0].state = crate::State::Disabled;
        assert!(w.in_trigger_state(hq, number("disabled")));
        let mut w = veterans();
        let unit = Thing::Unit(0);
        assert!(!w.in_trigger_state(unit, number("under_siege")));
        w.units[0].besieged = Some(w.time);
        assert!(w.in_trigger_state(unit, number("under_siege")));
        // A unit's activity is its own.
        assert!(w.in_trigger_state(unit, number("mind_resting")));
        assert!(!w.in_trigger_state(unit, number("mind_moving")));
        // Attacking a target of its own, that's its activity instead.
        w.units[0].target = Some(crate::Target::Unit(0));
        assert!(w.in_trigger_state(unit, number("mind_engaged")));
        assert!(!w.in_trigger_state(unit, number("mind_resting")));
        w.units[0].target = None;
        let regiment = Thing::Organization(0);
        w.organizations[0].targeted = true;
        assert!(w.in_trigger_state(regiment, number("targeted")));
        // Where it was sent to unpack, it's unpacking and not resting.
        w.organizations[0].task.unpack_at = Some((w.organizations[0].position, [0.0, -1.0]));
        assert!(w.in_trigger_state(regiment, number("mind_unpacking")));
        assert!(!w.in_trigger_state(regiment, number("mind_resting")));
    }

    #[test]
    fn the_building_recruits_walk_out_of_is_unloading_until_they_get_there() {
        // `triggers#state-holders`
        let unloading = 38;
        let mut w = crate::testing::headquarters();
        let hq = Thing::Building(0);
        assert!(!w.in_trigger_state(hq, unloading));
        w.apply(1, crate::testing::commission(0, "truck")).unwrap();
        run(&mut w, 1.0);
        assert!(w.in_trigger_state(hq, unloading));
        // Not the walker, nor its regiment.
        assert!(!w.in_trigger_state(Thing::Unit(0), unloading));
        assert!(!w.in_trigger_state(Thing::Organization(0), unloading));
        // Another way to the same place is the same walk; elsewhere isn't.
        let place = w.units[0].course.goal.unwrap();
        let way = |to| {
            let mut route = crate::movement::Route::default();
            route.points = vec![to];
            route
        };
        let mut unit = w.units[0].clone();
        unit.take_route(way(place), place, true);
        assert!(unit.walking_out);
        unit.take_route(way([0.0, 0.0]), [0.0, 0.0], true);
        assert!(!unit.walking_out);
        run(&mut w, 3.0);
        assert!(!w.in_trigger_state(hq, unloading));
        // Sent elsewhere on the way, its walk ends.
        w.apply(1, crate::testing::commission(0, "truck")).unwrap();
        run(&mut w, 2.0);
        assert!(w.in_trigger_state(hq, unloading));
        w.apply(1, crate::Command::Stop { organization: 1 })
            .unwrap();
        run(&mut w, 0.5);
        assert!(!w.in_trigger_state(hq, unloading));
    }

    #[test]
    fn a_building_saved_unloading_lets_go_when_the_first_walker_gets_there() {
        // `saved-games#load-walking-out`
        let unloading = 38;
        let mut w = crate::testing::headquarters();
        let hq = Thing::Building(0);
        let id = w.buildings[0].id;
        for _ in 0..2 {
            w.apply(1, crate::testing::commission(0, "truck")).unwrap();
        }
        run_until(&mut w, 10.0, |w| w.walkers_out_of(id) == 2);
        // As loaded: holding it, with the walkers uncounted.
        w.buildings[0].walkers = crate::Walkers::saved(true);
        run_until(&mut w, 10.0, |w| w.walkers_out_of(id) < 2);
        assert_eq!(w.walkers_out_of(id), 1);
        assert!(!w.in_trigger_state(hq, unloading));

        // Saved holding it with none walking, it keeps it.
        let mut w = crate::testing::siege(&[]);
        let mut house = crate::testing::building(5, 1, [20.0, 20.0]);
        house.states = vec![Id::from("unloading")];
        w.add_buildings(&[house]);
        run(&mut w, 2.0);
        assert!(w.in_trigger_state(hq, unloading));
    }

    #[test]
    fn health_is_compared_as_a_share_and_a_regiment_has_none() {
        let life = |id, n| {
            element(
                "actor_comparison_life",
                vec![actor_id(id), at_least(), int(n)],
            )
        };
        let mut w = with(
            veterans(),
            vec![
                trigger(1, true, false, vec![life(2, 50)], vec![incr("half")]),
                trigger(2, true, false, vec![life(2, 99)], vec![incr("whole")]),
                trigger(3, true, false, vec![life(1, 0)], vec![incr("regiment")]),
            ],
            &[("half", 0.0), ("whole", 0.0), ("regiment", 0.0)],
        );
        let most = w.max_health(0);
        w.units[0].health = most * 0.6;
        w.tick();
        let counts = ["half", "whole", "regiment"].map(|n| count(&w, n));
        assert_eq!(counts, [1.0, 0.0, 0.0]);
    }

    #[test]
    fn difficulties_compare_by_their_place() {
        let map = parameter(
            "ma_difficulty_level",
            "mi_difficulty_level_map",
            Value::Int(0),
        );
        let level = |n: &str| {
            parameter(
                "ma_difficulty_level",
                "mi_difficulty_level_specified",
                Value::String(n.into()),
            )
        };
        let compared = |n| {
            element(
                "difficulty_compare_difficulty",
                vec![map.clone(), at_least(), level(n)],
            )
        };
        let mut w = with(
            veterans(),
            vec![
                trigger(1, true, false, vec![compared("easy")], vec![incr("easy")]),
                trigger(2, true, false, vec![compared("hard")], vec![incr("hard")]),
            ],
            &[("easy", 0.0), ("hard", 0.0)],
        );
        w.rules.difficulties = ["easy", "medium", "hard"].map(Id::from).to_vec();
        w.rules.difficulty = Some(Id::from("MEDIUM"));
        w.tick();
        assert_eq!((count(&w, "easy"), count(&w, "hard")), (1.0, 0.0));
    }

    #[test]
    fn objectives_are_given_settled_and_tested() {
        let gains = element(
            "kingdom_gains_objective",
            vec![kingdom(1), objective("take_it")],
        );
        let done = element(
            "objective_complete_for_kingdom",
            vec![objective("take_it"), kingdom(1)],
        );
        let unknown = element(
            "kingdom_gains_objective",
            vec![kingdom(1), objective("nothing")],
        );
        let succeeded = element(
            "objective_succeeded",
            vec![objective("take_it"), kingdom(1)],
        );
        let won = element("kingdom_mission_won", vec![kingdom(1)]);
        let mut w = with(
            veterans(),
            vec![
                trigger(1, true, false, Vec::new(), vec![gains, unknown]),
                trigger(2, true, false, vec![after(1)], vec![done]),
                trigger(3, true, false, vec![succeeded], vec![won]),
            ],
            &[],
        );
        w.triggers.objectives = vec![tgmap::Objective {
            name: "take_it".into(),
            text: "1. Take it".into(),
            primary: true,
        }]
        .into();
        w.tick();
        let held = &w.objectives[&1].0;
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].standing, crate::Standing::Active);
        assert!(w.notices.contains(&Notice::Objective {
            player: 1,
            text: "1. Take it".into(),
            primary: true,
            standing: Some(crate::Standing::Active),
        }));
        run(&mut w, 1.1);
        assert_eq!(w.objectives[&1].0[0].standing, crate::Standing::Completed);
        assert_eq!(w.outcome(1), Outcome::Won);
    }

    #[test]
    fn a_side_can_lose_or_be_kept_in_with_nothing() {
        let lost = element("kingdom_mission_lost", vec![kingdom(2)]);
        let off = element(
            "kingdom_enable_default_victory_condition",
            vec![kingdom(1), boolean(0)],
        );
        let nothing = element("kingdom_default_lose", vec![kingdom(1)]);
        let w = with(
            veterans(),
            vec![
                trigger(1, true, false, Vec::new(), vec![lost, off]),
                trigger(2, true, false, vec![nothing], vec![incr("nothing")]),
            ],
            &[("nothing", 0.0)],
        );
        let mut w = w;
        w.tick();
        assert_eq!(w.outcome(2), Outcome::Lost);
        assert!(!w.fates[&1].default_defeat);
        assert_eq!(count(&w, "nothing"), 0.0);
    }

    #[test]
    fn a_thing_a_trigger_destroys_is_heard_only_by_later_triggers_and_one_removed_never() {
        let destroyed = element("object_destroyed", vec![actor_id(1)]);
        let removed = element("object_removed", vec![actor_id(3)]);
        let killed = || element("actor_destroys_actor", vec![any(), any()]);
        let mut w = with(
            veterans(),
            vec![
                heard(1, true, vec![killed()], vec![incr("before")]),
                trigger(2, true, false, Vec::new(), vec![destroyed, removed]),
                heard(3, true, vec![killed()], vec![incr("after")]),
            ],
            &[("before", 0.0), ("after", 0.0)],
        );
        w.tick();
        assert!(w.destroyed(0) && w.destroyed(1));
        // Its unit and the regiment, that pass.
        assert_eq!(count(&w, "after"), 2.0);
        assert_eq!(count(&w, "before"), 0.0);
        run(&mut w, 1.0);
        // Never heard again, or by the triggers before.
        assert_eq!((count(&w, "before"), count(&w, "after")), (0.0, 2.0));
        assert!(w.units[1].died.is_none() && w.units[1].left.is_some());
    }

    #[test]
    fn a_thing_a_trigger_destroys_keeps_whatever_last_hit_it_as_its_killer() {
        // Player 2's regiment (id 77), hit long before the trigger destroys it.
        let destroyed = element("object_destroyed", vec![actor_id(77)]);
        let killed = element("actor_destroys_actor", vec![any(), actor_id(77)]);
        let mut w = with(
            veterans(),
            vec![
                trigger(1, false, false, Vec::new(), vec![destroyed]),
                heard(2, true, vec![killed], vec![incr("kills")]),
            ],
            &[("kills", 0.0)],
        );
        w.organizations[1].id = 77;
        crate::testing::hit_by(&mut w, 1, 0);
        run(&mut w, 5.0);
        assert_eq!(count(&w, "kills"), 0.0);
        w.triggers.switches[0].active = true;
        w.tick();
        assert!(w.destroyed(1));
        assert_eq!(count(&w, "kills"), 1.0);
    }

    #[test]
    fn a_death_in_the_fight_is_heard_by_every_trigger_once() {
        let killed = || element("actor_destroys_actor", vec![any(), any()]);
        let mut w = with(
            veterans(),
            vec![
                heard(1, true, vec![killed()], vec![incr("first")]),
                heard(2, true, vec![killed()], vec![incr("second")]),
            ],
            &[("first", 0.0), ("second", 0.0)],
        );
        w.tick();
        // As the next tick's fight kills it, before that tick's pass.
        w.kill(1);
        run(&mut w, 1.0);
        assert_eq!((count(&w, "first"), count(&w, "second")), (2.0, 2.0));
    }

    #[test]
    fn removing_the_dead_takes_their_remains_off_at_once() {
        let removed = |id| element("object_removed", vec![actor_id(id)]);
        let mut w = veterans();
        w.rules
            .remains
            .insert(w.units[0].template.clone(), [60.0, 10.0]);
        let ticks = w.time;
        w.units[0].die(ticks);
        run(&mut w, 5.0);
        assert!(w.unit_on_map(0));
        let id = w.units[0].id;
        assert!(w.run_effect(&removed(id)).is_some());
        assert!(!w.unit_on_map(0));
        assert!(w.run_effect(&removed(id)).is_none());
        let mut w = crate::testing::headquarters();
        w.rules
            .remains
            .insert(w.buildings[0].template.clone(), [60.0, 10.0]);
        w.fall(0, None);
        run(&mut w, 5.0);
        assert!(w.building_on_map(0));
        let id = w.buildings[0].id;
        assert!(w.run_effect(&removed(id)).is_some());
        assert!(!w.building_on_map(0));
    }

    fn string(source: &str, s: &str) -> Parameter {
        parameter("ma_string", source, Value::String(s.into()))
    }

    #[test]
    fn triggers_show_and_play_things_for_every_player() {
        let mut w = veterans();
        w.rules.sounds.insert(Id::from("company_engaged_sfx"));
        w.rules.vfx.insert(Id::from("v1_explosion"));
        let sound = |id| string("mi_sound", id);
        let shown = |w: &World| w.triggers.shown.last().map(|s| s.scripted.clone());
        assert!(
            w.run_effect(&element("play_sound", vec![sound("nothing")]))
                .is_none()
        );
        assert!(
            w.run_effect(&element("play_sound", vec![sound("company_engaged_sfx")]))
                .is_some()
        );
        let audio = Id::from("company_engaged_sfx");
        assert_eq!(
            shown(&w),
            Some(Scripted::Sound {
                audio: audio.clone(),
                at: None
            })
        );
        let placed = element(
            "play_sound_at_location",
            vec![sound("company_engaged_sfx"), place([3.0, 4.0])],
        );
        assert!(w.run_effect(&placed).is_some());
        assert_eq!(
            shown(&w),
            Some(Scripted::Sound {
                audio,
                at: Some([3.0, 4.0])
            })
        );
        let vfx = element(
            "vfx_at_location_with_rotation",
            vec![string("mi_vfx", "v1_explosion"), place([3.0, 4.0]), int(90)],
        );
        assert!(w.run_effect(&vfx).is_some());
        let explosion = Scripted::Vfx {
            vfx: Id::from("v1_explosion"),
            at: [3.0, 4.0],
            degrees: 90.0,
        };
        assert_eq!(shown(&w), Some(explosion));
        // A regiment flashes as its units.
        assert!(
            w.run_effect(&element("flash_actor", vec![actor_id(1)]))
                .is_some()
        );
        let units = w.organizations[0]
            .units
            .iter()
            .map(|&u| crate::Target::Unit(u));
        let flash = Scripted::Flash {
            organization: Some(0),
            things: units.collect(),
        };
        assert_eq!(shown(&w), Some(flash));
        assert!(
            w.run_effect(&element("flash_actor", vec![named("nobody")]))
                .is_none()
        );
        let button = element(
            "flash_ui_button",
            vec![string("mi_script_command", "ActorCommand move")],
        );
        assert!(w.run_effect(&button).is_some());
        assert_eq!(
            shown(&w),
            Some(Scripted::FlashButton("ActorCommand move".into()))
        );
        let unit = w.units[0].id;
        let build = element(
            "actor_performs_animation",
            vec![actor_id(unit), string("mi_animation", "build1")],
        );
        let template = w.units[0].template.clone();
        (w.rules.animations).insert(template, [(Id::from("build1"), 1.0)].into());
        assert!(w.run_effect(&build).is_some());
        let animation = Scripted::Animation {
            thing: crate::Target::Unit(0),
            animation: Id::from("build1"),
        };
        assert_eq!(shown(&w), Some(animation));
        let snow = element("change_weather", vec![string("mi_weather", "snow_heavy")]);
        assert!(w.run_effect(&snow).is_some());
        assert_eq!(shown(&w), Some(Scripted::Weather(Id::from("snow_heavy"))));
    }

    #[test]
    fn a_lone_unit_named_by_its_id_plays_an_animation() {
        let mut truck = crate::testing::truck();
        (truck.id, truck.owner, truck.members[0].id) = (6, 1, 6);
        let mut w = World::from_organizations(
            at_war(),
            tgmap::Pathing::uniform(40, tgmap::Domain::Land),
            &[truck],
        );
        let play = |name: &str| {
            element(
                "actor_performs_animation",
                vec![actor_id(6), string("mi_animation", name)],
            )
        };
        let (build, dance) = (play("build1"), play("dance"));
        // Its model has to have it.
        assert!(w.run_effect(&build).is_none());
        let template = w.units[0].template.clone();
        let animations = [(Id::from("idle"), 1.0), (Id::from("Build1"), 2.0)].into();
        w.rules.animations.insert(template, animations);
        assert!(w.run_effect(&dance).is_none());
        assert!(w.triggers.shown.is_empty());
        assert!(w.run_effect(&build).is_some());
        let shown = w.triggers.shown.last().map(|s| s.scripted.clone());
        let animation = Scripted::Animation {
            thing: crate::Target::Unit(0),
            animation: Id::from("build1"),
        };
        assert_eq!(shown, Some(animation));
    }

    /// `w` with its unit `u` able to play `build1` for 2 seconds, and the
    /// effect that has it.
    fn plays_build1(w: &mut World, u: usize) -> Element {
        let template = w.units[u].template.clone();
        (w.rules.animations).insert(template, [(Id::from("build1"), 2.0)].into());
        element(
            "actor_performs_animation",
            vec![actor_id(w.units[u].id), string("mi_animation", "build1")],
        )
    }

    #[test]
    fn a_man_is_locked_while_a_trigger_plays_his_animation() {
        let mut w = foes();
        let build = plays_build1(&mut w, 0);
        assert!(w.run_effect(&build).is_some());
        assert!(w.locked(2) && !w.locked(1));
        run(&mut w, 1.9);
        assert!(w.locked(2));
        run(&mut w, 0.2);
        assert!(!w.locked(2));
        // A building has no character to play it.
        let mut w =
            crate::testing::with_buildings(foes(), &[crate::testing::building(9, 2, [5.0, 5.0])]);
        let template = w.buildings[0].template.clone();
        (w.rules.animations).insert(template, [(Id::from("build1"), 2.0)].into());
        let build = element(
            "actor_performs_animation",
            vec![actor_id(9), string("mi_animation", "build1")],
        );
        assert!(w.run_effect(&build).is_none());
        assert!(!w.locked(9));
    }

    #[test]
    fn a_man_on_the_move_stops_to_play_it_then_walks_on_still_locked() {
        let mut w = foes();
        let from = w.units[0].position;
        move_to(&mut w, 1, 0, [from[0], from[1] + 20.0]);
        run(&mut w, 1.0);
        let build = plays_build1(&mut w, 0);
        assert!(w.run_effect(&build).is_some());
        let stopped = w.units[0].position;
        w.tick();
        assert_eq!(w.units[0].position, stopped);
        // He walks on by his next look, cutting it short.
        run(&mut w, 1.3);
        assert!(w.units[0].position != stopped);
        assert!(w.units[0].performing.is_none());
        // And stays locked past its end, till a trigger unlocks him.
        run(&mut w, 2.0);
        assert!(w.locked(2));
        assert!(w.run_effect(&element("actors_unlock", vec![])).is_some());
        assert!(!w.locked(2));
    }

    #[test]
    fn a_trigger_sends_a_message_to_a_side() {
        let mut w = veterans();
        let text = string("mi_localized_string", "trigger_18_element_6");
        let to = element("kingdom_display_message", vec![kingdom(1), text.clone()]);
        assert!(w.run_effect(&to).is_some());
        let message = Notice::Message {
            player: Some(1),
            text: "trigger_18_element_6".into(),
        };
        assert!(w.notices.contains(&message));
        let nobody = element("kingdom_display_message", vec![kingdom(99), text]);
        assert!(w.run_effect(&nobody).is_none());
    }

    #[test]
    fn speech_with_no_audio_is_found_as_the_map_loads() {
        let speak = |id: &str| element("play_speech", vec![string("mi_sound", id)]);
        let w = with(
            veterans(),
            vec![trigger(
                1,
                false,
                false,
                Vec::new(),
                vec![speak("allies01_intro"), speak("gone")],
            )],
            &[],
        );
        let sounds = [Id::from("allies01_intro")].into();
        assert_eq!(w.triggers.unheard_speech(&sounds), ["gone"]);
    }

    #[test]
    fn a_video_played_ends_when_a_player_says_so() {
        let video = || string("mi_string", "/Video/Campaign/AxisVictory.bik");
        let ended = element("cutscene_complete", vec![video()]);
        let mut w = with(
            veterans(),
            vec![
                trigger(
                    1,
                    true,
                    false,
                    Vec::new(),
                    vec![element("play_cutscene", vec![video()])],
                ),
                heard(2, true, vec![ended], vec![incr("ended")]),
            ],
            &[("ended", 0.0)],
        );
        let end = || crate::Command::CutsceneEnded {
            video: "/video/campaign/axisvictory.BIK".into(),
        };
        assert!(w.apply(1, end()).is_err());
        w.tick();
        let played = w.triggers.shown.iter().map(|s| &s.scripted);
        assert!(played.eq([&Scripted::Cutscene(
            "/Video/Campaign/AxisVictory.bik".into()
        )]));
        w.tick();
        assert_eq!(count(&w, "ended"), 0.0);
        w.apply(1, end()).unwrap();
        // Another player's machine says so too, too late to count twice.
        assert!(w.apply(2, end()).is_err());
        w.tick();
        w.tick();
        assert_eq!(count(&w, "ended"), 1.0);
        w.tick();
        assert_eq!(count(&w, "ended"), 1.0);
    }

    #[test]
    fn money_is_given_to_a_side() {
        let gives = element(
            "kingdom_gains_value_primary_resource",
            vec![kingdom(1), int(1000)],
        );
        let mut w = running(vec![gives]);
        let had = w.stockpile(1);
        w.tick();
        assert!((w.stockpile(1) - had - 1000.0).abs() < 1e-3);
    }

    fn command(text: &str) -> Parameter {
        parameter(
            "ma_script_command",
            "mi_script_command",
            Value::String(text.into()),
        )
    }

    #[test]
    fn a_command_is_heard_only_while_the_map_listens_for_it() {
        let listen = element(
            "effect_ui_script_listen",
            vec![command("ActorCommand move"), boolean(1)],
        );
        let stop = element(
            "effect_ui_script_listen",
            vec![command("ActorCommand move"), boolean(0)],
        );
        let heard_move = element("event_script_heard", vec![command("ActorCommand move")]);
        let mut w = with(
            veterans(),
            vec![
                trigger(1, true, false, Vec::new(), vec![listen]),
                heard(2, true, vec![heard_move], vec![incr("moves")]),
                trigger(3, false, false, Vec::new(), vec![stop]),
            ],
            &[("moves", 0.0)],
        );
        // Not yet listened for when it ran.
        let early = w.apply(
            1,
            crate::Command::Heard {
                command: "ActorCommand move".into(),
            },
        );
        assert!(early.is_err());
        w.tick();
        assert_eq!(count(&w, "moves"), 0.0);
        assert!(w.triggers.listening.contains("actorcommand move"));
        w.apply(
            1,
            crate::Command::Heard {
                command: "actorcommand MOVE".into(),
            },
        )
        .unwrap();
        w.tick();
        assert_eq!(count(&w, "moves"), 1.0);
        w.tick();
        assert_eq!(count(&w, "moves"), 1.0);
        w.triggers.switches[2].active = true;
        w.tick();
        let late = w.apply(
            1,
            crate::Command::Heard {
                command: "ActorCommand move".into(),
            },
        );
        assert!(late.is_err());
        w.tick();
        assert_eq!(count(&w, "moves"), 1.0);
        let stop = element(
            "effect_ui_script_listen",
            vec![command("ActorCommand move"), boolean(0)],
        );
        assert!(w.run_effect(&stop).is_none());
    }

    /// Two regiments of player 1's, ids 1 and 3 with units 2 and 4, at
    /// 10, 10 and 10, 20, and the map's areas.
    fn among(areas: Vec<tgmap::Area>, triggers: Vec<Trigger>, variables: &[(&str, f32)]) -> World {
        let fighters = vec![soldier(vec![]), soldier(vec![])];
        let mut w = with(battle(&[1, 1], fighters, at_war()), triggers, variables);
        let soft = tgdata::Shape::Circle { radius: 1.0 };
        w.triggers.organization_soft = std::sync::Arc::new([("squad".into(), soft)].into());
        w.triggers.inside = vec![Vec::new(); areas.len()];
        w.triggers.areas = areas.into();
        w
    }

    fn circle(id: u32, position: [f32; 2], radius: f32) -> tgmap::Area {
        tgmap::Area {
            id,
            name: String::new(),
            position,
            facing: [0.0, -1.0],
            outline: tgmap::AreaShape::Circle,
            radius,
        }
    }

    /// A box 4 a side.
    fn square(id: u32, position: [f32; 2]) -> tgmap::Area {
        tgmap::Area {
            outline: tgmap::AreaShape::Box {
                low: [-2.0, -2.0],
                high: [2.0, 2.0],
            },
            ..circle(id, position, libm::hypotf(2.0, 2.0))
        }
    }

    fn area(id: u32) -> Parameter {
        parameter("ma_area", "mi_area", Value::Int(id))
    }

    #[test]
    fn things_enter_an_area_each_time_they_come_into_it() {
        let entered = |actor| element("actor_enters_area", vec![actor, area(7)]);
        let mut w = among(
            vec![circle(7, [10.0, 10.0], 2.0)],
            vec![
                heard(1, true, vec![entered(any())], vec![incr("any")]),
                heard(2, true, vec![entered(actor_id(3))], vec![incr("named")]),
            ],
            &[("any", 0.0), ("named", 0.0)],
        );
        // What stands in it at the start enters on the first time: the
        // regiment and its unit, each.
        w.tick();
        assert_eq!((count(&w, "any"), count(&w, "named")), (2.0, 0.0));
        w.tick();
        assert_eq!(count(&w, "any"), 2.0);
        // A regiment enters by its leader's place.
        w.units[1].position = [11.0, 10.0];
        w.tick();
        assert_eq!((count(&w, "any"), count(&w, "named")), (4.0, 1.0));
        // Leaving and coming back enters again.
        w.units[1].position = [10.0, 20.0];
        w.tick();
        w.units[1].position = [11.0, 10.0];
        w.tick();
        assert_eq!((count(&w, "any"), count(&w, "named")), (6.0, 2.0));
        // The dying leave.
        let ticks = w.time;
        w.units[1].die(ticks);
        w.tick();
        assert_eq!(
            w.triggers.inside[0],
            [Thing::Unit(0), Thing::Organization(0)]
        );
    }

    #[test]
    fn what_cant_be_targeted_is_never_in_an_area() {
        let mut w = among(vec![circle(7, [10.0, 10.0], 2.0)], Vec::new(), &[]);
        w.units[0].fighter_mut().targetable = false;
        w.tick();
        assert_eq!(w.triggers.inside[0], [Thing::Organization(0)]);
    }

    #[test]
    fn a_thing_with_an_id_used_again_enters_on_every_check() {
        let entered = element("actor_enters_area", vec![any(), area(7)]);
        let mut w = among(
            vec![circle(7, [10.0, 10.0], 2.0)],
            vec![heard(1, true, vec![entered], vec![incr("any")])],
            &[("any", 0.0)],
        );
        w.units[0].id = 70_000;
        w.tick();
        w.tick();
        w.tick();
        // The regiment once, its unit every time.
        assert_eq!(count(&w, "any"), 4.0);
    }

    #[test]
    fn a_truck_and_its_building_are_the_same_thing_to_an_area() {
        let entered = element("actor_enters_area", vec![any(), area(7)]);
        let mut w = with(
            crate::testing::headquarters(),
            vec![heard(1, true, vec![entered], vec![incr("any")])],
            &[("any", 0.0)],
        );
        w.triggers.inside = vec![Vec::new()];
        w.triggers.areas = vec![circle(7, [40.0, 40.0], 12.0)].into();
        (w.rules.packing).insert("depot".into(), crate::testing::packs());
        let mut t = crate::testing::truck();
        t.owner = 1;
        t.renumber(9);
        t.place([40.0, 34.0], [0.0, 1.0]);
        let r = w.add_organization(&t);
        // The truck enters, and its organization.
        w.tick();
        assert_eq!(count(&w, "any"), 2.0);
        w.apply(
            1,
            crate::Command::Unpack {
                organization: r,
                at: [40.0, 40.0],
                facing: [0.0, -1.0],
            },
        )
        .unwrap();
        run(&mut w, 12.0);
        let depot = w.buildings.len() - 1;
        assert_eq!(w.buildings[depot].id, 9);
        assert_eq!(w.triggers.inside[0], [Thing::Building(depot)]);
        assert_eq!(count(&w, "any"), 2.0);
        // Packing up again hands the truck the building's place.
        w.apply(1, crate::Command::Pack { building: depot })
            .unwrap();
        run(&mut w, 12.0);
        let u = w.organizations[r].units[0];
        assert!(w.triggers.inside[0].contains(&Thing::Unit(u)));
        assert_eq!(count(&w, "any"), 2.0);
    }

    #[test]
    fn being_inside_is_tested_by_outline_or_for_anything_by_the_list_test() {
        let inside = |actor| element("actor_inside_area", vec![actor, area(7)]);
        let condition = parameter("ma_actor", "mi_actor_condition", Value::Int(0));
        let first = element("actor_owned_by_kingdom", vec![condition, kingdom(1)]);
        let mut w = among(
            vec![square(7, [10.0, 23.5])],
            vec![
                trigger(
                    1,
                    true,
                    true,
                    vec![inside(actor_id(3))],
                    vec![incr("named")],
                ),
                trigger(2, true, true, vec![inside(any()), first], vec![incr("any")]),
            ],
            &[("named", 0.0), ("any", 0.0)],
        );
        // Regiment 3 at 10, 20 is 3.5 off the middle of the box's side:
        // within the area's radius grown by its own, but 1.5 from the
        // outline.
        w.tick();
        assert_eq!((count(&w, "named"), count(&w, "any")), (0.0, 1.0));
        w.units[1].position = [10.0, 21.0];
        w.tick();
        assert_eq!((count(&w, "named"), count(&w, "any")), (1.0, 2.0));
    }

    #[test]
    fn regiments_are_made_for_a_side_by_name() {
        let make = |id: &str, name: &str| {
            let name = parameter("ma_string", "mi_string", Value::String(name.into()));
            element(
                "organization_create_named",
                vec![template(id), kingdom(1), place([30.0, 30.0]), name],
            )
        };
        let named = named("help");
        let owned = element("actor_owned_by_kingdom", vec![named, kingdom(1)]);
        let mut w = with(
            battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war()),
            vec![
                trigger(
                    1,
                    true,
                    false,
                    vec![],
                    vec![make("company", "Help"), make("", "Nothing")],
                ),
                trigger(2, true, true, vec![owned], vec![incr("found")]),
            ],
            &[("found", 0.0)],
        );
        let company = crate::testing::raised_company(&mut w, 1);
        w.rules.raisable.insert("company".into(), company);
        let before = (w.organizations.len(), w.units.len());
        w.tick();
        w.tick();
        assert_eq!(
            (w.organizations.len(), w.units.len()),
            (before.0 + 1, before.1 + 3)
        );
        let made = w.organizations.last().unwrap();
        assert_eq!((made.owner, made.template.as_str()), (1, "company"));
        assert!(made.position[0] > 25.0 && made.position[1] > 25.0);
        assert!(count(&w, "found") >= 1.0);
    }

    #[test]
    fn buildings_are_made_standing_and_finished_clear_of_others() {
        let template = parameter(
            "ma_actor_data",
            "mi_actor_data_named",
            Value::String("pole".into()),
        );
        let name = parameter("ma_string", "mi_string", Value::String("Pole".into()));
        let make = element(
            "actor_create_named",
            vec![template, kingdom(1), place([40.0, 40.0]), name],
        );
        let mut w = with(
            battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war()),
            vec![trigger(1, true, false, vec![], vec![make.clone(), make])],
            &[],
        );
        let mut pole = crate::testing::building(0, 0, [0.0, 0.0]);
        pole.template = "pole".into();
        w.rules.made_buildings.insert("pole".into(), pole);
        let before = w.buildings.len();
        w.tick();
        // The second is refused, the name being taken.
        assert_eq!(w.buildings.len(), before + 1);
        let b = &w.buildings[before];
        assert_eq!((b.owner, b.position), (1, [40.0, 40.0]));
        assert!(b.standing() && !b.constructing && b.unpacking.is_none());
        assert_eq!(w.by_id(b.id), Some(Thing::Building(before)));
        // It faces the default way wherever it's made.
        assert_eq!(b.facing, [0.0, -1.0]);
        // Another made there finds a spot just clear of its footprint, but
        // without the room buildings keep apart, so it's dropped.
        assert!(!w.make_named(&"pole".into(), 1, [40.0, 40.0], ""));
        assert_eq!(w.buildings.len(), before + 1);
        // Far enough off, it stands.
        assert!(w.make_named(&"pole".into(), 1, [60.0, 40.0], ""));
    }

    #[test]
    fn props_are_made_clear_of_units_and_named_until_taken_away() {
        let make = |template: &str, at: [f32; 2], name: &str| {
            let template = parameter(
                "ma_unit_data",
                "mi_unit_data",
                Value::String(template.into()),
            );
            let name = parameter("ma_string", "mi_string", Value::String(name.into()));
            element(
                "unit_create_named",
                vec![template, kingdom(1), place(at), name],
            )
        };
        let mut w = with(
            battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war()),
            vec![
                trigger(
                    1,
                    true,
                    false,
                    vec![],
                    vec![
                        // On regiment 1's unit, so it goes to the first clear point round it.
                        make("eye", [10.0, 10.0], "Eye"),
                        make("marker", [40.0, 40.0], "Marker"),
                        // The name's taken.
                        make("eye", [40.0, 40.0], "eye"),
                    ],
                ),
                trigger(
                    2,
                    false,
                    false,
                    vec![],
                    vec![element("object_removed", vec![named("Eye")])],
                ),
                trigger(
                    3,
                    false,
                    false,
                    vec![],
                    vec![element("object_destroyed", vec![named("Marker")])],
                ),
            ],
            &[],
        );
        let prop = |ownable, health| tgmap::PropTemplate {
            ownable,
            health,
            shape: tgdata::Shape::Circle { radius: 0.2 },
            blocks: false,
        };
        w.rules.props.insert("eye".into(), prop(true, None));
        w.rules
            .props
            .insert("marker".into(), prop(false, Some(500.0)));
        w.units[0].shape = Some(tgdata::Shape::Circle { radius: 0.5 });
        w.tick();
        assert_eq!(w.props.len(), 2);
        let (eye, marker) = (&w.props[0], &w.props[1]);
        assert_eq!((eye.owner, marker.owner), (Some(1), None));
        assert_ne!(eye.position, [10.0, 10.0]);
        let away = [eye.position[0] - 10.0, eye.position[1] - 10.0];
        let length = libm::hypotf(away[0], away[1]);
        assert!((eye.facing[0] - away[0] / length).abs() < 1e-5);
        assert_eq!(
            (marker.position, marker.facing),
            ([40.0, 40.0], [0.0, -1.0])
        );
        // Removed, the sight-giver frees its name; destroyed, the marker
        // with health lies as remains, still bearing its.
        w.triggers.switches[1].active = true;
        w.triggers.switches[2].active = true;
        w.tick();
        assert!(w.props[0].gone && !w.props[1].gone && w.props[1].died.is_some());
        assert!(!w.name_taken("eye") && w.name_taken("MARKER"));
    }

    #[test]
    fn a_selection_is_tested_by_thing_and_by_template() {
        let by_thing = element("actor_selected_by_kingdom", vec![actor_id(1), kingdom(1)]);
        let unit = element("actor_selected_by_kingdom", vec![actor_id(2), kingdom(1)]);
        let theirs = element("actor_selected_by_kingdom", vec![actor_id(1), kingdom(2)]);
        let by_template = |k| {
            element(
                "actor_data_selected_by_kingdom",
                vec![template("squad"), kingdom(k)],
            )
        };
        let w = with(
            veterans(),
            vec![
                heard(1, true, Vec::new(), Vec::new()),
                trigger(2, true, true, vec![by_thing], vec![incr("regiment")]),
                trigger(3, true, true, vec![unit], vec![incr("unit")]),
                trigger(4, true, true, vec![theirs], vec![incr("theirs")]),
                trigger(5, true, true, vec![by_template(1)], vec![incr("template")]),
            ],
            &[
                ("regiment", 0.0),
                ("unit", 0.0),
                ("theirs", 0.0),
                ("template", 0.0),
            ],
        );
        let mut w = w;
        assert!(w.triggers.watches_selection);
        w.organizations[0].template = Id::from("squad");
        let select = crate::Command::Select {
            pieces: vec![crate::Piece::Organization(0)],
        };
        w.apply(1, select).unwrap();
        w.tick();
        let counts = ["regiment", "unit", "theirs", "template"].map(|n| count(&w, n));
        assert_eq!(counts, [1.0, 0.0, 0.0, 1.0]);
        let nowhere = crate::Command::Select {
            pieces: vec![crate::Piece::Building(9)],
        };
        assert!(w.apply(1, nowhere).is_err());
    }

    fn place(at: [f32; 2]) -> Parameter {
        parameter(
            "ma_location",
            "mi_location",
            Value::Location([at[0], at[1], 0.0]),
        )
    }

    fn order(id: &str) -> Parameter {
        parameter("ma_command", "mi_command", Value::String(id.into()))
    }

    /// Two regiments at war, 1 (player 1's) and 3 (player 2's), out of
    /// each other's range, with no triggers.
    fn foes() -> World {
        let rifle = || crate::testing::rifle(5.0, 10.0);
        let fighters = vec![soldier(vec![rifle()]), soldier(vec![rifle()])];
        let mut w = battle(&[1, 2], fighters, at_war());
        w.units[1].position = [30.0, 30.0];
        crate::testing::put_organization(&mut w, 1, [30.0, 30.0]);
        w
    }

    #[test]
    fn a_trigger_moves_a_regiment_to_a_place() {
        let mut w = foes();
        let moves = element(
            "actor_moves_to_location",
            vec![actor_id(1), place([10.0, 20.0]), int(0)],
        );
        assert!(w.run_effect(&moves).is_some());
        run(&mut w, 10.0);
        assert!(crate::testing::near(w.centre(0), [10.0, 20.0]));
        // What isn't there can't be moved.
        let nobody = element(
            "actor_moves_to_location",
            vec![actor_id(99), place([10.0, 20.0]), int(0)],
        );
        assert!(w.run_effect(&nobody).is_none());
    }

    #[test]
    fn a_trigger_orders_an_attack_on_an_enemy_as_a_player_would() {
        let mut w = foes();
        let kill = |by, on| {
            element(
                "actor_performs_command_on_actor",
                vec![actor_id(by), order("kill"), actor_id(on)],
            )
        };
        assert!(w.run_effect(&kill(1, 3)).is_some());
        assert_eq!(
            w.organizations[0].order,
            crate::Order::Pursue(crate::Piece::Organization(1))
        );
        assert_eq!(w.organizations[0].task.quarry, None);
        // Named by one of its units, the enemy is that unit itself.
        assert!(w.run_effect(&kill(1, 4)).is_some());
        assert_eq!(
            w.organizations[0].order,
            crate::Order::Pursue(crate::Piece::Organization(1))
        );
        assert_eq!(w.organizations[0].task.quarry, Some(1));
        // Any side's thing takes a trigger's orders.
        assert!(w.run_effect(&kill(3, 1)).is_some());
        assert_eq!(
            w.organizations[1].order,
            crate::Order::Pursue(crate::Piece::Organization(0))
        );
        // Nothing to attack, it moves onto the thing instead: a refusal
        // would leave it pursuing.
        w.organizations[1].owner = 1;
        assert!(w.run_effect(&kill(3, 1)).is_some());
        assert_eq!(w.organizations[1].order, crate::Order::Move);
        assert!(w.organizations[1].task.follow.is_some());
        // Given to nothing, or on nothing, it fails.
        assert!(w.run_effect(&kill(99, 1)).is_none());
        assert!(w.run_effect(&kill(1, 99)).is_none());
    }

    #[test]
    fn a_trigger_orders_commands_at_a_place() {
        let mut w = foes();
        let at = |c: &str| {
            element(
                "actor_performs_command_at_location",
                vec![actor_id(3), order(c), place([30.0, 10.0])],
            )
        };
        // Killing at a place is a plain move there.
        assert!(w.run_effect(&at("kill")).is_some());
        assert_eq!(w.organizations[1].order, crate::Order::Move);
        assert_eq!(w.destination(1), [30.0, 10.0]);
        assert!(w.run_effect(&at("guard")).is_some());
        assert!(w.organizations[1].task.guard.is_some());
        assert!(w.run_effect(&at("move")).is_some());
        assert_eq!(w.organizations[1].order, crate::Order::Move);
        assert!(w.organizations[1].task.guard.is_none());
        // One it doesn't offer it refuses, carrying on as it was, though
        // the order's been given.
        assert!(w.run_effect(&at("unpack")).is_some());
        assert!(w.run_effect(&at("dance")).is_some());
        assert_eq!(w.organizations[1].order, crate::Order::Move);
    }

    #[test]
    fn a_trigger_places_team_command_flares_on_a_place_or_a_thing() {
        let mut w = foes();
        let flare = |command: &str, on_thing| tgdata::Flare {
            command: command.into(),
            on_thing,
            duration: 180.0,
            offset: [0.0; 3],
            all_allies: [1.0; 3],
        };
        (w.rules.flares).insert("attack_location_flare".into(), flare("kill", false));
        (w.rules.flares).insert("defend_actor_flare".into(), flare("guard", true));
        let template =
            |source: &str, id: &str| parameter("ma_flare", source, Value::String(id.into()));
        let at = element(
            "team_command_flare_on_position",
            vec![
                template("mi_flare_data_location", "attack_location_flare"),
                kingdom(1),
                place([10.0, 30.0]),
                int(999999),
            ],
        );
        assert!(w.run_effect(&at).is_some());
        // A unit's flare is on its regiment.
        let on = element(
            "team_command_flare_on_actor",
            vec![
                template("mi_flare_data_actor", "defend_actor_flare"),
                kingdom(1),
                actor_id(2),
                fixed(1e9),
            ],
        );
        assert!(w.run_effect(&on).is_some());
        assert_eq!(w.flares[1].on, Some(crate::Piece::Organization(0)));
        // The wrong kind for its aim fails.
        let wrong = element(
            "team_command_flare_on_actor",
            vec![
                template("mi_flare_data_actor", "attack_location_flare"),
                kingdom(1),
                actor_id(2),
                int(300),
            ],
        );
        assert!(w.run_effect(&wrong).is_none());
        assert_eq!(w.flares.len(), 2);
    }

    #[test]
    fn a_trigger_can_move_a_regiment_slower_until_it_arrives() {
        let mut w = foes();
        let top = w.regiment_speed(0);
        let moves = |pace: Parameter| {
            element(
                "actor_moves_to_location",
                vec![actor_id(1), place([10.0, 30.0]), pace],
            )
        };
        assert!(w.run_effect(&moves(fixed(0.5))).is_some());
        assert_eq!(w.regiment_speed(0), top / 2.0);
        let at = |w: &World| w.units[0].position[1];
        run(&mut w, 1.0);
        let slow = at(&w) - 10.0;
        // Another order goes at top speed.
        assert!(w.run_effect(&moves(int(0))).is_some());
        assert_eq!(w.regiment_speed(0), top);
        let from = at(&w);
        run(&mut w, 1.0);
        assert!(at(&w) - from > slow * 1.5);
        assert!(w.run_effect(&moves(fixed(0.5))).is_some());
        run(&mut w, 30.0);
        assert_eq!(w.regiment_speed(0), top);
    }

    #[test]
    fn locking_stops_everything_until_unlocked_or_ordered() {
        let mut w = foes();
        move_to(&mut w, 2, 1, [30.0, 0.0]);
        assert!(w.run_effect(&element("actors_lock", vec![])).is_some());
        assert!(w.locked(1) && w.locked(2) && w.locked(3) && w.locked(4));
        run(&mut w, 5.0);
        assert!(crate::testing::near(w.centre(1), [30.0, 30.0]));
        // An order to a regiment unlocks it and its units.
        let moves = element(
            "actor_moves_to_location",
            vec![actor_id(1), place([10.0, 20.0]), int(0)],
        );
        assert!(w.run_effect(&moves).is_some());
        assert!(!w.locked(1) && !w.locked(2) && w.locked(3));
        assert!(w.run_effect(&element("actors_unlock", vec![])).is_some());
        assert!(!w.locked(3) && !w.locked(4));
    }

    #[test]
    fn a_trigger_moves_a_sides_things_in_an_area() {
        let mut w = among(vec![circle(7, [10.0, 10.0], 3.0)], vec![], &[]);
        w.units[1].position = [10.0, 12.0];
        crate::testing::put_organization(&mut w, 1, [10.0, 12.0]);
        w.organizations[1].owner = 2;
        w.triggers.inside = vec![vec![
            Thing::Organization(0),
            Thing::Unit(0),
            Thing::Organization(1),
            Thing::Unit(1),
        ]];
        let moves = |k| {
            element(
                "kingdom_actors_in_area_move_to_location",
                vec![kingdom(k), area(7), place([30.0, 30.0])],
            )
        };
        assert!(w.run_effect(&moves(1)).is_some());
        w.plan_pending();
        assert_eq!(w.organizations[0].position, [30.0, 30.0]);
        assert_eq!(w.organizations[1].position, [10.0, 12.0]);
        // Nobody of the side there is still success.
        assert!(w.run_effect(&moves(3)).is_some());
        w.plan_pending();
        let nowhere = element(
            "kingdom_actors_in_area_move_to_location",
            vec![kingdom(1), area(8), place([30.0, 30.0])],
        );
        assert!(w.run_effect(&nowhere).is_none());
    }

    #[test]
    fn a_trigger_moves_a_unit_in_the_area_without_its_regiment_on_its_own() {
        let mut w = among(vec![circle(7, [10.0, 10.0], 3.0)], vec![], &[]);
        w.triggers.inside = vec![vec![Thing::Unit(0), Thing::Unit(1)]];
        let moves = element(
            "kingdom_actors_in_area_move_to_location",
            vec![kingdom(1), area(7), place([10.0, 14.0])],
        );
        assert!(w.run_effect(&moves).is_some());
        w.plan_pending();
        // Each unit takes the order itself, its regiment not ordered.
        for r in 0..2 {
            assert_eq!(w.organizations[r].position, w.units[r].position);
            assert!(w.units[r].astray.is_some());
        }
        // So does one named alone.
        let mut w = foes();
        let moves = element(
            "actor_moves_to_location",
            vec![actor_id(2), place([10.0, 14.0]), int(0)],
        );
        assert!(w.run_effect(&moves).is_some());
        assert!(w.units[0].astray.is_some());
        assert_eq!(w.organizations[0].position, [10.0, 10.0]);
    }

    #[test]
    fn switching_off_a_sides_computer_control_stops_its_things() {
        let mut w = foes();
        move_to(&mut w, 2, 1, [30.0, 0.0]);
        let off = element("sai_disabled_for_kingdom", vec![kingdom(2)]);
        assert!(w.run_effect(&off).is_some());
        assert!(!w.computer_may_play(2) && !w.computer_may_order(1));
        assert!(w.computer_may_play(1));
        run(&mut w, 5.0);
        assert!(crate::testing::near(w.centre(1), [30.0, 30.0]));
        let on = element("sai_enabled_for_kingdom", vec![kingdom(2)]);
        assert!(w.run_effect(&on).is_some());
        assert!(w.computer_may_play(2) && w.computer_may_order(1));
    }

    #[test]
    fn switching_off_a_things_computer_control_leaves_the_rest() {
        let mut w = foes();
        let set = |on: bool, id| {
            let name = if on {
                "sai_enabled_for_actor"
            } else {
                "sai_disabled_for_actor"
            };
            element(name, vec![actor_id(id)])
        };
        assert!(w.run_effect(&set(false, 3)).is_some());
        assert!(w.computer_may_play(2) && !w.computer_may_order(1));
        assert!(w.computer_may_order(0));
        assert!(w.run_effect(&set(false, 99)).is_none());
        assert!(w.run_effect(&set(true, 3)).is_some());
        assert!(w.computer_may_order(1));
    }

    #[test]
    fn a_trigger_orders_a_bombardment_and_artillery_attacks_what_it_attacks() {
        let mortar = tgdata::Weapon {
            bombard: true,
            area: 2.0,
            ..crate::testing::rifle(30.0, 10.0)
        };
        let fighters = vec![soldier(vec![mortar]), soldier(vec![])];
        let mut w = battle(&[1, 2], fighters, at_war());
        w.organizations[1].formations[0].aggressive = false;
        w.units[1].position = [10.0, 35.0];
        crate::testing::put_organization(&mut w, 1, [10.0, 35.0]);
        let shelled = |w: &World| w.organizations[0].task.bombard.map(|b| b.target);
        let at = element(
            "actor_performs_command_at_location",
            vec![actor_id(1), order("bombard"), place([20.0, 20.0])],
        );
        assert!(w.run_effect(&at).is_some());
        assert_eq!(shelled(&w), Some(crate::Shelled::Place([20.0, 20.0])));
        let enemy = crate::Shelled::Thing(crate::Piece::Organization(1));
        let on = |c: &str| {
            element(
                "actor_performs_command_on_actor",
                vec![actor_id(1), order(c), actor_id(3)],
            )
        };
        assert!(w.run_effect(&on("move")).is_some());
        assert_eq!(shelled(&w), None);
        // A regiment of artillery attacks as any other.
        assert!(w.run_effect(&on("kill")).is_some());
        assert_eq!(shelled(&w), None);
        assert_eq!(
            w.organizations[0].order,
            crate::Order::Pursue(crate::Piece::Organization(1))
        );
        assert!(w.run_effect(&on("bombard")).is_some());
        assert_eq!(shelled(&w), Some(enemy));
        // What can't bombard refuses it.
        let bombard = element(
            "actor_performs_command_on_actor",
            vec![actor_id(3), order("bombard"), actor_id(1)],
        );
        assert!(w.run_effect(&bombard).is_some());
        assert_eq!(w.organizations[1].task.bombard, None);
    }

    #[test]
    fn a_mortar_standing_alone_bombards_where_its_told_to_kill() {
        let mortar = tgdata::Weapon {
            bombard: true,
            area: 2.0,
            ..crate::testing::rifle(30.0, 10.0)
        };
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![mortar]), soldier(vec![])],
            at_war(),
        );
        w.organizations[0].template = w.units[0].template.clone();
        assert!(w.lone(0));
        let kill = element(
            "actor_performs_command_at_location",
            vec![actor_id(1), order("kill"), place([20.0, 20.0])],
        );
        assert!(w.run_effect(&kill).is_some());
        let shelled = w.organizations[0].task.bombard.map(|b| b.target);
        assert_eq!(shelled, Some(crate::Shelled::Place([20.0, 20.0])));
    }

    #[test]
    fn killing_a_plain_map_thing_goes_to_it() {
        let mut w = foes();
        w.props.push(crate::props::Prop {
            id: 70,
            template: "objective_marker".into(),
            owner: None,
            position: [20.0, 25.0],
            facing: [0.0, 1.0],
            died: None,
            gone: false,
        });
        let marker = w.props.len() - 1;
        let kill = element(
            "actor_performs_command_on_actor",
            vec![actor_id(3), order("kill"), actor_id(70)],
        );
        assert!(w.run_effect(&kill).is_some());
        let to = w.props[marker].position;
        assert_eq!(w.destination(1), to);
    }

    #[test]
    fn a_resigned_sides_things_still_take_trigger_orders() {
        let mut w = foes();
        w.fates.get_mut(&2).expect("a side").resigned = true;
        assert!(w.resigned(2));
        let moves = element(
            "actor_performs_command_at_location",
            vec![actor_id(3), order("move"), place([20.0, 10.0])],
        );
        assert!(w.run_effect(&moves).is_some());
        assert_eq!(w.destination(1), [20.0, 10.0]);
    }

    #[test]
    fn a_regiments_truck_named_alone_unpacks_it() {
        let mut w = crate::testing::headquarters();
        let mut convoy = crate::testing::truck();
        convoy.template = "convoy".into();
        convoy.owner = 1;
        convoy.renumber(9);
        convoy.place([30.0, 30.0], [0.0, 1.0]);
        let r = w.add_organization(&convoy);
        assert!(!w.lone(r));
        let truck = w.units[w.organizations[r].units[0]].id;
        let unpack = element(
            "actor_performs_command_at_location",
            vec![actor_id(truck), order("unpack"), place([60.0, 60.0])],
        );
        assert!(w.run_effect(&unpack).is_some());
        assert!(w.organizations[r].task.unpack_at.is_some());
    }

    #[test]
    fn a_trigger_sends_an_airfields_air_attack() {
        let mut w = crate::airfields::tests::field();
        let money = w.stockpile(1);
        let attack = |by| {
            element(
                "actor_performs_command_on_actor",
                vec![actor_id(by), order("air_attack"), actor_id(7)],
            )
        };
        assert!(w.run_effect(&attack(6)).is_some());
        assert_eq!(w.stockpile(1), money - 150.0);
        // Anything but an airfield refuses it, though it's been given.
        let money = w.stockpile(2);
        assert!(w.run_effect(&attack(7)).is_some());
        assert_eq!(w.stockpile(2), money);
    }

    #[test]
    fn a_triggers_slower_move_holds_through_a_fight_on_the_way() {
        let rifle = crate::testing::rifle(8.0, 50.0);
        let fighters = vec![soldier(vec![rifle]), soldier(vec![])];
        let mut w = battle(&[1, 2], fighters, at_war());
        w.organizations[1].formations[0].aggressive = false;
        let top = w.regiment_speed(0);
        let moves = element(
            "actor_moves_to_location",
            vec![actor_id(1), place([10.0, 38.0]), fixed(0.5)],
        );
        assert!(w.run_effect(&moves).is_some());
        let mut fought = false;
        for _ in 0..(60.0 / crate::TICK) as usize {
            w.tick();
            fought |= !w.organizations[0].engaged.is_empty();
            if fought && w.organizations[0].engaged.is_empty() && w.underway(0) {
                break;
            }
        }
        assert!(fought, "never fought");
        assert!(w.underway(0), "never set off again");
        assert_eq!(w.regiment_speed(0), top / 2.0);
    }

    #[test]
    fn a_building_switched_off_is_left_to_itself() {
        let mut w = crate::testing::headquarters();
        let id = w.buildings[0].id;
        assert!(w.computer_may_use(0));
        let off = element("sai_disabled_for_actor", vec![actor_id(id)]);
        assert!(w.run_effect(&off).is_some());
        assert!(!w.computer_may_use(0));
        let on = element("sai_enabled_for_actor", vec![actor_id(id)]);
        assert!(w.run_effect(&on).is_some());
        assert!(w.computer_may_use(0));
    }

    #[test]
    fn a_lone_unit_switched_off_by_its_own_id_is_left_alone() {
        let mut truck = crate::testing::truck();
        (truck.id, truck.owner, truck.members[0].id) = (5, 1, 6);
        let mut w = World::from_organizations(
            at_war(),
            tgmap::Pathing::uniform(40, tgmap::Domain::Land),
            &[truck],
        );
        assert!(
            w.run_effect(&element("sai_disabled_for_actor", vec![actor_id(6)]))
                .is_some()
        );
        assert!(!w.computer_may_order(0));
        assert!(
            w.run_effect(&element("sai_enabled_for_actor", vec![actor_id(6)]))
                .is_some()
        );
        assert!(w.computer_may_order(0));
    }
}
