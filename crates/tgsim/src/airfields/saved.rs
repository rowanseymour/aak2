//! Airfields' planes, their sorties and their stocks through a saved
//! game: taking them up again from what a save holds
//! ([saved-games#load-plane-carries-on]), and what a save keeps of them
//! ([saved-games#save-plane], [saved-games#save-sortie]).
//!
//! [saved-games#load-plane-carries-on]: ../../../../docs/spec/saved-games.toml
//! [saved-games#save-plane]: ../../../../docs/spec/saved-games.toml
//! [saved-games#save-sortie]: ../../../../docs/spec/saved-games.toml

use std::collections::HashMap;

use tgdata::{AirJob, Id};
use tgmap::{FlightPath, FlightPiece};

use super::{AirAim, Attitude, Bend, Job, Leg, Path, Plan, SAMPLES, Sortie, Stage, bezier, flat};
use crate::resume::Named;
use crate::{Piece, Target, World, dot};

/// A command's flags for a target thing and for a place.
const ON_THING: u32 = 0x1;
const AT_PLACE: u32 = 0x4;

/// Where a plane is in its sortie, as a save tells it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SavedPhase {
    /// At its hangar, waiting for the runway.
    Waiting,
    /// Taxiing out and taking off.
    TakingOff,
    /// Off on its job.
    Out,
    /// Making for the point it comes in to land from.
    Home,
    /// Coming down onto the runway and in.
    Landing,
}

/// A plane's job, by the thing ids of what it's about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SavedJob {
    /// An attack on a thing, or at a place.
    Attack {
        target: Option<u32>,
        at: [f32; 2],
    },
    Recon([f32; 2]),
    /// Escorting the attack whose first plane is `lead`, and the enemy
    /// it's after.
    Escort {
        lead: Option<u32>,
        enemy: Option<u32>,
    },
    /// Seeing off its home's intruders, and the one it's after.
    Defend {
        intruder: Option<u32>,
    },
}

/// What a save keeps of a plane out of its stock.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedSortie {
    /// The plane, by index into [`World::units`].
    pub plane: usize,
    /// The thing id of its home, and its group in [`SavedAir::groups`].
    pub home: u32,
    pub group: usize,
    pub phase: SavedPhase,
    pub job: SavedJob,
    /// How high it is, its speed and its top speed.
    pub altitude: f32,
    pub speed: f32,
    pub top: f32,
    /// What it has still to fly of its flight as it was laid, whether
    /// it's circling, and whether it's flying low.
    pub path: FlightPath,
    pub circling: bool,
    pub low: bool,
    /// The part of its pass it's in, from the approach (0) to the turn
    /// away (4), and the way its next turn goes, nonzero for the left.
    pub pass: u32,
    pub turn: u32,
    /// Where its home stood when it last worked out the point it comes in
    /// to land from, and that point, while it's making for it.
    pub approach: Option<([f32; 2], [f32; 2])>,
}

/// Planes sent out together, a sortie as a save keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedGroup {
    /// Their thing ids.
    pub planes: Vec<u32>,
    pub job: AirJob,
    /// The thing id of their home.
    pub home: u32,
    /// For an attack, the escort sent with it, by index into
    /// [`SavedAir::groups`].
    pub escort: Option<usize>,
}

/// What a base keeps for its planes, as a save writes it.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedStock {
    /// The thing id of the base.
    pub id: u32,
    /// Each place's plane's thing id while it's out, and its health as a
    /// share of its most.
    pub places: Vec<(Option<u32>, f32)>,
    pub escort: bool,
    /// The game time its runway last launched a plane, if it has.
    pub last_takeoff: Option<f32>,
    /// The thing ids of its planes waiting for the runway, in turn.
    pub waiting: Vec<u32>,
    /// Its groups under way, by index into [`SavedAir::groups`].
    pub groups: Vec<usize>,
}

/// What a save keeps of the planes airfields have out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SavedAir {
    pub sorties: Vec<SavedSortie>,
    pub groups: Vec<SavedGroup>,
    pub stocks: Vec<SavedStock>,
}

impl SavedJob {
    /// The job's kind, as the group it's in was sent on.
    fn kind(self) -> AirJob {
        match self {
            SavedJob::Attack { .. } => AirJob::Offensive,
            SavedJob::Recon(_) => AirJob::Recon,
            SavedJob::Escort { .. } => AirJob::Escort,
            SavedJob::Defend { .. } => AirJob::Defensive,
        }
    }
}

