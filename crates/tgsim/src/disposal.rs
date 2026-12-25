//! Getting rid of what a side owns: disbanding organizations and trucks, and
//! selling buildings.

use crate::targets::Thing;
use crate::{Notice, Piece, Refused, State, World};

impl World {
    /// Whether an organization is a lone unit, as a depot's truck is,
    /// rather than one an organization template raises.
    pub fn lone(&self, organization: usize) -> bool {
        let r = &self.organizations[organization];
        matches!(&r.units[..], [u] if self.units[*u].template == r.template)
    }

    /// Whether the organization at `r` ranks with regiments in a
    /// selection: any regiment a player commands, and any lone unit one
    /// does whose template says so ([selection#kinds]).
    ///
    /// [selection#kinds]: ../../../docs/spec/selection.toml
    pub fn ranks_with_regiments(&self, r: usize) -> bool {
        let ranked = &self.rules.ranked_with_regiments;
        !self.uncommanded_organization(r)
            && (!self.lone(r) || ranked.contains(&self.organizations[r].template))
    }

    /// Whether no player commands the organization at `r`, even its owner:
    /// one marked so, or a lone unit whose template says so, that's on a
    /// delivery or a sortie, or that's still walking out of what made or
    /// brought it ([selection#uncommanded-things]).
    ///
    /// [selection#uncommanded-things]: ../../../docs/spec/selection.toml
    pub fn uncommanded_organization(&self, r: usize) -> bool {
        let organization = &self.organizations[r];
        if organization.uncommanded {
            return true;
        }
        let walking = |u: usize| self.units[u].moving() && self.units[u].walked_out_of.is_some();
        self.lone(r)
            && (self.rules.uncommanded.contains(&organization.template)
                || walking(organization.units[0])
                || self.ferrying(r)
                || self.flown(r))
    }

    /// Whether no player commands the building at `b`, even its owner
    /// ([selection#uncommanded-things]).
    ///
    /// [selection#uncommanded-things]: ../../../docs/spec/selection.toml
    pub fn uncommanded(&self, b: usize) -> bool {
        let building = &self.buildings[b];
        let alone = building.organization.is_none();
        building.uncommanded || (alone && self.rules.uncommanded.contains(&building.template))
    }

    /// Whether `player` may disband `organization` now. A lone unit can be
    /// disbanded even while it fights, unless it has a construction part as
    /// a battleship does; any other organization can't while it's engaged
    /// or attached to an HQ. Neither can while indispensable.
    pub fn may_disband(&self, player: u32, organization: usize) -> Result<(), Refused> {
        if let Some(b) = self.unpacked_hq(organization) {
            return self.may_disband_unpacked(player, organization, b);
        }
        self.may_command(player, organization)?;
        match self.disposable(organization) {
            true => Ok(()),
            false => Err(Refused::Unable),
        }
    }

    /// Whether nothing about `organization`, one on the map, rules out
    /// disbanding it, whoever may order it.
    pub(crate) fn disposable(&self, organization: usize) -> bool {
        let r = &self.organizations[organization];
        let lone = self.lone(organization);
        let fighting = !r.engaged.is_empty() || r.hq.is_some();
        let kept = match lone {
            true => self.not_disposable(Thing::Unit(r.units[0])),
            false => self.not_disposable(Thing::Organization(organization)),
        };
        (lone || !fighting) && !kept && self.disbands(organization)
    }

    /// Whether `organization` is ever offered Disband: anything but a lone
    /// unit with a construction part, such as a battleship
    /// ([buildings#lone-unit-disband]).
    ///
    /// [buildings#lone-unit-disband]: ../../../docs/spec/buildings.toml
    pub fn disbands(&self, organization: usize) -> bool {
        let r = &self.organizations[organization];
        !self.lone(organization)
            || !self
                .rules
                .constructed
                .contains(&self.units[r.units[0]].template)
    }

    /// The building of the regiment at `organization`, if it's an HQ
    /// regiment standing unpacked; a lone truck's building is in no
    /// regiment.
    pub fn unpacked_hq(&self, organization: usize) -> Option<usize> {
        let b = self.organizations[organization].unpacked_into?;
        (!self.lone(organization) && self.buildings[b].standing()).then_some(b)
    }

    /// The HQ regiment standing unpacked as the building at `b`, if it's
    /// one: [`World::unpacked_hq`] the other way round.
    pub fn hq_unpacked_as(&self, b: usize) -> Option<usize> {
        let organization = self.buildings[b].unpacked_from?;
        (self.unpacked_hq(organization) == Some(b)).then_some(organization)
    }

