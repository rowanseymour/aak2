//! An RTS-style camera orbiting a focus point on the ground.
//!
//! It starts in the game's own view: the map seen corner-on from a fixed
//! angle, which only pans and zooms. Where [`RtsCamera::freeable`], Tab
//! frees it to rotate and tilt.

use std::f32::consts::FRAC_PI_4;

use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use tgdata::{CameraScroll, CameraTurn};
use tgmap::Ground;

use crate::space::{map_point, world};

const GAME_YAW: f32 = FRAC_PI_4;
const GAME_PITCH: f32 = 40f32.to_radians();
/// How far above the point it looks at the game's camera sits, unzoomed.
const GAME_HEIGHT: f32 = 100.0;
/// The game's field of view, as the horizontal angle of a 4:3 view.
const GAME_FOV_4_3: f32 = 15f32.to_radians();

/// How far the game lets you zoom in and out.
pub const GAME_ZOOM: (f32, f32) = (0.7, 1.4);
/// The zoom the game's own view goes back to.
pub const GAME_ZOOM_DEFAULT: f32 = 1.0;
/// How far a notch of the mouse wheel zooms the game's camera, and the
/// most one burst of notches does.
const ZOOM_NOTCH: f32 = 0.1;
const ZOOM_BURST: f32 = 1.0;

const FREE_FOV: f32 = FRAC_PI_4;
/// How near and far a camera sees unless told otherwise: far enough to
/// see a whole map from the editor's furthest zoom.
const WIDE_PLANES: [f32; 2] = [0.1, 10_000.0];
const FREE_DISTANCE: (f32, f32) = (5.0, 2000.0);

#[derive(Component)]
pub struct RtsCamera {
    pub focus: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub free: bool,
    /// Whether Tab frees it, as the editor's does; the game's never turns.
    pub freeable: bool,
    /// The game camera's zoom limits, as multiples of its starting distance.
    pub zoom: (f32, f32),
    /// The zoom last asked of the game's camera by the player, which may
    /// lie past its limits, kept to start the next view at and to scale
    /// zooming by key.
    pub remembered: f32,
    /// Whether the letter keys move it as the arrows do and turn it;
    /// off where they're bound to other things.
    pub letter_keys: bool,
    /// Whether the keyboard moves it at all; off while something else
    /// takes the keys, the mouse still moving it.
    pub keys: bool,
    /// The nearest and furthest it sees.
    pub planes: [f32; 2],
    /// How fast the keys and the window's edges scroll it, with a
    /// speed-up; without, the keys move it by its distance each second, as
    /// the editor's do.
    pub scroll: Option<CameraScroll>,
    /// Which ways the pointer at the window's edges scrolls it, as the
    /// arrow keys would (x right, y down the screen); set each frame by
    /// whoever knows where the pointer is.
    pub edges: IVec2,
    /// Whether scrolling, by keys and edges alike, is held off.
    pub held: bool,
    /// Whether a drag on the map, such as a box, holds off turning by key.
    pub dragging: bool,
    /// Whether the middle button was pressed on the map, not the
    /// interface, and is still held: only such a drag turns it.
    pub grabbed: bool,
    /// How long it has been scrolling, in seconds, while it is.
    pub scrolling: Option<f32>,
    /// Where on the map, in game space's x and y, the point it looks at
    /// may go; anywhere without, as the editor's does.
    pub bounds: Option<Rect>,
    /// How fast the game's camera turns, where it may: dragging with the
    /// middle button and the numpad's left and right. Without, it keeps
    /// to the game's heading, and the middle button pans it.
    pub turn: Option<CameraTurn>,
}

/// The game camera's distance from its focus at zoom 1.
fn game_distance() -> f32 {
    GAME_HEIGHT / GAME_PITCH.sin()
}

fn game_fov() -> f32 {
    2.0 * ((GAME_FOV_4_3 / 2.0).tan() * 0.75).atan()
}

