//! Selecting what's yours and sending it where the player clicks.

use bevy::prelude::*;
use bevy::ui::RelativeCursorPosition;
use tgrender::space::world;
use tgsim::World;

use crate::deliveries::Flights;
use crate::marks::SelectionBox;
use crate::orders::Orders;
use crate::pointing::GroundCursor;
use crate::ui_scale::place_on_map;
use crate::{
    Drawn, Focus, Loaded, Local, Selection, Sim, actions, banners, control_groups, fog, minimap,
    selection, sound, ui, waypoints,
};

/// Plays the callout of an organization of the player's newly added to the
/// selection: others' are selected in silence.
pub(crate) fn selection_sounds(
    selection: Res<Selection>,
    sim: Res<Sim>,
    local: Res<Local>,
    time: Res<Time>,
    loaded: Option<Res<Loaded>>,
    mut sounds: ResMut<sound::Sounds>,
    mut before: bevy::prelude::Local<Vec<usize>>,
) {
    if !selection.is_changed() {
        return;
    }
    let selected = selection.organizations();
    let fresh = selected.iter().find(|r| !before.contains(r));
    if let Some(&r) = fresh.filter(|&&r| Some(sim.0.organizations[r].owner) == local.0) {
        let organization = &sim.0.organizations[r];
        let ground = loaded.as_ref().map(|l| &l.map.ground);
        let at = regiment_heard_at(&sim.0, ground, r);
        sounds.reply(
            &time,
            organization.template.as_str(),
            |a| &a.selected,
            at,
            organization.owner,
        );
    }
    before.clear();
    before.extend_from_slice(selected);
}

/// Lets go of what the player can no longer see of others' things, of
/// a building that's fallen or packed up, and of a flare that's gone.
/// Whose it is doesn't matter: a
/// building captured while selected stays selected.
pub(crate) fn keep_selection(
    sim: Res<Sim>,
    fog: Res<fog::Fog>,
    local: Res<Local>,
    mut selection: ResMut<Selection>,
) {
    let sim = &sim.0;
    let kept = match *selection {
        Selection::Nothing => true,
        Selection::Organizations(ref rs) => rs.iter().all(|&r| fog.shows_organization(sim, r)),
        // The game keeps a building that drops into the fog as its
        // remembered picture, but the display would show it as it is now,
        // so it goes.
        Selection::Building(b) => {
            sim.buildings[b].standing() && fog.building(b) == fog::Look::Shown
        }
        Selection::Flare(id) => sim
            .flare(id)
            .is_some_and(|f| local.0.is_none_or(|p| sim.sees_flare(p, f))),
    };
    if !kept {
        match *selection {
            Selection::Organizations(_) => {
                selection.retain_organizations(|&r| fog.shows_organization(sim, r))
            }
            _ => selection.clear(),
        }
    }
}

