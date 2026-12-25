//! The sides in a map and the organizations they start with.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tgck::map::{Kingdoms, Relation, RestrictionGroups, Team as StoredTeam, Thing};
use tgdata::{
    Body, DeployPoints, Deployment, Fighter, GameData, Id, Layout, OrganizationComponent, Ranges,
    Shape,
};

use crate::Bodies;
use crate::buildings::Building;
use crate::obstacle::Obstacle;

/// A side: a player, human or AI, or an independent power such as
/// neutral civilians.
#[derive(Debug, Clone)]
pub struct Player {
    /// What objects name as their owner.
    pub id: u32,
    pub name: String,
    /// Its colour's id, e.g. `blue`.
    pub color: String,
    /// The colour that id names, white where the game data has none.
    pub rgb: [f32; 3],
    /// Index into [`Map::teams`](crate::Map::teams).
    pub team: Option<usize>,
    pub independent: bool,
    /// A person may play it.
    pub playable: bool,
    /// Whether it stays in a match nobody takes it in, a computer player
    /// playing it.
    pub required: bool,
    /// The profile its computer player plays by, e.g. `ger_sai`, where the
    /// map names one.
    pub ai_profile: Option<Id>,
    /// Whether having nothing left that keeps it in the match defeats it.
    pub default_defeat: bool,
    /// How the match stood for it when the map was saved.
    pub outcome: Outcome,
    /// Whether it won by the share of the map's cities its team held.
    pub won_by_cities: bool,
    /// Whether it had resigned.
    pub resigned: bool,
    /// The nation it plays as, e.g. `nation_usa`, where the map fixes one or
    /// it was loaded with one.
    pub nation: Option<String>,
    /// The faction that leads it, e.g. `montgomery`, where the map fixes one
    /// along with its nation.
    pub faction: Option<String>,
    /// How it stands toward each player, by index in
    /// [`Map::players`](crate::Map::players).
    pub relations: Vec<Relation>,
    /// How it stands toward each team, by index in
    /// [`Map::teams`](crate::Map::teams).
    pub team_relations: Vec<Relation>,
    /// The money it starts with.
    pub stockpile: f32,
    /// Whether that's the match's default money rather than its own, with
    /// `stockpile_bonus` on top.
    pub default_stockpile: bool,
    pub stockpile_bonus: f32,
    /// The technologies it starts with, each with the game time it was
    /// gained: a saved game's own, or 0 for a map's.
    pub technologies: Vec<(Id, f32)>,
    /// The handicap the map gives it, e.g. `handicap_hard`, which the
    /// lobby's choice replaces.
    pub handicap: Option<Id>,
    /// The technologies and templates the map bars it from, through its
    /// team's restriction group or its own.
    pub barred: Vec<Id>,
}

/// Players that share victory.
#[derive(Debug, Clone)]
pub struct Team {
    pub id: u32,
    pub name: String,
    /// How it stands toward each player, by index in
    /// [`Map::players`](crate::Map::players).
    pub relations: Vec<Relation>,
    /// How it stands toward each team, by index in
    /// [`Map::teams`](crate::Map::teams).
    pub team_relations: Vec<Relation>,
}

/// How a match has come out for a side. Once it's no longer playing,
/// nothing changes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Outcome {
    #[default]
    Playing,
    Won,
    Lost,
}

/// How the player `from` stands toward the player `to`, by their ids:
/// neutral where either isn't among `players`, as for things that belong
/// to nobody, and at war where the map doesn't say.
pub fn relation(players: &[Player], teams: &[Team], from: u32, to: u32) -> Relation {
    if from == to {
        return Relation::Itself;
    }
    let index = |id| players.iter().position(|p| p.id == id);
    let (Some(a), Some(b)) = (index(from), index(to)) else {
        return Relation::Neutral;
    };
    let (pa, pb) = (&players[a], &players[b]);
    // Players put in a team keep their own stored relations at war with
    // everyone, so the team's speak for them.
    let stance = match (pa.team, pb.team) {
        (Some(ta), Some(tb)) => teams[ta].team_relations.get(tb),
        (Some(ta), None) => teams[ta].relations.get(b),
        (None, Some(tb)) => pa.team_relations.get(tb),
        (None, None) => pa.relations.get(b),
    };
    stance.copied().unwrap_or(Relation::Enemy)
}

/// The players and teams, with their relations by index rather than by
/// their positions in the stored sections, which can have gaps. A player's
/// stockpile is as [`stockpile`] says. With no `default_stockpile`, as for
/// a saved game, the sides have the money and technologies they held, and
/// no more ([saved-games#load-kingdom-stockpiles]).
///
/// [saved-games#load-kingdom-stockpiles]: ../../../docs/spec/saved-games.toml
pub(crate) fn players_and_teams(
    kingdoms: &Kingdoms,
    teams: &[Option<StoredTeam>],
    groups: &RestrictionGroups,
    colors: &HashMap<Id, [f32; 3]>,
    default_stockpile: Option<f32>,
    stockpiled: &str,
    handicaps: &HashMap<String, Id>,
) -> (Vec<Player>, Vec<Team>) {
    // Only what a group selects bars anything; its other lists are what it
    // leaves alone.
    let barring = |name: &str| -> Vec<Id> {
        (groups.groups.iter())
            .filter(|g| !name.is_empty() && g.name.eq_ignore_ascii_case(name))
            .flat_map(|g| g.required_actors.iter().chain(&g.required_technologies))
            .map(|id| Id::from(id.as_str()))
            .collect()
    };
    let money = |stockpiles: &[(String, f32)]| {
        stockpiles
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(stockpiled))
            .map_or(0.0, |&(_, amount)| amount)
    };
    let kingdom_slots: Vec<bool> = kingdoms.kingdoms.iter().map(Option::is_some).collect();
    let team_slots: Vec<bool> = teams.iter().map(Option::is_some).collect();
    let by_player = |stored: &[u32]| by_index(&kingdom_slots, stored);
    let by_team = |stored: &[u32]| by_index(&team_slots, stored);
    let teams: Vec<&StoredTeam> = teams.iter().flatten().collect();
    let players = kingdoms
        .kingdoms
        .iter()
        .flatten()
        .map(|k| {
            let team = (k.team != 0)
                .then(|| teams.iter().position(|t| t.head.id == k.team))
                .flatten();
            let bonus = k.bonus_stockpile.as_deref().map_or(0.0, money);
            let team_group = team.and_then(|t| teams[t].restriction_group.as_deref());
            Player {
                id: k.head.id,
                name: k.name.clone(),
                color: k.color.clone(),
                rgb: colors
                    .get(&Id::from(k.color.as_str()))
                    .copied()
                    .unwrap_or([1.0; 3]),
                team,
                independent: k.independent != 0,
                playable: k.playable,
                required: k.required,
                ai_profile: (!k.ai_profile.is_empty()).then(|| Id::from(k.ai_profile.as_str())),
                default_defeat: k.default_victory_condition.unwrap_or(true),
                outcome: match k.outcome {
                    1 => Outcome::Won,
                    2 => Outcome::Lost,
                    _ => Outcome::Playing,
                },
                won_by_cities: k.city_ratio_victory.unwrap_or(false),
                resigned: k.resigned.unwrap_or(false),
                nation: (!k.nation.is_empty()).then(|| k.nation.clone()),
                // Maps whose nation the lobby chooses can still name a faction,
                // which the lobby's choice replaces.
                faction: (k.faction.as_ref())
                    .map(|f| f.name.clone())
                    .filter(|n| !n.is_empty() && !k.nation.is_empty()),
                relations: by_player(&k.relations),
                team_relations: by_team(&k.team_relations),
                stockpile: stockpile(
                    default_stockpile,
                    k.use_default_stockpile,
                    money(&k.resources),
                    bonus,
                ),
                default_stockpile: k.use_default_stockpile && default_stockpile.is_some(),
                stockpile_bonus: bonus,
                technologies: match default_stockpile.is_none() {
                    true => (k.properties.iter())
                        .map(|p| (Id::from(p.id.as_str()), p.gained_at))
                        .collect(),
                    false => (k.start_technologies.iter().flatten())
                        .map(|t| (Id::from(t.as_str()), 0.0))
                        .collect(),
                },
                handicap: handicaps.get(&k.name).cloned(),
                barred: {
                    let mut barred = barring(team_group.unwrap_or(""));
                    barred.extend(barring(&k.restriction_group));
                    barred
                },
            }
        })
        .collect();
    let teams = teams
        .iter()
        .map(|t| Team {
            id: t.head.id,
            name: t.head.name.clone(),
            relations: by_player(&t.kingdom_relations),
            team_relations: by_team(&t.team_relations),
        })
        .collect();
    (players, teams)
}