impl World {
    /// Takes up again the sorties a saved game had under way, and what
    /// each base kept for its planes
    /// ([saved-games#load-plane-carries-on], [saved-games#load-sorties],
    /// [saved-games#load-plane-stock]).
    ///
    /// [saved-games#load-plane-carries-on]: ../../../../docs/spec/saved-games.toml
    /// [saved-games#load-sorties]: ../../../../docs/spec/saved-games.toml
    /// [saved-games#load-plane-stock]: ../../../../docs/spec/saved-games.toml
    pub(crate) fn resume_sorties(
        &mut self,
        aloft: &[tgmap::Aloft],
        groups: &[tgmap::SortieRecord],
        stocks: &HashMap<u32, tgmap::Denizen>,
    ) {
        // What each thing id names: as a thing, a lone unit's being the
        // unit; and as a piece, a unit's being its organization.
        let mut things: HashMap<u32, Target> = HashMap::new();
        let mut pieces: HashMap<u32, Piece> = HashMap::new();
        for (id, named) in self.named_ids() {
            let (thing, piece) = match named {
                Named::Unit(u) => (
                    Some(Target::Unit(u)),
                    Piece::Organization(self.units[u].organization),
                ),
                Named::Piece(Piece::Building(b)) => (Some(Target::Building(b)), named_piece(named)),
                Named::Piece(Piece::Organization(r)) => {
                    let lone = (self.organizations[r].units.iter())
                        .copied()
                        .find(|&u| self.units[u].id == id);
                    (lone.map(Target::Unit), named_piece(named))
                }
            };
            if let Some(thing) = thing {
                things.insert(id, thing);
            }
            pieces.insert(id, piece);
        }
        // Each place's plane, by its thing id.
        let mut places: HashMap<u32, (Target, usize)> = HashMap::new();
        let mut waiting: HashMap<u32, usize> = HashMap::new();
        for base in self.bases() {
            let Some(stock) = stocks.get(&self.base_id(base)) else {
                continue;
            };
            let airbase = self.airbase_mut(base);
            if let Some(escort) = stock.escort {
                airbase.escort = escort;
            }
            airbase.launched = stock.last_takeoff;
            let items = stock.inventory.iter().flatten();
            for (berth, (place, item)) in airbase.hangar.iter_mut().zip(items).enumerate() {
                place.health = item.health.clamp(0.0, 1.0);
                if item.outside != 0 {
                    places.insert(item.outside, (base, berth));
                }
            }
            for (turn, &id) in stock.waiting.iter().flatten().enumerate() {
                waiting.insert(id, turn);
            }
        }
        // A wave for each group, an escort sharing its attack's.
        let mut waves: HashMap<u32, u32> = HashMap::new();
        for group in groups {
            let escorted = (groups.iter()).find(|g| g.escort != 0 && g.escort == group.id);
            let wave = match escorted.and_then(|g| waves.get(&g.id)) {
                Some(&wave) => wave,
                None => self.new_wave(),
            };
            waves.insert(group.id, wave);
            if group.escort != 0 && !waves.contains_key(&group.escort) {
                waves.insert(group.escort, wave);
            }
        }
        let group_of = |plane: u32| (groups.iter()).find(|g| g.planes.contains(&plane));
        let first = self.sorties.len();
        for plane in aloft {
            if plane.transport.as_ref().is_some_and(|t| t.assigned) {
                continue;
            }
            let Some(u) = self.units.iter().position(|unit| unit.id == plane.id) else {
                continue;
            };
            let base = &plane.mind.base;
            let state = (base.states.as_ref())
                .and_then(|s| s.first())
                .map_or("aai_queued", String::as_str);
            let blocks = plane.mind.states.as_ref();
            let thing = |id: u32| things.get(&id).copied().filter(|_| id != 0);
            let piece = |id: u32| pieces.get(&id).copied().filter(|_| id != 0);
            let group = group_of(plane.id);
            let mut wave = group.and_then(|g| waves.get(&g.id).copied());
            let at = [plane.at[0], plane.at[1]];
            let (stage, job) = match state {
                "aai_queued" | "aai_takeoff" => {
                    let stage = match state {
                        "aai_queued" => Stage::Waiting,
                        _ => Stage::TakingOff,
                    };
                    let order = base.commands.first();
                    let job = order.and_then(|c| match (c.name.as_str(), c.flags) {
                        ("kill", f) if f & ON_THING != 0 => {
                            Some(Job::Attack(AirAim::Thing(piece(c.target)?)))
                        }
                        ("kill", f) if f & AT_PLACE != 0 => {
                            Some(Job::Attack(AirAim::Place(self.pathing.inside(c.position))))
                        }
                        ("move", _) => Some(Job::Recon(self.pathing.inside(c.position))),
                        ("guard", _) if c.target == base.target => Some(Job::Defend { on: None }),
                        ("guard", _) => {
                            // The plane of the attack it escorts.
                            let lead = group_of(c.target).and_then(|g| waves.get(&g.id));
                            wave = lead.copied().or(wave);
                            Some(Job::Escort { after: None })
                        }
                        _ => None,
                    });
                    (stage, job)
                }
                "aai_attack" => {
                    let attack = blocks.map(|b| &b.attack.state);
                    let on = attack.and_then(|a| piece(a.target));
                    let aim = (attack.and_then(|a| a.aim)).map_or(at, |(_, _, [x, y, _])| [x, y]);
                    let aim = match on {
                        Some(on) => AirAim::Thing(on),
                        None => AirAim::Place(self.pathing.inside(aim)),
                    };
                    (Stage::Out, Some(Job::Attack(aim)))
                }
                "aai_recon" => {
                    let spot = blocks.map_or(at, |b| b.recon.state.spot);
                    (Stage::Out, Some(Job::Recon(self.pathing.inside(spot))))
                }
                "aai_escort" => {
                    let escort = blocks.map(|b| &b.escort.state);
                    let after = escort.and_then(|e| piece(e.enemy));
                    let escorted = escort.and_then(|e| waves.get(&e.sortie));
                    wave = escorted.copied().or(wave);
                    (Stage::Out, Some(Job::Escort { after }))
                }
                "aai_guard" => {
                    let on = blocks.and_then(|b| piece(b.guard.state.intruder));
                    (Stage::Out, Some(Job::Defend { on }))
                }
                "aai_join" | "aai_landing" => (Stage::Home, None),
                other => {
                    log::warn!("plane {}: {other} isn't taken up again", plane.id);
                    continue;
                }
            };
            // Its home, or with that gone, the nearest of its side's
            // bases with places for it.
            let template = self.units[u].template.clone();
            let owner = plane.kingdom;
            let home = thing(base.target)
                .filter(|&t| !self.airbase(t).hangar.is_empty())
                .or_else(|| self.nearest_base(at, owner, &template, None));
            let Some(home) = home else {
                log::debug!("plane {} has nothing to take up again", plane.id);
                self.kill(u);
                continue;
            };
            let place = places.get(&plane.id).filter(|(b, _)| *b == home);
            let berth = place.map(|&(_, berth)| berth);
            let flying = self.flying_speed(u);
            let share = plane.aircraft.flight.as_ref().map_or(1.0, |f| f.speed);
            let ground = self.pathing.float_height(at);
            let mana = (self.units[u].fighter.as_ref()).map_or(0.0, |f| f.mana);
            let wave = match wave {
                Some(wave) => wave,
                None => self.new_wave(),
            };
            let s = self.sorties.len();
            self.sorties.push(Sortie {
                airfield: home,
                berth: berth.unwrap_or(0),
                elsewhere: berth.is_none(),
                template,
                owner,
                wave,
                job: job.unwrap_or(Job::Recon(at)),
                stage: match stage {
                    Stage::Home => Stage::Out,
                    stage => stage,
                },
                plane: Some(u),
                height: plane.at[2] - ground,
                rising: 0.0,
                attitude: Attitude::level(plane.at[2], plane.facing),
                took_off: (stage != Stage::Waiting).then_some(self.time),
                mana,
                target: None,
                leg: Leg::Start,
                legs: Vec::new(),
                approached_from: None,
                path: None,
                side: 1.0,
                speed: share * flying,
                plunge: None,
                held: false,
                primed: None,
                quit: None,
                cease: false,
                lost: false,
                circling: false,
                pathed: false,
            });
            self.units[u].aloft = true;
            if let Some(berth) = berth {
                self.airbase_mut(home).hangar[berth].out = Some(s);
            }
            // Its flight as it was laid, flown on from where it was.
            let flight = plane.aircraft.flight.as_ref();
            let circling = flight.is_some_and(|f| f.circling);
            let path = flight.and_then(|f| Path::of_saved(&f.path, circling.then_some(self.time)));
            let laid = path.clone().filter(|_| !circling);
            match (stage, state) {
                (Stage::TakingOff, _) => match laid {
                    Some(path) => self.fly_on(s, path),
                    // Its take-off flown, it takes up its job.
                    None if blocks.is_some_and(|b| b.take_off.state.done) => {}
                    None => self.sorties[s].legs = self.takeoff_legs(s),
                },
                (Stage::Home, "aai_landing") => {
                    self.sorties[s].stage = Stage::Home;
                    match laid {
                        Some(path) => self.fly_on(s, path),
                        None => {
                            self.land_legs(s);
                            let legs = std::mem::take(&mut self.sorties[s].legs);
                            self.sorties[s].legs = still_ahead(legs, at);
                        }
                    }
                }
                (Stage::Home, _) => {
                    self.head_home(s);
                    // Worked out for the home it was saved making for.
                    let approach = (blocks.and_then(|b| b.home.state.approach))
                        .filter(|_| thing(base.target) == Some(home));
                    self.resume_approach(s, approach, laid);
                }
                // With no job it can take, it doesn't go.
                (Stage::Waiting, _) if job.is_none() => self.stay_home(s),
                (Stage::Out, _) => {
                    let attack = blocks.map(|b| &b.attack).filter(|a| a.activity != 0);
                    let pass = attack.map_or((None, None), |a| (a.state.part, a.state.side));
                    self.resume_leg(s, u, pass, path, circling);
                }
                _ => {}
            }
            // Pointed along its path, pitched as it is there.
            if let Some(path) = &self.sorties[s].path {
                let (bend, t) = path.on();
                self.sorties[s].attitude.nose = [bend.at(t).1; 2];
            }
        }
        // Those waiting take off in the order their runway had them.
        let mut queued: Vec<usize> = (first..self.sorties.len())
            .filter(|&s| self.sorties[s].stage == Stage::Waiting)
            .collect();
        queued.sort_by_key(|&s| {
            let id = self.sorties[s].plane.map_or(0, |u| self.units[u].id);
            waiting.get(&id).copied().unwrap_or(usize::MAX)
        });
        let slots: Vec<usize> = {
            let mut slots = queued.clone();
            slots.sort();
            slots
        };
        let moved: Vec<Sortie> = queued.iter().map(|&s| self.sorties[s].clone()).collect();
        for (&s, sortie) in slots.iter().zip(moved) {
            self.sorties[s] = sortie;
        }
        // Each place out is out to whichever sortie now flies its plane.
        for s in 0..self.sorties.len() {
            let sortie = &self.sorties[s];
            if !sortie.elsewhere && !sortie.stage.over() && sortie.plane.is_some() {
                let (base, berth) = (sortie.airfield, sortie.berth);
                self.airbase_mut(base).hangar[berth].out = Some(s);
            }
        }
        // A place out to a plane that died as it loaded is freed, as when
        // it dies in play; one out to a plane the save hasn't stays out
        // for good. One whose plane stayed home is already back in.
        for (&id, &(base, berth)) in &places {
            let taken_up =
                (self.sorties.iter()).any(|o| o.plane.is_some_and(|u| self.units[u].id == id));
            if taken_up || self.airbase(base).hangar[berth].out.is_some() {
                continue;
            }
            if self.units.iter().any(|u| u.id == id) {
                let place = &mut self.airbase_mut(base).hangar[berth];
                (place.out, place.health) = (None, 0.0);
                continue;
            }
            let s = self.sorties.len();
            let template = self.airbase(base).hangar[berth].template.clone();
            let mut gone = self.idle_sortie(base, berth, template);
            gone.stage = Stage::Lost(self.time);
            self.sorties.push(gone);
            self.airbase_mut(base).hangar[berth].out = Some(s);
        }
    }

