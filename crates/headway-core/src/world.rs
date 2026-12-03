//! The schematic put where it would sit on Earth.
//!
//! A Tennessine map is drawn in arbitrary units and says nothing about where
//! on the planet its city is — but [`Scale`] already holds the hard half of an
//! answer. It is a *radial warp*: the centre of a schematic is drawn large so
//! the interchanges fit and the suburbs are squeezed so the map ends, and the
//! profile says how many kilometres out a point drawn `r` units out really is.
//! Run that warp and a drawn point becomes a position in kilometres from the
//! city centre, which is a map of the city as it would actually be shaped.
//!
//! What is missing is only where to put it, and that is two numbers and a
//! turn: the latitude and longitude the centre sits at, and the bearing the
//! drawn map's *up* points along. [`Anchor`] is those three, and
//! [`place`] is the whole projection:
//!
//! ```text
//! drawn (x, y) --Scale::warp--> km east/south of centre
//!              --Anchor::bearing--> km east/north, turned
//!              --local tangent plane--> longitude, latitude
//! ```
//!
//! The bearing turns the **city**, not the camera. Which way a map's north
//! points is a fact about where the city is, not about how somebody is looking
//! at it, so it is baked in here and the basemap underneath stays north-up.
//!
//! Two things this is honest about. The first is that the geography is only as
//! good as the profile: a fresh profile is a guess at the *shape* of a
//! distortion rather than a measurement of one, so a map that has never had
//! its profile dragged will project to a city of about the right form and
//! quite the wrong size. The second is that a straight piece of drawn track
//! does not stay straight — the warp bends it, most sharply where it passes
//! near the centre — which is why [`geojson`] samples along a segment the way
//! [`Scale::length`] does instead of projecting its endpoints and joining
//! them. Those bends are not an artefact. They are what the schematic was
//! hiding.
//!
//! The arithmetic is a sphere and a local tangent plane: latitude moves by
//! kilometres over a constant, longitude by the same over the cosine of the
//! latitude it crosses. Over a city — tens of kilometres — that is accurate to
//! a metre or so, far inside the error in anybody's profile, and it keeps the
//! projection a closed-form thing that can run on every vertex of every
//! segment while a bearing slider is being dragged.

use crate::network::Network;
use crate::scale::Scale;

/// Kilometres per degree of latitude, on a sphere of the Earth's mean radius
/// (6371.0088 km). The same figure converts longitude once it is divided by
/// the cosine of the latitude.
const KM_PER_DEGREE: f64 = 111.194_926_644_558_73;

/// How far from the equator a city may be placed. The Web Mercator basemaps
/// this is drawn over run out at about 85.051°, and a city whose centre sits
/// at the limit would have half of itself off the edge of the world.
pub const MAX_LATITUDE: f64 = 84.0;

/// Longest piece of a drawn segment projected in one step, in map units. A
/// quarter of a cell, the same as [`Scale`] measures with, so the curve a
/// projected segment follows is drawn as finely as it is measured.
const SAMPLE: f64 = 0.25;

/// Where a map's centre sits on Earth, and which way the map is turned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    lat: f64,
    lon: f64,
    /// Degrees clockwise from north that the drawn map's up points along.
    bearing: f64,
}

impl Anchor {
    /// A placement, or `None` if a coordinate is not a number — which would
    /// otherwise send every station on the map to nowhere at once.
    pub fn new(lat: f64, lon: f64, bearing: f64) -> Option<Self> {
        if !lat.is_finite() || !lon.is_finite() || !bearing.is_finite() {
            return None;
        }
        Some(Self {
            lat: lat.clamp(-MAX_LATITUDE, MAX_LATITUDE),
            lon: wrapped_lon(lon),
            bearing: bearing.rem_euclid(360.0),
        })
    }

    /// A placement with the map drawn north-up, which is where one starts.
    pub fn at(lat: f64, lon: f64) -> Option<Self> {
        Self::new(lat, lon, 0.0)
    }

    pub fn lat(&self) -> f64 {
        self.lat
    }

    pub fn lon(&self) -> f64 {
        self.lon
    }

    pub fn bearing(&self) -> f64 {
        self.bearing
    }

