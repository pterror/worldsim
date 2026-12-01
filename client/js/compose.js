// Composing action requests: the player's only way to act, with exactly the actions NPCs have.
//
// Verbs come from the server's action registry. An action whose form takes a def parameter (`base:speak`
// takes a speech act) is offered once per def, so `greet`, `ask`, `flirt` are verbs of their own. Each verb's
// slots come from its form: positional targets, refs ("about"), params. Candidates for entity slots are the
// player's referents (what they perceive, carry, know), filtered by the slot's names. Actions without a
// form get open slots (any targets, any refs, free params), so nothing a mod defines is out of reach.

import { esc, entLink, fmtDur, fmtNum, nsOf } from "./present.js";
import { actionLabel, defLabel } from './world.js';
import { morph } from './morph.js';
import * as build from './build.js';

const SOURCE_ORDER = ['base:here', 'base:carried', 'base:nearby'];
const MAX_CANDS = 40;

export class Composer {
  constructor(app, root) {
    this.app = app;
    this.root = root;
    this.defs = new Map();
    this.loadingDefs = new Set();
    // Choices for `pick` params, by source; cleared whenever the world moves on.
    this.choices = new Map();
    this.verbs = [];
    this.clear();
    root.innerHTML = `
      <div class="c-line">
        <span class="c-prompt" aria-hidden="true">›</span>
        <div class="c-chips"></div>
        <input class="c-input" data-keep spellcheck="false" autocomplete="off"
          placeholder="What do you do? Type a verb, or click anyone or anything" />
        <div class="c-status"></div>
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
    this.input.addEventListener('focus', () => this.render());
    root.querySelector('.c-do').addEventListener('click', () => this.submit());
    root.addEventListener('click', (ev) => this.click(ev));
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

  async buildVerbs() {
    const verbs = [];
    for (const a of this.app.world.actions.values()) {
      const form = a.form || null;
      const defParam = form && form.params.find((p) => p.kind === 'def');
      if (defParam) {
        for (const d of await this.loadDefs(defParam.with_any)) {
          const sexual = !!this.app.world.comp(d, "base:SpeechAct")?.sexual;
          verbs.push({
            key: `${a.id}|${d.def}`,
            label: this.app.world.comp(d, 'base:Name')?.text || defLabel(d.def),
            via: actionLabel(a.id),
            action: a.id,
            fixed: { [defParam.key]: d.def },
            form: mergeForms(form, this.app.world.comp(d, "base:Form")),
            sexual: a.sexual || sexual,
          });
        }
      } else {
        verbs.push({ key: a.id, label: actionLabel(a.id), via: '', action: a.id, fixed: {}, form, sexual: a.sexual });
      }
    }
    // Verbs that read the same (a speech act defined by two mods) are told apart by the defining mod.
    const count = new Map();
    for (const v of verbs) count.set(v.label, (count.get(v.label) || 0) + 1);
    for (const v of verbs) {
      const def = v.fixed && Object.values(v.fixed)[0];
      if (count.get(v.label) > 1 && typeof def === "string") v.via = `${v.via ? `${v.via} · ` : ""}${nsOf(def)}`;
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
    if (verb.form.refs) slots.push({ kind: 'refs', ...verb.form.refs });
    for (const p of verb.form.params) {
      if (!(p.key in verb.fixed))
        slots.push({ ...p, kind: 'param', role: p.key.replace(/_/g, ' '), pkind: p.kind, schema: p, structured: build.STRUCTURED.has(p.kind) });
    }
    return slots;
  }

  get slots() {
    return this.verb ? this.slotsOf(this.verb) : [];
  }

  setVerb(v) {
    this.verb = v;
    this.fills = this.slotsOf(v).map((s) => {
      const init = s.structured && !s.optional ? build.initial(this.app.world, s.schema) : undefined;
      return init === undefined ? [] : [init];
    });
    this.undo = [];
    this.cursor = null;
    this.extra = {};
    this.active = this.firstOpenSlot(0);
    this.text = '';
    this.input.value = '';
    this.highlight = 0;
    this.changed();
  }

  firstOpenSlot(from) {
    const slots = this.slots;
    for (let i = from; i < slots.length; i++) if (!slots[i].optional && !this.slotDone(slots[i], i)) return i;
    return -1;
  }

  /** Loads a whole request (a suggestion, a reply) into the composer. */
  load(req) {
    const verb =
      this.verbs.find(
        (v) => v.action === req.action && Object.entries(v.fixed).every(([k, x]) => req.params && req.params[k] === x),
      ) || this.verbs.find((v) => v.action === req.action);
    if (!verb) return;
    this.setVerb(verb);
    const slots = this.slots;
    const targets = [...(req.targets || [])];
    slots.forEach((s, i) => {
      if (s.kind === 'target') {
        if (s.many) this.fills[i] = targets.splice(0);
        else if (targets.length) this.fills[i] = [targets.shift()];
      } else if (s.kind === 'refs') this.fills[i] = [...(req.refs || [])];
      else if (s.kind === "param" && req.params && req.params[s.key] !== undefined) {
        const v = req.params[s.key];
        if (s.structured) this.fills[i] = [build.fromWire(this.app.world, s.schema, v, req.refs || [])];
        else this.fills[i] = s.many && Array.isArray(v) ? [...v] : [v];
      }
    });
    const known = new Set([...Object.keys(verb.fixed), ...slots.filter((s) => s.key).map((s) => s.key)]);
    if (req.params && typeof req.params === 'object') {
      for (const [k, x] of Object.entries(req.params)) if (!known.has(k)) this.extra[k] = x;
    }
    this.active = this.firstOpenSlot(0);
    this.changed();
  }

  request() {
    if (!this.verb) return null;
    const req = { action: this.verb.action, targets: [], refs: [], params: { ...this.verb.fixed } };
    this.slots.forEach((s, i) => {
      const vals = this.fills[i];
      if (s.kind === 'target') req.targets.push(...vals);
      else if (s.kind === 'refs') req.refs.push(...vals);
      else if (s.kind === 'param' && s.structured && vals.length) req.params[s.key] = build.toWire(this.app.world, s.schema, vals[0], req.refs);
      else if (s.kind === 'param' && vals.length) req.params[s.key] = s.many ? vals : vals[0];
      else if (s.kind === 'free') for (const [k, v] of vals) req.params[k] = v;
    });
    Object.assign(req.params, this.extra);
    if (Object.keys(req.params).length === 0) req.params = null;
    return req;
  }

  complete() {
    return this.verb && this.slots.every((s, i) => this.slotDone(s, i));
  }

  slotDone(s, i) {
    const vals = this.fills[i];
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

  /** Verbs that can start with `id` as their first target, and verbs that can be about it. */
  verbsFor(id) {
    const ent = this.app.world.get(id);
    const acting = [];
    const about = [];
    for (const v of this.verbs) {
      const slots = this.slotsOf(v);
      const t = slots.find((s) => s.kind === 'target');
      if (t && v.form && this.fits(t, ent)) acting.push(v);
      const r = slots.find((s) => s.kind === 'refs');
      if (r && v.form && this.fits(r, ent) && !(t && this.fits(t, ent))) about.push(v);
    }
    return { acting, about };
  }

  startWith(verb, id, asRef) {
    this.setVerb(verb);
    const slots = this.slots;
    const i = slots.findIndex((s) => (asRef ? s.kind === 'refs' : s.kind === 'target'));
    if (i >= 0) this.fills[i].push(id);
    this.active = this.firstOpenSlot(0);
    this.changed();
    this.input.focus();
  }

  // ----- candidates -------------------------------------------------------------------------------

  candidates() {
    const q = this.text.trim().toLowerCase();
    if (!this.verb) {
      const out = [];
      for (const v of this.verbs) {
        const s = score(q, v.label);
        const s2 = v.via ? score(q, `${v.via} ${v.label}`) - 1 : -Infinity;
        const best = Math.max(s, s2);
        if (best > -Infinity) out.push({ kind: 'verb', verb: v, score: best });
      }
      out.sort((a, b) => b.score - a.score || (a.verb.via ? 1 : 0) - (b.verb.via ? 1 : 0) || a.verb.label.localeCompare(b.verb.label));
      return out.slice(0, MAX_CANDS);
    }
    const slot = this.slots[this.active];
    if (!slot) return this.openSlotCands(q);
    if (slot.kind === 'target' || slot.kind === 'refs') {
      return this.entityCands(slot, q, this.fills[this.active]).map((c) => ({ ...c, kind: 'ent', id: c.value }));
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
      if (!slot.many) {
        const next = this.firstOpenSlot(0);
        this.active = next;
      }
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
        const slot = this.slots[this.active];
        const needs = !this.verb || (slot && !this.slotDone(slot, this.active));
        if ((typed || needs) && cands[this.highlight]) this.accept(cands[this.highlight]);
        else if (this.complete()) this.submit();
        return;
      }
      case 'Tab': {
        ev.preventDefault();
        if (typed && cands[this.highlight]) {
          this.accept(cands[this.highlight]);
          return;
        }
        const n = this.slots.length;
        if (!n) return;
        this.active = ((this.active < 0 ? -1 : this.active) + (ev.shiftKey ? n - 1 : 1)) % n;
        this.cursor = null;
        this.highlight = 0;
        this.render();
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
        if (this.verb || this.text) {
          this.clear();
          this.render();
        } else this.input.blur();
        return;
      default:
        if (/^[1-9]$/.test(ev.key) && ev.altKey) {
          ev.preventDefault();
          this.accept(cands[Number(ev.key) - 1]);
        }
    }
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
    const ok = await this.app.perform(req);
    if (ok) {
      this.clear();
      this.input.blur();
      this.render();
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
        for (const c of this.entityCands(s, q, this.fills[i])) out.push({ ...c, kind: "ent", id: c.value, slot: i, note: `${s.role} · ${c.note}` });
      }
    });
    out.sort((a, b) => b.score - a.score);
    this.slots.forEach((s, i) => {
      if (this.fills[i].length === 0 && score(q, s.role) > -Infinity) out.push({ kind: "slot", slot: i, label: `+ ${s.role}`, note: s.optional ? "optional" : "" });
    });
    return out.slice(0, MAX_CANDS * 2);
  }

  /** Entities from the player's referents fitting `slot`, identical things grouped, best match first. */
  entityCands(slot, q, exclude = []) {
    const world = this.app.world;
    const out = [];
    const groups = new Map();
    for (const r of this.app.referents) {
      const ent = world.get(r.id);
      if (!ent || !this.fits(slot, ent) || exclude.includes(r.id)) continue;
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
      case 'text':
        return q ? [{ value: this.text.trim(), label: `“${this.text.trim()}”` }] : [];
      default:
        return [];
    }
  }

  leafLabel(k, v) {
    if (k.kind === 'number') return numLabel(v, k.unit);
    if (k.kind === 'pick') {
      const c = (this.choices.get(k.source) || []).find((x) => JSON.stringify(x.value) === JSON.stringify(v));
      return c ? c.label : JSON.stringify(v);
    }
    return typeof v === 'string' ? v : JSON.stringify(v);
  }

  // ----- rendering --------------------------------------------------------------------------------

  valueChip(slot, v) {
    const world = this.app.world;
    if (slot.kind === 'target' || slot.kind === 'refs') return `<span class="cv ent-chip">${esc(world.name(v))}</span>`;
    if (slot.kind === 'free') return `<span class="cv">${esc(v[0])}=${esc(JSON.stringify(v[1]))}</span>`;
    if (slot.pkind === 'number') return `<span class="cv">${esc(numLabel(v, slot.unit))}</span>`;
    if (slot.pkind === "pick") {
      const c = (this.choices.get(slot.source) || []).find((x) => JSON.stringify(x.value) === JSON.stringify(v));
      return `<span class="cv">${esc(c ? c.label : JSON.stringify(v))}</span>`;
    }
    return `<span class="cv">${esc(typeof v === 'string' ? v : JSON.stringify(v))}</span>`;
  }

  render() {
    const world = this.app.world;
    let chips = '';
    if (this.verb) {
      chips += `<button class="chip verb ${this.verb.sexual ? 'sexual' : ''}" data-c="verb" title="${esc(
        this.verb.via ? `${this.verb.via}: ${this.verb.label}` : this.verb.action,
      )} — click to change">${esc(this.verb.label)}</button>`;
      this.slots.forEach((s, i) => {
        const vals = this.fills[i];
        // Optional slots stay out of the way until used or chosen.
        if (s.optional && !vals.length && i !== this.active) return;
        const active = i === this.active ? 'active' : '';
        const req = s.optional ? 'opt' : 'req';
        const inner = s.structured
          ? build.render(world, s.schema, vals[0], [], i, i === this.active ? this.cursorPath() : null, (k, v) => this.leafLabel(k, v))
          : vals.length
          ? vals
              .map((v, j) => `${this.valueChip(s, v)}<a class="x" data-c="unfill" data-i="${i}" data-j="${j}" title="remove">×</a>`)
              .join('')
          : `<span class="ph">${s.optional ? '…' : '?'}</span>`;
        chips += `<span class="slot ${active} ${req} ${vals.length ? 'filled' : ''}" data-c="slot" data-i="${i}"><span class="role">${esc(
          s.role,
        )}</span>${inner}</span>`;
      });
      for (const [k, v] of Object.entries(this.extra)) {
        chips += `<span class="slot filled"><span class="role">${esc(k)}</span><span class="cv">${esc(
          JSON.stringify(v),
        )}</span><a class="x" data-c="unextra" data-k="${esc(k)}">×</a></span>`;
      }
    }
    morph(this.chipsEl, chips);

    let status = '';
    const busy = this.app.doing();
    if (this.verb && !this.complete()) {
      const missing = this.slots.filter((s, i) => !this.slotDone(s, i)).map((s) => s.role);
      status = `<span class="st pending">needs ${esc(missing.join(', '))}</span>`;
    } else if (this.check && this.check.ok) {
      status = `<span class="st ok">✓ ${busy ? `will interrupt ${esc(actionLabel(busy.request.action))}` : 'can do'}</span>`;
    } else if (this.check && !this.check.ok) {
      status = `<span class="st no" title="${esc(this.check.code)}">✗ ${esc(refusalText(this.check))}</span>`;
    } else if (this.verb) status = '<span class="st pending">checking…</span>';
    morph(this.statusEl, status);
    this.root.querySelector('.c-do').disabled = !(this.complete() && (!this.check || this.check.ok));

    const focused = document.activeElement === this.input;
    const cands = focused || this.text ? this.candidates() : [];
    if (this.highlight >= cands.length) this.highlight = Math.max(0, cands.length - 1);
    const slot = this.slots[this.active];
    let head = '';
    if (!this.verb) head = 'verbs';
    else if (slot) head = `${slot.role}${slot.many ? ' (any number)' : ''}${slot.optional ? ' — optional, Tab to skip' : ''}`;
    else head = this.complete() ? 'add to it, or ⏎ to do it' : 'add to it';
    let body = cands
      .map((c, i) => {
        const hl = i === this.highlight ? 'hl' : '';
        if (c.kind === 'verb')
          return `<button class="cand ${hl} ${c.verb.sexual ? 'sexual' : ''}" data-c="cand" data-i="${i}"><b>${esc(
            c.verb.label,
          )}</b>${c.verb.via ? `<small>${esc(c.verb.via)}</small>` : ''}</button>`;
        const note = c.note || c.group;
        return `<button class="cand ${hl}" data-c="cand" data-i="${i}"><b>${esc(c.label)}</b>${c.count > 1 ? `<span class="count">×${c.count}</span>` : ''}${note ? `<small>${esc(note)}</small>` : ''}</button>`;
      })
      .join('');
    if (slot && slot.kind === 'free' && !cands.length) body = '<span class="hint">type key=value (JSON values allowed)</span>';
    if (slot && slot.pkind === 'text' && !cands.length) body = '<span class="hint">type the text</span>';
    const hints = this.verb
      ? '<span class="keys"><kbd>Tab</kbd> next slot · <kbd>⌫</kbd> undo · <kbd>Esc</kbd> clear · <kbd>⏎</kbd> do</span>'
      : '<span class="keys"><kbd>↑↓</kbd> choose · <kbd>⏎</kbd> pick</span>';
    morph(
      this.candsEl,
      cands.length || (slot && (slot.kind === 'free' || slot.pkind === 'text'))
        ? `<div class="c-head"><span>${esc(head)}</span>${hints}</div><div class="c-list">${body}</div>`
        : '',
    );
    this.root.classList.toggle('open', !!this.candsEl.innerHTML);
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
      return defLabel(source);
  }
}

