//! Special operations: the player's side's experience and its faction's
//! operations, for either interface to show. Pressing one's button, or its
//! key, arms the cursor with it, and the next left click in the world
//! gives it.

use std::collections::HashMap;

use bevy::prelude::*;
use tgdata::{Decal, SpecialOperation};
use tgrender::MapAssets;
use tgrender::decals::DecalCache;
use tgrender::space::world;

use bevy::ecs::system::SystemParam;

use crate::actions::{Page, fill};
use crate::intent::{Asked, Intent};
use crate::messages::Failed;
use crate::orders::Orders;
use crate::{Leaders, Loaded, Local, Screen, Sim};

/// The key action that uses the operation in the `n`th button.
pub(crate) fn action(n: usize) -> String {
    format!("UseFactionAbility {n}")
}

/// What scripts call the button of the operation with `id`, in either
/// interface.
pub(crate) fn called(id: &str) -> String {
    format!("special_op.{}", crate::ui::slug(id))
}

pub struct SpecialOpsPlugin;

impl Plugin for SpecialOpsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(Screen::Match), setup.after(crate::keys::load))
            .add_systems(OnExit(Screen::Match), |mut commands: Commands| {
                commands.remove_resource::<Panel>();
            })
            .init_resource::<Armed>()
            .init_resource::<ColumnOpen>()
            .add_systems(OnExit(Screen::Match), |mut armed: ResMut<Armed>| {
                armed.0 = None
            })
            .add_systems(
                Update,
                (mark.run_if(resource_exists::<Panel>), toggle_column)
                    .run_if(in_state(Screen::Match)),
            );
    }
}

/// What asks to open or close the column of operation buttons.
pub const TOGGLE_COLUMN: &str = "ToggleSpecialOps";

/// Whether the column of operation buttons is open, kept from one match to
/// the next.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct ColumnOpen(pub bool);

impl Default for ColumnOpen {
    fn default() -> Self {
        ColumnOpen(true)
    }
}

/// Opens or closes the column as asked.
fn toggle_column(mut intents: MessageReader<Intent>, mut open: ResMut<ColumnOpen>) {
    if Asked::read(&mut intents)
        .all()
        .any(|i| i.0 == TOGGLE_COLUMN)
    {
        open.0 = !open.0;
    }
}

/// The special operation the cursor's armed with, by its place in the
/// faction's list: the next left click in the world gives it.
#[derive(Resource, Default, Debug, PartialEq)]
pub struct Armed(pub Option<usize>);

pub fn armed(armed: Res<Armed>) -> bool {
    armed.0.is_some()
}

/// What the panel shows of the player's side, which has a faction.
#[derive(Resource)]
pub(crate) struct Panel {
    pub(crate) player: u32,
    /// The operations the player's faction has, in its list's order.
    pub(crate) operations: Vec<Operation>,
    pub(crate) faction: String,
    pub(crate) max: Option<f32>,
    pub(crate) words: Words,
}

/// The tooltips' and messages' words from the game's strings.
pub(crate) struct Words {
    pub(crate) title: String,
    pub(crate) faction: String,
    pub(crate) experience: String,
    pub(crate) help: String,
    /// "Special Operation %s has not yet recharged".
    pub(crate) unready: String,
    /// "Insufficient experience to use Special Operation %s".
    pub(crate) short: String,
    /// "Special Operation %s can not summon an additional %s".
    pub(crate) summoned: String,
    /// "Invalid location for %s".
    pub(crate) misplaced: String,
    /// "Recharging (%d:%.2d left)".
    pub(crate) recharging: String,
}

impl Panel {
    fn operation(&self, index: usize) -> Option<&Operation> {
        self.operations.iter().find(|o| o.index == index)
    }

    /// "Recharging (4:05 left)", the seconds `left` rounded up.
    pub(crate) fn recharging(&self, left: f32) -> String {
        let left = left.ceil() as u32;
        let (minutes, seconds) = (left / 60, left % 60);
        let text = self
            .words
            .recharging
            .replacen("%d", &minutes.to_string(), 1);
        text.replacen("%.2d", &format!("{seconds:02}"), 1)
    }

    /// "474/5000": the `experience`, rounded, and the ceiling when there
    /// is one.
    pub(crate) fn experience(&self, experience: i64) -> String {
        match self.max {
            Some(max) => format!("{experience}/{}", max.round()),
            None => experience.to_string(),
        }
    }

