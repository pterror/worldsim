// The first-person views: the top bar (time, what you are doing, time controls), yourself, where you are,
// and what calls for your attention. Each returns HTML for its panel; panels are patched in place.

import {
  esc,
  entLink,
  fmtClock,
  fmtDate,
  fmtDur,
  partOfDay,
  ago,
  gauge,
  levelView,
  valueView,
  compLabel,
  nsOf,
  apparentAge,
} from './present.js';
import { isLevel, defLabel } from "./world.js";
import { requestPhrase, refusalText, paramParts, contentEnts } from "./compose.js";

/** Components the first-person views present in their own way; everything else is shown generically. */
const PRESENTED = new Set([
  'base:Agent',
  'base:Person',
  'base:External',
  'base:AwaitingInput',
  'base:PersonName',
  'base:Born',
  'base:Body',
  'base:Doing',
  'base:Member',
  'needs:Needs',
]);

const WALK_M_S = 1.4;
const SAID_FRESH_MS = 60 * 60_000;

export function topbar(app) {
  const w = app.world;
  const me = w.get(w.player);
  const doing = app.doing();
  const busy = !!doing;
  let act = '<span class="idle">idle — your move</span>';
  if (doing) act = `${doingView(app, doing)}`;
  const delta = app.lastTurn
    ? `<span class="turn" title="${esc(app.lastTurn.why)}">+${esc(fmtDur(app.lastTurn.ms))}${app.lastTurn.why ? ` · ${esc(app.lastTurn.why)}` : ''}</span>`
    : '';
  const waits = [5, 15, 60, 240, 480]
    .map((m) => `<button class="tbtn" data-wait="${m}" title="Wait ${fmtDur(m * 60_000)}; anyone addressing you wakes you">${esc(fmtDur(m * 60_000).replace(' ', ''))}</button>`)
    .join('');
  return `
    <div class="tb-time" title="${esc(w.nowIso)}">
      <span class="clock">${fmtClock(w.now)}</span>
      <span class="date">${fmtDate(w.now)} · ${partOfDay(w.now)}</span>
      ${delta}
    </div>
    <div class="tb-me">${me ? `<b>${esc(w.name(me))}</b>` : ''}</div>
    <div class="tb-doing">${act}</div>
    <div class="tb-time-ctl">
      <button class="tbtn primary" data-continue ${busy ? '' : 'disabled'} title="Run until you must act again (Space)">▶ Continue</button>
      <span class="lbl">wait</span>${waits}
      <input class="tb-custom" data-keep placeholder="2h30" title="Wait a chosen time: 45, 2h, 1h30" />
    </div>
    <div class="tb-right">
      <span class="conn ${esc(app.status)}" title="connection: ${esc(app.status)}">●</span>
      <button class="tbtn insp-toggle ${app.inspector.open ? 'on' : ''}" data-inspector title="Omniscient inspector (I)">Inspector</button>
    </div>`;
}

export function doingView(app, d) {
  const w = app.world;
  const span = Math.max(1, d.step_ends - d.step_started);
  const frac = (w.now - d.step_started) / span;
  const left = d.step_ends - w.now;
  const step = d.step > 0 ? ` <small>step ${d.step + 1}</small>` : '';
  return `<span class="doing">${requestPhrase(app, d.request)}${step}
    ${gauge(frac)}<small class="left">${left > 0 ? `${fmtDur(left)} left${d.step > 0 || d.request.action === 'base:go' ? ' in this step' : ''}` : 'finishing'}</small></span>`;
}

// ----- you ---------------------------------------------------------------------------------------------

export function selfView(app) {
  const w = app.world;
  const me = w.get(w.player);
  if (!me) return '';
  const age = w.ageYears(me);
  const parts = [];
  parts.push(`<header class="ph"><h2>${esc(w.name(me))}</h2><span class="sub">${age !== undefined ? `${age} years` : ''}</span></header>`);

  const gauges = levelRows(app, me);
  if (gauges) parts.push(`<section class="blk"><h3>State</h3>${gauges}</section>`);

  const lately = latelyView(app, w.player);
  if (lately) parts.push(`<section class="blk"><h3>Lately</h3>${lately}</section>`);

  const self = app.visibleOf(me);
  if (self) parts.push(`<section class="blk"><h3>As you are</h3>${self}</section>`);

  parts.push(carriedSections(app));

  parts.push(bodyView(app, me));

  // Every mod's raw state of the player, folded: the sections above are how the player knows themselves.
  const other = genericComponents(app, me, (n) => !PRESENTED.has(n) && !levelOnly(me.components[n]), true);
  if (other) parts.push(`<details class="rawstate"><summary>Everything else</summary>${other}</details>`);
  return parts.join('');
}

