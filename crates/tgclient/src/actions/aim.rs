//! Giving an aimed order where the player clicks.

use bevy::prelude::*;

use crate::control_groups::ControlGroups;
use crate::messages::{About, By, Failed, Refused};
use crate::pointing::Pointing;
use crate::{Loaded, Local, Orders, Selection, Sim};

use super::card_buttons::AimedFor;
use super::layout::GameHas;
use super::looks::Looks;
use super::tips::fill;
use super::{Aim, Give, ORDERS, Page, Target, UNPACK_FACING};

/// What an attack aimed at `focus` would strike.
#[derive(Debug, PartialEq)]
pub(super) enum Struck {
    /// The enemy organization or building, to go after.
    Enemy(tgsim::Piece),
    /// The player's own organization or building, or an ally's, which Attack
    /// refuses.
    Friend(About),
    /// An organization or building that's nobody's enemy, so can't be attacked.
    Neutral(About),
    /// The ground, to attack-move to.
    Ground,
}

pub(super) fn attack_at(sim: &tgsim::World, player: u32, focus: crate::Focus) -> Struck {
    let relation = focus
        .piece()
        .map(|p| sim.sides.relation(player, sim.piece_owner(p)));
    struck(focus, relation)
}

/// What an attack strikes at `focus`, toward whose owner `player` stands
/// as `toward`.
fn struck(focus: crate::Focus, toward: Option<tgsim::Relation>) -> Struck {
    match (focus, toward) {
        (crate::Focus::Nothing | crate::Focus::Flare(_), _) => Struck::Ground,
        (crate::Focus::Organization(e), Some(tgsim::Relation::Enemy)) => {
            Struck::Enemy(tgsim::Piece::Organization(e))
        }
        (crate::Focus::Building(b), Some(tgsim::Relation::Enemy)) => {
            Struck::Enemy(tgsim::Piece::Building(b))
        }
        (crate::Focus::Organization(r), Some(tgsim::Relation::Neutral)) => {
            Struck::Neutral(About::Organization(r))
        }
        (crate::Focus::Building(b), Some(tgsim::Relation::Neutral)) => {
            Struck::Neutral(About::Building(b))
        }
        (crate::Focus::Organization(r), _) => Struck::Friend(About::Organization(r)),
        (crate::Focus::Building(b), _) => Struck::Friend(About::Building(b)),
    }
}

/// The enemy's organization or building at `focus`, which Guard refuses.
fn enemy_at(sim: &tgsim::World, player: u32, focus: crate::Focus) -> Option<About> {
    let piece = focus.piece()?;
    (sim.sides.relation(player, sim.piece_owner(piece)) == tgsim::Relation::Enemy)
        .then(|| About::from(piece))
}

/// What a guard aimed at `focus` is posted beside: an organization or building
/// that's no enemy's, and not one of the `selected` giving the guard, which
/// guard where they are instead.
fn guard_at(
    sim: &tgsim::World,
    player: u32,
    selected: &[usize],
    focus: crate::Focus,
) -> Option<tgsim::Piece> {
    let piece = focus.piece()?;
    let own = matches!(piece, tgsim::Piece::Organization(r) if selected.contains(&r));
    (!own && sim.sides.relation(player, sim.piece_owner(piece)) != tgsim::Relation::Enemy)
        .then_some(piece)
}

/// Sends the air attack of each of `bases`, airfields or carriers, on
/// what's at `focus`, or at `point` on the ground; the player's own
/// things and allies' it refuses, telling them so.
fn air_attack(
    sim: &tgsim::World,
    orders: &mut Orders,
    refused: &mut MessageWriter<Refused>,
    player: u32,
    bases: &[tgsim::Target],
    focus: crate::Focus,
    point: [f32; 2],
) {
    let on = focus.piece();
    if let Some(piece) = on {
        let toward = sim.sides.relation(player, sim.piece_owner(piece));
        if !matches!(toward, tgsim::Relation::Enemy | tgsim::Relation::Neutral) {
            refused.write(Refused {
                about: About::from(piece),
                by: Some(By::AirAttack),
            });
            return;
        }
    }
    for &base in bases {
        let attack = tgsim::Command::AirAttack {
            base,
            at: point,
            on,
        };
        if let Err(e) = orders.give(sim, player, attack) {
            debug!("can't air attack from {base:?}: {e:?}");
        }
    }
}