    /// The experience's tooltip: the side's faction, where it's named, the
    /// `experience`, rounded, and what it's for.
    pub(crate) fn experience_tip(&self, experience: i64) -> String {
        let w = &self.words;
        let mut said = Vec::new();
        if !self.faction.trim().is_empty() {
            said.push(format!("{}  {}", w.faction, self.faction));
        }
        said.push(format!("{}  {experience}", w.experience));
        format!("{}\n\n{}", said.join("\n"), w.help)
    }
}

/// One of the operations a player's faction has, which its key or its
/// button uses, whichever interface draws the button.
#[derive(Clone, Debug)]
pub(crate) struct Operation {
    /// Its place in the faction's list.
    pub(crate) index: usize,
    /// What the data calls it.
    pub(crate) id: tgdata::Id,
    pub(crate) name: String,
    /// Its button's picture, by its path in the game's files.
    pub(crate) icon: Option<String>,
    /// Its tooltip's lines saying what it does, its Cost and Area rows
    /// where they apply, and what it says of itself.
    pub(crate) effects: Vec<tgdata::EffectLine>,
    pub(crate) figures: Vec<(String, String)>,
    pub(crate) description: Option<String>,
    /// The name of what it summons, for one that does.
    summons: Option<String>,
    /// It's used as soon as it's pressed, with no aiming.
    on_self: bool,
    /// What's laid on the ground at the cursor while it's armed, sized to
    /// the area it would land on.
    marker: Option<Decal>,
}

/// Takes the player's faction's operations and the words they're told of
/// in, for either interface.
fn setup(mut commands: Commands, loaded: Res<Loaded>, local: Res<Local>, leaders: Res<Leaders>) {
    let Some(player) = local.0 else {
        return;
    };
    let Some(faction) = leaders.0.get(&player) else {
        return;
    };
    let game = &loaded.game;
    let strings = game.strings();
    let said = crate::ui::said(&strings);
    let operations = game.special_operations();
    let vfx = game.vfx();
    let words = Words {
        title: said("game_interface_FactionExperience_ToolTip", "Experience"),
        faction: said("ui_tooltip_item_general", "General"),
        experience: said("ui_tooltip_item_experience", "Experience"),
        help: said(
            "game_interface_FactionExperience_ToolTip_2",
            "Spend experience to activate Special Operations.",
        ),
        unready: said(
            "ui_error_faction_ability_recharge_time|s",
            "Special Operation %s has not yet recharged",
        ),
        short: said(
            "ui_error_faction_ability_cost|s",
            "Insufficient experience to use Special Operation %s",
        ),
        summoned: said(
            "ui_error_faction_ability_already_summoned|ss",
            "Special Operation %s can not summon an additional %s",
        ),
        misplaced: said(
            "ability_effect_invalid_location|s",
            "Invalid location for %s",
        ),
        recharging: said(
            "ui_floater_ability_recharge_time|dd",
            "Recharging (%d:%.2d left)",
        ),
    };
    let cost = said("ui_tooltip_item_title_cost", "Cost");
    let area = said("ui_tooltip_item_title_area", "Area");
    let listed = offered(&faction.operations, &operations)
        .map(|(index, o, op)| Operation {
            index,
            id: o.id.clone(),
            name: op.name.clone(),
            icon: op.icon.clone(),
            effects: op.effects.clone(),
            figures: figures(op, o.cost, &cost, &area),
            description: op.description.clone(),
            summons: op.summons.clone(),
            on_self: op.on_self,
            marker: op.marker.as_ref().and_then(|m| {
                let decal = vfx.get(&m.vfx)?.decal.clone()?;
                Some(Decal {
                    size: m.size,
                    ..decal
                })
            }),
        })
        .collect();
    commands.insert_resource(Panel {
        player,
        operations: listed,
        faction: faction.name.clone(),
        max: faction.experience_max,
        words,
    });
}

/// The operations of `faction`'s that the game has, with their place in
/// its list.
pub(crate) fn offered<'a>(
    faction: &'a [tgdata::FactionOperation],
    operations: &'a HashMap<tgdata::Id, SpecialOperation>,
) -> impl Iterator<Item = (usize, &'a tgdata::FactionOperation, &'a SpecialOperation)> {
    (faction.iter().enumerate()).filter_map(|(n, o)| Some((n, o, operations.get(&o.id)?)))
}

