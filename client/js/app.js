// worldsim web client: connects to worldsim-server, plays one person in first person, and keeps every view
// showing what that person perceives and knows, in place.
//
// What is shown comes from the server's percepts (`base::perceive`): how the player names things, their
// look, descriptions and facts, and what they know is inside containers. Raw components are read only to
// know how things nest and which action slots they fit; the omniscient inspector is the one place they show.
//
// The screen: the top bar (time, what you are doing, time controls), you on the left, where you are in the
// middle, a closer look at whatever you choose on the right, and the composer along the bottom.

import { Connection } from './net.js';
import { World } from './world.js';
import { morph } from './morph.js';
import { Composer, parseNumber, matches } from './compose.js';
import { Inspector } from './inspector.js';
import { topbar, youView, hereView, refusalNotice, factList } from './views.js';
import { esc } from './present.js';
import { icon, initIcons } from './icons.js';
import { bindTips, rich } from './rich.js';
import { cardView, talkMenu } from './act.js';
import { openCreator } from './creator.js';

const PROTOCOL = 1;
/** The longest a single "continue" runs before giving control back, even if nothing calls for the player. */
const TURN_LIMIT_MS = 24 * 3_600_000;
const STORAGE_KEY = 'worldsim.as';
/** How long something said to the player stays waiting for an answer. */
const ADDRESSED_FRESH_MS = 2 * 3_600_000;
/** How long a notice (a refusal) stays up. */
const TOAST_MS = 7000;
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
    this.addressed = [];
    this.leftRecently = [];
    this.perceived = new Map();
    /** What people were heard to say, in words, by speaker and when. */
    this.words = new Map();
    /** How requests read in words, where a mod words them (speech), by request. */
    this.phrases = new Map();
    this.notice = null;
    this.running = false;
    /** The closer look: `{ id, offers, past? }`, or null. */
    this.focus = null;
    /** Containers the player opened out or folded away, by id, overriding how they show by default. */
    this.expanded = new Map();
    /** What a click on each container whose contents the player knows does, by id. */
    this.boxOffers = new Map();
    this.inspector = new Inspector(this);
    this.el = {
      top: document.getElementById('top'),
      you: document.getElementById('you'),
      here: document.getElementById('here'),
      look: document.getElementById('look'),
      insp: document.getElementById('inspector'),
      composer: document.getElementById('composer'),
      menu: document.getElementById('menu'),
      toast: document.getElementById('toast'),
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

  /** Starts an action for the player, then runs the world until the player must act again. */
  async perform(request) {
    if (this.running) return false;
    try {
      const r = await this.req({ type: 'act', request, interrupt: !!this.doing() });
      if (r.type === 'refused') {
        this.notice = { ...refusalNotice(r), at: Date.now() };
        this.render();
        return false;
      }
    } catch (e) {
      this.say(e.message);
      return false;
    }
    this.notice = null;
    this.closeMenu();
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
    for (const id of this.here) addReq(w.comp(w.get(id), 'base:Doing')?.request);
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
    for (const r of this.referents) if (r.labels.some((l) => PRESENT.has(l))) seen.add(r.id);
    for (const x of named) if (typeof x === 'number' && w.get(x)) seen.add(x);
    if (this.focus) seen.add(this.focus.id);
    const phrased = [];
    for (const id of [w.player, ...this.here]) {
      const d = w.comp(w.get(id), 'base:Doing');
      if (d) phrased.push(d.request);
    }
    if (phrased.length) {
      const ph = await this.req({ type: 'phrase', requests: phrased });
      this.phrases = new Map(phrased.map((r, i) => [JSON.stringify(r), ph.phrases[i]]).filter(([, x]) => x));
    }
    const p = await this.req({ type: 'perceive', entities: [...seen] });
    w.percepts = new Map(p.entities.map((x) => [x.id, { prose: [], facts: [], tags: [], access: 'none', ...x }]));

    // Containers whose contents the player knows show what a click on them does (open, close).
    const boxes = p.entities
      .filter((x) => (x.access === 'known' || x.access === 'seen') && this.contentsOf(x.id).length)
      .map((x) => x.id)
      .filter((id) => id !== w.player && id !== this.place && !w.isPerson(w.get(id)) && !w.has(w.get(id), 'base:Place'));
    const offered = await Promise.all(boxes.map((id) => this.req({ type: 'offers', entity: id })));
    this.boxOffers = new Map();
    boxes.forEach((id, i) => {
      const first = offered[i].offers.find((o) => o.primary);
      if (first) this.boxOffers.set(id, first);
    });

    if (this.focus) await this.loadFocus(this.focus.id);
    if (this.inspector.open) await this.inspector.reload();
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
    if (!p) return `<span>${esc(this.world.name(id))}</span>`;
    return `${icon(p.icon, p.color)}<span>${rich(p.name)}</span>`;
  }

  /** What one sees of something on looking closer, for a tooltip: its description and details. */
  tipOf(id) {
    const p = this.percept(id);
    if (!p) return '';
    const prose = p.prose.map((x) => `<p>${rich(x)}</p>`).join('');
    const tags = p.tags.length ? `<p class="tags">${p.tags.map(rich).join('')}</p>` : '';
    const details = p.facts.filter((f) => f.weight === 'detail' && f.key !== 'mind:past');
    return `${tags}${prose}${factList(details)}`;
  }

  /** Puts up a notice for a while. */
  say(text) {
    this.notice = { kind: 'refused', text, at: Date.now() };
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
    morph(this.el.you, youView(this));
    morph(this.el.here, hereView(this));
    document.body.classList.toggle('looking', !!this.focus);
    morph(this.el.look, cardView(this));
    if (this.menuBuild) morph(this.el.menu, this.menuBuild());
    document.body.classList.toggle('inspecting', this.inspector.open);
    morph(this.el.insp, this.inspector.render());
    this.renderToast();
    this.composer.render();
  }

  renderToast() {
    const n = this.notice;
    const live = n && Date.now() - n.at < TOAST_MS;
    morph(this.el.toast, live ? `<div class="toast-msg ${esc(n.kind)}">${icon('mdi:alert')}<span>${esc(n.text)}</span><button class="close" data-dismiss-toast title="Dismiss">×</button></div>` : '');
    clearTimeout(this.toastTimer);
    if (live) this.toastTimer = setTimeout(() => this.render(), TOAST_MS - (Date.now() - n.at) + 50);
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

  /** What a click on a thing does: its primary interaction, or a closer look when it has none. */
  async primary(id, x, y) {
    const r = await this.req({ type: 'offers', entity: id });
    const first = r.offers.find((o) => o.primary);
    if (!first) return this.openCard(id);
    return this.takeOffer(first, id, x, y, r.offers);
  }

  /** What affords the way of doing something `how` now: entity ids, the player for what they do themselves. */
  affordedBy(how) {
    const w = this.world;
    return new Set(
      (this.afforded || []).filter((r) => r.how === how).map((r) => (r.targets && r.targets.length ? r.targets[0] : w.player)),
    );
  }

  /** Does an offer at once when it is complete and possible; otherwise starts composing it. */
  async takeOffer(offer, id, x, y, offers = null) {
    const verbs = this.composer.verbs.filter((v) => v.action === offer.request.action && (v.how ? v.how === offer.request.how : !offer.request.how));
    const verb = verbs.find((v) => matches(v, offer.request));
    if (!verb && verbs.length > 1) {
      // The offer leaves open which of several verbs (talking to someone: which speech act).
      return this.chooseVerb(verbs, offer, id, x, y, offers);
    }
    const v = verb || verbs[0];
    if (!v) return;
    if (offer.ok) return this.perform(offer.request);
    this.closeMenu();
    return this.composeOffer(v, offer, id);
  }

  /**
   * An offer as `verb`: done when it needs nothing more said, so that a refusal answers the click as a notice;
   * otherwise composed.
   */
  composeOffer(verb, offer, id) {
    this.composer.loadOffer(verb, offer, id);
    if (!this.composer.complete()) return this.composer.input.focus();
    const request = this.composer.request();
    this.composer.clear();
    return this.perform(request);
  }

  /**
   * Choosing which of several verbs an offer leaves open (what to say to someone): those the thing's offers
   * name, so that nothing the simulation would refuse outright is put to the player.
   */
  async chooseVerb(verbs, offer, id, x, y, offers = null, reply = false) {
    const list = offers || (await this.req({ type: 'offers', entity: id })).offers;
    const offered = verbs.filter((v) => list.some((o) => matches(v, o.request)));
    this.menuOffer = { offer, id };
    this.openMenu(() => talkMenu(this, offered.length ? offered : verbs, list, id, reply), x, y);
  }

  /** Talking to someone: what to say, from what one might say to them. */
  talkTo(id, el, reply = false) {
    const r = el.getBoundingClientRect();
    const offer = { request: { action: 'base:speak', targets: [id], refs: [], params: null }, ok: false };
    const speech = this.composer.verbs.filter((v) => v.action === 'base:speak');
    return this.chooseVerb(speech, offer, id, r.left, r.bottom + 4, null, reply);
  }

  /** Opens a closer look at something in the pane beside the scene. */
  async openCard(id) {
    this.closeMenu();
    await this.loadFocus(id);
    if (!this.percept(id)) {
      const p = await this.req({ type: 'perceive', entities: [id] });
      for (const x of p.entities) this.world.percepts.set(x.id, { prose: [], facts: [], tags: [], access: 'none', ...x });
    }
    this.render();
  }

  async loadFocus(id) {
    const offers = (await this.req({ type: 'offers', entity: id })).offers;
    const past = id === this.world.player ? (await this.req({ type: 'past' }).catch(() => ({ past: null }))).past : null;
    this.focus = { id, offers, past };
  }

  closeCard() {
    this.focus = null;
    this.render();
  }

  /** Opens a popover at (x, y); `build` gives its HTML, and is called again whenever the page renders. */
  openMenu(build, x, y) {
    this.menuBuild = build;
    this.el.menu.innerHTML = build();
    this.el.menu.hidden = false;
    const r = this.el.menu.getBoundingClientRect();
    this.el.menu.style.left = `${Math.max(8, Math.min(x, innerWidth - r.width - 8))}px`;
    this.el.menu.style.top = `${Math.max(8, Math.min(y, innerHeight - r.height - 8))}px`;
  }

  closeMenu() {
    this.el.menu.hidden = true;
    this.menuBuild = null;
    this.menuOffer = null;
  }

  // ----- input ------------------------------------------------------------------------------------

  bindEvents() {
    document.addEventListener('click', (ev) => this.click(ev));
    document.addEventListener('contextmenu', (ev) => {
      const el = ev.target.closest('a.ent[data-ent]');
      if (!el || el.closest('#inspector')) return;
      ev.preventDefault();
      this.openCard(Number(el.getAttribute('data-ent')));
    });
    document.addEventListener('keydown', (ev) => this.key(ev));
    document.addEventListener('keydown', (ev) => {
      const t = ev.target;
      if (ev.key === 'Enter' && t.classList && t.classList.contains('custom')) {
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
    if (!on('#composer')) this.composer.closeBrowser();
    if ((el = on('[data-pick]'))) return this.control(el.getAttribute('data-pick'));
    if (on('[data-create]')) return openCreator(this);
    if ((el = on('[data-offer]'))) {
      ev.preventDefault();
      const f = this.focus;
      if (f) {
        const r = el.getBoundingClientRect();
        this.takeOffer(f.offers[Number(el.getAttribute('data-offer'))], f.id, r.left, r.bottom + 4, f.offers);
      }
      return;
    }
    if ((el = on('[data-say]'))) {
      ev.preventDefault();
      const v = this.composer.verbs.find((x) => x.key === el.getAttribute('data-say'));
      const m = this.menuOffer;
      this.closeMenu();
      if (v && m) this.composeOffer(v, m.offer, m.id);
      return;
    }
    if (!on('#menu')) this.closeMenu();
    if (on('[data-dismiss-toast]')) {
      this.notice = null;
      return this.render();
    }
    if (on('[data-unfocus]')) return this.closeCard();
    if ((el = on('[data-expand]'))) {
      ev.preventDefault();
      const id = Number(el.getAttribute('data-expand'));
      const open = el.closest('.box').querySelector('.box-body') !== null;
      this.expanded.set(id, !open);
      return this.render();
    }
    if ((el = on('[data-primary]'))) {
      const id = Number(el.getAttribute('data-primary'));
      const offer = this.boxOffers.get(id);
      const r = el.getBoundingClientRect();
      if (offer) this.takeOffer(offer, id, r.left, r.bottom + 4);
      return;
    }
    if ((el = on('[data-talk]'))) return this.talkTo(Number(el.getAttribute('data-talk')), el);
    if ((el = on('[data-answer]'))) return this.talkTo(Number(el.getAttribute('data-answer')), el, true);
    if (on('[data-goto]')) {
      const go = this.composer.verbs.find((v) => v.action === 'base:go');
      if (go) {
        this.composer.setVerb(go);
        this.composer.input.focus();
      }
      return;
    }
    if ((el = on('[data-inspect]'))) {
      ev.preventDefault();
      return this.inspector.select(Number(el.getAttribute('data-inspect')));
    }
    if ((el = on('[data-card]'))) {
      ev.preventDefault();
      return this.openCard(Number(el.getAttribute('data-card')));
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
      if (!this.el.menu.hidden) return this.closeMenu();
      if (typing) return;
      if (this.inspector.open) return this.inspector.toggle(false);
      if (this.focus) return this.closeCard();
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
