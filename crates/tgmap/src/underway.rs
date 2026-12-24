//! What a saved game's regiments and units were in the middle of beyond
//! their orders: the routes they were driving, fights, routs, re-forms
//! and exhaustion, read from their minds and written back into them
//! ([saved-games#load-route-kept], [saved-games#load-activities]).
//!
//! [saved-games#load-route-kept]: ../../../docs/spec/saved-games.toml
//! [saved-games#load-activities]: ../../../docs/spec/saved-games.toml

use tgck::map::{ACTIVE, ElementMindRest, Mind, MovePath, OrganizationMindRest, PathPoint, Thing};

/// A route being driven, as its mind keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    /// Where the move it's on is to end.
    pub to: [f32; 2],
    /// Its points, the next last.
    pub points: Vec<[f32; 2]>,
    /// For each point, the point of its leader's route it was made from:
    /// the point itself on a route of its own.
    pub sources: Vec<[f32; 2]>,
    /// How many times it's planned this move.
    pub plans: u32,
    /// For a regiment, the formation it set off in, by its index, if it
    /// had one.
    pub formation: Option<i32>,
    /// For a unit, the speed it was handed, and how near it has to get:
    /// see [`Route::KEEPING_PLACE`].
    pub speed: f32,
    pub precision: u32,
}

impl Route {
    /// How near a regiment's member keeping its place has to get.
    pub const KEEPING_PLACE: u32 = 3;
}

/// What its morale has a regiment doing, other than as it's told.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spirit {
    /// Running since the game time `since`.
    Routing {
        since: f32,
    },
    /// Pulling itself together since the game time `since`.
    Reforming {
        since: f32,
    },
    Exhausted,
}

/// A unit walking out of the building that made it or the boat that
/// put it ashore, to its place ([saved-games#save-walking-out],
/// [saved-state#deploy-blocked-count]).
///
/// [saved-games#save-walking-out]: ../../../docs/spec/saved-games.toml
/// [saved-state#deploy-blocked-count]: ../../../docs/spec/saved-state.toml
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Deploy {
    /// The spot it's walking to.
    pub to: [f32; 2],
    /// The thing id of the building or boat it's leaving.
    pub from: u32,
    /// How many times it's found its spot blocked and been moved on.
    pub blocked: u32,
}

/// What a regiment or unit was in the middle of.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Underway {
    /// The route it was driving, if it was on one.
    pub route: Option<Route>,
    /// For a regiment, what its morale had it doing.
    pub spirit: Option<Spirit>,
    /// For a regiment in a fight, each enemy it's engaged with, by thing
    /// id, and the tier that enemy had as it joined the fight.
    pub engaged: Vec<(u32, u8)>,
    /// For a unit in its regiment's fight, the enemy, by thing id, its
    /// regiment handed it.
    pub handed: Option<u32>,
    /// For a regiment, the way it has still to turn to
    /// ([saved-state#group-pending-facing]).
    ///
    /// [saved-state#group-pending-facing]: ../../../docs/spec/saved-state.toml
    pub facing: Option<[f32; 2]>,
    /// For a unit, the speed it was going at, in world units a second,
    /// where it was moving ([saved-state#mover-speed]).
    ///
    /// [saved-state#mover-speed]: ../../../docs/spec/saved-state.toml
    pub speed: Option<f32>,
    /// For a unit, its walk out to its place.
    pub deploy: Option<Deploy>,
}

impl Underway {
    /// What `thing`'s mind says it was in the middle of, if anything.
    pub fn of(thing: &Thing) -> Option<Underway> {
        let actor = thing.actor()?;
        let mind = actor.mind()?;
        let mut underway = Underway::of_mind(mind).unwrap_or_default();
        if matches!(mind, Mind::Element(_)) {
            underway.speed = (actor.mover()).map(|m| m.speed).filter(|&s| s > 0.0);
        }
        (underway != Underway::default()).then_some(underway)
    }