/// Places the flare the team command `command` places, for `target`, on
/// what's at `focus`, or at `point` on the ground; a thing it can't be on
/// it refuses, telling the player so.
#[allow(clippy::too_many_arguments)]
fn flare(
    sim: &tgsim::World,
    orders: &mut Orders,
    (refused, failed): (&mut MessageWriter<Refused>, &mut MessageWriter<Failed>),
    log: Option<&crate::messages::MessageLog>,
    player: u32,
    (command, target): (&str, Target),
    focus: crate::Focus,
    point: [f32; 2],
) {
    let aimed = match focus {
        crate::Focus::Flare(id) => tgsim::FlareAim::Flare(id),
        _ => focus
            .piece()
            .map_or(tgsim::FlareAim::Place(point), tgsim::FlareAim::Thing),
    };
    let to = match target {
        Target::All => None,
        Target::Side(side) => Some(side),
    };
    let order = tgsim::Command::Flare {
        command: command.into(),
        to,
        aimed,
    };
    match orders.give(sim, player, order) {
        Ok(()) => {}
        Err(tgsim::Refused::InvalidTarget) => {
            super::tribute::refuse_target(sim, (refused, failed), log, focus);
        }
        Err(e) => debug!("can't place {command}: {e:?}"),
    }
}

/// While an order is aimed, a left click on the map or minimap gives it
/// there and a right click calls it off. Attacking an enemy organization, or
/// its mark on the minimap, sends the selected after it instead, and
/// guarding a friend posts them beside it. A click on something the order
/// refuses tells the player so and calls the order off. Unpacking somewhere
/// the building wouldn't fit waits for another click. A rally point is set
/// for the selected building.
#[allow(clippy::too_many_arguments)]
pub fn aim(
    (buttons, keys): (Res<ButtonInput<MouseButton>>, Res<ButtonInput<KeyCode>>),
    pointer: crate::pointing::Pointer,
    (scenery, fog): (Res<crate::banners::Scenery>, Option<Res<crate::fog::Fog>>),
    loaded: Res<Loaded>,
    local: Res<Local>,
    (selection, groups, aimed_for): (Res<Selection>, Res<ControlGroups>, Res<AimedFor>),
    (focus, log): (Res<crate::Focus>, Option<Res<crate::messages::MessageLog>>),
    (looks, menus): (Res<crate::waypoints::Looks>, Res<Looks>),
    sim: Res<Sim>,
    mut orders: ResMut<Orders>,
    (mut page, mut dragging): (ResMut<Page>, ResMut<crate::facing::Dragging>),
    time: Res<Time>,
    mut sounds: ResMut<crate::sound::Sounds>,
    (mut refused, mut failed): (MessageWriter<Refused>, MessageWriter<Failed>),
    mut tributes: super::tribute::Tributes,
) {
    if !matches!(
        *page,
        Page::Aiming(_)
            | Page::Rally
            | Page::AirAttack
            | Page::AirRecon
            | Page::Delivering(_)
            | Page::Flaring(..)
    ) {
        return;
    }
    if buttons.just_pressed(MouseButton::Right) {
        // A flare's called off back to the team commands it came from.
        *page = match *page {
            Page::Flaring(_, target) => Page::Team(target),
            _ => Page::Orders,
        };
        return;
    }
    if !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    let (Some(player), Some(at)) = (local.0, pointer.at(&loaded.map.ground)) else {
        return;
    };
    let point = at.point();
    let mut giving = Giving {
        sim: &sim.0,
        player,
        orders: &mut orders,
        refused: &mut refused,
        failed: &mut failed,
        sounds: &mut sounds,
        time: &time,
        log: log.as_deref(),
        menus: &menus,
        looks: &looks,
        ground: &loaded.map.ground,
        size: loaded.map.ground.size(),
    };
    let aimed = match *page {
        Page::Delivering(i) => match super::recruiter(giving.sim, &selection) {
            Some(tgsim::Target::Unit(u)) => {
                giving.deliver_from(selection.organizations(), u, i, at)
            }
            _ => giving.deliver(selection.building(), i, at),
        },
        Page::Flaring(i, target) => {
            let focus = clicked(&giving, &pointer, &scenery, fog.as_deref(), *focus, at);
            let focus = super::tribute::picked(giving.sim, focus);
            // team-commands#building-targeting: a place does nothing.
            let building = menus.gives_building(i) || menus.requests_building(i);
            if building && focus == crate::Focus::Nothing {
                return;
            }
            // team-commands#thing-clicked: accepted or refused, but for
            // Explore, which takes only places.
            let explores =
                (menus.team.get(i)).is_some_and(|t| t.ids == tgdata::CommandId::TeamExplore);
            if let Some(piece) = focus.piece().filter(|_| !explores) {
                giving.orders.flash(piece);
            }
            if let (true, Target::Side(to)) = (menus.gives_building(i), target) {
                tributes.give(
                    (giving.sim, giving.orders),
                    (&mut *giving.refused, &mut *giving.failed),
                    giving.log,
                    (player, to),
                    focus,
                );
            } else if let (true, Target::Side(to)) = (menus.requests_building(i), target) {
                super::tribute::request(
                    (giving.sim, giving.orders),
                    (&mut *giving.refused, &mut *giving.failed),
                    giving.log,
                    (player, to),
                    focus,
                );
            } else if let Some(command) = menus.team.get(i) {
                flare(
                    giving.sim,
                    giving.orders,
                    (&mut *giving.refused, &mut *giving.failed),
                    giving.log,
                    player,
                    (command.ids.as_str(), target),
                    focus,
                    point,
                );
            }
            Aimed::Done
        }
        Page::AirAttack => {
            let focus = clicked(&giving, &pointer, &scenery, fog.as_deref(), *focus, at);
            let bases = super::air_bases(giving.sim, &selection);
            air_attack(
                giving.sim,
                giving.orders,
                giving.refused,
                player,
                &bases,
                focus,
                point,
            );
            Aimed::Done
        }
        // Air recon takes only places, so a click on a thing is on the
        // ground under it.
        Page::AirRecon => {
            for base in super::air_bases(giving.sim, &selection) {
                let recon = tgsim::Command::AirRecon { base, at: point };
                if let Err(e) = giving.orders.give(giving.sim, player, recon) {
                    debug!("can't air recon from {base:?}: {e:?}");
                }
            }
            Aimed::Done
        }
        Page::Aiming(aim) => {
            let focus = clicked(&giving, &pointer, &scenery, fog.as_deref(), *focus, at);
            let given = aimed_for.given(selection.organizations());
            // On the ground, an order that takes a facing waits for the
            // button to be let go, facing along any drag.
            if let (true, crate::Focus::Nothing, Pointing::Ground(at)) =
                (crate::facing::takes_facing(aim), focus, at)
            {
                dragging.0 = Some(crate::facing::Drag {
                    button: MouseButton::Left,
                    at,
                    aim,
                    given,
                });
                return;
            }
            giving.orders.queue(crate::commanding::queuing(&keys));
            groups.gather(giving.orders, player, &given);
            giving.order(aim, &given, focus, at)
        }
        _ => {
            if let Some(b) = selection.building() {
                let rally = tgsim::Command::Rally {
                    building: b,
                    at: Some(point),
                };
                if let Err(e) = giving.orders.give(giving.sim, player, rally) {
                    debug!("can't rally {}: {e:?}", giving.sim.buildings[b].template);
                }
            }
            Aimed::Done
        }
    };
    if aimed == Aimed::Done {
        *page = Page::Orders;
    }
}

