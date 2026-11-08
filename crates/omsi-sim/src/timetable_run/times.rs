//! The timetable's trip times and the stations a trip calls at.

use super::*;

/// The first station reached this long after the trip's departure, or later, is not where the
/// trip begins (s): it comes in from elsewhere first, the map's edge.
const FIRST_STOP_LATE: f64 = 30.0;

impl TripTimes {
    /// Whether the trip begins at its first stop (it leaves from there at its departure),
    /// rather than running in from the map's edge to it first.
    pub fn begins_at_stop(&self) -> bool {
        self.stations.first().is_some_and(|s| s.0 < FIRST_STOP_LATE)
    }

    /// The times of a trip whose legs between its stations are `link_length` long (a missing
    /// one counts 500 m).
    pub fn new(
        stations: &[i64],
        profile: Option<&omsi_timetable::TripProfile>,
        link_length: &dyn Fn(i64, i64) -> Option<f64>,
    ) -> TripTimes {
        let n = stations.len();
        let mut along = vec![0.0f64; n];
        for i in 1..n {
            along[i] = along[i - 1]
                + link_length(stations[i - 1], stations[i])
                .unwrap_or(500.0)
                .max(1.0);
        }
        TripTimes::along(&along, profile)
    }

    /// The times of a trip whose stations lie `along` the way (m from wherever it is counted,
    /// one per station, in order): the profile's own times, and the stations between two of
    /// them shared the time between by the way.
    pub fn along(along: &[f64], profile: Option<&omsi_timetable::TripProfile>) -> TripTimes {
        let n = along.len();
        let duration = profile
            .map(|p| p.factor as f64 * 60.0)
            .filter(|d| *d > 0.0)
            .unwrap_or(600.0);
        let mut arr: Vec<Option<f64>> = vec![None; n];
        let mut dep: Vec<Option<f64>> = vec![None; n];
        let mut stops = vec![true; n];
        let mut kinds = vec![0u8; n];
        let mut holds = vec![false; n];
        if let Some(p) = profile {
            let at = |i: i32| usize::try_from(i).ok().filter(|i| *i < n);
            for (i, m) in &p.man_arr_time {
                if let Some(i) = at(*i) {
                    arr[i] = Some(*m as f64 * 60.0);
                    holds[i] = true;
                }
            }
            for (i, m) in &p.man_dep_time {
                if let Some(i) = at(*i) {
                    dep[i] = Some(*m as f64 * 60.0);
                    holds[i] = true;
                }
            }
            for (i, v) in &p.other_stopping {
                if let Some(i) = at(*i) {
                    kinds[i] = (*v).clamp(0, 255) as u8;
                    if *v == 2 {
                        stops[i] = false;
                    }
                }
            }
        }
        // the trip leaves its first station at its departure and reaches the last one after
        // the profile's duration, unless the profile times them itself
        if n > 0 && arr[0].is_none() && dep[0].is_none() {
            dep[0] = Some(0.0);
        }
        if n > 1 && arr[n - 1].is_none() && dep[n - 1].is_none() {
            arr[n - 1] = Some(duration);
        }
        let timed: Vec<usize> = (0..n)
            .filter(|&i| arr[i].is_some() || dep[i].is_some())
            .collect();
        let mut out = Vec::with_capacity(n);
        let mut last = 0.0f64;
        for i in 0..n {
            let (a, d) = match (arr[i], dep[i]) {
                (Some(a), Some(d)) => (a, d.max(a)),
                (Some(a), None) => (a, a),
                (None, Some(d)) => (d, d),
                (None, None) => {
                    let p = timed.iter().rev().find(|&&k| k < i).copied();
                    let q = timed.iter().find(|&&k| k > i).copied();
                    let t = match (p, q) {
                        (Some(p), Some(q)) => {
                            let t0 = dep[p].or(arr[p]).unwrap_or(0.0);
                            let t1 = arr[q].or(dep[q]).unwrap_or(t0);
                            let span = along[q] - along[p];
                            if span > 0.0 {
                                t0 + (t1 - t0) * (along[i] - along[p]) / span
                            } else {
                                t0
                            }
                        }
                        (Some(p), None) => dep[p].or(arr[p]).unwrap_or(0.0),
                        (None, Some(q)) => arr[q].or(dep[q]).unwrap_or(0.0),
                        (None, None) => 0.0,
                    };
                    (t, t)
                }
            };
            // never back in time
            let a = a.max(last);
            let d = d.max(a);
            last = d;
            out.push((a, d));
        }
        // a trip with a route of stations lasts until it reaches the last one
        let duration = if n > 1 { out[n - 1].0 } else { duration };
        TripTimes {
            stations: out,
            stops,
            kinds,
            holds,
            duration: duration.max(1.0),
        }
    }
}