/// Left click selects what's under the cursor, whoever's it is, and
/// dragging what the box covers, by [`selection`]'s rules; with Shift or
/// Ctrl held, a click adds to the selection or takes back out what's in it,
/// and a box adds to it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn select(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    pointer: GroundCursor,
    minimap: Query<&RelativeCursorPosition, With<minimap::MinimapView>>,
    panels: ui::Panels,
    (loaded, drawn): (Res<Loaded>, Res<Drawn>),
    local: Res<Local>,
    focus: Res<Focus>,
    (sim, scenery, fog): (Res<Sim>, Res<banners::Scenery>, Res<fog::Fog>),
    (flights, placed): (
        Res<Flights>,
        Query<(&GlobalTransform, &InheritedVisibility)>,
    ),
    mut selection: ResMut<Selection>,
    mut start: bevy::prelude::Local<Option<Vec2>>,
    ui: Res<UiScale>,
    mut shown: Single<(&mut Node, &mut Visibility), With<SelectionBox>>,
) {
    // How far the cursor goes before a click becomes a drag, in pixels.
    const DRAG: f32 = 4.0;
    let cameras = &pointer.cameras;
    let at = pointer.on_screen(&loaded.map.ground);
    let view = (cameras.single().ok()).and_then(|(c, ..)| c.logical_viewport_rect());
    // The view may be cut narrower than the window: a drag starts in it and
    // stays within it. The driver's clicks name what they land on, wherever
    // it's drawn, and never drag a box.
    let cursor = match pointer.driven() {
        true => Some(Vec2::ZERO),
        false => at.map(|at| view.map_or(at, |v| at.clamp(v.min, v.max))),
    };
    if buttons.just_pressed(MouseButton::Left)
        && minimap::pointer_away(minimap)
        && ui::pointer_away(panels)
        && (pointer.driven() || at.zip(view).is_none_or(|(at, v)| v.contains(at)))
    {
        *start = cursor;
    }
    let released = buttons.just_released(MouseButton::Left);
    // Presses can end unseen, such as while the pause menu is up.
    if !released && !buttons.pressed(MouseButton::Left) {
        *start = None;
    }
    let dragged = start
        .zip(cursor)
        .map(|(a, b)| Rect::from_corners(a, b))
        .filter(|r| r.size().max_element() > DRAG);
    let (node, visibility) = &mut *shown;
    match dragged.filter(|_| !released) {
        Some(r) => {
            place_on_map(node, r.min, r.size(), &ui);
            visibility.set_if_neq(Visibility::Inherited);
        }
        None => {
            visibility.set_if_neq(Visibility::Hidden);
        }
    }
    if !released || start.take().is_none() {
        return;
    }
    let sim = &sim.0;
    let rank = |t| selection::rank(sim, local.0, t);
    let adding = queuing(&keys);
    // Written even where it's left as it was: selecting what's selected
    // again turns the display back.
    let selection = &mut *selection;
    let Some(rect) = dragged else {
        let thing = match *focus {
            Focus::Organization(r) if !sim.destroyed(r) && !scenery.unpickable(sim, r) => {
                Some(selection::Thing::Organization(r))
            }
            Focus::Building(b) if sim.buildings[b].standing() => {
                Some(selection::picked(sim, selection::Thing::Building(b)))
            }
            Focus::Flare(id) if sim.flare(id).is_some() => Some(selection::Thing::Flare(id)),
            _ => None,
        };
        match (thing, adding) {
            (Some(thing), true) => selection.toggle(rank, thing),
            (Some(thing), false) => selection.replace(thing),
            (None, true) => {}
            (None, false) => selection.clear(),
        }
        return;
    };
    let Ok((camera, transform, _)) = cameras.single() else {
        return;
    };
    let ground = &loaded.map.ground;
    let drawn_at = |at: [f32; 2], z: f32| {
        camera
            .world_to_viewport(transform, world(at[0], at[1], z))
            .ok()
    };
    let unit_at = |u: usize| {
        let unit = &sim.units[u];
        let z = ground.stand_at(drawn.0.footing(unit.template.as_str()), unit.position);
        drawn_at(unit.position, z)
    };
    let mut inside: Vec<(selection::Thing, Vec2)> = (0..sim.organizations.len())
        .filter(|&r| !scenery.unpickable(sim, r) && !sim.flown(r))
        .filter_map(|r| {
            let at = (sim.survivors(r))
                .filter(|&u| fog.shows_unit(u))
                .filter_map(unit_at)
                .find(|&p| rect.contains(p))?;
            Some((selection::Thing::Organization(r), at))
        })
        .collect();
    for (b, building) in sim.buildings.iter().enumerate() {
        let seen = building.standing() && fog.building(b) == fog::Look::Shown;
        let at = drawn_at(building.position, ground.height_at(building.position));
        let Some(at) = at.filter(|&p| seen && rect.contains(p)) else {
            continue;
        };
        // A city once, however many of its buildings the box covers.
        let thing = selection::picked(sim, selection::Thing::Building(b));
        if !inside.iter().any(|&(t, _)| t == thing) {
            inside.push((thing, at));
        }
    }
    // A plane is taken in where it's drawn, up in the air, by any of its
    // picture ([deliveries#plane-picked-in-the-air]).
    //
    // [deliveries#plane-picked-in-the-air]: ../../../docs/spec/deliveries.toml
    for (r, at, reach) in flights.planes_shown(sim, &placed) {
        let Ok(middle) = camera.world_to_viewport(transform, at) else {
            continue;
        };
        let rim = camera.world_to_viewport(transform, at + transform.right() * reach);
        let across = rim.map_or(0.0, |p| p.distance(middle));
        let nearest = middle.clamp(rect.min, rect.max);
        if nearest.distance(middle) <= across {
            inside.push((selection::Thing::Organization(r), middle));
        }
    }
    for f in &sim.flares {
        let seen = local.0.is_none_or(|p| sim.sees_flare(p, f));
        let drawn = crate::flares::drawn_at(sim, ground, f);
        let at = camera.world_to_viewport(transform, drawn).ok();
        if let Some(at) = at.filter(|&p| seen && rect.contains(p)) {
            inside.push((selection::Thing::Flare(f.id), at));
        }
    }
    if !adding {
        selection.clear();
    }
    // Nearest the middle of what's selected, else of the box.
    let held: Vec<Vec2> = (selection.organizations().iter())
        .filter_map(|&r| sim.survivors(r).find_map(unit_at))
        .collect();
    let middle = match held.len() {
        0 => rect.center(),
        n => held.iter().sum::<Vec2>() / n as f32,
    };
    selection.boxed(rank, inside, middle);
}

