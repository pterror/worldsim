// The omniscient inspector: anyone's and anything's full state, for judging the simulation. Kept visibly
// apart from the first-person views, which show only what the player perceives.

import { esc, entLink, valueView, compLabel, nsOf, ago, levelView } from './present.js';
import { isLevel, defLabel } from './world.js';
import { requestPhrase, verbLabel } from './compose.js';
import { utteranceView, doingView, outcomeLabel } from "./views.js";

const LIST_LIMIT = 300;

export class Inspector {
  constructor(app) {
    this.app = app;
    this.open = false;
    this.tab = 'people';
    this.filter = '';
    this.people = [];
    this.places = [];
    this.populations = [];
    this.history = [];
    this.selected = null;
    this.contents = [];
  }

  toggle(force) {
    this.open = force ?? !this.open;
    if (this.open) this.reload();
    this.app.render();
  }

  async reload() {
    const app = this.app;
    const w = app.world;
    const [people, places, pops] = await Promise.all([
      app.req({ type: 'query', with: ['base:Person'] }),
      app.req({ type: 'query', with: ['base:Place'] }),
      app.req({ type: 'query', with: ['base:Population'] }),
    ]);
    const all = [...new Set([...people.entities, ...places.entities, ...pops.entities])];
    if (all.length) (await app.req({ type: 'get', entities: all })).entities.forEach((e) => w.put(e));
    this.people = people.entities;
    this.places = places.entities;
    this.populations = pops.entities;
    if (this.selected !== null) await this.loadSelected();
    app.render();
  }

  async select(id, push = true) {
    if (push && this.selected !== null && this.selected !== id) this.history.push(this.selected);
    this.selected = id;
    this.open = true;
    await this.loadSelected();
    this.app.render();
  }

  back() {
    const prev = this.history.pop();
    if (prev !== undefined) this.select(prev, false);
  }

  async loadSelected() {
    const app = this.app;
    const w = app.world;
    const id = this.selected;
    try {
      const got = await app.req({ type: 'get', entities: [id] });
      const e = w.put(got.entities[0]);
      const inside = await app.req({ type: 'query', in: id });
      this.contents = inside.entities;
      const more = new Set(inside.entities);
      for (const [, t] of e.relations) more.add(t);
      const body = w.comp(e, 'base:Body');
      if (body) {
        more.add(body.plan);
        body.parts.forEach((p) => more.add(p));
      }
      const exits = w.comp(e, 'base:Exits');
      if (exits) exits.list.forEach((x) => more.add(x.to));
      const d = w.comp(e, 'base:Doing');
      if (d) [...d.request.targets, ...d.request.refs].forEach((x) => more.add(x));
      const missing = [...more].filter((x) => typeof x === 'number');
      if (missing.length) (await app.req({ type: 'get', entities: missing })).entities.forEach((x) => w.put(x));
    } catch (err) {
      this.contents = [];
      this.error = err.message;
    }
  }

  /** The omniscient view names everything by its own name, not as the player perceives it. */
  render() {
    const w = this.app.world;
    w.rawNames = true;
    try {
      return this.renderRaw();
    } finally {
      w.rawNames = false;
    }
  }

  renderRaw() {
    if (!this.open) return '';
    const app = this.app;
    const w = app.world;
    const me = w.get(w.player);
    const tabs = ['people', 'places', 'populations']
      .map((t) => `<button class="itab ${t === this.tab ? 'on' : ''}" data-itab="${t}">${t} <small>${this[t].length}</small></button>`)
      .join('');
    return `
      <div class="insp-bar">
        <span class="insp-title">Inspector</span>
        <span class="insp-warn">omniscient — not what ${esc(me ? w.givenName(me) : 'you')} knows</span>
        <span class="grow"></span>
        <button class="btn small ghost" data-iclose title="close (I)">close ✕</button>
      </div>
      <div class="insp-body">
        <div class="insp-list">
          <div class="itabs">${tabs}</div>
          <input class="ifilter" data-keep placeholder="filter by name, #id or def" />
          ${this.listView()}
        </div>
        <div class="insp-detail">${this.detailView()}</div>
      </div>`;
  }

  listView() {
    const w = this.app.world;
    const f = this.filter.trim().toLowerCase();
    const match = (id) => {
      if (!f) return true;
      const e = w.get(id);
      return (
        w.name(id).toLowerCase().includes(f) || `#${id}` === f || String(id) === f || (e && e.def && e.def.toLowerCase().includes(f))
      );
    };
    const ids = this[this.tab].filter(match).slice(0, LIST_LIMIT);
    if (this.tab === 'people') {
      const rows = ids
        .map((id) => {
          const e = w.get(id);
          if (!e) return '';
          const d = w.comp(e, 'base:Doing');
          const place = w.container(e);
          const needs = Object.values(e.components)
            .flatMap((v) => (isLevel(v) ? [v] : v && typeof v === 'object' && !Array.isArray(v) ? Object.values(v).filter(isLevel) : []))
            .slice(0, 3)
            .map((l) => levelView(l, w.now, 'need'))
            .join('');
          return `<tr data-key="r${id}" class="${id === this.selected ? 'sel' : ''} ${id === w.player ? 'me' : ''}" data-isel="${id}">
            <td>${esc(w.name(e))}</td><td class="num">${w.ageYears(e) ?? ''}</td>
            <td>${place !== undefined ? esc(w.name(place)) : ''}</td>
            <td>${d ? esc(verbLabel(this.app, d.request)) : '<span class="dim">idle</span>'}</td>
            <td class="mini">${needs}</td></tr>`;
        })
        .join('');
      return `<table class="ilist"><thead><tr><th>name</th><th>age</th><th>where</th><th>doing</th><th>levels</th></tr></thead><tbody>${rows}</tbody></table>`;
    }
    const rows = ids
      .map((id) => {
        const e = w.get(id);
        if (!e) return '';
        const parent = w.container(e);
        return `<tr data-key="r${id}" class="${id === this.selected ? 'sel' : ''}" data-isel="${id}"><td>${esc(w.name(e))}</td><td class="dim">${
          parent !== undefined ? esc(w.name(parent)) : ''
        }</td></tr>`;
      })
      .join('');
    return `<table class="ilist"><tbody>${rows}</tbody></table>`;
  }

