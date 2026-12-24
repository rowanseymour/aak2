//! Which terrain lies under each tile, for what it does to those on it.

use std::collections::HashMap;

use tgck::map::Terrain;
use tgdata::{Id, TerrainKind, Variation};

use crate::tile::Tile;

/// A terrain, as far as it bears on those standing on it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TileTerrain {
    /// The properties it gives, in the order it lists them.
    pub properties: Vec<Id>,
    pub mountain: bool,
    pub water: bool,
}

/// Which of a [`TileTerrains`]' terrains a tile has, as
/// [`TileTerrains::at`] finds it. The default is no terrain, which a tile
/// off the map has, or one whose terrain the map's list doesn't name. A
/// terrain the list names but the data doesn't define has an index of its
/// own, which gives nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TerrainIndex(u16);

impl TerrainIndex {
    /// Its place in [`TileTerrains::all`].
    pub fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// The terrain under each tile.
#[derive(Debug, Clone)]
pub struct TileTerrains {
    /// Tiles per side.
    side: usize,
    /// Row-major, per tile.
    tiles: Vec<TerrainIndex>,
    /// By index; the first is no terrain, which gives nothing.
    terrains: Vec<TileTerrain>,
}

/// The variation each of `terrain`'s names is, where the data defines it.
pub(crate) fn named<'a>(
    terrain: &Terrain,
    variations: &'a HashMap<Id, Variation>,
) -> Vec<Option<&'a Variation>> {
    (terrain.names.iter())
        .map(|n| variations.get(&Id::from(n.as_str())))
        .collect()
}

/// Each of `terrain`'s tiles with the variation its terrain is, where the
/// data defines it.
pub(crate) fn tile_variations<'a>(
    terrain: &'a Terrain,
    variations: &'a HashMap<Id, Variation>,
) -> impl Iterator<Item = (&'a tgck::map::Tile, Option<&'a Variation>)> {
    let named = named(terrain, variations);
    (terrain.tiles.iter()).map(move |t| (t, named.get(usize::from(t.terrain)).copied().flatten()))
}

impl Default for TileTerrains {
    fn default() -> Self {
        TileTerrains::uniform(0, TileTerrain::default())
    }
}

impl TileTerrains {
    pub fn new(terrain: &Terrain, variations: &HashMap<Id, Variation>) -> Self {
        let named = named(terrain, variations).into_iter().map(|v| {
            v.map_or_else(TileTerrain::default, |v| TileTerrain {
                properties: v.properties.clone(),
                mountain: matches!(v.kind, TerrainKind::Mountain { .. }),
                water: matches!(v.kind, TerrainKind::Water),
            })
        });
        let terrains: Vec<TileTerrain> = std::iter::once(TileTerrain::default())
            .chain(named)
            .collect();
        let index = |t: &tgck::map::Tile| {
            let i = usize::from(t.terrain) + 1;
            let i = u16::try_from(i).ok().filter(|_| i < terrains.len());
            i.map_or_else(TerrainIndex::default, TerrainIndex)
        };
        TileTerrains {
            side: terrain.side,
            tiles: terrain.tiles.iter().map(index).collect(),
            terrains,
        }
    }

    /// A map of one terrain, for tests and tools.
    pub fn uniform(side: usize, terrain: TileTerrain) -> Self {
        TileTerrains {
            side,
            tiles: vec![TerrainIndex(1); side * side],
            terrains: vec![TileTerrain::default(), terrain],
        }
    }

    /// Makes one tile's terrain `terrain`.
    pub fn set(&mut self, tile: Tile, terrain: TileTerrain) {
        let found = self.terrains.iter().position(|t| *t == terrain);
        let i = found.unwrap_or_else(|| {
            self.terrains.push(terrain);
            self.terrains.len() - 1
        });
        let i = u16::try_from(i).expect("no more terrains than a u16 counts");
        if let Some(t) = tile.index(self.side) {
            self.tiles[t] = TerrainIndex(i);
        }
    }

    /// Every terrain, by index.
    pub fn all(&self) -> &[TileTerrain] {
        &self.terrains
    }

    /// The terrain of the tile a world position lies in.
    pub fn at(&self, position: [f32; 2]) -> TerrainIndex {
        self.of(Tile::at(position))
    }

    /// The terrain of `tile`.
    pub fn of(&self, tile: Tile) -> TerrainIndex {
        tile.index(self.side)
            .map_or_else(TerrainIndex::default, |i| self.tiles[i])
    }

    /// The terrain `i` names; no terrain for one from other tiles' terrains
    /// that these don't have.
    pub fn get(&self, TerrainIndex(i): TerrainIndex) -> &TileTerrain {
        let none = &self.terrains[0];
        self.terrains.get(usize::from(i)).unwrap_or(none)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_have_their_own_terrain_and_none_off_the_map() {
        let forest = TileTerrain {
            properties: vec![Id::from("forest")],
            mountain: false,
            water: false,
        };
        let mut terrains = TileTerrains::uniform(4, TileTerrain::default());
        terrains.set(Tile::new(2, 1), forest.clone());
        assert_eq!(*terrains.get(terrains.at(Tile::new(2, 1).centre())), forest);
        assert_eq!(
            *terrains.get(terrains.at(Tile::new(1, 1).centre())),
            TileTerrain::default()
        );
        assert_eq!(
            terrains.at(Tile::new(4, 1).centre()),
            TerrainIndex::default()
        );
        assert_eq!(
            terrains.at(Tile::new(-1, 0).centre()),
            TerrainIndex::default()
        );
        // One of another map's terrains these don't have is none: forest is
        // a third terrain there, where these have two.
        let other = TileTerrains::uniform(4, forest.clone());
        let mut more = TileTerrains::uniform(4, TileTerrain::default());
        more.set(Tile::new(1, 0), forest);
        assert_eq!(
            *other.get(more.at(Tile::new(1, 0).centre())),
            TileTerrain::default()
        );
    }
}
