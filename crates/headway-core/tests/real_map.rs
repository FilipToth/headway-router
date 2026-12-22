//! Checks the parser against a real Tennessine export.
//!
//! The map is gitignored, so this skips when it is not there rather than
//! failing. It asserts invariants rather than counts, so re-exporting the map
//! does not break the suite.

use headway_core::network::Shape;
use headway_core::{
    fade, fastest, options, parse, reach, root_inner_range, trace, world, Anchor, Cell, Config,
    Network, Scale, Services, Spread, Timing,
};

fn real_map() -> Option<Network> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../muvit-amandleng.svg");
    let svg = std::fs::read_to_string(path).ok()?;
    Some(parse(&svg).expect("the real map parses"))
}

macro_rules! map_or_skip {
    () => {
        match real_map() {
            Some(net) => net,
            None => {
                eprintln!("skipping: no map at the workspace root");
                return;
            }
        }
    };
}

#[test]
fn every_station_holds_its_own_cell() {
    let net = map_or_skip!();
    assert_eq!(
        net.by_cell.len(),
        net.stations.len(),
        "a cell index shorter than the station list means two stations were merged onto one cell",
    );
    for s in &net.stations {
        assert_eq!(net.station_at(s.cell), Some(s.id));
    }
}

#[test]
fn every_segment_ends_on_the_stations_it_claims() {
    let net = map_or_skip!();
    assert!(!net.edges.is_empty());
    for e in &net.edges {
        let (first, last) = (e.polyline[0], e.polyline[e.polyline.len() - 1]);
        assert_eq!(net.station(e.a).cell, Cell::snap(first.0, first.1));
        assert_eq!(net.station(e.b).cell, Cell::snap(last.0, last.1));
        assert_ne!(e.a, e.b);
        assert!(e.length > 0.0, "a segment with no length cannot carry a journey");
        assert!(net.station(e.a).edges.contains(&e.id));
        assert!(net.station(e.b).edges.contains(&e.id));
    }
}

#[test]
fn a_stop_order_is_a_real_walk_along_the_line() {
    let net = map_or_skip!();
    let mut checked = 0;
    for line in net.routable_lines() {
        match line.shape {
            Shape::Path => assert_eq!(
                line.stops.len(),
                line.edges.len() + 1,
                "{} is a path, so it has one more stop than segment", line.name,
            ),
            Shape::Cycle => assert_eq!(
                line.stops.len(),
                line.edges.len(),
                "{} is a loop, so stops and segments match", line.name,
            ),
            other => panic!("{} is routable but {other:?}", line.name),
        }

        // every consecutive pair must actually be joined by a segment of this line
        let closing = (line.shape == Shape::Cycle).then(|| (line.stops[line.stops.len() - 1], line.stops[0]));
        let pairs = line.stops.windows(2).map(|w| (w[0], w[1])).chain(closing);
        for (from, to) in pairs {
            assert!(
                line.edges.iter().any(|id| {
                    let e = net.edge(*id);
                    (e.a == from && e.b == to) || (e.a == to && e.b == from)
                }),
                "{}: no segment between {} and {}",
                line.name,
                net.label(from),
                net.label(to),
            );
        }
        checked += 1;
    }
    assert!(checked > 1, "expected several routable lines, checked {checked}");
}

#[test]
fn every_stop_on_a_routable_line_can_be_reached() {
    let net = map_or_skip!();
    for line in net.routable_lines() {
        for stop in &line.stops {
            assert!(
                !net.unreachable_stations().contains(stop),
                "{} is a stop on {} yet counts as unreachable",
                net.label(*stop),
                line.name,
            );
        }
    }
}

#[test]
fn unnamed_stations_still_carry_track() {
    let net = map_or_skip!();
    let unnamed: Vec<_> = net.stations.iter().filter(|s| !s.is_searchable()).collect();
    assert!(!unnamed.is_empty(), "this map has unlabelled stops");
    for s in &unnamed {
        assert!(!s.edges.is_empty(), "an unnamed station is still a real stop on a line");
    }
    assert!(
        net.search_index().values().all(|ids| !ids.is_empty()),
        "the search index only holds named stations",
    );
}