function levelOnly(v) {
  if (isLevel(v)) return true;
  if (!v || typeof v !== 'object' || Array.isArray(v)) return false;
  const vals = Object.entries(v);
  return vals.length > 0 && vals.every(([, x]) => isLevel(x));
}

/** Every Level held directly by a component of `e` (a needs record, a mood), as labelled gauges. */
function levelRows(app, e) {
  const w = app.world;
  const rows = [];
  for (const [name, v] of Object.entries(e.components)) {
    if (isLevel(v)) rows.push([compLabel(name), v, name]);
    else if (v && typeof v === 'object' && !Array.isArray(v)) {
      for (const [k, x] of Object.entries(v)) if (isLevel(x)) rows.push([fieldLabel(k), x, name]);
    }
  }
  if (!rows.length) return '';
  return `<table class="gauges">${rows
    .map(
      ([label, l, comp]) =>
        `<tr data-key="${esc(comp + label)}"><th title="${esc(comp)}">${esc(label)}</th><td>${levelView(l, w.now, toneFor(comp))}</td></tr>`,
    )
    .join('')}</table>`;
}

/** How to colour a level: needs are bad when high; anything else is neutral. */
function toneFor(comp) {
  return comp === 'needs:Needs' ? 'need' : 'plain';
}

/**
 * What the player has on them, in sections: things a mod labels as more than carried (`clothing:worn`) under
 * that label, the rest as carried.
 */
function carriedSections(app) {
  const w = app.world;
  const labelOf = new Map();
  for (const r of app.referents) {
    const special = r.labels.find((l) => !l.startsWith('base:'));
    if (special) labelOf.set(r.id, special);
  }
  const mine = app.contentsOf(w.player);
  const sections = new Map();
  for (const id of mine) {
    const l = labelOf.get(id);
    if (l) sections.set(l, true);
  }
  const out = [];
  for (const l of sections.keys()) {
    const tree = thingTree(app, w.player, 0, (id) => labelOf.get(id) === l);
    out.push(`<section class="blk"><h3>${esc(labelTitle(l))}</h3>${tree}</section>`);
  }
  const rest = thingTree(app, w.player, 0, (id) => !labelOf.has(id));
  out.push(`<section class="blk"><h3>Carrying</h3>${rest || '<p class="none">nothing</p>'}</section>`);
  return out.join('');
}

/** `clothing:worn` → "Worn". */
function labelTitle(label) {
  const name = (label.split(':')[1] || label).replace(/_/g, ' ');
  return name.charAt(0).toUpperCase() + name.slice(1);
}

function bodyView(app, me) {
  const w = app.world;
  const body = w.comp(me, 'base:Body');
  if (!body) return '';
  const plan = w.get(body.plan);
  const planParts = (plan && w.comp(plan, 'base:BodyPlan')?.parts) || [];
  const notable = [];
  const rows = [];
  for (const id of body.parts) {
    const p = w.get(id);
    if (!p) continue;
    const bp = w.comp(p, 'base:BodyPart');
    const key = planParts[bp?.index]?.key || `#${id}`;
    // What this person's part has of its own; what every part of its kind shares is not news.
    const fromKind = new Set(p.inherited || []);
    const extra = Object.keys(p.components).filter((n) => n !== "base:BodyPart" && !fromKind.has(n));
    if (extra.length) notable.push({ id, key, extra, p });
    rows.push({ id, key, extra: extra.length });
  }
  const notableHtml = notable.length
    ? notable
        .map(
          (n) =>
            `<div class="part" data-key="${n.id}"><b>${esc(n.key.replace(/_/g, ' '))}</b>${n.extra
              .map((c) => `<div class="pc"><span class="cn">${esc(compLabel(c))}</span>${valueView(w, c, n.p.components[c])}</div>`)
              .join('')}</div>`,
        )
        .join('')
    : '<p class="none">nothing out of the ordinary</p>';
  return `<section class="blk"><h3>Body <small>${esc(plan ? w.name(plan) : '')}</small></h3>${notableHtml}
    <details class="parts"><summary>${rows.length} parts</summary><p class="partlist">${rows
      .map((r) => `<a class="ent" data-ent="${r.id}" href="#">${esc(r.key.replace(/_/g, ' '))}</a>`)
      .join(' · ')}</p></details></section>`;
}

