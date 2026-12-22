//! What kind of service a line runs, and how fast that kind of service goes.
//!
//! A Tennessine map says almost nothing about speed. It says how a line is
//! *drawn* — plain, white-striped, dashed — which the parser reads as
//! [`Mode`], and that is a decent first guess at metro, tram and commuter
//! rail. It is only a guess: the same drawing covers a 50 km/h tram and a
//! 160 km/h express, and an author may well draw a high-speed line like any
//! other. So the categories here start from the drawing and are then the
//! user's to rename, add to, and drag lines between.
//!
//! A category carries the numbers a run between two stops depends on: how
//! fast the service can go, how hard it speeds up, how hard it slows down, and
//! how often it comes. [`Category::run_time`] is what the first three are for
//! — the time to cover a distance from a standing start to a stand — and it is
//! deliberately the only place that arithmetic lives, so the panel's readouts
//! and the journey times cannot drift apart.
//!
//! Frequency is a category's by default and a line's when it says otherwise,
//! because lines of one kind do differ: two metros on the same stock, one
//! every three minutes and one every twelve, are the same category in every
//! way but the wait. What that wait costs is [`crate::timing`]'s business.
//!
//! Whether a category may be ridden at all is kept here too
//! ([`Services::allows`]), even though it is switched on and off in the
//! routing panel rather than in the service settings. "How fast is a tram?" is
//! a question about the map; "can I get there without taking one?" is a
//! question about one journey, and the answer belongs next to the journey.
//!
//! The stand at a stop is a category's too ([`Category::dwell`]). A tram with
//! two doors and a step up is not a metro with a dozen and a level platform,
//! and where the stops are a few hundred metres apart the stands add up to
//! more of the ride than the top speed on the tin ever gets to.
//!
//! One figure here is the journey's rather than any one line's: the walk
//! across an interchange ([`Services::walk`]). It is kept with the categories
//! because that is where it is edited, next to the frequencies it is added
//! to.

use crate::network::{LineId, Mode, Network};

/// Slowest and fastest a category may be set to, in km/h. Wide enough for a
/// funicular at one end and a maglev at the other.
pub const MIN_SPEED: f64 = 5.0;
pub const MAX_SPEED: f64 = 600.0;
/// Gentlest and harshest acceleration or braking, in m/s². The upper end is
/// past anything a standing passenger would forgive.
pub const MIN_RATE: f64 = 0.1;
pub const MAX_RATE: f64 = 4.0;
/// Seconds spent walking across an interchange, and the most that can be set.
/// Flat, because nothing in a Tennessine file says how big a station is.
pub const DEFAULT_WALK: f64 = 60.0;
pub const MAX_WALK: f64 = 900.0;
/// Closest together and furthest apart two services may run, in minutes.
pub const MIN_HEADWAY: f64 = 0.5;
pub const MAX_HEADWAY: f64 = 120.0;
/// Seconds stood at a stop along the way: the usual figure, and the least and
/// most a category may be set to. Nought is a stop nobody is getting off at;
/// five minutes is a timing point, and anything beyond that is a layover
/// rather than a stop.
pub const DEFAULT_DWELL: f64 = 30.0;
pub const MIN_DWELL: f64 = 0.0;
pub const MAX_DWELL: f64 = 300.0;
/// What a journey costs, in whatever unit the map's author keeps fares in.
/// Nothing here is in pounds or yuan: a fantasy city has its own money, and a
/// ratio between two fares means the same thing in any of them.
pub const DEFAULT_BASE_FARE: f64 = 2.0;
pub const DEFAULT_FARE_PER_KM: f64 = 0.2;
/// Ceilings, so that a typo cannot price a hop at a million. Generous: a
/// system with a 500-unit flag fall is somebody's point about a city.
pub const MAX_BASE_FARE: f64 = 1_000.0;
pub const MAX_FARE_PER_KM: f64 = 100.0;
/// Longest category name kept. Names are display text, not identifiers.
pub const MAX_NAME: usize = 40;

/// What one kind of service charges.
///
/// Three numbers and the arithmetic they imply, kept together and apart from
/// the rest of a [`Category`] because this is the one part of a service that
/// has nothing to do with how it moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tariff {
    /// Charged once per journey for using this kind of service at all, however
    /// far. Once per *category*, not once per boarding: changing from one
    /// metro to another is not a second fare, and a system that charged one
    /// would be a system nobody changed trains on.
    pub base: f64,
    /// Charged for each kilometre ridden on it.
    pub per_km: f64,
    /// Whether [`Self::base`] is added to the distance fare or is a floor
    /// under it. See [`Self::fare`].
    pub added: bool,
}

