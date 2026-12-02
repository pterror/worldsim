// Composing action requests: the player's only way to act, with exactly the actions NPCs have.
//
// Verbs come from the server's action registry: the general operations (go, put, take, speak, put on …) and
// the ways things afford of using or consuming them (a sink's `wash`, a book's `read`), each of those a verb
// of its own that requests its operation with `how`. An operation whose form takes a def parameter
// (`base:speak` takes a speech act) is offered once per def, so `greet`, `ask`, `flirt` are verbs of their
// own. Each verb's slots come from its form: positional targets, refs ("about"), params. Candidates for
// entity slots are the player's referents (what they perceive, carry, know), filtered by the slot's names;
// for what affords a verb, only what the server says affords it now. What one can do is what is with one
// affords and what the operations can be done with: the verbs offered are those.

import { esc, entLink, fmtDur, fmtNum, fmtClock, when } from "./present.js";
import { actionLabel, defLabel } from './world.js';
import { morph } from './morph.js';
import * as build from './build.js';
import { icon } from './icons.js';
import { rich } from './rich.js';

const SOURCE_ORDER = ['base:here', 'base:carried', 'base:nearby'];
const MAX_CANDS = 40;
const PLACEHOLDER = 'What do you do? Type a verb, or choose one';

/** Whether `req` is an instance of verb `v`: the same operation, one of its ways of doing it, the same fixed params. */
export function matches(v, req) {
  return (
    v.action === req.action &&
    (v.how ? v.how === req.how : !req.how) &&
    Object.entries(v.fixed).every(([k, x]) => req.params && req.params[k] === x)
  );
}

export class Composer {
  /**
   * A composer drawn into `root`. One made `within` another (typing on a device's screen) shares its verbs,
   * defs and choices, and calls `onDone` once what it composed is under way.
   */
  constructor(app, root, within = null, onDone = null) {
    this.app = app;
    this.root = root;
    this.onDone = onDone;
    this.defs = within ? within.defs : new Map();
    this.loadingDefs = within ? within.loadingDefs : new Set();
    // Choices for `pick` params, by source; cleared whenever the world moves on.
    this.choices = within ? within.choices : new Map();
    this.verbs = within ? within.verbs : [];
    this.actionVerbs = within ? within.actionVerbs : new Map();
    /** Whether every verb is laid out to choose from (nothing typed or chosen yet). */
    this.browsing = false;
    this.clear();
    root.innerHTML = `
      <div class="c-line">
        <span class="c-prompt" aria-hidden="true">›</span>
        <div class="c-chips"></div>
        <input class="c-input" data-keep spellcheck="false" autocomplete="off"
          placeholder="${PLACEHOLDER}" />
        <div class="c-status"></div>
        <button class="c-browse" type="button" title="What you can do with what is here">What you can do</button>
        <button class="c-do" type="button" title="Do it (Enter)">Do <kbd>⏎</kbd></button>
      </div>
      <div class="c-cands" data-noflash></div>`;
    this.input = root.querySelector('.c-input');
    this.chipsEl = root.querySelector('.c-chips');
    this.statusEl = root.querySelector('.c-status');
    this.candsEl = root.querySelector('.c-cands');
    this.input.addEventListener('input', () => {
      this.text = this.input.value;
      this.highlight = 0;
      this.render();
    });
    this.input.addEventListener('keydown', (ev) => this.key(ev));
    this.input.addEventListener('focus', () => {
      this.browsing = true;
      this.render();
    });
    root.querySelector('.c-do').addEventListener('click', () => this.submit());
    root.querySelector('.c-browse').addEventListener('click', () => {
      this.browsing = !this.browsing;
      if (this.browsing) this.input.focus();
      this.render();
    });
    root.addEventListener('click', (ev) => this.click(ev));
  }

  closeBrowser() {
    if (!this.browsing) return;
    this.browsing = false;
    this.render();
  }

  clear() {
    this.verb = null;
    this.fills = [];
    this.extra = {};
    this.active = -1;
    this.text = '';
    this.highlight = 0;
    this.check = null;
    this.checkSeq = 0;
    this.undo = [];
    this.cursor = null;
    if (this.input) this.input.value = '';
  }

  /** Defs having any of `names`, fetched once per set of names. */
  async loadDefs(names) {
    const key = names.join(',');
    if (this.defs.has(key)) return this.defs.get(key);
    const ids = new Set();
    for (const n of names) {
      const r = await this.app.req({ type: 'query', with: [n] });
      r.entities.forEach((e) => ids.add(e));
    }
    const got = ids.size ? await this.app.req({ type: 'get', entities: [...ids] }) : { entities: [] };
    const list = got.entities.filter((e) => e.def).map((e) => this.app.world.put(e));
    list.sort((a, b) => defLabel(a.def).localeCompare(defLabel(b.def)));
    this.defs.set(key, list);
    return list;
  }

  async buildVerbs(presented = []) {
    const look = (action, def) => presented.find((p) => p.action === action && (p.with || null) === (def || null));
    const verbs = [];
    /** How each action reads on its own, apart from any def it is made a verb of. */
    this.actionVerbs = new Map();
    const actions = [...this.app.world.actions.values()];
    // An operation done in the ways things afford is never a verb itself: its ways are.
    const afforded = new Set(actions.filter((a) => a.of).map((a) => a.of));
    for (const a of actions) {
      const form = a.form || null;
      const own = look(a.id, null);
      this.actionVerbs.set(a.id, { label: own?.label || actionLabel(a.id), icon: own?.icon || '' });
      if (afforded.has(a.id)) continue;
      if (a.of) {
        verbs.push({
          key: a.id,
          label: own?.label || actionLabel(a.id),
          icon: own?.icon || '',
          action: a.of,
          how: a.id,
          here: !!a.here,
          fixed: {},
          form,
          sexual: a.sexual,
        });
        continue;
      }
      // A def param makes a verb of each def when the action is presented that way (a verb `with` a def, as
      // speech acts are); otherwise the def is a part of the request like any other.
      const defParam = form && form.params.find((p) => p.kind === 'def');
      if (defParam && presented.some((p) => p.action === a.id && p.with)) {
        for (const d of await this.loadDefs(defParam.with_any)) {
          const sexual = !!this.app.world.comp(d, "base:SpeechAct")?.sexual;
          const p = look(a.id, d.def);
          verbs.push({
            key: `${a.id}|${d.def}`,
            label: p?.label || this.app.world.comp(d, 'base:Name')?.text || defLabel(d.def),
            icon: p?.icon || '',
            action: a.id,
            fixed: { [defParam.key]: d.def },
            form: mergeForms(form, this.app.world.comp(d, "base:Form")),
            sexual: a.sexual || sexual,
          });
        }
      } else {
        verbs.push({
          key: a.id,
          label: own?.label || actionLabel(a.id),
          icon: own?.icon || '',
          action: a.id,
          fixed: {},
          form,
          sexual: a.sexual,
        });
      }
    }
    this.verbs = verbs;
  }

