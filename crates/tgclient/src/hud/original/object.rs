//! The original's object display: what's selected, drawn from the layout
//! of the display for its kind (`SimpleActorDisplay`, `CompanyDisplay` or
//! `GroupDisplay`, within `ObjectDisplay`) as
//! [`Showing`](crate::object_display::Showing) says. Its parts carry the
//! same markers as ours, such as [`Fill`] and [`Says`], so the systems
//! that keep ours up to date keep these too; only the drawing is its own.

use std::collections::HashMap;

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::text::Font as Face;
use bevy::ui_widgets::Button;
use tgdata::Id;
use tgdata::widgets::{RESTING, Rect, ViewElement, Widget};
use tgsim::{Relation, Target};

use super::lettering::{Letters, Measured, PLAIN, Sliced};
use super::{Pictures, moved, placed_in};
use crate::object_display::{
    self as shown, Armed, Defends, Fill, Looks, Marker, Mode, Parts as _, Pick, Place, Queued,
    Says, Shield, Showing, Shows, ShowsFrom, Status, Strikes, UnitPicture, WhileSeen,
};
use crate::ui::{self, Hint, Shade};
use crate::{Local, Sim};

/// The displays, one for each kind of thing shown.
const SIMPLE: &str = "SimpleActorDisplay";
const COMPANY: &str = "CompanyDisplay";
const GROUP: &str = "GroupDisplay";

/// The formation buttons' panel, the button it repeats, and the part of
/// that the formation's picture is drawn in.
const FORMATIONS: &str = "FormationButtons";
const FORMATION_BUTTON: &str = "FormationButton";
const FORMATION_DECAL: &str = "FormationButtonDecal";

/// The layouts the display is drawn from, with their pictures.
#[derive(Resource)]
pub struct Layout {
    /// Where the display is on the layouts' screen.
    at: Rect,
    displays: HashMap<&'static str, Widget>,
    images: HashMap<String, Handle<Image>>,
    /// Each strip of an image repeated between two ends, by its ends' and
    /// middle's paths, made into one image to slice, with how wide each
    /// end is.
    strips: HashMap<(String, String), (Handle<Image>, f32)>,
}

impl Layout {
    /// Reads the displays within `display`, which is `at` on the screen,
    /// and the pictures and fonts they're drawn with.
    pub(super) fn read(
        display: &Widget,
        at: Rect,
        pictures: &mut Pictures,
        (letters, faces): (&mut Letters, &mut Assets<Face>),
    ) -> Self {
        let mut layout = Layout {
            at,
            displays: HashMap::new(),
            images: HashMap::new(),
            strips: HashMap::new(),
        };
        for name in [SIMPLE, COMPANY, GROUP] {
            let Some(widget) = display.child(name) else {
                continue;
            };
            layout.load(widget, pictures, letters, faces);
            layout.displays.insert(name, widget.clone());
        }
        layout
    }

    fn load(
        &mut self,
        widget: &Widget,
        pictures: &mut Pictures,
        letters: &mut Letters,
        faces: &mut Assets<Face>,
    ) {
        let elements = widget.view.iter().chain(&widget.parts);
        for element in elements {
            self.element(element, pictures, letters, faces);
        }
        for child in &widget.children {
            self.load(child, pictures, letters, faces);
        }
    }

    fn element(
        &mut self,
        element: &ViewElement,
        pictures: &mut Pictures,
        letters: &mut Letters,
        faces: &mut Assets<Face>,
    ) {
        if let Some(path) = &element.texture
            && let Some(image) = pictures.get(path)
        {
            self.images.insert(path.clone(), image);
        }
        if let Some(ends) = strip(element) {
            let key = (ends.0.clone(), ends.1.clone());
            if !self.strips.contains_key(&key)
                && let Some(made) = joined(pictures, &ends.0, &ends.1)
            {
                self.strips.insert(key, made);
            }
        }
        if element.kind.as_deref() == Some("LABEL") {
            let font = element.font.as_deref().unwrap_or(PLAIN);
            letters.read(pictures.game, faces, font);
        }
        for child in &element.children {
            self.element(child, pictures, letters, faces);
        }
    }
}

/// The ends' and middle's images of a strip repeated between two ends, if
/// `element` is one.
fn strip(element: &ViewElement) -> Option<(String, String)> {
    let directional = element.kind.as_deref() == Some("DECAL_TILED_DIRECTIONAL");
    let across = (element.fields.value("direction")).is_none_or(|d| d.starts_with("horizont"));
    (directional && across).then_some((
        element.fields.image("ends_texture")?,
        element.fields.image("center_texture")?,
    ))
}

/// The image of a strip, for slicing into three: the left half of the
/// ends' image, the middle's, then the right half of the ends'. Also how
/// wide each end is.
fn joined(pictures: &mut Pictures, ends: &str, middle: &str) -> Option<(Handle<Image>, f32)> {
    let (ends, middle) = (pictures.rgba(ends)?, pictures.rgba(middle)?);
    let (half, height) = (ends.0.x / 2, ends.0.y);
    if half == 0 || height == 0 {
        return None;
    }
    let width = 2 * half + middle.0.x;
    let mut out = vec![0u8; (width * height * 4) as usize];
    // Copies columns `from..from + w` of `image` to those from `to`.
    let mut copy = |(size, data): &(UVec2, Vec<u8>), from: u32, w: u32, to: u32| {
        for y in 0..height {
            for x in 0..w {
                let (sx, sy) = ((from + x).min(size.x - 1), y.min(size.y - 1));
                let src = ((sy * size.x + sx) * 4) as usize;
                let dst = ((y * width + to + x) * 4) as usize;
                if let Some(px) = data.get(src..src + 4) {
                    out[dst..dst + 4].copy_from_slice(px);
                }
            }
        }
    };
    copy(&ends, 0, half, 0);
    copy(&middle, 0, middle.0.x, half);
    copy(&ends, ends.0.x - half, half, half + middle.0.x);
    let image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        out,
        TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    );
    Some((pictures.images.add(image), half as f32))
}

/// What the display's parts are drawn in, over the whole layouts' screen.
#[derive(Component)]
pub struct Holder;

/// The layer the icons of the properties the shown thing holds are drawn
/// in, which change without the rest of the display being laid out again.
#[derive(Component)]
pub struct PropertyLayer;

impl Holder {
    pub(super) fn bundle() -> impl Bundle {
        (
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            Holder,
            Pickable::IGNORE,
        )
    }
}

/// A status bar, filled as its [`Fill`] says, in the colour its layout
/// gives for how full it is: `start` empty, `mid` at `mid_at` and `end`
/// full, blended between them.
#[derive(Component, Clone, Copy)]
pub struct Shaded {
    start: [f32; 3],
    mid: [f32; 3],
    end: [f32; 3],
    mid_at: f32,
    across: bool,
}

impl Shaded {
    pub(super) fn of(element: &ViewElement) -> Self {
        let number = |key| element.fields.number::<f32>(key);
        Shaded {
            start: element.fields.colour("start_color").unwrap_or([1.0; 3]),
            mid: element.fields.colour("mid_color").unwrap_or([0.5; 3]),
            end: element.fields.colour("end_color").unwrap_or([0.0; 3]),
            mid_at: number("mid_percentage").unwrap_or(0.5),
            across: element
                .fields
                .value("horizontal")
                .is_none_or(|h| !h.eq_ignore_ascii_case("false")),
        }
    }

