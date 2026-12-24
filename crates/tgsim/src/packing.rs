//! Packed buildings unpacking where they're sent, and buildings packing
//! back up.

use tgmap::{Obstacle, Unpacks};

use crate::{ARRIVAL_REACH, EXACT_REACH, Left, Notice, Order, State, World, normalised, within};

/// The way a building ordered to unpack facing `facing` faces, as a unit
/// vector.
pub(crate) fn unpack_facing(facing: [f32; 2]) -> [f32; 2] {
    normalised(facing).unwrap_or(tgmap::UNPACKED_FACING)
}

/// How many times an organization at the spot tells its truck to unpack
/// before it gives up for want of room.
const UNPACK_ASKS: u8 = 2;

impl World {
    /// Whether what `unpacks` makes would fit standing at `at` facing
    /// `facing`, with the room around it buildings need: among the
    /// buildings and scenery where it blocks, and anywhere on the map
    /// where it doesn't. Asked of where it will stand
    /// ([`World::stood_at`]).
    pub fn room_to_unpack(&self, unpacks: &Unpacks, at: [f32; 2], facing: [f32; 2]) -> bool {
        let at = self.stood_at(&unpacks.building.template, at);
        let obstacle = unpacks.building.obstacle.as_ref();
        let placed = Obstacle::new(at, unpack_facing(facing), unpacks.room);
        if obstacle.is_none() {
            return self.pathing.on_map(&placed);
        }
        self.clear(&placed)
    }

    /// Whether `player` may aim an unpack of what `unpacks` makes at `at`
    /// facing `facing`: by Build's test, where units count only when
    /// they're enemies in sight ([buildings#unpack-aim]). The truck, once
    /// there, has only [`World::room_to_unpack`] to pass.
    ///
    /// [buildings#unpack-aim]: ../../../docs/spec/buildings.toml
    pub fn room_to_aim_unpack(
        &self,
        player: u32,
        unpacks: &Unpacks,
        at: [f32; 2],
        facing: [f32; 2],
    ) -> bool {
        let at = self.stood_at(&unpacks.building.template, at);
        let facing = unpack_facing(facing);
        let Some(obstacle) = unpacks.building.obstacle.as_ref() else {
            return self
                .pathing
                .on_map(&Obstacle::new(at, facing, unpacks.room));
        };
        let footprint = crate::delivery::spot(at, facing, Some(obstacle.shape));
        let room = Obstacle::new(at, facing, unpacks.room);
        self.room_in_sight(player, &footprint, &room, true)
    }

    /// Whether the organization at `r` is unpacking, when it takes no
    /// orders: at the spot it was sent to unpack, or with the building it
    /// unpacked into still unpacking. On its way there it takes them all.
    pub fn unpacking(&self, r: usize) -> bool {
        let r = &self.organizations[r];
        r.task.unpack_again.is_some()
            || (r.unpacked_into).is_some_and(|b| self.buildings[b].unpacking.is_some())
    }

    /// Unpacks the packed buildings whose organizations have reached where
    /// they were sent to unpack, each leaving the map for the building it
    /// makes, and calls it off for those that can't get there or have no
    /// room. An organization tells its truck at each of its looks, and is
    /// refused twice for want of room before it gives up; a lone truck
    /// unpacks or gives up at once.
    pub(crate) fn unpack(&mut self) {
        for r in 0..self.organizations.len() {
            self.unpack_regiment(r);
        }
        for b in 0..self.buildings.len() {
            let building = &mut self.buildings[b];
            if let Some((_, end)) = building.unpacking
                && self.time >= end
            {
                building.unpacking = None;
                let (player, template) = (building.owner, building.template.clone());
                self.happen(crate::triggers::Happening::Finished { player, template });
            }
        }
        for b in 0..self.buildings.len() {
            if let Some((_, end)) = self.buildings[b].packing
                && self.time >= end
            {
                self.pack_up(b);
            }
        }
    }

    /// Unpacks the organization at `r` if it's been sent to unpack and has
    /// got there, or calls it off, as [`World::unpack`] has it.
    fn unpack_regiment(&mut self, r: usize) {
        let Some((sent, facing)) = self.organizations[r].task.unpack_at else {
            return;
        };
        if self.destroyed(r) {
            self.organizations[r].task.unpack_at = None;
            return;
        }
        let lone = self.lone(r);
        let look = self.looking(r);
        // Still on its way, its leader stopped short or not.
        let on_way = self.organizations[r].route_end.is_some();
        if self.underway(r) || on_way || !(lone || look) {
            return;
        }
        let organization = &self.organizations[r];
        let truck = match lone {
            true => organization.units.first(),
            false => organization.primary.and_then(|p| organization.units.get(p)),
        };
        let truck = truck.copied().filter(|&u| self.units[u].alive());
        let Some(unpacks) = organization.unpacks.as_ref() else {
            self.organizations[r].task.unpack_at = None;
            return;
        };
        // With no truck in its slot, lost on the way, nothing unpacks, and
        // it says so at once.
        let Some(truck) = truck else {
            self.cannot_unpack(r);
            return;
        };
        // It unpacks where its truck has stopped, once it's where it was
        // sent.
        let stop = [sent[0] + unpacks.offset[0], sent[1] + unpacks.offset[1]];
        let here = self.units[truck].position;
        let at = [here[0] - unpacks.offset[0], here[1] - unpacks.offset[1]];
        // A lone truck has to get right there; a regiment within reach.
        let there = match lone {
            true => within(here, stop, EXACT_REACH),
            false => within(organization.position, stop, ARRIVAL_REACH),
        };
        let room = there && self.room_to_unpack(unpacks, at, facing);
        let asked = organization.task.unpack_again.unwrap_or(0);
        if there && !room && !lone && asked < UNPACK_ASKS {
            self.organizations[r].task.unpack_again = Some(asked + 1);
            return;
        }
        if !room {
            self.cannot_unpack(r);
            return;
        }
        let organization = &mut self.organizations[r];
        (organization.task.unpack_at, organization.task.unpack_again) = (None, None);
        let unpacks = organization.unpacks.clone().expect("looked at above");
        self.unpack_into(r, truck, unpacks, at, facing);
    }

