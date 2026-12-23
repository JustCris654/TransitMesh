//! The town of a point: the Italian municipality (*comune*) that holds it.
//!
//! The boundaries are those of OpenStreetMap, in a file that
//! `scripts/fetch-data.sh` cuts out of the extract of the streets: the relations
//! with a `ref:ISTAT`, which only Italian territories have, and their ways, with
//! the coordinates of the nodes on the ways themselves.
//!
//! A point is in a municipality when a line from it to the east crosses the
//! boundary an odd number of times. That needs the ways in no order and no
//! direction, so they are not joined into rings, and enclaves and islands need
//! nothing of their own. A municipality cut by the edge of the extract has ways
//! that lead nowhere: it is left out, and its places have no town.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use osmpbf::{Element, ElementReader, RelMemberType};
use rayon::prelude::*;

use crate::osm::PointE7;

/// A municipality.
#[derive(Debug)]
pub struct Town {
    /// In Italian.
    pub name: Box<str>,
    /// In the other languages of the place, such as `Bozen`.
    pub other_names: Box<[Box<str>]>,
}

impl Town {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.name).chain(&self.other_names).map(|name| &**name)
    }
}

/// The boundaries of the municipalities, read once and shared by every planner
/// generation. Without a file there are none, and no place has a town.
#[derive(Debug, Default)]
pub struct Localities {
    /// The municipalities, in the order of their ids in OpenStreetMap.
    pub towns: Vec<Arc<Town>>,
    /// The area of each of `towns`.
    areas: Vec<Area>,
    lines: Vec<Line>,
}

/// A way of a boundary. Two neighbours share it.
#[derive(Debug)]
struct Line {
    points: Box<[PointE7]>,
    bounds: Bounds,
}

#[derive(Debug)]
struct Area {
    /// Positions in [`Localities::lines`].
    lines: Box<[u32]>,
    bounds: Bounds,
}

/// The south-west and the north-east corner.
type Bounds = [PointE7; 2];

fn bounds(points: impl IntoIterator<Item = PointE7>) -> Bounds {
    let nothing = [[i32::MAX; 2], [i32::MIN; 2]];
    points.into_iter().fold(nothing, |[min, max], [x, y]| {
        [[min[0].min(x), min[1].min(y)], [max[0].max(x), max[1].max(y)]]
    })
}

impl Line {
    /// Whether a line from the point to the east crosses this one an odd number
    /// of times.
    fn is_crossed(&self, [x, y]: PointE7) -> bool {
        let passes = |a: PointE7, b: PointE7| (a[1] > y) != (b[1] > y);
        let [min, max] = self.bounds;
        if x > max[0] || y < min[1] || y > max[1] {
            return false;
        }
        if x < min[0] {
            // All of it is to the east: only its ends matter.
            return passes(self.points[0], self.points[self.points.len() - 1]);
        }
        let is_east = |a: PointE7, b: PointE7| {
            let from_a = |p: PointE7| [0, 1].map(|i| i64::from(p[i]) - i64::from(a[i]));
            let ([bx, by], [px, py]) = (from_a(b), from_a([x, y]));
            (px * by < py * bx) == (by > 0)
        };
        let crossed = self.points.windows(2).filter(|s| passes(s[0], s[1]) && is_east(s[0], s[1]));
        crossed.count() % 2 == 1
    }
}

