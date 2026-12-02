// The map: the places the player knows and the walking ways between them, to find a place and plan the
// way there. The world has no coordinates (places are a tree joined by walks of given lengths), so the map
// is drawn the way someone who knows those walks would sketch it: places are laid out so that the distances
// between them on the page follow the walking distances (stress majorization), places within others (the
// rooms of a house) are drawn inside them, and only a place one asks to see into, or is in, is opened out.
//
// Choosing a place shows how far it is, the way there through the places one knows, and Go.

import { esc, fmtDur } from './present.js';
import { icon } from './icons.js';
import { plain } from './rich.js';
import { morph } from './morph.js';

/** Pixels per square-root metre: walks from a few metres to half a kilometre stay on one page. */
const SCALE = 26;
/** The least distance between two places on the page, so that their names do not cover each other. */
const MIN_GAP = 96;

function shortest(n, edges) {
  const D = Array.from({ length: n }, (_, i) => Array.from({ length: n }, (_, j) => (i === j ? 0 : Infinity)));
  for (const [a, b, d] of edges) {
    if (d < D[a][b]) D[a][b] = D[b][a] = d;
  }
  for (let k = 0; k < n; k++)
    for (let i = 0; i < n; i++) {
      const dik = D[i][k];
      if (dik === Infinity) continue;
      for (let j = 0; j < n; j++) if (dik + D[k][j] < D[i][j]) D[i][j] = dik + D[k][j];
    }
  return D;
}

/** Positions for `n` points whose distances should be `D` (finite or not): classical scaling, then stress. */
function layout(n, D) {
  if (n === 0) return [];
  if (n === 1) return [[0, 0]];
  let far = 0;
  for (const row of D) for (const d of row) if (d !== Infinity) far = Math.max(far, d);
  const T = D.map((row) => row.map((d) => (d === Infinity ? far * 1.3 + MIN_GAP : d)));
  // Classical scaling: the top two eigenvectors of the double-centred squared distances.
  const sq = T.map((r) => r.map((d) => d * d));
  const rowMean = sq.map((r) => r.reduce((a, b) => a + b, 0) / n);
  const all = rowMean.reduce((a, b) => a + b, 0) / n;
  const B = sq.map((r, i) => r.map((d, j) => -0.5 * (d - rowMean[i] - rowMean[j] + all)));
  const vecs = [];
  for (let k = 0; k < 2; k++) {
    let v = Array.from({ length: n }, (_, i) => Math.sin(i * (k + 1) * 1.7 + 0.3));
    let lambda = 0;
    for (let it = 0; it < 100; it++) {
      const w = B.map((r) => r.reduce((s, x, j) => s + x * v[j], 0));
      for (const u of vecs) {
        const dot = w.reduce((s, x, i) => s + x * u.v[i], 0);
        for (let i = 0; i < n; i++) w[i] -= dot * u.v[i];
      }
      const norm = Math.hypot(...w) || 1;
      lambda = norm;
      v = w.map((x) => x / norm);
    }
    vecs.push({ v, lambda });
  }
  const P = Array.from({ length: n }, (_, i) => [vecs[0].v[i] * Math.sqrt(vecs[0].lambda), vecs[1].v[i] * Math.sqrt(vecs[1].lambda)]);
  // Stress majorization, one point at a time, weighting near pairs most.
  for (let it = 0; it < 250; it++) {
    for (let i = 0; i < n; i++) {
      let sx = 0;
      let sy = 0;
      let sw = 0;
      for (let j = 0; j < n; j++) {
        if (i === j) continue;
        const d = Math.max(T[i][j], 1);
        const w = 1 / (d * d);
        const dx = P[i][0] - P[j][0];
        const dy = P[i][1] - P[j][1];
        const l = Math.hypot(dx, dy) || 1e-3;
        sx += w * (P[j][0] + (d * dx) / l);
        sy += w * (P[j][1] + (d * dy) / l);
        sw += w;
      }
      P[i] = [sx / sw, sy / sw];
    }
  }
  // Names need room: push apart what is too close.
  for (let it = 0; it < 60; it++) {
    let moved = false;
    for (let i = 0; i < n; i++)
      for (let j = i + 1; j < n; j++) {
        const dx = P[j][0] - P[i][0];
        const dy = P[j][1] - P[i][1];
        const l = Math.hypot(dx, dy) || 1e-3;
        if (l >= MIN_GAP) continue;
        const push = (MIN_GAP - l) / 2;
        P[i][0] -= (dx / l) * push;
        P[i][1] -= (dy / l) * push;
        P[j][0] += (dx / l) * push;
        P[j][1] += (dy / l) * push;
        moved = true;
      }
    if (!moved) break;
  }
  return P;
}

