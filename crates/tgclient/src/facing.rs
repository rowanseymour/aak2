//! Dragging out the way a move, guard or run on a place is to face: such an
//! order isn't given when the button goes down, but when it's let go,
//! facing along the drag, or with no facing for a click.

use bevy::prelude::*;

use crate::actions::{Aim, Page};
use crate::pointing::{Pointer, Pointing};
use crate::{Loaded, Local, Orders, Sim};

/// How far a drag has to go before it gives a facing.
const TURNING: f32 = 1.0;

/// An order on a place pressed down and not yet let go.
#[derive(Resource, Default)]
pub struct Dragging(pub Option<Drag>);

#[derive(Clone, Debug)]
pub struct Drag {
    /// The button held.
    pub button: MouseButton,
    /// Where on the map it went down.
    pub at: [f32; 2],
    pub aim: Aim,
    /// The organizations given it.
    pub given: Vec<usize>,
}

/// Whether `aim` on a place takes a facing dragged out.
pub(crate) fn takes_facing(aim: Aim) -> bool {
    matches!(aim, Aim::Move | Aim::Guard | Aim::Run)
}

/// The way an order pressed down at `at` and let go at `to` faces: along
/// the drag, or none for one too short.
pub(crate) fn dragged(at: [f32; 2], to: [f32; 2]) -> Option<[f32; 2]> {
    let way = [to[0] - at[0], to[1] - at[1]];
    let length = way[0].hypot(way[1]);
    (length >= TURNING).then_some([way[0] / length, way[1] / length])
}

/// Gives the order being dragged out once its button's let go, facing
/// along the drag. Aiming called off drops it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn let_go(
    (buttons, keys): (Res<ButtonInput<MouseButton>>, Res<ButtonInput<KeyCode>>),
    pointer: Pointer,
    loaded: Res<Loaded>,
    local: Res<Local>,
    (looks, groups): (
        Res<crate::waypoints::Looks>,
        Res<crate::control_groups::ControlGroups>,
    ),
    sim: Res<Sim>,
    mut orders: ResMut<Orders>,
    mut page: ResMut<Page>,
    mut dragging: ResMut<Dragging>,
    time: Res<Time>,
    mut sounds: ResMut<crate::sound::Sounds>,
) {
    let Some(drag) = dragging.0.as_ref() else {
        return;
    };
    let aiming = *page == Page::Aiming(drag.aim);
    if drag.button == MouseButton::Left && !aiming {
        dragging.0 = None;
        return;
    }
    if !buttons.just_released(drag.button) {
        if !buttons.pressed(drag.button) {
            dragging.0 = None;
        }
        return;
    }
    let Some(drag) = dragging.0.take() else {
        return;
    };
    let Some(player) = local.0 else {
        return;
    };
    let to = pointer.at(&loaded.map.ground).and_then(Pointing::ground);
    let facing = to.and_then(|to| dragged(drag.at, to));
    crate::commanding::acknowledge(
        &sim.0,
        Some(&loaded.map.ground),
        &mut sounds,
        &time,
        player,
        &drag.given,
    );
    orders.queue(crate::commanding::queuing(&keys));
    groups.gather(&mut orders, player, &drag.given);
    crate::commanding::send(
        &sim.0,
        &mut orders,
        player,
        &drag.given,
        (drag.at, facing),
        (drag.aim, looks.together(drag.aim)),
        loaded.map.ground.size(),
    );
    if aiming {
        *page = Page::Orders;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_faces_the_order_along_it_and_a_short_one_doesnt() {
        assert_eq!(dragged([5.0, 5.0], [5.0, 9.0]), Some([0.0, 1.0]));
        assert_eq!(dragged([5.0, 5.0], [2.0, 5.0]), Some([-1.0, 0.0]));
        assert_eq!(dragged([5.0, 5.0], [5.5, 5.0]), None);
    }

    #[test]
    fn only_moves_guards_and_runs_take_a_facing() {
        assert!(takes_facing(Aim::Move) && takes_facing(Aim::Guard) && takes_facing(Aim::Run));
        assert!(!takes_facing(Aim::Attack) && !takes_facing(Aim::Explore));
    }
}
