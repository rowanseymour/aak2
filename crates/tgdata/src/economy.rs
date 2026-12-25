//! What sides earn and spend: the resources, each template's own cost,
//! production and upkeep, and the settings that bound them.

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::ops::{Add, AddAssign, Sub, SubAssign};
use std::sync::Arc;

use crate::strings::{glyph_image, localized};
use crate::{GameData, Id, Strings, defs, not_null, scoped};

/// The interface layout that places the resource bar's cells.
const BAR_LAYOUT: &str = "UI/Game/template_game.tgi";
/// The resource bar's template in [`BAR_LAYOUT`].
const BAR: &str = "EconomyBarWidget";
/// What the Give and Request Resources box steps by where the settings
/// don't say.
const TRANSFER_STEP: u32 = 25;

pub use defs::ResourceRole;

/// One of the resources the data defines, which costs, upkeeps and
/// production name by its id.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourceKind {
    pub id: Id,
    pub role: ResourceRole,
    /// For a limited resource, the one that provides room for it.
    pub limited_by: Option<Id>,
    /// What making up a shortfall of one unit of it costs, in stockpiled
    /// resources.
    pub purchase_cost: Amounts,
    /// What the game calls it, its id where the data names nothing.
    pub name: String,
    /// What the game says of it, where it says anything.
    pub description: Option<String>,
    /// The glyph it's drawn with, by the glyph's id.
    pub icon: Option<String>,
    /// What the font's image of that glyph is called, e.g. `MONEY`.
    pub glyph: Option<String>,
}

impl ResourceKind {
    fn new(id: &str, role: ResourceRole) -> Self {
        ResourceKind {
            id: id.into(),
            role,
            limited_by: None,
            purchase_cost: Amounts::default(),
            name: id.to_string(),
            description: None,
            icon: None,
            glyph: None,
        }
    }

    /// A resource that's stockpiled and bought with.
    pub fn stockpiled(id: &str) -> Self {
        Self::new(id, ResourceRole::Stockpiled)
    }

    /// A resource that's kept up as it's produced, a shortfall of it bought
    /// at `purchase_cost`.
    pub fn upkeep(id: &str, purchase_cost: Amounts) -> Self {
        ResourceKind {
            purchase_cost,
            ..Self::new(id, ResourceRole::Upkeep)
        }
    }

    /// A resource whose use is capped by what's produced of `by`.
    pub fn limited(id: &str, by: &str) -> Self {
        ResourceKind {
            limited_by: Some(by.into()),
            ..Self::new(id, ResourceRole::LimitedConsumed)
        }
    }
}

/// So much of each resource, by id; none of a resource it doesn't name.
#[derive(Debug, Clone, Default)]
pub struct Amounts(Vec<(Id, f32)>);

impl Amounts {
    /// How much there is of a resource.
    pub fn get(&self, kind: &str) -> f32 {
        (self.0.iter())
            .find(|(id, _)| *id == kind)
            .map_or(0.0, |&(_, a)| a)
    }

    pub fn set(&mut self, kind: &str, amount: f32) {
        *self.slot(&Id::from(kind)) = amount;
    }

    fn credit(&mut self, kind: &Id, amount: f32) {
        *self.slot(kind) += amount;
    }

    /// The amount of `kind`, added at nothing if it isn't there yet.
    fn slot(&mut self, kind: &Id) -> &mut f32 {
        let i = match self.0.iter().position(|(id, _)| id == kind) {
            Some(i) => i,
            None => {
                self.0.push((kind.clone(), 0.0));
                self.0.len() - 1
            }
        };
        &mut self.0[i].1
    }

    /// Each resource named, in the order first named.
    pub fn iter(&self) -> impl Iterator<Item = (&Id, f32)> + '_ {
        self.0.iter().map(|(id, a)| (id, *a))
    }

    /// Each resource there's any of, in the order first named.
    pub fn nonzero(&self) -> impl Iterator<Item = (&Id, f32)> + '_ {
        self.iter().filter(|&(_, a)| a != 0.0)
    }
}

/// Equal when they have as much of every resource, a resource one doesn't
/// name being none.
impl PartialEq for Amounts {
    fn eq(&self, other: &Self) -> bool {
        let covers = |a: &Self, b: &Self| a.iter().all(|(id, n)| b.get(id.as_str()) == n);
        covers(self, other) && covers(other, self)
    }
}

impl From<&defs::Resources> for Amounts {
    fn from(r: &defs::Resources) -> Self {
        let mut out = Amounts::default();
        // The lists every cost starts from give each resource a 0.
        for (kind, amount) in r.amounts().filter(|&(_, a)| a != 0.0) {
            out.credit(kind, amount);
        }
        out
    }
}