/// A right click gives the selected organizations one order, on what it's
/// on or at the place it points to: the first in the game's order of
/// commands that they have, that the data lets a right click give there
/// and whose demands that meets ([commands#right-click-command]). Alt, or
/// the swap setting without it, narrows the choice to the one command the
/// data names. It goes to those that have it; the rest are left alone, or
/// as a group join it all the same, and with none to take it nothing
/// happens. On the ground, one that takes a facing waits for the button to
/// be let go, facing along any drag ([`crate::facing`]). With a building
/// that commissions selected, the full choice sets its rally point.
///
/// [commands#right-click-command]: ../../../../docs/spec/commands.toml
#[allow(clippy::too_many_arguments)]
pub fn right_click(
    (buttons, keys): (Res<ButtonInput<MouseButton>>, Res<ButtonInput<KeyCode>>),
    pointer: crate::pointing::Pointer,
    loaded: Res<Loaded>,
    local: Res<Local>,
    (selection, groups): (Res<Selection>, Res<ControlGroups>),
    (focus, log): (Res<crate::Focus>, Option<Res<crate::messages::MessageLog>>),
    (looks, menus): (Res<crate::waypoints::Looks>, Res<Looks>),
    sim: Res<Sim>,
    mut orders: ResMut<Orders>,
    time: Res<Time>,
    mut sounds: ResMut<crate::sound::Sounds>,
    (mut refused, mut failed): (MessageWriter<Refused>, MessageWriter<Failed>),
    mut dragging: ResMut<crate::facing::Dragging>,
) {
    if !buttons.just_pressed(MouseButton::Right) {
        return;
    }
    let (Some(player), Some(at)) = (local.0, pointer.at(&loaded.map.ground)) else {
        return;
    };
    let sim = &sim.0;
    // Others' things take no orders.
    let (Pointing::Ground(point), true) =
        (at, crate::selection::commanded(sim, local.0, &selection))
    else {
        return;
    };
    let narrowed = menus.narrowed(crate::commanding::alt(&keys));
    let selected = selection.organizations();
    if let (None, Some(building)) = (narrowed, selection.building()) {
        // A rally point takes only places, so a click on a thing is on the
        // ground under it. Buildings that don't commission have none to set.
        if menus.has.hot_rally.place {
            let at = Some(point);
            let _ = orders.give(sim, player, tgsim::Command::Rally { building, at });
        }
        return;
    }
    let chosen = match narrowed {
        Some(named) => named,
        None => hot(sim, player, selected, menus.has, *focus),
    };
    let Some(i) = chosen else {
        return;
    };
    let Some(Give::Aim(aim)) = ORDERS[i].1 else {
        debug!("{} isn't given on a target", ORDERS[i].0);
        return;
    };
    let given = takers(sim, local.0, selected, menus.has, i, *focus);
    if given.is_empty() {
        return;
    }
    // A group is made of everything selected, those without the command
    // included (`docs/spec/movement.toml#group-order-refused`).
    let given = match groups.grouping(selected) {
        true => selected.to_vec(),
        false => given,
    };
    if *focus == crate::Focus::Nothing && (narrowed.is_some() || crate::facing::takes_facing(aim)) {
        dragging.0 = Some(crate::facing::Drag {
            button: MouseButton::Right,
            at: point,
            aim,
            given,
        });
        return;
    }
    let mut giving = Giving {
        sim,
        player,
        orders: &mut orders,
        refused: &mut refused,
        failed: &mut failed,
        sounds: &mut sounds,
        time: &time,
        log: log.as_deref(),
        menus: &menus,
        looks: &looks,
        ground: &loaded.map.ground,
        size: loaded.map.ground.size(),
    };
    giving.orders.queue(crate::commanding::queuing(&keys));
    groups.gather(giving.orders, player, &given);
    match (aim, focus.piece()) {
        // Its target is judged already, and may be a site, which the
        // Repair cursor refuses.
        (Aim::Repair, Some(piece)) if narrowed.is_none() => {
            giving.give_all(&given, |organization| tgsim::Command::Repair {
                organization,
                piece,
            });
        }
        _ => {
            giving.order(aim, &given, *focus, at);
        }
    }
}

