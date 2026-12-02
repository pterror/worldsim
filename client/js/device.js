// Devices are things whose screens one uses. Opening one shows it as the device it is: a phone in the hand
// with a keyboard on its screen, a laptop with its keyboard below, a television on the wall. Its apps are
// the ways it affords being used (scrolling a feed, posting, watching, listening, writing), all alike; what
// is in them is what the server says the screen shows (`screen`): a feed of the posts of people one knows,
// the shows, films and songs it plays. Choosing one does it. An app that needs something said (a post, a
// recipe) is typed on the device's keyboard, with the same structured composer as everywhere else.

import { esc, fmtClock, ago } from './present.js';
import { icon } from './icons.js';
import { rich } from './rich.js';
import { morph } from './morph.js';
import { Composer, matches } from './compose.js';
import { ref } from './views.js';

const KEY_ROWS = ['qwertyuiop', 'asdfghjkl', 'zxcvbnm'];

/** A keyboard; keys are `data-k`, pressed without taking focus from what is being typed in. */
function keyboard(form) {
  const rows = KEY_ROWS.map((r, i) => {
    const keys = [...r].map((c) => `<button class="key" data-k="${c}">${c}</button>`).join('');
    const lead = i === 2 ? `<button class="key wide" data-k="Tab" title="Next part">${icon('mdi:keyboard-tab')}</button>` : '';
    const tail = i === 2 ? `<button class="key wide" data-k="Backspace" title="Delete">${icon('mdi:backspace-outline')}</button>` : '';
    return `<div class="krow">${lead}${keys}${tail}</div>`;
  }).join('');
  const nums = form === 'laptop' ? `<div class="krow">${[...'1234567890'].map((c) => `<button class="key" data-k="${c}">${c}</button>`).join('')}</div>` : '';
  const bottom = `<div class="krow"><button class="key wide" data-k=":">:</button><button class="key space" data-k=" ">space</button><button class="key wide" data-k="Enter" title="Done">${icon(
    'mdi:keyboard-return',
  )}</button></div>`;
  return `<div class="keyboard kb-${form}" aria-label="Keyboard">${nums}${rows}${bottom}</div>`;
}

export class Devices {
  constructor(app, el) {
    this.app = app;
    this.el = el;
    /** `{ id, form, sections, offers, how }` while a device is open, `how` the app in front. */
    this.d = null;
    this.composer = null;
    el.addEventListener('pointerdown', (ev) => {
      if (ev.target.closest('[data-k]')) ev.preventDefault();
    });
    el.addEventListener('click', (ev) => this.click(ev));
  }

  get open() {
    return !!this.d;
  }

  async show(id) {
    this.d = { id, form: 'handheld', sections: [], offers: [], how: null };
    this.el.hidden = false;
    await this.load();
  }

  async load() {
    const d = this.d;
    if (!d) return;
    const app = this.app;
    try {
      const [screen, offers] = await Promise.all([
        app.req({ type: 'screen', entity: d.id }),
        app.req({ type: 'offers', entity: d.id }).then((r) => r.offers),
      ]);
      if (this.d !== d) return;
      d.form = screen.form || 'handheld';
      d.sections = screen.sections || [];
      d.offers = offers.filter((o) => o.request.how && (o.request.targets || [])[0] === d.id);
    } catch (e) {
      app.say(e.message);
    }
    this.render();
  }

  close() {
    this.d = null;
    this.composer = null;
    this.el.hidden = true;
    this.el.innerHTML = '';
  }

  /** The apps: each way the device affords being used, once. */
  apps() {
    const seen = new Set();
    const out = [];
    for (const o of this.d.offers) {
      const how = o.request.how;
      if (seen.has(how)) continue;
      seen.add(how);
      const v = this.app.composer.verbs.find((x) => x.how === how);
      out.push({ how, offer: o, label: v?.label || how, icon: v?.icon || 'mdi:application', verb: v });
    }
    return out;
  }

  render() {
    const d = this.d;
    if (!d) return;
    morph(this.el, this.html());
    this.mountComposer();
  }

  html() {
    const d = this.d;
    const app = this.app;
    const now = app.world.now;
    const apps = this.apps();
    const cur = d.how && apps.find((a) => a.how === d.how);
    const status = `<div class="statusbar"><span>${fmtClock(now)}</span><span class="sb-icons">${icon('mdi:signal-cellular-3')}${icon('mdi:wifi')}${icon(
      'mdi:battery-70',
    )}</span></div>`;
    const body = cur ? this.appView(cur) : this.home(apps);
    const typing = cur && this.typing(cur);
    const kbd = typing && d.form === 'handheld' ? keyboard('handheld') : '';
    const screen = `<div class="screen">${d.form === 'wall' ? '' : status}<div class="screen-body" data-key="body-${esc(d.how || 'home')}">${body}</div>${kbd}</div>`;
    const name = app.thingHtml(d.id);
    let frame;
    if (d.form === 'laptop') {
      frame = `<div class="laptop"><div class="lid">${screen}</div><div class="deck">${keyboard('laptop')}<div class="trackpad"></div></div></div>`;
    } else if (d.form === 'wall') {
      frame = `<div class="tv"><div class="tv-bezel">${screen}</div><div class="tv-stand"></div></div>`;
    } else {
      frame = `<div class="phone"><div class="phone-bezel">${screen}<button class="home-bar" data-dev-home title="Home" aria-label="Home"></button></div></div>`;
    }
    return `<div class="device-scrim" data-dev-close></div><div class="device-wrap form-${esc(d.form)}" role="dialog" aria-label="Screen">
      <div class="device-top"><span class="device-name">${name}</span><button class="btn small" data-dev-close>${icon('mdi:close')}Put it away</button></div>
      ${frame}
    </div>`;
  }