    /// Whether `player` may disband the HQ regiment at `organization`
    /// standing unpacked as the building at `b`: only while the building
    /// can't be sold instead, as under siege, and isn't packing or
    /// unpacking.
    fn may_disband_unpacked(
        &self,
        player: u32,
        organization: usize,
        b: usize,
    ) -> Result<(), Refused> {
        let building = self.standing_for(player, b)?;
        let r = &self.organizations[organization];
        if r.owner != player {
            return Err(Refused::NotYours);
        }
        let kept = self.not_disposable(Thing::Building(b))
            || self.not_disposable(Thing::Organization(organization));
        let sells = self.may_sell(player, b).is_ok();
        if building.busy() || sells || kept || !r.engaged.is_empty() {
            return Err(Refused::Unable);
        }
        Ok(())
    }

    /// Whether `t` holds a `NOT_DISPOSABLE` modifier, from its template,
    /// its side's technologies or what it, or the regiment a building
    /// stands as, has been given, which keeps it from
    /// being sold, packed or disbanded.
    pub(crate) fn not_disposable(&self, t: Thing) -> bool {
        let table = &self.rules.not_disposable;
        let Some((owner, template)) = self.owner_and_template(t) else {
            return false;
        };
        let requires: fn(&Vec<tgdata::Id>) -> &[tgdata::Id] = Vec::as_slice;
        let stood_as = match t {
            Thing::Building(b) => self.stood_as(b),
            _ => None,
        };
        let handed = stood_as.into_iter().flat_map(|r| self.handed_down(r));
        let held = self.held_by(t).iter().chain(handed);
        (self.bearing_with_own(table, requires, owner, template, held, &[t]))
            .next()
            .is_some()
    }

    /// Whether `player` may sell `building` now.
    pub fn may_sell(&self, player: u32, building: usize) -> Result<(), Refused> {
        let b = self.standing_for(player, building)?;
        let besieged = b.besieged.is_some() && !self.rules.economy.sell_under_siege;
        let kept = self.not_disposable(Thing::Building(building));
        if !self.sells(building) || b.busy() || besieged || kept {
            return Err(Refused::Unable);
        }
        Ok(())
    }

    /// Whether a building's template is one that can be sold.
    pub fn sells(&self, building: usize) -> bool {
        let template = &self.buildings[building].template;
        self.rules.sellable.contains(template)
    }

    /// The money a building sells for: a share of its own template's cost,
    /// whatever was paid for it, to the nearest whole amount.
    pub fn sale_value(&self, building: usize) -> f32 {
        let cost = self.site_cost(&self.buildings[building].template);
        (cost * self.rules.economy.sell_factor).round()
    }

    /// Takes an organization's members off the map at once, without their
    /// dying. A lone unit just goes; for any other organization, its owner
    /// is told it's destroyed, as are enemies who see it.
    pub(crate) fn disband(&mut self, organization: usize) {
        if let Some(hq) = self.packed_hq(organization) {
            self.detach_all(hq);
        }
        // An unpacked HQ goes with its building, unpaid for.
        if let Some(b) = self.unpacked_hq(organization) {
            self.remove(b, State::Sold(self.time));
        }
        let now = self.time;
        for &u in &self.organizations[organization].units {
            self.units[u].disband(now);
        }
        let r = &mut self.organizations[organization];
        // Those still aboard what's bringing it are never made
        // ([deliveries#delivered-after-resigning]).
        //
        // [deliveries#delivered-after-resigning]: ../../../docs/spec/deliveries.toml
        if std::mem::take(&mut r.arriving) {
            for &u in &r.units {
                let unit = &mut self.units[u];
                if std::mem::take(&mut unit.awaited) {
                    unit.left = Some(crate::Left::Disbanded(now));
                }
            }
        }
        r.engaged.clear();
        r.task.guard = None;
        r.task.resume = None;
        if !self.lone(organization) {
            let owner = self.organizations[organization].owner;
            self.tell_destroyed(owner, Piece::Organization(organization));
        }
    }

    /// Pays a building's owner its sale value and takes it off the map
    /// without its being destroyed.
    pub(crate) fn sell(&mut self, building: usize) {
        self.pay_sale(building);
        self.remove(building, State::Sold(self.time));
    }

