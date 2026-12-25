//! Which orders and menu entries the grid offers, and the slots they
//! take.

use std::collections::HashMap;

use bevy::prelude::*;
use tgdata::{CommandId, Hot, Id};
use tgsim::{Lacking, Researchable};

use super::looks::{Looks, look_of};
use super::press::{first_hq, sell_command};
use super::{
    AIR_AFTER, AIR_ATTACK, AIR_RECON, COMMAND_ALL, DISBAND, ESCORT_OFF, ESCORT_ON, Entry, Face,
    Give, MENU_CANCEL, MOST_ALLIES, Menu, ONE_ALLY, ORDERS, Offer, Page, RALLY, SLOTS, Shown,
    TEAM_CHAT, Target,
};

/// Where a command's button goes: its slot and, that taken, which end of
/// the grid it takes a free one from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Place {
    pub(crate) slot: usize,
    /// Whether it takes the last free slot, rather than the first.
    pub(crate) high: bool,
}

/// Puts `entry` at `place` or, that slot taken, in the first free one, or
/// the last for one of high importance. A slot off the grid has no button.
pub(crate) fn put(out: &mut [Option<Entry>; SLOTS], place: Option<Place>, entry: Entry) {
    let Some(Place { slot, high }) = place.filter(|p| p.slot < SLOTS) else {
        return;
    };
    let free = |s: &usize| out[*s].is_none();
    let slot = match (free(&slot), high) {
        (true, _) => Some(slot),
        (false, false) => (0..SLOTS).find(free),
        (false, true) => (0..SLOTS).rev().find(free),
    };
    if let Some(s) = slot {
        out[s] = Some(entry);
    }
}

/// Puts each of `shown`, given in the game's order of commands, in its
/// slot unless one later in the order wants it; only then do those left
/// out move on, so none of them pushes another out of its own slot.
pub(crate) fn place(
    out: &mut [Option<Entry>; SLOTS],
    shown: impl DoubleEndedIterator<Item = (Option<Place>, Entry)>,
) {
    let wanted = shown.filter_map(|(p, entry)| Some((p.filter(|p| p.slot < SLOTS)?, entry)));
    let mut lost = Vec::new();
    for (place, entry) in wanted.rev() {
        match out[place.slot] {
            None => out[place.slot] = Some(entry),
            Some(_) => lost.push((place, entry)),
        }
    }
    for (place, entry) in lost.into_iter().rev() {
        put(out, Some(place), entry);
    }
}

/// The buttons a selected building has: where its menus' and rally point
/// buttons go, which menu each thing it recruits is in and how it's
/// offered, and where its Pack button goes, if it packs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BuildingButtons<'a> {
    deploy: Option<Place>,
    location: Option<Place>,
    recruits: &'a [(Menu, Offer)],
    research: Option<Place>,
    /// How it offers each technology it lists, in its menu's order.
    researches: &'a [Researchable],
    rally: Option<Place>,
    pack: Option<Place>,
    /// Where its Sell button goes, while it can be sold.
    sell: Option<Place>,
    /// Where Disband goes for an unpacked HQ while it can't be sold
    /// instead, as under siege.
    disband: Option<Place>,
    /// Where its Cancel button goes, while it's a site going up, which
    /// has no other.
    site: Option<Place>,
    /// Where an airfield's Air Attack and Air Recon buttons go, while
    /// enough of their planes are ready.
    air_attack: Option<Place>,
    air_recon: Option<Place>,
    /// Where an airfield's escort switch goes.
    escort: Option<Place>,
}

/// Where the selected lone units' buttons beside their orders go: the
/// carriers' Air Attack and Air Recon while enough of some carrier's
/// planes are ready, and the escort switch while one has an escort group;
/// and Deploy to Location while the recruiting unit the menu is of, such
/// as a battleship, offers some of what it lists, as `recruits` has it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AirButtons<'a> {
    pub(crate) air_attack: Option<Place>,
    pub(crate) air_recon: Option<Place>,
    pub(crate) escort: Option<Place>,
    pub(crate) location: Option<Place>,
    pub(crate) recruits: &'a [(Menu, Offer)],
}

/// Whether `menu` of `recruits` has anything to show.
fn offers(recruits: &[(Menu, Offer)], menu: Menu) -> bool {
    (recruits.iter()).any(|&(m, offer)| m == menu && offer != Offer::Hidden)
}

impl BuildingButtons<'_> {
    /// Whether `menu` has anything to show.
    fn offers(&self, menu: Menu) -> bool {
        offers(self.recruits, menu)
    }
}

/// Lays out the entries of `menu` from `recruits`, with Cancel: the other
/// menu's take no place; hidden ones keep theirs empty.
fn recruit_menu(out: &mut [Option<Entry>; SLOTS], recruits: &[(Menu, Offer)], menu: Menu) {
    let ours = (recruits.iter().enumerate()).filter(|(_, (m, _))| *m == menu);
    for ((i, &(_, offer)), slot) in ours.zip(&mut out[..MENU_CANCEL]) {
        if offer != Offer::Hidden {
            *slot = Some(Entry::Recruit(i));
        }
    }
    out[MENU_CANCEL] = Some(Entry::Cancel);
}

/// Which of [`ORDERS`] the selection has: packed buildings move, stop and,
/// one at a time, unpack; anything else has the rest, but only regiments run,
/// and Move is for what moves, and Guard for regiments that do. What's
/// unpacking, or no player commands, has none, and with several selected an
/// order shows while any of the rest has it, but those the data offers only
/// to one thing selected alone don't. What isn't attached to an HQ can be
/// disbanded, unless it's a lone unit with a construction part, as a
/// battleship is; what is attached can detach from it instead, and while it
/// fights Disband is greyed. What isn't engaged can attach to an HQ while
/// some HQ of its side takes its kind, and where the game has heroes a
/// company can take one on or let one go. Rout shows while any of them could
/// rout now. Two or more have the Group Behavior switch of their current
/// group, `behavior`, to flip.
pub(crate) fn offered(
    sim: &tgsim::World,
    player: Option<u32>,
    selected: &[usize],
    has: GameHas,
    behavior: Option<bool>,
) -> [bool; ORDERS.len()] {
    let one = selected.len() == 1;
    let selected: Vec<usize> = (selected.iter().copied())
        .filter(|&r| !sim.unpacking(r) && !sim.uncommanded_organization(r))
        .collect();
    let selected = &selected[..];
    let any = |f: &dyn Fn(&tgsim::Organization) -> bool| {
        selected.iter().any(|&r| f(&sim.organizations[r]))
    };
    let packed = |&r: &usize| sim.organizations[r].unpacks.is_some();
    let all_packed = !selected.is_empty() && selected.iter().all(packed);
    // A company leads with its captain, whose place a hero takes.
    let led = has.heroes
        && (selected.iter())
            .any(|&r| sim.organizations[r].leader.is_some() && !sim.lone(r) && !packed(&r));
    let hqs = sim.hqs();
    let attachable = (selected.iter())
        .any(|&r| sim.organizations[r].engaged.is_empty() && hqs.iter().any(|h| sim.suits(h, r)));
    let rout = selected.iter().any(|&r| can(sim, player, Give::Rout, r));
    let builds = builder(sim, selected).is_some();
    let repairs = selected.iter().any(|&r| repairs(sim, r));
    let bombards = selected.iter().any(|&r| sim.offers_bombard(r));
    let attacks = selected.iter().any(|&r| sim.offers_attack(r));
    let mut out = ORDERS.map(|(ids, _)| match ids {
        CommandId::GroupBehaviorEnable => behavior == Some(false),
        CommandId::GroupBehaviorDisable => behavior == Some(true),
        _ if selected.is_empty() => false,
        CommandId::Construct => builds,
        CommandId::Repair => repairs,
        CommandId::Unpack => all_packed && one,
        CommandId::Rout => rout,
        CommandId::Explore => selected.iter().any(|&r| sim.explores(r)),
        CommandId::Kill => !all_packed && attacks,
        CommandId::Bombard => bombards,
        CommandId::HqAttach => attachable,
        CommandId::HqDetach => any(&|r| r.hq.is_some()),
        CommandId::Move => selected.iter().any(|&r| sim.moves(r)),
        CommandId::Guard => selected.iter().any(|&r| sim.guards(r)),
        CommandId::Retreat => selected.iter().any(|&r| !sim.lone(r)),
        CommandId::Disband => {
            (selected.iter()).any(|&r| sim.organizations[r].hq.is_none() && sim.disbands(r))
        }
        CommandId::Attach | CommandId::Detach => led,
        _ => true,
    });
    for (offered, &alone) in out.iter_mut().zip(&has.alone) {
        *offered &= one || !alone;
    }
    out
}

