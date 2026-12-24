//! Pressing a button, by the pointer, its hotkey or the driver, and the
//! order or page it gives.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui_widgets::Activate;
use tgdata::{CommandId, Id};

use crate::control_groups::ControlGroups;
use crate::intent::{Asked, Intent};
use crate::messages::{About, Failed};
use crate::{Local, Orders, Screen, Selection, Sim};

use super::card_buttons::{AimedFor, CARD_BUTTON, CardOrder, card_order};
use super::layout::{allies, builds};
use super::looks::{Looks, Recruit, TeamCommand};
use super::tips::fill;
use super::{
    AIR_ATTACK, AIR_RECON, Aim, CANCEL_FLARE, CANCEL_LOOK, CONSTRUCT, DEPLOY, DEPLOY_TO_LOCATION,
    ESCORT_OFF, ESCORT_ON, Entry, Give, Menu, ORDERS, PACK, Page, RALLY, RESEARCH, Refusal,
    SELECT_ALLY, SELL, SLOTS, Shown, TEAM_CANCEL, TEAM_CHAT, TEAM_COMMANDS, Target, WIDGET,
};

/// What the game's hotkeys call what a button does, and the button
/// itself by its slot: the [`Intent`]s that press it.
pub(crate) fn bound(
    entry: Entry,
    slot: usize,
    page: Page,
    (menu, builds, team): (&[Recruit], &[Id], &[TeamCommand]),
    researches: &[tgdata::Research],
) -> Vec<String> {
    let command = |ids: CommandId| format!("ActorCommand {ids}");
    let mut names = match entry {
        Entry::Order(i) => vec![command(ORDERS[i].0.clone())],
        Entry::Cancel if matches!(page, Page::Menu(_)) => vec!["CancelRecruit".into()],
        Entry::Cancel => vec!["ActorCommandCancel".into()],
        Entry::Open(Menu::Deploy) => vec![command(DEPLOY)],
        Entry::Open(Menu::Location) => vec![command(DEPLOY_TO_LOCATION)],
        Entry::Open(Menu::Research) => vec![command(RESEARCH)],
        Entry::Open(Menu::Build) => vec![command(CONSTRUCT)],
        Entry::Recruit(i) => vec![format!("ActorDataSelectCommand {}", menu[i].id)],
        Entry::Research(i) => {
            let technology = researches.get(i).map(|r| r.technology.as_str());
            vec![format!(
                "PropertyDataSelectCommand {}",
                technology.unwrap_or("")
            )]
        }
        Entry::Pack => vec![command(PACK)],
        Entry::Sell => vec![command(SELL)],
        Entry::Rally => vec![command(RALLY)],
        Entry::AirAttack => vec![command(AIR_ATTACK)],
        Entry::AirRecon => vec![command(AIR_RECON)],
        // Either switch, whichever shows.
        Entry::Escort => vec![command(ESCORT_ON), command(ESCORT_OFF)],
        Entry::CommandAll => vec!["CommandAll".into()],
        Entry::Build(i) => {
            let template = builds.get(i).map_or("", Id::as_str);
            vec![format!("ActorDataSelectCommand {template}")]
        }
        Entry::CancelSite => vec![command(CANCEL_LOOK)],
        Entry::CancelFlare => vec![command(CANCEL_FLARE)],
        Entry::TeamCommands => vec![TEAM_COMMANDS.into()],
        Entry::AllAllies => vec![SELECT_ALLY.into()],
        // Keys reach only the first nine.
        Entry::Ally(n) => vec![format!("{SELECT_ALLY} {}", n + 1)],
        Entry::Team(i) => {
            let ids = team.get(i).map_or("", |t| t.ids.as_str());
            vec![format!("TeamCommand {ids}")]
        }
        Entry::TeamCancel => vec![TEAM_CANCEL.into()],
    };
    names.push(widget(slot));
    names
}