/// The money a side has to start with, given the match's `default`, if
/// it gives one, whether the map gives the side that default, what the
/// map says it holds and its `bonus`. With no default, as for a saved
/// game, it has just what it holds.
fn stockpile(default: Option<f32>, uses_default: bool, held: f32, bonus: f32) -> f32 {
    match (default, uses_default) {
        (Some(default), true) => default + bonus,
        (Some(_), false) => held + bonus,
        (None, _) => held,
    }
}

/// Relations stored by section position, kept for the positions holding
/// something; at war where none is stored.
fn by_index(slots: &[bool], stored: &[u32]) -> Vec<Relation> {
    slots
        .iter()
        .enumerate()
        .filter(|(_, present)| **present)
        .map(|(i, _)| {
            stored
                .get(i)
                .and_then(|&r| Relation::from_u32(r))
                .unwrap_or(Relation::Enemy)
        })
        .collect()
}

/// The way a placed object faces.
pub(crate) fn facing(thing: &Thing) -> [f32; 2] {
    match thing.head.facing {
        // Objects never turned face their model's -y.
        [0.0, 0.0, _] => UNTURNED,
        [fx, fy, _] => [fx, fy],
    }
}

/// The way a placed object faces, made unit length; one never turned faces
/// its model's -y.
pub(crate) fn unit_facing(thing: &Thing) -> [f32; 2] {
    let [fx, fy, _] = thing.head.facing;
    let length = libm::hypotf(fx, fy);
    match length > 0.0 {
        true => [fx / length, fy / length],
        false => UNTURNED,
    }
}

/// Where a placed object stands, leaving out its height.
pub(crate) fn ground_position(thing: &Thing) -> [f32; 2] {
    let [x, y, _] = thing.head.position;
    [x, y]
}

/// A placed object's health as a share of its most: full where the map
/// keeps none.
pub(crate) fn health(thing: &Thing) -> f32 {
    thing
        .actor()
        .and_then(|a| a.body())
        .map_or(1.0, |b| b.health)
}

/// The experience a placed organization has earned.
fn experience(thing: &Thing) -> f32 {
    thing.actor().and_then(|a| a.experience()).unwrap_or(0.0)
}

/// Whether the map saved a placed object's defender awake.
pub(crate) fn awake(thing: &Thing) -> bool {
    (thing.actor().and_then(|a| a.defender())).is_some_and(|d| d.id >= 0)
}

/// What `ranges` gives organizations of `template`, or none.
pub(crate) fn ranges_of(ranges: &HashMap<Id, Ranges>, template: &str) -> Ranges {
    ranges.get(&Id::from(template)).copied().unwrap_or_default()
}

/// The template of the object marking where a player starts.
pub const START_LOCATION: &str = "start_loc";

/// The player that owns a placed object, where the map records one.
pub fn owner(thing: &Thing) -> Option<u32> {
    thing.actor().map(|a| a.kingdom).filter(|&k| k != 0)
}

/// A group of units that moves and fights together.
#[derive(Debug, Clone)]
pub struct Organization {
    /// Its object's id, as in [`Map::things`](crate::Map::things).
    pub id: u32,
    pub template: Id,
    /// The owning [`Player::id`].
    pub owner: u32,
    /// Its own position, where a building stands in it or it's from a
    /// saved game: not always where its building or its leader is. None
    /// for where its primary member stands.
    pub position: Option<[f32; 2]>,
    /// The way it faces, a unit vector.
    pub facing: [f32; 2],
    pub members: Vec<Member>,
    /// The arrangements it can take; at least one.
    pub formations: Vec<Formation>,
    /// Index into `formations` of the one it's in.
    pub formation: usize,
    /// Index into `formations` of the one it fights in once engaged.
    pub combat: Option<usize>,
    /// Index into `formations` of the one it retreats in.
    pub retreat: Option<usize>,
    /// How far from where it stands it takes on enemies that fire on it.
    pub operational_range: Option<f32>,
    /// Its zone of control's radius.
    pub control_range: Option<f32>,
    /// The member whose position is the organization's; without one, the
    /// members' average position is.
    pub primary: Option<usize>,
    /// The member a map records as leading it, where that's one standing.
    pub leader: Option<usize>,
    /// The property of the slot each member fills, such as `captain`, in
    /// the members' order; none where a layout doesn't place them.
    pub slots: Vec<Id>,
    /// For a packed building, such as a supply truck, what it unpacks into.
    pub unpacks: Option<Unpacks>,
    /// The id of the HQ it's attached to.
    pub hq: Option<u32>,
    /// Its morale as a share of its maximum: 1 for full.
    pub morale: f32,
    /// The experience it's earned.
    pub experience: f32,
    /// Its attack efficiency, where the map keeps one.
    pub efficiency: Option<f32>,
    /// Whether its layout has a locked slot it names a unit type with a
    /// bombarding weapon for, which has it shell what it's told to attack.
    pub locked_bombard: bool,
    /// Whether it's marked as one no player commands
    /// ([saved-games#load-uncommanded]).
    ///
    /// [saved-games#load-uncommanded]: ../../../docs/spec/saved-games.toml
    pub uncommanded: bool,
}

impl Organization {
    /// Stands the members in its formation around `position`, facing
    /// `facing`.
    pub fn place(&mut self, position: [f32; 2], facing: [f32; 2]) {
        self.facing = facing;
        self.position = None;
        let offsets = &self.formations[self.formation].offsets;
        for (i, (m, &offset)) in self.members.iter_mut().zip(offsets).enumerate() {
            // The primary slot's member stands at the position itself.
            let offset = if Some(i) == self.primary {
                [0.0, 0.0]
            } else {
                offset
            };
            m.position = crate::from_local(position, facing, offset);
            m.facing = facing;
        }
    }

    /// Gives it the id `id`, and its members the ones after it, or the
    /// same one for a lone unit, which is its own organization.
    pub fn renumber(&mut self, id: u32) {
        self.id = id;
        let lone = self.lone();
        for (m, id) in self.members.iter_mut().zip(id + u32::from(!lone)..) {
            m.id = id;
        }
    }

    /// Whether it's a single unit rather than an organization of them.
    pub fn lone(&self) -> bool {
        matches!(&self.members[..], [m] if m.template == self.template)
    }
}

/// How an organization's members are arranged, as its template says.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrangement {
    /// The layout they're arranged by.
    pub layout: Id,
    /// Each slot's element template; empty for an empty slot.
    pub slots: Vec<String>,
    /// The slot each place of the starting formation is in, in order: a
    /// place of a filled slot holds a member, in the members' order.
    pub places: Vec<usize>,
}

impl Arrangement {
    /// Whether each place of the starting formation holds a member, in
    /// order.
    pub fn filled(&self) -> impl Iterator<Item = bool> + '_ {
        (self.places.iter()).map(|&slot| self.slots.get(slot).is_some_and(|s| !s.is_empty()))
    }
}

/// What a packed building unpacks into.
#[derive(Debug, Clone)]
pub struct Unpacks {
    /// The building, standing at the origin facing [`UNPACKED_FACING`]
    /// and owned by nobody.
    pub building: Building,
    /// The ground that must be clear for it to unpack: its blocking shape
    /// padded all round, so buildings keep apart.
    pub room: Shape,
    /// Where the packed building stands from where the building will, in
    /// the map's axes.
    pub offset: [f32; 2],
    /// Seconds unpacking takes.
    pub seconds: f32,
}