    /// Takes the organization at `r`, its truck the unit at `truck`, off
    /// the map for the building it `unpacks` into, at `at` facing `facing`.
    fn unpack_into(
        &mut self,
        r: usize,
        truck: usize,
        unpacks: Unpacks,
        at: [f32; 2],
        facing: [f32; 2],
    ) {
        let truck_id = self.units[truck].id;
        // It has the share of its health it packed with, whatever the
        // truck went through.
        let health = self.organizations[r].packed_health;
        for &u in &self.organizations[r].units {
            let unit = &mut self.units[u];
            if unit.alive() {
                unit.left = Some(Left::Unpacked(self.time));
                unit.halt();
                unit.target = None;
            }
        }
        let mut building = unpacks.building;
        // The truck and its building are one thing to the player, so
        // it keeps its id and its place in the truck's organization.
        building.id = truck_id;
        building.owner = self.organizations[r].owner;
        building.health = health;
        self.set_down(&mut building, at, facing);
        if let Some(o) = &building.obstacle {
            self.clear_under(o);
        }
        let b = self.buildings.len();
        self.organizations[r].unpacked_into = Some(b);
        // A building has no use for orders queued behind its unpack.
        self.organizations[r].queue.clear();
        self.refigure_morale(r, true);
        // It keeps the truck's number rather than taking one.
        self.push_buildings(std::slice::from_ref(&building), false);
        self.buildings[b].number = self.organizations[r].number;
        log::debug!(
            "{} {} unpacking into {}",
            self.organizations[r].template,
            truck_id,
            building.template
        );
        self.buildings[b].unpacked_from = Some(r);
        self.empty_hangar(crate::Target::Building(b));
        let now = unpacks.seconds;
        self.buildings[b].unpacking = Some((self.time, self.time + now));
    }

    /// Calls off the organization at `r`'s unpacking, telling its player it
    /// can't.
    fn cannot_unpack(&mut self, r: usize) {
        let organization = &mut self.organizations[r];
        (organization.task.unpack_at, organization.task.unpack_again) = (None, None);
        let player = organization.owner;
        self.notices.push(Notice::CannotUnpack {
            player,
            organization: r,
        });
    }

    /// Where something of `template` put down at `at` stands: at the
    /// nearest half tile if it's tile-locked, which is also where it needs
    /// room ([objects#room-at-snapped-spot]).
    ///
    /// [objects#room-at-snapped-spot]: ../../../docs/spec/objects.toml
    pub(crate) fn stood_at(&self, template: &tgdata::Id, at: [f32; 2]) -> [f32; 2] {
        match self.rules.tile_locked.contains(template) {
            true => tgmap::snap_to_half_tiles(at),
            false => at,
        }
    }

    /// Sets `building` where it [stands](World::stood_at) put down at `at`,
    /// facing `facing`, its footprint with it and blocking the ground there.
    pub(crate) fn set_down(
        &mut self,
        building: &mut tgmap::Building,
        at: [f32; 2],
        facing: [f32; 2],
    ) {
        let at = self.stood_at(&building.template, at);
        (building.position, building.facing) = (at, facing);
        if let Some(o) = &mut building.obstacle {
            (o.position, o.facing) = (at, facing);
            self.pathing.block(o);
        }
    }

    /// Takes away for good the scenery whose shape overlaps `footprint`, a
    /// building's as it goes up.
    pub(crate) fn clear_under(&mut self, footprint: &Obstacle) {
        let cleared = &mut self.cleared;
        self.clearable.retain(|(id, shape)| {
            let under = shape.overlaps(footprint);
            if under {
                cleared.push(*id);
            }
            !under
        });
    }

    /// Takes a building that's done packing off the map, putting out what
    /// it packs into where it stood, with the share of health it had.
    fn pack_up(&mut self, b: usize) {
        let share = self.health_share(crate::Target::Building(b));
        let building = &mut self.buildings[b];
        building.packing = None;
        if !building.standing() {
            return;
        }
        let Some(packs) = self.rules.packing.get(&building.template).cloned() else {
            return;
        };
        log::debug!("{} {} packed up", building.template, building.id);
        // One that can have no health packs into a whole truck.
        let share = share.unwrap_or(1.0);
        let at = building.position;
        let owner = building.owner;
        // Its ground is free for its truck, but its outline stays its own.
        if let Some(o) = building.obstacle.clone() {
            self.pathing.unblock(&o);
        }
        let (id, organization) = (building.id, building.organization.clone());
        let from = building.unpacked_from;
        let stand = [at[0] + packs.offset[0], at[1] + packs.offset[1]];
        // A truck that unpacked here comes back, in its organization, to
        // whoever holds the building now.
        let r = match from {
            Some(r) => {
                self.return_truck(r, stand, packs.facing);
                self.organizations[r].owner = owner;
                r
            }
            None => {
                let within = organization.map(|o| *o);
                let mut truck = self.truck_of(packs.truck, id, within);
                truck.owner = owner;
                truck.place(stand, packs.facing);
                // It keeps the building's number rather than taking one.
                let r = self.push_organization(&truck, false);
                self.organizations[r].number = self.buildings[b].number;
                r
            }
        };
        // The truck carries the building's share of health for it, and is
        // whole itself.
        self.organizations[r].packed_health = share;
        for u in self.organizations[r].units.clone() {
            let full = self.max_health(u);
            let unit = &mut self.units[u];
            if unit.alive() && unit.fighter.is_some() {
                unit.health = full;
            }
        }
        self.buildings[b].state = State::Packed(self.time, r);
        // A truck keeps no stock.
        self.empty_hangar(crate::Target::Building(b));
    }

