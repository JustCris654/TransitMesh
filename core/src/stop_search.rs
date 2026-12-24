//! Stations and stops as a traveller sees them, found by name, by area or by one
//! of their stops (`MobilityService.SearchStops`, `ListPlacesInBbox`,
//! `GetPlaces`).
//!
//! The index belongs to a planner generation. It holds **places**: what a
//! traveller sees as one station or stop, whatever the number of platforms,
//! road sides and feeds behind it.
//!
//! Two stops share a place when their names agree and they are close.
//! Names are compared as sets of words, without the marks that say "this is a
//! station" (`Stazione`, `F.S.`, `Metro`, `M1`) and without a platform code at the
//! end:
//!
//! - equal names, at most [`SAME_NAME_M`] apart: one place;
//! - one name contained in the other (`Trento` and `Trento Stazione Centrale`):
//!   one place only if both are stations, that is served by rail or marked as
//!   one. `Trento Via Roma` next to the station of Trento is another place;
//! - two stations of which one is served by rail can be [`STATION_M`] apart.
//!
//! Two operators can call one airport or bus station by names that do not agree
//! (`Aeroporto Marco Polo`, `Venezia Aeroporto`). There it is enough that both say
//! what the place is ([`Hub`]):
//!
//! - two airports, at most [`AIRPORT_M`] apart: one place. A stop `Via Aeroporto`
//!   is no airport;
//! - two bus stations, at most [`BUS_STATION_M`] apart: one place. The same for a
//!   bus station and a stop or railway station whose name is contained in its own
//!   (`Arezzo` and `Arezzo Terminal`).
//!
//! Distances are measured to the leading stop of the place and never from
//! neighbour to neighbour, so stops of the same name along a road through two
//! towns do not chain into one place. Stops with one `parent_station` always
//! stay together.
//!
//! A place also has the town of its main stop ([`crate::locality`]) and is found
//! by the words of the town, in any of its languages. They never decide which
//! stops share a place, and they count less than the words of the name
//! ([`StopSearch::search`]): `rovereto` finds the station of Rovereto and what
//! else has that name, and only then the other stops of the town. For the whole
//! name of a town one of its places comes first: `bologna` finds Bologna Centrale
//! before the metro station Bologna in Rome. A whole name with the town counts as
//! a whole name: `piazza dante trento` finds the `Piazza Dante` of Trento before a
//! `Via Trento Piazza Dante` elsewhere.

use std::cmp::Reverse;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use tm_contract::{Bbox, Mode};

use crate::geo::{grown, haversine_m};
use crate::locality::{Localities, Town};
use crate::stops::{LinkedStops, StopIdx};

/// Farthest stop of the same name from the leading stop of its place.
const SAME_NAME_M: f64 = 300.0;
/// The same for a station served by rail, whose forecourt is larger.
const STATION_M: f64 = 400.0;
/// The same between two stops of an airport, from its railway station to the
/// other end of the terminal.
const AIRPORT_M: f64 = 500.0;
/// The same for a bus station: the next one can be 200 m away.
const BUS_STATION_M: f64 = 130.0;
/// Side of the cells that find the places near a stop, in degrees.
const CELL_DEG: f64 = 0.01;

/// Less far than this a place is near the traveller, or near a town.
const NEAR_M: u32 = 10_000;

const NO_PLACE: u32 = u32::MAX;

/// Every form of "Saint", so that `S. Lucia` and `Santa Lucia` find each other.
const SAINTS: [&str; 6] = ["s", "san", "sant", "santa", "santi", "santo"];
/// Words that say "this is a station".
const STATION_MARKS: [&str; 3] = ["ferrovia", "fs", "stazione"];
/// The same for a metro: `Lampugnano M1` in Milan and `Anagnina (MA)` in Rome.
const METRO_MARKS: [&str; 10] =
    ["m1", "m2", "m3", "m4", "m5", "ma", "mb", "mb1", "mc", "metro"];
/// What a word for an airport or for a bus station has in it. Some feeds write it
/// together with the next word: `CataniaAeroporto`, `Autostazione1`.
const AIRPORT: [&str; 5] = ["aeroport", "aereoport", "aerostazion", "airport", "flughafen"];
const BUS_STATION: [&str; 6] =
    ["autostazion", "autolinee", "busbahnhof", "intermodale", "movicentro", "terminal"];
/// With one of these words a stop is near an airport or on the way to it.
const NOT_THE_AIRPORT: [&str; 9] =
    ["bivio", "dir", "direzione", "fs", "militare", "str", "strada", "via", "viale"];
/// Words that carry no name and that travellers leave out.
const CONNECTIVES: [&str; 10] = [
    "d", "degli", "dei", "del", "dell", "della", "delle", "dello", "di", "nell",
];

