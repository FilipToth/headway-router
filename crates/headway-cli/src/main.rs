//! Drives the parser without a browser, which is how the parser gets checked.
//!
//!     headway <map.svg> [--lines] [--stations] [--warnings] [--line <name>]
//!                       [--route <from> <to>] [--find <query>] [--paint]
//!                       [--profile <units>:<km>,...] [--centre <x>,<y>]
//!                       [--headway <minutes>] [--walk <seconds>]
//!                       [--dwell <seconds>] [--fare <base>,<per-km>[,add|min]]
//!                       [--off <category>]...
//!                       [--reach <station>] [--within <minutes>]
//!                       [--place <lat>,<lon>[,<bearing>]] [--geojson <out.json>]
//!                       [--basemap <name>]
//!                       [--save <out.headway>]
//!
//! The map may be a Tennessine `.svg` or a saved `.headway` file, which also
//! carries the scale and the service categories it was saved with.

use headway_core::network::{Marker, Shape};
use headway_core::{
    fade, options, parse, polyline_length, reach, tag, trace, world, Anchor, Choice, Config,
    Network, Scale, Services, Spread, StationId, Timing,
};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        eprintln!(
            "usage: headway <map.svg> [--lines] [--stations] [--warnings] [--line <name>] \
             [--route <from> <to>] [--find <query>] [--paint] \
             [--profile <units>:<km>,...] [--centre <x>,<y>] [--headway <minutes>] \
             [--walk <seconds>] [--dwell <seconds>] \
             [--fare <base>,<per-km>[,add|min]] [--off <category>]... \
             [--reach <station>] [--within <minutes>] \
             [--place <lat>,<lon>[,<bearing>]] [--geojson <out.json>] \
             [--basemap <name>] \
             [--save <out.headway>]"
        );
        return ExitCode::from(2);
    }

    let path = &args[0];
    let want = |flag: &str| args.iter().any(|a| a == flag);
    let one_line = args
        .iter()
        .position(|a| a == "--line")
        .and_then(|i| args.get(i + 1))
        .cloned();

    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            return ExitCode::FAILURE;
        }
    };

    // Either a bare map or a saved file carrying one, told apart by what is in
    // it rather than by what it is called.
    let saved = match Config::is_ours(&raw) {
        false => None,
        true => match Config::read(&raw) {
            Ok(config) => Some(config),
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::FAILURE;
            }
        },
    };
    let svg = match &saved {
        Some(config) => config.svg.clone(),
        None => raw,
    };

    let net = match parse(&svg) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("cannot parse {path}: {e}");
            return ExitCode::FAILURE;
        }
    };

    let anchor = placement(saved.as_ref(), &args);

    if let Some(i) = args.iter().position(|a| a == "--geojson") {
        let Some(out) = args.get(i + 1) else {
            eprintln!("--geojson needs somewhere to write");
            return ExitCode::from(2);
        };
        let Some(anchor) = anchor else {
            eprintln!("--geojson needs --place <lat>,<lon>[,<bearing>], or a placed file");
            return ExitCode::from(2);
        };
        let measure = scale(&net, saved.as_ref(), &args);
        return project(&net, &measure, &anchor, out);
    }

    if let Some(i) = args.iter().position(|a| a == "--find") {
        let Some(query) = args.get(i + 1) else {
            eprintln!("--find needs something to look for");
            return ExitCode::from(2);
        };
        println!("{query:?} suggests:");
        for id in net.search(query, 7) {
            println!("    {}", net.label(id));
        }
        return ExitCode::SUCCESS;
    }

    if let Some(i) = args.iter().position(|a| a == "--reach") {
        let Some(from) = args.get(i + 1) else {
            eprintln!("--reach needs a station name");
            return ExitCode::from(2);
        };
        let minutes = args
            .iter()
            .position(|a| a == "--within")
            .and_then(|i| args.get(i + 1))
            .and_then(|raw| raw.parse::<f64>().ok())
            .unwrap_or(30.0);
        let measure = scale(&net, saved.as_ref(), &args);
        let services = seeded(&net, saved.as_ref(), &args);
        let timing = Timing::new(&net, &measure, &services);
        return reach(&timing, from, minutes, want("--paint"));
    }

    if let Some(i) = args.iter().position(|a| a == "--route") {
        let (Some(from), Some(to)) = (args.get(i + 1), args.get(i + 2)) else {
            eprintln!("--route needs two station names");
            return ExitCode::from(2);
        };
        let measure = scale(&net, saved.as_ref(), &args);
        let services = seeded(&net, saved.as_ref(), &args);
        let timing = Timing::new(&net, &measure, &services);
        return route(&timing, &measure, &services, from, to, want("--paint"));
    }

    if let Some(i) = args.iter().position(|a| a == "--save") {
        let Some(out) = args.get(i + 1) else {
            eprintln!("--save needs somewhere to write");
            return ExitCode::from(2);
        };
        let measure = scale(&net, saved.as_ref(), &args);
        let services = seeded(&net, saved.as_ref(), &args);
        let name = match &saved {
            Some(config) => config.name.clone(),
            None => std::path::Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string()),
        };
        let mut look = saved.as_ref().map(Config::look).unwrap_or_default();
        look.anchor = anchor;
        if let Some(want) = args.iter().position(|a| a == "--basemap").and_then(|i| args.get(i + 1))
        {
            match headway_core::BASEMAPS.iter().find(|look| look.id == want.as_str()) {
                Some(found) => look.basemap = found.id.to_string(),
                None => {
                    let known: Vec<&str> = headway_core::BASEMAPS.iter().map(|l| l.id).collect();
                    eprintln!("no basemap called {want:?}; try one of {}", known.join(", "));
                }
            }
        }
        let text = Config::of(&name, &svg, &measure, &look, &services, &net).write();
        if let Err(e) = std::fs::write(out, &text) {
            eprintln!("cannot write {out}: {e}");
            return ExitCode::FAILURE;
        }
        println!("wrote {out}  ({} bytes, {} of them the map)", text.len(), svg.len());
        return ExitCode::SUCCESS;
    }

    summary(&net, path);
    if want("--lines") || one_line.is_some() {
        lines(&net, one_line.as_deref());
    }
    if want("--stations") {
        stations(&net);
    }
    if want("--warnings") || !net.warnings.is_empty() {
        warnings(&net);
    }
    ExitCode::SUCCESS
}

