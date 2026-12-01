// The first-person views: the top bar (time, what you are doing, time controls), yourself, where you are,
// and what calls for your attention. Each returns HTML for its panel; panels are patched in place.
//
// Everything shown is what the player perceives and knows (percepts), in their terms. A section with
// nothing in it is not shown. What one takes in at a glance shows; the rest is a hover or a click away.

import { esc, entLink, fmtClock, fmtDate, fmtDur, partOfDay, ago, gauge } from './present.js';
import { defLabel } from './world.js';
import { requestPhrase, refusalText, paramParts, contentEnts, verbLabel } from './compose.js';
import { icon } from './icons.js';
import { rich } from './rich.js';
import { palette } from './act.js';

const WALK_M_S = 1.4;
const SAID_FRESH_MS = 60 * 60_000;

export function topbar(app) {
  const w = app.world;
  const doing = app.doing();
  const waits = [5, 15, 60, 240, 480]
    .map((m) => `<button class="tbtn" data-wait="${m}" title="Wait ${fmtDur(m * 60_000)}; anyone talking to you interrupts">${esc(fmtDur(m * 60_000).replace(' ', ''))}</button>`)
    .join('');
  return `
    <div class="tb-time" title="${esc(fmtDate(w.now))}">
      <span class="clock">${fmtClock(w.now)}</span>
      <span class="date">${fmtDate(w.now)} · ${partOfDay(w.now)}</span>
    </div>
    <div class="tb-doing">${doing ? doingView(app, doing) : ''}</div>
    <div class="tb-time-ctl">
      ${doing ? `<button class="tbtn primary" data-continue title="Carry on until it is done or something needs you (Space)">${icon('mdi:play')} Carry on</button>` : ''}
      <span class="lbl">wait</span>${waits}
      <input class="tb-custom" data-keep placeholder="2h30" title="Wait a chosen time: 45, 2h, 1h30" />
    </div>
    <div class="tb-right">
      <span class="conn ${esc(app.status)}" title="connection: ${esc(app.status)}">●</span>
      <button class="tbtn insp-toggle ${app.inspector.open ? 'on' : ''}" data-inspector title="The omniscient inspector, for judging the simulation (I)">Inspector</button>
    </div>`;
}

export function doingView(app, d) {
  const w = app.world;
  const span = Math.max(1, d.step_ends - d.step_started);
  const frac = (w.now - d.step_started) / span;
  return `<span class="doing">${requestPhrase(app, d.request)} ${gauge(frac)}</span>`;
}

// ----- you ---------------------------------------------------------------------------------------------

/** Facts as a row of chips: what one takes in at a glance. */
function chips(facts) {
  return facts
    .map((f) => `<span class="fact" data-key="${esc(f.key)}">${f.label ? `<span class="fl">${esc(f.label)}</span> ` : ''}${rich(f.value)}</span>`)
    .join('');
}

function details(facts) {
  if (!facts.length) return '';
  return `<dl class="kv">${facts
    .map((f) => (f.label ? `<dt>${esc(f.label)}</dt><dd>${rich(f.value)}</dd>` : `<dd class="whole">${rich(f.value)}</dd>`))
    .join('')}</dl>`;
}

export function selfView(app) {
  const w = app.world;
  const me = w.get(w.player);
  if (!me) return '';
  const p = app.percept(w.player);
  const out = [`<header class="ph"><h2>${esc(w.name(me))}</h2></header>`];
  if (p) {
    // What one carries has its own section; the percept's summary of it is what others take in.
    const felt = p.facts.filter((f) => f.weight === 'glance' && !f.on_body && !CARRY_SUMMARY.has(f.key));
    if (felt.length) out.push(`<section class="blk feel">${chips(felt)}</section>`);
  }
  const onBody = figureView(app, me, p) || onBodyView(app, me, p);
  if (onBody) out.push(`<section class="blk"><h3>On you</h3>${onBody}</section>`);
  const carried = carryingView(app);
  if (carried) out.push(`<section class="blk"><h3>Carrying</h3>${carried}</section>`);
  if (p && (p.prose.length || p.facts.some((f) => f.weight === 'detail'))) {
    out.push(
      `<details class="blk about"><summary>Your body</summary>${p.prose.map((x) => `<p class="prose">${rich(x)}</p>`).join('')}${details(
        p.facts.filter((f) => f.weight === 'detail'),
      )}</details>`,
    );
  }
  return out.join('');
}

