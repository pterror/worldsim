// Acting without typing, where the thing is: a thing's closer look (everything the player knows of it and
// everything they might do with it) opens beside the thing itself, never somewhere else on the screen.
// Pointing at a thing shows it after a moment; right-clicking, a long press, the look button or a tap on a
// touch screen pins it (on a narrow screen, as a sheet from the bottom). The same holds for anything,
// whoever's it is: one's own coat, someone else's jeans, a person, a place.

import { esc } from './present.js';
import { icon } from './icons.js';
import { rich } from './rich.js';
import { paintAttrs } from './color.js';
import { morph } from './morph.js';
import { glanceLine, labelledLines, factList, knownInside, listing } from './views.js';
import { offerVerb, matches } from './compose.js';

/** How long the pointer rests on a thing before its closer look shows. */
const HOVER_MS = 450;
/** How long the closer look stays once the pointer leaves, so that it can be reached. */
const LEAVE_MS = 220;

/** Whether pinned things show as a sheet from the bottom rather than beside the thing. */
export function sheetLayout() {
  return matchMedia('(max-width: 700px), (pointer: coarse)').matches;
}

/** Everything one might do with a thing, one button per verb, all alike; one that needs more said opens the composer. */
function actions(app, offers) {
  const seen = new Set();
  const buttons = [];
  offers.forEach((o, i) => {
    const v = offerVerb(app, o);
    if (seen.has(v.key)) return;
    seen.add(v.key);
    buttons.push(
      `<button class="btn act" data-offer="${i}"${o.ok ? '' : ' title="Say more…"'}>${icon(v.icon)}<span class="vl">${esc(v.label)}</span>${
        o.ok ? '' : '<span class="more-dots">…</span>'
      }</button>`,
    );
  });
  return buttons;
}

/** A closer look at something: what the player perceives and knows of it, and what they might do with it. */
export function cardView(app, c) {
  const id = c.id;
  const p = app.percept(id);
  const w = app.world;
  const me = id === w.player;
  const close = c.pinned ? `<button class="close" data-unfocus title="Close (Esc)" aria-label="Close">${icon('mdi:close')}</button>` : '';
  if (!p) return `<header class="card-head"><h2>${esc(w.name(id))}</h2>${close}</header>`;
  const tags = p.tags.length ? `<div class="tags">${p.tags.map(rich).join('')}</div>` : '';
  const fallback = w.isPerson(w.get(id)) ? 'mdi:account' : '';
  const out = [
    `<header class="card-head"><span${paintAttrs(p.color, 'big paint')}>${icon(p.icon || fallback)}</span><div class="title"><h2><span${paintAttrs(
      p.color,
    )}>${rich(p.name)}</span></h2>${tags}</div>${close}</header>`,
  ];
  // One's own glance facts are how one feels, which the You panel already shows.
  if (!me) {
    const glance = `${glanceLine(p.facts)}${labelledLines(p.facts)}`;
    if (glance) out.push(`<div class="card-glance">${glance}</div>`);
  }
  const buttons = [...(app.hasScreen(id) ? [`<button class="btn act" data-screen="${id}">${icon('mdi:gesture-tap')}<span class="vl">${esc(app.screenLabel(id))}</span></button>`] : []), ...(c.offers ? actions(app, c.offers) : [])];
  if (buttons.length) out.push(`<div class="acts">${buttons.join('')}</div>`);
  else if (!c.offers) out.push('<div class="acts loading" aria-hidden="true"></div>');
  const prose = p.prose.map((x) => `<p>${rich(x)}</p>`).join('');
  const past = me && c.past;
  const details = p.facts.filter((x) => x.weight === 'detail' && !(past && x.key === 'mind:past'));
  if (prose || details.length)
    out.push(`<section class="card-sec"><h3>${me ? 'How you look' : 'Up close'}</h3>${prose ? `<div class="prose">${prose}</div>` : ''}${factList(details)}</section>`);
  // What is in a place or on a person is shown where they are; a card shows what is in a container.
  const inside = app.isContainer(id) ? knownInside(app, id) : [];
  if (inside.length) out.push(`<section class="card-sec"><h3>${p.access === 'seen' ? 'Inside' : 'Inside, as you last saw it'}</h3>${listing(app, inside, 1)}</section>`);
  if (past) out.push(pastView(past));
  if (c.pinned) out.push(`<footer class="card-foot"><a href="#" class="insp" data-inspect="${id}" title="The omniscient view, for judging the simulation">Inspect</a></footer>`);
  return out.join('');
}