#[test]
fn parsing_is_deterministic() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../muvit-amandleng.svg");
    let Ok(svg) = std::fs::read_to_string(path) else {
        eprintln!("skipping: no map at the workspace root");
        return;
    };
    let (a, b) = (parse(&svg).unwrap(), parse(&svg).unwrap());
    assert_eq!(a.warnings, b.warnings, "warnings must not depend on hash order");
    let names = |n: &Network| n.lines.iter().map(|l| l.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&a), names(&b));
    let order = |n: &Network| {
        n.lines.iter().map(|l| l.stops.iter().map(|s| n.label(*s)).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    assert_eq!(order(&a), order(&b), "stop order must not depend on hash order");
}

#[test]
fn every_drawn_line_can_be_addressed_in_a_stylesheet() {
    let net = map_or_skip!();
    let css = fade(&net);
    for line in net.lines.iter().filter(|l| !l.edges.is_empty()) {
        assert!(
            !line.strokes.is_empty(),
            "{} has {} segments but no stroke to match on",
            line.name,
            line.edges.len(),
        );
        for stroke in &line.strokes {
            assert!(
                css.contains(&format!("[stroke=\"{stroke}\"]")),
                "{} is drawn in {stroke}, which no rule reaches",
                line.name,
            );
        }
    }
}

#[test]
fn the_route_layer_slots_between_the_track_and_the_markers() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../muvit-amandleng.svg");
    let Ok(svg) = std::fs::read_to_string(path) else {
        eprintln!("skipping: no map at the workspace root");
        return;
    };
    let net = parse(&svg).expect("the real map parses");
    let body = root_inner_range(&svg).expect("a root <svg>");
    let at = net.station_layer_at;
    assert!(body.contains(&at), "the split must land inside the body");
    assert!(svg[at..].starts_with("<g"), "it must land on a layer's opening tag");

    // Everything the route is drawn over is behind it; the markers and labels
    // that must stay on top are ahead of it.
    let (under, over) = (&svg[body.start..at], &svg[at..body.end]);
    assert!(under.contains("fill=\"none\""), "track belongs under the route");
    assert!(under.contains("Key to lines"), "so does the key");
    assert!(over.contains("<ellipse"), "interchange circles belong over it");
    assert!(over.contains("<text"), "so do station labels");
    assert!(!over.contains("fill=\"none\""), "no track should be left above it");
}

#[test]
fn a_journey_is_traced_over_the_track_it_rides() {
    let net = map_or_skip!();
    let from = net.station_named("Zamalek").expect("Zamalek is on the map");
    let to = net.station_named("Xiguan").expect("Xiguan is on the map");
    let timing = Timing::fresh(&net);
    let journey = fastest(&timing, from, to).expect("Zamalek reaches Xiguan");
    let svg = trace(&net, &journey);

    assert_eq!(
        svg.matches("<path").count(),
        journey.legs.len() * 3,
        "a halo, a casing and a colour per leg",
    );
    assert_eq!(
        svg.matches("<circle").count(),
        journey.legs.iter().map(|l| l.stops.len()).sum::<usize>(),
        "a dot at every stop",
    );
    for leg in &journey.legs {
        let points = leg.polyline(&net);
        assert!(points.len() > leg.edges.len(), "one joined polyline per leg");

        let stops = leg.stop_points(&net);
        assert_eq!(stops.len(), leg.stops.len(), "a drawn point for every stop");
        assert_eq!(stops[0], points[0], "the first stop starts the polyline");
        assert_eq!(stops[stops.len() - 1], points[points.len() - 1], "the last ends it");

        // Drawn track sits in its corridor slot, offset from the cell centre by
        // multiples of 0.095 — near its station, never exactly on it.
        for (drawn, stop) in stops.iter().zip(&leg.stops) {
            let (cx, cy) = net.station(*stop).cell.centre();
            let off = ((drawn.0 - cx).powi(2) + (drawn.1 - cy).powi(2)).sqrt();
            assert!(
                off < 0.5,
                "{} is drawn {off:.3} units from its own cell",
                net.label(*stop),
            );
        }
    }

    // The fade must reach every line, so the trace is the only colour left.
    let css = fade(&net);
    for line in net.lines.iter().filter(|l| !l.edges.is_empty()) {
        for stroke in &line.strokes {
            assert!(css.contains(stroke.as_str()), "{} stays saturated", line.name);
        }
    }
}

#[test]
fn a_fresh_scale_reaches_every_station_on_the_map() {
    let net = map_or_skip!();
    let scale = Scale::for_network(&net);
    let vb = net.view_box;

    assert!(
        (vb.min_x..vb.min_x + vb.width).contains(&scale.centre.0)
            && (vb.min_y..vb.min_y + vb.height).contains(&scale.centre.1),
        "the default centre {:?} fell outside the map",
        scale.centre,
    );
    for s in &net.stations {
        let (x, y) = s.cell.centre();
        let r = (x - scale.centre.0).hypot(y - scale.centre.1);
        assert!(
            r <= scale.reach() + 1e-9,
            "{} sits {r:.1} units out, past the profile's {:.1} unit reach",
            net.label(s.id),
            scale.reach(),
        );
    }
}