/// What a script calls the button holding `entry`, by what it does in the
/// data's own words: `action.` and its command, then for an entry of a
/// menu, the template or technology it's for. Both interfaces' grids go by
/// it, so a script works with either.
pub(crate) fn called(
    entry: Entry,
    (menu, builds, team): (&[Recruit], &[Id], &[TeamCommand]),
    researches: &[tgdata::Research],
    (allies, escorted): (&[String], bool),
) -> Option<String> {
    let command = |ids: &CommandId| ids.as_str().to_string();
    let parts: Vec<String> = match entry {
        Entry::Order(i) => vec![command(&ORDERS[i].0)],
        Entry::Cancel | Entry::TeamCancel => vec!["cancel".into()],
        Entry::Open(Menu::Deploy) => vec![command(&DEPLOY)],
        Entry::Open(Menu::Location) => vec![command(&DEPLOY_TO_LOCATION)],
        Entry::Open(Menu::Research) => vec![command(&RESEARCH)],
        Entry::Open(Menu::Build) => vec![command(&CONSTRUCT)],
        Entry::Recruit(i) => {
            let recruit = menu.get(i)?;
            let opens = match recruit.menu {
                Menu::Location => DEPLOY_TO_LOCATION,
                _ => DEPLOY,
            };
            vec![command(&opens), recruit.id.clone()]
        }
        Entry::Research(i) => vec![
            command(&RESEARCH),
            researches.get(i)?.technology.to_string(),
        ],
        Entry::Pack => vec![command(&PACK)],
        Entry::Sell => vec![command(&SELL)],
        Entry::Rally => vec![command(&RALLY)],
        Entry::AirAttack => vec![command(&AIR_ATTACK)],
        Entry::AirRecon => vec![command(&AIR_RECON)],
        // The switch that shows, which turns it the other way.
        Entry::Escort => vec![command(if escorted { &ESCORT_OFF } else { &ESCORT_ON })],
        Entry::CommandAll => vec!["command_all".into()],
        Entry::Build(i) => vec![command(&CONSTRUCT), builds.get(i)?.to_string()],
        Entry::CancelSite => vec![command(&CANCEL_LOOK)],
        Entry::CancelFlare => vec![command(&CANCEL_FLARE)],
        Entry::TeamCommands => vec!["team".into()],
        Entry::AllAllies => vec!["ally".into(), "all".into()],
        Entry::Ally(n) => vec!["ally".into(), allies.get(n)?.clone()],
        Entry::Team(i) => vec!["team".into(), command(&team.get(i)?.ids)],
    };
    let parts: Vec<String> = parts.iter().map(|p| crate::ui::slug(p)).collect();
    Some(format!("action.{}", parts.join(".")))
}

/// What pressing a button reads and changes.
#[derive(SystemParam)]
pub struct Presser<'w, 's> {
    shown: Res<'w, Shown>,
    selection: ResMut<'w, Selection>,
    looks: Res<'w, Looks>,
    local: Res<'w, Local>,
    sim: Res<'w, Sim>,
    /// For where the regiments answering are heard from.
    loaded: Option<Res<'w, crate::Loaded>>,
    orders: ResMut<'w, Orders>,
    groups: ResMut<'w, ControlGroups>,
    page: ResMut<'w, Page>,
    aimed_for: ResMut<'w, AimedFor>,
    time: Res<'w, Time>,
    sounds: ResMut<'w, crate::sound::Sounds>,
    refusal: ResMut<'w, Refusal>,
    chat: ResMut<'w, crate::chat::Chat>,
    failed: MessageWriter<'w, Failed>,
    /// For the names of what's refused.
    log: Option<Res<'w, crate::messages::MessageLog>>,
    words: Res<'w, crate::confirm::Words>,
    confirming: Res<'w, crate::confirm::Confirming>,
    commands: Commands<'w, 's>,
}