  detailView() {
    const app = this.app;
    const w = app.world;
    if (this.selected === null) return '<p class="none">Select someone or something, or shift-click anything in the main view.</p>';
    const e = w.get(this.selected);
    if (!e) return `<p class="none">#${this.selected} no longer exists.</p>`;
    const out = [];
    out.push(`<header class="idh">${this.history.length ? '<button class="btn small ghost" data-iback title="back">←</button>' : ''}
      <h2>${esc(w.name(e))}</h2><span class="dim">#${e.id}${e.def ? ` · ${esc(e.def)}` : ''}</span></header>`);

    const tags = Object.keys(e.components).filter((n) => e.components[n] === true);
    if (tags.length) out.push(`<p class="tags">${tags.map((t) => `<span class="tag" title="${esc(t)}">${esc(compLabel(t))}</span>`).join('')}</p>`);

    if (e.relations.length) {
      out.push(
        `<section class="iblk"><h3>Relations</h3><dl class="kv">${e.relations
          .map(([n, t]) => `<dt title="${esc(n)}">${esc(compLabel(n))}</dt><dd>${entLink(w, t)}</dd>`)
          .join('')}</dl></section>`,
      );
    }

    const seen = w.seen.get(e.id);
    if (seen) {
      const rows = [];
      if (seen.action) rows.push(`<dt>last action</dt><dd>${esc(outcomeLabel(seen.action.name))}: ${requestPhrase(app, seen.action.data.request)} <small>${ago(seen.action.at, w.now)}</small></dd>`);
      if (seen.said) rows.push(`<dt>last said</dt><dd>${utteranceView(app, seen.said.data, seen.said.at)}</dd>`);
      if (seen.heard) rows.push(`<dt>last heard</dt><dd>${utteranceView(app, seen.heard.data, seen.heard.at)}</dd>`);
      if (seen.moved) rows.push(`<dt>last moved</dt><dd>${entLink(w, seen.moved.data.from)} → ${entLink(w, seen.moved.data.to)} <small>${ago(seen.moved.at, w.now)}</small></dd>`);
      out.push(`<section class="iblk"><h3>Latest, from signals</h3><dl class="kv">${rows.join('')}</dl></section>`);
    }

    const comps = Object.keys(e.components)
      .filter((n) => e.components[n] !== true)
      .sort((a, b) => nsOf(a).localeCompare(nsOf(b)) || a.localeCompare(b));
    for (const n of comps) {
      if (n === "base:Doing") {
        out.push(`<section class="iblk" data-key="c-doing"><h3><span class="ns">base</span> Doing</h3>${doingView(app, e.components[n])}</section>`);
        continue;
      }
      out.push(`<section class="iblk" data-key="c-${esc(n)}"><h3><span class="ns">${esc(nsOf(n))}</span> ${esc(compLabel(n))}${(e.inherited || []).includes(n) ? ' <small class="kindof">from its kind</small>' : ''}</h3>${valueView(
        w,
        n,
        e.components[n],
      )}</section>`);
    }

    if (this.contents.length) {
      out.push(
        `<section class="iblk"><h3>Contains <small>${this.contents.length}</small></h3><p class="partlist">${this.contents
          .slice(0, LIST_LIMIT)
          .map((id) => entLink(w, id))
          .join(' · ')}</p></section>`,
      );
    }

    const body = w.comp(e, 'base:Body');
    if (body) {
      const plan = w.get(body.plan);
      const planParts = (plan && w.comp(plan, 'base:BodyPlan')?.parts) || [];
      const rows = body.parts
        .map((pid) => {
          const p = w.get(pid);
          if (!p) return '';
          const bp = w.comp(p, 'base:BodyPart');
          const key = planParts[bp?.index]?.key || `#${pid}`;
          const kind = new Set(p.inherited || []);
          const extra = Object.keys(p.components).filter((n) => n !== 'base:BodyPart' && !kind.has(n));
          return `<tr data-key="bp${pid}"><td><a class="ent" data-ent="${pid}" href="#">${esc(key.replace(/_/g, ' '))}</a></td><td>${extra
            .map((c) => `<span class="cn">${esc(compLabel(c))}</span> ${valueView(w, c, p.components[c])}`)
            .join('<br>')}</td></tr>`;
        })
        .join('');
      out.push(`<section class="iblk"><h3>Body parts</h3><table class="vt"><tbody>${rows}</tbody></table></section>`);
    }
    return out.join('');
  }
}
