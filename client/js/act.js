// Acting without typing: a thing's card (what the player knows of it and everything they might do with
// it, the obvious thing first), the choice of what to say, and the palette of every verb by group. Every
// act the composer can build is reachable from here by clicking; prominence follows what is possible and
// relevant now, what the player does often, and how everyday each verb is.

import { esc } from "./present.js";
import { icon } from "./icons.js";
import { rich } from "./rich.js";
import { thingTree } from "./views.js";

/** How many of a list show before "more". */
const SHOWN = 8;

function verbOf(app, req) {
  return app.composer.verbs.find(
    (v) => v.action === req.action && Object.entries(v.fixed).every(([k, x]) => req.params && req.params[k] === x),
  );
}

/** What an offer reads as on a button. */
function offerLabel(app, o) {
  const v = verbOf(app, o.request);
  if (v) return { label: v.label, icon: v.icon };
  const any = app.composer.verbs.find((x) => x.action === o.request.action);
  const group = any && any.group;
  if (o.at && o.at.kind === 'refs' && o.request.action === 'base:speak') return { label: 'talk about it', icon: 'mdi:chat' };
  if (any && Object.keys(any.fixed).length) return { label: group ? group.label.toLowerCase() : any.label, icon: group?.icon || any.icon };
  return { label: any ? any.label : o.request.action, icon: any?.icon || '' };
}

/** A thing's card: what the player perceives and knows of it, and what they might do with it. */
export function cardView(app, id, offers) {
  const p = app.percept(id);
  const head = `<div class="card-head">${app.thingHtml(id)}${p && p.tags.length ? `<span class="tags">${p.tags.map(rich).join('')}</span>` : ''}</div>`;
  const prose = p ? p.prose.map((x) => `<p class="prose">${rich(x)}</p>`).join('') : '';
  const facts = p ? p.facts : [];
  const dl = facts.length
    ? `<dl class="kv card-facts">${facts
        .map((f) => (f.label ? `<dt>${esc(f.label)}</dt><dd>${rich(f.value)}</dd>` : `<dd class="whole">${rich(f.value)}</dd>`))
        .join('')}</dl>`
    : '';
  const inside = p && (p.access === "known" || p.access === "seen") ? thingTree(app, id, 0) : "";
  const contents = inside ? `<div class="card-inside">${inside}</div>` : "";
  const seen = new Set();
  const rows = [];
  offers.forEach((o, i) => {
    const { label, icon: ic } = offerLabel(app, o);
    if (seen.has(label)) return;
    seen.add(label);
    const cls = o.primary ? 'primary' : o.weight >= 1 ? 'likely' : 'other';
    rows.push({ cls, html: `<button class="act ${cls} ${o.ok ? 'ok' : 'open'}" data-offer="${i}">${icon(ic)}${esc(label)}${o.ok ? '' : '<span class="more-dots">…</span>'}</button>` });
  });
  const top = rows.filter((r) => r.cls !== 'other');
  const rest = rows.filter((r) => r.cls === 'other');
  const acts = `<div class="menu-sec acts">${top.map((r) => r.html).join('')}${
    rest.length ? `<div class="rest">${rest.map((r) => r.html).join('')}</div><button class="act more" data-more>more…</button>` : ''
  }</div>`;
  return `<div class="card">${head}${prose}${dl}${contents}${acts}<a href="#" class="insp" data-inspect="${id}" title="the omniscient view, for judging the simulation">⌕ inspect</a></div>`;
}

/** Choosing what to say: the speech verbs, the likeliest first. */
export function talkMenu(app, verbs, offer, id, reply = false) {
  app.menuOffer = { offer, id };
  const ordered = rankVerbs(app, verbs);
  const name = app.thingHtml(id);
  return `<div class="card"><div class="card-head">${reply ? 'Answer' : 'Talk to'} ${name}</div><div class="menu-sec acts talk">${ordered
    .map((v, i) => `<button class="act ${i < 3 ? 'likely' : ''} ${i >= SHOWN ? 'extra' : ''} ${v.sexual ? 'sexual' : ''}" data-talk="${esc(v.key)}">${icon(v.icon)}${esc(v.label)}</button>`)
    .join('')}${ordered.length > SHOWN ? '<button class="act more" data-more>more…</button>' : ''}</div></div>`;
}

/** How relevant a verb is now: whether the player's situation proposes it, how often they use it, its rank. */
function relevance(app, v) {
  const proposed = app.options.some(
    (o) => o.action === v.action && Object.entries(v.fixed).every(([k, x]) => o.params && o.params[k] === x),
  );
  return (proposed ? 1000 : 0) + Math.min(50, (app.usage[v.key] || 0) * 5) + v.rank;
}

function rankVerbs(app, verbs) {
  return [...verbs].sort((a, b) => relevance(app, b) - relevance(app, a) || a.label.localeCompare(b.label));
}

/**
 * Every verb, by group. Groups with something proposed now, or used often, come first and open; the rest
 * fold to a row of labelled icons. Within a group the likeliest verbs are larger.
 */
export function palette(app) {
  const groups = new Map();
  for (const v of app.composer.verbs) {
    const key = v.group ? v.group.label : 'Other';
    if (!groups.has(key)) groups.set(key, { label: key, icon: v.group?.icon || 'mdi:dots-horizontal', verbs: [] });
    groups.get(key).verbs.push(v);
  }
  const list = [...groups.values()].map((g) => {
    // Two actions read the same to a person (eating a meal, eating a snack): offer the likelier one.
    const seen = new Set();
    g.verbs = rankVerbs(app, g.verbs).filter((v) => !seen.has(v.label) && seen.add(v.label));
    g.score = Math.max(...g.verbs.map((v) => relevance(app, v)));
    return g;
  });
  list.sort((a, b) => b.score - a.score || a.label.localeCompare(b.label));
  const opened = (g, i) => app.open.has(g.label) !== (i < 2);
  const open = list.filter((g, i) => opened(g, i));
  const folded = list.filter((g, i) => !opened(g, i));
  const groupHtml = (g) => {
    const all = app.open.has(`more:${g.label}`);
    return (
    `<div class="vgroup" data-key="g-${esc(g.label)}"><button class="vg-head" data-group="${esc(g.label)}">${icon(g.icon)}${esc(g.label)}</button><div class="vg-verbs">${g.verbs
      .map((v, i) => {
        const r = relevance(app, v);
        const size = r >= 1000 ? 'big' : i < 3 && r > 0 ? 'mid' : '';
        return `<button class="verb-btn ${size} ${i >= SHOWN && !all ? "extra" : ""} ${v.sexual ? "sexual" : ""}" data-verb="${esc(v.key)}">${icon(v.icon)}${esc(v.label)}</button>`;
      })
      .join("")}${g.verbs.length > SHOWN && !all ? `<button class="verb-btn more" data-group="more:${esc(g.label)}">more…</button>` : ""}</div></div>`
    );
  };
  return `${open.map((g) => `<div class="menu-sec">${groupHtml(g)}</div>`).join('')}${
    folded.length
      ? `<div class="vfold">${folded.map((g) => `<button class="vg-chip" data-group="${esc(g.label)}" title="${esc(g.label)}">${icon(g.icon)}<span>${esc(g.label)}</span></button>`).join('')}</div>`
      : ''
  }`;
}
