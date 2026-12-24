//! Screens and windows drawn from the original's layouts in the layouts'
//! own pixels, over a [`Stage`] standing for the layouts' screen: their
//! tiled frames, strips, pictures, labels, scrolling boxes and buttons,
//! each node placed and sized by [`Laid`] and kept to the [`LayoutScale`].

use bevy::picking::events::{PointerClick, PointerDrag, PointerDragStart, PointerPress};
use bevy::picking::hover::Hovered;
use bevy::picking::pointer::PointerButton;
use bevy::prelude::*;
use bevy::text::Font as Face;
use bevy::ui::{InteractionDisabled, RelativeCursorPosition, ScrollPosition, UiGlobalTransform};
use bevy::ui_widgets::{Button, ScrollArea};
use tgdata::widgets::{Rect, Tiles, ViewElement, Widget};

use super::Pictures;
use super::lettering::{LayoutScale, Letters, PLAIN};

/// The least a row of a list is.
pub(crate) const ROW: f32 = 20.0;

const ITEMS: &str = "ItemPanel";
const SCROLL_BAR: &str = "SCROLLBAR";

/// A node standing for the layouts' screen, fitted to the window's
/// largest rectangle of its shape, what's drawn by its layout within it.
#[derive(Component)]
pub(crate) struct Stage;

/// A node's place and size in the layouts' pixels, within its parent,
/// kept to the [`LayoutScale`].
#[derive(Component, Clone, Copy, Default)]
pub(crate) struct Laid {
    pub at: Option<Vec2>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub min_height: Option<f32>,
    /// Space before it across and down.
    pub margin: Vec2,
}

impl Laid {
    /// Covering `at`, placed from the corner `from`.
    pub fn over(at: Rect, from: Vec2) -> Laid {
        Laid {
            at: Some(Vec2::new(at.left, at.top) - from),
            width: Some(at.width()),
            height: Some(at.height()),
            ..default()
        }
    }
}

/// A picture repeated across its node at the layouts' size.
#[derive(Component)]
pub(crate) struct Tiling;

/// One of a button's pictures, drawn while all the states its elements
/// name hold.
#[derive(Component)]
pub(crate) struct Look(Vec<ViewElement>);

/// A button's words, and their colour normally and while it's disabled.
#[derive(Component)]
pub(crate) struct Words {
    colour: Color,
    disabled: Color,
}

/// A box that scrolls, its bar and how far the bar's grip can travel.
#[derive(Component)]
pub(crate) struct Scrolled {
    bar: Entity,
    grip: Entity,
    /// The grip's top at either end of its travel, in layout pixels.
    travel: [f32; 2],
}

/// A list box: a scrolling box that shows `shown` whole rows of those in
/// `content`, and scrolls by them.
#[derive(Component)]
pub(crate) struct Rows {
    shown: usize,
    content: Entity,
    /// The first row it shows.
    first: f32,
    /// How far it's been asked to scroll since, short of a row, in the
    /// interface's pixels.
    carry: f32,
    /// How tall a row was when it last settled, in the interface's
    /// pixels.
    row: f32,
}

/// A scroll bar's arrow, stepping its box on through the items of
/// `content`, or back.
#[derive(Component)]
pub(crate) struct Arrow {
    area: Entity,
    content: Entity,
    more: bool,
}

/// A scroll bar's grip, dragged to scroll its box, and how far the box was
/// scrolled as the drag in hand began, while it's still held.
#[derive(Component)]
pub(crate) struct Grip {
    area: Entity,
    from: Option<f32>,
}

/// A scroll bar's track, `length` layout pixels along, pressed off the grip
/// to scroll its box a page.
#[derive(Component)]
pub(crate) struct Track {
    area: Entity,
    length: f32,
}

/// What drawing a layout reads from: its pictures, its fonts and its
/// words.
pub(crate) struct Kit<'k, 'g> {
    pub pictures: &'k mut Pictures<'g>,
    pub letters: &'k mut Letters,
    pub faces: &'k mut Assets<Face>,
    pub strings: &'k tgdata::Strings,
}

impl Kit<'_, '_> {
    /// The font `part` is lettered in, read if it hasn't been.
    pub fn font(&mut self, part: &ViewElement) -> String {
        let font = part.font.as_deref().unwrap_or(PLAIN);
        self.letters.read(self.pictures.game, self.faces, font);
        font.to_string()
    }
}

/// Draws `element`, its bounds placed `within`, and its children, in the
/// order written: tiled frames, strips, pictures and labels' words, those
/// it's only drawn in some states aside.
pub(crate) fn elements(
    commands: &mut Commands,
    parent: Entity,
    element: &ViewElement,
    within: Rect,
    kit: &mut Kit,
) {
    if !element.shown(&tgdata::widgets::RESTING) {
        return;
    }
    let at = element.bounds.place(within);
    if let Some(tiles) = &element.tiles {
        tiled(commands, parent, at, tiles, kit.pictures);
    } else if element.kind.as_deref() == Some("DECAL_TILED_DIRECTIONAL") {
        strip(commands, parent, at, element, kit.pictures);
    } else if let Some((image, _)) =
        (element.texture.as_deref()).and_then(|t| kit.pictures.sized(t))
    {
        commands.spawn((
            Laid::over(at, Vec2::ZERO),
            Node::default(),
            ImageNode::new(image).with_mode(NodeImageMode::Stretch),
            Pickable::IGNORE,
            ChildOf(parent),
        ));
    } else if element.kind.as_deref() == Some("LABEL")
        && let Some(text) = &element.text
    {
        let words = kit.strings.localized(text);
        label(
            commands,
            parent,
            Laid::over(at, Vec2::ZERO),
            element,
            words,
            kit,
        );
    }
    for child in &element.children {
        elements(commands, parent, child, at, kit);
    }
}

