// worldsim web client: connects to worldsim-server, plays one person in first person, and keeps every view
// showing what that person perceives and knows, in place.
//
// What is shown comes from the server's percepts (`base::perceive`): how the player names things, their
// look, descriptions and facts, and what they know is inside containers. Raw components are read only to
// know how things nest, what holds things and has a screen, and which action slots they fit; the
// omniscient inspector is the one place they show.
//
// The screen: the top bar (time, what you are doing, waiting, the map), you on the left, where you are in
// the middle, and the composer along the bottom. Anything shown anywhere is acted on where it is: pointing
// at it shows a closer look beside it, clicking does the obvious thing, dragging puts it somewhere, and a
// device opens to its screen.

import { Connection } from './net.js';
import { World } from './world.js';
import { morph } from './morph.js';
import { Composer, matches, requestPhrase } from './compose.js';
import { Inspector } from './inspector.js';
import { topbar, tabs, youView, hereView, refusalNotice } from './views.js';
import { esc } from './present.js';
import { icon, initIcons } from './icons.js';
import { bindTips, rich } from './rich.js';
import { paintAttrs } from './color.js';
import { Cards, talkMenu, sheetLayout } from './act.js';
import { Dragging } from './drag.js';
import { Devices } from './device.js';
import { MapView } from './map.js';
import { WaitPanel } from './time.js';
import { openCreator } from './creator.js';