impl AddAssign<&Amounts> for Amounts {
    fn add_assign(&mut self, other: &Amounts) {
        for (kind, amount) in other.iter() {
            self.credit(kind, amount);
        }
    }
}

impl SubAssign<&Amounts> for Amounts {
    fn sub_assign(&mut self, other: &Amounts) {
        for (kind, amount) in other.iter() {
            self.credit(kind, -amount);
        }
    }
}

impl AddAssign for Amounts {
    fn add_assign(&mut self, other: Amounts) {
        *self += &other;
    }
}

impl SubAssign for Amounts {
    fn sub_assign(&mut self, other: Amounts) {
        *self -= &other;
    }
}

impl Add<&Amounts> for Amounts {
    type Output = Amounts;
    fn add(mut self, other: &Amounts) -> Amounts {
        self += other;
        self
    }
}

impl Sub<&Amounts> for Amounts {
    type Output = Amounts;
    fn sub(mut self, other: &Amounts) -> Amounts {
        self -= other;
        self
    }
}

impl Add for Amounts {
    type Output = Amounts;
    fn add(self, other: Amounts) -> Amounts {
        self + &other
    }
}

impl Sub for Amounts {
    type Output = Amounts;
    fn sub(self, other: Amounts) -> Amounts {
        self - &other
    }
}

/// A template's own economy, as its data gives it, not counting its
/// members'.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Economy {
    /// Taken once, when it's commissioned.
    pub cost: Amounts,
    /// Earned, and kept up, per minute.
    pub production: Amounts,
    pub upkeep: Amounts,
    /// Whether it earns nothing while out of supply.
    pub supply_required: bool,
}

/// What a property does to the economy of what has it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EconomyEffect {
    /// Added to the production of each thing it's on that has an economy.
    pub production: Amounts,
    /// Added to the 1 what a recruiter charges is multiplied by.
    pub recruit_cost: f32,
    /// Whether what it's on takes no upkeep.
    pub no_upkeep: bool,
    /// For a technology, the properties a thing of the side needs for it
    /// to be on it.
    pub requires: Vec<Id>,
}

fn effect(p: &defs::Property) -> Option<EconomyEffect> {
    let mut out = EconomyEffect {
        requires: crate::listed(p.required_properties.as_deref()),
        ..EconomyEffect::default()
    };
    for m in &p.modifier {
        if crate::is(&m.kind, "RESOURCE_PRODUCTION") {
            out.production += Amounts::from(m.production.as_ref().unwrap_or(&Default::default()));
        }
        if crate::is(&m.kind, "MULTIPLY") && crate::is(&m.attribute, "RECRUIT_COST") {
            out.recruit_cost += m.amount.unwrap_or(0.0);
        }
        out.no_upkeep |= crate::is(&m.modifier_flag, "NO_UPKEEP");
    }
    let does = out.production.nonzero().next().is_some() || out.recruit_cost != 0.0;
    (does || out.no_upkeep).then_some(out)
}

/// What a property needs to bear on a thing, if it makes it indispensable.
fn not_disposable(p: &defs::Property) -> Option<Vec<Id>> {
    let flag = |m: &defs::Modifier| crate::is(&m.modifier_flag, "NOT_DISPOSABLE");
    (p.modifier.iter().any(flag)).then(|| crate::listed(p.required_properties.as_deref()))
}

/// How a template supplies its side's regiments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Supply {
    /// How far around it its zone reaches.
    pub range: f32,
    /// Whether it supplies only while supplied itself, as a depot does,
    /// rather than of itself, as a Corps HQ does.
    pub relay: bool,
    /// Seconds a relay keeps going once cut off, when full.
    pub stockpile_max: f32,
}

/// How an organization template stands with supply.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Logistics {
    /// Whether it's in or out of supply at all, as an HQ's isn't.
    pub supply_used: bool,
    /// Whether it can be in supply without being attached to an HQ.
    pub detached: bool,
    /// The share of their health its members lose a second out of supply
    /// while their side can't pay its upkeep.
    pub shortfall_damage: f32,
    /// For an HQ, how many regiments it takes.
    pub attachments: Option<u32>,
    /// Whether it's recruited with every member, rather than its leader
    /// alone to be filled out by resupply.
    pub recruit_full: bool,
}

/// The settings that bound every side's economy.
#[derive(Debug, Clone, PartialEq)]
pub struct EconomyRules {
    /// The resources, in the order the data defines them.
    pub resources: Vec<ResourceKind>,
    /// The most a limiting resource provides, in total.
    pub limited_max: f32,
    /// The most a stockpile holds.
    pub stockpile_max: f32,
    /// What a stockpile starts at for sides that take the default, on maps
    /// that don't set it.
    pub stockpile_default: f32,
    /// The share of its own template's cost a building sells for.
    pub sell_factor: f32,
    /// Whether a building under siege can be sold.
    pub sell_under_siege: bool,
}