/// The distance model to report in, which the web app's settings panel edits.
///
/// `--profile 20:4,130:78` gives the control points as `units:km` from the
/// centre, and `--centre -3.5,12` moves the centre they are measured from.
/// Without them the map gets the default profile: centred on its stations,
/// worth little per unit in the middle and several times that at the rim.
fn scale(net: &Network, saved: Option<&Config>, args: &[String]) -> Scale {
    let mut base = match saved {
        Some(config) => config.scale.clone(),
        None => Scale::for_network(net),
    };
    if let Some(spec) = args.iter().position(|a| a == "--centre").and_then(|i| args.get(i + 1)) {
        match spec.split_once(',').and_then(|(x, y)| {
            Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?))
        }) {
            Some(at) => base.centre = at,
            None => eprintln!("--centre wants a pair like -3.5,12; ignoring {spec:?}"),
        }
    }
    let Some(spec) = args.iter().position(|a| a == "--profile").and_then(|i| args.get(i + 1))
    else {
        return base;
    };
    let points: Vec<(f64, f64)> = spec
        .split(',')
        .filter_map(|pair| {
            let (r, km) = pair.split_once(':')?;
            Some((r.trim().parse().ok()?, km.trim().parse().ok()?))
        })
        .collect();
    if points.is_empty() {
        eprintln!("--profile wants pairs like 20:4,130:78; ignoring {spec:?}");
        return base;
    }
    Scale::from_points(base.centre, points)
}