/// Whether Shift or Ctrl is held: a click on the map then adds to the
/// selection, or queues the order it gives.
pub(crate) fn queuing(keys: &ButtonInput<KeyCode>) -> bool {
    keys.any_pressed([
        KeyCode::ShiftLeft,
        KeyCode::ShiftRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ])
}

/// Whether Alt is held: a right click then gives only the one command the
/// data names for it.
pub(crate) fn alt(keys: &ButtonInput<KeyCode>) -> bool {
    keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight])
}

/// Right click sends the selected organizations where it points, each keeping
/// its place relative to the rest, or after the enemy organization it's on,
/// those that can't fight it going there instead; with Shift or Ctrl held,
/// after what they've been told already. On the ground, the move waits for
/// the button to be let go, facing along any drag ([`crate::facing`]).
/// With a building that commissions selected, it sets its rally point
/// there. A click narrowed to one command, by Alt or the swap setting, is
/// [`actions::narrowed_right_click`]'s.
#[allow(clippy::too_many_arguments)]
pub(crate) fn command(
    (buttons, keys): (Res<ButtonInput<MouseButton>>, Res<ButtonInput<KeyCode>>),
    cursor: GroundCursor,
    loaded: Res<Loaded>,
    local: Res<Local>,
    focus: Res<Focus>,
    (looks, menus): (Res<waypoints::Looks>, Res<actions::Looks>),
    sim: Res<Sim>,
    mut orders: ResMut<Orders>,
    selection: Res<Selection>,
    (groups, mut dragging): (
        Res<control_groups::ControlGroups>,
        ResMut<crate::facing::Dragging>,
    ),
    time: Res<Time>,
    mut sounds: ResMut<sound::Sounds>,
) {
    let Some(player) = local.0 else {
        return;
    };
    // Others' things take no orders.
    if !buttons.just_pressed(MouseButton::Right)
        || !selection::commanded(&sim.0, local.0, &selection)
        || menus.narrowed(alt(&keys)).is_some()
    {
        return;
    }
    let ground = &loaded.map.ground;
    let Some(point) = cursor.at(ground) else {
        return;
    };
    let selected = selection.organizations();
    if selected.is_empty() {
        // Buildings that don't commission have no rally point to set.
        if let Some(b) = selection.building() {
            let rally = tgsim::Command::Rally {
                building: b,
                at: Some(point),
            };
            let _ = orders.give(&sim.0, player, rally);
        }
        return;
    }
    if *focus == Focus::Nothing {
        dragging.0 = Some(crate::facing::Drag {
            button: MouseButton::Right,
            at: point,
            aim: actions::Aim::Move,
            given: selected.to_vec(),
        });
        return;
    }
    acknowledge(
        &sim.0,
        Some(&loaded.map.ground),
        &mut sounds,
        &time,
        player,
        selected,
    );
    orders.queue(queuing(&keys));
    groups.gather(&mut orders, player, selected);
    let (moving, point) = onto(&sim.0, &mut orders, player, selected, *focus, point, true);
    let aim = actions::Aim::Move;
    let together = (aim, looks.together(aim));
    send(
        &sim.0,
        &mut orders,
        player,
        &moving,
        (point, None),
        together,
        ground.size(),
    );
}

