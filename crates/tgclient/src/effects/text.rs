//! Text effects: a line of text standing in the world, such as the name
//! over a city centre.

use bevy::prelude::*;
use bevy::text::Font as Face;
use tgdata::{Id, VfxText};
use tgrender::camera::RtsCamera;

use super::follow::only_recalled;
use super::{Cause, Effects, Subject};
use crate::fog::Fog;
use crate::hud::original::lettering::{Letters, PLAIN};
use crate::object_display::Looks;
use crate::ui::visible;
use crate::{Loaded, Screen, Sim};

/// The window height fonts are drawn at their own size for.
const FONT_HEIGHT: f32 = 768.0;

/// Seconds of game time a permanent one takes to rise.
const PERMANENT_RISE: f32 = 1.0;

/// Whether names over things show, as chosen in the options.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub(crate) struct ObjectNames(pub bool);

/// A text effect, until it's lettered: what it says, and on what.
#[derive(Component)]
pub(super) struct Unlettered {
    pub text: VfxText,
    /// The building it names, for one that names its thing.
    pub building: Option<usize>,
}

/// A text effect standing over a point in the world.
#[derive(Component)]
pub(super) struct Standing {
    /// The effect, whose command made it and what of theirs it shows, for
    /// a stop command to find it by.
    pub stops: (Id, Option<Subject>, Option<Cause>),
    /// Where it starts, in world units.
    pub from: Vec3,
    /// How far right of there it stands as the camera sees it, in world
    /// units, for one in a row.
    pub right: f32,
    pub rise: f32,
    /// When it was made and how long it takes to rise, in game seconds.
    pub made: f32,
    pub rising: Option<f32>,
    /// When it goes, in game seconds, unless it stays until stopped.
    pub ends: Option<f32>,
    /// What it stands over, which it's hidden with.
    pub anchor: Option<Entity>,
    /// The thing it's on, for one hidden while that's only remembered.
    pub in_sight: Option<Subject>,
    /// The building it names, which it goes with.
    pub building: Option<usize>,
    pub in_films: bool,
    /// It names its thing, which the options can hide.
    pub names: bool,
}

/// Its font's size on a window [`FONT_HEIGHT`] high, in pixels.
#[derive(Component)]
pub(super) struct FontHeight(f32);

/// The bundle a text effect is made with: hidden, over the map, under the
/// interface.
pub(super) fn made(text: VfxText, building: Option<usize>, standing: Standing) -> impl Bundle {
    (
        Unlettered { text, building },
        standing,
        Node {
            position_type: PositionType::Absolute,
            ..default()
        },
        Visibility::Hidden,
        crate::ui_scale::OnMap,
        GlobalZIndex(crate::ui::layer::NAMES),
        Pickable::IGNORE,
        DespawnOnExit(Screen::Match),
    )
}

/// How long one rises for, in game seconds: a permanent one over a second,
/// a temporary one over its life.
pub(super) fn rising(lasts: Option<f32>) -> Option<f32> {
    Some(lasts.unwrap_or(PERMANENT_RISE)).filter(|s| *s > 0.0)
}

/// How far up of its `rise` one has risen `since` seconds after it was
/// made, rising over `rising`.
fn risen(rise: f32, since: f32, rising: Option<f32>) -> f32 {
    match rising {
        Some(over) => rise * (since / over).clamp(0.0, 1.0),
        None => rise,
    }
}

/// Puts the words in each text effect made since, in its font: for one
/// naming its thing, the name it has now.
pub(super) fn letter(
    mut commands: Commands,
    sim: Res<Sim>,
    loaded: Res<Loaded>,
    looks: Option<Res<Looks>>,
    mut faces: ResMut<Assets<Face>>,
    mut letters: Local<Letters>,
    made: Query<(Entity, &Unlettered)>,
) {
    for (e, made) in &made {
        let words = match (made.text.format.is_some(), made.building) {
            (true, Some(b)) => {
                let Some(looks) = &looks else {
                    continue;
                };
                let name = crate::object_display::building_name(
                    &sim.0,
                    &looks.names,
                    &looks.strings,
                    &looks.map,
                    b,
                );
                made.text.says(&name)
            }
            _ => made.text.text.clone(),
        };
        let font = made.text.font.as_ref().map_or(PLAIN, |f| f.as_str());
        letters.read(&loaded.game, &mut faces, font);
        let lettered = letters.text(font, &words, Color::srgb_from_array(made.text.colour));
        let size = match letters.font(font).font_size {
            bevy::text::FontSize::Px(px) => px,
            _ => 0.0,
        };
        commands
            .entity(e)
            .remove::<Unlettered>()
            .insert(FontHeight(size))
            .with_child((
                lettered,
                TextLayout::new(Justify::Center, LineBreak::NoWrap),
            ));
    }
}