    /// What `mind` says it was in the middle of, if anything.
    pub fn of_mind(mind: &Mind) -> Option<Underway> {
        let states = mind.base()?.states.as_deref().unwrap_or_default();
        let has = |name: &str| states.iter().any(|s| s == name);
        let underway = match mind {
            Mind::Aircraft(_) => return None,
            Mind::Organization(m) => {
                let rest = m.rest.as_ref()?;
                let spirit = if has("cai_rout") {
                    Some(Spirit::Routing {
                        since: rest.rout_started,
                    })
                } else if has("cai_reform") {
                    Some(Spirit::Reforming {
                        since: rest.reform_started,
                    })
                } else if has("cai_exhausted") {
                    Some(Spirit::Exhausted)
                } else {
                    None
                };
                let engaged = match has("cai_engage") {
                    true => (rest.engage_targets.iter())
                        .map(|&[tier, id]| (id, u8::try_from(tier).unwrap_or(u8::MAX)))
                        .collect(),
                    false => Vec::new(),
                };
                Underway {
                    route: moving(states, "cai_")
                        .then(|| organization_route(rest))
                        .flatten(),
                    spirit,
                    engaged,
                    handed: None,
                    facing: m.facing.filter(|&f| f != [0.0, 0.0]),
                    speed: None,
                    deploy: None,
                }
            }
            Mind::Element(m) => {
                let rest = m.rest.as_ref()?;
                let handed =
                    (has("uai_engage") && rest.engage_target != 0).then_some(rest.engage_target);
                let deploy = has(DEPLOYING).then(|| deploy(rest)).flatten();
                Underway {
                    route: moving(states, "uai_").then(|| unit_route(rest)).flatten(),
                    handed,
                    deploy,
                    ..Underway::default()
                }
            }
        };
        (underway != Underway::default()).then_some(underway)
    }

    /// Writes what it was in the middle of into an organization's `rest`
    /// and `states`, whose top is the order it carries out, or rest: a
    /// fight goes above that, and a rout, a re-form or exhaustion takes
    /// the place of all. Each state that moves by its move block, or
    /// attacks by its kill block, finds it in use
    /// ([saved-state#states-inside-states]). `at` is where its leader
    /// stands, from which its next leg runs.
    ///
    /// [saved-state#states-inside-states]: ../../../docs/spec/saved-state.toml
    pub fn put_organization(
        &self,
        rest: &mut OrganizationMindRest,
        states: &mut Vec<String>,
        at: [f32; 2],
    ) {
        // A fight carries on from its list of enemies alone
        // ([saved-state#engage-targets]).
        //
        // [saved-state#engage-targets]: ../../../docs/spec/saved-state.toml
        if !self.engaged.is_empty() {
            rest.engage_activity = ACTIVE;
            rest.engage_targets = (self.engaged.iter())
                .map(|&(id, tier)| [u32::from(tier), id])
                .collect();
            push_top(states, "cai_engage", "cai_sleep");
        } else {
            // What it fought when the map was made, or last saved, is over.
            rest.engage_activity = 0;
            rest.engage_targets.clear();
        }
        let spirit = match self.spirit {
            Some(Spirit::Routing { since }) => {
                rest.rout_started = since;
                Some((&mut rest.rout_activity, "cai_rout"))
            }
            Some(Spirit::Reforming { since }) => {
                rest.reform_started = since;
                Some((&mut rest.reform_activity, "cai_reform"))
            }
            Some(Spirit::Exhausted) => Some((&mut rest.exhausted_activity, "cai_exhausted")),
            None => None,
        };
        if let Some((activity, state)) = spirit {
            *activity = ACTIVE;
            *states = vec![state.to_string()];
        }
        let has = |names: &[&str]| states.iter().any(|s| names.contains(&s.as_str()));
        // A rampage walks its legs and rests between them by its move and
        // sleep blocks ([saved-state#rampage-saved-states]).
        //
        // [saved-state#rampage-saved-states]: ../../../docs/spec/saved-state.toml
        let walking = has(&["cai_rampage"]) && rest.move_activity == ACTIVE;
        let resting = has(&["cai_rampage"]) && !walking;
        // Exhaustion rests by the sleep block.
        rest.sleep_activity = match resting || has(&["cai_sleep", "cai_exhausted"]) {
            true => ACTIVE,
            false => 0,
        };
        let moves = walking
            || has(&[
                "cai_move",
                "cai_kill",
                "cai_bombard",
                "cai_chasing",
                "cai_construct",
                "cai_repair",
                "cai_rout",
                "cai_explore",
                "cai_join",
                "cai_unpack",
            ]);
        if moves {
            rest.move_activity = ACTIVE;
        }
        if has(&["cai_siege", "cai_guard"]) {
            rest.kill_activity = ACTIVE;
        }
        if let Some(route) = self.route.as_ref().filter(|_| moves) {
            rest.move_destination = route.to;
            rest.move_plans = route.plans;
            rest.move_path = path(route, at);
            if let (Some(f), Some(saved)) = (route.formation, &mut rest.move_formation) {
                *saved = f;
            }
        }
    }