  slotsOf(verb) {
    if (!verb.form) {
      return [
        { kind: 'target', role: 'on', with_any: [], optional: true, many: true },
        { kind: 'refs', role: 'about', with_any: [], optional: true, many: true },
        { kind: 'free', role: 'with', optional: true, many: true },
      ];
    }
    const slots = verb.form.targets.map((s) => ({ kind: 'target', ...s }));
    const refs = Array.isArray(verb.form.refs) ? verb.form.refs : verb.form.refs ? [verb.form.refs] : [];
    for (const r of refs) slots.push({ kind: 'refs', ...r });
    // What a person would never state (how much of a meal a dish is) the action infers; it is not asked.
    for (const p of verb.form.params) {
      if (!(p.key in verb.fixed) && !p.implicit)
        slots.push({ ...p, kind: 'param', role: p.key.replace(/_/g, ' '), pkind: p.kind, schema: p, structured: build.STRUCTURED.has(p.kind) });
    }
    return slots;
  }

  get slots() {
    return this.verb ? this.slotsOf(this.verb) : [];
  }

  /** What each part of `verb` holds before anything is chosen. */
  initialFills(verb) {
    return this.slotsOf(verb).map((s) => {
      const init = s.structured && !s.optional ? build.initial(this.app.world, s.schema) : undefined;
      return init === undefined ? [] : [init];
    });
  }

  /** Starts composing `v`, with its parts holding `fills` and `extra` the params no part takes. */
  setVerb(v, fills = this.initialFills(v), extra = {}) {
    this.verb = v;
    this.fills = fills;
    this.undo = [];
    this.cursor = null;
    this.extra = extra;
    this.active = this.startSlot();
    this.text = '';
    this.input.value = '';
    this.highlight = 0;
    this.changed();
  }

  /**
   * Where filling a verb starts: its first required part still open; else, when every part is optional, the
   * first that takes one thing (what a recipe is cooked from is a choice of one; whom it is for is a list).
   */
  startSlot() {
    const open = this.firstOpenSlot(0);
    if (open >= 0) return open;
    const order = this.readingOrder();
    const one = order.find((i) => !this.slots[i].many && !this.fills[i].length);
    return one !== undefined ? one : order.length ? order[0] : -1;
  }

  firstOpenSlot(from) {
    const slots = this.slots;
    for (let i = from; i < slots.length; i++) if (!slots[i].optional && !this.slotDone(slots[i], i)) return i;
    return -1;
  }

  /** What a whole request fills in each part of `verb`, and the params no part takes: `{ fills, extra }`. */
  fillsFor(verb, req) {
    const slots = this.slotsOf(verb);
    const fills = this.initialFills(verb);
    const extra = {};
    const targets = [...(req.targets || [])];
    slots.forEach((s, i) => {
      if (s.kind === 'target') {
        if (s.many) fills[i] = targets.splice(0);
        else if (targets.length) fills[i] = [targets.shift()];
      } else if (s.kind === 'refs') fills[i] = [];
      else if (s.kind === "param" && req.params && req.params[s.key] !== undefined) {
        const v = req.params[s.key];
        if (s.structured) fills[i] = [build.fromWire(this.app.world, s.schema, v, req.refs || [])];
        else fills[i] = s.many && Array.isArray(v) ? [...v] : [v];
      }
    });
    // Each ref goes to the first refs slot it fits with room left, in order: a recipe, then whom it is for.
    for (const r of req.refs || []) {
      const ent = this.app.world.get(r);
      const i = slots.findIndex((s, j) => s.kind === 'refs' && (s.many || !fills[j].length) && (!ent || this.fits(s, ent)));
      if (i >= 0) fills[i].push(r);
    }
    const known = new Set([...Object.keys(verb.fixed), ...slots.filter((s) => s.key).map((s) => s.key)]);
    if (req.params && typeof req.params === 'object') {
      for (const [k, x] of Object.entries(req.params)) if (!known.has(k)) extra[k] = x;
    }
    return { fills, extra };
  }

  request() {
    return this.verb ? this.requestOf(this.verb, this.fills, this.extra) : null;
  }

  /** The request `verb` makes with its parts holding `fills`. */
  requestOf(verb, fills, extra) {
    const req = { action: verb.action, targets: [], refs: [], params: { ...verb.fixed } };
    if (verb.how) req.how = verb.how;
    this.slotsOf(verb).forEach((s, i) => {
      const vals = fills[i];
      if (s.kind === 'target') req.targets.push(...vals);
      else if (s.kind === 'refs') req.refs.push(...vals);
      else if (s.kind === 'param' && s.structured && vals.length) req.params[s.key] = build.toWire(this.app.world, s.schema, vals[0], req.refs);
      else if (s.kind === 'param' && vals.length) req.params[s.key] = s.many ? vals : vals[0];
      else if (s.kind === 'free') for (const [k, v] of vals) req.params[k] = v;
    });
    Object.assign(req.params, extra);
    if (Object.keys(req.params).length === 0) req.params = null;
    return req;
  }

  complete() {
    return !!this.verb && this.completeOf(this.verb, this.fills);
  }