    /// Moves the centre. Nonsense leaves it where it was, as a field mid-edit
    /// hands us half-typed numbers.
    pub fn set_lat(&mut self, lat: f64) {
        if lat.is_finite() {
            self.lat = lat.clamp(-MAX_LATITUDE, MAX_LATITUDE);
        }
    }

    pub fn set_lon(&mut self, lon: f64) {
        if lon.is_finite() {
            self.lon = wrapped_lon(lon);
        }
    }

    pub fn set_bearing(&mut self, bearing: f64) {
        if bearing.is_finite() {
            self.bearing = bearing.rem_euclid(360.0);
        }
    }
}

/// Where a drawn point lands on Earth, as `(longitude, latitude)`.
///
/// Longitude first, because that is the order GeoJSON writes a position in and
/// the order every consumer of this expects.
pub fn place(scale: &Scale, anchor: &Anchor, point: (f64, f64)) -> (f64, f64) {
    // Drawn y grows downwards, so the warp's second component is southward.
    let (east_km, south_km) = scale.warp(point);
    let (east, north) = turned(east_km, -south_km, anchor.bearing);
    let lat = (anchor.lat + north / KM_PER_DEGREE).clamp(-MAX_LATITUDE, MAX_LATITUDE);
    // The cosine is taken halfway between the two latitudes rather than at
    // either end, so a point a long way north of the centre is not stretched
    // by the width of a degree it never crosses.
    let belt = ((anchor.lat + lat) / 2.0).to_radians().cos().max(1e-9);
    let lon = wrapped_lon(anchor.lon + east / (KM_PER_DEGREE * belt));
    (lon, lat)
}

/// Turns a kilometre offset clockwise by `bearing` degrees, which is what
/// makes the drawn map's up point along that bearing.
fn turned(east: f64, north: f64, bearing: f64) -> (f64, f64) {
    let (sin, cos) = bearing.to_radians().sin_cos();
    (east * cos + north * sin, north * cos - east * sin)
}

/// Longitude brought back into −180..180, so a city placed either side of the
/// date line is still somewhere.
fn wrapped_lon(lon: f64) -> f64 {
    // Returned untouched when it is already a longitude: the trip through
    // +180 and back costs the low bits, and the centre of the map is supposed
    // to land on the anchor exactly rather than almost.
    match (-180.0..=180.0).contains(&lon) {
        true => lon,
        false => (lon + 180.0).rem_euclid(360.0) - 180.0,
    }
}

/// The projected network as GeoJSON: a `LineString` per segment of track and a
/// `Point` per station.
///
/// Written by hand, like the saved file is, so that nothing is pulled into the
/// browser bundle to print a few thousand numbers. Each track feature carries
/// the colour the map draws it in, so a style can paint the lines as their
/// author did rather than inventing a palette.
pub fn geojson(net: &Network, scale: &Scale, anchor: &Anchor) -> String {
    let mut out = String::with_capacity(64 * net.edges.len() + 1024);
    out.push_str("{\"type\":\"FeatureCollection\",\"features\":[");
    let mut first = true;
    for edge in &net.edges {
        let along = sampled(scale, anchor, &edge.polyline);
        if along.len() < 2 {
            continue;
        }
        let line = net.line(edge.line);
        comma(&mut out, &mut first);
        out.push_str("{\"type\":\"Feature\",\"properties\":{\"kind\":\"track\",\"line\":");
        out.push_str(&edge.line.0.to_string());
        out.push_str(",\"name\":");
        out.push_str(&quoted(&line.name));
        out.push_str(",\"colour\":");
        out.push_str(&quoted(&line.colour));
        out.push_str("},\"geometry\":{\"type\":\"LineString\",\"coordinates\":[");
        let mut step = true;
        for at in along {
            comma(&mut out, &mut step);
            position(&mut out, at);
        }
        out.push_str("]}}");
    }
    for station in &net.stations {
        comma(&mut out, &mut first);
        out.push_str("{\"type\":\"Feature\",\"properties\":{\"kind\":\"stop\",\"name\":");
        out.push_str(&quoted(station.name.as_deref().unwrap_or_default()));
        out.push_str(",\"lines\":");
        out.push_str(&lines_through(net, station.id.0).to_string());
        out.push_str("},\"geometry\":{\"type\":\"Point\",\"coordinates\":");
        position(&mut out, place(scale, anchor, station.cell.centre()));
        out.push_str("}}");
    }
    out.push_str("]}");
    out
}

