//! Areas where nobody may take a bicycle or a kick scooter, not even pushed, and the
//! map does not say so with `bicycle:pushing=no`.

use serde::Deserialize;
use tm_contract::Bbox;

use crate::geo::{contains, extent, lines_meet, overlap, ring_contains};

/// The areas of `TM_NO_BICYCLES_FILE`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NoBicycles(Vec<Area>);

#[derive(Debug, Clone, PartialEq)]
struct Area {
    name: String,
    bbox: Bbox,
    /// Closed: the last point is the first one.
    ring: Vec<[f64; 2]>,
}

#[derive(Deserialize)]
struct Collection {
    #[serde(rename = "type")]
    kind: String,
    features: Vec<Feature>,
}

#[derive(Deserialize)]
struct Feature {
    properties: Option<Properties>,
    geometry: serde_json::Value,
}

#[derive(Deserialize)]
struct Properties {
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Geometry {
    Polygon { coordinates: [Vec<[f64; 2]>; 1] },
}

impl NoBicycles {
    /// From a GeoJSON `FeatureCollection` of polygons without holes.
    pub fn parse(raw: &str) -> Result<NoBicycles, String> {
        let file: Collection = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        if file.kind != "FeatureCollection" {
            return Err(format!("a GeoJSON FeatureCollection is needed, not a {}", file.kind));
        }
        let area = |(i, feature): (usize, Feature)| {
            let name = feature.properties.and_then(|p| p.name);
            let name = name.unwrap_or_else(|| format!("area {}", i + 1));
            let ring = match serde_json::from_value(feature.geometry) {
                Ok(Geometry::Polygon { coordinates: [ring] }) => ring,
                Err(e) => return Err(format!("{name}: one Polygon without holes is needed: {e}")),
            };
            if ring.len() < 4 || ring.first() != ring.last() {
                return Err(format!("{name}: the ring has to end where it starts"));
            }
            let is_on_earth = |&[lon, lat]: &[f64; 2]| lon.abs() <= 180.0 && lat.abs() <= 90.0;
            if !ring.iter().all(is_on_earth) {
                return Err(format!("{name}: a point is [longitude, latitude] in degrees"));
            }
            let bbox = extent(ring.iter().copied()).expect("it has points");
            Ok(Area { name, bbox, ring })
        };
        file.features.into_iter().enumerate().map(area).collect::<Result<_, _>>().map(NoBicycles)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn names(&self) -> String {
        self.0.iter().map(|area| area.name.as_str()).collect::<Vec<_>>().join(", ")
    }

    pub fn contains(&self, point: [f64; 2]) -> bool {
        let holds = |area: &Area| contains(area.bbox, point) && ring_contains(&area.ring, point);
        self.0.iter().any(holds)
    }

    /// Whether a part of the line between two points is in an area.
    pub fn touches(&self, line: [[f64; 2]; 2]) -> bool {
        let bbox = extent(line.into_iter()).expect("it has two points");
        let mut near = self.0.iter().filter(|area| overlap(area.bbox, bbox));
        near.any(|Area { ring, .. }| {
            ring_contains(ring, line[0]) || ring.windows(2).any(|side| lines_meet(line, [side[0], side[1]]))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::NoBicycles;

    #[test]
    fn says_what_is_wrong_with_a_file() {
        let file = |kind: &str, rings: &str| {
            let geometry = format!(r#"{{"type": "{kind}", "coordinates": {rings}}}"#);
            let feature = format!(r#"{{"properties": {{"name": "Old town"}}, "geometry": {geometry}}}"#);
            NoBicycles::parse(&format!(r#"{{"type": "FeatureCollection", "features": [{feature}]}}"#))
        };
        let ring = "[[10, 46], [11, 46], [11, 47], [10, 46]]";
        let areas = file("Polygon", &format!("[{ring}]")).unwrap();
        assert!(areas.contains([10.9, 46.5]) && !areas.contains([10.1, 46.5]));
        for (kind, rings) in [
            ("Point", "[10, 46]".to_owned()),
            ("Polygon", format!("[{ring}, {ring}]")),
            ("Polygon", "[[[10, 46], [11, 46], [11, 47], [10, 47]]]".into()),
            ("Polygon", "[[[46, 100], [46, 101], [47, 101], [46, 100]]]".into()),
        ] {
            let error = file(kind, &rings).unwrap_err();
            assert!(error.starts_with("Old town: "), "{error}");
        }
        assert!(NoBicycles::parse(r#"{"type": "Feature", "features": []}"#).is_err());
    }
}
