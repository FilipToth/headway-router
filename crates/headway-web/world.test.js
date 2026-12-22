// Checks for world.js, the one part of this app that is not Rust and not
// covered by `cargo test`.
//
//     node crates/headway-web/world.test.js
//
// It runs without a browser: MapLibre, the DOM and the ResizeObserver are all
// faked, and the fakes are deliberately as unhelpful as the real things. That
// last part is the point. Two bugs reached the browser because an earlier fake
// said yes to everything:
//
//   * a map built against a hidden, 0x0 container, which MapLibre sizes once
//     and never revisits, leaving a canvas that stays 0x0 for ever;
//   * a theme pushed one frame after the map was created, which MapLibre
//     refuses with "Style is not done loading" — and the exception crossed
//     back into wasm and took the call that draws the network with it;
//   * and then the guard against that asked `isStyleLoaded()`, which is false
//     whenever a tile is in flight rather than only before the style has
//     parsed, so every handover of the network after the first was filed away
//     and never applied, and no basemap could be swapped again.
//
// So the fake refuses style changes before its style has loaded, answers
// `isStyleLoaded()` the way MapLibre really answers it, and reports its
// container's size honestly. Exit code is non-zero if anything regresses.

'use strict';
const path = require('path');
const SHIM = path.join(__dirname, 'world.js');

let failures = 0;
function ok(claim, truth, detail) {
  if (truth) return;
  failures += 1;
  console.error('  FAIL  ' + claim + (detail === undefined ? '' : '  (' + detail + ')'));
}
function section(name) {
  console.log('\n' + name);
}

/// A whole fake world, fresh each time, because world.js keeps module state.
function world(opts) {
  opts = opts || {};
  const frames = [];
  const timers = [];
  const built = [];
  const state = { sources: {}, layers: [], paint: {} };
  let loaded = !!opts.styleLoadedAtOnce;
  // `isStyleLoaded()` is not "the style has parsed". MapLibre answers false
  // while any tile manager is still fetching, and again right after a source
  // is updated, so this fake does the same once asked to.
  let busy = false;
  let observer = null;
  const handlers = {};

  const box = {
    clientWidth: opts.visible ? 1280 : 0,
    clientHeight: opts.visible ? 800 : 0,
    style: {},
    children: [],
    appendChild(c) {
      this.children.push(c);
      c.remove = () => { this.children = this.children.filter((x) => x !== c); };
    },
  };

  global.window = { addEventListener() {}, requestAnimationFrame: (f) => frames.push(f) };
  global.document = {
    getElementById: (id) => (opts.noElement || id !== 'globe' ? null : box),
    createElement: (tag) =>
      tag === 'canvas'
        ? { getContext: () => (opts.noWebgl ? null : {}) }
        : { setAttribute() {}, className: '', textContent: '', remove() {} },
  };
  global.setInterval = (f) => { timers.push(f); return timers.length; };
  global.clearInterval = () => {};
  global.ResizeObserver = class {
    constructor(cb) { this.cb = cb; }
    observe() { observer = this; }
  };

  function refuse() { throw new Error('Style is not done loading'); }
  if (opts.noLibrary) {
    delete global.maplibregl;
  } else {
    global.maplibregl = {
      Map: class {
        constructor(o) {
          built.push({ w: o.container.clientWidth, h: o.container.clientHeight, opts: o });
          for (const l of o.style.layers || []) state.layers.push(l.id);
          for (const k of Object.keys(o.style.sources || {})) state.sources[k] = o.style.sources[k];
        }
        isStyleLoaded() { return loaded && !busy; }
        addControl() {}
        resize() {}
        on(ev, f) { handlers[ev] = f; }
        addSource(id, src) { if (!loaded) refuse(); state.sources[id] = src; }
        removeSource(id) { if (!loaded) refuse(); delete state.sources[id]; }
        addLayer(l, before) {
          if (!loaded) refuse();
          const at = before ? state.layers.indexOf(before) : -1;
          if (at >= 0) state.layers.splice(at, 0, l.id);
          else state.layers.push(l.id);
        }
        removeLayer(id) {
          if (!loaded) refuse();
          state.layers = state.layers.filter((x) => x !== id);
        }
        getLayer(id) { return state.layers.includes(id) ? { id } : undefined; }
        getSource(id) {
          const s = state.sources[id];
          return s && { setData: (d) => { s.data = d; }, ...s };
        }
        setPaintProperty(l, p, v) { if (!loaded) refuse(); state.paint[l + '/' + p] = v; }
        fitBounds() { state.framed = true; }
        easeTo() {}
      },
      Marker: class {
        constructor(o) { this.o = o || {}; this.handlers = {}; state.marker = this; }
        setLngLat(at) { this.at = at; return this; }
        getLngLat() { return { lng: this.at[0], lat: this.at[1] }; }
        addTo() { this.added = true; return this; }
        on(ev, f) { this.handlers[ev] = f; return this; }
        remove() { state.marker = null; }
        /// What MapLibre does when somebody lets go of the pin.
        dragTo(lat, lon) {
          this.at = [lon, lat];
          if (this.handlers.dragend) this.handlers.dragend();
        }
      },
      NavigationControl: class {},
      ScaleControl: class {},
    };
  }

  // The shim talks to the console on purpose; collected rather than printed,
  // so the checks below are what this prints.
  const spoke = [];
  const real = { log: console.log, warn: console.warn };
  console.log = (...a) => spoke.push(a.join(' '));
  console.warn = (...a) => spoke.push(a.join(' '));
  delete require.cache[require.resolve(SHIM)];
  require(SHIM);
  console.log = real.log;
  console.warn = real.warn;

  let threw = null;
  const api = global.window.headwayWorld;
  const call = (what, f) => {
    const real = { log: console.log, warn: console.warn };
    console.log = (...a) => spoke.push(a.join(' '));
    console.warn = (...a) => spoke.push(a.join(' '));
    try {
      return f();
    } catch (e) {
      threw = what + ': ' + e.message;
    } finally {
      console.log = real.log;
      console.warn = real.warn;
    }
  };
  return {
    api, box, state, built, handlers, spoke,
    frames, timers,
    show() { box.clientWidth = 1280; box.clientHeight = 800; },
    observe() { if (observer) call('observer', () => observer.cb([])); },
    finishStyle() { loaded = true; if (handlers.load) call('load', handlers.load); },
    /// Tiles in flight, which is most of a real map's life.
    fetching(yes) { busy = yes !== false; },
    tick() { timers.forEach((f) => call('timer', f)); },
    frame() { frames.splice(0).forEach((f) => call('frame', f)); },
    error(why) {
      if (handlers.error) {
        call('error', () => handlers.error({ sourceId: 'basemap', error: { message: why } }));
      }
    },
    call,
    threw: () => threw,
    said: () => (box.children[0] ? box.children[0].textContent : null),
    order: () => state.layers.join(' < '),
  };
}