    /// `truck`, as a building with id `id` packs into it, in `within`, the
    /// organization a map stores the building in, if any.
    fn truck_of(
        &mut self,
        mut truck: tgmap::Organization,
        id: u32,
        within: Option<tgmap::Organization>,
    ) -> tgmap::Organization {
        // It hands the truck its id.
        match truck.lone() {
            true => truck.renumber(id),
            // A truck that's an organization takes the id itself, its
            // members new ones.
            false => {
                let first = self.take_ids(truck.members.len() as u32);
                for (m, id) in truck.members.iter_mut().zip(first..) {
                    m.id = id;
                }
                truck.id = id;
            }
        }
        if let Some(mut within) = within {
            within.members = std::mem::take(&mut truck.members);
            within.unpacks = truck.unpacks.take();
            truck = within;
        }
        truck
    }

    /// Stands each building a map stores in an organization, as a Division
    /// HQ's, in a regiment of that organization, as if its truck had just
    /// unpacked there: the regiment a commissioned HQ would be
    /// (`buildings#map-stored-hq`).
    pub(crate) fn raise_stored_organizations(&mut self) {
        for b in 0..self.buildings.len() {
            let building = &self.buildings[b];
            let Some(within) = building.organization.as_deref().cloned() else {
                continue;
            };
            let Some(packs) = self.rules.packing.get(&building.template).cloned() else {
                continue;
            };
            let (id, owner, at) = (building.id, building.owner, building.position);
            let stand = [at[0] + packs.offset[0], at[1] + packs.offset[1]];
            let (stood, facing) = (within.position.unwrap_or(stand), within.facing);
            let mut regiment = self.truck_of(packs.truck, id, Some(within));
            regiment.owner = owner;
            regiment.place(stood, facing);
            let r = self.push_organization(&regiment, false);
            self.organizations[r].number = self.buildings[b].number;
            for u in self.organizations[r].units.clone() {
                self.units[u].left = Some(Left::Unpacked(self.time));
            }
            self.organizations[r].unpacked_into = Some(b);
            // It keeps the share of morale the map gives it.
            self.refigure_morale(r, false);
            let building = &mut self.buildings[b];
            building.unpacked_from = Some(r);
            building.organization = None;
        }
    }

    /// Puts the members of an organization that unpacked back on the map, in
    /// its formation around `position` facing `facing`, as if just made:
    /// it keeps only its ids and place.
    fn return_truck(&mut self, organization: usize, position: [f32; 2], facing: [f32; 2]) {
        let r = &mut self.organizations[organization];
        r.unpacked_into = None;
        r.take_order(Order::Move);
        r.engaged.clear();
        r.position = position;
        r.facing = facing;
        let offsets: Vec<[f32; 2]> = (0..r.offsets().len()).map(|p| r.offset_of(p)).collect();
        for (&u, &offset) in r.units.iter().zip(&offsets) {
            let unit = &mut self.units[u];
            if !matches!(unit.left, Some(Left::Unpacked(_))) {
                continue;
            }
            unit.left = None;
            unit.stand_at(tgmap::from_local(position, facing, offset), facing);
        }
        // Its leader is back afresh, and its morale with it.
        self.refigure_morale(organization, true);
    }
}

#[cfg(test)]
mod tests {

    use crate::testing::*;
    use std::collections::HashSet;

    use tgdata::{Id, Shape};
    use tgmap::{Domain, Obstacle, Tile};

    use crate::{Command, Notice, Refused, State, World};

    #[test]
    fn a_division_hq_a_map_stores_stands_unpacked_in_its_own_regiment() {
        let mut w = economy();
        let r = stored_hq(&mut w);
        let regiment = &w.organizations[r];
        assert_eq!(
            (regiment.id, regiment.template.as_str()),
            (7000, "regiment_hq_unpacked")
        );
        assert_eq!(w.unpacked_hq(r), Some(0));
        assert!(w.buildings[0].organization.is_none());
        // Its truck is off the map until it packs, then back in it.
        assert_eq!(w.survivors(r).count(), 0);
        let owner = w.buildings[0].owner;
        w.apply(owner, Command::Pack { building: 0 }).unwrap();
        run_until(&mut w, 30.0, |w| w.survivors(r).count() > 0);
        assert_eq!(
            w.organizations[r].template,
            Id::from("regiment_hq_unpacked")
        );
        assert_eq!(w.organizations[r].unpacked_into, None);
    }

    #[test]
    fn a_stored_division_hqs_regiment_keeps_what_the_map_gives_it() {
        let mut w = economy();
        w.rules.numbered = HashSet::from([Id::from("regiment_hq_unpacked")]);
        let levels = tgdata::Levels {
            levels: vec![tgdata::Level {
                required: 0.0,
                property: "recruit".into(),
            }],
            fake_value: None,
        };
        (w.rules.experience_levels).insert("regiment_hq_unpacked".into(), levels);
        let at = w.buildings[0].position;
        let r = stored_hq_as(&mut w, |o| {
            o.position = Some([at[0] - 0.25, at[1]]);
            o.facing = [-0.6, 0.8];
            o.experience = 1.75;
        });
        let regiment = &w.organizations[r];
        assert_eq!(regiment.position, [at[0] - 0.25, at[1]]);
        assert_eq!(w.saved_regiment_position(r), regiment.position);
        assert!(near(regiment.facing, [-0.6, 0.8]));
        assert_eq!(regiment.experience, 1.75);
        // Its building stays where it is.
        assert_eq!(w.buildings[0].position, at);
    }

