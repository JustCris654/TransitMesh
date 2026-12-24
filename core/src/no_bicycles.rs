//! Where nobody may take a bicycle or a kick scooter, not even pushed. The map does not
//! say it: there `bicycle=no` is a street where nobody rides.

use crate::geo::ring_contains;

/// The old town of Venezia with the Giudecca, San Michele and Murano, as a closed
/// ring of `[lon, lat]`. By article 40 of the municipal regulation
/// <https://www.comune.venezia.it/sites/comune.venezia.it/files/page/files/Regolamento%20SPU%20aggiornato%20delibera%206%20del%202024.pdf>
/// it is free to take one to Piazzale Roma, to the Tronchetto and to the port, and to push
/// it from Piazzale Roma over the Ponte della Costituzione to the station.
const VENEZIA: &[[f64; 2]] = &[
    [12.3150, 45.4450], [12.3170, 45.4441], [12.3185, 45.4433], [12.3212, 45.4419],
    [12.3223, 45.4412], [12.3224, 45.4407], [12.3208, 45.4394], [12.3198, 45.4388],
    [12.3198, 45.4371], [12.3183, 45.4371], [12.3174, 45.4375], [12.3160, 45.4367],
    [12.3157, 45.4343], [12.3122, 45.4334], [12.3115, 45.4331], [12.3118, 45.4323],
    [12.3186, 45.4322], [12.3186, 45.4300], [12.3060, 45.4300], [12.3060, 45.4220],
    [12.3500, 45.4220], [12.3710, 45.4240], [12.3730, 45.4380], [12.3650, 45.4480],
    [12.3650, 45.4660], [12.3400, 45.4660], [12.3150, 45.4450],
];

/// Burano, Mazzorbo and Torcello, by the same article.
const BURANO: &[[f64; 2]] = &[
    [12.3990, 45.4790], [12.4250, 45.4790], [12.4250, 45.5060], [12.3990, 45.5060],
    [12.3990, 45.4790],
];

pub fn contains(point: [f64; 2]) -> bool {
    let [lon, lat] = point;
    // Most of the map is elsewhere.
    (12.3..12.43).contains(&lon)
        && (45.42..45.51).contains(&lat)
        && [VENEZIA, BURANO].iter().any(|ring| ring_contains(ring, point))
}

#[cfg(test)]
mod tests {
    #[test]
    fn holds_the_old_town_and_not_the_way_to_its_station() {
        let [san_marco, giudecca, murano, burano] =
            [[12.3388, 45.4341], [12.328, 45.4265], [12.3535, 45.4575], [12.417, 45.4855]];
        assert!([san_marco, giudecca, murano, burano].into_iter().all(super::contains));
        let [piazzale_roma, station, tronchetto, lido, sant_erasmo] =
            [[12.3185, 45.438], [12.321, 45.441], [12.305, 45.4415], [12.3685, 45.418], [12.4, 45.455]];
        let open = [piazzale_roma, station, tronchetto, lido, sant_erasmo];
        assert!(!open.into_iter().any(super::contains));
    }
}
