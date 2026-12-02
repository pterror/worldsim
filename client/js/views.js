// The first-person views: the top bar (time, what you are doing, time controls), you (how you feel, what you
// have with you, what you are wearing) and where you are (the place, its ways out, the people there and what
// is around). Each returns HTML for its region; regions are patched in place.
//
// Everything shown is what the player perceives and knows (percepts), in their terms. Every thing reads the
// same way wherever it appears: its icon in its colour and its name, then what one takes in at a glance
// (`glance` facts) as a quiet line after it. Prose and what one sees on looking closer (`detail` facts) are a
// hover or a closer look away. A section with nothing in it is not shown.

import { esc, fmtClock, fmtDate, fmtDur, partOfDay, ago } from './present.js';
import { defLabel } from './world.js';
import { requestPhrase, refusalText, paramParts, contentEnts, verbLabel, offerVerb } from './compose.js';
import { icon } from './icons.js';
import { rich, plain } from './rich.js';

const WALK_M_S = 1.4;
const SAID_FRESH_MS = 60 * 60_000;
const ARRIVED_FRESH_MS = 30 * 60_000;
/** Ways out nearer than this are just through a door: their walk is not worth a number. */
const WALK_SHOWN_MS = 60_000;
/** Facts about what one has on one that the You panel shows in its own sections. */
const CARRY_SUMMARY = new Set(['base:carrying', 'base:inside']);

// ----- things, wherever they appear ----------------------------------------------------------------------

/** Something as the player names it: icon in its colour, then its name, as a link that acts on it. */
export function ref(app, id, cls = '') {
  return `<a class="ent ${cls}" data-ent="${id}" href="#" data-tip="${esc(app.tipOf(id))}">${app.thingHtml(id)}</a>`;
}

/** Glance facts that read on their own (no label), as one quiet line: "4 portions · spoiled: it smells off". */
export function glanceLine(facts) {
  const parts = facts.filter((f) => f.weight === 'glance' && !f.label).map((f) => `<span class="g">${rich(f.value)}</span>`);
  return parts.length ? `<span class="glance">${parts.join('<span class="dot">·</span>')}</span>` : '';
}

/** Glance facts with a label, a line each: "wearing a black cardigan and …". */
export function labelledLines(facts) {
  return facts
    .filter((f) => f.weight === 'glance' && f.label)
    .map((f) => `<div class="fline"><span class="fk">${esc(f.label)}</span> ${rich(f.value)}</div>`)
    .join('');
}

/** Facts as a list of label and value. */
export function factList(facts) {
  if (!facts.length) return '';
  return `<dl class="kv">${facts
    .map((f) => (f.label ? `<dt>${esc(f.label)}</dt><dd>${rich(f.value)}</dd>` : `<dd class="whole">${rich(f.value)}</dd>`))
    .join('')}</dl>`;
}

/** What the player knows is inside `id`. */
export function knownInside(app, id) {
  const p = app.percept(id);
  if (!p || (p.access !== 'known' && p.access !== 'seen')) return [];
  return app.contentsOf(id);
}

/** Identical things side by side are one entry with a count: which sandwich is not a choice. */
function sameKey(app, id) {
  const p = app.percept(id);
  if (!p || knownInside(app, id).length) return `#${id}`;
  return JSON.stringify([p.name, p.icon, p.color, p.facts, p.group?.key]);
}

function bunch(app, ids) {
  const groups = new Map();
  for (const id of ids) {
    const k = sameKey(app, id);
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k).push(id);
  }
  return [...groups.values()];
}

/** One thing (or a bunch of identical ones) as a row: reference, count, glance line. */
function thingRow(app, members, extra = '') {
  const id = members[0];
  const p = app.percept(id);
  const count = members.length > 1 ? `<span class="count">×${members.length}</span>` : '';
  const facts = p ? p.facts : [];
  return `<div class="row" data-key="r${id}">${ref(app, id)}${count}${glanceLine(facts)}${extra}${labelledLines(facts)}</div>`;
}