/// The times of a trip by each of its profiles (one without any): by where its stations lie
/// `along` its track when that is known ([`track_along`]), else by the legs between them
/// (`link_length`, see [`leg_length`]).
pub fn trip_times(
    trip: &omsi_timetable::Trip,
    along: Option<&[f64]>,
    link_length: &dyn Fn(i64, i64) -> Option<f64>,
) -> Vec<TripTimes> {
    let stations = trip_stations(trip);
    let along = along.filter(|a| a.len() == stations.len());
    let one = |p: Option<&omsi_timetable::TripProfile>| match along {
        Some(a) => TripTimes::along(a, p),
        None => TripTimes::new(&stations, p, link_length),
    };
    if trip.profiles.is_empty() {
        vec![one(None)]
    } else {
        trip.profiles.iter().map(|p| one(Some(p))).collect()
    }
}

/// The track a trip runs on: the one its `[trip]` block names on its first line, else the one
/// named like the trip (as the route takes it, `steps_of`).
pub fn trip_track<'a>(data: &'a omsi_timetable::TimetableData, trip: &omsi_timetable::Trip) -> Option<&'a omsi_timetable::Track> {
    let name = if trip.display_name.trim().is_empty() { trip.name.trim() } else { trip.display_name.trim() };
    data.tracks
        .iter()
        .find(|t| t.path.file_stem().is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(name)))
}

/// How long a track entry is by its file: the length the newer tracks write (OMSI 2), none for
/// those of OMSI 1, which name only the path.
pub fn file_length(e: &omsi_timetable::TrackEntry) -> Option<f64> {
    e.values.get(4).copied().filter(|l| *l > 0.0)
}

/// Where a trip's stations lie along its own track (m from its start to the middle of each
/// station's entry), the entries `len_of` long: for a trip whose `[station]` records name their
/// entry in the track, the way the bus drives from one to the next. None for a trip whose
/// stations do not name one (`[station_typ2]`), when an entry up to the last station has no
/// length, or when the stations do not follow each other along the track.
pub fn track_along(
    trip: &omsi_timetable::Trip,
    track: &omsi_timetable::Track,
    len_of: &dyn Fn(&omsi_timetable::TrackEntry) -> Option<f64>,
) -> Option<Vec<f64>> {
    let entries: Vec<usize> = trip_station_steps(trip, true, track.entries.len()).into_iter().collect::<Option<_>>()?;
    if entries.len() < 2 {
        return None;
    }
    let end = *entries.iter().max()?;
    let mut sum = Vec::with_capacity(end + 2);
    sum.push(0.0f64);
    for e in &track.entries[..=end] {
        sum.push(sum[sum.len() - 1] + len_of(e)?.max(0.0));
    }
    let along: Vec<f64> = entries.iter().map(|&e| (sum[e] + sum[e + 1]) / 2.0).collect();
    (along.windows(2).all(|w| w[1] >= w[0]) && along[along.len() - 1] > along[0]).then_some(along)
}