/// A label's `words`, laid as `at`, in its font and colour and lined up as
/// it says, wrapping within its width. Gives the node holding them.
pub(crate) fn label(
    commands: &mut Commands,
    parent: Entity,
    at: Laid,
    part: &ViewElement,
    words: String,
    kit: &mut Kit,
) -> Entity {
    let font = kit.font(part);
    let (justify, along) = match part.justify.as_deref().map(str::to_ascii_lowercase) {
        Some(j) if j.starts_with("center") => (Justify::Center, JustifyContent::Center),
        Some(j) if j.starts_with("right") => (Justify::Right, JustifyContent::End),
        _ => (Justify::Left, JustifyContent::Start),
    };
    let holder = commands
        .spawn((
            at,
            Node {
                justify_content: along,
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id();
    commands.spawn((
        kit.letters
            .text(&font, &words, Color::srgb_from_array(part.colour)),
        TextLayout::new(justify, LineBreak::WordOrCharacter),
        ChildOf(holder),
    ));
    holder
}

/// A row of a list: an icon and words beside it, each placed in a row
/// `ROW` tall at the top of the list, the row as tall as the words, and
/// never under that. `icon` is where its icon goes and its picture, and
/// `words` where they go, in what font and colour; the font's been read.
/// Gives the row.
pub(crate) fn line(
    commands: &mut Commands,
    list: Entity,
    margin: f32,
    icon: Option<(Rect, Option<Handle<Image>>)>,
    words: Option<(Rect, &str, String, Color)>,
    letters: &Letters,
) -> Entity {
    let row = commands
        .spawn((
            Laid {
                min_height: Some(ROW),
                margin: Vec2::new(0.0, margin),
                ..default()
            },
            Node {
                align_items: AlignItems::Start,
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(list),
        ))
        .id();
    let mut across = 0.0;
    if let Some((at, image)) = icon {
        let node = commands
            .spawn((
                Laid {
                    width: Some(at.width()),
                    height: Some(at.height()),
                    margin: Vec2::new(at.left, at.top),
                    ..default()
                },
                Node {
                    flex_shrink: 0.0,
                    ..default()
                },
                Pickable::IGNORE,
                ChildOf(row),
            ))
            .id();
        if let Some(image) = image {
            (commands.entity(node)).insert(ImageNode::new(image).with_mode(NodeImageMode::Stretch));
        }
        across = at.right;
    }
    if let Some((at, font, words, colour)) = words {
        let holder = commands
            .spawn((
                Laid {
                    width: Some(at.width()),
                    margin: Vec2::new(at.left - across, at.top),
                    ..default()
                },
                Node::default(),
                Pickable::IGNORE,
                ChildOf(row),
            ))
            .id();
        commands.spawn((
            letters.text(font, &words, colour),
            TextLayout::new(Justify::Left, LineBreak::WordOrCharacter),
            ChildOf(holder),
        ));
    }
    row
}

/// A panel's view: its tiled frame and fill.
pub(crate) fn panel(
    commands: &mut Commands,
    stage: Entity,
    widget: &Widget,
    pictures: &mut Pictures,
) {
    let at = widget.bounds(Rect::SCREEN);
    let Some(view) = &widget.view else {
        return;
    };
    for child in &view.children {
        if let Some(tiles) = &child.tiles {
            tiled(commands, stage, child.bounds.place(at), tiles, pictures);
        }
    }
}

/// Draws a tiled decal over `at` as one picture, composed at the
/// layouts' size, so its pieces can't come apart where the window's
/// pixels don't fall on theirs.
pub(crate) fn tiled(
    commands: &mut Commands,
    parent: Entity,
    at: Rect,
    tiles: &Tiles,
    pictures: &mut Pictures,
) {
    let size = UVec2::new(at.width().round() as u32, at.height().round() as u32);
    let Some(image) = compose(size, tiles, pictures) else {
        return;
    };
    commands.spawn((
        Laid::over(at, Vec2::ZERO),
        Node::default(),
        ImageNode::new(pictures.images.add(image)).with_mode(NodeImageMode::Stretch),
        Pickable::IGNORE,
        ChildOf(parent),
    ));
}

/// Draws a strip running across `at`: half its ends' picture at either
/// end and its centre's repeated between, at the pictures' own height,
/// halfway down `at`.
fn strip(
    commands: &mut Commands,
    parent: Entity,
    at: Rect,
    element: &ViewElement,
    pictures: &mut Pictures,
) {
    let Some((image, placed)) = stripped(at, element, pictures) else {
        return;
    };
    commands.spawn((
        Laid::over(placed, Vec2::ZERO),
        Node::default(),
        ImageNode::new(image).with_mode(NodeImageMode::Stretch),
        Pickable::IGNORE,
        ChildOf(parent),
    ));
}

/// A horizontal strip's picture, its ends either side of its centre
/// repeated, as wide as `at` and as tall as its ends, and where it goes:
/// across `at`, centred down it.
pub(crate) fn stripped(
    at: Rect,
    element: &ViewElement,
    pictures: &mut Pictures,
) -> Option<(Handle<Image>, Rect)> {
    let ends = element.fields.image("ends_texture")?;
    let centre = element.fields.image("center_texture")?;
    if !element.across() {
        return None;
    }
    let (ends, centre) = (pixels(pictures, &ends)?, pixels(pictures, &centre)?);
    let (w, h) = (at.width().round() as u32, ends.size.y);
    let half = (ends.size.x / 2).min(w / 2);
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let pixel = match x {
                x if x < half => ends.at(x, y),
                x if x >= w - half => ends.at(ends.size.x - (w - x), y),
                x => centre.at(x - half, y),
            };
            data.extend_from_slice(pixel);
        }
    }
    let top = at.top + (at.height() - h as f32) / 2.0;
    let placed = Rect {
        top,
        bottom: top + h as f32,
        ..at
    };
    Some((pictures.images.add(image(UVec2::new(w, h), data)), placed))
}

/// A picture's size and pixels, four bytes each.
struct Pixels {
    size: UVec2,
    data: Vec<u8>,
}

impl Pixels {
    /// The pixel at `x`, `y`, the picture repeated past its edges.
    fn at(&self, x: u32, y: u32) -> &[u8] {
        let (x, y) = (x % self.size.x.max(1), y % self.size.y.max(1));
        let i = ((y * self.size.x + x) * 4) as usize;
        self.data.get(i..i + 4).unwrap_or(&[0; 4])
    }
}

fn pixels(pictures: &mut Pictures, path: &str) -> Option<Pixels> {
    let (size, data) = pictures.rgba(path)?;
    Some(Pixels { size, data })
}

/// An image `size` across and down of `data`'s pixels, four bytes each.
fn image(size: UVec2, data: Vec<u8>) -> Image {
    Image::new(
        bevy::render::render_resource::Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        data,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    )
}

/// A tiled decal `size` across and down: the corners' quarters in the
/// corners, each edge's picture repeated along it from its start, and the
/// centre's repeated over the rest from its top left.
fn compose(size: UVec2, tiles: &Tiles, pictures: &mut Pictures) -> Option<Image> {
    let corners = pixels(pictures, &tiles.corners)?;
    let [left, right, top, bottom, centre] = [
        &tiles.left,
        &tiles.right,
        &tiles.top,
        &tiles.bottom,
        &tiles.center,
    ]
    .map(|p| pixels(pictures, p));
    let (left, right, top, bottom, centre) = (left?, right?, top?, bottom?, centre?);
    let c = corners.size / 2;
    let (w, h) = (size.x, size.y);
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let column = (x >= c.x) as u8 + (x >= w.saturating_sub(c.x)) as u8;
            let row = (y >= c.y) as u8 + (y >= h.saturating_sub(c.y)) as u8;
            // Within the corners' right or bottom quarters.
            let (rx, ry) = (
                (x + c.x * 2).saturating_sub(w),
                (y + c.y * 2).saturating_sub(h),
            );
            let pixel = match (column, row) {
                (0, 0) => corners.at(x, y),
                (2, 0) => corners.at(rx, y),
                (0, 2) => corners.at(x, ry),
                (2, 2) => corners.at(rx, ry),
                (1, 0) => top.at(x - c.x, y),
                (1, 2) => bottom.at(x - c.x, (y + bottom.size.y).saturating_sub(h)),
                (0, 1) => left.at(x, y - c.y),
                (2, 1) => right.at((x + right.size.x).saturating_sub(w), y - c.y),
                _ => centre.at(x - c.x, y - c.y),
            };
            data.extend_from_slice(pixel);
        }
    }
    Some(image(size, data))
}

