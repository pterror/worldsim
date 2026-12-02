// Putting things where they go by dragging them: from what one wears into a wardrobe, from the table into a
// bag, onto oneself to pick it up, into the room to put it down. With a mouse a drag starts once the
// pointer moves; on a touch screen with a long press, so that swiping still scrolls.
//
// Where a thing may go is marked `data-drop` with the entity it goes to: a container, a person, oneself, or
// the place one is in. What a drop does is the request the simulation offers for that pair, checked before
// it is let go (`dropRequest`); nothing is decided here that the server does not offer.

import { esc } from './present.js';
import { icon } from './icons.js';

const MOUSE_SLOP = 6;
const TOUCH_SLOP = 10;
const LONG_PRESS_MS = 380;

function sameTargets(a, b) {
  return a.length === b.length && a.every((x, i) => x === b[i]);
}

/**
 * What dropping `x` on `t` does, as `{ request, ok, say }`, or null if nothing would. Onto the place one is
 * in: putting it down there; onto oneself: taking it; onto anything else: an offer of `x`'s that involves
 * `t`, or an offer of `t`'s that leaves a slot for something, with `x` in it.
 */
export async function dropRequest(app, x, t) {
  const w = app.world;
  if (x === t || w.container(w.get(x)) === t) return null;
  const offers = async (id) => (await app.req({ type: 'offers', entity: id })).offers;
  const own = await offers(x);
  const cands = [];
  if (t === app.place) {
    cands.push(...own.filter((o) => !o.at && o.request.action === 'base:put' && sameTargets(o.request.targets, [x])).map((o) => o.request));
  } else if (t === w.player) {
    cands.push(...own.filter((o) => !o.at && o.request.action === 'base:take').map((o) => o.request));
  } else {
    const involves = (r) => [...(r.targets || []), ...(r.refs || [])].includes(t);
    cands.push(...own.filter((o) => !o.at && involves(o.request)).map((o) => o.request));
    for (const o of await offers(t)) {
      if (!o.at || o.at.kind !== 'target' || o.request.action === 'base:speak') continue;
      const targets = [...(o.request.targets || [])];
      targets.splice(o.at.index, 0, t);
      const free = targets.indexOf(undefined);
      if (free >= 0) targets[free] = x;
      else if (o.at.index > 0 && targets[0] !== x) targets.unshift(x);
      else continue;
      cands.push({ ...o.request, targets: targets.filter((v) => v !== undefined) });
    }
  }
  let first = null;
  for (const request of cands) {
    const r = await app.req({ type: 'check', request });
    if (r.ok) return { request, ok: true };
    if (!first) first = { request, ok: false, say: r.say || "That doesn't go there." };
  }
  return first;
}

export class Dragging {
  constructor(app) {
    this.app = app;
    this.press = null;
    this.drag = null;
    /** Drop results by "thing>target", for the drag under way. */
    this.results = new Map();
    this.ghost = document.createElement('div');
    this.ghost.className = 'drag-ghost';
    this.ghost.hidden = true;
    document.body.appendChild(this.ghost);
    document.addEventListener('pointerdown', (ev) => this.down(ev));
    document.addEventListener('pointermove', (ev) => this.move(ev));
    document.addEventListener('pointerup', (ev) => this.up(ev));
    document.addEventListener('pointercancel', () => this.cancel());
    // References are links, which the browser would otherwise drag as URLs (and cancel the pointer).
    document.addEventListener('dragstart', (ev) => {
      if (ev.target.closest && ev.target.closest('a.ent')) ev.preventDefault();
    });
    // A long press that became a drag must not scroll the page as the finger moves.
    document.addEventListener('touchmove', (ev) => this.drag && ev.cancelable && ev.preventDefault(), { passive: false });
    document.addEventListener('contextmenu', (ev) => {
      if (this.drag || this.press?.type === 'touch') ev.preventDefault();
    });
    // The click that ends a drag is not a click on the thing.
    document.addEventListener(
      'click',
      (ev) => {
        if (this.swallow) {
          this.swallow = false;
          ev.preventDefault();
          ev.stopPropagation();
        }
      },
      true,
    );
  }

  /** Whether `id` can be picked up and moved at all: a thing, not a person or a place. */
  movable(id) {
    const w = this.app.world;
    const e = w.get(id);
    return !!e && !w.isPerson(e) && !w.has(e, 'base:Place') && w.has(e, 'base:Item');
  }