/**
 * What is on the player's body, laid out by its regions head to foot (the plan's `base:Regions`): worn things
 * outermost first, then marks and wounds there.
 */
function onBodyView(app, me, p) {
  const w = app.world;
  const plan = w.get(w.comp(me, 'base:Body')?.plan);
  const regions = (plan && w.comp(plan, 'base:Regions')?.list) || [];
  const regionOf = (part) => regions.find((r) => r.parts.includes(part));
  const rows = new Map(regions.map((r) => [r.key, { label: r.label, items: [], marks: [] }]));
  const elsewhere = { label: 'also', items: [], marks: [] };
  for (const id of app.contentsOf(w.player)) {
    const tp = app.percept(id);
    if (!tp || !tp.on_body) continue;
    const r = regionOf(tp.on_body.part);
    (r ? rows.get(r.key) : elsewhere).items.push({ id, layer: tp.on_body.layer, p: tp });
  }
  for (const f of p ? p.facts.filter((x) => x.on_body) : []) {
    const r = regionOf(f.on_body.part);
    (r ? rows.get(r.key) : elsewhere).marks.push(f);
  }
  const all = [...rows.values(), elsewhere].filter((r) => r.items.length || r.marks.length);
  if (!all.length) return '';
  return `<table class="onbody">${all
    .map((r) => {
      const items = r.items
        .sort((a, b) => b.layer - a.layer)
        .map((it) => {
          const glance = it.p.facts.filter((f) => f.weight === 'glance');
          return `<li data-key="w${it.id}"><a class="ent" data-ent="${it.id}" href="#" data-tip="${esc(app.tipOf(it.id))}">${app.thingHtml(it.id)}</a>${
            glance.length ? ` <span class="facts">${chips(glance)}</span>` : ''
          }</li>`;
        })
        .join('');
      const marks = r.marks.map((f) => `<li class="mark">${rich(f.value)}</li>`).join('');
      return `<tr data-key="r-${esc(r.label)}"><th>${esc(r.label)}</th><td><ul class="worn">${items}${marks}</ul></td></tr>`;
    })
    .join('')}</table>`;
}

const CARRY_SUMMARY = new Set(['base:carrying', 'base:inside']);

/**
 * What the player carries: each thing with where it is (in a hand, over a shoulder, inside them) and what
 * is in it; then what is in the pockets of what they wear.
 */
function carryingView(app) {
  const w = app.world;
  const rows = [];
  const entry = (id, where) => {
    const inner = knownInside(app, id).length ? thingTree(app, id, 1) : '';
    const tp = app.percept(id);
    const glance = tp ? tp.facts.filter((f) => f.weight === 'glance' && f.key !== 'base:carried') : [];
    return `<li data-key="c${id}"><a class="ent" data-ent="${id}" href="#" data-tip="${esc(app.tipOf(id))}">${app.thingHtml(id)}</a> <span class="where">${where}</span>${
      glance.length ? ` <span class="facts">${chips(glance)}</span>` : ''
    }${inner}</li>`;
  };
  for (const id of app.contentsOf(w.player)) {
    const tp = app.percept(id);
    const at = tp && tp.facts.find((f) => f.key === 'base:carried');
    if (at) rows.push(entry(id, rich(at.value)));
    else if (tp && tp.on_body && knownInside(app, id).length) rows.push(entry(id, 'pockets'));
  }
  return rows.length ? `<ul class="things carrying">${rows.join('')}</ul>` : '';
}

/**
 * Everything on a body by the part it is on: worn things (outermost first), jewelry, what is held and what
 * is inside, then marks, hair and the like, as facts placed on the body.
 */
function byPart(app, who, p) {
  const out = new Map();
  const at = (part) => {
    if (!out.has(part)) out.set(part, { items: [], facts: [] });
    return out.get(part);
  };
  for (const id of app.contentsOf(who)) {
    const tp = app.percept(id);
    if (tp && tp.on_body) at(tp.on_body.part).items.push({ id, layer: tp.on_body.layer, p: tp });
  }
  for (const f of p ? p.facts.filter((x) => x.on_body) : []) at(f.on_body.part).facts.push(f);
  for (const e of out.values()) e.items.sort((a, b) => b.layer - a.layer);
  return out;
}

/**
 * The body as a figure of its parts (the plan's `base:Figure`, facing you), each part showing the icons of
 * what is on it. Choosing a part lists what is there.
 */