impl Presser<'_, '_> {
    /// Presses the button under the card of the organization with `id`:
    /// aims Run for it alone, or has it alone rout.
    fn press_card(&mut self, id: &str) {
        let Some(player) = self.local.0 else {
            return;
        };
        let sim = &self.sim.0;
        let Some(r) = (sim.organizations.iter()).position(|o| o.id.to_string() == id) else {
            return;
        };
        match card_order(sim, Some(player), r) {
            Some(CardOrder::Run) => {
                *self.page = Page::Aiming(Aim::Run);
                self.aimed_for.0 = Some(r);
            }
            Some(CardOrder::Rout) => {
                let rout = tgsim::Command::Rout { organization: r };
                if self.orders.give(sim, player, rout).is_ok() {
                    let ground = self.loaded.as_ref().map(|l| &l.map.ground);
                    crate::commanding::acknowledge(
                        sim,
                        ground,
                        &mut self.sounds,
                        &self.time,
                        player,
                        &[r],
                    );
                }
            }
            None => {}
        }
    }

    /// Presses the button in `slot`: gives its order, aims it, opens or
    /// works the commission menu, or cancels.
    fn press(&mut self, slot: usize) {
        let (Some(entry), Some(player)) = (self.shown.entries[slot], self.local.0) else {
            return;
        };
        let sim = &self.sim.0;
        match entry {
            Entry::Order(i) => match ORDERS[i].1 {
                Some(Give::Aim(aim)) => {
                    *self.page = Page::Aiming(aim);
                    self.aimed_for.0 = None;
                }
                Some(Give::Stop) => {
                    let selected = self.selection.organizations();
                    let ground = self.loaded.as_ref().map(|l| &l.map.ground);
                    crate::commanding::acknowledge(
                        sim,
                        ground,
                        &mut self.sounds,
                        &self.time,
                        player,
                        selected,
                    );
                    self.groups.gather(&mut self.orders, player, selected);
                    for &organization in selected {
                        let stop = tgsim::Command::Stop { organization };
                        let _ = self.orders.give(sim, player, stop);
                    }
                    *self.page = Page::Orders;
                }
                Some(give @ (Give::Rout | Give::Attach | Give::Detach | Give::DetachHero)) => {
                    let mut given = false;
                    let mut short = Vec::new();
                    self.groups
                        .gather(&mut self.orders, player, self.selection.organizations());
                    for &organization in self.selection.organizations() {
                        if let Some(command) = give.command(organization) {
                            let check = sim.check(player, &command);
                            if give == Give::Attach && check == Err(tgsim::Refused::Unaffordable) {
                                short.push(organization);
                            }
                            given |= self.orders.give(sim, player, command).is_ok();
                        }
                    }
                    // An order refused outright gets no reply.
                    if given {
                        let selected = self.selection.organizations();
                        let ground = self.loaded.as_ref().map(|l| &l.map.ground);
                        crate::commanding::acknowledge(
                            sim,
                            ground,
                            &mut self.sounds,
                            &self.time,
                            player,
                            selected,
                        );
                    }
                    for r in short {
                        self.refuse_attach(r);
                    }
                }
                // A side with no heroes is refused without a word.
                Some(Give::AttachHero) if sim.heroes(player).is_empty() => {}
                // Heroes are chosen from their own menu, so a press here
                // alone only says one is wanted.
                Some(Give::AttachHero) => {
                    let about = self
                        .selection
                        .organizations()
                        .first()
                        .map(|&r| About::Organization(r));
                    let text = self.looks.choose_hero.clone();
                    self.failed.write(Failed {
                        text,
                        about,
                        at: None,
                    });
                }
                Some(Give::Disband) => {
                    let disband = match *self.selection.ordered(sim) {
                        [organization] => Some(tgsim::Command::Disband { organization }),
                        _ => None,
                    };
                    if let Some(disband) = disband {
                        self.ask(slot, player, disband);
                    }
                }
                Some(Give::Build) => *self.page = Page::Menu(Menu::Build),
                Some(Give::GroupBehavior) => self.groups.toggle(self.selection.organizations()),
                None => {}
            },
            Entry::Build(i) => *self.page = Page::Placing(i),
            Entry::CancelSite => {
                if let Some(building) = self.selection.building() {
                    let cancel = tgsim::Command::CancelConstruction { building };
                    if let Err(e) = self.orders.give(sim, player, cancel) {
                        debug!("can't cancel {}: {e:?}", sim.buildings[building].template);
                    }
                }
            }
            Entry::CancelFlare => {
                if let Some(flare) = self.selection.flare() {
                    let cancel = tgsim::Command::CancelFlare { flare };
                    if let Err(e) = self.orders.give(sim, player, cancel) {
                        debug!("can't cancel flare {flare}: {e:?}");
                    }
                }
            }
            Entry::Cancel | Entry::TeamCancel => *self.page = Page::Orders,
            Entry::TeamCommands => *self.page = Page::Allies,
            Entry::AllAllies => *self.page = Page::Team(Target::All),
            Entry::Ally(n) => {
                if let Some(&side) = allies(sim, Some(player)).get(n) {
                    *self.page = Page::Team(Target::Side(side));
                }
            }
            Entry::Team(i) => {
                let Some(target) = self.page.team() else {
                    return;
                };
                let ids = self.looks.team.get(i).map(|t| &t.ids);
                let flares = |ids| tgsim::TEAM_FLARES.iter().any(|(c, _)| c == ids);
                let aimed = self.looks.gives_building(i) || self.looks.requests_building(i);
                if ids.is_some_and(flares) || aimed {
                    *self.page = Page::Flaring(i, target);
                    return;
                }
                let way = match ids {
                    Some(CommandId::TeamGiveResources) => Some(crate::transfer::Way::Give),
                    Some(CommandId::TeamRequestResources) => Some(crate::transfer::Way::Request),
                    _ => None,
                };
                // The menu stays up while the amount is asked.
                if let (Some(way), Target::Side(ally)) = (way, target) {
                    let words = &self.looks.transfer;
                    let sides = (player, ally);
                    crate::transfer::open(&mut self.commands, words, &self.words, sides, way);
                    return;
                }
                // Chat is all the sim lets be asked; the rest stay up.
                if self.looks.team.get(i).is_some_and(|t| t.ids == TEAM_CHAT) {
                    let filter = match target {
                        Target::All => crate::chat::Filter::Allies,
                        Target::Side(side) => crate::chat::Filter::To(side),
                    };
                    self.chat.ask(filter);
                    *self.page = Page::Orders;
                }
            }
            Entry::Open(menu) => *self.page = Page::Menu(menu),
            Entry::Rally => *self.page = Page::Rally,
            Entry::AirAttack => *self.page = Page::AirAttack,
            Entry::AirRecon => *self.page = Page::AirRecon,
            Entry::Escort => {
                // Each base with an escort group takes what the button
                // shows: the switch of the building, or of the first such
                // carrier.
                let bases = super::air_bases(sim, &self.selection);
                let escorts = |&base: &tgsim::Target| {
                    sim.airfield(base)
                        .is_some_and(|a| a.group(tgdata::AirJob::Escort).is_some())
                };
                let bases: Vec<_> = bases.into_iter().filter(escorts).collect();
                if let Some(&first) = bases.first() {
                    let on = !sim.airbase(first).escort;
                    for base in bases {
                        let escort = tgsim::Command::Escort { base, on };
                        if let Err(e) = self.orders.give(sim, player, escort) {
                            debug!("can't set {base:?}'s escort: {e:?}");
                        }
                    }
                }
            }
            Entry::CommandAll => {
                let building = self.selection.building();
                // One thing alone: an HQ, or a regiment attached to one.
                let one = match self.selection.organizations() {
                    &[r] => sim.organizations[r].hq,
                    _ => None,
                };
                if let Some(hq) = shown_hq(sim, self.selection.organizations(), building).or(one) {
                    // As the game does, even where that leaves nothing
                    // selected.
                    *self.selection = Selection::of(sim.attached(hq).collect());
                }
            }
            Entry::Sell => {
                if let Some(b) = self.selection.building() {
                    self.ask(slot, player, sell_command(b));
                }
            }
            Entry::Pack => {
                if let Some(b) = self.selection.building()
                    && let Err(e) =
                        (self.orders).give(sim, player, tgsim::Command::Pack { building: b })
                {
                    debug!("can't pack {}: {e:?}", sim.buildings[b].template);
                }
            }
            Entry::Recruit(i) => {
                let recruiter = super::recruiter(sim, &self.selection);
                if let Some(tgsim::Target::Unit(u)) = recruiter {
                    self.press_unit_recruit(slot, player, u, i);
                    return;
                }
                let Some(b) = self.selection.building() else {
                    return;
                };
                let Some(recruit) = self.looks.menu(sim, recruiter).get(i) else {
                    return;
                };
                if let Some(organization) = &recruit.organization {
                    // The menu judges a press by its own look and the
                    // stockpile, before the building has its say.
                    if !self.ready(slot) {
                        return;
                    }
                    if sim.cost(b, organization) > sim.stockpile(player) {
                        self.refusal.0 = Some((slot, tgsim::Refused::Unaffordable));
                        let at = tgsim::Target::Building(b);
                        self.refuse_recruit(at, i, tgsim::Refused::Unaffordable);
                        return;
                    }
                    let template = tgdata::Id::from(recruit.id.as_str());
                    let settlement = sim.settlement_of(b);
                    let command = match settlement {
                        Some(settlement) => tgsim::Command::Recruit {
                            settlement,
                            template: template.clone(),
                            hero: None,
                        },
                        None => tgsim::Command::Commission {
                            building: b,
                            template: template.clone(),
                        },
                    };
                    // What's flown in is aimed first, and ordered where
                    // it's aimed. A settlement's companies come out of it.
                    let flown =
                        settlement.is_none() && sim.rules().airlifts.contains_key(&template);
                    if flown {
                        *self.page = Page::Delivering(i);
                        return;
                    }
                    if let Err(e) = self.orders.give(sim, player, command) {
                        debug!("can't commission {template}: {e:?}");
                        // As the game does, it says nothing for what's not
                        // offered.
                        if e != tgsim::Refused::Lacking {
                            self.refuse_recruit(tgsim::Target::Building(b), i, e);
                        }
                    }
                    *self.page = Page::Orders;
                }
            }
            Entry::Research(i) => {
                let Some(b) = self.selection.building() else {
                    return;
                };
                let Some(item) = sim.research_list(b).get(i) else {
                    return;
                };
                // Judged by the menu first, as a recruit is.
                if !self.ready(slot) {
                    return;
                }
                if sim.research_cost(item) > sim.stockpile(player) {
                    self.refuse_research(b, i, tgsim::Refused::Unaffordable);
                    return;
                }
                let command = tgsim::Command::Research {
                    building: b,
                    technology: item.technology.clone(),
                };
                let given = self.orders.give(sim, player, command);
                if let Err(e) = given {
                    debug!("can't research {}: {e:?}", item.technology);
                    self.refuse_research(b, i, e);
                }
                *self.page = Page::Orders;
            }
        }
    }
}

