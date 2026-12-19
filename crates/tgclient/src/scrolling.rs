//! Scrolling the match's view with the pointer at the window's edges,
//! when scrolling, by edge or key, is held off, how fast it goes, the
//! zoom it's remembered at, and whether the view may be turned.

use bevy::prelude::*;
use bevy::ui::RelativeCursorPosition;
use bevy::window::{PrimaryWindow, WindowMode};
use tgrender::camera::RtsCamera;

use crate::facing::Dragging;
use crate::marks::SelectionBox;
use crate::scripted_camera::Scripted;

/// Tells the match's camera which edges the pointer is at, none while a
/// video plays over the match, and holds its scrolling off while the
/// window isn't the active one, the pointer is off it, or a box or an
/// order's facing is being dragged, and turning by key off while a drag
/// is.
pub(crate) fn edges(
    windows: Query<&Window, With<PrimaryWindow>>,
    videos: Query<(), With<crate::video::Playing>>,
    dragging: Res<Dragging>,
    boxes: Query<&Visibility, With<SelectionBox>>,
    mut cameras: Query<&mut RtsCamera, With<Scripted>>,
) {
    let window = windows.single().ok();
    let at = window.and_then(|w| w.physical_cursor_position().map(|at| (w, at)));
    let boxing = boxes.iter().any(|v| *v != Visibility::Hidden);
    let dragging = boxing || dragging.0.is_some();
    let held = window.is_none_or(|w| !w.focused) || at.is_none() || dragging;
    let edges = match at {
        Some((w, at)) if fills_screen(w.mode) && videos.is_empty() => {
            at_edges(at, w.physical_size().as_vec2())
        }
        _ => IVec2::ZERO,
    };
    for mut cam in &mut cameras {
        cam.held = held;
        cam.dragging = dragging;
        cam.edges = edges;
    }
}

/// Whether the match's view may be turned, as the options have it.
#[derive(Resource, Clone, Copy, PartialEq, Debug, Default)]
pub struct CameraRotation(pub bool);

/// Lets the match's camera turn, as fast as the data has it, while the
/// options allow it.
pub(crate) fn turning(
    rotation: Res<CameraRotation>,
    loaded: Res<crate::Loaded>,
    mut cameras: Query<&mut RtsCamera, With<Scripted>>,
) {
    let turn = rotation.0.then(|| loaded.game.camera_turn());
    for mut cam in &mut cameras {
        if cam.turn != turn {
            cam.turn = turn;
        }
    }
}

/// How fast the match's view scrolls at its fastest, as the options have
/// it.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct ScrollSpeed(pub f32);

impl Default for ScrollSpeed {
    fn default() -> Self {
        ScrollSpeed(tgdata::CameraScroll::BUILT_IN.top)
    }
}

/// Scrolls the match's camera as fast as the options have it, scaling the
/// data's scroll to it.
pub(crate) fn scroll_speed(
    speed: Res<ScrollSpeed>,
    loaded: Res<crate::Loaded>,
    mut cameras: Query<&mut RtsCamera, With<Scripted>>,
) {
    let scroll = Some(loaded.game.camera_scroll().topping_at(speed.0));
    for mut cam in &mut cameras {
        if cam.scroll.is_some() && cam.scroll != scroll {
            cam.scroll = scroll;
        }
    }
}

/// The zoom the match's view was last asked to be at, which the next
/// match's starts at.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct CameraZoom(pub f32);

impl Default for CameraZoom {
    fn default() -> Self {
        CameraZoom(tgrender::camera::GAME_ZOOM_DEFAULT)
    }
}

/// Keeps the match's camera and the remembered zoom together: a new
/// camera, or the options' slider, zooms the view to it, and zooming the
/// view changes it.
pub(crate) fn zooming(
    mut zoom: ResMut<CameraZoom>,
    mut cameras: Query<&mut RtsCamera, With<Scripted>>,
) {
    for mut cam in &mut cameras {
        let asked = zoom.is_changed() && cam.remembered != zoom.0;
        if cam.is_added() || asked {
            cam.zoom_to(zoom.0);
        } else if cam.remembered != zoom.0 {
            zoom.0 = cam.remembered;
        }
    }
}

/// Marks a middle-button press as the match's camera's to turn by, while
/// it's held, when it began on the map rather than the interface.
pub(crate) fn grab(
    buttons: Res<ButtonInput<MouseButton>>,
    minimap: Query<&RelativeCursorPosition, With<crate::minimap::MinimapView>>,
    panels: crate::ui::Panels,
    mut cameras: Query<&mut RtsCamera, With<Scripted>>,
) {
    let grabbed = match buttons.just_pressed(MouseButton::Middle) {
        true => Some(crate::minimap::pointer_away(minimap) && crate::ui::pointer_away(panels)),
        false => None,
    };
    let held = buttons.pressed(MouseButton::Middle);
    for mut cam in &mut cameras {
        cam.grabbed = grabbed.unwrap_or(cam.grabbed) && held;
    }
}

/// Starts the speed-up over while the camera's controls are paused, such
/// as by the driver, so scrolling afterwards starts from its slowest.
pub(crate) fn pause(mut cameras: Query<&mut RtsCamera, With<Scripted>>) {
    for mut cam in &mut cameras {
        cam.scrolling = None;
    }
}

/// Edge scrolling is for a game that fills the screen, so that the pointer
/// can't go past the edges; in an ordinary window it would just leave.
fn fills_screen(mode: WindowMode) -> bool {
    !matches!(mode, WindowMode::Windowed)
}

/// Which edges `at` is on, of a window `size` across, both in physical
/// pixels: only its outermost row or column counts.
fn at_edges(at: Vec2, size: Vec2) -> IVec2 {
    let side = |at: f32, size: f32| (at >= size - 1.0) as i32 - (at < 1.0) as i32;
    IVec2::new(side(at.x, size.x), side(at.y, size.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_outermost_pixels_are_edges() {
        let size = Vec2::new(1024.0, 768.0);
        assert_eq!(at_edges(Vec2::new(0.0, 400.0), size), IVec2::new(-1, 0));
        assert_eq!(at_edges(Vec2::new(1.0, 400.0), size), IVec2::ZERO);
        assert_eq!(at_edges(Vec2::new(1023.5, 767.0), size), IVec2::new(1, 1));
        assert_eq!(at_edges(Vec2::new(500.0, 0.0), size), IVec2::new(0, -1));
        assert_eq!(at_edges(Vec2::new(1022.0, 766.0), size), IVec2::ZERO);
    }

    #[test]
    fn edges_scroll_only_a_game_filling_the_screen() {
        assert!(!fills_screen(WindowMode::Windowed));
        let on = bevy::window::MonitorSelection::Primary;
        assert!(fills_screen(WindowMode::BorderlessFullscreen(on)));
    }
}