  /** Whether `verb` with its parts holding `fills` says everything it needs. */
  completeOf(verb, fills) {
    return this.slotsOf(verb).every((s, i) => this.filled(s, fills[i]));
  }

  slotDone(s, i) {
    return this.filled(s, this.fills[i]);
  }

  /** Whether part `s` holding `vals` is done. */
  filled(s, vals) {
    if (!vals.length) return !!s.optional;
    if (s.structured) return build.holes(this.app.world, s.schema, vals[0]).length === 0;
    return true;
  }

  /** Where in the active structured slot the next choice goes: the chosen position, or the first hole. */
  cursorPath() {
    const s = this.slots[this.active];
    if (!s || !s.structured) return null;
    if (this.cursor && this.cursor.slot === this.active) return this.cursor.path;
    const h = build.holes(this.app.world, s.schema, this.fills[this.active][0]);
    return h.length ? h[0].path : [];
  }

  changed() {
    this.check = null;
    this.render();
    this.runCheck();
  }

  async runCheck() {
    if (!this.complete()) return;
    const seq = ++this.checkSeq;
    const req = this.request();
    try {
      const r = await this.app.req({ type: 'check', request: req });
      if (seq === this.checkSeq) {
        this.check = r;
        this.render();
      }
    } catch (e) {
      if (seq === this.checkSeq) {
        this.check = { ok: false, code: 'client:error', detail: e.message };
        this.render();
      }
    }
  }

  /** Cached choices of `source`, fetching them if needed (and rendering again once they arrive). */
  choicesFor(source) {
    if (this.choices.has(source)) return this.choices.get(source);
    this.choices.set(source, null);
    this.app
      .req({ type: "choices", source })
      .then((r) => this.choices.set(source, r.choices))
      .catch(() => this.choices.set(source, []))
      .finally(() => this.render());
    return null;
  }

  fits(slot, ent) {
    if (!ent) return false;
    if (!slot.with_any || slot.with_any.length === 0) return true;
    return slot.with_any.some((n) => this.app.world.has(ent, n));
  }

  /** Puts an entity the player clicked into the active slot. Returns whether it was taken. */
  offerEntity(id) {
    if (!this.verb) return false;
    const ent = this.app.world.get(id);
    const slots = this.slots;
    const order = this.active >= 0 ? [this.active, ...slots.keys()] : [...slots.keys()];
    for (const i of order) {
      const s = slots[i];
      if (s.kind !== 'target' && s.kind !== 'refs') continue;
      if (!this.fits(s, ent)) continue;
      if (!s.many && this.fills[i].length) continue;
      if (this.fills[i].includes(id)) continue;
      this.fills[i].push(id);
      if (!s.many) this.active = this.firstOpenSlot(0);
      this.changed();
      this.input.focus();
      return true;
    }
    return false;
  }

  /**
   * Loads an offer for `thing` (see `base::interact`) as `verb`: what the offer fills, and the thing in the
   * slot the offer names when the request does not name it yet. Filling goes on from the first part left.
   */
  loadOffer(verb, offer, thing) {
    const { fills, extra } = this.offerFills(verb, offer, thing);
    this.setVerb(verb, fills, extra);
  }

  /** What an offer for `thing` as `verb` fills in its parts, without composing it: `{ fills, extra }`. */
  offerFills(verb, offer, thing) {
    const { fills, extra } = this.fillsFor(verb, { ...offer.request, params: { ...(offer.request.params || {}), ...verb.fixed } });
    if (offer.at) {
      const kind = offer.at.kind === 'target' ? 'target' : 'refs';
      const slot = this.slotsOf(verb).map((s, i) => [s, i]).filter(([s]) => s.kind === kind)[offer.at.index];
      if (slot && !fills[slot[1]].includes(thing)) fills[slot[1]].push(thing);
    }
    return { fills, extra };
  }

  /** An offer for `thing` as `verb` as a whole request when it needs nothing more said; otherwise null. */
  offerRequest(verb, offer, thing) {
    const { fills, extra } = this.offerFills(verb, offer, thing);
    return this.completeOf(verb, fills) ? this.requestOf(verb, fills, extra) : null;
  }

  // ----- candidates -------------------------------------------------------------------------------

  /**
   * The verbs the player can do now: the ways what is with them affords (per the server), speech when there is
   * someone to talk to, and every other operation whose required parts something they know of fits.
   */
  available() {
    const hows = new Set((this.app.afforded || []).map((r) => r.how));
    const world = this.app.world;
    const someone = this.app.referents.some(
      (r) => r.labels.includes('base:here') && r.id !== world.player && world.isPerson(world.get(r.id)),
    );
    return this.verbs.filter((v) => {
      if (v.how) return hows.has(v.how);
      if (v.action === 'base:speak') return someone;
      return this.slotsOf(v).every((s, i) => (s.kind !== 'target' && s.kind !== 'refs') || s.optional || this.entityCands(s, '', [], v, i).length > 0);
    });
  }

  candidates() {
    const q = this.text.trim().toLowerCase();
    if (!this.verb) {
      const verbs = this.available();
      if (!q) return [...verbs].sort((a, b) => a.label.localeCompare(b.label)).map((v) => ({ kind: 'verb', verb: v }));
      const out = [];
      for (const v of verbs) {
        const s = score(q, v.label);
        if (s > -Infinity) out.push({ kind: 'verb', verb: v, score: s });
      }
      out.sort((a, b) => b.score - a.score || a.verb.label.localeCompare(b.verb.label));
      return out.slice(0, MAX_CANDS);
    }
    const slot = this.slots[this.active];
    if (!slot) return this.openSlotCands(q);
    if (slot.kind === 'target' || slot.kind === 'refs') {
      return this.entityCands(slot, q, this.fills[this.active], this.verb, this.active).map((c) => ({ ...c, kind: 'ent', id: c.value }));
    }
    if (slot.kind === 'param' && slot.structured) {
      const world = this.app.world;
      const tree = this.fills[this.active][0];
      const path = this.cursorPath();
      const k = build.kindAt(world, slot.schema, tree, path);
      const out = build.candidates(world, k, tree, path, q, (lk, qq) => this.leaf(lk, qq));
      return out.map((c) => ({ ...c, kind: 'node' })).slice(0, MAX_CANDS * 2);
    }
    if (slot.kind === 'param') return this.leaf(slot.schema, q).map((c) => ({ ...c, kind: 'value' }));
    if (slot.kind === 'free') {
      const m = this.text.match(/^\s*([\w:.-]+)\s*=\s*(.+)$/);
      if (!m) return [];
      let val;
      try {
        val = JSON.parse(m[2]);
      } catch {
        val = m[2].trim();
      }
      return [{ kind: 'free', pair: [m[1], val], label: `${m[1]} = ${JSON.stringify(val)}` }];
    }
    return [];
  }