function figureView(app, me, p) {
  const w = app.world;
  const plan = w.get(w.comp(me, 'base:Body')?.plan);
  const fig = plan && w.comp(plan, 'base:Figure');
  if (!fig) return '';
  const parts = byPart(app, w.player, p);
  const cells = fig.cells
    .map((c) => {
      const e = parts.get(c.part) || { items: [], facts: [] };
      const marks = e.items
        .slice(0, 6)
        .map((it) => icon(it.p.icon || 'mdi:circle-small', it.p.color))
        .concat(e.facts.length ? [`<span class="fdots">${'•'.repeat(Math.min(3, e.facts.length))}</span>`] : [])
        .join('');
      const n = e.items.length + e.facts.length;
      const sel = app.bodyPart === c.part ? ' sel' : '';
      return `<button class="fcell${n ? ' has' : ''}${sel}" data-part="${esc(c.part)}" style="grid-row:${c.row};grid-column:${c.col} / span ${
        c.span || 1
      }" title="${esc(c.label)}"><span class="fl">${esc(c.label)}</span><span class="fi">${marks}</span></button>`;
    })
    .join('');
  const known = new Set(fig.cells.map((c) => c.part));
  const elsewhere = [...parts.entries()].filter(([k]) => !known.has(k));
  const chosen = app.bodyPart && fig.cells.find((c) => c.part === app.bodyPart);
  const detail = chosen ? partDetail(app, chosen.label, parts.get(chosen.part)) : '';
  const rest = elsewhere.map(([k, e]) => partDetail(app, k.replace(/_/g, ' '), e)).join('');
  return `<div class="figure" style="grid-template-columns:repeat(${fig.cols}, 1fr)">${cells}</div>${detail}${rest}`;
}

function partDetail(app, label, e) {
  if (!e || (!e.items.length && !e.facts.length)) return `<div class="fdetail"><h4>${esc(label)}</h4><p class="none">nothing</p></div>`;
  const items = e.items
    .map((it) => {
      const glance = it.p.facts.filter((f) => f.weight === 'glance');
      return `<li data-key="w${it.id}"><a class="ent" data-ent="${it.id}" href="#" data-tip="${esc(app.tipOf(it.id))}">${app.thingHtml(it.id)}</a>${
        glance.length ? ` <span class="facts">${chips(glance)}</span>` : ''
      }</li>`;
    })
    .join('');
  const facts = e.facts.map((f) => `<li class="mark">${rich(f.value)}</li>`).join('');
  return `<div class="fdetail"><h4>${esc(label)}</h4><ul class="worn">${items}${facts}</ul></div>`;
}

// ----- where you are ----------------------------------------------------------------------------------

export function hereView(app) {
  const w = app.world;
  const placeId = app.place;
  const place = w.get(placeId);
  if (!place) return '';
  const p = app.percept(placeId);
  const out = [];
  const glance = p ? p.facts.filter((f) => f.weight === 'glance') : [];
  // The places this one is within, outermost first, short of the world's root: where in the building.
  const within = (app.placeChain || []).slice(1, -1).reverse();
  const crumbs = within.length
    ? `<nav class="crumbs">${within
        .map((id) => `<a class="ent crumb" data-ent="${id}" href="#" data-tip="${esc(app.tipOf(id))}">${app.thingHtml(id)}</a>`)
        .join('<span class="sep">›</span>')}</nav>`
    : '';
  out.push(
    `<header class="ph">${crumbs}<h2><span data-tip="${esc(app.tipOf(placeId))}">${app.thingHtml(placeId)}</span></h2>${
      p && p.tags.length ? `<span class="tags">${p.tags.map(rich).join('')}</span>` : ''
    }${glance.length ? `<span class="facts">${chips(glance)}</span>` : ''}</header>`,
  );
  if (p && p.prose.length) out.push(`<p class="prose place-prose">${rich(p.prose[0])}</p>`);
  const building = buildingView(app);
  if (building) out.push(building);

  const people = app.here.filter((id) => w.isPerson(w.get(id)) && id !== w.player);
  if (people.length) {
    out.push(`<section class="blk"><h3>People</h3><div class="people">${people.map((id) => personCard(app, id)).join('')}</div></section>`);
  }

  const things = thingTree(app, placeId, 0, (id) => !w.isPerson(w.get(id)) && !w.has(w.get(id), 'base:Place'));
  if (things) out.push(`<section class="blk"><h3>Here</h3>${things}</section>`);

  const gone = app.leftRecently.filter((l) => w.now - l.at < 30 * 60_000);
  if (gone.length) {
    out.push(
      `<section class="blk"><h3>Left just now</h3><ul class="left">${gone
        .map((l) => `<li data-key="${l.who}-${l.at}">${entLink(w, l.who)} → ${entLink(w, l.to)} <small>${ago(l.at, w.now)}</small></li>`)
        .join('')}</ul></section>`,
    );
  }
  return out.join('');
}