/// What a building packs into.
#[derive(Debug, Clone)]
pub struct Packs {
    /// The packed building, such as a truck, alone, standing anywhere and
    /// owned by nobody: it's placed and given ids as it's put out.
    pub truck: Organization,
    /// Where it stands from the building, in the map's axes, and the way
    /// it faces there.
    pub offset: [f32; 2],
    pub facing: [f32; 2],
    /// Seconds packing takes.
    pub seconds: f32,
    /// The share of its health at or below which the building can't pack.
    pub health_min: f32,
}

/// The way buildings face as they unpack unless told otherwise, as all of
/// them on the game's maps do.
pub const UNPACKED_FACING: [f32; 2] = [0.0, -1.0];

/// The way an object never turned faces: its model's -y.
const UNTURNED: [f32; 2] = [0.0, -1.0];

#[derive(Debug, Clone)]
pub struct Member {
    /// Its object's id, as in [`Map::things`](crate::Map::things) for one
    /// the map places.
    pub id: u32,
    pub template: Id,
    pub position: [f32; 2],
    /// The way it faces, as the map stores it: a map may not keep it to
    /// unit length.
    pub facing: [f32; 2],
    /// Top speed in world units a second.
    pub speed: f32,
    /// The ground it takes up, which those of things it's on are tested
    /// against; `None` if it takes up none.
    pub shape: Option<Shape>,
    /// World units a second it gains each second, speeding up; 0 for
    /// reaching top speed at once.
    pub acceleration: f32,
    /// Radians a second it turns while moving; 0 for facing its way at
    /// once.
    pub turn_rate: f32,
    pub trailer: Option<Trailer>,
    /// Whether nothing gets in its way.
    pub ethereal: bool,
    /// What it can take and deal; `None` for what can't be hurt.
    pub fighter: Option<Fighter>,
    /// Its health as a fraction of its fighter's.
    pub health: f32,
    /// For one its organization has lost and has yet to replace: the health
    /// its replacement has built up so far.
    pub lost: Option<f32>,
    /// For one with a `[DefenderComponent]`, whether the map saved its
    /// defender awake.
    pub awake: bool,
}

/// What a member tows, dragged after the point it's coupled to.
#[derive(Debug, Clone, PartialEq)]
pub struct Trailer {
    pub template: Id,
    /// Where it's coupled to the member, from the member: x to its right
    /// and y ahead.
    pub hitch: [f32; 2],
    /// The same point from the trailer.
    pub coupling: [f32; 2],
    /// The id of the object the map has for it, and where that stands and
    /// the way it faces; `None` for one to put straight behind the member.
    pub placed: Option<(u32, [f32; 2], [f32; 2])>,
    /// What it tows in turn, coupled to its own hitch.
    pub trailer: Option<Box<Trailer>>,
}

/// The most trailers in a row one thing tows, so that data towing round in
/// a circle tows a few.
const MOST_TOWED: usize = 4;

/// The trailer what `body` describes tows, and what that tows in turn.
fn trailer(body: &Body, bodies: &Bodies, depth: usize) -> Option<Trailer> {
    let template = body.trailer.as_ref().filter(|_| depth < MOST_TOWED)?;
    let towed = bodies.get(template)?;
    Some(Trailer {
        template: template.clone(),
        hitch: body.hitch.unwrap_or_default(),
        coupling: towed.hitch.unwrap_or_default(),
        placed: None,
        trailer: trailer(towed, bodies, depth + 1).map(Box::new),
    })
}

#[derive(Debug, Clone)]
pub struct Formation {
    /// E.g. `regiment_defensive`; empty for the arrangement the map placed
    /// an organization in, where its layout doesn't fit its members.
    pub id: String,
    /// Per member, where it stands from the organization's position: x to its
    /// right and y ahead.
    pub offsets: Vec<[f32; 2]>,
    /// Whether an organization standing or moving in it takes on enemies that
    /// come within its operational range, or runs into.
    pub aggressive: bool,
    /// Whether its members keep their places in it.
    pub organized: bool,
    /// Whether its members mill about as they set off on each leg.
    pub herding: bool,
}

/// The owned organizations whose members can all move, and the owned units that
/// move on their own, such as trucks and ships, each an organization of one.
/// The members organizations have lost take their ids from `spare`, which
/// no id on the map may reach.
pub(crate) fn organizations(
    things: &[Thing],
    bodies: &Bodies,
    fighters: &HashMap<Id, Fighter>,
    layouts: &HashMap<Id, Layout>,
    ranges: &HashMap<Id, Ranges>,
    spare: &mut std::ops::RangeFrom<u32>,
) -> Vec<Organization> {
    let by_id: HashMap<u32, &Thing> = things.iter().map(|t| (t.head.id, t)).collect();
    // Trailers move but go with what tows them.
    let towed: HashSet<u32> = (things.iter().flat_map(Thing::members))
        .chain(things)
        .filter_map(Thing::towed)
        .collect();
    let placed = |m: &Thing| {
        let mut member = member(m, bodies, fighters)?;
        // Each in the row stands where the map has it.
        let mut towed = m.towed().and_then(|id| by_id.get(&id));
        let mut trailer = member.trailer.as_mut();
        while let (Some(t), Some(thing)) = (trailer, towed) {
            t.placed = Some((thing.head.id, ground_position(thing), facing(thing)));
            towed = thing.towed().and_then(|id| by_id.get(&id));
            trailer = t.trailer.as_deref_mut();
        }
        Some(member)
    };
    let ranges = |template: &str| ranges_of(ranges, template);
    let marked = |t: &Thing| t.head.flags & tgck::map::Head::UNCOMMANDED != 0;
    // A map's attachments are the ones its HQs list in their places.
    let attached: HashMap<u32, u32> = things
        .iter()
        .flat_map(|hq| {
            let listed = hq.hq_organizations().unwrap_or_default();
            listed.into_iter().map(move |r| (r, hq.head.id))
        })
        .collect();
    things
        .iter()
        .filter_map(|t| {
            let owner = owner(t)?;
            let Some(stored) = t.organization() else {
                if towed.contains(&t.head.id) {
                    return None;
                }
                let mut unit = lone(placed(t)?, owner, unit_facing(t), ranges(&t.head.template));
                // One walking out has the flag only until its walk ends
                // ([saved-games#load-walking-out]).
                //
                // [saved-games#load-walking-out]: ../../../docs/spec/saved-games.toml
                let walking = crate::Underway::of(t).is_some_and(|u| u.deploy.is_some());
                unit.uncommanded = !walking && marked(t);
                return Some(unit);
            };
            let standing = stored
                .members
                .iter()
                .map(placed)
                .collect::<Option<Vec<_>>>()?;
            let facing = unit_facing(t);
            let layout = layouts.get(&Id::from(stored.layout.as_str()));
            let among = centre(&standing).unwrap_or([t.head.position[0], t.head.position[1]]);
            // With the members it's lost, so that they can be replaced: each
            // its slot's unit, where the positions are the layout's places,
            // unless its position names a unit of its own
            // ([saved-games#save-named-positions]).
            let slots: Vec<Option<&String>> = (layout.into_iter())
                .flat_map(|l| per_place(l, |i| stored.slots.get(i).filter(|s| !s.is_empty())))
                .collect();
            let slots = match slots.len() == stored.positions.len() {
                true => slots,
                false => Vec::new(),
            };
            let mut lost = |i: usize, p: &tgck::map::Position| {
                let named = p.template.as_ref().filter(|t| !t.is_empty());
                let template = named.or(slots.get(i).copied().flatten())?;
                // Among those standing, so the organization is where they are.
                let mut member =
                    raw_member(spare.next()?, template, among, facing, bodies, fighters)?;
                member.lost = Some(p.replenished.unwrap_or(0.0));
                Some(member)
            };
            let (members, held) = with_lost(stored, standing, &mut lost);
            let places = layout.map(|l| stored_places(l, stored, &held));
            let ranges = ranges(&t.head.template);
            let mut organization = organization(
                t.head.id,
                &t.head.template,
                owner,
                facing,
                members,
                places,
                ranges,
            )?;
            organization.hq = attached.get(&t.head.id).copied();
            organization.leader = stored_leader(stored, &held);
            organization.morale = stored.morale;
            organization.experience = experience(t);
            organization.uncommanded = marked(t);
            organization.efficiency = stored.fighting.as_ref().map(|f| f.efficiency);
            organization.locked_bombard =
                layout.is_some_and(|l| locked_bombard(l, &stored.slots, fighters));
            Some(organization)
        })
        .collect()
}