impl Tariff {
    /// What riding `km` of this kind of service costs.
    ///
    /// The only place this arithmetic lives, so a readout in the settings
    /// panel and the price on a journey cannot drift apart.
    ///
    /// Two rules, because both are real and they do different things to a
    /// map. **Added** is a boarding charge and then a rate: every kilometre
    /// costs the same, and a short hop is cheap. **Not added** makes the base
    /// a *minimum* fare, which is the one worth reaching for when the point is
    /// to make a kind of service unattractive for short journeys: a commuter
    /// line with a high minimum fare is still sensible for the long haul it
    /// was built for and a poor idea for three stops, which is exactly how
    /// such a line is usually priced.
    pub fn fare(&self, km: f64) -> f64 {
        let run = self.per_km * km.max(0.0);
        match self.added {
            true => self.base + run,
            false => self.base.max(run),
        }
    }

    /// How far you can ride before the distance fare passes the base. `None`
    /// when it never does, or when the base is added rather than a floor.
    pub fn floor_until(&self) -> Option<f64> {
        match !self.added && self.per_km > 0.0 && self.base > 0.0 {
            true => Some(self.base / self.per_km),
            false => None,
        }
    }
}

/// One kind of service: everything the lines in it have in common.
#[derive(Debug, Clone, PartialEq)]
pub struct Category {
    pub name: String,
    /// km/h.
    pub top_speed: f64,
    /// m/s².
    pub accel: f64,
    /// m/s².
    pub brake: f64,
    /// Minutes between services, which is what a wait is made of. A line in
    /// the category may say otherwise; see [`Services::headway_of`].
    pub headway: f64,
    /// Seconds stood at a stop: doors open, passengers off and on, doors
    /// closed. Paid at every stop passed through along the way, and not at the
    /// one the passenger gets off at.
    pub dwell: f64,
    /// What it charges.
    pub fare: Tariff,
}

impl Category {
    /// What riding `km` of this category costs. See [`Tariff::fare`].
    pub fn fare(&self, km: f64) -> f64 {
        self.fare.fare(km)
    }

    /// Top speed in metres per second, which is what the arithmetic wants.
    pub fn top_ms(&self) -> f64 {
        self.top_speed / 3.6
    }

    /// Seconds from a stand to top speed.
    pub fn time_to_top(&self) -> f64 {
        self.top_ms() / self.accel
    }

    /// Metres covered reaching top speed.
    pub fn distance_to_top(&self) -> f64 {
        self.top_ms().powi(2) / (2.0 * self.accel)
    }

    /// Seconds to cover `km` from a standing start to a stand.
    ///
    /// Speeds up, runs, slows down. On a short enough hop there is no running:
    /// the service brakes the moment it stops accelerating, and never reaches
    /// its top speed at all — which is why station spacing changes a journey
    /// so much more than the top speed on the tin does.
    pub fn run_time(&self, km: f64) -> f64 {
        let metres = (km * 1000.0).max(0.0);
        let (v, a, b) = (self.top_ms(), self.accel, self.brake);
        let ramps = v * v / (2.0 * a) + v * v / (2.0 * b);
        if metres >= ramps {
            v / a + v / b + (metres - ramps) / v
        } else {
            // Peak speed where speeding up has to give way to slowing down.
            let peak = (2.0 * metres * a * b / (a + b)).sqrt();
            peak / a + peak / b
        }
    }
}

/// The categories a map's lines are sorted into.
///
/// Tied to one parsed [`Network`]: lines are held by their index in it, so a
/// `Services` outlives neither a different map nor a re-parse.
#[derive(Debug, Clone, PartialEq)]
pub struct Services {
    /// Never empty. Index 0 is the default: where a line sits until it is
    /// moved, and the one category that cannot be removed.
    categories: Vec<Category>,
    /// Which category each line is in, by line index.
    assigned: Vec<usize>,
    /// Whether the planner may use each category, by category index. Kept
    /// beside the categories so that adding, removing and reordering can
    /// never leave a flag pointing at the wrong one.
    allowed: Vec<bool>,
    /// A line's own headway in minutes where it differs from its category's,
    /// by line index.
    own_headway: Vec<Option<f64>>,
    /// Seconds walking from one platform to another at a change. Not a
    /// category's and not a line's, but edited here alongside them.
    walk: f64,
}

impl Default for Services {
    /// What an app holds before a map is loaded: one category, no lines.
    fn default() -> Self {
        Self::fresh(0, name_of(Mode::Metro), Mode::Metro)
    }
}

impl Services {
    /// One default category, named `name`, with every line in it.
    pub fn fresh(lines: usize, name: &str, like: Mode) -> Self {
        Self {
            categories: vec![from_mode(name, like)],
            assigned: vec![0; lines],
            allowed: vec![true],
            own_headway: vec![None; lines],
            walk: DEFAULT_WALK,
        }
    }