    pub(super) fn colour(&self, share: f32) -> Color {
        let blend = |a: [f32; 3], b: [f32; 3], t: f32| {
            let t = t.clamp(0.0, 1.0);
            Color::srgb(
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
            )
        };
        match share < self.mid_at {
            true => blend(self.start, self.mid, share / self.mid_at),
            false if self.mid_at >= 1.0 => blend(self.mid, self.end, 1.0),
            false => blend(
                self.mid,
                self.end,
                (share - self.mid_at) / (1.0 - self.mid_at),
            ),
        }
    }
}

/// The part of a [`Shaded`] bar that's filled.
#[derive(Component)]
pub struct Filled;

/// The economy line: what its [`Status`]'s thing counts for in its side's
/// economy, each resource's glyph and figure, as last drawn.
#[derive(Component)]
pub struct Economy {
    of: Status,
    font: String,
    shown: Vec<(Id, String)>,
}

/// Where each part drawn of a widget was put, by its path from the
/// widget, e.g. `StatusBar` or `Portrait/Model`; the widget's own node is
/// at the empty path.
type Parts = HashMap<Id, (Entity, Rect)>;

/// Draws widgets as their layouts have them, within `frame`: the
/// rectangle of the layouts' screen that the node they're drawn in covers.
#[derive(Clone, Copy)]
struct Painter<'a> {
    layout: &'a Layout,
    letters: &'a Letters,
    frame: Rect,
}

impl Painter<'_> {
    /// The node covering `at`, a rectangle of the layouts' screen, within
    /// the [`frame`](Painter::frame).
    fn place(&self, at: Rect) -> Node {
        placed_in(at, self.frame)
    }

    /// Draws `widget`, `within` its parent's bounds, and all within it but
    /// the widgets at the paths in `skip`.
    fn paint(
        &self,
        s: &mut ChildSpawnerCommands,
        widget: &Widget,
        within: Rect,
        skip: &[&str],
    ) -> Parts {
        let mut parts = Parts::new();
        self.widget(s, widget, within, "", skip, &mut parts);
        parts
    }

    fn widget(
        &self,
        s: &mut ChildSpawnerCommands,
        widget: &Widget,
        within: Rect,
        path: &str,
        skip: &[&str],
        parts: &mut Parts,
    ) {
        if !widget.visible || skip.iter().any(|s| s.eq_ignore_ascii_case(path)) {
            return;
        }
        let at = widget.bounds(within);
        let own = s.spawn((self.place(at), Pickable::IGNORE)).id();
        parts.insert(Id::from(path), (own, at));
        let join = |name: &str| match path {
            "" => name.to_string(),
            _ => format!("{path}/{name}"),
        };
        if let Some(view) = &widget.view {
            self.element(s, view, within, &join(view.name.as_str()), parts);
        }
        for part in &widget.parts {
            self.element(s, part, at, &join(part.name.as_str()), parts);
        }
        for child in &widget.children {
            self.widget(s, child, at, &join(child.name.as_str()), skip, parts);
        }
    }

    fn element(
        &self,
        s: &mut ChildSpawnerCommands,
        element: &ViewElement,
        within: Rect,
        path: &str,
        parts: &mut Parts,
    ) {
        if !element.shown(&RESTING) {
            return;
        }
        let at = element.bounds.place(within);
        let node = self.place(at);
        let entity = match element.kind.as_deref() {
            Some("LABEL") => {
                let font = element.font.as_deref().unwrap_or(PLAIN);
                let (justify, side) = match element.justify.as_deref().map(str::to_ascii_lowercase)
                {
                    Some(j) if j == "right" => (Justify::Right, JustifyContent::FlexEnd),
                    Some(j) if j == "center" => (Justify::Center, JustifyContent::Center),
                    _ => (Justify::Left, JustifyContent::FlexStart),
                };
                let wraps = element
                    .fields
                    .value("multiline")
                    .is_some_and(|m| m.eq_ignore_ascii_case("true"));
                let lines = match wraps {
                    true => LineBreak::WordBoundary,
                    false => LineBreak::NoWrap,
                };
                let text = self
                    .letters
                    .text(font, "", Color::srgb_from_array(element.colour));
                // Lined up within its bounds by what holds it, as a line
                // is only as wide as its words; wrapped across them.
                let holder = Node {
                    justify_content: side,
                    ..node
                };
                let width = match wraps {
                    true => percent(100),
                    false => Val::Auto,
                };
                let words = (
                    Node { width, ..default() },
                    text,
                    TextLayout::new(justify, lines),
                );
                let mut label = None;
                s.spawn((holder, Pickable::IGNORE))
                    .with_children(|holder| label = Some(holder.spawn(words).id()));
                label
            }
            Some("STATUS_BAR") => {
                let shaded = Shaded::of(element);
                let fill = match shaded.across {
                    true => Node {
                        width: percent(0),
                        height: percent(100),
                        ..default()
                    },
                    false => Node {
                        position_type: PositionType::Absolute,
                        bottom: px(0),
                        width: percent(100),
                        height: percent(0),
                        ..default()
                    },
                };
                let mut bar = s.spawn((node, shaded, Pickable::IGNORE));
                Some(
                    bar.with_child((fill, Filled, BackgroundColor(Color::NONE)))
                        .id(),
                )
            }
            Some("MODEL") => {
                let backdrop = BackgroundColor(Color::srgb_from_array(element.colour));
                let model = Node {
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    overflow: Overflow::clip(),
                    ..node
                };
                Some(s.spawn((model, backdrop, Pickable::IGNORE)).id())
            }
            _ => self.picture(s, element, node),
        };
        if let Some(entity) = entity {
            parts.insert(Id::from(path), (entity, at));
        }
        for child in &element.children {
            let path = format!("{path}/{}", child.name);
            self.element(s, child, at, &path, parts);
        }
    }

    /// A decal: its image, a strip of one, or where it has neither, a
    /// colour of its own as a backdrop, or nothing for code to fill.
    fn picture(
        &self,
        s: &mut ChildSpawnerCommands,
        element: &ViewElement,
        node: Node,
    ) -> Option<Entity> {
        let image = element
            .texture
            .as_ref()
            .and_then(|t| self.layout.images.get(t));
        if let Some(image) = image {
            let image = ImageNode::new(image.clone()).with_mode(NodeImageMode::Stretch);
            return Some(s.spawn((node, image, Pickable::IGNORE)).id());
        }
        if let Some(ends) = strip(element)
            && let Some((image, end)) = self.layout.strips.get(&ends)
        {
            let slicer = TextureSlicer {
                border: BorderRect {
                    min_inset: Vec2::new(*end, 0.0),
                    max_inset: Vec2::new(*end, 0.0),
                },
                center_scale_mode: SliceScaleMode::Tile { stretch_value: 1.0 },
                sides_scale_mode: SliceScaleMode::Stretch,
                max_corner_scale: 1.0,
            };
            let image = ImageNode::new(image.clone()).with_mode(NodeImageMode::Sliced(slicer));
            return Some(s.spawn((node, image, Sliced, Pickable::IGNORE)).id());
        }
        let decal = element.kind.as_deref() == Some("DECAL");
        if decal && element.colour != [1.0; 3] {
            let backdrop = BackgroundColor(Color::srgb_from_array(element.colour));
            return Some(s.spawn((node, backdrop, Pickable::IGNORE)).id());
        }
        decal.then(|| {
            s.spawn((
                node,
                ImageNode::default(),
                Visibility::Hidden,
                Pickable::IGNORE,
            ))
            .id()
        })
    }
}