/**
 * The building the player is in, as the floors and rooms of it they know: each a place to go with a click,
 * the room they are in marked. Floors read ground floor first; a flat within a block is its own branch.
 */
function buildingView(app) {
  const w = app.world;
  const known = app.buildingPlaces || new Set();
  if (app.building === undefined || known.size < 2) return '';
  const children = (id) => [...known].filter((x) => w.container(w.get(x)) === id);
  const storey = (id) => w.comp(w.get(id), 'base:Storey')?.n;
  const order = (a, b) => (storey(a) ?? 0) - (storey(b) ?? 0);
  const node = (id) => {
    const kids = children(id).sort(order);
    const here = id === app.place;
    const link = `<a class="ent room${here ? ' here' : ''}" data-ent="${id}" href="#" data-tip="${esc(app.tipOf(id))}">${app.thingHtml(id)}</a>`;
    if (!kids.length) return `<li data-key="r${id}">${link}</li>`;
    return `<li data-key="g${id}" class="grp"><span class="grp-name">${app.thingHtml(id)}</span><ul class="rooms">${kids.map(node).join('')}</ul></li>`;
  };
  const top = children(app.building).sort(order);
  return `<section class="blk building"><h3>${app.thingHtml(app.building)}</h3><ul class="rooms">${top.map(node).join('')}</ul></section>`;
}

function personCard(app, id) {
  const w = app.world;
  const p = w.get(id);
  const pc = app.percept(id);
  const d = w.comp(p, 'base:Doing');
  const seen = app.perceived.get(id) || {};
  const lines = [];
  if (d) lines.push(doingView(app, d));
  const held = thingTree(app, id, 0, (x) => !app.labelled(x));
  if (held) lines.push(`<div class="held"><span class="lbl">holding</span>${held}</div>`);
  if (seen.said && w.now - seen.said.at < SAID_FRESH_MS) lines.push(`<div class="said">${utteranceView(app, seen.said.data, seen.said.at)}</div>`);
  const glance = pc ? pc.facts.filter((f) => f.weight === 'glance' && f.key !== 'body:age') : [];
  if (glance.length) lines.push(`<div class="facts">${chips(glance)}</div>`);
  const age = pc && pc.facts.find((f) => f.key === 'body:age');
  const arrived = seen.arrived && w.now - seen.arrived < 30 * 60_000 ? `<span class="badge">came in ${ago(seen.arrived, w.now)}</span>` : '';
  return `<article class="person" data-key="p${id}">
    <header><a class="ent who" data-ent="${id}" href="#" data-tip="${esc(app.tipOf(id))}">${app.thingHtml(id)}</a>${
      age ? `<span class="age">${rich(age.value)}</span>` : ''
    }${arrived}<a class="dots" data-card="${id}" href="#" title="everything you might do">⋯</a></header>
    ${lines.join('')}
  </article>`;
}

/**
 * The contents of `containerId` the player can see or knows of, as a tree, identical things grouped and
 * counted. A container shows what is in it only as far as the player knows (its percept's `access`).
 */
export function thingTree(app, containerId, depth, keep = () => true) {
  const ids = app.contentsOf(containerId).filter(keep);
  if (!ids.length || depth > 4) return '';
  const groups = new Map();
  for (const id of ids) {
    const p = app.percept(id);
    const inner = knownInside(app, id).length;
    const key = inner || !p ? `#${id}` : `${JSON.stringify(p.name)}|${p.icon}|${JSON.stringify(p.facts.filter((f) => f.weight === 'glance'))}`;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(id);
  }
  let out = '<ul class="things">';
  for (const [key, members] of groups) {
    const first = members[0];
    const p = app.percept(first);
    const count = members.length > 1 ? `<span class="count">×${members.length}</span>` : '';
    const glance = p ? p.facts.filter((f) => f.weight === 'glance') : [];
    const link = `<a class="ent" data-ent="${first}" href="#" data-tip="${esc(app.tipOf(first))}">${app.thingHtml(first)}</a>${count}${
      glance.length ? ` <span class="facts">${chips(glance)}</span>` : ''
    }`;
    const inner = knownInside(app, first).length ? thingTree(app, first, depth + 1) : '';
    out += inner
      ? `<li data-key="${esc(key)}"><details class="holds"><summary>${link}</summary>${inner}</details></li>`
      : `<li data-key="${esc(key)}">${link}</li>`;
  }
  return `${out}</ul>`;
}

