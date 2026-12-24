//! Tracers: short bright lines that fly from a gun to what it fired at
//! ([effects](../../../../docs/spec/effects.toml#tracers)).

use bevy::prelude::*;
use tgdata::VfxTracer;
use tgrender::lines::along;
use tgrender::space::{map_point, world};

use super::Effect;

/// A tracer in flight, between two points fixed as it was made.
#[derive(Component)]
pub(super) struct Tracer {
    pub(super) from: Vec3,
    pub(super) to: Vec3,
    pub(super) speed: f32,
    pub(super) length: f32,
    /// When it was made, in seconds played.
    pub(super) made: f64,
    /// What it's attached to, which is seen or not in its place.
    pub(super) anchor: Option<Entity>,
}

impl Tracer {
    /// How far its head and tail are from its start `secs` after it was
    /// made; `None` once it's gone
    /// ([effects](../../../../docs/spec/effects.toml#tracer-flight)).
    fn span(&self, secs: f32) -> Option<[f32; 2]> {
        let distance = self.from.distance(self.to);
        let flown = self.speed * secs;
        let tail = (flown - self.length).max(0.0);
        (tail < distance).then_some([flown.min(distance), tail])
    }

    /// Where its line is `secs` after it was made, until it's gone.
    pub(super) fn placed(&self, secs: f32) -> Option<Transform> {
        let [head, tail] = self.span(secs)?;
        let heading = (self.to - self.from).normalize_or_zero();
        Some(along(self.from + heading * head, heading, head - tail))
    }
}

/// Where a tracer flying to `to` ends: there, moved by its spread, `random` giving numbers in `0..1`
/// ([effects](../../../../docs/spec/effects.toml#tracer-spread)).
pub(super) fn spread(tracer: &VfxTracer, to: Vec3, mut random: impl FnMut() -> f32) -> Vec3 {
    let [x, y, z] = tracer.spread.map(|s| (random() * 2.0 - 1.0) * s);
    to + world(x, y, z)
}

/// Where a tracer made at `from` ends that goes the way its source faces,
/// `heading`, having been fired at `aimed`
/// ([effects](../../../../docs/spec/effects.toml#tracer-match-orientation)).
pub(super) fn ahead(tracer: &VfxTracer, from: Vec3, heading: Vec3, aimed: Vec3) -> Vec3 {
    from + heading * (from.distance(aimed) + tracer.speed)
}

/// Flies tracers on, and takes away those that have arrived or whose head
/// has gone into the fog.
pub(super) fn fly_on(
    mut commands: Commands,
    time: Res<Time>,
    fog: Res<crate::fog::Fog>,
    mut tracers: Query<(Entity, &Tracer, &mut Transform), With<Effect>>,
    anchors: Query<&Transform, Without<Effect>>,
) {
    let now = time.elapsed_secs_f64();
    for (e, tracer, mut transform) in &mut tracers {
        let Some(placed) = tracer.placed((now - tracer.made) as f32) else {
            commands.entity(e).despawn();
            continue;
        };
        let watched = match tracer.anchor.map(|a| anchors.get(a)) {
            Some(Ok(anchor)) => anchor.translation,
            _ => placed.translation,
        };
        if fog.at(map_point(watched)) != tgsim::Seen::Visible {
            commands.entity(e).despawn();
            continue;
        }
        *transform = placed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracer(distance: f32) -> Tracer {
        Tracer {
            from: Vec3::new(1.0, 2.0, 3.0),
            to: Vec3::new(1.0 + distance, 2.0, 3.0),
            speed: 100.0,
            length: 2.0,
            made: 0.0,
            anchor: None,
        }
    }

    #[test]
    fn a_tracer_grows_from_the_muzzle_flies_and_shrinks_into_its_end() {
        let spans = |distance, secs, want: Option<[f32; 2]>| {
            let near = match (tracer(distance).span(secs), want) {
                (Some(a), Some(b)) => (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3,
                (a, b) => a.is_none() && b.is_none(),
            };
            assert!(near, "{distance} {secs}");
        };
        spans(20.0, 0.01, Some([1.0, 0.0]));
        spans(20.0, 0.1, Some([10.0, 8.0]));
        spans(20.0, 0.21, Some([20.0, 19.0]));
        spans(20.0, 0.2201, None);
        // Too short a flight for its whole length.
        spans(1.0, 0.015, Some([1.0, 0.0]));
        spans(0.0, 0.0, None);
    }

    #[test]
    fn a_tracers_line_lies_back_from_its_head() {
        let t = tracer(20.0).placed(0.1).expect("still flying");
        assert!(t.translation.distance(Vec3::new(11.0, 2.0, 3.0)) < 1e-3);
        let tail = t.transform_point(Vec3::NEG_Z);
        assert!(tail.distance(Vec3::new(9.0, 2.0, 3.0)) < 1e-3);
    }

    #[test]
    fn a_tracer_ends_within_its_spread_or_past_what_its_plane_faces() {
        let mut shown = VfxTracer {
            colour: [1.0; 3],
            speed: 200.0,
            length: 5.0,
            spread: [1.0, 2.0, 3.0],
            match_orientation: false,
        };
        let to = Vec3::new(5.0, 0.0, 0.0);
        assert_eq!(spread(&shown, to, || 1.0), to + world(1.0, 2.0, 3.0));
        assert_eq!(spread(&shown, to, || 0.5), to);
        shown.spread = [0.0; 3];
        assert_eq!(spread(&shown, to, || 1.0), to);
        let end = ahead(&shown, Vec3::ZERO, Vec3::NEG_Y, to);
        assert_eq!(end, Vec3::new(0.0, -205.0, 0.0));
    }
}
