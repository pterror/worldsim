// worldsim web client: connects to worldsim-server, plays one person in first person, and keeps every view
// showing the current state of the world in place.

import { Connection } from './net.js';
import { World } from './world.js';
import { morph } from './morph.js';
import { Composer } from './compose.js';
import { Inspector } from './inspector.js';
import { topbar, selfView, hereView, asideView, refusalNotice } from './views.js';
import { esc, apparentAge, fmtDur, valueView } from "./present.js";
import { parseNumber } from './compose.js';

const PROTOCOL = 1;
/** The longest a single "continue" runs before giving control back, even if nothing calls for the player. */
const TURN_LIMIT_MS = 24 * 3_600_000;
const STORAGE_KEY = 'worldsim.as';
/** How long something said to the player stays waiting for an answer. */
const ADDRESSED_FRESH_MS = 2 * 3_600_000;

class App {
  constructor() {
    this.world = new World();
    this.status = 'connecting';
    this.referents = [];
    this.referentById = new Map();
    this.place = undefined;
    this.placeChain = [];
    this.here = [];
    this.byContainer = new Map();
    this.options = [];
    this.addressed = [];
    this.leftRecently = [];
    this.perceived = new Map();
    this.facts = new Map();
    this.notice = null;
    this.lastTurn = null;
    this.running = false;
    this.inspector = new Inspector(this);
    this.el = {
      top: document.getElementById('top'),
      self: document.getElementById('self'),
      here: document.getElementById('here'),
      aside: document.getElementById('aside'),
      insp: document.getElementById('inspector'),
      composer: document.getElementById('composer'),
      menu: document.getElementById('menu'),
      overlay: document.getElementById('overlay'),
    };
    this.composer = new Composer(this, this.el.composer);
    this.renderQueued = false;
  }

  req(body) {
    return this.conn.request(body);
  }

  serverUrl() {
    const p = new URLSearchParams(location.search).get('server');
    if (p) return p;
    if (location.protocol === 'http:' || location.protocol === 'https:')
      return `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}`;
    return 'ws://127.0.0.1:7878';
  }

  async start() {
    this.conn = new Connection(this.serverUrl(), (m) => this.push(m), (s) => {
      this.status = s;
      if (s === 'closed') this.showOverlay(`<h1>Disconnected</h1><p>The server closed the connection.</p><p><button class="tbtn primary" onclick="location.reload()">Reconnect</button></p>`);
      this.render();
    });
    try {
      await this.conn.open();
    } catch (e) {
      this.showOverlay(`<h1>Cannot reach the server</h1><p>${esc(e.message)}</p><p>Start it with <code>worldsim-server serve</code>, or pass <code>?server=ws://host:port</code>.</p>`);
      return;
    }
    const welcome = await this.req({ type: 'hello', protocol: PROTOCOL });
    this.world.welcome(welcome);
    await this.composer.buildVerbs();
    this.bindEvents();
    const wanted = new URLSearchParams(location.search).get('as') || storageGet(STORAGE_KEY);
    if (wanted && (await this.control(wanted))) return;
    await this.chooseCharacter();
  }

  async chooseCharacter() {
    const w = this.world;
    const q = await this.req({ type: 'query', with: ['base:Person', 'base:Agent'] });
    const got = q.entities.length ? await this.req({ type: 'get', entities: q.entities }) : { entities: [] };
    got.entities.forEach((e) => w.put(e));
    const places = [...new Set(got.entities.map((e) => w.container(e)).filter((x) => x !== undefined))];
    if (places.length) (await this.req({ type: 'get', entities: places })).entities.forEach((e) => w.put(e));
    const people = got.entities.sort((a, b) => w.name(a).localeCompare(w.name(b)));
    this.showOverlay(`<h1>Who are you?</h1><p class="dim">You play one person among everyone else, with exactly what they can do.</p>
      <div class="choose">${people
        .map(
          (p) => `<button class="pick" data-pick="${esc(p.def || p.id)}"><b>${esc(w.name(p))}</b><span>${w.ageYears(p) ?? '?'} · ${esc(
            apparentAge(w.ageYears(p)),
          )}</span><small>${esc(w.name(w.container(p)))}</small></button>`,
        )
        .join('')}</div>`);
  }