/// The map's service categories, with `--headway 12` putting every one of
/// them on a twelve minute service, `--dwell 45` standing every one of them
/// longer at each stop, and `--walk 90` lengthening the change — enough to see
/// what each of the three does to a route without a browser.
///
/// `--fare 2.5,0.3,min` prices every category the same way, which is enough to
/// see what a tariff does to the options without a browser; the third part is
/// the rule, `add` for a surcharge and `min` for a floor.
///
/// `--off tram`, repeatable, is the routing panel's switches: it takes a
/// category out of the routing and leaves everything about it otherwise alone.
fn seeded(net: &Network, saved: Option<&Config>, args: &[String]) -> Services {
    let mut services = match saved {
        Some(config) => {
            let (services, notes) = config.services(net);
            for note in notes {
                eprintln!("note: {note}");
            }
            services
        }
        None => Services::for_network(net),
    };
    let number = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .and_then(|raw| raw.parse::<f64>().ok())
    };
    if let Some(minutes) = number("--headway") {
        for at in 0..services.categories().len() {
            services.set_headway(at, minutes);
        }
    }
    if let Some(seconds) = number("--dwell") {
        for at in 0..services.categories().len() {
            services.set_dwell(at, seconds);
        }
    }
    if let Some(seconds) = number("--walk") {
        services.set_walk(seconds);
    }
    if let Some(spec) = args.iter().position(|a| a == "--fare").and_then(|i| args.get(i + 1)) {
        let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
        let base = parts.first().and_then(|v| v.parse::<f64>().ok());
        let per_km = parts.get(1).and_then(|v| v.parse::<f64>().ok());
        match (base, per_km) {
            (Some(base), Some(per_km)) => {
                let added = parts.get(2).is_some_and(|rule| *rule == "add");
                for at in 0..services.categories().len() {
                    services.set_base_fare(at, base);
                    services.set_fare_per_km(at, per_km);
                    services.set_base_added(at, added);
                }
            }
            _ => eprintln!("--fare wants <base>,<per-km>[,add|min], as in 2.5,0.3,min"),
        }
    }
    // Matched by name the way --line is, since the categories are named after
    // the drawing and nobody should have to count them to switch one off.
    for (i, arg) in args.iter().enumerate() {
        if arg != "--off" {
            continue;
        }
        let Some(want) = args.get(i + 1) else {
            eprintln!("--off needs the name of a category");
            continue;
        };
        let needle = want.to_lowercase();
        let found = (0..services.categories().len())
            .find(|at| services.categories()[*at].name.to_lowercase().contains(&needle));
        match found {
            Some(at) => services.set_allowed(at, false),
            None => eprintln!("no category matching {want:?}; nothing switched off"),
        }
    }
    services
}

/// How often a service runs, said as the route display says it.
fn every(minutes: f64) -> String {
    let seconds = (minutes.max(0.0) * 60.0).round() as u64;
    match seconds {
        60 => "every minute".to_string(),
        0..=119 => format!("every {seconds} seconds"),
        s if s % 60 == 0 => format!("every {} min", s / 60),
        s => format!("every {:.1} min", s as f64 / 60.0),
    }
}

fn summary(net: &Network, path: &str) {
    let vb = net.view_box;
    let routable: Vec<_> = net.routable_lines().collect();
    let track: f64 = net.edges.iter().map(|e| e.length).sum();
    let components = net.components();
    let unreachable = net.unreachable_stations();
    let named = net.stations.iter().filter(|s| s.is_searchable()).count();

    println!("{path}");
    println!(
        "  viewBox        {} {} {} {}",
        vb.min_x, vb.min_y, vb.width, vb.height
    );
    println!(
        "  stations       {}  ({named} named, {} unnamed, {} interchanges)",
        net.stations.len(),
        net.stations.len() - named,
        net.stations.iter().filter(|s| s.marker == Marker::Interchange).count(),
    );
    println!(
        "  lines          {}  ({} routable, {} excluded)",
        net.lines.len(),
        routable.len(),
        net.lines.len() - routable.len(),
    );
    println!("  segments       {}  ({track:.1} grid units of track)", net.edges.len());
    println!(
        "  routable graph {} piece(s), largest {} stations; {} station(s) unreachable",
        components.len(),
        components.first().map(Vec::len).unwrap_or(0),
        unreachable.len(),
    );
    if !unreachable.is_empty() {
        let named_out = unreachable.iter().filter(|id| net.station(**id).is_searchable()).count();
        println!("                 of those unreachable, {named_out} are named");
    }
    let scale = Scale::for_network(net);
    println!(
        "  scale          centre ({}, {}), profile out to {} units",
        scale.centre.0, scale.centre.1, scale.reach(),
    );

    // What the service panel opens with, since it is seeded from the drawing.
    let services = Services::for_network(net);
    let sorted: Vec<String> = services
        .categories()
        .iter()
        .enumerate()
        .map(|(at, c)| {
            format!("{} {} ({:.0} km/h)", c.name, services.lines_in(at).len(), c.top_speed)
        })
        .collect();
    println!("  services       {}", sorted.join(", "));
}