/**
 * Things side by side, as the player would sort them: by the group their percepts give (a wardrobe's tops
 * apart from its trousers), ungrouped things first; containers whose contents the player knows as boxes with
 * their contents, the rest as rows.
 */
export function listing(app, ids, depth = 0) {
  if (!ids.length) return '';
  const loose = [];
  const groups = new Map();
  for (const id of ids) {
    const g = app.percept(id)?.group;
    if (!g) loose.push(id);
    else {
      if (!groups.has(g.key)) groups.set(g.key, { ...g, ids: [] });
      groups.get(g.key).ids.push(id);
    }
  }
  const block = (list) => {
    const boxes = list.filter((id) => knownInside(app, id).length);
    const rows = bunch(app, list.filter((id) => !knownInside(app, id).length));
    return `${rows.length ? `<div class="rows">${rows.map((m) => thingRow(app, m)).join('')}</div>` : ''}${boxes
      .map((id) => containerBox(app, id, depth))
      .join('')}`;
  };
  let out = block(loose);
  for (const g of [...groups.values()].sort((a, b) => a.order - b.order)) {
    out += `<div class="tgroup" data-key="g${esc(g.key)}"><h4>${icon(g.icon)}${esc(g.label)}</h4>${block(g.ids)}</div>`;
  }
  return out;
}

/**
 * A container whose contents the player knows. What they see into (an open cupboard, a shop's shelves) shows
 * whole; what they only remember (a closed fridge) shows as one line naming what is in it, until opened out.
 */
function containerBox(app, id, depth) {
  const inside = knownInside(app, id);
  const p = app.percept(id);
  const seen = p.access === 'seen';
  const open = app.expanded.has(id) ? app.expanded.get(id) : seen;
  const names = bunch(app, inside)
    .map((m) => {
      const q = app.percept(m[0]);
      return `${q ? esc(plain(q.name)) : 'something'}${m.length > 1 ? ` ×${m.length}` : ''}`;
    })
    .join(', ');
  const toggle = `<button class="expand" data-expand="${id}" aria-expanded="${open}" title="${open ? 'Show less' : 'Show everything in it'}">${
    open ? '▾' : '▸'
  }</button>`;
  // Getting at what is inside is what a container is for: what a click on it does is a button on it.
  const first = app.boxOffers.get(id);
  const act = first ? offerVerb(app, first) : null;
  const button = act ? `<button class="btn small" data-primary="${id}">${icon(act.icon)}<span class="vl">${esc(act.label)}</span></button>` : '';
  const head = `<div class="box-head">${toggle}${ref(app, id)}${glanceLine(p.facts)}<span class="grow"></span>${button}<a class="dots" data-card="${id}" href="#" title="Look closer">⋯</a></div>`;
  const body = open
    ? `<div class="box-body">${listing(app, inside, depth + 1)}</div>`
    : `<div class="box-peek ${seen ? '' : 'remembered'}" data-expand="${id}">${names}</div>`;
  return `<section class="box ${seen ? 'seen' : 'known'}" data-key="b${id}">${head}${body}</section>`;
}

// ----- the top bar ----------------------------------------------------------------------------------------

const WAITS = [5, 15, 60, 240, 480];