/// The viewport holding a panel's item panel, and the viewport's bounds,
/// the panel being at `at`.
pub(crate) fn viewport(panel: &Widget, at: Rect) -> (Option<&Widget>, Rect) {
    let viewport = (panel.children.iter()).find(|c| c.child(ITEMS).is_some());
    (viewport, viewport.map_or(at, |v| v.bounds(at)))
}

/// Where a panel's scrolling box shows its items, the panel being at
/// `at`.
pub(crate) fn items(panel: &Widget, at: Rect) -> Rect {
    let (viewport, viewport_at) = viewport(panel, at);
    (viewport.and_then(|v| v.child(ITEMS))).map_or(viewport_at, |i| i.bounds(viewport_at))
}

/// A panel's scrolling box, over its viewport's item panel, and its
/// scroll bar, hidden until what's in the box is taller than it. Gives the
/// column its items go in.
pub(crate) fn scrolling(
    commands: &mut Commands,
    stage: Entity,
    panel: &Widget,
    at: Rect,
    pictures: &mut Pictures,
) -> Entity {
    let (viewport_widget, viewport_at) = viewport(panel, at);
    let bar = viewport_widget.and_then(scroll_bar);
    let bar = bar.map(|b| (b, b.bounds(viewport_at)));
    scroller(commands, stage, items(panel, at), bar, None, pictures)
}

/// The scroll bar among a widget's own.
pub(crate) fn scroll_bar(widget: &Widget) -> Option<&Widget> {
    (widget.children.iter()).find(|c| c.kind.as_deref() == Some(SCROLL_BAR))
}