export class MapView {
  constructor(app, el) {
    this.app = app;
    this.el = el;
    this.data = null;
    this.selected = null;
    this.query = '';
    /** Places opened out to show the places within them, beyond the one the player is in. */
    this.opened = new Set();
    this.view = { x: 0, y: 0, k: 1 };
    this.pointers = new Map();
    el.addEventListener('click', (ev) => this.click(ev));
    el.addEventListener('input', (ev) => {
      if (ev.target.matches('[data-map-search]')) {
        this.query = ev.target.value;
        this.render();
      }
    });
    el.addEventListener('wheel', (ev) => this.wheel(ev), { passive: false });
    el.addEventListener('pointerdown', (ev) => this.down(ev));
    el.addEventListener('pointermove', (ev) => this.move(ev));
    el.addEventListener('pointerup', (ev) => this.up(ev));
    el.addEventListener('pointercancel', (ev) => this.up(ev));
  }

  get open() {
    return !this.el.hidden;
  }

  async show() {
    this.el.hidden = false;
    this.el.innerHTML = '<div class="map-loading">Drawing the map…</div>';
    await this.load();
    this.render();
    this.fit();
    this.render();
  }

  close() {
    this.el.hidden = true;
    this.el.innerHTML = '';
    this.data = null;
  }

  async load() {
    const app = this.app;
    const m = await app.req({ type: 'map' });
    if (m.walk_m_s) app.walkMs = m.walk_m_s;
    await app.ensurePercepts(m.places.map((p) => p.id));
    const parent = new Map(m.places.map((p) => [p.id, p.in ?? null]));
    const children = new Map();
    for (const p of m.places) {
      if (p.in === null || p.in === undefined) continue;
      if (!children.has(p.in)) children.set(p.in, []);
      children.get(p.in).push(p.id);
    }
    this.data = { ...m, parent, children };
    this.relayout();
  }

  ancestors(id) {
    const out = [];
    let cur = this.data.parent.get(id);
    while (cur !== null && cur !== undefined && out.length < 16) {
      out.push(cur);
      cur = this.data.parent.get(cur);
    }
    return out;
  }

  /** Whether `id` is shown opened out: it holds known places and is opened, or holds where the player is. */
  isOpen(id) {
    const d = this.data;
    if (!(d.children.get(id) || []).length) return false;
    return this.opened.has(id) || (d.here !== null && this.ancestors(d.here).includes(id));
  }

  /** The places drawn as points: the outermost known places, and within any opened out, what is in it. */
  visible() {
    const d = this.data;
    const out = [];
    const visit = (id) => {
      if (this.isOpen(id)) for (const c of d.children.get(id)) visit(c);
      else out.push(id);
    };
    for (const p of d.places) if (p.in === null || p.in === undefined) visit(p.id);
    return out;
  }

  /** The point a place is drawn as: itself, the opened place within it, or the point holding it. */
  pointOf(id, shown) {
    if (shown.has(id)) return id;
    for (const a of this.ancestors(id)) if (shown.has(a)) return a;
    const d = this.data;
    let cur = id;
    for (let i = 0; i < 16; i++) {
      const kids = d.children.get(cur) || [];
      const k = kids.find((x) => shown.has(x)) ?? kids[0];
      if (k === undefined) return null;
      if (shown.has(k)) return k;
      cur = k;
    }
    return null;
  }

  relayout() {
    const d = this.data;
    const ids = this.visible();
    const shown = new Set(ids);
    const index = new Map(ids.map((id, i) => [id, i]));
    const edges = [];
    const drawn = new Map();
    for (const w of d.ways) {
      const a = this.pointOf(w.a, shown);
      const b = this.pointOf(w.b, shown);
      if (a === null || b === null || a === b) continue;
      const len = SCALE * Math.sqrt(Math.max(w.m, 1));
      edges.push([index.get(a), index.get(b), len]);
      const key = a < b ? `${a}-${b}` : `${b}-${a}`;
      if (!drawn.has(key) || drawn.get(key).m > w.m) drawn.set(key, { a, b, m: w.m });
    }
    const P = layout(ids.length, shortest(ids.length, edges));
    this.pos = new Map(ids.map((id, i) => [id, P[i]]));
    this.lines = [...drawn.values()];
    this.shown = shown;
  }