/**
 * Components of `e` selected by `keep`, grouped by the mod that owns them. With `withoutLevels`, the Levels a
 * component holds directly are left out (the State gauges show them).
 */
export function genericComponents(app, e, keep, withoutLevels = false) {
  const w = app.world;
  const byNs = new Map();
  for (const name of Object.keys(e.components).sort()) {
    if (!keep(name)) continue;
    const ns = nsOf(name);
    if (!byNs.has(ns)) byNs.set(ns, []);
    byNs.get(ns).push(name);
  }
  if (!byNs.size) return '';
  let out = '';
  for (const [ns, names] of byNs) {
    const tags = names.filter((n) => e.components[n] === true);
    const comps = names.filter((n) => e.components[n] !== true);
    out += `<section class="blk ns" data-key="ns-${esc(ns)}"><h3>${esc(ns)}</h3>`;
    if (tags.length) out += `<p class="tags">${tags.map((t) => `<span class="tag" title="${esc(t)}">${esc(compLabel(t))}</span>`).join('')}</p>`;
    for (const n of comps) {
      let v = e.components[n];
      if (withoutLevels && v && typeof v === "object" && !Array.isArray(v)) {
        v = Object.fromEntries(Object.entries(v).filter(([, x]) => !isLevel(x)));
      }
      out += `<div class="comp" data-key="${esc(n)}"><span class="cn" title="${esc(n)}">${esc(compLabel(n))}</span>${valueView(
        w,
        n,
        v,
      )}</div>`;
    }
    out += '</section>';
  }
  return out;
}

// ----- where you are ----------------------------------------------------------------------------------

export function hereView(app) {
  const w = app.world;
  const placeId = app.place;
  const place = w.get(placeId);
  if (!place) return '<p class="none">You are nowhere.</p>';
  const crumbs = app.placeChain
    .slice(1)
    .map((id) => entLink(w, id, 'crumb'))
    .join('<span class="sep"> › </span>');
  const people = app.here.filter((id) => w.isPerson(w.get(id)) && id !== w.player);
  const out = [];
  out.push(`<header class="ph"><h2>${entLink(w, placeId, 'place')}</h2><span class="sub">${crumbs ? `in ${crumbs}` : ''}</span></header>`);
  const placeOther = genericComponents(app, place, (n) => n !== 'base:Place' && n !== 'base:Name' && n !== 'base:Exits');
  if (placeOther) out.push(`<details class="placeinfo"><summary>about this place</summary>${placeOther}</details>`);

  out.push(`<section class="blk"><h3>People <small>${people.length}</small></h3>`);
  if (!people.length) out.push('<p class="none">No one else is here.</p>');
  out.push('<div class="people">');
  for (const id of people) out.push(personCard(app, id));
  out.push('</div></section>');

  const things = thingTree(app, placeId, 0, (id) => !w.isPerson(w.get(id)) && !w.has(w.get(id), 'base:Place'));
  out.push(`<section class="blk"><h3>Things</h3>${things || '<p class="none">Nothing to speak of.</p>'}</section>`);

  const gone = app.leftRecently.filter((l) => w.now - l.at < 30 * 60_000);
  if (gone.length) {
    out.push(
      `<section class="blk"><h3>Left recently</h3><ul class="left">${gone
        .map((l) => `<li data-key="${l.who}-${l.at}">${entLink(w, l.who)} → ${entLink(w, l.to)} <small>${ago(l.at, w.now)}</small></li>`)
        .join('')}</ul></section>`,
    );
  }
  return out.join('');
}