/// The division an organization is in: the HQ it's attached to, or the HQ
/// it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Division {
    /// The HQ's template, whose nation the badge is from.
    pub template: Id,
    /// Which of that nation's badges its organizations wear.
    pub badge: usize,
}

/// A member standing as `thing` has it, if its template can move.
fn member(thing: &Thing, bodies: &Bodies, fighters: &HashMap<Id, Fighter>) -> Option<Member> {
    let position = ground_position(thing);
    let member = raw_member(
        thing.head.id,
        &thing.head.template,
        position,
        facing(thing),
        bodies,
        fighters,
    )?;
    Some(Member {
        health: health(thing),
        awake: awake(thing),
        ..member
    })
}

/// A member of `template` in full health standing at `position`, if its
/// template can move.
fn raw_member(
    id: u32,
    template: &str,
    position: [f32; 2],
    facing: [f32; 2],
    bodies: &Bodies,
    fighters: &HashMap<Id, Fighter>,
) -> Option<Member> {
    let key = Id::from(template);
    let body = bodies.get(&key)?;
    let trailer = trailer(body, bodies, 0);
    Some(Member {
        id,
        position,
        facing,
        health: 1.0,
        lost: None,
        awake: false,
        speed: body.speed?,
        acceleration: body.acceleration,
        turn_rate: body.turn_rate,
        shape: body.blocking,
        trailer,
        ethereal: body.ethereal,
        fighter: fighters.get(&key).cloned(),
        template: key,
    })
}

/// The member a map's organization records as leading it, from which of
/// its positions `held` a member: none where that position is empty.
fn stored_leader(o: &tgck::map::Organization, held: &[bool]) -> Option<usize> {
    let l = usize::try_from(o.leader).ok()?;
    let standing = o.positions.get(l)?.index >= 0 && held.get(l) == Some(&true);
    standing.then(|| held[..l].iter().filter(|&&h| h).count())
}

/// Which of a layout's places an organization's members fill, and the formation
/// it's in.
struct Places<'a> {
    layout: &'a Layout,
    /// Per place in the layout, slot by slot, whether a member stands
    /// there; the members fill them in order.
    filled: Vec<bool>,
    /// Index into the layout's formations.
    formation: usize,
}

/// The places an organization of `slots`, each slot's element template or
/// empty, fills when it's whole, in the layout's starting formation.
fn whole<'a>(layout: &'a Layout, slots: &[String]) -> Places<'a> {
    let filled = per_place(layout, |i| slots.get(i).is_some_and(|s| !s.is_empty()));
    Places {
        layout,
        filled: filled.collect(),
        formation: layout.default,
    }
}

/// Whether a locked slot of `layout` is named in `slots` for a unit type
/// with a bombarding weapon, whatever it takes to use it.
fn locked_bombard(layout: &Layout, slots: &[String], fighters: &HashMap<Id, Fighter>) -> bool {
    let bombards = |s: &String| {
        (fighters.get(&Id::from(s.as_str()))).is_some_and(|f| f.weapons.iter().any(|w| w.bombard))
    };
    (slots.iter().enumerate()).any(|(i, s)| layout.locked.get(i) == Some(&true) && bombards(s))
}

/// What `of_slot` gives each slot of the layout's starting formation, by
/// its index, once for each of that slot's places, in order.
fn per_place<T: Clone>(layout: &Layout, of_slot: impl Fn(usize) -> T) -> impl Iterator<Item = T> {
    let start = &layout.formations[layout.default];
    (start.slots.iter().enumerate())
        .flat_map(move |(i, places)| std::iter::repeat_n(of_slot(i), places.len()))
}

/// A map's organization's members in the order of its positions: those
/// `standing`, and for each position it records as empty the member
/// `lost` makes of it, if it can. With them, which positions have a
/// member; none where the record doesn't account for those standing.
fn with_lost(
    o: &tgck::map::Organization,
    standing: Vec<Member>,
    lost: &mut dyn FnMut(usize, &tgck::map::Position) -> Option<Member>,
) -> (Vec<Member>, Vec<bool>) {
    let filled = o.positions.iter().filter(|p| p.index >= 0).count();
    if filled != standing.len() {
        return (standing, Vec::new());
    }
    let mut standing = standing.into_iter();
    let mut held = Vec::new();
    let mut members = Vec::new();
    for (i, p) in o.positions.iter().enumerate() {
        let member = match p.index >= 0 {
            true => standing.next(),
            false => lost(i, p),
        };
        held.push(member.is_some());
        members.extend(member);
    }
    (members, held)
}

/// The places a map's organization's members fill, `held` saying which of
/// its positions has one, and the formation it records; an organization that
/// has lost members still knows where the rest stand. Where the record doesn't fit the layout, as when
/// the layout has changed since, it's taken as whole.
fn stored_places<'a>(layout: &'a Layout, o: &tgck::map::Organization, held: &[bool]) -> Places<'a> {
    let mut places = whole(layout, &o.slots);
    if held.len() == places.filled.len() {
        places.filled = held.to_vec();
    }
    if let Some(f) = usize::try_from(o.formation)
        .ok()
        .filter(|&f| f < layout.formations.len())
    {
        places.formation = f;
    }
    places
}

/// An organization of `members`, arranged by its layout and the places they
/// fill where those account for them all, else as they stand.
fn organization(
    id: u32,
    template: &str,
    owner: u32,
    facing: [f32; 2],
    members: Vec<Member>,
    places: Option<Places>,
    ranges: Ranges,
) -> Option<Organization> {
    if members.is_empty() {
        return None;
    }
    // Arranged as they stand, they keep the way the layout's formation
    // moves.
    let (organized, herding) = (places.as_ref())
        .and_then(|p| p.layout.formations.get(p.formation))
        .map_or((true, false), |f| (f.organized, f.herding));
    let arranged = places.and_then(|p| {
        let a = arrange(&p, members.len())?;
        Some((p.layout, slot_properties(&p), a))
    });
    // The layout's formations keep their order once arranged.
    let combat = arranged.as_ref().and_then(|(l, _, _)| l.combat);
    let retreat = arranged.as_ref().and_then(|(l, _, _)| l.retreat);
    let (slots, (formations, formation, primary)) = match arranged {
        Some((_, slots, a)) => (slots, a),
        None => {
            let mut placed = as_placed(&members, facing);
            (placed.organized, placed.herding) = (organized, herding);
            (Vec::new(), (vec![placed], 0, None))
        }
    };
    Some(Organization {
        id,
        template: Id::from(template),
        owner,
        facing,
        members,
        formations,
        formation,
        combat,
        retreat,
        primary,
        slots,
        ..one_place(ranges)
    })
}

/// What placing a map's objects and raising organizations from their templates
/// takes: what each template is made of, and what its members are. Reading
/// it parses the game data's templates, so one serves a whole match.
pub struct Recruits {
    components: HashMap<Id, OrganizationComponent>,
    pub(crate) bodies: Bodies,
    pub(crate) fighters: Arc<HashMap<Id, Fighter>>,
    pub(crate) layouts: Arc<HashMap<Id, Layout>>,
    pub(crate) ranges: HashMap<Id, Ranges>,
    lists: HashMap<Id, Vec<Id>>,
    deployments: HashMap<Id, Deployment>,
    pub(crate) deploy_points: HashMap<Id, DeployPoints>,
    recruit_times: HashMap<Id, f32>,
    /// The packed building each building packs into.
    packs_into: HashMap<Id, Id>,
    /// The settlement each centre building goes with.
    pub(crate) settlements: HashMap<Id, Id>,
    /// How far beyond its footprint a building needs clear ground.
    padding: f32,
}

/// [`Recruits::padding`] where the game's settings don't give it.
pub const BUILDING_PADDING: f32 = 2.0;