    /// Writes what it was in the middle of into a unit's `rest` and
    /// `states`, as [`Underway::put_organization`] does: a unit at rest
    /// with a route drives it, as a regiment's member handed a copy of its
    /// regiment's route does ([saved-state#route-regiment-and-members]).
    /// One in its regiment's fight is left to choose its own enemy afresh
    /// ([saved-state#engage-targets]).
    ///
    /// [saved-state#route-regiment-and-members]: ../../../docs/spec/saved-state.toml
    /// [saved-state#engage-targets]: ../../../docs/spec/saved-state.toml
    /// One resting with `queued` orders takes those instead. A unit whose
    /// move block runs was last keeping up with its regiment `now`, the
    /// save's time ([saved-state#unit-regiment-reattach]).
    ///
    /// [saved-state#unit-regiment-reattach]: ../../../docs/spec/saved-state.toml
    pub fn put_unit(
        &self,
        rest: &mut ElementMindRest,
        states: &mut Vec<String>,
        queued: &[tgck::map::Command],
        at: [f32; 2],
        now: f32,
    ) {
        let resting = states.iter().all(|s| s == "uai_sleep");
        // Walking out, it does nothing else, whatever its orders.
        if let Some(d) = self.deploy
            && let (Some(activity), Some(to), Some(from), Some(blocked)) = (
                &mut rest.deploy_activity,
                &mut rest.deploy_location,
                &mut rest.deploy_target,
                &mut rest.deploy_blocked,
            )
        {
            (*activity, *to, *from, *blocked) = (ACTIVE, d.to, d.from, d.blocked);
            *states = vec![DEPLOYING.into()];
            // Its deploy and move blocks are all it has running.
            for other in [
                &mut rest.kill_activity,
                &mut rest.engage_activity,
                &mut rest.repair_activity,
                &mut rest.join_activity,
                &mut rest.reattach_activity,
            ]
            .into_iter()
            .chain(rest.bombard_activity.as_mut())
            .chain(rest.unpack_activity.as_mut())
            .chain(rest.unload_activity.as_mut())
            {
                *other = 0;
            }
        } else if let Some(enemy) = self.handed.filter(|_| resting) {
            rest.engage_activity = ACTIVE;
            rest.engage_target = enemy;
            rest.engage_retarget = 1;
            *states = vec!["uai_engage".into()];
        } else if self.route.is_some() && resting && queued.is_empty() {
            *states = vec!["uai_move".into()];
        }
        let has = |names: &[&str]| states.iter().any(|s| names.contains(&s.as_str()));
        rest.sleep_activity = match has(&["uai_sleep"]) {
            true => ACTIVE,
            false => 0,
        };
        let moves = has(&[
            "uai_move",
            "uai_kill",
            "uai_bombard",
            "uai_repair",
            "uai_join",
            "uai_reattach",
            "uai_unpack",
            DEPLOYING,
        ]);
        if moves {
            rest.move_activity = ACTIVE;
        }
        if rest.move_activity == ACTIVE {
            rest.move_kept_up = Some(now);
        }
        if let Some(route) = self.route.as_ref().filter(|_| moves) {
            rest.move_destination = route.to;
            rest.move_plans = route.plans;
            rest.move_facing = [0.0, 0.0];
            rest.move_speed = route.speed;
            rest.move_precision = route.precision;
            // It follows the path it was handed.
            rest.move_state = 1;
            rest.move_path = path(route, at);
        }
    }
}

/// The state a unit's mind is in while it walks out to its place.
const DEPLOYING: &str = "uai_deploy";

/// A unit's walk out from its deploy block, while it's running.
fn deploy(rest: &ElementMindRest) -> Option<Deploy> {
    (rest.deploy_activity? != 0).then_some(())?;
    Some(Deploy {
        to: rest.deploy_location?,
        from: rest.deploy_target?,
        blocked: rest.deploy_blocked?,
    })
}

