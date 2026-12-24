//! What either interface draws the display's parts from: their pictures and
//! words, and which parts each mode has.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui_widgets::Button;
use tgdata::{GameData, Id};
use tgrender::overlay::BannerImages;
use tgsim::{Relation, Target, World};

use super::cards::{captain, lone};
use super::names::{building_name, named, organization_name};
use super::portrait::PORTRAIT_LIGHT;
use super::{
    Actor, Detail, EMPTY_SLOT, Fill, Looks, Mode, NEUTRAL, Pick, Place, Queued, Recruiter, Says,
    Status, cancel, centres, pick, says,
};
use crate::marks::tint;
use crate::ui::{self, Hint};
use crate::{Drawn, Leaders, Loaded, Local, Sim, TINTS, banners};

/// The picture of a template, or of a technology being researched.
pub(crate) fn picture(
    drawn: &Drawn,
    looks: &Looks,
    game: &GameData,
    (cache, images): (&mut ui::ImageCache, &mut Assets<Image>),
    template: &str,
) -> Option<Handle<Image>> {
    let path = (drawn.0.icon(template).map(str::to_string))
        .or_else(|| looks.technologies.get(&Id::from(template)).cloned())?;
    cache.get(game, images, &path)
}

/// The colour an owner's name is in, by how the player stands towards it.
pub(crate) fn owner_colour(sim: &World, local: Option<u32>, owner: u32) -> Color {
    match local.is_some_and(|p| sim.sides.relation(p, owner) == Relation::Neutral) {
        true => NEUTRAL,
        false => TINTS[tint(sim, local, owner)],
    }
}

/// The line saying whose a thing is.
pub(crate) struct Owner {
    pub name: String,
    /// What the name's in, by how the player stands towards the owner.
    pub colour: Color,
    /// The owner's gem, in its own colour whoever's looking, as the lobby
    /// marks it.
    pub gem: Option<[f32; 3]>,
}

/// What one of an HQ's places shows.
pub(crate) enum Holding {
    /// The organization at this index, with its banner.
    Organization(usize),
    /// The commission at `place` in `building`'s queue, by its picture.
    Queued {
        building: usize,
        place: usize,
        picture: Option<Handle<Image>>,
    },
    /// An organization on its way by air: its picture, and the aircraft
    /// bringing it, by index into the sim's deliveries and as the
    /// organization it's selected as.
    Flown(Option<Handle<Image>>, usize, Option<usize>),
    /// Nothing, saying so.
    Empty(String),
}

impl Holding {
    /// What the `i`th place's card does: an organization's selects it, a
    /// commission's calls it off, and the others say what they hold.
    pub(crate) fn hook(&self, card: &mut EntityCommands, name: Option<&String>) {
        if let Some(name) = name {
            card.insert(ui::called(name.clone()));
        }
        match self {
            &Holding::Organization(r) => {
                let of = says(Says::Organization(r));
                card.insert((Button, Pick(r), of, Pickable::default()))
                    .observe(pick);
                centres(card, Says::Organization(r));
            }
            &Holding::Queued {
                building, place, ..
            } => {
                let of = Says::Queued {
                    of: Recruiter::Building(building),
                    place,
                    held: true,
                };
                let queued = Queued(Recruiter::Building(building), place);
                card.insert((Button, queued, says(of), Pickable::default()))
                    .observe(cancel);
            }
            &Holding::Flown(_, d, plane) => {
                card.insert((Button, says(Says::Delivery(d)), Pickable::default()));
                if let Some(r) = plane {
                    card.insert(Pick(r)).observe(pick);
                }
                centres(card, Says::Delivery(d));
            }
            Holding::Empty(said) => {
                card.insert((Hint(said.clone()), Pickable::default()));
            }
        }
    }
}

/// What either interface's object display reads of the match and the
/// game to draw what's shown.
pub(crate) struct Shows<'a> {
    pub sim: &'a World,
    pub local: Option<u32>,
    pub leaders: &'a Leaders,
    pub gem: &'a ui::Gem,
    pub drawn: &'a Drawn,
    pub detail: &'a Detail,
    pub game: &'a GameData,
    pub looks: &'a mut Looks,
    pub banners: &'a mut BannerImages,
    pub cache: &'a mut ui::ImageCache,
    pub images: &'a mut Assets<Image>,
}

