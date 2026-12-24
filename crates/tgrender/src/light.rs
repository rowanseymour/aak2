//! Lighting the world from a map's sun.

use bevy::camera::Exposure;
use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder};
use bevy::prelude::*;
use tgck::map::Sun;
use tgmap::Ground;

use crate::camera::RtsCamera;
use crate::space::{in_world, world};
use crate::stored;

/// How far above the highest ground things that shadows fall on may reach.
const HEADROOM: f32 = 20.0;
/// How many times as far as its nearest point one shadow map may reach
/// before another shares the view with it, and the most there can be.
const REACH: f32 = 2.0;
const MOST_MAPS: usize = 4;

/// A light of the map's sun, with the space its map fills, which its
/// shadows are fitted to: opposite corners, in Bevy axes.
#[derive(Component, Clone, Copy, Debug)]
pub struct MapSun {
    min: Vec3,
    max: Vec3,
}

impl MapSun {
    /// For a map of `ground`.
    pub(crate) fn filling(ground: &Ground) -> MapSun {
        let (low, high) =
            (ground.heights.iter()).fold((f32::MAX, f32::MIN), |(l, h), &y| (l.min(y), h.max(y)));
        let size = ground.size();
        let (a, b) = (world(0.0, 0.0, low), world(size, size, high + HEADROOM));
        MapSun {
            min: a.min(b),
            max: a.max(b),
        }
    }

    /// How near and far ahead of a camera at `eye`, seeing `fov` from the
    /// bottom of its view to the top, what it sees of this lies; `None` if
    /// it sees none of it.
    fn seen(&self, eye: &Transform, fov: f32) -> Option<[f32; 2]> {
        let ahead = *eye.forward();
        let (near, far) = (0..8)
            .map(|i| {
                let pick = |bit: i32, a: f32, b: f32| if i & bit == 0 { a } else { b };
                let corner = Vec3::new(
                    pick(1, self.min.x, self.max.x),
                    pick(2, self.min.y, self.max.y),
                    pick(4, self.min.z, self.max.z),
                );
                ahead.dot(corner - eye.translation)
            })
            .fold((f32::MAX, f32::MIN), |(n, f), d| (n.min(d), f.max(d)));
        // How far the bottom and top of the view drop for each unit ahead.
        let spread = eye.up().y * (fov / 2.0).tan();
        let (bottom, top) = (spread - ahead.y, -spread - ahead.y);
        let y = eye.translation.y;
        let near = match bottom > 0.0 {
            true => near.max((y - self.max.y) / bottom),
            false => near,
        };
        let far = match top > 0.0 {
            true => far.min((y - self.min.y) / top),
            // The top of the view is at or over the horizon.
            false => far,
        };
        let near = near.max(0.1);
        (far > near).then_some([near, far])
    }
}

/// Shadow maps covering from `near` to `far` ahead of a camera, as few as
/// keep them sharp, since each draws everything in it again.
fn cascades([near, far]: [f32; 2]) -> CascadeShadowConfig {
    // Counted from no nearer than the most maps reach back to, or a view
    // from among the trees would spend most of them right by the camera.
    let start = near.max(far / REACH.powi(MOST_MAPS as i32));
    let maps = (far / start).log(REACH).ceil().clamp(1.0, MOST_MAPS as f32);
    CascadeShadowConfigBuilder {
        num_cascades: maps as usize,
        minimum_distance: near,
        first_cascade_far_bound: start * (far / start).powf(1.0 / maps),
        maximum_distance: far,
        ..default()
    }
    .build()
}

/// Fits the sun's shadow maps to what the camera sees of the map. The
/// game's camera looks from far off through a narrow view, so maps spread
/// from the camera on would mostly cover the empty air before it.
pub(crate) fn fit_shadows(
    cameras: Query<(&Camera, &Transform, &Projection), With<RtsCamera>>,
    mut suns: Query<(&MapSun, &mut CascadeShadowConfig)>,
) {
    let Some((_, eye, Projection::Perspective(view))) =
        cameras.iter().find(|(camera, ..)| camera.is_active)
    else {
        return;
    };
    for (filled, mut config) in &mut suns {
        if let Some(seen) = filled.seen(eye, view.fov) {
            *config = cascades(seen);
        }
    }
}

