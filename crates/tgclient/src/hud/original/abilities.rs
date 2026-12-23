//! The ability column: a button down the floater for each of the player's
//! faction's special operations, in its list's order, with the
//! operation's icon and a bar of how far it's recharged, greyed while it
//! can't be used, with a toggle that opens and closes the column. What
//! each shows and does is
//! [`special_ops`](crate::special_ops)', shared with ours.

use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui::{InteractionDisabled, RelativeCursorPosition};
use bevy::ui_widgets::Button;
use tgdata::widgets::{Rect, Widget};

use super::object::Shaded;
use super::{Drawer, Face, Press, Step, holding, on_screen, picture, reach};
use crate::Sim;
use crate::intent::Asks;
use crate::special_ops::{ColumnOpen, Operation, Panel, action, probe};
use crate::ui::{Blocks, Hint, Marked};

/// The floater the column is in.
pub(super) const FLOATER: &str = "FactionAbilitiesFloater";
/// Its toggle, and the cap drawn at its end while it's open.
const TOGGLE: &str = "ShowButton";
const END: &str = "EndDecal";
/// How far below the last button the end cap goes.
const END_OFFSET: &str = "end_decal_offset";
/// The part of it the buttons are listed down.
const LIST: &str = "Abilities";
/// The widget repeated for each operation, and its parts.
pub(super) const ENTRY: &str = "Ability";
const BUTTON: &str = "AbilityButton";
const ICON: &str = "AbilityButtonDecal";
const RECHARGE: &str = "Recharge";
const BAR: &str = "StatusBar";

/// The toggle that opens and closes the column.
static TOGGLE_PRESS: Press = Press::toggle(
    TOGGLE,
    crate::special_ops::TOGGLE_COLUMN,
    "special_ops.toggle",
    super::Follows::AbilityColumn,
);

/// What's drawn only while the column's open.
#[derive(Component)]
pub struct WhileOpen;

/// The column ready to spawn.
pub(super) struct Column {
    buttons: Vec<Built>,
    /// The end cap's pictures.
    cap: Vec<(Vec<Step>, Handle<Image>)>,
}

impl Column {
    pub(super) fn spawn(self, screen: &mut ChildSpawnerCommands) {
        for (chain, image) in self.cap {
            screen.spawn((picture(&chain, image), WhileOpen));
        }
        for button in self.buttons {
            button.spawn(screen);
        }
    }
}

/// Shows what's drawn only while the column's open while it is.
pub fn open(open: Res<ColumnOpen>, mut shown: Query<&mut Visibility, With<WhileOpen>>) {
    for mut visibility in &mut shown {
        visibility.set_if_neq(crate::ui::visible(open.0));
    }
}

/// An operation's button, by its place in the faction's list, and whether
/// the side can use it now.
#[derive(Component)]
pub struct Ability {
    index: usize,
    usable: bool,
}

/// An operation's icon, and the grey one shown while it can't be used.
#[derive(Component)]
pub struct AbilityIcon {
    image: Handle<Image>,
    greyed: Option<Handle<Image>>,
}

/// A button's frame picture, shown in the states its layout names.
#[derive(Component)]
pub struct AbilityFrame(Vec<tgdata::widgets::ViewElement>);

/// The bar of how far an operation's recharged, by its button's.
#[derive(Component)]
pub struct Recharge {
    index: usize,
    shaded: Shaded,
}

/// The part of a [`Recharge`] bar that's filled.
#[derive(Component)]
pub struct Charged;

/// An operation's button ready to spawn.
pub(super) struct Built {
    index: usize,
    /// What scripts call it.
    id: String,
    at: Rect,
    name: Marked,
    frames: Vec<Face>,
    icon: Option<(Rect, Handle<Image>, Option<Handle<Image>>)>,
    bar: Option<(Rect, Color, Shaded)>,
    /// What it plays as it's pressed, if its layout doesn't silence it.
    click: Option<crate::ui::Click>,
}

/// The floater's toggle and end cap, and the column's buttons for
/// `panel`'s operations, the floater being at the end of `within`: one
/// [`ENTRY`] after another down its [`LIST`], the end cap under the last.
/// The rest of the floater is drawn as it is.
pub(super) fn build(
    floater: &Widget,
    within: &[Step],
    drawer: &mut Drawer,
    panel: Option<&Panel>,
    bindings: &crate::keys::Bindings,
) -> Column {
    let operations = panel.map_or(&[][..], |p| &p.operations[..]);
    let rows = Rows::of(floater, within);
    let mut cap = Vec::new();
    for child in &floater.children {
        if child.name == TOGGLE {
            drawer.pressable(&TOGGLE_PRESS, child, within);
        } else if child.name == END {
            if !drawer.flags.floater_end_cap {
                continue;
            }
            let mut at = within.to_vec();
            if let Some(rows) = &rows {
                let down = cap_drop(floater, child, within, rows, operations.len());
                at.push(Step::By([0.0, down]));
            }
            let from = drawer.drawn.len();
            drawer.widget(child, &at);
            cap = drawer.drawn.split_off(from);
        } else {
            drawer.widget(child, within);
        }
    }
    let buttons = match &rows {
        Some(rows) => (operations.iter().enumerate())
            .map(|(row, op)| one(rows.entry, &rows.at(row), op, drawer, bindings))
            .collect(),
        None => Vec::new(),
    };
    Column { buttons, cap }
}