/// The first of the selected organizations that can build anything, which
/// the Build menu is for.
pub(crate) fn builder(sim: &tgsim::World, selected: &[usize]) -> Option<usize> {
    (selected.iter().copied())
        .find(|&r| sim.organizations[r].unpacks.is_none() && !sim.buildable(r).is_empty())
}

/// What the Build menu offers the selection.
pub(crate) fn builds(sim: &tgsim::World, selected: &[usize]) -> Vec<Id> {
    let mut out = builder(sim, selected).map_or(Vec::new(), |r| sim.buildable(r));
    out.retain(|t| sim.rules().buildable.contains_key(t));
    out
}

/// Whether the organization at `r` has a member that repairs.
pub(crate) fn repairs(sim: &tgsim::World, r: usize) -> bool {
    let fighter = |u: usize| sim.units[u].fighter.as_ref();
    sim.organizations[r].unpacks.is_none()
        && (sim.survivors(r)).any(|u| fighter(u).is_some_and(|f| !f.repairs.is_empty()))
}

/// Whether `player` could give `give` to the organization at `r` now.
pub(crate) fn can(sim: &tgsim::World, player: Option<u32>, give: Give, r: usize) -> bool {
    let command = || give.command(r);
    player.is_some_and(|p| command().is_some_and(|c| sim.check(p, &c).is_ok()))
}

/// What the game's data has that some orders need, which a match can't
/// change.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GameHas {
    heroes: bool,
    /// Per [`ORDERS`], whether it's offered only with one thing selected.
    pub(crate) alone: [bool; ORDERS.len()],
    /// The same for Air Attack, Air Recon and either Escort.
    pub(crate) air_alone: [bool; 3],
    /// Per [`ORDERS`], what a right click may give it on.
    pub(crate) hot: [Hot; ORDERS.len()],
    /// The same for Set Rally Point.
    pub(crate) hot_rally: Hot,
}

impl GameHas {
    pub(crate) fn of(
        rules: &tgsim::Rules,
        commands: &HashMap<CommandId, tgdata::Command>,
    ) -> GameHas {
        let alone = |ids: &CommandId| commands.get(ids).is_some_and(|c| c.alone);
        let hot = |ids: &CommandId| commands.get(ids).map_or(Hot::default(), |c| c.hot);
        GameHas {
            heroes: !rules.heroes.is_empty(),
            alone: ORDERS.map(|(ids, _)| alone(&ids)),
            hot: ORDERS.map(|(ids, _)| hot(&ids)),
            hot_rally: hot(&RALLY),
            air_alone: [
                alone(&AIR_ATTACK),
                alone(&AIR_RECON),
                alone(&ESCORT_ON) || alone(&ESCORT_OFF),
            ],
        }
    }
}

/// Where the team commands go, for a player with allies: the button
/// opening them, how many allies the ally page offers, and each team
/// command offered for whom they're for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TeamButtons<'a> {
    pub(crate) button: Option<Place>,
    pub(crate) allies: usize,
    /// Per team command, its place, none for one not offered.
    pub(crate) menu: &'a [Option<Place>],
}

/// Whether `player` stands allied to any other side in the match, which
/// gives them the team commands.
pub fn allied(sim: &tgsim::World, player: Option<u32>) -> bool {
    let Some(player) = player else {
        return false;
    };
    let sides = &sim.sides;
    (sides.players.iter())
        .any(|p| p.id != player && sides.relation(player, p.id) == tgmap::Relation::Ally)
}

/// The sides `player` stands allied to that the ally page offers, by id,
/// in the map's order: a map's independent sides never.
pub fn allies(sim: &tgsim::World, player: Option<u32>) -> Vec<u32> {
    let Some(player) = player else {
        return Vec::new();
    };
    let sides = &sim.sides;
    (sides.players.iter())
        .filter(|p| p.id != player && !p.independent)
        .filter(|p| sides.relation(player, p.id) == tgmap::Relation::Ally)
        .map(|p| p.id)
        .collect()
}

/// Whether the team command `ids` is offered for `target`, given the
/// sides people play: those for one ally only for one, and Chat for one
/// only where a person plays it.
pub(crate) fn asks(ids: &CommandId, target: Target, people: &[u32]) -> bool {
    match target {
        Target::All => !ONE_ALLY.contains(ids),
        Target::Side(side) => *ids != TEAM_CHAT || people.contains(&side),
    }
}

/// The buttons a page has, by slot, given each of [`ORDERS`]' slot and
/// whether the selection has it, with its carriers' air buttons, or a
/// selected building's buttons, and the team commands for a player with
/// allies.
#[allow(clippy::too_many_arguments)]
pub(crate) fn layout(
    page: Page,
    slots: &[Option<Place>],
    offered: &[bool],
    building: Option<BuildingButtons>,
    air: Option<AirButtons>,
    hq: bool,
    builds: usize,
    team: Option<TeamButtons>,
) -> [Option<Entry>; SLOTS] {
    // Aiming leaves the grid on the commands, with the aimed one lit.
    let commands = matches!(
        page,
        Page::Orders
            | Page::Aiming(_)
            | Page::Rally
            | Page::AirAttack
            | Page::AirRecon
            | Page::Delivering(_)
            | Page::Placing(_)
    );
    let mut out = [None; SLOTS];
    match (page, building) {
        (Page::Allies | Page::Team(_) | Page::Flaring(..), _) if team.is_none() => {}
        (Page::Allies, _) => {
            out[0] = Some(Entry::AllAllies);
            let allies = team.map_or(0, |t| t.allies).min(MOST_ALLIES);
            for (n, slot) in (0..allies).zip(&mut out[1..MENU_CANCEL]) {
                *slot = Some(Entry::Ally(n));
            }
            out[MENU_CANCEL] = Some(Entry::TeamCancel);
        }
        (Page::Team(_) | Page::Flaring(..), _) => {
            // As in every menu, whatever slot the data gives it.
            out[MENU_CANCEL] = Some(Entry::TeamCancel);
            let menu = team.map_or(&[][..], |t| t.menu);
            let menu = (menu.iter().enumerate()).map(|(i, &p)| (p, Entry::Team(i)));
            place(&mut out, menu);
        }
        (_, Some(BuildingButtons { site: Some(p), .. })) if commands => {
            put(&mut out, Some(p), Entry::CancelSite);
        }
        (_, Some(b)) if commands => {
            // In the game's order of commands.
            let buttons = [
                (true, b.disband, Entry::Order(DISBAND)),
                (b.offers(Menu::Deploy), b.deploy, Entry::Open(Menu::Deploy)),
                (true, b.rally, Entry::Rally),
                (
                    b.offers(Menu::Location),
                    b.location,
                    Entry::Open(Menu::Location),
                ),
                (true, b.sell, Entry::Sell),
                (true, b.air_attack, Entry::AirAttack),
                (true, b.air_recon, Entry::AirRecon),
                (true, b.escort, Entry::Escort),
                (true, b.pack, Entry::Pack),
                // Only while something can be researched now
                // (`research#research-command`).
                (
                    b.researches.contains(&Researchable::Ready),
                    b.research,
                    Entry::Open(Menu::Research),
                ),
            ];
            let shown = buttons.into_iter().filter(|(shows, _, _)| *shows);
            place(&mut out, shown.map(|(_, place, entry)| (place, entry)));
        }
        (Page::Menu(Menu::Build), None) => {
            for (i, slot) in (0..builds).zip(&mut out[..MENU_CANCEL]) {
                *slot = Some(Entry::Build(i));
            }
            out[MENU_CANCEL] = Some(Entry::Cancel);
        }
        (Page::Menu(Menu::Research), Some(b)) => {
            // What's done or under way keeps its slot empty; what's hidden
            // gives its slot up.
            let shown =
                (b.researches.iter().enumerate()).filter(|(_, r)| **r != Researchable::Hidden);
            for ((i, r), slot) in shown.zip(&mut out[..MENU_CANCEL]) {
                if *r != Researchable::Taken {
                    *slot = Some(Entry::Research(i));
                }
            }
            out[MENU_CANCEL] = Some(Entry::Cancel);
        }
        (Page::Menu(menu), Some(b)) => recruit_menu(&mut out, b.recruits, menu),
        (Page::Menu(menu @ Menu::Location), None) => {
            recruit_menu(&mut out, air.map_or(&[], |a| a.recruits), menu);
        }
        (_, Some(_)) => {}
        (_, None) if commands => {
            let shown = (slots.iter().enumerate()).filter(|&(i, _)| offered[i]);
            let orders = shown.map(|(i, &p)| (p, Entry::Order(i)));
            // A carrier's air commands come between its orders, in the
            // game's order of commands.
            let (before, after): (Vec<_>, Vec<_>) =
                orders.partition(|&(_, e)| matches!(e, Entry::Order(i) if i < AIR_AFTER));
            let air = air.unwrap_or_default();
            let location = air
                .location
                .filter(|_| offers(air.recruits, Menu::Location));
            let air = [
                (location, Entry::Open(Menu::Location)),
                (air.air_attack, Entry::AirAttack),
                (air.air_recon, Entry::AirRecon),
                (air.escort, Entry::Escort),
            ];
            let air = air.into_iter().filter(|(p, _)| p.is_some());
            let all: Vec<_> = before.into_iter().chain(air).chain(after).collect();
            place(&mut out, all.into_iter());
        }
        (_, None) => {}
    }
    if hq && commands && out[COMMAND_ALL].is_none() {
        out[COMMAND_ALL] = Some(Entry::CommandAll);
    }
    let button = team.and_then(|t| t.button).map(|p| p.slot);
    if commands && let Some(slot) = button.filter(|&s| s < SLOTS && out[s].is_none()) {
        out[slot] = Some(Entry::TeamCommands);
    }
    out
}