    /// Categories seeded from how the map draws its lines, with the commonest
    /// drawing as the default so most lines need never be dragged anywhere.
    ///
    /// A guess worth making: it is the only thing in the file that speaks
    /// about service at all, and it is right about trams far more often than
    /// not. Renaming or re-dragging it costs the user one gesture.
    pub fn for_network(net: &Network) -> Self {
        let mut counts: Vec<(Mode, usize)> = Vec::new();
        for line in &net.lines {
            match counts.iter_mut().find(|(m, _)| *m == line.mode) {
                Some((_, n)) => *n += 1,
                None => counts.push((line.mode, 1)),
            }
        }
        // Commonest first, and a stable order after that so two parses of one
        // map never disagree about which category is which.
        counts.sort_by_key(|(mode, n)| (std::cmp::Reverse(*n), name_of(*mode)));

        let Some(&(default, _)) = counts.first() else {
            return Self::fresh(net.lines.len(), name_of(Mode::Metro), Mode::Metro);
        };
        let mut services = Self::fresh(net.lines.len(), name_of(default), default);
        for &(mode, _) in counts.iter().skip(1) {
            let at = services.push(from_mode(name_of(mode), mode));
            for line in net.lines.iter().filter(|l| l.mode == mode) {
                services.assign(line.id, at);
            }
        }
        services
    }

    pub fn categories(&self) -> &[Category] {
        &self.categories
    }

    /// How many lines this covers, which is the map's line count.
    pub fn lines(&self) -> usize {
        self.assigned.len()
    }

    /// Which category a line is in. Out-of-range lines read as the default,
    /// so a stale id can never panic the view that is drawing it.
    pub fn category_of(&self, line: LineId) -> usize {
        self.assigned.get(line.0).copied().unwrap_or(0)
    }

    /// Every line in a category, in map order.
    pub fn lines_in(&self, category: usize) -> Vec<LineId> {
        self.assigned
            .iter()
            .enumerate()
            .filter(|(_, at)| **at == category)
            .map(|(i, _)| LineId(i))
            .collect()
    }

    /// Moves a line. A category that does not exist is ignored rather than
    /// obeyed, because the only caller is a drop target.
    pub fn assign(&mut self, line: LineId, category: usize) {
        if category < self.categories.len() {
            if let Some(at) = self.assigned.get_mut(line.0) {
                *at = category;
            }
        }
    }

    /// Adds an empty category, copying the default's numbers as a start, and
    /// returns where it landed.
    pub fn add(&mut self, name: &str) -> usize {
        let mut fresh = self.categories[0].clone();
        fresh.name = trimmed(name);
        self.push(fresh)
    }

    /// Appends a category, switched on, and returns where it landed. The one
    /// place that grows the list, so the flags beside it cannot fall behind.
    fn push(&mut self, category: Category) -> usize {
        self.categories.push(category);
        self.allowed.push(true);
        self.categories.len() - 1
    }

    pub fn rename(&mut self, category: usize, name: &str) {
        if let Some(c) = self.categories.get_mut(category) {
            c.name = trimmed(name);
        }
    }

    /// Removes a category, returning its lines to the default.
    ///
    /// The default itself stays: every line has to be somewhere, and a map
    /// with no categories at all could not be put back together by dragging.
    pub fn remove(&mut self, category: usize) {
        if category == 0 || category >= self.categories.len() {
            return;
        }
        self.categories.remove(category);
        self.allowed.remove(category);
        for at in &mut self.assigned {
            match (*at).cmp(&category) {
                std::cmp::Ordering::Equal => *at = 0,
                std::cmp::Ordering::Greater => *at -= 1,
                std::cmp::Ordering::Less => {}
            }
        }
    }

    pub fn set_top_speed(&mut self, category: usize, kmh: f64) {
        if let Some(c) = self.categories.get_mut(category) {
            c.top_speed = sane(kmh, MIN_SPEED, MAX_SPEED, c.top_speed);
        }
    }

    pub fn set_accel(&mut self, category: usize, ms2: f64) {
        if let Some(c) = self.categories.get_mut(category) {
            c.accel = sane(ms2, MIN_RATE, MAX_RATE, c.accel);
        }
    }

    pub fn set_brake(&mut self, category: usize, ms2: f64) {
        if let Some(c) = self.categories.get_mut(category) {
            c.brake = sane(ms2, MIN_RATE, MAX_RATE, c.brake);
        }
    }

    pub fn set_headway(&mut self, category: usize, minutes: f64) {
        if let Some(c) = self.categories.get_mut(category) {
            c.headway = sane(minutes, MIN_HEADWAY, MAX_HEADWAY, c.headway);
        }
    }

    pub fn set_dwell(&mut self, category: usize, seconds: f64) {
        if let Some(c) = self.categories.get_mut(category) {
            c.dwell = sane(seconds, MIN_DWELL, MAX_DWELL, c.dwell);
        }
    }

    pub fn set_base_fare(&mut self, category: usize, fare: f64) {
        if let Some(c) = self.categories.get_mut(category) {
            c.fare.base = sane(fare, 0.0, MAX_BASE_FARE, c.fare.base);
        }
    }

