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

  // Raster OpenStreetMap, which needs no key and no account. Attribution is
  // the source's own, so MapLibre puts the credit in the corner itself and it
  // cannot be lost by restyling.
  var STYLE = {
    version: 8,
    sources: {
      basemap: {
        type: 'raster',
        tiles: ['https://tile.openstreetmap.org/{z}/{x}/{y}.png'],
        tileSize: 256,
        maxzoom: 19,
        attribution:
          '© <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener">OpenStreetMap</a> contributors',
      },
    },
    layers: [{ id: 'basemap', type: 'raster', source: 'basemap' }],
  };

  var map = null;
  var into = null;
  var handle = null;
  var painted = false;
  var watcher = null;
  var onPlace = null;
  var said = null;
  var ticker = null;
  // What arrived before there was a map to put it on.
  var pending = { data: null, centre: null, frame: null, start: null };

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
      paint: { 'line-color': '#ffffff', 'line-opacity': 0.8, 'line-width': thickness(1.9) },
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
        'circle-color': '#ffffff',
        'circle-stroke-color': '#1b1b1f',
        'circle-stroke-width': thickness(0.45),
        'circle-opacity': 0.95,
      },
    });
    painted = true;
    pending.data = null;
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
    var at = pending.start || { lat: 20, lon: 0, zoom: 1.4 };
    try {
      map = new maplibregl.Map({
        container: into,
        style: STYLE,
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
      // Worth saying out loud: a tile that will not load looks exactly like a
      // bug in the projection from the outside.
      console.warn('[headway] basemap:', (e && e.error && e.error.message) || e);
    });
    map.on('load', function () {
      paint();
      if (pending.centre) {
        hold(pending.centre.lat, pending.centre.lon);
        pending.centre = null;
      }
      if (pending.frame) {
        window.headwayWorld.frame.apply(null, pending.frame);
        pending.frame = null;
      }
    });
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

    // The projected network, as the GeoJSON text Rust wrote.
    data: function (text) {
      var parsed;
      try {
        parsed = JSON.parse(text);
      } catch (e) {
        console.warn('[headway] the projected map would not parse:', e);
        return;
      }
      if (!map || !painted) {
        pending.data = parsed;
        return;
      }
      var source = map.getSource(SOURCE);
      if (source) source.setData(parsed);
    },

    // Shows the centre handle at a place, or takes it away again.
    centre: function (lat, lon, shown) {
      if (!shown) {
        pending.centre = null;
        drop();
        return;
      }
      if (!map) {
        pending.centre = { lat: lat, lon: lon };
        return;
      }
      hold(lat, lon);
    },

    // Frames a box, which is how the whole city is brought into view.
    frame: function (west, south, east, north) {
      if (!map) {
        pending.frame = [west, south, east, north];
        return;
      }
      map.fitBounds([[west, south], [east, north]], { padding: 48, duration: 600, maxZoom: 16 });
    },

    look: function (lat, lon, zoom) {
      if (!map) return;
      map.easeTo({ center: [lon, lat], zoom: zoom, duration: 500 });
    },

    // A nudge from the app when this view is shown. The observer does the real
    // work; this only covers the frame before it has reported.
    resize: function () {
      build();
      if (map) map.resize();
      window.requestAnimationFrame(function () {
        build();
        if (map) map.resize();
      });
    },

    running: function () {
      return !!map;
    },
  };
})();