const OSM = 'https://tile.openstreetmap.org/{z}/{x}/{y}.png';
function theme(tiles, dark) {
  return JSON.stringify({
    id: dark ? 'dark' : 'muted', tiles, credit: '(c) OpenStreetMap contributors',
    maxZoom: 19, saturation: -1, brightnessMin: dark ? 0 : 0.42,
    brightnessMax: dark ? 0.34 : 1, contrast: 0, opacity: 1,
    casing: dark ? '#0e1016' : '#ffffff', stopFill: dark ? '#0e1016' : '#ffffff',
    stopRing: dark ? '#e8ecf4' : '#1b1b1f', backdrop: dark ? '#0b0d12' : '#f4f4f7',
    dark: dark,
  });
}
const NETWORK = JSON.stringify({
  type: 'FeatureCollection',
  features: [{
    type: 'Feature', properties: { kind: 'track' },
    geometry: { type: 'LineString', coordinates: [[0, 0], [1, 1]] },
  }],
});

// 1. A map asked for while its box is hidden, which is what switching to the
//    tab does: nothing may be built against a 0x0 container, and it must be
//    built the moment the box is real.
section('a hidden container');
{
  const w = world({ visible: false });
  const said = w.call('start', () => w.api.start('globe', 51.5, -0.13, 11));
  ok('a hidden box is not an error', said === '', JSON.stringify(said));
  ok('nothing is built against 0x0', w.built.length === 0, w.built.length);
  w.call('theme', () => w.api.theme(theme(OSM, false)));
  w.call('data', () => w.api.data(NETWORK));
  w.frame();
  ok('still nothing built while hidden', w.built.length === 0);
  w.show();
  w.observe();
  ok('built once the box is real', w.built.length === 1, w.built.length);
  ok('built at the real size', w.built[0] && w.built[0].w === 1280 && w.built[0].h === 800);
  w.finishStyle();
  ok('the queued network is handed over', !!(w.state.sources['headway-network'] || {}).data);
  w.observe();
  w.call('resize', () => w.api.resize());
  w.frame();
  ok('never built twice', w.built.length === 1, w.built.length);
  ok('nothing thrown into wasm', w.threw() === null, w.threw());
}