    /// Player 1's [`truck`], made as `tweak` has it, numbered from 9 and
    /// put at 30,30 facing +y.
    fn placed_truck(w: &mut World, tweak: impl FnOnce(&mut tgmap::Organization)) -> usize {
        let mut t = truck();
        t.owner = 1;
        tweak(&mut t);
        t.renumber(9);
        t.place([30.0, 30.0], [0.0, 1.0]);
        w.add_organization(&t)
    }

    /// What player 1 is told when its organization at `r` can't unpack.
    fn cannot(r: usize) -> Notice {
        Notice::CannotUnpack {
            player: 1,
            organization: r,
        }
    }

    /// An organization of one truck.
    fn convoy() -> tgmap::Organization {
        tgmap::Organization {
            hq: None,
            template: "convoy".into(),
            ..truck()
        }
    }

    #[test]
    fn trucks_unpack_where_theres_room_once_there() {
        let mut w = headquarters();
        let r = placed_truck(&mut w, |_| {});
        // Over the HQ, too close beside it, and over the map's edge.
        assert!(!aims(&w, r, [22.0, 22.0], NORTH));
        assert!(!aims(&w, r, [28.0, 20.0], NORTH));
        assert!(!aims(&w, r, [78.0, 30.0], NORTH));
        assert_eq!(
            w.apply(
                2,
                crate::Command::Unpack {
                    organization: r,
                    at: [30.0, 40.0],
                    facing: NORTH
                }
            ),
            Err(Refused::NotYours)
        );
        assert_eq!(
            w.apply(
                1,
                crate::Command::Unpack {
                    organization: r,
                    at: [30.2, 39.6],
                    facing: NORTH
                }
            ),
            Ok(())
        );
        run(&mut w, 3.0);
        assert!(w.units[0].alive());
        assert_eq!(w.buildings.len(), 1);
        run(&mut w, 1.5);
        assert!(!w.units[0].alive());
        assert!(w.units[0].died.is_none());
        assert!(w.destroyed(r));
        let depot = &w.buildings[1];
        assert_eq!((depot.template.as_str(), depot.owner), ("depot", 1));
        // It takes over the truck's id.
        assert_eq!(depot.id, 9);
        // Where it was sent, not rounded to whole units.
        assert!(
            crate::distance(depot.position, [30.2, 39.6]) < 0.1,
            "{:?}",
            depot.position
        );
        let (from, to) = depot.unpacking.unwrap();
        assert_eq!(to - from, 7.0);
        assert!(!w.pathing.passable(Tile::new(15, 20), Domain::Land));
        run(&mut w, 7.0);
        assert!(w.buildings[1].unpacking.is_none());
    }

    #[test]
    fn a_trigger_unpacking_where_theres_no_room_drives_there_and_gives_up() {
        let mut w = headquarters();
        let r = placed_truck(&mut w, |_| {});
        let at = crate::scripted::Aim::At([28.0, 20.0]);
        let truck = crate::targets::Thing::Organization(r);
        assert!(w.order_by_trigger(truck, crate::scripted::ScriptCommand::Unpack, at));
        assert!(w.underway(r));
        run(&mut w, 10.0);
        assert!(w.notices.contains(&cannot(r)));
        assert!(w.units[0].alive());
        assert_eq!(w.buildings.len(), 1);
        assert!(w.units[0].position[1] < 25.0);
        // A person's aim there is refused at the click.
        assert!(!aims(&w, r, [28.0, 20.0], NORTH));
    }

    /// [`placed_truck`] unpacking into a tile-locked 10 by 10 HQ, with a
    /// bunker of player 1's at 35,51, as Allied mission 2 has them.
    fn beside_a_bunker(regiment: bool) -> (World, usize) {
        let mut w = open_ground();
        w.rules.tile_locked.insert(Id::from("depot"));
        let mut bunker = building(40, 1, [35.0, 51.0]);
        let o = bunker.obstacle.as_mut().unwrap();
        o.shape = Shape::Circle { radius: 2.0 };
        o.soft = Shape::Circle { radius: 2.1 };
        w.add_buildings(&[bunker]);
        let square = |side| Shape::Rect {
            width: side,
            height: side,
        };
        let r = placed_truck(&mut w, |t| {
            if regiment {
                t.template = "regiment_hq".into();
            }
            let unpacks = t.unpacks.as_mut().unwrap();
            unpacks.building.obstacle.as_mut().unwrap().shape = square(10.0);
            unpacks.room = square(14.0);
        });
        (w, r)
    }

    #[test]
    fn a_tile_locked_building_unpacks_where_its_half_tile_has_room() {
        // `objects#room-at-snapped-spot`: off the grid the bunker is
        // nearer than the room kept round it, at 42,42 just clear.
        for regiment in [false, true] {
            let (mut w, r) = beside_a_bunker(regiment);
            let at = [41.945217, 42.2665];
            assert!(aims(&w, r, at, NORTH));
            w.apply(1, unpack(r, at)).unwrap();
            run(&mut w, 15.0);
            assert!(!w.notices.contains(&cannot(r)));
            let hq = &w.buildings[1];
            assert_eq!(hq.position, [42.0, 42.0]);
            assert_eq!(hq.obstacle.as_ref().unwrap().position, [42.0, 42.0]);
        }
    }

