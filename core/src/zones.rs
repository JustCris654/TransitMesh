//! In which timezone a time is written: that of the place where it happens
//! (`docs/contracts.md` 1), whatever clock the feed has.

use chrono_tz::Tz;

/// The timezone of a place, from the ones that the feed `named` for it, best
/// first. A feed that has its times in UTC does not say where it is: then it is
/// that of the `mesh`.
pub fn zone_of_place(named: &[Option<Tz>], mesh: Tz) -> Tz {
    named.iter().flatten().copied().find(|&tz| !is_utc(tz)).unwrap_or(mesh)
}

/// Whether `tz` is one of the names of UTC.
fn is_utc(tz: Tz) -> bool {
    let name = tz.name().trim_start_matches("Etc/");
    let names = ["UTC", "UCT", "GMT", "GMT0", "GMT+0", "GMT-0", "Greenwich", "Universal", "Zulu"];
    names.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_is_no_place() {
        let zone = |stop: &str, feed: &str, mesh: &str| {
            let [stop, feed] = [stop, feed].map(|name| name.parse().ok());
            zone_of_place(&[stop, feed], mesh.parse().unwrap()).name()
        };
        assert_eq!(zone("Europe/Lisbon", "UTC", "Europe/Rome"), "Europe/Lisbon");
        assert_eq!(zone("", "Europe/Paris", "Europe/Rome"), "Europe/Paris");
        for utc in ["UTC", "Etc/UTC", "GMT", "Etc/GMT", "Etc/GMT+0", "Zulu"] {
            assert_eq!(zone("", utc, "Europe/Rome"), "Europe/Rome", "{utc}");
        }
        // Places that have the clock of UTC for half of the year, or always.
        assert_eq!(zone("", "Europe/London", "Europe/Rome"), "Europe/London");
        assert_eq!(zone("", "Atlantic/Reykjavik", "Europe/Rome"), "Atlantic/Reykjavik");
        assert_eq!(zone("", "UTC", "UTC"), "UTC");
    }
}