    pub fn set_fare_per_km(&mut self, category: usize, fare: f64) {
        if let Some(c) = self.categories.get_mut(category) {
            c.fare.per_km = sane(fare, 0.0, MAX_FARE_PER_KM, c.fare.per_km);
        }
    }

    /// Whether the base fare is added to the distance fare, or is a floor
    /// under it.
    pub fn set_base_added(&mut self, category: usize, added: bool) {
        if let Some(c) = self.categories.get_mut(category) {
            c.fare.added = added;
        }
    }

    /// What a category charges. A category that is not there charges nothing,
    /// so a stale index cannot invent a fare.
    pub fn tariff(&self, category: usize) -> Tariff {
        self.categories
            .get(category)
            .map(|c| c.fare)
            .unwrap_or(Tariff { base: 0.0, per_km: 0.0, added: false })
    }

    /// Whether the planner may ride the lines in a category.
    ///
    /// A category that is not there reads as off: there is nothing in it to
    /// ride, and a stale index should narrow a search rather than widen it.
    pub fn allows(&self, category: usize) -> bool {
        self.allowed.get(category).copied().unwrap_or(false)
    }

    pub fn set_allowed(&mut self, category: usize, may: bool) {
        if let Some(slot) = self.allowed.get_mut(category) {
            *slot = may;
        }
    }

    /// Whether the planner may ride a line, which is whether its category is
    /// switched on.
    pub fn can_ride(&self, line: LineId) -> bool {
        self.allows(self.category_of(line))
    }

    /// Minutes between services on a line: its own figure if it has one, its
    /// category's otherwise.
    pub fn headway_of(&self, line: LineId) -> f64 {
        self.own_headway
            .get(line.0)
            .copied()
            .flatten()
            .unwrap_or_else(|| self.categories[self.category_of(line)].headway)
    }

    /// Seconds stood at a stop on a line, which is its category's figure.
    /// Unlike the frequency this is not a line's to differ on: how long the
    /// doors stand open is about the stock and the platforms, which is exactly
    /// what a category is.
    pub fn dwell_of(&self, line: LineId) -> f64 {
        self.categories.get(self.category_of(line)).map_or(DEFAULT_DWELL, |c| c.dwell)
    }

    /// The line's own figure, if it has one. `None` means it follows its
    /// category, including when the category is edited afterwards.
    pub fn own_headway(&self, line: LineId) -> Option<f64> {
        self.own_headway.get(line.0).copied().flatten()
    }

    /// Seconds walking across an interchange at a change, on top of the wait.
    pub fn walk(&self) -> f64 {
        self.walk
    }

    pub fn set_walk(&mut self, seconds: f64) {
        self.walk = sane(seconds, 0.0, MAX_WALK, self.walk);
    }

    /// Gives a line its own headway, or `None` to put it back on its
    /// category's.
    pub fn set_own_headway(&mut self, line: LineId, minutes: Option<f64>) {
        let had = self.own_headway(line);
        if let Some(slot) = self.own_headway.get_mut(line.0) {
            *slot = minutes.map(|m| sane(m, MIN_HEADWAY, MAX_HEADWAY, had.unwrap_or(m)));
        }
    }
}

/// A number from a text field: clamped into range, and refused outright if it
/// is not a number, since a NaN speed would silently poison every time on the
/// map.
fn sane(v: f64, low: f64, high: f64, had: f64) -> f64 {
    match v.is_finite() {
        true => v.clamp(low, high),
        false => had,
    }
}

fn trimmed(name: &str) -> String {
    name.chars().take(MAX_NAME).collect()
}

fn name_of(mode: Mode) -> &'static str {
    match mode {
        Mode::Metro => "Metro",
        Mode::Tram => "Tram",
        Mode::CommuterRail => "Commuter rail",
    }
}

