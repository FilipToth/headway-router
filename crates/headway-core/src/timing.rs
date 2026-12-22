//! How long a journey takes.
//!
//! Everything needed for that now exists separately: [`Scale`] turns drawn
//! track into kilometres, and a line's [`Services`] category says how fast it
//! covers them and how hard it speeds up and slows down. This module is where
//! the two meet, and it is the only place that decides what a journey costs —
//! the planner searches on exactly the seconds reported afterwards, so the
//! route shown and the time shown can never come from different models.
//!
//! A change between lines costs two different things, and they are kept
//! apart because only one of them is about the stations:
//!
//! * The walk across to the other platform ([`Services::walk`]), which is one
//!   figure for the whole map, since nothing in the file says how big a
//!   station is.
//! * The wait, which is **half the headway** of the line being boarded —
//!   the average for a passenger who turns up without consulting a timetable,
//!   which is how people use a metro and roughly how they use anything that
//!   comes often. It is the frequency, not the station, that makes a change at
//!   a twenty-minute commuter line cost four times one at a five-minute metro.
//!
//! The stand at a stop along the way is the line's category's
//! ([`Category::dwell`]), for the same reason the frequency is: a tram that
//! stands fifteen seconds and a commuter train that stands three quarters of a
//! minute are not the same journey over the same track. On a line with stops
//! every few hundred metres the stands are the larger part of the ride.
//!
//! A line the planner may not use is still timed here. Switching a service
//! category off in the routing panel does not change what riding it would
//! cost — it only stops the search offering it — so [`Timing::rides`] is asked
//! separately from [`Timing::edge`], and the debug labels on the map keep
//! telling the truth about track nobody is being routed over.
//!
//! Boarding the *first* service is not charged a wait. The journey time is
//! time spent travelling, and a passenger starting out can look up a departure
//! in a way that one already mid-journey cannot. Comparing two routes is
//! unaffected either way whenever they start on the same line, and when they
//! do not, it is the kind of thing a departure board answers and this model
//! cannot.
//!
//! Money is here for the same reason the seconds are: it is a cost of riding
//! this map, it comes from the same three parts (the drawn track, the profile
//! that measures it, the category the line is in), and the planner has to be
//! able to minimise it. A fare is not a sum of edge costs, though, and
//! [`Self::fare`] is where that is dealt with: a base fare is charged once per
//! *category* a journey uses, however many times you board it, so two metro
//! legs either side of a change are one metro fare. [`crate::route::cheapest`]
//! explains what that does to a search.
//!
//! The per-edge times are worked out once, when a `Timing` is built, because
//! a scale is dragged live and a search that re-measured every segment through
//! the warp on every relaxation would do it thousands of times a frame.

use crate::network::{EdgeId, LineId, Network};
use crate::route::{Journey, Leg};
use crate::scale::Scale;
#[cfg(doc)]
use crate::service::Category;
use crate::service::{Services, Tariff};

/// What riding this map costs, in seconds.
///
/// Built from a network, a scale and a set of services, and worth rebuilding
/// whenever any of the three changes — which is cheap, and is why it borrows
/// the map rather than holding a copy of it.
#[derive(Debug, Clone)]
pub struct Timing<'a> {
    net: &'a Network,
    /// Seconds to ride each edge, stop to stop, by edge index.
    seconds: Vec<f64>,
    /// Seconds of expected wait for each line, by line index: half its
    /// headway.
    waits: Vec<f64>,
    /// Whether the planner may ride each line, by line index.
    ridable: Vec<bool>,
    /// Seconds stood at a stop along the way on each line, by line index.
    dwells: Vec<f64>,
    /// Real kilometres of each edge, by edge index. Measured through the warp
    /// once, here, because a fare is a distance before it is money and the
    /// search asks for it as often as it asks for the seconds.
    kms: Vec<f64>,
    /// Which service category each line is in, by line index.
    kinds: Vec<usize>,
    /// What each category charges, by category index.
    tariffs: Vec<Tariff>,
    /// Seconds to walk across an interchange.
    pub walk: f64,
}