/// Which of [`ORDERS`] a right click by `player` with `selected` gives on
/// what's at `focus`, as [`right_click`] says.
fn hot(
    sim: &tgsim::World,
    player: u32,
    selected: &[usize],
    has: GameHas,
    focus: crate::Focus,
) -> Option<usize> {
    let on_place = focus == crate::Focus::Nothing;
    (0..ORDERS.len()).find(|&i| {
        let allowed = match on_place {
            true => has.hot[i].place,
            false => has.hot[i].thing,
        };
        let Some(Give::Aim(aim)) = ORDERS[i].1 else {
            return false;
        };
        allowed
            && meets(sim, player, selected, aim, focus)
            && !takers(sim, Some(player), selected, has, i, focus).is_empty()
    })
}

/// Whether what's at `focus` meets the demands `aim` makes of a right
/// click's target ([commands#command-targets], and for a repair
/// [commands#right-click-repair]). The orders a right click never chooses
/// for itself, whatever the data allows, take nothing.
///
/// [commands#command-targets]: ../../../../docs/spec/commands.toml
/// [commands#right-click-repair]: ../../../../docs/spec/commands.toml
fn meets(
    sim: &tgsim::World,
    player: u32,
    selected: &[usize],
    aim: Aim,
    focus: crate::Focus,
) -> bool {
    match aim {
        Aim::Move => true,
        // A flare is never an enemy's.
        Aim::Attack | Aim::Bombard => {
            !matches!(focus, crate::Focus::Flare(_))
                && !matches!(attack_at(sim, player, focus), Struck::Friend(_))
        }
        Aim::Guard => enemy_at(sim, player, focus).is_none(),
        Aim::Repair => focus.piece().is_some_and(|piece| {
            let repair = |&organization: &usize| tgsim::Command::Repair {
                organization,
                piece,
            };
            sim.sides.friendly(player, sim.piece_owner(piece))
                && (selected.iter()).any(|r| sim.check(player, &repair(r)).is_ok())
        }),
        Aim::Run | Aim::Unpack | Aim::Explore => false,
    }
}

/// Those of `selected` that take the `i`th of [`ORDERS`] from a right
/// click on what's at `focus`: those that have it. One that takes a facing
/// is given on the ground only by dragging, which needs one of the
/// selection to have such a command that the data lets a right click give
/// on a place ([commands#alt-right-click-facing]).
///
/// [commands#alt-right-click-facing]: ../../../../docs/spec/commands.toml
fn takers(
    sim: &tgsim::World,
    player: Option<u32>,
    selected: &[usize],
    has: GameHas,
    i: usize,
    focus: crate::Focus,
) -> Vec<usize> {
    // Asked of each alone, so what the data offers only to one selected
    // alone is checked here.
    let one = selected.len() == 1;
    let offered = |i: usize, r: usize| {
        (one || !has.alone[i]) && super::layout::offered(sim, player, &[r], has, None)[i]
    };
    let faces =
        |i: usize| matches!(ORDERS[i].1, Some(Give::Aim(a)) if crate::facing::takes_facing(a));
    let drags = |i: usize| has.hot[i].place && faces(i) && selected.iter().any(|&r| offered(i, r));
    if focus == crate::Focus::Nothing && faces(i) && !(0..ORDERS.len()).any(drags) {
        return Vec::new();
    }
    (selected.iter().copied())
        .filter(|&r| offered(i, r))
        .collect()
}

