use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// An id the game matches ignoring case, such as a template's or terrain's
/// `IDS`: equal, hashed and ordered by its ASCII-lower-case form, but kept
/// as written.
#[derive(Clone)]
pub struct Id {
    text: Box<str>,
    /// Of its lower-case form, worked out once as ids are looked up far
    /// more often than they're made.
    hash: u64,
}

impl Id {
    fn new(text: Box<str>) -> Id {
        // FNV-1a.
        let hash = folded(&text).fold(0xcbf2_9ce4_8422_2325, |h: u64, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        Id { text, hash }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }
}

/// An id's bytes as they're compared.
fn folded(text: &str) -> impl Iterator<Item = u8> + '_ {
    text.bytes().map(|b| b.to_ascii_lowercase())
}

impl Serialize for Id {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        self.text.serialize(to)
    }
}

impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Id, D::Error> {
        Box::deserialize(from).map(Id::new)
    }
}

impl From<&str> for Id {
    fn from(s: &str) -> Self {
        Id::new(s.into())
    }
}

impl From<String> for Id {
    fn from(s: String) -> Self {
        Id::new(s.into())
    }
}

impl PartialEq for Id {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash && self.text.eq_ignore_ascii_case(&other.text)
    }
}

impl Eq for Id {}

impl PartialEq<str> for Id {
    fn eq(&self, other: &str) -> bool {
        self.text.eq_ignore_ascii_case(other)
    }
}

impl PartialEq<&str> for Id {
    fn eq(&self, other: &&str) -> bool {
        self.text.eq_ignore_ascii_case(other)
    }
}

impl Hash for Id {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.hash);
    }
}

impl Ord for Id {
    fn cmp(&self, other: &Self) -> Ordering {
        folded(&self.text).cmp(folded(&other.text))
    }
}

impl PartialOrd for Id {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.text, f)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap};

    use super::*;

    #[test]
    fn ignores_case() {
        assert_eq!(Id::from("Temperate_Grass01"), Id::from("temperate_grass01"));
        assert_ne!(Id::from("grass01"), Id::from("grass02"));
        let map: HashMap<Id, i32> = [(Id::from("USA_Tank"), 1)].into();
        assert_eq!(map.get(&Id::from("usa_tank")), Some(&1));
        let sorted: Vec<String> = BTreeSet::from(["b", "A", "a_", "C"].map(Id::from))
            .iter()
            .map(Id::to_string)
            .collect();
        assert_eq!(sorted, ["A", "a_", "b", "C"]);
        let tank = Id::from("USA_Tank");
        assert!(tank == "usa_tank");
        assert!(tank != "usa_tanks");
    }
}
