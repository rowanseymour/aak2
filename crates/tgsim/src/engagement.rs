//! Organizations taking on enemies: engaging, closing in, pursuing and
//! breaking off.

use std::collections::BTreeMap;
use std::sync::Arc;

use tgmap::{Obstacle, Tile, Zone};

use crate::astray::Errand;
use crate::bumping::{Blocker, Surroundings};
use crate::follow::NEW_AIM;
use crate::{
    CONTACT, Footing, Order, OutOfReach, PURSUIT_DRIFT, Piece, Relation, Step, Target, World,
    bounding_radius, distance, drifted, heading, squared_distance, within, within_strictly,
};

/// How far inside its reach a man closing in on a thing has to come
/// before he stops, so that he's within it despite rounding.
const STOP_SHORT: f32 = 0.0001;

/// Whether a thing whose footing in a zone was `was` and is now `now` has
/// come in: onto a tile of the zone it wasn't on, by moving or by the
/// zone newly covering it, or by changing sides.
pub(crate) fn came_in(was: Option<&Footing>, (tiles, owner): &Footing) -> bool {
    was.is_none_or(|(had, by)| by != owner || tiles.iter().any(|t| !had.contains(t)))
}

/// How far the thing that blocked a unit's way has to move for the unit
/// to forget what it couldn't reach ([combat#unreachable-forgotten]).
///
/// [combat#unreachable-forgotten]: ../../../docs/spec/combat.toml
const BLOCKER_MOVED: f32 = 1.0;

/// The plans in a row that leave a unit ordered alone short of its target
/// before it gives up.
const SHORT_PLANS: u8 = 3;

impl World {
    /// Ends the engagements whose enemies are gone, then engages organizations
    /// with what `fired_on` says fired on them, by organization, where it's in
    /// their operational range and they [answer it](World::answers_fire),
    /// [`World::aggressive`] ones with enemies
    /// that come within their control range and enemies their moving
    /// units run into, any with the enemy its attack order names coming
    /// within its control range, and those on [`Order::Pursue`] with their enemy once
    /// near enough. Organizations on [`Order::Run`], or routing, engage
    /// nothing. On its beat an organization breaks off to chase the enemy
    /// it's pursuing as that moves out of its control zone, and stops once
    /// it's back in it, out of reach or halted, and an engaged one hands a target
    /// to its members that aren't fighting.
    pub(crate) fn engage(&mut self, fired_on: &[(usize, Target)]) {
        for r in 0..self.organizations.len() {
            self.keep_up_fight(r);
        }
        let meetings = self.meetings(fired_on);
        self.join_fights(meetings);
        for r in 0..self.organizations.len() {
            self.look_behind(r);
        }
        for r in 0..self.organizations.len() {
            let organization = &self.organizations[r];
            // A unit on its own goes after what it's attacking itself.
            if let Order::Pursue(e) = organization.order
                && organization.engaged.is_empty()
                && !organization.chasing()
                && !self.lone(r)
            {
                self.pursue(r, e);
            }
            if self.on_beat(r) {
                self.hand_out_target(r, false);
            }
        }
    }

    /// Has the organization at `r`, while engaged, hand what
    /// [`World::handed`] picks to each of its members on the ground but
    /// those going back to it: to `all`, or only those not fighting.
    pub(crate) fn hand_out_target(&mut self, r: usize, all: bool) {
        let Some(handed) = self.handed(r) else {
            return;
        };
        for u in self.survivors(r).collect::<Vec<_>>() {
            let unit = &mut self.units[u];
            let back = unit.errand == Some(Errand::Rejoin);
            if unit.descent.is_none() && !back && (all || unit.target.is_none()) {
                unit.handed = Some(handed);
            }
        }
    }

    /// What the organization at `r` hands its members, of what it's
    /// engaged with: the one of highest tier as it joined the engagement,
    /// the first to join among equals.
    fn handed(&self, r: usize) -> Option<Piece> {
        let organization = &self.organizations[r];
        let joined = |e: &Piece| {
            let mut tiers = organization.joined_tiers.iter();
            tiers.find(|(p, _)| p == e).map_or(0, |&(_, tier)| tier)
        };
        // Reversed, as the last of the highest is the one found.
        organization
            .engaged
            .iter()
            .rev()
            .max_by_key(|e| joined(e))
            .copied()
    }

    /// Whether the organization at `r` takes on enemies that come within
    /// its control range or that it runs into, not only what fires on it:
    /// as the data has it for what it's doing, else as the formation it was
    /// put in is ([combat#formation-aggressiveness]).
    ///
    /// [combat#formation-aggressiveness]: ../../../docs/spec/combat.toml
    pub fn aggressive(&self, r: usize) -> bool {
        let organization = &self.organizations[r];
        let formation = &organization.formations[organization.formation];
        (self.conduct(self.activity(r)).aggressive).unwrap_or(formation.aggressive)
    }

    /// Whether the organization at `r` takes on what hits it: if it's
    /// [`World::aggressive`], or stands and isn't unpacking
    /// ([combat#engagement-triggers]).
    ///
    /// [combat#engagement-triggers]: ../../../docs/spec/combat.toml
    fn answers_fire(&self, r: usize) -> bool {
        // A move it's yet to plan has it on its way already.
        let walking = self.organizations[r].task.pending.is_some() || self.regiment_moving(r);
        let unpacking = self.unpacking(r) || self.activity(r) == "mind_unpacking";
        self.aggressive(r) || !(walking || unpacking)
    }

    /// Has the organization at `r` give up or keep chasing what it pursues,
    /// go back to moving once it's done fighting and standing, and end its
    /// engagements with what's gone out of its reach.
    fn keep_up_fight(&mut self, r: usize) {
        if let Order::Pursue(e) = self.organizations[r].order {
            if self.lost(r, e) {
                self.give_up(r);
            } else if self.on_beat(r) {
                self.keep_chasing(r, e);
            }
        }
        let organization = &self.organizations[r];
        if !matches!(organization.order, Order::Move | Order::Pursue(_))
            && organization.engaged.is_empty()
            && !organization.hand_out
            && organization.task.pending.is_none()
            && organization.route_end.is_none()
            && !self.survivors(r).any(|u| self.units[u].moving())
        {
            let before = organization.current_formation();
            self.organizations[r].order = Order::Move;
            if self.organizations[r].current_formation() != before {
                self.take_places(r);
            }
        }
        let engaged = std::mem::take(&mut self.organizations[r].engaged);
        let fought = !engaged.is_empty();
        let left: Vec<Piece> = engaged
            .into_iter()
            .filter(|&e| self.within_range(r, e))
            .collect();
        let done = left.is_empty();
        self.organizations[r].engaged = left;
        if !done {
            return;
        }
        // However the fight ended, the next is handed out afresh, and a
        // chase it held back may start again.
        self.organizations[r].joined_tiers.clear();
        self.organizations[r].task.chase_held = false;
        for &u in &self.organizations[r].units {
            self.units[u].handed = None;
        }
        if fought {
            self.disengage(r);
        }
    }

    /// Each organization and what it meets: what fired on it, if it answers
    /// fire, what its moving units run into, and what's
    /// within an aggressive one's control. Its units note what they ran
    /// into. A lone unit meets nothing: it has no engagement, and fights
    /// as [`decide_lone`](World::decide_lone) has it.
    fn meetings(&mut self, fired_on: &[(usize, Target)]) -> Vec<(usize, Piece)> {
        // What fired is weighed by its regiment, as
        // [`join_fights`](World::join_fights) has it: the shooter itself
        // may stand further off.
        let mut meetings: Vec<(usize, Piece)> = (fired_on.iter())
            .filter(|&&(r, _)| !self.lone(r) && self.answers_fire(r))
            .map(|&(r, from)| (r, self.piece(from)))
            .collect();
        let mut run_into = Vec::new();
        for (u, unit) in self.units.iter().enumerate() {
            let r = unit.organization;
            // One standing runs into nothing.
            if !unit.alive()
                || unit.in_air()
                || !unit.moving()
                || self.lone(r)
                || !self.aggressive(r)
            {
                continue;
            }
            if let Some(t) = self.run_into(u) {
                meetings.push((r, self.piece(t)));
                run_into.push((u, t));
            }
        }
        for (u, t) in run_into {
            self.units[u].met = Some(t);
        }
        // Every regiment looks round, aggressive or not, so that turning
        // aggressive doesn't take on what was standing there all along.
        for r in 0..self.organizations.len() {
            // One standing alone has no zone: laid again, it brings in
            // all that's there.
            if self.destroyed(r) || self.lone(r) {
                self.organizations[r].zone_inside.clear();
                continue;
            }
            let zone = self.control_zone(r);
            let (inside, came) = self.look_round_zone(r, &zone);
            let (aggressive, target) = (self.aggressive(r), self.named_enemy(r));
            let takes = |e: &Piece| aggressive || target == Some(*e);
            let found = self.in_control(r, &zone, &came).into_iter().filter(takes);
            meetings.extend(found.map(|e| (r, e)).collect::<Vec<_>>());
            self.organizations[r].zone_inside = inside;
        }
        meetings
    }

    /// The enemy unit or building the unit at `u` runs into, if it has a
    /// weapon for it and its organization can engage it: its blocking shape against the enemy's, where this
    /// step takes it or, as it looks at its move, swept ahead.
    fn run_into(&self, u: usize) -> Option<Target> {
        let step = self.step();
        let unit = &self.units[u];
        let bodies: Vec<Obstacle> = unit
            .next_step(step)
            .into_iter()
            .chain(unit.sweep(step))
            .collect();
        if bodies.is_empty() {
            return None;
        }
        let r = unit.organization;
        let blocks = |o: &Obstacle| {
            bodies.iter().any(|body| {
                let reach = bounding_radius(body.shape) + bounding_radius(o.shape);
                distance(body.position, o.position) <= reach && o.overlaps(body)
            })
        };
        let can = |t: Target| {
            let enemy = self.piece(t);
            self.hostile(r, enemy)
                && self.wielded(u).any(|w| self.bears_on(u, w, t))
                && self.can_engage(r, enemy)
        };
        let units = (self.units.iter().enumerate()).filter_map(|(v, other)| {
            let shape = other
                .shape
                .filter(|_| v != u && other.alive() && !other.in_air())?;
            let o = Obstacle::new(other.position, other.facing, shape);
            blocks(&o).then_some(Target::Unit(v))
        });
        let buildings = (self.buildings.iter().enumerate()).filter_map(|(b, building)| {
            let o = building.obstacle.as_ref().filter(|_| building.standing())?;
            blocks(o).then_some(Target::Building(b))
        });
        units.chain(buildings).find(|&t| can(t))
    }

    /// The enemy the organization at `r`'s attack order names, if it
    /// names a whole regiment or a building: an order naming one unit of
    /// a regiment makes that regiment no attack target.
    fn named_enemy(&self, r: usize) -> Option<Piece> {
        let organization = &self.organizations[r];
        match organization.order {
            Order::Pursue(e) if organization.task.quarry.is_none() => Some(e),
            _ => None,
        }
    }

    /// What stands in `zone`, the control zone of the organization at `r`, by
    /// its footing there, and what of that has come in since its last
    /// look.
    fn look_round_zone(&self, r: usize, zone: &Zone) -> (BTreeMap<Target, Footing>, Vec<Target>) {
        let inside = self.footings(zone);
        let was = &self.organizations[r].zone_inside;
        let came = (inside.iter())
            .filter(|&(t, at)| came_in(was.get(t), at))
            .map(|(&t, _)| t)
            .collect();
        (inside, came)
    }

    /// What stands in `zone`, by the tiles of it each stands on and whose
    /// it is.
    pub(crate) fn footings(&self, zone: &Zone) -> BTreeMap<Target, Footing> {
        (self.targets())
            .filter_map(|t| {
                let tiles = self.zone_tiles(zone, t);
                (!tiles.is_empty()).then(|| (t, (tiles, self.owner(t))))
            })
            .collect()
    }

    /// Engages each organization with what it meets, unless it can't.
    fn join_fights(&mut self, meetings: Vec<(usize, Piece)>) {
        for (r, enemy) in meetings {
            let organization = &self.organizations[r];
            // What's already gone or out of reach would only be dropped
            // again, such as what fired the tick it died.
            if organization.order == Order::Run
                || organization.routing()
                || organization.engaged.contains(&enemy)
                || !self.within_range(r, enemy)
                || self.destroyed(r)
                || !self.can_engage(r, enemy)
            {
                continue;
            }
            let (first, chasing) = (organization.engaged.is_empty(), organization.chasing());
            self.join(r, enemy);
            // A fight ends a chase, the attack order going on beneath it.
            self.organizations[r].task.chased = None;
            if chasing {
                self.organizations[r].task.chase_held = true;
            }
            if first {
                self.hold(r, enemy);
                self.hand_out_target(r, true);
            }
        }
    }