impl Default for EconomyRules {
    fn default() -> Self {
        EconomyRules {
            resources: Vec::new(),
            limited_max: f32::INFINITY,
            stockpile_max: f32::INFINITY,
            stockpile_default: 0.0,
            sell_factor: 0.0,
            sell_under_siege: true,
        }
    }
}

impl EconomyRules {
    pub fn resource(&self, id: &str) -> Option<&ResourceKind> {
        (self.resources.iter()).find(|r| r.id == *id)
    }

    /// The resources that are stockpiled, which things are bought with.
    pub fn stockpiled(&self) -> impl Iterator<Item = &Id> + '_ {
        (self.resources.iter())
            .filter(|r| r.role == ResourceRole::Stockpiled)
            .map(|r| &r.id)
    }

    /// Each limited resource with the one that provides room for it.
    pub fn limits(&self) -> impl Iterator<Item = (&Id, &Id)> + '_ {
        (self.resources.iter())
            .filter(|r| r.role == ResourceRole::LimitedConsumed)
            .filter_map(|r| Some((&r.id, r.limited_by.as_ref()?)))
    }
}

/// Whether no player commands a template's things standing alone.
fn uncommanded(t: &defs::Thing) -> bool {
    t.mover_component.is_some() && !ranks_with_regiments(t)
}

/// Whether a template unpacks, recruits or houses others.
fn ranks_with_regiments(t: &defs::Thing) -> bool {
    t.mobile_deployment_component.is_some()
        || t.recruit_component.is_some()
        || t.denizen_component.is_some()
}

impl GameData {
    /// Each template's own [`Economy`], for those that have one, by
    /// template id. A resource the data doesn't define is an error in the
    /// data, logged once and left out.
    pub fn economies(&self) -> HashMap<Id, Economy> {
        let resources = self.resources();
        let known: HashSet<&Id> = resources.iter().map(|k| &k.id).collect();
        let undefined = std::cell::RefCell::new(HashSet::new());
        let of = |r: Option<&defs::Resources>| {
            let mut out = Amounts::default();
            for (id, amount) in r.into_iter().flat_map(defs::Resources::amounts) {
                if known.contains(id) {
                    out.credit(id, amount);
                } else if undefined.borrow_mut().insert(id.clone()) {
                    log::warn!("{id} is named as a resource, which no [Resource] defines");
                }
            }
            out
        };
        self.by_template(|t| {
            let e = t.economy_component.as_ref()?;
            Some(Economy {
                cost: of(e.cost.as_ref()),
                production: of(e.production.as_ref()),
                upkeep: of(e.upkeep.as_ref()),
                supply_required: e.supply_required.unwrap_or(false),
            })
        })
    }

    /// What each property does to the economy, for those that do anything
    /// to it, by its id.
    pub fn economy_effects(&self) -> HashMap<Id, EconomyEffect> {
        self.property_effects(effect)
    }

    /// The templates whose things their owner can sell.
    pub fn sellable(&self) -> HashSet<Id> {
        self.templates_where(|t| {
            (t.construction_component.as_ref()).is_some_and(|c| c.can_sell.unwrap_or(true))
        })
    }

    /// The templates whose things their owner can give an ally.
    pub fn tributable(&self) -> HashSet<Id> {
        self.templates_where(|t| t.has(|f| f.tributable))
    }

    /// The templates with a construction part, as every building and a
    /// battleship have, whose things are never disbanded.
    pub fn constructed(&self) -> HashSet<Id> {
        self.templates_where(|t| t.construction_component.is_some())
    }

    /// The templates whose lone movers rank with regiments in a selection:
    /// those that unpack, recruit or house others ([selection#kinds]).
    ///
    /// [selection#kinds]: ../../../docs/spec/selection.toml
    pub fn ranked_with_regiments(&self) -> HashSet<Id> {
        self.templates_where(ranks_with_regiments)
    }

    /// The templates of which no player commands a thing standing alone:
    /// those with a mover part, even one that never moves, that don't rank
    /// with regiments ([selection#uncommanded-things]).
    ///
    /// [selection#uncommanded-things]: ../../../docs/spec/selection.toml
    pub fn uncommanded(&self) -> HashSet<Id> {
        self.templates_where(uncommanded)
    }