impl Recruits {
    pub fn new(game: &GameData) -> Recruits {
        let settlements = game.settlements();
        let mut lists = game.recruit_lists();
        // A centre's buttons recruit for its settlement too.
        let companies = game.settlement_recruits();
        for (centre, settlement) in &settlements {
            if let Some(list) = companies.get(settlement) {
                let own = lists.entry(centre.clone()).or_default();
                for t in list {
                    if !own.contains(t) {
                        own.push(t.clone());
                    }
                }
            }
        }
        Recruits {
            components: game.organization_components(),
            bodies: game.bodies(),
            fighters: game.fighters(),
            layouts: game.layouts(),
            ranges: game.organization_ranges(),
            lists,
            deployments: game.deployments(),
            deploy_points: game.deploy_points(),
            recruit_times: game.recruit_times(),
            packs_into: game.packs_into(),
            settlements,
            padding: game.building_padding().unwrap_or(BUILDING_PADDING),
        }
    }

    /// How far beyond its footprint a building needs clear ground, to
    /// unpack or be built.
    pub fn padding(&self) -> f32 {
        self.padding
    }

    fn ranges(&self, template: &str) -> Ranges {
        ranges_of(&self.ranges, template)
    }

    /// The templates whose things are props.
    pub fn prop_templates(&self) -> HashMap<Id, crate::PropTemplate> {
        let organizations = self.components.keys().cloned().collect();
        crate::props::prop_templates(&self.bodies, &self.fighters, &organizations)
    }

    /// The blocking shape of each organization template.
    pub fn organization_shapes(&self) -> HashMap<Id, Shape> {
        self.organization_bodies(|b| b.shape)
    }

    /// The soft shape of each organization template.
    pub fn organization_soft(&self) -> HashMap<Id, Shape> {
        self.organization_bodies(|b| b.soft)
    }

    /// What `of` takes from each organization template's body.
    fn organization_bodies<T>(&self, of: impl Fn(&Body) -> T) -> HashMap<Id, T> {
        (self.components.keys())
            .filter_map(|t| Some((t.clone(), of(self.bodies.get(t)?))))
            .collect()
    }

    /// Seconds commissioning or recruiting one of `template` takes.
    pub fn recruit_time(&self, template: &str) -> f32 {
        self.recruit_times
            .get(&Id::from(template))
            .copied()
            .unwrap_or(0.0)
    }

    /// What objects of `template` commission or recruit, in the order
    /// their buttons take.
    pub fn list(&self, template: &str) -> &[Id] {
        self.lists
            .get(&Id::from(template))
            .map_or(&[], Vec::as_slice)
    }

    /// Where what objects of `template` recruit appears and goes.
    pub fn deploy_points(&self, template: &str) -> Option<DeployPoints> {
        self.deploy_points.get(&Id::from(template)).copied()
    }

    /// What each building template packs into, by template, for those
    /// some packed building unpacks into and that can be raised.
    pub fn packings(&self) -> HashMap<Id, Packs> {
        let mut out = HashMap::new();
        for (building, truck) in &self.packs_into {
            let Ok(raised) = self.raise_anywhere(truck.as_str()) else {
                continue;
            };
            let (Some(_), Some(deployment)) = (&raised.unpacks, self.deployments.get(truck)) else {
                continue;
            };
            let packing = self.deployment(building);
            let packs = Packs {
                offset: deployment.packed_offset,
                facing: deployment.packed_facing,
                seconds: packing.packing,
                health_min: packing.pack_health_min,
                truck: raised,
            };
            out.insert(building.clone(), packs);
        }
        out
    }

    /// Gives an organization of one packed building, such as a truck, what it
    /// unpacks into.
    pub(crate) fn give_unpacks(&self, organization: &mut Organization) {
        if let [m] = &organization.members[..] {
            organization.unpacks = self.unpacks(&m.template);
        }
    }

    /// How `template` packs and unpacks, as the game data has it or by
    /// default.
    fn deployment(&self, template: &Id) -> &Deployment {
        static DEFAULT: Deployment = Deployment::DEFAULT;
        self.deployments.get(template).unwrap_or(&DEFAULT)
    }

    /// What a packed building of `template` unpacks into, if it does and
    /// the building can stand.
    fn unpacks(&self, template: &Id) -> Option<Unpacks> {
        let d = self.deployments.get(template)?;
        let into = d.unpacks_into.as_ref()?;
        let body = self.bodies.get(into)?;
        let seconds = self.deployment(into).unpacking;
        Some(Unpacks {
            building: self.building(into)?,
            room: body.shape.padded(self.padding),
            offset: d.packed_offset,
            seconds,
        })
    }

    /// A building of `template` to put on the map during a match, if one
    /// can stand: at the origin facing [`UNPACKED_FACING`], in full health
    /// and owned by nobody.
    pub fn building(&self, template: &Id) -> Option<Building> {
        let fighter = self.fighters.get(template)?.clone();
        let body = self.bodies.get(template)?;
        let obstacle = body.blocking.map(|shape| Obstacle {
            position: [0.0, 0.0],
            facing: UNPACKED_FACING,
            shape,
            soft: body.soft,
        });
        Some(Building {
            id: 0,
            template: template.clone(),
            owner: 0,
            position: [0.0, 0.0],
            facing: UNPACKED_FACING,
            fighter,
            health: 1.0,
            zone: None,
            members: Vec::new(),
            obstacle,
            deploy: self.deploy_points.get(template).copied(),
            organization: None,
            awake: false,
            stockpile: 0.0,
            states: Vec::new(),
            uncommanded: false,
        })
    }

    /// The templates [`Recruits::raise`] can raise, sorted.
    pub fn templates(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self
            .components
            .iter()
            .filter(|(_, o)| {
                let mut filled = o.slots.iter().flatten().peekable();
                filled.peek().is_some()
                    && filled.all(|e| self.bodies.get(e).is_some_and(|b| b.speed.is_some()))
            })
            .map(|(id, _)| id.as_str())
            .collect();
        out.sort_unstable_by_key(|t| t.to_ascii_lowercase());
        out
    }

    /// Every organization [`Recruits::raise`] can raise, by template, each
    /// standing anywhere and owned by nobody.
    pub fn raisable(&self) -> HashMap<Id, Organization> {
        let templates = self.components.keys().chain(self.bodies.keys());
        templates
            .filter_map(|t| Some((t.clone(), self.raise_anywhere(t.as_str()).ok()?)))
            .collect()
    }

    /// How an organization of `template` is arranged, if it's one with a
    /// layout.
    pub fn arrangement(&self, template: &str) -> Option<Arrangement> {
        let component = self.components.get(&Id::from(template))?;
        let layout = self.layouts.get(&component.layout)?;
        let slots = (component.slots.iter())
            .map(|s| s.as_ref().map(Id::to_string).unwrap_or_default())
            .collect();
        Some(Arrangement {
            layout: component.layout.clone(),
            slots,
            places: per_place(layout, |i| i).collect(),
        })
    }

    /// [`Recruits::raise`]s an organization of `template` standing anywhere
    /// and owned by nobody.
    fn raise_anywhere(&self, template: &str) -> Result<Organization, String> {
        self.raise(template, 0, 0, [0.0, 0.0], UNTURNED)
    }