    /// Adds `enemy` to what the organization at `r` is engaged with, with
    /// its tier as it joins.
    pub(crate) fn join(&mut self, r: usize, enemy: Piece) {
        let tier = self.piece_tier(r, enemy);
        let organization = &mut self.organizations[r];
        organization.joined_tiers.retain(|&(p, _)| p != enemy);
        organization.joined_tiers.push((enemy, tier));
        organization.engaged.push(enemy);
    }

    /// Whether the enemy organization `e` has pulled out of the control
    /// zone of the organization at `r` while staying within its
    /// operational range, and is on the move: one to chase.
    fn slipped(&self, r: usize, e: usize) -> bool {
        let enemy = Piece::Organization(e);
        !self.pursued_in_control(r, enemy) && self.within_range(r, enemy) && self.on_the_move(e)
    }

    /// Whether the organization at `e` is moving, retreating or routing:
    /// one that stands, fights, or is attacking or chasing isn't.
    fn on_the_move(&self, e: usize) -> bool {
        let doing = self.activity(e);
        matches!(doing, "mind_moving" | "mind_retreating" | "mind_routing")
    }

    /// Whether what the organization at `r` goes after in `enemy` is in
    /// its control zone.
    pub(crate) fn pursued_in_control(&self, r: usize, enemy: Piece) -> bool {
        let zone = self.control_zone(r);
        match enemy {
            Piece::Organization(e) => {
                (self.pursued(r, e)).any(|u| self.in_zone(&zone, Target::Unit(u)))
            }
            Piece::Building(b) => self.in_zone(&zone, Target::Building(b)),
        }
    }

