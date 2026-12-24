//! The chat bar as the original draws it, from its layout's
//! `GameChatPanel`: the bar's picture, the filter dropdown showing who
//! it's for and the list it opens, the edit box and Send. What it shows
//! and does is the [`Chat`] both interfaces share; this only draws it.

use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui_widgets::Button;
use tgdata::widgets::{Rect, ViewElement, Widget};

use super::laid::{self, Kit, Laid};
use super::{Drawing, windows};
use crate::chat::{self, Chat, Choices, Filter, InList, Pick, Words};
use crate::messages::MessageLog;
use crate::{Leaders, Loaded, Sim};

const WIDGET: &str = "GameChatPanel";
const FILTER: &str = "FilterDropdown";
/// The dropdown's choice as it shows closed.
const FILTER_SHOWN: &str = "SelectedItem";
/// The list it opens, and how each of its rows looks.
const FILTER_LIST: &str = "ListBox";
const LIST_ROW: &str = "ItemLook";
/// What the dropdown's pictures are drawn in while its list is open, and
/// while it isn't.
const OPEN: &str = "OPEN";
const CLOSED: &str = "CLOSED";
const EDIT_BOX: &str = "ChatEditbox";
const EDIT_LABEL: &str = "Label";
const SEND: &str = "SendChatButton";

/// The bar, shown while the chat's open.
#[derive(Component)]
pub(super) struct Bar;

/// Where the bar names who it's for.
#[derive(Component)]
pub(super) struct Shown;

/// Where the bar shows what's typed.
#[derive(Component)]
pub(super) struct Typed;

/// One of the dropdown's pictures, drawn only while its list is open, or
/// only while it isn't.
#[derive(Component)]
pub(super) struct WhileOpen(bool);

/// How the filter's list is drawn, read from the layout, and what it was
/// last drawn offering.
#[derive(Resource)]
pub(super) struct FilterList {
    bar: Entity,
    /// The dropdown, on the screen, which the list opens below.
    at: Rect,
    list: Widget,
    drawn: Option<(Entity, chat::Listed)>,
}

/// The dropdown's control, which sounds only as it opens the list:
/// [sounds](../../../../docs/spec/sounds.toml#dropdown-open-close).
#[derive(Component)]
pub(super) struct Opener;

/// A row's highlight, shown while the pointer's over the row.
#[derive(Component)]
pub(super) struct Highlight;

pub(super) fn spawn(mut commands: Commands, loaded: Res<Loaded>, mut drawing: Drawing) {
    let widgets = loaded.game.game_widgets();
    let Some(widget) = widgets.iter().find(|w| w.name == WIDGET) else {
        return;
    };
    drawing.draw(|kit| {
        let bar = (windows::window(&mut commands, widget, Display::None, kit))
            .insert((Bar, GlobalZIndex(crate::ui::layer::CHAT)))
            .id();
        let at = widget.bounds(Rect::SCREEN);
        for child in &widget.children {
            if child.name == FILTER {
                filter(&mut commands, bar, child, at, kit);
            } else if child.name == EDIT_BOX {
                let label = child.child(EDIT_LABEL);
                if let Some(holder) =
                    label.and_then(|l| words(&mut commands, bar, l, child.bounds(at), kit))
                {
                    commands.entity(holder).insert(Typed);
                }
                commands
                    .spawn((
                        Laid::over(child.bounds(at), Vec2::ZERO),
                        Node::default(),
                        Button,
                        Hovered::default(),
                        crate::ui::called(chat::BOX),
                        crate::ui::Blocks,
                        ChildOf(bar),
                    ))
                    .observe(chat::take_keyboard);
            } else if child.name == SEND {
                laid::button(&mut commands, bar, (child, at), chat::SEND, false, kit)
                    .observe(chat::send_pressed);
            }
            // Its buddy list button is left out: the list was the online
            // service's, which this project doesn't offer.
        }
    });
}