const PROTOCOL = 1;
/** The longest a single "continue" runs before giving control back, even if nothing calls for the player. */
const TURN_LIMIT_MS = 24 * 3_600_000;
const STORAGE_KEY = 'worldsim.as';
/** How long something said to the player stays waiting for an answer. */
const ADDRESSED_FRESH_MS = 2 * 3_600_000;
/** How long a notice (a refusal) stays up. */
const TOAST_MS = 7000;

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
    this.addressed = [];
    this.leftRecently = [];
    this.perceived = new Map();
    /** What people were heard to say, in words, by speaker and when. */
    this.words = new Map();
    /** How requests read in words, where a mod words them (speech), by request. */
    this.phrases = new Map();
    this.notice = null;
    this.running = false;
    /** Containers the player folded away (false), by id. */
    this.expanded = new Map();
    /** What a click on each container does (open, close), by id. */
    this.boxOffers = new Map();
    /** On narrow screens, which of `here` and `you` is in front. */
    this.tab = 'here';
    /** Walking speed, m/s, as the server gives it with the map. */
    this.walkMs = 1.4;
    /** The pointer type of the last press, so that a tap on a touch screen opens rather than acts. */
    this.pointerType = 'mouse';
    this.inspector = new Inspector(this);
    this.el = {
      top: document.getElementById('top'),
      tabs: document.getElementById('tabs'),
      you: document.getElementById('you'),
      here: document.getElementById('here'),
      insp: document.getElementById('inspector'),
      composer: document.getElementById('composer'),
      menu: document.getElementById('menu'),
      card: document.getElementById('card'),
      scrim: document.getElementById('scrim'),
      device: document.getElementById('device'),
      map: document.getElementById('mapview'),
      toast: document.getElementById('toast'),
      overlay: document.getElementById('overlay'),
    };
    this.composer = new Composer(this, this.el.composer);
    this.cards = new Cards(this, this.el.card);
    this.devices = new Devices(this, this.el.device);
    this.map = new MapView(this, this.el.map);
    this.waitPanel = new WaitPanel(this);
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
      if (s === 'closed') this.showOverlay(`<h1>Disconnected</h1><p>The server closed the connection.</p><p><button class="btn primary" onclick="location.reload()">Reconnect</button></p>`);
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
    // Every verb's icon, asked for at once rather than menu by menu.
    for (const x of this.composer.verbs) icon(x.icon);
    this.dragging = new Dragging(this);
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
      this.say(`Cannot play ${who}: ${e.message}`);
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
        this.say(e.message);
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
    if (name === 'social:Said') this.words.set(`${data.speaker}@${at}`, data.text);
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

  /**
   * Starts an action for the player, then runs the world until the player must act again. `place` is where
   * the player asked for it (an element or a rectangle), where a refusal is told.
   */
  async perform(request, place = null) {
    if (this.running) return false;
    const rect = rectOf(place);
    try {
      const r = await this.req({ type: 'act', request, interrupt: !!this.doing() });
      if (r.type === 'refused') {
        this.notice = { ...refusalNotice(r), place, rect, shown: Date.now() };
        this.render();
        return false;
      }
    } catch (e) {
      this.say(e.message, place);
      return false;
    }
    this.notice = null;
    this.closeMenu();
    this.cards.close();
    if (this.map.open) this.map.close();
    await this.turn({ type: 'advance', until: 'input', ms: TURN_LIMIT_MS });
    return true;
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
      this.say(e.message);
    } finally {
      this.running = false;
      document.body.classList.remove('running');
      this.render();
    }
  }

  /** Re-reads what the player perceives: their place, what is in it, what they carry, nearby places. */
  async refresh() {
    const w = this.world;
    const [refs, me, afforded] = await Promise.all([
      this.req({ type: 'referents' }),
      this.req({ type: 'get', entities: [w.player] }),
      this.req({ type: 'afforded' }),
    ]);
    /** The ways of doing things that what is with the player affords now, each with what affords it. */
    this.afforded = afforded.requests;
    me.entities.forEach((e) => w.put(e));
    this.referents = refs.referents.map((r) => {
      w.put(r.entity);
      return { id: r.entity.id, source: r.source, labels: r.labels || [r.source] };
    });
    this.referentById = new Map(this.referents.map((r) => [r.id, r]));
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
    const was = this.place;
    this.place = placeIdx < 0 ? undefined : chain[placeIdx];
    this.placeChain = placeIdx < 0 ? [] : chain.slice(placeIdx);
    this.here = this.byContainer.get(this.place) || [];
    if (was !== this.place) this.expanded.clear();

    // Entities that what is shown names (in what people here are doing or said) but that are not otherwise
    // known yet, so they show by name.
    const named = new Set();
    const addReq = (r) => r && [...(r.targets || []), ...(r.refs || [])].forEach((x) => named.add(x));
    addReq(this.doing()?.request);
    for (const a of this.addressed) [a.speaker, ...(a.to || []), ...(a.about || [])].forEach((x) => named.add(x));
    for (const s of this.perceived.values()) if (s.said) [...(s.said.data.to || []), ...(s.said.data.about || [])].forEach((x) => named.add(x));
    for (const l of this.leftRecently) [l.who, l.to].forEach((x) => named.add(x));
    const unknown = [...named].filter((x) => typeof x === 'number' && !w.get(x));
    if (unknown.length) {
      const got = await this.req({ type: 'get', entities: unknown }).catch(() => ({ entities: [] }));
      got.entities.forEach((e) => w.put(e));
    }

    // What the player perceives: themselves, where they are, what is there and on them, the ways out, the
    // places they are within, and whatever they are looking at closely.
    const exits = (w.comp(w.get(this.place), 'base:Exits')?.list || []).map((x) => x.to);
    const seen = new Set([w.player, ...(this.place !== undefined ? [this.place] : []), ...exits, ...this.placeChain]);
    for (const r of this.referents) seen.add(r.id);
    for (const x of named) if (typeof x === 'number' && w.get(x)) seen.add(x);
    if (this.cards.id !== null) seen.add(this.cards.id);
    const phrased = [];
    const mine = this.doing();
    if (mine) phrased.push(mine.request);
    if (phrased.length) {
      const ph = await this.req({ type: 'phrase', requests: phrased });
      this.phrases = new Map(phrased.map((r, i) => [JSON.stringify(r), ph.phrases[i]]).filter(([, x]) => x));
    }
    const p = await this.req({ type: 'perceive', entities: [...seen] });
    w.percepts = new Map(p.entities.map((x) => [x.id, { prose: [], facts: [], tags: [], access: 'none', ...x }]));

    // What a click on each container does (open, close) is a button on it.
    const boxes = p.entities.map((x) => x.id).filter((id) => this.isContainer(id));
    const offered = await Promise.all(boxes.map((id) => this.req({ type: 'offers', entity: id })));
    this.boxOffers = new Map();
    boxes.forEach((id, i) => {
      const first = offered[i].offers.find((o) => o.primary);
      if (first) this.boxOffers.set(id, first);
    });

    if (this.cards.id !== null) this.cards.load();
    if (this.devices.open) this.devices.load();
    if (this.inspector.open) await this.inspector.reload();
  }

  /** Perceives whatever of `ids` the player has not perceived yet. */
  async ensurePercepts(ids) {
    const w = this.world;
    const missing = ids.filter((id) => !w.percepts.has(id));
    if (!missing.length) return;
    const unknown = missing.filter((id) => !w.get(id));
    if (unknown.length) (await this.req({ type: 'get', entities: unknown }).catch(() => ({ entities: [] }))).entities.forEach((e) => w.put(e));
    const p = await this.req({ type: 'perceive', entities: missing });
    for (const x of p.entities) w.percepts.set(x.id, { prose: [], facts: [], tags: [], access: 'none', ...x });
  }

  contentsOf(id) {
    return this.byContainer.get(id) || [];
  }

  percept(id) {
    return this.world.percepts.get(id);
  }

  /** Whether `id` is a thing that holds things (a wardrobe, a bag, a coat with pockets). */
  isContainer(id) {
    const w = this.world;
    const e = w.get(id);
    return !!e && w.has(e, 'base:Container') && !w.isPerson(e) && !w.has(e, 'base:Place');
  }

  /** Whether `id` has a screen to use. */
  hasScreen(id) {
    return this.world.has(this.world.get(id), 'base:Screen');
  }

  screenLabel() {
    return 'use the screen';
  }

  /** Something as the player names it, with its icon, in its colour, as HTML. */
  thingHtml(id) {
    const p = this.percept(id);
    if (!p) return `<span class="paint"><span class="nm">${esc(this.world.name(id))}</span></span>`;
    const fallback = this.world.isPerson(this.world.get(id)) ? 'mdi:account' : '';
    return `<span${paintAttrs(p.color)}>${icon(p.icon || fallback)}<span class="nm">${rich(p.name)}</span></span>`;
  }

  /** A request in words, as the composer would build it. */
  phraseHtml(req) {
    return requestPhrase(this, req);
  }

  /** Puts up a notice for a while, at `place` (an element or a rectangle) or else above the composer. */
  say(text, place = null) {
    this.notice = { kind: 'refused', text, place, rect: rectOf(place), shown: Date.now() };
    this.render();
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
    morph(this.el.tabs, tabs(this));
    document.body.dataset.showing = this.tab;
    this.el.you.setAttribute('data-drop', String(this.world.player));
    if (this.place !== undefined) this.el.here.setAttribute('data-drop', String(this.place));
    morph(this.el.you, youView(this));
    morph(this.el.here, hereView(this));
    if (this.cards.c) this.cards.render();
    if (this.menuBuild) {
      morph(this.el.menu, this.menuBuild());
      this.waitPanel.sync(this.el.menu);
    }
    if (this.devices.open) this.devices.render();
    if (this.map.open) this.map.render();
    document.body.classList.toggle('inspecting', this.inspector.open);
    morph(this.el.insp, this.inspector.render());
    this.renderToast();
    this.composer.render();
  }

  /** The notice, beside where the player asked for what it answers (as `openMenu` places a popover). */
  renderToast() {
    const n = this.notice;
    const live = n && Date.now() - n.shown < TOAST_MS;
    const t = this.el.toast;
    morph(t, live ? `<div class="toast-msg ${esc(n.kind)}">${icon('mdi:alert')}<span>${esc(n.text)}</span><button class="close" data-dismiss-toast title="Dismiss">×</button></div>` : '');
    const a = live ? placeRect(n) : null;
    t.classList.toggle('placed', !!a);
    if (a) {
      const r = t.getBoundingClientRect();
      const below = a.bottom + 6 + r.height <= innerHeight - 8;
      t.style.left = `${Math.max(8, Math.min(a.left, innerWidth - r.width - 8))}px`;
      t.style.top = `${below ? a.bottom + 6 : Math.max(8, a.top - r.height - 6)}px`;
    } else t.style.left = t.style.top = '';
    clearTimeout(this.toastTimer);
    if (live) this.toastTimer = setTimeout(() => this.render(), TOAST_MS - (Date.now() - n.shown) + 50);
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

  /** What a click on a thing does: its primary interaction, or its closer look where it has none. */
  async primary(id, el) {
    const r = await this.req({ type: 'offers', entity: id });
    const first = r.offers.find((o) => o.primary);
    if (!first) return this.cards.show(id, el, true);
    return this.takeOffer(first, id, el, r.offers);
  }

  /** What affords the way of doing something `how` now: entity ids, the player for what they do themselves. */
  affordedBy(how) {
    const w = this.world;
    return new Set(
      (this.afforded || []).filter((r) => r.how === how).map((r) => (r.targets && r.targets.length ? r.targets[0] : w.player)),
    );
  }

  /** Does an offer at once when it is complete and possible; otherwise starts composing it. */
  async takeOffer(offer, id, el, offers = null) {
    const verbs = this.composer.verbs.filter((v) => v.action === offer.request.action && (v.how ? v.how === offer.request.how : !offer.request.how));
    const verb = verbs.find((v) => matches(v, offer.request));
    if (!verb && verbs.length > 1) {
      // The offer leaves open which of several verbs (talking to someone: which speech act).
      return this.chooseVerb(verbs, offer, id, el, offers);
    }
    const v = verb || verbs[0];
    if (!v) return;
    if (offer.ok) return this.perform(offer.request, el);
    return this.composeOffer(v, offer, id, el);
  }

  /**
   * An offer as `verb`, asked for at `el`: done when it needs nothing more said, so that a refusal answers it
   * there; otherwise composed.
   */
  composeOffer(verb, offer, id, el) {
    const request = this.composer.offerRequest(verb, offer, id);
    if (request) return this.perform(request, el);
    this.closeMenu();
    this.cards.close();
    this.composer.loadOffer(verb, offer, id);
    return this.composer.input.focus();
  }

  /**
   * Choosing which of several verbs an offer leaves open (what to say to someone): those the thing's offers
   * name, so that nothing the simulation would refuse outright is put to the player.
   */
  async chooseVerb(verbs, offer, id, el, offers = null, reply = false) {
    const at = el && el.getBoundingClientRect ? el.getBoundingClientRect() : el;
    const list = offers || (await this.req({ type: 'offers', entity: id })).offers;
    const offered = verbs.filter((v) => list.some((o) => matches(v, o.request)));
    this.cards.close();
    this.menuOffer = { offer, id };
    this.openMenu(() => talkMenu(this, offered.length ? offered : verbs, list, id, reply), at);
  }

  /** Talking to someone: what to say, from what one might say to them. */
  talkTo(id, el, reply = false) {
    const offer = { request: { action: 'base:speak', targets: [id], refs: [], params: null }, ok: false };
    const speech = this.composer.verbs.filter((v) => v.action === 'base:speak');
    return this.chooseVerb(speech, offer, id, el, null, reply);
  }

  openWait(el) {
    this.waitPanel.reset();
    this.menuOffer = null;
    this.openMenu(() => this.waitPanel.html(), el);
    this.waitPanel.sync(this.el.menu);
  }

  /** The dimming behind a sheet, shown while one is up. */
  syncScrim() {
    const sheet = sheetLayout();
    this.el.scrim.hidden = !sheet || !(this.cards.c?.pinned || !this.el.menu.hidden);
  }

  /**
   * Opens a popover beside `anchor` (an element or a rectangle), or as a sheet on a narrow screen; `build`
   * gives its HTML and is called again whenever the page renders.
   */
  openMenu(build, anchor) {
    this.menuBuild = build;
    const m = this.el.menu;
    m.innerHTML = build();
    m.hidden = false;
    const sheet = sheetLayout();
    m.classList.toggle('sheet', sheet);
    this.syncScrim();
    if (sheet) {
      m.style.left = m.style.top = '';
      return;
    }
    const r = m.getBoundingClientRect();
    const a = anchor && anchor.getBoundingClientRect ? anchor.getBoundingClientRect() : anchor || { left: 16, top: 16, bottom: 16 };
    const below = a.bottom + 6 + r.height <= innerHeight - 8;
    m.style.left = `${Math.max(8, Math.min(a.left, innerWidth - r.width - 8))}px`;
    m.style.top = `${below ? a.bottom + 6 : Math.max(8, a.top - r.height - 6)}px`;
  }

  closeMenu() {
    this.el.menu.hidden = true;
    this.el.menu.classList.remove('sheet');
    this.menuBuild = null;
    this.menuOffer = null;
    this.syncScrim();
  }

  // ----- input ------------------------------------------------------------------------------------

  bindEvents() {
    document.addEventListener('click', (ev) => this.click(ev));
    document.addEventListener('pointerdown', (ev) => (this.pointerType = ev.pointerType || 'mouse'), true);
    document.addEventListener('contextmenu', (ev) => {
      const el = ev.target.closest('[data-ent]');
      if (!el || el.closest('#inspector')) return;
      ev.preventDefault();
      this.cards.show(Number(el.getAttribute('data-ent')), el, true);
    });
    document.addEventListener('pointerover', (ev) => {
      if (ev.pointerType !== 'mouse' || document.body.classList.contains('dragging')) return;
      const el = ev.target.closest && ev.target.closest('[data-ent]');
      if (!el || el.closest('#inspector, #card, #composer')) return;
      this.cards.point(Number(el.getAttribute('data-ent')), el);
    });
    document.addEventListener('pointerout', (ev) => {
      if (ev.pointerType !== 'mouse') return;
      const el = ev.target.closest && ev.target.closest('[data-ent]');
      if (!el || (ev.relatedTarget && el.contains(ev.relatedTarget))) return;
      this.cards.leave();
    });
    document.addEventListener('keydown', (ev) => this.key(ev));
    document.addEventListener('input', (ev) => {
      if (ev.target.classList.contains('ifilter')) {
        this.inspector.filter = ev.target.value;
        this.render();
      }
    });
    const field = (ev) => {
      if (ev.target.matches && ev.target.matches('[data-wait-field]') && this.waitPanel.field(ev.target)) this.render();
    };
    this.el.menu.addEventListener('input', field);
    this.el.menu.addEventListener('change', field);
    this.el.menu.addEventListener('keydown', (ev) => {
      if (ev.key === 'Enter' && ev.target.matches('[data-wait-field]')) {
        const row = ev.target.closest('.wait-row');
        row?.querySelector('[data-wait-go]')?.click();
      }
    });
    addEventListener('resize', () => this.render());
  }

  click(ev) {
    const t = ev.target;
    const on = (sel) => t.closest(sel);
    let el;
    if (!on('#composer')) this.composer.closeBrowser();
    if ((el = on('[data-pick]'))) return this.control(el.getAttribute('data-pick'));
    if (on('[data-create]')) return openCreator(this);
    if (on('#device') && !on('a.ent, [data-card]')) return;
    if ((el = on('[data-offer]'))) {
      ev.preventDefault();
      const c = this.cards.c;
      if (c && c.offers) this.takeOffer(c.offers[Number(el.getAttribute('data-offer'))], c.id, el, c.offers);
      return;
    }
    if ((el = on('[data-say]'))) {
      ev.preventDefault();
      const v = this.composer.verbs.find((x) => x.key === el.getAttribute('data-say'));
      const m = this.menuOffer;
      if (v && m) this.composeOffer(v, m.offer, m.id, el);
      else this.closeMenu();
      return;
    }
    if ((el = on('[data-wait-step]'))) {
      this.waitPanel.stepBy(el.getAttribute('data-wait-step'));
      return this.render();
    }
    if ((el = on('[data-wait-go]'))) {
      const request = this.waitPanel.request(el.getAttribute('data-wait-go'));
      return this.perform(request, el);
    }
    if (on('[data-dismiss-toast]')) {
      this.notice = null;
      return this.render();
    }
    if (on('#scrim')) {
      this.closeMenu();
      this.cards.close();
      return;
    }
    if (!on('#menu')) this.closeMenu();
    if (!on('#card') && this.cards.c?.pinned && !on('[data-card]')) this.cards.close();
    if (on('[data-unfocus]')) return this.cards.close();
    if ((el = on('[data-tab]'))) {
      this.tab = el.getAttribute('data-tab');
      return this.render();
    }
    if ((el = on('[data-expand]'))) {
      ev.preventDefault();
      const id = Number(el.getAttribute('data-expand'));
      this.expanded.set(id, this.expanded.get(id) === false);
      return this.render();
    }
    if ((el = on('[data-primary]'))) {
      const id = Number(el.getAttribute('data-primary'));
      const offer = this.boxOffers.get(id);
      if (offer) this.takeOffer(offer, id, el);
      return;
    }
    if ((el = on('[data-screen]'))) {
      this.cards.close();
      return this.devices.show(Number(el.getAttribute('data-screen')));
    }
    if (on('[data-map]')) return this.map.show();
    if ((el = on('[data-wait-open]'))) return this.openWait(el);
    if ((el = on('[data-talk]'))) return this.talkTo(Number(el.getAttribute('data-talk')), el);
    if ((el = on('[data-answer]'))) return this.talkTo(Number(el.getAttribute('data-answer')), el, true);
    if ((el = on('[data-inspect]'))) {
      ev.preventDefault();
      this.cards.close();
      return this.inspector.select(Number(el.getAttribute('data-inspect')));
    }
    if ((el = on('[data-card]'))) {
      ev.preventDefault();
      const id = Number(el.getAttribute('data-card'));
      if (this.cards.c?.pinned && this.cards.id === id) return this.cards.close();
      return this.cards.show(id, el, true);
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
    if ((el = on('a.ent[data-ent]'))) {
      ev.preventDefault();
      const id = Number(el.getAttribute('data-ent'));
      if (ev.shiftKey || on('#inspector')) return this.inspector.select(id);
      if (this.composer.offerEntity(id)) return;
      // Without a pointer to rest on things, a tap opens the closer look, which holds what a click would do.
      if (this.pointerType !== 'mouse' || on('#device')) return this.cards.show(id, el, true);
      this.cards.close();
      return this.primary(id, el);
    }
  }

  key(ev) {
    const t = ev.target;
    const typing = t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT';
    if (ev.key === 'Escape') {
      if (!this.el.menu.hidden) return this.closeMenu();
      if (this.cards.c) return this.cards.close();
      if (typing && !this.devices.open) return;
      if (this.devices.open) return this.devices.close();
      if (this.map.open) return this.map.close();
      if (this.inspector.open) return this.inspector.toggle(false);
      return;
    }
    if ((ev.key === 'ContextMenu' || (ev.key === 'F10' && ev.shiftKey)) && t.matches && t.matches('[data-ent]')) {
      ev.preventDefault();
      return this.cards.show(Number(t.getAttribute('data-ent')), t, true);
    }
    if (typing || ev.ctrlKey || ev.metaKey || ev.altKey) return;
    if (this.devices.open) {
      if (this.devices.composer && ev.key.length === 1) this.devices.composer.input.focus();
      return;
    }
    if (this.map.open) return;
    if (ev.key === ' ' && this.doing()) {
      ev.preventDefault();
      this.turn({ type: 'advance', until: 'input', ms: TURN_LIMIT_MS });
    } else if (ev.key === 'i' || ev.key === 'I') {
      ev.preventDefault();
      this.inspector.toggle();
    } else if (ev.key === 'w' || ev.key === 'W') {
      ev.preventDefault();
      this.openWait(this.el.top.querySelector('[data-wait-open]'));
    } else if (ev.key === 'm' || ev.key === 'M') {
      ev.preventDefault();
      this.map.show();
    } else if (ev.key.length === 1 && /\S/.test(ev.key)) {
      // Any other printable key starts typing an act.
      this.composer.input.focus();
    }
  }
}

/** The rectangle `place` (an element or a rectangle) takes up on screen, or null when it shows nowhere. */
function rectOf(place) {
  if (!place) return null;
  if (!place.getBoundingClientRect) return place;
  if (!place.isConnected) return null;
  const r = place.getBoundingClientRect();
  return r.width || r.height ? { left: r.left, top: r.top, right: r.right, bottom: r.bottom } : null;
}

/** Where a notice goes: where its place is now, else where it last showed (it may have been redrawn away). */
function placeRect(n) {
  const r = rectOf(n.place);
  if (r) n.rect = r;
  return n.rect || null;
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