/// The length of the leg between two stations that a trip's time is shared out by
/// ([`TripTimes::new`]) when the way along its track is not known ([`track_along`]): the map's
/// station link between them, else the straight way from the one stop's object (`from`) to the
/// other's (`to`), else none (it counts 500 m).
///
/// A trip of OMSI 1 runs on its own track, and its map has no station links (Great Grundorf 2:
/// one, for none of its 141 trips). Every leg counted the same 500 m, so the stops between two
/// timed ones were given the time split evenly by their number, not by the way: on line A4
/// Hong Shing Port, 11 km past the toll plaza, was given the same 6 minutes as the 140 m from
/// there to the terminus, and was always reached late. Such a trip is timed by its track now,
/// its entries as long as the map's lanes ([`ScheduleSim::fill_track_lengths`]); the straight
/// way is what is left when those are not there (Great Grundorf 2's winding roads put it up
/// to 3 minutes off the road's share).
pub fn leg_length(link: Option<f64>, from: Option<glam::DVec3>, to: Option<glam::DVec3>) -> Option<f64> {
    link.or_else(|| Some((to? - from?).truncate().length()))
}

/// The stations a trip calls at: its `[station_typ2]` objects, or the objects of the older
/// `[station]` records the trains, the ferry and the U-Bahn of Spandau still use (their first
/// line is the object id).
/// The station targets of [`Schedule::stop_targets`] from the trips' stops and termini.
/// A stop is never a target of itself or of another stop of the same name (the platforms
/// of one station, the first and last stop of a circular line): somebody waiting there who
/// drew it got in, found the bus at their stop and got straight off again, over and over,
/// every one of them adding another pedestrian (#795).
pub fn station_targets(
    trips: impl Iterator<Item = (Vec<i64>, String)>,
    name_of: impl Fn(i64) -> String,
) -> HashMap<i64, Vec<(String, HashSet<String>)>> {
    let mut named: HashMap<i64, Vec<(String, HashSet<String>)>> = HashMap::new();
    for (stations, terminus) in trips {
        for (k, from) in stations.iter().enumerate() {
            let here = name_of(*from);
            let targets = named.entry(*from).or_default();
            for to in &stations[k + 1..] {
                let to = name_of(*to);
                if to == here {
                    continue;
                }
                match targets.iter_mut().find(|t| t.0 == to) {
                    Some(t) => {
                        t.1.insert(terminus.clone());
                    }
                    None => targets.push((to, HashSet::from_iter([terminus.clone()]))),
                }
            }
        }
    }
    named
}

pub fn trip_stations(trip: &omsi_timetable::Trip) -> Vec<i64> {
    trip.station_ids()
}

/// Whether `trip_stations` would list any station (without making the list).
pub fn trip_has_stations(trip: &omsi_timetable::Trip) -> bool {
    !trip.stations.is_empty()
        || trip
            .stations_legacy
            .iter()
            .any(|s| s.first().is_some_and(|id| id.trim().parse::<i64>().is_ok()))
}

/// A type-1 station names its entry in the trip's .ttr, not just a nearby pole.
/// In Recife, paired boarding/alighting boxes sit on opposite sides of the same
/// path; a platform-side search across the whole route can move one to another visit.
pub fn trip_station_steps(
    trip: &omsi_timetable::Trip,
    track: bool,
    steps: usize,
) -> Vec<Option<usize>> {
    if !track || !trip.stations.is_empty() {
        return vec![None; trip_stations(trip).len()];
    }
    trip.stations_legacy
        .iter()
        .filter(|s| s.first().is_some_and(|id| id.trim().parse::<i64>().is_ok()))
        .map(|s| {
            s.get(1)
                .and_then(|i| i.trim().parse::<usize>().ok())
                .filter(|&i| i < steps)
        })
        .collect()
}

/// Map the authored entry into a streamed section after absent paths and inserted
/// connectors. A station beyond this section waits for its own path to load.
pub fn station_route(
    step: Option<usize>,
    first: usize,
    slots: &[Slot],
    index: &[usize],
) -> StopRoute {
    let Some(step) = step else {
        return StopRoute::Nearest;
    };
    let Some(at) = step
        .checked_sub(first)
        .filter(|&i| matches!(slots.get(i), Some(Slot::Lane(_))))
    else {
        return StopRoute::Outside;
    };
    let ordinal = slots[..at]
        .iter()
        .filter(|s| matches!(s, Slot::Lane(_)))
        .count();
    index
        .get(ordinal)
        .copied()
        .map(StopRoute::Track)
        .unwrap_or(StopRoute::Outside)
}
