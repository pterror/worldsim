// The character creator: makes a new person to play, choice by choice, the way the world makes anyone.
//
// Everything is chosen with buttons, swatches and sliders; a name is picked from suggestions (typing one is
// optional). Whatever is left to chance the world invents when the person is made (`create`), and "surprise
// me" fills a step with random choices. The last step makes the person as a draft and shows them as they
// know themselves (`perceive` on themselves, and their generated past); Reroll makes someone else from the
// same choices, Begin plays them. Drafts are discarded on leaving the step.

import { icon, onIconsLoaded } from './icons.js';
import { rich } from './rich.js';
import { esc } from './present.js';
import { mainColor } from './color.js';

const STEPS = [
  { key: 'person', label: 'Person', icon: 'mdi:account' },
  { key: 'looks', label: 'Appearance', icon: 'mdi:palette' },
  { key: 'life', label: 'Life', icon: 'mdi:home-heart' },
  { key: 'meet', label: 'Meet them', icon: 'mdi:account-check' },
];

/** Opens the creator over the page. Resolves once it is open. */
export async function openCreator(app) {
  const c = new Creator(app);
  await c.open();
  return c;
}

const randInt = (n) => Math.floor(Math.random() * n);
const pick = (list) => (list.length ? list[randInt(list.length)] : undefined);
const shuffled = (list, seed) => {
  const out = [...list];
  let s = seed * 2654435761 + 1;
  for (let i = out.length - 1; i > 0; i--) {
    s = (s * 1103515245 + 12345) >>> 0;
    const j = s % (i + 1);
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out;
};

function interp(table, x) {
  if (x <= table[0][0]) return table[0][1];
  for (let i = 1; i < table.length; i++) {
    const [x0, y0] = table[i - 1];
    const [x1, y1] = table[i];
    if (x <= x1) return y0 + ((y1 - y0) * (x - x0)) / (x1 - x0);
  }
  return table[table.length - 1][1];
}

class Creator {
  constructor(app) {
    this.app = app;
    this.step = 0;
    this.c = {};
    this.seed = randInt(1 << 30);
    this.nameSeed = randInt(1 << 30);
    this.draft = null;
    this.busy = false;
    this.error = '';
    this.adding = null;
    /** How each slider's value reads, by field, as last rendered. */
    this.words = {};
  }

  async open() {
    this.offer = await this.app.req({ type: 'creator' });
    const o = this.offer;
    // Colours read best as a run from light to dark; dyes that are not natural shades come last.
    for (const list of [o.skin, o.hair, o.eyes]) list.sort((a, b) => luminance(b.color) - luminance(a.color));
    o.hair.sort((a, b) => a.fashion - b.fashion);
    this.c = {
      plan: o.plans[0]?.id,
      pronouns: null,
      personality: {},
      home: { kind: 'none' },
    };
    this.c.pronouns = this.plan().pronouns ?? null;
    this.root = document.createElement('div');
    this.root.className = 'cr';
    this.root.setAttribute('role', 'dialog');
    this.root.setAttribute('aria-label', 'Create a character');
    document.body.appendChild(this.root);
    // The page's own shortcuts and clicks stay out of the creator.
    this.root.addEventListener('keydown', (ev) => ev.stopPropagation());
    this.root.addEventListener('click', (ev) => {
      ev.stopPropagation();
      this.click(ev);
    });
    this.root.addEventListener('input', (ev) => this.input(ev));
    this.stopIcons = onIconsLoaded(() => this.render());
    this.root.addEventListener('change', (ev) => ev.target.matches('[data-range]') && this.input(ev));
    this.render();
  }

  plan() {
    return this.offer.plans.find((p) => p.id === this.c.plan) || this.offer.plans[0];
  }

  close() {
    this.stopIcons();
    this.discard();
    this.root.remove();
  }

  // ----- what is chosen -------------------------------------------------------------------------

  heightRange() {
    const p = this.plan();
    const f = interp(p.growth, this.c.age ?? 30);
    return [Math.round(p.height.min_mm * f), Math.round(p.height.max_mm * f), Math.round(p.height.mean_mm * f)];
  }

  cutFits(cut) {
    const mm = this.c.hair_mm;
    if (mm !== undefined && (mm < cut.min_mm || mm > cut.max_mm)) return false;
    return !this.c.texture || !cut.textures.length || cut.textures.includes(this.c.texture);
  }

  styleFits(style) {
    const mm = this.c.hair_mm;
    if (mm !== undefined && mm < style.min_mm) return false;
    return !this.c.texture || !style.textures.length || style.textures.includes(this.c.texture);
  }

  adult() {
    return this.c.age === undefined || this.c.age >= this.offer.age.adult;
  }

  /** Keeps choices consistent after one changes: heights within range for the age, cuts that fit. */
  settle() {
    const c = this.c;
    if (c.height_mm !== undefined) {
      const [lo, hi] = this.heightRange();
      c.height_mm = Math.max(lo, Math.min(hi, c.height_mm));
    }
    const cut = this.offer.cuts.find((x) => x.id === c.cut);
    if (cut && !this.cutFits(cut)) delete c.cut;
    const style = this.offer.styles.find((x) => x.id === c.style);
    if (style && !this.styleFits(style)) delete c.style;
    if (!this.adult() && c.tattoos) c.tattoos = [];
  }

  spec() {
    const c = this.c;
    const s = { seed: this.seed, plan: c.plan, personality: {} };
    if (c.pronouns !== null && c.pronouns !== undefined) s.pronouns = this.offer.pronouns[c.pronouns].set;
    for (const k of ['age', 'height_mm', 'bmi', 'hair_mm', 'skin', 'hair', 'texture', 'cut', 'style', 'freckling', 'given', 'family']) {
      if (c[k] !== undefined && c[k] !== null && c[k] !== '') s[k] = c[k];
    }
    if (c.eyes) s.eyes = c.eyes;
    if (c.dye !== undefined) s.dye = { shade: c.dye };
    if (c.birthmarks) s.birthmarks = c.birthmarks;
    if (c.tattoos) s.tattoos = c.tattoos;
    for (const [k, v] of Object.entries(c.personality)) if (v !== undefined) s.personality[k] = v;
    s.home = c.home;
    return s;
  }

  // ----- making the person -----------------------------------------------------------------------

  async discard() {
    const d = this.draft;
    this.draft = null;
    if (d) await this.app.req({ type: 'discard', entity: d.entity }).catch(() => {});
  }

  async make() {
    this.busy = true;
    this.error = '';
    this.render();
    await this.discard();
    try {
      this.draft = await this.app.req({ type: 'create', spec: this.spec() });
    } catch (e) {
      this.error = e.message;
    }
    this.busy = false;
    this.render();
  }

  async begin() {
    const d = this.draft;
    if (!d) return;
    this.draft = null;
    this.stopIcons();
    this.root.remove();
    if (await this.app.control(d.entity)) return;
    // Still a draft of this connection: back to them, saying why.
    this.draft = d;
    this.error = this.app.notice?.text || "Could not begin as them.";
    document.body.appendChild(this.root);
    this.stopIcons = onIconsLoaded(() => this.render());
    this.render();
  }

  async go(step) {
    if (step === this.step) return;
    if (this.step === 3) await this.discard();
    this.step = step;
    this.adding = null;
    this.root.scrollTop = 0;
    if (step === 3) return this.make();
    this.render();
  }

  // ----- random choices --------------------------------------------------------------------------

  surprise() {
    const o = this.offer;
    const c = this.c;
    if (this.step === 0) {
      c.plan = pick(o.plans).id;
      c.pronouns = this.plan().pronouns ?? randInt(o.pronouns.length);
      c.age = 18 + randInt(50);
      const [lo, hi, mean] = this.heightRange();
      c.height_mm = Math.round(Math.max(lo, Math.min(hi, mean + ((Math.random() + Math.random() + Math.random() - 1.5) * (hi - lo)) / 4)));
      c.bmi = pick(o.build.words).bmi;
      c.given = pick(this.plan().given_names);
      c.family = pick(o.family_names);
    } else if (this.step === 1) {
      c.skin = pick(o.skin).id;
      c.hair = pick(o.hair.filter((h) => !h.fashion)).id;
      c.eyes = [pick(o.eyes).id];
      c.texture = pick(o.textures).id;
      c.hair_mm = pick(o.hair_lengths).mm;
      c.cut = pick(o.cuts.filter((x) => this.cutFits(x)))?.id;
      c.style = pick(o.styles.filter((x) => this.styleFits(x)))?.id;
      c.dye = Math.random() < 0.7 ? null : pick(o.hair).id;
      c.freckling = pick(o.freckles).value;
      c.birthmarks = Math.random() < 0.7 ? [] : [this.randomMark(o.birthmarks)];
      c.tattoos = !this.adult() || Math.random() < 0.6 ? [] : [this.randomMark(o.motifs)];
    } else if (this.step === 2) {
      const homes = [
        ...o.households.map((h) => ({ kind: 'household', household: h.id })),
        ...(this.adult() ? o.vacancies.map((v) => ({ kind: 'dwelling', dwelling: v.id })) : []),
      ];
      c.home = pick(homes) || { kind: 'none' };
      for (const t of o.traits) c.personality[t.key] = Math.round((Math.random() * 4 - 2) * 10) / 10;
    }
    for (const k of ['cut', 'style']) if (c[k] === undefined) delete c[k];
    this.settle();
  }

  randomMark(kinds) {
    const k = pick(kinds);
    const s = pick(k.sites);
    return { def: k.id, part: s.part, feature: s.feature };
  }

  /** Leaves every choice of the current step to chance. */
  chance() {
    const c = this.c;
    const fields = {
      0: ['age', 'height_mm', 'bmi', 'given', 'family'],
      1: ['skin', 'hair', 'eyes', 'texture', 'hair_mm', 'cut', 'style', 'dye', 'freckling', 'birthmarks', 'tattoos'],
    }[this.step];
    if (fields) for (const f of fields) delete c[f];
    if (this.step === 2) c.personality = {};
  }

  // ----- input -----------------------------------------------------------------------------------

  click(ev) {
    const el = ev.target.closest('[data-c]');
    if (ev.target.closest('a.ent')) ev.preventDefault();
    if (!el || el.disabled || this.busy) return;
    const act = el.getAttribute('data-c');
    const arg = el.getAttribute('data-v');
    const val = arg === null ? undefined : JSON.parse(arg);
    const c = this.c;
    switch (act) {
      case 'close':
        return this.close();
      case 'step':
        return this.go(val);
      case 'next':
        return this.go(Math.min(3, this.step + 1));
      case 'back':
        return this.go(Math.max(0, this.step - 1));
      case 'surprise':
        this.surprise();
        break;
      case 'chance':
        this.chance();
        break;
      case 'set': {
        const [field, v] = val;
        if (v === undefined || v === null) delete c[field];
        else c[field] = v;
        if (field === 'plan') c.pronouns = this.plan().pronouns ?? c.pronouns;
        if (field === 'cut' && v !== undefined) this.fitHairTo(this.offer.cuts.find((x) => x.id === v));
        if (field === 'style' && v !== undefined) this.fitHairTo(this.offer.styles.find((x) => x.id === v));
        break;
      }
      case 'unset':
        delete c[val];
        break;
      case 'pronouns':
        c.pronouns = val;
        break;
      case 'eyes-two':
        c.eyes = c.eyes ? [c.eyes[0], c.eyes[1] ?? c.eyes[0]] : undefined;
        this.twoEyes = !this.twoEyes;
        if (!this.twoEyes && c.eyes) c.eyes = [c.eyes[0]];
        break;
      case 'eye': {
        const [side, id] = val;
        const cur = c.eyes || [id];
        if (this.twoEyes) {
          const both = [cur[0], cur[1] ?? cur[0]];
          both[side] = id;
          c.eyes = both;
        } else c.eyes = [id];
        break;
      }
      case 'dye':
        c.dye = val;
        break;
      case 'undye':
        delete c.dye;
        break;
      case 'name':
        c.given = val;
        break;
      case 'family':
        c.family = val;
        break;
      case 'name-chance':
        delete c.given;
        delete c.family;
        break;
      case 'names':
        this.nameSeed++;
        break;
      case 'marks-chance':
        delete c[val];
        this.adding = null;
        break;
      case 'marks-none':
        c[val] = [];
        this.adding = null;
        break;
      case 'mark-add':
        this.adding = { field: val, def: null };
        break;
      case 'mark-kind':
        this.adding = { ...this.adding, def: val };
        break;
      case 'mark-site': {
        const { field, def } = this.adding;
        const list = (c[field] || []).filter((m) => !(m.part === val.part && m.feature === val.feature));
        list.push({ def, part: val.part, feature: val.feature });
        c[field] = list;
        this.adding = null;
        break;
      }
      case 'mark-cancel':
        this.adding = null;
        break;
      case 'mark-remove': {
        const [field, i] = val;
        c[field] = (c[field] || []).filter((_, j) => j !== i);
        break;
      }
      case 'trait-chance':
        delete c.personality[val];
        break;
      case 'home':
        c.home = val;
        break;
      case 'reroll':
        this.seed = randInt(1 << 30);
        return this.make();
      case 'begin':
        return this.begin();
      default:
        return;
    }
    this.settle();
    this.render();
  }

  /** Gives hair whose length is left to chance a length a chosen cut or style takes. */
  fitHairTo(x) {
    const c = this.c;
    if (!x) return;
    if (c.hair_mm === undefined) {
      const want = x.typical_mm ?? x.min_mm * 1.5;
      const fits = this.offer.hair_lengths.filter((l) => l.mm >= x.min_mm && (x.max_mm === undefined || l.mm <= x.max_mm));
      const best = fits.sort((a, b) => Math.abs(a.mm - want) - Math.abs(b.mm - want))[0];
      if (best) c.hair_mm = best.mm;
    }
    if (!c.texture && x.textures.length) c.texture = x.textures[0];
  }

  input(ev) {
    const t = ev.target;
    const f = t.getAttribute('data-range');
    if (f) {
      // While dragging only the words change: re-rendering would take the slider from under the pointer.
      const v = Number(t.value);
      if (f.startsWith('trait:')) this.c.personality[f.slice(6)] = v;
      else this.c[f] = v;
      const box = t.closest('.cr-slider');
      box.classList.remove('unset');
      box.querySelector('.cr-val').textContent = this.words[f](v);
      if (ev.type === 'change') {
        this.settle();
        this.render();
      } else this.renderSummary();
      return;
    }
    if (t.getAttribute('data-text') === 'given') this.c.given = t.value.trim() || undefined;
    if (t.getAttribute('data-text') === 'family') this.c.family = t.value.trim() || undefined;
    this.renderSummary();
  }

  // ----- rendering -------------------------------------------------------------------------------

  render() {
    const tabs = STEPS.map(
      (s, i) =>
        `<button class="cr-tab${i === this.step ? ' on' : ''}" data-c="step" data-v="${i}">${icon(s.icon)}<span class="n">${i + 1}</span>${esc(s.label)}</button>`,
    ).join('');
    const body = [this.personStep, this.looksStep, this.lifeStep, this.meetStep][this.step].call(this);
    const last = this.step === 3;
    const nav = last
      ? ''
      : `<div class="cr-nav">
          ${this.step > 0 ? `<button class="cr-btn" data-c="back">${icon('mdi:arrow-left')}Back</button>` : '<span></span>'}
          <span class="cr-nav-mid">
            <button class="cr-btn" data-c="chance" data-tip="Clear this step's choices: the world decides">${icon('mdi:dice-5')}Leave to chance</button>
            <button class="cr-btn" data-c="surprise" data-tip="Make random choices for this step">${icon('mdi:shuffle-variant')}Surprise me</button>
          </span>
          <button class="cr-btn primary" data-c="next">${this.step === 2 ? `${icon('mdi:account-check')}Meet them` : `Next${icon('mdi:arrow-right', '', 'after')}`}</button>
        </div>`;
    this.root.innerHTML = `<div class="cr-frame">
      <header class="cr-head">
        <h1>${icon('mdi:account-plus')}Create a character</h1>
        <nav class="cr-tabs">${tabs}</nav>
        <button class="cr-x" data-c="close" aria-label="Close" data-tip="Back to choosing who to play">${icon('mdi:close')}</button>
      </header>
      <div class="cr-cols">
        <main class="cr-main">${body}${nav}</main>
        <aside class="cr-summary"></aside>
      </div>
    </div>`;
    this.renderSummary();
  }

  renderSummary() {
    const el = this.root.querySelector('.cr-summary');
    if (!el) return;
    const o = this.offer;
    const c = this.c;
    const chance = '<span class="cr-chance">chance</span>';
    const label = (list, id, key = 'id') => list.find((x) => x[key] === id)?.label;
    const sw = (list, id) => {
      const x = list.find((y) => y.id === id);
      return x ? `<span class="cr-dot" style="background:${esc(x.color)}"></span>${esc(x.label)}` : chance;
    };
    const row = (k, v) => `<dt>${esc(k)}</dt><dd>${v ?? chance}</dd>`;
    const name = [c.given, c.family].filter(Boolean).join(' ');
    const marks = (field, kinds) =>
      c[field] === undefined ? chance : c[field].length ? c[field].map((m) => esc(label(kinds, m.def))).join(', ') : 'none';
    const home =
      c.home.kind === 'household'
        ? esc(this.householdLabel(o.households.find((h) => h.id === c.home.household)))
        : c.home.kind === 'dwelling'
          ? esc(o.vacancies.find((v) => v.id === c.home.dwelling)?.label)
          : 'no fixed home';
    const traits = o.traits
      .filter((t) => c.personality[t.key] !== undefined)
      .map((t) => esc(this.traitWords(t, c.personality[t.key])))
      .join('; ');
    el.innerHTML = `<h3>So far</h3><dl class="cr-sum">
      ${row('Name', name ? esc(name) : null)}
      ${row('Body', esc(this.plan().label))}
      ${row('Pronouns', c.pronouns !== null && c.pronouns !== undefined ? esc(o.pronouns[c.pronouns].label) : null)}
      ${row('Age', c.age !== undefined ? `${c.age}` : null)}
      ${row('Height', c.height_mm !== undefined ? `${Math.round(c.height_mm / 10)} cm` : null)}
      ${row('Build', c.bmi !== undefined ? esc(this.buildWord(c.bmi)) : null)}
      ${row('Skin', sw(o.skin, c.skin))}
      ${row('Hair', c.hair !== undefined ? sw(o.hair, c.hair) : null)}
      ${row('Eyes', c.eyes ? c.eyes.map((e) => sw(o.eyes, e)).join(' / ') : null)}
      ${row('Hair texture', c.texture ? esc(label(o.textures, c.texture)) : null)}
      ${row('Hair length', c.hair_mm !== undefined ? esc(label(o.hair_lengths, c.hair_mm, 'mm')) : null)}
      ${row('Haircut', c.cut !== undefined ? esc(label(o.cuts, c.cut)) : null)}
      ${row('Hairstyle', c.style !== undefined ? esc(label(o.styles, c.style)) : null)}
      ${row('Dye', c.dye === undefined ? null : c.dye === null ? 'natural colour' : sw(o.hair, c.dye))}
      ${row('Freckles', c.freckling !== undefined ? esc(label(o.freckles, c.freckling, 'value')) : null)}
      ${row('Birthmarks', marks('birthmarks', o.birthmarks))}
      ${row('Tattoos', marks('tattoos', o.motifs))}
      ${row('Home', home)}
      ${row('Personality', traits || null)}
    </dl>`;
  }

  buildWord(bmi) {
    const w = this.offer.build.words;
    return w.reduce((best, x) => (Math.abs(x.bmi - bmi) < Math.abs(best.bmi - bmi) ? x : best), w[0]).label;
  }

  traitWords(t, v) {
    if (Math.abs(v) <= 0.5) return `${t.label}: middling`;
    const strength = Math.abs(v) > 1.5 ? 'very ' : '';
    return `${strength}${v < 0 ? t.low : t.high}`;
  }

  householdLabel(h) {
    if (!h) return '';
    const where = h.home ? h.home.label : 'no home';
    return `${where}: ${h.members.map((m) => m.name).join(', ')}`;
  }

  // a group of choices: heading, a "chance" chip when it can be left to chance, and buttons
  group(title, field, inner, { chance = true, note = '' } = {}) {
    const isChance = field && (this.c[field] === undefined || this.c[field] === null);
    const chip =
      chance && field
        ? `<button class="cr-opt chance${isChance ? ' on' : ''}" data-c="unset" data-v='${esc(JSON.stringify(field))}' data-tip="Let the world decide">${icon('mdi:dice-5')}chance</button>`
        : '';
    return `<section class="cr-group"><h3>${esc(title)}${note ? ` <small>${note}</small>` : ''}</h3><div class="cr-opts">${chip}${inner}</div></section>`;
  }

  opt(field, value, label, { on, disabled = false, tip = '', ic = '', color = '' } = {}) {
    const sel = on ?? this.c[field] === value;
    return `<button class="cr-opt${sel ? ' on' : ''}" data-c="set" data-v='${esc(JSON.stringify([field, value]))}'${disabled ? ' disabled' : ''}${
      tip ? ` data-tip="${esc(tip)}"` : ''
    }>${ic ? icon(ic, color) : ''}${esc(label)}</button>`;
  }

  swatch(act, value, x, on) {
    return `<button class="cr-sw${on ? ' on' : ''}" data-c="${act}" data-v='${esc(JSON.stringify(value))}' data-tip="${esc(x.label)}" aria-label="${esc(x.label)}"><span style="background:${esc(x.color)}"></span></button>`;
  }

  slider(field, min, max, step, value, words, { disabled = false } = {}) {
    this.words[field] = words;
    const has = value !== undefined && value !== null;
    const v = has ? value : (min + max) / 2;
    return `<div class="cr-slider${has ? '' : ' unset'}">
      <input type="range" min="${min}" max="${max}" step="${step}" value="${v}" data-range="${esc(field)}"${disabled ? ' disabled' : ''} aria-label="${esc(field)}">
      <span class="cr-val">${has ? esc(words(value)) : '<span class="cr-chance">chance: drag to choose</span>'}</span>
    </div>`;
  }

  personStep() {
    const o = this.offer;
    const c = this.c;
    const p = this.plan();
    const given = shuffled(p.given_names, this.nameSeed).slice(0, 8);
    const family = shuffled(o.family_names, this.nameSeed + 7).slice(0, 8);
    if (c.given && !given.includes(c.given) && p.given_names.includes(c.given)) given[0] = c.given;
    if (c.family && !family.includes(c.family) && o.family_names.includes(c.family)) family[0] = c.family;
    for (const h of o.households) if (c.home.kind === 'household' && c.home.household === h.id && !family.includes(h.name)) family.unshift(h.name);
    const [lo, hi] = this.heightRange();
    const nameOpt = (act, n, cur) =>
      `<button class="cr-opt${cur === n ? ' on' : ''}" data-c="${act}" data-v='${esc(JSON.stringify(n))}'>${esc(n)}</button>`;
    return `
      ${this.group(
        'Name',
        null,
        `<div class="cr-names">
          <div class="cr-opts">${given.map((n) => nameOpt('name', n, c.given)).join('')}</div>
          <div class="cr-opts">${family.map((n) => nameOpt('family', n, c.family)).join('')}</div>
          <div class="cr-opts">
            <button class="cr-opt" data-c="names">${icon('mdi:refresh')}Other names</button>
            <button class="cr-opt chance${!c.given && !c.family ? ' on' : ''}" data-c="name-chance">${icon('mdi:dice-5')}chance</button>
            <label class="cr-type">or type: <input data-text="given" placeholder="given name" value="${esc(c.given || '')}"><input data-text="family" placeholder="family name" value="${esc(c.family || '')}"></label>
          </div>
        </div>`,
        { chance: false },
      )}
      ${this.group('Body', null, o.plans.map((x) => this.opt('plan', x.id, x.label, { ic: x.anatomy === 'seminal' ? 'mdi:gender-male' : 'mdi:gender-female' })).join(''), { chance: false })}
      ${this.group(
        'Pronouns',
        null,
        o.pronouns
          .map(
            (x, i) =>
              `<button class="cr-opt${c.pronouns === i ? ' on' : ''}" data-c="pronouns" data-v="${i}" data-tip="${esc(`${x.set.subj}, ${x.set.obj}, ${x.set.poss}`)}">${esc(x.label)}</button>`,
          )
          .join(''),
        { chance: false },
      )}
      ${this.group(
        'Age',
        'age',
        this.slider('age', o.age.min, o.age.max, 1, c.age, (a) => `${a} ${a === 1 ? 'year' : 'years'} old${a < o.age.adult ? ' · a child' : ''}`),
      )}
      ${this.group(
        'Height',
        'height_mm',
        this.slider('height_mm', lo, hi, 5, c.height_mm, (h) => `${Math.round(h / 10)} cm`, { disabled: c.age === undefined }),
        { note: c.age === undefined ? 'choose an age first: how tall someone is depends on it' : '' },
      )}
      ${this.group(
        'Build',
        'bmi',
        o.build.words.map((w) => this.opt('bmi', w.bmi, w.label)).join(''),
        { note: c.age !== undefined && c.age < o.age.adult ? 'the build they grow into' : '' },
      )}`;
  }

  marksGroup(title, field, kinds, { allowed = true, note = '' } = {}) {
    const c = this.c;
    const list = c[field];
    const chanceOn = list === undefined;
    const label = (id) => kinds.find((k) => k.id === id);
    const site = (k, m) => k?.sites.find((s) => s.part === m.part && s.feature === m.feature)?.label || m.part;
    let inner = `<button class="cr-opt chance${chanceOn ? ' on' : ''}" data-c="marks-chance" data-v='${esc(JSON.stringify(field))}'>${icon('mdi:dice-5')}chance</button>
      <button class="cr-opt${list && !list.length ? ' on' : ''}" data-c="marks-none" data-v='${esc(JSON.stringify(field))}'>none</button>`;
    inner += (list || [])
      .map((m, i) => {
        const k = label(m.def);
        return `<span class="cr-chip">${k?.icon ? icon(k.icon) : k?.color ? `<span class="cr-dot" style="background:${esc(k.color)}"></span>` : ''}${esc(k?.label || '')} <small>on the ${esc(site(k, m))}</small><button class="cr-chip-x" data-c="mark-remove" data-v='${esc(JSON.stringify([field, i]))}' aria-label="Remove">${icon('mdi:close')}</button></span>`;
      })
      .join('');
    if (allowed) inner += `<button class="cr-opt add" data-c="mark-add" data-v='${esc(JSON.stringify(field))}'>${icon('mdi:plus')}Add</button>`;
    let adding = '';
    if (this.adding && this.adding.field === field) {
      if (this.adding.def === null) {
        adding = `<div class="cr-adding"><span class="dim">Which?</span>${kinds
          .map(
            (k) =>
              `<button class="cr-opt" data-c="mark-kind" data-v="${k.id}">${k.icon ? icon(k.icon) : k.color ? `<span class="cr-dot" style="background:${esc(k.color)}"></span>` : ''}${esc(k.label)}</button>`,
          )
          .join('')}<button class="cr-opt" data-c="mark-cancel">${icon('mdi:close')}Cancel</button></div>`;
      } else {
        const k = label(this.adding.def);
        adding = `<div class="cr-adding"><span class="dim">Where is the ${esc(k.label)}?</span>${k.sites
          .map((s) => `<button class="cr-opt" data-c="mark-site" data-v='${esc(JSON.stringify({ part: s.part, feature: s.feature }))}'>${esc(s.label)}</button>`)
          .join('')}<button class="cr-opt" data-c="mark-cancel">${icon('mdi:close')}Cancel</button></div>`;
      }
    }
    return `<section class="cr-group"><h3>${esc(title)}${note ? ` <small>${esc(note)}</small>` : ''}</h3><div class="cr-opts">${inner}</div>${adding}</section>`;
  }

  looksStep() {
    const o = this.offer;
    const c = this.c;
    const chanceChip = (field, on) =>
      `<button class="cr-opt chance${on ? ' on' : ''}" data-c="unset" data-v='${esc(JSON.stringify(field))}'>${icon('mdi:dice-5')}chance</button>`;
    const sws = (field, list) =>
      `<div class="cr-opts">${chanceChip(field, c[field] === undefined)}${list.map((x) => this.swatch('set', [field, x.id], x, c[field] === x.id)).join('')}<span class="cr-picked">${esc(list.find((x) => x.id === c[field])?.label || '')}</span></div>`;
    const eyes = c.eyes || [];
    const eyeRow = (side) =>
      `<div class="cr-opts">${side === 0 ? chanceChip('eyes', !c.eyes) : `<span class="dim cr-side">right</span>`}${o.eyes
        .map((x) => this.swatch('eye', [side, x.id], x, (eyes[side] ?? eyes[0]) === x.id && !!c.eyes))
        .join('')}<span class="cr-picked">${esc(o.eyes.find((x) => x.id === (eyes[side] ?? eyes[0]))?.label || '')}</span></div>`;
    const natural = o.hair.filter((h) => !h.fashion);
    return `
      <section class="cr-group"><h3>Skin</h3>${sws('skin', o.skin)}</section>
      <section class="cr-group"><h3>Natural hair colour</h3>${sws('hair', natural)}</section>
      <section class="cr-group"><h3>Eyes</h3>${eyeRow(0)}${this.twoEyes ? eyeRow(1) : ''}
        <div class="cr-opts"><button class="cr-opt${this.twoEyes ? ' on' : ''}" data-c="eyes-two">${icon('mdi:eye')}Each eye its own colour</button></div></section>
      ${this.group('Hair texture', 'texture', o.textures.map((t) => this.opt('texture', t.id, t.label)).join(''))}
      ${this.group('Hair length', 'hair_mm', o.hair_lengths.map((l) => this.opt('hair_mm', l.mm, l.label)).join(''))}
      ${this.group(
        'Haircut',
        'cut',
        o.cuts.map((x) => this.opt('cut', x.id, x.label, { ic: x.icon, disabled: !this.cutFits(x), tip: this.cutFits(x) ? '' : 'Does not suit the hair chosen' })).join(''),
      )}
      ${this.group(
        'How they wear it',
        'style',
        o.styles.map((x) => this.opt('style', x.id, x.label, { ic: x.icon, disabled: !this.styleFits(x), tip: this.styleFits(x) ? (x.hold ? 'Held with a hair tie' : '') : 'Does not suit the hair chosen' })).join(''),
      )}
      <section class="cr-group"><h3>Dyed</h3><div class="cr-opts">
        <button class="cr-opt chance${c.dye === undefined ? ' on' : ''}" data-c="undye">${icon('mdi:dice-5')}chance</button>
        <button class="cr-opt${c.dye === null ? ' on' : ''}" data-c="dye" data-v="null">natural colour</button>
        ${o.hair.map((x) => this.swatch('dye', x.id, x, c.dye === x.id)).join('')}
        <span class="cr-picked">${esc(c.dye ? o.hair.find((x) => x.id === c.dye)?.label || '' : '')}</span>
      </div></section>
      ${this.group('Freckles', 'freckling', o.freckles.map((f) => this.opt('freckling', f.value, f.label)).join(''))}
      ${this.marksGroup('Birthmarks', 'birthmarks', o.birthmarks)}
      ${this.marksGroup('Tattoos', 'tattoos', o.motifs, { allowed: this.adult(), note: this.adult() ? '' : 'only adults have tattoos' })}`;
  }

  lifeStep() {
    const o = this.offer;
    const c = this.c;
    const homeOn = (h) => JSON.stringify(h) === JSON.stringify(c.home);
    const card = (h, title, lines, ic, disabled = false) =>
      `<button class="cr-home${homeOn(h) ? ' on' : ''}" data-c="home" data-v='${esc(JSON.stringify(h))}'${disabled ? ' disabled' : ''}>${icon(ic)}<b>${esc(title)}</b>${lines
        .map((l) => `<span>${l}</span>`)
        .join('')}</button>`;
    const households = o.households
      .map((h) =>
        card(
          { kind: 'household', household: h.id },
          `Join the ${h.name} household`,
          [esc(h.home ? h.home.label : 'no home'), esc(h.members.map((m) => `${m.name}${m.age !== null ? ` (${m.age})` : ''}`).join(', '))],
          'mdi:home-account',
        ),
      )
      .join('');
    const vacant = o.vacancies
      .map((v) => card({ kind: 'dwelling', dwelling: v.id }, `Rent ${v.label}`, [esc(v.rent), this.adult() ? 'a home of your own' : 'only adults can rent'], 'mdi:home-plus', !this.adult()))
      .join('');
    const traits = o.traits
      .map((t) => {
        const v = c.personality[t.key];
        return `<div class="cr-trait">
          <div class="cr-trait-head"><b>${esc(t.label)}</b><small>${esc(t.about)}</small>
            <button class="cr-opt chance${v === undefined ? ' on' : ''}" data-c="trait-chance" data-v='${esc(JSON.stringify(t.key))}'>${icon('mdi:dice-5')}chance</button></div>
          <div class="cr-poles"><span class="${v !== undefined && v < -0.5 ? 'lean' : ''}">${esc(t.low)}</span>${this.slider(`trait:${t.key}`, t.min, t.max, 0.1, v, leaning)}<span class="${v !== undefined && v > 0.5 ? 'lean' : ''}">${esc(t.high)}</span></div>
        </div>`;
      })
      .join('');
    return `
      <section class="cr-group"><h3>Home</h3><div class="cr-homes">
        ${card({ kind: 'none' }, 'No fixed home', ['start out in town with nowhere to live'], 'mdi:home-off-outline')}
        ${vacant}${households}
      </div></section>
      <section class="cr-group"><h3>Personality <small>shapes how they feel, what they choose, and the past they had</small></h3>${traits}</section>`;
  }

  meetStep() {
    if (this.busy) return `<div class="cr-busy">${icon('mdi:timer-sand')}Bringing them into the world…</div>`;
    const actions = (d) => `<div class="cr-nav">
      <button class="cr-btn" data-c="back">${icon('mdi:arrow-left')}Change something</button>
      <span class="cr-nav-mid"><button class="cr-btn" data-c="reroll" data-tip="Someone else from the same choices">${icon('mdi:dice-multiple')}Reroll</button></span>
      ${d ? `<button class="cr-btn primary big" data-c="begin">${icon('mdi:play')}Begin as ${esc(d)}</button>` : '<span></span>'}
    </div>`;
    if (!this.draft) return `<p class="cr-error">${icon('mdi:alert')}${esc(this.error || 'Nobody yet.')}</p>${actions(null)}`;
    const p = this.draft.percept;
    const past = this.draft.past;
    const glance = (p.facts || []).filter((f) => f.weight !== 'detail' && f.key !== 'mind:past');
    const details = (p.facts || []).filter((f) => f.weight === 'detail' && f.key !== 'mind:past');
    const facts = (list) =>
      list.length ? `<div class="cr-facts">${list.map((f) => `<span class="fact">${f.label ? `<span class="fl">${rich(f.label)}</span> ` : ''}${rich(f.value)}</span>`).join('')}</div>` : '';
    const name = [this.c.given, this.c.family].filter(Boolean).join(' ');
    const chapters = (past?.chapters || [])
      .filter((ch) => ch.events.length)
      .map(
        (ch) => `<li><h4>${esc(ch.label)} <small>${ch.ages[0]}–${ch.ages[1]}</small></h4><ul>${ch.events.map((e) => `<li>${rich(e)}</li>`).join('')}</ul></li>`,
      )
      .join('');
    const shown = esc(this.draft.name || name);
    return `${this.error ? `<p class="cr-error">${icon('mdi:alert')}${esc(this.error)}</p>` : ''}<div class="cr-meet">
      <section class="cr-who">
        <h2>${p.icon ? icon(p.icon, mainColor(p.color)) : ''}${shown}</h2>
        ${facts(glance)}
        ${(p.prose || []).map((x) => `<p class="prose">${rich(x)}</p>`).join('')}
        ${facts(details)}
      </section>
      <section class="cr-past">
        <h3>Their past</h3>
        ${chapters ? `<ol class="cr-chapters">${chapters}</ol>` : '<p class="dim">Too young to remember much yet.</p>'}
        ${past?.people?.length ? `<p class="cr-people"><span class="dim">People from their past here:</span> ${past.people.map(rich).join(', ')}</p>` : ''}
      </section>
    </div>${actions(this.draftName())}`;
  }

  draftName() {
    return this.draft?.name || 'them';
  }
}

/** How light a CSS hex colour is, 0 to 1. */
function luminance(hex) {
  const v = parseInt(String(hex).replace('#', ''), 16) || 0;
  return (0.299 * ((v >> 16) & 255) + 0.587 * ((v >> 8) & 255) + 0.114 * (v & 255)) / 255;
}

/** How far a trait's standard score leans from the middle, towards whichever pole it is nearer. */
function leaning(v) {
  const a = Math.abs(v);
  if (a <= 0.5) return 'in between';
  return a > 1.5 ? 'very much' : 'somewhat';
}