impl RtsCamera {
    pub fn new(focus: Vec3) -> Self {
        RtsCamera {
            focus,
            yaw: GAME_YAW,
            pitch: GAME_PITCH,
            distance: game_distance(),
            free: false,
            freeable: false,
            zoom: GAME_ZOOM,
            remembered: GAME_ZOOM_DEFAULT,
            letter_keys: true,
            keys: true,
            planes: WIDE_PLANES,
            scroll: None,
            edges: IVec2::ZERO,
            held: false,
            dragging: false,
            grabbed: false,
            scrolling: None,
            bounds: None,
            turn: None,
        }
    }

    /// The map `ground` covers, `padding` in all told: half of it in from
    /// each edge.
    pub fn map_bounds(ground: &Ground, padding: f32) -> Rect {
        let (inset, size) = (padding / 2.0, ground.size());
        // A map narrower than its padding holds the focus at its middle.
        let inset = inset.min(size / 2.0);
        Rect::new(inset, inset, size - inset, size - inset)
    }

    /// Brings the point it looks at back inside its bounds.
    pub fn keep_in_bounds(&mut self) {
        let Some(bounds) = self.bounds else {
            return;
        };
        let at = Vec2::from(map_point(self.focus)).clamp(bounds.min, bounds.max);
        self.focus = world(at.x, at.y, self.focus.y);
    }

    /// The game's view of the middle of a map.
    pub fn centred(ground: &Ground) -> Self {
        let half = ground.size() / 2.0;
        RtsCamera::new(world(half, half, ground.height_at([half, half])))
    }

    /// Back to the game's own view, still looking where it is.
    pub fn default_angles(&mut self) {
        *self = RtsCamera {
            letter_keys: self.letter_keys,
            keys: self.keys,
            freeable: self.freeable,
            planes: self.planes,
            scroll: self.scroll,
            bounds: self.bounds,
            turn: self.turn,
            remembered: self.remembered,
            ..RtsCamera::new(self.focus)
        };
    }

    /// Zooms the game's camera to `zoom`, as far as its limits let it, and
    /// remembers what was asked.
    pub fn zoom_to(&mut self, zoom: f32) {
        self.remembered = zoom;
        self.distance = zoom.clamp(self.zoom.0, self.zoom.1) * game_distance();
    }

    /// How far out the game's camera is, as a multiple of its distance
    /// at zoom 1.
    pub fn zoomed(&self) -> f32 {
        self.distance / game_distance()
    }

    /// The speed the keys zoom and turn it by: the scroll's starting one.
    fn scroll_speed(&self) -> f32 {
        self.scroll.map_or(2.0, |s| s.speed)
    }

    /// Zooms the game's camera by the mouse wheel's `notches` (forward
    /// zooming in), and the keys zooming `keyed` (out less in) over
    /// `ms`, a frame's whole milliseconds, as fast as the scroll's
    /// starting speed and how far out it was last asked to be.
    fn zoom_by(&mut self, notches: f32, keyed: f32, ms: f32) {
        let wheel = (-notches * ZOOM_NOTCH).clamp(-ZOOM_BURST, ZOOM_BURST);
        let speed = self.scroll_speed();
        let keys = keyed * ms * 0.001 * self.remembered * speed;
        if wheel != 0.0 || keys != 0.0 {
            self.zoom_to(self.zoomed() + wheel + keys);
        }
    }

    /// Looks at `focus` instead. Turned while it may no longer turn, it
    /// faces the game's heading again.
    pub fn send_to(&mut self, focus: Vec3) {
        self.focus = focus;
        if !self.free && self.turn.is_none() {
            self.yaw = GAME_YAW;
        }
    }

    /// Turns it as `turn` has the middle button's drag sideways by
    /// `dragged` pixels, and the numpad's left and right turn it,
    /// `keyed` (left less right) over `dt` real seconds.
    fn turn_by(&mut self, turn: CameraTurn, dragged: f32, keyed: f32, dt: f32) {
        // The data's degrees a pixel turn clockwise, seen from above.
        let speed = self.scroll_speed();
        let degrees = keyed * turn.scale * speed * dt - dragged * turn.per_pixel;
        self.yaw += degrees.to_radians();
    }

    /// Lets the game's camera zoom as near and far as a free one can.
    pub fn unhold_zoom(&mut self) {
        let d = game_distance();
        self.zoom = (FREE_DISTANCE.0 / d, FREE_DISTANCE.1 / d);
    }