/// The filter dropdown: who the bar's for, with its arrow, all one
/// control opening the list of who it can be for:
/// [interface](../../../../docs/spec/interface.toml#dropdown-one-control).
/// Its `OpenButton` is left out, as the original never draws it.
fn filter(commands: &mut Commands, bar: Entity, dropdown: &Widget, within: Rect, kit: &mut Kit) {
    let at = dropdown.bounds(within);
    let parts = dropdown.view.iter().flat_map(|v| &v.children);
    for part in parts {
        let open = part.when.iter().any(|w| w.eq_ignore_ascii_case(OPEN));
        let closed = part.when.iter().any(|w| w.eq_ignore_ascii_case(CLOSED));
        if !open && !closed {
            laid::elements(commands, bar, part, at, kit);
            continue;
        }
        let Some((image, _)) = (part.texture.as_deref()).and_then(|t| kit.pictures.sized(t)) else {
            continue;
        };
        commands.spawn((
            Laid::over(part.bounds.place(at), Vec2::ZERO),
            Node::default(),
            ImageNode::new(image).with_mode(NodeImageMode::Stretch),
            WhileOpen(open),
            crate::ui::visible(closed),
            Pickable::IGNORE,
            ChildOf(bar),
        ));
    }
    if let Some(shown) = dropdown.child(FILTER_SHOWN) {
        if let Some(view) = &shown.view {
            laid::elements(commands, bar, view, at, kit);
        }
        if let Some(holder) = words(commands, bar, shown, at, kit) {
            commands.entity(holder).insert(Shown);
        }
    }
    commands
        .spawn((
            Laid::over(at, Vec2::ZERO),
            Node::default(),
            Button,
            Hovered::default(),
            crate::ui::Click::OPEN,
            crate::ui::called(chat::FILTER),
            crate::ui::Blocks,
            InList,
            Opener,
            ChildOf(bar),
        ))
        .observe(chat::toggle_list);
    if let Some(list) = dropdown.child(FILTER_LIST) {
        commands.insert_resource(FilterList {
            bar,
            at,
            list: list.clone(),
            drawn: None,
        });
    }
}

/// Where the filter's list goes for `rows` choices: right under the
/// dropdown, as wide, with a margin above and below its rows:
/// [interface](../../../../docs/spec/interface.toml#dropdown-list-place),
/// [height](../../../../docs/spec/interface.toml#dropdown-list-height).
/// Gives it and how tall a row is.
fn list_at(dropdown: Rect, list: &Widget, rows: usize) -> (Rect, f32) {
    let number = |key, or| list.fields.number(key).unwrap_or(or);
    let shown = rows.clamp(1, number("num_visible_items", 10.0) as usize);
    let row = number("item_height", laid::ROW);
    let margin = number("vertical_item_offset", 0.0);
    let at = Rect {
        left: dropdown.left,
        top: dropdown.bottom,
        right: dropdown.right,
        bottom: dropdown.bottom + margin * 2.0 + shown as f32 * row,
    };
    (at, row)
}

/// Draws the filter's list while it's open, afresh as what it offers
/// changes, and takes it down as it closes. AA's chat never offers more
/// than its list shows at once, so its scroll bar is never drawn:
/// [interface](../../../../docs/spec/interface.toml#dropdown-scroll-bar).
pub(super) fn list(
    mut commands: Commands,
    chat: Res<Chat>,
    choices: Choices,
    list: Option<ResMut<FilterList>>,
    mut drawing: Drawing,
) {
    let Some(mut list) = list else {
        return;
    };
    let offered = chat.is_listing().then(|| choices.listed());
    let same = match (&list.drawn, &offered) {
        (Some((_, drawn)), Some(offered)) => drawn == offered,
        (None, None) => true,
        _ => false,
    };
    if same {
        return;
    }
    if let Some((drawn, _)) = list.drawn.take() {
        commands.entity(drawn).try_despawn();
    }
    let Some(offered) = offered else {
        return;
    };
    let (at, row) = list_at(list.at, &list.list, offered.len());
    let FilterList {
        bar, list: widget, ..
    } = &*list;
    let frame = drawing.draw(|kit| {
        let frame = commands
            .spawn((
                Laid::over(Rect::SCREEN, Vec2::ZERO),
                Node::default(),
                // Over the rest of the interface, the resource bar under
                // the chat bar included.
                GlobalZIndex(crate::ui::layer::LIST),
                Pickable::IGNORE,
                ChildOf(*bar),
            ))
            .id();
        commands.spawn((
            Laid::over(at, Vec2::ZERO),
            Node::default(),
            Hovered::default(),
            InList,
            crate::ui::Blocks,
            ChildOf(frame),
        ));
        if let Some(view) = &widget.view {
            laid::elements(&mut commands, frame, view, at, kit);
        }
        let look = widget.child(LIST_ROW);
        let margin = widget.fields.number("vertical_item_offset").unwrap_or(0.0);
        for (i, (filter, name, key)) in offered.iter().enumerate() {
            let top = at.top + margin + i as f32 * row;
            let row_at = Rect {
                top,
                bottom: top + row,
                ..at
            };
            choice(
                &mut commands,
                frame,
                (row_at, look),
                (*filter, name, key),
                kit,
            );
        }
        frame
    });
    list.drawn = frame.map(|frame| (frame, offered));
}