/// Stands each text effect over its point, at the size its font is drawn
/// at for the window, while its thing is drawn and no scripted scene that
/// hides it plays; and takes away those whose time is up or whose building
/// has gone.
#[allow(clippy::too_many_arguments)]
pub(super) fn stand(
    mut commands: Commands,
    sim: Res<Sim>,
    (effects, fog): (Res<Effects>, Res<Fog>),
    names: Res<ObjectNames>,
    time: Res<Time>,
    ui: Res<UiScale>,
    cameras: Query<(&Camera, &Transform), With<RtsCamera>>,
    anchors: Query<&InheritedVisibility>,
    things: Query<&Transform>,
    mut standing: Query<(Entity, &Standing, &Children, &mut Node, &mut Visibility)>,
    mut fonts: Query<(&mut TextFont, &ComputedNode)>,
    heights: Query<&FontHeight>,
) {
    let Ok((camera, transform)) = cameras.single() else {
        return;
    };
    // This frame's camera, which moves after transforms propagate.
    let global = GlobalTransform::from(*transform);
    let view = camera.logical_viewport_size().unwrap_or_default();
    let now = time.elapsed_secs();
    for (e, text, children, mut node, mut visibility) in &mut standing {
        let over = text.ends.is_some_and(|t| t <= now);
        if over || text.building.is_some_and(|b| sim.0.buildings[b].gone()) {
            commands.entity(e).despawn();
            continue;
        }
        let drawn = text
            .anchor
            .is_none_or(|a| anchors.get(a).is_ok_and(|v| v.get()));
        let place = |e| things.get(e).ok().map(|t| t.translation);
        let recalled = text.in_sight.is_some_and(|s| only_recalled(&fog, s, place));
        let filmed = text.in_films || !effects.film;
        let named = names.0 || !text.names;
        let up = risen(text.rise, now - text.made, text.rising);
        let at = text.from + Vec3::Y * up + transform.right() * text.right;
        let on_view = camera.world_to_viewport(&global, at).ok();
        let Some(p) = on_view.filter(|_| drawn && !recalled && filmed && named) else {
            visibility.set_if_neq(visible(false));
            continue;
        };
        let mut size = Vec2::ZERO;
        for &child in children {
            let Ok((mut font, computed)) = fonts.get_mut(child) else {
                continue;
            };
            let base = heights.get(e).map_or(0.0, |h| h.0);
            let px = (base * view.y / FONT_HEIGHT).round() / ui.0;
            if font.font_size != bevy::text::FontSize::Px(px) {
                font.font_size = bevy::text::FontSize::Px(px);
            }
            size = computed.size() * computed.inverse_scale_factor();
        }
        // Sized before it's laid out, it would be squashed to nothing.
        if size.cmple(Vec2::ZERO).any() {
            visibility.set_if_neq(visible(false));
            continue;
        }
        let rect = Rect::from_center_size(p, size * ui.0);
        crate::ui_scale::place_in_view(&mut node, camera, rect, &ui);
        visibility.set_if_neq(visible(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_permanent_one_rises_over_a_second_then_stays() {
        let over = rising(None);
        assert_eq!(risen(10.0, 0.0, over), 0.0);
        assert_eq!(risen(10.0, 0.5, over), 5.0);
        assert_eq!(risen(10.0, 3.0, over), 10.0);
        // A temporary one over its life.
        assert_eq!(risen(10.0, 1.0, rising(Some(4.0))), 2.5);
    }
}