  /** The shortest walk from where the player is to `to`, through the places they know: `{ path, m }`. */
  route(to) {
    const d = this.data;
    if (d.here === null || d.here === undefined) return null;
    const adj = new Map();
    for (const w of d.ways) {
      for (const [x, y] of [
        [w.a, w.b],
        [w.b, w.a],
      ]) {
        if (!adj.has(x)) adj.set(x, []);
        adj.get(x).push([y, w.m]);
      }
    }
    const arrives = (id) => id === to || this.ancestors(id).includes(to);
    const dist = new Map([[d.here, 0]]);
    const prev = new Map();
    const done = new Set();
    for (;;) {
      let best = null;
      for (const [id, dd] of dist) if (!done.has(id) && (best === null || dd < dist.get(best))) best = id;
      if (best === null) return null;
      if (arrives(best)) {
        const path = [best];
        while (prev.has(path[0])) path.unshift(prev.get(path[0]));
        return { path, m: dist.get(best) };
      }
      done.add(best);
      for (const [y, m] of adj.get(best) || []) {
        const nd = dist.get(best) + m;
        if (nd < (dist.get(y) ?? Infinity)) {
          dist.set(y, nd);
          prev.set(y, best);
        }
      }
    }
  }

  name(id) {
    return plain(this.app.percept(id)?.name) || this.app.world.name(id);
  }

  fit() {
    if (!this.pos || !this.pos.size) return;
    const xs = [...this.pos.values()].map((p) => p[0]);
    const ys = [...this.pos.values()].map((p) => p[1]);
    const [x0, x1, y0, y1] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
    const box = this.el.querySelector('.map-stage')?.getBoundingClientRect() || { width: innerWidth * 0.6, height: innerHeight * 0.7 };
    const k = Math.min(1.6, Math.max(0.2, Math.min((box.width - 160) / (x1 - x0 || 1), (box.height - 100) / (y1 - y0 || 1))));
    this.view = { k, x: box.width / 2 - ((x0 + x1) / 2) * k, y: box.height / 2 - ((y0 + y1) / 2) * k };
  }

  stageHtml() {
    const d = this.data;
    const app = this.app;
    const r = this.selected !== null ? this.route(this.selected) : null;
    const onRoute = new Set();
    if (r) {
      const pts = r.path.map((id) => this.pointOf(id, this.shown)).filter((x) => x !== null);
      for (let i = 1; i < pts.length; i++) if (pts[i] !== pts[i - 1]) onRoute.add(pts[i - 1] < pts[i] ? `${pts[i - 1]}-${pts[i]}` : `${pts[i]}-${pts[i - 1]}`);
    }
    const P = this.pos;
    // Opened places as regions around what is within them.
    const regions = [];
    for (const id of new Set(d.places.map((p) => p.id))) {
      if (!this.isOpen(id)) continue;
      const inner = [...P.keys()].filter((x) => this.ancestors(x).includes(id));
      if (!inner.length) continue;
      const xs = inner.map((x) => P.get(x)[0]);
      const ys = inner.map((x) => P.get(x)[1]);
      const pad = 34;
      regions.push({ id, x: Math.min(...xs) - pad, y: Math.min(...ys) - pad, w: Math.max(...xs) - Math.min(...xs) + 2 * pad, h: Math.max(...ys) - Math.min(...ys) + 2 * pad, depth: this.ancestors(id).length });
    }
    regions.sort((a, b) => a.depth - b.depth);
    const lines = this.lines
      .map((l) => {
        const [a, b] = [P.get(l.a), P.get(l.b)];
        const key = l.a < l.b ? `${l.a}-${l.b}` : `${l.b}-${l.a}`;
        return `<line x1="${a[0]}" y1="${a[1]}" x2="${b[0]}" y2="${b[1]}" class="${onRoute.has(key) ? 'route' : ''}"><title>${esc(
          fmtDur((l.m / (d.walk_m_s || 1.4)) * 1000),
        )} walk</title></line>`;
      })
      .join('');
    const rects = regions
      .map((g) => `<rect x="${g.x}" y="${g.y}" width="${g.w}" height="${g.h}" rx="14" class="region"></rect>`)
      .join('');
    const labels = regions
      .map(
        (g) =>
          `<button class="map-region" data-ent="${g.id}" data-map-node="${g.id}" style="left:${g.x + 8}px;top:${g.y + 4}px">${app.thingHtml(g.id)}</button>`,
      )
      .join('');
    const routeIds = new Set(r ? r.path.map((id) => this.pointOf(id, this.shown)) : []);
    const nodes = [...P.entries()]
      .map(([id, [x, y]]) => {
        const cls = ['map-node'];
        if (id === this.pointOf(d.here, this.shown)) cls.push('here');
        if (id === this.selected || (this.selected !== null && id === this.pointOf(this.selected, this.shown))) cls.push('sel');
        if (routeIds.has(id)) cls.push('on-route');
        const kids = (d.children.get(id) || []).length;
        return `<button class="${cls.join(' ')}" data-ent="${id}" data-map-node="${id}" style="left:${x}px;top:${y}px"><span class="dot"></span><span class="lbl">${app.thingHtml(
          id,
        )}${kids ? `<small>${kids} inside</small>` : ''}</span></button>`;
      })
      .join('');
    const t = `transform:translate(${this.view.x}px,${this.view.y}px) scale(${this.view.k})`;
    return `<div class="map-canvas" style="${t}"><svg class="map-lines" overflow="visible" width="1" height="1">${rects}${lines}</svg>${labels}${nodes}</div>`;
  }