impl<'a> Timing<'a> {
    /// Times every segment of the map under a scale and a set of services.
    pub fn new(net: &'a Network, scale: &Scale, services: &Services) -> Self {
        let seconds = net
            .edges
            .iter()
            .map(|edge| {
                let km = scale.length(&edge.polyline);
                let at = services.category_of(edge.line);
                match services.categories().get(at) {
                    Some(category) => category.run_time(km),
                    None => 0.0,
                }
            })
            .collect();
        let waits = net
            .lines
            .iter()
            .map(|line| services.headway_of(line.id) * 60.0 / 2.0)
            .collect();
        // The two reasons a line is not an option are folded together here,
        // because the search has no use for the difference: a line drawn so
        // that it cannot be followed is as unridable as one switched off.
        let ridable = net
            .lines
            .iter()
            .map(|line| line.routable && services.can_ride(line.id))
            .collect();
        let dwells = net.lines.iter().map(|line| services.dwell_of(line.id)).collect();
        let kms = net.edges.iter().map(|edge| scale.length(&edge.polyline)).collect();
        let kinds = net.lines.iter().map(|line| services.category_of(line.id)).collect();
        let tariffs = (0..services.categories().len()).map(|at| services.tariff(at)).collect();
        Self { net, seconds, waits, ridable, dwells, kms, kinds, tariffs, walk: services.walk() }
    }

    /// The map timed with a fresh scale and fresh service categories, which is
    /// what a map is worth before anyone has said otherwise.
    pub fn fresh(net: &'a Network) -> Self {
        Self::new(net, &Scale::for_network(net), &Services::for_network(net))
    }

