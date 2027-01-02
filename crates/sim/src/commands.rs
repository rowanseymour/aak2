//! Players' orders: whether each may be given, and carrying it out.

use data::Id;

use crate::bombard::Shelled;
use crate::flares::FlareAim;
use crate::packing::unpack_facing;
use crate::{
    Building, Command, Commission, NotYours, Notice, Order, Piece, Refused, Target, Work, World,
    heading, normalised,
};

impl World {
    /// Whether `player` may give `organization` orders. A trigger's reach
    /// even one no player commands.
    pub fn commands(&self, player: u32, organization: usize) -> bool {
        self.organizations
            .get(organization)
            .is_some_and(|r| r.owner == player)
            && (self.triggers.ordering || !self.uncommanded_organization(organization))
            && self.orderable(organization)
    }

    /// Whether the organization at `r` is in a state to carry out orders,
    /// whoever may give it them.
    pub(crate) fn orderable(&self, r: usize) -> bool {
        !self.destroyed(r) && !self.flown(r) && !self.ferrying(r) && !self.unpacking(r)
    }

    /// Whether anyone may give `player`'s orders: nobody plays a side
    /// that's resigned.
    fn playable(&self, player: u32) -> Result<(), Refused> {
        // A trigger's orders need no one playing the side.
        match self.resigned(player) && !self.triggers.ordering {
            true => Err(Refused::NotYours),
            false => Ok(()),
        }
    }

    /// Whether `player` may give `command` now: what [`World::apply`]
    /// would refuse it for, without carrying it out.
    pub fn check(&self, player: u32, command: &Command) -> Result<(), Refused> {
        self.playable(player)?;
        self.heeded(command)?;
        self.aimed_on_map(command)?;
        if let Some(r) = command.organization().filter(|&r| self.ferrying(r)) {
            return self.may_order_boat(player, r, command);
        }
        match *command {
            // Taken if any of them is.
            Command::Group { ref orders, .. } => {
                if orders.iter().any(|o| matches!(o, Command::Group { .. })) {
                    return Err(Refused::Unable);
                }
                let checked: Vec<_> = orders.iter().map(|o| self.check(player, o)).collect();
                match checked.iter().any(Result::is_ok) {
                    true => Ok(()),
                    false => checked.into_iter().next().unwrap_or(Err(Refused::Unable)),
                }
            }
            Command::Run { organization, .. } => self.may_run(player, organization),
            Command::Rout { organization } => self.may_rout(player, organization),
            Command::Explore { organization, .. } => self.may_explore(player, organization),
            Command::Bombard {
                organization,
                target,
            } => self.may_bombard(player, organization, target),
            Command::Guard { organization, .. } => self.may_post(player, organization),
            Command::Attack {
                organization, to, ..
            } if self.shells_ground(organization) => {
                self.may_shell(player, organization, Shelled::Place(to))
            }
            Command::Move { organization, .. }
            | Command::Attack { organization, .. }
            | Command::Stop { organization }
            | Command::Formation { organization, .. } => {
                Ok(self.may_command(player, organization)?)
            }
            Command::Pursue {
                organization,
                enemy,
                unit,
            } => self.may_pursue(player, organization, enemy, unit),
            Command::GuardPiece {
                organization,
                piece,
            } => {
                self.may_post(player, organization)?;
                self.may_guard(player, organization, piece)
            }
            // Anything there can be moved onto, itself included.
            Command::MoveOnto {
                organization,
                piece,
            } => {
                self.may_command(player, organization)?;
                match self.piece_exists(piece) && !self.left(piece) {
                    true => Ok(()),
                    false => Err(Refused::Unable),
                }
            }
            // The place was tested as it was aimed, and is again once
            // there ([buildings#unpack-aim]).
            Command::Unpack { organization, .. } => self.may_unpack(player, organization).map(drop),
            Command::Pack { building } => self.may_pack(player, building).map(drop),
            Command::Commission {
                building,
                ref template,
            } => self.may_commission(player, building, template).map(drop),
            Command::Recruit {
                settlement,
                ref template,
                ref design,
                ref hero,
            } => (self.may_recruit(
                player,
                settlement,
                template,
                design.as_deref(),
                hero.as_ref(),
            ))
            .map(drop),
            Command::Deliver {
                building,
                ref template,
                ..
            } => self.may_deliver(player, building, template).map(drop),
            Command::DeliverFrom {
                organization,
                ref template,
                to,
            } => (self.may_deliver_from(player, organization, template, to)).map(drop),
            Command::CancelFrom {
                organization,
                commission,
            } => (self.may_cancel_from(player, organization, commission)).map(drop),
            Command::Research {
                building,
                ref technology,
            } => self.may_research(player, building, technology).map(drop),
            Command::CancelCommission {
                building,
                commission,
            } => self.may_cancel(player, building, commission).map(drop),
            Command::Rally { building, .. } => self.may_rally(player, building),
            Command::Attach { organization } => self.may_attach(player, organization).map(drop),
            Command::AttachTo { organization, hq } => self.may_attach_to(player, organization, hq),
            Command::Detach { organization } => self.may_detach(player, organization),
            Command::AttachHero {
                organization,
                ref hero,
            } => self.may_attach_hero(player, organization, hero).map(drop),
            Command::DetachHero { organization } => self.may_detach_hero(player, organization),
            Command::Disband { organization } => self.may_disband(player, organization),
            Command::Sell { building } => self.may_sell(player, building),
            Command::Operate { operation, .. } => self.may_operate(player, operation),
            Command::Build {
                organization,
                ref template,
                ..
            } => self.may_build(player, organization, template),
            Command::Repair {
                organization,
                piece,
            } => self.may_repair(player, organization, piece),
            Command::CancelConstruction { building } => {
                self.may_cancel_construction(player, building)
            }
            Command::Upgrade {
                building,
                ref template,
            } => self.may_upgrade(player, building, template),
            Command::AirAttack { base, on, .. } => {
                self.may_send(player, base, data::AirJob::Offensive, on)
            }
            Command::AirRecon { base, .. } => {
                self.may_send(player, base, data::AirJob::Recon, None)
            }
            Command::Escort { base, .. } => self.may_set_escort(player, base),
            Command::Sally { building, .. } => self.may_sally(player, building),
            Command::BuildStructure {
                settlement,
                ref template,
                ..
            } => self.may_build_structure(player, settlement, template),
            Command::Heard { ref command } => self.may_hear(command),
            Command::CutsceneEnded { ref video } => self.may_end_cutscene(video),
            Command::Ability { .. } | Command::Cheat(_) => Ok(()),
            Command::Select { ref pieces } => self.may_select(pieces),
            Command::Flare {
                ref command,
                to,
                aimed,
            } => self.may_flare(player, command, to, aimed).map(drop),
            Command::CancelFlare { flare } => self.may_cancel_flare(player, flare),
            Command::GiveResources { to, amount } => self.may_give_resources(player, to, amount),
            Command::GiveBuilding { to, building } => self.may_give_building(player, to, building),
            Command::RequestBuilding { to, asked } => self.may_request_building(player, to, asked),
            Command::Report { to } => self.report_to(player, to).map(drop),
            Command::RequestResources { to, amount } => {
                self.may_request_resources(player, to, amount)
            }
            Command::MoveOntoFlare {
                organization,
                flare,
            }
            | Command::GuardFlare {
                organization,
                flare,
            } => {
                let on = self.on_flare(player, organization, flare, command)?;
                self.check(player, &on)
            }
            Command::Queued { ref command } => self.may_queue(player, command),
        }
    }