/// Moves organizations onto what's at `focus`: a flare, following what
/// it's on until it goes, or onto any thing, which for an enemy is an
/// attack, those that can `repair` it repairing it instead if it's their
/// side's or an ally's. Returns those left to go to a place, and the
/// place: the flare's, or else `point`.
pub(crate) fn onto(
    sim: &World,
    orders: &mut Orders,
    player: u32,
    organizations: &[usize],
    focus: Focus,
    point: [f32; 2],
    repair: bool,
) -> (Vec<usize>, [f32; 2]) {
    if let Focus::Flare(id) = focus
        && let Some(flare) = sim.flare(id)
    {
        let (_, rest) = give_each(sim, orders, player, organizations, |r| {
            tgsim::Command::MoveOntoFlare {
                organization: r,
                flare: id,
            }
        });
        return (rest, sim.flare_position(flare));
    }
    let mut moving = organizations.to_vec();
    if let Some(piece) = focus.piece() {
        // A site is worked on too, though the Repair cursor refuses one
        // ([commands#right-click-repair]).
        //
        // [commands#right-click-repair]: ../../../docs/spec/commands.toml
        if repair && sim.sides.friendly(player, sim.piece_owner(piece)) {
            (_, moving) = give_each(sim, orders, player, &moving, |r| tgsim::Command::Repair {
                organization: r,
                piece,
            });
        }
        (_, moving) = approach(sim, orders, player, &moving, piece);
    }
    (moving, point)
}

/// Moves organizations onto `piece`. Returns those that went and those
/// that can't.
fn approach(
    sim: &World,
    orders: &mut Orders,
    player: u32,
    organizations: &[usize],
    piece: tgsim::Piece,
) -> (Vec<usize>, Vec<usize>) {
    give_each(sim, orders, player, organizations, |r| {
        tgsim::Command::MoveOnto {
            organization: r,
            piece,
        }
    })
}

/// Sends organizations after the enemy `enemy`. Returns those that went
/// and those that can't.
pub(crate) fn pursue(
    sim: &World,
    orders: &mut Orders,
    player: u32,
    organizations: &[usize],
    enemy: tgsim::Piece,
) -> (Vec<usize>, Vec<usize>) {
    give_each(sim, orders, player, organizations, |r| {
        tgsim::Command::Pursue {
            organization: r,
            enemy,
            unit: None,
        }
    })
}

/// Orders each of `organizations` to attack `enemy`, those with nothing
/// for it moving onto it instead, to follow it without attacking, as long
/// as one of them can attack it. Returns whether one could.
pub(crate) fn attack_enemy(
    sim: &World,
    orders: &mut Orders,
    player: u32,
    organizations: &[usize],
    enemy: tgsim::Piece,
) -> bool {
    let (pursuing, rest) = pursue(sim, orders, player, organizations, enemy);
    if pursuing.is_empty() {
        return false;
    }
    let onto = |r| tgsim::Command::MoveOnto {
        organization: r,
        piece: enemy,
    };
    give_each(sim, orders, player, &rest, onto);
    true
}

/// Gives each organization the command `command` makes for it. Returns
/// those that took it and those that didn't.
pub(crate) fn give_each(
    sim: &World,
    orders: &mut Orders,
    player: u32,
    organizations: &[usize],
    command: impl Fn(usize) -> tgsim::Command,
) -> (Vec<usize>, Vec<usize>) {
    (organizations.iter()).partition(|&&r| orders.give(sim, player, command(r)).is_ok())
}

/// Where the regiment at `r` answers from: on the map's `ground` where
/// there is one.
fn regiment_heard_at(sim: &World, ground: Option<&tgmap::Ground>, r: usize) -> sound::Spot {
    match ground {
        Some(ground) => sound::Spot::regiment(sim, ground, r),
        None => sim.centre(r).into(),
    }
}

/// Plays the first of the organizations answering an order.
pub(crate) fn acknowledge(
    sim: &World,
    ground: Option<&tgmap::Ground>,
    sounds: &mut sound::Sounds,
    time: &Time,
    player: u32,
    organizations: &[usize],
) {
    if let Some(&first) = organizations.first() {
        let template = &sim.organizations[first].template;
        sounds.reply(
            time,
            template.as_str(),
            |a| &a.commanded,
            regiment_heard_at(sim, ground, first),
            player,
        );
    }
}