    /// The templates whose things count among the buildings a side owns:
    /// those with a construction part but for city and settlement centres
    /// and tech buildings, which are counted apart
    /// ([scoring#building-kinds]).
    ///
    /// [scoring#building-kinds]: ../../../docs/spec/scoring.toml
    pub fn counted_buildings(&self) -> HashSet<Id> {
        // What a settlement builds is no tech building, whatever it offers.
        let upgrades = self.upgrades();
        let built: HashSet<Id> = (self.definitions().things.iter())
            .filter_map(|t| t.thing.settlement_component.as_ref())
            .flat_map(|s| crate::companies::possible_structures(s, &upgrades))
            .collect();
        let mut counted = self.templates_where(counts_as_building);
        counted.extend(built);
        counted
    }

    /// The properties that make what holds them indispensable, so it can't
    /// be sold, packed or disbanded, each with the properties a thing needs
    /// for it to bear on it.
    pub fn not_disposable(&self) -> HashMap<Id, Vec<Id>> {
        self.property_effects(not_disposable)
    }

    /// The templates whose buildings can't be turned as they're placed.
    pub fn axis_locked(&self) -> HashSet<Id> {
        self.templates_where(|t| t.has(|f| f.axis_locked))
    }

    /// The templates whose things keep to the tile grid as they're placed.
    pub fn tile_locked(&self) -> HashSet<Id> {
        self.templates_where(|t| t.has(|f| f.tile_locked))
    }

    /// Each template's [`Supply`], for those that give it, by template id.
    pub fn supplies(&self) -> HashMap<Id, Supply> {
        self.by_template(|t| {
            let s = t.supply_component.as_ref()?;
            Some(Supply {
                range: s.supply_range?,
                relay: s.is_relay.unwrap_or(false),
                stockpile_max: s.stockpile_max.unwrap_or(0.0),
            })
        })
    }

    /// Each organization template's [`Logistics`], by template id.
    pub fn logistics(&self) -> HashMap<Id, Logistics> {
        self.by_template(|t| {
            let o = t.organization_component.as_ref()?;
            Some(Logistics {
                supply_used: o.supply_used.unwrap_or(true),
                detached: o.in_supply_detached.unwrap_or(true),
                shortfall_damage: o.shortfall_damage_rate.unwrap_or(0.01),
                attachments: t
                    .hq_component
                    .as_ref()
                    .map(|h| h.max_attachments.unwrap_or(0)),
                recruit_full: o.recruit_full.unwrap_or(false),
            })
        })
    }

    /// The share of its health a thing of each template loses a second,
    /// outside any regiment and out of supply, while its side can't pay its
    /// upkeep, for those that lose any, by template id.
    pub fn unit_shortfall_damage(&self) -> HashMap<Id, f32> {
        self.by_template(|t| {
            t.body_component
                .as_ref()?
                .unit_shortfall_damage_rate
                .filter(|&r| r > 0.0)
        })
    }

    /// The share of its health each template gets back a second in
    /// supply, for those that get any, by template id.
    pub fn resupply_rates(&self) -> HashMap<Id, f32> {
        self.by_template(|t| {
            t.element_component
                .as_ref()?
                .resupply_rate
                .filter(|&r| r > 0.0)
        })
    }

    /// The resources the data defines, in the order it defines them, the
    /// first kept of any defined twice.
    pub fn resources(&self) -> Arc<Vec<ResourceKind>> {
        self.kept("resources", || self.read_resources())
    }

    fn read_resources(&self) -> Vec<ResourceKind> {
        resource_kinds(&self.parse_tgis(|_| true), &self.strings(), &self.glyphs())
    }

    /// Each resource's icon, by the resource's id, as this project's own
    /// interface draws it: from the `[ResourceIcon]` blocks of the `.tgi`
    /// files under `Modern/`, the first for a resource winning.
    pub fn resource_icons(&self) -> HashMap<Id, String> {
        self.modern_textures("ResourceIcon", |i: defs::ResourceIcon| {
            Some((not_null(i.resource_ids)?, i.texture?))
        })
    }

    /// The resources the resource bar has a cell for, left to right: all
    /// but those that only provide room for another, where the bar's
    /// layout places each. Those it doesn't place come last, in the order
    /// they're defined.
    pub fn economy_bar(&self) -> Vec<Id> {
        // Not in the load lists.
        let parsed = self.parsed(BAR_LAYOUT);
        let bar = (parsed.as_ref()).and_then(|p| {
            p.root
                .blocks_of("Template")
                .find(|t| t.name().is_some_and(|n| n.eq_ignore_ascii_case(BAR)))
        });
        bar_cells(&self.resources(), bar)
    }