    /// What a save keeps of the planes the bases have out, their groups
    /// and their stocks ([saved-games#save-plane],
    /// [saved-games#save-sortie]).
    ///
    /// [saved-games#save-plane]: ../../../../docs/spec/saved-games.toml
    /// [saved-games#save-sortie]: ../../../../docs/spec/saved-games.toml
    pub fn saved_air(&self) -> SavedAir {
        let mut air = SavedAir::default();
        // A group for each base's wave and job.
        let mut groups: HashMap<(Target, u32, bool), usize> = HashMap::new();
        for (s, sortie) in self.sorties.iter().enumerate() {
            let Some(saved) = self.saved_sortie(s) else {
                continue;
            };
            let escorting = matches!(sortie.job, Job::Escort { .. });
            let key = (sortie.airfield, sortie.wave, escorting);
            let group = *groups.entry(key).or_insert_with(|| {
                air.groups.push(SavedGroup {
                    planes: Vec::new(),
                    job: saved.job.kind(),
                    home: saved.home,
                    escort: None,
                });
                air.groups.len() - 1
            });
            air.groups[group].planes.push(self.units[saved.plane].id);
            air.sorties.push(SavedSortie { group, ..saved });
        }
        for (&(base, wave, escorting), &group) in &groups {
            if escorting && let Some(&attack) = groups.get(&(base, wave, false)) {
                air.groups[attack].escort = Some(group);
            }
        }
        // An escort yet to take off knows its attack by the attack's
        // first plane.
        for saved in &mut air.sorties {
            if let SavedJob::Escort { lead, .. } = &mut saved.job {
                let attack = (air.groups.iter()).find(|g| g.escort == Some(saved.group));
                *lead = attack.and_then(|g| g.planes.first().copied());
            }
        }
        for base in self.bases() {
            let id = self.base_id(base);
            let airbase = self.airbase(base);
            let out = |berth: &super::Berth| {
                let sortie = &self.sorties[berth.out?];
                let flying = air.sorties.iter().any(|o| Some(o.plane) == sortie.plane);
                flying.then_some(self.units[sortie.plane?].id)
            };
            let places = (airbase.hangar.iter())
                .map(|berth| (out(berth), berth.health))
                .collect();
            let waiting = (self.sorties.iter())
                .filter(|o| o.airfield == base && o.stage == Stage::Waiting)
                .filter_map(|o| o.plane)
                .filter(|&u| air.sorties.iter().any(|o| o.plane == u))
                .map(|u| self.units[u].id)
                .collect();
            let mut mine: Vec<usize> = (air.groups.iter().enumerate())
                .filter(|(_, g)| g.home == id)
                .map(|(g, _)| g)
                .collect();
            mine.sort();
            air.stocks.push(SavedStock {
                id,
                places,
                escort: airbase.escort,
                last_takeoff: self.last_takeoff(base),
                waiting,
                groups: mine,
            });
        }
        air
    }