#[test]
fn a_journey_measures_as_its_profile_says_it_should() {
    let net = map_or_skip!();
    let from = net.station_named("Zamalek").expect("Zamalek is on the map");
    let to = net.station_named("Xiguan").expect("Xiguan is on the map");
    let timing = Timing::fresh(&net);
    let journey = fastest(&timing, from, to).expect("Zamalek reaches Xiguan");

    // Measured one for one, the real distance is the drawn distance: the check
    // that nothing has silently crept into the measurement itself.
    let fresh = Scale::for_network(&net);
    let plain = Scale::from_points(fresh.centre, vec![(fresh.reach(), fresh.reach())]);
    let drawn = journey.distance(&net);
    let measured = plain.journey_km(&net, &journey);
    assert!(
        (measured - drawn).abs() < 1e-6,
        "{measured} km measured against {drawn} units of track",
    );
    let legs: f64 = journey.legs.iter().map(|l| plain.leg_km(&net, l)).sum();
    assert!((legs - measured).abs() < 1e-9, "the legs must add up to the journey");

    // A fresh profile is a shape, not a measurement: a map unit is worth far
    // less in the middle than at the rim, and the furthest station still lands
    // at roughly its drawn distance in km.
    let (middle, rim) = (fresh.km_per_unit(0.0), fresh.km_per_unit(fresh.reach()));
    assert!(rim > middle * 3.0, "{rim} km/unit at the rim against {middle} in the middle");
    assert!(
        (fresh.real_radius(fresh.reach()) - fresh.reach()).abs() < fresh.reach() * 0.1,
        "a fresh map should still be about {} km across, not {}",
        fresh.reach(),
        fresh.real_radius(fresh.reach()),
    );

    // A profile that says the drawn centre is stretched has to come out
    // shorter — that is the whole point of the setting.
    let squeezed = Scale::from_points(
        plain.centre,
        vec![(20.0, 4.0), (plain.reach(), plain.reach() * 0.6)],
    );
    let shorter = squeezed.journey_km(&net, &journey);
    assert!(shorter < measured * 0.8, "{shorter} km should undercut {measured} km");
    assert!(shorter > 0.0, "a journey still covers ground");
}

#[test]
fn a_fresh_map_sorts_its_lines_by_how_they_are_drawn() {
    let net = map_or_skip!();
    let services = Services::for_network(&net);
    assert_eq!(services.lines(), net.lines.len());

    // This map draws metro, tram and commuter rail, so there is a category
    // for each, and the commonest is the default nothing had to be dragged to.
    let names: Vec<&str> = services.categories().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Metro", "Commuter rail", "Tram"], "commonest first");

    let mut counted = 0;
    for (at, category) in services.categories().iter().enumerate() {
        let want = match category.name.as_str() {
            "Metro" => headway_core::Mode::Metro,
            "Tram" => headway_core::Mode::Tram,
            _ => headway_core::Mode::CommuterRail,
        };
        for id in services.lines_in(at) {
            assert_eq!(net.line(id).mode, want, "{} is in {}", net.line(id).name, category.name);
            counted += 1;
        }
    }
    assert_eq!(counted, net.lines.len(), "every line is in exactly one category");

    let default = &services.categories()[0];
    assert!(services.lines_in(0).len() * 2 > net.lines.len(), "the default holds most of them");
    assert!(default.run_time(1.0) > 0.0 && default.run_time(1.0) < 600.0);
}

#[test]
fn standing_longer_at_every_stop_lengthens_a_real_journey_by_just_that() {
    // A stand is charged once per stop passed through, nowhere else, and on a
    // real itinerary there are enough of them for an off-by-one to show.
    let net = map_or_skip!();
    let from = net.station_named("Zamalek").expect("Zamalek is on the map");
    let to = net.station_named("Xiguan").expect("Xiguan is on the map");
    let scale = Scale::for_network(&net);
    let mut services = Services::for_network(&net);

    let set = |services: &mut Services, seconds: f64| {
        for at in 0..services.categories().len() {
            services.set_dwell(at, seconds);
        }
    };
    set(&mut services, 0.0);
    let rolling = Timing::new(&net, &scale, &services);
    let through = fastest(&rolling, from, to).expect("a route across the city");
    let stands: usize = through.legs.iter().map(|leg| leg.edges.len() - 1).sum();
    assert!(stands > 5, "only {stands} stops along the way to time");

    set(&mut services, 45.0);
    let standing = Timing::new(&net, &scale, &services);
    let want = 45.0 * stands as f64;
    assert!(
        (standing.journey(&through) - rolling.journey(&through) - want).abs() < 1e-6,
        "the same itinerary went from {} s to {} s, which is not {want} s more",
        rolling.journey(&through),
        standing.journey(&through),
    );

    // And the search, free to go another way round now that the stops cost
    // something, never comes back with worse than that itinerary — and still
    // reports exactly what it searched on.
    let picked = fastest(&standing, from, to).expect("a route");
    assert!(picked.seconds <= standing.journey(&through) + 1e-9);
    assert!((picked.seconds - standing.journey(&picked)).abs() < 1e-9);
    assert!(picked.seconds > through.seconds, "standing cannot be free");
}