/// The resources [`Shows`] borrows, for a system that lays a display out.
#[derive(SystemParam)]
pub(crate) struct ShowsFrom<'w> {
    sim: Res<'w, Sim>,
    local: Res<'w, Local>,
    leaders: Res<'w, Leaders>,
    gem: Res<'w, ui::Gem>,
    drawn: Res<'w, Drawn>,
    loaded: Res<'w, Loaded>,
    looks: ResMut<'w, Looks>,
    banners: ResMut<'w, BannerImages>,
    cache: ResMut<'w, ui::ImageCache>,
    images: ResMut<'w, Assets<Image>>,
}

impl ShowsFrom<'_> {
    /// What a display reads to draw `detail`.
    pub(crate) fn shows<'a>(&'a mut self, detail: &'a Detail) -> Shows<'a> {
        Shows {
            sim: &self.sim.0,
            local: self.local.0,
            leaders: &self.leaders,
            gem: &self.gem,
            drawn: &self.drawn,
            detail,
            game: &self.loaded.game,
            looks: &mut self.looks,
            banners: &mut self.banners,
            cache: &mut self.cache,
            images: &mut self.images,
        }
    }
}

impl Shows<'_> {
    /// The same, borrowed for a shorter while, such as to draw a card with.
    pub(crate) fn reborrow(&mut self) -> Shows<'_> {
        Shows {
            looks: &mut *self.looks,
            banners: &mut *self.banners,
            cache: &mut *self.cache,
            images: &mut *self.images,
            ..*self
        }
    }

    pub(crate) fn picture(&mut self, template: &str) -> Option<Handle<Image>> {
        let loading = (&mut *self.cache, &mut *self.images);
        picture(self.drawn, self.looks, self.game, loading, template)
    }

    /// The picture at `path` in the game's data, for one there's a path to.
    pub(crate) fn image(&mut self, path: Option<&str>) -> Option<Handle<Image>> {
        self.cache.get(self.game, self.images, path?)
    }

    pub(crate) fn organization_name(&self, r: usize) -> String {
        let looks = &self.looks;
        organization_name(self.sim, &looks.names, &looks.strings, &looks.map, r)
    }

    pub(crate) fn building_name(&self, b: usize) -> String {
        let looks = &self.looks;
        building_name(self.sim, &looks.names, &looks.strings, &looks.map, b)
    }

    /// What `template` says of itself, if anything.
    pub(crate) fn described(&self, template: &Id) -> Option<String> {
        self.looks.listings.get(template)?.description.clone()
    }

    /// The owner line of what `owner` holds, for a side in the match.
    pub(crate) fn owner(&self, owner: u32) -> Option<Owner> {
        let player = self.sim.sides.player(owner)?;
        let name = (self.leaders).owner(player, &self.sim.sides, &self.looks.map);
        Some(Owner {
            name,
            colour: owner_colour(self.sim, self.local, owner),
            // An independent side's things show no gem.
            gem: (!player.independent).then_some(player.rgb),
        })
    }

    /// The shield icon `template` gives its defence.
    pub(crate) fn defense_icon(&mut self, template: &Id) -> Option<Handle<Image>> {
        let icon = self.defense_icon_path(template);
        self.image(icon.as_deref())
    }

    /// The path of the shield icon `template` gives its defence.
    pub(crate) fn defense_icon_path(&self, template: &Id) -> Option<String> {
        (self.looks.listings.get(template)).and_then(|l| l.defense_icon.clone())
    }

    /// The icons of the first `most` of `target`'s weapons.
    pub(crate) fn weapon_icons(
        &mut self,
        target: Target,
        most: usize,
    ) -> Vec<Option<Handle<Image>>> {
        let icons = self.weapon_icon_paths(target, most);
        (icons.iter())
            .map(|icon| self.image(icon.as_deref()))
            .collect()
    }

    /// The paths of the icons of the first `most` of `target`'s weapons.
    pub(crate) fn weapon_icon_paths(&self, target: Target, most: usize) -> Vec<Option<String>> {
        (self.sim.weapons(target).iter())
            .take(most)
            .map(|w| w.shown.icon.clone())
            .collect()
    }

    /// What scripts call each of an HQ's places, by what's in it: an
    /// organization by its id, and what's on its way, which has none yet,
    /// by its template.
    pub(crate) fn place_names(
        &self,
        places: &[Place],
        building: Option<usize>,
    ) -> Vec<Option<String>> {
        let template = |place: &Place| -> Option<&str> {
            match (*place, building) {
                (Place::Queued(n), Some(b)) => self.sim.buildings[b]
                    .queue
                    .get(n)
                    .map(|c| c.template().as_str()),
                (Place::Flown(d), _) => Some(self.sim.deliveries[d].template.as_str()),
                _ => None,
            }
        };
        let mut names = named("object.slot", places.iter().map(template));
        for (name, place) in names.iter_mut().zip(places) {
            if let Place::Organization(r) = *place {
                *name = Some(format!("object.slot.{}", self.sim.organizations[r].id));
            }
        }
        names
    }

    /// What an HQ's place shows, holding `place`, of `building`'s queue.
    pub(crate) fn held(&mut self, place: Place, building: Option<usize>) -> Holding {
        match (place, building) {
            (Place::Organization(r), _) => Holding::Organization(r),
            (Place::Queued(n), Some(b)) => {
                let queue = &self.sim.buildings[b].queue;
                let template = queue.get(n).map(|c| c.template().to_string());
                let picture = template.and_then(|t| self.picture(&t));
                Holding::Queued {
                    building: b,
                    place: n,
                    picture,
                }
            }
            (Place::Flown(d), _) => {
                let template = self.sim.deliveries[d].template.to_string();
                let picture = self.picture(&template);
                let plane = self.sim.deliveries[d].plane;
                let plane = plane.map(|u| self.sim.units[u].organization);
                Holding::Flown(picture, d, plane)
            }
            _ => Holding::Empty(self.looks.said(EMPTY_SLOT)),
        }
    }

    /// Where the organization at `r`'s banner shows in a portrait of its
    /// model, as [`BannerImages::framing`] gives it.
    ///
    /// [`BannerImages::framing`]: tgrender::overlay::BannerImages::framing
    pub(crate) fn banner_framing(&mut self, r: usize) -> Option<Rect> {
        let organization = &self.sim.organizations[r];
        let faction = self.leaders.banner(organization.owner);
        let template = organization.template.as_str();
        self.banners.framing(self.game, template, faction)
    }

    /// The organization at `r`'s banner, as it flies over it: its layers,
    /// bottom first, each in its colour, with none where it has no such
    /// layer.
    pub(crate) fn banner(&mut self, r: usize) -> [(Option<Handle<Image>>, Color); 5] {
        let (sim, game, banners, images) =
            (self.sim, self.game, &mut *self.banners, &mut *self.images);
        let organization = &sim.organizations[r];
        let [red, green, blue] = sim.sides.rgb(organization.owner);
        let template = organization.template.as_str();
        let icon = banners.icon(game, images, template);
        let shown = self.detail.banners.iter().find(|(of, ..)| *of == r);
        let (wears, lacks) = shown.map_or((None, false), |&(_, wears, lacks)| (wears, lacks));
        let faction = self.leaders.banner(organization.owner);
        let looks = banners.layers(game, images, template, faction);
        let badge =
            wears.and_then(|(hq, _)| banners::badge(sim, banners, game, images, template, hq));
        let out_of_supply = looks.out_of_supply.filter(|_| lacks);
        let lit = |c: f32| (c * PORTRAIT_LIGHT).min(1.0);
        [
            (
                looks.plate.clone(),
                Color::srgb(lit(red), lit(green), lit(blue)),
            ),
            (icon, Color::WHITE),
            (looks.frame, Color::WHITE),
            (out_of_supply, Color::WHITE),
            (badge, Color::WHITE),
        ]
    }
}