export function topbar(app) {
  const w = app.world;
  const doing = app.doing();
  const waits = WAITS.map(
    (m) => `<button class="seg" data-wait="${m}" title="Wait ${fmtDur(m * 60_000)}; anyone talking to you interrupts">${esc(
      fmtDur(m * 60_000).replace(' ', ''),
    )}</button>`,
  ).join('');
  return `
    <div class="tb-time" title="${esc(fmtDate(w.now))}">
      <span class="clock">${fmtClock(w.now)}</span>
      <span class="date">${fmtDate(w.now)}<br>${partOfDay(w.now)}</span>
    </div>
    <div class="tb-doing">${doing ? doingView(app, doing, true) : '<span class="idle">Not doing anything</span>'}</div>
    ${doing ? `<button class="btn primary" data-continue title="Carry on until it is done or something needs you (Space)">${icon('mdi:play')}Carry on</button>` : ''}
    <div class="tb-wait" role="group" aria-label="Wait">
      <span class="lbl">Wait</span>${waits}<input class="seg custom" data-keep placeholder="2h30" title="Wait a chosen time: 45, 2h, 1h30" />
    </div>
    <div class="tb-right">
      <span class="conn ${esc(app.status)}" title="Connection: ${esc(app.status)}"></span>
      <button class="btn ghost insp-toggle ${app.inspector.open ? 'on' : ''}" data-inspector title="The omniscient inspector, for judging the simulation (I)">Inspector</button>
    </div>`;
}

/** What someone is doing, in words, with how far along the current step is. */
export function doingView(app, d, withLeft = false) {
  const w = app.world;
  const span = Math.max(1, d.step_ends - d.step_started);
  const frac = Math.max(0, Math.min(1, (w.now - d.step_started) / span));
  const left = d.step_ends - w.now;
  return `<span class="doing"><span class="what">${requestPhrase(app, d.request)}</span><span class="progress" aria-hidden="true"><span style="width:${(
    frac * 100
  ).toFixed(1)}%"></span></span>${withLeft && left > 0 ? `<span class="left">${esc(fmtDur(left))} left</span>` : ''}</span>`;
}

// ----- you -------------------------------------------------------------------------------------------------

export function youView(app) {
  const w = app.world;
  const me = w.get(w.player);
  if (!me) return '';
  const p = app.percept(w.player);
  const out = [
    `<header class="you-head"><a class="ent you-name" data-card="${w.player}" href="#" title="Look at yourself: how you look, your past">${esc(
      w.name(me),
    )}</a><a class="dots" data-card="${w.player}" href="#" title="Look at yourself">⋯</a></header>`,
  ];
  if (p) {
    const felt = p.facts.filter((f) => f.weight === 'glance' && !CARRY_SUMMARY.has(f.key));
    if (felt.length)
      out.push(
        `<section class="sec feel" aria-label="How you are"><ul>${felt
          .map((f) => `<li data-key="f${esc(f.key)}">${f.label ? `<span class="fk">${esc(f.label)}</span> ` : ''}${rich(f.value)}</li>`)
          .join('')}</ul></section>`,
      );
  }
  const mine = app.contentsOf(w.player);
  const carried = mine.filter((id) => carriedAt(app, id));
  if (carried.length) {
    out.push(
      `<section class="sec"><h3>With you</h3><div class="rows">${carried
        .map((id) => {
          const inner = knownInside(app, id).length ? `<div class="inner">${listing(app, knownInside(app, id), 1)}</div>` : '';
          return thingRowWhere(app, id, carriedAt(app, id), inner);
        })
        .join('')}</div></section>`,
    );
  }
  const worn = mine.filter((id) => !carriedAt(app, id) && app.percept(id));
  if (worn.length) out.push(`<section class="sec wearing"><h3>Wearing</h3>${outfit(app, worn)}</section>`);
  return out.join('');
}

/** Where on oneself a carried thing is ("in your right hand"), from its `base:carried` fact. */
function carriedAt(app, id) {
  return app.percept(id)?.facts.find((f) => f.key === 'base:carried');
}

function thingRowWhere(app, id, at, inner) {
  const p = app.percept(id);
  const facts = p.facts.filter((f) => f !== at);
  return `<div class="row" data-key="c${id}">${ref(app, id)}<span class="where">${rich(at.value)}</span>${glanceLine(facts)}${labelledLines(
    facts,
  )}${inner}</div>`;
}