/// How far down to move the end `cap` from where its layout puts it, which
/// is for a full column: the game draws it under however many `count`
/// buttons there are.
fn cap_drop(floater: &Widget, cap: &Widget, within: &[Step], rows: &Rows, count: usize) -> f32 {
    let gap = floater.fields.number(END_OFFSET).unwrap_or(0.0);
    rows.top(count) + gap - cap.bounds(reach(within)).top
}

/// Where the column's rows go: one [`ENTRY`] after another down its
/// [`LIST`].
struct Rows<'a> {
    entry: &'a Widget,
    list: Vec<Step>,
    height: f32,
}

impl<'a> Rows<'a> {
    fn of(floater: &'a Widget, within: &[Step]) -> Option<Self> {
        let list = floater.find(LIST)?;
        let entry = list.find(ENTRY)?;
        let mut at = within.to_vec();
        at.extend(list.view.as_ref().map(|v| Step::Into(v.bounds)));
        let height = entry.bounds(reach(&at)).height();
        Some(Rows {
            entry,
            list: at,
            height,
        })
    }

    /// The steps to the `row`th entry.
    fn at(&self, row: usize) -> Vec<Step> {
        let mut at = self.list.clone();
        at.push(Step::By([0.0, row as f32 * self.height]));
        at.extend(self.entry.view.as_ref().map(|v| Step::Into(v.bounds)));
        at
    }

    /// The top of the `row`th row, or where it would be.
    fn top(&self, row: usize) -> f32 {
        reach(&self.list).top + row as f32 * self.height
    }
}

/// The button for `op`, its [`ENTRY`] at the end of `at`.
fn one(
    entry: &Widget,
    at: &[Step],
    op: &Operation,
    drawer: &mut Drawer,
    bindings: &crate::keys::Bindings,
) -> Built {
    let into = |chain: &[Step], w: &Widget| {
        let mut chain = chain.to_vec();
        chain.extend(w.view.as_ref().map(|v| Step::Into(v.bounds)));
        chain
    };
    let mut frames = Vec::new();
    let button = entry.find(BUTTON);
    if let Some(button) = button
        && let Some(view) = &button.view
    {
        drawer.faces(view, &into(at, button), &[], &mut frames);
    }
    let icon = button.and_then(|b| b.find(ICON)).and_then(|decal| {
        let image = drawer.pictures.get(op.icon.as_deref()?)?;
        let greyed = (drawer.pictures.images.get(&image))
            .and_then(super::grey)
            .map(|g| drawer.pictures.images.add(g));
        let chain = into(&into(at, button?), decal);
        Some((reach(&chain), image, greyed))
    });
    let bar = entry.find(RECHARGE).and_then(|bar| {
        let view = bar.view.as_ref()?;
        let fill = bar.parts.iter().find(|p| p.name == BAR)?;
        Some((
            reach(&into(at, bar)),
            Color::srgb_from_array(view.colour),
            Shaded::of(fill),
        ))
    });
    Built {
        index: op.index,
        id: crate::special_ops::called(op.id.as_str()),
        at: reach(at),
        name: bindings.marked(&action(op.index), &op.name),
        frames,
        icon,
        bar,
        click: button.map_or(Some(crate::ui::Click::COMMAND), |b| {
            super::laid::pressed(b, crate::ui::Click::COMMAND)
        }),
    }
}

impl Built {
    fn spawn(self, screen: &mut ChildSpawnerCommands) {
        let index = self.index;
        let at = self.at;
        let within = |inner: Rect| super::placed_in(inner, at);
        let click = self.click;
        let mut spawned = screen.spawn((
            Ability {
                index,
                usable: true,
            },
            Asks::new(action(index)),
            self.name,
            Hint(String::new()),
            on_screen(at),
            Button,
            crate::ui::called(self.id),
            Hovered::default(),
            Blocks,
            RelativeCursorPosition::default(),
            WhileOpen,
        ));
        if let Some(click) = click {
            spawned.insert(click);
        }
        spawned.with_children(|button| {
            for face in self.frames {
                button.spawn((
                    within(face.at),
                    ImageNode::new(face.image).with_mode(NodeImageMode::Stretch),
                    AbilityFrame(face.when),
                    Visibility::Hidden,
                    Pickable::IGNORE,
                ));
            }
            if let Some((inner, image, greyed)) = self.icon {
                button.spawn((
                    within(inner),
                    ImageNode::new(image.clone()).with_mode(NodeImageMode::Stretch),
                    AbilityIcon { image, greyed },
                    Pickable::IGNORE,
                ));
            }
            if let Some((inner, back, shaded)) = self.bar {
                button
                    .spawn((
                        within(inner),
                        BackgroundColor(back),
                        Recharge { index, shaded },
                        Pickable::IGNORE,
                    ))
                    .with_children(|bar| {
                        bar.spawn((
                            Node {
                                height: Val::Percent(100.0),
                                ..default()
                            },
                            BackgroundColor(shaded.colour(1.0)),
                            Charged,
                            Pickable::IGNORE,
                        ));
                    });
            }
        });
    }
}

