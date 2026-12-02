// The first-person views: the top bar (time, what you are doing, waiting, the map), you (how you feel, what
// you have with you, what you are wearing) and where you are (the place, its ways out, the people there and
// what is around). Each returns HTML for its region; regions are patched in place.
//
// Everything shown is what the player perceives and knows (percepts), in their terms, and every thing reads
// and behaves the same way wherever it appears and whoever's it is: its icon and name in its colour, then
// what one takes in at a glance as a quiet line. Pointing at it shows a closer look beside it; clicking it
// does the obvious thing; dragging it puts it somewhere (`data-drop` marks where things can go). A
// container the player sees into or knows the contents of, and that does not stand closed, is a box holding
// what they know is in it; any other is as compact as any other thing.

import { esc, fmtClock, fmtDate, fmtDur, partOfDay, ago } from './present.js';
import { defLabel } from './world.js';
import { requestPhrase, refusalText, paramParts, contentEnts, verbLabel, offerVerb } from './compose.js';
import { icon } from './icons.js';
import { rich, plain } from './rich.js';

const SAID_FRESH_MS = 60 * 60_000;
const ARRIVED_FRESH_MS = 30 * 60_000;
/** Ways out nearer than this are just through a door: their walk is not worth a number. */
const WALK_SHOWN_MS = 60_000;
/** Facts about what one has on one that the You panel shows in its own sections. */
const CARRY_SUMMARY = new Set(['base:carrying', 'base:inside']);

// ----- things, wherever they appear ----------------------------------------------------------------------

/** Something as the player names it: icon and name in its colour, as a link that acts on it. */
export function ref(app, id, cls = '') {
  return `<a class="ent ${cls}" data-ent="${id}" href="#">${app.thingHtml(id)}</a>`;
}

/** The button that opens a closer look at something, for whoever cannot point at it (touch, keyboard). */
export function lookButton(id, label = 'Look closer') {
  return `<button class="look-btn" data-card="${id}" title="${esc(label)}" aria-label="${esc(label)}">${icon('mdi:eye-outline')}</button>`;
}

/** Glance facts that read on their own (no label), as one quiet line: "4 portions · spoiled: it smells off". */
export function glanceLine(facts, skip = () => false) {
  const parts = facts.filter((f) => f.weight === 'glance' && !f.label && !skip(f)).map((f) => `<span class="g">${rich(f.value)}</span>`);
  return parts.length ? `<span class="glance">${parts.join('<span class="dot">·</span>')}</span>` : '';
}

/** Glance facts with a label, a line each: "wearing a black cardigan and …". */
export function labelledLines(facts) {
  return facts
    .filter((f) => f.weight === 'glance' && f.label)
    .map((f) => `<div class="fline"><span class="fk">${esc(f.label)}</span> ${rich(f.value)}</div>`)
    .join('');
}