/// Lays the display out afresh when what it should show changes.
pub fn lay_out(
    mut commands: Commands,
    showing: Res<Showing>,
    // None where the layouts have no object display.
    layout: Option<Res<Layout>>,
    letters: Res<Letters>,
    mut from: ShowsFrom,
    holder: Single<Entity, With<Holder>>,
    layers: Query<Entity, With<PropertyLayer>>,
) {
    let Some(layout) = layout else {
        return;
    };
    if !showing.is_changed() {
        return;
    }
    let holder = *holder;
    match showing.icons_only {
        true => layers.iter().for_each(|e| commands.entity(e).despawn()),
        false => drop(commands.entity(holder).despawn_related::<Children>()),
    }
    let Some((mode, detail)) = &showing.now else {
        return;
    };
    let name = match mode {
        Mode::SimpleActor(_) => SIMPLE,
        Mode::Company(_) => COMPANY,
        Mode::Group(_) => GROUP,
        Mode::Settlement => return,
    };
    let Some(display) = layout.displays.get(name) else {
        return;
    };
    commands.entity(holder).with_children(|s| {
        let mut draw = Draw {
            s,
            painter: Painter {
                layout: &layout,
                letters: &letters,
                frame: Rect::SCREEN,
            },
            display,
            area: display.bounds(layout.at),
            shows: from.shows(detail),
        };
        draw.properties();
        if !showing.icons_only {
            draw.draw(mode);
        }
    });
}

/// What laying the display out reads, and where it's drawn.
struct Draw<'a, 'w> {
    s: &'a mut ChildSpawnerCommands<'w>,
    painter: Painter<'a>,
    /// The layout of the display for what's shown, and where it is.
    display: &'a Widget,
    area: Rect,
    shows: Shows<'a>,
}

/// A button's pictures, which [`Pressable`](super::Pressable) shows by
/// the state it's in.
fn spawn_faces(button: &mut ChildSpawnerCommands, faces: Vec<(Node, super::Drawn)>) {
    for (node, drawn) in faces {
        let image =
            ImageNode::new(drawn.image.clone()).with_mode(bevy::ui::widget::NodeImageMode::Stretch);
        button.spawn((node, image, Visibility::Hidden, drawn, Pickable::IGNORE));
    }
}

