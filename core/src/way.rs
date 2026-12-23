//! What a street is and what it is called, for the steps of a walk
//! (`crate::steps`): 4 bytes per edge and one table of names.

use std::collections::HashMap;

/// Kind of way, as far as an instruction differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Kind {
    /// Motorways: nobody walks there or needs their name.
    #[default]
    Other,
    /// Any road with a class, from trunk to living street.
    Street,
    Roundabout,
    Service,
    Track,
    Pedestrian,
    /// An open space: the way is its outline.
    Square,
    Footway,
    Path,
    Cycleway,
    Steps,
    Crossing,
    /// A crossing with traffic lights.
    SignalCrossing,
    Elevator,
}

const KINDS: [Kind; 14] = [
    Kind::Other,
    Kind::Street,
    Kind::Roundabout,
    Kind::Service,
    Kind::Track,
    Kind::Pedestrian,
    Kind::Square,
    Kind::Footway,
    Kind::Path,
    Kind::Cycleway,
    Kind::Steps,
    Kind::Crossing,
    Kind::SignalCrossing,
    Kind::Elevator,
];

/// Kind, flags and name of a way: bits 0-3 [`Kind`], bit 4 bridge, bit 5
/// underpass, bit 6 the name is that of the street next to it, bits 8-31 the
/// name in [`Names`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Way(u32);

impl Way {
    const BRIDGE: u32 = 1 << 4;
    const UNDERPASS: u32 = 1 << 5;
    const ALONGSIDE: u32 = 1 << 6;
    const NAME_SHIFT: u32 = 8;

    pub fn new(kind: Kind, is_bridge: bool, is_underpass: bool) -> Way {
        let flag = |is_set: bool, bit: u32| if is_set { bit } else { 0 };
        Way(kind as u32 | flag(is_bridge, Self::BRIDGE) | flag(is_underpass, Self::UNDERPASS))
    }

    pub fn kind(self) -> Kind {
        KINDS[(self.0 & 15) as usize]
    }

    pub fn is_bridge(self) -> bool {
        self.0 & Self::BRIDGE != 0
    }

    pub fn is_underpass(self) -> bool {
        self.0 & Self::UNDERPASS != 0
    }

    /// Whether the name is that of the street next to the way.
    pub fn is_named_alongside(self) -> bool {
        self.0 & Self::ALONGSIDE != 0
    }

    /// Index in [`Names`], 0 for none.
    pub fn name(self) -> u32 {
        self.0 >> Self::NAME_SHIFT
    }

    pub fn named(self, name: u32) -> Way {
        Way(self.0 & ((1 << Self::NAME_SHIFT) - 1) | name << Self::NAME_SHIFT)
    }

    /// With the name of the street next to it.
    pub fn named_alongside(self, name: u32) -> Way {
        Way(self.named(name).0 | Self::ALONGSIDE)
    }

    /// For pedestrians, or for them and bicycles.
    pub fn is_for_walkers(self) -> bool {
        self.kind() as u8 >= Kind::Pedestrian as u8
    }
}

/// Every name once, one after the other.
#[derive(Debug, Clone, Default)]
pub struct Names {
    text: String,
    /// End of name `i + 1` in `text`.
    ends: Vec<u32>,
}

impl Names {
    /// The name with this index; `None` for 0.
    pub fn get(&self, name: u32) -> Option<&str> {
        let i = name.checked_sub(1)? as usize;
        let start = i.checked_sub(1).map_or(0, |before| self.ends[before]);
        Some(&self.text[start as usize..self.ends[i] as usize])
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.text.capacity() + self.ends.capacity() * std::mem::size_of::<u32>()
    }
}

/// [`Names`] while they are collected.
#[derive(Debug, Clone, Default)]
pub struct NameIndex {
    names: Names,
    by_name: HashMap<Box<str>, u32>,
}

impl NameIndex {
    /// The index of `name`, 0 when it is empty or there is no room for it.
    pub fn index_of(&mut self, name: &str) -> u32 {
        if let Some(&known) = self.by_name.get(name) {
            return known;
        }
        let Names { text, ends } = &mut self.names;
        let index = ends.len() as u32 + 1;
        let has_room = index < 1 << (32 - Way::NAME_SHIFT);
        let end = u32::try_from(text.len() + name.len());
        let (true, false, Ok(end)) = (has_room, name.is_empty(), end) else {
            return 0;
        };
        text.push_str(name);
        ends.push(end);
        self.by_name.insert(name.into(), index);
        index
    }

    pub fn finish(mut self) -> Names {
        self.names.text.shrink_to_fit();
        self.names.ends.shrink_to_fit();
        self.names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_way_keeps_its_kind_flags_and_name() {
        for kind in KINDS {
            let way = Way::new(kind, true, false).named_alongside(0xab_cdef);
            assert_eq!((way.kind(), way.name()), (kind, 0xab_cdef));
            assert!(way.is_bridge() && !way.is_underpass() && way.is_named_alongside());
        }
        let mut index = NameIndex::default();
        let found = ["Via Roma", "Calle è", "Via Roma", ""].map(|name| index.index_of(name));
        assert_eq!(found, [1, 2, 1, 0]);
        let names = index.finish();
        assert_eq!(
            [0, 1, 2].map(|i| names.get(i)),
            [None, Some("Via Roma"), Some("Calle è")]
        );
    }
}
