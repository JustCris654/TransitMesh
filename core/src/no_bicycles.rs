//! Where nobody may take a bicycle or a kick scooter, not even pushed. The map does not
//! say it: there `bicycle=no` is a street where nobody rides.

use serde::Deserialize;
use tm_contract::Bbox;

use crate::geo::{contains, extent, ring_contains};

/// The areas of `TM_NO_BICYCLES_FILE`, each with its box and its closed ring.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NoBicycles(Vec<(Bbox, Ring)>);

type Ring = Vec<[f64; 2]>;

#[derive(Deserialize)]
struct Collection {
    features: Vec<Feature>,
}

#[derive(Deserialize)]
struct Feature {
    geometry: Polygon,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Polygon {
    Polygon { coordinates: Vec<Ring> },
}

impl NoBicycles {
    /// From a GeoJSON `FeatureCollection` of polygons without holes.
    pub fn parse(raw: &str) -> Result<NoBicycles, String> {
        let areas: Collection = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        let area = |Feature { geometry: Polygon::Polygon { mut coordinates } }: Feature| {
            let ring = coordinates.pop().filter(|_| coordinates.is_empty());
            let ring = ring.filter(|ring| ring.len() > 3 && ring.first() == ring.last());
            let ring = ring.ok_or("an area is one closed ring, without holes")?;
            Ok((extent(ring.iter().copied()).expect("it has points"), ring))
        };
        areas.features.into_iter().map(area).collect::<Result<_, _>>().map(NoBicycles)
    }

    pub fn contains(&self, point: [f64; 2]) -> bool {
        self.0.iter().any(|(bbox, ring)| contains(*bbox, point) && ring_contains(ring, point))
    }
}

#[cfg(test)]
mod tests {
    use super::NoBicycles;

    #[test]
    fn the_file_of_the_repository_holds_venice_and_not_the_way_to_its_station() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../feeds/no-bicycles.geojson");
        let areas = NoBicycles::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
        let [san_marco, giudecca, murano, burano] =
            [[12.3388, 45.4341], [12.328, 45.4265], [12.3535, 45.4575], [12.417, 45.4855]];
        assert!([san_marco, giudecca, murano, burano].into_iter().all(|p| areas.contains(p)));
        let [piazzale_roma, station, tronchetto, lido, sant_erasmo] =
            [[12.3185, 45.438], [12.321, 45.441], [12.305, 45.4415], [12.3685, 45.418], [12.4, 45.455]];
        let open = [piazzale_roma, station, tronchetto, lido, sant_erasmo];
        assert!(!open.into_iter().any(|p| areas.contains(p)));
    }

    #[test]
    fn rejects_what_is_not_an_area() {
        let file = |kind: &str, rings: &str| {
            format!(r#"{{"features": [{{"geometry": {{"type": "{kind}", "coordinates": {rings}}}}}]}}"#)
        };
        let ring = "[[0, 0], [1, 0], [1, 1], [0, 0]]";
        assert!(NoBicycles::parse(&file("Polygon", &format!("[{ring}]"))).is_ok());
        let holed = format!("[{ring}, {ring}]");
        for (kind, rings) in [("Point", "[0, 0]"), ("Polygon", &*holed), ("Polygon", "[[[0, 0], [1, 0], [1, 1]]]")] {
            assert!(NoBicycles::parse(&file(kind, rings)).is_err(), "{kind} {rings}");
        }
    }
}
