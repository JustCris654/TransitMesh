//! Reads an OSM PBF extract into the walkable ways and the points they join.

use std::path::Path;

use osmpbf::{Blob, BlobDecode, BlobReader, Element, PrimitiveBlock};
use rayon::prelude::*;
use tm_contract::Bbox;

use crate::geo::round_e7;

/// Blobs decoded at a time: enough to keep every core busy, few enough that
/// the file is never in memory as a whole.
const BLOBS_PER_BATCH: usize = 256;

/// `[lon, lat]` in 1e-7 degrees, the PBF precision.
pub type PointE7 = [i32; 2];

/// A way reference to a node that is not in the extract.
pub const MISSING: u32 = u32::MAX;

/// The walkable part of an OSM extract, before graph construction.
#[derive(Debug, Clone, Default)]
pub struct RawOsm {
    /// Every node in the file (ways may reference only some).
    pub points: Vec<PointE7>,
    /// Points of the walkable ways, one way after the other, as indices into
    /// `points` or [`MISSING`].
    pub refs: Vec<u32>,
    /// End of each way in `refs`.
    pub way_ends: Vec<u32>,
    /// Header bbox of the extract (the clip bbox), when present.
    pub bbox: Option<Bbox>,
}

impl RawOsm {
    pub fn push_way(&mut self, refs: impl IntoIterator<Item = u32>) {
        self.refs.extend(refs);
        let end = u32::try_from(self.refs.len()).expect("more than 2^32 way references");
        self.way_ends.push(end);
    }
}

/// What one PBF blob holds, with OSM node ids.
#[derive(Default)]
struct Block {
    ids: Vec<i64>,
    points: Vec<PointE7>,
    ways: Vec<Vec<i64>>,
    bbox: Option<Bbox>,
}

const NON_WALKABLE_HIGHWAYS: &[&str] = &[
    "motorway",
    "motorway_link",
    "construction",
    "proposed",
    "planned",
    "abandoned",
    "disused",
    "razed",
    "raceway",
    "bus_guideway",
    "escape",
    "via_ferrata",
    "no",
];

/// Whether a way with these tags can be walked on (in both directions).
///
/// `highway` must be present and not motorway-like; `foot` wins over `access`
/// and over `motorroad=yes`, which bans pedestrians from any class of road.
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
    !is_motorroad && !matches!(access, Some("no" | "private"))
}

/// Reads `path`, decoding blobs in parallel. Keeps all nodes and the walkable
/// ways. The file must be sorted by type and id, as extracts are.
pub fn read_pbf(path: &Path) -> Result<RawOsm, String> {
    let error = |e: osmpbf::Error| format!("{}: {e}", path.display());
    let mut blobs = BlobReader::from_path(path).map_err(error)?;
    let mut raw = RawOsm::default();
    let mut ids: Vec<i64> = Vec::new();
    loop {
        let batch = blobs
            .by_ref()
            .take(BLOBS_PER_BATCH)
            .collect::<Result<Vec<Blob>, _>>()
            .map_err(error)?;
        if batch.is_empty() {
            return Ok(raw);
        }
        let mut blocks = batch
            .into_par_iter()
            .map(|blob| match blob.decode()? {
                BlobDecode::OsmHeader(header) => Ok(Block {
                    bbox: header
                        .bbox()
                        .map(|b| [b.left, b.bottom, b.right, b.top].map(round_e7)),
                    ..Block::default()
                }),
                BlobDecode::OsmData(block) => Ok(read_block(&block)),
                BlobDecode::Unknown(_) => Ok(Block::default()),
            })
            .collect::<Result<Vec<Block>, _>>()
            .map_err(error)?;
        for block in &mut blocks {
            let first = ids.len().saturating_sub(1);
            ids.append(&mut block.ids);
            if !ids[first..].is_sorted() || (ids.len() > first + 1 && !raw.way_ends.is_empty()) {
                return Err(format!(
                    "{}: not sorted by type and id (see `osmium sort`)",
                    path.display()
                ));
            }
            raw.points.append(&mut block.points);
            raw.bbox = raw.bbox.or(block.bbox);
        }
        let ways: Vec<Vec<Vec<u32>>> = blocks
            .into_par_iter()
            .map(|block| block.ways.iter().map(|w| node_indices(&ids, w)).collect())
            .collect();
        for way in ways.into_iter().flatten() {
            raw.push_way(way);
        }
    }
}

fn read_block(block: &PrimitiveBlock) -> Block {
    let mut out = Block::default();
    block.for_each_element(|element| match element {
        Element::DenseNode(n) => {
            out.ids.push(n.id());
            out.points.push([n.decimicro_lon(), n.decimicro_lat()]);
        }
        Element::Node(n) => {
            out.ids.push(n.id());
            out.points.push([n.decimicro_lon(), n.decimicro_lat()]);
        }
        Element::Way(w) if w.raw_refs().len() >= 2 && is_walkable(w.tags()) => {
            out.ways.push(w.refs().collect());
        }
        _ => {}
    });
    out
}

/// Positions of the nodes of `way` in the sorted `ids`.
fn node_indices(ids: &[i64], way: &[i64]) -> Vec<u32> {
    let mut next = 0;
    way.iter()
        .map(|id| {
            // Nodes drawn together have consecutive ids.
            if ids.get(next) != Some(id) {
                match ids.binary_search(id) {
                    Ok(i) => next = i,
                    Err(_) => return MISSING,
                }
            }
            next += 1;
            next as u32 - 1
        })
        .collect()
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
        assert!(!is_walkable([("highway", "primary"), ("motorroad", "yes")]));
        assert!(is_walkable([
            ("highway", "trunk"),
            ("motorroad", "yes"),
            ("foot", "yes")
        ]));
    }
}