/// A station, or a group of stops that a traveller sees as one.
#[derive(Debug)]
pub struct Place {
    pub name: Box<str>,
    /// `[lon, lat]` of the leading stop.
    pub point: [f64; 2],
    /// The municipality of that point.
    pub town: Option<Arc<Town>>,
    /// Ascending, each once.
    pub modes: Box<[Mode]>,
    /// Routes of all its stops, each once per feed.
    pub routes: u32,
    /// The leading stop, then the others, ascending.
    pub stops: Box<[StopIdx]>,
}

impl Place {
    fn has_rail(&self) -> bool {
        self.modes.contains(&Mode::Rail)
    }
}

/// Lists of numbers in one allocation.
#[derive(Debug)]
struct Lists<T> {
    /// List `i` is `items[starts[i]..starts[i + 1]]`.
    starts: Vec<u32>,
    items: Vec<T>,
}

impl<T> Lists<T> {
    fn new(lists: impl IntoIterator<Item = impl IntoIterator<Item = T>>) -> Lists<T> {
        let (mut starts, mut items) = (vec![0], Vec::new());
        for list in lists {
            items.extend(list);
            starts.push(items.len() as u32);
        }
        items.shrink_to_fit();
        Lists { starts, items }
    }

    /// The items of lists `from..to`.
    fn range(&self, from: usize, to: usize) -> &[T] {
        &self.items[self.starts[from] as usize..self.starts[to] as usize]
    }

    fn heap_bytes(&self) -> usize {
        self.starts.capacity() * 4 + self.items.capacity() * size_of::<T>()
    }
}

impl Lists<u32> {
    /// For each number below `count`, the lists that hold it, ascending.
    fn holders(&self, count: usize) -> Lists<u32> {
        let mut holders = vec![Vec::new(); count];
        for list in 0..self.starts.len() - 1 {
            for &item in self.range(list, list + 1) {
                holders[item as usize].push(list as u32);
            }
        }
        Lists::new(holders)
    }
}

/// The order of [`StopSearch::in_bbox`]: those served by rail first, then the
/// most routes, then `feed_id` and `stop_id` of the leading stop. It is the same
/// in every generation. By routes alone the bus stations of regional lines would
/// come before the largest railway stations.
pub type PlaceKey<'a> = (Reverse<bool>, Reverse<u32>, &'a str, &'a str);

#[derive(Debug)]
pub struct StopSearch {
    places: Vec<Place>,
    /// Stop -> its place, [`NO_PLACE`] without one.
    place_of: Vec<u32>,
    /// Every place with its point, by [`PlaceKey`]. The points are here too so
    /// that a scan stays in one block of memory: a whole country takes a
    /// fraction of a millisecond, and needs no cells.
    ranked: Vec<([f64; 2], u32)>,
    /// Every word of the names and of the towns, sorted; a word id is its
    /// position.
    words: Vec<Box<str>>,
    /// Word id -> the places with it in a name, ascending.
    word_places: Lists<u32>,
    /// Word id -> the places with it in the town, ascending.
    word_town_places: Lists<u32>,
    /// Place -> ids of the words of its names, ascending.
    place_words: Lists<u32>,
    /// Place -> ids of the words of its town, ascending.
    town_words: Lists<u32>,
    /// Place -> ids of the words of its own name, as its members write it, and
    /// of the names of all railway stations in it: two railways can call one
    /// station differently. Ascending.
    place_own: Lists<u32>,
    /// Place -> [`key_hash`] of each of its names, with and without the town.
    place_names: Lists<u64>,
    /// [`key_hash`] of each name of a town -> the towns with that name.
    towns: HashMap<u64, Vec<Arc<Town>>>,
}

/// Stops that belong together whatever their names: a stop alone, or all
/// those of one `parent_station`.
struct Unit {
    /// The stop that gives the name and the position.
    head: StopIdx,
    stops: Vec<StopIdx>,
    /// Word ids of [`name_key`].
    key: Vec<u32>,
    is_station: bool,
    has_rail: bool,
    hub: Option<Hub>,
    /// Named in English by an operator from abroad: `Venice Airport`.
    is_english: bool,
    routes: usize,
}

/// A place that every operator names in its own way.
#[derive(Clone, Copy, PartialEq)]
enum Hub {
    Airport,
    BusStation,
}

