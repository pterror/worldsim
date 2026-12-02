// Acting without typing: a thing's closer look (everything the player knows of it and everything they might
// do with it) and the choice of what to say to someone.

import { esc } from './present.js';
import { icon } from './icons.js';
import { rich } from './rich.js';
import { glanceLine, labelledLines, factList, knownInside, listing } from './views.js';
import { offerVerb } from './compose.js';

/** Everything one might do with a thing, one button per verb; one that needs more said opens the composer. */
function actions(app, offers) {
  const seen = new Set();
  const buttons = [];
  offers.forEach((o, i) => {
    const v = offerVerb(app, o);
    if (seen.has(v.key)) return;
    seen.add(v.key);
    buttons.push(
      `<button class="btn" data-offer="${i}"${o.ok ? '' : ' title="Say more…"'}>${icon(v.icon)}<span class="vl">${esc(v.label)}</span>${
        o.ok ? '' : '<span class="more-dots">…</span>'
      }</button>`,
    );
  });
  return buttons.length ? `<div class="acts">${buttons.join('')}</div>` : '';
}

/** A closer look at something: what the player perceives and knows of it, and what they might do with it. */
export function cardView(app) {
  const f = app.focus;
  if (!f) return '';
  const id = f.id;
  const p = app.percept(id);
  const w = app.world;
  const me = id === w.player;
  if (!p) return `<header class="look-head"><h2>${esc(w.name(id))}</h2><button class="close" data-unfocus title="Close (Esc)">×</button></header>`;
  const tags = p.tags.length ? `<div class="tags">${p.tags.map(rich).join('')}</div>` : '';
  const out = [
    `<header class="look-head"><span class="big">${icon(p.icon || (w.isPerson(w.get(id)) ? 'mdi:account' : ''), p.color)}</span><div class="title"><h2>${rich(
      p.name,
    )}</h2>${tags}</div><button class="close" data-unfocus title="Close (Esc)">×</button></header>`,
  ];
  if (f.offers) out.push(actions(app, f.offers));
  // One's own glance facts are how one feels, which the You panel already shows.
  if (!me) out.push(`<div class="look-glance">${glanceLine(p.facts)}${labelledLines(p.facts)}</div>`);
  const prose = p.prose.map((x) => `<p>${rich(x)}</p>`).join('');
  const past = me && f.past;
  const details = p.facts.filter((x) => x.weight === 'detail' && !(past && x.key === 'mind:past'));
  if (prose || details.length)
    out.push(`<section class="look-sec"><h3>${me ? 'How you look' : 'Up close'}</h3>${prose ? `<div class="prose">${prose}</div>` : ''}${factList(details)}</section>`);
  // What one has on oneself is the You panel's.
  const inside = me ? [] : knownInside(app, id);
  if (inside.length) out.push(`<section class="look-sec"><h3>${p.access === 'seen' ? 'Inside' : 'Inside, as you remember it'}</h3>${listing(app, inside, 1)}</section>`);
  if (past) out.push(pastView(past));
  out.push(`<footer class="look-foot"><a href="#" class="insp" data-inspect="${id}" title="The omniscient view, for judging the simulation">Inspect</a></footer>`);
  return out.join('');
}

/** One's past as one would tell it: chapter by chapter, and the people in it. */
function pastView(past) {
  const chapters = past.chapters
    .filter((c) => c.events.length)
    .map(
      (c) =>
        `<li><h4>${esc(c.label)} <small>${c.ages[0]}–${c.ages[1]}</small></h4><ul>${c.events.map((e) => `<li>${rich(e)}</li>`).join('')}</ul></li>`,
    )
    .join('');
  const people = past.people.length ? `<p class="people-in"><span class="fk">People in your life</span> ${past.people.map(rich).join(', ')}</p>` : '';
  return `<section class="look-sec past"><h3>Your past</h3>${people}<ol class="chapters">${chapters}</ol></section>`;
}

/** Choosing what to say to someone: the speech verbs their offers name, the most fitting first. */
export function talkMenu(app, verbs, offers, id, reply = false) {
  const weight = (v) => {
    const o = offers.find((x) => x.request.action === v.action && Object.entries(v.fixed).every(([k, val]) => x.request.params && x.request.params[k] === val));
    return o ? o.weight : 0;
  };
  const list = [...verbs]
    .sort((a, b) => weight(b) - weight(a))
    .map((v) => `<button class="cand verb-cand ${v.sexual ? 'sexual' : ''}" data-say="${esc(v.key)}">${icon(v.icon)}<span class="vl">${esc(v.label)}</span></button>`)
    .join('');
  return `<div class="pop-head">${reply ? 'Answer' : 'Talk to'} ${app.thingHtml(id)}</div><div class="talk">${list}</div>`;
}