    /// Takes a building off the map for good, leaving it as `state`: its
    /// ground free again, with nothing queued, aimed at or besieging it,
    /// and no supply zone. An HQ loses its organizations.
    pub(crate) fn remove(&mut self, building: usize, state: State) {
        if let Some(hq) = self.hq_of(building) {
            self.detach_all(hq);
        }
        let b = &mut self.buildings[building];
        b.state = state;
        b.besieged = None;
        b.bombarded.clear();
        b.drop_aim();
        b.supply.zone = None;
        b.supply.laid = None;
        if let Some(o) = b.obstacle.take() {
            self.pathing.unblock(&o);
        }
        self.drop_queue(building);
    }

    /// Gives a building's owner what it sells for, and tells them.
    pub(crate) fn pay_sale(&mut self, building: usize) {
        let paid = self.sale_value(building);
        let player = self.buildings[building].owner;
        self.refund(player, paid);
        self.notices.push(Notice::Sold {
            player,
            building,
            paid,
        });
    }
}

#[cfg(test)]
mod tests {

    use crate::testing::*;

    use tgdata::Id;
    use tgmap::{Domain, Tile};

    use crate::{Command, Notice, Piece, Refused, State, World};

    /// [`economy`] with its house, building 0, selling for half its cost
    /// of 301 money and 40 ammo.
    fn market() -> World {
        let mut w = economy();
        w.rules.economies.get_mut(&Id::from("house")).unwrap().cost =
            amounts(&[("money", 301.0), ("ammo", 40.0)]);
        w.rules.sellable.insert(Id::from("house"));
        w.rules.economy.sell_factor = 0.5;
        w
    }

    #[test]
    fn a_lone_unit_whose_template_players_dont_command_takes_only_a_triggers_orders() {
        // `selection#uncommanded-things`
        let mut w = economy();
        let r = numbered_truck(&mut w, 20, 1, [30.0, 10.0]);
        assert!(w.lone(r) && w.commands(1, r));
        w.rules
            .uncommanded
            .insert(w.organizations[r].template.clone());
        assert!(w.uncommanded_organization(r) && !w.commands(1, r));
        let to = |to| Command::Move {
            organization: r,
            to,
            facing: None,
        };
        assert_eq!(w.check(1, &to([30.0, 14.0])), Err(Refused::NotYours));
        let disband = Command::Disband { organization: r };
        assert_eq!(w.check(1, &disband), Err(Refused::NotYours));
        // A trigger's reach it, one queued behind another included.
        by_trigger(&mut w, 1, to([30.0, 14.0]));
        let queued = Command::Queued {
            command: to([34.0, 14.0]).into(),
        };
        by_trigger(&mut w, 1, queued);
        run(&mut w, 20.0);
        let u = w.organizations[r].units[0];
        assert!(near(w.units[u].position, [34.0, 14.0]));
    }

    #[test]
    fn a_lone_unit_walking_out_takes_no_orders_till_its_there() {
        // `selection#uncommanded-things`
        let mut w = headquarters();
        w.rules.ranked_with_regiments.insert(Id::from("truck"));
        w.apply(1, commission(0, "truck")).unwrap();
        run_until(&mut w, 5.0, |w| !w.units.is_empty());
        assert!(!w.commands(1, 0) && !w.ranks_with_regiments(0));
        run_until(&mut w, 10.0, |w| !w.units[0].walking_out);
        assert!(w.commands(1, 0) && w.ranks_with_regiments(0));
    }

    #[test]
    fn organizations_disband_unless_fighting_or_attached_and_lone_units_go_quietly() {
        let mut w = division();
        let disband = |organization| Command::Disband { organization };
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        assert_eq!(w.check(1, &disband(1)), Err(Refused::Unable));
        w.apply(1, Command::Detach { organization: 1 }).unwrap();
        w.organizations[1].engaged.push(Piece::Organization(0));
        assert_eq!(w.check(1, &disband(1)), Err(Refused::Unable));
        // A lone unit goes even while it fights.
        w.organizations[0].engaged.push(Piece::Organization(1));
        assert_eq!(w.check(1, &disband(0)), Ok(()));
        assert_eq!(w.check(2, &disband(0)), Err(Refused::NotYours));
        w.organizations[1].engaged.clear();
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        w.apply(1, Command::Detach { organization: 1 }).unwrap();
        w.notices.clear();
        w.apply(1, disband(1)).unwrap();
        assert!(w.destroyed(1));
        // Gone, not killed, and its owner is told as for any loss.
        let units = &w.organizations[1].units;
        assert!(units.iter().all(|&u| w.units[u].died.is_none()));
        let lost = Notice::Destroyed {
            owner: 1,
            what: Piece::Organization(1),
        };
        assert_eq!(w.notices, [lost]);
        assert_eq!(w.check(1, &disband(1)), Err(Refused::NotYours));
        // The HQ's truck takes its attachments with it, telling no one.
        let mut c = raised_company(&mut w, 1);
        c.renumber(80);
        c.place([26.0, 20.0], [0.0, 1.0]);
        let r = w.add_organization(&c);
        w.apply(1, Command::Attach { organization: r }).unwrap();
        w.notices.clear();
        w.apply(1, disband(0)).unwrap();
        assert!(w.destroyed(0));
        assert_eq!(w.organizations[r].hq, None);
        assert!(w.notices.is_empty());
    }