impl Presser<'_, '_> {
    /// Whether the button in `slot` shows as pressable.
    fn ready(&self, slot: usize) -> bool {
        self.shown.faces[slot].as_ref().is_some_and(|f| f.ready)
    }

    /// Asks the player whether they're sure, unless the options have it
    /// not ask, then gives `command` if it can still be given. What can't be
    /// given now is refused at once. Asking takes down any box already up
    /// ([message-boxes](../../../../docs/spec/message-boxes.toml#one-at-a-time)).
    fn ask(&mut self, slot: usize, player: u32, command: tgsim::Command) {
        if let Err(e) = self.sim.0.check(player, &command) {
            self.refusal.0 = Some((slot, e));
            return;
        }
        if !self.confirming.0 {
            if let Err(e) = self.orders.give(&self.sim.0, player, command.clone()) {
                debug!("can't {command:?}: {e:?}");
            }
            return;
        }
        let ok = move |_: On<Activate>, mut orders: ResMut<Orders>, sim: Res<Sim>| {
            if let Err(e) = orders.give(&sim.0, player, command.clone()) {
                debug!("can't {command:?}: {e:?}");
            }
        };
        let sure = self.words.sure.clone();
        crate::confirm::confirm(&mut self.commands, &self.words, Screen::Match, sure, ok);
    }