#[test]
fn a_real_map_and_its_settings_survive_a_saved_file() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../muvit-amandleng.svg");
    let Ok(svg) = std::fs::read_to_string(path) else {
        eprintln!("skipping: no map at the workspace root");
        return;
    };
    let net = parse(&svg).expect("the real map parses");

    // Settings nothing like the defaults, so a round trip that fell back to
    // them could not pass.
    let scale = Scale::from_points((-8.0, -14.0), vec![(20.0, 6.0), (120.0, 70.0)]);
    let mut services = Services::for_network(&net);
    for at in 0..services.categories().len() {
        services.set_headway(at, 3.0);
        // A different stand in each, so one carried onto the wrong category
        // could not pass either.
        services.set_dwell(at, 15.0 + 10.0 * at as f64);
        // And a different tariff in each, including the rule it is priced by.
        services.set_base_fare(at, 1.5 + at as f64);
        services.set_fare_per_km(at, 0.1 + 0.05 * at as f64);
        services.set_base_added(at, at % 2 == 0);
    }
    services.rename(0, "Underground");
    services.set_allowed(services.categories().len() - 1, false);
    services.set_walk(90.0);
    let busy = net.lines[2].id;
    services.set_own_headway(busy, Some(1.5));

    // Placed on Earth, turned, and drawn over a basemap that is not the
    // default, so the whole geographic view comes back too.
    let anchor = headway_core::Anchor::new(-26.2041, 28.0473, 19.5);
    let look = headway_core::config::Look {
        axis: Some(150.0),
        anchor,
        basemap: "dark".to_string(),
        tiles: String::new(),
    };
    let written =
        Config::of("muvit-amandleng.svg", &svg, &scale, &look, &services, &net)
            .write();
    let read = Config::read(&written).expect("our own file reads");
    assert_eq!(read.svg, svg, "half a megabyte of map, byte for byte");
    assert_eq!(read.scale, scale);
    assert_eq!(read.axis, Some(150.0));
    assert_eq!(read.name, "muvit-amandleng.svg");
    assert_eq!(read.anchor, anchor, "and where on Earth it was put");

    // The map in the file parses to the same map — parsing is deterministic,
    // which is what lets a category hold its lines by index at all.
    let again = parse(&read.svg).expect("the saved map parses");
    assert_eq!(again.lines.len(), net.lines.len());
    assert_eq!(again.stations.len(), net.stations.len());
    let (back, notes) = read.services(&again);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(back, services, "every category, every line, the switches and the walk");

    // And a journey planned from the file is the journey planned before it.
    let from = net.station_named("Zamalek").expect("Zamalek is on the map");
    let to = net.station_named("Xiguan").expect("Xiguan is on the map");
    let before = fastest(&Timing::new(&net, &scale, &services), from, to).expect("a route");
    let after = fastest(&Timing::new(&again, &read.scale, &back), from, to).expect("a route");
    assert!((before.seconds - after.seconds).abs() < 1e-9, "{} vs {}", before.seconds, after.seconds);
    assert_eq!(before.legs, after.legs);

    // Saving what was loaded gives the same file back, so no save drifts.
    let twice = Config::of(&read.name, &read.svg, &read.scale, &read.look(), &back, &again).write();
    assert_eq!(written, twice);
}

#[test]
fn an_isochrone_over_a_real_map_agrees_with_the_itineraries_inside_it() {
    let net = map_or_skip!();
    let scale = Scale::for_network(&net);
    let services = Services::for_network(&net);
    let timing = Timing::new(&net, &scale, &services);
    let from = net.station_named("Science Centre").expect("Science Centre is on the map");

    let spread = Spread::from(&timing, from);
    assert_eq!(spread.seconds(from), Some(0.0));
    // A central station on a map this size reaches most of it eventually.
    assert!(spread.reached() * 2 > net.stations.len(), "only {} reached", spread.reached());

    // Every station inside the ring is a station the planner would get to in
    // that time. One cost model, asked two different ways.
    let limit = 45.0 * 60.0;
    let stops = spread.stops(&net, limit);
    assert!(stops.len() > 1);
    for stop in stops.iter().step_by(7) {
        if stop.station == from {
            continue;
        }
        let journey = fastest(&timing, from, stop.station).expect("inside, so routable");
        assert!(
            (stop.seconds - journey.seconds).abs() < 1e-6,
            "{}: isochrone {} s, itinerary {} s",
            net.label(stop.station),
            stop.seconds,
            journey.seconds,
        );
        assert_eq!(stop.band, reach::band(stop.seconds, limit));
    }

    // A tighter limit is a subset of a looser one, station for station.
    let near: Vec<_> = spread.stops(&net, limit / 3.0).iter().map(|s| s.station).collect();
    assert!(near.len() < stops.len());
    for station in &near {
        assert!(stops.iter().any(|s| s.station == *station), "a ring that is not nested");
    }

    // And the drawn frontier stays inside the track it is cut from.
    let fringes = spread.fringe(&timing, limit);
    assert!(!fringes.is_empty());
    let drawn: f64 = fringes.iter().map(|f| headway_core::polyline_length(&f.points)).sum();
    let all: f64 = net.edges.iter().map(|e| e.length).sum();
    assert!(drawn > 0.0 && drawn < all, "{drawn:.1} units drawn of {all:.1}");
    let layer = reach::layer(&fringes, &stops, spread.start(&net));
    assert!(!layer.contains("NaN"));
    assert_eq!(layer.matches("<path").count(), fringes.len() * 2, "a casing under each band");
    assert_eq!(layer.matches("<circle").count(), stops.len() + 1, "a dot each, and the ring");
}