  accept(c) {
    if (!c) return;
    if (c.kind === 'verb') {
      this.setVerb(c.verb);
    } else if (c.kind === 'node') {
      const tree = this.fills[this.active][0];
      this.undo.push({ slot: this.active, tree });
      this.fills[this.active] = [build.setAt(tree, c.set.path, c.set.value)];
      this.cursor = c.set.open ? { slot: this.active, path: c.set.path } : null;
      this.text = '';
      this.input.value = '';
      this.highlight = 0;
      this.changed();
    } else if (c.kind === "slot") {
      this.active = c.slot;
      const s = this.slots[c.slot];
      if (s.structured && !this.fills[c.slot].length) {
        const init = build.initial(this.app.world, s.schema);
        if (init !== undefined) this.fills[c.slot] = [init];
      }
      this.cursor = null;
      this.text = "";
      this.input.value = "";
      this.highlight = 0;
      this.render();
    } else {
      const at = c.slot ?? this.active;
      const slot = this.slots[at];
      if (!slot) return;
      const v = c.kind === "ent" ? c.id : c.kind === "free" ? c.pair : c.value;
      if (slot.many) this.fills[at].push(v);
      else this.fills[at] = [v];
      this.text = '';
      this.input.value = '';
      this.highlight = 0;
      if (!slot.many) this.active = this.afterFilling(at);
      this.changed();
    }
    this.input.focus();
  }

  key(ev) {
    const cands = this.candidates();
    const typed = this.text.trim().length > 0;
    switch (ev.key) {
      case 'ArrowDown':
        this.highlight = Math.min(cands.length - 1, this.highlight + 1);
        this.render();
        ev.preventDefault();
        return;
      case 'ArrowUp':
        this.highlight = Math.max(0, this.highlight - 1);
        this.render();
        ev.preventDefault();
        return;
      case 'Enter': {
        ev.preventDefault();
        if (!this.verb && !typed) return;
        const slot = this.slots[this.active];
        const needs = !this.verb || (slot && !this.slotDone(slot, this.active));
        if ((typed || needs) && cands[this.highlight]) this.accept(cands[this.highlight]);
        else if (this.complete()) this.submit();
        return;
      }
      case 'Tab': {
        // Tab only ever moves between the parts of the act, in the order they read; the hint names where.
        ev.preventDefault();
        if (!this.slots.length) return;
        this.active = this.nextSlot(ev.shiftKey ? -1 : 1);
        this.text = '';
        this.input.value = '';
        this.cursor = null;
        this.highlight = 0;
        this.render();
        return;
      }
      case ' ': {
        // A verb typed out in full, then a space, starts filling it in.
        if (this.verb) return;
        const v = this.typedVerb();
        if (!v) return;
        ev.preventDefault();
        this.setVerb(v);
        return;
      }
      case 'Backspace': {
        if (this.input.value !== '') return;
        ev.preventDefault();
        if (!this.verb) return;
        const s = this.slots[this.active];
        const last = this.undo[this.undo.length - 1];
        if (s && s.structured && last && last.slot === this.active) {
          this.undo.pop();
          this.fills[this.active] = last.tree === undefined ? [] : [last.tree];
          this.cursor = null;
        } else if (this.active >= 0 && this.fills[this.active].length) this.fills[this.active].pop();
        else {
          let i = this.slots.length - 1;
          while (i >= 0 && this.fills[i].length === 0) i--;
          if (i >= 0) {
            this.fills[i].pop();
            this.active = i;
          } else this.clear();
        }
        this.changed();
        return;
      }
      case 'Escape':
        ev.preventDefault();
        if (this.verb || this.text) this.clear();
        else {
          this.browsing = false;
          this.input.blur();
        }
        this.render();
        return;
      default:
        if (/^[1-9]$/.test(ev.key) && ev.altKey) {
          ev.preventDefault();
          this.accept(cands[Number(ev.key) - 1]);
        }
    }
  }

  /**
   * The order the parts read in: what the verb acts on first, then the parts joined by a word ("for", "with"),
   * each group in the form's order. Tab and the sentence follow it.
   */
  readingOrder(slots = this.slots) {
    return slots.map((s, i) => [s, i]).sort(([a, i], [b, j]) => (a.role ? 1 : 0) - (b.role ? 1 : 0) || i - j).map(([, i]) => i);
  }

  /** The slot `step` places on from the active one in reading order, wrapping round. */
  nextSlot(step) {
    const order = this.readingOrder();
    const n = order.length;
    const at = order.indexOf(this.active);
    const from = at < 0 ? (step > 0 ? -1 : 0) : at;
    return order[(from + step + n) % n];
  }

  /** Where filling goes on after slot `at` gets its one value: a required part still open, else the next empty part. */
  afterFilling(at) {
    const open = this.firstOpenSlot(0);
    if (open >= 0) return open;
    const order = this.readingOrder();
    const later = order.slice(order.indexOf(at) + 1).find((j) => !this.fills[j].length);
    return later === undefined ? -1 : later;
  }

  /** The verb the text names exactly, unless a longer verb starts with it (`put` could be `put on`). */
  typedVerb() {
    const q = this.text.trim().toLowerCase();
    if (!q) return null;
    const verbs = this.available();
    const exact = verbs.filter((v) => v.label.toLowerCase() === q);
    if (exact.length !== 1) return null;
    if (verbs.some((v) => v.label.toLowerCase().startsWith(`${q} `))) return null;
    return exact[0];
  }