impl StopSearch {
    /// `routes_of` gives, for each stop, the mode and the number of the routes
    /// that serve it. Stops without a route or without a street are left out:
    /// no journey can start or end there. `feed_ids` are those of the graphs.
    pub fn build(
        stops: &LinkedStops,
        feed_ids: &[&str],
        routes_of: &[Vec<(Mode, u32)>],
        localities: &Localities,
    ) -> StopSearch {
        let names: Vec<Vec<String>> = stops.stops.iter().map(|s| split_words(&s.name)).collect();
        // Per town its names.
        let town_names: Vec<Vec<Vec<String>>> =
            localities.towns.iter().map(|t| t.names().map(split_words).collect()).collect();
        let vocabulary: BTreeSet<&str> = names
            .iter()
            .chain(town_names.iter().flatten())
            .flatten()
            .map(String::as_str)
            .chain(SAINTS)
            .chain(["fs", "stazione"])
            .collect();
        let words: Vec<Box<str>> = vocabulary.into_iter().map(Box::from).collect();
        let id = |word: &str| word_id(&words, word).expect("a word of the vocabulary");
        let key = |stop: StopIdx| key_ids(&names[stop as usize], id);

        let mut units = units(stops, routes_of, &names, key);
        let alone = (0..units.len()).map(|u| vec![u]);
        let groups = group(stops, &mut units, alone, name_reach_m);
        // Whole places, so that no stop leaves those of its name for a nearer hub.
        let groups = group(stops, &mut units, groups, hub_reach_m);
        let point = |stop: StopIdx| [stops.stop(stop).lon, stops.stop(stop).lat];
        let heads: Vec<[f64; 2]> = groups.iter().map(|m| point(units[m[0]].head)).collect();
        let town_of = localities.towns_of(&heads);

        let town_words = town_names.iter().map(|t| t.iter().flatten().flat_map(|w| spellings(w)));
        let town_words: Vec<BTreeSet<u32>> = town_words.map(|w| w.map(id).collect()).collect();
        let town_keys = town_names.iter().map(|t| t.iter().map(|name| key_ids(name, id)));
        let town_keys: Vec<Vec<Vec<u32>>> = town_keys.map(Vec::from_iter).collect();
        let mut towns: HashMap<u64, Vec<Arc<Town>>> = HashMap::new();
        for (town, keys) in localities.towns.iter().zip(&town_keys) {
            for key in keys {
                towns.entry(key_hash(key)).or_default().push(town.clone());
            }
        }
        let mut places = Vec::with_capacity(groups.len());
        let mut place_words: Vec<BTreeSet<u32>> = Vec::with_capacity(groups.len());
        let mut place_own: Vec<BTreeSet<u32>> = Vec::with_capacity(groups.len());
        let mut place_names: Vec<BTreeSet<u64>> = Vec::with_capacity(groups.len());
        for (members, &town) in groups.into_iter().zip(&town_of) {
            let leader = &units[members[0]];
            let mut all: Vec<StopIdx> = members
                .iter()
                .flat_map(|&u| units[u].stops.iter().copied())
                .collect();
            all.sort_unstable_by_key(|&s| (s != leader.head, s));
            let routes: BTreeSet<_> = all
                .iter()
                .flat_map(|&s| {
                    routes_of[s as usize]
                        .iter()
                        .map(move |r| (stops.graph(s), r))
                })
                .collect();
            let modes: BTreeSet<Mode> = routes.iter().map(|(_, (mode, _))| *mode).collect();
            let mut found_by: BTreeSet<u32> = BTreeSet::new();
            if leader.has_rail {
                found_by.extend(["fs", "stazione"].map(id));
            }
            let words = all.iter().flat_map(|&s| &names[s as usize]);
            found_by.extend(words.flat_map(|w| spellings(w)).map(id));
            place_words.push(found_by);
            let namesake = namesake(&units, &members);
            let is_own = |u: &Unit| u.key == namesake.key || u.has_rail;
            let own = members.iter().filter(|&&u| is_own(&units[u]));
            let own = own.flat_map(|&u| &names[units[u].head as usize]);
            let own = own.filter(|w| !METRO_MARKS.contains(&w.as_str()));
            place_own.push(own.map(|w| id(w)).collect());
            let keys: BTreeSet<Vec<u32>> = all.iter().map(|&s| key(s)).collect();
            let with_town = |key: &Vec<u32>, town: &Vec<u32>| {
                let both: BTreeSet<u32> = key.iter().chain(town).copied().collect();
                key_hash(&Vec::from_iter(both))
            };
            // Not for a stop that is only called `Stazione`: the name of the town
            // alone is not its name.
            let named = keys.iter().filter(|key| !key.is_empty());
            let in_town = named.flat_map(|key| {
                town.into_iter().flat_map(|t| &town_keys[t]).map(|town| with_town(key, town))
            });
            place_names.push(keys.iter().map(|key| key_hash(key)).chain(in_town).collect());
            places.push(Place {
                name: place_name(stops, &units, &members, namesake).into(),
                point: point(leader.head),
                town: town.map(|t| localities.towns[t].clone()),
                modes: modes.into_iter().collect(),
                routes: routes.len() as u32,
                stops: all.into(),
            });
        }
        let place_words = Lists::new(place_words);
        let town_words = town_of.iter().map(|t| t.iter().flat_map(|&t| &town_words[t]).copied());
        let town_words = Lists::new(town_words);
        let mut place_of = vec![NO_PLACE; stops.stops.len()];
        for (place, number) in places.iter().zip(0..) {
            for &stop in &place.stops {
                place_of[stop as usize] = number;
            }
        }
        let mut ranked: Vec<([f64; 2], u32)> =
            places.iter().zip(0..).map(|(p, number)| (p.point, number)).collect();
        ranked.sort_unstable_by_key(|&(_, p)| place_key(&places[p as usize], stops, feed_ids));
        StopSearch {
            places,
            place_of,
            ranked,
            word_places: place_words.holders(words.len()),
            word_town_places: town_words.holders(words.len()),
            place_words,
            town_words,
            place_own: Lists::new(place_own),
            place_names: Lists::new(place_names),
            towns,
            words,
        }
    }