#[test]
fn a_real_journey_is_offered_more_than_one_way_to_make_it() {
    let net = map_or_skip!();
    let scale = Scale::for_network(&net);
    let mut services = Services::for_network(&net);
    // Three minutes on everything, which is what makes a change cheap enough
    // for the second and third ways round to be worth anybody's attention.
    for at in 0..services.categories().len() {
        services.set_headway(at, 3.0);
    }
    let timing = Timing::new(&net, &scale, &services);

    let from = net.station_named("Zamalek").expect("Zamalek is on the map");
    let to = net.station_named("Bergerula").expect("Bergerula is on the map");
    let picks = options(&timing, from, to).expect("Zamalek reaches Bergerula");

    // A city this size has more than one way across it.
    assert!(picks.len() > 1, "only {} way offered", picks.len());
    assert!(picks.len() <= headway_core::route::OPTIONS);
    assert_eq!(picks[0].merit, headway_core::Merit::Fastest);
    assert_eq!(
        picks[0].journey,
        fastest(&timing, from, to).expect("a route"),
        "the head of the list is the single answer",
    );

    let mut labels = Vec::new();
    for pick in &picks {
        // Every card has to be costed by the model that chose it, or the panel
        // shows a time for a route that was picked by a different number.
        assert!(
            (pick.journey.seconds - timing.journey(&pick.journey)).abs() < 1e-6,
            "{}: searched {} s, reported {} s",
            pick.merit.label(&net),
            pick.journey.seconds,
            timing.journey(&pick.journey),
        );
        // Nothing on the list is a way nobody would go.
        assert!(
            pick.journey.seconds
                <= picks[0].journey.seconds * headway_core::route::SPREAD + 1e-6,
            "{} takes {} s against the quickest {} s",
            pick.merit.label(&net),
            pick.journey.seconds,
            picks[0].journey.seconds,
        );
        labels.push(pick.merit.label(&net));
    }

    // Quickest first, no repeats, and each card says something different.
    for pair in picks.windows(2) {
        assert!(pair[0].journey.seconds <= pair[1].journey.seconds, "in time order");
        assert_ne!(pair[0].journey.legs, pair[1].journey.legs, "the same journey twice");
    }
    labels.sort();
    let distinct = labels.len();
    labels.dedup();
    assert_eq!(labels.len(), distinct, "two cards with one label: {labels:?}");
}

#[test]
fn switching_a_whole_kind_of_service_off_reroutes_a_real_journey() {
    let net = map_or_skip!();
    let scale = Scale::for_network(&net);
    let services = Services::for_network(&net);
    let from = net.station_named("Zamalek").expect("Zamalek is on the map");
    let to = net.station_named("Xiguan").expect("Xiguan is on the map");

    let open = Timing::new(&net, &scale, &services);
    let before = fastest(&open, from, to).expect("Zamalek reaches Xiguan");

    // Whichever category that journey leans on, take it away and ask again.
    // Named nowhere here on purpose: the map is re-exported from time to time
    // and this has to keep asking the same question when it is.
    let leant_on = services.category_of(before.legs[0].line);
    let mut without = services.clone();
    without.set_allowed(leant_on, false);
    let shut = Timing::new(&net, &scale, &without);

    assert!(!shut.rides(before.legs[0].line), "the first leg is off the table");
    match fastest(&shut, from, to) {
        // Unreachable is a fair answer — a map can be held together by one
        // kind of service — but if there is a way round, it has to obey.
        Err(why) => assert_eq!(why, headway_core::RouteError::Unreachable, "{why}"),
        Ok(after) => {
            for leg in &after.legs {
                assert_ne!(
                    without.category_of(leg.line),
                    leant_on,
                    "{} is in the category that was switched off",
                    net.line(leg.line).name,
                );
            }
            assert!(
                after.seconds >= before.seconds - 1e-6,
                "taking an option away cannot make the journey quicker: {} s then {} s",
                before.seconds,
                after.seconds,
            );
            // And the new journey is still costed by the model that chose it.
            assert!((after.seconds - shut.journey(&after)).abs() < 1e-6);
        }
    }

    // With every category off the planner says so rather than blaming the map.
    let mut nothing = services.clone();
    for at in 0..nothing.categories().len() {
        nothing.set_allowed(at, false);
    }
    let closed = Timing::new(&net, &scale, &nothing);
    assert_eq!(
        fastest(&closed, from, to),
        Err(headway_core::RouteError::NothingAllowed),
    );
}

#[test]
fn a_real_journey_is_timed_by_the_model_it_was_planned_with() {
    let net = map_or_skip!();
    let timing = Timing::fresh(&net);
    let from = net.station_named("Zamalek").expect("Zamalek is on the map");
    let to = net.station_named("Xiguan").expect("Xiguan is on the map");
    let journey = fastest(&timing, from, to).expect("Zamalek reaches Xiguan");

    // The number searched on and the number shown have to be the same one, or
    // the app recommends a route by one model and describes it with another.
    assert!(
        (journey.seconds - timing.journey(&journey)).abs() < 1e-6,
        "searched {} s, reported {} s",
        journey.seconds,
        timing.journey(&journey),
    );
    let legs: f64 = journey.legs.iter().map(|leg| timing.leg(leg)).sum();
    let changes: f64 = journey.legs.iter().skip(1).map(|leg| timing.boarding(leg.line)).sum();
    assert!((journey.seconds - legs - changes).abs() < 1e-6, "the parts add up to the whole");

    // And the whole is a believable way to spend the distance.
    let km = Scale::for_network(&net).journey_km(&net, &journey);
    let kmh = km / (journey.seconds / 3600.0);
    assert!(
        (15.0..90.0).contains(&kmh),
        "{kmh:.0} km/h door to door over {km:.1} km in {:.0} s",
        journey.seconds,
    );
}