    /// The members of the enemy organization `e` that the organization at
    /// `r` goes after: the one unit it was sent after, or all of them.
    fn pursued(&self, r: usize, e: usize) -> impl Iterator<Item = usize> + '_ {
        let quarry = self.organizations[r].task.quarry;
        (self.survivors(e)).filter(move |&u| quarry.is_none_or(|q| q == u))
    }

    /// Where what the organization at `r` goes after in `enemy` stands:
    /// the one unit it was sent after, or `enemy`'s middle.
    fn pursued_at(&self, r: usize, enemy: Piece) -> [f32; 2] {
        match self.organizations[r].task.quarry {
            Some(u) => self.units[u].position,
            None => self.middle(enemy),
        }
    }

    /// Looks at how the organization at `r` stands to the enemy `e` it's
    /// pursuing: breaking off a fight to chase it once it's slipped away,
    /// or ending a chase once it's back in reach, gone too far or no longer
    /// on the move, else
    /// turning after it. Only what it was ordered to attack is chased: not
    /// a building, which doesn't get away, nor a guard's intruder.
    fn keep_chasing(&mut self, r: usize, enemy: Piece) {
        let organization = &self.organizations[r];
        let Piece::Organization(e) = enemy else {
            return;
        };
        if organization.task.guard.is_some() {
            return;
        }
        let (chasing, fighting) = (organization.chasing(), !organization.engaged.is_empty());
        if !chasing && !fighting {
            return;
        }
        // A fight that drew it off the chase holds it there, unless what
        // it chased is in it as the target it hands out.
        let held = organization.task.chase_held && self.handed(r) != Some(enemy);
        match (chasing, self.slipped(r, e)) {
            (false, true) if held => {}
            (false, true) => self.break_off(r, e),
            (true, true) => _ = self.chase(r, enemy, false),
            (true, false) => {
                // Back to the attack order's approach, in formation.
                self.organizations[r].task.chased = None;
                self.chase(r, enemy, true);
            }
            (false, false) => {}
        }
    }

    /// Has the organization at `r` drop every fight and run after the
    /// enemy `e`, out of formation, each member where it stood from its
    /// leader and none firing.
    fn break_off(&mut self, r: usize, e: usize) {
        self.organizations[r].engaged.clear();
        self.organizations[r].task.chased = Some(e);
        for u in self.survivors(r).collect::<Vec<_>>() {
            let unit = &mut self.units[u];
            unit.target = None;
            unit.closing = None;
        }
        self.break_formation(r);
        self.chase(r, Piece::Organization(e), true);
    }

    /// Moves each unit that's chosen to go after its target until it's
    /// within the range it's going for. One whose target is gone stops
    /// where it is to take on the next, and goes back to its place only
    /// once there's nothing left to pick. Its way is planned afresh only
    /// once its aim has changed, and one that finds no way there remembers
    /// the thing as out of reach and stops ([combat#unreachable-targets]).
    ///
    /// [combat#unreachable-targets]: ../../../docs/spec/combat.toml
    pub(crate) fn close_in(&mut self) {
        // What's around, found once for all that look this tick.
        let mut around = None;
        for u in 0..self.units.len() {
            let unit = &self.units[u];
            let Some(range) = unit.closing.filter(|_| unit.alive()) else {
                continue;
            };
            let r = unit.organization;
            let Some(t) = unit.target.filter(|&t| self.still_there(u, t)) else {
                // Only looked at, so the match's chances are left as they are.
                if self.decide_attack(u, &mut self.rng.clone()).is_some() {
                    self.units[u].halt();
                    continue;
                }
                // Ordered alone after it, its order's over.
                if let Some(Errand::Attack(_)) = self.units[u].errand {
                    self.end_errand(u);
                    continue;
                }
                // A lone unit has no place, and stands till it's hit again.
                if self.lone(r) {
                    self.units[u].halt();
                    self.units[u].closing = None;
                    continue;
                }
                let place = self.formation_place(r, u);
                let facing = self.regiment_facing(r);
                match place {
                    Some(place) => self.take_place(u, place, facing, false),
                    None => self.units[u].closing = None,
                }
                continue;
            };
            let s = Target::Unit(u);
            // Within reach by its soft shape, less a hair, or by as far as
            // its next step takes it if that's more: the step that would
            // bring it within isn't taken.
            let next = unit.speed * unit.course.pace * self.step();
            let step = distance(unit.previous, unit.position).max(next);
            let reach = (range - STOP_SHORT).max(step);
            let gap = match self.soft_gap(s, t) {
                Some(gap) if gap > reach => gap,
                _ => {
                    let unit = &mut self.units[u];
                    unit.halt();
                    unit.approaching = None;
                    continue;
                }
            };
            // His aim, the point of the thing's soft shape nearest him,
            // is worked out at his looks ([movement#move-to-thing-aim]).
            //
            // [movement#move-to-thing-aim]: ../../../docs/spec/movement.toml
            let moving = !unit.course.path.is_empty();
            if moving && unit.look != 0.0 {
                continue;
            }
            let there = self.position(t);
            let (aim, left_out) = match t {
                Target::Building(b) => (
                    self.outline_aim(b, unit.position),
                    self.buildings[b].obstacle.is_some().then_some(b),
                ),
                Target::Unit(v) => (self.unit_outline_aim(v, unit.position), None),
            };
            // On his way, with no room on that point for something else,
            // the thing's own position.
            let no_room = moving && aim != there && {
                let around = around.get_or_insert_with(|| Surroundings::new(self));
                !self.room_at(around, u, aim, left_out)
            };
            let goal = if no_room { there } else { aim };
            // Any change is a new aim on a thing that never moves. On one
            // that can it's by how far he has to go, less his own soft
            // bounding radius, the thing's when aimed at its position,
            // and the range on the approach of an attack.
            let fixed = matches!(t, Target::Building(_));
            let soft = |t: Target| self.any_fighter(t).map_or(0.0, |f| bounding_radius(f.soft));
            let mut to_go = distance(unit.position, goal) - soft(s);
            if goal == there {
                to_go -= soft(t);
            }
            if let Target::Unit(v) = t
                && self.hostile(r, Piece::Organization(self.units[v].organization))
            {
                to_go -= range;
            }
            let to_go = to_go.max(0.0);
            let near = |at: [f32; 2]| match fixed {
                true => (at[0] - goal[0]).abs().max((at[1] - goal[1]).abs()) < NEW_AIM,
                false => squared_distance(at, goal) <= PURSUIT_DRIFT * to_go * to_go,
            };
            // A building's by where his route was planned to, which may
            // end short of it. A route that ends short of a thing that
            // can move is planned again, till there's no way.
            let headed = match fixed {
                true => unit.course.goal.filter(|_| moving),
                false => unit.course.path.first().copied(),
            };
            let on_course = headed.is_some_and(near);
            if on_course {
                continue;
            }
            // His walk over short of reach, he stands till he's next given
            // the work, and sets off afresh from there.
            if unit.course.path.is_empty() && unit.approaching == Some(t) {
                let unit = &mut self.units[u];
                (unit.closing, unit.approaching) = (None, None);
                unit.halt();
                continue;
            }
            // Planned as any move to the thing, the thing itself no
            // obstacle to it.
            let route = self.plan_onto(u, goal, t, true).unwrap_or_default();
            let way = route.points.clone();
            // Alone, or ordered alone after it, it gives up once there's
            // no way there.
            let lone = self.lone(r);
            let alone = lone || matches!(self.units[u].errand, Some(Errand::Attack(_)));
            if alone && self.no_way(u, &way, goal, gap, range) {
                match lone {
                    true => self.call_off_lone_attack(u),
                    false => self.end_errand(u),
                }
                continue;
            }
            // With no way there, a member stops where it is to pick again
            // without it.
            if way.is_empty() {
                self.remember_out_of_reach(u, t);
                let unit = &mut self.units[u];
                (unit.target, unit.approaching) = (None, None);
                unit.halt();
                continue;
            }
            let unit = &mut self.units[u];
            // Going to another thing, it has to get right there.
            unit.take_route(route, goal, true);
            unit.course.onto = Some(t);
            unit.approaching = (!way.is_empty()).then_some(t);
        }
    }

    /// Has the unit at `u` remember `t`, which its move at it failed to
    /// reach, with the thing that blocked its last step if one did. One
    /// already remembered stays as it was ([combat#unreachable-targets]).
    ///
    /// [combat#unreachable-targets]: ../../../docs/spec/combat.toml
    pub(crate) fn remember_out_of_reach(&mut self, u: usize, t: Target) {
        let unit = &self.units[u];
        if unit.out_of_reach.iter().any(|o| o.thing == t) {
            return;
        }
        let blocker = match unit.blocked {
            Some(Blocker::Unit(b)) => Some(Target::Unit(b)),
            Some(Blocker::Building(b)) => Some(Target::Building(b)),
            _ => None,
        };
        let blocker = blocker.map(|b| (b, self.position(b)));
        let since = self.time;
        (self.units[u].out_of_reach).push(OutOfReach {
            thing: t,
            since,
            blocker,
        });
    }

    /// Drops the move of the unit at `u`, which has failed, remembering
    /// the thing it was at as out of reach.
    pub(crate) fn fail_move(&mut self, u: usize) {
        if let Some(t) = self.units[u].course.onto {
            self.remember_out_of_reach(u, t);
        }
        self.units[u].halt();
    }

    /// Has each unit, about once a second, forget the things out of reach
    /// it's remembered for [`Rules::unreachable_seconds`](crate::Rules),
    /// or whose blocking thing is gone or has moved
    /// ([combat#unreachable-forgotten]).
    ///
    /// [combat#unreachable-forgotten]: ../../../docs/spec/combat.toml
    pub(crate) fn forget_out_of_reach(&mut self) {
        let (now, kept) = (self.time, self.rules.unreachable_seconds);
        for u in 0..self.units.len() {
            if self.units[u].out_of_reach.is_empty() || !self.on_beat(u) {
                continue;
            }
            let mut remembered = std::mem::take(&mut self.units[u].out_of_reach);
            remembered.retain(|o| {
                let blocked = o.blocker.is_none_or(|(b, at)| {
                    self.fighter(b).is_some() && distance(self.position(b), at) <= BLOCKER_MOVED
                });
                now - o.since <= kept && blocked
            });
            self.units[u].out_of_reach = remembered;
        }
    }

    /// Whether the unit at `u` remembers `t` as out of reach.
    pub(crate) fn out_of_reach(&self, u: usize, t: Target) -> bool {
        self.units[u].out_of_reach.iter().any(|o| o.thing == t)
    }

    /// Whether `way`, planned for the unit at `u` to `goal` while `gap` from
    /// it, means there's no way for it to come within `range`: none at all,
    /// or the third plan in a row to leave it short. A plan that gets it
    /// further on than the best before doesn't count towards the three.
    fn no_way(&mut self, u: usize, way: &[[f32; 2]], goal: [f32; 2], gap: f32, range: f32) -> bool {
        // Last waypoint first.
        let Some(&end) = way.first() else {
            return true;
        };
        let unit = &mut self.units[u];
        // Shapes take as much off the gap at the way's end as here.
        let shapes = distance(unit.position, goal) - gap;
        let left = distance(end, goal) - shapes;
        if left <= range {
            unit.short = None;
            return false;
        }
        let (plans, best) = match unit.short {
            Some((plans, best)) if left < best => (plans, left),
            Some((plans, best)) => (plans + 1, best),
            None => (1, left),
        };
        unit.short = Some((plans, best));
        plans >= SHORT_PLANS
    }

    /// Whether the enemy an organization is pursuing, or the one unit of
    /// it it was sent after, is no longer one to go after.
    fn lost(&self, r: usize, enemy: Piece) -> bool {
        let quarry = self.organizations[r].task.quarry;
        let gone = quarry.is_some_and(|u| {
            Piece::Organization(self.units[u].organization) != enemy || !self.units[u].alive()
        });
        gone || !self.piece_stands(enemy) || !self.hostile(r, enemy)
    }

    /// Has the unit at `u`, standing alone and attacking, give up its
    /// attack and stand where it is.
    pub(crate) fn call_off_lone_attack(&mut self, u: usize) {
        let unit = &mut self.units[u];
        (unit.target, unit.closing) = (None, None);
        unit.halt();
        let r = unit.organization;
        self.give_up(r);
    }

    /// Calls off an organization's pursuit, leaving it to stand where it is
    /// once done with any engagement.
    pub(crate) fn give_up(&mut self, r: usize) {
        let here = self.standing_point(r);
        let organization = &mut self.organizations[r];
        organization.order = Order::Move;
        organization.task.resume = None;
        if let Some(guard) = &mut organization.task.guard {
            guard.step = Step::Unsent;
        }
        if organization.engaged.is_empty() {
            let facing = organization.facing;
            self.send(r, here, facing);
        }
    }

    /// Moves an organization that isn't engaged on after the enemy `enemy`
    /// it's pursuing: engaging it once it's within its reach
    /// ([`Rules::pursuit_reach`](crate::Rules::pursuit_reach)), else turning
    /// after it as it gets away, and giving up where it stops short of it.
    fn pursue(&mut self, r: usize, enemy: Piece) {
        if self.destroyed(r) {
            return;
        }
        let reach = self.reach_of(r);
        let in_control = self.pursued_in_control(r, enemy);
        // Both regiments' own positions, trailing on the march, not where
        // their members stand.
        let there = match (self.organizations[r].task.quarry, enemy) {
            (Some(u), _) => self.units[u].position,
            (None, Piece::Organization(e)) => self.organizations[e].banner.at,
            (None, Piece::Building(b)) => self.buildings[b].position,
        };
        // It closes in on a city's building, but never fights it.
        let fights = !matches!(enemy, Piece::Building(b) if self.of_city(Target::Building(b)));
        if fights && in_control && within(self.organizations[r].banner.at, there, reach) {
            self.join(r, enemy);
            self.hold(r, enemy);
            self.hand_out_target(r, true);
            return;
        }
        if !self.chase(r, enemy, false) && !self.underway(r) {
            self.found_no_way(r, enemy);
            self.give_up(r);
        }
    }

    /// Sends an organization toward what it goes after in `enemy`, as
    /// [`World::pursued_at`] has it, `afresh` or once that's drifted
    /// [`PURSUIT_DRIFT`](crate::PURSUIT_DRIFT) off where the organization's headed. Returns
    /// whether it was sent.
    pub(crate) fn chase(&mut self, r: usize, enemy: Piece, afresh: bool) -> bool {
        let (here, there) = (self.centre(r), self.pursued_at(r, enemy));
        if !afresh && !drifted(self.sent_to(r), there, here) {
            return false;
        }
        self.send_along(r, there);
        true
    }

    /// Whether any of the organization at `r`'s members has a weapon for `t`.
    fn fires_on(&self, r: usize, t: Target) -> bool {
        (self.survivors(r)).any(|u| self.wielded(u).any(|w| self.bears_on(u, w, t)))
    }

    /// Whether the organization at `r` can engage `enemy`: something of it
    /// is still there that one of its members has a weapon for. It never
    /// engages a city's buildings, and what can be neither destroyed nor
    /// captured only as its attack order's target
    /// ([combat#engageable-enemies]).
    ///
    /// [combat#engageable-enemies]: ../../../docs/spec/combat.toml
    pub(crate) fn can_engage(&self, r: usize, enemy: Piece) -> bool {
        if self.piece_tier(r, enemy) == 1 {
            return false;
        }
        match enemy {
            Piece::Building(b) if self.of_city(Target::Building(b)) => false,
            Piece::Organization(e) => self.survivors(e).any(|u| self.fires_on(r, Target::Unit(u))),
            Piece::Building(b) => self.fires_on(r, Target::Building(b)),
        }
    }

    /// The enemies with something that `came` into an organization's
    /// control zone, `zone`, that its members can fire on, but for what it left a
    /// fight with that's not come onto a tile of the zone new to it.
    fn in_control(&self, r: usize, zone: &Zone, came: &[Target]) -> Vec<Piece> {
        let fires_on = |t: Target| self.fires_on(r, t);
        let left_behind = &self.organizations[r].left_behind;
        let came_in = |t: Target| match left_behind.iter().find(|(l, _)| *l == t) {
            Some((_, was)) => self.zone_tiles(zone, t).iter().any(|t| !was.contains(t)),
            None => true,
        };
        let mut found = Vec::new();
        for &t in came {
            let enemy = self.piece(t);
            if !found.contains(&enemy) && came_in(t) && self.hostile(r, enemy) && fires_on(t) {
                found.push(enemy);
            }
        }
        found
    }

    /// Has the organization at `r` leave the fight it's in for an order,
    /// to be drawn back in only as [`Organization::left_behind`] has it.
    pub(crate) fn leave_fight(&mut self, r: usize) {
        let engaged = std::mem::take(&mut self.organizations[r].engaged);
        let zone = self.control_zone(r);
        for enemy in engaged {
            for t in self.targets_of(enemy).collect::<Vec<_>>() {
                let tiles = self.zone_tiles(&zone, t);
                let left_behind = &mut self.organizations[r].left_behind;
                left_behind.retain(|(l, _)| *l != t);
                if !tiles.is_empty() {
                    left_behind.push((t, tiles));
                }
            }
        }
    }

    /// Notes where each thing the organization at `r` left a fight with
    /// stands in its control zone now, forgetting it once it's engaged
    /// again, gone or out of the zone, as it can only come in afresh.
    fn look_behind(&mut self, r: usize) {
        if self.organizations[r].left_behind.is_empty() {
            return;
        }
        let zone = self.control_zone(r);
        let mut left_behind = std::mem::take(&mut self.organizations[r].left_behind);
        let engaged = &self.organizations[r].engaged;
        left_behind.retain_mut(|(t, tiles)| {
            if self.fighter(*t).is_none() || engaged.contains(&self.piece(*t)) {
                return false;
            }
            *tiles = self.zone_tiles(&zone, *t);
            !tiles.is_empty()
        });
        self.organizations[r].left_behind = left_behind;
    }

    /// The tiles of `zone` under `t`, as [`World::in_zone`] counts them.
    fn zone_tiles(&self, zone: &Zone, t: Target) -> Vec<Tile> {
        let blocking = match t {
            Target::Building(b) => self.buildings[b].obstacle.as_ref(),
            Target::Unit(_) => None,
        };
        match blocking {
            Some(o) => zone.under(o).collect(),
            None => {
                let tile = Tile::at(self.position(t));
                zone.has(tile).then_some(tile).into_iter().collect()
            }
        }
    }

    /// The tiles within an organization's control range of its own
    /// position.
    pub(crate) fn control_zone(&self, r: usize) -> Arc<Zone> {
        let organization = &self.organizations[r];
        let reach = organization.control(&self.rules.guard_rules);
        self.pathing.zone(organization.banner.at, reach)
    }

    /// Whether `t` is in `zone`: by the tile under it, or for what blocks
    /// tiles any of those under it.
    pub(crate) fn in_zone(&self, zone: &Zone, t: Target) -> bool {
        let blocking = match t {
            Target::Building(b) => self.buildings[b].obstacle.as_ref(),
            Target::Unit(_) => None,
        };
        match blocking {
            Some(o) => zone.meets(o),
            None => zone.holds(self.position(t)),
        }
    }

    /// The player a piece belongs to.
    pub fn piece_owner(&self, enemy: Piece) -> u32 {
        match enemy {
            Piece::Organization(e) => self.organizations[e].owner,
            Piece::Building(b) => self.buildings[b].owner,
        }
    }

    pub(crate) fn hostile(&self, r: usize, enemy: Piece) -> bool {
        let owner = self.piece_owner(enemy);
        self.sides.relation(self.organizations[r].owner, owner) == Relation::Enemy
    }

    /// Whether `enemy` is still one to `r` and in its operational range, or
    /// close enough to be run into where it has none.
    pub(crate) fn within_range(&self, r: usize, enemy: Piece) -> bool {
        let reach = self.organizations[r].operational_range.max(CONTACT);
        let here = self.organizations[r].banner.at;
        let near = match enemy {
            // The enemy regiment itself, or any of its units with it.
            Piece::Organization(e) => {
                let at = |p: [f32; 2]| within_strictly(here, p, reach);
                let mut with = self.survivors(e).filter(|&u| self.judged_with(u));
                self.survivors(e).next().is_some()
                    && (at(self.organizations[e].banner.at)
                        || with.any(|u| at(self.units[u].position)))
            }
            Piece::Building(b) => {
                let building = &self.buildings[b];
                building.standing() && within_strictly(here, building.position, reach)
            }
        };
        near && self.hostile(r, enemy)
    }

    /// Stops an organization that's just engaged where it stands, in its combat
    /// formation facing `enemy`, to carry on where it was going afterwards.
    fn hold(&mut self, r: usize, enemy: Piece) {
        let here = self.standing_point(r);
        let there = self.middle(enemy);
        let organization = &mut self.organizations[r];
        // A pursuit takes up its enemy afresh instead.
        if !matches!(organization.order, Order::Pursue(_)) {
            // A move it's yet to plan is the one it carries on with.
            let sent = (organization.task.pending)
                .map_or((organization.position, organization.facing), |p| {
                    (p.to, p.facing)
                });
            organization.task.resume = Some(sent);
        }
        let facing = heading(here, there);
        let facing = facing.unwrap_or(organization.facing);
        // It stops at once, not at its next look as for a new order.
        self.drop_route(r);
        self.send_now(r, here, facing);
    }

    /// Gives the unit at `u`, which has just picked a target while not
    /// fighting one, a moment of its own, up to its
    /// [`engage_reaction`](crate::Rules::engage_reaction), before it
    /// decides what to do about it, standing meanwhile. Returns whether
    /// it waits at all.
    pub(crate) fn react(&mut self, u: usize) -> bool {
        let longest = self.rules.engage_reaction;
        if longest <= 0.0 {
            return false;
        }
        let pause = self.chance() * longest;
        if pause <= 0.0 {
            return false;
        }
        let unit = &mut self.units[u];
        unit.busy = unit.busy.max(self.time + pause);
        if unit.closing.take().is_some() {
            unit.halt();
        }
        true
    }

    /// Sends an organization that's no longer engaged on its way again, in the
    /// formation it was put in, or after the enemy it's pursuing.
    fn disengage(&mut self, r: usize) {
        if let Order::Pursue(enemy) = self.organizations[r].order {
            // A guard goes back at its intruder in formation, never chasing.
            let guard = self.organizations[r].task.guard.is_some();
            match enemy {
                Piece::Organization(e) if !guard && self.slipped(r, e) => self.break_off(r, e),
                _ => _ = self.chase(r, enemy, true),
            }
            return;
        }
        // A guard picks an intruder or its post afresh.
        if let Some(guard) = &mut self.organizations[r].task.guard {
            (guard.step, guard.unreachable) = (Step::Unsent, None);
            self.organizations[r].task.resume = None;
            return;
        }
        match self.organizations[r].task.resume.take() {
            Some((target, facing)) => self.send(r, target, facing),
            None if self.organizations[r].mind == crate::Mind::Exhausted => self.rest_exhausted(r),
            None => self.take_places(r),
        }
    }
}

