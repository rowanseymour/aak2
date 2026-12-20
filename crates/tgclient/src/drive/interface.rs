//! The window and the interface around a match: screenshots, pressing
//! buttons and keys, clicking the map, and pausing.

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::time::Real;
use tgrender::shot::Taken;

use crate::{Orders, Screen};
use tgsim::Action;

use super::Refused;
use super::play::barred;
use super::{Driver, SETTLE_FRAMES};

/// Saves what the window shows to `path`, which the next request waits for.
pub(super) fn screenshot(world: &mut World, path: &str) {
    let path = std::path::PathBuf::from(path);
    // A windowless run draws to an image, which is saved once it's settled.
    if !tgrender::shot::take(world, path.clone()) {
        world.spawn(Screenshot::primary_window()).observe(
            move |captured: On<ScreenshotCaptured>, mut commands: Commands| {
                let saved = tgrender::shot::save(&captured.image, &path)
                    .map(|_| path.clone())
                    .map_err(|e| format!("{}: {e}", path.display()));
                commands.trigger(Taken(saved));
            },
        );
    }
    let now = world.resource::<Time<Real>>().elapsed_secs_f64();
    let mut driver = world.resource_mut::<Driver>();
    driver.shots += 1;
    driver.shot_asked = now;
}

/// Says how a screenshot went, and lets the next request run.
pub(crate) fn shot_taken(taken: On<Taken>, mut driver: ResMut<Driver>) {
    let said = match &taken.0 {
        Ok(path) => format!("saved {}", path.display()),
        Err(e) => format!("screenshot: {e}"),
    };
    if let (Err(e), Some(driven)) = (&taken.0, &mut driver.driven) {
        *driven = Err(e.clone().into());
    }
    driver.say(&said);
    driver.shots = driver.shots.saturating_sub(1);
}

/// A button on screen that can be pressed, as `ui` lists it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct UiButton {
    pub(crate) id: String,
    /// The current choice of its group, or switched on.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) chosen: bool,
    /// Why it can't do anything now, if it can't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dimmed: Option<String>,
}

/// What `ui` says: the buttons on screen, in reading order, and how many
/// more have no id to press them by.
#[derive(Debug, Clone, PartialEq, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct Ui {
    pub(crate) buttons: Vec<UiButton>,
    pub(crate) unnamed: usize,
}

pub(crate) fn ui(world: &mut World) -> Ui {
    let (buttons, unnamed) = super::input::buttons(world);
    let whys = crate::actions::whys(world);
    let why = |b: &super::input::Seen| {
        let slot = world.get::<crate::actions::Slot>(b.entity)?;
        whys[slot.0].clone()
    };
    let buttons = (buttons.iter())
        .map(|b| UiButton {
            id: b.id.clone(),
            chosen: b.chosen,
            dimmed: why(b),
        })
        .collect();
    Ui { buttons, unnamed }
}

pub(super) fn drag(world: &mut World, from: &str, to: &str) -> Result<(), String> {
    super::input::drag(world, from, to)?;
    world.resource_mut::<Driver>().settling = SETTLE_FRAMES;
    Ok(())
}

pub(super) fn slide(world: &mut World, id: &str, share: f32) -> Result<(), String> {
    if !(0.0..=1.0).contains(&share) {
        return Err("a slider takes 0 to 1".into());
    }
    super::input::slide(world, id, share)?;
    world.resource_mut::<Driver>().settling = SETTLE_FRAMES;
    Ok(())
}