    /// How near to and far from its focus it can be.
    pub fn distances(&self) -> (f32, f32) {
        match self.free {
            true => FREE_DISTANCE,
            false => (self.zoom.0 * game_distance(), self.zoom.1 * game_distance()),
        }
    }

    pub fn transform(&self) -> Transform {
        let offset = Quat::from_euler(EulerRot::YXZ, self.yaw, -self.pitch, 0.0)
            * Vec3::new(0.0, 0.0, self.distance);
        Transform::from_translation(self.focus + offset).looking_at(self.focus, Vec3::Y)
    }

    /// Scrolls it `dt` real seconds the ways `ways` asks (x right, y down
    /// the screen, each -1, 0 or 1), at [`RtsCamera::scroll`]'s speed for
    /// how long it has been scrolling, which only stops with no direction
    /// on: opposite ones cancel without starting the speed-up over. Frame
    /// times are held between 10 and 100 milliseconds, as the game's are.
    fn scroll_by(&mut self, scroll: CameraScroll, ways: IVec2, on: bool, dt: f32) {
        if !on {
            self.scrolling = None;
            return;
        }
        let dt = dt.clamp(0.01, 0.1);
        let seconds = self.scrolling.unwrap_or(0.0);
        // Not normalised: a corner goes along both axes at full speed.
        let step = ways.as_vec2() * scroll.rate(seconds) * dt;
        self.focus += Quat::from_rotation_y(self.yaw) * Vec3::new(step.x, 0.0, step.y);
        self.scrolling = Some(seconds + dt);
    }

    pub fn projection(&self) -> Projection {
        Projection::Perspective(PerspectiveProjection {
            fov: if self.free { FREE_FOV } else { game_fov() },
            near: self.planes[0],
            far: self.planes[1],
            ..default()
        })
    }
}

/// Spawns the camera that looks at a map.
pub fn spawn(commands: &mut Commands, cam: RtsCamera) -> Entity {
    commands
        .spawn((
            crate::stored::world_camera(),
            cam.projection(),
            cam.transform(),
            cam,
        ))
        .id()
}

/// The camera's keyboard and mouse controls, for pausing while the
/// pointer is busy elsewhere.
#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub struct Controls;