/// What a click at `at` is on: what the cursor's over on the map, or on
/// the minimap an enemy's mark, as its marks are too close together to
/// pick out friends.
fn clicked(
    giving: &Giving,
    pointer: &crate::pointing::Pointer,
    scenery: &crate::banners::Scenery,
    fog: Option<&crate::fog::Fog>,
    focus: crate::Focus,
    at: Pointing,
) -> crate::Focus {
    let sim = giving.sim;
    match at {
        Pointing::Ground(_) => focus,
        Pointing::Minimap(p) => {
            // Only what the player sees, as the minimap marks no other.
            crate::pointing::nearest_organization(sim, p, pointer.minimap.reach(), |u, r| {
                fog.is_none_or(|f| f.shows_unit(u))
                    && !scenery.has(sim, r)
                    && sim
                        .sides
                        .relation(giving.player, sim.organizations[r].owner)
                        == tgsim::Relation::Enemy
            })
            .map_or(crate::Focus::Nothing, crate::Focus::Organization)
        }
    }
}

/// Whether a click gave the aimed order, or left it aimed for another.
#[derive(PartialEq)]
enum Aimed {
    Done,
    KeepAiming,
}

/// What giving an order aimed at a click needs.
struct Giving<'a, 'w> {
    sim: &'a tgsim::World,
    player: u32,
    orders: &'a mut Orders,
    refused: &'a mut MessageWriter<'w, Refused>,
    failed: &'a mut MessageWriter<'w, Failed>,
    sounds: &'a mut crate::sound::Sounds,
    time: &'a Time,
    log: Option<&'a crate::messages::MessageLog>,
    menus: &'a Looks,
    looks: &'a crate::waypoints::Looks,
    ground: &'a tgmap::Ground,
    /// How far across the map is.
    size: f32,
}

impl Giving<'_, '_> {
    /// Tells the player the order refuses `about`, which calls it off.
    fn refuse(&mut self, about: About, by: Option<By>) -> Aimed {
        self.refused.write(Refused { about, by });
        Aimed::Done
    }

    fn fail(&mut self, text: String, about: Option<About>, at: Option<[f32; 2]>) {
        self.failed.write(Failed { text, about, at });
    }

    fn acknowledge(&mut self, given: &[usize]) {
        let (sim, player) = (self.sim, self.player);
        crate::commanding::acknowledge(
            sim,
            Some(self.ground),
            self.sounds,
            self.time,
            player,
            given,
        );
    }

    /// Gives each of `given` the command `command` makes for it, answering
    /// if any took it. Returns whether any did.
    fn give_all(&mut self, given: &[usize], command: impl Fn(usize) -> tgsim::Command) -> bool {
        let (took, _) =
            crate::commanding::give_each(self.sim, self.orders, self.player, given, command);
        if !took.is_empty() {
            self.acknowledge(given);
        }
        !took.is_empty()
    }

    /// Sends `given` to `point` for `aim`.
    fn send(&mut self, given: &[usize], point: [f32; 2], aim: Aim) {
        let together = (aim, self.looks.together(aim));
        crate::commanding::send(
            self.sim,
            self.orders,
            self.player,
            given,
            (point, None),
            together,
            self.size,
        );
    }