  sideHtml() {
    const d = this.data;
    const app = this.app;
    const out = [];
    const sel = this.selected;
    if (sel !== null) {
      const r = this.route(sel);
      const walk = r ? `${fmtDur((r.m / (d.walk_m_s || 1.4)) * 1000)} on foot · ${r.m < 1000 ? `${Math.round(r.m)} m` : `${(r.m / 1000).toFixed(1)} km`}` : '';
      const here = sel === d.here || this.ancestors(d.here).includes(sel);
      const steps = r && r.path.length > 2 ? `<ol class="steps">${r.path.slice(1).map((id) => `<li>${app.thingHtml(id)}</li>`).join('')}</ol>` : '';
      const kids = (d.children.get(sel) || []).length;
      const isOpen = this.isOpen(sel);
      out.push(`<section class="map-sel" data-key="sel"><h3>${app.thingHtml(sel)}</h3>
        <p class="walk">${here ? 'You are here' : r ? esc(walk) : "You don't know a way there"}</p>
        <div class="acts">${
          !here && r ? `<button class="btn" data-map-go="${sel}">${icon('mdi:walk')}Go there</button>` : ''
        }<button class="btn" data-card="${sel}">${icon('mdi:eye-outline')}Look closer</button>${
          kids && !(d.here !== null && this.ancestors(d.here).includes(sel))
            ? `<button class="btn" data-map-open="${sel}">${icon(isOpen ? 'mdi:arrow-collapse' : 'mdi:arrow-expand')}${isOpen ? 'Close up' : 'Show inside'}</button>`
            : ''
        }</div>${steps ? `<h4>The way</h4>${steps}` : ''}</section>`);
    }
    const q = this.query.trim().toLowerCase();
    const list = d.places
      .map((p) => ({ id: p.id, name: this.name(p.id), within: p.in !== null && p.in !== undefined ? this.name(p.in) : '' }))
      .filter((p) => !q || p.name.toLowerCase().includes(q) || p.within.toLowerCase().includes(q))
      .sort((a, b) => a.name.localeCompare(b.name))
      .slice(0, 80);
    out.push(`<section class="map-find" data-key="find"><input class="map-search" data-map-search data-keep type="search" placeholder="Find a place you know" aria-label="Find a place" />
      <ul class="map-list">${list
        .map((p) => `<li><button class="map-pick ${p.id === sel ? 'on' : ''}" data-map-node="${p.id}">${app.thingHtml(p.id)}${p.within ? `<small>${esc(p.within)}</small>` : ''}</button></li>`)
        .join('')}</ul></section>`);
    return out.join('');
  }