#[test]
fn a_real_frontier_never_runs_past_the_limit_it_is_drawn_for() {
    // The isochrone's own bug, pinned on a real map: measuring the frontier
    // from when a passenger *arrives* at a junction rather than from when a
    // train can leave it hands every other line through that junction a free
    // change, and draws banded track right up to stations the limit does not
    // include. At a quarter of an hour this reached eighteen of them.
    let net = map_or_skip!();
    let scale = Scale::for_network(&net);
    let services = Services::for_network(&net);
    let timing = Timing::new(&net, &scale, &services);
    let from = net.station_named("Forward Commission").expect("Forward Commission is on the map");
    let spread = Spread::from(&timing, from);

    for minutes in [15.0, 30.0, 45.0] {
        let limit = minutes * 60.0;
        let drawn = spread.fringe(&timing, limit);
        let inside: Vec<_> = spread.stops(&net, limit).iter().map(|s| s.station).collect();
        assert!(!drawn.is_empty() && inside.len() > 1, "nothing drawn at {minutes} min");

        for edge in &net.edges {
            let mut backwards = edge.polyline.clone();
            backwards.reverse();
            let whole = drawn
                .iter()
                .any(|piece| piece.points == edge.polyline || piece.points == backwards);
            if !whole {
                continue;
            }
            // A segment drawn end to end says both its stations are inside the
            // limit, so they had better be.
            for end in [edge.a, edge.b] {
                assert!(
                    inside.contains(&end),
                    "{minutes} min: track drawn to {}, which takes {:?} s",
                    net.label(end),
                    spread.seconds(end),
                );
            }
        }

        // And every stub starts from a point in time the limit covers.
        for piece in &drawn {
            assert!(piece.seconds <= limit + 1e-9, "a piece drawn from {} s", piece.seconds);
        }
    }
}

/// Great-circle kilometres between two `(lon, lat)` positions.
fn apart((lon_a, lat_a): (f64, f64), (lon_b, lat_b): (f64, f64)) -> f64 {
    let r = 6371.0088_f64;
    let (p1, p2) = (lat_a.to_radians(), lat_b.to_radians());
    let (dp, dl) = (p2 - p1, (lon_b - lon_a).to_radians());
    let h = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * r * h.sqrt().asin()
}

#[test]
fn a_real_map_lands_on_earth_the_size_its_own_profile_says_it_is() {
    let net = map_or_skip!();
    let scale = Scale::for_network(&net);
    let anchor = Anchor::new(-26.2041, 28.0473, 19.5).expect("a place");

    // The centre is the one point that does not move.
    let (lon, lat) = world::place(&scale, &anchor, scale.centre);
    assert_eq!((lon, lat), (anchor.lon(), anchor.lat()));

    // 452 stations, all of them somewhere, in a box the size of a city rather
    // than the size of a continent.
    let (w, s, e, n) = world::extent(&net, &scale, &anchor).expect("a map with stations");
    assert!(w < anchor.lon() && anchor.lon() < e, "the centre is inside: {w} {e}");
    assert!(s < anchor.lat() && anchor.lat() < n, "the centre is inside: {s} {n}");
    let (across, down) = world::span_km(&net, &scale);
    assert!(
        (10.0..400.0).contains(&across) && (10.0..400.0).contains(&down),
        "a default profile should give a city, not a country: {across} x {down} km",
    );
    // The box agrees with those kilometres: a degree of latitude is 111 km.
    // Checked north-up, because a turned city fills a larger box of latitude
    // and longitude than its own width and height, exactly as a tilted
    // rectangle does.
    let upright = Anchor::at(anchor.lat(), anchor.lon()).expect("a place");
    let (uw, us, ue, un) = world::extent(&net, &scale, &upright).expect("stations");
    assert!(
        ((un - us) * 111.19 - down).abs() / down < 0.01,
        "{} km of latitude against {down} km of city",
        (un - us) * 111.19,
    );
    let belt = anchor.lat().to_radians().cos();
    assert!(
        ((ue - uw) * 111.19 * belt - across).abs() / across < 0.01,
        "{} km of longitude against {across} km of city",
        (ue - uw) * 111.19 * belt,
    );

    // Every gap on the globe is the gap the warp gave it. This is the claim
    // that makes it a projection of this map and not a picture of it, and on
    // 452 stations there is nowhere for a dropped cosine to hide.
    let named: Vec<&headway_core::Station> =
        net.stations.iter().filter(|st| st.is_searchable()).collect();
    let mut checked = 0;
    for pair in named.chunks(2).filter(|c| c.len() == 2) {
        let (from, to) = (pair[0].cell.centre(), pair[1].cell.centre());
        let (wa, wb) = (scale.warp(from), scale.warp(to));
        let want = (wb.0 - wa.0).hypot(wb.1 - wa.1);
        if want < 1e-6 {
            continue;
        }
        let globe = apart(
            world::place(&scale, &anchor, from),
            world::place(&scale, &anchor, to),
        );
        assert!(
            (globe - want).abs() / want < 0.005,
            "{} to {}: {globe} km placed against {want} km warped",
            net.label(pair[0].id),
            net.label(pair[1].id),
        );
        checked += 1;
    }
    assert!(checked > 100, "only {checked} pairs checked");

    // Turning the city is rigid: a bearing moves every station and changes no
    // distance between any two of them.
    let turned = Anchor::new(anchor.lat(), anchor.lon(), 160.0).expect("a place");
    let ends = [named[0], named[named.len() / 3], named[named.len() - 1]];
    for pair in [(ends[0], ends[1]), (ends[1], ends[2]), (ends[0], ends[2])] {
        let (a, b) = (pair.0.cell.centre(), pair.1.cell.centre());
        let before = apart(world::place(&scale, &anchor, a), world::place(&scale, &anchor, b));
        let after = apart(world::place(&scale, &turned, a), world::place(&scale, &turned, b));
        assert!((before - after).abs() < 0.01, "{before} km became {after} km");
    }
    for station in &ends {
        let at = station.cell.centre();
        assert_ne!(
            world::place(&scale, &anchor, at),
            world::place(&scale, &turned, at),
            "{} did not move at all", net.label(station.id),
        );
    }
}