    /// Has each of `selected` that recruits as a lone unit, such as a
    /// battleship, deliver the `i`th of the menu of the one at `u` to the
    /// ground at `at`, each aiming at its own place round it as a move
    /// does ([commands#deploy-to-location-several-selected]). Only the map
    /// aims one, and a place none can land goes on being aimed.
    ///
    /// [commands#deploy-to-location-several-selected]: ../../../../docs/spec/commands.toml
    fn deliver_from(&mut self, selected: &[usize], u: usize, i: usize, at: Pointing) -> Aimed {
        let recruiter = Some(tgsim::Target::Unit(u));
        let organization = self
            .menus
            .delivered(self.sim, recruiter, Page::Delivering(i));
        let (Some(organization), Some(point)) = (organization, at.ground()) else {
            return Aimed::KeepAiming;
        };
        if !self
            .sim
            .room_to_land(self.player, &organization.template, point)
        {
            return Aimed::KeepAiming;
        }
        let template = organization.template.clone();
        let places = crate::commanding::spread(self.sim, selected, point, self.size);
        let mut refused = None;
        for (&r, to) in selected.iter().zip(places) {
            if self.sim.recruiting_unit(r).is_none() {
                continue;
            }
            let deliver = tgsim::Command::DeliverFrom {
                organization: r,
                template: template.clone(),
                to,
            };
            if let Err(e) = self.orders.give(self.sim, self.player, deliver) {
                debug!("can't deliver {template}: {e:?}");
                refused.get_or_insert(e);
            }
        }
        // The money may have gone since it was aimed; the rest go unsaid.
        if refused == Some(tgsim::Refused::Unaffordable) {
            let (sim, menus, log) = (self.sim, self.menus, self.log);
            let at = tgsim::Target::Unit(u);
            if let Some(text) =
                super::press::recruit_refused(sim, menus, log, at, i, refused.unwrap())
            {
                let about = About::Organization(sim.units[u].organization);
                self.fail(text, Some(about), None);
            }
        }
        Aimed::Done
    }

    /// Delivers the `i`th of the building `chosen`'s menu to the ground at
    /// `at`. Only the map aims one, and a place it can't land goes on being
    /// aimed.
    fn deliver(&mut self, chosen: Option<usize>, i: usize, at: Pointing) -> Aimed {
        let recruiter = chosen.map(tgsim::Target::Building);
        let organization = self
            .menus
            .delivered(self.sim, recruiter, Page::Delivering(i));
        let (Some(b), Some(organization), Some(point)) = (chosen, organization, at.ground()) else {
            return Aimed::KeepAiming;
        };
        let deliver = tgsim::Command::Deliver {
            building: b,
            template: organization.template.clone(),
            to: point,
        };
        match self.orders.give(self.sim, self.player, deliver) {
            Ok(()) => {}
            Err(tgsim::Refused::NoRoom) => return Aimed::KeepAiming,
            // The money may have gone since it was aimed, and limits aren't
            // checked until the order is given here.
            Err(e) => {
                if e != tgsim::Refused::Unaffordable {
                    debug!("can't deliver {}: {e:?}", organization.template);
                }
                let (sim, menus, log) = (self.sim, self.menus, self.log);
                let at = tgsim::Target::Building(b);
                if let Some(text) = super::press::recruit_refused(sim, menus, log, at, i, e) {
                    self.fail(text, Some(About::Building(b)), None);
                }
            }
        }
        Aimed::Done
    }

    /// Gives `aim` to `given`, on what's at `focus` or at `at`.
    fn order(&mut self, aim: Aim, given: &[usize], focus: crate::Focus, at: Pointing) -> Aimed {
        let point = at.point();
        // A flare is no enemy's and has no body: what's given on a thing
        // refuses it, and the rest take the place it's at.
        if let crate::Focus::Flare(id) = focus
            && let Some(flare) = self.sim.flare(id)
            && matches!(aim, Aim::Attack | Aim::Bombard | Aim::Repair)
        {
            if let Some(log) = self.log {
                let said = log.look.said(
                    "ui_error_command_target_actor|ss",
                    "%s is an invalid target for %s",
                );
                let name = log.look.name(flare.template.as_str());
                let text = fill(&said, &[&name, self.menus.order(aim)]);
                self.fail(text, None, Some(self.sim.flare_position(flare)));
            }
            return Aimed::Done;
        }
        match aim {
            Aim::Repair => self.repair(given, focus),
            Aim::Bombard => self.bombard(given, focus, point),
            Aim::Attack => self.attack(given, focus, point),
            Aim::Guard => self.guard(given, focus, at),
            Aim::Unpack => self.unpack(given, point),
            // Enemy marks are all a minimap click picks out, to attack;
            // running there runs to the place.
            Aim::Run => {
                let focus = at.ground().map_or(crate::Focus::Nothing, |_| focus);
                self.run(given, focus, point)
            }
            Aim::Move => {
                let focus = at.ground().map_or(crate::Focus::Nothing, |_| focus);
                self.acknowledge(given);
                let (sim, player) = (self.sim, self.player);
                let (rest, point) =
                    crate::commanding::onto(sim, self.orders, player, given, focus, point);
                self.send(&rest, point, aim);
                Aimed::Done
            }
            Aim::Explore => {
                self.acknowledge(given);
                self.send(given, point, aim);
                Aimed::Done
            }
        }
    }