/// One of the list's rows, `at` on the screen and drawn as `look`: who
/// it's for, white, over a highlight while the pointer's on it:
/// [interface](../../../../docs/spec/interface.toml#dropdown-list-look),
/// [highlight](../../../../docs/spec/interface.toml#dropdown-highlight).
fn choice(
    commands: &mut Commands,
    frame: Entity,
    (at, look): (Rect, Option<&Widget>),
    (filter, name, key): (Filter, &str, &str),
    kit: &mut Kit,
) {
    let item = look.map_or(at, |l| l.bounds(at));
    let origin = Vec2::new(at.left, at.top);
    let row = commands
        .spawn((
            Laid::over(at, Vec2::ZERO),
            Node {
                overflow: Overflow::clip(),
                ..default()
            },
            Button,
            Hovered::default(),
            crate::ui::choice_called(chat::FILTER, key),
            crate::ui::Blocks,
            Pick(filter),
            InList,
            ChildOf(frame),
        ))
        .observe(chat::pick)
        .id();
    let lit = (look.and_then(|l| l.view.as_ref()))
        .into_iter()
        .flat_map(|v| &v.children)
        .filter(|p| p.when.iter().any(|w| w.eq_ignore_ascii_case("FOCUSED")));
    for part in lit {
        let Some((image, _)) = (part.texture.as_deref()).and_then(|t| kit.pictures.sized(t)) else {
            continue;
        };
        commands.spawn((
            Laid::over(part.bounds.place(item), origin),
            Node::default(),
            ImageNode::new(image).with_mode(NodeImageMode::Stretch),
            Highlight,
            Visibility::Hidden,
            Pickable::IGNORE,
            ChildOf(row),
        ));
    }
    if let Some(part) = look.and_then(Widget::label_part) {
        words_at(commands, row, part, item, origin, name, kit);
    }
}

/// `name` in `part`'s font, placed in `item` as `part` says, its node
/// placed from `origin`. White, whatever colour the layout asks for:
/// [interface](../../../../docs/spec/interface.toml#dropdown-list-look).
fn words_at(
    commands: &mut Commands,
    row: Entity,
    part: &ViewElement,
    item: Rect,
    origin: Vec2,
    name: &str,
    kit: &mut Kit,
) {
    let font = kit.font(part);
    let holder = commands
        .spawn((
            Laid::over(part.bounds.place(item), origin),
            Node::default(),
            Pickable::IGNORE,
            ChildOf(row),
        ))
        .id();
    commands.spawn((
        kit.letters.text(&font, name, Color::WHITE),
        TextLayout::new(Justify::Left, LineBreak::NoWrap),
        ChildOf(holder),
    ));
}

/// Shows the dropdown's arrow as its list is open or not, and each row's
/// highlight while the pointer's on it. Silences the dropdown while its
/// list is open, as a press then closes it.
pub(super) fn light(
    mut commands: Commands,
    chat: Res<Chat>,
    openers: Query<(Entity, Has<crate::ui::Click>), With<Opener>>,
    mut arrows: Query<(&WhileOpen, &mut Visibility), Without<Highlight>>,
    rows: Query<(&Hovered, &Children), With<Pick>>,
    mut lit: Query<&mut Visibility, With<Highlight>>,
) {
    for (when, mut shown) in &mut arrows {
        shown.set_if_neq(crate::ui::visible(when.0 == chat.is_listing()));
    }
    for (opener, sounds) in &openers {
        match (chat.is_listing(), sounds) {
            (true, true) => _ = commands.entity(opener).remove::<crate::ui::Click>(),
            (false, false) => _ = commands.entity(opener).insert(crate::ui::Click::OPEN),
            _ => {}
        }
    }
    for (hovered, children) in &rows {
        for &child in children {
            if let Ok(mut shown) = lit.get_mut(child) {
                shown.set_if_neq(crate::ui::visible(hovered.get()));
            }
        }
    }
}