#[test]
fn the_projected_real_map_is_a_document_a_basemap_could_draw() {
    let net = map_or_skip!();
    let scale = Scale::for_network(&net);
    let anchor = Anchor::new(35.6762, 139.6503, 0.0).expect("a place");
    let doc = world::geojson(&net, &scale, &anchor);

    // One feature per segment of routable track and one per station.
    assert_eq!(doc.matches("\"kind\":\"stop\"").count(), net.stations.len());
    let tracks = doc.matches("\"kind\":\"track\"").count();
    assert!(tracks > 0 && tracks <= net.edges.len(), "{tracks} of {}", net.edges.len());
    assert!(doc.starts_with('{') && doc.ends_with("]}"));
    assert_eq!(doc.matches('[').count(), doc.matches(']').count(), "brackets balance");
    assert_eq!(doc.matches('{').count(), doc.matches('}').count(), "braces balance");
    // Half a megabyte of map comes out as a few hundred kilobytes of degrees:
    // worth knowing, because this crosses into the browser on every change.
    assert!(doc.len() > 50_000, "{} bytes is too little for 452 stations", doc.len());
    assert!(doc.len() < 4_000_000, "{} bytes is too much to hand a basemap", doc.len());
    // Every line's own colour travels with its track, and no station name
    // broke out of its string.
    for line in net.lines.iter().take(5) {
        assert!(doc.contains(&format!("\"colour\":\"{}\"", line.colour)), "{}", line.name);
    }
}

#[test]
fn every_section_of_a_real_map_can_be_labelled_without_planning_a_journey() {
    // What the scale panel's checkbox draws. It is built from the map and the
    // profile alone, which is the point: it used to be cut out of a planned
    // route, so ticking the box with nothing planned drew nothing at all.
    let net = map_or_skip!();
    let scale = Scale::for_network(&net);

    let mut hops = Vec::with_capacity(net.edges.len());
    let mut texts = Vec::with_capacity(net.edges.len());
    for edge in &net.edges {
        texts.push(format!("{:.1} km", scale.length(&edge.polyline)));
        hops.push(edge.polyline.clone());
    }
    let layer = headway_core::tag(&hops, &texts);

    assert_eq!(layer.matches("<text").count(), net.edges.len(), "one label per section");
    assert!(net.edges.len() > 400, "only {} sections on the real map", net.edges.len());
    assert!(!layer.contains("NaN") && !layer.contains("inf"), "a label went nowhere");
    // Big, but the same order as the isochrone layer this map already draws.
    assert!(layer.len() < 1_000_000, "{} bytes of labels", layer.len());

    // A longer section reads as further than a shorter one, which is the whole
    // reason for reading distances off the map.
    let mut by_length: Vec<(f64, usize)> =
        net.edges.iter().map(|e| (scale.length(&e.polyline), e.id.0)).collect();
    by_length.sort_by(|a, b| a.0.partial_cmp(&b.0).expect("no NaN lengths"));
    let (shortest, longest) = (by_length[0], by_length[by_length.len() - 1]);
    assert!(shortest.0 > 0.0 && longest.0 > shortest.0 * 2.0, "{shortest:?} {longest:?}");
}