  click(ev) {
    const t = ev.target.closest('[data-c]');
    if (!t) return;
    ev.preventDefault();
    ev.stopPropagation();
    const what = t.getAttribute('data-c');
    if (what === 'cand') this.accept(this.candidates()[Number(t.getAttribute('data-i'))]);
    else if (what === 'node') {
      this.active = Number(t.getAttribute('data-i'));
      this.cursor = { slot: this.active, path: JSON.parse(t.getAttribute('data-path')) };
      this.highlight = 0;
      this.render();
      this.input.focus();
    } else if (what === 'slot') {
      this.active = Number(t.getAttribute('data-i'));
      this.cursor = null;
      this.highlight = 0;
      this.render();
      this.input.focus();
    } else if (what === 'unfill') {
      const i = Number(t.getAttribute('data-i'));
      this.fills[i].splice(Number(t.getAttribute('data-j')), 1);
      this.active = i;
      this.changed();
    } else if (what === 'unextra') {
      delete this.extra[t.getAttribute('data-k')];
      this.changed();
    } else if (what === 'verb') {
      this.clear();
      this.render();
      this.input.focus();
    }
  }

  async submit() {
    if (!this.complete()) {
      this.input.focus();
      return;
    }
    const req = this.request();
    const ok = await this.app.perform(req, this.root.querySelector('.c-line'));
    if (ok) {
      this.clear();
      this.browsing = false;
      this.input.blur();
      this.render();
      this.onDone?.();
    }
  }

  /**
   * With no slot active: entities for any entity slot still open (typing a name puts them where they fit),
   * then the optional slots not yet used, to open one.
   */
  openSlotCands(q) {
    const out = [];
    this.slots.forEach((s, i) => {
      const open = s.many || this.fills[i].length === 0;
      if ((s.kind === "target" || s.kind === "refs") && open && q) {
        for (const c of this.entityCands(s, q, this.fills[i], this.verb, i)) out.push({ ...c, kind: "ent", id: c.value, slot: i, note: `${s.role} · ${c.note}` });
      }
    });
    out.sort((a, b) => b.score - a.score);
    this.slots.forEach((s, i) => {
      if (this.fills[i].length === 0 && score(q, s.role) > -Infinity) out.push({ kind: "slot", slot: i, label: `+ ${s.role}`, note: s.optional ? "optional" : "" });
    });
    return out.slice(0, MAX_CANDS * 2);
  }

  /**
   * Entities from the player's referents fitting `slot` (slot `at` of `verb`), identical things grouped, best
   * match first. What affords a verb (its first target) is only what the server says affords it now.
   */
  entityCands(slot, q, exclude = [], verb = null, at = -1) {
    const world = this.app.world;
    const out = [];
    const groups = new Map();
    const affording = verb && verb.how && !verb.here && at === 0 && slot.kind === 'target' ? this.app.affordedBy(verb.how) : null;
    // Where one is affords things too (work, a class).
    const place = this.app.place;
    const pool =
      !affording || place === undefined || this.app.referents.some((r) => r.id === place)
        ? this.app.referents
        : [...this.app.referents, { id: place, source: 'base:here', labels: ['base:here'] }];
    for (const r of pool) {
      const ent = world.get(r.id);
      if (!ent || !this.fits(slot, ent) || exclude.includes(r.id)) continue;
      if (affording && !affording.has(r.id)) continue;
      // Identical things in the same container are one candidate: which sandwich is not a choice.
      const key = world.isPerson(ent) ? r.id : `${world.name(ent)}|${world.container(ent)}|${Object.keys(ent.components).sort().join()}`;
      const g = groups.get(key);
      if (g) {
        g.count++;
        continue;
      }
      const s = score(q, world.name(ent));
      if (s === -Infinity) continue;
      const rank = SOURCE_ORDER.indexOf(r.source);
      const where = world.container(ent);
      const inThing = where !== undefined && where !== this.app.place && where !== world.player && !world.has(ent, 'base:Place');
      const c = {
        value: r.id,
        label: world.name(ent),
        note: inThing ? `in ${world.name(where)}` : sourceLabel(r.source),
        count: 1,
        score: s - (rank < 0 ? 3 : rank) * 0.5,
      };
      groups.set(key, c);
      out.push(c);
    }
    // A slot the actor may fill themselves (whom a dish is for) offers them too, first.
    if (slot.actor && !exclude.includes(world.player) && (!affording || affording.has(world.player))) {
      const s = Math.max(score(q, 'yourself'), score(q, 'me'), score(q, 'you'));
      if (s > -Infinity) out.push({ value: world.player, label: 'yourself', note: '', count: 1, score: s + 1 });
    }
    out.sort((a, b) => b.score - a.score);
    return out.slice(0, MAX_CANDS);
  }