    /// The best `limit` places with, for every word of `query`, a word that
    /// starts with it, in the name or in the town. In order:
    ///
    /// 1. for the whole name of a town, its first place by the rules below: for
    ///    `aosta` a stop of Aosta, and not a station of Naples with that word.
    ///    With it, in the order of all rules but the fifth, come the stations
    ///    that have the words in their own name and the places with that whole
    ///    name, if they are in the town, or near that first place or `near`: for
    ///    somebody in Rome, `ottaviano` is also the metro station;
    /// 2. the fewest words of the query that are only in the town, none when the
    ///    query is the whole name with the town;
    /// 3. every word of the query is a whole word of the place. A last word of
    ///    one or two letters is half typed, and always counts as one: for
    ///    `roma t` Roma Termini comes before a `Via Roma T.`;
    /// 4. the fewest words of the query that are not in the own name of the
    ///    place, nor in one that another railway gives it, but only in that of a
    ///    bus stop merged into it: `venezia` does not find Vicenza first, for
    ///    its stop `Vicenza FS Viale Venezia`, nor `me` a station for its stop
    ///    `Metro A`. None when the query is one of its whole names, also with the
    ///    town. A whole word for what the place is does not count: `terminal`
    ///    next to the station `Arezzo` finds it, for its stop `Arezzo Terminal`;
    /// 5. less than [`NEAR_M`] from `near`, if rule 3 holds: `ospedale` finds
    ///    the hospital of the city before a station `Ospedale` far away. For a
    ///    word that is not typed to its end the large stations help more;
    /// 6. rail;
    /// 7. the query is the whole name, and first of all the name alone:
    ///    `genova brignole` finds the station `Genova Brignole` before the metro
    ///    stop `Brignole`, which has that name only with its town;
    /// 8. the number of routes, in steps (1 to 3, 4 to 15, 16 to 63, ...), so
    ///    that one route more does not hide a place much closer to `near`;
    /// 9. the distance to `near` (`[lon, lat]`). For the name of a town all its
    ///    places from [`NEAR_M`] on are equally far: from Venice, `milano` is
    ///    Milano Centrale, and not the station on this side of Milan;
    /// 10. the number of routes.
    pub fn search(&self, query: &str, near: Option<[f64; 2]>, limit: usize) -> Vec<&Place> {
        let split = split_words(query);
        let mut wanted: Vec<&str> = split.iter().map(String::as_str).collect();
        if !wanted.iter().all(|w| CONNECTIVES.contains(w)) {
            wanted.retain(|w| !CONNECTIVES.contains(w));
        }
        wanted.sort_unstable();
        wanted.dedup();
        // The ids of the words that start with each wanted word. The wanted
        // word itself, when it is one, is the first of them.
        let ranges: Vec<(u32, u32)> = wanted
            .iter()
            .map(|w| {
                let from = self.words.partition_point(|x| **x < **w);
                let count = self.words[from..].partition_point(|x| x.starts_with(w));
                (from as u32, (from + count) as u32)
            })
            .collect();
        let places_of = |&(from, to): &(u32, u32)| {
            [&self.word_places, &self.word_town_places].map(|l| l.range(from as usize, to as usize))
        };
        // No word at all finds nothing.
        let count = |[named, in_town]: &[&[u32]; 2]| named.len() + in_town.len();
        let rarest = ranges.iter().map(places_of).min_by_key(count);
        let Some([named, in_town]) = rarest else {
            return Vec::new();
        };
        let distinct = |mut places: Vec<u32>| {
            places.sort_unstable();
            places.dedup();
            places
        };
        let is_word = |w: &str| word_id(&self.words, w).is_some();
        let name = split
            .iter()
            .all(|w| is_word(w) || CONNECTIVES.contains(&w.as_str()))
            .then(|| {
                key_hash(&key_ids(&split, |w| {
                    word_id(&self.words, w).expect("checked above")
                }))
            });
        // The last letter of `trieste a` starts a word, it is no platform code.
        let is_letter = split.last().is_some_and(|w| w.len() == 1);
        let towns = name.filter(|_| !is_letter).and_then(|n| self.towns.get(&n));
        let mut candidates = distinct(named.to_vec());
        // With one word, the places that only have it in the town come last,
        // except in the town of that name.
        if ranges.len() > 1 || candidates.len() < limit || towns.is_some() {
            candidates = distinct([&candidates, in_town].concat());
        }

        let half = split.last().filter(|w| w.len() < 3);
        let is_in_town = |p: &Place| {
            let mut towns = towns.into_iter().flatten();
            p.town.as_ref().is_some_and(|town| towns.any(|t| Arc::ptr_eq(t, town)))
        };
        let mut found: Vec<_> = candidates
            .into_iter()
            .filter_map(|p| {
                let i = p as usize;
                let words = self.place_words.range(i, i + 1);
                let own = self.place_own.range(i, i + 1);
                let town = self.town_words.range(i, i + 1);
                let (mut is_whole, mut by_town, mut foreign) = (true, 0, 0);
                for (&(from, to), wanted) in ranges.iter().zip(&wanted) {
                    let first_of = |words: &[u32]| {
                        let first = words.get(words.partition_point(|&w| w < from));
                        first.copied().filter(|&w| w < to)
                    };
                    let is_typed = |first: u32| {
                        half.is_some_and(|half| half == wanted)
                            || first == from && *self.words[from as usize] == **wanted
                    };
                    let Some(first) = first_of(words) else {
                        is_whole &= is_typed(first_of(town)?);
                        by_town += 1;
                        continue;
                    };
                    is_whole &= is_typed(first);
                    // Station marks and forms of "Saint", also half typed, are
                    // not names. `Metro` and `Autostazione` are none when they
                    // are typed whole or next to another word: `me` alone is
                    // Mestre.
                    let word = &*self.words[first as usize];
                    let is_name = !SAINTS.iter().any(|s| s.starts_with(wanted))
                        && !STATION_MARKS.contains(&word)
                        && !(is_kind(word)
                            && (ranges.len() > 1 || word == *wanted && word.len() > 2));
                    foreign += u32::from(is_name && !own.iter().any(|w| (from..to).contains(w)));
                }
                let place = &self.places[i];
                let is_exact =
                    is_whole && name.is_some_and(|n| self.place_names.range(i, i + 1).contains(&n));
                let far_m = if is_in_town(place) { NEAR_M } else { u32::MAX };
                let distance_m =
                    near.map_or(0, |n| haversine_m(n, place.point) as u32).min(far_m);
                Some((
                    (
                        // Rule 1, set below.
                        true,
                        if is_exact { 0 } else { by_town },
                        Reverse(is_whole),
                        if is_exact { 0 } else { foreign },
                        // Rule 5, set below.
                        false,
                        Reverse(place.has_rail()),
                        Reverse(is_exact),
                        by_town,
                        Reverse(place.routes.ilog(4)),
                        distance_m,
                        Reverse(place.routes),
                        p,
                    ),
                    is_exact || (by_town, foreign) == (0, 0) && place.has_rail(),
                    place,
                ))
            })
            .collect();
        let first_of_town = found.iter_mut().filter(|f| is_in_town(f.2)).min_by_key(|f| f.0);
        if let Some((key, _, town)) = first_of_town {
            key.0 = false;
            let at = [Some(town.point), near];
            for (key, _, place) in found.iter_mut().filter(|f| f.1) {
                let is_near = |at| haversine_m(at, place.point) < NEAR_M.into();
                key.0 &= !(is_in_town(place) || at.into_iter().flatten().any(is_near));
            }
        }
        for (key, ..) in &mut found {
            let (is_other, _, Reverse(is_whole), .., distance_m, _, _) = *key;
            key.4 = is_other && is_whole && distance_m >= NEAR_M;
        }
        if found.len() > limit {
            found.select_nth_unstable_by_key(limit, |f| f.0);
            found.truncate(limit);
        }
        found.sort_unstable_by_key(|f| f.0);
        found.into_iter().map(|f| f.2).collect()
    }