pub fn update(
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    time: Res<Time>,
    real: Res<Time<Real>>,
    mut cameras: Query<(&mut RtsCamera, &mut Transform, &mut Projection)>,
) {
    let dt = time.delta_secs();
    for (mut cam, mut transform, mut projection) in &mut cameras {
        if cam.freeable && cam.keys && keys.just_pressed(KeyCode::Tab) {
            cam.free = !cam.free;
            if !cam.free {
                cam.yaw = GAME_YAW;
                cam.pitch = GAME_PITCH;
            }
            *projection = cam.projection();
        }

        let on = cam.keys;
        let letters = on && cam.letter_keys;
        let letter = |code: KeyCode| letters && keys.pressed(code);
        let either = |code: KeyCode, arrow: KeyCode| letter(code) || (on && keys.pressed(arrow));
        let way = |plus: bool, minus: bool| plus as i32 - minus as i32;
        let edge = |e: i32, sign: i32| e == sign;
        // Right, left, down and up, by key or edge.
        let directions = |edges: IVec2| {
            [
                either(KeyCode::KeyD, KeyCode::ArrowRight) || edge(edges.x, 1),
                either(KeyCode::KeyA, KeyCode::ArrowLeft) || edge(edges.x, -1),
                either(KeyCode::KeyS, KeyCode::ArrowDown) || edge(edges.y, 1),
                either(KeyCode::KeyW, KeyCode::ArrowUp) || edge(edges.y, -1),
            ]
        };
        let ways = |[r, l, d, u]: [bool; 4]| IVec2::new(way(r, l), way(d, u));
        let mut pan = Vec2::ZERO;
        match cam.scroll {
            Some(scroll) => {
                let on = match cam.held {
                    true => [false; 4],
                    false => directions(cam.edges),
                };
                cam.scroll_by(scroll, ways(on), on.contains(&true), real.delta_secs());
            }
            None => pan = ways(directions(IVec2::ZERO)).as_vec2() * cam.distance * dt,
        }
        let turn = cam.turn.filter(|_| !cam.free);
        let middle = buttons.pressed(MouseButton::Middle);
        if middle && turn.is_none() {
            pan -= motion.delta * cam.distance * 0.002;
        }
        if let Some(turn) = turn {
            let dragged = if middle && cam.grabbed {
                motion.delta.x
            } else {
                0.0
            };
            let numpad = |code: KeyCode| (on && !cam.dragging && keys.pressed(code)) as i32 as f32;
            let keyed = numpad(KeyCode::Numpad4) - numpad(KeyCode::Numpad6);
            cam.turn_by(turn, dragged, keyed, real.delta_secs());
        }
        let game = cam.scroll.is_some() && !cam.free;
        // The game's camera, turned or not, goes back to its own view.
        if on && game && keys.just_pressed(KeyCode::Numpad5) {
            cam.default_angles();
            cam.remembered = GAME_ZOOM_DEFAULT;
        }
        let rotation = Quat::from_rotation_y(cam.yaw);
        cam.focus += rotation * Vec3::new(pan.x, 0.0, pan.y);
        cam.keep_in_bounds();

        if cam.free {
            let turn = |code: KeyCode| letter(code) as i32 as f32;
            cam.yaw += (turn(KeyCode::KeyQ) - turn(KeyCode::KeyE)) * 1.5 * dt;
            cam.pitch += (turn(KeyCode::KeyR) - turn(KeyCode::KeyF)) * 1.0 * dt;
            if buttons.pressed(MouseButton::Right) {
                cam.yaw -= motion.delta.x * 0.005;
                cam.pitch += motion.delta.y * 0.005;
            }
            cam.pitch = cam.pitch.clamp(0.1, 1.55);
        }

        let lines = match scroll.unit {
            MouseScrollUnit::Line => scroll.delta.y,
            MouseScrollUnit::Pixel => scroll.delta.y / 40.0,
        };
        if game {
            let held = |a: KeyCode, b: KeyCode| (on && (keys.pressed(a) || keys.pressed(b))) as i32;
            let keyed =
                held(KeyCode::PageDown, KeyCode::Numpad3) - held(KeyCode::PageUp, KeyCode::Numpad9);
            let ms = (real.delta_secs() * 1000.0).floor().min(100.0);
            cam.zoom_by(lines, keyed as f32, ms);
            let (near, far) = cam.zoom;
            if on && (keys.just_pressed(KeyCode::Home) || keys.just_pressed(KeyCode::Numpad7)) {
                cam.zoom_to(near);
            }
            if on && (keys.just_pressed(KeyCode::End) || keys.just_pressed(KeyCode::Numpad1)) {
                cam.zoom_to(far);
            }
        } else {
            let (near, far) = cam.distances();
            cam.distance = (cam.distance * 0.9f32.powf(lines)).clamp(near, far);
        }

        *transform = cam.transform();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCROLL: CameraScroll = CameraScroll {
        speed: 2.0,
        acceleration: 4.0,
        top: 10.0,
        scale: 10.0,
    };

    /// Scrolls a camera facing north `ways` for `frames` frames of `dt`,
    /// and says how far it went, on the map.
    fn scrolled(ways: IVec2, frames: usize, dt: f32) -> Vec2 {
        let mut cam = RtsCamera {
            yaw: 0.0,
            ..RtsCamera::new(Vec3::ZERO)
        };
        for _ in 0..frames {
            cam.scroll_by(SCROLL, ways, true, dt);
        }
        crate::space::map_point(cam.focus).into()
    }

    #[test]
    fn scrolling_speeds_up_to_its_top_speed() {
        // 20 a second at first, gaining 40 a second each second, to 100.
        assert_eq!(SCROLL.rate(0.0), 20.0);
        assert_eq!(SCROLL.rate(1.0), 60.0);
        assert_eq!(SCROLL.rate(3.0), 100.0);
        // The first frame goes at the starting speed, with no delay.
        let first = scrolled(IVec2::new(0, -1), 1, 0.05);
        assert!((first - Vec2::new(0.0, 1.0)).length() < 1e-4, "{first}");
        // Up the screen goes the way the camera faces, and keeps speeding.
        let further = scrolled(IVec2::new(0, -1), 40, 0.05);
        let expected = 20.0 * 2.0 + 0.5 * 40.0 * 2.0 * 2.0;
        assert!((further.y - expected).abs() < 3.0, "{further}");
    }

    #[test]
    fn a_corner_scrolls_along_both_axes_at_full_speed() {
        let corner = scrolled(IVec2::new(1, 1), 1, 0.05);
        assert!((corner - Vec2::new(1.0, -1.0)).length() < 1e-4, "{corner}");
    }

    #[test]
    fn frame_times_are_held_between_10_and_100_milliseconds() {
        let fast = scrolled(IVec2::X, 1, 0.001);
        assert!((fast.x - 0.2).abs() < 1e-4, "{fast}");
        let slow = scrolled(IVec2::X, 1, 1.0);
        assert!((slow.x - 2.0).abs() < 1e-4, "{slow}");
    }

    #[test]
    fn stopping_starts_the_speed_up_over() {
        let mut cam = RtsCamera::new(Vec3::ZERO);
        cam.scroll_by(SCROLL, IVec2::X, true, 0.1);
        cam.scroll_by(SCROLL, IVec2::Y, true, 0.1);
        // Opposite directions cancel, but it's still scrolling.
        cam.scroll_by(SCROLL, IVec2::ZERO, true, 0.1);
        assert!(cam.scrolling.is_some_and(|t| (t - 0.3).abs() < 1e-6));
        cam.scroll_by(SCROLL, IVec2::ZERO, false, 0.1);
        assert_eq!(cam.scrolling, None);
    }

    /// Where `cam`'s focus is, on the map, after `frames` frames of
    /// the right and down arrows held.
    fn held_down_right(cam: RtsCamera, frames: usize) -> Vec2 {
        let mut app = App::new();
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::ArrowRight);
        keys.press(KeyCode::ArrowDown);
        app.insert_resource(keys)
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<AccumulatedMouseScroll>()
            .init_resource::<Time>()
            .init_resource::<Time<Real>>()
            .add_systems(Update, update);
        let camera = app
            .world_mut()
            .spawn((cam, Transform::default(), Projection::default()))
            .id();
        for _ in 0..frames {
            app.update();
        }
        let cam = app.world().get::<RtsCamera>(camera).unwrap();
        map_point(cam.focus).into()
    }

    /// A camera facing north over the middle of `ground`.
    fn over(ground: &Ground, bounds: Option<Rect>) -> RtsCamera {
        RtsCamera {
            yaw: 0.0,
            scroll: Some(SCROLL),
            bounds,
            ..RtsCamera::centred(ground)
        }
    }

    fn flat_map() -> Ground {
        Ground::from_heights(vec![0.0; 33 * 33])
    }

    #[test]
    fn scrolling_holds_the_focus_inside_the_map() {
        let ground = flat_map();
        let size = ground.size();
        let bounds = RtsCamera::map_bounds(&ground, 10.0);
        assert_eq!(bounds, Rect::new(5.0, 5.0, size - 5.0, size - 5.0));
        // Right and down the screen, facing north, is east and south.
        let at = held_down_right(over(&ground, Some(bounds)), 200);
        assert_eq!(at, Vec2::new(size - 5.0, 5.0));
    }

    #[test]
    fn a_camera_without_bounds_roams_off_the_map() {
        // As the editor's does.
        let ground = flat_map();
        let at = held_down_right(over(&ground, None), 200);
        assert!(at.x > ground.size() && at.y < 0.0, "{at}");
    }

    #[test]
    fn a_map_narrower_than_its_padding_holds_the_focus_at_its_middle() {
        let ground = Ground::from_heights(vec![0.0; 4]);
        let middle = ground.size() / 2.0;
        let bounds = RtsCamera::map_bounds(&ground, 4.0 * ground.size());
        assert_eq!(bounds, Rect::new(middle, middle, middle, middle));
    }

    #[test]
    fn going_back_to_the_games_angles_keeps_the_bounds() {
        let bounds = Some(Rect::new(1.0, 1.0, 2.0, 2.0));
        let mut cam = RtsCamera {
            bounds,
            ..RtsCamera::new(Vec3::ZERO)
        };
        cam.default_angles();
        assert_eq!(cam.bounds, bounds);
    }

    #[test]
    fn a_camera_sees_between_its_planes_whatever_its_angles() {
        let mut cam = RtsCamera {
            planes: [1.0, 512.0],
            ..RtsCamera::new(Vec3::ZERO)
        };
        cam.yaw += 1.0;
        cam.default_angles();
        let Projection::Perspective(p) = cam.projection() else {
            panic!("not a perspective");
        };
        assert_eq!((p.near, p.far), (1.0, 512.0));
        // Unless told, as far as the editor needs.
        let Projection::Perspective(p) = RtsCamera::new(Vec3::ZERO).projection() else {
            panic!("not a perspective");
        };
        assert_eq!(p.far, 10_000.0);
    }

    const TURN: CameraTurn = CameraTurn {
        per_pixel: 0.5,
        scale: 10.0,
    };

    #[test]
    fn a_drag_right_turns_clockwise_by_its_pixels() {
        let mut cam = RtsCamera::new(Vec3::ZERO);
        cam.turn_by(TURN, 90.0, 0.0, 0.1);
        let turned = (cam.yaw - GAME_YAW).to_degrees();
        assert!((turned + 45.0).abs() < 1e-3, "{turned}");
    }

    #[test]
    fn the_wheel_zooms_a_tenth_a_notch_to_the_limits_remembering_what_was_asked() {
        let mut cam = RtsCamera::new(Vec3::ZERO);
        cam.zoom_by(1.0, 0.0, 0.0);
        assert!((cam.zoomed() - 0.9).abs() < 1e-5, "forward zooms in");
        cam.zoom_by(-30.0, 0.0, 0.0);
        assert!((cam.remembered - 1.9).abs() < 1e-5, "a burst counts for 1");
        assert!(
            (cam.zoomed() - GAME_ZOOM.1).abs() < 1e-5,
            "held to the limit"
        );
    }

    #[test]
    fn the_keys_zoom_by_the_remembered_zoom_and_the_scroll_speed() {
        let mut cam = RtsCamera {
            scroll: Some(SCROLL),
            ..RtsCamera::new(Vec3::ZERO)
        };
        // 100 ms × 0.001 × 1 × 2 out.
        cam.zoom_by(0.0, 1.0, 100.0);
        assert!((cam.zoomed() - 1.2).abs() < 1e-5, "{}", cam.zoomed());
    }

    #[test]
    fn going_back_to_the_games_angles_keeps_the_remembered_zoom() {
        let mut cam = RtsCamera::new(Vec3::ZERO);
        cam.zoom_to(0.5);
        assert!((cam.zoomed() - GAME_ZOOM.0).abs() < 1e-5);
        cam.default_angles();
        assert_eq!(cam.remembered, 0.5);
        assert!((cam.zoomed() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn the_keys_turn_by_the_scroll_speed() {
        let mut cam = RtsCamera {
            scroll: Some(SCROLL),
            ..RtsCamera::new(Vec3::ZERO)
        };
        // 10 × 2 degrees a second, for half a second.
        cam.turn_by(TURN, 0.0, 1.0, 0.5);
        let turned = (cam.yaw - GAME_YAW).to_degrees();
        assert!((turned - 10.0).abs() < 1e-3, "{turned}");
    }

    #[test]
    fn sent_elsewhere_it_faces_the_game_way_again_only_once_it_may_not_turn() {
        let mut cam = RtsCamera {
            turn: Some(TURN),
            yaw: 1.0,
            ..RtsCamera::new(Vec3::ZERO)
        };
        cam.send_to(Vec3::X);
        assert_eq!((cam.focus, cam.yaw), (Vec3::X, 1.0));
        cam.turn = None;
        cam.send_to(Vec3::Z);
        assert_eq!((cam.focus, cam.yaw), (Vec3::Z, GAME_YAW));
    }
}