/// Disables the buttons of operations the side can't use now, which
/// its key still asks for, and keeps each button's tooltip to what it does
/// and how long it has left to recharge.
pub fn refresh(
    mut commands: Commands,
    panel: Option<Res<Panel>>,
    sim: Res<Sim>,
    mut buttons: Query<(Entity, &mut Ability, &mut Hint)>,
) {
    let Some(panel) = panel else {
        return;
    };
    for (entity, mut button, mut hint) in &mut buttons {
        let usable = sim.0.check(panel.player, &probe(button.index)).is_ok();
        if button.usable != usable {
            button.usable = usable;
            match usable {
                true => _ = commands.entity(entity).remove::<InteractionDisabled>(),
                false => _ = commands.entity(entity).insert(InteractionDisabled),
            }
        }
        let Some(op) = panel.operations.iter().find(|o| o.index == button.index) else {
            continue;
        };
        let left = (sim.0.special_op(panel.player, button.index)).map_or(0.0, |o| o.left);
        let said = tip(&panel, op, left);
        hint.set_if_neq(Hint(said));
    }
}

/// What an operation's tooltip says under its name: what its effects do,
/// its Cost and Area, how long it has `left` to recharge while it is, and
/// its description, a blank line between each.
fn tip(panel: &Panel, op: &Operation, left: f32) -> String {
    let mut parts = Vec::new();
    let effects: Vec<String> = (op.effects.iter())
        .map(|line| match line.indented {
            true => format!("  {}", line.text),
            false => line.text.clone(),
        })
        .collect();
    parts.push(effects.join("\n"));
    let figures: Vec<String> = (op.figures.iter())
        .map(|(word, value)| format!("{word}  {value}"))
        .collect();
    parts.push(figures.join("\n"));
    if left > 0.0 {
        parts.push(panel.recharging(left));
    }
    parts.extend(op.description.clone());
    parts.retain(|p| !p.is_empty());
    parts.join("\n\n")
}

/// Shows each button's frame for the states the mouse puts it in, unfocused
/// while it can't be used, and its icon greyed then.
#[allow(clippy::type_complexity)]
pub fn show(
    buttons: Query<(&Ability, &Hovered, Has<bevy::ui::Pressed>, &Children)>,
    mut frames: Query<(&AbilityFrame, &mut Visibility)>,
    mut icons: Query<(&AbilityIcon, &mut ImageNode)>,
    flashing: crate::button_flashes::Flashing,
) {
    for (button, hovered, pressed, children) in &buttons {
        // The game keeps the frame of an operation that's recharging or
        // can't be afforded, though the button's disabled.
        let usable = button.usable;
        let holding = holding(false, hovered.get() && usable, pressed && usable, false);
        let on = flashing.sends(&crate::special_ops::action(button.index));
        let holding = match on {
            true => {
                let drawn = children.iter().filter_map(|c| frames.get(c).ok());
                super::flashed(
                    holding,
                    on,
                    super::targetable(drawn.flat_map(|(f, _)| &f.0)),
                )
            }
            false => holding,
        };
        for &child in children {
            if let Ok((frame, mut shown)) = frames.get_mut(child) {
                let all = frame.0.iter().all(|e| e.shown(&holding));
                shown.set_if_neq(crate::ui::visible(all));
            }
            if let Ok((icon, mut image)) = icons.get_mut(child) {
                let picture = match (button.usable, &icon.greyed) {
                    (false, Some(greyed)) => greyed,
                    _ => &icon.image,
                };
                if image.image != *picture {
                    image.image = picture.clone();
                }
            }
        }
    }
}

