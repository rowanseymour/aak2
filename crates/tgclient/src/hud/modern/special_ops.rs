//! Our special operations panel on the window's left edge, at the top: the
//! side's experience over a tray of the faction's operations, each with a
//! tooltip beside the tray and a bar showing how far it's recharged.

use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui_widgets::Button;

use super::actions::{BUTTON, GAP, PAD};
use crate::displays::Icon;
use crate::intent::Asks;
use crate::keys::Bindings;
use crate::special_ops::{Operation, Panel, action, probe};
use crate::ui::{
    self, Click, Edge, Font, Gauge, Hint, Ink, Marked, Meter, Shade, Surface, label, meter, tooltip,
};
use crate::ui::{Blocks, GLYPH_DIR};
use crate::{Leaders, Loaded, Local, Sim};

/// An icon's size within its button, which is the action palette's, and
/// the bar under it.
const ICON: Vec2 = Vec2::new(46.0, 40.0);
const BAR: f32 = 3.0;
const ROW: f32 = 22.0;

/// The tray of buttons, padded as the action palette is.
const TRAY: f32 = BUTTON + 2.0 * PAD;
const MEDAL: f32 = 16.0;

/// How far right of the left edge the panel leaves clear for what's
/// beside it, as far as a docked tooltip sits from its pane.
pub const CLEAR: f32 = TRAY + PAD;

/// How far from the left edge what's beside the panel starts, such as the
/// group strip: clear of the panel, which only a side with a faction has.
pub fn beside(local: &Local, leaders: &Leaders) -> f32 {
    let led = local.0.is_some_and(|p| leaders.0.contains_key(&p));
    match led {
        true => CLEAR,
        false => crate::ui_scale::MARGIN,
    }
}

/// Where the panel's and the group strip's tooltips open: beside the
/// panel, under the strip, whose bottom the panel starts level with.
pub fn tips_at(local: &Local, leaders: &Leaders) -> Vec2 {
    Vec2::new(beside(local, leaders), TOP)
}

/// How far down the panel starts: level with the bottom of the group strip
/// beside it, so their tooltips can share a place.
const TOP: f32 = super::groups::HEIGHT + PAD;

/// Where what shares the top left corner starts: beside the panel, under
/// the group strip.
pub fn corner(local: &Local, leaders: &Leaders) -> Vec2 {
    Vec2::new(beside(local, leaders), TOP)
}

/// The experience's figure, with what it was last shown as, to redo only
/// on a change.
#[derive(Component, Default)]
pub struct ExperienceText(Option<i64>);

/// The experience's box, whose tooltip tells it too.
#[derive(Component)]
pub struct ExperienceBox;

/// An operation's button.
#[derive(Component)]
pub struct OperationButton {
    /// Its operation's place in the faction's list.
    index: usize,
    /// Its tooltip, beside the tray while the pointer's on the button, and
    /// the tooltip's line saying how long it has left to recharge.
    tip: Entity,
    recharge_line: Entity,
}

#[derive(Component)]
pub struct OperationIcon;

/// The bar under an operation's icon, showing how far it's recharged.
#[derive(Component)]
pub struct RechargeBar;