/// Where each of `organizations` goes for an order at `[px, py]` on a map
/// `size` across: the point plus its own position's offset from the
/// average of theirs, cut to the rules' group zone range at most, so they
/// keep roughly how they stood.
pub(crate) fn spread(
    sim: &World,
    organizations: &[usize],
    [px, py]: [f32; 2],
    size: f32,
) -> Vec<[f32; 2]> {
    let centres: Vec<[f32; 2]> = (organizations.iter())
        .map(|&r| sim.regiment_position(r))
        .collect();
    let n = centres.len() as f32;
    let [cx, cy] = centres
        .iter()
        .fold([0.0, 0.0], |[x, y], [a, b]| [x + a / n, y + b / n]);
    let most = sim.group_zone_range_min();
    (centres.into_iter())
        .map(|[x, y]| {
            let [dx, dy] = [x - cx, y - cy];
            let length = dx.hypot(dy);
            let cut = match length > most {
                true => most / length,
                false => 1.0,
            };
            [
                (px + dx * cut).clamp(0.0, size),
                (py + dy * cut).clamp(0.0, size),
            ]
        })
        .collect()
}

/// Gives organizations an order at a point, each keeping its place relative to
/// the rest within a map `size` across, unless they all go `together` to
/// the point itself, as a group's do; an order that takes a facing turns
/// to `facing` once there.
pub(crate) fn send(
    sim: &World,
    orders: &mut Orders,
    player: u32,
    organizations: &[usize],
    ([px, py], facing): ([f32; 2], Option<[f32; 2]>),
    (aim, together): (actions::Aim, bool),
    size: f32,
) {
    // A group's regiments are sent to the one point, each to take its
    // place in the group round it.
    // An unpack has no place round its point, each truck needing its own spot.
    let targets = match together || (orders.gathering() && aim != actions::Aim::Unpack) {
        true => vec![[px, py]; organizations.len()],
        false => spread(sim, organizations, [px, py], size),
    };
    for (&organization, to) in organizations.iter().zip(targets) {
        let command = match aim {
            actions::Aim::Move => tgsim::Command::Move {
                organization,
                to,
                facing,
            },
            actions::Aim::Attack => tgsim::Command::Attack { organization, to },
            actions::Aim::Bombard => tgsim::Command::Bombard {
                organization,
                target: tgsim::Shelled::Place(to),
            },
            actions::Aim::Run => tgsim::Command::Run {
                organization,
                to,
                facing,
            },
            actions::Aim::Guard => tgsim::Command::Guard {
                organization,
                to,
                facing,
            },
            actions::Aim::Explore => tgsim::Command::Explore { organization, to },
            actions::Aim::Unpack => tgsim::Command::Unpack {
                organization,
                at: (sim.organizations[organization].unpacks.as_ref())
                    .map_or(to, |u| sim.place_preview(&u.building, to)),
                facing: actions::UNPACK_FACING,
            },
            // Given on a thing.
            actions::Aim::Repair => continue,
        };
        let _ = orders.give(sim, player, command);
    }
}

pub(crate) fn choose_formation(
    keys: Res<ButtonInput<KeyCode>>,
    selection: Res<Selection>,
    local: Res<Local>,
    sim: Res<Sim>,
    mut orders: ResMut<Orders>,
) {
    const KEYS: [KeyCode; 9] = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    // The digits alone are the control groups'.
    let (Some(f), Some(player), true) = (
        KEYS.iter().position(|&k| keys.just_pressed(k)),
        local.0,
        alt(&keys),
    ) else {
        return;
    };
    crate::formations::give_formation(
        &sim.0,
        &mut orders,
        player,
        selection.organizations(),
        |offered| (f < offered.len()).then_some(f),
    );
}