    /// What a save keeps of sortie `s`, if its plane is out and flying.
    fn saved_sortie(&self, s: usize) -> Option<SavedSortie> {
        let sortie = &self.sorties[s];
        let u = sortie.plane.filter(|&u| self.units[u].alive())?;
        let phase = match sortie.stage {
            Stage::Waiting => SavedPhase::Waiting,
            Stage::TakingOff => SavedPhase::TakingOff,
            Stage::Out => SavedPhase::Out,
            Stage::Home if sortie.approached_from.is_some() => SavedPhase::Home,
            Stage::Home => SavedPhase::Landing,
            _ => return None,
        };
        let id = |t: Target| match t {
            Target::Unit(u) => self.units[u].id,
            Target::Building(b) => self.buildings[b].id,
        };
        let piece_id = |p: Piece| match p {
            Piece::Organization(r) => self.organizations[r].id,
            Piece::Building(b) => self.buildings[b].id,
        };
        let at = self.units[u].position;
        let job = match sortie.job {
            Job::Attack(AirAim::Thing(piece)) => SavedJob::Attack {
                target: Some(sortie.target.map_or(piece_id(piece), id)),
                at: sortie.target.map_or(at, |t| self.position(t)),
            },
            Job::Attack(AirAim::Place(to)) => SavedJob::Attack {
                target: None,
                at: sortie.quit.unwrap_or(to),
            },
            Job::Recon(to) => SavedJob::Recon(to),
            Job::Escort { after } => SavedJob::Escort {
                lead: None,
                enemy: after.map(piece_id),
            },
            Job::Defend { on } => SavedJob::Defend {
                intruder: on.map(piece_id),
            },
        };
        let ground = |p: [f32; 2]| self.pathing.float_height(p);
        let (path, circling) = self.saved_path(s, u);
        let pass = match sortie.leg {
            Leg::Run(_) => 1,
            Leg::ClimbOut(_) => 2,
            Leg::ClimbOn(_) => 3,
            Leg::Turn(_) => 4,
            _ => 0,
        };
        let approach = (sortie.approached_from)
            .zip(sortie.legs.first())
            .map(|(from, leg)| (from, leg.to));
        Some(SavedSortie {
            plane: u,
            home: id(sortie.airfield),
            group: 0,
            phase,
            job,
            altitude: sortie.height + ground(at),
            speed: sortie.speed,
            top: self.flying_speed(u),
            path,
            circling,
            low: self.drawn_small(s),
            pass,
            turn: u32::from(sortie.side > 0.0),
            approach,
        })
    }

    /// What sortie `s`'s plane at `u` has still to fly, as a save keeps
    /// it ([saved-games#load-plane-path]): its path from the piece it's
    /// on, or with none laid yet, the one it lays next tick for the leg
    /// it's on; and whether that's a circle.
    ///
    /// [saved-games#load-plane-path]: ../../../../docs/spec/saved-games.toml
    fn saved_path(&self, s: usize, u: usize) -> (FlightPath, bool) {
        let sortie = &self.sorties[s];
        let at = self.units[u].position;
        let here = [at[0], at[1], sortie.height + self.pathing.float_height(at)];
        let from = (here, sortie.attitude.nose(), sortie.speed);
        let laid = match &sortie.path {
            Some(path) => Some(path.clone()),
            None if sortie.stage == Stage::Out && sortie.leg == Leg::Circle => {
                Some(self.circle_path(s, u, sortie.height))
            }
            None if sortie.stage == Stage::Out => {
                (self.next_leg(s, u)).map(|plan| self.lay_path(s, u, from, plan))
            }
            None if sortie.legs.is_empty() => None,
            None if self.drawn_small(s) => Some(self.lay_legs(s, u)),
            None => Some(self.lay_path(s, u, from, sortie.legs[0])),
        };
        let circling = laid.as_ref().is_some_and(Path::circles);
        let path = match laid {
            Some(path) => path.saved(sortie.speed),
            None => FlightPath {
                height: sortie.height,
                target_speed: sortie.speed,
                speed: sortie.speed,
                ..FlightPath::empty()
            },
        };
        (path, circling)
    }

    /// The leg sortie `s`'s plane at `u`, out on its job, flies next,
    /// if it flies one rather than steering after something.
    fn next_leg(&self, s: usize, u: usize) -> Option<Plan> {
        let sortie = &self.sorties[s];
        match (sortie.leg, sortie.job) {
            (Leg::Approach(p) | Leg::Run(p) | Leg::ClimbOut(p) | Leg::ClimbOn(p), _)
            | (Leg::Turn(p) | Leg::Over(p), _) => Some(p),
            (_, Job::Recon(to)) => Some(self.recon_plan(s, u, to)),
            _ => None,
        }
    }

    /// Has sortie `s` fly out `path`, as saved, as the one leg it has
    /// left of those it was laid for.
    fn fly_on(&mut self, s: usize, path: Path) {
        let sortie = &mut self.sorties[s];
        (sortie.legs, sortie.path) = (vec![path.plan], Some(path));
    }

    /// Has sortie `s`, heading home, make for the saved `approach` point
    /// worked out from where its home stood then, along `path` as laid
    /// for it ([saved-games#load-plane-carries-on]).
    ///
    /// [saved-games#load-plane-carries-on]: ../../../../docs/spec/saved-games.toml
    fn resume_approach(
        &mut self,
        s: usize,
        approach: Option<([f32; 3], [f32; 3], bool)>,
        path: Option<Path>,
    ) {
        let sortie = &mut self.sorties[s];
        if sortie.stage != Stage::Home || sortie.approached_from.is_none() {
            return;
        }
        if let Some((from, to, _)) = approach {
            sortie.approached_from = Some(flat(from));
            sortie.legs[0].to = flat(to);
        }
        if let Some(mut path) = path {
            path.plan = sortie.legs[0];
            sortie.path = Some(path);
        }
    }