fn lines(net: &Network, only: Option<&str>) {
    println!();
    println!(
        "  {:<26} {:<7} {:<13} {:>5} {:>6} {:>8}  routable",
        "line", "mode", "shape", "stops", "segs", "length"
    );
    for line in &net.lines {
        if only.is_some_and(|want| !line.name.to_lowercase().contains(&want.to_lowercase())) {
            continue;
        }
        println!(
            "  {:<26} {:<7} {:<13} {:>5} {:>6} {:>8.1}  {}",
            truncate(&line.name, 26),
            match line.mode {
                headway_core::Mode::Metro => "metro",
                headway_core::Mode::Tram => "tram",
                headway_core::Mode::CommuterRail => "rail",
            },
            match line.shape {
                Shape::Path => "path",
                Shape::Cycle => "cycle",
                Shape::Branched => "BRANCHED",
                Shape::Disconnected => "DISCONNECTED",
            },
            line.stops.len(),
            line.edges.len(),
            line.length(net),
            if line.routable { "yes" } else { "no" },
        );
    }

    // The stop order itself, when a single line was asked for.
    if let Some(want) = only {
        for line in net.lines.iter().filter(|l| l.name.to_lowercase().contains(&want.to_lowercase())) {
            println!();
            println!("  {} — {} stops in order:", line.name, line.stops.len());
            for (i, stop) in line.stops.iter().enumerate() {
                let s = net.station(*stop);
                let (x, y) = s.cell.centre();
                println!(
                    "    {:>3}. {:<40} {:<12} ({x}, {y}){}",
                    i + 1,
                    truncate(&net.label(*stop), 40),
                    match s.marker {
                        Marker::Interchange => "interchange".to_string(),
                        Marker::Tick { ticks } => format!("{ticks} tick"),
                    },
                    if s.icons.is_empty() { String::new() } else { format!(" {:?}", s.icons) },
                );
            }
        }
    }
}

fn stations(net: &Network) {
    println!();
    let mut ids: Vec<StationId> = net.stations.iter().map(|s| s.id).collect();
    ids.sort_by_key(|id| std::cmp::Reverse(net.station(*id).edges.len()));
    println!("  busiest stations:");
    for id in ids.iter().take(12) {
        let s = net.station(*id);
        let mut names: Vec<&str> = s
            .edges
            .iter()
            .map(|e| net.line(net.edge(*e).line).name.as_str())
            .collect();
        names.sort_unstable();
        names.dedup();
        println!(
            "    {:>2} lines  {:<38} {}",
            names.len(),
            truncate(&net.label(*id), 38),
            names.join(", "),
        );
    }
}

fn warnings(net: &Network) {
    println!();
    if net.warnings.is_empty() {
        println!("  no warnings");
        return;
    }
    println!("  {} warning(s):", net.warnings.len());
    for w in &net.warnings {
        println!("    - {w}");
    }
}

fn truncate(s: &str, width: usize) -> String {
    if s.chars().count() <= width {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(width - 1).collect::<String>())
    }
}

/// Resolves a station the way the web app's search box does, so the two can
/// never drift apart.
fn find(net: &Network, needle: &str) -> Result<StationId, String> {
    if let Some(exact) = net.station_named(needle) {
        return Ok(exact);
    }
    let hits = net.search(needle, 8);
    match hits.len() {
        0 => Err(format!("no station matching {needle:?}")),
        _ => Ok(hits[0]),
    }
}

/// A duration as a timetable prints it.
fn clock(seconds: f64) -> String {
    let whole = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", whole / 60, whole % 60)
}

/// What is within `minutes` of one station, which is the isochrone the map
/// draws banded.
fn reach(timing: &Timing, from: &str, minutes: f64, paint: bool) -> ExitCode {
    let net = timing.net();
    let from = match find(net, from) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let limit = minutes.max(0.0) * 60.0;
    let spread = Spread::from(timing, from);
    let stops = spread.stops(net, limit);
    println!("within {minutes} min of {}", net.label(from));
    println!(
        "  {} of {} stations, out of the {} anything reaches at all",
        stops.len(),
        net.stations.len(),
        spread.reached(),
    );

    // The bands, as the legend in the panel lists them.
    let counts = spread.counts(limit);
    for (n, count) in counts.iter().enumerate() {
        let (low, high) = (
            limit * n as f64 / reach::BANDS as f64,
            limit * (n + 1) as f64 / reach::BANDS as f64,
        );
        println!(
            "    {:>6} to {:<6} {:>4} station(s)",
            clock(low),
            clock(high),
            count,
        );
    }

    // The furthest handful, which is where a limit is worth arguing about.
    println!();
    println!("  last stops inside the limit:");
    for stop in stops.iter().rev().take(8) {
        println!(
            "    {:>7}  band {}  {}",
            clock(stop.seconds),
            stop.band + 1,
            truncate(&net.label(stop.station), 44),
        );
    }

    if paint {
        let fringes = spread.fringe(timing, limit);
        let drawn = reach::layer(&fringes, &stops, spread.start(net));
        println!();
        println!(
            "  {} stretch(es) of track drawn, {} bytes of layer:",
            fringes.len(),
            drawn.len(),
        );
        let whole: f64 = fringes.iter().map(|f| polyline_length(&f.points)).sum();
        println!("  {whole:.1} grid units inside the limit");
        for piece in drawn.split_inclusive("/>").take(12) {
            println!("    {piece}");
        }
    }
    ExitCode::SUCCESS
}