    /// Carries out `command` from `player`, unless it's refused.
    pub fn apply(&mut self, player: u32, command: Command) -> Result<(), Refused> {
        self.give_order(player, command, false)
    }

    /// Tells `player` the organization at `organization` has left the HQ
    /// `left`, if it had one.
    pub(crate) fn tell_detached(&mut self, player: u32, left: Option<u32>, organization: usize) {
        let left = left.map(|hq| Notice::Detached {
            player,
            hq,
            organization,
        });
        self.notices.extend(left);
    }

    /// Carries out `command` for `player`, if [`World::check`] lets it
    /// be given; one to a regiment that isn't its group's own takes it
    /// out of its group.
    pub(crate) fn give_order(
        &mut self,
        player: u32,
        command: Command,
        grouped: bool,
    ) -> Result<(), Refused> {
        self.check(player, &command)?;
        self.try_order(player, command, grouped)
    }

    /// Carries out `command` for `player`, given or only tried, unless
    /// what it names is gone. Whether it may be given isn't asked again:
    /// that's [`World::check`]'s.
    pub(crate) fn try_order(
        &mut self,
        player: u32,
        command: Command,
        grouped: bool,
    ) -> Result<(), Refused> {
        if self.named_gone(&command) {
            return Err(Refused::Unable);
        }
        if let Some(r) = command.organization().filter(|&r| self.ferrying(r)) {
            self.order_boat(r, &command);
            return Ok(());
        }
        let steering = steered(&command);
        let ordering = ordered(&command);
        let bombard = match command {
            Command::Bombard { .. } => true,
            Command::Attack { organization, .. } => self.shells_ground(organization),
            Command::Pursue {
                organization,
                enemy,
                unit,
            } => {
                self.shells_instead(organization)
                    && self.attacks_as_ordered(organization, enemy, unit)
            }
            Command::MoveOnto {
                organization,
                piece,
            } => {
                self.shells_instead(organization)
                    && self.attacks_as_ordered(organization, piece, None)
            }
            _ => false,
        };
        // A regiment's order replaces what its members were ordered alone,
        // so it hands them their places as it would any other member.
        if let Some(r) = steering {
            self.call_back(r);
        }
        match command {
            Command::Move {
                organization,
                to,
                facing,
            } => self.order_move(organization, to, facing),
            // Shelling the ground, it never turns to the facing
            // ([combat#locked-bombard-slot]).
            //
            // [combat#locked-bombard-slot]: ../../../docs/spec/combat.toml
            Command::Attack {
                organization, to, ..
            } if bombard => self.order_bombard(organization, Shelled::Place(to)),
            Command::Attack {
                organization,
                to,
                facing,
            } => self.order_attack(organization, to, facing),
            Command::Run {
                organization,
                to,
                facing,
            } => self.order_run(organization, to, facing),
            Command::Rout { organization } => {
                self.may_rout(player, organization)?;
                self.rout(organization);
            }
            Command::Pursue {
                organization,
                enemy,
                unit,
            } => self.order_pursue(organization, enemy, unit),
            Command::Stop { organization } => self.order_stop(organization),
            Command::Bombard {
                organization,
                target,
            } => self.order_bombard(organization, target),
            Command::Guard {
                organization,
                to,
                facing,
            } => self.order_guard(organization, to, facing),
            Command::Explore { organization, to } => {
                // Out of its group first, which it would lead or follow.
                if !grouped {
                    self.leave_group(organization);
                }
                self.order_explore(organization, to);
            }
            Command::GuardPiece {
                organization,
                piece,
            } => self.order_guard_piece(organization, piece),
            Command::MoveOnto {
                organization,
                piece,
            } => self.order_move_onto(organization, piece),
            Command::Unpack {
                organization,
                at,
                facing,
            } => {
                self.order_unpack(organization, at, facing)?;
            }
            Command::Formation {
                organization,
                formation,
            } => self.set_formation(player, organization, formation)?,
            Command::Pack { building } => self.order_pack(player, building)?,
            Command::Commission { building, template } => {
                self.commission(player, building, &template, None)?
            }
            Command::Recruit {
                settlement,
                template,
                design,
                hero,
            } => self.recruit(
                player,
                settlement,
                &template,
                design.as_deref(),
                hero.as_ref(),
            )?,
            Command::AttachHero { organization, hero } => {
                self.attach_hero(player, organization, &hero)?
            }
            Command::DetachHero { organization } => self.detach_hero(player, organization)?,
            Command::Deliver {
                building,
                template,
                to,
            } => self.commission(player, building, &template, Some(to))?,
            Command::DeliverFrom {
                organization,
                template,
                to,
            } => self.deliver_from(player, organization, &template, to)?,
            Command::CancelFrom {
                organization,
                commission,
            } => self.cancel_from(player, organization, commission)?,
            Command::Research {
                building,
                technology,
            } => self.research(player, building, &technology)?,
            Command::CancelCommission {
                building,
                commission,
            } => self.cancel_commission(player, building, commission)?,
            Command::Rally { building, at } => self.set_rally(player, building, at)?,
            Command::Attach { organization } => {
                let hq = self.may_attach(player, organization)?;
                self.attach(player, organization, hq);
            }
            Command::AttachTo { organization, hq } => {
                self.may_attach_to(player, organization, hq)?;
                self.attach(player, organization, hq);
            }
            Command::Detach { organization } => {
                self.may_detach(player, organization)?;
                let left = self.organizations[organization].hq.take();
                self.tell_detached(player, left, organization);
            }
            Command::Disband { organization } => {
                self.may_disband(player, organization)?;
                self.disband(organization);
            }
            Command::Sell { building } => {
                self.may_sell(player, building)?;
                self.sell(building);
            }
            Command::Operate { operation, at, on } => {
                self.special_operation(player, operation, at, on)?
            }
            Command::Build {
                organization,
                template,
                at,
                facing,
            } => self.order_build(organization, template, at, facing),
            Command::Repair {
                organization,
                piece,
            } => self.order_repair(organization, piece),
            Command::CancelConstruction { building } => {
                self.cancel_construction(player, building)?
            }
            Command::Upgrade { building, template } => {
                self.may_upgrade(player, building, &template)?;
                self.order_upgrade(player, building, template);
            }
            Command::AirAttack { base, at, on } => self.order_air_attack(player, base, at, on)?,
            Command::AirRecon { base, at } => self.order_air_recon(player, base, at)?,
            Command::Escort { base, on } => self.set_escort(player, base, on)?,
            Command::Sally { building, on } => {
                self.may_sally(player, building)?;
                self.buildings[building].airbase.sallies = on;
            }
            Command::BuildStructure {
                settlement,
                template,
                at,
            } => {
                self.may_build_structure(player, settlement, &template)?;
                self.build_structure(player, settlement, template, at);
            }
            Command::Group { orders, selection } => self.order_group(player, orders, selection)?,
            Command::Queued { command } => self.order_queued(player, *command)?,
            Command::Heard { command } => self.hear(&command)?,
            Command::CutsceneEnded { video } => self.end_cutscene(&video)?,
            Command::Flare { command, to, aimed } => {
                self.place_flare(player, &command, to, aimed)?
            }
            Command::CancelFlare { flare } => self.cancel_flare(player, flare)?,
            Command::GiveResources { to, amount } => self.give_resources(player, to, amount)?,
            Command::GiveBuilding { to, building } => self.give_building(player, to, building)?,
            Command::RequestBuilding { to, asked } => self.request_building(player, to, asked)?,
            Command::Report { to } => self.report(player, to)?,
            Command::RequestResources { to, amount } => {
                self.request_resources(player, to, amount)?
            }
            Command::MoveOntoFlare {
                organization,
                flare,
            }
            | Command::GuardFlare {
                organization,
                flare,
            } => {
                let on = self.on_flare(player, organization, flare, &command)?;
                self.try_order(player, on, grouped)?;
                self.organizations[organization].task.on_flare = Some(flare);
            }
            Command::Ability {
                thing,
                ability,
                target,
            } => self.tell_ability(thing, &ability, target),
            Command::Cheat(cheat) => self.cheat(player, cheat),
            Command::Select { pieces } => {
                self.may_select(&pieces)?;
                self.triggers.selected.insert(player, pieces);
            }
        }
        if let (Some(r), false) = (ordering, grouped) {
            self.leave_group(r);
        }
        if let Some(r) = steering {
            self.organizations[r].queue.clear();
        }
        // Any other order is a new one for its members, which bombarding
        // gives way to, whether or not it sends them anywhere.
        if let (Some(r), false) = (steering, bombard) {
            for &u in &self.organizations[r].units {
                self.units[u].shelling = None;
            }
        }
        // An order cuts a reform short.
        if let Some(r) = steering {
            self.settle(r);
        }
        Ok(())
    }