/// How many different lines call at a station, so a style can draw an
/// interchange larger than a single-line stop without asking twice.
fn lines_through(net: &Network, station: usize) -> usize {
    let mut seen: Vec<crate::network::LineId> = Vec::new();
    for edge in &net.stations[station].edges {
        let line = net.edge(*edge).line;
        if !seen.contains(&line) {
            seen.push(line);
        }
    }
    seen.len()
}

/// Every vertex of a drawn polyline, projected, with the warp's bend between
/// them walked rather than cut across.
fn sampled(scale: &Scale, anchor: &Anchor, points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let span = dx.hypot(dy);
        if !span.is_finite() {
            continue;
        }
        if out.is_empty() {
            out.push(place(scale, anchor, a));
        }
        let steps = (span / SAMPLE).ceil().max(1.0) as usize;
        for s in 1..=steps {
            let t = s as f64 / steps as f64;
            out.push(place(scale, anchor, (a.0 + dx * t, a.1 + dy * t)));
        }
    }
    out
}

/// The box the projected map occupies, as `(west, south, east, north)`, for
/// framing the view on it. `None` for a map with no stations to frame.
pub fn extent(net: &Network, scale: &Scale, anchor: &Anchor) -> Option<(f64, f64, f64, f64)> {
    let mut found: Option<(f64, f64, f64, f64)> = None;
    for station in &net.stations {
        let (lon, lat) = place(scale, anchor, station.cell.centre());
        found = Some(match found {
            None => (lon, lat, lon, lat),
            Some((w, s, e, n)) => (w.min(lon), s.min(lat), e.max(lon), n.max(lat)),
        });
    }
    found
}

/// The width and height of the projected map in kilometres, which is the one
/// figure that says whether a profile has been dragged to a real city's size
/// or is still the shape it was guessed at.
pub fn span_km(net: &Network, scale: &Scale) -> (f64, f64) {
    let mut box_: Option<(f64, f64, f64, f64)> = None;
    for station in &net.stations {
        let (x, y) = scale.warp(station.cell.centre());
        box_ = Some(match box_ {
            None => (x, y, x, y),
            Some((w, s, e, n)) => (w.min(x), s.min(y), e.max(x), n.max(y)),
        });
    }
    match box_ {
        Some((w, s, e, n)) => (e - w, n - s),
        None => (0.0, 0.0),
    }
}

fn comma(out: &mut String, first: &mut bool) {
    match *first {
        true => *first = false,
        false => out.push(','),
    }
}

/// A position as GeoJSON writes one. Six decimal places is about 10 cm, which
/// is finer than any schematic deserves, and the trailing zeros are dropped
/// because there are a few hundred thousand of these in a real map.
fn position(out: &mut String, (lon, lat): (f64, f64)) {
    out.push('[');
    out.push_str(&trimmed(lon));
    out.push(',');
    out.push_str(&trimmed(lat));
    out.push(']');
}