/// A label widget's words, empty until filled in, placed `within` its
/// parent's bounds on one line, clipped to them. Words too long for them
/// show their end, as an edit box scrolls to what's being typed. Gives
/// the node whose child holds them.
fn words(
    commands: &mut Commands,
    bar: Entity,
    label: &Widget,
    within: Rect,
    kit: &mut Kit,
) -> Option<Entity> {
    let part = label.label_part()?;
    let at = part.bounds.place(label.bounds(within));
    let font = kit.font(part);
    let clip = commands
        .spawn((
            Laid::over(at, Vec2::ZERO),
            Node {
                justify_content: JustifyContent::End,
                overflow: Overflow::clip(),
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(bar),
        ))
        .id();
    // At least as wide as the box, so short words start at its left.
    let line = commands
        .spawn((
            Node {
                min_width: percent(100),
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(clip),
        ))
        .id();
    let colour = Color::srgb_from_array(part.colour);
    commands.spawn((
        kit.letters.text(&font, "", colour),
        TextLayout::new(Justify::Left, LineBreak::NoWrap),
        TextBackgroundColor(Color::NONE),
        ChildOf(line),
    ));
    Some(line)
}

/// Takes down what [`filter`] read.
pub(super) fn leave(mut commands: Commands) {
    commands.remove_resource::<FilterList>();
}

/// Shows the bar while the chat's open, naming who it's for and what's
/// typed, lit while highlighted.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    chat: Res<Chat>,
    words: Res<Words>,
    sim: Res<Sim>,
    leaders: Res<Leaders>,
    log: Res<MessageLog>,
    mut bars: Query<(&mut Node, Ref<Bar>)>,
    shown: Query<&Children, With<Shown>>,
    typed: Query<&Children, With<Typed>>,
    mut texts: Query<&mut Text>,
    mut backs: Query<&mut TextBackgroundColor>,
) {
    let added = bars.iter().any(|(_, bar)| bar.is_added());
    if !chat.is_changed() && !added {
        return;
    }
    for (mut node, _) in &mut bars {
        let display = crate::ui::display(chat.is_open());
        if node.display != display {
            node.display = display;
        }
    }
    let mut fill = |holders: Vec<&Children>, words: String| {
        for &text in holders.into_iter().flatten() {
            if let Ok(mut text) = texts.get_mut(text)
                && text.0 != words
            {
                text.0 = words.clone();
            }
        }
    };
    fill(
        shown.iter().collect(),
        chat.shown(&words, &sim.0, &leaders, &log),
    );
    fill(typed.iter().collect(), chat.typed());
    let lit = match chat.is_lit() {
        true => crate::fields::ORIGINAL_LIT,
        false => Color::NONE,
    };
    for &text in typed.iter().flatten() {
        if let Ok(mut back) = backs.get_mut(text) {
            back.set_if_neq(TextBackgroundColor(lit));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dropdown_sounds_only_as_it_opens_its_list() {
        let mut app = App::new();
        app.insert_resource(Chat::opened())
            .add_systems(Update, light);
        let opener = app.world_mut().spawn((Opener, crate::ui::Click::OPEN)).id();
        let sounds = |app: &mut App, listing| {
            app.insert_resource(Chat::listing(listing));
            app.update();
            app.world().get::<crate::ui::Click>(opener).is_some()
        };
        assert!(!sounds(&mut app, true));
        assert!(sounds(&mut app, false));
    }

    #[test]
    fn the_filter_list_opens_under_the_dropdown_as_tall_as_its_rows() {
        let fields = [("num_visible_items", "10"), ("item_height", "20")]
            .into_iter()
            .chain([("vertical_item_offset", "10")])
            .map(|(k, v)| (k.to_string(), v.to_string()));
        let list = Widget {
            name: FILTER_LIST.into(),
            kind: Some("LISTBOX".into()),
            visible: true,
            view: None,
            parts: Vec::new(),
            children: Vec::new(),
            videos: Vec::new(),
            fields: tgdata::widgets::Fields(fields.collect()),
        };
        let dropdown = Rect {
            left: 323.0,
            top: 499.0,
            right: 408.0,
            bottom: 517.0,
        };
        let placed = |rows| {
            let (at, row) = list_at(dropdown, &list, rows);
            (at.left, at.top, at.width(), at.height(), row)
        };
        assert_eq!(placed(2), (323.0, 517.0, 85.0, 60.0, 20.0));
        assert_eq!(placed(9).3, 200.0);
        // No more rows than it shows at once, and never none.
        assert_eq!(placed(14).3, 220.0);
        assert_eq!(placed(0).3, 40.0);
    }

    #[test]
    fn the_bar_shows_while_open_naming_who_its_for_and_whats_typed() {
        let mut app = App::new();
        app.insert_resource(Chat::default())
            .insert_resource(Words::default())
            .insert_resource(Sim(crate::orders::testing::fresh()))
            .insert_resource(crate::messages::testing::log())
            .init_resource::<Leaders>()
            .add_systems(Update, show);
        let world = app.world_mut();
        let bar = world.spawn((Bar, Node::default())).id();
        let shown = world.spawn(Shown).id();
        let shown_text = world.spawn((Text::default(), ChildOf(shown))).id();
        let typed = world.spawn(Typed).id();
        let typed_text = world.spawn((Text::default(), ChildOf(typed))).id();
        app.update();
        let display = |app: &App| app.world().get::<Node>(bar).unwrap().display;
        assert_eq!(display(&app), Display::None);
        app.insert_resource(Chat::opened());
        app.update();
        assert_eq!(display(&app), Display::Flex);
        let text = |app: &App, e| app.world().get::<Text>(e).unwrap().0.clone();
        assert_eq!(text(&app, shown_text), "All");
        assert_eq!(text(&app, typed_text), "_");
    }
}