    /// Whether the organization `command` is to has the morale to carry
    /// it out: those that move or fight it, or disband it, aren't taken
    /// while it routs or is exhausted.
    fn heeded(&self, command: &Command) -> Result<(), Refused> {
        match steered(command) {
            Some(organization) => self.may_steer(organization),
            None => Ok(()),
        }
    }

    /// Refuses a command no player could give: aimed at or facing no
    /// finite point, or sending anything off the map, which its way there
    /// would never reach. Other places off the map are refused, if at all,
    /// for their own reasons.
    fn aimed_on_map(&self, command: &Command) -> Result<(), Refused> {
        let on_map = |&at: &[f32; 2]| self.on_map(at);
        let finite = |v: &[f32; 2]| v.iter().all(|c| c.is_finite());
        let fine = match command {
            Command::Move { to, facing, .. }
            | Command::Guard { to, facing, .. }
            | Command::Run { to, facing, .. }
            | Command::Attack { to, facing, .. } => {
                on_map(to) && facing.as_ref().is_none_or(finite)
            }
            Command::Explore { to, .. }
            | Command::AirRecon { at: to, .. }
            | Command::AirAttack { at: to, .. }
            | Command::Bombard {
                target: Shelled::Place(to),
                ..
            }
            | Command::Flare {
                aimed: FlareAim::Place(to),
                ..
            }
            | Command::Deliver { to, .. } => on_map(to),
            Command::Rally { at, .. } => at.as_ref().is_none_or(on_map),
            Command::DeliverFrom { to, .. } | Command::Operate { at: to, .. } => finite(to),
            Command::Unpack { at, facing, .. } | Command::Build { at, facing, .. } => {
                finite(at) && finite(facing)
            }
            Command::Queued { command } => return self.aimed_on_map(command),
            Command::Group { orders, .. } => {
                return orders.iter().try_for_each(|o| self.aimed_on_map(o));
            }
            _ => true,
        };
        fine.then_some(()).ok_or(Refused::Unable)
    }