// 2. The window that broke it: the box is already visible, so the map is built
//    at once and a theme arrives before the style has loaded.
section('a theme pushed before the style has loaded');
{
  const w = world({ visible: true });
  w.call('theme before start', () => w.api.theme(theme(OSM, false)));
  w.call('start', () => w.api.start('globe', 51.5, -0.13, 11));
  ok('the map is built at once', w.built.length === 1, w.built.length);
  w.call('resize', () => w.api.resize());
  w.call('theme while loading', () => w.api.theme(theme(OSM, true)));
  w.call('data while loading', () => w.api.data(NETWORK));
  ok('nothing thrown into wasm', w.threw() === null, w.threw());
  w.finishStyle();
  w.frame();
  ok('the network is drawn', w.state.layers.includes('headway-track'), w.order());
  ok('the basemap is underneath it', w.state.layers[0] === 'basemap', w.order());
  ok('the network reached the map', !!(w.state.sources['headway-network'] || {}).data);
  ok('the deferred theme was applied',
     w.state.paint['headway-casing/line-color'] === '#0e1016',
     w.state.paint['headway-casing/line-color']);
  ok('and so was its backdrop', w.box.style.background === '#0b0d12', w.box.style.background);
  ok('nothing thrown by the end', w.threw() === null, w.threw());
}

// 3. Switching basemaps: the tiles change, the ink that answers them changes
//    with them, and the network is not disturbed.
section('switching basemaps');
{
  const w = world({ visible: true });
  w.call('theme', () => w.api.theme(theme(OSM, false)));
  w.call('start', () => w.api.start('globe', 0, 0, 2));
  w.call('data', () => w.api.data(NETWORK));
  w.finishStyle();
  ok('light casing to begin with', w.state.paint['headway-casing/line-color'] === '#ffffff');

  w.call('to dark', () => w.api.theme(theme(OSM, true)));
  ok('dark casing', w.state.paint['headway-casing/line-color'] === '#0e1016');
  ok('pale station rings', w.state.paint['headway-stop/circle-stroke-color'] === '#e8ecf4');
  ok('dark backdrop', w.box.style.background === '#0b0d12');
  ok('the basemap is still underneath', w.state.layers[0] === 'basemap', w.order());
  ok('the network survived the swap', w.state.layers.includes('headway-track'));

  w.call('to none', () => w.api.theme(theme('', false)));
  ok('no raster layer', !w.state.layers.includes('basemap'), w.order());
  ok('no raster source', !w.state.sources.basemap);
  ok('light casing again', w.state.paint['headway-casing/line-color'] === '#ffffff');
  ok('the network is still there', w.state.layers.includes('headway-track'), w.order());
  ok('nothing thrown', w.threw() === null, w.threw());
}

// 4. The pin. Dragging it is how the city is moved, and the only thing that
//    carries that back to Rust is a handler on the marker.
section('dragging the pin');
{
  const placed = [];
  const w = world({ visible: true });
  w.call('theme', () => w.api.theme(theme(OSM, false)));
  w.call('start', () => w.api.start('globe', 51.5, -0.13, 11, (lat, lon) => placed.push([lat, lon])));
  w.finishStyle();
  w.call('show the pin', () => w.api.centre(51.5, -0.13, true));
  ok('a pin is put on the map', !!w.state.marker, 'none');
  ok('it is draggable', !!(w.state.marker && w.state.marker.o.draggable));
  ok('it listens for the drop', !!(w.state.marker && w.state.marker.handlers.dragend));

  w.call('drag it', () => w.state.marker.dragTo(48.8566, 2.3522));
  ok('the drop reaches Rust', placed.length === 1, JSON.stringify(placed));
  ok('with the place it was dropped',
     placed[0] && Math.abs(placed[0][0] - 48.8566) < 1e-9 && Math.abs(placed[0][1] - 2.3522) < 1e-9,
     JSON.stringify(placed[0]));

  // Rust answers by moving the pin to where it now thinks the city is, which
  // must not make a second marker nor fire the handler again.
  w.call('move the pin', () => w.api.centre(48.8566, 2.3522, true));
  ok('still one pin', !!w.state.marker);
  ok('and no echo back to Rust', placed.length === 1, placed.length);

  // Clicking bare basemap places an unplaced city, and must not do so once
  // there is a pin to drag instead.
  const fresh = [];
  const v = world({ visible: true });
  v.call('theme', () => v.api.theme(theme(OSM, false)));
  v.call('start', () => v.api.start('globe', 20, 0, 1.4, (lat, lon) => fresh.push([lat, lon])));
  v.finishStyle();
  if (v.handlers.click) v.call('click', () => v.handlers.click({ lngLat: { lat: 10, lng: 20 } }));
  ok('a click places an unplaced city', fresh.length === 1, JSON.stringify(fresh));
  v.call('show the pin', () => v.api.centre(10, 20, true));
  if (v.handlers.click) v.call('click again', () => v.handlers.click({ lngLat: { lat: 30, lng: 40 } }));
  ok('and is ignored once there is a pin', fresh.length === 1, fresh.length);
  ok('nothing thrown', w.threw() === null && v.threw() === null, w.threw() || v.threw());
}

