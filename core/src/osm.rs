//! Reads an OSM PBF extract into the walkable ways and their nodes.

use std::path::Path;

use tm_contract::Bbox;
use osmpbf::{BlobDecode, BlobReader, Element, PrimitiveBlock};
use rayon::prelude::*;

use crate::geo::round_e7;

/// OSM node with fixed-point coordinates (1e-7 degrees, the PBF precision).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawNode {
    pub id: i64,
    pub lat_e7: i32,
    pub lon_e7: i32,
}

/// The walkable part of an OSM extract, before graph construction.
#[derive(Debug, Clone, Default)]
pub struct RawOsm {
    /// Every node in the file (unsorted; ways may reference only some).
    pub nodes: Vec<RawNode>,
    /// Node id sequences of walkable ways.
    pub ways: Vec<Vec<i64>>,
    /// Header bbox of the extract (the clip bbox), when present.
    pub bbox: Option<Bbox>,
}

const NON_WALKABLE_HIGHWAYS: &[&str] = &[
    "motorway",
    "motorway_link",
    "construction",
    "proposed",
    "abandoned",
    "disused",
    "razed",
    "raceway",
    "bus_guideway",
    "escape",
    "no",
];

/// Whether a way with these tags can be walked on (in both directions).
///
/// `highway` must be present and not motorway-like; `foot` wins over
/// `access`; trunk roads count only when not tagged `motorroad=yes`.
pub fn is_walkable<'a>(tags: impl IntoIterator<Item = (&'a str, &'a str)>) -> bool {
    let (mut highway, mut foot, mut access, mut is_motorroad) = (None, None, None, false);
    for (key, value) in tags {
        match key {
            "highway" => highway = Some(value),
            "foot" => foot = Some(value),
            "access" => access = Some(value),
            "motorroad" => is_motorroad = value == "yes",
            _ => {}
        }
    }
    let Some(highway) = highway else { return false };
    if NON_WALKABLE_HIGHWAYS.contains(&highway) {
        return false;
    }
    match foot {
        Some("no" | "private" | "use_sidepath" | "discouraged") => return false,
        Some("yes" | "designated" | "permissive" | "destination" | "customers") => return true,
        _ => {}
    }
    if matches!(access, Some("no" | "private")) {
        return false;
    }
    !(is_motorroad && highway.starts_with("trunk"))
}

/// Reads `path`, decoding blobs in parallel. Keeps all nodes and the walkable ways.
pub fn read_pbf(path: &Path) -> Result<RawOsm, String> {
    let reader = BlobReader::from_path(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let blobs = reader
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("{}: {e}", path.display()))?;

    let parts = blobs
        .par_iter()
        .map(|blob| match blob.decode() {
            Ok(BlobDecode::OsmHeader(header)) => Ok(RawOsm {
                bbox: header
                    .bbox()
                    .map(|b| [b.left, b.bottom, b.right, b.top].map(round_e7)),
                ..RawOsm::default()
            }),
            Ok(BlobDecode::OsmData(block)) => Ok(read_block(&block)),
            Ok(BlobDecode::Unknown(_)) => Ok(RawOsm::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        })
        .collect::<Result<Vec<_>, _>>()?;

    let node_count = parts.iter().map(|p| p.nodes.len()).sum();
    let way_count = parts.iter().map(|p| p.ways.len()).sum();
    let mut raw = RawOsm {
        nodes: Vec::with_capacity(node_count),
        ways: Vec::with_capacity(way_count),
        bbox: None,
    };
    for part in parts {
        raw.nodes.extend(part.nodes);
        raw.ways.extend(part.ways);
        raw.bbox = raw.bbox.or(part.bbox);
    }
    Ok(raw)
}

fn read_block(block: &PrimitiveBlock) -> RawOsm {
    let mut out = RawOsm::default();
    block.for_each_element(|element| match element {
        Element::DenseNode(n) => out.nodes.push(RawNode {
            id: n.id(),
            lat_e7: n.decimicro_lat(),
            lon_e7: n.decimicro_lon(),
        }),
        Element::Node(n) => out.nodes.push(RawNode {
            id: n.id(),
            lat_e7: n.decimicro_lat(),
            lon_e7: n.decimicro_lon(),
        }),
        Element::Way(w) if w.raw_refs().len() >= 2 && is_walkable(w.tags()) => {
            out.ways.push(w.refs().collect());
        }
        _ => {}
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walkability_rules() {
        assert!(is_walkable([("highway", "residential")]));
        assert!(is_walkable([
            ("highway", "footway"),
            ("access", "no"),
            ("foot", "yes")
        ]));
        assert!(is_walkable([("highway", "trunk")]));
        assert!(!is_walkable([("name", "Via Piave")]));
        assert!(!is_walkable([("highway", "motorway")]));
        assert!(!is_walkable([("highway", "primary"), ("foot", "no")]));
        assert!(!is_walkable([
            ("highway", "service"),
            ("access", "private")
        ]));
        assert!(!is_walkable([("highway", "trunk"), ("motorroad", "yes")]));
    }
}