/// Spawns our interface's experience and operations, in one pane on the
/// window's left edge, as the action palette sits on its lower edge.
#[allow(clippy::too_many_arguments)]
pub fn spawn(
    mut commands: Commands,
    loaded: Res<Loaded>,
    mut images: ResMut<Assets<Image>>,
    mut cache: ResMut<crate::ui::ImageCache>,
    bindings: Res<Bindings>,
    shared: Option<Res<Panel>>,
    tip: Option<Res<super::groups::SharedTip>>,
) {
    let Some(shared) = shared else {
        return;
    };
    let game = &loaded.game;
    let medal = (game.experience_glyph())
        .map(|name| game.modern_icon(&format!("{GLYPH_DIR}/{name}.png")))
        .filter(|path| game.exists(path));
    let buttons: Vec<_> = (shared.operations.iter())
        .map(|op| {
            let icon = (op.icon.as_deref()).and_then(|path| cache.get(game, &mut images, path));
            (op, icon, bindings.marked(&action(op.index), &op.name))
        })
        .collect();
    let mut root = commands.spawn(Blocks);
    // The experience's tooltip opens where the operations' do.
    if let Some(tip) = tip {
        root.insert(ui::Docks(tip.0));
    }
    root.insert((
        ui::ledge(
            Surface::Hud,
            Node {
                position_type: PositionType::Absolute,
                top: px(TOP),
                left: px(0),
                width: px(TRAY),
                padding: UiRect::all(px(PAD)),
                flex_direction: FlexDirection::Column,
                ..default()
            },
        ),
        GlobalZIndex(crate::ui::layer::HUD_TOP),
        DespawnOnExit(super::DRAWN),
    ))
    .with_children(|tray| {
        tray.spawn((
            ExperienceBox,
            Marked::plain(shared.words.title.clone()),
            Hint(String::new()),
            Node {
                height: px(ROW),
                margin: UiRect::bottom(px(GAP)),
                column_gap: px(GAP),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
        ))
        .with_children(|row| {
            if let Some(medal) = medal {
                row.spawn((
                    Icon::new(medal),
                    Node {
                        width: px(MEDAL),
                        height: px(MEDAL),
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
            }
            row.spawn((ExperienceText::default(), label("", Font::Hud, Ink::Body)));
        });
        for (op, icon, name) in buttons {
            let index = op.index;
            let (tip, recharge_line) = pane(tray, &name, op);
            tray.spawn((
                OperationButton {
                    index,
                    tip,
                    recharge_line,
                },
                Button,
                ui::called(crate::special_ops::called(op.id.as_str())),
                Asks::new(action(index)),
                Click::COMMAND,
                Hovered::default(),
                Pickable::default(),
                // Square and touching, as one column of tiles.
                ui::backed(
                    Surface::Slot,
                    Node {
                        width: px(BUTTON),
                        height: px(BUTTON),
                        border: UiRect::all(px(2)),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::SpaceEvenly,
                        ..default()
                    },
                ),
                Edge::Clear,
            ))
            .with_children(|button| {
                let size = Node {
                    width: px(ICON.x),
                    height: px(ICON.y),
                    ..default()
                };
                match icon {
                    Some(icon) => {
                        button.spawn((
                            OperationIcon,
                            ImageNode::new(icon),
                            Shade::Dimmed,
                            size,
                            Pickable::IGNORE,
                        ));
                    }
                    None => {
                        button.spawn((size, Pickable::IGNORE));
                    }
                }
                let bar = Node {
                    width: px(ICON.x),
                    height: px(BAR),
                    ..default()
                };
                button.spawn((meter(bar, Gauge::Recharge), RechargeBar));
            });
        }
    });
}

/// Spawns an operation's tooltip, hidden until its button is hovered: its
/// name, what its effects do, its Cost and Area, how long it has left to
/// recharge while it is, then its description. It opens at
/// [`tips_at`], level with the tray's top and clear of its side, where the
/// group strip's open too. Gives the tooltip and its recharge line.
fn pane(tray: &mut ChildSpawnerCommands, name: &Marked, op: &Operation) -> (Entity, Entity) {
    let mut line = Entity::PLACEHOLDER;
    let node = Node {
        display: Display::None,
        position_type: PositionType::Absolute,
        left: percent(100),
        top: px(0),
        margin: UiRect::left(px(PAD)),
        width: px(super::actions::SIZE.x),
        ..default()
    };
    let tip = tray
        .spawn(tooltip(node))
        .with_children(|tip| {
            ui::marked(tip, name, Font::HudTitle, Ink::Body);
            if !op.effects.is_empty() {
                tip.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(2),
                    ..default()
                })
                .with_children(|lines| {
                    for line in &op.effects {
                        let indent = if line.indented { 2.0 * PAD } else { 0.0 };
                        lines.spawn((
                            label(line.text.clone(), Font::Small, Ink::Body),
                            Node {
                                margin: UiRect::left(px(indent)),
                                ..default()
                            },
                        ));
                    }
                });
            }
            if !op.figures.is_empty() {
                tip.spawn(Node {
                    display: Display::Grid,
                    grid_template_columns: vec![GridTrack::auto(), GridTrack::flex(1.0)],
                    column_gap: px(PAD * 2.0),
                    row_gap: px(2),
                    ..default()
                })
                .with_children(|table| {
                    for (word, value) in &op.figures {
                        table.spawn(label(word.clone(), Font::Small, Ink::Help));
                        table.spawn(label(value.clone(), Font::Small, Ink::Body));
                    }
                });
            }
            line = (tip.spawn((
                label("", Font::Small, Ink::Body),
                Node {
                    display: Display::None,
                    ..default()
                },
            )))
            .id();
            if let Some(description) = &op.description {
                tip.spawn(label(description.clone(), Font::Small, Ink::Help));
            }
        })
        .id();
    (tip, line)
}

/// Shows the tooltip of the operation under the pointer, and only that,
/// and frames its button, as it is, filling it while a trigger flashes it.
pub fn tips(
    mut buttons: Query<(&OperationButton, &Hovered, &mut Edge, &mut Surface)>,
    mut nodes: Query<&mut Node>,
    flashing: crate::button_flashes::Flashing,
) {
    for (button, hovered, mut edge, mut surface) in &mut buttons {
        let command = crate::special_ops::action(button.index);
        surface.set_if_neq(match flashing.sends(&command) {
            true => Surface::Flash,
            false => Surface::Slot,
        });
        edge.set_if_neq(Edge::lit(false, hovered.get(), Edge::Clear));
        if let Ok(mut node) = nodes.get_mut(button.tip) {
            crate::ui::show(&mut node, hovered.get());
        }
    }
}

/// Keeps the experience and its tooltip up to date, greys out the
/// operations the side can't use now, and shows how far each has
/// recharged.
#[allow(clippy::too_many_arguments)]
pub fn refresh(
    panel: Res<Panel>,
    sim: Res<Sim>,
    time: Res<Time<Real>>,
    mut text: Query<(&mut Text, &mut ExperienceText, &mut Ink)>,
    mut boxes: Query<&mut Hint, With<ExperienceBox>>,
    buttons: Query<(&OperationButton, &Children)>,
    mut icons: Query<&mut Shade, With<OperationIcon>>,
    mut bars: Query<&mut Meter, With<RechargeBar>>,
    mut lines: Query<(&mut Text, &mut Node), Without<ExperienceText>>,
) {
    let sim = &sim.0;
    let experience = sim.experience(panel.player).unwrap_or(0.0);
    for (button, children) in &buttons {
        let shade = match sim.check(panel.player, &probe(button.index)) {
            Ok(()) => Shade::Full,
            Err(_) => Shade::Dimmed,
        };
        let op = sim.special_op(panel.player, button.index);
        let charged = op.map_or(1.0, |o| o.charged());
        for &child in children {
            if let Ok(mut s) = icons.get_mut(child) {
                s.set_if_neq(shade);
            }
            if let Ok(mut bar) = bars.get_mut(child)
                && bar.share != charged
            {
                bar.share = charged;
            }
        }
        if let Ok((mut t, mut node)) = lines.get_mut(button.recharge_line) {
            let left = op.map_or(0.0, |o| o.left);
            crate::ui::show(&mut node, left > 0.0);
            if left > 0.0 {
                let said = panel.recharging(left);
                if t.0 != said {
                    t.0 = said;
                }
            }
        }
    }
    let rounded = experience.round() as i64;
    let want = ink(experience, panel.max, time.elapsed_secs());
    let mut changed = false;
    for (mut t, mut shown, mut colour) in &mut text {
        colour.set_if_neq(want);
        if shown.0 != Some(rounded) {
            shown.0 = Some(rounded);
            t.0 = rounded.to_string();
            changed = true;
        }
    }
    if !changed {
        return;
    }
    let hint = panel.experience_tip(rounded);
    for mut h in &mut boxes {
        h.set_if_neq(Hint(hint.clone()));
    }
}

/// Seconds the experience spends in each colour while it blinks.
const BLINK: f32 = 0.5;

/// The experience's colour: blinking once it shows the ceiling, as what
/// it earns from then on is lost.
fn ink(experience: f32, max: Option<f32>, seconds: f32) -> Ink {
    let full = max.is_some_and(|m| experience.round() >= m.round());
    match full && seconds % (2.0 * BLINK) < BLINK {
        true => Ink::Warn,
        false => Ink::Body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::special_ops::tests::{operating, panel};

    #[test]
    fn what_shares_the_corner_starts_clear_under_the_strip() {
        let corner = corner(&Local(None), &Leaders(Default::default(), None, false));
        // The strip hangs from the top edge, so its bottom is its height.
        assert!(corner.y >= super::super::groups::HEIGHT + GAP);
        assert_eq!(corner.x, crate::ui_scale::MARGIN);
    }

    fn button(index: usize, tip: Entity, recharge_line: Entity) -> OperationButton {
        OperationButton {
            index,
            tip,
            recharge_line,
        }
    }

    #[test]
    fn buttons_light_once_experience_reaches_their_cost_however_it_shows() {
        let mut app = App::new();
        app.insert_resource(Sim(operating(199.5)))
            .init_resource::<Time<Real>>()
            .add_systems(Update, refresh);
        app.insert_resource(panel());
        let icon = app.world_mut().spawn((OperationIcon, Shade::Dimmed)).id();
        let bar = app
            .world_mut()
            .spawn((meter(Node::default(), Gauge::Recharge), RechargeBar))
            .id();
        let line = app
            .world_mut()
            .spawn((Text::default(), Node::default()))
            .id();
        app.world_mut()
            .spawn(button(0, Entity::PLACEHOLDER, line))
            .add_children(&[icon, bar]);
        app.update();
        // Shown as 200, but short of it.
        assert_eq!(app.world().get::<Shade>(icon), Some(&Shade::Dimmed));
        assert_eq!(app.world().get::<Meter>(bar).map(|m| m.share), Some(1.0));
        let display = |app: &App| app.world().get::<Node>(line).map(|n| n.display);
        assert_eq!(display(&app), Some(Display::None));
        app.world_mut().resource_mut::<Sim>().0 = operating(450.0);
        app.update();
        assert_eq!(app.world().get::<Shade>(icon), Some(&Shade::Full));
        // Used, it greys out and its bar empties, its tooltip saying how
        // long it has left.
        let used = tgsim::Command::Operate {
            operation: 0,
            at: [4.0, 4.0],
            on: None,
        };
        app.world_mut()
            .resource_mut::<Sim>()
            .0
            .apply(1, used)
            .unwrap();
        app.update();
        assert_eq!(app.world().get::<Shade>(icon), Some(&Shade::Dimmed));
        assert_eq!(app.world().get::<Meter>(bar).map(|m| m.share), Some(0.0));
        assert_eq!(display(&app), Some(Display::Flex));
        let said = app.world().get::<Text>(line).map(|t| t.0.clone());
        assert_eq!(said.as_deref(), Some("Recharging (0:10 left)"));
    }

    #[test]
    fn experience_shows_alone_and_blinks_at_its_ceiling() {
        let mut app = App::new();
        app.insert_resource(Sim(operating(450.0)))
            .init_resource::<Time<Real>>()
            .insert_resource(panel())
            .add_systems(Update, refresh);
        let text = app
            .world_mut()
            .spawn((ExperienceText::default(), label("", Font::Hud, Ink::Body)))
            .id();
        app.update();
        let said = app.world().get::<Text>(text).map(|t| t.0.clone());
        assert_eq!(said.as_deref(), Some("450"));
        let colour = |app: &App| app.world().get::<Ink>(text).copied();
        assert_eq!(colour(&app), Some(Ink::Body));
        app.world_mut().resource_mut::<Sim>().0 = operating(5000.0);
        app.update();
        assert_eq!(colour(&app), Some(Ink::Warn));
        assert_eq!(ink(4999.6, Some(5000.0), 0.0), Ink::Warn);
        assert_eq!(ink(450.0, Some(5000.0), 0.0), Ink::Body);
        assert_eq!(ink(5000.0, Some(5000.0), 0.0), Ink::Warn);
        assert_eq!(ink(5000.0, Some(5000.0), BLINK), Ink::Body);
        assert_eq!(ink(5000.0, None, 0.0), Ink::Body);
    }

    #[test]
    fn only_the_hovered_operation_shows_its_tooltip() {
        let mut app = App::new();
        app.add_systems(Update, tips);
        let hidden = || Node {
            display: Display::None,
            ..default()
        };
        let tips: Vec<Entity> = (0..2)
            .map(|_| app.world_mut().spawn(hidden()).id())
            .collect();
        let on = Hovered(true);
        let line = Entity::PLACEHOLDER;
        app.world_mut()
            .spawn((button(0, tips[0], line), on, Edge::Clear, Surface::Slot));
        let off = Hovered(false);
        app.world_mut()
            .spawn((button(1, tips[1], line), off, Edge::Clear, Surface::Slot));
        app.update();
        let shown = |e: Entity| app.world().get::<Node>(e).map(|n| n.display);
        assert_eq!(shown(tips[0]), Some(Display::Flex));
        assert_eq!(shown(tips[1]), Some(Display::None));
        let framed = (app.world_mut().query::<(&OperationButton, &Edge)>())
            .iter(app.world())
            .map(|(b, e)| (b.index, *e))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(framed[&0], Edge::Hovered);
        assert_eq!(framed[&1], Edge::Clear);
    }

    #[test]
    fn a_trigger_fills_the_operation_it_flashes() {
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .insert_resource(crate::button_flashes::ButtonFlashes::sending(&action(1)))
            .add_systems(Update, tips);
        let tip = app.world_mut().spawn(Node::default()).id();
        let line = Entity::PLACEHOLDER;
        for index in 0..2 {
            let off = Hovered(false);
            (app.world_mut()).spawn((button(index, tip, line), off, Edge::Clear, Surface::Slot));
        }
        app.update();
        let filled = (app.world_mut().query::<(&OperationButton, &Surface)>())
            .iter(app.world())
            .map(|(b, s)| (b.index, *s))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(filled[&0], Surface::Slot);
        assert_eq!(filled[&1], Surface::Flash);
    }
}
