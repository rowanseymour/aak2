//! The Message Log window as the original draws it, from its layout's
//! `SideMessageLogPanel`: its frame, title and list box, the whole log
//! scrolling within it, and its two close buttons. Its lines are those
//! both interfaces list ([`WholeLog`]), lettered and placed as its
//! layout's message line says, as the log on screen's are by its own.
//! Where the layouts have no such window, ours is drawn instead.

use bevy::prelude::*;
use tgdata::widgets::{Rect, Widget};

use super::laid::{self, Kit};
use super::lettering::{self, Letters};
use super::{DRAWN, Frame};
use super::{Drawing, windows};
use crate::Loaded;
use crate::displays::{Displays, Panel, PanelWindow};
use crate::messages::{ICON, ICON_GAP, ICON_MARGIN, LINE_GAP, Paged, Shade, WholeLog};
use crate::ui::Docks;

const WIDGET: &str = "SideMessageLogPanel";
/// A line of the log, and its parts: the icon's button and the words.
const LINE: &str = "MessageWidget";
const LINE_ICON: &str = "MessageWidgetButton";
const LINE_TEXT: &str = "MessageWidgetText";
const PANEL: Panel = Panel::MessageLog;

/// How the lines of a log are lettered and placed: the font of their
/// words, where in a line its icon goes, and how far in its words start.
#[derive(Component, Clone, PartialEq, Debug)]
pub(super) struct LogLetters {
    font: String,
    icon: Rect,
    words: f32,
}

impl LogLetters {
    /// How the log on screen's lines are.
    pub(super) fn on_screen() -> LogLetters {
        LogLetters {
            font: lettering::PLAIN.into(),
            icon: Rect {
                left: 0.0,
                top: ICON_MARGIN,
                right: ICON.x,
                bottom: ICON_MARGIN + ICON.y,
            },
            words: ICON.x + ICON_GAP,
        }
    }

    /// How `line`, a log's line in its layout, has them, its words' font
    /// read.
    pub(super) fn of(line: &Widget, kit: &mut Kit) -> LogLetters {
        let row = Rect {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        };
        let stock = LogLetters::on_screen();
        let icon = line.child(LINE_ICON).map_or(stock.icon, |i| i.bounds(row));
        let text = line.child(LINE_TEXT);
        let words = text.map_or(stock.words, |t| t.bounds(row).left);
        let font = (text.and_then(Widget::label_part)).map_or(stock.font, |part| kit.font(part));
        LogLetters { font, icon, words }
    }
}

pub(super) fn spawn(
    mut commands: Commands,
    loaded: Res<Loaded>,
    mut drawing: Drawing,
    displays: Res<Displays>,
    log: Res<crate::messages::MessageLog>,
    frames: Query<&Docks, With<Frame>>,
) {
    let widgets = loaded.game.game_widgets();
    let named = |w: &'_ Widget| match w.name == WIDGET {
        true => Some(w.clone()),
        false => w.find(WIDGET).cloned(),
    };
    let Some(widget) = widgets.iter().find_map(named) else {
        crate::messages::our_window(&mut commands, &log, &displays, DRAWN);
        return;
    };
    drawing.draw(|kit| {
        // Up already where it was open in the interface before.
        let display = crate::ui::display(displays.is_open(PANEL));
        let mut window = windows::window(&mut commands, &widget, display, kit);
        window.insert(PanelWindow(PANEL));
        // Its icons' tooltips are said where the game screen's are.
        if let Ok(docks) = frames.single() {
            window.insert(Docks(docks.0));
        }
        let window = window.id();
        let at = widget.bounds(Rect::SCREEN);
        let column = laid::scrolling(&mut commands, window, &widget, at, kit.pictures);
        let line = laid::viewport(&widget, at).0.and_then(|v| v.find(LINE));
        let look = line.map_or_else(LogLetters::on_screen, |l| LogLetters::of(l, kit));
        let gap = lettering::Measured {
            row_gap: Some(LINE_GAP),
            ..default()
        };
        commands
            .entity(column)
            .insert((WholeLog::default(), Paged, look, gap));
        for child in &widget.children {
            windows::close(&mut commands, window, (child, at), PANEL, kit);
        }
    });
}

/// Letters and places the lines of each log drawn with [`LogLetters`] as
/// they say, in the layouts' pixels.
pub(super) fn letter(
    mut commands: Commands,
    letters: Res<Letters>,
    added: Query<(Entity, Has<Text>, Has<ImageNode>), Added<Node>>,
    parents: Query<&ChildOf>,
    logs: Query<&LogLetters>,
) {
    for (part, text, icon) in &added {
        // How far down the log it is: 0 for a line, 1 for its icon.
        let Some((depth, look)) = (parents.iter_ancestors(part).enumerate())
            .find_map(|(depth, a)| Some((depth, logs.get(a).ok()?)))
        else {
            continue;
        };
        if text {
            let lettered = letters.lettered(&look.font, &look.font);
            let shade = Shade(lettered.2.color.alpha());
            let layout = TextLayout::linebreak(LineBreak::WordOrCharacter);
            commands.entity(part).insert((lettered, shade, layout));
        } else if icon && depth == 1 {
            commands.entity(part).insert(lettering::Measured {
                size: Some(Vec2::new(look.icon.width(), look.icon.height())),
                top_margin: Some(look.icon.top),
                ..default()
            });
        } else if depth == 0 {
            let indent = look.icon.left;
            commands.entity(part).insert(lettering::Measured {
                gap: Some(look.words - look.icon.right),
                edges: (indent != 0.0).then_some([indent, 0.0, 0.0, 0.0]),
                ..default()
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_line_is_placed_as_its_layout_says() {
        let look = LogLetters {
            font: "small".into(),
            icon: Rect {
                left: 10.0,
                top: 2.0,
                right: 26.0,
                bottom: 19.0,
            },
            words: 32.0,
        };
        let mut app = App::new();
        app.init_resource::<Letters>().add_systems(Update, letter);
        let world = app.world_mut();
        let list = world.spawn((look, Node::default())).id();
        let row = world.spawn((Node::default(), ChildOf(list))).id();
        let icon = (world.spawn((Node::default(), ImageNode::default(), ChildOf(row)))).id();
        app.update();
        let world = app.world();
        let row = world.get::<lettering::Measured>(row).unwrap();
        assert_eq!(row.gap, Some(6.0));
        assert_eq!(row.edges, Some([10.0, 0.0, 0.0, 0.0]));
        let icon = world.get::<lettering::Measured>(icon).unwrap();
        assert_eq!(icon.size, Some(Vec2::new(16.0, 17.0)));
        assert_eq!(icon.top_margin, Some(2.0));
    }
}