/// Puts the cursor on what a click is to land on, naming it rather than
/// finding it where it's drawn, so the click reaches it wherever it is,
/// and gives the click once the interface has taken in what it's over.
pub(super) fn aim(world: &mut World, click: Click) -> Result<(), Refused> {
    let (at, named) = match &click.lands {
        Lands::On(word) => {
            let sim = world
                .get_resource::<crate::Sim>()
                .ok_or(Refused::NotInMatch)?;
            let player = world.get_resource::<crate::Local>().and_then(|l| l.0);
            let at = super::play::thing_at(&sim.0, player, word)?;
            let piece = super::play::first_named(&sim.0, player, word);
            let named = match piece {
                Some(tgsim::Piece::Organization(r)) => crate::Focus::Organization(r),
                Some(tgsim::Piece::Building(b)) => crate::Focus::Building(b),
                None => return Err(format!("nothing on the map is {word}").into()),
            };
            (at, named)
        }
        Lands::Ground(at) => {
            let loaded = world
                .get_resource::<crate::Loaded>()
                .ok_or(Refused::NotInMatch)?;
            let at = super::camera::on_map(&loaded.map.ground, *at)?;
            (at, crate::Focus::Nothing)
        }
        Lands::Beside(word) => {
            let (Some(sim), Some(loaded)) = (
                world.get_resource::<crate::Sim>(),
                world.get_resource::<crate::Loaded>(),
            ) else {
                return Err(Refused::NotInMatch);
            };
            let player = world.get_resource::<crate::Local>().and_then(|l| l.0);
            let at = super::play::thing_at(&sim.0, player, word)?;
            let size = loaded.map.ground.size();
            let fog = world.get_resource::<crate::fog::Fog>();
            let at =
                beside(&sim.0, fog, size, at).ok_or(format!("no clear ground beside {word}"))?;
            (at, crate::Focus::Nothing)
        }
        Lands::Minimap { at, to } => {
            let loaded = world
                .get_resource::<crate::Loaded>()
                .ok_or(Refused::NotInMatch)?;
            for at in std::iter::once(at).chain(to) {
                super::camera::on_map(&loaded.map.ground, *at)?;
            }
            let minimap =
                (world.get_resource::<crate::minimap::Minimap>()).ok_or("there's no minimap")?;
            let across = minimap.across(*at);
            world.resource_mut::<crate::pointing::Placed>().0 = None;
            world.resource_mut::<crate::pointing::Named>().0 = None;
            world.resource_mut::<crate::pointing::OnMinimap>().0 = Some(across);
            let mut driver = world.resource_mut::<Driver>();
            driver.click = Some(click);
            driver.settling = SETTLE_FRAMES;
            return Ok(());
        }
    };
    world.resource_mut::<crate::pointing::OnMinimap>().0 = None;
    world.resource_mut::<crate::pointing::Placed>().0 = Some(at);
    world.resource_mut::<crate::pointing::Named>().0 = Some(named);
    let mut driver = world.resource_mut::<Driver>();
    driver.click = Some(click);
    driver.settling = SETTLE_FRAMES;
    Ok(())
}

/// Presses a button of the interface, by its id, with a mouse button.
pub(super) fn click_ui(
    world: &mut World,
    id: &str,
    button: MouseButton,
    keys: &[KeyCode],
) -> Result<(), Refused> {
    if !keys.is_empty() {
        return Err("a button is clicked with no keys held".into());
    }
    match button {
        MouseButton::Right => super::input::right_click(world, id)?,
        _ => super::input::click(world, id)?,
    }
    world.resource_mut::<Driver>().settling = SETTLE_FRAMES;
    Ok(())
}

/// A click `mouse` gives, and what it's to land on.
pub(super) struct Click {
    pub(super) button: MouseButton,
    pub(super) keys: Vec<KeyCode>,
    pub(super) lands: Lands,
}

/// What a click on the map is to land on.
pub(super) enum Lands {
    /// The thing a word names, by id or template.
    On(String),
    /// The ground at x y, whatever stands there.
    Ground([f32; 2]),
    /// The nearest clear ground beside the thing a word names.
    Beside(String),
    /// The minimap, where it draws x y, dragged across it to `to` if
    /// that's given.
    Minimap { at: [f32; 2], to: Option<[f32; 2]> },
}

impl Click {
    /// Presses it where the cursor is, unless the interface wouldn't take
    /// what it's to land on: a thing the player can't point at, as it's
    /// out of sight, say.
    pub(super) fn press(self, world: &mut World) -> Result<(), Refused> {
        // A panel takes the click, whatever stands on the map beneath it.
        if let Some(panel) = covered(world) {
            return Err(Refused::Covered { panel });
        }
        // The match may have ended while the screen settled.
        let (Some(&under), Some(sim)) = (
            world.get_resource::<crate::Focus>(),
            world.get_resource::<crate::Sim>(),
        ) else {
            return Err(Refused::NotInMatch);
        };
        let sim = &sim.0;
        let player = world.get_resource::<crate::Local>().and_then(|l| l.0);
        match &self.lands {
            Lands::On(word) => {
                let wanted = super::play::first_named(sim, player, word);
                if wanted.is_none() || under.piece() != wanted {
                    return Err(Refused::OutOfSight {
                        thing: word.clone(),
                    });
                }
            }
            Lands::Minimap { .. } if !on_minimap(world) => {
                return Err("the minimap isn't on screen to click".into());
            }
            _ => {}
        }
        let dragged = match &self.lands {
            Lands::Minimap { to: Some(to), .. } => {
                (world.get_resource::<crate::minimap::Minimap>()).map(|m| m.across(*to))
            }
            _ => None,
        };
        super::input::hold(world, &self.keys);
        super::input::mouse(world, self.button, bevy::input::ButtonState::Pressed);
        let mut driver = world.resource_mut::<Driver>();
        driver.dragged = dragged;
        driver.held.extend(self.keys);
        driver.held_mouse = Some(self.button);
        driver.settling = SETTLE_FRAMES;
        Ok(())
    }
}