/**
 * What one has on, as one thinks of an outfit: by the groups clothing sorts garments into (outerwear, tops,
 * bottoms … underwear, jewelry), the outermost of each first, with what is in the pockets under each.
 */
function outfit(app, ids) {
  const groups = new Map();
  for (const id of ids) {
    const g = app.percept(id).group || { key: '', label: '', icon: '', order: 1e9 };
    if (!groups.has(g.key)) groups.set(g.key, { ...g, ids: [] });
    groups.get(g.key).ids.push(id);
  }
  const layer = (id) => app.percept(id).on_body?.layer ?? 0;
  return [...groups.values()]
    .sort((a, b) => a.order - b.order)
    .map((g) => {
      const rows = g.ids
        .sort((a, b) => layer(b) - layer(a))
        .map((id) => {
          const inner = knownInside(app, id).length ? `<div class="inner pockets">${listing(app, knownInside(app, id), 1)}</div>` : '';
          return thingRow(app, [id], inner);
        })
        .join('');
      return `<div class="ogroup" data-key="o${esc(g.key)}">${g.label ? `<h4>${icon(g.icon)}${esc(g.label)}</h4>` : ''}<div class="rows">${rows}</div></div>`;
    })
    .join('');
}

// ----- where you are --------------------------------------------------------------------------------------

export function hereView(app) {
  const w = app.world;
  const placeId = app.place;
  if (!w.get(placeId)) return '';
  const p = app.percept(placeId);
  const out = [];
  // The places this one is within, outermost first, short of the world's root: where in the building.
  const within = (app.placeChain || []).slice(1, -1).reverse();
  const crumbs = within.length ? `<nav class="crumbs">${within.map((id) => ref(app, id, 'crumb')).join('<span class="sep">›</span>')}</nav>` : '';
  out.push(
    `<header class="place-head">${crumbs}<h1>${ref(app, placeId, 'place')}${p ? glanceLine(p.facts) : ''}<a class="dots" data-card="${placeId}" href="#" title="Look closer">⋯</a></h1>${
      p && p.prose.length ? `<p class="prose">${rich(p.prose[0])}</p>` : ''
    }${waysOut(app)}</header>`,
  );

  const addressed = app.addressed.filter((a) => !app.here.includes(a.speaker));
  if (addressed.length) {
    out.push(
      `<section class="sec"><h3>Said to you</h3>${addressed
        .map((a) => `<div class="said to-you" data-key="a${a.speaker}-${a.at}">${utteranceView(app, a, a.at)}</div>`)
        .join('')}</section>`,
    );
  }

  const people = app.here.filter((id) => w.isPerson(w.get(id)) && id !== w.player);
  if (people.length) out.push(`<section class="sec"><h3>People</h3><div class="people">${people.map((id) => personCard(app, id)).join('')}</div></section>`);

  const things = app.here.filter((id) => !w.isPerson(w.get(id)) && !w.has(w.get(id), 'base:Place') && app.percept(id));
  if (things.length) out.push(`<section class="sec"><h3>Around you</h3>${listing(app, things)}</section>`);

  const gone = app.leftRecently.filter((l) => w.now - l.at < ARRIVED_FRESH_MS);
  if (gone.length) {
    out.push(
      `<section class="sec"><h3>Left just now</h3><div class="rows">${gone
        .map((l) => `<div class="row" data-key="l${l.who}-${l.at}">${ref(app, l.who)}<span class="glance">to ${ref(app, l.to)} · ${ago(l.at, w.now)}</span></div>`)
        .join('')}</div></section>`,
    );
  }
  return out.join('');
}