  home(apps) {
    if (!apps.length) return '<p class="screen-empty">Nothing on it you can use just now.</p>';
    return `<div class="app-grid">${apps
      .map((a) => `<button class="app" data-dev-app="${esc(a.how)}"><span class="app-icon">${icon(a.icon)}</span><span class="app-label vl">${esc(a.label)}</span></button>`)
      .join('')}</div>`;
  }

  /** Whether an app is typed into: it needs more said than choosing from what the screen shows. */
  typing(a) {
    return !a.offer.ok && !this.d.sections.some((s) => s.how === a.how);
  }

  appView(a) {
    const d = this.d;
    const app = this.app;
    const doing = app.doing()?.request;
    const head = `<div class="app-head"><button class="back" data-dev-home aria-label="Back">${icon('mdi:arrow-left')}</button><span class="app-title vl">${esc(
      a.label,
    )}</span></div>`;
    if (this.typing(a)) return `${head}<div class="dev-compose" data-keep data-key="compose-${esc(a.how)}"></div>`;
    const busy = doing && matches({ action: a.offer.request.action, how: a.how, fixed: {} }, doing);
    const go = a.offer.ok
      ? `<div class="app-action"><button class="btn" data-dev-do="${esc(a.how)}">${icon(a.icon)}<span class="vl">${esc(a.label)}</span></button>${
          busy ? '<span class="now">You are doing this</span>' : ''
        }</div>`
      : '';
    const sections = d.sections
      .filter((s) => s.how === a.how)
      .map((s) => {
        const entries = s.entries.length
          ? s.entries.map((e, i) => this.entry(s, e, i, doing)).join('')
          : `<p class="screen-empty">${s.key === 'social:feed' ? 'No posts from anyone you know.' : 'Nothing here.'}</p>`;
        return `<section class="app-sec"><h4>${esc(s.label)}</h4><div class="entries">${entries}</div></section>`;
      })
      .join('');
    return `${head}<div class="app-body">${go}${sections}</div>`;
  }

  entry(s, e, i, doing) {
    const app = this.app;
    const by = e.by !== undefined ? `<span class="by">${e.by === app.world.player ? '<b class="you">You</b>' : ref(app, e.by)}</span>` : '';
    const at = e.at !== undefined ? `<small>${esc(ago(e.at, app.world.now))}</small>` : '';
    const note = e.note ? `<small>${rich(e.note)}</small>` : '';
    const playing = e.request && doing && JSON.stringify(doing.refs) === JSON.stringify(e.request.refs) && doing.how === e.request.how;
    const text = `<span class="entry-text">${rich(e.text)}</span>`;
    const inner = `${by || at ? `<div class="entry-meta">${by}${at}</div>` : ''}${text}${note}${playing ? `<span class="now">${icon('mdi:play')}Now</span>` : ''}`;
    const cls = `entry ${e.seen ? 'seen' : ''} ${playing ? 'playing' : ''}`;
    return e.request
      ? `<button class="${cls}" data-dev-entry="${esc(s.key)}|${i}">${inner}</button>`
      : `<div class="${cls}">${inner}</div>`;
  }

  /** Puts a composer, loaded with the app's offer, into the typing area once it is drawn. */
  mountComposer() {
    const host = this.el.querySelector('.dev-compose');
    if (!host) {
      this.composer = null;
      return;
    }
    if (host.firstChild && this.composer) return;
    const a = this.apps().find((x) => x.how === this.d.how);
    if (!a || !a.verb) return;
    this.composer = new Composer(this.app, host, this.app.composer, () => this.go(null));
    this.composer.input.setAttribute('inputmode', this.d.form === 'handheld' ? 'none' : 'text');
    this.composer.loadOffer(a.verb, a.offer, this.d.id);
    this.composer.input.focus();
  }

  /** A key on the device's keyboard: what the same key on a real one does in the composer. */
  press(k) {
    const c = this.composer;
    if (!c) return;
    const input = c.input;
    input.focus();
    let prevented = false;
    if (k.length > 1 || k === ' ') {
      c.key({ key: k, shiftKey: false, altKey: false, preventDefault: () => (prevented = true) });
      if (prevented) return;
    }
    if (k === 'Backspace') input.value = input.value.slice(0, -1);
    else if (k.length === 1) input.value += k;
    else return;
    input.dispatchEvent(new Event('input'));
  }

  go(how) {
    this.d.how = how;
    this.composer = null;
    this.render();
  }

  click(ev) {
    const t = ev.target;
    const on = (sel) => t.closest(sel);
    let el;
    if ((el = on('[data-k]'))) return this.press(el.getAttribute('data-k'));
    if (on('[data-dev-close]')) return this.close();
    if (on('[data-dev-home]')) return this.go(null);
    if ((el = on('[data-dev-app]'))) return this.go(el.getAttribute('data-dev-app'));
    if ((el = on('[data-dev-do]'))) {
      const a = this.apps().find((x) => x.how === el.getAttribute('data-dev-do'));
      if (a) this.app.perform(a.offer.request, el);
      return;
    }
    if ((el = on('[data-dev-entry]'))) {
      const [key, i] = el.getAttribute('data-dev-entry').split('|');
      const e = this.d.sections.find((s) => s.key === key)?.entries[Number(i)];
      if (e?.request) this.app.perform(e.request, el);
    }
  }
}