/// Puts `state` on top of `states`, in place of `rest`.
fn push_top(states: &mut Vec<String>, state: &str, rest: &str) {
    states.retain(|s| s != rest);
    states.insert(0, state.to_string());
}

/// Whether a mind in `states` drives by its move block: moving, or in a
/// state that moves by it.
fn moving(states: &[String], prefix: &str) -> bool {
    states.iter().any(|s| match s.strip_prefix(prefix) {
        Some(state) => !matches!(state, "sleep" | "exhausted" | "reform" | "guard" | "siege"),
        None => false,
    })
}

/// A regiment's route from its move block, while it has points left.
fn organization_route(rest: &OrganizationMindRest) -> Option<Route> {
    (rest.move_activity != 0).then_some(())?;
    let mut route = route(&rest.move_path, rest.move_destination, rest.move_plans)?;
    route.formation = rest.move_formation.filter(|&f| f >= 0);
    Some(route)
}

/// A unit's route from its move block, while it has points left.
fn unit_route(rest: &ElementMindRest) -> Option<Route> {
    (rest.move_activity != 0).then_some(())?;
    let mut route = route(&rest.move_path, rest.move_destination, rest.move_plans)?;
    (route.speed, route.precision) = (rest.move_speed, rest.move_precision);
    Some(route)
}

fn route(path: &MovePath, to: [f32; 2], plans: u32) -> Option<Route> {
    if path.points.is_empty() {
        return None;
    }
    // Kept end first, as a route's points are held.
    Some(Route {
        to,
        points: path.points.iter().map(|p| p.at).collect(),
        sources: path.points.iter().map(|p| p.source).collect(),
        plans,
        formation: None,
        speed: 0.0,
        precision: 0,
    })
}

/// `route` as a mind keeps it, each point with the heading of the leg
/// that ends there, the next leg running from `at`.
fn path(route: &Route, start: [f32; 2]) -> MovePath {
    let n = route.points.len();
    let points = (0..n)
        .map(|i| {
            let point = route.points[i];
            // The leg ending here starts at the point after it in the list.
            let from = route.points.get(i + 1).copied().unwrap_or(start);
            let heading = unit_vector([point[0] - from[0], point[1] - from[1]]);
            let source = route.sources.get(i).copied().unwrap_or(point);
            PathPoint::new(point, heading.unwrap_or([0.0, 1.0]), source)
        })
        .collect();
    MovePath {
        points,
        current: -1,
    }
}