  async control(who) {
    try {
      const r = await this.req({ type: 'control', entity: /^\d+$/.test(String(who)) ? Number(who) : who });
      this.world.player = r.entity;
      storageSet(STORAGE_KEY, String(who));
    } catch (e) {
      this.notice = { kind: 'refused', text: `Cannot play ${who}: ${e.message}` };
      return false;
    }
    this.hideOverlay();
    await this.turn({ type: 'advance', until: 'input', ms: 0 });
    return true;
  }

  // ----- pushes -----------------------------------------------------------------------------------

  push(m) {
    const w = this.world;
    if (m.time) w.setTime(m.time);
    if (m.type === 'changes') {
      for (const e of m.entities) w.put(e);
      for (const id of m.gone) w.forget(id);
    } else if (m.type === 'signals') {
      for (const s of m.signals) this.signal(s.signal, s.data, m.time.ms);
    }
    // Another connection moved the world on: re-read what the player perceives.
    if (!this.running && w.player !== null && (m.type === "signals" || m.type === "changes")) this.refreshSoon();
    this.render();
  }

  refreshSoon() {
    clearTimeout(this.refreshTimer);
    this.refreshTimer = setTimeout(async () => {
      if (this.running) return;
      try {
        await this.refresh();
      } catch (e) {
        this.notice = { kind: "refused", text: e.message };
      }
      this.render();
    }, 120);
  }

  /** Records a signal, and what the player perceived of it: things happening where they are. */
  signal(name, data, at) {
    const w = this.world;
    w.signal(name, data, at);
    const me = w.player;
    const here = this.place;
    const perceive = (id, kind, value) => {
      let s = this.perceived.get(id);
      if (!s) this.perceived.set(id, (s = {}));
      s[kind] = value;
    };
    if (name === 'base:Uttered') {
      if (data.place === here || data.speaker === me) perceive(data.speaker, 'said', { data, at });
      if (data.speaker !== me && (data.to || []).includes(me)) this.addressed.push({ ...data, at });
      if (data.speaker === me) this.addressed = this.addressed.filter((a) => !(data.to || []).includes(a.speaker));
    } else if (name === 'base:Moved') {
      if (data.who === me) {
        this.leftRecently = [];
        return;
      }
      if (data.from === here && data.to !== here) {
        this.leftRecently = [{ who: data.who, to: data.to, at }, ...this.leftRecently.filter((l) => l.who !== data.who)].slice(0, 8);
      }
      if (data.to === here) {
        perceive(data.who, 'arrived', at);
        this.leftRecently = this.leftRecently.filter((l) => l.who !== data.who);
      }
    }
  }

  // ----- turns ------------------------------------------------------------------------------------

  doing() {
    const me = this.world.get(this.world.player);
    return me ? this.world.comp(me, 'base:Doing') : undefined;
  }

  /** Starts an action for the player, then runs the world until the player must act again. */
  async perform(request) {
    if (this.running) return false;
    try {
      const r = await this.req({ type: 'act', request, interrupt: !!this.doing() });
      if (r.type === 'refused') {
        this.notice = refusalNotice(r);
        this.render();
        return false;
      }
    } catch (e) {
      this.notice = { kind: 'refused', text: e.message };
      this.render();
      return false;
    }
    this.notice = null;
    await this.turn({ type: 'advance', until: 'input', ms: TURN_LIMIT_MS });
    return true;
  }

  async wait(minutes) {
    return this.perform({ action: 'base:wait', targets: [], refs: [], params: { minutes } });
  }

  async turn(advance) {
    if (this.running) return;
    this.running = true;
    document.body.classList.add('running');
    const before = this.world.now;
    try {
      const r = await this.req(advance);
      this.world.setTime(r.time);
      const ms = this.world.now - before;
      let why = "";
      if (r.awaiting.includes(this.world.player)) why = ms > 0 ? "your move" : "";
      else if (r.awaiting.length) why = "paused: another player must act";
      else why = `no call for you in ${fmtDur(advance.ms || 0)}`;
      this.lastTurn = ms > 0 || why ? { ms, why } : this.lastTurn;
      await this.refresh();
    } catch (e) {
      this.notice = { kind: 'refused', text: e.message };
    } finally {
      this.running = false;
      document.body.classList.remove('running');
      this.render();
    }
  }