    /// Puts sortie `s`'s plane at `u`, out on its job, back on the leg it
    /// was flying along its saved `path`, in the part of its pass and
    /// with the side its next turn away goes to, as the attack it's
    /// making has them in `pass` ([saved-games#load-plane-reaimed],
    /// [saved-games#load-plane-path-ends]). A leg aimed at a thing before
    /// its first run in, or after one a bomber flies at, is laid afresh.
    ///
    /// [saved-games#load-plane-reaimed]: ../../../../docs/spec/saved-games.toml
    /// [saved-games#load-plane-path-ends]: ../../../../docs/spec/saved-games.toml
    /// [saved-games#load-plane-circling]: ../../../../docs/spec/saved-games.toml
    fn resume_leg(
        &mut self,
        s: usize,
        u: usize,
        (part, side): (Option<u32>, Option<u32>),
        path: Option<Path>,
        circling: bool,
    ) {
        if let Some(side) = side {
            self.sorties[s].side = if side != 0 { 1.0 } else { -1.0 };
        }
        let Some(mut path) = path else {
            return;
        };
        // Circling, it flies out what's left of its circle; a defender, the
        // only plane that circles on its job, was caught circling for good
        // ([saved-games#load-plane-circling]).
        if circling {
            let sortie = &mut self.sorties[s];
            if matches!(sortie.job, Job::Defend { .. }) {
                (sortie.circling, sortie.cease) = (true, true);
            }
            if matches!(sortie.job, Job::Attack(AirAim::Place(_))) && !self.strafes(u) {
                self.sorties[s].leg = Leg::Circle;
            }
            self.sorties[s].path = Some(path);
            return;
        }
        let leg = match self.sorties[s].job {
            Job::Recon(to) => {
                path.plan = self.recon_plan(s, u, to);
                self.sorties[s].path = Some(path);
                return;
            }
            Job::Attack(AirAim::Place(_)) if !self.strafes(u) => Leg::Over(path.plan),
            _ if !self.strafes(u) => return,
            _ => match part {
                Some(1) => Leg::Run(path.plan),
                Some(2) => Leg::ClimbOut(path.plan),
                Some(3) => Leg::ClimbOn(path.plan),
                Some(4) => Leg::Turn(path.plan),
                _ => return,
            },
        };
        let sortie = &mut self.sorties[s];
        (sortie.leg, sortie.path) = (leg, Some(path));
    }

    /// The thing id of `base`.
    fn base_id(&self, base: Target) -> u32 {
        match base {
            Target::Building(b) => self.buildings[b].id,
            Target::Unit(u) => self.units[u].id,
        }
    }

    /// The nearest base of `owner`'s still there, other than `not`, with
    /// places for planes of `template`.
    pub(super) fn nearest_base(
        &self,
        at: [f32; 2],
        owner: u32,
        template: &Id,
        not: Option<Target>,
    ) -> Option<Target> {
        (self.bases().into_iter())
            .filter(|&base| Some(base) != not)
            .filter(|&base| {
                self.base_standing(base)
                    && self.owner(base) == owner
                    && (self.airbase(base).hangar.iter()).any(|p| &p.template == template)
            })
            .min_by(|&a, &c| {
                let d = |base: Target| crate::distance(at, self.base_place(base).0);
                d(a).total_cmp(&d(c))
            })
    }

    /// A sortie from `base`'s place `berth` that has sent no plane out.
    fn idle_sortie(&self, base: Target, berth: usize, template: Id) -> Sortie {
        Sortie {
            airfield: base,
            berth,
            elsewhere: false,
            template,
            owner: self.owner(base),
            wave: 0,
            job: Job::Defend { on: None },
            stage: Stage::Waiting,
            plane: None,
            height: 0.0,
            rising: 0.0,
            attitude: Attitude::level(0.0, [0.0, -1.0]),
            took_off: None,
            mana: 0.0,
            target: None,
            leg: Leg::Start,
            legs: Vec::new(),
            approached_from: None,
            path: None,
            side: 1.0,
            speed: 0.0,
            plunge: None,
            held: false,
            primed: None,
            quit: None,
            cease: false,
            lost: false,
            circling: false,
            pathed: false,
        }
    }
}

impl Path {
    /// The path a saved game's `saved` one stands for, if it has a piece:
    /// its pieces as they are, from how far along the first it was, to
    /// the end of the last as the leg's point, at the saved leg's height.
    /// One `circling` since then flies round its pieces again.
    pub(crate) fn of_saved(saved: &FlightPath, circling: Option<f32>) -> Option<Path> {
        let bends: Vec<Bend> = (saved.pieces.iter())
            .filter(|p| p.version >= 1)
            .map(|p| Bend {
                curve: p.points,
                way: p.end_way,
                length: p.length,
                speed: [p.start_speed, p.end_speed],
            })
            .collect();
        let last = bends.last()?;
        let (end, way) = last.end();
        let heading = crate::normalised(flat(way));
        let across = libm::hypotf(way[0], way[1]);
        let plan = Plan {
            to: flat(end),
            heading,
            dive: heading.map_or(0.0, |_| -way[2] / across),
            height: saved.height,
            speed: last.speed[1],
        };
        Some(Path {
            plan,
            bends,
            piece: 0,
            t: saved.along.clamp(0.0, 1.0),
            circling,
            length: saved.length,
        })
    }

    /// What a save keeps of it, flown at `speed` now: what's left of it,
    /// as it was laid ([saved-games#load-plane-path]).
    ///
    /// [saved-games#load-plane-path]: ../../../../docs/spec/saved-games.toml
    pub(crate) fn saved(&self, speed: f32) -> FlightPath {
        let (piece, along) = self.current();
        FlightPath {
            version: 1,
            pieces: self.bends[piece..].iter().map(saved_piece).collect(),
            along,
            height: self.plan.height,
            target_speed: self.plan.speed,
            length: self.length,
            speed,
        }
    }

    /// Whether it's a circle, flown for want of a leg.
    pub(crate) fn circles(&self) -> bool {
        self.circling.is_some()
    }
}

/// A piece of a path as a save keeps it.
fn saved_piece(bend: &Bend) -> FlightPiece {
    let mut ground = 0.0;
    let mut last = flat(bend.curve[0]);
    for i in 1..=SAMPLES {
        let p = flat(bezier(&bend.curve, i as f32 / SAMPLES as f32));
        ground += crate::distance(last, p);
        last = p;
    }
    FlightPiece {
        version: 2,
        points: bend.curve,
        length: bend.length,
        ground_length: Some(ground),
        end_way: bend.way,
        end_speed: bend.speed[1],
        start_speed: bend.speed[0],
    }
}

/// The legs of `legs` a plane at `at` has still to fly: from the first
/// whose end it hasn't yet passed, going the way that leg arrives.
fn still_ahead(legs: Vec<Plan>, at: [f32; 2]) -> Vec<Plan> {
    let passed = |p: &Plan| {
        p.heading
            .is_some_and(|w| dot([p.to[0] - at[0], p.to[1] - at[1]], w) <= 0.0)
    };
    let first = legs.iter().position(|p| !passed(p)).unwrap_or(legs.len());
    let mut legs = legs;
    // The last, up to its height, is always flown.
    let keep = first.min(legs.len().saturating_sub(1));
    legs.drain(..keep);
    legs
}

/// The piece `named` names, given it names one.
fn named_piece(named: Named) -> Piece {
    match named {
        Named::Piece(piece) => piece,
        Named::Unit(_) => unreachable!("a unit names no piece of its own"),
    }
}

#[cfg(test)]
mod tests {
    use tgck::map::{
        Aircraft, AircraftMind, Attack, Block, Command, Denizen, DenizenItem, Escort, Flight,
        FlightStates, Guard, Home, MindBase, Recon, TakeOff, Updatable,
    };