    /// The resources' and the tuning settings' bounds on economies.
    pub fn economy_rules(&self) -> EconomyRules {
        let d = EconomyRules::default();
        // The match's setting stands in for the tuning one.
        let stockpile = (self.world_rule(crate::STOCKPILE)).and_then(|r| r.default?.parse().ok());
        EconomyRules {
            resources: self.resources().to_vec(),
            limited_max: self.svar_or(|s| s.economy_limited_resource_max, d.limited_max),
            stockpile_max: self.svar_or(|s| s.economy_stockpile_resource_max, d.stockpile_max),
            sell_factor: self.svar_or(|s| s.sell_factor, d.sell_factor),
            sell_under_siege: self.svar_or(|s| s.allow_sell_under_siege, d.sell_under_siege),
            stockpile_default: (stockpile.or_else(|| self.svar(|s| s.resource_stockpile_default)))
                .unwrap_or(d.stockpile_default),
        }
    }

    /// The tuning settings, the game's own (such as `SVars_AA.tgi`), which take
    /// precedence, before the engine's.
    pub(crate) fn svars(&self) -> Arc<Vec<defs::SVars>> {
        self.kept("svars", || self.read_svars())
    }

    /// What the Give and Request Resources box's buttons step its amount
    /// by ([team-commands#resource-amount-dialog]).
    ///
    /// [team-commands#resource-amount-dialog]: ../../../docs/spec/team-commands.toml
    pub fn transfer_step(&self) -> u32 {
        self.svar_or(
            |v| v.team_command_transfer_resource_increment_value,
            TRANSFER_STEP,
        )
    }

    /// How many times as fast a scripted scene plays while it's skipped,
    /// where the settings say.
    pub fn film_speed(&self) -> Option<f32> {
        self.svar(|v| v.game_speed_film_max).map(f32::exp2)
    }

    /// Whether a single-player match takes cheats:
    /// script-commands#cheats-allowed.
    pub fn allow_cheats(&self) -> bool {
        self.svar_or(|v| v.allow_cheats, false)
    }

    /// The first of the tuning settings that `of` finds.
    pub(crate) fn svar<T>(&self, of: impl Fn(&defs::SVars) -> Option<T>) -> Option<T> {
        self.svars().iter().find_map(of)
    }

    /// The first of the tuning settings that `of` finds, or `or`.
    pub(crate) fn svar_or<T>(&self, of: impl Fn(&defs::SVars) -> Option<T>, or: T) -> T {
        self.svar(of).unwrap_or(or)
    }

    fn read_svars(&self) -> Vec<defs::SVars> {
        let versions = self.read_versions("Game/SVars.tgi", "SVars", |_| false);
        versions.into_iter().flatten().collect()
    }
}

/// The resources with a cell on the resource bar, in the order `bar`, the
/// bar's layout, places them, as [`GameData::economy_bar`] has them.
fn bar_cells(resources: &[ResourceKind], bar: Option<&tgi::Block>) -> Vec<Id> {
    let offset = |id: &Id| -> Option<f32> {
        let cell = bar?.blocks().find(|b| b.kind().is_some_and(|k| *id == k))?;
        cell.blocks_of("View")
            .next()?
            .value("L")?
            .trim()
            .parse()
            .ok()
    };
    let providing: HashSet<&Id> = (resources.iter())
        .filter_map(|r| r.limited_by.as_ref())
        .collect();
    let mut cells: Vec<(Option<f32>, &Id)> = (resources.iter())
        .filter(|r| !providing.contains(&r.id))
        .map(|r| (offset(&r.id), &r.id))
        .collect();
    cells.sort_by(|(a, _), (b, _)| match (a, b) {
        (Some(a), Some(b)) => a.total_cmp(b),
        _ => b.is_some().cmp(&a.is_some()),
    });
    cells.into_iter().map(|(_, id)| id.clone()).collect()
}

/// The `[Resource]` definitions of `files`, in order, the first kept of any
/// defined twice. One without a type, or naming a resource none of them
/// define, is an error in the data. Icons are looked up in `glyphs`.
fn resource_kinds<P: Borrow<tgi::Parsed>>(
    files: &[(String, P)],
    strings: &Strings,
    glyphs: &[defs::Glyph],
) -> Vec<ResourceKind> {
    let mut out: Vec<ResourceKind> = Vec::new();
    for f in &scoped(files) {
        for r in f.read::<defs::Resource>("Resource") {
            let Some(id) = r.ids else { continue };
            if out.iter().any(|k| k.id == id) {
                log::warn!("{}: resource {id} defined again", f.file);
                continue;
            }
            let Some(role) = r.kind else {
                log::warn!("{}: resource {id} has no type", f.file);
                continue;
            };
            out.push(ResourceKind {
                name: localized(strings, r.name.as_deref()).unwrap_or_else(|| id.to_string()),
                description: localized(strings, r.description.as_deref()),
                role,
                limited_by: not_null(r.limited_by),
                purchase_cost: (r.purchase_cost.as_ref())
                    .map(Amounts::from)
                    .unwrap_or_default(),
                glyph: (r.icon.as_deref()).and_then(|i| glyph_image(glyphs, &Id::from(i))),
                icon: r.icon,
                id,
            });
        }
    }
    for r in &out {
        let named = (r.limited_by.iter()).chain(r.purchase_cost.iter().map(|(id, _)| id));
        for id in named {
            if !out.iter().any(|k| &k.id == id) {
                log::warn!("resource {} names {id}, which isn't a resource", r.id);
            }
        }
    }
    out
}