impl Localities {
    /// Reads the file, or none: the towns are optional, so what goes wrong is
    /// only logged.
    pub fn load(path: Option<&Path>) -> Localities {
        let Some(path) = path else {
            tracing::info!("TM_BOUNDARIES_PATH is not set: places have no town");
            return Localities::default();
        };
        let started = Instant::now();
        match Localities::read(path) {
            Ok((localities, incomplete)) => {
                let points: usize = localities.lines.iter().map(|l| l.points.len()).sum();
                tracing::info!(
                    path = %path.display(),
                    municipalities = localities.towns.len(),
                    incomplete,
                    heap_mb = points * size_of::<PointE7>() / 1_000_000,
                    ms = started.elapsed().as_millis(),
                    "boundaries read"
                );
                localities
            }
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "no boundaries: places have no town");
                Localities::default()
            }
        }
    }

    /// With the number of municipalities that are not whole in the file.
    fn read(path: &Path) -> Result<(Localities, usize), osmpbf::Error> {
        type Ways = Vec<(i64, Box<[PointE7]>)>;
        type Relations = Vec<(i64, Town, Vec<i64>)>;
        let (ways, mut relations): (Ways, Relations) = ElementReader::from_path(path)?
            .par_map_reduce(
                |element| match element {
                    Element::Way(way) => {
                        let points = way.node_locations();
                        let points = points.map(|p| [p.decimicro_lon(), p.decimicro_lat()]);
                        (vec![(way.id(), points.collect())], Vec::new())
                    }
                    Element::Relation(relation) => {
                        let town = municipality(relation.tags());
                        let members = relation.members();
                        let ways = members.filter(|m| m.member_type == RelMemberType::Way);
                        let ways = ways.map(|m| m.member_id).collect();
                        (Vec::new(), town.map(|town| (relation.id(), town, ways)).into_iter().collect())
                    }
                    _ => Default::default(),
                },
                Default::default,
                |mut all, mut more| {
                    all.0.append(&mut more.0);
                    all.1.append(&mut more.1);
                    all
                },
            )?;
        relations.sort_unstable_by_key(|r| r.0);
        let ways: Ways = ways.into_iter().filter(|(_, points)| !points.is_empty()).collect();
        let numbers: HashMap<i64, u32> = ways.iter().map(|w| w.0).zip(0..).collect();
        let line = |(_, points): (i64, Box<[PointE7]>)| Line {
            bounds: bounds(points.iter().copied()),
            points,
        };
        let lines: Vec<Line> = ways.into_iter().map(line).collect();
        let whole = |(_, town, ways): (i64, Town, Vec<i64>)| {
            let known = ways.iter().map(|way| numbers.get(way).copied());
            let known: Box<[u32]> = known.collect::<Option<_>>()?;
            let own = known.iter().map(|&l| &lines[l as usize]);
            let bounds = is_closed(own.clone()).then(|| bounds(own.flat_map(|l| l.bounds)))?;
            Some((Arc::new(town), Area { lines: known, bounds }))
        };
        let municipalities = relations.len();
        let (towns, areas): (Vec<_>, Vec<_>) = relations.into_iter().filter_map(whole).unzip();
        let incomplete = municipalities - towns.len();
        Ok((Localities { towns, areas, lines }, incomplete))
    }

    /// The position in `towns` of the one that holds each point, `[lon, lat]`.
    pub fn towns_of(&self, points: &[[f64; 2]]) -> Vec<Option<usize>> {
        let e7 = |deg: f64| (deg * 1e7).round() as i32;
        let mut by_lat: Vec<(PointE7, usize)> =
            points.iter().map(|p| p.map(e7)).zip(0..).collect();
        by_lat.sort_unstable_by_key(|(p, _)| p[1]);
        // The points of each municipality, instead of the municipality of each
        // point: it takes no index but this order.
        let inside = |area: &Area| -> Vec<usize> {
            let [min, max] = area.bounds;
            let from = by_lat.partition_point(|(p, _)| p[1] < min[1]);
            let level = by_lat[from..].iter().take_while(|(p, _)| p[1] <= max[1]);
            let near = level.filter(|(p, _)| (min[0]..=max[0]).contains(&p[0]));
            let is_inside = |p: PointE7| {
                let own = area.lines.iter().map(|&l| &self.lines[l as usize]);
                own.filter(|l| l.is_crossed(p)).count() % 2 == 1
            };
            near.filter(|(p, _)| is_inside(*p)).map(|&(_, i)| i).collect()
        };
        let found: Vec<Vec<usize>> = self.areas.par_iter().map(inside).collect();
        let mut towns = vec![None; points.len()];
        for (town, inside) in found.into_iter().enumerate() {
            for point in inside {
                towns[point] = Some(town);
            }
        }
        towns
    }
}

/// The municipality with these tags: `None` for a province or a region, and for
/// what is not in Italy.
fn municipality<'a>(tags: impl Iterator<Item = (&'a str, &'a str)>) -> Option<Town> {
    let (mut name, mut italian, mut is_italian, mut is_municipality) = (None, None, false, false);
    for (key, value) in tags {
        match key {
            "name" => name = Some(value),
            "name:it" => italian = Some(value),
            "ref:ISTAT" => is_italian = true,
            "admin_level" => is_municipality = value == "8",
            _ => {}
        }
    }
    let name = name.filter(|_| is_italian && is_municipality)?;
    let italian = italian.unwrap_or(name);
    // `Bolzano - Bozen` or `Casteddu/Cagliari`, in any order. A hyphen without
    // spaces is part of a name.
    let names = name.split(" - ").flat_map(|part| part.split('/')).map(str::trim);
    Some(Town {
        name: italian.into(),
        other_names: names.filter(|&n| n != italian && name != italian).map(Box::from).collect(),
    })
}

/// Whether the lines can be joined into rings: each end meets another one.
fn is_closed<'a>(lines: impl Iterator<Item = &'a Line>) -> bool {
    let mut ends: Vec<PointE7> =
        lines.flat_map(|l| [l.points[0], l.points[l.points.len() - 1]]).collect();
    ends.sort_unstable();
    !ends.is_empty() && ends.chunks_exact(2).all(|pair| pair[0] == pair[1])
}