/// What panel would take a click on the map, if one would: the display
/// panel that's up, by the button that opens it, else `None` for one under
/// the cursor.
fn covered(world: &mut World) -> Option<Option<String>> {
    use bevy::ecs::system::RunSystemOnce;
    let up = (world.get_resource::<crate::displays::Displays>()).and_then(|d| d.open());
    if let Some(panel) = up {
        return Some(Some(panel.called().to_string()));
    }
    let under = world.run_system_once(|panels: crate::ui::Panels| panels.under_cursor());
    under.unwrap_or(false).then_some(None)
}

/// Whether the cursor is on the map the minimap draws, and not on what
/// covers it.
fn on_minimap(world: &mut World) -> bool {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::ui::RelativeCursorPosition;
    let spot = world.run_system_once(
        |minimap: Option<Res<crate::minimap::Minimap>>,
         views: Query<&RelativeCursorPosition, With<crate::minimap::MinimapView>>| {
            minimap.map(|m| m.spot(&views))
        },
    );
    matches!(spot, Ok(Some(crate::minimap::Spot::At(_))))
}

/// The nearest point on a map `size` across to `at`, out from it in
/// rings, that's clear by a little of the buildings and units the player
/// sees, as they would pick ground beside something to put a thing down
/// on.
fn beside(
    sim: &tgsim::World,
    fog: Option<&crate::fog::Fog>,
    size: f32,
    at: [f32; 2],
) -> Option<[f32; 2]> {
    const GAP: f32 = 2.0;
    let clear = |p: [f32; 2]| {
        let building = sim.buildings.iter().enumerate().any(|(i, b)| {
            !b.gone()
                && fog.is_none_or(|f| f.building(i) != crate::fog::Look::Hidden)
                && match &b.obstacle {
                    Some(o) => o.distance(p) < GAP,
                    None => (b.position[0] - p[0]).hypot(b.position[1] - p[1]) < GAP,
                }
        });
        let unit = (sim.units.iter().enumerate())
            .filter(|&(i, u)| u.alive() && fog.is_none_or(|f| f.shows_unit(i)))
            .any(|(_, u)| (u.position[0] - p[0]).hypot(u.position[1] - p[1]) < GAP);
        !building && !unit
    };
    let rings = (1..=16).map(|r| r as f32 * 3.0);
    rings
        .flat_map(|r| {
            (0..8).map(move |a| {
                let a = a as f32 * std::f32::consts::FRAC_PI_4;
                [at[0] + r * a.cos(), at[1] + r * a.sin()]
            })
        })
        .filter(|&[x, y]| (0.0..=size).contains(&x) && (0.0..=size).contains(&y))
        .find(|&p| clear(p))
}

/// Presses a key as a hotkey file writes it, letting go of it a frame
/// later.
pub(super) fn key(world: &mut World, chord: &str) -> Result<(), Refused> {
    let held = super::input::press(world, chord)?;
    let mut driver = world.resource_mut::<Driver>();
    driver.held = held;
    driver.settling = SETTLE_FRAMES;
    Ok(())
}

/// Hurries on the scripted scene playing, as Escape does, holding the
/// next request until it's ended.
pub(super) fn skip_cutscene(world: &mut World) -> Result<(), String> {
    if !cutscene(world) {
        return Err("no scripted scene is playing".into());
    }
    let mut orders = playing(world)?;
    if !orders.skipping() {
        barred(&orders, &Action::Skip(true))?;
        orders.act(Action::Skip(true));
    }
    let now = world.resource::<Time<Real>>().elapsed_secs_f64();
    world.resource_mut::<Driver>().scene_since = Some(now);
    Ok(())
}

/// Whether the match is playing a scripted scene.
pub(super) fn cutscene(world: &World) -> bool {
    world
        .get_resource::<crate::Sim>()
        .is_some_and(|s| s.0.triggers.cutscene)
}