    use super::super::tests::{BASE, FIELD, field, running_in_at_a_house, strafing};
    use super::*;
    use crate::testing::*;

    const IDLE: Updatable = Updatable { version: 1, id: -1 };

    /// What a save writes for `saved`'s plane, as this project's saves do.
    fn record(w: &World, air: &SavedAir, saved: &SavedSortie) -> tgmap::Aloft {
        let u = saved.plane;
        let [x, y] = w.units[u].position;
        let group_id = |g: usize| g as u32 + 1;
        let order = |name: &str, flags: u32, target: u32, position: [f32; 2]| Command {
            version: 3,
            name: name.into(),
            flags: flags | 0x40,
            target,
            template: String::new(),
            position,
            facing: [0.0; 2],
            speed: 0.0,
            queued: 0,
            option: Some(0),
            formation: Some(String::new()),
            layout: None,
            property: Some(String::new()),
        };
        let lead = |lead: Option<u32>| lead.unwrap_or(0);
        let commands = match (saved.phase, saved.job) {
            (SavedPhase::Out | SavedPhase::Home | SavedPhase::Landing, _) => Vec::new(),
            (
                _,
                SavedJob::Attack {
                    target: Some(t), ..
                },
            ) => vec![order("kill", 0x1, t, [0.0; 2])],
            (_, SavedJob::Attack { target: None, at }) => vec![order("kill", 0x4, 0, at)],
            (_, SavedJob::Recon(at)) => vec![order("move", 0x1c, 0, at)],
            (_, SavedJob::Escort { lead: l, .. }) => vec![order("guard", 0x9, lead(l), [0.0; 2])],
            (_, SavedJob::Defend { .. }) => vec![order("guard", 0x9, saved.home, [0.0; 2])],
        };
        let mut states = FlightStates {
            sortie: 0,
            fly: Block::unused(2),
            guard: Block::unused(0),
            recon: Block::unused(0),
            escort: Block::unused(0),
            attack: Block::unused(0),
            home: Block::unused(0),
            take_off: Block::unused(0),
            landing: Block::unused(0),
            waiting: Block::unused(0),
            delivery: None,
        };
        let state = match (saved.phase, saved.job) {
            (SavedPhase::Waiting, _) => "aai_queued",
            (SavedPhase::TakingOff, _) => {
                states.take_off = running(TakeOff {
                    done: false,
                    home: saved.home,
                });
                "aai_takeoff"
            }
            (SavedPhase::Home, _) => {
                states.home = running(Home {
                    home: saved.home,
                    approach: (saved.approach)
                        .map(|(from, to)| ([from[0], from[1], 0.0], [to[0], to[1], 0.0], false)),
                });
                "aai_join"
            }
            (SavedPhase::Landing, _) => "aai_landing",
            (SavedPhase::Out, SavedJob::Attack { target, at }) => {
                states.attack = running(Attack {
                    target: target.unwrap_or(0),
                    arrived: Some((false, 0.0)),
                    aim: Some((0, target.is_some(), [at[0], at[1], 0.0])),
                    old: None,
                    part: Some(saved.pass),
                    side: Some(saved.turn),
                });
                states.attack.version = 4;
                "aai_attack"
            }
            (SavedPhase::Out, SavedJob::Recon(spot)) => {
                states.recon = running(Recon {
                    arrived: false,
                    spot,
                });
                "aai_recon"
            }
            (SavedPhase::Out, SavedJob::Escort { enemy, .. }) => {
                let escorted = (air.groups.iter()).position(|g| g.escort == Some(saved.group));
                states.escort = running(Escort {
                    sortie: escorted.map_or(0, group_id),
                    enemy: enemy.unwrap_or(0),
                });
                "aai_escort"
            }
            (SavedPhase::Out, SavedJob::Defend { intruder }) => {
                states.guard = running(Guard {
                    airfield: saved.home,
                    intruder: intruder.unwrap_or(0),
                });
                "aai_guard"
            }
        };
        tgmap::Aloft {
            id: w.units[u].id,
            template: w.units[u].template.clone(),
            kingdom: w.organizations[w.units[u].organization].owner,
            at: [x, y, saved.altitude],
            facing: w.units[u].facing,
            aircraft: Aircraft {
                version: 3,
                flight: Some(Flight {
                    low: saved.low,
                    speed: saved.speed / saved.top,
                    height: 1.0,
                    unused: [0.0; 3],
                    path: saved.path.clone(),
                    circling: saved.circling,
                    old: None,
                    sorties: [0; 3],
                    old2: None,
                }),
                updatable: IDLE,
            },
            mind: AircraftMind {
                version: 3,
                base: MindBase {
                    updatable: IDLE,
                    version: 3,
                    denizen_jobs: 0,
                    target: saved.home,
                    commands,
                    attack_target: Some(0),
                    states: Some(vec![state.into()]),
                    command: Some(None),
                },
                states: Some(states),
            },
            transport: None,
        }
    }

    /// Saves `w`'s planes out and takes them up again from what's saved,
    /// as loading the save into a match standing as `w` does: its stocks
    /// full as the map has them and nothing out.
    fn reload(w: &mut World) {
        let air = w.saved_air();
        let aloft: Vec<_> = (air.sorties.iter()).map(|s| record(w, &air, s)).collect();
        let groups: Vec<_> = (air.groups.iter().enumerate())
            .map(|(g, group)| tgmap::SortieRecord {
                id: g as u32 + 1,
                version: 2,
                planes: group.planes.clone(),
                middle: [0.0; 3],
                old: None,
                jobs: 0,
                home: group.home,
                escort: group.escort.map_or(0, |e| e as u32 + 1),
                target: Some((0, -1)),
            })
            .collect();
        let stocks: HashMap<u32, Denizen> = (air.stocks.iter()).map(|s| (s.id, stock(s))).collect();
        for saved in &air.sorties {
            w.units[saved.plane].aloft = false;
        }
        w.sorties.clear();
        for berth in &mut w.buildings[FIELD].airbase.hangar {
            (berth.health, berth.out) = (1.0, None);
        }
        w.resume_sorties(&aloft, &groups, &stocks);
    }

    fn stock(s: &SavedStock) -> Denizen {
        Denizen {
            updatable: IDLE,
            version: 4,
            sallied: Some(false),
            escort: Some(s.escort),
            inventory: Some(
                (s.places.iter())
                    .map(|&(out, health)| DenizenItem {
                        outside: out.unwrap_or(0),
                        health,
                    })
                    .collect(),
            ),
            last_takeoff: Some(s.last_takeoff.unwrap_or(0.0)),
            waiting: Some(s.waiting.clone()),
            sorties: Some(s.groups.iter().map(|&g| g as u32 + 1).collect()),
        }
    }