    /// An organization of `template` owned by `owner`, standing in its starting
    /// formation around `position` and facing `facing`. It takes the id `id`
    /// and its members the ones after it.
    pub fn raise(
        &self,
        template: &str,
        id: u32,
        owner: u32,
        position: [f32; 2],
        facing: [f32; 2],
    ) -> Result<Organization, String> {
        let Some(component) = self.components.get(&Id::from(template)) else {
            return self.raise_lone(template, id, owner, position, facing);
        };
        let layout = self
            .layouts
            .get(&component.layout)
            .ok_or_else(|| format!("{template} has no layout {}", component.layout))?;
        let slots: Vec<String> = component
            .slots
            .iter()
            .map(|s| s.as_ref().map(Id::to_string).unwrap_or_default())
            .collect();
        let start = &layout.formations[layout.default];
        let elements = slots.iter().enumerate().filter(|(_, e)| !e.is_empty());
        let elements = elements.flat_map(|(i, e)| {
            let n = start.slots.get(i).map_or(1, Vec::len);
            std::iter::repeat_n(e, n)
        });
        let members = elements
            .zip(id + 1..)
            .map(|(element, id)| {
                raw_member(id, element, position, facing, &self.bodies, &self.fighters)
                    .ok_or_else(|| format!("{element}, in {template}, can't move"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let ranges = self.ranges(template);
        let mut organization = organization(
            id,
            template,
            owner,
            facing,
            members,
            Some(whole(layout, &slots)),
            ranges,
        )
        .ok_or_else(|| format!("{template} has no members"))?;
        organization.place(position, facing);
        organization.locked_bombard = locked_bombard(layout, &slots, &self.fighters);
        self.give_unpacks(&mut organization);
        Ok(organization)
    }

    /// A unit that's no organization's member, such as a truck, raised as
    /// an organization of its own.
    fn raise_lone(
        &self,
        template: &str,
        id: u32,
        owner: u32,
        position: [f32; 2],
        facing: [f32; 2],
    ) -> Result<Organization, String> {
        let member = raw_member(id, template, position, facing, &self.bodies, &self.fighters)
            .ok_or_else(|| format!("{template} isn't an organization or a unit that can move"))?;
        Ok(Organization {
            unpacks: self.unpacks(&member.template),
            ..lone(member, owner, facing, self.ranges(template))
        })
    }
}

/// The organization `t`, owned by `owner`, without its members, for a
/// building standing in it to put a truck in when it packs: the truck
/// stands where it's put.
pub(crate) fn emptied(t: &Thing, owner: u32, ranges: Ranges) -> Organization {
    Organization {
        id: t.head.id,
        template: Id::from(t.head.template.as_str()),
        owner,
        position: Some(ground_position(t)),
        facing: unit_facing(t),
        members: Vec::new(),
        experience: experience(t),
        ..one_place(ranges)
    }
}

/// An organization of nothing, owned by nobody, in a formation of one place.
fn one_place(ranges: Ranges) -> Organization {
    Organization {
        id: 0,
        template: Id::from(""),
        owner: 0,
        hq: None,
        position: None,
        facing: UNTURNED,
        members: Vec::new(),
        formations: vec![Formation {
            id: String::new(),
            aggressive: false,
            organized: true,
            herding: false,
            offsets: vec![[0.0, 0.0]],
        }],
        formation: 0,
        combat: None,
        retreat: None,
        operational_range: ranges.operational,
        control_range: ranges.control,
        primary: Some(0),
        leader: None,
        slots: Vec::new(),
        morale: 1.0,
        experience: 0.0,
        efficiency: None,
        locked_bombard: false,
        uncommanded: false,
        unpacks: None,
    }
}

/// A unit that's no organization's member as an organization of its own, which
/// shares its id and template.
fn lone(member: Member, owner: u32, facing: [f32; 2], ranges: Ranges) -> Organization {
    Organization {
        id: member.id,
        template: member.template.clone(),
        owner,
        facing,
        members: vec![member],
        ..one_place(ranges)
    }
}

/// The property of the slot of each place `places` fills, in order.
fn slot_properties(places: &Places) -> Vec<Id> {
    let layout = places.layout;
    let kinds = per_place(layout, |i| {
        layout.kinds.get(i).cloned().unwrap_or_else(|| Id::from(""))
    });
    (kinds.zip(&places.filled))
        .filter_map(|(k, &f)| f.then_some(k))
        .collect()
}

/// The layout's formations for the members filling `places`, the one
/// they're in, and the member in the primary slot. `None` where the places
/// don't account for every member, or a formation's places don't match.
fn arrange(places: &Places, members: usize) -> Option<(Vec<Formation>, usize, Option<usize>)> {
    let Places {
        layout,
        filled,
        formation,
    } = places;
    if filled.iter().filter(|&&f| f).count() != members {
        return None;
    }
    let formations = layout
        .formations
        .iter()
        .map(|f| {
            let all: Vec<[f32; 2]> = f.slots.iter().flatten().copied().collect();
            (all.len() == filled.len()).then(|| Formation {
                id: f.id.to_string(),
                aggressive: f.aggressive,
                organized: f.organized,
                herding: f.herding,
                offsets: all
                    .into_iter()
                    .zip(filled)
                    .filter_map(|(o, &f)| f.then_some(o))
                    .collect(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let primary = layout.primary.and_then(|p| {
        let slots = &layout.formations[layout.default].slots;
        let first: usize = slots.get(..p)?.iter().map(Vec::len).sum();
        let here = *filled.get(first)?;
        here.then(|| filled[..first].iter().filter(|&&f| f).count())
    });
    Some((formations, *formation, primary))
}

/// The members' average position; none for no members.
fn centre(members: &[Member]) -> Option<[f32; 2]> {
    let n = members.len() as f32;
    let sum = (members.iter()).fold([0.0, 0.0], |[x, y], m| {
        [x + m.position[0], y + m.position[1]]
    });
    (!members.is_empty()).then_some([sum[0] / n, sum[1] / n])
}

/// Where the members stand from their average position.
fn as_placed(members: &[Member], facing: [f32; 2]) -> Formation {
    let centre = centre(members).unwrap_or_default();
    Formation {
        id: String::new(),
        aggressive: false,
        organized: true,
        herding: false,
        offsets: members
            .iter()
            .map(|m| crate::to_local(centre, facing, m.position))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_game_s_sides_have_what_they_held_whatever_they_started_with() {
        assert_eq!(stockpile(Some(500.0), true, 718.0, 100.0), 600.0);
        assert_eq!(stockpile(Some(500.0), false, 718.0, 100.0), 818.0);
        assert_eq!(stockpile(None, true, 718.0, 100.0), 718.0);
    }
    use tgdata::Formation as LayoutFormation;

    impl Default for Recruits {
        fn default() -> Self {
            Recruits {
                components: HashMap::new(),
                bodies: HashMap::new(),
                fighters: Arc::default(),
                layouts: Arc::default(),
                ranges: HashMap::new(),
                lists: HashMap::new(),
                deployments: HashMap::new(),
                deploy_points: HashMap::new(),
                recruit_times: HashMap::new(),
                packs_into: HashMap::new(),
                settlements: HashMap::new(),
                padding: BUILDING_PADDING,
            }
        }
    }

    fn layout() -> Layout {
        // A front slot of two, an optional flank and the captain.
        let formation = |id: &str, dy: f32| LayoutFormation {
            id: Id::from(id),
            aggressive: false,
            organized: true,
            herding: false,
            effect: Default::default(),
            types: Vec::new(),
            slots: vec![
                vec![[-1.0, dy], [1.0, dy]],
                vec![[3.0, 0.0]],
                vec![[0.0, 0.0]],
            ],
        };
        Layout {
            formations: vec![formation("aggressive", 2.0), formation("defensive", 1.0)],
            default: 1,
            combat: Some(0),
            retreat: Some(1),
            primary: Some(2),
            locked: Vec::new(),
            kinds: Vec::new(),
            broken: Default::default(),
            broken_types: Vec::new(),
        }
    }

    #[test]
    fn only_a_locked_slot_named_for_a_bombarding_type_counts() {
        let armed = |bombard| Fighter {
            weapons: vec![tgdata::Weapon {
                bombard,
                // Whatever it takes to use it.
                choice: tgdata::Choice {
                    requires: vec![Id::from("howitzers")],
                    ..Default::default()
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        let fighters = HashMap::from([
            (Id::from("rifle"), armed(false)),
            (Id::from("mortar"), armed(true)),
        ]);
        let locked = Layout {
            locked: vec![false, false, true],
            ..layout()
        };
        let slots = |s: [&str; 3]| s.map(String::from);
        let counts = |l: &Layout, s| locked_bombard(l, &slots(s), &fighters);
        assert!(counts(&locked, ["rifle", "", "mortar"]));
        assert!(!counts(&locked, ["mortar", "", "rifle"]));
        assert!(!counts(&layout(), ["rifle", "", "mortar"]));
    }

    #[test]
    fn arranges_the_filled_slots() {
        let slots = ["rifle".to_string(), String::new(), "captain".to_string()];
        let (formations, formation, primary) = arrange(&whole(&layout(), &slots), 3).unwrap();
        assert_eq!(formation, 1);
        assert_eq!(primary, Some(2));
        assert_eq!(formations[1].id, "defensive");
        assert_eq!(formations[1].offsets, [[-1.0, 1.0], [1.0, 1.0], [0.0, 0.0]]);
        assert_eq!(formations[0].offsets[0], [-1.0, 2.0]);
    }

    #[test]
    fn members_hold_the_property_of_the_slot_they_fill() {
        let layout = Layout {
            kinds: ["front", "flank", "captain"].map(Id::from).to_vec(),
            ..layout()
        };
        let slots = ["rifle".to_string(), String::new(), "captain".to_string()];
        let held = slot_properties(&whole(&layout, &slots));
        assert_eq!(held, ["front", "front", "captain"].map(Id::from));
    }

    #[test]
    fn refuses_layouts_that_miss_members() {
        let slots = ["rifle".to_string(), String::new(), "captain".to_string()];
        assert!(arrange(&whole(&layout(), &slots), 4).is_none());
    }

    #[test]
    fn a_saved_regiment_nobody_commands_loads_as_one() {
        // `saved-games#load-uncommanded`
        use crate::fixtures::{placed, stored_organization};
        let bodies = HashMap::from([(
            Id::from("rifle"),
            Body {
                speed: Some(3.0),
                ..Body::default()
            },
        )]);
        for flags in [0, tgck::map::Head::UNCOMMANDED] {
            let stored = stored_organization("line", vec![placed(2, "rifle", 0, None, None)]);
            let mut squad = placed(1, "squad", 2, None, Some(stored));
            squad.head.flags = flags;
            let loaded = organizations(
                &[squad],
                &bodies,
                &HashMap::new(),
                &HashMap::new(),
                &HashMap::new(),
                &mut (1000..),
            );
            assert_eq!(loaded[0].uncommanded, flags != 0);
        }
    }

    #[test]
    fn a_saved_lone_unit_nobody_commands_loads_as_one() {
        // `saved-games#load-uncommanded`
        use crate::fixtures::placed;
        let body = Body {
            speed: Some(3.0),
            ..Body::default()
        };
        let bodies = HashMap::from([(Id::from("rifle"), body)]);
        for flags in [0, tgck::map::Head::UNCOMMANDED] {
            let mut unit = placed(1, "rifle", 2, None, None);
            unit.head.flags = flags;
            let loaded = organizations(
                &[unit],
                &bodies,
                &HashMap::new(),
                &HashMap::new(),
                &HashMap::new(),
                &mut (1000..),
            );
            assert_eq!(loaded[0].uncommanded, flags != 0);
        }
    }

    /// A squad of `layout()` placed on a map, with a rifle in the front
    /// slot's first place and the captain, in formation `formation`.
    fn squad(formation: i32, positions: &[i32]) -> Vec<Organization> {
        led(formation, positions, -1)
    }

    /// `squad`, recording the member in position `leader` as leading it.
    fn led(formation: i32, positions: &[i32], leader: i32) -> Vec<Organization> {
        use crate::fixtures::{placed, stored_organization};
        let members = vec![
            placed(2, "rifle", 0, None, None),
            placed(3, "captain", 0, None, None),
        ];
        let mut o = stored_organization("line", members);
        o.slots = vec!["rifle".into(), String::new(), "captain".into()];
        let place = o.positions[0].clone();
        o.positions = positions
            .iter()
            .map(|&index| tgck::map::Position {
                index,
                ..place.clone()
            })
            .collect();
        o.formation = formation;
        o.leader = leader;
        let moves = Body {
            speed: Some(3.0),
            ..Body::default()
        };
        organizations(
            &[placed(1, "squad", 2, None, Some(o))],
            &HashMap::from([
                (Id::from("rifle"), moves.clone()),
                (Id::from("captain"), moves),
            ]),
            &HashMap::new(),
            &HashMap::from([(Id::from("line"), layout())]),
            &HashMap::new(),
            &mut (1000..),
        )
    }

    #[test]
    fn the_leader_a_map_records_is_kept_where_its_position_has_a_member() {
        // After the rifle kept to be replaced in position 1.
        assert_eq!(led(1, &[0, -1, -1, 3], 3)[0].leader, Some(2));
        assert_eq!(led(1, &[0, -1, -1, 3], 0)[0].leader, Some(0));
        // An empty position, or none, leads nothing.
        assert_eq!(led(1, &[0, -1, -1, 3], 1)[0].leader, None);
        assert_eq!(squad(1, &[0, -1, -1, 3])[0].leader, None);
    }

    #[test]
    fn organizations_are_attached_only_where_their_hq_lists_them() {
        use crate::fixtures::{placed, stored_organization};
        use tgck::map::{Component, Detail, Hq, HqAttachment, State, Updatable};
        // An HQ listing organization 10 in its places, then an empty place.
        let place = |kind, organization| {
            Some(HqAttachment::Attached {
                kind,
                organization,
                queue_entry: -1,
            })
        };
        let places = Hq {
            updatable: Updatable { version: 1, id: 30 },
            version: 3,
            badge: 0,
            old: None,
            attachments: Some(vec![place(0, 10), place(3, 0)]),
        };
        let regiment = |id: u32, hq: Option<u32>| {
            let mut o = stored_organization("line", vec![placed(id + 1, "rifle", 0, None, None)]);
            // What an organization records of its own HQ doesn't decide it.
            o.hq = hq;
            placed(id, "squad", 2, None, Some(o))
        };
        let mut hq = regiment(30, None);
        let Detail::Actor(actor) = &mut hq.detail else {
            panic!();
        };
        let State::Decoded { components, .. } = &mut actor.state else {
            panic!();
        };
        components.push(Component::Hq(places));
        let moves = Body {
            speed: Some(3.0),
            ..Body::default()
        };
        let organizations = organizations(
            &[regiment(10, None), regiment(20, Some(30)), hq],
            &HashMap::from([(Id::from("rifle"), moves)]),
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &mut (1000..),
        );
        let hqs: Vec<_> = organizations.iter().map(|o| (o.id, o.hq)).collect();
        assert_eq!(hqs, [(10, Some(30)), (20, None), (30, None)]);
    }

    #[test]
    fn organizations_that_lost_members_keep_their_places() {
        // The front's second rifle is gone, its place kept for another.
        let [r] = &squad(1, &[0, -1, -1, 3])[..] else {
            panic!();
        };
        assert_eq!(r.formations.len(), 2);
        assert_eq!(
            r.formations[1].offsets,
            [[-1.0, 1.0], [1.0, 1.0], [0.0, 0.0]]
        );
        assert_eq!(
            r.formations[0].offsets,
            [[-1.0, 2.0], [1.0, 2.0], [0.0, 0.0]]
        );
        assert_eq!((r.primary, r.combat), (Some(2), Some(0)));
        // Kept to be replaced, as its slot's unit.
        let lost: Vec<_> = r.members.iter().map(|m| m.lost).collect();
        assert_eq!(lost, [None, Some(0.0), None]);
        assert_eq!(r.members[1].template.as_str(), "rifle");
    }

    #[test]
    fn organizations_keep_a_place_for_members_they_can_replace() {
        use crate::fixtures::{placed, stored_organization};
        let members = vec![
            placed(2, "rifle", 0, None, None),
            placed(3, "captain", 0, None, None),
        ];
        let mut o = stored_organization("line", members);
        o.slots = vec!["rifle".into(), String::new(), "captain".into()];
        let place = o.positions[0].clone();
        // The front's second rifle is gone, a fifth of the way back, its
        // template its slot's; what stood in the empty slot isn't
        // recorded.
        let lost = tgck::map::Position {
            index: -1,
            template: Some(String::new()),
            replenished: Some(20.0),
            ..place.clone()
        };
        let empty = tgck::map::Position {
            index: -1,
            ..place.clone()
        };
        o.positions = vec![place.clone(), lost, empty, place];
        let moves = Body {
            speed: Some(3.0),
            ..Body::default()
        };
        let all = organizations(
            &[placed(1, "squad", 2, None, Some(o))],
            &HashMap::from([
                (Id::from("rifle"), moves.clone()),
                (Id::from("captain"), moves),
            ]),
            &HashMap::new(),
            &HashMap::from([(Id::from("line"), layout())]),
            &HashMap::new(),
            &mut (100..),
        );
        let [r] = &all[..] else {
            panic!();
        };
        let lost: Vec<_> = r.members.iter().map(|m| m.lost).collect();
        assert_eq!(lost, [None, Some(20.0), None]);
        // Under the first id it's given to spare.
        assert_eq!(r.members[1].id, 100);
        assert_eq!(r.members[1].template.as_str(), "rifle");
        assert_eq!(r.formations[1].offsets.len(), 3);
        assert_eq!(r.primary, Some(2));
    }

    #[test]
    fn organizations_face_the_way_the_map_has_them_at_unit_length() {
        let mut truck = crate::fixtures::placed(1, "truck", 2, None, None);
        truck.head.facing = [0.0, -0.5, 0.0];
        let moves = Body {
            speed: Some(3.0),
            ..Body::default()
        };
        let all = organizations(
            &[truck],
            &HashMap::from([(Id::from("truck"), moves)]),
            &HashMap::new(),
            &HashMap::new(),
            &HashMap::new(),
            &mut (1000..),
        );
        assert_eq!(all[0].facing, [0.0, -1.0]);
    }

    #[test]
    fn organizations_start_in_the_formation_the_map_has_them_in() {
        assert_eq!(squad(0, &[0, -1, -1, 3])[0].formation, 0);
        assert_eq!(squad(1, &[0, -1, -1, 3])[0].formation, 1);
        // One the layout doesn't have leaves them in its starting one.
        assert_eq!(squad(5, &[0, -1, -1, 3])[0].formation, 1);
        // Places that don't fit the layout leave them as they stand.
        let r = &squad(0, &[0, 1])[0];
        assert_eq!((r.formations.len(), r.formation), (1, 0));
        assert!(r.formations[0].id.is_empty());
    }

    #[test]
    fn raises_organizations_in_their_starting_formation() {
        let body = Body {
            blocking: None,
            speed: Some(3.0),
            ..Body::default()
        };
        let recruits = Recruits {
            components: HashMap::from([(
                Id::from("squad"),
                OrganizationComponent {
                    layout: Id::from("line"),
                    slots: vec![Some(Id::from("rifle")), None, Some(Id::from("captain"))],
                },
            )]),
            bodies: HashMap::from([
                (Id::from("rifle"), body.clone()),
                (Id::from("captain"), body),
            ]),
            layouts: Arc::new(HashMap::from([(Id::from("line"), layout())])),
            ..Recruits::default()
        };
        assert_eq!(recruits.templates(), ["squad"]);
        // Facing +x, so the front's left-hand man stands on the +y side.
        let r = recruits
            .raise("Squad", 10, 2, [50.0, 50.0], [1.0, 0.0])
            .unwrap();
        assert_eq!((r.id, r.owner, r.formation, r.primary), (10, 2, 1, Some(2)));
        let placed: Vec<_> = r
            .members
            .iter()
            .map(|m| (m.id, m.template.as_str(), m.position))
            .collect();
        assert_eq!(
            placed,
            [
                (11, "rifle", [51.0, 51.0]),
                (12, "rifle", [51.0, 49.0]),
                (13, "captain", [50.0, 50.0]),
            ]
        );
        let lone = recruits
            .raise("rifle", 20, 2, [5.0, 6.0], [1.0, 0.0])
            .unwrap();
        assert!(lone.lone());
        assert_eq!(lone.members[0].id, 20);
        assert_eq!(lone.members[0].position, [5.0, 6.0]);
        assert!(lone.unpacks.is_none());
        assert!(
            recruits
                .raise("hut", 10, 2, [0.0, 0.0], [1.0, 0.0])
                .is_err()
        );
    }

    #[test]
    fn trucks_raise_with_what_they_unpack_into() {
        let recruits = Recruits {
            bodies: HashMap::from([
                (
                    Id::from("truck"),
                    Body {
                        blocking: None,
                        speed: Some(3.0),
                        ..Body::default()
                    },
                ),
                (
                    Id::from("depot"),
                    Body {
                        blocking: Some(tgdata::Shape::Rect {
                            width: 8.0,
                            height: 8.0,
                        }),
                        shape: tgdata::Shape::Rect {
                            width: 8.0,
                            height: 8.0,
                        },
                        speed: None,
                        fixed: true,
                        ..Body::default()
                    },
                ),
            ]),
            fighters: Arc::new(HashMap::from([(
                Id::from("depot"),
                Fighter {
                    health: 750.0,
                    ..Fighter::default()
                },
            )])),
            deployments: HashMap::from([
                (
                    Id::from("truck"),
                    Deployment {
                        unpacks_into: Some(Id::from("depot")),
                        packed_offset: [0.0, 0.0],
                        packed_facing: [1.0, 0.0],
                        packing: 7.0,
                        unpacking: 7.0,
                        pack_health_min: 0.5,
                    },
                ),
                (
                    Id::from("depot"),
                    Deployment {
                        unpacks_into: None,
                        packed_offset: [0.0, 0.0],
                        packed_facing: [0.0, -1.0],
                        packing: 8.0,
                        unpacking: 9.0,
                        pack_health_min: 0.5,
                    },
                ),
            ]),
            deploy_points: HashMap::from([(
                Id::from("depot"),
                DeployPoints {
                    creation: [2.0, 1.0],
                    deployment: [2.0, 6.0],
                },
            )]),
            ..Recruits::default()
        };
        let mut truck = recruits
            .raise("truck", 1, 2, [0.0, 0.0], [0.0, 1.0])
            .unwrap();
        let unpacks = truck.unpacks.as_ref().unwrap();
        assert_eq!(unpacks.building.template.as_str(), "depot");
        assert_eq!(unpacks.seconds, 9.0);
        assert!(unpacks.building.obstacle.is_some());
        assert_eq!(
            unpacks.room,
            tgdata::Shape::Rect {
                width: 12.0,
                height: 12.0
            }
        );
        // So it can commission what it lists once unpacked.
        assert_eq!(
            unpacks.building.deploy.map(|d| d.deployment),
            Some([2.0, 6.0])
        );
        truck.renumber(40);
        assert_eq!((truck.id, truck.members[0].id), (40, 40));
        let mut recruits = recruits;
        recruits
            .packs_into
            .insert(Id::from("depot"), Id::from("truck"));
        let packings = recruits.packings();
        let packs = &packings[&Id::from("depot")];
        assert_eq!(packs.truck.template.as_str(), "truck");
        assert_eq!((packs.seconds, packs.facing), (8.0, [1.0, 0.0]));

        // The truck the data gives, though another, listed by a building as
        // the battleship lists amphibious ones, unpacks into it too.
        let mut boat = recruits.deployments[&Id::from("truck")].clone();
        boat.packed_facing = [0.0, 1.0];
        recruits.deployments.insert(Id::from("a_boat"), boat);
        recruits.bodies.insert(
            Id::from("a_boat"),
            recruits.bodies[&Id::from("truck")].clone(),
        );
        recruits
            .lists
            .insert(Id::from("battleship"), vec![Id::from("a_boat")]);
        assert_eq!(
            recruits.packings()[&Id::from("depot")]
                .truck
                .template
                .as_str(),
            "truck"
        );

        // A truck the map starts with unpacks too.
        let truck = crate::fixtures::placed(5, "truck", 2, None, None);
        let mut placed = organizations(
            &[truck],
            &recruits.bodies,
            &recruits.fighters,
            &recruits.layouts,
            &recruits.ranges,
            &mut (1000..),
        );
        recruits.give_unpacks(&mut placed[0]);
        let unpacks = placed[0]
            .unpacks
            .as_ref()
            .map(|u| u.building.template.as_str());
        assert_eq!(unpacks, Some("depot"));
    }

    #[test]
    fn relations_skip_empty_slots_and_are_at_war_where_unset() {
        use Relation::{Ally, Enemy, Neutral};
        assert_eq!(
            by_index(&[true, false, true, true], &[1, 0, 2]),
            [Ally, Neutral, Enemy]
        );
    }
}