#[cfg(test)]
mod tests {

    use super::came_in;
    use crate::testing::*;

    use tgdata::Id;
    use tgmap::{Domain, Pathing, Tile};

    use crate::{Command, Order, Piece, Refused, State, TICK, Target, Unit, distance};

    #[test]
    fn regiments_standing_in_a_fight_stay_where_they_stand() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 1.0)]), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[1].formations[0].aggressive = false;
        w.units[1].position = [10.0, 30.0];
        put_organization(&mut w, 1, [10.0, 30.0]);
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        run(&mut w, 3.0);
        // Its man goes after the enemy 20 off, its own position staying.
        assert!(w.units[0].position[1] > 15.0, "{:?}", w.units[0].position);
        assert!(near(w.organizations[0].banner.at, [10.0, 10.0]));
    }

    #[test]
    fn moving_organizations_stop_to_fight_what_fires_on_them_then_carry_on() {
        let mut w = skirmish();
        w.organizations[0].formations[0].aggressive = true;
        move_to(&mut w, 1, 0, [10.0, 50.0]);
        // Engaged by the enemy within its control range, which comes on to
        // fire.
        run(&mut w, 4.5);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        assert_eq!(w.organizations[0].current_formation(), 1);
        assert!(w.units[0].health < 100.0);
        let stopped = w.units[0].position;
        assert!(stopped[1] < 20.0, "{stopped:?}");
        run(&mut w, 2.5);
        assert!(!w.units[1].alive());
        assert!(w.organizations[0].engaged.is_empty());
        assert_eq!(w.organizations[0].current_formation(), 0);
        run(&mut w, 25.0);
        assert!(near(w.units[0].position, [10.0, 50.0]));
    }

    #[test]
    fn organizations_told_to_move_mid_fight_leave_it_and_show_as_moving() {
        let mut w = skirmish();
        // Unarmed, so it never draws it back in.
        w.units[1].fighter = Some(soldier(Vec::new()));
        w.units[1].position = [10.0, 20.0];
        put_organization(&mut w, 1, [10.0, 20.0]);
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        run(&mut w, 1.0);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        let stood = w.units[0].position;
        move_to(&mut w, 1, 0, [30.0, 10.0]);
        assert!(w.organizations[0].engaged.is_empty());
        run(&mut w, 0.5);
        assert!(w.organizations[0].engaged.is_empty());
        assert_eq!(w.activity(0), "mind_moving");
        assert!(w.on_the_move(0));
        assert!(w.units[0].moving());
        assert!(w.units[0].position[0] > stood[0]);
    }

    /// [`skirmish`], its regiment aggressive and engaged with the enemy,
    /// unarmed so it never fires to draw it in, standing 10 off.
    fn left_fight() -> crate::World {
        let mut w = skirmish();
        w.organizations[0].formations[0].aggressive = true;
        w.units[1].fighter = Some(soldier(Vec::new()));
        w.units[1].position = [10.0, 20.0];
        put_organization(&mut w, 1, [10.0, 20.0]);
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        run(&mut w, 0.5);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        // Unharmed, so it's still there to come in again.
        w.units[1].fighter_mut().health = 1e6;
        w.units[1].health = 1e6;
        w
    }

    #[test]
    fn an_enemy_standing_where_it_was_doesnt_draw_back_an_aggressive_move() {
        let mut w = left_fight();
        // Moved along with it in its control zone all the way.
        move_to(&mut w, 1, 0, [20.0, 10.0]);
        assert!(w.organizations[0].engaged.is_empty());
        run(&mut w, 8.0);
        assert!(w.organizations[0].engaged.is_empty());
        assert!(near(w.units[0].position, [20.0, 10.0]));
    }

    #[test]
    fn an_enemy_stepping_inside_the_zone_draws_back_an_aggressive_move() {
        let mut w = left_fight();
        move_to(&mut w, 1, 0, [20.0, 10.0]);
        run(&mut w, 0.5);
        assert!(w.organizations[0].engaged.is_empty());
        // Onto the next tile over, inside the zone still.
        w.units[1].position = [12.5, 20.0];
        run(&mut w, 0.1);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        // Once that fight's over the move goes on.
        w.units[1].health = 1.0;
        run(&mut w, 8.0);
        assert!(!w.units[1].alive());
        assert!(near(w.units[0].position, [20.0, 10.0]));
    }

    #[test]
    fn a_zone_coming_to_cover_an_enemy_draws_back_an_aggressive_move() {
        let mut w = left_fight();
        w.units[1].position = [10.0, 26.0];
        put_organization(&mut w, 1, [10.0, 26.0]);
        // Off out of reach of it, then back.
        move_to(&mut w, 1, 0, [10.0, 0.5]);
        run(&mut w, 6.0);
        assert!(w.organizations[0].engaged.is_empty());
        move_to(&mut w, 1, 0, [10.0, 12.0]);
        run_until(&mut w, 8.0, |w| !w.organizations[0].engaged.is_empty());
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
    }

    #[test]
    fn a_column_moved_out_of_a_fight_is_drawn_back_by_hits_only_once_it_stops() {
        let mut w = left_fight();
        w.organizations[0].formations[0].aggressive = false;
        move_to(&mut w, 1, 0, [20.0, 10.0]);
        run(&mut w, 0.5);
        w.units[1].position = [12.5, 20.0];
        run(&mut w, 0.5);
        assert!(w.organizations[0].engaged.is_empty());
        // Armed, the enemy fires on it as it goes.
        w.units[1].fighter_mut().weapons = vec![rifle(30.0, 1.0)];
        engage(&mut w, 1, vec![Piece::Organization(0)]);
        let health = w.units[0].health;
        run_until(&mut w, 3.0, |w| w.units[0].health < health);
        assert!(w.units[0].health < health && w.regiment_moving(0));
        assert!(w.organizations[0].engaged.is_empty());
        run_until(&mut w, 10.0, |w| !w.organizations[0].engaged.is_empty());
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        assert!(near(w.organizations[0].position, [20.0, 10.0]));
    }

    #[test]
    fn only_a_passive_regiment_walking_or_unpacking_ignores_hits() {
        let enemy = Piece::Organization(1);
        let hit = [(0, Target::Unit(1))];
        let answers = |w: &mut crate::World| w.meetings(&hit).contains(&(0, enemy));
        let mut w = skirmish();
        // Out of its control zone, so only the hit can bring it in.
        shift(&mut w, 1, [10.0, 38.0]);
        w.tick();
        assert!(!w.aggressive(0) && answers(&mut w));
        // Building or repairing on the spot, it still does.
        w.organizations[0].task.mending = Some(Piece::Organization(0));
        assert!(!w.aggressive(0) && answers(&mut w));
        w.organizations[0].task.mending = None;
        // From the order on, planned or not.
        move_to(&mut w, 1, 0, [30.0, 10.0]);
        assert!(!answers(&mut w));
        w.plan_pending();
        run(&mut w, 0.5);
        assert!(w.regiment_moving(0) && !answers(&mut w));
        w.organizations[0].formations[0].aggressive = true;
        assert!(answers(&mut w));
        w.organizations[0].formations[0].aggressive = false;
        run_until(&mut w, 20.0, |w| !w.underway(0) && !w.regiment_moving(0));
        assert!(answers(&mut w));
        w.organizations[0].task.unpack_again = Some(1);
        assert!(!answers(&mut w));
        w.organizations[0].formations[0].aggressive = true;
        assert!(answers(&mut w));
    }

    #[test]
    fn an_attack_given_mid_fight_leaves_it_and_is_drawn_back_as_aggressive() {
        let mut w = left_fight();
        // Not aggressive in itself: the attack makes it so.
        w.organizations[0].formations[1].aggressive = false;
        let attack = Command::Attack {
            organization: 0,
            to: [20.0, 10.0],
        };
        w.apply(1, attack).unwrap();
        assert!(w.organizations[0].engaged.is_empty());
        run_until(&mut w, 1.5, |w| w.units[0].moving());
        assert!(w.organizations[0].engaged.is_empty());
        assert!(w.units[0].moving());
        w.units[1].position = [12.5, 20.0];
        run(&mut w, 0.1);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        w.units[1].health = 1.0;
        run(&mut w, 8.0);
        assert!(near(w.units[0].position, [20.0, 10.0]));
    }

    #[test]
    fn a_stop_given_mid_fight_leaves_it_till_the_enemy_moves() {
        let mut w = left_fight();
        w.apply(1, Command::Stop { organization: 0 }).unwrap();
        assert!(w.organizations[0].engaged.is_empty());
        run(&mut w, 2.0);
        assert!(w.organizations[0].engaged.is_empty());
        w.units[1].position = [12.5, 20.0];
        run(&mut w, 0.1);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
    }

    #[test]
    fn an_attack_on_another_enemy_given_mid_fight_leaves_the_first_behind() {
        let mut w = battle(
            &[1, 2, 2],
            vec![
                soldier(vec![rifle(12.0, 50.0)]),
                soldier(Vec::new()),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        w.units[1].health = 1e6;
        w.units[1].fighter_mut().health = 1e6;
        // Off to the side, out of its control range.
        w.units[2].position = [30.0, 10.0];
        put_organization(&mut w, 2, [30.0, 10.0]);
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        run(&mut w, 0.5);
        let attack = Command::Pursue {
            organization: 0,
            enemy: Piece::Organization(2),
            unit: None,
        };
        w.apply(1, attack).unwrap();
        assert!(w.organizations[0].engaged.is_empty());
        run_until(&mut w, 5.0, |w| !w.organizations[0].engaged.is_empty());
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(2)]);
    }

    #[test]
    fn an_attack_on_the_enemy_it_was_fighting_engages_it_again() {
        let mut w = left_fight();
        let attack = Command::Pursue {
            organization: 0,
            enemy: Piece::Organization(1),
            unit: None,
        };
        w.apply(1, attack).unwrap();
        assert!(w.organizations[0].engaged.is_empty());
        run(&mut w, 0.1);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
    }

    #[test]
    fn a_bombard_order_given_mid_fight_leaves_it() {
        let mut w = left_fight();
        let fighter = w.units[0].fighter_mut();
        fighter.weapons.push(mortar(30.0));
        let bombard = Command::Bombard {
            organization: 0,
            target: crate::Shelled::Place([20.0, 10.0]),
        };
        w.apply(1, bombard).unwrap();
        assert!(w.organizations[0].engaged.is_empty());
        run(&mut w, 2.0);
        assert!(w.organizations[0].task.bombard.is_some());
        assert!(w.organizations[0].engaged.is_empty());
        // Bombarding, it's drawn back as an aggressive regiment is.
        w.units[1].position = [12.5, 20.0];
        run(&mut w, 0.1);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
    }

    #[test]
    fn aggressive_organizations_engage_enemies_they_run_into() {
        let mut w = skirmish();
        // The enemy's stood in its zone all along, so only running into it
        // starts a fight.
        shift(&mut w, 1, [10.0, 24.0]);
        w.organizations[0].formations[0].aggressive = false;
        w.tick();
        w.organizations[0].formations[0].aggressive = true;
        // Unarmed, so it doesn't fire on them first.
        w.units[1].fighter = Some(soldier(Vec::new()));
        w.units[0].fighter = Some(soldier(vec![rifle(2.0, 50.0)]));
        // Each takes up ground for the other to run into.
        for unit in &mut w.units[..2] {
            unit.shape = Some(tgdata::Shape::Circle { radius: 0.5 });
        }
        move_to(&mut w, 1, 0, [10.0, 50.0]);
        w.plan_pending();
        run_until(&mut w, 9.5, |w| !w.organizations[0].engaged.is_empty());
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        // It closes to its rifle's reach and stops there.
        run_until(&mut w, 1.0, |w| !w.units[0].moving());
        assert!(!w.units[0].moving());
        // Seen in its way as it looked at its move, short of touching.
        assert!(distance(w.units[0].position, w.units[1].position) <= 5.0);
        run(&mut w, 20.0);
        assert!(!w.units[1].alive());
        assert!(near(w.units[0].position, [10.0, 50.0]));
    }

    #[test]
    fn moving_organizations_engage_buildings_that_fire_on_them() {
        let mut pillbox = building(20, 2, [21.0, 24.0]);
        pillbox.fighter.destructible = true;
        pillbox.fighter.weapons = vec![rifle(12.0, 10.0)];
        let mut w = siege(&[pillbox]);
        w.units[0].fighter = Some(soldier(vec![rifle(12.0, 50.0)]));
        move_to(&mut w, 1, 0, [10.0, 50.0]);
        w.plan_pending();
        // Each in the other's range, edge to edge, from y 12.1, after 1s.
        run(&mut w, 2.0);
        assert_eq!(w.organizations[0].engaged, [Piece::Building(0)]);
        assert!(!w.units[0].moving());
        run(&mut w, 2.0);
        assert!(matches!(w.buildings[0].state, State::Destroyed(_)));
        assert!(w.organizations[0].engaged.is_empty());
        run(&mut w, 20.0);
        // Within the reach that counts as there, by its way round the pillbox.
        assert!(distance(w.units[0].position, [10.0, 50.0]) < 0.01);
    }

    #[test]
    fn attacking_organizations_engage_what_comes_within_control_range_then_carry_on() {
        let mut w = skirmish();
        // Unarmed, so it never fires on them to draw them in.
        w.units[1].fighter = Some(soldier(Vec::new()));
        w.apply(
            1,
            Command::Attack {
                organization: 0,
                to: [10.0, 50.0],
            },
        )
        .unwrap();
        assert_eq!(w.organizations[0].current_formation(), 1);
        // In the tiles its control range of 18 takes in once its own
        // position, trailing its man, is at 14, after 3s; its rifle reaches
        // from 18.
        run(&mut w, 2.5);
        assert!(w.organizations[0].engaged.is_empty());
        run(&mut w, 1.0);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        assert!(w.organizations[0].position[1] < 16.5);
        assert!(w.underway(0));
        run(&mut w, 6.0);
        assert!(!w.units[1].alive());
        run(&mut w, 25.0);
        assert!(near(w.organizations[0].position, [10.0, 50.0]));
        assert!(!w.underway(0));
        assert_eq!(w.organizations[0].order, Order::Move);
        assert_eq!(w.organizations[0].current_formation(), 0);
    }

    #[test]
    fn what_dies_as_it_fires_is_not_engaged() {
        let mut w = battle(
            &[1, 2],
            vec![
                soldier(vec![rifle(12.0, 500.0)]),
                soldier(vec![rifle(12.0, 10.0)]),
            ],
            at_war(),
        );
        w.organizations[1].formations[0].aggressive = false;
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        engage(&mut w, 1, vec![Piece::Organization(0)]);
        // Each fires on the other the same tick; one shot kills.
        w.tick();
        assert!(!w.units[1].alive() && w.units[0].health == 90.0);
        assert!(w.organizations[0].engaged.is_empty());
    }

    #[test]
    fn organizations_engage_only_what_they_can_fire_on() {
        let mut w = skirmish();
        // Stood in its place, so it fires without first walking to one.
        w.units[1].position = [10.0, 16.0];
        put_organization(&mut w, 1, [10.0, 16.0]);
        // Its rifle can't hurt tanks, so neither being fired on by one nor
        // its coming near starts anything.
        w.units[1].fighter_mut().flags = vec![Id::from("tank")];
        w.organizations[0].formations[0].aggressive = true;
        run(&mut w, 3.0);
        assert!(w.units[0].health < 100.0);
        assert!(w.organizations[0].engaged.is_empty());
    }

    #[test]
    fn organizations_engage_only_what_their_units_can_bear_on() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 10.0)]), soldier(Vec::new())],
            at_war(),
        );
        // Too near for its rifle...
        fn gun(w: &mut crate::World) -> &mut tgdata::Weapon {
            &mut w.units[0].fighter_mut().weapons[0]
        }
        gun(&mut w).min_range = 12.0;
        run(&mut w, 1.0);
        assert!(w.organizations[0].engaged.is_empty());
        // ...or behind its turret's arc, facing back.
        gun(&mut w).min_range = 0.0;
        gun(&mut w).aimed_by = Some(0);
        w.units[0].fighter_mut().turrets = vec![tgdata::Turret {
            turn_rate: 1.0,
            sweep: 90f32.to_radians(),
            start: std::f32::consts::PI,
            reset: None,
            offset: [0.0; 2],
            node: None,
        }];
        run(&mut w, 1.0);
        assert!(w.organizations[0].engaged.is_empty());
        // Turned to it, it's taken on once it comes onto another tile.
        w.units[0].fighter_mut().turrets[0].start = 0.0;
        run(&mut w, 1.0);
        assert!(w.organizations[0].engaged.is_empty());
        let at = w.units[1].position;
        shift(&mut w, 1, [at[0] + 2.0, at[1]]);
        w.tick();
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
    }

    #[test]
    fn passive_organizations_only_answer_fire() {
        let mut w = skirmish();
        w.units[1].position = [10.0, 26.0];
        // The enemy's within its control range but out of its own reach,
        // and passive too.
        w.units[1].fighter = Some(soldier(vec![rifle(12.0, 10.0)]));
        w.organizations[1].formations[0].aggressive = false;
        w.units[0].fighter = Some(soldier(vec![rifle(12.0, 50.0)]));
        run(&mut w, 3.0);
        assert!(w.organizations[0].engaged.is_empty());
        // Turned aggressive, it takes on only what comes into its zone,
        // not what stood there all along.
        w.organizations[0].formations[0].aggressive = true;
        run(&mut w, 1.0);
        assert!(w.organizations[0].engaged.is_empty());
        shift(&mut w, 1, [12.0, 26.0]);
        w.tick();
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
    }

    #[test]
    fn attacking_organizations_leave_friends_alone() {
        let mut w = skirmish();
        w.organizations[1].owner = 1;
        w.apply(
            1,
            Command::Attack {
                organization: 0,
                to: [10.0, 50.0],
            },
        )
        .unwrap();
        run(&mut w, 6.0);
        assert!(w.organizations[0].engaged.is_empty());
        assert!(w.units[1].alive());
    }

    #[test]
    fn pursuing_organizations_engage_their_enemy_once_within_control_range() {
        let mut w = skirmish();
        w.units[1].fighter = Some(soldier(Vec::new()));
        order(&mut w, 1, pursue(0, 1));
        assert_eq!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(1))
        );
        assert_eq!(w.organizations[0].current_formation(), 1);
        // Away to 38 by 4s; in the tiles its control range of 18 takes in
        // round its own position, which trails its man, after 6.5s.
        move_to(&mut w, 2, 1, [10.0, 38.0]);
        w.plan_pending();
        run(&mut w, 5.5);
        assert!(w.organizations[0].engaged.is_empty());
        assert!(w.units[0].moving());
        run(&mut w, 1.5);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        assert!(w.organizations[0].position[1] < 24.0);
        run(&mut w, 6.0);
        assert!(!w.units[1].alive());
        assert_eq!(w.organizations[0].order, Order::Move);
        // It forms up again where it engaged, and goes no further.
        let stopped = w.organizations[0].position;
        run(&mut w, 5.0);
        assert!(near(w.organizations[0].position, stopped));
        assert!(!w.underway(0));
    }

    #[test]
    fn pursuing_organizations_chase_their_enemy_out_of_their_control_zone() {
        let mut w = skirmish();
        let mut tough = soldier(Vec::new());
        tough.health = 1e6;
        w.units[1].fighter = Some(tough);
        w.units[1].health = 1e6;
        w.apply(1, pursue(0, 1)).unwrap();
        run(&mut w, 8.0);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        assert!(!w.organizations[0].chasing());
        // Faster, it pulls back past the control range of 18 but stays
        // within the operational range of 34...
        w.units[1].speed_max *= 3.0;
        let away = Command::Move {
            organization: 1,
            to: [10.0, 80.0],
            facing: None,
        };
        w.apply(2, away).unwrap();
        let mut chased = false;
        for _ in 0..(6.0 / crate::TICK) as usize {
            w.tick();
            if w.organizations[0].chasing() {
                chased = true;
                break;
            }
        }
        // ...so the regiment breaks off and runs after it, out of formation
        // and holding fire.
        assert!(chased);
        let gap = distance(w.centre(0), w.centre(1));
        assert!(gap > 18.0 * 0.6 && gap < 34.0, "{gap}");
        assert!(w.organizations[0].engaged.is_empty());
        assert!(w.organizations[0].broken());
        assert_eq!(w.state(0), Some(tgdata::CHASING));
        assert_eq!(w.units[0].target, None);
        assert_eq!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(1))
        );
        assert!(w.units[0].moving());
        // Once it's caught up the chase is over and the fight back on.
        run(&mut w, 40.0);
        assert!(!w.organizations[0].chasing());
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
    }

    #[test]
    fn a_chase_ends_where_the_enemy_gets_out_of_reach_and_the_attack_goes_on() {
        let mut w = skirmish();
        let mut tough = soldier(Vec::new());
        tough.health = 1e6;
        w.units[1].fighter = Some(tough);
        w.units[1].health = 1e6;
        w.organizations[0].task.chased = Some(1);
        // Only a pursuit of the enemy it broke off for is a chase.
        assert!(!w.organizations[0].chasing());
        w.organizations[0].order = Order::Pursue(Piece::Organization(1));
        assert!(w.organizations[0].chasing());
        w.units[1].position = [10.0, 60.0];
        put_organization(&mut w, 1, [10.0, 60.0]);
        // On its beat, with the enemy beyond its operational range.
        run(&mut w, 1.0);
        assert!(!w.organizations[0].chasing());
        assert!(!w.organizations[0].broken());
        assert_eq!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(1))
        );
        assert!(w.underway(0));
    }

    #[test]
    fn an_enemy_standing_out_of_the_control_zone_isnt_chased() {
        let mut w = skirmish();
        w.units[1].fighter = Some(soldier(Vec::new()));
        w.organizations[0].order = Order::Pursue(Piece::Organization(1));
        w.organizations[0].engaged = vec![Piece::Organization(1)];
        // Past the control range of 18, within the operational range of
        // 34, standing.
        w.units[1].position = [10.0, 40.0];
        put_organization(&mut w, 1, [10.0, 40.0]);
        assert_eq!(w.activity(1), "mind_resting");
        run(&mut w, 1.0);
        assert!(!w.organizations[0].chasing());
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
    }

    #[test]
    fn a_chase_ends_where_the_enemy_stops_and_the_attack_goes_on() {
        let mut w = skirmish();
        w.units[1].fighter = Some(soldier(Vec::new()));
        w.organizations[0].task.chased = Some(1);
        w.organizations[0].order = Order::Pursue(Piece::Organization(1));
        w.units[1].position = [10.0, 40.0];
        put_organization(&mut w, 1, [10.0, 40.0]);
        run(&mut w, 1.0);
        assert!(!w.organizations[0].chasing());
        assert!(!w.organizations[0].broken());
        assert_eq!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(1))
        );
        assert!(w.underway(0));
    }

    #[test]
    fn a_new_order_ends_a_chase_for_good() {
        let mut w = skirmish();
        w.organizations[0].task.chased = Some(1);
        w.organizations[0].order = Order::Pursue(Piece::Organization(1));
        w.apply(
            1,
            Command::Move {
                organization: 0,
                to: [10.0, 5.0],
                facing: None,
            },
        )
        .unwrap();
        let attack = Command::Pursue {
            organization: 0,
            enemy: Piece::Organization(1),
            unit: None,
        };
        w.apply(1, attack).unwrap();
        assert!(!w.organizations[0].chasing());
    }

    #[test]
    fn a_chase_ends_where_the_enemy_comes_back_into_the_control_zone() {
        let mut w = skirmish();
        w.units[1].fighter = Some(soldier(Vec::new()));
        w.organizations[0].task.chased = Some(1);
        w.organizations[0].order = Order::Pursue(Piece::Organization(1));
        w.units[1].position = [10.0, 20.0];
        run(&mut w, 1.0);
        assert!(!w.organizations[0].chasing());
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
    }

    /// Player 1's rifleman at 10,10, with a control range of 10, chasing
    /// player 2's unarmed, tough man as he walks slowly off from 10,30,
    /// and player 2's tough man at `other`, `armed` with a rifle that
    /// reaches 25 and does no harm to speak of.
    fn chase_with_another_enemy(other: [f32; 2], armed: bool) -> crate::World {
        let tough = |weapons| {
            let mut fighter = soldier(weapons);
            fighter.health = 1e6;
            fighter
        };
        let other_weapons = match armed {
            true => vec![rifle(25.0, 1e-3)],
            false => Vec::new(),
        };
        let mut w = battle(
            &[1, 2, 2],
            vec![
                soldier(vec![rifle(12.0, 1.0)]),
                tough(Vec::new()),
                tough(other_weapons),
            ],
            at_war(),
        );
        for u in [1, 2] {
            w.units[u].health = 1e6;
        }
        w.organizations[0].control_range = 10.0;
        w.units[1].position = [10.0, 30.0];
        put_organization(&mut w, 1, [10.0, 30.0]);
        w.units[2].position = other;
        put_organization(&mut w, 2, other);
        w.units[1].speed_max = 0.5;
        move_to(&mut w, 2, 1, [10.0, 70.0]);
        w.organizations[0].order = Order::Pursue(Piece::Organization(1));
        w.organizations[0].task.chased = Some(1);
        w
    }

    #[test]
    fn a_fight_that_ends_a_chase_holds_it_until_the_fight_is_over() {
        // The other enemy fires on it from outside its control zone,
        // drawing it in.
        let mut w = chase_with_another_enemy([26.0, 10.0], true);
        run_until(&mut w, 2.0, |w| !w.organizations[0].engaged.is_empty());
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(2)]);
        // What it chased is still on the move out of its zone and in its
        // reach, but it fights on.
        for _ in 0..crate::testing::steps_in(4.0) {
            w.tick();
            assert!(!w.organizations[0].chasing());
        }
        assert!(w.slipped(0, 1));
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(2)]);
        // Once the fight's over, the chase starts again.
        let kill = crate::combat::Hit::strike(crate::Target::Unit(2), 1e7, 1, None);
        w.land(kill);
        run_until(&mut w, 2.0, |w| w.organizations[0].chasing());
    }

    #[test]
    fn an_order_given_mid_fight_lets_a_held_chase_go() {
        let mut w = chase_with_another_enemy([26.0, 10.0], true);
        run_until(&mut w, 2.0, |w| !w.organizations[0].engaged.is_empty());
        assert!(w.organizations[0].task.chase_held);
        w.apply(1, pursue(0, 1)).unwrap();
        assert!(!w.organizations[0].task.chase_held);
    }

    #[test]
    fn a_fight_that_ends_a_chase_lets_it_start_again_over_what_it_chased() {
        let mut w = chase_with_another_enemy([60.0, 60.0], false);
        w.organizations[0].task.chased = None;
        w.organizations[0].task.chase_held = true;
        // What it chased is the target it hands out.
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        run_until(&mut w, 2.0, |w| w.organizations[0].chasing());
    }

    #[test]
    fn pursuing_organizations_engage_what_they_cant_fire_on_once_near_enough() {
        let mut w = skirmish();
        w.units[1].fighter = Some(soldier(Vec::new()));
        // Its rifle can't bear on it this near, so it never draws it in.
        w.units[0].fighter_mut().weapons[0].min_range = 25.0;
        w.apply(1, pursue(0, 1)).unwrap();
        // Within 0.6 of its control range of 18, by its own position
        // trailing its man, from 19.4 after 5.4s, with him at 20.6.
        run(&mut w, 5.0);
        assert!(w.organizations[0].engaged.is_empty());
        run(&mut w, 0.5);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        assert!((20.0..21.0).contains(&w.units[0].position[1]));
    }

    #[test]
    fn organizations_attack_buildings_measured_to_their_centre() {
        let mut w = siege(&[building(20, 2, [10.0, 30.0])]);
        // Its rifle can't bear on it this near, so it never draws it in.
        w.units[0].fighter_mut().weapons[0].min_range = 25.0;
        let attack = Command::Pursue {
            organization: 0,
            enemy: Piece::Building(0),
            unit: None,
        };
        w.apply(1, attack).unwrap();
        assert_eq!(w.organizations[0].order, Order::Pursue(Piece::Building(0)));
        assert_eq!(w.activity(0), "mind_attacking");
        // Within 0.6 of its control range of 18 of the centre, by its own
        // position, from 19.4.
        run(&mut w, 5.0);
        assert!(w.organizations[0].engaged.is_empty());
        run(&mut w, 0.5);
        assert_eq!(w.organizations[0].engaged, [Piece::Building(0)]);
        assert!((20.0..21.0).contains(&w.units[0].position[1]));
        // Gone, the attack's over.
        w.buildings[0].state = State::Destroyed(w.time);
        run(&mut w, 1.0);
        assert_eq!(w.organizations[0].order, Order::Move);
    }

    #[test]
    fn organizations_close_in_on_a_citys_buildings_but_never_fire_on_them() {
        // Destructible, as the campaigns' oil refinery is.
        let mut centre = building(20, 2, [10.0, 30.0]);
        centre.zone = Some(20.0);
        centre.members = vec![21];
        let house = building(21, 2, [18.0, 30.0]);
        for b in 0..2 {
            let mut w = siege(&[centre.clone(), house.clone()]);
            w.organizations[0].formations[0].aggressive = true;
            let attack = Command::Pursue {
                organization: 0,
                enemy: Piece::Building(b),
                unit: None,
            };
            w.apply(1, attack).unwrap();
            assert_eq!(w.organizations[0].order, Order::Pursue(Piece::Building(b)));
            let from = w.units[0].position;
            run(&mut w, 20.0);
            assert!(distance(w.units[0].position, from) > 5.0);
            assert!(w.organizations[0].engaged.is_empty());
            assert!(w.buildings.iter().all(|b| b.health == 100.0));
        }
    }

    #[test]
    fn organizations_engage_what_cant_be_taken_only_as_ordered() {
        let mut block = building(20, 2, [10.0, 30.0]);
        block.fighter.destructible = false;
        let mut w = siege(&[block]);
        assert!(!w.can_engage(0, Piece::Building(0)));
        w.organizations[0].order = Order::Pursue(Piece::Building(0));
        assert!(w.can_engage(0, Piece::Building(0)));
    }

    #[test]
    fn a_move_onto_an_enemy_is_an_attack_approached_as_a_move() {
        let mut w = skirmish();
        w.units[1].fighter = Some(soldier(Vec::new()));
        let onto = |piece| Command::MoveOnto {
            organization: 0,
            piece,
        };
        w.apply(1, onto(Piece::Organization(1))).unwrap();
        assert_eq!(
            w.organizations[0].order,
            Order::Pursue(Piece::Organization(1))
        );
        // In the formation it was put in, as unaggressive as that is.
        assert_eq!(w.organizations[0].current_formation(), 0);
        assert!(!w.aggressive(0));
        assert_eq!(w.activity(0), "mind_moving");
        run(&mut w, 6.0);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        // An enemy building too; with nothing to fire, it's only a move.
        let mut w = siege(&[building(20, 2, [10.0, 30.0])]);
        w.apply(1, onto(Piece::Building(0))).unwrap();
        assert_eq!(w.organizations[0].order, Order::Pursue(Piece::Building(0)));
        w.units[0].fighter = Some(soldier(Vec::new()));
        w.apply(1, onto(Piece::Building(0))).unwrap();
        assert_eq!(w.organizations[0].order, Order::Move);
        assert_eq!(w.organizations[0].task.follow, Some(Piece::Building(0)));
    }

    #[test]
    fn a_chase_from_a_move_onto_an_enemy_is_aggressive() {
        let mut w = skirmish();
        w.units[1].fighter = Some(soldier(Vec::new()));
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(1, onto).unwrap();
        assert!(!w.aggressive(0));
        w.organizations[0].task.chased = Some(1);
        assert!(w.organizations[0].chasing());
        assert!(w.aggressive(0));
    }

    #[test]
    fn engaged_members_close_in_on_what_they_cant_reach() {
        let mut w = skirmish();
        w.units[1].fighter = Some(soldier(Vec::new()));
        w.units[0].fighter = Some(soldier(vec![rifle(4.0, 50.0)]));
        w.apply(1, pursue(0, 1)).unwrap();
        // Engaged from 19.2, after 4.6s, then closing in alone to 26.
        run(&mut w, 5.5);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        assert!(w.units[0].moving());
        assert!(w.organizations[0].position[1] < 21.0);
        run(&mut w, 4.0);
        assert!(distance(w.units[0].position, w.units[1].position) <= 4.0);
        assert!(w.units[1].health < 100.0);
        assert!(w.organizations[0].position[1] < 21.0);
    }

    /// [`skirmish`] with a wall right across the map between the two, the
    /// first as near the other as it can get and closing in on it; and
    /// the map as it was without the wall.
    fn walled_off() -> (crate::World, tgmap::Pathing) {
        let mut w = skirmish();
        let open = w.pathing.clone();
        for x in 0..w.pathing.side as i32 {
            w.pathing.set_blocked(tgmap::Tile::new(x, 10));
        }
        w.units[0].position = [11.0, 19.0];
        w.units[0].target = Some(Target::Unit(1));
        w.units[0].closing = Some(4.0);
        (w, open)
    }

    #[test]
    fn a_unit_with_no_way_to_its_target_remembers_it_and_stops() {
        // `combat#unreachable-targets`
        let (mut w, _) = walled_off();
        w.close_in();
        assert!(w.units[0].course.path.is_empty());
        assert!(w.out_of_reach(0, Target::Unit(1)));
        assert_eq!(w.units[0].target, None);
        // Remembered again, its time isn't renewed.
        let since = w.units[0].out_of_reach[0].since;
        w.time += 1.0;
        w.remember_out_of_reach(0, Target::Unit(1));
        assert_eq!(w.units[0].out_of_reach.len(), 1);
        assert_eq!(w.units[0].out_of_reach[0].since, since);
    }

    #[test]
    fn a_thing_out_of_reach_is_forgotten_after_a_while_whoever_moves() {
        // `combat#unreachable-forgotten`
        let (mut w, _) = walled_off();
        w.close_in();
        w.units[0].position[0] += 3.0;
        w.units[1].position[0] += 3.0;
        let kept = w.rules.unreachable_seconds;
        run(&mut w, kept - 0.5);
        assert!(w.out_of_reach(0, Target::Unit(1)));
        run(&mut w, 1.5 + crate::TICK);
        assert!(!w.out_of_reach(0, Target::Unit(1)));
    }

    #[test]
    fn a_thing_out_of_reach_is_forgotten_once_what_blocked_the_way_moves_or_goes() {
        // `combat#unreachable-forgotten`
        let (mut w, _) = walled_off();
        w.units[0].blocked = Some(crate::bumping::Blocker::Unit(1));
        w.remember_out_of_reach(0, Target::Unit(1));
        w.remember_out_of_reach(0, Target::Unit(2));
        assert_eq!(w.units[0].out_of_reach.len(), 2);
        run(&mut w, 1.0 + crate::TICK);
        assert_eq!(w.units[0].out_of_reach.len(), 2);
        w.units[1].position[0] += 1.5;
        run(&mut w, 1.0 + crate::TICK);
        assert!(w.units[0].out_of_reach.is_empty());
    }

    #[test]
    fn a_unit_closing_in_stops_once_its_soft_shape_is_within_reach() {
        let mut w = skirmish();
        let at = w.units[1].position;
        // Its soft shape bigger than the outline ranges run to.
        w.units[1].fighter_mut().soft = tgdata::Shape::Circle { radius: 3.0 };
        w.units[0].target = Some(Target::Unit(1));
        let close = |w: &mut crate::World, apart: f32, range: f32, step: f32| {
            let from = [at[0], at[1] - apart];
            w.units[0].position = from;
            w.units[0].previous = [from[0], from[1] - step];
            (w.units[0].closing, w.units[0].approaching) = (Some(range), None);
            w.units[0].halt();
            w.close_in();
            w.units[0].course.goal.is_none()
        };
        assert!(close(&mut w, 6.9, 4.0, 0.0));
        assert!(!close(&mut w, 7.1, 4.0, 0.0));
        // Not stopped short by a hair of its reach.
        assert!(!close(&mut w, 7.0, 4.0, 0.0));
        // With a reach under the step it's just taken, that step.
        assert!(close(&mut w, 3.4, 0.1, 0.5));
        assert!(!close(&mut w, 3.6, 0.1, 0.5));
    }

    #[test]
    fn a_unit_going_to_a_building_aims_at_the_nearest_point_of_its_outline() {
        // A house from 17 to 23 across and 27 to 33 up, and a shed, far
        // off or up against the house's south side.
        let sent = |shed: [f32; 2], from: [f32; 2]| {
            let mut w = siege(&[building(1, 2, [20.0, 30.0]), building(2, 2, shed)]);
            (w.units[0].position, w.units[0].previous) = (from, from);
            w.units[0].target = Some(Target::Building(0));
            w.units[0].closing = Some(1.0);
            w.close_in();
            w
        };
        let further = |w: &mut crate::World, look: f32| {
            (w.units[0].position, w.units[0].previous) = ([19.0, 20.0], [19.0, 20.0]);
            w.units[0].look = look;
            w.close_in();
            w.units[0].course.path[0]
        };
        // From 10,10 that's its near corner, so its position is his aim.
        let mut w = sent([40.0, 40.0], [10.0, 10.0]);
        assert_eq!(w.units[0].course.path[0], [20.0, 30.0]);
        // Further along, he keeps that aim till he next looks, and then
        // has a point along its side.
        assert_eq!(further(&mut w, 0.5), [20.0, 30.0]);
        assert_eq!(further(&mut w, 0.0), [19.0, 27.0]);
        // The same aim at a look is no new plan.
        w.units[0].course.path.push([19.0, 21.0]);
        w.close_in();
        assert_eq!(w.units[0].course.path.len(), 2);
        // No room on a point counts only once he's on his way: then the
        // house's own position is his aim.
        let mut w = sent([19.0, 25.0], [18.0, 10.0]);
        assert_eq!(w.units[0].course.goal, Some([18.0, 27.0]));
        further(&mut w, 0.0);
        assert_eq!(w.units[0].course.goal, Some([20.0, 30.0]));
    }

    #[test]
    fn a_unit_closing_in_takes_a_new_aim_at_its_looks_by_how_far_it_has_to_go() {
        let mut w = skirmish();
        w.units[0].target = Some(Target::Unit(1));
        w.units[0].closing = Some(4.0);
        w.close_in();
        assert_eq!(w.units[0].course.path[0], [10.0, 30.0]);
        let moved = |w: &mut crate::World, by: f32, look: f32| {
            w.units[1].position = [10.0 + by, 30.0];
            w.units[0].look = look;
            w.close_in();
            w.units[0].course.path[0]
        };
        // Some 20 off, with his range of 4 and their shapes taken from
        // that: 4 aside is no new aim, 7 is one, at his next look.
        assert_eq!(moved(&mut w, 4.0, 0.0), [10.0, 30.0]);
        assert_eq!(moved(&mut w, 7.0, 0.5), [10.0, 30.0]);
        assert_eq!(moved(&mut w, 7.0, 0.0), [17.0, 30.0]);
        // A thing with a rectangle for a soft shape is aimed at by the
        // point of it nearest him along a side, and by its position from
        // off a corner.
        w.units[1].fighter_mut().soft = tgdata::Shape::Rect {
            width: 4.0,
            height: 4.0,
        };
        let from = w.units[0].position;
        let mut aimed = |from: [f32; 2]| {
            w.units[0].halt();
            (w.units[0].position, w.units[0].previous) = (from, from);
            (w.units[0].closing, w.units[0].approaching) = (Some(4.0), None);
            w.close_in();
            w.units[0].course.goal.unwrap()
        };
        assert!(from[0] < 15.0 && from[1] < 28.0, "{from:?}");
        assert_eq!(aimed(from), [17.0, 30.0]);
        assert_eq!(aimed([16.0, from[1]]), [16.0, 28.0]);
    }

    #[test]
    fn a_unit_whose_walk_ends_short_of_reach_stands_till_given_the_work_again() {
        let mut w = skirmish();
        w.units[0].target = Some(Target::Unit(1));
        w.units[0].closing = Some(4.0);
        w.close_in();
        assert!(!w.units[0].course.path.is_empty());
        // Kept off, his walk ends where he is.
        w.units[0].halt();
        w.close_in();
        assert!(w.units[0].closing.is_none() && w.units[0].course.path.is_empty());
        w.close_in();
        assert!(w.units[0].course.path.is_empty());
        // Given it again, he sets off afresh.
        w.units[0].closing = Some(4.0);
        w.close_in();
        assert!(!w.units[0].course.path.is_empty());
    }

    #[test]
    fn pursuing_organizations_held_by_what_fires_on_them_still_take_on_their_enemy() {
        let mut w = battle(
            &[1, 2, 2],
            vec![
                soldier(vec![rifle(12.0, 50.0)]),
                soldier(vec![rifle(12.0, 10.0)]),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        w.units[1].position = [20.0, 10.0];
        w.units[2].position = [10.0, 38.0];
        order(&mut w, 1, pursue(0, 2));
        // Engaged by what fired on it, it goes after its own enemy first,
        // not yet among what it's engaged with, so picked afresh...
        run(&mut w, 1.0);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        assert_eq!(w.units[0].target, Some(Target::Unit(2)));
        assert!(w.units[0].moving());
        // ...within its regiment's operational range of where the regiment
        // stands, however far its man has to go, out of reach of what
        // fires on it...
        run(&mut w, 12.0);
        assert!(w.units[1].alive() && !w.units[2].alive());
        assert!(near(
            w.organizations[0].banner.at,
            [10.0, 10.0 + 2.0 * TICK]
        ));
        // ...and then back at what fired on it.
        run(&mut w, 10.0);
        assert!(!w.units[1].alive());
    }

    #[test]
    fn pursuing_organizations_fire_on_their_enemy_first() {
        let mut w = battle(
            &[1, 2, 2],
            vec![
                soldier(vec![rifle(12.0, 50.0)]),
                soldier(vec![rifle(4.0, 10.0)]),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        // Armed and nearer, but not the one pursued, and short of reaching
        // it, and passive, so no hit of its own draws it away.
        w.units[1].position = [16.0, 10.0];
        w.organizations[1].formations[0].aggressive = false;
        w.units[2].position = [10.0, 20.0];
        w.apply(1, pursue(0, 2)).unwrap();
        run(&mut w, 0.5);
        assert_eq!(w.units[0].target, Some(Target::Unit(2)));
        run(&mut w, 2.0);
        assert!(!w.units[2].alive());
        assert_eq!(w.units[1].health, 100.0);
        run(&mut w, 4.0);
        assert!(!w.units[1].alive());
    }

    #[test]
    fn pursuing_organizations_give_up_on_what_they_cant_reach() {
        let mut w = skirmish();
        w.units[1].fighter = Some(soldier(Vec::new()));
        for x in 0..40 {
            w.pathing.set_blocked(Tile::new(x, 10));
        }
        w.apply(1, pursue(0, 1)).unwrap();
        run(&mut w, 10.0);
        assert!(w.organizations[0].engaged.is_empty());
        assert_eq!(w.organizations[0].order, Order::Move);
        assert!(!w.underway(0));
        assert!(w.units[0].position[1] < 20.0);
    }

    #[test]
    fn organizations_only_pursue_enemies_and_only_when_armed() {
        let mut w = skirmish();
        w.organizations[1].owner = 1;
        assert_eq!(
            w.apply(
                1,
                crate::Command::Pursue {
                    organization: 0,
                    enemy: Piece::Organization(1),
                    unit: None
                }
            ),
            Err(Refused::Unable)
        );
        let mut w = skirmish();
        w.units[0].fighter = Some(soldier(Vec::new()));
        assert_eq!(
            w.apply(
                1,
                crate::Command::Pursue {
                    organization: 0,
                    enemy: Piece::Organization(1),
                    unit: None
                }
            ),
            Err(Refused::Unable)
        );
        assert_eq!(
            w.apply(
                2,
                crate::Command::Pursue {
                    organization: 0,
                    enemy: Piece::Organization(1),
                    unit: None
                }
            ),
            Err(Refused::NotYours)
        );
    }

    #[test]
    fn organizations_attack_only_what_a_weapon_of_theirs_is_for() {
        let mut w = skirmish();
        // Its rifle isn't for tanks, wherever they stand.
        w.units[1].fighter_mut().flags = vec![Id::from("tank")];
        assert_eq!(
            w.apply(
                1,
                crate::Command::Pursue {
                    organization: 0,
                    enemy: Piece::Organization(1),
                    unit: None
                }
            ),
            Err(Refused::Unable)
        );
        // Moved onto, it's only followed.
        let onto = Command::MoveOnto {
            organization: 0,
            piece: Piece::Organization(1),
        };
        w.apply(1, onto).unwrap();
        assert_eq!(w.organizations[0].order, Order::Move);
        assert_eq!(w.organizations[0].task.follow, Some(Piece::Organization(1)));
    }

    #[test]
    fn operational_range_runs_from_the_regiments_own_position() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 1.0)]), soldier(Vec::new())],
            at_war(),
        );
        // Its man has chased out to 10,36 while its own position stays at
        // 2,2; the enemy is 3 from him but 37.9 from that.
        put_organization(&mut w, 0, [2.0, 2.0]);
        w.units[0].position = [10.0, 36.0];
        w.units[1].position = [10.0, 39.0];
        put_organization(&mut w, 1, [10.0, 39.0]);
        assert!(!w.within_range(0, Piece::Organization(1)));
        // The enemy regiment's own position near enough is enough.
        put_organization(&mut w, 1, [10.0, 20.0]);
        assert!(w.within_range(0, Piece::Organization(1)));
    }

    #[test]
    fn only_a_unit_that_can_attack_what_it_runs_into_starts_a_fight() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(2.0, 50.0)]), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[0].control_range = 0.5;
        // The regiment's other man, back at 10,10, could fire on the enemy;
        // the one walking into it has a gun only for vehicles.
        let back = w.units[0].clone();
        w.units.push(back);
        w.organizations[0].units.push(2);
        let gun = &mut w.units[0].fighter_mut().weapons[0];
        gun.targets.required.push(Id::from("vehicle"));
        w.units[0].position = [10.0, 19.0];
        w.units[0].facing = [0.0, 1.0];
        for unit in &mut w.units[..2] {
            unit.shape = Some(tgdata::Shape::Circle { radius: 0.5 });
        }
        w.units[0].take(vec![[10.0, 30.0]], false);
        w.units[0].speed = 2.0;
        let ran_into =
            |w: &mut crate::World| w.meetings(&[]).contains(&(0, Piece::Organization(1)));
        assert!(!ran_into(&mut w));
        w.units[0].fighter_mut().weapons[0].targets.required.pop();
        assert!(ran_into(&mut w));
    }

    #[test]
    fn units_run_into_only_what_their_next_step_is_blocked_by() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(2.0, 50.0)]), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[0].control_range = 0.5;
        for unit in &mut w.units[..2] {
            unit.shape = Some(tgdata::Shape::Circle { radius: 0.5 });
        }
        w.units[0].position = [10.0, 19.0];
        w.units[0].take(vec![[30.0, 19.0]], false);
        w.units[0].speed = 2.0;
        let ran_into =
            |w: &mut crate::World| w.meetings(&[]).contains(&(0, Piece::Organization(1)));
        // Passing alongside, a step clear of it.
        w.units[0].facing = [1.0, 0.0];
        assert!(!ran_into(&mut w));
        w.units[0].facing = [0.0, 1.0];
        assert!(ran_into(&mut w));
        assert_eq!(w.units[0].met, Some(Target::Unit(1)));
        // Not yet under way, it runs into nothing; nor does one standing.
        w.units[0].speed = 0.0;
        assert!(!ran_into(&mut w));
        w.units[0].speed = 2.0;
        w.units[0].halt();
        assert!(!ran_into(&mut w));
    }

    #[test]
    fn units_run_into_enemy_buildings_whose_footprint_blocks_their_step() {
        let mut house = building(20, 2, [10.0, 23.0]);
        house.fighter = soldier(Vec::new());
        let mut w = with_buildings(
            battle(&[1], vec![soldier(vec![rifle(2.0, 50.0)])], at_war()),
            &[house],
        );
        w.organizations[0].control_range = 0.5;
        w.units[0].shape = Some(tgdata::Shape::Circle { radius: 0.5 });
        w.units[0].position = [10.0, 19.0];
        w.units[0].take(vec![[10.0, 30.0]], false);
        (w.units[0].facing, w.units[0].speed) = ([0.0, 1.0], 2.0);
        let ran_into = |w: &mut crate::World| w.meetings(&[]).contains(&(0, Piece::Building(0)));
        // Its edge is at 20, just beyond the step.
        assert!(!ran_into(&mut w));
        w.units[0].position = [10.0, 19.4];
        assert!(ran_into(&mut w));
        assert_eq!(w.units[0].met, Some(Target::Building(0)));
    }

    #[test]
    fn a_citys_building_doesnt_hide_another_run_into_with_it() {
        let mut centre = building(20, 2, [10.0, 23.0]);
        centre.zone = Some(20.0);
        let bunker = building(21, 2, [10.0, 23.0]);
        let mut w = with_buildings(
            battle(&[1], vec![soldier(vec![rifle(2.0, 50.0)])], at_war()),
            &[centre, bunker],
        );
        w.organizations[0].control_range = 0.5;
        w.units[0].shape = Some(tgdata::Shape::Circle { radius: 0.5 });
        w.units[0].position = [10.0, 19.4];
        w.units[0].take(vec![[10.0, 30.0]], false);
        (w.units[0].facing, w.units[0].speed) = ([0.0, 1.0], 2.0);
        assert!(w.meetings(&[]).contains(&(0, Piece::Building(1))));
        assert_eq!(w.units[0].met, Some(Target::Building(1)));
    }

    #[test]
    fn a_fight_takes_on_what_hits_it_from_outside_its_zone() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 10.0)]), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[0].formations[0].aggressive = false;
        // Within its operational range, outside its control zone.
        shift(&mut w, 1, [10.0, 40.0]);
        w.join_fights(vec![(0, Piece::Organization(1))]);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
    }

    #[test]
    fn an_attack_target_coming_into_the_zone_is_engaged_whatever_the_formation() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 10.0)]), soldier(Vec::new())],
            at_war(),
        );
        // Moving onto it in column, not aggressive.
        w.organizations[0].formations[0].aggressive = false;
        let enemy = Piece::Organization(1);
        (w.organizations[0].order, w.organizations[0].task.onto_enemy) =
            (Order::Pursue(enemy), true);
        assert!(!w.aggressive(0));
        shift(&mut w, 1, [10.0, 40.0]);
        assert!(!w.meetings(&[]).contains(&(0, enemy)));
        shift(&mut w, 1, [10.0, 25.0]);
        assert!(w.meetings(&[]).contains(&(0, enemy)));
        // An order naming one of its men doesn't make the regiment count.
        w.organizations[0].task.quarry = Some(1);
        shift(&mut w, 1, [10.0, 27.0]);
        assert!(!w.meetings(&[]).contains(&(0, enemy)));
    }

    #[test]
    fn a_building_comes_in_again_as_the_zone_takes_in_another_of_its_tiles() {
        let had = (vec![Tile::new(3, 3)], 2);
        let more = (vec![Tile::new(3, 3), Tile::new(4, 3)], 2);
        assert!(came_in(None, &had));
        assert!(!came_in(Some(&had), &had));
        assert!(came_in(Some(&had), &more));
        // Losing a tile of it isn't coming in.
        assert!(!came_in(Some(&more), &had));
        assert!(came_in(Some(&had), &(had.0.clone(), 3)));
    }

    #[test]
    fn aggressiveness_is_what_the_data_sets_for_the_state() {
        let mut w = skirmish();
        let mut set = |state: &str, aggressive| {
            let conduct = w.rules.conducts.entry(state.into()).or_default();
            conduct.aggressive = aggressive;
        };
        set("mind_resting", Some(true));
        set("mind_repairing", None);
        assert!(w.aggressive(0));
        w.organizations[1].task.mending = Some(Piece::Organization(0));
        assert!(w.aggressive(1));
        w.organizations[1].formations[0].aggressive = false;
        assert!(!w.aggressive(1));
    }

    #[test]
    fn aggressiveness_follows_what_a_regiment_is_doing() {
        let mut w = skirmish();
        assert!(w.aggressive(1) && !w.aggressive(0));
        // Running, never.
        w.organizations[1].order = Order::Run;
        assert!(!w.aggressive(1));
        // Reforming, always; building or repairing, never.
        w.organizations[0].mind = crate::Mind::Reforming { until: 100.0 };
        assert!(w.aggressive(0));
        w.organizations[1].order = Order::Move;
        w.organizations[1].task.mending = Some(Piece::Organization(0));
        assert!(!w.aggressive(1));
        // Walking to the work is moving, as its formation is.
        move_to(&mut w, 2, 1, [10.0, 38.0]);
        w.plan_pending();
        w.organizations[1].task.mending = Some(Piece::Organization(0));
        assert!(w.underway(1) && w.aggressive(1));
        // Exhausted, it's as resting is.
        w.organizations[0].mind = crate::Mind::Exhausted;
        assert!(!w.aggressive(0));
        w.organizations[0].formations[0].aggressive = true;
        assert!(w.aggressive(0));
        w.organizations[0].formations[0].aggressive = false;
        // Chasing after an enemy it was moved onto, always, its formation
        // whatever it is.
        w.organizations[0].mind = crate::Mind::Steady;
        let r = &mut w.organizations[0];
        (r.order, r.task.onto_enemy, r.task.chased) =
            (Order::Pursue(Piece::Organization(1)), true, Some(1));
        assert!(w.aggressive(0));
    }

    #[test]
    fn running_organizations_break_off_and_ignore_enemies() {
        let mut w = skirmish();
        w.organizations[0].formations[0].aggressive = true;
        // Too slow to keep after it.
        for u in w.organizations[1].units.clone() {
            w.units[u].speed_max = 0.5;
        }
        move_to(&mut w, 1, 0, [10.0, 50.0]);
        run(&mut w, 4.5);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        w.apply(
            1,
            Command::Run {
                organization: 0,
                to: [10.0, 50.0],
                facing: None,
            },
        )
        .unwrap();
        assert_eq!(w.organizations[0].order, Order::Run);
        for _ in 0..crate::testing::steps_in(20.0) {
            w.tick();
            assert!(w.organizations[0].engaged.is_empty());
        }
        assert!(w.units[0].alive() && w.units[1].alive());
        assert!(near(w.units[0].position, [10.0, 50.0]));
        assert_eq!(w.organizations[0].order, Order::Move);
    }

    #[test]
    fn a_run_dragged_out_turns_to_its_facing_once_there() {
        let mut w = skirmish();
        w.organizations[0].formations[0].aggressive = true;
        move_to(&mut w, 1, 0, [10.0, 50.0]);
        run(&mut w, 4.5);
        assert!(!w.organizations[0].engaged.is_empty());
        let facing = [1.0, 0.0];
        let to = [10.0, 50.0];
        let order = Command::Run {
            organization: 0,
            to,
            facing: Some(facing),
        };
        w.apply(1, order).unwrap();
        assert!(near(w.destination(0), to));
        run(&mut w, 30.0);
        let r = &w.organizations[0];
        assert!(
            near(r.position, to) && near(r.facing, facing),
            "{:?}",
            (r.position, r.facing)
        );
    }

    #[test]
    fn a_fight_before_a_move_is_planned_carries_on_with_its_facing() {
        let mut w = skirmish();
        w.send(0, [10.0, 50.0], [1.0, 0.0]);
        assert!(w.organizations[0].task.pending.is_some());
        w.hold(0, Piece::Organization(1));
        assert_eq!(
            w.organizations[0].task.resume,
            Some(([10.0, 50.0], [1.0, 0.0]))
        );
        // And an order that sends it nowhere drops the move it had yet to
        // plan.
        w.organizations[0].task.resume = None;
        w.send(0, [10.0, 50.0], [1.0, 0.0]);
        w.organizations[0].take_order(Order::Move);
        assert!(w.organizations[0].task.pending.is_none());
    }

    #[test]
    fn stopped_organizations_form_up_where_they_are() {
        let mut w = led_from_its_place(Pathing::uniform(20, Domain::Land));
        move_to(&mut w, 7, 0, [10.0, 20.0]);
        w.plan_pending();
        run(&mut w, 1.0);
        order(&mut w, 7, Command::Stop { organization: 0 });
        run(&mut w, 5.0);
        // Under way, it stops round where its members stand on average.
        // Members end within a tenth of their places.
        let at = w.organizations[0].position;
        assert!(distance(at, [10.5, 12.0]) < 0.1, "{at:?}");
        assert!(distance(w.units[0].position, at) < 0.1);
        assert!(distance(w.units[1].position, [at[0] + 1.0, at[1]]) < 0.1);
        assert!(!w.units.iter().any(Unit::moving));
        assert!(
            w.apply(1, crate::Command::Stop { organization: 0 })
                .is_err()
        );
    }

    #[test]
    fn organizations_are_underway_until_they_arrive() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        assert!(!w.underway(0));
        move_to(&mut w, 7, 0, [10.0, 20.0]);
        assert!(w.underway(0));
        assert!(near(w.destination(0), [10.0, 20.0]));
        run(&mut w, 30.0);
        assert!(!w.underway(0));
        move_to(&mut w, 7, 0, [10.0, 5.0]);
        run(&mut w, 0.5);
        w.apply(7, Command::Stop { organization: 0 }).unwrap();
        assert!(!near(w.destination(0), [10.0, 5.0]));
    }

    #[test]
    fn fighting_on_the_way_keeps_the_destination() {
        let mut w = skirmish();
        w.organizations[0].formations[0].aggressive = true;
        move_to(&mut w, 1, 0, [10.0, 50.0]);
        run(&mut w, 4.5);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        assert!(w.underway(0));
        assert!(near(w.destination(0), [10.0, 50.0]));
    }

    #[test]
    fn a_way_leaving_a_unit_short_three_times_running_is_no_way() {
        let mut w = skirmish();
        let goal = [20.0, 0.0];
        w.units[0].position = [0.0, 0.0];
        // 20 off with nothing taken off by shapes, to come within 2.
        let short = |w: &mut crate::World, end: [f32; 2]| w.no_way(0, &[end], goal, 20.0, 2.0);
        assert!(w.no_way(0, &[], goal, 20.0, 2.0));
        assert!(!short(&mut w, [10.0, 0.0]));
        assert!(!short(&mut w, [10.0, 0.0]));
        // Further on than before, it doesn't count.
        assert!(!short(&mut w, [12.0, 0.0]));
        assert!(short(&mut w, [12.0, 0.0]));
        // One that gets it there starts the count again.
        assert!(!short(&mut w, [19.0, 0.0]));
        assert!(!short(&mut w, [10.0, 0.0]));
        // A way is judged by where it ends, its last waypoint first.
        let way = [[19.0, 0.0], [5.0, 0.0]];
        for _ in 0..3 {
            assert!(!w.no_way(0, &way, goal, 20.0, 2.0));
        }
    }

    #[test]
    fn stopped_organizations_stay_put_after_fighting() {
        let mut w = skirmish();
        w.organizations[0].formations[0].aggressive = true;
        move_to(&mut w, 1, 0, [10.0, 50.0]);
        run(&mut w, 4.5);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        w.apply(1, Command::Stop { organization: 0 }).unwrap();
        let held = w.destination(0);
        // It drops the fight, though engaging afresh may start another.
        assert!(w.organizations[0].engaged.is_empty());
        w.destroy(1);
        run(&mut w, 10.0);
        assert!(w.organizations[0].engaged.is_empty());
        assert!(near(w.organizations[0].position, held));
    }

    #[test]
    fn organizations_hand_out_the_highest_tier_as_it_joined_then_the_first() {
        let armed = || soldier(vec![rifle(12.0, 1.0)]);
        let fighters = vec![armed(), armed(), armed(), armed()];
        let mut w = battle(&[1, 2, 2, 2], fighters, at_war());
        for r in &mut w.organizations[1..] {
            r.formations[0].aggressive = false;
        }
        // Armed but not aggressive, both tier 3.
        w.join(0, Piece::Organization(1));
        w.join(0, Piece::Organization(2));
        w.hand_out_target(0, true);
        assert_eq!(w.units[0].handed, Some(Piece::Organization(1)));
        // Aggressive only once it's joined, it's still taken as it was.
        w.organizations[2].formations[0].aggressive = true;
        w.hand_out_target(0, true);
        assert_eq!(w.units[0].handed, Some(Piece::Organization(1)));
        // Aggressive as it joins, tier 5, it comes first.
        w.organizations[3].formations[0].aggressive = true;
        w.join(0, Piece::Organization(3));
        w.hand_out_target(0, true);
        assert_eq!(w.units[0].handed, Some(Piece::Organization(3)));
    }
}