/// Whether the building at `b` offers what it deploys and researches, and
/// where those go: not while it packs or unpacks, which take every command
/// away, nor in a structure state the data types `busy`.
fn deploys(sim: &tgsim::World, b: usize) -> bool {
    use tgsim::states::{STRUCTURE_PACKING, STRUCTURE_UNPACKING};
    let state = sim.structure_state(b);
    !matches!(state, STRUCTURE_PACKING | STRUCTURE_UNPACKING)
        && !sim.rules().busy_states.contains(&Id::from(state))
}

/// Whether the building at `b` sends planes out on `job`.
fn airfield(sim: &tgsim::World, b: usize, job: tgdata::AirJob) -> bool {
    sim.airfield(tgsim::Target::Building(b))
        .is_some_and(|a| a.group(job).is_some())
}

/// The carriers among the selected organizations, as bases: their
/// living units with a stock of aircraft.
pub(crate) fn carriers(sim: &tgsim::World, selected: &[usize]) -> Vec<tgsim::Target> {
    (selected.iter())
        .flat_map(|&r| sim.survivors(r))
        .map(tgsim::Target::Unit)
        .filter(|&t| sim.airfield(t).is_some())
        .collect()
}

/// What the grid's air buttons send planes from: the selected building,
/// or else each of the selected carriers.
pub(crate) fn air_bases(sim: &tgsim::World, selection: &crate::Selection) -> Vec<tgsim::Target> {
    match selection.building() {
        Some(b) => vec![tgsim::Target::Building(b)],
        None => carriers(sim, selection.organizations()),
    }
}

/// Whether the first of the selected carriers with an escort group has its
/// escort on, which the Escort button switches; none without one.
pub(crate) fn escorted(sim: &tgsim::World, selected: &[usize]) -> Option<bool> {
    (carriers(sim, selected).into_iter())
        .find(|&c| {
            sim.airfield(c)
                .is_some_and(|a| a.group(tgdata::AirJob::Escort).is_some())
        })
        .map(|c| sim.airbase(c).escort)
}

/// Whether pressing the button for `entry` can do anything now.
#[allow(clippy::too_many_arguments)]
pub(crate) fn ready(
    entry: Entry,
    sim: &tgsim::World,
    looks: &Looks,
    selected: &[usize],
    ordered: &[usize],
    building: Option<usize>,
    recruiter: Option<tgsim::Target>,
    local: Option<u32>,
    lacks: &[Lacking],
    researches: &[Researchable],
) -> bool {
    match entry {
        Entry::Order(i) => match (ORDERS[i].1, local) {
            (
                Some(give @ (Give::Attach | Give::Detach | Give::Disband | Give::DetachHero)),
                Some(player),
            ) => {
                let given = match give {
                    Give::Disband => ordered,
                    _ => selected,
                };
                given.iter().any(|&r| {
                    // What only money stands in the way of is pressed, and refused
                    // with word of what it costs.
                    let short = give == Give::Attach
                        && give.command(r).is_some_and(|c| {
                            sim.check(player, &c) == Err(tgsim::Refused::Unaffordable)
                        });
                    short || can(sim, Some(player), give, r)
                })
            }
            (give, _) => give.is_some(),
        },
        Entry::Research(i) => researches[i] == Researchable::Ready,
        Entry::Pack => building.is_some_and(|building| {
            let pack = tgsim::Command::Pack { building };
            local.is_some_and(|p| sim.check(p, &pack).is_ok())
        }),
        Entry::Recruit(i) => {
            let lacking = &lacks[i];
            looks.menu(sim, recruiter)[i].organization.is_some()
                && lacking.properties.is_empty()
                && lacking.structures.is_empty()
        }
        Entry::Cancel
        | Entry::AirAttack
        | Entry::AirRecon
        | Entry::Escort
        | Entry::Open(_)
        | Entry::Rally
        | Entry::CommandAll
        | Entry::Sell
        | Entry::Build(_)
        | Entry::CancelSite
        | Entry::CancelFlare
        | Entry::TeamCommands
        | Entry::AllAllies
        | Entry::Ally(_)
        | Entry::TeamCancel => true,
        // Chat opens the chat bar, the flares are placed, money is given or
        // asked for, and so are buildings; the sim has nothing for the
        // rest to do.
        Entry::Team(i) => looks.team.get(i).is_some_and(|t| {
            t.ids == TEAM_CHAT
                || matches!(
                    t.ids,
                    CommandId::TeamGiveResources
                        | CommandId::TeamRequestResources
                        | CommandId::TeamGiveActor
                        | CommandId::TeamRequestActor
                )
                || tgsim::TEAM_FLARES.iter().any(|(c, _)| *c == t.ids)
        }),
    }
}

/// Whether the button for `entry` is lit for the page it's opened.
pub(crate) fn lit(entry: Entry, page: Page) -> bool {
    match entry {
        Entry::Order(i) => {
            matches!((page, ORDERS[i].1), (Page::Aiming(a), Some(Give::Aim(b))) if a == b)
        }
        Entry::Rally => page == Page::Rally,
        Entry::AirAttack => page == Page::AirAttack,
        Entry::AirRecon => page == Page::AirRecon,
        Entry::Team(i) => matches!(page, Page::Flaring(j, _) if i == j),
        _ => false,
    }
}