fn trimmed(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    let mut text = format!("{v:.6}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text
}

/// A JSON string. Control characters are spelled out rather than passed
/// through, because a station name is whatever an author typed and one stray
/// newline would make the whole document unreadable.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse, StationId};

    /// Two lines over four stations, with one station due north of the centre
    /// and one due east of it, so a bearing can be checked by eye.
    const MAP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0,0,24,12">
      <g>
        <path d="M0 0l3 0l0 3l-3 0z" fill="white" stroke="rgb(223,223,247)" stroke-width="0.05"/>
        <text>Key to lines</text>
        <path d="M0.5 0.5l1 0" fill="none" stroke="hsl(0,100%,50%)" stroke-width="0.2"/>
        <text>North "quoted" line</text>
        <path d="M0.5 1l1 0" fill="none" stroke="hsl(210,100%,50%)" stroke-width="0.2"/>
        <text>East</text>
      </g>
      <g>
        <path d="M1.5 1.5L1.5 2.5L1.5 3.5" fill="none" stroke="hsl(0,100%,50%)" stroke-width="0.2"/>
        <path d="M1.5 3.5L1.5 4.5L1.5 5.5" fill="none" stroke="hsl(0,100%,50%)" stroke-width="0.2"/>
        <path d="M1.5 3.5L2.5 3.5L3.5 3.5" fill="none" stroke="hsl(210,100%,50%)" stroke-width="0.2"/>
      </g>
      <g>
        <ellipse cx="1.5" cy="1.5" rx="0.35" ry="0.35" fill="white" stroke="black" stroke-width="0.16"/>
        <g><text>Pier</text></g>
        <ellipse cx="1.5" cy="3.5" rx="0.35" ry="0.35" fill="white" stroke="black" stroke-width="0.16"/>
        <g><text>Quay</text></g>
        <path d="M1.5 5.275l0 0.45" stroke="hsl(0,100%,50%)" stroke-width="0.2"/>
        <g><text>Ridge</text></g>
        <path d="M3.5 3.275l0 0.45" stroke="hsl(210,100%,50%)" stroke-width="0.2"/>
        <g><text>Tide</text></g>
      </g>
    </svg>"##;

    fn net() -> Network {
        parse(MAP).expect("fixture parses")
    }

    /// Quay at the centre, a kilometre per unit flat, so a station drawn two
    /// units out is two kilometres out and the arithmetic can be read.
    fn flat(net: &Network) -> Scale {
        let reach = Scale::for_network(net).reach();
        Scale::from_points((1.5, 3.5), vec![(reach, reach)])
    }

    fn at(net: &Network, name: &str) -> StationId {
        net.station_named(name).unwrap_or_else(|| panic!("no station {name}"))
    }

    fn drawn(net: &Network, name: &str) -> (f64, f64) {
        net.station(at(net, name)).cell.centre()
    }

    /// Great-circle kilometres between two `(lon, lat)` positions, which is
    /// what the projection has to agree with.
    fn apart((lon_a, lat_a): (f64, f64), (lon_b, lat_b): (f64, f64)) -> f64 {
        let r = 6371.0088_f64;
        let (p1, p2) = (lat_a.to_radians(), lat_b.to_radians());
        let (dp, dl) = (p2 - p1, (lon_b - lon_a).to_radians());
        let h = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
        2.0 * r * h.sqrt().asin()
    }

    #[test]
    fn the_centre_of_the_map_lands_exactly_on_the_anchor() {
        // Everything else is measured from here, so if this drifts the whole
        // city drifts with it.
        let net = net();
        let scale = flat(&net);
        let anchor = Anchor::at(51.5074, -0.1278).expect("a place");
        let (lon, lat) = place(&scale, &anchor, scale.centre);
        assert_eq!((lon, lat), (-0.1278, 51.5074));
        // And at any bearing: turning the city turns it about its centre.
        for bearing in [0.0, 37.0, 90.0, 180.0, 359.5] {
            let turned = Anchor::new(51.5074, -0.1278, bearing).expect("a place");
            let (lon, lat) = place(&scale, &turned, scale.centre);
            assert!((lon + 0.1278).abs() < 1e-12 && (lat - 51.5074).abs() < 1e-12);
        }
    }

    #[test]
    fn up_the_map_is_north_until_the_bearing_says_otherwise() {
        let net = net();
        let scale = flat(&net);
        // Pier is drawn two units straight up from Quay, which is the centre.
        let pier = drawn(&net, "Pier");
        assert_eq!(pier, (1.5, 1.5));

        let north_up = Anchor::at(10.0, 20.0).expect("a place");
        let (lon, lat) = place(&scale, &north_up, pier);
        assert!((lon - 20.0).abs() < 1e-9, "due north keeps the longitude: {lon}");
        assert!(lat > 10.0, "and goes up the globe: {lat}");
        let two_km = apart((20.0, 10.0), (lon, lat));
        assert!((two_km - 2.0).abs() < 1e-3, "two units at a km each is {two_km} km");

        // A quarter turn clockwise sends the top of the map due east.
        let east = Anchor::new(10.0, 20.0, 90.0).expect("a place");
        let (lon, lat) = place(&scale, &east, pier);
        assert!((lat - 10.0).abs() < 1e-9, "due east keeps the latitude: {lat}");
        assert!(lon > 20.0, "and goes round the globe: {lon}");
        assert!((apart((20.0, 10.0), (lon, lat)) - 2.0).abs() < 1e-3);

        // And half a turn puts it south.
        let upside_down = Anchor::new(10.0, 20.0, 180.0).expect("a place");
        let (lon, lat) = place(&scale, &upside_down, pier);
        assert!((lon - 20.0).abs() < 1e-9);
        assert!(lat < 10.0, "{lat}");
    }

    #[test]
    fn turning_the_city_never_changes_its_shape() {
        // A bearing is a rigid turn, so every distance inside the city has to
        // survive it. This is the invariant that catches a rotation applied to
        // one component and not the other.
        let net = net();
        let scale = flat(&net);
        let pairs = [("Pier", "Quay"), ("Pier", "Tide"), ("Quay", "Ridge"), ("Ridge", "Tide")];
        let upright = Anchor::at(45.0, 9.0).expect("a place");
        let was: Vec<f64> = pairs
            .iter()
            .map(|(a, b)| {
                apart(place(&scale, &upright, drawn(&net, a)), place(&scale, &upright, drawn(&net, b)))
            })
            .collect();
        for bearing in [17.0, 90.0, 183.5, 271.0] {
            let turned = Anchor::new(45.0, 9.0, bearing).expect("a place");
            for ((a, b), before) in pairs.iter().zip(&was) {
                let now = apart(place(&scale, &turned, drawn(&net, a)), place(&scale, &turned, drawn(&net, b)));
                assert!(
                    (now - before).abs() < 1e-3,
                    "{a} to {b} at {bearing}°: {now} km against {before} km",
                );
            }
        }
    }

    #[test]
    fn placing_the_city_keeps_every_distance_the_warp_gave_it() {
        // What makes this a projection of *this* map rather than a picture of
        // it: the warped plane is the city's real shape, and putting it on the
        // globe is a move and a turn, so every distance in it has to come
        // through unchanged. Measured against the warp directly rather than
        // against `Scale::length`, which walks the curve a drawn segment bends
        // into and is therefore longer than the gap between its ends.
        let net = net();
        let scale = Scale::for_network(&net);
        for (lat, bearing) in [(0.0, 0.0), (35.0, 23.0), (-55.0, 190.0), (70.0, 300.0)] {
            let anchor = Anchor::new(lat, 139.0, bearing).expect("a place");
            for (a, b) in [("Pier", "Quay"), ("Pier", "Ridge"), ("Quay", "Tide"), ("Pier", "Tide")] {
                let (from, to) = (drawn(&net, a), drawn(&net, b));
                let (wa, wb) = (scale.warp(from), scale.warp(to));
                let want = (wb.0 - wa.0).hypot(wb.1 - wa.1);
                let globe = apart(place(&scale, &anchor, from), place(&scale, &anchor, to));
                assert!(want > 0.0);
                assert!(
                    (globe - want).abs() / want < 0.002,
                    "{a} to {b} at {lat}°/{bearing}°: {globe} km placed, {want} km warped",
                );
            }
        }
    }

    #[test]
    fn a_placement_refuses_what_is_not_a_place() {
        assert!(Anchor::at(f64::NAN, 0.0).is_none());
        assert!(Anchor::at(0.0, f64::INFINITY).is_none());
        assert!(Anchor::new(0.0, 0.0, f64::NAN).is_none());

        // The poles are past where a Web Mercator basemap goes.
        let north = Anchor::at(89.9, 0.0).expect("a place");
        assert_eq!(north.lat(), MAX_LATITUDE);
        assert_eq!(Anchor::at(-120.0, 0.0).expect("a place").lat(), -MAX_LATITUDE);

        // Longitude and bearing wrap rather than clamp: both are circles.
        assert!((Anchor::at(0.0, 190.0).expect("a place").lon() + 170.0).abs() < 1e-9);
        assert!((Anchor::at(0.0, -190.0).expect("a place").lon() - 170.0).abs() < 1e-9);
        assert_eq!(Anchor::new(0.0, 0.0, 450.0).expect("a place").bearing(), 90.0);
        assert_eq!(Anchor::new(0.0, 0.0, -90.0).expect("a place").bearing(), 270.0);

        // A field mid-edit leaves what was there.
        let mut anchor = Anchor::new(10.0, 20.0, 30.0).expect("a place");
        anchor.set_lat(f64::NAN);
        anchor.set_lon(f64::NAN);
        anchor.set_bearing(f64::NAN);
        assert_eq!((anchor.lat(), anchor.lon(), anchor.bearing()), (10.0, 20.0, 30.0));
        anchor.set_lat(99.0);
        assert_eq!(anchor.lat(), MAX_LATITUDE);
    }

    #[test]
    fn the_warp_bends_a_straight_piece_of_track() {
        // A segment that passes the centre at an angle comes out curved, and
        // that bend is the whole point of projecting rather than overlaying.
        // Measured as the sag of the middle sample off the chord.
        let net = net();
        let scale = Scale::for_network(&net);
        let anchor = Anchor::at(0.0, 0.0).expect("a place");
        let along = sampled(&scale, &anchor, &[(0.5, 1.0), (4.5, 5.0)]);
        assert!(along.len() > 8, "sampled finely: {} points", along.len());
        let (first, last) = (along[0], along[along.len() - 1]);
        let middle = along[along.len() / 2];
        // The chord's midpoint against the sample that should bow off it.
        let mid = ((first.0 + last.0) / 2.0, (first.1 + last.1) / 2.0);
        let sag = apart(mid, middle);
        let chord = apart(first, last);
        assert!(sag > chord * 1e-3, "sag of {sag} km on a {chord} km chord is no bend at all");

        // Walking the samples is longer than the chord, and agrees with what
        // the scale says that piece of track measures.
        let walked: f64 = along.windows(2).map(|p| apart(p[0], p[1])).sum();
        let measured = scale.length(&[(0.5, 1.0), (4.5, 5.0)]);
        assert!(walked > chord);
        assert!((walked - measured).abs() / measured < 0.005, "{walked} km against {measured} km");
    }

    #[test]
    fn the_document_holds_the_whole_map_and_is_valid_json() {
        let net = net();
        let scale = flat(&net);
        let anchor = Anchor::new(-33.8688, 151.2093, 42.0).expect("a place");
        let doc = geojson(&net, &scale, &anchor);

        assert!(valid(&doc), "not valid JSON: {}", &doc[..doc.len().min(200)]);
        assert!(doc.starts_with("{\"type\":\"FeatureCollection\",\"features\":["));
        assert!(doc.ends_with("]}"));
        // A feature per segment of track and one per station, and nothing else.
        assert_eq!(doc.matches("\"kind\":\"track\"").count(), net.edges.len());
        assert_eq!(doc.matches("\"kind\":\"stop\"").count(), net.stations.len());
        // The line's own colour travels with its track.
        assert!(doc.contains("\"colour\":\"hsl(0,100%,50%)\""));
        // A name with a quote in it is escaped rather than ending the string.
        assert!(doc.contains("North \\\"quoted\\\" line"), "the quoted name survives");
        assert!(valid(&doc));
        // Every coordinate is a position on Earth.
        for pair in positions(&doc) {
            assert!(pair.0 >= -180.0 && pair.0 <= 180.0, "longitude {}", pair.0);
            assert!(pair.1 >= -90.0 && pair.1 <= 90.0, "latitude {}", pair.1);
        }
    }

    #[test]
    fn the_extent_frames_every_station() {
        let net = net();
        let scale = flat(&net);
        let anchor = Anchor::new(45.0, -75.0, 11.0).expect("a place");
        let (w, s, e, n) = extent(&net, &scale, &anchor).expect("a map with stations");
        assert!(w < e && s < n, "a box with something in it: {w} {s} {e} {n}");
        for station in &net.stations {
            let (lon, lat) = place(&scale, &anchor, station.cell.centre());
            assert!(lon >= w && lon <= e && lat >= s && lat <= n, "{lon},{lat} outside the box");
        }
        // The fixture is four units across at a kilometre each.
        let (across, down) = span_km(&net, &scale);
        assert!((across - 2.0).abs() < 0.2, "{across} km across");
        assert!((down - 4.0).abs() < 0.2, "{down} km down");
    }

    /// Positions pulled back out of a document, for checking what was written.
    fn positions(doc: &str) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        let mut rest = doc;
        while let Some(open) = rest.find('[') {
            rest = &rest[open + 1..];
            let Some(close) = rest.find(']') else { break };
            let inner = &rest[..close];
            if let Some((lon, lat)) = inner.split_once(',') {
                if let (Ok(lon), Ok(lat)) = (lon.trim().parse(), lat.trim().parse()) {
                    out.push((lon, lat));
                }
            }
        }
        out
    }

    /// Whether a whole document is valid JSON.
    ///
    /// Hand-written because the crate pulls in nothing to read JSON and this
    /// is the only claim that matters about the output: a browser will refuse
    /// the lot over one stray character, so the test has to be real parsing
    /// and not a count of braces.
    fn valid(text: &str) -> bool {
        let bytes = text.as_bytes();
        match value(bytes, 0) {
            Some(at) => space(bytes, at) == bytes.len(),
            None => false,
        }
    }

    fn space(b: &[u8], mut at: usize) -> usize {
        while at < b.len() && (b[at] as char).is_ascii_whitespace() {
            at += 1;
        }
        at
    }

    fn value(b: &[u8], at: usize) -> Option<usize> {
        let at = space(b, at);
        match *b.get(at)? {
            b'{' => series(b, at + 1, b'}', true),
            b'[' => series(b, at + 1, b']', false),
            b'"' => string(b, at),
            b't' => b[at..].starts_with(b"true").then_some(at + 4),
            b'f' => b[at..].starts_with(b"false").then_some(at + 5),
            b'n' => b[at..].starts_with(b"null").then_some(at + 4),
            _ => number(b, at),
        }
    }

    /// The inside of an object or an array, which differ only in whether each
    /// item is preceded by a `"key":`.
    fn series(b: &[u8], mut at: usize, close: u8, keyed: bool) -> Option<usize> {
        at = space(b, at);
        if *b.get(at)? == close {
            return Some(at + 1);
        }
        loop {
            at = space(b, at);
            if keyed {
                at = string(b, at)?;
                at = space(b, at);
                if *b.get(at)? != b':' {
                    return None;
                }
                at += 1;
            }
            at = value(b, at)?;
            at = space(b, at);
            match *b.get(at)? {
                b',' => at += 1,
                c if c == close => return Some(at + 1),
                _ => return None,
            }
        }
    }

    fn string(b: &[u8], at: usize) -> Option<usize> {
        if *b.get(at)? != b'"' {
            return None;
        }
        let mut at = at + 1;
        loop {
            match *b.get(at)? {
                b'"' => return Some(at + 1),
                b'\\' => {
                    match *b.get(at + 1)? {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => at += 2,
                        b'u' => {
                            for i in 2..6 {
                                if !(*b.get(at + i)? as char).is_ascii_hexdigit() {
                                    return None;
                                }
                            }
                            at += 6;
                        }
                        _ => return None,
                    }
                }
                // A raw control character is what the escaping exists to stop.
                c if c < 0x20 => return None,
                _ => at += 1,
            }
        }
    }

    fn number(b: &[u8], at: usize) -> Option<usize> {
        let start = at;
        let mut at = at;
        if *b.get(at)? == b'-' {
            at += 1;
        }
        let digits = at;
        while at < b.len() && b[at].is_ascii_digit() {
            at += 1;
        }
        if at == digits {
            return None;
        }
        if b.get(at) == Some(&b'.') {
            at += 1;
            let places = at;
            while at < b.len() && b[at].is_ascii_digit() {
                at += 1;
            }
            if at == places {
                return None;
            }
        }
        if matches!(b.get(at), Some(b'e' | b'E')) {
            at += 1;
            if matches!(b.get(at), Some(b'+' | b'-')) {
                at += 1;
            }
            let power = at;
            while at < b.len() && b[at].is_ascii_digit() {
                at += 1;
            }
            if at == power {
                return None;
            }
        }
        (at > start).then_some(at)
    }

    #[test]
    fn the_json_checker_in_these_tests_can_tell_the_difference() {
        // A validator that says yes to everything would make the test above
        // worthless, so it is checked against documents it must refuse.
        assert!(valid(r#"{"a":[1,-2.5,3e4,true,false,null,""],"b":{"c":"é\n"}}"#));
        assert!(valid("[]") && valid("{}") && valid(" 12 "));
        for bad in [
            r#"{"a":}"#,
            r#"{"a" 1}"#,
            r#"{a:1}"#,
            "[1,]",
            "[1 2]",
            r#"{"a":1,}"#,
            r#""unclosed"#,
            "[01.]",
            "[1e]",
            "[--1]",
            r#"["raw
newline"]"#,
            r#"["\q"]"#,
            "{}}",
            "[",
        ] {
            assert!(!valid(bad), "should be refused: {bad}");
        }
    }
}