/// The parts of an object display, each drawn its interface's own way;
/// which of them show, and in what order, is the same for both.
pub(crate) trait Parts<'a> {
    fn shows(&mut self) -> &mut Shows<'a>;
    /// The name over the owner, and where it has `properties`, its icons.
    fn title(&mut self, name: String, owner: u32, properties: bool);
    /// The portrait of `template`, over a bar filled as `fill` says, both
    /// giving `of`'s tooltip, a click on the portrait showing `alone` on
    /// its own.
    fn portrait(&mut self, template: &str, fill: Option<Fill>, of: Says, alone: Option<Target>);
    /// `target`'s weapons, each its icon with its main damage by it.
    fn attacks(&mut self, target: Target);
    /// The shield, with `target`'s defence by it, whose `template` gives
    /// the icon; only called for a target with a defence.
    fn defense(&mut self, target: Target, template: &Id);
    /// What a lone thing's template says of it.
    fn description(&mut self, says: String);
    /// What `of` is commissioning.
    fn queue(&mut self, of: Recruiter);
    /// The relay at `b`'s stockpile, under its portrait.
    fn stockpile(&mut self, b: usize);
    /// The organization at `r`'s banner, between its efficiency and morale.
    fn flag(&mut self, r: usize);
    /// An HQ's places, with what `building`'s been asked for.
    fn places(&mut self, building: Option<usize>);
    /// A card for each of the organization at `r`'s units but the one
    /// the portrait stands for.
    fn units(&mut self, r: usize);
    /// A card for each of the organizations at `rs`.
    fn cards(&mut self, rs: &[usize]);
    fn formation_buttons(&mut self);
    /// What `status`'s thing counts for in its side's economy, and what
    /// it's doing.
    fn status(&mut self, status: Status);

    /// Draws what's shown in `mode`.
    fn draw(&mut self, mode: &Mode) {
        match mode {
            Mode::SimpleActor(actor)
            | Mode::Company(actor @ (Actor::Unit(..) | Actor::Flare(_))) => {
                self.simple_actor(actor)
            }
            Mode::Company(Actor::Organization(r)) => self.organization(*r),
            Mode::Company(Actor::Building(b)) => {
                let b = *b;
                // A Division HQ's building, its captain, shows on its own
                // from its portrait.
                let sim = self.shows().sim;
                let captain = sim.buildings[b].unpacked_from.filter(|&r| !lone(sim, r));
                self.structure(b, captain.map(|_| Target::Building(b)));
                // An HQ unpacked from an organization shows its banner.
                if let Some(r) = self.shows().sim.buildings[b].unpacked_from {
                    self.flag(r);
                }
                self.places(Some(b));
                self.status(Status::Building(b));
            }
            Mode::Group(rs) => {
                let shows = self.shows();
                let name = shows.organization_name(rs[0]);
                let owner = shows.sim.organizations[rs[0]].owner;
                self.title(name, owner, false);
                self.cards(rs);
            }
            Mode::Settlement => {}
        }
        if matches!(mode, Mode::Company(Actor::Organization(_)) | Mode::Group(_)) {
            self.formation_buttons();
        }
    }

    /// The simple actor display: a building with what it's commissioning,
    /// or a unit on its own.
    fn simple_actor(&mut self, actor: &Actor) {
        let sim = self.shows().sim;
        // A flare has no body, weapons or description: its name, owner
        // and model are all it shows.
        if let Actor::Flare(id) = *actor {
            if let Some(flare) = sim.flare(id) {
                let template = flare.template.clone();
                let name = (self.shows().looks.names.get(&template).cloned()).unwrap_or_default();
                self.title(name, flare.owner, true);
                self.portrait(template.as_str(), None, Says::Flare(id), None);
            }
            return;
        }
        let (target, template, own, status) = match *actor {
            Actor::Organization(r) => {
                let captain = self.heading(r);
                let unit = sim.units[captain].template.clone();
                let own = Some(&sim.organizations[r].template);
                (Target::Unit(captain), unit, own, Status::Organization(r))
            }
            Actor::Building(b) => {
                self.structure(b, None);
                let template = sim.buildings[b].template.clone();
                // Selected, an HQ's building is its organization's; a
                // Division HQ's is on its own only from its portrait.
                let status = match sim.buildings[b].unpacked_from {
                    Some(r) if !lone(sim, r) => Status::Structure(b),
                    _ => Status::Building(b),
                };
                (Target::Building(b), template, None, status)
            }
            Actor::Flare(_) => unreachable!("drawn above"),
            Actor::Unit(r, u) => {
                let shows = self.shows();
                let template = sim.units[u].template.clone();
                let name = shows
                    .looks
                    .names
                    .get(&template)
                    .cloned()
                    .unwrap_or_default();
                self.title(name, sim.organizations[r].owner, true);
                self.portrait(template.as_str(), Some(Fill::Unit(u)), Says::Unit(u), None);
                (Target::Unit(u), template, None, Status::Unit(u))
            }
        };
        self.attacks(target);
        if sim.defense(target).is_some() {
            self.defense(target, &template);
        }
        let detail = &self.shows().detail;
        match detail.recruiter.filter(|_| !detail.queued.is_empty()) {
            // What it's commissioning shows where its description would.
            Some(of) => self.queue(of),
            // An organization's template says more of it than its captain's.
            None => {
                let shows = self.shows();
                let says = own
                    .into_iter()
                    .chain([&template])
                    .find_map(|t| shows.described(t));
                if let Some(says) = says {
                    self.description(says);
                }
            }
        }
        self.status(status);
    }

    /// The organization at `r`'s name and owner, and its captain's
    /// portrait over the captain's health; gives the captain.
    fn heading(&mut self, r: usize) -> usize {
        let shows = self.shows();
        let name = shows.organization_name(r);
        let owner = shows.sim.organizations[r].owner;
        let captain = captain(shows.sim, shows.looks, r);
        let template = shows.sim.units[captain].template.clone();
        // An organization's shows its captain on its own; a lone unit's is
        // already the whole selection, so clicking it does nothing.
        let alone = (!lone(shows.sim, r)).then_some(Target::Unit(captain));
        self.title(name, owner, true);
        let of = Says::Unit(captain);
        self.portrait(template.as_str(), Some(Fill::Unit(captain)), of, alone);
        captain
    }

    /// The company display for the organization at `r`: its units, or as
    /// an HQ its places, and its banner.
    fn organization(&mut self, r: usize) {
        self.heading(r);
        let shows = self.shows();
        // An HQ shows its places where an organization shows its units.
        if !lone(shows.sim, r) && shows.detail.slots.is_empty() {
            self.units(r);
        }
        // A lone thing has this display only as an HQ, which still shows
        // its banner.
        self.flag(r);
        self.places(None);
        self.status(Status::Organization(r));
    }

    /// A building's name and owner, and its picture over its health and,
    /// for a relay, its stockpile; a click on the picture shows `alone`
    /// on its own.
    fn structure(&mut self, b: usize, alone: Option<Target>) {
        let shows = self.shows();
        let building = &shows.sim.buildings[b];
        let (template, owner) = (building.template.clone(), building.owner);
        let name = shows.building_name(b);
        let stockpile = shows.detail.stockpile;
        self.title(name, owner, true);
        self.portrait(
            template.as_str(),
            Some(Fill::Building(b)),
            Says::Building(b),
            alone,
        );
        if stockpile {
            self.stockpile(b);
        }
    }
}

/// Whether the building at `b` shows a supply stockpile bar: a relay does
/// once it's done unpacking.
pub(super) fn shows_stockpile(sim: &World, b: usize) -> bool {
    let relay = sim.supply_of(b).is_some_and(|s| s.relay);
    relay && sim.buildings[b].unpacking.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object_display::tests::unpacked_hq;

    #[test]
    fn an_hq_place_held_by_a_transport_selects_the_transport() {
        let mut app = App::new();
        let hook = |mut commands: Commands| {
            for holding in [
                Holding::Flown(None, 0, Some(3)),
                Holding::Flown(None, 1, None),
            ] {
                holding.hook(&mut commands.spawn_empty(), None);
            }
        };
        app.add_systems(Update, hook);
        app.update();
        let world = app.world_mut();
        let picks: Vec<usize> = (world.query::<&Pick>().iter(world)).map(|p| p.0).collect();
        assert_eq!(picks, [3]);
    }

    #[test]
    fn a_relay_shows_its_stockpile_once_its_unpacked() {
        let mut sim = unpacked_hq();
        assert!(shows_stockpile(&sim, 0));
        sim.buildings[0].unpacking = Some((0.0, 10.0));
        assert!(!shows_stockpile(&sim, 0));
    }
}
