/**
 * Starting values of the guidance, all in one place: to be tuned with recorded
 * tracks. Metres, seconds and metres per second, as the names say.
 */

// Which positions are used.
export const MAX_POSITION_AGE_S = 10
export const MAX_ACCURACY_M = 100
/** Worse than this, a position shows on the map but decides nothing on foot. */
export const GOOD_ACCURACY_M = 30
/** A faster move is a jump, unless `AGREEING_POSITIONS` in a row say the same. */
export const MAX_FOOT_MPS = 3
export const MAX_VEHICLE_MPS = 60
export const AGREEING_POSITIONS = 3
export const NO_SIGNAL_S = 20
/** After a longer pause between two positions, the speed is measured from anew. */
export const GAP_S = 30
/** How long positions are kept. */
export const TRAIL_S = 90
/** A position is looked for on the line this far before and after the last one, and further after a pause. */
export const FOLLOW_M = 300
export const FOLLOW_VEHICLE_MPS = 40
/** Farther back than this from the furthest point, a road that the line uses twice is the later one. */
export const FOLLOW_BACK_M = 80
/** On foot first only as far as somebody can have walked since then, so much before and after it, and this near the path. */
export const REACH_M = 15
export const REACH_BACK_M = 30
export const REACH_FIRST_M = 45
export const REACH_BESIDE_M = 20

// Speeds.
export const SPEED_WINDOW_S = 10
export const VEHICLE_MPS = 4
export const TRAIN_MPS = 8
export const BOAT_MPS = 1.7
/** Only over a longer time can a boat be told from a walker. */
export const BOAT_SPEED_S = 45
export const STILL_MPS = 0.5
export const FOOT_WINDOW_S = 20
export const FOOT_MIN_MPS = 0.5
export const FOOT_MAX_MPS = 2.5
export const HURRY_MPS = 2
export const MIN_PACE_MPS = 0.7

// Leaving.
export const BUS_MARGIN_S = 120
export const TRAIN_MARGIN_S = 240
export const STARTED_M = 30
export const STARTED_ALONG_M = 25
export const STARTED_S = 8
/** The same for who was told to leave. */
export const LEAVING_ALONG_M = 15
export const LEAVING_S = 3
/** Who stands this near the start for some seconds has not left yet. */
export const NOT_LEFT_M = 60
export const NOT_LEFT_S = 20

// On foot.
/** From this far on, the pace is the traveller's and not the plan's. */
export const PACE_AFTER_M = 100
export const PACE_WINDOW_S = 60
/** Length of a walk that has no path, for each metre of straight line. */
export const WALK_DETOUR = 1.3
export const AT_STOP_M = 30
/** This near, there is nothing between the traveller and the stop. */
export const AT_STOP_SURE_M = 15
export const NEAR_STOP_M = 50
export const NEAR_STOP_STILL_S = 10
export const OFF_PATH_M = 35
export const OFF_PATH_S = 10
export const REROUTE_EVERY_S = 30
export const LATE_RISK_S = 60
/** The pace wavers with the positions: a warning needs some time, and the screen a change of so much. */
export const LATE_RISK_FOR_S = 30
export const MARGIN_STEP_S = 20
/** A walk that takes this much longer than there is time for misses the ride. */
export const MISSED_GRACE_S = 30
export const MISSED_AFTER_S = 180
export const MISSED_FROM_M = 100
/** From the point of a station to the far end of its platforms: who waits there is at the station. */
export const PLATFORM_M = 300
/** Two rides in a row on trains of the same number are one train when it stands no longer than this between them. Two feeds place a station up to so far apart. */
export const STAY_ON_S = 600
export const SAME_STATION_M = 1000
export const ARRIVED_M = 25
/** So many times as much way still to go as there is distance is a way round something. */
export const WALK_ROUND = 2.5
export const ARRIVED_STILL_M = 40
export const ARRIVED_STILL_S = 20

// Turns.
/** A turn is told this long before it at the pace of the traveller, within these distances. */
export const TURN_S = 25
export const TURN_MIN_M = 20
export const TURN_MAX_M = 60
/** Nearer than this, no distance is said. */
export const TURN_NOW_M = 15
/** A turn stays on the screen until this far after it, but not beyond half of the way to the next one. */
export const TURN_PASSED_M = 10
/** Turns closer than this to each other are told together. */
export const TURN_JOIN_M = 20
export const MAX_JOINED_TURNS = 3
/** The turns this near the stop are told before getting off. */
export const FIRST_TURNS_M = 50
/** A new walk whose first metres go back by more than this begins behind the traveller, who has turned round after as many. */
export const TURN_BACK_DEGREES = 135
export const TURN_BACK_M = 15
/** After so many new walks in so long, the traveller knows better: no more signals on foot. */
export const QUIET_AFTER = 3
export const QUIET_WITHIN_S = 600