/// Lights the map of `map_sun` from its sun, whose shadows take away
/// `shade` of its light: two lights, that share casting shadows and the
/// rest not, either left out where its share is nothing.
pub(crate) fn spawn(
    commands: &mut Commands,
    sun: &Sun,
    map_sun: MapSun,
    shade: f32,
) -> [Option<Entity>; 2] {
    let mut ambient = GlobalAmbientLight::default();
    let facing = Transform::default().looking_to(in_world(sun.direction), Vec3::Y);
    let lights = [(shade, true), (1.0 - shade, false)].map(|(share, shadows)| {
        if share <= 0.0 {
            return None;
        }
        let mut directional = DirectionalLight {
            illuminance: std::f32::consts::PI * light_unit() * share,
            shadow_maps_enabled: shadows,
            ..default()
        };
        color_lights(&mut directional, &mut ambient, sun.diffuse, sun.ambient);
        Some(commands.spawn((directional, facing, map_sun)).id())
    });
    commands.insert_resource(ambient);
    lights
}

/// Light of strength 1 to the camera: the inverse of its exposure.
pub(crate) fn light_unit() -> f32 {
    1.0 / Exposure::default().exposure()
}

/// Gives the sun and ambient lights a sun's `diffuse` and `ambient` colours,
/// keeping each sun light's share of the light.
///
/// The game lights like Direct3D's fixed pipeline: texture * (ambient +
/// diffuse * N.L), clamped. Undoing the exposure and Lambert's 1/pi in Bevy's
/// PBR gets the same result, as long as the camera skips tonemapping and the
/// material takes ambient light undamped, as models' lit materials do.
pub fn color_lights(
    directional: &mut DirectionalLight,
    ambient: &mut GlobalAmbientLight,
    diffuse: [f32; 3],
    ambient_color: [f32; 3],
) {
    directional.color = stored::rgb(diffuse);
    ambient.color = stored::rgb(ambient_color);
    ambient.brightness = light_unit();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled() -> MapSun {
        MapSun::filling(&Ground::from_heights(vec![4.0; 129 * 129]))
    }

    fn seen(cam: &RtsCamera) -> Option<[f32; 2]> {
        let Projection::Perspective(view) = cam.projection() else {
            panic!("not a perspective view");
        };
        filled().seen(&cam.transform(), view.fov)
    }

    #[test]
    fn one_shadow_map_covers_the_games_view_at_any_zoom() {
        let middle = (filled().min + filled().max) / 2.0;
        let mut cam = RtsCamera::new(middle.with_y(4.0));
        for zoom in [cam.zoom.0, 1.0, cam.zoom.1] {
            cam.zoom_to(zoom);
            let [near, far] = seen(&cam).unwrap();
            assert!(near < cam.distance && cam.distance < far, "{near} to {far}");
            let config = cascades([near, far]);
            assert_eq!(config.bounds, [far]);
            assert_eq!(config.minimum_distance, near);
        }
    }

    #[test]
    fn a_view_over_the_horizon_is_shadowed_to_the_maps_end() {
        let middle = (filled().min + filled().max) / 2.0;
        let mut cam = RtsCamera::new(middle.with_y(4.0));
        cam.free = true;
        cam.pitch = 0.1;
        cam.distance = 5.0;
        let [near, far] = seen(&cam).unwrap();
        let across = (filled().max - filled().min).length();
        assert!(near < 1.0 && far > 100.0 && far < across, "{near} to {far}");
        let config = cascades([near, far]);
        assert_eq!(config.bounds.len(), MOST_MAPS);
        assert!((config.bounds[MOST_MAPS - 1] - far).abs() < 0.1);
        // None is wasted right by the camera.
        assert!((config.bounds[0] - far / 8.0).abs() < 0.1);
    }

    #[test]
    fn a_view_away_from_the_map_sees_none_of_it() {
        let eye = Transform::from_xyz(0.0, 500.0, 0.0).looking_to(Vec3::Y, Vec3::X);
        assert_eq!(filled().seen(&eye, 0.5), None);
    }
}
