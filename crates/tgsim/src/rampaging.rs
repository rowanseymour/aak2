//! Regiments that rampage: wandering on their own whenever they've nothing
//! else to do, as AA's ambient herds and sandstorms do
//! ([rampaging](../../../docs/spec/rampaging.toml)).

use std::f32::consts::TAU;

use tgdata::Rampage;

use crate::geometry::{at_angle, distance};
use crate::{Order, Piece, World, displacement, turn_between};

/// Seconds between a resting rampager's looks.
const LOOK: f32 = 2.0;

/// Seconds after giving up a leg that it decides again.
const AFTER_GIVING_UP: f32 = 1.0;

/// How near a candidate point the leader must be able to stand for it to
/// be kept, moved to the nearest such spot.
const STANDING: f32 = 2.0;

/// How near the end of a leg its leader has to have got to have arrived,
/// rather than given up.
const ARRIVED: f32 = 3.0;

/// A rampage under way, until something else takes the regiment over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rampaging {
    /// Where the leg it's walking ends, while it's walking one.
    pub leg: Option<[f32; 2]>,
    /// The game time of its next decision while it isn't walking.
    look: f32,
}

crate::digest!(Rampaging { leg, look });

impl World {
    /// How the organization at `r` rampages, if it does.
    pub(crate) fn rampage_of(&self, r: usize) -> Option<Rampage> {
        let template = &self.organizations[r].template;
        self.rules.rampages.get(template).copied()
    }

    /// Has each regiment that rampages and has nothing else to do take up
    /// its rampage, and each rampaging one decide what next when it's due.
    pub(crate) fn keep_rampaging(&mut self) {
        for r in 0..self.organizations.len() {
            let Some(rampage) = self.rampage_of(r) else {
                continue;
            };
            if self.destroyed(r) {
                continue;
            }
            let o = &self.organizations[r];
            let taken_over = o.mind != crate::morale::Mind::Steady
                || o.order != Order::Move
                || !o.engaged.is_empty();
            match o.task.rampage {
                None if !taken_over && self.free_to_rampage(r) => {
                    let look = self.time;
                    self.organizations[r].task.rampage = Some(Rampaging { leg: None, look });
                    self.decide_rampage(r, &rampage);
                }
                None => {}
                Some(_) if taken_over => self.organizations[r].task.rampage = None,
                Some(Rampaging { leg: Some(to), .. }) => {
                    if self.underway(r) || self.organizations[r].arriving {
                        continue;
                    }
                    let leader = self.pacer_unit(r).map(|u| self.units[u].position);
                    match distance(leader.unwrap_or(self.centre(r)), to) <= ARRIVED {
                        true => self.decide_rampage(r, &rampage),
                        false => self.rest_for(r, AFTER_GIVING_UP),
                    }
                }
                Some(Rampaging { leg: None, look }) if self.time >= look => {
                    self.decide_rampage(r, &rampage)
                }
                Some(_) => {}
            }
        }
    }

    /// Whether the organization at `r` has nothing else to do, nothing
    /// queued, and none of its members busy on its own.
    fn free_to_rampage(&self, r: usize) -> bool {
        self.resting(r)
            && self.organizations[r].queue.is_empty()
            && self.survivors(r).all(|u| !self.units[u].moving())
    }

    /// Has the rampaging organization at `r` rest until its next look.
    fn rest_for(&mut self, r: usize, seconds: f32) {
        let look = self.time + seconds;
        if let Some(state) = &mut self.organizations[r].task.rampage {
            *state = Rampaging { leg: None, look };
        }
    }

    /// Has the rampaging organization at `r` decide what to do next.
    fn decide_rampage(&mut self, r: usize, rampage: &Rampage) {
        let o = &self.organizations[r];
        if o.morale < o.morale_max {
            return self.rest_for(r, LOOK);
        }
        let away: Vec<usize> = (self.survivors(r))
            .filter(|&u| !self.with_regiment(u))
            .collect();
        if self.organizations[r].gathering {
            if !away.is_empty() {
                return self.rest_for(r, LOOK);
            }
            self.organizations[r].gathering = false;
        } else {
            let members = self.survivors(r).count();
            if members > 0 && away.len() as f32 / members as f32 > rampage.max_detached_ratio {
                for u in away {
                    self.go_back(u);
                }
                self.organizations[r].gathering = true;
                return self.rest_for(r, LOOK);
            }
        }
        if rampage.aggressive
            && let Some(enemy) = self.nearest_enemy(r)
        {
            let piece = Piece::Organization(enemy);
            self.organizations[r].task.rampage = None;
            return self.begin_pursuit(r, piece, None, false);
        }
        if self.chance() < rampage.wait_chance {
            return self.rest_for(r, LOOK);
        }
        match self.rampage_point(r, rampage) {
            Some(to) => {
                self.send_along(r, to);
                if let Some(state) = &mut self.organizations[r].task.rampage {
                    state.leg = Some(to);
                }
            }
            // It walks to where it stands, so is there at once.
            None => self.rest_for(r, 0.0),
        }
    }