impl<'a> shown::Parts<'a> for Draw<'a, '_> {
    fn shows(&mut self) -> &mut Shows<'a> {
        &mut self.shows
    }

    /// The relay's stockpile, under its portrait.
    fn stockpile(&mut self, b: usize) {
        let parts = self.part("SupplyStockpile", &["TargetPercentage"]);
        self.fill(&parts, "StatusBar", Fill::Stockpile(b));
        self.says(&parts, "", Says::Building(b));
        if let Some(mut bar) = self.entity(&parts, "") {
            bar.insert(WhileSeen(Target::Building(b)));
        }
    }

    /// The formation buttons, down the layout's panel for them from its
    /// top, each its height over [`MOST`](crate::formations::MOST) apart,
    /// drawn in the states they're in, with a place for the formation's
    /// picture that [`show`](crate::formations::show) fills.
    fn formation_buttons(&mut self) {
        let Some(panel) = self.display.child(FORMATIONS) else {
            return;
        };
        let Some(button) = panel.child(FORMATION_BUTTON) else {
            return;
        };
        let within = panel.bounds(self.area);
        let row = (within.height() / crate::formations::MOST as f32).floor();
        let size = button.bounds(Rect {
            left: 0.0,
            top: 0.0,
            right: within.width(),
            bottom: within.height(),
        });
        let decal = button.child(FORMATION_DECAL);
        for n in 0..crate::formations::MOST {
            let top = within.top + row * n as f32;
            let at = Rect {
                left: within.left,
                top,
                right: within.left + size.width(),
                bottom: top + size.height(),
            };
            let faces = self.faces(button, at);
            let icon = decal.map_or(at, |d| d.bounds(at));
            self.s
                .spawn((
                    super::Pressable::default(),
                    crate::formations::button_bundle(n),
                    self.painter.place(at),
                ))
                .with_children(|b| {
                    spawn_faces(b, faces);
                    b.spawn((placed_in(icon, at), crate::formations::FormationIcon));
                });
        }
    }

    /// The name and owner lines.
    fn title(&mut self, name: String, owner: u32, _properties: bool) {
        let parts = self.part("Name", &[]);
        if let Some(mut label) = self.entity(&parts, "Label") {
            label.insert(Text::new(name));
        }
        let parts = self.part("Owner", &[]);
        let Some(&(label, at)) = parts.get(&Id::from("Label")) else {
            return;
        };
        let owner_side = owner;
        let Some(owner) = self.shows.owner(owner) else {
            return;
        };
        // The owner's gem, then its name.
        let line = Node {
            align_items: AlignItems::Center,
            ..self.painter.place(at)
        };
        let font = self.font("Owner");
        let mark = (owner.gem).map(|rgb| ui::side_mark(self.shows.gem, rgb, Node::default()));
        let colour = owner_colour(self.shows.sim, self.shows.local, owner_side);
        let words = self.painter.letters.text(&font, &owner.name, colour);
        // As tall as the line and as wide as the glyph's own shape, as
        // the game sets it in the text.
        let gem = (self.shows.gem.0.as_ref()).and_then(|g| self.shows.images.get(g));
        let aspect = gem.map_or(1.0, |g| g.size_f32().x / g.size_f32().y.max(1.0));
        let gem_size = Vec2::new(at.height() * aspect, at.height());
        let s = &mut *self.s;
        s.commands_mut().entity(label).despawn();
        s.spawn((line, Pickable::IGNORE)).with_children(|line| {
            if let Some(mark) = mark {
                line.spawn((
                    mark,
                    Measured {
                        size: Some(gem_size),
                        ..default()
                    },
                ));
            }
            line.spawn(words);
        });
    }

    /// The portrait's box and frame, showing `template`'s picture until
    /// there's a portrait drawn, over a health bar filled as `fill` says,
    /// both giving `of`'s tooltip.
    fn portrait(&mut self, template: &str, fill: Option<Fill>, of: Says, alone: Option<Target>) {
        let skip = ["ModelPortrait", "Icon"];
        let parts = self.part("PortraitButton", &skip);
        let picture = self.shows.picture(template);
        if let Some(&(model, _)) = parts.get(&Id::from("Portrait/Model")) {
            let face = (
                Node {
                    width: percent(100),
                    height: percent(100),
                    ..default()
                },
                ImageNode::new(picture.unwrap_or_default()).with_mode(NodeImageMode::Stretch),
                shown::Portrait,
                Pickable::IGNORE,
            );
            self.s.commands_mut().entity(model).with_child(face);
        }
        self.says(&parts, "", of);
        if let Some(mut button) = self.entity(&parts, "") {
            shown::centres(&mut button, of);
            shown::shows_alone(&mut button, alone, shown::PORTRAIT_CALLED);
        }
        // What has no body has no bar.
        if let Some(fill) = fill {
            let parts = self.part("Health", &["TargetPercentage"]);
            self.fill(&parts, "StatusBar", fill);
            self.says(&parts, "", of);
        }
    }

    /// The line saying what `status`'s thing counts for in its side's
    /// economy, and the one saying what it's doing.
    fn status(&mut self, status: Status) {
        let parts = self.part("Economy", &[]);
        if let Some(&(label, at)) = parts.get(&Id::from("Label")) {
            // Its figures, each after its resource's glyph, in its place.
            let font = self.font("Economy");
            self.s.commands_mut().entity(label).despawn();
            let row = Node {
                align_items: AlignItems::FlexStart,
                ..self.painter.place(at)
            };
            let line = Economy {
                of: status,
                font,
                shown: Vec::new(),
            };
            // Hovered whole, to say the same in the tooltip.
            let hint = (Hint(String::new()), ui::called("object.economy"));
            self.s.spawn((row, line, hint, Pickable::default()));
        }
        let parts = self.part("State", &[]);
        if let Some(mut label) = self.entity(&parts, "Label") {
            label.insert(status);
        }
    }

    /// The shield, with `target`'s defence by it, for one with a body,
    /// whose `template` gives the icon.
    fn defense(&mut self, target: Target, template: &Id) {
        let Some(values) = self.display.child("Values") else {
            return;
        };
        let Some(widget) = values.child("DefenseValues") else {
            return;
        };
        let within = values.bounds(self.area);
        let parts = self.painter.paint(self.s, widget, within, &[]);
        let icon = self.shows.defense_icon(template);
        self.show(&parts, "Icon/Decal", icon);
        if let Some(mut label) = self.entity(&parts, "Label/Label") {
            label.insert(Defends(target, Some(Color::WHITE)));
        }
        if let Some(mut panel) = self.entity(&parts, "") {
            panel.insert((Shield(target), Hint(String::new()), Pickable::default()));
        }
    }

    /// `target`'s weapons, each its icon with its main damage by it, a row
    /// each down from the top of the values.
    fn attacks(&mut self, target: Target) {
        let Some(values) = self.display.child("Values") else {
            return;
        };
        let Some(widget) = values.child("AttackValues") else {
            return;
        };
        let most = values.fields.number("max_widgets_values");
        let most = most.unwrap_or(shown::MOST_WEAPONS).min(shown::MOST_WEAPONS);
        let apart = values.fields.number("display_values_separation");
        let apart: f32 = apart.unwrap_or(0.0);
        let within = values.bounds(self.area);
        let row = widget.bounds(within).height() + apart;
        let icons = self.shows.weapon_icons(target, most);
        for (i, icon) in icons.into_iter().enumerate() {
            let down = row * i as f32;
            let within = Rect {
                top: within.top + down,
                bottom: within.bottom + down,
                ..within
            };
            let parts = self.painter.paint(self.s, widget, within, &[]);
            self.show(&parts, "Icon/Decal", icon);
            if let Some(mut label) = self.entity(&parts, "Label/Label") {
                label.insert(Strikes(target, i, Some(Color::WHITE)));
            }
            if let Some(mut panel) = self.entity(&parts, "") {
                panel.insert((Armed(target, i), Hint(String::new()), Pickable::default()));
            }
        }
    }

    /// The box of what a lone thing's template says of it.
    fn description(&mut self, says: String) {
        let parts = self.part("DescriptionLabel", &[]);
        if let Some(mut label) = self.entity(&parts, "Label") {
            label.insert(Text::new(says));
        }
    }

    /// What a building or unit is commissioning: the first in the big
    /// place with its progress, those waiting in the small ones.
    fn queue(&mut self, of: shown::Recruiter) {
        let Some(panel) = self.display.child("QueuePanel") else {
            return;
        };
        let number = |key: &str| panel.fields.number::<usize>(key);
        let most = number("max_queue_widgets").unwrap_or(shown::MAX_QUEUED);
        let across = number("max_queue_widgets_horizontal").unwrap_or(3).max(1);
        let at = panel.bounds(self.area);
        let queue = self.shows.detail.queued.clone();
        let names = shown::queue_called(&queue);
        let child = |name: &str| panel.child(name);
        let (Some(current), Some(progress), Some(waiting)) =
            (child("CurrentButton"), child("Progress"), child("Queue"))
        else {
            return;
        };
        let held = |place| Says::Queued {
            of,
            place,
            held: false,
        };
        let parts = self.painter.paint(self.s, current, at, &[]);
        let picture = queue.first().and_then(|t| self.shows.picture(t));
        self.show(&parts, "UnitButtonDecal/Decal", picture);
        let first = names.first().cloned().flatten().unwrap_or_default();
        self.button(&parts, Queued(of, 0), held(0), &first);
        let parts = self
            .painter
            .paint(self.s, progress, at, &["TargetPercentage"]);
        self.fill(&parts, "StatusBar", Fill::Progress(of));
        self.says(&parts, "", held(0));
        let Some(button) = waiting.child("QueueButton") else {
            return;
        };
        let row = waiting.bounds(at);
        let size = button.bounds(row);
        let (w, h) = (size.width() + 2.0, size.height() + 2.0);
        for (n, template) in queue.iter().take(most).skip(1).enumerate() {
            let place = n + 1;
            let (x, y) = ((n % across) as f32 * w, (n / across) as f32 * h);
            let within = moved(row, x, y);
            let parts = self.painter.paint(self.s, button, within, &[]);
            let picture = self.shows.picture(template);
            self.show(&parts, "UnitButtonDecal/Decal", picture);
            let id = names[place].clone().unwrap_or_default();
            self.button(&parts, Queued(of, place), held(place), &id);
        }
        if queue.len() > most
            && let Some(more) = waiting.child("QueueMoreIndicator")
        {
            self.painter.paint(self.s, more, row, &[]);
        }
    }

    /// A card for each of the organization at `r`'s units but the one the
    /// portrait stands for: its picture over its health, in a block for
    /// each kind of slot.
    fn units(&mut self, r: usize) {
        let Some(panel) = self.display.child("CompanyUnits") else {
            return;
        };
        let Some(card) = panel.child("CompanyUnit") else {
            return;
        };
        let number = |key: &str| panel.fields.number::<f32>(key);
        let gap = Vec2::new(
            number("horizontal_unit_separation").unwrap_or(2.0),
            number("vertical_unit_separation").unwrap_or(2.0),
        );
        let separation = number("definition_separation").unwrap_or(0.0);
        let at = panel.bounds(self.area);
        let size = card.bounds(at);
        let size = Vec2::new(size.width(), size.height());
        let groups = shown::card_groups(self.shows.sim, self.shows.looks, r);
        let places = shown::card_places(
            &groups,
            size,
            gap,
            separation,
            Vec2::new(at.width(), at.height()),
        );
        for (u, place) in places {
            let within = moved(at, place.x, place.y);
            let parts = self.painter.paint(
                self.s,
                card,
                within,
                &["Properties", "Health/TargetPercentage"],
            );
            let picture = self
                .shows
                .picture(self.shows.sim.units[u].template.as_str());
            self.show(&parts, "UnitButton/UnitButtonDecal/Decal", picture);
            if let Some(mut decal) = self.entity(&parts, "UnitButton/UnitButtonDecal/Decal") {
                decal.insert((UnitPicture(u), Shade::Full));
            }
            self.fill(&parts, "Health/StatusBar", Fill::Unit(u));
            self.says(&parts, "", Says::Unit(u));
            let id = shown::unit_called(self.shows.sim, u);
            if let Some(mut button) = self.entity(&parts, "") {
                shown::shows_alone(&mut button, Some(Target::Unit(u)), &id);
                shown::centres(&mut button, Says::Unit(u));
            }
        }
    }

    /// The organization at `r`'s banner, between its efficiency and its
    /// morale.
    fn flag(&mut self, r: usize) {
        let parts = self.part("BannerButton", &[]);
        self.banner(&parts, "Banner/Model", r);
        self.says(&parts, "", Says::Organization(r));
        if let Some(mut button) = self.entity(&parts, "") {
            shown::centres(&mut button, Says::Organization(r));
            shown::commands_all(&mut button, r);
        }
        let parts = self.part("AttackEfficiency", &[]);
        self.efficiency(&parts, "", r);
        let parts = self.part("Morale", &[]);
        self.marked(&parts, "", Fill::Morale(r), Marker::Breakpoint(r));
    }

    /// An HQ's places: each with the banner, health and morale of the
    /// organization in it, which a click selects; the picture and progress
    /// of what `building`'s queue holds it for, which a click calls off;
    /// or empty.
    fn places(&mut self, building: Option<usize>) {
        let count = self.shows.detail.slots.len();
        if count == 0 {
            return;
        }
        let Some(panel) = self.display.child("HQAttached") else {
            return;
        };
        let Some(place) = panel.child("HQAttachedOrganization") else {
            return;
        };
        let at = panel.bounds(self.area);
        let size = place.bounds(at);
        let area = Vec2::new(at.width(), at.height());
        let slot = Vec2::new(size.width(), size.height());
        let slots = self.shows.detail.slots.clone();
        let names = self.shows.place_names(&slots, building);
        for (i, held) in slots.into_iter().enumerate() {
            let step = shown::spread(i, count, area, slot);
            let within = moved(at, step.x, step.y);
            // A banner where there's an organization and a picture where
            // there isn't, with the bars of what's there.
            let (shows, bars): (&str, &[&str]) = match held {
                Place::Organization(_) => ("Button/ButtonModel", &["Health", "Morale"]),
                Place::Queued(_) => ("Button/ButtonDecal", &["RecruitProgress"]),
                Place::Flown(_) => ("Button/ButtonDecal", &["HealthTransport"]),
                Place::Empty => ("Button/ButtonDecal", &[]),
            };
            let all = ["Health", "Morale", "HealthTransport", "RecruitProgress"];
            let markers = all.map(|b| format!("{b}/TargetPercentage"));
            let mut skip: Vec<&str> = markers.iter().map(String::as_str).collect();
            let pictures = ["Button/ButtonDecal", "Button/ButtonModel"];
            skip.extend(pictures.into_iter().filter(|p| *p != shows));
            skip.extend(all.into_iter().filter(|b| !bars.contains(b)));
            let parts = self.painter.paint(self.s, place, within, &skip);
            let fill = |this: &mut Self, name: &str, fill: Option<Fill>| {
                if let Some(fill) = fill {
                    this.fill(&parts, &format!("{name}/StatusBar"), fill);
                }
            };
            let held = self.shows.held(held, building);
            if let Some(mut card) = self.entity(&parts, "") {
                held.hook(&mut card, names[i].as_ref());
            }
            match held {
                shown::Holding::Organization(r) => {
                    self.banner(&parts, "Button/ButtonModel/Model", r);
                    fill(self, "Health", Some(Fill::Organization(r)));
                    fill(self, "Morale", Some(Fill::Morale(r)));
                }
                shown::Holding::Queued {
                    building: b,
                    place: n,
                    picture,
                } => {
                    self.show(&parts, "Button/ButtonDecal/Decal", picture);
                    // Only the first is under way.
                    fill(
                        self,
                        "RecruitProgress",
                        (n == 0).then_some(Fill::Progress(shown::Recruiter::Building(b))),
                    );
                }
                shown::Holding::Flown(picture, ..) => {
                    self.show(&parts, "Button/ButtonDecal/Decal", picture);
                    fill(self, "HealthTransport", Some(Fill::Flight));
                }
                shown::Holding::Empty(_) => {}
            }
        }
    }

    /// A card for each, side by side, the display's offset apart and that
    /// far down from its top, as the game draws them.
    fn cards(&mut self, rs: &[usize]) {
        let offset = self
            .display
            .fields
            .number::<f32>("mini_display_offset")
            .unwrap_or(0.0);
        // Each card after the last, whatever its kind and so its width.
        let mut left = 0.0;
        for r in shown::newest_first(rs) {
            let Some(card) = card_widget(self.display, shown::lone(self.shows.sim, r)) else {
                continue;
            };
            let size = card.bounds(self.area);
            let at = moved(size, left, offset);
            left += size.width() + offset;
            let holder = self
                .s
                .spawn((self.painter.place(at), Pickable::IGNORE))
                .id();
            let commands = self.s.commands_mut();
            let mut holder = commands.entity(holder);
            holder.with_children(|s| {
                let shows = self.shows.reborrow();
                Draw::filling(s, self.painter, self.display, card, shows).card(card, r, true);
            });
        }
    }
}