/// The match's orders, which only a match under way carries out.
fn playing(world: &mut World) -> Result<Mut<'_, Orders>, String> {
    let screen = world.get_resource::<State<Screen>>();
    if screen.is_none_or(|s| *s.get() != Screen::Match) {
        return Err("only during a match".into());
    }
    world.get_resource_mut::<Orders>().ok_or("no match".into())
}

/// Pauses the match, or plays it on.
pub(super) fn game_pause(world: &mut World, pause: bool) -> Result<(), String> {
    let mut orders = playing(world)?;
    barred(&orders, &Action::Pause(pause))?;
    orders.act(Action::Pause(pause));
    if pause && let Some(mut display) = world.get_resource_mut::<crate::displays::Displays>() {
        display.keep_paused();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_on_a_thing_the_player_cant_point_at_is_refused() {
        let mut world = World::new();
        world.insert_resource(crate::Sim(crate::orders::testing::fresh()));
        world.insert_resource(crate::Local(Some(1)));
        // What the cursor names, out of sight, leaves it over nothing.
        world.insert_resource(crate::Focus::Nothing);
        world.init_resource::<Driver>();
        let click = |on: &str| Click {
            button: MouseButton::Left,
            keys: Vec::new(),
            lands: Lands::On(on.into()),
        };
        assert_eq!(
            click("squad").press(&mut world).map_err(|e| e.to_string()),
            Err("squad can't be clicked: it's out of sight".into())
        );
        world.remove_resource::<crate::Sim>();
        assert_eq!(click("squad").press(&mut world), Err(Refused::NotInMatch));
    }

    #[test]
    fn a_click_on_the_ground_lands_whatever_stands_there() {
        let mut world = World::new();
        world.insert_resource(crate::Sim(crate::orders::testing::fresh()));
        world.insert_resource(crate::Local(Some(1)));
        world.insert_resource(crate::Focus::Nothing);
        world.init_resource::<Driver>();
        world.init_resource::<ButtonInput<MouseButton>>();
        world.init_resource::<ButtonInput<KeyCode>>();
        let click = Click {
            button: MouseButton::Left,
            keys: Vec::new(),
            lands: Lands::Ground([10.0, 20.0]),
        };
        assert_eq!(click.press(&mut world), Ok(()));
    }

    #[test]
    fn beside_is_the_nearest_ground_on_the_map_nothing_stands_on() {
        let sim = crate::orders::testing::fresh();
        // A soldier stands at 10 10, so the first try east is too near it.
        let [x, y] = beside(&sim, None, 100.0, [8.0, 10.0]).unwrap();
        let away = 3.0 * std::f32::consts::FRAC_1_SQRT_2;
        assert!((x - (8.0 + away)).abs() < 1e-4 && (y - (10.0 + away)).abs() < 1e-4);
        // Nor off the map's edge.
        assert_eq!(beside(&sim, None, 100.0, [99.0, 50.0]), Some([99.0, 53.0]));
    }

    #[test]
    fn a_click_a_panel_would_take_is_refused() {
        let mut world = World::new();
        world.insert_resource(crate::Sim(crate::orders::testing::fresh()));
        world.insert_resource(crate::Local(Some(1)));
        world.insert_resource(crate::Focus::Nothing);
        world.init_resource::<Driver>();
        world.spawn((
            crate::ui::Blocks,
            bevy::ui::RelativeCursorPosition {
                cursor_over: true,
                normalized: Some(Vec2::ZERO),
            },
            InheritedVisibility::VISIBLE,
            bevy::ui::ComputedStackIndex(1),
        ));
        for lands in [Lands::Ground([10.0, 20.0]), Lands::On("squad".into())] {
            let click = Click {
                button: MouseButton::Left,
                keys: Vec::new(),
                lands,
            };
            assert_eq!(
                click.press(&mut world),
                Err(Refused::Covered { panel: None })
            );
        }
        // A display panel that's up keeps every click off the map.
        let log = crate::displays::Displays::showing(crate::displays::Panel::MessageLog);
        world.insert_resource(log);
        let click = Click {
            button: MouseButton::Left,
            keys: Vec::new(),
            lands: Lands::Ground([10.0, 20.0]),
        };
        let refused = click.press(&mut world).unwrap_err();
        assert_eq!(
            refused.to_string(),
            "panel.messages is open over the map; close it first"
        );
    }
}