/// Whether a side counts what's in no settlement among its buildings.
fn counts_as_building(t: &defs::Thing) -> bool {
    let offers = |s: &defs::StructureComponent| !s.technology_property.is_empty();
    t.construction_component.is_some()
        && t.city_component.is_none()
        && t.settlement_component.is_none()
        && !t.structure_component.as_ref().is_some_and(offers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crates_have_a_mover_part_and_nothing_to_command() {
        // `selection#uncommanded-things`
        let is = |components: &str| {
            let text = format!("[Thing]\n{{\n\tIDS = thing\n{components}}}\n");
            uncommanded(&crate::tests::read(&text, "Thing"))
        };
        assert!(is("[MoverComponent]\nspeed_max = 0\n"));
        assert!(!is(""));
        for part in ["Recruit", "Denizen", "MobileDeployment"] {
            assert!(
                !is(&format!("[MoverComponent]\n[{part}Component]\n")),
                "{part}"
            );
        }
    }

    #[test]
    fn amounts_add_and_take_by_resource() {
        let mut a = Amounts::default();
        a.set("money", 12.0);
        a.set("AMMO", 5.0);
        let mut b = Amounts::default();
        b.set("money", 2.0);
        b.set("unit_limit_provided", 6.0);
        let sum = a.clone() + &b;
        assert_eq!(sum.get("money"), 14.0);
        assert_eq!(sum.get("unit_limit_provided"), 6.0);
        assert_eq!((sum.clone() - &b).get("money"), 12.0);
        assert_eq!(sum.get("nothing"), 0.0);
        let named: Vec<_> = sum.nonzero().map(|(k, v)| (k.as_str(), v)).collect();
        assert_eq!(
            named,
            [("money", 14.0), ("AMMO", 5.0), ("unit_limit_provided", 6.0)]
        );
        // A resource not named is none of it.
        let mut c = a.clone();
        c.set("oil", 0.0);
        assert_eq!(a, c);
        assert_ne!(a, b);
    }

    #[test]
    fn amounts_read_only_the_numbers_a_block_gives() {
        let parsed = tgi::parse(
            "[Cost]\n{\n\tmoney = 5\n\toil = 0\n\tnote = cheap\n\t[Nested]\n\t{\n\t\tammo = 1\n\t}\n}\n",
        );
        let block = parsed.root.blocks_of("Cost").next().unwrap();
        let read: defs::Resources = tgi::from_block(block).unwrap();
        let amounts = Amounts::from(&read);
        let named: Vec<_> = amounts.iter().map(|(k, v)| (k.as_str(), v)).collect();
        assert_eq!(named, [("money", 5.0)]);
    }

    fn property(text: &str) -> defs::Property {
        let parsed = tgi::parse(text);
        let block = parsed.root.blocks_of("Property").next().unwrap();
        tgi::from_block(block).unwrap()
    }

    #[test]
    fn properties_change_production_upkeep_and_what_recruits_cost() {
        let oil = property(
            "[Property]\n{\n\tIDS = tech_oil_production\n\trequired_properties = oil\n\
             \t[Modifier]\n\t{\n\t\ttype = RESOURCE_PRODUCTION\n\
             \t\t[Production]\n\t\t{\n\t\t\toil = 5\n\t\t}\n\t}\n}\n",
        );
        let mut five = Amounts::default();
        five.set("oil", 5.0);
        assert_eq!(
            effect(&oil),
            Some(EconomyEffect {
                production: five,
                requires: vec![Id::from("oil")],
                ..EconomyEffect::default()
            })
        );
        let cheaper = property(
            "[Property]\n{\n\tIDS = easy\n\
             \t[Modifier]\n\t{\n\t\ttype = MULTIPLY\n\t\tattribute = RECRUIT_COST\n\t\tamount = -0.25\n\t}\n\
             \t[Modifier]\n\t{\n\t\ttype = MULTIPLY\n\t\tattribute = health\n\t\tamount = -0.25\n\t}\n\
             \t[Modifier]\n\t{\n\t\ttype = FLAG\n\t\tmodifier_flag = NO_UPKEEP\n\t}\n}\n",
        );
        let cheaper = effect(&cheaper).unwrap();
        assert_eq!((cheaper.recruit_cost, cheaper.no_upkeep), (-0.25, true));
        // What touches nothing economic isn't kept.
        let healthier = property(
            "[Property]\n{\n\tIDS = tougher\n\
             \t[Modifier]\n\t{\n\t\ttype = MULTIPLY\n\t\tattribute = health\n\t\tamount = 0.1\n\t}\n}\n",
        );
        assert_eq!(effect(&healthier), None);
    }

    #[test]
    fn a_not_disposable_flag_makes_a_property_indispensable() {
        let indispensable = property(
            "[Property]\n{\n\tIDS = indispensable\n\
             \t[Modifier]\n\t{\n\t\ttype = FLAG\n\t\tmodifier_flag = NOT_DISPOSABLE\n\t}\n}\n",
        );
        assert_eq!(not_disposable(&indispensable), Some(Vec::new()));
        let free = property(
            "[Property]\n{\n\tIDS = free\n\
             \t[Modifier]\n\t{\n\t\ttype = FLAG\n\t\tmodifier_flag = NO_UPKEEP\n\t}\n}\n",
        );
        assert_eq!(not_disposable(&free), None);
    }

    #[test]
    fn things_outside_regiments_wear_away_only_where_the_settings_say() {
        let rates = |name: &str, svars: &str| {
            let dir = crate::tests::folder(
                name,
                &[
                    ("index.lst", "Game/SVars.tgi\nObjects/ships.tgi\n"),
                    ("Game/SVars.tgi", svars),
                    (
                        "Objects/ships.tgi",
                        "[Thing]\n{\n\tIDS = battleship\n\t[BodyComponent]\n\t{\n\
                         \t\tunit_shortfall_damage_rate = 0.05\n\t}\n}\n\
                         [Thing]\n{\n\tIDS = destroyer\n\t[BodyComponent]\n\t{\n\
                         \t\tunit_shortfall_damage_rate = 0\n\t}\n}\n",
                    ),
                ],
            );
            let mut game = crate::tests::empty();
            game.add_depot(&dir).unwrap();
            let read = (
                game.unit_shortfall_damage(),
                game.supply_rules().lone_units_wear,
            );
            std::fs::remove_dir_all(&dir).unwrap();
            read
        };
        let on = rates(
            "unit-supply-on",
            "[SVars]\n{\n\tflag UnitSupplyEnabled = true\n}\n",
        );
        let battleship = HashMap::from([(Id::from("battleship"), 0.05)]);
        assert_eq!(on, (battleship.clone(), true));
        let off = rates(
            "unit-supply-off",
            "[SVars]\n{\n\tbool UnitSupplyEnabled = false\n}\n",
        );
        assert_eq!(off, (battleship, false));
    }

    /// The templates resources are defined with, as AA and Kohan II have
    /// them.
    const TEMPLATES: &str = "\
[template Resource]\n{\n\tstring IDS\n\tstring type\n\tstring limited_by = null\n}\n\
[template PurchaseResource inherit=Resource]\n{\n\ttype = STOCKPILED\n}\n\
[template UpkeepResource inherit=Resource]\n{\n\ttype = UPKEEP\n\t[PurchaseCost]\n}\n\
[template LimitedConsumedResource inherit=Resource]\n{\n\ttype = LIMITED_CONSUMED\n}\n";

    fn kinds(resources: &str) -> Vec<ResourceKind> {
        let files = [
            (
                "templates/template_resource.tgi".to_string(),
                tgi::parse(TEMPLATES),
            ),
            ("game/resources.tgi".to_string(), tgi::parse(resources)),
        ];
        let strings: Strings = [("resources_gold_name".to_string(), "Gold".to_string())]
            .into_iter()
            .collect();
        let glyphs = [defs::Glyph {
            ids: Some("ch_treasure_chest".into()),
            index: None,
            display_name: Some("Treasure Chest".into()),
        }];
        resource_kinds(&files, &strings, &glyphs)
    }

    #[test]
    fn resources_and_their_roles_come_from_the_data() {
        let found = kinds(
            "[Resource template=PurchaseResource]\n{\n\tIDS = gold\n\tname = \"#resources_gold_name\"\n\ticon = ch_treasure_chest\n}\n\
             [Resource template=UpkeepResource]\n{\n\tIDS = wood\n\t[PurchaseCost]\n\tgold = 3\n}\n\
             [Resource template=UpkeepResource]\n{\n\tIDS = food_provided\n}\n\
             [Resource template=LimitedConsumedResource]\n{\n\tIDS = food_consumed\n\tlimited_by = food_provided\n}\n\
             [Resource template=PurchaseResource]\n{\n\tIDS = GOLD\n}\n",
        );
        let mut wood_cost = Amounts::default();
        wood_cost.set("gold", 3.0);
        let mut gold = ResourceKind::stockpiled("gold");
        gold.name = "Gold".into();
        gold.icon = Some("ch_treasure_chest".into());
        gold.glyph = Some("TreasureChest".into());
        assert_eq!(
            found,
            [
                gold,
                ResourceKind::upkeep("wood", wood_cost),
                ResourceKind::upkeep("food_provided", Amounts::default()),
                ResourceKind::limited("food_consumed", "food_provided"),
            ]
        );
        let rules = EconomyRules {
            resources: found,
            ..EconomyRules::default()
        };
        let ids = |of: Vec<&Id>| of.into_iter().map(Id::to_string).collect::<Vec<_>>();
        assert_eq!(ids(rules.stockpiled().collect()), ["gold"]);
        let limits: Vec<_> = rules
            .limits()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        assert_eq!(limits, [("food_consumed", "food_provided")]);
    }

    #[test]
    fn the_bar_places_all_but_the_provided_limits_where_its_layout_says() {
        let resources = [
            ResourceKind::stockpiled("money"),
            ResourceKind::upkeep("oil", Amounts::default()),
            ResourceKind::upkeep("unit_limit_provided", Amounts::default()),
            ResourceKind::limited("unit_limit_consumed", "unit_limit_provided"),
            ResourceKind::upkeep("building_limit_provided", Amounts::default()),
            ResourceKind::limited("building_limit_consumed", "building_limit_provided"),
            ResourceKind::upkeep("mana", Amounts::default()),
        ];
        let layout = tgi::parse(
            "[Template EconomyBarWidget]\n{\n\
             \t[Money]\n\t{\n\t\t[View]\n\t\tL = 6\n\t}\n\
             \t[Oil]\n\t{\n\t\t[View]\n\t\tL = 224\n\t}\n\
             \t[Building_Limit_Consumed]\n\t{\n\t\t[View]\n\t\tL = 306\n\t}\n\
             \t[Unit_Limit_Provided]\n\t{\n\t\t[View]\n\t\tL = 100%\n\t}\n\
             \t[Unit_Limit_Consumed]\n\t{\n\t\t[View]\n\t\tL = 381\n\t}\n\
             }\n",
        );
        let bar = layout.root.blocks_of("Template").next();
        let cells: Vec<String> = bar_cells(&resources, bar)
            .iter()
            .map(Id::to_string)
            .collect();
        // Mana, which the layout doesn't place, comes last.
        let placed = [
            "money",
            "oil",
            "building_limit_consumed",
            "unit_limit_consumed",
            "mana",
        ];
        assert_eq!(cells, placed);
        // Without a layout, in the order they're defined.
        let unplaced: Vec<String> = bar_cells(&resources, None)
            .iter()
            .map(Id::to_string)
            .collect();
        let defined = [
            "money",
            "oil",
            "unit_limit_consumed",
            "building_limit_consumed",
            "mana",
        ];
        assert_eq!(unplaced, defined);
    }

    #[test]
    fn a_resource_of_no_known_type_isnt_one() {
        let found = kinds("[Resource template=Resource]\n{\n\tIDS = mana\n\ttype = HOARDED\n}\n");
        assert_eq!(found, []);
    }

    #[test]
    fn a_side_counts_what_it_builds_but_for_centres_and_tech_buildings() {
        let counts = |parts: &str| {
            let text = format!("[Thing]\n{{\n\tIDS = a\n{parts}}}\n");
            let things: Vec<defs::Thing> = crate::tests::read_all(&text, "Thing");
            counts_as_building(&things[0])
        };
        let built = "\t[ConstructionComponent]\n\t{\n\t\tcan_sell = true\n\t}\n";
        let structure = |holds: &str| format!("{built}\t[StructureComponent]\n\t{{\n{holds}\t}}\n");
        assert!(counts(built));
        assert!(counts(&structure("")));
        assert!(!counts(""), "never built");
        let tech = "\t\t[TechnologyProperty]\n\t\tproperty_ids = steel\n";
        assert!(!counts(&structure(tech)), "a tech building");
        let city = format!("{built}\t[CityComponent]\n\t{{\n\t\tzone_radius = 40\n\t}}\n");
        assert!(!counts(&city), "a city's centre");
    }
}