impl<'a, 'w> Draw<'a, 'w> {
    /// Draws within `card`'s bounds over the whole of the node `s` spawns
    /// into, for drawing the card alone.
    fn filling(
        s: &'a mut ChildSpawnerCommands<'w>,
        painter: Painter<'a>,
        display: &'a Widget,
        card: &Widget,
        shows: Shows<'a>,
    ) -> Self {
        Draw {
            s,
            painter: Painter {
                frame: card.bounds(Rect::SCREEN),
                ..painter
            },
            display,
            area: Rect::SCREEN,
            shows,
        }
    }

    /// The pictures of `button` at `at` for the states it shows them in,
    /// each placed within it.
    fn faces(&self, button: &Widget, at: Rect) -> Vec<(Node, super::Drawn)> {
        (button.view.iter())
            .flat_map(|v| &v.children)
            .filter_map(|e| {
                let image = (self.painter.layout.images).get(e.texture.as_deref()?)?;
                let element = ViewElement {
                    children: Vec::new(),
                    ..e.clone()
                };
                let drawn = super::Drawn {
                    when: vec![element],
                    image: image.clone(),
                    greyed: None,
                };
                Some((placed_in(e.bounds.place(at), at), drawn))
            })
            .collect()
    }

    /// The display's widget called `name`, drawn but for `skip`.
    fn part(&mut self, name: &str, skip: &[&str]) -> Parts {
        let Some(widget) = self.display.child(name) else {
            return Parts::new();
        };
        self.painter.paint(self.s, widget, self.area, skip)
    }

