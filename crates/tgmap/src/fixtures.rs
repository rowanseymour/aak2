//! Map records and game data for tests.

use tgck::map::Thing;
use tgdata::{Fighter, TerrainKind, Variation};

use crate::{Building, Obstacle};

/// A tile of the map's terrain `terrain`, in the body of water
/// `water_body`, 0 for none.
pub(crate) fn tile(terrain: u16, water_body: u8) -> tgck::map::Tile {
    tgck::map::Tile {
        terrain,
        water_body,
        flags: 0,
        seen_by: 0,
        padding: 0,
        unused: 0,
    }
}

/// A land terrain of `kind`.
pub(crate) fn variation(kind: TerrainKind) -> Variation {
    Variation {
        texture: String::new(),
        repeat: [8.0; 2],
        color: [0.5; 3],
        water: None,
        animation: None,
        priority: 0,
        land: true,
        naval: false,
        kind,
        group: None,
        properties: Vec::new(),
        max_slope: 0.0,
    }
}

/// A building of `template` owned by `owner` at `position`, facing -y in
/// full health, blocking as `obstacle` does.
pub(crate) fn building(
    id: u32,
    template: &str,
    owner: u32,
    position: [f32; 2],
    obstacle: Option<Obstacle>,
) -> Building {
    Building {
        id,
        template: template.into(),
        owner,
        position,
        facing: [0.0, -1.0],
        fighter: Fighter::default(),
        health: 1.0,
        zone: None,
        members: Vec::new(),
        obstacle,
        deploy: None,
        organization: None,
        awake: false,
        stockpile: 0.0,
        states: Vec::new(),
        uncommanded: false,
    }
}

/// An object at `id` metres along x owned by `kingdom`, 0 for nobody,
/// towing the object `towing` or standing as `organization`.
pub(crate) fn placed(
    id: u32,
    template: &str,
    kingdom: u32,
    towing: Option<u32>,
    organization: Option<tgck::map::Organization>,
) -> Thing {
    use tgck::map::{Actor, Component, Detail, State, Trailer};
    let trailer = Trailer {
        main_component: -1,
        required_object: None,
        old_stance: None,
        saved_group: None,
        group: None,
        map_string: None,
        map_text: None,
        towing: towing.map(|t| [t, 0]),
        number: None,
        lists: None,
        num_deploying: None,
    };
    let components = organization
        .map(Component::Organization)
        .into_iter()
        .collect();
    Thing {
        head: tgck::map::Head {
            template: template.into(),
            class: tgck::map::ACTOR,
            id,
            name: String::new(),
            created: 0.0,
            position: [id as f32, 0.0, 0.0],
            facing: [0.0, 1.0, 0.0],
            flags: 0,
        },
        placement: tgck::map::Placement {
            scale: 1.0,
            variation: -1,
            seen_by: 0,
            remembered: Vec::new(),
        },
        detail: Detail::Actor(Actor {
            version: 14,
            kingdom,
            states: 0,
            template_components: 0,
            components: 0,
            state: State::Decoded {
                components,
                trailer: Box::new(trailer),
            },
        }),
    }
}

pub(crate) fn stored_organization(layout: &str, members: Vec<Thing>) -> tgck::map::Organization {
    use tgck::map::{Organization, Position, Updatable};
    Organization {
        updatable: Updatable { version: 1, id: 0 },
        version: 10,
        layout: layout.into(),
        slots: members.iter().map(|m| m.head.template.clone()).collect(),
        positions: (0..members.len() as i32)
            .map(|index| Position {
                index,
                old: None,
                template: Some(String::new()),
                offset: [0.0, 0.0],
                replenished: Some(0.0),
            })
            .collect(),
        members,
        leader: -1,
        morale: 1.0,
        formation: 0,
        desired_formation: Some(0),
        old: None,
        fighting: None,
        level: Some(1.0),
        time: Some(0.0),
        position: Some([0.0, 0.0]),
        hq: Some(0),
        transport: Some(0),
    }
}

/// `thing` with its health a fraction `health` of its template's.
pub(crate) fn hurt(mut thing: Thing, health: f32) -> Thing {
    use tgck::map::{Body, Component, State};
    if let Some(actor) = thing.actor_mut()
        && let State::Decoded { components, .. } = &mut actor.state
    {
        components.push(Component::Body(Body {
            version: 4,
            updatable: None,
            death_time: Some(-1.0),
            health,
            sink_time: Some(0.0),
            last_damage_time: Some(0.0),
        }));
    }
    thing
}