    pub(crate) fn may_command(&self, player: u32, organization: usize) -> Result<(), NotYours> {
        match self.commands(player, organization) {
            true => Ok(()),
            false => Err(NotYours),
        }
    }

    /// The building, if `player`'s to command and standing.
    pub(crate) fn standing_for(&self, player: u32, building: usize) -> Result<&Building, Refused> {
        self.buildings
            .get(building)
            .filter(|b| b.owner == player && b.standing())
            .filter(|_| self.triggers.ordering || !self.uncommanded(building))
            .ok_or(Refused::NotYours)
    }

    fn may_pursue(
        &self,
        player: u32,
        organization: usize,
        enemy: Piece,
        unit: Option<usize>,
    ) -> Result<(), Refused> {
        self.may_command(player, organization)?;
        if self.quarry_gone(enemy, unit) || !self.attacks(organization, enemy, unit) {
            return Err(Refused::Unable);
        }
        match self.shells_instead(organization) {
            // A regiment's is taken all the same, as a move onto the enemy.
            true if !self.lone(organization) => Ok(()),
            true => self.may_shell(player, organization, shelled(enemy, unit)),
            false => Ok(()),
        }
    }

    /// Whether `enemy`, or its `unit`, is no longer there to attack.
    pub(crate) fn quarry_gone(&self, enemy: Piece, unit: Option<usize>) -> bool {
        let member = |u: usize| {
            (self.units.get(u))
                .is_some_and(|v| Piece::Organization(v.organization) == enemy && v.alive())
        };
        let there = self.piece_exists(enemy) && self.piece_stands(enemy);
        !there || unit.is_some_and(|u| !member(u))
    }

    /// Whether the organization at `r` can attack `enemy`, or its `unit`,
    /// there to be attacked: it's armed, not only for bombarding, `enemy`
    /// is its enemy and one of its weapons is for it.
    pub(crate) fn attacks(&self, r: usize, enemy: Piece, unit: Option<usize>) -> bool {
        self.armed(r)
            && !self.only_bombards(r)
            && self.hostile(r, enemy)
            && self.may_target(r, enemy, unit)
    }

    /// Whether what `command` names is gone, which is all that keeps an
    /// order that may be given from being carried out.
    fn named_gone(&self, command: &Command) -> bool {
        let gone = |piece: Piece| !self.piece_exists(piece) || self.left(piece);
        match *command {
            Command::Pursue { enemy, unit, .. } => self.quarry_gone(enemy, unit),
            Command::MoveOnto { piece, .. } | Command::Repair { piece, .. } => gone(piece),
            // Guarding what's gone is taken, and ends at once.
            Command::GuardPiece { piece, .. } => !self.piece_exists(piece),
            Command::Bombard { target, .. } => self.shelled_gone(target),
            _ => false,
        }
    }

    /// `command`, made up a while ago, as it's to be given now: without the
    /// organizations it's to that have gone since, and none at all with
    /// none of them left or if what it's on has gone.
    pub(crate) fn less_gone(&self, command: Command) -> Option<Command> {
        let gone = |piece: Piece| !self.piece_exists(piece) || self.left(piece);
        if let Command::Group { orders, selection } = command {
            let orders: Vec<Command> = (orders.into_iter())
                .filter_map(|o| self.less_gone(o))
                .collect();
            return (!orders.is_empty()).then_some(Command::Group { orders, selection });
        }
        let to = command.organization().map(Piece::Organization);
        let on = match command {
            Command::AirAttack { on, .. } | Command::Operate { on, .. } => on,
            _ => crate::groups::order_piece(&command),
        };
        (!to.is_some_and(gone) && !on.is_some_and(gone)).then_some(command)
    }

    /// Whether the organization at `r` shells what it's ordered to attack:
    /// a unit standing alone, or a regiment with a locked bombarding slot,
    /// while some unit of it can bombard.
    pub(crate) fn shells_instead(&self, r: usize) -> bool {
        (self.lone(r) || self.organizations[r].locked_bombard) && self.bombards_at_all(r)
    }

    /// Whether the organization at `r` shells a place it's ordered to
    /// attack: a regiment with a locked bombarding slot, while some unit of
    /// it can bombard.
    fn shells_ground(&self, r: usize) -> bool {
        self.organizations[r].locked_bombard && self.shells_instead(r)
    }

    /// Whether some weapon of a member of the organization at `r` is for
    /// `enemy`: the `unit` of it, else any of its members, or the
    /// building. Arcs and ranges don't count.
    pub(crate) fn may_target(&self, r: usize, enemy: Piece, unit: Option<usize>) -> bool {
        let targets: Vec<Target> = match unit {
            Some(u) => vec![Target::Unit(u)],
            None => self.targets_of(enemy).collect(),
        };
        self.survivors(r).any(|u| {
            let s = Target::Unit(u);
            self.wielded(u)
                .any(|w| targets.iter().any(|&t| self.can_target(s, w, t)))
        })
    }

    /// Whether the organization at `r` has Move, and as a regiment Guard:
    /// some member of it isn't fixed, it isn't unpacked or unpacking, and
    /// it isn't routing or Exhausted.
    pub fn moves(&self, r: usize) -> bool {
        self.may_steer(r).is_ok()
            && !self.unpacking(r)
            && self.organizations[r].unpacked_into.is_none()
            && self.survivors(r).any(|u| self.units[u].speed_max > 0.0)
    }