    #[test]
    fn buildings_sell_for_a_share_of_their_cost_refunding_their_queue() {
        let mut w = market();
        w.rules.recruit_times.insert(Id::from("truck"), 10.0);
        assert_eq!(w.sale_value(0), 151.0);
        w.apply(1, commission(0, "truck")).unwrap();
        assert_eq!(w.stockpile(1), 250.0);
        let sell = Command::Sell { building: 0 };
        assert_eq!(w.check(2, &sell), Err(Refused::NotYours));
        w.notices.clear();
        w.apply(1, sell.clone()).unwrap();
        assert_eq!(w.stockpile(1), 500.0 + 151.0);
        assert_eq!(w.buildings[0].state, State::Sold(w.time));
        assert!(w.buildings[0].queue.is_empty());
        assert!(w.pathing.passable(Tile::new(20, 20), Domain::Land));
        let sold = Notice::Sold {
            player: 1,
            building: 0,
            paid: 151.0,
        };
        assert_eq!(w.notices, [sold]);
        assert_eq!(w.check(1, &sell), Err(Refused::NotYours));
    }

    #[test]
    fn buildings_sell_only_when_their_template_and_state_allow() {
        let mut w = market();
        let sell = Command::Sell { building: 0 };
        w.buildings[0].besieged = Some(w.time + 10.0 * crate::TICK);
        assert_eq!(w.check(1, &sell), Ok(()));
        w.rules.economy.sell_under_siege = false;
        assert_eq!(w.check(1, &sell), Err(Refused::Unable));
        w.buildings[0].besieged = None;
        w.buildings[0].packing = Some((0.0, 10.0 * crate::TICK));
        assert_eq!(w.check(1, &sell), Err(Refused::Unable));
        w.buildings[0].packing = None;
        w.rules.sellable.clear();
        assert_eq!(w.check(1, &sell), Err(Refused::Unable));
    }

    #[test]
    fn selling_an_hq_detaches_its_organizations_and_takes_its_organization_too() {
        let mut w = division();
        w.rules.economies.get_mut(&Id::from("depot")).unwrap().cost = amounts(&[("money", 100.0)]);
        w.rules.sellable.insert(Id::from("depot"));
        w.rules.economy.sell_factor = 0.5;
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        let depot = unpacked_hq(&mut w);
        assert_eq!(w.hq_of(depot), Some(50));
        assert_eq!(w.organizations[1].hq, Some(50));
        // A lone truck's building is in no regiment.
        assert_eq!(w.hq_unpacked_as(depot), None);
        let before = w.stockpile(1);
        w.notices.clear();
        w.apply(1, Command::Sell { building: depot }).unwrap();
        assert_eq!(w.stockpile(1), before + 50.0);
        assert_eq!(w.organizations[1].hq, None);
        assert!(w.hqs().is_empty());
        // Its organization goes with it, telling no one it's destroyed.
        assert!(w.destroyed(0));
        assert_eq!(
            w.check(1, &Command::Disband { organization: 0 }),
            Err(Refused::NotYours)
        );
        let sold = Notice::Sold {
            player: 1,
            building: depot,
            paid: 50.0,
        };
        assert_eq!(w.notices, [sold]);
    }