  /** Re-reads what the player perceives: their place, what is in it, what they carry, nearby places. */
  async refresh() {
    const w = this.world;
    const [refs, options, me] = await Promise.all([
      this.req({ type: 'referents' }),
      this.req({ type: 'options' }),
      this.req({ type: 'get', entities: [w.player] }),
    ]);
    me.entities.forEach((e) => w.put(e));
    this.referents = refs.referents.map((r) => {
      w.put(r.entity);
      return { id: r.entity.id, source: r.source, labels: r.labels || [r.source] };
    });
    this.referentById = new Map(this.referents.map((r) => [r.id, r]));
    this.options = options.options;
    this.addressed = this.addressed.filter((a) => w.now - a.at < ADDRESSED_FRESH_MS);
    this.composer.choices.clear();

    this.byContainer = new Map();
    for (const id of [w.player, ...this.referents.map((r) => r.id)]) {
      const c = w.container(w.get(id));
      if (c === undefined) continue;
      if (!this.byContainer.has(c)) this.byContainer.set(c, []);
      this.byContainer.get(c).push(id);
    }

    // The containment chain above the player, for where they are and what that is part of.
    const chain = [];
    let cur = w.container(w.get(w.player));
    while (cur !== undefined && chain.length < 16) {
      chain.push(cur);
      let e = w.get(cur);
      if (!e) {
        e = w.put((await this.req({ type: 'get', entities: [cur] })).entities[0]);
      }
      cur = w.container(e);
    }
    const placeIdx = chain.findIndex((id) => w.has(w.get(id), 'base:Place'));
    this.place = placeIdx < 0 ? undefined : chain[placeIdx];
    this.placeChain = placeIdx < 0 ? [] : chain.slice(placeIdx);
    this.here = this.byContainer.get(this.place) || [];
    // The player perceives themselves too: what of their body and clothes they can see and feel.
    const seen = [w.player, ...this.here.filter((id) => id !== w.player)];
    this.facts = new Map();
    const p = await this.req({ type: "perceive", entities: seen });
    for (const x of p.entities) this.facts.set(x.id, x.facts);

    // Entities that what is shown names (in suggestions, in what people here are doing or said) but that are
    // not otherwise known yet, so they show by name.
    const named = new Set();
    const addReq = (r) => r && [...(r.targets || []), ...(r.refs || [])].forEach((x) => named.add(x));
    this.options.forEach(addReq);
    for (const id of this.here) addReq(w.comp(w.get(id), "base:Doing")?.request);
    for (const a of this.addressed) [a.speaker, ...(a.to || []), ...(a.about || [])].forEach((x) => named.add(x));
    for (const s of this.perceived.values()) if (s.said) [...(s.said.data.to || []), ...(s.said.data.about || [])].forEach((x) => named.add(x));
    const unknown = [...named].filter((x) => typeof x === "number" && !w.get(x));
    if (unknown.length) {
      const got = await this.req({ type: "get", entities: unknown }).catch(() => ({ entities: [] }));
      got.entities.forEach((e) => w.put(e));
    }

    const body = w.comp(w.get(w.player), 'base:Body');
    if (body && body.parts.length) (await this.req({ type: 'get', entities: [body.plan, ...body.parts] })).entities.forEach((e) => w.put(e));
    if (this.inspector.open) await this.inspector.reload();
  }

  /** Whether any source labels `id` beyond where it is (`clothing:worn`, not `base:carried`). */
  labelled(id) {
    const r = this.referentById.get(id);
    return !!r && r.labels.some((l) => !l.startsWith('base:'));
  }

  contentsOf(id) {
    return this.byContainer.get(id) || [];
  }

  /**
   * What the player perceives of someone beyond what they are doing and holding: the facts the server's
   * perception views report (appearance, visible clothing and injuries, recognition), by whichever mods own them.
   */
  visibleOf(e) {
    const facts = this.facts.get(e.id) || [];
    if (!facts.length) return "";
    return `<dl class="kv facts">${facts
      .map((f) => `<dt title="${esc(f.group)}">${esc(f.label)}</dt><dd>${valueView(this.world, "", f.value)}</dd>`)
      .join("")}</dl>`;
  }