    /// The nearest enemy organization within the organization at `r`'s
    /// operational range of where it stands.
    fn nearest_enemy(&self, r: usize) -> Option<usize> {
        let o = &self.organizations[r];
        let (at, reach) = (o.position, o.operational_range);
        (0..self.organizations.len())
            .filter(|&e| e != r && !self.destroyed(e))
            .filter(|&e| self.hostile(r, Piece::Organization(e)))
            .map(|e| (e, distance(at, self.centre(e))))
            .filter(|&(_, d)| d <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(e, _)| e)
    }

    /// Where the organization at `r` heads next: the best scored of a set
    /// of candidates around it, or failing any, of a set anywhere.
    fn rampage_point(&mut self, r: usize, rampage: &Rampage) -> Option<[f32; 2]> {
        let at = self.organizations[r].position;
        let size = self.pathing.size();
        let [near, far] = rampage.distance;
        for around in [true, false] {
            let mut best: Option<([f32; 2], f32)> = None;
            for _ in 0..rampage.points_to_try {
                let point = match around {
                    true => {
                        let angle = self.chance() * TAU;
                        let by = near + (far - near) * self.chance();
                        at_angle(at, angle, by)
                    }
                    false => {
                        let x = at[0] + (self.chance() * 2.0 - 1.0) * size;
                        let y = at[1] + (self.chance() * 2.0 - 1.0) * size;
                        [x, y]
                    }
                };
                if !self.on_the_map(point) {
                    continue;
                }
                let Some(spot) = self.standing_spot(r, point, STANDING) else {
                    continue;
                };
                let score = self.rampage_score(r, rampage, spot);
                if best.is_none_or(|(_, s)| score < s) {
                    best = Some((spot, score));
                }
            }
            if let Some((spot, _)) = best {
                return Some(spot);
            }
        }
        None
    }

    /// How the organization at `r` scores `point` as where to head next:
    /// lower is better.
    fn rampage_score(&self, r: usize, rampage: &Rampage, point: [f32; 2]) -> f32 {
        let o = &self.organizations[r];
        let d = distance(o.position, point);
        let [low, high] = rampage.distance;
        let by_distance = match () {
            _ if d == (low + high) / 2.0 => 0.0,
            _ if (low..=high).contains(&d) => 1.0,
            _ if d < low => low - d,
            _ => d - high,
        };
        let [from, to] = rampage.direction.map(f32::to_radians);
        let preferred = turned(o.facing, (from + to) / 2.0);
        let angle = turn_between(preferred, displacement(o.position, point));
        let outside = match () {
            _ if angle < from => from - angle,
            _ => angle - to,
        };
        let by_direction = match () {
            _ if angle == 0.0 => 0.0,
            _ if (from..=to).contains(&angle) => 1.0,
            _ => (10.0 * outside) * (10.0 * outside),
        };
        by_distance + by_direction
    }

    /// Has the organization at `r` go on with a saved game's rampage:
    /// walking a leg to `leg`, else resting until a look due now.
    pub(crate) fn resume_rampage(&mut self, r: usize, leg: Option<[f32; 2]>, gathering: bool) {
        let look = self.time;
        let o = &mut self.organizations[r];
        o.task.rampage = Some(Rampaging { leg, look });
        o.gathering = gathering;
    }

    /// The rampage the organization at `r` is on, for a saved game: where
    /// its leg ends while it's walking one, and whether it's gathering.
    pub fn rampaging(&self, r: usize) -> Option<(Option<[f32; 2]>, bool)> {
        let o = &self.organizations[r];
        let state = o.task.rampage?;
        Some((state.leg, o.gathering))
    }
}

/// `way` turned anticlockwise by `angle` radians.
fn turned(way: [f32; 2], angle: f32) -> [f32; 2] {
    let (sin, cos) = (libm::sinf(angle), libm::cosf(angle));
    [way[0] * cos - way[1] * sin, way[0] * sin + way[1] * cos]
}

#[cfg(test)]
mod tests {
    use tgdata::Rampage;
    use tgmap::{Domain, Pathing};

    use crate::testing::*;
    use crate::{World, distance};

    /// AA's ambient herds' rampage.
    fn herd_rampage() -> Rampage {
        Rampage {
            wait_chance: 0.75,
            points_to_try: 50,
            direction: [-45.0, 45.0],
            distance: [0.5, 4.0],
            max_detached_ratio: 0.25,
            aggressive: false,
        }
    }

    /// A one-camel herd of player 7's at 40,40 facing +y, on open ground
    /// 80 across, that rampages by `rampage`.
    fn herd(rampage: Rampage) -> World {
        let o = organization(1, "herd", 7, member(2, [40.0, 40.0], 2.0));
        let mut w = World::from_organizations(at_war(), Pathing::uniform(40, Domain::Land), &[o]);
        w.rules.rampages.insert("herd".into(), rampage);
        w
    }

