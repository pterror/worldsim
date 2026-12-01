// Formatting, and the generic presentation of any component value, so that state from mods this client has
// never heard of still reads well: Levels as gauges, times as times, entity references as links, records
// as compact key/value grids, uniform lists as tables.

import { defLabel, isLevel, levelAt } from './world.js';

export function esc(s) {
  return String(s)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

const DAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

export function fmtClock(ms) {
  const d = new Date(ms);
  return `${String(d.getUTCHours()).padStart(2, '0')}:${String(d.getUTCMinutes()).padStart(2, '0')}`;
}

export function fmtDate(ms) {
  const d = new Date(ms);
  return `${DAYS[d.getUTCDay()]} ${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]} ${d.getUTCFullYear()}`;
}

export function partOfDay(ms) {
  const h = new Date(ms).getUTCHours();
  if (h < 5) return 'night';
  if (h < 12) return 'morning';
  if (h < 17) return 'afternoon';
  if (h < 21) return 'evening';
  return 'night';
}

export function fmtDur(ms) {
  if (ms < 0) ms = -ms;
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s} s`;
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  if (h < 48) return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
  const d = Math.floor(h / 24);
  return h % 24 ? `${d} d ${h % 24} h` : `${d} d`;
}

export function ago(at, now) {
  const d = now - at;
  if (d < 30_000) return 'just now';
  return `${fmtDur(d)} ago`;
}

/** When an absolute time is, relative to now, for display. */
export function when(at, now) {
  if (Math.abs(at - now) < 30_000) return "now";
  if (Math.abs(at - now) > 2 * 86_400_000) return fmtDate(at);
  return at < now ? `${fmtDur(now - at)} ago` : `in ${fmtDur(at - now)}`;
}

export function entLink(world, id, cls = '') {
  const e = world.get(id);
  const label = e ? world.name(e) : `#${id}`;
  return `<a class="ent ${cls}" data-ent="${id}" href="#" title="#${id}">${esc(label)}</a>`;
}

/**
 * A horizontal gauge. `frac` in [0, 1]. `tone` picks the colour ramp: 'need' (low is good, high is bad),
 * 'plain' (neutral).
 */
export function gauge(frac, tone = 'plain', label = '') {
  const f = Math.max(0, Math.min(1, frac));
  const pct = (f * 100).toFixed(1);
  const level = tone === 'need' ? (f < 0.4 ? 'ok' : f < 0.65 ? 'warn' : f < 0.85 ? 'bad' : 'crit') : 'plain';
  return `<span class="gauge g-${level}" title="${esc(label)}"><span class="fill" style="width:${pct}%"></span></span>`;
}

export function rateArrow(perHour) {
  if (Math.abs(perHour) < 1e-6) return '<span class="rate flat" title="steady">→</span>';
  const up = perHour > 0;
  const fast = Math.abs(perHour) > 0.25;
  return `<span class="rate ${up ? 'up' : 'down'}" title="${perHour > 0 ? '+' : ''}${perHour.toFixed(3)}/h">${
    up ? (fast ? '⇈' : '↑') : fast ? '⇊' : '↓'
  }</span>`;
}

/** A Level, read at `now`: gauge, value, rate, and when it reaches its bounds. */
export function levelView(l, now, tone = 'plain') {
  const v = levelAt(l, now);
  const span = l.max - l.min || 1;
  const frac = (v - l.min) / span;
  let eta = '';
  if (l.per_hour > 0 && v < l.max) eta = `→${fmtNum(l.max)} in ${fmtShort(((l.max - v) / l.per_hour) * 3_600_000)}`;
  else if (l.per_hour < 0 && v > l.min) eta = `→${fmtNum(l.min)} in ${fmtShort(((v - l.min) / -l.per_hour) * 3_600_000)}`;
  return `<span class="level">${gauge(frac, tone)}<span class="num">${fmtNum(v)}</span>${rateArrow(
    l.per_hour,
  )}${eta ? `<span class="eta">${eta}</span>` : ''}</span>`;
}

export function fmtNum(v) {
  if (Number.isInteger(v)) return String(v);
  const a = Math.abs(v);
  if (a >= 100) return v.toFixed(0);
  if (a >= 10) return v.toFixed(1);
  return v.toFixed(2);
}

/** Fields of base components that hold entities, by component name and field path (`*` = any index). */
const ENTITY_FIELDS = {
  'base:Body': ['plan', 'parts.*'],
  'base:BodyPart': ['owner', 'parent'],
  'base:BodyPlan': ['parts.*.kind'],
  'base:Exits': ['list.*.to'],
  'base:Doing': ['request.targets.*', 'request.refs.*'],
  'base:Stock': ['items.*.kind'],
};