  render() {
    if (!this.data || this.el.hidden) return;
    morph(
      this.el,
      `<div class="map-panel" role="dialog" aria-label="Map">
        <header class="map-head"><h2>${icon('mdi:map')}Map</h2><span class="grow"></span>
          <button class="btn small" data-map-zoom="1.25" aria-label="Zoom in">${icon('mdi:plus')}</button>
          <button class="btn small" data-map-zoom="0.8" aria-label="Zoom out">${icon('mdi:minus')}</button>
          <button class="btn small" data-map-fit>Whole map</button>
          <button class="btn small" data-map-close>${icon('mdi:close')}Close</button></header>
        <div class="map-body"><div class="map-stage">${this.stageHtml()}</div><aside class="map-side">${this.sideHtml()}</aside></div>
      </div>`,
    );
  }

  click(ev) {
    const t = ev.target;
    const on = (sel) => t.closest(sel);
    let el;
    if (this.panned) {
      this.panned = false;
      return;
    }
    if (on('[data-map-close]')) return this.close();
    if (on('[data-map-fit]')) {
      this.fit();
      return this.render();
    }
    if ((el = on('[data-map-zoom]'))) return this.zoomAt(Number(el.getAttribute('data-map-zoom')));
    if ((el = on('[data-map-open]'))) {
      const id = Number(el.getAttribute('data-map-open'));
      if (this.opened.has(id)) this.opened.delete(id);
      else this.opened.add(id);
      this.relayout();
      this.fit();
      return this.render();
    }
    if ((el = on('[data-map-go]'))) {
      const id = Number(el.getAttribute('data-map-go'));
      this.close();
      return this.app.perform({ action: 'base:go', targets: [id], refs: [], params: null });
    }
    if ((el = on('[data-map-node]'))) {
      ev.preventDefault();
      ev.stopPropagation();
      this.selected = Number(el.getAttribute('data-map-node'));
      return this.render();
    }
  }

  zoomAt(f, cx = null, cy = null) {
    const box = this.el.querySelector('.map-stage').getBoundingClientRect();
    const x = cx ?? box.width / 2;
    const y = cy ?? box.height / 2;
    const k = Math.min(4, Math.max(0.1, this.view.k * f));
    const r = k / this.view.k;
    this.view = { k, x: x - (x - this.view.x) * r, y: y - (y - this.view.y) * r };
    this.render();
  }

  wheel(ev) {
    const stage = ev.target.closest('.map-stage');
    if (!stage) return;
    ev.preventDefault();
    const box = stage.getBoundingClientRect();
    this.zoomAt(Math.exp(-ev.deltaY * 0.0015), ev.clientX - box.left, ev.clientY - box.top);
  }

  down(ev) {
    if (!ev.target.closest('.map-stage') || ev.target.closest('.map-node, .map-region')) return;
    this.pointers.set(ev.pointerId, { x: ev.clientX, y: ev.clientY });
    ev.target.setPointerCapture?.(ev.pointerId);
    this.panned = false;
  }

  move(ev) {
    const p = this.pointers.get(ev.pointerId);
    if (!p) return;
    if (this.pointers.size === 2) {
      const [a, b] = [...this.pointers.values()];
      const before = Math.hypot(a.x - b.x, a.y - b.y);
      p.x = ev.clientX;
      p.y = ev.clientY;
      const [c, d] = [...this.pointers.values()];
      const after = Math.hypot(c.x - d.x, c.y - d.y);
      const box = this.el.querySelector('.map-stage').getBoundingClientRect();
      if (before > 0) this.zoomAt(after / before, (c.x + d.x) / 2 - box.left, (c.y + d.y) / 2 - box.top);
      this.panned = true;
      return;
    }
    const dx = ev.clientX - p.x;
    const dy = ev.clientY - p.y;
    if (Math.abs(dx) + Math.abs(dy) > 2) this.panned = true;
    p.x = ev.clientX;
    p.y = ev.clientY;
    this.view.x += dx;
    this.view.y += dy;
    const canvas = this.el.querySelector('.map-canvas');
    if (canvas) canvas.style.transform = `translate(${this.view.x}px,${this.view.y}px) scale(${this.view.k})`;
  }

  up(ev) {
    this.pointers.delete(ev.pointerId);
  }
}