fn unit_vector([x, y]: [f32; 2]) -> Option<[f32; 2]> {
    let length = libm::hypotf(x, y);
    (length > 1e-6).then_some([x / length, y / length])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Carried, Orders};
    use tgck::map::{ElementMind, OrganizationMind};

    fn route(formation: Option<i32>) -> Route {
        Route {
            to: [30.0, 10.0],
            points: vec![[30.0, 10.0], [20.0, 10.0], [20.0, 0.0]],
            sources: vec![[31.0, 11.0], [21.0, 11.0], [21.0, 1.0]],
            plans: 2,
            formation,
            speed: 0.0,
            precision: 0,
        }
    }

    /// An organization's mind given `orders` then `underway`, as a save
    /// writes it.
    fn organization_mind(orders: &Orders, underway: &Underway) -> Mind {
        let mut mind = Mind::Organization(OrganizationMind::default());
        orders.put(&mut mind);
        let Mind::Organization(m) = &mut mind else {
            unreachable!()
        };
        let states = m.base.as_mut().unwrap().states.as_mut().unwrap();
        underway.put_organization(m.rest.as_mut().unwrap(), states, [20.0, -5.0]);
        mind
    }

    fn moving() -> Orders {
        Orders {
            current: Some(Carried::Move {
                to: [30.0, 10.0],
                facing: None,
            }),
            queued: Vec::new(),
        }
    }

    #[test]
    fn a_regiments_route_reads_back_kept_end_first_with_each_legs_heading() {
        let underway = Underway {
            route: Some(route(Some(1))),
            ..Underway::default()
        };
        let mind = organization_mind(&moving(), &underway);
        assert_eq!(Underway::of_mind(&mind), Some(underway));
        let Mind::Organization(m) = &mind else {
            unreachable!()
        };
        let rest = m.rest.as_ref().unwrap();
        let headings: Vec<_> = rest.move_path.points.iter().map(|p| p.heading).collect();
        assert_eq!(headings, [[1.0, 0.0], [0.0, 1.0], [0.0, 1.0]]);
        assert!(
            rest.move_path
                .points
                .iter()
                .all(|p| p.kind == PathPoint::PLANNED)
        );
        assert_eq!((rest.move_activity, rest.move_formation), (ACTIVE, Some(1)));
    }

    #[test]
    fn a_fight_goes_over_the_move_it_broke_out_on_without_its_route() {
        let underway = Underway {
            engaged: vec![(77, 5), (78, 3)],
            ..Underway::default()
        };
        let mind = organization_mind(&moving(), &underway);
        let base = mind.base().unwrap();
        assert_eq!(
            base.states.as_deref(),
            Some(&["cai_engage".to_string(), "cai_move".to_string()][..])
        );
        let read = Underway::of_mind(&mind).unwrap();
        assert_eq!(read.engaged, underway.engaged);
        let Mind::Organization(m) = &mind else {
            unreachable!()
        };
        assert_eq!(m.rest.as_ref().unwrap().engage_targets, [[5, 77], [3, 78]]);
    }

    #[test]
    fn a_fight_thats_over_leaves_no_enemies_behind() {
        let mut mind = organization_mind(&moving(), &Underway::default());
        let Mind::Organization(m) = &mut mind else {
            unreachable!()
        };
        let rest = m.rest.as_mut().unwrap();
        (rest.engage_activity, rest.engage_targets) = (ACTIVE, vec![[1, 12]]);
        let states = m.base.as_mut().unwrap().states.as_mut().unwrap();
        Underway::default().put_organization(rest, states, [20.0, -5.0]);
        assert_eq!((rest.engage_activity, rest.engage_targets.len()), (0, 0));
    }

    #[test]
    fn a_fight_at_rest_takes_rests_place() {
        let underway = Underway {
            engaged: vec![(77, 5)],
            ..Underway::default()
        };
        let mind = organization_mind(&Orders::default(), &underway);
        assert_eq!(
            mind.base().unwrap().states.as_deref(),
            Some(&["cai_engage".to_string()][..])
        );
        let Mind::Organization(m) = &mind else {
            unreachable!()
        };
        let rest = m.rest.as_ref().unwrap();
        assert_eq!((rest.sleep_activity, rest.engage_activity), (0, ACTIVE));
    }

    #[test]
    fn a_regiments_pending_facing_reads_back_unless_it_has_none() {
        let reforming = Underway {
            spirit: Some(Spirit::Reforming { since: 40.0 }),
            ..Underway::default()
        };
        let mut mind = organization_mind(&moving(), &reforming);
        let Mind::Organization(m) = &mut mind else {
            unreachable!()
        };
        m.facing = Some([0.0, 0.0]);
        assert_eq!(Underway::of_mind(&mind), Some(reforming.clone()));
        let Mind::Organization(m) = &mut mind else {
            unreachable!()
        };
        m.facing = Some([1.0, 0.0]);
        let facing = Some([1.0, 0.0]);
        assert_eq!(
            Underway::of_mind(&mind),
            Some(Underway {
                facing,
                ..reforming
            })
        );
    }

    #[test]
    fn routs_reforms_and_exhaustion_read_back_in_place_of_the_order() {
        let spirits = [
            Spirit::Routing { since: 12.5 },
            Spirit::Reforming { since: 40.0 },
            Spirit::Exhausted,
        ];
        for spirit in spirits {
            // A rout runs along its route; the others stand.
            let route = matches!(spirit, Spirit::Routing { .. }).then(|| route(Some(0)));
            let underway = Underway {
                route,
                spirit: Some(spirit),
                ..Underway::default()
            };
            let mind = organization_mind(&moving(), &underway);
            assert_eq!(Underway::of_mind(&mind), Some(underway), "{spirit:?}");
            assert_eq!(Orders::of_mind(&mind), None, "{spirit:?}");
            let Mind::Organization(m) = &mind else {
                unreachable!()
            };
            let rest = m.rest.as_ref().unwrap();
            let exhausted = spirit == Spirit::Exhausted;
            assert_eq!(rest.sleep_activity == ACTIVE, exhausted, "{spirit:?}");
        }
    }

    fn unit_mind(underway: &Underway) -> Mind {
        let mut mind = ElementMind::default();
        let states = mind.base.as_mut().unwrap().states.as_mut().unwrap();
        underway.put_unit(mind.rest.as_mut().unwrap(), states, &[], [20.0, -5.0], 50.0);
        Mind::Element(mind)
    }

    #[test]
    fn a_members_copy_of_its_regiments_route_reads_back_moving() {
        let mut copy = route(None);
        (copy.speed, copy.precision) = (2.5, Route::KEEPING_PLACE);
        let underway = Underway {
            route: Some(copy),
            ..Underway::default()
        };
        let mind = unit_mind(&underway);
        assert_eq!(Underway::of_mind(&mind), Some(underway));
        let Mind::Element(m) = &mind else {
            unreachable!()
        };
        let rest = m.rest.as_ref().unwrap();
        assert_eq!(
            (rest.move_activity, rest.move_state, rest.sleep_activity),
            (ACTIVE, 1, 0)
        );
        // Kept up with its regiment as it was saved, so it doesn't head back.
        assert_eq!(rest.move_kept_up, Some(50.0));
        assert_eq!(
            m.base.as_ref().unwrap().states,
            Some(vec!["uai_move".into()])
        );
    }

    #[test]
    fn a_unit_walking_out_reads_back_deploying_along_its_way_to_its_place() {
        // `saved-games#save-walking-out`
        let deploy = Deploy {
            to: [30.0, 10.0],
            from: 0x0002_0007,
            blocked: 2,
        };
        let underway = Underway {
            route: Some(Route {
                points: vec![[30.0, 10.0]],
                sources: vec![[30.0, 10.0]],
                ..route(None)
            }),
            // Walking out, it's handed no fight.
            handed: Some(77),
            deploy: Some(deploy),
            ..Underway::default()
        };
        let mut mind = ElementMind::default();
        mind.rest.as_mut().unwrap().kill_activity = ACTIVE;
        let states = mind.base.as_mut().unwrap().states.as_mut().unwrap();
        underway.put_unit(mind.rest.as_mut().unwrap(), states, &[], [20.0, -5.0], 50.0);
        let mind = Mind::Element(mind);
        let read = Underway::of_mind(&mind).unwrap();
        assert_eq!((read.deploy, read.handed), (Some(deploy), None));
        assert_eq!(read.route, underway.route);
        let Mind::Element(m) = &mind else {
            unreachable!()
        };
        let rest = m.rest.as_ref().unwrap();
        assert_eq!(
            (
                rest.deploy_activity,
                rest.move_activity,
                rest.sleep_activity
            ),
            (Some(ACTIVE), ACTIVE, 0)
        );
        assert_eq!(rest.kill_activity, 0);
        assert_eq!(
            m.base.as_ref().unwrap().states,
            Some(vec!["uai_deploy".into()])
        );
    }

    #[test]
    fn a_mind_too_old_to_deploy_walks_out_as_a_move() {
        let mut mind = ElementMind {
            rest: Some(ElementMindRest::empty(13)),
            ..ElementMind::default()
        };
        let states = mind.base.as_mut().unwrap().states.as_mut().unwrap();
        let underway = Underway {
            route: Some(route(None)),
            deploy: Some(Deploy {
                to: [30.0, 10.0],
                from: 7,
                blocked: 0,
            }),
            ..Underway::default()
        };
        underway.put_unit(mind.rest.as_mut().unwrap(), states, &[], [20.0, -5.0], 50.0);
        assert_eq!(states, &["uai_move".to_string()]);
    }

    #[test]
    fn a_member_in_its_regiments_fight_picks_its_enemy_afresh() {
        let underway = Underway {
            handed: Some(77),
            ..Underway::default()
        };
        let mind = unit_mind(&underway);
        assert_eq!(Underway::of_mind(&mind), Some(underway));
        let Mind::Element(m) = &mind else {
            unreachable!()
        };
        let rest = m.rest.as_ref().unwrap();
        assert_eq!(
            (
                rest.engage_activity,
                rest.engage_retarget,
                rest.kill_activity,
                rest.move_activity
            ),
            (ACTIVE, 1, 0, 0)
        );
    }
}