    #[test]
    fn an_unpacked_hq_disbands_only_while_it_cant_be_sold() {
        let mut w = division();
        // An HQ regiment, not a lone truck.
        w.organizations[0].template = Id::from("regiment_hq");
        (w.rules.logistics).insert(Id::from("regiment_hq"), logistics(Some(2)));
        w.rules.sellable.insert(Id::from("depot"));
        w.rules.economy.sell_under_siege = false;
        let depot = unpacked_hq(&mut w);
        assert_eq!(w.unpacked_hq(0), Some(depot));
        assert_eq!(w.hq_unpacked_as(depot), Some(0));
        let disband = Command::Disband { organization: 0 };
        assert_eq!(w.check(1, &disband), Err(Refused::Unable));
        w.buildings[depot].besieged = Some(w.time + 100.0 * crate::TICK);
        assert_eq!(w.check(2, &disband), Err(Refused::NotYours));
        assert_eq!(w.check(1, &disband), Ok(()));
        // Its building goes, unpaid for, taking its attachments, and its
        // owner's told the regiment's destroyed.
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        let before = w.stockpile(1);
        w.notices.clear();
        w.apply(1, disband).unwrap();
        assert!(w.buildings[depot].gone());
        assert_eq!(w.hq_unpacked_as(depot), None);
        assert_eq!(w.stockpile(1), before);
        assert_eq!(w.organizations[1].hq, None);
        let lost = Notice::Destroyed {
            owner: 1,
            what: Piece::Organization(0),
        };
        assert_eq!(w.notices, [lost]);
    }

    #[test]
    fn indispensable_things_are_never_sold_packed_or_disbanded() {
        let mut w = division();
        w.rules.sellable.insert(Id::from("depot"));
        w.rules.packing.insert(Id::from("depot"), packs());
        let indispensable = Id::from("indispensable");
        w.rules
            .not_disposable
            .insert(indispensable.clone(), Vec::new());
        let kept = || crate::Held {
            property: indispensable.clone(),
            until: crate::properties::KEPT,
            by: None,
        };
        // A lone truck and a regiment.
        let disband = |organization| Command::Disband { organization };
        assert_eq!(w.check(1, &disband(0)), Ok(()));
        assert_eq!(w.check(1, &disband(1)), Ok(()));
        let truck = w.organizations[0].units[0];
        w.units[truck].properties.push(kept());
        w.organizations[1].properties.push(kept());
        assert_eq!(w.check(1, &disband(0)), Err(Refused::Unable));
        assert_eq!(w.check(1, &disband(1)), Err(Refused::Unable));
        // A building, which then offers no Pack at all.
        w.units[truck].properties.clear();
        let depot = unpacked_hq(&mut w);
        let sell = Command::Sell { building: depot };
        let pack = Command::Pack { building: depot };
        assert_eq!((w.check(1, &sell), w.check(1, &pack)), (Ok(()), Ok(())));
        assert!(w.offers_pack(depot));
        w.buildings[depot].properties.push(kept());
        assert_eq!(w.check(1, &sell), Err(Refused::Unable));
        assert_eq!(w.check(1, &pack), Err(Refused::Unable));
        assert!(!w.offers_pack(depot));
    }

    #[test]
    fn a_regiment_hands_indispensable_down_to_the_building_it_stands_as() {
        let mut w = economy();
        let r = stored_hq(&mut w);
        w.rules.sellable.insert(w.buildings[0].template.clone());
        let indispensable = Id::from("indispensable");
        (w.rules.not_disposable).insert(indispensable.clone(), Vec::new());
        let owner = w.buildings[0].owner;
        let sell = Command::Sell { building: 0 };
        assert_eq!(w.check(owner, &sell), Ok(()));
        w.organizations[r].properties.push(crate::Held {
            property: indispensable,
            until: crate::properties::KEPT,
            by: None,
        });
        assert_eq!(w.check(owner, &sell), Err(Refused::Unable));
        assert!(!w.offers_pack(0));
    }

    #[test]
    fn buildings_that_pack_only_at_full_health_offer_no_pack() {
        let mut w = division();
        w.rules.packing.insert(Id::from("depot"), packs());
        let depot = unpacked_hq(&mut w);
        assert!(w.offers_pack(depot));
        w.rules
            .packing
            .get_mut(&Id::from("depot"))
            .unwrap()
            .health_min = 1.0;
        assert!(!w.offers_pack(depot));
        let pack = Command::Pack { building: depot };
        assert_eq!(w.check(1, &pack), Err(Refused::Unable));
    }

    #[test]
    fn sellable_buildings_pay_their_owner_when_destroyed() {
        let mut w = market();
        w.buildings[0].fighter.destructible = true;
        // However it stands, as only its template counts.
        w.rules.economy.sell_under_siege = false;
        w.buildings[0].besieged = Some(w.time + 10.0 * crate::TICK);
        w.notices.clear();
        w.fall(0, None);
        assert_eq!(w.stockpile(1), 651.0);
        let destroyed = Notice::Destroyed {
            owner: 1,
            what: Piece::Building(0),
        };
        let sold = Notice::Sold {
            player: 1,
            building: 0,
            paid: 151.0,
        };
        assert_eq!(w.notices, [destroyed, sold]);
    }
}