/// The Cost and Area rows of an operation's tooltip, where they apply.
fn figures(
    op: &SpecialOperation,
    cost: f32,
    cost_word: &str,
    area_word: &str,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if cost > 0.0 {
        rows.push((cost_word.to_string(), cost.round().to_string()));
    }
    if let Some(area) = &op.area {
        rows.push((area_word.to_string(), area.clone()));
    }
    rows
}

/// The order to use the `i`th operation, where it's aimed being no part of
/// whether it can be used.
pub(crate) fn probe(i: usize) -> tgsim::Command {
    tgsim::Command::Operate {
        operation: i,
        at: [0.0; 2],
        on: None,
    }
}

/// What pressing an operation needs: the side, the sim, the cursor and
/// somewhere to say why one's refused.
#[derive(SystemParam)]
pub(crate) struct User<'w> {
    panel: Option<Res<'w, Panel>>,
    sim: Res<'w, Sim>,
    orders: Option<ResMut<'w, Orders>>,
    armed: ResMut<'w, Armed>,
    page: ResMut<'w, Page>,
    failed: MessageWriter<'w, Failed>,
}

impl User<'_> {
    /// Arms the cursor with the `index`th operation, or uses one that needs
    /// no aiming at once, unless it can't be used now.
    fn press(&mut self, index: usize) {
        let Some(panel) = &self.panel else {
            return;
        };
        let player = panel.player;
        let Some(on_self) = panel.operation(index).map(|o| o.on_self) else {
            return;
        };
        match self.sim.0.check(player, &probe(index)) {
            Ok(()) if on_self => {
                let given =
                    (self.orders.as_mut()).map(|o| o.give(&self.sim.0, player, probe(index)));
                if let Some(Err(e)) = given {
                    self.refuse(index, e);
                }
            }
            Ok(()) => {
                self.armed.0 = Some(index);
                // Not aiming an order too.
                self.page.set_if_neq(Page::Orders);
            }
            Err(e) => self.refuse(index, e),
        }
    }

    /// Tells the player why the `index`th operation can't be used.
    fn refuse(&mut self, index: usize, refused: tgsim::Refused) {
        let Some(text) = (self.panel.as_ref()).and_then(|p| p.why(index, refused)) else {
            return;
        };
        self.failed.write(Failed {
            text,
            about: None,
            at: None,
        });
    }
}

impl Panel {
    /// Why the `index`th operation can't be used, as the player is told.
    fn why(&self, index: usize, refused: tgsim::Refused) -> Option<String> {
        let operation = self.operation(index)?;
        let name = operation.name.as_str();
        let summons = operation.summons.as_deref().unwrap_or_default();
        let said = match refused {
            tgsim::Refused::Recharging => &self.words.unready,
            tgsim::Refused::Unaffordable => &self.words.short,
            tgsim::Refused::Summoned => &self.words.summoned,
            tgsim::Refused::Misplaced => &self.words.misplaced,
            e => {
                debug!("can't use {name}: {e:?}");
                return None;
            }
        };
        Some(fill(said, &[name, summons]))
    }
}

/// Each of the player's side's operations, by the name its button goes by,
/// with why it can't be used now where it can't.
pub(crate) fn readiness(world: &World) -> Vec<(String, Option<String>)> {
    let (Some(panel), Some(sim)) = (world.get_resource::<Panel>(), world.get_resource::<Sim>())
    else {
        return Vec::new();
    };
    (panel.operations.iter())
        .map(|op| {
            let refused = sim.0.check(panel.player, &probe(op.index)).err();
            let why = refused.map(|e| panel.why(op.index, e).unwrap_or_else(|| format!("{e:?}")));
            (crate::ui::slug(op.id.as_str()), why)
        })
        .collect()
}

/// An operation's button clicked.
/// Uses the operation asked for, by its button or its key.
pub fn act(mut intents: MessageReader<Intent>, mut user: User) {
    let asked = Asked::read(&mut intents);
    if asked.is_empty() {
        return;
    }
    let pressed = (user.panel.as_ref()).and_then(|panel| {
        (panel.operations.iter())
            .find(|o| asked.wants(&action(o.index)))
            .map(|o| o.index)
    });
    if let Some(index) = pressed {
        user.press(index);
    }
}