    fn on_house() -> crate::Command {
        crate::Command::AirAttack {
            base: BASE,
            at: [80.0, 50.0],
            on: Some(Piece::Building(2)),
        }
    }

    fn escorted() -> World {
        let mut w = field();
        w.apply(
            1,
            crate::Command::Escort {
                base: BASE,
                on: true,
            },
        )
        .unwrap();
        w.apply(1, on_house()).unwrap();
        w
    }

    #[test]
    fn a_save_groups_an_attack_with_its_escort_and_keeps_their_places() {
        let mut w = escorted();
        run_until(&mut w, 30.0, |w| {
            w.sorties.iter().all(|o| o.stage == Stage::Out)
        });
        let air = w.saved_air();
        assert_eq!(air.groups.len(), 2);
        let attack = air
            .groups
            .iter()
            .position(|g| g.job == AirJob::Offensive)
            .unwrap();
        let escort = air
            .groups
            .iter()
            .position(|g| g.job == AirJob::Escort)
            .unwrap();
        assert_eq!(air.groups[attack].escort, Some(escort));
        assert_eq!(air.groups[escort].planes.len(), 2);
        let stock = &air.stocks[0];
        assert_eq!(stock.groups, vec![0, 1]);
        let out: Vec<u32> = stock.places.iter().filter_map(|p| p.0).collect();
        assert_eq!(out.len(), 3);
        assert!(stock.waiting.is_empty() && stock.last_takeoff.is_some());
        // Escorts not yet off the runway know their attack by its plane.
        let mut w = escorted();
        w.tick();
        let air = w.saved_air();
        let lead = air.groups[attack].planes[0];
        let mut waiting = air
            .sorties
            .iter()
            .filter(|s| s.phase == SavedPhase::Waiting);
        assert!(waiting.clone().count() == 2);
        assert!(
            waiting.all(|s| matches!(s.job, SavedJob::Escort { lead: Some(l), .. } if l == lead))
        );
        assert_eq!(air.stocks[0].waiting.len(), 2);
    }

    #[test]
    fn an_escorted_attack_saved_out_flies_on_together_and_comes_home() {
        let mut w = escorted();
        run_until(&mut w, 30.0, |w| {
            w.sorties.iter().all(|o| o.stage == Stage::Out)
        });
        let planes: Vec<_> = w.sorties.iter().map(|o| (o.plane, o.berth)).collect();
        reload(&mut w);
        assert_eq!(w.sorties.len(), 3);
        let waves: Vec<u32> = w.sorties.iter().map(|o| o.wave).collect();
        assert!(waves.iter().all(|&wave| wave == waves[0]));
        for ((plane, berth), sortie) in planes.iter().zip(&w.sorties) {
            assert_eq!((sortie.plane, sortie.berth), (*plane, *berth));
            assert_eq!(sortie.stage, Stage::Out);
            assert!(w.buildings[FIELD].airbase.hangar[*berth].out.is_some());
        }
        run_until(&mut w, 300.0, |w| w.sorties.iter().all(|o| o.stage.over()));
        assert!(w.buildings[2].gone());
        assert!(
            w.sorties
                .iter()
                .all(|o| matches!(o.stage, Stage::Landed(_)))
        );
        assert!(
            w.buildings[FIELD]
                .airbase
                .hangar
                .iter()
                .all(|p| p.out.is_none())
        );
    }

    #[test]
    fn planes_saved_waiting_take_off_in_turn_and_take_up_their_jobs() {
        let mut w = escorted();
        w.tick();
        let order: Vec<_> = w.sorties.iter().map(|o| (o.plane, o.stage)).collect();
        reload(&mut w);
        let now: Vec<_> = w.sorties.iter().map(|o| (o.plane, o.stage)).collect();
        assert_eq!(now, order);
        run_until(&mut w, 30.0, |w| {
            w.sorties.iter().all(|o| o.stage == Stage::Out)
        });
        assert!(matches!(
            w.sorties[0].job,
            Job::Attack(AirAim::Thing(Piece::Building(2)))
        ));
        assert!(
            w.sorties[1..]
                .iter()
                .all(|o| matches!(o.job, Job::Escort { .. }))
        );
        assert!(w.sorties.iter().all(|o| o.wave == w.sorties[0].wave));
    }

    #[test]
    fn recon_saved_out_flies_on_and_lands_in_its_place() {
        let mut w = field();
        w.apply(
            1,
            crate::Command::AirRecon {
                base: BASE,
                at: [60.0, 90.0],
            },
        )
        .unwrap();
        run_until(&mut w, 30.0, |w| w.sorties[0].stage == Stage::Out);
        let berth = w.sorties[0].berth;
        reload(&mut w);
        assert_eq!(w.sorties[0].job, Job::Recon([60.0, 90.0]));
        assert_eq!(w.buildings[FIELD].airbase.hangar[berth].out, Some(0));
        run_until(&mut w, 120.0, |w| w.sorties[0].stage.over());
        assert!(matches!(w.sorties[0].stage, Stage::Landed(_)));
        assert!(w.buildings[FIELD].airbase.hangar[berth].ready());
    }

    #[test]
    fn a_plane_saved_with_no_home_left_dies_and_frees_its_place() {
        let mut w = field();
        w.apply(
            1,
            crate::Command::AirRecon {
                base: BASE,
                at: [60.0, 90.0],
            },
        )
        .unwrap();
        run_until(&mut w, 30.0, |w| w.sorties[0].stage == Stage::Out);
        let (u, berth) = (w.sorties[0].plane.unwrap(), w.sorties[0].berth);
        let air = w.saved_air();
        // Its home missing, and a side with no other base to make for.
        let mut plane = record(&w, &air, &air.sorties[0]);
        (plane.mind.base.target, plane.kingdom) = (0, 2);
        let id = w.buildings[FIELD].id;
        w.sorties.clear();
        w.units[u].aloft = false;
        w.buildings[FIELD].airbase.hangar[berth].out = None;
        w.resume_sorties(&[plane], &[], &[(id, stock(&air.stocks[0]))].into());
        assert!(w.sorties.is_empty() && !w.units[u].alive());
        let place = &w.buildings[FIELD].airbase.hangar[berth];
        assert_eq!((place.out, place.health), (None, 0.0));
    }