  /** Candidates for a param of a leaf kind: `{ value, label, note? }`. */
  leaf(k, q) {
    switch (k.kind) {
      case 'ref':
        return this.entityCands(k, q).map((c) => ({ ...c, value: { $ent: c.value } }));
      case 'choice':
        return k.options.filter((o) => score(q, o) > -Infinity).map((o) => ({ value: o, label: o }));
      case 'flag':
        return [true, false].map((b) => ({ value: b, label: b ? 'yes' : 'no' }));
      case 'def': {
        const key = k.with_any.join(',');
        if (!this.defs.has(key)) {
          if (!this.loadingDefs.has(key)) {
            this.loadingDefs.add(key);
            this.loadDefs(k.with_any).then(() => this.render());
          }
          return [];
        }
        return this.defs
          .get(key)
          .map((d) => ({ value: d.def, label: this.app.world.comp(d, 'base:Name')?.text || defLabel(d.def), score: 0 }))
          .map((c) => ({ ...c, score: score(q, c.label) }))
          .filter((c) => c.score > -Infinity)
          .sort((a, b) => b.score - a.score)
          .slice(0, MAX_CANDS);
      }
      case 'pick': {
        const list = this.choicesFor(k.source);
        if (!list) return [];
        return list
          .map((c) => ({ value: c.value, label: c.label, note: c.group, score: score(q, c.label) }))
          .filter((c) => c.score > -Infinity)
          .sort((a, b) => b.score - a.score)
          .slice(0, MAX_CANDS);
      }
      case 'number': {
        const v = parseNumber(q, k.unit);
        const presets = k.unit === 'min' ? [5, 15, 30, 60, 120, 240, 480] : k.default !== undefined && k.default !== null ? [k.default] : [];
        const out = [];
        if (v !== null) out.push({ value: v, label: numLabel(v, k.unit) });
        for (const p of presets) if (p !== v && (!q || numLabel(p, k.unit).startsWith(q))) out.push({ value: p, label: numLabel(p, k.unit) });
        return out;
      }
      case 'time': {
        const v = parseTime(q, this.app.world.now);
        return v === null ? [] : [{ value: v, label: timeLabel(v, this.app.world.now) }];
      }
      case 'text':
        return q ? [{ value: this.text.trim(), label: `“${this.text.trim()}”` }] : [];
      default:
        return [];
    }
  }

  leafLabel(k, v) {
    if (k.kind === 'number') return numLabel(v, k.unit);
    if (k.kind === 'time') return timeLabel(v, this.app.world.now);
    if (k.kind === 'pick') {
      const c = (this.choices.get(k.source) || []).find((x) => JSON.stringify(x.value) === JSON.stringify(v));
      return c ? c.label : JSON.stringify(v);
    }
    return typeof v === 'string' ? v : JSON.stringify(v);
  }

  // ----- rendering --------------------------------------------------------------------------------

  valueChip(slot, v) {
    if (slot.kind === 'target' || slot.kind === 'refs') return `<span class="cv ent-chip">${this.app.thingHtml(v)}</span>`;
    if (slot.kind === 'free') return `<span class="cv">${esc(v[0])}=${esc(JSON.stringify(v[1]))}</span>`;
    if (slot.pkind === 'number') return `<span class="cv">${esc(numLabel(v, slot.unit))}</span>`;
    if (slot.pkind === 'time') return `<span class="cv">${esc(timeLabel(v, this.app.world.now))}</span>`;
    if (slot.pkind === 'def' && typeof v === 'string') {
      const d = [...this.defs.values()].flat().find((x) => x.def === v);
      return `<span class="cv">${esc(d ? this.app.world.comp(d, 'base:Name')?.text || defLabel(v) : defLabel(v))}</span>`;
    }
    if (slot.pkind === "pick") {
      const c = (this.choices.get(slot.source) || []).find((x) => JSON.stringify(x.value) === JSON.stringify(v));
      return `<span class="cv">${esc(c ? c.label : '…')}</span>`;
    }
    if (slot.pkind === 'flag') return `<span class="cv">${v ? 'yes' : 'no'}</span>`;
    return `<span class="cv">${esc(typeof v === 'string' ? v : JSON.stringify(v))}</span>`;
  }

  /** Whether a slot shows in the sentence: what it needs, what is filled, and where one is choosing. */
  shown(s, i) {
    return !s.optional || this.fills[i].length > 0 || i === this.active;
  }

  render() {
    const world = this.app.world;
    let chips = '';
    if (this.verb) {
      chips += `<button class="chip verb ${this.verb.sexual ? 'sexual' : ''}" data-c="verb" title="start again">${icon(
        this.verb.icon,
      )}${esc(this.verb.label)}</button>`;
      const extra = [];
      for (const i of this.readingOrder()) {
        const s = this.slots[i];
        const vals = this.fills[i];
        if (!this.shown(s, i)) {
          extra.push(`<button class="slot-add" data-c="slot" data-i="${i}">+ ${esc(s.role || s.hint)}</button>`);
          continue;
        }
        const active = i === this.active ? 'active' : '';
        const inner = s.structured
          ? build.render(world, s.schema, vals[0], [], i, i === this.active ? this.cursorPath() : null, (k, v) => this.leafLabel(k, v))
          : vals.length
          ? vals
              .map((v, j) => `${this.valueChip(s, v)}<a class="x" data-c="unfill" data-i="${i}" data-j="${j}" title="remove">×</a>`)
              .join('')
          : `<span class="ph">${esc(s.hint || "…")}</span>`;
        chips += `<span class="slot ${active} ${s.optional ? 'opt' : 'req'} ${vals.length ? 'filled' : ''}" data-c="slot" data-i="${i}">${s.role ? `<span class="role">${esc(s.role)}</span>` : ""}${inner}</span>`;
      }
      chips += extra.join('');
    }
    morph(this.chipsEl, chips);

    let status = '';
    const busy = this.app.doing();
    const started = this.fills.some((f) => f.length);
    if (this.verb && this.complete() && this.check && (this.check.ok || started)) {
      status = this.check.ok
        ? `<span class="st ok">${busy ? `stops ${esc(verbLabel(this.app, busy.request))}` : ''}</span>`
        : `<span class="st no">${esc(refusalText(this.check))}</span>`;
    }
    morph(this.statusEl, status);
    this.root.querySelector('.c-do').disabled = !(this.complete() && (!this.check || this.check.ok));
    this.root.classList.toggle('composing', !!this.verb);
    this.input.placeholder = this.verb ? 'type to narrow the choices' : PLACEHOLDER;

    const browse = !this.verb && !this.text.trim() && this.browsing;
    const cands = this.verb || this.text.trim() || browse ? this.candidates() : [];
    if (this.highlight >= cands.length) this.highlight = Math.max(0, cands.length - 1);
    const slot = this.slots[this.active];
    const verbButton = (c, i, hl) =>
      `<button class="cand verb-cand ${hl} ${c.verb.sexual ? 'sexual' : ''}" data-c="cand" data-i="${i}">${icon(c.verb.icon)}<span class="vl">${esc(
        c.verb.label,
      )}</span></button>`;
    if (browse) {
      morph(
        this.candsEl,
        `<div class="c-head"><span>What you can do</span><span class="keys">type to search · <kbd>Esc</kbd> closes</span></div><div class="c-browser">${cands
          .map((c, i) => verbButton(c, i, ''))
          .join('')}</div>`,
      );
      this.root.classList.add('open');
      return;
    }
    let body = cands
      .map((c, i) => {
        const hl = i === this.highlight ? 'hl' : '';
        if (c.kind === 'verb') return verbButton(c, i, hl);
        const note = c.note || c.group;
        const label = c.kind === 'ent' ? this.app.thingHtml(c.id) : `<b>${esc(c.label)}</b>`;
        return `<button class="cand ${hl}" data-c="cand" data-i="${i}">${label}${c.count > 1 ? `<span class="count">×${c.count}</span>` : ''}${
          note ? `<small>${esc(note)}</small>` : ''
        }</button>`;
      })
      .join('');
    if (slot && slot.pkind === 'text' && !cands.length) body = '<span class="hint">type it</span>';
    if (slot && slot.pkind === 'time' && !cands.length) body = '<span class="hint">type a time: 18:30, 7am, tomorrow 9:15</span>';
    if (this.verb && slot && !cands.length && !body) body = `<span class="hint">nothing you know of fits</span>`;
    const head = !this.verb ? "" : slot ? esc(slot.hint || slot.role) : "";
    const keys = [];
    if (this.verb && this.slots.length > 1) {
      const next = this.slots[this.nextSlot(1)];
      if (next) keys.push(`<kbd>Tab</kbd> → ${esc(next.role || next.hint)}`);
    }
    if (this.complete()) keys.push('<kbd>⏎</kbd> do it');
    morph(
      this.candsEl,
      body
        ? `<div class="c-head"><span>${head}</span><span class="keys">${keys.join(' · ')}</span></div><div class="c-list">${body}</div>`
        : '',
    );
    this.root.classList.toggle('open', !!body);
  }
}