fn route(
    timing: &Timing,
    scale: &Scale,
    services: &Services,
    from: &str,
    to: &str,
    paint: bool,
) -> ExitCode {
    let net = timing.net();
    let (from, to) = match (find(net, from), find(net, to)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    println!("{}  ->  {}", net.label(from), net.label(to));
    let off: Vec<&str> = services
        .categories()
        .iter()
        .enumerate()
        .filter(|(at, _)| !services.allows(*at))
        .map(|(_, c)| c.name.as_str())
        .collect();
    if !off.is_empty() {
        println!("  not routing over {}", off.join(", "));
    }
    match options(timing, from, to) {
        Err(why) => {
            println!("  {why}");
            ExitCode::FAILURE
        }
        Ok(picks) => {
            println!(
                "  measured from ({}, {}) at {:.2} km/unit in the centre, {:.2} at the edge",
                scale.centre.0,
                scale.centre.1,
                scale.km_per_unit(0.0),
                scale.km_per_unit(scale.reach()),
            );
            let stands: Vec<String> = services
                .categories()
                .iter()
                .map(|c| format!("{} s on {}", c.dwell, c.name))
                .collect();
            println!(
                "  stood at each stop along the way: {}; a change is {} across the \
                 platform plus half the headway of whatever is boarded",
                stands.join(", "),
                clock(timing.walk),
            );
            let tariffs: Vec<String> = services
                .categories()
                .iter()
                .map(|c| {
                    let rule = match c.fare.added {
                        true => "+",
                        false => "or",
                    };
                    format!("{}: ${:.2} {rule} ${:.2}/km", c.name, c.fare.base, c.fare.per_km)
                })
                .collect();
            println!("  fares  {}", tariffs.join("   "));
            println!(
                "  {} way{} worth offering:",
                picks.len(),
                if picks.len() == 1 { "" } else { "s" },
            );
            for (n, pick) in picks.iter().enumerate() {
                println!();
                option(timing, scale, services, n + 1, pick);
            }
            let journey = &picks[0].journey;
            // Only the quickest is painted: the browser draws whichever card
            // is picked, and one layer is what there is to check here.
            if paint {
                // Exactly what the web app lays over the map for the option it
                // is showing, which is the quickest until another is picked.
                let sheet = fade(net);
                let drawn = trace(net, journey);
                println!();
                println!("  {} colour(s) fade:", sheet.lines().count());
                print!("{sheet}");
                println!();
                println!("  route layer, {} bytes:", drawn.len());
                // Whole, not truncated: this output exists to be checked
                // against the map's own markup.
                for piece in drawn.split_inclusive("/>") {
                    println!("    {piece}");
                }
                // The debug layer, as the panel's toggle draws it: one
                // distance per stretch of track between two stations.
                let mut hops = Vec::new();
                let mut texts = Vec::new();
                for leg in &journey.legs {
                    for hop in leg.segments(net) {
                        texts.push(format!("{:.1} km", scale.length(&hop)));
                        hops.push(hop);
                    }
                }
                println!();
                println!("  {} section tag(s):", hops.len());
                for piece in tag(&hops, &texts).split_inclusive("</text>") {
                    println!("    {piece}");
                }
            }
            ExitCode::SUCCESS
        }
    }
}

/// One of the journeys on offer, under what makes it worth offering.
fn option(timing: &Timing, scale: &Scale, services: &Services, n: usize, pick: &Choice) {
    let net = timing.net();
    let journey = &pick.journey;
    println!(
        "  [{n}] {:<22}{:>8}  {:>7}  {} stations, {} change(s), {:.1} km",
        pick.merit.label(net),
        clock(journey.seconds),
        format!("${:.2}", timing.fare(journey)),
        journey.stations(),
        journey.transfers(),
        scale.journey_km(net, journey),
    );
    // What the fare is made of, since a base is paid per kind of service
    // rather than per leg and the legs above cannot show it.
    let charged: Vec<String> = timing
        .fares(journey)
        .into_iter()
        .map(|(kind, money)| {
            let name = services.categories().get(kind).map_or("?", |c| c.name.as_str());
            format!("{name} ${money:.2}")
        })
        .collect();
    if charged.len() > 1 {
        println!("      fare: {}", charged.join(" + "));
    }
    for (i, leg) in journey.legs.iter().enumerate() {
        // The stands are part of the leg's own clock, so they are said beside
        // it: on a line that stops every few hundred metres they are most of
        // the difference between two categories over the same track.
        let stands = leg.edges.len().saturating_sub(1);
        println!(
            "      {:<28}{:>3} station{}{:>9.1} km{:>8}  {}{}",
            truncate(&net.line(leg.line).name, 27),
            leg.stations(),
            if leg.stations() == 1 { "" } else { "s" },
            scale.leg_km(net, leg),
            clock(timing.leg(leg)),
            every(services.headway_of(leg.line)),
            match stands {
                0 => String::new(),
                n => format!(", standing {} s at {n} stop(s)", timing.dwell(leg.line)),
            },
        );
        if let Some(next) = journey.legs.get(i + 1) {
            println!(
                "      transfer at {:<24}{} walk + {} wait{:>8}",
                truncate(&net.label(leg.alight()), 23),
                clock(timing.walk),
                clock(timing.wait(next.line)),
                clock(timing.boarding(next.line)),
            );
        }
    }
}

/// Where the map sits on Earth: `--place 51.5074,-0.1278,18` as latitude,
/// longitude and the bearing the drawn map's up points along, falling back to
/// whatever the saved file was placed at.
fn placement(saved: Option<&Config>, args: &[String]) -> Option<Anchor> {
    let spec = args.iter().position(|a| a == "--place").and_then(|i| args.get(i + 1));
    let Some(spec) = spec else {
        return saved.and_then(|config| config.anchor);
    };
    let parts: Vec<f64> = spec.split(',').filter_map(|v| v.trim().parse().ok()).collect();
    let placed = match parts.len() {
        2 => Anchor::new(parts[0], parts[1], 0.0),
        3 => Anchor::new(parts[0], parts[1], parts[2]),
        _ => None,
    };
    if placed.is_none() {
        eprintln!("--place wants <lat>,<lon>[,<bearing>], as in 51.5074,-0.1278,18");
    }
    placed
}

/// The map projected onto Earth, written out as GeoJSON — the same document
/// the geographic view hands the basemap, so what is checked here is what is
/// drawn there.
fn project(net: &Network, scale: &Scale, anchor: &Anchor, out: &str) -> ExitCode {
    let doc = world::geojson(net, scale, anchor);
    if let Err(e) = std::fs::write(out, &doc) {
        eprintln!("cannot write {out}: {e}");
        return ExitCode::FAILURE;
    }
    println!(
        "placed at {:.4}, {:.4}, turned {:.1}° from north",
        anchor.lat(),
        anchor.lon(),
        anchor.bearing(),
    );
    let (across, down) = world::span_km(net, scale);
    println!("  the city is {across:.1} km across and {down:.1} km from top to bottom");
    if let Some((w, s, e, n)) = world::extent(net, scale, anchor) {
        println!("  longitude {w:.4} to {e:.4}, latitude {s:.4} to {n:.4}");
    }
    // A few stations by name, which is what makes a projection checkable
    // against an atlas rather than only against itself.
    let named: Vec<&headway_core::Station> =
        net.stations.iter().filter(|s| s.is_searchable()).collect();
    for station in named.iter().step_by(named.len().max(1) / 4 + 1).take(4) {
        let (lon, lat) = world::place(scale, anchor, station.cell.centre());
        println!("  {:<28} {lat:.5}, {lon:.5}", net.label(station.id));
    }
    println!("wrote {out}  ({} bytes)", doc.len());
    ExitCode::SUCCESS
}