    /// Runs those of `given` that can run now to `point`, or, aimed at a
    /// thing, moves them onto it as a right click would.
    fn run(&mut self, given: &[usize], focus: crate::Focus, point: [f32; 2]) -> Aimed {
        let (sim, player) = (self.sim, self.player);
        let run = |r| tgsim::Command::Run {
            organization: r,
            to: point,
            facing: None,
        };
        let running: Vec<usize> = (given.iter().copied())
            .filter(|&r| sim.check(player, &run(r)).is_ok())
            .collect();
        let (rest, point) =
            crate::commanding::onto(sim, self.orders, player, &running, focus, point);
        if !running.is_empty() {
            self.acknowledge(&running);
        }
        self.send(&rest, point, Aim::Run);
        Aimed::Done
    }

    fn repair(&mut self, given: &[usize], focus: crate::Focus) -> Aimed {
        let Some(piece) = focus.piece() else {
            let text = fill(&self.menus.no_target, &[self.menus.order(Aim::Repair)]);
            self.fail(text, None, None);
            return Aimed::Done;
        };
        let repair = |r| tgsim::Command::Repair {
            organization: r,
            piece,
        };
        if crate::commanding::site(self.sim, piece) || !self.give_all(given, repair) {
            return self.refuse(About::from(piece), Some(Aim::Repair.into()));
        }
        Aimed::Done
    }

    fn bombard(&mut self, given: &[usize], focus: crate::Focus, point: [f32; 2]) -> Aimed {
        // It refuses only what's the player's own or an ally's; the rest
        // is down to what each regiment can shell.
        if let Struck::Friend(about) = attack_at(self.sim, self.player, focus) {
            return self.refuse(about, Some(Aim::Bombard.into()));
        }
        let on = focus.piece();
        let target = on.map_or(tgsim::Shelled::Place(point), tgsim::Shelled::Thing);
        let bombard = |r| tgsim::Command::Bombard {
            organization: r,
            target,
        };
        if !self.give_all(given, bombard) && on.is_none() {
            let text = self.menus.no_bombard.clone();
            self.fail(text, None, Some(point));
        }
        Aimed::Done
    }

    fn attack(&mut self, given: &[usize], focus: crate::Focus, point: [f32; 2]) -> Aimed {
        match attack_at(self.sim, self.player, focus) {
            Struck::Friend(about) => self.refuse(about, Some(Aim::Attack.into())),
            Struck::Neutral(about) => self.refuse(about, None),
            Struck::Ground => {
                self.acknowledge(given);
                self.send(given, point, Aim::Attack);
                Aimed::Done
            }
            Struck::Enemy(e) => {
                // An enemy none of them can attack is no target either.
                let (sim, player) = (self.sim, self.player);
                if !crate::commanding::attack_enemy(sim, self.orders, player, given, e) {
                    return self.refuse(About::from(e), None);
                }
                self.acknowledge(given);
                Aimed::Done
            }
        }
    }

    fn guard(&mut self, given: &[usize], focus: crate::Focus, at: Pointing) -> Aimed {
        // A flare is guarded beside, until it goes.
        if let crate::Focus::Flare(id) = focus
            && self.sim.flare(id).is_some()
        {
            self.give_all(given, |r| tgsim::Command::GuardFlare {
                organization: r,
                flare: id,
            });
            return Aimed::Done;
        }
        // Enemy marks are all a minimap click picks out, to attack;
        // guarding there guards the place.
        if at.ground().is_some()
            && let Some(about) = enemy_at(self.sim, self.player, focus)
        {
            return self.refuse(about, Some(Aim::Guard.into()));
        }
        if let Some(piece) = guard_at(self.sim, self.player, given, focus) {
            let guard = |r| tgsim::Command::GuardPiece {
                organization: r,
                piece,
            };
            return match self.give_all(given, guard) {
                true => Aimed::Done,
                false => Aimed::KeepAiming,
            };
        }
        self.acknowledge(given);
        self.send(given, at.point(), Aim::Guard);
        Aimed::Done
    }

    /// Unpacks the one truck `given` at `point`; anywhere it won't, the
    /// order waits for another click.
    fn unpack(&mut self, given: &[usize], point: [f32; 2]) -> Aimed {
        let &[r] = given else {
            return Aimed::KeepAiming;
        };
        let unpacks = self.sim.organizations[r].unpacks.as_ref();
        let at = unpacks.map_or(point, |u| self.sim.place_preview(&u.building, point));
        let fits = |u| {
            self.sim
                .room_to_aim_unpack(self.player, u, at, UNPACK_FACING)
        };
        if !unpacks.is_none_or(fits) {
            return Aimed::KeepAiming;
        }
        let unpack = tgsim::Command::Unpack {
            organization: r,
            at,
            facing: UNPACK_FACING,
        };
        if self.orders.give(self.sim, self.player, unpack).is_err() {
            return Aimed::KeepAiming;
        }
        self.acknowledge(given);
        Aimed::Done
    }
}

#[cfg(test)]
mod tests {
    use tgdata::CommandId;

    use super::*;