/// What the grid holds for the page and the selection, whichever
/// interface draws it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn contents(
    page: Page,
    sim: &tgsim::World,
    looks: &Looks,
    selection: &crate::Selection,
    local: Option<u32>,
    behavior: Option<bool>,
    people: &[u32],
) -> Shown {
    let (selected, building) = (selection.organizations(), selection.building());
    let ordered = selection.ordered(sim);
    let hq = first_hq(sim, selected, building);
    let recruiter = super::recruiter(sim, selection);
    let menu = looks.menu(sim, recruiter);
    let lacks: Vec<Lacking> = (menu.iter())
        .map(|r| match (recruiter, &r.organization, local) {
            (Some(at), Some(organization), Some(player)) => sim.lacks_at(player, at, organization),
            _ => Lacking::default(),
        })
        .collect();
    let recruits: Vec<(Menu, Offer)> = (menu.iter().zip(&lacks))
        .map(|(r, lacking)| (r.menu, Offer::from(lacking)))
        .collect();
    let topics = looks.topics(sim, building);
    let list = building.map_or(&[][..], |b| sim.research_list(b));
    // Only what has a look, should the two ever differ.
    let list = &list[..list.len().min(topics.len())];
    let mut researches: Vec<Researchable> = match (building, local) {
        (Some(b), Some(player)) => sim.researchables(player, b),
        _ => vec![Researchable::Hidden; list.len()],
    };
    researches.truncate(list.len());
    let order_slots: Vec<Option<Place>> = looks.orders.iter().map(|(s, _)| *s).collect();
    let builds = builds(sim, selected);
    let allies = allies(sim, local);
    let team_places: Vec<Option<Place>> = (looks.team.iter())
        .map(|t| match page.team() {
            Some(target) => t.place.filter(|_| asks(&t.ids, target, people)),
            None => None,
        })
        .collect();
    let entries = layout(
        page,
        &order_slots,
        &offered(sim, local, selected, looks.has, behavior),
        building.map(|b| {
            let deploys = deploys(sim, b);
            BuildingButtons {
                deploy: looks.deploy.0.filter(|_| deploys),
                location: looks.location.0.filter(|_| deploys),
                recruits: &recruits,
                research: looks.research.0.filter(|_| deploys),
                researches: &researches,
                // Where what it raises goes matters whether or not any of it
                // can be raised now; a settlement's, while it recruits.
                rally: looks
                    .rally
                    .0
                    .filter(|_| (!menu.is_empty() && deploys) || sim.recruits_companies(b)),
                pack: looks.pack.0.filter(|_| sim.offers_pack(b)),
                sell: looks
                    .sell
                    .0
                    .filter(|_| local.is_some_and(|p| sim.check(p, &sell_command(b)).is_ok())),
                disband: (looks.orders[DISBAND].0)
                    .filter(|_| ordered.iter().any(|&r| can(sim, local, Give::Disband, r))),
                site: looks.site.filter(|_| sim.buildings[b].constructing),
                air_attack: (looks.air_attack.0).filter(|_| {
                    deploys
                        && sim.planes_ready(tgsim::Target::Building(b), tgdata::AirJob::Offensive)
                }),
                air_recon: (looks.air_recon.0).filter(|_| {
                    deploys && sim.planes_ready(tgsim::Target::Building(b), tgdata::AirJob::Recon)
                }),
                escort: (looks.escort(sim.buildings[b].airbase.escort).0)
                    .filter(|_| deploys && airfield(sim, b, tgdata::AirJob::Escort)),
            }
        }),
        building.is_none().then(|| {
            let carriers = carriers(sim, selected);
            let ready = |job| carriers.iter().any(|&c| sim.planes_ready(c, job));
            // What the data offers only to one thing selected alone.
            let [attack, recon, escort] = looks.has.air_alone.map(|a| !a || selected.len() == 1);
            AirButtons {
                air_attack: (looks.air_attack.0)
                    .filter(|_| attack && ready(tgdata::AirJob::Offensive)),
                air_recon: (looks.air_recon.0).filter(|_| recon && ready(tgdata::AirJob::Recon)),
                escort: (escorted(sim, selected).filter(|_| escort))
                    .and_then(|on| looks.escort(on).0),
                location: looks.location.0,
                recruits: &recruits,
            }
        }),
        hq.is_some(),
        builds.len(),
        allied(sim, local).then_some(TeamButtons {
            button: looks.team_commands.0,
            allies: allies.len(),
            menu: &team_places,
        }),
    );
    let faces = entries.map(|entry| {
        entry.map(|e| Face {
            icon: look_of(e, sim, looks, selected, building, recruiter, &builds)
                .icon
                .clone(),
            ready: ready(
                e,
                sim,
                looks,
                selected,
                &ordered,
                building,
                recruiter,
                local,
                &lacks,
                &researches,
            ),
            tint: match e {
                Entry::Ally(n) => (allies.get(n))
                    .and_then(|&side| sim.sides.player(side))
                    .map(|p| p.rgb),
                _ => None,
            },
        })
    });
    Shown {
        commanded: true,
        entries,
        faces,
        lacks,
        researches,
        carries: Default::default(),
        names: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Aim;

    const fn at(slot: usize) -> Option<Place> {
        Some(Place { slot, high: false })
    }

    const fn high(slot: usize) -> Option<Place> {
        Some(Place { slot, high: true })
    }

    /// The slots the game's data gives [`ORDERS`].
    const GAME: [Option<Place>; ORDERS.len()] = [
        at(1),
        at(9),
        at(6),
        at(5),
        at(4),
        at(0),
        at(3),
        at(2),
        at(10),
        at(7),
        high(11),
        at(9),
        at(9),
        at(10),
        at(10),
        at(11),
        at(4),
        at(4),
    ];

    /// Which of [`ORDERS`] the selection has, by command id.
    fn having(ids: &[&str]) -> [bool; ORDERS.len()] {
        ORDERS.map(|(id, _)| ids.contains(&id.as_str()))
    }

    /// Where [`ORDERS`]' `id` is.
    fn order(id: &str) -> Option<Entry> {
        ORDERS
            .iter()
            .position(|(i, _)| i.as_str() == id)
            .map(Entry::Order)
    }

    /// A match with a building, 0, researching if `researching`, where the
    /// data types the states `busy` lists busy.
    fn hq(busy: &[&str], researching: bool) -> tgsim::World {
        let rules = tgsim::Rules {
            busy_states: busy.iter().map(|&s| Id::from(s)).collect(),
            ..Default::default()
        };
        let mut w = crate::orders::testing::fresh_by(rules);
        w.add_buildings(&[tgmap::Building {
            id: 9,
            template: "hq".into(),
            owner: 1,
            position: [20.0, 20.0],
            facing: [0.0, -1.0],
            fighter: Default::default(),
            health: 1.0,
            zone: None,
            members: Vec::new(),
            obstacle: None,
            deploy: None,
            organization: None,
            awake: false,
            stockpile: 0.0,
            states: Vec::new(),
            uncommanded: false,
        }]);
        if researching {
            let research = tgdata::Research {
                technology: Id::from("tech"),
                grant: tgdata::Grant::Side,
                seconds: 1.0,
                cost: Default::default(),
                structures: Vec::new(),
                structures_any: false,
                properties: Vec::new(),
                properties_any: false,
            };
            w.buildings[0].queue.push_back(tgsim::Commission {
                work: tgsim::Work::Research(research),
                seconds: 10.0,
                paid: 0.0,
                to: None,
                held: true,
                id: 1,
            });
        }
        w
    }

    #[test]
    fn packing_takes_deploying_away_and_busy_structure_states_do_too() {
        let mut w = hq(&[], false);
        assert_eq!(w.structure_state(0), "structure_normal");
        assert!(deploys(&w, 0));
        // Whatever the data types them.
        w.buildings[0].unpacking = Some((0.0, 10.0));
        assert!(!deploys(&w, 0));
        // A state's type decides the rest.
        let w = hq(&[], true);
        assert_eq!(w.structure_state(0), "structure_researching");
        assert!(deploys(&w, 0));
        assert!(!deploys(&hq(&["STRUCTURE_RESEARCHING"], true), 0));
    }

    #[test]
    fn hero_orders_are_offered_only_where_the_game_has_them() {
        let mut w = crate::orders::testing::fresh();
        let ids = |offered: [bool; ORDERS.len()]| -> Vec<String> {
            (ORDERS.iter().zip(offered))
                .filter(|&(_, o)| o)
                .map(|((ids, _), _)| ids.to_string())
                .filter(|ids| ids.contains("attach") || ids.contains("detach"))
                .collect()
        };
        let heroes = GameHas {
            heroes: true,
            ..Default::default()
        };
        // No HQ takes the kind, so HQ Attach never shows.
        assert!(ids(offered(&w, None, &[0], GameHas::default(), None)).is_empty());
        // A hero takes a captain's place, which this has none of.
        assert!(ids(offered(&w, None, &[0], heroes, None)).is_empty());
        w.organizations[0].leader = Some(0);
        assert_eq!(
            ids(offered(&w, None, &[0], heroes, None)),
            ["attach", "detach"]
        );
        w.organizations[0].hq = Some(50);
        let attached = ["attach", "detach", "hq_detach"];
        assert_eq!(ids(offered(&w, None, &[0], heroes, None)), attached);
    }

    #[test]
    fn hq_attach_shows_while_an_hq_takes_the_kind_and_greys_with_no_free_place() {
        let i = ORDERS
            .iter()
            .position(|(id, _)| *id == CommandId::HqAttach)
            .unwrap();
        let w = crate::orders::testing::with_hq(0);
        assert!(offered(&w, Some(1), &[0], GameHas::default(), None)[i]);
        assert!(!can(&w, Some(1), Give::Attach, 0));
        let mut w = crate::orders::testing::with_hq(1);
        assert!(can(&w, Some(1), Give::Attach, 0));
        // Attached, its own HQ is no HQ to go to.
        w.apply(1, tgsim::Command::Attach { organization: 0 })
            .unwrap();
        assert!(offered(&w, Some(1), &[0], GameHas::default(), None)[i]);
        assert!(!can(&w, Some(1), Give::Attach, 0));
    }

    #[test]
    fn what_the_data_offers_only_alone_shows_only_with_one_selected() {
        let w = crate::orders::testing::fresh();
        let mut has = GameHas::default();
        let i = |id: &str| {
            ORDERS
                .iter()
                .position(|(ids, _)| ids.as_str() == id)
                .unwrap()
        };
        assert!(offered(&w, None, &[0, 1], has, None)[i("disband")]);
        has.alone[i("disband")] = true;
        assert!(!offered(&w, None, &[0, 1], has, None)[i("disband")]);
        assert!(offered(&w, None, &[0], has, None)[i("disband")]);
        // The rest show for the two as before.
        assert!(offered(&w, None, &[0, 1], has, None)[i("move")]);
    }

    #[test]
    fn guard_is_offered_with_move_to_regiments_that_move() {
        let mut w = crate::orders::testing::fresh();
        w.organizations[1].owner = 1;
        let has = |w: &tgsim::World, selected: &[usize], id: &str| {
            let i = ORDERS.iter().position(|(o, _)| o.as_str() == id).unwrap();
            offered(w, Some(1), selected, GameHas::default(), None)[i]
        };
        assert!(has(&w, &[0, 1], "guard") && has(&w, &[0, 1], "move"));
        // A lone unit moves but has no Guard, while a regiment selected with
        // it keeps its own.
        let u = w.organizations[1].units[0];
        w.organizations[1].template = w.units[u].template.clone();
        assert!(has(&w, &[1], "move") && !has(&w, &[1], "guard"));
        assert!(has(&w, &[0, 1], "guard"));
        // Neither for a regiment of fixed things, nor while it's Exhausted.
        let v = w.organizations[0].units[0];
        w.units[v].speed_max = 0.0;
        assert!(!has(&w, &[0], "move") && !has(&w, &[0], "guard"));
        w.units[v].speed_max = 2.0;
        w.organizations[0].mind = tgsim::Mind::Exhausted;
        assert!(!has(&w, &[0], "move") && !has(&w, &[0], "guard"));
    }

    #[test]
    fn a_lone_unit_never_runs_and_one_with_a_construction_part_never_disbands() {
        let has = |w: &tgsim::World, selected: &[usize], id: &str| {
            let i = ORDERS.iter().position(|(o, _)| o.as_str() == id).unwrap();
            offered(w, Some(1), selected, GameHas::default(), None)[i]
        };
        let lone = |w: &mut tgsim::World| {
            w.organizations[1].owner = 1;
            let u = w.organizations[1].units[0];
            w.organizations[1].template = w.units[u].template.clone();
        };
        let mut w = crate::orders::testing::fresh();
        w.organizations[1].owner = 1;
        assert!(has(&w, &[1], "retreat") && has(&w, &[1], "disband"));
        // Lone, as a truck is: no Run, but Disband.
        lone(&mut w);
        assert!(!has(&w, &[1], "retreat") && has(&w, &[1], "disband"));
        assert!(
            w.check(1, &tgsim::Command::Disband { organization: 1 })
                .is_ok()
        );
        // With a regiment it runs, but not for one no player commands.
        assert!(has(&w, &[0, 1], "retreat"));
        w.organizations[0].uncommanded = true;
        assert!(!has(&w, &[0, 1], "retreat") && has(&w, &[0, 1], "move"));
        w.organizations[0].uncommanded = false;
        // Lone with a construction part, as a battleship is: no Disband.
        let mut w = crate::orders::testing::fresh_by(tgsim::Rules {
            constructed: [Id::from("soldier")].into(),
            ..Default::default()
        });
        lone(&mut w);
        assert!(!has(&w, &[1], "retreat") && !has(&w, &[1], "disband"));
        assert!(
            w.check(1, &tgsim::Command::Disband { organization: 1 })
                .is_err()
        );
    }

    #[test]
    fn rout_is_offered_only_in_a_fight() {
        let mut w = crate::orders::testing::fresh();
        let i = ORDERS
            .iter()
            .position(|(id, _)| *id == CommandId::Rout)
            .unwrap();
        let routs = |w: &tgsim::World, player, selected: &[usize]| {
            offered(w, Some(player), selected, GameHas::default(), None)[i]
        };
        w.organizations[0].morale_max = 50.0;
        w.organizations[0].morale = 50.0;
        assert!(!routs(&w, 1, &[0]));
        w.organizations[0]
            .engaged
            .push(tgsim::Piece::Organization(1));
        assert!(routs(&w, 1, &[0]));
        // Any one of several will do; another side's never does.
        assert!(routs(&w, 1, &[1, 0]));
        assert!(!routs(&w, 2, &[0]));
    }

    #[test]
    fn what_unpacks_has_no_orders_but_the_others_selected_keep_theirs() {
        let mut w = hq(&[], false);
        let ids = |w: &tgsim::World, selected: &[usize]| -> Vec<String> {
            let offered = offered(w, Some(1), selected, GameHas::default(), None);
            (ORDERS.iter().zip(offered))
                .filter(|&(_, o)| o)
                .map(|((ids, _), _)| ids.to_string())
                .collect()
        };
        assert!(ids(&w, &[0]).iter().any(|i| i == "disband"));
        w.organizations[0].unpacked_into = Some(0);
        w.buildings[0].unpacking = Some((0.0, 10.0));
        assert!(ids(&w, &[0]).is_empty());
        // Player 2's organization stands in for another of the selection.
        w.organizations[1].owner = 1;
        let others = ids(&w, &[0, 1]);
        assert!(others.iter().any(|i| i == "move"));
    }

    #[test]
    fn orders_take_their_slots() {
        let attached = having(&[
            "move",
            "kill",
            "retreat",
            "stop",
            "guard",
            "hq_attach",
            "hq_detach",
        ]);
        let grid = layout(Page::Orders, &GAME, &attached, None, None, false, 0, None);
        for (slot, id) in [
            (0, "move"),
            (1, "kill"),
            (3, "stop"),
            (6, "guard"),
            (11, "hq_detach"),
        ] {
            assert_eq!(grid[slot], order(id));
        }
        assert_eq!(grid.iter().flatten().count(), 7);
        let truck = having(&["move", "stop", "unpack", "disband"]);
        let grid = layout(Page::Orders, &GAME, &truck, None, None, false, 0, None);
        assert_eq!(grid[9], order("unpack"));
        assert_eq!(grid[11], order("disband"));
        assert_eq!(grid.iter().flatten().count(), 4);
    }

    #[test]
    fn of_two_wanting_a_slot_the_later_keeps_it_and_the_other_moves_on() {
        // As never happens in the game: Detach from HQ beside Disband, and
        // Attach to HQ beside Rout.
        let both = having(&[
            "move",
            "kill",
            "retreat",
            "stop",
            "guard",
            "hq_attach",
            "hq_detach",
            "disband",
        ]);
        let grid = layout(Page::Orders, &GAME, &both, None, None, false, 0, None);
        assert_eq!(grid[11], order("hq_detach"));
        assert_eq!(grid[10], order("hq_attach"));
        assert_eq!(grid[9], order("disband"));
        let rout = having(&["move", "guard", "rout", "hq_attach"]);
        let grid = layout(Page::Orders, &GAME, &rout, None, None, false, 0, None);
        assert_eq!(grid[10], order("hq_attach"));
        // The first slot no shown order wants, not Move's.
        assert_eq!(grid[0], order("move"));
        assert_eq!(grid[1], order("rout"));
    }

    #[test]
    fn the_build_menu_lists_what_can_be_built_and_sites_offer_only_cancel() {
        // Not with Group Behavior's, which would take Construct's slot.
        let all = ORDERS.map(|(id, _)| !id.as_str().starts_with("group_behavior"));
        let menu = layout(
            Page::Menu(Menu::Build),
            &GAME,
            &all,
            None,
            None,
            false,
            3,
            None,
        );
        let built: Vec<Option<Entry>> = (0..3).map(|i| Some(Entry::Build(i))).collect();
        assert_eq!(menu[..3], built[..]);
        assert_eq!(menu.iter().flatten().count(), 4);
        assert_eq!(menu[MENU_CANCEL], Some(Entry::Cancel));
        let grid = layout(Page::Orders, &GAME, &all, None, None, false, 3, None);
        assert_eq!(grid[4], order("construct"));
        assert_eq!(grid[5], order("repair"));
        let site = BuildingButtons {
            deploy: at(0),
            location: None,
            recruits: &[],
            research: None,
            researches: &[],
            rally: at(5),
            pack: at(9),
            sell: None,
            disband: None,
            site: high(11),
            air_attack: None,
            air_recon: None,
            escort: None,
        };
        let grid = layout(Page::Orders, &GAME, &all, Some(site), None, false, 0, None);
        assert_eq!(grid[11], Some(Entry::CancelSite));
        assert_eq!(grid.iter().flatten().count(), 1);
    }

    #[test]
    fn hqs_have_a_button_for_their_organizations_where_nothing_else_is() {
        let truck = having(&["move", "stop", "unpack", "disband"]);
        let grid = layout(Page::Orders, &GAME, &truck, None, None, true, 0, None);
        assert_eq!(grid[COMMAND_ALL], Some(Entry::CommandAll));
        assert_eq!(grid.iter().flatten().count(), 5);
        // Not over an order, nor while one's aimed.
        let mut slots = GAME;
        let moving = ORDERS
            .iter()
            .position(|(id, _)| *id == CommandId::Move)
            .unwrap();
        slots[moving] = at(COMMAND_ALL);
        let grid = layout(Page::Orders, &slots, &truck, None, None, true, 0, None);
        assert_eq!(grid[COMMAND_ALL], order("move"));
        let grid = layout(
            Page::Aiming(Aim::Move),
            &GAME,
            &truck,
            None,
            None,
            true,
            0,
            None,
        );
        assert!(grid.contains(&Some(Entry::CommandAll)));
    }

    /// The team commands' places as the game's data gives them: Attack,
    /// Defend, Explore, the four gifts and requests, Build, Chat and
    /// Report, and the way back.
    const TEAM: [Option<Place>; 10] = [
        at(0),
        at(1),
        at(3),
        at(4),
        at(5),
        at(6),
        at(7),
        at(2),
        at(10),
        at(9),
    ];

    /// Their ids, in the same order.
    const TEAM_IDS: [&str; 10] = [
        "team_attack",
        "team_defend",
        "team_explore",
        "team_give_resources",
        "team_give_actor",
        "team_request_resources",
        "team_request_actor",
        "team_build",
        "team_chat",
        "team_report",
    ];

    /// The team commands for a player with two allies.
    fn team() -> Option<TeamButtons<'static>> {
        Some(TeamButtons {
            button: at(8),
            allies: 2,
            menu: &TEAM,
        })
    }

    #[test]
    fn the_ally_page_offers_all_allies_then_each_and_a_way_back() {
        let all = [true; ORDERS.len()];
        let grid = layout(Page::Allies, &GAME, &all, None, None, true, 0, team());
        assert_eq!(grid[0], Some(Entry::AllAllies));
        assert_eq!(grid[1], Some(Entry::Ally(0)));
        assert_eq!(grid[2], Some(Entry::Ally(1)));
        assert_eq!(grid[11], Some(Entry::TeamCancel));
        assert_eq!(grid.iter().flatten().count(), 4);
        // No more than ten allies get a button.
        let many = TeamButtons {
            allies: 14,
            ..team().unwrap()
        };
        let grid = layout(Page::Allies, &GAME, &all, None, None, true, 0, Some(many));
        assert_eq!(grid[10], Some(Entry::Ally(9)));
        assert_eq!(grid[11], Some(Entry::TeamCancel));
    }

    #[test]
    fn what_can_be_asked_depends_on_whom_it_s_for() {
        let shown = |target| {
            (TEAM_IDS.iter())
                .filter(|&&ids| asks(&ids.into(), target, &[7]))
                .count()
        };
        // All allies: no giving or asking; one ally a computer plays: no
        // chat; one a person plays: all ten.
        assert_eq!(shown(Target::All), 6);
        assert_eq!(shown(Target::Side(3)), 9);
        assert_eq!(shown(Target::Side(7)), 10);
        assert!(!asks(&CommandId::TeamGiveResources, Target::All, &[]));
        assert!(asks(&CommandId::TeamChat, Target::All, &[]));
        assert!(!asks(&CommandId::TeamChat, Target::Side(3), &[7]));
    }

    #[test]
    fn a_player_with_allies_has_the_team_commands_whatever_is_selected() {
        let truck = having(&["move", "stop", "unpack", "disband"]);
        let grid = layout(Page::Orders, &GAME, &truck, None, None, true, 0, team());
        assert_eq!(grid[8], Some(Entry::TeamCommands));
        assert_eq!(grid.iter().flatten().count(), 6);
        // With nothing of the player's selected, it's all there is.
        let none = [false; ORDERS.len()];
        let grid = layout(Page::Orders, &GAME, &none, None, None, false, 0, team());
        assert_eq!(
            grid.iter().flatten().collect::<Vec<_>>(),
            [&Entry::TeamCommands]
        );
        // Not without allies; still there while an order's aimed.
        let grid = layout(Page::Orders, &GAME, &truck, None, None, true, 0, None);
        assert!(!grid.contains(&Some(Entry::TeamCommands)));
        let grid = layout(
            Page::Aiming(Aim::Move),
            &GAME,
            &truck,
            None,
            None,
            true,
            0,
            team(),
        );
        assert!(grid.contains(&Some(Entry::TeamCommands)));
    }

    #[test]
    fn a_flare_being_aimed_keeps_the_team_commands_up_with_its_own_lit() {
        let aiming = Page::Flaring(0, Target::All);
        let grid = layout(
            aiming,
            &GAME,
            &[true; ORDERS.len()],
            None,
            None,
            true,
            0,
            team(),
        );
        let page = layout(
            Page::Team(Target::All),
            &GAME,
            &[true; ORDERS.len()],
            None,
            None,
            true,
            0,
            team(),
        );
        assert_eq!(grid, page);
        assert!(lit(Entry::Team(0), aiming));
        assert!(!lit(Entry::Team(1), aiming));
    }

    #[test]
    fn the_team_commands_take_their_slots_with_the_way_back_last() {
        let grid = layout(
            Page::Team(Target::All),
            &GAME,
            &[true; ORDERS.len()],
            None,
            None,
            true,
            0,
            team(),
        );
        let expected = [0, 1, 7, 2, 3, 4, 5, 6].map(|i| Some(Entry::Team(i)));
        assert_eq!(grid[..8], expected);
        assert_eq!(grid[8], None);
        assert_eq!(grid[9], Some(Entry::Team(9)));
        assert_eq!(grid[10], Some(Entry::Team(8)));
        assert_eq!(grid[11], Some(Entry::TeamCancel));
        // Gone with the allies.
        let grid = layout(
            Page::Team(Target::All),
            &GAME,
            &[true; ORDERS.len()],
            None,
            None,
            true,
            0,
            None,
        );
        assert_eq!(grid, [None; SLOTS]);
    }

    #[test]
    fn allies_are_who_the_player_stands_allied_to() {
        let mut players: Vec<_> = [1, 2, 3].map(crate::tests::player).into();
        for p in &mut players {
            p.relations = vec![tgmap::Relation::Enemy; 3];
        }
        // One way only: 2 doesn't have 1 as an ally. 3, independent, is an
        // ally that gives the button but isn't offered on the ally page.
        players[0].relations[1] = tgmap::Relation::Ally;
        players[0].relations[2] = tgmap::Relation::Ally;
        players[2].independent = true;
        let sides = tgsim::Sides {
            players,
            ..Default::default()
        };
        let pathing = tgmap::Pathing::uniform(8, tgmap::Domain::Land);
        let sim = tgsim::World::from_organizations(sides, pathing, &[]);
        assert!(allied(&sim, Some(1)));
        assert!(!allied(&sim, Some(2)));
        assert!(!allied(&sim, Some(3)));
        assert!(!allied(&sim, None));
        assert_eq!(allies(&sim, Some(1)), [2]);
        assert!(allies(&sim, Some(2)).is_empty());
    }

    #[test]
    fn aiming_keeps_the_commands_with_the_aimed_one_lit() {
        let all = [true; ORDERS.len()];
        let grid = |page| layout(page, &GAME, &all, None, None, false, 0, None);
        assert_eq!(grid(Page::Aiming(Aim::Run)), grid(Page::Orders));
        assert_eq!(grid(Page::Placing(0)), grid(Page::Orders));
        assert_eq!(grid(Page::Orders)[2], order("retreat"));
        assert!(lit(order("retreat").unwrap(), Page::Aiming(Aim::Run)));
    }

    #[test]
    fn buildings_open_a_menu_of_what_they_commission() {
        let corps = [(Menu::Deploy, Offer::Offered); 11];
        let hq = BuildingButtons {
            deploy: at(0),
            location: high(1),
            recruits: &corps,
            research: None,
            researches: &[],
            rally: at(5),
            pack: at(9),
            sell: at(11),
            disband: None,
            site: None,
            air_attack: None,
            air_recon: None,
            escort: None,
        };
        let grid = layout(
            Page::Orders,
            &GAME,
            &[true; ORDERS.len()],
            Some(hq),
            None,
            false,
            0,
            None,
        );
        assert_eq!(grid[0], Some(Entry::Open(Menu::Deploy)));
        assert_eq!(grid[5], Some(Entry::Rally));
        assert_eq!(grid[9], Some(Entry::Pack));
        assert_eq!(grid[11], Some(Entry::Sell));
        assert_eq!(grid.iter().flatten().count(), 4);
        let depot = BuildingButtons {
            recruits: &[],
            rally: None,
            pack: None,
            sell: None,
            ..hq
        };
        assert!(
            layout(
                Page::Orders,
                &GAME,
                &[true; ORDERS.len()],
                Some(depot),
                None,
                false,
                0,
                None
            )
            .iter()
            .all(Option::is_none)
        );
        let menu = layout(
            Page::Menu(Menu::Deploy),
            &GAME,
            &[true; ORDERS.len()],
            Some(hq),
            None,
            false,
            0,
            None,
        );
        assert_eq!(menu[10], Some(Entry::Recruit(10)));
        assert_eq!(menu[MENU_CANCEL], Some(Entry::Cancel));
        let rally = layout(
            Page::Rally,
            &GAME,
            &[true; ORDERS.len()],
            Some(hq),
            None,
            false,
            0,
            None,
        );
        let orders = layout(
            Page::Orders,
            &GAME,
            &[true; ORDERS.len()],
            Some(hq),
            None,
            false,
            0,
            None,
        );
        assert_eq!(rally, orders);
        assert_eq!(rally[5], Some(Entry::Rally));
    }

    #[test]
    fn what_a_transport_carries_has_a_menu_of_its_own() {
        use Offer::{Greyed, Hidden, Offered};
        // An Infantry HQ: its amphibious organization, last, hidden.
        let infantry = [
            (Menu::Deploy, Offered),
            (Menu::Deploy, Greyed),
            (Menu::Location, Hidden),
        ];
        let hq = BuildingButtons {
            deploy: at(0),
            location: high(1),
            recruits: &infantry,
            research: None,
            researches: &[],
            rally: at(5),
            pack: None,
            sell: None,
            disband: None,
            site: None,
            air_attack: None,
            air_recon: None,
            escort: None,
        };
        let grid = layout(
            Page::Orders,
            &GAME,
            &[true; ORDERS.len()],
            Some(hq),
            None,
            false,
            0,
            None,
        );
        assert_eq!(grid[0], Some(Entry::Open(Menu::Deploy)));
        assert_eq!(grid[1], None);
        // With everything hidden it still has its rally point.
        let hidden = [(Menu::Deploy, Hidden); 2];
        let none = BuildingButtons {
            recruits: &hidden,
            ..hq
        };
        let grid = layout(
            Page::Orders,
            &GAME,
            &[true; ORDERS.len()],
            Some(none),
            None,
            false,
            0,
            None,
        );
        assert_eq!(grid[..2], [None, None]);
        assert_eq!(grid[5], Some(Entry::Rally));
        let menu = layout(
            Page::Menu(Menu::Deploy),
            &GAME,
            &[true; ORDERS.len()],
            Some(hq),
            None,
            false,
            0,
            None,
        );
        assert_eq!(
            menu[..3],
            [Some(Entry::Recruit(0)), Some(Entry::Recruit(1)), None]
        );
        // A transported organization and a truck: one in each menu, each at the
        // front; a hidden one keeps its place.
        let mixed = [
            (Menu::Location, Offered),
            (Menu::Deploy, Offered),
            (Menu::Location, Hidden),
            (Menu::Location, Greyed),
        ];
        let ship = BuildingButtons {
            recruits: &mixed,
            ..hq
        };
        let grid = layout(
            Page::Orders,
            &GAME,
            &[true; ORDERS.len()],
            Some(ship),
            None,
            false,
            0,
            None,
        );
        assert_eq!(grid[0], Some(Entry::Open(Menu::Deploy)));
        assert_eq!(grid[1], Some(Entry::Open(Menu::Location)));
        // Of three wanting one slot, the latest in the game's order keeps it
        // and the others take the first free ones in turn.
        let crowded = BuildingButtons {
            location: high(0),
            rally: at(0),
            ..ship
        };
        let grid = layout(
            Page::Orders,
            &GAME,
            &[true; ORDERS.len()],
            Some(crowded),
            None,
            false,
            0,
            None,
        );
        assert_eq!(grid[0], Some(Entry::Open(Menu::Location)));
        assert_eq!(grid[1], Some(Entry::Open(Menu::Deploy)));
        assert_eq!(grid[2], Some(Entry::Rally));
        // One of high importance counts down from the last.
        let crowded = BuildingButtons {
            sell: at(1),
            ..ship
        };
        let grid = layout(
            Page::Orders,
            &GAME,
            &[true; ORDERS.len()],
            Some(crowded),
            None,
            false,
            0,
            None,
        );
        assert_eq!(grid[1], Some(Entry::Sell));
        assert_eq!(grid[11], Some(Entry::Open(Menu::Location)));
        let deploy = layout(
            Page::Menu(Menu::Deploy),
            &GAME,
            &[true; ORDERS.len()],
            Some(ship),
            None,
            false,
            0,
            None,
        );
        assert_eq!(deploy[0], Some(Entry::Recruit(1)));
        assert_eq!(deploy.iter().flatten().count(), 2);
        let carried = layout(
            Page::Menu(Menu::Location),
            &GAME,
            &[true; ORDERS.len()],
            Some(ship),
            None,
            false,
            0,
            None,
        );
        assert_eq!(
            carried[..3],
            [Some(Entry::Recruit(0)), None, Some(Entry::Recruit(3))]
        );
    }

    #[test]
    fn research_menus_keep_slots_for_whats_done_and_close_up_whats_hidden() {
        use Researchable::{Hidden, Lacking, Ready, Taken};
        let researches = [
            Taken,
            Hidden,
            Ready,
            Lacking(vec![Id::from("depot")]),
            Ready,
        ];
        let pool = BuildingButtons {
            deploy: None,
            location: None,
            recruits: &[],
            research: at(6),
            researches: &researches,
            rally: None,
            pack: None,
            sell: None,
            disband: None,
            site: None,
            air_attack: None,
            air_recon: None,
            escort: None,
        };
        let grid = layout(
            Page::Orders,
            &GAME,
            &[true; ORDERS.len()],
            Some(pool),
            None,
            false,
            0,
            None,
        );
        assert_eq!(grid[6], Some(Entry::Open(Menu::Research)));
        assert_eq!(grid.iter().flatten().count(), 1);
        let menu = layout(
            Page::Menu(Menu::Research),
            &GAME,
            &[true; ORDERS.len()],
            Some(pool),
            None,
            false,
            0,
            None,
        );
        assert_eq!(
            menu[..4],
            [
                None,
                Some(Entry::Research(2)),
                Some(Entry::Research(3)),
                Some(Entry::Research(4))
            ]
        );
        assert_eq!(menu[MENU_CANCEL], Some(Entry::Cancel));
        // The button goes once nothing is available: done, queued, greyed
        // or barred items don't count (`research#research-command`).
        for researches in [
            &[Taken, Taken][..],
            &[Hidden, Hidden],
            &[Lacking(vec![Id::from("depot")]), Taken, Hidden],
            &[],
        ] {
            let none = BuildingButtons { researches, ..pool };
            let grid = layout(
                Page::Orders,
                &GAME,
                &[true; ORDERS.len()],
                Some(none),
                None,
                false,
                0,
                None,
            );
            assert!(grid.iter().all(Option::is_none), "{researches:?}");
        }
    }

    #[test]
    fn an_airfield_has_air_attack_air_recon_and_its_escort_switch_and_aims_them() {
        let airfield = BuildingButtons {
            deploy: None,
            location: None,
            recruits: &[],
            research: None,
            researches: &[],
            rally: None,
            pack: at(9),
            sell: None,
            disband: None,
            site: None,
            air_attack: at(4),
            air_recon: at(5),
            escort: at(9),
        };
        let all = [true; ORDERS.len()];
        let grid = layout(
            Page::Orders,
            &GAME,
            &all,
            Some(airfield),
            None,
            false,
            0,
            None,
        );
        assert_eq!(grid[4], Some(Entry::AirAttack));
        assert_eq!(grid[5], Some(Entry::AirRecon));
        // Pack keeps slot 9 over Escort, which takes the first free one
        // (`airfields#grid-slots`).
        assert_eq!(grid[9], Some(Entry::Pack));
        assert_eq!(grid[0], Some(Entry::Escort));
        let aiming = layout(
            Page::AirAttack,
            &GAME,
            &all,
            Some(airfield),
            None,
            false,
            0,
            None,
        );
        assert_eq!(aiming, grid);
        assert!(lit(Entry::AirAttack, Page::AirAttack));
        let aiming = layout(
            Page::AirRecon,
            &GAME,
            &all,
            Some(airfield),
            None,
            false,
            0,
            None,
        );
        assert_eq!(aiming, grid);
        assert!(lit(Entry::AirRecon, Page::AirRecon));
        // With too few planes ready, Air Attack and Air Recon have no
        // button at all, not a greyed one (`airfields#grid-commands`).
        let none_ready = BuildingButtons {
            air_attack: None,
            air_recon: None,
            ..airfield
        };
        let grid = layout(
            Page::Orders,
            &GAME,
            &all,
            Some(none_ready),
            None,
            false,
            0,
            None,
        );
        assert!(!grid.contains(&Some(Entry::AirAttack)) && !grid.contains(&Some(Entry::AirRecon)));
        assert_eq!(grid[0], Some(Entry::Escort));
    }

    #[test]
    fn a_besieged_unpacked_hq_offers_disband_where_sell_would_be() {
        // `buildings#disband-or-sell-button`
        assert_eq!(ORDERS[DISBAND].0, CommandId::Disband);
        let hq = BuildingButtons {
            deploy: None,
            location: None,
            recruits: &[],
            research: None,
            researches: &[],
            rally: None,
            pack: at(9),
            sell: None,
            disband: at(11),
            site: None,
            air_attack: None,
            air_recon: None,
            escort: None,
        };
        let grid = layout(
            Page::Orders,
            &GAME,
            &[true; ORDERS.len()],
            Some(hq),
            None,
            false,
            0,
            None,
        );
        assert_eq!(grid[11], Some(Entry::Order(DISBAND)));
        assert_eq!(grid[9], Some(Entry::Pack));
        assert_eq!(grid.iter().flatten().count(), 2);
    }

    #[test]
    fn a_carrier_has_its_air_buttons_among_its_orders_in_the_game_s_order() {
        // `airfields#carrier-is-airfield`, `commands#command-order`
        assert_eq!(ORDERS[AIR_AFTER - 1].0, CommandId::Unpack);
        assert_eq!(ORDERS[AIR_AFTER].0, CommandId::Attach);
        let ship = having(&[
            "kill", "bombard", "guard", "move", "stop", "retreat", "disband",
        ]);
        let air = AirButtons {
            air_attack: at(4),
            air_recon: at(5),
            escort: at(9),
            ..Default::default()
        };
        let grid = layout(Page::Orders, &GAME, &ship, None, Some(air), false, 0, None);
        assert_eq!(grid[4], Some(Entry::AirAttack));
        assert_eq!(grid[5], Some(Entry::AirRecon));
        // Escort comes after Bombard, so keeps slot 9; Bombard takes the
        // first free one.
        assert_eq!(grid[9], Some(Entry::Escort));
        assert_eq!(grid[7], order("bombard"));
        assert_eq!(grid[0], order("move"));
        // Attach comes after it, so keeps slot 9 in turn.
        let mut led = ship;
        led[AIR_AFTER] = true;
        let grid = layout(Page::Orders, &GAME, &led, None, Some(air), false, 0, None);
        assert_eq!(grid[9], order("attach"));
        assert_eq!(grid[7], order("bombard"));
        assert_eq!(grid[8], Some(Entry::Escort));
        // With too few planes ready, no Air Attack or Air Recon.
        let none_ready = AirButtons {
            air_attack: None,
            air_recon: None,
            ..air
        };
        let grid = layout(
            Page::Orders,
            &GAME,
            &ship,
            None,
            Some(none_ready),
            false,
            0,
            None,
        );
        assert!(!grid.contains(&Some(Entry::AirAttack)) && !grid.contains(&Some(Entry::AirRecon)));
        // Aimed like an airfield's.
        let aiming = layout(
            Page::AirAttack,
            &GAME,
            &ship,
            None,
            Some(air),
            false,
            0,
            None,
        );
        let orders = layout(Page::Orders, &GAME, &ship, None, Some(air), false, 0, None);
        assert_eq!(aiming, orders);
    }

    #[test]
    fn a_battleship_has_deploy_to_location_while_it_offers_what_it_lists() {
        // `commands#battleship-commands`, `commands#battleship-menus`,
        // `commands#carrier-commands`
        use Offer::{Hidden, Offered};
        let ship = having(&["bombard", "move", "stop"]);
        let both = [(Menu::Location, Offered), (Menu::Location, Offered)];
        let air = AirButtons {
            location: at(1),
            recruits: &both,
            ..Default::default()
        };
        let grid = layout(Page::Orders, &GAME, &ship, None, Some(air), false, 0, None);
        assert_eq!(grid[0], order("move"));
        assert_eq!(grid[1], Some(Entry::Open(Menu::Location)));
        assert_eq!(grid[3], order("stop"));
        assert!(!grid.contains(&Some(Entry::Open(Menu::Deploy))));
        let menu = Page::Menu(Menu::Location);
        let grid = layout(menu, &GAME, &ship, None, Some(air), false, 0, None);
        assert_eq!(grid[0], Some(Entry::Recruit(0)));
        assert_eq!(grid[1], Some(Entry::Recruit(1)));
        assert_eq!(grid[MENU_CANCEL], Some(Entry::Cancel));
        // A carrier, all it lists hidden, has no button.
        let hidden = [(Menu::Location, Hidden), (Menu::Location, Hidden)];
        let carrier = AirButtons {
            recruits: &hidden,
            ..air
        };
        let grid = layout(
            Page::Orders,
            &GAME,
            &ship,
            None,
            Some(carrier),
            false,
            0,
            None,
        );
        assert_eq!(grid[1], None);
    }
}