    /// Whether the organization at `r` has Attack: a regiment always, and
    /// a lone unit that moves and has a weapon of its own, not only
    /// bombarding ones ([commands#lone-unit-commands]).
    ///
    /// [commands#lone-unit-commands]: ../../../docs/spec/commands.toml
    pub fn offers_attack(&self, r: usize) -> bool {
        !self.lone(r) || (self.moves(r) && self.armed(r) && !self.only_bombards(r))
    }

    /// Whether the organization at `r` has Guard: a regiment that moves.
    pub fn guards(&self, r: usize) -> bool {
        !self.lone(r) && self.moves(r)
    }

    /// Whether any of an organization's members has something to fire
    /// that it uses itself.
    pub(crate) fn armed(&self, organization: usize) -> bool {
        self.survivors(organization)
            .any(|u| self.wielded(u).next().is_some())
    }

    /// Whether `player` may have `organization` guard `piece`: anything
    /// but itself, even what's gone, which ends the guard at once.
    fn may_guard(&self, player: u32, organization: usize, piece: Piece) -> Result<(), Refused> {
        self.may_command(player, organization)?;
        match piece != Piece::Organization(organization) && self.piece_exists(piece) {
            true => Ok(()),
            false => Err(Refused::Unable),
        }
    }

    /// Whether `piece` names something the match has, gone or not.
    pub(crate) fn piece_exists(&self, piece: Piece) -> bool {
        match piece {
            Piece::Organization(r) => r < self.organizations.len(),
            Piece::Building(b) => b < self.buildings.len(),
        }
    }

    /// Whether `piece` is there to be fought: an organization with someone
    /// left, or a standing building.
    pub(crate) fn piece_stands(&self, piece: Piece) -> bool {
        match piece {
            Piece::Organization(r) => !self.destroyed(r),
            Piece::Building(b) => self.buildings[b].standing(),
        }
    }

    /// Whether something an organization could guard is no longer there to.
    pub(crate) fn left(&self, piece: Piece) -> bool {
        match piece {
            Piece::Organization(g) => self.destroyed(g),
            Piece::Building(b) => self.buildings[b].gone(),
        }
    }

    /// Where the organization stops to unpack, relative to where it
    /// unpacks, if it unpacks at all.
    fn may_unpack(&self, player: u32, organization: usize) -> Result<[f32; 2], Refused> {
        self.may_command(player, organization)?;
        let unpacks = &self.organizations[organization].unpacks;
        unpacks.as_ref().map(|u| u.offset).ok_or(Refused::Unable)
    }

    /// Whether a building has a Pack button at all, greyed or not: it packs,
    /// it can ever have health enough to, and it isn't indispensable.
    pub fn offers_pack(&self, building: usize) -> bool {
        self.pack_offered(building).is_some()
    }

    /// How the building packs, if it offers to.
    fn pack_offered(&self, building: usize) -> Option<&map::Packs> {
        let b = &self.buildings[building];
        let packs = self.rules.packing.get(&b.template)?;
        let kept = self.not_disposable(crate::targets::Thing::Building(building));
        (packs.health_min < 1.0 && !kept).then_some(packs)
    }

    /// How long the building takes to pack, if it can now.
    fn may_pack(&self, player: u32, building: usize) -> Result<f32, Refused> {
        let b = self.standing_for(player, building)?;
        if let Some(r) = b.unpacked_from {
            self.may_steer(r)?;
        }
        let Some(packs) = self.pack_offered(building) else {
            return Err(Refused::Unable);
        };
        // Nor while it researches or recruits.
        let working = !b.queue.is_empty();
        if b.busy() || b.upgrading.is_some() || working || b.too_hurt_to_pack(packs) {
            return Err(Refused::Unable);
        }
        Ok(packs.seconds)
    }

    /// The organization of `template` the building would raise.
    pub(crate) fn may_commission(
        &self,
        player: u32,
        building: usize,
        template: &Id,
    ) -> Result<&map::Organization, Refused> {
        let b = self.standing_for(player, building)?;
        if b.busy() || b.upgrading.is_some() {
            return Err(Refused::Unable);
        }
        let listed =
            (self.rules.recruit_lists.get(&b.template)).is_some_and(|l| l.contains(template));
        let organization = (self.rules.raisable.get(template))
            .filter(|_| listed)
            .ok_or(Refused::Unable)?;
        if !self.lacks(player, building, organization).is_empty() {
            return Err(Refused::Lacking);
        }
        // What an HQ raises it takes on, queued or out.
        let hq = self.hq_of(building);
        let hq = hq.and_then(|id| self.hqs().into_iter().find(|h| h.id == id));
        if hq.is_some_and(|h| self.free_places(&h) == 0) {
            return Err(Refused::Full);
        }
        if self.cost(building, organization) > self.stockpile(player) {
            return Err(Refused::Unaffordable);
        }
        Ok(organization)
    }

    fn may_rally(&self, player: u32, building: usize) -> Result<(), Refused> {
        let b = self.standing_for(player, building)?;
        let deploys = b.deploy.is_some() && b.upgrading.is_none();
        if !deploys && !self.recruits_companies(building) {
            return Err(Refused::Unable);
        }
        Ok(())
    }

    /// Where the commission is in the building's queue, if it's there.
    fn may_cancel(&self, player: u32, building: usize, commission: u32) -> Result<usize, Refused> {
        let b = self
            .buildings
            .get(building)
            .filter(|b| b.owner == player)
            .ok_or(Refused::NotYours)?;
        b.queue
            .iter()
            .position(|c| c.id == commission)
            .ok_or(Refused::Unable)
    }

