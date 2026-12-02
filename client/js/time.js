// Waiting, with real controls for time: for a length of time (hours and minutes, typed or stepped), until a
// time of day on a given day, or for someone to arrive, leave or be done. All are `base:wait`; being spoken
// to cuts any of them short. The choices for whom and what for come from the wait's form and from the people
// the player can refer to.

import { esc, fmtClock, fmtDur } from './present.js';
import { icon } from './icons.js';
import { plain } from './rich.js';

const DAY_MS = 86_400_000;
const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];

/** Start of the world's day containing `ms` (the world's clock reads as UTC). */
function dayStart(ms) {
  return Math.floor(ms / DAY_MS) * DAY_MS;
}

export class WaitPanel {
  constructor(app) {
    this.app = app;
    this.h = 0;
    this.m = 30;
    /** "HH:MM", and how many days from today. */
    this.time = '';
    this.day = 0;
    this.who = '';
    this.event = '';
  }

  /** Readies the panel for opening now: the time to wait until starts at the next whole hour. */
  reset() {
    const now = this.app.world.now;
    const next = new Date(Math.ceil((now + 60_000) / 3_600_000) * 3_600_000);
    this.time = `${String(next.getUTCHours()).padStart(2, '0')}:00`;
    this.day = Math.round((dayStart(next.getTime()) - dayStart(now)) / DAY_MS);
    const ev = this.events();
    if (!ev.includes(this.event)) this.event = ev[0] || '';
  }

  /** The wait's `until_they` choices, as its form gives them. */
  events() {
    const form = this.app.world.actions.get('base:wait')?.form;
    return form?.params.find((p) => p.key === 'until_they')?.options || [];
  }

  minutes() {
    return Math.max(0, Number(this.h) || 0) * 60 + Math.max(0, Number(this.m) || 0);
  }

  untilMs() {
    const [hh, mm] = this.time.split(':').map(Number);
    if (!Number.isFinite(hh) || !Number.isFinite(mm)) return null;
    return dayStart(this.app.world.now) + this.day * DAY_MS + hh * 3_600_000 + mm * 60_000;
  }

  people() {
    const app = this.app;
    const w = app.world;
    const seen = new Set();
    return app.referents
      .filter((r) => r.id !== w.player && w.isPerson(w.get(r.id)) && !seen.has(r.id) && seen.add(r.id))
      .map((r) => ({ id: r.id, name: plain(app.percept(r.id)?.name) || w.name(r.id), here: app.here.includes(r.id) }))
      .sort((a, b) => Number(b.here) - Number(a.here) || a.name.localeCompare(b.name));
  }

  html() {
    const now = this.app.world.now;
    const mins = this.minutes();
    const until = this.untilMs();
    const step = (field, d, label) =>
      `<button class="step" data-wait-step="${field}:${d}" aria-label="${esc(label)}">${icon(d > 0 ? 'mdi:plus' : 'mdi:minus')}</button>`;
    const days = Array.from({ length: 7 }, (_, i) => {
      const label = i === 0 ? 'today' : i === 1 ? 'tomorrow' : DAYS[new Date(dayStart(now) + i * DAY_MS).getUTCDay()];
      return `<option value="${i}"${i === this.day ? ' selected' : ''}>${label}</option>`;
    }).join('');
    const people = this.people();
    const whoOpts = [`<option value=""${this.who === '' ? ' selected' : ''}>anyone</option>`]
      .concat(people.map((p) => `<option value="${p.id}"${String(p.id) === this.who ? ' selected' : ''}>${esc(p.name)}${p.here ? ' (here)' : ''}</option>`))
      .join('');
    const evOpts = this.events()
      .map((e) => `<option value="${esc(e)}"${e === this.event ? ' selected' : ''}>${esc(e)}</option>`)
      .join('');
    const untilNote =
      until === null ? '' : until <= now ? '<span class="tone-bad">that time has gone</span>' : `in ${esc(fmtDur(until - now))}`;
    return `<div class="pop-head">${icon('mdi:timer-sand')}Wait</div>
      <div class="wait">
        <section class="wait-row">
          <h4>For</h4>
          <div class="dur">
            ${step('h', -1, 'One hour less')}<input class="num-in" data-wait-field="h" type="number" inputmode="numeric" min="0" max="720" value="${esc(this.h)}" aria-label="Hours"><span class="unit">h</span>${step('h', 1, 'One hour more')}
            ${step('m', -5, 'Five minutes less')}<input class="num-in" data-wait-field="m" type="number" inputmode="numeric" min="0" max="59" value="${esc(this.m)}" aria-label="Minutes"><span class="unit">min</span>${step('m', 5, 'Five minutes more')}
          </div>
          <div class="wait-go"><span class="note">until ${mins > 0 ? fmtClock(now + mins * 60_000) : '…'}</span><button class="btn" data-wait-go="for"${mins > 0 ? '' : ' disabled'}>Wait</button></div>
        </section>
        <section class="wait-row">
          <h4>Until</h4>
          <div class="dur"><input class="time-in" data-wait-field="time" type="time" value="${esc(this.time)}" aria-label="Time"><select data-wait-field="day" aria-label="Day">${days}</select></div>
          <div class="wait-go"><span class="note">${untilNote}</span><button class="btn" data-wait-go="until"${until !== null && until > now ? '' : ' disabled'}>Wait</button></div>
        </section>
        <section class="wait-row">
          <h4>For someone</h4>
          <div class="dur"><select data-wait-field="who" aria-label="Whom">${whoOpts}</select><span class="unit">until they</span><select data-wait-field="event" aria-label="Until they">${evOpts}</select></div>
          <div class="wait-go"><span class="note">or until something else needs you</span><button class="btn" data-wait-go="who">Wait</button></div>
        </section>
      </div>`;
  }

  /** A field changed (`input`/`change` in the panel). Returns whether the panel should be drawn again. */
  field(el) {
    const k = el.getAttribute('data-wait-field');
    const v = el.value;
    if (k === 'h') this.h = v;
    else if (k === 'm') this.m = v;
    else if (k === 'time') {
      this.time = v;
      const u = this.untilMs();
      if (this.day === 0 && u !== null && u <= this.app.world.now) this.day = 1;
    } else if (k === 'day') this.day = Number(v);
    else if (k === 'who') this.who = v;
    else if (k === 'event') this.event = v;
    return true;
  }

  /** Puts the state into fields the player is not typing in (a drawn value does not replace a typed one). */
  sync(root) {
    for (const el of root.querySelectorAll('[data-wait-field]')) {
      if (el === document.activeElement) continue;
      const v = String(this[el.getAttribute('data-wait-field')]);
      if (el.value !== v) el.value = v;
    }
  }

  stepBy(spec) {
    const [k, d] = spec.split(':');
    let total = this.minutes() + Number(d) * (k === 'h' ? 60 : 1);
    if (k === 'm' && Number(d) > 0) total = Math.ceil(total / 5) * 5;
    if (k === 'm' && Number(d) < 0) total = Math.floor((this.minutes() - 1) / 5) * 5;
    total = Math.max(0, total);
    this.h = Math.floor(total / 60);
    this.m = total % 60;
  }

  /** The wait the panel describes, for how it is to be waited (`for`, `until`, `who`). */
  request(how) {
    const params = {};
    const targets = [];
    if (how === 'for') params.minutes = this.minutes();
    else if (how === 'until') params.until = this.untilMs();
    else {
      if (this.who) targets.push(Number(this.who));
      if (this.event) params.until_they = this.event;
    }
    return { action: 'base:wait', targets, refs: [], params };
  }
}