    pub fn net(&self) -> &'a Network {
        self.net
    }

    /// Seconds to ride one segment, stop to stop.
    pub fn edge(&self, id: EdgeId) -> f64 {
        self.seconds.get(id.0).copied().unwrap_or(0.0)
    }

    /// Seconds of expected wait for a line: half the gap between its services.
    pub fn wait(&self, line: LineId) -> f64 {
        self.waits.get(line.0).copied().unwrap_or(0.0)
    }

    /// Seconds stood at a stop along the way on a line, which is what its
    /// service category stands for.
    pub fn dwell(&self, line: LineId) -> f64 {
        self.dwells.get(line.0).copied().unwrap_or(0.0)
    }

    /// Real kilometres of one segment, stop to stop.
    pub fn km(&self, id: EdgeId) -> f64 {
        self.kms.get(id.0).copied().unwrap_or(0.0)
    }

    /// Which service category a line is in.
    pub fn kind(&self, line: LineId) -> usize {
        self.kinds.get(line.0).copied().unwrap_or(0)
    }

    /// How many service categories the map is sorted into.
    pub fn kinds(&self) -> usize {
        self.tariffs.len()
    }

    /// What a category charges.
    pub fn tariff(&self, kind: usize) -> Tariff {
        self.tariffs
            .get(kind)
            .copied()
            .unwrap_or(Tariff { base: 0.0, per_km: 0.0, added: false })
    }

    /// The distance part of riding one segment, in money. The only part of a
    /// fare that adds up edge by edge, which is what a search can minimise;
    /// the bases are [`Self::fare`]'s business.
    pub fn money(&self, id: EdgeId) -> f64 {
        // Like every other cost here, a segment that is not there costs
        // nothing rather than panicking: these are read by views drawing from
        // a map that may already have been replaced.
        let Some(edge) = self.net.edges.get(id.0) else {
            return 0.0;
        };
        self.tariff(self.kind(edge.line)).per_km * self.km(id)
    }

    /// What a journey costs, category by category, in the order it first rides
    /// each one.
    ///
    /// A fare is charged per *category*, not per leg and not per boarding: all
    /// the metro kilometres of a journey are one metro fare however many metro
    /// trains it took, which is why this gathers the distance up first and
    /// prices it afterwards. A system that charged twice for a change is one
    /// nobody would change on, and a router that modelled one would route
    /// around changes that cost nothing.
    pub fn fares(&self, journey: &Journey) -> Vec<(usize, f64)> {
        let mut ridden: Vec<(usize, f64)> = Vec::new();
        for leg in &journey.legs {
            let kind = self.kind(leg.line);
            let km: f64 = leg.edges.iter().map(|id| self.km(*id)).sum();
            match ridden.iter_mut().find(|(had, _)| *had == kind) {
                Some((_, total)) => *total += km,
                None => ridden.push((kind, km)),
            }
        }
        ridden.into_iter().map(|(kind, km)| (kind, self.tariff(kind).fare(km))).collect()
    }

    /// What a journey costs altogether.
    pub fn fare(&self, journey: &Journey) -> f64 {
        self.fares(journey).iter().map(|(_, money)| money).sum()
    }

    /// Whether the planner may ride a line at all: its service category is
    /// switched on, and the map draws it in a way that can be followed.
    pub fn rides(&self, line: LineId) -> bool {
        self.ridable.get(line.0).copied().unwrap_or(false)
    }

    /// Whether there is anything at all to ride. False when every service
    /// category has been switched off.
    pub fn anything_rides(&self) -> bool {
        self.ridable.iter().any(|on| *on)
    }

    /// Seconds to change onto a line: the walk, and then the wait.
    pub fn boarding(&self, line: LineId) -> f64 {
        self.walk + self.wait(line)
    }

    /// Seconds aboard for one leg: every segment, and a stand at each stop
    /// between them. Boarding and alighting are the journey's business, not
    /// the leg's.
    pub fn leg(&self, leg: &Leg) -> f64 {
        let riding: f64 = leg.edges.iter().map(|id| self.edge(*id)).sum();
        riding + self.dwell(leg.line) * leg.edges.len().saturating_sub(1) as f64
    }

    /// Seconds from boarding the first service to stepping off the last.
    pub fn journey(&self, journey: &Journey) -> f64 {
        let riding: f64 = journey.legs.iter().map(|leg| self.leg(leg)).sum();
        // Every leg but the first was changed onto, and what that cost depends
        // on how often the line it changed onto runs.
        let changes: f64 = journey.legs.iter().skip(1).map(|leg| self.boarding(leg.line)).sum();
        riding + changes
    }

    /// What riding `edge` adds, having arrived on `arrived_on` — nothing extra
    /// when boarding at the origin, a stand when staying aboard, the change
    /// when swapping lines. The planner's cost function, and the reason the
    /// reported time matches the one searched on.
    pub(crate) fn step(&self, edge: EdgeId, arrived_on: Option<LineId>) -> f64 {
        let riding = self.edge(edge);
        let onto = self.net.edge(edge).line;
        match arrived_on {
            None => riding,
            Some(line) if line == onto => riding + self.dwell(onto),
            Some(_) => riding + self.boarding(onto),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{DEFAULT_DWELL, MAX_HEADWAY};
    use crate::{fastest, parse, Mode, Services, StationId};

    /// Two lines over five stations, one of them slow.
    const MAP: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0,0,24,12">
      <g>
        <path d="M0 0l3 0l0 3l-3 0z" fill="white" stroke="rgb(223,223,247)" stroke-width="0.05"/>
        <text>Key to lines</text>
        <path d="M0.5 0.5l1 0" fill="none" stroke="hsl(0,100%,50%)" stroke-width="0.2"/>
        <text>North</text>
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

    fn at(net: &Network, name: &str) -> StationId {
        net.station_named(name).unwrap_or_else(|| panic!("no station {name}"))
    }

    #[test]
    fn a_journey_costs_what_the_search_was_told_it_costs() {
        // The one invariant that matters: if these drift, the app shows a time
        // for a route that was chosen by a different number.
        let net = net();
        let timing = Timing::fresh(&net);
        for (a, b) in [("Pier", "Ridge"), ("Pier", "Tide"), ("Ridge", "Tide")] {
            let journey = fastest(&timing, at(&net, a), at(&net, b)).expect("a route");
            assert!(
                (journey.seconds - timing.journey(&journey)).abs() < 1e-9,
                "{a} to {b}: searched {} s, reported {} s",
                journey.seconds,
                timing.journey(&journey),
            );
        }
    }

    #[test]
    fn the_parts_of_a_journey_add_up_to_the_whole() {
        let net = net();
        let timing = Timing::fresh(&net);
        let journey = fastest(&timing, at(&net, "Pier"), at(&net, "Tide")).expect("a route");
        assert_eq!(journey.transfers(), 1, "Pier to Tide is a change at Quay");

        let legs: f64 = journey.legs.iter().map(|leg| timing.leg(leg)).sum();
        let change = timing.boarding(journey.legs[1].line);
        assert!((journey.seconds - legs - change).abs() < 1e-9);

        // And a leg is its segments plus a stand at each stop in between.
        for leg in &journey.legs {
            let riding: f64 = leg.edges.iter().map(|id| timing.edge(*id)).sum();
            let stands = timing.dwell(leg.line) * (leg.edges.len() - 1) as f64;
            assert!((timing.leg(leg) - riding - stands).abs() < 1e-9);
        }
    }

    #[test]
    fn a_slower_category_makes_for_a_longer_ride() {
        let net = net();
        let quick = Timing::fresh(&net);
        let before = quick.edge(crate::EdgeId(0));

        let mut services = Services::for_network(&net);
        services.set_top_speed(0, 20.0);
        services.set_accel(0, 0.3);
        let crawling = Timing::new(&net, &Scale::for_network(&net), &services);
        assert!(
            crawling.edge(crate::EdgeId(0)) > before * 1.5,
            "{} s should be well over {before} s",
            crawling.edge(crate::EdgeId(0)),
        );
    }

    #[test]
    fn a_stretched_scale_makes_for_a_longer_ride_too() {
        let net = net();
        let plain = Timing::fresh(&net);
        let reach = Scale::for_network(&net).reach();
        let far = Scale::from_points(Scale::for_network(&net).centre, vec![(reach, reach * 8.0)]);
        let stretched = Timing::new(&net, &far, &Services::for_network(&net));
        assert!(stretched.edge(crate::EdgeId(0)) > plain.edge(crate::EdgeId(0)));
    }

    #[test]
    fn a_change_costs_the_walk_plus_half_the_wait_for_what_is_boarded() {
        let net = net();
        let mut services = Services::for_network(&net);
        let east = net.lines.iter().find(|l| l.name == "East").expect("the East line").id;

        let often = Timing::new(&net, &Scale::for_network(&net), &services);
        assert!(
            (often.boarding(east) - often.walk - often.wait(east)).abs() < 1e-9,
            "a change is the walk and then the wait",
        );
        assert!((often.wait(east) - 5.0 * 60.0 / 2.0).abs() < 1e-9, "half of a five minute gap");

        // The walk is the user's to set, and is added to every wait.
        services.set_walk(240.0);
        let strolling = Timing::new(&net, &Scale::for_network(&net), &services);
        assert!(
            (strolling.boarding(east) - often.boarding(east) - 180.0).abs() < 1e-9,
            "three more minutes of walking is three more minutes",
        );
        services.set_walk(crate::service::DEFAULT_WALK);

        // A line that runs every half hour is a far worse thing to change onto
        // than one that runs every five minutes, and only the frequency says so.
        services.set_own_headway(east, Some(30.0));
        let rarely = Timing::new(&net, &Scale::for_network(&net), &services);
        assert!((rarely.wait(east) - 15.0 * 60.0).abs() < 1e-9);
        assert!(
            rarely.boarding(east) > often.boarding(east) + 12.0 * 60.0,
            "{} s against {} s",
            rarely.boarding(east),
            often.boarding(east),
        );
        // The walk is the only part the frequency does not move.
        assert_eq!(rarely.walk, often.walk);
    }

    #[test]
    fn a_leg_stands_for_as_long_as_the_line_it_rides_stands() {
        let net = net();
        let mut services = Services::for_network(&net);
        let line = |name: &str| {
            net.lines.iter().find(|l| l.name == name).unwrap_or_else(|| panic!("{name}")).id
        };
        let plain = Timing::new(&net, &Scale::for_network(&net), &services);
        let journey = fastest(&plain, at(&net, "Pier"), at(&net, "Ridge")).expect("a route");
        assert_eq!(journey.transfers(), 0, "straight down the North line through Quay");

        // Two segments with one stop in between, so the leg holds exactly one
        // stand, and a minute longer standing is a minute longer journey.
        services.set_dwell(0, DEFAULT_DWELL + 60.0);
        let standing = Timing::new(&net, &Scale::for_network(&net), &services);
        assert!(
            (standing.journey(&journey) - plain.journey(&journey) - 60.0).abs() < 1e-9,
            "{} s against {} s",
            standing.journey(&journey),
            plain.journey(&journey),
        );

        // With two categories standing for different lengths, the stand is
        // the ridden line's and the search still reports what it searched on.
        let brisk = services.add("Brisk");
        services.assign(line("East"), brisk);
        services.set_dwell(brisk, 5.0);
        let mixed = Timing::new(&net, &Scale::for_network(&net), &services);
        assert_eq!(mixed.dwell(line("East")), 5.0);
        assert_eq!(mixed.dwell(line("North")), DEFAULT_DWELL + 60.0);
        for (a, b) in [("Pier", "Tide"), ("Ridge", "Tide")] {
            let found = fastest(&mixed, at(&net, a), at(&net, b)).expect("a route");
            assert!(
                (found.seconds - mixed.journey(&found)).abs() < 1e-9,
                "{a} to {b}: searched {} s, reported {} s",
                found.seconds,
                mixed.journey(&found),
            );
        }
    }

    #[test]
    fn a_rare_line_is_worth_avoiding_even_when_it_is_quicker_to_ride() {
        let net = net();
        let mut services = Services::for_network(&net);
        let east = net.lines.iter().find(|l| l.name == "East").expect("the East line").id;
        services.set_own_headway(east, Some(MAX_HEADWAY));
        let timing = Timing::new(&net, &Scale::for_network(&net), &services);

        let journey = fastest(&timing, at(&net, "Pier"), at(&net, "Tide")).expect("a route");
        // Still the only way there, but the hour it now takes is the wait.
        assert_eq!(journey.transfers(), 1);
        assert!(
            journey.seconds > MAX_HEADWAY * 60.0 / 2.0,
            "{} s should be dominated by the wait",
            journey.seconds,
        );
    }

    #[test]
    fn a_line_in_a_switched_off_category_is_still_timed_honestly() {
        let net = net();
        let mut services = Services::for_network(&net);
        let east = net.lines.iter().find(|l| l.name == "East").expect("the East line").id;
        let open = Timing::new(&net, &Scale::for_network(&net), &services);

        let apart = services.add("Not today");
        services.assign(east, apart);
        services.set_allowed(apart, false);
        let shut = Timing::new(&net, &Scale::for_network(&net), &services);

        assert!(open.rides(east) && open.anything_rides());
        assert!(!shut.rides(east), "the planner may not use it");
        assert!(shut.anything_rides(), "but the rest of the map is still open");
        // What riding it would cost is unchanged: the map's labels are drawn
        // from these figures whether or not a route is offered over them.
        for edge in &net.edges {
            assert_eq!(shut.edge(edge.id), open.edge(edge.id));
        }
        assert_eq!(shut.wait(east), open.wait(east));

        services.set_allowed(0, false);
        let closed = Timing::new(&net, &Scale::for_network(&net), &services);
        assert!(!closed.anything_rides(), "with every category off there is nothing to ride");
    }


    /// The fixture measured a kilometre to the map unit, so a fare can be
    /// checked by arithmetic rather than by what came out last time.
    fn per_km<'a>(net: &'a Network, services: &Services) -> Timing<'a> {
        let straight = Scale::from_points((1.5, 3.5), vec![(40.0, 40.0)]);
        Timing::new(net, &straight, services)
    }

    #[test]
    fn a_base_fare_is_charged_once_per_category_however_often_you_board_it() {
        // The whole of the fare model in one journey: Pier to Tide rides the
        // North line, changes at Quay and rides the East line. Put both in one
        // category and that is one fare; split them and it is two.
        let net = net();
        let line = |name: &str| {
            net.lines.iter().find(|l| l.name == name).unwrap_or_else(|| panic!("{name}")).id
        };
        let mut services = Services::for_network(&net);
        services.set_base_fare(0, 2.0);
        services.set_fare_per_km(0, 0.25);
        services.set_base_added(0, false);

        let timing = per_km(&net, &services);
        let journey = fastest(&timing, at(&net, "Pier"), at(&net, "Tide")).expect("a route");
        assert_eq!(journey.transfers(), 1, "a change at Quay");
        assert_eq!(timing.fares(&journey).len(), 1, "two legs of one kind is one fare");

        // 2 units down and 2 across at a km each: 4 km, under the floor.
        let km: f64 = journey.legs.iter().flat_map(|l| &l.edges).map(|e| timing.km(*e)).sum();
        assert!((km - 4.0).abs() < 1e-9, "{km} km");
        assert!((timing.fare(&journey) - 2.0).abs() < 1e-9, "the floor, not the distance");

        // Far enough and the distance passes the floor.
        services.set_fare_per_km(0, 1.0);
        let dearer = per_km(&net, &services);
        assert!((dearer.fare(&journey) - 4.0).abs() < 1e-9);
        // And as a surcharge the two are added instead.
        services.set_base_added(0, true);
        let added = per_km(&net, &services);
        assert!((added.fare(&journey) - 6.0).abs() < 1e-9);

        // Split the two lines between two categories and both bases are paid,
        // each on its own distance.
        services.set_base_added(0, false);
        services.set_fare_per_km(0, 0.25);
        let apart = services.add("Overground");
        services.assign(line("East"), apart);
        services.set_base_fare(apart, 5.0);
        services.set_fare_per_km(apart, 0.1);
        let split = per_km(&net, &services);
        let parts = split.fares(&journey);
        assert_eq!(parts.len(), 2, "one fare per kind of service ridden");
        assert_eq!(parts[0].0, 0, "in the order they are ridden");
        assert_eq!(parts[1].0, apart);
        // 2 km of each: both under their floors, so both pay the floor.
        assert!((parts[0].1 - 2.0).abs() < 1e-9, "{:?}", parts);
        assert!((parts[1].1 - 5.0).abs() < 1e-9, "{:?}", parts);
        assert!((split.fare(&journey) - 7.0).abs() < 1e-9);
    }

    #[test]
    fn the_distance_part_of_a_fare_is_what_a_search_can_add_up() {
        // `money` is the per-edge part and must be exactly the rate times the
        // distance, because a search minimises the sum of it.
        let net = net();
        let mut services = Services::for_network(&net);
        services.set_fare_per_km(0, 0.4);
        let timing = per_km(&net, &services);
        for edge in &net.edges {
            let want = 0.4 * timing.km(edge.id);
            assert!((timing.money(edge.id) - want).abs() < 1e-12, "edge {}", edge.id.0);
        }
        // A rate of nothing is a journey that costs its bases and no more.
        services.set_fare_per_km(0, 0.0);
        let flat = per_km(&net, &services);
        let journey = fastest(&flat, at(&net, "Pier"), at(&net, "Tide")).expect("a route");
        assert!((flat.fare(&journey) - flat.tariff(0).base).abs() < 1e-9);
        assert_eq!(flat.money(net.edges[0].id), 0.0);
        // And an edge that does not exist is not a fare.
        assert_eq!(flat.money(crate::EdgeId(9_999)), 0.0);
        assert_eq!(flat.km(crate::EdgeId(9_999)), 0.0);
    }
    #[test]
    fn an_edge_that_does_not_exist_costs_nothing_rather_than_panicking() {
        let net = net();
        let timing = Timing::fresh(&net);
        assert_eq!(timing.edge(crate::EdgeId(9_999)), 0.0);
        assert_eq!(timing.net().lines[0].mode, Mode::Metro);
    }
}