export function refusalText(r) {
  const code = defLabel(r.code || '');
  return r.detail ? `${code}: ${r.detail}` : code;
}

/** A request as a short phrase of chips, for suggestions and status. */
export function requestPhrase(app, req) {
  const world = app.world;
  const verb = app.composer.verbs.find(
    (v) => v.action === req.action && Object.entries(v.fixed).every(([k, x]) => req.params && req.params[k] === x),
  );
  const label = verb ? verb.label : actionLabel(req.action);
  const parts = [`<b class="verbw">${esc(label)}</b>`];
  const slots = verb ? app.composer.slotsOf(verb) : [];
  const roleOf = (kind) => (slots.find((s) => s.kind === kind) || {}).role;
  const tRole = roleOf('target');
  const who = (id) => (id === world.player ? `<b class="you">you</b>` : entLink(world, id));
  for (const t of req.targets || []) parts.push(`${tRole ? `<i>${esc(tRole)}</i> ` : ""}${who(t)}`);
  const inContent = contentEnts(app, req);
  const refs = (req.refs || []).filter((r) => !inContent.has(r));
  if (refs.length) parts.push(`<i>${esc(roleOf("refs") || "about")}</i> ${refs.map(who).join(", ")}`);
  if (req.params && typeof req.params === 'object') {
    for (const [k, v] of Object.entries(req.params)) {
      if (verb && k in verb.fixed) continue;
      if (k === 'purpose' && typeof v === 'string') {
        parts.push(`<small class="why" title="${esc(v)}">for ${esc(defLabel(v))}</small>`);
        continue;
      }
      const slot = slots.find((s) => s.key === k);
      const united = slot && slot.pkind === "number" && slot.unit;
      parts.push(`${united ? "" : `<i>${esc(k)}</i> `}${esc(paramText(app, slot, v, req.refs || []))}`);
    }
  }
  return parts.join(' ');
}

/** The verb a request is an instance of, as the composer names it. */
export function verbLabel(app, req) {
  const verb = app.composer.verbs.find(
    (v) => v.action === req.action && Object.entries(v.fixed).every(([k, x]) => req.params && req.params[k] === x),
  );
  return verb ? verb.label : actionLabel(req.action);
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
    if (verb && k in verb.fixed) continue;
    const slot = slots.find((s) => s.key === k);
    const united = slot && slot.pkind === 'number' && slot.unit;
    out.push([united ? "" : k, paramText(app, slot, v, req.refs || [])]);
  }
  return out;
}

function findVerb(app, req) {
  return app.composer.verbs.find(
    (v) => v.action === req.action && Object.entries(v.fixed).every(([k, x]) => req.params && req.params[k] === x),
  );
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