/// Whether `piece` is a building site, which the Repair cursor won't
/// take, though a right click does.
pub(crate) fn site(sim: &World, piece: tgsim::Piece) -> bool {
    matches!(piece, tgsim::Piece::Building(b) if sim.buildings[b].constructing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_onto_an_enemy_goes_after_it_and_onto_the_ground_leaves_a_place() {
        let sim = crate::orders::testing::fresh();
        let mut orders = Orders::hosting(Default::default(), sim.clone(), Some(1), "Player");
        let point = [30.0, 30.0];
        let (rest, at) = onto(
            &sim,
            &mut orders,
            1,
            &[0],
            Focus::Organization(1),
            point,
            false,
        );
        assert!(rest.is_empty(), "it pursues");
        assert_eq!(at, point);
        let (rest, at) = onto(&sim, &mut orders, 1, &[0], Focus::Nothing, point, false);
        assert_eq!((rest, at), (vec![0], point));
    }

    /// What a right click by player 1's engineers has them do to a damaged
    /// building of `owner`'s, player 3 being neutral, `constructing` or not.
    fn right_clicked(owner: u32, constructing: bool) -> tgsim::World {
        let mut sim = crate::orders::testing::damaged_building(owner);
        sim.buildings[0].constructing = constructing;
        let mut orders = Orders::hosting(Default::default(), sim.clone(), Some(1), "Player");
        let on = Focus::Building(0);
        let (rest, _) = onto(&sim, &mut orders, 1, &[0], on, [20.0, 20.0], true);
        assert!(rest.is_empty());
        for _ in 0..3 {
            orders.step(&mut sim);
        }
        sim
    }

    #[test]
    fn a_right_click_repairs_its_own_sides_buildings_and_sites_but_moves_to_a_neutrals() {
        // `commands#right-click-repair`
        let building = Some(tgsim::Piece::Building(0));
        for constructing in [false, true] {
            let sim = right_clicked(1, constructing);
            assert_eq!(sim.organizations[0].task.mending, building);
            let sim = right_clicked(3, constructing);
            assert_eq!(sim.organizations[0].task.mending, None);
            assert!(sim.underway(0), "it moves there");
        }
    }

    #[test]
    fn attackers_with_nothing_for_an_enemy_move_onto_it_as_long_as_one_can_attack() {
        // Player 1's organizations 0 and 2 against player 2's 1.
        let mut sim = crate::orders::testing::fresh_of(Default::default(), &[1, 2, 1]);
        let enemy = tgsim::Piece::Organization(1);
        let mut orders = Orders::hosting(Default::default(), sim.clone(), Some(1), "Player");
        // Neither can attack it, so neither is sent anywhere.
        sim.units[1].fighter = Some(tgdata::Fighter {
            health: 1.0,
            ..Default::default()
        });
        assert!(!attack_enemy(&sim, &mut orders, 1, &[0, 2], enemy));
        sim.units[0].fighter = Some(tgdata::Fighter {
            weapons: vec![tgdata::Weapon {
                range: 10.0,
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut orders = Orders::hosting(Default::default(), sim.clone(), Some(1), "Player");
        assert!(attack_enemy(&sim, &mut orders, 1, &[0, 2], enemy));
        for _ in 0..3 {
            orders.step(&mut sim);
        }
        assert_eq!(sim.organizations[0].order, tgsim::Order::Pursue(enemy));
        assert_eq!(sim.organizations[2].task.follow, Some(enemy));
    }

    #[test]
    fn organizations_spread_round_a_point_as_they_stand_round_their_centre() {
        let sim = crate::orders::testing::fresh();
        // At 10,10 and 10,20.
        let spots = spread(&sim, &[0, 1], [30.0, 30.0], 100.0);
        assert_eq!(spots, [[30.0, 25.0], [30.0, 35.0]]);
        // Kept on the map.
        let spots = spread(&sim, &[0, 1], [30.0, 2.0], 100.0);
        assert_eq!(spots, [[30.0, 0.0], [30.0, 7.0]]);
    }

    #[test]
    fn organizations_spread_by_their_own_positions_not_their_members() {
        let mut sim = crate::orders::testing::fresh();
        // Its members off to one side of the first's position.
        for u in sim.organizations[0].units.clone() {
            sim.units[u].position[0] += 5.0;
        }
        let spots = spread(&sim, &[0, 1], [30.0, 30.0], 100.0);
        assert_eq!(spots, [[30.0, 25.0], [30.0, 35.0]]);
    }

    #[test]
    fn organizations_far_apart_are_pulled_in_to_the_group_zone_range() {
        let sim = crate::orders::testing::fresh_by(tgsim::Rules {
            group_zone_range_min: 3.0,
            ..Default::default()
        });
        // 10 apart, so 5 each from their centre: cut to 3.
        let spots = spread(&sim, &[0, 1], [30.0, 30.0], 100.0);
        assert_eq!(spots, [[30.0, 27.0], [30.0, 33.0]]);
    }
}