/// While the cursor's armed, the next left click in the world gives the
/// operation: on what's under the cursor where the operation works on it,
/// else on the ground for one aimed at a place. Either way the click
/// disarms it, as do a right click and aiming an order (Escape is the pause
/// menu's to handle).
#[allow(clippy::too_many_arguments)]
pub fn give(
    buttons: Res<ButtonInput<MouseButton>>,
    pointer: crate::pointing::Pointer,
    loaded: Res<Loaded>,
    focus: Res<crate::Focus>,
    mut user: User,
) {
    let Some(i) = user.armed.0 else {
        return;
    };
    let aiming = !matches!(*user.page, Page::Orders | Page::Menu(_));
    if buttons.just_pressed(MouseButton::Right) || aiming {
        user.armed.0 = None;
        return;
    }
    if !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    let Some(at) = pointer.at(&loaded.map.ground) else {
        return;
    };
    user.armed.0 = None;
    let Some(player) = user.panel.as_ref().map(|p| p.player) else {
        return;
    };
    let Some(command) = clicked(&user.sim.0, player, i, at, *focus) else {
        return;
    };
    let given = (user.orders.as_mut()).map(|o| o.give(&user.sim.0, player, command));
    // What can be used may have changed since it was armed.
    if let Some(Err(e)) = given {
        user.refuse(i, e);
    }
}

/// The order a click `at` gives with `player`'s `i`th operation armed, with
/// `focus` under the cursor, if it gives one. Only a click on the map
/// itself is on what's under the cursor.
fn clicked(
    sim: &tgsim::World,
    player: u32,
    i: usize,
    at: crate::pointing::Pointing,
    focus: crate::Focus,
) -> Option<tgsim::Command> {
    let on = match (at, focus) {
        (crate::pointing::Pointing::Ground(_), crate::Focus::Organization(r)) => {
            Some(tgsim::Piece::Organization(r))
        }
        (crate::pointing::Pointing::Ground(_), crate::Focus::Building(b)) => {
            Some(tgsim::Piece::Building(b))
        }
        _ => None,
    };
    let to = sim.operation_aim(player, i, on, at.point())?;
    Some(tgsim::Command::Operate {
        operation: i,
        at: to,
        on: sim.operation_catches(player, i, on),
    })
}

/// The marker laid at the cursor while an operation is armed.
#[derive(Component)]
struct CursorMarker;

/// What [`mark`] laid last: for which operation and where, and the
/// pictures it's read.
#[derive(Default)]
struct Marking {
    at: Option<(usize, [f32; 2])>,
    cache: DecalCache,
}

/// Which operation's marker goes where: the armed one's, under the cursor,
/// when it has a marker and the cursor's over the map itself.
fn marked(
    armed: Option<usize>,
    panel: &Panel,
    at: Option<crate::pointing::Pointing>,
) -> Option<(usize, [f32; 2])> {
    let i = armed?;
    panel.operation(i)?.marker.as_ref()?;
    match at? {
        crate::pointing::Pointing::Ground(p) => Some((i, p)),
        crate::pointing::Pointing::Minimap(_) => None,
    }
}