    fn order(ids: &str) -> usize {
        ORDERS
            .iter()
            .position(|(o, _)| *o == CommandId::from(ids))
            .unwrap()
    }

    /// What the data lets a right click give, each command with whether on
    /// a thing and on a place.
    fn allowing(allowed: &[(&str, bool, bool)]) -> GameHas {
        let mut has = GameHas::default();
        for &(ids, thing, place) in allowed {
            has.hot[order(ids)] = tgdata::Hot { thing, place };
        }
        has
    }

    /// As both games' data has it.
    fn stock() -> GameHas {
        allowing(&[("move", true, true), ("repair", true, false)])
    }

    #[test]
    fn a_narrowed_right_click_goes_to_those_that_have_its_command() {
        let sim = crate::orders::testing::fresh();
        let takers = |i, focus, has| takers(&sim, Some(1), &[0], has, i, focus);
        // Run on the ground, and on any thing, the enemy's included.
        let run = order("retreat");
        assert_eq!(takers(run, crate::Focus::Nothing, stock()), [0]);
        assert_eq!(takers(run, crate::Focus::Organization(1), stock()), [0]);
        // Only a packed truck has Unpack.
        assert!(takers(order("unpack"), crate::Focus::Nothing, stock()).is_empty());
        // With nothing a right click gives on a place, there's no drag to
        // give it on the ground (`commands#alt-right-click-facing`).
        let things = allowing(&[("move", true, false)]);
        assert!(takers(run, crate::Focus::Nothing, things).is_empty());
        assert_eq!(takers(run, crate::Focus::Organization(1), things), [0]);
    }

    #[test]
    fn a_right_click_gives_the_first_command_the_data_allows_there() {
        // `commands#right-click-command`
        use crate::Focus::{Flare, Nothing, Organization};
        let mut sim = crate::orders::testing::fresh();
        sim.units[0].fighter = Some(tgdata::Fighter {
            weapons: vec![tgdata::Weapon {
                range: 10.0,
                ..Default::default()
            }],
            ..Default::default()
        });
        let given = |focus, has| hot(&sim, 1, &[0], has, focus);
        let (attack, moves) = (Some(order("kill")), Some(order("move")));
        for focus in [Nothing, Organization(0), Organization(1), Flare(1)] {
            assert_eq!(given(focus, stock()), moves);
            assert_eq!(given(focus, allowing(&[])), None);
        }
        let attacking = allowing(&[("kill", true, false), ("move", true, true)]);
        assert_eq!(given(Organization(1), attacking), attack);
        assert_eq!(given(Organization(0), attacking), moves, "its own");
        assert_eq!(given(Flare(1), attacking), moves);
        assert_eq!(given(Nothing, attacking), moves, "only on things");
        // Not among those a right click chooses from.
        let running = allowing(&[("retreat", true, true)]);
        assert_eq!(given(Nothing, running), None);
    }

    #[test]
    fn a_right_click_repairs_its_own_sides_buildings_and_sites_but_moves_to_a_neutrals() {
        // `commands#right-click-repair`, player 3 being neutral.
        for constructing in [false, true] {
            for (owner, command) in [(1, "repair"), (3, "move")] {
                let mut sim = crate::orders::testing::damaged_building(owner);
                sim.buildings[0].constructing = constructing;
                let on = crate::Focus::Building(0);
                assert_eq!(hot(&sim, 1, &[0], stock(), on), Some(order(command)));
            }
        }
        // Nor one that isn't damaged.
        let mut sim = crate::orders::testing::damaged_building(1);
        sim.buildings[0].health = 100.0;
        let on = crate::Focus::Building(0);
        assert_eq!(hot(&sim, 1, &[0], stock(), on), Some(order("move")));
    }

    #[test]
    fn attacks_strike_only_enemies() {
        use crate::Focus::{Building, Nothing, Organization};
        use tgsim::Relation::{Ally, Enemy, Itself, Neutral};
        let enemy = |p| Struck::Enemy(p);
        let at = tgsim::Piece::Organization(3);
        assert_eq!(struck(Organization(3), Some(Enemy)), enemy(at));
        for friend in [Itself, Ally] {
            let refused = |about| Struck::Friend(about);
            assert_eq!(
                struck(Organization(3), Some(friend)),
                refused(About::Organization(3))
            );
            assert_eq!(
                struck(Building(3), Some(friend)),
                refused(About::Building(3))
            );
        }
        let neutral = Struck::Neutral(About::Organization(3));
        assert_eq!(struck(Organization(3), Some(Neutral)), neutral);
        let at = tgsim::Piece::Building(3);
        assert_eq!(struck(Building(3), Some(Enemy)), enemy(at));
        assert_eq!(struck(Nothing, None), Struck::Ground);
    }
}