    /// The place of a stop: `None` for one without a route or a street.
    pub fn place_of(&self, stop: StopIdx) -> Option<&Place> {
        self.places.get(self.place_of[stop as usize] as usize)
    }

    /// The places inside `bbox` that come after `after`, by [`PlaceKey`].
    /// `key` gives the one of a place of this index.
    pub fn in_bbox<'a>(
        &'a self,
        [min_lon, min_lat, max_lon, max_lat]: Bbox,
        after: Option<PlaceKey>,
        key: impl Fn(&'a Place) -> PlaceKey<'a>,
    ) -> impl Iterator<Item = &'a Place> {
        let place = |&(_, p): &([f64; 2], u32)| &self.places[p as usize];
        let start = after.map_or(0, |after| self.ranked.partition_point(|r| key(place(r)) <= after));
        let is_inside = move |&&([lon, lat], _): &&([f64; 2], u32)| {
            (min_lon..=max_lon).contains(&lon) && (min_lat..=max_lat).contains(&lat)
        };
        self.ranked[start..].iter().filter(is_inside).map(place)
    }

    pub fn place_count(&self) -> usize {
        self.places.len()
    }

    pub fn approx_heap_bytes(&self) -> usize {
        let words = self.words.iter().map(|w| size_of::<Box<str>>() + w.len());
        let places = self.places.iter().map(|p| {
            size_of::<Place>()
                + p.name.len()
                + p.modes.len() * size_of::<Mode>()
                + p.stops.len() * 4
        });
        words.sum::<usize>()
            + places.sum::<usize>()
            + self.place_of.capacity() * 4
            + self.ranked.capacity() * size_of::<([f64; 2], u32)>()
            + self.word_places.heap_bytes()
            + self.word_town_places.heap_bytes()
            + self.place_words.heap_bytes()
            + self.town_words.heap_bytes()
            + self.place_own.heap_bytes()
            + self.place_names.heap_bytes()
            + self.towns.capacity() * size_of::<(u64, Vec<Arc<Town>>)>()
    }
}