function personCard(app, id) {
  const w = app.world;
  const p = w.get(id);
  const age = w.ageYears(p);
  const d = w.comp(p, 'base:Doing');
  const seen = app.perceived.get(id) || {};
  const lines = [];
  lines.push(d ? doingView(app, d) : '<span class="idle">not doing anything in particular</span>');
  // What a mod says is more than held (clothes worn) is for its perception view to describe.
  const held = thingTree(app, id, 0, (x) => !app.labelled(x));
  if (held) lines.push(`<div class="held"><span class="lbl">holding</span>${held}</div>`);
  if (seen.said && w.now - seen.said.at < SAID_FRESH_MS) lines.push(`<div class="said">${utteranceView(app, seen.said.data, seen.said.at)}</div>`);
  const visible = app.visibleOf(p);
  if (visible) lines.push(`<div class="visible">${visible}</div>`);
  const arrived = seen.arrived && w.now - seen.arrived < 30 * 60_000 ? `<span class="badge">arrived ${ago(seen.arrived, w.now)}</span>` : '';
  return `<article class="person" data-key="p${id}">
    <header><a class="ent who" data-ent="${id}" href="#">${esc(w.name(p))}</a><span class="age">${esc(apparentAge(age))}</span>${arrived}
      <a class="insp" data-inspect="${id}" href="#" title="inspect (omniscient)">⌕</a></header>
    ${lines.join('')}
  </article>`;
}

/** Contents of `containerId` as a tree, with identical things grouped and counted. */
const FOLD_OVER = 3;

export function thingTree(app, containerId, depth, keep = () => true) {
  const w = app.world;
  const ids = app.contentsOf(containerId).filter(keep);
  if (!ids.length || depth > 4) return '';
  const groups = new Map();
  for (const id of ids) {
    const e = w.get(id);
    const inner = app.contentsOf(id);
    // Things with contents are listed one by one; identical empty things are grouped.
    const key = inner.length ? `#${id}` : groupKey(w, e);
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(id);
  }
  let out = '<ul class="things">';
  for (const [key, members] of groups) {
    const first = members[0];
    const e = w.get(first);
    const count = members.length > 1 ? `<span class="count">×${members.length}</span>` : '';
    const inner = thingTree(app, first, depth + 1);
    const facts = thingFacts(w, e);
    const link = `<a class="ent" data-ent="${first}" href="#">${esc(w.name(e))}</a>${count}${
      facts ? `<small class="facts">${facts}</small>` : ''
    }`;
    // A container with more than a few things in it is folded, so a kitchen reads as its fittings first.
    const n = app.contentsOf(first).length;
    out += n > FOLD_OVER
      ? `<li data-key="${esc(key)}"><details class="holds"><summary>${link} <small class="count-in">${n} things</small></summary>${inner}</details></li>`
      : `<li data-key="${esc(key)}">${link}${inner}</li>`;
  }
  return `${out}</ul>`;
}

function groupKey(w, e) {
  return `${w.name(e)}|${Object.keys(e.components).sort().join(',')}`;
}

/** What one can tell about a thing at a glance, from base properties. */
function thingFacts(w, e) {
  const bits = [];
  const mass = w.comp(e, 'base:Mass');
  if (mass) bits.push(massLabel(mass.mg));
  return bits.join(' · ');
}

function massLabel(mg) {
  if (mg >= 1_000_000) return `${(mg / 1_000_000).toFixed(mg >= 10_000_000 ? 0 : 1)} kg`;
  return `${Math.round(mg / 1000)} g`;
}

// ----- attention --------------------------------------------------------------------------------------

export function utteranceView(app, u, at) {
  const w = app.world;
  const me = w.player;
  const to = (u.to || []).map((t) => (t === me ? '<b class="you">you</b>' : entLink(w, t))).join(', ');
  const req = { action: "base:speak", targets: u.to, refs: u.about, params: u.params };
  const inContent = contentEnts(app, req);
  const about = (u.about || []).filter((a) => !inContent.has(a)).map((a) => entLink(w, a)).join(", ");
  const extra = paramParts(app, req);
  return `<span class="utt">${u.speaker === me ? '<b class="you">You</b>' : entLink(w, u.speaker)}
    <span class="act">${esc(defLabel(u.act))}</span>${to ? ` → ${to}` : ''}${about ? ` <i>about</i> ${about}` : ''}${extra
      .map(([k, v]) => ` ${k ? `<i>${esc(k)}</i> ` : ""}${esc(v)}`)
      .join('')} <small>${ago(at, w.now)}</small></span>`;
}