/** One's past as one would tell it: the people in it, then chapter by chapter. */
function pastView(past) {
  const chapters = past.chapters
    .filter((c) => c.events.length)
    .map(
      (c) =>
        `<li><h4>${esc(c.label)} <small>${c.ages[0]}–${c.ages[1]}</small></h4><ul>${c.events.map((e) => `<li>${rich(e)}</li>`).join('')}</ul></li>`,
    )
    .join('');
  const people = past.people.length ? `<h4>People in your life</h4><ul class="people-in">${past.people.map((x) => `<li>${rich(x)}</li>`).join('')}</ul>` : '';
  return `<section class="card-sec past"><h3>Your past</h3>${people}<ol class="chapters">${chapters}</ol></section>`;
}

/** Choosing what to say to someone: the speech verbs their offers name, the most fitting first. */
export function talkMenu(app, verbs, offers, id, reply = false) {
  const weight = (v) => {
    const o = offers.find((x) => matches(v, x.request));
    return o ? o.weight : 0;
  };
  const list = [...verbs]
    .sort((a, b) => weight(b) - weight(a))
    .map((v) => `<button class="cand verb-cand ${v.sexual ? 'sexual' : ''}" data-say="${esc(v.key)}">${icon(v.icon)}<span class="vl">${esc(v.label)}</span></button>`)
    .join('');
  return `<div class="pop-head">${reply ? 'Answer' : 'Talk to'} ${app.thingHtml(id)}</div><div class="talk">${list}</div>`;
}

/**
 * The closer look, beside whatever it is a look at. `show` opens it for a thing at an element; a pinned one
 * stays until closed, an unpinned one (pointing) goes when the pointer leaves both.
 */
export class Cards {
  constructor(app, el) {
    this.app = app;
    this.el = el;
    /** `{ id, pinned, anchor, rect, offers, past }` or null. */
    this.c = null;
    this.timer = 0;
    this.seq = 0;
    el.addEventListener('pointerenter', () => clearTimeout(this.timer));
    el.addEventListener('pointerleave', (ev) => {
      if (ev.pointerType === 'mouse') this.leave();
    });
  }

  get id() {
    return this.c ? this.c.id : null;
  }

  /** The pointer came to rest on `anchor`, a reference to thing `id`. */
  point(id, anchor) {
    clearTimeout(this.timer);
    if (this.c && (this.c.pinned || this.c.id === id)) {
      if (this.c.id === id && !this.c.pinned) this.c.anchor = anchor;
      return;
    }
    this.timer = setTimeout(() => this.show(id, anchor, false), this.c ? 120 : HOVER_MS);
  }

  /** The pointer left a thing or the card. */
  leave() {
    clearTimeout(this.timer);
    if (this.c && !this.c.pinned) this.timer = setTimeout(() => this.close(), LEAVE_MS);
  }

  async show(id, anchor, pinned) {
    clearTimeout(this.timer);
    const seq = ++this.seq;
    const rect = anchor && anchor.getBoundingClientRect ? anchor.getBoundingClientRect() : null;
    this.c = { id, pinned, anchor, rect, offers: null, past: null };
    await this.app.ensurePercepts([id]);
    if (seq !== this.seq) return;
    this.render();
    await this.load();
  }

  async load() {
    const c = this.c;
    if (!c) return;
    const seq = this.seq;
    const app = this.app;
    try {
      const [offers, past] = await Promise.all([
        app.req({ type: 'offers', entity: c.id }).then((r) => r.offers),
        c.pinned && c.id === app.world.player ? app.req({ type: 'past' }).then((r) => r.past).catch(() => null) : null,
      ]);
      if (seq !== this.seq || !this.c) return;
      this.c.offers = offers;
      this.c.past = past;
      this.render();
    } catch {
      /* the card shows what is known */
    }
  }

  close() {
    clearTimeout(this.timer);
    this.seq++;
    this.c = null;
    this.render();
  }

  render() {
    const c = this.c;
    const sheet = !!c && c.pinned && sheetLayout();
    if (!c) {
      this.el.hidden = true;
      this.el.innerHTML = '';
      this.app.syncScrim();
      return;
    }
    this.el.hidden = false;
    this.el.classList.toggle('sheet', sheet);
    this.el.classList.toggle('pinned', c.pinned);
    morph(this.el, cardView(this.app, c));
    this.app.syncScrim();
    if (sheet) {
      this.el.style.left = this.el.style.top = '';
      return;
    }
    const a = c.anchor && c.anchor.isConnected ? c.anchor.getBoundingClientRect() : c.rect;
    if (a) c.rect = a;
    const r = this.el.getBoundingClientRect();
    const box = a || { left: innerWidth / 2 - r.width / 2, right: innerWidth / 2, top: innerHeight / 3, bottom: innerHeight / 3 };
    const left = Math.max(8, Math.min(box.left, innerWidth - r.width - 8));
    const below = box.bottom + 6 + r.height <= innerHeight - 8;
    const top = below ? box.bottom + 6 : Math.max(8, box.top - r.height - 6);
    this.el.style.left = `${left}px`;
    this.el.style.top = `${top}px`;
  }
}

