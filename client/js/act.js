// Acting without typing: a thing's card (what the player knows of it and everything they might do with
// it) and the choice of what to say.

import { esc } from "./present.js";
import { icon } from "./icons.js";
import { rich } from "./rich.js";
import { thingTree, factList } from "./views.js";

function verbOf(app, req) {
  return app.composer.verbs.find(
    (v) => v.action === req.action && Object.entries(v.fixed).every(([k, x]) => req.params && req.params[k] === x),
  );
}

/** What an offer reads as on a button. */
function offerLabel(app, o) {
  const v = verbOf(app, o.request);
  if (v) return { label: v.label, icon: v.icon };
  if (o.at && o.at.kind === 'refs' && o.request.action === 'base:speak') return { label: 'talk about it', icon: 'mdi:chat' };
  const a = app.composer.actionVerbs.get(o.request.action);
  return a || { label: o.request.action, icon: '' };
}

/** A thing's card: what the player perceives and knows of it, and what they might do with it. */
export function cardView(app, id, offers) {
  const p = app.percept(id);
  const head = `<div class="card-head">${app.thingHtml(id)}${p && p.tags.length ? `<span class="tags">${p.tags.map(rich).join('')}</span>` : ''}</div>`;
  const prose = p ? p.prose.map((x) => `<p class="prose">${rich(x)}</p>`).join('') : '';
  const dl = p ? factList(p.facts) : '';
  const inside = p && (p.access === "known" || p.access === "seen") ? thingTree(app, id, 0) : "";
  const contents = inside ? `<div class="card-inside">${inside}</div>` : "";
  const seen = new Set();
  const buttons = [];
  offers.forEach((o, i) => {
    const { label, icon: ic } = offerLabel(app, o);
    if (seen.has(label)) return;
    seen.add(label);
    buttons.push(`<button class="act ${o.ok ? 'ok' : 'open'}" data-offer="${i}">${icon(ic)}${esc(label)}${o.ok ? '' : '<span class="more-dots">…</span>'}</button>`);
  });
  const acts = `<div class="menu-sec acts">${buttons.join('')}</div>`;
  return `<div class="card">${head}${prose}${dl}${contents}${acts}<a href="#" class="insp" data-inspect="${id}" title="the omniscient view, for judging the simulation">⌕ inspect</a></div>`;
}

/** Choosing what to say: the speech verbs. */
export function talkMenu(app, verbs, offer, id, reply = false) {
  app.menuOffer = { offer, id };
  const name = app.thingHtml(id);
  return `<div class="card"><div class="card-head">${reply ? 'Answer' : 'Talk to'} ${name}</div><div class="menu-sec acts talk">${verbs
    .map((v) => `<button class="act ${v.sexual ? 'sexual' : ''}" data-talk="${esc(v.key)}">${icon(v.icon)}${esc(v.label)}${v.via ? `<small>${esc(v.via)}</small>` : ''}</button>`)
    .join('')}</div></div>`;
}
