//! Who may use a street and how fast, packed in 10 bits.

/// What a bicycle can do on a street.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cycling {
    No,
    /// Only pushed, at walking speed: pedestrian streets, against a oneway.
    Push,
    /// Among pedestrians, unpaved, or a fast road without a cycle lane.
    Slow,
    Free,
}

/// Directions open to vehicles, seen along the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oneway {
    No,
    Along,
    Against,
}

/// Index into [`ROADS`], 0 being closed to motor traffic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Road(u8);

/// Mean speed of a car in km/h on every kind of road, lights and crossings
/// included.
const ROADS: [u8; 16] = [
    0, 10, 15, 24, 30, 35, 48, 58, 66, 75, 30, 48, 58, 75, 100, 115,
];
/// Fastest road with a limit of 50 km/h, where kick scooters may still ride.
const LAST_URBAN: u8 = 5;
/// From here on, roads for cars only: motorways and the like. Nobody stops there.
const FIRST_CAR_ONLY: u8 = 10;

impl Road {
    pub const CLOSED: Road = Road(0);

    /// Road where a car makes about `kmh`.
    pub fn new(kmh: u8, is_car_only: bool) -> Road {
        let kinds = if is_car_only {
            FIRST_CAR_ONLY..ROADS.len() as u8
        } else {
            1..FIRST_CAR_ONLY
        };
        let first = kinds.start;
        let road = kinds.rev().find(|&r| ROADS[r as usize] <= kmh);
        Road(road.unwrap_or(first))
    }
}

/// The attributes of a street in one direction of travel:
/// bit 0 walkable, bits 1-2 [`Cycling`], bits 3-6 [`Road`], bit 7 closed to
/// vehicles in this direction, bit 8 in the other one, bit 9 the closure does
/// not hold for bicycles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Access(u16);

impl Access {
    pub const BITS: u32 = 10;
    const CLOSED: u16 = 1 << 7;
    const CLOSED_BACK: u16 = 1 << 8;
    const CYCLES_BOTH_WAYS: u16 = 1 << 9;

    pub fn new(
        foot: bool,
        cycling: Cycling,
        road: Road,
        oneway: Oneway,
        cycles_both_ways: bool,
    ) -> Access {
        let closed = match oneway {
            Oneway::No => 0,
            Oneway::Along => Self::CLOSED_BACK,
            Oneway::Against => Self::CLOSED,
        };
        let exempt = if cycles_both_ways {
            Self::CYCLES_BOTH_WAYS
        } else {
            0
        };
        Access(foot as u16 | (cycling as u16) << 1 | u16::from(road.0) << 3 | closed | exempt)
    }

    pub fn from_bits(bits: u16) -> Access {
        Access(bits & ((1 << Self::BITS) - 1))
    }

    pub fn bits(self) -> u16 {
        self.0
    }

    /// The same street in the other direction.
    pub fn reversed(self) -> Access {
        let swapped = (self.0 & Self::CLOSED) << 1 | (self.0 & Self::CLOSED_BACK) >> 1;
        Access(self.0 & !(Self::CLOSED | Self::CLOSED_BACK) | swapped)
    }

    /// A barrier may restrict the way further, never open it.
    pub(crate) fn through(self, barrier: Access) -> Access {
        let street = if barrier.is_road() {
            self
        } else {
            self.without_road()
        };
        let foot = self.is_walkable() && barrier.is_walkable();
        let cycling = self.cycling().min(barrier.cycling());
        Access(street.0 & !7 | (cycling as u16) << 1 | foot as u16)
    }

    pub(crate) fn allows_bicycle(self) -> bool {
        Profile::Bicycle.on(self) != Use::No || Profile::Bicycle.on(self.reversed()) != Use::No
    }

    /// The same street, closed to motor traffic.
    pub fn without_road(self) -> Access {
        Access(self.0 & !(15 << 3))
    }

    /// The same street, where a bicycle is not even pushed.
    pub fn without_cycling(self) -> Access {
        Access(self.0 & !(3 << 1))
    }

    pub fn is_road(self) -> bool {
        self.road() != Road::CLOSED
    }

    pub fn is_walkable(self) -> bool {
        self.0 & 1 != 0
    }

    /// Whether anybody can use the street, in any direction.
    pub fn is_open(self) -> bool {
        self.is_walkable() || self.cycling() != Cycling::No || self.is_road()
    }

    fn cycling(self) -> Cycling {
        [Cycling::No, Cycling::Push, Cycling::Slow, Cycling::Free][(self.0 >> 1 & 3) as usize]
    }

    fn road(self) -> Road {
        Road((self.0 >> 3 & 15) as u8)
    }

    fn is_closed(self) -> bool {
        self.0 & Self::CLOSED != 0
    }
}

/// What is ridden. The speeds are means over a trip in town, on the flat:
/// the network has no elevation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Profile {
    Bicycle,
    /// Kick scooter, by the Italian rules: streets with a limit of up to
    /// 50 km/h and cycleways, never against a oneway, at walking speed among
    /// pedestrians.
    Scooter,
    Moped,
    Car,
}

/// How a street is used in one direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Use {
    No,
    /// On foot with the vehicle in hand.
    Push,
    /// At this speed in km/h.
    Ride(u8),
}

impl Profile {
    pub const ALL: [Profile; 4] = [
        Profile::Bicycle,
        Profile::Scooter,
        Profile::Moped,
        Profile::Car,
    ];

    const CYCLE_KMH: u8 = 15;
    const SLOW_CYCLE_KMH: u8 = 10;
    const MOPED_KMH: u8 = 40;

    /// The highest speed of [`Self::on`].
    pub fn top_kmh(self) -> u8 {
        match self {
            Profile::Bicycle | Profile::Scooter => Self::CYCLE_KMH,
            Profile::Moped => Self::MOPED_KMH,
            Profile::Car => ROADS[ROADS.len() - 1],
        }
    }

    /// Whether the profile is limited to roads open to cars.
    pub fn is_motor(self) -> bool {
        matches!(self, Profile::Moped | Profile::Car)
    }

    /// Use of a street with these attributes in the direction of travel.
    pub fn on(self, access: Access) -> Use {
        let road = access.road().0;
        let push = if access.cycling() == Cycling::No || !access.is_walkable() {
            Use::No
        } else {
            Use::Push
        };
        let against = access.is_closed();
        match self {
            Profile::Bicycle => match access.cycling() {
                _ if against && access.0 & Access::CYCLES_BOTH_WAYS == 0 => push,
                Cycling::Free => Use::Ride(Self::CYCLE_KMH),
                Cycling::Slow => Use::Ride(Self::SLOW_CYCLE_KMH),
                Cycling::Push | Cycling::No => push,
            },
            Profile::Scooter => {
                if access.cycling() == Cycling::Free && road <= LAST_URBAN && !against {
                    Use::Ride(Self::CYCLE_KMH)
                } else {
                    push
                }
            }
            Profile::Moped | Profile::Car if road == 0 || against => Use::No,
            Profile::Moped if road >= FIRST_CAR_ONLY => Use::No,
            Profile::Moped => Use::Ride(ROADS[road as usize].min(Self::MOPED_KMH)),
            Profile::Car => Use::Ride(ROADS[road as usize]),
        }
    }

    /// Whether a ride can start or end along a street with these attributes.
    pub fn stops_on(self, access: Access) -> bool {
        let is_used = self.on(access) != Use::No || self.on(access.reversed()) != Use::No;
        is_used && (!self.is_motor() || access.road().0 < FIRST_CAR_ONLY)
    }
}
