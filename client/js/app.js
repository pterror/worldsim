// worldsim web client: connects to worldsim-server, plays one person in first person, and keeps every view
// showing what that person perceives and knows, in place.
//
// What is shown comes from the server's percepts (`base::perceive`): how the player names things, their
// look, descriptions and facts, and what they know is inside containers. Raw components are read only to
// know how things nest and which action slots they fit; the omniscient inspector is the one place they show.

import { Connection } from './net.js';
import { World } from './world.js';
import { morph } from './morph.js';
import { Composer, parseNumber } from './compose.js';
import { Inspector } from './inspector.js';
import { topbar, selfView, hereView, asideView, refusalNotice } from './views.js';
import { esc } from './present.js';
import { icon, initIcons } from './icons.js';
import { bindTips, rich } from './rich.js';
import { cardView, talkMenu } from './act.js';
import { openCreator } from './creator.js';

const PROTOCOL = 1;
/** The longest a single "continue" runs before giving control back, even if nothing calls for the player. */
const TURN_LIMIT_MS = 24 * 3_600_000;
const STORAGE_KEY = 'worldsim.as';
const USAGE_KEY = 'worldsim.usage';
/** How long something said to the player stays waiting for an answer. */
const ADDRESSED_FRESH_MS = 2 * 3_600_000;
/** Referent sources whose things are in front of the player or on them, and so perceived. */
const PRESENT = new Set(['base:here', 'base:carried', 'clothing:worn']);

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
    /** What people were heard to say, in words, by speaker and when. */
    this.words = new Map();
    /** How requests read in words, where a mod words them (speech), by request. */
    this.phrases = new Map();
    this.notice = null;
    this.running = false;
    this.open = new Set();
    this.card = null;
    this.usage = storageJson(USAGE_KEY) || {};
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
    bindTips();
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
    await initIcons(async (names) => (await this.req({ type: 'icons', names })).icons, () => this.render());
    const welcome = await this.req({ type: 'hello', protocol: PROTOCOL });
    this.world.welcome(welcome);
    await this.composer.buildVerbs(welcome.verbs || []);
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
    const people = got.entities.sort((a, b) => w.name(a).localeCompare(w.name(b)));
    this.showOverlay(`<h1>Who are you?</h1><p class="dim">You play one person among everyone else, with exactly what they can do.</p>
      <button class="create-char" data-create>${icon('mdi:account-plus')}<b>Create a character</b><span>Someone new: their body, looks, home, personality and past</span></button>
      <h3 class="choose-or">or play someone who lives here</h3>
      <div class="choose">${people
        .map((p) => `<button class="pick" data-pick="${esc(p.def || p.id)}"><b>${esc(w.name(p))}</b><span>${w.ageYears(p) ?? ''}</span></button>`)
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
    if (!this.running && w.player !== null && (m.type === 'signals' || m.type === 'changes')) this.refreshSoon();
    this.render();
  }

  refreshSoon() {
    clearTimeout(this.refreshTimer);
    this.refreshTimer = setTimeout(async () => {
      if (this.running) return;
      try {
        await this.refresh();
      } catch (e) {
        this.notice = { kind: 'refused', text: e.message };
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
    if (name === "social:Said") this.words.set(`${data.speaker}@${at}`, data.text);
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
    this.used(request);
    this.notice = null;
    this.closeMenu();
    await this.turn({ type: 'advance', until: 'input', ms: TURN_LIMIT_MS });
    return true;
  }

  /** Counts a verb as used, so that what this player does often is offered more prominently. */
  used(request) {
    const v = this.composer.verbs.find(
      (x) => x.action === request.action && Object.entries(x.fixed).every(([k, y]) => request.params && request.params[k] === y),
    );
    if (!v) return;
    this.usage[v.key] = (this.usage[v.key] || 0) + 1;
    storageSet(USAGE_KEY, JSON.stringify(this.usage));
  }

  async wait(minutes) {
    return this.perform({ action: 'base:wait', targets: [], refs: [], params: { minutes } });
  }

  async turn(advance) {
    if (this.running) return;
    this.running = true;
    document.body.classList.add('running');
    try {
      const r = await this.req(advance);
      this.world.setTime(r.time);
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

    const chain = [];
    let cur = w.container(w.get(w.player));
    while (cur !== undefined && chain.length < 16) {
      chain.push(cur);
      let e = w.get(cur);
      if (!e) e = w.put((await this.req({ type: 'get', entities: [cur] })).entities[0]);
      cur = w.container(e);
    }
    const placeIdx = chain.findIndex((id) => w.has(w.get(id), 'base:Place'));
    this.place = placeIdx < 0 ? undefined : chain[placeIdx];
    this.placeChain = placeIdx < 0 ? [] : chain.slice(placeIdx);
    this.here = this.byContainer.get(this.place) || [];

    // Entities that what is shown names (in suggestions, in what people here are doing or said) but that are
    // not otherwise known yet, so they show by name.
    const named = new Set();
    const addReq = (r) => r && [...(r.targets || []), ...(r.refs || [])].forEach((x) => named.add(x));
    this.options.forEach(addReq);
    for (const id of this.here) addReq(w.comp(w.get(id), 'base:Doing')?.request);
    for (const a of this.addressed) [a.speaker, ...(a.to || []), ...(a.about || [])].forEach((x) => named.add(x));
    for (const s of this.perceived.values()) if (s.said) [...(s.said.data.to || []), ...(s.said.data.about || [])].forEach((x) => named.add(x));
    const unknown = [...named].filter((x) => typeof x === 'number' && !w.get(x));
    if (unknown.length) {
      const got = await this.req({ type: 'get', entities: unknown }).catch(() => ({ entities: [] }));
      got.entities.forEach((e) => w.put(e));
    }

    // The building the player is in (the outermost place below the world's root) and the places of it they
    // know, with every place between them and it, so it can be shown as floors and rooms.
    this.building = this.placeChain.length >= 3 ? this.placeChain[this.placeChain.length - 2] : undefined;
    this.buildingPlaces = new Set();
    if (this.building !== undefined) {
      const known = [this.place, ...this.referents.map((r) => r.id).filter((id) => w.has(w.get(id), 'base:Place'))];
      for (const id of known) {
        const path = [];
        let cur = id;
        for (let i = 0; i < 8 && cur !== undefined && cur !== this.building; i++) {
          path.push(cur);
          let e = w.get(cur);
          if (!e) e = w.put((await this.req({ type: 'get', entities: [cur] })).entities[0]);
          cur = w.container(e);
        }
        if (cur === this.building) path.forEach((x) => this.buildingPlaces.add(x));
      }
    }

    // What the player perceives: themselves, where they are, what is there and on them, the ways out, and the
    // places they are within.
    const exits = (w.comp(w.get(this.place), 'base:Exits')?.list || []).map((x) => x.to);
    const seen = new Set([w.player, ...(this.place !== undefined ? [this.place] : []), ...exits, ...this.placeChain, ...this.buildingPlaces]);
    for (const r of this.referents) if (r.labels.some((l) => PRESENT.has(l))) seen.add(r.id);
    for (const x of named) if (typeof x === 'number' && w.get(x)) seen.add(x);
    const toPhrase = [...this.options];
    for (const id of [w.player, ...this.here]) {
      const d = w.comp(w.get(id), "base:Doing");
      if (d) toPhrase.push(d.request);
    }
    const phrased = toPhrase;
    if (phrased.length) {
      const ph = await this.req({ type: "phrase", requests: phrased });
      this.phrases = new Map(phrased.map((r, i) => [JSON.stringify(r), ph.phrases[i]]).filter(([, x]) => x));
    }
    const p = await this.req({ type: 'perceive', entities: [...seen] });
    w.percepts = new Map(p.entities.map((x) => [x.id, { prose: [], facts: [], tags: [], access: "none", ...x }]));

    const body = w.comp(w.get(w.player), 'base:Body');
    if (body && body.plan && !w.get(body.plan)) (await this.req({ type: 'get', entities: [body.plan] })).entities.forEach((e) => w.put(e));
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

  percept(id) {
    return this.world.percepts.get(id);
  }

  /** Something as the player names it, with its icon, as HTML. */
  thingHtml(id) {
    const p = this.percept(id);
    if (!p) return esc(this.world.name(id));
    return `${icon(p.icon, p.color)}<span>${rich(p.name)}</span>`;
  }

  /** Everything the player knows of something beyond what shows at a glance, for a tooltip. */
  tipOf(id) {
    const p = this.percept(id);
    if (!p) return '';
    const facts = p.facts.filter((f) => f.weight === 'detail');
    const prose = p.prose.map((x) => `<p>${rich(x)}</p>`).join('');
    const tags = p.tags.length ? `<p class="tags">${p.tags.map(rich).join('')}</p>` : '';
    const dl = facts.length
      ? `<dl class="kv">${facts.map((f) => (f.label ? `<dt>${esc(f.label)}</dt><dd>${rich(f.value)}</dd>` : `<dd class="whole">${rich(f.value)}</dd>`)).join('')}</dl>`
      : '';
    return `${prose}${tags}${dl}`;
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

  // ----- interacting with things ------------------------------------------------------------------

  /** What a click on a thing does: its primary interaction, or its card when it has none. */
  async primary(id, x, y) {
    const r = await this.req({ type: 'offers', entity: id });
    const first = r.offers.find((o) => o.primary);
    if (!first) return this.openCard(id, x, y, r.offers);
    return this.takeOffer(first, id, x, y, r.offers);
  }

  /** Does an offer at once when it is complete and possible; otherwise starts composing it. */
  async takeOffer(offer, id, x, y, offers = null) {
    const verbs = this.composer.verbs.filter((v) => v.action === offer.request.action);
    const verb = verbs.find((v) => Object.entries(v.fixed).every(([k, val]) => offer.request.params && offer.request.params[k] === val));
    if (!verb && verbs.length > 1) {
      // The offer leaves open which of several verbs (talking to someone: which speech act).
      return this.chooseVerb(verbs, offer, id, x, y, offers);
    }
    const v = verb || verbs[0];
    if (!v) return;
    if (offer.ok) return this.perform(offer.request);
    this.closeMenu();
    this.composer.loadOffer(v, offer, id);
    this.composer.input.focus();
  }

  /**
   * Choosing which of several verbs an offer leaves open (what to say to someone): those the thing's offers
   * name, so that nothing the simulation would refuse outright is put to the player.
   */
  async chooseVerb(verbs, offer, id, x, y, offers = null, reply = false) {
    const list = offers || (await this.req({ type: "offers", entity: id })).offers;
    const offered = verbs.filter((v) =>
      list.some((o) => o.request.action === v.action && Object.entries(v.fixed).every(([k, val]) => o.request.params && o.request.params[k] === val)),
    );
    this.openMenu(talkMenu(this, offered.length ? offered : verbs, offer, id, reply), x, y);
  }

  async openCard(id, x, y, offers) {
    const list = offers || (await this.req({ type: 'offers', entity: id })).offers;
    this.card = { id, offers: list };
    this.openMenu(cardView(this, id, list), x, y);
  }

  openMenu(html, x, y) {
    this.el.menu.innerHTML = html;
    this.el.menu.hidden = false;
    const r = this.el.menu.getBoundingClientRect();
    this.el.menu.style.left = `${Math.max(8, Math.min(x, innerWidth - r.width - 8))}px`;
    this.el.menu.style.top = `${Math.max(8, Math.min(y, innerHeight - r.height - 8))}px`;
  }

  closeMenu() {
    this.el.menu.hidden = true;
    this.card = null;
    this.menuOffer = null;
  }

  // ----- input ------------------------------------------------------------------------------------

  bindEvents() {
    document.addEventListener('click', (ev) => this.click(ev));
    document.addEventListener('contextmenu', (ev) => {
      const el = ev.target.closest('a.ent[data-ent]');
      if (!el || el.closest('#inspector')) return;
      ev.preventDefault();
      this.openCard(Number(el.getAttribute('data-ent')), ev.clientX + 4, ev.clientY + 4);
    });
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
    if (on('[data-create]')) return openCreator(this);
    if ((el = on('[data-offer]'))) {
      ev.preventDefault();
      const i = Number(el.getAttribute('data-offer'));
      const card = this.card;
      if (card) this.takeOffer(card.offers[i], card.id, ev.clientX, ev.clientY, card.offers);
      return;
    }
    if ((el = on('[data-talk]'))) {
      ev.preventDefault();
      const v = this.composer.verbs.find((x) => x.key === el.getAttribute('data-talk'));
      const m = this.menuOffer;
      this.closeMenu();
      if (v && m) {
        this.composer.loadOffer(v, m.offer, m.id);
        if (this.composer.complete()) this.composer.submit();
        else this.composer.input.focus();
      }
      return;
    }
    if ((el = on('[data-more]'))) {
      el.closest('.menu-sec').classList.add('all');
      return;
    }
    if ((el = on('[data-verb]'))) {
      ev.preventDefault();
      const v = this.composer.verbs.find((x) => x.key === el.getAttribute('data-verb'));
      if (v) {
        this.composer.setVerb(v);
        this.composer.input.focus();
      }
      return;
    }
    if ((el = on('[data-part]'))) {
      const part = el.getAttribute('data-part');
      this.bodyPart = this.bodyPart === part ? null : part;
      return this.render();
    }
    if ((el = on('[data-group]'))) {
      const g = el.getAttribute('data-group');
      if (this.open.has(g)) this.open.delete(g);
      else this.open.add(g);
      return this.render();
    }
    if (!on('#menu')) this.closeMenu();
    if ((el = on('[data-inspect]'))) {
      ev.preventDefault();
      this.closeMenu();
      return this.inspector.select(Number(el.getAttribute('data-inspect')));
    }
    if ((el = on('[data-card]'))) {
      ev.preventDefault();
      const r = el.getBoundingClientRect();
      return this.openCard(Number(el.getAttribute('data-card')), r.left, r.bottom + 4);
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
    if ((el = on('[data-opt]'))) {
      ev.preventDefault();
      this.composer.load(this.options[Number(el.getAttribute('data-opt'))]);
      return this.composer.input.focus();
    }
    if ((el = on('[data-optdo]'))) return this.perform(this.options[Number(el.getAttribute('data-optdo'))]);
    if ((el = on('[data-reply]'))) {
      const a = this.addressed[Number(el.getAttribute('data-reply'))];
      const r = el.getBoundingClientRect();
      const offer = { request: { action: 'base:speak', targets: [a.speaker], refs: a.about || [], params: null }, ok: false };
      this.menuOffer = { offer, id: a.speaker };
      return this.chooseVerb(this.composer.verbs.filter((v) => v.action === "base:speak"), offer, a.speaker, r.left, r.bottom + 4, null, true);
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
      return this.primary(id, ev.clientX + 4, ev.clientY + 4);
    }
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
      // Any other printable key starts typing an act.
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

function storageJson(k) {
  try {
    return JSON.parse(storageGet(k) || 'null');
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