// At the stop.
export const AWAY_M = 80
export const AWAY_S = 20
export const ARRIVING_S = 60
export const DELAY_S = 180
/** Still at the stop so long after the departure: the ride counts as gone. */
export const GONE_AFTER_S = 300
/** The vehicle is this far past the stop, and the traveller is not. */
export const VEHICLE_GONE_M = 100
export const MAX_VEHICLE_AGE_S = 120
/** A line with fewer points than one in so many metres is no line to follow. */
export const SKETCH_M = 500
/** The vehicle is looked for on its line where it is due, or behind and ahead of that by so much. */
export const VEHICLE_LATE_S = 1200
export const VEHICLE_EARLY_S = 300
/** Farther than this from the line, the vehicle is not on its way: at the depot, or a wrong position. */
export const VEHICLE_BESIDE_M = 100
/** A vehicle does not leave this early: until then the one that comes is the ride given up as gone. */
export const EARLY_DEPARTURE_S = 60

// Boarding.
export const LEFT_STOP_M = 80
export const BOARDED_M = 150
export const BOARDED_SPEED_S = 15
/** Boats of the Grand Canal reach 2 to 3 m/s between two piers, who walks along it 1.4. Without what the error of the positions can add. */
export const BOARDED_BOAT_MPS = 1.8
export const BOARDED_BOAT_S = 60
export const BESIDE_LINE_M = 40
export const BOARDING_S = 60
/** So long for who is well past the stop: a vehicle can stand, as the signal comes back. */
export const BOARDING_FAR_S = 300

// On board.
export const PASSED_STOP_M = 30
/** On a train that stands at a stop, the traveller is no farther than this from the point of the stop. */
export const STANDING_M = 150
/** Less than this is the rounding of a timetable. */
export const LAG_S = 120
export const OFF_ROUTE_S = 20
/** So many positions must say that the traveller is off the path or the line. */
export const OFF_POSITIONS = 3
/** Nothing is said about the route so soon after boarding. */
export const OFF_ROUTE_AFTER_S = 60
export const BACKWARDS_M = 150
/** Nearer than this to a stop, it is too late to press the button. */
export const BUTTON_M = 100
export const LEFT_EARLY_S = 45
export const LEFT_EARLY_M = 60
export const LEFT_EARLY_BESIDE_M = 25
export const LEFT_EARLY_STOP_M = 150

// Getting off.
export const NEXT_OFF_S = 120
export const NEXT_OFF_SLOW_S = 240
export const SHORT_HOP_S = 65
/** Between two close stops no vehicle is faster than this. */
export const SHORT_HOP_MPS = 7
export const OFF_HERE_M = 40
/** Farther than this from the stop, "here" is wrong. */
export const HERE_MAX_M = 70
export const PASSED_M = 150
export const PASSED_S = 5
export const BOAT_PASSED_S = 30
export const AT_DOOR_M = 20
export const GOT_OFF_M = 30
export const GOT_OFF_ASIDE_S = 3
export const GOT_OFF_WALK_S = 10
export const GOT_OFF_STILL_S = 60
export const SAME_STOP_M = 30
export const SAME_STOP_S = 20

// The screen was off.
/** Shorter than this, nothing was missed. */
export const HIDDEN_S = 20
/** Without a position by then, the clock alone says where the traveller is. */
export const PLACE_WITHOUT_POSITION_S = 10
/** What weighs as much as one point in the search of the most likely phase. */
export const PLACE_POINT_M = 50
export const PLACE_POINT_S = 120
/** With less than this between the best two, the traveller is asked. */
export const PLACE_CLEAR = 1
/** With less than this they count as equal. */
export const PLACE_SAME = 0.4
/** A guess that nobody corrects in this time is taken as right. */
export const QUESTION_S = 30

// Changes.
/** Less than this between the arrival at the stop and the departure is little, as in a plan. */
export const TIGHT_S = 60
/** Shortly before getting off the times are good. Until then a change counts as lost only when this much is missing. */
export const CHANGE_SOON_S = 600
export const LOST_FAR_S = 180
/** One that was lost works again with this much to spare: the times waver. */
export const WORKS_S = 30
/** One refresh can be wrong. */
export const AGREEING_REFRESHES = 2

// Data.
export const REFRESH_WAITING_S = 20
export const REFRESH_S = 30
export const REFRESH_FAR_S = 60
export const SOON_S = 600
export const FAR_S = 1200
export const RETRY_S = 10
/** Without an answer for so long, a search for another journey is built anew. */
export const SEARCH_OLD_S = 60
export const STALE_DATA_S = 90
/** So long the last predictions of a trip stand when an answer has none. */
export const KEEP_PREDICTION_S = 120
/** The time with the page hidden does not count for that, up to this much. */
export const KEEP_HIDDEN_S = 900
/** So long after the last arrival, nobody needs the times and the screen any more. */
export const FORGOTTEN_S = 1800
/** What another journey must save to be proposed when the next departure is taken. */
export const BETTER_S = 300
export const MAX_PROPOSALS = 3

// The end.
export const CLOSE_AFTER_S = 60
export const KEEP_JOURNEY_S = 12 * 3600