    /// Tells the player the selected building at `building` won't recruit
    /// the `i`th item of its menu, where the game says why.
    /// Has the `i`th entry of the menu of the lone unit at `u`, such as a
    /// battleship's, aimed for delivery, once the menu has judged the
    /// press as it does a building's
    /// ([commands#deploy-to-location-entry-press]).
    ///
    /// [commands#deploy-to-location-entry-press]: ../../../../docs/spec/commands.toml
    fn press_unit_recruit(&mut self, slot: usize, player: u32, u: usize, i: usize) {
        let sim = &self.sim.0;
        let at = tgsim::Target::Unit(u);
        let Some(recruit) = self.looks.menu(sim, Some(at)).get(i) else {
            return;
        };
        let Some(organization) = &recruit.organization else {
            return;
        };
        if !self.ready(slot) {
            return;
        }
        if sim.cost_at(at, organization) > sim.stockpile(player) {
            self.refusal.0 = Some((slot, tgsim::Refused::Unaffordable));
            self.refuse_recruit(at, i, tgsim::Refused::Unaffordable);
            return;
        }
        let template = tgdata::Id::from(recruit.id.as_str());
        if sim.rules().sealifts.contains_key(&template) {
            *self.page = Page::Delivering(i);
        }
    }

    fn refuse_recruit(&mut self, recruiter: tgsim::Target, i: usize, refused: tgsim::Refused) {
        let log = self.log.as_deref();
        let Some(text) = recruit_refused(&self.sim.0, &self.looks, log, recruiter, i, refused)
        else {
            return;
        };
        let about = match recruiter {
            tgsim::Target::Building(b) => About::Building(b),
            tgsim::Target::Unit(u) => About::Organization(self.sim.0.units[u].organization),
        };
        self.failed.write(Failed {
            text,
            about: Some(about),
            at: None,
        });
    }

