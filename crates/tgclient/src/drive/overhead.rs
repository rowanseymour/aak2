//! A picture of the world straight down around where the camera looks,
//! with no interface over it, [gridded](super::gridded) so that one
//! reading it can tell where things are: a [schematic](super::schematic)
//! unless asked for it rendered. A rendered one has its own camera to draw
//! it, leaving the player's where it is, and the fog darkens the ground as
//! in play.

use std::path::PathBuf;

use bevy::camera::{OrthographicProjection, RenderTarget, ScalingMode};
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use tgrender::camera::RtsCamera;
use tgrender::shot::Taken;
use tgrender::space::{self, map_point};

use super::gridded::SIDE;

/// How far across the picture is unless asked, in metres.
pub(super) const ACROSS: f32 = 100.0;
/// Frames the camera draws before its picture is taken, for the scene to
/// draw for it at all.
const FRAMES: u32 = 3;
/// Frames to wait for the picture to come back before giving up on it,
/// rather than holding the reply forever.
const GIVE_UP: u32 = 600;
/// How high above the ground the camera looks down from, which is above
/// anything on the map.
const HEIGHT: f32 = 1000.0;

/// The camera taking a picture, until it has.
#[derive(Component)]
pub(super) struct Overhead {
    file: PathBuf,
    target: Handle<Image>,
    origin: [f32; 2],
    across: f32,
    frames: u32,
}

/// How an overhead picture is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum Style {
    /// Flat colours with a key, from the match and the fog alone.
    #[default]
    Schematic,
    /// The world as it's drawn in play, for catching drawing bugs.
    Rendered,
}

/// Where a picture was taken, as its request answers, and for a
/// schematic, what it shows.
#[derive(serde::Serialize, schemars::JsonSchema)]
pub(super) struct Taking {
    /// The bottom left corner of what it shows, in metres.
    pub(super) from: [f32; 2],
    pub(super) across: f32,
    pub(super) step: f32,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub(super) shown: Option<super::schematic::Shown>,
}

/// Takes a picture `across` metres wide around where the camera looks,
/// saved to `file`. A rendered one's reply waits for it to be drawn, as
/// for a screenshot.
pub(super) fn take(
    world: &mut World,
    file: &str,
    across: f32,
    style: Style,
) -> Result<Taking, String> {
    if !(10.0..=2000.0).contains(&across) {
        return Err("across takes 10 to 2000 metres".into());
    }
    let mut cameras = world.query::<&RtsCamera>();
    let focus = cameras.single(world).map_err(|_| "no camera")?.focus;
    let [x, y] = map_point(focus);
    let origin = [x - across / 2.0, y - across / 2.0];
    if style == Style::Schematic {
        let (map, shown) = super::schematic::draw(world, origin, across)?;
        let (pixels, step) = super::gridded::grid(&map, origin, across);
        super::gridded::save(&pixels, std::path::Path::new(file))?;
        return Ok(Taking {
            from: origin,
            across,
            step,
            shown: Some(shown),
        });
    }
    let target = (world.resource_mut::<Assets<Image>>())
        .add(tgrender::shot::target(UVec2::splat(SIDE as u32)));
    let eye = Transform::from_translation(space::world(x, y, HEIGHT))
        .looking_at(space::world(x, y, 0.0), space::world(0.0, 1.0, 0.0));
    world.spawn((
        tgrender::stored::world_camera(),
        Camera {
            // Before the player's, which the interface is drawn over.
            order: -2,
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            ..default()
        },
        RenderTarget::from(target.clone()),
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::Fixed {
                width: across,
                height: across,
            },
            near: 1.0,
            far: 2.0 * HEIGHT,
            ..OrthographicProjection::default_3d()
        }),
        eye,
        Overhead {
            file: file.into(),
            target,
            origin,
            across,
            frames: 0,
        },
    ));
    super::awaiting_shot(world);
    Ok(Taking {
        from: origin,
        across,
        step: super::gridded::step(across),
        shown: None,
    })
}

/// Takes each overhead picture once its camera has drawn, then puts the
/// camera away.
pub(super) fn shoot(mut commands: Commands, mut cameras: Query<(Entity, &mut Overhead)>) {
    for (entity, mut overhead) in &mut cameras {
        overhead.frames += 1;
        if overhead.frames == GIVE_UP {
            let file = overhead.file.display();
            let said = format!("no overhead picture for {file} after {GIVE_UP} frames");
            commands.entity(entity).despawn();
            commands.trigger(Taken(Err(said)));
            continue;
        }
        if overhead.frames != FRAMES {
            continue;
        }
        let (file, origin, across) = (overhead.file.clone(), overhead.origin, overhead.across);
        commands
            .spawn(Screenshot::image(overhead.target.clone()))
            .observe(
                move |captured: On<ScreenshotCaptured>,
                      mut commands: Commands,
                      taking: Query<&Overhead>| {
                    // Given up on already.
                    if !taking.contains(entity) {
                        return;
                    }
                    let saved =
                        gridded(&captured.image, origin, across, &file).map(|_| file.clone());
                    commands.entity(entity).despawn();
                    commands.trigger(Taken(saved));
                },
            );
    }
}

fn gridded(
    image: &Image,
    origin: [f32; 2],
    across: f32,
    file: &std::path::Path,
) -> Result<(), String> {
    let map = image.data.as_ref().ok_or("the picture came back empty")?;
    if map.len() != SIDE * SIDE * 4 {
        return Err(format!("the picture came back {} bytes", map.len()));
    }
    let (pixels, _) = super::gridded::grid(map, origin, across);
    super::gridded::save(&pixels, file)
}

#[cfg(test)]
mod tests {
    use super::super::Driver;
    use super::*;

    #[test]
    fn a_picture_that_never_comes_back_is_given_up_on() {
        let mut app = App::new();
        app.init_resource::<Driver>()
            .add_observer(super::super::shot_taken)
            .add_systems(Update, shoot);
        app.world_mut().resource_mut::<Driver>().shots = 1;
        app.world_mut().resource_mut::<Driver>().driven = Some(Ok(serde_json::json!({})));
        // Never captured: past the frame it's asked for already.
        app.world_mut().spawn(Overhead {
            file: "lost.png".into(),
            target: Handle::default(),
            origin: [0.0; 2],
            across: ACROSS,
            frames: FRAMES,
        });
        for _ in 0..GIVE_UP {
            app.update();
        }
        let driver = app.world().resource::<Driver>();
        assert_eq!(driver.shots, 0);
        assert!(matches!(driver.driven, Some(Err(_))));
        let mut left = app.world_mut().query::<&Overhead>();
        assert_eq!(left.iter(app.world()).count(), 0);
    }
}