  down(ev) {
    if (ev.button !== 0 || this.app.running) return;
    const el = ev.target.closest && ev.target.closest('a.ent[data-ent]');
    if (!el || !el.closest('#you, #here, #card')) return;
    const id = Number(el.getAttribute('data-ent'));
    if (!this.movable(id)) return;
    this.press = { id, el, x: ev.clientX, y: ev.clientY, type: ev.pointerType, pointer: ev.pointerId };
    if (ev.pointerType !== 'mouse') {
      this.press.timer = setTimeout(() => this.start(this.press.x, this.press.y), LONG_PRESS_MS);
    }
  }

  move(ev) {
    const p = this.press;
    if (this.drag) {
      if (ev.pointerId !== this.drag.pointer) return;
      this.over(ev.clientX, ev.clientY);
      return;
    }
    if (!p || ev.pointerId !== p.pointer) return;
    const d = Math.hypot(ev.clientX - p.x, ev.clientY - p.y);
    if (p.type === 'mouse') {
      if (d > MOUSE_SLOP) this.start(ev.clientX, ev.clientY);
    } else if (d > TOUCH_SLOP) {
      clearTimeout(p.timer);
      this.press = null;
    }
  }

  start(x, y) {
    const p = this.press;
    if (!p) return;
    clearTimeout(p.timer);
    this.drag = { ...p, target: null };
    this.results.clear();
    this.app.cards.close();
    navigator.vibrate?.(12);
    this.ghost.innerHTML = `<div class="ghost-thing">${this.app.thingHtml(p.id)}</div><div class="ghost-say"></div>`;
    this.ghost.hidden = false;
    document.body.classList.add('dragging');
    this.over(x, y);
  }

  over(x, y) {
    const d = this.drag;
    this.ghost.style.transform = `translate(${x + 14}px, ${y + 10}px)`;
    this.ghost.hidden = true;
    const under = document.elementFromPoint(x, y);
    this.ghost.hidden = false;
    const zone = under && under.closest('[data-drop]');
    const t = zone ? Number(zone.getAttribute('data-drop')) : null;
    if (zone !== d.zone) {
      d.zone?.classList.remove('drop-ok', 'drop-no', 'drop-wait');
      d.zone = zone;
      d.target = t;
      if (zone) this.judge(zone, t);
      else this.say('');
    }
  }

  async judge(zone, t) {
    const d = this.drag;
    const key = `${d.id}>${t}`;
    zone.classList.add('drop-wait');
    this.say('');
    if (!this.results.has(key)) this.results.set(key, dropRequest(this.app, d.id, t).catch(() => null));
    const r = await this.results.get(key);
    if (this.drag !== d || d.zone !== zone) return;
    zone.classList.remove('drop-wait');
    zone.classList.add(r && r.ok ? 'drop-ok' : 'drop-no');
    this.say(r ? (r.ok ? this.app.phraseHtml(r.request) : esc(r.say)) : '', r && r.ok);
  }

  say(html, ok = false) {
    const el = this.ghost.querySelector('.ghost-say');
    if (!el) return;
    el.innerHTML = html ? `${icon(ok ? 'mdi:arrow-down-bold' : 'mdi:cancel')}<span>${html}</span>` : '';
    el.className = `ghost-say ${ok ? 'ok' : 'no'}`;
  }

  async up(ev) {
    const p = this.press;
    if (p) clearTimeout(p.timer);
    this.press = null;
    const d = this.drag;
    if (!d || ev.pointerId !== d.pointer) return;
    this.swallow = true;
    setTimeout(() => (this.swallow = false), 0);
    const zone = d.zone;
    const key = `${d.id}>${d.target}`;
    this.cancel();
    if (!zone) return;
    const r = await this.results.get(key);
    if (r && r.ok) this.app.perform(r.request, zone);
    else if (r) this.app.say(r.say, zone);
  }

  cancel() {
    const d = this.drag;
    if (this.press) clearTimeout(this.press.timer);
    this.press = null;
    this.drag = null;
    if (d?.zone) d.zone.classList.remove('drop-ok', 'drop-no', 'drop-wait');
    this.ghost.hidden = true;
    document.body.classList.remove('dragging');
  }
}