    fn entity(&mut self, parts: &Parts, path: &str) -> Option<EntityCommands<'_>> {
        let &(entity, _) = parts.get(&Id::from(path))?;
        Some(self.s.commands_mut().entity(entity))
    }

    /// Shows `image` in the decal at `path`, if there's one to show.
    fn show(&mut self, parts: &Parts, path: &str, image: Option<Handle<Image>>) {
        if let Some(image) = image
            && let Some(mut decal) = self.entity(parts, path)
        {
            decal.insert((ImageNode::new(image), Visibility::Inherited));
        }
    }

    /// Fills the bar at `path` as `fill` says.
    fn fill(&mut self, parts: &Parts, path: &str, fill: Fill) {
        if let Some(mut bar) = self.entity(parts, path) {
            bar.insert(fill);
        }
    }

    /// Has the widget at `path` give `of`'s tooltip.
    fn says(&mut self, parts: &Parts, path: &str, of: Says) {
        if let Some(mut part) = self.entity(parts, path) {
            part.insert((shown::says(of), Pickable::default()));
        }
    }

    /// An icon for each property the shown thing holds that shows, left to
    /// right along the `Properties` panel, as many as it has places for.
    fn properties(&mut self) {
        let Some(panel) = self.display.child("Properties") else {
            return;
        };
        let Some(bar) = panel.child("PropertyBar") else {
            return;
        };
        let separation = panel
            .fields
            .number::<f32>("property_separation")
            .unwrap_or(1.0)
            .min(2.0);
        let at = panel.bounds(self.area);
        let width = bar.bounds(at).width();
        let seen = self.shows.detail.seen_as.map(WhileSeen);
        let (tips, more) = self
            .shows
            .looks
            .property_tips(&self.shows.detail.properties);
        let indicator = panel.child("PropertyMoreIndicator");
        // Drawn in a layer of their own, as a widget's parts are drawn
        // beside one another rather than within it, so that taking the
        // layer away takes every part with it.
        let layer = Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            ..default()
        };
        let layer = self.s.spawn((layer, PropertyLayer, Pickable::IGNORE)).id();
        let painter = &self.painter;
        let mut icons = Vec::new();
        let mut marker = None;
        self.s.commands_mut().entity(layer).with_children(|s| {
            for n in 0..tips.len() {
                let within = moved(at, n as f32 * (width + separation), 0.0);
                icons.push(painter.paint(s, bar, within, &[]));
            }
            // The rest behind one marker at the panel's right end, which
            // lists them.
            if let (Some(_), Some(indicator)) = (&more, indicator) {
                let size = indicator.bounds(at);
                let within = moved(size, at.right - size.right, 0.0);
                marker = Some(painter.paint(s, indicator, within, &[]));
            }
        });
        for ((_, icon, tip, tint), parts) in tips.into_iter().zip(icons) {
            // One whose file is missing still takes its place, drawn plain.
            let icon = self.shows.image(Some(&icon)).unwrap_or_default();
            if let Some(mut decal) = self.entity(&parts, "Decal") {
                let image = ImageNode::new(icon).with_color(tint);
                decal.insert((image, Visibility::Inherited));
            }
            self.mark_icon(&parts, Hint(tip), seen);
        }
        if let (Some(tip), Some(parts)) = (more, marker) {
            self.mark_icon(&parts, Hint(tip), seen);
        }
    }

    /// Makes the root of `parts` one of the property icons, saying `hint`.
    fn mark_icon(&mut self, parts: &Parts, hint: Hint, seen: Option<WhileSeen>) {
        if let Some(mut icon) = self.entity(parts, "") {
            icon.insert((hint, Pickable::default()));
            if let Some(seen) = seen {
                icon.insert(seen);
            }
        }
    }

    /// The font of the display's label widget called `name`.
    fn font(&self, name: &str) -> String {
        let widget = self.display.child(name);
        let label = widget.and_then(Widget::label_part);
        label.and_then(|l| l.font.clone()).unwrap_or(PLAIN.into())
    }

    /// Makes the widget of `parts` a button that calls off what's at
    /// `place` in the queue.
    fn button(&mut self, parts: &Parts, place: Queued, of: Says, id: &str) {
        if let Some(mut button) = self.entity(parts, "") {
            button
                .insert((
                    Button,
                    ui::called(id),
                    place,
                    shown::says(of),
                    Pickable::default(),
                ))
                .observe(shown::cancel);
        }
    }

    /// Fills the efficiency bar at `path` of `parts` for the organization
    /// at `r`, its marker at what that's easing towards.
    fn efficiency(&mut self, parts: &Parts, path: &str, r: usize) {
        self.marked(parts, path, Fill::Efficiency(r), Marker::Efficiency(r));
    }

    /// Fills the bar at `path` of `parts` with `fill`, its marker where
    /// `marker` says.
    fn marked(&mut self, parts: &Parts, path: &str, fill: Fill, marker: Marker) {
        let join = |name: &str| match path {
            "" => name.to_string(),
            _ => format!("{path}/{name}"),
        };
        let (status, target) = (join("StatusBar"), join("TargetPercentage"));
        let decal = Id::from(format!("{target}/Decal"));
        self.fill(parts, &status, fill);
        self.says(parts, path, Says::Organization(marker.organization()));
        let (Some(&(bar, at)), Some(&(picture, _)), Some(&(_, mark))) = (
            parts.get(&Id::from(status.as_str())),
            parts.get(&decal),
            parts.get(&Id::from(target.as_str())),
        ) else {
            // A marker that can't be placed isn't shown at all.
            let commands = self.s.commands_mut();
            for (_, &(e, _)) in parts.iter().filter(|(p, _)| under(p, &target)) {
                commands.entity(e).despawn();
            }
            return;
        };
        // Within the bar, its right edge at the share, its own view's size
        // and cut off at the bar's edges.
        let size = |v: f32, of: f32| percent(100.0 * v / of.max(1.0));
        let (width, height) = (
            size(mark.width(), at.width()),
            size(mark.height(), at.height()),
        );
        let Val::Percent(w) = width else {
            return;
        };
        let commands = self.s.commands_mut();
        commands.entity(picture).insert((
            Node {
                position_type: PositionType::Absolute,
                top: px(0),
                left: shown::marked(self.shows.sim, marker),
                width,
                height,
                margin: UiRect::left(percent(-w)),
                ..default()
            },
            marker,
        ));
        let mut bar = commands.entity(bar);
        bar.entry::<Node>()
            .and_modify(|mut n| n.overflow = Overflow::clip());
        bar.add_child(picture);
        for (_, &(e, _)) in parts
            .iter()
            .filter(|(p, _)| under(p, &target) && **p != decal)
        {
            commands.entity(e).despawn();
        }
    }

    /// The organization at `r`'s banner in the model at `path`.
    fn banner(&mut self, parts: &Parts, path: &str, r: usize) {
        let Some(&(model, _)) = parts.get(&Id::from(path)) else {
            return;
        };
        let layers = self.shows.banner(r);
        // Where the model's own camera sees it, its picture stretched to
        // the box.
        let framed = self.shows.banner_framing(r);
        let framing = framed.unwrap_or(bevy::math::Rect::new(0.0, 0.0, 1.0, 1.0));
        // Stretched with the camera's picture, not kept square; a model with
        // no camera keeps its image's shape.
        let mode = match framed {
            Some(_) => NodeImageMode::Stretch,
            None => NodeImageMode::Auto,
        };
        let commands = self.s.commands_mut();
        for (image, colour) in layers {
            let Some(image) = image else {
                continue;
            };
            let layer = (
                Node {
                    position_type: PositionType::Absolute,
                    left: percent(framing.min.x * 100.0),
                    top: percent(framing.min.y * 100.0),
                    width: percent(framing.width() * 100.0),
                    height: percent(framing.height() * 100.0),
                    ..default()
                },
                ImageNode {
                    image,
                    color: colour,
                    image_mode: mode.clone(),
                    ..default()
                },
                Pickable::IGNORE,
            );
            commands.entity(model).with_child(layer);
        }
    }

    /// The group display's card for the organization at `r`, drawn from
    /// `card`'s layout to fill the node it's drawn in: a lone thing's
    /// picture and health, or a regiment's banner over its efficiency,
    /// morale, captain's health and a small bar for each of the rest, and
    /// with `button`, the one under it.
    fn card(&mut self, card: &Widget, r: usize, button: bool) {
        let lone = shown::lone(self.shows.sim, r);
        let skip = [
            "PortraitButton/Portrait",
            "PortraitButton/ModelPortrait",
            "PortraitButton/Icon",
            "DescriptionLabel",
            "PrimaryName",
            "HealthBars",
            "RetreatRoutButton",
            "Health/TargetPercentage",
            "PrimaryHealth/TargetPercentage",
        ];
        let parts = self.painter.paint(self.s, card, Rect::SCREEN, &skip);
        let captain = shown::captain(self.shows.sim, self.shows.looks, r);
        let of = match lone {
            true => Says::Unit(captain),
            false => Says::Organization(r),
        };
        let id = shown::organization_called(self.shows.sim, r);
        if let Some(mut node) = self.entity(&parts, "") {
            node.insert((
                Button,
                ui::called(id),
                Pick(r),
                shown::says(of),
                Pickable::default(),
            ))
            .observe(shown::pick);
            shown::centres(&mut node, of);
        }
        let Some(portrait) = card.child("PortraitButton") else {
            return;
        };
        let bounds = card.bounds(Rect::SCREEN);
        let at = portrait.bounds(bounds);
        let inner = |child: &str| portrait.child(child);
        match lone {
            true => {
                if let Some(icon) = inner("Icon") {
                    let parts = self.painter.paint(self.s, icon, at, &[]);
                    let template = self.shows.sim.units[captain].template.clone();
                    let picture = self.shows.picture(template.as_str());
                    self.show(&parts, "Decal", picture);
                }
                self.fill(&parts, "Health/StatusBar", Fill::Unit(captain));
            }
            false => {
                if let Some(model) = inner("ModelPortrait") {
                    let model = self.painter.paint(self.s, model, at, &[]);
                    self.banner(&model, "Model", r);
                }
                self.fill(&parts, "PrimaryHealth/StatusBar", Fill::Unit(captain));
                self.says(&parts, "PrimaryHealth", Says::Unit(captain));
                self.marked(&parts, "Morale", Fill::Morale(r), Marker::Breakpoint(r));
                self.efficiency(&parts, "AttackEfficiency", r);
                self.health_bars(card, bounds, r);
                if button {
                    self.card_button(card, bounds, r);
                }
            }
        }
    }

    /// The button under the card at `at` that has the organization at
    /// `r` run or rout, which [`show_card_buttons`] shows.
    ///
    /// [`show_card_buttons`]: crate::actions::show_card_buttons
    fn card_button(&mut self, card: &Widget, at: Rect, r: usize) {
        let name = crate::actions::CARD_BUTTON;
        let Some(button) = card.child(name) else {
            return;
        };
        let at = button.bounds(at);
        let faces = self.faces(button, at);
        // Shown at once, so it's there to press as soon as the card is.
        let shown = crate::ui::visible(
            crate::actions::card_order(self.shows.sim, self.shows.local, r).is_some(),
        );
        let id = shown::card_button_called(self.shows.sim, r);
        self.s
            .spawn((
                super::Pressable::default(),
                crate::actions::CardButton(r),
                ui::called(id),
                self.painter.place(at),
                Button,
                Pickable::default(),
                shown,
            ))
            .with_children(|b| spawn_faces(b, faces));
    }

    /// The small bars on a group display's card at `at` for the
    /// organization at `r`, two to a row, each over its own plate.
    fn health_bars(&mut self, card: &Widget, at: Rect, r: usize) {
        let Some(panel) = card.child("HealthBars") else {
            return;
        };
        let Some(bar) = panel.child("Health") else {
            return;
        };
        let plate = panel.child("HealthBarBorder");
        let number = |key: &str| panel.fields.number::<f32>(key);
        let gap = number("bar_separation").unwrap_or(5.0);
        let border = Vec2::new(
            number("horizontal_border_separation").unwrap_or(3.0),
            number("vertical_border_separation").unwrap_or(2.0),
        );
        let area = panel.bounds(at);
        let size = bar.bounds(area);
        let size = Vec2::new(size.width(), size.height());
        for (n, u) in shown::small_bars(self.shows.sim, self.shows.looks, r)
            .into_iter()
            .enumerate()
        {
            let step = Vec2::new((n % 2) as f32, (n / 2) as f32) * (size + gap);
            let place = border + step;
            // Cut off at the panel's edge, as one starting past it would be.
            if place.y >= area.height() {
                break;
            }
            if let Some(plate) = plate {
                // As wide as the bar and the border either side.
                let corner = (place - border).max(Vec2::ZERO);
                let within = moved(area, corner.x, corner.y);
                let within = Rect {
                    right: within.left + size.x + 2.0 * border.x,
                    ..within
                };
                self.painter.paint(self.s, plate, within, &[]);
            }
            let within = moved(area, place.x, place.y);
            let parts = self
                .painter
                .paint(self.s, bar, within, &["TargetPercentage"]);
            match u {
                Some(u) => {
                    self.fill(&parts, "StatusBar", Fill::Unit(u));
                    self.says(&parts, "", Says::Unit(u));
                }
                // Nothing's grown back there yet.
                None => self.fill(&parts, "StatusBar", Fill::Vacant),
            }
        }
    }
}