const TIME_KEY = /(^at$|_at$|^since$|^until$|started$|_ends$|^born$|^due$)/;

function isTimeField(key, v) {
  return typeof v === 'number' && TIME_KEY.test(key) && v > 1e11 && v < 1e13;
}

function pathMatches(pattern, path) {
  const p = pattern.split('.');
  if (p.length !== path.length) return false;
  return p.every((seg, i) => seg === '*' || seg === String(path[i]));
}

/** Renders any JSON value from component `comp` as compact HTML. */
export function valueView(world, comp, v, path = [], depth = 0) {
  const refs = ENTITY_FIELDS[comp] || [];
  const isRef = refs.some((p) => pathMatches(p, path));
  const key = path.length ? String(path[path.length - 1]) : '';
  if (v === null || v === undefined) return '<span class="nil">—</span>';
  if (typeof v === 'number') {
    if (isRef) return entLink(world, v);
    if (isTimeField(key, v)) return `<span class="time" title="${new Date(v).toISOString()}">${when(v, world.now)}</span>`;
    return `<span class="num">${fmtNum(v)}</span>`;
  }
  if (typeof v === 'boolean') return `<span class="bool ${v}">${v ? 'yes' : 'no'}</span>`;
  if (typeof v === 'string') {
    if (/^[a-z_]+:[\w/.-]+$/.test(v)) return `<span class="defid" title="${esc(v)}">${esc(defLabel(v))}</span>`;
    return `<span class="str">${esc(v)}</span>`;
  }
  if (isLevel(v)) return levelView(v, world.now);
  if (Array.isArray(v)) {
    if (v.length === 0) return '<span class="nil">none</span>';
    if (v.every((x) => x === null || typeof x !== 'object')) {
      return `<span class="list">${v.map((x, i) => valueView(world, comp, x, [...path, i], depth + 1)).join('<span class="sep">, </span>')}</span>`;
    }
    const keys = uniformKeys(v);
    if (keys && keys.length <= 6) {
      const head = keys.map((k) => `<th>${esc(k.replace(/_/g, ' '))}</th>`).join('');
      const rows = v
        .map(
          (row, i) =>
            `<tr>${keys.map((k) => `<td>${valueView(world, comp, row[k], [...path, i, k], depth + 1)}</td>`).join('')}</tr>`,
        )
        .join('');
      return `<table class="vt"><thead><tr>${head}</tr></thead><tbody>${rows}</tbody></table>`;
    }
    return `<ol class="vlist">${v.map((x, i) => `<li>${valueView(world, comp, x, [...path, i], depth + 1)}</li>`).join('')}</ol>`;
  }
  const entries = Object.entries(v);
  if (entries.length === 0) return '<span class="nil">—</span>';
  return `<dl class="kv">${entries
    .map(
      ([k, x]) =>
        `<dt>${esc(k.replace(/_/g, ' '))}</dt><dd>${valueView(world, comp, x, [...path, k], depth + 1)}</dd>`,
    )
    .join('')}</dl>`;
}

function uniformKeys(arr) {
  if (!arr.every((x) => x && typeof x === 'object' && !Array.isArray(x) && !isLevel(x))) return null;
  const keys = Object.keys(arr[0]);
  for (const x of arr) {
    const k = Object.keys(x);
    if (k.length !== keys.length || !k.every((y) => keys.includes(y))) return null;
  }
  return keys;
}

/** `needs:Needs` → `Needs`; the namespace is shown separately. */
export function compLabel(name) {
  const i = name.indexOf(':');
  return (i >= 0 ? name.slice(i + 1) : name).replace(/([a-z])([A-Z])/g, '$1 $2');
}

export function nsOf(name) {
  const i = name.indexOf(':');
  return i >= 0 ? name.slice(0, i) : '';
}

/** A first-person estimate of someone's age, as one would judge it by looking. */
export function apparentAge(years) {
  if (years === undefined) return '';
  if (years < 1) return 'baby';
  if (years < 4) return 'toddler';
  if (years < 13) return `child, ~${years}`;
  if (years < 18) return 'teenager';
  if (years < 20) return 'late teens';
  const decade = Math.floor(years / 10) * 10;
  const r = years % 10;
  return `${r < 4 ? 'early' : r < 7 ? 'mid' : 'late'} ${decade}s`;
}

/** A compact duration for tight columns: `45m`, `3h51m`, `2d4h`. */
export function fmtShort(ms) {
  const m = Math.round(Math.abs(ms) / 60_000);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  if (h < 48) return m % 60 ? `${h}h${String(m % 60).padStart(2, '0')}m` : `${h}h`;
  const d = Math.floor(h / 24);
  return h % 24 ? `${d}d${h % 24}h` : `${d}d`;
}