    /// Tells the player their side can't afford to attach the organization
    /// at `r`, pointing at the HQ it would go to.
    fn refuse_attach(&mut self, r: usize) {
        let sim = &self.sim.0;
        let name = match self.log.as_deref() {
            Some(log) => log.look.organization(sim, r),
            None => sim.organizations[r].template.to_string(),
        };
        let cost = sim.attach_cost(r).ceil().to_string();
        let text = fill(&self.looks.recruit.attach_affording, &[&name, &cost]);
        let hq = sim.attaches_to(r);
        let building = (0..sim.buildings.len())
            .find(|&b| hq.is_some() && !sim.buildings[b].gone() && sim.hq_of(b) == hq);
        let packed = (0..sim.organizations.len()).find(|&o| hq.is_some() && sim.packed_hq(o) == hq);
        let about = building
            .map(About::Building)
            .or(packed.map(About::Organization));
        self.failed.write(Failed {
            text,
            about,
            at: None,
        });
    }

    /// Tells the player the selected building at `building` won't research
    /// the `i`th item it lists, and why.
    fn refuse_research(&mut self, building: usize, i: usize, refused: tgsim::Refused) {
        let sim = &self.sim.0;
        let Some(item) = sim.research_list(building).get(i) else {
            return;
        };
        let looks = &self.looks;
        let name = (looks.topics(sim, Some(building)).get(i))
            .map_or(item.technology.as_str(), |t| t.look.name.as_str());
        let text = match refused {
            tgsim::Refused::Unaffordable => {
                let cost = sim.research_cost(item).ceil().to_string();
                fill(&looks.research_affording, &[name, &cost])
            }
            _ => fill(&looks.research_refused, &[name]),
        };
        let about = About::Building(building);
        self.failed.write(Failed {
            text,
            about: Some(about),
            at: None,
        });
    }
}