// 5. With tiles in flight, which is the state a real map spends most of its
//    life in. Nothing may be deferred on account of it.
section('while tiles are still arriving');
{
  const w = world({ visible: true });
  w.call('theme', () => w.api.theme(theme(OSM, false)));
  w.call('start', () => w.api.start('globe', 51.5, -0.13, 11));
  w.finishStyle();
  w.call('first network', () => w.api.data(NETWORK));
  const held = () => (w.state.sources['headway-network'] || {}).data;
  ok('the network is drawn to begin with', !!held());

  // Now the map is busy, as it is after any pan, zoom or theme change.
  w.fetching(true);
  const moved = JSON.parse(NETWORK);
  moved.features[0].geometry.coordinates = [[10, 10], [11, 11]];
  w.call('redraw while busy', () => w.api.data(JSON.stringify(moved)));
  ok('a redraw still reaches the map',
     !!held() && held().features[0].geometry.coordinates[0][0] === 10,
     JSON.stringify(held() && held().features[0].geometry.coordinates[0]));

  w.call('switch basemap while busy', () => w.api.theme(theme(OSM, true)));
  ok('and a basemap still switches',
     w.state.paint['headway-casing/line-color'] === '#0e1016',
     w.state.paint['headway-casing/line-color']);
  ok('with its own tiles', !!(w.state.sources.basemap || {}).tiles);
  ok('the basemap stays underneath', w.state.layers[0] === 'basemap', w.order());
  ok('nothing thrown', w.threw() === null, w.threw());
}

// 6. Tiles that will not come: said out loud, but not on the strength of one.
section('tiles that refuse to load');
{
  const w = world({ visible: true });
  w.call('theme', () => w.api.theme(theme(OSM, false)));
  w.call('start', () => w.api.start('globe', 0, 0, 2));
  w.finishStyle();
  for (let i = 0; i < 3; i += 1) w.error('Failed to fetch');
  ok('three is not yet a verdict', w.said() === null, w.said());
  w.error('Failed to fetch');
  ok('four is', (w.said() || '').indexOf('would not load') > 0, w.said());
  w.call('switch', () => w.api.theme(theme('', false)));
  ok('and switching clears it', w.said() === null, w.said());
}

// 7. Everything that can go wrong before there is a map at all. Each must come
//    back as words, and none may throw.
section('nothing to draw with');
{
  for (const [name, opts, expect] of [
    ['no MapLibre', { visible: true, noLibrary: true }, 'map library'],
    ['no WebGL', { visible: true, noWebgl: true }, 'WebGL'],
    ['no container', { visible: true, noElement: true }, 'nowhere'],
  ]) {
    const w = world(opts);
    const said = w.call('start', () => w.api.start('globe', 0, 0, 2));
    ok(name + ' is reported', typeof said === 'string' && said.indexOf(expect) >= 0, said);
    w.call('theme', () => w.api.theme(theme(OSM, false)));
    w.call('data', () => w.api.data(NETWORK));
    w.call('centre', () => w.api.centre(1, 2, true));
    w.call('frame', () => w.api.frame(0, 0, 1, 1));
    w.call('look', () => w.api.look(0, 0, 3));
    w.call('resize', () => w.api.resize());
    ok(name + ': every call survives', w.threw() === null, w.threw());
    ok(name + ': running() says no', w.api.running() === false);
  }
  const w = world({ visible: true, noWebgl: true });
  w.call('start', () => w.api.start('globe', 0, 0, 2));
  ok('and the box says so', (w.said() || '').indexOf('WebGL') > 0, w.said());
}

console.log(failures === 0 ? '\nAll checks passed.' : '\n' + failures + ' check(s) failed.');
process.exit(failures === 0 ? 0 : 1);