/** Subsequence match: higher is better; -Infinity if `q` is not a subsequence of `s`. */
export function score(q, s) {
  if (!q) return 0;
  const t = s.toLowerCase();
  if (t.startsWith(q)) return 100 - t.length * 0.1;
  const words = t.split(/[\s/_-]+/);
  if (words.some((w) => w.startsWith(q))) return 80 - t.length * 0.1;
  const idx = t.indexOf(q);
  if (idx >= 0) return 60 - idx;
  let j = 0;
  let gaps = 0;
  for (let i = 0; i < t.length && j < q.length; i++) {
    if (t[i] === q[j]) j++;
    else if (j > 0) gaps++;
  }
  return j === q.length ? 30 - gaps : -Infinity;
}

/** Parses a number; for minutes also durations like `1h30`, `90m`, `2.5h`. */
export function parseNumber(q, unit) {
  if (!q) return null;
  if (unit === 'min') {
    const m = q.match(/^(?:(\d+(?:\.\d+)?)\s*h)?\s*(?:(\d+(?:\.\d+)?)\s*m?(?:in)?)?$/);
    if (m && (m[1] || m[2])) return Math.round(((Number(m[1] || 0) * 60) + Number(m[2] || 0)) * 100) / 100;
    return null;
  }
  const n = Number(q);
  return Number.isFinite(n) ? n : null;
}

const WEEKDAYS = ['sunday', 'monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday'];

/**
 * A time typed as people say it ("18:30", "7am", "noon", "tomorrow 9:15", "friday 8pm"), as ms on the world's
 * clock: the next such time after `now` unless a day is named.
 */
export function parseTime(q, now) {
  const m = q.trim().toLowerCase().match(/^(?:(today|tomorrow|[a-z]+)\s+)?(?:(noon|midday|midnight)|(\d{1,2})(?:[:.h](\d{2}))?\s*(am|pm)?)$/);
  if (!m) return null;
  const [, day, word, h, min, ap] = m;
  let hh;
  let mm = 0;
  if (word) hh = word === 'midnight' ? 0 : 12;
  else {
    hh = Number(h);
    mm = Number(min || 0);
    if (ap === 'pm' && hh < 12) hh += 12;
    if (ap === 'am' && hh === 12) hh = 0;
    if (hh > 23 || mm > 59 || (!min && !ap && h.length > 2)) return null;
  }
  const start = Math.floor(now / 86_400_000) * 86_400_000;
  let at = start + hh * 3_600_000 + mm * 60_000;
  if (!day || day === 'today') {
    if (!day && at <= now) at += 86_400_000;
  } else if (day === 'tomorrow') at += 86_400_000;
  else {
    const wd = WEEKDAYS.findIndex((d) => d.startsWith(day) && day.length >= 2);
    if (wd < 0) return null;
    const ahead = (wd - new Date(now).getUTCDay() + 7) % 7;
    at += ahead * 86_400_000;
    if (at <= now) at += 7 * 86_400_000;
  }
  return at;
}

/** A time to come, as one would say it: "18:30", "tomorrow 07:00", "in 3 d". */
export function timeLabel(at, now) {
  const days = Math.floor(at / 86_400_000) - Math.floor(now / 86_400_000);
  if (days === 0) return fmtClock(at);
  if (days === 1) return `tomorrow ${fmtClock(at)}`;
  if (days < 7) return `${WEEKDAYS[new Date(at).getUTCDay()]} ${fmtClock(at)}`;
  return `${when(at, now)} ${fmtClock(at)}`;
}

function numLabel(v, unit) {
  if (unit === 'min') return fmtDur(v * 60_000);
  return unit ? `${fmtNum(v)} ${unit}` : fmtNum(v);
}

export function sourceLabel(source) {
  switch (source) {
    case 'base:here':
      return 'here';
    case 'base:carried':
      return 'carried';
    case 'base:nearby':
      return 'nearby';
    default:
      return "";
  }
}

/** What a refusal means to the person refused, in their terms; the code and detail are for logs. */
export function refusalText(r) {
  return r.say || "You can't do that right now.";
}