/// The colour the owner line names `owner` in, by how the player stands
/// towards it: the game's own, plain colours rather than the tints this
/// project's interface marks sides with.
fn owner_colour(sim: &tgsim::World, local: Option<u32>, owner: u32) -> Color {
    match local.map(|p| sim.sides.relation(p, owner)) {
        Some(Relation::Itself) => Color::srgb(0.0, 1.0, 0.0),
        Some(Relation::Ally) => Color::srgb(0.0, 0.0, 1.0),
        Some(Relation::Neutral) => Color::srgb(0.8, 0.8, 0.8),
        _ => Color::srgb(1.0, 0.0, 0.0),
    }
}

/// The group display's widget for a card: a lone thing's or an
/// organization's.
fn card_widget(display: &Widget, lone: bool) -> Option<&Widget> {
    let name = match lone {
        true => "SimpleActorMini",
        false => "CompanyMini",
    };
    display.child(name)
}

/// What the group display's cards are drawn with, wherever they're shown:
/// the original's layout, or this project's own interface, which embeds
/// them.
#[derive(Resource)]
pub struct Cards {
    pub(super) layout: Layout,
    pub(super) letters: Letters,
}

impl Cards {
    /// How big the card for a thing on its own, or an organization, is, in
    /// the layouts' units; none where the layouts have no such card.
    pub(crate) fn size(&self, lone: bool) -> Option<Vec2> {
        let at = card_widget(self.layout.displays.get(GROUP)?, lone)?.bounds(Rect::SCREEN);
        Some(Vec2::new(at.width(), at.height()))
    }