/// The original's widget for the button in `slot`, which either
/// interface's button there asks for.
pub fn widget(slot: usize) -> String {
    format!("{WIDGET}_{slot}")
}

/// Presses the button an intent asks for, by what it does or by its
/// widget, if it's showing.
pub fn act(mut intents: MessageReader<Intent>, mut presser: Presser) {
    let asked = Asked::read(&mut intents);
    if asked.is_empty() {
        return;
    }
    let cards = (asked.all()).filter_map(|i| i.0.strip_prefix(CARD_BUTTON)?.strip_prefix(' '));
    for id in cards {
        presser.press_card(id);
    }
    let wanted = |name: &str| asked.wants(name);
    let building = presser.selection.building();
    let recruiter = super::recruiter(&presser.sim.0, &presser.selection);
    let menu = presser.looks.menu(&presser.sim.0, recruiter);
    let list = building.map_or(&[][..], |b| presser.sim.0.research_list(b));
    let builds = builds(&presser.sim.0, presser.selection.organizations());
    let team = &presser.looks.team;
    let page = *presser.page;
    let slot = (0..SLOTS).find(|&slot| {
        let names = presser.shown.entries[slot]
            .filter(|e| !matches!(e, Entry::Recruit(i) if *i >= menu.len()))
            .filter(|e| !matches!(e, Entry::Research(i) if *i >= list.len()))
            .map_or(Vec::new(), |e| {
                bound(e, slot, page, (menu, &builds, team), list)
            });
        names.iter().any(|name| wanted(name))
    });
    if let Some(slot) = slot {
        presser.press(slot);
    }
}

/// What the game says of the `i`th recruit of `recruiter`'s menu refused
/// for `refused`, where it says anything; `log` names the HQ it would
/// attach to.
pub(super) fn recruit_refused(
    sim: &tgsim::World,
    looks: &Looks,
    log: Option<&crate::messages::MessageLog>,
    recruiter: tgsim::Target,
    i: usize,
    refused: tgsim::Refused,
) -> Option<String> {
    let recruit = looks.menu(sim, Some(recruiter)).get(i)?;
    let cost = || {
        recruit
            .organization
            .as_ref()
            .map_or(0.0, |r| sim.cost_at(recruiter, r))
    };
    let hq = || {
        // Only a building can be an HQ.
        let tgsim::Target::Building(building) = recruiter else {
            return String::new();
        };
        let id = sim.hq_of(building);
        let hq = (sim.hqs().into_iter()).find(|h| Some(h.id) == id);
        match (log, hq) {
            (Some(log), Some(hq)) => log.look.hq(sim, &hq),
            (Some(log), None) => log.look.building(sim, building),
            (None, _) => sim.buildings[building].template.to_string(),
        }
    };
    looks.recruit.refused(refused, &recruit.look.name, cost, hq)
}

/// The HQ the selection begins with, by its id, which shows Command All:
/// the selected building, or the first selected organization, packed.
pub(crate) fn first_hq(
    sim: &tgsim::World,
    selected: &[usize],
    building: Option<usize>,
) -> Option<u32> {
    match (selected, building) {
        ([], Some(b)) => sim.hq_of(b),
        ([r, ..], _) => sim.packed_hq(*r),
        _ => None,
    }
}

/// The HQ the selection is, by its id: the selected building, or the one
/// selected organization, packed.
pub(crate) fn shown_hq(
    sim: &tgsim::World,
    selected: &[usize],
    building: Option<usize>,
) -> Option<u32> {
    match (selected, building) {
        ([], Some(b)) => sim.hq_of(b),
        ([r], _) => sim.packed_hq(*r),
        _ => None,
    }
}