    #[test]
    fn a_place_out_to_a_plane_the_save_lacks_stays_out_for_good() {
        let mut w = field();
        let mut kept = stock(&w.saved_air().stocks[0]);
        let inventory = kept.inventory.as_mut().unwrap();
        (inventory[1].outside, inventory[1].health) = (9999, 0.5);
        let id = w.buildings[FIELD].id;
        w.resume_sorties(&[], &[], &[(id, kept)].into());
        let hangar = &w.buildings[FIELD].airbase.hangar;
        assert!(hangar[0].ready() && !hangar[1].ready());
        run(&mut w, 60.0);
        let place = &w.buildings[FIELD].airbase.hangar[1];
        assert!(place.out.is_some() && place.health == 0.5);
    }

    /// Saves and loads a copy of `w` and runs both for `seconds`,
    /// asserting that sortie 0's plane flies the same way in each.
    fn flies_on_as_before(w: World, seconds: f32) {
        let mut loaded = w.clone();
        reload(&mut loaded);
        let mut kept = w;
        let u = kept.sorties[0].plane.unwrap();
        assert_eq!(loaded.sorties[0].plane, Some(u));
        for _ in 0..(seconds / kept.step()).round() as usize {
            kept.tick();
            loaded.tick();
            let (a, b) = (kept.units[u].position, loaded.units[u].position);
            let (h, k) = (kept.sorties[0].height, loaded.sorties[0].height);
            let when = kept.time;
            assert!(crate::distance(a, b) < 0.01, "{a:?} isn't {b:?} at {when}");
            assert!((h - k).abs() < 0.01, "{h} isn't {k} high at {when}");
        }
    }

    fn passing() -> World {
        let mut w = strafing();
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 60.0, |w| w.sorties[0].stage == Stage::Out);
        w
    }

    #[test]
    fn a_plane_saved_on_its_run_in_flies_on_through_its_pass() {
        let mut w = passing();
        run_until(&mut w, 60.0, |w| matches!(w.sorties[0].leg, Leg::Run(_)));
        run(&mut w, 0.5);
        flies_on_as_before(w, 12.0);
    }

    #[test]
    fn a_plane_saved_turning_away_turns_to_the_same_side_and_runs_in_again() {
        let mut w = passing();
        run_until(&mut w, 60.0, |w| matches!(w.sorties[0].leg, Leg::Turn(_)));
        run(&mut w, 0.5);
        let side = w.sorties[0].side;
        let air = w.saved_air();
        assert_eq!(
            (air.sorties[0].pass, air.sorties[0].turn != 0),
            (4, side > 0.0)
        );
        flies_on_as_before(w, 12.0);
    }

    #[test]
    fn a_plane_saved_as_a_leg_begins_flies_that_leg_as_it_would_have() {
        let mut w = passing();
        run_until(&mut w, 60.0, |w| matches!(w.sorties[0].leg, Leg::Turn(_)));
        assert!(w.sorties[0].path.is_none());
        flies_on_as_before(w, 12.0);
        let mut w = recon();
        run_until(&mut w, 30.0, |w| w.sorties[0].stage == Stage::Out);
        assert!(w.sorties[0].path.is_none());
        flies_on_as_before(w, 6.0);
    }

    #[test]
    fn a_plane_saved_taking_off_flies_out_the_rest_of_its_take_off() {
        let mut w = field();
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 30.0, |w| w.sorties[0].stage == Stage::TakingOff);
        run(&mut w, 1.0);
        let air = w.saved_air();
        assert!(air.sorties[0].low && air.sorties[0].path.pieces.len() > 1);
        flies_on_as_before(w, 10.0);
    }

    #[test]
    fn a_plane_saved_with_its_take_off_flown_takes_up_its_job_at_once() {
        let mut w = field();
        w.apply(1, on_house()).unwrap();
        run_until(&mut w, 30.0, |w| w.sorties[0].stage == Stage::TakingOff);
        let air = w.saved_air();
        let mut plane = record(&w, &air, &air.sorties[0]);
        let states = plane.mind.states.as_mut().unwrap();
        states.take_off.state.done = true;
        plane.aircraft.flight.as_mut().unwrap().path = FlightPath::empty();
        let u = air.sorties[0].plane;
        let id = w.buildings[FIELD].id;
        w.sorties.clear();
        w.units[u].aloft = false;
        w.resume_sorties(&[plane], &[], &[(id, stock(&air.stocks[0]))].into());
        assert!(w.sorties[0].legs.is_empty());
        w.tick();
        assert_eq!(w.sorties[0].stage, Stage::Out);
    }

    #[test]
    fn a_bomber_saved_as_it_starts_circling_over_a_place_circles_on() {
        let mut w = field();
        w.apply(1, attack_at([70.0, 80.0])).unwrap();
        run_until(&mut w, 60.0, |w| w.sorties[0].leg == Leg::Circle);
        assert!(w.sorties[0].path.is_none());
        assert!(w.saved_air().sorties[0].circling);
        flies_on_as_before(w, 6.0);
    }

    #[test]
    fn a_defender_saved_caught_circling_circles_on_for_good() {
        // `saved-games#load-plane-circling`
        let (mut w, house, _) = running_in_at_a_house();
        w.buildings[house].state = crate::State::Sold(w.time);
        w.tick();
        assert!(w.sorties[0].circling);
        assert!(w.saved_air().sorties[0].circling);
        let mut loaded = w.clone();
        reload(&mut loaded);
        assert!(loaded.sorties[0].circling && loaded.sorties[0].cease);
        flies_on_as_before(w, 10.0);
    }

    fn attack_at(at: [f32; 2]) -> crate::Command {
        crate::Command::AirAttack {
            base: BASE,
            at,
            on: None,
        }
    }

    fn recon() -> World {
        let mut w = field();
        let at = [60.0, 90.0];
        w.apply(1, crate::Command::AirRecon { base: BASE, at })
            .unwrap();
        w
    }

    #[test]
    fn a_plane_saved_heading_home_or_landing_flies_on_along_its_way_in() {
        let mut w = recon();
        run_until(&mut w, 120.0, |w| w.sorties[0].stage == Stage::Home);
        run(&mut w, 0.5);
        flies_on_as_before(w, 6.0);
        let mut w = recon();
        run_until(&mut w, 240.0, |w| {
            w.sorties[0].stage == Stage::Home && w.sorties[0].approached_from.is_none()
        });
        run(&mut w, 0.5);
        flies_on_as_before(w, 6.0);
    }

    #[test]
    fn a_plane_saved_on_recon_flies_on_to_its_spot() {
        let mut w = recon();
        run_until(&mut w, 30.0, |w| w.sorties[0].stage == Stage::Out);
        run(&mut w, 1.0);
        flies_on_as_before(w, 6.0);
    }

    /// A block in use.
    fn running<T>(state: T) -> Block<T> {
        Block {
            activity: 2,
            version: 0,
            state,
        }
    }
}
