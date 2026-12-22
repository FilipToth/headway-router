// The basemap for the geographic view.
//
// Everything about *where* the city goes is decided in Rust: the projection
// runs there, and what arrives here is finished GeoJSON in degrees. This file
// is only the part that has to be JavaScript — MapLibre GL, which draws the
// basemap and our lines over it on the GPU and handles the camera.
//
// Called from wasm through `window.headwayWorld`. Two rules hold everywhere
// below, and both exist because the alternative is a blank screen:
//
//   * Nothing throws. An exception here would cross back into wasm and take
//     the whole app down, so every entry point is safe to call at any time,
//     including before there is a map.
//   * The map is built when its box has a size, not when Rust first asks.
//     The view starts hidden, a hidden element measures 0x0, and MapLibre
//     sizes its canvas once from whatever it is given and then never looks
//     again. So a `ResizeObserver` owns the timing: it builds the map the
//     moment the box is real and resizes it whenever that changes. Anything
//     that arrives before then waits in `pending` and is applied on arrival.
(function () {
  'use strict';

  var SOURCE = 'headway-network';

  var BASE = 'basemap';

  // Which basemap, how far its own colour is pulled out from under the lines,
  // and what ink the lines are drawn in over it. Decided in Rust, in one
  // table; this side only draws what it is handed. Set before the map is built
  // and swapped live afterwards.
  var look = {
    tiles: '',
    credit: '',
    maxZoom: 19,
    saturation: 0,
    brightnessMin: 0,
    brightnessMax: 1,
    contrast: 0,
    opacity: 1,
    casing: '#ffffff',
    stopFill: '#ffffff',
    stopRing: '#1b1b1f',
    backdrop: '#f4f4f7',
    dark: false,
  };

  function tiles() {
    return {
      type: 'raster',
      tiles: [look.tiles],
      tileSize: 256,
      maxzoom: look.maxZoom,
      // The source's own credit, so MapLibre draws it itself and no amount of
      // restyling can lose it.
      attribution: look.credit,
    };
  }

  function toning() {
    return {
      'raster-saturation': look.saturation,
      'raster-brightness-min': look.brightnessMin,
      'raster-brightness-max': look.brightnessMax,
      'raster-contrast': look.contrast,
      'raster-opacity': look.opacity,
    };
  }

  function style() {
    var sources = {};
    var layers = [];
    if (look.tiles) {
      sources[BASE] = tiles();
      layers.push({ id: BASE, type: 'raster', source: BASE, paint: toning() });
    }
    return { version: 8, sources: sources, layers: layers };
  }

  // Swaps the basemap under the lines and repaints the lines to suit it.
  //
  // The raster layer is removed and re-added rather than edited, because that
  // is the one way that also replaces the credit in the corner; `beforeId`
  // keeps it underneath the network. Then the overlay's own ink: the casing
  // exists to lift a coloured line off what is behind it, so on a dark basemap
  // it has to be dark. Getting that wrong is what makes a theme look worse
  // than no theme at all.
  function dress() {
    // The backdrop is plain CSS and can be set whenever.
    if (into) into.style.background = look.backdrop;
    if (!map) return;
    // Too early to touch the style: MapLibre would refuse, so this waits for
    // the load it is already going to get.
    if (!ready()) {
      pending.dress = true;
      return;
    }
    pending.dress = false;
    // A new basemap gets a clean slate: whatever the last one could not fetch
    // is not this one's fault.
    refused = 0;
    unsay();
    guard('swapping the basemap', function () {
      if (map.getLayer(BASE)) map.removeLayer(BASE);
      if (map.getSource(BASE)) map.removeSource(BASE);
      if (look.tiles) {
        map.addSource(BASE, tiles());
        var under = map.getLayer('headway-casing') ? 'headway-casing' : undefined;
        map.addLayer({ id: BASE, type: 'raster', source: BASE, paint: toning() }, under);
      }
    });
    if (!painted) return;
    guard('repainting the network', function () {
      map.setPaintProperty('headway-casing', 'line-color', look.casing);
      map.setPaintProperty('headway-casing', 'line-opacity', look.dark ? 0.9 : 0.8);
      map.setPaintProperty('headway-stop', 'circle-color', look.stopFill);
      map.setPaintProperty('headway-stop', 'circle-stroke-color', look.stopRing);
    });
  }

  var map = null;
  var into = null;
  var handle = null;
  var painted = false;
  // Whether the initial style has parsed, which is the only thing that decides
  // whether MapLibre will accept a new source or layer.
  //
  // Tracked here rather than asked of `map.isStyleLoaded()`, which answers a
  // different question than its name suggests: it is false whenever a tile is
  // in flight, and false again the moment a source is updated. Gating style
  // changes on it looked right and meant that every handover of the network
  // after the first was filed away and never applied, and that no basemap
  // could be swapped once the first one had finished loading.
  var styled = false;
  var watcher = null;
  var onPlace = null;
  var said = null;
  var ticker = null;
  var refused = 0;
  // What arrived before there was a map to put it on.
  var pending = { data: null, centre: null, frame: null, start: null, dress: false };

  // Nothing in this file may throw into wasm: an exception crossing back takes
  // the whole app down with it, and the symptom is never where the cause is.
  // Learned the hard way — MapLibre refuses `addSource` and `addLayer` until
  // its style has loaded, and a theme pushed one frame too early threw from
  // here, aborting the very call that drew the network.
  function guard(what, body) {
    try {
      body();
    } catch (e) {
      console.warn('[headway] ' + what + ':', e);
    }
  }

  // Whether MapLibre will accept changes to the style yet.
  function ready() {
    return !!map && styled;
  }

  function nothing() {
    return { type: 'FeatureCollection', features: [] };
  }

  function sized(el) {
    return !!el && el.clientWidth > 0 && el.clientHeight > 0;
  }

  // MapLibre draws on the GPU, and a browser with WebGL switched off or
  // unavailable gives it nowhere to draw. Worth saying so in the panel rather
  // than leaving an empty grey box and no explanation for it.
  function gpu() {
    try {
      var probe = document.createElement('canvas');
      return !!(probe.getContext('webgl2') || probe.getContext('webgl'));
    } catch (e) {
      return false;
    }
  }

  // Wider as you zoom in, so the network reads as track at city scale and as a
  // diagram when you pull back to see the whole city.
  function thickness(scale) {
    return [
      'interpolate', ['linear'], ['zoom'],
      8, 1.0 * scale,
      11, 2.2 * scale,
      14, 4.5 * scale,
      17, 9.0 * scale,
    ];
  }

  // Why there is no map, said in the order that stops being interesting. Only
  // reached when one has failed to appear, so it can afford to be specific.
  function excuse() {
    if (typeof maplibregl === 'undefined') {
      return 'the MapLibre script did not load (blocked, offline, or refused by its integrity hash)';
    }
    if (!gpu()) {
      return 'this browser gives no WebGL, which the basemap needs in order to draw';
    }
    if (!into) {
      return 'the map container is not in the page';
    }
    if (!sized(into)) {
      return 'the map container measures ' + into.clientWidth + ' by ' +
        into.clientHeight + ', so there is nowhere to draw';
    }
    return 'the map did not start; the console has the [headway] messages';
  }

  // Says so in the middle of the empty box, because that is where somebody is
  // looking. Styled inline: this has to work when nothing else did.
  function say(text) {
    if (!into || said) return;
    said = document.createElement('p');
    said.className = 'globe-trouble';
    said.setAttribute(
      'style',
      'position:absolute;left:50%;top:50%;transform:translate(-50%,-50%);' +
        'margin:0;max-width:22rem;padding:.8rem 1rem;border-radius:10px;' +
        'background:rgba(255,255,255,.92);color:#1b1b1f;font:inherit;' +
        'font-size:.8rem;line-height:1.45;text-align:center;' +
        'box-shadow:0 2px 12px rgba(0,0,0,.18)'
    );
    said.textContent = 'No basemap: ' + text + '.';
    into.appendChild(said);
  }

  function unsay() {
    if (said) {
      said.remove();
      said = null;
    }
  }

  // Keeps trying for ten seconds, then explains itself. The observer should
  // have built the map the moment the box was real; this is here because a
  // blank rectangle with no account of itself is the worst thing this view
  // could do, and because browsers differ on whether revealing an element
  // counts as a resize.
  function watchdog() {
    if (ticker) return;
    var tries = 0;
    ticker = setInterval(function () {
      tries += 1;
      build();
      if (map) {
        // Built, but is it being shown? MapLibre styles this very container,
        // so a stylesheet of its own can take the size away again after it is
        // handed over. That is invisible from the inside unless it is checked
        // here, which is how it got shipped once already.
        if (!sized(into)) {
          if (tries > 2) {
            say(
              'the map container collapsed to ' + into.clientWidth + ' by ' +
                into.clientHeight + ' after the basemap was built, which is a stylesheet ' +
                'fighting over it'
            );
          }
          return;
        }
        unsay();
        clearInterval(ticker);
        ticker = null;
        return;
      }
      if (tries === 8) {
        say(excuse());
      }
      if (tries > 40) {
        clearInterval(ticker);
        ticker = null;
      }
    }, 250);
  }

  function paint() {
    if (!map || painted) return;
    map.addSource(SOURCE, { type: 'geojson', data: pending.data || nothing() });

    // A white casing under the track, as the schematic itself has: over a
    // photographic or a busy basemap a bare coloured line disappears.
    map.addLayer({
      id: 'headway-casing',
      type: 'line',
      source: SOURCE,
      filter: ['==', ['get', 'kind'], 'track'],
      layout: { 'line-cap': 'round', 'line-join': 'round' },
      paint: {
        'line-color': look.casing,
        'line-opacity': look.dark ? 0.9 : 0.8,
        'line-width': thickness(1.9),
      },
    });
    map.addLayer({
      id: 'headway-track',
      type: 'line',
      source: SOURCE,
      filter: ['==', ['get', 'kind'], 'track'],
      layout: { 'line-cap': 'round', 'line-join': 'round' },
      // The colour the author drew the line in, carried through the GeoJSON.
      paint: { 'line-color': ['get', 'colour'], 'line-width': thickness(1.0) },
    });
    map.addLayer({
      id: 'headway-stop',
      type: 'circle',
      source: SOURCE,
      filter: ['==', ['get', 'kind'], 'stop'],
      paint: {
        // An interchange is drawn larger than a single-line stop.
        'circle-radius': [
          'interpolate', ['linear'], ['zoom'],
          9, ['case', ['>', ['get', 'lines'], 1], 2.2, 1.2],
          13, ['case', ['>', ['get', 'lines'], 1], 4.5, 2.6],
          17, ['case', ['>', ['get', 'lines'], 1], 8.0, 5.0],
        ],
        'circle-color': look.stopFill,
        'circle-stroke-color': look.stopRing,
        'circle-stroke-width': thickness(0.45),
        'circle-opacity': 0.95,
      },
    });
    painted = true;
    pending.data = null;
    // The basemap goes under the network, which only exists as of now.
    dress();
  }

  /// `paint` under guard: if MapLibre refuses a layer, the network simply is
  /// not drawn, rather than the exception reaching wasm and taking the app.
  function painting() {
    guard('drawing the network', paint);
  }

  // The city's centre, as a handle you can pick up and put down somewhere else.
  function hold(lat, lon) {
    if (!map) return;
    if (handle) {
      handle.setLngLat([lon, lat]);
      return;
    }
    handle = new maplibregl.Marker({ draggable: true, color: '#1b4ea8' })
      .setLngLat([lon, lat])
      .addTo(map);
    handle.on('dragend', function () {
      var at = handle.getLngLat();
      if (onPlace) onPlace(at.lat, at.lng);
    });
  }

  function drop() {
    if (handle) {
      handle.remove();
      handle = null;
    }
  }

  // Builds the map, if there is now somewhere real to build it in. Called
  // again on every resize until it takes, so being hidden is not a failure —
  // it is just not yet.
  function build() {
    if (map || !sized(into)) return;
    // A fresh map has a fresh style to wait for.
    styled = false;
    // Checked here and not only in `start`, because this is the one place a
    // map is made and `resize`, the observer and the watchdog all call it. Of
    // those, only `start` ever reported a reason.
    if (typeof maplibregl === 'undefined' || !gpu()) return;
    var at = pending.start || { lat: 20, lon: 0, zoom: 1.4 };
    try {
      map = new maplibregl.Map({
        container: into,
        style: style(),
        center: [at.lon, at.lat],
        zoom: at.zoom,
        attributionControl: { compact: false },
        // The city's own bearing is baked into the projection, so the camera
        // starts square and is the viewer's to turn.
        bearing: 0,
        pitch: 0,
        maxZoom: 19,
        collectResourceTiming: false,
      });
    } catch (e) {
      map = null;
      console.warn('[headway] the basemap could not start:', e);
      return;
    }
    unsay();
    console.log(
      '[headway] basemap started at ' + into.clientWidth + 'x' + into.clientHeight
    );
    map.addControl(new maplibregl.NavigationControl({ visualizePitch: false }), 'bottom-right');
    map.addControl(new maplibregl.ScaleControl({ unit: 'metric' }), 'bottom-left');
    map.on('error', function (e) {
      var why = (e && e.error && e.error.message) || String(e);
      console.warn('[headway] basemap:', why);
      // Tiles that will not come look exactly like a bug in the projection
      // from the outside, so after a few of them the box says which it is.
      // A handful rather than one, because a single tile failing on a flaky
      // connection is not a reason to cry off a whole basemap.
      if (!look.tiles) return;
      if (e && e.sourceId && e.sourceId !== BASE) return;
      refused += 1;
      if (refused === 4) {
        say('these tiles would not load, so there is nothing behind the city; ' +
          'try another basemap, or "No basemap"');
      }
    });
    map.on('load', function () {
      // Before anything that wants to touch the style, because they all ask.
      styled = true;
      painting();
      // A theme that arrived while the style was still loading.
      if (pending.dress) dress();
      if (pending.centre) {
        hold(pending.centre.lat, pending.centre.lon);
        pending.centre = null;
      }
      if (pending.frame) {
        window.headwayWorld.frame.apply(null, pending.frame);
        pending.frame = null;
      }
    });
    if (into) into.style.background = look.backdrop;
    // Clicking bare basemap is how an unplaced city gets put down.
    map.on('click', function (e) {
      if (onPlace && !handle) onPlace(e.lngLat.lat, e.lngLat.lng);
    });
  }

  // One observer owns every question of size: it builds the map when the box
  // first becomes real, and keeps the canvas matched to it after that.
  function watch() {
    if (watcher || !into) return;
    if (typeof ResizeObserver === 'undefined') {
      // Old browser: fall back to the window, which covers the common case of
      // this view filling it.
      window.addEventListener('resize', function () {
        build();
        if (map) map.resize();
      });
      return;
    }
    watcher = new ResizeObserver(function () {
      build();
      if (map) map.resize();
    });
    watcher.observe(into);
  }

  window.headwayWorld = {
    // Asks for the map. Returns "" when there is nothing wrong, or why there
    // is: a hidden box is not wrong, only early.
    start: function (id, lat, lon, zoom, place) {
      if (map) return '';
      into = document.getElementById(id);
      if (typeof maplibregl === 'undefined') {
        say('the MapLibre script did not load (blocked, offline, or refused by its integrity hash)');
        return 'the map library did not load — check the connection and reload';
      }
      if (!gpu()) {
        say('this browser gives no WebGL, which the basemap needs in order to draw');
        return 'this browser has no WebGL, which the basemap needs in order to draw';
      }
      if (!into) return 'nowhere to put the map';
      onPlace = place;
      pending.start = { lat: lat, lon: lon, zoom: zoom };
      watch();
      build();
      watchdog();
      // Once more after layout, for the case where this view is shown and
      // asked for in the same frame and the observer has yet to say so.
      window.requestAnimationFrame(function () {
        build();
        if (map) map.resize();
      });
      return '';
    },

    // The basemap and the ink drawn over it, as the JSON Rust wrote. Safe
    // before there is a map: it is remembered and used when one is built.
    theme: function (text) {
      var want;
      try {
        want = JSON.parse(text);
      } catch (e) {
        console.warn('[headway] the basemap theme would not parse:', e);
        return;
      }
      look = want;
      dress();
    },

    // The projected network, as the GeoJSON text Rust wrote.
    data: function (text) {
      var parsed;
      try {
        parsed = JSON.parse(text);
      } catch (e) {
        console.warn('[headway] the projected map would not parse:', e);
        return;
      }
      // Only whether the source exists, which `painted` says. Handing new
      // data to a source that is already there is not a style change and
      // needs no readiness: gating it on one is what stopped the network ever
      // being redrawn.
      if (!map || !painted) {
        pending.data = parsed;
        return;
      }
      guard('handing over the network', function () {
        var source = map.getSource(SOURCE);
        if (source) source.setData(parsed);
      });
    },

    // Shows the centre handle at a place, or takes it away again.
    centre: function (lat, lon, shown) {
      if (!shown) {
        pending.centre = null;
        guard('taking the pin away', drop);
        return;
      }
      if (!map) {
        pending.centre = { lat: lat, lon: lon };
        return;
      }
      guard('moving the pin', function () {
        hold(lat, lon);
      });
    },

    // Frames a box, which is how the whole city is brought into view.
    frame: function (west, south, east, north) {
      if (!map) {
        pending.frame = [west, south, east, north];
        return;
      }
      guard('framing the city', function () {
        map.fitBounds([[west, south], [east, north]], {
          padding: 48,
          duration: 600,
          maxZoom: 16,
        });
      });
    },

    look: function (lat, lon, zoom) {
      if (!map) return;
      guard('moving the camera', function () {
        map.easeTo({ center: [lon, lat], zoom: zoom, duration: 500 });
      });
    },

    // A nudge from the app when this view is shown. The observer does the real
    // work; this only covers the frame before it has reported.
    resize: function () {
      guard('resizing', function () {
        build();
        if (map) map.resize();
      });
      window.requestAnimationFrame(function () {
        guard('resizing', function () {
          build();
          if (map) map.resize();
        });
      });
    },

    running: function () {
      return !!map;
    },
  };
})();