/// Fills each recharge bar as far as its operation's recharged: full when
/// it's ready.
pub fn fill(
    panel: Option<Res<Panel>>,
    sim: Res<Sim>,
    bars: Query<(&Recharge, &Children)>,
    mut fills: Query<(&mut Node, &mut BackgroundColor), With<Charged>>,
) {
    let Some(panel) = panel else {
        return;
    };
    for (bar, children) in &bars {
        let op = sim.0.special_op(panel.player, bar.index);
        let share = op.map_or(1.0, |o| o.charged());
        for &child in children {
            if let Ok((mut node, mut colour)) = fills.get_mut(child) {
                let width = Val::Percent(100.0 * share);
                if node.width != width {
                    node.width = width;
                }
                colour.set_if_neq(BackgroundColor(bar.shaded.colour(share)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::special_ops::tests::{operating, panel};

    fn when(states: &[&str]) -> tgdata::widgets::ViewElement {
        tgdata::widgets::ViewElement {
            name: "".into(),
            kind: None,
            bounds: Default::default(),
            when: states.iter().map(|s| s.to_string()).collect(),
            texture: None,
            colour: [1.0; 3],
            text: None,
            font: None,
            justify: None,
            tiles: None,
            children: Vec::new(),
            fields: Default::default(),
        }
    }

    #[test]
    fn the_end_cap_goes_under_the_last_button() {
        use tgdata::widgets::{Bounds, Edge};
        let widget = |name: &str, bounds: Bounds, children: Vec<Widget>| Widget {
            name: name.into(),
            kind: None,
            visible: true,
            view: Some(tgdata::widgets::ViewElement {
                bounds,
                ..when(&[])
            }),
            parts: Vec::new(),
            children,
            videos: Vec::new(),
            fields: Default::default(),
        };
        let at = |top: f32, height: f32| Bounds {
            top: Edge::Start(top),
            bottom: Edge::Past(height),
            ..Bounds::default()
        };
        // Shaped as the game's floater is, its cap placed for four.
        let entry = widget(ENTRY, at(0.0, 44.0), Vec::new());
        let list = widget(LIST, at(65.0, 300.0), vec![entry]);
        let cap = widget(END, at(243.0, 18.0), Vec::new());
        let mut floater = widget(FLOATER, at(100.0, 400.0), vec![list, cap.clone()]);
        floater.fields.0.push((END_OFFSET.into(), "2".into()));
        let within = vec![Step::Into(floater.view.as_ref().unwrap().bounds)];
        let rows = Rows::of(&floater, &within).unwrap();
        let drop = |count| cap_drop(&floater, &cap, &within, &rows, count);
        assert_eq!(drop(4), 0.0);
        assert_eq!(drop(1), -132.0);
        assert_eq!(drop(0), -176.0);
    }

    #[test]
    fn an_unusable_button_keeps_its_unfocused_frame_when_hovered() {
        let mut app = App::new();
        app.add_systems(Update, show);
        let frame = |states: &[&str]| (AbilityFrame(vec![when(states)]), Visibility::Hidden);
        let unfocused = app.world_mut().spawn(frame(&["ENABLED", "UNFOCUSED"])).id();
        let focused = app.world_mut().spawn(frame(&["ENABLED", "FOCUSED"])).id();
        let button = Ability {
            index: 0,
            usable: false,
        };
        app.world_mut()
            .spawn((button, Hovered(true)))
            .add_children(&[unfocused, focused]);
        app.update();
        let shown = |e| *app.world().get::<Visibility>(e).unwrap() == Visibility::Inherited;
        assert!(shown(unfocused));
        assert!(!shown(focused));
    }

    #[test]
    fn a_button_greys_once_used_and_its_bar_refills_as_it_recharges() {
        let mut app = App::new();
        app.insert_resource(Sim(operating(450.0)))
            .insert_resource(panel())
            .add_systems(Update, (refresh, fill));
        let shaded = Shaded::of(&tgdata::widgets::ViewElement {
            name: BAR.into(),
            kind: None,
            bounds: Default::default(),
            when: Vec::new(),
            texture: None,
            colour: [1.0; 3],
            text: None,
            font: None,
            justify: None,
            tiles: None,
            children: Vec::new(),
            fields: Default::default(),
        });
        let charged = app
            .world_mut()
            .spawn((Node::default(), BackgroundColor::DEFAULT, Charged))
            .id();
        app.world_mut()
            .spawn(Recharge { index: 0, shaded })
            .add_child(charged);
        let button = (
            Ability {
                index: 0,
                usable: false,
            },
            Hint(String::new()),
        );
        let button = app.world_mut().spawn(button).id();
        let look = |app: &mut App| {
            app.update();
            let world = app.world();
            let usable = world.get::<Ability>(button).unwrap().usable;
            assert_eq!(world.get::<InteractionDisabled>(button).is_none(), usable);
            let width = world.get::<Node>(charged).unwrap().width;
            let hint = world.get::<Hint>(button).unwrap().0.clone();
            (usable, width, hint.contains("Recharging"))
        };
        assert_eq!(look(&mut app), (true, Val::Percent(100.0), false));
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
        assert_eq!(look(&mut app), (false, Val::Percent(0.0), true));
    }
}