/** The ways out of here, nearest first, each a button that goes there; and the way to anywhere else. */
function waysOut(app) {
  const w = app.world;
  const exits = (w.comp(w.get(app.place), 'base:Exits')?.list || []).slice().sort((a, b) => a.distance_m - b.distance_m);
  const buttons = exits.map((x) => {
    const ms = (x.distance_m / WALK_M_S) * 1000;
    return `<a class="ent exit" data-ent="${x.to}" href="#" data-key="x${x.to}" data-tip="${esc(app.tipOf(x.to))}">${app.thingHtml(x.to)}${
      ms >= WALK_SHOWN_MS ? `<small>${esc(fmtDur(ms))}</small>` : ''
    }</a>`;
  });
  buttons.push(`<button class="exit elsewhere" data-goto title="Go anywhere you know of">${icon('mdi:map-marker')}Somewhere else…</button>`);
  return `<nav class="ways" aria-label="Ways out">${buttons.join('')}</nav>`;
}

function personCard(app, id) {
  const w = app.world;
  const d = w.comp(w.get(id), 'base:Doing');
  const pc = app.percept(id);
  const facts = pc ? pc.facts.filter((f) => !f.on_body) : [];
  const seen = app.perceived.get(id) || {};
  const arrived = seen.arrived && w.now - seen.arrived < ARRIVED_FRESH_MS ? `<span class="arrived">came in ${ago(seen.arrived, w.now)}</span>` : '';
  const toMe = app.addressed.filter((a) => a.speaker === id);
  const said = toMe.length
    ? toMe[toMe.length - 1]
    : seen.said && w.now - seen.said.at < SAID_FRESH_MS
      ? { ...seen.said.data, at: seen.said.at }
      : null;
  const saidHtml = said
    ? `<div class="said ${toMe.length ? 'to-you' : ''}">${utteranceView(app, said, said.at, true)}${
        toMe.length ? `<button class="btn small primary" data-answer="${id}">${icon('mdi:message-reply-text')}Answer</button>` : ''
      }</div>`
    : '';
  return `<article class="person ${toMe.length ? 'addressed' : ''}" data-key="p${id}">
    <header>${ref(app, id, 'who')}<a class="dots" data-card="${id}" href="#" title="Look closer">⋯</a></header>
    <div class="psub">${glanceLine(facts)}${arrived}</div>
    ${d ? `<div class="pdoing">${doingView(app, d)}</div>` : ''}
    ${labelledLines(facts)}
    ${saidHtml}
    <footer><button class="btn small" data-talk="${id}">${icon('mdi:chat')}Talk</button></footer>
  </article>`;
}

// ----- speech ---------------------------------------------------------------------------------------------

/** Something said, in words when the speaker's words are known, else as what kind of thing was said. */
export function utteranceView(app, u, at, onCard = false) {
  const w = app.world;
  const me = w.player;
  const who = (id) => (id === me ? '<b class="you">you</b>' : ref(app, id));
  const to = (u.to || []).map(who).join(', ');
  const speaker = u.speaker === me ? '<b class="you">You</b>' : onCard ? '' : ref(app, u.speaker);
  const head = onCard ? (to ? `<span class="to">to ${to}</span>` : '') : `${speaker}${to ? ` <span class="to">to ${to}</span>` : ''}`;
  const words = app.words.get(`${u.speaker}@${at}`);
  if (words) return `<span class="utt">${head}<q class="words">${esc(words)}</q><small>${ago(at, w.now)}</small></span>`;
  const req = { action: 'base:speak', targets: u.to, refs: u.about, params: { ...(u.params || {}), act: u.act } };
  const inContent = contentEnts(app, req);
  const about = (u.about || []).filter((a) => !inContent.has(a)).map(who).join(', ');
  const extra = paramParts(app, req);
  return `<span class="utt">${head}<span class="act">${esc(verbLabel(app, req) || defLabel(u.act))}</span>${about ? ` about ${about}` : ''}${extra
    .map(([k, v]) => ` ${k ? `${esc(k)} ` : ''}${esc(v)}`)
    .join('')}<small>${ago(at, w.now)}</small></span>`;
}

export function refusalNotice(r) {
  return { kind: 'refused', text: refusalText(r) };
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