    /// How far down a card for a thing on its own, or an organization, its
    /// picture starts: what's above is for its name, which this project's
    /// interface shows elsewhere.
    pub(crate) fn top(&self, lone: bool) -> Option<f32> {
        let card = card_widget(self.layout.displays.get(GROUP)?, lone)?;
        let at = card.bounds(Rect::SCREEN);
        let portrait = card.child("PortraitButton")?;
        Some(portrait.bounds(at).top - at.top)
    }

    /// Where the button under a regiment's card is, from the card's top
    /// left corner, in the layouts' units: left, top, width and height.
    pub(crate) fn button(&self) -> Option<[f32; 4]> {
        let card = card_widget(self.layout.displays.get(GROUP)?, false)?;
        let at = card.bounds(Rect::SCREEN);
        let button = card.child(crate::actions::CARD_BUTTON)?;
        let b = button.bounds(at);
        Some([b.left - at.left, b.top - at.top, b.width(), b.height()])
    }

    /// Draws the card for the organization at `r` to fill the node `s`
    /// spawns into, as the group display shows it, but for its button.
    pub(crate) fn draw(&self, s: &mut ChildSpawnerCommands, shows: Shows, r: usize) {
        let Some(display) = self.layout.displays.get(GROUP) else {
            return;
        };
        let Some(card) = card_widget(display, shown::lone(shows.sim, r)) else {
            return;
        };
        let painter = Painter {
            layout: &self.layout,
            letters: &self.letters,
            frame: Rect::SCREEN,
        };
        Draw::filling(s, painter, display, card, shows).card(card, r, false);
    }
}

/// Keeps each [`Shaded`] bar filled as its [`Fill`] says.
pub fn fill_bars(
    sim: Res<Sim>,
    bars: Query<(&Fill, &Shaded, &Children)>,
    mut fills: Query<(&mut Node, &mut BackgroundColor), With<Filled>>,
) {
    for (fill, shaded, children) in &bars {
        let share = shown::share(&sim.0, *fill);
        for &child in children {
            let Ok((mut node, mut colour)) = fills.get_mut(child) else {
                continue;
            };
            let size = percent(100.0 * share);
            match shaded.across {
                true if node.width != size => node.width = size,
                false if node.height != size => node.height = size,
                _ => {}
            }
            colour.set_if_neq(BackgroundColor(shaded.colour(share)));
        }
    }
}

/// Keeps each economy line's figures to what its thing counts for.
pub fn economy(
    mut commands: Commands,
    sim: Res<Sim>,
    local: Res<Local>,
    looks: Res<Looks>,
    letters: Res<Letters>,
    images: Res<Assets<Image>>,
    mut lines: Query<(Entity, &mut Economy, &mut Hint)>,
) {
    for (row, mut line, mut hint) in &mut lines {
        let now = shown::economy_line(&sim.0, local.0, line.of);
        if line.shown == now {
            continue;
        }
        hint.0 = said(&now);
        commands.entity(row).despawn_related::<Children>();
        let font = line.font.clone();
        commands.entity(row).with_children(|row| {
            for (kind, figure) in &now {
                if let Some(glyph) = looks.glyphs.get(kind) {
                    let size = images.get(glyph).map(Image::size_f32);
                    row.spawn((
                        ImageNode::new(glyph.clone()),
                        Node::default(),
                        Measured { size, ..default() },
                        Pickable::IGNORE,
                    ));
                }
                row.spawn(letters.text(&font, &format!("{figure} "), Color::WHITE));
            }
        });
        line.shown = now;
    }
}

/// The economy line as its tooltip says it: each figure after its
/// resource's glyph, two spaces after each.
fn said(line: &[(Id, String)]) -> String {
    let each = line
        .iter()
        .map(|(kind, figure)| format!("{}{figure}  ", ui::glyph(kind.as_str())));
    each.collect::<String>().trim_end().to_string()
}

/// Whether the part at `path` is `prefix` or within it, matching names
/// ignoring case as the layouts' names do.
fn under(path: &Id, prefix: &str) -> bool {
    (path.as_str().get(..prefix.len())).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_economy_lines_tooltip_says_its_figures_after_their_glyphs() {
        let line = [
            (Id::from("ammo"), "-20".to_string()),
            (Id::from("unit_limit_consumed"), "1".to_string()),
        ];
        let said = said(&line);
        assert_eq!(
            ui::pieces(&said),
            [
                ui::Piece::Glyph("ammo".into()),
                ui::Piece::Words("-20  ".into(), None),
                ui::Piece::Glyph("unit_limit_consumed".into()),
                ui::Piece::Words("1".into(), None),
            ]
        );
        assert_eq!(super::said(&[]), "");
    }

    #[test]
    fn a_bar_blends_through_its_middle_colour() {
        let health = Shaded {
            start: [1.0, 0.0, 0.0],
            mid: [1.0, 1.0, 0.0],
            end: [0.0, 1.0, 0.0],
            mid_at: 0.5,
            across: true,
        };
        assert_eq!(health.colour(0.0), Color::srgb(1.0, 0.0, 0.0));
        assert_eq!(health.colour(0.25), Color::srgb(1.0, 0.5, 0.0));
        assert_eq!(health.colour(0.5), Color::srgb(1.0, 1.0, 0.0));
        assert_eq!(health.colour(1.0), Color::srgb(0.0, 1.0, 0.0));
        // One whose middle is at its start is the middle's colour throughout.
        let morale = Shaded {
            start: [1.0; 3],
            mid: [0.3, 0.3, 0.8],
            end: [0.3, 0.3, 0.8],
            mid_at: 0.0,
            ..health
        };
        assert_eq!(morale.colour(0.0), Color::srgb(0.3, 0.3, 0.8));
        assert_eq!(morale.colour(0.7), Color::srgb(0.3, 0.3, 0.8));
    }

    #[test]
    fn a_strip_is_read_only_where_it_runs_across() {
        let strip = |direction: &str| ViewElement {
            name: "View".into(),
            kind: Some("DECAL_TILED_DIRECTIONAL".into()),
            bounds: Default::default(),
            when: Vec::new(),
            texture: None,
            colour: [1.0; 3],
            text: None,
            font: None,
            justify: None,
            tiles: None,
            children: Vec::new(),
            fields: tgdata::widgets::Fields(vec![
                ("ends_texture".into(), "/UI/%s/Game/Ends.tga".into()),
                ("center_texture".into(), "/UI/%s/Game/Center.tga".into()),
                ("direction".into(), direction.into()),
            ]),
        };
        assert_eq!(
            super::strip(&strip("horizontal")),
            Some(("UI/Game/Ends.tga".into(), "UI/Game/Center.tga".into()))
        );
        assert_eq!(super::strip(&strip("vertical")), None);
    }

    #[test]
    fn parts_are_under_a_path_ignoring_case() {
        assert!(super::under(
            &Id::from("Values/TARGETPERCENTAGE/Decal"),
            "Values/TargetPercentage"
        ));
        assert!(!super::under(
            &Id::from("Values/StatusBar"),
            "Values/TargetPercentage"
        ));
    }
}