    #[test]
    fn a_tile_locked_building_doesnt_unpack_where_its_half_tile_has_no_room() {
        let (mut w, r) = beside_a_bunker(false);
        assert!(!aims(&w, r, [42.0, 42.6], NORTH));
        let truck = crate::targets::Thing::Organization(r);
        let at = crate::scripted::Aim::At([42.0, 42.6]);
        assert!(w.order_by_trigger(truck, crate::scripted::ScriptCommand::Unpack, at));
        run(&mut w, 15.0);
        assert!(w.notices.contains(&cannot(r)));
        assert_eq!(w.buildings.len(), 1);
    }

    #[test]
    fn unpacking_clears_the_scenery_under_the_building() {
        let mut w = headquarters();
        let tree = |at: [f32; 2]| Obstacle {
            position: at,
            facing: NORTH,
            shape: Shape::Circle { radius: 0.2 },
            soft: Shape::Circle { radius: 0.5 },
        };
        // The depot will cover 26 to 34 across: one tree stands within it,
        // one reaches into its edge, one is just clear of it though within
        // the room it needs, and one is further off.
        w.clearable = vec![
            (50, tree([31.0, 41.0])),
            (51, tree([34.1, 40.0])),
            (52, tree([34.3, 40.0])),
            (53, tree([40.0, 40.0])),
        ];
        let r = placed_truck(&mut w, |_| {});
        // The trees don't stand in its way.
        w.apply(
            1,
            crate::Command::Unpack {
                organization: r,
                at: [30.0, 40.0],
                facing: NORTH,
            },
        )
        .unwrap();
        run(&mut w, 2.0);
        assert!(w.cleared.is_empty());
        run(&mut w, 2.5);
        assert_eq!(w.buildings.len(), 2);
        assert_eq!(w.cleared, [50, 51]);
        let ids: Vec<u32> = w.clearable.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, [52, 53]);
    }

    #[test]
    fn trucks_that_turn_over_time_unpack_behind_and_beside_themselves() {
        for at in [[30.0, 24.0], [34.0, 30.0], [27.0, 31.0]] {
            let mut w = open_ground();
            let r = placed_truck(&mut w, |t| {
                // Round a radius of 3, as the game's trucks turn.
                t.members[0].turn_rate = 1.0;
            });
            w.apply(
                1,
                crate::Command::Unpack {
                    organization: r,
                    at,
                    facing: NORTH,
                },
            )
            .unwrap();
            run(&mut w, 20.0);
            assert_eq!(w.buildings.len(), 1, "{at:?}: {:?}", w.units[0].position);
            // Where it stopped, within a tenth of where it was sent.
            assert!(crate::within(
                w.buildings[0].position,
                at,
                crate::EXACT_REACH
            ));
            assert_eq!(w.buildings[0].position, w.units[0].position);
        }
    }

    /// A truck sent to unpack at 30,40 from 30,30, where something goes up
    /// before it gets there; in a regiment of its own if `regiment`.
    fn left_no_room(regiment: bool) -> (World, usize) {
        let mut w = headquarters();
        let r = placed_truck(&mut w, |t| {
            if regiment {
                t.template = "regiment_hq".into();
            }
        });
        w.apply(
            1,
            crate::Command::Unpack {
                organization: r,
                at: [30.0, 40.0],
                facing: NORTH,
            },
        )
        .unwrap();
        w.add_buildings(&[building(40, 1, [30.0, 40.0])]);
        (w, r)
    }

    /// Whether player 1 may aim the organization at `r` to unpack at `at`
    /// facing `facing`.
    fn aims(w: &World, r: usize, at: [f32; 2], facing: [f32; 2]) -> bool {
        let unpacks = w.organizations[r].unpacks.as_ref().unwrap();
        w.room_to_aim_unpack(1, unpacks, at, facing)
    }

    /// Has player 2's truck stand at `at`, returning its unit.
    fn stood_on(w: &mut World, at: [f32; 2]) -> usize {
        let mut t = truck();
        t.owner = 2;
        t.renumber(20);
        t.place(at, NORTH);
        let r = w.add_organization(&t);
        let u = w.organizations[r].units[0];
        w.units[u].shape = Some(tgdata::Shape::Circle { radius: 1.0 });
        u
    }

    #[test]
    fn only_enemy_units_in_sight_refuse_an_unpacks_aim() {
        let mut w = headquarters();
        let r = placed_truck(&mut w, |_| {});
        let aims = |w: &World, at| aims(w, r, at, NORTH);
        w.units[0].shape = Some(tgdata::Shape::Circle { radius: 1.0 });
        // Onto the truck itself.
        assert!(aims(&w, [30.0, 30.0]));
        let u = stood_on(&mut w, [30.0, 40.0]);
        assert_eq!(w.sides.relation(1, 2), crate::Relation::Enemy);
        assert!(w.sees_units(1)[u]);
        assert!(!aims(&w, [30.0, 40.0]));
        // Nor when it's an ally's.
        w.sides.players[0].relations[1] = crate::Relation::Ally;
        assert!(aims(&w, [30.0, 40.0]));
    }

    #[test]
    fn units_on_the_spot_dont_stop_a_truck_unpacking_there() {
        let mut w = headquarters();
        let r = placed_truck(&mut w, |_| {});
        let unpack = crate::Command::Unpack {
            organization: r,
            at: [30.0, 40.0],
            facing: NORTH,
        };
        w.apply(1, unpack).unwrap();
        // An enemy's, come since the order.
        stood_on(&mut w, [30.0, 40.0]);
        run(&mut w, 5.0);
        assert!(w.destroyed(r));
        assert_eq!(w.buildings.len(), 2);
        assert!(!w.notices.contains(&cannot(r)));
    }

    #[test]
    fn regiments_left_no_room_ask_twice_then_say_they_cant_unpack() {
        let (mut w, r) = left_no_room(true);
        assert!(!w.lone(r));
        let mut stopped = None;
        while w.organizations[r].task.unpack_at.is_some() {
            w.tick();
            if stopped.is_none() && !w.underway(r) && w.organizations[r].route_end.is_none() {
                stopped = Some(w.time);
            }
            // At its spot it takes no orders, nor can it be disbanded.
            if w.organizations[r].task.unpack_again.is_some() {
                assert_eq!(
                    w.check(1, &Command::Stop { organization: r }),
                    Err(Refused::NotYours)
                );
                let disband = Command::Disband { organization: r };
                assert_eq!(w.check(1, &disband), Err(Refused::NotYours));
            }
            assert!(w.time < 200.0 * crate::TICK);
        }
        // Told as it stops and again a look later, it says so at the look
        // after that.
        let waited = w.time - stopped.unwrap();
        assert_eq!(waited, 2.0);
        assert!(w.units[0].alive() && w.commands(1, r));
        let told = cannot(r);
        assert_eq!(w.notices, [told]);
    }

    #[test]
    fn lone_trucks_left_no_room_say_they_cant_unpack_at_once() {
        let (mut w, r) = left_no_room(false);
        assert!(w.lone(r));
        while w.organizations[r].task.unpack_at.is_some() {
            // It isn't told twice.
            assert!(w.organizations[r].task.unpack_again.is_none());
            w.tick();
            assert!(w.time < 200.0 * crate::TICK);
        }
        assert!(w.units[0].alive());
        let told = cannot(r);
        assert_eq!(w.notices, [told]);
    }

    #[test]
    fn a_regiment_whose_move_to_unpack_fails_says_it_cannot_unpack() {
        let mut w = headquarters();
        // Water right across, between it and where it's sent.
        for x in 0..40 {
            w.pathing.set(Tile::new(x, 16), Domain::Naval);
        }
        w.rules.terrain_rules.areas = true;
        let r = placed_truck(&mut w, |t| t.template = "regiment_hq".into());
        w.apply(
            1,
            crate::Command::Unpack {
                organization: r,
                at: [30.0, 40.0],
                facing: NORTH,
            },
        )
        .unwrap();
        run(&mut w, 2.0);
        assert!(w.organizations[r].task.unpack_at.is_none());
        assert_eq!(w.buildings.len(), 1);
        let told = cannot(r);
        assert_eq!(w.notices, [told]);
    }

    #[test]
    fn lone_trucks_stopped_short_of_their_spot_say_they_cant_unpack() {
        let mut w = headquarters();
        let r = placed_truck(&mut w, |_| {});
        // 0.3 off where it was to stop: near, but not right there.
        w.organizations[r].task.unpack_at = Some(([30.0, 30.3], NORTH));
        w.tick();
        assert!(w.organizations[r].task.unpack_at.is_none() && w.buildings.len() == 1);
        let told = cannot(r);
        assert_eq!(w.notices, [told]);
    }

    #[test]
    fn a_regiment_with_its_primary_slot_empty_unpacks_nothing_and_says_so_at_once() {
        let mut w = headquarters();
        let r = placed_truck(&mut w, |t| {
            (t.template, t.primary) = ("regiment_hq".into(), None);
        });
        w.apply(
            1,
            crate::Command::Unpack {
                organization: r,
                at: [30.0, 34.0],
                facing: NORTH,
            },
        )
        .unwrap();
        let mut asked = false;
        while w.organizations[r].task.unpack_at.is_some() {
            w.tick();
            asked |= w.organizations[r].task.unpack_again.is_some();
            assert!(w.time < 100.0 * crate::TICK);
        }
        assert!(!asked && w.buildings.len() == 1 && w.units[0].alive());
        let told = cannot(r);
        assert_eq!(w.notices, [told]);
    }

    #[test]
    fn other_orders_call_off_unpacking() {
        let mut w = headquarters();
        let r = owned_truck(&mut w, 1, [30.0, 30.0]);
        w.apply(1, unpack(r, [30.0, 40.0])).unwrap();
        run(&mut w, 1.0);
        // On its way it takes every order, being disbanded among them.
        let disband = Command::Disband { organization: r };
        assert_eq!(w.check(1, &disband), Ok(()));
        w.apply(1, Command::Stop { organization: r }).unwrap();
        run(&mut w, 5.0);
        assert!(w.units[0].alive());
        assert_eq!(w.buildings.len(), 1);
    }

    #[test]
    fn trucks_unpack_facing_the_way_theyre_told() {
        let mut w = headquarters();
        let mut t = truck();
        t.owner = 1;
        let unpacks = t.unpacks.as_mut().unwrap();
        let long = Shape::Rect {
            width: 4.0,
            height: 16.0,
        };
        let obstacle = unpacks.building.obstacle.as_mut().unwrap();
        (obstacle.shape, obstacle.soft) = (long, long);
        unpacks.room = Shape::Rect {
            width: 4.0,
            height: 20.0,
        };
        t.place([30.0, 60.0], [0.0, 1.0]);
        let r = w.add_organization(&t);
        // Long side north to south it would reach the map's edge; east to
        // west it fits.
        assert!(!aims(&w, r, [30.0, 70.0], NORTH));
        assert_eq!(
            w.apply(
                1,
                crate::Command::Unpack {
                    organization: r,
                    at: [30.0, 70.0],
                    facing: [2.0, 0.0]
                }
            ),
            Ok(())
        );
        run(&mut w, 5.0);
        let depot = &w.buildings[1];
        assert_eq!(depot.facing, [1.0, 0.0]);
        assert_eq!(depot.obstacle.as_ref().unwrap().facing, [1.0, 0.0]);
        assert!(!w.pathing.passable(Tile::new(12, 35), Domain::Land));
        assert!(w.pathing.passable(Tile::new(15, 32), Domain::Land));
    }

    #[test]
    fn buildings_pack_back_into_their_place_in_an_organization() {
        let mut w = headquarters();
        w.rules.packing.insert("depot".into(), packs());
        let mut c = convoy();
        c.owner = 1;
        c.renumber(30);
        c.place([30.0, 30.0], [0.0, 1.0]);
        let r = w.add_organization(&c);
        let u = w.organizations[r].units[0];
        w.apply(1, unpack(r, [30.0, 40.0])).unwrap();
        run(&mut w, 13.0);
        let depot = w.organizations[r].unpacked_into.unwrap();
        assert_eq!(w.buildings[depot].id, 31);
        w.buildings[depot].health *= 0.8;
        w.apply(1, Command::Pack { building: depot }).unwrap();
        run(&mut w, 7.1);
        let State::Packed(_, packed) = w.buildings[depot].state else {
            panic!("not packed: {:?}", w.buildings[depot].state);
        };
        // The same organization and truck, back where the depot stood.
        assert_eq!(packed, r);
        assert_eq!((w.organizations.len(), w.units.len()), (1, 1));
        let organization = &w.organizations[r];
        assert_eq!(
            (organization.id, organization.template.as_str()),
            (30, "convoy")
        );
        assert_eq!(organization.unpacked_into, None);
        assert!(!w.destroyed(r));
        assert_eq!(w.units[u].id, 31);
        assert!(near(w.units[u].position, [30.0, 40.0]));
        assert!(near(w.units[u].facing, [1.0, 0.0]));
        // The truck is whole, carrying the depot's share of health for it.
        assert!((w.units[u].health - 100.0).abs() < 1e-3);
        assert!((w.organizations[r].packed_health - 0.8).abs() < 1e-6);
        // What befalls the truck doesn't reach the depot it unpacks into.
        w.units[u].health = 30.0;
        w.apply(1, unpack(r, [30.0, 60.0])).unwrap();
        run(&mut w, 15.0);
        assert_eq!(w.organizations[r].unpacked_into, Some(2));
        let share = w.health_share(crate::Target::Building(2)).unwrap();
        assert!((share - 0.8).abs() < 1e-6);
    }

    /// Player 1's [`convoy`], numbered from 30, unpacked into its depot,
    /// which it gives.
    fn unpacked_convoy(w: &mut World) -> (usize, usize) {
        w.rules.packing.insert("depot".into(), packs());
        let mut c = convoy();
        c.owner = 1;
        c.renumber(30);
        c.place([30.0, 30.0], [0.0, 1.0]);
        let r = w.add_organization(&c);
        w.apply(1, unpack(r, [30.0, 40.0])).unwrap();
        run(w, 13.0);
        (r, w.organizations[r].unpacked_into.unwrap())
    }

    #[test]
    fn buildings_of_regiments_that_take_no_orders_dont_pack() {
        let mut w = headquarters();
        let (r, depot) = unpacked_convoy(&mut w);
        let pack = Command::Pack { building: depot };
        assert_eq!(w.check(1, &pack), Ok(()));
        w.organizations[r].mind = crate::Mind::Exhausted;
        assert_eq!(w.check(1, &pack), Err(Refused::Exhausted));
    }

    #[test]
    fn an_unpacked_regiments_building_has_its_level() {
        let mut w = headquarters();
        let level = |n: usize, required: f32| tgdata::Level {
            required,
            property: Id::from(format!("convoy_level_{n}")),
        };
        let levels = tgdata::Levels {
            levels: vec![level(0, 0.0), level(1, 10.0)],
            fake_value: None,
        };
        w.rules.experience_levels.insert("convoy".into(), levels);
        let veteran = tgdata::CombatEffect {
            defense: 3.0,
            health: 0.5,
            ..Default::default()
        };
        (w.rules.combat_effects).insert("convoy_level_1".into(), veteran);
        let (r, depot) = unpacked_convoy(&mut w);
        let full = w.building_max_health(depot);
        w.gain_experience(r, 10.0);
        run(&mut w, 0.1);
        assert_eq!(w.building_boost(depot).defense, 3.0);
        assert!((w.building_max_health(depot) - full * 1.5).abs() < 1e-3);
    }

    #[test]
    fn a_building_unpacked_from_a_regiment_hits_with_its_easing_efficiency() {
        let mut w = headquarters();
        let mut c = convoy();
        c.owner = 1;
        c.renumber(30);
        c.place([30.0, 30.0], [0.0, 1.0]);
        let r = w.add_organization(&c);
        w.apply(1, unpack(r, [30.0, 40.0])).unwrap();
        run(&mut w, 13.0);
        let depot = crate::Target::Building(w.organizations[r].unpacked_into.unwrap());
        w.organizations[r].efficiency = 0.4;
        assert_eq!(w.efficiency(Some(depot)), 0.4);
        // Still a member, so the regiment's goes on rising to full.
        run(&mut w, 2.0);
        let e = w.efficiency(Some(depot));
        assert!(e > 0.4 && e == w.organizations[r].efficiency, "{e}");
    }

    #[test]
    fn captured_buildings_pack_into_trucks_for_their_new_owner() {
        let mut w = headquarters();
        w.rules.packing.insert("depot".into(), packs());
        let r = owned_truck(&mut w, 1, [30.0, 30.0]);
        w.apply(1, unpack(r, [30.0, 40.0])).unwrap();
        run(&mut w, 11.5);
        let depot = w.organizations[r].unpacked_into.unwrap();
        w.change_hands(depot, 2);
        w.apply(2, Command::Pack { building: depot }).unwrap();
        run(&mut w, 7.1);
        assert!(matches!(w.buildings[depot].state, State::Packed(_, p) if p == r));
        assert_eq!(w.organizations[r].owner, 2);
    }

    #[test]
    fn buildings_a_map_has_pack_into_their_place_there() {
        let mut w = headquarters();
        w.rules.packing.insert("depot".into(), packs());
        let depot = |id, x| {
            let mut depot = truck().unpacks.unwrap().building;
            (depot.id, depot.owner, depot.position) = (id, 1, [x, 40.0]);
            depot.obstacle.as_mut().unwrap().position = depot.position;
            depot
        };
        // One standing in an organization, with another member beside it,
        // and one on its own.
        let mut within = depot(41, 30.0);
        within.organization = Some(Box::new(tgmap::Organization {
            hq: None,
            id: 40,
            template: "hq_unpacked".into(),
            members: Vec::new(),
            ..convoy()
        }));
        w.rules.numbered = HashSet::from([Id::from("hq_unpacked")]);
        w.add_buildings(&[within, depot(50, 60.0)]);
        assert_eq!(
            (w.buildings[1].number, w.buildings[2].number),
            (Some(1), None)
        );
        for b in [1, 2] {
            w.apply(1, Command::Pack { building: b }).unwrap();
        }
        run(&mut w, 7.1);
        let packed = |b: usize| match w.buildings[b].state {
            State::Packed(_, r) => &w.organizations[r],
            ref state => panic!("not packed: {state:?}"),
        };
        // The truck takes the building's id and place in the organization,
        // which keeps its own.
        let r = packed(1);
        assert_eq!((r.id, r.template.as_str(), r.owner), (40, "hq_unpacked", 1));
        // It keeps the building's number rather than taking the next.
        assert_eq!(r.number, Some(1));
        assert_eq!(w.units[r.units[0]].id, 41);
        assert!(near(w.units[r.units[0]].position, [30.0, 40.0]));
        assert!(r.unpacks.is_some());
        // Alone it packs into a lone truck under its id.
        let r = packed(2);
        assert_eq!((r.id, r.template.as_str()), (50, "truck"));
        assert_eq!(w.units[r.units[0]].id, 50);
        assert_eq!(w.organizations.len(), 2);
    }

    #[test]
    fn buildings_pack_back_into_their_trucks() {
        let mut w = headquarters();
        w.rules.packing.insert("depot".into(), packs());
        w.rules.numbered = HashSet::from([Id::from("truck")]);
        owned_truck(&mut w, 1, [30.0, 30.0]);
        let r = owned_truck(&mut w, 1, [30.0, 30.0]);
        assert_eq!(w.organizations[r].number, Some(2));
        w.apply(1, unpack(r, [30.0, 40.0])).unwrap();
        run(&mut w, 4.5);
        let depot = w.organizations[r].unpacked_into.unwrap();
        // The building is the truck to the player, number and all.
        assert_eq!(w.buildings[depot].number, Some(2));
        // Not while it's unpacking, nor someone else's, nor what packs to
        // nothing.
        assert_eq!(w.order_pack(1, depot), Err(Refused::Unable));
        // Nor does what it unpacked from take orders until it's done.
        assert!(w.unpacking(r) && !w.commands(1, r));
        run(&mut w, 7.0);
        assert!(!w.unpacking(r));
        assert_eq!(w.order_pack(2, depot), Err(Refused::NotYours));
        assert_eq!(w.order_pack(1, 0), Err(Refused::Unable));
        let full = w.buildings[depot].health;
        w.buildings[depot].health = full * 0.5;
        assert_eq!(w.order_pack(1, depot), Err(Refused::Unable));
        w.buildings[depot].health = full * 0.8;
        let research = tgdata::Research {
            technology: "tech".into(),
            grant: tgdata::Grant::Side,
            seconds: 1.0,
            cost: Default::default(),
            structures: Vec::new(),
            structures_any: false,
            properties: Vec::new(),
            properties_any: false,
        };
        (w.buildings[depot].queue).push_back(crate::Commission::of(
            crate::Work::Research(research),
            1.0,
            crate::TICK,
        ));
        assert_eq!(w.order_pack(1, depot), Err(Refused::Unable));
        w.buildings[depot].queue.clear();
        w.apply(1, Command::Pack { building: depot }).unwrap();
        run(&mut w, 6.9);
        assert!(w.buildings[depot].standing());
        assert!(!w.pathing.passable(Tile::new(15, 20), Domain::Land));
        run(&mut w, 0.2);
        let State::Packed(_, packed) = w.buildings[depot].state else {
            panic!("not packed: {:?}", w.buildings[depot].state);
        };
        assert!(w.buildings[depot].gone());
        assert!(w.pathing.passable(Tile::new(15, 20), Domain::Land));
        // A lone truck's building stands in no organization, so packs into
        // a lone truck: the one it unpacked from, under its old id.
        assert_eq!(packed, r);
        assert_eq!(w.organizations.len(), 2);
        assert_eq!(w.organizations[packed].template.as_str(), "truck");
        assert_eq!(w.organizations[packed].number, Some(2));
        let u = w.organizations[packed].units[0];
        assert_eq!(w.organizations[packed].owner, 1);
        assert!(near(w.units[u].position, [30.0, 40.0]));
        assert!(near(w.units[u].facing, [1.0, 0.0]));
        assert!((w.units[u].health - 100.0).abs() < 1e-3);
        // And the truck can go and unpack again.
        w.apply(1, unpack(packed, [30.0, 60.0])).unwrap();
    }
}