  // ----- rendering --------------------------------------------------------------------------------

  render() {
    if (this.renderQueued) return;
    this.renderQueued = true;
    requestAnimationFrame(() => {
      this.renderQueued = false;
      this.renderNow();
    });
  }

  renderNow() {
    if (this.world.player === null) return;
    morph(this.el.top, topbar(this));
    morph(this.el.self, selfView(this));
    morph(this.el.here, hereView(this));
    morph(this.el.aside, asideView(this));
    document.body.classList.toggle('inspecting', this.inspector.open);
    morph(this.el.insp, this.inspector.render());
    this.composer.render();
  }

  showOverlay(html) {
    this.el.overlay.innerHTML = `<div class="ov-card">${html}</div>`;
    this.el.overlay.hidden = false;
  }

  hideOverlay() {
    this.el.overlay.hidden = true;
    this.el.overlay.innerHTML = '';
  }

  // ----- entity menu ------------------------------------------------------------------------------

  openMenu(id, x, y) {
    const w = this.world;
    const { acting, about } = this.composer.verbsFor(id);
    const item = (v, asRef) =>
      `<button class="mi ${v.sexual ? 'sexual' : ''}" data-mverb="${esc(v.key)}" data-mref="${asRef ? 1 : 0}">${esc(v.label)}${
        v.via ? `<small>${esc(v.via)}</small>` : ''
      }</button>`;
    this.menuFor = id;
    this.el.menu.innerHTML = `<div class="m-head">${esc(w.name(id))}<a href="#" data-inspect="${id}" class="insp" title="inspect">⌕ inspect</a></div>
      ${acting.length ? `<div class="m-sec">do</div><div class="m-grid">${acting.map((v) => item(v, false)).join('')}</div>` : ''}
      ${about.length ? `<div class="m-sec">talk about it</div><div class="m-grid">${about.map((v) => item(v, true)).join('')}</div>` : ''}`;
    this.el.menu.hidden = false;
    const r = this.el.menu.getBoundingClientRect();
    this.el.menu.style.left = `${Math.min(x, innerWidth - r.width - 8)}px`;
    this.el.menu.style.top = `${Math.min(y, innerHeight - r.height - 8)}px`;
  }

  closeMenu() {
    this.el.menu.hidden = true;
    this.menuFor = null;
  }

  // ----- input ------------------------------------------------------------------------------------

  bindEvents() {
    document.addEventListener('click', (ev) => this.click(ev));
    document.addEventListener('keydown', (ev) => this.key(ev));
    document.addEventListener('keydown', (ev) => {
      const t = ev.target;
      if (ev.key === 'Enter' && t.classList && t.classList.contains('tb-custom')) {
        const m = parseNumber(t.value.trim().toLowerCase(), 'min');
        if (m && m > 0) {
          t.value = '';
          this.wait(m);
        }
      }
    });
    document.addEventListener('input', (ev) => {
      if (ev.target.classList.contains('ifilter')) {
        this.inspector.filter = ev.target.value;
        this.render();
      }
    });
  }