    /// The point `by` from the herd's position, `degrees` to one side of
    /// its facing.
    fn off(w: &World, degrees: f32, by: f32) -> [f32; 2] {
        let [x, y] = w.organizations[0].position;
        let a = degrees.to_radians();
        [x + by * libm::sinf(a), y + by * libm::cosf(a)]
    }

    #[test]
    fn a_point_inside_both_ranges_scores_two_and_one_just_outside_scores_less() {
        let w = herd(herd_rampage());
        let rampage = herd_rampage();
        let inside = w.rampage_score(0, &rampage, off(&w, 20.0, 3.0));
        assert!((inside - 2.0).abs() < 1e-4, "{inside}");
        let further = w.rampage_score(0, &rampage, off(&w, 20.0, 4.5));
        assert!((further - 1.5).abs() < 1e-4, "{further}");
        // Well to one side, (10 × 15°)² comes on top.
        let aside = w.rampage_score(0, &rampage, off(&w, 60.0, 3.0));
        let expected = 1.0 + (10.0 * 15f32.to_radians()) * (10.0 * 15f32.to_radians());
        assert!((aside - expected).abs() < 1e-3, "{aside}");
    }

    #[test]
    fn a_sandstorms_reversed_distances_score_best_far_out() {
        let storm = Rampage {
            distance: [15.0, 4.0],
            ..herd_rampage()
        };
        let w = herd(storm);
        let score = |by| w.rampage_score(0, &storm, off(&w, 0.0, by));
        assert!((score(5.0) - 10.0).abs() < 1e-3);
        assert!((score(14.0) - 1.0).abs() < 1e-3);
        assert!(score(14.0) < score(5.0));
    }

    #[test]
    fn a_herd_wanders_from_where_it_was_placed_and_keeps_on() {
        let mut w = herd(Rampage {
            wait_chance: 0.0,
            ..herd_rampage()
        });
        let start = w.units[0].position;
        w.tick();
        let leg = w.organizations[0].task.rampage.and_then(|s| s.leg);
        let to = leg.expect("it sets off at once");
        assert_eq!(w.activity(0), "mind_rampaging");
        let d = distance(start, to);
        assert!((0.5 - 2.0..=4.0 + 2.0).contains(&d), "{d}");
        run(&mut w, 60.0);
        assert!(w.organizations[0].task.rampage.is_some());
        assert!(distance(start, w.units[0].position) > 1.0);
    }

    #[test]
    fn a_herd_that_always_waits_stays_put() {
        let mut w = herd(Rampage {
            wait_chance: 1.0,
            ..herd_rampage()
        });
        let start = w.units[0].position;
        run(&mut w, 30.0);
        assert!(
            w.organizations[0]
                .task
                .rampage
                .is_some_and(|s| s.leg.is_none())
        );
        assert_eq!(w.units[0].position, start);
        assert!(w.resting(0));
        assert_eq!(w.activity(0), "mind_resting");
    }

    #[test]
    fn regiments_that_dont_rampage_stand() {
        let mut w = herd(herd_rampage());
        w.rules.rampages.clear();
        run(&mut w, 30.0);
        assert!(w.organizations[0].task.rampage.is_none());
    }

    #[test]
    fn an_order_breaks_a_rampage_off_and_it_rampages_again_once_done() {
        let mut w = herd(Rampage {
            wait_chance: 0.0,
            ..herd_rampage()
        });
        w.tick();
        assert!(w.organizations[0].task.rampage.is_some());
        move_to(&mut w, 7, 0, [20.0, 20.0]);
        assert!(w.organizations[0].task.rampage.is_none());
        run_until(&mut w, 60.0, |w| {
            distance(w.units[0].position, [20.0, 20.0]) < 1.0
        });
        run_until(&mut w, 10.0, |w| w.organizations[0].task.rampage.is_some());
    }

    #[test]
    fn a_herd_with_too_many_away_rests_and_calls_them_back() {
        let mut o = organization(1, "herd", 7, member(2, [40.0, 40.0], 2.0));
        o.members.push(member(3, [70.0, 70.0], 2.0));
        o.formations[0].offsets.push([1.0, 0.0]);
        o.control_range = Some(5.0);
        let mut w = World::from_organizations(at_war(), Pathing::uniform(40, Domain::Land), &[o]);
        w.rules.rampages.insert(
            "herd".into(),
            Rampage {
                wait_chance: 0.0,
                ..herd_rampage()
            },
        );
        w.keep_rampaging();
        assert!(w.organizations[0].gathering);
        assert!(
            w.organizations[0]
                .task
                .rampage
                .is_some_and(|s| s.leg.is_none())
        );
        run_until(&mut w, 120.0, |w| !w.organizations[0].gathering);
        assert!(w.with_regiment(1));
    }
}