export function asideView(app) {
  const w = app.world;
  const out = [];
  if (app.notice) {
    out.push(`<section class="blk notice ${esc(app.notice.kind)}"><p>${esc(app.notice.text)}</p></section>`);
  }
  const addressed = app.addressed;
  if (addressed.length) {
    out.push(
      `<section class="blk addressed"><h3>Spoken to you <small>${addressed.length}</small></h3><ul>${addressed
        .map(
          (a, i) => `<li data-key="${a.speaker}-${a.at}">${utteranceView(app, a, a.at)}
            <span class="acts"><button class="sbtn" data-reply="${i}" title="answer them">reply</button><button class="sbtn ghost" data-dismiss="${i}" title="dismiss">×</button></span></li>`,
        )
        .join('')}</ul></section>`,
    );
  }

  const place = w.get(app.place);
  const exits = (place && w.comp(place, 'base:Exits')?.list) || [];
  out.push(
    `<section class="blk"><h3>Ways out</h3>${
      exits.length
        ? `<table class="exits">${[...exits]
            .sort((a, b) => a.distance_m - b.distance_m)
            .map(
              (x) => `<tr data-key="x${x.to}"><td>${entLink(w, x.to)}</td><td class="num">${x.distance_m} m</td><td class="num dim">${fmtDur(
                (x.distance_m / WALK_M_S) * 1000,
              )}</td><td><button class="sbtn" data-go="${x.to}" title="go there now">go</button></td></tr>`,
            )
            .join('')}</table>`
        : '<p class="none">No way out.</p>'
    }</section>`,
  );

  out.push(
    `<section class="blk"><h3>Ideas <small title="what an NPC in your place would consider; you can do anything">suggestions</small></h3>${
      app.options.length
        ? `<ul class="opts">${app.options
            .map(
              (o, i) => `<li data-key="o${i}-${esc(JSON.stringify(o))}"><span class="opt" data-opt="${i}" title="load into the composer">${requestPhrase(app, o)}</span>
                <button class="sbtn" data-optdo="${i}" title="do it now">do</button></li>`,
            )
            .join('')}</ul>`
        : '<p class="none">none</p>'
    }</section>`,
  );
  return out.join('');
}

export function refusalNotice(r) {
  return { kind: 'refused', text: `Refused — ${refusalText(r)}` };
}

/** What `id` last did and said, from signals, as facts with their age. */
function latelyView(app, id) {
  const w = app.world;
  const seen = w.seen.get(id);
  if (!seen) return '';
  const rows = [];
  if (seen.action) {
    const outcome = outcomeLabel(seen.action.name);
    rows.push(`<dt>${esc(outcome)}</dt><dd>${requestPhrase(app, seen.action.data.request)} <small>${ago(seen.action.at, w.now)}</small>${
      seen.action.data.refusal ? ` <small class="bad">${esc(refusalText(seen.action.data.refusal))}</small>` : ''
    }</dd>`);
  }
  if (seen.said) rows.push(`<dt>said</dt><dd>${utteranceView(app, seen.said.data, seen.said.at)}</dd>`);
  return rows.length ? `<dl class="kv lately">${rows.join('')}</dl>` : '';
}

const OUTCOMES = {
  'base:ActionStarted': 'started',
  'base:ActionCompleted': 'done',
  'base:ActionFailed': 'failed',
  'base:ActionInterrupted': 'cut short',
};

/** How an action signal reads as the state of that action. */
export function outcomeLabel(signal) {
  return OUTCOMES[signal] || defLabel(signal);
}

const UNIT_SUFFIXES = new Set(['ml', 'l', 'g', 'kg', 'mg', 'ug', 'mm', 'cm', 'm', 'c', 'h', 'min', 's', 'ms', 'pct', 'kcal']);

/** A field name as a label, with a trailing unit set apart: `bladder_ml` → "bladder (ml)". */
function fieldLabel(key) {
  const words = key.split('_');
  const last = words[words.length - 1];
  if (words.length > 1 && UNIT_SUFFIXES.has(last)) return `${words.slice(0, -1).join(' ')} (${last === 'c' ? '°C' : last})`;
  return words.join(' ');
}