    pub(crate) fn order_move(
        &mut self,
        organization: usize,
        target: [f32; 2],
        facing: Option<[f32; 2]>,
    ) {
        self.advance(organization, target, Order::Move, None, facing);
    }

    fn order_attack(&mut self, organization: usize, target: [f32; 2], facing: Option<[f32; 2]>) {
        self.advance(organization, target, Order::Attack, None, facing);
    }

    /// Sends an organization after `enemy`, or its `unit`; onto one it
    /// has nothing to attack with, or that's no enemy of its, it moves
    /// instead.
    pub(crate) fn order_pursue(&mut self, organization: usize, enemy: Piece, unit: Option<usize>) {
        match self.attacks_as_ordered(organization, enemy, unit) {
            true => self.begin_pursuit(organization, enemy, unit, false),
            false => self.follow(organization, enemy),
        }
    }

    /// Sends an organization after `enemy`, or its `unit`, approached as a
    /// plain move where it's `onto_enemy`.
    pub(crate) fn begin_pursuit(
        &mut self,
        organization: usize,
        enemy: Piece,
        unit: Option<usize>,
        onto_enemy: bool,
    ) {
        if self.shells_instead(organization) {
            let target = shelled(enemy, unit);
            if !self.repeats_bombard(organization, target) {
                self.begin_bombard(organization, target);
            }
            return;
        }
        // One that leaves its fight, even with `enemy`, engages that again
        // once within reach.
        self.leave_fight_for_order(organization);
        let r = &mut self.organizations[organization];
        r.take_order(Order::Pursue(enemy));
        (r.task.quarry, r.task.onto_enemy) = (unit, onto_enemy);
        let fighting = !r.engaged.is_empty();
        if self.lone(organization) {
            self.take_on_alone(organization);
        } else if !fighting {
            self.chase(organization, enemy, true);
        }
    }

    /// Has the unit standing alone at `organization`, just set on what
    /// it's to attack, stop and take it on at once, going after it itself
    /// rather than its organization moving or engaging.
    pub(crate) fn take_on_alone(&mut self, organization: usize) {
        self.stand_here(organization);
        let now = self.time;
        for &u in &self.organizations[organization].units {
            let unit = &mut self.units[u];
            (unit.target, unit.closing) = (None, None);
            if unit.used_till <= now {
                unit.busy = now;
            }
        }
    }

    /// Sets the organization off for `target` on `order`, once its
    /// caller has checked the order may be given, or once it's fought on
    /// if it [doesn't leave its fight](Self::leave_fight_for_order).
    pub(crate) fn advance(
        &mut self,
        organization: usize,
        target: [f32; 2],
        order: Order,
        unpack_at: Option<([f32; 2], [f32; 2])>,
        facing: Option<[f32; 2]>,
    ) {
        self.leave_fight_for_order(organization);
        let r = &mut self.organizations[organization];
        r.take_order(order);
        r.task.unpack_at = unpack_at;
        self.set_out(organization, target, facing);
    }

    /// Sends the organization for `target` on the order it's taken, or
    /// has it take the move up after the fight it's in.
    fn set_out(&mut self, organization: usize, target: [f32; 2], facing: Option<[f32; 2]>) {
        let r = &mut self.organizations[organization];
        let from = r.position;
        // One dragged out a facing turns to it once there.
        let dragged = facing.and_then(normalised);
        let facing = dragged.or(heading(from, target)).unwrap_or(r.facing);
        match (r.engaged.is_empty(), dragged) {
            (true, Some(facing)) => self.send(organization, target, facing),
            (true, None) => self.send_along(organization, target),
            (false, _) => (r.task.resume, r.task.held_up) = (Some((target, facing)), true),
        }
    }

    fn order_run(&mut self, organization: usize, target: [f32; 2], facing: Option<[f32; 2]>) {
        self.flee(organization);
        let r = &mut self.organizations[organization];
        r.take_order(Order::Run);
        r.engaged.clear();
        match facing.and_then(normalised) {
            Some(facing) => self.send(organization, target, facing),
            None => self.send_along(organization, target),
        }
    }

    /// Has an organization forget what it was doing and stand where it is,
    /// once done with any fight, which it never leaves for this, whatever
    /// its formation ([combat#move-out-of-fight]).
    ///
    /// [combat#move-out-of-fight]: ../../../docs/spec/combat.toml
    pub(crate) fn order_stop(&mut self, organization: usize) {
        let here = self.standing_point(organization);
        let r = &mut self.organizations[organization];
        r.take_order(Order::Move);
        if !r.engaged.is_empty() {
            return;
        }
        let facing = r.facing;
        // Now rather than at the look it brings on, so that what follows a
        // stop, such as an ability it's told to use, isn't undone by it.
        self.send_now(organization, here, facing);
    }

    /// Whether `player` may give `organization` a guard order now: a unit
    /// standing alone has no Guard.
    fn may_post(&self, player: u32, organization: usize) -> Result<(), Refused> {
        self.may_command(player, organization)?;
        match self.lone(organization) {
            true => Err(Refused::Unable),
            false => Ok(()),
        }
    }

    fn order_guard(&mut self, organization: usize, target: [f32; 2], facing: Option<[f32; 2]>) {
        let r = &self.organizations[organization];
        let kept = r.task.guard.filter(|_| !r.interrupted());
        if kept.is_some_and(|g| g.of.is_none() && g.post == target && facing.is_none()) {
            return;
        }
        self.post(organization, None, target, facing.and_then(normalised));
    }

    fn order_move_onto(&mut self, organization: usize, piece: Piece) {
        // Onto itself, it's there already, and only breaks off what it was
        // doing ([computer-players#friendly-thing-attack-goal]).
        //
        // [computer-players#friendly-thing-attack-goal]: ../../../docs/spec/computer-players.toml
        if piece == Piece::Organization(organization) {
            self.leave_fight_for_order(organization);
            self.order_stop(organization);
            return;
        }
        // Onto an enemy it can attack, it's an attack, though approached
        // as a move.
        match self.attacks_as_ordered(organization, piece, None) {
            true => self.begin_pursuit(organization, piece, None, true),
            false => self.follow(organization, piece),
        }
    }