/// The order to sell the building at `building`.
pub(super) fn sell_command(building: usize) -> tgsim::Command {
    tgsim::Command::Sell { building }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_are_called_by_what_they_do_in_the_data_s_words() {
        let recruit = |id: &str, menu| Recruit {
            id: id.into(),
            menu,
            look: super::super::looks::Look {
                name: String::new(),
                help: None,
                disabled: None,
                icon: None,
            },
            economy: Vec::new(),
            costed: false,
            organization: None,
        };
        let menu = [
            recruit("usa_truck_supply", Menu::Deploy),
            recruit("regiment_usa_airborne", Menu::Location),
        ];
        let builds = [Id::from("usa_bunker")];
        let allies = ["Kingdom 2".to_string()];
        let called =
            |entry, escorted| called(entry, (&menu, &builds, &[]), &[], (&allies, escorted));
        let attack = ORDERS
            .iter()
            .position(|(c, _)| *c == CommandId::Kill)
            .unwrap();
        assert_eq!(called(Entry::Order(attack), false).unwrap(), "action.kill");
        assert_eq!(
            called(Entry::Open(Menu::Deploy), false).unwrap(),
            "action.recruit"
        );
        assert_eq!(
            called(Entry::Recruit(0), false).unwrap(),
            "action.recruit.usa-truck-supply"
        );
        assert_eq!(
            called(Entry::Recruit(1), false).unwrap(),
            "action.recruit-location.regiment-usa-airborne"
        );
        assert_eq!(
            called(Entry::Build(0), false).unwrap(),
            "action.construct.usa-bunker"
        );
        assert_eq!(
            called(Entry::Rally, false).unwrap(),
            "action.set-rally-point"
        );
        // The switch that shows, which turns the escort the other way.
        assert_eq!(called(Entry::Escort, true).unwrap(), "action.escort-off");
        assert_eq!(
            called(Entry::Ally(0), false).unwrap(),
            "action.ally.kingdom-2"
        );
        // What's gone from its menu has no button to call.
        assert_eq!(called(Entry::Recruit(2), false), None);
    }

    #[test]
    fn command_all_shows_for_an_hq_first_and_acts_on_one_alone() {
        let mut w = crate::orders::testing::with_hq(1);
        assert_eq!(first_hq(&w, &[], Some(0)), Some(50));
        assert_eq!(shown_hq(&w, &[], Some(0)), Some(50));
        // A regiment first isn't an HQ, attached or not.
        w.apply(1, tgsim::Command::Attach { organization: 0 })
            .unwrap();
        assert_eq!(first_hq(&w, &[0, 1], None), None);
        assert_eq!(shown_hq(&w, &[0, 1], None), None);
    }

    #[test]
    fn buttons_go_by_the_names_the_hotkeys_bind() {
        let attach = ORDERS.iter().position(|(i, _)| *i == CommandId::HqAttach);
        let attach = Entry::Order(attach.unwrap());
        let names = |entry, page| bound(entry, 4, page, (&[], &[], &[]), &[]);
        assert_eq!(
            names(attach, Page::Orders),
            ["ActorCommand hq_attach", "ActionButtonsButton_4"]
        );
        assert_eq!(names(Entry::CommandAll, Page::Orders)[0], "CommandAll");
        assert_eq!(
            names(Entry::Rally, Page::Orders)[0],
            "ActorCommand set_rally_point"
        );
        assert_eq!(
            names(Entry::Cancel, Page::Menu(Menu::Location))[0],
            "CancelRecruit"
        );
        assert_eq!(
            names(Entry::Open(Menu::Location), Page::Orders)[0],
            "ActorCommand recruit_location"
        );
        assert_eq!(names(Entry::Cancel, Page::Rally)[0], "ActorCommandCancel");
        assert_eq!(
            names(Entry::Open(Menu::Research), Page::Orders)[0],
            "ActorCommand research"
        );
    }
}
