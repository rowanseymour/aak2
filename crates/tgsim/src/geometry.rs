//! Points and directions on the map's plane, as `[x, y]`.
//!
//! Each is worked out one way only, so that every rule using it rounds the
//! same and a match plays out the same wherever it's played.

use std::f32::consts::{PI, TAU};

use tgdata::Shape;

/// The way from `from` to `to`, at its full length.
pub(crate) fn displacement(from: [f32; 2], to: [f32; 2]) -> [f32; 2] {
    [to[0] - from[0], to[1] - from[1]]
}

pub(crate) fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    libm::hypotf(a[0] - b[0], a[1] - b[1])
}

pub(crate) fn squared_distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    dx * dx + dy * dy
}

/// Whether `a` and `b` are no further than `reach` apart, without the cost
/// of [`distance`], for checks made of many pairs every tick. Nothing is
/// within a negative reach, which squaring alone would turn positive.
pub(crate) fn within(a: [f32; 2], b: [f32; 2], reach: f32) -> bool {
    reach >= 0.0 && squared_distance(a, b) <= reach * reach
}

/// Whether `a` and `b` are nearer than `reach` apart.
pub(crate) fn within_strictly(a: [f32; 2], b: [f32; 2], reach: f32) -> bool {
    reach > 0.0 && squared_distance(a, b) < reach * reach
}

/// The radius of the circle round a shape: through a rectangle's corners.
pub(crate) fn bounding_radius(shape: Shape) -> f32 {
    match shape {
        Shape::Point => 0.0,
        Shape::Circle { radius } => radius,
        Shape::Rect { width, height } => libm::hypotf(width, height) / 2.0,
    }
}

pub(crate) fn normalised([x, y]: [f32; 2]) -> Option<[f32; 2]> {
    let length = libm::hypotf(x, y);
    (length > 1e-6).then_some([x / length, y / length])
}

/// Which way `to` lies from `from`, unless they are the same point.
pub(crate) fn heading(from: [f32; 2], to: [f32; 2]) -> Option<[f32; 2]> {
    normalised(displacement(from, to))
}

pub(crate) fn dot(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

/// The cross product of `a` and `b`: positive where `b` is to the left of
/// `a`, counter-clockwise from it.
pub(crate) fn cross(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}

/// The point a fraction `t` of the way from `a` to `b`.
pub(crate) fn lerp(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// The point `by` along `way` from `from`.
pub(crate) fn ahead(from: [f32; 2], way: [f32; 2], by: f32) -> [f32; 2] {
    [from[0] + way[0] * by, from[1] + way[1] * by]
}

/// The point `by` from `centre` in the direction `angle` radians
/// counter-clockwise from the x axis.
pub(crate) fn at_angle(centre: [f32; 2], angle: f32, by: f32) -> [f32; 2] {
    [
        centre[0] + by * libm::cosf(angle),
        centre[1] + by * libm::sinf(angle),
    ]
}

/// The direction of `way` in radians counter-clockwise from the x axis.
pub(crate) fn bearing(way: [f32; 2]) -> f32 {
    libm::atan2f(way[1], way[0])
}

/// The angle from direction `from` round to direction `to`,
/// counter-clockwise positive, in -π to π.
pub(crate) fn turn_between(from: [f32; 2], to: [f32; 2]) -> f32 {
    libm::atan2f(cross(from, to), dot(from, to))
}

/// `v` turned `by` radians counter-clockwise.
pub(crate) fn rotated(v: [f32; 2], by: f32) -> [f32; 2] {
    let (sin, cos) = libm::sincosf(by);
    [v[0] * cos - v[1] * sin, v[0] * sin + v[1] * cos]
}

/// An angle in radians brought into -π to π.
pub(crate) fn wrap(angle: f32) -> f32 {
    angle - TAU * ((angle + PI) / TAU).floor()
}

/// `at` moved onto a map `size` across, if it's off it.
pub(crate) fn onto_map(at: [f32; 2], size: f32) -> [f32; 2] {
    at.map(|c| c.clamp(0.0, size.next_down()))
}