  click(ev) {
    const t = ev.target;
    const on = (sel) => t.closest(sel);
    let el;
    if ((el = on('[data-pick]'))) return this.control(el.getAttribute('data-pick'));
    if ((el = on("[data-rverb]"))) {
      const v = this.composer.verbs.find((x) => x.key === el.getAttribute("data-rverb"));
      const a = this.replyTo;
      this.closeMenu();
      if (v && a) this.composer.load({ action: v.action, targets: [a.speaker], refs: a.about || [], params: { ...v.fixed } });
      return this.composer.input.focus();
    }
    if ((el = on('[data-mverb]'))) {
      ev.preventDefault();
      const v = this.composer.verbs.find((x) => x.key === el.getAttribute('data-mverb'));
      const id = this.menuFor;
      this.closeMenu();
      if (v) this.composer.startWith(v, id, el.getAttribute('data-mref') === '1');
      return;
    }
    if (!on('#menu')) this.closeMenu();
    if ((el = on('[data-inspect]'))) {
      ev.preventDefault();
      this.closeMenu();
      return this.inspector.select(Number(el.getAttribute('data-inspect')));
    }
    if ((el = on('[data-isel]'))) return this.inspector.select(Number(el.getAttribute('data-isel')));
    if ((el = on('[data-itab]'))) {
      this.inspector.tab = el.getAttribute('data-itab');
      return this.render();
    }
    if (on('[data-iclose]')) return this.inspector.toggle(false);
    if (on('[data-iback]')) return this.inspector.back();
    if (on('[data-inspector]')) return this.inspector.toggle();
    if (on('[data-continue]')) return this.turn({ type: 'advance', until: 'input', ms: TURN_LIMIT_MS });
    if ((el = on('[data-wait]'))) return this.wait(Number(el.getAttribute('data-wait')));
    if ((el = on('[data-go]'))) return this.perform({ action: 'base:go', targets: [Number(el.getAttribute('data-go'))], refs: [], params: null });
    if ((el = on('[data-opt]'))) {
      ev.preventDefault();
      this.composer.load(this.options[Number(el.getAttribute('data-opt'))]);
      return this.composer.input.focus();
    }
    if ((el = on('[data-optdo]'))) return this.perform(this.options[Number(el.getAttribute('data-optdo'))]);
    if ((el = on('[data-reply]'))) {
      const a = this.addressed[Number(el.getAttribute('data-reply'))];
      this.openReplyMenu(a, ev.clientX, ev.clientY);
      return;
    }
    if ((el = on('[data-dismiss]'))) {
      this.addressed.splice(Number(el.getAttribute('data-dismiss')), 1);
      return this.render();
    }
    if ((el = on('a.ent[data-ent]'))) {
      ev.preventDefault();
      const id = Number(el.getAttribute('data-ent'));
      if (ev.shiftKey || on('#inspector')) return this.inspector.select(id);
      if (this.composer.offerEntity(id)) return;
      return this.openMenu(id, ev.clientX + 4, ev.clientY + 4);
    }
  }

  /** Replying: the speaker is the addressee and what they spoke about stays the topic; pick the act. */
  openReplyMenu(a, x, y) {
    const speech = this.composer.verbs.filter((v) => {
      const slots = this.composer.slotsOf(v);
      const t = slots.find((s) => s.kind === 'target');
      return t && this.composer.fits(t, this.world.get(a.speaker));
    });
    this.menuFor = a.speaker;
    this.replyTo = a;
    this.el.menu.innerHTML = `<div class="m-head">reply to ${esc(this.world.name(a.speaker))}</div><div class="m-grid">${speech
      .map((v) => `<button class="mi ${v.sexual ? 'sexual' : ''}" data-rverb="${esc(v.key)}">${esc(v.label)}</button>`)
      .join('')}</div>`;
    this.el.menu.hidden = false;
    const r = this.el.menu.getBoundingClientRect();
    this.el.menu.style.left = `${Math.min(x, innerWidth - r.width - 8)}px`;
    this.el.menu.style.top = `${Math.min(y, innerHeight - r.height - 8)}px`;
  }

  key(ev) {
    const t = ev.target;
    const typing = t.tagName === 'INPUT' || t.tagName === 'TEXTAREA';
    if (ev.key === 'Escape') {
      this.closeMenu();
      if (!typing && this.inspector.open) this.inspector.toggle(false);
      return;
    }
    if (typing || ev.ctrlKey || ev.metaKey || ev.altKey) return;
    if (ev.key === ' ' && this.doing()) {
      ev.preventDefault();
      this.turn({ type: 'advance', until: 'input', ms: TURN_LIMIT_MS });
    } else if (ev.key === 'i' || ev.key === 'I') {
      ev.preventDefault();
      this.inspector.toggle();
    } else if (ev.key.length === 1 && /\S/.test(ev.key)) {
      // Any other printable key starts composing.
      this.composer.input.focus();
    }
  }
}

function storageGet(k) {
  try {
    return localStorage.getItem(k);
  } catch {
    return null;
  }
}

function storageSet(k, v) {
  try {
    localStorage.setItem(k, v);
  } catch {
    /* private mode: the choice is just not remembered */
  }
}

const app = new App();
window.worldsim = app;
app.start();