/** What the player knows is inside `id`. */
function knownInside(app, id) {
  const p = app.percept(id);
  if (!p || (p.access !== 'known' && p.access !== 'seen')) return [];
  return app.contentsOf(id);
}

// ----- attention --------------------------------------------------------------------------------------

export function utteranceView(app, u, at) {
  const w = app.world;
  const me = w.player;
  const to = (u.to || []).map((t) => (t === me ? '<b class="you">you</b>' : entLink(w, t))).join(', ');
  const req = { action: "base:speak", targets: u.to, refs: u.about, params: { ...(u.params || {}), act: u.act } };
  const inContent = contentEnts(app, req);
  const about = (u.about || []).filter((a) => !inContent.has(a)).map((a) => entLink(w, a)).join(', ');
  const extra = paramParts(app, req);
  const words = app.words.get(`${u.speaker}@${at}`);
  if (words)
    return `<span class="utt">${u.speaker === me ? '<b class="you">You</b>' : entLink(w, u.speaker)}${to ? ` → ${to}` : ""}: <span class="said-words">“${esc(words)}”</span> <small>${ago(at, w.now)}</small></span>`;
  return `<span class="utt">${u.speaker === me ? '<b class="you">You</b>' : entLink(w, u.speaker)}
    <span class="act">${esc(verbLabel(app, req) || defLabel(u.act))}</span>${to ? ` → ${to}` : ''}${about ? ` <i>about</i> ${about}` : ''}${extra
      .map(([k, v]) => ` ${k ? `<i>${esc(k)}</i> ` : ''}${esc(v)}`)
      .join('')} <small>${ago(at, w.now)}</small></span>`;
}

export function asideView(app) {
  const w = app.world;
  const out = [];
  if (app.notice) out.push(`<section class="blk notice ${esc(app.notice.kind)}"><p>${esc(app.notice.text)}</p></section>`);
  const addressed = app.addressed;
  if (addressed.length) {
    out.push(
      `<section class="blk addressed"><h3>Said to you</h3><ul>${addressed
        .map(
          (a, i) => `<li data-key="${a.speaker}-${a.at}">${utteranceView(app, a, a.at)}
            <span class="acts"><button class="sbtn" data-reply="${i}">answer</button><button class="sbtn ghost" data-dismiss="${i}" title="let it go">×</button></span></li>`,
        )
        .join('')}</ul></section>`,
    );
  }

  const place = w.get(app.place);
  // Rooms of the building are in its plan (`buildingView`); these are the ways out of it.
  const exits = ((place && w.comp(place, 'base:Exits')?.list) || []).filter((x) => !(app.buildingPlaces || new Set()).has(x.to));
  if (exits.length) {
    out.push(
      `<section class="blk"><h3>Go</h3><div class="exits">${[...exits]
        .sort((a, b) => a.distance_m - b.distance_m)
        .map(
          (x) => `<a class="ent exit" data-ent="${x.to}" href="#" data-key="x${x.to}" data-tip="${esc(app.tipOf(x.to))}">${app.thingHtml(x.to)}<small>${esc(
            fmtDur((x.distance_m / WALK_M_S) * 1000),
          )}</small></a>`,
        )
        .join('')}</div></section>`,
    );
  }

  out.push(`<section class="blk do"><h3>Do</h3>${palette(app)}</section>`);

  const phrases = new Set();
  const ideas = app.options
    .map((o, i) => ({ o, i, phrase: requestPhrase(app, o) }))
    .filter((x) => !phrases.has(x.phrase) && phrases.add(x.phrase));
  if (ideas.length) {
    out.push(
      `<section class="blk"><h3>You might</h3><ul class="opts">${ideas
        .map(
          ({ o, i, phrase }) => `<li data-key="o${i}-${esc(JSON.stringify(o))}"><span class="opt" data-opt="${i}" title="fill it in, to change it first">${phrase}</span>
            <button class="sbtn" data-optdo="${i}">do it</button></li>`,
        )
        .join('')}</ul></section>`,
    );
  }
  return out.join('');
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