pub fn place_key<'a>(
    place: &Place,
    stops: &'a LinkedStops,
    feed_ids: &[&'a str],
) -> PlaceKey<'a> {
    let head = place.stops[0];
    let feed_id = feed_ids[stops.graph(head) as usize];
    (
        Reverse(place.has_rail()),
        Reverse(place.routes),
        feed_id,
        &stops.stop(head).stop_id,
    )
}

/// The units of all stops with a route and a street, those that lead a place first.
fn units(
    stops: &LinkedStops,
    routes_of: &[Vec<(Mode, u32)>],
    names: &[Vec<String>],
    key: impl Fn(StopIdx) -> Vec<u32>,
) -> Vec<Unit> {
    let has_rail = |s: StopIdx| routes_of[s as usize].iter().any(|r| r.0 == Mode::Rail);
    let mut units: Vec<Vec<StopIdx>> = Vec::new();
    let mut by_parent: HashMap<(u16, &str), usize> = HashMap::new();
    let is_usable =
        |s: &StopIdx| !routes_of[*s as usize].is_empty() && stops.snaps[*s as usize].is_some();
    for s in (0..stops.stops.len() as StopIdx).filter(is_usable) {
        let parent = stops.stop(s).parent_station.as_deref();
        match parent.map(|p| by_parent.entry((stops.graph(s), p)).or_insert(units.len())) {
            Some(&mut unit) if unit < units.len() => units[unit].push(s),
            _ => units.push(vec![s]),
        }
    }
    let mut units: Vec<Unit> = units
        .into_iter()
        .map(|stops| {
            let routes = |s: StopIdx| routes_of[s as usize].len();
            let head = *stops
                .iter()
                .max_by_key(|&&s| (has_rail(s), routes(s), Reverse(s)))
                .expect("a unit has a stop");
            let name = &names[head as usize];
            let has_rail = stops.iter().any(|&s| has_rail(s));
            Unit {
                head,
                key: key(head),
                is_station: has_rail || name.iter().any(|w| is_station_mark(w)),
                has_rail,
                hub: hub(name),
                is_english: name.iter().any(|w| matches!(w.as_str(), "airport" | "station")),
                routes: routes(head),
                stops,
            }
        })
        .collect();
    units.sort_by_key(|u| (!u.has_rail, !u.is_station, Reverse(u.routes), u.head));
    units
}

/// Joins the groups that are one place, by the distance that `reach_m` allows
/// between their leaders. A group is the positions in `units` of its members, its
/// leader first; the groups are in the order of their leaders.
fn group(
    stops: &LinkedStops,
    units: &mut [Unit],
    groups: impl IntoIterator<Item = Vec<usize>>,
    reach_m: fn(&Unit, &Unit) -> Option<f64>,
) -> Vec<Vec<usize>> {
    let point = |u: &Unit| {
        let s = stops.stop(u.head);
        [s.lon, s.lat]
    };
    let mut places: Vec<Vec<usize>> = Vec::new();
    let mut by_cell: HashMap<[i32; 2], Vec<usize>> = HashMap::new();
    for group in groups {
        let unit = &units[group[0]];
        let at = point(unit);
        let cell = |deg: f64| (deg / CELL_DEG) as i32;
        // No reach is longer than that of an airport.
        let near = grown([at[0], at[1], at[0], at[1]], AIRPORT_M);
        let [west, south, east, north] = near.map(cell);
        // The same name first, then the same hub, then rail, then the nearest.
        let best = (west..=east)
            .flat_map(|x| (south..=north).map(move |y| [x, y]))
            .filter_map(|cell| by_cell.get(&cell))
            .flatten()
            .filter_map(|&p| {
                let leader = &units[places[p][0]];
                let reach_m = reach_m(leader, unit)?;
                let distance_m = haversine_m(point(leader), at);
                let rank = (
                    leader.key != unit.key,
                    leader.hub != unit.hub,
                    !leader.has_rail,
                    distance_m as u32,
                    p,
                );
                (distance_m <= reach_m).then_some(rank)
            })
            .min();
        match best {
            Some((.., p)) => {
                // With `Nuoro Centro Intermodale` in it `Nuoro` is a bus station,
                // also for a stop that is only called `Autostazione`.
                let hub = unit.hub;
                let leader = &mut units[places[p][0]];
                leader.hub = leader.hub.or(hub);
                places[p].extend(group);
            }
            None => {
                by_cell.entry(at.map(cell)).or_default().push(places.len());
                places.push(group);
            }
        }
    }
    places
}