/// Lays the armed operation's marker on the ground under the cursor, while
/// the cursor's over the map itself, its top toward the top of the map
/// whatever's under it.
#[allow(clippy::too_many_arguments)]
fn mark(
    mut commands: Commands,
    armed: Res<Armed>,
    panel: Res<Panel>,
    pointer: crate::pointing::Pointer,
    loaded: Res<Loaded>,
    mut assets: MapAssets,
    mut marking: bevy::prelude::Local<Marking>,
    laid: Query<Entity, With<CursorMarker>>,
) {
    let ground = &loaded.map.ground;
    let at = marked(armed.0, &panel, pointer.at(ground));
    // What was laid may have gone with the last match.
    if at == marking.at && at.is_some() == !laid.is_empty() {
        return;
    }
    marking.at = at;
    let Some((i, [x, y])) = at else {
        for e in &laid {
            commands.entity(e).despawn();
        }
        return;
    };
    let Some(marker) = panel.operation(i).and_then(|o| o.marker.as_ref()) else {
        return;
    };
    let placed = Transform::from_translation(world(x, y, ground.height_at([x, y])))
        .looking_to(world(0.0, -1.0, 0.0), Vec3::Y);
    let bundle = assets.decal(
        &loaded.game,
        &mut marking.cache,
        ground,
        marker,
        &placed,
        1.0,
    );
    let Some(bundle) = bundle else {
        return;
    };
    // The one marker moves, rather than one being made for each place.
    match laid.iter().next() {
        Some(e) => {
            commands.entity(e).insert(bundle);
        }
        None => {
            commands.spawn((bundle, CursorMarker, DespawnOnExit(Screen::Match)));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use tgdata::Id;

    #[test]
    fn the_column_starts_open_and_each_toggle_flips_it() {
        let mut app = App::new();
        app.add_message::<Intent>()
            .init_resource::<ColumnOpen>()
            .add_systems(Update, toggle_column);
        let open = |app: &App| app.world().resource::<ColumnOpen>().0;
        app.update();
        assert!(open(&app));
        for expected in [false, true] {
            app.world_mut().write_message(Intent(TOGGLE_COLUMN.into()));
            app.update();
            assert_eq!(open(&app), expected);
        }
    }

    pub(crate) fn words() -> Words {
        Words {
            title: "Experience".into(),
            faction: "General".into(),
            experience: "Experience".into(),
            help: String::new(),
            unready: "Special Operation %s has not yet recharged".into(),
            short: "Insufficient experience to use Special Operation %s".into(),
            summoned: "Special Operation %s can not summon an additional %s".into(),
            misplaced: "Invalid location for %s".into(),
            recharging: "Recharging (%d:%.2d left)".into(),
        }
    }

    /// A side of `experience` whose one operation, a resupply, costs 200
    /// and recharges in 10 seconds.
    pub(crate) fn operating(experience: f32) -> tgsim::World {
        let pathing = tgmap::Pathing::uniform(8, tgmap::Domain::Land);
        let resupply = tgdata::Operation::Enchant(tgdata::Enchantment {
            targets: Default::default(),
            area: 15.0,
            max_targets: 4,
            property: Id::from("property_resupply"),
            seconds: 30.0,
            kind: None,
            morale: 0.0,
            damage: Vec::new(),
            delay: 0.0,
        });
        let mut rules = tgsim::Rules::default();
        rules.operations.insert(Id::from("resupply"), resupply);
        let mut world =
            tgsim::World::from_organizations_by(Default::default(), pathing, rules, &[]);
        let op = tgsim::SpecialOp::new(Id::from("resupply"), 200.0, 10.0);
        world.lead(1, experience, Some(5000.0), vec![op]);
        world
    }

    #[test]
    fn tooltips_give_cost_and_area_where_they_apply() {
        let op = SpecialOperation {
            name: "Armored Resupply".into(),
            description: None,
            icon: None,
            recharge: 300.0,
            on_self: false,
            marker: None,
            area: Some("Large".into()),
            effects: Vec::new(),
            summons: None,
        };
        let row = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            figures(&op, 300.0, "Cost", "Area"),
            [row("Cost", "300"), row("Area", "Large")]
        );
        let free = SpecialOperation { area: None, ..op };
        assert!(figures(&free, 0.0, "Cost", "Area").is_empty());
    }

    #[test]
    fn recharge_time_shows_in_minutes_and_seconds_rounded_up() {
        let panel = panel();
        assert_eq!(panel.recharging(244.2), "Recharging (4:05 left)");
        assert_eq!(panel.recharging(0.5), "Recharging (0:01 left)");
    }

    #[test]
    fn experience_shows_its_ceiling_where_there_is_one() {
        let mut panel = panel();
        assert_eq!(panel.experience(474), "474/5000");
        panel.max = None;
        assert_eq!(panel.experience(474), "474");
    }

    pub(crate) fn panel() -> Panel {
        Panel {
            player: 1,
            operations: vec![Operation {
                index: 0,
                id: "resupply".into(),
                name: "Resupply".into(),
                icon: None,
                effects: Vec::new(),
                figures: Vec::new(),
                description: None,
                summons: None,
                on_self: false,
                marker: None,
            }],
            faction: "Marshal Zhukov".into(),
            max: Some(5000.0),
            words: words(),
        }
    }

    #[test]
    fn a_click_gives_the_operation_on_the_ground_but_not_on_what_it_cant_work_on() {
        let pathing = tgmap::Pathing::uniform(8, tgmap::Domain::Land);
        let mut rules = tgsim::Rules::default();
        let resupply = tgdata::Operation::Enchant(tgdata::Enchantment {
            targets: tgdata::Targets {
                required: vec![Id::from("organization")],
                excluded: Vec::new(),
            },
            area: 15.0,
            max_targets: 4,
            property: Id::from("property_resupply"),
            seconds: 30.0,
            kind: None,
            morale: 0.0,
            damage: Vec::new(),
            delay: 0.0,
        });
        rules.operations.insert(Id::from("resupply"), resupply);
        let mut sim = tgsim::World::from_organizations_by(Default::default(), pathing, rules, &[]);
        let op = tgsim::SpecialOp::new(Id::from("resupply"), 0.0, 0.0);
        sim.lead(1, 0.0, None, vec![op]);
        let ground = crate::pointing::Pointing::Ground([3.0, 4.0]);
        let operate = |at| {
            Some(tgsim::Command::Operate {
                operation: 0,
                at,
                on: None,
            })
        };
        assert_eq!(
            clicked(&sim, 1, 0, ground, crate::Focus::Nothing),
            operate([3.0, 4.0])
        );
        // A building isn't an organization, so the click goes through to
        // the ground.
        assert_eq!(
            clicked(&sim, 1, 0, ground, crate::Focus::Building(0)),
            operate([3.0, 4.0])
        );
        // On the minimap, what's under the cursor on the map plays no part.
        let minimap = crate::pointing::Pointing::Minimap([5.0, 6.0]);
        assert_eq!(
            clicked(&sim, 1, 0, minimap, crate::Focus::Building(0)),
            operate([5.0, 6.0])
        );
        // Nor does a side with no such operation give one.
        assert_eq!(clicked(&sim, 1, 1, ground, crate::Focus::Nothing), None);
    }

    #[test]
    fn the_armed_operations_marker_goes_under_the_cursor_on_the_map_only() {
        let mut panel = panel();
        let without = Operation {
            index: 1,
            ..panel.operations[0].clone()
        };
        panel.operations[0].marker = Some(Decal {
            texture: "crosshair.dds".into(),
            size: 30.0,
            colour: [1.0; 3],
            lit: false,
            additive: false,
            fade: [0.0; 2],
            spin: 0.0,
            layer: 4,
        });
        panel.operations.push(without);
        let ground = Some(crate::pointing::Pointing::Ground([3.0, 4.0]));
        assert_eq!(marked(Some(0), &panel, ground), Some((0, [3.0, 4.0])));
        assert_eq!(marked(None, &panel, ground), None);
        assert_eq!(marked(Some(1), &panel, ground), None);
        let minimap = Some(crate::pointing::Pointing::Minimap([3.0, 4.0]));
        assert_eq!(marked(Some(0), &panel, minimap), None);
        assert_eq!(marked(Some(0), &panel, None), None);
    }

    /// An app with the operation armed or refused by a press of its key or
    /// button, and the messages it posted. It has no button to press.
    fn pressed(experience: f32) -> (App, Vec<String>) {
        let mut app = App::new();
        app.add_message::<Failed>()
            .init_resource::<Armed>()
            .init_resource::<Page>()
            .insert_resource(Sim(operating(experience)))
            .insert_resource(panel());
        app.world_mut()
            .run_system_once(|mut user: User| user.press(0))
            .unwrap();
        let said = app
            .world_mut()
            .resource_mut::<Messages<Failed>>()
            .drain()
            .map(|f| f.text)
            .collect();
        (app, said)
    }

    #[test]
    fn a_press_arms_the_cursor_or_says_why_it_cant() {
        let (app, said) = pressed(200.0);
        assert_eq!(app.world().resource::<Armed>(), &Armed(Some(0)));
        assert!(said.is_empty());
        let (app, said) = pressed(100.0);
        assert_eq!(app.world().resource::<Armed>(), &Armed(None));
        assert_eq!(
            said,
            ["Insufficient experience to use Special Operation Resupply"]
        );
    }
}