/// Starting numbers for a kind of service. Ordinary figures for ordinary
/// stock, and every one of them is meant to be edited.
fn from_mode(name: &str, mode: Mode) -> Category {
    // The stands differ as much as the speeds do: a tram's two doors and a
    // step up are quick with a handful of passengers, a metro's dozen level
    // doors are quick with a crowd, and a commuter train stands while a long
    // one empties onto a single platform.
    let (top_speed, accel, brake, headway, dwell) = match mode {
        Mode::Metro => (80.0, 1.0, 1.2, 5.0, 30.0),
        Mode::Tram => (50.0, 1.2, 1.5, 8.0, 20.0),
        Mode::CommuterRail => (140.0, 0.7, 0.9, 20.0, 45.0),
    };
    // Fares start as a minimum rather than a surcharge, because that is the
    // shape of most real tariffs and because it is the one that says something
    // about a city: a tram you can ride three stops for the price of a coffee,
    // a commuter line that is poor value until you are going somewhere.
    let (base, per_km) = match mode {
        Mode::Metro => (DEFAULT_BASE_FARE, DEFAULT_FARE_PER_KM),
        Mode::Tram => (1.5, 0.15),
        Mode::CommuterRail => (3.5, 0.3),
    };
    let fare = Tariff { base, per_km, added: false };
    Category { name: trimmed(name), top_speed, accel, brake, headway, dwell, fare }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn services() -> Services {
        Services::fresh(5, "Metro", Mode::Metro)
    }

    /// Stock with the three numbers a run takes, and nothing interesting
    /// about the rest of it.
    fn stock(top_speed: f64, accel: f64, brake: f64) -> Category {
        let name = "Metro".into();
        let fare = Tariff { base: DEFAULT_BASE_FARE, per_km: DEFAULT_FARE_PER_KM, added: false };
        Category { name, top_speed, accel, brake, headway: 5.0, dwell: DEFAULT_DWELL, fare }
    }

    #[test]
    fn every_line_starts_in_the_default_category() {
        let s = services();
        assert_eq!(s.categories().len(), 1);
        assert_eq!(s.lines(), 5);
        for i in 0..5 {
            assert_eq!(s.category_of(LineId(i)), 0);
        }
        assert_eq!(s.lines_in(0).len(), 5);
    }

    #[test]
    fn a_line_goes_where_it_is_dragged() {
        let mut s = services();
        let rail = s.add("Commuter rail");
        s.assign(LineId(3), rail);
        assert_eq!(s.category_of(LineId(3)), rail);
        assert_eq!(s.lines_in(rail), vec![LineId(3)]);
        assert_eq!(s.lines_in(0).len(), 4);
        // A category that is not there is ignored, not obeyed.
        s.assign(LineId(3), 97);
        assert_eq!(s.category_of(LineId(3)), rail);
        s.assign(LineId(99), rail);
        assert_eq!(s.lines(), 5, "and neither is a line that is not there");
    }

    #[test]
    fn removing_a_category_returns_its_lines_to_the_default() {
        let mut s = services();
        let (tram, rail) = (s.add("Tram"), s.add("Commuter rail"));
        s.assign(LineId(1), tram);
        s.assign(LineId(2), rail);
        s.remove(tram);
        assert_eq!(s.categories().len(), 2);
        assert_eq!(s.category_of(LineId(1)), 0, "back to the default");
        // Everything above the gap shuffles down with its lines.
        assert_eq!(s.categories()[1].name, "Commuter rail");
        assert_eq!(s.category_of(LineId(2)), 1);
    }

    #[test]
    fn the_default_category_is_renamable_but_not_removable() {
        let mut s = services();
        s.rename(0, "Underground");
        assert_eq!(s.categories()[0].name, "Underground");
        s.remove(0);
        assert_eq!(s.categories().len(), 1, "every line has to be somewhere");
        s.remove(42);
        assert_eq!(s.categories().len(), 1);
        s.rename(42, "nowhere");
        assert_eq!(s.categories()[0].name, "Underground");
    }

    #[test]
    fn a_new_category_starts_from_the_default_so_it_is_already_usable() {
        let mut s = services();
        s.set_top_speed(0, 95.0);
        s.set_dwell(0, 20.0);
        let next = s.add("High speed metro");
        assert_eq!(s.categories()[next].top_speed, 95.0);
        assert_eq!(s.categories()[next].dwell, 20.0);
        assert_eq!(s.categories()[next].name, "High speed metro");
        assert!(s.lines_in(next).is_empty(), "and empty until something is dragged in");
    }

    #[test]
    fn a_speed_a_train_could_not_do_is_clamped_not_stored() {
        let mut s = services();
        s.set_top_speed(0, 9_000.0);
        assert_eq!(s.categories()[0].top_speed, MAX_SPEED);
        s.set_top_speed(0, -4.0);
        assert_eq!(s.categories()[0].top_speed, MIN_SPEED);
        s.set_accel(0, 0.0);
        assert_eq!(s.categories()[0].accel, MIN_RATE);
        s.set_brake(0, 11.0);
        assert_eq!(s.categories()[0].brake, MAX_RATE);
        // A field mid-edit can hand us nonsense; the old value survives it.
        s.set_top_speed(0, 120.0);
        s.set_top_speed(0, f64::NAN);
        assert_eq!(s.categories()[0].top_speed, 120.0);
    }

    #[test]
    fn a_line_waits_as_often_as_its_category_until_it_says_otherwise() {
        let mut s = services();
        let rail = s.add("Commuter rail");
        s.set_headway(rail, 20.0);
        s.assign(LineId(2), rail);
        assert_eq!(s.headway_of(LineId(0)), 5.0, "the default category's");
        assert_eq!(s.headway_of(LineId(2)), 20.0, "its own category's");
        assert_eq!(s.own_headway(LineId(2)), None, "but nothing of its own");

        // A line that runs more often than its kind usually does.
        s.set_own_headway(LineId(2), Some(7.5));
        assert_eq!(s.headway_of(LineId(2)), 7.5);
        assert_eq!(s.own_headway(LineId(2)), Some(7.5));
        // Editing the category no longer reaches it.
        s.set_headway(rail, 30.0);
        assert_eq!(s.headway_of(LineId(2)), 7.5);
        // Until it is given back.
        s.set_own_headway(LineId(2), None);
        assert_eq!(s.headway_of(LineId(2)), 30.0);

        // And a line keeps its own figure wherever it is dragged.
        s.set_own_headway(LineId(1), Some(2.0));
        s.assign(LineId(1), rail);
        assert_eq!(s.headway_of(LineId(1)), 2.0);
    }

    #[test]
    fn a_frequency_no_railway_could_keep_is_clamped() {
        let mut s = services();
        s.set_headway(0, 0.0);
        assert_eq!(s.categories()[0].headway, MIN_HEADWAY);
        s.set_headway(0, 10_000.0);
        assert_eq!(s.categories()[0].headway, MAX_HEADWAY);
        s.set_own_headway(LineId(0), Some(-3.0));
        assert_eq!(s.headway_of(LineId(0)), MIN_HEADWAY);
        s.set_own_headway(LineId(0), Some(f64::INFINITY));
        assert_eq!(s.headway_of(LineId(0)), MIN_HEADWAY, "nonsense leaves what was there");
    }

    #[test]
    fn a_kind_of_service_stands_at_a_stop_for_as_long_as_it_is_set_to() {
        let mut s = services();
        assert_eq!(s.categories()[0].dwell, DEFAULT_DWELL);
        assert_eq!(s.dwell_of(LineId(0)), DEFAULT_DWELL);

        let tram = s.add("Tram");
        s.set_dwell(tram, 15.0);
        s.assign(LineId(3), tram);
        assert_eq!(s.dwell_of(LineId(3)), 15.0, "its category's stand");
        assert_eq!(s.dwell_of(LineId(0)), DEFAULT_DWELL, "and nothing else moves");

        // A stand is the category's and only the category's: how long the
        // doors are open is about the stock, so there is nothing for a line
        // to say about it the way it does about its frequency.
        s.assign(LineId(3), 0);
        assert_eq!(s.dwell_of(LineId(3)), DEFAULT_DWELL);
        assert_eq!(s.dwell_of(LineId(99)), DEFAULT_DWELL, "and a line that is not there");
    }

    #[test]
    fn a_stand_no_timetable_would_hold_is_clamped() {
        let mut s = services();
        s.set_dwell(0, -10.0);
        assert_eq!(s.categories()[0].dwell, MIN_DWELL, "a stop nobody gets off at");
        s.set_dwell(0, 10_000.0);
        assert_eq!(s.categories()[0].dwell, MAX_DWELL, "beyond this it is a layover");
        s.set_dwell(0, 45.0);
        s.set_dwell(0, f64::NAN);
        assert_eq!(s.categories()[0].dwell, 45.0, "and nonsense leaves what was there");
        s.set_dwell(42, 10.0);
        assert_eq!(s.categories().len(), 1, "a category that is not there is ignored");
    }

    #[test]
    fn each_kind_of_service_starts_from_the_stand_it_usually_keeps() {
        // The drawing is the only thing the file says about service, and it is
        // worth as much of a guess here as it is for the speeds.
        let metro = from_mode("Metro", Mode::Metro);
        let tram = from_mode("Tram", Mode::Tram);
        let rail = from_mode("Commuter rail", Mode::CommuterRail);
        assert!(tram.dwell < metro.dwell, "{} s against {} s", tram.dwell, metro.dwell);
        assert!(rail.dwell > metro.dwell, "{} s against {} s", rail.dwell, metro.dwell);
        for c in [&metro, &tram, &rail] {
            assert!((MIN_DWELL..=MAX_DWELL).contains(&c.dwell), "{} s", c.dwell);
        }
    }

    #[test]
    fn a_base_fare_is_either_a_surcharge_or_a_floor() {
        // The two rules differ most where it matters: on a short hop. Added,
        // the base is paid on top of a small distance fare; as a floor, it is
        // the whole fare until the distance catches up with it.
        let surcharge = Tariff { base: 2.0, per_km: 0.25, added: true };
        let floor = Tariff { base: 2.0, per_km: 0.25, added: false };

        assert_eq!(surcharge.fare(0.0), 2.0, "a boarding charge is paid for boarding");
        assert_eq!(floor.fare(0.0), 2.0, "and a minimum fare is the minimum");
        assert_eq!(surcharge.fare(4.0), 3.0, "2 and a quarter each of four km");
        assert_eq!(floor.fare(4.0), 2.0, "one km short of the floor giving way");
        assert_eq!(floor.fare(8.0), 2.0, "exactly at it");
        assert_eq!(floor.fare(20.0), 5.0, "and past it the distance decides");
        assert_eq!(surcharge.fare(20.0), 7.0);
        // Where the floor gives way is worth knowing, since it is the one
        // figure that says what a tariff is really doing to a map.
        assert_eq!(floor.floor_until(), Some(8.0));
        assert_eq!(surcharge.floor_until(), None, "a surcharge has no floor");
        assert_eq!(Tariff { base: 2.0, per_km: 0.0, added: false }.floor_until(), None);

        // Both only ever grow with the distance, which is what lets a search
        // minimise them at all.
        let mut was = (0.0, 0.0);
        let mut km = 0.0;
        while km < 60.0 {
            let now = (surcharge.fare(km), floor.fare(km));
            assert!(now.0 >= was.0 && now.1 >= was.1, "at {km} km: {now:?} after {was:?}");
            was = now;
            km += 0.1;
        }
        // And neither pays for a distance nobody rode.
        assert_eq!(floor.fare(-5.0), 2.0);
    }

    #[test]
    fn a_fare_is_a_categorys_and_is_clamped_like_everything_else() {
        let mut s = services();
        assert_eq!(s.tariff(0).base, DEFAULT_BASE_FARE);
        assert_eq!(s.tariff(0).per_km, DEFAULT_FARE_PER_KM);
        assert!(!s.tariff(0).added, "a floor by default, not a surcharge");

        s.set_base_fare(0, 8.0);
        s.set_fare_per_km(0, 0.45);
        s.set_base_added(0, true);
        assert_eq!(s.categories()[0].fare(10.0), 8.0 + 4.5);

        s.set_base_fare(0, -3.0);
        assert_eq!(s.tariff(0).base, 0.0, "a free service is a real thing");
        s.set_base_fare(0, 1e9);
        assert_eq!(s.tariff(0).base, MAX_BASE_FARE);
        s.set_fare_per_km(0, -1.0);
        assert_eq!(s.tariff(0).per_km, 0.0);
        s.set_fare_per_km(0, 1e9);
        assert_eq!(s.tariff(0).per_km, MAX_FARE_PER_KM);
        // A field mid-edit leaves what was there.
        s.set_base_fare(0, 4.0);
        s.set_base_fare(0, f64::NAN);
        assert_eq!(s.tariff(0).base, 4.0);

        // A category that is not there charges nothing rather than panicking.
        let gone = s.tariff(97);
        assert_eq!((gone.base, gone.per_km), (0.0, 0.0));
        s.set_base_fare(97, 5.0);
        assert_eq!(s.categories().len(), 1);
    }

    #[test]
    fn a_new_category_charges_what_the_default_charges() {
        let mut s = services();
        s.set_base_fare(0, 6.0);
        s.set_fare_per_km(0, 0.9);
        s.set_base_added(0, true);
        let next = s.add("Express");
        assert_eq!(s.tariff(next), s.tariff(0), "copied like every other number");
    }

    #[test]
    fn each_kind_of_service_starts_from_what_that_kind_usually_charges() {
        let tram = from_mode("Tram", Mode::Tram);
        let metro = from_mode("Metro", Mode::Metro);
        let rail = from_mode("Commuter rail", Mode::CommuterRail);
        assert!(tram.fare.base < metro.fare.base, "a tram is the cheap way in");
        assert!(rail.fare.base > metro.fare.base, "and the train is not");
        // Over a long ride the order is the same, which is the point of
        // pricing by the kilometre as well as by the boarding.
        assert!(rail.fare(30.0) > metro.fare(30.0));
        for c in [&tram, &metro, &rail] {
            assert!(!c.fare.added, "a floor to begin with");
            assert!(c.fare.base <= MAX_BASE_FARE && c.fare.per_km <= MAX_FARE_PER_KM);
        }
    }

    #[test]
    fn the_walk_across_an_interchange_is_a_setting_of_its_own() {
        let mut s = services();
        assert_eq!(s.walk(), DEFAULT_WALK);
        s.set_walk(150.0);
        assert_eq!(s.walk(), 150.0);
        // A station big enough to take a quarter of an hour to cross is not
        // one this model has anything to say about.
        s.set_walk(10_000.0);
        assert_eq!(s.walk(), MAX_WALK);
        s.set_walk(-30.0);
        assert_eq!(s.walk(), 0.0, "a cross-platform change is a real thing");
        s.set_walk(f64::NAN);
        assert_eq!(s.walk(), 0.0, "and nonsense leaves what was there");
    }

    #[test]
    fn a_category_can_be_switched_out_of_the_routing() {
        let mut s = services();
        let rail = s.add("Commuter rail");
        s.assign(LineId(4), rail);
        assert!(s.allows(0) && s.allows(rail), "everything is on to begin with");

        s.set_allowed(rail, false);
        assert!(!s.allows(rail));
        assert!(!s.can_ride(LineId(4)), "its lines go with it");
        assert!(s.can_ride(LineId(0)), "and nothing else does");

        // Switching the last one off is allowed: it is a state the routing
        // panel can be left in, and it has to be reported, not prevented.
        s.set_allowed(0, false);
        assert!(!s.allows(0) && !s.allows(rail), "nothing left to ride");
        s.set_allowed(0, true);
        assert!(s.allows(0));

        // A category that is not there cannot be switched either way.
        s.set_allowed(97, false);
        assert_eq!(s.categories().len(), 2);
        assert!(!s.allows(97), "and reads as off");
    }

    #[test]
    fn the_switches_follow_their_categories_when_one_is_removed() {
        // The flags live in a list beside the categories, so a removal in the
        // middle is exactly where they could come adrift.
        let mut s = services();
        let (tram, rail) = (s.add("Tram"), s.add("Commuter rail"));
        s.assign(LineId(1), tram);
        s.assign(LineId(2), rail);
        s.set_allowed(rail, false);

        s.remove(tram);
        assert_eq!(s.categories()[1].name, "Commuter rail");
        assert!(!s.allows(1), "still the switch of the category it was set on");
        assert!(!s.can_ride(LineId(2)));
        assert!(s.can_ride(LineId(1)), "a line sent back to the default rides again");
        assert!(!s.allows(2), "and nothing is left behind the end of the list");
    }

    #[test]
    fn a_new_category_is_one_the_planner_may_use() {
        let mut s = services();
        s.set_allowed(0, false);
        let next = s.add("High speed metro");
        assert!(s.allows(next), "a category nobody could ride would be a trap");
    }

    #[test]
    fn a_name_cannot_grow_without_end() {
        let mut s = services();
        s.rename(0, &"x".repeat(500));
        assert_eq!(s.categories()[0].name.chars().count(), MAX_NAME);
    }

    #[test]
    fn a_long_run_speeds_up_runs_and_slows_down() {
        // 72 km/h is 20 m/s: 20 s and 200 m to get there at 1 m/s², 10 s and
        // 100 m to stop at 2 m/s². Ten km leaves 9.7 km in the middle.
        let c = stock(72.0, 1.0, 2.0);
        assert!((c.time_to_top() - 20.0).abs() < 1e-9);
        assert!((c.distance_to_top() - 200.0).abs() < 1e-9);
        let want = 20.0 + 10.0 + 9_700.0 / 20.0;
        assert!((c.run_time(10.0) - want).abs() < 1e-9, "got {}", c.run_time(10.0));
    }

    #[test]
    fn a_short_hop_never_reaches_top_speed() {
        let c = stock(72.0, 1.0, 2.0);
        // 300 m is exactly the two ramps, so it touches top speed and no more.
        let touching = c.run_time(0.3);
        assert!((touching - 30.0).abs() < 1e-9, "got {touching}");
        // Half of that cannot be done at an average of the same speed.
        let short = c.run_time(0.15);
        assert!(short > touching / 2.0, "{short} s for half the distance");
        assert!(short < touching, "{short} s against {touching} s");
        assert_eq!(c.run_time(0.0), 0.0);
        assert_eq!(c.run_time(-5.0), 0.0, "a negative distance is no distance");
    }

    #[test]
    fn the_run_is_continuous_where_the_two_cases_meet() {
        // The seam between "reaches top speed" and "does not" is where a
        // mistake would hide, so it is walked across.
        let c = stock(80.0, 1.0, 1.2);
        let seam = (c.distance_to_top() + c.top_ms().powi(2) / (2.0 * c.brake)) / 1000.0;
        let (just_under, just_over) = (c.run_time(seam - 1e-6), c.run_time(seam + 1e-6));
        assert!((just_under - just_over).abs() < 1e-3, "{just_under} vs {just_over}");
        // And it only ever takes longer to go further.
        let mut last = 0.0;
        let mut km = 0.0;
        while km < 20.0 {
            let now = c.run_time(km);
            assert!(now >= last, "{now} s at {km} km after {last} s");
            last = now;
            km += 0.01;
        }
    }

    #[test]
    fn a_fast_service_only_wins_once_the_stops_are_far_enough_apart() {
        let metro = from_mode("Metro", Mode::Metro);
        let rail = from_mode("Commuter rail", Mode::CommuterRail);
        // Stops close together and the gentler acceleration decides it: over a
        // kilometre the commuter train is still getting going and the metro,
        // already at its own top speed, is gone. A top speed on the tin says
        // nothing until there is room to use it.
        for km in [0.2, 0.5, 1.0] {
            assert!(
                rail.run_time(km) > metro.run_time(km),
                "over {km} km: rail {} s, metro {} s",
                rail.run_time(km),
                metro.run_time(km),
            );
        }
        // Give it room and the top speed is what it is for.
        for km in [3.0, 10.0] {
            assert!(
                rail.run_time(km) < metro.run_time(km),
                "over {km} km: rail {} s, metro {} s",
                rail.run_time(km),
                metro.run_time(km),
            );
        }
    }
}