/// How far apart two units can be and still be one place, by their names.
fn name_reach_m(a: &Unit, b: &Unit) -> Option<f64> {
    let are_stations = a.is_station && b.is_station;
    let is_same = a.key == b.key || are_stations && (is_in(a, b) || is_in(b, a));
    let has_rail = are_stations && (a.has_rail || b.has_rail);
    is_same.then_some(if has_rail { STATION_M } else { SAME_NAME_M })
}

/// The same by what the names say that the units are.
fn hub_reach_m(a: &Unit, b: &Unit) -> Option<f64> {
    match (a.hub, b.hub) {
        (Some(Hub::Airport), Some(Hub::Airport)) => Some(AIRPORT_M),
        (Some(Hub::BusStation), Some(Hub::BusStation)) => Some(BUS_STATION_M),
        (Some(Hub::BusStation), None) if is_in(b, a) => Some(BUS_STATION_M),
        (None, Some(Hub::BusStation)) if is_in(a, b) => Some(BUS_STATION_M),
        _ => None,
    }
}

/// Whether the name of `b` has all words of that of `a`.
fn is_in(a: &Unit, b: &Unit) -> bool {
    a.key.iter().all(|w| b.key.contains(w))
}

/// Whether a word says what a place is, and not how it is called. The
/// [`STATION_MARKS`] are not here.
fn is_kind(word: &str) -> bool {
    matches!(word, "bus" | "station")
        || METRO_MARKS.contains(&word)
        || AIRPORT.iter().chain(&BUS_STATION).any(|part| word.contains(part))
}

fn hub(name: &[String]) -> Option<Hub> {
    let has = |parts: &[&str]| name.iter().any(|w| parts.iter().any(|p| w.contains(p)));
    if has(&AIRPORT) {
        let is_near = name.iter().any(|w| NOT_THE_AIRPORT.contains(&w.as_str()));
        (!is_near).then_some(Hub::Airport)
    } else if has(&BUS_STATION) || name.windows(2).any(|w| w == ["bus", "station"]) {
        Some(Hub::BusStation)
    } else {
        None
    }
}

/// The member whose name the place has: the leader, but an airport or a bus
/// station can have a leader that is the only one with its name. There it is a
/// railway station, or else one with the name that most members have, and one with
/// an English name only if there is no other.
fn namesake<'a>(units: &'a [Unit], members: &[usize]) -> &'a Unit {
    let leader = &units[members[0]];
    if leader.hub.is_none() {
        return leader;
    }
    let members = || members.iter().map(|&u| &units[u]);
    let rank = |u: &&Unit| {
        let count = members().filter(|m| m.key == u.key).count();
        (u.is_english, !u.has_rail, Reverse(count))
    };
    members().min_by_key(rank).expect("a place has a member")
}

/// The shortest of the names that say the same as that of `namesake`, with a
/// capital first and in mixed case if there is a choice. Without the platform code
/// when there are more stops.
fn place_name<'a>(
    stops: &'a LinkedStops,
    units: &[Unit],
    members: &[usize],
    namesake: &Unit,
) -> &'a str {
    let is_single = members.len() == 1 && namesake.stops.len() == 1;
    members
        .iter()
        .map(|&u| &units[u])
        .filter(|u| u.key == namesake.key)
        .map(|u| {
            let name = stops.stop(u.head).name.trim();
            match is_single {
                true => name,
                false => without_platform(name),
            }
        })
        .min_by_key(|name| {
            let is_small = name.starts_with(char::is_lowercase);
            (is_small, name.chars().count(), !name.contains(char::is_lowercase))
        })
        .expect("a member has the name")
}

fn without_platform(name: &str) -> &str {
    let is_mark = |c: char| !c.is_alphanumeric();
    let end = name.trim_end_matches(is_mark);
    match end.char_indices().rfind(|&(_, c)| is_mark(c)) {
        // Not after a full stop: the `A` of "I.N.A." is an initial.
        Some((at, c)) if c != '.' => {
            let before = end[..at].trim_end_matches([' ', '-', ',', '(']);
            let last_word = before.rsplit(is_mark).next().unwrap_or_default();
            let code = &end[at + c.len_utf8()..];
            match is_platform(&last_word.to_lowercase(), &code.to_lowercase()) {
                true => before,
                false => name,
            }
        }
        _ => name,
    }
}