#[test]
fn a_dear_kind_of_service_is_what_a_real_cheapest_route_goes_round() {
    // The whole point of per-category fares, on a real map: give the commuter
    // rail a minimum fare nobody would pay for a short hop and the cheapest
    // way across the city stops using it.
    let net = map_or_skip!();
    let scale = Scale::for_network(&net);
    let mut services = Services::for_network(&net);
    let rail = (0..services.categories().len())
        .find(|at| services.categories()[*at].name.contains("ommuter"))
        .expect("the real map draws a commuter railway");

    let plain = Timing::new(&net, &scale, &services);
    let (from, to) = (
        net.station_named("Forward Commission").expect("on the map"),
        net.station_named("Southpark").expect("on the map"),
    );
    let quick = fastest(&plain, from, to).expect("a route");
    assert!(
        quick.legs.iter().any(|leg| plain.kind(leg.line) == rail),
        "this pair is chosen because the quickest way rides the railway",
    );

    services.set_base_fare(rail, 25.0);
    let dear = Timing::new(&net, &scale, &services);
    // What the railway costs has not changed what it does: the quickest way is
    // still the quickest, and now the dearest.
    let still = fastest(&dear, from, to).expect("a route");
    assert_eq!(still.legs, quick.legs, "a fare is not a speed");
    let thrifty = headway_core::cheapest(&dear, from, to).expect("a route");
    assert!(
        !thrifty.legs.iter().any(|leg| dear.kind(leg.line) == rail),
        "the cheapest way should have left the railway alone",
    );
    assert!(
        dear.fare(&thrifty) < dear.fare(&still) / 2.0,
        "{} against {}",
        dear.fare(&thrifty),
        dear.fare(&still),
    );

    // And it is offered, under the reason it is there.
    let picks = options(&dear, from, to).expect("options");
    assert!(
        picks.iter().any(|pick| pick.merit == headway_core::Merit::Cheapest),
        "offered: {:?}",
        picks.iter().map(|p| p.merit.label(&net)).collect::<Vec<_>>(),
    );
    // Every option is priced by the model that chose it, and the cheapest of
    // them is the cheapest on offer.
    let best = picks
        .iter()
        .map(|pick| dear.fare(&pick.journey))
        .fold(f64::INFINITY, f64::min);
    assert!((dear.fare(&thrifty) - best).abs() < 1e-9);
}

#[test]
fn a_real_fare_is_charged_once_per_kind_of_service_however_far_you_go() {
    let net = map_or_skip!();
    let scale = Scale::for_network(&net);
    let services = Services::for_network(&net);
    let timing = Timing::new(&net, &scale, &services);

    let mut checked = 0;
    let named: Vec<_> = net.stations.iter().filter(|s| s.is_searchable()).collect();
    for pair in named.chunks(2).filter(|c| c.len() == 2) {
        let Ok(journey) = fastest(&timing, pair[0].id, pair[1].id) else {
            continue;
        };
        let charged = timing.fares(&journey);
        // One charge per kind of service ridden, never one per leg.
        let kinds: std::collections::BTreeSet<usize> =
            journey.legs.iter().map(|leg| timing.kind(leg.line)).collect();
        assert_eq!(charged.len(), kinds.len(), "{:?} for {:?}", charged, kinds);
        // And each charge is that category's own rule over that category's own
        // distance, which is what no row of an itinerary could show.
        for (kind, money) in &charged {
            let km: f64 = journey
                .legs
                .iter()
                .filter(|leg| timing.kind(leg.line) == *kind)
                .flat_map(|leg| &leg.edges)
                .map(|id| timing.km(*id))
                .sum();
            assert!((money - timing.tariff(*kind).fare(km)).abs() < 1e-9);
        }
        let total: f64 = charged.iter().map(|(_, money)| money).sum();
        assert!((timing.fare(&journey) - total).abs() < 1e-9);
        assert!(total > 0.0, "every journey on this map costs something");
        checked += 1;
    }
    assert!(checked > 100, "only {checked} journeys priced");
}

#[test]
fn two_stops_on_a_dear_real_railway_are_offered_a_cheaper_way_round() {
    // The case a plain multiple got wrong, on the map it was found on: Science
    // Centre to Abeokuta is one two-minute hop on Commuter A, and the metro
    // way round takes nearly nine. No multiple of two minutes reaches nine, so
    // a twenty-five pound fare used to be the only thing offered.
    let net = map_or_skip!();
    let scale = Scale::for_network(&net);
    let mut services = Services::for_network(&net);
    let rail = (0..services.categories().len())
        .find(|at| services.categories()[*at].name.contains("ommuter"))
        .expect("the real map draws a commuter railway");
    services.set_base_fare(rail, 25.0);
    let timing = Timing::new(&net, &scale, &services);

    let from = net.station_named("Science Centre").expect("on the map");
    let to = net.station_named("Abeokuta").expect("on the map");
    let quick = fastest(&timing, from, to).expect("a route");
    assert_eq!(quick.transfers(), 0, "one ride, no changes");
    assert!(quick.legs.iter().all(|leg| timing.kind(leg.line) == rail), "and it is the railway");

    let picks = options(&timing, from, to).expect("options");
    let thrifty = picks
        .iter()
        .find(|pick| pick.merit == headway_core::Merit::Cheapest)
        .expect("a cheaper way should be offered");
    assert!(
        timing.fare(&thrifty.journey) < timing.fare(&quick) / 5.0,
        "{} against {}",
        timing.fare(&thrifty.journey),
        timing.fare(&quick),
    );
    // Slower, and past any multiple of a two minute ride, which is the whole
    // reason this has to be judged on the clock and not on a ratio.
    assert!(thrifty.journey.seconds > quick.seconds);
    assert!(
        thrifty.journey.seconds > quick.seconds * headway_core::route::THRIFT,
        "{} s against {} s",
        thrifty.journey.seconds,
        quick.seconds,
    );
}