/// A scrolling box over `items_at`, and the scroll bar `bar` at its
/// place, hidden until what's in the box is taller than it: a list box
/// showing `rows` of its [`ROW`]s, if given. Gives the column its items
/// go in.
pub(crate) fn scroller(
    commands: &mut Commands,
    stage: Entity,
    items_at: Rect,
    bar: Option<(&Widget, Rect)>,
    rows: Option<usize>,
    pictures: &mut Pictures,
) -> Entity {
    let (bar, bar_at) = (bar.map(|b| b.0), bar.map(|b| b.1));
    let bar_node = commands
        .spawn((
            Laid::over(bar_at.unwrap_or(items_at), Vec2::ZERO),
            Node::default(),
            Visibility::Hidden,
            ChildOf(stage),
        ))
        .id();
    let area = commands
        .spawn((
            Laid::over(items_at, Vec2::ZERO),
            Node {
                flex_direction: FlexDirection::Column,
                overflow: Overflow::scroll_y(),
                ..default()
            },
            ScrollPosition::default(),
            ScrollArea,
            RelativeCursorPosition::default(),
            ChildOf(stage),
        ))
        .id();
    let content = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(area),
        ))
        .id();
    if let Some(shown) = rows {
        commands.entity(area).insert(Rows {
            shown,
            content,
            first: 0.0,
            carry: 0.0,
            row: 0.0,
        });
    }
    let mut grip = Entity::PLACEHOLDER;
    let mut travel = [0.0, 0.0];
    if let (Some(bar), Some(bar_at)) = (bar, bar_at) {
        for child in &bar.children {
            let child_at = child.bounds(bar_at);
            let rel = |r: Rect| Rect {
                left: r.left - bar_at.left,
                top: r.top - bar_at.top,
                right: r.right - bar_at.left,
                bottom: r.bottom - bar_at.top,
            };
            match child.kind.as_deref() {
                Some("SLIDER") => {
                    let length = child_at.height();
                    // Its grip and its track sound as they're pressed:
                    // [sounds](../../../../docs/spec/sounds.toml#slider-click).
                    let click = crate::ui::Click::SLIDER.named(child.fields.value("sound_clicked"));
                    let mut track = commands.spawn((
                        Laid::over(rel(child_at), Vec2::ZERO),
                        Node::default(),
                        Track { area, length },
                        RelativeCursorPosition::default(),
                        ChildOf(bar_node),
                    ));
                    track.observe(page);
                    if let Some(click) = click {
                        track.insert(click);
                    }
                    let background = child.parts.iter().find_map(|p| p.texture.as_deref());
                    if let Some((image, _)) = background.and_then(|p| pictures.sized(p)) {
                        commands.spawn((
                            Laid::over(rel(child_at), Vec2::ZERO),
                            Node::default(),
                            ImageNode::new(image).with_mode(NodeImageMode::Tiled {
                                tile_x: false,
                                tile_y: true,
                                stretch_value: 1.0,
                            }),
                            Tiling,
                            Pickable::IGNORE,
                            ChildOf(bar_node),
                        ));
                    }
                    let picture = child
                        .find("Grip")
                        .and_then(|g| g.view.as_ref())
                        .and_then(|v| {
                            v.children
                                .iter()
                                .find(|c| c.shown(&tgdata::widgets::RESTING))
                        });
                    if let Some((image, size)) = picture
                        .and_then(|p| p.texture.as_deref())
                        .and_then(|p| pictures.sized(p))
                    {
                        let slider = rel(child_at);
                        // As long as the slider says, whatever its picture's size:
                        // [interface](../../../../docs/spec/interface.toml#scroll-grip-size).
                        let height = (child.fields.number("grip_display_size"))
                            .map_or(size.y as f32, |length: f32| {
                                length.clamp(0.0, slider.height())
                            });
                        travel = [slider.top, slider.bottom - height];
                        let mut taken = commands.spawn((
                            Laid {
                                at: Some(Vec2::new(slider.left, slider.top)),
                                width: Some(slider.width()),
                                height: Some(height),
                                ..default()
                            },
                            Node::default(),
                            ImageNode::new(image).with_mode(NodeImageMode::Stretch),
                            Grip { area, from: None },
                            ChildOf(bar_node),
                        ));
                        taken.observe(grab).observe(drag);
                        if let Some(click) = click {
                            taken.insert(click);
                        }
                        grip = taken.id();
                    }
                }
                Some("PUSH_BUTTON") => {
                    let more = child.name != "LessButton";
                    let faces: Vec<_> = (child.view.iter().flat_map(|v| &v.children))
                        .filter_map(|f| Some((f.clone(), pictures.sized(f.texture.as_deref()?)?.0)))
                        .collect();
                    let mut arrow = commands.spawn((
                        Laid::over(rel(child_at), Vec2::ZERO),
                        Node::default(),
                        Arrow {
                            area,
                            content,
                            more,
                        },
                        Button,
                        Hovered::default(),
                        ChildOf(bar_node),
                    ));
                    arrow.observe(scroll_by);
                    if let Some(click) = pressed(child, crate::ui::Click::PUSH) {
                        arrow.insert(click);
                    }
                    let arrow = arrow.id();
                    for (element, image) in faces {
                        commands.spawn((
                            fill(),
                            ImageNode::new(image).with_mode(NodeImageMode::Stretch),
                            Look(vec![element]),
                            Pickable::IGNORE,
                            ChildOf(arrow),
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    commands.entity(area).insert(Scrolled {
        bar: bar_node,
        grip,
        travel,
    });
    content
}

/// The click a widget pressed as `click` is plays, if its layout doesn't
/// silence it: a button's own `set_sound`, and `click` as it is for what
/// the layout makes something else, such as a panel.
pub(crate) fn pressed(widget: &Widget, click: crate::ui::Click) -> Option<crate::ui::Click> {
    let button = (widget.kind.as_deref()).is_some_and(|kind| kind.ends_with("BUTTON"));
    match button {
        true => click.named(widget.fields.value("set_sound")),
        false => Some(click),
    }
}

/// A node filling its parent.
fn fill() -> Node {
    Node {
        position_type: PositionType::Absolute,
        width: percent(100),
        height: percent(100),
        ..default()
    }
}

/// Steps an arrow's box as the arrow is clicked with the left button:
/// [interface](../../../../docs/spec/interface.toml#scroll-arrows).
fn scroll_by(
    click: On<PointerClick>,
    arrows: Query<&Arrow>,
    scale: Res<LayoutScale>,
    mut areas: Query<(&mut ScrollPosition, &ComputedNode)>,
    holders: Query<&Children>,
    nodes: Query<(&ComputedNode, &UiGlobalTransform)>,
) {
    if click.button != PointerButton::Primary {
        return;
    }
    let Ok(arrow) = arrows.get(click.entity) else {
        return;
    };
    // Where each item starts and ends down the screen, as it's laid out.
    let span = |entity: Entity| {
        let (node, at) = nodes.get(entity).ok()?;
        let (middle, half) = (at.translation.y, node.size().y / 2.0);
        let inverse = node.inverse_scale_factor();
        Some([(middle - half) * inverse, (middle + half) * inverse])
    };
    let spans: Vec<[f32; 2]> = (holders.get(arrow.content).into_iter().flatten())
        .filter_map(|&item| span(item))
        .collect();
    let top = span(arrow.content).map_or(0.0, |[top, _]| top);
    let items = heights(top, &spans);
    if let Ok((mut at, node)) = areas.get_mut(arrow.area) {
        let inverse = node.inverse_scale_factor();
        let shown = node.size().y * inverse;
        // Layout keeps what's drawn within the content but not the position
        // asked for, which would otherwise run on past the end.
        let end = (node.content_size().y * inverse - shown).max(0.0);
        at.y = stepped(at.y, arrow.more, scale.0, shown, &items).clamp(0.0, end);
    }
}

/// How tall each of a box's items is, with the space between it and the
/// next, and for the first the space before it: the items stacked from
/// `top`, each given by where it starts and ends.
fn heights(top: f32, spans: &[[f32; 2]]) -> Vec<f32> {
    let starts = |i: usize| if i == 0 { top } else { spans[i][0] };
    (0..spans.len())
        .map(|i| match spans.get(i + 1) {
            Some(next) => next[0] - starts(i),
            None => spans[i][1] - starts(i),
        })
        .collect()
}

/// How far a box `shown` tall, scrolled `at` over items of these heights
/// stacked from its top, is scrolled once an arrow steps it on (`more`) or
/// back, a layout pixel being `unit`: to the top of the next item, or of
/// the one it's in or before, and by a unit where the item found is taller
/// than the box or is the last. It may be past the box's end.
fn stepped(at: f32, more: bool, unit: f32, shown: f32, items: &[f32]) -> f32 {
    let by = if more { unit } else { -unit };
    let point = at + by;
    // The item the point is in, one on the line between two being in the
    // upper.
    let mut top = 0.0;
    let mut found = None;
    for (i, &height) in items.iter().enumerate() {
        if point <= top + height || i + 1 == items.len() {
            found = Some((i, top, height));
            break;
        }
        top += height;
    }
    let to = match found {
        Some((i, top, height)) if height <= shown && i + 1 < items.len() => match more {
            true => top + height,
            false => top,
        },
        _ => point,
    };
    to.max(0.0)
}

/// Notes how far a grip's box is scrolled as a drag of it begins.
fn grab(
    mut start: On<PointerDragStart>,
    mut grips: Query<&mut Grip>,
    areas: Query<&ScrollPosition>,
) {
    start.propagate(false);
    if start.button != PointerButton::Primary {
        return;
    }
    if let Ok(mut grip) = grips.get_mut(start.entity)
        && let Ok(at) = areas.get(grip.area)
    {
        grip.from = Some(at.y);
    }
}

/// Ends each drag of a grip as Escape is pressed, its box staying where
/// it was dragged to.
pub(crate) fn let_go(keys: Res<ButtonInput<KeyCode>>, mut grips: Query<&mut Grip>) {
    if keys.just_pressed(KeyCode::Escape) {
        for mut grip in &mut grips {
            if grip.from.is_some() {
                grip.from = None;
            }
        }
    }
}

/// Scrolls a dragged grip's box, so the grip keeps under the pointer along
/// its travel.
fn drag(
    mut drag: On<PointerDrag>,
    grips: Query<&Grip>,
    scale: Res<LayoutScale>,
    ui: Res<UiScale>,
    mut areas: Query<(&Scrolled, &mut ScrollPosition, &ComputedNode, Has<Rows>)>,
) {
    drag.propagate(false);
    if drag.button != PointerButton::Primary || ui.0 <= 0.0 {
        return;
    }
    let Ok((grip, Some(from))) = grips.get(drag.entity).map(|g| (g, g.from)) else {
        return;
    };
    if let Ok((scrolled, mut at, node, rows)) = areas.get_mut(grip.area) {
        let end = (node.content_size().y - node.size().y).max(0.0) * node.inverse_scale_factor();
        let [top, bottom] = scrolled.travel;
        let travel = (bottom - top) * scale.0;
        let to = dragged(from, drag.distance.y / ui.0, travel, end);
        // A list box's grip goes from row to row.
        let row = ROW * scale.0;
        at.y = match rows && row > 0.0 {
            true => (to / row).round() * row,
            false => to,
        };
    }
}

/// Scrolls a box a page as its scroll bar's track is pressed, towards the
/// side of the grip the pointer is on:
/// [interface](../../../../docs/spec/interface.toml#scroll-track-press).
fn page(
    mut press: On<PointerPress>,
    tracks: Query<(&Track, &RelativeCursorPosition)>,
    scale: Res<LayoutScale>,
    mut areas: Query<(&Scrolled, &mut ScrollPosition, &ComputedNode, Option<&Rows>)>,
) {
    press.propagate(false);
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok((track, pointer)) = tracks.get(press.entity) else {
        return;
    };
    let Some(along) = pointer.normalized.map(|at| at.y + 0.5) else {
        return;
    };
    if let Ok((scrolled, mut at, node, rows)) = areas.get_mut(track.area) {
        let inverse = node.inverse_scale_factor();
        // A list box's page is the rows it shows.
        let page = rows.map_or(node.size().y * inverse, |rows| {
            rows.shown as f32 * ROW * scale.0
        });
        let end = (node.content_size().y - node.size().y).max(0.0) * inverse;
        let [top, bottom] = scrolled.travel;
        let grip = (1.0 - (bottom - top) / track.length).clamp(0.0, 1.0);
        at.y = paged(at.y, page, end, along, grip);
    }
}

/// How far a box scrolled `at` of the `end` it can scroll to is scrolled
/// once its track is pressed `along` it, from 0 at its start to 1, the
/// grip taking up `grip` of its length: a `page` back from a press before
/// the grip, a page on from one after.
fn paged(at: f32, page: f32, end: f32, along: f32, grip: f32) -> f32 {
    let share = if end > 0.0 { at / end } else { 0.0 };
    let start = share.clamp(0.0, 1.0) * (1.0 - grip);
    let by = match along {
        along if along < start => -page,
        along if along > start + grip => page,
        _ => 0.0,
    };
    (at + by).clamp(0.0, end)
}

/// How far a box that can scroll to `end` is scrolled once its grip, the
/// box scrolled `from` as it was taken, has been dragged `by` along a
/// `travel`.
fn dragged(from: f32, by: f32, travel: f32, end: f32) -> f32 {
    if travel <= 0.0 {
        return from.clamp(0.0, end);
    }
    (from + by / travel * end).clamp(0.0, end)
}

/// A button placed `within` its parent's bounds, drawn from its layout in
/// the states it's held in, and [`called`](crate::ui::called) `id`.
pub(crate) fn button<'a>(
    commands: &'a mut Commands,
    stage: Entity,
    (widget, within): (&Widget, Rect),
    id: &str,
    disabled: bool,
    kit: &mut Kit,
) -> EntityCommands<'a> {
    saying(commands, stage, (widget, within), id, disabled, None, kit)
}

/// A [`button`] saying `said` where it's given, in place of its layout's
/// words, as for a button whose words the game fills in.
pub(crate) fn saying<'a>(
    commands: &'a mut Commands,
    stage: Entity,
    (widget, within): (&Widget, Rect),
    id: &str,
    disabled: bool,
    said: Option<&str>,
    kit: &mut Kit,
) -> EntityCommands<'a> {
    let at = widget.bounds(within);
    let origin = Vec2::new(at.left, at.top);
    // Each picture fills the button, but a strip, which is as tall as its
    // ends.
    let pictured: Vec<_> = (widget.view.iter().flat_map(|v| &v.children))
        .filter_map(|f| match f.kind.as_deref() {
            Some("DECAL_TILED_DIRECTIONAL") => {
                let (image, placed) = stripped(f.bounds.place(at), f, kit.pictures)?;
                Some((f.clone(), image, Some(Laid::over(placed, origin))))
            }
            _ => Some((
                f.clone(),
                kit.pictures.sized(f.texture.as_deref()?)?.0,
                None,
            )),
        })
        .collect();
    let client = widget.child("Client");
    // Its words are its client's view's, or else its client's label's.
    let worded = |part: &ViewElement| said.is_some() || part.text.is_some();
    let words = client.and_then(|c| {
        let client_at = c.bounds(at);
        match c.view.as_ref().filter(|v| v.text.is_some()) {
            Some(view) => Some((client_at, view.clone())),
            None => {
                let label = c.label_part().filter(|l| worded(l))?;
                Some((label.bounds.place(client_at), label.clone()))
            }
        }
    });
    // Or else a label among its own view's parts, as a toggle's are.
    let words = words.or_else(|| {
        let parts = widget.view.iter().flat_map(|v| &v.children);
        let label = (parts.filter(|p| p.kind.as_deref() == Some("LABEL"))).find(|p| worded(p))?;
        Some((label.bounds.place(at), label.clone()))
    });
    let id = commands
        .spawn((
            Laid::over(at, Vec2::ZERO),
            Node::default(),
            Button,
            Hovered::default(),
            crate::ui::called(id),
            crate::ui::Blocks,
            RelativeCursorPosition::default(),
            ChildOf(stage),
        ))
        .id();
    if let Some(click) = pressed(widget, crate::ui::Click::PUSH) {
        commands.entity(id).insert(click);
    }
    if disabled {
        commands.entity(id).insert(InteractionDisabled);
    }
    for (element, image, placed) in pictured {
        let mut picture = commands.spawn((
            ImageNode::new(image).with_mode(NodeImageMode::Stretch),
            Look(vec![element]),
            Visibility::Hidden,
            Pickable::IGNORE,
            ChildOf(id),
        ));
        match placed {
            Some(placed) => picture.insert((placed, Node::default())),
            None => picture.insert(fill()),
        };
    }
    if let Some((client_at, part)) = words {
        let font = kit.font(&part);
        let colour = Color::srgb_from_array(part.colour);
        let disabled = (part.children.iter())
            .find(|o| o.when.iter().any(|w| w == "DISABLED"))
            .map_or(colour, |o| Color::srgb_from_array(o.colour));
        let text = match said {
            Some(said) => said.to_string(),
            None => (kit.strings).localized(part.text.as_deref().unwrap_or_default()),
        };
        let holder = commands
            .spawn((
                Laid::over(client_at, Vec2::new(at.left, at.top)),
                Node {
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                Pickable::IGNORE,
                ChildOf(id),
            ))
            .id();
        commands.spawn((
            kit.letters.text(&font, &text, colour),
            TextLayout::new(Justify::Center, LineBreak::NoWrap),
            Words { colour, disabled },
            ChildOf(holder),
        ));
    }
    commands.entity(id)
}

/// Keeps [`Laid`] nodes and [`Tiling`] pictures to the [`LayoutScale`].
pub(crate) fn lay(
    scale: Res<LayoutScale>,
    mut nodes: Query<(&Laid, &mut Node)>,
    mut tiled: Query<&mut ImageNode, With<Tiling>>,
) {
    let s = scale.0;
    for (laid, mut node) in &mut nodes {
        let mut placed = node.clone();
        if let Some(at) = laid.at {
            placed.position_type = PositionType::Absolute;
            placed.left = px(at.x * s);
            placed.top = px(at.y * s);
        }
        if let Some(width) = laid.width {
            placed.width = px(width * s);
        }
        if let Some(height) = laid.height {
            placed.height = px(height * s);
        }
        if let Some(height) = laid.min_height {
            placed.min_height = px(height * s);
        }
        placed.margin.left = px(laid.margin.x * s);
        placed.margin.top = px(laid.margin.y * s);
        node.set_if_neq(placed);
    }
    for mut image in &mut tiled {
        if let NodeImageMode::Tiled {
            tile_x,
            tile_y,
            stretch_value,
        } = image.image_mode
            && stretch_value != scale.1
        {
            image.image_mode = NodeImageMode::Tiled {
                tile_x,
                tile_y,
                stretch_value: scale.1,
            };
        }
    }
}

/// Draws each button, and each scroll bar's arrows, in the states it's in.
pub(crate) fn show_buttons(
    buttons: Query<(
        &Hovered,
        Has<bevy::ui::Pressed>,
        Has<InteractionDisabled>,
        &Children,
    )>,
    mut faces: Query<(&Look, &mut Visibility)>,
    mut words: Query<(&Words, &mut TextColor)>,
    holders: Query<&Children>,
) {
    for (hovered, pressed, disabled, children) in &buttons {
        let usable = !disabled;
        let holding = [
            if usable { "ENABLED" } else { "DISABLED" },
            if hovered.get() && usable {
                "FOCUSED"
            } else {
                "UNFOCUSED"
            },
            if pressed && usable {
                "PRESSED"
            } else {
                "UNPRESSED"
            },
            "UNSELECTED",
            "UNTARGETED",
            "CLOSED",
        ];
        for &child in children {
            if let Ok((face, mut shown)) = faces.get_mut(child) {
                let all = face.0.iter().all(|e| e.shown(&holding));
                shown.set_if_neq(crate::ui::visible(all));
            }
            for &text in holders.get(child).into_iter().flatten() {
                if let Ok((look, mut colour)) = words.get_mut(text) {
                    let wanted = if usable { look.colour } else { look.disabled };
                    colour.set_if_neq(TextColor(wanted));
                }
            }
        }
    }
}

/// Keeps each list box scrolled to a whole row, and no further than its
/// last rows fill it:
/// [interface](../../../../docs/spec/interface.toml#scroll-position).
pub(crate) fn whole_rows(
    scale: Res<LayoutScale>,
    mut lists: Query<(&mut Rows, &mut ScrollPosition, &ComputedNode)>,
    holders: Query<&Children>,
) {
    let row = ROW * scale.0;
    if row <= 0.0 {
        return;
    }
    for (mut rows, mut at, node) in &mut lists {
        let count = holders.get(rows.content).map_or(0, |c| c.len());
        // No further than layout draws it either, where the box is taller
        // than the rows it says it shows.
        let end = (node.content_size().y - node.size().y).max(0.0) * node.inverse_scale_factor();
        let most = (count.saturating_sub(rows.shown) as f32).min((end / row).ceil());
        // A new scale moves the rows, not the list.
        let moved = match rows.row == row {
            true => at.y - rows.first * row,
            false => 0.0,
        };
        let (first, carry) = rowed(rows.first, rows.carry + moved, row, most);
        if (rows.first, rows.carry, rows.row) != (first, carry, row) {
            (rows.first, rows.carry, rows.row) = (first, carry, row);
        }
        if at.y != first * row {
            at.y = first * row;
        }
    }
}

/// The first row a list box shows, and what's left over, once it's been
/// asked to scroll `asked` on from showing `first`, its rows `row` tall:
/// to the nearest row, and no further than `most`. Something's left over
/// only while it hasn't moved, so that what layout rounds off each row
/// doesn't add up.
fn rowed(first: f32, asked: f32, row: f32, most: f32) -> (f32, f32) {
    let steps = (asked / row).round();
    let to = (first + steps).clamp(0.0, most);
    match steps == 0.0 {
        true => (to, asked),
        false => (to, 0.0),
    }
}

/// Shows each box's scroll bar while what's in it is taller than the box,
/// its grip as far down the bar as the box is scrolled.
pub(crate) fn show_bars(
    scale: Res<LayoutScale>,
    areas: Query<(&Scrolled, &ComputedNode, &ScrollPosition)>,
    mut visibility: Query<&mut Visibility>,
    mut laid: Query<&mut Laid>,
) {
    for (scrolled, node, at) in &areas {
        let inverse = node.inverse_scale_factor();
        let shown_height = node.size().y * inverse;
        let content = node.content_size().y * inverse;
        let over = content - shown_height;
        if let Ok(mut bar) = visibility.get_mut(scrolled.bar) {
            bar.set_if_neq(crate::ui::visible(over > 0.5));
        }
        if let Ok(mut grip) = laid.get_mut(scrolled.grip) {
            let share = if over > 0.0 {
                (at.y / over).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let [top, bottom] = scrolled.travel;
            let y = top + (bottom - top) * share;
            let current = grip.at.map(|a| a.y);
            if current != Some(y) && scale.0 > 0.0 {
                let x = grip.at.map_or(0.0, |a| a.x);
                grip.at = Some(Vec2::new(x, y));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grip_dragged_its_whole_travel_scrolls_its_box_to_the_end() {
        assert_eq!(dragged(0.0, 50.0, 100.0, 300.0), 150.0);
        assert_eq!(dragged(0.0, 100.0, 100.0, 300.0), 300.0);
        assert_eq!(dragged(150.0, -25.0, 100.0, 300.0), 75.0);
    }

    #[test]
    fn a_grip_dragged_past_its_travel_stops_at_either_end() {
        assert_eq!(dragged(200.0, 500.0, 100.0, 300.0), 300.0);
        assert_eq!(dragged(200.0, -500.0, 100.0, 300.0), 0.0);
        assert_eq!(dragged(200.0, 10.0, 0.0, 300.0), 200.0);
    }

    #[test]
    fn an_arrow_steps_a_box_by_its_items() {
        // interface#scroll-arrows's examples.
        let items = [40.0, 20.0, 60.0, 20.0];
        assert_eq!(stepped(0.0, true, 1.0, 80.0, &items), 40.0);
        assert_eq!(stepped(50.0, false, 1.0, 80.0, &items), 40.0);
        assert_eq!(stepped(40.0, false, 1.0, 80.0, &items), 0.0);
        // Held to either end.
        assert_eq!(stepped(0.0, false, 1.0, 80.0, &items), 0.0);
        assert_eq!(stepped(40.0, true, 1.0, 80.0, &items), 60.0);
        // A layout pixel being two of the interface's.
        assert_eq!(stepped(80.0, false, 2.0, 80.0, &[80.0, 40.0, 120.0]), 0.0);
    }

    #[test]
    fn an_item_is_as_tall_as_to_the_next_ones_start() {
        // A space of 5 before the first, and 2 between each.
        let spans = [[15.0, 35.0], [37.0, 57.0], [59.0, 99.0]];
        assert_eq!(heights(10.0, &spans), [27.0, 22.0, 40.0]);
        assert_eq!(heights(10.0, &[]), [0.0; 0]);
    }

    #[test]
    fn an_arrow_steps_a_unit_through_a_tall_or_last_item() {
        // interface#scroll-arrows-tall-item's example.
        assert_eq!(stepped(50.0, true, 1.0, 100.0, &[300.0]), 51.0);
        assert_eq!(stepped(50.0, false, 1.0, 100.0, &[300.0]), 49.0);
        assert_eq!(stepped(50.0, true, 2.0, 100.0, &[300.0]), 52.0);
        // The last of several.
        assert_eq!(stepped(45.0, true, 1.0, 30.0, &[40.0, 20.0]), 46.0);
    }

    #[test]
    fn clicking_an_arrow_steps_its_box_with_the_left_button_only() {
        use bevy::camera::NormalizedRenderTarget;
        use bevy::picking::backend::HitData;
        use bevy::picking::events::Pointer;
        use bevy::picking::pointer::{Location, PointerId};

        let mut world = World::new();
        world.insert_resource(LayoutScale(1.0, 1.0));
        let sized = |height: f32| ComputedNode {
            size: Vec2::new(100.0, height),
            inverse_scale_factor: 1.0,
            ..default()
        };
        let middle = |y: f32| UiGlobalTransform::from_xy(50.0, y);
        let node = ComputedNode {
            content_size: Vec2::new(100.0, 140.0),
            ..sized(80.0)
        };
        let area = world.spawn((ScrollPosition::default(), node)).id();
        let content = (world.spawn((sized(140.0), middle(70.0), ChildOf(area)))).id();
        for (height, at) in [(40.0, 20.0), (20.0, 50.0), (60.0, 90.0), (20.0, 130.0)] {
            world.spawn((sized(height), middle(at), ChildOf(content)));
        }
        let mut arrow = |more| {
            let arrow = Arrow {
                area,
                content,
                more,
            };
            world.spawn(arrow).observe(scroll_by).id()
        };
        let (less, more) = (arrow(false), arrow(true));
        let click = |world: &mut World, entity, button| {
            let target = NormalizedRenderTarget::None {
                width: 0,
                height: 0,
            };
            let position = Vec2::ZERO;
            world.trigger(PointerClick {
                entity,
                pointer: Pointer::new(PointerId::Mouse, Location { target, position }),
                button,
                hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
                duration: default(),
                count: 1,
            });
            world.flush();
            world.get::<ScrollPosition>(area).unwrap().y
        };
        assert_eq!(click(&mut world, more, PointerButton::Secondary), 0.0);
        assert_eq!(click(&mut world, more, PointerButton::Primary), 40.0);
        assert_eq!(click(&mut world, more, PointerButton::Primary), 60.0);
        // Held to the end.
        assert_eq!(click(&mut world, more, PointerButton::Primary), 60.0);
        assert_eq!(click(&mut world, less, PointerButton::Primary), 40.0);
    }

    #[test]
    fn a_button_plays_its_layouts_sound_and_a_panel_its_kinds() {
        use crate::ui::Click;
        use tgdata::widgets::Fields;

        let widget = |kind: &str, sound: &str| Widget {
            name: "Button".into(),
            kind: Some(kind.into()),
            visible: true,
            view: None,
            parts: Vec::new(),
            children: Vec::new(),
            videos: Vec::new(),
            fields: Fields(vec![("set_sound".into(), sound.into())]),
        };
        let sounds = |w: &Widget, click| pressed(w, click).is_some();
        assert!(sounds(&widget("PUSH_BUTTON", "push_button"), Click::PUSH));
        assert!(!sounds(&widget("PUSH_BUTTON", "NULL"), Click::PUSH));
        assert!(!sounds(&widget("TOGGLE_BUTTON", "null"), Click::COMMAND));
        // A panel's template sets silence, but it's pressed as a button.
        assert!(sounds(&widget("PANEL", "NULL"), Click::PUSH));
    }

    #[test]
    fn a_list_box_scrolls_to_whole_rows() {
        assert_eq!(rowed(0.0, 0.0, 20.0, 13.0), (0.0, 0.0));
        // To the nearest row.
        assert_eq!(rowed(2.0, 60.0, 20.0, 13.0), (5.0, 0.0));
        assert_eq!(rowed(2.0, -31.0, 20.0, 13.0), (0.0, 0.0));
        // No further than its last rows fill it, or its first.
        assert_eq!(rowed(10.0, 340.0, 20.0, 13.0), (13.0, 0.0));
        assert_eq!(rowed(1.0, -45.0, 20.0, 13.0), (0.0, 0.0));
        assert_eq!(rowed(0.0, 40.0, 20.0, 0.0), (0.0, 0.0));
    }

    #[test]
    fn a_list_box_keeps_what_falls_short_of_a_row() {
        // A wheel turning a little at a time.
        let (first, carry) = rowed(3.0, 6.0, 20.0, 13.0);
        assert_eq!((first, carry), (3.0, 6.0));
        let (first, carry) = rowed(first, carry + 6.0, 20.0, 13.0);
        assert_eq!((first, carry), (4.0, 0.0));
        assert_eq!(rowed(first, carry + 6.0, 20.0, 13.0), (4.0, 6.0));
    }

    #[test]
    fn a_list_box_settles_on_rows_as_it_is_scrolled() {
        let mut world = World::new();
        world.insert_resource(LayoutScale(1.0, 1.0));
        let settle = world.register_system(whole_rows);
        // Thirty rows in a box that says it shows fifteen but fits 17.
        let node = ComputedNode {
            size: Vec2::new(100.0, 340.0),
            content_size: Vec2::new(100.0, 600.0),
            inverse_scale_factor: 1.0,
            ..default()
        };
        let content = world.spawn_empty().id();
        for _ in 0..30 {
            world.spawn(ChildOf(content));
        }
        let rows = Rows {
            shown: 15,
            content,
            first: 0.0,
            carry: 0.0,
            row: 0.0,
        };
        let list = world.spawn((rows, ScrollPosition::default(), node)).id();
        let mut scroll = |by: f32| {
            world.get_mut::<ScrollPosition>(list).unwrap().y += by;
            world.run_system(settle).unwrap();
            world.get::<ScrollPosition>(list).unwrap().y
        };
        // The first run meets the rows' height, and only settles.
        assert_eq!(scroll(0.0), 0.0);
        assert_eq!(scroll(8.0), 0.0);
        assert_eq!(scroll(8.0), 20.0);
        assert_eq!(scroll(47.0), 60.0);
        // As far as layout draws, short of the fifteen rows it'd leave.
        assert_eq!(scroll(1000.0), 260.0);
    }

    #[test]
    fn a_press_on_the_track_scrolls_a_page_towards_the_pointer() {
        // interface#scroll-track-press's examples, the grip a tenth of
        // the track.
        assert_eq!(paged(100.0, 180.0, 400.0, 0.9, 0.1), 280.0);
        assert_eq!(paged(280.0, 180.0, 400.0, 0.9, 0.1), 400.0);
        assert_eq!(paged(100.0, 180.0, 400.0, 0.1, 0.1), 0.0);
        // On the grip itself, nothing.
        assert_eq!(paged(200.0, 180.0, 400.0, 0.5, 0.1), 200.0);
    }

    #[test]
    fn pressing_a_track_pages_its_box_with_the_left_button_only() {
        use bevy::camera::NormalizedRenderTarget;
        use bevy::picking::backend::HitData;
        use bevy::picking::events::Pointer;
        use bevy::picking::pointer::{Location, PointerId};

        let mut world = World::new();
        world.insert_resource(LayoutScale(1.0, 1.0));
        // A box 100 tall holding 400, its grip 10 of the track's 60.
        let node = ComputedNode {
            size: Vec2::new(100.0, 100.0),
            content_size: Vec2::new(100.0, 400.0),
            inverse_scale_factor: 1.0,
            ..default()
        };
        let area = world.spawn((ScrollPosition::default(), node)).id();
        world.entity_mut(area).insert(Scrolled {
            bar: Entity::PLACEHOLDER,
            grip: Entity::PLACEHOLDER,
            travel: [0.0, 50.0],
        });
        let pointer = RelativeCursorPosition {
            cursor_over: true,
            normalized: Some(Vec2::new(0.0, 0.4)),
        };
        let length = 60.0;
        let track = world
            .spawn((Track { area, length }, pointer))
            .observe(page)
            .id();
        let press = |world: &mut World, button| {
            let target = NormalizedRenderTarget::None {
                width: 0,
                height: 0,
            };
            let position = Vec2::ZERO;
            world.trigger(PointerPress {
                entity: track,
                pointer: Pointer::new(PointerId::Mouse, Location { target, position }),
                button,
                hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
                count: 1,
            });
            world.flush();
            world.get::<ScrollPosition>(area).unwrap().y
        };
        assert_eq!(press(&mut world, PointerButton::Secondary), 0.0);
        assert_eq!(press(&mut world, PointerButton::Primary), 100.0);
        assert_eq!(press(&mut world, PointerButton::Primary), 200.0);
        // The grip has reached the pointer, and stays under it.
        assert_eq!(press(&mut world, PointerButton::Primary), 300.0);
        assert_eq!(press(&mut world, PointerButton::Primary), 300.0);
    }

    #[test]
    fn dragging_a_grip_scrolls_its_box_from_where_it_was_taken() {
        use bevy::camera::NormalizedRenderTarget;
        use bevy::picking::backend::HitData;
        use bevy::picking::events::Pointer;
        use bevy::picking::pointer::{Location, PointerId};

        let mut world = World::new();
        world.insert_resource(LayoutScale(2.0, 2.0));
        world.insert_resource(UiScale(1.0));
        // A box 100 tall holding 400, its grip travelling 50 layout pixels.
        let node = ComputedNode {
            size: Vec2::new(100.0, 100.0),
            content_size: Vec2::new(100.0, 400.0),
            inverse_scale_factor: 1.0,
            ..default()
        };
        let area = world
            .spawn((ScrollPosition(Vec2::new(0.0, 60.0)), node))
            .id();
        let grip = world
            .spawn(Grip { area, from: None })
            .observe(grab)
            .observe(drag)
            .id();
        world.entity_mut(area).insert(Scrolled {
            bar: Entity::PLACEHOLDER,
            grip,
            travel: [10.0, 60.0],
        });
        let pointer = || {
            let target = NormalizedRenderTarget::None {
                width: 0,
                height: 0,
            };
            let position = Vec2::ZERO;
            Pointer::new(PointerId::Mouse, Location { target, position })
        };
        let hit = || HitData::new(Entity::PLACEHOLDER, 0.0, None, None);
        let drag_by = |world: &mut World, button, y: f32| {
            world.trigger(PointerDrag {
                entity: grip,
                pointer: pointer(),
                button,
                distance: Vec2::new(0.0, y),
                delta: Vec2::ZERO,
            });
            world.flush();
            world.get::<ScrollPosition>(area).unwrap().y
        };
        world.trigger(PointerDragStart {
            entity: grip,
            pointer: pointer(),
            button: PointerButton::Primary,
            hit: hit(),
        });
        world.flush();
        // Half the grip's 100 pixels of travel is half the box's 300.
        assert_eq!(drag_by(&mut world, PointerButton::Primary, 50.0), 210.0);
        assert_eq!(drag_by(&mut world, PointerButton::Primary, -20.0), 0.0);
        assert_eq!(drag_by(&mut world, PointerButton::Primary, 500.0), 300.0);
        assert_eq!(drag_by(&mut world, PointerButton::Secondary, 0.0), 300.0);
        // Escape ends the drag where it is.
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::Escape);
        world.insert_resource(keys);
        world.run_system_cached(let_go).unwrap();
        assert_eq!(drag_by(&mut world, PointerButton::Primary, 0.0), 300.0);
    }
}