/**
 * A request as the sentence the composer would build: the verb, then each part in the order its form reads,
 * by role. What the action infers and what a proposer noted for itself are not part of it.
 */
export function requestPhrase(app, req) {
  const world = app.world;
  const verb = findVerb(app, req);
  const label = verb ? verb.label : actionLabel(req.how || req.action);
  const parts = [`<b class="verbw">${icon(verb?.icon || '')}${esc(label)}</b>`];
  const said = app.phrases.get(JSON.stringify(req));
  // A mod that words its own requests (cooking, eating) says the whole of it, verb included.
  if (said && req.action !== 'base:speak') return `${icon(verb?.icon || '')}<span class="phrased">${rich(said)}</span>`;
  if (said) {
    const to = (req.targets || []).map((id) => (id === world.player ? `<b class="you">you</b>` : entLink(world, id)));
    return `${parts[0]}${to.length ? ` ${to.join(", ")}` : ""} <span class="said-words">${rich(said)}</span>`;
  }
  const slots = verb ? app.composer.slotsOf(verb) : [];
  const who = (id) => (id === world.player ? `<b class="you">you</b>` : entLink(world, id));
  const targets = [...(req.targets || [])];
  const inContent = contentEnts(app, req);
  const refs = (req.refs || []).filter((r) => !inContent.has(r));
  const role = (s) => (s.role ? `<i>${esc(s.role)}</i> ` : '');
  const pieces = new Map();
  slots.forEach((s, i) => {
    const put = (x) => pieces.set(i, x);
    if (s.kind === "target") {
      const vals = s.many ? targets.splice(0) : targets.length ? [targets.shift()] : [];
      if (vals.length) put(`${role(s)}${vals.map(who).join(', ')}`);
    } else if (s.kind === 'refs') {
      const vals = [];
      for (let k = 0; k < refs.length; ) {
        const e = world.get(refs[k]);
        if ((s.many || !vals.length) && (!e || app.composer.fits(s, e))) vals.push(...refs.splice(k, 1));
        else k++;
      }
      if (vals.length) put(`${role(s)}${vals.map(who).join(', ')}`);
    } else if (s.kind === 'param' && req.params && req.params[s.key] !== undefined) {
      const united = s.pkind === 'number' && s.unit;
      put(`${united ? "" : role(s)}${esc(paramText(app, s, req.params[s.key], req.refs || []))}`);
    }
  });
  for (const i of app.composer.readingOrder(slots)) if (pieces.has(i)) parts.push(pieces.get(i));
  if (!verb) for (const t of targets) parts.push(who(t));
  return parts.join(' ');
}

/** The verb a request is an instance of, as the composer names it. */
export function verbLabel(app, req) {
  const verb = app.composer.verbs.find((v) => matches(v, req));
  return verb ? verb.label : actionLabel(req.how || req.action);
}

/** An action's form extended by the form on the def chosen for it (the slots a speech act adds). */
function mergeForms(form, extra) {
  if (!extra) return form;
  return {
    targets: [...form.targets, ...(extra.targets || [])],
    refs: extra.refs || form.refs,
    params: [...form.params, ...(extra.params || [])],
  };
}

/** A param value as text: numbers in their unit, picked values by their label, anything else as JSON. */
function paramText(app, slot, v, refs = []) {
  if (slot && slot.structured) {
    const world = app.world;
    return build.text(world, slot.schema, build.fromWire(world, slot.schema, v, refs), (k, x) => app.composer.leafLabel(k, x));
  }
  if (slot && slot.pkind === "number") return numLabel(v, slot.unit);
  if (slot && slot.pkind === 'time') return timeLabel(v, app.world.now);
  if (slot && slot.pkind === "def" && typeof v === "string") return defLabel(v);
  if (slot && slot.pkind === 'pick') {
    const list = app.composer.choices.get(slot.source) || [];
    const label = (x) => (list.find((c) => JSON.stringify(c.value) === JSON.stringify(x)) || {}).label;
    const vals = Array.isArray(v) && slot.many ? v : [v];
    return vals.map((x) => label(x) || JSON.stringify(x)).join(', ');
  }
  if (typeof v === 'number') return numLabel(v);
  return typeof v === 'string' ? v : JSON.stringify(v);
}

/** The params of a request beyond those its verb fixes, as [label or '', text] pairs. */
export function paramParts(app, req) {
  const verb = findVerb(app, req);
  const slots = verb ? app.composer.slotsOf(verb) : [];
  const out = [];
  if (!req.params || typeof req.params !== 'object') return out;
  for (const [k, v] of Object.entries(req.params)) {
    const slot = slots.find((s) => s.kind === "param" && s.key === k);
    if (!slot) continue;
    const united = slot.pkind === "number" && slot.unit;
    out.push([united ? "" : k, paramText(app, slot, v, req.refs || [])]);
  }
  return out;
}

function findVerb(app, req) {
  return app.composer.verbs.find((v) => matches(v, req));
}

/**
 * Which verb an offer is, as `key`, and how it reads on a button. Offers of an action that is a verb per def
 * (each speech act of talking) are one entry, the action's own verb, which asks which.
 */
export function offerVerb(app, o) {
  const action = o.request.action;
  if (o.at && o.at.kind === 'refs' && action === 'base:speak') return { key: `${action}|refs`, label: 'talk about it', icon: 'mdi:chat' };
  const v = findVerb(app, o.request);
  if (v && !Object.keys(v.fixed).length) return { key: v.key, label: v.label, icon: v.icon };
  const a = app.composer.actionVerbs.get(o.request.how || action);
  return { key: o.request.how || action, ...(a || { label: action, icon: '' }) };
}

/**
 * Refs that a request's structured content points at. They are shown where the content names them, not
 * again as what the request is about.
 */
export function contentEnts(app, req) {
  const out = new Set();
  const verb = findVerb(app, req);
  if (!verb || !req.params) return out;
  for (const s of app.composer.slotsOf(verb)) {
    if (s.structured && req.params[s.key] !== undefined)
      build.entsIn(build.fromWire(app.world, s.schema, req.params[s.key], req.refs || []), out);
  }
  return out;
}