/// `B`, `C4`, and the `R` of the stops for the return trip. Not `V` or `X`,
/// which are numbers of popes, nor `A22`, which is a motorway, as is the `A1`
/// of `Casello A1`.
fn is_platform(word_before: &str, word: &str) -> bool {
    if matches!(word_before, "autostrada" | "autostradale" | "casello") {
        return false;
    }
    match word.as_bytes() {
        [letter] => matches!(letter, b'a'..=b'h' | b'r'),
        [letter, digit] => matches!(letter, b'a'..=b'h') && digit.is_ascii_digit(),
        _ => false,
    }
}

/// The words that find this one.
fn spellings(word: &str) -> impl Iterator<Item = &str> {
    let more = match word {
        "fs" => &["stazione"][..],
        w if SAINTS.contains(&w) => &SAINTS,
        _ => &[],
    };
    [word].into_iter().chain(more.iter().copied())
}

fn is_station_mark(word: &str) -> bool {
    STATION_MARKS.contains(&word) || METRO_MARKS.contains(&word)
}

fn word_id(words: &[Box<str>], word: &str) -> Option<u32> {
    words
        .binary_search_by(|w| (**w).cmp(word))
        .ok()
        .map(|i| i as u32)
}

/// What two names must share to be the same: ids of their words, sorted, each
/// once, with one form of "Saint" and without connectives, station marks and a
/// platform code at the end.
fn key_ids(name: &[String], id: impl Fn(&str) -> u32) -> Vec<u32> {
    let name = match name {
        [first @ .., last] if first.last().is_some_and(|w| is_platform(w, last)) => first,
        _ => name,
    };
    let mut key: Vec<u32> = name
        .iter()
        .map(String::as_str)
        .filter(|w| !CONNECTIVES.contains(w) && !is_station_mark(w))
        .map(|w| id(if SAINTS.contains(&w) { "s" } else { w }))
        .collect();
    key.sort_unstable();
    key.dedup();
    key
}

fn key_hash(key: &[u32]) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

/// The words of a name or of a query: lower case, without accents, with the
/// usual abbreviations spelled out.
fn split_words(text: &str) -> Vec<String> {
    let mut plain = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => plain.push('a'),
            'æ' => plain.push_str("ae"),
            'ç' | 'ć' | 'č' => plain.push('c'),
            'đ' => plain.push('d'),
            'è'..='ë' | 'ē' | 'ę' | 'ě' => plain.push('e'),
            'ì'..='ï' | 'ī' => plain.push('i'),
            'ł' => plain.push('l'),
            'ñ' | 'ń' => plain.push('n'),
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => plain.push('o'),
            'œ' => plain.push_str("oe"),
            'ś' | 'š' => plain.push('s'),
            'ß' => plain.push_str("ss"),
            'ù'..='ü' | 'ū' | 'ű' => plain.push('u'),
            'ý' | 'ÿ' => plain.push('y'),
            'ź' | 'ż' | 'ž' => plain.push('z'),
            // Accents written as characters of their own.
            '\u{300}'..='\u{36f}' => {}
            c if c.is_alphanumeric() => plain.push(c),
            _ => plain.push(' '),
        }
    }
    let mut words: Vec<String> = Vec::new();
    let mut parts = plain.split_ascii_whitespace().peekable();
    while let Some(part) = parts.next() {
        let pair = match (part, parts.peek().copied()) {
            ("f", Some("s")) | ("ff", Some("ss")) => Some("fs"),
            ("b", Some("go")) => Some("borgo"),
            ("c", Some("le")) => Some("centrale"),
            ("c", Some("so")) => Some("corso"),
            ("l", Some("go")) => Some("largo"),
            ("m", Some("te")) => Some("monte"),
            // Not the metro line C.
            ("mc", Some("donald" | "donalds")) => Some("mcdonald"),
            ("p", Some("le")) => Some("piazzale"),
            ("p", Some("ta")) => Some("porta"),
            ("p", Some("te")) => Some("ponte"),
            ("p", Some("za" | "zza")) => Some("piazza"),
            ("staz", Some("ne")) => Some("stazione"),
            ("v", Some("le")) => Some("viale"),
            _ => None,
        };
        if pair.is_some() {
            parts.next();
        }
        let word = pair.unwrap_or(match part {
            "ffss" => "fs",
            "staz" => "stazione",
            "autostaz" => "autostazione",
            "bgo" => "borgo",
            "lgo" => "largo",
            "mte" => "monte",
            "pta" => "porta",
            "pte" => "ponte",
            "pza" | "pzza" => "piazza",
            "vle" => "viale",
            word => word,
        });
        words.push(word.to_string());
    }
    words
}