    /// Whether the organization at `r` attacks `enemy`, or its `unit`,
    /// when ordered to: one it can attack, and shell if it shells instead.
    fn attacks_as_ordered(&self, r: usize, enemy: Piece, unit: Option<usize>) -> bool {
        let owner = self.organizations[r].owner;
        self.attacks(r, enemy, unit)
            && (!self.shells_instead(r) || self.may_shell(owner, r, shelled(enemy, unit)).is_ok())
    }

    /// Has an organization head for `piece` and follow it.
    fn follow(&mut self, organization: usize, piece: Piece) {
        let (to, _) = self.near(organization, piece);
        self.leave_fight_for_order(organization);
        // What it's moved onto is known as its route's planned: a unit
        // on its own plans at once, with a building left out.
        let r = &mut self.organizations[organization];
        r.take_order(Order::Move);
        r.task.follow = Some(piece);
        self.set_out(organization, to, None);
    }

    fn order_guard_piece(&mut self, organization: usize, piece: Piece) {
        let r = &self.organizations[organization];
        if !r.interrupted() && r.task.guard.and_then(|g| g.of) == Some(piece) {
            return;
        }
        let (post, facing) = self.beside(organization, piece);
        self.post(organization, Some(piece), post, Some(facing));
    }

    /// Sends a truck to unpack at `at`, the site it'll unpack on, if it's
    /// one; whether there's room there is found once it arrives.
    pub(crate) fn order_unpack(
        &mut self,
        organization: usize,
        at: [f32; 2],
        facing: [f32; 2],
    ) -> Result<[f32; 2], Refused> {
        let unpacks = self.organizations[organization].unpacks.as_ref();
        let offset = unpacks.ok_or(Refused::Unable)?.offset;
        let stop = [at[0] + offset[0], at[1] + offset[1]];
        let unpack_at = Some((at, unpack_facing(facing)));
        self.advance(organization, stop, Order::Move, unpack_at, None);
        Ok(at)
    }

    pub(crate) fn order_pack(&mut self, player: u32, building: usize) -> Result<(), Refused> {
        let seconds = self.may_pack(player, building)?;
        self.drop_queue(building);
        let b = &mut self.buildings[building];
        b.packing = Some((self.time, self.time + seconds));
        Ok(())
    }

    pub(crate) fn commission(
        &mut self,
        player: u32,
        building: usize,
        template: &Id,
        to: Option<[f32; 2]>,
    ) -> Result<(), Refused> {
        let organization = match to {
            Some(_) => self.may_deliver(player, building, template)?,
            None => self.may_commission(player, building, template)?,
        };
        let paid = self.cost(building, organization);
        let seconds = self.rules.recruit_times.get(template).copied();
        let work = Work::Raise(Box::new(organization.clone()));
        let mut commission = Commission::of(work, seconds.unwrap_or(0.0), self.step());
        commission.paid = paid;
        commission.to = to;
        self.spend(player, commission.paid);
        self.enqueue(building, commission);
        Ok(())
    }

    fn research(&mut self, player: u32, building: usize, technology: &Id) -> Result<(), Refused> {
        let item = self.may_research(player, building, technology)?.clone();
        let (paid, seconds) = (self.research_cost(&item), item.seconds);
        let mut commission = Commission::of(Work::Research(item), seconds, self.step());
        commission.paid = paid;
        self.spend(player, commission.paid);
        self.enqueue(building, commission);
        Ok(())
    }

    pub(crate) fn set_rally(
        &mut self,
        player: u32,
        building: usize,
        at: Option<[f32; 2]>,
    ) -> Result<(), Refused> {
        self.may_rally(player, building)?;
        self.buildings[building].rally = at;
        Ok(())
    }

    fn cancel_commission(
        &mut self,
        player: u32,
        building: usize,
        commission: u32,
    ) -> Result<(), Refused> {
        let index = self.may_cancel(player, building, commission)?;
        let b = &mut self.buildings[building];
        let paid = b.queue.remove(index).map_or(0.0, |c| c.paid);
        self.refund(player, paid);
        let b = &mut self.buildings[building];
        if index == 0 {
            b.progress = 0.0;
            b.paused = None;
        }
        Ok(())
    }
}

/// The organization `command` moves, fights or disbands, if it's one of
/// those orders.
pub(crate) fn steered(command: &Command) -> Option<usize> {
    match *command {
        Command::Move { organization, .. }
        | Command::Attack { organization, .. }
        | Command::Run { organization, .. }
        | Command::Pursue { organization, .. }
        | Command::Bombard { organization, .. }
        | Command::Guard { organization, .. }
        | Command::Explore { organization, .. }
        | Command::GuardPiece { organization, .. }
        | Command::MoveOnto { organization, .. }
        | Command::MoveOntoFlare { organization, .. }
        | Command::GuardFlare { organization, .. }
        | Command::Stop { organization }
        | Command::Unpack { organization, .. }
        | Command::Build { organization, .. }
        | Command::Repair { organization, .. }
        | Command::Disband { organization } => Some(organization),
        _ => None,
    }
}

/// The organization `command` is an order to, which it takes out of any
/// group it's in unless given to the group: any order to one, but
/// `set_formation`.
pub(crate) fn ordered(command: &Command) -> Option<usize> {
    match *command {
        Command::Rout { organization }
        | Command::Attach { organization }
        | Command::AttachTo { organization, .. }
        | Command::Detach { organization }
        | Command::AttachHero { organization, .. }
        | Command::DetachHero { organization } => Some(organization),
        _ => steered(command),
    }
}

impl Command {
    /// The organization this is an order to, as [`World::commands`] asks
    /// of: what joins a group given it among the group's orders.
    pub fn organization(&self) -> Option<usize> {
        ordered(self)
    }