/** A thing's first impression: its glance paragraphs, as one paragraph. */
export function impression(p) {
  const paras = (p?.prose || []).filter((x) => x.weight !== 'detail');
  return paras.length ? paras.map((x) => rich(x.text)).join(' ') : '';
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
  if (!p || asBox(app, id)) return `#${id}`;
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

/** What can be done with a thing's screen, as a button on it. */
function screenButton(app, id) {
  return app.hasScreen(id)
    ? `<button class="btn small" data-screen="${id}">${icon('mdi:gesture-tap')}<span class="vl">${esc(app.screenLabel(id))}</span></button>`
    : '';
}

/** One thing (or a bunch of identical ones) as a row: reference, count, glance line. */
function thingRow(app, members, extra = '', skip = () => false) {
  const id = members[0];
  const p = app.percept(id);
  const count = members.length > 1 ? `<span class="count">×${members.length}</span>` : '';
  const facts = p ? p.facts.filter((f) => !skip(f)) : [];
  return `<div class="row" data-key="r${id}"><div class="row-line">${ref(app, id)}${count}${glanceLine(facts)}<span class="grow"></span>${screenButton(
    app,
    id,
  )}</div>${labelledLines(facts)}${extra}</div>`;
}

/**
 * Whether a thing among others shows as a container: what is for holding things (a wardrobe, a bag, a
 * fridge) always does; something that only happens to hold things (a coat with pockets, sorted among other
 * clothes) does when the player knows something is in it.
 */
function asBox(app, id) {
  if (!app.isContainer(id)) return false;
  const p = app.percept(id);
  return !p?.group || knownInside(app, id).length > 0;
}

/**
 * Things side by side, as the player would sort them: by the group their percepts give (a wardrobe's tops
 * apart from its trousers), ungrouped things first; containers as boxes, the rest as rows.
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
    const boxes = list.filter((id) => asBox(app, id) && showsInside(app, id));
    const rows = bunch(app, list.filter((id) => !boxes.includes(id)));
    return `${rows.length ? `<div class="rows">${rows.map((m) => (asBox(app, m[0]) ? closedRow(app, m[0]) : thingRow(app, m))).join('')}</div>` : ''}${boxes
      .map((id) => containerBox(app, id, depth))
      .join('')}`;
  };
  let out = block(loose);
  for (const g of [...groups.values()].sort((a, b) => a.order - b.order)) {
    out += `<div class="tgroup" data-key="g${esc(g.key)}"><h4>${icon(g.icon)}${esc(g.label)}</h4>${block(g.ids)}</div>`;
  }
  return out;
}

/** Facts saying whether a container stands open or closed. */
const LID = new Set(['base:open', 'base:closed']);

/** Whether a container stands open or closed, as the player sees it: its fact, if it opens at all. */
function lidFact(p) {
  return p.facts.find((x) => LID.has(x.key));
}

/**
 * Whether a container shows what is in it: the player sees into it or knows what it holds, and it does not
 * stand closed. What they remember of a closed one is on its closer look.
 */
function showsInside(app, id) {
  const p = app.percept(id);
  if (!p || (p.access !== 'seen' && p.access !== 'known')) return false;
  return lidFact(p)?.key !== 'base:closed';
}

/** What follows a container's name: whether it stands open, and its open or close button. */
function lidParts(app, id, p) {
  const lid = lidFact(p);
  const first = app.boxOffers.get(id);
  const act = first ? offerVerb(app, first) : null;
  return {
    state: lid ? `<span class="lid-state">${rich(lid.value)}</span>` : '',
    button: act ? `<button class="btn small" data-primary="${id}">${icon(act.icon)}<span class="vl">${esc(act.label)}</span></button>` : '',
  };
}

/**
 * A container that does not show what is in it, as compact as any other thing: a row with its name, whether
 * it stands open and its open or close button, and nothing about what is in it.
 */
function closedRow(app, id) {
  const p = app.percept(id);
  if (!p) return '';
  const { state, button } = lidParts(app, id, p);
  const facts = p.facts.filter((f) => !LID.has(f.key));
  return `<div class="row" data-key="b${id}" data-drop="${id}"><div class="row-line">${ref(app, id)}${glanceLine(facts)}${state}<span class="grow"></span>${screenButton(
    app,
    id,
  )}${button}</div>${labelledLines(facts)}</div>`;
}

/**
 * A container. When it shows what is in it (`showsInside`), a box: its name, whether it stands open, what
 * opening or closing it does as a button, and what the player sees in it or remembers from when they last
 * looked (marked so). Otherwise a row like any other thing's (`closedRow`).
 */
export function containerBox(app, id, depth = 0) {
  const p = app.percept(id);
  if (!p) return '';
  if (!showsInside(app, id)) return closedRow(app, id);
  const inside = knownInside(app, id);
  const seen = p.access === 'seen';
  const remembered = p.access === 'known';
  const folded = app.expanded.get(id) === false;
  const { state, button } = lidParts(app, id, p);
  const toggle = inside.length
    ? `<button class="fold" data-expand="${id}" aria-expanded="${!folded}" title="${folded ? 'Show what is in it' : 'Fold it away'}">${icon(
        folded ? 'mdi:chevron-right' : 'mdi:chevron-down',
      )}</button>`
    : '<span class="fold-gap"></span>';
  const head = `<div class="box-head">${toggle}${ref(app, id)}${glanceLine(p.facts, (f) => LID.has(f.key))}${state}<span class="grow"></span>${screenButton(
    app,
    id,
  )}${button}</div>`;
  let body;
  if (!inside.length) {
    body = `<div class="box-note">${seen ? 'Empty' : 'Empty, when you last looked'}</div>`;
  } else if (folded) {
    const names = bunch(app, inside)
      .map((m) => `${esc(plain(app.percept(m[0])?.name) || 'something')}${m.length > 1 ? ` ×${m.length}` : ''}`)
      .join(', ');
    body = `<div class="box-note peek" data-expand="${id}">${names}</div>`;
  } else {
    body = `${remembered ? '<div class="box-note">As you last saw it</div>' : ''}<div class="box-body">${listing(app, inside, depth + 1)}</div>`;
  }
  return `<section class="box ${seen ? 'seen' : 'remembered'}" data-key="b${id}" data-drop="${id}">${head}${body}</section>`;
}

// ----- the top bar ----------------------------------------------------------------------------------------

export function topbar(app) {
  const w = app.world;
  const doing = app.doing();
  return `
    <div class="tb-time" title="${esc(fmtDate(w.now))}">
      <span class="clock">${fmtClock(w.now)}</span>
      <span class="date">${fmtDate(w.now)}<br>${partOfDay(w.now)}</span>
    </div>
    <div class="tb-doing">${doing ? doingView(app, doing, true) : '<span class="idle">Not doing anything</span>'}</div>
    ${doing ? `<button class="btn" data-continue title="Carry on until it is done or something needs you (Space)">${icon('mdi:play')}Carry on</button>` : ''}
    <button class="btn" data-wait-open title="Wait a while, until a time, or for someone (W)">${icon('mdi:timer-sand')}Wait…</button>
    <button class="btn" data-map title="The places you know, and the way there (M)">${icon('mdi:map')}Map</button>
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

/** On narrow screens: which of you and where you are is in front. */
export function tabs(app) {
  const t = (key, label, ic) =>
    `<button class="tab ${app.tab === key ? 'on' : ''}" data-tab="${key}" aria-pressed="${app.tab === key}">${icon(ic)}${label}</button>`;
  return `${t('here', 'Here', 'mdi:map-marker')}${t('you', 'You and your things', 'mdi:bag-personal')}`;
}

// ----- you -------------------------------------------------------------------------------------------------

/** Where on oneself a carried thing is ("in your right hand"), from its `base:carried` fact. */
function carriedAt(app, id) {
  return app.percept(id)?.facts.find((f) => f.key === 'base:carried');
}

export function youView(app) {
  const w = app.world;
  const me = w.get(w.player);
  if (!me) return '';
  const p = app.percept(w.player);
  const out = [`<header class="you-head">${ref(app, w.player, 'you-name')}${lookButton(w.player, 'Look at yourself: how you look, your past')}</header>`];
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
  out.push(
    `<section class="sec carried"><h3>With you</h3>${
      carried.length
        ? `<div class="rows">${carried.map((id) => carriedRow(app, id)).join('')}</div>`
        : '<p class="empty-note">Nothing in your hands or on your back. Drag something here to pick it up.</p>'
    }</section>`,
  );
  const worn = mine.filter((id) => !carriedAt(app, id) && app.percept(id));
  if (worn.length) out.push(`<section class="sec wearing"><h3>Wearing</h3>${outfit(app, worn)}</section>`);
  return out.join('');
}

/** A thing one has with one, saying where (in a hand, over a shoulder); a bag or pocketed thing with what is in it. */
function carriedRow(app, id) {
  const at = carriedAt(app, id);
  const skip = (f) => f === at;
  if (app.isContainer(id)) {
    return `<div class="row carried-box" data-key="c${id}"><div class="where-line">${rich(at.value)}</div>${containerBox(app, id, 1)}</div>`;
  }
  const where = `<div class="where-line">${rich(at.value)}</div>`;
  return `<div class="carried-item" data-key="c${id}">${where}${thingRow(app, [id], '', skip)}</div>`;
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
          if (!app.isContainer(id)) return thingRow(app, [id]);
          const inside = knownInside(app, id);
          const pockets = `<div class="inner pockets" data-drop="${id}">${inside.length ? listing(app, inside, 1) : '<span class="empty-note">Pockets empty</span>'}</div>`;
          return thingRow(app, [id], pockets);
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
    `<header class="place-head">${crumbs}<h1>${ref(app, placeId, 'place')}${p ? glanceLine(p.facts) : ''}${lookButton(placeId)}</h1>${
      impression(p) ? `<p class="prose">${impression(p)}</p>` : ''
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
  if (things.length) out.push(`<section class="sec around"><h3>Around you</h3>${listing(app, things)}</section>`);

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

/** The ways out of here, nearest first, each the place it leads to (clicking goes there); and the map. */
function waysOut(app) {
  const w = app.world;
  const exits = (w.comp(w.get(app.place), 'base:Exits')?.list || []).slice().sort((a, b) => a.distance_m - b.distance_m);
  const walk = app.walkMs || 1.4;
  const buttons = exits.map((x) => {
    const ms = (x.distance_m / walk) * 1000;
    return `<a class="ent exit" data-ent="${x.to}" href="#" data-key="x${x.to}">${app.thingHtml(x.to)}${ms >= WALK_SHOWN_MS ? `<small>${esc(fmtDur(ms))}</small>` : ''}</a>`;
  });
  buttons.push(`<button class="exit elsewhere" data-map title="Somewhere further: plan the way on the map">${icon('mdi:map')}Somewhere else…</button>`);
  return `<nav class="ways" aria-label="Ways out">${buttons.join('')}</nav>`;
}

function personCard(app, id) {
  const w = app.world;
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
  const saidHtml = said ? `<div class="said ${toMe.length ? 'to-you' : ''}">${utteranceView(app, said, said.at, true)}</div>` : '';
  return `<article class="person ${toMe.length ? 'addressed' : ''}" data-key="p${id}" data-drop="${id}">
    <header>${ref(app, id, 'who')}<span class="grow"></span>${lookButton(id)}</header>
    ${impression(pc) ? `<p class="plook">${impression(pc)}</p>` : ''}
    <div class="psub">${glanceLine(facts)}${arrived}</div>
    ${labelledLines(facts)}
    ${saidHtml}
    <footer>${
      toMe.length ? `<button class="btn small" data-answer="${id}">${icon('mdi:message-reply-text')}Answer</button>` : ''
    }<button class="btn small" data-talk="${id}">${icon('mdi:chat')}Talk</button></footer>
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