    /// The same order to the organization at `r` instead, if it's an order
    /// to one.
    pub(crate) fn to_organization(&self, r: usize) -> Option<Command> {
        let mut command = self.clone();
        match &mut command {
            Command::Move { organization, .. }
            | Command::Attack { organization, .. }
            | Command::Run { organization, .. }
            | Command::Pursue { organization, .. }
            | Command::Bombard { organization, .. }
            | Command::Guard { organization, .. }
            | Command::Explore { organization, .. }
            | Command::GuardPiece { organization, .. }
            | Command::MoveOnto { organization, .. }
            | Command::MoveOntoFlare { organization, .. }
            | Command::GuardFlare { organization, .. }
            | Command::Stop { organization }
            | Command::Unpack { organization, .. }
            | Command::Build { organization, .. }
            | Command::Repair { organization, .. }
            | Command::Disband { organization }
            | Command::Rout { organization }
            | Command::Attach { organization }
            | Command::AttachTo { organization, .. }
            | Command::Detach { organization }
            | Command::AttachHero { organization, .. }
            | Command::DetachHero { organization } => *organization = r,
            _ => return None,
        }
        Some(command)
    }
}

/// What a unit standing alone ordered to attack `enemy`, or its `unit`,
/// shells: the very thing named, not the regiment.
fn shelled(enemy: Piece, unit: Option<usize>) -> Shelled {
    unit.map_or(Shelled::Thing(enemy), Shelled::Unit)
}

#[cfg(test)]
mod tests {
    use crate::testing::*;

    use map::{Domain, Pathing};

    use crate::{Command, NotYours, Notice, Piece, Refused};

    #[test]
    fn a_new_order_forgets_what_the_organization_was_told_before() {
        let orders = [
            Command::Move {
                organization: 0,
                to: [10.0, 20.0],
                facing: None,
            },
            Command::Run {
                organization: 0,
                to: [10.0, 20.0],
                facing: None,
            },
            Command::Stop { organization: 0 },
            Command::Guard {
                organization: 0,
                to: [10.0, 20.0],
                facing: None,
            },
        ];
        for order in orders {
            let mut w = world(Pathing::uniform(20, Domain::Land));
            w.apply(
                7,
                Command::Guard {
                    organization: 0,
                    to: [5.0, 5.0],
                    facing: None,
                },
            )
            .unwrap();
            let r = &mut w.organizations[0];
            r.task.rally = Some([1.0, 1.0]);
            r.task.unpack_at = Some(([2.0, 2.0], [0.0, 1.0]));
            r.task.resume = Some(([3.0, 3.0], [0.0, 1.0]));
            w.apply(7, order.clone()).unwrap();
            let r = &w.organizations[0];
            let guarding = matches!(order, Command::Guard { .. });
            assert_eq!(r.task.guard.is_some(), guarding, "{order:?}");
            assert!(
                !r.task.guard.is_some_and(|g| g.post == [5.0, 5.0]),
                "{order:?}"
            );
            assert_eq!(
                (r.task.rally, r.task.unpack_at, r.task.unpack_again),
                (None, None, None),
                "{order:?}"
            );
            assert_eq!(r.task.resume, None, "{order:?}");
        }
    }

    #[test]
    fn organizations_only_take_orders_from_their_owner() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        assert_eq!(
            w.apply(
                8,
                crate::Command::Move {
                    organization: 0,
                    to: [10.0, 20.0],
                    facing: None
                }
            ),
            Err(crate::Refused::NotYours)
        );
        assert_eq!(w.set_formation(8, 0, 1), Err(NotYours));
        run(&mut w, 5.0);
        assert!(near(w.units[0].position, [9.0, 10.0]));
        assert_eq!(w.organizations[0].formation, 0);
    }

    #[test]
    fn organizations_added_later_take_orders_like_the_first() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        let second = organization(4, "squad", 7, member(5, [20.0, 10.0], 2.0));
        let r = w.add_organization(&second);
        assert_eq!((r, w.units[2].organization), (1, 1));
        move_to(&mut w, 7, r, [20.0, 20.0]);
        run(&mut w, 10.0);
        assert!(near(w.units[2].position, [20.0, 20.0]));
        assert!(near(w.units[0].position, [9.0, 10.0]));
    }

    #[test]
    fn destroyed_organizations_take_no_more_orders() {
        let mut w = world(Pathing::uniform(20, Domain::Land));
        w.destroy(0);
        assert!(w.destroyed(0));
        assert!(!w.commands(7, 0));
        let lost = Notice::Destroyed {
            owner: w.organizations[0].owner,
            what: Piece::Organization(0),
        };
        assert_eq!(w.notices, [lost]);
    }

    #[test]
    fn commands_are_refused_as_checked_without_being_carried_out() {
        let mut w = headquarters();
        let refused = [
            (
                2,
                Command::Rally {
                    building: 0,
                    at: None,
                },
                Refused::NotYours,
            ),
            (1, Command::Pack { building: 0 }, Refused::Unable),
            (
                1,
                Command::CancelCommission {
                    building: 0,
                    commission: 0,
                },
                Refused::Unable,
            ),
            // What isn't there is refused, not a panic.
            (1, Command::Stop { organization: 9 }, Refused::NotYours),
            (1, Command::Pack { building: 9 }, Refused::NotYours),
            // Only what the building recruits.
            (1, commission(0, "company"), Refused::Unable),
        ];
        for (player, command, why) in refused {
            assert_eq!(w.check(player, &command), Err(why), "{command:?}");
            assert_eq!(w.apply(player, command.clone()), Err(why), "{command:?}");
        }
        let command = commission(0, "truck");
        assert_eq!(w.check(1, &command), Ok(()));
        // Checking alone changes nothing.
        assert!(w.buildings[0].queue.is_empty());
        w.apply(1, command).unwrap();
        assert_eq!(w.buildings[0].queue.len(), 1);
    }
}
